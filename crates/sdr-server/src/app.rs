//! Axum router assembly, `/api/health`, `/ws/live`, CORS middleware, and embedded static UI fallback.

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tower_http::cors::{Any, CorsLayer};

use crate::routes;
use crate::state::AppState;
use crate::static_ui;
use crate::ws;

/// Build the Axum application router with CORS, `/api/health`, REST/WS routers, and embedded SPA fallback.
pub fn build_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/api/health", get(health_check))
        .route("/ws/live", get(ws::live::ws_handler))
        .route("/live", get(ws::live::ws_handler))
        .nest("/api/auth", routes::auth::router())
        .nest("/api/radio", routes::radio::router())
        .nest("/api/recordings", routes::recordings::router())
        .nest("/api/system", routes::system::router())
        .fallback(static_ui::static_handler)
        .layer(cors)
        .with_state(state)
}

async fn health_check(State(state): State<AppState>) -> impl IntoResponse {
    let status = state.receiver.status().await;
    Json(json!({
        "status": "ok",
        "hardware_connected": status.hardware_connected,
        "is_running": status.is_running,
        "requirements_ok": true,
    }))
}
