use cc_sim::{Scene, SignalError, SyntheticSignal};

const SOLO: &str = include_str!("fixtures/valid.toml");
const EMPTY: &str = "duration_ms = 1000\noccupants = []";
const SECOND_OCCUPANT: &str = r#"
[[occupants]]
id = 2
keyframes = [
    { time_ms = 0, x_m = 2.0, y_m = 0.5, height_m = 1.5 },
    { time_ms = 1000, x_m = 2.0, y_m = 0.5, height_m = 1.5 },
]
"#;

fn coefficients(model: &SyntheticSignal, scene: &Scene, time_ns: u64) -> Vec<(f64, f64)> {
    let tensor = model.coefficients_at(scene, time_ns).unwrap();
    let layout = &model.session().layout;
    tensor.validate_for(layout).unwrap();
    (0..layout.subcarrier_indices.len())
        .map(|index| {
            let value = tensor.get(layout, 0, 0, index).unwrap().as_ref().unwrap();
            (value.real, value.imaginary)
        })
        .collect()
}

#[test]
fn produces_finite_coefficients_for_the_fixed_layout() {
    let model = SyntheticSignal::new(0);
    let session = model.session();
    assert_eq!((session.layout.tx_count, session.layout.rx_count), (1, 1));
    assert_eq!(
        session.layout.subcarrier_indices,
        [-48, -32, -16, -1, 1, 16, 32, 48]
    );
    let scene = Scene::from_toml(SOLO).unwrap();
    let values = coefficients(&model, &scene, scene.duration_ns());
    assert!(
        values
            .iter()
            .all(|(re, im)| re.is_finite() && im.is_finite())
    );
    assert_ne!(values.first(), values.last());
    assert!(matches!(
        model.coefficients_at(&scene, scene.duration_ns() + 1),
        Err(SignalError::OutsideScene {
            time_ns: 1_000_000_001,
            duration_ns: 1_000_000_000
        })
    ));
}

#[test]
fn noise_depends_on_seed_and_time_and_repeats_bit_for_bit() {
    let scene = Scene::from_toml(EMPTY).unwrap();
    let model = SyntheticSignal::new(0);
    let bits = |model: &SyntheticSignal, time_ns| {
        coefficients(model, &scene, time_ns)
            .into_iter()
            .map(|(re, im)| (re.to_bits(), im.to_bits()))
            .collect::<Vec<_>>()
    };
    let initial = bits(&model, 0);
    assert_ne!(initial, bits(&model, 250_000_000));
    assert_eq!(initial, bits(&model, 0));
    assert_eq!(initial, bits(&SyntheticSignal::new(0), 0));
    assert_ne!(initial, bits(&SyntheticSignal::new(1), 0));
}

#[test]
fn position_and_height_each_change_the_signal_with_noise_held_fixed() {
    let model = SyntheticSignal::new(42);
    let original = Scene::from_toml(SOLO).unwrap();
    let moved = Scene::from_toml(&SOLO.replace("x_m = 0.5", "x_m = 1.0")).unwrap();
    let lowered = Scene::from_toml(&SOLO.replace("height_m = 1.7", "height_m = 1.0")).unwrap();
    let baseline = coefficients(&model, &original, 0);
    for changed in [&moved, &lowered] {
        let altered = coefficients(&model, changed, 0);
        assert!(
            baseline
                .iter()
                .zip(altered)
                .any(|(&(re, im), (other_re, other_im))| {
                    (re - other_re).hypot(im - other_im) > 1e-3
                })
        );
    }
}

#[test]
fn combines_two_occupants_additively() {
    let model = SyntheticSignal::new(42);
    let empty = Scene::from_toml(EMPTY).unwrap();
    let first = Scene::from_toml(SOLO).unwrap();
    let second = Scene::from_toml(&format!("duration_ms = 1000\n{SECOND_OCCUPANT}")).unwrap();
    let both = Scene::from_toml(&format!("{SOLO}\n{SECOND_OCCUPANT}")).unwrap();
    let time_ns = 500_000_000;
    let baseline = coefficients(&model, &empty, time_ns);
    let first = coefficients(&model, &first, time_ns);
    let second = coefficients(&model, &second, time_ns);
    let both = coefficients(&model, &both, time_ns);
    for index in 0..baseline.len() {
        let (base_re, base_im) = baseline[index];
        let (first_re, first_im) = first[index];
        let (second_re, second_im) = second[index];
        let (both_re, both_im) = both[index];
        assert!((both_re - (first_re + second_re - base_re)).abs() < 1e-12);
        assert!((both_im - (first_im + second_im - base_im)).abs() < 1e-12);
    }
}
