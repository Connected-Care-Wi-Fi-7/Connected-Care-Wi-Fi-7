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
/// Compare each shared finite tone with the previous capture. Its true change
/// must be less than π radians. A gap can hide a whole turn, so the correction
/// can change across a link. Newly visible tones borrow the neighbouring shift.
/// Links with no shared tone keep their current phases.
pub fn unwrap_over_frames(
    frame: &mut SignalFrame,
    session: &SignalSession,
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
        let mut shift = None;
        for tone in 0..tone_count {
            if let (Some(current), Some(previous), Some(aligned)) =
                (current_link[tone], previous_link[tone], aligned_link[tone])
            {
                let jump = previous - current;
                let accumulated = aligned - previous;
                if jump.is_finite() && accumulated.is_finite() {
                    let turns = (jump / TAU).round_ties_even() + (accumulated / TAU).round();
                    let correction = turns * TAU;
                    if shift.is_none() {
                        for phase in current_link[..tone].iter_mut().flatten() {
                            *phase += correction;
                        }
                    }
                    shift = Some(correction);
                }
            }
            if let (Some(phase), Some(correction)) = (&mut current_link[tone], shift) {
                *phase += correction;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod subcarrier_tests {
    use super::*;
    use crate::{Background, HampelConfig, WaveletConfig};

    /// Later stages reuse this function to build the session before their assertions.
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
        unwrap_subcarriers_and_check(&mut frame, session);
        unwrap_frames_and_check(&mut frame, session);
        frame
    }

    fn unwrap_subcarriers_and_check(frame: &mut SignalFrame, session: &SignalSession) {
        let input = frame.clone();
        unwrap_over_subcarriers(frame, session).unwrap();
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
    }

    fn unwrap_frames_and_check(frame: &mut SignalFrame, session: &SignalSession) {
        let input = frame.clone();
        unwrap_over_frames(frame, session).unwrap();
        assert_eq!(frame.captured_at_ns(), input.captured_at_ns());
        assert_eq!(frame.amplitudes(), input.amplitudes());
        let Some(previous) = session.unwrapped_frames().back() else {
            assert_eq!(frame.phases(), input.phases());
            return;
        };
        for (i, (&before, &after)) in previous.phases().iter().zip(frame.phases()).enumerate() {
            assert_eq!(input.phases()[i].is_some(), after.is_some());
            if let (Some(raw), Some(phase)) = (input.phases()[i], after) {
                let turns = (phase - raw) / TAU;
                assert!((turns - turns.round()).abs() < 1e-12);
            }
            if let (Some(a), Some(b)) = (before, after) {
                assert!((b - a).abs() <= PI, "sample {i} jumped from {a} to {b}");
            }
        }
        let tones = session.layout().subcarrier_indices.len();
        for link in frame.phases().chunks(tones) {
            for pair in link.windows(2) {
                if let [Some(a), Some(b)] = pair {
                    assert!((b - a).abs() <= PI);
                }
            }
        }
    }

    fn assert_unwrapped_link(before: &[Option<f64>], after: &[Option<f64>]) {
        let mut previous: Option<f64> = None;
        for (&wrapped, &unwrapped) in before.iter().zip(after) {
            assert_eq!(wrapped.is_some(), unwrapped.is_some());
            let (Some(raw), Some(phase)) = (wrapped, unwrapped) else {
                continue;
            };
            if let Some(last) = previous {
                assert!((phase - last).abs() <= PI);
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

    // Only the first two stage outputs are consumed by these temporal tests.
    fn record_unwrapped(session: &mut SignalSession, input: SignalFrame) -> SignalFrame {
        let mut frame = input.clone();
        unwrap_subcarriers_and_check(&mut frame, session);
        let subcarriers = frame.clone();
        unwrap_frames_and_check(&mut frame, session);
        let mut snapshots = std::array::from_fn(|_| frame.clone());
        snapshots[0] = input;
        snapshots[1] = subcarriers;
        session.commit_capture(snapshots).unwrap();
        frame
    }

    #[test]
    fn temporal_unwrap_keeps_every_shared_tone_continuous_across_turns() {
        let mut session = synthetic_session(1);
        for seed in 0..32 {
            record_unwrapped(&mut session, SignalFrame::synthetic(seed));
        }
        let frame = unwrap_and_check(32, &session);
        let start = SignalFrame::synthetic(0).phases()[0].unwrap();
        assert!((frame.phases()[0].unwrap() - start - 2.0 * TAU).abs() < 1e-12);
    }

    #[test]
    fn temporal_unwrap_uses_later_shared_tones_and_reanchors_after_a_gap() {
        let mut session = synthetic_session(1);
        let mut previous = SignalFrame::synthetic(1);
        previous.phases_mut()[..30].fill(Some(3.0));
        previous.phases_mut()[30..60].fill(None);
        record_unwrapped(&mut session, previous);
        let mut current = SignalFrame::synthetic(2);
        current.phases_mut()[..60].fill(Some(-3.0));
        current.phases_mut()[0] = None;
        let result = record_unwrapped(&mut session, current);
        assert_eq!(result.phases()[0], None);
        assert_eq!(result.phases()[1], Some(TAU - 3.0));
        assert_eq!(result.phases()[30], Some(-3.0));
    }

    #[test]
    fn temporal_unwrap_preserves_exact_half_turns_in_both_directions() {
        let mut session = synthetic_session(1);
        for (seed, phase) in [0.0, PI, 0.0, -PI, 0.0].into_iter().enumerate() {
            let mut input = SignalFrame::synthetic(seed as u64);
            input.phases_mut().fill(Some(phase));
            let result = record_unwrapped(&mut session, input);
            assert_eq!(result.phases()[0], Some(phase));
        }
    }
}
