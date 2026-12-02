import React from 'react';
import {
  Play,
  Pause,
  SkipBack,
  SkipForward,
  Volume2,
  VolumeX,
  AudioWaveform,
  Download,
} from 'lucide-react';

export interface PlaybackControlsProps {
  isPlaying: boolean;
  onPlayPause: () => void;
  onPrevCall: () => void;
  onNextCall: () => void;
  playbackRate?: number;
  onPlaybackRateChange?: (rate: number) => void;
  dspFilterActive?: boolean;
  onToggleDspFilter?: () => void;
  volume?: number;
  onVolumeChange?: (vol: number) => void;
  onExportClip?: () => void;
  hasActiveCall?: boolean;
  activeCallTitle?: string;
  className?: string;
}

const SPEED_OPTIONS = [1.0, 1.25, 1.5, 2.0];

export const PlaybackControls: React.FC<PlaybackControlsProps> = ({
  isPlaying,
  onPlayPause,
  onPrevCall,
  onNextCall,
  playbackRate = 1.0,
  onPlaybackRateChange,
  dspFilterActive = false,
  onToggleDspFilter,
  volume = 1.0,
  onVolumeChange,
  onExportClip,
  hasActiveCall = false,
  activeCallTitle = '',
  className = '',
}) => {
  return (
    <div
      className={`bg-nvr-surface border border-nvr-border rounded-cards px-3 py-2 flex flex-wrap items-center justify-between gap-2.5 select-none ${className}`}
      aria-label="Audio Playback Controls"
    >
      {/* Left: Transport buttons + Volume slider + Active Call Badge */}
      <div className="flex items-center gap-2.5 min-w-0 flex-wrap">
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={onPrevCall}
            aria-label="Prev Call"
            title="Previous Transmission"
            className="px-2.5 py-1.5 rounded-buttons bg-nvr-elevated border border-nvr-border hover:border-nvr-accent text-nvr-text transition-colors cursor-pointer flex items-center gap-1 text-xs font-medium"
          >
            <SkipBack className="w-3.5 h-3.5" />
            <span className="hidden sm:inline">Prev</span>
          </button>

          <button
            type="button"
            onClick={onPlayPause}
            aria-label={isPlaying ? 'Pause' : 'Play'}
            title={isPlaying ? 'Pause' : 'Play'}
            className="w-[82px] justify-center px-3 py-1.5 rounded-buttons bg-nvr-accent text-white hover:opacity-90 font-medium transition-opacity cursor-pointer flex items-center gap-1.5 text-xs shadow-sm flex-shrink-0"
          >
            {isPlaying ? (
              <>
                <Pause className="w-3.5 h-3.5 fill-current shrink-0" />
                <span>Pause</span>
              </>
            ) : (
              <>
                <Play className="w-3.5 h-3.5 fill-current shrink-0" />
                <span>Play</span>
              </>
            )}
          </button>

          <button
            type="button"
            onClick={onNextCall}
            aria-label="Next Call"
            title="Next Transmission"
            className="px-2.5 py-1.5 rounded-buttons bg-nvr-elevated border border-nvr-border hover:border-nvr-accent text-nvr-text transition-colors cursor-pointer flex items-center gap-1 text-xs font-medium"
          >
            <span className="hidden sm:inline">Next</span>
            <SkipForward className="w-3.5 h-3.5" />
          </button>
        </div>

        {/* Unified Volume Control */}
        <div className="flex items-center gap-2 bg-nvr-bg border border-nvr-border rounded-inputs px-2.5 py-1">
          <button
            type="button"
            onClick={() => onVolumeChange?.(volume > 0 ? 0 : 0.8)}
            aria-label={volume === 0 ? 'Unmute' : 'Mute'}
            className="text-nvr-muted hover:text-nvr-text cursor-pointer flex items-center"
          >
            {volume === 0 ? (
              <VolumeX className="w-3.5 h-3.5 text-nvr-muted" />
            ) : (
              <Volume2 className="w-3.5 h-3.5 text-nvr-accent" />
            )}
          </button>
          <input
            type="range"
            min="0"
            max="1"
            step="0.05"
            value={volume}
            onChange={(e) => onVolumeChange?.(parseFloat(e.target.value))}
            aria-label="Volume slider"
            className="w-16 sm:w-20 h-1 bg-nvr-elevated rounded-lg appearance-none cursor-pointer accent-nvr-accent"
          />
        </div>

        {activeCallTitle && (
          <div className="hidden xl:flex items-center px-2 py-0.5 rounded bg-nvr-elevated border border-nvr-border font-mono text-[11px] text-nvr-muted truncate max-w-[200px]">
            {activeCallTitle}
          </div>
        )}
      </div>

      {/* Right: DSP Filter, Export & Playback Speed */}
      <div className="flex items-center gap-2">
        {onToggleDspFilter && (
          <button
            type="button"
            onClick={onToggleDspFilter}
            aria-pressed={dspFilterActive}
            aria-label="Voice Bandpass Filter"
            title="300Hz-3kHz Voice Bandpass Filter"
            className={`px-2 py-1 rounded-buttons border text-[11px] font-mono flex items-center gap-1 transition-colors cursor-pointer ${
              dspFilterActive
                ? 'bg-nvr-accent/20 border-nvr-accent text-nvr-accent font-semibold'
                : 'bg-nvr-bg border-nvr-border text-nvr-muted hover:text-nvr-text'
            }`}
          >
            <AudioWaveform className="w-3.5 h-3.5" />
            <span className="hidden md:inline">DSP</span>
          </button>
        )}

        {onExportClip && (
          <button
            type="button"
            onClick={() => onExportClip()}
            disabled={!hasActiveCall}
            aria-label="Export Clip"
            title="Download Selected Recording"
            className="px-2 py-1 rounded-buttons bg-nvr-bg border border-nvr-border hover:border-nvr-accent text-nvr-muted hover:text-nvr-text disabled:opacity-40 disabled:cursor-not-allowed text-[11px] font-mono flex items-center gap-1 transition-colors cursor-pointer"
          >
            <Download className="w-3.5 h-3.5" />
            <span className="hidden md:inline">Export</span>
          </button>
        )}

        <div className="flex items-center gap-0.5 bg-nvr-bg border border-nvr-border rounded-inputs p-0.5">
          {SPEED_OPTIONS.map((rate) => {
            const isSelected = Math.abs(rate - playbackRate) < 0.05;
            return (
              <button
                key={rate}
                type="button"
                onClick={() => onPlaybackRateChange?.(rate)}
                aria-label={`${rate.toFixed(rate % 1 === 0 ? 1 : 2)}x speed`}
                className={`px-2 py-0.5 rounded text-[11px] font-mono transition-colors cursor-pointer ${
                  isSelected
                    ? 'bg-nvr-accent text-white font-semibold'
                    : 'text-nvr-muted hover:text-nvr-text'
                }`}
              >
                {rate.toFixed(rate % 1 === 0 ? 1 : 2)}x
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
};
