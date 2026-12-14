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

#[test]
fn walking_has_more_motion_than_an_empty_room() {
    let empty = mean_energy(EMPTY);
    let walking = mean_energy(WALK);

    println!("empty={empty:.8} walking={walking:.8}");
    assert!(empty < 0.0001 && walking > 10.0 * empty);
}

/// use the scripted walk to check the distance and direction measured from TX 0 and RX 0
fn check_walk(noisy: bool, side: Side) {
    let scene = Scene::from_toml(WALK).unwrap();
    let radio = Radio::new(noisy, side);
    let mut dsp = pipeline(&radio);

    let captures = scene.duration_ns() / STEP_NS + 1;
    let mut paths = Vec::new();
    let mut angles = Vec::new();

    for n in 0..captures {
        let t = n * STEP_NS;
        let frame = dsp.process(radio.frame_at(&scene, t).unwrap()).unwrap();
        assert_eq!(frame.captured_at_ns, t);
        assert!(frame.reflections.len() <= 1);

        // the first two frames only build up the history
        if n < 2 {
            assert!(frame.reflections.is_empty());
        }

        let Some(path) = frame.reflections.first() else {
            continue;
        };
        assert_eq!((path.tx, path.rxs), (0, [0, 1]));

        // the walker reflects the signal at the same height as the antennas
        let pose = scene.sample_at_ns(t).unwrap().next().unwrap();
        let (x, y) = (pose.x_m, pose.y_m);
        let expected = (x - 3.).hypot(y) + x.hypot(y);
        paths.push((path.path_length_m - expected).abs());

        // take the shorter angle if the bearings are either side of pi
        let delta = path.bearing_rad - y.atan2(x);
        angles.push(delta.sin().atan2(delta.cos()).abs());
    }

    println!(
        "{side:?} noise={noisy} observations={}/{captures}",
        paths.len()
    );
    assert!(paths.len() > 600);
    check_errors("path length (m)", paths, 1., (!noisy).then_some(0.1));
    check_errors("bearing (rad)", angles, 0.1, (!noisy).then_some(0.05));
}

/// check the 90th percentile and the worst error on the noise-free walk
fn check_errors(name: &str, mut errors: Vec<f64>, limit: f64, max: Option<f64>) {
    errors.sort_by(f64::total_cmp);
    let n = errors.len();

    let median = errors[n / 2];
    let p90 = errors[n * 9 / 10];
    let worst = errors[n - 1];

    println!("{name} median={median:.6} p90={p90:.6} max={worst:.6}");
    assert!(p90 < limit);
    if let Some(bound) = max {
        assert!(worst < bound);
    }
}

#[test]
fn walking_path_and_bearing_match_simulator_ground_truth() {
    check_walk(false, Side::Left);
    check_walk(false, Side::Right);
    check_walk(true, Side::Left);
}

#[test]
fn empty_room_has_no_usable_reflection() {
    let scene = Scene::from_toml(EMPTY).unwrap();

    for noisy in [false, true] {
        let radio = Radio::new(noisy, Side::Left);
        let mut dsp = pipeline(&radio);

        for n in 0..50 {
            let frame = radio.frame_at(&scene, n * STEP_NS).unwrap();
            assert!(dsp.process(frame).unwrap().reflections.is_empty());
        }
    }
}

#[test]
fn rejects_ambiguous_spacing_and_tone_gaps() {
    let radio = Radio::new(false, Side::Left);

    // the RX antennas are either in the same place or more than half a wavelength apart
    for spacing in [0., 0.04] {
        let mut antennas = radio.antennas;
        antennas.spacing_m = spacing;

        let result = Pipeline::with_antennas(&radio.session, Default::default(), antennas);
        assert!(matches!(result, Err(PipelineError::InvalidAntennas)));
    }

    // a path this long can hide half a turn between two sampled subcarriers
    let mut antennas = radio.antennas;
    antennas.max_path_m = 150.;

    let result = Pipeline::with_antennas(&radio.session, Default::default(), antennas);
    assert!(matches!(result, Err(PipelineError::InvalidAntennas)));
}

#[test]
fn missing_rx_antenna_and_irregular_timing_interrupt_reflections() {
    let scene = Scene::from_toml(WALK).unwrap();
    let radio = Radio::new(false, Side::Left);
    let mut dsp = pipeline(&radio);

    for n in 0..20 {
        dsp.process(radio.frame_at(&scene, n * STEP_NS).unwrap())
            .unwrap();
    }

    // drop RX antenna 1 for both TX antennas, leaving RX 0 for motion
    let mut capture = radio.frame_at(&scene, 20 * STEP_NS).unwrap();
    let layout = &radio.session.layout;
    let mut samples = Vec::new();

    for tx in 0..2 {
        for k in 0..layout.subcarrier_indices.len() {
            samples.push(capture.csi.get(layout, tx, 0, k).unwrap().clone());
        }
        samples.extend(vec![None; layout.subcarrier_indices.len()]);
    }

    capture.csi = CsiTensor::new(layout, samples).unwrap();
    let out = dsp.process(capture).unwrap();
    assert!(out.reflections.is_empty());
    assert!(out.motion_energy.is_some());

    // three complete frames in a row are enough to measure a reflection again
    for n in 21..=23 {
        let capture = radio.frame_at(&scene, n * STEP_NS).unwrap();
        assert_eq!(dsp.process(capture).unwrap().reflections.is_empty(), n < 23);
    }

    let late = radio.frame_at(&scene, 24 * STEP_NS + 1).unwrap();
    assert!(dsp.process(late).unwrap().reflections.is_empty());
}

#[test]
fn stepping_through_the_pipeline_preserves_features() {
    let scene = Scene::from_toml(WALK).unwrap();
    let radio = Radio::new(true, Side::Left);
    let mut stepped = pipeline(&radio);
    let mut direct = pipeline(&radio);
    let mut saw_reflection = false;

    for n in 0..40 {
        let capture = radio.frame_at(&scene, n * STEP_NS).unwrap();
        let expected = direct.process(capture.clone()).unwrap();
        stepped.start_frame(capture).unwrap();

        // keep the first subcarrier before and after background subtraction
        let mut amplitude = None;
        let mut residual = None;

        while let Some((stage, frame)) = stepped.next_stage().unwrap() {
            match stage {
                Stage::Wavelet => amplitude = frame.amplitudes()[0],
                Stage::Background => residual = frame.amplitudes()[0],
                _ => {}
            }
        }

        let out = stepped.finish().unwrap();
        let layout = &radio.session.layout;
        let reference = sample(&expected, layout, 0, 0, 0);
        let sample = sample(&out, layout, 0, 0, 0);

        assert_eq!(Some(sample.amplitude), amplitude);
        assert_eq!(Some(sample.dynamic_amplitude), residual);
        assert_eq!(sample.variance, reference.variance);
        assert_eq!(out.motion_energy, expected.motion_energy);

        assert_eq!(measurement(&out), measurement(&expected));
        saw_reflection |= !out.reflections.is_empty();
    }

    assert!(saw_reflection);
}

/// the first few frames won't have a usable reflection yet
fn measurement(frame: &ProcessedFrame) -> Option<(f64, f64)> {
    let path = frame.reflections.first()?;
    Some((path.path_length_m, path.bearing_rad))
}
