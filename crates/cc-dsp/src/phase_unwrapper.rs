use std::f64::consts::{PI, TAU};

use cc_core::CsiLayout;

use crate::SignalFrame;

/// Unwraps the frame's phases in place, independently for each TX/RX link.
///
/// The first finite phase in each link anchors the result. The true phase
/// change between consecutive finite measurements must be less than π radians,
/// including across missing tones or gaps in tone indices. Missing and
/// non-finite values are skipped. Jumps of exactly ±π receive no correction.
///
/// Leaves the frame untouched if its amplitude or phase count does not match
/// the layout, or if the layout dimensions overflow.
pub fn unwrap_over_subcarriers(layout: &CsiLayout, frame: &mut SignalFrame) {
    if frame.validate_layout(layout).is_err() || frame.phases.is_empty() {
        return;
    }

    let tone_count = layout.subcarrier_indices.len();
    for link in frame.phases.chunks_exact_mut(tone_count) {
        let mut previous = None;
        let mut offset = 0.0;
        for phase in link.iter_mut().flatten().filter(|phase| phase.is_finite()) {
            let wrapped = *phase;
            if let Some(previous) = previous {
                let jump = wrapped - previous;
                if jump > PI {
                    offset -= TAU;
                } else if jump < -PI {
                    offset += TAU;
                }
            }
            previous = Some(wrapped);
            *phase = wrapped + offset;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::{ComplexCsi, CsiFrame, CsiTensor};

    #[test]
    fn unwraps_multiple_turns_in_both_directions_across_missing_tones() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 2,
            subcarrier_indices: vec![-6, -5, -4, -3, -1, 1, 2, 3, 4],
        };
        let rising = [
            None,
            Some(2.8_f64),
            Some(3.6),
            None,
            Some(4.5),
            Some(5.7),
            Some(6.9),
            Some(8.1),
            Some(9.7),
        ];
        let expected = rising
            .into_iter()
            .chain(rising.map(|sample| sample.map(|phase| -phase)));
        let raw = CsiFrame {
            captured_at_ns: 120,
            csi: CsiTensor::new(
                &layout,
                expected
                    .clone()
                    .map(|sample| {
                        sample.map(|phase| ComplexCsi {
                            real: phase.cos(),
                            imaginary: phase.sin(),
                        })
                    })
                    .collect(),
            )
            .unwrap(),
        };
        let mut signal = SignalFrame::from_csi_frame(&layout, &raw).unwrap();
        let amplitudes = signal.amplitudes.clone();

        unwrap_over_subcarriers(&layout, &mut signal);

        assert_eq!(signal.captured_at_ns, 120);
        assert_eq!(signal.amplitudes, amplitudes);
        for (actual, expected) in signal.phases.into_iter().zip(expected) {
            match expected {
                Some(value) => assert!((actual.unwrap() - value).abs() < 1e-12),
                None => assert_eq!(actual, None),
            }
        }
    }

    #[test]
    fn preserves_exact_pi_jumps_and_skips_non_finite_values() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-3, -2, -1, 1, 2, 3],
        };
        let mut signal = SignalFrame {
            captured_at_ns: 0,
            amplitudes: vec![Some(1.0); 6],
            phases: vec![
                Some(0.0),
                Some(PI),
                Some(0.0),
                Some(3.0),
                Some(f64::NAN),
                Some(-3.0),
            ],
        };

        unwrap_over_subcarriers(&layout, &mut signal);

        assert_eq!(
            signal.phases[..4],
            [Some(0.0), Some(PI), Some(0.0), Some(3.0)]
        );
        assert!(signal.phases[4].unwrap().is_nan());
        assert_eq!(signal.phases[5], Some(TAU - 3.0));
    }

    #[test]
    fn leaves_the_frame_unchanged_when_either_sample_count_does_not_match() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-3, 2],
        };
        let mut wrong_amplitude_count = SignalFrame {
            captured_at_ns: 0,
            amplitudes: vec![Some(1.0)],
            phases: vec![Some(3.0), Some(-3.0)],
        };
        let mut wrong_phase_count = SignalFrame {
            captured_at_ns: 0,
            amplitudes: vec![Some(1.0); 2],
            phases: vec![Some(3.0), Some(-3.0), None],
        };

        unwrap_over_subcarriers(&layout, &mut wrong_amplitude_count);
        unwrap_over_subcarriers(&layout, &mut wrong_phase_count);

        assert_eq!(wrong_amplitude_count.phases, [Some(3.0), Some(-3.0)]);
        assert_eq!(wrong_phase_count.phases, [Some(3.0), Some(-3.0), None]);
    }
}
