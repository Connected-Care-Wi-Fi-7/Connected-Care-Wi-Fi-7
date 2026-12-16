//! Continuous walking demo used when no pipeline configuration is selected.
//!
//! A background thread sends a scripted scene through the bridge: one person
//! walking in a circle inside the configured room, with a zone-entry alert
//! every few seconds and a possible-fall alert now and then. All data is
//! synthetic.

use std::f64::consts::TAU;
use std::time::{Duration, Instant};
use std::{sync::Arc, thread};

use bevy::prelude::*;
use cc_core::{
    Alert, AlertKind, AlertSink, OccupancyFrame, OccupancyGrid, OccupancyState, Position, Track,
};
use cc_mapping::{SpaceConfig, VoxelGrid, VoxelGridError};

use crate::bridge::{self, FeedName, PipelineOutput, PipelineSender, SendError};
use crate::dashboard_sink::{DEFAULT_DISPLAY_TIMEOUT, DashboardSink};

/// Output rate of the fake source in frames per second.
pub const FRAME_RATE_HZ: u64 = 10;
/// Frames per full lap of the walking circle.
const FRAMES_PER_LAP: u64 = 100;
/// A zone-entry alert is raised every this many frames.
const ALERT_EVERY: u64 = 50;
/// A possible-fall alert is raised every this many frames.
const FALL_EVERY: u64 = 170;
/// Radius of the fake person's body around its centre, in metres.
const BODY_RADIUS: f64 = 0.25;
/// Height of the fake person's body, in metres.
const BODY_HEIGHT: f64 = 1.7;
/// The single fake person's track ID.
const TRACK_ID: u64 = 1;
// A stalled viewer can queue 256 updates. Keep total queued cell data bounded
// to at most 64 MiB, even if every queued update is an occupancy grid.
const DEMO_GRID_LIMIT: usize = 256 * 1024;

/// Starts the fake producer thread and connects it to the bridge.
pub struct FakeSourcePlugin {
    room: Arc<VoxelGrid>,
}

impl FakeSourcePlugin {
    /// Builds the demo grid from the same configuration as the floor plan.
    pub fn new(space: &SpaceConfig) -> Result<Self, VoxelGridError> {
        Ok(Self {
            room: demo_room(space)?,
        })
    }
}

/// The demo grid for `space`, limited so a stalled viewer cannot queue too much.
pub(crate) fn demo_room(space: &SpaceConfig) -> Result<Arc<VoxelGrid>, VoxelGridError> {
    let mut demo_space = space.clone();
    demo_space.max_grid_bytes = demo_space.max_grid_bytes.min(DEMO_GRID_LIMIT);
    Ok(Arc::new(VoxelGrid::new(&demo_space)?))
}

/// Starts the demo thread and connects it to the bridge, replacing any
/// previous receiver. The thread ends once that receiver is dropped.
pub(crate) fn spawn_demo(world: &mut World, room: Arc<VoxelGrid>) {
    let (tx, rx) = bridge::channel();
    let (sink, confirmations) = DashboardSink::new(tx.clone(), DEFAULT_DISPLAY_TIMEOUT);
    let spawned = thread::Builder::new()
        .name("fake-pipeline".into())
        .spawn(move || run(&tx, sink, &room));
    match spawned {
        Ok(_) => {
            world.insert_resource(rx);
            world.insert_resource(confirmations);
            world.insert_resource(FeedName("Simulated feed"));
        }
        // Without the receiver the bridge shows "disconnected" instead of crashing.
        Err(err) => error!("could not start fake pipeline thread: {err}"),
    }
}

impl Plugin for FakeSourcePlugin {
    fn build(&self, app: &mut App) {
        spawn_demo(app.world_mut(), Arc::clone(&self.room));
    }
}

/// Sends frames until the viewer closes its end of the channel.
///
/// Each tick is sent at its scheduled time, `start + tick * period`, so session
/// time and wall-clock time stay in step and the measured latency does not
/// drift upwards as sleeps overrun. Alerts go through the dashboard sink, as
/// they will from `cc-pipeline`, so each one waits until the panel shows it.
fn run(tx: &PipelineSender, mut sink: DashboardSink, room: &VoxelGrid) {
    let period_ns = 1_000_000_000 / FRAME_RATE_HZ;
    let start = Instant::now();
    tx.start_session(start);
    for tick in 0_u64.. {
        for output in frame_outputs(room, tick) {
            if let PipelineOutput::Alert(alert) = &output {
                // No retry here yet. The viewer will build the sink and hand
                // it to `cc-pipeline`, which wraps it in
                // `cc_alerts::RetryingSink` (#42).
                if let Err(err) = sink.publish(alert) {
                    warn!("alert {} not confirmed by the panel: {err}", alert.id);
                }
                continue;
            }
            match tx.send(output) {
                Ok(()) => {}
                Err(SendError::Disconnected) => return,
                // The next tick sends a newer update, so a refused one is skipped.
                // Alerts are never refused.
                Err(SendError::Full(skipped)) => {
                    let kind = match *skipped {
                        PipelineOutput::Frame { .. } => "frame",
                        PipelineOutput::Occupancy(_) => "occupancy",
                        PipelineOutput::Tracks(_) => "tracks",
                        PipelineOutput::Alert(_) => "alert",
                    };
                    debug!("state channel full; skipped a {kind} update");
                }
            }
        }
        let next = start + Duration::from_nanos(period_ns.saturating_mul(tick + 1));
        thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

/// Builds the outputs for one tick. Timestamps start at zero, as in a CSI session.
pub fn frame_outputs(room: &VoxelGrid, tick: u64) -> Vec<PipelineOutput> {
    let timestamp = tick * (1_000_000_000 / FRAME_RATE_HZ);
    let position = walking_position(room.occupancy(), tick);

    let mut outputs = vec![
        PipelineOutput::Occupancy(OccupancyFrame {
            timestamp,
            grid: grid_with_person(room, &position),
            centroids: vec![position.clone()],
        }),
        PipelineOutput::Tracks(vec![Track {
            id: TRACK_ID,
            position,
            timestamp,
        }]),
    ];
    // IDs are unique per alert: even for zone entries, odd for falls, so the
    // two never collide when they land on the same tick.
    if tick > 0 && tick.is_multiple_of(ALERT_EVERY) {
        outputs.push(PipelineOutput::Alert(Alert {
            id: tick * 2,
            timestamp,
            kind: AlertKind::ZoneEntry,
            track_id: Some(TRACK_ID),
            zone_id: Some(1),
        }));
    }
    if tick > 0 && tick.is_multiple_of(FALL_EVERY) {
        outputs.push(PipelineOutput::Alert(Alert {
            id: tick * 2 + 1,
            timestamp,
            kind: AlertKind::PossibleFall,
            track_id: Some(TRACK_ID),
            zone_id: None,
        }));
    }
    outputs
}

/// Position on a circle centred in the room, at standing centroid height.
fn walking_position(grid: &OccupancyGrid, tick: u64) -> Position {
    let angle = TAU * (tick % FRAMES_PER_LAP) as f64 / FRAMES_PER_LAP as f64;
    let [ox, oy, oz] = grid.origin;
    let [width, depth, height] = grid.extent;
    let radius = (width.min(depth) * 0.32).min(1.0);
    Position {
        x: ox + width * 0.5 + radius * angle.cos(),
        y: oy + depth * 0.5 + radius * angle.sin(),
        z: Some(oz + (height * 0.5).min(1.0)),
    }
}

/// An empty grid covering the room, with every voxel the person's body
/// reaches marked occupied. The body is an upright cylinder from the floor.
fn grid_with_person(room: &VoxelGrid, person: &Position) -> OccupancyGrid {
    let mut grid = room.occupancy().clone();
    grid.cells.fill(OccupancyState::Empty);
    let [nx, ny, nz] = grid.dimensions.map(|axis| axis as usize);
    let [ox, oy, _] = grid.origin;
    let [vx, vy, vz] = grid.voxel_size;
    // The point of a cell's span nearest the body's centre, along one axis.
    let nearest = |centre: f64, start: f64, step: f64, index: usize, extent: f64| {
        let lower = start + index as f64 * step;
        centre.clamp(lower, (lower + step).min(start + extent))
    };
    for z in (0..nz).take_while(|&z| (z as f64) * vz < BODY_HEIGHT) {
        for y in 0..ny {
            for x in 0..nx {
                let dx = nearest(person.x, ox, vx, x, grid.extent[0]) - person.x;
                let dy = nearest(person.y, oy, vy, y, grid.extent[1]) - person.y;
                if dx.hypot(dy) < BODY_RADIUS {
                    grid.cells[(z * ny + y) * nx + x] = OccupancyState::Occupied;
                }
            }
        }
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_grid() -> VoxelGrid {
        let space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        VoxelGrid::new(&space).unwrap()
    }

    #[test]
    fn grid_matches_the_configured_room_and_marks_the_person() {
        let room = example_grid();
        let Some(PipelineOutput::Occupancy(frame)) = frame_outputs(&room, 0).into_iter().next()
        else {
            panic!("first output should be occupancy");
        };
        let [x, y, z] = frame.grid.dimensions;
        assert_eq!([x, y, z], [10, 8, 5]);
        assert_eq!(frame.grid.extent, [5.0, 4.0, 2.5]);
        assert_eq!(frame.grid.cells.len(), (x * y * z) as usize);
        let occupied = frame
            .grid
            .cells
            .iter()
            .filter(|c| matches!(c, OccupancyState::Occupied))
            .count();
        // The walk starts at (3.5, 2.0), on a cell corner: the body reaches
        // the four columns around it, in the four layers below 1.7 m.
        assert_eq!(occupied, 16);
    }

    #[test]
    fn person_stays_inside_a_shifted_room_with_partial_cells() {
        let mut space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        space.origin = [10.0, -4.0, 2.0];
        space.width = 1.25;
        space.depth = 0.75;
        space.height = 0.8;
        space.access_points.clear();
        let room = VoxelGrid::new(&space).unwrap();
        for tick in 0..FRAMES_PER_LAP {
            let p = walking_position(room.occupancy(), tick);
            assert!(room.world_to_voxel([p.x, p.y, p.z.unwrap()]).is_ok());
        }
        let grid = grid_with_person(&room, &walking_position(room.occupancy(), 0));
        assert_eq!(grid.origin, space.origin);
        assert_eq!(grid.extent, [1.25, 0.75, 0.8]);
        assert_eq!(grid.dimensions, [3, 2, 2]);
        assert_eq!(
            grid.cells
                .iter()
                .filter(|cell| matches!(cell, OccupancyState::Occupied))
                .count(),
            8,
            "the body overlaps a 2 x 2 block of columns, in both layers"
        );
    }

    #[test]
    fn every_voxel_the_body_reaches_is_occupied() {
        let room = example_grid();
        let occupied = |x, y| {
            let person = Position { x, y, z: Some(1.0) };
            let grid = grid_with_person(&room, &person);
            let cells = grid.cells.iter().enumerate();
            let marked = cells.filter(|(_, cell)| matches!(cell, OccupancyState::Occupied));
            marked.map(|(i, _)| i).collect::<Vec<_>>()
        };
        let [nx, ny, _] = room.occupancy().dimensions.map(|axis| axis as usize);
        let index = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;
        // Centred in a 0.5 m cell, the body only reaches that column, up to
        // the layer that holds the top of its 1.7 m height.
        assert_eq!(
            occupied(2.25, 1.75),
            (0..4).map(|z| index(4, 3, z)).collect::<Vec<_>>()
        );
        // On a cell corner, it reaches all four columns around the corner.
        let corner = occupied(2.5, 2.0);
        assert_eq!(corner.len(), 16);
        for (x, y) in [(4, 3), (5, 3), (4, 4), (5, 4)] {
            assert!(corner.contains(&index(x, y, 0)), "column {x}, {y}");
        }
    }

    #[test]
    fn demo_rejects_a_grid_that_could_make_queued_frames_too_large() {
        let mut space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        space.width = 100.0;
        space.depth = 100.0;
        space.voxel_size = 0.25;

        assert!(matches!(
            FakeSourcePlugin::new(&space),
            Err(VoxelGridError::MemoryLimitExceeded {
                limit_bytes: DEMO_GRID_LIMIT,
                ..
            })
        ));
    }

    #[test]
    fn falls_are_scripted_and_alert_ids_stay_unique() {
        let room = example_grid();
        let alerts: Vec<Alert> = (0..=ALERT_EVERY * FALL_EVERY)
            .flat_map(|tick| frame_outputs(&room, tick))
            .filter_map(|o| match o {
                PipelineOutput::Alert(alert) => Some(alert),
                _ => None,
            })
            .collect();
        assert!(
            alerts
                .iter()
                .any(|a| matches!(a.kind, AlertKind::PossibleFall))
        );
        let mut ids: Vec<u64> = alerts.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), alerts.len(), "no two alerts share an ID");
    }

    #[test]
    fn alerts_arrive_on_schedule_with_session_timestamps() {
        let room = example_grid();
        let has_alert = |tick| {
            frame_outputs(&room, tick)
                .iter()
                .any(|o| matches!(o, PipelineOutput::Alert(_)))
        };
        assert!(!has_alert(0));
        assert!(has_alert(ALERT_EVERY));
        assert!(!has_alert(ALERT_EVERY + 1));

        let Some(PipelineOutput::Tracks(tracks)) =
            frame_outputs(&room, FRAME_RATE_HZ).into_iter().nth(1)
        else {
            panic!("second output should be tracks");
        };
        assert_eq!(tracks[0].timestamp, 1_000_000_000, "one second in");
    }
}
