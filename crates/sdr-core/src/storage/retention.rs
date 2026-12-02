//! Star-protected age retention and FIFO disk-quota eviction engine.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use rusqlite::{params, Connection};

/// Filesystem capacity snapshot used for disk-quota eviction checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskUsage {
    pub total_bytes: u64,
    pub used_bytes: u64,
}

impl DiskUsage {
    /// Compute percentage of used space in `[0.0, 100.0]`.
    pub fn used_percent(self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes as f64 / self.total_bytes as f64) * 100.0
        }
    }
}

/// Summary counts returned by [`run_retention_purge`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PurgeSummary {
    pub deleted_by_age: usize,
    pub deleted_by_quota: usize,
    pub total_deleted: usize,
    pub freed_bytes: u64,
}

#[derive(Debug)]
struct CandidateRow {
    id: i64,
    start_time: String,
    file_path: String,
    file_size_bytes: u64,
}

/// Enforce retention policy and disk usage quota, strictly preserving `is_starred = 1` rows/files.
pub fn run_retention_purge(
    conn: &Connection,
    storage_dir: &Path,
    retention_days: i64,
    max_disk_usage_percent: u8,
) -> anyhow::Result<PurgeSummary> {
    run_retention_purge_with_usage(
        conn,
        storage_dir,
        retention_days,
        max_disk_usage_percent,
        None,
    )
}

/// Same as [`run_retention_purge`], with an optional injectable [`DiskUsage`] snapshot for testing.
pub fn run_retention_purge_with_usage(
    conn: &Connection,
    storage_dir: &Path,
    retention_days: i64,
    max_disk_usage_percent: u8,
    disk_usage_override: Option<DiskUsage>,
) -> anyhow::Result<PurgeSummary> {
    fs::create_dir_all(storage_dir).with_context(|| {
        format!(
            "failed to ensure storage directory {}",
            storage_dir.display()
        )
    })?;

    let mut summary = PurgeSummary::default();
    let cutoff = Utc::now() - Duration::days(retention_days.max(0));

    // 1. Purge expired unstarred transmissions (never touch is_starred = 1).
    let unstarred = query_unstarred_candidates(conn, false)?;
    for row in unstarred {
        if parse_db_timestamp(&row.start_time) < cutoff {
            let before_changes = conn.total_changes();
            let freed = delete_transmission_and_file(conn, storage_dir, &row)?;
            if conn.total_changes() > before_changes {
                summary.deleted_by_age += 1;
                summary.total_deleted += 1;
                summary.freed_bytes += freed;
            }
        }
    }

    // 2. Enforce FIFO disk-quota eviction for remaining unstarred transmissions.
    let initial_usage = disk_usage_override.or_else(|| query_filesystem_usage(storage_dir));
    if let Some(usage) = initial_usage {
        let max_percent = f64::from(max_disk_usage_percent);
        let mut current_percent = usage.used_percent();

        if current_percent > max_percent {
            let mut fifo_candidates = query_unstarred_candidates(conn, true)?;
            fifo_candidates.sort_by_cached_key(|r| (parse_db_timestamp(&r.start_time), r.id));
            let mut quota_freed = 0u64;
            let mut deleted_since_df = 0usize;

            for row in fifo_candidates {
                if current_percent <= max_percent {
                    break;
                }

                let before_changes = conn.total_changes();
                let freed = delete_transmission_and_file(conn, storage_dir, &row)?;
                if conn.total_changes() == before_changes {
                    continue;
                }
                summary.deleted_by_quota += 1;
                summary.total_deleted += 1;
                summary.freed_bytes += freed;
                quota_freed += freed;
                deleted_since_df += 1;

                let simulated_used = usage.used_bytes.saturating_sub(quota_freed);
                let calc_percent = DiskUsage {
                    total_bytes: usage.total_bytes,
                    used_bytes: simulated_used,
                }
                .used_percent();

                current_percent = if disk_usage_override.is_some() {
                    calc_percent
                } else if calc_percent <= max_percent || deleted_since_df >= 32 {
                    deleted_since_df = 0;
                    match query_filesystem_usage(storage_dir) {
                        Some(actual) => actual.used_percent().min(calc_percent),
                        None => break,
                    }
                } else {
                    calc_percent
                };
            }
        }
    }

    let recordings_dir = if storage_dir.file_name().and_then(|n| n.to_str()) == Some("recordings") {
        storage_dir.to_path_buf()
    } else {
        storage_dir.join("recordings")
    };
    if recordings_dir.is_dir() {
        cleanup_empty_dirs(&recordings_dir, &recordings_dir);
    }
    Ok(summary)
}

fn query_unstarred_candidates(
    conn: &Connection,
    fifo_order: bool,
) -> anyhow::Result<Vec<CandidateRow>> {
    let sql = if fifo_order {
        "SELECT id, start_time, file_path, file_size_bytes
         FROM transmissions
         WHERE is_starred = 0
         ORDER BY start_time ASC, id ASC"
    } else {
        "SELECT id, start_time, file_path, file_size_bytes
         FROM transmissions
         WHERE is_starred = 0"
    };

    let mut stmt = conn
        .prepare(sql)
        .context("failed to prepare retention candidate query")?;
    let rows = stmt
        .query_map([], |row| {
            let raw_size: i64 = row.get(3)?;
            Ok(CandidateRow {
                id: row.get(0)?,
                start_time: row.get(1)?,
                file_path: row.get(2)?,
                file_size_bytes: u64::try_from(raw_size).unwrap_or(0),
            })
        })
        .context("failed to query unstarred retention candidates")?;

    rows.collect::<Result<Vec<_>, _>>()
        .context("failed to decode unstarred retention candidates")
}

fn delete_transmission_and_file(
    conn: &Connection,
    storage_dir: &Path,
    row: &CandidateRow,
) -> anyhow::Result<u64> {
    let resolved = resolve_recording_path(storage_dir, &row.file_path);
    let mut freed = row.file_size_bytes;

    if let Ok(meta) = fs::metadata(&resolved) {
        freed = meta.len();
    }

    match fs::remove_file(&resolved) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => {
            eprintln!(
                "WARN: Failed to delete audio file {}: {err}",
                resolved.display()
            );
            return Ok(0);
        }
    }

    conn.execute(
        "DELETE FROM transmissions WHERE id = ?1 AND is_starred = 0",
        params![row.id],
    )
    .with_context(|| format!("failed to delete transmission id={}", row.id))?;

    Ok(freed)
}

fn resolve_recording_path(storage_dir: &Path, raw_path: &str) -> PathBuf {
    let path = PathBuf::from(raw_path);
    if path.is_absolute() || path.exists() {
        path
    } else {
        storage_dir.join(path)
    }
}

fn parse_db_timestamp(raw: &str) -> DateTime<Utc> {
    let trimmed = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.with_timezone(&Utc);
    }

    let normalized = trimmed.strip_suffix('Z').map(|s| format!("{s}+00:00"));
    if let Some(ref candidate) = normalized {
        if let Ok(dt) = DateTime::parse_from_rfc3339(candidate) {
            return dt.with_timezone(&Utc);
        }
    }

    if let Some(prefix) = trimmed.get(..19) {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(prefix, "%Y-%m-%d %H:%M:%S") {
            return DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc);
        }
    }

    Utc::now()
}

fn query_filesystem_usage(path: &Path) -> Option<DiskUsage> {
    let output = Command::new("df")
        .args(["-P", "-B1"])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let data_line = stdout.lines().rev().find(|l| !l.trim().is_empty())?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if cols.len() < 4 {
        return None;
    }
    let total_bytes = cols[1].parse::<u64>().ok()?;
    let used_bytes = cols[2].parse::<u64>().ok()?;
    Some(DiskUsage {
        total_bytes,
        used_bytes,
    })
}

fn cleanup_empty_dirs(root: &Path, dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            cleanup_empty_dirs(root, &path);
        }
    }
    if dir != root {
        let is_empty = fs::read_dir(dir)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if is_empty {
            let _ = fs::remove_dir(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_db_timestamp_handles_multibyte_utf8_without_panicking() {
        // Byte 19 falls inside the 4-byte emoji at index 17..21.
        let malformed = "2026-12-02 12:00:😀";
        assert!(malformed.len() >= 19);
        assert!(!malformed.is_char_boundary(19));

        let before = Utc::now() - Duration::seconds(5);
        let parsed = parse_db_timestamp(malformed);
        let after = Utc::now() + Duration::seconds(5);
        assert!(parsed >= before && parsed <= after);
    }
}
