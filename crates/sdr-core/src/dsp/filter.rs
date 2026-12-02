//! Real-time DSP Voice Bandpass Filter (300 Hz - 3200 Hz) for 24 kHz communication audio.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

/// Standard 24 kHz mono PCM output audio sample rate.
pub const AUDIO_SAMPLE_RATE: u32 = 24_000;

const VOICE_HP_HZ: f64 = 300.0;
const VOICE_LP_HZ: f64 = 3_200.0;

#[derive(Debug, Clone)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    s1: f64,
    s2: f64,
}

impl Biquad {
    fn from_normalized(b: [f64; 3], a: [f64; 3]) -> Self {
        let inv_a0 = 1.0 / a[0];
        Self {
            b0: b[0] * inv_a0,
            b1: b[1] * inv_a0,
            b2: b[2] * inv_a0,
            a1: a[1] * inv_a0,
            a2: a[2] * inv_a0,
            s1: 0.0,
            s2: 0.0,
        }
    }

    fn highpass(cutoff_hz: f64, sample_rate: f64) -> Self {
        let w0 = TAU * cutoff_hz / sample_rate;
        let alpha = w0.sin() / (2.0 * FRAC_1_SQRT_2);
        let cos_w0 = w0.cos();
        Self::from_normalized(
            [(1.0 + cos_w0) * 0.5, -(1.0 + cos_w0), (1.0 + cos_w0) * 0.5],
            [1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha],
        )
    }

    fn lowpass(cutoff_hz: f64, sample_rate: f64) -> Self {
        let w0 = TAU * cutoff_hz / sample_rate;
        let alpha = w0.sin() / (2.0 * FRAC_1_SQRT_2);
        let cos_w0 = w0.cos();
        Self::from_normalized(
            [(1.0 - cos_w0) * 0.5, 1.0 - cos_w0, (1.0 - cos_w0) * 0.5],
            [1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha],
        )
    }

    #[inline]
    fn process_sample(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.s1;
        self.s1 = self.b1 * x - self.a1 * y + self.s2;
        self.s2 = self.b2 * x - self.a2 * y;
        y
    }

    fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }
}

/// Cascaded 2nd-order Butterworth 300-3200 Hz IIR bandpass filter (Direct Form II Transposed).
///
/// Preserves internal filter delay state across consecutive audio blocks to prevent boundary clicks.
#[derive(Debug, Clone)]
pub struct VoiceBandpassFilter {
    sample_rate: u32,
    hp: Biquad,
    lp: Biquad,
}

impl Default for VoiceBandpassFilter {
    fn default() -> Self {
        Self::new(AUDIO_SAMPLE_RATE)
    }
}

impl VoiceBandpassFilter {
    /// Construct a 300-3200 Hz voice bandpass filter for `sample_rate` Hz audio.
    pub fn new(sample_rate: u32) -> Self {
        let safe_rate = sample_rate.max(8_000);
        let sr = safe_rate as f64;
        Self {
            sample_rate: safe_rate,
            hp: Biquad::highpass(VOICE_HP_HZ, sr),
            lp: Biquad::lowpass(VOICE_LP_HZ.min(sr * 0.45), sr),
        }
    }

    /// Return the configured sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Reset internal filter delay lines to zero.
    pub fn reset(&mut self) {
        self.hp.reset();
        self.lp.reset();
    }

    /// Filter signed 16-bit mono PCM samples in place, maintaining filter continuity.
    pub fn process_inplace(&mut self, samples: &mut [i16]) {
        for sample in samples.iter_mut() {
            let hp_out = self.hp.process_sample(*sample as f64);
            let lp_out = self.lp.process_sample(hp_out);
            *sample = lp_out.round().clamp(-32768.0, 32767.0) as i16;
        }
    }

    /// Filter signed 16-bit mono PCM samples and return a newly allocated filtered vector.
    pub fn process(&mut self, samples: &[i16]) -> Vec<i16> {
        let mut out = samples.to_vec();
        self.process_inplace(&mut out);
        out
    }

    /// Filter normalized `f32` audio samples in place.
    pub fn process_f32_inplace(&mut self, samples: &mut [f32]) {
        for sample in samples.iter_mut() {
            let hp_out = self.hp.process_sample(*sample as f64);
            let lp_out = self.lp.process_sample(hp_out);
            *sample = lp_out as f32;
        }
    }
}
