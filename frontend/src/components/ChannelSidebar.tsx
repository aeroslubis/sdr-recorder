import React, { useMemo, useState } from 'react';
import {
  AlertCircle,
  Radio,
  Search,
  Sparkles,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react';
import { SMeterBar } from './SMeterBar';
import type { ChannelTelemetry, PresetChannel, RadioPreset } from '../types/sdr';
import { formatFreqMHz } from '../utils/frequency';

export interface ChannelSidebarProps {
  presets: RadioPreset[];
  activeChannelId?: string | number | null;
  channels?: ChannelTelemetry[];
  focusedSlot?: number;
  liveUnsquelched?: boolean;
  channelError?: string | null;
  onDismissChannelError?: () => void;
  onActivateChannel?: (presetId: string | number) => void | Promise<void>;
  onFocusSlot: (slot: number) => void | Promise<void>;
  onSquelchChange?: (slot: number, thresholdDbfs: number) => void | Promise<void>;
  onAutoSquelch?: (slot: number) => void | Promise<void>;
  onToggleUnsquelched?: () => void;
  className?: string;
}

function getPresetSubChannels(preset: RadioPreset): PresetChannel[] {
  const list =
    preset.channels && preset.channels.length > 0
      ? preset.channels
      : preset.frequencies && preset.frequencies.length > 0
      ? preset.frequencies
      : null;
  if (list) {
    return list.slice(0, 3);
  }
  return [
    {
      slot: 0,
      frequency_hz: preset.frequency_hz,
      modulation: preset.modulation,
      squelch_threshold: preset.squelch_threshold,
    },
  ];
}

function getPresetGroupLabel(preset: RadioPreset): string {
  const raw =
    preset.category?.trim() ||
    preset.group_name?.trim() ||
    preset.group?.trim() ||
    'CUSTOM';
  return raw.toUpperCase();
}

/**
 * Left NVR Channel Directory, Active Sub-Channels CH1..CH3 Focus Strip,
 * and Focused Sub-Channel RF/Squelch control panel.
 */
export const ChannelSidebar: React.FC<ChannelSidebarProps> = ({
  presets,
  activeChannelId = null,
  channels = [],
  focusedSlot = 0,
  liveUnsquelched = false,
  channelError = null,
  onDismissChannelError,
  onActivateChannel,
  onFocusSlot,
  onSquelchChange,
  onAutoSquelch,
  onToggleUnsquelched,
  className = '',
}) => {
  const [searchQuery, setSearchQuery] = useState('');
  const [localError, setLocalError] = useState<string | null>(null);
  const visibleError = channelError || localError;

  const dismissError = () => {
    setLocalError(null);
    onDismissChannelError?.();
  };

  const handleActivatePreset = async (presetId: string | number) => {
    if (!onActivateChannel) return;
    setLocalError(null);
    onDismissChannelError?.();
    try {
      await Promise.resolve(onActivateChannel(presetId));
    } catch (err: unknown) {
      setLocalError(
        err instanceof Error && err.message ? err.message : 'Failed to activate channel'
      );
    }
  };

  const handleSlotFocus = async (slot: number) => {
    setLocalError(null);
    onDismissChannelError?.();
    try {
      await Promise.resolve(onFocusSlot(slot));
    } catch (err: unknown) {
      setLocalError(
        err instanceof Error && err.message ? err.message : 'Failed to focus sub-channel'
      );
    }
  };

  const filteredGroups = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const groups = new Map<string, RadioPreset[]>();

    for (const preset of presets) {
      const groupName = getPresetGroupLabel(preset);
      const subChannels = getPresetSubChannels(preset);

      if (q) {
        const matchesName = preset.name.toLowerCase().includes(q);
        const matchesGroup = groupName.toLowerCase().includes(q);
        const matchesDesc = (preset.description || '').toLowerCase().includes(q);
        const matchesFreq = subChannels.some(
          (ch) =>
            formatFreqMHz(ch.frequency_hz).includes(q) ||
            (ch.name || '').toLowerCase().includes(q)
        );
        if (!matchesName && !matchesGroup && !matchesDesc && !matchesFreq) {
          continue;
        }
      }

      const existing = groups.get(groupName);
      if (existing) {
        existing.push(preset);
      } else {
        groups.set(groupName, [preset]);
      }
    }

    return Array.from(groups.entries());
  }, [presets, searchQuery]);

  const focusedChannel = useMemo(() => {
    if (channels.length === 0) return null;
    return channels.find((ch) => ch.slot === focusedSlot) ?? channels[0];
  }, [channels, focusedSlot]);

  return (
    <aside
      className={`w-full h-full min-h-0 flex flex-col bg-nvr-bg text-nvr-text select-none overflow-hidden ${className}`}
      aria-label="Channel Sidebar"
    >
      {/* 1. Active Sub-Channels CH1..CH3 Focus Strip */}
      <div className="p-3 border-b border-nvr-border bg-nvr-surface space-y-2">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-nvr-muted">
            <Radio className="w-3.5 h-3.5 text-nvr-accent" />
            <span>Active Sub-Channels</span>
          </div>
          <span className="text-[10px] font-mono text-nvr-muted">
            {channels.length}/3 SLOTS
          </span>
        </div>

        {channels.length === 0 ? (
          <div className="text-[11px] font-mono text-nvr-muted bg-nvr-bg border border-nvr-border rounded-inputs px-2.5 py-2 text-center">
            No active channel loaded
          </div>
        ) : (
          <div className="space-y-1.5">
            {channels.map((ch) => {
              const isFocused = ch.slot === (focusedChannel?.slot ?? focusedSlot);
              const stateBadge = ch.recording
                ? 'REC'
                : ch.squelch_open
                ? 'OPEN'
                : 'IDLE';
              const badgeClasses = ch.recording
                ? 'bg-nvr-rec/20 text-nvr-rec border-nvr-rec/40'
                : ch.squelch_open
                ? 'bg-nvr-ok/20 text-nvr-ok border-nvr-ok/40'
                : 'bg-nvr-elevated text-nvr-muted border-nvr-border';

              return (
                <button
                  key={ch.slot}
                  type="button"
                  onClick={() => void handleSlotFocus(ch.slot)}
                  aria-pressed={isFocused}
                  className={`w-full flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-inputs border text-left transition-colors cursor-pointer ${
                    isFocused
                      ? 'bg-nvr-accent/15 border-nvr-accent text-nvr-text'
                      : 'bg-nvr-bg border-nvr-border hover:border-nvr-accent/50 text-nvr-muted hover:text-nvr-text'
                  }`}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span className="font-mono text-[11px] font-bold text-nvr-accent">
                        CH{ch.slot + 1}
                      </span>
                      <span className="text-xs font-medium truncate text-nvr-text">
                        {ch.name}
                      </span>
                    </div>
                    <div className="font-mono text-[10px] text-nvr-muted">
                      {formatFreqMHz(ch.frequency_hz)} MHz · {ch.modulation} ·{' '}
                      {ch.squelch_metric_dbfs.toFixed(1)} dBFS
                    </div>
                  </div>

                  <span
                    className={`shrink-0 px-1.5 py-0.5 rounded-pill border text-[10px] font-mono font-semibold ${badgeClasses}`}
                  >
                    {stateBadge}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </div>

      {/* 2. Focused Sub-Channel RF / Squelch Details */}
      {focusedChannel && (
        <div className="p-3 border-b border-nvr-border bg-nvr-surface/80 space-y-2.5">
          <div className="flex items-center justify-between text-[11px]">
            <span className="font-semibold uppercase tracking-wider text-nvr-muted">
              Focused: CH{focusedChannel.slot + 1}
            </span>
            <span className="font-mono text-nvr-text">
              {formatFreqMHz(focusedChannel.frequency_hz)} MHz · {focusedChannel.modulation}
            </span>
          </div>

          <SMeterBar
            rssi={focusedChannel.squelch_metric_dbfs}
            squelchMetricDbfs={focusedChannel.squelch_metric_dbfs}
            rfRssiDbfs={focusedChannel.rf_rssi_dbfs}
            squelchThreshold={focusedChannel.squelch_threshold}
            squelchOpen={focusedChannel.squelch_open}
            onSquelchChange={(val) => {
              void Promise.resolve(onSquelchChange?.(focusedChannel.slot, val)).catch(() => {});
            }}
          />

          <div className="grid grid-cols-2 gap-2">
            <button
              type="button"
              onClick={() => {
                void Promise.resolve(onAutoSquelch?.(focusedChannel.slot)).catch(() => {});
              }}
              aria-label="Auto-Squelch"
              className="flex items-center justify-center gap-1.5 px-2 py-1.5 rounded-buttons bg-nvr-elevated border border-nvr-border hover:border-nvr-accent text-[11px] font-mono text-nvr-text transition-colors cursor-pointer"
            >
              <Sparkles className="w-3.5 h-3.5 text-nvr-accent" />
              <span>Auto-Squelch</span>
            </button>

            <button
              type="button"
              onClick={() => onToggleUnsquelched?.()}
              aria-label="Live Audio Unsquelch"
              aria-pressed={liveUnsquelched}
              className={`flex items-center justify-center gap-1.5 px-2 py-1.5 rounded-buttons border text-[11px] font-mono transition-colors cursor-pointer ${
                liveUnsquelched
                  ? 'bg-nvr-ok/20 border-nvr-ok text-nvr-ok font-semibold'
                  : 'bg-nvr-elevated border-nvr-border hover:border-nvr-accent text-nvr-muted hover:text-nvr-text'
              }`}
            >
              {liveUnsquelched ? (
                <Volume2 className="w-3.5 h-3.5" />
              ) : (
                <VolumeX className="w-3.5 h-3.5" />
              )}
              <span>{liveUnsquelched ? 'Unsquelched' : 'Muted'}</span>
            </button>
          </div>
        </div>
      )}

      {/* 3. Channel Directory Search & Grouped Presets */}
      <div className="flex-1 min-h-0 flex flex-col overflow-hidden">
        {visibleError && (
          <div
            role="alert"
            className="mx-3 mt-2.5 flex items-start justify-between gap-2 px-2.5 py-2 rounded-inputs border border-nvr-rec/50 bg-nvr-rec/10 text-nvr-rec text-[11px]"
          >
            <div className="flex items-start gap-1.5 min-w-0">
              <AlertCircle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
              <span className="break-words">{visibleError}</span>
            </div>
            <button
              type="button"
              onClick={dismissError}
              aria-label="Dismiss channel error"
              className="shrink-0 p-0.5 rounded hover:bg-nvr-rec/20 text-nvr-rec cursor-pointer"
            >
              <X className="w-3 h-3" />
            </button>
          </div>
        )}
        <div className="p-3 pb-2 space-y-2">
          <div className="text-[11px] font-semibold uppercase tracking-wider text-nvr-muted">
            Channel Directory
          </div>
          <div className="relative">
            <Search className="w-3.5 h-3.5 text-nvr-muted absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Search channels or MHz..."
              aria-label="Search channels"
              className="w-full bg-nvr-surface border border-nvr-border focus:border-nvr-accent rounded-inputs pl-8 pr-2.5 py-1.5 text-xs text-nvr-text placeholder:text-nvr-muted outline-none"
            />
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-3 pb-3 space-y-3">
          {filteredGroups.length === 0 ? (
            <div className="text-xs text-nvr-muted text-center py-6">
              No matching channels
            </div>
          ) : (
            filteredGroups.map(([groupName, groupPresets]) => (
              <div key={groupName} className="space-y-1.5">
                <div className="text-[10px] font-mono font-semibold uppercase tracking-wider text-nvr-muted px-1">
                  {groupName}
                </div>
                <div className="space-y-1.5">
                  {groupPresets.map((preset) => {
                    const isActive =
                      activeChannelId !== null &&
                      activeChannelId !== undefined &&
                      String(preset.id) === String(activeChannelId);
                    const subChannels = getPresetSubChannels(preset);

                    return (
                      <button
                        key={String(preset.id)}
                        type="button"
                        onClick={() => void handleActivatePreset(preset.id)}
                        className={`w-full text-left p-2.5 rounded-inputs border transition-colors cursor-pointer ${
                          isActive
                            ? 'bg-nvr-surface border-nvr-accent text-nvr-text'
                            : 'bg-nvr-surface/70 border-nvr-border hover:border-nvr-accent/60 text-nvr-text'
                        }`}
                      >
                        <div className="flex items-center justify-between gap-2 mb-1.5">
                          <span className="text-xs font-medium truncate">
                            {preset.name}
                          </span>
                          {isActive && (
                            <span className="shrink-0 px-1.5 py-0.5 rounded-pill bg-nvr-accent/20 border border-nvr-accent/40 text-nvr-accent font-mono text-[9px] font-semibold">
                              ACTIVE
                            </span>
                          )}
                        </div>

                        <div className="flex flex-wrap gap-1">
                          {subChannels.map((sub, idx) => (
                            <span
                              key={`${String(preset.id)}-sub-${sub.slot ?? idx}`}
                              className="px-1.5 py-0.5 rounded bg-nvr-elevated border border-nvr-border font-mono text-[10px] text-nvr-muted"
                            >
                              {formatFreqMHz(sub.frequency_hz)} {sub.modulation}
                            </span>
                          ))}
                        </div>
                      </button>
                    );
                  })}
                </div>
              </div>
            ))
          )}
        </div>
      </div>
    </aside>
  );
};
