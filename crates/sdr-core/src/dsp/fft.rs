//! Pure-Rust Blackman-Harris `rustfft` waterfall PSD processor and `0x02` binary frame serializer.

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
const MIN_ZOOM_SPAN_RATIO: f64 = 1.0 / 32.0;

/// Streaming 4-term Blackman-Harris FFT waterfall processor with power-averaged zoom slicing.
pub struct WaterfallProcessor {
    fft_size: usize,
    output_bins: usize,
    brightness_offset_db: i32,
    use_zstd: bool,
    dc_spike_removal: bool,
    dc_spike_width_hz: u32,
    view_start_ratio: f64,
    view_end_ratio: f64,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    window_power_norm: f32,
    pending: Vec<Complex<f32>>,
    fft_buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    power_accum: Vec<f32>,
    shifted_pwr: Vec<f32>,
    quantized: Vec<u8>,
}

impl WaterfallProcessor {
    /// Create a new `WaterfallProcessor` with precomputed Blackman-Harris window and `rustfft` plan.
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
        let (window, window_power_norm) = build_blackman_harris_window(fft_size);

        Self {
            fft_size,
            output_bins,
            brightness_offset_db,
            use_zstd,
            dc_spike_removal: false,
            dc_spike_width_hz: 4_000,
            view_start_ratio: 0.0,
            view_end_ratio: 1.0,
            fft,
            window,
            window_power_norm,
            pending: Vec::with_capacity(fft_size),
            fft_buf: vec![Complex::new(0.0, 0.0); fft_size],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            power_accum: vec![0.0; fft_size],
            shifted_pwr: vec![0.0; fft_size],
            quantized: vec![0; output_bins],
        }
    }

    /// Update the normalized FFT zoom viewport `[start_ratio, end_ratio]` inside `[0.0, 1.0]`.
    pub fn set_view_range(&mut self, start_ratio: f64, end_ratio: f64) {
        if !start_ratio.is_finite() || !end_ratio.is_finite() {
            return;
        }
        let mut s = start_ratio.clamp(0.0, 1.0 - MIN_ZOOM_SPAN_RATIO);
        let mut e = end_ratio.clamp(MIN_ZOOM_SPAN_RATIO, 1.0);
        if e - s < MIN_ZOOM_SPAN_RATIO {
            let mid =
                ((s + e) * 0.5).clamp(MIN_ZOOM_SPAN_RATIO * 0.5, 1.0 - MIN_ZOOM_SPAN_RATIO * 0.5);
            s = mid - MIN_ZOOM_SPAN_RATIO * 0.5;
            e = mid + MIN_ZOOM_SPAN_RATIO * 0.5;
        }
        self.view_start_ratio = s;
        self.view_end_ratio = e;
    }

    /// Enable or disable DC-spike suppression around the tuner center frequency.
    ///
    /// RTL-SDR dongles often show a persistent spur near the local oscillator that survives
    /// simple block-mean removal because it is not exactly at baseband DC. When enabled, the
    /// affected FFT bins are replaced by a linear interpolation between the surrounding bins.
    pub fn set_dc_spike_removal(&mut self, enabled: bool, width_hz: u32) {
        self.dc_spike_removal = enabled;
        self.dc_spike_width_hz = width_hz.max(1);
    }

    /// Discard any partial buffered IQ samples when pausing waterfall processing.
    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }

    /// Buffer incoming IQ samples while throttled without running FFT or compression, keeping at most
    /// the most recent `fft_size` samples so the next emitted frame reflects live RF cleanly.
    pub fn buffer_iq_bounded(&mut self, iq: &[Complex<f32>]) {
        if self.fft_size == 0 || iq.is_empty() {
            return;
        }
        if iq.len() >= self.fft_size {
            self.pending.clear();
            let start = iq.len() - self.fft_size;
            self.pending.extend_from_slice(&iq[start..]);
            return;
        }
        self.pending.extend_from_slice(iq);
        if self.pending.len() > self.fft_size {
            let excess = self.pending.len() - self.fft_size;
            self.pending.drain(..excess);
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
            let (window, window_power_norm) = build_blackman_harris_window(fft_size);

            self.fft_size = fft_size;
            self.window = window;
            self.window_power_norm = window_power_norm;
            self.pending.clear();
            self.fft_buf.resize(fft_size, Complex::new(0.0, 0.0));
            self.scratch.resize(scratch_len, Complex::new(0.0, 0.0));
            self.power_accum.resize(fft_size, 0.0);
            self.shifted_pwr.resize(fft_size, 0.0);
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
    /// bin-averaged zoom slicing into `output_bins` and optional `zstd` compression.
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

        self.compute_shifted_power(num_frames);
        let (frame_center_hz, frame_span_hz) =
            self.downsample_and_quantize(center_freq_hz, sample_rate);

        Some(self.encode_frame(frame_center_hz, frame_span_hz))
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

    fn compute_shifted_power(&mut self, num_frames: usize) {
        let half = self.fft_size / 2;
        let inv_frames_scale = 1.0 / (num_frames as f32 * self.window_power_norm);

        for (shifted_idx, &pwr) in self.power_accum[half..]
            .iter()
            .chain(&self.power_accum[..half])
            .enumerate()
        {
            self.shifted_pwr[shifted_idx] = (pwr * inv_frames_scale).max(MIN_POWER_EPSILON);
        }
    }

    /// Replace the FFT bins covering the tuner-center DC spur with a linear interpolation of the
    /// neighbouring bins, so the RTL-SDR LO leakage does not dominate the waterfall.
    fn suppress_dc_spike(&mut self, sample_rate: u32) {
        if !self.dc_spike_removal || self.fft_size < 4 || sample_rate == 0 {
            return;
        }
        let n = self.fft_size;
        let bin_hz = sample_rate as f32 / n as f32;
        if !bin_hz.is_finite() || bin_hz <= 0.0 {
            return;
        }

        let half = ((self.dc_spike_width_hz as f32 / bin_hz) * 0.5).ceil() as usize;
        if half == 0 {
            return;
        }
        let dc = n / 2;
        let start = dc.saturating_sub(half);
        let end = (dc + half).min(n - 1);
        if start > end {
            return;
        }

        // Average a few bins just outside the guard so a single noisy bin does not skew the fill.
        const EDGE_BINS: usize = 4;
        let left_lo = start.saturating_sub(EDGE_BINS);
        let right_hi = (end + 1 + EDGE_BINS).min(n);

        let left = if left_lo < start {
            self.shifted_pwr[left_lo..start].iter().sum::<f32>() / (start - left_lo) as f32
        } else {
            self.shifted_pwr[end]
        };
        let right = if end + 1 < right_hi {
            self.shifted_pwr[end + 1..right_hi].iter().sum::<f32>() / (right_hi - end - 1) as f32
        } else {
            self.shifted_pwr[start]
        };

        let count = end - start + 1;
        for (offset, value) in self.shifted_pwr[start..=end].iter_mut().enumerate() {
            let t = if count > 1 {
                offset as f32 / (count - 1) as f32
            } else {
                0.5
            };
            *value = left + (right - left) * t;
        }
    }

    fn downsample_and_quantize(&mut self, center_freq_hz: u64, sample_rate: u32) -> (u64, u32) {
        let n = self.fft_size;
        let is_full_view = self.view_start_ratio <= 1e-6 && self.view_end_ratio >= 1.0 - 1e-6;
        let (i0, i1, frame_center_hz, frame_span_hz) = if is_full_view {
            (0usize, n, center_freq_hz, sample_rate)
        } else {
            let i0 = ((self.view_start_ratio * n as f64).floor() as usize).min(n.saturating_sub(1));
            let i1 = ((self.view_end_ratio * n as f64).ceil() as usize)
                .max(i0 + 1)
                .min(n);
            let actual_start = i0 as f64 / n as f64;
            let actual_end = i1 as f64 / n as f64;
            let full_start = center_freq_hz as f64 - (sample_rate as f64) * 0.5;
            let view_center =
                full_start + ((actual_start + actual_end) * 0.5) * (sample_rate as f64);
            let view_span = ((actual_end - actual_start) * sample_rate as f64)
                .round()
                .max(1.0);
            (
                i0,
                i1,
                view_center.round().max(0.0) as u64,
                view_span as u32,
            )
        };

        self.suppress_dc_spike(sample_rate);

        let visible_bins = (i1 - i0).max(1);
        let db_span = WATERFALL_MAX_DB - WATERFALL_MIN_DB;
        let offset_db = self.brightness_offset_db as f32;

        for out_idx in 0..self.output_bins {
            let mean_pwr = if visible_bins >= self.output_bins {
                let start = (i0 + out_idx * visible_bins / self.output_bins).min(i1 - 1);
                let end = (i0 + (out_idx + 1) * visible_bins / self.output_bins)
                    .max(start + 1)
                    .min(i1);
                let sum_pwr: f32 = self.shifted_pwr[start..end].iter().sum();
                sum_pwr / (end - start) as f32
            } else {
                let pos = i0 as f32
                    + (out_idx as f32 / (self.output_bins.saturating_sub(1)).max(1) as f32)
                        * (visible_bins - 1) as f32;
                let idx0 = (pos.floor() as usize).clamp(i0, i1 - 1);
                let idx1 = (idx0 + 1).min(i1 - 1);
                let frac = pos - idx0 as f32;
                self.shifted_pwr[idx0] * (1.0 - frac) + self.shifted_pwr[idx1] * frac
            };

            let mean_db = 10.0 * mean_pwr.max(MIN_POWER_EPSILON).log10() + offset_db;
            let clamped = if mean_db.is_nan() {
                WATERFALL_MIN_DB
            } else {
                mean_db.clamp(WATERFALL_MIN_DB, WATERFALL_MAX_DB)
            };

            self.quantized[out_idx] = ((clamped - WATERFALL_MIN_DB) / db_span * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
        }

        (frame_center_hz, frame_span_hz)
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

fn build_blackman_harris_window(fft_size: usize) -> (Vec<f32>, f32) {
    if fft_size <= 1 {
        return (vec![1.0; fft_size], fft_size.max(1) as f32);
    }
    let n = fft_size as f32;
    let a0 = 0.35875f32;
    let a1 = 0.48829f32;
    let a2 = 0.14128f32;
    let a3 = 0.01168f32;
    let window: Vec<f32> = (0..fft_size)
        .map(|i| {
            let p = TAU * i as f32 / n;
            a0 - a1 * p.cos() + a2 * (2.0 * p).cos() - a3 * (3.0 * p).cos()
        })
        .collect();
    // Coherent tone normalization matches compute_shifted_power amplitude scaling cleanly.
    let coherent = n * a0;
    (window, coherent * coherent)
}
