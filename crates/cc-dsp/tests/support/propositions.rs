use std::collections::VecDeque;

use crate::{SignalFrame, SignalSession};
use cc_core::ProcessedFrame;

use super::histories;

#[path = "filters.rs"]
mod filters;
#[path = "phase.rs"]
mod phase;

pub(super) use {filters::*, phase::*};

/// context gives each proposition the full state of a pipeline,
/// and the frame at the current pipeline stage
pub(super) struct Context<'a> {
    pub input: &'a SignalFrame,
    pub session: &'a SignalSession,
    pub history: &'a VecDeque<Vec<SignalFrame>>,
    pub background: &'a [Option<f64>],
    pub settings: Settings,
}

pub(super) type Settings = (usize, usize, f64, u32, f64, f64, f64);

/// collects the history length and filter and background settings from the session
/// in the same order as the generated test cases
pub(super) fn settings(s: &SignalSession) -> Settings {
    let h = s.hampel_config();
    let w = s.wavelet_config();
    (
        s.inputs().length(),
        h.window_size(),
        h.threshold(),
        w.levels(),
        w.amplitude_threshold(),
        w.phase_threshold(),
        s.background().adaptation_rate(),
    )
}

/// checks if two values are close enough to allow for floating point rounding
fn close(x: f64, y: f64) -> bool {
    (x - y).abs() <= 1e-10 * x.abs().max(y.abs()).max(1.0)
}

/// returns the amplitudes and phases together so the same checks can run on both
fn channels(frame: &SignalFrame) -> [&[Option<f64>]; 2] {
    [frame.amplitudes(), frame.phases()]
}

/// checks that the timestamp hasn't changed and both channels match the layout size
pub(super) fn preserves_structure(f: SignalFrame, c: &Context) -> bool {
    let layout = c.session.layout();
    let n = layout.tx_count * layout.rx_count * layout.subcarrier_indices.len();
    f.captured_at_ns() == c.input.captured_at_ns() && channels(&f).iter().all(|v| v.len() == n)
}

/// checks that amplitudes and phases are missing in exactly the same places as before
pub(super) fn preserves_missing(f: SignalFrame, c: &Context) -> bool {
    channels(&f)
        .into_iter()
        .flatten()
        .zip(channels(c.input).into_iter().flatten())
        .all(|(x, y)| x.is_some() == y.is_some())
}

/// checks that none of the available amplitudes or phases are NaN or infinite
pub(super) fn preserves_finite_values(f: SignalFrame, _: &Context) -> bool {
    channels(&f)
        .into_iter()
        .flatten()
        .flatten()
        .all(|v| v.is_finite())
}

/// checks that running a stage hasn't changed the settings, background or stored frames
/// and that the current frame is newer than the last one stored
pub(super) fn preserves_committed_state(f: SignalFrame, c: &Context) -> bool {
    settings(c.session) == c.settings
        && c.session.background().amplitudes() == c.background
        && c.history
            .back()
            .is_none_or(|last| last[0].captured_at_ns() < f.captured_at_ns())
        && matches_history(c.session, c.history, c.settings.0)
}

/// compares each history buffer's capacity, timestamps and samples against
/// the snapshots kept by the test
pub(super) fn matches_history(
    session: &SignalSession,
    history: &VecDeque<Vec<SignalFrame>>,
    capacity: usize,
) -> bool {
    histories(session).iter().enumerate().all(|(i, queue)| {
        queue.length() == capacity
            && queue.frames().len() == history.len()
            && queue.frames().iter().zip(history).all(|(stored, frames)| {
                stored.captured_at_ns() == frames[i].captured_at_ns()
                    && channels(stored) == channels(&frames[i])
            })
    })
}

/// checks that the ProcessedFrame keeps the timestamp, phase and missing samples
/// and uses the amplitudes before and after background subtraction for amplitude
/// and dynamic_amplitude respectively
/// energy needs a current sample and variance also needs a previous sample
pub(super) fn preserves_output(f: SignalFrame, c: &Context, output: &ProcessedFrame) -> bool {
    let layout = c.session.layout();
    let tones = layout.subcarrier_indices.len();
    output.captured_at_ns == f.captured_at_ns()
        && output.reflections.is_empty()
        && output.motion_energy.is_some() == f.amplitudes().iter().any(Option::is_some)
        && c.input.amplitudes().iter().enumerate().all(|(i, &amp)| {
            let link = i / tones;
            let sample = output.signals.get(
                layout,
                link / layout.rx_count,
                link % layout.rx_count,
                i % tones,
            );
            match (sample, amp, f.amplitudes()[i]) {
                (Some(Some(s)), Some(a), Some(r)) => {
                    s.amplitude == a
                        && s.dynamic_amplitude == r
                        && s.phase_rad == f.phases()[i]
                        && s.variance.is_some()
                            == c.history
                                .iter()
                                .any(|past| past[6].amplitudes()[i].is_some())
                }
                (Some(None), None, None) => true,
                _ => false,
            }
        })
}

/// checks that the stage hasn't changed any amplitudes
pub(super) fn preserves_amplitude(f: SignalFrame, c: &Context) -> bool {
    f.amplitudes() == c.input.amplitudes()
}

/// checks that the stage hasn't changed any phases
pub(super) fn preserves_phase(f: SignalFrame, c: &Context) -> bool {
    f.phases() == c.input.phases()
}

/// checks that the first amplitude seen at each position gives a dynamic amplitude of zero
pub(super) fn seeds_first_observation(f: SignalFrame, c: &Context) -> bool {
    f.amplitudes()
        .iter()
        .zip(c.background)
        .all(|(&r, b)| b.is_some() || r.is_none_or(|x| x == 0.0))
}

/// checks that the previous background estimate is subtracted from the current amplitude
pub(super) fn subtracts_previous_background(f: SignalFrame, c: &Context) -> bool {
    c.input
        .amplitudes()
        .iter()
        .zip(c.background)
        .enumerate()
        .all(|(i, (&x, &b))| {
            x.zip(b)
                .is_none_or(|(x, b)| f.amplitudes()[i] == Some(x - b))
        })
}

/// checks that finish() sets the background on the first observation, updates it once
/// on later observations and leaves it alone when the sample is missing
pub(super) fn adapts_once_on_commit(f: SignalFrame, c: &Context) -> bool {
    let rate = c.session.background().adaptation_rate();
    c.session
        .background()
        .amplitudes()
        .iter()
        .enumerate()
        .all(
            |(i, &estimate)| match (c.background[i], c.input.amplitudes()[i]) {
                (b, None) => estimate == b && f.amplitudes()[i].is_none(),
                (None, x) => estimate == x,
                (Some(b), Some(x)) => {
                    estimate.is_some_and(|y| close(y, (1.0 - rate) * b + rate * x))
                }
            },
        )
}
