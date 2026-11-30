use cc_sim::{OccupantSample, Scene};

const TWO_OCCUPANTS: &str = r#"
duration_ms = 1000

[[occupants]]
id = 9
keyframes = [
    { time_ms = 0, x_m = 0.0, y_m = 4.0, height_m = 2.0 },
    { time_ms = 250, x_m = 2.0, y_m = 2.0, height_m = 1.0 },
    { time_ms = 1000, x_m = 5.0, y_m = 2.0, height_m = 1.0 },
]

[[occupants]]
id = 3
keyframes = [
    { time_ms = 0, x_m = 3.0, y_m = 3.0, height_m = 1.5 },
    { time_ms = 1000, x_m = 3.0, y_m = 3.0, height_m = 1.5 },
]
"#;

fn pose(sample: OccupantSample) -> (u64, f64, f64, f64) {
    (sample.id, sample.x_m, sample.y_m, sample.height_m)
}

#[test]
fn interpolates_a_single_occupant_at_midpoint() {
    let scene = Scene::from_toml(include_str!("fixtures/valid.toml")).unwrap();
    let mut samples = scene.sample_at_ns(500_000_000).unwrap();
    let sample = samples.next().unwrap();
    assert_eq!((sample.id, sample.x_m, sample.y_m), (1, 1.0, 1.0));
    assert!((sample.height_m - 1.45).abs() < 1e-12);
    assert!(samples.next().is_none());
}

#[test]
fn returns_exact_poses_at_the_start_keyframe_and_end() {
    let scene = Scene::from_toml(TWO_OCCUPANTS).unwrap();
    assert_eq!(scene.duration_ns(), 1_000_000_000);
    for (time_ns, expected) in [
        (0, (9, 0.0, 4.0, 2.0)),
        (250_000_000, (9, 2.0, 2.0, 1.0)),
        (scene.duration_ns(), (9, 5.0, 2.0, 1.0)),
    ] {
        let mut samples = scene.sample_at_ns(time_ns).unwrap().map(pose);
        assert_eq!(samples.next(), Some(expected));
        assert_eq!(samples.next(), Some((3, 3.0, 3.0, 1.5)));
        assert_eq!(samples.next(), None);
    }
}

#[test]
fn interpolates_each_segment_at_nanosecond_resolution() {
    let scene = Scene::from_toml(TWO_OCCUPANTS).unwrap();
    let mut first_segment = scene.sample_at_ns(125_000_000).unwrap().map(pose);
    assert_eq!(first_segment.next(), Some((9, 1.0, 3.0, 1.5)));
    assert_eq!(first_segment.next(), Some((3, 3.0, 3.0, 1.5)));

    let mut second_segment = scene.sample_at_ns(625_500_000).unwrap().map(pose);
    let (_, x_m, y_m, height_m) = second_segment.next().unwrap();
    assert!((x_m - 3.502).abs() < 1e-12);
    assert_eq!((y_m, height_m), (2.0, 1.0));
}

#[test]
fn distinguishes_empty_scenes_from_out_of_range_times() {
    let scene = Scene::from_toml("duration_ms = 1\noccupants = []").unwrap();
    assert_eq!(scene.sample_at_ns(scene.duration_ns()).unwrap().count(), 0);
    assert!(scene.sample_at_ns(scene.duration_ns() + 1).is_none());
    let occupied = Scene::from_toml(TWO_OCCUPANTS).unwrap();
    assert!(occupied.sample_at_ns(occupied.duration_ns() + 1).is_none());
}

#[test]
fn interpolates_finite_coordinates_whose_difference_would_overflow() {
    let scene = Scene::from_toml(
        r#"
duration_ms = 1
[[occupants]]
id = 1
keyframes = [
    { time_ms = 0, x_m = -1.7e308, y_m = 0.0, height_m = 1.0 },
    { time_ms = 1, x_m = 1.7e308, y_m = 0.0, height_m = 1.0 },
]
"#,
    )
    .unwrap();
    let midpoint = scene.sample_at_ns(500_000).unwrap().next().unwrap();
    assert_eq!(midpoint.x_m, 0.0);
}
