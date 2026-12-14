use cc_core::{CsiFrame, CsiLayout};

/// A signal frame cannot be interpreted with the supplied CSI layout.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignalFrameError {
    /// The number of samples exceeds the platform's index range.
    #[error("CSI layout dimensions overflow")]
    LayoutOverflow,
    /// The raw tensor or signal vectors have the wrong sample count.
    #[error("sample count does not match the CSI layout")]
    LengthMismatch,
}

/// Amplitudes and phases for one CSI capture in [TX, RX, subcarrier] order.
#[derive(Clone, Debug)]
pub struct SignalFrame {
    captured_at_ns: u64,
    amplitudes: Vec<Option<f64>>,
    phases: Vec<Option<f64>>,
}

impl SignalFrame {
    /// Capture time in nanoseconds since the session began.
    pub fn captured_at_ns(&self) -> u64 {
        self.captured_at_ns
    }

    /// Linear amplitudes, or signed residuals after background subtraction.
    pub fn amplitudes(&self) -> &[Option<f64>] {
        &self.amplitudes
    }

    /// Phase in radians for each sample.
    pub fn phases(&self) -> &[Option<f64>] {
        &self.phases
    }

    /// Borrows the amplitudes for in-place processing.
    pub(crate) fn amplitudes_mut(&mut self) -> &mut [Option<f64>] {
        &mut self.amplitudes
    }

    /// Borrows the phases for in-place processing.
    pub(crate) fn phases_mut(&mut self) -> &mut [Option<f64>] {
        &mut self.phases
    }

    /// Checks that both vectors match the number of samples in the layout.
    pub(crate) fn validate_for(&self, layout: &CsiLayout) -> Result<(), SignalFrameError> {
        let sample_count = Self::sample_count(layout)?;
        if self.amplitudes.len() != sample_count || self.phases.len() != sample_count {
            return Err(SignalFrameError::LengthMismatch);
        }
        Ok(())
    }

    fn sample_count(layout: &CsiLayout) -> Result<usize, SignalFrameError> {
        layout
            .tx_count
            .checked_mul(layout.rx_count)
            .and_then(|links| links.checked_mul(layout.subcarrier_indices.len()))
            .ok_or(SignalFrameError::LayoutOverflow)
    }

    /// Converts complex CSI coefficients to linear amplitudes and wrapped phases.
    /// A coefficient with a non-finite component is treated as missing.
    pub(crate) fn from_csi_frame(
        layout: &CsiLayout,
        frame: &CsiFrame,
    ) -> Result<Self, SignalFrameError> {
        let sample_count = Self::sample_count(layout)?;
        frame
            .csi
            .validate_for(layout)
            .map_err(|_| SignalFrameError::LengthMismatch)?;

        let tone_count = layout.subcarrier_indices.len();
        let mut signal = Self {
            captured_at_ns: frame.captured_at_ns,
            amplitudes: Vec::with_capacity(sample_count),
            phases: Vec::with_capacity(sample_count),
        };
        if sample_count == 0 {
            return Ok(signal);
        }
        for tx in 0..layout.tx_count {
            for rx in 0..layout.rx_count {
                for tone in 0..tone_count {
                    let sample = frame
                        .csi
                        .get(layout, tx, rx, tone)
                        .and_then(Option::as_ref)
                        .filter(|value| value.real.is_finite() && value.imaginary.is_finite());
                    signal
                        .amplitudes
                        .push(sample.map(|value| value.real.hypot(value.imaginary)));
                    signal
                        .phases
                        .push(sample.map(|value| value.imaginary.atan2(value.real)));
                }
            }
        }
        Ok(signal)
    }
}
