//! Room geometry in metres, and display-only history for the floor plan.
//! Coordinates stay independent of window pixels, the viewport and zoom.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use bevy::prelude::*;
use cc_core::{OccupancyGrid, OccupancyState};
use cc_mapping::SpaceConfig;
use cc_pipeline::ESTIMATED_TRACK_ID;

use crate::{
    bridge::{BridgeStats, LatestDiagnostics, LatestOccupancy, LatestTracks},
    telemetry::LATENCY_TARGET,
    theme::Theme,
};

/// Maintains the configured space and the current tracks.
pub struct ScenePlugin {
    room: Room,
}

/// The configured room footprint in viewer coordinates.
#[derive(Clone, Resource)]
pub(crate) struct Room {
    origin: [f64; 3],
    footprint: Vec2,
    /// Grid pitch, in metres.
    pub(crate) voxel_size: f64,
    /// Ceiling height above the floor, in metres.
    height: f32,
    /// Devices to show when the running scenario has no radio layout of its own.
    pub(crate) devices: Devices,
}

/// Named radio markers in the same floor coordinates as the tracks, with
/// the mounting height above the floor in `y`. The plan ignores `y`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Devices {
    /// The simulated router or the access points from the space configuration.
    pub(crate) access_points: Vec<(String, Vec3)>,
    /// Receiver IDs and reference antenna positions, in layout order.
    pub(crate) receivers: Vec<(String, Vec3)>,
}

impl Devices {
    /// Project the radios that actually generate the simulated CSI.
    pub(crate) fn from_layout(layout: &cc_sim::RadioLayout, origin: [f64; 3]) -> Self {
        let mounted =
            |[x, y, z]: [f64; 3]| floor_position(x, y, origin).with_y(elevation(z, origin));
        Self {
            access_points: vec![("Router".into(), mounted(layout.router()))],
            receivers: layout
                .receivers()
                .map(|(id, point)| (id.to_owned(), mounted(point)))
                .collect(),
        }
    }
}

impl ScenePlugin {
    /// Prepares the room geometry in Bevy coordinates.
    pub fn new(space: SpaceConfig) -> Self {
        Self {
            room: Room {
                origin: space.origin,
                footprint: Vec2::new(space.width as f32, space.depth as f32),
                voxel_size: space.voxel_size,
                devices: Devices {
                    access_points: space
                        .access_points
                        .iter()
                        .enumerate()
                        .map(|(i, &[x, y, z])| {
                            let mounted = floor_position(x, y, space.origin)
                                .with_y(elevation(z, space.origin));
                            (format!("AP {}", i + 1), mounted)
                        })
                        .collect(),
                    receivers: Vec::new(),
                },
                height: space.height as f32,
            },
        }
    }

    /// The room this plugin will insert, for tests elsewhere in the viewer.
    #[cfg(test)]
    pub(crate) fn room_for_tests(self) -> Room {
        self.room
    }

    /// Overlay receiver locations from the simulator's validated radio layout.
    /// Access points still come from the mapped space.
    pub fn with_layout(mut self, layout: &cc_sim::RadioLayout) -> anyhow::Result<Self> {
        let size = self.room.footprint();
        for (id, p) in Devices::from_layout(layout, self.room.origin).receivers {
            anyhow::ensure!(
                (0.0..=size.x).contains(&p.x) && (-size.y..=0.0).contains(&p.z),
                "receiver {id:?} falls outside the configured floor plan"
            );
            self.room.devices.receivers.push((id, p));
        }
        Ok(self)
    }
}

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.room.clone())
            .init_resource::<TrackTrails>()
            .add_systems(Update, update_trails);
    }
}

impl Room {
    /// Room width and depth in metres.
    pub(crate) fn footprint(&self) -> Vec2 {
        self.footprint
    }

    /// Ceiling height above the floor, in metres.
    pub(crate) fn height(&self) -> f32 {
        self.height
    }

    /// Height above the floor of a project z coordinate, in metres.
    pub(crate) fn elevation(&self, z: f64) -> f32 {
        elevation(z, self.origin)
    }

    /// Maps a floor-plane point back to project x and y in metres.
    pub(crate) fn project_position(&self, point: Vec3) -> [f64; 2] {
        let [ox, oy, _] = self.origin;
        [f64::from(point.x) + ox, oy - f64::from(point.z)]
    }

    /// Maps a project position in metres to the floor plane.
    pub(crate) fn floor_position(&self, x: f64, y: f64) -> Vec3 {
        floor_position(x, y, self.origin)
    }

    /// Midpoint of the floor in Bevy coordinates.
    pub(crate) fn centre(&self) -> Vec3 {
        Vec3::new(self.footprint.x * 0.5, 0.0, -self.footprint.y * 0.5)
    }

    /// Floor cells with an occupied voxel in any layer, as opposite corners
    /// on the floor plane. Partial cells at the grid edge are clipped.
    pub(crate) fn occupied_cells<'a>(
        &self,
        grid: &'a OccupancyGrid,
    ) -> impl Iterator<Item = [Vec3; 2]> + 'a {
        occupied_floor_cells(grid, self.origin)
            .map(|cell| [cell.min, cell.max].map(|corner| Vec3::new(corner.x, 0.0, -corner.y)))
    }

    /// Occupied voxels in every layer, as centre and size in Bevy
    /// coordinates. Partial cells at the grid edge are clipped.
    pub(crate) fn occupied_voxels<'a>(
        &self,
        grid: &'a OccupancyGrid,
    ) -> impl Iterator<Item = (Vec3, Vec3)> + 'a {
        let room_origin = self.origin;
        let [nx, ny, _] = grid.dimensions.map(|value| (value as usize).max(1));
        grid.cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| matches!(cell, OccupancyState::Occupied))
            .filter_map(move |(i, _)| {
                // Grid storage is x-fastest, then y, then z.
                let index = [i % nx, i / nx % ny, i / (nx * ny)];
                let mut bounds = [[0.0f32; 2]; 3];
                for (axis, bound) in bounds.iter_mut().enumerate() {
                    let step = grid.voxel_size[axis];
                    let lower = index[axis] as f64 * step;
                    let upper = (lower + step).min(grid.extent[axis]);
                    let offset = grid.origin[axis] - room_origin[axis];
                    *bound = [(offset + lower) as f32, (offset + upper) as f32];
                    if !(bound[0].is_finite() && bound[1].is_finite() && bound[0] < bound[1]) {
                        return None;
                    }
                }
                let [x, y, z] = bounds;
                // Project +y runs into the screen (Bevy -z); project +z is up.
                let min = Vec3::new(x[0], z[0], -y[1]);
                let max = Vec3::new(x[1], z[1], -y[0]);
                Some(((min + max) * 0.5, max - min))
            })
    }

    /// All current centroids, including those from a source without track IDs.
    pub(crate) fn centroids<'a>(
        &'a self,
        feed: &'a LatestOccupancy,
        connected: bool,
    ) -> impl Iterator<Item = Vec3> + 'a {
        feed.0
            .iter()
            .filter(move |_| connected)
            .flat_map(|frame| &frame.centroids)
            .map(|p| self.floor_position(p.x, p.y))
            .filter(|p| p.is_finite())
    }
}

fn elevation(z: f64, [_, _, oz]: [f64; 3]) -> f32 {
    (z - oz) as f32
}

// Project +x is screen right and project +y is screen up.
fn floor_position(x: f64, y: f64, [ox, oy, _]: [f64; 3]) -> Vec3 {
    Vec3::new((x - ox) as f32, 0.0, (oy - y) as f32)
}

/// Occupied x/y columns in room-local metres, from #96's floor-cell outline.
fn occupied_floor_cells(
    grid: &OccupancyGrid,
    room_origin: [f64; 3],
) -> impl Iterator<Item = Rect> + '_ {
    let [nx, ny, nz] = grid.dimensions.map(|value| value as usize);
    let layer_size = nx.checked_mul(ny).unwrap_or(0);
    (0..layer_size.min(grid.cells.len())).filter_map(move |column| {
        // Grid storage is x-fastest. The same x/y cell repeats in each z layer.
        if !grid.cells[column..]
            .iter()
            .step_by(layer_size)
            .take(nz)
            .any(|cell| matches!(cell, OccupancyState::Occupied))
        {
            return None;
        }
        let [x, y] = [column % nx, column / nx];
        let bounds = |axis: usize, index: usize| {
            let step = grid.voxel_size[axis];
            let extent = grid.extent[axis];
            let offset = grid.origin[axis] - room_origin[axis];
            let lower = index as f64 * step;
            let upper = (lower + step).min(extent);
            let start = (offset + lower) as f32;
            let end = (offset + upper) as f32;
            (step.is_finite()
                && extent.is_finite()
                && start.is_finite()
                && end.is_finite()
                && start < end)
                .then_some([start, end])
        };
        let [left, right] = bounds(0, x)?;
        let [near, far] = bounds(1, y)?;
        Some(Rect::new(left, near, right, far))
    })
}

/// Evenly thin dense grids while keeping lines on actual voxel boundaries.
pub(crate) fn grid_lines(extent: f32, voxel_size: f64, every: u32) -> impl Iterator<Item = f32> {
    let cells = (f64::from(extent) / voxel_size).ceil() as usize;
    // Thin dense grids without moving any line off a voxel boundary.
    let stride = cells.div_ceil(80).max(every as usize).max(1);
    (stride..cells)
        .step_by(stride)
        .map(move |index| (index as f64 * voxel_size) as f32)
        .filter(move |&position| position < extent)
}

/// The longest gap between displayed estimates in Long walk is 2.1 s.
const ESTIMATE_HOLD: Duration = Duration::from_millis(2_100);

/// Current tracks and the last known position during a brief reflection gap.
#[derive(Resource, Debug, Default)]
pub(crate) struct TrackTrails {
    /// Live tracks in stable ID order, shared by the legend and plan.
    pub(crate) active: BTreeMap<u64, Trail>,
    held: Option<HeldEstimate>,
}

#[derive(Debug)]
struct HeldEstimate {
    point: Vec3,
    timestamp: u64,
    expires: Duration,
}

impl TrackTrails {
    /// The last measured point, for the plan only. Never counts as occupancy.
    pub(crate) fn held_position(&self) -> Option<Vec3> {
        self.held.as_ref().map(|held| held.point)
    }

    fn hold_estimate(&mut self, frame_ns: u64, now: Duration) {
        if let Some(trail) = self.active.get(&ESTIMATED_TRACK_ID) {
            self.held = Some(HeldEstimate {
                point: trail.latest,
                timestamp: trail.timestamp,
                expires: now,
            });
        }
        if let Some(held) = &mut self.held {
            // Age by capture time. Run down the remaining time even if this
            // is the last frame and the replay stops advancing.
            let remaining = frame_ns
                .checked_sub(held.timestamp)
                .and_then(|age| ESTIMATE_HOLD.checked_sub(Duration::from_nanos(age)));
            if let Some(remaining) = remaining {
                held.expires = now + remaining;
            } else {
                self.held = None;
            }
        }
    }
}

/// Display state for a single temporary track ID.
#[derive(Debug)]
pub(crate) struct Trail {
    /// Measured positions before the latest reading, oldest first.
    pub(crate) history: VecDeque<Vec3>,
    /// Last measured position. Numeric readouts always use this.
    pub(crate) latest: Vec3,
    timestamp: u64,
    from: Vec3,
    started: f64,
    duration: f64,
}

impl Trail {
    fn new(point: Vec3, timestamp: u64) -> Self {
        Self {
            history: VecDeque::new(),
            latest: point,
            timestamp,
            from: point,
            started: 0.0,
            duration: 0.0,
        }
    }

    fn record(&mut self, point: Vec3, timestamp: u64, now: f64, theme: &Theme) {
        if timestamp != self.timestamp || point != self.latest {
            let interval =
                std::time::Duration::from_nanos(timestamp.saturating_sub(self.timestamp));
            if interval.is_zero() || interval > LATENCY_TARGET {
                // No invented motion across a restart, correction or long outage.
                *self = Self::new(point, timestamp);
            } else {
                self.from = self.position(now, theme);
                self.history.push_back(self.latest);
                self.latest = point;
                self.timestamp = timestamp;
                self.started = now;
                self.duration = interval.as_secs_f64().min(f64::from(theme.motion()));
            }
        }
        while self.history.len() > theme.behaviour.trail_frames as usize {
            self.history.pop_front();
        }
    }

    /// Interpolate only between readings. Never predict a future position.
    pub(crate) fn position(&self, now: f64, theme: &Theme) -> Vec3 {
        if self.duration <= 0.0 || theme.motion() == 0.0 {
            return self.latest;
        }
        let t = ((now - self.started) / self.duration).clamp(0.0, 1.0);
        self.from.lerp(self.latest, t as f32)
    }
}

fn update_trails(
    tracks: Res<LatestTracks>,
    (occupancy, diagnostics): (Res<LatestOccupancy>, Res<LatestDiagnostics>),
    stats: Res<BridgeStats>,
    room: Res<Room>,
    theme: Res<Theme>,
    time: Res<Time>,
    mut trails: ResMut<TrackTrails>,
) {
    if !stats.positions_available() {
        *trails = TrackTrails::default();
        return;
    }
    if tracks.is_changed() {
        if tracks.0.is_empty()
            && diagnostics.estimated()
            && diagnostics.frame.reflections.is_empty()
            && let Some(frame) = &occupancy.0
        {
            trails.hold_estimate(frame.timestamp, time.elapsed());
        } else {
            trails.held = None;
        }
    }
    if trails
        .held
        .as_ref()
        .is_some_and(|held| time.elapsed() >= held.expires)
    {
        trails.held = None;
    }
    if !tracks.is_changed() && !theme.is_changed() {
        return;
    }
    let now = time.elapsed_secs_f64();
    trails
        .active
        .retain(|id, _| tracks.0.iter().any(|t| t.id == *id));
    for track in &tracks.0 {
        let point = room.floor_position(track.position.x, track.position.y);
        if point.is_finite() {
            trails
                .active
                .entry(track.id)
                .or_insert_with(|| Trail::new(point, track.timestamp))
                .record(point, track.timestamp, now, &theme);
        } else {
            trails.active.remove(&track.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_outlines_merge_stacked_voxels_and_clip_partial_edge_cells() {
        let mut grid = OccupancyGrid {
            origin: [11.0, -2.0, 3.0],
            dimensions: [3, 2, 2],
            extent: [1.25, 0.75, 0.8],
            voxel_size: [0.5; 3],
            cells: vec![OccupancyState::Unknown; 12],
        };
        grid.cells[0] = OccupancyState::Occupied;
        grid.cells[1] = OccupancyState::Empty;
        grid.cells[6] = OccupancyState::Occupied;
        grid.cells[11] = OccupancyState::Occupied;

        let outlines: Vec<_> = occupied_floor_cells(&grid, [10.0, -3.0, 2.0]).collect();
        assert_eq!(
            outlines,
            [
                Rect::new(1.0, 1.0, 1.5, 1.5),
                Rect::new(2.0, 1.5, 2.25, 1.75)
            ]
        );
    }
    #[test]
    fn voxels_keep_their_layer_height_and_clip_partial_edge_cells() {
        let mut grid = OccupancyGrid {
            origin: [11.0, -2.0, 3.0],
            dimensions: [3, 2, 2],
            extent: [1.25, 0.75, 0.8],
            voxel_size: [0.5; 3],
            cells: vec![OccupancyState::Unknown; 12],
        };
        grid.cells[0] = OccupancyState::Occupied;
        grid.cells[1] = OccupancyState::Empty;
        grid.cells[11] = OccupancyState::Occupied;
        let space = SpaceConfig::from_toml(
            r#"
origin = [10.0, -3.0, 2.0]
width = 5.0
depth = 4.0
height = 2.5
voxel_size = 0.5
access_points = [[11.0, 1.0, 4.0]]
"#,
        )
        .unwrap();
        let room = ScenePlugin::new(space).room;

        let voxels: Vec<_> = room.occupied_voxels(&grid).collect();
        let expected = [
            (Vec3::new(1.25, 1.25, -1.25), Vec3::splat(0.5)),
            (Vec3::new(2.125, 1.65, -1.625), Vec3::new(0.25, 0.3, 0.25)),
        ];
        assert_eq!(voxels.len(), expected.len());
        for ((centre, size), (want_centre, want_size)) in voxels.into_iter().zip(expected) {
            assert!(
                centre.abs_diff_eq(want_centre, 1e-5),
                "{centre} != {want_centre}"
            );
            assert!(size.abs_diff_eq(want_size, 1e-5), "{size} != {want_size}");
        }
    }

    #[test]
    fn receivers_use_the_actual_layout_and_the_same_bounds_as_the_plan() {
        let space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        let layout = cc_sim::RadioLayout::from_toml(include_str!(
            "../../../crates/cc-sim/layouts/one-receiver.toml"
        ))
        .unwrap();
        let scene = ScenePlugin::new(space.clone())
            .with_layout(&layout)
            .unwrap();
        assert_eq!(
            scene.room.devices.receivers,
            [("rx1".to_owned(), Vec3::new(3., 1., 0.))]
        );
        let mut moved = space;
        moved.origin[0] = 10.;
        assert!(ScenePlugin::new(moved).with_layout(&layout).is_err());
    }

    #[test]
    fn floor_plan_projects_a_ceiling_ap_to_its_horizontal_position() {
        let space = SpaceConfig::from_toml(
            r#"
origin = [10.0, -3.0, 4.0]
width = 5.0
depth = 4.0
height = 2.5
voxel_size = 0.5
access_points = [[11.0, 1.0, 6.5]]
"#,
        )
        .unwrap();
        let room = ScenePlugin::new(space).room;

        assert_eq!(room.footprint, Vec2::new(5.0, 4.0));
        assert_eq!(room.centre(), Vec3::new(2.5, 0.0, -2.0));
        let ap = room.devices.access_points[0].1;
        assert_eq!(ap, Vec3::new(1.0, 2.5, -4.0));
        assert_eq!(room.project_position(ap), [11.0, 1.0]);
        assert_eq!(room.height(), 2.5);
    }

    #[test]
    fn stale_trails_and_labels_are_removed_on_disconnect() {
        let room = ScenePlugin::new(
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap(),
        )
        .room;
        let mut app = App::new();
        app.insert_resource(room)
            .insert_resource(BridgeStats {
                connected: true,
                ..default()
            })
            .insert_resource(LatestTracks(vec![cc_core::Track {
                id: 7,
                timestamp: 100_000_000,
                position: cc_core::Position {
                    x: 1.0,
                    y: 2.0,
                    z: None,
                },
            }]))
            .init_resource::<Time>()
            .init_resource::<Theme>()
            .init_resource::<LatestOccupancy>()
            .init_resource::<LatestDiagnostics>()
            .init_resource::<TrackTrails>()
            .add_systems(Update, update_trails);
        app.update();
        assert!(
            app.world()
                .resource::<TrackTrails>()
                .active
                .contains_key(&7)
        );
        app.world_mut().resource_mut::<BridgeStats>().connected = false;
        app.update();
        assert!(app.world().resource::<TrackTrails>().active.is_empty());
    }

    #[test]
    fn grid_lines_follow_voxel_boundaries_inside_the_room() {
        assert_eq!(grid_lines(1.25, 0.5, 1).collect::<Vec<_>>(), [0.5, 1.0]);
        assert_eq!(grid_lines(1.0, 0.5, 1).collect::<Vec<_>>(), [0.5]);
        assert_eq!(grid_lines(100.0, 0.5, 1).next(), Some(1.5));
        assert!(grid_lines(100.0, 0.5, 1).count() <= 80);
        assert_eq!(grid_lines(3.0, 0.5, 2).collect::<Vec<_>>(), [1.0, 2.0]);
    }

    #[test]
    fn person_markers_follow_every_centroid_and_hide_for_empty_frames() {
        use crate::{bridge::PipelineOutput, fake_source::frame_outputs};
        use cc_mapping::VoxelGrid;

        let space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        let grid = VoxelGrid::new(&space).unwrap();
        let mut room = ScenePlugin::new(space).room;
        room.origin = [1.0, 0.0, 4.0];
        let mut feed = LatestOccupancy::default();
        assert_eq!(room.centroids(&feed, true).count(), 0);
        for tick in [0, 10] {
            let Some(PipelineOutput::Occupancy(mut frame)) =
                frame_outputs(&grid, tick).into_iter().next()
            else {
                panic!("expected an occupancy frame");
            };
            let person = &frame.centroids[0];
            let expected = Vec3::new((person.x - 1.0) as f32, 0.0, -person.y as f32);
            frame.centroids.push(cc_core::Position {
                x: 2.0,
                y: 1.0,
                z: None,
            });
            frame.centroids.push(cc_core::Position {
                x: f64::NAN,
                y: 0.0,
                z: None,
            });
            feed.0 = Some(frame);
            assert_eq!(
                room.centroids(&feed, true).collect::<Vec<_>>(),
                [expected, Vec3::new(1.0, 0.0, -1.0)]
            );
        }
        assert_eq!(room.centroids(&feed, false).count(), 0);
        feed.0.as_mut().unwrap().centroids.clear();
        assert_eq!(room.centroids(&feed, true).count(), 0);
    }

    #[test]
    fn display_interpolates_without_extrapolating_or_changing_measurements() {
        let mut theme = Theme::default();
        let mut trail = Trail::new(Vec3::ZERO, 0);
        trail.record(Vec3::X, 100_000_000, 1.0, &theme);
        assert_eq!(trail.latest, Vec3::X);
        assert!((trail.position(1.05, &theme).x - 0.5).abs() < 0.001);
        assert_eq!(trail.position(1.2, &theme), Vec3::X);
        theme.behaviour.reduced_motion = true;
        assert_eq!(trail.position(1.05, &theme), Vec3::X);
        theme.behaviour.reduced_motion = false;
        trail.record(Vec3::Z, 800_000_000, 1.8, &theme);
        assert_eq!(trail.position(1.8, &theme), Vec3::Z, "skip a stale gap");
        assert!(trail.history.is_empty());
    }

    #[test]
    fn trails_ignore_duplicate_ticks_and_trim_on_a_live_theme_change() {
        let mut theme = Theme::default();
        theme.behaviour.trail_frames = 2;
        let mut trail = Trail::new(Vec3::ZERO, 0);
        for i in [1, 2, 3, 3] {
            trail.record(Vec3::X * i as f32, i * 100_000_000, i as f64 / 10.0, &theme);
        }
        assert_eq!(trail.history, [Vec3::X, Vec3::X * 2.0]);
        theme.behaviour.trail_frames = 0;
        trail.record(Vec3::X * 3.0, 300_000_000, 0.31, &theme);
        assert!(trail.history.is_empty());
    }
}
