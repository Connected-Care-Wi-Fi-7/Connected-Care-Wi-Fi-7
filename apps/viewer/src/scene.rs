//! Top-down floor plan with access points, occupied voxels, and track trails.

use bevy::{camera::ScalingMode, core_pipeline::tonemapping::Tonemapping, prelude::*};
use cc_core::{OccupancyGrid, OccupancyState};
use cc_mapping::SpaceConfig;

use crate::{
    bridge::{BridgeStats, LatestOccupancy},
    track_trails::TrackTrails,
};

pub(crate) const AP_RGB: [u8; 3] = [161, 203, 180];
pub(crate) const PERSON_RGB: [u8; 3] = [255, 157, 125];
pub(crate) const OCCUPIED_RGB: [u8; 3] = [128, 185, 241];
const ROOM_RGB: [u8; 3] = [41, 45, 40];

/// Draws the configured space and its latest person position.
pub struct ScenePlugin {
    room: Room,
}

/// The configured room footprint in viewer coordinates.
#[derive(Clone, Resource)]
pub(crate) struct Room {
    origin: [f64; 3],
    footprint: Vec2,
    voxel_size: f64,
    access_points: Vec<Vec3>,
}

#[derive(Component)]
struct PersonMarker;

impl ScenePlugin {
    /// Prepares the room geometry in Bevy coordinates.
    pub fn new(space: SpaceConfig) -> Self {
        Self {
            room: Room {
                origin: space.origin,
                footprint: Vec2::new(space.width as f32, space.depth as f32),
                voxel_size: space.voxel_size,
                access_points: space
                    .access_points
                    .iter()
                    .map(|&[x, y, _]| floor_position(x, y, space.origin))
                    .collect(),
            },
        }
    }
}

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(Color::srgb_u8(27, 30, 27)))
            .insert_resource(self.room.clone())
            .add_systems(Startup, setup)
            .add_systems(
                Update,
                (
                    draw_room,
                    draw_occupied_voxels,
                    draw_track_trails,
                    update_person_marker,
                ),
            );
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

    /// Maps a project position in metres to the floor plane.
    pub(crate) fn floor_position(&self, x: f64, y: f64) -> Vec3 {
        floor_position(x, y, self.origin)
    }

    fn person_marker_radius(&self) -> f32 {
        self.footprint.max_element() * 0.023
    }

    fn centre(&self) -> Vec3 {
        Vec3::new(self.footprint.x * 0.5, 0.0, -self.footprint.y * 0.5)
    }
}

// Project +x is screen right and project +y is screen up.
fn floor_position(x: f64, y: f64, [ox, oy, _]: [f64; 3]) -> Vec3 {
    Vec3::new((x - ox) as f32, 0.0, (oy - y) as f32)
}

fn setup(
    mut commands: Commands,
    room: Res<Room>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let centre = room.centre();
    let [width, depth] = room.footprint.to_array();
    let size = room.footprint.max_element();
    let altitude = size * 2.0;
    commands.spawn((
        Camera3d::default(),
        Tonemapping::Linear,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::AutoMin {
                min_width: width + size * 0.42,
                min_height: depth + size * 0.50,
            },
            far: altitude + size * 2.0,
            ..OrthographicProjection::default_3d()
        }),
        Transform::from_translation(centre.with_y(altitude)).looking_at(centre, Vec3::NEG_Z),
    ));

    let thickness = size * 0.018;
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(width, thickness, depth))),
        MeshMaterial3d(materials.add(flat_material(Color::srgb_u8(
            ROOM_RGB[0],
            ROOM_RGB[1],
            ROOM_RGB[2],
        )))),
        Transform::from_translation(centre.with_y(-thickness * 0.5)),
    ));

    let radius = room.person_marker_radius();
    let [red, green, blue] = PERSON_RGB;
    let person = materials.add(flat_material(Color::srgb_u8(red, green, blue)));
    commands.spawn((
        PersonMarker,
        Mesh3d(meshes.add(Cylinder::new(radius, radius * 0.2))),
        MeshMaterial3d(person),
        Transform::default(),
        Visibility::Hidden,
    ));

    if !room.access_points.is_empty() {
        let marker = meshes.add(Cuboid::from_size(Vec3::new(1.0, 0.16, 1.0) * size * 0.028));
        let [red, green, blue] = AP_RGB;
        let material = materials.add(flat_material(Color::srgb_u8(red, green, blue)));
        for &position in &room.access_points {
            commands.spawn((
                Mesh3d(marker.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(position.with_y(size * 0.006))
                    .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_4)),
            ));
        }
    }
}

fn flat_material(color: Color) -> StandardMaterial {
    StandardMaterial {
        base_color: color,
        unlit: true,
        ..default()
    }
}

fn draw_room(room: Res<Room>, mut gizmos: Gizmos) {
    let [width, depth] = room.footprint.to_array();
    let size = width.max(depth);
    let floor = size * 0.00015;
    let edge = Color::srgb_u8(148, 165, 149);
    let corners = [
        Vec3::new(0.0, floor, 0.0),
        Vec3::new(width, floor, 0.0),
        Vec3::new(width, floor, -depth),
        Vec3::new(0.0, floor, -depth),
    ];
    gizmos.linestrip(corners.into_iter().chain([corners[0]]), edge);

    let grid = Color::srgba(0.65, 0.72, 0.65, 0.24);
    for x in grid_lines(width, room.voxel_size) {
        gizmos.line(Vec3::new(x, floor, 0.0), Vec3::new(x, floor, -depth), grid);
    }
    for y in grid_lines(depth, room.voxel_size) {
        gizmos.line(Vec3::new(0.0, floor, -y), Vec3::new(width, floor, -y), grid);
    }
}

fn grid_lines(extent: f32, voxel_size: f64) -> impl Iterator<Item = f32> {
    let cells = (f64::from(extent) / voxel_size).ceil() as usize;
    // Thin dense grids without moving any line off a voxel boundary.
    let stride = cells.div_ceil(80).max(1);
    (stride..cells)
        .step_by(stride)
        .map(move |index| (index as f64 * voxel_size) as f32)
        .filter(move |&position| position < extent)
}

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

fn draw_occupied_voxels(
    room: Res<Room>,
    occupancy: Res<LatestOccupancy>,
    stats: Res<BridgeStats>,
    mut outlines: Local<Vec<Rect>>,
    mut gizmos: Gizmos,
) {
    if occupancy.is_changed() || room.is_changed() {
        outlines.clear();
        if let Some(frame) = &occupancy.0 {
            outlines.extend(occupied_floor_cells(&frame.grid, room.origin));
        }
    }
    if !stats.shows_occupancy() {
        return;
    }
    let [red, green, blue] = OCCUPIED_RGB;
    let color = Color::srgb_u8(red, green, blue);
    let elevation = room.footprint.max_element() * 0.00030;
    for cell in outlines.iter() {
        let [left, near] = cell.min.to_array();
        let [right, far] = cell.max.to_array();
        let corners = [
            Vec3::new(left, elevation, -near),
            Vec3::new(right, elevation, -near),
            Vec3::new(right, elevation, -far),
            Vec3::new(left, elevation, -far),
        ];
        gizmos.linestrip(corners.into_iter().chain([corners[0]]), color);
    }
}

fn draw_track_trails(
    room: Res<Room>,
    stats: Res<BridgeStats>,
    trails: Res<TrackTrails>,
    mut gizmos: Gizmos,
) {
    if !stats.shows_occupancy() {
        return;
    }
    let [red, green, blue] = PERSON_RGB;
    let color = Color::srgba_u8(red, green, blue, 160);
    for path in trails.paths() {
        gizmos.linestrip(
            path.map(|[x, y]| room.floor_position(x, y).with_y(0.01)),
            color,
        );
    }
}

fn update_person_marker(
    room: Res<Room>,
    occupancy: Res<LatestOccupancy>,
    stats: Res<BridgeStats>,
    marker: Single<(&mut Transform, &mut Visibility), With<PersonMarker>>,
) {
    let (mut transform, mut visibility) = marker.into_inner();
    if !stats.shows_occupancy() {
        *visibility = Visibility::Hidden;
        return;
    }

    let Some(person) = occupancy
        .0
        .as_ref()
        .and_then(|frame| frame.centroids.first())
        .filter(|person| person.x.is_finite() && person.y.is_finite())
    else {
        *visibility = Visibility::Hidden;
        return;
    };

    transform.translation = room
        .floor_position(person.x, person.y)
        .with_y(room.person_marker_radius());
    *visibility = Visibility::Visible;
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
    }

    #[test]
    fn grid_lines_follow_voxel_boundaries_inside_the_room() {
        assert_eq!(grid_lines(1.25, 0.5).collect::<Vec<_>>(), [0.5, 1.0]);
        assert_eq!(grid_lines(1.0, 0.5).collect::<Vec<_>>(), [0.5]);
        assert_eq!(grid_lines(100.0, 0.5).next(), Some(1.5));
        assert!(grid_lines(100.0, 0.5).count() <= 80);
    }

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
    fn ground_truth_walk_reaches_the_marker_and_keeps_the_final_pose() {
        use std::{
            path::Path,
            thread,
            time::{Duration, Instant},
        };

        use crate::{
            bridge::{BridgePlugin, LatestTracks, ReplayStatus},
            ground_truth::GroundTruthFeed,
        };

        let config = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/ground-truth.example.toml"
        ));
        let (space, feed) = GroundTruthFeed::open(config).unwrap();
        let room = ScenePlugin::new(space).room;
        let mut app = App::new();
        app.add_plugins(BridgePlugin)
            .insert_non_send(feed)
            .insert_resource(room)
            .add_systems(Update, update_person_marker);
        let marker = app
            .world_mut()
            .spawn((PersonMarker, Transform::default(), Visibility::Hidden))
            .id();

        let started = Instant::now();
        let deadline = started + Duration::from_secs(10);
        loop {
            app.update();
            let stats = app.world().resource::<BridgeStats>();
            if stats.replay == ReplayStatus::Finished {
                assert_eq!(stats.frames, 120);
                assert!(!stats.connected);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "ground-truth replay did not finish"
            );
            thread::sleep(Duration::from_millis(1));
        }
        app.update();

        let world = app.world();
        let frame = world.resource::<LatestOccupancy>().0.as_ref().unwrap();
        assert_eq!(frame.timestamp, 3_966_666_666);
        assert!(started.elapsed() >= Duration::from_nanos(frame.timestamp));
        assert_eq!(frame.centroids.len(), 1);
        assert_eq!(frame.centroids[0].x, 3.5);
        let outlines: Vec<_> = occupied_floor_cells(&frame.grid, [0.0; 3]).collect();
        assert_eq!(outlines, [Rect::new(3.5, 1.5, 4.0, 2.0)]);
        assert_eq!(world.get::<Visibility>(marker), Some(&Visibility::Visible));
        let translation = world.get::<Transform>(marker).unwrap().translation;
        assert_eq!(translation.x, 3.5);
        assert!((translation.z + 1.966_666_7).abs() < 1e-6);
        let tracks = &world.resource::<LatestTracks>().0;
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 1);
        assert_eq!(tracks[0].timestamp, frame.timestamp);
        assert_eq!(tracks[0].position.y, frame.centroids[0].y);
        let trails = world.resource::<TrackTrails>();
        assert_eq!(
            trails.paths().count(),
            0,
            "finished replay should clear trails"
        );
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
