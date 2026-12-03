//! Live WebSocket streaming (`/ws/live` and `/live`) and broadcast types.

pub mod live;

use std::sync::Arc;

use sdr_core::dsp::pipeline::ChannelTelemetry;
use sdr_core::models::Modulation;
use serde::{Deserialize, Serialize};

/// Event broadcast from the SDR ingest engine to all connected WebSocket clients.
#[derive(Debug, Clone)]
pub enum LiveBroadcastEvent {
    /// Serialized JSON telemetry frame (`"type": "telemetry"`).
    Telemetry(Arc<String>),
    /// Framed binary `0x01` + `slot: u8` + `i16 LE PCM` audio for the global focused slot.
    Audio {
        slot: u8,
        squelch_open: bool,
        frame: Arc<Vec<u8>>,
    },
    /// Framed binary `0x02` + header + payload RF waterfall frame.
    Waterfall(Arc<Vec<u8>>),
}

/// JSON telemetry frame matching Spec Section 5.3.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryPayload {
    #[serde(rename = "type")]
    pub kind: String,
    pub active_channel_id: Option<i64>,
    pub active_channel_name: Option<String>,
    pub tuner_center_hz: Option<u64>,
    pub sample_rate: u32,
    pub hardware_connected: bool,
    #[serde(default)]
    pub adc_overload: bool,
    pub focused_slot: u8,
    pub rf_rssi_dbfs: f64,
    pub squelch_metric_dbfs: f64,
    pub rssi_dbfs: f64,
    pub squelch_open: bool,
    pub recording: bool,
    pub state: String,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    pub channels: Vec<ChannelTelemetry>,
}
