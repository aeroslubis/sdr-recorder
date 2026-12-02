/**
 * Shared TypeScript contracts matching the Rust `sdr-core` / `sdr-server` v2 API
 * and WebSocket `/ws/live` telemetry & preset schemas.
 */

export interface ChannelTelemetry {
  slot: number;
  name: string;
  frequency_hz: number;
  modulation: string;
  squelch_threshold: number;
  rf_rssi_dbfs: number;
  squelch_metric_dbfs: number;
  squelch_open: boolean;
  recording: boolean;
  state: 'CLOSED' | 'OPEN' | 'CLOSING' | string;
}

export interface TelemetryPayload {
  type: 'telemetry';
  active_channel_id: string | number | null;
  active_channel_name: string | null;
  tuner_center_hz: number | null;
  sample_rate: number;
  hardware_connected: boolean;
  focused_slot: number;
  rf_rssi_dbfs: number;
  squelch_metric_dbfs: number;
  rssi_dbfs: number;
  squelch_open: boolean;
  recording: boolean;
  state: string;
  frequency_hz: number;
  modulation: string;
  channels: ChannelTelemetry[];
}

export interface PresetChannel {
  slot?: number;
  frequency_hz: number;
  modulation: string;
  squelch_threshold: number;
}

export interface RadioPreset {
  id: string;
  name: string;
  group_name?: string;
  group?: string;
  channels?: PresetChannel[];
  frequency_hz: number;
  modulation: string;
  squelch_threshold: number;
  description?: string;
  sort_order?: number;
}
