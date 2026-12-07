//! Fake pipeline producer used until `cc-pipeline` exists.
//!
//! A background thread sends a scripted scene through the bridge: one person
//! walking in a circle inside the configured room, with a zone-entry alert
//! every few seconds and a possible-fall alert now and then. All data is synthetic.

use std::f64::consts::TAU;
use std::time::Duration;
use std::{sync::Arc, thread};

use bevy::prelude::*;
use cc_core::{Alert, AlertKind, OccupancyFrame, OccupancyGrid, OccupancyState, Position, Track};
use cc_mapping::{SpaceConfig, VoxelGrid, VoxelGridError};

use crate::bridge::{self, FeedName, PipelineOutput, PipelineSender, SendError};

/// Output rate of the fake source in frames per second.
pub const FRAME_RATE_HZ: u64 = 10;
/// Frames per full lap of the walking circle.
const FRAMES_PER_LAP: u64 = 100;
/// A zone-entry alert is raised every this many frames.
const ALERT_EVERY: u64 = 50;
/// Every this many alerts, the alert is a possible fall instead of a zone entry.
const FALL_EVERY: u64 = 6;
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
        let mut demo_space = space.clone();
        demo_space.max_grid_bytes = demo_space.max_grid_bytes.min(DEMO_GRID_LIMIT);
        Ok(Self {
            room: Arc::new(VoxelGrid::new(&demo_space)?),
        })
    }
}

impl Plugin for FakeSourcePlugin {
    fn build(&self, app: &mut App) {
        let (tx, rx) = bridge::channel();
        let room = Arc::clone(&self.room);
        let spawned = thread::Builder::new()
            .name("fake-pipeline".into())
            .spawn(move || run(&tx, &room));
        match spawned {
            Ok(_) => {
                app.insert_resource(rx)
                    .insert_resource(FeedName("Demo feed (simulated)"));
            }
            // Without the receiver the bridge shows "disconnected" instead of crashing.
            Err(err) => error!("could not start fake pipeline thread: {err}"),
        }
    }
}

/// Sends frames until the viewer closes its end of the channel.
fn run(tx: &PipelineSender, room: &VoxelGrid) {
    let period = Duration::from_nanos(1_000_000_000 / FRAME_RATE_HZ);
    for tick in 0.. {
        for output in frame_outputs(room, tick) {
            match tx.send(output) {
                Ok(()) => {}
                Err(SendError::Disconnected) => return,
                // The next tick sends a newer update, so a refused one is skipped.
                // Alerts are never refused.
                Err(SendError::Full(skipped)) => {
                    let kind = match *skipped {
                        PipelineOutput::Occupancy(_) => "occupancy",
                        PipelineOutput::Tracks(_) => "tracks",
                        PipelineOutput::Alert(_) => "alert",
                    };
                    debug!("state channel full; skipped a {kind} update");
                }
            }
        }
        thread::sleep(period);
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
    if tick > 0 && tick.is_multiple_of(ALERT_EVERY) {
        let id = tick / ALERT_EVERY;
        let kind = if id.is_multiple_of(FALL_EVERY) {
            AlertKind::PossibleFall
        } else {
            AlertKind::ZoneEntry
        };
        outputs.push(PipelineOutput::Alert(Alert {
            id,
            timestamp,
            kind,
            track_id: Some(TRACK_ID),
            zone_id: Some(1),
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

/// An empty grid covering the room, with the person's column marked occupied.
fn grid_with_person(room: &VoxelGrid, person: &Position) -> OccupancyGrid {
    let mut grid = room.occupancy().clone();
    grid.cells.fill(OccupancyState::Empty);
    let position = [person.x, person.y, grid.origin[2]];
    if let Ok([x, y, _]) = room.world_to_voxel(position) {
        let [nx, ny, nz] = grid.dimensions.map(|axis| axis as usize);
        let column = x as usize + nx * y as usize;
        let layers = (2.0 / grid.voxel_size[2]).ceil() as usize;
        for layer in 0..layers.min(nz) {
            grid.cells[layer * nx * ny + column] = OccupancyState::Occupied;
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
        assert_eq!(occupied, 4, "one column of 2 m at 0.5 m voxels");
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
            2
        );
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
        let kind = |tick| {
            frame_outputs(&room, tick)
                .into_iter()
                .find_map(|o| match o {
                    PipelineOutput::Alert(alert) => Some(alert.kind),
                    _ => None,
                })
        };
        assert!(matches!(kind(ALERT_EVERY), Some(AlertKind::ZoneEntry)));
        assert!(matches!(
            kind(ALERT_EVERY * FALL_EVERY),
            Some(AlertKind::PossibleFall)
        ));

        let Some(PipelineOutput::Tracks(tracks)) =
            frame_outputs(&room, FRAME_RATE_HZ).into_iter().nth(1)
        else {
            panic!("second output should be tracks");
        };
        assert_eq!(tracks[0].timestamp, 1_000_000_000, "one second in");
    }
}
