use std::f64::consts::TAU;

use chrono::{DateTime, Duration, TimeZone, Utc};
use num_complex::Complex;
use sdr_core::dsp::filter::VoiceBandpassFilter;
use sdr_core::dsp::pipeline::{ChannelTelemetry, CompletedTransmission, MultiChannelDsp};
use sdr_core::dsp::ring_buffer::AudioRingBuffer;
use sdr_core::dsp::squelch::{calculate_audio_rms_dbfs, SquelchEvaluator, SquelchState};
use sdr_core::models::{ActiveChannelSlot, Modulation, SystemSettings};

fn make_slot(
    slot: u8,
    name: &str,
    frequency_hz: u64,
    modulation: Modulation,
    squelch_threshold: f64,
    is_focused: bool,
) -> ActiveChannelSlot {
    ActiveChannelSlot {
        slot,
        preset_id: Some(1),
        name: name.to_string(),
        frequency_hz,
        modulation,
        squelch_threshold,
        is_focused,
    }
}

fn make_settings(
    pre_roll_ms: u32,
    hang_time_ms: u32,
    min_speech_duration_ms: u32,
    max_transmission_sec: u32,
    enable_squelch_tail_suppression: i32,
) -> SystemSettings {
    SystemSettings {
        pre_roll_ms,
        hang_time_ms,
        min_speech_duration_ms,
        max_transmission_sec,
        enable_squelch_tail_suppression,
        ..SystemSettings::default()
    }
}

/// Deterministic lightweight PRNG (xorshift64*) for fast noise generation in debug builds.
struct FastRng(u64);

impl FastRng {
    fn next_f32_signed(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let v = self.0.wrapping_mul(0x2545F4914F6CDD1D);
        // Map top 24 bits into [-1.0, 1.0)
        ((v >> 40) as f32) / 8_388_608.0 - 1.0
    }
}

fn add_noise(buf: &mut [Complex<f32>], rng: &mut FastRng, amplitude: f32) {
    for sample in buf.iter_mut() {
        sample.re += rng.next_f32_signed() * amplitude;
        sample.im += rng.next_f32_signed() * amplitude;
    }
}

/// Add a frequency-modulated complex carrier using continuous phase tracking.
struct FmSignalGen {
    rf_phase: f64,
    mod_phase: f64,
}

impl FmSignalGen {
    fn new() -> Self {
        Self {
            rf_phase: 0.0,
            mod_phase: 0.0,
        }
    }

    fn add_to_block(
        &mut self,
        buf: &mut [Complex<f32>],
        offset_hz: f64,
        sample_rate: f64,
        amplitude: f32,
        tone_hz: f64,
        deviation_hz: f64,
    ) {
        let base_omega = TAU * offset_hz / sample_rate;
        let mod_omega = TAU * tone_hz / sample_rate;
        let dev_omega = TAU * deviation_hz / sample_rate;
        for sample in buf.iter_mut() {
            let inst_omega = base_omega + dev_omega * self.mod_phase.sin();
            self.rf_phase = (self.rf_phase + inst_omega).rem_euclid(TAU);
            self.mod_phase = (self.mod_phase + mod_omega).rem_euclid(TAU);
            let (s, c) = self.rf_phase.sin_cos();
            sample.re += amplitude * c as f32;
            sample.im += amplitude * s as f32;
        }
    }
}

/// Add an unmodulated or AM-modulated complex carrier.
fn add_am_carrier(
    buf: &mut [Complex<f32>],
    sample_index_start: usize,
    offset_hz: f64,
    sample_rate: f64,
    carrier_amp: f64,
    mod_depth: f64,
    tone_hz: f64,
) {
    let omega_rf = TAU * offset_hz / sample_rate;
    let omega_mod = TAU * tone_hz / sample_rate;
    let step_rf = Complex::new(omega_rf.cos(), omega_rf.sin());
    let p0 = omega_rf * sample_index_start as f64;
    let mut osc_rf = Complex::new(p0.cos(), p0.sin());

    for (i, sample) in buf.iter_mut().enumerate() {
        let env = if mod_depth > 0.0 {
            let mod_p = omega_mod * (sample_index_start + i) as f64;
            carrier_amp * (1.0 + mod_depth * mod_p.sin())
        } else {
            carrier_amp
        };
        sample.re += (env * osc_rf.re) as f32;
        sample.im += (env * osc_rf.im) as f32;
        osc_rf *= step_rf;
        if (i & 511) == 511 {
            let norm = osc_rf.norm();
            if norm > 0.0 {
                osc_rf /= norm;
            }
        }
    }
}

/// Measure relative energy around a target audio frequency using Goertzel power.
fn goertzel_rms(samples: &[i16], target_hz: f64, sample_rate: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let w = TAU * target_hz / sample_rate;
    let coeff = 2.0 * w.cos();
    let mut s1 = 0.0f64;
    let mut s2 = 0.0f64;
    for &x in samples {
        let s0 = (x as f64) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (power.max(0.0).sqrt()) / (samples.len() as f64)
}

#[test]
fn test_three_simultaneous_nfm_channels_record_independently() {
    let sample_rate: u32 = 2_048_000;
    let tuner_center_hz: u64 = 434_700_000;
    let block_samples: usize = (sample_rate as usize) / 20; // 50 ms = 102,400 samples
    let settings = make_settings(150, 300, 200, 300, 1);

    let slots = vec![
        make_slot(0, "CH1 434.650", 434_650_000, Modulation::Nfm, -35.0, true),
        make_slot(1, "CH2 434.750", 434_750_000, Modulation::Nfm, -35.0, false),
        make_slot(2, "CH3 434.850", 434_850_000, Modulation::Nfm, -35.0, false),
    ];

    let mut dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, slots, &settings);
    let mut rng = FastRng(0xDEAD_BEEF_CAFE_BABEu64);
    let mut fm_slot0 = FmSignalGen::new();
    let mut fm_slot2 = FmSignalGen::new();

    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 2, 10, 0, 0).unwrap();
    let mut completed: Vec<CompletedTransmission> = Vec::new();
    let mut slot1_ever_opened = false;
    let mut focused_pcm_total = 0usize;

    // 600 ms (12 blocks) of active FM carriers on slots 0 and 2, followed by 1.2 s (24 blocks) of noise.
    for block_idx in 0..36 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.002);

        if block_idx < 12 {
            // Slot 0 at -50 kHz, Slot 2 at +150 kHz; Slot 1 (+50 kHz) stays silent noise.
            fm_slot0.add_to_block(
                &mut iq,
                -50_000.0,
                sample_rate as f64,
                0.35,
                1_000.0,
                3_000.0,
            );
            fm_slot2.add_to_block(
                &mut iq,
                150_000.0,
                sample_rate as f64,
                0.30,
                1_000.0,
                3_000.0,
            );
        }

        let now = t0 + Duration::milliseconds(block_idx * 50);
        let (telemetry, focused_audio, mut done) = dsp.process_iq_block(&iq, now);
        let _: &[ChannelTelemetry] = &telemetry;

        assert_eq!(telemetry.len(), 3);
        if telemetry[1].squelch_open || telemetry[1].recording {
            slot1_ever_opened = true;
        }
        if let Some((slot, pcm)) = focused_audio {
            assert_eq!(slot, 0);
            focused_pcm_total += pcm.len();
        }
        completed.append(&mut done);
    }

    assert!(
        !slot1_ever_opened,
        "silent slot 1 at 434.750 MHz must never trigger squelch"
    );
    assert!(
        focused_pcm_total >= 24_000,
        "focused slot 0 must emit 24 kHz PCM frames"
    );

    let slot0_txs: Vec<&CompletedTransmission> =
        completed.iter().filter(|tx| tx.slot == 0).collect();
    let slot1_txs: Vec<&CompletedTransmission> =
        completed.iter().filter(|tx| tx.slot == 1).collect();
    let slot2_txs: Vec<&CompletedTransmission> =
        completed.iter().filter(|tx| tx.slot == 2).collect();

    assert_eq!(slot0_txs.len(), 1, "slot 0 should emit 1 transmission");
    assert_eq!(slot1_txs.len(), 0, "slot 1 should emit 0 transmissions");
    assert_eq!(slot2_txs.len(), 1, "slot 2 should emit 1 transmission");

    assert_eq!(slot0_txs[0].frequency_hz, 434_650_000);
    assert_eq!(slot0_txs[0].modulation, Modulation::Nfm);
    assert_eq!(slot2_txs[0].frequency_hz, 434_850_000);
    assert_eq!(slot2_txs[0].modulation, Modulation::Nfm);
    assert!(slot0_txs[0].duration_sec >= 0.45);
    assert!(slot2_txs[0].duration_sec >= 0.45);

    // Verify both NFM channels actually demodulated the 1 kHz audio tone.
    let tone0 = goertzel_rms(&slot0_txs[0].samples, 1_000.0, 24_000.0);
    let tone2 = goertzel_rms(&slot2_txs[0].samples, 1_000.0, 24_000.0);
    assert!(
        tone0 > 1_000.0,
        "slot 0 demodulated audio should contain strong 1 kHz tone (got {tone0})"
    );
    assert!(
        tone2 > 1_000.0,
        "slot 2 demodulated audio should contain strong 1 kHz tone (got {tone2})"
    );
}

#[test]
fn test_hybrid_squelch_metric_am_vox_vs_nfm_rf() {
    let sample_rate: u32 = 2_048_000;
    let tuner_center_hz: u64 = 118_250_000;
    let block_samples: usize = (sample_rate as usize) / 20; // 50 ms
    let settings = make_settings(100, 200, 150, 300, 1);

    let slots = vec![
        make_slot(0, "AM Airband", 118_200_000, Modulation::Am, -30.0, true),
        make_slot(1, "NFM Simplex", 118_300_000, Modulation::Nfm, -30.0, false),
    ];

    let mut dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, slots, &settings);
    let mut rng = FastRng(0x1234_5678_9ABC_DEF0u64);
    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 2, 10, 5, 0).unwrap();
    let mut sample_cursor = 0usize;

    // Phase 1: Pure noise (150 ms = 3 blocks) -> both NFM and AM stay CLOSED, NFM metric == rf_rssi_dbfs.
    for b in 0..3 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.001);
        let (telemetry, _, _) = dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        assert_eq!(telemetry[1].state, SquelchState::Closed);
        assert!(
            (telemetry[1].squelch_metric_dbfs - telemetry[1].rf_rssi_dbfs).abs() < 1e-4,
            "NFM squelch_metric_dbfs ({}) must equal rf_rssi_dbfs ({})",
            telemetry[1].squelch_metric_dbfs,
            telemetry[1].rf_rssi_dbfs
        );
        assert_eq!(telemetry[0].state, SquelchState::Closed);
        sample_cursor += block_samples;
    }

    // Phase 2: Strong unmodulated carriers on both channels (250 ms = 5 blocks).
    // NFM opens immediately on RF carrier power; AM has high RF RSSI but low voice RMS VOX and stays CLOSED.
    let mut last_am_telem = None;
    let mut last_nfm_telem = None;
    for b in 3..8 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.0005);
        add_am_carrier(
            &mut iq,
            sample_cursor,
            -50_000.0,
            sample_rate as f64,
            0.4,
            0.0,
            1_000.0,
        );
        add_am_carrier(
            &mut iq,
            sample_cursor,
            50_000.0,
            sample_rate as f64,
            0.4,
            0.0,
            1_000.0,
        );
        let (telemetry, _, _) = dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        last_am_telem = Some(telemetry[0].clone());
        last_nfm_telem = Some(telemetry[1].clone());
        sample_cursor += block_samples;
    }

    let nfm_unmod = last_nfm_telem.unwrap();
    let am_unmod = last_am_telem.unwrap();
    assert_eq!(nfm_unmod.state, SquelchState::Open);
    assert!(nfm_unmod.squelch_open);
    assert!((nfm_unmod.squelch_metric_dbfs - nfm_unmod.rf_rssi_dbfs).abs() < 1e-4);

    assert!(
        am_unmod.rf_rssi_dbfs > -15.0,
        "AM unmodulated carrier must register strong RF RSSI (got {})",
        am_unmod.rf_rssi_dbfs
    );
    assert!(
        am_unmod.squelch_metric_dbfs < -35.0,
        "AM squelch_metric_dbfs must stay low on unmodulated carrier (got {})",
        am_unmod.squelch_metric_dbfs
    );
    assert_eq!(am_unmod.state, SquelchState::Closed);

    // Phase 3: Apply 1 kHz AM modulation -> AM VOX metric rises and opens squelch.
    let mut am_opened = false;
    for b in 8..14 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.0005);
        add_am_carrier(
            &mut iq,
            sample_cursor,
            -50_000.0,
            sample_rate as f64,
            0.4,
            0.65,
            1_000.0,
        );
        let (telemetry, _, _) = dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        if telemetry[0].squelch_open && telemetry[0].squelch_metric_dbfs > -20.0 {
            am_opened = true;
        }
        sample_cursor += block_samples;
    }
    assert!(
        am_opened,
        "AM must open squelch when 1 kHz voice modulation is applied"
    );

    // Verify dynamic squelch update raises threshold above current metric and closes NFM on noise.
    dsp.update_squelch(0, -5.0);
    let noise = vec![Complex::new(0.0f32, 0.0f32); block_samples];
    for b in 14..22 {
        dsp.process_iq_block(&noise, t0 + Duration::milliseconds(b * 50));
    }
    let (final_telem, _, _) = dsp.process_iq_block(&noise, t0 + Duration::milliseconds(22 * 50));
    assert_eq!(final_telem[0].state, SquelchState::Closed);
}

#[test]
fn test_flush_all_on_eof_saves_active_transmission_or_drops_short_clip() {
    let sample_rate: u32 = 1_024_000;
    let tuner_center_hz: u64 = 434_700_000;
    let block_samples: usize = (sample_rate as usize) / 20; // 50 ms
    let settings = make_settings(100, 400, 300, 300, 1);

    let slots = vec![
        make_slot(0, "Long Clip", 434_650_000, Modulation::Nfm, -35.0, true),
        make_slot(1, "Short Burst", 434_750_000, Modulation::Nfm, -35.0, false),
    ];
    let mut dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, slots, &settings);
    let mut fm0 = FmSignalGen::new();
    let mut fm1 = FmSignalGen::new();
    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 2, 10, 10, 0).unwrap();

    // Feed 500 ms (10 blocks) on slot 0 (exceeds 300 ms min_speech_duration_ms),
    // and only 100 ms (2 blocks, blocks 8..10) on slot 1 (below 300 ms).
    for b in 0..10 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        fm0.add_to_block(
            &mut iq,
            -50_000.0,
            sample_rate as f64,
            0.35,
            1_000.0,
            3_000.0,
        );
        if b >= 8 {
            fm1.add_to_block(
                &mut iq,
                50_000.0,
                sample_rate as f64,
                0.35,
                1_000.0,
                3_000.0,
            );
        }
        let (_, _, done) = dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        assert!(
            done.is_empty(),
            "neither channel should have closed before EOF"
        );
    }

    let flushed = dsp.flush_all(t0 + Duration::milliseconds(500));
    assert_eq!(
        flushed.len(),
        1,
        "flush_all should save slot 0 (500 ms) and discard slot 1 (100 ms)"
    );
    assert_eq!(flushed[0].slot, 0);
    assert_eq!(flushed[0].frequency_hz, 434_650_000);
    assert!(flushed[0].duration_sec >= 0.45);
}

#[test]
fn test_voice_bandpass_filter_and_ring_buffer_and_squelch_fsm() {
    // 1. VoiceBandpassFilter attenuates 50 Hz and 8000 Hz while passing 1000 Hz.
    let mut tone_50 = Vec::with_capacity(12_000);
    let mut tone_1000 = Vec::with_capacity(12_000);
    let mut tone_8000 = Vec::with_capacity(12_000);
    for i in 0..12_000 {
        let t = i as f64 / 24_000.0;
        tone_50.push(((TAU * 50.0 * t).sin() * 10_000.0).round() as i16);
        tone_1000.push(((TAU * 1_000.0 * t).sin() * 10_000.0).round() as i16);
        tone_8000.push(((TAU * 8_000.0 * t).sin() * 10_000.0).round() as i16);
    }

    let mut vf = VoiceBandpassFilter::new(24_000);
    let out_50 = vf.process(&tone_50);
    vf.reset();
    let out_1000 = vf.process(&tone_1000);
    vf.reset();
    let out_8000 = vf.process(&tone_8000);

    let max_abs = |slice: &[i16]| slice.iter().map(|s| s.saturating_abs()).max().unwrap_or(0);
    assert!(max_abs(&out_1000[6000..]) > 9_500);
    assert!(max_abs(&out_50[6000..]) < 500);
    assert!(max_abs(&out_8000[6000..]) < 1_000);

    // 2. AudioRingBuffer FIFO eviction.
    let mut ring = AudioRingBuffer::new(5);
    ring.write(&[1, 2, 3]);
    ring.write(&[4, 5, 6, 7]);
    assert_eq!(ring.read_all(), vec![3, 4, 5, 6, 7]);
    assert_eq!(ring.take_all(), vec![3, 4, 5, 6, 7]);
    assert!(ring.is_empty());

    // 3. SquelchEvaluator CLOSED -> OPEN -> CLOSING -> OPEN -> CLOSING -> CLOSED.
    let tone_chunk: Vec<i16> = (0..1200)
        .map(|i| ((TAU * 1_000.0 * (i as f64 / 24_000.0)).sin() * 25_000.0).round() as i16)
        .collect();
    let silence_chunk = vec![0i16; 1200];
    assert!(calculate_audio_rms_dbfs(&tone_chunk) > -6.0);
    assert_eq!(calculate_audio_rms_dbfs(&silence_chunk), -100.0);

    let mut eval = SquelchEvaluator::new(-40.0, 100, 150, 24_000);
    assert_eq!(eval.state(), SquelchState::Closed);

    // Pre-roll accumulates 2 silence chunks (100 ms).
    assert!(!eval.evaluate_audio(&silence_chunk).is_open);
    assert!(!eval.evaluate_audio(&silence_chunk).is_open);

    // Opens and flushes 2400 pre-roll samples.
    let open_res = eval.evaluate_audio(&tone_chunk);
    assert_eq!(open_res.state, SquelchState::Open);
    assert_eq!(open_res.pre_roll.len(), 2400);

    // 1 silence chunk -> CLOSING, then tone -> reopens.
    let closing_res = eval.evaluate_audio(&silence_chunk);
    assert_eq!(closing_res.state, SquelchState::Closing);
    assert!(closing_res.is_open);

    let reopen_res = eval.evaluate_audio(&tone_chunk);
    assert_eq!(reopen_res.state, SquelchState::Open);

    // 2 silence chunks (100 ms) expire hang_time_ms=100 -> CLOSED.
    assert_eq!(
        eval.evaluate_audio(&silence_chunk).state,
        SquelchState::Closing
    );
    let closed_res = eval.evaluate_audio(&silence_chunk);
    assert_eq!(closed_res.state, SquelchState::Closed);
    assert!(!closed_res.is_open);
}

#[test]
fn test_wfm_usb_lsb_demodulators_and_tail_suppression() {
    let sample_rate: u32 = 2_048_000;
    let tuner_center_hz: u64 = 100_000_000;
    let block_samples: usize = (sample_rate as usize) / 20;
    let settings = make_settings(50, 250, 150, 300, 1);

    let slots = vec![
        make_slot(0, "WFM", 99_600_000, Modulation::Wfm, -35.0, true),
        make_slot(1, "USB", 100_100_000, Modulation::Usb, -35.0, false),
        make_slot(2, "LSB", 100_300_000, Modulation::Lsb, -35.0, false),
    ];
    let mut dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, slots, &settings);
    let mut wfm_gen = FmSignalGen::new();
    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 2, 10, 15, 0).unwrap();
    let mut completed = Vec::new();
    let mut cursor = 0usize;

    for b in 0..20 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        if b < 6 {
            // Active WFM at -400 kHz, USB (+100 kHz + 1 kHz tone), LSB (+300 kHz - 1 kHz tone)
            wfm_gen.add_to_block(
                &mut iq,
                -400_000.0,
                sample_rate as f64,
                0.35,
                1_000.0,
                50_000.0,
            );
            add_am_carrier(
                &mut iq,
                cursor,
                100_000.0 + 1_000.0,
                sample_rate as f64,
                0.4,
                0.0,
                0.0,
            );
            add_am_carrier(
                &mut iq,
                cursor,
                300_000.0 - 1_000.0,
                sample_rate as f64,
                0.4,
                0.0,
                0.0,
            );
        }
        cursor += block_samples;
        let (_, _, mut done) = dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        completed.append(&mut done);
    }

    assert_eq!(
        completed.len(),
        3,
        "WFM, USB, and LSB should each complete 1 transmission"
    );
    for mod_kind in [Modulation::Wfm, Modulation::Usb, Modulation::Lsb] {
        let tx = completed
            .iter()
            .find(|tx| tx.modulation == mod_kind)
            .unwrap_or_else(|| panic!("missing completed transmission for {mod_kind}"));
        let tone = goertzel_rms(&tx.samples, 1_000.0, 24_000.0);
        assert!(
            tone > 800.0,
            "{mod_kind} should demodulate a clear 1 kHz tone (got {tone})"
        );
        // Squelch-tail suppression trims the 250 ms CLOSING tail, so duration stays near 300 ms + 50 ms pre-roll (~0.35s), not 0.60s.
        assert!(
            tx.duration_sec <= 0.42,
            "{mod_kind} squelch-tail suppression should trim trailing silence (got {:.3}s)",
            tx.duration_sec
        );
    }
}

#[test]
fn test_ssb_sideband_rejection_wfm_bypass_low_rate_and_max_duration() {
    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 2, 10, 20, 0).unwrap();

    // 1. USB rejects lower-sideband (-1 kHz) energy and LSB rejects upper-sideband (+1 kHz) energy.
    let sample_rate = 250_000u32; // Exercises cic_decim == 1 bypass path
    let center_hz = 14_200_000u64;
    let block_samples = (sample_rate as usize) / 20; // 50 ms = 12,500 samples
    let settings = make_settings(50, 200, 100, 300, 1);

    let slots = vec![
        make_slot(0, "USB", 14_150_000, Modulation::Usb, -35.0, true),
        make_slot(1, "LSB", 14_250_000, Modulation::Lsb, -35.0, false),
    ];
    let mut dsp = MultiChannelDsp::new(center_hz, sample_rate, slots, &settings);

    // Put an LSB tone (-1 kHz) onto slot 0 (USB) and a USB tone (+1 kHz) onto slot 1 (LSB).
    for b in 0..8 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_am_carrier(
            &mut iq,
            b * block_samples,
            -50_000.0 - 1_000.0,
            sample_rate as f64,
            0.4,
            0.0,
            0.0,
        );
        add_am_carrier(
            &mut iq,
            b * block_samples,
            50_000.0 + 1_000.0,
            sample_rate as f64,
            0.4,
            0.0,
            0.0,
        );
        let (telem, _, done) =
            dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b as i64 * 50));
        assert!(done.is_empty());
        assert_eq!(telem[0].state, SquelchState::Closed);
        assert_eq!(telem[1].state, SquelchState::Closed);
    }

    // 2. WFM bypasses the 300-3200 Hz VoiceBandpassFilter (passes a 5 kHz tone cleanly),
    //    and max_transmission_sec = 1 splits a 2.3 s transmission while set_focused_slot switches audio.
    let wfm_sr = 1_024_000u32;
    let wfm_block = (wfm_sr as usize) / 20;
    let split_settings = make_settings(0, 200, 100, 1, 1);
    let wfm_slots = vec![
        make_slot(0, "WFM Wide", 99_800_000, Modulation::Wfm, -35.0, true),
        make_slot(1, "NFM Narrow", 100_100_000, Modulation::Nfm, -35.0, false),
    ];
    let mut wfm_dsp = MultiChannelDsp::new(100_000_000, wfm_sr, wfm_slots, &split_settings);
    let mut wfm_gen = FmSignalGen::new();
    let mut nfm_gen = FmSignalGen::new();
    let mut split_txs = Vec::new();
    let mut wfm_5k_pcm = Vec::new();
    let mut nfm_5k_pcm = Vec::new();

    for b in 0..46 {
        if b == 23 {
            wfm_dsp.set_focused_slot(1);
            let mut updated = split_settings.clone();
            updated.enable_squelch_tail_suppression = 0;
            wfm_dsp.update_recording_settings(&updated);
        }
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); wfm_block];
        wfm_gen.add_to_block(&mut iq, -200_000.0, wfm_sr as f64, 0.4, 5_000.0, 40_000.0);
        nfm_gen.add_to_block(&mut iq, 100_000.0, wfm_sr as f64, 0.4, 5_000.0, 3_000.0);
        let (_, focused_audio, mut done) =
            wfm_dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        if let Some((slot, pcm)) = focused_audio {
            if slot == 0 && b >= 4 {
                wfm_5k_pcm.extend_from_slice(&pcm);
            } else if slot == 1 && b >= 25 {
                nfm_5k_pcm.extend_from_slice(&pcm);
            }
        }
        split_txs.append(&mut done);
    }

    let wfm_5k = goertzel_rms(&wfm_5k_pcm, 5_000.0, 24_000.0);
    let nfm_5k = goertzel_rms(&nfm_5k_pcm, 5_000.0, 24_000.0);
    assert!(
        wfm_5k > nfm_5k * 2.5 && wfm_5k > 2_000.0,
        "WFM must bypass 3.2 kHz voice filter to pass 5 kHz audio (WFM={wfm_5k}, NFM={nfm_5k})"
    );

    let wfm_splits = split_txs.iter().filter(|tx| tx.slot == 0).count();
    assert!(
        wfm_splits >= 2,
        "max_transmission_sec=1 should split a 2.3s WFM transmission into >=2 segments (got {wfm_splits})"
    );
}

#[test]
fn test_tight_12_5khz_nfm_channels_do_not_cross_trigger_recording() {
    let sample_rate: u32 = 2_048_000;
    let tuner_center_hz: u64 = 434_635_000;
    let block_samples: usize = (sample_rate as usize) / 20;
    let settings = make_settings(100, 150, 100, 300, 1);

    let slots = vec![
        make_slot(0, "CH1 434.6500", 434_650_000, Modulation::Nfm, -42.0, true),
        make_slot(1, "CH2 434.6625", 434_662_500, Modulation::Nfm, -42.0, false),
        make_slot(2, "CH3 434.6750", 434_675_000, Modulation::Nfm, -42.0, false),
    ];

    let mut dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, slots, &settings);
    let mut rng = FastRng(0xFEED_1234_5678_ABCDu64);
    let mut fm_slot0 = FmSignalGen::new();
    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 3, 8, 0, 0).unwrap();

    let mut slot0_rec = false;
    let mut neighbor_opened = false;

    for b in 0..16 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.002);
        fm_slot0.add_to_block(&mut iq, 15_000.0, sample_rate as f64, 0.5, 1_000.0, 2_500.0);
        let (telem, _, _) = dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        if b >= 3 {
            slot0_rec |= telem[0].recording;
            if telem[1].squelch_open
                || telem[1].recording
                || telem[2].squelch_open
                || telem[2].recording
            {
                neighbor_opened = true;
            }
        }
    }

    assert!(slot0_rec, "slot 0 with active modulated NFM signal should record");
    assert!(
        !neighbor_opened,
        "12.5 kHz adjacent NFM slots 1 and 2 must remain CLOSED/IDLE and never trigger REC"
    );
}

#[test]
fn test_434_750_850_950_adc_overload_records_only_active_channel() {
    let sample_rate: u32 = 2_048_000;
    let tuner_center_hz: u64 = 434_835_000; // smart DC-safe center around 434.850 MHz
    let block_samples: usize = (sample_rate as usize) / 20;
    let settings = make_settings(100, 150, 100, 300, 1);

    let slots = vec![
        make_slot(0, "CH1 434.750", 434_750_000, Modulation::Nfm, -42.0, true),
        make_slot(1, "CH2 434.850", 434_850_000, Modulation::Nfm, -42.0, false),
        make_slot(2, "CH3 434.950", 434_950_000, Modulation::Nfm, -42.0, false),
    ];

    let mut dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, slots, &settings);
    let mut rng = FastRng(0xCAFE_1122_3344_5566u64);
    let mut fm_slot0 = FmSignalGen::new();
    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap();

    let mut slot0_rec = false;
    let mut idle_slots_opened = false;

    for b in 0..16 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        // Elevated wideband ADC overload / broadband phase noise floor (~ -34 dBFS per channel)
        add_noise(&mut iq, &mut rng, 0.35);
        // Active modulated TX only on CH1 (434.750 MHz = -85 kHz from tuner center)
        fm_slot0.add_to_block(&mut iq, -85_000.0, sample_rate as f64, 0.85, 1_000.0, 3_000.0);
        // Simulate 8-bit RTL-SDR ADC clamping/quantization
        for s in &mut iq {
            s.re = s.re.clamp(-1.0, 1.0);
            s.im = s.im.clamp(-1.0, 1.0);
        }

        let (telem, _, _) = dsp.process_iq_block(&iq, t0 + Duration::milliseconds(b * 50));
        if b >= 3 {
            slot0_rec |= telem[0].recording;
            if telem[1].squelch_open
                || telem[1].recording
                || telem[2].squelch_open
                || telem[2].recording
            {
                idle_slots_opened = true;
            }
        }
    }

    assert!(
        slot0_rec,
        "434.750 MHz active signal must still record even during wideband ADC desense"
    );
    assert!(
        !idle_slots_opened,
        "434.850 and 434.950 MHz empty slots must stay IDLE under wideband desense/clipping"
    );
}

#[test]
fn test_multi_channel_auto_focus_switches_to_speaking_slot_and_respects_manual_hold() {
    let sample_rate: u32 = 2_048_000;
    let tuner_center_hz: u64 = 434_835_000;
    let block_samples: usize = (sample_rate as usize) / 20;
    let settings = make_settings(100, 150, 100, 300, 1);

    let slots = vec![
        make_slot(0, "CH1 434.750", 434_750_000, Modulation::Nfm, -42.0, true),
        make_slot(1, "CH2 434.850", 434_850_000, Modulation::Nfm, -42.0, false),
        make_slot(2, "CH3 434.950", 434_950_000, Modulation::Nfm, -42.0, false),
    ];

    let mut dsp = MultiChannelDsp::new(tuner_center_hz, sample_rate, slots, &settings);
    let mut rng = FastRng(0xABCD_1122_3344_5566u64);
    let mut fm_slot2 = FmSignalGen::new();
    let mut fm_slot1 = FmSignalGen::new();
    let t0: DateTime<Utc> = Utc.with_ymd_and_hms(2026, 12, 3, 10, 0, 0).unwrap();
    let mut manual_ignored_mask = 0u8;

    // Step 1: CH1 (slot 0) silent, CH3 (slot 2 = +115 kHz) transmits -> auto-focus moves 0 -> 2.
    let mut switched_to_2 = false;
    for b in 0..8 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.002);
        fm_slot2.add_to_block(&mut iq, 115_000.0, sample_rate as f64, 0.4, 1_000.0, 2_500.0);
        let (telem, focused_audio, _, changed) = dsp.process_iq_block_auto_focus(
            &iq,
            t0 + Duration::milliseconds(b * 50),
            true,
            &mut manual_ignored_mask,
        );
        if changed && dsp.focused_slot() == 2 {
            switched_to_2 = true;
            assert!(telem[2].squelch_open);
            assert_eq!(focused_audio.as_ref().map(|(s, _)| *s), Some(2));
        }
    }
    assert!(switched_to_2, "focus must auto-switch to active CH3 (slot 2)");
    assert_eq!(dsp.focused_slot(), 2);

    // Step 2: Simulate user manually clicking CH1 (slot 0) while CH3 is still open -> stays on 0.
    dsp.set_focused_slot(0);
    manual_ignored_mask = 1u8 << 2;
    for b in 8..12 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.002);
        fm_slot2.add_to_block(&mut iq, 115_000.0, sample_rate as f64, 0.4, 1_000.0, 2_500.0);
        let (_, focused_audio, _, changed) = dsp.process_iq_block_auto_focus(
            &iq,
            t0 + Duration::milliseconds(b * 50),
            true,
            &mut manual_ignored_mask,
        );
        assert!(!changed, "manual focus must hold while CH3 was already speaking");
        assert_eq!(dsp.focused_slot(), 0);
        assert_eq!(focused_audio.as_ref().map(|(s, _)| *s), Some(0));
    }

    // Step 3: CH3 stops (hang closes), then CH2 (slot 1 = +15 kHz) transmits -> auto-switches to 1.
    for b in 12..18 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.002);
        let _ = dsp.process_iq_block_auto_focus(
            &iq,
            t0 + Duration::milliseconds(b * 50),
            true,
            &mut manual_ignored_mask,
        );
    }
    assert_eq!(manual_ignored_mask, 0);

    let mut switched_to_1 = false;
    for b in 18..25 {
        let mut iq = vec![Complex::new(0.0f32, 0.0f32); block_samples];
        add_noise(&mut iq, &mut rng, 0.002);
        fm_slot1.add_to_block(&mut iq, 15_000.0, sample_rate as f64, 0.4, 1_000.0, 2_500.0);
        let (_, focused_audio, _, _) = dsp.process_iq_block_auto_focus(
            &iq,
            t0 + Duration::milliseconds(b * 50),
            true,
            &mut manual_ignored_mask,
        );
        if dsp.focused_slot() == 1 {
            switched_to_1 = true;
            assert_eq!(focused_audio.as_ref().map(|(s, _)| *s), Some(1));
        }
    }
    assert!(switched_to_1, "focus must auto-switch to active CH2 (slot 1)");
}
