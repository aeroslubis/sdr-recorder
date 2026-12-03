//! Shared application state and receiver controller abstraction.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, RwLock};

use sdr_core::config::AppConfig;
use sdr_core::db::open_connection;
use sdr_core::dsp::pipeline::ChannelTelemetry;
use sdr_core::dsp::planner::compute_tuner_center;
use sdr_core::models::{ActiveChannelSlot, Modulation, RadioConfig, SystemSettings};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::ws::LiveBroadcastEvent;

/// Live hardware/DSP status snapshot returned by [`ReceiverController::status`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReceiverStatus {
    pub hardware_connected: bool,
    pub is_running: bool,
    pub is_recording: bool,
    #[serde(default)]
    pub adc_overload: bool,
    pub last_rssi: f64,
    pub squelch_state: String,
    pub tuner_center_hz: Option<u64>,
    pub focused_slot: u8,
    pub active_channel_id: Option<i64>,
    pub active_channel_name: Option<String>,
    pub channels: Vec<ChannelTelemetry>,
}

impl Default for ReceiverStatus {
    fn default() -> Self {
        Self {
            hardware_connected: false,
            is_running: false,
            is_recording: false,
            adc_overload: false,
            last_rssi: -100.0,
            squelch_state: "CLOSED".to_string(),
            tuner_center_hz: None,
            focused_slot: 0,
            active_channel_id: None,
            active_channel_name: None,
            channels: Vec::new(),
        }
    }
}

/// Auto-squelch calibration result returned by [`ReceiverController::auto_squelch`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoSquelchResult {
    pub squelch_threshold: f64,
    pub squelch_l: u32,
    pub frequency_hz: u64,
    pub modulation: Modulation,
}

/// Hardware restart result returned by [`ReceiverController::restart`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartStatus {
    pub success: bool,
    pub hardware_connected: bool,
    pub is_running: bool,
}

/// Enumerated RTL-SDR USB dongle metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadioDeviceInfo {
    pub index: u32,
    pub name: String,
    pub available: bool,
}

/// Async control interface decoupling REST routes from the live SDR ingest engine.
#[axum::async_trait]
pub trait ReceiverController: Send + Sync {
    async fn status(&self) -> ReceiverStatus;

    async fn apply_radio_config(
        &self,
        config: RadioConfig,
        channels: Vec<ActiveChannelSlot>,
    ) -> anyhow::Result<()>;

    async fn set_focus(&self, slot: u8) -> anyhow::Result<()>;

    async fn update_squelch(&self, slot: u8, threshold_dbfs: f64) -> anyhow::Result<()>;

    async fn update_system_settings(&self, settings: SystemSettings) -> anyhow::Result<()>;

    async fn auto_squelch(&self, slot: u8) -> anyhow::Result<AutoSquelchResult>;

    async fn restart(&self, reset_usb: bool) -> anyhow::Result<RestartStatus>;

    async fn list_devices(&self) -> Vec<RadioDeviceInfo>;

    /// Update the server-side FFT zoom viewport `[start_ratio, end_ratio]` in `[0.0, 1.0]`.
    async fn set_waterfall_view(&self, _start_ratio: f64, _end_ratio: f64) -> anyhow::Result<()> {
        Ok(())
    }

    /// Subscribe to live WebSocket broadcast events (`telemetry`, `0x01` audio, `0x02` waterfall).
    fn subscribe_live(&self) -> Option<broadcast::Receiver<LiveBroadcastEvent>> {
        None
    }
}

#[derive(Debug, Default)]
struct StubReceiverInner {
    radio_config: RadioConfig,
    channels: Vec<ActiveChannelSlot>,
    system_settings: SystemSettings,
    focused_slot: u8,
    tuner_center_hz: Option<u64>,
}

/// Default offline/fallback [`ReceiverController`] used when no live ingest engine is attached.
#[derive(Debug)]
pub struct StubReceiverController {
    test_mode: bool,
    inner: RwLock<StubReceiverInner>,
}

impl StubReceiverController {
    /// Create a stub controller initialized with `radio_config`, `channels`, and `system_settings`.
    pub fn new(
        test_mode: bool,
        radio_config: RadioConfig,
        channels: Vec<ActiveChannelSlot>,
        system_settings: SystemSettings,
    ) -> Self {
        let focused_slot = channels
            .iter()
            .find(|c| c.is_focused)
            .map(|c| c.slot)
            .unwrap_or(0);
        let tuner_center_hz = compute_center_from_slots(&channels, &radio_config);
        Self {
            test_mode,
            inner: RwLock::new(StubReceiverInner {
                radio_config,
                channels,
                system_settings,
                focused_slot,
                tuner_center_hz,
            }),
        }
    }
}

#[axum::async_trait]
impl ReceiverController for StubReceiverController {
    async fn status(&self) -> ReceiverStatus {
        let guard = self.inner.read().expect("stub receiver lock poisoned");
        let active_channel_id = guard
            .channels
            .iter()
            .find(|c| c.is_focused)
            .or_else(|| guard.channels.first())
            .and_then(|c| c.preset_id);
        ReceiverStatus {
            hardware_connected: false,
            is_running: false,
            is_recording: false,
            adc_overload: false,
            last_rssi: -100.0,
            squelch_state: "CLOSED".to_string(),
            tuner_center_hz: guard.tuner_center_hz,
            focused_slot: guard.focused_slot,
            active_channel_id,
            active_channel_name: None,
            channels: Vec::new(),
        }
    }

    async fn apply_radio_config(
        &self,
        config: RadioConfig,
        channels: Vec<ActiveChannelSlot>,
    ) -> anyhow::Result<()> {
        let mut guard = self.inner.write().expect("stub receiver lock poisoned");
        let tuner_center_hz = compute_center_from_slots(&channels, &config);
        let focused_slot = channels
            .iter()
            .find(|c| c.is_focused)
            .map(|c| c.slot)
            .unwrap_or(0);
        guard.radio_config = config;
        guard.channels = channels;
        guard.focused_slot = focused_slot;
        guard.tuner_center_hz = tuner_center_hz;
        Ok(())
    }

    async fn set_focus(&self, slot: u8) -> anyhow::Result<()> {
        let mut guard = self.inner.write().expect("stub receiver lock poisoned");
        guard.focused_slot = slot;
        for ch in &mut guard.channels {
            ch.is_focused = ch.slot == slot;
        }
        Ok(())
    }

    async fn update_squelch(&self, slot: u8, threshold_dbfs: f64) -> anyhow::Result<()> {
        let mut guard = self.inner.write().expect("stub receiver lock poisoned");
        if let Some(ch) = guard.channels.iter_mut().find(|c| c.slot == slot) {
            ch.squelch_threshold = threshold_dbfs;
        }
        if slot == 0 {
            guard.radio_config.squelch_threshold = threshold_dbfs;
        }
        Ok(())
    }

    async fn update_system_settings(&self, settings: SystemSettings) -> anyhow::Result<()> {
        let mut guard = self.inner.write().expect("stub receiver lock poisoned");
        guard.system_settings = settings;
        Ok(())
    }

    async fn auto_squelch(&self, _slot: u8) -> anyhow::Result<AutoSquelchResult> {
        anyhow::bail!("Hardware RTL-SDR dongle not connected")
    }

    async fn restart(&self, _reset_usb: bool) -> anyhow::Result<RestartStatus> {
        Ok(RestartStatus {
            success: false,
            hardware_connected: false,
            is_running: false,
        })
    }

    async fn list_devices(&self) -> Vec<RadioDeviceInfo> {
        if self.test_mode {
            return Vec::new();
        }
        enumerate_rtl_test_devices()
    }
}

/// Shared Axum application state cloned cheaply across handlers.
#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub db_path: PathBuf,
    pub test_mode: bool,
    pub revoked_tokens: Arc<RwLock<HashSet<String>>>,
    pub receiver: Arc<dyn ReceiverController>,
}

impl AppState {
    /// Construct application state with an explicit [`ReceiverController`].
    pub fn new(config: AppConfig, test_mode: bool, receiver: Arc<dyn ReceiverController>) -> Self {
        let db_path = config.db_path.clone();
        Self {
            config,
            db_path,
            test_mode,
            revoked_tokens: Arc::new(RwLock::new(HashSet::new())),
            receiver,
        }
    }

    /// Construct application state backed by [`StubReceiverController`].
    pub fn with_stub(
        config: AppConfig,
        test_mode: bool,
        radio_config: RadioConfig,
        channels: Vec<ActiveChannelSlot>,
        system_settings: SystemSettings,
    ) -> Self {
        let stub = Arc::new(StubReceiverController::new(
            test_mode,
            radio_config,
            channels,
            system_settings,
        ));
        Self::new(config, test_mode, stub)
    }

    /// Open a configured WAL-mode SQLite connection to the active database.
    pub fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
        open_connection(&self.db_path)
    }
}

fn compute_center_from_slots(
    channels: &[ActiveChannelSlot],
    radio_config: &RadioConfig,
) -> Option<u64> {
    if channels.is_empty() {
        return Some(radio_config.frequency_hz);
    }
    let subs: Vec<sdr_core::models::SubChannelConfig> = channels
        .iter()
        .map(|c| sdr_core::models::SubChannelConfig {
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

/// Parse `rtl_test -t` device output when available on the host.
pub fn enumerate_rtl_test_devices() -> Vec<RadioDeviceInfo> {
    let Ok(output) = Command::new("rtl_test").arg("-t").output() else {
        return Vec::new();
    };
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push('\n');
    combined.push_str(&String::from_utf8_lossy(&output.stderr));

    let mut devices = Vec::new();
    for line in combined.lines() {
        let trimmed = line.trim();
        let Some((idx_raw, name_raw)) = trimmed.split_once(':') else {
            continue;
        };
        let Ok(index) = idx_raw.trim().parse::<u32>() else {
            continue;
        };
        let name = name_raw.trim();
        if !name.is_empty() {
            devices.push(RadioDeviceInfo {
                index,
                name: format!("Device {index}: {name}"),
                available: true,
            });
        }
    }
    devices
}
