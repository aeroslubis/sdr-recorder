//! Pure-Rust Hann-windowed `rustfft` waterfall PSD processor and `0x02` binary frame serializer.

use std::f32::consts::TAU;
use std::sync::Arc;

use num_complex::Complex;
use rustfft::{Fft, FftPlanner};

/// Binary WebSocket frame tag for compressed or raw waterfall PSD frames.
pub const WATERFALL_FRAME_TAG: u8 = 0x02;

/// Minimum dBFS floor mapped to quantized value `0`.
pub const WATERFALL_MIN_DB: f32 = -110.0;

/// Maximum dBFS ceiling mapped to quantized value `255`.
pub const WATERFALL_MAX_DB: f32 = -10.0;

const WATERFALL_HEADER_LEN: usize = 24;
const ZSTD_COMPRESSION_LEVEL: i32 = 1;
const MIN_POWER_EPSILON: f32 = 1e-24;

/// Streaming Hann-windowed FFT waterfall processor producing quantized `0x02` frames.
pub struct WaterfallProcessor {
    fft_size: usize,
    output_bins: usize,
    brightness_offset_db: i32,
    use_zstd: bool,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    pending: Vec<Complex<f32>>,
    fft_buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    power_accum: Vec<f32>,
    shifted_db: Vec<f32>,
    quantized: Vec<u8>,
}

impl WaterfallProcessor {
    /// Create a new `WaterfallProcessor` with precomputed Hann window and `rustfft` plan.
    pub fn new(
        fft_size: usize,
        output_bins: usize,
        brightness_offset_db: i32,
        use_zstd: bool,
    ) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let planned_size = fft_size.max(1);
        let fft = planner.plan_fft_forward(planned_size);
        let scratch_len = fft.get_inplace_scratch_len();

        Self {
            fft_size,
            output_bins,
            brightness_offset_db,
            use_zstd,
            fft,
            window: build_hann_window(fft_size),
            pending: Vec::with_capacity(fft_size),
            fft_buf: vec![Complex::new(0.0, 0.0); fft_size],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            power_accum: vec![0.0; fft_size],
            shifted_db: vec![WATERFALL_MIN_DB; fft_size],
            quantized: vec![0; output_bins],
        }
    }

    /// Reconfigure FFT geometry, brightness offset, and `zstd` compression settings.
    pub fn reconfigure(
        &mut self,
        fft_size: usize,
        output_bins: usize,
        brightness_offset_db: i32,
        use_zstd: bool,
    ) {
        if self.fft_size != fft_size {
            let mut planner = FftPlanner::<f32>::new();
            let planned_size = fft_size.max(1);
            self.fft = planner.plan_fft_forward(planned_size);
            let scratch_len = self.fft.get_inplace_scratch_len();

            self.fft_size = fft_size;
            self.window = build_hann_window(fft_size);
            self.pending.clear();
            self.fft_buf.resize(fft_size, Complex::new(0.0, 0.0));
            self.scratch.resize(scratch_len, Complex::new(0.0, 0.0));
            self.power_accum.resize(fft_size, 0.0);
            self.shifted_db.resize(fft_size, WATERFALL_MIN_DB);
        }

        if self.output_bins != output_bins {
            self.output_bins = output_bins;
            self.quantized.resize(output_bins, 0);
        }

        self.brightness_offset_db = brightness_offset_db;
        self.use_zstd = use_zstd;
    }

    /// Accumulate IQ samples and emit a quantized `0x02` waterfall frame when >= `fft_size` samples are ready.
    ///
    /// Multiple contiguous `fft_size` frames available in the buffer are power-averaged before
    /// bin-max downsampling to `output_bins` and optional `zstd` compression.
    pub fn process_block(
        &mut self,
        iq: &[Complex<f32>],
        center_freq_hz: u64,
        sample_rate: u32,
    ) -> Option<Vec<u8>> {
        if self.fft_size == 0 || self.output_bins == 0 {
            return None;
        }

        self.pending.extend_from_slice(iq);
        let num_frames = self.pending.len() / self.fft_size;
        if num_frames == 0 {
            return None;
        }

        self.power_accum.fill(0.0);
        for frame_idx in 0..num_frames {
            self.accumulate_frame_power(frame_idx);
        }
        self.pending.drain(..num_frames * self.fft_size);

        self.compute_shifted_db(num_frames);
        self.downsample_and_quantize();

        Some(self.encode_frame(center_freq_hz, sample_rate))
    }

    fn accumulate_frame_power(&mut self, frame_idx: usize) {
        let start = frame_idx * self.fft_size;
        let frame = &self.pending[start..start + self.fft_size];
        let mut sum_re = 0.0f64;
        let mut sum_im = 0.0f64;
        for sample in frame {
            sum_re += sample.re as f64;
            sum_im += sample.im as f64;
        }
        let inv_n = 1.0 / self.fft_size as f64;
        let mean = Complex::new((sum_re * inv_n) as f32, (sum_im * inv_n) as f32);

        for ((dst, &src), &w) in self.fft_buf.iter_mut().zip(frame).zip(&self.window) {
            *dst = (src - mean) * w;
        }

        self.fft
            .process_with_scratch(&mut self.fft_buf, &mut self.scratch);

        for (acc, bin) in self.power_accum.iter_mut().zip(&self.fft_buf) {
            *acc += bin.norm_sqr();
        }
    }

    fn compute_shifted_db(&mut self, num_frames: usize) {
        let half = self.fft_size / 2;
        let coherent_norm = self.fft_size as f32 * 0.5;
        let inv_frames_scale = 1.0 / (num_frames as f32 * coherent_norm * coherent_norm);
        let offset_db = self.brightness_offset_db as f32;

        for (shifted_idx, &pwr) in self.power_accum[half..]
            .iter()
            .chain(&self.power_accum[..half])
            .enumerate()
        {
            let norm_pwr = (pwr * inv_frames_scale).max(MIN_POWER_EPSILON);
            self.shifted_db[shifted_idx] = 10.0 * norm_pwr.log10() + offset_db;
        }
    }

    fn downsample_and_quantize(&mut self) {
        let db_span = WATERFALL_MAX_DB - WATERFALL_MIN_DB;
        for out_idx in 0..self.output_bins {
            let start = (out_idx * self.fft_size / self.output_bins).min(self.fft_size - 1);
            let end = ((out_idx + 1) * self.fft_size / self.output_bins)
                .max(start + 1)
                .min(self.fft_size);

            let peak_db = self.shifted_db[start..end]
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);

            let clamped = if peak_db.is_nan() {
                WATERFALL_MIN_DB
            } else {
                peak_db.clamp(WATERFALL_MIN_DB, WATERFALL_MAX_DB)
            };

            self.quantized[out_idx] = ((clamped - WATERFALL_MIN_DB) / db_span * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }

    fn encode_frame(&self, center_freq_hz: u64, sample_rate: u32) -> Vec<u8> {
        let (compression, compressed);
        let payload: &[u8] = if self.use_zstd {
            match zstd::encode_all(self.quantized.as_slice(), ZSTD_COMPRESSION_LEVEL) {
                Ok(buf) => {
                    compression = 1;
                    compressed = buf;
                    &compressed
                }
                Err(_) => {
                    compression = 0;
                    &self.quantized
                }
            }
        } else {
            compression = 0;
            &self.quantized
        };

        let bins_count = u16::try_from(self.output_bins).unwrap_or(u16::MAX);
        let mut frame = Vec::with_capacity(WATERFALL_HEADER_LEN + payload.len());
        frame.push(WATERFALL_FRAME_TAG);
        frame.extend_from_slice(&center_freq_hz.to_le_bytes());
        frame.extend_from_slice(&sample_rate.to_le_bytes());
        frame.extend_from_slice(&WATERFALL_MIN_DB.to_le_bytes());
        frame.extend_from_slice(&WATERFALL_MAX_DB.to_le_bytes());
        frame.extend_from_slice(&bins_count.to_le_bytes());
        frame.push(compression);
        frame.extend_from_slice(payload);
        frame
    }
}

fn build_hann_window(fft_size: usize) -> Vec<f32> {
    if fft_size <= 1 {
        return vec![1.0; fft_size];
    }
    let n = fft_size as f32;
    (0..fft_size)
        .map(|i| 0.5 * (1.0 - (TAU * i as f32 / n).cos()))
        .collect()
}
