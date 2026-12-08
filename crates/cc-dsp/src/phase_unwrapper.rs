use std::f64::consts::{PI, TAU};

use crate::{SignalFrame, SignalSession};

/// Unwraps the frame's phases in place, independently for each TX/RX link.
///
/// The first phase in each link anchors the result. The true phase
/// change between consecutive finite measurements must be less than π radians,
/// including across missing tones or gaps in tone indices. Missing and
/// non-finite values are skipped. Jumps of exactly ±π receive no correction.
pub fn unwrap_over_subcarriers(frame: &mut SignalFrame, session: &SignalSession) {
    let layout = session.layout();
    let tone_count = layout.subcarrier_indices.len();
    if tone_count == 0 {
        return;
    }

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

/// Aligns phases with the preceding frame, independently for each TX/RX link.
///
/// The current frame and the latest subcarrier snapshot are compared at the
/// first shared finite tone. Its true change must be less than π radians.
/// The latest temporal snapshot supplies the turns accumulated so far.
/// Links with no shared tone keep their current phases.
pub fn unwrap_over_frames(frame: &mut SignalFrame, session: &SignalSession) {
    let layout = session.layout();
    let Some(previous_subcarriers) = session.unwrapped_subcarriers.read_back() else {
        return;
    };
    let Some(previous_temporal) = session.unwrapped_frames.read_back() else {
        return;
    };

    let tone_count = layout.subcarrier_indices.len();
    if tone_count == 0 {
        return;
    }

    let current_links = frame.phases.chunks_exact_mut(tone_count);
    let previous_links = previous_subcarriers.phases.chunks_exact(tone_count);
    let aligned_links = previous_temporal.phases.chunks_exact(tone_count);

    for (current_link, (previous_link, aligned_link)) in
        current_links.zip(previous_links.zip(aligned_links))
    {
        let mut turns = 0.0;
        for tone in 0..tone_count {
            let (Some(current), Some(previous), Some(aligned)) =
                (current_link[tone], previous_link[tone], aligned_link[tone])
            else {
                continue;
            };

            let jump = previous - current;
            let accumulated_offset = aligned - previous;
            if !jump.is_finite() || !accumulated_offset.is_finite() {
                continue;
            }

            // Round the new jump separately so an exact half turn adds no correction.
            let new_turns = (jump / TAU).round_ties_even();
            let previous_turns = (accumulated_offset / TAU).round();
            turns = previous_turns + new_turns;
            break;
        }

        if turns == 0.0 {
            continue;
        }

        let shift = turns * TAU;
        for phase in current_link.iter_mut().flatten() {
            if phase.is_finite() {
                *phase += shift;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::CsiLayout;

    fn temporal_frame(captured_at_ns: u64, phases: &[Option<f64>]) -> SignalFrame {
        SignalFrame {
            captured_at_ns,
            amplitudes: phases.iter().map(|phase| phase.map(|_| 1.0)).collect(),
            phases: phases.to_vec(),
        }
    }

    fn wrapped_phase(phase: f64) -> f64 {
        phase.sin().atan2(phase.cos())
    }

    fn advance_temporal_stage(input: SignalFrame, session: &mut SignalSession) -> SignalFrame {
        let mut output = input.clone();
        unwrap_over_frames(&mut output, session);
        session.unwrapped_subcarriers.push_snapshot(input);
        session.unwrapped_frames.push_copy(&output);
        output
    }

    #[test]
    fn aligns_links_across_frames_through_multiple_turns_in_both_directions() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 2,
            subcarrier_indices: vec![-3, 2],
        };
        let mut session = SignalSession::new(&layout, 1);
        for (captured_at_ns, phase) in (0..).zip([2.8_f64, 3.5, 5.9, 8.2, 10.4]) {
            let expected = [phase, phase + 0.2, -phase, -phase - 0.2];
            let lead = wrapped_phase(phase);
            let input = [lead, lead + 0.2, -lead, -lead - 0.2].map(Some);
            let frame =
                advance_temporal_stage(temporal_frame(captured_at_ns, &input), &mut session);

            frame.validate_for(&layout).unwrap();
            assert_eq!(frame.captured_at_ns, captured_at_ns);
            assert_eq!(frame.amplitudes, [Some(1.0); 4]);
            for (actual, expected) in frame.phases.iter().zip(expected) {
                assert!((actual.unwrap() - expected).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn uses_later_overlapping_tones_and_reanchors_links_without_overlap() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 2,
            subcarrier_indices: vec![-3, 2],
        };
        let mut session = SignalSession::new(&layout, 1);
        let first = temporal_frame(0, &[Some(3.0), None, None, Some(3.0)]);
        let second = temporal_frame(1, &[None, Some(-3.0), Some(f64::NAN), Some(-3.0)]);
        let third = temporal_frame(2, &[None, Some(3.0), None, Some(-2.8)]);

        advance_temporal_stage(first, &mut session);
        let second = advance_temporal_stage(second, &mut session);

        assert_eq!(second.phases[..2], [None, Some(-3.0)]);
        assert!(second.phases[2].unwrap().is_nan());
        assert_eq!(second.phases[3], Some(TAU - 3.0));

        let third = advance_temporal_stage(third, &mut session);
        assert_eq!(third.phases, [None, Some(3.0 - TAU), None, Some(TAU - 2.8)]);
    }

    #[test]
    fn stops_at_the_first_shared_finite_tone_even_when_no_shift_is_needed() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-3, -2, 2],
        };
        let mut session = SignalSession::new(&layout, 1);
        session
            .unwrapped_subcarriers
            .push_copy(&temporal_frame(0, &[Some(3.0), Some(PI), Some(3.0)]));
        session.unwrapped_frames.push_copy(&temporal_frame(
            0,
            &[Some(f64::INFINITY), Some(PI), Some(3.0)],
        ));
        let phases = [Some(-3.0), Some(0.0), Some(-3.0)];
        let mut current = temporal_frame(1, &phases);

        unwrap_over_frames(&mut current, &session);

        assert_eq!(current.phases, phases);
    }

    #[test]
    fn unwraps_multiple_turns_in_both_directions_across_missing_tones() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 2,
            subcarrier_indices: vec![-6, -5, -4, -3, -1, 1, 2, 3, 4],
        };
        let mut rising = [0.0, 2.8, 3.6, 0.0, 4.5, 5.7, 6.9, 8.1, 9.7].map(Some);
        rising[0] = None;
        rising[3] = None;
        let expected = rising
            .into_iter()
            .chain(rising.map(|sample| sample.map(|phase| -phase)));
        let wrapped: Vec<_> = expected
            .clone()
            .map(|phase| phase.map(wrapped_phase))
            .collect();
        let mut signal = temporal_frame(120, &wrapped);
        let amplitudes = signal.amplitudes.clone();

        let session = SignalSession::new(&layout, 0);
        unwrap_over_subcarriers(&mut signal, &session);

        signal.validate_for(&layout).unwrap();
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

        let session = SignalSession::new(&layout, 0);
        unwrap_over_subcarriers(&mut signal, &session);

        assert_eq!(
            signal.phases[..4],
            [Some(0.0), Some(PI), Some(0.0), Some(3.0)]
        );
        assert!(signal.phases[4].unwrap().is_nan());
        assert_eq!(signal.phases[5], Some(TAU - 3.0));
    }
}
