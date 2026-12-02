//! Axum HTTP/WebSocket server and REST API for SDR-Recorder NVR v2.

pub mod app;
pub mod auth;
pub mod error;
pub mod ingest;
pub mod retention_worker;
pub mod routes;
pub mod state;
pub mod static_ui;
pub mod ws;
