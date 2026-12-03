//! Multi-stage DDC decimation (CIC-3 + polyphase windowed-sinc FIR) and
//! AM / NFM / WFM / USB / LSB demodulators outputting 24 kHz mono PCM `i16`.

use std::f64::consts::{PI, TAU};

use num_complex::Complex;

use crate::models::Modulation;

use super::filter::AUDIO_SAMPLE_RATE;
use super::iq::NcoMixer;
use super::squelch::{MAX_DBFS_CEIL, MIN_DBFS_FLOOR};

const NARROW_IQ_RATE: u32 = 48_000;
const WFM_IQ_RATE: u32 = 192_000;
const POLYPHASE_PHASES: usize = 64;
const CIC_INPUT_SCALE: f64 = 1_048_576.0; // 2^20 fixed-point headroom for exact wrapping CIC-3
const MAX_CIC_DECIM: usize = 64;

/// Output of one channel's DDC + RF power meter + demodulator block.
#[derive(Debug, Clone)]
pub struct DemodOutput {
    pub rf_rssi_dbfs: f32,
    pub audio_24khz: Vec<i16>,
}

/// Compute pre-demodulation channel RF power in dBFS (`[-100.0, 0.0]`) from decimated complex IQ.
pub fn calculate_iq_rssi_dbfs(iq: &[Complex<f32>]) -> f32 {
    if iq.is_empty() {
        return MIN_DBFS_FLOOR;
    }
    let mean_pwr: f64 = iq
        .iter()
        .map(|s| (s.re as f64) * (s.re as f64) + (s.im as f64) * (s.im as f64))
        .sum::<f64>()
        / iq.len() as f64;

    if !mean_pwr.is_finite() || mean_pwr <= 1e-10 {
        return MIN_DBFS_FLOOR;
    }

    (10.0 * mean_pwr.log10() as f32).clamp(MIN_DBFS_FLOOR, MAX_DBFS_CEIL)
}

/// Exact fixed-point wrapping 3rd-order CIC decimator (`sinc^3` response, zero long-term drift).
#[derive(Debug, Clone)]
struct Cic3Decimator {
    decim: usize,
    phase: usize,
    int_re: [i64; 3],
    int_im: [i64; 3],
    comb_re: [i64; 3],
    comb_im: [i64; 3],
    inv_gain: f64,
}

impl Cic3Decimator {
    fn new(decim: usize) -> Self {
        let d = decim.clamp(1, MAX_CIC_DECIM);
        Self {
            decim: d,
            phase: 0,
            int_re: [0; 3],
            int_im: [0; 3],
            comb_re: [0; 3],
            comb_im: [0; 3],
            inv_gain: 1.0 / (CIC_INPUT_SCALE * (d as f64).powi(3)),
        }
    }

    fn process_mixed(
        &mut self,
        input: &[Complex<f32>],
        mixer: &mut NcoMixer,
        offset_hz: f64,
        sample_rate: f64,
        out: &mut Vec<Complex<f32>>,
    ) {
        out.clear();
        if input.is_empty() {
            return;
        }
        if self.decim <= 1 {
            out.reserve(input.len());
            mixer.for_each_mixed(input, offset_hz, sample_rate, |re, im| {
                out.push(Complex::new(re, im));
            });
            return;
        }
        out.reserve(input.len() / self.decim + 1);

        let scale = CIC_INPUT_SCALE as f32;
        let decim = self.decim;
        let inv_gain = self.inv_gain;
        let mut phase = self.phase;
        let mut int_re = self.int_re;
        let mut int_im = self.int_im;
        let mut comb_re = self.comb_re;
        let mut comb_im = self.comb_im;

        mixer.for_each_mixed(input, offset_hz, sample_rate, |re, im| {
            let mut xr = (re * scale) as i64;
            let mut xi = (im * scale) as i64;
            int_re[0] = int_re[0].wrapping_add(xr);
            xr = int_re[0];
            int_re[1] = int_re[1].wrapping_add(xr);
            xr = int_re[1];
            int_re[2] = int_re[2].wrapping_add(xr);
            xr = int_re[2];

            int_im[0] = int_im[0].wrapping_add(xi);
            xi = int_im[0];
            int_im[1] = int_im[1].wrapping_add(xi);
            xi = int_im[1];
            int_im[2] = int_im[2].wrapping_add(xi);
            xi = int_im[2];

            phase += 1;
            if phase == decim {
                phase = 0;
                let mut dr = xr;
                let mut di = xi;
                for k in 0..3 {
                    let prev_r = comb_re[k];
                    comb_re[k] = dr;
                    dr = dr.wrapping_sub(prev_r);

                    let prev_i = comb_im[k];
                    comb_im[k] = di;
                    di = di.wrapping_sub(prev_i);
                }
                out.push(Complex::new(
                    (dr as f64 * inv_gain) as f32,
                    (di as f64 * inv_gain) as f32,
                ));
            }
        });

        self.phase = phase;
        self.int_re = int_re;
        self.int_im = int_im;
        self.comb_re = comb_re;
        self.comb_im = comb_im;
    }
}

/// Compute unity-DC-gain Blackman-windowed sinc taps into `out` with fractional center offset `frac`.
fn fill_blackman_sinc(out: &mut [f64], fc_norm: f64, frac: f64) {
    let taps_len = out.len();
    if taps_len == 0 {
        return;
    }
    if taps_len == 1 {
        out[0] = 1.0;
        return;
    }
    let center = (taps_len as f64 - 1.0) * 0.5 + frac;
    let denom = taps_len as f64 - 1.0;
    let mut sum = 0.0f64;

    for (k, dst) in out.iter_mut().enumerate() {
        let x = k as f64 - center;
        let sinc = if x.abs() < 1e-12 {
            1.0
        } else {
            let arg = 2.0 * PI * fc_norm * x;
            arg.sin() / arg
        };
        let u = ((k as f64 - frac) / denom).clamp(0.0, 1.0);
        let win = 0.42 - 0.5 * (TAU * u).cos() + 0.08 * (2.0 * TAU * u).cos();
        let val = sinc * win;
        *dst = val;
        sum += val;
    }

    if sum.abs() > 1e-12 {
        let inv_sum = 1.0 / sum;
        for v in out.iter_mut() {
            *v *= inv_sum;
        }
    }
}

/// Phase-continuous Blackman-windowed-sinc polyphase FIR resampler for complex IQ.
#[derive(Debug, Clone)]
struct PolyphaseResampler {
    taps_len: usize,
    num_phases: usize,
    step: f64,
    pos: f64,
    bank: Vec<f32>, // flattened [phase * taps_len + k]
    buf: Vec<Complex<f32>>,
}

impl PolyphaseResampler {
    fn new(input_rate: f64, output_rate: f64, cutoff_hz: f64, taps_len: usize) -> Self {
        let num_phases = POLYPHASE_PHASES;
        let safe_in = input_rate.max(1.0);
        let safe_out = output_rate.max(1.0);
        let fc_norm = (cutoff_hz / safe_in).clamp(0.005, 0.45);
        let mut bank = vec![0.0f32; num_phases * taps_len];
        let mut scratch_taps = vec![0.0f64; taps_len];

        for p in 0..num_phases {
            let frac = (p as f64 + 0.5) / num_phases as f64;
            fill_blackman_sinc(&mut scratch_taps, fc_norm, frac);
            let row = &mut bank[p * taps_len..(p + 1) * taps_len];
            for (dst, &src) in row.iter_mut().zip(&scratch_taps) {
                *dst = src as f32;
            }
        }

        Self {
            taps_len,
            num_phases,
            step: safe_in / safe_out,
            pos: 0.0,
            bank,
            buf: Vec::with_capacity(4096),
        }
    }

    fn process(&mut self, input: &[Complex<f32>], out: &mut Vec<Complex<f32>>) {
        out.clear();
        if input.is_empty() {
            return;
        }
        self.buf.extend_from_slice(input);
        if self.buf.len() < self.taps_len {
            return;
        }

        let max_start = self.buf.len() - self.taps_len;
        let expected_out = ((self.buf.len() - self.taps_len + 1) as f64 / self.step) as usize + 2;
        out.reserve(expected_out);

        while (self.pos.floor() as usize) <= max_start {
            let base = self.pos.floor() as usize;
            let frac = self.pos - base as f64;
            let phase = ((frac * self.num_phases as f64) as usize).min(self.num_phases - 1);
            let taps = &self.bank[phase * self.taps_len..(phase + 1) * self.taps_len];
            let slice = &self.buf[base..base + self.taps_len];

            let mut acc_re = 0.0f32;
            let mut acc_im = 0.0f32;
            for (s, &h) in slice.iter().zip(taps) {
                acc_re += s.re * h;
                acc_im += s.im * h;
            }
            out.push(Complex::new(acc_re, acc_im));
            self.pos += self.step;
        }

        let consumed = self.buf.len() - (self.taps_len - 1);
        self.buf.drain(..consumed);
        self.pos = (self.pos - consumed as f64).max(0.0);
    }
}

/// Complex channel-selectivity FIR filter (supports real symmetric or complex frequency-shifted taps)
/// with optional integer decimation.
#[derive(Debug, Clone)]
struct ComplexFirDecim {
    taps: Vec<Complex<f32>>,
    decim: usize,
    phase: usize,
    buf: Vec<Complex<f32>>,
}

impl ComplexFirDecim {
    fn lowpass(sample_rate: f64, cutoff_hz: f64, taps_len: usize, decim: usize) -> Self {
        Self::shifted_bandpass(sample_rate, cutoff_hz, 0.0, taps_len, decim)
    }

    fn shifted_bandpass(
        sample_rate: f64,
        half_bw_hz: f64,
        shift_hz: f64,
        taps_len: usize,
        decim: usize,
    ) -> Self {
        let fc_norm = (half_bw_hz / sample_rate).clamp(0.005, 0.45);
        let center = (taps_len as f64 - 1.0) * 0.5;
        let mut real_taps = vec![0.0f64; taps_len];
        fill_blackman_sinc(&mut real_taps, fc_norm, 0.0);

        let taps = real_taps
            .into_iter()
            .enumerate()
            .map(|(k, amp)| {
                // Forward-indexed dot product s[idx + k] * h[k] evaluates H(w + w_h),
                // so centering the passband at +shift_hz requires exp(-j * 2*pi * shift_hz * t).
                let angle = -TAU * shift_hz * (k as f64 - center) / sample_rate;
                let (s, c) = angle.sin_cos();
                Complex::new((amp * c) as f32, (amp * s) as f32)
            })
            .collect();

        Self {
            taps,
            decim: decim.max(1),
            phase: 0,
            buf: Vec::with_capacity(4096),
        }
    }

    fn process(&mut self, input: &[Complex<f32>], out: &mut Vec<Complex<f32>>) {
        out.clear();
        if input.is_empty() {
            return;
        }
        let taps_len = self.taps.len();
        self.buf.extend_from_slice(input);
        if self.buf.len() < taps_len {
            return;
        }

        let max_start = self.buf.len() - taps_len;
        out.reserve(max_start / self.decim + 1);

        let mut idx = self.phase;
        while idx <= max_start {
            let slice = &self.buf[idx..idx + taps_len];
            let mut acc_re = 0.0f32;
            let mut acc_im = 0.0f32;
            for (s, h) in slice.iter().zip(&self.taps) {
                acc_re += s.re * h.re - s.im * h.im;
                acc_im += s.re * h.im + s.im * h.re;
            }
            out.push(Complex::new(acc_re, acc_im));
            idx += self.decim;
        }

        let consumed = self.buf.len() - (taps_len - 1);
        self.phase = idx - consumed;
        self.buf.drain(..consumed);
    }
}

/// Real lowpass FIR decimator bringing intermediate demodulated audio (`48 kHz` or `192 kHz`)
/// down to 24 kHz mono PCM `i16`.
#[derive(Debug, Clone)]
struct RealAudioDecimator {
    taps: Vec<f32>,
    decim: usize,
    phase: usize,
    buf: Vec<f32>,
}

impl RealAudioDecimator {
    fn new(input_rate: u32, output_rate: u32, cutoff_hz: f64, taps_len: usize) -> Self {
        let decim = (input_rate / output_rate).max(1) as usize;
        let fc_norm = (cutoff_hz / input_rate as f64).clamp(0.01, 0.45);
        let mut raw_taps = vec![0.0f64; taps_len];
        fill_blackman_sinc(&mut raw_taps, fc_norm, 0.0);
        let taps = raw_taps.into_iter().map(|v| v as f32).collect();

        Self {
            taps,
            decim,
            phase: 0,
            buf: Vec::with_capacity(4096),
        }
    }

    fn process_to_i16(&mut self, input: &[f32], out: &mut Vec<i16>) {
        out.clear();
        if input.is_empty() {
            return;
        }
        let taps_len = self.taps.len();
        self.buf.extend_from_slice(input);
        if self.buf.len() < taps_len {
            return;
        }

        let max_start = self.buf.len() - taps_len;
        out.reserve(max_start / self.decim + 1);

        let mut idx = self.phase;
        while idx <= max_start {
            let slice = &self.buf[idx..idx + taps_len];
            let mut acc = 0.0f32;
            for (&s, &h) in slice.iter().zip(&self.taps) {
                acc += s * h;
            }
            out.push((acc * 32767.0).round().clamp(-32768.0, 32767.0) as i16);
            idx += self.decim;
        }

        let consumed = self.buf.len() - (taps_len - 1);
        self.phase = idx - consumed;
        self.buf.drain(..consumed);
    }
}

#[derive(Debug, Clone)]
enum DemodEngine {
    Am {
        channel_fir: ComplexFirDecim,
        audio_decim: RealAudioDecimator,
        initialized: bool,
        prev_env: f32,
        dc_out: f32,
        agc_level: f32,
        carrier_env: f32,
        blanking_carrier: bool,
    },
    Nfm {
        channel_fir: ComplexFirDecim,
        audio_decim: RealAudioDecimator,
        prev_iq: Complex<f32>,
        deemph_state: f32,
        deemph_alpha: f32,
    },
    Wfm {
        audio_decim: RealAudioDecimator,
        prev_iq: Complex<f32>,
        deemph_state: f32,
        deemph_alpha: f32,
    },
    Ssb {
        sideband_fir: ComplexFirDecim,
        peak_env: f32,
    },
}

/// Complete single-channel DDC + RF RSSI + modulation-specific demodulator chain producing
/// 24 kHz mono PCM `i16` audio from raw wideband RTL-SDR IQ blocks.
#[derive(Debug, Clone)]
pub struct ChannelDemodulator {
    offset_hz: f64,
    sample_rate: u32,
    mixer: NcoMixer,
    cic: Cic3Decimator,
    resampler: PolyphaseResampler,
    engine: DemodEngine,
    last_rf_rssi_dbfs: f32,
    scratch_cic: Vec<Complex<f32>>,
    scratch_resamp: Vec<Complex<f32>>,
    scratch_chan: Vec<Complex<f32>>,
    scratch_audio: Vec<f32>,
}

impl ChannelDemodulator {
    /// Construct a `ChannelDemodulator` mixing `channel_freq_hz - tuner_center_hz` to baseband.
    pub fn new(
        tuner_center_hz: u64,
        channel_freq_hz: u64,
        sample_rate: u32,
        modulation: Modulation,
    ) -> Self {
        let safe_sr = sample_rate.max(AUDIO_SAMPLE_RATE);
        let offset_hz = channel_freq_hz as f64 - tuner_center_hz as f64;

        let (target_iq_rate, r1_min, stage2_cutoff, stage2_taps): (u32, u32, f64, usize) =
            match modulation {
                Modulation::Wfm => (WFM_IQ_RATE, 480_000, 90_000.0, 48),
                Modulation::Nfm => (NARROW_IQ_RATE, 192_000, 12_000.0, 128),
                Modulation::Am | Modulation::Usb | Modulation::Lsb => {
                    (NARROW_IQ_RATE, 192_000, 10_000.0, 128)
                }
            };

        let cic_decim = ((safe_sr / r1_min) as usize).clamp(1, MAX_CIC_DECIM);
        let r1_rate = safe_sr as f64 / cic_decim as f64;
        let resampler = PolyphaseResampler::new(
            r1_rate,
            target_iq_rate as f64,
            stage2_cutoff.min(r1_rate * 0.42),
            stage2_taps,
        );

        let engine = match modulation {
            Modulation::Am => DemodEngine::Am {
                channel_fir: ComplexFirDecim::lowpass(NARROW_IQ_RATE as f64, 4_500.0, 97, 1),
                audio_decim: RealAudioDecimator::new(
                    NARROW_IQ_RATE,
                    AUDIO_SAMPLE_RATE,
                    10_500.0,
                    31,
                ),
                initialized: false,
                prev_env: 0.0,
                dc_out: 0.0,
                agc_level: 0.2,
                carrier_env: 0.0,
                blanking_carrier: false,
            },
            Modulation::Nfm => {
                let deemph_alpha = (1.0 - (-1.0 / (NARROW_IQ_RATE as f64 * 75e-6)).exp()) as f32;
                DemodEngine::Nfm {
                    channel_fir: ComplexFirDecim::lowpass(NARROW_IQ_RATE as f64, 6_250.0, 97, 1),
                    audio_decim: RealAudioDecimator::new(
                        NARROW_IQ_RATE,
                        AUDIO_SAMPLE_RATE,
                        10_500.0,
                        31,
                    ),
                    prev_iq: Complex::new(0.0, 0.0),
                    deemph_state: 0.0,
                    deemph_alpha,
                }
            }
            Modulation::Wfm => {
                let deemph_alpha = (1.0 - (-1.0 / (WFM_IQ_RATE as f64 * 75e-6)).exp()) as f32;
                DemodEngine::Wfm {
                    audio_decim: RealAudioDecimator::new(
                        WFM_IQ_RATE,
                        AUDIO_SAMPLE_RATE,
                        10_500.0,
                        63,
                    ),
                    prev_iq: Complex::new(0.0, 0.0),
                    deemph_state: 0.0,
                    deemph_alpha,
                }
            }
            Modulation::Usb | Modulation::Lsb => {
                let shift_hz = if modulation == Modulation::Usb {
                    1_650.0
                } else {
                    -1_650.0
                };
                DemodEngine::Ssb {
                    sideband_fir: ComplexFirDecim::shifted_bandpass(
                        NARROW_IQ_RATE as f64,
                        1_350.0,
                        shift_hz,
                        241,
                        2,
                    ),
                    peak_env: 0.0,
                }
            }
        };

        Self {
            offset_hz,
            sample_rate: safe_sr,
            mixer: NcoMixer::new(),
            cic: Cic3Decimator::new(cic_decim),
            resampler,
            engine,
            last_rf_rssi_dbfs: MIN_DBFS_FLOOR,
            scratch_cic: Vec::new(),
            scratch_resamp: Vec::new(),
            scratch_chan: Vec::new(),
            scratch_audio: Vec::new(),
        }
    }

    /// Process one wideband IQ block and return channel RF RSSI (dBFS) + 24 kHz PCM `i16` audio.
    pub fn process_iq_block(&mut self, iq: &[Complex<f32>]) -> DemodOutput {
        if iq.is_empty() {
            return DemodOutput {
                rf_rssi_dbfs: self.last_rf_rssi_dbfs,
                audio_24khz: Vec::new(),
            };
        }

        self.cic.process_mixed(
            iq,
            &mut self.mixer,
            self.offset_hz,
            self.sample_rate as f64,
            &mut self.scratch_cic,
        );
        self.resampler
            .process(&self.scratch_cic, &mut self.scratch_resamp);

        let mut audio_24khz = Vec::new();
        match &mut self.engine {
            DemodEngine::Am {
                channel_fir,
                audio_decim,
                initialized,
                prev_env,
                dc_out,
                agc_level,
                carrier_env,
                blanking_carrier,
            } => {
                channel_fir.process(&self.scratch_resamp, &mut self.scratch_chan);
                if !self.scratch_chan.is_empty() {
                    self.last_rf_rssi_dbfs = calculate_iq_rssi_dbfs(&self.scratch_chan);
                }
                self.scratch_audio.clear();
                self.scratch_audio.reserve(self.scratch_chan.len());

                for s in &self.scratch_chan {
                    let env = s.norm();
                    if !*initialized {
                        *prev_env = env;
                        *agc_level = env.max(0.2);
                        *carrier_env = env;
                        *initialized = true;
                    }

                    // Suppress key-on carrier step transients so unmodulated carrier turn-on
                    // does not create a false 300-3200 Hz VOX click.
                    if !*blanking_carrier && *carrier_env < 0.025 && env >= 0.04 {
                        *blanking_carrier = true;
                    }
                    let c_rate = if *blanking_carrier {
                        0.05
                    } else if env > *carrier_env {
                        0.01
                    } else {
                        0.0005
                    };
                    *carrier_env += c_rate * (env - *carrier_env);

                    if *blanking_carrier {
                        *prev_env = env;
                        *dc_out = 0.0;
                        *agc_level = (*carrier_env).max(0.2);
                        self.scratch_audio.push(0.0);
                        if *carrier_env >= env * 0.85 {
                            *blanking_carrier = false;
                        }
                        continue;
                    }

                    // 1st-order DC blocker (R = 0.990 at 48 kHz -> fc ~ 76 Hz).
                    let y = env - *prev_env + 0.990 * *dc_out;
                    *prev_env = env;
                    *dc_out = y;

                    let rate = if env > *agc_level { 0.01 } else { 0.0005 };
                    *agc_level += rate * (env - *agc_level);
                    let denom = agc_level.max(0.5);
                    self.scratch_audio.push((y / denom).clamp(-1.0, 1.0));
                }

                audio_decim.process_to_i16(&self.scratch_audio, &mut audio_24khz);
            }
            DemodEngine::Nfm {
                channel_fir,
                audio_decim,
                prev_iq,
                deemph_state,
                deemph_alpha,
            } => {
                channel_fir.process(&self.scratch_resamp, &mut self.scratch_chan);
                if !self.scratch_chan.is_empty() {
                    self.last_rf_rssi_dbfs = calculate_iq_rssi_dbfs(&self.scratch_chan);
                }
                let gain = NARROW_IQ_RATE as f32 / (TAU as f32 * 5_000.0);
                demodulate_fm_block(
                    &self.scratch_chan,
                    prev_iq,
                    gain,
                    deemph_state,
                    *deemph_alpha,
                    &mut self.scratch_audio,
                );
                audio_decim.process_to_i16(&self.scratch_audio, &mut audio_24khz);
            }
            DemodEngine::Wfm {
                audio_decim,
                prev_iq,
                deemph_state,
                deemph_alpha,
            } => {
                if !self.scratch_resamp.is_empty() {
                    self.last_rf_rssi_dbfs = calculate_iq_rssi_dbfs(&self.scratch_resamp);
                }
                let gain = WFM_IQ_RATE as f32 / (TAU as f32 * 75_000.0);
                demodulate_fm_block(
                    &self.scratch_resamp,
                    prev_iq,
                    gain,
                    deemph_state,
                    *deemph_alpha,
                    &mut self.scratch_audio,
                );
                audio_decim.process_to_i16(&self.scratch_audio, &mut audio_24khz);
            }
            DemodEngine::Ssb {
                sideband_fir,
                peak_env,
            } => {
                sideband_fir.process(&self.scratch_resamp, &mut self.scratch_chan);
                if !self.scratch_chan.is_empty() {
                    self.last_rf_rssi_dbfs = calculate_iq_rssi_dbfs(&self.scratch_chan);
                }
                audio_24khz.reserve(self.scratch_chan.len());
                for s in &self.scratch_chan {
                    let mag = s.norm();
                    let rate = if mag > *peak_env { 0.02 } else { 0.0004 };
                    *peak_env += rate * (mag - *peak_env);
                    let comp_gain = if *peak_env > 0.5 {
                        0.5 / *peak_env
                    } else {
                        1.0
                    };
                    let val = (s.re * comp_gain).clamp(-1.0, 1.0);
                    audio_24khz.push((val * 32767.0).round().clamp(-32768.0, 32767.0) as i16);
                }
            }
        }

        DemodOutput {
            rf_rssi_dbfs: self.last_rf_rssi_dbfs,
            audio_24khz,
        }
    }
}

fn demodulate_fm_block(
    iq: &[Complex<f32>],
    prev_iq: &mut Complex<f32>,
    gain: f32,
    deemph_state: &mut f32,
    deemph_alpha: f32,
    out: &mut Vec<f32>,
) {
    out.clear();
    out.reserve(iq.len());
    for &sample in iq {
        let prod = sample * prev_iq.conj();
        *prev_iq = sample;
        let inst_freq = if prod.norm_sqr() > 1e-20 {
            prod.im.atan2(prod.re)
        } else {
            0.0
        };
        let raw = (inst_freq * gain).clamp(-1.5, 1.5);
        *deemph_state += deemph_alpha * (raw - *deemph_state);
        out.push((*deemph_state).clamp(-1.0, 1.0));
    }
}
