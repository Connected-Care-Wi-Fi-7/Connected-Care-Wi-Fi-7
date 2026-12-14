use cc_core::{OccupancyState, PluginConfig};
use cc_mapping::{SpaceConfig, VoxelGrid, VoxelGridError};
use cc_pipeline::{
    FakeOptions, GroundTruthError, PipelineOutput, SpawnGroundTruthError, ground_truth_occupancy,
    spawn_ground_truth,
};
use cc_sim::{Scene, SimulatedSource};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn example_scene(name: &str) -> Scene {
    Scene::load(format!("{ROOT}/crates/cc-sim/scenes/{name}.toml")).unwrap()
}

fn example_space() -> SpaceConfig {
    SpaceConfig::load(format!("{ROOT}/config/space.example.toml")).unwrap()
}

#[test]
fn viewer_can_prepare_the_same_bounded_stages_before_starting_its_clock() {
    let config = PluginConfig::load(format!("{ROOT}/config/plugins.example.toml")).unwrap();
    let source = SimulatedSource::new(example_scene("two-occupants"), 30, 42)
        .unwrap()
        .with_frame_limit(Some(1));
    let (stages, options) = cc_pipeline::factory::build_ground_truth_stages(
        &config,
        &FakeOptions::default(),
        source,
        &example_space(),
    )
    .unwrap();
    assert_eq!(options.channel_capacity, 2);
    let (worker, rx) = cc_pipeline::spawn(stages, options).unwrap();
    let PipelineOutput::Frame { occupancy, .. } = rx.recv().unwrap() else {
        panic!("expected a frame")
    };
    assert_eq!(occupancy.centroids.len(), 2);
    assert_eq!(worker.join().unwrap().frames, 1);
}

#[test]
fn marks_only_the_scripted_columns() {
    let scene = example_scene("two-occupants");
    let grid = VoxelGrid::new(&example_space()).unwrap();
    let frame = ground_truth_occupancy(&scene, &grid, 0).unwrap();

    let occupied: Vec<_> = (0..4)
        .map(|z| [1, 2, z])
        .chain((0..3).map(|z| [7, 7, z]))
        .map(|voxel| grid.cell_index(voxel).unwrap())
        .collect();
    // Independently pin the x-fastest storage order in the 10 × 8 grid.
    assert_eq!(grid.cell_index([1, 2, 1]).unwrap(), 101);
    for (index, cell) in frame.grid.cells.iter().enumerate() {
        let expected = if occupied.contains(&index) {
            OccupancyState::Occupied
        } else {
            OccupancyState::Empty
        };
        assert_eq!(
            std::mem::discriminant(cell),
            std::mem::discriminant(&expected)
        );
    }
}

#[test]
fn an_empty_scene_has_no_centroids_and_only_empty_cells() {
    let scene = Scene::from_toml("duration_ms = 1\noccupants = []").unwrap();
    let grid = VoxelGrid::new(&example_space()).unwrap();
    let frame = ground_truth_occupancy(&scene, &grid, 123).unwrap();

    assert_eq!(frame.timestamp, 123);
    assert!(frame.centroids.is_empty());
    assert!(
        frame
            .grid
            .cells
            .iter()
            .all(|cell| matches!(cell, OccupancyState::Empty))
    );
    assert!(matches!(
        ground_truth_occupancy(&scene, &grid, 1_000_001),
        Err(GroundTruthError::OutsideScene {
            timestamp_ns: 1_000_001
        })
    ));
}

#[test]
fn rejects_a_pose_that_does_not_fit_in_the_grid() {
    let mut space = example_space();
    space.height = 1.0;
    space.access_points.clear();
    let grid = VoxelGrid::new(&space).unwrap();

    assert!(matches!(
        ground_truth_occupancy(&example_scene("walk"), &grid, 0),
        Err(GroundTruthError::OutsideGrid {
            id: 1,
            timestamp_ns: 0,
            ..
        })
    ));
}

#[test]
fn rejects_grids_that_exceed_the_queue_budget_before_startup() {
    let config = PluginConfig::load(format!("{ROOT}/config/plugins.example.toml")).unwrap();
    let mut oversized = example_space();
    oversized.width = 320.0;
    oversized.depth = 320.0;
    oversized.voxel_size = 0.25;
    let mut stricter_limit = example_space();
    stricter_limit.max_grid_bytes = 16;

    for (space, limit_bytes) in [(oversized, 64 * 1024 * 1024 / 11), (stricter_limit, 16)] {
        let source = SimulatedSource::new(example_scene("walk"), 4, 42).unwrap();
        let result = spawn_ground_truth(&config, &FakeOptions::default(), source, &space);
        assert!(matches!(
            result,
            Err(SpawnGroundTruthError::Grid(VoxelGridError::MemoryLimitExceeded {
                required_bytes,
                limit_bytes: actual,
            })) if required_bytes > limit_bytes && actual == limit_bytes
        ));
    }
}

#[test]
fn rejects_spaces_that_exclude_the_floor_before_startup() {
    let config = PluginConfig::load(format!("{ROOT}/config/plugins.example.toml")).unwrap();
    let mut space = example_space();
    space.access_points.clear();
    for origin_z in [1.0, -space.height] {
        space.origin[2] = origin_z;
        space.validate().unwrap();
        let scene = Scene::from_toml("duration_ms = 1\noccupants = []").unwrap();
        let source = SimulatedSource::new(scene, 4, 42).unwrap();
        let result = spawn_ground_truth(&config, &FakeOptions::default(), source, &space);
        assert!(matches!(
            result,
            Err(SpawnGroundTruthError::FloorOutsideSpace {
                origin_z: actual_origin,
                ceiling,
            }) if actual_origin == origin_z && ceiling == origin_z + space.height
        ));
    }
}

#[test]
fn produces_the_scripted_centroids_and_tracks_at_simulator_capture_times() {
    let config = PluginConfig::load(format!("{ROOT}/config/plugins.example.toml")).unwrap();
    let cases: [(&str, u64, &[[f64; 3]]); 4] = [
        ("walk", 1_000_000_000, &[[1.5, 1.0, 0.875]]),
        ("sit", 2_000_000_000, &[[2.0, 1.5, 0.5]]),
        ("fall", 1_250_000_000, &[[2.5, 1.5, 0.125]]),
        (
            "two-occupants",
            1_000_000_000,
            &[[1.5, 1.0, 0.875], [3.5, 3.5, 0.75]],
        ),
    ];

    for (name, check_at, expected) in cases {
        let scene = example_scene(name);
        let truth = example_scene(name);
        let frame_count = scene.duration_ns() / 250_000_000;
        let source = SimulatedSource::new(scene, 4, 42).unwrap();
        let (running, outputs) =
            spawn_ground_truth(&config, &FakeOptions::default(), source, &example_space()).unwrap();

        let mut checked_pose = false;
        for output in outputs {
            let PipelineOutput::Frame {
                seq,
                occupancy,
                tracks,
                ..
            } = output
            else {
                continue;
            };
            assert_eq!(occupancy.timestamp, seq * 250_000_000, "{name}");
            let actual: Vec<_> = occupancy
                .centroids
                .iter()
                .map(|point| [point.x, point.y, point.z.unwrap()])
                .collect();
            let scripted: Vec<_> = truth
                .sample_at_ns(occupancy.timestamp)
                .unwrap()
                .map(|pose| (pose.id, [pose.x_m, pose.y_m, pose.height_m / 2.0]))
                .collect();
            assert_eq!(tracks.len(), scripted.len(), "{name}");
            assert_eq!(actual.len(), scripted.len(), "{name}");
            for ((track, centroid), (id, position)) in tracks.iter().zip(&actual).zip(scripted) {
                assert_eq!(track.id, id, "{name}");
                assert_eq!(track.timestamp, occupancy.timestamp, "{name}");
                assert_eq!(
                    [
                        track.position.x,
                        track.position.y,
                        track.position.z.unwrap()
                    ],
                    position,
                    "{name}"
                );
                assert_eq!(*centroid, position, "{name}");
            }
            if occupancy.timestamp == check_at {
                assert_eq!(actual, expected, "{name}");
                checked_pose = true;
            }
        }
        assert!(checked_pose, "{name}");
        assert_eq!(running.join().unwrap().frames, frame_count, "{name}");
    }
}
