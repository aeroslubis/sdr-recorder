# SDR-Recorder v2

<p align="center">
  <img src="docs/assets/logo.svg" alt="SDR-Recorder Logo" width="140" />
</p>

Single-binary **Rust + React** 24/7 radio monitoring and recording system for RTL-SDR (`Airband` & `VHF/UHF`). Captures wideband IQ continuously, demodulates and records up to 3 sub-channels concurrently with squelch pre-roll, and serves an embedded Web UI for live audio, RF waterfall monitoring, and 24-hour timeline playback.

---

## Architecture Highlights

- **Single Binary (`sdr-recorder`):** Axum + Tokio server with bundled SQLite (`WAL` mode) and compiled React SPA embedded via `rust-embed`. No Python or Node.js runtime is needed to run the built binary.
- **Wideband DSP Engine (`crates/sdr-core`):** Streams `2.048 MSPS` (default) from `rtl_sdr` and feeds:
  - **1–3 Concurrent Sub-Channels (`AM`, `NFM`, `WFM`, `USB`, `LSB`):** Independent NCO frequency shifting, CIC-3 + polyphase FIR decimation, hybrid squelch, pre-roll ring buffer, and auto-focus to the active speaking channel.
  - **RF Waterfall:** 4-term Blackman-Harris FFT (`4096–65536`), server-side zoom slicing (`1x–16x`), `zstd` frame compression, percentile auto-range, ADC clipping detection, and automatic FFT sleep when no WebUI client is connected.
- **Low-Bandwidth Live Monitor:** While squelch is open, live audio is sent as G.711 μ-law at `8 kHz` (~64 kbps) and the browser decodes it with WebAudio, so monitoring stays usable over WireGuard/WAN links. The existing `0x01` 24 kHz PCM frame format remains supported as a fallback for older servers. During active speech the waterfall frame rate is capped at `8 FPS` and telemetry is slowed to `250 ms` so audio keeps priority; recordings are unaffected and still use full quality.
- **Archiving & Retention:** Pure-Rust `wav` / `flac` (`hound`, `flacenc`) plus optional `opus` / `mp3` via `ffmpeg`. Hourly background retention purges expired calls and enforces the disk quota.

---

## Dependencies

### Runtime (Running Pre-Built Binary / Docker)
- **Linux (`x86_64` / `ARM64`)** with kernel DVB-T module blacklisted and USB permissions configured (see Step 1 below)
- **`rtl-sdr`** (`rtl_sdr`, `rtl_test`, `rtl_biast`) — required for dongle IQ ingest and control
- **`ffmpeg`** — optional, required only for `opus` / `mp3` recording compression (falls back to `wav` if missing)
- **`usbutils`** (`lsusb`), **`tzdata`**, **`ca-certificates`** — USB diagnostics, timezone sync, TLS

### Build Time Only (Compiling from Source)
- **Rust stable** (`rustup` / `cargo`) + `build-essential`
- **Node.js 20+ & `npm`** (builds `frontend/dist` embedded into the binary)

---

## Step 1: Host RTL-SDR Setup (Mandatory on Linux)

Blacklist the kernel DVB-T TV driver and grant non-root USB access before starting natively or via Docker:

```bash
echo 'blacklist dvb_usb_rtl28xxu' | sudo tee /etc/modprobe.d/blacklist-rtlsdr.conf
sudo rmmod dvb_usb_rtl28xxu 2>/dev/null || true

sudo tee /etc/udev/rules.d/20-rtlsdr.rules << 'EOF'
SUBSYSTEM=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2838", GROUP="plugdev", MODE="0666"
SUBSYSTEM=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2832", GROUP="plugdev", MODE="0666"
EOF
sudo udevadm control --reload-rules && sudo udevadm trigger

# Verify dongle detection
rtl_test -t
```

---

## Installation & Starting the App

### Option A: Docker Compose (Recommended)

Docker images already include `rtl-sdr`, `ffmpeg`, and the pre-built `sdr-recorder` binary:

```bash
cp .env.example .env
# Edit .env (set a strong JWT_SECRET and your TZ, e.g. Asia/Jakarta)
docker compose up -d
docker compose logs -f
```

### Option B: Build & Run Natively from Source

1. **Install system runtime packages & build tools:**
   ```bash
   sudo apt-get update
   sudo apt-get install -y build-essential rtl-sdr ffmpeg usbutils git curl tzdata
   ```
   Install **Rust stable** via `rustup` and **Node.js 20+** (distro `apt` Node packages on older Debian/Ubuntu may be older than v20):
   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

2. **Configure environment:**
   ```bash
   cp .env.example .env
   # Edit JWT_SECRET, SDR_PORT, TZ, etc.
   ```

3. **Build frontend & single Rust binary:**
   ```bash
   cd frontend && npm ci && npm run build && cd ..
   cargo build --release --locked --bin sdr-recorder
   ```

4. **Start the server directly:**
   ```bash
   ./target/release/sdr-recorder --host 0.0.0.0 --port 8000
   ```

### Default Login & CLI Options

- **Web UI:** `http://localhost:8000`
- **Default Login:** `admin` / `12345`

```bash
sdr-recorder [--host 0.0.0.0] [--port 8000] [--reset-password]
```

| Flag | Description | Default |
|---|---|---|
| `--host <HOST>` | Bind IP address | `SDR_HOST` or `0.0.0.0` |
| `--port <PORT>` | Bind TCP port | `SDR_PORT` or `8000` |
| `--reset-password` | Reset `DEFAULT_ADMIN_USERNAME` password to `DEFAULT_ADMIN_PASSWORD` and exit | `false` |

### Systemd Example (Native Deployment)

Copy `target/release/sdr-recorder` (and `.env` if used) to `/opt/sdr-recorder`:

```ini
[Unit]
Description=SDR-Recorder v2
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

---

## Core Operational Notes

- **Channel Presets & Validation:** Save 1–3 sub-channels per preset within `0.85 * sample_rate` (max `450.000 MHz`; `Airband` `108–137 MHz`; `Ham` `144–148` / `420–450 MHz`). A channel has one shared mode (`AM`, `NFM`, `WFM`, `USB`, `LSB`) and one shared squelch threshold that apply to every frequency in the channel. Tuner center automatically avoids the `±15 kHz` DC spike.
- **Channel Squelch:** The sidebar squelch slider and Auto-Squelch adjust the shared threshold for all frequencies in the active channel; there is no per-sub-channel focus control.
- **Waterfall Display:** Display-only canvas with no toolbar controls, panning, or zoom gestures. The viewport automatically fits the configured channel frequencies and centers the span when several frequencies are active. Configure colormap, auto range, min/max dB, brightness, contrast, and FPS in **Settings -> Waterfall**, along with `waterfall_fft_size` (`4096`–`65536`), `waterfall_size`, `zstd` compression, and **Remove DC Spike** (with an adjustable suppression width in Hz) to hide the persistent RTL-SDR local-oscillator spur at the tuner center.
- **Live Audio over Slow Links:** The WebSocket live stream uses binary tagged frames: `0x01` = 24 kHz PCM (legacy fallback), `0x02` = compressed waterfall, and `0x03` = 8 kHz G.711 μ-law audio. The browser keeps a short jitter buffer (resynchronizing above ~1 s of backlog), which absorbs WireGuard latency without building unbounded delay. Rebuild/redeploy the server binary after upgrading so both sides speak the `0x03` format; the frontend still accepts `0x01` from older servers.
- **Dongle Settings (`Settings -> Dongle`):** Configure device index, sample rate (`2048000` default), `RF Gain` (`manual` or `auto`), direct `PPM Offset` (`-100..100`), hardware `Bias-Tee`, and `Direct Sampling`. Hardware disconnects flush active recordings and auto-retry every `1.5 s`, logging to `stdout` and `storage/logs/dongle.log`.

---

## Development (Hot Reload)

For day-to-day development, run the backend and the Vite dev server together:

```bash
./scripts/dev.sh
```

This starts:

- Rust backend at `http://127.0.0.1:8000`, bound to `0.0.0.0:8000` (debug build, incremental recompiles)
- Vite at `http://localhost:3000`, bound to `0.0.0.0:3000`, with hot module replacement

Open `http://localhost:3000` and log in with `admin` / `12345`. Vite proxies `/api` and `/ws` to the backend, so you do **not** need to run `npm run build` or rebuild the Rust binary when changing frontend code. Press `Ctrl+C` to stop both servers.

Both servers bind to `0.0.0.0`, so other computers on the LAN can open `http://<server-lan-ip>:3000` for the UI, or `http://<server-lan-ip>:8000` for direct API/WebSocket access (the script prints these addresses when it starts). Allow both TCP ports through the host firewall if needed:

```bash
sudo ufw allow 3000/tcp
sudo ufw allow 8000/tcp
```

Only expose the dev servers on networks you trust.

If you prefer separate terminals:

```bash
cargo run --bin sdr-recorder -- --host 0.0.0.0 --port 8000   # terminal 1 (backend)
cd frontend && npm run dev                                   # terminal 2 (frontend, binds 0.0.0.0)
```

Only run `npm run build` when producing the embedded production binary.

---

## Development Checks

```bash
# Frontend tests, strict TypeScript check, and production bundle
cd frontend && npm test -- --run && npx tsc --noEmit && npm run build && cd ..

# Rust workspace tests, clippy, and release binary
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --bin sdr-recorder
```

---

## Troubleshooting

- **`usb_claim_interface error -6` / device busy:** Blacklist and unload `dvb_usb_rtl28xxu` (Step 1), then replug the USB dongle.
- **Web UI shows `NO SDR DEVICE` / `SDR HARDWARE OFFLINE`:** Check `lsusb | grep -i rtl` and `rtl_test -t`, verify Docker has `privileged: true` + `/dev/bus/usb`, or inspect `storage/logs/dongle.log`.
- **Strong RF signals clip the RTL-SDR ADC:** Nearby signals can drive the 8-bit ADC into clipping (`0`/`255`). Lower **RF Gain** in **Settings -> Dongle** (manual mode, e.g. `15.7–28.0 dB`).
- **`opus`/`mp3` saves as `.wav`:** Install `ffmpeg` on the host so encoder conversion runs cleanly.
