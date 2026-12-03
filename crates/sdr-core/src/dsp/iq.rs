//! IQ sample conversion and numerically controlled oscillator (NCO) frequency shifting.

use std::f64::consts::TAU;

use num_complex::Complex;

const INV_127_5: f32 = 1.0 / 127.5;
const NCO_RESYNC_CHUNK: usize = 4096;

/// Compile-time lookup table mapping unsigned 8-bit RTL-SDR I/Q bytes to `[-1.0, 1.0]` `f32`.
const U8_TO_F32_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let mut i = 0;
    while i < 256 {
        lut[i] = (i as f32 - 127.5) * INV_127_5;
        i += 1;
    }
    lut
};

/// Convert interleaved unsigned 8-bit RTL-SDR I/Q bytes into normalized `Complex<f32>` samples.
///
/// Each `[I, Q]` byte pair is mapped via `(b - 127.5) / 127.5`. Any trailing odd byte is ignored.
pub fn u8_iq_to_complex(bytes: &[u8], out: &mut Vec<Complex<f32>>) {
    let _ = u8_iq_to_complex_with_clip_count(bytes, out);
}

/// Convert interleaved unsigned 8-bit RTL-SDR I/Q bytes into `Complex<f32>` using an L1 LUT
/// while counting clipped rail bytes (`0` or `255`) in the same pass.
pub fn u8_iq_to_complex_with_clip_count(bytes: &[u8], out: &mut Vec<Complex<f32>>) -> usize {
    out.clear();
    let pairs = bytes.as_chunks::<2>().0;
    out.reserve(pairs.len());
    let mut clipped = 0usize;
    for pair in pairs {
        let bi = pair[0];
        let bq = pair[1];
        clipped += usize::from(bi == 0 || bi == 255) + usize::from(bq == 0 || bq == 255);
        out.push(Complex::new(
            U8_TO_F32_LUT[bi as usize],
            U8_TO_F32_LUT[bq as usize],
        ));
    }
    clipped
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
        let step = Complex::new(omega.cos() as f32, omega.sin() as f32);
        let mut base_phase = self.phase;

        for chunk in samples.chunks_mut(NCO_RESYNC_CHUNK) {
            let (sin_p, cos_p) = base_phase.sin_cos();
            let mut osc = Complex::new(cos_p as f32, sin_p as f32);
            for sample in chunk.iter_mut() {
                let re = sample.re * osc.re - sample.im * osc.im;
                let im = sample.re * osc.im + sample.im * osc.re;
                sample.re = re;
                sample.im = im;

                let next_re = osc.re * step.re - osc.im * step.im;
                let next_im = osc.re * step.im + osc.im * step.re;
                osc.re = next_re;
                osc.im = next_im;
            }
            base_phase = (base_phase + omega * chunk.len() as f64).rem_euclid(TAU);
        }

        self.phase = base_phase;
    }

    /// Iterate `&samples` in chunks with exact periodic `f64` phase resync, feeding mixed `(re, im)`
    /// directly to `sink` in `f32` without intermediate buffer copies.
    pub fn for_each_mixed<F>(
        &mut self,
        samples: &[Complex<f32>],
        offset_hz: f64,
        sample_rate: f64,
        mut sink: F,
    ) where
        F: FnMut(f32, f32),
    {
        if samples.is_empty() {
            return;
        }
        if sample_rate <= 0.0
            || !sample_rate.is_finite()
            || offset_hz == 0.0
            || !offset_hz.is_finite()
        {
            for &s in samples {
                sink(s.re, s.im);
            }
            return;
        }

        let omega = -TAU * offset_hz / sample_rate;
        let step = Complex::new(omega.cos() as f32, omega.sin() as f32);
        let mut base_phase = self.phase;

        for chunk in samples.chunks(NCO_RESYNC_CHUNK) {
            let (sin_p, cos_p) = base_phase.sin_cos();
            let mut osc = Complex::new(cos_p as f32, sin_p as f32);
            for &s in chunk {
                sink(s.re * osc.re - s.im * osc.im, s.re * osc.im + s.im * osc.re);
                let next_re = osc.re * step.re - osc.im * step.im;
                let next_im = osc.re * step.im + osc.im * step.re;
                osc.re = next_re;
                osc.im = next_im;
            }
            base_phase = (base_phase + omega * chunk.len() as f64).rem_euclid(TAU);
        }

        self.phase = base_phase;
    }
}
