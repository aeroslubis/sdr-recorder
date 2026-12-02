//! Unified HTTP error mapping matching FastAPI `{"detail": ...}` responses.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use sdr_core::dsp::planner::ValidationError;
use serde_json::json;

/// Structured API error converted into HTTP status codes and JSON payloads.
#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    Unauthorized(String),
    NotFound(String),
    RangeNotSatisfiable(u64),
    ServiceUnavailable(String),
    Internal(anyhow::Error),
}

impl ApiError {
    /// Construct a `400 Bad Request` error.
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    /// Construct a `401 Unauthorized` error.
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::Unauthorized(msg.into())
    }

    /// Construct a `404 Not Found` error.
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }
}

impl From<ValidationError> for ApiError {
    fn from(err: ValidationError) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(err: anyhow::Error) -> Self {
        Self::Internal(err)
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Internal(anyhow::Error::new(err))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::BadRequest(msg) => {
                (StatusCode::BAD_REQUEST, Json(json!({ "detail": msg }))).into_response()
            }
            Self::Unauthorized(msg) => {
                let mut resp =
                    (StatusCode::UNAUTHORIZED, Json(json!({ "detail": msg }))).into_response();
                resp.headers_mut()
                    .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
                resp
            }
            Self::NotFound(msg) => {
                (StatusCode::NOT_FOUND, Json(json!({ "detail": msg }))).into_response()
            }
            Self::RangeNotSatisfiable(file_size) => {
                let mut resp = (
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    Json(json!({ "detail": "Requested range not satisfiable" })),
                )
                    .into_response();
                if let Ok(val) = HeaderValue::from_str(&format!("bytes */{file_size}")) {
                    resp.headers_mut().insert(header::CONTENT_RANGE, val);
                }
                resp.headers_mut().insert(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    HeaderValue::from_static("Content-Range, Accept-Ranges, Content-Length"),
                );
                resp
            }
            Self::ServiceUnavailable(msg) => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "detail": msg })),
            )
                .into_response(),
            Self::Internal(err) => {
                tracing::error!(error = ?err, "internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "detail": "Internal server error" })),
                )
                    .into_response()
            }
        }
    }
}
