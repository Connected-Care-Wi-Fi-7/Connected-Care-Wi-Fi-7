use cc_core::CsiLayout;

use crate::{SignalFrame, SignalHistory};

/// Contains the adaptation rate and background amplitude for each tone.
#[derive(Clone, Debug)]
pub struct Background {
    /// Per-frame adaptation weight from 0 (fixed) to 1 (latest sample).
    pub adaptation_rate: f64,
    /// An estimate of background amplitude for every tone.
    pub amplitudes: Vec<Option<f64>>,
}

impl Background {
    /// Creates an uninitialised background estimate for each tone.
    pub fn new(layout: &CsiLayout) -> Self {
        let sample_count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
        let amplitudes = vec![None; sample_count];
        Self {
            adaptation_rate: 0.1,
            amplitudes,
        }
    }
}

/// Subtracts each tone's background estimate, then adapts it toward the sample.
/// The first finite sample seeds the estimate and has a residual of zero.
pub fn remove_background(layout: &CsiLayout, frame: &mut SignalFrame, history: &mut SignalHistory) {
    let background = &mut history.background;
    let sample_count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();

    for i in 0..sample_count {
        let Some(amplitude) = frame.amplitudes[i].as_mut() else {
            continue;
        };
        if !amplitude.is_finite() {
            continue;
        }
        let estimate = background.amplitudes[i].get_or_insert(*amplitude);
        let residual = *amplitude - *estimate;
        *estimate += background.adaptation_rate * residual;
        *amplitude = residual;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> CsiLayout {
        CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-1, 1],
        }
    }

    fn frame(amplitudes: [Option<f64>; 2]) -> SignalFrame {
        SignalFrame {
            captured_at_ns: 42,
            amplitudes: amplitudes.to_vec(),
            phases: vec![Some(0.5), None],
        }
    }

    #[test]
    fn seeds_each_tone_and_skips_missing_and_non_finite_amplitudes() {
        let layout = layout();
        let mut history = SignalHistory::new(&layout, 1);
        let mut first = frame([Some(10.0), None]);
        let mut second = frame([Some(f64::INFINITY), Some(20.0)]);

        remove_background(&layout, &mut first, &mut history);
        assert_eq!(first.amplitudes, [Some(0.0), None]);
        assert_eq!(history.background.amplitudes, [Some(10.0), None]);

        remove_background(&layout, &mut second, &mut history);
        assert_eq!(second.amplitudes, [Some(f64::INFINITY), Some(0.0)]);
        assert_eq!(history.background.amplitudes, [Some(10.0), Some(20.0)]);
    }

    #[test]
    fn emits_signed_residuals_before_adapting_the_background() {
        let layout = layout();
        let mut history = SignalHistory::new(&layout, 1);
        history.background.adaptation_rate = 0.25;
        let mut first = frame([Some(10.0), Some(20.0)]);
        let mut second = frame([Some(12.0), Some(16.0)]);

        remove_background(&layout, &mut first, &mut history);
        remove_background(&layout, &mut second, &mut history);

        assert_eq!(second.amplitudes, [Some(2.0), Some(-4.0)]);
        assert_eq!(history.background.amplitudes, [Some(10.5), Some(19.0)]);
        assert_eq!(second.phases, [Some(0.5), None]);
        assert_eq!(second.captured_at_ns, 42);
        second.validate_for(&layout).unwrap();
    }
}
