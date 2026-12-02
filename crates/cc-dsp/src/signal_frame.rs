use cc_core::{CsiFrame, CsiLayout};
use thiserror::Error;

/// Amplitude and wrapped phase for one CSI capture.
///
/// Both vectors use the session's flattened [tx, rx, subcarrier] order,
/// with subcarrier varying fastest. Missing coefficients remain missing in both.
#[derive(Debug)]
pub struct SignalFrame {
    pub captured_at_ns: u64,
    pub amplitudes: Vec<Option<f64>>,
    pub phases: Vec<Option<f64>>,
}

/// An error validating a CSI tensor or signal frame against its session layout.
#[derive(Debug, Error)]
#[error("{0}")]
pub struct SignalFrameError(&'static str);

impl SignalFrame {
    /// Checks that the amplitude and phase counts match the session layout.
    ///
    /// Returns an error if the layout dimensions overflow or either vector
    /// has a different length from the number of positions in the layout.
    pub fn validate_layout(&self, layout: &CsiLayout) -> Result<(), SignalFrameError> {
        let sample_count = layout
            .tx_count
            .checked_mul(layout.rx_count)
            .and_then(|links| links.checked_mul(layout.subcarrier_indices.len()))
            .ok_or(SignalFrameError("CSI layout dimensions overflow"))?;
        if self.amplitudes.len() != sample_count || self.phases.len() != sample_count {
            return Err(SignalFrameError("signal frame lengths do not match layout"));
        }
        Ok(())
    }

    /// Converts complex CSI to linear amplitude and wrapped phase.
    ///
    /// Returns an error if the frame's tensor does not match the session layout.
    pub fn from_csi_frame(layout: &CsiLayout, frame: &CsiFrame) -> Result<Self, SignalFrameError> {
        frame.csi.validate_for(layout).map_err(SignalFrameError)?;

        let tone_count = layout.subcarrier_indices.len();
        let sample_count = layout.tx_count * layout.rx_count * tone_count;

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
                    // The validated layout and loop bounds guarantee a tensor slot.
                    let sample = frame.csi.get(layout, tx, rx, tone).and_then(Option::as_ref);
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

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::{ComplexCsi, CsiTensor};
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    fn layout() -> CsiLayout {
        CsiLayout {
            tx_count: 2,
            rx_count: 2,
            subcarrier_indices: vec![-3, 2],
        }
    }

    #[test]
    fn rejects_overflowing_layout_dimensions() {
        let mut layout = layout();
        layout.tx_count = usize::MAX;
        let signal = SignalFrame {
            captured_at_ns: 0,
            amplitudes: Vec::new(),
            phases: Vec::new(),
        };

        let error = signal.validate_layout(&layout).unwrap_err();

        assert_eq!(error.to_string(), "CSI layout dimensions overflow");
    }

    #[test]
    fn converts_complex_values_to_linear_amplitude_and_wrapped_phase() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-2, -1, 1, 2],
        };

        let frame = CsiFrame {
            captured_at_ns: 120,
            csi: CsiTensor::new(
                &layout,
                [(3.0, 4.0), (-1.0, 1.0), (0.0, -2.0), (0.0, 0.0)]
                    .into_iter()
                    .map(|(real, imaginary)| Some(ComplexCsi { real, imaginary }))
                    .collect(),
            )
            .unwrap(),
        };

        let signal = SignalFrame::from_csi_frame(&layout, &frame).unwrap();

        assert_eq!(signal.captured_at_ns, 120);
        let expected_amplitudes = [5.0, 2.0_f64.sqrt(), 2.0, 0.0];
        let expected_phases = [0.9272952180016122, PI - FRAC_PI_4, -FRAC_PI_2, 0.0];
        assert_eq!(signal.amplitudes.len(), expected_amplitudes.len());
        assert_eq!(signal.phases.len(), expected_phases.len());
        for (actual, expected) in signal.amplitudes.iter().zip(expected_amplitudes) {
            assert!((actual.unwrap() - expected).abs() < 1e-12);
        }
        for (actual, expected) in signal.phases.iter().zip(expected_phases) {
            assert!((actual.unwrap() - expected).abs() < 1e-12);
        }
    }

    #[test]
    fn preserves_flattened_link_order_and_missing_samples() {
        let layout = layout();
        let expected = [
            Some(1.0),
            None,
            Some(3.0),
            Some(4.0),
            Some(5.0),
            Some(6.0),
            None,
            Some(8.0),
        ];
        let frame = CsiFrame {
            captured_at_ns: 0,
            csi: CsiTensor::new(
                &layout,
                expected
                    .iter()
                    .map(|amplitude| {
                        amplitude.map(|real| ComplexCsi {
                            real,
                            imaginary: 0.0,
                        })
                    })
                    .collect(),
            )
            .unwrap(),
        };

        let signal = SignalFrame::from_csi_frame(&layout, &frame).unwrap();

        assert_eq!(signal.amplitudes, expected);
        assert_eq!(
            signal.phases,
            expected.map(|amplitude| amplitude.map(|_| 0.0))
        );
    }

    #[test]
    fn rejects_a_tensor_from_a_differently_sized_layout() {
        let mut layout = layout();
        let frame = CsiFrame {
            captured_at_ns: 0,
            csi: CsiTensor::new(&layout, vec![None; 8]).unwrap(),
        };
        layout.rx_count = 1;

        let error = SignalFrame::from_csi_frame(&layout, &frame).unwrap_err();

        assert_eq!(error.to_string(), "CSI tensor length does not match layout");
    }
}
