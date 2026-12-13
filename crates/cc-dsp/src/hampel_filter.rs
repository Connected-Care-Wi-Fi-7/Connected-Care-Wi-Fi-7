use std::cmp::min;

use crate::{SignalFrame, SignalSession};

const MAD_SCALE: f64 = 1.4826;

/// Contains the Hampel window size and threshold in MADs for detecting an outlier.
#[derive(Clone, Debug)]
pub struct HampelConfig {
    /// Maximum frames in the trailing window, including the current frame.
    window_size: usize,
    /// Outlier cutoff in MADs.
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
            threshold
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

#[cfg(test)]
pub(crate) mod hampel_tests {
    use super::*;
    use crate::phase_residuals::phase_residual_tests::residuals_and_check;
    use crate::phase_unwrapper::subcarrier_tests::synthetic_session;
    use crate::{Background, WaveletConfig, unwrap_over_frames, unwrap_over_subcarriers};

    /// Runs the preceding stages and verifies that filtering preserves the capture.
    pub(crate) fn hampel_and_check(seed: u64, session: &SignalSession) -> SignalFrame {
        let mut frame = residuals_and_check(seed, session);
        let input = frame.clone();
        hampel_filter(&mut frame, session);
        assert_eq!(frame.captured_at_ns(), input.captured_at_ns());
        frame.validate_for(session.layout()).unwrap();
        for (before, after) in [
            (input.amplitudes(), frame.amplitudes()),
            (input.phases(), frame.phases()),
        ] {
            for (raw, filtered) in before.iter().zip(after) {
                assert_eq!(raw.is_some(), filtered.is_some());
                if session.phase_residuals().frames().len() < 2 {
                    assert_eq!(filtered, raw);
                }
            }
        }
        frame
    }

    // Preserve real unwrap histories so the next capture runs both temporal checks.
    fn record(session: &mut SignalSession, residuals: SignalFrame) {
        let input = SignalFrame::synthetic(residuals.captured_at_ns());
        let mut subcarriers = input.clone();
        unwrap_over_subcarriers(&mut subcarriers, session).unwrap();
        let mut temporal = subcarriers.clone();
        unwrap_over_frames(&mut temporal, session).unwrap();
        let mut snapshots = std::array::from_fn(|_| residuals.clone());
        snapshots[0] = input;
        snapshots[1] = subcarriers;
        snapshots[2] = temporal;
        session.commit_capture(snapshots).unwrap();
    }

    fn sample(
        seed: u64,
        session: &SignalSession,
        amplitude: f64,
        phase: Option<f64>,
    ) -> SignalFrame {
        let mut frame = residuals_and_check(seed, session);
        frame.amplitudes_mut()[0] = Some(amplitude);
        frame.phases_mut()[0] = phase;
        frame
    }

    #[test]
    fn hampel_reduces_synthetic_spikes_after_warmup() {
        let mut session = synthetic_session(4);
        for seed in 0..4 {
            let residuals = residuals_and_check(seed, &session);
            record(&mut session, residuals);
        }
        let input = SignalFrame::synthetic(4);
        let output = hampel_and_check(4, &session);
        let mut pairs = input.amplitudes().iter().zip(output.amplitudes());
        assert!(pairs.any(|(&a, &b)| matches!((a, b), (Some(x), Some(y)) if x > 7.0 && y <= 7.0)));
    }

    #[test]
    fn hampel_filters_amplitude_and_phase_independently() {
        let mut session = synthetic_session(4);
        for seed in 0..2 {
            let frame = sample(seed, &session, 1.0 + seed as f64, Some(0.5));
            record(&mut session, frame);
        }
        let mut frame = sample(2, &session, 1.5, Some(9.0));
        hampel_filter(&mut frame, &session);
        assert_eq!(frame.amplitudes()[0], Some(1.5));
        assert_eq!(frame.phases()[0], Some(0.5));
    }

    #[test]
    fn hampel_respects_the_window_and_mad_threshold() {
        let layout = SignalFrame::synthetic_layout(10, 10, 30);
        for (window, cutoff, expected) in [(3, 3.0, 2.0), (3, 6.0, 10.0), (5, 3.0, 10.0)] {
            let config = HampelConfig::new(window, cutoff).unwrap();
            let mut session = configured_session(&layout, config);
            for (seed, value) in (0..).zip([50.0, 50.0, 1.0, 2.0]) {
                let frame = sample(seed, &session, value, None);
                record(&mut session, frame);
            }
            let mut current = sample(4, &session, 10.0, None);
            hampel_filter(&mut current, &session);
            assert_eq!(current.amplitudes()[0], Some(expected));
        }
    }

    fn configured_session(layout: &cc_core::CsiLayout, config: HampelConfig) -> SignalSession {
        SignalSession::new(
            layout,
            4,
            config,
            WaveletConfig::default(),
            Background::new(layout, 0.1).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn hampel_rejects_invalid_settings() {
        for size in 0..3 {
            assert!(matches!(
                HampelConfig::new(size, 3.0),
                Err(HampelConfigError::WindowTooSmall(_))
            ));
        }
        for threshold in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(matches!(
                HampelConfig::new(3, threshold),
                Err(HampelConfigError::InvalidThreshold(_))
            ));
        }
        assert!(HampelConfig::new(3, 0.0).is_ok());
    }
}
