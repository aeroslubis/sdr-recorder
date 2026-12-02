//! Pure-Rust WAV/FLAC audio encoding, optional `ffmpeg` compression, and DB persistence.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;
use flacenc::bitsink::ByteSink;
use flacenc::component::BitRepr;
use flacenc::config::Encoder as FlacEncoderConfig;
use flacenc::error::Verify;
use flacenc::source::MemSource;
use hound::{SampleFormat, WavSpec, WavWriter};
use rusqlite::{params, Connection};

use crate::dsp::pipeline::CompletedTransmission;
use crate::models::TransmissionRecord;
use crate::utils::timezone::get_server_timezone_from_db;

const NORM_VOICE_MIN_ABS: i32 = 500;
const NORM_TARGET_PEAK: f64 = 28_000.0;
const NORM_MAX_GAIN: f64 = 6.0;
const NORM_MIN_APPLY_GAIN: f64 = 1.05;

/// Normalize 16-bit PCM peak amplitude toward 28,000 (up to 6x gain) when audible speech is present.
pub fn normalize_pcm_peak(samples: &[i16]) -> Vec<i16> {
    let max_abs = samples
        .iter()
        .map(|&s| i32::from(s).abs())
        .max()
        .unwrap_or(0);

    if max_abs >= NORM_VOICE_MIN_ABS {
        let gain = (NORM_TARGET_PEAK / f64::from(max_abs)).min(NORM_MAX_GAIN);
        if gain > NORM_MIN_APPLY_GAIN {
            return samples
                .iter()
                .map(|&s| {
                    let scaled = (f64::from(s) * gain).round();
                    scaled.clamp(-32_767.0, 32_767.0) as i16
                })
                .collect();
        }
    }

    samples.to_vec()
}

/// Encode and persist a completed radio transmission to disk and the `transmissions` SQLite table.
///
/// Supports pure-Rust `"wav"` and `"flac"` natively, and optional `ffmpeg` conversion for
/// `"opus"`, `"mp3"`, and `"ogg"` with automatic fallback to `.wav` when `ffmpeg_bin` is
/// `None` or fails.
pub fn save_transmission(
    conn: &Connection,
    storage_dir: &Path,
    tx: &CompletedTransmission,
    audio_format: &str,
    ffmpeg_bin: Option<&Path>,
) -> anyhow::Result<TransmissionRecord> {
    let recordings_dir = resolve_recordings_dir(storage_dir);
    let active_tz = get_server_timezone_from_db(conn);

    let local_start = tx.start_time.with_timezone(&active_tz);
    let local_end = tx.end_time.with_timezone(&active_tz);

    let date_str = local_start.format("%Y-%m-%d").to_string();
    let target_dir = recordings_dir.join(&date_str);
    fs::create_dir_all(&target_dir).with_context(|| {
        format!(
            "failed to create recording directory {}",
            target_dir.display()
        )
    })?;

    let ts_str = local_start.format("%Y%m%d_%H%M%S").to_string();
    let base_name = format!("ch_{}_{}", tx.frequency_hz, ts_str);
    let ext = audio_format.trim().trim_start_matches('.').to_lowercase();
    let normalized = normalize_pcm_peak(&tx.samples);

    let final_file = match ext.as_str() {
        "flac" => {
            let flac_path = allocate_unique_path(&target_dir, &base_name, "flac", &["flac"]);
            write_flac(&flac_path, tx.sample_rate, &normalized)?;
            flac_path
        }
        "opus" | "mp3" | "ogg" => {
            let stem = allocate_unique_stem(&target_dir, &base_name, &["wav", &ext]);
            let wav_path = target_dir.join(format!("{stem}.wav"));
            write_wav(&wav_path, tx.sample_rate, &normalized)?;

            if let Some(ffmpeg) = ffmpeg_bin {
                let converted_path = target_dir.join(format!("{stem}.{ext}"));
                match try_ffmpeg_convert(ffmpeg, &wav_path, &converted_path, &ext) {
                    Ok(()) => {
                        let _ = fs::remove_file(&wav_path);
                        converted_path
                    }
                    Err(err) => {
                        eprintln!(
                            "WARN: Audio conversion with ffmpeg failed ({err}), keeping WAV file."
                        );
                        let _ = fs::remove_file(&converted_path);
                        wav_path
                    }
                }
            } else {
                eprintln!(
                    "WARN: ffmpeg binary not configured for format '{ext}', falling back to WAV."
                );
                wav_path
            }
        }
        _ => {
            let wav_path = allocate_unique_path(&target_dir, &base_name, "wav", &["wav"]);
            write_wav(&wav_path, tx.sample_rate, &normalized)?;
            wav_path
        }
    };

    let file_size_bytes = fs::metadata(&final_file)
        .with_context(|| format!("failed to stat saved audio file {}", final_file.display()))?
        .len();
    let file_size_i64 =
        i64::try_from(file_size_bytes).context("audio file size exceeds SQLite INTEGER range")?;
    let freq_i64 =
        i64::try_from(tx.frequency_hz).context("frequency_hz exceeds SQLite INTEGER range")?;

    let start_time_iso = local_start.to_rfc3339();
    let end_time_iso = local_end.to_rfc3339();
    let file_path_str = final_file.to_string_lossy().into_owned();

    conn.execute(
        "INSERT INTO transmissions (
            start_time, end_time, duration_sec, frequency_hz, modulation,
            peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, NULL)",
        params![
            &start_time_iso,
            &end_time_iso,
            tx.duration_sec,
            freq_i64,
            tx.modulation,
            tx.peak_rssi_dbfs,
            &file_path_str,
            file_size_i64,
        ],
    )
    .context("failed to insert transmission metadata into SQLite")?;

    let id = conn.last_insert_rowid();
    let created_at: Option<String> = conn
        .query_row(
            "SELECT created_at FROM transmissions WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .ok()
        .flatten();

    Ok(TransmissionRecord {
        id,
        start_time: start_time_iso,
        end_time: end_time_iso,
        duration_sec: tx.duration_sec,
        frequency_hz: tx.frequency_hz,
        modulation: tx.modulation,
        peak_rssi_dbfs: tx.peak_rssi_dbfs,
        file_path: file_path_str,
        file_size_bytes,
        is_starred: 0,
        notes: None,
        created_at,
    })
}

fn resolve_recordings_dir(storage_dir: &Path) -> PathBuf {
    if storage_dir.file_name().and_then(|n| n.to_str()) == Some("recordings") {
        storage_dir.to_path_buf()
    } else {
        storage_dir.join("recordings")
    }
}

fn allocate_unique_stem(target_dir: &Path, base_name: &str, check_exts: &[&str]) -> String {
    let mut counter = 0usize;
    loop {
        let stem = if counter == 0 {
            base_name.to_string()
        } else {
            format!("{base_name}_{counter}")
        };
        let collides = check_exts
            .iter()
            .any(|ext| target_dir.join(format!("{stem}.{ext}")).exists());
        if !collides {
            return stem;
        }
        counter += 1;
    }
}

fn allocate_unique_path(
    target_dir: &Path,
    base_name: &str,
    ext: &str,
    check_exts: &[&str],
) -> PathBuf {
    let stem = allocate_unique_stem(target_dir, base_name, check_exts);
    target_dir.join(format!("{stem}.{ext}"))
}

fn write_wav(path: &Path, sample_rate: u32, samples: &[i16]) -> anyhow::Result<()> {
    let spec = WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec)
        .with_context(|| format!("failed to create WAV file {}", path.display()))?;
    for &sample in samples {
        writer
            .write_sample(sample)
            .context("failed to write PCM sample to WAV")?;
    }
    writer
        .finalize()
        .with_context(|| format!("failed to finalize WAV file {}", path.display()))?;
    Ok(())
}

fn write_flac(path: &Path, sample_rate: u32, samples: &[i16]) -> anyhow::Result<()> {
    if samples.is_empty() {
        anyhow::bail!("cannot encode empty audio sample slice to FLAC");
    }

    let config = FlacEncoderConfig::default()
        .into_verified()
        .map_err(|(_, err)| anyhow::anyhow!("invalid FLAC encoder configuration: {err:?}"))?;

    let i32_samples: Vec<i32> = samples.iter().map(|&s| i32::from(s)).collect();
    let source = MemSource::from_samples(&i32_samples, 1, 16, sample_rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|err| anyhow::anyhow!("FLAC encoding failed: {err:?}"))?;

    let mut sink = ByteSink::new();
    stream
        .write(&mut sink)
        .map_err(|err| anyhow::anyhow!("FLAC bitstream serialization failed: {err:?}"))?;

    fs::write(path, sink.as_slice())
        .with_context(|| format!("failed to write FLAC file {}", path.display()))?;
    Ok(())
}

fn try_ffmpeg_convert(
    ffmpeg_bin: &Path,
    wav_path: &Path,
    out_path: &Path,
    ext: &str,
) -> anyhow::Result<()> {
    let (codec, bitrate) = match ext {
        "mp3" => ("libmp3lame", "64k"),
        _ => ("libopus", "32k"),
    };

    let mut cmd = Command::new(ffmpeg_bin);
    cmd.arg("-y")
        .arg("-i")
        .arg(wav_path)
        .args(["-c:a", codec, "-b:a", bitrate]);
    if codec == "libopus" {
        cmd.args(["-vbr", "on"]);
    }
    let output = cmd
        .arg(out_path)
        .output()
        .with_context(|| format!("failed to spawn ffmpeg at {}", ffmpeg_bin.display()))?;

    if !output.status.success() {
        anyhow::bail!("ffmpeg exited with status {}", output.status);
    }

    let meta = fs::metadata(out_path)
        .with_context(|| format!("ffmpeg output missing at {}", out_path.display()))?;
    if meta.len() == 0 {
        anyhow::bail!("ffmpeg produced an empty file at {}", out_path.display());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_flac_rejects_empty_sample_slice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("empty.flac");
        let err = write_flac(&path, 24_000, &[]).expect_err("empty sample slice must fail");
        assert!(err.to_string().contains("empty"));
        assert!(!path.exists());
    }
}
