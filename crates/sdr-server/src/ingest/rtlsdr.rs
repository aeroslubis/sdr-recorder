//! RTL-SDR `rtl_sdr` IQ subprocess ingest, `rtl_test`/`rtl_biast`, `USBDEVFS_RESET`,
//! rotating `dongle.log`, and 1.5s USB reconnection loop.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use chrono::{Local, Utc};
use rusqlite::{params, OptionalExtension};
use sdr_core::config::AppConfig;
use sdr_core::db::open_connection;
use sdr_core::dsp::fft::WaterfallProcessor;
use sdr_core::dsp::iq::{remove_dc_offset, u8_iq_to_complex_with_clip_count};
use sdr_core::dsp::pipeline::{ChannelTelemetry, MultiChannelDsp};
use sdr_core::dsp::planner::compute_tuner_center;
use sdr_core::dsp::squelch::SquelchState;
use sdr_core::models::{ActiveChannelSlot, RadioConfig, SubChannelConfig, SystemSettings};
use sdr_core::storage::audio_writer::save_transmission;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{broadcast, mpsc, oneshot, Notify};
use tokio::task::JoinHandle;

use crate::ingest::live_audio::LiveAudioEncoder;
use crate::state::{
    enumerate_rtl_test_devices, AutoSquelchResult, RadioDeviceInfo, ReceiverController,
    ReceiverStatus, RestartStatus,
};
use crate::ws::{LiveBroadcastEvent, TelemetryPayload};

const DONGLE_LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;
const DONGLE_LOG_BACKUP_COUNT: usize = 3;
const RECONNECT_DELAY: Duration = Duration::from_millis(1500);
const IQ_CHUNK_MS: usize = 50;
const TELEMETRY_INTERVAL: Duration = Duration::from_millis(95);
const LIVE_BROADCAST_CAPACITY: usize = 256;
/// While a conversation is open, throttle waterfall/telemetry so live audio keeps priority
/// on slow or high-latency links (for example WireGuard over the internet).
const AUDIO_ACTIVE_TELEMETRY_INTERVAL: Duration = Duration::from_millis(250);
const AUDIO_ACTIVE_WATERFALL_FPS: u32 = 8;

nix::ioctl_none_bad!(usbdevfs_reset, 0x5514);

/// Abstract IQ byte stream source (real `rtl_sdr` subprocess or synthetic mock for tests).
#[axum::async_trait]
pub trait IqSource: Send + Sync {
    /// Read raw unsigned 8-bit interleaved `[I, Q, ...]` bytes into `buf`. Returns `Ok(0)` on EOF.
    async fn read_iq(&mut self, buf: &mut [u8]) -> anyhow::Result<usize>;

    /// Perform clean shutdown/termination of the IQ source.
    async fn shutdown(&mut self) {}
}

/// Real `rtl_sdr` subprocess stdout IQ source with `kill_on_drop` and stderr logging.
pub struct RtlSdrIqSource {
    child: Child,
    stdout: ChildStdout,
    stderr_task: Option<JoinHandle<()>>,
}

impl RtlSdrIqSource {
    /// Spawn `rtl_sdr` streaming raw 8-bit IQ to stdout (`-`).
    pub async fn spawn(config: &RadioConfig, tuner_center_hz: u64) -> anyhow::Result<Self> {
        let bin = find_binary_in_path("rtl_sdr")
            .ok_or_else(|| anyhow::anyhow!("rtl_sdr binary not found in PATH"))?;
        let args = build_rtl_sdr_args(config, tuner_center_hz);

        let mut cmd = Command::new(bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().context("failed to spawn rtl_sdr subprocess")?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("rtl_sdr stdout pipe missing"))?;
        let stderr_task = child.stderr.take().map(|stderr| {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        tracing::warn!(target: "backend.sdr.dongle", "rtl_sdr stderr: {trimmed}");
                    }
                }
            })
        });

        Ok(Self {
            child,
            stdout,
            stderr_task,
        })
    }
}

impl Drop for RtlSdrIqSource {
    fn drop(&mut self) {
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
    }
}

#[axum::async_trait]
impl IqSource for RtlSdrIqSource {
    async fn read_iq(&mut self, buf: &mut [u8]) -> anyhow::Result<usize> {
        let n = self.stdout.read(buf).await?;
        Ok(n)
    }

    async fn shutdown(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        if let Some(mut task) = self.stderr_task.take() {
            if tokio::time::timeout(Duration::from_millis(250), &mut task)
                .await
                .is_err()
            {
                task.abort();
            }
        }
    }
}

/// Build CLI arguments for `rtl_sdr` matching Spec Section 5.2.
pub fn build_rtl_sdr_args(cfg: &RadioConfig, tuner_center_hz: u64) -> Vec<String> {
    let gain_arg = if cfg.gain_mode.eq_ignore_ascii_case("auto") {
        "0".to_string()
    } else if cfg.rf_gain <= 0.05 {
        // `rtl_sdr -g 0` enables hardware AGC; `0.1` forces manual gain mode and snaps to 0.0 dB.
        "0.1".to_string()
    } else {
        format!("{:.1}", cfg.rf_gain)
    };

    let mut args = vec![
        "-d".to_string(),
        cfg.device_index.to_string(),
        "-f".to_string(),
        tuner_center_hz.to_string(),
        "-s".to_string(),
        cfg.sample_rate.to_string(),
        "-g".to_string(),
        gain_arg,
        "-p".to_string(),
        cfg.ppm_offset.to_string(),
    ];

    if cfg.direct_sampling > 0 {
        args.push("-D".to_string());
        args.push(cfg.direct_sampling.to_string());
    }

    args.push("-".to_string());
    args
}

/// Thread-safe rotating logger writing to `<storage_dir>/logs/dongle.log` (5 MB, 3 backups).
#[derive(Debug, Clone)]
pub struct DongleLogger {
    log_path: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl DongleLogger {
    /// Create a rotating dongle logger targeting `<storage_dir>/logs/dongle.log`.
    pub fn new(storage_dir: &Path) -> Self {
        let log_dir = storage_dir.join("logs");
        let _ = fs::create_dir_all(&log_dir);
        Self {
            log_path: log_dir.join("dongle.log"),
            lock: Arc::new(Mutex::new(())),
        }
    }

    /// Log an informational dongle lifecycle event.
    pub fn info(&self, msg: &str) {
        tracing::info!(target: "sdr.dongle", "{msg}");
        self.write_line("INFO", msg);
    }

    /// Log a warning dongle lifecycle event.
    pub fn warn(&self, msg: &str) {
        tracing::warn!(target: "sdr.dongle", "{msg}");
        self.write_line("WARN", msg);
    }

    /// Log an error dongle lifecycle event.
    pub fn error(&self, msg: &str) {
        tracing::error!(target: "sdr.dongle", "{msg}");
        self.write_line("ERROR", msg);
    }

    fn write_line(&self, level: &str, msg: &str) {
        let _guard = self.lock.lock().expect("dongle logger lock poisoned");
        if let Some(parent) = self.log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        self.rotate_if_needed();

        let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
        let line = format!("[{ts}] [{level}] [sdr.dongle] {msg}\n");
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn rotate_if_needed(&self) {
        let Ok(meta) = fs::metadata(&self.log_path) else {
            return;
        };
        if meta.len() < DONGLE_LOG_MAX_BYTES {
            return;
        }

        for idx in (1..DONGLE_LOG_BACKUP_COUNT).rev() {
            let src = backup_path(&self.log_path, idx);
            let dst = backup_path(&self.log_path, idx + 1);
            if src.exists() {
                let _ = fs::rename(&src, &dst);
            }
        }
        let first_backup = backup_path(&self.log_path, 1);
        let _ = fs::rename(&self.log_path, first_backup);
    }
}

fn backup_path(base: &Path, idx: usize) -> PathBuf {
    PathBuf::from(format!("{}.{}", base.display(), idx))
}

#[derive(Debug)]
enum DspWork {
    IqChunk(Vec<u8>),
    UpdateSquelch {
        slot: u8,
        threshold_dbfs: f64,
    },
    SetFocus {
        slot: u8,
    },
    UpdateSettings {
        settings: SystemSettings,
    },
    SetWaterfallView {
        start_ratio: f64,
        end_ratio: f64,
    },
    ReconfigureChannels {
        tuner_center_hz: u64,
        sample_rate: u32,
        channels: Vec<ActiveChannelSlot>,
        active_channel_id: Option<i64>,
        active_channel_name: Option<String>,
    },
    FlushAndFinish,
}

#[derive(Debug)]
struct SharedEngineState {
    radio_config: RadioConfig,
    channels: Vec<ActiveChannelSlot>,
    system_settings: SystemSettings,
    focused_slot: u8,
    tuner_center_hz: Option<u64>,
    active_channel_id: Option<i64>,
    active_channel_name: Option<String>,
    waterfall_view: (f64, f64),
    status: ReceiverStatus,
    active_dsp_tx: Option<mpsc::Sender<DspWork>>,
    rf_generation: u64,
    pending_restart: bool,
    pending_usb_reset: bool,
}

/// Live RTL-SDR IQ ingest engine implementing [`ReceiverController`].
pub struct IngestEngine {
    config: AppConfig,
    dongle_logger: DongleLogger,
    shared: Arc<Mutex<SharedEngineState>>,
    live_tx: broadcast::Sender<LiveBroadcastEvent>,
    restart_notify: Arc<Notify>,
    shutdown_flag: Arc<AtomicBool>,
    shutdown_notify: Arc<Notify>,
}

impl IngestEngine {
    /// Construct an [`IngestEngine`] from initial persisted database configuration.
    pub fn new(
        config: AppConfig,
        radio_config: RadioConfig,
        channels: Vec<ActiveChannelSlot>,
        system_settings: SystemSettings,
    ) -> Self {
        let dongle_logger = DongleLogger::new(&config.storage_dir);
        let (live_tx, _) = broadcast::channel(LIVE_BROADCAST_CAPACITY);

        let effective_slots = build_effective_slots(&channels, &radio_config);
        let focused_slot = effective_slots
            .iter()
            .find(|c| c.is_focused)
            .or_else(|| effective_slots.first())
            .map(|c| c.slot)
            .unwrap_or(0);
        let tuner_center_hz = compute_center_from_slots(&effective_slots, &radio_config);
        let active_channel_id = effective_slots
            .iter()
            .find(|c| c.is_focused)
            .or_else(|| effective_slots.first())
            .and_then(|c| c.preset_id);
        let active_channel_name = lookup_preset_name(&config.db_path, active_channel_id);

        let initial_status = ReceiverStatus {
            hardware_connected: false,
            is_running: false,
            is_recording: false,
            adc_overload: false,
            last_rssi: -100.0,
            squelch_state: "CLOSED".to_string(),
            tuner_center_hz,
            focused_slot,
            active_channel_id,
            active_channel_name: active_channel_name.clone(),
            channels: initial_channel_telemetry(&effective_slots),
        };

        Self {
            config,
            dongle_logger,
            shared: Arc::new(Mutex::new(SharedEngineState {
                radio_config,
                channels,
                system_settings,
                focused_slot,
                tuner_center_hz,
                active_channel_id,
                active_channel_name,
                waterfall_view: (0.0, 1.0),
                status: initial_status,
                active_dsp_tx: None,
                rf_generation: 0,
                pending_restart: false,
                pending_usb_reset: false,
            })),
            live_tx,
            restart_notify: Arc::new(Notify::new()),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            shutdown_notify: Arc::new(Notify::new()),
        }
    }

    /// Subscribe to live telemetry, audio (`0x01`), and waterfall (`0x02`) broadcast frames.
    pub fn subscribe_live(&self) -> broadcast::Receiver<LiveBroadcastEvent> {
        self.live_tx.subscribe()
    }

    /// Start the background RTL-SDR supervisor and 1.5s USB reconnect loop.
    pub fn start(self: &Arc<Self>) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            engine.supervisor_loop().await;
        })
    }

    /// Request graceful shutdown of the supervisor and any active `rtl_sdr` process.
    pub fn request_shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::SeqCst);
        self.shutdown_notify.notify_waiters();
        self.restart_notify.notify_waiters();
    }

    async fn supervisor_loop(&self) {
        let mut logged_unavailable = false;

        while !self.shutdown_flag.load(Ordering::SeqCst) {
            let (radio_cfg, tuner_center_hz, pending_usb_reset, spawn_gen) = {
                let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
                guard.pending_restart = false;
                let usb_reset = std::mem::take(&mut guard.pending_usb_reset);
                let center = compute_center_from_slots(&guard.channels, &guard.radio_config)
                    .unwrap_or(guard.radio_config.frequency_hz);
                (
                    guard.radio_config.clone(),
                    center,
                    usb_reset,
                    guard.rf_generation,
                )
            };

            if pending_usb_reset {
                let idx = radio_cfg.device_index;
                let logger = self.dongle_logger.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    reset_rtl_sdr_usb_dongle(idx, &logger);
                })
                .await;
                tokio::time::sleep(Duration::from_millis(350)).await;
                if self.shutdown_flag.load(Ordering::SeqCst) {
                    break;
                }
                if self.is_rf_generation_stale(spawn_gen) {
                    continue;
                }
            }

            let hw_ok =
                tokio::task::spawn_blocking(move || is_hardware_available(radio_cfg.device_index))
                    .await
                    .unwrap_or(false);

            if self.shutdown_flag.load(Ordering::SeqCst) {
                break;
            }
            if self.is_rf_generation_stale(spawn_gen) {
                continue;
            }

            if !hw_ok {
                if !logged_unavailable {
                    self.dongle_logger.warn(&format!(
                        "RTL-SDR dongle unavailable on device_index={}. Waiting for reconnect.",
                        radio_cfg.device_index
                    ));
                    logged_unavailable = true;
                }
                self.mark_offline_and_broadcast();
                let restart_notified = self.restart_notify.notified();
                let shutdown_notified = self.shutdown_notify.notified();
                tokio::pin!(restart_notified);
                tokio::pin!(shutdown_notified);
                if self.shutdown_flag.load(Ordering::SeqCst) {
                    break;
                }
                if self.is_rf_generation_stale(spawn_gen) {
                    continue;
                }
                tokio::select! {
                    _ = tokio::time::sleep(RECONNECT_DELAY) => {}
                    _ = &mut restart_notified => {}
                    _ = &mut shutdown_notified => break,
                }
                continue;
            }

            logged_unavailable = false;
            if radio_cfg.bias_tee == 1 {
                let idx = radio_cfg.device_index;
                let logger = self.dongle_logger.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    activate_bias_tee(idx, &logger);
                })
                .await;
                if self.shutdown_flag.load(Ordering::SeqCst) {
                    break;
                }
                if self.is_rf_generation_stale(spawn_gen) {
                    continue;
                }
            }

            self.dongle_logger.info(&format!(
                "Starting rtl_sdr on device_index={} center={} Hz rate={} Hz",
                radio_cfg.device_index, tuner_center_hz, radio_cfg.sample_rate
            ));

            match RtlSdrIqSource::spawn(&radio_cfg, tuner_center_hz).await {
                Ok(mut source) => {
                    if self.shutdown_flag.load(Ordering::SeqCst) {
                        source.shutdown().await;
                        break;
                    }
                    if self.is_rf_generation_stale(spawn_gen) {
                        self.dongle_logger.info(&format!(
                            "Aborting stale rtl_sdr spawn (gen={spawn_gen}); RF config changed mid-startup"
                        ));
                        source.shutdown().await;
                        continue;
                    }
                    if let Err(err) = self
                        .run_iq_cycle_with_expected_generation(Box::new(source), Some(spawn_gen))
                        .await
                    {
                        self.dongle_logger
                            .warn(&format!("rtl_sdr ingest cycle ended with error: {err}"));
                    }
                }
                Err(err) => {
                    self.dongle_logger
                        .error(&format!("Failed to spawn rtl_sdr: {err}"));
                    self.mark_offline_and_broadcast();
                }
            }

            if self.shutdown_flag.load(Ordering::SeqCst) {
                break;
            }

            let restart_now = {
                let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
                std::mem::take(&mut guard.pending_restart) || guard.rf_generation != spawn_gen
            };

            if restart_now {
                continue;
            }

            // Unexpected disconnect / stream EOF: attempt USB reset if dongle vanished, then wait 1.5s.
            let idx = radio_cfg.device_index;
            let logger = self.dongle_logger.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if !is_hardware_available(idx) {
                    reset_rtl_sdr_usb_dongle(idx, &logger);
                }
            })
            .await;

            let restart_notified = self.restart_notify.notified();
            let shutdown_notified = self.shutdown_notify.notified();
            tokio::pin!(restart_notified);
            tokio::pin!(shutdown_notified);
            if self.shutdown_flag.load(Ordering::SeqCst) {
                break;
            }
            if self.is_rf_generation_stale(spawn_gen) {
                continue;
            }
            tokio::select! {
                _ = tokio::time::sleep(RECONNECT_DELAY) => {}
                _ = &mut restart_notified => {}
                _ = &mut shutdown_notified => break,
            }
        }
    }

    /// Process a single IQ stream until EOF, error, restart, or shutdown.
    ///
    /// Flushes all open transmissions on exit and marks `hardware_connected = false`.
    pub async fn run_iq_cycle(&self, source: Box<dyn IqSource>) -> anyhow::Result<()> {
        self.run_iq_cycle_with_expected_generation(source, None)
            .await
    }

    /// Process a single IQ stream, aborting immediately before DSP startup if `rf_generation`
    /// has advanced past `expected_generation` (or a restart is already pending).
    pub async fn run_iq_cycle_with_expected_generation(
        &self,
        mut source: Box<dyn IqSource>,
        expected_generation: Option<u64>,
    ) -> anyhow::Result<()> {
        let setup = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            let stale = expected_generation
                .is_some_and(|expected| guard.rf_generation != expected || guard.pending_restart);
            if stale {
                None
            } else {
                guard.pending_restart = false;
                let effective_slots = build_effective_slots(&guard.channels, &guard.radio_config);
                let center = compute_center_from_slots(&effective_slots, &guard.radio_config)
                    .unwrap_or(guard.radio_config.frequency_hz);
                let focused_slot = effective_slots
                    .iter()
                    .find(|s| s.is_focused)
                    .or_else(|| effective_slots.first())
                    .map(|s| s.slot)
                    .unwrap_or(0);
                guard.tuner_center_hz = Some(center);
                guard.focused_slot = focused_slot;
                guard.status.hardware_connected = true;
                guard.status.is_running = true;
                guard.status.is_recording = false;
                guard.status.last_rssi = -100.0;
                guard.status.squelch_state = "CLOSED".to_string();
                guard.status.tuner_center_hz = Some(center);
                guard.status.focused_slot = focused_slot;
                guard.status.active_channel_id = guard.active_channel_id;
                guard.status.active_channel_name = guard.active_channel_name.clone();
                guard.status.channels = initial_channel_telemetry(&effective_slots);

                Some((
                    guard.radio_config.clone(),
                    effective_slots,
                    guard.system_settings.clone(),
                    focused_slot,
                    center,
                    guard.active_channel_id,
                    guard.active_channel_name.clone(),
                    guard.waterfall_view,
                ))
            }
        };

        let Some((
            radio_config,
            effective_slots,
            settings,
            focused_slot,
            tuner_center_hz,
            active_channel_id,
            active_channel_name,
            waterfall_view,
        )) = setup
        else {
            source.shutdown().await;
            return Ok(());
        };

        let sample_rate = radio_config.sample_rate.max(1);
        let chunk_bytes = aligned_iq_chunk_bytes(sample_rate, IQ_CHUNK_MS);
        let (dsp_tx, dsp_rx) = mpsc::channel::<DspWork>(32);

        {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            guard.active_dsp_tx = Some(dsp_tx.clone());
        }
        let active_dsp_guard = ActiveDspGuard {
            shared: Arc::clone(&self.shared),
        };

        // Emit initial online telemetry immediately.
        self.broadcast_current_telemetry();

        let worker_ctx = DspWorkerContext {
            config: self.config.clone(),
            shared: Arc::clone(&self.shared),
            live_tx: self.live_tx.clone(),
            dongle_logger: self.dongle_logger.clone(),
            tuner_center_hz,
            sample_rate,
            slots: effective_slots,
            settings,
            focused_slot,
            active_channel_id,
            active_channel_name,
            waterfall_view,
        };

        let (worker_done_tx, worker_done_rx) = oneshot::channel::<()>();
        std::thread::Builder::new()
            .name("sdr-dsp-worker".into())
            .spawn(move || {
                run_dsp_worker(worker_ctx, dsp_rx);
                let _ = worker_done_tx.send(());
            })
            .context("failed to spawn sdr-dsp-worker thread")?;

        let mut read_buf = vec![0u8; chunk_bytes.max(16_384)];
        let mut pending = Vec::<u8>::with_capacity(chunk_bytes * 2);
        let mut cycle_err: Option<anyhow::Error> = None;

        'iq_loop: loop {
            let restart_notified = self.restart_notify.notified();
            let shutdown_notified = self.shutdown_notify.notified();
            tokio::pin!(restart_notified);
            tokio::pin!(shutdown_notified);

            if self.is_restart_or_shutdown_pending_for(expected_generation) {
                break 'iq_loop;
            }

            tokio::select! {
                _ = &mut restart_notified => {
                    if self.is_restart_or_shutdown_pending_for(expected_generation) {
                        break 'iq_loop;
                    }
                }
                _ = &mut shutdown_notified => {
                    if self.shutdown_flag.load(Ordering::SeqCst) {
                        break 'iq_loop;
                    }
                }
                read_res = source.read_iq(&mut read_buf) => {
                    match read_res {
                        Ok(0) => {
                            let even_len = pending.len() & !1;
                            if even_len > 0 {
                                let tail = pending.drain(..even_len).collect();
                                let _ = dsp_tx.send(DspWork::IqChunk(tail)).await;
                            }
                            break 'iq_loop;
                        }
                        Ok(n) => {
                            pending.extend_from_slice(&read_buf[..n]);
                            if pending.len() >= chunk_bytes {
                                let mut offset = 0usize;
                                while pending.len() - offset >= chunk_bytes {
                                    let block = pending[offset..offset + chunk_bytes].to_vec();
                                    offset += chunk_bytes;
                                    if dsp_tx.send(DspWork::IqChunk(block)).await.is_err() {
                                        break 'iq_loop;
                                    }
                                }
                                let rem = pending.len() - offset;
                                if rem > 0 {
                                    pending.copy_within(offset.., 0);
                                }
                                pending.truncate(rem);
                            }
                        }
                        Err(err) => {
                            self.dongle_logger.warn(&format!("IQ read error: {err}"));
                            cycle_err = Some(err);
                            break 'iq_loop;
                        }
                    }
                }
            }
        }

        drop(active_dsp_guard);

        let _ = dsp_tx.send(DspWork::FlushAndFinish).await;
        drop(dsp_tx);
        let _ = worker_done_rx.await;
        source.shutdown().await;

        let is_intentional_restart =
            !self.shutdown_flag.load(Ordering::SeqCst) && cycle_err.is_none() && {
                let guard = self.shared.lock().expect("ingest shared lock poisoned");
                guard.pending_restart
                    || expected_generation.is_some_and(|expected| guard.rf_generation != expected)
            };

        if is_intentional_restart {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            guard.status.is_recording = false;
            guard.status.adc_overload = false;
            guard.status.squelch_state = "CLOSED".to_string();
        } else {
            self.mark_offline_and_broadcast();
        }

        match cycle_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn is_rf_generation_stale(&self, expected_gen: u64) -> bool {
        let guard = self.shared.lock().expect("ingest shared lock poisoned");
        guard.rf_generation != expected_gen
    }

    fn is_restart_or_shutdown_pending_for(&self, expected_generation: Option<u64>) -> bool {
        if self.shutdown_flag.load(Ordering::SeqCst) {
            return true;
        }
        let guard = self.shared.lock().expect("ingest shared lock poisoned");
        guard.pending_restart
            || expected_generation.is_some_and(|expected| guard.rf_generation != expected)
    }

    fn mark_offline_and_broadcast(&self) {
        let payload = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            guard.status.hardware_connected = false;
            guard.status.is_running = false;
            guard.status.is_recording = false;
            guard.status.adc_overload = false;
            guard.status.squelch_state = "CLOSED".to_string();
            guard.status.last_rssi = -100.0;
            for ch in &mut guard.status.channels {
                ch.squelch_open = false;
                ch.recording = false;
                ch.rf_rssi_dbfs = -100.0;
                ch.squelch_metric_dbfs = -100.0;
                ch.state = SquelchState::Closed;
            }
            build_telemetry_payload(&guard)
        };

        if let Ok(json) = serde_json::to_string(&payload) {
            let _ = self
                .live_tx
                .send(LiveBroadcastEvent::Telemetry(Arc::new(json)));
        }
    }

    fn broadcast_current_telemetry(&self) {
        let payload = {
            let guard = self.shared.lock().expect("ingest shared lock poisoned");
            build_telemetry_payload(&guard)
        };
        if let Ok(json) = serde_json::to_string(&payload) {
            let _ = self
                .live_tx
                .send(LiveBroadcastEvent::Telemetry(Arc::new(json)));
        }
    }
}

#[axum::async_trait]
impl ReceiverController for IngestEngine {
    async fn status(&self) -> ReceiverStatus {
        self.shared
            .lock()
            .expect("ingest shared lock poisoned")
            .status
            .clone()
    }

    async fn apply_radio_config(
        &self,
        config: RadioConfig,
        channels: Vec<ActiveChannelSlot>,
    ) -> anyhow::Result<()> {
        let effective_slots = build_effective_slots(&channels, &config);
        let new_center =
            compute_center_from_slots(&effective_slots, &config).unwrap_or(config.frequency_hz);
        let new_focus = effective_slots
            .iter()
            .find(|c| c.is_focused)
            .or_else(|| effective_slots.first())
            .map(|c| c.slot)
            .unwrap_or(0);
        let active_channel_id = effective_slots
            .iter()
            .find(|c| c.is_focused)
            .or_else(|| effective_slots.first())
            .and_then(|c| c.preset_id);
        let active_channel_name = lookup_preset_name(&self.config.db_path, active_channel_id);

        let (needs_restart, dsp_tx) = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            let old_center = guard
                .tuner_center_hz
                .or_else(|| compute_center_from_slots(&guard.channels, &guard.radio_config))
                .unwrap_or(guard.radio_config.frequency_hz);

            let rf_hw_changed = old_center != new_center
                || guard.radio_config.sample_rate != config.sample_rate
                || (guard.radio_config.rf_gain - config.rf_gain).abs() > 1e-6
                || guard.radio_config.gain_mode != config.gain_mode
                || guard.radio_config.ppm_offset != config.ppm_offset
                || guard.radio_config.bias_tee != config.bias_tee
                || guard.radio_config.direct_sampling != config.direct_sampling
                || guard.radio_config.device_index != config.device_index;

            let timings_changed = guard.radio_config.pre_roll_ms != config.pre_roll_ms
                || guard.radio_config.hang_time_ms != config.hang_time_ms;

            if timings_changed {
                guard.system_settings.pre_roll_ms = config.pre_roll_ms;
                guard.system_settings.hang_time_ms = config.hang_time_ms;
            }

            guard.radio_config = config.clone();
            guard.channels = channels;
            guard.focused_slot = new_focus;
            guard.tuner_center_hz = Some(new_center);
            guard.active_channel_id = active_channel_id;
            guard.active_channel_name = active_channel_name.clone();
            guard.status.tuner_center_hz = Some(new_center);
            guard.status.focused_slot = new_focus;
            guard.status.active_channel_id = active_channel_id;
            guard.status.active_channel_name = active_channel_name.clone();
            guard.status.channels = initial_channel_telemetry(&effective_slots);

            if rf_hw_changed {
                guard.rf_generation = guard.rf_generation.wrapping_add(1);
                guard.pending_restart = true;
            }
            (rf_hw_changed, guard.active_dsp_tx.clone())
        };

        if needs_restart {
            self.restart_notify.notify_waiters();
        } else if let Some(tx) = dsp_tx {
            let _ = tx
                .send(DspWork::ReconfigureChannels {
                    tuner_center_hz: new_center,
                    sample_rate: config.sample_rate,
                    channels: effective_slots,
                    active_channel_id,
                    active_channel_name,
                })
                .await;
            let settings_snapshot = self
                .shared
                .lock()
                .expect("ingest shared lock poisoned")
                .system_settings
                .clone();
            let _ = tx
                .send(DspWork::UpdateSettings {
                    settings: settings_snapshot,
                })
                .await;
        } else {
            self.broadcast_current_telemetry();
        }

        Ok(())
    }

    async fn set_focus(&self, slot: u8) -> anyhow::Result<()> {
        let dsp_tx = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            guard.focused_slot = slot;
            for ch in &mut guard.channels {
                ch.is_focused = ch.slot == slot;
            }
            guard.status.focused_slot = slot;
            guard.active_dsp_tx.clone()
        };

        if let Some(tx) = dsp_tx {
            let _ = tx.send(DspWork::SetFocus { slot }).await;
        } else {
            self.broadcast_current_telemetry();
        }
        Ok(())
    }

    async fn update_squelch(&self, slot: u8, threshold_dbfs: f64) -> anyhow::Result<()> {
        let dsp_tx = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            if let Some(ch) = guard.channels.iter_mut().find(|c| c.slot == slot) {
                ch.squelch_threshold = threshold_dbfs;
            }
            if slot == 0 {
                guard.radio_config.squelch_threshold = threshold_dbfs;
            }
            if let Some(ch) = guard.status.channels.iter_mut().find(|c| c.slot == slot) {
                ch.squelch_threshold = threshold_dbfs as f32;
            }
            guard.active_dsp_tx.clone()
        };

        if let Some(tx) = dsp_tx {
            let _ = tx
                .send(DspWork::UpdateSquelch {
                    slot,
                    threshold_dbfs,
                })
                .await;
        } else {
            self.broadcast_current_telemetry();
        }
        Ok(())
    }

    async fn update_system_settings(&self, settings: SystemSettings) -> anyhow::Result<()> {
        let dsp_tx = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            guard.system_settings = settings.clone();
            guard.radio_config.pre_roll_ms = settings.pre_roll_ms;
            guard.radio_config.hang_time_ms = settings.hang_time_ms;
            guard.active_dsp_tx.clone()
        };

        if let Some(tx) = dsp_tx {
            let _ = tx.send(DspWork::UpdateSettings { settings }).await;
        }
        Ok(())
    }

    async fn auto_squelch(&self, slot: u8) -> anyhow::Result<AutoSquelchResult> {
        let (hw_connected, target_freq, target_mod, current_metric) = {
            let guard = self.shared.lock().expect("ingest shared lock poisoned");
            let slot_telem = guard.status.channels.iter().find(|c| c.slot == slot);
            let slot_cfg = guard.channels.iter().find(|c| c.slot == slot);
            let freq = slot_telem
                .map(|t| t.frequency_hz)
                .or_else(|| slot_cfg.map(|c| c.frequency_hz))
                .unwrap_or(guard.radio_config.frequency_hz);
            let modulation = slot_telem
                .map(|t| t.modulation)
                .or_else(|| slot_cfg.map(|c| c.modulation))
                .unwrap_or(guard.radio_config.modulation);
            (
                guard.status.hardware_connected,
                freq,
                modulation,
                slot_telem.map(|t| f64::from(t.squelch_metric_dbfs)),
            )
        };

        if !hw_connected {
            anyhow::bail!("Hardware RTL-SDR dongle not connected");
        }

        let mut rx = self.live_tx.subscribe();
        let mut samples = Vec::<f64>::new();
        if let Some(m) = current_metric {
            samples.push(m);
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        while samples.len() < 20 {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(LiveBroadcastEvent::Telemetry(json))) => {
                    if let Ok(telem) = serde_json::from_str::<TelemetryPayload>(&json) {
                        if let Some(ch) = telem.channels.iter().find(|c| c.slot == slot) {
                            samples.push(f64::from(ch.squelch_metric_dbfs));
                        }
                    }
                }
                Ok(Ok(_)) => continue,
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(broadcast::error::RecvError::Closed)) | Err(_) => break,
            }
        }

        if samples.is_empty() {
            anyhow::bail!("Timed out waiting for live squelch telemetry");
        }

        samples.sort_by(|a, b| a.total_cmp(b));
        let p95_idx = ((samples.len() as f64 * 0.95).floor() as usize).min(samples.len() - 1);
        let noise_floor_p95 = samples[p95_idx];
        let optimal_db = ((noise_floor_p95 + 6.0).clamp(-95.0, -5.0) * 10.0).round() / 10.0;
        let squelch_l = ((optimal_db + 100.0) * 7.0).clamp(1.0, 1000.0).round() as u32;

        self.update_squelch(slot, optimal_db).await?;

        Ok(AutoSquelchResult {
            squelch_threshold: optimal_db,
            squelch_l,
            frequency_hz: target_freq,
            modulation: target_mod,
        })
    }

    async fn restart(&self, reset_usb: bool) -> anyhow::Result<RestartStatus> {
        let device_index = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            guard.rf_generation = guard.rf_generation.wrapping_add(1);
            guard.pending_restart = true;
            if reset_usb {
                guard.pending_usb_reset = true;
            }
            guard.radio_config.device_index
        };

        self.restart_notify.notify_waiters();
        tokio::time::sleep(Duration::from_millis(200)).await;

        let hw_ok = tokio::task::spawn_blocking(move || is_hardware_available(device_index))
            .await
            .unwrap_or(false);
        let status = self.status().await;

        Ok(RestartStatus {
            success: hw_ok || status.hardware_connected,
            hardware_connected: status.hardware_connected || hw_ok,
            is_running: status.is_running,
        })
    }

    async fn list_devices(&self) -> Vec<RadioDeviceInfo> {
        tokio::task::spawn_blocking(enumerate_rtl_test_devices)
            .await
            .unwrap_or_default()
    }

    fn subscribe_live(&self) -> Option<broadcast::Receiver<LiveBroadcastEvent>> {
        Some(self.live_tx.subscribe())
    }

    async fn set_waterfall_view(&self, start_ratio: f64, end_ratio: f64) -> anyhow::Result<()> {
        let start = start_ratio.clamp(0.0, 1.0);
        let end = end_ratio.clamp(0.0, 1.0);
        let (start, end) = if end > start + 1e-4 {
            (start, end)
        } else {
            (0.0, 1.0)
        };

        let dsp_tx = {
            let mut guard = self.shared.lock().expect("ingest shared lock poisoned");
            guard.waterfall_view = (start, end);
            guard.active_dsp_tx.clone()
        };

        if let Some(tx) = dsp_tx {
            let _ = tx
                .send(DspWork::SetWaterfallView {
                    start_ratio: start,
                    end_ratio: end,
                })
                .await;
        }
        Ok(())
    }
}

struct DspWorkerContext {
    config: AppConfig,
    shared: Arc<Mutex<SharedEngineState>>,
    live_tx: broadcast::Sender<LiveBroadcastEvent>,
    dongle_logger: DongleLogger,
    tuner_center_hz: u64,
    sample_rate: u32,
    slots: Vec<ActiveChannelSlot>,
    settings: SystemSettings,
    focused_slot: u8,
    active_channel_id: Option<i64>,
    active_channel_name: Option<String>,
    waterfall_view: (f64, f64),
}

fn run_dsp_worker(mut ctx: DspWorkerContext, mut rx: mpsc::Receiver<DspWork>) {
    let db_path = ctx.config.db_path.clone();
    let storage_dir = ctx.config.storage_dir.clone();
    let writer_logger = ctx.dongle_logger.clone();
    let ffmpeg_bin = find_binary_in_path("ffmpeg");

    let (writer_tx, writer_rx) =
        std::sync::mpsc::channel::<(sdr_core::dsp::pipeline::CompletedTransmission, String)>();
    let writer_handle = std::thread::Builder::new()
        .name("sdr-audio-writer".into())
        .spawn(move || {
            let conn = match open_connection(&db_path) {
                Ok(c) => Some(c),
                Err(err) => {
                    writer_logger.error(&format!(
                        "Failed to open SQLite in audio writer thread: {err}"
                    ));
                    None
                }
            };
            while let Ok((tx, audio_format)) = writer_rx.recv() {
                if let Some(ref db_conn) = conn {
                    if let Err(err) = save_transmission(
                        db_conn,
                        &storage_dir,
                        &tx,
                        &audio_format,
                        ffmpeg_bin.as_deref(),
                    ) {
                        writer_logger.error(&format!(
                            "Failed to save transmission on {} Hz: {err}",
                            tx.frequency_hz
                        ));
                    }
                }
            }
        })
        .ok();

    let mut waterfall = WaterfallProcessor::new(
        ctx.settings.waterfall_fft_size as usize,
        ctx.settings.waterfall_size as usize,
        ctx.settings.waterfall_brightness_offset,
        ctx.settings
            .waterfall_compression
            .eq_ignore_ascii_case("zstd"),
    );
    waterfall.set_view_range(ctx.waterfall_view.0, ctx.waterfall_view.1);
    waterfall.set_dc_spike_removal(
        ctx.settings.waterfall_dc_spike_removal != 0,
        ctx.settings.waterfall_dc_spike_width_hz,
    );
    let mut dsp = MultiChannelDsp::new(
        ctx.tuner_center_hz,
        ctx.sample_rate,
        ctx.slots.clone(),
        &ctx.settings,
    );
    dsp.set_focused_slot(ctx.focused_slot);

    let mut iq_buf = Vec::new();
    let mut live_audio = LiveAudioEncoder::new();
    let mut last_telemetry_emit: Option<Instant> = None;
    let mut last_waterfall_emit: Option<Instant> = None;
    let mut prev_states: Vec<(u8, bool, bool)> = Vec::new();
    let mut prev_adc_overload = false;
    let mut overload_streak: u8 = 0;
    let mut clear_streak: u8 = 0;
    let mut was_waterfall_active = false;
    let mut manual_ignored_open_mask = 0u8;
    let mut last_open_mask = 0u8;

    while let Some(work) = rx.blocking_recv() {
        match work {
            DspWork::IqChunk(bytes) => {
                let clipped_samples = u8_iq_to_complex_with_clip_count(&bytes, &mut iq_buf);
                let chunk_clipped = !bytes.is_empty() && (clipped_samples * 200) >= bytes.len();
                if chunk_clipped {
                    overload_streak = overload_streak.saturating_add(1);
                    clear_streak = 0;
                } else {
                    clear_streak = clear_streak.saturating_add(1);
                    overload_streak = 0;
                }
                let adc_overload = if prev_adc_overload {
                    clear_streak < 3
                } else {
                    overload_streak >= 3
                };
                if iq_buf.is_empty() {
                    continue;
                }
                remove_dc_offset(&mut iq_buf);

                let now = Utc::now();
                let (telemetry, focused_audio, completed, focus_changed) = dsp
                    .process_iq_block_auto_focus(
                        &iq_buf,
                        now,
                        ctx.slots.len() > 1,
                        &mut manual_ignored_open_mask,
                    );
                if focus_changed {
                    ctx.focused_slot = dsp.focused_slot();
                }

                let mut open_mask = 0u8;
                for t in &telemetry {
                    if t.squelch_open && t.slot < 8 {
                        open_mask |= 1u8 << t.slot;
                    }
                }
                last_open_mask = open_mask;

                let audio_active = focused_audio
                    .as_ref()
                    .map(|(slot, _)| telemetry.iter().any(|t| t.slot == *slot && t.squelch_open))
                    .unwrap_or(false);

                for tx in completed {
                    let _ = writer_tx.send((tx, ctx.settings.audio_format.clone()));
                }

                let has_ws_subscribers = ctx.live_tx.receiver_count() > 0;
                if has_ws_subscribers {
                    was_waterfall_active = true;
                    let waterfall_fps = if audio_active {
                        ctx.settings.waterfall_fps.min(AUDIO_ACTIVE_WATERFALL_FPS)
                    } else {
                        ctx.settings.waterfall_fps
                    };
                    let min_interval = waterfall_min_interval(waterfall_fps);
                    let emit_wf = last_waterfall_emit
                        .map(|t| t.elapsed() >= min_interval)
                        .unwrap_or(true);
                    if emit_wf {
                        if let Some(frame) =
                            waterfall.process_block(&iq_buf, ctx.tuner_center_hz, ctx.sample_rate)
                        {
                            last_waterfall_emit = Some(Instant::now());
                            let _ = ctx
                                .live_tx
                                .send(LiveBroadcastEvent::Waterfall(Arc::new(frame)));
                        }
                    } else {
                        // Throttle skipped FFT+zstd work while keeping latest raw IQ bounded
                        // for low sample rates whose chunk < fft_size.
                        waterfall.buffer_iq_bounded(&iq_buf);
                    }
                } else if was_waterfall_active {
                    waterfall.clear_pending();
                    last_waterfall_emit = None;
                    last_telemetry_emit = None;
                    was_waterfall_active = false;
                }

                let cur_states: Vec<(u8, bool, bool)> = telemetry
                    .iter()
                    .map(|t| (t.slot, t.squelch_open, t.recording))
                    .collect();
                let state_changed =
                    focus_changed || cur_states != prev_states || adc_overload != prev_adc_overload;
                prev_states = cur_states;
                prev_adc_overload = adc_overload;

                update_shared_status_from_telemetry(
                    &ctx.shared,
                    &telemetry,
                    ctx.tuner_center_hz,
                    adc_overload,
                    ctx.focused_slot,
                );

                let telemetry_interval = if audio_active {
                    AUDIO_ACTIVE_TELEMETRY_INTERVAL
                } else {
                    TELEMETRY_INTERVAL
                };
                let emit_telem = has_ws_subscribers
                    && (state_changed
                        || last_telemetry_emit
                            .map(|t| t.elapsed() >= telemetry_interval)
                            .unwrap_or(true));
                if emit_telem {
                    last_telemetry_emit = Some(Instant::now());
                    let payload = {
                        let guard = ctx.shared.lock().expect("ingest shared lock poisoned");
                        build_telemetry_payload(&guard)
                    };
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let _ = ctx
                            .live_tx
                            .send(LiveBroadcastEvent::Telemetry(Arc::new(json)));
                    }
                }

                if has_ws_subscribers {
                    if let Some((slot, pcm)) = focused_audio {
                        let squelch_open = telemetry
                            .iter()
                            .find(|t| t.slot == slot)
                            .map(|t| t.squelch_open)
                            .unwrap_or(false);
                        let frame = live_audio.encode(slot, &pcm);
                        let _ = ctx.live_tx.send(LiveBroadcastEvent::Audio {
                            slot,
                            squelch_open,
                            frame: Arc::new(frame),
                        });
                    } else {
                        live_audio.reset();
                    }
                } else {
                    live_audio.reset();
                }
            }
            DspWork::UpdateSquelch {
                slot,
                threshold_dbfs,
            } => {
                dsp.update_squelch(slot, threshold_dbfs as f32);
                last_telemetry_emit = None;
            }
            DspWork::SetFocus { slot } => {
                dsp.set_focused_slot(slot);
                ctx.focused_slot = dsp.focused_slot();
                let bit = if slot < 8 { 1u8 << slot } else { 0 };
                manual_ignored_open_mask = last_open_mask & !bit;
                let payload = {
                    let mut guard = ctx.shared.lock().expect("ingest shared lock poisoned");
                    guard.focused_slot = ctx.focused_slot;
                    guard.status.focused_slot = ctx.focused_slot;
                    build_telemetry_payload(&guard)
                };
                if ctx.live_tx.receiver_count() > 0 {
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let _ = ctx
                            .live_tx
                            .send(LiveBroadcastEvent::Telemetry(Arc::new(json)));
                    }
                }
            }
            DspWork::UpdateSettings { settings } => {
                dsp.update_recording_settings(&settings);
                waterfall.reconfigure(
                    settings.waterfall_fft_size as usize,
                    settings.waterfall_size as usize,
                    settings.waterfall_brightness_offset,
                    settings.waterfall_compression.eq_ignore_ascii_case("zstd"),
                );
                waterfall.set_dc_spike_removal(
                    settings.waterfall_dc_spike_removal != 0,
                    settings.waterfall_dc_spike_width_hz,
                );
                ctx.settings = settings;
            }
            DspWork::SetWaterfallView {
                start_ratio,
                end_ratio,
            } => {
                waterfall.set_view_range(start_ratio, end_ratio);
            }
            DspWork::ReconfigureChannels {
                tuner_center_hz,
                sample_rate,
                channels,
                active_channel_id,
                active_channel_name,
            } => {
                let flushed = dsp.flush_all(Utc::now());
                for tx in flushed {
                    let _ = writer_tx.send((tx, ctx.settings.audio_format.clone()));
                }

                ctx.tuner_center_hz = tuner_center_hz;
                ctx.sample_rate = sample_rate;
                ctx.slots = channels.clone();
                ctx.active_channel_id = active_channel_id;
                ctx.active_channel_name = active_channel_name;
                ctx.focused_slot = channels
                    .iter()
                    .find(|c| c.is_focused)
                    .or_else(|| channels.first())
                    .map(|c| c.slot)
                    .unwrap_or(0);

                dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, channels, &ctx.settings);
                dsp.set_focused_slot(ctx.focused_slot);
                prev_states.clear();
                prev_adc_overload = false;
                overload_streak = 0;
                clear_streak = 0;
                last_telemetry_emit = None;
                last_waterfall_emit = None;
                manual_ignored_open_mask = 0;
                last_open_mask = 0;
            }
            DspWork::FlushAndFinish => {
                let flushed = dsp.flush_all(Utc::now());
                for tx in flushed {
                    let _ = writer_tx.send((tx, ctx.settings.audio_format.clone()));
                }
                break;
            }
        }
    }

    drop(writer_tx);
    if let Some(handle) = writer_handle {
        let _ = handle.join();
    }
}

fn update_shared_status_from_telemetry(
    shared: &Arc<Mutex<SharedEngineState>>,
    telemetry: &[ChannelTelemetry],
    tuner_center_hz: u64,
    adc_overload: bool,
    focused_slot: u8,
) {
    let mut guard = shared.lock().expect("ingest shared lock poisoned");
    let focused = telemetry
        .iter()
        .find(|t| t.slot == focused_slot)
        .or_else(|| telemetry.first());

    if let Some(f) = focused {
        guard.status.last_rssi = f64::from(f.squelch_metric_dbfs);
        guard.status.squelch_state = f.state.as_str().to_string();
    }
    guard.focused_slot = focused_slot;
    guard.status.is_recording = telemetry.iter().any(|t| t.recording);
    guard.status.adc_overload = adc_overload;
    guard.status.tuner_center_hz = Some(tuner_center_hz);
    guard.status.focused_slot = focused_slot;
    guard.status.channels = telemetry.to_vec();
}

fn build_telemetry_payload(guard: &SharedEngineState) -> TelemetryPayload {
    let focused = guard
        .status
        .channels
        .iter()
        .find(|c| c.slot == guard.focused_slot)
        .or_else(|| guard.status.channels.first());

    let (
        rf_rssi_dbfs,
        squelch_metric_dbfs,
        squelch_open,
        recording,
        state_str,
        frequency_hz,
        modulation,
    ) = match focused {
        Some(ch) => (
            round2(f64::from(ch.rf_rssi_dbfs)),
            round2(f64::from(ch.squelch_metric_dbfs)),
            ch.squelch_open,
            ch.recording,
            ch.state.as_str().to_string(),
            ch.frequency_hz,
            ch.modulation,
        ),
        None => {
            let slot_cfg = guard
                .channels
                .iter()
                .find(|c| c.slot == guard.focused_slot)
                .or_else(|| guard.channels.first());
            let (freq, modu) = match slot_cfg {
                Some(c) => (c.frequency_hz, c.modulation),
                None => (
                    guard.radio_config.frequency_hz,
                    guard.radio_config.modulation,
                ),
            };
            (
                round2(guard.status.last_rssi),
                round2(guard.status.last_rssi),
                guard.status.squelch_state != "CLOSED",
                guard.status.is_recording,
                guard.status.squelch_state.clone(),
                freq,
                modu,
            )
        }
    };

    TelemetryPayload {
        kind: "telemetry".to_string(),
        active_channel_id: guard.active_channel_id,
        active_channel_name: guard.active_channel_name.clone(),
        tuner_center_hz: guard.tuner_center_hz,
        sample_rate: guard.radio_config.sample_rate,
        hardware_connected: guard.status.hardware_connected,
        adc_overload: guard.status.adc_overload,
        focused_slot: guard.focused_slot,
        rf_rssi_dbfs,
        squelch_metric_dbfs,
        rssi_dbfs: squelch_metric_dbfs,
        squelch_open,
        recording,
        state: state_str,
        frequency_hz,
        modulation,
        channels: guard.status.channels.clone(),
    }
}

fn waterfall_min_interval(fps: u32) -> Duration {
    let clamped = fps.clamp(1, 60) as u64;
    let ms = (1000 / clamped).saturating_sub(5);
    Duration::from_millis(ms)
}

fn aligned_iq_chunk_bytes(sample_rate: u32, chunk_ms: usize) -> usize {
    let samples = ((sample_rate as usize * chunk_ms) / 1000).max(1024);
    samples * 2
}

struct ActiveDspGuard {
    shared: Arc<Mutex<SharedEngineState>>,
}

impl Drop for ActiveDspGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.active_dsp_tx = None;
        }
    }
}

fn initial_channel_telemetry(slots: &[ActiveChannelSlot]) -> Vec<ChannelTelemetry> {
    slots
        .iter()
        .map(|s| ChannelTelemetry {
            slot: s.slot,
            name: s.name.clone(),
            frequency_hz: s.frequency_hz,
            modulation: s.modulation,
            squelch_threshold: s.squelch_threshold as f32,
            rf_rssi_dbfs: -100.0,
            squelch_metric_dbfs: -100.0,
            squelch_open: false,
            recording: false,
            state: SquelchState::Closed,
        })
        .collect()
}

fn build_effective_slots(
    channels: &[ActiveChannelSlot],
    radio_config: &RadioConfig,
) -> Vec<ActiveChannelSlot> {
    if !channels.is_empty() {
        return channels.to_vec();
    }
    vec![ActiveChannelSlot {
        slot: 0,
        preset_id: None,
        name: format!(
            "{:.3} {}",
            radio_config.frequency_hz as f64 / 1_000_000.0,
            radio_config.modulation.as_str()
        ),
        frequency_hz: radio_config.frequency_hz,
        modulation: radio_config.modulation,
        squelch_threshold: radio_config.squelch_threshold,
        is_focused: true,
    }]
}

fn compute_center_from_slots(
    channels: &[ActiveChannelSlot],
    radio_config: &RadioConfig,
) -> Option<u64> {
    if channels.is_empty() {
        let single = [SubChannelConfig {
            name: None,
            frequency_hz: radio_config.frequency_hz,
            modulation: radio_config.modulation,
            squelch_threshold: Some(radio_config.squelch_threshold),
        }];
        return compute_tuner_center(&single, radio_config.sample_rate)
            .ok()
            .or(Some(radio_config.frequency_hz));
    }
    let subs: Vec<SubChannelConfig> = channels
        .iter()
        .map(|c| SubChannelConfig {
            name: Some(c.name.clone()),
            frequency_hz: c.frequency_hz,
            modulation: c.modulation,
            squelch_threshold: Some(c.squelch_threshold),
        })
        .collect();
    compute_tuner_center(&subs, radio_config.sample_rate)
        .ok()
        .or(Some(radio_config.frequency_hz))
}

fn lookup_preset_name(db_path: &Path, preset_id: Option<i64>) -> Option<String> {
    let id = preset_id?;
    let conn = open_connection(db_path).ok()?;
    conn.query_row("SELECT name FROM presets WHERE id = ?1", params![id], |r| {
        r.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

fn find_binary_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Probe RTL-SDR availability using `rtl_sdr` presence and `rtl_test -d <idx> -t`.
pub fn is_hardware_available(device_index: u32) -> bool {
    if find_binary_in_path("rtl_sdr").is_none() {
        return false;
    }
    let Some(rtl_test) = find_binary_in_path("rtl_test") else {
        return false;
    };

    let Ok(output) = std::process::Command::new(rtl_test)
        .args(["-d", &device_index.to_string(), "-t"])
        .output()
    else {
        return false;
    };

    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push('\n');
    combined.push_str(&String::from_utf8_lossy(&output.stderr));

    if combined.contains("No matching devices found") {
        return false;
    }
    if combined.contains("Found") && combined.contains("device(s)") {
        return true;
    }
    output.status.success()
}

/// Activate RTL-SDR bias-tee via `rtl_biast -d <idx> -b 1`, warning and continuing if unavailable.
pub fn activate_bias_tee(device_index: u32, logger: &DongleLogger) {
    let Some(bin) = find_binary_in_path("rtl_biast") else {
        logger.warn("bias_tee=1 configured, but rtl_biast binary was not found; continuing without bias-tee.");
        return;
    };

    match std::process::Command::new(bin)
        .args(["-d", &device_index.to_string(), "-b", "1"])
        .output()
    {
        Ok(out) if out.status.success() => {
            logger.info(&format!(
                "Activated bias-tee on device_index={device_index}"
            ));
        }
        Ok(out) => {
            logger.warn(&format!(
                "rtl_biast exited with status {} on device_index={device_index}; continuing.",
                out.status
            ));
        }
        Err(err) => {
            logger.warn(&format!(
                "Failed to execute rtl_biast on device_index={device_index}: {err}; continuing."
            ));
        }
    }
}

/// Perform `USBDEVFS_RESET` (`0x5514`) on matching Realtek `0bda:2838`/`0bda:2832` USB dongle.
pub fn reset_rtl_sdr_usb_dongle(device_index: u32, logger: &DongleLogger) -> bool {
    let Ok(entries) = fs::read_dir("/sys/bus/usb/devices") else {
        return false;
    };

    let mut found_devices = Vec::<(u32, u32)>::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(vendor) = fs::read_to_string(dir.join("idVendor")) else {
            continue;
        };
        let Ok(product) = fs::read_to_string(dir.join("idProduct")) else {
            continue;
        };

        let v = vendor.trim().to_ascii_lowercase();
        let p = product.trim().to_ascii_lowercase();
        if v == "0bda" && (p == "2838" || p == "2832") {
            let bus_ok = fs::read_to_string(dir.join("busnum"))
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            let dev_ok = fs::read_to_string(dir.join("devnum"))
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            if let (Some(bus), Some(dev)) = (bus_ok, dev_ok) {
                found_devices.push((bus, dev));
            }
        }
    }

    found_devices.sort_unstable();
    let Some(&(bus, dev)) = found_devices.get(device_index as usize) else {
        return false;
    };

    let dev_path = format!("/dev/bus/usb/{bus:03}/{dev:03}");
    let Ok(file) = File::options().write(true).open(&dev_path) else {
        logger.warn(&format!(
            "USBDEVFS_RESET skipped: unable to open {dev_path} for writing"
        ));
        return false;
    };

    match unsafe { usbdevfs_reset(file.as_raw_fd()) } {
        Ok(_) => {
            logger.info(&format!("Successfully sent USBDEVFS_RESET to {dev_path}"));
            true
        }
        Err(err) => {
            logger.warn(&format!("USBDEVFS_RESET ioctl failed on {dev_path}: {err}"));
            false
        }
    }
}

fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}
