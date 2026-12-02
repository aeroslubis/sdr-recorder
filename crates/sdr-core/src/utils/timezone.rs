//! Server timezone detection and resolution for recording paths and timestamps.

use std::env;
use std::fs;

use chrono_tz::Tz;
use rusqlite::{Connection, OptionalExtension};

/// Detect the host operating system's IANA timezone, falling back to `UTC`.
pub fn detect_host_timezone() -> Tz {
    if let Ok(tz_env) = env::var("TZ") {
        let cleaned = tz_env.trim().trim_start_matches(':');
        if !cleaned.is_empty() && !cleaned.eq_ignore_ascii_case("auto") {
            if let Ok(tz) = cleaned.parse::<Tz>() {
                return tz;
            }
        }
    }

    if let Ok(raw) = fs::read_to_string("/etc/timezone") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            if let Ok(tz) = trimmed.parse::<Tz>() {
                return tz;
            }
        }
    }

    if let Ok(target) = fs::read_link("/etc/localtime") {
        let target_str = target.to_string_lossy();
        if let Some((_, zone_name)) = target_str.split_once("zoneinfo/") {
            let trimmed = zone_name.trim();
            if !trimmed.is_empty() {
                if let Ok(tz) = trimmed.parse::<Tz>() {
                    return tz;
                }
            }
        }
    }

    chrono_tz::UTC
}

/// Resolve a configured timezone string (`"auto"` or IANA name) into a [`chrono_tz::Tz`].
pub fn resolve_timezone(cfg_tz: &str) -> Tz {
    let trimmed = cfg_tz.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return detect_host_timezone();
    }

    trimmed
        .parse::<Tz>()
        .unwrap_or_else(|_| detect_host_timezone())
}

/// Validate a configured timezone string (`"auto"` case-insensitive or a valid IANA [`chrono_tz::Tz`]).
pub fn validate_timezone(cfg_tz: &str) -> Result<String, String> {
    let trimmed = cfg_tz.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok("auto".to_string());
    }

    trimmed
        .parse::<Tz>()
        .map(|tz| tz.name().to_string())
        .map_err(|_| {
            format!("Invalid server_timezone '{trimmed}': must be 'auto' or a valid IANA timezone")
        })
}

/// Read `system_settings.server_timezone` (`id = 1`) from SQLite and resolve it.
pub fn get_server_timezone_from_db(conn: &Connection) -> Tz {
    let configured: Option<String> = conn
        .query_row(
            "SELECT server_timezone FROM system_settings WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();

    resolve_timezone(configured.as_deref().unwrap_or("auto"))
}
