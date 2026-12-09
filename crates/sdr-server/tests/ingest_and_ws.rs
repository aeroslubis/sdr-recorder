use std::f64::consts::TAU;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use num_complex::Complex;
use sdr_core::config::AppConfig;
use sdr_core::db::{get_radio_config, init_db, open_connection};
use sdr_core::dsp::planner::compute_tuner_center;
use sdr_core::models::{
    ActiveChannelSlot, Modulation, RadioConfig, SubChannelConfig, SystemSettings,
};
use sdr_server::app::build_router;
use sdr_server::auth::create_access_token;
use sdr_server::ingest::rtlsdr::{build_rtl_sdr_args, IngestEngine, IqSource};
use sdr_server::state::{AppState, ReceiverController};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tower::ServiceExt;

/// Deterministic multi-carrier synthetic u8 I/Q source returning chunks then EOF.
struct SyntheticIqSource {
    chunks: Vec<Vec<u8>>,
    cursor: usize,
    chunk_delay: Option<Duration>,
}

impl SyntheticIqSource {
    fn new_three_channel_fm(
        tuner_center_hz: u64,
        sample_rate: u32,
        channel_freqs: &[u64],
        duration_ms: usize,
        chunk_ms: usize,
        chunk_delay: Option<Duration>,
    ) -> Self {
        let samples_per_chunk = (sample_rate as usize * chunk_ms) / 1000;
        let num_chunks = (duration_ms / chunk_ms).max(1);
        let offsets: Vec<f64> = channel_freqs
            .iter()
            .map(|&f| f as f64 - tuner_center_hz as f64)
            .collect();

        let mut rf_phases = vec![0.0f64; offsets.len()];
        let mut mod_phase = 0.0f64;
        let mod_omega = TAU * 1000.0 / sample_rate as f64;
        let dev_omega = TAU * 3500.0 / sample_rate as f64;
        let carrier_amp = 0.28f32;

        let mut chunks = Vec::with_capacity(num_chunks);
        for _ in 0..num_chunks {
            let mut bytes = Vec::with_capacity(samples_per_chunk * 2);
            for _ in 0..samples_per_chunk {
                let mut sum = Complex::new(0.0f32, 0.0f32);
                let mod_sin = mod_phase.sin();
                mod_phase = (mod_phase + mod_omega).rem_euclid(TAU);

                for (idx, &offset_hz) in offsets.iter().enumerate() {
                    let base_omega = TAU * offset_hz / sample_rate as f64;
                    let inst_omega = base_omega + dev_omega * mod_sin;
                    rf_phases[idx] = (rf_phases[idx] + inst_omega).rem_euclid(TAU);
                    let (s, c) = rf_phases[idx].sin_cos();
                    sum.re += carrier_amp * c as f32;
                    sum.im += carrier_amp * s as f32;
                }

                let i_u8 = (sum.re.clamp(-1.0, 1.0) * 127.5 + 127.5)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let q_u8 = (sum.im.clamp(-1.0, 1.0) * 127.5 + 127.5)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                bytes.push(i_u8);
                bytes.push(q_u8);
            }
            chunks.push(bytes);
        }

        Self {
            chunks,
            cursor: 0,
            chunk_delay,
        }
    }
}

#[axum::async_trait]
impl IqSource for SyntheticIqSource {
    async fn read_iq(&mut self, buf: &mut [u8]) -> anyhow::Result<usize> {
        if self.cursor >= self.chunks.len() {
            return Ok(0);
        }
        if let Some(delay) = self.chunk_delay {
            tokio::time::sleep(delay).await;
        }
        let chunk = &self.chunks[self.cursor];
        let n = buf.len().min(chunk.len());
        buf[..n].copy_from_slice(&chunk[..n]);
        if n == chunk.len() {
            self.cursor += 1;
        } else {
            self.chunks[self.cursor] = chunk[n..].to_vec();
        }
        Ok(n)
    }
}

fn setup_test_env() -> (
    TempDir,
    AppConfig,
    RadioConfig,
    Vec<ActiveChannelSlot>,
    SystemSettings,
) {
    let dir = TempDir::new().expect("create tempdir");
    let storage_dir = dir.path().join("storage");
    let recordings_dir = storage_dir.join("recordings");
    let db_path = storage_dir.join("sdr_recorder.db");
    fs::create_dir_all(&recordings_dir).expect("create recordings dir");

    let config = AppConfig {
        storage_dir,
        recordings_dir,
        db_path: db_path.clone(),
        default_audio_format: "wav".to_string(),
        ..AppConfig::default()
    };
    init_db(&db_path, &config).expect("init_db");

    let conn = open_connection(&db_path).expect("open_connection");
    let mut radio_cfg = get_radio_config(&conn).expect("radio_config");
    radio_cfg.frequency_hz = 434_650_000;
    radio_cfg.modulation = Modulation::Nfm;
    radio_cfg.sample_rate = 2_048_000;
    radio_cfg.squelch_threshold = -55.0;

    let slots = vec![
        ActiveChannelSlot {
            slot: 0,
            preset_id: Some(1),
            name: "434.650 NFM".to_string(),
            frequency_hz: 434_650_000,
            modulation: Modulation::Nfm,
            squelch_threshold: -55.0,
            is_focused: true,
        },
        ActiveChannelSlot {
            slot: 1,
            preset_id: Some(1),
            name: "434.750 NFM".to_string(),
            frequency_hz: 434_750_000,
            modulation: Modulation::Nfm,
            squelch_threshold: -55.0,
            is_focused: false,
        },
        ActiveChannelSlot {
            slot: 2,
            preset_id: Some(1),
            name: "434.850 NFM".to_string(),
            frequency_hz: 434_850_000,
            modulation: Modulation::Nfm,
            squelch_threshold: -55.0,
            is_focused: false,
        },
    ];

    let settings = SystemSettings {
        audio_format: "wav".to_string(),
        min_speech_duration_ms: 200,
        pre_roll_ms: 100,
        hang_time_ms: 800,
        waterfall_fft_size: 16384,
        waterfall_size: 1024,
        waterfall_compression: "zstd".to_string(),
        waterfall_fps: 20,
        ..SystemSettings::default()
    };

    (dir, config, radio_cfg, slots, settings)
}

#[tokio::test]
async fn test_iq_source_eof_flushes_open_recording_and_marks_offline() {
    let (_dir, config, radio_cfg, slots, settings) = setup_test_env();
    let subs: Vec<SubChannelConfig> = slots
        .iter()
        .map(|s| SubChannelConfig {
            name: Some(s.name.clone()),
            frequency_hz: s.frequency_hz,
            modulation: s.modulation,
            squelch_threshold: Some(s.squelch_threshold),
        })
        .collect();
    let tuner_center_hz = compute_tuner_center(&subs, radio_cfg.sample_rate).expect("tuner center");

    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg.clone(),
        slots.clone(),
        settings,
    ));

    let source = SyntheticIqSource::new_three_channel_fm(
        tuner_center_hz,
        radio_cfg.sample_rate,
        &[434_650_000, 434_750_000, 434_850_000],
        500,
        50,
        None,
    );

    engine
        .run_iq_cycle(Box::new(source))
        .await
        .expect("run_iq_cycle should succeed on clean EOF");

    let status = engine.status().await;
    assert!(
        !status.hardware_connected,
        "hardware_connected must become false after IQ EOF"
    );
    assert!(!status.is_running, "is_running must be false after EOF");
    assert!(!status.is_recording, "is_recording must be false after EOF");

    let conn = open_connection(&config.db_path).expect("open_connection");
    let mut stmt = conn
        .prepare(
            "SELECT frequency_hz, file_path, duration_sec FROM transmissions ORDER BY frequency_hz",
        )
        .expect("prepare");
    let rows: Vec<(u64, String, f64)> = stmt
        .query_map([], |r| {
            let f: i64 = r.get(0)?;
            Ok((f as u64, r.get(1)?, r.get(2)?))
        })
        .expect("query")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect");

    assert_eq!(
        rows.len(),
        3,
        "all 3 active channels should flush on IQ EOF; got {rows:?}"
    );
    for (freq, file_path, duration) in &rows {
        assert!(
            *duration >= 0.2,
            "flushed duration for {freq} too short: {duration}"
        );
        assert!(
            Path::new(file_path).exists(),
            "flushed audio file missing: {file_path}"
        );
    }
}

#[tokio::test]
async fn test_ws_live_auth_telemetry_audio_and_waterfall_frames() {
    let (_dir, config, radio_cfg, slots, settings) = setup_test_env();
    let subs: Vec<SubChannelConfig> = slots
        .iter()
        .map(|s| SubChannelConfig {
            name: Some(s.name.clone()),
            frequency_hz: s.frequency_hz,
            modulation: s.modulation,
            squelch_threshold: Some(s.squelch_threshold),
        })
        .collect();
    let expected_center = compute_tuner_center(&subs, radio_cfg.sample_rate).expect("tuner center");

    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg.clone(),
        slots.clone(),
        settings,
    ));
    let state = AppState::new(config.clone(), true, engine.clone());
    let router = build_router(state);

    // Verify static UI `/` serves embedded HTML and `/ws/unknown` returns 404 JSON
    let root_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("root request");
    assert_eq!(root_resp.status(), StatusCode::OK);
    let root_body = root_resp.into_body().collect().await.unwrap().to_bytes();
    let root_html = String::from_utf8_lossy(&root_body);
    assert!(
        root_html.to_ascii_lowercase().contains("<!doctype html") || root_html.contains("<html"),
        "expected embedded HTML on `/`"
    );

    let ws_unknown_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/ws/unknown")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("ws unknown request");
    assert_eq!(ws_unknown_resp.status(), StatusCode::NOT_FOUND);

    // Spawn real TCP server for WebSocket integration test
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local_addr");
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let ws_url = format!("ws://{addr}/ws/live");
    let (mut ws_stream, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .expect("connect websocket");

    let token = create_access_token("admin", 1, false, &config).expect("create token");
    ws_stream
        .send(WsMessage::Text(
            json!({"type": "auth", "token": token}).to_string(),
        ))
        .await
        .expect("send auth");
    ws_stream
        .send(WsMessage::Text(
            json!({"type": "set_unsquelched", "unsquelched": true}).to_string(),
        ))
        .await
        .expect("send set_unsquelched");
    ws_stream
        .send(WsMessage::Text(
            json!({"type": "set_waterfall", "enabled": true}).to_string(),
        ))
        .await
        .expect("send set_waterfall");

    // Wait briefly for WS auth + subscription to settle before pumping IQ chunks
    tokio::time::sleep(Duration::from_millis(50)).await;

    let source = SyntheticIqSource::new_three_channel_fm(
        expected_center,
        radio_cfg.sample_rate,
        &[434_650_000, 434_750_000, 434_850_000],
        400,
        50,
        Some(Duration::from_millis(25)),
    );
    let ingest_engine = engine.clone();
    let ingest_task =
        tokio::spawn(async move { ingest_engine.run_iq_cycle(Box::new(source)).await });

    let mut saw_auth_ok = false;
    let mut saw_live_telemetry = false;
    let mut saw_audio_frame = false;
    let mut saw_waterfall_frame = false;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !(saw_auth_ok && saw_live_telemetry && saw_audio_frame && saw_waterfall_frame) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for WS frames: auth_ok={saw_auth_ok}, telemetry={saw_live_telemetry}, audio={saw_audio_frame}, waterfall={saw_waterfall_frame}");

        let next = tokio::time::timeout(remaining, ws_stream.next())
            .await
            .expect("ws frame timeout");
        let Some(Ok(msg)) = next else {
            panic!("websocket closed unexpectedly before all frames arrived");
        };

        match msg {
            WsMessage::Text(text) => {
                let val: Value = serde_json::from_str(&text).expect("valid ws json");
                match val["type"].as_str() {
                    Some("auth_ok") => {
                        assert_eq!(val["authenticated"], true);
                        saw_auth_ok = true;
                    }
                    Some("telemetry") if val["hardware_connected"] == true => {
                        assert_eq!(val["tuner_center_hz"], expected_center);
                        let channels = val["channels"].as_array().expect("channels array");
                        assert_eq!(channels.len(), 3);
                        assert!(val["rf_rssi_dbfs"].is_number());
                        assert!(val["squelch_metric_dbfs"].is_number());
                        assert!(val["rssi_dbfs"].is_number());
                        saw_live_telemetry = true;
                    }
                    _ => {}
                }
            }
            WsMessage::Binary(bin) => {
                assert!(!bin.is_empty());
                match bin[0] {
                    0x01 => {
                        assert!(bin.len() > 2, "0x01 audio frame must contain PCM bytes");
                        assert_eq!(bin[1], 0, "focused slot should be 0");
                        assert_eq!((bin.len() - 2) % 2, 0, "PCM payload must be i16 LE");
                        saw_audio_frame = true;
                    }
                    0x03 => {
                        assert!(bin.len() > 2, "0x03 audio frame must contain μ-law bytes");
                        assert_eq!(bin[1], 0, "focused slot should be 0");
                        saw_audio_frame = true;
                    }
                    0x02 => {
                        assert!(
                            bin.len() > 24,
                            "0x02 waterfall frame must include 24-byte header"
                        );
                        let center = u64::from_le_bytes(bin[1..9].try_into().unwrap());
                        let sr = u32::from_le_bytes(bin[9..13].try_into().unwrap());
                        let bins_count = u16::from_le_bytes(bin[21..23].try_into().unwrap());
                        let compression = bin[23];
                        assert_eq!(center, expected_center);
                        assert_eq!(sr, radio_cfg.sample_rate);
                        assert_eq!(bins_count, 1024);
                        assert_eq!(compression, 1);
                        let raw_bins = zstd::decode_all(&bin[24..]).expect("valid zstd payload");
                        assert_eq!(raw_bins.len(), 1024);
                        saw_waterfall_frame = true;
                    }
                    other => panic!("unexpected binary frame tag 0x{other:02x}"),
                }
            }
            _ => {}
        }
    }

    let _ = ingest_task.await;
    let _ = ws_stream.close(None).await;
    server_handle.abort();
}

struct FlaggingIqSource {
    read_called: Arc<AtomicBool>,
    shutdown_called: Arc<AtomicBool>,
}

#[axum::async_trait]
impl IqSource for FlaggingIqSource {
    async fn read_iq(&mut self, _buf: &mut [u8]) -> anyhow::Result<usize> {
        self.read_called.store(true, Ordering::SeqCst);
        Ok(0)
    }

    async fn shutdown(&mut self) {
        self.shutdown_called.store(true, Ordering::SeqCst);
    }
}

struct BlockingAfterChunksIqSource {
    inner: SyntheticIqSource,
    exhausted_notify: Arc<tokio::sync::Notify>,
    release_notify: Arc<tokio::sync::Notify>,
    shutdown_called: Arc<AtomicBool>,
}

#[axum::async_trait]
impl IqSource for BlockingAfterChunksIqSource {
    async fn read_iq(&mut self, buf: &mut [u8]) -> anyhow::Result<usize> {
        let n = self.inner.read_iq(buf).await?;
        if n > 0 {
            return Ok(n);
        }
        self.exhausted_notify.notify_waiters();
        self.release_notify.notified().await;
        Ok(0)
    }

    async fn shutdown(&mut self) {
        self.shutdown_called.store(true, Ordering::SeqCst);
        self.release_notify.notify_waiters();
    }
}

#[tokio::test]
async fn test_stale_rf_generation_aborts_iq_cycle_before_dsp() {
    let (_dir, config, mut radio_cfg, mut slots, settings) = setup_test_env();
    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg.clone(),
        slots.clone(),
        settings,
    ));

    // Simulate supervisor snapshotting generation 0 while probe/spawn runs, then
    // apply_radio_config advancing RF hardware config to generation 1 before run_iq_cycle starts.
    radio_cfg.frequency_hz = 435_000_000;
    slots[0].frequency_hz = 435_000_000;
    engine
        .apply_radio_config(radio_cfg, slots)
        .await
        .expect("apply_radio_config");

    let read_called = Arc::new(AtomicBool::new(false));
    let shutdown_called = Arc::new(AtomicBool::new(false));
    let stale_source = FlaggingIqSource {
        read_called: Arc::clone(&read_called),
        shutdown_called: Arc::clone(&shutdown_called),
    };

    engine
        .run_iq_cycle_with_expected_generation(Box::new(stale_source), Some(0))
        .await
        .expect("stale generation cycle should abort cleanly");

    assert!(
        !read_called.load(Ordering::SeqCst),
        "stale IQ source must not be read or fed into DSP"
    );
    assert!(
        shutdown_called.load(Ordering::SeqCst),
        "stale IQ source must be shut down on abort"
    );

    let status = engine.status().await;
    assert!(!status.hardware_connected);
    assert!(!status.is_running);

    let conn = open_connection(&config.db_path).expect("open_connection");
    let tx_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transmissions", [], |r| r.get(0))
        .expect("count transmissions");
    assert_eq!(tx_count, 0);
}

#[tokio::test]
async fn test_request_shutdown_flushes_open_recording_and_exits_cleanly() {
    let (_dir, config, radio_cfg, slots, settings) = setup_test_env();
    let subs: Vec<SubChannelConfig> = slots
        .iter()
        .map(|s| SubChannelConfig {
            name: Some(s.name.clone()),
            frequency_hz: s.frequency_hz,
            modulation: s.modulation,
            squelch_threshold: Some(s.squelch_threshold),
        })
        .collect();
    let tuner_center_hz = compute_tuner_center(&subs, radio_cfg.sample_rate).expect("tuner center");

    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg.clone(),
        slots.clone(),
        settings,
    ));

    let exhausted_notify = Arc::new(tokio::sync::Notify::new());
    let release_notify = Arc::new(tokio::sync::Notify::new());
    let shutdown_called = Arc::new(AtomicBool::new(false));
    let source = BlockingAfterChunksIqSource {
        inner: SyntheticIqSource::new_three_channel_fm(
            tuner_center_hz,
            radio_cfg.sample_rate,
            &[434_650_000, 434_750_000, 434_850_000],
            400,
            50,
            None,
        ),
        exhausted_notify: Arc::clone(&exhausted_notify),
        release_notify: Arc::clone(&release_notify),
        shutdown_called: Arc::clone(&shutdown_called),
    };

    let ingest_engine = Arc::clone(&engine);
    let ingest_task =
        tokio::spawn(async move { ingest_engine.run_iq_cycle(Box::new(source)).await });

    // Wait until synthetic chunks have been read and the source is blocking on live stream.
    tokio::time::timeout(Duration::from_secs(10), exhausted_notify.notified())
        .await
        .expect("source should finish initial chunks");
    tokio::time::sleep(Duration::from_millis(100)).await;

    engine.request_shutdown();

    let join_res = tokio::time::timeout(Duration::from_secs(10), ingest_task)
        .await
        .expect("request_shutdown should unblock run_iq_cycle promptly")
        .expect("ingest task join");
    join_res.expect("run_iq_cycle should exit cleanly on shutdown");

    assert!(
        shutdown_called.load(Ordering::SeqCst),
        "IQ source shutdown must be invoked on graceful shutdown"
    );

    let status = engine.status().await;
    assert!(!status.hardware_connected);
    assert!(!status.is_running);
    assert!(!status.is_recording);

    let conn = open_connection(&config.db_path).expect("open_connection");
    let tx_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transmissions", [], |r| r.get(0))
        .expect("count transmissions");
    assert_eq!(
        tx_count, 3,
        "all 3 active channels should flush to SQLite on request_shutdown"
    );
}

#[tokio::test]
async fn test_waterfall_pauses_without_subscribers_then_resumes_on_reconnect_without_dropping_audio(
) {
    let (_dir, config, radio_cfg, slots, settings) = setup_test_env();
    let subs: Vec<SubChannelConfig> = slots
        .iter()
        .map(|s| SubChannelConfig {
            name: Some(s.name.clone()),
            frequency_hz: s.frequency_hz,
            modulation: s.modulation,
            squelch_threshold: Some(s.squelch_threshold),
        })
        .collect();
    let tuner_center_hz = compute_tuner_center(&subs, radio_cfg.sample_rate).expect("tuner center");

    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg.clone(),
        slots.clone(),
        settings,
    ));

    // Pump 650 ms of synthetic IQ with periodic 50 ms pacing:
    // phase 1 (no subscriber), phase 2 (subscribed) — all 3 audio channels must still record cleanly,
    // and live subscriber receives fresh 0x02 waterfall frames once attached.
    let source = SyntheticIqSource::new_three_channel_fm(
        tuner_center_hz,
        radio_cfg.sample_rate,
        &[434_650_000, 434_750_000, 434_850_000],
        650,
        50,
        Some(Duration::from_millis(25)),
    );

    let ingest_engine = Arc::clone(&engine);
    let ingest_task =
        tokio::spawn(async move { ingest_engine.run_iq_cycle(Box::new(source)).await });

    // Let first ~150 ms process with 0 live subscribers.
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        engine.status().await.hardware_connected,
        "engine must process IQ and update REST status even with 0 WS subscribers"
    );

    // Attach a live subscriber mid-stream and verify waterfall frames arrive cleanly.
    let mut live_rx = engine.subscribe_live();
    let mut saw_wf_after_attach = false;
    let mut saw_audio_after_attach = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !(saw_wf_after_attach && saw_audio_after_attach) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, live_rx.recv()).await {
            Ok(Ok(sdr_server::ws::LiveBroadcastEvent::Waterfall(frame))) => {
                assert!(frame.len() > 24 && frame[0] == 0x02);
                saw_wf_after_attach = true;
            }
            Ok(Ok(sdr_server::ws::LiveBroadcastEvent::Audio { frame, .. })) => {
                assert!(frame.len() > 2 && (frame[0] == 0x01 || frame[0] == 0x03));
                saw_audio_after_attach = true;
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    drop(live_rx);

    assert!(
        saw_wf_after_attach,
        "waterfall frames should start emitting cleanly once a subscriber attaches"
    );
    assert!(
        saw_audio_after_attach,
        "audio frames should stream once a subscriber attaches"
    );

    ingest_task
        .await
        .expect("join")
        .expect("run_iq_cycle exits cleanly");

    let conn = open_connection(&config.db_path).expect("open_connection");
    let tx_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transmissions", [], |r| r.get(0))
        .expect("count transmissions");
    assert_eq!(
        tx_count, 3,
        "recording pipeline must record all 3 channels even when waterfall started idle"
    );
}

#[tokio::test]
async fn test_auto_focus_switches_live_audio_and_telemetry_slot_when_secondary_channel_speaks() {
    let (_dir, config, radio_cfg, slots, settings) = setup_test_env();
    let subs: Vec<SubChannelConfig> = slots
        .iter()
        .map(|s| SubChannelConfig {
            name: Some(s.name.clone()),
            frequency_hz: s.frequency_hz,
            modulation: s.modulation,
            squelch_threshold: Some(s.squelch_threshold),
        })
        .collect();
    let tuner_center_hz = compute_tuner_center(&subs, radio_cfg.sample_rate).expect("tuner center");

    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg.clone(),
        slots.clone(),
        settings,
    ));
    let mut live_rx = engine.subscribe_live();

    // Only secondary slot 1 (434.750 MHz) transmits while initial focused slot 0 stays silent.
    let source = SyntheticIqSource::new_three_channel_fm(
        tuner_center_hz,
        radio_cfg.sample_rate,
        &[434_750_000],
        400,
        50,
        Some(Duration::from_millis(20)),
    );

    let ingest_engine = Arc::clone(&engine);
    let ingest_task =
        tokio::spawn(async move { ingest_engine.run_iq_cycle(Box::new(source)).await });

    let mut saw_focused_slot_1_telem = false;
    let mut saw_audio_slot_1 = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while !(saw_focused_slot_1_telem && saw_audio_slot_1) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, live_rx.recv()).await {
            Ok(Ok(sdr_server::ws::LiveBroadcastEvent::Telemetry(json_str))) => {
                let val: Value = serde_json::from_str(&json_str).expect("valid telemetry json");
                if val["hardware_connected"] == true && val["focused_slot"] == 1 {
                    saw_focused_slot_1_telem = true;
                }
            }
            Ok(Ok(sdr_server::ws::LiveBroadcastEvent::Audio { slot, frame, .. })) => {
                if slot == 1
                    && matches!(frame.first().copied(), Some(0x01) | Some(0x03))
                    && frame.get(1).copied() == Some(1)
                {
                    saw_audio_slot_1 = true;
                }
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    drop(live_rx);

    assert!(
        saw_focused_slot_1_telem,
        "telemetry focused_slot must auto-switch to active secondary slot 1"
    );
    assert!(
        saw_audio_slot_1,
        "binary 0x01/0x03 live audio must auto-switch to active secondary slot 1"
    );

    ingest_task
        .await
        .expect("join")
        .expect("run_iq_cycle exits cleanly");
}

#[test]
fn test_build_rtl_sdr_args_manual_zero_gain_avoids_auto_agc() {
    let mut cfg = RadioConfig {
        gain_mode: "manual".to_string(),
        rf_gain: 0.0,
        ..Default::default()
    };
    let args_zero = build_rtl_sdr_args(&cfg, 118_250_000);
    let idx = args_zero.iter().position(|a| a == "-g").expect("-g flag");
    assert_eq!(args_zero[idx + 1], "0.1");

    cfg.rf_gain = 19.7;
    let args_manual = build_rtl_sdr_args(&cfg, 118_250_000);
    let idx = args_manual.iter().position(|a| a == "-g").expect("-g flag");
    assert_eq!(args_manual[idx + 1], "19.7");

    cfg.gain_mode = "auto".to_string();
    cfg.rf_gain = 0.0;
    let args_auto = build_rtl_sdr_args(&cfg, 118_250_000);
    let idx = args_auto.iter().position(|a| a == "-g").expect("-g flag");
    assert_eq!(args_auto[idx + 1], "0");
}

#[tokio::test]
async fn test_intentional_channel_switch_restart_does_not_broadcast_hardware_offline() {
    let (_dir, config, mut radio_cfg, mut slots, settings) = setup_test_env();
    let subs: Vec<SubChannelConfig> = slots
        .iter()
        .map(|s| SubChannelConfig {
            name: Some(s.name.clone()),
            frequency_hz: s.frequency_hz,
            modulation: s.modulation,
            squelch_threshold: Some(s.squelch_threshold),
        })
        .collect();
    let tuner_center_hz = compute_tuner_center(&subs, radio_cfg.sample_rate).expect("tuner center");

    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg.clone(),
        slots.clone(),
        settings,
    ));
    let mut live_rx = engine.subscribe_live();

    let exhausted_notify = Arc::new(tokio::sync::Notify::new());
    let release_notify = Arc::new(tokio::sync::Notify::new());
    let shutdown_called = Arc::new(AtomicBool::new(false));
    let source = BlockingAfterChunksIqSource {
        inner: SyntheticIqSource::new_three_channel_fm(
            tuner_center_hz,
            radio_cfg.sample_rate,
            &[434_650_000],
            150,
            50,
            None,
        ),
        exhausted_notify: Arc::clone(&exhausted_notify),
        release_notify: Arc::clone(&release_notify),
        shutdown_called: Arc::clone(&shutdown_called),
    };

    let ingest_engine = Arc::clone(&engine);
    let ingest_task = tokio::spawn(async move {
        ingest_engine
            .run_iq_cycle_with_expected_generation(Box::new(source), Some(0))
            .await
    });

    tokio::time::timeout(Duration::from_secs(5), exhausted_notify.notified())
        .await
        .expect("source should emit initial chunks");

    // Simulate switching to 118.200 MHz Airband (triggers pending_restart + rf_generation bump).
    radio_cfg.frequency_hz = 118_200_000;
    radio_cfg.modulation = Modulation::Am;
    slots = vec![ActiveChannelSlot {
        slot: 0,
        preset_id: Some(2),
        name: "118.200 AM".to_string(),
        frequency_hz: 118_200_000,
        modulation: Modulation::Am,
        squelch_threshold: -42.0,
        is_focused: true,
    }];
    engine
        .apply_radio_config(radio_cfg, slots)
        .await
        .expect("apply_radio_config");
    release_notify.notify_waiters();

    ingest_task
        .await
        .expect("join")
        .expect("retune exit should succeed");

    // Verify no hardware_connected: false telemetry event was emitted during intentional restart.
    let mut saw_offline_telemetry = false;
    while let Ok(ev) = live_rx.try_recv() {
        if let sdr_server::ws::LiveBroadcastEvent::Telemetry(json_str) = ev {
            let val: Value = serde_json::from_str(&json_str).expect("valid telemetry json");
            if val["hardware_connected"] == false {
                saw_offline_telemetry = true;
            }
        }
    }
    assert!(
        !saw_offline_telemetry,
        "intentional channel switch must not flash hardware_connected: false / NoDeviceModal"
    );
    assert!(
        engine.status().await.hardware_connected,
        "hardware_connected should remain true while retuning"
    );
}
