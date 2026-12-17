//! The demo radio layout used by the end-to-end dashboard demo (#104).

use std::path::Path;

use cc_core::{CsiPoll, CsiSource};
use cc_sim::{RadioLayout, Scene, SimulatedSource};

const SCENES: [&str; 5] = [
    "walk.toml",
    "viewer-walk.toml",
    "sit.toml",
    "fall.toml",
    "two-occupants.toml",
];

fn demo_layout() -> RadioLayout {
    RadioLayout::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("layouts/demo-two-antenna.toml"))
        .unwrap()
}

fn load_scene(file: &str) -> Scene {
    Scene::load(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scenes")
            .join(file),
    )
    .unwrap()
}

#[test]
fn antenna_pair_lies_along_the_wall_at_y_zero() {
    let layout = demo_layout();
    let receivers: Vec<_> = layout.antenna_positions().collect();
    assert_eq!(receivers.len(), 1);
    let (id, antennas) = &receivers[0];
    assert_eq!(*id, "rx1");
    assert_eq!(antennas[0], [3.0, 0.0, 1.0]);
    let [x, y, z] = antennas[1];
    assert!((x - 3.02).abs() < 1e-12 && y.abs() < 1e-12 && z == 1.0);
}

#[test]
fn every_example_scene_plays_on_the_demo_layout_in_front_of_the_antennas() {
    let layout = demo_layout();
    for file in SCENES {
        let scene = load_scene(file);
        // The pair faces +y, so the bearing is only unambiguous for y > 0.
        let mut time_ns = 0;
        while time_ns <= scene.duration_ns() {
            for pose in scene.sample_at_ns(time_ns).unwrap() {
                assert!(pose.y_m > 0.0, "{file}: occupant behind the antennas");
            }
            time_ns += 50_000_000;
        }
        let mut streams = SimulatedSource::from_layout(scene, 10, 42, &layout).unwrap();
        let mut source = streams.remove("rx1").unwrap();
        assert_eq!(source.session().layout.rx_count, 2, "{file}");
        let mut frames = 0;
        while let CsiPoll::Frame(frame) = source.poll_frame().unwrap() {
            assert!(frame.csi.validate_for(&source.session().layout).is_ok());
            frames += 1;
        }
        assert!(frames > 0, "{file}: no frames");
    }
}
