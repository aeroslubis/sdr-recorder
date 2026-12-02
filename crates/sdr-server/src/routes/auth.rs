//! Authentication endpoints (`/api/auth/{login,me,logout,change-password}`).

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::auth::{create_access_token, revoke_token, AuthenticatedUser};
use crate::error::ApiError;
use crate::state::AppState;

/// Build the `/api/auth` sub-router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/login", post(login))
        .route("/me", get(get_me))
        .route("/logout", post(logout))
        .route("/change-password", post(change_password))
}

#[derive(Debug, Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
    #[serde(default)]
    remember_me: bool,
}

#[derive(Debug, Serialize)]
struct LoginUser {
    id: i64,
    username: String,
}

#[derive(Debug, Serialize)]
struct LoginResponse {
    token: String,
    token_type: &'static str,
    user: LoginUser,
}

#[derive(Debug, Deserialize)]
struct ChangePasswordRequest {
    old_password: String,
    new_password: String,
}

#[derive(Debug, Serialize)]
struct MessageResponse {
    message: &'static str,
}

async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let user: Option<(i64, String, String)> = {
        let conn = state.open_db()?;
        conn.query_row(
            "SELECT id, username, password_hash FROM users WHERE username = ?1",
            params![&payload.username],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
    };

    let (id, username, password_hash) =
        user.ok_or_else(|| ApiError::unauthorized("Invalid username or password"))?;

    let valid = verify_password_async(payload.password, password_hash).await?;
    if !valid {
        return Err(ApiError::unauthorized("Invalid username or password"));
    }

    let token = create_access_token(&username, id, payload.remember_me, &state.config)?;
    Ok(Json(LoginResponse {
        token,
        token_type: "bearer",
        user: LoginUser { id, username },
    }))
}

async fn get_me(user: AuthenticatedUser) -> Json<AuthenticatedUser> {
    Json(user)
}

async fn logout(State(state): State<AppState>, user: AuthenticatedUser) -> Json<MessageResponse> {
    revoke_token(&user.raw_token, &state);
    Json(MessageResponse {
        message: "Logged out successfully",
    })
}

async fn change_password(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(payload): Json<ChangePasswordRequest>,
) -> Result<Json<MessageResponse>, ApiError> {
    if payload.new_password.is_empty() {
        return Err(ApiError::bad_request("New password cannot be empty"));
    }

    let current_hash: Option<String> = {
        let conn = state.open_db()?;
        conn.query_row(
            "SELECT password_hash FROM users WHERE id = ?1",
            params![user.id],
            |row| row.get(0),
        )
        .optional()?
    };

    let hash = current_hash.ok_or_else(|| ApiError::bad_request("Incorrect current password"))?;
    let verified = verify_password_async(payload.old_password, hash).await?;
    if !verified {
        return Err(ApiError::bad_request("Incorrect current password"));
    }

    let new_hash = hash_password_async(payload.new_password).await?;
    {
        let conn = state.open_db()?;
        conn.execute(
            "UPDATE users SET password_hash = ?1 WHERE id = ?2",
            params![new_hash, user.id],
        )?;
    }

    Ok(Json(MessageResponse {
        message: "Password changed successfully",
    }))
}

async fn verify_password_async(raw: String, hash: String) -> Result<bool, ApiError> {
    tokio::task::spawn_blocking(move || bcrypt::verify(&raw, &hash).unwrap_or(false))
        .await
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))
}

async fn hash_password_async(raw: String) -> Result<String, ApiError> {
    tokio::task::spawn_blocking(move || bcrypt::hash(&raw, bcrypt::DEFAULT_COST))
        .await
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))
}
