use crate::{SignalFrame, SignalSession};

/// Subtracts a least-squares line from the unwrapped phase of each TX/RX link.
///
/// Uses actual subcarrier indices and finite phases. Links with fewer than two
/// usable tones keep their original phases.
pub fn remove_linear_offset(frame: &mut SignalFrame, session: &SignalSession) {
    let layout = session.layout();
    let tones = &layout.subcarrier_indices;
    if tones.len() < 2 {
        return;
    }

    for link in frame.phases_mut().chunks_exact_mut(tones.len()) {
        let samples = tones.iter().zip(link.iter()).filter_map(|(&tone, &phase)| {
            phase
                .filter(|phase| phase.is_finite())
                .map(|phase| (f64::from(tone), phase))
        });
        let (count, tone_sum, phase_sum) = sum_tone_and_phase(samples.clone());
        if count < 2 {
            continue;
        }

        let mean_tone = tone_sum / f64::from(count);
        let mean_phase = phase_sum / f64::from(count);
        let Some(slope) = calculate_slope(samples, mean_tone, mean_phase) else {
            continue;
        };

        subtract_fitted_line(tones, link, mean_tone, mean_phase, slope);
    }
}

fn sum_tone_and_phase(samples: impl Iterator<Item = (f64, f64)>) -> (i32, f64, f64) {
    let mut count = 0;
    let mut tone_sum = 0.0;
    let mut phase_sum = 0.0;
    for (tone, phase) in samples {
        count += 1;
        tone_sum += tone;
        phase_sum += phase;
    }
    (count, tone_sum, phase_sum)
}

fn calculate_slope(
    samples: impl Iterator<Item = (f64, f64)>,
    mean_tone: f64,
    mean_phase: f64,
) -> Option<f64> {
    let mut covariance = 0.0;
    let mut tone_variance = 0.0;
    for (tone, phase) in samples {
        let centered_tone = tone - mean_tone;
        covariance += centered_tone * (phase - mean_phase);
        tone_variance += centered_tone * centered_tone;
    }
    let slope = covariance / tone_variance;
    slope.is_finite().then_some(slope)
}

fn subtract_fitted_line(
    tones: &[i32],
    phases: &mut [Option<f64>],
    mean_tone: f64,
    mean_phase: f64,
    slope: f64,
) {
    for (&tone, phase) in tones.iter().zip(phases.iter_mut()) {
        if let Some(phase) = phase.as_mut().filter(|phase| phase.is_finite()) {
            *phase = (*phase - mean_phase) - slope * (f64::from(tone) - mean_tone);
        }
    }
}

#[cfg(test)]
pub(crate) mod phase_residual_tests {
    use super::*;
    use crate::phase_unwrapper::subcarrier_tests::{synthetic_session, unwrap_and_check};

    /// Runs both unwrap stages and checks the residuals before the next stage.
    pub(crate) fn residuals_and_check(seed: u64, session: &SignalSession) -> SignalFrame {
        let mut frame = unwrap_and_check(seed, session);
        let input = frame.clone();
        remove_linear_offset(&mut frame, session);
        assert_eq!(frame.captured_at_ns(), input.captured_at_ns());
        assert_eq!(frame.amplitudes(), input.amplitudes());
        let tones = &session.layout().subcarrier_indices;
        for (before, after) in input
            .phases()
            .chunks(tones.len())
            .zip(frame.phases().chunks(tones.len()))
        {
            assert_residuals(tones, before, after);
        }
        frame
    }

    // Least-squares residuals are orthogonal to both the constant and the tone index.
    fn assert_residuals(tones: &[i32], before: &[Option<f64>], after: &[Option<f64>]) {
        let mut sum = 0.0;
        let mut weighted_sum = 0.0;
        for ((&tone, original), residual) in tones.iter().zip(before).zip(after) {
            assert_eq!(original.is_some(), residual.is_some());
            if let Some(value) = residual {
                sum += value;
                weighted_sum += f64::from(tone) * value;
            }
        }
        assert!(sum.abs() < 1e-9);
        assert!(weighted_sum.abs() < 1e-9);
    }

    #[test]
    fn residuals_remove_offset_and_slope_on_every_link() {
        let session = synthetic_session(0);
        let frame = residuals_and_check(2, &session);
        assert!(frame.phases().contains(&None));
        assert!(frame.phases().iter().flatten().any(|p| p.abs() > 0.1));
    }

    #[test]
    fn residuals_preserve_known_variations_across_the_dc_gap() {
        let session = synthetic_session(0);
        let mut frame = unwrap_and_check(2, &session);
        frame.phases_mut()[..30].fill(None);
        // At tones [-2, -1, 1, 2], add [1, -1, -1, 1] to the line 3 + 2x.
        frame.phases_mut()[13..17].copy_from_slice(&[0.0, 0.0, 4.0, 8.0].map(Some));
        remove_linear_offset(&mut frame, &session);
        let expected = [1.0, -1.0, -1.0, 1.0].map(Some);
        assert_eq!(frame.phases()[13..17], expected);
        assert_eq!(frame.phases()[12], None);
    }

    #[test]
    fn residuals_fit_two_finite_tones_and_ignore_non_finite_values() {
        let session = synthetic_session(0);
        let mut frame = unwrap_and_check(2, &session);
        frame.phases_mut()[..30].fill(None);
        let phases = [2.0, f64::NAN, f64::INFINITY, 8.0].map(Some);
        frame.phases_mut()[..4].copy_from_slice(&phases);
        remove_linear_offset(&mut frame, &session);
        assert_eq!(frame.phases()[0], Some(0.0));
        assert!(frame.phases()[1].unwrap().is_nan());
        assert_eq!(frame.phases()[2], Some(f64::INFINITY));
        assert_eq!(frame.phases()[3], Some(0.0));
    }

    #[test]
    fn residuals_preserve_links_with_fewer_than_two_finite_tones() {
        let session = synthetic_session(0);
        let mut frame = unwrap_and_check(2, &session);
        frame.phases_mut()[..60].fill(None);
        frame.phases_mut()[30] = Some(3.5);
        frame.phases_mut()[31] = Some(f64::NEG_INFINITY);
        let before = frame.phases()[..60].to_vec();
        remove_linear_offset(&mut frame, &session);
        assert_eq!(frame.phases()[..60], before);
    }
}
