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
/// we measure reflections from TX 0 using RX 0 and RX 1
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

        let dt = interval(current, frames.get(1)?)?;
        if dt == 0 || interval(frames[1], frames.get(2)?)? != dt {
            return None;
        }

        let recent = [frames[2], frames[1], current];
        if let Some(path) = self.short_fit(recent) {
            return Some(path);
        }

        if frames.len() < WINDOW || frames.windows(2).any(|w| interval(w[0], w[1]) != Some(dt)) {
            return None;
        }

        let phases = fit_doppler(&frames, self.frequencies.len())?;
        self.observation(&phases, 0.2)
    }

    /// check both antennas see the same movement across all subcarriers
    fn short_fit(&self, frames: [&SignalFrame; 3]) -> Option<ReflectionObservation> {
        let tones = self.frequencies.len();
        let mut phases = Vec::with_capacity(tones);
        let mut first_step = None;

        for (k, &frequency) in self.frequencies.iter().enumerate() {
            // TX 0 comes first in the tensor, with all RX 0 tones followed by RX 1
            let (phase0, step0) = moving_phase(frames, k)?;
            let (phase1, step1) = moving_phase(frames, tones + k)?;

            // compare the phase changes at a common frequency
            let scaled = step0 * self.centre_hz / frequency;
            let reference = *first_step.get_or_insert(scaled);
            if (step1 - step0).abs() > 0.05 || (scaled - reference).abs() > 0.05 {
                return None;
            }

            phases.push([phase0, phase1]);
        }

        self.observation(&phases, 0.05)
    }

    /// compare the antennas for bearing and the subcarriers for path length
    fn observation(&self, phases: &[[f64; 2]], tolerance: f64) -> Option<ReflectionObservation> {
        let antennas = self.antennas;
        let mut points = Vec::new();
        let mut phase = 0.0;

        for (&frequency, &[a, b]) in self.frequencies.iter().zip(phases) {
            let difference = wrap(b - a);
            let cosine = difference * C / (TAU * frequency * antennas.spacing_m);

            // unwrap the phase halfway between the two antennas
            phase += wrap(a + difference / 2.0 - phase);
            points.push((frequency - self.centre_hz, phase, cosine));
        }

        let (slope, cosine) = fit_path(&points, tolerance)?;
        let path_length_m = -slope * C / TAU + antennas.spacing_m * cosine / 2.0;
        if !(path_length_m > antennas.direct_m && path_length_m <= antennas.max_path_m) {
            return None;
        }

        // choose the angle facing the room and rotate it into the floor plan
        let angle = match antennas.side {
            Side::Left => cosine.acos(),
            Side::Right => -cosine.acos(),
        };
