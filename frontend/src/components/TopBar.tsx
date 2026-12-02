import React, { useState, useRef, useEffect } from 'react';
import {
  Radio,
  HardDrive,
  LogOut,
  Sliders,
  Settings,
  Clock,
  User,
  Sun,
  Moon,
  Cpu,
  MemoryStick,
} from 'lucide-react';
import { SettingsTab } from './SettingsModal';
import { useTheme, Theme } from '../context/ThemeContext';

export interface TopBarProps {
  frequencyHz?: number;
  modulation?: string;
  activeChannelName?: string | null;
  recording?: boolean;
  hardwareConnected?: boolean;
  cpuPercent?: number;
  ramPercent?: number;
  diskUsedGB?: number;
  diskTotalGB?: number;
  username?: string;
  serverTime?: string;
  serverTimezone?: string;
  theme?: Theme;
  onToggleTheme?: () => void;
  onOpenSettings?: (tab: SettingsTab) => void;
  onOpenDongleConfig?: () => void;
  onOpenStorageManager?: () => void;
  onChangePassword?: () => void;
  onLogout?: () => void;
  className?: string;
}

export const TopBar: React.FC<TopBarProps> = ({
  frequencyHz: _frequencyHz = 118200000,
  modulation: _modulation = 'AM',
  activeChannelName = null,
  recording = false,
  hardwareConnected = true,
  cpuPercent,
  ramPercent,
  diskUsedGB = 14.8,
  diskTotalGB = 100,
  username = 'admin',
  serverTime,
  serverTimezone,
  theme: propTheme,
  onToggleTheme,
  onOpenSettings,
  onOpenDongleConfig,
  onOpenStorageManager,
  onChangePassword,
  onLogout,
  className = '',
}) => {
  const themeContext = useTheme();
  const currentTheme = propTheme ?? themeContext.theme;

  const handleToggleTheme = () => {
    if (onToggleTheme) {
      onToggleTheme();
    } else {
      themeContext.toggleTheme();
    }
  };

  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    document.addEventListener('mousedown', handleClickOutside);
    return () => document.removeEventListener('mousedown', handleClickOutside);
  }, []);

  const handleOpenTab = (tab: SettingsTab) => {
    setMenuOpen(false);
    if (onOpenSettings) {
      onOpenSettings(tab);
    } else {
      if (tab === 'dongle') onOpenDongleConfig?.();
      if (tab === 'storage') onOpenStorageManager?.();
      if (tab === 'password') onChangePassword?.();
    }
  };

  const diskPercent = Math.min(100, Math.round((diskUsedGB / (diskTotalGB || 1)) * 100));

  return (
    <header
      className={`h-14 sm:h-16 bg-nvr-surface border-b border-nvr-border px-3 sm:px-5 flex items-center justify-between gap-2 select-none ${className}`}
      aria-label="Application Header"
    >
      {/* Left: Brand Mark, Active Channel Badge & REC Live Indicator */}
      <div className="flex items-center gap-2.5 sm:gap-4 min-w-0">
        <div className="flex items-center gap-2 min-w-0">
          <div className="w-7 h-7 sm:w-8 sm:h-8 rounded-full bg-nvr-elevated border border-nvr-border flex items-center justify-center shrink-0">
            <Radio className="w-3.5 h-3.5 sm:w-4 sm:h-4 text-nvr-accent" />
          </div>
          <span className="font-semibold text-nvr-text text-sm sm:text-base tracking-tight truncate">
            [●] SDR RECORDER
          </span>
        </div>

        {activeChannelName && (
          <div
            className="hidden sm:flex items-center gap-1.5 px-2.5 py-0.5 bg-nvr-elevated border border-nvr-border rounded-pill text-xs font-mono text-nvr-text truncate max-w-[180px]"
            title={`Active Channel: ${activeChannelName}`}
          >
            <span className="w-1.5 h-1.5 rounded-full bg-nvr-accent shrink-0" />
            <span className="truncate">{activeChannelName}</span>
          </div>
        )}

        <div
          className={`flex items-center gap-1.5 px-2 py-0.5 rounded-pill border text-[11px] font-mono font-semibold shrink-0 ${
            recording
              ? 'bg-nvr-rec/15 border-nvr-rec/50 text-nvr-rec'
              : 'bg-nvr-elevated border-nvr-border text-nvr-muted'
          }`}
          title={recording ? 'Active Recording in Progress' : 'Receiver Standby'}
        >
          <span
            className={`w-2 h-2 rounded-full ${
              recording ? 'bg-nvr-rec animate-pulse' : 'bg-nvr-muted/60'
            }`}
          />
          <span>{recording ? 'REC' : 'STANDBY'}</span>
        </div>
      </div>

      {/* Right: Hardware LED, CPU/RAM/Disk Telemetry, Clock, Theme, Settings & User */}
      <div className="flex items-center gap-1.5 sm:gap-3 shrink-0">
        {/* Hardware Status LED Pill */}
        <div className="flex items-center gap-1.5 px-2.5 py-1 bg-nvr-elevated border border-nvr-border rounded-pill text-[11px] font-mono">
          <div
            className={`w-2 h-2 rounded-full ${
              hardwareConnected ? 'bg-nvr-ok animate-pulse' : 'bg-nvr-rec'
            }`}
          />
          <span className={hardwareConnected ? 'text-nvr-text' : 'text-nvr-rec'}>
            {hardwareConnected ? 'RTL-SDR ONLINE' : 'NO SDR DEVICE'}
          </span>
        </div>

        {/* CPU% & RAM% Compact Telemetry Pills */}
        {cpuPercent !== undefined && (
          <div
            className="hidden xl:flex items-center gap-1 px-2.5 py-1 bg-nvr-elevated border border-nvr-border rounded-pill text-[11px] font-mono text-nvr-muted"
            title={`CPU Usage: ${Math.round(cpuPercent)}%`}
          >
            <Cpu className="w-3 h-3 text-nvr-accent" />
            <span className="text-nvr-text">CPU {Math.round(cpuPercent)}%</span>
          </div>
        )}

        {ramPercent !== undefined && (
          <div
            className="hidden xl:flex items-center gap-1 px-2.5 py-1 bg-nvr-elevated border border-nvr-border rounded-pill text-[11px] font-mono text-nvr-muted"
            title={`RAM Usage: ${Math.round(ramPercent)}%`}
          >
            <MemoryStick className="w-3 h-3 text-nvr-accent" />
            <span className="text-nvr-text">RAM {Math.round(ramPercent)}%</span>
          </div>
        )}

        {/* Storage Quota Bar + Disk% */}
        <div
          className="hidden md:flex items-center gap-2 px-2.5 py-1.5 bg-nvr-elevated border border-nvr-border rounded-pill shrink-0"
          title={`Disk Quota: ${diskUsedGB.toFixed(1)} GB / ${Number.isInteger(diskTotalGB) ? diskTotalGB : diskTotalGB.toFixed(1)} GB (${diskPercent}%)`}
        >
          <HardDrive className="w-3.5 h-3.5 text-nvr-muted shrink-0" />
          <div className="w-16 sm:w-20 h-2 bg-nvr-bg rounded-full overflow-hidden border border-nvr-border shrink-0">
            <div
              data-testid="disk-quota-bar"
              className={`h-full transition-all duration-300 rounded-full ${
                diskPercent > 90
                  ? 'bg-nvr-rec'
                  : diskPercent > 75
                  ? 'bg-nvr-warn'
                  : 'bg-nvr-ok'
              }`}
              style={{ width: `${diskPercent}%` }}
            />
          </div>
        </div>

        {/* Server Clock + Timezone Pill */}
        {serverTime && (
          <div
            className="hidden sm:flex items-center gap-1.5 px-2.5 py-1 bg-nvr-elevated border border-nvr-border rounded-pill text-xs font-mono text-nvr-muted"
            title={`Server Clock (${serverTimezone || 'Server Timezone'})`}
          >
            <Clock className="w-3.5 h-3.5 text-nvr-accent" />
            <span className="text-nvr-text">{serverTime}</span>
            {serverTimezone && (
              <span className="text-nvr-muted text-[10px]">{serverTimezone}</span>
            )}
          </div>
        )}

        {/* Instant Night / Light Mode Quick Toggle */}
        <button
          type="button"
          onClick={handleToggleTheme}
          className="flex items-center justify-center p-1.5 rounded-full bg-nvr-elevated border border-nvr-border hover:border-nvr-accent text-nvr-muted hover:text-nvr-text transition-colors cursor-pointer group"
          aria-label={currentTheme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode'}
          title={currentTheme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode'}
        >
          {currentTheme === 'dark' ? (
            <Sun className="w-4 h-4 text-nvr-muted group-hover:text-nvr-warn transition-colors" />
          ) : (
            <Moon className="w-4 h-4 text-nvr-muted group-hover:text-nvr-accent transition-colors" />
          )}
        </button>

        {/* Quick Settings Gear Button (icon-only) */}
        <button
          type="button"
          onClick={() => handleOpenTab('dongle')}
          className="flex items-center justify-center p-1.5 rounded-full bg-nvr-elevated border border-nvr-border hover:border-nvr-accent text-nvr-muted hover:text-nvr-text transition-colors cursor-pointer"
          aria-label="Open Settings"
          title="Settings"
        >
          <Settings className="w-4 h-4" />
        </button>

        {/* Icon-Only User / Admin Menu Dropdown */}
        <div className="relative" ref={menuRef}>
          <button
            type="button"
            onClick={() => setMenuOpen(!menuOpen)}
            className="flex items-center justify-center p-1.5 rounded-full bg-nvr-elevated border border-nvr-border hover:border-nvr-accent text-nvr-muted hover:text-nvr-text transition-colors cursor-pointer group"
            aria-label="Admin Menu"
            title={username}
            aria-haspopup="true"
            aria-expanded={menuOpen}
          >
            <User className="w-4 h-4 text-nvr-muted group-hover:text-nvr-text" />
          </button>

          {menuOpen && (
            <div className="absolute right-0 mt-2 w-48 bg-nvr-surface border border-nvr-border rounded-cards shadow-sm py-1.5 z-50 text-xs">
              <button
                type="button"
                onClick={() => handleOpenTab('dongle')}
                className="w-full flex items-center gap-2.5 px-4 py-2 text-nvr-muted hover:text-nvr-text hover:bg-nvr-elevated text-left transition-colors cursor-pointer"
              >
                <Sliders className="w-4 h-4 text-nvr-accent" />
                <span>Settings</span>
              </button>

              <div className="my-1 border-t border-nvr-border" />

              <button
                type="button"
                onClick={() => {
                  setMenuOpen(false);
                  onLogout?.();
                }}
                className="w-full flex items-center gap-2.5 px-4 py-2 text-nvr-muted hover:text-nvr-rec hover:bg-nvr-elevated text-left transition-colors cursor-pointer"
              >
                <LogOut className="w-4 h-4 text-nvr-muted" />
                <span>Sign Out</span>
              </button>
            </div>
          )}
        </div>
      </div>
    </header>
  );
};
