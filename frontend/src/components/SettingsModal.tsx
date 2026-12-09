import React, { useState, useEffect, useMemo } from 'react';
import {
  X,
  Sliders,
  Radio,
  HardDrive,
  KeyRound,
  Check,
  AlertCircle,
  Plus,
  Trash2,
  Edit2,
  Save,
  RotateCw,
  Mic,
  Clock,
  Monitor,
  Activity,
  Moon,
  Sun,
} from 'lucide-react';
import {
  DongleHardwareConfig,
  PresetChannel,
  R820T_GAIN_STEPS,
  RadioPreset,
  WaterfallBackendSettings,
} from '../types/sdr';
import { useTheme } from '../context/ThemeContext';
import { useUiSettings, WaterfallColormap } from '../context/UiSettingsContext';
import { WATERFALL_COLORMAPS } from '../utils/colormaps';
import { readStoredToken } from '../utils/authStorage';
import { formatFreqMHz } from '../utils/frequency';

export type SettingsTab =
  | 'dongle'
  | 'channels'
  | 'waterfall'
  | 'recording'
  | 'storage'
  | 'password'
  | 'interface';

export interface StorageSettings {
  retention_days: number;
  max_disk_usage_percent: number;
  audio_format: string;
}

export interface RecordingSettings {
  min_speech_duration_ms: number;
  pre_roll_ms: number;
  hang_time_ms: number;
  max_transmission_sec: number;
  enable_squelch_tail_suppression: boolean;
  server_timezone: string;
}

export interface DeviceItem {
  index: number;
  name: string;
  available: boolean;
}

interface SubFreqDraft {
  name: string;
  frequencyMHz: string;
}

const MODULATION_OPTIONS = ['AM', 'NFM', 'WFM', 'USB', 'LSB'] as const;
const CATEGORY_OPTIONS = ['Airband', 'Marine', 'Ham', 'General'] as const;

export function validateFrequency(freqMHz: number, category: string): string | null {
  if (isNaN(freqMHz) || freqMHz <= 0) {
    return 'Please enter a valid positive frequency.';
  }
  if (freqMHz > 450.0) {
    return 'Frequency exceeds allowed Ham/Airband range (Max 450.000 MHz).';
  }
  if (category === 'Airband') {
    if (freqMHz < 108.0 || freqMHz > 137.0) {
      return 'Airband frequency must be between 108.000 MHz and 137.000 MHz.';
    }
  } else if (category === 'Ham') {
    const is2m = freqMHz >= 144.0 && freqMHz <= 148.0;
    const is70cm = freqMHz >= 420.0 && freqMHz <= 450.0;
    if (!is2m && !is70cm) {
      return 'Ham frequency must be within 2m (144-148 MHz) or 70cm (420-450 MHz) range.';
    }
  }
  return null;
}

export function validateChannelGroupDraft(
  freqs: SubFreqDraft[],
  category: string,
  sampleRate: number,
  squelchThreshold: number
): string | null {
  if (freqs.length === 0 || freqs.length > 3) {
    return 'Channel must contain between 1 and 3 frequencies.';
  }

  if (!Number.isFinite(squelchThreshold)) {
    return 'Please enter a valid squelch threshold (dBFS) for the channel.';
  }
  if (squelchThreshold < -100 || squelchThreshold > 0) {
    return 'Squelch threshold must be between -100 and 0 dBFS.';
  }

  const hzList: number[] = [];
  for (const item of freqs) {
    const freqMHz = parseFloat(item.frequencyMHz);
    if (isNaN(freqMHz) || freqMHz <= 0) {
      return 'Please enter a valid positive frequency for all sub-channels.';
    }
    if (freqMHz > 450.0) {
      return 'Frequency exceeds allowed Ham/Airband range (Max 450.000 MHz).';
    }
    hzList.push(Math.round(freqMHz * 1_000_000));
  }

  const minHz = Math.min(...hzList);
  const maxHz = Math.max(...hzList);
  const spanHz = maxHz - minHz;
  const usableBwHz = Math.floor(0.85 * Math.max(1, sampleRate));

  if (spanHz > usableBwHz) {
    return `Frequency span (${(spanHz / 1e6).toFixed(3)} MHz) exceeds RTL-SDR usable bandwidth (${(usableBwHz / 1e6).toFixed(3)} MHz at ${(sampleRate / 1e6).toFixed(3)} MS/s).`;
  }

  for (const item of freqs) {
    const err = validateFrequency(parseFloat(item.frequencyMHz), category);
    if (err) return err;
  }

  return null;
}

function getPresetSubChannels(preset: RadioPreset): PresetChannel[] {
  if (preset.frequencies && preset.frequencies.length > 0) {
    return preset.frequencies.slice(0, 3);
  }
  if (preset.channels && preset.channels.length > 0) {
    return preset.channels.slice(0, 3);
  }
  return [
    {
      slot: 0,
      frequency_hz: preset.frequency_hz,
      modulation: preset.modulation,
      squelch_threshold: preset.squelch_threshold ?? -42.0,
    },
  ];
}

interface ChannelEditorFormProps {
  title: string;
  submitLabel: string;
  initialName?: string;
  initialCategory?: string;
  initialFreqs?: SubFreqDraft[];
  initialModulation?: string;
  initialSquelch?: number;
  sampleRate: number;
  onCancel: () => void;
  onSubmit: (payload: {
    name: string;
    category: string;
    modulation: string;
    squelch_threshold: number;
    frequencies: PresetChannel[];
  }) => Promise<void> | void;
}

const ChannelEditorForm: React.FC<ChannelEditorFormProps> = ({
  title,
  submitLabel,
  initialName = '',
  initialCategory = 'Airband',
  initialFreqs = [{ name: '', frequencyMHz: '118.200' }],
  initialModulation = 'AM',
  initialSquelch = -42.0,
  sampleRate,
  onCancel,
  onSubmit,
}) => {
  const [name, setName] = useState(initialName);
  const [category, setCategory] = useState(initialCategory);
  const [subFreqs, setSubFreqs] = useState<SubFreqDraft[]>(initialFreqs);
  const [modulation, setModulation] = useState(initialModulation);
  const [squelchThreshold, setSquelchThreshold] = useState<number>(initialSquelch);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const validationError = useMemo(
    () => validateChannelGroupDraft(subFreqs, category, sampleRate, squelchThreshold),
    [subFreqs, category, sampleRate, squelchThreshold]
  );

  const handleAddSubFreq = () => {
    if (subFreqs.length >= 3) return;
    const last = subFreqs[subFreqs.length - 1];
    setSubFreqs([
      ...subFreqs,
      {
        name: '',
        frequencyMHz: last ? last.frequencyMHz : '118.200',
      },
    ]);
  };

  const handleRemoveSubFreq = (idx: number) => {
    if (subFreqs.length <= 1) return;
    setSubFreqs(subFreqs.filter((_, i) => i !== idx));
  };

  const updateSubFreq = (idx: number, patch: Partial<SubFreqDraft>) => {
    setSubmitError(null);
    setSubFreqs(subFreqs.map((item, i) => (i === idx ? { ...item, ...patch } : item)));
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || validationError || isSubmitting) return;

    const frequencies: PresetChannel[] = subFreqs.map((item, idx) => ({
      slot: idx,
      name: item.name.trim() || null,
      frequency_hz: Math.round(parseFloat(item.frequencyMHz) * 1_000_000),
      modulation,
      squelch_threshold: squelchThreshold,
    }));

    setSubmitError(null);
    setIsSubmitting(true);
    try {
      await onSubmit({
        name: name.trim(),
        category,
        modulation,
        squelch_threshold: squelchThreshold,
        frequencies,
      });
    } catch (err: any) {
      setSubmitError(err?.message || 'Failed to save channel preset.');
    } finally {
      setIsSubmitting(false);
    }
  };

  const displayedError = validationError || submitError;

  return (
    <form
      onSubmit={handleSubmit}
      className="bg-ui-surface border border-ui-accent/40 rounded-cards p-4 space-y-3"
    >
      <div className="flex items-center justify-between">
        <div className="text-xs font-semibold text-ui-text">{title}</div>
        <span className="text-[10px] font-mono text-ui-muted">
          Max span: {(Math.floor(0.85 * sampleRate) / 1e6).toFixed(3)} MHz
        </span>
      </div>

      {displayedError && (
        <div
          className="flex items-center gap-2 p-2.5 rounded-inputs bg-ui-rec/10 border border-ui-rec/40 text-ui-rec text-xs font-mono"
          role="alert"
        >
          <AlertCircle className="w-4 h-4 flex-shrink-0 text-ui-rec" />
          <span>{displayedError}</span>
        </div>
      )}

      <div className="grid grid-cols-2 gap-3">
        <div>
          <label htmlFor="preset-name-input" className="block text-[11px] text-ui-muted mb-1">
            Channel Name
          </label>
          <input
            id="preset-name-input"
            type="text"
            required
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="e.g. Tower 1"
            className="w-full bg-ui-bg border border-ui-border focus:border-ui-accent rounded-inputs px-2.5 py-1.5 text-xs text-ui-text outline-none"
          />
        </div>
        <div>
          <label htmlFor="preset-category-select" className="block text-[11px] text-ui-muted mb-1">
            Category
          </label>
          <select
            id="preset-category-select"
            aria-label="Category"
            value={category}
            onChange={(e) => setCategory(e.target.value)}
            className="w-full bg-ui-bg border border-ui-border focus:border-ui-accent rounded-inputs px-2.5 py-1.5 text-xs text-ui-text outline-none"
          >
            {CATEGORY_OPTIONS.map((cat) => (
              <option key={cat} value={cat}>
                {cat}
              </option>
            ))}
          </select>
        </div>
      </div>

      {/* Shared channel mode and squelch (applied to every frequency) */}
      <div className="grid grid-cols-2 gap-3">
        <div>
          <label htmlFor="preset-modulation-select" className="block text-[11px] text-ui-muted mb-1">
            Mode
          </label>
          <select
            id="preset-modulation-select"
            aria-label="Channel mode"
            value={modulation}
            onChange={(e) => setModulation(e.target.value)}
            className="w-full bg-ui-bg border border-ui-border focus:border-ui-accent rounded-inputs px-2.5 py-1.5 text-xs text-ui-text font-mono outline-none"
          >
            {MODULATION_OPTIONS.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
          </select>
        </div>
        <div>
          <label htmlFor="preset-squelch-input" className="block text-[11px] text-ui-muted mb-1">
            SQL (dBFS)
          </label>
          <input
            id="preset-squelch-input"
            type="number"
            step="1"
            min={-100}
            max={0}
            aria-label="Channel squelch"
            value={Number.isFinite(squelchThreshold) ? squelchThreshold : ''}
            onChange={(e) => {
              const raw = e.target.value;
              setSubmitError(null);
              if (raw === '') {
                setSquelchThreshold(Number.NaN);
              } else {
                const parsed = parseFloat(raw);
                setSquelchThreshold(Number.isFinite(parsed) ? parsed : Number.NaN);
              }
            }}
            className="w-full bg-ui-bg border border-ui-border focus:border-ui-accent rounded-inputs px-2.5 py-1.5 text-xs text-ui-text font-mono outline-none"
          />
        </div>
      </div>

      {/* Sub-frequencies 1..3 */}
      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <span className="text-[11px] font-medium text-ui-muted">
            Sub-Channels ({subFreqs.length}/3) — Mode &amp; SQL apply to all
          </span>
          <button
            type="button"
            onClick={handleAddSubFreq}
            disabled={subFreqs.length >= 3}
            className="flex items-center gap-1 px-2 py-1 rounded-buttons bg-ui-elevated border border-ui-border hover:border-ui-accent text-[11px] text-ui-text disabled:opacity-40 cursor-pointer"
          >
            <Plus className="w-3 h-3 text-ui-accent" />
            <span>Add Frequency</span>
          </button>
        </div>

        {subFreqs.map((item, idx) => (
          <div
            key={idx}
            className="grid grid-cols-12 gap-2 items-end bg-ui-bg border border-ui-border rounded-inputs p-2"
          >
            <div className="col-span-4">
              <label className="block text-[10px] text-ui-muted mb-1">
                CH{idx + 1} Label
              </label>
              <input
                type="text"
                aria-label={`Sub-channel ${idx + 1} label`}
                value={item.name}
                onChange={(e) => updateSubFreq(idx, { name: e.target.value })}
                placeholder={`CH${idx + 1}`}
                className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-2 py-1 text-xs text-ui-text outline-none"
              />
            </div>

            <div className="col-span-7">
              <label className="block text-[10px] text-ui-muted mb-1">
                Frequency (MHz)
              </label>
              <input
                type="number"
                step="0.001"
                required
                aria-label={`Sub-channel frequency ${idx + 1}`}
                value={item.frequencyMHz}
                onChange={(e) => updateSubFreq(idx, { frequencyMHz: e.target.value })}
                className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-2 py-1 text-xs text-ui-text font-mono outline-none"
              />
            </div>

            <div className="col-span-1 flex justify-end">
              <button
                type="button"
                disabled={subFreqs.length <= 1}
                onClick={() => handleRemoveSubFreq(idx)}
                aria-label={`Remove sub-channel ${idx + 1}`}
                className="p-1 text-ui-muted hover:text-ui-rec disabled:opacity-30 cursor-pointer"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        ))}
      </div>

      <div className="flex justify-end gap-2 pt-1">
        <button
          type="button"
          onClick={onCancel}
          className="px-3 py-1.5 text-xs text-ui-muted hover:text-ui-text cursor-pointer"
        >
          Cancel
        </button>
        <button
          type="submit"
          disabled={Boolean(validationError) || isSubmitting}
          className="px-3.5 py-1.5 text-xs bg-ui-accent text-white font-medium rounded-buttons hover:opacity-90 disabled:opacity-40 disabled:cursor-not-allowed transition-opacity cursor-pointer"
        >
          {isSubmitting ? 'Saving...' : submitLabel}
        </button>
      </div>
    </form>
  );
};

export interface SettingsModalProps {
  isOpen: boolean;
  initialTab?: SettingsTab;
  onClose: () => void;
  onSaveDongle: (config: DongleHardwareConfig) => Promise<void> | void;
  onRestartDongle?: () => Promise<{ success: boolean; error?: string } | void> | void;
  onSaveStorage: (settings: StorageSettings) => Promise<void> | void;
  onSaveRecording?: (settings: RecordingSettings) => Promise<void> | void;
  onSaveWaterfall?: (settings: WaterfallBackendSettings) => Promise<void> | void;
  onChangePassword: (passwords: {
    old_password: string;
    new_password: string;
  }) => Promise<{ success: boolean; error?: string } | void> | void;
  presets?: RadioPreset[];
  onSavePreset?: (preset: Omit<RadioPreset, 'id'> | RadioPreset) => Promise<void> | void;
  onDeletePreset?: (presetId: string | number) => Promise<void> | void;
  initialDongleConfig?: DongleHardwareConfig;
  initialStorageSettings?: StorageSettings;
  initialRecordingSettings?: Partial<RecordingSettings>;
  initialWaterfallSettings?: Partial<WaterfallBackendSettings>;
  diskUsedGB?: number;
  diskTotalGB?: number;
  diskPercent?: number;
  className?: string;
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  isOpen,
  initialTab = 'dongle',
  onClose,
  onSaveDongle,
  onRestartDongle,
  onSaveStorage,
  onSaveRecording,
  onSaveWaterfall,
  onChangePassword,
  presets = [],
  onSavePreset,
  onDeletePreset,
  initialDongleConfig,
  initialStorageSettings,
  initialRecordingSettings,
  initialWaterfallSettings,
  diskUsedGB = 14.8,
  diskTotalGB = 100.0,
  diskPercent: propDiskPercent,
  className = '',
}) => {
  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
  const { theme, setTheme } = useTheme();
  const {
    settings: uiSettings,
    updateSettings: updateUiSettings,
    resetSettings: resetUiSettings,
  } = useUiSettings();

  const wasOpenRef = React.useRef(false);

  useEffect(() => {
    if (isOpen) {
      setActiveTab(initialTab);
    }
  }, [initialTab, isOpen]);

  // Devices enumeration
  const [devices, setDevices] = useState<DeviceItem[]>([
    { index: 0, name: 'Default RTL-SDR Dongle', available: true },
  ]);

  const refreshDevices = () => {
    const token = readStoredToken();
    const headers: HeadersInit = token ? { Authorization: `Bearer ${token}` } : {};
    fetch('/api/radio/devices', { headers })
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (Array.isArray(data) && data.length > 0) {
          setDevices(data);
          setDongleConfig((prev) => {
            if (!data.some((d: DeviceItem) => d.index === prev.device_index)) {
              return { ...prev, device_index: data[0].index };
            }
            return prev;
          });
        }
      })
      .catch(() => {});
  };

  // Tab 1: Dongle Configuration State
  const [dongleConfig, setDongleConfig] = useState<DongleHardwareConfig>({
    device_index: initialDongleConfig?.device_index ?? 0,
    ppm_offset: initialDongleConfig?.ppm_offset ?? 0,
    rf_gain: initialDongleConfig?.rf_gain ?? 38.6,
    gain_mode: initialDongleConfig?.gain_mode ?? 'manual',
    bias_tee: initialDongleConfig?.bias_tee ?? 0,
    direct_sampling: initialDongleConfig?.direct_sampling ?? 0,
    sample_rate: initialDongleConfig?.sample_rate ?? 2048000,
    pre_roll_ms: initialDongleConfig?.pre_roll_ms ?? 500,
    hang_time_ms: initialDongleConfig?.hang_time_ms ?? 800,
  });

  const [dongleSaving, setDongleSaving] = useState(false);
  const [dongleSaved, setDongleSaved] = useState(false);
  const [dongleError, setDongleError] = useState<string | null>(null);
  const [dongleRestarting, setDongleRestarting] = useState(false);
  const [dongleRestartFeedback, setDongleRestartFeedback] = useState<string | null>(null);

  const handleRestartDongleClick = async () => {
    if (!onRestartDongle || dongleRestarting) return;
    setDongleRestarting(true);
    setDongleRestartFeedback(null);
    try {
      const res = await onRestartDongle();
      if (res && res.success === false) {
        setDongleRestartFeedback(res.error || 'Failed to restart device');
      } else {
        setDongleRestartFeedback('Device restarted successfully');
      }
    } catch (err: any) {
      setDongleRestartFeedback(err?.message || 'Error restarting device');
    } finally {
      setDongleRestarting(false);
      setTimeout(() => setDongleRestartFeedback(null), 4000);
    }
  };

  // Tab 2: Channels State
  const [showAddPreset, setShowAddPreset] = useState(false);
  const [editingPreset, setEditingPreset] = useState<RadioPreset | null>(null);

  // Tab 3: Waterfall Backend & Display State
  const [waterfallSettings, setWaterfallSettings] = useState<WaterfallBackendSettings>({
    waterfall_fft_size: initialWaterfallSettings?.waterfall_fft_size ?? 16384,
    waterfall_size: initialWaterfallSettings?.waterfall_size ?? 1024,
    waterfall_compression: initialWaterfallSettings?.waterfall_compression ?? 'zstd',
    waterfall_brightness_offset:
      initialWaterfallSettings?.waterfall_brightness_offset ?? uiSettings.waterfallBrightness,
    waterfall_colormap:
      initialWaterfallSettings?.waterfall_colormap ?? uiSettings.waterfallColormap,
    waterfall_min_db:
      initialWaterfallSettings?.waterfall_min_db ?? uiSettings.waterfallMinDb,
    waterfall_max_db:
      initialWaterfallSettings?.waterfall_max_db ?? uiSettings.waterfallMaxDb,
    waterfall_auto_range:
      initialWaterfallSettings?.waterfall_auto_range ?? uiSettings.waterfallAutoRange,
    waterfall_fps: initialWaterfallSettings?.waterfall_fps ?? uiSettings.waterfallFps,
    waterfall_dc_spike_removal:
      initialWaterfallSettings?.waterfall_dc_spike_removal ?? true,
    waterfall_dc_spike_width_hz:
      initialWaterfallSettings?.waterfall_dc_spike_width_hz ?? 4000,
  });
  const [waterfallSaving, setWaterfallSaving] = useState(false);
  const [waterfallSaved, setWaterfallSaved] = useState(false);
  const [waterfallError, setWaterfallError] = useState<string | null>(null);

  // Tab 4: Recording Settings State
  const [recordingSettings, setRecordingSettings] = useState<RecordingSettings>({
    min_speech_duration_ms: initialRecordingSettings?.min_speech_duration_ms ?? 300,
    pre_roll_ms: initialRecordingSettings?.pre_roll_ms ?? 500,
    hang_time_ms: initialRecordingSettings?.hang_time_ms ?? 1000,
    max_transmission_sec: initialRecordingSettings?.max_transmission_sec ?? 300,
    enable_squelch_tail_suppression:
      initialRecordingSettings?.enable_squelch_tail_suppression ?? true,
    server_timezone: initialRecordingSettings?.server_timezone ?? 'auto',
  });
  const [recordingSaving, setRecordingSaving] = useState(false);
  const [recordingSaved, setRecordingSaved] = useState(false);
  const [recordingError, setRecordingError] = useState<string | null>(null);
  const [serverTimeData, setServerTimeData] = useState<{
    timezone: string;
    configured_timezone: string;
    tz_abbreviation: string;
    server_time_formatted: string;
    utc_offset_str: string;
    supported_timezones: string[];
  } | null>(null);

  const fetchServerSettingsAndTime = () => {
    const token = readStoredToken();
    const headers: HeadersInit = token ? { Authorization: `Bearer ${token}` } : {};

    fetch('/api/system/time', { headers })
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (data) setServerTimeData(data);
      })
      .catch(() => {});

    fetch('/api/system/settings', { headers })
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (!data) return;
        setRecordingSettings((prev) => ({
          ...prev,
          min_speech_duration_ms: data.min_speech_duration_ms ?? prev.min_speech_duration_ms,
          pre_roll_ms: data.pre_roll_ms ?? prev.pre_roll_ms,
          hang_time_ms: data.hang_time_ms ?? prev.hang_time_ms,
          max_transmission_sec: data.max_transmission_sec ?? prev.max_transmission_sec,
          enable_squelch_tail_suppression:
            data.enable_squelch_tail_suppression !== undefined
              ? Boolean(data.enable_squelch_tail_suppression)
              : prev.enable_squelch_tail_suppression,
          server_timezone: data.server_timezone || prev.server_timezone,
        }));
        setWaterfallSettings((prev) => ({
          ...prev,
          waterfall_fft_size: data.waterfall_fft_size ?? prev.waterfall_fft_size,
          waterfall_size: data.waterfall_size ?? prev.waterfall_size,
          waterfall_compression:
            data.waterfall_compression === 'none'
              ? 'none'
              : data.waterfall_compression === 'zstd'
              ? 'zstd'
              : prev.waterfall_compression,
          waterfall_brightness_offset:
            data.waterfall_brightness_offset ?? prev.waterfall_brightness_offset,
          waterfall_colormap: data.waterfall_colormap || prev.waterfall_colormap,
          waterfall_min_db: data.waterfall_min_db ?? prev.waterfall_min_db,
          waterfall_max_db: data.waterfall_max_db ?? prev.waterfall_max_db,
          waterfall_auto_range:
            data.waterfall_auto_range !== undefined
              ? Boolean(data.waterfall_auto_range)
              : prev.waterfall_auto_range,
          waterfall_fps: data.waterfall_fps ?? prev.waterfall_fps,
          waterfall_dc_spike_removal:
            data.waterfall_dc_spike_removal !== undefined
              ? Boolean(data.waterfall_dc_spike_removal)
              : prev.waterfall_dc_spike_removal,
          waterfall_dc_spike_width_hz:
            data.waterfall_dc_spike_width_hz ?? prev.waterfall_dc_spike_width_hz,
        }));
      })
      .catch(() => {});
  };

  useEffect(() => {
    if (isOpen && !wasOpenRef.current) {
      if (initialDongleConfig) {
        setDongleConfig((prev) => ({ ...prev, ...initialDongleConfig }));
      }
      refreshDevices();
      fetchServerSettingsAndTime();
    }
    wasOpenRef.current = isOpen;
  }, [isOpen, initialDongleConfig]);

  // Tab 5: Storage Settings State
  const [storageSettings, setStorageSettings] = useState<StorageSettings>({
    retention_days: initialStorageSettings?.retention_days ?? 14,
    max_disk_usage_percent: initialStorageSettings?.max_disk_usage_percent ?? 90,
    audio_format: initialStorageSettings?.audio_format ?? 'opus',
  });
  const [storageSaving, setStorageSaving] = useState(false);
  const [storageSaved, setStorageSaved] = useState(false);
  const [storageError, setStorageError] = useState<string | null>(null);

  // Tab 6: Password State
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [passwordStatus, setPasswordStatus] = useState<{
    type: 'idle' | 'loading' | 'success' | 'error';
    message?: string;
  }>({ type: 'idle' });

  if (!isOpen) return null;

  const handleSaveDongleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setDongleError(null);
    setDongleSaved(false);
    setDongleSaving(true);
    try {
      await onSaveDongle(dongleConfig);
      setDongleSaved(true);
      setTimeout(() => setDongleSaved(false), 2500);
    } catch (err: any) {
      setDongleError(err?.message || 'Failed to save dongle configuration.');
      setDongleSaved(false);
    } finally {
      setDongleSaving(false);
    }
  };

  const handleSaveWaterfallSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (
      !Number.isFinite(waterfallSettings.waterfall_min_db) ||
      !Number.isFinite(waterfallSettings.waterfall_max_db)
    ) {
      setWaterfallError('Min dB floor and Max dB ceiling must be valid numbers.');
      return;
    }
    if (waterfallSettings.waterfall_min_db >= waterfallSettings.waterfall_max_db) {
      setWaterfallError('Min dB floor must be strictly less than Max dB ceiling.');
      return;
    }
    if (
      waterfallSettings.waterfall_dc_spike_removal &&
      (!Number.isFinite(waterfallSettings.waterfall_dc_spike_width_hz) ||
        waterfallSettings.waterfall_dc_spike_width_hz < 500 ||
        waterfallSettings.waterfall_dc_spike_width_hz > 20000)
    ) {
      setWaterfallError('DC spike width must be between 500 and 20000 Hz.');
      return;
    }
    const waterfallPayload = {
      ...waterfallSettings,
      waterfall_dc_spike_width_hz: Number.isFinite(
        waterfallSettings.waterfall_dc_spike_width_hz
      )
        ? waterfallSettings.waterfall_dc_spike_width_hz
        : 4000,
    };
    setWaterfallError(null);
    setWaterfallSaving(true);
    try {
      if (onSaveWaterfall) {
        await onSaveWaterfall(waterfallPayload);
      } else {
        const token = readStoredToken();
        const headers: HeadersInit = {
          'Content-Type': 'application/json',
          ...(token ? { Authorization: `Bearer ${token}` } : {}),
        };
        const res = await fetch('/api/system/settings', {
          method: 'POST',
          headers,
          body: JSON.stringify({
            ...waterfallPayload,
            waterfall_auto_range: waterfallPayload.waterfall_auto_range ? 1 : 0,
            waterfall_dc_spike_removal: waterfallPayload.waterfall_dc_spike_removal ? 1 : 0,
          }),
        });
        if (!res.ok) {
          throw new Error(`Failed to save waterfall settings (${res.status})`);
        }
      }
      setWaterfallSettings(waterfallPayload);
      updateUiSettings({
        waterfallColormap: waterfallSettings.waterfall_colormap as WaterfallColormap,
        waterfallBrightness: waterfallSettings.waterfall_brightness_offset,
        waterfallMinDb: waterfallSettings.waterfall_min_db,
        waterfallMaxDb: waterfallSettings.waterfall_max_db,
        waterfallAutoRange: waterfallSettings.waterfall_auto_range,
        waterfallFps: waterfallSettings.waterfall_fps,
      });
      setWaterfallSaved(true);
      setTimeout(() => setWaterfallSaved(false), 2500);
    } catch (err: any) {
      setWaterfallError(err?.message || 'Failed to save waterfall settings.');
      setWaterfallSaved(false);
    } finally {
      setWaterfallSaving(false);
    }
  };

  const handleSaveRecordingSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setRecordingError(null);
    setRecordingSaved(false);
    setRecordingSaving(true);
    try {
      if (onSaveRecording) {
        await onSaveRecording(recordingSettings);
      } else {
        const token = readStoredToken();
        const headers: HeadersInit = {
          'Content-Type': 'application/json',
          ...(token ? { Authorization: `Bearer ${token}` } : {}),
        };
        const res = await fetch('/api/system/settings', {
          method: 'POST',
          headers,
          body: JSON.stringify({
            ...recordingSettings,
            enable_squelch_tail_suppression: recordingSettings.enable_squelch_tail_suppression
              ? 1
              : 0,
          }),
        });
        if (!res.ok) {
          throw new Error(`Failed to save recording settings (${res.status})`);
        }
      }
      setRecordingSaved(true);
      setTimeout(() => setRecordingSaved(false), 2500);
      fetchServerSettingsAndTime();
    } catch (err: any) {
      setRecordingError(err?.message || 'Failed to save recording settings.');
      setRecordingSaved(false);
    } finally {
      setRecordingSaving(false);
    }
  };

  const handleSaveStorageSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setStorageError(null);
    setStorageSaved(false);
    setStorageSaving(true);
    try {
      await onSaveStorage(storageSettings);
      setStorageSaved(true);
      setTimeout(() => setStorageSaved(false), 2500);
    } catch (err: any) {
      setStorageError(err?.message || 'Failed to save storage settings.');
      setStorageSaved(false);
    } finally {
      setStorageSaving(false);
    }
  };

  const handlePasswordSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!currentPassword) {
      setPasswordStatus({ type: 'error', message: 'Current password is required.' });
      return;
    }
    if (newPassword.length < 5) {
      setPasswordStatus({ type: 'error', message: 'New password must be at least 5 characters.' });
      return;
    }
    if (newPassword !== confirmPassword) {
      setPasswordStatus({ type: 'error', message: 'New passwords do not match.' });
      return;
    }

    setPasswordStatus({ type: 'loading' });
    try {
      const res = await onChangePassword({
        old_password: currentPassword,
        new_password: newPassword,
      });
      if (res && res.error) {
        setPasswordStatus({ type: 'error', message: res.error });
      } else {
        setPasswordStatus({ type: 'success', message: 'Password changed successfully.' });
        setCurrentPassword('');
        setNewPassword('');
        setConfirmPassword('');
      }
    } catch (err: any) {
      setPasswordStatus({ type: 'error', message: err?.message || 'Failed to change password.' });
    }
  };

  const diskPercent =
    propDiskPercent !== undefined
      ? Math.max(0, Math.min(100, Math.round(propDiskPercent)))
      : Math.min(100, Math.round((diskUsedGB / (diskTotalGB || 1)) * 100));
  const activeSampleRate = dongleConfig.sample_rate ?? 2048000;

  const tabs: { id: SettingsTab; label: string; icon: React.ReactNode }[] = [
    { id: 'dongle', label: 'Dongle', icon: <Sliders className="w-3.5 h-3.5 shrink-0" /> },
    { id: 'channels', label: 'Channels', icon: <Radio className="w-3.5 h-3.5 shrink-0" /> },
    { id: 'waterfall', label: 'Waterfall', icon: <Activity className="w-3.5 h-3.5 shrink-0" /> },
    { id: 'recording', label: 'Recording', icon: <Mic className="w-3.5 h-3.5 shrink-0" /> },
    { id: 'storage', label: 'Storage', icon: <HardDrive className="w-3.5 h-3.5 shrink-0" /> },
    { id: 'password', label: 'Password', icon: <KeyRound className="w-3.5 h-3.5 shrink-0" /> },
    { id: 'interface', label: 'Interface', icon: <Monitor className="w-3.5 h-3.5 shrink-0" /> },
  ];

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-ui-bg/80 backdrop-blur-sm p-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-dialog-title"
    >
      <div
        data-testid="settings-modal-panel"
        className={`w-[820px] max-w-[95vw] h-[620px] max-h-[90vh] bg-ui-surface border border-ui-border rounded-cards overflow-hidden shadow-sm flex flex-col ${className}`}
      >
        {/* Header */}
        <div className="flex items-center justify-between px-6 py-4 border-b border-ui-border bg-ui-elevated shrink-0">
          <div className="flex items-center gap-2.5">
            <Sliders className="w-5 h-5 text-ui-accent" />
            <h2 id="settings-dialog-title" className="text-base font-medium text-ui-text">
              Settings &amp; Configuration
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded-inputs text-ui-muted hover:text-ui-text hover:bg-ui-surface transition-colors cursor-pointer"
            aria-label="Close settings"
          >
            <X className="w-5 h-5" />
          </button>
        </div>

        {/* Main Body: Left Vertical Tabs + Fixed-Frame Right Content */}
        <div className="flex flex-1 min-h-0 overflow-hidden bg-ui-bg">
          <div
            className="w-48 shrink-0 border-r border-ui-border bg-ui-surface p-3 flex flex-col gap-1 overflow-y-auto"
            role="tablist"
            aria-orientation="vertical"
          >
            {tabs.map((tab) => (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={activeTab === tab.id}
                onClick={() => setActiveTab(tab.id)}
                className={`w-full flex items-center gap-2.5 px-3 py-2.5 rounded-inputs text-xs font-medium text-left transition-colors cursor-pointer ${
                  activeTab === tab.id
                    ? 'bg-ui-accent/15 text-ui-accent border border-ui-accent/40'
                    : 'border border-transparent text-ui-muted hover:text-ui-text hover:bg-ui-elevated'
                }`}
              >
                {tab.icon}
                <span>{tab.label}</span>
              </button>
            ))}
          </div>

          {/* Tab Contents */}
          <div className="flex-1 min-w-0 p-6 overflow-y-auto">
            {/* TAB 1: DONGLE */}
            {activeTab === 'dongle' && (
              <form onSubmit={handleSaveDongleSubmit} className="space-y-5">
                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <label htmlFor="dongle-device-select" className="text-xs font-medium text-ui-text">
                      Detected RTL-SDR Device
                    </label>
                    <button
                      type="button"
                      onClick={refreshDevices}
                      className="text-[11px] text-ui-accent hover:underline cursor-pointer flex items-center gap-1 font-mono"
                    >
                      <span>Rescan Devices</span>
                    </button>
                  </div>
                  <select
                    id="dongle-device-select"
                    value={dongleConfig.device_index ?? 0}
                    onChange={(e) =>
                      setDongleConfig({ ...dongleConfig, device_index: parseInt(e.target.value, 10) })
                    }
                    className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none"
                  >
                    {devices.map((d) => (
                      <option key={d.index} value={d.index}>
                        {d.name}
                      </option>
                    ))}
                  </select>
                  <p className="text-[11px] text-ui-muted mt-1 font-mono">
                    Real-time RTL-SDR USB enumeration (device index).
                  </p>
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5 gap-3">
                    <label htmlFor="ppm-input" className="text-xs font-medium text-ui-text">
                      Frequency Calibration (PPM Correction)
                    </label>
                    <div className="flex items-center gap-1.5">
                      <label htmlFor="ppm-offset-input" className="text-[11px] font-mono text-ui-muted">
                        PPM Offset
                      </label>
                      <input
                        id="ppm-offset-input"
                        type="number"
                        aria-label="PPM Offset"
                        min={-100}
                        max={100}
                        step={1}
                        value={dongleConfig.ppm_offset ?? 0}
                        onChange={(e) => {
                          const raw = e.target.value;
                          if (raw === '') {
                            setDongleConfig({ ...dongleConfig, ppm_offset: 0 });
                            return;
                          }
                          const parsed = parseInt(raw, 10);
                          if (Number.isFinite(parsed)) {
                            setDongleConfig({
                              ...dongleConfig,
                              ppm_offset: Math.max(-100, Math.min(100, parsed)),
                            });
                          }
                        }}
                        className="w-16 bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-2 py-1 text-xs font-mono text-right text-ui-accent outline-none"
                      />
                    </div>
                  </div>
                  <input
                    id="ppm-input"
                    type="range"
                    min="-100"
                    max="100"
                    step="1"
                    value={dongleConfig.ppm_offset ?? 0}
                    onChange={(e) =>
                      setDongleConfig({ ...dongleConfig, ppm_offset: parseInt(e.target.value, 10) })
                    }
                    className="w-full accent-ui-accent cursor-pointer"
                  />
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <span className="text-xs font-medium text-ui-text">RF Gain Control &amp; Level</span>
                    <div className="flex items-center gap-3">
                      <label className="flex items-center gap-1.5 text-xs text-ui-muted cursor-pointer">
                        <input
                          type="radio"
                          name="gain_mode"
                          checked={dongleConfig.gain_mode === 'manual'}
                          onChange={() => setDongleConfig({ ...dongleConfig, gain_mode: 'manual' })}
                          className="accent-ui-accent"
                        />
                        <span>Manual</span>
                      </label>
                      <label className="flex items-center gap-1.5 text-xs text-ui-muted cursor-pointer">
                        <input
                          type="radio"
                          name="gain_mode"
                          checked={dongleConfig.gain_mode === 'auto'}
                          onChange={() => setDongleConfig({ ...dongleConfig, gain_mode: 'auto' })}
                          className="accent-ui-accent"
                        />
                        <span>Auto AGC</span>
                      </label>
                    </div>
                  </div>

                  {dongleConfig.gain_mode === 'manual' ? (
                    <div className="flex items-center gap-3">
                      <input
                        type="range"
                        aria-label="RF Gain Step"
                        min="0"
                        max={R820T_GAIN_STEPS.length - 1}
                        step="1"
                        value={
                          R820T_GAIN_STEPS.indexOf(dongleConfig.rf_gain ?? 38.6) >= 0
                            ? R820T_GAIN_STEPS.indexOf(dongleConfig.rf_gain ?? 38.6)
                            : 21
                        }
                        onChange={(e) => {
                          const idx = parseInt(e.target.value, 10);
                          setDongleConfig({ ...dongleConfig, rf_gain: R820T_GAIN_STEPS[idx] });
                        }}
                        className="flex-1 accent-ui-accent cursor-pointer"
                      />
                      <span className="font-mono text-xs text-ui-accent w-16 text-right">
                        {(dongleConfig.rf_gain ?? 38.6).toFixed(1)} dB
                      </span>
                    </div>
                  ) : (
                    <div className="p-2 bg-ui-surface border border-ui-border rounded-inputs text-xs text-ui-muted font-mono">
                      Hardware Automatic Gain Control (AGC) enabled.
                    </div>
                  )}
                </div>

                <div className="grid grid-cols-2 gap-4">
                  <div>
                    <label className="block text-xs font-medium text-ui-text mb-1.5">
                      Hardware 4.5V Bias-Tee
                    </label>
                    <button
                      type="button"
                      onClick={() =>
                        setDongleConfig({
                          ...dongleConfig,
                          bias_tee: dongleConfig.bias_tee === 1 ? 0 : 1,
                        })
                      }
                      className={`w-full py-2 px-3 rounded-inputs border text-xs font-mono transition-colors cursor-pointer ${
                        dongleConfig.bias_tee === 1
                          ? 'bg-ui-warn/20 border-ui-warn text-ui-warn font-medium'
                          : 'bg-ui-surface border-ui-border text-ui-muted'
                      }`}
                    >
                      {dongleConfig.bias_tee === 1 ? 'BIAS-TEE ACTIVE (4.5V)' : 'BIAS-TEE OFF'}
                    </button>
                  </div>

                  <div>
                    <label htmlFor="direct-sampling" className="block text-xs font-medium text-ui-text mb-1.5">
                      Direct Sampling Mode
                    </label>
                    <select
                      id="direct-sampling"
                      value={dongleConfig.direct_sampling ?? 0}
                      onChange={(e) =>
                        setDongleConfig({
                          ...dongleConfig,
                          direct_sampling: parseInt(e.target.value, 10),
                        })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none"
                    >
                      <option value={0}>Disabled (24 - 1766 MHz)</option>
                      <option value={1}>I-branch Enabled (HF 0-24 MHz)</option>
                      <option value={2}>Q-branch Enabled (HF 0-24 MHz)</option>
                    </select>
                  </div>
                </div>

                <div className="grid grid-cols-3 gap-4">
                  <div>
                    <label htmlFor="dongle-sample-rate" className="block text-xs font-medium text-ui-text mb-1.5">
                      Sample Rate
                    </label>
                    <select
                      id="dongle-sample-rate"
                      value={dongleConfig.sample_rate ?? 2048000}
                      onChange={(e) =>
                        setDongleConfig({ ...dongleConfig, sample_rate: parseInt(e.target.value, 10) })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none font-mono"
                    >
                      <option value={1024000}>1.024 MS/s</option>
                      <option value={1536000}>1.536 MS/s</option>
                      <option value={2048000}>2.048 MS/s (Default)</option>
                      <option value={2400000}>2.400 MS/s</option>
                    </select>
                  </div>

                  <div>
                    <label htmlFor="dongle-pre-roll" className="block text-xs font-medium text-ui-text mb-1.5">
                      Pre-Roll Ring Buffer
                    </label>
                    <select
                      id="dongle-pre-roll"
                      value={dongleConfig.pre_roll_ms ?? 500}
                      onChange={(e) =>
                        setDongleConfig({ ...dongleConfig, pre_roll_ms: parseInt(e.target.value, 10) })
                      }
                      className="w-full bg-ui-surface border border-ui-border rounded-inputs px-3 py-2 text-xs text-ui-text outline-none font-mono"
                    >
                      <option value={200}>200 ms</option>
                      <option value={500}>500 ms (Recommended)</option>
                      <option value={1000}>1000 ms</option>
                    </select>
                  </div>

                  <div>
                    <label htmlFor="dongle-hang-time" className="block text-xs font-medium text-ui-text mb-1.5">
                      Squelch Hang Time
                    </label>
                    <select
                      id="dongle-hang-time"
                      value={dongleConfig.hang_time_ms ?? 800}
                      onChange={(e) =>
                        setDongleConfig({ ...dongleConfig, hang_time_ms: parseInt(e.target.value, 10) })
                      }
                      className="w-full bg-ui-surface border border-ui-border rounded-inputs px-3 py-2 text-xs text-ui-text outline-none font-mono"
                    >
                      <option value={500}>500 ms</option>
                      <option value={800}>800 ms (Standard)</option>
                      <option value={1500}>1500 ms</option>
                    </select>
                  </div>
                </div>

                {dongleError && (
                  <div
                    role="alert"
                    className="flex items-center gap-2 p-2.5 rounded-inputs bg-ui-rec/10 border border-ui-rec/40 text-ui-rec text-xs font-mono"
                  >
                    <AlertCircle className="w-4 h-4 shrink-0" />
                    <span>{dongleError}</span>
                  </div>
                )}

                <div className="flex items-center justify-between pt-3 border-t border-ui-border">
                  <div className="flex items-center gap-2">
                    {onRestartDongle && (
                      <button
                        type="button"
                        disabled={dongleRestarting || dongleSaving}
                        onClick={handleRestartDongleClick}
                        className="flex items-center gap-1.5 px-3 py-2 bg-ui-elevated hover:border-ui-accent text-ui-text border border-ui-border rounded-buttons transition-colors text-xs cursor-pointer disabled:opacity-50"
                      >
                        <RotateCw
                          className={`w-3.5 h-3.5 ${dongleRestarting ? 'animate-spin text-ui-accent' : ''}`}
                        />
                        <span>{dongleRestarting ? 'Restarting Device...' : 'Restart Device'}</span>
                      </button>
                    )}
                    {dongleRestartFeedback && (
                      <span className="text-xs text-ui-muted font-mono">{dongleRestartFeedback}</span>
                    )}
                  </div>

                  <div className="flex items-center gap-2">
                    {dongleSaved && (
                      <span className="text-xs text-ui-ok flex items-center gap-1.5 font-mono">
                        <Check className="w-3.5 h-3.5" />
                        <span>Configuration saved and applied.</span>
                      </span>
                    )}

                    <button
                      type="submit"
                      disabled={dongleSaving || dongleRestarting}
                      className="flex items-center gap-2 px-4 py-2 bg-ui-accent text-white font-medium rounded-buttons hover:opacity-90 transition-opacity text-xs cursor-pointer ml-auto"
                    >
                      <Save className="w-4 h-4" />
                      <span>{dongleSaving ? 'Applying...' : 'Apply & Reconfigure Dongle'}</span>
                    </button>
                  </div>
                </div>
              </form>
            )}

            {/* TAB 2: CHANNELS (1..3 Frequencies per Preset) */}
            {activeTab === 'channels' && (
              <div className="space-y-4">
                <div className="flex items-center justify-between">
                  <div>
                    <h3 className="text-sm font-medium text-ui-text">Radio Channel Presets</h3>
                    <p className="text-xs text-ui-muted">
                      Manage 1–3 simultaneous frequencies per channel within RTL-SDR usable bandwidth.
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => {
                      setEditingPreset(null);
                      setShowAddPreset(!showAddPreset);
                    }}
                    className="flex items-center gap-1.5 px-3 py-1.5 bg-ui-surface border border-ui-border hover:border-ui-accent text-ui-text rounded-buttons text-xs transition-colors cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5 text-ui-accent" />
                    <span>Add New Channel</span>
                  </button>
                </div>

                {showAddPreset && (
                  <ChannelEditorForm
                    title="Add Channel Preset"
                    submitLabel="Save Channel"
                    sampleRate={activeSampleRate}
                    onCancel={() => setShowAddPreset(false)}
                    onSubmit={async ({
                      name,
                      category,
                      modulation,
                      squelch_threshold,
                      frequencies,
                    }) => {
                      await onSavePreset?.({
                        name,
                        category,
                        frequencies,
                        frequency_hz: frequencies[0].frequency_hz,
                        modulation,
                        squelch_threshold,
                      });
                      setShowAddPreset(false);
                    }}
                  />
                )}

                {editingPreset && (
                  <ChannelEditorForm
                    key={String(editingPreset.id)}
                    title={`Edit Channel Preset: ${editingPreset.name}`}
                    submitLabel="Update Channel"
                    initialName={editingPreset.name}
                    initialCategory={editingPreset.category || 'General'}
                    initialFreqs={getPresetSubChannels(editingPreset).map((ch) => ({
                      name: ch.name || '',
                      frequencyMHz: formatFreqMHz(ch.frequency_hz),
                    }))}
                    initialModulation={
                      getPresetSubChannels(editingPreset)[0]?.modulation || 'AM'
                    }
                    initialSquelch={
                      getPresetSubChannels(editingPreset)[0]?.squelch_threshold ?? -42.0
                    }
                    sampleRate={activeSampleRate}
                    onCancel={() => setEditingPreset(null)}
                    onSubmit={async ({
                      name,
                      category,
                      modulation,
                      squelch_threshold,
                      frequencies,
                    }) => {
                      await onSavePreset?.({
                        id: editingPreset.id,
                        name,
                        category,
                        frequencies,
                        frequency_hz: frequencies[0].frequency_hz,
                        modulation,
                        squelch_threshold,
                      });
                      setEditingPreset(null);
                    }}
                  />
                )}

                {/* High-Density Presets Table */}
                <div className="border border-ui-border rounded-inputs overflow-hidden bg-ui-surface">
                  <table className="w-full text-left text-xs">
                    <thead className="bg-ui-elevated text-ui-muted font-mono text-[11px] border-b border-ui-border">
                      <tr>
                        <th className="py-2 px-3">Name</th>
                        <th className="py-2 px-3">Frequencies (MHz)</th>
                        <th className="py-2 px-3">Category</th>
                        <th className="py-2 px-3 text-right">Actions</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-ui-border font-mono">
                      {presets.length === 0 ? (
                        <tr>
                          <td colSpan={4} className="py-4 text-center text-ui-muted font-sans">
                            No presets configured.
                          </td>
                        </tr>
                      ) : (
                        presets.map((p) => {
                          const subList = getPresetSubChannels(p);
                          return (
                            <tr key={String(p.id ?? p.name)} className="hover:bg-ui-elevated/60">
                              <td className="py-2 px-3 text-ui-text font-sans font-medium">{p.name}</td>
                              <td className="py-2 px-3 text-ui-text">
                                <div className="flex flex-wrap gap-1">
                                  {subList.map((ch, i) => (
                                    <span
                                      key={i}
                                      className="px-1.5 py-0.5 rounded bg-ui-bg border border-ui-border text-[10px]"
                                    >
                                      {formatFreqMHz(ch.frequency_hz)} {ch.modulation}
                                    </span>
                                  ))}
                                </div>
                              </td>
                              <td className="py-2 px-3">
                                <span className="text-[10px] px-1.5 py-0.5 rounded bg-ui-bg text-ui-muted border border-ui-border font-sans">
                                  {p.category || 'General'}
                                </span>
                              </td>
                              <td className="py-2 px-3 text-right whitespace-nowrap">
                                <button
                                  type="button"
                                  onClick={() => {
                                    setShowAddPreset(false);
                                    setEditingPreset(p);
                                  }}
                                  className="text-ui-muted hover:text-ui-accent p-1 transition-colors cursor-pointer mr-1"
                                  title="Edit Channel"
                                  aria-label={`Edit ${p.name}`}
                                >
                                  <Edit2 className="w-3.5 h-3.5" />
                                </button>
                                {onDeletePreset && p.id !== undefined && (
                                  <button
                                    type="button"
                                    onClick={() => onDeletePreset(p.id)}
                                    className="text-ui-muted hover:text-ui-rec p-1 transition-colors cursor-pointer"
                                    title="Delete Channel"
                                    aria-label={`Delete ${p.name}`}
                                  >
                                    <Trash2 className="w-3.5 h-3.5" />
                                  </button>
                                )}
                              </td>
                            </tr>
                          );
                        })
                      )}
                    </tbody>
                  </table>
                </div>
              </div>
            )}

            {/* TAB 3: WATERFALL (NovaSDR RF Waterfall Engine) */}
            {activeTab === 'waterfall' && (
              <form onSubmit={handleSaveWaterfallSubmit} className="space-y-4">
                <div>
                  <h3 className="text-sm font-medium text-ui-text">RF Waterfall Engine</h3>
                  <p className="text-xs text-ui-muted">
                    Configure server-side FFT PSD processing and default colormap scaling.
                  </p>
                </div>

                {waterfallError && (
                  <div
                    role="alert"
                    className="flex items-center gap-2 p-2.5 rounded-inputs bg-ui-rec/10 border border-ui-rec/40 text-ui-rec text-xs font-mono"
                  >
                    <AlertCircle className="w-4 h-4 shrink-0" />
                    <span>{waterfallError}</span>
                  </div>
                )}

                <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                  <div>
                    <label htmlFor="wf-fft-size" className="block text-xs font-medium text-ui-text mb-1.5">
                      FFT Size
                    </label>
                    <select
                      id="wf-fft-size"
                      aria-label="FFT Size"
                      value={waterfallSettings.waterfall_fft_size}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_fft_size: parseInt(e.target.value, 10),
                        })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none"
                    >
                      <option value={4096}>4096</option>
                      <option value={8192}>8192</option>
                      <option value={16384}>16384 (Default)</option>
                      <option value={32768}>32768</option>
                      <option value={65536}>65536 (High-Res)</option>
                    </select>
                  </div>

                  <div>
                    <label htmlFor="wf-width" className="block text-xs font-medium text-ui-text mb-1.5">
                      Waterfall Width (Bins)
                    </label>
                    <select
                      id="wf-width"
                      aria-label="Waterfall Width"
                      value={waterfallSettings.waterfall_size}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_size: parseInt(e.target.value, 10),
                        })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none"
                    >
                      <option value={512}>512</option>
                      <option value={1024}>1024 (Default)</option>
                      <option value={2048}>2048</option>
                    </select>
                  </div>

                  <div>
                    <label htmlFor="wf-compression" className="block text-xs font-medium text-ui-text mb-1.5">
                      Compression
                    </label>
                    <select
                      id="wf-compression"
                      aria-label="Compression"
                      value={waterfallSettings.waterfall_compression}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_compression: e.target.value as 'zstd' | 'none',
                        })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none"
                    >
                      <option value="zstd">Zstandard (zstd)</option>
                      <option value="none">Uncompressed (none)</option>
                    </select>
                  </div>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div>
                    <label htmlFor="wf-colormap-select" className="block text-xs font-medium text-ui-text mb-1.5">
                      Default Colormap
                    </label>
                    <select
                      id="wf-colormap-select"
                      aria-label="Colormap"
                      value={waterfallSettings.waterfall_colormap}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_colormap: e.target.value,
                        })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none"
                    >
                      {WATERFALL_COLORMAPS.map((cmap) => (
                        <option key={cmap} value={cmap}>
                          {cmap}
                        </option>
                      ))}
                    </select>
                  </div>

                  <div>
                    <label htmlFor="wf-fps-select" className="block text-xs font-medium text-ui-text mb-1.5">
                      Target FPS
                    </label>
                    <select
                      id="wf-fps-select"
                      aria-label="Target FPS"
                      value={waterfallSettings.waterfall_fps}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_fps: parseInt(e.target.value, 10),
                        })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none"
                    >
                      <option value={10}>10 FPS</option>
                      <option value={20}>20 FPS (Default)</option>
                      <option value={30}>30 FPS</option>
                      <option value={60}>60 FPS</option>
                    </select>
                  </div>
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <label htmlFor="wf-brightness" className="text-xs font-medium text-ui-text">
                      Brightness Offset
                    </label>
                    <span className="text-xs font-mono text-ui-accent">
                      {waterfallSettings.waterfall_brightness_offset} dB
                    </span>
                  </div>
                  <input
                    id="wf-brightness"
                    type="range"
                    min="-40"
                    max="40"
                    step="1"
                    value={waterfallSettings.waterfall_brightness_offset}
                    onChange={(e) =>
                      setWaterfallSettings({
                        ...waterfallSettings,
                        waterfall_brightness_offset: parseInt(e.target.value, 10),
                      })
                    }
                    className="w-full accent-ui-accent cursor-pointer"
                  />
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-3 gap-4 items-end">
                  <div>
                    <label htmlFor="wf-min-db" className="block text-xs font-medium text-ui-text mb-1.5">
                      Min dB Floor
                    </label>
                    <input
                      id="wf-min-db"
                      type="number"
                      aria-label="Min dB Floor"
                      value={
                        Number.isFinite(waterfallSettings.waterfall_min_db)
                          ? waterfallSettings.waterfall_min_db
                          : ''
                      }
                      onChange={(e) => {
                        const raw = e.target.value;
                        if (raw === '') {
                          setWaterfallSettings({
                            ...waterfallSettings,
                            waterfall_min_db: Number.NaN,
                          });
                        } else {
                          const parsed = parseFloat(raw);
                          setWaterfallSettings({
                            ...waterfallSettings,
                            waterfall_min_db: Number.isFinite(parsed) ? parsed : Number.NaN,
                          });
                        }
                      }}
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none"
                    />
                  </div>

                  <div>
                    <label htmlFor="wf-max-db" className="block text-xs font-medium text-ui-text mb-1.5">
                      Max dB Ceiling
                    </label>
                    <input
                      id="wf-max-db"
                      type="number"
                      aria-label="Max dB Ceiling"
                      value={
                        Number.isFinite(waterfallSettings.waterfall_max_db)
                          ? waterfallSettings.waterfall_max_db
                          : ''
                      }
                      onChange={(e) => {
                        const raw = e.target.value;
                        if (raw === '') {
                          setWaterfallSettings({
                            ...waterfallSettings,
                            waterfall_max_db: Number.NaN,
                          });
                        } else {
                          const parsed = parseFloat(raw);
                          setWaterfallSettings({
                            ...waterfallSettings,
                            waterfall_max_db: Number.isFinite(parsed) ? parsed : Number.NaN,
                          });
                        }
                      }}
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none"
                    />
                  </div>

                  <label className="flex items-center gap-2 bg-ui-surface border border-ui-border rounded-inputs px-3 py-2 cursor-pointer">
                    <input
                      type="checkbox"
                      aria-label="Auto Range"
                      checked={waterfallSettings.waterfall_auto_range}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_auto_range: e.target.checked,
                        })
                      }
                      className="accent-ui-accent"
                    />
                    <span className="text-xs text-ui-text font-medium">Auto Range</span>
                  </label>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 items-end">
                  <label className="flex items-center gap-2 bg-ui-surface border border-ui-border rounded-inputs px-3 py-2 cursor-pointer">
                    <input
                      type="checkbox"
                      aria-label="Remove DC Spike"
                      checked={waterfallSettings.waterfall_dc_spike_removal}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_dc_spike_removal: e.target.checked,
                        })
                      }
                      className="accent-ui-accent"
                    />
                    <span className="text-xs text-ui-text font-medium">Remove DC Spike</span>
                  </label>

                  <div>
                    <label htmlFor="wf-dc-width" className="block text-xs font-medium text-ui-text mb-1.5">
                      DC Spike Width (Hz)
                    </label>
                    <input
                      id="wf-dc-width"
                      type="number"
                      min="500"
                      max="20000"
                      step="100"
                      aria-label="DC Spike Width"
                      disabled={!waterfallSettings.waterfall_dc_spike_removal}
                      value={waterfallSettings.waterfall_dc_spike_width_hz}
                      onChange={(e) =>
                        setWaterfallSettings({
                          ...waterfallSettings,
                          waterfall_dc_spike_width_hz: parseInt(e.target.value, 10),
                        })
                      }
                      className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text font-mono outline-none disabled:opacity-50"
                    />
                  </div>
                </div>

                <div className="flex items-center justify-between pt-3 border-t border-ui-border">
                  {waterfallSaved ? (
                    <span className="text-xs text-ui-ok flex items-center gap-1.5 font-mono">
                      <Check className="w-3.5 h-3.5" />
                      <span>Waterfall settings saved.</span>
                    </span>
                  ) : (
                    <span />
                  )}

                  <button
                    type="submit"
                    disabled={waterfallSaving}
                    className="flex items-center gap-2 px-4 py-2 bg-ui-accent text-white font-medium rounded-buttons hover:opacity-90 transition-opacity text-xs cursor-pointer"
                  >
                    <Save className="w-4 h-4" />
                    <span>{waterfallSaving ? 'Saving...' : 'Save Waterfall Settings'}</span>
                  </button>
                </div>
              </form>
            )}

            {/* TAB 4: RECORDING SETUP */}
            {activeTab === 'recording' && (
              <form onSubmit={handleSaveRecordingSubmit} className="space-y-5">
                <div className="bg-ui-surface border border-ui-border rounded-cards p-4 space-y-2 font-mono">
                  <div className="flex items-center justify-between text-xs">
                    <span className="text-ui-text flex items-center gap-1.5 font-sans font-medium">
                      <Clock className="w-3.5 h-3.5 text-ui-accent" />
                      <span>Host / Server Time</span>
                    </span>
                    <span className="text-ui-accent font-semibold">
                      {serverTimeData?.server_time_formatted || 'Synchronizing...'}{' '}
                      {serverTimeData?.tz_abbreviation || ''}
                    </span>
                  </div>
                  <div className="flex items-center justify-between text-[11px] text-ui-muted">
                    <span>Active Timezone: {serverTimeData?.timezone || 'Auto-detecting'}</span>
                    <span>Offset: {serverTimeData?.utc_offset_str || 'UTC'}</span>
                  </div>
                </div>

                <div>
                  <label htmlFor="server-timezone" className="block text-xs font-medium text-ui-text mb-1.5">
                    Server Timezone
                  </label>
                  <select
                    id="server-timezone"
                    value={recordingSettings.server_timezone}
                    onChange={(e) =>
                      setRecordingSettings({ ...recordingSettings, server_timezone: e.target.value })
                    }
                    className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none font-mono"
                  >
                    <option value="auto">
                      auto (Auto-detect host system: {serverTimeData?.timezone || 'Host OS'})
                    </option>
                    <option value="Asia/Jayapura">Asia/Jayapura (WIT · UTC+09:00)</option>
                    <option value="Asia/Makassar">Asia/Makassar (WITA · UTC+08:00)</option>
                    <option value="Asia/Jakarta">Asia/Jakarta (WIB · UTC+07:00)</option>
                    <option value="UTC">UTC (Coordinated Universal Time)</option>
                    <option value="Asia/Singapore">Asia/Singapore (SGT · UTC+08:00)</option>
                    <option value="Asia/Bangkok">Asia/Bangkok (ICT · UTC+07:00)</option>
                    <option value="Asia/Tokyo">Asia/Tokyo (JST · UTC+09:00)</option>
                    <option value="Australia/Sydney">Australia/Sydney (AEST · UTC+10:00)</option>
                    <option value="Europe/London">Europe/London (GMT/BST)</option>
                    <option value="America/New_York">America/New_York (EST/EDT)</option>
                  </select>
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <label htmlFor="min-speech-duration" className="text-xs font-medium text-ui-text">
                      Minimum Speech Duration
                    </label>
                    <span className="text-xs font-mono text-ui-accent font-semibold">
                      {recordingSettings.min_speech_duration_ms} ms (
                      {(recordingSettings.min_speech_duration_ms / 1000).toFixed(2)}s)
                    </span>
                  </div>
                  <div className="flex flex-wrap items-center gap-2 mb-2">
                    {[150, 200, 300, 500, 1000].map((ms) => (
                      <button
                        key={ms}
                        type="button"
                        onClick={() =>
                          setRecordingSettings({ ...recordingSettings, min_speech_duration_ms: ms })
                        }
                        className={`px-2.5 py-1 rounded-buttons text-[11px] font-mono transition-colors cursor-pointer border ${
                          recordingSettings.min_speech_duration_ms === ms
                            ? 'bg-ui-accent/20 border-ui-accent text-ui-accent font-medium'
                            : 'bg-ui-surface border-ui-border text-ui-muted hover:text-ui-text'
                        }`}
                      >
                        {ms}ms {ms === 200 ? '(Recommended)' : ''}
                      </button>
                    ))}
                  </div>
                  <input
                    id="min-speech-duration"
                    type="range"
                    min="50"
                    max="2000"
                    step="50"
                    value={recordingSettings.min_speech_duration_ms}
                    onChange={(e) =>
                      setRecordingSettings({
                        ...recordingSettings,
                        min_speech_duration_ms: parseInt(e.target.value, 10),
                      })
                    }
                    className="w-full accent-ui-accent cursor-pointer"
                  />
                </div>

                <div className="bg-ui-surface border border-ui-border rounded-cards p-3.5 flex items-start gap-3">
                  <input
                    id="squelch-tail-suppress"
                    type="checkbox"
                    checked={recordingSettings.enable_squelch_tail_suppression}
                    onChange={(e) =>
                      setRecordingSettings({
                        ...recordingSettings,
                        enable_squelch_tail_suppression: e.target.checked,
                      })
                    }
                    className="mt-0.5 accent-ui-accent cursor-pointer w-4 h-4 rounded"
                  />
                  <div>
                    <label
                      htmlFor="squelch-tail-suppress"
                      className="text-xs font-medium text-ui-text cursor-pointer block"
                    >
                      Enable Squelch Tail &amp; Pop Suppression
                    </label>
                    <p className="text-[11px] text-ui-muted mt-0.5 font-mono">
                      Filters out sudden squelch hiss bursts and PTT unkey click pops when speech stops.
                    </p>
                  </div>
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <label htmlFor="rec-pre-roll" className="text-xs font-medium text-ui-text">
                      Pre-Roll Ring Buffer
                    </label>
                    <span className="text-xs font-mono text-ui-accent font-semibold">
                      {recordingSettings.pre_roll_ms} ms
                    </span>
                  </div>
                  <input
                    id="rec-pre-roll"
                    type="range"
                    min="100"
                    max="2000"
                    step="50"
                    value={recordingSettings.pre_roll_ms}
                    onChange={(e) =>
                      setRecordingSettings({
                        ...recordingSettings,
                        pre_roll_ms: parseInt(e.target.value, 10),
                      })
                    }
                    className="w-full accent-ui-accent cursor-pointer"
                  />
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <label htmlFor="rec-hang-time" className="text-xs font-medium text-ui-text">
                      Hang Time (Silence Delay)
                    </label>
                    <span className="text-xs font-mono text-ui-accent font-semibold">
                      {recordingSettings.hang_time_ms} ms
                    </span>
                  </div>
                  <input
                    id="rec-hang-time"
                    type="range"
                    min="200"
                    max="3000"
                    step="100"
                    value={recordingSettings.hang_time_ms}
                    onChange={(e) =>
                      setRecordingSettings({
                        ...recordingSettings,
                        hang_time_ms: parseInt(e.target.value, 10),
                      })
                    }
                    className="w-full accent-ui-accent cursor-pointer"
                  />
                </div>

                <div>
                  <label htmlFor="max-transmission" className="block text-xs font-medium text-ui-text mb-1.5">
                    Maximum Transmission Duration
                  </label>
                  <select
                    id="max-transmission"
                    value={recordingSettings.max_transmission_sec}
                    onChange={(e) =>
                      setRecordingSettings({
                        ...recordingSettings,
                        max_transmission_sec: parseInt(e.target.value, 10),
                      })
                    }
                    className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none font-mono"
                  >
                    <option value={30}>30 Seconds</option>
                    <option value={60}>1 Minute (60s)</option>
                    <option value={120}>2 Minutes (120s)</option>
                    <option value={300}>5 Minutes (300s - Default)</option>
                    <option value={600}>10 Minutes (600s)</option>
                    <option value={1800}>30 Minutes (1800s)</option>
                  </select>
                </div>

                {recordingError && (
                  <div
                    role="alert"
                    className="flex items-center gap-2 p-2.5 rounded-inputs bg-ui-rec/10 border border-ui-rec/40 text-ui-rec text-xs font-mono"
                  >
                    <AlertCircle className="w-4 h-4 shrink-0" />
                    <span>{recordingError}</span>
                  </div>
                )}

                <div className="flex items-center justify-between pt-3 border-t border-ui-border">
                  {recordingSaved ? (
                    <span className="text-xs text-ui-ok flex items-center gap-1.5 font-mono">
                      <Check className="w-3.5 h-3.5" />
                      <span>Recording settings saved and applied to receiver.</span>
                    </span>
                  ) : (
                    <span />
                  )}

                  <button
                    type="submit"
                    disabled={recordingSaving}
                    className="flex items-center gap-2 px-4 py-2 bg-ui-accent text-white font-medium rounded-buttons hover:opacity-90 transition-opacity text-xs cursor-pointer ml-auto"
                  >
                    <Save className="w-4 h-4" />
                    <span>{recordingSaving ? 'Saving...' : 'Save Recording Setup'}</span>
                  </button>
                </div>
              </form>
            )}

            {/* TAB 5: STORAGE */}
            {activeTab === 'storage' && (
              <form onSubmit={handleSaveStorageSubmit} className="space-y-5">
                <div className="bg-ui-surface border border-ui-border rounded-cards p-4 space-y-2">
                  <div className="flex items-center justify-between text-xs font-mono">
                    <span className="text-ui-muted">Current Storage Status</span>
                    <span className="text-ui-text">
                      {diskUsedGB.toFixed(1)} GB / {diskTotalGB.toFixed(1)} GB ({diskPercent}%)
                    </span>
                  </div>
                  <div className="w-full h-2 bg-ui-bg rounded-full overflow-hidden border border-ui-border">
                    <div
                      className={`h-full rounded-full transition-all duration-300 ${
                        diskPercent > 90
                          ? 'bg-ui-rec'
                          : diskPercent > 75
                          ? 'bg-ui-warn'
                          : 'bg-ui-ok'
                      }`}
                      style={{ width: `${diskPercent}%` }}
                    />
                  </div>
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <label htmlFor="retention-days" className="text-xs font-medium text-ui-text">
                      Retention Period (Days)
                    </label>
                    <span className="text-xs font-mono text-ui-accent">
                      {storageSettings.retention_days} Days
                    </span>
                  </div>
                  <input
                    id="retention-days"
                    type="range"
                    min="1"
                    max="180"
                    step="1"
                    value={storageSettings.retention_days}
                    onChange={(e) =>
                      setStorageSettings({
                        ...storageSettings,
                        retention_days: parseInt(e.target.value, 10),
                      })
                    }
                    className="w-full accent-ui-accent cursor-pointer"
                  />
                </div>

                <div>
                  <div className="flex items-center justify-between mb-1.5">
                    <label htmlFor="quota-percent" className="text-xs font-medium text-ui-text">
                      Maximum Disk Quota (%)
                    </label>
                    <span className="text-xs font-mono text-ui-accent">
                      {storageSettings.max_disk_usage_percent}%
                    </span>
                  </div>
                  <input
                    id="quota-percent"
                    type="range"
                    min="50"
                    max="95"
                    step="1"
                    value={storageSettings.max_disk_usage_percent}
                    onChange={(e) =>
                      setStorageSettings({
                        ...storageSettings,
                        max_disk_usage_percent: parseInt(e.target.value, 10),
                      })
                    }
                    className="w-full accent-ui-accent cursor-pointer"
                  />
                </div>

                <div>
                  <label className="block text-xs font-medium text-ui-text mb-1.5">
                    Audio Recording Format
                  </label>
                  <div className="grid grid-cols-2 gap-2.5 text-xs font-mono">
                    {[
                      { id: 'opus', title: 'Opus (.opus)', desc: 'Voice compression (16kbps)' },
                      { id: 'flac', title: 'FLAC (.flac)', desc: 'Lossless compressed audio' },
                      { id: 'wav', title: 'WAV (.wav)', desc: 'Uncompressed 16-bit PCM' },
                      { id: 'mp3', title: 'MP3 (.mp3)', desc: 'Universal MPEG audio' },
                    ].map((fmt) => (
                      <button
                        key={fmt.id}
                        type="button"
                        onClick={() => setStorageSettings({ ...storageSettings, audio_format: fmt.id })}
                        className={`py-2 px-3 rounded-inputs border transition-colors cursor-pointer text-left ${
                          storageSettings.audio_format === fmt.id
                            ? 'bg-ui-accent/15 text-ui-accent border-ui-accent'
                            : 'bg-ui-surface text-ui-text border-ui-border'
                        }`}
                      >
                        <div className="font-semibold">{fmt.title}</div>
                        <div className="text-[10px] text-ui-muted">{fmt.desc}</div>
                      </button>
                    ))}
                  </div>
                </div>

                {storageError && (
                  <div
                    role="alert"
                    className="flex items-center gap-2 p-2.5 rounded-inputs bg-ui-rec/10 border border-ui-rec/40 text-ui-rec text-xs font-mono"
                  >
                    <AlertCircle className="w-4 h-4 shrink-0" />
                    <span>{storageError}</span>
                  </div>
                )}

                <div className="flex items-center justify-between pt-3 border-t border-ui-border">
                  {storageSaved ? (
                    <span className="text-xs text-ui-ok flex items-center gap-1.5 font-mono">
                      <Check className="w-3.5 h-3.5" />
                      <span>Storage settings saved.</span>
                    </span>
                  ) : (
                    <span />
                  )}

                  <button
                    type="submit"
                    disabled={storageSaving}
                    className="flex items-center gap-2 px-4 py-2 bg-ui-accent text-white font-medium rounded-buttons hover:opacity-90 transition-opacity text-xs cursor-pointer ml-auto"
                  >
                    <Save className="w-4 h-4" />
                    <span>{storageSaving ? 'Saving...' : 'Save Storage'}</span>
                  </button>
                </div>
              </form>
            )}

            {/* TAB 6: PASSWORD */}
            {activeTab === 'password' && (
              <form onSubmit={handlePasswordSubmit} className="space-y-4 max-w-md mx-auto">
                <div>
                  <label htmlFor="current-password" className="block text-xs font-medium text-ui-text mb-1">
                    Current Password
                  </label>
                  <input
                    id="current-password"
                    type="password"
                    required
                    value={currentPassword}
                    onChange={(e) => setCurrentPassword(e.target.value)}
                    className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none"
                  />
                </div>

                <div>
                  <label htmlFor="new-password" className="block text-xs font-medium text-ui-text mb-1">
                    New Password
                  </label>
                  <input
                    id="new-password"
                    type="password"
                    required
                    value={newPassword}
                    onChange={(e) => setNewPassword(e.target.value)}
                    className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none"
                  />
                </div>

                <div>
                  <label htmlFor="confirm-password" className="block text-xs font-medium text-ui-text mb-1">
                    Confirm New Password
                  </label>
                  <input
                    id="confirm-password"
                    type="password"
                    required
                    value={confirmPassword}
                    onChange={(e) => setConfirmPassword(e.target.value)}
                    className="w-full bg-ui-surface border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none"
                  />
                </div>

                {passwordStatus.type === 'error' && (
                  <div className="flex items-center gap-2 p-2.5 bg-ui-rec/10 border border-ui-rec/40 rounded-inputs text-xs text-ui-rec">
                    <AlertCircle className="w-4 h-4 flex-shrink-0" />
                    <span>{passwordStatus.message}</span>
                  </div>
                )}

                {passwordStatus.type === 'success' && (
                  <div className="flex items-center gap-2 p-2.5 bg-ui-ok/10 border border-ui-ok/40 rounded-inputs text-xs text-ui-ok">
                    <Check className="w-4 h-4 flex-shrink-0" />
                    <span>{passwordStatus.message}</span>
                  </div>
                )}

                <div className="pt-2 flex justify-end">
                  <button
                    type="submit"
                    disabled={passwordStatus.type === 'loading'}
                    className="px-4 py-2 bg-ui-accent text-white font-medium rounded-buttons hover:opacity-90 transition-opacity text-xs cursor-pointer"
                  >
                    {passwordStatus.type === 'loading' ? 'Updating...' : 'Update Password'}
                  </button>
                </div>
              </form>
            )}

            {/* TAB 7: INTERFACE */}
            {activeTab === 'interface' && (
              <div className="space-y-6">
                {/* Theme Switcher */}
                <div>
                  <h3 className="text-sm font-medium text-ui-text mb-1">Display Theme</h3>
                  <p className="text-xs text-ui-muted mb-3">
                    Switch between Night Mode (default) and high-contrast Light Mode.
                  </p>
                  <div className="grid grid-cols-2 gap-3">
                    <button
                      type="button"
                      onClick={() => setTheme('dark')}
                      aria-pressed={theme === 'dark'}
                      className={`flex items-center justify-center gap-2 px-4 py-2.5 rounded-inputs border text-xs font-medium transition-colors cursor-pointer ${
                        theme === 'dark'
                          ? 'bg-ui-accent/15 border-ui-accent text-ui-accent'
                          : 'bg-ui-surface border-ui-border text-ui-muted hover:text-ui-text'
                      }`}
                    >
                      <Moon className="w-4 h-4" />
                      <span>Night Mode</span>
                    </button>

                    <button
                      type="button"
                      onClick={() => setTheme('light')}
                      aria-pressed={theme === 'light'}
                      className={`flex items-center justify-center gap-2 px-4 py-2.5 rounded-inputs border text-xs font-medium transition-colors cursor-pointer ${
                        theme === 'light'
                          ? 'bg-ui-accent/15 border-ui-accent text-ui-accent'
                          : 'bg-ui-surface border-ui-border text-ui-muted hover:text-ui-text'
                      }`}
                    >
                      <Sun className="w-4 h-4" />
                      <span>Light Mode</span>
                    </button>
                  </div>
                </div>

                {/* General Interface & Audio Preferences */}
                <div>
                  <h3 className="text-sm font-medium text-ui-text mb-1">
                    General Interface &amp; Audio Preferences
                  </h3>
                  <p className="text-xs text-ui-muted mb-3">
                    Configure clock display format, timeline scrubber density, default volume, and playback queue.
                  </p>

                  <div className="space-y-4 bg-ui-surface border border-ui-border rounded-cards p-4">
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <div>
                        <label htmlFor="ui-time-format" className="block text-xs font-medium text-ui-text mb-1.5">
                          Time Display Format
                        </label>
                        <select
                          id="ui-time-format"
                          value={uiSettings.timeFormat}
                          onChange={(e) => updateUiSettings({ timeFormat: e.target.value as any })}
                          className="w-full bg-ui-bg border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none font-mono"
                        >
                          <option value="24h">24-Hour (15:04:05)</option>
                          <option value="12h">12-Hour (03:04:05 PM)</option>
                        </select>
                      </div>

                      <div>
                        <label htmlFor="ui-timeline-density" className="block text-xs font-medium text-ui-text mb-1.5">
                          Timeline Scrubber Density
                        </label>
                        <select
                          id="ui-timeline-density"
                          value={uiSettings.timelineDensity}
                          onChange={(e) =>
                            updateUiSettings({ timelineDensity: e.target.value as any })
                          }
                          className="w-full bg-ui-bg border border-ui-border focus:border-ui-accent rounded-inputs px-3 py-2 text-xs text-ui-text outline-none font-mono"
                        >
                          <option value="standard">Standard (180px) — Spacious &amp; Detailed</option>
                          <option value="compact">Compact (130px) — Saves Screen Space</option>
                        </select>
                      </div>
                    </div>

                    <div>
                      <div className="flex items-center justify-between mb-1.5">
                        <label htmlFor="ui-default-volume" className="text-xs font-medium text-ui-text">
                          Default Audio Volume
                        </label>
                        <span className="text-xs font-mono text-ui-accent">
                          {Math.round((uiSettings.defaultVolume ?? 0.8) * 100)}%
                        </span>
                      </div>
                      <input
                        id="ui-default-volume"
                        type="range"
                        min="0"
                        max="1"
                        step="0.05"
                        value={uiSettings.defaultVolume}
                        onChange={(e) =>
                          updateUiSettings({ defaultVolume: parseFloat(e.target.value) })
                        }
                        className="w-full accent-ui-accent cursor-pointer"
                      />
                    </div>

                    <div className="space-y-2.5 pt-3 border-t border-ui-border">
                      <label className="flex items-start gap-2.5 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={uiSettings.showSeconds}
                          onChange={(e) => updateUiSettings({ showSeconds: e.target.checked })}
                          className="mt-0.5 accent-ui-accent"
                        />
                        <div>
                          <span className="text-xs text-ui-text font-medium">
                            Show Seconds in Header Clock
                          </span>
                          <p className="text-[11px] text-ui-muted">
                            Display seconds (HH:mm:ss) or compact format without seconds (HH:mm).
                          </p>
                        </div>
                      </label>

                      <label className="flex items-start gap-2.5 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={uiSettings.continuousPlayback}
                          onChange={(e) =>
                            updateUiSettings({ continuousPlayback: e.target.checked })
                          }
                          className="mt-0.5 accent-ui-accent"
                        />
                        <div>
                          <span className="text-xs text-ui-text font-medium">
                            Continuous Call Playback (Auto-play Next)
                          </span>
                          <p className="text-[11px] text-ui-muted">
                            Automatically play subsequent transmissions in chronological call log queue once current playback ends.
                          </p>
                        </div>
                      </label>
                    </div>
                  </div>
                </div>

                <div className="flex justify-between items-center pt-2 border-t border-ui-border">
                  <span className="text-[11px] text-ui-muted">
                    All UI settings are automatically saved in browser (localStorage).
                  </span>
                  <button
                    type="button"
                    onClick={resetUiSettings}
                    className="px-3.5 py-1.5 bg-ui-surface border border-ui-border hover:border-ui-accent text-ui-text rounded-buttons text-xs transition-colors cursor-pointer"
                  >
                    Reset to Defaults
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
