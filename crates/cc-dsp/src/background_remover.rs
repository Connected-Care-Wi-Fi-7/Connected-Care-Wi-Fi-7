use cc_core::CsiLayout;

use crate::{SignalFrame, SignalSession};

/// Contains the adaptation rate and background amplitude for each tone.
#[derive(Clone, Debug)]
pub struct Background {
    /// Per-frame adaptation weight from 0 (fixed) to 1 (latest sample).
    adaptation_rate: f64,
    /// An estimate of background amplitude for every tone.
    amplitudes: Vec<Option<f64>>,
}

/// The background adaptation rate is outside the finite range 0 to 1.
#[derive(Debug, thiserror::Error)]
#[error("background adaptation rate must be between 0 and 1 inclusive, got {0}")]
pub struct BackgroundError(f64);

impl Background {
    /// Creates an uninitialised background estimate for each tone.
    pub fn new(layout: &CsiLayout, adaptation_rate: f64) -> Result<Self, BackgroundError> {
        Self::validate_adaptation_rate(adaptation_rate)?;
        let sample_count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
        Ok(Self {
            adaptation_rate,
            amplitudes: vec![None; sample_count]
        })
    }

    /// Returns the weight given to each new sample.
    pub fn adaptation_rate(&self) -> f64 {
        self.adaptation_rate
    }

    /// Borrows the per-tone estimates. Unseeded positions are absent.
    pub fn amplitudes(&self) -> &[Option<f64>] {
        &self.amplitudes
    }

    /// Gives a mutable references to the amplitude background estimates.
    pub fn amplitudes_mut(&mut self) -> &mut [Option<f64>] {
        &mut self.amplitudes
    }

    fn validate_adaptation_rate(adaptation_rate: f64) -> Result<(), BackgroundError> {
        if adaptation_rate < f64::from(0) || adaptation_rate > f64::from(1) {
            return Err(BackgroundError(adaptation_rate));
        }
        Ok(())
    }
}

/// Subtracts each tone's background estimate, then adapts it toward the sample.
/// The first finite sample seeds the estimate and has a residual of zero.
pub fn remove_background(frame: &mut SignalFrame, session: &mut SignalSession) {
    let layout = session.layout();
    let sample_count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
    let background = &mut session.background;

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
        let mut session = SignalSession::new(&layout, 1);
        let mut first = frame([Some(10.0), None]);
        let mut second = frame([Some(f64::INFINITY), Some(20.0)]);

        remove_background(&mut first, &mut session);
        assert_eq!(first.amplitudes, [Some(0.0), None]);
        assert_eq!(session.background.amplitudes, [Some(10.0), None]);

        remove_background(&mut second, &mut session);
        assert_eq!(second.amplitudes, [Some(f64::INFINITY), Some(0.0)]);
        assert_eq!(session.background.amplitudes, [Some(10.0), Some(20.0)]);
    }

    #[test]
    fn emits_signed_residuals_before_adapting_the_background() {
        let layout = layout();
        let mut session = SignalSession::new(&layout, 1);
        session.background.adaptation_rate = 0.25;
        let mut first = frame([Some(10.0), Some(20.0)]);
        let mut second = frame([Some(12.0), Some(16.0)]);

        remove_background(&mut first, &mut session);
        remove_background(&mut second, &mut session);

        assert_eq!(second.amplitudes, [Some(2.0), Some(-4.0)]);
        assert_eq!(session.background.amplitudes, [Some(10.5), Some(19.0)]);
        assert_eq!(second.phases, [Some(0.5), None]);
        assert_eq!(second.captured_at_ns, 42);
        second.validate_for(&layout).unwrap();
    }
}
