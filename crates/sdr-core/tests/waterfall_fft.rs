use num_complex::Complex;
use sdr_core::dsp::fft::WaterfallProcessor;
use sdr_core::dsp::iq::{u8_iq_to_complex, u8_iq_to_complex_with_clip_count, NcoMixer};
use std::f64::consts::TAU;

fn parse_waterfall_header(frame: &[u8]) -> (u8, u64, u32, f32, f32, u16, u8, &[u8]) {
    assert!(
        frame.len() >= 24,
        "waterfall frame too short: {} bytes",
        frame.len()
    );
    let tag = frame[0];
    let center_freq_hz = u64::from_le_bytes(frame[1..9].try_into().unwrap());
    let sample_rate = u32::from_le_bytes(frame[9..13].try_into().unwrap());
    let min_db = f32::from_le_bytes(frame[13..17].try_into().unwrap());
    let max_db = f32::from_le_bytes(frame[17..21].try_into().unwrap());
    let bins_count = u16::from_le_bytes(frame[21..23].try_into().unwrap());
    let compression = frame[23];
    (
        tag,
        center_freq_hz,
        sample_rate,
        min_db,
        max_db,
        bins_count,
        compression,
        &frame[24..],
    )
}

fn generate_u8_iq_tone(
    num_samples: usize,
    sample_rate: f64,
    tone_offset_hz: f64,
    amplitude: f64,
    dc_bias_i: f64,
    dc_bias_q: f64,
) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(num_samples * 2);
    for n in 0..num_samples {
        let phase = TAU * tone_offset_hz * (n as f64) / sample_rate;
        let i_val = 127.5 + dc_bias_i + amplitude * 127.5 * phase.cos();
        let q_val = 127.5 + dc_bias_q + amplitude * 127.5 * phase.sin();
        bytes.push(i_val.round().clamp(0.0, 255.0) as u8);
        bytes.push(q_val.round().clamp(0.0, 255.0) as u8);
    }
    bytes
}

#[test]
fn test_synthetic_iq_tone_peaks_at_expected_waterfall_bin() {
    let sample_rate: u32 = 2_048_000;
    let center_freq_hz: u64 = 145_500_000;
    let num_samples: usize = 32_768;
    let tone_offset_hz: f64 = 250_000.0;

    // Include a static DC bias to verify block DC mean removal suppresses center spike.
    let raw = generate_u8_iq_tone(
        num_samples,
        sample_rate as f64,
        tone_offset_hz,
        0.5,
        8.0,
        -6.0,
    );
    let mut iq = Vec::new();
    u8_iq_to_complex(&raw, &mut iq);
    assert_eq!(iq.len(), num_samples);

    let mut proc = WaterfallProcessor::new(4096, 1024, 0, true);
    let frame = proc
        .process_block(&iq, center_freq_hz, sample_rate)
        .expect("32,768 samples should produce a 4096-FFT waterfall frame");

    let (tag, parsed_center, parsed_sr, min_db, max_db, bins_count, compression, payload) =
        parse_waterfall_header(&frame);

    assert_eq!(tag, 0x02);
    assert_eq!(parsed_center, center_freq_hz);
    assert_eq!(parsed_sr, sample_rate);
    assert!((min_db - (-110.0)).abs() < 1e-6);
    assert!((max_db - (-10.0)).abs() < 1e-6);
    assert_eq!(bins_count, 1024);
    assert_eq!(compression, 1, "use_zstd=true must emit compression=1");

    let bins = zstd::decode_all(payload).expect("payload must decompress cleanly with zstd");
    assert_eq!(bins.len(), 1024);

    let (max_bin, &max_val) = bins
        .iter()
        .enumerate()
        .max_by_key(|&(_, v)| v)
        .expect("bins cannot be empty");

    let expected_bin = ((0.5 + tone_offset_hz / sample_rate as f64) * 1024.0).round() as isize;
    assert!(
        (max_bin as isize - expected_bin).abs() <= 2,
        "expected peak near bin {expected_bin} (+250 kHz), got bin {max_bin} (value {max_val})"
    );
    assert!(
        max_val > 180,
        "expected strong peak at +250 kHz, got quantized value {max_val}"
    );

    // Center DC bin (512) must remain far below the tone peak after DC removal.
    assert!(
        bins[512] + 40 < max_val,
        "DC bin 512 ({}) should be well below tone peak ({max_val})",
        bins[512]
    );
}

#[test]
fn test_brightness_offset_and_uncompressed_mode() {
    let sample_rate: u32 = 2_048_000;
    let center_freq_hz: u64 = 434_750_000;
    let num_samples: usize = 8_192;

    // Combine a very weak tone (-70 dBFS) and a near-full-scale tone (~0 dBFS).
    let mut iq = Vec::with_capacity(num_samples);
    for n in 0..num_samples {
        let p_quiet = TAU * (-300_000.0) * (n as f64) / (sample_rate as f64);
        let p_loud = TAU * 400_000.0 * (n as f64) / (sample_rate as f64);
        let re = 0.0003 * p_quiet.cos() + 0.95 * p_loud.cos();
        let im = 0.0003 * p_quiet.sin() + 0.95 * p_loud.sin();
        iq.push(Complex::new(re as f32, im as f32));
    }

    let mut proc_zero = WaterfallProcessor::new(4096, 512, 0, false);
    let frame_zero = proc_zero
        .process_block(&iq, center_freq_hz, sample_rate)
        .expect("8192 samples should yield frame");
    let (tag0, _, _, _, _, bins0_count, comp0, payload0) = parse_waterfall_header(&frame_zero);
    assert_eq!(tag0, 0x02);
    assert_eq!(bins0_count, 512);
    assert_eq!(comp0, 0, "use_zstd=false must emit compression=0");
    assert_eq!(payload0.len(), 512);

    let mut proc_bright = WaterfallProcessor::new(4096, 512, 10, false);
    let frame_bright = proc_bright
        .process_block(&iq, center_freq_hz, sample_rate)
        .expect("8192 samples should yield frame");
    let (_, _, _, _, _, bins1_count, comp1, payload1) = parse_waterfall_header(&frame_bright);
    assert_eq!(bins1_count, 512);
    assert_eq!(comp1, 0);
    assert_eq!(payload1.len(), 512);

    let quiet_bin = ((0.5 + (-300_000.0) / sample_rate as f64) * 512.0).round() as usize;
    let quiet_peak_0 = *payload0[quiet_bin - 2..=quiet_bin + 2]
        .iter()
        .max()
        .unwrap();
    let quiet_peak_10 = *payload1[quiet_bin - 2..=quiet_bin + 2]
        .iter()
        .max()
        .unwrap();

    // +10 dB over a 100 dB dynamic range corresponds to ~25.5 quantization steps.
    let diff = quiet_peak_10 as i32 - quiet_peak_0 as i32;
    assert!(
        (22..=29).contains(&diff),
        "expected +10 dB offset to raise quiet bin by ~25 steps (0dB={quiet_peak_0}, +10dB={quiet_peak_10})"
    );

    let loud_bin = ((0.5 + 400_000.0 / sample_rate as f64) * 512.0).round() as usize;
    let loud_peak_10 = *payload1[loud_bin - 2..=loud_bin + 2].iter().max().unwrap();
    assert_eq!(
        loud_peak_10, 255,
        "loud near-0dBFS bin with +10 dB offset must clamp cleanly at 255 without overflow"
    );
}

#[test]
fn test_nco_mixer_and_incremental_block_accumulation() {
    let sample_rate = 2_048_000.0;
    let num_samples = 4096;
    let raw = generate_u8_iq_tone(num_samples, sample_rate, 250_000.0, 0.5, 0.0, 0.0);
    let mut iq = Vec::new();
    u8_iq_to_complex(&raw, &mut iq);

    // Shift +250 kHz signal down by +200 kHz across two separate chunks -> should land at +50 kHz.
    let mut mixer = NcoMixer::new();
    mixer.mix_inplace(&mut iq[..1500], 200_000.0, sample_rate);
    mixer.mix_inplace(&mut iq[1500..], 200_000.0, sample_rate);

    let mut proc = WaterfallProcessor::new(4096, 1024, 0, false);
    // Feed less than fft_size first -> must return None while buffering.
    assert!(proc
        .process_block(&iq[..1000], 145_000_000, 2_048_000)
        .is_none());
    let frame = proc
        .process_block(&iq[1000..], 145_000_000, 2_048_000)
        .expect("accumulated samples reaching fft_size should emit a frame");

    let (_, _, _, _, _, _, _, payload) = parse_waterfall_header(&frame);
    let (max_bin, _) = payload.iter().enumerate().max_by_key(|&(_, v)| v).unwrap();
    let expected_bin = ((0.5 + 50_000.0 / sample_rate) * 1024.0).round() as isize;
    assert!(
        (max_bin as isize - expected_bin).abs() <= 2,
        "expected NCO-shifted peak near bin {expected_bin} (+50 kHz), got {max_bin}"
    );

    // Verify reconfigure resets cleanly and updates output_bins + compression.
    proc.reconfigure(2048, 2048, 5, true);
    let frame2 = proc
        .process_block(&iq, 145_000_000, 2_048_000)
        .expect("reconfigured processor should produce 2048-bin frame");
    let (_, _, _, _, _, bins_count, compression, payload2) = parse_waterfall_header(&frame2);
    assert_eq!(bins_count, 2048);
    assert_eq!(compression, 1);
    assert_eq!(zstd::decode_all(payload2).unwrap().len(), 2048);
}

#[test]
fn test_server_side_zoom_slices_full_fft_resolution_without_pixelation() {
    let sample_rate: u32 = 2_048_000;
    let center_freq_hz: u64 = 434_835_000;
    let fft_size: usize = 16_384;
    let output_bins: usize = 1024;
    // Tone at 434.750 MHz (-85 kHz from 434.835 MHz center).
    let raw = generate_u8_iq_tone(fft_size, sample_rate as f64, -85_000.0, 0.4, 0.0, 0.0);
    let mut iq = Vec::new();
    u8_iq_to_complex(&raw, &mut iq);

    let mut proc = WaterfallProcessor::new(fft_size, output_bins, 0, false);
    // Zoom ~16x around -85 kHz (normalized ratio 0.5 - 85_000/2_048_000 ~= 0.4585).
    proc.set_view_range(0.42725, 0.48975);
    let frame = proc
        .process_block(&iq, center_freq_hz, sample_rate)
        .expect("zoomed frame should emit");

    let (tag, parsed_center, parsed_span, _, _, bins_count, _, payload) =
        parse_waterfall_header(&frame);
    assert_eq!(tag, 0x02);
    assert_eq!(bins_count, 1024);
    assert!(
        parsed_span <= 140_000,
        "zoomed span should narrow to ~128 kHz window (got {parsed_span})"
    );
    assert!(
        parsed_center < center_freq_hz - 60_000,
        "zoomed center should track -85 kHz viewport (got {parsed_center})"
    );

    let (max_bin, &max_val) = payload.iter().enumerate().max_by_key(|&(_, v)| v).unwrap();
    let expected_bin = ((434_750_000.0 - (parsed_center as f64 - parsed_span as f64 * 0.5))
        / parsed_span as f64
        * 1024.0)
        .round() as isize;
    assert!(
        (max_bin as isize - expected_bin).abs() <= 4,
        "zoomed peak expected near bin {expected_bin}, got {max_bin} (val={max_val})"
    );
    assert!(
        max_val > 190,
        "zoomed carrier peak should remain sharp and strong"
    );
}

#[test]
fn test_clear_pending_drops_partial_buffer() {
    let sample_rate: u32 = 2_048_000;
    let raw = generate_u8_iq_tone(3000, sample_rate as f64, 0.0, 0.4, 0.0, 0.0);
    let mut iq = Vec::new();
    u8_iq_to_complex(&raw, &mut iq);

    let mut proc = WaterfallProcessor::new(4096, 1024, 0, false);
    assert!(proc.process_block(&iq, 145_000_000, sample_rate).is_none());

    proc.clear_pending();
    // Feeding another 3000 samples (< 4096) after clearing must not emit a frame prematurely.
    assert!(proc.process_block(&iq, 145_000_000, sample_rate).is_none());
    // Feeding 1500 more reaches 4500 >= 4096 -> emits cleanly.
    assert!(proc
        .process_block(&iq[..1500], 145_000_000, sample_rate)
        .is_some());
}

#[test]
fn test_dc_spike_removal_interpolates_tuner_center_spur() {
    let sample_rate: u32 = 2_048_000;
    let center_freq_hz: u64 = 434_900_000;
    let fft_size: usize = 16_384;
    let output_bins: usize = 512;

    // A narrow spur ~1.2 kHz off the tuner center survives block-mean removal.
    let raw = generate_u8_iq_tone(fft_size, sample_rate as f64, 1_200.0, 0.6, 0.0, 0.0);
    let mut iq = Vec::new();
    u8_iq_to_complex(&raw, &mut iq);

    let mut proc_raw = WaterfallProcessor::new(fft_size, output_bins, 0, false);
    let frame_raw = proc_raw
        .process_block(&iq, center_freq_hz, sample_rate)
        .expect("raw frame should emit");
    let (_, _, _, _, _, _, _, payload_raw) = parse_waterfall_header(&frame_raw);
    let raw_peak = *payload_raw[254..=258].iter().max().unwrap();

    let mut proc_clean = WaterfallProcessor::new(fft_size, output_bins, 0, false);
    proc_clean.set_dc_spike_removal(true, 4_000);
    let frame_clean = proc_clean
        .process_block(&iq, center_freq_hz, sample_rate)
        .expect("suppressed frame should emit");
    let (_, _, _, _, _, _, _, payload_clean) = parse_waterfall_header(&frame_clean);
    let clean_peak = *payload_clean[254..=258].iter().max().unwrap();

    assert!(
        raw_peak > 170,
        "spur should be strong before suppression (got {raw_peak})"
    );
    assert!(
        raw_peak as i32 - clean_peak as i32 > 30,
        "DC spike suppression should flatten the center spur (raw={raw_peak}, clean={clean_peak})"
    );
}

#[test]
fn test_u8_iq_to_complex_with_clip_count_and_bounded_buffer() {
    let raw = [0u8, 255u8, 128u8, 127u8, 255u8, 10u8];
    let mut out = Vec::new();
    let clipped = u8_iq_to_complex_with_clip_count(&raw, &mut out);
    assert_eq!(clipped, 3);
    assert_eq!(out.len(), 3);
    assert!((out[0].re + 1.0).abs() < 1e-5);
    assert!((out[0].im - 1.0).abs() < 1e-5);

    let sample_rate: u32 = 2_048_000;
    let tone = generate_u8_iq_tone(5000, sample_rate as f64, 100_000.0, 0.4, 0.0, 0.0);
    let mut iq = Vec::new();
    u8_iq_to_complex(&tone, &mut iq);

    let mut proc = WaterfallProcessor::new(4096, 1024, 0, false);
    // Repeatedly buffer boundedly while throttled: must not emit and stays capped at fft_size.
    proc.buffer_iq_bounded(&iq);
    proc.buffer_iq_bounded(&iq[..1000]);
    let frame = proc
        .process_block(&iq[..3200], 145_000_000, sample_rate)
        .expect("subsequent process_block emits single bounded frame cleanly");
    let (_, _, _, _, _, bins_count, _, _) = parse_waterfall_header(&frame);
    assert_eq!(bins_count, 1024);
}
