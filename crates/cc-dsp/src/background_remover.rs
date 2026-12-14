use cc_core::CsiLayout;

use crate::{SignalFrame, SignalSession, signal_session::SignalSessionError};

/// Contains the adaptation rate and background amplitude for each tone.
#[derive(Clone, Debug)]
pub struct Background {
    adaptation_rate: f64,
    amplitudes: Vec<Option<f64>>,
}

/// A rejected background setting.
#[derive(Debug, thiserror::Error)]
pub enum BackgroundError {
    /// The adaptation rate must be finite and within the unit interval.
    #[error("background adaptation rate must be between 0 and 1 inclusive, got {0}")]
    InvalidRate(f64),
    /// The layout cannot fit in an estimate vector.
    #[error("background dimensions overflow")]
    LayoutOverflow,
}

impl Background {
    /// Creates an uninitialised background estimate for each tone.
    pub fn new(layout: &CsiLayout, adaptation_rate: f64) -> Result<Self, BackgroundError> {
        Self::validate_adaptation_rate(adaptation_rate)?;
        let sample_count = layout
            .tx_count
            .checked_mul(layout.rx_count)
            .and_then(|links| links.checked_mul(layout.subcarrier_indices.len()))
            .filter(|&count| std::alloc::Layout::array::<Option<f64>>(count).is_ok())
            .ok_or(BackgroundError::LayoutOverflow)?;
        Ok(Self {
            adaptation_rate,
            amplitudes: vec![None; sample_count],
        })
    }

    /// Returns the weight given to each new sample.
    pub fn adaptation_rate(&self) -> f64 {
        self.adaptation_rate
    }

    /// Borrows the per-tone estimates. Unseeded positions are absent.
    #[cfg(test)]
    pub fn amplitudes(&self) -> &[Option<f64>] {
        &self.amplitudes
    }

    /// Borrows the per-tone estimates for updating in place.
    pub fn amplitudes_mut(&mut self) -> &mut [Option<f64>] {
        &mut self.amplitudes
    }

    fn validate_adaptation_rate(adaptation_rate: f64) -> Result<(), BackgroundError> {
        if !(0.0..=1.0).contains(&adaptation_rate) {
            return Err(BackgroundError::InvalidRate(adaptation_rate));
        }
        Ok(())
    }
}

/// Subtracts each tone's background estimate, then adapts it toward the sample.
/// The first finite sample seeds the estimate and has a residual of zero.
/// Missing and non-finite amplitudes leave their estimates unchanged.
///
/// A mismatched frame or invalid background is rejected before either is changed.
pub fn remove_background(
    frame: &mut SignalFrame,
    session: &mut SignalSession,
) -> Result<(), SignalSessionError> {
    frame.validate_for(session.layout())?;
    let background = session.background_mut();
    let rate = background.adaptation_rate();
    let estimates = background.amplitudes_mut();
    if estimates.len() != frame.amplitudes().len()
        || estimates
            .iter()
            .flatten()
            .any(|x| !x.is_finite() || *x < 0.0)
    {
        return Err(SignalSessionError::InvalidBackground);
    }

    for (sample, estimate) in frame.amplitudes_mut().iter_mut().zip(estimates) {
        let Some(amplitude) = sample.as_mut().filter(|x| x.is_finite()) else {
            continue;
        };
        let baseline = estimate.get_or_insert(*amplitude);
        let residual = *amplitude - *baseline;
        *baseline = if rate == 1.0 {
            *amplitude
        } else {
            *baseline + rate * residual
        };
        *amplitude = residual;
    }
    Ok(())
}
