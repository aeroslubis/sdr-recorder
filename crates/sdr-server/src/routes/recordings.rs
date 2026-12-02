//! NVR recordings archive, 24h timeline, audio Range streaming, star & notes endpoints.

use std::collections::BTreeSet;
use std::fs;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rusqlite::{params, OptionalExtension};
use sdr_core::models::{Modulation, TransmissionRecord};
use sdr_core::utils::timezone::get_server_timezone_from_db;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::auth::AuthenticatedUser;
use crate::error::ApiError;
use crate::state::AppState;

/// Build the `/api/recordings` sub-router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_recordings))
        .route("/timeline", get(get_timeline))
        .route("/active-dates", get(get_active_dates))
        .route("/:id/audio", get(get_recording_audio))
        .route("/:id/star", post(toggle_star))
        .route("/:id/notes", post(update_notes))
        .route("/:id", delete(delete_recording))
}

#[derive(Debug, Deserialize)]
struct TimelineQuery {
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ActiveDatesQuery {
    month: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ListRecordingsQuery {
    date: Option<String>,
    frequency: Option<u64>,
    frequency_hz: Option<u64>,
    starred: Option<bool>,
    q: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct AudioQuery {
    #[serde(default)]
    download: bool,
}

#[derive(Debug, Deserialize)]
struct UpdateNotesRequest {
    notes: Option<String>,
}

#[derive(Debug, Serialize)]
struct TimelineItem {
    id: i64,
    start_ms: i64,
    end_ms: i64,
    duration_sec: f64,
    peak_rssi_dbfs: f64,
    peak_rssi: f64,
    frequency_hz: u64,
    modulation: String,
    is_starred: i32,
}

async fn get_timeline(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Query(query): Query<TimelineQuery>,
) -> Result<Json<Vec<TimelineItem>>, ApiError> {
    let conn = state.open_db()?;
    let active_tz = get_server_timezone_from_db(&conn);

    let target_date = match query
        .date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => NaiveDate::parse_from_str(raw, "%Y-%m-%d")
            .map_err(|_| ApiError::bad_request("Invalid date format, expected YYYY-MM-DD"))?,
        None => Utc::now().with_timezone(&active_tz).date_naive(),
    };
    let date_str = target_date.format("%Y-%m-%d").to_string();
    let prev_date = (target_date - Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let next_date = (target_date + Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();

    let day_naive = target_date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| ApiError::bad_request("Invalid date"))?;
    let day_start = active_tz
        .from_local_datetime(&day_naive)
        .earliest()
        .or_else(|| active_tz.from_local_datetime(&day_naive).latest())
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("failed to resolve local midnight")))?;

    let mut stmt = conn.prepare(
        "SELECT id, start_time, duration_sec, frequency_hz, modulation, peak_rssi_dbfs, is_starred
         FROM transmissions
         WHERE substr(start_time, 1, 10) IN (?1, ?2, ?3)
         ORDER BY start_time ASC",
    )?;
    let mut rows = stmt.query(params![prev_date, &date_str, next_date])?;

    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let start_raw: String = row.get(1)?;
        let duration_sec: f64 = row.get(2)?;
        let freq_i64: i64 = row.get(3)?;
        let modulation: String = row.get(4)?;
        let peak_rssi_dbfs: f64 = row.get(5)?;
        let is_starred: i32 = row.get(6)?;

        let Some(dt_utc) = parse_db_datetime_utc(&start_raw) else {
            continue;
        };
        let dt_local = dt_utc.with_timezone(&active_tz);
        if dt_local.format("%Y-%m-%d").to_string() != date_str {
            continue;
        }

        let start_ms = (dt_local.timestamp_millis() - day_start.timestamp_millis()).max(0);
        let end_ms = start_ms + (duration_sec * 1000.0) as i64;
        items.push(TimelineItem {
            id,
            start_ms,
            end_ms,
            duration_sec,
            peak_rssi_dbfs,
            peak_rssi: peak_rssi_dbfs,
            frequency_hz: u64::try_from(freq_i64).unwrap_or(0),
            modulation,
            is_starred,
        });
    }

    Ok(Json(items))
}

async fn get_active_dates(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Query(query): Query<ActiveDatesQuery>,
) -> Result<Json<Vec<String>>, ApiError> {
    let conn = state.open_db()?;
    let active_tz = get_server_timezone_from_db(&conn);

    let mut stmt = conn.prepare("SELECT start_time FROM transmissions ORDER BY start_time ASC")?;
    let mut rows = stmt.query([])?;

    let month_filter = query
        .month
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut dates = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let start_raw: String = row.get(0)?;
        if let Some(dt_utc) = parse_db_datetime_utc(&start_raw) {
            let local_str = dt_utc
                .with_timezone(&active_tz)
                .format("%Y-%m-%d")
                .to_string();
            if let Some(prefix) = month_filter {
                if local_str.starts_with(prefix) {
                    dates.insert(local_str);
                }
            } else {
                dates.insert(local_str);
            }
        }
    }

    Ok(Json(dates.into_iter().collect()))
}

async fn list_recordings(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Query(query): Query<ListRecordingsQuery>,
) -> Result<Response, ApiError> {
    let conn = state.open_db()?;
    let active_tz = get_server_timezone_from_db(&conn);

    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0);
    let freq_filter = query.frequency_hz.or(query.frequency);
    let search_q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let date_filter = match query
        .date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let parsed = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                .map_err(|_| ApiError::bad_request("Invalid date format, expected YYYY-MM-DD"))?;
            Some((
                raw.to_string(),
                (parsed - Duration::days(1)).format("%Y-%m-%d").to_string(),
                (parsed + Duration::days(1)).format("%Y-%m-%d").to_string(),
            ))
        }
        None => None,
    };

    let mut conditions = Vec::new();
    let mut sql_params: Vec<rusqlite::types::Value> = Vec::new();

    if let Some((ref d, ref prev_d, ref next_d)) = date_filter {
        conditions.push("substr(start_time, 1, 10) IN (?, ?, ?)".to_string());
        sql_params.push(prev_d.clone().into());
        sql_params.push(d.clone().into());
        sql_params.push(next_d.clone().into());
    }
    if let Some(freq) = freq_filter {
        let freq_i64 = i64::try_from(freq)
            .map_err(|_| ApiError::bad_request("Frequency filter out of range"))?;
        conditions.push("frequency_hz = ?".to_string());
        sql_params.push(freq_i64.into());
    }
    if let Some(starred) = query.starred {
        conditions.push("is_starred = ?".to_string());
        sql_params.push(if starred { 1i64 } else { 0i64 }.into());
    }

    let where_sql = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };
    let sql = format!(
        "SELECT id, start_time, end_time, duration_sec, frequency_hz, modulation,
                peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes, created_at
         FROM transmissions
         {where_sql}
         ORDER BY start_time DESC, id DESC"
    );

    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(sql_params))?;

    let mut filtered = Vec::new();
    while let Some(row) = rows.next()? {
        let start_raw: String = row.get(1)?;
        let end_raw: String = row.get(2)?;
        let freq_i64: i64 = row.get(4)?;
        let freq_u64 = u64::try_from(freq_i64).unwrap_or(0);
        let modulation: Modulation = row.get(5)?;
        let file_path: String = row.get(7)?;
        let file_size_i64: i64 = row.get(8)?;
        let notes: Option<String> = row.get(10)?;

        let (start_time, start_local_date) = match parse_db_datetime_utc(&start_raw) {
            Some(dt) => {
                let local = dt.with_timezone(&active_tz);
                (
                    local.to_rfc3339(),
                    Some(local.format("%Y-%m-%d").to_string()),
                )
            }
            None => (start_raw, None),
        };

        if let Some((ref target_date, _, _)) = date_filter {
            if start_local_date.as_deref() != Some(target_date.as_str()) {
                continue;
            }
        }

        let end_time = parse_db_datetime_utc(&end_raw)
            .map(|dt| dt.with_timezone(&active_tz).to_rfc3339())
            .unwrap_or(end_raw);

        if let Some(ref q) = search_q {
            let freq_mhz = format!("{:.3}", freq_u64 as f64 / 1_000_000.0);
            let freq_str = freq_u64.to_string();
            let notes_lc = notes.as_deref().unwrap_or("").to_ascii_lowercase();
            let mod_lc = modulation.as_str().to_ascii_lowercase();
            let path_lc = file_path.to_ascii_lowercase();
            let matches = notes_lc.contains(q)
                || mod_lc.contains(q)
                || path_lc.contains(q)
                || freq_str.contains(q)
                || freq_mhz.contains(q);
            if !matches {
                continue;
            }
        }

        filtered.push(TransmissionRecord {
            id: row.get(0)?,
            start_time,
            end_time,
            duration_sec: row.get(3)?,
            frequency_hz: freq_u64,
            modulation,
            peak_rssi_dbfs: row.get(6)?,
            file_path,
            file_size_bytes: u64::try_from(file_size_i64).unwrap_or(0),
            is_starred: row.get(9)?,
            notes,
            created_at: row.get(11)?,
        });
    }

    let total_count = filtered.len();
    let end = offset.saturating_add(limit).min(total_count);
    let paged = if offset >= total_count {
        &[]
    } else {
        &filtered[offset..end]
    };

    let body = serde_json::to_vec(paged).map_err(anyhow::Error::new)?;
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header("X-Total-Count", total_count.to_string())
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "X-Total-Count")
        .body(Body::from(body))
        .map_err(anyhow::Error::new)?;
    Ok(resp)
}

async fn get_recording_audio(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Query(query): Query<AudioQuery>,
    req_headers: HeaderMap,
) -> Result<Response, ApiError> {
    let raw_path: Option<String> = {
        let conn = state.open_db()?;
        conn.query_row(
            "SELECT file_path FROM transmissions WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?
    };

    let raw_path = raw_path.ok_or_else(|| ApiError::not_found("Recording not found"))?;
    let file_path = resolve_audio_path(&state.config.storage_dir, &raw_path);
    let metadata = match tokio::fs::metadata(&file_path).await {
        Ok(m) if m.is_file() => m,
        _ => return Err(ApiError::not_found("Audio file not found on disk")),
    };

    let file_size = metadata.len();
    let content_type = detect_audio_content_type(&file_path);
    let file_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("recording.wav");

    let range_header = req_headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    if let Some(range_raw) = range_header {
        let trimmed = range_raw.trim().to_ascii_lowercase();
        if let Some(spec) = trimmed.strip_prefix("bytes=") {
            let (start, end) = parse_byte_range(spec, file_size)?;
            let chunk_len = end - start + 1;
            let body = stream_file_range(&file_path, start, chunk_len).await?;

            let mut builder = Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{end}/{file_size}"),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, chunk_len.to_string())
                .header(header::CONTENT_TYPE, content_type)
                .header(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    "Content-Range, Accept-Ranges, Content-Length",
                );
            if query.download {
                builder = builder.header(
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{file_name}\""),
                );
            }
            return builder
                .body(body)
                .map_err(|e| ApiError::Internal(anyhow::Error::new(e)));
        }
    }

    let body = stream_file_range(&file_path, 0, file_size).await?;
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, file_size.to_string())
        .header(header::CONTENT_TYPE, content_type)
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Content-Range, Accept-Ranges, Content-Length",
        );
    if query.download {
        builder = builder.header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{file_name}\""),
        );
    }
    let mut resp = builder
        .body(body)
        .map_err(|e| ApiError::Internal(anyhow::Error::new(e)))?;
    resp.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    Ok(resp)
}

async fn toggle_star(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let conn = state.open_db()?;
    let current: Option<i32> = conn
        .query_row(
            "SELECT is_starred FROM transmissions WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;

    let current = current.ok_or_else(|| ApiError::not_found("Recording not found"))?;
    let new_starred = if current == 1 { 0 } else { 1 };
    conn.execute(
        "UPDATE transmissions SET is_starred = ?1 WHERE id = ?2",
        params![new_starred, id],
    )?;

    Ok(Json(json!({
        "id": id,
        "is_starred": new_starred,
    })))
}

async fn update_notes(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(payload): Json<UpdateNotesRequest>,
) -> Result<Json<Value>, ApiError> {
    let conn = state.open_db()?;
    let exists: Option<i64> = conn
        .query_row(
            "SELECT id FROM transmissions WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(ApiError::not_found("Recording not found"));
    }

    conn.execute(
        "UPDATE transmissions SET notes = ?1 WHERE id = ?2",
        params![&payload.notes, id],
    )?;

    Ok(Json(json!({
        "id": id,
        "notes": payload.notes,
    })))
}

async fn delete_recording(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let conn = state.open_db()?;
    let raw_path: Option<String> = conn
        .query_row(
            "SELECT file_path FROM transmissions WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    let raw_path = raw_path.ok_or_else(|| ApiError::not_found("Recording not found"))?;

    let resolved = resolve_audio_path(&state.config.storage_dir, &raw_path);
    if resolved.exists() {
        if let Err(err) = fs::remove_file(&resolved) {
            tracing::warn!(path = %resolved.display(), error = %err, "failed to remove audio file");
        }
    }

    conn.execute("DELETE FROM transmissions WHERE id = ?1", params![id])?;
    Ok(Json(json!({
        "success": true,
        "id": id,
    })))
}

fn resolve_audio_path(storage_dir: &Path, raw_path: &str) -> PathBuf {
    let candidate = PathBuf::from(raw_path);
    if candidate.is_absolute() || candidate.exists() {
        candidate
    } else {
        storage_dir.join(candidate)
    }
}

fn detect_audio_content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("wav") => "audio/wav",
        Some("flac") => "audio/flac",
        Some("opus" | "ogg") => "audio/ogg",
        Some("mp3") => "audio/mpeg",
        _ => "audio/octet-stream",
    }
}

fn parse_byte_range(spec: &str, file_size: u64) -> Result<(u64, u64), ApiError> {
    if file_size == 0 || spec.contains(',') {
        return Err(ApiError::RangeNotSatisfiable(file_size));
    }

    let Some((start_raw, end_raw)) = spec.split_once('-') else {
        return Err(ApiError::RangeNotSatisfiable(file_size));
    };
    let start_str = start_raw.trim();
    let end_str = end_raw.trim();

    let (start, end) = if start_str.is_empty() && !end_str.is_empty() {
        let suffix_len = end_str
            .parse::<u64>()
            .map_err(|_| ApiError::RangeNotSatisfiable(file_size))?;
        if suffix_len == 0 {
            return Err(ApiError::RangeNotSatisfiable(file_size));
        }
        let s = file_size.saturating_sub(suffix_len);
        (s, file_size - 1)
    } else if !start_str.is_empty() && end_str.is_empty() {
        let s = start_str
            .parse::<u64>()
            .map_err(|_| ApiError::RangeNotSatisfiable(file_size))?;
        (s, file_size - 1)
    } else if !start_str.is_empty() && !end_str.is_empty() {
        let s = start_str
            .parse::<u64>()
            .map_err(|_| ApiError::RangeNotSatisfiable(file_size))?;
        let e = end_str
            .parse::<u64>()
            .map_err(|_| ApiError::RangeNotSatisfiable(file_size))?;
        (s, e)
    } else {
        (0, file_size - 1)
    };

    if start > end || start >= file_size {
        return Err(ApiError::RangeNotSatisfiable(file_size));
    }

    Ok((start, end.min(file_size - 1)))
}

async fn stream_file_range(path: &Path, start: u64, len: u64) -> Result<Body, ApiError> {
    const CHUNK_SIZE: usize = 64 * 1024;
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(anyhow::Error::new)?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(anyhow::Error::new)?;
    }

    let reader = file.take(len);
    let stream = futures_util::stream::unfold(
        (reader, vec![0u8; CHUNK_SIZE]),
        |(mut reader, mut buf)| async move {
            match reader.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    let chunk = Bytes::copy_from_slice(&buf[..n]);
                    Some((Ok::<Bytes, std::io::Error>(chunk), (reader, buf)))
                }
                Err(err) => Some((Err(err), (reader, buf))),
            }
        },
    );
    Ok(Body::from_stream(stream))
}

fn parse_db_datetime_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Some(stripped) = trimmed.strip_suffix('Z') {
        if let Ok(dt) = DateTime::parse_from_rfc3339(&format!("{stripped}+00:00")) {
            return Some(dt.with_timezone(&Utc));
        }
    }
    if let Some(prefix) = trimmed.get(..19) {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(prefix, "%Y-%m-%d %H:%M:%S") {
            return Some(DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::parse_db_datetime_utc;

    #[test]
    fn parse_db_datetime_utc_handles_non_ascii_malformed_input_without_panicking() {
        let malformed = "2026-12-02 12:00:😀";
        assert!(malformed.len() >= 19);
        assert!(!malformed.is_char_boundary(19));
        assert!(parse_db_datetime_utc(malformed).is_none());

        let valid = "2026-12-02 12:00:05.123";
        let parsed = parse_db_datetime_utc(valid).expect("valid sqlite datetime");
        assert_eq!(parsed.to_rfc3339(), "2026-12-02T12:00:05+00:00");
    }
}
