use std::collections::HashSet;

use rusqlite::Connection;
use sdr_core::config::AppConfig;
use sdr_core::db::{
    get_active_channels, get_radio_config, get_system_settings, init_db, list_presets,
    open_connection,
};
use sdr_core::models::Modulation;
use tempfile::TempDir;

#[test]
fn test_fresh_init_seeds_admin_12345_and_defaults() {
    let tmp_dir = TempDir::new().expect("create temp dir");
    let db_path = tmp_dir.path().join("sdr_recorder.db");

    let mut cfg = AppConfig::from_env();
    cfg.storage_dir = tmp_dir.path().to_path_buf();
    cfg.recordings_dir = tmp_dir.path().join("recordings");
    cfg.db_path = db_path.clone();

    init_db(&db_path, &cfg).expect("init_db on fresh database");

    let conn = open_connection(&db_path).expect("open_connection");

    // Verify WAL mode and foreign_keys
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .expect("query journal_mode");
    assert_eq!(journal_mode.to_lowercase(), "wal");

    let fk_enabled: i64 = conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .expect("query foreign_keys");
    assert_eq!(fk_enabled, 1);

    // Verify seeded admin user with bcrypt hash of "12345"
    let (username, password_hash): (String, String) = conn
        .query_row(
            "SELECT username, password_hash FROM users WHERE username = 'admin'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("admin user must exist");
    assert_eq!(username, "admin");
    assert!(
        bcrypt::verify("12345", &password_hash).expect("bcrypt verify"),
        "admin password hash must verify '12345'"
    );

    // Verify radio_config (id=1) defaults
    let radio = get_radio_config(&conn).expect("get_radio_config");
    assert_eq!(radio.id, 1);
    assert_eq!(radio.frequency_hz, 118_200_000);
    assert_eq!(radio.modulation, Modulation::Am);
    assert!((radio.squelch_threshold - (-42.0)).abs() < 1e-6);
    assert!((radio.rf_gain - 38.6).abs() < 1e-6);
    assert_eq!(radio.gain_mode, "manual");
    assert_eq!(radio.ppm_offset, 0);
    assert_eq!(radio.bias_tee, 0);
    assert_eq!(radio.direct_sampling, 0);
    assert_eq!(radio.device_index, 0);
    assert_eq!(radio.sample_rate, 2_048_000);
    assert_eq!(radio.pre_roll_ms, 500);
    assert_eq!(radio.hang_time_ms, 800);

    // Verify system_settings (id=1) defaults including waterfall_*
    let sys = get_system_settings(&conn).expect("get_system_settings");
    assert_eq!(sys.id, 1);
    assert_eq!(sys.retention_days, 14);
    assert_eq!(sys.max_disk_usage_percent, 90);
    assert_eq!(sys.audio_format, "opus");
    assert_eq!(sys.min_speech_duration_ms, 300);
    assert_eq!(sys.pre_roll_ms, 500);
    assert_eq!(sys.hang_time_ms, 1000);
    assert_eq!(sys.max_transmission_sec, 300);
    assert_eq!(sys.enable_squelch_tail_suppression, 1);
    assert_eq!(sys.server_timezone, "auto");
    assert_eq!(sys.waterfall_fft_size, 16384);
    assert_eq!(sys.waterfall_size, 1024);
    assert_eq!(sys.waterfall_compression, "zstd");
    assert_eq!(sys.waterfall_brightness_offset, 0);
    assert_eq!(sys.waterfall_colormap, "turbo");
    assert!((sys.waterfall_min_db - (-105.0)).abs() < 1e-6);
    assert!((sys.waterfall_max_db - (-15.0)).abs() < 1e-6);
    assert_eq!(sys.waterfall_auto_range, 1);
    assert_eq!(sys.waterfall_fps, 20);
    assert_eq!(sys.waterfall_dc_spike_removal, 1);
    assert_eq!(sys.waterfall_dc_spike_width_hz, 4000);

    // Verify active_channels has slot 0 seeded from radio_config
    let active = get_active_channels(&conn).expect("get_active_channels");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].slot, 0);
    assert_eq!(active[0].preset_id, None);
    assert_eq!(active[0].frequency_hz, 118_200_000);
    assert_eq!(active[0].modulation, Modulation::Am);
    assert!((active[0].squelch_threshold - (-42.0)).abs() < 1e-6);
    assert!(active[0].is_focused);

    // Verify init_db is idempotent
    init_db(&db_path, &cfg).expect("second init_db must succeed");
    let user_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .expect("user count");
    assert_eq!(user_count, 1);
    let active_after = get_active_channels(&conn).expect("get_active_channels after re-init");
    assert_eq!(active_after.len(), 1);
}

#[test]
fn test_upgrade_v1_database_preserves_data_and_bcrypt() {
    let tmp_dir = TempDir::new().expect("create temp dir");
    let db_path = tmp_dir.path().join("v1_sdr_recorder.db");

    let v1_hash = bcrypt::hash("v1-custom-secret", 12).expect("generate $2b$12$ bcrypt hash");
    assert!(
        v1_hash.starts_with("$2b$12$"),
        "expected $2b$12$ bcrypt prefix, got: {v1_hash}"
    );

    // Build an authentic v1 database without presets.frequencies_json,
    // without system_settings.waterfall_*, and without active_channels.
    {
        let raw = Connection::open(&db_path).expect("open raw v1 db");
        raw.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;

            CREATE TABLE users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username TEXT UNIQUE NOT NULL,
                password_hash TEXT NOT NULL,
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE radio_config (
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

            CREATE TABLE presets (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                frequency_hz INTEGER NOT NULL,
                modulation TEXT NOT NULL,
                squelch_threshold REAL,
                category TEXT DEFAULT 'General',
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE transmissions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                start_time TIMESTAMP NOT NULL,
                end_time TIMESTAMP NOT NULL,
                duration_sec REAL NOT NULL,
                frequency_hz INTEGER NOT NULL,
                modulation TEXT NOT NULL,
                peak_rssi_dbfs REAL NOT NULL,
                file_path TEXT NOT NULL,
                file_size_bytes INTEGER NOT NULL,
                is_starred INTEGER DEFAULT 0,
                notes TEXT,
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE system_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                retention_days INTEGER NOT NULL DEFAULT 14,
                max_disk_usage_percent INTEGER NOT NULL DEFAULT 90,
                audio_format TEXT NOT NULL DEFAULT 'opus',
                min_speech_duration_ms INTEGER NOT NULL DEFAULT 300,
                pre_roll_ms INTEGER NOT NULL DEFAULT 500,
                hang_time_ms INTEGER NOT NULL DEFAULT 1000,
                max_transmission_sec INTEGER NOT NULL DEFAULT 300,
                enable_squelch_tail_suppression INTEGER NOT NULL DEFAULT 1,
                server_timezone TEXT NOT NULL DEFAULT 'auto'
            );
            "#,
        )
        .expect("create v1 schema");

        raw.execute(
            "INSERT INTO users (username, password_hash) VALUES ('admin', ?1)",
            [&v1_hash],
        )
        .expect("insert v1 admin");

        raw.execute(
            "INSERT INTO radio_config (
                id, frequency_hz, modulation, squelch_threshold, rf_gain,
                gain_mode, ppm_offset, bias_tee, direct_sampling,
                device_index, sample_rate, pre_roll_ms, hang_time_ms
            ) VALUES (1, 434750000, 'NFM', -48.0, 40.2, 'manual', 2, 1, 0, 0, 2048000, 500, 800)",
            [],
        )
        .expect("insert v1 radio_config");

        raw.execute(
            "INSERT INTO presets (name, frequency_hz, modulation, squelch_threshold, category)
             VALUES ('UHF Simplex', 434750000, 'NFM', -48.0, 'Ham')",
            [],
        )
        .expect("insert v1 preset");

        raw.execute(
            "INSERT INTO system_settings (
                id, retention_days, max_disk_usage_percent, audio_format,
                min_speech_duration_ms, pre_roll_ms, hang_time_ms,
                max_transmission_sec, enable_squelch_tail_suppression, server_timezone
            ) VALUES (1, 30, 85, 'wav', 250, 400, 900, 180, 0, 'Asia/Jayapura')",
            [],
        )
        .expect("insert v1 system_settings");

        raw.execute(
            "INSERT INTO transmissions (
                start_time, end_time, duration_sec, frequency_hz, modulation,
                peak_rssi_dbfs, file_path, file_size_bytes, notes
            ) VALUES (
                '2026-10-13T12:00:00+09:00', '2026-10-13T12:00:06+09:00', 6.0,
                434750000, 'NFM', -34.5,
                '2026-10-13/ch_434750000_20261013_120000.opus', 18432,
                'Important call'
            )",
            [],
        )
        .expect("insert important transmission");

        raw.execute(
            "INSERT INTO transmissions (
                start_time, end_time, duration_sec, frequency_hz, modulation,
                peak_rssi_dbfs, file_path, file_size_bytes, notes
            ) VALUES (
                '2026-10-13T12:05:00+09:00', '2026-10-13T12:05:02+09:00', 2.0,
                434750000, 'NFM', -40.0,
                '2026-10-13/ch_434750000_20261013_120500.opus', 6144,
                NULL
            )",
            [],
        )
        .expect("insert routine transmission");
    }

    let mut cfg = AppConfig::from_env();
    cfg.storage_dir = tmp_dir.path().to_path_buf();
    cfg.recordings_dir = tmp_dir.path().join("recordings");
    cfg.db_path = db_path.clone();

    init_db(&db_path, &cfg).expect("run idempotent v1->v2 migration");

    let conn = open_connection(&db_path).expect("open migrated db");

    // 1. Existing admin user & bcrypt hash preserved untouched
    let stored_hash: String = conn
        .query_row(
            "SELECT password_hash FROM users WHERE username = 'admin'",
            [],
            |r| r.get(0),
        )
        .expect("admin user exists");
    assert_eq!(stored_hash, v1_hash);
    assert!(bcrypt::verify("v1-custom-secret", &stored_hash).expect("verify migrated hash"));
    assert!(!bcrypt::verify("12345", &stored_hash).expect("default password must not work"));

    // 2. Existing radio_config preserved
    let radio = get_radio_config(&conn).expect("get_radio_config");
    assert_eq!(radio.frequency_hz, 434_750_000);
    assert_eq!(radio.modulation, Modulation::Nfm);
    assert!((radio.squelch_threshold - (-48.0)).abs() < 1e-6);
    assert!((radio.rf_gain - 40.2).abs() < 1e-6);
    assert_eq!(radio.ppm_offset, 2);
    assert_eq!(radio.bias_tee, 1);

    // 3. presets.frequencies_json column exists and v1 preset row intact with 1-freq fallback
    let preset_cols = table_columns(&conn, "presets");
    assert!(preset_cols.contains("frequencies_json"));

    let presets = list_presets(&conn).expect("list_presets");
    assert_eq!(presets.len(), 1);
    assert_eq!(presets[0].name, "UHF Simplex");
    assert_eq!(presets[0].frequency_hz, 434_750_000);
    assert_eq!(presets[0].modulation, Modulation::Nfm);
    assert_eq!(presets[0].category, "Ham");
    assert_eq!(presets[0].frequencies.len(), 1);
    assert_eq!(presets[0].frequencies[0].frequency_hz, 434_750_000);

    // 4. system_settings waterfall_* columns added with defaults and v1 settings preserved
    let sys_cols = table_columns(&conn, "system_settings");
    for expected_col in [
        "waterfall_fft_size",
        "waterfall_size",
        "waterfall_compression",
        "waterfall_brightness_offset",
        "waterfall_colormap",
        "waterfall_min_db",
        "waterfall_max_db",
        "waterfall_auto_range",
        "waterfall_fps",
        "waterfall_dc_spike_removal",
        "waterfall_dc_spike_width_hz",
    ] {
        assert!(
            sys_cols.contains(expected_col),
            "missing migrated column: {expected_col}"
        );
    }

    let sys = get_system_settings(&conn).expect("get_system_settings");
    assert_eq!(sys.retention_days, 30);
    assert_eq!(sys.max_disk_usage_percent, 85);
    assert_eq!(sys.audio_format, "wav");
    assert_eq!(sys.min_speech_duration_ms, 250);
    assert_eq!(sys.pre_roll_ms, 400);
    assert_eq!(sys.hang_time_ms, 900);
    assert_eq!(sys.max_transmission_sec, 180);
    assert_eq!(sys.enable_squelch_tail_suppression, 0);
    assert_eq!(sys.server_timezone, "Asia/Jayapura");
    assert_eq!(sys.waterfall_fft_size, 16384);
    assert_eq!(sys.waterfall_size, 1024);
    assert_eq!(sys.waterfall_compression, "zstd");
    assert_eq!(sys.waterfall_brightness_offset, 0);
    assert_eq!(sys.waterfall_colormap, "turbo");
    assert!((sys.waterfall_min_db - (-105.0)).abs() < 1e-6);
    assert!((sys.waterfall_max_db - (-15.0)).abs() < 1e-6);
    assert_eq!(sys.waterfall_auto_range, 1);
    assert_eq!(sys.waterfall_fps, 20);
    assert_eq!(sys.waterfall_dc_spike_removal, 1);
    assert_eq!(sys.waterfall_dc_spike_width_hz, 4000);

    // 5. active_channels slot 0 seeded from radio_config
    let active = get_active_channels(&conn).expect("get_active_channels");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].slot, 0);
    assert_eq!(active[0].frequency_hz, 434_750_000);
    assert_eq!(active[0].modulation, Modulation::Nfm);
    assert!((active[0].squelch_threshold - (-48.0)).abs() < 1e-6);
    assert!(active[0].is_focused);

    // 6. transmission rows remain untouched and the legacy is_starred column is dropped
    let transmission_cols = table_columns(&conn, "transmissions");
    assert!(
        !transmission_cols.contains("is_starred"),
        "legacy is_starred column must be dropped during migration"
    );

    let total_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transmissions", [], |r| r.get(0))
        .expect("query transmissions count");
    assert_eq!(total_count, 2);

    let (important_path, important_notes): (String, Option<String>) = conn
        .query_row(
            "SELECT file_path, notes FROM transmissions WHERE notes IS NOT NULL",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("query important transmission");
    assert_eq!(
        important_path,
        "2026-10-13/ch_434750000_20261013_120000.opus"
    );
    assert_eq!(important_notes.as_deref(), Some("Important call"));

    // 7. Running init_db again remains idempotent
    init_db(&db_path, &cfg).expect("re-running init_db after upgrade must succeed");
    let active_again = get_active_channels(&conn).expect("get_active_channels after re-init");
    assert_eq!(active_again.len(), 1);
}

#[test]
fn test_upgrade_minimal_v1_and_preserve_multi_freq_presets_and_active_slots() {
    let tmp_dir = TempDir::new().expect("create temp dir");
    let db_path = tmp_dir.path().join("minimal_v1.db");

    // Minimal early v1 system_settings (4 columns only) + null category preset
    {
        let raw = Connection::open(&db_path).expect("open raw minimal v1 db");
        raw.execute_batch(
            r#"
            CREATE TABLE users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username TEXT UNIQUE NOT NULL,
                password_hash TEXT NOT NULL,
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE radio_config (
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
            CREATE TABLE presets (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                frequency_hz INTEGER NOT NULL,
                modulation TEXT NOT NULL,
                squelch_threshold REAL,
                category TEXT DEFAULT 'General',
                created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE system_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                retention_days INTEGER NOT NULL DEFAULT 14,
                max_disk_usage_percent INTEGER NOT NULL DEFAULT 90,
                audio_format TEXT NOT NULL DEFAULT 'opus'
            );
            INSERT INTO radio_config (id) VALUES (1);
            INSERT INTO system_settings (id, retention_days, max_disk_usage_percent, audio_format)
                VALUES (1, 7, 80, 'flac');
            INSERT INTO presets (name, frequency_hz, modulation, squelch_threshold, category)
                VALUES ('Legacy Tower', 118200000, 'AM', NULL, NULL);
            "#,
        )
        .expect("create minimal v1 schema");
    }

    let mut cfg = AppConfig::from_env();
    cfg.storage_dir = tmp_dir.path().to_path_buf();
    cfg.recordings_dir = tmp_dir.path().join("recordings");
    cfg.db_path = db_path.clone();

    init_db(&db_path, &cfg).expect("migrate minimal v1 schema");

    let conn = open_connection(&db_path).expect("open upgraded db");
    let sys = get_system_settings(&conn).expect("get_system_settings");
    assert_eq!(sys.retention_days, 7);
    assert_eq!(sys.max_disk_usage_percent, 80);
    assert_eq!(sys.audio_format, "flac");
    assert_eq!(sys.min_speech_duration_ms, 300);
    assert_eq!(sys.server_timezone, "auto");
    assert_eq!(sys.waterfall_fft_size, 16384);

    // Insert a 3-frequency preset and 3 active slots, then ensure re-running init_db preserves them
    conn.execute(
        "INSERT INTO presets (name, frequency_hz, modulation, squelch_threshold, category, frequencies_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            "UHF Ops",
            434_650_000_i64,
            "NFM",
            -48.0,
            "Ham",
            r#"[{"name":"CH1","frequency_hz":434650000,"modulation":"NFM","squelch_threshold":-48.0},{"name":"CH2","frequency_hz":434750000,"modulation":"NFM","squelch_threshold":-48.0},{"name":"CH3","frequency_hz":434850000,"modulation":"NFM","squelch_threshold":-48.0}]"#,
        ],
    )
    .expect("insert 3-freq preset");

    conn.execute_batch(
        "DELETE FROM active_channels;
         INSERT INTO active_channels (slot, preset_id, name, frequency_hz, modulation, squelch_threshold, is_focused) VALUES
            (0, 2, 'CH1', 434650000, 'NFM', -48.0, 0),
            (1, 2, 'CH2', 434750000, 'NFM', -48.0, 1),
            (2, 2, 'CH3', 434850000, 'NFM', -48.0, 0);",
    )
    .expect("seed 3 active channels");

    init_db(&db_path, &cfg).expect("re-run init_db with 3 active slots");

    let presets = list_presets(&conn).expect("list_presets");
    assert_eq!(presets.len(), 2);
    let legacy = presets.iter().find(|p| p.name == "Legacy Tower").unwrap();
    assert_eq!(legacy.category, "General");
    assert_eq!(legacy.frequencies.len(), 1);
    let uhf = presets.iter().find(|p| p.name == "UHF Ops").unwrap();
    assert_eq!(uhf.frequencies.len(), 3);
    assert_eq!(uhf.frequencies[1].frequency_hz, 434_750_000);

    let active = get_active_channels(&conn).expect("get_active_channels");
    assert_eq!(active.len(), 3);
    assert!(!active[0].is_focused);
    assert!(active[1].is_focused);
    assert_eq!(active[2].frequency_hz, 434_850_000);
}

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&sql).expect("prepare PRAGMA table_info");
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .expect("query PRAGMA table_info");
    rows.map(|r| r.expect("column name")).collect()
}
