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
    let config = &session.wavelet_config;

    let levels = config.levels();
    let window_size = 1_usize << levels;

    let previous_count = window_size - 1;
    let previous = session.hampel_filtered.read_frames();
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
        let amplitude_history = recent.clone().map(|frame| frame.amplitudes[tone]);
        let phase_history = recent.map(|frame| frame.phases[tone]);
        denoise_tone(
            &mut frame.amplitudes[tone],
            amplitude_history,
            config.amplitude_threshold,
            &mut samples,
            &mut details,
        );
        denoise_tone(
            &mut frame.phases[tone],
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
mod tests {
    use super::*;
    use cc_core::CsiLayout;

    fn layout() -> CsiLayout {
        CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![0],
        }
    }

    fn frame(time: u64, amplitude: Option<f64>, phase: Option<f64>) -> SignalFrame {
        SignalFrame {
            captured_at_ns: time,
            amplitudes: vec![amplitude],
            phases: vec![phase],
        }
    }

    #[test]
    fn accepts_up_to_two_haar_levels() {
        for levels in 0..=2 {
            assert_eq!(WaveletConfig::new(levels).unwrap().levels(), levels);
        }
        assert!(WaveletConfig::new(3).is_err());
        assert!(WaveletConfig::new(u32::MAX).is_err());
    }

    #[test]
    fn configures_levels_and_separate_thresholds() {
        let layout = layout();
        let mut session = SignalSession::new(&layout, 3);
        for (time, value) in (0..).zip([1.0, 3.0, 5.0]) {
            session
                .hampel_filtered
                .push_copy(&frame(time, Some(value), Some(value)));
        }

        for (levels, expected_shrinkage) in [(1, FRAC_1_SQRT_2), (2, FRAC_1_SQRT_2 + 0.5)] {
            let mut config = WaveletConfig::new(levels).unwrap();
            config.amplitude_threshold = 1.0;
            config.phase_threshold = 0.5;
            session.wavelet_config = config;
            let mut current = frame(3, Some(7.0), Some(7.0));
            wavelet_denoise(&mut current, &session);
            assert!((current.amplitudes[0].unwrap() - (7.0 - expected_shrinkage)).abs() < 1e-12);
            assert!((current.phases[0].unwrap() - (7.0 - 0.5 * expected_shrinkage)).abs() < 1e-12);
        }

        session.wavelet_config.amplitude_threshold = 0.0;
        let mut current = frame(3, Some(7.0), None);
        wavelet_denoise(&mut current, &session);
        assert_eq!(current.amplitudes, [Some(7.0)]);
    }

    #[test]
    fn pads_the_odd_suffix_after_a_gap_and_preserves_missing_current_samples() {
        let layout = layout();
        let mut session = SignalSession::new(&layout, 4);
        session.wavelet_config.amplitude_threshold = 100.0;
        let history_values = [Some(100.0), Some(f64::NAN), Some(3.0), Some(5.0)];
        for (time, value) in (0..).zip(history_values) {
            session
                .hampel_filtered
                .push_copy(&frame(time, value, Some(1.0)));
        }

        let mut current = frame(4, Some(7.0), None);
        wavelet_denoise(&mut current, &session);

        assert!((current.amplitudes[0].unwrap() - 5.5).abs() < 1e-12);
        assert_eq!(current.phases, [None]);
    }

    #[test]
    fn improves_snr_by_at_least_three_db_without_delaying_frames() {
        let layout = layout();
        let mut session = SignalSession::new(&layout, 3);
        let mut input_noise_power = 0.0;
        let mut output_noise_power = 0.0;
        let clean_amplitude = 1.0;

        for index in 0_u64..16 {
            let time = index * index * 1_000;
            let noise: f64 = if index.is_multiple_of(2) { 0.1 } else { -0.1 };
            let noisy_amplitude = clean_amplitude + noise;
            let input = frame(time, Some(noisy_amplitude), None);
            let mut denoised = input.clone();
            wavelet_denoise(&mut denoised, &session);
            session.hampel_filtered.push_snapshot(input);
            denoised.validate_for(&layout).unwrap();
            assert_eq!(denoised.captured_at_ns, time);
            if index < 3 {
                assert_eq!(denoised.amplitudes, [Some(noisy_amplitude)]);
            }
            let remaining_noise = denoised.amplitudes[0].unwrap() - clean_amplitude;
            input_noise_power += noise.powi(2);
            output_noise_power += remaining_noise.powi(2);
        }

        let snr_gain_db = 10.0 * (input_noise_power / output_noise_power).log10();
        assert!(snr_gain_db >= 3.0, "SNR gain was {snr_gain_db:.2} dB");
    }
}
