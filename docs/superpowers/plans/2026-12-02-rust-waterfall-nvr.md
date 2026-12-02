# SDR-Recorder NVR v2 (Rust Backend, RF Waterfall & Dahua/Hikvision WebUI) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild SDR-Recorder NVR as a single-binary Rust + embedded React/TypeScript application featuring NovaSDR-inspired raw IQ waterfall streaming & configuration, simultaneous recording of 1–3 in-band frequencies per Channel, and a Night/Light-switchable Dahua/Hikvision single-screen NVR WebUI.

**Architecture:** A Cargo workspace splits domain/DSP/SQLite/storage (`crates/sdr-core`) from the Axum HTTP/WebSocket server, `rtl_sdr` IQ ingest loop, and `rust-embed` static UI host (`crates/sdr-server`). Incoming 8-bit unsigned IQ splits into a `rustfft` + `zstd` display-only waterfall branch and 1–3 parallel NCO/decimation/demodulation/squelch pipelines, while the redesigned `frontend/` React 18 SPA delivers a 3-column Dahua/Hikvision control room over REST + `/ws/live`.

**Tech Stack:** Rust (Axum, Tokio, `rusqlite` bundled, `rustfft`, `zstd`, `rust-embed`, `jsonwebtoken`, `bcrypt`, `hound`, `flacenc`, `clap`, `chrono`, `chrono-tz`), System CLI (`rtl_sdr`, `rtl_test`, `rtl_biast`, optional `ffmpeg`), Frontend (React 18, TypeScript strict, Vite, Tailwind CSS, HTML5 Canvas, Web Audio API, Vitest + Testing Library).

**Spec:** [2026-12-01-rust-waterfall-nvr-design.md](file:///home/dev/workspaces/sdr-recorder/docs/superpowers/specs/2026-12-01-rust-waterfall-nvr-design.md)

## Global Constraints

- Hardware scope is strictly RTL-SDR only (`rtl_sdr`, `rtl_test`, `rtl_biast`); zero `SoapySDR`, `FFTW`, `CUDA`, `OpenCL`, Python, or Node runtime requirements on target hosts.
- Single-binary deployment: `frontend/dist` is embedded into `sdr-server` via `rust-embed`, and SQLite uses `rusqlite` `bundled` in `WAL` mode.
- Unmatched `/api/*` and `/ws/*` paths must return JSON HTTP `404`, never `index.html`.
- Frequency validation parity across Rust & TypeScript: max `450.000 MHz`; `Airband` `108.000–137.000 MHz`; `Ham` `144.000–148.000 MHz` or `420.000–450.000 MHz`; max `3` sub-frequencies per Channel within `usable_bw = 0.85 * sample_rate`.
- Waterfall is strictly display-only (no click-to-tune or drag-to-tune); frequency changes occur only by selecting a Channel or focusing an active sub-channel.
- Single user authentication (`admin` / default `12345`, `bcrypt`-compatible), empty login form inputs by default, no user registration UI.
- Retention cleanup never deletes rows with `is_starred = 1`; recording folders (`YYYY-MM-DD`) and API timelines honor `system_settings.server_timezone`.
- All WebUI copy, API errors, and code comments are in English; WebUI supports instant Night Mode (default) and Light Mode switching.

## Review Focus

1. **RTL-SDR EOF / USB unplug during active multi-channel recording:** When `rtl_sdr` exits mid-transmission on slots 0..2, open transmissions >= `min_speech_duration_ms` must flush to disk/DB, `hardware_connected` flips `false`, `USBDEVFS_RESET` is attempted when applicable, and the engine retries every ~1.5 s without crashing or dropping WebSocket clients.
2. **Center DC spike collision & post-save `sample_rate` shrink:** A 3-frequency Channel like `434.650 / 434.750 / 434.850 MHz` has midpoint `434.750 MHz`; `compute_tuner_center` must nudge away from any channel (`±15 kHz`), and lowering `sample_rate` in Dongle Config must re-check active channel span against `0.85 * sample_rate`.
3. **Upgrading an existing v1 `sdr_recorder.db`:** Startup migrations must idempotently add `presets.frequencies_json`, `system_settings.waterfall_*`, and `active_channels` (seeded from `radio_config`), verify v1 `$2b$`/`$2a$` bcrypt hashes, and preserve `is_starred = 1` files.
4. **Missing `ffmpeg` or `rtl_biast` on minimal Linux hosts:** Audio persistence with `audio_format` = `opus`/`mp3` must fall back to `.wav` with a warning when `ffmpeg` is absent; `bias_tee == 1` must warn and continue if `rtl_biast` is absent.
5. **Audio HTTP `Range` (`206` / `416`) edge cases & SPA `/api/*` guard:** Suffix, open-ended, and out-of-bounds `Range` headers on `/api/recordings/{id}/audio` must return accurate `Content-Range` / `416`, and unknown `/api/*` or `/ws/*` paths must return `404`.

---

### Task 1: Cargo Workspace, Config & Bundled SQLite Schema/Migrations

**Files:**
- Create: `Cargo.toml`
- Create: `crates/sdr-core/Cargo.toml`
- Create: `crates/sdr-core/src/lib.rs`
- Create: `crates/sdr-core/src/config.rs`
- Create: `crates/sdr-core/src/models.rs`
- Create: `crates/sdr-core/src/db/mod.rs`
- Create: `crates/sdr-server/Cargo.toml`
- Create: `crates/sdr-server/src/main.rs` (minimal placeholder so workspace compiles)
- Test: `crates/sdr-core/tests/db_migrations.rs`

**Interfaces:**
- Produces:
  - `sdr_core::config::AppConfig::from_env() -> AppConfig`
  - `sdr_core::db::init_db(db_path: &Path, cfg: &AppConfig) -> anyhow::Result<()>`
  - `sdr_core::db::open_connection(db_path: &Path) -> anyhow::Result<rusqlite::Connection>`
  - `sdr_core::models::{Modulation, SubChannelConfig, PresetChannel, ActiveChannelSlot, RadioConfig, SystemSettings, WaterfallSettings, TransmissionRecord}`

- [ ] **Step 1: Write the failing DB & migration tests**

Create `crates/sdr-core/tests/db_migrations.rs` asserting:
- `test_fresh_init_seeds_admin_12345_and_defaults`: initializes a temp DB, verifies `users` has `admin` whose hash verifies `"12345"` via `bcrypt::verify`, `radio_config (id=1)` has `118_200_000`, `system_settings (id=1)` has `waterfall_fft_size == 16384` and `waterfall_compression == "zstd"`, and `active_channels` has slot `0` seeded from `radio_config`.
- `test_upgrade_v1_database_preserves_data_and_bcrypt`: creates a raw SQLite DB with only the v1 schema (`users` with a `$2b$12$` hash, `presets` without `frequencies_json`, `system_settings` without `waterfall_*`, and `transmissions` with `is_starred = 1`), runs `init_db`, and asserts existing rows remain intact, `presets.frequencies_json` & `system_settings.waterfall_*` columns exist, `active_channels` slot `0` is seeded from `radio_config`, and `is_starred == 1` rows are untouched.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sdr-core --test db_migrations`
Expected: FAIL because Cargo workspace and `sdr-core` crate do not exist yet.

- [ ] **Step 3: Scaffold Cargo workspace and implement `config.rs`, `models.rs`, and `db/mod.rs`**

- `Cargo.toml`: workspace members `crates/sdr-core`, `crates/sdr-server`.
- `crates/sdr-core/Cargo.toml`: `rusqlite` (`features = ["bundled"]`), `serde`, `serde_json`, `bcrypt`, `chrono`, `chrono-tz`, `dotenvy`, `thiserror`, `anyhow`, `rustfft`, `num-complex`, `zstd`, `hound`, `flacenc`.
- `config.rs`: reads `.env` (via `dotenvy::dotenv().ok()`) and env vars matching v1 (`SDR_STORAGE_DIR`, `SDR_DB_PATH`, `JWT_SECRET`, `JWT_EXPIRATION_HOURS`, `JWT_REMEMBER_EXPIRATION_DAYS`, `DEFAULT_ADMIN_USERNAME` default `"admin"`, `DEFAULT_ADMIN_PASSWORD` default `"12345"`, `DEFAULT_FREQUENCY_HZ` `118200000`, `DEFAULT_MODULATION` `"AM"`, `DEFAULT_SQUELCH_THRESHOLD` `-42.0`, `DEFAULT_RF_GAIN` `38.6`, `DEFAULT_SAMPLE_RATE` `2048000`, etc.).
- `db/mod.rs`: executes `PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;`, creates v1 tables + `active_channels`, runs `PRAGMA table_info(...)` + `ALTER TABLE` idempotently for `presets.frequencies_json` and `system_settings.waterfall_*` columns, and seeds defaults if absent.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sdr-core --test db_migrations`
Expected: PASS (2 tests passed).

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml crates/
git commit -m "feat(core): scaffold Rust workspace, config, models, and idempotent SQLite migrations"
```

---

### Task 2: Channel RF/Bandwidth Validation & DC-Spike-Safe Tuner Placement

**Files:**
- Create: `crates/sdr-core/src/dsp/mod.rs`
- Create: `crates/sdr-core/src/dsp/planner.rs`
- Modify: `crates/sdr-core/src/lib.rs`
- Test: `crates/sdr-core/tests/channel_planner.rs`

**Interfaces:**
- Consumes: `sdr_core::models::{Modulation, SubChannelConfig}`
- Produces:
  - `sdr_core::dsp::planner::MAX_ACTIVE_CHANNELS: usize = 3`
  - `sdr_core::dsp::planner::usable_bandwidth_hz(sample_rate: u32) -> u64`
  - `sdr_core::dsp::planner::modulation_bandwidth_hz(modulation: Modulation) -> u64` (`AM` `10_000`, `NFM` `25_000`, `WFM` `180_000`, `USB` `6_000`, `LSB` `6_000`)
  - `sdr_core::dsp::planner::validate_channel_group(freqs: &[SubChannelConfig], category: &str, sample_rate: u32) -> Result<(), ValidationError>`
  - `sdr_core::dsp::planner::compute_tuner_center(freqs: &[SubChannelConfig], sample_rate: u32) -> Result<u64, ValidationError>`

- [ ] **Step 1: Write the failing planner & validation tests**

Create `crates/sdr-core/tests/channel_planner.rs` asserting:
- `test_three_channel_uhf_434_fits_and_avoids_dc_spike`: passing `[434_650_000, 434_750_000, 434_850_000]` (`NFM`) at `sample_rate = 2_048_000` validates OK, and `compute_tuner_center` returns a `tuner_center_hz` where every frequency has `|f_i - tuner_center_hz| > 15_000` (specifically avoiding `434_750_000`!) and all edges `[f_i - bw/2, f_i + bw/2]` fit inside `[center - usable_bw/2, center + usable_bw/2]`.
- `test_rejects_more_than_three_channels_or_exceeding_usable_bandwidth`: 4 channels fail; `[434_000_000, 436_000_000]` at `2_048_000` (`usable_bw = 1_740_800`) fails; shrinking `sample_rate` to `250_000` causes `[434_650_000, 434_950_000]` to fail.
- `test_frequency_category_parity`: `> 450_000_000` rejected; `Airband` allows `108..=137 MHz` and rejects `145 MHz`; `Ham` allows `144..=148` and `420..=450 MHz` and rejects `118.2 MHz`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sdr-core --test channel_planner`
Expected: FAIL (`planner` module missing).

- [ ] **Step 3: Implement `dsp/planner.rs`**

Implement `usable_bandwidth_hz(sr) = (sr as f64 * 0.85) as u64`, RF/category validation, span validation (`E_max - E_min <= usable_bw`), and candidate DC-spike-safe center search starting from midpoint `c0 = (E_min + E_max)/2` across offsets `[0, 50_000, -50_000, 100_000, -100_000, 250_000, -250_000, 400_000, -400_000]`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sdr-core --test channel_planner`
Expected: PASS (3 tests passed).

- [ ] **Step 5: Commit**

```bash
git add crates/sdr-core/src/dsp/ crates/sdr-core/src/lib.rs crates/sdr-core/tests/channel_planner.rs
git commit -m "feat(dsp): add multi-frequency channel validation and DC-safe tuner planner"
```

---

### Task 3: IQ Conversion, Hann + `rustfft` Waterfall Processor & `zstd` Binary Frames

**Files:**
- Create: `crates/sdr-core/src/dsp/iq.rs`
- Create: `crates/sdr-core/src/dsp/fft.rs`
- Modify: `crates/sdr-core/src/dsp/mod.rs`
- Test: `crates/sdr-core/tests/waterfall_fft.rs`

**Interfaces:**
- Produces:
  - `sdr_core::dsp::iq::u8_iq_to_complex(bytes: &[u8], out: &mut Vec<Complex<f32>>)`
  - `sdr_core::dsp::iq::NcoMixer::mix_inplace(&mut self, samples: &mut [Complex<f32>], offset_hz: f64, sample_rate: f64)`
  - `sdr_core::dsp::fft::WaterfallProcessor::new(fft_size: usize, output_bins: usize, brightness_offset_db: i32, use_zstd: bool) -> Self`
  - `sdr_core::dsp::fft::WaterfallProcessor::reconfigure(&mut self, fft_size: usize, output_bins: usize, brightness_offset_db: i32, use_zstd: bool)`
  - `sdr_core::dsp::fft::WaterfallProcessor::process_block(&mut self, iq: &[Complex<f32>], center_freq_hz: u64, sample_rate: u32) -> Option<Vec<u8>>` (returns full `0x02` binary WebSocket frame: tag `0x02` + `center_freq_hz: u64 LE` + `sample_rate: u32 LE` + `min_db: f32 LE` + `max_db: f32 LE` + `bins_count: u16 LE` + `compression: u8` + payload)

- [ ] **Step 1: Write the failing waterfall FFT tests**

Create `crates/sdr-core/tests/waterfall_fft.rs` asserting:
- `test_synthetic_iq_tone_peaks_at_expected_waterfall_bin`: generate 32,768 `u8` IQ samples at `Fs = 2_048_000` containing a complex tone at `+250_000 Hz`, run `WaterfallProcessor::new(4096, 1024, 0, true)`, parse the `0x02` header, decompress `zstd` payload (`compression == 1`), and verify the maximum bin index corresponds to `center + 250_000 Hz` within `±2` bins.
- `test_brightness_offset_and_uncompressed_mode`: verify `compression == 0` when `use_zstd = false` (payload len == `output_bins`) and `+10` dB brightness offset raises quiet noise bins cleanly without overflowing `u8`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sdr-core --test waterfall_fft`
Expected: FAIL (`iq`/`fft` modules missing).

- [ ] **Step 3: Implement `dsp/iq.rs` and `dsp/fft.rs`**

Convert `(b - 127.5) / 127.5`, remove block DC mean, apply precomputed Hann window + `rustfft::FftPlanner`, FFT-shift bins `[Fs/2..N, 0..Fs/2]`, compute power `20*log10(mag / (fft_size * 0.5))` + `brightness_offset_db`, downsample via bin-max to `output_bins` (`512|1024|2048`), quantize `[-110.0, -10.0] -> 0..255`, optionally `zstd::encode_all`, and serialize the `0x02` frame header.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sdr-core --test waterfall_fft`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sdr-core/src/dsp/iq.rs crates/sdr-core/src/dsp/fft.rs crates/sdr-core/src/dsp/mod.rs crates/sdr-core/tests/waterfall_fft.rs
git commit -m "feat(dsp): implement IQ conversion, rustfft waterfall PSD, and zstd framing"
```

---

### Task 4: Multi-Channel DDC, Demodulators (`AM`/`NFM`/`WFM`/`USB`/`LSB`), Voice Filter & Hybrid Squelch

**Files:**
- Create: `crates/sdr-core/src/dsp/demod.rs`
- Create: `crates/sdr-core/src/dsp/filter.rs`
- Create: `crates/sdr-core/src/dsp/ring_buffer.rs`
- Create: `crates/sdr-core/src/dsp/squelch.rs`
- Create: `crates/sdr-core/src/dsp/pipeline.rs`
- Modify: `crates/sdr-core/src/dsp/mod.rs`
- Test: `crates/sdr-core/tests/multi_channel_dsp.rs`

**Interfaces:**
- Consumes: `sdr_core::dsp::iq::NcoMixer`, `sdr_core::models::{ActiveChannelSlot, Modulation, SystemSettings}`
- Produces:
  - `sdr_core::dsp::filter::VoiceBandpassFilter` (300–3200 Hz biquad cascade at 24 kHz)
  - `sdr_core::dsp::ring_buffer::AudioRingBuffer`
  - `sdr_core::dsp::squelch::{SquelchState, SquelchEvaluator}`
  - `sdr_core::dsp::pipeline::{CompletedTransmission, ChannelTelemetry, MultiChannelDsp}`:
    - `MultiChannelDsp::new(tuner_center_hz: u64, sample_rate: u32, slots: Vec<ActiveChannelSlot>, settings: &SystemSettings)`
    - `MultiChannelDsp::process_iq_block(&mut self, iq: &[Complex<f32>], now: DateTime<Utc>) -> (Vec<ChannelTelemetry>, Option<(u8, Vec<i16>)>, Vec<CompletedTransmission>)`
    - `MultiChannelDsp::update_squelch(&mut self, slot: u8, threshold_dbfs: f32)`
    - `MultiChannelDsp::flush_all(&mut self, now: DateTime<Utc>) -> Vec<CompletedTransmission>`

- [ ] **Step 1: Write the failing multi-channel DSP tests**

Create `crates/sdr-core/tests/multi_channel_dsp.rs` asserting:
- `test_three_simultaneous_nfm_channels_record_independently`: synthesize a `2.048 MSPS` IQ stream centered at `434_700_000 Hz` containing active FM-modulated 1 kHz tone carriers at `434_650_000` (slot 0) and `434_850_000` (slot 2) while `434_750_000` (slot 1) is silent noise. Feed 600 ms of signal followed by 1.2 s of noise (with `hang_time_ms = 300`, `min_speech_duration_ms = 200`), then assert `CompletedTransmission` events are emitted for slots 0 and 2 (with exact `frequency_hz` and `modulation = NFM`) and zero false triggers for slot 1.
- `test_hybrid_squelch_metric_am_vox_vs_nfm_rf`: assert `NFM` evaluates `squelch_metric_dbfs == rf_rssi_dbfs` (stays `CLOSED` on unmodulated noise, opens on carrier), while `AM` evaluates post-demod voice-bandpass RMS (`squelch_metric_dbfs` stays low on an unmodulated carrier and opens when 1 kHz AM modulation is applied).
- `test_flush_all_on_eof_saves_active_transmission_or_drops_short_clip`: assert `flush_all` emits completed transmissions exceeding `min_speech_duration_ms` and discards sub-minimum bursts.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sdr-core --test multi_channel_dsp`
Expected: FAIL (`demod`, `filter`, `squelch`, `pipeline` missing).

- [ ] **Step 3: Implement `demod.rs`, `filter.rs`, `ring_buffer.rs`, `squelch.rs`, and `pipeline.rs`**

- `demod.rs`: Two-stage windowed-sinc / boxcar CIC + FIR decimation from `sample_rate` down to channel intermediate IQ (`48 kHz` for `AM`/`NFM`/`USB`/`LSB`, `192 kHz` for `WFM`), then demodulation (`AM` envelope with DC removal + AGC, `NFM`/`WFM` polar phase-difference discriminator `arg(s[n] * conj(s[n-1]))` + de-emphasis, `USB`/`LSB` analytic Hilbert/Weaver sideband shift) resampled cleanly to `24_000 Hz` `i16`.
- `filter.rs`: 300–3200 Hz Butterworth bandpass cascade (bypassed on `WFM`).
- `squelch.rs`: `CLOSED` / `OPEN` / `CLOSING` FSM with `AudioRingBuffer` pre-roll, `hang_time_ms`, `max_transmission_sec`, and squelch-tail suppression trimming trailing silence.
- `pipeline.rs`: Manages `1..3` `ChannelPipeline` instances concurrently, produces `ChannelTelemetry` (`rf_rssi_dbfs`, `squelch_metric_dbfs`, `squelch_open`, `recording`, `state`) and the focused slot's `24 kHz` PCM buffer.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sdr-core --test multi_channel_dsp`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sdr-core/src/dsp/ crates/sdr-core/tests/multi_channel_dsp.rs
git commit -m "feat(dsp): add parallel 1-3 channel DDC, demodulators, bandpass filter, and hybrid squelch"
```

---

### Task 5: Pure-Rust Audio Writer (WAV/FLAC + Optional `ffmpeg`) & Star-Protected Retention

**Files:**
- Create: `crates/sdr-core/src/utils/mod.rs`
- Create: `crates/sdr-core/src/utils/timezone.rs`
- Create: `crates/sdr-core/src/storage/mod.rs`
- Create: `crates/sdr-core/src/storage/audio_writer.rs`
- Create: `crates/sdr-core/src/storage/retention.rs`
- Modify: `crates/sdr-core/src/lib.rs`
- Test: `crates/sdr-core/tests/storage_retention.rs`

**Interfaces:**
- Consumes: `sdr_core::dsp::pipeline::CompletedTransmission`, `sdr_core::db::open_connection`
- Produces:
  - `sdr_core::utils::timezone::resolve_timezone(cfg_tz: &str) -> chrono_tz::Tz`
  - `sdr_core::storage::audio_writer::save_transmission(conn: &Connection, storage_dir: &Path, tx: &CompletedTransmission, audio_format: &str, ffmpeg_bin: Option<&Path>) -> anyhow::Result<TransmissionRecord>`
  - `sdr_core::storage::retention::run_retention_purge(conn: &Connection, storage_dir: &Path, retention_days: i64, max_disk_usage_percent: u8) -> anyhow::Result<PurgeSummary>`

- [ ] **Step 1: Write the failing storage & retention tests**

Create `crates/sdr-core/tests/storage_retention.rs` asserting:
- `test_save_wav_and_flac_pure_rust_with_peak_normalization`: saves a synthetic PCM transmission in `"wav"` and `"flac"`, confirms files exist under `<storage_dir>/recordings/<YYYY-MM-DD>/ch_<freq>_<YYYYMMDD_HHMMSS>.<ext>`, peak amplitude normalized, and DB rows inserted.
- `test_missing_ffmpeg_falls_back_to_wav`: calls `save_transmission(..., "opus", None)` (simulating missing `ffmpeg`) and asserts it succeeds, writes a `.wav` file, and stores the `.wav` path in `transmissions`.
- `test_retention_never_deletes_starred_recordings`: inserts an expired unstarred row (`is_starred = 0`, 30 days old) and an expired starred row (`is_starred = 1`, 30 days old), runs `run_retention_purge(..., 14, 90)`, and asserts the unstarred file/row is deleted while the starred file/row remains intact.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sdr-core --test storage_retention`
Expected: FAIL (`storage`/`utils` modules missing).

- [ ] **Step 3: Implement `timezone.rs`, `audio_writer.rs`, and `retention.rs`**

Use `hound` for `.wav`, `flacenc` for pure-Rust `.flac`, and `std::process::Command` for optional `ffmpeg` `.opus`/`.mp3` conversion (falling back to `.wav` if `ffmpeg_bin` is `None` or fails). Implement `run_retention_purge` querying `is_starred = 0` only for both age cutoff and FIFO disk quota eviction.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sdr-core --test storage_retention`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sdr-core/src/utils/ crates/sdr-core/src/storage/ crates/sdr-core/src/lib.rs crates/sdr-core/tests/storage_retention.rs
git commit -m "feat(storage): add pure-Rust WAV/FLAC writer, ffmpeg fallback, timezone paths, and star-safe retention"
```

---

### Task 6: Axum Server, JWT Auth (`admin`/`12345`) & REST API Routes

**Files:**
- Modify: `crates/sdr-server/Cargo.toml`
- Create: `crates/sdr-server/src/state.rs`
- Create: `crates/sdr-server/src/auth.rs`
- Create: `crates/sdr-server/src/routes/mod.rs`
- Create: `crates/sdr-server/src/routes/auth.rs`
- Create: `crates/sdr-server/src/routes/radio.rs`
- Create: `crates/sdr-server/src/routes/recordings.rs`
- Create: `crates/sdr-server/src/routes/system.rs`
- Create: `crates/sdr-server/src/app.rs`
- Modify: `crates/sdr-server/src/main.rs`
- Test: `crates/sdr-server/tests/rest_api.rs`

**Interfaces:**
- Consumes: `sdr_core::{config::AppConfig, db::*, dsp::planner::*, models::*, utils::timezone::*}`
- Produces:
  - `sdr_server::app::build_router(state: AppState) -> axum::Router`
  - Endpoints: `/api/health`, `/api/auth/{login,me,logout,change-password}`, `/api/radio/{devices,status,auto-squelch,restart,tune,activate-channel/{id},channels,focus,dongle-config,presets}`, `/api/recordings/{timeline,active-dates,,{id}/audio,{id}/star,{id}/notes,{id}}`, `/api/system/{stats,time,settings}`

- [ ] **Step 1: Write the failing REST API integration tests**

Create `crates/sdr-server/tests/rest_api.rs` using `tower::ServiceExt::oneshot` against an isolated temp SQLite DB (`test_mode = true`) asserting:
- `test_login_admin_12345_and_token_revocation`: `POST /api/auth/login` with `admin`/`12345` returns `200` + JWT (`remember_me: true` gives 30d `exp`), `/api/auth/me` succeeds, `POST /api/auth/logout` revokes token so subsequent `/api/auth/me` returns `401`.
- `test_preset_multi_freq_crud_and_activate_channel`: creates a 3-freq preset (`434.650 / 434.750 / 434.850 MHz`), verifies out-of-span preset (`118.200 + 434.650`) returns `400`, activates the 3-freq preset via `POST /api/radio/activate-channel/{id}`, verifies `active_channels` has 3 rows and `POST /api/radio/focus` switches `focused_slot`.
- `test_recordings_range_206_416_and_api_404_guard`: serves a test WAV file with `Range: bytes=0-99` (`206 Partial Content`, exact `Content-Range`) and `Range: bytes=999999-` (`416`), toggles star & notes, and checks `GET /api/nonexistent` returns `404` JSON.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sdr-server --test rest_api`
Expected: FAIL (`app`, `auth`, `routes` missing).

- [ ] **Step 3: Implement `state.rs`, `auth.rs`, `routes/*.rs`, `app.rs`, and `main.rs`**

- `crates/sdr-server/Cargo.toml`: `axum` (with `ws`), `tokio` (full), `tower-http` (`cors`), `jsonwebtoken`, `bcrypt`, `rust-embed`, `mime_guess`, `clap`, `tracing`, `tracing-subscriber`, `nix` (for `USBDEVFS_RESET` ioctl on Linux), `sdr-core`.
- Implement `--reset-password` CLI flag in `main.rs` (resets `admin` password to `12345` or env `DEFAULT_ADMIN_PASSWORD` and exits cleanly).
- Ensure `recordings.rs` supports `GET /api/recordings` filters (`date`, `frequency_hz`, `starred`, `q`), `timeline`, `active-dates`, `Range` `206`/`416` streaming, `?download=true` `Content-Disposition`, `star`, `notes`, and `DELETE`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sdr-server --test rest_api`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sdr-server/
git commit -m "feat(server): implement Axum REST API, JWT auth, multi-freq channels, and Range 206 audio streaming"
```

---

### Task 7: RTL-SDR Subprocess Ingest, WebSocket `/ws/live` & `rust-embed` Static UI

**Files:**
- Create: `crates/sdr-server/src/ingest/mod.rs`
- Create: `crates/sdr-server/src/ingest/rtlsdr.rs`
- Create: `crates/sdr-server/src/ws/mod.rs`
- Create: `crates/sdr-server/src/ws/live.rs`
- Create: `crates/sdr-server/src/static_ui.rs`
- Create: `crates/sdr-server/src/retention_worker.rs`
- Modify: `crates/sdr-server/src/app.rs`
- Modify: `crates/sdr-server/src/state.rs`
- Modify: `crates/sdr-server/src/main.rs`
- Test: `crates/sdr-server/tests/ingest_and_ws.rs`

**Interfaces:**
- Consumes: `sdr_core::dsp::{fft::WaterfallProcessor, pipeline::MultiChannelDsp}`, `sdr_core::storage::{audio_writer::save_transmission, retention::run_retention_purge}`, `sdr_server::auth::decode_token`
- Produces:
  - `sdr_server::ingest::rtlsdr::{IngestEngine, IqSource}` (trait/mockable IQ reader for tests + real `rtl_sdr` / `rtl_test` / `rtl_biast` implementation)
  - `sdr_server::ws::live::ws_handler` mounted at `/ws/live` and `/live`
  - `sdr_server::static_ui::static_handler` serving embedded `frontend/dist` with `/api/*` and `/ws/*` `404` guard

- [ ] **Step 1: Write the failing ingest & WebSocket tests**

Create `crates/sdr-server/tests/ingest_and_ws.rs` asserting:
- `test_iq_source_eof_flushes_open_recording_and_marks_offline`: injects a mock `IqSource` emitting 500 ms of 3-channel synthetic IQ signal followed by EOF, runs `IngestEngine` single cycle, and asserts `transmissions` row is saved to SQLite and `hardware_connected` becomes `false` without panicking.
- `test_ws_live_auth_telemetry_audio_and_waterfall_frames`: connects a real `tokio-tungstenite` / Axum test WebSocket to `/ws/live`, sends `auth`, `set_unsquelched`, and `set_waterfall`, and verifies telemetry JSON (`channels` array + `tuner_center_hz`), binary `0x01` audio frame, and binary `0x02` waterfall frame arrive cleanly; also verifies `/ws/unknown` returns `404`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sdr-server --test ingest_and_ws`
Expected: FAIL (`ingest`, `ws`, `static_ui` missing).

- [ ] **Step 3: Implement `rtlsdr.rs`, `ws/live.rs`, `static_ui.rs`, and `retention_worker.rs`**

- `rtlsdr.rs`: spawns `rtl_sdr` via `tokio::process::Command`, reads ~50 ms IQ chunks, drives `WaterfallProcessor` + `MultiChannelDsp` on a dedicated blocking/worker task, handles dynamic updates (`squelch_threshold`, `focused_slot`, `waterfall_*`, `recording_*`) via a command channel, respawns `rtl_sdr` on `tuner_center_hz`/RF hardware changes, writes rotating `storage/logs/dongle.log`, and performs `USBDEVFS_RESET` + 1.5 s reconnect loop on disconnect.
- `static_ui.rs`: uses `#[derive(RustEmbed)] #[folder = "../../frontend/dist"]`; returns `404` for `/api/*` and `/ws/*`, serves exact asset with `mime_guess`, or falls back to `index.html`. Ensure `frontend/dist` placeholder exists or create via `npm run build` before `cargo test`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sdr-server --test ingest_and_ws`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sdr-server/
git commit -m "feat(server): add RTL-SDR IQ ingest engine, /ws/live streaming, retention worker, and rust-embed SPA"
```

---

### Task 8: Frontend Dual-Theme Tokens (Night & Light Mode), Contexts & Dahua LoginView

**Files:**
- Modify: `frontend/src/index.css`
- Modify: `frontend/tailwind.config.js`
- Modify: `frontend/src/context/ThemeContext.tsx`
- Modify: `frontend/src/context/UiSettingsContext.tsx`
- Modify: `frontend/src/context/AuthContext.tsx`
- Modify: `frontend/src/components/LoginView.tsx`
- Modify: `frontend/src/setupTests.ts`
- Test: `frontend/src/__tests__/ThemeAndLogin.test.tsx`

**Interfaces:**
- Produces:
  - `ThemeContext` (`theme: 'dark' | 'light'`, `toggleTheme`, `setTheme`) applying `dark` / `light` CSS variable palettes
  - `UiSettingsContext` (`waterfallColormap`, `waterfallMinDb`, `waterfallMaxDb`, `waterfallAutoRange`, `waterfallBrightness`, `waterfallContrast`, `waterfallZoom`, `waterfallFps`, `defaultVolume`, `continuousPlayback`)
  - `LoginView` (Dahua/Hikvision dark/light login card, empty `username` & `password` inputs by default, `Remember me` checkbox, zero auto-fill)

- [ ] **Step 1: Write the failing Night/Light theme & LoginView tests**

Create `frontend/src/__tests__/ThemeAndLogin.test.tsx` asserting:
- `ThemeProvider` defaults to Night Mode (`dark` class on `document.documentElement`), `toggleTheme()` switches to Light Mode (`light`) and persists to `localStorage`.
- `LoginView` renders empty `username` and `password` inputs (no pre-filled `"admin"` or `"12345"`), validates non-empty fields, and submits `(username, password, rememberMe)` to `onLogin`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd frontend && npm test -- src/__tests__/ThemeAndLogin.test.tsx`
Expected: FAIL against updated Dahua theme classes / `UiSettingsContext` waterfall fields.

- [ ] **Step 3: Implement CSS tokens, Contexts, and redesigned `LoginView.tsx`**

Define CSS-variable tokens in `index.css` (`--nvr-bg`, `--nvr-surface`, `--nvr-elevated`, `--nvr-border`, `--nvr-text`, `--nvr-muted`, `--nvr-accent`, `--nvr-rec`, `--nvr-ok`, `--nvr-warn`) for both `:root` (Night Mode `#0b0f14` / `#121820` / `#18202b` / `#263242`) and `:root.light` (Light Mode `#f1f5f9` / `#ffffff` / `#e2e8f0` / `#cbd5e1`). Map them cleanly in `tailwind.config.js` and update `ThemeContext`, `UiSettingsContext`, and `LoginView`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd frontend && npm test -- src/__tests__/ThemeAndLogin.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add frontend/src/index.css frontend/tailwind.config.js frontend/src/context/ frontend/src/components/LoginView.tsx frontend/src/__tests__/ThemeAndLogin.test.tsx
git commit -m "feat(ui): implement Night/Light Dahua NVR design tokens, settings context, and LoginView"
```

---

### Task 9: TopBar, Channel Directory (1–3 Freq), Display-Only Waterfall & S-Meter

**Files:**
- Create: `frontend/src/components/WaterfallMonitor.tsx`
- Create: `frontend/src/components/ChannelSidebar.tsx`
- Modify: `frontend/src/components/TopBar.tsx`
- Modify: `frontend/src/components/SMeterBar.tsx`
- Test: `frontend/src/__tests__/WaterfallAndChannels.test.tsx`

**Interfaces:**
- Consumes: `ThemeContext`, `UiSettingsContext`, telemetry `channels[]` and binary `0x02` waterfall frame decoder
- Produces:
  - `WaterfallMonitor`: HTML5 Canvas waterfall renderer with 7 NovaSDR colormaps (`turbo`, `inferno`, `plasma`, `viridis`, `classic`, `phosphor`, `grayscale`), `Auto Range`, `Min/Max dB`, `Brightness`, `Contrast`, visual `Zoom` (`1x–16x`) + pan, `FPS`, labeled `CH1..CH3` passband brackets, **strictly display-only** (clicking canvas never fires tuning)
  - `ChannelSidebar`: grouped Channel list (clicking a Channel invokes `onActivateChannel(presetId)`), Active Sub-Channel `CH1..CH3` focus strip (`onFocusSlot(slot)`), and focused RF/Squelch/Audio controls
  - `TopBar`: Dahua/Hikvision status header with active Channel pill, `REC` indicator, hardware LED, CPU/RAM/Disk, clock, **Night/Light mode quick toggle**, Settings gear button, and icon-only User/Logout button
  - `SMeterBar`: plots `squelch_metric_dbfs` bar with aligned `squelch_threshold` marker + `rf_rssi_dbfs` numeric readout

- [ ] **Step 1: Write the failing Waterfall & ChannelSidebar tests**

Create `frontend/src/__tests__/WaterfallAndChannels.test.tsx` asserting:
- `test_waterfall_is_strictly_display_only`: renders `WaterfallMonitor`, clicks and drags across the `<canvas>`, and asserts no tune/frequency-change callback is invoked while visual pan/zoom works.
- `test_channel_click_activates_multi_frequency_channel_and_subchannel_focus`: clicks a 3-freq Channel item (`UHF Ops`) and asserts `onActivateChannel` is called; renders `CH1..CH3` active sub-channels and clicking `CH2` invokes `onFocusSlot(1)`.
- `test_topbar_theme_toggle_switches_night_and_light_mode`: clicks the TopBar theme toggle button and verifies theme flips between `dark` and `light`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd frontend && npm test -- src/__tests__/WaterfallAndChannels.test.tsx`
Expected: FAIL (`WaterfallMonitor`, `ChannelSidebar` missing).

- [ ] **Step 3: Implement `WaterfallMonitor.tsx`, `ChannelSidebar.tsx`, `TopBar.tsx`, and `SMeterBar.tsx`**

Build pure TypeScript colormap LUT generator (`src/utils/colormaps.ts` if helpful) + binary `0x02` header + `zstd` decompression (using `fzstd` browser package or uncompressed/lightweight JS decoder — add `fzstd` to `frontend/package.json` for fast pure-JS `zstd` decompression in browser!). Ensure Canvas overlays use theme-aware ruler/label colors.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd frontend && npm test -- src/__tests__/WaterfallAndChannels.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add frontend/package.json frontend/package-lock.json frontend/src/
git commit -m "feat(ui): build Dahua TopBar, ChannelSidebar (1-3 freq), S-Meter, and display-only NovaSDR waterfall"
```

---

### Task 10: 24h NVR Timeline, Playback Deck, Archive Call Log, 7-Tab SettingsModal & DashboardLayout

**Files:**
- Modify: `frontend/src/components/TimelineScrubber.tsx`
- Modify: `frontend/src/components/PlaybackControls.tsx`
- Modify: `frontend/src/components/CallLogPanel.tsx`
- Modify: `frontend/src/components/HistoryDatePicker.tsx`
- Modify: `frontend/src/components/SettingsModal.tsx`
- Modify: `frontend/src/components/DashboardLayout.tsx`
- Modify: `frontend/src/components/NoDeviceModal.tsx`
- Modify: `frontend/src/App.tsx`
- Test: `frontend/src/__tests__/SettingsAndDashboard.test.tsx`

**Interfaces:**
- Consumes: `ChannelSidebar`, `WaterfallMonitor`, `TopBar`, `SMeterBar`, `WebAudioPlayer`, `ThemeContext`, `UiSettingsContext`, `AuthContext`
- Produces: Complete Dahua/Hikvision 3-column Single-Screen Control Room `DashboardLayout` + 7-tab `SettingsModal` (`dongle`, `channels`, `waterfall`, `recording`, `storage`, `password`, `interface`)

- [ ] **Step 1: Write the failing Settings & Dashboard tests**

Create `frontend/src/__tests__/SettingsAndDashboard.test.tsx` asserting:
- `test_settings_modal_has_all_7_tabs_and_validates_3_freq_channel`: opens `SettingsModal`, verifies all 7 tabs exist (`Dongle`, `Channels`, `Waterfall`, `Recording`, `Storage`, `Password`, `Interface`), creates a 3-freq channel (`434.650 / 434.750 / 434.850`), and verifies saving `[118.200, 434.650]` shows the RTL-SDR bandwidth-span error and blocks submit.
- `test_settings_interface_tab_switches_night_and_light_mode`: switches theme via `Interface` tab and confirms `ThemeContext` updates.
- `test_dashboard_renders_single_screen_control_room_and_handles_ws_binary`: mounts `DashboardLayout` with mocked `fetch` + `WebSocket`, verifies all 3 columns (`ChannelSidebar`, `WaterfallMonitor` + `TimelineScrubber`, `HistoryDatePicker` + `CallLogPanel`) render simultaneously without hidden mobile tabs.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd frontend && npm test -- src/__tests__/SettingsAndDashboard.test.tsx`
Expected: FAIL against old SettingsModal / LiveSpectrumVisualizer references.

- [ ] **Step 3: Implement updated Timeline, Playback, CallLog, 7-tab `SettingsModal.tsx`, and `DashboardLayout.tsx`**

Remove legacy `LiveSpectrumVisualizer.tsx` / `RadioTuningPanel.tsx` / `DongleConfigModal.tsx` references once replaced cleanly by `WaterfallMonitor`, `ChannelSidebar`, and `SettingsModal` (keeping `WebAudioPlayer.ts` updated to consume `0x01` + `slot: u8` + `i16` PCM binary frames).

- [ ] **Step 4: Run full frontend test suite & production build**

Run: `cd frontend && npm test -- --run && npm run build`
Expected: All Vitest tests PASS, `tsc` compiles with 0 errors, `frontend/dist` produced.

- [ ] **Step 5: Commit**

```bash
git add frontend/
git commit -m "feat(ui): complete Dahua/Hikvision single-screen dashboard, 7-tab settings, and timeline playback"
```

---

### Task 11: Legacy Cleanup, Multi-Stage `Dockerfile`, Release Scripts, CI Workflows & End-to-End Verification

**Files:**
- Delete: `backend/`, `tests/`, `pytest.ini`, `requirements.txt`, `supabase.md`
- Modify: `.gitignore`, `.dockerignore`, `Dockerfile`, `docker-compose.yml`, `scripts/start.sh`, `scripts/build-release.sh`, `.github/workflows/docker-publish.yml`, `.github/workflows/release.yml`, `README.md`, `AGENTS.md`

- [ ] **Step 1: Remove obsolete v1 files & update build/CI/docs**

- Delete legacy Python & v1-design files: `backend/`, `tests/`, `pytest.ini`, `requirements.txt`, `supabase.md`.
- Update `.gitignore` (add `/target/`, remove `__pycache__/`, `*.pyc`, `.venv`, `venv/`, `.pytest_cache/`) and `.dockerignore` (exclude `target/`, `.worktrees/`, `.superpowers/`).
- `Dockerfile`: Stage 1 (`node:20-slim`) builds `frontend/dist`; Stage 2 (`rust:1-bookworm`) runs `cargo build --release` (embedding `frontend/dist`); Stage 3 (`debian:bookworm-slim`) installs `rtl-sdr`, `ffmpeg`, `tzdata`, `ca-certificates`, `usbutils`, copies single binary `sdr-recorder`, exposes `8000`, healthchecks `/api/health`.
- `scripts/start.sh`: builds frontend if missing, runs `cargo run --release` or `./target/release/sdr-recorder` (zero Python/venv checks).
- `.github/workflows/release.yml` & `docker-publish.yml`: run frontend tests + `cargo test --workspace` + build standalone Linux release binary archives.
- Update `README.md` and `AGENTS.md` to reflect the Rust workspace, multi-freq channels, waterfall settings, single-binary installation, and Dahua/Hikvision WebUI conventions.

- [ ] **Step 2: Run full end-to-end verification (Rust + Frontend + Binary smoke test)**

Run:
1. `cd frontend && npm test -- --run && npm run build`
2. `cargo test --workspace`
3. `cargo build --release`
4. Smoke-test binary startup against a temp storage dir (`SDR_STORAGE_DIR=/tmp/sdr-smoke ./target/release/sdr-recorder --port 18080 &`), curl `http://127.0.0.1:18080/api/health` (`200 OK`), curl `http://127.0.0.1:18080/` (`200` HTML), curl `http://127.0.0.1:18080/api/missing` (`404`), then kill smoke process.

Expected: All unit/integration tests pass, release binary compiles cleanly, and embedded UI + API + 404 guard verify on the live single binary.

- [ ] **Step 3: Commit**

```bash
git add -A
git commit -m "chore(build): remove legacy v1 files and finalize Rust NVR v2 build, CI, and docs"
```
