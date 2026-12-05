use cc_core::{CsiFrame, CsiLayout};

/// Amplitudes and phases for one CSI capture in [TX, RX, subcarrier] order.
#[derive(Default, Clone, Debug)]
pub struct SignalFrame {
    /// Capture time in nanoseconds since the session began.
    pub captured_at_ns: u64,
    /// Linear amplitudes, with `None` for missing measurements.
    pub amplitudes: Vec<Option<f64>>,
    /// Phases in radians, with `None` for missing measurements.
    pub phases: Vec<Option<f64>>,
}

impl SignalFrame {
    /// Checks that both vectors match the number of samples in the layout.
    pub fn validate_for(&self, layout: &CsiLayout) -> Result<(), &'static str> {
        let tone_count = layout.subcarrier_indices.len();
        let sample_count = layout
            .tx_count
            .checked_mul(layout.rx_count)
            .and_then(|links| links.checked_mul(tone_count))
            .ok_or("Number of samples exceeds usize integer limit.")?;

        if self.amplitudes.len() != sample_count || self.phases.len() != sample_count {
            return Err("Signal frame lengths do not match layout.");
        }
        Ok(())
    }

    /// Converts complex CSI coefficients to linear amplitudes and wrapped phases.
    /// A coefficient with a non-finite component is treated as missing.
    pub fn from_csi_frame(layout: &CsiLayout, frame: &CsiFrame) -> Result<Self, &'static str> {
        frame.csi.validate_for(layout)?;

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

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::{ComplexCsi, CsiTensor};
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    fn layout() -> CsiLayout {
        CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-2, -1, 1, 2],
        }
    }

    fn frame(layout: &CsiLayout) -> CsiFrame {
        let complex_values = [(3.0, 4.0), (-1.0, 1.0), (0.0, -2.0), (0.0, 0.0)];
        CsiFrame {
            captured_at_ns: 120,
            csi: CsiTensor::new(
                layout,
                complex_values
                    .into_iter()
                    .map(|(real, imaginary)| Some(ComplexCsi { real, imaginary }))
                    .collect(),
            )
            .unwrap(),
        }
    }

    #[test]
    fn rejects_overflowing_layout_dimensions() {
        let mut layout = layout();
        let signal = SignalFrame::default();
        layout.tx_count = usize::MAX;
        for rx_count in [1, 2] {
            layout.rx_count = rx_count;
            let error = signal.validate_for(&layout).unwrap_err();
            assert_eq!(error, "Number of samples exceeds usize integer limit.");
        }
    }

    #[test]
    fn converts_complex_values_to_linear_amplitude_and_wrapped_phase() {
        let layout = layout();
        let frame = frame(&layout);
        let signal = SignalFrame::from_csi_frame(&layout, &frame).unwrap();
        let expected_amplitudes = [5.0, 2.0_f64.sqrt(), 2.0, 0.0];
        let expected_phases = [0.9272952180016122, PI - FRAC_PI_4, -FRAC_PI_2, 0.0];

        assert_eq!(signal.captured_at_ns, 120);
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
    fn rejects_a_tensor_from_a_differently_sized_layout() {
        let mut layout = layout();
        let frame = frame(&layout);
        layout.rx_count = 2;

        let error = SignalFrame::from_csi_frame(&layout, &frame).unwrap_err();

        assert_eq!(error, "CSI tensor length does not match layout");
    }

    #[test]
    fn rejects_a_wrong_length_in_either_signal_vector() {
        let layout = layout();
        let mut wrong_amplitudes = SignalFrame::from_csi_frame(&layout, &frame(&layout)).unwrap();
        let mut wrong_phases = wrong_amplitudes.clone();
        wrong_amplitudes.amplitudes.pop();
        wrong_phases.phases.pop();

        for signal in [wrong_amplitudes, wrong_phases] {
            assert_eq!(
                signal.validate_for(&layout),
                Err("Signal frame lengths do not match layout.")
            );
        }
    }

    #[test]
    fn preserves_flattened_link_order_and_missing_samples() {
        let layout = CsiLayout {
            tx_count: 2,
            rx_count: 2,
            subcarrier_indices: vec![-3, 2],
        };
        let amplitudes = [
            Some(1.0),
            None,
            Some(3.0),
            Some(4.0),
            None,
            Some(6.0),
            Some(7.0),
            Some(8.0),
        ];
        let coefficients = amplitudes
            .iter()
            .map(|amplitude| {
                amplitude.map(|real| ComplexCsi {
                    real,
                    imaginary: 0.0,
                })
            })
            .collect();
        let frame = CsiFrame {
            captured_at_ns: 0,
            csi: CsiTensor::new(&layout, coefficients).unwrap(),
        };

        let signal = SignalFrame::from_csi_frame(&layout, &frame).unwrap();

        assert_eq!(signal.amplitudes, amplitudes);
        assert_eq!(
            signal.phases,
            amplitudes.map(|amplitude| amplitude.map(|_| 0.0))
        );
    }
}
