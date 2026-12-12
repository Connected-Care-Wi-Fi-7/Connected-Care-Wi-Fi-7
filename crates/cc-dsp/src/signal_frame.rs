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
    /// Capture time in nanoseconds since the session began.
    captured_at_ns: u64,
    /// Linear amplitudes, with `None` for missing measurements.
    amplitudes: Vec<Option<f64>>,
    /// Phases in radians, with `None` for missing measurements.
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

    pub(crate) fn amplitudes_mut(&mut self) -> &mut [Option<f64>] {
        &mut self.amplitudes
    }

    pub(crate) fn phases_mut(&mut self) -> &mut [Option<f64>] {
        &mut self.phases
    }

    /// Builds a synthetic layout excluding DC. An odd tone count favours positive indices.
    pub fn synthetic_layout(txs: usize, rxs: usize, subcarriers: u16) -> CsiLayout {
        let count = i32::from(subcarriers);
        let negative = count / 2;
        let positive = count - negative;
        CsiLayout {
            tx_count: txs,
            rx_count: rxs,
            subcarrier_indices: (-negative..0).chain(1..=positive).collect(),
        }
    }

    /// Generates an unprocessed 10 × 10 × 30 capture with the seed as its timestamp.
    ///
    /// Each coefficient has a 2% chance of being missing and a separate 2% chance
    /// of an amplitude spike. Ordinary amplitudes lie in [3, 7].
    pub fn synthetic(seed: u64) -> Self {
        use std::f64::consts::{PI, TAU};

        const PROBABILITY: f64 = 0.02;
        let layout = Self::synthetic_layout(10, 10, 30);
        let count = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
        let mut amplitudes = Vec::with_capacity(count);
        let mut phases = Vec::with_capacity(count);
        let mut state = seed;
        let offset = (seed % 16) as f64 * TAU / 16.0;
        for tx in 0..layout.tx_count {
            for rx in 0..layout.rx_count {
                let drift = offset + tx as f64 - rx as f64;
                for &tone in &layout.subcarrier_indices {
                    let draw = synthetic_draw(&mut state);
                    if draw < PROBABILITY {
                        amplitudes.push(None);
                        phases.push(None);
                        continue;
                    }
                    let tone = f64::from(tone);
                    let amplitude = 5.0 + tone.sin() + drift.sin();
                    let gain = if draw < 2.0 * PROBABILITY { 8.0 } else { 1.0 };
                    let phase = drift + 0.75 * tone + 0.25 * tone.cos();
                    amplitudes.push(Some(amplitude * gain));
                    phases.push(Some((phase + PI).rem_euclid(TAU) - PI));
                }
            }
        }
        Self {
            captured_at_ns: seed,
            amplitudes,
            phases,
        }
    }

    /// Checks that both vectors match the number of samples in the layout.
    pub fn validate_for(&self, layout: &CsiLayout) -> Result<(), SignalFrameError> {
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
    pub fn from_csi_frame(layout: &CsiLayout, frame: &CsiFrame) -> Result<Self, SignalFrameError> {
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

// SplitMix64 supplies repeatable draws in [0, 1) without a runtime RNG dependency.
fn synthetic_draw(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let bits = (z ^ (z >> 31)) >> 11;
    bits as f64 / (1_u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::{ComplexCsi, CsiTensor};
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn conversion_preserves_ordering() {
        let layout = SignalFrame::synthetic_layout(2, 2, 2);
        let expected = [1., 2., 3., 4., 5., 6., 7., 8.];
        let imaginary = 0.0;
        let samples = expected.map(|real| Some(ComplexCsi { real, imaginary }));
        let input = CsiFrame {
            captured_at_ns: 42,
            csi: CsiTensor::new(&layout, samples.into()).unwrap(),
        };
        let signal = SignalFrame::from_csi_frame(&layout, &input).unwrap();
        assert_eq!(signal.captured_at_ns(), 42);
        assert_eq!(signal.amplitudes(), expected.map(Some));
        assert_eq!(signal.phases(), [Some(0.0); 8]);
    }

    #[test]
    fn conversion_preserves_missing_coeff() {
        let layout = SignalFrame::synthetic_layout(1, 1, 1);
        assert_eq!(layout.subcarrier_indices, [1]);
        let input = CsiFrame {
            captured_at_ns: 0,
            csi: CsiTensor::new(&layout, vec![None]).unwrap(),
        };
        let signal = SignalFrame::from_csi_frame(&layout, &input).unwrap();
        assert_eq!(signal.amplitudes(), [None]);
        assert_eq!(signal.phases(), [None]);
    }

    #[test]
    fn conversion_treats_infinite_coeff_as_missing() {
        let layout = SignalFrame::synthetic_layout(1, 1, 2);
        let samples = [(f64::INFINITY, 0.0), (1.0, f64::NEG_INFINITY)]
            .map(|(real, imaginary)| Some(ComplexCsi { real, imaginary }));
        let input = CsiFrame {
            captured_at_ns: 0,
            csi: CsiTensor::new(&layout, samples.into()).unwrap(),
        };
        let signal = SignalFrame::from_csi_frame(&layout, &input).unwrap();
        assert_eq!(signal.amplitudes(), [None; 2]);
        assert_eq!(signal.phases(), [None; 2]);
    }

    #[test]
    fn conversion_keeps_valid_coeff_amongst_missing_and_infinite_coeff() {
        let layout = SignalFrame::synthetic_layout(1, 1, 3);
        assert_eq!(layout.subcarrier_indices, [-1, 1, 2]);
        let imaginary = 2.0;
        let samples = [None, Some(0.0), Some(f64::INFINITY)]
            .map(|x| x.map(|real| ComplexCsi { real, imaginary }));
        let input = CsiFrame {
            captured_at_ns: 0,
            csi: CsiTensor::new(&layout, samples.into()).unwrap(),
        };
        let signal = SignalFrame::from_csi_frame(&layout, &input).unwrap();
        assert_eq!(signal.amplitudes(), [None, Some(2.0), None]);
        assert_eq!(signal.phases(), [None, Some(FRAC_PI_2), None]);
    }

    #[test]
    fn synthetic_contains_missing_coeff_and_spikes() {
        let layout = SignalFrame::synthetic_layout(10, 10, 30);
        let signal = SignalFrame::synthetic(2);
        signal.validate_for(&layout).unwrap();
        assert!(signal.amplitudes().contains(&None));
        assert!(signal.amplitudes().iter().flatten().any(|&a| a > 7.0));
        assert_eq!(signal.amplitudes(), SignalFrame::synthetic(2).amplitudes());
    }
}
