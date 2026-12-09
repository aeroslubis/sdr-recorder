import React, { useState, useRef, useEffect } from 'react';
import {
  HardDrive,
  LogOut,
  Sliders,
  Settings,
  Clock,
  User,
  Sun,
  Moon,
} from 'lucide-react';
import { BrandIcon } from './BrandIcon';
import { SettingsTab } from './SettingsModal';
import { useTheme, Theme } from '../context/ThemeContext';

export interface TopBarProps {
  frequencyHz?: number;
  modulation?: string;
  activeChannelName?: string | null;
  recording?: boolean;
  hardwareConnected?: boolean;
  diskUsedGB?: number;
  diskTotalGB?: number;
  diskPercent?: number;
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
  activeChannelName: _activeChannelName = null,
  recording: _recording = false,
  hardwareConnected = true,
  diskUsedGB = 14.8,
  diskTotalGB = 100,
  diskPercent: propDiskPercent,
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

  const diskPercent =
    propDiskPercent !== undefined
      ? Math.max(0, Math.min(100, Math.round(propDiskPercent)))
      : Math.min(100, Math.round((diskUsedGB / (diskTotalGB || 1)) * 100));

  return (
    <header
      className={`h-14 sm:h-16 bg-ui-surface border-b border-ui-border px-3 sm:px-5 flex items-center justify-between gap-2 select-none ${className}`}
      aria-label="Application Header"
    >
      {/* Left: Brand Mark */}
      <div className="flex items-center gap-2.5 sm:gap-4 min-w-0">
        <div className="flex items-center gap-2 min-w-0">
          <div className="w-7 h-7 sm:w-8 sm:h-8 rounded-full bg-transparent flex items-center justify-center shrink-0">
            <BrandIcon className="w-6 h-6 sm:w-7 sm:h-7 text-ui-text" />
          </div>
          <span className="font-semibold text-ui-text text-sm sm:text-base tracking-tight truncate">
            [●] SDR RECORDER
          </span>
        </div>
      </div>

      {/* Right: Hardware LED, Disk Space, Clock, Theme, Settings & User */}
      <div className="flex items-center gap-1.5 sm:gap-3 shrink-0">
        {/* Hardware Status LED Pill */}
        <div className="flex items-center gap-1.5 px-2.5 py-1 bg-ui-elevated border border-ui-border rounded-pill text-[11px] font-mono">
          <div
            className={`w-2 h-2 rounded-full ${
              hardwareConnected ? 'bg-ui-ok animate-pulse' : 'bg-ui-rec'
            }`}
          />
          <span className={hardwareConnected ? 'text-ui-text' : 'text-ui-rec'}>
            {hardwareConnected ? 'RTL-SDR ONLINE' : 'NO SDR DEVICE'}
          </span>
        </div>

        {/* Storage Quota Bar Only */}
        <div
          className="hidden md:flex items-center gap-1.5 px-2.5 py-1.5 bg-ui-elevated border border-ui-border rounded-pill shrink-0"
          aria-label={`Disk Usage ${diskPercent}%`}
          title={`Disk Usage: ${diskPercent}%`}
        >
          <HardDrive className="w-3.5 h-3.5 text-ui-muted shrink-0" />
          <div className="w-16 sm:w-20 h-2 bg-ui-bg rounded-full overflow-hidden border border-ui-border shrink-0">
            <div
              data-testid="disk-quota-bar"
              className={`h-full transition-all duration-300 rounded-full ${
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

        {/* Server Clock + Timezone Pill */}
        {serverTime && (
          <div
            className="hidden sm:flex items-center gap-1.5 px-2.5 py-1 bg-ui-elevated border border-ui-border rounded-pill text-xs font-mono text-ui-muted"
            title={`Server Clock (${serverTimezone || 'Server Timezone'})`}
          >
            <Clock className="w-3.5 h-3.5 text-ui-accent" />
            <span className="text-ui-text">{serverTime}</span>
            {serverTimezone && (
              <span className="text-ui-muted text-[10px]">{serverTimezone}</span>
            )}
          </div>
        )}

        {/* Instant Night / Light Mode Quick Toggle */}
        <button
          type="button"
          onClick={handleToggleTheme}
          className="flex items-center justify-center p-1.5 rounded-full bg-ui-elevated border border-ui-border hover:border-ui-accent text-ui-muted hover:text-ui-text transition-colors cursor-pointer group"
          aria-label={currentTheme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode'}
          title={currentTheme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode'}
        >
          {currentTheme === 'dark' ? (
            <Sun className="w-4 h-4 text-ui-muted group-hover:text-ui-warn transition-colors" />
          ) : (
            <Moon className="w-4 h-4 text-ui-muted group-hover:text-ui-accent transition-colors" />
          )}
        </button>

        {/* Quick Settings Gear Button (icon-only) */}
        <button
          type="button"
          onClick={() => handleOpenTab('dongle')}
          className="flex items-center justify-center p-1.5 rounded-full bg-ui-elevated border border-ui-border hover:border-ui-accent text-ui-muted hover:text-ui-text transition-colors cursor-pointer"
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
            className="flex items-center justify-center p-1.5 rounded-full bg-ui-elevated border border-ui-border hover:border-ui-accent text-ui-muted hover:text-ui-text transition-colors cursor-pointer group"
            aria-label="Admin Menu"
            title={username}
            aria-haspopup="true"
            aria-expanded={menuOpen}
          >
            <User className="w-4 h-4 text-ui-muted group-hover:text-ui-text" />
          </button>

          {menuOpen && (
            <div className="absolute right-0 mt-2 w-48 bg-ui-surface border border-ui-border rounded-cards shadow-sm py-1.5 z-50 text-xs">
              <button
                type="button"
                onClick={() => handleOpenTab('dongle')}
                className="w-full flex items-center gap-2.5 px-4 py-2 text-ui-muted hover:text-ui-text hover:bg-ui-elevated text-left transition-colors cursor-pointer"
              >
                <Sliders className="w-4 h-4 text-ui-accent" />
                <span>Settings</span>
              </button>

              <div className="my-1 border-t border-ui-border" />

              <button
                type="button"
                onClick={() => {
                  setMenuOpen(false);
                  onLogout?.();
                }}
                className="w-full flex items-center gap-2.5 px-4 py-2 text-ui-muted hover:text-ui-rec hover:bg-ui-elevated text-left transition-colors cursor-pointer"
              >
                <LogOut className="w-4 h-4 text-ui-muted" />
                <span>Sign Out</span>
              </button>
            </div>
          )}
        </div>
      </div>
    </header>
  );
};
