//! System monitoring, clock/timezone, and settings endpoints (`/api/system/{stats,time,settings}`).

use std::fs;
use std::path::Path;
use std::process::Command;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{Offset, Utc};
use rusqlite::{params, OptionalExtension};
use sdr_core::db::get_system_settings;
use sdr_core::models::SystemSettings;
use sdr_core::utils::timezone::{resolve_timezone, validate_timezone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthenticatedUser;
use crate::error::ApiError;
use crate::state::AppState;

/// Build the `/api/system` sub-router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/stats", get(get_stats))
        .route("/time", get(get_time))
        .route("/settings", get(get_settings).post(update_settings))
}

#[derive(Debug, Serialize)]
struct MemoryStats {
    total_bytes: u64,
    used_bytes: u64,
    available_bytes: u64,
    percent: f64,
}

#[derive(Debug, Serialize)]
struct StorageStats {
    total_bytes: u64,
    used_bytes: u64,
    free_bytes: u64,
    total_gb: f64,
    used_gb: f64,
    free_gb: f64,
    percent: f64,
}

#[derive(Debug, Deserialize)]
struct SystemSettingsUpdate {
    retention_days: Option<i64>,
    max_disk_usage_percent: Option<u8>,
    audio_format: Option<String>,
    min_speech_duration_ms: Option<u32>,
    pre_roll_ms: Option<u32>,
    hang_time_ms: Option<u32>,
    max_transmission_sec: Option<u32>,
    enable_squelch_tail_suppression: Option<i32>,
    server_timezone: Option<String>,
    waterfall_fft_size: Option<u32>,
    waterfall_size: Option<u32>,
    waterfall_compression: Option<String>,
    waterfall_brightness_offset: Option<i32>,
    waterfall_colormap: Option<String>,
    waterfall_min_db: Option<f64>,
    waterfall_max_db: Option<f64>,
    waterfall_auto_range: Option<i32>,
    waterfall_fps: Option<u32>,
    waterfall_dc_spike_removal: Option<i32>,
    waterfall_dc_spike_width_hz: Option<u32>,
}

async fn get_stats(_user: AuthenticatedUser, State(state): State<AppState>) -> Json<Value> {
    let status = state.receiver.status().await;
    let cpu_percent = read_cpu_percent();
    let memory = read_memory_stats();
    let storage = read_storage_stats(&state.config.storage_dir);

    Json(json!({
        "hardware_connected": status.hardware_connected,
        "is_hardware_connected": status.hardware_connected,
        "is_running": status.is_running,
        "is_recording": status.is_recording,
        "cpu_percent": cpu_percent,
        "memory": memory,
        "storage": storage,
    }))
}

async fn get_time(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    let conn = state.open_db()?;
    let configured_tz: String = conn
        .query_row(
            "SELECT server_timezone FROM system_settings WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_else(|| "auto".to_string());

    let tz = resolve_timezone(&configured_tz);
    let now_local = Utc::now().with_timezone(&tz);
    let offset_sec = now_local.offset().fix().local_minus_utc();
    let hours = (offset_sec / 3600).abs();
    let mins = (offset_sec.abs() % 3600) / 60;
    let sign = if offset_sec >= 0 { '+' } else { '-' };
    let utc_offset_str = format!("UTC{sign}{hours:02}:{mins:02}");
    let tz_abbr = now_local.format("%Z").to_string();

    Ok(Json(json!({
        "timezone": tz.to_string(),
        "configured_timezone": if configured_tz.trim().is_empty() { "auto" } else { configured_tz.trim() },
        "tz_abbreviation": tz_abbr,
        "utc_offset_seconds": offset_sec,
        "utc_offset_str": utc_offset_str,
        "server_time_iso": now_local.to_rfc3339(),
        "server_time_formatted": now_local.format("%Y-%m-%d %H:%M:%S").to_string(),
        "supported_timezones": [
            "auto",
            "Asia/Jakarta",
            "Asia/Makassar",
            "Asia/Jayapura",
            "UTC",
            "Asia/Singapore",
            "Asia/Bangkok",
            "Asia/Tokyo",
            "Australia/Sydney",
            "Europe/London",
            "America/New_York",
        ],
    })))
}

async fn get_settings(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    let conn = state.open_db()?;
    let settings = get_system_settings(&conn)?;
    Ok(Json(serialize_settings_without_id(&settings)))
}

async fn update_settings(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Json(payload): Json<SystemSettingsUpdate>,
) -> Result<Json<Value>, ApiError> {
    let mirror_pre_roll = payload.pre_roll_ms.is_some();
    let mirror_hang_time = payload.hang_time_ms.is_some();
    let updated = {
        let conn = state.open_db()?;
        let current = get_system_settings(&conn).unwrap_or_default();
        merge_and_validate_settings(&current, payload)?
    };

    state
        .receiver
        .update_system_settings(updated.clone())
        .await?;

    {
        let mut conn = state.open_db()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO system_settings (
                id, retention_days, max_disk_usage_percent, audio_format,
                min_speech_duration_ms, pre_roll_ms, hang_time_ms,
                max_transmission_sec, enable_squelch_tail_suppression, server_timezone,
                waterfall_fft_size, waterfall_size, waterfall_compression,
                waterfall_brightness_offset, waterfall_colormap,
                waterfall_min_db, waterfall_max_db, waterfall_auto_range, waterfall_fps,
                waterfall_dc_spike_removal, waterfall_dc_spike_width_hz
            ) VALUES (
                1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20
            )
            ON CONFLICT(id) DO UPDATE SET
                retention_days = excluded.retention_days,
                max_disk_usage_percent = excluded.max_disk_usage_percent,
                audio_format = excluded.audio_format,
                min_speech_duration_ms = excluded.min_speech_duration_ms,
                pre_roll_ms = excluded.pre_roll_ms,
                hang_time_ms = excluded.hang_time_ms,
                max_transmission_sec = excluded.max_transmission_sec,
                enable_squelch_tail_suppression = excluded.enable_squelch_tail_suppression,
                server_timezone = excluded.server_timezone,
                waterfall_fft_size = excluded.waterfall_fft_size,
                waterfall_size = excluded.waterfall_size,
                waterfall_compression = excluded.waterfall_compression,
                waterfall_brightness_offset = excluded.waterfall_brightness_offset,
                waterfall_colormap = excluded.waterfall_colormap,
                waterfall_min_db = excluded.waterfall_min_db,
                waterfall_max_db = excluded.waterfall_max_db,
                waterfall_auto_range = excluded.waterfall_auto_range,
                waterfall_fps = excluded.waterfall_fps,
                waterfall_dc_spike_removal = excluded.waterfall_dc_spike_removal,
                waterfall_dc_spike_width_hz = excluded.waterfall_dc_spike_width_hz",
            params![
                updated.retention_days,
                updated.max_disk_usage_percent,
                &updated.audio_format,
                updated.min_speech_duration_ms,
                updated.pre_roll_ms,
                updated.hang_time_ms,
                updated.max_transmission_sec,
                updated.enable_squelch_tail_suppression,
                &updated.server_timezone,
                updated.waterfall_fft_size,
                updated.waterfall_size,
                &updated.waterfall_compression,
                updated.waterfall_brightness_offset,
                &updated.waterfall_colormap,
                updated.waterfall_min_db,
                updated.waterfall_max_db,
                updated.waterfall_auto_range,
                updated.waterfall_fps,
                updated.waterfall_dc_spike_removal,
                updated.waterfall_dc_spike_width_hz,
            ],
        )?;
        if mirror_pre_roll || mirror_hang_time {
            tx.execute(
                "UPDATE radio_config
                 SET pre_roll_ms = CASE WHEN ?1 THEN ?2 ELSE pre_roll_ms END,
                     hang_time_ms = CASE WHEN ?3 THEN ?4 ELSE hang_time_ms END,
                     updated_at = CURRENT_TIMESTAMP
                 WHERE id = 1",
                params![
                    mirror_pre_roll,
                    updated.pre_roll_ms,
                    mirror_hang_time,
                    updated.hang_time_ms,
                ],
            )?;
        }
        tx.commit()?;
    }

    Ok(Json(serialize_settings_without_id(&updated)))
}

fn merge_and_validate_settings(
    current: &SystemSettings,
    payload: SystemSettingsUpdate,
) -> Result<SystemSettings, ApiError> {
    let retention_days = payload.retention_days.unwrap_or(current.retention_days);
    if !(1..=3650).contains(&retention_days) {
        return Err(ApiError::bad_request(
            "retention_days must be between 1 and 3650",
        ));
    }

    let max_disk_usage_percent = payload
        .max_disk_usage_percent
        .unwrap_or(current.max_disk_usage_percent);
    if !(10..=99).contains(&max_disk_usage_percent) {
        return Err(ApiError::bad_request(
            "max_disk_usage_percent must be between 10 and 99",
        ));
    }

    let audio_format = payload
        .audio_format
        .unwrap_or_else(|| current.audio_format.clone())
        .trim()
        .to_ascii_lowercase();
    if !matches!(audio_format.as_str(), "wav" | "flac" | "opus" | "mp3") {
        return Err(ApiError::bad_request(
            "audio_format must be one of wav, flac, opus, mp3",
        ));
    }

    let min_speech_duration_ms = payload
        .min_speech_duration_ms
        .unwrap_or(current.min_speech_duration_ms);
    if !(50..=5000).contains(&min_speech_duration_ms) {
        return Err(ApiError::bad_request(
            "min_speech_duration_ms must be between 50 and 5000",
        ));
    }

    let pre_roll_ms = payload.pre_roll_ms.unwrap_or(current.pre_roll_ms);
    if !(50..=5000).contains(&pre_roll_ms) {
        return Err(ApiError::bad_request(
            "pre_roll_ms must be between 50 and 5000",
        ));
    }

    let hang_time_ms = payload.hang_time_ms.unwrap_or(current.hang_time_ms);
    if !(50..=10000).contains(&hang_time_ms) {
        return Err(ApiError::bad_request(
            "hang_time_ms must be between 50 and 10000",
        ));
    }

    let max_transmission_sec = payload
        .max_transmission_sec
        .unwrap_or(current.max_transmission_sec);
    if !(10..=3600).contains(&max_transmission_sec) {
        return Err(ApiError::bad_request(
            "max_transmission_sec must be between 10 and 3600",
        ));
    }

    let enable_squelch_tail_suppression = payload
        .enable_squelch_tail_suppression
        .unwrap_or(current.enable_squelch_tail_suppression);
    if !(0..=1).contains(&enable_squelch_tail_suppression) {
        return Err(ApiError::bad_request(
            "enable_squelch_tail_suppression must be 0 or 1",
        ));
    }

    let raw_timezone = payload
        .server_timezone
        .unwrap_or_else(|| current.server_timezone.clone());
    let server_timezone = validate_timezone(&raw_timezone).map_err(ApiError::bad_request)?;

    let waterfall_fft_size = payload
        .waterfall_fft_size
        .unwrap_or(current.waterfall_fft_size);
    if !matches!(waterfall_fft_size, 4096 | 8192 | 16384 | 32768 | 65536) {
        return Err(ApiError::bad_request(
            "waterfall_fft_size must be one of 4096, 8192, 16384, 32768, 65536",
        ));
    }

    let waterfall_size = payload.waterfall_size.unwrap_or(current.waterfall_size);
    if !matches!(waterfall_size, 512 | 1024 | 2048) {
        return Err(ApiError::bad_request(
            "waterfall_size must be one of 512, 1024, 2048",
        ));
    }

    let waterfall_compression = payload
        .waterfall_compression
        .unwrap_or_else(|| current.waterfall_compression.clone())
        .trim()
        .to_ascii_lowercase();
    if !matches!(waterfall_compression.as_str(), "zstd" | "none") {
        return Err(ApiError::bad_request(
            "waterfall_compression must be 'zstd' or 'none'",
        ));
    }

    let waterfall_brightness_offset = payload
        .waterfall_brightness_offset
        .unwrap_or(current.waterfall_brightness_offset);
    if !(-40..=40).contains(&waterfall_brightness_offset) {
        return Err(ApiError::bad_request(
            "waterfall_brightness_offset must be between -40 and 40",
        ));
    }

    let waterfall_colormap = payload
        .waterfall_colormap
        .unwrap_or_else(|| current.waterfall_colormap.clone())
        .trim()
        .to_ascii_lowercase();
    if waterfall_colormap.is_empty() || waterfall_colormap.len() > 32 {
        return Err(ApiError::bad_request("invalid waterfall_colormap"));
    }

    let waterfall_min_db = payload.waterfall_min_db.unwrap_or(current.waterfall_min_db);
    let waterfall_max_db = payload.waterfall_max_db.unwrap_or(current.waterfall_max_db);
    if !waterfall_min_db.is_finite()
        || !waterfall_max_db.is_finite()
        || waterfall_min_db >= waterfall_max_db
    {
        return Err(ApiError::bad_request(
            "waterfall_min_db must be strictly less than waterfall_max_db",
        ));
    }

    let waterfall_auto_range = payload
        .waterfall_auto_range
        .unwrap_or(current.waterfall_auto_range);
    if !(0..=1).contains(&waterfall_auto_range) {
        return Err(ApiError::bad_request("waterfall_auto_range must be 0 or 1"));
    }

    let waterfall_fps = payload.waterfall_fps.unwrap_or(current.waterfall_fps);
    if !(1..=60).contains(&waterfall_fps) {
        return Err(ApiError::bad_request(
            "waterfall_fps must be between 1 and 60",
        ));
    }

    let waterfall_dc_spike_removal = payload
        .waterfall_dc_spike_removal
        .unwrap_or(current.waterfall_dc_spike_removal);
    if !(0..=1).contains(&waterfall_dc_spike_removal) {
        return Err(ApiError::bad_request(
            "waterfall_dc_spike_removal must be 0 or 1",
        ));
    }

    let waterfall_dc_spike_width_hz = payload
        .waterfall_dc_spike_width_hz
        .unwrap_or(current.waterfall_dc_spike_width_hz);
    if !(500..=20_000).contains(&waterfall_dc_spike_width_hz) {
        return Err(ApiError::bad_request(
            "waterfall_dc_spike_width_hz must be between 500 and 20000",
        ));
    }

    Ok(SystemSettings {
        id: 1,
        retention_days,
        max_disk_usage_percent,
        audio_format,
        min_speech_duration_ms,
        pre_roll_ms,
        hang_time_ms,
        max_transmission_sec,
        enable_squelch_tail_suppression,
        server_timezone,
        waterfall_fft_size,
        waterfall_size,
        waterfall_compression,
        waterfall_brightness_offset,
        waterfall_colormap,
        waterfall_min_db,
        waterfall_max_db,
        waterfall_auto_range,
        waterfall_fps,
        waterfall_dc_spike_removal,
        waterfall_dc_spike_width_hz,
    })
}

fn serialize_settings_without_id(s: &SystemSettings) -> Value {
    json!({
        "retention_days": s.retention_days,
        "max_disk_usage_percent": s.max_disk_usage_percent,
        "audio_format": s.audio_format,
        "min_speech_duration_ms": s.min_speech_duration_ms,
        "pre_roll_ms": s.pre_roll_ms,
        "hang_time_ms": s.hang_time_ms,
        "max_transmission_sec": s.max_transmission_sec,
        "enable_squelch_tail_suppression": s.enable_squelch_tail_suppression,
        "server_timezone": s.server_timezone,
        "waterfall_fft_size": s.waterfall_fft_size,
        "waterfall_size": s.waterfall_size,
        "waterfall_compression": s.waterfall_compression,
        "waterfall_brightness_offset": s.waterfall_brightness_offset,
        "waterfall_colormap": s.waterfall_colormap,
        "waterfall_min_db": s.waterfall_min_db,
        "waterfall_max_db": s.waterfall_max_db,
        "waterfall_auto_range": s.waterfall_auto_range,
        "waterfall_fps": s.waterfall_fps,
        "waterfall_dc_spike_removal": s.waterfall_dc_spike_removal,
        "waterfall_dc_spike_width_hz": s.waterfall_dc_spike_width_hz,
    })
}

fn read_cpu_percent() -> f64 {
    let Ok(raw) = fs::read_to_string("/proc/loadavg") else {
        return 0.0;
    };
    let Some(first) = raw.split_whitespace().next() else {
        return 0.0;
    };
    let Ok(load1) = first.parse::<f64>() else {
        return 0.0;
    };
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get() as f64)
        .unwrap_or(1.0);
    let pct = ((load1 / cpus) * 100.0).min(100.0);
    (pct * 10.0).round() / 10.0
}

fn read_memory_stats() -> MemoryStats {
    let Ok(raw) = fs::read_to_string("/proc/meminfo") else {
        return MemoryStats {
            total_bytes: 0,
            used_bytes: 0,
            available_bytes: 0,
            percent: 0.0,
        };
    };

    let mut total_kb: Option<u64> = None;
    let mut avail_kb: Option<u64> = None;
    for line in raw.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(val_str) = rest.split_whitespace().next() else {
            continue;
        };
        let Ok(val_kb) = val_str.parse::<u64>() else {
            continue;
        };
        match key.trim() {
            "MemTotal" => total_kb = Some(val_kb),
            "MemAvailable" => avail_kb = Some(val_kb),
            _ => {}
        }
    }

    let total_bytes = total_kb.unwrap_or(0) * 1024;
    let available_bytes = avail_kb.unwrap_or(total_kb.unwrap_or(0) / 2) * 1024;
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    let percent = if total_bytes > 0 {
        ((used_bytes as f64 / total_bytes as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };

    MemoryStats {
        total_bytes,
        used_bytes,
        available_bytes,
        percent,
    }
}

fn read_storage_stats(storage_dir: &Path) -> StorageStats {
    let _ = fs::create_dir_all(storage_dir);
    let Ok(output) = Command::new("df")
        .args(["-P", "-B1"])
        .arg(storage_dir)
        .output()
    else {
        return empty_storage_stats();
    };
    if !output.status.success() {
        return empty_storage_stats();
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_df_storage_output(&stdout).unwrap_or_else(empty_storage_stats)
}

fn parse_df_storage_output(stdout: &str) -> Option<StorageStats> {
    let line = stdout.lines().rev().find(|l| !l.trim().is_empty())?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 4 {
        return None;
    }
    let total_bytes = cols[1].parse::<u64>().ok()?;
    let used_bytes = cols[2].parse::<u64>().ok()?;
    let free_bytes = cols[3].parse::<u64>().ok()?;

    // Match host `df` Capacity/Use% (used / (used + available)) so ext4 reserved blocks do not skew percentage.
    let df_percent = cols
        .get(4)
        .and_then(|raw| raw.strip_suffix('%'))
        .and_then(|num| num.parse::<f64>().ok());
    let usable_bytes = used_bytes.saturating_add(free_bytes);
    let computed_percent = if usable_bytes > 0 {
        ((used_bytes as f64 / usable_bytes as f64) * 1000.0).round() / 10.0
    } else if total_bytes > 0 {
        ((used_bytes as f64 / total_bytes as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    let percent = df_percent.unwrap_or(computed_percent).clamp(0.0, 100.0);

    let gib = 1024.0 * 1024.0 * 1024.0;
    Some(StorageStats {
        total_bytes,
        used_bytes,
        free_bytes,
        total_gb: ((total_bytes as f64 / gib) * 10.0).round() / 10.0,
        used_gb: ((used_bytes as f64 / gib) * 10.0).round() / 10.0,
        free_gb: ((free_bytes as f64 / gib) * 10.0).round() / 10.0,
        percent,
    })
}

fn empty_storage_stats() -> StorageStats {
    StorageStats {
        total_bytes: 0,
        used_bytes: 0,
        free_bytes: 0,
        total_gb: 0.0,
        used_gb: 0.0,
        free_gb: 0.0,
        percent: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_df_storage_output;

    #[test]
    fn parse_df_storage_output_matches_host_df_capacity_percent() {
        let sample = "Filesystem         1-blocks        Used   Available Capacity Mounted on\n\
                      /dev/sda2      120283103232 80767680512 33358028800      71% /\n";
        let stats = parse_df_storage_output(sample).expect("parse df output");
        assert_eq!(stats.total_bytes, 120_283_103_232);
        assert_eq!(stats.used_bytes, 80_767_680_512);
        assert_eq!(stats.free_bytes, 33_358_028_800);
        assert!((stats.percent - 71.0).abs() < 0.01);
        assert!((stats.total_gb - 112.0).abs() < 0.1);
        assert!((stats.used_gb - 75.2).abs() < 0.1);
    }
}
