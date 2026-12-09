import { render, screen, fireEvent, act, waitFor } from '@testing-library/react';
import { vi } from 'vitest';
import { ThemeProvider } from '../context/ThemeContext';
import { UiSettingsProvider } from '../context/UiSettingsContext';
import { SettingsModal } from '../components/SettingsModal';
import { DashboardLayout } from '../components/DashboardLayout';

const mockPlayTaggedPcmFrame = vi.fn();
const mockPlayTaggedUlawFrame = vi.fn();

vi.mock('../context/AuthContext', () => ({
  useAuth: () => ({
    user: { id: 1, username: 'admin' },
    token: 'test-jwt-token',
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
    playTaggedPcmFrame = mockPlayTaggedPcmFrame;
    playTaggedUlawFrame = mockPlayTaggedUlawFrame;
    getAnalyser = vi.fn().mockReturnValue(null);
  },
}));

function build0x02Frame(centerFreqHz: number, sampleRate: number, bins: Uint8Array): Uint8Array {
  const buf = new ArrayBuffer(24 + bins.length);
  const view = new DataView(buf);
  view.setUint8(0, 0x02);
  view.setBigUint64(1, BigInt(centerFreqHz), true);
  view.setUint32(9, sampleRate, true);
  view.setFloat32(13, -110.0, true);
  view.setFloat32(17, -10.0, true);
  view.setUint16(21, bins.length, true);
  view.setUint8(23, 0);
  const out = new Uint8Array(buf);
  out.set(bins, 24);
  return out;
}

function build0x01PcmFrame(slot: number, samples: number[]): Uint8Array {
  const buf = new ArrayBuffer(2 + samples.length * 2);
  const view = new DataView(buf);
  view.setUint8(0, 0x01);
  view.setUint8(1, slot);
  samples.forEach((s, i) => view.setInt16(2 + i * 2, s, true));
  return new Uint8Array(buf);
}

function build0x03UlawFrame(slot: number, ulaw: number[]): Uint8Array {
  return new Uint8Array([0x03, slot, ...ulaw]);
}

describe('Task 10: 7-Tab SettingsModal & Single-Screen DashboardLayout', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    document.documentElement.classList.remove('dark', 'light');
    document.documentElement.removeAttribute('data-theme');
    mockPlayTaggedPcmFrame.mockClear();
    mockPlayTaggedUlawFrame.mockClear();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  test('test_settings_modal_has_all_7_tabs_and_validates_3_freq_channel', async () => {
    const onSavePreset = vi.fn();

    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = String(input);
      if (url === '/api/radio/devices') {
        return new Response(
          JSON.stringify([{ index: 0, name: 'RTL2838UHIDIR #0', available: true }]),
          { status: 200 }
        );
      }
      if (url === '/api/system/time') {
        return new Response(
          JSON.stringify({
            timezone: 'UTC',
            configured_timezone: 'auto',
            tz_abbreviation: 'UTC',
            server_time_formatted: '2026-12-02 12:00:00',
            utc_offset_str: 'UTC+00:00',
            supported_timezones: ['auto', 'UTC'],
          }),
          { status: 200 }
        );
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <SettingsModal
            isOpen={true}
            initialTab="dongle"
            onClose={vi.fn()}
            onSaveDongle={vi.fn()}
            onSaveStorage={vi.fn()}
            onChangePassword={vi.fn()}
            presets={[]}
            onSavePreset={onSavePreset}
            initialDongleConfig={{
              device_index: 0,
              ppm_offset: 0,
              rf_gain: 38.6,
              gain_mode: 'manual',
              bias_tee: 0,
              direct_sampling: 0,
              sample_rate: 2048000,
              pre_roll_ms: 500,
              hang_time_ms: 800,
            }}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    // All 7 tabs exist; Logs tab must NOT exist
    expect(screen.getByRole('tab', { name: /^dongle$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^channels$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^waterfall$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^recording$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^storage$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^password$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^interface$/i })).toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: /logs/i })).toBeNull();

    // Verify Waterfall tab renders NovaSDR waterfall controls
    fireEvent.click(screen.getByRole('tab', { name: /^waterfall$/i }));
    expect(screen.getByLabelText(/fft size/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/waterfall width/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/compression/i)).toBeInTheDocument();

    // Switch to Channels tab and create a 3-frequency channel (434.650 / 434.750 / 434.850 MHz)
    fireEvent.click(screen.getByRole('tab', { name: /^channels$/i }));
    fireEvent.click(screen.getByRole('button', { name: /add new channel/i }));

    fireEvent.change(screen.getByPlaceholderText(/e\.g\. tower 1/i), {
      target: { value: 'UHF Trio' },
    });
    fireEvent.change(screen.getByLabelText(/category/i), {
      target: { value: 'Ham' },
    });

    // Add 2 more sub-frequency rows (total 3)
    fireEvent.click(screen.getByRole('button', { name: /add frequency/i }));
    fireEvent.click(screen.getByRole('button', { name: /add frequency/i }));

    const freqInputs = screen.getAllByLabelText(/sub-channel frequency/i);
    expect(freqInputs).toHaveLength(3);
    // A channel has exactly one shared mode and one shared SQL, even with 3 frequencies.
    expect(screen.getAllByLabelText(/channel mode/i)).toHaveLength(1);
    expect(screen.getAllByLabelText(/channel squelch/i)).toHaveLength(1);
    expect(screen.queryByLabelText(/sub-channel modulation/i)).not.toBeInTheDocument();

    fireEvent.change(freqInputs[0], { target: { value: '434.650' } });
    fireEvent.change(freqInputs[1], { target: { value: '434.750' } });
    fireEvent.change(freqInputs[2], { target: { value: '434.850' } });

    const modSelect = screen.getByLabelText(/channel mode/i);
    fireEvent.change(modSelect, { target: { value: 'NFM' } });

    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    const saveBtn = screen.getByRole('button', { name: /save channel/i });
    expect(saveBtn).not.toBeDisabled();
    await act(async () => {
      fireEvent.click(saveBtn);
    });

    expect(onSavePreset).toHaveBeenCalledTimes(1);
    expect(onSavePreset).toHaveBeenCalledWith(
      expect.objectContaining({
        name: 'UHF Trio',
        category: 'Ham',
        frequency_hz: 434650000,
        modulation: 'NFM',
        frequencies: [
          expect.objectContaining({ frequency_hz: 434650000, modulation: 'NFM' }),
          expect.objectContaining({ frequency_hz: 434750000, modulation: 'NFM' }),
          expect.objectContaining({ frequency_hz: 434850000, modulation: 'NFM' }),
        ],
      })
    );

    onSavePreset.mockClear();

    // Now test RTL-SDR bandwidth-span error for [118.200, 434.650] MHz
    fireEvent.click(screen.getByRole('button', { name: /add new channel/i }));
    fireEvent.change(screen.getByPlaceholderText(/e\.g\. tower 1/i), {
      target: { value: 'Invalid Wide Span' },
    });
    fireEvent.change(screen.getByLabelText(/category/i), {
      target: { value: 'General' },
    });
    fireEvent.click(screen.getByRole('button', { name: /add frequency/i }));

    const invalidFreqInputs = screen.getAllByLabelText(/sub-channel frequency/i);
    fireEvent.change(invalidFreqInputs[0], { target: { value: '118.200' } });
    fireEvent.change(invalidFreqInputs[1], { target: { value: '434.650' } });

    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent(/bandwidth|span/i);

    const blockedSaveBtn = screen.getByRole('button', { name: /save channel/i });
    expect(blockedSaveBtn).toBeDisabled();
    fireEvent.click(blockedSaveBtn);
    expect(onSavePreset).not.toHaveBeenCalled();
  });

  test('test_settings_interface_tab_switches_night_and_light_mode', () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify({}), { status: 200 }));

    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <SettingsModal
            isOpen={true}
            initialTab="interface"
            onClose={vi.fn()}
            onSaveDongle={vi.fn()}
            onSaveStorage={vi.fn()}
            onChangePassword={vi.fn()}
            presets={[]}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    expect(document.documentElement.classList.contains('dark')).toBe(true);

    const lightModeBtn = screen.getByRole('button', { name: /light mode/i });
    fireEvent.click(lightModeBtn);
    expect(document.documentElement.classList.contains('light')).toBe(true);
    expect(document.documentElement.classList.contains('dark')).toBe(false);

    const nightModeBtn = screen.getByRole('button', { name: /night mode/i });
    fireEvent.click(nightModeBtn);
    expect(document.documentElement.classList.contains('dark')).toBe(true);
    expect(document.documentElement.classList.contains('light')).toBe(false);
  });

  test('test_dashboard_renders_single_screen_control_room_and_handles_ws_binary', async () => {
    const sentWsMessages: string[] = [];
    const tuneRequests: Array<Record<string, unknown>> = [];
    let activeSocket: any = null;

    class MockWebSocket {
      static OPEN = 1;
      static CLOSED = 3;
      readyState = 1;
      binaryType = 'blob';
      onopen: (() => void) | null = null;
      onmessage: ((ev: { data: any }) => void) | null = null;
      onerror: (() => void) | null = null;
      onclose: (() => void) | null = null;
      send = vi.fn((msg: string) => {
        sentWsMessages.push(msg);
      });
      close = vi.fn();

      constructor(_url: string) {
        activeSocket = this;
      }
    }

    vi.stubGlobal('WebSocket', MockWebSocket as any);

    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      if (url.includes('/api/radio/tune')) {
        tuneRequests.push(JSON.parse(String(init?.body ?? '{}')));
        return new Response(JSON.stringify({}), { status: 200 });
      }
      if (url.includes('/api/radio/status')) {
        return new Response(
          JSON.stringify({
            frequency_hz: 434650000,
            modulation: 'NFM',
            squelch_threshold: -45,
            rf_gain: 38.6,
            ppm_offset: 0,
            sample_rate: 2048000,
            hardware_connected: true,
            focused_slot: 0,
            active_channel_id: 7,
            active_channel_name: 'UHF Trio',
            tuner_center_hz: 434750000,
            channels: [
              {
                slot: 0,
                name: 'UHF-1',
                frequency_hz: 434650000,
                modulation: 'NFM',
                squelch_threshold: -45,
                rf_rssi_dbfs: -62,
                squelch_metric_dbfs: -60,
                squelch_open: false,
                recording: false,
                state: 'CLOSED',
              },
              {
                slot: 1,
                name: 'UHF-2',
                frequency_hz: 434750000,
                modulation: 'NFM',
                squelch_threshold: -45,
                rf_rssi_dbfs: -38,
                squelch_metric_dbfs: -36,
                squelch_open: true,
                recording: true,
                state: 'OPEN',
              },
            ],
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/radio/presets')) {
        return new Response(
          JSON.stringify([
            {
              id: 7,
              name: 'UHF Trio',
              category: 'Ham',
              frequency_hz: 434650000,
              modulation: 'NFM',
              squelch_threshold: -45,
              frequencies: [
                { slot: 0, name: 'UHF-1', frequency_hz: 434650000, modulation: 'NFM', squelch_threshold: -45 },
                { slot: 1, name: 'UHF-2', frequency_hz: 434750000, modulation: 'NFM', squelch_threshold: -45 },
              ],
            },
          ]),
          { status: 200 }
        );
      }
      if (url.includes('/api/system/stats')) {
        return new Response(
          JSON.stringify({
            hardware_connected: true,
            is_running: true,
            is_recording: false,
            cpu_percent: 22.5,
            memory: { percent: 48.0, used_bytes: 1024, total_bytes: 2048 },
            storage: { used_gb: 12.4, total_gb: 100.0, free_gb: 87.6, percent: 12.4 },
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/system/time')) {
        return new Response(
          JSON.stringify({
            server_time_formatted: '2026-12-02 15:30:00',
            tz_abbreviation: 'UTC',
            server_time_iso: '2026-12-02T15:30:00Z',
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/system/settings')) {
        return new Response(
          JSON.stringify({
            retention_days: 14,
            max_disk_usage_percent: 90,
            audio_format: 'opus',
            waterfall_fft_size: 16384,
            waterfall_size: 1024,
            waterfall_compression: 'zstd',
            waterfall_brightness_offset: 0,
            waterfall_colormap: 'turbo',
            waterfall_min_db: -105,
            waterfall_max_db: -15,
            waterfall_auto_range: 1,
            waterfall_fps: 20,
            waterfall_dc_spike_removal: 1,
            waterfall_dc_spike_width_hz: 4000,
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/recordings/active-dates')) {
        return new Response(JSON.stringify(['2026-12-02']), { status: 200 });
      }
      if (url.includes('/api/recordings/timeline')) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      if (url.includes('/api/recordings')) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <DashboardLayout />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    // No hidden mobile tab navigation
    expect(screen.queryByRole('navigation', { name: /mobile navigation/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /timeline tab/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /history tab/i })).not.toBeInTheDocument();

    // All 3 columns rendered simultaneously
    expect(screen.getByText(/active sub-channels/i)).toBeInTheDocument();
    expect(screen.getByText(/channel directory/i)).toBeInTheDocument();
    expect(screen.getByText(/rf waterfall/i)).toBeInTheDocument();
    expect(screen.getByTestId('waterfall-canvas')).toBeInTheDocument();
    expect(screen.getByTestId('timeline-canvas')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /play/i })).toBeInTheDocument();
    expect(screen.getByText(/call log history/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /calendar/i })).toBeInTheDocument();

    await waitFor(() => {
      expect(screen.queryByTestId('disk-quota-label')).not.toBeInTheDocument();
      expect(screen.getByTestId('disk-quota-bar')).toHaveStyle({ width: '12%' });
    });
    expect(screen.queryByText(/STANDBY/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/CPU 23%/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/RAM 48%/i)).not.toBeInTheDocument();

    // Trigger WebSocket open and verify auth + set_waterfall messages
    expect(activeSocket).not.toBeNull();
    act(() => {
      activeSocket.onopen?.();
    });
    expect(sentWsMessages.some((m) => m.includes('"type":"auth"') && m.includes('test-jwt-token'))).toBe(true);
    expect(sentWsMessages.some((m) => m.includes('"type":"set_waterfall"') && m.includes('true'))).toBe(true);

    // Push JSON TelemetryPayload over WebSocket with focused_slot = 1
    act(() => {
      activeSocket.onmessage?.({
        data: JSON.stringify({
          type: 'telemetry',
          active_channel_id: 7,
          active_channel_name: 'UHF Trio',
          tuner_center_hz: 434750000,
          sample_rate: 2048000,
          hardware_connected: true,
          focused_slot: 1,
          rf_rssi_dbfs: -38,
          squelch_metric_dbfs: -36,
          rssi_dbfs: -36,
          squelch_open: true,
          recording: true,
          state: 'OPEN',
          frequency_hz: 434750000,
          modulation: 'NFM',
          channels: [
            {
              slot: 0,
              name: 'UHF-1',
              frequency_hz: 434650000,
              modulation: 'NFM',
              squelch_threshold: -45,
              rf_rssi_dbfs: -62,
              squelch_metric_dbfs: -60,
              squelch_open: false,
              recording: false,
              state: 'CLOSED',
            },
            {
              slot: 1,
              name: 'UHF-2',
              frequency_hz: 434750000,
              modulation: 'NFM',
              squelch_threshold: -45,
              rf_rssi_dbfs: -38,
              squelch_metric_dbfs: -36,
              squelch_open: true,
              recording: true,
              state: 'OPEN',
            },
          ],
        }),
      });
    });

    expect(screen.getAllByText('REC').length).toBeGreaterThanOrEqual(1);

    // One channel-wide squelch slider updates every active frequency (slot 0 and 1).
    const barRectSpy = vi
      .spyOn(HTMLElement.prototype, 'getBoundingClientRect')
      .mockReturnValue({
        width: 100,
        height: 24,
        top: 0,
        left: 0,
        right: 100,
        bottom: 24,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      } as DOMRect);
    const squelchSlider = screen.getByRole('slider', { name: /squelch threshold/i });
    fireEvent.pointerDown(squelchSlider, { clientX: 50, pointerId: 7 });
    fireEvent.pointerUp(window, { clientX: 50, pointerId: 7 });
    await waitFor(() => {
      expect(tuneRequests).toHaveLength(2);
    });
    expect(tuneRequests).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ slot: 0, squelch_threshold: -50 }),
        expect.objectContaining({ slot: 1, squelch_threshold: -50 }),
      ])
    );
    barRectSpy.mockRestore();

    // Push binary 0x01 PCM frame, 0x03 μ-law frame, and 0x02 waterfall frame
    const pcmFrame = build0x01PcmFrame(1, [100, -100, 200, -200]);
    const ulawFrame = build0x03UlawFrame(1, [0xff, 0x7f, 0x00]);
    const wfFrame = build0x02Frame(434750000, 2048000, new Uint8Array([10, 40, 120, 220]));

    act(() => {
      activeSocket.onmessage?.({ data: pcmFrame.buffer });
      activeSocket.onmessage?.({ data: ulawFrame.buffer });
      activeSocket.onmessage?.({ data: wfFrame.buffer });
    });

    expect(mockPlayTaggedPcmFrame).toHaveBeenCalledWith(expect.any(Uint8Array), 1, 24000);
    expect(mockPlayTaggedUlawFrame).toHaveBeenCalledWith(expect.any(Uint8Array), 1, 8000);

    // Toggle Live Audio Unsquelch button -> sends set_unsquelched over WS
    fireEvent.click(screen.getByRole('button', { name: /live audio unsquelch/i }));
    expect(
      sentWsMessages.some((m) => m.includes('"type":"set_unsquelched"') && m.includes('true'))
    ).toBe(true);

    vi.unstubAllGlobals();
  });

  test('test_settings_modal_shows_inline_errors_on_failed_dongle_storage_and_preset_saves', async () => {
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = String(input);
      if (url === '/api/radio/devices') {
        return new Response(JSON.stringify([{ index: 0, name: 'RTL2838 #0', available: true }]), {
          status: 200,
        });
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    const onSaveDongle = vi.fn().mockRejectedValue(new Error('Invalid sample rate rejected (400)'));
    const onSaveStorage = vi.fn().mockRejectedValue(new Error('Database write failed (500)'));
    const onSavePreset = vi.fn().mockRejectedValue(new Error('Duplicate preset name (400)'));

    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <SettingsModal
            isOpen={true}
            initialTab="dongle"
            onClose={vi.fn()}
            onSaveDongle={onSaveDongle}
            onSaveStorage={onSaveStorage}
            onChangePassword={vi.fn()}
            presets={[]}
            onSavePreset={onSavePreset}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    // 1. Failed dongle save shows error banner, NOT false success
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /apply & reconfigure dongle/i }));
    });
    expect(screen.getByRole('alert')).toHaveTextContent(/invalid sample rate rejected/i);
    expect(screen.queryByText(/configuration saved and applied/i)).not.toBeInTheDocument();

    // 2. Failed storage save shows error banner, NOT false success
    fireEvent.click(screen.getByRole('tab', { name: /^storage$/i }));
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /save storage/i }));
    });
    expect(screen.getByRole('alert')).toHaveTextContent(/database write failed/i);
    expect(screen.queryByText(/storage settings saved/i)).not.toBeInTheDocument();

    // 3. Failed preset save keeps form open and displays error banner
    fireEvent.click(screen.getByRole('tab', { name: /^channels$/i }));
    fireEvent.click(screen.getByRole('button', { name: /add new channel/i }));
    fireEvent.change(screen.getByPlaceholderText(/e\.g\. tower 1/i), {
      target: { value: 'Tower Dup' },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /save channel/i }));
    });
    expect(screen.getByRole('alert')).toHaveTextContent(/duplicate preset name/i);
    expect(screen.getByText(/add channel preset/i)).toBeInTheDocument();
  });

  test('test_settings_preserves_zero_db_and_blocks_empty_nan_numeric_inputs', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify({}), { status: 200 }));
    const onSaveWaterfall = vi.fn().mockResolvedValue(undefined);
    const onSavePreset = vi.fn();

    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <SettingsModal
            isOpen={true}
            initialTab="waterfall"
            onClose={vi.fn()}
            onSaveDongle={vi.fn()}
            onSaveStorage={vi.fn()}
            onSaveWaterfall={onSaveWaterfall}
            onChangePassword={vi.fn()}
            presets={[]}
            onSavePreset={onSavePreset}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    const minDbInput = screen.getByLabelText(/min db floor/i) as HTMLInputElement;
    const maxDbInput = screen.getByLabelText(/max db ceiling/i) as HTMLInputElement;

    // Entering empty string produces NaN state and must NOT bypass validation
    fireEvent.change(maxDbInput, { target: { value: '' } });
    expect(maxDbInput.value).toBe('');
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /save waterfall settings/i }));
    });
    expect(onSaveWaterfall).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toHaveTextContent(/valid numbers/i);

    // Entering 0 for maxDb preserves 0 (not falsy fallback to -15)
    fireEvent.change(minDbInput, { target: { value: '-90' } });
    fireEvent.change(maxDbInput, { target: { value: '0' } });
    expect(maxDbInput.value).toBe('0');
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /save waterfall settings/i }));
    });
    expect(onSaveWaterfall).toHaveBeenCalledWith(
      expect.objectContaining({
        waterfall_min_db: -90,
        waterfall_max_db: 0,
      })
    );

    // DC spike removal is configurable and saved with the waterfall settings.
    expect(screen.getByLabelText(/remove dc spike/i)).toBeChecked();
    const dcWidthInput = screen.getByLabelText(/dc spike width/i) as HTMLInputElement;
    fireEvent.change(dcWidthInput, { target: { value: '6000' } });
    fireEvent.click(screen.getByLabelText(/remove dc spike/i));
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /save waterfall settings/i }));
    });
    expect(onSaveWaterfall).toHaveBeenLastCalledWith(
      expect.objectContaining({
        waterfall_dc_spike_removal: false,
        waterfall_dc_spike_width_hz: 6000,
      })
    );

    // Entering 0 for squelch_threshold in Channels tab preserves 0, empty blocks submit
    fireEvent.click(screen.getByRole('tab', { name: /^channels$/i }));
    fireEvent.click(screen.getByRole('button', { name: /add new channel/i }));
    fireEvent.change(screen.getByPlaceholderText(/e\.g\. tower 1/i), {
      target: { value: 'Zero Sql Test' },
    });

    const sqlInput = screen.getByLabelText(/channel squelch/i) as HTMLInputElement;
    fireEvent.change(sqlInput, { target: { value: '' } });
    expect(sqlInput.value).toBe('');
    expect(screen.getByRole('alert')).toHaveTextContent(/squelch threshold/i);
    expect(screen.getByRole('button', { name: /save channel/i })).toBeDisabled();

    fireEvent.change(sqlInput, { target: { value: '0' } });
    expect(sqlInput.value).toBe('0');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /save channel/i }));
    });
    expect(onSavePreset).toHaveBeenCalledWith(
      expect.objectContaining({
        name: 'Zero Sql Test',
        squelch_threshold: 0,
      })
    );
  });

  test('test_dashboard_surfaces_http_error_on_failed_dongle_and_storage_post', async () => {
    class MockWs {
      static OPEN = 1;
      readyState = 1;
      binaryType = 'blob';
      onopen: (() => void) | null = null;
      onmessage: ((ev: { data: any }) => void) | null = null;
      onerror: (() => void) | null = null;
      onclose: (() => void) | null = null;
      send = vi.fn();
      close = vi.fn();
    }
    vi.stubGlobal('WebSocket', MockWs as any);

    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      if (url === '/api/radio/dongle-config' && init?.method === 'POST') {
        return new Response(JSON.stringify({ detail: 'Dongle hardware busy' }), { status: 400 });
      }
      if (url === '/api/system/settings' && init?.method === 'POST') {
        return new Response(JSON.stringify({ detail: 'Disk settings invalid' }), { status: 500 });
      }
      if (url === '/api/radio/devices') {
        return new Response(JSON.stringify([{ index: 0, name: 'RTL2838 #0', available: true }]), {
          status: 200,
        });
      }
      if (url.includes('/api/radio/status')) {
        return new Response(
          JSON.stringify({
            frequency_hz: 118200000,
            modulation: 'AM',
            rf_gain: 38.6,
            ppm_offset: 0,
            sample_rate: 2048000,
            hardware_connected: true,
            channels: [],
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/system/stats')) {
        return new Response(
          JSON.stringify({
            hardware_connected: true,
            storage: { used_gb: 10, total_gb: 100 },
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/recordings') || url.includes('/api/radio/presets')) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    render(
      <ThemeProvider>
        <UiSettingsProvider>
          <DashboardLayout />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    fireEvent.click(screen.getByRole('button', { name: /open settings/i }));

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /apply & reconfigure dongle/i }));
    });
    expect(screen.getByRole('alert')).toHaveTextContent(/dongle hardware busy/i);
    expect(screen.queryByText(/configuration saved and applied/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('tab', { name: /^storage$/i }));
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /save storage/i }));
    });
    expect(screen.getByRole('alert')).toHaveTextContent(/disk settings invalid/i);
    expect(screen.queryByText(/storage settings saved/i)).not.toBeInTheDocument();

    vi.unstubAllGlobals();
  });

  test('test_dashboard_handles_failed_channel_activation_without_unhandled_rejection', async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => {
      unhandled.push(reason);
    };
    process.on('unhandledRejection', onUnhandled);

    class MockWs {
      static OPEN = 1;
      readyState = 1;
      binaryType = 'blob';
      onopen: (() => void) | null = null;
      onmessage: ((ev: { data: any }) => void) | null = null;
      onerror: (() => void) | null = null;
      onclose: (() => void) | null = null;
      send = vi.fn();
      close = vi.fn();
    }
    vi.stubGlobal('WebSocket', MockWs as any);

    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
      const url = String(input);
      if (url === '/api/radio/activate-channel/77' && init?.method === 'POST') {
        return new Response(
          JSON.stringify({ detail: 'Channel span exceeds RTL-SDR sample rate' }),
          { status: 400 }
        );
      }
      if (url === '/api/radio/presets') {
        return new Response(
          JSON.stringify([
            {
              id: 77,
              name: 'Broken Cluster',
              category: 'Airband',
              frequency_hz: 118200000,
              modulation: 'AM',
              squelch_threshold: -45,
            },
          ]),
          { status: 200 }
        );
      }
      if (url.includes('/api/radio/status')) {
        return new Response(
          JSON.stringify({
            frequency_hz: 118200000,
            modulation: 'AM',
            rf_gain: 38.6,
            ppm_offset: 0,
            sample_rate: 2048000,
            hardware_connected: true,
            channels: [],
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/system/stats')) {
        return new Response(
          JSON.stringify({
            hardware_connected: true,
            storage: { used_gb: 10, total_gb: 100 },
          }),
          { status: 200 }
        );
      }
      if (url.includes('/api/recordings')) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    try {
      render(
        <ThemeProvider>
          <UiSettingsProvider>
            <DashboardLayout />
          </UiSettingsProvider>
        </ThemeProvider>
      );

      const presetBtn = await screen.findByRole('button', { name: /Broken Cluster/i });
      await act(async () => {
        fireEvent.click(presetBtn);
        await Promise.resolve();
      });

      expect(screen.getByRole('alert')).toHaveTextContent(
        /Channel span exceeds RTL-SDR sample rate/i
      );

      fireEvent.click(screen.getByRole('button', { name: /dismiss channel error/i }));
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(unhandled).toHaveLength(0);
    } finally {
      process.off('unhandledRejection', onUnhandled);
      vi.unstubAllGlobals();
    }
  });

  test('test_settings_modal_stays_on_selected_tab_when_parent_rerenders', () => {
    const { rerender } = render(
      <ThemeProvider>
        <UiSettingsProvider>
          <SettingsModal
            isOpen={true}
            initialTab="dongle"
            onClose={vi.fn()}
            onSaveDongle={vi.fn()}
            onSaveStorage={vi.fn()}
            onChangePassword={vi.fn()}
            initialDongleConfig={{ rf_gain: 38.6, ppm_offset: 0, sample_rate: 2048000 }}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    const channelsTab = screen.getByRole('tab', { name: /^Channels$/i });
    fireEvent.click(channelsTab);
    expect(channelsTab).toHaveAttribute('aria-selected', 'true');

    // Simulate frequent parent telemetry re-render passing a fresh initialDongleConfig object
    rerender(
      <ThemeProvider>
        <UiSettingsProvider>
          <SettingsModal
            isOpen={true}
            initialTab="dongle"
            onClose={vi.fn()}
            onSaveDongle={vi.fn()}
            onSaveStorage={vi.fn()}
            onChangePassword={vi.fn()}
            initialDongleConfig={{ rf_gain: 38.6, ppm_offset: 0, sample_rate: 2048000 }}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    expect(screen.getByRole('tab', { name: /^Channels$/i })).toHaveAttribute(
      'aria-selected',
      'true'
    );
    expect(screen.getByRole('button', { name: /Add New Channel/i })).toBeInTheDocument();
  });
});
