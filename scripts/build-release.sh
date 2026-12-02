#!/usr/bin/env bash
set -euo pipefail

# Build a standalone Linux release tarball (.tar.gz + SHA256SUMS.txt)
# containing the single statically-embedded `sdr-recorder` Rust binary, `.env.example`, and `README.md`.
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$PROJECT_ROOT"

if ! command -v cargo >/dev/null 2>&1 && [ -d "$HOME/.cargo/bin" ]; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

VERSION="${1:-${GITHUB_REF_NAME:-v2.0.0}}"
SAFE_VERSION="${VERSION//\//-}"
PACKAGE_NAME="sdr-recorder-${SAFE_VERSION}"
OUT_DIR="${PROJECT_ROOT}/dist"
STAGE_PARENT="$(mktemp -d)"
STAGE_DIR="${STAGE_PARENT}/${PACKAGE_NAME}"

cleanup() {
    rm -rf "$STAGE_PARENT"
}
trap cleanup EXIT

if [ "${SKIP_FRONTEND_BUILD:-0}" != "1" ]; then
    if command -v npm >/dev/null 2>&1; then
        echo "[*] Building frontend production bundle..."
        (cd "${PROJECT_ROOT}/frontend" && npm ci && npm run build)
    elif [ ! -f "${PROJECT_ROOT}/frontend/dist/index.html" ]; then
        echo "[ERROR] npm not found and frontend/dist/index.html is missing." >&2
        exit 1
    else
        echo "[*] npm not found; reusing existing frontend/dist bundle."
    fi
fi

if [ ! -f "${PROJECT_ROOT}/frontend/dist/index.html" ]; then
    echo "[ERROR] frontend/dist/index.html not found. Run 'cd frontend && npm run build' first." >&2
    exit 1
fi

if [ "${SKIP_RUST_BUILD:-0}" != "1" ]; then
    echo "[*] Building Rust release binary (sdr-recorder)..."
    cargo build --release --locked --bin sdr-recorder
fi

BIN_PATH="${PROJECT_ROOT}/target/release/sdr-recorder"
if [ ! -x "$BIN_PATH" ]; then
    echo "[ERROR] Release binary not found at ${BIN_PATH}." >&2
    exit 1
fi

echo "[*] Staging release package ${PACKAGE_NAME}..."
mkdir -p "$STAGE_DIR" "$OUT_DIR"

cp "$BIN_PATH" "${STAGE_DIR}/sdr-recorder"
chmod +x "${STAGE_DIR}/sdr-recorder"

for file in .env.example README.md; do
    if [ -f "${PROJECT_ROOT}/${file}" ]; then
        cp "${PROJECT_ROOT}/${file}" "${STAGE_DIR}/${file}"
    fi
done

TAR_PATH="${OUT_DIR}/${PACKAGE_NAME}.tar.gz"
SUMS_PATH="${OUT_DIR}/SHA256SUMS.txt"

rm -f "$TAR_PATH" "$SUMS_PATH"

echo "[*] Creating ${TAR_PATH}..."
tar -C "$STAGE_PARENT" -czf "$TAR_PATH" "$PACKAGE_NAME"

echo "[*] Generating ${SUMS_PATH}..."
(
    cd "$OUT_DIR"
    sha256sum "${PACKAGE_NAME}.tar.gz" > "$(basename "$SUMS_PATH")"
)

echo "[✓] Release artifacts created in ${OUT_DIR}:"
ls -lh "$TAR_PATH" "$SUMS_PATH"
