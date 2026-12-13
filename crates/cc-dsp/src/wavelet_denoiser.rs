use std::f64::consts::FRAC_1_SQRT_2;

use crate::{SignalFrame, SignalSession};

/// Settings for Haar wavelet denoising.
#[derive(Clone, Debug)]
pub struct WaveletConfig {
    /// Haar level count.
    levels: u32,
    /// Soft threshold for amplitude detail coefficients, in linear amplitude units.
    amplitude_threshold: f64,
    /// Soft threshold for phase detail coefficients, in radians.
    phase_threshold: f64,
}

/// A rejected Denoiser setting.
#[derive(Debug, thiserror::Error)]
pub enum WaveletConfigError {
    /// The Haar level must be at most 2.
    #[error("Haar levels must be at most 2, got {0}")]
    InvalidHaarLevels(u32),
    /// The Haar threshold must be finite and non-negative.
    #[error("invalid Haar threshold: {0}")]
    InvalidWaveletThreshold(f64),
}

impl WaveletConfig {
    /// Creates a configuration with the given Haar level and thresholds.
    pub fn new(levels: u32, amplitude_threshold: f64, phase_threshold: f64) -> Result<Self, WaveletConfigError> {
        Self::validate_levels(levels)?;
        Self::validate_threshold(amplitude_threshold)?;
        Self::validate_threshold(phase_threshold)?;
        Ok(Self {
            levels,
            amplitude_threshold,
            phase_threshold
        })
    }

    /// Returns the number of Haar levels. Zero disables denoising.
    /// The window is `2^levels` frames, including the current frame.
    pub fn levels(&self) -> u32 {
        self.levels
    }

    /// Returns the amplitude threshold in linear units.
    pub fn amplitude_threshold(&self) -> f64 {
        self.amplitude_threshold
    }

    /// Returns the phase threshold in radians.
    pub fn phase_threshold(&self) -> f64 {
        self.phase_threshold
    }

    fn validate_levels(levels: u32) -> Result<(), WaveletConfigError> {
        if (levels > 2) {
            return Err(WaveletConfigError::InvalidHaarLevels(levels));
        }
        Ok(())
    }

    fn validate_threshold(threshold: f64) -> Result<(), WaveletConfigError> {
        if !threshold.is_finite() || threshold < 0.0 {
            return Err(WaveletConfigError::InvalidWaveletThreshold(threshold));
        }
        Ok(())
    }
}

impl Default for WaveletConfig {
    fn default() -> Self {
        Self {
            levels: 2,
            amplitude_threshold: 0.1,
            phase_threshold: 0.1
        }
    }
}

/// Soft-thresholds Haar detail coefficients and reconstructs the current sample.
/// Denoising starts when the window is full.
/// A zero threshold disables denoising for that channel.
pub fn wavelet_denoise(frame: &mut SignalFrame, session: &SignalSession) {
    let config = session.wavelet_config();

    let levels = config.levels();
    let window_size = 1_usize << levels;

    let previous_count = window_size - 1;
    let previous = session.hampel_filtered().frames();
    if previous_count == 0 || previous.len() < previous_count {
        return;
    }

    // samples is a reusable buffer for storing averages
    let layout = session.layout();
    let sample_count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
    let mut samples = Vec::with_capacity(window_size);

    // each level stores the final detail in the window
    let mut details = Vec::with_capacity(levels as usize);

    for tone in 0..sample_count {
        let recent = previous.iter().rev().take(previous_count);
        let amplitude_history = recent.clone().map(|frame| frame.amplitudes()[tone]);
        let phase_history = recent.map(|frame| frame.phases()[tone]);
        denoise_tone(
            &mut frame.amplitudes_mut()[tone],
            amplitude_history,
            config.amplitude_threshold,
            &mut samples,
            &mut details,
        );
        denoise_tone(
            &mut frame.phases_mut()[tone],
            phase_history,
            config.phase_threshold,
            &mut samples,
            &mut details,
        );
    }
}

fn denoise_tone(
    tone: &mut Option<f64>,
    tone_history: impl Iterator<Item = Option<f64>>,
    threshold: f64,
    samples: &mut Vec<f64>,
    details: &mut Vec<f64>,
) {
    let Some(current) = *tone else {
        return;
    };
    if !current.is_finite() || !threshold.is_finite() || threshold <= 0.0 {
        return;
    }

    samples.clear();
    details.clear();
    samples.push(current);
    for sample in tone_history {
        let Some(sample) = sample.filter(|value| value.is_finite()) else {
            break;
        };
        samples.push(sample);
    }
    if samples.len() < 2 {
        return;
    }
    samples.reverse();

    while samples.len() > 1 {
        let detail = reduce_haar_level(samples, threshold);
        details.push(detail);
    }

    let mut newest_sample = samples[0];
    for &detail in details.iter().rev() {
        newest_sample = (newest_sample - detail) * FRAC_1_SQRT_2;
    }
    if newest_sample.is_finite() {
        *tone = Some(newest_sample);
    }
}

fn reduce_haar_level(samples: &mut Vec<f64>, threshold: f64) -> f64 {
    let last_sample = samples.len() - 1;
    let pair_count = samples.len().div_ceil(2);
    let mut last_detail = 0.0;

    for pair in 0..pair_count {
        let left_index = pair * 2;
        let right_index = (left_index + 1).min(last_sample);
        let left = samples[left_index];
        let right = samples[right_index];
        samples[pair] = (left + right) * FRAC_1_SQRT_2;

        // only the last pair contributes detail to the newest reconstructed sample.
        if pair == pair_count - 1 {
            let detail = (left - right) * FRAC_1_SQRT_2;
            let magnitude = (detail.abs() - threshold).max(0.0);
            last_detail = magnitude.copysign(detail);
        }
    }

    samples.truncate(pair_count);
    last_detail
}

#[cfg(test)]
pub(crate) mod wavelet_tests {
    use super::*;
    use crate::hampel_filter::hampel_tests::hampel_and_check;
    use crate::{
        Background, HampelConfig, remove_linear_offset, unwrap_over_frames, unwrap_over_subcarriers,
    };

    fn session(config: WaveletConfig) -> SignalSession {
        let layout = SignalFrame::synthetic_layout(10, 10, 30);
        let background = Background::new(&layout, 0.1).unwrap();
        SignalSession::new(&layout, 3, HampelConfig::default(), config, background).unwrap()
    }

    /// Runs through Hampel before checking the denoised capture.
    pub(crate) fn denoise_and_check(seed: u64, session: &SignalSession) -> SignalFrame {
        let mut frame = hampel_and_check(seed, session);
        let input = frame.clone();
        wavelet_denoise(&mut frame, session);
        frame.validate_for(session.layout()).unwrap();
        assert_eq!(frame.captured_at_ns(), seed);
        let window = 1usize << session.wavelet_config().levels();
        for (before, after) in [
            (input.amplitudes(), frame.amplitudes()),
            (input.phases(), frame.phases()),
        ] {
            if window == 1 || session.hampel_filtered().frames().len() < window - 1 {
                assert_eq!(before, after);
            }
            for (raw, filtered) in before.iter().zip(after) {
                assert_eq!(raw.is_some(), filtered.is_some());
            }
        }
        frame
    }

    // Control one tone at the denoiser boundary, retaining the actual earlier histories.
    fn advance(session: &mut SignalSession, seed: u64, value: Option<f64>) -> SignalFrame {
        let mut filtered = hampel_and_check(seed, session);
        filtered.amplitudes_mut()[0] = value;
        filtered.phases_mut()[0] = value;
        let mut output = filtered.clone();
        wavelet_denoise(&mut output, session);
        assert_eq!(output.captured_at_ns(), seed);

        let raw = SignalFrame::synthetic(seed);
        let mut tones = raw.clone();
        unwrap_over_subcarriers(&mut tones, session).unwrap();
        let mut time = tones.clone();
        unwrap_over_frames(&mut time, session).unwrap();
        let mut residuals = time.clone();
        remove_linear_offset(&mut residuals, session);
        let denoised = output.clone();
        let last = output.clone();
        let snapshots = [raw, tones, time, residuals, filtered, denoised, last];
        session.commit_capture(snapshots).unwrap();
        output
    }

    #[test]
    fn accepts_up_to_two_haar_levels() {
        for levels in 0..=2 {
            let config = WaveletConfig::new(levels, 0.1, 0.1).unwrap();
            assert_eq!(config.levels(), levels);
        }
        assert!(WaveletConfig::new(3, 0.1, 0.1).is_err());
        assert!(WaveletConfig::new(u32::MAX, 0.1, 0.1).is_err());
        for invalid in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(WaveletConfig::new(1, invalid, 0.1).is_err());
            assert!(WaveletConfig::new(1, 0.1, invalid).is_err());
        }
    }

    #[test]
    fn configures_levels_and_separate_thresholds() {
        for (levels, shrink) in [(1, FRAC_1_SQRT_2), (2, FRAC_1_SQRT_2 + 0.5)] {
            let mut session = session(WaveletConfig::new(levels, 1.0, 0.5).unwrap());
            for (seed, value) in (0..).zip([1.0, 3.0, 5.0]) {
                advance(&mut session, seed, Some(value));
            }
            let result = advance(&mut session, 3, Some(7.0));
            assert!((result.amplitudes()[0].unwrap() - (7.0 - shrink)).abs() < 1e-12);
            assert!((result.phases()[0].unwrap() - (7.0 - 0.5 * shrink)).abs() < 1e-12);
        }
    }

    #[test]
    fn zero_levels_or_thresholds_bypass_denoising() {
        for (levels, a, p) in [(0, 4.0, 4.0), (1, 0.0, 4.0), (1, 4.0, 0.0)] {
            let mut session = session(WaveletConfig::new(levels, a, p).unwrap());
            advance(&mut session, 0, Some(1.0));
            let result = advance(&mut session, 1, Some(5.0));
            let amplitude = if levels == 0 || a == 0.0 { 5.0 } else { 3.0 };
            let phase = if levels == 0 || p == 0.0 { 5.0 } else { 3.0 };
            assert!((result.amplitudes()[0].unwrap() - amplitude).abs() < 1e-12);
            assert!((result.phases()[0].unwrap() - phase).abs() < 1e-12);
        }
    }

    #[test]
    fn pads_the_odd_suffix_after_a_gap_and_preserves_missing_current_samples() {
        for gap in [None, Some(f64::NAN)] {
            let mut session = session(WaveletConfig::new(2, 100.0, 100.0).unwrap());
            for (seed, value) in (0..).zip([gap, Some(3.0), Some(5.0)]) {
                advance(&mut session, seed, value);
            }
            let result = advance(&mut session, 3, Some(7.0));
            assert!((result.amplitudes()[0].unwrap() - 5.5).abs() < 1e-12);
            let missing = advance(&mut session, 4, None);
            assert_eq!(missing.amplitudes()[0], None);
            assert_eq!(missing.phases()[0], None);
        }
    }

    #[test]
    fn improves_snr_by_at_least_three_db_without_delaying_frames() {
        let mut session = session(WaveletConfig::default());
        let mut output_noise_power = 0.0;
        for seed in 0..16 {
            let value = if seed % 2 == 0 { 1.1 } else { 0.9 };
            let output = advance(&mut session, seed, Some(value));
            if seed < 3 {
                assert_eq!(output.amplitudes()[0], Some(value));
            }
            output_noise_power += (output.amplitudes()[0].unwrap() - 1.0).powi(2);
        }
        let snr_gain_db = 10.0 * (16.0 * 0.1_f64.powi(2) / output_noise_power).log10();
        assert!(snr_gain_db >= 3.0, "SNR gain was {snr_gain_db:.2} dB");
    }

    #[test]
    fn denoises_synthetic_input_after_warmup() {
        let mut session = session(WaveletConfig::default());
        for seed in 0..3 {
            denoise_and_check(seed, &session);
            advance(&mut session, seed, Some(1.0));
        }
        let input = hampel_and_check(3, &session);
        let result = denoise_and_check(3, &session);
        assert_ne!(result.amplitudes(), input.amplitudes());
        assert_ne!(result.phases(), input.phases());
    }
}
