use super::{Context, SignalFrame, close};
use std::f64::consts::{PI, TAU};

/// splits the phases into one group of subcarriers per transmitter and receiver pair
fn links<'a>(f: &'a SignalFrame, c: &Context) -> impl Iterator<Item = &'a [Option<f64>]> + use<'a> {
    f.phases()
        .chunks_exact(c.session.layout().subcarrier_indices.len())
}

/// checks that the phase changes by at most pi radians between consecutive
/// available subcarriers on the same link
pub(crate) fn no_jump_more_than_pi_rad_between_neighbouring_subcarriers_on_same_frame(
    f: SignalFrame,
    c: &Context,
) -> bool {
    links(&f, c).all(|link| {
        let phases = link.iter().flatten();
        phases
            .clone()
            .zip(phases.skip(1))
            .all(|(a, b)| (a - b).abs() <= PI + 1e-10)
    })
}

/// checks that unwrapping only adds or removes whole turns from each phase
pub(crate) fn preserves_phase_modulo_tau(f: SignalFrame, c: &Context) -> bool {
    f.phases()
        .iter()
        .flatten()
        .zip(c.input.phases().iter().flatten())
        .all(|(x, y)| {
            let turns = (x - y) / TAU;
            close(turns, turns.round())
        })
}

/// checks that the first available phase on each link stays the same
pub(crate) fn anchors_first_tone(f: SignalFrame, c: &Context) -> bool {
    links(&f, c)
        .zip(links(c.input, c))
        .all(|(x, y)| x.iter().flatten().next() == y.iter().flatten().next())
}

/// checks that a jump of exactly pi radians keeps its original direction
pub(crate) fn preserves_half_turn(f: SignalFrame, c: &Context) -> bool {
    links(&f, c).zip(links(c.input, c)).all(|(out, input)| {
        let pairs = input.iter().flatten().zip(out.iter().flatten());
        pairs
            .clone()
            .zip(pairs.skip(1))
            .all(|((a, x), (b, y))| (b - a).abs() != PI || close(y - x, b - a))
    })
}

/// checks that the same subcarrier changes by at most pi radians between
/// the current and previous frame if present in both
pub(crate) fn no_jump_more_than_pi_rad_between_same_subcarriers_on_neighbouring_frames(
    f: SignalFrame,
    c: &Context,
) -> bool {
    c.session.unwrapped_frames().back().is_none_or(|prev| {
        f.phases()
            .iter()
            .zip(prev.phases())
            .all(|(&x, &y)| x.zip(y).is_none_or(|(x, y)| (x - y).abs() <= PI + 1e-10))
    })
}

/// checks that temporal unwrapping leaves a link alone if it has no
/// subcarriers in common with the previous frame
pub(crate) fn preserves_unanchored_links(f: SignalFrame, c: &Context) -> bool {
    let Some(prev) = c.session.unwrapped_frames().back() else {
        return f.phases() == c.input.phases();
    };
    links(&f, c)
        .zip(links(c.input, c))
        .zip(links(prev, c))
        .all(|((out, input), old)| {
            input
                .iter()
                .zip(old)
                .any(|(x, y)| x.is_some() && y.is_some())
                || out == input
        })
}

/// checks that a subcarrier missing from the previous frame takes the shift of
/// the last shared subcarrier, or the first shared one if it comes before it
pub(crate) fn inherits_neighbour_shift(f: SignalFrame, c: &Context) -> bool {
    let Some(prev) = c.session.unwrapped_frames().back() else {
        return true;
    };
    links(&f, c)
        .zip(links(c.input, c))
        .zip(links(prev, c))
        .all(|((out, input), old)| {
            let shifts =
                (0..out.len()).filter_map(|i| Some((old[i].is_some(), out[i]? - input[i]?)));
            let Some((_, mut shift)) = shifts.clone().find(|p| p.0) else {
                return true;
            };
            shifts.into_iter().all(|(shared, delta)| {
                if shared {
                    shift = delta;
                }
                close(delta, shift)
            })
        })
}

/// groups the signed subcarrier index, original phase and residual for each link
/// only runs the check if there are at least 2 points to fit a line to
fn fitted_links(f: &SignalFrame, c: &Context, check: impl Fn(&[(f64, f64, f64)]) -> bool) -> bool {
    let tones = &c.session.layout().subcarrier_indices;
    links(f, c).zip(links(c.input, c)).all(|(out, input)| {
        let points: Vec<_> = tones
            .iter()
            .enumerate()
            .filter_map(|(i, &k)| Some((f64::from(k), input[i]?, out[i]?)))
            .collect();
        points.len() < 2 || check(&points)
    })
}

/// checks that the residual phases on each fitted link average to roughly zero
pub(crate) fn removes_offset(f: SignalFrame, c: &Context) -> bool {
    fitted_links(&f, c, |p| {
        close(p.iter().map(|x| x.2).sum::<f64>() / p.len() as f64, 0.0)
    })
}

/// checks that there's no linear trend left in the residual phases across subcarriers
pub(crate) fn removes_slope(f: SignalFrame, c: &Context) -> bool {
    fitted_links(&f, c, |p| {
        let mean = p.iter().map(|x| x.0).sum::<f64>() / p.len() as f64;
        close(
            p.iter().map(|&(k, _, r)| (k - mean) * r).sum::<f64>() / p.len() as f64,
            0.0,
        )
    })
}

/// checks that the phase removed from each subcarrier lies on the same straight line
/// as the amounts removed from the first and last available subcarriers
pub(crate) fn removes_only_a_line(f: SignalFrame, c: &Context) -> bool {
    fitted_links(&f, c, |p| {
        let (a, x, r) = p[0];
        let (b, y, s) = p[p.len() - 1];
        let slope = ((y - s) - (x - r)) / (b - a);
        p.iter()
            .all(|&(k, v, w)| close(v - w, x - r + slope * (k - a)))
    })
}

/// checks that a link with fewer than 2 available phases is left alone
/// as there aren't enough points to fit a line
pub(crate) fn preserves_underdetermined_links(f: SignalFrame, c: &Context) -> bool {
    links(&f, c)
        .zip(links(c.input, c))
        .all(|(out, input)| input.iter().flatten().nth(1).is_some() || out == input)
}
