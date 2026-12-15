use cc_core::{CsiLayout, CsiTensor, OccupancyState, ProcessedFrame, ReflectionObservation};
use cc_mapping::{
    PlanarMapper, PlanarMapperError, SpaceConfig, VoxelGrid, build_planar_occupancy_frame,
};

const TRANSMITTERS: [[f64; 3]; 1] = [[0.0, 1.0, 0.0]];
const RECEIVERS: [[f64; 3]; 2] = [[1.0, 1.0, 0.0], [1.1, 1.0, 0.0]];

fn example_grid() -> VoxelGrid {
    let space = SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
    VoxelGrid::new(&space).unwrap()
}

fn fixture() -> (VoxelGrid, CsiLayout, ProcessedFrame) {
    let layout = CsiLayout {
        tx_count: 1,
        rx_count: 2,
        subcarrier_indices: vec![0],
    };
    let frame = ProcessedFrame {
        captured_at_ns: 123,
        signals: CsiTensor::new(&layout, vec![None, None]).unwrap(),
        motion_energy: None,
        reflections: Vec::new(),
    };
    (example_grid(), layout, frame)
}

#[test]
fn chooses_the_shortest_usable_reflection_independently_of_list_order() {
    let (grid, layout, mut frame) = fixture();
    frame.reflections = vec![
        ReflectionObservation {
            tx: 0,
            rxs: [0, 2],
            path_length_m: 3.5,
            bearing_rad: 0.0,
        },
        ReflectionObservation {
            tx: 0,
            rxs: [0, 1],
            path_length_m: 3.5,
            bearing_rad: 0.0,
        },
    ];
    frame.reflections.push(ReflectionObservation {
        tx: 0,
        rxs: [0, 1],
        path_length_m: 5.5,
        bearing_rad: 0.0,
    });
    let expected_cell = grid.cell_index([4, 2, 0]).unwrap();
    let mapper = PlanarMapper::new(
        &layout,
        TRANSMITTERS.to_vec(),
        RECEIVERS.to_vec(),
        0.0,
        grid,
    )
    .unwrap();
    for _ in 0..2 {
        let result = mapper.map(&frame);
        assert_eq!(result.timestamp, 123);
        let [centroid] = result.centroids.as_slice() else {
            panic!("expected one centroid");
        };
        assert!((centroid.x - 2.25).abs() < 1e-12);
        assert!((centroid.y - 1.0).abs() < 1e-12);
        assert!(centroid.z.is_none());
        let occupied: Vec<_> = result
            .grid
            .cells
            .iter()
            .enumerate()
            .filter_map(|(index, state)| matches!(state, OccupancyState::Occupied).then_some(index))
            .collect();
        assert_eq!(occupied, [expected_cell]);
        frame.reflections.reverse();
    }
}

#[test]
fn leaves_occupancy_unknown_without_a_usable_reflection() {
    let (grid, layout, mut frame) = fixture();
    let mapper = PlanarMapper::new(
        &layout,
        TRANSMITTERS.to_vec(),
        RECEIVERS.to_vec(),
        0.0,
        grid,
    )
    .unwrap();
    for reflections in [
        vec![],
        vec![ReflectionObservation {
            tx: 0,
            rxs: [0, 1],
            path_length_m: 1.0,
            bearing_rad: 0.0,
        }],
        vec![ReflectionObservation {
            tx: 0,
            rxs: [0, 1],
            path_length_m: 50.0,
            bearing_rad: 0.0,
        }],
    ] {
        frame.reflections = reflections;
        let result = mapper.map(&frame);
        assert!(result.centroids.is_empty());
        assert!(
            result
                .grid
                .cells
                .iter()
                .all(|state| matches!(state, OccupancyState::Unknown))
        );
    }
}

#[test]
fn localises_an_angled_reflection_from_the_first_receiver_in_the_pair() {
    let (grid, layout, mut frame) = fixture();
    let receivers = [[1.0, 1.0, 0.0], [2.0, 1.0, 0.0]];
    let expected = [3.25_f64, 2.25_f64];
    let tx_offset = [
        expected[0] - TRANSMITTERS[0][0],
        expected[1] - TRANSMITTERS[0][1],
    ];
    let rx_offset = [expected[0] - receivers[1][0], expected[1] - receivers[1][1]];
    frame.reflections.push(ReflectionObservation {
        tx: 0,
        rxs: [1, 0],
        path_length_m: tx_offset[0].hypot(tx_offset[1]) + rx_offset[0].hypot(rx_offset[1]),
        bearing_rad: rx_offset[1].atan2(rx_offset[0]),
    });

    let expected_cell = grid.cell_index([6, 4, 0]).unwrap();
    let mapper = PlanarMapper::new(
        &layout,
        TRANSMITTERS.to_vec(),
        receivers.to_vec(),
        0.0,
        grid,
    )
    .unwrap();
    let result = mapper.map(&frame);
    let [centroid] = result.centroids.as_slice() else {
        panic!("expected one centroid");
    };
    let error_m = (centroid.x - expected[0]).hypot(centroid.y - expected[1]);
    assert!(error_m < 1e-12, "centroid error: {error_m} m");
    assert!(matches!(
        result.grid.cells[expected_cell],
        OccupancyState::Occupied
    ));
}

#[test]
fn builder_keeps_distinct_centroids_even_when_they_share_a_voxel() {
    let (grid, _, _) = fixture();
    let expected = [[1.125, 1.125], [1.25, 1.25], [2.25, 1.25]];
    let positions = expected.into_iter().chain([[99.0, 1.0]]);
    let result = build_planar_occupancy_frame(&grid, positions, 456);

    assert_eq!(result.timestamp, 456);
    let centroids: Vec<_> = result
        .centroids
        .iter()
        .map(|point| [point.x, point.y])
        .collect();
    assert_eq!(centroids, expected);
    assert!(result.centroids.iter().all(|point| point.z.is_none()));
    let occupied: Vec<_> = result
        .grid
        .cells
        .iter()
        .enumerate()
        .filter_map(|(index, state)| matches!(state, OccupancyState::Occupied).then_some(index))
        .collect();
    assert_eq!(
        occupied,
        [
            grid.cell_index([2, 2, 0]).unwrap(),
            grid.cell_index([4, 2, 0]).unwrap()
        ]
    );
}

#[test]
fn uses_assumed_height_to_solve_three_dimensional_reflected_paths() {
    fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
        (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
    }

    let (_, layout, mut frame) = fixture();
    let transmitter = [0.0_f64, 1.0, 2.0];
    let receiver = [1.0, 1.0, 1.5];
    let receivers = [receiver, [1.1, 1.0, 1.5]];
    let reflector = [2.25_f64, 1.5, 0.5];
    let bearing = (reflector[1] - receiver[1]).atan2(reflector[0] - receiver[0]);
    frame.reflections = vec![ReflectionObservation {
        tx: 0,
        rxs: [0, 1],
        path_length_m: distance(transmitter, reflector) + distance(reflector, receiver),
        bearing_rad: bearing,
    }];

    for (assumed_height, max_error_m) in [(0.5, 1e-12), (0.7, 0.25)] {
        let mapper = PlanarMapper::new(
            &layout,
            vec![transmitter],
            receivers.to_vec(),
            assumed_height,
            example_grid(),
        )
        .unwrap();
        let result = mapper.map(&frame);
        let [centroid] = result.centroids.as_slice() else {
            panic!("expected one centroid at assumed height {assumed_height}");
        };
        assert!(centroid.z.is_none());
        let error_m = (centroid.x - reflector[0]).hypot(centroid.y - reflector[1]);
        println!("assumed height {assumed_height:.1} m: horizontal error {error_m:.6} m");
        assert!(error_m < max_error_m);
        if assumed_height != reflector[2] {
            assert!(
                error_m > 0.1,
                "expected measurable error with a mismatched height"
            );
        }
    }
}

#[test]
fn skips_a_three_dimensional_path_with_two_possible_positions() {
    let (grid, layout, mut frame) = fixture();
    frame.reflections = vec![ReflectionObservation {
        tx: 0,
        rxs: [0, 1],
        path_length_m: 3.0,
        bearing_rad: std::f64::consts::PI,
    }];
    let transmitters = [[0.0, 1.0, 1.0]];
    let receivers = [[2.0, 1.0, 1.0], [2.1, 1.0, 1.0]];
    let mapper = PlanarMapper::new(
        &layout,
        transmitters.to_vec(),
        receivers.to_vec(),
        0.0,
        grid,
    )
    .unwrap();
    let result = mapper.map(&frame);
    assert!(result.centroids.is_empty());
    assert!(
        result
            .grid
            .cells
            .iter()
            .all(|state| matches!(state, OccupancyState::Unknown))
    );
}

#[test]
fn breaks_equal_length_ties_independently_of_list_order() {
    let (grid, layout, mut frame) = fixture();
    frame.reflections = [0.0, std::f64::consts::FRAC_PI_2]
        .map(|bearing_rad| ReflectionObservation {
            tx: 0,
            rxs: [0, 1],
            path_length_m: 3.5,
            bearing_rad,
        })
        .to_vec();
    let mapper = PlanarMapper::new(
        &layout,
        TRANSMITTERS.to_vec(),
        RECEIVERS.to_vec(),
        0.0,
        grid,
    )
    .unwrap();
    for _ in 0..2 {
        let result = mapper.map(&frame);
        let [centroid] = result.centroids.as_slice() else {
            panic!("expected one centroid");
        };
        assert!((centroid.x - 1.0).abs() < 1e-12);
        frame.reflections.reverse();
    }
}

#[test]
fn rejects_invalid_mapper_setup() {
    let (grid, layout, _) = fixture();
    assert!(matches!(
        PlanarMapper::new(&layout, TRANSMITTERS.to_vec(), Vec::new(), 0.0, grid),
        Err(PlanarMapperError::AntennaCount)
    ));
    assert!(matches!(
        PlanarMapper::new(
            &layout,
            TRANSMITTERS.to_vec(),
            RECEIVERS.to_vec(),
            f64::NAN,
            example_grid()
        ),
        Err(PlanarMapperError::NonFiniteGeometry)
    ));
}

#[test]
fn retains_a_valid_bearing_point_close_to_the_direct_path_limit() {
    let (grid, layout, mut frame) = fixture();
    let expected_x = 1.0 - 0.000_001;
    let transmitters = vec![[1.0, 1.0, 0.0]];
    let receivers = vec![[2.0, 1.0, 0.0], [2.1, 1.0, 0.0]];
    frame.reflections.push(ReflectionObservation {
        tx: 0,
        rxs: [0, 1],
        path_length_m: 3.0 - 2.0 * expected_x,
        bearing_rad: std::f64::consts::PI,
    });
    let mapper = PlanarMapper::new(&layout, transmitters, receivers, 0.0, grid).unwrap();
    let result = mapper.map(&frame);
    let [centroid] = result.centroids.as_slice() else {
        panic!("expected the near-direct path to produce a centroid");
    };
    assert!((centroid.x - expected_x).abs() < 1e-10);
}
