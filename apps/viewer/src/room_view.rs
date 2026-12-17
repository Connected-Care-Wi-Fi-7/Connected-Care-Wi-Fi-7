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
    bridge::{BridgeStats, LatestOccupancy, LatestTracks},
    orbit::Orbit,
    pipeline_source::StageOverlay,
    scene::{Room, TrackTrails},
    theme::{Theme, track_colour},
};

/// Keeps the room's meshes, lights and lines out of the egui camera.
const LAYER: usize = 1;
/// Access point marker radius, in metres.
const AP_RADIUS: f32 = 0.12;
/// Receiver marker edge length, in metres.
const RECEIVER_SIZE: f32 = 0.16;
/// Person marker radius, in metres.
const PERSON_RADIUS: f32 = 0.18;
/// Radius of the stick from the floor up to a person's ball, in metres.
const STICK_RADIUS: f32 = 0.035;
/// Marker height for a person whose centroid height is unknown, in metres.
pub(crate) const PERSON_HEIGHT: f32 = 1.0;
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
            .add_systems(
                Update,
                (resize, recolour, outline, radios, voxels, people, markings),
            );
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
    /// Show movement trails (the plan's "Movement trails" layer).
    pub(crate) trails: bool,
    /// The camera position the panel has steered to, once it has one.
    pub(crate) orbit: Option<Orbit>,
    /// The rendered room, for egui.
    pub(crate) texture: egui::TextureId,
    image: Handle<Image>,
    floor: Handle<StandardMaterial>,
    access_point: Handle<StandardMaterial>,
    receiver: Handle<StandardMaterial>,
    voxel: Handle<StandardMaterial>,
    cube: Handle<Mesh>,
    person: Handle<Mesh>,
    stick: Handle<Mesh>,
    ap_mesh: Handle<Mesh>,
    receiver_mesh: Handle<Mesh>,
}

#[derive(Component)]
struct Voxel;

/// An access point or receiver marker.
#[derive(Component)]
struct Radio;

/// The ball or the stick of one track's marker.
#[derive(Component)]
struct PersonPart {
    id: u64,
    head: bool,
}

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
        trails: true,
        orbit: None,
        texture: textures.add_image(EguiTextureHandle::Strong(image.clone())),
        floor: materials.add(matte(theme.surface.panel.bevy())),
        access_point: materials.add(matte(theme.marker.access_point.bevy())),
        receiver: materials.add(matte(theme.marker.receiver.bevy())),
        voxel: materials.add(StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            ..matte(theme.marker.person.bevy_alpha(VOXEL_ALPHA))
        }),
        cube: meshes.add(Cuboid::from_length(1.0)),
        person: meshes.add(Sphere::new(PERSON_RADIUS)),
        stick: meshes.add(Cylinder::new(STICK_RADIUS, 1.0)),
        ap_mesh: meshes.add(Sphere::new(AP_RADIUS)),
        receiver_mesh: meshes.add(Cuboid::from_length(RECEIVER_SIZE)),
        image: image.clone(),
    };

    let size = room.footprint();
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
        Orbit::fit(&room).transform(),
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
    commands.insert_resource(view);
}

/// Follows the panel's size and orbit, and only renders while the 3D view
/// is shown.
fn resize(
    view: Res<RoomView>,
    mut images: ResMut<Assets<Image>>,
    camera: Single<(&mut Camera, &mut Transform), With<RoomCamera>>,
) {
    let (mut camera, mut transform) = camera.into_inner();
    let active = view.enabled && view.size.min_element() > 1;
    camera.is_active = active;
    if let Some(orbit) = view.orbit.filter(|_| active) {
        *transform = orbit.transform();
    }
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
        (&view.receiver, theme.marker.receiver.bevy()),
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

/// Access points and receivers at their mounting height. A real-stage
/// scenario brings its own radios, so they are rebuilt when it changes.
fn radios(
    mut commands: Commands,
    view: Res<RoomView>,
    (room, overlay): (Res<Room>, Res<StageOverlay>),
    old: Query<Entity, With<Radio>>,
) {
    if !(room.is_changed() || overlay.is_changed()) {
        return;
    }
    for entity in &old {
        commands.entity(entity).despawn();
    }
    let devices = overlay.devices(&room);
    let access_points = devices
        .access_points
        .iter()
        .map(|ap| (ap, &view.ap_mesh, &view.access_point));
    let receivers = (devices.receivers.iter()).map(|rx| (rx, &view.receiver_mesh, &view.receiver));
    for ((_, point), mesh, material) in access_points.chain(receivers) {
        commands.spawn((
            Radio,
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(*point),
            RenderLayers::layer(LAYER),
        ));
    }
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

/// Where a track's marker is drawn: the same smoothed floor position as the
/// 2D plan, raised to the centroid height when the source gives one.
pub(crate) fn track_position(id: u64, floor: Vec3, room: &Room, tracks: &LatestTracks) -> Vec3 {
    let height = tracks
        .0
        .iter()
        .find(|track| track.id == id)
        .and_then(|track| track.position.z)
        .map(|z| room.elevation(z))
        .filter(|height| height.is_finite())
        .unwrap_or(PERSON_HEIGHT);
    floor.with_y(height)
}

/// Where a part of a person's marker goes: the ball at the centroid, or the
/// stick from the floor up to it (the stick mesh is 1 m tall, centred).
fn part_transform(part: &PersonPart, top: Vec3) -> Transform {
    if part.head {
        Transform::from_translation(top)
    } else {
        let height = top.y.max(0.01);
        Transform::from_translation(top.with_y(height * 0.5))
            .with_scale(Vec3::new(1.0, height, 1.0))
    }
}

/// One ball on a stick per current track, in the track's colour.
fn people(
    mut commands: Commands,
    view: Res<RoomView>,
    (trails, tracks, room): (Res<TrackTrails>, Res<LatestTracks>, Res<Room>),
    (theme, time): (Res<Theme>, Res<Time>),
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut parts: Query<(Entity, &PersonPart, &mut Transform)>,
) {
    let now = time.elapsed_secs_f64();
    let mut placed = Vec::new();
    for (entity, part, mut transform) in &mut parts {
        match trails.active.get(&part.id) {
            Some(trail) => {
                let floor = trail.position(now, &theme);
                let top = track_position(part.id, floor, &room, &tracks);
                *transform = part_transform(part, top);
                placed.push(part.id);
            }
            None => commands.entity(entity).despawn(),
        }
    }
    for (&id, trail) in trails.active.iter().filter(|(id, _)| !placed.contains(id)) {
        let top = track_position(id, trail.position(now, &theme), &room, &tracks);
        let material = materials.add(StandardMaterial {
            base_color: track_colour(id).bevy(),
            perceptual_roughness: 1.0,
            ..default()
        });
        for (head, mesh) in [(true, &view.person), (false, &view.stick)] {
            let part = PersonPart { id, head };
            commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                part_transform(&part, top),
                part,
                RenderLayers::layer(LAYER),
            ));
        }
    }
}

/// Trails on the floor, and centroids that have no track ID yet.
fn markings(
    view: Res<RoomView>,
    (trails, room): (Res<TrackTrails>, Res<Room>),
    (occupancy, stats): (Res<LatestOccupancy>, Res<BridgeStats>),
    (theme, time): (Res<Theme>, Res<Time>),
    mut gizmos: Gizmos<RoomGizmos>,
) {
    if !view.enabled {
        return;
    }
    let now = time.elapsed_secs_f64();
    // Lift floor lines slightly so they do not flicker against the floor.
    let lift = Vec3::Y * 0.01;
    for (&id, trail) in &trails.active {
        let colour = track_colour(id).bevy();
        let floor = trail.position(now, &theme);
        if view.trails {
            let path = trail.history.iter().copied().chain([floor]);
            gizmos.linestrip(path.map(|point| point + lift), colour);
        }
    }
    let person = theme.marker.person.bevy();
    for centre in room.centroids(&occupancy, stats.positions_available()) {
        // As in the 2D plan, skip a centroid that is also a track's reading.
        if !trails.active.values().any(|trail| trail.latest == centre) {
            let top = centre.with_y(PERSON_HEIGHT);
            gizmos.sphere(Isometry3d::from_translation(top), PERSON_RADIUS, person);
            gizmos.line(centre + lift, top, person);
        }
    }
}
