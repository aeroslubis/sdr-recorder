import React from 'react';
import {
  Play,
  Square,
  Download,
  Calendar,
  Radio,
  Clock,
  Star,
  Trash2,
  Search,
} from 'lucide-react';
import { HistoryDatePicker, formatDate } from './HistoryDatePicker';
import { readStoredToken } from '../utils/authStorage';

export interface CallLogItem {
  id: number;
  startTime?: string;
  start_time?: string;
  durationSec?: number;
  duration_sec?: number;
  frequencyHz?: number;
  frequency_hz?: number;
  modulation?: string;
  peakRssi?: number;
  peak_rssi?: number;
  peak_rssi_dbfs?: number;
  isStarred?: boolean;
  is_starred?: boolean | number;
  notes?: string;
  file_path?: string;
}

export interface CallLogPanelProps {
  calls?: CallLogItem[];
  selectedCallId?: number | null;
  playingCallId?: number | null;
  onPlay?: (call: CallLogItem) => void;
  onStop?: () => void;
  onToggleStar?: (callId: number, nextStarred: boolean) => void;
  onDeleteCall?: (callId: number) => void;
  onDownload?: (callId: number) => void;
  onSelectCall?: (callId: number) => void;
  currentDate?: string;
  onDateChange?: (date: string) => void;
  activeDates?: string[];
  searchQuery?: string;
  onSearchChange?: (q: string) => void;
  starredOnly?: boolean;
  onToggleStarredOnly?: () => void;
  isLoading?: boolean;
  className?: string;
}

/** Normalize time display to HH:MM:SS */
function formatCallTime(call: CallLogItem): string {
  const raw = call.startTime || call.start_time || '';
  if (!raw) return '--:--:--';
  if (raw.includes('T')) {
    const timePart = raw.split('T')[1] || '';
    return timePart.split('.')[0].replace(/([+-]\d{2}:\d{2}|Z)$/, '') || raw;
  }
  const spaceParts = raw.split(' ');
  if (spaceParts.length > 1) {
    return spaceParts[1].split('.')[0];
  }
  return raw;
}

/** Format frequency to MHz with 3 decimals e.g. 118.200 MHz */
function formatFrequency(hz?: number): string {
  if (!hz) return '--- MHz';
  return `${(hz / 1e6).toFixed(3)} MHz`;
}

export const CallLogPanel: React.FC<CallLogPanelProps> = ({
  calls = [],
  selectedCallId = null,
  playingCallId = null,
  onPlay,
  onStop,
  onToggleStar,
  onDeleteCall,
  onDownload,
  onSelectCall,
  currentDate = formatDate(new Date()),
  onDateChange,
  activeDates,
  searchQuery,
  onSearchChange,
  starredOnly = false,
  onToggleStarredOnly,
  isLoading = false,
  className = '',
}) => {
  const handleDownload = (id: number) => {
    if (onDownload) {
      onDownload(id);
    } else {
      const token = readStoredToken();
      const downloadUrl = `/api/recordings/${id}/audio?download=true${token ? `&token=${encodeURIComponent(token)}` : ''}`;
      const a = document.createElement('a');
      a.href = downloadUrl;
      a.download = `transmission-${id}.opus`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
    }
  };

  return (
    <aside
      className={`w-full h-full max-h-full min-h-0 bg-nvr-surface flex flex-col overflow-hidden select-none ${className}`}
      aria-label="Call Log History Panel"
    >
      {/* Top Header, Date Picker & Filter Controls */}
      <div className="p-3 border-b border-nvr-border flex flex-col gap-2 bg-nvr-surface flex-shrink-0">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-1.5">
            <Radio className="w-3.5 h-3.5 text-nvr-accent" />
            <h2 className="text-[11px] font-semibold text-nvr-muted uppercase tracking-wider">
              Call Log History
            </h2>
          </div>
          <span className="text-[11px] font-mono text-nvr-muted">
            {calls.length} calls
          </span>
        </div>

        {onDateChange ? (
          <HistoryDatePicker
            selectedDate={currentDate}
            onSelectDate={onDateChange}
            activeDates={activeDates}
          />
        ) : (
          <div className="flex items-center justify-between px-2.5 py-1 bg-nvr-bg border border-nvr-border rounded-inputs text-xs font-mono text-nvr-text">
            <span className="flex items-center gap-1.5">
              <Calendar className="w-3.5 h-3.5 text-nvr-accent" />
              <span>{currentDate}</span>
            </span>
            <span className="text-nvr-muted text-[10px]">{calls.length} logs</span>
          </div>
        )}

        {(onSearchChange || onToggleStarredOnly) && (
          <div className="flex items-center gap-1.5">
            {onSearchChange && (
              <div className="relative flex-1">
                <Search className="w-3.5 h-3.5 text-nvr-muted absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="search"
                  value={searchQuery ?? ''}
                  onChange={(e) => onSearchChange(e.target.value)}
                  placeholder="Filter freq or notes..."
                  aria-label="Search call log"
                  className="w-full bg-nvr-bg border border-nvr-border focus:border-nvr-accent rounded-inputs pl-7 pr-2 py-1 text-[11px] text-nvr-text placeholder:text-nvr-muted outline-none"
                />
              </div>
            )}
            {onToggleStarredOnly && (
              <button
                type="button"
                onClick={onToggleStarredOnly}
                aria-pressed={starredOnly}
                aria-label="Starred Only"
                title="Show Starred Calls Only"
                className={`px-2 py-1 rounded-buttons border text-[11px] font-mono flex items-center gap-1 transition-colors cursor-pointer ${
                  starredOnly
                    ? 'bg-nvr-warn/15 border-nvr-warn text-nvr-warn'
                    : 'bg-nvr-bg border-nvr-border text-nvr-muted hover:text-nvr-text'
                }`}
              >
                <Star className={`w-3 h-3 ${starredOnly ? 'fill-current' : ''}`} />
                <span>Starred</span>
              </button>
            )}
          </div>
        )}
      </div>

      {/* High-Density NVR Call List */}
      <div
        tabIndex={0}
        aria-label="Call History List"
        className="flex-1 min-h-0 overflow-y-auto p-2 space-y-1.5 bg-nvr-bg/50 focus:outline-none"
      >
        {isLoading ? (
          <div className="flex flex-col items-center justify-center h-48 text-nvr-muted gap-2">
            <div className="w-4 h-4 border-2 border-nvr-accent border-t-transparent rounded-full animate-spin" />
            <span className="text-xs font-mono">Loading call history...</span>
          </div>
        ) : calls.length === 0 ? (
          <div className="flex flex-col items-center justify-center h-48 text-nvr-muted text-center px-4">
            <Radio className="w-7 h-7 text-nvr-border mb-2" />
            <p className="text-xs font-medium text-nvr-text">No transmissions found</p>
            <p className="text-[11px] text-nvr-muted mt-1">
              No radio activity recorded for this period.
            </p>
          </div>
        ) : (
          calls.map((call) => {
            const isSelected = selectedCallId === call.id;
            const isPlaying = playingCallId === call.id;
            const isStarred = Boolean(call.isStarred ?? call.is_starred);
            const duration = (call.durationSec ?? call.duration_sec ?? 0).toFixed(1);
            const peakRssi = (call.peakRssi ?? call.peak_rssi ?? call.peak_rssi_dbfs ?? -60).toFixed(0);
            const timeStr = formatCallTime(call);
            const freqStr = formatFrequency(call.frequencyHz ?? call.frequency_hz);
            const mod = call.modulation ?? 'AM';

            return (
              <div
                key={call.id}
                onClick={() => onSelectCall?.(call.id)}
                className={`p-2 rounded-inputs border transition-colors cursor-pointer ${
                  isPlaying
                    ? 'bg-nvr-accent/15 border-nvr-accent'
                    : isSelected
                    ? 'bg-nvr-elevated border-nvr-accent/60'
                    : 'bg-nvr-surface border-nvr-border hover:border-nvr-accent/50'
                }`}
              >
                {/* Top Row: Time, Duration & Actions */}
                <div className="flex items-center justify-between mb-1">
                  <div className="flex items-center gap-1.5 font-mono text-xs font-medium text-nvr-text">
                    <Clock className="w-3 h-3 text-nvr-accent" />
                    <span>{timeStr}</span>
                    <span className="text-[11px] text-nvr-muted">({duration}s)</span>
                  </div>

                  <div className="flex items-center gap-0.5">
                    {onToggleStar && (
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          onToggleStar(call.id, !isStarred);
                        }}
                        aria-label={isStarred ? 'Unstar Call' : 'Star Call'}
                        title={isStarred ? 'Protected (Click to unstar)' : 'Protect from auto-purge'}
                        className={`p-1 rounded transition-colors cursor-pointer ${
                          isStarred
                            ? 'text-nvr-warn'
                            : 'text-nvr-muted hover:text-nvr-warn'
                        }`}
                      >
                        <Star className={`w-3.5 h-3.5 ${isStarred ? 'fill-current' : ''}`} />
                      </button>
                    )}

                    {isPlaying ? (
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          onStop?.();
                        }}
                        aria-label="Stop Call"
                        title="Stop Playback"
                        className="p-1 rounded transition-colors cursor-pointer bg-nvr-rec text-white hover:opacity-90"
                      >
                        <Square className="w-3.5 h-3.5 fill-current" />
                      </button>
                    ) : (
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          onPlay?.(call);
                        }}
                        aria-label="Play Call"
                        title="Quick Play"
                        className="p-1 rounded transition-colors cursor-pointer hover:bg-nvr-elevated text-nvr-muted hover:text-nvr-accent"
                      >
                        <Play className="w-3.5 h-3.5 fill-current" />
                      </button>
                    )}

                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        handleDownload(call.id);
                      }}
                      aria-label="Download Call"
                      title="Download Audio File"
                      className="p-1 rounded hover:bg-nvr-elevated text-nvr-muted hover:text-nvr-text transition-colors cursor-pointer"
                    >
                      <Download className="w-3.5 h-3.5" />
                    </button>

                    {onDeleteCall && (
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          onDeleteCall(call.id);
                        }}
                        aria-label="Delete Call"
                        title="Delete Recording"
                        className="p-1 rounded hover:bg-nvr-elevated text-nvr-muted hover:text-nvr-rec transition-colors cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    )}
                  </div>
                </div>

                {/* Bottom Row: Frequency, Modulation & RSSI */}
                <div className="flex items-center justify-between text-[11px] font-mono text-nvr-muted">
                  <div className="flex items-center gap-1.5">
                    <span className="text-nvr-text">{freqStr}</span>
                    <span className="px-1 py-0.2 bg-nvr-elevated border border-nvr-border rounded text-[10px] text-nvr-accent">
                      {mod}
                    </span>
                  </div>
                  <div className="flex items-center gap-1">
                    <span>RSSI</span>
                    <span
                      className={
                        Number(peakRssi) > -35
                          ? 'text-nvr-ok font-medium'
                          : Number(peakRssi) > -50
                          ? 'text-nvr-text'
                          : 'text-nvr-muted'
                      }
                    >
                      {peakRssi} dBFS
                    </span>
                  </div>
                </div>

                {call.notes && (
                  <div className="mt-1 pt-1 border-t border-nvr-border/60 text-[11px] font-sans text-nvr-muted truncate">
                    {call.notes}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </aside>
  );
};
