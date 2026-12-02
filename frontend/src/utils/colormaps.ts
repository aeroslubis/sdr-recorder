import { decompress } from 'fzstd';
import type { WaterfallColormap } from '../context/UiSettingsContext';

export const WATERFALL_FRAME_TAG = 0x02;
export const WATERFALL_HEADER_LEN = 24;

export const WATERFALL_COLORMAPS: readonly WaterfallColormap[] = [
  'turbo',
  'inferno',
  'plasma',
  'viridis',
  'classic',
  'phosphor',
  'grayscale',
] as const;

export interface DecodedWaterfallFrame {
  centerFreqHz: number;
  sampleRate: number;
  minDb: number;
  maxDb: number;
  binsCount: number;
  compression: number;
  bins: Uint8Array;
}

type RgbStop = readonly [number, number, number];

function buildGradientLut(stops: readonly RgbStop[]): Uint8Array {
  const lut = new Uint8Array(256 * 3);
  const segments = stops.length - 1;
  for (let i = 0; i < 256; i++) {
    const t = (i / 255) * segments;
    const idx = Math.min(segments - 1, Math.floor(t));
    const frac = t - idx;
    const c0 = stops[idx];
    const c1 = stops[idx + 1];
    const base = i * 3;
    lut[base] = Math.round(c0[0] + (c1[0] - c0[0]) * frac);
    lut[base + 1] = Math.round(c0[1] + (c1[1] - c0[1]) * frac);
    lut[base + 2] = Math.round(c0[2] + (c1[2] - c0[2]) * frac);
  }
  return lut;
}

const TURBO_STOPS: readonly RgbStop[] = [
  [48, 18, 59],
  [65, 69, 171],
  [42, 136, 232],
  [27, 200, 207],
  [84, 240, 118],
  [189, 235, 52],
  [251, 180, 38],
  [242, 95, 29],
  [184, 28, 12],
  [122, 4, 3],
];

const INFERNO_STOPS: readonly RgbStop[] = [
  [0, 0, 4],
  [27, 12, 65],
  [74, 12, 107],
  [120, 28, 109],
  [165, 44, 96],
  [207, 68, 70],
  [237, 105, 37],
  [251, 155, 6],
  [247, 209, 61],
  [252, 255, 164],
];

const PLASMA_STOPS: readonly RgbStop[] = [
  [13, 8, 135],
  [70, 3, 159],
  [114, 1, 168],
  [156, 23, 158],
  [189, 55, 134],
  [216, 87, 107],
  [237, 121, 83],
  [251, 159, 58],
  [253, 202, 38],
  [240, 249, 33],
];

const VIRIDIS_STOPS: readonly RgbStop[] = [
  [68, 1, 84],
  [72, 36, 117],
  [65, 68, 135],
  [53, 95, 141],
  [42, 120, 142],
  [33, 144, 141],
  [34, 168, 132],
  [68, 191, 112],
  [122, 209, 81],
  [189, 223, 38],
  [253, 231, 37],
];

const CLASSIC_STOPS: readonly RgbStop[] = [
  [0, 0, 18],
  [0, 18, 96],
  [0, 84, 188],
  [0, 195, 225],
  [60, 235, 120],
  [250, 225, 40],
  [245, 70, 20],
  [255, 255, 255],
];

const PHOSPHOR_STOPS: readonly RgbStop[] = [
  [4, 10, 8],
  [9, 38, 26],
  [15, 74, 48],
  [0, 140, 82],
  [0, 197, 115],
  [110, 231, 183],
  [226, 252, 239],
];

const GRAYSCALE_STOPS: readonly RgbStop[] = [
  [0, 0, 0],
  [255, 255, 255],
];

/**
 * 256-entry RGB lookup tables (`Uint8Array` of length `256 * 3`) for all 7 NovaSDR colormaps.
 */
export const COLORMAP_LUTS: Record<WaterfallColormap, Uint8Array> = {
  turbo: buildGradientLut(TURBO_STOPS),
  inferno: buildGradientLut(INFERNO_STOPS),
  plasma: buildGradientLut(PLASMA_STOPS),
  viridis: buildGradientLut(VIRIDIS_STOPS),
  classic: buildGradientLut(CLASSIC_STOPS),
  phosphor: buildGradientLut(PHOSPHOR_STOPS),
  grayscale: buildGradientLut(GRAYSCALE_STOPS),
};

export function getColormapLut(name: WaterfallColormap): Uint8Array {
  return COLORMAP_LUTS[name] ?? COLORMAP_LUTS.turbo;
}

/**
 * Decode a binary `0x02` RF waterfall frame produced by `sdr-core::dsp::fft::WaterfallProcessor`.
 */
export function decodeWaterfallFrame(data: ArrayBufferLike | Uint8Array): DecodedWaterfallFrame {
  const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
  if (bytes.byteLength < WATERFALL_HEADER_LEN) {
    throw new Error(`Invalid waterfall frame: expected >= ${WATERFALL_HEADER_LEN} bytes, got ${bytes.byteLength}`);
  }

  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const tag = view.getUint8(0);
  if (tag !== WATERFALL_FRAME_TAG) {
    throw new Error(`Invalid waterfall frame tag: expected 0x02, got 0x${tag.toString(16)}`);
  }

  const centerFreqHz = Number(view.getBigUint64(1, true));
  const sampleRate = view.getUint32(9, true);
  const minDb = view.getFloat32(13, true);
  const maxDb = view.getFloat32(17, true);
  const binsCount = view.getUint16(21, true);
  const compression = view.getUint8(23);
  const payload = bytes.subarray(WATERFALL_HEADER_LEN);

  let bins: Uint8Array;
  if (compression === 0) {
    if (payload.byteLength < binsCount) {
      throw new Error(`Truncated raw waterfall frame: expected ${binsCount} bins, got ${payload.byteLength}`);
    }
    bins = payload.slice(0, binsCount);
  } else if (compression === 1) {
    const decompressed = decompress(payload);
    if (decompressed.byteLength < binsCount) {
      throw new Error(`Truncated zstd waterfall frame: expected ${binsCount} bins, got ${decompressed.byteLength}`);
    }
    bins = decompressed.length === binsCount ? decompressed : decompressed.slice(0, binsCount);
  } else {
    throw new Error(`Unsupported waterfall compression mode: ${compression}`);
  }

  return {
    centerFreqHz,
    sampleRate,
    minDb,
    maxDb,
    binsCount,
    compression,
    bins,
  };
}

/**
 * Convert a quantized `0..255` bin value into a display LUT index `0..255`
 * after applying view `[viewMinDb, viewMaxDb]`, contrast, and brightness.
 */
export function applyWaterfallDisplayTransform(
  byteVal: number,
  frameMinDb: number,
  frameMaxDb: number,
  viewMinDb: number,
  viewMaxDb: number,
  brightness: number,
  contrast: number
): number {
  const frameSpan = frameMaxDb - frameMinDb;
  const db = frameMinDb + (byteVal / 255) * (frameSpan > 0 ? frameSpan : 100);
  const viewSpan = Math.max(1e-6, viewMaxDb - viewMinDb);
  const norm = (db - viewMinDb) / viewSpan;
  const adjusted = (norm - 0.5) * contrast + 0.5 + brightness / 100;
  return Math.max(0, Math.min(255, Math.round(adjusted * 255)));
}
