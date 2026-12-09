/**
 * G.711 μ-law decoding for the low-bandwidth live monitor stream.
 * The server sends `[0x03][slot][μ-law bytes]` at 8 kHz.
 */

export const ULAW_SAMPLE_RATE = 8000;

const ULAW_BIAS = 0x84;

/** Decode one G.711 μ-law byte into signed 16-bit linear PCM. */
export function ulawByteToLinear(byte: number): number {
  const inverted = ~byte & 0xff;
  const sign = inverted & 0x80;
  const exponent = (inverted >> 4) & 0x07;
  const mantissa = inverted & 0x0f;

  const magnitude = (((mantissa << 3) + ULAW_BIAS) << exponent) - ULAW_BIAS;
  const sample = sign !== 0 ? -magnitude : magnitude;
  return Math.max(-32768, Math.min(32767, sample));
}

/** Convert a μ-law payload into little-endian signed 16-bit PCM bytes. */
export function ulawBytesToPcmBytes(ulaw: Uint8Array): Uint8Array {
  const pcm = new Uint8Array(ulaw.length * 2);
  const view = new DataView(pcm.buffer);
  for (let i = 0; i < ulaw.length; i++) {
    view.setInt16(i * 2, ulawByteToLinear(ulaw[i]), true);
  }
  return pcm;
}
