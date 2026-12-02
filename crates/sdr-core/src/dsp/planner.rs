//! Multi-frequency channel RF/bandwidth validation and DC-spike-safe tuner placement.

use thiserror::Error;

use crate::models::{Modulation, SubChannelConfig};

/// Maximum number of simultaneous active frequencies per channel/tuner group.
pub const MAX_ACTIVE_CHANNELS: usize = 3;

/// Maximum allowed RF center frequency in Hz (450.000 MHz).
pub const MAX_FREQUENCY_HZ: u64 = 450_000_000;

const AIRBAND_MIN_HZ: u64 = 108_000_000;
const AIRBAND_MAX_HZ: u64 = 137_000_000;
const HAM_2M_MIN_HZ: u64 = 144_000_000;
const HAM_2M_MAX_HZ: u64 = 148_000_000;
const HAM_70CM_MIN_HZ: u64 = 420_000_000;
const HAM_70CM_MAX_HZ: u64 = 450_000_000;

const USABLE_BANDWIDTH_RATIO: f64 = 0.85;
const DC_SPIKE_GUARD_HZ: i128 = 15_000;
const CANDIDATE_OFFSETS_HZ: [i128; 9] = [
    0, 50_000, -50_000, 100_000, -100_000, 250_000, -250_000, 400_000, -400_000,
];

/// Errors returned when validating a multi-frequency channel or planning tuner placement.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ValidationError {
    #[error("Channel must contain at least 1 frequency")]
    EmptyChannelGroup,

    #[error("Channel supports at most {max} simultaneous frequencies (got {count})")]
    TooManyChannels { count: usize, max: usize },

    #[error("Sample rate must be greater than 0 Hz")]
    InvalidSampleRate { sample_rate: u32 },

    #[error("Frequency must be greater than 0 Hz")]
    InvalidFrequency { frequency_hz: u64 },

    #[error("Frequency exceeds allowed Ham/Airband range (Max 450.000 MHz)")]
    ExceedsMaxFrequency { frequency_hz: u64 },

    #[error("Airband frequency must be between 108.000 MHz and 137.000 MHz")]
    InvalidAirbandFrequency { frequency_hz: u64 },

    #[error("Ham frequency must be within 2m (144-148 MHz) or 70cm (420-450 MHz) range")]
    InvalidHamFrequency { frequency_hz: u64 },

    #[error("Frequency span ({span_hz} Hz) exceeds RTL-SDR usable bandwidth ({usable_bw_hz} Hz)")]
    SpanExceedsUsableBandwidth { span_hz: u64, usable_bw_hz: u64 },
}

/// Return the usable RTL-SDR passband width (`0.85 * sample_rate`) after edge-rolloff margin.
pub fn usable_bandwidth_hz(sample_rate: u32) -> u64 {
    (sample_rate as f64 * USABLE_BANDWIDTH_RATIO) as u64
}

/// Return the occupied channel passband width in Hz for a modulation mode.
pub fn modulation_bandwidth_hz(modulation: Modulation) -> u64 {
    match modulation {
        Modulation::Am => 10_000,
        Modulation::Nfm => 25_000,
        Modulation::Wfm => 180_000,
        Modulation::Usb | Modulation::Lsb => 6_000,
    }
}

/// Validate a channel group's count, RF/category limits, and combined passband span.
pub fn validate_channel_group(
    freqs: &[SubChannelConfig],
    category: &str,
    sample_rate: u32,
) -> Result<(), ValidationError> {
    validate_group_basics(freqs, sample_rate)?;

    for ch in freqs {
        validate_frequency_category(ch.frequency_hz, category)?;
    }

    let _ = compute_span_bounds(freqs, sample_rate)?;
    Ok(())
}

/// Compute a DC-spike-safe RTL-SDR `tuner_center_hz` covering all sub-channels.
///
/// Starts at the passband midpoint `c0 = (E_min + E_max) / 2` and searches candidate offsets
/// so every frequency remains outside `±15 kHz` of the tuner DC spike while keeping all
/// modulation passband edges inside `[center - usable_bw/2, center + usable_bw/2]`.
/// Falls back to the midpoint `c0` only if no DC-safe candidate fits inside `usable_bw`.
pub fn compute_tuner_center(
    freqs: &[SubChannelConfig],
    sample_rate: u32,
) -> Result<u64, ValidationError> {
    validate_group_basics(freqs, sample_rate)?;
    let (e_min, e_max, usable_bw) = compute_span_bounds(freqs, sample_rate)?;

    let c0 = (e_min + e_max) / 2;
    let half_usable = (usable_bw as i128) / 2;

    for offset in CANDIDATE_OFFSETS_HZ {
        let candidate = c0 + offset;
        if candidate <= 0 {
            continue;
        }
        let fits_passband = e_min >= candidate - half_usable && e_max <= candidate + half_usable;
        let avoids_dc_spike = freqs
            .iter()
            .all(|ch| (ch.frequency_hz as i128 - candidate).abs() > DC_SPIKE_GUARD_HZ);

        if fits_passband && avoids_dc_spike {
            return Ok(candidate as u64);
        }
    }

    Ok(c0.max(1) as u64)
}

fn validate_group_basics(
    freqs: &[SubChannelConfig],
    sample_rate: u32,
) -> Result<(), ValidationError> {
    if freqs.is_empty() {
        return Err(ValidationError::EmptyChannelGroup);
    }
    if freqs.len() > MAX_ACTIVE_CHANNELS {
        return Err(ValidationError::TooManyChannels {
            count: freqs.len(),
            max: MAX_ACTIVE_CHANNELS,
        });
    }
    if sample_rate == 0 {
        return Err(ValidationError::InvalidSampleRate { sample_rate });
    }
    for ch in freqs {
        if ch.frequency_hz == 0 {
            return Err(ValidationError::InvalidFrequency {
                frequency_hz: ch.frequency_hz,
            });
        }
    }
    Ok(())
}

fn validate_frequency_category(frequency_hz: u64, category: &str) -> Result<(), ValidationError> {
    if frequency_hz > MAX_FREQUENCY_HZ {
        return Err(ValidationError::ExceedsMaxFrequency { frequency_hz });
    }

    match category {
        "Airband" => {
            if !(AIRBAND_MIN_HZ..=AIRBAND_MAX_HZ).contains(&frequency_hz) {
                return Err(ValidationError::InvalidAirbandFrequency { frequency_hz });
            }
        }
        "Ham" => {
            let is_2m = (HAM_2M_MIN_HZ..=HAM_2M_MAX_HZ).contains(&frequency_hz);
            let is_70cm = (HAM_70CM_MIN_HZ..=HAM_70CM_MAX_HZ).contains(&frequency_hz);
            if !(is_2m || is_70cm) {
                return Err(ValidationError::InvalidHamFrequency { frequency_hz });
            }
        }
        _ => {}
    }

    Ok(())
}

fn compute_span_bounds(
    freqs: &[SubChannelConfig],
    sample_rate: u32,
) -> Result<(i128, i128, u64), ValidationError> {
    let mut e_min = i128::MAX;
    let mut e_max = i128::MIN;

    for ch in freqs {
        let half_bw = (modulation_bandwidth_hz(ch.modulation) / 2) as i128;
        let center = ch.frequency_hz as i128;
        e_min = e_min.min(center - half_bw);
        e_max = e_max.max(center + half_bw);
    }

    let span = (e_max - e_min) as u128;
    let usable_bw = usable_bandwidth_hz(sample_rate);
    if span > usable_bw as u128 {
        return Err(ValidationError::SpanExceedsUsableBandwidth {
            span_hz: span.min(u64::MAX as u128) as u64,
            usable_bw_hz: usable_bw,
        });
    }

    Ok((e_min, e_max, usable_bw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(freq_hz: u64, modulation: Modulation) -> SubChannelConfig {
        SubChannelConfig {
            name: None,
            frequency_hz: freq_hz,
            modulation,
            squelch_threshold: None,
        }
    }

    #[test]
    fn rejects_empty_and_zero_inputs() {
        assert_eq!(
            validate_channel_group(&[], "General", 2_048_000),
            Err(ValidationError::EmptyChannelGroup)
        );
        assert_eq!(
            validate_channel_group(&[sub(118_200_000, Modulation::Am)], "Airband", 0),
            Err(ValidationError::InvalidSampleRate { sample_rate: 0 })
        );
        assert_eq!(
            validate_channel_group(&[sub(0, Modulation::Am)], "General", 2_048_000),
            Err(ValidationError::InvalidFrequency { frequency_hz: 0 })
        );
    }

    #[test]
    fn single_channel_shifts_away_from_dc_spike() {
        let center = compute_tuner_center(&[sub(118_200_000, Modulation::Am)], 2_048_000)
            .expect("valid single channel");
        assert_eq!(center, 118_250_000);
        assert!((center as i64 - 118_200_000).abs() > 15_000);
    }

    #[test]
    fn falls_back_to_midpoint_when_no_dc_safe_offset_fits() {
        let freqs = vec![
            sub(434_700_000, Modulation::Nfm),
            sub(434_750_000, Modulation::Nfm),
            sub(434_800_000, Modulation::Nfm),
        ];
        // usable_bw = 212_500 (half = 106_250); span = 125_000; +/- 50 kHz pushes edge out
        let center = compute_tuner_center(&freqs, 250_000).expect("falls back to midpoint");
        assert_eq!(center, 434_750_000);
    }
}
