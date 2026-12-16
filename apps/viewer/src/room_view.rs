//! The 3D room view (#27). A Bevy camera renders the room into an image that
//! the floor plan panel shows, so the view uses the central panel bounds as
//! its viewport and menus and pop-ups still draw on top of it (ADR 0007).

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    prelude::*,
    render::render_resource::{Extent3d, TextureFormat},
};
use bevy_egui::{EguiTextureHandle, EguiUserTextures, egui};

use crate::{
    bridge::{BridgeStats, LatestOccupancy},
    scene::Room,
    theme::Theme,
};

/// Keeps the room's meshes, lights and lines out of the egui camera.
const LAYER: usize = 1;
/// Access point marker radius, in metres.
const AP_RADIUS: f32 = 0.12;
/// Opacity of occupied voxels, out of 255, so people inside stay visible.
const VOXEL_ALPHA: u8 = 90;

/// Spawns the 3D room and renders it while the plan shows the 3D view.
pub struct RoomViewPlugin;

impl Plugin for RoomViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<RoomGizmos>()
            .insert_resource(GlobalAmbientLight {
                brightness: 400.0,
                ..default()
            })
            .add_systems(Startup, (setup, keep_lines_in_3d))
            .add_systems(Update, (resize, recolour, outline, voxels));
    }
}

/// The view state the plan panel reads and writes.
#[derive(Resource)]
pub(crate) struct RoomView {
    /// Show the 3D view instead of the 2D plan. 2D is the default.
    pub(crate) enabled: bool,
    /// Image size the panel wants, in physical pixels.
    pub(crate) size: UVec2,
    /// Show occupied voxels (the plan's "Occupied cells" layer).
    pub(crate) cells: bool,
    /// The rendered room, for egui.
    pub(crate) texture: egui::TextureId,
    image: Handle<Image>,
    floor: Handle<StandardMaterial>,
    access_point: Handle<StandardMaterial>,
    voxel: Handle<StandardMaterial>,
    cube: Handle<Mesh>,
}

#[derive(Component)]
struct Voxel;

#[derive(Default, Reflect, GizmoConfigGroup)]
struct RoomGizmos;

#[derive(Component)]
struct RoomCamera;

fn target(size: UVec2) -> Extent3d {
    Extent3d {
        width: size.x.max(1),
        height: size.y.max(1),
        ..default()
    }
}

fn keep_lines_in_3d(mut gizmos: ResMut<GizmoConfigStore>) {
    gizmos.config_mut::<RoomGizmos>().0.render_layers = RenderLayers::layer(LAYER);
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut textures: ResMut<EguiUserTextures>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    room: Res<Room>,
    theme: Res<Theme>,
) {
    let layer = RenderLayers::layer(LAYER);
    let mut image = Image::new_target_texture(1, 1, TextureFormat::Bgra8UnormSrgb, None);
    // The camera redraws every pixel each frame, so keep no CPU copy and do
    // not copy old pixels across a resize (render targets cannot be copied).
    image.data = None;
    image.copy_on_resize = false;
    let image = images.add(image);
    let matte = |colour: Color| StandardMaterial {
        base_color: colour,
        perceptual_roughness: 1.0,
        reflectance: 0.1,
        ..default()
    };
    let view = RoomView {
        enabled: false,
        size: UVec2::ONE,
        cells: true,
        texture: textures.add_image(EguiTextureHandle::Strong(image.clone())),
        floor: materials.add(matte(theme.surface.panel.bevy())),
        access_point: materials.add(matte(theme.marker.access_point.bevy())),
        voxel: materials.add(StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            ..matte(theme.marker.person.bevy_alpha(VOXEL_ALPHA))
        }),
        cube: meshes.add(Cuboid::from_length(1.0)),
        image: image.clone(),
    };

    let centre = room.centre().with_y(room.height() * 0.5);
    let size = room.footprint();
    let distance = size.x.max(size.y).max(room.height()) * 1.6;
    let eye = centre + Quat::from_euler(EulerRot::YXZ, -0.6, -0.6, 0.0) * Vec3::Z * distance;
    commands.spawn((
        RoomCamera,
        Camera3d::default(),
        Camera {
            is_active: false,
            order: -1,
            clear_color: ClearColorConfig::Custom(theme.surface.raised.bevy()),
            ..default()
        },
        RenderTarget::Image(image.into()),
        // Keep theme colours close to their tokens, and avoid needing
        // Bevy's tone-mapping lookup tables.
        Tonemapping::None,
        DebandDither::Disabled,
        Transform::from_translation(eye).looking_at(centre, Vec3::Y),
        layer.clone(),
    ));
    commands.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(-1.0, 3.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y),
        layer.clone(),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(size.x, size.y))),
        MeshMaterial3d(view.floor.clone()),
        Transform::from_translation(room.centre()),
        layer.clone(),
    ));
    let marker = meshes.add(Sphere::new(AP_RADIUS));
    for &(_, ap) in &room.devices.access_points {
        commands.spawn((
            Mesh3d(marker.clone()),
            MeshMaterial3d(view.access_point.clone()),
            Transform::from_translation(ap),
            layer.clone(),
        ));
    }
    commands.insert_resource(view);
}

/// Follows the panel size and only renders while the 3D view is shown.
fn resize(
    view: Res<RoomView>,
    mut images: ResMut<Assets<Image>>,
    mut camera: Single<&mut Camera, With<RoomCamera>>,
) {
    let active = view.enabled && view.size.min_element() > 1;
    camera.is_active = active;
    let wanted = target(view.size);
    if active
        && images
            .get(&view.image)
            .is_some_and(|image| image.texture_descriptor.size != wanted)
        && let Some(mut image) = images.get_mut(&view.image)
    {
        image.texture_descriptor.size = wanted;
    }
}

/// Applies theme edits (F12) to the 3D view as they happen.
fn recolour(
    theme: Res<Theme>,
    view: Res<RoomView>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut camera: Single<&mut Camera, With<RoomCamera>>,
) {
    if !theme.is_changed() {
        return;
    }
    camera.clear_color = ClearColorConfig::Custom(theme.surface.raised.bevy());
    for (material, colour) in [
        (&view.floor, theme.surface.panel.bevy()),
        (&view.access_point, theme.marker.access_point.bevy()),
        (&view.voxel, theme.marker.person.bevy_alpha(VOXEL_ALPHA)),
    ] {
        if let Some(mut material) = materials.get_mut(material) {
            material.base_color = colour;
        }
    }
}

/// The room's walls and ceiling as an outline, so people inside stay visible.
fn outline(
    view: Res<RoomView>,
    room: Res<Room>,
    theme: Res<Theme>,
    mut gizmos: Gizmos<RoomGizmos>,
) {
    if !view.enabled {
        return;
    }
    let size = room.footprint();
    let height = room.height();
    gizmos.cube(
        Transform::from_translation(room.centre().with_y(height * 0.5))
            .with_scale(Vec3::new(size.x, height, size.y)),
        theme.line.strong.bevy(),
    );
}

/// Rebuilds the occupied voxels when a new occupancy frame arrives.
fn voxels(
    mut commands: Commands,
    view: Res<RoomView>,
    (room, occupancy, stats): (Res<Room>, Res<LatestOccupancy>, Res<BridgeStats>),
    old: Query<Entity, With<Voxel>>,
    mut shown: Local<bool>,
) {
    let show = view.enabled && view.cells && stats.positions_available();
    if !occupancy.is_changed() && show == *shown {
        return;
    }
    *shown = show;
    for entity in &old {
        commands.entity(entity).despawn();
    }
    let Some(frame) = occupancy.0.as_ref().filter(|_| show) else {
        return;
    };
    for (centre, size) in room.occupied_voxels(&frame.grid) {
        commands.spawn((
            Voxel,
            Mesh3d(view.cube.clone()),
            MeshMaterial3d(view.voxel.clone()),
            Transform::from_translation(centre).with_scale(size),
            RenderLayers::layer(LAYER),
        ));
    }
}
