//! Top-down floor plan with access points, a person marker and track trails.
//! Every colour comes from the [Theme].

use std::collections::{HashMap, VecDeque};

use bevy::{camera::ScalingMode, core_pipeline::tonemapping::Tonemapping, prelude::*};
use cc_mapping::SpaceConfig;

use crate::{
    bridge::{BridgeStats, LatestOccupancy, LatestTracks},
    theme::{Theme, track_colour},
};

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

/// Scene materials whose colours follow the theme.
#[derive(Resource)]
struct SceneMaterials {
    floor: Handle<StandardMaterial>,
    person: Handle<StandardMaterial>,
    access_point: Handle<StandardMaterial>,
}

/// Recent floor positions of each track, oldest first.
#[derive(Resource, Debug, Default)]
struct TrackTrails(HashMap<u64, VecDeque<Vec3>>);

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
        app.insert_resource(self.room.clone())
            .init_resource::<TrackTrails>()
            .add_systems(Startup, setup)
            .add_systems(
                Update,
                (
                    sync_theme,
                    draw_room,
                    update_person_marker,
                    (update_trails, draw_trails).chain(),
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

    /// Maps a floor-plane point back to project x and y in metres.
    pub(crate) fn project_position(&self, point: Vec3) -> [f64; 2] {
        let [ox, oy, _] = self.origin;
        [f64::from(point.x) + ox, oy - f64::from(point.z)]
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
    theme: Res<Theme>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let centre = room.centre();
    let [width, depth] = room.footprint.to_array();
    let size = room.footprint.max_element();
    commands.spawn((
        Camera3d::default(),
        Tonemapping::Linear,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::AutoMin {
                min_width: width + size * 0.42,
                min_height: depth + size * 0.50,
            },
            far: size * 4.0,
            ..OrthographicProjection::default_3d()
        }),
        Transform::from_translation(centre.with_y(size * 2.0)).looking_at(centre, Vec3::NEG_Z),
    ));

    let thickness = size * 0.018;
    let floor = materials.add(flat_material(theme.surface.panel.bevy()));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(width, thickness, depth))),
        MeshMaterial3d(floor.clone()),
        Transform::from_translation(centre.with_y(-thickness * 0.5)),
    ));

    let radius = room.person_marker_radius();
    let person = materials.add(flat_material(theme.marker.person.bevy()));
    commands.spawn((
        PersonMarker,
        Mesh3d(meshes.add(Cylinder::new(radius, radius * 0.2))),
        MeshMaterial3d(person.clone()),
        Transform::default(),
        Visibility::Hidden,
    ));

    let access_point = materials.add(flat_material(theme.marker.access_point.bevy()));
    if !room.access_points.is_empty() {
        let marker = meshes.add(Cuboid::from_size(Vec3::new(1.0, 0.16, 1.0) * size * 0.028));
        for &position in &room.access_points {
            commands.spawn((
                Mesh3d(marker.clone()),
                MeshMaterial3d(access_point.clone()),
                Transform::from_translation(position.with_y(size * 0.006))
                    .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_4)),
            ));
        }
    }
    commands.insert_resource(SceneMaterials {
        floor,
        person,
        access_point,
    });
}

/// Applies theme changes to the clear colour and the scene materials.
fn sync_theme(
    theme: Res<Theme>,
    scene: Option<Res<SceneMaterials>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut clear: ResMut<ClearColor>,
) {
    if !theme.is_changed() {
        return;
    }
    clear.0 = theme.surface.canvas.bevy();
    let Some(scene) = scene else {
        return;
    };
    for (handle, colour) in [
        (&scene.floor, theme.surface.panel),
        (&scene.person, theme.marker.person),
        (&scene.access_point, theme.marker.access_point),
    ] {
        if let Some(mut material) = materials.get_mut(handle) {
            material.base_color = colour.bevy();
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

fn draw_room(room: Res<Room>, theme: Res<Theme>, mut gizmos: Gizmos) {
    let [width, depth] = room.footprint.to_array();
    let size = width.max(depth);
    let floor = size * 0.00015;
    let edge = theme.line.strong.bevy();
    let corners = [
        Vec3::new(0.0, floor, 0.0),
        Vec3::new(width, floor, 0.0),
        Vec3::new(width, floor, -depth),
        Vec3::new(0.0, floor, -depth),
    ];
    gizmos.linestrip(corners.into_iter().chain([corners[0]]), edge);

    let grid = theme.line.subtle.bevy();
    let every = theme.behaviour.grid_every;
    for x in grid_lines(width, room.voxel_size, every) {
        gizmos.line(Vec3::new(x, floor, 0.0), Vec3::new(x, floor, -depth), grid);
    }
    for y in grid_lines(depth, room.voxel_size, every) {
        gizmos.line(Vec3::new(0.0, floor, -y), Vec3::new(width, floor, -y), grid);
    }
}

fn grid_lines(extent: f32, voxel_size: f64, every: u32) -> impl Iterator<Item = f32> {
    let cells = (f64::from(extent) / voxel_size).ceil() as usize;
    // Thin dense grids without moving any line off a voxel boundary.
    let stride = cells.div_ceil(80).max(every as usize).max(1);
    (stride..cells)
        .step_by(stride)
        .map(move |index| (index as f64 * voxel_size) as f32)
        .filter(move |&position| position < extent)
}

fn update_person_marker(
    room: Res<Room>,
    occupancy: Res<LatestOccupancy>,
    stats: Res<BridgeStats>,
    marker: Single<(&mut Transform, &mut Visibility), With<PersonMarker>>,
) {
    let (mut transform, mut visibility) = marker.into_inner();
    if !stats.connected {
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

/// Keeps the last `behaviour.trail_frames` positions of every current track.
fn update_trails(
    tracks: Res<LatestTracks>,
    room: Res<Room>,
    theme: Res<Theme>,
    mut trails: ResMut<TrackTrails>,
) {
    if !tracks.is_changed() && !theme.is_changed() {
        return;
    }
    let keep = theme.behaviour.trail_frames as usize + 1;
    trails
        .0
        .retain(|id, _| tracks.0.iter().any(|track| track.id == *id));
    for track in &tracks.0 {
        let (x, y) = (track.position.x, track.position.y);
        let trail = trails.0.entry(track.id).or_default();
        if tracks.is_changed() && x.is_finite() && y.is_finite() {
            trail.push_back(room.floor_position(x, y));
        }
        while trail.len() > keep {
            trail.pop_front();
        }
    }
}

/// Draws each trail in its Okabe–Ito track colour, with an outlined ring at
/// the newest position so light colours still reach 3:1 contrast.
fn draw_trails(trails: Res<TrackTrails>, room: Res<Room>, theme: Res<Theme>, mut gizmos: Gizmos) {
    let lift = room.footprint.max_element() * 0.001;
    let radius = room.person_marker_radius() * 1.5;
    let flat = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    for (&id, trail) in &trails.0 {
        let colour = track_colour(id).bevy();
        gizmos.linestrip(trail.iter().map(|p| p.with_y(lift)), colour);
        if let Some(&head) = trail.back() {
            let centre = Isometry3d::new(head.with_y(lift), flat);
            gizmos.circle(centre, radius, colour);
            gizmos.circle(centre, radius * 1.15, theme.text.primary.bevy());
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
