//! Embedded React/Vite static UI served via `rust-embed` with `/api/*` & `/ws/*` 404 guards.

use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rust_embed::RustEmbed;
use serde_json::json;

#[derive(RustEmbed)]
#[folder = "../../frontend/dist"]
struct FrontendAssets;

/// Serve embedded frontend assets or `index.html` SPA fallback, returning JSON `404` for `/api/*` and `/ws/*`.
pub async fn static_handler(uri: Uri) -> Response {
    let trimmed = uri.path().trim_start_matches('/');
    if is_unmatched_backend_path(trimmed) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "detail": "Not Found" })),
        )
            .into_response();
    }

    let requested = if trimmed.is_empty() {
        "index.html"
    } else {
        trimmed
    };

    if let Some(asset) = FrontendAssets::get(requested) {
        return build_asset_response(requested, asset.data.into_owned());
    }

    // SPA client-side routing fallback to index.html for non-API/WS routes.
    if let Some(index) = FrontendAssets::get("index.html") {
        return build_asset_response("index.html", index.data.into_owned());
    }

    (
        StatusCode::NOT_FOUND,
        Json(json!({ "detail": "Not Found" })),
    )
        .into_response()
}

fn is_unmatched_backend_path(trimmed: &str) -> bool {
    trimmed == "api" || trimmed.starts_with("api/") || trimmed == "ws" || trimmed.starts_with("ws/")
}

fn build_asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;

    if let Ok(content_type) = HeaderValue::from_str(mime.as_ref()) {
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, content_type);
    }

    let cache_control = if path == "index.html" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    response
}
