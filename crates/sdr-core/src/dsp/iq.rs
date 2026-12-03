//! IQ sample conversion and numerically controlled oscillator (NCO) frequency shifting.

use std::f64::consts::TAU;

use num_complex::{Complex, Complex64};

const INV_127_5: f32 = 1.0 / 127.5;
const RENORM_MASK: usize = 511;

/// Convert interleaved unsigned 8-bit RTL-SDR I/Q bytes into normalized `Complex<f32>` samples.
///
/// Each `[I, Q]` byte pair is mapped via `(b - 127.5) / 127.5`. Any trailing odd byte is ignored.
pub fn u8_iq_to_complex(bytes: &[u8], out: &mut Vec<Complex<f32>>) {
    out.clear();
    out.reserve(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let re = (pair[0] as f32 - 127.5) * INV_127_5;
        let im = (pair[1] as f32 - 127.5) * INV_127_5;
        out.push(Complex::new(re, im));
    }
}

/// Remove block-level DC offset from raw baseband IQ samples before channel DDC mixing.
pub fn remove_dc_offset(samples: &mut [Complex<f32>]) {
    if samples.is_empty() {
        return;
    }
    let mut sum_re = 0.0f64;
    let mut sum_im = 0.0f64;
    for s in samples.iter() {
        sum_re += s.re as f64;
        sum_im += s.im as f64;
    }
    let inv_n = 1.0 / samples.len() as f64;
    let mean_re = (sum_re * inv_n) as f32;
    let mean_im = (sum_im * inv_n) as f32;
    for s in samples.iter_mut() {
        s.re -= mean_re;
        s.im -= mean_im;
    }
}

/// Phase-continuous complex NCO mixer for shifting a sub-channel offset down to baseband.
#[derive(Debug, Clone, Default)]
pub struct NcoMixer {
    phase: f64,
}

impl NcoMixer {
    /// Create a new `NcoMixer` initialized at phase `0.0`.
    pub fn new() -> Self {
        Self { phase: 0.0 }
    }

    /// Reset the internal NCO phase accumulator to `0.0`.
    pub fn reset(&mut self) {
        self.phase = 0.0;
    }

    /// Mix `samples` in place by `exp(-j * 2 * pi * offset_hz * t)` while preserving phase continuity.
    ///
    /// A positive `offset_hz` shifts a signal at `+offset_hz` down to `0 Hz`.
    pub fn mix_inplace(&mut self, samples: &mut [Complex<f32>], offset_hz: f64, sample_rate: f64) {
        if samples.is_empty()
            || sample_rate <= 0.0
            || !sample_rate.is_finite()
            || offset_hz == 0.0
            || !offset_hz.is_finite()
        {
            return;
        }

        let omega = -TAU * offset_hz / sample_rate;
        let step = Complex64::new(omega.cos(), omega.sin());
        let (sin_p, cos_p) = self.phase.sin_cos();
        let mut osc = Complex64::new(cos_p, sin_p);

        for (idx, sample) in samples.iter_mut().enumerate() {
            let mixed = Complex64::new(sample.re as f64, sample.im as f64) * osc;
            *sample = Complex::new(mixed.re as f32, mixed.im as f32);
            osc *= step;
            if (idx & RENORM_MASK) == RENORM_MASK {
                let norm = osc.norm();
                if norm > 0.0 {
                    osc /= norm;
                }
            }
        }

        self.phase = (self.phase + omega * samples.len() as f64).rem_euclid(TAU);
    }
}
