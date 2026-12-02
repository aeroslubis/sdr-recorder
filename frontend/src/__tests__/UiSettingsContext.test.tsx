import React from 'react';
import { render, screen, fireEvent } from '@testing-library/react';
import {
  UiSettingsProvider,
  useUiSettings,
  UI_SETTINGS_STORAGE_KEY,
  DEFAULT_UI_SETTINGS,
} from '../context/UiSettingsContext';

const TestConsumer: React.FC = () => {
  const { settings, updateSettings, resetSettings } = useUiSettings();

  return (
    <div>
      <span data-testid="color-map">{settings.waterfallColormap}</span>
      <span data-testid="fps">{settings.waterfallFps}</span>
      <span data-testid="time-format">{settings.timeFormat}</span>
      <span data-testid="default-volume">{settings.defaultVolume}</span>
      <span data-testid="continuous-playback">{String(settings.continuousPlayback)}</span>
      <button
        onClick={() =>
          updateSettings({
            waterfallColormap: 'inferno',
            waterfallFps: 30,
            timeFormat: '12h',
            defaultVolume: 0.6,
            continuousPlayback: true,
          })
        }
        data-testid="update-btn"
      >
        Update
      </button>
      <button onClick={() => resetSettings()} data-testid="reset-btn">
        Reset
      </button>
    </div>
  );
};

describe('UiSettingsContext', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  test('provides default UI settings on initial load', () => {
    render(
      <UiSettingsProvider>
        <TestConsumer />
      </UiSettingsProvider>
    );

    expect(screen.getByTestId('color-map').textContent).toBe(DEFAULT_UI_SETTINGS.waterfallColormap);
    expect(screen.getByTestId('fps').textContent).toBe(String(DEFAULT_UI_SETTINGS.waterfallFps));
    expect(screen.getByTestId('time-format').textContent).toBe(DEFAULT_UI_SETTINGS.timeFormat);
    expect(screen.getByTestId('default-volume').textContent).toBe(String(DEFAULT_UI_SETTINGS.defaultVolume));
    expect(screen.getByTestId('continuous-playback').textContent).toBe('false');
  });

  test('updates settings and persists to localStorage', () => {
    render(
      <UiSettingsProvider>
        <TestConsumer />
      </UiSettingsProvider>
    );

    fireEvent.click(screen.getByTestId('update-btn'));

    expect(screen.getByTestId('color-map').textContent).toBe('inferno');
    expect(screen.getByTestId('fps').textContent).toBe('30');
    expect(screen.getByTestId('time-format').textContent).toBe('12h');
    expect(screen.getByTestId('default-volume').textContent).toBe('0.6');
    expect(screen.getByTestId('continuous-playback').textContent).toBe('true');

    const stored = JSON.parse(localStorage.getItem(UI_SETTINGS_STORAGE_KEY) || '{}');
    expect(stored.waterfallColormap).toBe('inferno');
    expect(stored.waterfallFps).toBe(30);
    expect(stored.timeFormat).toBe('12h');
    expect(stored.defaultVolume).toBe(0.6);
    expect(stored.continuousPlayback).toBe(true);
  });

  test('resets settings to defaults when resetSettings is called', () => {
    render(
      <UiSettingsProvider>
        <TestConsumer />
      </UiSettingsProvider>
    );

    fireEvent.click(screen.getByTestId('update-btn'));
    expect(screen.getByTestId('color-map').textContent).toBe('inferno');

    fireEvent.click(screen.getByTestId('reset-btn'));
    expect(screen.getByTestId('color-map').textContent).toBe('turbo');
    expect(screen.getByTestId('fps').textContent).toBe('20');
  });
});
