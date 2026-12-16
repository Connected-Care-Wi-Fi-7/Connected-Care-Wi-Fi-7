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

use crate::{scene::Room, theme::Theme};

/// Keeps the room's meshes, lights and lines out of the egui camera.
const LAYER: usize = 1;

/// Spawns the 3D room and renders it while the plan shows the 3D view.
pub struct RoomViewPlugin;

impl Plugin for RoomViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup).add_systems(Update, resize);
    }
}

/// The view state the plan panel reads and writes.
#[derive(Resource)]
pub(crate) struct RoomView {
    /// Show the 3D view instead of the 2D plan. 2D is the default.
    pub(crate) enabled: bool,
    /// Image size the panel wants, in physical pixels.
    pub(crate) size: UVec2,
    /// The rendered room, for egui.
    pub(crate) texture: egui::TextureId,
    image: Handle<Image>,
}

#[derive(Component)]
struct RoomCamera;

fn target(size: UVec2) -> Extent3d {
    Extent3d {
        width: size.x.max(1),
        height: size.y.max(1),
        ..default()
    }
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut textures: ResMut<EguiUserTextures>,
    room: Res<Room>,
    theme: Res<Theme>,
) {
    let mut image = Image::new_target_texture(1, 1, TextureFormat::Bgra8UnormSrgb, None);
    // The camera redraws every pixel each frame, so keep no CPU copy and do
    // not copy old pixels across a resize (render targets cannot be copied).
    image.data = None;
    image.copy_on_resize = false;
    let image = images.add(image);
    let view = RoomView {
        enabled: false,
        size: UVec2::ONE,
        texture: textures.add_image(EguiTextureHandle::Strong(image.clone())),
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
        RenderLayers::layer(LAYER),
    ));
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
