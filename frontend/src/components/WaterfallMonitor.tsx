import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  RotateCcw,
  SlidersHorizontal,
  ZoomIn,
} from 'lucide-react';
import { useTheme } from '../context/ThemeContext';
import { useUiSettings, WaterfallColormap } from '../context/UiSettingsContext';
import type { ChannelTelemetry } from '../types/sdr';
import {
  WATERFALL_COLORMAPS,
  DecodedWaterfallFrame,
  applyWaterfallDisplayTransform,
  decodeWaterfallFrame,
  getColormapLut,
} from '../utils/colormaps';
import { formatFreqMHz } from '../utils/frequency';

export interface WaterfallMonitorProps {
  frame?: DecodedWaterfallFrame | null;
  rawFrame?: ArrayBufferLike | Uint8Array | null;
  tunerCenterHz?: number;
  sampleRate?: number;
  channels?: ChannelTelemetry[];
  focusedSlot?: number;
  hardwareConnected?: boolean;
  className?: string;
}

const MAX_HISTORY_ROWS = 240;
const RULER_HEIGHT_PX = 34;
const ZOOM_LEVELS = [1, 2, 4, 8, 16] as const;
const FPS_OPTIONS = [10, 20, 30] as const;

function getModulationHalfBandwidthHz(modulation: string): number {
  const mod = modulation.toUpperCase();
  if (mod === 'WFM') return 90_000;
  if (mod === 'AM') return 5_000;
  if (mod === 'USB' || mod === 'LSB') return 2_800;
  return 6_250; // NFM default
}

/**
 * Strictly display-only NovaSDR RF Waterfall & Passband Canvas monitor.
 * Mouse/pointer interactions perform visual pan, zoom, and frequency cursor inspection only;
 * clicking or dragging never tunes the radio or activates a frequency.
 */
export const WaterfallMonitor: React.FC<WaterfallMonitorProps> = ({
  frame = null,
  rawFrame = null,
  tunerCenterHz,
  sampleRate,
  channels = [],
  focusedSlot = 0,
  hardwareConnected = true,
  className = '',
}) => {
  const { theme } = useTheme();
  const isLight = theme === 'light';
  const { settings, updateSettings } = useUiSettings();

  const colormap = settings.waterfallColormap;
  const autoRange = settings.waterfallAutoRange;
  const minDb = settings.waterfallMinDb;
  const maxDb = settings.waterfallMaxDb;
  const brightness = settings.waterfallBrightness;
  const contrast = settings.waterfallContrast;
  const zoom = Math.max(1, Math.min(16, settings.waterfallZoom || 1));
  const fps = settings.waterfallFps || 20;

  // Normalized visual pan center [0.0..1.0], where 0.5 = centered on full span
  const [panCenterRatio, setPanCenterRatio] = useState<number>(0.5);
  const [cursorFreqHz, setCursorFreqHz] = useState<number | null>(null);
  const [isDragging, setIsDragging] = useState(false);

  const canvasRef = useRef<HTMLCanvasElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);
  const historyRef = useRef<DecodedWaterfallFrame[]>([]);
  const autoRangeDbRef = useRef<{ min: number; max: number }>({ min: -105, max: -15 });
  const dragStartRef = useRef<{ clientX: number; startPanRatio: number } | null>(null);
  const imageDataCacheRef = useRef<{
    canvas: HTMLCanvasElement;
    width: number;
    height: number;
    imageData: ImageData;
  } | null>(null);

  const lastDrawTimestampRef = useRef<number>(0);
  const hasDrawnRef = useRef<boolean>(false);
  const pendingTimerRef = useRef<number | null>(null);

  const activeDecodedFrame = useMemo<DecodedWaterfallFrame | null>(() => {
    if (frame) return frame;
    if (rawFrame) {
      try {
        return decodeWaterfallFrame(rawFrame);
      } catch {
        return null;
      }
    }
    return null;
  }, [frame, rawFrame]);

  const effectiveCenterHz =
    tunerCenterHz ?? activeDecodedFrame?.centerFreqHz ?? channels[0]?.frequency_hz ?? 0;
  const effectiveSampleRate =
    sampleRate ?? activeDecodedFrame?.sampleRate ?? 2_048_000;

  // Clamp panCenterRatio whenever zoom changes
  const clampedPanCenterRatio = useMemo(() => {
    if (zoom <= 1) return 0.5;
    const halfSpan = 0.5 / zoom;
    return Math.max(halfSpan, Math.min(1 - halfSpan, panCenterRatio));
  }, [zoom, panCenterRatio]);

  useEffect(() => {
    if (clampedPanCenterRatio !== panCenterRatio) {
      setPanCenterRatio(clampedPanCenterRatio);
    }
  }, [clampedPanCenterRatio, panCenterRatio]);

  // Append incoming frame to waterfall history & update auto-range bounds
  useEffect(() => {
    if (!activeDecodedFrame || activeDecodedFrame.bins.length === 0) return;

    const history = historyRef.current;
    history.unshift(activeDecodedFrame);
    if (history.length > MAX_HISTORY_ROWS) {
      history.length = MAX_HISTORY_ROWS;
    }

    // Update smoothed auto-range estimates from incoming quantized bins
    const { bins, minDb: fMin, maxDb: fMax } = activeDecodedFrame;
    const span = Math.max(1e-6, fMax - fMin);
    let minByte = 255;
    let maxByte = 0;
    for (let i = 0; i < bins.length; i++) {
      const b = bins[i];
      if (b < minByte) minByte = b;
      if (b > maxByte) maxByte = b;
    }
    const sampleMinDb = fMin + (minByte / 255) * span;
    const sampleMaxDb = Math.max(sampleMinDb + 12, fMin + (maxByte / 255) * span);
    const prev = autoRangeDbRef.current;
    autoRangeDbRef.current = {
      min: prev.min * 0.7 + sampleMinDb * 0.3,
      max: prev.max * 0.7 + sampleMaxDb * 0.3,
    };
  }, [activeDecodedFrame]);

  const drawWaterfall = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const width = canvas.width || 800;
    const height = canvas.height || 300;

    // Theme-aligned palette colors
    const bgCanvas = isLight ? '#f1f5f9' : '#0b0f14';
    const rulerBg = isLight ? '#ffffff' : '#121820';
    const borderCol = isLight ? '#cbd5e1' : '#263242';
    const textCol = isLight ? '#0f172a' : '#e2e8f0';
    const mutedCol = isLight ? '#475569' : '#94a3b8';
    const accentCol = isLight ? '#0284c7' : '#0088cc';
    const recCol = isLight ? '#dc2626' : '#e53935';
    const okCol = isLight ? '#16a34a' : '#22c55e';

    ctx.fillStyle = bgCanvas;
    ctx.fillRect(0, 0, width, height);

    const visibleSpanRatio = 1 / zoom;
    const visStartRatio = Math.max(0, clampedPanCenterRatio - visibleSpanRatio / 2);
    const visEndRatio = Math.min(1, visStartRatio + visibleSpanRatio);

    const fullStartHz = effectiveCenterHz - effectiveSampleRate / 2;
    const visStartHz = fullStartHz + visStartRatio * effectiveSampleRate;
    const visEndHz = fullStartHz + visEndRatio * effectiveSampleRate;
    const visSpanHz = Math.max(1, visEndHz - visStartHz);

    // 1. Waterfall spectrogram rows below ruler
    const wfTop = RULER_HEIGHT_PX;
    const wfHeight = Math.max(1, height - wfTop);
    const history = historyRef.current;

    if (history.length > 0) {
      const lut = getColormapLut(colormap);
      const viewMin = autoRange ? autoRangeDbRef.current.min : minDb;
      const viewMax = autoRange ? Math.max(viewMin + 10, autoRangeDbRef.current.max) : maxDb;
      const rowsToDraw = Math.min(history.length, wfHeight);

      let cached = imageDataCacheRef.current;
      if (
        !cached ||
        cached.canvas !== canvas ||
        cached.width !== width ||
        cached.height !== rowsToDraw
      ) {
        const imageData = ctx.createImageData(width, rowsToDraw);
        cached = { canvas, width, height: rowsToDraw, imageData };
        imageDataCacheRef.current = cached;
      }
      const imgData = cached.imageData;
      const pixels = imgData.data;

      for (let row = 0; row < rowsToDraw; row++) {
        const rowFrame = history[row];
        const bins = rowFrame.bins;
        const binCount = bins.length;
        if (binCount === 0) continue;

        const rowOffset = row * width * 4;
        for (let x = 0; x < width; x++) {
          const normRatio =
            visStartRatio + (x / Math.max(1, width - 1)) * (visEndRatio - visStartRatio);
          const binIdx = Math.max(0, Math.min(binCount - 1, Math.floor(normRatio * (binCount - 1))));
          const lutIdx = applyWaterfallDisplayTransform(
            bins[binIdx],
            rowFrame.minDb,
            rowFrame.maxDb,
            viewMin,
            viewMax,
            brightness,
            contrast
          );
          const lBase = lutIdx * 3;
          const pBase = rowOffset + x * 4;
          pixels[pBase] = lut[lBase];
          pixels[pBase + 1] = lut[lBase + 1];
          pixels[pBase + 2] = lut[lBase + 2];
          pixels[pBase + 3] = 255;
        }
      }

      ctx.putImageData(imgData, 0, wfTop);
    }

    // 2. Top Frequency Scale Ruler & Sub-Channel Passband Brackets
    ctx.fillStyle = rulerBg;
    ctx.fillRect(0, 0, width, RULER_HEIGHT_PX);
    ctx.strokeStyle = borderCol;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, RULER_HEIGHT_PX - 0.5);
    ctx.lineTo(width, RULER_HEIGHT_PX - 0.5);
    ctx.stroke();

    // Frequency ticks
    const tickCount = 6;
    ctx.font = '10px "JetBrains Mono", monospace';
    ctx.textBaseline = 'top';
    for (let i = 0; i <= tickCount; i++) {
      const frac = i / tickCount;
      const x = Math.round(frac * width);
      const tickHz = visStartHz + frac * visSpanHz;

      ctx.strokeStyle = borderCol;
      ctx.beginPath();
      ctx.moveTo(x + 0.5, RULER_HEIGHT_PX - 6);
      ctx.lineTo(x + 0.5, RULER_HEIGHT_PX);
      ctx.stroke();

      ctx.fillStyle = mutedCol;
      ctx.textAlign = i === 0 ? 'left' : i === tickCount ? 'right' : 'center';
      const labelX = i === 0 ? 4 : i === tickCount ? width - 4 : x;
      ctx.fillText(formatFreqMHz(tickHz, 3), labelX, 4);
    }

    // Sub-channel CH1..CH3 passband brackets across ruler + faint vertical guide
    channels.forEach((ch) => {
      if (effectiveSampleRate <= 0) return;
      const chCenterRatio = (ch.frequency_hz - visStartHz) / visSpanHz;
      if (chCenterRatio < -0.05 || chCenterRatio > 1.05) return;

      const xCenter = chCenterRatio * width;
      const halfBwPx = Math.max(
        6,
        (getModulationHalfBandwidthHz(ch.modulation) / visSpanHz) * width
      );

      const bracketColor = ch.recording
        ? recCol
        : ch.squelch_open
        ? okCol
        : accentCol;

      const isFocused = ch.slot === focusedSlot;
      const bracketTop = 17;
      const bracketBottom = RULER_HEIGHT_PX - 2;

      // Vertical passband overlay on waterfall area
      ctx.fillStyle = ch.recording
        ? isLight
          ? 'rgba(220, 38, 38, 0.10)'
          : 'rgba(229, 57, 53, 0.12)'
        : ch.squelch_open
        ? isLight
          ? 'rgba(22, 163, 74, 0.10)'
          : 'rgba(34, 197, 94, 0.12)'
        : isLight
        ? 'rgba(2, 132, 199, 0.06)'
        : 'rgba(0, 136, 204, 0.08)';
      ctx.fillRect(xCenter - halfBwPx, wfTop, halfBwPx * 2, wfHeight);

      // Bracket indicator in ruler
      ctx.strokeStyle = bracketColor;
      ctx.lineWidth = isFocused ? 2 : 1.5;
      ctx.beginPath();
      ctx.moveTo(xCenter - halfBwPx, bracketBottom);
      ctx.lineTo(xCenter - halfBwPx, bracketTop);
      ctx.lineTo(xCenter + halfBwPx, bracketTop);
      ctx.lineTo(xCenter + halfBwPx, bracketBottom);
      ctx.stroke();

      // CHn Label
      const statusLabel = ch.recording ? 'REC' : ch.squelch_open ? 'OPEN' : 'IDLE';
      const label = `CH${ch.slot + 1} ${statusLabel}`;
      ctx.fillStyle = isFocused ? textCol : bracketColor;
      ctx.font = 'bold 10px "JetBrains Mono", monospace';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'top';
      ctx.fillText(label, Math.max(26, Math.min(width - 26, xCenter)), 19);
    });
  }, [
    isLight,
    zoom,
    clampedPanCenterRatio,
    effectiveCenterHz,
    effectiveSampleRate,
    colormap,
    autoRange,
    minDb,
    maxDb,
    brightness,
    contrast,
    channels,
    focusedSlot,
  ]);

  const latestDrawRef = useRef(drawWaterfall);
  latestDrawRef.current = drawWaterfall;

  const minIntervalMs = 1000 / Math.max(1, fps);

  // Clear pending timer only on unmount or FPS interval change (prevents rapid-stream starvation)
  useEffect(() => {
    return () => {
      if (pendingTimerRef.current !== null) {
        window.clearTimeout(pendingTimerRef.current);
        pendingTimerRef.current = null;
      }
    };
  }, [minIntervalMs]);

  // Draw immediately when elapsed >= minIntervalMs, or coalesce onto a single trailing timer
  useEffect(() => {
    const now = performance.now();
    const elapsed = hasDrawnRef.current
      ? now - lastDrawTimestampRef.current
      : minIntervalMs;

    if (elapsed >= minIntervalMs) {
      if (pendingTimerRef.current !== null) {
        window.clearTimeout(pendingTimerRef.current);
        pendingTimerRef.current = null;
      }
      hasDrawnRef.current = true;
      lastDrawTimestampRef.current = now;
      latestDrawRef.current();
      return;
    }

    if (pendingTimerRef.current === null) {
      const delay = Math.max(0, minIntervalMs - elapsed);
      pendingTimerRef.current = window.setTimeout(() => {
        pendingTimerRef.current = null;
        hasDrawnRef.current = true;
        lastDrawTimestampRef.current = performance.now();
        latestDrawRef.current();
      }, delay);
    }
  }, [drawWaterfall, activeDecodedFrame, minIntervalMs]);

  // Keep canvas resolution synced to container width/height on resize
  useEffect(() => {
    const container = containerRef.current;
    const canvas = canvasRef.current;
    if (!container || !canvas || typeof ResizeObserver === 'undefined') return;

    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const w = Math.max(320, Math.floor(entry.contentRect.width));
        const h = Math.max(180, Math.floor(entry.contentRect.height));
        if (canvas.width !== w || canvas.height !== h) {
          canvas.width = w;
          canvas.height = h;
          latestDrawRef.current();
        }
      }
    });
    observer.observe(container);
    return () => observer.disconnect();
  }, []);

  const computeFreqAtClientX = useCallback(
    (clientX: number): number | null => {
      const canvas = canvasRef.current;
      if (!canvas) return null;
      const rect = canvas.getBoundingClientRect();
      if (rect.width <= 0) return null;
      const frac = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
      const visSpanRatio = 1 / zoom;
      const visStartRatio = Math.max(0, clampedPanCenterRatio - visSpanRatio / 2);
      const normRatio = visStartRatio + frac * visSpanRatio;
      const fullStartHz = effectiveCenterHz - effectiveSampleRate / 2;
      return fullStartHz + normRatio * effectiveSampleRate;
    },
    [zoom, clampedPanCenterRatio, effectiveCenterHz, effectiveSampleRate]
  );

  // Strictly visual pan & inspect handlers (NO tuning callback!)
  const handlePointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    e.currentTarget.setPointerCapture?.(e.pointerId);
    dragStartRef.current = {
      clientX: e.clientX,
      startPanRatio: clampedPanCenterRatio,
    };
    setIsDragging(true);
    const freq = computeFreqAtClientX(e.clientX);
    if (freq !== null) setCursorFreqHz(freq);
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const freq = computeFreqAtClientX(e.clientX);
    if (freq !== null) setCursorFreqHz(freq);

    if (!dragStartRef.current) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    if (rect.width <= 0) return;

    const deltaX = e.clientX - dragStartRef.current.clientX;
    const visibleSpanRatio = 1 / zoom;
    const deltaRatio = -(deltaX / rect.width) * visibleSpanRatio;
    const halfSpan = visibleSpanRatio / 2;
    const nextRatio = Math.max(
      halfSpan,
      Math.min(1 - halfSpan, dragStartRef.current.startPanRatio + deltaRatio)
    );
    setPanCenterRatio(nextRatio);
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    dragStartRef.current = null;
    setIsDragging(false);
    try {
      e.currentTarget.releasePointerCapture?.(e.pointerId);
    } catch {
      // ignore
    }
  };

  const handleWheel = (e: React.WheelEvent<HTMLCanvasElement>) => {
    e.preventDefault();
    const currentIdx = ZOOM_LEVELS.indexOf(zoom as (typeof ZOOM_LEVELS)[number]);
    const idx = currentIdx >= 0 ? currentIdx : 0;
    const nextIdx =
      e.deltaY < 0
        ? Math.min(ZOOM_LEVELS.length - 1, idx + 1)
        : Math.max(0, idx - 1);
    updateSettings({ waterfallZoom: ZOOM_LEVELS[nextIdx] });
  };

  const handleResetView = () => {
    updateSettings({ waterfallZoom: 1 });
    setPanCenterRatio(0.5);
    setCursorFreqHz(null);
  };

  const panOffsetKhz = ((clampedPanCenterRatio - 0.5) * effectiveSampleRate) / 1000;
  const isPanned = Math.abs(panOffsetKhz) >= 0.1;

  return (
    <section
      className={`flex flex-col h-full min-h-0 bg-nvr-surface border border-nvr-border rounded-cards overflow-hidden select-none ${className}`}
      aria-label="RF Waterfall Monitor"
    >
      {/* Compact NVR Waterfall Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 bg-nvr-elevated border-b border-nvr-border text-xs">
        <div className="flex flex-wrap items-center gap-2">
          <div className="flex items-center gap-1.5 font-mono text-[11px] font-semibold text-nvr-text pr-1">
            <Activity className="w-3.5 h-3.5 text-nvr-accent" />
            <span>RF WATERFALL</span>
          </div>

          {/* Center / Span Info Pill */}
          <div className="px-2 py-0.5 rounded-pill bg-nvr-surface border border-nvr-border font-mono text-[11px] text-nvr-muted">
            CF {formatFreqMHz(effectiveCenterHz, 3)} MHz · Span {formatFreqMHz(effectiveSampleRate, 3)} MHz
          </div>

          {/* Visual Zoom / Pan State Pill */}
          <div
            data-testid="waterfall-view-state"
            className="px-2 py-0.5 rounded-pill bg-nvr-surface border border-nvr-border font-mono text-[11px] text-nvr-accent"
          >
            {zoom}x{isPanned ? ` · Pan ${panOffsetKhz >= 0 ? '+' : ''}${panOffsetKhz.toFixed(1)} kHz` : ''}
          </div>

          {cursorFreqHz !== null && (
            <div className="hidden xl:block px-2 py-0.5 rounded-pill bg-nvr-surface border border-nvr-border font-mono text-[11px] text-nvr-text">
              Cursor {formatFreqMHz(cursorFreqHz, 4)} MHz
            </div>
          )}
        </div>

        {/* Display Controls (Colormap, Auto Range, Min/Max dB, Brightness/Contrast, Zoom, FPS) */}
        <div className="flex flex-wrap items-center gap-2">
          {/* Colormap Selector */}
          <label className="flex items-center gap-1 text-[11px] text-nvr-muted">
            <span className="hidden sm:inline">Map</span>
            <select
              aria-label="Waterfall colormap"
              value={colormap}
              onChange={(e) =>
                updateSettings({ waterfallColormap: e.target.value as WaterfallColormap })
              }
              className="bg-nvr-surface border border-nvr-border rounded-inputs px-1.5 py-0.5 text-[11px] font-mono text-nvr-text outline-none focus:border-nvr-accent"
            >
              {WATERFALL_COLORMAPS.map((cmap) => (
                <option key={cmap} value={cmap}>
                  {cmap}
                </option>
              ))}
            </select>
          </label>

          {/* Auto Range Toggle */}
          <button
            type="button"
            aria-pressed={autoRange}
            onClick={() => updateSettings({ waterfallAutoRange: !autoRange })}
            className={`px-2 py-0.5 rounded-buttons border text-[11px] font-mono transition-colors cursor-pointer ${
              autoRange
                ? 'bg-nvr-accent/20 border-nvr-accent text-nvr-accent font-medium'
                : 'bg-nvr-surface border-nvr-border text-nvr-muted hover:text-nvr-text'
            }`}
          >
            Auto Range
          </button>

          {/* Min / Max dB */}
          <div className="flex items-center gap-1 text-[11px] font-mono text-nvr-muted">
            <input
              type="number"
              aria-label="Minimum dB"
              value={minDb}
              min={-140}
              max={maxDb - 5}
              step={5}
              disabled={autoRange}
              onChange={(e) => {
                const parsed = Number(e.target.value);
                if (e.target.value !== '' && Number.isFinite(parsed)) {
                  updateSettings({ waterfallMinDb: parsed });
                }
              }}
              className="w-12 bg-nvr-surface border border-nvr-border rounded-inputs px-1 py-0.5 text-[11px] text-nvr-text disabled:opacity-50 outline-none"
              title="Min dB floor"
            />
            <span>/</span>
            <input
              type="number"
              aria-label="Maximum dB"
              value={maxDb}
              min={minDb + 5}
              max={0}
              step={5}
              disabled={autoRange}
              onChange={(e) => {
                const parsed = Number(e.target.value);
                if (e.target.value !== '' && Number.isFinite(parsed)) {
                  updateSettings({ waterfallMaxDb: parsed });
                }
              }}
              className="w-12 bg-nvr-surface border border-nvr-border rounded-inputs px-1 py-0.5 text-[11px] text-nvr-text disabled:opacity-50 outline-none"
              title="Max dB ceiling"
            />
          </div>

          {/* Brightness & Contrast */}
          <div className="hidden lg:flex items-center gap-2 text-[11px] text-nvr-muted">
            <SlidersHorizontal className="w-3 h-3 text-nvr-muted" />
            <label className="flex items-center gap-1" title={`Brightness: ${brightness}`}>
              <span>Brt</span>
              <input
                type="range"
                aria-label="Waterfall brightness"
                min={-40}
                max={40}
                step={2}
                value={brightness}
                onChange={(e) =>
                  updateSettings({ waterfallBrightness: Number(e.target.value) })
                }
                className="w-14 accent-nvr-accent cursor-pointer"
              />
            </label>
            <label className="flex items-center gap-1" title={`Contrast: ${contrast.toFixed(1)}`}>
              <span>Ctr</span>
              <input
                type="range"
                aria-label="Waterfall contrast"
                min={0.5}
                max={2.5}
                step={0.1}
                value={contrast}
                onChange={(e) =>
                  updateSettings({ waterfallContrast: Number(e.target.value) })
                }
                className="w-14 accent-nvr-accent cursor-pointer"
              />
            </label>
          </div>

          {/* Visual Zoom Buttons */}
          <div className="flex items-center gap-0.5 bg-nvr-surface border border-nvr-border rounded-inputs p-0.5">
            <ZoomIn className="w-3 h-3 text-nvr-muted mx-1" />
            {ZOOM_LEVELS.map((z) => (
              <button
                key={z}
                type="button"
                onClick={() => updateSettings({ waterfallZoom: z })}
                className={`px-1.5 py-0.5 rounded text-[10px] font-mono transition-colors cursor-pointer ${
                  zoom === z
                    ? 'bg-nvr-accent text-white font-semibold'
                    : 'text-nvr-muted hover:text-nvr-text'
                }`}
              >
                {z}x
              </button>
            ))}
          </div>

          {/* Reset View */}
          <button
            type="button"
            aria-label="Reset view"
            onClick={handleResetView}
            className="flex items-center gap-1 px-2 py-0.5 rounded-buttons bg-nvr-surface border border-nvr-border text-[11px] font-mono text-nvr-muted hover:text-nvr-text transition-colors cursor-pointer"
            title="Reset visual pan & zoom"
          >
            <RotateCcw className="w-3 h-3" />
            <span>Reset View</span>
          </button>

          {/* FPS Selector */}
          <label className="flex items-center gap-1 text-[11px] text-nvr-muted">
            <span>FPS</span>
            <select
              aria-label="Waterfall FPS"
              value={fps}
              onChange={(e) => updateSettings({ waterfallFps: Number(e.target.value) })}
              className="bg-nvr-surface border border-nvr-border rounded-inputs px-1.5 py-0.5 text-[11px] font-mono text-nvr-text outline-none focus:border-nvr-accent"
            >
              {FPS_OPTIONS.map((opt) => (
                <option key={opt} value={opt}>
                  {opt}
                </option>
              ))}
            </select>
          </label>
        </div>
      </div>

      {/* Display-Only Waterfall Canvas Viewport */}
      <div ref={containerRef} className="relative flex-1 min-h-[180px] bg-nvr-bg overflow-hidden">
        <canvas
          ref={canvasRef}
          data-testid="waterfall-canvas"
          width={800}
          height={300}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerCancel={handlePointerUp}
          onPointerLeave={() => setCursorFreqHz(null)}
          onDoubleClick={handleResetView}
          onWheel={handleWheel}
          className={`w-full h-full block ${
            zoom > 1 ? (isDragging ? 'cursor-grabbing' : 'cursor-grab') : 'cursor-crosshair'
          }`}
          aria-label="RF Waterfall Display Canvas"
        />

        {!hardwareConnected && (
          <div className="absolute inset-0 flex items-center justify-center pointer-events-none bg-nvr-bg/60">
            <div className="px-3 py-1.5 rounded-pill bg-nvr-surface border border-nvr-border text-xs font-mono text-nvr-warn">
              SDR HARDWARE OFFLINE — DISPLAY STANDBY
            </div>
          </div>
        )}
      </div>
    </section>
  );
};
