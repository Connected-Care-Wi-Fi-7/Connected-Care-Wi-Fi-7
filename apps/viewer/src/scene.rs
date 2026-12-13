//! Room geometry in metres, and display-only history for the floor plan.
//! Coordinates stay independent of window pixels, the viewport and zoom.

use std::collections::{BTreeMap, VecDeque};

use bevy::prelude::*;
use cc_mapping::SpaceConfig;

use crate::{
    bridge::{BridgeStats, LatestOccupancy, LatestTracks},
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
    access_points: Vec<Vec3>,
    /// Configured receiver IDs and their positions, independent of tracking.
    pub(crate) receivers: Vec<(String, Vec3)>,
}

impl ScenePlugin {
    /// Prepares the room geometry in Bevy coordinates.
    pub fn new(space: SpaceConfig) -> Self {
        Self {
            room: Room {
                origin: space.origin,
                footprint: Vec2::new(space.width as f32, space.depth as f32),
                voxel_size: space.voxel_size,
                receivers: Vec::new(),
                access_points: space
                    .access_points
                    .iter()
                    .map(|&[x, y, _]| floor_position(x, y, space.origin))
                    .collect(),
            },
        }
    }

    /// Overlay receiver locations from the simulator's validated radio layout.
    /// Access points still come from the mapped space.
    pub fn with_layout(mut self, layout: &cc_sim::RadioLayout) -> anyhow::Result<Self> {
        for (id, [x, y, _]) in layout.receivers() {
            let p = self.room.floor_position(x, y);
            let size = self.room.footprint();
            anyhow::ensure!(
                (0.0..=size.x).contains(&p.x) && (-size.y..=0.0).contains(&p.z),
                "receiver {id:?} falls outside the configured floor plan"
            );
            self.room.receivers.push((id.to_owned(), p));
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

    /// Access points projected onto the floor plane, in configuration order.
    pub(crate) fn access_points(&self) -> &[Vec3] {
        &self.access_points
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

// Project +x is screen right and project +y is screen up.
fn floor_position(x: f64, y: f64, [ox, oy, _]: [f64; 3]) -> Vec3 {
    Vec3::new((x - ox) as f32, 0.0, (oy - y) as f32)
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

/// Current tracks in stable ID order, shared by the legend and plan.
#[derive(Resource, Debug, Default)]
pub(crate) struct TrackTrails(pub(crate) BTreeMap<u64, Trail>);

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
    stats: Res<BridgeStats>,
    room: Res<Room>,
    theme: Res<Theme>,
    time: Res<Time>,
    mut trails: ResMut<TrackTrails>,
) {
    if !stats.positions_available() {
        trails.0.clear();
        return;
    }
    if !tracks.is_changed() && !theme.is_changed() {
        return;
    }
    let now = time.elapsed_secs_f64();
    trails
        .0
        .retain(|id, _| tracks.0.iter().any(|t| t.id == *id));
    for track in &tracks.0 {
        let point = room.floor_position(track.position.x, track.position.y);
        if point.is_finite() {
            trails
                .0
                .entry(track.id)
                .or_insert_with(|| Trail::new(point, track.timestamp))
                .record(point, track.timestamp, now, &theme);
        } else {
            trails.0.remove(&track.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(room.access_points, [Vec3::new(1.0, 0.0, -4.0)]);
        assert_eq!(room.project_position(room.access_points[0]), [11.0, 1.0]);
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
    fn person_marker_follows_centroids_and_hides_for_empty_frames() {
        use crate::{bridge::PipelineOutput, fake_source::frame_outputs};
        use cc_mapping::VoxelGrid;

        let space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        let demo_grid = VoxelGrid::new(&space).unwrap();
        let mut app = App::new();
        app.insert_resource(Room {
            origin: [1.0, 0.0, 4.0],
            footprint: Vec2::new(5.0, 4.0),
            voxel_size: 0.5,
            access_points: Vec::new(),
        })
        .init_resource::<LatestOccupancy>()
        .insert_resource(BridgeStats {
            connected: true,
            ..default()
        })
        .add_systems(Update, update_person_marker);

        let marker = app
            .world_mut()
            .spawn((PersonMarker, Transform::default(), Visibility::Hidden))
            .id();
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(marker),
            Some(&Visibility::Hidden)
        );

        for tick in [0, 10] {
            let Some(PipelineOutput::Occupancy(frame)) =
                frame_outputs(&demo_grid, tick).into_iter().next()
            else {
                panic!("expected an occupancy frame");
            };
            let person = &frame.centroids[0];
            let expected = Vec3::new((person.x - 1.0) as f32, 5.0 * 0.023, -person.y as f32);
            app.world_mut().resource_mut::<LatestOccupancy>().0 = Some(frame);
            app.update();
            assert_eq!(
                app.world().get::<Visibility>(marker),
                Some(&Visibility::Visible)
            );
            assert_eq!(
                app.world().get::<Transform>(marker).unwrap().translation,
                expected
            );
        }

        app.world_mut().resource_mut::<BridgeStats>().connected = false;
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(marker),
            Some(&Visibility::Hidden)
        );

        app.world_mut().resource_mut::<BridgeStats>().connected = true;
        app.world_mut()
            .resource_mut::<LatestOccupancy>()
            .0
            .as_mut()
            .unwrap()
            .centroids
            .clear();
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(marker),
            Some(&Visibility::Hidden)
        );
    }
}
