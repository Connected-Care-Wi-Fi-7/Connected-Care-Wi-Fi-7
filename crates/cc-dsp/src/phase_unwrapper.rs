use std::f64::consts::{PI, TAU};

use crate::{SignalFrame, SignalSession, signal_frame::SignalFrameError};

/// Unwraps the frame's phases in place, independently for each TX/RX link.
///
/// The first finite phase in each link anchors the result. The true phase
/// change between consecutive finite measurements must be less than π radians,
/// including across missing tones or gaps in tone indices. Missing and
/// non-finite values are skipped. Jumps of exactly ±π receive no correction.
///
/// Returns a shape error before changing any phases if the frame does not fit the session.
pub fn unwrap_over_subcarriers(
    frame: &mut SignalFrame,
    session: &SignalSession,
) -> Result<(), SignalFrameError> {

    let layout = session.layout();
    frame.validate_for(layout)?;
    let tone_count = layout.subcarrier_indices.len();
    if tone_count == 0 {
        return Ok(());
    }

    for link in frame.phases_mut().chunks_exact_mut(tone_count) {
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
    Ok(())
}

/// Aligns phases with the preceding frame, independently for each TX/RX link.
///
/// The current frame and the latest subcarrier snapshot are compared at the
/// first shared finite tone. Its true change must be less than π radians.
/// The latest temporal snapshot supplies the turns accumulated so far.
/// Links with no shared tone keep their current phases.
pub fn unwrap_over_frames(
    frame: &mut SignalFrame, 
    session: &SignalSession
) -> Result<(), SignalFrameError> {

    let layout = session.layout();
    frame.validate_for(layout)?;
    let tone_count = layout.subcarrier_indices.len();
    if tone_count == 0 {
        return Ok(());
    }
    let Some(previous_subcarriers) = session.unwrapped_subcarriers().back() else {
        return Ok(());
    };
    let Some(previous_temporal) = session.unwrapped_frames().back() else {
        return Ok(());
    };
    
    let current_links = frame.phases_mut().chunks_exact_mut(tone_count);
    let previous_links = previous_subcarriers.phases().chunks_exact(tone_count);
    let aligned_links = previous_temporal.phases().chunks_exact(tone_count);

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
    Ok(())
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
}

#[cfg(test)]
pub(crate) mod subcarrier_tests {
    use super::*;
    use crate::{Background, HampelConfig, WaveletConfig};

    pub(crate) fn synthetic_session(history_length: usize) -> SignalSession {
        session_for(&SignalFrame::synthetic_layout(10, 10, 30), history_length)
    }

    fn session_for(layout: &cc_core::CsiLayout, history_length: usize) -> SignalSession {
        SignalSession::new(
            layout,
            history_length,
            HampelConfig::default(),
            WaveletConfig::default(),
            Background::new(layout, 0.1).unwrap(),
        )
        .unwrap()
    }

    // Later stages reuse this step and its assertions before advancing.
    pub(crate) fn unwrap_and_check(seed: u64, session: &SignalSession) -> SignalFrame {
        let mut frame = SignalFrame::synthetic(seed);
        let input = frame.clone();
        unwrap_over_subcarriers(&mut frame, session).unwrap();
        assert_eq!(frame.captured_at_ns(), input.captured_at_ns());
        assert_eq!(frame.amplitudes(), input.amplitudes());
        let tones = session.layout().subcarrier_indices.len();
        for (before, after) in input
            .phases()
            .chunks(tones)
            .zip(frame.phases().chunks(tones))
        {
            assert_unwrapped_link(before, after);
        }
        frame
    }

    fn assert_unwrapped_link(before: &[Option<f64>], after: &[Option<f64>]) {
        let mut previous: Option<f64> = None;
        for (&wrapped, &unwrapped) in before.iter().zip(after) {
            assert_eq!(wrapped.is_some(), unwrapped.is_some());
            let (Some(raw), Some(phase)) = (wrapped, unwrapped) else {
                continue;
            };
            if let Some(last) = previous {
                assert!((phase - last).abs() <= PI + 1e-12);
            } else {
                assert_eq!(phase, raw);
            }
            let turns = (phase - raw) / TAU;
            assert!((turns - turns.round()).abs() < 1e-12);
            previous = Some(phase);
        }
    }

    #[test]
    fn subcarrier_unwrap_preserves_each_link_and_missing_tones() {
        let session = synthetic_session(0);
        let frame = unwrap_and_check(2, &session);
        assert!(frame.phases().contains(&None));
        assert!(frame.phases().iter().flatten().any(|p| p.abs() > TAU));
    }

    #[test]
    fn subcarrier_unwrap_corrects_opposite_wraps_across_gaps() {
        let session = synthetic_session(0);
        let mut frame = SignalFrame::synthetic(2);
        frame.phases_mut()[..4].copy_from_slice(&[None, Some(3.0), None, Some(-3.0)]);
        frame.phases_mut()[30..33].copy_from_slice(&[Some(-3.0), Some(f64::INFINITY), Some(3.0)]);
        unwrap_over_subcarriers(&mut frame, &session).unwrap();
        let expected = [None, Some(3.0), None, Some(TAU - 3.0)];
        assert_eq!(frame.phases()[..4], expected);
        assert_eq!(frame.phases()[30], Some(-3.0));
        assert_eq!(frame.phases()[31], Some(f64::INFINITY));
        assert_eq!(frame.phases()[32], Some(3.0 - TAU));
    }

    #[test]
    fn subcarrier_unwrap_preserves_exact_half_turns_and_skips_nan() {
        let session = synthetic_session(0);
        let mut frame = SignalFrame::synthetic(2);
        frame.phases_mut()[..4].copy_from_slice(&[0.0, PI, f64::NAN, 0.0].map(Some));
        unwrap_over_subcarriers(&mut frame, &session).unwrap();
        assert_eq!(frame.phases()[..2], [Some(0.0), Some(PI)]);
        assert!(frame.phases()[2].unwrap().is_nan());
        assert_eq!(frame.phases()[3], Some(0.0));
    }

    #[test]
    fn subcarrier_unwrap_rejects_wrong_shape_before_mutation() {
        let session = session_for(&SignalFrame::synthetic_layout(1, 1, 30), 0);
        let mut frame = SignalFrame::synthetic(2);
        let before = frame.phases().to_vec();
        let result = unwrap_over_subcarriers(&mut frame, &session);
        assert_eq!(result, Err(SignalFrameError::LengthMismatch));
        assert_eq!(frame.phases(), before);
    }
}
