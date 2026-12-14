use cc_core::CsiLayout;

use crate::{SignalFrame, SignalSession, signal_session::SignalSessionError};

/// Contains the adaptation rate and background amplitude for each tone.
#[derive(Clone, Debug)]
pub struct Background {
    /// Per-frame adaptation weight from 0 (fixed) to 1 (latest sample).
    adaptation_rate: f64,
    /// An estimate of background amplitude for every tone.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wavelet_denoiser::wavelet_tests::denoise_and_check;
    use crate::{HampelConfig, WaveletConfig};

    fn session(rate: f64) -> SignalSession {
        let layout = SignalFrame::synthetic_layout(10, 10, 30);
        let background = Background::new(&layout, rate).unwrap();
        SignalSession::new(
            &layout,
            0,
            HampelConfig::default(),
            WaveletConfig::default(),
            background,
        )
        .unwrap()
    }

    fn sample(seed: u64, session: &SignalSession, values: [Option<f64>; 2]) -> SignalFrame {
        let mut frame = denoise_and_check(seed, session);
        frame.amplitudes_mut()[..2].copy_from_slice(&values);
        frame
    }

    #[test]
    fn seeds_each_available_tone_without_changing_phase_or_time() {
        let mut session = session(0.1);
        let mut frame = denoise_and_check(2, &session);
        let input = frame.clone();
        remove_background(&mut frame, &mut session).unwrap();
        assert_eq!(session.background().amplitudes(), input.amplitudes());
        assert_eq!(frame.phases(), input.phases());
        assert_eq!(frame.captured_at_ns(), input.captured_at_ns());
        for (value, residual) in input.amplitudes().iter().zip(frame.amplitudes()) {
            assert_eq!(*residual, value.map(|_| 0.0));
        }
    }

    #[test]
    fn skips_missing_and_non_finite_amplitudes_until_a_tone_is_available() {
        let mut session = session(0.1);
        let mut first = sample(0, &session, [Some(10.0), None]);
        remove_background(&mut first, &mut session).unwrap();
        let invalid = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY].map(Some);
        for (seed, value) in (1..).zip([None].into_iter().chain(invalid)) {
            let mut next = sample(seed, &session, [value, Some(20.0)]);
            remove_background(&mut next, &mut session).unwrap();
            let actual = next.amplitudes()[0].map(f64::to_bits);
            assert_eq!(actual, value.map(f64::to_bits));
            assert_eq!(next.amplitudes()[1], Some(0.0));
        }
        assert_eq!(session.background().amplitudes()[0], Some(10.0));
    }

    #[test]
    fn emits_signed_residuals_before_adapting_the_background() {
        let mut session = session(0.25);
        let mut first = sample(0, &session, [Some(10.0), Some(20.0)]);
        remove_background(&mut first, &mut session).unwrap();
        let mut second = sample(1, &session, [Some(12.0), Some(16.0)]);
        remove_background(&mut second, &mut session).unwrap();
        assert_eq!(second.amplitudes()[..2], [Some(2.0), Some(-4.0)]);
        let estimates = session.background().amplitudes();
        assert_eq!(estimates[..2], [Some(10.5), Some(19.0)]);
        let mut third = sample(2, &session, [Some(12.0), Some(16.0)]);
        remove_background(&mut third, &mut session).unwrap();
        assert_eq!(third.amplitudes()[..2], [Some(1.5), Some(-3.0)]);
    }

    #[test]
    fn adaptation_endpoints_freeze_or_replace_the_estimate() {
        for (rate, expected) in [(0.0, 10.0), (1.0, 12.0)] {
            let mut session = session(rate);
            let mut first = sample(0, &session, [Some(10.0), None]);
            remove_background(&mut first, &mut session).unwrap();
            let mut second = sample(1, &session, [Some(12.0), None]);
            remove_background(&mut second, &mut session).unwrap();
            assert_eq!(second.amplitudes()[0], Some(2.0));
            assert_eq!(session.background().amplitudes()[0], Some(expected));
        }
    }

    #[test]
    fn rejects_invalid_adaptation_rates() {
        let layout = SignalFrame::synthetic_layout(1, 1, 1);
        for rate in [-0.1, 1.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(Background::new(&layout, rate).is_err());
        }
    }

    #[test]
    fn rejects_invalid_estimates_before_mutating_any_tone() {
        let mut session = session(0.1);
        let mut frame = denoise_and_check(2, &session);
        let before = frame.amplitudes().to_vec();
        let estimates = session.background_mut().amplitudes_mut();
        *estimates.last_mut().unwrap() = Some(f64::INFINITY);
        let result = remove_background(&mut frame, &mut session);
        assert!(matches!(result, Err(SignalSessionError::InvalidBackground)));
        assert_eq!(frame.amplitudes(), before);
        assert_eq!(session.background().amplitudes()[0], None);
    }

    #[test]
    fn rejects_mismatched_frame_before_mutation() {
        let mut session = session(0.1);
        let layout = SignalFrame::synthetic_layout(1, 1, 1);
        let input = cc_core::CsiFrame {
            captured_at_ns: 0,
            csi: cc_core::CsiTensor::new(&layout, vec![None]).unwrap(),
        };
        let mut frame = SignalFrame::from_csi_frame(&layout, &input).unwrap();
        let result = remove_background(&mut frame, &mut session);
        assert!(matches!(result, Err(SignalSessionError::Frame(_))));
        let estimates = session.background().amplitudes();
        assert!(estimates.iter().all(Option::is_none));
    }

    #[test]
    fn rejects_mismatched_background_before_mutation() {
        let mut session = session(0.1);
        let mut frame = denoise_and_check(2, &session);
        let before = frame.amplitudes().to_vec();
        let layout = SignalFrame::synthetic_layout(1, 1, 1);
        *session.background_mut() = Background::new(&layout, 0.1).unwrap();
        let result = remove_background(&mut frame, &mut session);
        assert!(matches!(result, Err(SignalSessionError::InvalidBackground)));
        assert_eq!(frame.amplitudes(), before);
        assert_eq!(session.background().amplitudes(), [None]);
    }
}
