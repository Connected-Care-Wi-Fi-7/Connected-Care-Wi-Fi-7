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
