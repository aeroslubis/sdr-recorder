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
  adc_overload?: boolean;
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
  name?: string | null;
  frequency_hz: number;
  modulation: string;
  squelch_threshold?: number | null;
}

export interface RadioPreset {
  id: string | number;
  name: string;
  category?: string;
  group_name?: string;
  group?: string;
  frequencies?: PresetChannel[];
  channels?: PresetChannel[];
  frequency_hz: number;
  modulation: string;
  squelch_threshold?: number | null;
  description?: string;
  created_at?: string | null;
  sort_order?: number;
}

export interface DongleHardwareConfig {
  device_index?: number;
  ppm_offset?: number;
  rf_gain?: number;
  gain_mode?: string; // 'manual' | 'auto'
  bias_tee?: number; // 0 | 1
  direct_sampling?: number; // 0 | 1 | 2
  sample_rate?: number; // 1024000 | 1536000 | 2048000 | 2400000
  pre_roll_ms?: number;
  hang_time_ms?: number;
}

// 29 standard R820T/R828D tuner gain steps in dB
export const R820T_GAIN_STEPS = [
  0.0, 0.9, 1.4, 2.7, 3.7, 7.7, 8.7, 12.5, 14.4, 15.7, 16.6, 19.7, 20.7, 22.9,
  25.4, 28.0, 29.7, 32.8, 33.8, 36.4, 37.2, 38.6, 40.2, 42.1, 43.4, 43.9, 44.5,
  48.0, 49.6,
];

export interface WaterfallBackendSettings {
  waterfall_fft_size: number;
  waterfall_size: number;
  waterfall_compression: 'zstd' | 'none';
  waterfall_brightness_offset: number;
  waterfall_colormap: string;
  waterfall_min_db: number;
  waterfall_max_db: number;
  waterfall_auto_range: boolean;
  waterfall_fps: number;
  waterfall_dc_spike_removal: boolean;
  waterfall_dc_spike_width_hz: number;
}
