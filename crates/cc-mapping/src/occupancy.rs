//! Single-occupant planar mapping from processed reflections.

use cc_core::{CsiLayout, OccupancyFrame, OccupancyState, Position, ProcessedFrame};

use crate::VoxelGrid;

/// Maps the first usable reflection to a planar occupancy estimate.
///
/// Antenna positions are indexed by transmit stream and receive chain in the
/// active layout and given as world coordinates in metres. The solver evaluates
/// the 3D path at the assumed reflector height. It skips ambiguous reflections
/// and leaves centroid height unknown. With no usable in-room estimate, the
/// grid remains unknown.
pub fn map_planar_occupancy(
    frame: &ProcessedFrame,
    layout: &CsiLayout,
    transmitters: &[[f64; 3]],
    receivers: &[[f64; 3]],
    reflector_height_m: f64,
    grid: &VoxelGrid,
) -> OccupancyFrame {
    let floor_z = grid.occupancy().origin[2];
    let estimate = frame.reflections.iter().find_map(|observation| {
        let [reference, partner] = observation.rxs;
        if observation.tx >= layout.tx_count
            || reference >= layout.rx_count
            || partner >= layout.rx_count
            || reference == partner
        {
            return None;
        }
        let transmitter = *transmitters.get(observation.tx)?;
        let receiver = *receivers.get(reference)?;
        receivers.get(partner)?;
        let [x, y] = intersect_bearing(
            transmitter,
            receiver,
            reflector_height_m,
            observation.path_length_m,
            observation.bearing_rad,
        )?;
        grid.world_to_voxel([x, y, floor_z]).ok()?;
        Some([x, y])
    });
    build_planar_occupancy_frame(grid, estimate, frame.captured_at_ns)
}

/// Projects floor-plan positions onto the grid at the given capture timestamp.
///
/// Each in-room position contributes a centroid with unknown height and marks
/// its lowest voxel. Positions that share a voxel retain separate centroids.
/// Out-of-room positions are skipped and unmarked voxels remain unknown.
pub fn build_planar_occupancy_frame(
    grid: &VoxelGrid,
    positions: impl IntoIterator<Item = [f64; 2]>,
    timestamp_ns: u64,
) -> OccupancyFrame {
    let mut occupancy = grid.occupancy().clone();
    let mut centroids = Vec::new();
    for [x, y] in positions {
        let Ok(voxel) = grid.world_to_voxel([x, y, occupancy.origin[2]]) else {
            continue;
        };
        let Ok(index) = grid.cell_index(voxel) else {
            continue;
        };
        occupancy.cells[index] = OccupancyState::Occupied;
        centroids.push(Position { x, y, z: None });
    }
    OccupancyFrame {
        timestamp: timestamp_ns,
        grid: occupancy,
        centroids,
    }
}

fn intersect_bearing(
    transmitter: [f64; 3],
    receiver: [f64; 3],
    reflector_height: f64,
    path_length: f64,
    bearing: f64,
) -> Option<[f64; 2]> {
    let [tx, ty, tz] = transmitter;
    let [rx, ry, rz] = receiver;
    let baseline = [rx - tx, ry - ty];
    let direct_distance = baseline[0].hypot(baseline[1]).hypot(rz - tz);
    if !path_length.is_finite()
        || !bearing.is_finite()
        || !reflector_height.is_finite()
        || !direct_distance.is_finite()
        || path_length <= direct_distance
    {
        return None;
    }

    let (sin, cos) = bearing.sin_cos();
    // Normalise by the total path length. Squaring the distance equation
    // gives sqrt(range² + rx_height²) = intercept - slope * range.
    let [dx, dy] = baseline.map(|offset| offset / path_length);
    let tx_height = (reflector_height - tz) / path_length;
    let rx_height = (reflector_height - rz) / path_length;
    let slope = dx * cos + dy * sin;
    let tx_distance = dx.hypot(dy).hypot(tx_height);
    // Each leg must be no longer than the total path. The RX leg
    // alone rules out every point on this bearing if its height gap is larger.
    if rx_height.abs() >= 1.0 {
        return None;
    }
    let intercept = (1.0 - tx_distance * tx_distance + rx_height * rx_height) * 0.5;
    let a = (1.0 - slope) * (1.0 + slope);
    let half_b = intercept * slope;
    let c = (rx_height - intercept) * (rx_height + intercept);
    let discriminant = half_b.mul_add(half_b, -a * c);
    // A tangent is numerically indistinguishable from two close solutions.
    // Require a positive discriminant and a nondegenerate quadratic.
    if a <= 0.0 || !discriminant.is_finite() || discriminant <= 0.0 {
        return None;
    }

    // Use the product of the roots to avoid cancellation in the smaller root.
    let q = -half_b - discriminant.sqrt().copysign(half_b);
    let mut ranges = [q / a, c / q].into_iter().filter(|&range| {
        if !(0.0 < range && range < 1.0) {
            return false;
        }
        let tx_leg = (dx + range * cos).hypot(dy + range * sin).hypot(tx_height);
        let rx_leg = range.hypot(rx_height);
        // Check the original equation to discard roots introduced by squaring.
        (tx_leg + rx_leg - 1.0).abs() <= 32.0 * f64::EPSILON
    });
    let range = ranges.next()? * path_length;
    if ranges.next().is_some() {
        return None;
    }
    let point = [range.mul_add(cos, rx), range.mul_add(sin, ry)];
    point
        .iter()
        .all(|coordinate| coordinate.is_finite())
        .then_some(point)
}
