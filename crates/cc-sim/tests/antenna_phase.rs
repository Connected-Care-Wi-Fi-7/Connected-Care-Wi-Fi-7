//! Phase difference between two phase-coherent receive antennas (#85).

use std::f64::consts::{PI, TAU};

use cc_sim::{Channel, Sampling, Scene, SyntheticSignal};

const SPEED_OF_LIGHT: f64 = 299_792_458.0;
const EMPTY: &str = "duration_ms = 1\noccupants = []";
const STANDING: &str = r#"
duration_ms = 1
[[occupants]]
id = 1
keyframes = [
    { time_ms = 0, x_m = 2.0, y_m = 2.5, height_m = 1.8 },
    { time_ms = 1, x_m = 2.0, y_m = 2.5, height_m = 1.8 },
]
"#;

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn wrap(angle: f64) -> f64 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// Phase of `chain1 * conj(chain0)` for every tone.
fn phase_differences(model: &SyntheticSignal, scene: &Scene) -> Vec<f64> {
    chains(model, scene)
        .into_iter()
        .map(|[h0, h1]| (h1.1 * h0.0 - h1.0 * h0.1).atan2(h1.0 * h0.0 + h1.1 * h0.1))
        .collect()
}

/// Per-tone `[chain0, chain1]` coefficients as (real, imaginary).
fn chains(model: &SyntheticSignal, scene: &Scene) -> Vec<[(f64, f64); 2]> {
    let tensor = model.coefficients_at(scene, 0).unwrap();
    let layout = &model.session().layout;
    let value = |rx, tone| {
        let c = tensor.get(layout, 0, rx, tone).unwrap().as_ref().unwrap();
        (c.real, c.imaginary)
    };
    (0..layout.subcarrier_indices.len())
        .map(|tone| [value(0, tone), value(1, tone)])
        .collect()
}

fn frequencies(model: &SyntheticSignal) -> Vec<f64> {
    let session = model.session();
    session
        .layout
        .subcarrier_indices
        .iter()
        .map(|&tone| {
            session.center_frequency_hz as f64
                + f64::from(tone) * f64::from(session.subcarrier_spacing_hz)
        })
        .collect()
}

fn model(router: [f64; 3], antennas: [[f64; 3]; 2]) -> SyntheticSignal {
    SyntheticSignal::new(0)
        .with_noise(false)
        .with_link(router, antennas[0], false)
        .with_antennas(antennas[0], &antennas[1..])
        .with_channel(Channel::new(5_955_000_000, 160, Sampling::Uniform { step: 64 }).unwrap())
}

#[test]
fn direct_path_phase_difference_matches_antenna_geometry() {
    let router = [0., 0., 1.];
    let antennas = [[4., 0., 1.], [4., 0.025, 1.]];
    let model = model(router, antennas);
    let excess = distance(router, antennas[1]) - distance(router, antennas[0]);
    let measured = phase_differences(&model, &Scene::from_toml(EMPTY).unwrap());
    for (frequency, measured) in frequencies(&model).into_iter().zip(measured) {
        let expected = -TAU * frequency * excess / SPEED_OF_LIGHT;
        assert!(wrap(measured - expected).abs() < 1e-9, "{frequency} Hz");
    }
}

#[test]
fn reflected_path_phase_difference_matches_each_antenna_position() {
    let router = [0., 0., 1.];
    let antennas = [[4., 0., 1.], [4., 0.025, 1.]];
    let model = model(router, antennas);
    let empty = chains(&model, &Scene::from_toml(EMPTY).unwrap());
    let occupied = chains(&model, &Scene::from_toml(STANDING).unwrap());
    let reflector = [2., 2.5, 0.9];
    let leg = |antenna| distance(router, reflector) + distance(reflector, antenna);
    let excess = leg(antennas[1]) - leg(antennas[0]);
    for ((frequency, empty), occupied) in frequencies(&model).into_iter().zip(empty).zip(occupied) {
        let [r0, r1] =
            [0, 1].map(|rx| (occupied[rx].0 - empty[rx].0, occupied[rx].1 - empty[rx].1));
        let measured = (r1.1 * r0.0 - r1.0 * r0.1).atan2(r1.0 * r0.0 + r1.1 * r0.1);
        let expected = -TAU * frequency * excess / SPEED_OF_LIGHT;
        assert!(wrap(measured - expected).abs() < 1e-9, "{frequency} Hz");
    }
}

#[test]
fn far_field_phase_difference_follows_arrival_angle() {
    let spacing = 0.025;
    let antennas = [[0., 0., 1.], [spacing, 0., 1.]];
    for degrees in [0., 30., 60., 90., 135.] {
        let angle = f64::to_radians(degrees);
        let far = 1.0e6;
        let router = [far * angle.cos(), far * angle.sin(), 1.];
        let model = model(router, antennas);
        let measured = phase_differences(&model, &Scene::from_toml(EMPTY).unwrap());
        for (frequency, measured) in frequencies(&model).into_iter().zip(measured) {
            let expected = TAU * frequency * spacing * angle.cos() / SPEED_OF_LIGHT;
            assert!(wrap(measured - expected).abs() < 1e-6, "{degrees} degrees");
        }
    }
}
