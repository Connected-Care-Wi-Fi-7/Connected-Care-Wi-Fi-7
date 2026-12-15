use std::f64::consts::FRAC_1_SQRT_2;

use crate::{SignalFrame, SignalSession};

/// Settings for Haar wavelet denoising.
#[derive(Clone, Debug)]
pub struct WaveletConfig {
    levels: u32,
    amplitude_threshold: f64,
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
    pub fn new(
        levels: u32,
        amplitude_threshold: f64,
        phase_threshold: f64,
    ) -> Result<Self, WaveletConfigError> {
        Self::validate_levels(levels)?;
        Self::validate_threshold(amplitude_threshold)?;
        Self::validate_threshold(phase_threshold)?;
        Ok(Self {
            levels,
            amplitude_threshold,
            phase_threshold,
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
        if levels > 2 {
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
            phase_threshold: 0.1,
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
