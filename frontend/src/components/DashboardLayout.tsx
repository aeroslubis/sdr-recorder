import React, { useState, useEffect, useRef, useCallback, useMemo } from 'react';
import { useAuth } from '../context/AuthContext';
import { TopBar } from './TopBar';
import { ChannelSidebar } from './ChannelSidebar';
import { WaterfallMonitor } from './WaterfallMonitor';
import { TimelineScrubber, TransmissionInterval } from './TimelineScrubber';
import { PlaybackControls } from './PlaybackControls';
import { CallLogPanel, CallLogItem } from './CallLogPanel';
import { SettingsModal, SettingsTab, StorageSettings } from './SettingsModal';
import { NoDeviceModal } from './NoDeviceModal';
import { formatDate } from './HistoryDatePicker';
import { WebAudioPlayer } from '../audio/WebAudioPlayer';
import { useUiSettings } from '../context/UiSettingsContext';
import { readStoredToken } from '../utils/authStorage';
import { decodeWaterfallFrame, DecodedWaterfallFrame } from '../utils/colormaps';
import type {
  ChannelTelemetry,
  DongleHardwareConfig,
  RadioPreset,
  TelemetryPayload,
  WaterfallBackendSettings,
} from '../types/sdr';

export interface DashboardLayoutProps {
  className?: string;
}

export const DashboardLayout: React.FC<DashboardLayoutProps> = ({ className = '' }) => {
  const { user, token, logout } = useAuth();
  const { settings: uiSettings } = useUiSettings();

  // Archive date & server clock
  const [selectedDate, setSelectedDate] = useState<string>(() => formatDate(new Date()));
  const [activeDates, setActiveDates] = useState<string[]>([]);
  const [serverTimeStr, setServerTimeStr] = useState<string>('');
  const [serverTzStr, setServerTzStr] = useState<string>('');

  // Multi-channel & RTL-SDR hardware state
  const [activeChannelId, setActiveChannelId] = useState<string | number | null>(null);
  const [activeChannelName, setActiveChannelName] = useState<string | null>(null);
  const [tunerCenterHz, setTunerCenterHz] = useState<number>(118200000);
  const [sampleRate, setSampleRate] = useState<number>(2048000);
  const [focusedSlot, setFocusedSlot] = useState<number>(0);
  const focusedSlotRef = useRef<number>(0);
  const [channels, setChannels] = useState<ChannelTelemetry[]>([]);
  const [presets, setPresets] = useState<RadioPreset[]>([]);
  const [channelError, setChannelError] = useState<string | null>(null);

  const [rfGain, setRfGain] = useState<number>(38.6);
  const [ppmOffset, setPpmOffset] = useState<number>(0);
  const [dongleExtraConfig, setDongleExtraConfig] = useState<Partial<DongleHardwareConfig>>({});
  const [hardwareConnected, setHardwareConnected] = useState<boolean>(true);
  const [dismissedNoDeviceModal, setDismissedNoDeviceModal] = useState<boolean>(false);

  useEffect(() => {
    if (hardwareConnected) {
      setDismissedNoDeviceModal(false);
    }
  }, [hardwareConnected]);

  // Live telemetry, waterfall & audio monitor state
  const [isRecording, setIsRecording] = useState<boolean>(false);
  const [liveUnsquelched, setLiveUnsquelched] = useState<boolean>(false);
  const liveUnsquelchedRef = useRef<boolean>(false);
  const [waterfallFrame, setWaterfallFrame] = useState<DecodedWaterfallFrame | null>(null);

  const [volume, setVolume] = useState<number>(() => {
    try {
      const saved = localStorage.getItem('sdr_playback_volume');
      if (saved !== null) {
        const val = parseFloat(saved);
        if (!isNaN(val) && val >= 0 && val <= 1) {
          return val;
        }
      }
    } catch {}
    return uiSettings.defaultVolume ?? 0.8;
  });
  const volumeRef = useRef<number>(volume);

  // Archive, Timeline & Call Log state
  const [timelineTransmissions, setTimelineTransmissions] = useState<TransmissionInterval[]>([]);
  const [calls, setCalls] = useState<CallLogItem[]>([]);
  const [selectedCallId, setSelectedCallId] = useState<number | null>(null);
  const [currentTimeMs, setCurrentTimeMs] = useState<number>(0);
  const [callSearchQuery, setCallSearchQuery] = useState<string>('');
  const [starredOnly, setStarredOnly] = useState<boolean>(false);

  // Playback state
  const [isPlaying, setIsPlaying] = useState<boolean>(false);
  const [playbackRate, setPlaybackRate] = useState<number>(1.0);
  const [dspFilterActive, setDspFilterActive] = useState<boolean>(false);
  const [activeCallTitle, setActiveCallTitle] = useState<string>('');

  // Unified 7-tab Settings Modal & System Telemetry
  const [isSettingsOpen, setIsSettingsOpen] = useState<boolean>(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>('dongle');
  const [storageSettings, setStorageSettings] = useState<StorageSettings>({
    retention_days: 14,
    max_disk_usage_percent: 90,
    audio_format: 'opus',
  });
  const [waterfallBackendSettings, setWaterfallBackendSettings] = useState<
    Partial<WaterfallBackendSettings>
  >({});
  const [cpuPercent, setCpuPercent] = useState<number | undefined>(undefined);
  const [ramPercent, setRamPercent] = useState<number | undefined>(undefined);
  const [diskUsedGB, setDiskUsedGB] = useState<number>(0);
  const [diskTotalGB, setDiskTotalGB] = useState<number>(0);

  // Audio player & WebSocket refs
  const audioPlayerRef = useRef<WebAudioPlayer | null>(null);
  const wsRef = useRef<WebSocket | null>(null);

  const selectedIntervalRef = useRef<TransmissionInterval | null>(null);
  const chronologicalCallsRef = useRef<CallLogItem[]>([]);
  const selectedCallIdRef = useRef<number | null>(null);
  const isContinuousPlayRef = useRef<boolean>(false);
  const continuousSettingRef = useRef<boolean>(uiSettings.continuousPlayback);
  const handlePlayCallRef = useRef<((id: number) => Promise<void>) | null>(null);

  useEffect(() => {
    focusedSlotRef.current = focusedSlot;
  }, [focusedSlot]);

  useEffect(() => {
    liveUnsquelchedRef.current = liveUnsquelched;
  }, [liveUnsquelched]);

  useEffect(() => {
    volumeRef.current = volume;
  }, [volume]);

  useEffect(() => {
    continuousSettingRef.current = uiSettings.continuousPlayback;
    if (uiSettings.continuousPlayback) {
      isContinuousPlayRef.current = true;
    }
  }, [uiSettings.continuousPlayback]);

  // Initialize WebAudioPlayer
  useEffect(() => {
    const player = new WebAudioPlayer();
    audioPlayerRef.current = player;

    player.onStateChange = (playing) => {
      setIsPlaying(playing);
    };

    player.onTimeUpdate = (currentTimeSec) => {
      if (selectedIntervalRef.current) {
        setCurrentTimeMs(selectedIntervalRef.current.start_ms + currentTimeSec * 1000);
      }
    };

    player.onEnded = () => {
      if (isContinuousPlayRef.current || continuousSettingRef.current) {
        const sorted = chronologicalCallsRef.current;
        const currId = selectedCallIdRef.current;
        const currIdx = sorted.findIndex((c) => c.id === currId);
        if (currIdx >= 0 && currIdx < sorted.length - 1) {
          const nextCall = sorted[currIdx + 1];
          handlePlayCallRef.current?.(nextCall.id);
          return;
        }
      }
      isContinuousPlayRef.current = false;
      setIsPlaying(false);
    };

    return () => {
      player.stop();
      audioPlayerRef.current = null;
    };
  }, []);

  useEffect(() => {
    try {
      localStorage.setItem('sdr_playback_volume', volume.toString());
    } catch {}
    if (audioPlayerRef.current) {
      audioPlayerRef.current.setVolume(volume);
    }
  }, [volume]);

  useEffect(() => {
    if (audioPlayerRef.current) {
      audioPlayerRef.current.setPlaybackRate(playbackRate);
    }
  }, [playbackRate]);

  useEffect(() => {
    if (audioPlayerRef.current) {
      audioPlayerRef.current.setDspFilter(dspFilterActive);
    }
  }, [dspFilterActive]);

  // Authenticated fetch helper
  const authFetch = useCallback(
    async (url: string, options: RequestInit = {}) => {
      const headers = new Headers(options.headers || {});
      const activeToken = token || readStoredToken();
      if (activeToken) {
        headers.set('Authorization', `Bearer ${activeToken}`);
      }
      return fetch(url, { ...options, headers });
    },
    [token]
  );

  const parseApiError = async (res: Response, fallback: string): Promise<string> => {
    try {
      const body = await res.json();
      if (typeof body?.detail === 'string' && body.detail.trim()) return body.detail;
      if (typeof body?.message === 'string' && body.message.trim()) return body.message;
      if (typeof body?.error === 'string' && body.error.trim()) return body.error;
    } catch {}
    return `${fallback} (${res.status})`;
  };

  // Fetch CPU, RAM & Storage stats
  const fetchSystemStats = useCallback(() => {
    authFetch('/api/system/stats')
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (!data) return;
        if (typeof data.cpu_percent === 'number') {
          setCpuPercent(data.cpu_percent);
        }
        if (typeof data.memory?.percent === 'number') {
          setRamPercent(data.memory.percent);
        }
        if (data.storage) {
          const used =
            data.storage.used_gb ??
            (data.storage.used_bytes ? data.storage.used_bytes / 1024 ** 3 : 0);
          const total =
            data.storage.total_gb ??
            (data.storage.total_bytes ? data.storage.total_bytes / 1024 ** 3 : 0);
          setDiskUsedGB(Math.round(used * 10) / 10);
          setDiskTotalGB(Math.round(total * 10) / 10);
        }
        if (typeof data.hardware_connected === 'boolean') {
          setHardwareConnected(data.hardware_connected);
        }
        if (typeof data.is_recording === 'boolean') {
          setIsRecording(data.is_recording);
        }
      })
      .catch(() => {});
  }, [authFetch]);

  // Resume Web AudioContext on user gesture
  useEffect(() => {
    const unlockAudio = () => {
      audioPlayerRef.current?.resumeContext().catch(() => {});
    };
    window.addEventListener('click', unlockAudio);
    window.addEventListener('keydown', unlockAudio);
    window.addEventListener('touchstart', unlockAudio);
    return () => {
      window.removeEventListener('click', unlockAudio);
      window.removeEventListener('keydown', unlockAudio);
      window.removeEventListener('touchstart', unlockAudio);
    };
  }, []);

  // Fetch initial radio status, presets, active dates, system settings & clock
  useEffect(() => {
    authFetch('/api/radio/status')
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (!data) return;
        if (data.tuner_center_hz) setTunerCenterHz(data.tuner_center_hz);
        else if (data.frequency_hz) setTunerCenterHz(data.frequency_hz);
        if (data.sample_rate) setSampleRate(data.sample_rate);
        if (data.focused_slot !== undefined) setFocusedSlot(data.focused_slot);
        if (data.active_channel_id !== undefined) setActiveChannelId(data.active_channel_id);
        if (data.active_channel_name !== undefined) setActiveChannelName(data.active_channel_name);
        if (Array.isArray(data.channels)) setChannels(data.channels);
        if (data.rf_gain !== undefined) setRfGain(data.rf_gain);
        if (data.ppm_offset !== undefined) setPpmOffset(data.ppm_offset);
        if (typeof data.is_recording === 'boolean') setIsRecording(data.is_recording);
        setDongleExtraConfig({
          device_index: data.device_index,
          gain_mode: data.gain_mode,
          bias_tee: data.bias_tee,
          direct_sampling: data.direct_sampling,
          pre_roll_ms: data.pre_roll_ms,
          hang_time_ms: data.hang_time_ms,
        });
        if (typeof data.hardware_connected === 'boolean') {
          setHardwareConnected(data.hardware_connected);
        }
      })
      .catch(() => {});

    authFetch('/api/radio/presets')
      .then((res) => (res.ok ? res.json() : []))
      .then((data: RadioPreset[]) => {
        if (Array.isArray(data)) setPresets(data);
      })
      .catch(() => {});

    authFetch('/api/recordings/active-dates')
      .then((res) => (res.ok ? res.json() : []))
      .then((data: string[]) => {
        if (Array.isArray(data)) setActiveDates(data);
      })
      .catch(() => {});

    authFetch('/api/system/settings')
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (!data) return;
        setStorageSettings({
          retention_days: data.retention_days ?? 14,
          max_disk_usage_percent: data.max_disk_usage_percent ?? 90,
          audio_format: data.audio_format ?? 'opus',
        });
        setWaterfallBackendSettings({
          waterfall_fft_size: data.waterfall_fft_size ?? 16384,
          waterfall_size: data.waterfall_size ?? 1024,
          waterfall_compression: data.waterfall_compression === 'none' ? 'none' : 'zstd',
          waterfall_brightness_offset: data.waterfall_brightness_offset ?? 0,
          waterfall_colormap: data.waterfall_colormap ?? 'turbo',
          waterfall_min_db: data.waterfall_min_db ?? -105,
          waterfall_max_db: data.waterfall_max_db ?? -15,
          waterfall_auto_range:
            data.waterfall_auto_range !== undefined ? Boolean(data.waterfall_auto_range) : true,
          waterfall_fps: data.waterfall_fps ?? 20,
        });
      })
      .catch(() => {});

    authFetch('/api/system/time')
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (!data) return;
        if (data.server_time_formatted) {
          setServerTimeStr(data.server_time_formatted.slice(11, 19));
        }
        if (data.tz_abbreviation) {
          setServerTzStr(data.tz_abbreviation);
        }
        if (data.server_time_iso && data.server_time_iso.length >= 10) {
          setSelectedDate(data.server_time_iso.slice(0, 10));
        }
      })
      .catch(() => {});
  }, [authFetch]);

  // Poll system stats every 30s
  useEffect(() => {
    fetchSystemStats();
    const interval = setInterval(fetchSystemStats, 30000);
    return () => clearInterval(interval);
  }, [fetchSystemStats]);

  // Local 1-second server clock ticker
  useEffect(() => {
    const timer = setInterval(() => {
      setServerTimeStr((prev) => {
        if (!prev || prev.length < 8) return prev;
        const [h, m, s] = prev.split(':').map(Number);
        if (isNaN(h) || isNaN(m) || isNaN(s)) return prev;
        const nextSec = s + 1;
        const carryMin = Math.floor(nextSec / 60);
        const newS = nextSec % 60;
        const nextMin = m + carryMin;
        const carryHour = Math.floor(nextMin / 60);
        const newM = nextMin % 60;
        const newH = (h + carryHour) % 24;
        return `${String(newH).padStart(2, '0')}:${String(newM).padStart(2, '0')}:${String(newS).padStart(2, '0')}`;
      });
    }, 1000);
    return () => clearInterval(timer);
  }, []);

  const formattedServerTime = useMemo(() => {
    if (!serverTimeStr || serverTimeStr.length < 5) return serverTimeStr;
    const parts = serverTimeStr.split(':');
    const h = parseInt(parts[0], 10);
    const m = parts[1] || '00';
    const s = parts[2] || '00';
    if (isNaN(h)) return serverTimeStr;

    if (uiSettings.timeFormat === '12h') {
      const ampm = h >= 12 ? 'PM' : 'AM';
      const h12 = h % 12 || 12;
      const hStr = String(h12).padStart(2, '0');
      return uiSettings.showSeconds ? `${hStr}:${m}:${s} ${ampm}` : `${hStr}:${m} ${ampm}`;
    }
    const hStr = String(h).padStart(2, '0');
    return uiSettings.showSeconds ? `${hStr}:${m}:${s}` : `${hStr}:${m}`;
  }, [serverTimeStr, uiSettings.timeFormat, uiSettings.showSeconds]);

  // Fetch timeline intervals and call log when date/filters change
  const fetchRecordingsForDate = useCallback(() => {
    authFetch(`/api/recordings/timeline?date=${selectedDate}`)
      .then((res) => (res.ok ? res.json() : []))
      .then((data: TransmissionInterval[]) => {
        if (Array.isArray(data)) {
          setTimelineTransmissions(data);
        }
      })
      .catch(() => {});

    const params = new URLSearchParams({
      date: selectedDate,
      limit: '200',
    });
    if (callSearchQuery.trim()) {
      params.set('q', callSearchQuery.trim());
    }
    if (starredOnly) {
      params.set('starred', 'true');
    }

    authFetch(`/api/recordings?${params.toString()}`)
      .then((res) => (res.ok ? res.json() : []))
      .then((data: CallLogItem[]) => {
        if (Array.isArray(data)) {
          setCalls(data);
        }
      })
      .catch(() => {});
  }, [authFetch, selectedDate, callSearchQuery, starredOnly]);

  useEffect(() => {
    fetchRecordingsForDate();
  }, [fetchRecordingsForDate]);

  // WebSocket /ws/live connection (JSON telemetry + 0x01 slot PCM + 0x02 waterfall PSD)
  useEffect(() => {
    const activeToken = token || readStoredToken() || '';
    const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    const wsUrl = `${protocol}//${window.location.host}/ws/live${activeToken ? `?token=${encodeURIComponent(activeToken)}` : ''}`;

    let socket: WebSocket;
    let isCancelled = false;

    try {
      socket = new WebSocket(wsUrl);
      socket.binaryType = 'arraybuffer';
      wsRef.current = socket;

      socket.onopen = () => {
        if (isCancelled) return;
        if (activeToken) {
          socket.send(JSON.stringify({ type: 'auth', token: activeToken }));
        }
        socket.send(JSON.stringify({ type: 'set_waterfall', enabled: true }));
        if (liveUnsquelchedRef.current) {
          socket.send(JSON.stringify({ type: 'set_unsquelched', unsquelched: true }));
        }
      };

      socket.onmessage = (event) => {
        if (typeof event.data === 'string') {
          try {
            const msg = JSON.parse(event.data) as TelemetryPayload;
            if (msg.type === 'telemetry') {
              if (msg.active_channel_id !== undefined) setActiveChannelId(msg.active_channel_id);
              if (msg.active_channel_name !== undefined) {
                setActiveChannelName(msg.active_channel_name);
              }
              if (msg.tuner_center_hz !== null && msg.tuner_center_hz !== undefined) {
                setTunerCenterHz(msg.tuner_center_hz);
              } else if (msg.frequency_hz) {
                setTunerCenterHz(msg.frequency_hz);
              }
              if (msg.sample_rate) setSampleRate(msg.sample_rate);
              if (typeof msg.hardware_connected === 'boolean') {
                setHardwareConnected(msg.hardware_connected);
              }
              if (typeof msg.focused_slot === 'number') {
                setFocusedSlot(msg.focused_slot);
                focusedSlotRef.current = msg.focused_slot;
              }
              if (typeof msg.recording === 'boolean') {
                setIsRecording(msg.recording);
              }
              if (Array.isArray(msg.channels)) {
                setChannels(msg.channels);
                if (msg.channels.some((c) => c.recording)) {
                  setIsRecording(true);
                }
              }
            }
          } catch {}
          return;
        }

        let bytes: Uint8Array | null = null;
        if (event.data instanceof ArrayBuffer) {
          bytes = new Uint8Array(event.data);
        } else if (event.data instanceof Uint8Array) {
          bytes = event.data;
        } else if (ArrayBuffer.isView(event.data)) {
          bytes = new Uint8Array(
            event.data.buffer,
            event.data.byteOffset,
            event.data.byteLength
          );
        }

        if (!bytes || bytes.byteLength === 0) return;

        if (bytes[0] === 0x01) {
          if (volumeRef.current > 0 && audioPlayerRef.current) {
            audioPlayerRef.current.playTaggedPcmFrame(bytes, focusedSlotRef.current, 24000);
          }
        } else if (bytes[0] === 0x02) {
          try {
            const decoded = decodeWaterfallFrame(bytes);
            setWaterfallFrame(decoded);
          } catch {}
        }
      };

      socket.onerror = () => {};
    } catch {}

    return () => {
      isCancelled = true;
      if (wsRef.current) {
        wsRef.current.close();
        wsRef.current = null;
      }
    };
  }, [token]);

  // ChannelSidebar Handlers
  const handleActivateChannel = async (presetId: string | number) => {
    setChannelError(null);
    try {
      const res = await authFetch(`/api/radio/activate-channel/${presetId}`, {
        method: 'POST',
      });
      if (!res.ok) {
        setChannelError(await parseApiError(res, 'Failed to activate channel'));
        return;
      }
      const data = await res.json();
      setActiveChannelId(data.active_channel_id !== undefined ? data.active_channel_id : presetId);
      if (data.active_channel_name !== undefined) setActiveChannelName(data.active_channel_name);
      if (data.tuner_center_hz) setTunerCenterHz(data.tuner_center_hz);
      if (typeof data.focused_slot === 'number') {
        setFocusedSlot(data.focused_slot);
        focusedSlotRef.current = data.focused_slot;
      }
      if (Array.isArray(data.channels)) {
        setChannels(data.channels);
      }
    } catch (err: unknown) {
      setChannelError(
        err instanceof Error && err.message ? err.message : 'Failed to activate channel'
      );
    }
  };

  const handleFocusSlot = async (slot: number) => {
    const prevSlot = focusedSlotRef.current;
    setChannelError(null);
    setFocusedSlot(slot);
    focusedSlotRef.current = slot;
    try {
      const res = await authFetch('/api/radio/focus', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ slot }),
      });
      if (res.ok) {
        const data = await res.json();
        if (typeof data.focused_slot === 'number') {
          setFocusedSlot(data.focused_slot);
          focusedSlotRef.current = data.focused_slot;
        }
      } else {
        setFocusedSlot(prevSlot);
        focusedSlotRef.current = prevSlot;
        setChannelError(await parseApiError(res, 'Failed to focus sub-channel'));
      }
    } catch (err: unknown) {
      setFocusedSlot(prevSlot);
      focusedSlotRef.current = prevSlot;
      setChannelError(
        err instanceof Error && err.message ? err.message : 'Failed to focus sub-channel'
      );
    }
  };

  const handleSquelchChange = async (slot: number, thresholdDbfs: number) => {
    setChannels((prev) =>
      prev.map((ch) => (ch.slot === slot ? { ...ch, squelch_threshold: thresholdDbfs } : ch))
    );
    try {
      await authFetch('/api/radio/tune', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ slot, squelch_threshold: thresholdDbfs }),
      });
    } catch {}
  };

  const handleAutoSquelch = async (slot: number) => {
    try {
      const res = await authFetch('/api/radio/auto-squelch', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ slot }),
      });
      if (res.ok) {
        const data = await res.json();
        if (typeof data.squelch_threshold === 'number') {
          setChannels((prev) =>
            prev.map((ch) =>
              ch.slot === slot ? { ...ch, squelch_threshold: data.squelch_threshold } : ch
            )
          );
        }
      }
    } catch {}
  };

  const handleToggleUnsquelched = () => {
    const nextState = !liveUnsquelched;
    setLiveUnsquelched(nextState);
    liveUnsquelchedRef.current = nextState;
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(JSON.stringify({ type: 'set_unsquelched', unsquelched: nextState }));
    }
    if (nextState && audioPlayerRef.current) {
      audioPlayerRef.current.resumeContext().catch(() => {});
    }
  };

  // Presets CRUD Handlers
  const handleSavePreset = async (preset: Omit<RadioPreset, 'id'> | RadioPreset) => {
    const isUpdate = 'id' in preset && preset.id !== undefined && preset.id !== null;
    const url = isUpdate ? `/api/radio/presets/${preset.id}` : '/api/radio/presets';
    const method = isUpdate ? 'PUT' : 'POST';

    const res = await authFetch(url, {
      method,
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(preset),
    });
    if (!res.ok) {
      throw new Error(await parseApiError(res, 'Failed to save channel preset'));
    }
    const saved = await res.json();
    setPresets((prev) => [...prev.filter((p) => p.id !== saved.id), saved]);
  };

  const handleDeletePreset = async (presetId: string | number) => {
    try {
      const res = await authFetch(`/api/radio/presets/${presetId}`, {
        method: 'DELETE',
      });
      if (res.ok) {
        setPresets((prev) => prev.filter((p) => p.id !== presetId));
      }
    } catch {}
  };

  // Timeline & Call Log Playback Handlers
  const handleSelectTransmission = (id: number) => {
    setSelectedCallId(id);
    const call = calls.find((c) => c.id === id);
    if (call) {
      const freq = ((call.frequency_hz || call.frequencyHz || 0) / 1e6).toFixed(3);
      const time = (call.start_time || call.startTime || '').slice(11, 19);
      setActiveCallTitle(`${freq} MHz · ${time}`);
    }
    const matchedInterval = timelineTransmissions.find((t) => t.id === id);
    selectedIntervalRef.current = matchedInterval || null;
    if (matchedInterval) {
      setCurrentTimeMs(matchedInterval.start_ms);
    }
  };

  const handleTimelineSeek = (timeMs: number) => {
    setCurrentTimeMs(timeMs);
    const matched = timelineTransmissions.find(
      (t) => timeMs >= t.start_ms && timeMs <= t.end_ms
    );
    if (matched) {
      handleSelectTransmission(matched.id);
    }
  };

  const chronologicalCalls = useMemo(() => {
    return [...calls].sort((a, b) => {
      const timeA = a.startTime || a.start_time || '';
      const timeB = b.startTime || b.start_time || '';
      return timeA.localeCompare(timeB);
    });
  }, [calls]);

  useEffect(() => {
    chronologicalCallsRef.current = chronologicalCalls;
  }, [chronologicalCalls]);

  useEffect(() => {
    selectedCallIdRef.current = selectedCallId;
  }, [selectedCallId]);

  const handlePlayCall = async (id: number) => {
    handleSelectTransmission(id);
    if (uiSettings.continuousPlayback) {
      isContinuousPlayRef.current = true;
    }
    const authToken = token || readStoredToken() || '';
    const audioUrl = `/api/recordings/${id}/audio${authToken ? `?token=${encodeURIComponent(authToken)}` : ''}`;
    if (audioPlayerRef.current) {
      try {
        await audioPlayerRef.current.playUrl(audioUrl);
      } catch {}
    }
  };

  useEffect(() => {
    handlePlayCallRef.current = handlePlayCall;
  });

  const handleStopPlayback = () => {
    isContinuousPlayRef.current = false;
    audioPlayerRef.current?.stop();
    setIsPlaying(false);
  };

  const handlePlayPause = async () => {
    if (!audioPlayerRef.current) return;
    if (isPlaying) {
      isContinuousPlayRef.current = false;
      audioPlayerRef.current.pause();
    } else {
      isContinuousPlayRef.current = true;
      if (selectedCallId) {
        const authToken = token || readStoredToken() || '';
        const audioUrl = `/api/recordings/${selectedCallId}/audio${authToken ? `?token=${encodeURIComponent(authToken)}` : ''}`;
        try {
          await audioPlayerRef.current.playUrl(audioUrl);
        } catch {}
      } else if (chronologicalCalls.length > 0) {
        handlePlayCall(chronologicalCalls[0].id);
      }
    }
  };

  const handlePrevCall = () => {
    if (!chronologicalCalls.length) return;
    const currentIndex = chronologicalCalls.findIndex((c) => c.id === selectedCallId);
    if (currentIndex > 0) {
      handlePlayCall(chronologicalCalls[currentIndex - 1].id);
    } else {
      handlePlayCall(chronologicalCalls[0].id);
    }
  };

  const handleNextCall = () => {
    if (!chronologicalCalls.length) return;
    const currentIndex = chronologicalCalls.findIndex((c) => c.id === selectedCallId);
    if (currentIndex >= 0 && currentIndex < chronologicalCalls.length - 1) {
      handlePlayCall(chronologicalCalls[currentIndex + 1].id);
    } else if (currentIndex < 0) {
      handlePlayCall(chronologicalCalls[0].id);
    } else {
      handlePlayCall(chronologicalCalls[chronologicalCalls.length - 1].id);
    }
  };

  const handleToggleStar = async (callId: number, nextStarred: boolean) => {
    setCalls((prev) =>
      prev.map((c) =>
        c.id === callId ? { ...c, isStarred: nextStarred, is_starred: nextStarred ? 1 : 0 } : c
      )
    );
    try {
      await authFetch(`/api/recordings/${callId}/star`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ is_starred: nextStarred }),
      });
    } catch {}
  };

  const handleDeleteCall = async (callId: number) => {
    try {
      const res = await authFetch(`/api/recordings/${callId}`, { method: 'DELETE' });
      if (res.ok) {
        setCalls((prev) => prev.filter((c) => c.id !== callId));
        setTimelineTransmissions((prev) => prev.filter((t) => t.id !== callId));
        if (selectedCallId === callId) {
          handleStopPlayback();
          setSelectedCallId(null);
        }
      }
    } catch {}
  };

  const handleExportClip = async (id?: number) => {
    const targetId = id || selectedCallId;
    if (!targetId) return;
    const authToken = token || readStoredToken() || '';

    const call = calls.find((c) => c.id === targetId);
    let filename = `transmission_${targetId}.opus`;
    if (call) {
      const freq = ((call.frequency_hz || call.frequencyHz || 0) / 1e6).toFixed(3);
      const rawTime = (call.start_time || call.startTime || '')
        .replace(/[-:]/g, '')
        .replace('T', '_');
      const timeClean = rawTime.split('.')[0] || `${targetId}`;
      const ext = call.file_path?.split('.').pop() || 'opus';
      filename = `ch_${freq}MHz_${timeClean}.${ext}`;
    }

    try {
      const res = await fetch(`/api/recordings/${targetId}/audio?download=true`, {
        headers: authToken ? { Authorization: `Bearer ${authToken}` } : {},
      });
      if (!res.ok) throw new Error('Download request failed');
      const blob = await res.blob();
      const blobUrl = window.URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = blobUrl;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      setTimeout(() => window.URL.revokeObjectURL(blobUrl), 2000);
    } catch {
      const a = document.createElement('a');
      a.href = `/api/recordings/${targetId}/audio?download=true${authToken ? `&token=${encodeURIComponent(authToken)}` : ''}`;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
    }
  };

  const handleVolumeChange = async (newVol: number) => {
    setVolume(newVol);
    volumeRef.current = newVol;
    try {
      localStorage.setItem('sdr_playback_volume', newVol.toString());
    } catch {}
    if (audioPlayerRef.current) {
      audioPlayerRef.current.setVolume(newVol);
      if (newVol > 0) {
        await audioPlayerRef.current.resumeContext();
      }
    }
  };

  // Settings Handlers
  const handleSaveDongleConfig = async (newConfig: DongleHardwareConfig) => {
    const res = await authFetch('/api/radio/dongle-config', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(newConfig),
    });
    if (!res.ok) {
      throw new Error(await parseApiError(res, 'Failed to save dongle configuration'));
    }
    if (newConfig.rf_gain !== undefined) setRfGain(newConfig.rf_gain);
    if (newConfig.ppm_offset !== undefined) setPpmOffset(newConfig.ppm_offset);
    if (newConfig.sample_rate !== undefined) setSampleRate(newConfig.sample_rate);
    setDongleExtraConfig((prev) => ({ ...prev, ...newConfig }));
  };

  const handleRestartDongle = async () => {
    try {
      const res = await authFetch('/api/radio/restart', { method: 'POST' });
      if (res.ok) {
        const data = await res.json();
        if (typeof data?.hardware_connected === 'boolean') {
          setHardwareConnected(data.hardware_connected);
        }
        return { success: Boolean(data?.success) };
      }
      return { success: false, error: 'Failed to restart device' };
    } catch (err: any) {
      return { success: false, error: err?.message || 'Error restarting device' };
    }
  };

  const handleSaveStorageConfig = async (newSettings: StorageSettings) => {
    const res = await authFetch('/api/system/settings', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(newSettings),
    });
    if (!res.ok) {
      throw new Error(await parseApiError(res, 'Failed to save storage settings'));
    }
    const data = await res.json();
    setStorageSettings({
      retention_days: data.retention_days ?? newSettings.retention_days,
      max_disk_usage_percent: data.max_disk_usage_percent ?? newSettings.max_disk_usage_percent,
      audio_format: data.audio_format ?? newSettings.audio_format,
    });
    fetchSystemStats();
  };

  const handleSaveWaterfallConfig = async (newWf: WaterfallBackendSettings) => {
    const res = await authFetch('/api/system/settings', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        ...newWf,
        waterfall_auto_range: newWf.waterfall_auto_range ? 1 : 0,
      }),
    });
    if (!res.ok) {
      throw new Error(`Failed to save waterfall settings (${res.status})`);
    }
    setWaterfallBackendSettings(newWf);
  };

  const handleChangePassword = async (passwords: {
    old_password: string;
    new_password: string;
  }) => {
    const res = await authFetch('/api/auth/change-password', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(passwords),
    });
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      return { success: false, error: data.detail || 'Failed to change password' };
    }
    return { success: true };
  };

  const handleRetryCheckDevice = async () => {
    try {
      const res = await authFetch('/api/radio/status');
      if (res.ok) {
        const data = await res.json();
        if (typeof data.hardware_connected === 'boolean') {
          setHardwareConnected(data.hardware_connected);
          if (data.hardware_connected) {
            setDismissedNoDeviceModal(false);
          }
        }
      }
    } catch {}
  };

  return (
    <div
      className={`h-screen max-h-screen overflow-hidden bg-nvr-bg text-nvr-text flex flex-col font-circular ${className}`}
    >
      {/* 1. NVR Status TopBar */}
      <TopBar
        frequencyHz={tunerCenterHz}
        activeChannelName={activeChannelName}
        recording={isRecording}
        hardwareConnected={hardwareConnected}
        cpuPercent={cpuPercent}
        ramPercent={ramPercent}
        diskUsedGB={diskUsedGB}
        diskTotalGB={diskTotalGB}
        username={user?.username || 'admin'}
        serverTime={formattedServerTime}
        serverTimezone={serverTzStr}
        onOpenSettings={(tab) => {
          setSettingsTab(tab);
          setIsSettingsOpen(true);
        }}
        onLogout={logout}
      />

      {/* 2. Single-Screen 3-Column Control Room (All columns simultaneously visible) */}
      <div className="flex-1 min-h-0 flex overflow-hidden">
        {/* Left Column: NVR Channel Directory + CH1..CH3 Focus Strip + Squelch Controls */}
        <div className="w-72 xl:w-80 shrink-0 border-r border-nvr-border bg-nvr-surface h-full min-h-0 flex flex-col overflow-hidden">
          <ChannelSidebar
            presets={presets}
            activeChannelId={activeChannelId}
            channels={channels}
            focusedSlot={focusedSlot}
            liveUnsquelched={liveUnsquelched}
            channelError={channelError}
            onDismissChannelError={() => setChannelError(null)}
            onActivateChannel={handleActivateChannel}
            onFocusSlot={handleFocusSlot}
            onSquelchChange={handleSquelchChange}
            onAutoSquelch={handleAutoSquelch}
            onToggleUnsquelched={handleToggleUnsquelched}
          />
        </div>

        {/* Center Column: RF Waterfall Monitor + 24h Timeline Scrubber + Playback Deck */}
        <main className="flex-1 min-w-0 min-h-0 flex flex-col overflow-hidden p-2.5 md:p-3 gap-2.5 bg-nvr-bg h-full">
          {/* Display-Only NovaSDR RF Waterfall Monitor */}
          <div className="flex-1 min-h-[210px] flex flex-col overflow-hidden">
            <WaterfallMonitor
              frame={waterfallFrame}
              tunerCenterHz={tunerCenterHz}
              sampleRate={sampleRate}
              channels={channels}
              focusedSlot={focusedSlot}
              hardwareConnected={hardwareConnected}
            />
          </div>

          {/* 24-Hour Canvas Timeline Scrubber */}
          <div
            data-testid="timeline-scrubber-container"
            className={`shrink-0 ${
              uiSettings.timelineDensity === 'compact'
                ? 'min-h-[120px] max-h-[130px] overflow-hidden'
                : 'min-h-[160px]'
            } flex flex-col`}
          >
            <TimelineScrubber
              date={selectedDate}
              transmissions={timelineTransmissions}
              currentTimeMs={currentTimeMs}
              onSeek={handleTimelineSeek}
              onSelectTransmission={handleSelectTransmission}
              selectedTransmissionId={selectedCallId}
            />
          </div>

          {/* Playback Controls Transport Bar */}
          <div className="shrink-0">
            <PlaybackControls
              isPlaying={isPlaying}
              onPlayPause={handlePlayPause}
              onPrevCall={handlePrevCall}
              onNextCall={handleNextCall}
              playbackRate={playbackRate}
              onPlaybackRateChange={setPlaybackRate}
              dspFilterActive={dspFilterActive}
              onToggleDspFilter={() => setDspFilterActive(!dspFilterActive)}
              volume={volume}
              onVolumeChange={handleVolumeChange}
              onExportClip={handleExportClip}
              hasActiveCall={Boolean(selectedCallId)}
              activeCallTitle={activeCallTitle}
            />
          </div>
        </main>

        {/* Right Column: HistoryDatePicker & Archive Call Log */}
        <div className="w-80 xl:w-[340px] h-full max-h-full min-h-0 shrink-0 border-l border-nvr-border bg-nvr-surface flex flex-col overflow-hidden">
          <CallLogPanel
            calls={calls}
            selectedCallId={selectedCallId}
            playingCallId={isPlaying ? selectedCallId : null}
            currentDate={selectedDate}
            onDateChange={setSelectedDate}
            activeDates={activeDates}
            searchQuery={callSearchQuery}
            onSearchChange={setCallSearchQuery}
            starredOnly={starredOnly}
            onToggleStarredOnly={() => setStarredOnly(!starredOnly)}
            onPlay={(call) => handlePlayCall(call.id)}
            onStop={handleStopPlayback}
            onToggleStar={handleToggleStar}
            onDeleteCall={handleDeleteCall}
            onSelectCall={handleSelectTransmission}
            onDownload={handleExportClip}
          />
        </div>
      </div>

      {/* Unified 7-Tab Settings Modal */}
      <SettingsModal
        isOpen={isSettingsOpen}
        initialTab={settingsTab}
        onClose={() => setIsSettingsOpen(false)}
        onSaveDongle={handleSaveDongleConfig}
        onRestartDongle={handleRestartDongle}
        onSaveStorage={handleSaveStorageConfig}
        onSaveWaterfall={handleSaveWaterfallConfig}
        onChangePassword={handleChangePassword}
        presets={presets}
        onSavePreset={handleSavePreset}
        onDeletePreset={handleDeletePreset}
        initialDongleConfig={{
          ...dongleExtraConfig,
          rf_gain: rfGain,
          ppm_offset: ppmOffset,
          sample_rate: sampleRate,
        }}
        initialStorageSettings={storageSettings}
        initialWaterfallSettings={waterfallBackendSettings}
        diskUsedGB={diskUsedGB}
        diskTotalGB={diskTotalGB}
      />

      {/* Warning Popup when No SDR Dongle is Connected */}
      <NoDeviceModal
        isOpen={!hardwareConnected && !dismissedNoDeviceModal}
        onClose={() => setDismissedNoDeviceModal(true)}
        onRetry={handleRetryCheckDevice}
        onOpenSettings={() => {
          setSettingsTab('dongle');
          setIsSettingsOpen(true);
        }}
      />
    </div>
  );
};
