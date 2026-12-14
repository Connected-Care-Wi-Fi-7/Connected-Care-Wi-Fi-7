#![forbid(unsafe_code)]

use anyhow::Context;
use cc_core::{CsiFrame, CsiLayout, CsiSession, CsiTensor, ProcessedFrame, ProcessedSample};
use cc_dsp::{Antennas, Pipeline, PipelineError, SessionConfig, Side, Stage};
use cc_sim::{Scene, SyntheticSignal};
use std::collections::VecDeque;

const WALK: &str = include_str!("../../cc-sim/scenes/walk.toml");
const EMPTY: &str = "duration_ms = 4000\noccupants = []";

/// sample the walk 200 times per second
const STEP_NS: u64 = 5_000_000;

/// cc-sim gives us one antenna path at a time
/// keep the four paths in TX, RX order for one 2 x 2 frame
struct Radio {
    /// one session for all four antenna combinations
    session: CsiSession,
    /// spacing and orientation of the antennas on the receiving NIC
    antennas: Antennas,
    paths: [SyntheticSignal; 4],
}

impl Radio {
    /// put the antennas 2 cm apart at the height of the walker's midpoint
    fn new(noisy: bool, side: Side) -> Self {
        let tx0 = [3., 0., 0.875];
        let tx1 = [3.02, 0., 0.875];
        let rx0 = [0., 0., 0.875];

        // rotate the receiving NIC to check both mounting directions
        let (rx1, orientation_rad) = match side {
            Side::Left => ([0.02, 0., 0.875], 0.),
            Side::Right => ([0., 0.02, 0.875], std::f64::consts::FRAC_PI_2),
        };

        let antennas = Antennas {
            spacing_m: 0.02,
            orientation_rad,
            side,
            direct_m: 3.,
            max_path_m: 12.,
        };

        let paths = [
            (42, tx0, rx0),
            (43, tx0, rx1),
            (44, tx1, rx0),
            (45, tx1, rx1),
        ]
        .map(|(seed, tx, rx)| {
            SyntheticSignal::new(seed)
                .with_noise(noisy)
                .with_link(tx, rx, true)
        });

        let mut session = paths[0].session().clone();
        session.layout.tx_count = 2;
        session.layout.rx_count = 2;

        Self {
            session,
            antennas,
            paths,
        }
    }

    /// sample every antenna combination at the same instant
    fn frame_at(&self, scene: &Scene, t: u64) -> anyhow::Result<CsiFrame> {
        let mut samples = Vec::new();

        for path in &self.paths {
            let layout = &path.session().layout;
            let csi = path.coefficients_at(scene, t)?;

            for k in 0..layout.subcarrier_indices.len() {
                let sample = csi
                    .get(layout, 0, 0, k)
                    .context("missing simulator subcarrier")?;
                samples.push(sample.clone());
            }
        }

        let csi = CsiTensor::new(&self.session.layout, samples).map_err(anyhow::Error::msg)?;
        Ok(CsiFrame {
            captured_at_ns: t,
            csi,
        })
    }
}

/// use one transmitter and one receiver for the whole scene
fn pipeline(radio: &Radio) -> Pipeline {
    Pipeline::with_antennas(&radio.session, SessionConfig::default(), radio.antennas).unwrap()
}

/// the simulated walk supplies every subcarrier for all four antenna combinations
fn sample<'a>(
    frame: &'a ProcessedFrame,
    layout: &CsiLayout,
    tx: usize,
    rx: usize,
    k: usize,
) -> &'a ProcessedSample {
    frame
        .signals
        .get(layout, tx, rx, k)
        .unwrap()
        .as_ref()
        .unwrap()
}

/// check each antenna combination and subcarrier against its own history
fn check_motion(radio: &Radio, frame: &ProcessedFrame, history: &VecDeque<ProcessedFrame>) -> f64 {
    let layout = &radio.session.layout;
    let mut energy = 0.;
    let mut count = 0;

    for (tx, rx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        for k in 0..layout.subcarrier_indices.len() {
            let current = sample(frame, layout, tx, rx, k);
            energy += current.dynamic_amplitude.powi(2);
            count += 1;

            let values: Vec<_> = history
                .iter()
                .map(|past| sample(past, layout, tx, rx, k).dynamic_amplitude)
                .chain([current.dynamic_amplitude])
                .collect();

            check_variance(&values, current.variance);
        }
    }

    let measured = frame.motion_energy.unwrap();
    assert!((measured - energy / f64::from(count)).abs() < 1e-12);
    measured
}

/// calculate the variance directly to check the running calculation
fn check_variance(values: &[f64], measured: Option<f64>) {
    if values.len() == 1 {
        assert!(measured.is_none());
        return;
    }

    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let expected = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / n;

    assert!((measured.unwrap() - expected).abs() < 1e-12);
}

/// compare the two scenes at 20 frames per second
fn mean_energy(script: &str) -> f64 {
    let scene = Scene::from_toml(script).unwrap();
    let radio = Radio::new(true, Side::Left);
    let mut dsp = Pipeline::new(&radio.session.layout, SessionConfig::default()).unwrap();
    let mut history = VecDeque::new();
    let mut energies = Vec::new();

    for t in (0..scene.duration_ns()).step_by(50_000_000) {
        let frame = dsp.process(radio.frame_at(&scene, t).unwrap()).unwrap();
        assert!(frame.reflections.is_empty());
        energies.push(check_motion(&radio, &frame, &history));

        history.push_back(frame);
        if history.len() > SessionConfig::default().history_length {
            history.pop_front();
        }
    }

    energies.iter().sum::<f64>() / energies.len() as f64
}

/// the first few frames won't have a usable reflection yet
fn measurement(frame: &ProcessedFrame) -> Option<(f64, f64)> {
    let path = frame.reflections.first()?;
    Some((path.path_length_m, path.bearing_rad))
}
