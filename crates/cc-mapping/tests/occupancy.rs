use cc_core::{CsiLayout, CsiTensor, OccupancyState, ProcessedFrame, ReflectionObservation};
use cc_mapping::{SpaceConfig, VoxelGrid, map_planar_occupancy};

const TRANSMITTERS: [[f64; 3]; 1] = [[0.0, 1.0, 0.0]];
const RECEIVERS: [[f64; 3]; 2] = [[1.0, 1.0, 0.0], [1.1, 1.0, 0.0]];

fn fixture() -> (VoxelGrid, CsiLayout, ProcessedFrame) {
    let space = SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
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
    (VoxelGrid::new(&space).unwrap(), layout, frame)
}

#[test]
fn leaves_occupancy_unknown_without_a_usable_reflection() {
    let (grid, layout, mut frame) = fixture();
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
        let result = map_planar_occupancy(&frame, &layout, &TRANSMITTERS, &RECEIVERS, 0.0, &grid);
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
