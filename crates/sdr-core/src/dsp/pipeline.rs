//! Parallel 1-3 channel DDC, demodulation, voice filtering, and hybrid squelch pipeline.

use chrono::{DateTime, Utc};
use num_complex::Complex;
use serde::{Deserialize, Serialize};

use crate::models::{ActiveChannelSlot, Modulation, SystemSettings};

use super::demod::ChannelDemodulator;
use super::filter::{VoiceBandpassFilter, AUDIO_SAMPLE_RATE};
use super::planner::MAX_ACTIVE_CHANNELS;
use super::squelch::{calculate_audio_rms_dbfs, RecordedSegment, SquelchRecorder, SquelchState};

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
        now: DateTime<Utc>,
    ) -> (ChannelTelemetry, Vec<i16>, Option<CompletedTransmission>) {
        let mut demod_out = self.demod.process_iq_block(iq);

        if self.modulation != Modulation::Wfm {
            self.voice_filter
                .process_inplace(&mut demod_out.audio_24khz);
        }

        // Hybrid squelch metric on unified [-100, 0] dBFS scale:
        // NFM/WFM use pre-demod RF channel power; AM/USB/LSB use post-demod voice-bandpass RMS VOX.
        let squelch_metric_dbfs = match self.modulation {
            Modulation::Nfm | Modulation::Wfm => demod_out.rf_rssi_dbfs,
            Modulation::Am | Modulation::Usb | Modulation::Lsb => {
                calculate_audio_rms_dbfs(&demod_out.audio_24khz)
            }
        };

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

/// Multi-channel DSP orchestrator running 1-3 independent DDC/demodulation/squelch pipelines
/// concurrently over a single wideband RTL-SDR IQ stream.
#[derive(Debug, Clone)]
pub struct MultiChannelDsp {
    channels: Vec<ChannelPipeline>,
    focused_slot: u8,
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
        let mut telemetry = Vec::with_capacity(self.channels.len());
        let mut focused_audio = None;
        let mut completed = Vec::new();

        for ch in &mut self.channels {
            let (telem, pcm, tx) = ch.process_block(iq, now);
            if ch.slot == self.focused_slot && !pcm.is_empty() {
                focused_audio = Some((ch.slot, pcm));
            }
            if let Some(done) = tx {
                completed.push(done);
            }
            telemetry.push(telem);
        }

        (telemetry, focused_audio, completed)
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
