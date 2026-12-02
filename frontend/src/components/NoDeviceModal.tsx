import React from 'react';
import { AlertTriangle, RefreshCw, Settings, X, Radio } from 'lucide-react';

export interface NoDeviceModalProps {
  isOpen: boolean;
  onClose?: () => void;
  onRetry?: () => void;
  onOpenSettings?: () => void;
  className?: string;
}

/**
 * Prominent warning modal displayed when no RTL-SDR USB dongle hardware is detected
 * or when the dongle is disconnected. Informs the operator that recording is stopped.
 */
export const NoDeviceModal: React.FC<NoDeviceModalProps> = ({
  isOpen,
  onClose,
  onRetry,
  onOpenSettings,
  className = '',
}) => {
  if (!isOpen) return null;

  return (
    <div
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="no-device-title"
      aria-describedby="no-device-desc"
      className={`fixed inset-0 z-50 bg-nvr-bg/85 backdrop-blur-sm flex items-center justify-center p-4 select-none ${className}`}
    >
      <div className="bg-nvr-surface border border-nvr-rec/50 rounded-cards max-w-lg w-full p-6 shadow-sm flex flex-col gap-4 relative">
        {/* Close / Dismiss Button */}
        {onClose && (
          <button
            type="button"
            onClick={onClose}
            aria-label="Close Alert"
            className="absolute top-4 right-4 text-nvr-muted hover:text-nvr-text p-1 rounded-pill hover:bg-nvr-elevated transition-colors cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        )}

        {/* Header with Alert Icon & Title */}
        <div className="flex items-start gap-4">
          <div className="w-12 h-12 rounded-full bg-nvr-rec/10 border border-nvr-rec/30 flex items-center justify-center flex-shrink-0 text-nvr-rec">
            <AlertTriangle className="w-6 h-6 animate-pulse" />
          </div>

          <div className="flex-1">
            <h3 id="no-device-title" className="text-base font-semibold text-nvr-text">
              No SDR Hardware Device Connected
            </h3>
            <p className="text-xs font-mono text-nvr-rec font-medium mt-0.5">
              [●] RADIO RECORDING STOPPED · HARDWARE OFFLINE
            </p>
          </div>
        </div>

        {/* Description Body */}
        <div id="no-device-desc" className="text-xs text-nvr-muted space-y-2.5">
          <p>
            The <span className="text-nvr-text font-mono font-medium">RTL-SDR USB</span> dongle hardware
            was not detected on the host port. All radio frequency recording processes are halted
            automatically to avoid generating empty audio files.
          </p>

          <div className="bg-nvr-bg border border-nvr-border rounded-inputs p-3 space-y-1.5 font-mono text-[11px]">
            <div className="flex items-center gap-2 text-nvr-rec">
              <span className="w-1.5 h-1.5 rounded-full bg-nvr-rec animate-ping" />
              <span>Recording Status: HALTED (NO HARDWARE)</span>
            </div>
            <div className="flex items-center gap-2 text-nvr-muted">
              <Radio className="w-3.5 h-3.5 text-nvr-muted" />
              <span>Waterfall: STANDBY (No RF signal received)</span>
            </div>
            <div className="text-nvr-muted pt-1 border-t border-nvr-border">
              Please ensure the RTL-SDR USB dongle is securely plugged in. The system will automatically detect the device and resume recording once reconnected.
            </div>
          </div>
        </div>

        {/* Action Buttons */}
        <div className="flex items-center justify-end gap-3 pt-2">
          {onOpenSettings && (
            <button
              type="button"
              onClick={onOpenSettings}
              className="flex items-center gap-1.5 px-3 py-2 rounded-buttons bg-nvr-elevated border border-nvr-border hover:border-nvr-accent text-nvr-text text-xs font-mono transition-colors cursor-pointer"
            >
              <Settings className="w-3.5 h-3.5" />
              <span>Dongle Configuration</span>
            </button>
          )}

          {onRetry && (
            <button
              type="button"
              onClick={onRetry}
              className="flex items-center gap-1.5 px-4 py-2 rounded-buttons bg-nvr-accent hover:opacity-90 text-white text-xs font-semibold font-mono transition-opacity cursor-pointer shadow-sm"
            >
              <RefreshCw className="w-3.5 h-3.5" />
              <span>Retry Device Detection</span>
            </button>
          )}
        </div>
      </div>
    </div>
  );
};
