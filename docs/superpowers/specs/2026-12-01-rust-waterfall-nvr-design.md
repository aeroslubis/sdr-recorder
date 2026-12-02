# SDR-Recorder NVR v2: Rust Backend, RF Waterfall & Dahua/Hikvision WebUI Design

**Date:** 2026-12-01  
**Status:** Ready for User Approval (Builder Check Completed)  
**Scope:** Full architectural overhaul replacing the Python/FastAPI backend with a NovaSDR-inspired Rust workspace supporting **multi-frequency channels (1–3 simultaneous in-band frequencies per channel)** and **NovaSDR-style waterfall configuration**, replacing the audio-only spectrum with a real-time wideband RF Waterfall, and redesigning the WebUI in a Single-Screen Dahua/Hikvision NVR Control Room layout.

---

## 1. Intent & Why

The current `sdr-recorder` v1 implementation uses a Python/FastAPI backend (`rtl_fm` subprocess -> Python DSP -> SQLite -> Vite/React static build). That stack creates two core pain points for users:

1. **Installation friction:** Setting up Python `venv`, `pip` dependencies, NumPy/SciPy/bcrypt builds, and separate frontend build/runtime steps makes deployment fragile and inconvenient.
2. **Visualization & UI limitations:** `rtl_fm` outputs already-demodulated 24 kHz mono PCM audio, so the current `LiveSpectrumVisualizer` only renders an audio FFT (`AnalyserNode`) rather than a true RF spectrum/waterfall. Meanwhile, the user wants a refreshed industrial NVR interface modeled after **Hikvision / Dahua NVR WebUIs**.

The goal of this overhaul is a **single-binary, easy-to-install Rust + embedded React/TypeScript NVR application** that adopts **NovaSDR's** modular Rust backend/DSP streaming architecture for RTL-SDR raw IQ processing and RF waterfall generation, paired with a **Dahua/Hikvision-inspired single-screen surveillance WebUI**, while preserving 100% of existing NVR recording, timeline, archive, and retention workflows.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **Single-binary deployment:** Compile the Rust backend (Axum HTTP/WebSocket server, DSP engine, bundled SQLite, and embedded compiled WebUI via `rust-embed`) into one standalone executable with minimal OS prerequisites (`rtl-sdr` package; optional `ffmpeg` only when `.opus`/`.mp3` transcoding is chosen).
- **True wideband RF Waterfall (Display-Only) + NovaSDR Waterfall Settings:** Capture raw 8-bit unsigned IQ from `rtl_sdr`, compute real-time FFT power spectral density (PSD) in pure Rust (`rustfft`), compress/stream waterfall lines (`zstd`) over WebSocket, expose NovaSDR-inspired waterfall configuration (`fft_size`, `waterfall_size`, `waterfall_compression`, `brightness_offset`, plus UI `colormap`, `min_db`/`max_db`, `auto_range`, `brightness`, `contrast`, visual `zoom`, `fps`), and overlay labeled passband markers for all active channels.
- **Simultaneous Multi-Channel In-Band Recording (Max 3 Channels):** Record up to **3 frequencies simultaneously** from the single RTL-SDR wideband IQ stream (e.g., `434.650`, `434.750`, `434.850 MHz`), strictly enforced so all armed frequencies fit within the active RTL-SDR usable bandwidth (`0.85 * sample_rate`) without frequency hopping.
- **Full NVR Feature Parity & SQLite Compatibility:** Preserve squelch-triggered 24/7 recording (with pre-roll, hang-time, min speech duration, max transmission duration, squelch-tail suppression, and peak normalization), 24h timeline scrubbing, HTTP `Range` (`206`) audio streaming, star protection (`is_starred = 1`), call notes, retention worker, dongle config, presets/channels, and JWT authentication. Preserve compatibility with existing `sdr_recorder.db` schema and `storage/recordings/YYYY-MM-DD/` layout.
- **Dahua/Hikvision Single-Screen Control Room WebUI (Option C):** Redesign the entire React + TypeScript + Tailwind frontend into a dark, high-contrast industrial surveillance console with all core panels permanently visible on one screen and configuration inside a unified Settings modal.

### Non-Goals
- **No click-to-tune / drag-to-tune on the Waterfall:** The RF waterfall is strictly display-only. Changing or arming active frequencies happens manually via the Channel/Preset list.
- **No multi-user public WebSDR / per-client virtual VFOs:** Unlike NovaSDR, connected clients do not spawn independent personal VFOs; all clients share the NVR's 1–3 armed recording channels (and pick which armed channel to listen to).
- **No multi-hardware SDR abstraction (`SoapySDR`):** Scope is strictly focused on **RTL-SDR** hardware only.
- **No frequency hopping / scanner mode:** Keep single-tuner-center IQ stability to prevent USB dongle lockups; multi-channel recording only operates simultaneously within the single captured IQ passband.
- **No GPU FFT (`CUDA` / `OpenCL` / `Vulkan`) or `FFTW` C dependencies:** CPU `rustfft` is fast enough for up to 3.2 MSPS RTL-SDR bandwidth and keeps installation friction near zero.

### Anti-Goals (Failure Conditions)
- Requiring Python, `pip`, Node.js, `libclang`, `librtlsdr-dev`, `SoapySDR`, or GPU drivers on the target runtime machine to install or run the compiled binary.
- Letting clicks on the waterfall accidentally detune the active NVR recording channel.
- Breaking upgrades for existing users by corrupting or ignoring existing `sdr_recorder.db` rows, starred recordings, or `recordings/YYYY-MM-DD/` files.
- Crashing the server process when an RTL-SDR USB dongle is unplugged or fails mid-stream instead of gracefully reporting offline status and auto-reconnecting.

---

## 3. Constraints

- **Target Hardware:** RTL-SDR USB dongles (`0bda:2838` / `0bda:2832`) accessed via standard `rtl-sdr` CLI tools (`rtl_sdr`, `rtl_test`, and `rtl_biast` when bias-tee is enabled).
- **Frequency & Preset Validation Parity:** Maintain synchronized validation across Rust backend and TypeScript frontend: maximum `450.000 MHz`; `Airband` preset category `108.000–137.000 MHz`; `Ham` preset category `144.000–148.000 MHz` or `420.000–450.000 MHz`.
- **Supported Modulations:** `AM`, `NFM`, `WFM`, `USB`, `LSB`.
- **Audio Output Formats:** Pure-Rust `.wav` (always available, zero external deps) and pure-Rust `.flac` (optional zero-dep compressed lossless), plus `.opus` and `.mp3` via `ffmpeg` when installed on the host. *(Builder note: if user config specifies `opus` or `mp3` and `ffmpeg` is missing at runtime, gracefully fall back to `.wav` and log a warning rather than dropping the recording.)*
- **Star Protection & Timezone:** Retention cleanup (`retention_days`, `max_disk_usage_percent`) must never delete rows with `is_starred = 1`. Folder dates (`YYYY-MM-DD`), timeline day boundaries, and timestamps must honor `system_settings.server_timezone` (`auto` or IANA zone).
- **SPA Routing Guard:** Unmatched `/api/*` and `/ws/*` paths must return HTTP `404`, never `index.html`.
- **WebUI Language:** All UI labels, tooltips, API errors, and code comments in English.
- **Dev Environment Note:** `rustc`/`cargo` are not currently pre-installed on the dev host (`node`, `rtl_sdr`, `rtl_test`, `rtl_biast`, `ffmpeg` are present); the build/Docker workflow will install Rust via `rustup` (or `rust:1-bookworm` builder stage in `Dockerfile`).

---

## 4. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **1. Rust Workspace + `rtl_sdr` Subprocess Pipe + Pure-Rust DSP/Audio** *(Picked)* | NovaSDR-style workspace (`crates/sdr-core` + `crates/sdr-server` on Axum/Tokio). Spawns `rtl_sdr -` to stream raw 8-bit IQ. Pure-Rust `rustfft` for waterfall, pure-Rust DDC + demodulation + squelch, bundled SQLite, embedded frontend (`rust-embed`). | **+** Simplest install (1 binary + `rtl-sdr` pkg); no `libclang`/`librtlsdr-dev` build deps; safe USB error isolation.<br>**-** ~0.5–1s subprocess restart delay when switching channels. | **Selected** |
| **2. Rust Workspace + Native USB/FFI (`librtlsdr` or pure-Rust USB crate)** | Same Axum/DSP/NVR stack, but calls `librtlsdr` C FFI or pure-Rust `libusb` driver directly in-process. | **+** Faster channel retuning without process respawn.<br>**-** Harder compile/install (`librtlsdr-dev` + `libclang` or immature pure-Rust tuner/bias-tee support); FFI crash risk on USB unplug. | Rejected |
| **3. Direct Fork of `phasor-labs/NovaSDR`** | Take NovaSDR codebase and add JWT auth, SQLite NVR, squelch recorder, timeline, and replace UI. | **+** Existing waterfall/`zstd` pipeline.<br>**-** Built for public multi-user WebSDR (per-client VFO, SoapySDR/FFTW/OpenCL); fighting its core assumptions costs more than writing a clean NVR-first workspace. | Rejected |

**Why Approach 1 fits best:** The user's primary motivation is effortless installation while adopting NovaSDR's clean Rust backend architecture for RTL-SDR + RF Waterfall + NVR. Approach 1 delivers a true single-binary runtime with zero Python/Node/C-dev headaches while keeping hardware lifecycle resilient.

---

## 5. Decided Architecture & Design

### 5.1 Repository & Cargo Workspace Structure (NovaSDR-Inspired)

```text
sdr-recorder/
├── Cargo.toml                      # Workspace root
├── crates/
│   ├── sdr-core/                   # Reusable domain, DSP, storage, and config crate
│   │   └── src/
│   │       ├── config.rs           # Env vars (.env + CLI overrides) & runtime paths
│   │       ├── db/                 # Bundled SQLite WAL init, idempotent migrations, queries
│   │       ├── models.rs           # Shared API/DB/WS types & validation
│   │       ├── dsp/
│   │       │   ├── iq.rs           # u8 IQ -> Complex<f32>, DC removal, NCO frequency shift
│   │       │   ├── fft.rs          # Hann window + rustfft PSD -> dBFS waterfall bins + zstd
│   │       │   ├── demod.rs        # Decimation + AM, NFM, WFM, USB, LSB demodulators
│   │       │   ├── filter.rs       # 300–3200 Hz voice bandpass IIR filter
│   │       │   ├── ring_buffer.rs  # Pre-roll PCM ring buffer
│   │       │   └── squelch.rs      # Channel RF/audio power RSSI & CLOSED/OPEN/CLOSING FSM
│   │       └── storage/
│   │           ├── audio_writer.rs # Peak normalization, WAV/FLAC writer, optional ffmpeg opus/mp3
│   │           └── retention.rs    # Hourly purge (respecting is_starred=1) & disk quota FIFO
│   └── sdr-server/                 # Binary crate: Axum HTTP/WS server & hardware engine
│       └── src/
│           ├── main.rs             # CLI (--host, --port, --storage-dir, --reset-password) & startup
│           ├── auth.rs             # JWT (HS256, remember-me TTL, revocation list) & bcrypt
│           ├── ingest/
│           │   └── rtlsdr.rs       # rtl_test probe, rtl_biast, rtl_sdr IQ pipe, USBDEVFS_RESET, reconnect loop
│           ├── routes/
│           │   ├── auth.rs         # /api/auth/{login,me,logout,change-password}
│           │   ├── radio.rs        # /api/radio/{devices,status,auto-squelch,restart,tune,activate-channel,channels,focus,dongle-config,presets}
│           │   ├── recordings.rs   # /api/recordings/{timeline,active-dates,,{id}/audio,{id}/star,{id}/notes,{id}}
│           │   └── system.rs       # /api/system/{stats,time,settings}, /api/health
│           ├── ws/
│           │   └── live.rs         # /ws/live (and /live alias): JSON telemetry + binary audio/waterfall
│           └── static_ui.rs        # rust-embed serving frontend/dist with /api/* /ws/* 404 guard
└── frontend/                       # React 18 + TypeScript + Tailwind + Vite (Dahua/Hikvision WebUI)
```

*Builder-level call:* Keep `backend/` and `tests/` reference/legacy files out of the active Rust build or remove/archive them only during the explicit migration phase of the implementation plan; keep `frontend/` in place and rebuild it cleanly against the Rust API/WS contract.

---

### 5.2 Backend IQ, Waterfall & Multi-Channel NVR DSP Pipeline

1. **IQ Capture & Multi-Channel Tuner Center Placement (`rtl_sdr`):**
   - Probe device availability with `rtl_test -d <device_index> -t` (and enumerate devices via `rtl_test -t`).
   - If `bias_tee == 1`, invoke `rtl_biast -d <device_index> -b 1` (if `rtl_biast` binary exists; log warning if unavailable) before starting `rtl_sdr`.
   - **Active Channel Slots (`1..3` max per Channel) & Bandwidth Validation:**
     - Each Channel in the Channel List configures **1 to 3 frequencies** (`slot 0..2`, e.g., `434.650`, `434.750`, `434.850 MHz`). Selecting that Channel activates all of its configured frequencies simultaneously.
     - Usable RTL-SDR passband is defined as `usable_bw = (sample_rate as f64 * 0.85) as u64` (e.g., `1_740_800 Hz` at `2.048 MSPS`), leaving edge-rolloff margin at both ends of the Nyquist span.
     - Required span validation: Given a Channel's configured frequencies $\{f_i, bw_i\}$ where $bw_i$ is modulation passband (`AM`: 10 kHz, `NFM`: 25 kHz, `WFM`: 180 kHz, `USB`/`LSB`: 6 kHz), compute $E_{\min} = \min_i (f_i - bw_i/2)$ and $E_{\max} = \max_i (f_i + bw_i/2)$. Reject Channel saves or activation requests exceeding `MAX_ACTIVE_CHANNELS = 3` or $E_{\max} - E_{\min} > \text{usable\_bw}$ with HTTP `400`.
     - **Smart DC-Spike-Safe `tuner_center_hz` Placement:** Start with midpoint $c_0 = (E_{\min} + E_{\max}) / 2$. If any frequency $f_i$ lies within `±15 kHz` of $c_0$ (e.g., `434.750 MHz` when recording `434.650 / 434.750 / 434.850`), search small candidate offsets (`+50 kHz`, `-50 kHz`, `+100 kHz`, `-100 kHz`, `+250 kHz`, `-250 kHz`) where all sub-frequencies remain inside `[c - usable_bw/2, c + usable_bw/2]` and none sit within `±15 kHz` of `c` (falling back to midpoint only if no gap exists).
   - Spawn `rtl_sdr -d <idx> -f <tuner_center_hz> -s <sample_rate> -g <gain_tenths_or_0> -p <ppm> [-D <direct_sampling>] -` streaming 8-bit unsigned interleaved I/Q bytes (`(I - 127.5)/127.5 + j*(Q - 127.5)/127.5`).

2. **Two Parallel DSP Branches on Each IQ Block (e.g., 50 ms / ~102,400 samples at 2.048 MSPS):**
   - **Branch A — Display-Only RF Waterfall (`fft.rs`, NovaSDR-Inspired Settings):**
     - Apply Hann window + `rustfft` using configurable `waterfall_fft_size` (`4096 | 8192 | 16384 | 32768 | 65536`, default `16384`), averaged across sub-frames in the block to maintain steady waterfall emission rate.
     - FFT-shift so bins span `[tuner_center_hz - Fs/2, tuner_center_hz + Fs/2]`, convert magnitude to dBFS, apply server `waterfall_brightness_offset` (integer dB shift, default `0`), quantize into `u8` bins mapped over `[-110 dBFS, -10 dBFS] -> 0..255` (max-hold/average downsampled to `waterfall_size` horizontal bins: `512 | 1024 | 2048`, default `1024`), and compress with `zstd` when `waterfall_compression == "zstd"` (or `"none"` for raw).
     - Broadcast to WebSocket clients subscribed to waterfall frames.
   - **Branch B — Parallel Multi-Channel DDC, Demodulation & Squelch (`1..3` Independent Pipelines):**
     - For each armed channel (`slot 0..2`) concurrently from the same IQ block:
       - Digitally down-convert via NCO at `offset_hz = channel.frequency_hz as i64 - tuner_center_hz as i64` and multi-stage CIC/FIR decimate to channel IQ rate (`48_000 Hz` or `24_000 Hz` output, matching passband per modulation: `AM` ±5 kHz, `NFM` ±12.5 kHz, `WFM` ±90 kHz, `USB`/`LSB` 3 kHz).
       - Compute per-channel **RF S-Meter RSSI (`rf_rssi_dbfs`)** from the decimated pre-demodulation channel IQ power (also stored as `peak_rssi_dbfs` on saved transmissions).
       - Demodulate to 24 kHz mono PCM (`i16`) and apply `VoiceBandpassFilter` (300–3200 Hz for voice clarity on `AM`/`NFM`/`USB`/`LSB`; wider/bypass option on `WFM`).
       - Compute per-channel **`squelch_metric_dbfs`** and drive that channel's own independent `SquelchEvaluator` (`CLOSED` -> `OPEN` with `pre_roll_ms` -> `CLOSING` for `hang_time_ms`) using the **hybrid per-modulation metric** on the unified `-100.0..0.0 dBFS` threshold scale (`NFM`/`WFM`: pre-demod channel RF IQ power, equal to `rf_rssi_dbfs`; `AM`/`USB`/`LSB`: post-demod voice-bandpass audio RMS VOX).
       - **`/api/radio/auto-squelch` & Upgrade Compatibility:** Accepts optional `slot` (defaults to `focused_slot`), samples ~1 second of `squelch_metric_dbfs` directly from that slot's live Rust DSP stream (no dongle restart required), and sets `squelch_threshold = noise_floor_p95 + 6.0 dB` (clamped to `[-95.0, -5.0]`). Existing `squelch_threshold` values in upgraded `sdr_recorder.db` rows are preserved as-is.
       - On transmission completion on any slot, enforce `min_speech_duration_ms`, `max_transmission_sec`, and squelch-tail suppression, normalize peak audio, persist via `audio_writer.rs` (`YYYY-MM-DD/ch_<freq>_<YYYYMMDD_HHMMSS>.<ext>`), and insert into SQLite `transmissions`.

3. **Hardware Disconnect & Dynamic vs Restart Updates:**
   - Mirror v1 behavior: EOF or process crash checks `rtl_test`, marks `hardware_connected = false`, flushes all open channel transmissions safely, emits silence/offline telemetry, attempts `USBDEVFS_RESET` when appropriate, and retries every ~1.5 s until reconnected.
   - **Dynamic updates (zero `rtl_sdr` restart):** `squelch_threshold` per slot, `pre_roll_ms`, `hang_time_ms`, `min_speech_duration_ms`, `max_transmission_sec`, `enable_squelch_tail_suppression`, `focused_slot` (global audio monitor switch), and waterfall parameters (`waterfall_fft_size`, `waterfall_size`, `waterfall_compression`, `waterfall_brightness_offset`).
   - **Tuner restart updates (`rtl_sdr` respawn):** Switching to a Channel whose `tuner_center_hz` differs from the running dongle center, or changing `rf_gain`, `gain_mode`, `ppm_offset`, `bias_tee`, `direct_sampling`, `device_index`, or `sample_rate`. *(Builder note: if switching to another Channel happens to leave `tuner_center_hz` unchanged, the server can swap in-memory DDC slots without respawning `rtl_sdr`.)*

---

### 5.3 WebSocket Protocol (`/ws/live` & `/live`) & Multi-Frequency Channel API

- **Channel Profile Model (`presets` = Selectable Channels with 1–3 Frequencies):**
  - Each Channel in the Channel List stores **1 to 3 sub-frequency configs** (`[{ name?, frequency_hz, modulation, squelch_threshold }]`), e.g., `"UHF Ops"` -> `[434.650, 434.750, 434.850]` (`NFM`).
  - Creating or updating a Channel (`POST /api/radio/presets`, `PUT /api/radio/presets/{id}`) validates: `1 <= frequencies.length <= 3`, per-frequency RF/category limits (`<= 450 MHz`, Airband/Ham rules), and that all frequencies in that Channel fit simultaneously within the active dongle's usable bandwidth (`E_max - E_min <= 0.85 * sample_rate`), returning HTTP `400` if exceeded.
  - Selecting a Channel (`POST /api/radio/activate-channel/{id}` or `POST /api/radio/tune` with `preset_id` / `frequencies`) activates **all 1–3 frequencies configured on that Channel** into `active_channels` (`slot 0..N-1`), sets `slot 0` as `focused_slot`, and runs them simultaneously.
  - `POST /api/radio/tune` continues to work as a 1-frequency solo switch for backward compatibility.
  - `POST /api/radio/focus` updates **global server `focused_slot`** (`active_channels.is_focused` in SQLite) to choose which active sub-channel (`0..2`) is streamed on live monitor audio (`0x01`) without interrupting recording on any slot.

- **Text JSON frames (Server -> Client, ~10 Hz + on state change):**
  ```json
  {
    "type": "telemetry",
    "active_channel_id": 4,
    "active_channel_name": "UHF Repeater Group",
    "tuner_center_hz": 434700000,
    "sample_rate": 2048000,
    "hardware_connected": true,
    "focused_slot": 0,
    "rf_rssi_dbfs": -38.4,
    "squelch_metric_dbfs": -38.4,
    "rssi_dbfs": -38.4,
    "squelch_open": true,
    "recording": true,
    "state": "OPEN",
    "frequency_hz": 434650000,
    "modulation": "NFM",
    "channels": [
      {
        "slot": 0,
        "name": "434.650 NFM",
        "frequency_hz": 434650000,
        "modulation": "NFM",
        "squelch_threshold": -48.0,
        "rf_rssi_dbfs": -38.4,
        "squelch_metric_dbfs": -38.4,
        "squelch_open": true,
        "recording": true,
        "state": "OPEN"
      },
      {
        "slot": 1,
        "name": "434.750 NFM",
        "frequency_hz": 434750000,
        "modulation": "NFM",
        "squelch_threshold": -48.0,
        "rf_rssi_dbfs": -74.1,
        "squelch_metric_dbfs": -74.1,
        "squelch_open": false,
        "recording": false,
        "state": "CLOSED"
      },
      {
        "slot": 2,
        "name": "434.850 NFM",
        "frequency_hz": 434850000,
        "modulation": "NFM",
        "squelch_threshold": -48.0,
        "rf_rssi_dbfs": -76.0,
        "squelch_metric_dbfs": -76.0,
        "squelch_open": false,
        "recording": false,
        "state": "CLOSED"
      }
    ]
  }
  ```
  *(Top-level `rf_rssi_dbfs`, `squelch_metric_dbfs`, `rssi_dbfs` [alias of `squelch_metric_dbfs`], `squelch_open`, `recording`, `state`, `frequency_hz`, and `modulation` mirror the global `focused_slot`.)*
- **Text JSON frames (Client -> Server):**
  - `{"type": "auth", "token": "<jwt>"}`
  - `{"type": "set_unsquelched", "unsquelched": true|false}` *(per-connection mute/unmute)*
  - `{"type": "set_waterfall", "enabled": true|false}` *(per-connection waterfall toggle)*
- **Binary frames (Server -> Client):**
  - **Tag `0x01` + `slot: u8` + i16 LE PCM (24 kHz mono):** Live demodulated audio for the global `focused_slot` (sent only to authenticated connections where squelch is open or that connection enabled `unsquelched: true`).
  - **Tag `0x02` + header (`center_freq_hz: u64 LE`, `sample_rate: u32 LE`, `min_db: f32 LE`, `max_db: f32 LE`, `bins_count: u16 LE`, `compression: u8` [0=raw, 1=zstd]) + payload (`[u8]`):** Display-only RF waterfall row.

---

### 5.4 WebUI Design: Single-Screen Dahua / Hikvision NVR Control Room (Option C)

Designed from scratch with a **Dahua / Hikvision NVR surveillance aesthetic** while keeping all monitoring and playback controls permanently visible on one screen:

- **Visual Theme & Design Language:**
  - High-contrast dark industrial palette: background `#0b0f14`, panel surface `#121820`, elevated header/toolbar `#18202b`, hairline `1px` borders `#263242`, crisp monospace numeric readouts (frequencies, dBFS, timestamps).
  - **CSS-variable dual-theme architecture (Night Mode & Light Mode):** Supports instant switching between **Night Mode** (default Dahua/Hikvision dark surveillance theme: background `#0b0f14`, panel surface `#121820`, toolbar `#18202b`, hairline borders `#263242`, text `#e2e8f0`) and **Light Mode** (high-contrast daylight NVR console: background `#f1f5f9`, panel surface `#ffffff`, toolbar `#e2e8f0`, hairline borders `#cbd5e1`, text `#0f172a`), persisted in `localStorage` and switchable via both a **Top Status Bar quick toggle** and `Settings -> Interface`. Canvas overlays (waterfall ruler, passband brackets, 24h timeline) adapt automatically to the active theme.
  - NVR semantic accents across both themes: Dahua/Hikvision cyan-blue `#0088cc` (active selection/focus), REC crimson `#e53935` (active recording indicator), signal emerald `#22c55e` (online/squelch open), amber `#f59e0b` (passband/threshold/starred), plus distinct per-slot channel colors (`CH1` cyan `#00a8ff`, `CH2` emerald `#22c55e`, `CH3` amber `#f59e0b`).
- **Permanent 3-Column Control Room Layout:**
  1. **Top Status Bar:** NVR title & status badge, active channel name & sub-channel count (`UHF Ops • 3 CH`), focused frequency + modulation + `REC` pill, hardware online/offline LED, live CPU/RAM/Disk mini-telemetry, server clock & timezone, **Night/Light mode quick toggle**, **Settings** gear button (opens unified configuration modal), and icon-only User/Logout menu.
  2. **Left Sidebar — Channel List & Active Sub-Channels:**
     - **Channel Directory (Primary Tuning Method):** Grouped by category (`Airband`, `Ham`, `General`, etc.). Each Channel item displays its name, frequency count badge (`1 CH` / `3 CH`), and frequency summary (e.g., `434.650 / 434.750 / 434.850`). **Clicking a Channel immediately activates that Channel's entire 1–3 frequency configuration** (no waterfall click-to-tune).
     - **Active Sub-Channel Strip (`CH1..CH3`):** Lists the 1–3 currently running frequencies of the selected Channel with per-slot `rf_rssi_dbfs`, `REC` LED, and click-to-focus live audio monitor (`POST /api/radio/focus`).
     - **RF & Squelch Control Block (for Focused Sub-Channel):** Squelch threshold slider + `Auto-SQL` calibration button, RF Gain slider + `AGC` toggle, Live Audio Monitor (`Listen` / `Unsquelch`) + volume slider.
  3. **Center Viewport — Main Monitor & NVR Deck:**
     - **Top Half — Live RF Waterfall Monitor (NovaSDR-Inspired Controls):**
       - Header & Control Strip: Tuner center + span (`±1.024 MHz`), focused slot **Squelch / S-Meter bar** (plotting `squelch_metric_dbfs` with aligned `squelch_threshold` marker + separate `RF dBFS` numeric readout), **NovaSDR Waterfall Controls**: `Colormap` (`Turbo`, `Inferno`, `Plasma`, `Viridis`, `Classic`, `Phosphor`, `Grayscale`), `Auto Range` toggle, `Min dB` / `Max dB` sliders, `Brightness` & `Contrast` sliders, visual `Zoom` (`1x–16x` + horizontal pan slider/drag-pan), and `FPS` (`10/15/20/30`).
       - HTML5 Canvas (2D ImageData / WebGL) showing scrolling RF waterfall + frequency ruler + **labeled passband brackets for all 1–3 active sub-channels** (`CH1`, `CH2`, `CH3`). Strictly **display-only for tuning** (no click-to-tune).
     - **Bottom Half — 24h NVR Timeline & Playback Deck:**
       - Color-coded 24-hour timeline scrubber (`24h` / `6h` / `1h` zoom) displaying transmission blocks color-coded by channel/frequency and starred markers.
       - Transport controls: Play/Pause, Previous/Next transmission, playback speed (`0.5x`, `1x`, `1.5x`, `2x`), DSP voice filter toggle, scrubber position time, playback volume.
  4. **Right Sidebar — Archive Calendar & Call Log:**
     - Compact monthly calendar highlighting dates with recordings (`active-dates`).
     - Channel/frequency filter + Search box + Starred-only filter + scrollable **Call Log** list (time, channel badge/freq, duration, peak RSSI, star toggle, inline notes, download/delete).
- **Unified Configuration Modal (Full v1 Parity + Waterfall & Multi-Freq Channels):**
  Preserves the v1 Configuration UI structure accessible via the TopBar Settings button, with 7 tabs:
  1. `Dongle / RF`: Device enumeration & selection (`rtl_test`), manual/auto RF gain (R820T steps), PPM offset, sample rate (`250k–3.2M`), bias-tee, direct sampling (`off` / `I` / `Q`), and `Restart Hardware` button.
  2. `Channels`: Full CRUD for Channel presets (name, category `Airband`/`Ham`/`General`, and 1–3 sub-frequencies with modulation, squelch threshold, and live RF-range + RTL-SDR bandwidth-span validation).
  3. `Waterfall`: NovaSDR-inspired backend & default display config (`FFT Size`, `Waterfall Bins`, `Compression zstd/none`, `Brightness Offset`, `Default Colormap`, `Min/Max dB`, `Auto Range`, `FPS`).
  4. `Recording`: `pre_roll_ms`, `hang_time_ms`, `min_speech_duration_ms`, `max_transmission_sec`, `enable_squelch_tail_suppression`, and `server_timezone` (`auto` or IANA zone).
  5. `Storage`: Disk usage meter (`used GB / total GB`), `retention_days`, `max_disk_usage_percent`, and `audio_format` (`wav`, `flac`, `opus`, `mp3`).
  6. `Password`: Change password for the single `admin` account (`old_password`, `new_password`, confirm).
  7. `Interface`: Theme selector (**Night Mode** / **Light Mode**), default live audio volume, continuous playback toggle, and default waterfall UI preferences.
- **Single-User Login View (`admin` / default `12345`):**
  - Clean Dahua/Hikvision NVR authentication gate protecting all WebUI screens and `/api/*` + `/ws/live` access.
  - Configured for a **single user (`admin`)** seeded on first run with default password `12345` (overridable via `DEFAULT_ADMIN_USERNAME` / `DEFAULT_ADMIN_PASSWORD` env vars and resettable via `--reset-password`). No user registration or multi-account management UI.
  - Username and password inputs start **empty by default** (no credential auto-fill), with a `Remember me` option (extending JWT TTL from 24h to 30d) and inline error banner on invalid credentials.

---

## 6. SQLite Schema & Migration Compatibility

Reuse all existing tables and columns in `storage/sdr_recorder.db` (`WAL` mode) and apply idempotent `CREATE TABLE IF NOT EXISTS` / `PRAGMA table_info` + `ALTER TABLE` migrations on startup:
- `users (id, username, password_hash, created_at)` — Keep `bcrypt` compatibility so existing password hashes continue working.
- `radio_config (id=1, frequency_hz, modulation, squelch_threshold, rf_gain, gain_mode, ppm_offset, bias_tee, direct_sampling, device_index, sample_rate, pre_roll_ms, hang_time_ms, updated_at)`
- `presets (id, name, frequency_hz, modulation, squelch_threshold, category, frequencies_json, created_at)` — Optional `frequencies_json` column (added idempotently) stores JSON array of 1–3 sub-frequencies `[{name, frequency_hz, modulation, squelch_threshold}]`; when `NULL`, falls back to the single `(frequency_hz, modulation, squelch_threshold)` row for full v1 compatibility.
- `transmissions (id, start_time, end_time, duration_sec, frequency_hz, modulation, peak_rssi_dbfs, file_path, file_size_bytes, is_starred, notes, created_at)`
- `system_settings (id=1, retention_days, max_disk_usage_percent, audio_format, min_speech_duration_ms, pre_roll_ms, hang_time_ms, max_transmission_sec, enable_squelch_tail_suppression, server_timezone, waterfall_fft_size, waterfall_size, waterfall_compression, waterfall_brightness_offset, waterfall_colormap, waterfall_min_db, waterfall_max_db, waterfall_auto_range, waterfall_fps)` — New `waterfall_*` columns added idempotently (`DEFAULT 16384`, `1024`, `'zstd'`, `0`, `'turbo'`, `-105.0`, `-15.0`, `1`, `20`).
- **New `active_channels` table:** `active_channels (slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 0 AND 2), preset_id INTEGER, name TEXT NOT NULL, frequency_hz INTEGER NOT NULL, modulation TEXT NOT NULL, squelch_threshold REAL NOT NULL, is_focused INTEGER NOT NULL DEFAULT 0)` — Seeded automatically from `radio_config (id=1)` slot `0` if empty on upgrade.

---

## 7. Packaging, Installation & CI

- **Local / Release Binary:** `cargo build --release` builds `frontend/dist` (via `build.rs` or pre-build script) and embeds it into the single `sdr-recorder` executable. Users install `rtl-sdr` (and optionally `ffmpeg`), download one binary, and run `./sdr-recorder`.
- **Docker:** Multi-stage `Dockerfile`: Stage 1 (`node:20-slim`) builds `frontend/dist`; Stage 2 (`rust:1-bookworm`) compiles `sdr-recorder` release binary; Stage 3 (`debian:bookworm-slim`) installs only `rtl-sdr`, `ffmpeg`, `ca-certificates`, `usbutils`, and copies the single `sdr-recorder` binary.
- **GitHub Releases / GHCR:** Update `.github/workflows/docker-publish.yml` and `release.yml` to produce standalone Linux binaries (`x86_64` / `aarch64`) alongside the `ghcr.io` container image.

---

## 8. Decisions Made as Proposals (For User Review) & What Is Left to the Builder

### Calls Made (Confirm During Review)
1. **Default audio format for zero-dep installs:** Keep `.opus` supported when `ffmpeg` is present, and support pure-Rust `.wav` / `.flac` natively with automatic fallback to `.wav` if `ffmpeg` is missing (rather than failing to record).
2. **Global audio focus & per-client audio mute:** `focused_slot` is global server state persisted in `active_channels.is_focused` via `POST /api/radio/focus`, while per-browser `unsquelched` listening and `waterfall` streaming remain per-WebSocket connection.
3. **Dual RSSI/squelch telemetry alignment:** Telemetry sends both `rf_rssi_dbfs` (pre-demodulation RF power, saved as `peak_rssi_dbfs`) and `squelch_metric_dbfs` (RF power on `NFM`/`WFM`, audio RMS VOX on `AM`/`USB`/`LSB`), so the UI threshold marker on the squelch bar always aligns 1:1 with `SquelchEvaluator`.
4. **Bandwidth guard & DC-spike avoidance:** Enforce `usable_bw = 0.85 * sample_rate` (e.g., `1.74 MHz` at `2.048 MSPS`) across up to 3 sub-frequencies per Channel, placing `tuner_center_hz` at the midpoint and nudging away (`±50..250 kHz`) if any sub-frequency falls within `±15 kHz` of the center DC spike.
5. **NovaSDR-inspired waterfall configuration:** Persist server FFT/bin/compression/brightness settings in `system_settings` alongside client visual controls (`colormap`, `min_db`/`max_db`, `auto_range`, `brightness`, `contrast`, visual `zoom`, `fps`).
6. **Database & API continuity:** Keep the existing SQLite tables and REST route paths (`/api/auth/*`, `/api/radio/*`, `/api/recordings/*`, `/api/system/*`) so existing databases and recordings migrate cleanly.

### Left to the Builder
- Exact Cargo crate versions (`axum`, `tokio`, `rusqlite` with `bundled`, `rustfft`, `zstd`, `rust-embed`, `jsonwebtoken`, `bcrypt`, `hound`, `flacenc`).
- Exact FIR/CIC decimation filter tap counts and window sizes for each modulation (`AM`, `NFM`, `WFM`, `USB`, `LSB`).
- Exact per-slot color assignment and UI layout polish inside the Dahua/Hikvision 3-column control room.
- Frontend component decomposition, Canvas 2D vs WebGL waterfall renderer choice, and Vitest / Cargo test fixtures (mock multi-carrier IQ byte stream generator for deterministic 1–3 channel Rust DSP + integration tests without physical RTL-SDR hardware).
