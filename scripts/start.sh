#!/usr/bin/env bash
set -euo pipefail

# SDR-Recorder v2 unified Rust + React NVR launcher
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$PROJECT_ROOT"

if ! command -v cargo >/dev/null 2>&1 && [ -d "$HOME/.cargo/bin" ]; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

echo "=== SDR-Recorder NVR v2 Launcher ==="

# 1. Build frontend static bundle if missing or BUILD_FRONTEND=1 (embedded via rust-embed)
FRONTEND_DIST="$PROJECT_ROOT/frontend/dist"
if [ ! -f "$FRONTEND_DIST/index.html" ] || [ "${BUILD_FRONTEND:-0}" = "1" ]; then
    echo "[*] Building frontend static bundle with Vite..."
    if ! command -v npm >/dev/null 2>&1; then
        echo "[ERROR] npm not found and frontend/dist/index.html is missing!" >&2
        exit 1
    fi
    if [ ! -d "$PROJECT_ROOT/frontend/node_modules" ]; then
        (cd "$PROJECT_ROOT/frontend" && npm ci)
    fi
    (cd "$PROJECT_ROOT/frontend" && npm run build)
fi

# 2. Build release binary if missing or BUILD_BACKEND=1 (or when frontend was rebuilt)
BIN_PATH="$PROJECT_ROOT/target/release/sdr-recorder"
if [ ! -x "$BIN_PATH" ] || [ "${BUILD_BACKEND:-0}" = "1" ] || [ "${BUILD_FRONTEND:-0}" = "1" ]; then
    echo "[*] Building Rust release binary (sdr-recorder)..."
    if ! command -v cargo >/dev/null 2>&1; then
        echo "[ERROR] cargo not found in PATH!" >&2
        exit 1
    fi
    cargo build --release --bin sdr-recorder
fi

# 3. Port & Host configuration
HOST="${SDR_HOST:-0.0.0.0}"
PORT="${SDR_PORT:-8000}"

echo "[*] Starting SDR-Recorder NVR on http://${HOST}:${PORT}"
echo "[*] Default credentials: admin / 12345"

# 4. Launch single-binary Axum server
exec "$BIN_PATH" --host "$HOST" --port "$PORT" "$@"
