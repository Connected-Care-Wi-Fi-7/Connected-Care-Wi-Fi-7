use std::cmp::min;

use cc_core::CsiLayout;

use crate::{SignalFrame, SignalHistory};

const MAD_SCALE: f64 = 1.4826;

/// Contains the Hampel window size and threshold in MADs for detecting an outlier.
#[derive(Clone, Copy, Debug)]
pub struct HampelConfig {
    /// Maximum frames in the trailing window, including the current frame.
    pub window_size: usize,
    /// Outlier cutoff in MADs. Negative or non-finite cutoffs disable filtering.
    pub threshold: f64,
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
pub fn hampel_filter(layout: &CsiLayout, frame: &mut SignalFrame, history: &SignalHistory) {
    let config = history.hampel_config;
    let previous = history.phase_residuals.read_frames();

    // cap history at window_size - 1 because the current sample is part of the window
    let tone_history_length = min(previous.len(), config.window_size.saturating_sub(1));
    if tone_history_length < 2 || !config.threshold.is_finite() || config.threshold < 0.0 {
        return;
    }

    // samples is a reusable buffer for sorting samples to calculate median and MAD
    let sample_count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
    let mut samples = Vec::with_capacity(tone_history_length + 1);

    for tone in 0..sample_count {
        let recent = previous.iter().rev().take(tone_history_length);
        let tone_amplitude_history = recent.clone().map(|frame| frame.amplitudes[tone]);
        let tone_phase_history = recent.clone().map(|frame| frame.phases[tone]);
        filter_tone(
            &mut frame.amplitudes[tone],
            tone_amplitude_history,
            config.threshold,
            &mut samples,
        );
        filter_tone(
            &mut frame.phases[tone],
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
mod tests {
    use super::*;
    use crate::process_frame;

    fn layout() -> CsiLayout {
        CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![0],
        }
    }

    fn frame(captured_at_ns: u64, amplitude: Option<f64>, phase: Option<f64>) -> SignalFrame {
        SignalFrame {
            captured_at_ns,
            amplitudes: vec![amplitude],
            phases: vec![phase],
        }
    }

    #[test]
    fn filters_final_spikes_and_keeps_the_uncorrected_snapshot() {
        let layout = layout();
        let mut history = SignalHistory::new(4);
        history.wavelet_config.levels = 0;
        for time in 0..4 {
            process_frame(&layout, frame(time, Some(1.0), Some(-0.25)), &mut history);
        }

        let input = frame(4, Some(40.0), Some(2.0));
        let output = process_frame(&layout, input.clone(), &mut history);

        assert_eq!(output.amplitudes, [Some(1.0)]);
        assert_eq!(output.phases, [Some(-0.25)]);
        output.validate_for(&layout).unwrap();
        let residuals = history.phase_residuals.read_back().unwrap();
        assert_eq!(residuals.amplitudes, input.amplitudes);
        assert_eq!(residuals.phases, input.phases);
        let filtered = history.hampel_filtered.read_back().unwrap();
        assert_eq!(filtered.amplitudes, output.amplitudes);
        assert_eq!(filtered.phases, output.phases);
    }

    #[test]
    fn preserves_warmup_and_a_slow_change() {
        let layout = layout();
        let mut history = SignalHistory::new(4);
        history.wavelet_config.levels = 0;
        for (time, value) in (0..).zip([1.0, 20.0, 1.2, 1.3, 1.4, 1.5, 1.6]) {
            let phase = match time {
                1 => Some(f64::INFINITY),
                2 => Some(2.0),
                _ => None,
            };
            let input = frame(time, Some(value), phase);
            let output = process_frame(&layout, input, &mut history);
            assert_eq!(output.amplitudes, [Some(value)]);
            assert_eq!(output.phases, [phase]);
        }
    }

    #[test]
    fn configures_the_window_and_mad_threshold() {
        let layout = layout();
        let mut history = SignalHistory::new(4);
        for (time, value) in (0..).zip([50.0, 50.0, 1.0, 2.0]) {
            history
                .phase_residuals
                .push_copy(&frame(time, Some(value), None));
        }

        for (window_size, threshold, expected) in [(3, 3.0, 2.0), (3, 6.0, 10.0), (5, 3.0, 10.0)] {
            history.hampel_config = HampelConfig {
                window_size,
                threshold,
            };
            let mut current = frame(4, Some(10.0), None);
            hampel_filter(&layout, &mut current, &history);
            assert_eq!(current.amplitudes, [Some(expected)]);
        }
    }
}
