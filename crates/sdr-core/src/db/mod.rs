//! Bundled SQLite connection management, schema initialization, and idempotent migrations.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::Context;
use rusqlite::types::Type;
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::config::AppConfig;
use crate::models::{
    ActiveChannelSlot, Modulation, PresetChannel, RadioConfig, SubChannelConfig, SystemSettings,
};

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT UNIQUE NOT NULL,
    password_hash TEXT NOT NULL,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS radio_config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    frequency_hz INTEGER NOT NULL DEFAULT 118200000,
    modulation TEXT NOT NULL DEFAULT 'AM',
    squelch_threshold REAL NOT NULL DEFAULT -42.0,
    rf_gain REAL NOT NULL DEFAULT 38.6,
    gain_mode TEXT NOT NULL DEFAULT 'manual',
    ppm_offset INTEGER NOT NULL DEFAULT 0,
    bias_tee INTEGER NOT NULL DEFAULT 0,
    direct_sampling INTEGER NOT NULL DEFAULT 0,
    device_index INTEGER NOT NULL DEFAULT 0,
    sample_rate INTEGER NOT NULL DEFAULT 2048000,
    pre_roll_ms INTEGER NOT NULL DEFAULT 500,
    hang_time_ms INTEGER NOT NULL DEFAULT 800,
    updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS presets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    frequency_hz INTEGER NOT NULL,
    modulation TEXT NOT NULL,
    squelch_threshold REAL,
    category TEXT DEFAULT 'General',
    frequencies_json TEXT,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS transmissions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    start_time TIMESTAMP NOT NULL,
    end_time TIMESTAMP NOT NULL,
    duration_sec REAL NOT NULL,
    frequency_hz INTEGER NOT NULL,
    modulation TEXT NOT NULL,
    peak_rssi_dbfs REAL NOT NULL,
    file_path TEXT NOT NULL,
    file_size_bytes INTEGER NOT NULL,
    notes TEXT,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS idx_transmissions_start ON transmissions(start_time);
CREATE INDEX IF NOT EXISTS idx_transmissions_freq ON transmissions(frequency_hz);

CREATE TABLE IF NOT EXISTS system_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    retention_days INTEGER NOT NULL DEFAULT 14,
    max_disk_usage_percent INTEGER NOT NULL DEFAULT 90,
    audio_format TEXT NOT NULL DEFAULT 'opus',
    min_speech_duration_ms INTEGER NOT NULL DEFAULT 300,
    pre_roll_ms INTEGER NOT NULL DEFAULT 500,
    hang_time_ms INTEGER NOT NULL DEFAULT 1000,
    max_transmission_sec INTEGER NOT NULL DEFAULT 300,
    enable_squelch_tail_suppression INTEGER NOT NULL DEFAULT 1,
    server_timezone TEXT NOT NULL DEFAULT 'auto',
    waterfall_fft_size INTEGER NOT NULL DEFAULT 16384,
    waterfall_size INTEGER NOT NULL DEFAULT 1024,
    waterfall_compression TEXT NOT NULL DEFAULT 'zstd',
    waterfall_brightness_offset INTEGER NOT NULL DEFAULT 0,
    waterfall_colormap TEXT NOT NULL DEFAULT 'turbo',
    waterfall_min_db REAL NOT NULL DEFAULT -105.0,
    waterfall_max_db REAL NOT NULL DEFAULT -15.0,
    waterfall_auto_range INTEGER NOT NULL DEFAULT 1,
    waterfall_fps INTEGER NOT NULL DEFAULT 20,
    waterfall_dc_spike_removal INTEGER NOT NULL DEFAULT 1,
    waterfall_dc_spike_width_hz INTEGER NOT NULL DEFAULT 4000
);

CREATE TABLE IF NOT EXISTS active_channels (
    slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 0 AND 2),
    preset_id INTEGER,
    name TEXT NOT NULL,
    frequency_hz INTEGER NOT NULL,
    modulation TEXT NOT NULL,
    squelch_threshold REAL NOT NULL,
    is_focused INTEGER NOT NULL DEFAULT 0
);
"#;

const PRESETS_COLUMN_MIGRATIONS: &[(&str, &str)] = &[("frequencies_json", "TEXT")];

const SYSTEM_SETTINGS_COLUMN_MIGRATIONS: &[(&str, &str)] = &[
    ("min_speech_duration_ms", "INTEGER NOT NULL DEFAULT 300"),
    ("pre_roll_ms", "INTEGER NOT NULL DEFAULT 500"),
    ("hang_time_ms", "INTEGER NOT NULL DEFAULT 1000"),
    ("max_transmission_sec", "INTEGER NOT NULL DEFAULT 300"),
    (
        "enable_squelch_tail_suppression",
        "INTEGER NOT NULL DEFAULT 1",
    ),
    ("server_timezone", "TEXT NOT NULL DEFAULT 'auto'"),
    ("waterfall_fft_size", "INTEGER NOT NULL DEFAULT 16384"),
    ("waterfall_size", "INTEGER NOT NULL DEFAULT 1024"),
    ("waterfall_compression", "TEXT NOT NULL DEFAULT 'zstd'"),
    ("waterfall_brightness_offset", "INTEGER NOT NULL DEFAULT 0"),
    ("waterfall_colormap", "TEXT NOT NULL DEFAULT 'turbo'"),
    ("waterfall_min_db", "REAL NOT NULL DEFAULT -105.0"),
    ("waterfall_max_db", "REAL NOT NULL DEFAULT -15.0"),
    ("waterfall_auto_range", "INTEGER NOT NULL DEFAULT 1"),
    ("waterfall_fps", "INTEGER NOT NULL DEFAULT 20"),
    ("waterfall_dc_spike_removal", "INTEGER NOT NULL DEFAULT 1"),
    (
        "waterfall_dc_spike_width_hz",
        "INTEGER NOT NULL DEFAULT 4000",
    ),
];

/// Open a SQLite connection configured with WAL mode, foreign keys, and a busy timeout.
pub fn open_connection(db_path: &Path) -> anyhow::Result<Connection> {
    let conn = Connection::open(db_path)
        .with_context(|| format!("failed to open SQLite database at {}", db_path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))
        .context("failed to set SQLite busy_timeout")?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
        .context("failed to configure SQLite WAL and foreign_keys pragmas")?;
    Ok(conn)
}

/// Initialize the SQLite schema, apply idempotent column migrations, and seed missing defaults.
pub fn init_db(db_path: &Path, cfg: &AppConfig) -> anyhow::Result<()> {
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create database directory {}", parent.display())
            })?;
        }
    }

    let mut conn = open_connection(db_path)?;
    conn.execute_batch(SCHEMA_SQL)
        .context("failed to apply base SQLite schema")?;

    ensure_columns(&conn, "presets", PRESETS_COLUMN_MIGRATIONS)?;
    ensure_columns(&conn, "system_settings", SYSTEM_SETTINGS_COLUMN_MIGRATIONS)?;
    drop_legacy_starred_column(&conn)?;

    let tx = conn
        .transaction()
        .context("failed to start seed/migration transaction")?;

    seed_default_admin(&tx, cfg)?;
    seed_default_radio_config(&tx, cfg)?;
    seed_default_system_settings(&tx, cfg)?;
    seed_active_channels_from_radio(&tx)?;

    tx.commit()
        .context("failed to commit database initialization transaction")?;
    Ok(())
}

/// Load the singleton `radio_config` row (`id = 1`).
pub fn get_radio_config(conn: &Connection) -> anyhow::Result<RadioConfig> {
    conn.query_row(
        "SELECT id, frequency_hz, modulation, squelch_threshold, rf_gain,
                gain_mode, ppm_offset, bias_tee, direct_sampling,
                device_index, sample_rate, pre_roll_ms, hang_time_ms, updated_at
         FROM radio_config
         WHERE id = 1",
        [],
        |row| {
            Ok(RadioConfig {
                id: row.get(0)?,
                frequency_hz: get_u64(row, 1)?,
                modulation: row.get(2)?,
                squelch_threshold: row.get(3)?,
                rf_gain: row.get(4)?,
                gain_mode: row.get(5)?,
                ppm_offset: row.get(6)?,
                bias_tee: row.get(7)?,
                direct_sampling: row.get(8)?,
                device_index: row.get(9)?,
                sample_rate: row.get(10)?,
                pre_roll_ms: row.get(11)?,
                hang_time_ms: row.get(12)?,
                updated_at: row.get(13)?,
            })
        },
    )
    .context("failed to query radio_config (id = 1)")
}

/// Load the singleton `system_settings` row (`id = 1`).
pub fn get_system_settings(conn: &Connection) -> anyhow::Result<SystemSettings> {
    conn.query_row(
        "SELECT id, retention_days, max_disk_usage_percent, audio_format,
                min_speech_duration_ms, pre_roll_ms, hang_time_ms,
                max_transmission_sec, enable_squelch_tail_suppression, server_timezone,
                waterfall_fft_size, waterfall_size, waterfall_compression,
                waterfall_brightness_offset, waterfall_colormap,
                waterfall_min_db, waterfall_max_db, waterfall_auto_range, waterfall_fps,
                waterfall_dc_spike_removal, waterfall_dc_spike_width_hz
         FROM system_settings
         WHERE id = 1",
        [],
        |row| {
            Ok(SystemSettings {
                id: row.get(0)?,
                retention_days: row.get(1)?,
                max_disk_usage_percent: row.get(2)?,
                audio_format: row.get(3)?,
                min_speech_duration_ms: row.get(4)?,
                pre_roll_ms: row.get(5)?,
                hang_time_ms: row.get(6)?,
                max_transmission_sec: row.get(7)?,
                enable_squelch_tail_suppression: row.get(8)?,
                server_timezone: row.get(9)?,
                waterfall_fft_size: row.get(10)?,
                waterfall_size: row.get(11)?,
                waterfall_compression: row.get(12)?,
                waterfall_brightness_offset: row.get(13)?,
                waterfall_colormap: row.get(14)?,
                waterfall_min_db: row.get(15)?,
                waterfall_max_db: row.get(16)?,
                waterfall_auto_range: row.get(17)?,
                waterfall_fps: row.get(18)?,
                waterfall_dc_spike_removal: row.get(19)?,
                waterfall_dc_spike_width_hz: row.get(20)?,
            })
        },
    )
    .context("failed to query system_settings (id = 1)")
}

/// Load all currently configured active channel slots ordered by `slot`.
pub fn get_active_channels(conn: &Connection) -> anyhow::Result<Vec<ActiveChannelSlot>> {
    let mut stmt = conn
        .prepare(
            "SELECT slot, preset_id, name, frequency_hz, modulation, squelch_threshold, is_focused
             FROM active_channels
             ORDER BY slot ASC",
        )
        .context("failed to prepare active_channels query")?;

    let rows = stmt
        .query_map([], |row| {
            let is_focused_int: i64 = row.get(6)?;
            Ok(ActiveChannelSlot {
                slot: row.get(0)?,
                preset_id: row.get(1)?,
                name: row.get(2)?,
                frequency_hz: get_u64(row, 3)?,
                modulation: row.get(4)?,
                squelch_threshold: row.get(5)?,
                is_focused: is_focused_int != 0,
            })
        })
        .context("failed to query active_channels")?;

    rows.collect::<Result<Vec<_>, _>>()
        .context("failed to decode active_channels rows")
}

/// List all saved presets, resolving `frequencies_json` or falling back to v1 single-frequency columns.
pub fn list_presets(conn: &Connection) -> anyhow::Result<Vec<PresetChannel>> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, frequency_hz, modulation, squelch_threshold,
                    COALESCE(category, 'General'), frequencies_json, created_at
             FROM presets
             ORDER BY category ASC, name ASC, id ASC",
        )
        .context("failed to prepare presets query")?;

    let mut presets = Vec::new();
    let mut rows = stmt.query([]).context("failed to query presets")?;
    while let Some(row) = rows.next().context("failed to advance presets cursor")? {
        let id: i64 = row.get(0)?;
        let name: String = row.get(1)?;
        let frequency_hz = get_u64(row, 2)?;
        let modulation: Modulation = row.get(3)?;
        let squelch_threshold: Option<f64> = row.get(4)?;
        let category: String = row.get(5)?;
        let frequencies_json: Option<String> = row.get(6)?;
        let created_at: Option<String> = row.get(7)?;

        let frequencies = resolve_preset_frequencies(
            &name,
            frequency_hz,
            modulation,
            squelch_threshold,
            frequencies_json.as_deref(),
        )
        .with_context(|| format!("invalid frequencies_json on preset id={id}"))?;

        presets.push(PresetChannel {
            id,
            name,
            frequency_hz,
            modulation,
            squelch_threshold,
            category,
            frequencies,
            created_at,
        });
    }
    Ok(presets)
}

fn ensure_columns(
    conn: &Connection,
    table: &str,
    migrations: &[(&str, &str)],
) -> anyhow::Result<()> {
    let pragma_sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn
        .prepare(&pragma_sql)
        .with_context(|| format!("failed to inspect schema for table {table}"))?;
    let existing: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .with_context(|| format!("failed to query columns for table {table}"))?
        .collect::<Result<HashSet<_>, _>>()
        .with_context(|| format!("failed to read column metadata for table {table}"))?;

    for &(col_name, col_def) in migrations {
        if !existing.contains(col_name) {
            let alter_sql = format!("ALTER TABLE {table} ADD COLUMN {col_name} {col_def}");
            conn.execute(&alter_sql, [])
                .with_context(|| format!("failed to add column {col_name} to table {table}"))?;
        }
    }
    Ok(())
}

/// Drop the legacy `is_starred` column and its index from upgraded databases.
fn drop_legacy_starred_column(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch("DROP INDEX IF EXISTS idx_transmissions_starred;")
        .context("failed to drop legacy starred index")?;

    let existing: HashSet<String> = {
        let mut stmt = conn
            .prepare("PRAGMA table_info(transmissions)")
            .context("failed to inspect transmissions schema")?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .context("failed to query transmissions columns")?
            .collect::<Result<HashSet<_>, _>>()
            .context("failed to read transmissions column metadata")?;
        columns
    };

    if existing.contains("is_starred") {
        conn.execute("ALTER TABLE transmissions DROP COLUMN is_starred", [])
            .context("failed to drop legacy is_starred column")?;
    }
    Ok(())
}

fn seed_default_admin(conn: &Connection, cfg: &AppConfig) -> anyhow::Result<()> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT id FROM users WHERE username = ?1",
            params![&cfg.default_admin_username],
            |row| row.get(0),
        )
        .optional()
        .context("failed to check default admin user")?;

    if exists.is_none() {
        let hash = bcrypt::hash(&cfg.default_admin_password, bcrypt::DEFAULT_COST)
            .context("failed to hash default admin password")?;
        conn.execute(
            "INSERT INTO users (username, password_hash) VALUES (?1, ?2)",
            params![&cfg.default_admin_username, hash],
        )
        .context("failed to seed default admin user")?;
    }
    Ok(())
}

fn seed_default_radio_config(conn: &Connection, cfg: &AppConfig) -> anyhow::Result<()> {
    let exists: Option<i64> = conn
        .query_row("SELECT id FROM radio_config WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()
        .context("failed to check radio_config singleton")?;

    if exists.is_none() {
        let freq_i64 = i64::try_from(cfg.default_frequency_hz)
            .context("default_frequency_hz exceeds SQLite INTEGER range")?;
        conn.execute(
            "INSERT INTO radio_config (
                id, frequency_hz, modulation, squelch_threshold, rf_gain,
                gain_mode, ppm_offset, bias_tee, direct_sampling,
                device_index, sample_rate, pre_roll_ms, hang_time_ms
            ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                freq_i64,
                cfg.default_modulation,
                cfg.default_squelch_threshold,
                cfg.default_rf_gain,
                &cfg.default_gain_mode,
                cfg.default_ppm_offset,
                cfg.default_bias_tee,
                cfg.default_direct_sampling,
                cfg.default_device_index,
                cfg.default_sample_rate,
                cfg.default_pre_roll_ms,
                cfg.default_hang_time_ms,
            ],
        )
        .context("failed to seed default radio_config")?;
    }
    Ok(())
}

fn seed_default_system_settings(conn: &Connection, cfg: &AppConfig) -> anyhow::Result<()> {
    let exists: Option<i64> = conn
        .query_row("SELECT id FROM system_settings WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()
        .context("failed to check system_settings singleton")?;

    if exists.is_none() {
        let defaults = SystemSettings::default();
        conn.execute(
            "INSERT INTO system_settings (
                id, retention_days, max_disk_usage_percent, audio_format,
                min_speech_duration_ms, pre_roll_ms, hang_time_ms,
                max_transmission_sec, enable_squelch_tail_suppression, server_timezone,
                waterfall_fft_size, waterfall_size, waterfall_compression,
                waterfall_brightness_offset, waterfall_colormap,
                waterfall_min_db, waterfall_max_db, waterfall_auto_range, waterfall_fps,
                waterfall_dc_spike_removal, waterfall_dc_spike_width_hz
            ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params![
                cfg.default_retention_days,
                cfg.default_max_disk_usage_percent,
                &cfg.default_audio_format,
                defaults.min_speech_duration_ms,
                defaults.pre_roll_ms,
                defaults.hang_time_ms,
                defaults.max_transmission_sec,
                defaults.enable_squelch_tail_suppression,
                &defaults.server_timezone,
                defaults.waterfall_fft_size,
                defaults.waterfall_size,
                &defaults.waterfall_compression,
                defaults.waterfall_brightness_offset,
                &defaults.waterfall_colormap,
                defaults.waterfall_min_db,
                defaults.waterfall_max_db,
                defaults.waterfall_auto_range,
                defaults.waterfall_fps,
                defaults.waterfall_dc_spike_removal,
                defaults.waterfall_dc_spike_width_hz,
            ],
        )
        .context("failed to seed default system_settings")?;
    }
    Ok(())
}

fn seed_active_channels_from_radio(conn: &Connection) -> anyhow::Result<()> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM active_channels", [], |row| row.get(0))
        .context("failed to count active_channels")?;

    if count == 0 {
        let (frequency_hz, modulation, squelch_threshold): (u64, Modulation, f64) = conn
            .query_row(
                "SELECT frequency_hz, modulation, squelch_threshold FROM radio_config WHERE id = 1",
                [],
                |row| Ok((get_u64(row, 0)?, row.get(1)?, row.get(2)?)),
            )
            .context("failed to read radio_config for active_channels seed")?;

        let channel_name = format!("{:.3} {}", frequency_hz as f64 / 1_000_000.0, modulation);
        let freq_i64 = i64::try_from(frequency_hz)
            .context("radio_config.frequency_hz exceeds SQLite INTEGER range")?;

        conn.execute(
            "INSERT INTO active_channels (
                slot, preset_id, name, frequency_hz, modulation, squelch_threshold, is_focused
            ) VALUES (0, NULL, ?1, ?2, ?3, ?4, 1)",
            params![channel_name, freq_i64, modulation, squelch_threshold],
        )
        .context("failed to seed active_channels slot 0 from radio_config")?;
    }
    Ok(())
}

fn resolve_preset_frequencies(
    name: &str,
    frequency_hz: u64,
    modulation: Modulation,
    squelch_threshold: Option<f64>,
    frequencies_json: Option<&str>,
) -> anyhow::Result<Vec<SubChannelConfig>> {
    if let Some(raw) = frequencies_json {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let parsed: Vec<SubChannelConfig> =
                serde_json::from_str(trimmed).context("failed to parse frequencies_json")?;
            if !parsed.is_empty() {
                return Ok(parsed);
            }
        }
    }

    Ok(vec![SubChannelConfig {
        name: Some(name.to_string()),
        frequency_hz,
        modulation,
        squelch_threshold,
    }])
}

fn get_u64(row: &Row<'_>, idx: usize) -> rusqlite::Result<u64> {
    let raw: i64 = row.get(idx)?;
    u64::try_from(raw)
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(idx, Type::Integer, Box::new(err)))
}
