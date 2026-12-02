# SDR-Recorder NVR

<p align="center">
  <img src="docs/assets/logo.jpg" alt="SDR-Recorder Logo" width="220" style="border-radius: 20px; box-shadow: 0 4px 20px rgba(0, 136, 204, 0.25);" />
</p>

<h1 align="center">SDR-Recorder NVR v2</h1>

<p align="center">
  Single-binary Rust + React 24/7 wideband RTL-SDR monitoring, multi-channel squelch recording, live NovaSDR-style waterfall analysis, and NVR timeline playback for Airband &amp; VHF/UHF.
</p>

<p align="center">
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/Rust-2021-orange.svg?logo=rust" alt="Rust"></a>
  <a href="https://react.dev"><img src="https://img.shields.io/badge/React-18.x-61DAFB.svg?logo=react" alt="React"></a>
  <a href="https://www.typescriptlang.org"><img src="https://img.shields.io/badge/TypeScript-5.x-3178C6.svg?logo=typescript" alt="TypeScript"></a>
  <a href="https://tailwindcss.com"><img src="https://img.shields.io/badge/TailwindCSS-3.x-38B2AC.svg?logo=tailwind-css" alt="Tailwind CSS"></a>
  <a href="https://www.docker.com"><img src="https://img.shields.io/badge/Docker-Enabled-2496ED.svg?logo=docker" alt="Docker"></a>
  <a href="https://opensource.org/licenses/MIT"><img src="https://img.shields.io/badge/License-MIT-0088cc.svg" alt="License: MIT"></a>
</p>

---

## Table of Contents

- [Overview & Architecture](#overview--architecture)
- [Key Features](#key-features)
- [Default Credentials & CLI](#default-credentials--cli)
- [Comprehensive Installation Guide](#comprehensive-installation-guide)
  - [1. System Prerequisites & RTL-SDR Driver Setup (Mandatory)](#1-system-prerequisites--rtl-sdr-driver-setup-mandatory)
  - [2. Method A: Native Single-Binary Build & Run](#2-method-a-native-single-binary-build--run)
  - [3. Method B: Using Docker Run](#3-method-b-using-docker-run)
  - [4. Method C: Using Docker Compose (Recommended)](#4-method-c-using-docker-compose-recommended)
- [Wideband Multi-Channel & Waterfall Engine](#wideband-multi-channel--waterfall-engine)
- [Hardware SDR Configuration & Disconnect Safeguards](#hardware-sdr-configuration--disconnect-safeguards)
- [24-Hour Timeline Scrubber & Continuous Playback](#24-hour-timeline-scrubber--continuous-playback)
- [Storage Auto-Retention Engine](#storage-auto-retention-engine)
- [API Reference](#api-reference)
- [Automated Testing & Linting](#automated-testing--linting)
- [Troubleshooting & FAQs](#troubleshooting--faqs)

---

## Overview & Architecture

Traditional SDR utilities either dump continuous raw baseband IQ files (consuming gigabytes per minute of static) or monitor only one narrow audio stream at a time. **SDR-Recorder NVR v2** pairs a pure-Rust wideband SDR engine with a 3-column Dahua/Hikvision-inspired NVR Control Room Web UI compiled into a single standalone executable.

### Core Architecture Components

1. **Single-Binary Rust Server (`crates/sdr-server` + `crates/sdr-core`):** Built on Axum + Tokio with bundled SQLite (`rusqlite` in `WAL` mode) and the compiled Vite/React SPA embedded directly into the binary via `rust-embed`. Zero Python or Node.js runtime is required on the deployment host.
2. **Wideband RTL-SDR IQ Ingest (`rtl_sdr`):** Captures raw 8-bit interleaved unsigned IQ at the configured sample rate (default `2.048 MSPS`) and feeds two concurrent branches:
   - **NovaSDR-Style RF Waterfall (`rustfft` + `zstd`):** Computes Hann-windowed complex FFTs quantized to `u8` dB bins (`zstd`-compressed or raw) and streams binary `0x02` frames over `/ws/live` for real-time 60 FPS waterfall rendering with hover frequency readout and click-to-focus/tune.
   - **Parallel Multi-Channel NCO/DSP Pipelines (`1–3` sub-channels):** Frequency-shifts each active sub-channel out of the wideband IQ capture using a complex NCO, low-pass decimates to audio baseband, and demodulates independently (`AM`, `NFM`, `WFM`, `USB`, `LSB`).
3. **Zero-Truncation Squelch & Pre-Roll Engine:** Each sub-channel maintains its own `VoiceBandpassFilter` (300–3200 Hz), `AudioRingBuffer` pre-roll (100–1000 ms), and `SquelchEvaluator` (`CLOSED` / `OPEN` / `CLOSING` hang time + squelch-tail suppression) so overlapping calls across channels are recorded concurrently without truncating callsigns.
4. **Dahua / Hikvision NVR Control Room UI (`frontend/`):** 3-column desktop control room (`ChannelSidebar`, `WaterfallMonitor` + `TimelineScrubber` + `PlaybackControls`, and `CallLogPanel`) with Dual Theme support (**Night Mode** default and **Light Mode**).

---

## Key Features

- **1–3 Simultaneous Sub-Channels per Preset:** Monitor and independently record up to 3 frequencies simultaneously within a single RTL-SDR dongle's usable passband (`0.85 * sample_rate`, e.g. ~1.74 MHz at `2.048 MSPS`), with automatic DC-spike-safe tuner placement (`±15 kHz` guard).
- **Live Wideband RF Waterfall & Spectrum:** Interactive HTML5 Canvas waterfall + real-time spectrum strip with selectable colormaps (`Turbo`, `Viridis`, `Plasma`, `Inferno`, `Grayscale`), configurable FFT size (`1024–8192`), FPS, auto-range or manual dB floor/ceiling, and `zstd` frame decompression (`fzstd`).
- **Channel Focus & Live Audio Monitor:** Click any channel slot (`CH 1–3`) or waterfall marker to switch live WebSocket binary PCM audio monitoring while all active slots continue background squelch recording.
- **One-Click Auto-Squelch Calibration:** Measures each channel's active noise floor and sets optimal squelch thresholds automatically.
- **24-Hour Zoomable Timeline Scrubber:** HTML5 Canvas timeline with `24h`, `6h`, `1h`, and `15m` zoom presets, mouse-wheel zooming, playhead scrubbing, and click-to-play call blocks.
- **Continuous Playback & Instant Stop:** Transport controls (`Prev`, `Play/Pause`, `Next`), continuous auto-play across the daily archive, Web Audio API DSP voice bandpass filtering (`300–3000 Hz`), and instant stop (`■`) per call card.
- **Dual Theme (Night / Light Mode):** Operator-optimized Dahua/Hikvision Night Mode (`#0b0f14` / `#121820` / `#0088cc`) and high-contrast Light Mode (`#f1f5f9` / `#ffffff` / `#0284c7`), toggleable from the top bar or Settings -> Interface.
- **Pure-Rust Audio Archiving + Optional FFmpeg Compression:** Supports native `wav` and `flac` (`flacenc`) plus `opus` / `mp3` via `ffmpeg`, stored in server-timezone `YYYY-MM-DD` directories with HTTP `206 Partial Content` byte-range seeking.
- **Star Protection & Hourly Retention:** Background retention worker automatically prunes expired unstarred recordings or applies FIFO disk-quota eviction while permanently protecting starred transmissions (`is_starred = 1`).

---

## Default Credentials & CLI

The server initializes an administrator account on first startup (configurable via `DEFAULT_ADMIN_USERNAME` and `DEFAULT_ADMIN_PASSWORD`):

| Field | Default Value |
|---|---|
| **Username** | `admin` |
| **Password** | `12345` |

### Binary CLI Flags

```bash
sdr-recorder [OPTIONS]
```

| Flag | Description | Default |
|---|---|---|
| `--host <HOST>` | Bind IP address | `SDR_HOST` or `0.0.0.0` |
| `--port <PORT>` | Bind TCP port | `SDR_PORT` or `8000` |
| `--reset-password` | Reset admin password to `DEFAULT_ADMIN_PASSWORD` (`12345`) and exit | `false` |

> *Tip: You can also change the password in the Web UI via `Settings -> Password`, and enable "Remember me for 30 days" on the login screen.*

---

## Comprehensive Installation Guide

### 1. System Prerequisites & RTL-SDR Driver Setup (Mandatory)

Before using an RTL-SDR USB dongle on any Linux host (bare metal or Docker), blacklist the kernel DVB-T TV driver and grant non-root USB permissions:

#### A. Blacklist Default Kernel DVB-T Drivers
```bash
echo 'blacklist dvb_usb_rtl28xxu' | sudo tee /etc/modprobe.d/blacklist-rtlsdr.conf
sudo rmmod dvb_usb_rtl28xxu 2>/dev/null || true
```

#### B. Setup Udev Rules (Non-Root USB Permissions)
```bash
sudo tee /etc/udev/rules.d/20-rtlsdr.rules << 'EOF'
SUBSYSTEM=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2838", GROUP="plugdev", MODE="0666"
SUBSYSTEM=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2832", GROUP="plugdev", MODE="0666"
EOF

sudo udevadm control --reload-rules && sudo udevadm trigger
```

#### C. Verify Hardware Connection
```bash
lsusb | grep -i rtl
rtl_test -t
```

---

### 2. Method A: Native Single-Binary Build & Run

#### Build Prerequisites
- Linux (x86_64 or ARM64 / Raspberry Pi OS 64-bit)
- Rust toolchain (`rustup` / `cargo` stable)
- Node.js 20+ & npm (only required at build time so `frontend/dist` can be embedded)
- Runtime tools: `rtl-sdr` (`rtl_sdr`, `rtl_test`, `rtl_biast`), `ffmpeg`, `usbutils`

#### Step 1: Install System Packages
```bash
sudo apt-get update
sudo apt-get install -y build-essential rtl-sdr ffmpeg usbutils nodejs npm git
```

#### Step 2: Clone & Configure Environment
```bash
git clone https://github.com/aeroslubis/sdr-recorder.git
cd sdr-recorder
cp .env.example .env
# Edit JWT_SECRET, SDR_PORT, TZ, etc. as needed
```

#### Step 3: Build Frontend & Single Rust Binary
```bash
cd frontend
npm ci
npm run build
cd ..

cargo build --release --bin sdr-recorder
```
*(Or run `./scripts/start.sh`, which automatically builds `frontend/dist` and `target/release/sdr-recorder` if missing and launches the server.)*

#### Step 4: Run Directly or as a Systemd Service
```bash
./target/release/sdr-recorder --host 0.0.0.0 --port 8000
```

Example `/etc/systemd/system/sdr-recorder.service`:
```ini
[Unit]
Description=SDR-Recorder NVR v2
After=network.target

[Service]
Type=simple
User=sdr
WorkingDirectory=/opt/sdr-recorder
ExecStart=/opt/sdr-recorder/sdr-recorder --host 0.0.0.0 --port 8000
Restart=always
RestartSec=5
Environment=SDR_STORAGE_DIR=/opt/sdr-recorder/storage
Environment=TZ=Asia/Jayapura

[Install]
WantedBy=multi-user.target
```

Access the Web UI at `http://localhost:8000` with `admin` / `12345`.

---

### 3. Method B: Using Docker Run

#### Run Pre-Built Image from GitHub Container Registry:
```bash
mkdir -p storage

docker run -d \
  --name sdr-recorder \
  --restart unless-stopped \
  -p 8000:8000 \
  --privileged \
  -v /dev/bus/usb:/dev/bus/usb \
  -v "$(pwd)/storage:/app/storage" \
  -v /etc/localtime:/etc/localtime:ro \
  -e TZ=Asia/Jayapura \
  -e JWT_SECRET=change-this-to-a-secure-random-string \
  ghcr.io/aeroslubis/sdr-recorder:latest
```

#### Or Build the Multi-Stage Image Locally:
```bash
docker build -t sdr-recorder:local .
docker run -d \
  --name sdr-recorder \
  --restart unless-stopped \
  -p 8000:8000 \
  --privileged \
  -v /dev/bus/usb:/dev/bus/usb \
  -v "$(pwd)/storage:/app/storage" \
  -v /etc/localtime:/etc/localtime:ro \
  -e TZ=Asia/Jayapura \
  sdr-recorder:local
```

---

### 4. Method C: Using Docker Compose (Recommended)

The included `docker-compose.yml` configures persistent `./storage:/app/storage`, USB device pass-through (`/dev/bus/usb`), timezone sync, and environment defaults matching `AppConfig`:

```bash
cp .env.example .env
# Edit .env (especially JWT_SECRET and TZ)
docker compose up -d
docker compose logs -f
curl http://localhost:8000/api/health
```

---

## Wideband Multi-Channel & Waterfall Engine

- **Preset Groups:** Presets can hold 1 to 3 sub-channels (`frequencies_json` + legacy single-frequency fallback) with per-slot label, frequency (`Hz`), modulation (`AM`, `NFM`, `WFM`, `USB`, `LSB`), and squelch threshold (`dBFS`).
- **Span & Category Validation:**
  - Maximum RF frequency: `450.000 MHz`
  - `Airband`: `108.000 – 137.000 MHz`
  - `Ham`: `144.000 – 148.000 MHz` (2m) or `420.000 – 450.000 MHz` (70cm)
  - Combined occupied passband span must fit inside `0.85 * sample_rate` (usable RTL-SDR bandwidth after edge rolloff).
- **DC-Spike-Safe Center Tuning:** `compute_tuner_center()` automatically searches candidate center offsets so every sub-channel stays outside `±15 kHz` of the RTL-SDR tuner DC spike while remaining inside the usable passband.
- **Waterfall Settings (`Settings -> Waterfall`):** Configure `waterfall_fft_size` (`1024`, `2048`, `4096`, `8192`), `waterfall_size`, `waterfall_compression` (`zstd` / `none`), `waterfall_fps`, `waterfall_colormap`, `waterfall_min_db`, `waterfall_max_db`, `waterfall_auto_range`, and `waterfall_brightness_offset`.

---

## Hardware SDR Configuration & Disconnect Safeguards

Accessible via **Settings -> Dongle**:
- **Device Selection:** Enumerates connected RTL2832U dongles via `rtl_test`.
- **Sample Rate:** Wideband IQ capture rate (default `2048000` Hz / `2.048 MSPS`).
- **Frequency Calibration (PPM Offset):** Crystal error correction (`-100` to `+100` PPM).
- **RF Gain Modes:** `manual` (R820T/R828D gain steps `0.0–49.6 dB`) or `auto` AGC.
- **Hardware Bias-Tee (4.5V DC):** Controlled via `rtl_biast` for active LNA/GPS antennas (RTL-SDR Blog V3/V4).
- **Direct Sampling:** `0` (Quadrature), `1` (I-branch HF), `2` (Q-branch HF).
- **USB Disconnect & Recovery:** On `rtl_sdr` EOF/failure, active recordings flush cleanly, WebSocket telemetry reports `hardware_connected: false` (`● OFFLINE`), the UI surfaces the **No Device Detected** modal, and `IngestEngine` polls every `1.5 s` to resume automatically when reconnected. All lifecycle events are written to `stdout` and rotating `storage/logs/dongle.log`.

---

## 24-Hour Timeline Scrubber & Continuous Playback

- **Zoom Presets & Scrubbing:** Inspect `24h`, `6h`, `1h`, or `15m` windows via buttons or mouse wheel, and drag the playhead across the Canvas timeline.
- **Historical Calendar Picker:** Dates containing recordings are marked in the date selector (`GET /api/recordings/active-dates`).
- **HTTP 206 Byte-Range Streaming:** `GET /api/recordings/{id}/audio` supports `Range: bytes=start-end` for instant seeking and `?download=true` for file download.

---

## Storage Auto-Retention Engine

The hourly `retention_worker` task enforces:
1. **Age Expiration:** Deletes unstarred (`is_starred = 0`) transmissions older than `retention_days` (default `14`).
2. **Disk Quota FIFO Purge:** When filesystem utilization exceeds `max_disk_usage_percent` (default `90%`), deletes oldest unstarred transmissions in FIFO order until utilization drops below `80%`.
3. **Star Protection:** Starred transmissions (`is_starred = 1`) are never removed by automated retention.

---

## API Reference

### Health & Authentication
- `GET /api/health` — Server & hardware readiness (`status`, `hardware_connected`, `is_running`, `requirements_ok`)
- `POST /api/auth/login` — Authenticate (`username`, `password`, `remember_me`) -> JWT Bearer token
- `GET /api/auth/me` — Current authenticated user profile
- `POST /api/auth/logout` — Revoke active JWT token
- `POST /api/auth/change-password` — Update admin password

### Radio, Multi-Channel & Hardware
- `GET /api/radio/devices` — Enumerated RTL-SDR USB devices
- `GET /api/radio/status` — Tuner status, active sub-channels, focused slot, dongle config
- `POST /api/radio/tune` — Tune single frequency or 1–3 sub-channel group
- `POST /api/radio/activate-channel/{id}` — Activate a saved preset channel group
- `PUT /api/radio/channels` — Update active sub-channels (`1–3` slots)
- `POST /api/radio/focus` — Switch live audio monitor focus slot (`0–2`, corresponding to `CH 1–3`)
- `POST /api/radio/auto-squelch` — Auto-calibrate squelch threshold(s)
- `POST /api/radio/restart` — Restart `rtl_sdr` ingest (`USBDEVFS_RESET` when applicable)
- `POST /api/radio/dongle-config` — Update dongle parameters (gain, PPM, bias-tee, direct sampling, sample rate)
- `GET /api/radio/presets`, `POST /api/radio/presets`, `PUT /api/radio/presets/{id}`, `DELETE /api/radio/presets/{id}` — Preset CRUD

### Recordings & NVR Archive
- `GET /api/recordings` — Filtered, paginated transmission archive (`date`, `frequency`/`frequency_hz`, `starred`, `q`, `limit`, `offset`)
- `GET /api/recordings/timeline?date=YYYY-MM-DD` — 24h timeline intervals
- `GET /api/recordings/active-dates?month=YYYY-MM` — Calendar dates with recordings
- `GET /api/recordings/{id}/audio` — Audio stream (`Range` HTTP 206 + `?download=true`)
- `POST /api/recordings/{id}/star` — Toggle star protection
- `POST /api/recordings/{id}/notes` — Update call notes
- `DELETE /api/recordings/{id}` — Delete transmission & audio file

### System & Live WebSocket
- `GET /api/system/stats` — Hardware state, CPU, RAM, and storage disk usage
- `GET /api/system/time` — Server clock and timezone info
- `GET /api/system/settings`, `POST /api/system/settings` — Retention, recording DSP, timezone, and waterfall settings
- `WS /ws/live` (alias `/live`) — Real-time JSON telemetry (`~10 Hz`), `0x01` binary PCM audio frames, and `0x02` binary RF waterfall frames

---

## Automated Testing & Linting

```bash
# 1. Frontend unit tests, TypeScript strict check, and production bundle
cd frontend
npm test -- --run
npx tsc --noEmit
npm run build
cd ..

# 2. Rust workspace tests & clippy
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# 3. Release binary build
cargo build --release --bin sdr-recorder
```

---

## Troubleshooting & FAQs

### 1. `usb_claim_interface error -6` or Device Busy
- **Cause:** Linux loaded the kernel DVB-T driver (`dvb_usb_rtl28xxu`).
- **Solution:**
  ```bash
  echo 'blacklist dvb_usb_rtl28xxu' | sudo tee /etc/modprobe.d/blacklist-rtlsdr.conf
  sudo rmmod dvb_usb_rtl28xxu 2>/dev/null || true
  ```
  Unplug and re-plug the USB dongle.

### 2. Web UI Displays `● OFFLINE` or No SDR Hardware Connected
- Verify the dongle is visible on the host (`lsusb | grep -i rtl` and `rtl_test -t`).
- In Docker Compose, confirm `privileged: true` and `- /dev/bus/usb:/dev/bus/usb` are configured.
- Open **Settings -> Dongle** and click **Restart Device** (or inspect `storage/logs/dongle.log`).

### 3. Audio Format Compression (`opus` / `mp3`) Fallback
- `wav` and `flac` are encoded in pure Rust (`hound`, `flacenc`).
- `opus` and `mp3` invoke `ffmpeg`; ensure `ffmpeg` is installed on the host or use the provided Docker image.
