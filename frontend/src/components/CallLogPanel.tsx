import React from 'react';
import {
  Play,
  Square,
  Download,
  Calendar,
  Radio,
  Clock,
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
  notes?: string;
  file_path?: string;
}

export interface CallLogPanelProps {
  calls?: CallLogItem[];
  selectedCallId?: number | null;
  playingCallId?: number | null;
  onPlay?: (call: CallLogItem) => void;
  onStop?: () => void;
  onDownload?: (callId: number) => void;
  onSelectCall?: (callId: number) => void;
  currentDate?: string;
  onDateChange?: (date: string) => void;
  activeDates?: string[];
  searchQuery?: string;
  onSearchChange?: (q: string) => void;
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
  onDownload,
  onSelectCall,
  currentDate = formatDate(new Date()),
  onDateChange,
  activeDates,
  searchQuery,
  onSearchChange,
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
      className={`w-full h-full max-h-full min-h-0 bg-ui-surface flex flex-col overflow-hidden select-none ${className}`}
      aria-label="Call Log History Panel"
    >
      {/* Top Header, Date Picker & Filter Controls */}
      <div className="p-3 border-b border-ui-border flex flex-col gap-2 bg-ui-surface flex-shrink-0">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-1.5">
            <Radio className="w-3.5 h-3.5 text-ui-accent" />
            <h2 className="text-[11px] font-semibold text-ui-muted uppercase tracking-wider">
              Call Log History
            </h2>
          </div>
          <span className="text-[11px] font-mono text-ui-muted">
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
          <div className="flex items-center justify-between px-2.5 py-1 bg-ui-bg border border-ui-border rounded-inputs text-xs font-mono text-ui-text">
            <span className="flex items-center gap-1.5">
              <Calendar className="w-3.5 h-3.5 text-ui-accent" />
              <span>{currentDate}</span>
            </span>
            <span className="text-ui-muted text-[10px]">{calls.length} logs</span>
          </div>
        )}

        {onSearchChange && (
          <div className="flex items-center gap-1.5">
            <div className="relative flex-1">
              <Search className="w-3.5 h-3.5 text-ui-muted absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                type="search"
                value={searchQuery ?? ''}
                onChange={(e) => onSearchChange(e.target.value)}
                placeholder="Filter freq or notes..."
                aria-label="Search call log"
                className="w-full bg-ui-bg border border-ui-border focus:border-ui-accent rounded-inputs pl-7 pr-2 py-1 text-[11px] text-ui-text placeholder:text-ui-muted outline-none"
              />
            </div>
          </div>
        )}
      </div>

      {/* High-Density Call List */}
      <div
        tabIndex={0}
        aria-label="Call History List"
        className="flex-1 min-h-0 overflow-y-auto p-2 space-y-1.5 bg-ui-bg/50 focus:outline-none"
      >
        {isLoading ? (
          <div className="flex flex-col items-center justify-center h-48 text-ui-muted gap-2">
            <div className="w-4 h-4 border-2 border-ui-accent border-t-transparent rounded-full animate-spin" />
            <span className="text-xs font-mono">Loading call history...</span>
          </div>
        ) : calls.length === 0 ? (
          <div className="flex flex-col items-center justify-center h-48 text-ui-muted text-center px-4">
            <Radio className="w-7 h-7 text-ui-border mb-2" />
            <p className="text-xs font-medium text-ui-text">No transmissions found</p>
            <p className="text-[11px] text-ui-muted mt-1">
              No radio activity recorded for this period.
            </p>
          </div>
        ) : (
          calls.map((call) => {
            const isSelected = selectedCallId === call.id;
            const isPlaying = playingCallId === call.id;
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
                    ? 'bg-ui-accent/15 border-ui-accent'
                    : isSelected
                    ? 'bg-ui-elevated border-ui-accent/60'
                    : 'bg-ui-surface border-ui-border hover:border-ui-accent/50'
                }`}
              >
                {/* Top Row: Time, Duration & Actions */}
                <div className="flex items-center justify-between mb-1">
                  <div className="flex items-center gap-1.5 font-mono text-xs font-medium text-ui-text">
                    <Clock className="w-3 h-3 text-ui-accent" />
                    <span>{timeStr}</span>
                    <span className="text-[11px] text-ui-muted">({duration}s)</span>
                  </div>

                  <div className="flex items-center gap-0.5">
                    {isPlaying ? (
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          onStop?.();
                        }}
                        aria-label="Stop Call"
                        title="Stop Playback"
                        className="p-1 rounded transition-colors cursor-pointer bg-ui-rec text-white hover:opacity-90"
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
                        className="p-1 rounded transition-colors cursor-pointer hover:bg-ui-elevated text-ui-muted hover:text-ui-accent"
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
                      className="p-1 rounded hover:bg-ui-elevated text-ui-muted hover:text-ui-text transition-colors cursor-pointer"
                    >
                      <Download className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>

                {/* Bottom Row: Frequency, Modulation & RSSI */}
                <div className="flex items-center justify-between text-[11px] font-mono text-ui-muted">
                  <div className="flex items-center gap-1.5">
                    <span className="text-ui-text">{freqStr}</span>
                    <span className="px-1 py-0.2 bg-ui-elevated border border-ui-border rounded text-[10px] text-ui-accent">
                      {mod}
                    </span>
                  </div>
                  <div className="flex items-center gap-1">
                    <span>RSSI</span>
                    <span
                      className={
                        Number(peakRssi) > -35
                          ? 'text-ui-ok font-medium'
                          : Number(peakRssi) > -50
                          ? 'text-ui-text'
                          : 'text-ui-muted'
                      }
                    >
                      {peakRssi} dBFS
                    </span>
                  </div>
                </div>

                {call.notes && (
                  <div className="mt-1 pt-1 border-t border-ui-border/60 text-[11px] font-sans text-ui-muted truncate">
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
