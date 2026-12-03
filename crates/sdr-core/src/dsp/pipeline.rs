//! Parallel 1-3 channel DDC, demodulation, voice filtering, and hybrid squelch pipeline.

use std::f32::consts::TAU;
use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::models::{ActiveChannelSlot, Modulation, SystemSettings};

use super::demod::ChannelDemodulator;
use super::filter::{VoiceBandpassFilter, AUDIO_SAMPLE_RATE};
use super::planner::MAX_ACTIVE_CHANNELS;
use super::squelch::{
    calculate_audio_rms_dbfs, RecordedSegment, SquelchRecorder, SquelchState, MIN_DBFS_FLOOR,
};

const NOISE_FFT_SIZE: usize = 256;
const NOISE_FLOOR_SNR_MARGIN_DB: f32 = 8.0;
const NOISE_GUARD_ACTIVE_FLOOR_DBFS: f32 = -58.0;
const NARROW_NOISE_BW_HZ: f64 = 12_500.0;
const WFM_NOISE_BW_HZ: f64 = 180_000.0;

/// Focused live monitor audio frame: `(slot_index, 24_kHz_mono_pcm)`.
pub type FocusedPcm = (u8, Vec<i16>);

/// Completed radio transmission emitted by a channel pipeline when squelch closes or flushes.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletedTransmission {
    pub slot: u8,
    pub name: String,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    pub start_time: DateTime<Utc>,
    pub end_time: DateTime<Utc>,
    pub duration_sec: f64,
    pub peak_rssi_dbfs: f64,
    pub sample_rate: u32,
    pub samples: Vec<i16>,
}

/// Per-channel live telemetry emitted on every processed IQ block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelTelemetry {
    pub slot: u8,
    pub name: String,
    pub frequency_hz: u64,
    pub modulation: Modulation,
    pub squelch_threshold: f32,
    pub rf_rssi_dbfs: f32,
    pub squelch_metric_dbfs: f32,
    pub squelch_open: bool,
    pub recording: bool,
    pub state: SquelchState,
}

/// Independent DDC + demodulator + voice filter + squelch recorder for one active sub-channel.
#[derive(Debug, Clone)]
struct ChannelPipeline {
    slot: u8,
    name: String,
    frequency_hz: u64,
    modulation: Modulation,
    demod: ChannelDemodulator,
    voice_filter: VoiceBandpassFilter,
    recorder: SquelchRecorder,
}

impl ChannelPipeline {
    fn new(
        tuner_center_hz: u64,
        sample_rate: u32,
        slot_cfg: &ActiveChannelSlot,
        settings: &SystemSettings,
    ) -> Self {
        Self {
            slot: slot_cfg.slot,
            name: slot_cfg.name.clone(),
            frequency_hz: slot_cfg.frequency_hz,
            modulation: slot_cfg.modulation,
            demod: ChannelDemodulator::new(
                tuner_center_hz,
                slot_cfg.frequency_hz,
                sample_rate,
                slot_cfg.modulation,
            ),
            voice_filter: VoiceBandpassFilter::new(AUDIO_SAMPLE_RATE),
            recorder: SquelchRecorder::new(
                slot_cfg.squelch_threshold as f32,
                settings.hang_time_ms,
                settings.pre_roll_ms,
                settings.min_speech_duration_ms,
                settings.max_transmission_sec,
                settings.enable_squelch_tail_suppression != 0,
            ),
        }
    }

    fn process_block(
        &mut self,
        iq: &[Complex<f32>],
        noise_density_pwr: Option<f64>,
        now: DateTime<Utc>,
    ) -> (ChannelTelemetry, Vec<i16>, Option<CompletedTransmission>) {
        let mut demod_out = self.demod.process_iq_block(iq);

        if self.modulation != Modulation::Wfm {
            self.voice_filter
                .process_inplace(&mut demod_out.audio_24khz);
        }

        // Hybrid squelch metric on unified [-100, 0] dBFS scale:
        // NFM/WFM use pre-demod RF channel power; AM/USB/LSB use post-demod voice-bandpass RMS VOX.
        let mut squelch_metric_dbfs = match self.modulation {
            Modulation::Nfm | Modulation::Wfm => demod_out.rf_rssi_dbfs,
            Modulation::Am | Modulation::Usb | Modulation::Lsb => {
                calculate_audio_rms_dbfs(&demod_out.audio_24khz)
            }
        };

        // Guard against wideband RTL-SDR ADC overload/desense falsely opening idle sub-channels:
        // scale median PSD noise density to this channel's passband and suppress metrics without SNR.
        if let Some(noise_pwr_per_hz) = noise_density_pwr {
            let bw_hz = match self.modulation {
                Modulation::Wfm => WFM_NOISE_BW_HZ,
                _ => NARROW_NOISE_BW_HZ,
            };
            let ch_noise_pwr = (noise_pwr_per_hz * bw_hz).max(1e-12);
            let ch_noise_dbfs = (10.0 * ch_noise_pwr.log10() as f32).clamp(MIN_DBFS_FLOOR, 0.0);
            let cfg_thresh = self.recorder.evaluator().threshold_dbfs();
            if ch_noise_dbfs > NOISE_GUARD_ACTIVE_FLOOR_DBFS
                && ch_noise_dbfs + NOISE_FLOOR_SNR_MARGIN_DB > cfg_thresh
                && demod_out.rf_rssi_dbfs < ch_noise_dbfs + NOISE_FLOOR_SNR_MARGIN_DB
            {
                squelch_metric_dbfs = MIN_DBFS_FLOOR;
            }
        }

        let (sq_res, segment) = self.recorder.process_block(
            &demod_out.audio_24khz,
            squelch_metric_dbfs,
            demod_out.rf_rssi_dbfs,
            now,
        );

        let telemetry = ChannelTelemetry {
            slot: self.slot,
            name: self.name.clone(),
            frequency_hz: self.frequency_hz,
            modulation: self.modulation,
            squelch_threshold: self.recorder.evaluator().threshold_dbfs(),
            rf_rssi_dbfs: demod_out.rf_rssi_dbfs,
            squelch_metric_dbfs,
            squelch_open: sq_res.is_open,
            recording: self.recorder.is_recording(),
            state: sq_res.state,
        };

        let completed = segment.map(|seg| self.build_completed(seg));
        (telemetry, demod_out.audio_24khz, completed)
    }

    fn flush(&mut self, now: DateTime<Utc>) -> Option<CompletedTransmission> {
        self.recorder
            .flush(now)
            .map(|seg| self.build_completed(seg))
    }

    fn build_completed(&self, seg: RecordedSegment) -> CompletedTransmission {
        CompletedTransmission {
            slot: self.slot,
            name: self.name.clone(),
            frequency_hz: self.frequency_hz,
            modulation: self.modulation,
            start_time: seg.start_time,
            end_time: seg.end_time,
            duration_sec: seg.duration_sec,
            peak_rssi_dbfs: seg.peak_rssi_dbfs,
            sample_rate: AUDIO_SAMPLE_RATE,
            samples: seg.samples,
        }
    }
}

#[derive(Clone)]
struct NoiseFloorEstimator {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    inv_pwr_scale: f64,
    sample_rate: f64,
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    powers: Vec<f64>,
}

impl fmt::Debug for NoiseFloorEstimator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoiseFloorEstimator")
            .field("sample_rate", &self.sample_rate)
            .finish()
    }
}

impl NoiseFloorEstimator {
    fn new(sample_rate: u32) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(NOISE_FFT_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();
        let window: Vec<f32> = (0..NOISE_FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (TAU * i as f32 / NOISE_FFT_SIZE as f32).cos()))
            .collect();
        let sum_w2: f64 = window.iter().map(|&w| (w as f64) * (w as f64)).sum();
        let inv_pwr_scale = 1.0 / (NOISE_FFT_SIZE as f64 * sum_w2.max(1e-12));
        Self {
            fft,
            window,
            inv_pwr_scale,
            sample_rate: sample_rate.max(1) as f64,
            buf: vec![Complex::new(0.0, 0.0); NOISE_FFT_SIZE],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            powers: vec![0.0; NOISE_FFT_SIZE],
        }
    }

    /// Estimate median wideband noise power per Hz (`power / Hz`) across `NOISE_FFT_SIZE` bins.
    fn estimate_power_per_hz(&mut self, iq: &[Complex<f32>]) -> Option<f64> {
        if iq.len() < NOISE_FFT_SIZE {
            return None;
        }
        let step = (iq.len() / NOISE_FFT_SIZE).max(1);
        let offset = (iq.len() - NOISE_FFT_SIZE) / 2;
        let slice = if step == 1 {
            &iq[..NOISE_FFT_SIZE]
        } else {
            &iq[offset..offset + NOISE_FFT_SIZE]
        };
        for ((dst, &src), &w) in self.buf.iter_mut().zip(slice).zip(&self.window) {
            *dst = src * w;
        }
        self.fft
            .process_with_scratch(&mut self.buf, &mut self.scratch);
        let bin_bw = self.sample_rate / NOISE_FFT_SIZE as f64;
        for (dst, bin) in self.powers.iter_mut().zip(&self.buf) {
            *dst = (bin.norm_sqr() as f64) * self.inv_pwr_scale / bin_bw;
        }
        let mid = NOISE_FFT_SIZE / 2;
        let (_, median, _) = self.powers.select_nth_unstable_by(mid, f64::total_cmp);
        Some(*median)
    }
}

/// Multi-channel DSP orchestrator running 1-3 independent DDC/demodulation/squelch pipelines
/// concurrently over a single wideband RTL-SDR IQ stream.
#[derive(Debug, Clone)]
pub struct MultiChannelDsp {
    channels: Vec<ChannelPipeline>,
    focused_slot: u8,
    noise_estimator: NoiseFloorEstimator,
}

impl MultiChannelDsp {
    /// Construct pipelines for up to 3 active sub-channels inside the captured wideband IQ span.
    pub fn new(
        tuner_center_hz: u64,
        sample_rate: u32,
        slots: Vec<ActiveChannelSlot>,
        settings: &SystemSettings,
    ) -> Self {
        let channels: Vec<ChannelPipeline> = slots
            .iter()
            .take(MAX_ACTIVE_CHANNELS)
            .map(|slot| ChannelPipeline::new(tuner_center_hz, sample_rate, slot, settings))
            .collect();

        let focused_slot = slots
            .iter()
            .take(MAX_ACTIVE_CHANNELS)
            .find(|s| s.is_focused)
            .or_else(|| slots.first())
            .map(|s| s.slot)
            .unwrap_or(0);

        Self {
            channels,
            focused_slot,
            noise_estimator: NoiseFloorEstimator::new(sample_rate),
        }
    }

    /// Return the currently focused audio monitor slot index.
    pub fn focused_slot(&self) -> u8 {
        self.focused_slot
    }

    /// Switch the live audio monitor focus slot without interrupting recording on any slot.
    pub fn set_focused_slot(&mut self, slot: u8) {
        if self.channels.iter().any(|ch| ch.slot == slot) {
            self.focused_slot = slot;
        }
    }

    /// Dynamically update squelch threshold (dBFS) on a specific active slot.
    pub fn update_squelch(&mut self, slot: u8, threshold_dbfs: f32) {
        if let Some(ch) = self.channels.iter_mut().find(|ch| ch.slot == slot) {
            ch.recorder.set_threshold_dbfs(threshold_dbfs);
        }
    }

    /// Dynamically apply recording timing and squelch-tail suppression settings across all slots.
    pub fn update_recording_settings(&mut self, settings: &SystemSettings) {
        for ch in &mut self.channels {
            ch.recorder.update_recording_settings(
                settings.pre_roll_ms,
                settings.hang_time_ms,
                settings.min_speech_duration_ms,
                settings.max_transmission_sec,
                settings.enable_squelch_tail_suppression != 0,
            );
        }
    }

    /// Process one wideband IQ block across all armed channels concurrently.
    ///
    /// Returns `(channel_telemetry, focused_24khz_pcm, completed_transmissions)`.
    pub fn process_iq_block(
        &mut self,
        iq: &[Complex<f32>],
        now: DateTime<Utc>,
    ) -> (
        Vec<ChannelTelemetry>,
        Option<FocusedPcm>,
        Vec<CompletedTransmission>,
    ) {
        let mut ignored = 0u8;
        let (telemetry, focused_audio, completed, _) =
            self.process_iq_block_auto_focus(iq, now, false, &mut ignored);
        (telemetry, focused_audio, completed)
    }

    /// Process one wideband IQ block across all armed channels and optionally auto-switch
    /// `focused_slot` to the strongest active speaking slot when the focused slot is quiet.
    pub fn process_iq_block_auto_focus(
        &mut self,
        iq: &[Complex<f32>],
        now: DateTime<Utc>,
        allow_auto_focus: bool,
        manual_ignored_open_mask: &mut u8,
    ) -> (
        Vec<ChannelTelemetry>,
        Option<FocusedPcm>,
        Vec<CompletedTransmission>,
        bool,
    ) {
        let mut telemetry = Vec::with_capacity(self.channels.len());
        let mut slot_pcms: Vec<(u8, Vec<i16>)> = Vec::with_capacity(self.channels.len());
        let mut completed = Vec::new();
        let noise_density_pwr = self.noise_estimator.estimate_power_per_hz(iq);

        for ch in &mut self.channels {
            let (telem, pcm, tx) = ch.process_block(iq, noise_density_pwr, now);
            if !pcm.is_empty() {
                slot_pcms.push((ch.slot, pcm));
            }
            if let Some(done) = tx {
                completed.push(done);
            }
            telemetry.push(telem);
        }

        let mut open_mask = 0u8;
        for t in &telemetry {
            if t.squelch_open && t.slot < 8 {
                open_mask |= 1u8 << t.slot;
            }
        }
        *manual_ignored_open_mask &= open_mask;

        let mut focus_changed = false;
        if allow_auto_focus && telemetry.len() > 1 {
            let focused_is_open = telemetry
                .iter()
                .any(|t| t.slot == self.focused_slot && t.squelch_open);
            if !focused_is_open {
                let candidate = telemetry
                    .iter()
                    .filter(|t| {
                        t.squelch_open
                            && t.slot < 8
                            && (*manual_ignored_open_mask & (1u8 << t.slot)) == 0
                    })
                    .max_by(|a, b| {
                        a.squelch_metric_dbfs
                            .total_cmp(&b.squelch_metric_dbfs)
                            .then_with(|| b.slot.cmp(&a.slot))
                    })
                    .map(|t| t.slot);

                if let Some(next_slot) = candidate {
                    if next_slot != self.focused_slot {
                        self.focused_slot = next_slot;
                        focus_changed = true;
                    }
                }
            }
        }

        let focused_audio = slot_pcms
            .into_iter()
            .find(|(slot, _)| *slot == self.focused_slot);

        (telemetry, focused_audio, completed, focus_changed)
    }

    /// Flush all open transmissions (for example on IQ stream EOF or hardware disconnect).
    pub fn flush_all(&mut self, now: DateTime<Utc>) -> Vec<CompletedTransmission> {
        let mut flushed = Vec::new();
        for ch in &mut self.channels {
            if let Some(done) = ch.flush(now) {
                flushed.push(done);
            }
        }
        flushed
    }
}
