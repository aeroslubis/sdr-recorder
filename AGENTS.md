# AGENTS.md

Operational guide for AI agents and developers working in `sdr-recorder` (SDR-Recorder NVR v2).

> **Scope note:** Keep this document synchronized whenever crate structure, commands, APIs, or architectural conventions change.

---

## 1. Tech Stack & Architecture

**SDR-Recorder NVR v2** is a single-binary 24/7 wideband radio monitoring and archiving platform modeled after Dahua/Hikvision CCTV NVR systems:

- **Backend (Rust Workspace):**
  - `crates/sdr-core`: Domain models (`models.rs`), env configuration (`config.rs`), bundled SQLite (`rusqlite` with `bundled` feature in `WAL` mode + idempotent migrations in `db/mod.rs`), wideband IQ & DSP (`dsp/{iq,fft,planner,filter,ring_buffer,squelch,demod,pipeline}.rs`), pure-Rust WAV/FLAC + optional `ffmpeg` (`opus`/`mp3`) persistence (`storage/audio_writer.rs`), retention engine (`storage/retention.rs`), and timezone utilities (`utils/timezone.rs`).
  - `crates/sdr-server`: Axum 0.7 HTTP/WebSocket server (`app.rs`, `routes/{auth,radio,recordings,system}.rs`, `ws/live.rs`), JWT + bcrypt authentication (`auth.rs`), RTL-SDR `rtl_sdr` IQ ingest & `rtl_test`/`rtl_biast`/`USBDEVFS_RESET` manager (`ingest/rtlsdr.rs`), hourly retention worker (`retention_worker.rs`), CLI entry point (`main.rs` producing binary `sdr-recorder`), and `rust-embed` static SPA host (`static_ui.rs`).
- **System / Media Binaries:** `rtl-sdr` (`rtl_sdr`, `rtl_test`, `rtl_biast`), `ffmpeg` (optional for `.opus`/`.mp3` encoding), `usbutils` (`lsusb`).
- **Frontend:** TypeScript (`strict: true`), React 18, Vite, Tailwind CSS (`--nvr-*` CSS-variable dual-theme tokens), Lucide React, `fzstd` (client-side waterfall decompression), Web Audio API (`AudioContext`, `BiquadFilterNode`, `GainNode`, `AnalyserNode`), HTML5 Canvas (`WaterfallMonitor`, `TimelineScrubber`).
- **Testing & Linting:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, Vitest + Testing Library (`jsdom`), `tsc --noEmit`.
- **Container & CI:** 3-stage `Dockerfile` (`node:20-slim` -> `rust:1-bookworm` -> `debian:bookworm-slim`), `docker-compose.yml`, `.github/workflows/docker-publish.yml`, `.github/workflows/release.yml`.

---

## 2. Repository Structure

```text
sdr-recorder/
├── Cargo.toml                  # Rust workspace (crates/sdr-core, crates/sdr-server), version 2.0.0
├── Cargo.lock
├── crates/
│   ├── sdr-core/
│   │   ├── Cargo.toml
│   │   ├── src/
│   │   │   ├── lib.rs
│   │   │   ├── config.rs       # AppConfig::from_env() / from_lookup()
│   │   │   ├── models.rs       # Modulation, SubChannelConfig, PresetChannel, ActiveChannelSlot, etc.
│   │   │   ├── db/mod.rs       # Bundled SQLite WAL schema, idempotent migrations, queries
│   │   │   ├── dsp/
│   │   │   │   ├── mod.rs
│   │   │   │   ├── iq.rs       # Unsigned 8-bit IQ -> Complex<f32>
│   │   │   │   ├── fft.rs      # WaterfallProcessor (rustfft + u8 quantization + zstd)
│   │   │   │   ├── planner.rs  # 1-3 sub-channel validation (0.85 * Fs) & DC-spike-safe center tuner
│   │   │   │   ├── filter.rs   # Lowpass / VoiceBandpassFilter (300-3200 Hz)
│   │   │   │   ├── ring_buffer.rs # AudioRingBuffer for pre-roll audio
│   │   │   │   ├── squelch.rs  # SquelchEvaluator (CLOSED/OPEN/CLOSING) & RSSI dBFS
│   │   │   │   ├── demod.rs    # AM / NFM / WFM / USB / LSB demodulators
│   │   │   │   └── pipeline.rs # MultiChannelDsp (1-3 parallel NCO + decimation + squelch pipelines)
│   │   │   ├── storage/
│   │   │   │   ├── mod.rs
│   │   │   │   ├── audio_writer.rs # Peak normalization, WAV/FLAC (Rust), optional ffmpeg opus/mp3, DB insert
│   │   │   │   └── retention.rs    # run_retention_purge() (age & FIFO disk quota, protects is_starred = 1)
│   │   │   └── utils/
│   │   │       ├── mod.rs
│   │   │       └── timezone.rs # chrono-tz server timezone resolution
│   │   └── tests/              # channel_planner.rs, db_migrations.rs, multi_channel_dsp.rs,
│   │                           # storage_retention.rs, waterfall_fft.rs
│   └── sdr-server/
│       ├── Cargo.toml          # Lib `sdr_server` + binary `sdr-recorder` (`[[bin]]`)
│       ├── src/
│       │   ├── lib.rs
│       │   ├── main.rs         # Clap CLI (--host, --port, --reset-password) & Tokio/Axum server
│       │   ├── app.rs          # build_router(), CORS, /api/health, /ws/live, /live, REST routers, fallback
│       │   ├── auth.rs         # JWT creation/validation/revocation, AuthenticatedUser, reset_admin_password()
│       │   ├── error.rs        # ApiError -> HTTP status & JSON error responses
│       │   ├── state.rs        # AppState, ReceiverController trait, device enumeration
│       │   ├── static_ui.rs    # rust-embed ../../frontend/dist with /api/* & /ws/* 404 guards
│       │   ├── retention_worker.rs # Hourly Tokio retention background task
│       │   ├── ingest/
│       │   │   ├── mod.rs
│       │   │   └── rtlsdr.rs   # IqSource trait, RtlSdrIqSource (`rtl_sdr`), IngestEngine, USB reconnect, dongle.log
│       │   ├── routes/
│       │   │   ├── mod.rs
│       │   │   ├── auth.rs     # /api/auth/{login,me,logout,change-password}
│       │   │   ├── radio.rs    # /api/radio/{devices,status,auto-squelch,restart,tune,activate-channel/:id,channels,focus,dongle-config,presets}
│       │   │   ├── recordings.rs # /api/recordings/{,timeline,active-dates,:id/audio,:id/star,:id/notes,:id}
│       │   │   └── system.rs   # /api/system/{stats,time,settings}
│       │   └── ws/
│       │       ├── mod.rs      # LiveBroadcastEvent, TelemetryPayload
│       │       └── live.rs     # /ws/live & /live WebSocket handler (JSON telemetry, 0x01 audio, 0x02 waterfall)
│       └── tests/              # ingest_and_ws.rs, rest_api.rs
├── frontend/
│   ├── index.html
│   ├── package.json            # Scripts: dev, build, preview, test
│   ├── tsconfig.json           # Strict TypeScript config (vitest/globals, jest-dom)
│   ├── vite.config.ts          # Dev server on :3000 proxying /api and /ws to 127.0.0.1:8000
│   ├── tailwind.config.js      # Custom `--nvr-*` CSS-variable color tokens & typography
│   └── src/
│       ├── main.tsx            # React root mount
│       ├── App.tsx             # ThemeProvider -> UiSettingsProvider -> AuthProvider -> MainApp
│       ├── index.css           # Dahua/Hikvision Night & Light mode `--nvr-*` CSS variables
│       ├── setupTests.ts       # jsdom mocks (Canvas 2D, AudioContext, HTMLMediaElement, storage)
│       ├── audio/WebAudioPlayer.ts
│       ├── context/            # AuthContext.tsx, ThemeContext.tsx, UiSettingsContext.tsx
│       ├── types/sdr.ts        # Shared TypeScript contracts for v2 API & WS frames
│       ├── utils/              # authStorage.ts, colormaps.ts, frequency.ts
│       ├── components/         # DashboardLayout, TopBar, ChannelSidebar, WaterfallMonitor,
│       │                       # TimelineScrubber, timelineUtils, PlaybackControls, CallLogPanel,
│       │                       # HistoryDatePicker, SMeterBar, SettingsModal, NoDeviceModal, LoginView
│       └── __tests__/          # Vitest component & context test suites
├── scripts/
│   ├── start.sh                # Builds frontend/dist + target/release/sdr-recorder if missing, launches binary
│   └── build-release.sh        # Builds standalone Linux release tarball + SHA256SUMS.txt
├── .github/workflows/
│   ├── docker-publish.yml      # Tests + multi-stage Docker build & push to ghcr.io
│   └── release.yml             # Frontend/Rust tests + clippy + release tarball GitHub Release
├── docs/                       # Logo asset and design specs/plans under docs/superpowers/
├── .env.example                # Environment variable template (no real secrets)
├── Dockerfile                  # 3-stage build (node:20-slim -> rust:1-bookworm -> debian:bookworm-slim)
└── docker-compose.yml          # Production compose service definition
```

Runtime data (gitignored) is written under `SDR_STORAGE_DIR` (default `./storage`):
- `storage/sdr_recorder.db` (SQLite WAL database)
- `storage/recordings/YYYY-MM-DD/ch_<freq>_<YYYYMMDD_HHMMSS>.<ext>`
- `storage/logs/dongle.log` (rotating log, 5 MB max, 3 backups)

---

## 3. Entry Points & Core Workflows

### Entry Points
- **Single binary (Axum server + embedded `frontend/dist`):** `./target/release/sdr-recorder [--host 0.0.0.0] [--port 8000] [--reset-password]` or `./scripts/start.sh`.
- **Rust development run:** `cargo run --bin sdr-recorder -- [--host 127.0.0.1] [--port 8000]`.
- **Frontend dev server:** `frontend/src/main.tsx` via `npm run dev` (port `3000`, proxies `/api` and `/ws` to `http://127.0.0.1:8000`).
- **Docker container:** `CMD ["sdr-recorder"]` (reads `SDR_HOST`, `SDR_PORT`, `SDR_STORAGE_DIR`).

### Main Runtime Workflows
1. **Startup (`crates/sdr-server/src/main.rs`):**
   - Loads `AppConfig::from_env()`, initializes SQLite WAL database (`init_db()`), handles `--reset-password` if passed.
   - Loads `radio_config`, `active_channels`, and `system_settings`, starts `IngestEngine::start()`, `spawn_retention_worker()`, and serves `build_router(state)` with `SIGINT`/`SIGTERM` graceful shutdown.
2. **Wideband IQ Ingest & DSP (`crates/sdr-server/src/ingest/rtlsdr.rs`, `crates/sdr-core/src/dsp/*`):**
   - Computes a DC-spike-safe `tuner_center_hz` (`planner::compute_tuner_center`) covering 1–3 active sub-channels within `0.85 * sample_rate`.
   - Spawns `rtl_sdr` streaming raw 8-bit unsigned IQ (`u8` interleaved `[I, Q]`) in 50 ms chunks (`RtlSdrIqSource`). On disconnect/EOF, marks `hardware_connected = false`, finalizes active recordings, and retries every `1.5 s`.
   - Splits IQ into:
     - `WaterfallProcessor` (`fft.rs`): Hann window + `rustfft` + `u8` dB quantization + optional `zstd` -> binary `0x02` WebSocket frames.
     - `MultiChannelDsp` (`pipeline.rs`): 1–3 parallel NCO + lowpass/decimation + `AM`/`NFM`/`WFM`/`USB`/`LSB` demod + `VoiceBandpassFilter` (300–3200 Hz) + `AudioRingBuffer` + `SquelchEvaluator`.
3. **Persistence & Retention (`crates/sdr-core/src/storage/*`):**
   - Completed transmissions pass through `save_transmission()` (peak normalization, pure-Rust WAV/FLAC or `ffmpeg` opus/mp3, server-timezone `recordings/YYYY-MM-DD/` path, DB insert).
   - `retention_worker` runs `run_retention_purge()` hourly to expire unstarred (`is_starred = 0`) files past `retention_days` or FIFO-evict when disk usage exceeds `max_disk_usage_percent`. Starred recordings (`is_starred = 1`) are never deleted.
4. **REST, WebSocket & Embedded UI (`crates/sdr-server/src/{routes,ws,static_ui}.rs`, `frontend/src/*`):**
   - `/ws/live` (alias `/live`) sends ~10 Hz JSON telemetry (`type: "telemetry"` with `channels` array & `focused_slot`), binary `0x01` + `slot` + `i16 LE PCM` audio frames for `focused_slot`, and binary `0x02` waterfall frames.
   - `static_ui::static_handler` serves embedded `frontend/dist` assets with `index.html` SPA fallback while strictly returning JSON `404` for unmatched `/api/*` and `/ws/*` paths.

---

## 4. Standard Commands

### System Prerequisites (Linux host)
```bash
sudo apt-get update && sudo apt-get install -y build-essential rtl-sdr ffmpeg usbutils nodejs npm
```

### Build & Run
- **Build frontend (required before compiling `sdr-server`, because `rust-embed` embeds `frontend/dist` at compile time):**
  ```bash
  cd frontend
  npm ci
  npm run build
  cd ..
  ```
- **Build release binary:**
  ```bash
  cargo build --release --bin sdr-recorder
  ```
- **Unified launcher (auto-builds frontend & release binary if missing):**
  ```bash
  ./scripts/start.sh
  ```
- **Development mode (2 terminals):**
  ```bash
  # Terminal 1 (Rust server on :8000)
  cargo run --bin sdr-recorder

  # Terminal 2 (Vite dev server on :3000, proxies /api and /ws to :8000)
  cd frontend && npm run dev
  ```
- **Docker:**
  ```bash
  docker build -t sdr-recorder:local .
  # or: docker compose up -d
  ```

### Test & Lint
- **Rust tests & Clippy (remember `export PATH="$HOME/.cargo/bin:$PATH"` if cargo is in `~/.cargo/bin`):**
  ```bash
  cargo test --workspace
  cargo clippy --workspace --all-targets -- -D warnings
  ```
- **Frontend tests, strict typecheck, & Vite build:**
  ```bash
  cd frontend
  npm test -- --run
  npx tsc --noEmit
  npm run build
  ```

---

## 5. Rules & Conventions When Modifying Code

1. **Compile-Time Frontend Embedding:** `crates/sdr-server/src/static_ui.rs` embeds `../../frontend/dist` via `rust-embed`. Whenever frontend assets change, run `cd frontend && npm run build` before `cargo build` / `cargo test`.
2. **Test Isolation:** Instantiate `AppState::new(config, true, controller)` with `test_mode = true` and mock `ReceiverController` / `IqSource` in tests so real `rtl_sdr` subprocesses and background retention tasks do not run.
3. **Multi-Channel Span & RF Validation Parity:** Keep RF limits synchronized between `crates/sdr-core/src/dsp/planner.rs` and `validateFrequency()` in `frontend/src/components/SettingsModal.tsx`:
   - Max `450.000 MHz`; `Airband` `108.000–137.000 MHz`; `Ham` `144–148 MHz` or `420–450 MHz`.
   - `1–3` sub-channels per channel group; combined occupied bandwidth must fit within `0.85 * sample_rate`; `compute_tuner_center()` guards against the `±15 kHz` DC spike.
4. **SQLite Schema & Migrations:** No ORM is used. Keep `PRAGMA journal_mode = WAL` enabled in `crates/sdr-core/src/db/mod.rs` and guard schema additions with `PRAGMA table_info(...)` + `ALTER TABLE` inside `init_db()`.
5. **Timezone & Star Protection:** Use `sdr_core::utils::timezone` for recording paths and API date queries. Never allow retention cleanup to delete rows where `is_starred = 1`.
6. **Dongle Logging (Backend-Only):** `crates/sdr-server/src/ingest/rtlsdr.rs` writes lifecycle logs to `stdout` and rotating `storage/logs/dongle.log`. Do **not** add a `Logs` tab to `SettingsModal.tsx` (current 7 tabs: `dongle`, `channels`, `waterfall`, `recording`, `storage`, `password`, `interface`).
7. **Frontend UI & Styling Conventions:**
   - All WebUI copy, labels, tooltips, code, and comments must be in **English**.
   - Use the Dahua/Hikvision dual-theme `--nvr-*` CSS tokens in `frontend/src/index.css` and `frontend/tailwind.config.js`, preserving both Night Mode (default) and Light Mode.
   - Keep the unified 3-column desktop control room layout (`ChannelSidebar`, `WaterfallMonitor` + `TimelineScrubber` + `PlaybackControls`, `CallLogPanel`), keep `LoginView` inputs empty by default (no credential auto-fill or `->` arrow symbol), and keep the `TopBar` admin menu button icon-only.
   - Respect `frontend/src/setupTests.ts` jsdom mocks when adding browser APIs (Canvas, Web Audio, Storage, Media elements).
8. **SPA Routing Guard:** In `crates/sdr-server/src/static_ui.rs`, unmatched `/api/*` and `/ws/*` paths must continue returning JSON HTTP `404` rather than falling back to `index.html`.
9. **Secrets & Environment Safety:** Configure `JWT_SECRET`, initial admin credentials, and runtime defaults strictly via environment variables (see `.env.example` and `crates/sdr-core/src/config.rs`). Never commit `.env`, `storage/`, `*.db*`, tokens, or real credentials.
