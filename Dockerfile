# ========================================================
# Stage 1: Build Frontend (Vite + React + TypeScript + Tailwind)
# ========================================================
FROM node:20-slim AS frontend-builder
WORKDIR /app/frontend

# Cache npm dependencies
COPY frontend/package*.json ./
RUN npm ci

# Copy frontend source and compile static production bundle
COPY frontend/ ./
RUN npm run build

# ========================================================
# Stage 2: Build Rust Single-Binary Server (rust-embed + bundled SQLite)
# ========================================================
FROM rust:1-bookworm AS rust-builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
COPY --from=frontend-builder /app/frontend/dist ./frontend/dist

RUN cargo build --release --locked --bin sdr-recorder

# ========================================================
# Stage 3: Minimal Runtime Container (RTL-SDR + FFmpeg)
# ========================================================
FROM debian:bookworm-slim

ENV DEBIAN_FRONTEND=noninteractive \
    SDR_STORAGE_DIR=/app/storage \
    SDR_HOST=0.0.0.0 \
    SDR_PORT=8000

WORKDIR /app

# Install runtime dependencies:
# - rtl-sdr: RTL2832U CLI tools (rtl_sdr, rtl_test, rtl_biast)
# - ffmpeg: Optional audio compression for opus/mp3
# - ca-certificates, tzdata, usbutils, curl: TLS, timezone sync, USB diagnostics, healthcheck
RUN apt-get update && apt-get install -y --no-install-recommends \
    rtl-sdr \
    ffmpeg \
    ca-certificates \
    tzdata \
    usbutils \
    curl \
    && rm -rf /var/lib/apt/lists/*

# Copy compiled single binary from rust-builder
COPY --from=rust-builder /app/target/release/sdr-recorder /usr/local/bin/sdr-recorder

# Prepare persistent runtime storage directory
RUN mkdir -p /app/storage/recordings

EXPOSE 8000

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8000/api/health || exit 1

CMD ["sdr-recorder"]
