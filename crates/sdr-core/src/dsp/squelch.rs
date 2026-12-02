//! Hybrid squelch evaluator (`CLOSED` / `OPEN` / `CLOSING`), audio RMS meter, and recording gate.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::filter::AUDIO_SAMPLE_RATE;
use super::ring_buffer::{samples_for_ms, AudioRingBuffer};

/// Minimum dBFS floor returned for digital silence or empty buffers.
pub const MIN_DBFS_FLOOR: f32 = -100.0;

/// Maximum dBFS ceiling.
pub const MAX_DBFS_CEIL: f32 = 0.0;

/// Squelch state machine state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum SquelchState {
    Closed,
    Open,
    Closing,
}

impl SquelchState {
    /// Return the canonical uppercase string representation (`CLOSED`, `OPEN`, `CLOSING`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "CLOSED",
            Self::Open => "OPEN",
            Self::Closing => "CLOSING",
        }
    }
}

impl fmt::Display for SquelchState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Edge transition emitted by [`SquelchEvaluator::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SquelchTransition {
    Opened,
    Closing,
    Reopened,
    Closed,
}

/// Output of evaluating one audio block against [`SquelchEvaluator`].
#[derive(Debug, Clone, PartialEq)]
pub struct SquelchResult {
    pub state: SquelchState,
    pub metric_dbfs: f32,
    pub is_open: bool,
    pub transition: Option<SquelchTransition>,
    pub pre_roll: Vec<i16>,
}

/// Compute DC-stripped RMS power in dBFS (`[-100.0, 0.0]`) for 16-bit mono PCM audio.
pub fn calculate_audio_rms_dbfs(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return MIN_DBFS_FLOOR;
    }

    let n = samples.len() as f64;
    let sum: f64 = samples.iter().map(|&s| s as f64).sum();
    let mean = sum / n;

    let mean_sq: f64 = samples
        .iter()
        .map(|&s| {
            let centered = s as f64 - mean;
            centered * centered
        })
        .sum::<f64>()
        / n;

    if mean_sq <= 1e-12 {
        return MIN_DBFS_FLOOR;
    }

    let rms = mean_sq.sqrt();
    if rms <= 1e-6 {
        return MIN_DBFS_FLOOR;
    }

    let dbfs = 20.0 * (rms / 32768.0).log10();
    (dbfs as f32).clamp(MIN_DBFS_FLOOR, MAX_DBFS_CEIL)
}

/// Stateful squelch FSM (`CLOSED` / `OPEN` / `CLOSING`) with `AudioRingBuffer` pre-roll.
#[derive(Debug, Clone)]
pub struct SquelchEvaluator {
    threshold_dbfs: f32,
    hang_time_ms: u32,
    pre_roll_ms: u32,
    sample_rate: u32,
    state: SquelchState,
    hang_time_remaining_ms: f64,
    ring_buffer: AudioRingBuffer,
}

impl SquelchEvaluator {
    /// Construct a new squelch evaluator initialized in `SquelchState::Closed`.
    pub fn new(threshold_dbfs: f32, hang_time_ms: u32, pre_roll_ms: u32, sample_rate: u32) -> Self {
        let safe_sr = sample_rate.max(1);
        Self {
            threshold_dbfs,
            hang_time_ms,
            pre_roll_ms,
            sample_rate: safe_sr,
            state: SquelchState::Closed,
            hang_time_remaining_ms: 0.0,
            ring_buffer: AudioRingBuffer::from_duration_ms(pre_roll_ms, safe_sr),
        }
    }

    /// Return the current squelch FSM state.
    pub fn state(&self) -> SquelchState {
        self.state
    }

    /// Return `true` when squelch is `OPEN` or `CLOSING`.
    pub fn is_open(&self) -> bool {
        matches!(self.state, SquelchState::Open | SquelchState::Closing)
    }

    /// Return the active squelch threshold in dBFS.
    pub fn threshold_dbfs(&self) -> f32 {
        self.threshold_dbfs
    }

    /// Update the squelch threshold dynamically without resetting audio buffers.
    pub fn set_threshold_dbfs(&mut self, threshold_dbfs: f32) {
        self.threshold_dbfs = threshold_dbfs;
    }

    /// Return the configured hang time in milliseconds.
    pub fn hang_time_ms(&self) -> u32 {
        self.hang_time_ms
    }

    /// Update the hang time dynamically.
    pub fn set_hang_time_ms(&mut self, hang_time_ms: u32) {
        self.hang_time_ms = hang_time_ms;
    }

    /// Return the configured pre-roll buffer duration in milliseconds.
    pub fn pre_roll_ms(&self) -> u32 {
        self.pre_roll_ms
    }

    /// Resize the pre-roll ring buffer dynamically while preserving recent samples.
    pub fn set_pre_roll_ms(&mut self, pre_roll_ms: u32) {
        self.pre_roll_ms = pre_roll_ms;
        self.ring_buffer
            .resize(samples_for_ms(pre_roll_ms, self.sample_rate));
    }

    /// Return remaining hang time in milliseconds while `CLOSING`.
    pub fn hang_time_remaining_ms(&self) -> f64 {
        self.hang_time_remaining_ms
    }

    /// Return the number of samples currently held in the pre-roll buffer.
    pub fn pre_roll_len(&self) -> usize {
        self.ring_buffer.len()
    }

    /// Reset state to `CLOSED`, zero hang timer, and clear pre-roll buffer.
    pub fn reset(&mut self) {
        self.state = SquelchState::Closed;
        self.hang_time_remaining_ms = 0.0;
        self.ring_buffer.clear();
    }

    /// Evaluate an audio block against an externally provided squelch metric (RF RSSI or audio VOX).
    pub fn evaluate(&mut self, audio_samples: &[i16], metric_dbfs: f32) -> SquelchResult {
        if audio_samples.is_empty() {
            return SquelchResult {
                state: self.state,
                metric_dbfs,
                is_open: self.is_open(),
                transition: None,
                pre_roll: Vec::new(),
            };
        }

        let chunk_ms = (audio_samples.len() as f64 / self.sample_rate as f64) * 1000.0;
        let above_threshold = metric_dbfs >= self.threshold_dbfs;

        match self.state {
            SquelchState::Closed => {
                if above_threshold {
                    self.state = SquelchState::Open;
                    self.hang_time_remaining_ms = self.hang_time_ms as f64;
                    let pre_roll = self.ring_buffer.take_all();
                    SquelchResult {
                        state: self.state,
                        metric_dbfs,
                        is_open: true,
                        transition: Some(SquelchTransition::Opened),
                        pre_roll,
                    }
                } else {
                    self.ring_buffer.write(audio_samples);
                    SquelchResult {
                        state: self.state,
                        metric_dbfs,
                        is_open: false,
                        transition: None,
                        pre_roll: Vec::new(),
                    }
                }
            }
            SquelchState::Open => {
                if above_threshold {
                    self.hang_time_remaining_ms = self.hang_time_ms as f64;
                    SquelchResult {
                        state: self.state,
                        metric_dbfs,
                        is_open: true,
                        transition: None,
                        pre_roll: Vec::new(),
                    }
                } else {
                    self.step_hang_countdown(
                        self.hang_time_ms as f64 - chunk_ms,
                        audio_samples,
                        metric_dbfs,
                        true,
                    )
                }
            }
            SquelchState::Closing => {
                if above_threshold {
                    self.state = SquelchState::Open;
                    self.hang_time_remaining_ms = self.hang_time_ms as f64;
                    SquelchResult {
                        state: self.state,
                        metric_dbfs,
                        is_open: true,
                        transition: Some(SquelchTransition::Reopened),
                        pre_roll: Vec::new(),
                    }
                } else {
                    let remaining = self.hang_time_remaining_ms - chunk_ms;
                    self.step_hang_countdown(remaining, audio_samples, metric_dbfs, false)
                }
            }
        }
    }

    /// Convenience helper evaluating post-demod audio RMS directly as the squelch metric.
    pub fn evaluate_audio(&mut self, audio_samples: &[i16]) -> SquelchResult {
        let metric = calculate_audio_rms_dbfs(audio_samples);
        self.evaluate(audio_samples, metric)
    }

    fn step_hang_countdown(
        &mut self,
        remaining_ms: f64,
        audio_samples: &[i16],
        metric_dbfs: f32,
        from_open: bool,
    ) -> SquelchResult {
        if remaining_ms <= 1e-6 {
            self.state = SquelchState::Closed;
            self.hang_time_remaining_ms = 0.0;
            self.ring_buffer.write(audio_samples);
            SquelchResult {
                state: self.state,
                metric_dbfs,
                is_open: false,
                transition: Some(SquelchTransition::Closed),
                pre_roll: Vec::new(),
            }
        } else {
            self.state = SquelchState::Closing;
            self.hang_time_remaining_ms = remaining_ms;
            SquelchResult {
                state: self.state,
                metric_dbfs,
                is_open: true,
                transition: if from_open {
                    Some(SquelchTransition::Closing)
                } else {
                    None
                },
                pre_roll: Vec::new(),
            }
        }
    }
}

/// Completed raw audio segment emitted by [`SquelchRecorder`] before channel metadata enrichment.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedSegment {
    pub start_time: DateTime<Utc>,
    pub end_time: DateTime<Utc>,
    pub duration_sec: f64,
    pub peak_rssi_dbfs: f64,
    pub samples: Vec<i16>,
}

/// Stateful transmission recorder wrapping [`SquelchEvaluator`] with min duration, max duration,
/// and squelch-tail suppression (trimming trailing `CLOSING` silence).
#[derive(Debug, Clone)]
pub struct SquelchRecorder {
    evaluator: SquelchEvaluator,
    sample_rate: u32,
    min_speech_duration_ms: u32,
    max_transmission_sec: u32,
    enable_squelch_tail_suppression: bool,
    active_samples: Vec<i16>,
    active_start_time: Option<DateTime<Utc>>,
    active_open_samples: usize,
    closing_tail_samples: usize,
    peak_rf_rssi_dbfs: f64,
}

impl SquelchRecorder {
    /// Construct a new [`SquelchRecorder`] for 24 kHz mono audio.
    pub fn new(
        threshold_dbfs: f32,
        hang_time_ms: u32,
        pre_roll_ms: u32,
        min_speech_duration_ms: u32,
        max_transmission_sec: u32,
        enable_squelch_tail_suppression: bool,
    ) -> Self {
        Self {
            evaluator: SquelchEvaluator::new(
                threshold_dbfs,
                hang_time_ms,
                pre_roll_ms,
                AUDIO_SAMPLE_RATE,
            ),
            sample_rate: AUDIO_SAMPLE_RATE,
            min_speech_duration_ms,
            max_transmission_sec,
            enable_squelch_tail_suppression,
            active_samples: Vec::new(),
            active_start_time: None,
            active_open_samples: 0,
            closing_tail_samples: 0,
            peak_rf_rssi_dbfs: MIN_DBFS_FLOOR as f64,
        }
    }

    /// Borrow the underlying [`SquelchEvaluator`].
    pub fn evaluator(&self) -> &SquelchEvaluator {
        &self.evaluator
    }

    /// Update squelch threshold dynamically.
    pub fn set_threshold_dbfs(&mut self, threshold_dbfs: f32) {
        self.evaluator.set_threshold_dbfs(threshold_dbfs);
    }

    /// Update recording timing/suppression parameters dynamically.
    pub fn update_recording_settings(
        &mut self,
        pre_roll_ms: u32,
        hang_time_ms: u32,
        min_speech_duration_ms: u32,
        max_transmission_sec: u32,
        enable_squelch_tail_suppression: bool,
    ) {
        self.evaluator.set_pre_roll_ms(pre_roll_ms);
        self.evaluator.set_hang_time_ms(hang_time_ms);
        self.min_speech_duration_ms = min_speech_duration_ms;
        self.max_transmission_sec = max_transmission_sec;
        self.enable_squelch_tail_suppression = enable_squelch_tail_suppression;
    }

    /// Return `true` if a transmission is currently accumulating.
    pub fn is_recording(&self) -> bool {
        self.evaluator.is_open() && !self.active_samples.is_empty()
    }

    /// Process one 24 kHz audio block using `squelch_metric_dbfs` for gating and `rf_rssi_dbfs`
    /// for peak RF RSSI tracking. Returns `(squelch_result, Option<RecordedSegment>)`.
    pub fn process_block(
        &mut self,
        audio_samples: &[i16],
        squelch_metric_dbfs: f32,
        rf_rssi_dbfs: f32,
        now: DateTime<Utc>,
    ) -> (SquelchResult, Option<RecordedSegment>) {
        let result = self.evaluator.evaluate(audio_samples, squelch_metric_dbfs);
        let mut completed = None;

        if result.transition == Some(SquelchTransition::Opened) {
            self.active_start_time = Some(now);
            self.active_samples.clear();
            self.active_samples.extend_from_slice(&result.pre_roll);
            self.active_samples.extend_from_slice(audio_samples);
            self.active_open_samples = audio_samples.len();
            self.closing_tail_samples = 0;
            self.peak_rf_rssi_dbfs = rf_rssi_dbfs as f64;
        } else if result.is_open {
            if self.active_start_time.is_none() {
                self.active_start_time = Some(now);
            }
            self.active_samples.extend_from_slice(audio_samples);
            self.peak_rf_rssi_dbfs = self.peak_rf_rssi_dbfs.max(rf_rssi_dbfs as f64);
            if result.state == SquelchState::Open {
                self.active_open_samples += audio_samples.len();
                self.closing_tail_samples = 0;
            } else {
                self.closing_tail_samples += audio_samples.len();
            }
        }

        if result.transition == Some(SquelchTransition::Closed)
            || (!result.is_open && !self.active_samples.is_empty())
        {
            completed = self.finalize_active(now);
        } else if !self.active_samples.is_empty() && self.max_transmission_sec > 0 {
            let max_samples = self.max_transmission_sec as usize * self.sample_rate as usize;
            if self.active_samples.len() >= max_samples {
                completed = self.finalize_active(now);
                self.active_start_time = Some(now);
                self.peak_rf_rssi_dbfs = rf_rssi_dbfs as f64;
            }
        }

        (result, completed)
    }

    /// Flush any currently active transmission (for example on IQ stream EOF or hardware unplug).
    ///
    /// Returns `Some` if active speech meets `min_speech_duration_ms`, or `None` if discarded.
    pub fn flush(&mut self, now: DateTime<Utc>) -> Option<RecordedSegment> {
        let segment = self.finalize_active(now);
        self.evaluator.reset();
        segment
    }

    fn finalize_active(&mut self, now: DateTime<Utc>) -> Option<RecordedSegment> {
        if self.active_samples.is_empty() {
            self.reset_active_tracking();
            return None;
        }

        let min_samples = samples_for_ms(self.min_speech_duration_ms, self.sample_rate);
        if self.active_open_samples < min_samples {
            self.reset_active_tracking();
            return None;
        }

        let mut samples = std::mem::take(&mut self.active_samples);
        if self.enable_squelch_tail_suppression && self.closing_tail_samples > 0 {
            let keep_len = samples.len().saturating_sub(self.closing_tail_samples);
            samples.truncate(keep_len);
        }

        let start_time = self.active_start_time.unwrap_or(now);
        let peak_rssi_dbfs = self.peak_rf_rssi_dbfs;
        self.reset_active_tracking();

        if samples.is_empty() {
            return None;
        }

        let duration_sec = samples.len() as f64 / self.sample_rate as f64;
        Some(RecordedSegment {
            start_time,
            end_time: now.max(start_time),
            duration_sec,
            peak_rssi_dbfs,
            samples,
        })
    }

    fn reset_active_tracking(&mut self) {
        self.active_samples.clear();
        self.active_start_time = None;
        self.active_open_samples = 0;
        self.closing_tail_samples = 0;
        self.peak_rf_rssi_dbfs = MIN_DBFS_FLOOR as f64;
    }
}
