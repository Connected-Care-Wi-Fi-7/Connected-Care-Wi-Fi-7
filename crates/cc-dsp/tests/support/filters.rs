use super::{Context, SignalFrame, channels, close};

/// sorts the values in place and averages the two middle values if the count is even
/// otherwise returns the middle value
fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[(values.len() - 1) / 2].midpoint(values[values.len() / 2])
}

/// checks each available amplitude and phase against its output and the previous
/// inputs at the same position, starting with the most recent frame
fn windows(
    f: &SignalFrame,
    c: &Context,
    stage: usize,
    size: usize,
    check: impl Fn(usize, f64, f64, &[Option<f64>]) -> bool,
) -> bool {
    let mut past = Vec::with_capacity(size);
    channels(c.input).iter().enumerate().all(|(ch, input)| {
        input.iter().enumerate().all(|(i, &x)| {
            let Some(x) = x else { return true };
            past.clear();
            past.extend(
                c.history
                    .iter()
                    .rev()
                    .take(size - 1)
                    .map(|frames| channels(&frames[stage])[ch][i]),
            );
            channels(f)[ch][i].is_some_and(|y| check(ch, x, y, &past))
        })
    })
}

/// works out the median and outlier limit for each hampel window
/// skips windows with fewer than 3 available samples
fn hampel(f: &SignalFrame, c: &Context, check: impl Fn(f64, f64, f64, f64) -> bool) -> bool {
    let config = c.session.hampel_config();
    windows(f, c, 3, config.window_size(), |_, x, y, past| {
        let mut values: Vec<_> = std::iter::once(x)
            .chain(past.iter().flatten().copied())
            .collect();
        if values.len() < 3 {
            return true;
        }
        let m = median(&mut values);
        for v in &mut values {
            *v = (*v - m).abs();
        }
        check(x, y, m, config.threshold() * (1.4826 * median(&mut values)))
    })
}

/// checks that the filtered value is within the allowed distance of the window median
pub(crate) fn no_spike_more_than_threshold_mads_above_or_below_window_median(
    f: SignalFrame,
    c: &Context,
) -> bool {
    hampel(&f, c, |_, y, m, limit| (y - m).abs() <= limit)
}

/// checks that hampel replaces outliers with the median and leaves everything else alone
pub(crate) fn replaces_only_outliers(f: SignalFrame, c: &Context) -> bool {
    hampel(&f, c, |x, y, m, limit| {
        y == if (x - m).abs() > limit { m } else { x }
    })
}

/// checks that hampel leaves the sample alone if there are fewer than 3 values to compare
pub(crate) fn preserves_short_windows(f: SignalFrame, c: &Context) -> bool {
    windows(
        &f,
        c,
        3,
        c.session.hampel_config().window_size(),
        |_, x, y, past| past.iter().flatten().count() >= 2 || x == y,
    )
}

/// checks that wavelet denoising only changes a value if its threshold is enabled,
/// the window is full and the previous sample is available
pub(crate) fn bypasses_inactive_channels(f: SignalFrame, c: &Context) -> bool {
    let config = c.session.wavelet_config();
    let limits = [config.amplitude_threshold(), config.phase_threshold()];
    let size = 1 << config.levels();
    windows(&f, c, 4, size, |ch, x, y, past| {
        x == y
            || (limits[ch] > 0.0
                && past.len() + 1 == size
                && past.first().is_some_and(Option::is_some))
    })
}

/// checks that wavelet denoising leaves a constant run of samples unchanged
pub(crate) fn preserves_constants(f: SignalFrame, c: &Context) -> bool {
    windows(
        &f,
        c,
        4,
        1 << c.session.wavelet_config().levels(),
        |_, x, y, past| past.iter().map_while(|&v| v).any(|v| v != x) || close(x, y),
    )
}

/// checks that wavelet denoising reduces noise power by at least 3 dB over 16 frames
/// the first amplitude alternates between 0.9 and 1.1 around a clean value of 1
pub(crate) fn reduces_known_noise(f: SignalFrame, c: &Context) -> bool {
    let power = |frame: &SignalFrame| frame.amplitudes()[0].map_or(f64::NAN, |x| (x - 1.0).powi(2));
    let total = |i: usize, last: &SignalFrame| {
        c.history
            .iter()
            .map(|frames| power(&frames[i]))
            .sum::<f64>()
            + power(last)
    };
    let input = total(4, c.input);
    input > 0.0 && total(5, &f) * 10f64.powf(0.3) <= input
}
