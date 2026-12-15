//! extracts motion from the background stage and reflections from the input frames
use std::f64::consts::{PI, TAU};

use cc_core::{CsiSession, ProcessedSample, ReflectionObservation};

use crate::{FrameBuffer, SignalFrame, SignalSession};

/// squares the change in amplitude so increases and decreases both count as motion
/// then takes the average over the samples we have
pub(crate) fn motion_energy(samples: &[Option<ProcessedSample>]) -> Option<f64> {
    let mut energy = 0.;
    let mut count = 0.;

    for sample in samples.iter().flatten() {
        count += 1.;
        energy += (sample.dynamic_amplitude.powi(2) - energy) / count;
    }

    (count > 0. && energy.is_finite()).then_some(energy)
}

/// checks how much one subcarrier has varied over the last few frames
/// the current frame hasn't been added to the history yet
pub(crate) fn variance(history: &FrameBuffer, index: usize, current: f64) -> Option<f64> {
    let values = history
        .frames()
        .iter()
        .filter_map(|past| past.amplitudes()[index])
        .chain([current]);

    // update the mean and the sum of squared differences in one pass
    let (mut n, mut mean, mut sum) = (0.0, 0.0, 0.0);
    for value in values.filter(|v| v.is_finite()) {
        n += 1.0;
        let delta = value - mean;
        mean += delta / n;
        sum += delta * (value - mean);
    }

    (n >= 2.0 && sum.is_finite()).then_some(sum / n)
}

/// speed of light in metres per second
const C: f64 = 299_792_458.0;

/// which side faces the room when looking from RX antenna 0 towards antenna 1
#[derive(Clone, Copy, Debug)]
pub enum Side {
    /// the room is on the left
    Left,
    /// the room is on the right
    Right,
}

/// one transmitter and one receiver, each with its own antennas
/// We measure reflections from TX 0 using a horizontal RX 0–RX 1 pair.
/// Bearing assumes the reflector is at receiver height. Elevation biases
/// the floor-plan angle and cannot be recovered from this pair alone.
#[derive(Clone, Copy, Debug)]
pub struct Antennas {
    /// distance between the two RX antennas in metres
    pub spacing_m: f64,
    /// direction from RX 0 to RX 1 in radians from +x towards +y
    pub orientation_rad: f64,
    /// resolves the two possible directions for the same phase difference
    pub side: Side,
    /// distance from TX 0 to RX 0 in metres
    pub direct_m: f64,
    /// longest reflected path we expect in the room
    pub max_path_m: f64,
}

/// the antenna setup and subcarrier frequencies stay the same throughout a session
pub(crate) struct Estimator {
    antennas: Antennas,
    centre_hz: f64,
    frequencies: Vec<f64>,
}

impl Estimator {
    /// check the antenna spacing and the gaps between subcarriers once at startup
    pub(crate) fn new(session: &CsiSession, antennas: Antennas) -> Option<Self> {
        let layout = &session.layout;
        if layout.tx_count == 0 || layout.rx_count < 2 || layout.subcarrier_indices.len() < 3 {
            return None;
        }

        let centre_hz = session.center_frequency_hz as f64;
        let step = f64::from(session.subcarrier_spacing_hz);
        let frequencies: Vec<_> = layout
            .subcarrier_indices
            .iter()
            .map(|&tone| centre_hz + f64::from(tone) * step)
            .collect();

        // beyond half a wavelength, different angles can give the same phase difference
        let half_wavelength = C / (2.0 * frequencies.last()?);
        if !antennas.orientation_rad.is_finite()
            || !(antennas.spacing_m > 0.0 && antennas.spacing_m < half_wavelength)
            || !(antennas.direct_m > 0.0 && antennas.direct_m < antennas.max_path_m)
            || frequencies[0] <= 0.0
        {
            return None;
        }

        // a large gap can hide more than half a turn of phase
        for pair in frequencies.windows(2) {
            let gap = pair[1] - pair[0];
            if gap <= 0.0 || gap * antennas.max_path_m >= C / 2.0 {
                return None;
            }
        }

        Some(Self {
            antennas,
            centre_hz,
            frequencies,
        })
    }

    /// try three raw frames first, then use more history if the signal is noisy
    pub(crate) fn estimate(
        &self,
        session: &SignalSession,
        current: &SignalFrame,
    ) -> Option<ReflectionObservation> {
        let frames: Vec<_> = std::iter::once(current)
            .chain(session.inputs().frames().iter().rev())
            .take(WINDOW)
            .collect();

        let recent = frames.get(..3)?;
        if !regular(recent) {
            return None;
        }

        let tones = self.available_tones(recent)?;
        if let Some(path) = self.short_fit([frames[2], frames[1], current], &tones) {
            return Some(path);
        }

        if frames.len() < WINDOW || !regular(&frames) {
            return None;
        }

        let tones = self.available_tones(&frames)?;
        let phases = fit_doppler(&frames, self.frequencies.len(), &tones)?;
        self.observation(&tones, &phases, 0.2)
    }

    /// Keep the original indices of tones present on both chains throughout the fit.
    fn available_tones(&self, frames: &[&SignalFrame]) -> Option<Vec<usize>> {
        let count = self.frequencies.len();
        let tones: Vec<_> = (0..count)
            .filter(|&k| {
                frames.iter().all(|frame| {
                    [k, count + k]
                        .into_iter()
                        .all(|i| frame.amplitudes()[i].is_some() && frame.phases()[i].is_some())
                })
            })
            .collect();

        // Skipping a tone can hide half a turn even on a valid session layout.
        if tones.len() < 3
            || tones.windows(2).any(|pair| {
                let gap = self.frequencies[pair[1]] - self.frequencies[pair[0]];
                gap * self.antennas.max_path_m >= C / 2.0
            })
        {
            return None;
        }
        Some(tones)
    }

    /// Check both antennas see the same movement across the available subcarriers.
    fn short_fit(
        &self,
        frames: [&SignalFrame; 3],
        tones: &[usize],
    ) -> Option<ReflectionObservation> {
        let mut phases = Vec::with_capacity(tones.len());
        let mut first_step = None;

        for &k in tones {
            // TX 0 comes first in the tensor, with all RX 0 tones followed by RX 1
            let (phase0, step0) = moving_phase(frames, k)?;
            let (phase1, step1) = moving_phase(frames, self.frequencies.len() + k)?;

            // compare the phase changes at a common frequency
            let scaled = step0 * self.centre_hz / self.frequencies[k];
            let reference = *first_step.get_or_insert(scaled);
            if (step1 - step0).abs() > 0.05 || (scaled - reference).abs() > 0.05 {
                return None;
            }

            phases.push([phase0, phase1]);
        }

        self.observation(tones, &phases, 0.05)
    }

    /// compare the antennas for bearing and the subcarriers for path length
    fn observation(
        &self,
        tones: &[usize],
        phases: &[[f64; 2]],
        tolerance: f64,
    ) -> Option<ReflectionObservation> {
        let antennas = self.antennas;
        let mut points = Vec::new();
        let mut phase = 0.0;

        for (&k, &[a, b]) in tones.iter().zip(phases) {
            let frequency = self.frequencies[k];
            let difference = wrap(b - a);
            let cosine = difference * C / (TAU * frequency * antennas.spacing_m);

            // unwrap the phase halfway between the two antennas
            phase += wrap(a + difference / 2.0 - phase);
            points.push((frequency - self.centre_hz, phase, cosine));
        }

        let (slope, cosine) = fit_path(&points, tolerance)?;
        // The slope measures travel in 3D. Only the conversion from the
        // baseline projection to a floor-plan bearing assumes zero elevation.
        let path_length_m = -slope * C / TAU + antennas.spacing_m * cosine / 2.0;
        if !(path_length_m > antennas.direct_m && path_length_m <= antennas.max_path_m) {
            return None;
        }

        // choose the angle facing the room and rotate it into the floor plan
        let angle = match antennas.side {
            Side::Left => cosine.acos(),
            Side::Right => -cosine.acos(),
        };

        Some(ReflectionObservation {
            tx: 0,
            rxs: [0, 1],
            path_length_m,
            bearing_rad: wrap(antennas.orientation_rad + angle),
        })
    }
}

/// fit a straight line to phase against frequency and average the direction readings
fn fit_path(points: &[(f64, f64, f64)], tolerance: f64) -> Option<(f64, f64)> {
    let n = points.len() as f64;
    let mean_frequency = points.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_phase = points.iter().map(|p| p.1).sum::<f64>() / n;
    let cosine = points.iter().map(|p| p.2).sum::<f64>() / n;

    let mut numerator = 0.0;
    let mut denominator = 0.0;
    for &(frequency, phase, _) in points {
        let offset = frequency - mean_frequency;
        numerator += offset * (phase - mean_phase);
        denominator += offset * offset;
    }

    // skip the frame if the subcarriers disagree on distance or direction
    let slope = numerator / denominator;
    for &(frequency, phase, direction) in points {
        let expected = mean_phase + slope * (frequency - mean_frequency);
        if (phase - expected).abs() > tolerance || (direction - cosine).abs() > tolerance {
            return None;
        }
    }

    (cosine.abs() < 1.0).then_some((slope, cosine))
}

/// Integer nanosecond timestamps can round a regular period up or down.
/// Compare the whole window so successive one-nanosecond changes cannot drift.
fn regular(frames: &[&SignalFrame]) -> bool {
    let mut shortest = u64::MAX;
    let mut longest = 0;
    for pair in frames.windows(2) {
        let Some(dt) = pair[0]
            .captured_at_ns()
            .checked_sub(pair[1].captured_at_ns())
        else {
            return false;
        };
        shortest = shortest.min(dt);
        longest = longest.max(dt);
    }
    shortest > 0 && longest.abs_diff(shortest) <= 1
}

/// rebuild a complex sample from the raw amplitude and phase
fn sample(frame: &SignalFrame, index: usize) -> Option<Iq> {
    let amplitude = frame.amplitudes()[index]?;
    let (sin, cos) = frame.phases()[index]?.sin_cos();

    Some((amplitude * cos, amplitude * sin))
}

/// keeps the angle between -pi and pi
fn wrap(angle: f64) -> f64 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// gets the phase of the moving reflection and how much it changed in one step
fn moving_phase(frames: [&SignalFrame; 3], index: usize) -> Option<(f64, f64)> {
    let a = sample(frames[0], index)?;
    let b = sample(frames[1], index)?;
    let c = sample(frames[2], index)?;

    // subtract consecutive samples so reflections from stationary objects cancel out
    let first = (b.0 - a.0, b.1 - a.1);
    let last = (c.0 - b.0, c.1 - b.1);
    let phase = last.1.atan2(last.0);
    let step = wrap(phase - first.1.atan2(first.0));

    // the two changes should be similar in size
    // a turn close to zero or half a turn makes the direction hard to tell
    let ratio = last.0.hypot(last.1) / first.0.hypot(first.1);
    if !(0.95..=1.05).contains(&ratio) || !(0.05..PI - 0.05).contains(&step.abs()) {
        return None;
    }

    // undo the phase shift introduced by subtracting the previous sample
    Some((phase - step.sin().atan2(1.0 - step.cos()), step))
}

/// the current frame and the 16 previous frames kept by default
const WINDOW: usize = 17;

/// real and imaginary parts of one CSI sample
type Iq = (f64, f64);

/// squared amplitude of a sample
fn power((i, q): Iq) -> f64 {
    i * i + q * q
}

/// removes the average signal and returns the energy left over
fn centre(values: &mut [Iq]) -> f64 {
    let n = values.len() as f64;
    let mean_i = values.iter().map(|v| v.0).sum::<f64>() / n;
    let mean_q = values.iter().map(|v| v.1).sum::<f64>() / n;

    let mut energy = 0.0;
    for value in values {
        value.0 -= mean_i;
        value.1 -= mean_q;
        energy += power(*value);
    }

    energy
}

/// compare the measured signal with a wave at one possible Doppler frequency
fn project(data: &[Iq], wave: &[Iq]) -> Iq {
    let mut i = 0.0;
    let mut q = 0.0;

    for (&(x, y), &(a, b)) in data.iter().zip(wave) {
        i += x * a + y * b;
        q += y * a - x * b;
    }

    (i, q)
}

/// find the wave that best matches the movement across all subcarriers
fn best_wave(channels: &[[Iq; WINDOW]]) -> [Iq; WINDOW] {
    // try both shortening and lengthening paths
    // skip changes too close to zero or half a turn per frame
    let mut best = 0.;
    let mut basis = [(0., 0.); WINDOW];

    for bin in -63..=63 {
        if i32::abs(bin) < 3 {
            continue;
        }

        let mut candidate = std::array::from_fn(|j| {
            let (sin, cos) = (-TAU * f64::from(bin) * j as f64 / 128.).sin_cos();
            (cos, sin)
        });
        let norm = centre(&mut candidate);

        // compare how much of the movement each wave explains across all samples
        let explained = channels
            .iter()
            .map(|data| power(project(data, &candidate)))
            .sum::<f64>()
            / norm;

        if explained > best {
            best = explained;
            basis = candidate;
        }
    }

    basis
}

/// use the same Doppler frequency for both antennas
fn fit_doppler(frames: &[&SignalFrame], count: usize, tones: &[usize]) -> Option<Vec<[f64; 2]>> {
    let mut channels = Vec::new();
    let mut energies = Vec::new();

    // keep both RX antennas together for each subcarrier
    for &k in tones {
        for index in [k, count + k] {
            let mut data = [(0., 0.); WINDOW];
            for (value, frame) in data.iter_mut().zip(frames) {
                *value = sample(frame, index)?;
            }

            energies.push(centre(&mut data));
            channels.push(data);
        }
    }

    let wave = best_wave(&channels);
    let norm = wave.iter().copied().map(power).sum::<f64>();
    if norm == 0.0 {
        return None;
    }

    // require a good match on each antenna as well as across the whole frame
    let mut phases = Vec::new();
    let mut total = 0.0;
    for (channel, &energy) in channels.iter().zip(&energies) {
        let (i, q) = project(channel, &wave);
        let matched = power((i, q)) / norm;
        if matched <= 0.5 * energy {
            return None;
        }

        total += matched;
        phases.push(q.atan2(i));
    }

    if total <= 0.8 * energies.iter().sum::<f64>() {
        return None;
    }

    Some(phases.as_chunks::<2>().0.to_vec())
}
