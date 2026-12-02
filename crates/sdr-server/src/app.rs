//! Axum router assembly, `/api/health`, CORS middleware, and JSON 404 fallback.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tower_http::cors::{Any, CorsLayer};

use crate::routes;
use crate::state::AppState;

/// Build the Axum application router with CORS, `/api/health`, REST sub-routers, and JSON `404` fallback.
pub fn build_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/api/health", get(health_check))
        .nest("/api/auth", routes::auth::router())
        .nest("/api/radio", routes::radio::router())
        .nest("/api/recordings", routes::recordings::router())
        .nest("/api/system", routes::system::router())
        .fallback(not_found_json)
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

async fn not_found_json() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "detail": "Not Found" })),
    )
}
