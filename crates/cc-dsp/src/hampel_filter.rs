use std::cmp::min;

use crate::{SignalFrame, SignalSession};

const MAD_SCALE: f64 = 1.4826;

/// Contains the Hampel window size and threshold in MADs for detecting an outlier.
#[derive(Clone, Debug)]
pub struct HampelConfig {
    window_size: usize,
    threshold: f64,
}

/// A rejected Hampel setting.
#[derive(Debug, thiserror::Error)]
pub enum HampelConfigError {
    /// The median requires at least three samples.
    #[error("Hampel window must contain at least three frames, got {0}")]
    WindowTooSmall(usize),
    /// The outlier cutoff must be finite and non-negative.
    #[error("invalid Hampel threshold: {0}")]
    InvalidThreshold(f64),
}

impl HampelConfig {
    /// Constructs a HampelConfig with the supplied window_size and threshold.
    pub fn new(window_size: usize, threshold: f64) -> Result<Self, HampelConfigError> {
        Self::validate_window_size(window_size)?;
        Self::validate_threshold(threshold)?;
        Ok(Self {
            window_size,
            threshold,
        })
    }

    /// Maximum trailing window length, including the current capture.
    pub fn window_size(&self) -> usize {
        self.window_size
    }

    /// Outlier cutoff in scaled median absolute deviations.
    pub fn threshold(&self) -> f64 {
        self.threshold
    }

    fn validate_window_size(size: usize) -> Result<(), HampelConfigError> {
        if size < 3 {
            return Err(HampelConfigError::WindowTooSmall(size));
        }
        Ok(())
    }

    fn validate_threshold(threshold: f64) -> Result<(), HampelConfigError> {
        if !threshold.is_finite() || threshold < 0.0 {
            return Err(HampelConfigError::InvalidThreshold(threshold));
        }
        Ok(())
    }
}

impl Default for HampelConfig {
    fn default() -> Self {
        Self {
            window_size: 5,
            threshold: 3.0,
        }
    }
}

/// Filters amplitude and phase independently, in place, for each tone and link.
/// Skips non-finite and missing samples.
pub fn hampel_filter(frame: &mut SignalFrame, session: &SignalSession) {
    let config = session.hampel_config();
    let previous = session.phase_residuals().frames();

    // cap history at window_size - 1 because the current sample is part of the window
    let tone_history_length = min(previous.len(), config.window_size.saturating_sub(1));
    if tone_history_length < 2 || !config.threshold.is_finite() || config.threshold < 0.0 {
        return;
    }

    // samples is a reusable buffer for sorting samples to calculate median and MAD
    let layout = session.layout();
    let sample_count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
    let mut samples = Vec::with_capacity(tone_history_length + 1);

    for tone in 0..sample_count {
        let recent = previous.iter().rev().take(tone_history_length);
        let tone_amplitude_history = recent.clone().map(|frame| frame.amplitudes()[tone]);
        let tone_phase_history = recent.clone().map(|frame| frame.phases()[tone]);
        filter_tone(
            &mut frame.amplitudes_mut()[tone],
            tone_amplitude_history,
            config.threshold,
            &mut samples,
        );
        filter_tone(
            &mut frame.phases_mut()[tone],
            tone_phase_history,
            config.threshold,
            &mut samples,
        );
    }
}

fn filter_tone(
    tone: &mut Option<f64>,
    tone_history: impl Iterator<Item = Option<f64>>,
    threshold: f64,
    samples: &mut Vec<f64>,
) {
    let Some(value) = *tone else {
        return;
    };
    if !value.is_finite() {
        return;
    }

    samples.clear();
    samples.push(value);

    // remove None values with flatten and non-finite values with filter
    samples.extend(tone_history.flatten().filter(|sample| sample.is_finite()));
    if samples.len() < 3 {
        return;
    }

    let center = median(samples);
    for sample in samples.iter_mut() {
        *sample = (*sample - center).abs();
    }
    let mad = median(samples);
    if must_filter_tone(value, center, mad, threshold) {
        *tone = Some(center);
    }
}

fn must_filter_tone(value: f64, center: f64, mad: f64, threshold: f64) -> bool {
    (value - center).abs() > threshold * (MAD_SCALE * mad)
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_unstable_by(f64::total_cmp);
    let middle = samples.len() / 2;
    if samples.len().is_multiple_of(2) {
        return samples[middle - 1].midpoint(samples[middle]);
    }
    samples[middle]
}
