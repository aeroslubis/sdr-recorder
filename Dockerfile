# ========================================================
# Stage 1: Build Frontend (Node Alpine + Vite + React)
# ========================================================
FROM node:20-alpine AS frontend-builder
WORKDIR /app/frontend

COPY frontend/package*.json ./
RUN npm ci

COPY frontend/ ./
RUN npm run build

# ========================================================
# Stage 2: Build Stripped Rust Binary (musl + rust-embed)
# ========================================================
FROM rust:1-alpine AS rust-builder
WORKDIR /app

RUN apk add --no-cache build-base

COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
COPY --from=frontend-builder /app/frontend/dist ./frontend/dist

RUN cargo build --release --locked --bin sdr-recorder

# ========================================================
# Stage 3: Minimal Alpine Runtime (RTL-SDR + FFmpeg)
# ========================================================
FROM alpine:3.21

ENV SDR_STORAGE_DIR=/app/storage \
    SDR_HOST=0.0.0.0 \
    SDR_PORT=8000

WORKDIR /app

# Install minimal runtime tools without apk cache (`busybox wget` handles HEALTHCHECK)
RUN apk add --no-cache \
    rtl-sdr \
    ffmpeg \
    usbutils \
    tzdata \
    ca-certificates \
    && mkdir -p /app/storage/recordings

COPY --from=rust-builder /app/target/release/sdr-recorder /usr/local/bin/sdr-recorder

EXPOSE 8000

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD wget -qO /dev/null http://127.0.0.1:8000/api/health || exit 1

CMD ["sdr-recorder"]
