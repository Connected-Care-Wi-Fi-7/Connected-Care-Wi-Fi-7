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
