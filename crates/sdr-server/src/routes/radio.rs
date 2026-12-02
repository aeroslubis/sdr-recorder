//! Radio control, multi-frequency channel presets, and focus endpoints (`/api/radio/*`).

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use sdr_core::db::{get_active_channels, get_radio_config, list_presets};
use sdr_core::dsp::planner::{compute_tuner_center, validate_channel_group, MAX_FREQUENCY_HZ};
use sdr_core::models::{
    ActiveChannelSlot, Modulation, PresetChannel, RadioConfig, SubChannelConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthenticatedUser;
use crate::error::ApiError;
use crate::state::{AppState, RadioDeviceInfo, RestartStatus};

/// Build the `/api/radio` sub-router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/devices", get(list_devices))
        .route("/status", get(get_status))
        .route("/auto-squelch", post(auto_squelch))
        .route("/restart", post(restart_radio))
        .route("/tune", post(tune_radio))
        .route("/activate-channel/:id", post(activate_channel))
        .route("/channels", put(update_channels))
        .route("/focus", post(focus_slot))
        .route("/dongle-config", post(configure_dongle))
        .route("/presets", get(get_presets).post(create_preset))
        .route("/presets/:id", put(update_preset).delete(delete_preset))
}

#[derive(Debug, Deserialize)]
struct PresetPayload {
    name: String,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    frequencies: Option<Vec<SubChannelConfig>>,
    #[serde(default)]
    frequency_hz: Option<u64>,
    #[serde(default)]
    modulation: Option<Modulation>,
    #[serde(default)]
    squelch_threshold: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct UpdateChannelsRequest {
    channels: Vec<SubChannelConfig>,
    #[serde(default)]
    preset_id: Option<i64>,
    #[serde(default)]
    focused_slot: Option<u8>,
}

#[derive(Debug, Deserialize)]
struct FocusRequest {
    slot: u8,
}

#[derive(Debug, Deserialize, Default)]
struct AutoSquelchRequest {
    #[serde(default)]
    slot: Option<u8>,
}

#[derive(Debug, Deserialize)]
struct RadioTuneRequest {
    #[serde(default)]
    preset_id: Option<i64>,
    #[serde(default)]
    frequencies: Option<Vec<SubChannelConfig>>,
    #[serde(default)]
    frequency_hz: Option<u64>,
    #[serde(default)]
    modulation: Option<Modulation>,
    #[serde(default)]
    squelch_threshold: Option<f64>,
    #[serde(default)]
    rf_gain: Option<f64>,
    #[serde(default)]
    gain_mode: Option<String>,
    #[serde(default)]
    ppm_offset: Option<i32>,
    #[serde(default)]
    slot: Option<u8>,
}

#[derive(Debug, Deserialize)]
struct DongleConfigRequest {
    #[serde(default)]
    device_index: Option<u32>,
    #[serde(default)]
    ppm_offset: Option<i32>,
    #[serde(default)]
    bias_tee: Option<i32>,
    #[serde(default)]
    direct_sampling: Option<i32>,
    #[serde(default)]
    sample_rate: Option<u32>,
    #[serde(default)]
    pre_roll_ms: Option<u32>,
    #[serde(default)]
    hang_time_ms: Option<u32>,
    #[serde(default)]
    rf_gain: Option<f64>,
    #[serde(default)]
    gain_mode: Option<String>,
}

#[derive(Debug, Serialize)]
struct MessageResponse {
    message: &'static str,
}

async fn list_devices(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
) -> Json<Vec<RadioDeviceInfo>> {
    Json(state.receiver.list_devices().await)
}

async fn get_status(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    let conn = state.open_db()?;
    let radio_cfg = get_radio_config(&conn)?;
    let active_channels = get_active_channels(&conn)?;
    let receiver_status = state.receiver.status().await;

    let focused_channel = active_channels
        .iter()
        .find(|c| c.is_focused)
        .or_else(|| active_channels.first());
    let focused_slot = focused_channel
        .map(|c| c.slot)
        .unwrap_or(receiver_status.focused_slot);

    let active_channel_id = receiver_status
        .active_channel_id
        .or_else(|| focused_channel.and_then(|c| c.preset_id));
    let active_channel_name = receiver_status
        .active_channel_name
        .clone()
        .or_else(|| lookup_preset_name(&conn, active_channel_id));

    let tuner_center_hz = receiver_status
        .tuner_center_hz
        .or_else(|| compute_active_center(&active_channels, &radio_cfg));

    let (eff_freq, eff_mod, eff_squelch) = match focused_channel {
        Some(ch) => (ch.frequency_hz, ch.modulation, ch.squelch_threshold),
        None => (
            radio_cfg.frequency_hz,
            radio_cfg.modulation,
            radio_cfg.squelch_threshold,
        ),
    };

    Ok(Json(json!({
        "id": radio_cfg.id,
        "frequency_hz": eff_freq,
        "modulation": eff_mod,
        "squelch_threshold": eff_squelch,
        "rf_gain": radio_cfg.rf_gain,
        "gain_mode": radio_cfg.gain_mode,
        "ppm_offset": radio_cfg.ppm_offset,
        "bias_tee": radio_cfg.bias_tee,
        "direct_sampling": radio_cfg.direct_sampling,
        "device_index": radio_cfg.device_index,
        "sample_rate": radio_cfg.sample_rate,
        "pre_roll_ms": radio_cfg.pre_roll_ms,
        "hang_time_ms": radio_cfg.hang_time_ms,
        "updated_at": radio_cfg.updated_at,
        "hardware_connected": receiver_status.hardware_connected,
        "is_running": receiver_status.is_running,
        "is_recording": receiver_status.is_recording,
        "last_rssi": receiver_status.last_rssi,
        "squelch_state": receiver_status.squelch_state,
        "tuner_center_hz": tuner_center_hz,
        "focused_slot": focused_slot,
        "active_channel_id": active_channel_id,
        "active_channel_name": active_channel_name,
        "active_channels": active_channels,
        "channels": receiver_status.channels,
    })))
}

async fn get_presets(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<PresetChannel>>, ApiError> {
    let conn = state.open_db()?;
    let presets = list_presets(&conn)?;
    Ok(Json(presets))
}

async fn create_preset(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Json(payload): Json<PresetPayload>,
) -> Result<Json<PresetChannel>, ApiError> {
    let (name, category, freqs) = resolve_preset_payload(payload)?;
    let conn = state.open_db()?;
    let radio_cfg = get_radio_config(&conn)?;
    validate_channel_group(&freqs, &category, radio_cfg.sample_rate)?;

    let primary = &freqs[0];
    let primary_freq = i64::try_from(primary.frequency_hz)
        .map_err(|_| ApiError::bad_request("Frequency exceeds SQLite integer range"))?;
    let freqs_json = serde_json::to_string(&freqs).map_err(anyhow::Error::new)?;

    conn.execute(
        "INSERT INTO presets (name, frequency_hz, modulation, squelch_threshold, category, frequencies_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            &name,
            primary_freq,
            primary.modulation,
            primary.squelch_threshold,
            &category,
            &freqs_json
        ],
    )?;
    let preset_id = conn.last_insert_rowid();
    let preset = load_preset_by_id(&conn, preset_id)?
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("inserted preset missing")))?;
    Ok(Json(preset))
}

async fn update_preset(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Path(preset_id): Path<i64>,
    Json(payload): Json<PresetPayload>,
) -> Result<Json<PresetChannel>, ApiError> {
    let (name, category, freqs) = resolve_preset_payload(payload)?;
    let conn = state.open_db()?;
    if load_preset_by_id(&conn, preset_id)?.is_none() {
        return Err(ApiError::not_found("Preset not found"));
    }

    let radio_cfg = get_radio_config(&conn)?;
    validate_channel_group(&freqs, &category, radio_cfg.sample_rate)?;

    let primary = &freqs[0];
    let primary_freq = i64::try_from(primary.frequency_hz)
        .map_err(|_| ApiError::bad_request("Frequency exceeds SQLite integer range"))?;
    let freqs_json = serde_json::to_string(&freqs).map_err(anyhow::Error::new)?;

    conn.execute(
        "UPDATE presets
         SET name = ?1, frequency_hz = ?2, modulation = ?3, squelch_threshold = ?4, category = ?5, frequencies_json = ?6
         WHERE id = ?7",
        params![
            &name,
            primary_freq,
            primary.modulation,
            primary.squelch_threshold,
            &category,
            &freqs_json,
            preset_id
        ],
    )?;

    let updated = load_preset_by_id(&conn, preset_id)?
        .ok_or_else(|| ApiError::not_found("Preset not found"))?;
    Ok(Json(updated))
}

async fn delete_preset(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Path(preset_id): Path<i64>,
) -> Result<Json<MessageResponse>, ApiError> {
    let conn = state.open_db()?;
    if load_preset_by_id(&conn, preset_id)?.is_none() {
        return Err(ApiError::not_found("Preset not found"));
    }

    conn.execute(
        "UPDATE active_channels SET preset_id = NULL WHERE preset_id = ?1",
        params![preset_id],
    )?;
    conn.execute("DELETE FROM presets WHERE id = ?1", params![preset_id])?;
    Ok(Json(MessageResponse {
        message: "Preset deleted successfully",
    }))
}

async fn activate_channel(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Path(preset_id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let (preset_id, preset_name, tuner_center_hz, target_cfg, target_slots) = {
        let conn = state.open_db()?;
        let preset = load_preset_by_id(&conn, preset_id)?
            .ok_or_else(|| ApiError::not_found("Preset not found"))?;
        let radio_cfg = get_radio_config(&conn)?;
        validate_channel_group(&preset.frequencies, &preset.category, radio_cfg.sample_rate)?;
        let tuner_center_hz = compute_tuner_center(&preset.frequencies, radio_cfg.sample_rate)?;
        let (target_cfg, target_slots) =
            build_target_slots_and_radio(&radio_cfg, Some(preset.id), &preset.frequencies, 0)?;
        (
            preset.id,
            preset.name,
            tuner_center_hz,
            target_cfg,
            target_slots,
        )
    };

    state
        .receiver
        .apply_radio_config(target_cfg.clone(), target_slots.clone())
        .await?;

    let persisted_cfg = {
        let mut conn = state.open_db()?;
        persist_active_channels_and_radio(&mut conn, &target_cfg, &target_slots)?
    };

    Ok(Json(build_activation_response(
        Some(preset_id),
        Some(preset_name),
        tuner_center_hz,
        0,
        &persisted_cfg,
        &target_slots,
    )))
}

async fn update_channels(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Json(payload): Json<UpdateChannelsRequest>,
) -> Result<Json<Value>, ApiError> {
    validate_subchannel_squelches(&payload.channels)?;
    let (focused_slot, tuner_center_hz, target_cfg, target_slots, preset_name) = {
        let conn = state.open_db()?;
        let radio_cfg = get_radio_config(&conn)?;
        validate_channel_group(&payload.channels, "General", radio_cfg.sample_rate)?;
        let tuner_center_hz = compute_tuner_center(&payload.channels, radio_cfg.sample_rate)?;

        let focused_slot = payload.focused_slot.unwrap_or(0);
        if usize::from(focused_slot) >= payload.channels.len() {
            return Err(ApiError::bad_request(
                "focused_slot must reference an active slot",
            ));
        }

        let (target_cfg, target_slots) = build_target_slots_and_radio(
            &radio_cfg,
            payload.preset_id,
            &payload.channels,
            focused_slot,
        )?;
        let preset_name = lookup_preset_name(&conn, payload.preset_id);
        (
            focused_slot,
            tuner_center_hz,
            target_cfg,
            target_slots,
            preset_name,
        )
    };

    state
        .receiver
        .apply_radio_config(target_cfg.clone(), target_slots.clone())
        .await?;

    let persisted_cfg = {
        let mut conn = state.open_db()?;
        persist_active_channels_and_radio(&mut conn, &target_cfg, &target_slots)?
    };

    Ok(Json(build_activation_response(
        payload.preset_id,
        preset_name,
        tuner_center_hz,
        focused_slot,
        &persisted_cfg,
        &target_slots,
    )))
}

async fn focus_slot(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Json(payload): Json<FocusRequest>,
) -> Result<Json<Value>, ApiError> {
    if payload.slot > 2 {
        return Err(ApiError::bad_request("Slot must be between 0 and 2"));
    }

    {
        let conn = state.open_db()?;
        let active_before = get_active_channels(&conn)?;
        if !active_before.iter().any(|c| c.slot == payload.slot) {
            return Err(ApiError::bad_request(format!(
                "Slot {} is not currently active",
                payload.slot
            )));
        }
    }

    state.receiver.set_focus(payload.slot).await?;

    let active_after = {
        let mut conn = state.open_db()?;
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE active_channels SET is_focused = CASE WHEN slot = ?1 THEN 1 ELSE 0 END",
            params![payload.slot],
        )?;
        tx.commit()?;
        get_active_channels(&conn)?
    };

    Ok(Json(json!({
        "focused_slot": payload.slot,
        "active_channels": active_after,
    })))
}

async fn auto_squelch(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let req: AutoSquelchRequest = if body.iter().all(|b| b.is_ascii_whitespace()) {
        AutoSquelchRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|err| ApiError::bad_request(format!("Invalid JSON body: {err}")))?
    };

    if !state.receiver.status().await.hardware_connected {
        return Err(ApiError::bad_request(
            "Hardware RTL-SDR dongle not connected",
        ));
    }

    let target_slot = {
        let conn = state.open_db()?;
        let active_channels = get_active_channels(&conn)?;
        let slot = req.slot.unwrap_or_else(|| {
            active_channels
                .iter()
                .find(|c| c.is_focused)
                .map(|c| c.slot)
                .unwrap_or(0)
        });

        if slot > 2
            || (!active_channels.is_empty() && !active_channels.iter().any(|c| c.slot == slot))
        {
            return Err(ApiError::bad_request(format!(
                "Slot {slot} is not currently active"
            )));
        }
        slot
    };

    let result = state
        .receiver
        .auto_squelch(target_slot)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;

    {
        let conn = state.open_db()?;
        conn.execute(
            "UPDATE active_channels SET squelch_threshold = ?1 WHERE slot = ?2",
            params![result.squelch_threshold, target_slot],
        )?;
        if target_slot == 0 {
            conn.execute(
                "UPDATE radio_config SET squelch_threshold = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = 1",
                params![result.squelch_threshold],
            )?;
        }
    }

    Ok(Json(json!({
        "slot": target_slot,
        "squelch_threshold": result.squelch_threshold,
        "squelch_l": result.squelch_l,
        "frequency_hz": result.frequency_hz,
        "modulation": result.modulation,
    })))
}

async fn restart_radio(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
) -> Result<Json<RestartStatus>, ApiError> {
    let result = state.receiver.restart(false).await?;
    Ok(Json(result))
}

async fn tune_radio(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Json(payload): Json<RadioTuneRequest>,
) -> Result<Json<Value>, ApiError> {
    validate_tune_fields(&payload)?;

    enum TuneAction {
        ApplyConfig,
        UpdateSquelch(u8, f64),
    }

    let (
        target_cfg,
        target_slots,
        focused_slot,
        tuner_center_hz,
        active_channel_id,
        active_channel_name,
        action,
    ) = {
        let conn = state.open_db()?;
        let mut radio_cfg = get_radio_config(&conn)?;
        apply_rf_tuning_fields_in_mem(&payload, &mut radio_cfg);

        if let Some(preset_id) = payload.preset_id {
            let preset = load_preset_by_id(&conn, preset_id)?
                .ok_or_else(|| ApiError::not_found("Preset not found"))?;
            validate_channel_group(&preset.frequencies, &preset.category, radio_cfg.sample_rate)?;
            let tuner_center_hz = compute_tuner_center(&preset.frequencies, radio_cfg.sample_rate)?;
            let (cfg, slots) =
                build_target_slots_and_radio(&radio_cfg, Some(preset.id), &preset.frequencies, 0)?;
            (
                cfg,
                slots,
                0u8,
                tuner_center_hz,
                Some(preset.id),
                Some(preset.name),
                TuneAction::ApplyConfig,
            )
        } else if let Some(ref freqs) = payload.frequencies {
            validate_subchannel_squelches(freqs)?;
            validate_channel_group(freqs, "General", radio_cfg.sample_rate)?;
            let tuner_center_hz = compute_tuner_center(freqs, radio_cfg.sample_rate)?;
            let (cfg, slots) = build_target_slots_and_radio(&radio_cfg, None, freqs, 0)?;
            (
                cfg,
                slots,
                0u8,
                tuner_center_hz,
                None,
                None,
                TuneAction::ApplyConfig,
            )
        } else if payload.frequency_hz.is_some() || payload.modulation.is_some() {
            let new_freq = payload.frequency_hz.unwrap_or(radio_cfg.frequency_hz);
            let new_mod = payload.modulation.unwrap_or(radio_cfg.modulation);
            let new_sq = payload
                .squelch_threshold
                .unwrap_or(radio_cfg.squelch_threshold);
            let sub = SubChannelConfig {
                name: None,
                frequency_hz: new_freq,
                modulation: new_mod,
                squelch_threshold: Some(new_sq),
            };
            validate_channel_group(std::slice::from_ref(&sub), "General", radio_cfg.sample_rate)?;
            let tuner_center_hz =
                compute_tuner_center(std::slice::from_ref(&sub), radio_cfg.sample_rate)?;
            let (cfg, slots) = build_target_slots_and_radio(&radio_cfg, None, &[sub], 0)?;
            (
                cfg,
                slots,
                0u8,
                tuner_center_hz,
                None,
                None,
                TuneAction::ApplyConfig,
            )
        } else {
            let mut channels = get_active_channels(&conn)?;
            let target_slot = payload.slot.unwrap_or_else(|| {
                channels
                    .iter()
                    .find(|c| c.is_focused)
                    .map(|c| c.slot)
                    .unwrap_or(0)
            });

            let squelch_only = payload.squelch_threshold.is_some()
                && payload.rf_gain.is_none()
                && payload.gain_mode.is_none()
                && payload.ppm_offset.is_none();

            let mut action = TuneAction::ApplyConfig;
            if let Some(new_sq) = payload.squelch_threshold {
                if target_slot > 2
                    || (!channels.is_empty() && !channels.iter().any(|c| c.slot == target_slot))
                {
                    return Err(ApiError::bad_request(format!(
                        "Slot {target_slot} is not currently active"
                    )));
                }
                if let Some(ch) = channels.iter_mut().find(|c| c.slot == target_slot) {
                    ch.squelch_threshold = new_sq;
                }
                if target_slot == 0 {
                    radio_cfg.squelch_threshold = new_sq;
                }
                if squelch_only {
                    action = TuneAction::UpdateSquelch(target_slot, new_sq);
                }
            }

            let focused = channels
                .iter()
                .find(|c| c.is_focused)
                .map(|c| c.slot)
                .unwrap_or(0);
            let tuner_center_hz =
                compute_active_center(&channels, &radio_cfg).unwrap_or(radio_cfg.frequency_hz);
            let active_channel_id = channels
                .iter()
                .find(|c| c.is_focused)
                .or_else(|| channels.first())
                .and_then(|c| c.preset_id);
            let active_channel_name = lookup_preset_name(&conn, active_channel_id);
            (
                radio_cfg,
                channels,
                focused,
                tuner_center_hz,
                active_channel_id,
                active_channel_name,
                action,
            )
        }
    };

    match action {
        TuneAction::ApplyConfig => {
            state
                .receiver
                .apply_radio_config(target_cfg.clone(), target_slots.clone())
                .await?;
        }
        TuneAction::UpdateSquelch(slot, sq) => {
            state.receiver.update_squelch(slot, sq).await?;
        }
    }

    let persisted_cfg = {
        let mut conn = state.open_db()?;
        persist_active_channels_and_radio(&mut conn, &target_cfg, &target_slots)?
    };

    Ok(Json(build_activation_response(
        active_channel_id,
        active_channel_name,
        tuner_center_hz,
        focused_slot,
        &persisted_cfg,
        &target_slots,
    )))
}

async fn configure_dongle(
    _user: AuthenticatedUser,
    State(state): State<AppState>,
    Json(payload): Json<DongleConfigRequest>,
) -> Result<Json<RadioConfig>, ApiError> {
    validate_dongle_fields(&payload)?;

    let (target_cfg, active_channels) = {
        let conn = state.open_db()?;
        let mut cfg = get_radio_config(&conn)?;
        let active_channels = get_active_channels(&conn)?;

        let new_sample_rate = payload.sample_rate.unwrap_or(cfg.sample_rate);
        if !active_channels.is_empty() {
            let subs: Vec<SubChannelConfig> = active_channels
                .iter()
                .map(|c| SubChannelConfig {
                    name: Some(c.name.clone()),
                    frequency_hz: c.frequency_hz,
                    modulation: c.modulation,
                    squelch_threshold: Some(c.squelch_threshold),
                })
                .collect();
            validate_channel_group(&subs, "General", new_sample_rate)?;
        }

        cfg.device_index = payload.device_index.unwrap_or(cfg.device_index);
        cfg.ppm_offset = payload.ppm_offset.unwrap_or(cfg.ppm_offset);
        cfg.bias_tee = payload.bias_tee.unwrap_or(cfg.bias_tee);
        cfg.direct_sampling = payload.direct_sampling.unwrap_or(cfg.direct_sampling);
        cfg.sample_rate = new_sample_rate;
        cfg.pre_roll_ms = payload.pre_roll_ms.unwrap_or(cfg.pre_roll_ms);
        cfg.hang_time_ms = payload.hang_time_ms.unwrap_or(cfg.hang_time_ms);
        cfg.rf_gain = payload.rf_gain.unwrap_or(cfg.rf_gain);
        cfg.gain_mode = payload.gain_mode.unwrap_or(cfg.gain_mode);
        (cfg, active_channels)
    };

    state
        .receiver
        .apply_radio_config(target_cfg.clone(), active_channels)
        .await?;

    let persisted = {
        let mut conn = state.open_db()?;
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE radio_config
             SET device_index = ?1, ppm_offset = ?2, bias_tee = ?3, direct_sampling = ?4,
                 sample_rate = ?5, pre_roll_ms = ?6, hang_time_ms = ?7, rf_gain = ?8,
                 gain_mode = ?9, updated_at = CURRENT_TIMESTAMP
             WHERE id = 1",
            params![
                target_cfg.device_index,
                target_cfg.ppm_offset,
                target_cfg.bias_tee,
                target_cfg.direct_sampling,
                target_cfg.sample_rate,
                target_cfg.pre_roll_ms,
                target_cfg.hang_time_ms,
                target_cfg.rf_gain,
                &target_cfg.gain_mode,
            ],
        )?;
        if payload.pre_roll_ms.is_some() || payload.hang_time_ms.is_some() {
            tx.execute(
                "UPDATE system_settings
                 SET pre_roll_ms = CASE WHEN ?1 THEN ?2 ELSE pre_roll_ms END,
                     hang_time_ms = CASE WHEN ?3 THEN ?4 ELSE hang_time_ms END
                 WHERE id = 1",
                params![
                    payload.pre_roll_ms.is_some(),
                    target_cfg.pre_roll_ms,
                    payload.hang_time_ms.is_some(),
                    target_cfg.hang_time_ms,
                ],
            )?;
        }
        tx.commit()?;
        get_radio_config(&conn)?
    };

    Ok(Json(persisted))
}

fn validate_subchannel_squelches(freqs: &[SubChannelConfig]) -> Result<(), ApiError> {
    for ch in freqs {
        if let Some(sq) = ch.squelch_threshold {
            if !sq.is_finite() || !(-100.0..=0.0).contains(&sq) {
                return Err(ApiError::bad_request(
                    "squelch_threshold must be between -100.0 and 0.0 dBFS",
                ));
            }
        }
    }
    Ok(())
}

fn resolve_preset_payload(
    payload: PresetPayload,
) -> Result<(String, String, Vec<SubChannelConfig>), ApiError> {
    let name = payload.name.trim().to_string();
    if name.is_empty() || name.len() > 100 {
        return Err(ApiError::bad_request(
            "Preset name must be between 1 and 100 characters",
        ));
    }

    let category = payload
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("General")
        .to_string();
    if category.len() > 50 {
        return Err(ApiError::bad_request(
            "Preset category must be at most 50 characters",
        ));
    }

    let freqs = match payload.frequencies {
        Some(list) => list,
        None => match payload.frequency_hz {
            Some(freq_hz) => vec![SubChannelConfig {
                name: Some(name.clone()),
                frequency_hz: freq_hz,
                modulation: payload.modulation.unwrap_or(Modulation::Am),
                squelch_threshold: payload.squelch_threshold,
            }],
            None => {
                return Err(ApiError::bad_request(
                    "Preset must specify either frequencies or frequency_hz",
                ));
            }
        },
    };

    validate_subchannel_squelches(&freqs)?;
    Ok((name, category, freqs))
}

fn load_preset_by_id(conn: &Connection, id: i64) -> Result<Option<PresetChannel>, ApiError> {
    let presets = list_presets(conn)?;
    Ok(presets.into_iter().find(|p| p.id == id))
}

fn lookup_preset_name(conn: &Connection, preset_id: Option<i64>) -> Option<String> {
    let id = preset_id?;
    conn.query_row("SELECT name FROM presets WHERE id = ?1", params![id], |r| {
        r.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

fn build_target_slots_and_radio(
    base_cfg: &RadioConfig,
    preset_id: Option<i64>,
    channels: &[SubChannelConfig],
    focused_slot: u8,
) -> Result<(RadioConfig, Vec<ActiveChannelSlot>), ApiError> {
    let mut target_slots = Vec::with_capacity(channels.len());
    for (idx, sub) in channels.iter().enumerate() {
        let slot = u8::try_from(idx).map_err(|_| ApiError::bad_request("Too many channels"))?;
        let _ = i64::try_from(sub.frequency_hz)
            .map_err(|_| ApiError::bad_request("Frequency exceeds SQLite integer range"))?;
        let name = sub
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "{:.3} {}",
                    sub.frequency_hz as f64 / 1_000_000.0,
                    sub.modulation
                )
            });
        let sq = sub.squelch_threshold.unwrap_or(base_cfg.squelch_threshold);
        target_slots.push(ActiveChannelSlot {
            slot,
            preset_id,
            name,
            frequency_hz: sub.frequency_hz,
            modulation: sub.modulation,
            squelch_threshold: sq,
            is_focused: slot == focused_slot,
        });
    }

    let mut target_cfg = base_cfg.clone();
    if let Some(primary) = target_slots.first() {
        target_cfg.frequency_hz = primary.frequency_hz;
        target_cfg.modulation = primary.modulation;
        target_cfg.squelch_threshold = primary.squelch_threshold;
    }

    Ok((target_cfg, target_slots))
}

fn persist_active_channels_and_radio(
    conn: &mut Connection,
    radio_cfg: &RadioConfig,
    slots: &[ActiveChannelSlot],
) -> Result<RadioConfig, ApiError> {
    let tx = conn.transaction()?;

    if !slots.is_empty() {
        tx.execute("DELETE FROM active_channels", [])?;
        for slot in slots {
            let freq_i64 = i64::try_from(slot.frequency_hz)
                .map_err(|_| ApiError::bad_request("Frequency exceeds SQLite integer range"))?;
            let is_focused = if slot.is_focused { 1 } else { 0 };
            tx.execute(
                "INSERT INTO active_channels (
                    slot, preset_id, name, frequency_hz, modulation, squelch_threshold, is_focused
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    slot.slot,
                    slot.preset_id,
                    &slot.name,
                    freq_i64,
                    slot.modulation,
                    slot.squelch_threshold,
                    is_focused
                ],
            )?;
        }
    }

    let primary_freq = i64::try_from(radio_cfg.frequency_hz)
        .map_err(|_| ApiError::bad_request("Frequency exceeds SQLite integer range"))?;
    tx.execute(
        "UPDATE radio_config
         SET frequency_hz = ?1, modulation = ?2, squelch_threshold = ?3,
             rf_gain = ?4, gain_mode = ?5, ppm_offset = ?6,
             updated_at = CURRENT_TIMESTAMP
         WHERE id = 1",
        params![
            primary_freq,
            radio_cfg.modulation,
            radio_cfg.squelch_threshold,
            radio_cfg.rf_gain,
            &radio_cfg.gain_mode,
            radio_cfg.ppm_offset,
        ],
    )?;

    tx.commit()?;
    Ok(get_radio_config(conn)?)
}

fn validate_tune_fields(payload: &RadioTuneRequest) -> Result<(), ApiError> {
    if let Some(freq_hz) = payload.frequency_hz {
        if freq_hz == 0 {
            return Err(ApiError::bad_request("Frequency must be greater than 0 Hz"));
        }
        if freq_hz > MAX_FREQUENCY_HZ {
            return Err(ApiError::bad_request(
                "Frequency exceeds allowed Ham/Airband range (Max 450.000 MHz)",
            ));
        }
    }
    if let Some(sq) = payload.squelch_threshold {
        if !sq.is_finite() || !(-100.0..=0.0).contains(&sq) {
            return Err(ApiError::bad_request(
                "squelch_threshold must be between -100.0 and 0.0 dBFS",
            ));
        }
    }
    if let Some(gain) = payload.rf_gain {
        if !gain.is_finite() || !(0.0..=50.0).contains(&gain) {
            return Err(ApiError::bad_request(
                "rf_gain must be between 0.0 and 50.0 dB",
            ));
        }
    }
    if let Some(ref mode) = payload.gain_mode {
        if !matches!(mode.as_str(), "manual" | "auto") {
            return Err(ApiError::bad_request(
                "gain_mode must be 'manual' or 'auto'",
            ));
        }
    }
    if let Some(ppm) = payload.ppm_offset {
        if !(-100..=100).contains(&ppm) {
            return Err(ApiError::bad_request(
                "ppm_offset must be between -100 and 100",
            ));
        }
    }
    Ok(())
}

fn validate_dongle_fields(payload: &DongleConfigRequest) -> Result<(), ApiError> {
    if let Some(sr) = payload.sample_rate {
        if !(250_000..=3_200_000).contains(&sr) {
            return Err(ApiError::bad_request(
                "sample_rate must be between 250000 and 3200000 Hz",
            ));
        }
    }
    if let Some(ppm) = payload.ppm_offset {
        if !(-100..=100).contains(&ppm) {
            return Err(ApiError::bad_request(
                "ppm_offset must be between -100 and 100",
            ));
        }
    }
    if let Some(bt) = payload.bias_tee {
        if !(0..=1).contains(&bt) {
            return Err(ApiError::bad_request("bias_tee must be 0 or 1"));
        }
    }
    if let Some(ds) = payload.direct_sampling {
        if !(0..=2).contains(&ds) {
            return Err(ApiError::bad_request(
                "direct_sampling must be 0 (off), 1 (I), or 2 (Q)",
            ));
        }
    }
    if let Some(pre_roll) = payload.pre_roll_ms {
        if !(50..=5000).contains(&pre_roll) {
            return Err(ApiError::bad_request(
                "pre_roll_ms must be between 50 and 5000",
            ));
        }
    }
    if let Some(hang) = payload.hang_time_ms {
        if !(50..=10000).contains(&hang) {
            return Err(ApiError::bad_request(
                "hang_time_ms must be between 50 and 10000",
            ));
        }
    }
    if let Some(gain) = payload.rf_gain {
        if !gain.is_finite() || !(0.0..=50.0).contains(&gain) {
            return Err(ApiError::bad_request(
                "rf_gain must be between 0.0 and 50.0 dB",
            ));
        }
    }
    if let Some(ref mode) = payload.gain_mode {
        if !matches!(mode.as_str(), "manual" | "auto") {
            return Err(ApiError::bad_request(
                "gain_mode must be 'manual' or 'auto'",
            ));
        }
    }
    Ok(())
}

fn apply_rf_tuning_fields_in_mem(payload: &RadioTuneRequest, radio_cfg: &mut RadioConfig) {
    if let Some(gain) = payload.rf_gain {
        radio_cfg.rf_gain = gain;
    }
    if let Some(ref mode) = payload.gain_mode {
        radio_cfg.gain_mode = mode.clone();
    }
    if let Some(ppm) = payload.ppm_offset {
        radio_cfg.ppm_offset = ppm;
    }
}

fn compute_active_center(
    active_channels: &[ActiveChannelSlot],
    radio_cfg: &RadioConfig,
) -> Option<u64> {
    if active_channels.is_empty() {
        return Some(radio_cfg.frequency_hz);
    }
    let subs: Vec<SubChannelConfig> = active_channels
        .iter()
        .map(|c| SubChannelConfig {
            name: Some(c.name.clone()),
            frequency_hz: c.frequency_hz,
            modulation: c.modulation,
            squelch_threshold: Some(c.squelch_threshold),
        })
        .collect();
    compute_tuner_center(&subs, radio_cfg.sample_rate)
        .ok()
        .or(Some(radio_cfg.frequency_hz))
}

fn build_activation_response(
    active_channel_id: Option<i64>,
    active_channel_name: Option<String>,
    tuner_center_hz: u64,
    focused_slot: u8,
    radio_cfg: &RadioConfig,
    active_channels: &[ActiveChannelSlot],
) -> Value {
    let focused_channel = active_channels
        .iter()
        .find(|c| c.is_focused || c.slot == focused_slot)
        .or_else(|| active_channels.first());
    let (eff_freq, eff_mod, eff_squelch) = match focused_channel {
        Some(ch) => (ch.frequency_hz, ch.modulation, ch.squelch_threshold),
        None => (
            radio_cfg.frequency_hz,
            radio_cfg.modulation,
            radio_cfg.squelch_threshold,
        ),
    };

    json!({
        "id": radio_cfg.id,
        "frequency_hz": eff_freq,
        "modulation": eff_mod,
        "squelch_threshold": eff_squelch,
        "rf_gain": radio_cfg.rf_gain,
        "gain_mode": radio_cfg.gain_mode,
        "ppm_offset": radio_cfg.ppm_offset,
        "bias_tee": radio_cfg.bias_tee,
        "direct_sampling": radio_cfg.direct_sampling,
        "device_index": radio_cfg.device_index,
        "sample_rate": radio_cfg.sample_rate,
        "pre_roll_ms": radio_cfg.pre_roll_ms,
        "hang_time_ms": radio_cfg.hang_time_ms,
        "updated_at": radio_cfg.updated_at,
        "active_channel_id": active_channel_id,
        "active_channel_name": active_channel_name,
        "tuner_center_hz": tuner_center_hz,
        "focused_slot": focused_slot,
        "active_channels": active_channels,
    })
}

#[cfg(test)]
mod tests {
    use super::build_activation_response;
    use sdr_core::models::{ActiveChannelSlot, Modulation, RadioConfig};

    #[test]
    fn build_activation_response_uses_focused_slot_over_slot0_radio_cfg() {
        let radio_cfg = RadioConfig {
            frequency_hz: 118_200_000,
            modulation: Modulation::Am,
            squelch_threshold: -42.0,
            ..RadioConfig::default()
        };
        let slots = vec![
            ActiveChannelSlot {
                slot: 0,
                preset_id: Some(7),
                name: "Slot 0".to_string(),
                frequency_hz: 118_200_000,
                modulation: Modulation::Am,
                squelch_threshold: -42.0,
                is_focused: false,
            },
            ActiveChannelSlot {
                slot: 1,
                preset_id: Some(7),
                name: "Slot 1".to_string(),
                frequency_hz: 121_500_000,
                modulation: Modulation::Nfm,
                squelch_threshold: -51.5,
                is_focused: true,
            },
        ];

        let resp = build_activation_response(
            Some(7),
            Some("Cluster".to_string()),
            119_850_000,
            1,
            &radio_cfg,
            &slots,
        );
        assert_eq!(resp["frequency_hz"], 121_500_000);
        assert_eq!(resp["modulation"], "NFM");
        assert_eq!(resp["squelch_threshold"], -51.5);
        assert_eq!(resp["focused_slot"], 1);

        let fallback = build_activation_response(None, None, 118_200_000, 0, &radio_cfg, &[]);
        assert_eq!(fallback["frequency_hz"], 118_200_000);
        assert_eq!(fallback["modulation"], "AM");
        assert_eq!(fallback["squelch_threshold"], -42.0);
    }
}
