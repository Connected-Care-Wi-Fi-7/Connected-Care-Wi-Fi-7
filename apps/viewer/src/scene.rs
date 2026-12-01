//! Top-down floor plan with access points.

use bevy::{camera::ScalingMode, core_pipeline::tonemapping::Tonemapping, prelude::*};
use cc_mapping::SpaceConfig;

const AP_RGB: [u8; 3] = [161, 203, 180];
const ROOM_RGB: [u8; 3] = [41, 45, 40];

/// Draws the configured space.
pub struct ScenePlugin {
    room: Room,
}

/// The configured room footprint in viewer coordinates.
#[derive(Clone, Resource)]
pub(crate) struct Room {
    footprint: Vec2,
    access_points: Vec<Vec3>,
}

impl ScenePlugin {
    /// Prepares the room geometry in Bevy coordinates.
    pub fn new(space: SpaceConfig) -> Self {
        Self {
            room: Room {
                footprint: Vec2::new(space.width as f32, space.depth as f32),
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
            .add_systems(Update, draw_room);
    }
}

impl Room {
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
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(width, thickness, depth))),
        MeshMaterial3d(materials.add(flat_material(Color::srgb_u8(
            ROOM_RGB[0],
            ROOM_RGB[1],
            ROOM_RGB[2],
        )))),
        Transform::from_translation(centre.with_y(-thickness * 0.5)),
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
}
