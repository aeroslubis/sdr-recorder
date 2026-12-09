import { render, screen, waitFor } from '@testing-library/react';
import { vi } from 'vitest';
import { DashboardLayout } from '../components/DashboardLayout';
import { UiSettingsProvider } from '../context/UiSettingsContext';
import { ThemeProvider } from '../context/ThemeContext';

vi.mock('../context/AuthContext', () => ({
  useAuth: () => ({
    user: { id: 1, username: 'admin' },
    token: 'fake-jwt',
    login: vi.fn(),
    logout: vi.fn(),
    isAuthenticated: true,
    isLoading: false,
  }),
}));

vi.mock('../audio/WebAudioPlayer', () => ({
  WebAudioPlayer: class MockWebAudioPlayer {
    onStateChange = vi.fn();
    onTimeUpdate = vi.fn();
    onEnded = vi.fn();
    playUrl = vi.fn().mockResolvedValue(undefined);
    pause = vi.fn();
    stop = vi.fn();
    resumeContext = vi.fn().mockResolvedValue(undefined);
    setVolume = vi.fn();
    setPlaybackRate = vi.fn();
    setDspFilter = vi.fn();
    playPcmChunk = vi.fn();
    playTaggedPcmFrame = vi.fn();
    playTaggedUlawFrame = vi.fn();
    getAnalyser = vi.fn().mockReturnValue(null);
  },
}));

describe('DashboardLayout Unified Single-Screen Control Room', () => {
  beforeEach(() => {
    localStorage.clear();
    global.fetch = vi.fn().mockImplementation((url: string) => {
      if (url.includes('/api/radio/status')) {
        return Promise.resolve({
          ok: true,
          json: () =>
            Promise.resolve({
              frequency_hz: 118200000,
              modulation: 'AM',
              squelch_threshold: -42,
              rf_gain: 38.6,
              ppm_offset: 0,
              sample_rate: 2048000,
              hardware_connected: true,
              focused_slot: 0,
              active_channel_id: 1,
              active_channel_name: 'Tower',
              tuner_center_hz: 118200000,
              channels: [
                {
                  slot: 0,
                  name: 'Tower',
                  frequency_hz: 118200000,
                  modulation: 'AM',
                  squelch_threshold: -42,
                  rf_rssi_dbfs: -60,
                  squelch_metric_dbfs: -58,
                  squelch_open: false,
                  recording: false,
                  state: 'CLOSED',
                },
              ],
            }),
        });
      }
      if (url.includes('/api/radio/presets')) {
        return Promise.resolve({
          ok: true,
          json: () =>
            Promise.resolve([
              { id: 1, name: 'Tower', frequency_hz: 118200000, modulation: 'AM', squelch_threshold: -42 },
            ]),
        });
      }
      if (url.includes('/api/recordings/active-dates')) {
        return Promise.resolve({
          ok: true,
          json: () => Promise.resolve(['2026-10-15']),
        });
      }
      if (url.includes('/api/recordings/timeline')) {
        return Promise.resolve({
          ok: true,
          json: () => Promise.resolve([]),
        });
      }
      if (url.includes('/api/recordings')) {
        return Promise.resolve({
          ok: true,
          json: () => Promise.resolve([]),
        });
      }
      if (url.includes('/api/system/stats')) {
        return Promise.resolve({
          ok: true,
          json: () =>
            Promise.resolve({
              hardware_connected: true,
              cpu_percent: 12,
              memory: { percent: 34 },
              storage: { used_gb: 15.0, total_gb: 100.0 },
            }),
        });
      }
      if (url.includes('/api/system/time')) {
        return Promise.resolve({
          ok: true,
          json: () =>
            Promise.resolve({
              server_time_formatted: '2026-10-15 14:00:00',
              tz_abbreviation: 'WIB',
              server_time_iso: '2026-10-15T14:00:00',
            }),
        });
      }
      return Promise.resolve({
        ok: true,
        json: () => Promise.resolve({}),
      });
    }) as any;
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  test('renders unified 3-column layout with RF waterfall monitor and no mobile navigation tabs', async () => {
    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <DashboardLayout />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    // Mobile Navigation Bar must NOT be present
    expect(screen.queryByRole('navigation', { name: /mobile navigation/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /timeline tab/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /history tab/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /radio tab/i })).not.toBeInTheDocument();

    // All 3 main sections + RF Waterfall must be simultaneously rendered
    expect(screen.getByText(/active sub-channels/i)).toBeInTheDocument();
    expect(screen.getByText(/RF WATERFALL/i)).toBeInTheDocument();
    expect(screen.getByTestId('waterfall-canvas')).toBeInTheDocument();
    expect(screen.getByTestId('timeline-canvas')).toBeInTheDocument();
    expect(screen.getByText(/call log history/i)).toBeInTheDocument();
  });

  test('applies compact timeline density and 12-hour time format from UI settings', async () => {
    localStorage.setItem(
      'sdr_ui_settings_v1',
      JSON.stringify({
        timelineDensity: 'compact',
        timeFormat: '12h',
        showSeconds: true,
      })
    );

    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <DashboardLayout />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    const timelineContainer = screen.getByTestId('timeline-scrubber-container');
    expect(timelineContainer).toHaveClass('max-h-[130px]');

    await waitFor(() => {
      expect(screen.getByText(/02:00:00 PM/i)).toBeInTheDocument();
    });
  });
});
