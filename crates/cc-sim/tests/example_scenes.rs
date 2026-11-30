use std::path::Path;

use cc_core::{CsiPoll, CsiSource};
use cc_sim::{OccupantSample, Scene, SimulatedSource};

fn load_scene(file: &str) -> Scene {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scenes")
        .join(file);
    Scene::load(path).unwrap()
}

fn single_pose_at(scene: &Scene, time_ns: u64) -> OccupantSample {
    let mut samples = scene.sample_at_ns(time_ns).unwrap();
    let pose = samples.next().unwrap();
    assert!(samples.next().is_none());
    pose
}

#[test]
fn walk_changes_horizontal_direction_at_standing_height() {
    let scene = load_scene("walk.toml");
    for (time_ns, position) in [
        (0, (0.5, 1.0)),
        (1_500_000_000, (2.0, 1.0)),
        (3_500_000_000, (3.5, 1.5)),
        (scene.duration_ns(), (3.5, 2.0)),
    ] {
        let pose = single_pose_at(&scene, time_ns);
        assert_eq!((pose.x_m, pose.y_m), position);
        assert_eq!(pose.height_m, 1.75);
    }
}

#[test]
fn sit_lowers_gradually_and_holds_seated_height() {
    let scene = load_scene("sit.toml");
    for (time_ns, height_m) in [
        (1_000_000_000, 1.75),
        (1_500_000_000, 1.375),
        (2_000_000_000, 1.0),
        (scene.duration_ns(), 1.0),
    ] {
        let pose = single_pose_at(&scene, time_ns);
        assert_eq!((pose.x_m, pose.y_m, pose.height_m), (2.0, 1.5, height_m));
    }
}

#[test]
fn fall_reaches_a_lower_height_in_a_quarter_second() {
    let scene = load_scene("fall.toml");
    for (time_ns, x_m, height_m) in [
        (1_000_000_000, 2.0, 1.75),
        (1_125_000_000, 2.25, 1.0),
        (1_250_000_000, 2.5, 0.25),
        (scene.duration_ns(), 2.5, 0.25),
    ] {
        let pose = single_pose_at(&scene, time_ns);
        assert_eq!((pose.x_m, pose.y_m, pose.height_m), (x_m, 1.5, height_m));
    }
}

#[test]
fn two_occupants_move_simultaneously_along_distinct_paths() {
    let scene = load_scene("two-occupants.toml");
    let at = |time_ns| {
        scene
            .sample_at_ns(time_ns)
            .unwrap()
            .map(|pose| (pose.id, pose.x_m, pose.y_m, pose.height_m))
            .collect::<Vec<_>>()
    };
    assert_eq!(at(1_000_000_000), [(1, 1.5, 1.0, 1.75), (2, 3.5, 3.5, 1.5)]);
    assert_eq!(at(2_000_000_000), [(1, 2.5, 1.0, 1.75), (2, 3.5, 3.0, 1.5)]);
    assert_eq!(
        at(scene.duration_ns()),
        [(1, 4.5, 1.0, 1.75), (2, 3.5, 2.0, 1.5)]
    );
}

#[derive(Debug, PartialEq, Eq)]
struct FrameSnapshot {
    timestamp_ns: u64,
    coefficient_bits: Vec<(u64, u64)>,
}

fn read_stream(file: &str, source: &mut dyn CsiSource, frame_count: usize) -> Vec<FrameSnapshot> {
    let layout = source.session().layout.clone();
    let mut snapshots = Vec::with_capacity(frame_count);
    for index in 0..frame_count {
        let CsiPoll::Frame(frame) = source.poll_frame().unwrap() else {
            panic!("{file}: expected CSI frame {index}");
        };
        assert!(
            frame.csi.validate_for(&layout).is_ok(),
            "{file}: invalid layout at frame {index}"
        );

        let mut coefficient_bits = Vec::new();
        for tx in 0..layout.tx_count {
            for rx in 0..layout.rx_count {
                for tone in 0..layout.subcarrier_indices.len() {
                    let coefficient = frame
                        .csi
                        .get(&layout, tx, rx, tone)
                        .unwrap()
                        .as_ref()
                        .unwrap();
                    assert!(
                        coefficient.real.is_finite() && coefficient.imaginary.is_finite(),
                        "{file}: non-finite coefficient at frame {index}, [{tx}, {rx}, {tone}]"
                    );
                    coefficient_bits
                        .push((coefficient.real.to_bits(), coefficient.imaginary.to_bits()));
                }
            }
        }
        snapshots.push(FrameSnapshot {
            timestamp_ns: frame.captured_at_ns,
            coefficient_bits,
        });
    }
    assert!(
        matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream),
        "{file}: expected end after {frame_count} frames"
    );
    snapshots
}

#[test]
fn fixed_seed_reproduces_every_frame_for_all_example_scenes() {
    const FRAME_RATE_HZ: u64 = 30;
    const SEED: u64 = 42;

    for (file, frame_count) in [
        ("walk.toml", 120),
        ("sit.toml", 90),
        ("fall.toml", 90),
        ("two-occupants.toml", 120),
    ] {
        let mut first = SimulatedSource::new(load_scene(file), FRAME_RATE_HZ, SEED).unwrap();
        let mut second = SimulatedSource::new(load_scene(file), FRAME_RATE_HZ, SEED).unwrap();
        let first_stream = read_stream(file, &mut first, frame_count);
        let second_stream = read_stream(file, &mut second, frame_count);
        for (index, (expected, actual)) in first_stream.iter().zip(&second_stream).enumerate() {
            assert_eq!(actual, expected, "{file}: stream mismatch at frame {index}");
        }
    }
}
