//! Shared domain, database, and API data models for SDR-Recorder.

use std::fmt;
use std::str::FromStr;

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSqlOutput, ValueRef};
use rusqlite::ToSql;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Supported radio demodulation modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Modulation {
    #[default]
    Am,
    Nfm,
    Wfm,
    Usb,
    Lsb,
}

/// Error returned when parsing an unknown modulation string.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("unsupported modulation '{0}'; expected one of AM, NFM, WFM, USB, LSB")]
pub struct ParseModulationError(pub String);

impl Modulation {
    /// Return the canonical uppercase database/API string representation.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Am => "AM",
            Self::Nfm => "NFM",
            Self::Wfm => "WFM",
            Self::Usb => "USB",
            Self::Lsb => "LSB",
        }
    }
}

impl fmt::Display for Modulation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Modulation {
    type Err = ParseModulationError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "AM" => Ok(Self::Am),
            "NFM" => Ok(Self::Nfm),
            "WFM" => Ok(Self::Wfm),
            "USB" => Ok(Self::Usb),
            "LSB" => Ok(Self::Lsb),
            _ => Err(ParseModulationError(raw.to_string())),
        }
    }
}

impl ToSql for Modulation {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
    }
}

impl FromSql for Modulation {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let s = value.as_str()?;
        Self::from_str(s).map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

/// One frequency entry inside a multi-frequency channel preset (1 to 3 per channel).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubChannelConfig {
    #[serde(default)]
    pub name: Option<String>,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    #[serde(default)]
    pub squelch_threshold: Option<f64>,
}

/// Saved channel preset record (supports legacy 1-frequency rows and 1–3 sub-frequencies).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetChannel {
    pub id: i64,
    pub name: String,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    pub squelch_threshold: Option<f64>,
    pub category: String,
    pub frequencies: Vec<SubChannelConfig>,
    pub created_at: Option<String>,
}

/// Active sub-channel slot currently armed in the DSP engine (`slot` in `0..=2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveChannelSlot {
    pub slot: u8,
    pub preset_id: Option<i64>,
    pub name: String,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    pub squelch_threshold: f64,
    pub is_focused: bool,
}

/// RTL-SDR tuner and receiver configuration row (`radio_config` singleton `id = 1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadioConfig {
    pub id: i64,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    pub squelch_threshold: f64,
    pub rf_gain: f64,
    pub gain_mode: String,
    pub ppm_offset: i32,
    pub bias_tee: i32,
    pub direct_sampling: i32,
    pub device_index: u32,
    pub sample_rate: u32,
    pub pre_roll_ms: u32,
    pub hang_time_ms: u32,
    pub updated_at: Option<String>,
}

impl Default for RadioConfig {
    fn default() -> Self {
        Self {
            id: 1,
            frequency_hz: 118_200_000,
            modulation: Modulation::Am,
            squelch_threshold: -42.0,
            rf_gain: 38.6,
            gain_mode: "manual".to_string(),
            ppm_offset: 0,
            bias_tee: 0,
            direct_sampling: 0,
            device_index: 0,
            sample_rate: 2_048_000,
            pre_roll_ms: 500,
            hang_time_ms: 800,
            updated_at: None,
        }
    }
}

/// NovaSDR-inspired RF waterfall backend and default display settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaterfallSettings {
    pub waterfall_fft_size: u32,
    pub waterfall_size: u32,
    pub waterfall_compression: String,
    pub waterfall_brightness_offset: i32,
    pub waterfall_colormap: String,
    pub waterfall_min_db: f64,
    pub waterfall_max_db: f64,
    pub waterfall_auto_range: i32,
    pub waterfall_fps: u32,
    pub waterfall_dc_spike_removal: i32,
    pub waterfall_dc_spike_width_hz: u32,
}

impl Default for WaterfallSettings {
    fn default() -> Self {
        Self {
            waterfall_fft_size: 16384,
            waterfall_size: 1024,
            waterfall_compression: "zstd".to_string(),
            waterfall_brightness_offset: 0,
            waterfall_colormap: "turbo".to_string(),
            waterfall_min_db: -105.0,
            waterfall_max_db: -15.0,
            waterfall_auto_range: 1,
            waterfall_fps: 20,
            waterfall_dc_spike_removal: 1,
            waterfall_dc_spike_width_hz: 4_000,
        }
    }
}

/// System recording, retention, timezone, and waterfall settings (`system_settings` `id = 1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemSettings {
    pub id: i64,
    pub retention_days: i64,
    pub max_disk_usage_percent: u8,
    pub audio_format: String,
    pub min_speech_duration_ms: u32,
    pub pre_roll_ms: u32,
    pub hang_time_ms: u32,
    pub max_transmission_sec: u32,
    pub enable_squelch_tail_suppression: i32,
    pub server_timezone: String,
    pub waterfall_fft_size: u32,
    pub waterfall_size: u32,
    pub waterfall_compression: String,
    pub waterfall_brightness_offset: i32,
    pub waterfall_colormap: String,
    pub waterfall_min_db: f64,
    pub waterfall_max_db: f64,
    pub waterfall_auto_range: i32,
    pub waterfall_fps: u32,
    pub waterfall_dc_spike_removal: i32,
    pub waterfall_dc_spike_width_hz: u32,
}

impl Default for SystemSettings {
    fn default() -> Self {
        let wf = WaterfallSettings::default();
        Self {
            id: 1,
            retention_days: 14,
            max_disk_usage_percent: 90,
            audio_format: "opus".to_string(),
            min_speech_duration_ms: 300,
            pre_roll_ms: 500,
            hang_time_ms: 1000,
            max_transmission_sec: 300,
            enable_squelch_tail_suppression: 1,
            server_timezone: "auto".to_string(),
            waterfall_fft_size: wf.waterfall_fft_size,
            waterfall_size: wf.waterfall_size,
            waterfall_compression: wf.waterfall_compression,
            waterfall_brightness_offset: wf.waterfall_brightness_offset,
            waterfall_colormap: wf.waterfall_colormap,
            waterfall_min_db: wf.waterfall_min_db,
            waterfall_max_db: wf.waterfall_max_db,
            waterfall_auto_range: wf.waterfall_auto_range,
            waterfall_fps: wf.waterfall_fps,
            waterfall_dc_spike_removal: wf.waterfall_dc_spike_removal,
            waterfall_dc_spike_width_hz: wf.waterfall_dc_spike_width_hz,
        }
    }
}

impl SystemSettings {
    /// Extract the waterfall-specific subset of settings.
    pub fn waterfall_settings(&self) -> WaterfallSettings {
        WaterfallSettings::from(self)
    }
}

impl From<&SystemSettings> for WaterfallSettings {
    fn from(s: &SystemSettings) -> Self {
        Self {
            waterfall_fft_size: s.waterfall_fft_size,
            waterfall_size: s.waterfall_size,
            waterfall_compression: s.waterfall_compression.clone(),
            waterfall_brightness_offset: s.waterfall_brightness_offset,
            waterfall_colormap: s.waterfall_colormap.clone(),
            waterfall_min_db: s.waterfall_min_db,
            waterfall_max_db: s.waterfall_max_db,
            waterfall_auto_range: s.waterfall_auto_range,
            waterfall_fps: s.waterfall_fps,
            waterfall_dc_spike_removal: s.waterfall_dc_spike_removal,
            waterfall_dc_spike_width_hz: s.waterfall_dc_spike_width_hz,
        }
    }
}

/// Persisted transmission archive row (`transmissions` table).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransmissionRecord {
    pub id: i64,
    pub start_time: String,
    pub end_time: String,
    pub duration_sec: f64,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    pub peak_rssi_dbfs: f64,
    pub file_path: String,
    pub file_size_bytes: u64,
    pub notes: Option<String>,
    pub created_at: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modulation_parses_and_serializes_uppercase() {
        for (raw, expected) in [
            ("am", Modulation::Am),
            ("NFM", Modulation::Nfm),
            (" Wfm ", Modulation::Wfm),
            ("usb", Modulation::Usb),
            ("LsB", Modulation::Lsb),
        ] {
            let parsed = Modulation::from_str(raw).expect("valid modulation");
            assert_eq!(parsed, expected);
            let json = serde_json::to_string(&parsed).expect("serialize");
            assert_eq!(json, format!("\"{}\"", parsed.as_str()));
            let roundtrip: Modulation = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(roundtrip, parsed);
        }
        assert!(Modulation::from_str("DMR").is_err());
    }

    #[test]
    fn system_settings_extracts_waterfall_defaults() {
        let sys = SystemSettings::default();
        let wf = sys.waterfall_settings();
        assert_eq!(wf, WaterfallSettings::default());
        assert_eq!(wf.waterfall_fft_size, 16384);
        assert_eq!(wf.waterfall_compression, "zstd");
    }
}
