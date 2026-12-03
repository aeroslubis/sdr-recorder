use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use sdr_core::config::AppConfig;
use sdr_core::db::{get_active_channels, init_db, open_connection};
use sdr_core::models::{ActiveChannelSlot, Modulation, RadioConfig, SystemSettings};
use sdr_server::app::build_router;
use sdr_server::auth;
use sdr_server::state::{
    AppState, AutoSquelchResult, RadioDeviceInfo, ReceiverController, ReceiverStatus, RestartStatus,
};
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt;

#[derive(Debug, Default)]
struct MockCalls {
    applied_configs: Vec<(RadioConfig, Vec<ActiveChannelSlot>)>,
    focus_slots: Vec<u8>,
    squelch_updates: Vec<(u8, f64)>,
    system_settings_updates: Vec<SystemSettings>,
    restarts: usize,
}

#[derive(Debug, Clone)]
struct MockReceiverController {
    hardware_connected: bool,
    fail_mutations: Arc<Mutex<bool>>,
    calls: Arc<Mutex<MockCalls>>,
}

impl MockReceiverController {
    fn new(hardware_connected: bool) -> Self {
        Self {
            hardware_connected,
            fail_mutations: Arc::new(Mutex::new(false)),
            calls: Arc::new(Mutex::new(MockCalls::default())),
        }
    }

    fn set_fail_mutations(&self, fail: bool) {
        *self.fail_mutations.lock().expect("lock fail_mutations") = fail;
    }
}

#[axum::async_trait]
impl ReceiverController for MockReceiverController {
    async fn status(&self) -> ReceiverStatus {
        ReceiverStatus {
            hardware_connected: self.hardware_connected,
            is_running: self.hardware_connected,
            is_recording: false,
            adc_overload: false,
            last_rssi: -52.5,
            squelch_state: "CLOSED".to_string(),
            tuner_center_hz: None,
            focused_slot: 0,
            active_channel_id: None,
            active_channel_name: None,
            channels: Vec::new(),
        }
    }

    async fn apply_radio_config(
        &self,
        config: RadioConfig,
        channels: Vec<ActiveChannelSlot>,
    ) -> anyhow::Result<()> {
        if *self.fail_mutations.lock().expect("lock fail_mutations") {
            anyhow::bail!("simulated hardware apply_radio_config failure");
        }
        self.calls
            .lock()
            .expect("lock calls")
            .applied_configs
            .push((config, channels));
        Ok(())
    }

    async fn set_focus(&self, slot: u8) -> anyhow::Result<()> {
        if *self.fail_mutations.lock().expect("lock fail_mutations") {
            anyhow::bail!("simulated hardware set_focus failure");
        }
        self.calls
            .lock()
            .expect("lock calls")
            .focus_slots
            .push(slot);
        Ok(())
    }

    async fn update_squelch(&self, slot: u8, threshold_dbfs: f64) -> anyhow::Result<()> {
        self.calls
            .lock()
            .expect("lock calls")
            .squelch_updates
            .push((slot, threshold_dbfs));
        Ok(())
    }

    async fn update_system_settings(&self, settings: SystemSettings) -> anyhow::Result<()> {
        self.calls
            .lock()
            .expect("lock calls")
            .system_settings_updates
            .push(settings);
        Ok(())
    }

    async fn auto_squelch(&self, _slot: u8) -> anyhow::Result<AutoSquelchResult> {
        Ok(AutoSquelchResult {
            squelch_threshold: -46.5,
            squelch_l: 375,
            frequency_hz: 434_650_000,
            modulation: Modulation::Nfm,
        })
    }

    async fn restart(&self, _reset_usb: bool) -> anyhow::Result<RestartStatus> {
        self.calls.lock().expect("lock calls").restarts += 1;
        Ok(RestartStatus {
            success: true,
            hardware_connected: self.hardware_connected,
            is_running: self.hardware_connected,
        })
    }

    async fn list_devices(&self) -> Vec<RadioDeviceInfo> {
        vec![RadioDeviceInfo {
            index: 0,
            name: "Device 0: Generic RTL2832U".to_string(),
            available: true,
        }]
    }
}

struct TestHarness {
    _dir: TempDir,
    config: AppConfig,
    state: AppState,
    mock: Arc<MockReceiverController>,
}

impl TestHarness {
    fn new(hardware_connected: bool) -> Self {
        let dir = TempDir::new().expect("create tempdir");
        let storage_dir = dir.path().join("storage");
        let recordings_dir = storage_dir.join("recordings");
        let db_path = storage_dir.join("sdr_recorder.db");
        fs::create_dir_all(&recordings_dir).expect("create recordings dir");

        let config = AppConfig {
            storage_dir,
            recordings_dir,
            db_path: db_path.clone(),
            ..AppConfig::default()
        };
        init_db(&db_path, &config).expect("init_db");

        let mock = Arc::new(MockReceiverController::new(hardware_connected));
        let state = AppState {
            config: config.clone(),
            db_path,
            test_mode: true,
            revoked_tokens: Arc::new(RwLock::new(HashSet::new())),
            receiver: mock.clone(),
        };

        Self {
            _dir: dir,
            config,
            state,
            mock,
        }
    }

    async fn request(
        &self,
        method: Method,
        uri: &str,
        token: Option<&str>,
        json_body: Option<Value>,
        extra_headers: &[(&str, &str)],
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let app = build_router(self.state.clone());
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(tok) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
        }
        for &(k, v) in extra_headers {
            builder = builder.header(k, v);
        }

        let req = match json_body {
            Some(val) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(val.to_string()))
                .expect("build json request"),
            None => builder.body(Body::empty()).expect("build empty request"),
        };

        let resp = app.oneshot(req).await.expect("oneshot request");
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect response body")
            .to_bytes()
            .to_vec();
        (status, headers, bytes)
    }

    async fn login(&self, username: &str, password: &str, remember_me: bool) -> String {
        let (status, _, bytes) = self
            .request(
                Method::POST,
                "/api/auth/login",
                None,
                Some(json!({
                    "username": username,
                    "password": password,
                    "remember_me": remember_me,
                })),
                &[],
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let body: Value = serde_json::from_slice(&bytes).expect("login json");
        body["token"].as_str().expect("token string").to_string()
    }
}

#[tokio::test]
async fn test_login_admin_12345_and_token_revocation() {
    let h = TestHarness::new(false);

    // Health check is public
    let (status, _, bytes) = h.request(Method::GET, "/api/health", None, None, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let health: Value = serde_json::from_slice(&bytes).expect("health json");
    assert_eq!(health["status"], "ok");

    // Protected route without token -> 401
    let (status, _, _) = h
        .request(Method::GET, "/api/auth/me", None, None, &[])
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Invalid password -> 401
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": "wrong"})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Valid login with remember_me: false -> 24h TTL
    let short_token = h.login("admin", "12345", false).await;
    let short_claims =
        auth::decode_token(&short_token, &h.state).expect("decode short-lived token");

    // Valid login with remember_me: true -> 30d TTL
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": "12345", "remember_me": true})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let login_json: Value = serde_json::from_slice(&bytes).expect("login json");
    assert_eq!(login_json["token_type"], "bearer");
    assert_eq!(login_json["user"]["username"], "admin");
    let remember_token = login_json["token"].as_str().expect("remember token");
    let remember_claims =
        auth::decode_token(remember_token, &h.state).expect("decode remember token");

    let diff_secs = remember_claims.exp.saturating_sub(short_claims.exp);
    // 29 days difference (30d - 1d = 29d = 2_505_600s)
    assert!(
        (28 * 86_400..=30 * 86_400).contains(&diff_secs),
        "expected ~29d exp difference, got {diff_secs}s"
    );

    // /api/auth/me succeeds
    let (status, _, bytes) = h
        .request(Method::GET, "/api/auth/me", Some(remember_token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    let me: Value = serde_json::from_slice(&bytes).expect("me json");
    assert_eq!(me["username"], "admin");

    // Logout revokes token
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/auth/logout",
            Some(remember_token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Subsequent /api/auth/me with revoked token returns 401
    let (status, _, _) = h
        .request(Method::GET, "/api/auth/me", Some(remember_token), None, &[])
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Change password works with short_token
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/auth/change-password",
            Some(&short_token),
            Some(json!({"old_password": "12345", "new_password": "newpass99"})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let new_token = h.login("admin", "newpass99", false).await;
    let (status, _, _) = h
        .request(Method::GET, "/api/auth/me", Some(&new_token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn test_preset_multi_freq_crud_and_activate_channel() {
    let h = TestHarness::new(true);
    let token = h.login("admin", "12345", false).await;

    // Create 3-freq preset (434.650 / 434.750 / 434.850 MHz)
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/radio/presets",
            Some(&token),
            Some(json!({
                "name": "UHF Ops",
                "category": "Ham",
                "frequencies": [
                    { "name": "Ops 1", "frequency_hz": 434_650_000, "modulation": "NFM", "squelch_threshold": -48.0 },
                    { "name": "Ops 2", "frequency_hz": 434_750_000, "modulation": "NFM", "squelch_threshold": -48.0 },
                    { "name": "Ops 3", "frequency_hz": 434_850_000, "modulation": "NFM", "squelch_threshold": -48.0 }
                ]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let created: Value = serde_json::from_slice(&bytes).expect("preset json");
    let preset_id = created["id"].as_i64().expect("preset id");
    assert_eq!(created["frequencies"].as_array().expect("freqs").len(), 3);

    // Out-of-span preset (118.200 + 434.650) returns 400
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/radio/presets",
            Some(&token),
            Some(json!({
                "name": "Too Wide",
                "category": "General",
                "frequencies": [
                    { "frequency_hz": 118_200_000, "modulation": "AM" },
                    { "frequency_hz": 434_650_000, "modulation": "NFM" }
                ]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Activate 3-freq preset
    let (status, _, bytes) = h
        .request(
            Method::POST,
            &format!("/api/radio/activate-channel/{preset_id}"),
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let activated: Value = serde_json::from_slice(&bytes).expect("activated json");
    assert_eq!(activated["focused_slot"], 0);
    let tuner_center = activated["tuner_center_hz"]
        .as_u64()
        .expect("tuner_center_hz");
    assert_ne!(tuner_center, 434_750_000, "must avoid DC spike on slot 1");

    // Verify active_channels has 3 rows
    let conn = open_connection(&h.config.db_path).expect("open db");
    let active = get_active_channels(&conn).expect("get_active_channels");
    assert_eq!(active.len(), 3);
    assert!(active[0].is_focused);
    assert!(!active[1].is_focused);
    assert!(!active[2].is_focused);

    // Switch focus to slot 2
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/radio/focus",
            Some(&token),
            Some(json!({"slot": 2})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let focus_resp: Value = serde_json::from_slice(&bytes).expect("focus json");
    assert_eq!(focus_resp["focused_slot"], 2);

    let active_after = get_active_channels(&conn).expect("get_active_channels after focus");
    assert!(!active_after[0].is_focused);
    assert!(active_after[2].is_focused);

    // Shrinking sample_rate so active 3-freq group exceeds 0.85 * sample_rate -> 400
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/radio/dongle-config",
            Some(&token),
            Some(json!({"sample_rate": 250_000})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Auto-squelch updates active slot & radio_config when slot 0
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/radio/auto-squelch",
            Some(&token),
            Some(json!({"slot": 0})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let sq_resp: Value = serde_json::from_slice(&bytes).expect("auto-squelch json");
    assert_eq!(sq_resp["squelch_threshold"], -46.5);

    // Update system settings including waterfall_* fields
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/system/settings",
            Some(&token),
            Some(json!({
                "waterfall_fft_size": 8192,
                "waterfall_colormap": "inferno",
                "waterfall_fps": 30
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let settings_json: Value = serde_json::from_slice(&bytes).expect("settings json");
    assert_eq!(settings_json["waterfall_fft_size"], 8192);
    assert_eq!(settings_json["waterfall_colormap"], "inferno");
    assert_eq!(settings_json["waterfall_fps"], 30);

    let calls = h.mock.calls.lock().expect("lock calls");
    assert_eq!(calls.focus_slots, vec![2]);
    assert!(!calls.applied_configs.is_empty());
    assert_eq!(calls.system_settings_updates.len(), 1);
    assert_eq!(calls.system_settings_updates[0].waterfall_fft_size, 8192);
}

#[tokio::test]
async fn test_recordings_range_206_416_and_api_404_guard() {
    let h = TestHarness::new(false);
    let token = h.login("admin", "12345", false).await;

    // Write a 512-byte test WAV payload and insert a transmission row
    let date_dir = h.config.recordings_dir.join("2026-12-02");
    fs::create_dir_all(&date_dir).expect("create date dir");
    let wav_path: PathBuf = date_dir.join("ch_118200000_20261202_100000.wav");
    let wav_bytes: Vec<u8> = (0u16..512).map(|i| (i % 251) as u8).collect();
    fs::write(&wav_path, &wav_bytes).expect("write test wav");

    let rec_id: i64 = {
        let conn = open_connection(&h.config.db_path).expect("open db");
        conn.execute(
            "INSERT INTO system_settings (id, server_timezone) VALUES (1, 'UTC')
             ON CONFLICT(id) DO UPDATE SET server_timezone = 'UTC'",
            [],
        )
        .ok();
        conn.execute(
            "INSERT INTO transmissions (
                start_time, end_time, duration_sec, frequency_hz, modulation,
                peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
             ) VALUES (
                '2026-12-02T10:00:00+00:00', '2026-12-02T10:00:05+00:00', 5.0,
                118200000, 'AM', -35.2, ?1, 512, 0, 'tower clearance'
             )",
            rusqlite::params![wav_path.to_string_lossy().as_ref()],
        )
        .expect("insert recording");
        conn.last_insert_rowid()
    };

    // List recordings with X-Total-Count and query filter
    let (status, headers, bytes) = h
        .request(
            Method::GET,
            "/api/recordings?date=2026-12-02&q=clearance",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get("X-Total-Count").unwrap(), "1");
    let list: Value = serde_json::from_slice(&bytes).expect("recordings list json");
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], rec_id);

    // Range: bytes=0-99 -> 206 Partial Content
    let (status, headers, bytes) = h
        .request(
            Method::GET,
            &format!("/api/recordings/{rec_id}/audio"),
            Some(&token),
            None,
            &[("Range", "bytes=0-99")],
        )
        .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(headers.get("Content-Range").unwrap(), "bytes 0-99/512");
    assert_eq!(headers.get("Content-Length").unwrap(), "100");
    assert_eq!(bytes, &wav_bytes[0..100]);

    // Range: bytes=999999- -> 416 Range Not Satisfiable
    let (status, headers, _) = h
        .request(
            Method::GET,
            &format!("/api/recordings/{rec_id}/audio"),
            Some(&token),
            None,
            &[("Range", "bytes=999999-")],
        )
        .await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(headers.get("Content-Range").unwrap(), "bytes */512");

    // Download via query param token + ?download=true
    let (status, headers, bytes) = h
        .request(
            Method::GET,
            &format!("/api/recordings/{rec_id}/audio?download=true&token={token}"),
            None,
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let disp = headers
        .get("Content-Disposition")
        .expect("content-disposition")
        .to_str()
        .unwrap();
    assert!(disp.contains("attachment"));
    assert_eq!(bytes, wav_bytes);

    // Toggle star
    let (status, _, bytes) = h
        .request(
            Method::POST,
            &format!("/api/recordings/{rec_id}/star"),
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let star_json: Value = serde_json::from_slice(&bytes).expect("star json");
    assert_eq!(star_json["is_starred"], 1);

    // Update notes
    let (status, _, bytes) = h
        .request(
            Method::POST,
            &format!("/api/recordings/{rec_id}/notes"),
            Some(&token),
            Some(json!({"notes": "updated tower note"})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let notes_json: Value = serde_json::from_slice(&bytes).expect("notes json");
    assert_eq!(notes_json["notes"], "updated tower note");

    // Unmatched /api/nonexistent -> 404 JSON
    let (status, headers, bytes) = h
        .request(Method::GET, "/api/nonexistent", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(ct.contains("application/json"));
    let err_json: Value = serde_json::from_slice(&bytes).expect("404 json");
    assert!(err_json["detail"].is_string());

    // Unmatched /ws/unknown -> 404 JSON
    let (status, _, _) = h
        .request(Method::GET, "/ws/unknown", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Suffix & open-ended Range headers
    let (status, headers, bytes) = h
        .request(
            Method::GET,
            &format!("/api/recordings/{rec_id}/audio"),
            Some(&token),
            None,
            &[("Range", "bytes=-64")],
        )
        .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(headers.get("Content-Range").unwrap(), "bytes 448-511/512");
    assert_eq!(bytes, &wav_bytes[448..512]);

    let (status, headers, bytes) = h
        .request(
            Method::GET,
            &format!("/api/recordings/{rec_id}/audio"),
            Some(&token),
            None,
            &[("Range", "bytes=400-")],
        )
        .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(headers.get("Content-Range").unwrap(), "bytes 400-511/512");
    assert_eq!(bytes, &wav_bytes[400..512]);

    // Timeline & active-dates
    let (status, _, bytes) = h
        .request(
            Method::GET,
            "/api/recordings/timeline?date=2026-12-02",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let timeline: Value = serde_json::from_slice(&bytes).expect("timeline json");
    assert_eq!(timeline.as_array().unwrap().len(), 1);
    assert_eq!(timeline[0]["id"], rec_id);

    let (status, _, bytes) = h
        .request(
            Method::GET,
            "/api/recordings/active-dates?month=2026-12",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let dates: Value = serde_json::from_slice(&bytes).expect("active-dates json");
    assert_eq!(dates, json!(["2026-12-02"]));

    // Delete recording removes DB row and file
    let (status, _, _) = h
        .request(
            Method::DELETE,
            &format!("/api/recordings/{rec_id}"),
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!wav_path.exists());
}

#[tokio::test]
async fn test_radio_v1_compat_channels_and_system_endpoints() {
    let h = TestHarness::new(false);
    let token = h.login("admin", "12345", false).await;

    // Auto-squelch returns 400 when hardware is disconnected
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/radio/auto-squelch",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // v1 single-frequency preset create, list, update, delete
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/radio/presets",
            Some(&token),
            Some(json!({
                "name": "Tower",
                "frequency_hz": 118_200_000,
                "modulation": "AM",
                "squelch_threshold": -40.0,
                "category": "Airband"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let preset: Value = serde_json::from_slice(&bytes).expect("v1 preset json");
    let pid = preset["id"].as_i64().unwrap();
    assert_eq!(preset["frequencies"].as_array().unwrap().len(), 1);

    // Out-of-band Airband update rejected with 400
    let (status, _, _) = h
        .request(
            Method::PUT,
            &format!("/api/radio/presets/{pid}"),
            Some(&token),
            Some(json!({
                "name": "Bad Airband",
                "frequency_hz": 145_000_000,
                "modulation": "NFM",
                "category": "Airband"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Valid PUT update & GET presets & DELETE
    let (status, _, bytes) = h
        .request(
            Method::PUT,
            &format!("/api/radio/presets/{pid}"),
            Some(&token),
            Some(json!({
                "name": "Approach",
                "frequency_hz": 119_100_000,
                "modulation": "AM",
                "category": "Airband"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["name"],
        "Approach"
    );

    let (status, _, bytes) = h
        .request(Method::GET, "/api/radio/presets", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (status, _, _) = h
        .request(
            Method::DELETE,
            &format!("/api/radio/presets/{pid}"),
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // PUT /api/radio/channels & squelch-only POST /api/radio/tune
    let (status, _, bytes) = h
        .request(
            Method::PUT,
            "/api/radio/channels",
            Some(&token),
            Some(json!({
                "channels": [
                    { "frequency_hz": 145_100_000, "modulation": "NFM", "squelch_threshold": -45.0 },
                    { "frequency_hz": 145_300_000, "modulation": "NFM", "squelch_threshold": -45.0 }
                ],
                "focused_slot": 1
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let ch_resp: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(ch_resp["focused_slot"], 1);
    assert_eq!(ch_resp["active_channels"].as_array().unwrap().len(), 2);

    // Squelch-only tune preserves both active slots
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/radio/tune",
            Some(&token),
            Some(json!({ "squelch_threshold": -50.0 })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let tune_resp: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(tune_resp["active_channels"].as_array().unwrap().len(), 2);
    assert_eq!(tune_resp["active_channels"][1]["squelch_threshold"], -50.0);

    // Solo tune replaces with 1 channel
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/radio/tune",
            Some(&token),
            Some(json!({ "frequency_hz": 121_500_000, "modulation": "AM" })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let solo_resp: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(solo_resp["active_channels"].as_array().unwrap().len(), 1);
    assert_eq!(solo_resp["frequency_hz"], 121_500_000);

    // Radio status, devices, restart
    let (status, _, _) = h
        .request(Method::GET, "/api/radio/status", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, bytes) = h
        .request(Method::GET, "/api/radio/devices", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (status, _, _) = h
        .request(Method::POST, "/api/radio/restart", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);

    // System stats, time, settings
    let (status, _, bytes) = h
        .request(Method::GET, "/api/system/stats", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    let stats: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(stats["storage"]["total_bytes"].is_number());
    assert!(stats["memory"]["total_bytes"].is_number());

    let (status, _, bytes) = h
        .request(Method::GET, "/api/system/time", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    let time_json: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(time_json["server_time_formatted"].is_string());

    let (status, _, bytes) = h
        .request(Method::GET, "/api/system/settings", Some(&token), None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    let sys_settings: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(sys_settings["waterfall_fft_size"], 16384);
}

#[tokio::test]
async fn test_reset_admin_password_resets_to_default_and_errors_if_missing() {
    let h = TestHarness::new(false);
    let token = h.login("admin", "12345", false).await;

    // Change password away from default
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/auth/change-password",
            Some(&token),
            Some(json!({"old_password": "12345", "new_password": "custom-secret"})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Old default password no longer works
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": "12345"})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Reset admin password back to DEFAULT_ADMIN_PASSWORD ("12345")
    auth::reset_admin_password(&h.config).expect("reset_admin_password succeeds");

    // Default password works again; custom password fails
    let _ = h.login("admin", "12345", false).await;
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "admin", "password": "custom-secret"})),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Missing admin user returns an error
    let mut missing_cfg = h.config.clone();
    missing_cfg.default_admin_username = "nonexistent-admin".to_string();
    assert!(auth::reset_admin_password(&missing_cfg).is_err());
}

#[tokio::test]
async fn test_non_utc_timezone_day_boundaries_and_multi_chunk_streaming() {
    let h = TestHarness::new(false);
    let token = h.login("admin", "12345", false).await;

    // Set server_timezone to Asia/Tokyo (+09:00)
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/system/settings",
            Some(&token),
            Some(json!({ "server_timezone": "Asia/Tokyo" })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["server_timezone"],
        "Asia/Tokyo"
    );

    // Create a 150 KiB test audio file to exercise multi-chunk (>64 KiB) async streaming
    let date_dir = h.config.recordings_dir.join("2026-12-02");
    fs::create_dir_all(&date_dir).expect("create date dir");
    let big_wav = date_dir.join("ch_118200000_20261202_013000.wav");
    let big_bytes: Vec<u8> = (0..150_000usize).map(|i| (i % 251) as u8).collect();
    fs::write(&big_wav, &big_bytes).expect("write big wav");

    let (rec_jst_dec2, rec_jst_dec1): (i64, i64) = {
        let conn = open_connection(&h.config.db_path).expect("open db");
        // 2026-12-01T16:30:00Z == 2026-12-02T01:30:00+09:00 (90 min into Dec 2 JST)
        conn.execute(
            "INSERT INTO transmissions (
                start_time, end_time, duration_sec, frequency_hz, modulation,
                peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
             ) VALUES (
                '2026-12-01T16:30:00+00:00', '2026-12-01T16:30:10+00:00', 10.0,
                118200000, 'AM', -36.0, ?1, 150000, 0, 'jst dec2'
             )",
            rusqlite::params![big_wav.to_string_lossy().as_ref()],
        )
        .expect("insert dec2 jst recording");
        let id_a = conn.last_insert_rowid();

        // 2026-12-01T14:30:00Z == 2026-12-01T23:30:00+09:00 (23h30m into Dec 1 JST)
        conn.execute(
            "INSERT INTO transmissions (
                start_time, end_time, duration_sec, frequency_hz, modulation,
                peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
             ) VALUES (
                '2026-12-01T14:30:00+00:00', '2026-12-01T14:30:05+00:00', 5.0,
                118200000, 'AM', -40.0, ?1, 150000, 0, 'jst dec1'
             )",
            rusqlite::params![big_wav.to_string_lossy().as_ref()],
        )
        .expect("insert dec1 jst recording");
        let id_b = conn.last_insert_rowid();
        (id_a, id_b)
    };

    // Active dates reflect JST local dates (both 2026-12-01 and 2026-12-02)
    let (status, _, bytes) = h
        .request(
            Method::GET,
            "/api/recordings/active-dates?month=2026-12",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!(["2026-12-01", "2026-12-02"])
    );

    // Timeline for 2026-12-02 JST returns only rec_jst_dec2 at 01:30 JST (5_400_000 ms)
    let (status, _, bytes) = h
        .request(
            Method::GET,
            "/api/recordings/timeline?date=2026-12-02",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let tl_dec2: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(tl_dec2.as_array().unwrap().len(), 1);
    assert_eq!(tl_dec2[0]["id"], rec_jst_dec2);
    assert_eq!(tl_dec2[0]["start_ms"], 90 * 60 * 1000);

    // Timeline for 2026-12-01 JST returns only rec_jst_dec1 at 23:30 JST (84_600_000 ms)
    let (status, _, bytes) = h
        .request(
            Method::GET,
            "/api/recordings/timeline?date=2026-12-01",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let tl_dec1: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(tl_dec1.as_array().unwrap().len(), 1);
    assert_eq!(tl_dec1[0]["id"], rec_jst_dec1);
    assert_eq!(tl_dec1[0]["start_ms"], (23 * 3600 + 30 * 60) * 1000);

    // GET /api/recordings?date=2026-12-02 returns only rec_jst_dec2 with +09:00 timestamp
    let (status, headers, bytes) = h
        .request(
            Method::GET,
            "/api/recordings?date=2026-12-02",
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get("X-Total-Count").unwrap(), "1");
    let recs_dec2: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(recs_dec2.as_array().unwrap().len(), 1);
    assert_eq!(recs_dec2[0]["id"], rec_jst_dec2);
    assert_eq!(recs_dec2[0]["start_time"], "2026-12-02T01:30:00+09:00");

    // Multi-chunk full download (>64 KiB) and cross-chunk Range request
    let (status, _, bytes) = h
        .request(
            Method::GET,
            &format!("/api/recordings/{rec_jst_dec2}/audio"),
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, big_bytes);

    let (status, headers, bytes) = h
        .request(
            Method::GET,
            &format!("/api/recordings/{rec_jst_dec2}/audio"),
            Some(&token),
            None,
            &[("Range", "bytes=60000-139999")],
        )
        .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        headers.get("Content-Range").unwrap(),
        "bytes 60000-139999/150000"
    );
    assert_eq!(bytes, &big_bytes[60_000..140_000]);
}

#[tokio::test]
async fn test_controller_failure_does_not_commit_sqlite() {
    let h = TestHarness::new(true);
    let token = h.login("admin", "12345", false).await;

    // Seed a 2-channel active state + a preset while controller succeeds
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/radio/presets",
            Some(&token),
            Some(json!({
                "name": "Ham Pair",
                "category": "Ham",
                "frequencies": [
                    { "frequency_hz": 434_650_000, "modulation": "NFM", "squelch_threshold": -45.0 },
                    { "frequency_hz": 434_850_000, "modulation": "NFM", "squelch_threshold": -45.0 }
                ]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let preset_id = serde_json::from_slice::<Value>(&bytes).unwrap()["id"]
        .as_i64()
        .unwrap();

    let (status, _, _) = h
        .request(
            Method::POST,
            &format!("/api/radio/activate-channel/{preset_id}"),
            Some(&token),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Snapshot DB before failing mutations
    let (before_cfg, before_channels) = {
        let conn = open_connection(&h.config.db_path).expect("open db");
        (
            sdr_core::db::get_radio_config(&conn).expect("radio_config"),
            get_active_channels(&conn).expect("active_channels"),
        )
    };

    // Simulate controller failure
    h.mock.set_fail_mutations(true);

    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/radio/tune",
            Some(&token),
            Some(json!({ "frequency_hz": 121_500_000, "modulation": "AM" })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/radio/focus",
            Some(&token),
            Some(json!({ "slot": 1 })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/radio/dongle-config",
            Some(&token),
            Some(json!({ "ppm_offset": 17 })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let (status, _, _) = h
        .request(
            Method::PUT,
            "/api/radio/channels",
            Some(&token),
            Some(json!({
                "channels": [{ "frequency_hz": 118_200_000, "modulation": "AM" }]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    // Verify SQLite remained completely unchanged
    let (after_cfg, after_channels) = {
        let conn = open_connection(&h.config.db_path).expect("open db");
        (
            sdr_core::db::get_radio_config(&conn).expect("radio_config"),
            get_active_channels(&conn).expect("active_channels"),
        )
    };
    assert_eq!(before_cfg, after_cfg);
    assert_eq!(before_channels, after_channels);
}

#[tokio::test]
async fn test_timezone_validation_timing_mirror_and_focused_activation_response() {
    let h = TestHarness::new(true);
    let token = h.login("admin", "12345", false).await;

    // 1. Invalid server_timezone -> 400 Bad Request
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/system/settings",
            Some(&token),
            Some(json!({ "server_timezone": "Mars/Olympus" })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let err_body: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        err_body["detail"]
            .as_str()
            .unwrap_or("")
            .contains("server_timezone"),
        "expected server_timezone validation error, got {err_body}"
    );

    // Case-insensitive "AUTO" is accepted and normalized to "auto"
    let (status, _, bytes) = h
        .request(
            Method::POST,
            "/api/system/settings",
            Some(&token),
            Some(json!({ "server_timezone": "AUTO" })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["server_timezone"],
        "auto"
    );

    // 2. Updating pre_roll_ms/hang_time_ms via /api/system/settings mirrors to radio_config
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/system/settings",
            Some(&token),
            Some(json!({ "pre_roll_ms": 850, "hang_time_ms": 1400 })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    {
        let conn = open_connection(&h.config.db_path).expect("open db");
        let cfg = sdr_core::db::get_radio_config(&conn).expect("radio_config");
        assert_eq!(cfg.pre_roll_ms, 850);
        assert_eq!(cfg.hang_time_ms, 1400);
    }

    // 3. Updating pre_roll_ms/hang_time_ms via /api/radio/dongle-config mirrors to system_settings
    let (status, _, _) = h
        .request(
            Method::POST,
            "/api/radio/dongle-config",
            Some(&token),
            Some(json!({ "pre_roll_ms": 620, "hang_time_ms": 950 })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    {
        let conn = open_connection(&h.config.db_path).expect("open db");
        let settings = sdr_core::db::get_system_settings(&conn).expect("system_settings");
        assert_eq!(settings.pre_roll_ms, 620);
        assert_eq!(settings.hang_time_ms, 950);
    }

    // 4. PUT /api/radio/channels with focused_slot = 1 returns slot 1's freq/mod/squelch
    let (status, _, bytes) = h
        .request(
            Method::PUT,
            "/api/radio/channels",
            Some(&token),
            Some(json!({
                "focused_slot": 1,
                "channels": [
                    { "name": "Tower", "frequency_hz": 118_200_000, "modulation": "AM", "squelch_threshold": -40.0 },
                    { "name": "Approach", "frequency_hz": 119_100_000, "modulation": "NFM", "squelch_threshold": -52.5 }
                ]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let act_resp: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(act_resp["focused_slot"], 1);
    assert_eq!(act_resp["frequency_hz"], 119_100_000);
    assert_eq!(act_resp["modulation"], "NFM");
    assert_eq!(act_resp["squelch_threshold"], -52.5);
}
