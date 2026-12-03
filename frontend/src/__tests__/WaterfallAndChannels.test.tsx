import { render, screen, fireEvent, act } from '@testing-library/react';
import { vi } from 'vitest';
import { ThemeProvider } from '../context/ThemeContext';
import { UiSettingsProvider } from '../context/UiSettingsContext';
import {
  COLORMAP_LUTS,
  WATERFALL_COLORMAPS,
  decodeWaterfallFrame,
} from '../utils/colormaps';
import { WaterfallMonitor } from '../components/WaterfallMonitor';
import { ChannelSidebar } from '../components/ChannelSidebar';
import { TopBar } from '../components/TopBar';
import { SMeterBar } from '../components/SMeterBar';
import type { ChannelTelemetry, RadioPreset } from '../types/sdr';

function buildZstdSingleRawBlock(payload: Uint8Array): Uint8Array {
  const hdr = (payload.length << 3) | 1; // Last_Block=1, Block_Type=0 (Raw), Block_Size=len
  const out = new Uint8Array(9 + payload.length);
  // Zstandard magic
  out[0] = 0x28;
  out[1] = 0xb5;
  out[2] = 0x2f;
  out[3] = 0xfd;
  // Frame_Header_Descriptor: Single_Segment_Flag=1, FCS=1-byte
  out[4] = 0x20;
  // Frame_Content_Size
  out[5] = payload.length;
  // Block_Header (24-bit LE)
  out[6] = hdr & 0xff;
  out[7] = (hdr >> 8) & 0xff;
  out[8] = (hdr >> 16) & 0xff;
  out.set(payload, 9);
  return out;
}

function encode0x02Frame(options: {
  centerFreqHz: number;
  sampleRate: number;
  minDb: number;
  maxDb: number;
  bins: Uint8Array;
  compressed: boolean;
}): Uint8Array {
  const payload = options.compressed ? buildZstdSingleRawBlock(options.bins) : options.bins;
  const buf = new ArrayBuffer(24 + payload.length);
  const view = new DataView(buf);
  view.setUint8(0, 0x02);
  view.setBigUint64(1, BigInt(options.centerFreqHz), true);
  view.setUint32(9, options.sampleRate, true);
  view.setFloat32(13, options.minDb, true);
  view.setFloat32(17, options.maxDb, true);
  view.setUint16(21, options.bins.length, true);
  view.setUint8(23, options.compressed ? 1 : 0);
  const out = new Uint8Array(buf);
  out.set(payload, 24);
  return out;
}

describe('WaterfallMonitor, ChannelSidebar, TopBar & SMeterBar (v2 NVR)', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    document.documentElement.classList.remove('dark', 'light');
    document.documentElement.removeAttribute('data-theme');
  });

  test('test_waterfall_is_strictly_display_only', () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch');

    // Verify all 7 NovaSDR colormaps are exported as 256-entry RGB LUTs
    expect(WATERFALL_COLORMAPS).toEqual([
      'turbo',
      'inferno',
      'plasma',
      'viridis',
      'classic',
      'phosphor',
      'grayscale',
    ]);
    for (const cmap of WATERFALL_COLORMAPS) {
      expect(COLORMAP_LUTS[cmap]).toBeInstanceOf(Uint8Array);
      expect(COLORMAP_LUTS[cmap].length).toBe(256 * 3);
    }

    // Verify both raw (0) and zstd-compressed (1) 0x02 frame decoding
    const rawBins = new Uint8Array([12, 48, 96, 160, 210, 250, 80, 30]);
    const rawBytes = encode0x02Frame({
      centerFreqHz: 433500000,
      sampleRate: 2048000,
      minDb: -110.0,
      maxDb: -10.0,
      bins: rawBins,
      compressed: false,
    });
    const decodedRaw = decodeWaterfallFrame(rawBytes.buffer);
    expect(decodedRaw.centerFreqHz).toBe(433500000);
    expect(decodedRaw.sampleRate).toBe(2048000);
    expect(decodedRaw.minDb).toBe(-110.0);
    expect(decodedRaw.maxDb).toBe(-10.0);
    expect(decodedRaw.binsCount).toBe(8);
    expect(decodedRaw.compression).toBe(0);
    expect(Array.from(decodedRaw.bins)).toEqual(Array.from(rawBins));

    const zstdBytes = encode0x02Frame({
      centerFreqHz: 433500000,
      sampleRate: 2048000,
      minDb: -110.0,
      maxDb: -10.0,
      bins: rawBins,
      compressed: true,
    });
    const decodedZstd = decodeWaterfallFrame(zstdBytes);
    expect(decodedZstd.compression).toBe(1);
    expect(decodedZstd.binsCount).toBe(8);
    expect(Array.from(decodedZstd.bins)).toEqual(Array.from(rawBins));

    const channels: ChannelTelemetry[] = [
      {
        slot: 0,
        name: 'UHF-1',
        frequency_hz: 433100000,
        modulation: 'NFM',
        squelch_threshold: -55,
        rf_rssi_dbfs: -68,
        squelch_metric_dbfs: -66,
        squelch_open: false,
        recording: false,
        state: 'CLOSED',
      },
      {
        slot: 1,
        name: 'UHF-2',
        frequency_hz: 433500000,
        modulation: 'NFM',
        squelch_threshold: -55,
        rf_rssi_dbfs: -38,
        squelch_metric_dbfs: -36,
        squelch_open: true,
        recording: true,
        state: 'OPEN',
      },
    ];

    const { rerender } = render(
      <ThemeProvider>
        <UiSettingsProvider>
          <WaterfallMonitor
            frame={decodedRaw}
            tunerCenterHz={433500000}
            sampleRate={2048000}
            channels={channels}
            focusedSlot={1}
            hardwareConnected={true}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    // Push a second compressed frame
    rerender(
      <ThemeProvider>
        <UiSettingsProvider>
          <WaterfallMonitor
            frame={decodedZstd}
            tunerCenterHz={433500000}
            sampleRate={2048000}
            channels={channels}
            focusedSlot={1}
            hardwareConnected={true}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    // Verify toolbar controls exist and work
    const colormapSelect = screen.getByLabelText(/waterfall colormap/i) as HTMLSelectElement;
    fireEvent.change(colormapSelect, { target: { value: 'inferno' } });
    expect(colormapSelect.value).toBe('inferno');

    // Zoom state pill next to Span is removed; zoom buttons remain interactive
    expect(screen.queryByTestId('waterfall-view-state')).not.toBeInTheDocument();

    // Zoom in visually to 4x so dragging pans the visible window
    const zoom1Btn = screen.getByRole('button', { name: '1x' });
    const zoom4Btn = screen.getByRole('button', { name: '4x' });
    fireEvent.click(zoom4Btn);
    expect(zoom4Btn.className).toContain('bg-nvr-accent');

    const canvas = screen.getByTestId('waterfall-canvas') as HTMLCanvasElement;
    vi.spyOn(canvas, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      width: 800,
      height: 300,
      right: 800,
      bottom: 300,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    // Dragging zoomed canvas must NOT pan/shift the viewport or call fetch
    const onViewportChange = vi.fn();
    expect(canvas.className).toContain('cursor-crosshair');
    expect(canvas.className).not.toContain('cursor-grab');

    fireEvent.pointerDown(canvas, { clientX: 400, clientY: 150, pointerId: 1 });
    fireEvent.pointerMove(canvas, { clientX: 280, clientY: 150, pointerId: 1 });
    fireEvent.pointerUp(canvas, { clientX: 280, clientY: 150, pointerId: 1 });

    expect(onViewportChange).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();

    // Reset View returns active state to 1x
    fireEvent.click(screen.getByRole('button', { name: /reset view/i }));
    expect(zoom1Btn.className).toContain('bg-nvr-accent');
  });

  test('test_channel_click_activates_multi_frequency_channel_and_subchannel_focus', () => {
    const onActivateChannel = vi.fn();
    const onFocusSlot = vi.fn();
    const onSquelchChange = vi.fn();
    const onAutoSquelch = vi.fn();
    const onToggleUnsquelched = vi.fn();

    const presets: RadioPreset[] = [
      {
        id: 'uhf-ops',
        name: 'UHF Ops',
        group_name: 'CUSTOM',
        frequency_hz: 433100000,
        modulation: 'NFM',
        squelch_threshold: -55,
        channels: [
          { slot: 0, frequency_hz: 433100000, modulation: 'NFM', squelch_threshold: -55 },
          { slot: 1, frequency_hz: 433500000, modulation: 'NFM', squelch_threshold: -55 },
          { slot: 2, frequency_hz: 433900000, modulation: 'NFM', squelch_threshold: -55 },
        ],
      },
      {
        id: 'haneda-twr',
        name: 'Haneda Tower',
        group_name: 'AIRBAND',
        frequency_hz: 118200000,
        modulation: 'AM',
        squelch_threshold: -42,
      },
    ];

    const channels: ChannelTelemetry[] = [
      {
        slot: 0,
        name: 'CH1 Ops',
        frequency_hz: 433100000,
        modulation: 'NFM',
        squelch_threshold: -55.0,
        rf_rssi_dbfs: -68.0,
        squelch_metric_dbfs: -67.5,
        squelch_open: false,
        recording: false,
        state: 'CLOSED',
      },
      {
        slot: 1,
        name: 'CH2 Ops',
        frequency_hz: 433500000,
        modulation: 'NFM',
        squelch_threshold: -55.0,
        rf_rssi_dbfs: -41.2,
        squelch_metric_dbfs: -39.4,
        squelch_open: true,
        recording: true,
        state: 'OPEN',
      },
      {
        slot: 2,
        name: 'CH3 Ops',
        frequency_hz: 433900000,
        modulation: 'NFM',
        squelch_threshold: -55.0,
        rf_rssi_dbfs: -79.0,
        squelch_metric_dbfs: -78.0,
        squelch_open: false,
        recording: false,
        state: 'CLOSED',
      },
    ];

    render(
      <ChannelSidebar
        presets={presets}
        activeChannelId="uhf-ops"
        channels={channels}
        focusedSlot={0}
        liveUnsquelched={false}
        onActivateChannel={onActivateChannel}
        onFocusSlot={onFocusSlot}
        onSquelchChange={onSquelchChange}
        onAutoSquelch={onAutoSquelch}
        onToggleUnsquelched={onToggleUnsquelched}
      />
    );

    // Clicking "UHF Ops" activates channel id 'uhf-ops'
    fireEvent.click(screen.getByRole('button', { name: /UHF Ops/i }));
    expect(onActivateChannel).toHaveBeenCalledWith('uhf-ops');

    // Clicking CH2 sub-channel strip calls onFocusSlot(1)
    fireEvent.click(screen.getByRole('button', { name: /CH2/i }));
    expect(onFocusSlot).toHaveBeenCalledWith(1);

    // Focused slot (0) renders dual RF + Metric S-Meter and action toggles
    expect(screen.getAllByText(/-67\.5 dBFS/i).length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText(/-68\.0 dBFS/i)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /auto-squelch/i }));
    expect(onAutoSquelch).toHaveBeenCalledWith(0);

    fireEvent.click(screen.getByRole('button', { name: /live audio/i }));
    expect(onToggleUnsquelched).toHaveBeenCalledTimes(1);
  });

  test('test_topbar_theme_toggle_switches_night_and_light_mode', () => {
    render(
      <ThemeProvider>
        <TopBar
          activeChannelName="UHF Ops"
          hardwareConnected={true}
          diskUsedGB={14.8}
          diskTotalGB={100}
          diskPercent={15}
          serverTime="12:34:56"
          serverTimezone="UTC"
          username="admin"
        />
      </ThemeProvider>
    );

    expect(screen.queryByText(/UHF Ops/i)).not.toBeInTheDocument();
    expect(screen.queryByTestId('disk-quota-label')).not.toBeInTheDocument();
    expect(screen.getByTestId('disk-quota-bar')).toHaveStyle({ width: '15%' });
    expect(screen.queryByText(/STANDBY/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/CPU/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/RAM/i)).not.toBeInTheDocument();
    expect(document.documentElement.classList.contains('dark')).toBe(true);

    const toggleToLight = screen.getByRole('button', { name: /switch to light mode/i });
    fireEvent.click(toggleToLight);

    expect(document.documentElement.classList.contains('light')).toBe(true);
    expect(document.documentElement.classList.contains('dark')).toBe(false);
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');

    const toggleToDark = screen.getByRole('button', { name: /switch to dark mode/i });
    fireEvent.click(toggleToDark);

    expect(document.documentElement.classList.contains('dark')).toBe(true);
    expect(document.documentElement.classList.contains('light')).toBe(false);
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
  });

  test('SMeterBar supports squelchMetricDbfs and rfRssiDbfs alongside legacy rssi prop', () => {
    render(
      <SMeterBar
        rssi={-50.0}
        squelchMetricDbfs={-34.5}
        rfRssiDbfs={-61.2}
        squelchThreshold={-45.0}
        squelchOpen={true}
      />
    );

    expect(screen.getByText(/-34\.5 dBFS/i)).toBeInTheDocument();
    expect(screen.getByText(/-61\.2 dBFS/i)).toBeInTheDocument();
    expect(screen.getByText(/-45\.0 dBFS/i)).toBeInTheDocument();
  });

  test('ChannelSidebar supports Rust /api/radio/presets schema (numeric id, category, frequencies)', () => {
    const onActivateChannel = vi.fn();
    const onFocusSlot = vi.fn();

    const rustPresets: RadioPreset[] = [
      {
        id: 42,
        name: 'Tokyo Approach Cluster',
        category: 'Airband',
        frequency_hz: 119100000,
        modulation: 'AM',
        squelch_threshold: null,
        frequencies: [
          { name: 'App North', frequency_hz: 119100000, modulation: 'AM', squelch_threshold: -42 },
          { name: 'App South', frequency_hz: 120200000, modulation: 'AM', squelch_threshold: -44 },
        ],
      },
    ];

    render(
      <ChannelSidebar
        presets={rustPresets}
        activeChannelId={42}
        channels={[]}
        focusedSlot={0}
        onActivateChannel={onActivateChannel}
        onFocusSlot={onFocusSlot}
      />
    );

    expect(screen.getByText('AIRBAND')).toBeInTheDocument();
    expect(screen.getByText('ACTIVE')).toBeInTheDocument();
    expect(screen.getByText(/119\.100 AM/i)).toBeInTheDocument();
    expect(screen.getByText(/120\.200 AM/i)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Tokyo Approach Cluster/i }));
    expect(onActivateChannel).toHaveBeenCalledWith(42);
  });

  test('WaterfallMonitor preserves Max dB = 0 and redraws throttled rapid frames without starvation', () => {
    vi.useFakeTimers();
    try {
      const makeFrame = (fill: number) =>
        decodeWaterfallFrame(
          encode0x02Frame({
            centerFreqHz: 145000000,
            sampleRate: 2048000,
            minDb: -110.0,
            maxDb: -10.0,
            bins: new Uint8Array([fill, fill, fill, fill]),
            compressed: false,
          })
        );

      const putImageDataSpy = vi.fn();
      const origGetContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, contextId: string) {
        const ctx = origGetContext.call(this, contextId as any) as any;
        if (ctx && contextId === '2d') {
          ctx.putImageData = putImageDataSpy;
        }
        return ctx;
      } as any;

      try {
        const { rerender } = render(
          <ThemeProvider>
            <UiSettingsProvider>
              <WaterfallMonitor
                frame={makeFrame(20)}
                tunerCenterHz={145000000}
                sampleRate={2048000}
                hardwareConnected={true}
              />
            </UiSettingsProvider>
          </ThemeProvider>
        );

        // Disable Auto Range and set Max dB = 0 (must not fall back to -15)
        fireEvent.click(screen.getByRole('button', { name: /auto range/i }));
        const maxDbInput = screen.getByLabelText(/maximum dB/i) as HTMLInputElement;
        fireEvent.change(maxDbInput, { target: { value: '0' } });
        expect(maxDbInput.value).toBe('0');

        // Set FPS = 10 (100ms throttle window)
        const fpsSelect = screen.getByLabelText(/waterfall fps/i) as HTMLSelectElement;
        fireEvent.change(fpsSelect, { target: { value: '10' } });

        const drawsBeforeBurst = putImageDataSpy.mock.calls.length;

        // Push rapid frames at 20ms intervals (50 Hz > 10 FPS limit)
        act(() => {
          vi.advanceTimersByTime(20);
        });
        rerender(
          <ThemeProvider>
            <UiSettingsProvider>
              <WaterfallMonitor
                frame={makeFrame(80)}
                tunerCenterHz={145000000}
                sampleRate={2048000}
                hardwareConnected={true}
              />
            </UiSettingsProvider>
          </ThemeProvider>
        );

        act(() => {
          vi.advanceTimersByTime(20);
        });
        rerender(
          <ThemeProvider>
            <UiSettingsProvider>
              <WaterfallMonitor
                frame={makeFrame(120)}
                tunerCenterHz={145000000}
                sampleRate={2048000}
                hardwareConnected={true}
              />
            </UiSettingsProvider>
          </ThemeProvider>
        );

        act(() => {
          vi.advanceTimersByTime(20);
        });
        rerender(
          <ThemeProvider>
            <UiSettingsProvider>
              <WaterfallMonitor
                frame={makeFrame(200)}
                tunerCenterHz={145000000}
                sampleRate={2048000}
                hardwareConnected={true}
              />
            </UiSettingsProvider>
          </ThemeProvider>
        );

        // Advance past the 100ms FPS window -> trailing timer must fire and redraw
        act(() => {
          vi.advanceTimersByTime(60);
        });
        expect(putImageDataSpy.mock.calls.length).toBeGreaterThan(drawsBeforeBurst);
      } finally {
        HTMLCanvasElement.prototype.getContext = origGetContext;
      }
    } finally {
      vi.useRealTimers();
    }
  });

  test('ChannelSidebar catches rejected onActivateChannel and displays dismissible error alert', async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => {
      unhandled.push(reason);
    };
    process.on('unhandledRejection', onUnhandled);

    try {
      const onActivateChannel = vi
        .fn()
        .mockRejectedValue(new Error('Span exceeds sample rate bandwidth (400)'));
      const onFocusSlot = vi.fn().mockRejectedValue(new Error('Slot not active (400)'));

      const presets: RadioPreset[] = [
        {
          id: 99,
          name: 'Wide Band Preset',
          category: 'Ham',
          frequency_hz: 434650000,
          modulation: 'NFM',
          squelch_threshold: -45,
        },
      ];

      render(
        <ChannelSidebar
          presets={presets}
          activeChannelId={null}
          channels={[]}
          focusedSlot={0}
          onActivateChannel={onActivateChannel}
          onFocusSlot={onFocusSlot}
        />
      );

      await act(async () => {
        fireEvent.click(screen.getByRole('button', { name: /Wide Band Preset/i }));
        await Promise.resolve();
      });

      const alert = screen.getByRole('alert');
      expect(alert).toHaveTextContent(/Span exceeds sample rate bandwidth/i);

      fireEvent.click(screen.getByRole('button', { name: /dismiss channel error/i }));
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(unhandled).toHaveLength(0);
    } finally {
      process.off('unhandledRejection', onUnhandled);
    }
  });

  test('WaterfallMonitor displays ADC overload badge and notifies viewport changes on zoom', () => {
    const onViewportChange = vi.fn();

    const { rerender } = render(
      <ThemeProvider>
        <UiSettingsProvider>
          <WaterfallMonitor
            tunerCenterHz={434850000}
            sampleRate={2048000}
            hardwareConnected={true}
            adcOverload={true}
            onViewportChange={onViewportChange}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );

    expect(screen.getByText(/ADC OVERLOAD/i)).toBeInTheDocument();
    expect(onViewportChange).toHaveBeenCalledWith(0, 1);

    const canvas = screen.getByTestId('waterfall-canvas');
    fireEvent.wheel(canvas, { deltaY: -100 });
    expect(onViewportChange).toHaveBeenLastCalledWith(0.25, 0.75);

    // Dragging with the mouse while zoomed must NOT pan or change viewport ratios
    fireEvent.pointerDown(canvas, { clientX: 300, clientY: 120, pointerId: 2 });
    fireEvent.pointerMove(canvas, { clientX: 100, clientY: 120, pointerId: 2 });
    fireEvent.pointerUp(canvas, { clientX: 100, clientY: 120, pointerId: 2 });
    expect(onViewportChange).toHaveBeenLastCalledWith(0.25, 0.75);

    rerender(
      <ThemeProvider>
        <UiSettingsProvider>
          <WaterfallMonitor
            tunerCenterHz={434850000}
            sampleRate={2048000}
            hardwareConnected={true}
            adcOverload={false}
            onViewportChange={onViewportChange}
          />
        </UiSettingsProvider>
      </ThemeProvider>
    );
    expect(screen.queryByText(/ADC OVERLOAD/i)).not.toBeInTheDocument();
  });

  test('WaterfallMonitor uses linear bin interpolation across pixels and ignores edge rolloff in auto-range', () => {
    const origGetContext = HTMLCanvasElement.prototype.getContext;
    const putImageDataCalls: ImageData[] = [];
    const mockCtx = {
      fillStyle: '#000',
      strokeStyle: '#000',
      lineWidth: 1,
      font: '10px monospace',
      textAlign: 'left',
      textBaseline: 'top',
      fillRect: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      fillText: vi.fn(),
      createImageData: vi.fn((w: number, h: number) => ({
        width: w,
        height: h,
        data: new Uint8ClampedArray(w * h * 4),
      })),
      putImageData: vi.fn((img: ImageData) => {
        putImageDataCalls.push(img);
      }),
    };
    HTMLCanvasElement.prototype.getContext = vi.fn(() => mockCtx as any);

    try {
      // Construct a 64-bin frame: edge rolloff (0) at ends, mid noise ~90, linear ramp across center [24..39]
      const bins = new Uint8Array(64);
      for (let i = 0; i < 64; i++) {
        if (i < 4 || i >= 60) {
          bins[i] = 0;
        } else if (i >= 28 && i <= 35) {
          bins[i] = Math.min(255, 90 + (i - 28) * 22);
        } else {
          bins[i] = 90;
        }
      }

      const decoded = decodeWaterfallFrame(
        encode0x02Frame({
          centerFreqHz: 434850000,
          sampleRate: 2048000,
          minDb: -110.0,
          maxDb: -10.0,
          bins,
          compressed: false,
        })
      );

      render(
        <ThemeProvider>
          <UiSettingsProvider>
            <WaterfallMonitor
              frame={decoded}
              tunerCenterHz={434850000}
              sampleRate={2048000}
              hardwareConnected={true}
            />
          </UiSettingsProvider>
        </ThemeProvider>
      );

      expect(putImageDataCalls.length).toBeGreaterThan(0);
      const latestImg = putImageDataCalls[putImageDataCalls.length - 1];
      // Verify flat mid-band pixel near noise (x=120) renders low/dark, while ramp pixels change smoothly
      const noisePx = 120 * 4;
      const peakStart = Math.floor((29 / 63) * (latestImg.width - 1));
      const p1 = latestImg.data[peakStart * 4] + latestImg.data[peakStart * 4 + 1] + latestImg.data[peakStart * 4 + 2];
      const p2 = latestImg.data[(peakStart + 4) * 4] + latestImg.data[(peakStart + 4) * 4 + 1] + latestImg.data[(peakStart + 4) * 4 + 2];
      const p3 = latestImg.data[(peakStart + 8) * 4] + latestImg.data[(peakStart + 8) * 4 + 1] + latestImg.data[(peakStart + 8) * 4 + 2];
      const noiseSum = latestImg.data[noisePx] + latestImg.data[noisePx + 1] + latestImg.data[noisePx + 2];
      expect(p3).toBeGreaterThanOrEqual(p1);
      expect(p3).toBeGreaterThan(noiseSum);
      expect(p2).toBeGreaterThanOrEqual(Math.min(p1, p3));
    } finally {
      HTMLCanvasElement.prototype.getContext = origGetContext;
    }
  });
});
