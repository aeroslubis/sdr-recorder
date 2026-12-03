//! Axum WebSocket `/ws/live` (and `/live`) live telemetry, audio, and waterfall streaming.

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use sdr_core::db::get_radio_config;
use sdr_core::models::Modulation;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tokio::time::{interval, Duration, MissedTickBehavior};

use crate::auth::decode_token;
use crate::error::ApiError;
use crate::state::AppState;
use crate::ws::{LiveBroadcastEvent, TelemetryPayload};

/// Optional `?token=` query parameter on WebSocket upgrade.
#[derive(Debug, Deserialize, Default)]
pub struct WsAuthQuery {
    pub token: Option<String>,
}

#[derive(Debug)]
struct ClientSession {
    authenticated: bool,
    unsquelched: bool,
    waterfall_enabled: bool,
}

/// Axum upgrade handler mounted at `/ws/live` and `/live`.
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsAuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state, query.token))
}

async fn handle_socket(socket: WebSocket, state: AppState, initial_token: Option<String>) {
    let mut session = ClientSession {
        authenticated: false,
        unsquelched: false,
        waterfall_enabled: false,
    };

    if let Some(tok) = initial_token.filter(|t| !t.trim().is_empty()) {
        if decode_token(&tok, &state).is_ok() {
            session.authenticated = true;
        }
    }

    let (mut sender, mut receiver) = socket.split();

    // Send immediate telemetry snapshot upon connection.
    if let Ok(initial_json) = build_telemetry_snapshot_json(&state).await {
        if sender.send(Message::Text(initial_json)).await.is_err() {
            return;
        }
    }

    let mut live_rx = state.receiver.subscribe_live();
    let mut fallback_tick = interval(Duration::from_millis(100));
    fallback_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if !handle_client_text(&text, &state, &mut session, &mut sender).await {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if sender.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) => {
                        let _ = sender.close().await;
                        break;
                    }
                    None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            event = recv_live_event(&mut live_rx) => {
                match event {
                    LiveRecv::Event(ev) => {
                        if !forward_live_event(ev, &session, &mut sender).await {
                            break;
                        }
                    }
                    LiveRecv::Lagged => continue,
                    LiveRecv::Closed => break,
                }
            }
            _ = fallback_tick.tick(), if live_rx.is_none() => {
                if let Ok(snapshot) = build_telemetry_snapshot_json(&state).await {
                    if sender.send(Message::Text(snapshot)).await.is_err() {
                        break;
                    }
                }
            }
        }
    }

    let _ = sender.close().await;
}

enum LiveRecv {
    Event(LiveBroadcastEvent),
    Lagged,
    Closed,
}

async fn recv_live_event(rx: &mut Option<broadcast::Receiver<LiveBroadcastEvent>>) -> LiveRecv {
    let Some(rx) = rx.as_mut() else {
        return std::future::pending().await;
    };
    match rx.recv().await {
        Ok(ev) => LiveRecv::Event(ev),
        Err(broadcast::error::RecvError::Lagged(skipped)) => {
            tracing::debug!(skipped, "websocket client lagged behind live broadcast");
            LiveRecv::Lagged
        }
        Err(broadcast::error::RecvError::Closed) => LiveRecv::Closed,
    }
}

async fn forward_live_event(
    event: LiveBroadcastEvent,
    session: &ClientSession,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
) -> bool {
    match event {
        LiveBroadcastEvent::Telemetry(json) => sender
            .send(Message::Text(json.as_ref().clone()))
            .await
            .is_ok(),
        LiveBroadcastEvent::Audio {
            squelch_open,
            frame,
            ..
        } => {
            if session.authenticated && (squelch_open || session.unsquelched) {
                sender
                    .send(Message::Binary(frame.as_ref().clone()))
                    .await
                    .is_ok()
            } else {
                true
            }
        }
        LiveBroadcastEvent::Waterfall(frame) => {
            if session.authenticated && session.waterfall_enabled {
                sender
                    .send(Message::Binary(frame.as_ref().clone()))
                    .await
                    .is_ok()
            } else {
                true
            }
        }
    }
}

async fn handle_client_text(
    text: &str,
    state: &AppState,
    session: &mut ClientSession,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(text) else {
        return true;
    };
    let msg_type = val.get("type").and_then(Value::as_str).unwrap_or("");

    match msg_type {
        "auth" | "authenticate" => {
            let token = val
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if token.is_empty() {
                let err = json!({
                    "type": "auth_error",
                    "detail": "Token is required for authentication",
                });
                return sender.send(Message::Text(err.to_string())).await.is_ok();
            }
            match decode_token(token, state) {
                Ok(claims) => {
                    session.authenticated = true;
                    let ok = json!({
                        "type": "auth_ok",
                        "authenticated": true,
                        "user": claims.sub,
                    });
                    if sender.send(Message::Text(ok.to_string())).await.is_err() {
                        return false;
                    }
                    if let Ok(snapshot) = build_telemetry_snapshot_json(state).await {
                        if sender.send(Message::Text(snapshot)).await.is_err() {
                            return false;
                        }
                    }
                    true
                }
                Err(err) => {
                    let detail = match err {
                        ApiError::Unauthorized(m)
                        | ApiError::BadRequest(m)
                        | ApiError::NotFound(m)
                        | ApiError::ServiceUnavailable(m) => m,
                        _ => "Authentication failed".to_string(),
                    };
                    let msg = json!({
                        "type": "auth_error",
                        "detail": format!("Authentication failed: {detail}"),
                    });
                    sender.send(Message::Text(msg.to_string())).await.is_ok()
                }
            }
        }
        "set_unsquelched" | "listen" | "unmute" => {
            let unsquelched = val
                .get("unsquelched")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            session.unsquelched = unsquelched;
            let ack = json!({
                "type": "listen_status",
                "unsquelched": session.unsquelched,
            });
            sender.send(Message::Text(ack.to_string())).await.is_ok()
        }
        "set_waterfall" => {
            let enabled = val.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            session.waterfall_enabled = enabled;
            let ack = json!({
                "type": "waterfall_status",
                "enabled": session.waterfall_enabled,
            });
            sender.send(Message::Text(ack.to_string())).await.is_ok()
        }
        "set_waterfall_view" => {
            let start_ratio = val.get("start_ratio").and_then(Value::as_f64).unwrap_or(0.0);
            let end_ratio = val.get("end_ratio").and_then(Value::as_f64).unwrap_or(1.0);
            let _ = state
                .receiver
                .set_waterfall_view(start_ratio, end_ratio)
                .await;
            true
        }
        "ping" => {
            let pong = json!({ "type": "pong" });
            sender.send(Message::Text(pong.to_string())).await.is_ok()
        }
        _ => {
            if let Some(unsquelched) = val.get("unsquelched").and_then(Value::as_bool) {
                session.unsquelched = unsquelched;
                let ack = json!({
                    "type": "listen_status",
                    "unsquelched": session.unsquelched,
                });
                return sender.send(Message::Text(ack.to_string())).await.is_ok();
            }
            true
        }
    }
}

async fn build_telemetry_snapshot_json(state: &AppState) -> anyhow::Result<String> {
    let status = state.receiver.status().await;
    let (sample_rate, fallback_freq, fallback_mod) = state
        .open_db()
        .ok()
        .and_then(|conn| get_radio_config(&conn).ok())
        .map(|cfg| (cfg.sample_rate, cfg.frequency_hz, cfg.modulation))
        .unwrap_or((2_048_000, 118_200_000, Modulation::Am));

    let focused = status
        .channels
        .iter()
        .find(|c| c.slot == status.focused_slot)
        .or_else(|| status.channels.first());

    let (
        rf_rssi_dbfs,
        squelch_metric_dbfs,
        squelch_open,
        recording,
        state_str,
        frequency_hz,
        modulation,
    ) = match focused {
        Some(ch) => (
            round2(f64::from(ch.rf_rssi_dbfs)),
            round2(f64::from(ch.squelch_metric_dbfs)),
            ch.squelch_open,
            ch.recording,
            ch.state.as_str().to_string(),
            ch.frequency_hz,
            ch.modulation,
        ),
        None => (
            round2(status.last_rssi),
            round2(status.last_rssi),
            status.squelch_state != "CLOSED",
            status.is_recording,
            status.squelch_state.clone(),
            fallback_freq,
            fallback_mod,
        ),
    };

    let payload = TelemetryPayload {
        kind: "telemetry".to_string(),
        active_channel_id: status.active_channel_id,
        active_channel_name: status.active_channel_name,
        tuner_center_hz: status.tuner_center_hz,
        sample_rate,
        hardware_connected: status.hardware_connected,
        adc_overload: status.adc_overload,
        focused_slot: status.focused_slot,
        rf_rssi_dbfs,
        squelch_metric_dbfs,
        rssi_dbfs: squelch_metric_dbfs,
        squelch_open,
        recording,
        state: state_str,
        frequency_hz,
        modulation,
        channels: status.channels,
    };

    Ok(serde_json::to_string(&payload)?)
}

fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}
