import React, { createContext, useContext, useState, useEffect } from 'react';

export type WaterfallColormap =
  | 'turbo'
  | 'inferno'
  | 'plasma'
  | 'viridis'
  | 'classic'
  | 'phosphor'
  | 'grayscale';

// Legacy v1 spectrum types (retained until v1 spectrum component is replaced in Tasks 9-10)
export type SpectrumColorMap = 'phosphor' | 'cyan' | 'amber' | 'monochrome';
export type SpectrumFps = 60 | 30 | 15;
export type SpectrumDecay = 'fast' | 'normal' | 'slow' | 'off';

export type TimeFormat = '24h' | '12h';
export type TimelineDensity = 'standard' | 'compact';

export interface UiSettings {
  // NovaSDR Waterfall settings
  waterfallColormap: WaterfallColormap;
  waterfallMinDb: number;
  waterfallMaxDb: number;
  waterfallAutoRange: boolean;
  waterfallBrightness: number;
  waterfallContrast: number;
  waterfallZoom: number;
  waterfallFps: number;

  // Legacy v1 Live Spectrum settings (retained temporarily for un-migrated v1 components)
  spectrumColorMap: SpectrumColorMap;
  spectrumFps: SpectrumFps;
  spectrumDecay: SpectrumDecay;
  spectrumPassband: boolean;

  // General Interface & Audio
  timeFormat: TimeFormat;
  showSeconds: boolean;
  timelineDensity: TimelineDensity;
  defaultVolume: number; // 0.0 to 1.0
  continuousPlayback: boolean;
}

export const DEFAULT_UI_SETTINGS: UiSettings = {
  waterfallColormap: 'turbo',
  waterfallMinDb: -105,
  waterfallMaxDb: -15,
  waterfallAutoRange: true,
  waterfallBrightness: 0,
  waterfallContrast: 1.0,
  waterfallZoom: 1,
  waterfallFps: 20,

  spectrumColorMap: 'phosphor',
  spectrumFps: 30,
  spectrumDecay: 'normal',
  spectrumPassband: true,

  timeFormat: '24h',
  showSeconds: true,
  timelineDensity: 'standard',
  defaultVolume: 0.8,
  continuousPlayback: false,
};

export const UI_SETTINGS_STORAGE_KEY = 'sdr_ui_settings_v1';

export interface UiSettingsContextType {
  settings: UiSettings;
  updateSettings: (newSettings: Partial<UiSettings>) => void;
  resetSettings: () => void;
}

const UiSettingsContext = createContext<UiSettingsContextType | undefined>(undefined);

/**
 * Persists NovaSDR waterfall visualization and general NVR interface preferences in localStorage.
 */
export const UiSettingsProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [settings, setSettings] = useState<UiSettings>(() => {
    try {
      const stored = localStorage.getItem(UI_SETTINGS_STORAGE_KEY);
      if (stored) {
        const parsed = JSON.parse(stored);
        if (parsed && typeof parsed === 'object') {
          return { ...DEFAULT_UI_SETTINGS, ...parsed };
        }
      }
    } catch {
      // Ignore malformed stored settings
    }
    return DEFAULT_UI_SETTINGS;
  });

  useEffect(() => {
    try {
      localStorage.setItem(UI_SETTINGS_STORAGE_KEY, JSON.stringify(settings));
    } catch {
      // Ignore storage quota / privacy errors
    }
  }, [settings]);

  const updateSettings = (newSettings: Partial<UiSettings>) => {
    setSettings((prev) => ({ ...prev, ...newSettings }));
  };

  const resetSettings = () => {
    setSettings(DEFAULT_UI_SETTINGS);
  };

  return (
    <UiSettingsContext.Provider value={{ settings, updateSettings, resetSettings }}>
      {children}
    </UiSettingsContext.Provider>
  );
};

export const useUiSettings = (): UiSettingsContextType => {
  const context = useContext(UiSettingsContext);
  if (!context) {
    return {
      settings: DEFAULT_UI_SETTINGS,
      updateSettings: () => {},
      resetSettings: () => {},
    };
  }
  return context;
};
