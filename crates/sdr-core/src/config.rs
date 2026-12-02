//! Environment and runtime configuration for SDR-Recorder NVR.

use std::env;
use std::path::PathBuf;
use std::str::FromStr;

use crate::models::Modulation;

/// Application configuration loaded from `.env` and process environment variables.
#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    pub storage_dir: PathBuf,
    pub recordings_dir: PathBuf,
    pub db_path: PathBuf,
    pub sdr_port: u16,
    pub http_access_log: bool,
    pub strict_requirements: bool,
    pub jwt_secret: String,
    pub jwt_algorithm: String,
    pub jwt_expiration_hours: u64,
    pub jwt_remember_expiration_days: u64,
    pub default_admin_username: String,
    pub default_admin_password: String,
    pub default_frequency_hz: u64,
    pub default_modulation: Modulation,
    pub default_squelch_threshold: f64,
    pub default_rf_gain: f64,
    pub default_gain_mode: String,
    pub default_ppm_offset: i32,
    pub default_bias_tee: i32,
    pub default_direct_sampling: i32,
    pub default_device_index: u32,
    pub default_sample_rate: u32,
    pub default_pre_roll_ms: u32,
    pub default_hang_time_ms: u32,
    pub default_retention_days: i64,
    pub default_max_disk_usage_percent: u8,
    pub default_audio_format: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let storage_dir = PathBuf::from("storage");
        let recordings_dir = storage_dir.join("recordings");
        let db_path = storage_dir.join("sdr_recorder.db");
        Self {
            storage_dir,
            recordings_dir,
            db_path,
            sdr_port: 8000,
            http_access_log: false,
            strict_requirements: false,
            jwt_secret: "sdr-recorder-nvr-default-secret-key-change-in-production".to_string(),
            jwt_algorithm: "HS256".to_string(),
            jwt_expiration_hours: 24,
            jwt_remember_expiration_days: 30,
            default_admin_username: "admin".to_string(),
            default_admin_password: "12345".to_string(),
            default_frequency_hz: 118_200_000,
            default_modulation: Modulation::Am,
            default_squelch_threshold: -42.0,
            default_rf_gain: 38.6,
            default_gain_mode: "manual".to_string(),
            default_ppm_offset: 0,
            default_bias_tee: 0,
            default_direct_sampling: 0,
            default_device_index: 0,
            default_sample_rate: 2_048_000,
            default_pre_roll_ms: 500,
            default_hang_time_ms: 800,
            default_retention_days: 14,
            default_max_disk_usage_percent: 90,
            default_audio_format: "opus".to_string(),
        }
    }
}

impl AppConfig {
    /// Load configuration from `.env` (if present) and environment variables,
    /// falling back to v1-compatible defaults.
    pub fn from_env() -> Self {
        dotenvy::dotenv().ok();
        Self::from_lookup(|key| env::var(key).ok())
    }

    /// Build configuration using an explicit key lookup function (testable without mutating env).
    pub fn from_lookup<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let defaults = Self::default();
        let storage_dir = lookup("SDR_STORAGE_DIR")
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or(defaults.storage_dir);
        let recordings_dir = storage_dir.join("recordings");
        let db_path = lookup("SDR_DB_PATH")
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| storage_dir.join("sdr_recorder.db"));

        Self {
            storage_dir,
            recordings_dir,
            db_path,
            sdr_port: lookup_parse(&lookup, "SDR_PORT", defaults.sdr_port),
            http_access_log: lookup_bool(&lookup, "HTTP_ACCESS_LOG", defaults.http_access_log),
            strict_requirements: lookup_bool(
                &lookup,
                "STRICT_REQUIREMENTS",
                defaults.strict_requirements,
            ),
            jwt_secret: lookup_string(&lookup, "JWT_SECRET", &defaults.jwt_secret),
            jwt_algorithm: defaults.jwt_algorithm,
            jwt_expiration_hours: lookup_parse(
                &lookup,
                "JWT_EXPIRATION_HOURS",
                defaults.jwt_expiration_hours,
            ),
            jwt_remember_expiration_days: lookup_parse(
                &lookup,
                "JWT_REMEMBER_EXPIRATION_DAYS",
                defaults.jwt_remember_expiration_days,
            ),
            default_admin_username: lookup_string(
                &lookup,
                "DEFAULT_ADMIN_USERNAME",
                &defaults.default_admin_username,
            ),
            default_admin_password: lookup_string(
                &lookup,
                "DEFAULT_ADMIN_PASSWORD",
                &defaults.default_admin_password,
            ),
            default_frequency_hz: lookup_parse(
                &lookup,
                "DEFAULT_FREQUENCY_HZ",
                defaults.default_frequency_hz,
            ),
            default_modulation: lookup_parse(
                &lookup,
                "DEFAULT_MODULATION",
                defaults.default_modulation,
            ),
            default_squelch_threshold: lookup_parse(
                &lookup,
                "DEFAULT_SQUELCH_THRESHOLD",
                defaults.default_squelch_threshold,
            ),
            default_rf_gain: lookup_parse(&lookup, "DEFAULT_RF_GAIN", defaults.default_rf_gain),
            default_gain_mode: lookup_string(
                &lookup,
                "DEFAULT_GAIN_MODE",
                &defaults.default_gain_mode,
            ),
            default_ppm_offset: lookup_parse(
                &lookup,
                "DEFAULT_PPM_OFFSET",
                defaults.default_ppm_offset,
            ),
            default_bias_tee: lookup_parse(&lookup, "DEFAULT_BIAS_TEE", defaults.default_bias_tee),
            default_direct_sampling: lookup_parse(
                &lookup,
                "DEFAULT_DIRECT_SAMPLING",
                defaults.default_direct_sampling,
            ),
            default_device_index: lookup_parse(
                &lookup,
                "DEFAULT_DEVICE_INDEX",
                defaults.default_device_index,
            ),
            default_sample_rate: lookup_parse(
                &lookup,
                "DEFAULT_SAMPLE_RATE",
                defaults.default_sample_rate,
            ),
            default_pre_roll_ms: lookup_parse(
                &lookup,
                "DEFAULT_PRE_ROLL_MS",
                defaults.default_pre_roll_ms,
            ),
            default_hang_time_ms: lookup_parse(
                &lookup,
                "DEFAULT_HANG_TIME_MS",
                defaults.default_hang_time_ms,
            ),
            default_retention_days: lookup_parse(
                &lookup,
                "DEFAULT_RETENTION_DAYS",
                defaults.default_retention_days,
            ),
            default_max_disk_usage_percent: lookup_parse(
                &lookup,
                "DEFAULT_MAX_DISK_USAGE_PERCENT",
                defaults.default_max_disk_usage_percent,
            ),
            default_audio_format: lookup_string(
                &lookup,
                "DEFAULT_AUDIO_FORMAT",
                &defaults.default_audio_format,
            ),
        }
    }
}

fn lookup_string<F: Fn(&str) -> Option<String>>(lookup: &F, key: &str, default: &str) -> String {
    lookup(key)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn lookup_parse<T: FromStr, F: Fn(&str) -> Option<String>>(lookup: &F, key: &str, default: T) -> T {
    lookup(key)
        .and_then(|raw| raw.trim().parse::<T>().ok())
        .unwrap_or(default)
}

fn lookup_bool<F: Fn(&str) -> Option<String>>(lookup: &F, key: &str, default: bool) -> bool {
    match lookup(key) {
        Some(raw) => matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        None => default,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn from_lookup_parses_overrides_and_storage_paths() {
        let vars = HashMap::from([
            ("SDR_STORAGE_DIR", "/var/lib/sdr"),
            ("SDR_PORT", "9090"),
            ("HTTP_ACCESS_LOG", "YES"),
            ("STRICT_REQUIREMENTS", "1"),
            ("DEFAULT_MODULATION", "nfm"),
            ("DEFAULT_FREQUENCY_HZ", "434750000"),
            ("DEFAULT_SQUELCH_THRESHOLD", "-48.5"),
        ]);

        let cfg = AppConfig::from_lookup(|k| vars.get(k).map(|v| (*v).to_string()));
        assert_eq!(cfg.storage_dir, PathBuf::from("/var/lib/sdr"));
        assert_eq!(cfg.recordings_dir, PathBuf::from("/var/lib/sdr/recordings"));
        assert_eq!(cfg.db_path, PathBuf::from("/var/lib/sdr/sdr_recorder.db"));
        assert_eq!(cfg.sdr_port, 9090);
        assert!(cfg.http_access_log);
        assert!(cfg.strict_requirements);
        assert_eq!(cfg.default_modulation, Modulation::Nfm);
        assert_eq!(cfg.default_frequency_hz, 434_750_000);
        assert!((cfg.default_squelch_threshold - (-48.5)).abs() < 1e-6);
        assert_eq!(cfg.default_admin_username, "admin");
        assert_eq!(cfg.default_admin_password, "12345");
    }

    #[test]
    fn from_lookup_ignores_invalid_numeric_or_blank_values() {
        let vars = HashMap::from([
            ("SDR_STORAGE_DIR", "   "),
            ("DEFAULT_FREQUENCY_HZ", "not-a-number"),
            ("DEFAULT_MODULATION", "invalid"),
            ("DEFAULT_ADMIN_USERNAME", ""),
        ]);

        let cfg = AppConfig::from_lookup(|k| vars.get(k).map(|v| (*v).to_string()));
        assert_eq!(cfg.storage_dir, PathBuf::from("storage"));
        assert_eq!(cfg.default_frequency_hz, 118_200_000);
        assert_eq!(cfg.default_modulation, Modulation::Am);
        assert_eq!(cfg.default_admin_username, "admin");
    }
}
