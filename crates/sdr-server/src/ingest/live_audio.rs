//! Low-bandwidth live monitor audio: 24 kHz PCM -> 8 kHz G.711 μ-law.

/// Binary WebSocket tag for 8 kHz G.711 μ-law live monitor audio.
pub const LIVE_ULAW_FRAME_TAG: u8 = 0x03;

/// Live monitor audio sample rate after downsampling.
pub const LIVE_ULAW_SAMPLE_RATE: u32 = 8_000;

const DOWNSAMPLE_FACTOR: usize = 3;

/// Streaming 24 kHz -> 8 kHz downsampler and G.711 μ-law encoder.
///
/// Keeps up to two trailing input samples so block boundaries do not introduce clicks.
/// The demodulated voice path is already band-limited to ~3.2 kHz, so a short box filter
/// before decimation is sufficient and keeps the live stream around 64 kbps.
#[derive(Debug, Default)]
pub struct LiveAudioEncoder {
    carry: Vec<i16>,
    last_slot: Option<u8>,
}

impl LiveAudioEncoder {
    /// Create an empty encoder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop buffered samples, for example when the focused slot changes or audio pauses.
    pub fn reset(&mut self) {
        self.carry.clear();
        self.last_slot = None;
    }

    /// Downsample 24 kHz PCM and return a complete `[0x03][slot][μ-law bytes]` frame.
    pub fn encode(&mut self, slot: u8, pcm_24k: &[i16]) -> Vec<u8> {
        if self.last_slot != Some(slot) {
            self.carry.clear();
            self.last_slot = Some(slot);
        }

        let mut combined = Vec::with_capacity(self.carry.len() + pcm_24k.len());
        combined.extend_from_slice(&self.carry);
        combined.extend_from_slice(pcm_24k);

        let sample_count = combined.len() / DOWNSAMPLE_FACTOR;
        let processed = sample_count * DOWNSAMPLE_FACTOR;
        let mut frame = Vec::with_capacity(2 + sample_count);

        frame.push(LIVE_ULAW_FRAME_TAG);
        frame.push(slot);

        for group in combined[..processed].as_chunks::<DOWNSAMPLE_FACTOR>().0 {
            // Box-average the 3 input samples before picking the 8 kHz sample.
            let sum: i32 = group.iter().map(|&s| s as i32).sum();
            let sample = (sum as f64 / DOWNSAMPLE_FACTOR as f64).round() as i16;
            frame.push(linear_to_ulaw(sample));
        }

        self.carry.clear();
        self.carry.extend_from_slice(&combined[processed..]);
        frame
    }
}

/// Encode one signed 16-bit linear PCM sample as a G.711 μ-law byte.
pub fn linear_to_ulaw(sample: i16) -> u8 {
    const BIAS: i32 = 0x84;
    const CLIP: i32 = 32635;

    let sign = if sample < 0 { 0x80u8 } else { 0 };
    let mut magnitude = (sample as i32).unsigned_abs().min(CLIP as u32) as i32;
    magnitude += BIAS;

    let mut exponent = 7u8;
    let mut mask = 0x4000i32;
    while exponent > 0 && (magnitude & mask) == 0 {
        exponent -= 1;
        mask >>= 1;
    }

    let mantissa = ((magnitude >> (exponent as i32 + 3)) & 0x0F) as u8;
    !(sign | (exponent << 4) | mantissa)
}

/// Decode a G.711 μ-law byte back to signed 16-bit linear PCM.
pub fn ulaw_to_linear(byte: u8) -> i16 {
    const BIAS: i32 = 0x84;

    let inverted = !byte;
    let sign = inverted & 0x80;
    let exponent = ((inverted >> 4) & 0x07) as i32;
    let mantissa = (inverted & 0x0F) as i32;

    let magnitude = (((mantissa << 3) + BIAS) << exponent) - BIAS;
    let sample = if sign != 0 { -magnitude } else { magnitude };
    sample.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ulaw_round_trip_preserves_signal_shape() {
        for &sample in &[0i16, 1, -1, 100, -100, 1_000, -1_000, 12_000, -12_000] {
            let decoded = ulaw_to_linear(linear_to_ulaw(sample));
            let tolerance = (sample.unsigned_abs() as i32 / 8).max(40);
            assert!(
                (decoded as i32 - sample as i32).abs() <= tolerance,
                "sample {sample} decoded as {decoded} (tolerance {tolerance})"
            );
        }
    }

    #[test]
    fn ulaw_silence_is_standard_ff() {
        assert_eq!(linear_to_ulaw(0), 0xFF);
        assert_eq!(ulaw_to_linear(0xFF), 0);
    }

    #[test]
    fn encoder_downsamples_24k_to_8k_and_preserves_remainder() {
        let mut encoder = LiveAudioEncoder::new();
        let pcm = vec![0i16; 1_200];
        let frame = encoder.encode(1, &pcm);
        assert_eq!(frame[0], LIVE_ULAW_FRAME_TAG);
        assert_eq!(frame[1], 1);
        assert_eq!(frame.len(), 2 + 400);

        let remainder = encoder.encode(1, &[0i16; 2]);
        assert_eq!(
            remainder.len(),
            2,
            "two buffered samples must not emit a sample yet"
        );
        let completed = encoder.encode(1, &[0i16; 1]);
        assert_eq!(
            completed.len(),
            3,
            "third buffered sample must emit one byte"
        );
    }
}
