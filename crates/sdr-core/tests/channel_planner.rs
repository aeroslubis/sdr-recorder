use sdr_core::dsp::planner::{
    compute_tuner_center, modulation_bandwidth_hz, usable_bandwidth_hz, validate_channel_group,
    ValidationError, MAX_ACTIVE_CHANNELS,
};
use sdr_core::models::{Modulation, SubChannelConfig};

fn sub(freq_hz: u64, modulation: Modulation) -> SubChannelConfig {
    SubChannelConfig {
        name: None,
        frequency_hz: freq_hz,
        modulation,
        squelch_threshold: None,
    }
}

#[test]
fn test_three_channel_uhf_434_fits_and_avoids_dc_spike() {
    assert_eq!(MAX_ACTIVE_CHANNELS, 3);
    assert_eq!(usable_bandwidth_hz(2_048_000), 1_740_800);
    assert_eq!(modulation_bandwidth_hz(Modulation::Am), 10_000);
    assert_eq!(modulation_bandwidth_hz(Modulation::Nfm), 25_000);
    assert_eq!(modulation_bandwidth_hz(Modulation::Wfm), 180_000);
    assert_eq!(modulation_bandwidth_hz(Modulation::Usb), 6_000);
    assert_eq!(modulation_bandwidth_hz(Modulation::Lsb), 6_000);

    let freqs = vec![
        sub(434_650_000, Modulation::Nfm),
        sub(434_750_000, Modulation::Nfm),
        sub(434_850_000, Modulation::Nfm),
    ];
    let sample_rate = 2_048_000;

    validate_channel_group(&freqs, "Ham", sample_rate).expect("3 UHF channels should validate");
    let center =
        compute_tuner_center(&freqs, sample_rate).expect("should compute DC-spike-safe center");

    assert_ne!(
        center, 434_750_000,
        "tuner center must avoid the middle channel at 434.750 MHz"
    );

    let usable_half = (usable_bandwidth_hz(sample_rate) / 2) as i64;
    let center_i = center as i64;
    for ch in &freqs {
        let f_i = ch.frequency_hz as i64;
        assert!(
            (f_i - center_i).abs() > 15_000,
            "frequency {} too close to DC center {}",
            ch.frequency_hz,
            center
        );
        let half_bw = (modulation_bandwidth_hz(ch.modulation) / 2) as i64;
        assert!(
            f_i - half_bw >= center_i - usable_half,
            "lower edge of {} below usable passband",
            ch.frequency_hz
        );
        assert!(
            f_i + half_bw <= center_i + usable_half,
            "upper edge of {} above usable passband",
            ch.frequency_hz
        );
    }
}

#[test]
fn test_rejects_more_than_three_channels_or_exceeding_usable_bandwidth() {
    let four_channels = vec![
        sub(434_600_000, Modulation::Nfm),
        sub(434_650_000, Modulation::Nfm),
        sub(434_750_000, Modulation::Nfm),
        sub(434_850_000, Modulation::Nfm),
    ];
    let err = validate_channel_group(&four_channels, "Ham", 2_048_000)
        .expect_err("4 channels must be rejected");
    assert!(matches!(err, ValidationError::TooManyChannels { .. }));
    assert!(compute_tuner_center(&four_channels, 2_048_000).is_err());

    let too_wide = vec![
        sub(434_000_000, Modulation::Nfm),
        sub(436_000_000, Modulation::Nfm),
    ];
    let err = validate_channel_group(&too_wide, "Ham", 2_048_000)
        .expect_err("2.025 MHz span exceeds 1.7408 MHz usable bandwidth");
    assert!(matches!(
        err,
        ValidationError::SpanExceedsUsableBandwidth { .. }
    ));
    assert!(compute_tuner_center(&too_wide, 2_048_000).is_err());

    let narrow_pair = vec![
        sub(434_650_000, Modulation::Nfm),
        sub(434_950_000, Modulation::Nfm),
    ];
    validate_channel_group(&narrow_pair, "Ham", 2_048_000)
        .expect("325 kHz span fits easily at 2.048 MSPS");
    let err = validate_channel_group(&narrow_pair, "Ham", 250_000)
        .expect_err("325 kHz span exceeds 212.5 kHz usable bandwidth at 250 kSPS");
    assert!(matches!(
        err,
        ValidationError::SpanExceedsUsableBandwidth { .. }
    ));
}

#[test]
fn test_frequency_category_parity() {
    let sample_rate = 2_048_000;

    // > 450 MHz rejected regardless of category
    for cat in ["General", "Ham", "Airband", "Marine"] {
        let over_max = vec![sub(450_000_001, Modulation::Nfm)];
        let err = validate_channel_group(&over_max, cat, sample_rate)
            .expect_err("> 450 MHz must be rejected");
        assert!(matches!(err, ValidationError::ExceedsMaxFrequency { .. }));
    }

    // Airband allows 108..=137 MHz and rejects 145 MHz
    validate_channel_group(&[sub(108_000_000, Modulation::Am)], "Airband", sample_rate)
        .expect("108.000 MHz should be valid for Airband");
    validate_channel_group(&[sub(118_200_000, Modulation::Am)], "Airband", sample_rate)
        .expect("118.200 MHz should be valid for Airband");

    let airband_upper = vec![sub(137_000_000, Modulation::Am)];
    validate_channel_group(&airband_upper, "Airband", sample_rate)
        .expect("137.000 MHz should be valid for Airband");

    let airband_invalid = vec![sub(145_000_000, Modulation::Am)];
    let err = validate_channel_group(&airband_invalid, "Airband", sample_rate)
        .expect_err("145 MHz must be rejected for Airband");
    assert!(matches!(
        err,
        ValidationError::InvalidAirbandFrequency { .. }
    ));

    // Ham allows 144..=148 MHz (2m) and 420..=450 MHz (70cm), rejects 118.2 MHz
    validate_channel_group(
        &[
            sub(144_000_000, Modulation::Nfm),
            sub(145_500_000, Modulation::Nfm),
        ],
        "Ham",
        sample_rate,
    )
    .expect("144..=148 MHz should be valid for Ham");

    validate_channel_group(
        &[
            sub(420_000_000, Modulation::Nfm),
            sub(450_000_000, Modulation::Nfm),
        ],
        "Ham",
        2_048_000,
    )
    .expect_err("30 MHz span across 70cm should fail bandwidth, not category");

    validate_channel_group(
        &[
            sub(449_500_000, Modulation::Nfm),
            sub(450_000_000, Modulation::Nfm),
        ],
        "Ham",
        sample_rate,
    )
    .expect("420..=450 MHz should be valid for Ham");

    let ham_invalid = vec![sub(118_200_000, Modulation::Am)];
    let err = validate_channel_group(&ham_invalid, "Ham", sample_rate)
        .expect_err("118.2 MHz must be rejected for Ham");
    assert!(matches!(err, ValidationError::InvalidHamFrequency { .. }));

    // General allows non-Ham/non-Airband <= 450 MHz (e.g. 156.800 MHz Marine / 98.1 MHz WFM)
    validate_channel_group(&[sub(156_800_000, Modulation::Nfm)], "Marine", sample_rate)
        .expect("Marine frequency <= 450 MHz should be valid");
    validate_channel_group(&[sub(98_100_000, Modulation::Wfm)], "General", sample_rate)
        .expect("General FM broadcast <= 450 MHz should be valid");
}
