use cc_sim::{Scene, SyntheticSignal};

#[test]
fn disabling_noise_removes_seed_dependence() {
    let scene = Scene::from_toml("duration_ms=1\noccupants=[]").unwrap();
    let sample = |seed, enabled| {
        let model = SyntheticSignal::new(seed).with_noise(enabled);
        let tensor = model.coefficients_at(&scene, 0).unwrap();
        let layout = &model.session().layout;
        (0..layout.subcarrier_indices.len())
            .map(|i| {
                let c = tensor.get(layout, 0, 0, i).unwrap().as_ref().unwrap();
                (c.real.to_bits(), c.imaginary.to_bits())
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(sample(0, false), sample(42, false));
    assert_ne!(sample(0, true), sample(42, true));
    assert_ne!(sample(0, false), sample(0, true));
}
