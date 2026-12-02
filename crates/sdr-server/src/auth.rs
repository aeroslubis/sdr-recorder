//! JWT issuance, validation, revocation, and Axum `AuthenticatedUser` extractor.

use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::{FromRequestParts, Query};
use axum::http::{header, request::Parts};
use chrono::{Duration, Utc};
use jsonwebtoken::{
    decode, encode, errors::ErrorKind, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use rusqlite::{params, OptionalExtension};
use sdr_core::config::AppConfig;
use sdr_core::db::open_connection;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::state::AppState;

static JTI_COUNTER: AtomicU64 = AtomicU64::new(1);

/// JWT payload claims compatible with v1 (`sub`, `user_id`, `exp`, `jti`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub user_id: i64,
    pub exp: usize,
    pub jti: String,
}

/// Authenticated user extracted from `Authorization: Bearer <token>` or `?token=<token>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthenticatedUser {
    pub id: i64,
    pub username: String,
    pub created_at: Option<String>,
    #[serde(skip_serializing)]
    pub raw_token: String,
}

#[derive(Debug, Deserialize)]
struct TokenQueryParam {
    token: Option<String>,
}

/// Create a signed HS256 JWT access token with 24h default TTL or 30d `remember_me` TTL.
pub fn create_access_token(
    username: &str,
    user_id: i64,
    remember_me: bool,
    config: &AppConfig,
) -> anyhow::Result<String> {
    let ttl = if remember_me {
        Duration::days(config.jwt_remember_expiration_days.max(1) as i64)
    } else {
        Duration::hours(config.jwt_expiration_hours.max(1) as i64)
    };
    let exp = (Utc::now() + ttl).timestamp().max(0) as usize;
    let seq = JTI_COUNTER.fetch_add(1, Ordering::Relaxed);
    let jti = format!(
        "{}-{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default(),
        seq
    );

    let claims = Claims {
        sub: username.to_string(),
        user_id,
        exp,
        jti,
    };

    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(config.jwt_secret.as_bytes()),
    )?;
    Ok(token)
}

/// Validate a JWT token against revocation state, signature, and expiration.
pub fn decode_token(token: &str, state: &AppState) -> Result<Claims, ApiError> {
    {
        let revoked = state
            .revoked_tokens
            .read()
            .expect("revoked_tokens lock poisoned");
        if revoked.contains(token) {
            return Err(ApiError::unauthorized("Token has been revoked"));
        }
    }

    let validation = Validation::new(Algorithm::HS256);
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(state.config.jwt_secret.as_bytes()),
        &validation,
    )
    .map_err(|err| match err.kind() {
        ErrorKind::ExpiredSignature => ApiError::unauthorized("Token has expired"),
        _ => ApiError::unauthorized("Could not validate credentials"),
    })?;

    Ok(data.claims)
}

/// Add a JWT token string to the in-memory revocation set.
pub fn revoke_token(token: &str, state: &AppState) {
    let mut revoked = state
        .revoked_tokens
        .write()
        .expect("revoked_tokens lock poisoned");
    revoked.insert(token.to_string());
}

/// Reset the configured admin user's password hash back to `config.default_admin_password`.
///
/// Returns an error if no user row matches `config.default_admin_username`.
pub fn reset_admin_password(config: &AppConfig) -> anyhow::Result<()> {
    let conn = open_connection(&config.db_path)?;
    let hash = bcrypt::hash(&config.default_admin_password, bcrypt::DEFAULT_COST)?;
    let updated = conn.execute(
        "UPDATE users SET password_hash = ?1 WHERE username = ?2",
        params![hash, &config.default_admin_username],
    )?;
    if updated == 0 {
        anyhow::bail!(
            "admin user '{}' not found in database",
            config.default_admin_username
        );
    }
    Ok(())
}

#[axum::async_trait]
impl FromRequestParts<AppState> for AuthenticatedUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let mut raw_token: Option<String> = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|val| val.to_str().ok())
            .and_then(|auth_header| {
                let mut split = auth_header.splitn(2, ' ');
                let scheme = split.next()?.trim();
                let creds = split.next()?.trim();
                if scheme.eq_ignore_ascii_case("bearer") && !creds.is_empty() {
                    Some(creds.to_string())
                } else {
                    None
                }
            });

        if raw_token.is_none() {
            if let Ok(Query(q)) = Query::<TokenQueryParam>::from_request_parts(parts, state).await {
                if let Some(tok) = q.token.filter(|t| !t.trim().is_empty()) {
                    raw_token = Some(tok);
                }
            }
        }

        let token = raw_token.ok_or_else(|| ApiError::unauthorized("Not authenticated"))?;
        let claims = decode_token(&token, state)?;
        if claims.sub.trim().is_empty() {
            return Err(ApiError::unauthorized("Invalid token payload"));
        }

        let conn = state.open_db()?;
        let row: Option<(i64, String, Option<String>)> = conn
            .query_row(
                "SELECT id, username, created_at FROM users WHERE username = ?1",
                params![&claims.sub],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        let (id, username, created_at) =
            row.ok_or_else(|| ApiError::unauthorized("User not found"))?;

        Ok(AuthenticatedUser {
            id,
            username,
            created_at,
            raw_token: token,
        })
    }
}
