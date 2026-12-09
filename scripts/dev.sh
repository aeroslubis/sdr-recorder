#!/usr/bin/env bash
set -euo pipefail

# Run the Rust backend and the Vite dev server together for fast local development.
#
# - Frontend changes hot-reload through Vite (no `npm run build` needed).
# - Vite proxies `/api` and `/ws` to the backend on port 8000.
# - Rust changes only rebuild/restart the backend.
# - Both servers bind to 0.0.0.0 so other computers on the LAN can connect.
#
# Usage:
#   ./scripts/dev.sh
#
# Open http://localhost:3000 (not :8000) and log in with admin / 12345.

PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$PROJECT_ROOT"

# Make cargo available when the script is run from a minimal shell.
if ! command -v cargo >/dev/null 2>&1 && [ -d "$HOME/.cargo/bin" ]; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

if ! command -v cargo >/dev/null 2>&1; then
    echo "[ERROR] cargo not found. Install Rust from https://rustup.rs." >&2
    exit 1
fi

if ! command -v npm >/dev/null 2>&1; then
    echo "[ERROR] npm not found. Install Node.js 20+." >&2
    exit 1
fi

if [ ! -d "$PROJECT_ROOT/frontend/node_modules" ]; then
    echo "[*] frontend/node_modules missing; installing dependencies..."
    if [ -f "$PROJECT_ROOT/frontend/package-lock.json" ]; then
        (cd "$PROJECT_ROOT/frontend" && npm ci)
    else
        (cd "$PROJECT_ROOT/frontend" && npm install)
    fi
fi

BACKEND_PID=""
FRONTEND_PID=""
USE_PROCESS_GROUPS=0
if command -v setsid >/dev/null 2>&1; then
    USE_PROCESS_GROUPS=1
fi

# Kill a process and, when started with setsid, its whole process group.
stop_tree() {
    local pid="$1"
    [ -n "$pid" ] || return 0
    if [ "$USE_PROCESS_GROUPS" = "1" ]; then
        kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
    else
        kill -TERM "$pid" 2>/dev/null || true
    fi
}

force_stop_tree() {
    local pid="$1"
    [ -n "$pid" ] || return 0
    if [ "$USE_PROCESS_GROUPS" = "1" ]; then
        kill -KILL -- "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null || true
    else
        kill -KILL "$pid" 2>/dev/null || true
    fi
}

cleanup() {
    trap - INT TERM EXIT
    echo
    echo "[*] Stopping dev servers..."
    stop_tree "$FRONTEND_PID"
    stop_tree "$BACKEND_PID"
    sleep 1
    force_stop_tree "$FRONTEND_PID"
    force_stop_tree "$BACKEND_PID"
    for pid in "$FRONTEND_PID" "$BACKEND_PID"; do
        if [ -n "$pid" ]; then
            wait "$pid" 2>/dev/null || true
        fi
    done
    echo "[✓] Dev servers stopped."
}
trap cleanup INT TERM EXIT

if [ "$USE_PROCESS_GROUPS" = "1" ]; then
    setsid cargo run --bin sdr-recorder -- --host 0.0.0.0 --port 8000 &
    BACKEND_PID=$!

    setsid bash -c 'cd "$1" && exec npm run dev' _ "$PROJECT_ROOT/frontend" &
    FRONTEND_PID=$!
else
    cargo run --bin sdr-recorder -- --host 0.0.0.0 --port 8000 &
    BACKEND_PID=$!

    (cd "$PROJECT_ROOT/frontend" && exec npm run dev) &
    FRONTEND_PID=$!
fi

LAN_IP="$(hostname -I 2>/dev/null | awk '{print $1}')"
if [ -z "$LAN_IP" ]; then
    LAN_IP="$(ip -4 route get 1.1.1.1 2>/dev/null \
        | awk '{for (i = 1; i <= NF; i++) if ($i == "src") { print $(i + 1); exit }}')"
fi

echo
echo "  Backend : http://127.0.0.1:8000  (bound to 0.0.0.0:8000, API + WebSocket)"
echo "  Frontend: http://localhost:3000  (bound to 0.0.0.0:3000, hot reload)"
if [ -n "$LAN_IP" ]; then
    echo "  LAN UI  : http://${LAN_IP}:3000  (from other computers)"
    echo "  LAN API : http://${LAN_IP}:8000  (direct backend access)"
fi
echo "  Login   : admin / 12345"
echo "  Stop    : Ctrl+C"
echo

# Stop everything as soon as either server exits (crash, Ctrl+C, etc.).
wait -n "$BACKEND_PID" "$FRONTEND_PID" || true
