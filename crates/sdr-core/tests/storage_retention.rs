use std::fs;
use std::path::Path;

use chrono::{Duration, TimeZone, Utc};
use rusqlite::params;
use sdr_core::config::AppConfig;
use sdr_core::db::{init_db, open_connection};
use sdr_core::dsp::pipeline::CompletedTransmission;
use sdr_core::models::Modulation;
use sdr_core::storage::audio_writer::save_transmission;
use sdr_core::storage::retention::{
    run_retention_purge, run_retention_purge_with_usage, DiskUsage,
};
use sdr_core::utils::timezone::resolve_timezone;
use tempfile::TempDir;

fn setup_test_db(tmp: &TempDir, tz: &str) -> rusqlite::Connection {
    let db_path = tmp.path().join("sdr_recorder.db");
    let cfg = AppConfig {
        storage_dir: tmp.path().to_path_buf(),
        recordings_dir: tmp.path().join("recordings"),
        db_path: db_path.clone(),
        ..Default::default()
    };

    init_db(&db_path, &cfg).expect("init_db");
    let conn = open_connection(&db_path).expect("open_connection");
    conn.execute(
        "UPDATE system_settings SET server_timezone = ?1 WHERE id = 1",
        params![tz],
    )
    .expect("set server_timezone");
    conn
}

fn make_sine_samples(sample_rate: u32, duration_ms: u32, peak: i16) -> Vec<i16> {
    let count = (sample_rate as usize * duration_ms as usize) / 1000;
    (0..count)
        .map(|i| {
            let phase = 2.0 * std::f64::consts::PI * 1000.0 * (i as f64 / sample_rate as f64);
            (phase.sin() * f64::from(peak)).round() as i16
        })
        .collect()
}

fn make_transmission(
    frequency_hz: u64,
    start_time: chrono::DateTime<Utc>,
    samples: Vec<i16>,
) -> CompletedTransmission {
    let duration_sec = samples.len() as f64 / 24_000.0;
    CompletedTransmission {
        slot: 0,
        name: "Tower".to_string(),
        frequency_hz,
        modulation: Modulation::Am,
        start_time,
        end_time: start_time + Duration::milliseconds((duration_sec * 1000.0).round() as i64),
        duration_sec,
        peak_rssi_dbfs: -24.5,
        sample_rate: 24_000,
        samples,
    }
}

#[test]
fn test_save_wav_and_flac_pure_rust_with_peak_normalization() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");

    let start = Utc.with_ymd_and_hms(2026, 12, 2, 14, 5, 9).unwrap();
    // Peak 10_000 >= 500 -> gain = min(6.0, 28000 / 10000) = 2.8 -> peak becomes 28_000.
    let samples = make_sine_samples(24_000, 250, 10_000);
    let tx_wav = make_transmission(118_200_000, start, samples.clone());

    let wav_rec =
        save_transmission(&conn, tmp.path(), &tx_wav, "wav", None).expect("save wav transmission");

    let expected_wav_path = tmp
        .path()
        .join("recordings")
        .join("2026-12-02")
        .join("ch_118200000_20261202_140509.wav");
    assert_eq!(Path::new(&wav_rec.file_path), expected_wav_path);
    assert!(expected_wav_path.exists(), "WAV file must exist on disk");

    let wav_meta = fs::metadata(&expected_wav_path).expect("wav metadata");
    assert_eq!(wav_rec.file_size_bytes, wav_meta.len());
    assert_eq!(wav_rec.is_starred, 0);

    let mut reader = hound::WavReader::open(&expected_wav_path).expect("open saved WAV");
    assert_eq!(reader.spec().channels, 1);
    assert_eq!(reader.spec().sample_rate, 24_000);
    assert_eq!(reader.spec().bits_per_sample, 16);
    let read_samples: Vec<i16> = reader
        .samples::<i16>()
        .map(|s| s.expect("valid sample"))
        .collect();
    let max_abs = read_samples
        .iter()
        .map(|&s| (s as i32).abs())
        .max()
        .unwrap_or(0);
    assert!(
        (27_900..=28_010).contains(&max_abs),
        "expected normalized peak near 28000, got {max_abs}"
    );

    // Save a second transmission 1 second later as pure-Rust FLAC
    let start_flac = Utc.with_ymd_and_hms(2026, 12, 2, 14, 5, 10).unwrap();
    let tx_flac = make_transmission(118_200_000, start_flac, samples);
    let flac_rec = save_transmission(&conn, tmp.path(), &tx_flac, "flac", None)
        .expect("save flac transmission");

    let expected_flac_path = tmp
        .path()
        .join("recordings")
        .join("2026-12-02")
        .join("ch_118200000_20261202_140510.flac");
    assert_eq!(Path::new(&flac_rec.file_path), expected_flac_path);
    assert!(expected_flac_path.exists(), "FLAC file must exist on disk");

    let flac_bytes = fs::read(&expected_flac_path).expect("read flac bytes");
    assert!(
        flac_bytes.starts_with(b"fLaC"),
        "FLAC file must begin with fLaC magic bytes"
    );
    assert_eq!(flac_rec.file_size_bytes, flac_bytes.len() as u64);

    let db_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transmissions", [], |r| r.get(0))
        .expect("count transmissions");
    assert_eq!(db_count, 2);
}

#[test]
fn test_missing_ffmpeg_falls_back_to_wav() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");

    let start = Utc.with_ymd_and_hms(2026, 12, 2, 15, 0, 0).unwrap();
    let samples = make_sine_samples(24_000, 200, 4_000);
    let tx = make_transmission(121_500_000, start, samples);

    let rec = save_transmission(&conn, tmp.path(), &tx, "opus", None)
        .expect("opus without ffmpeg must fall back to wav");

    assert!(
        rec.file_path.ends_with(".wav"),
        "fallback path should end with .wav, got {}",
        rec.file_path
    );
    assert!(Path::new(&rec.file_path).exists());

    let db_path: String = conn
        .query_row(
            "SELECT file_path FROM transmissions WHERE id = ?1",
            params![rec.id],
            |r| r.get(0),
        )
        .expect("query inserted transmission");
    assert_eq!(db_path, rec.file_path);

    // Also test a failing/nonexistent ffmpeg path falls back cleanly to .wav
    let tx2 = make_transmission(
        121_500_000,
        start + Duration::seconds(5),
        make_sine_samples(24_000, 200, 4_000),
    );
    let rec2 = save_transmission(
        &conn,
        tmp.path(),
        &tx2,
        "mp3",
        Some(Path::new("/nonexistent/ffmpeg-binary")),
    )
    .expect("failing ffmpeg must fall back to wav");
    assert!(rec2.file_path.ends_with(".wav"));
    assert!(Path::new(&rec2.file_path).exists());
}

#[test]
fn test_retention_never_deletes_starred_recordings() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");

    let old_day_dir = tmp.path().join("recordings").join("2026-11-01");
    fs::create_dir_all(&old_day_dir).expect("create old day dir");

    let unstarred_old_file = old_day_dir.join("ch_118200000_old_unstarred.wav");
    let starred_old_file = old_day_dir.join("ch_118200000_old_starred.wav");
    let recent_unstarred_file = tmp
        .path()
        .join("recordings")
        .join("2026-12-02")
        .join("ch_118200000_recent.wav");
    fs::create_dir_all(recent_unstarred_file.parent().unwrap()).expect("create recent dir");

    fs::write(&unstarred_old_file, vec![1u8; 512]).expect("write unstarred old");
    fs::write(&starred_old_file, vec![2u8; 512]).expect("write starred old");
    fs::write(&recent_unstarred_file, vec![3u8; 512]).expect("write recent");

    let old_start = (Utc::now() - Duration::days(30)).to_rfc3339();
    let old_end = (Utc::now() - Duration::days(30) + Duration::seconds(2)).to_rfc3339();
    let recent_start = (Utc::now() - Duration::days(1)).to_rfc3339();
    let recent_end = (Utc::now() - Duration::days(1) + Duration::seconds(2)).to_rfc3339();

    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (?1, ?2, 2.0, 118200000, 'AM', -30.0, ?3, 512, 0, NULL)",
        params![old_start, old_end, unstarred_old_file.to_string_lossy()],
    )
    .expect("insert expired unstarred");

    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (?1, ?2, 2.0, 118200000, 'AM', -30.0, ?3, 512, 1, 'keep forever')",
        params![old_start, old_end, starred_old_file.to_string_lossy()],
    )
    .expect("insert expired starred");

    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (?1, ?2, 2.0, 118200000, 'AM', -30.0, ?3, 512, 0, NULL)",
        params![
            recent_start,
            recent_end,
            recent_unstarred_file.to_string_lossy()
        ],
    )
    .expect("insert recent unstarred");

    let summary = run_retention_purge(&conn, tmp.path(), 14, 90).expect("run retention purge");
    assert_eq!(summary.deleted_by_age, 1);
    assert_eq!(summary.total_deleted, 1);

    assert!(
        !unstarred_old_file.exists(),
        "expired unstarred file must be deleted"
    );
    assert!(
        starred_old_file.exists(),
        "expired starred file MUST remain intact"
    );
    assert!(
        recent_unstarred_file.exists(),
        "recent unstarred file must remain intact"
    );

    let remaining: Vec<(i32, String)> = {
        let mut stmt = conn
            .prepare("SELECT is_starred, file_path FROM transmissions ORDER BY id ASC")
            .expect("prepare");
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("query")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect")
    };
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].0, 1);
    assert_eq!(remaining[1].0, 0);
}

#[test]
fn test_timezone_resolution_and_local_date_paths() {
    assert_eq!(resolve_timezone("UTC"), chrono_tz::UTC);
    assert_eq!(resolve_timezone("Asia/Tokyo"), chrono_tz::Asia::Tokyo);
    let _auto_tz = resolve_timezone("auto");

    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "Asia/Tokyo");

    // 2026-12-02 20:15:30 UTC == 2026-12-03 05:15:30 +09:00 in Asia/Tokyo
    let utc_time = Utc.with_ymd_and_hms(2026, 12, 2, 20, 15, 30).unwrap();
    let tx = make_transmission(145_000_000, utc_time, make_sine_samples(24_000, 100, 3_000));
    let rec = save_transmission(&conn, tmp.path(), &tx, "wav", None).expect("save with Tokyo tz");

    let expected_path = tmp
        .path()
        .join("recordings")
        .join("2026-12-03")
        .join("ch_145000000_20261203_051530.wav");
    assert_eq!(Path::new(&rec.file_path), expected_path);
    assert!(rec.start_time.ends_with("+09:00"));
}

#[test]
fn test_retention_fifo_disk_quota_eviction_preserves_starred() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");
    let rec_dir = tmp.path().join("recordings").join("2026-12-01");
    fs::create_dir_all(&rec_dir).expect("create dir");

    let starred_file = rec_dir.join("starred.wav");
    let oldest_unstarred = rec_dir.join("unstarred_1.wav");
    let newer_unstarred = rec_dir.join("unstarred_2.wav");

    fs::write(&starred_file, vec![1u8; 2_000]).expect("write starred");
    fs::write(&oldest_unstarred, vec![2u8; 1_000]).expect("write unstarred 1");
    fs::write(&newer_unstarred, vec![3u8; 1_000]).expect("write unstarred 2");

    let now = Utc::now();
    for (days_ago, path, size, starred) in [
        (5, &starred_file, 2_000_i64, 1),
        (3, &oldest_unstarred, 1_000_i64, 0),
        (1, &newer_unstarred, 1_000_i64, 0),
    ] {
        let start = (now - Duration::days(days_ago)).to_rfc3339();
        let end = (now - Duration::days(days_ago) + Duration::seconds(1)).to_rfc3339();
        conn.execute(
            "INSERT INTO transmissions (
                start_time, end_time, duration_sec, frequency_hz, modulation,
                peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
             ) VALUES (?1, ?2, 1.0, 118200000, 'AM', -30.0, ?3, ?4, ?5, NULL)",
            params![start, end, path.to_string_lossy(), size, starred],
        )
        .expect("insert row");
    }

    // 9_500 / 10_000 = 95% > 80% max. Must free > 1_500 bytes -> deletes both 1_000B unstarred
    // recordings in FIFO order while keeping the 5-day-old starred recording intact.
    let summary = run_retention_purge_with_usage(
        &conn,
        tmp.path(),
        14,
        80,
        Some(DiskUsage {
            total_bytes: 10_000,
            used_bytes: 9_500,
        }),
    )
    .expect("run quota purge");

    assert_eq!(summary.deleted_by_age, 0);
    assert_eq!(summary.deleted_by_quota, 2);
    assert_eq!(summary.total_deleted, 2);
    assert_eq!(summary.freed_bytes, 2_000);
    assert!(starred_file.exists());
    assert!(!oldest_unstarred.exists());
    assert!(!newer_unstarred.exists());
}

#[test]
fn test_quiet_noise_not_amplified_and_same_second_collision_suffix() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");

    let start = Utc.with_ymd_and_hms(2026, 12, 2, 16, 0, 0).unwrap();
    // Peak 250 < 500 -> should remain unamplified
    let quiet_samples = make_sine_samples(24_000, 100, 250);
    let tx1 = make_transmission(118_200_000, start, quiet_samples.clone());
    let tx2 = make_transmission(118_200_000, start, quiet_samples);

    let rec1 = save_transmission(&conn, tmp.path(), &tx1, "wav", None).expect("save first");
    let rec2 = save_transmission(&conn, tmp.path(), &tx2, "wav", None).expect("save collision");

    assert!(rec1.file_path.ends_with("ch_118200000_20261202_160000.wav"));
    assert!(rec2
        .file_path
        .ends_with("ch_118200000_20261202_160000_1.wav"));

    let mut reader = hound::WavReader::open(&rec1.file_path).expect("open quiet wav");
    let peak = reader
        .samples::<i16>()
        .map(|s| i32::from(s.expect("sample")).abs())
        .max()
        .unwrap_or(0);
    assert!(peak <= 255, "quiet noise must not be amplified, got {peak}");
}

#[cfg(unix)]
#[test]
fn test_ffmpeg_success_converts_opus_and_mp3_with_codec_specific_flags() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");

    let args_log = tmp.path().join("ffmpeg_args.log");
    let fake_ffmpeg = tmp.path().join("fake-ffmpeg.sh");
    fs::write(
        &fake_ffmpeg,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nfor last; do :; done\nprintf 'encoded-audio' > \"$last\"\n",
            args_log.display()
        ),
    )
    .expect("write fake ffmpeg");
    let mut perms = fs::metadata(&fake_ffmpeg).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fake_ffmpeg, perms).expect("chmod");

    let start_opus = Utc.with_ymd_and_hms(2026, 12, 2, 17, 30, 0).unwrap();
    let tx_opus = make_transmission(
        121_500_000,
        start_opus,
        make_sine_samples(24_000, 100, 4_000),
    );
    let rec_opus = save_transmission(&conn, tmp.path(), &tx_opus, "opus", Some(&fake_ffmpeg))
        .expect("save opus via ffmpeg");

    assert!(rec_opus
        .file_path
        .ends_with("ch_121500000_20261202_173000.opus"));
    assert!(Path::new(&rec_opus.file_path).exists());
    let temp_opus_wav = Path::new(&rec_opus.file_path).with_extension("wav");
    assert!(
        !temp_opus_wav.exists(),
        "intermediate wav must be deleted after opus conversion"
    );

    let start_mp3 = Utc.with_ymd_and_hms(2026, 12, 2, 17, 31, 0).unwrap();
    let tx_mp3 = make_transmission(
        121_500_000,
        start_mp3,
        make_sine_samples(24_000, 100, 4_000),
    );
    let rec_mp3 = save_transmission(&conn, tmp.path(), &tx_mp3, "mp3", Some(&fake_ffmpeg))
        .expect("save mp3 via ffmpeg");

    assert!(rec_mp3
        .file_path
        .ends_with("ch_121500000_20261202_173100.mp3"));
    assert!(Path::new(&rec_mp3.file_path).exists());
    let temp_mp3_wav = Path::new(&rec_mp3.file_path).with_extension("wav");
    assert!(
        !temp_mp3_wav.exists(),
        "intermediate wav must be deleted after mp3 conversion"
    );

    let logged = fs::read_to_string(&args_log).expect("read ffmpeg args log");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(lines.len(), 2, "expected 2 ffmpeg invocations");
    assert!(
        lines[0].contains("-c:a libopus -b:a 32k -vbr on"),
        "opus invocation must include -vbr on, got: {}",
        lines[0]
    );
    assert!(
        lines[1].contains("-c:a libmp3lame -b:a 64k") && !lines[1].contains("-vbr"),
        "mp3 invocation must use libmp3lame without -vbr, got: {}",
        lines[1]
    );
}

#[test]
fn test_retention_prunes_empty_date_dirs_only_and_preserves_logs_and_recordings_root() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");

    let logs_dir = tmp.path().join("logs");
    let recordings_root = tmp.path().join("recordings");
    let expired_day_dir = recordings_root.join("2026-10-01");
    fs::create_dir_all(&logs_dir).expect("create empty logs dir");
    fs::create_dir_all(&expired_day_dir).expect("create expired day dir");

    let expired_file = expired_day_dir.join("ch_118200000_expired.wav");
    fs::write(&expired_file, vec![1u8; 256]).expect("write expired wav");

    let old_start = (Utc::now() - Duration::days(30)).to_rfc3339();
    let old_end = (Utc::now() - Duration::days(30) + Duration::seconds(1)).to_rfc3339();
    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (?1, ?2, 1.0, 118200000, 'AM', -30.0, ?3, 256, 0, NULL)",
        params![old_start, old_end, expired_file.to_string_lossy()],
    )
    .expect("insert expired row");

    let summary = run_retention_purge(&conn, tmp.path(), 14, 90).expect("run retention purge");
    assert_eq!(summary.deleted_by_age, 1);

    assert!(
        !expired_day_dir.exists(),
        "empty YYYY-MM-DD directory inside recordings/ must be pruned"
    );
    assert!(
        recordings_root.exists(),
        "recordings/ root directory must be preserved even when empty"
    );
    assert!(
        logs_dir.exists(),
        "empty sibling storage_dir/logs directory must be preserved"
    );
}

#[test]
fn test_retention_fifo_sorts_mixed_rfc3339_offsets_by_utc_and_handles_utf8_no_panic() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");
    let rec_dir = tmp.path().join("recordings").join("2026-12-01");
    fs::create_dir_all(&rec_dir).expect("create dir");

    // Lexicographically "2026-12-01T15:00:00+00:00" < "2026-12-01T23:00:00+09:00",
    // but in UTC: 23:00+09:00 == 14:00Z (older) < 15:00+00:00 == 15:00Z (newer).
    let older_jst_file = rec_dir.join("older_jst.wav");
    let newer_utc_file = rec_dir.join("newer_utc.wav");
    let malformed_utf8_file = rec_dir.join("malformed_utf8.wav");
    fs::write(&older_jst_file, vec![1u8; 1_000]).expect("write older jst");
    fs::write(&newer_utc_file, vec![2u8; 1_000]).expect("write newer utc");
    fs::write(&malformed_utf8_file, vec![3u8; 500]).expect("write malformed");

    // Insert newer_utc first so its id is smaller too, proving UTC sort overrides SQLite order.
    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (
            '2026-12-01T15:00:00+00:00', '2026-12-01T15:00:02+00:00', 2.0,
            118200000, 'AM', -30.0, ?1, 1000, 0, NULL
         )",
        params![newer_utc_file.to_string_lossy()],
    )
    .expect("insert newer utc");

    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (
            '2026-12-01T23:00:00+09:00', '2026-12-01T23:00:02+09:00', 2.0,
            118200000, 'AM', -30.0, ?1, 1000, 0, NULL
         )",
        params![older_jst_file.to_string_lossy()],
    )
    .expect("insert older jst");

    // Malformed multi-byte UTF-8 crossing byte index 19 must not panic.
    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (
            '2026-12-02 12:00:😀', '2026-12-02 12:00:02', 2.0,
            118200000, 'AM', -30.0, ?1, 500, 0, NULL
         )",
        params![malformed_utf8_file.to_string_lossy()],
    )
    .expect("insert malformed utf8 row");

    // 8_500 / 10_000 = 85% > 80% max -> needs >= 500B freed -> deletes only the oldest UTC file (1_000B -> 75%).
    let summary = run_retention_purge_with_usage(
        &conn,
        tmp.path(),
        3650,
        80,
        Some(DiskUsage {
            total_bytes: 10_000,
            used_bytes: 8_500,
        }),
    )
    .expect("run quota purge");

    assert_eq!(summary.deleted_by_quota, 1);
    assert_eq!(summary.freed_bytes, 1_000);
    assert!(!older_jst_file.exists(), "older UTC (+09:00) file must be evicted first");
    assert!(newer_utc_file.exists(), "newer UTC (+00:00) file must remain");
    assert!(malformed_utf8_file.exists());
}

#[cfg(unix)]
#[test]
fn test_retention_preserves_db_row_and_zero_freed_on_remove_permission_denied() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");
    let locked_dir = tmp.path().join("recordings").join("2026-10-01");
    fs::create_dir_all(&locked_dir).expect("create locked dir");

    let locked_file = locked_dir.join("ch_118200000_locked.wav");
    fs::write(&locked_file, vec![7u8; 1_024]).expect("write locked file");

    let old_start = (Utc::now() - Duration::days(30)).to_rfc3339();
    let old_end = (Utc::now() - Duration::days(30) + Duration::seconds(1)).to_rfc3339();
    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (?1, ?2, 1.0, 118200000, 'AM', -30.0, ?3, 1024, 0, NULL)",
        params![old_start, old_end, locked_file.to_string_lossy()],
    )
    .expect("insert locked row");

    // Make directory read-only so fs::remove_file fails with PermissionDenied.
    let mut perms = fs::metadata(&locked_dir).expect("stat").permissions();
    perms.set_mode(0o555);
    fs::set_permissions(&locked_dir, perms).expect("chmod 0555");

    let purge_result = run_retention_purge(&conn, tmp.path(), 14, 90);

    // Always restore permissions before asserting so TempDir cleanup succeeds.
    let mut restore_perms = fs::metadata(&locked_dir).expect("stat").permissions();
    restore_perms.set_mode(0o755);
    fs::set_permissions(&locked_dir, restore_perms).expect("chmod 0755");

    let summary = purge_result.expect("retention purge returns Ok even if unlink fails");
    assert_eq!(summary.freed_bytes, 0);
    assert_eq!(summary.total_deleted, 0);
    assert!(locked_file.exists(), "file remains on disk");

    let row_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transmissions", [], |r| r.get(0))
        .expect("count rows");
    assert_eq!(row_count, 1, "DB row must remain intact when remove_file fails");
}

#[test]
fn test_save_transmission_flac_rejects_empty_samples() {
    let tmp = TempDir::new().expect("temp dir");
    let conn = setup_test_db(&tmp, "UTC");
    let start = Utc.with_ymd_and_hms(2026, 12, 2, 18, 0, 0).unwrap();
    let tx = make_transmission(118_200_000, start, Vec::new());
    let err = save_transmission(&conn, tmp.path(), &tx, "flac", None)
        .expect_err("empty FLAC samples must fail cleanly");
    assert!(err.to_string().contains("empty"));
}
