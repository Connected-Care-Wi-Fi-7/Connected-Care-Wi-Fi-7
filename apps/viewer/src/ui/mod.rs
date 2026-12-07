//! 2D user interface drawn with egui (ADR 0004) and styled by the theme (ADR 0006).
//!
//! [layout] draws the docked panels every frame: the top bar, the left
//! information panel and the right alert rail with telemetry. The map is the
//! rectangle left in the middle, and the 3D camera's viewport is set to it, so
//! no panel covers the map. See "Adding a panel" in `docs/VIEWER.md`.

mod alert_rail;
mod info_panel;
mod map_labels;
mod telemetry;
mod top_bar;
mod tuning;
mod widgets;

use bevy::{
    camera::{CameraOutputMode, CameraUpdateSystems, Viewport, visibility::RenderLayers},
    ecs::system::SystemParam,
    prelude::*,
    render::render_resource::BlendState,
    transform::TransformSystems,
    window::PrimaryWindow,
};
use bevy_egui::{
    EguiContexts, EguiGlobalSettings, EguiPlugin, EguiPostUpdateSet, EguiPrimaryContextPass,
    PrimaryEguiContext, egui,
};

use crate::{
    alarms::Alarms,
    bridge::{BridgeStats, FeedName, LatestOccupancy, LatestTracks},
    scene::Room,
    theme::{ApplyTheme, Theme, ThemeFile, fonts_ready},
};

/// Every panel the View menu can show or hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelId {
    /// Left panel: alert counts, people, access points, legend and heatmap scale.
    Information,
    /// Right rail: alert cards.
    Alerts,
    /// Right rail, below the alerts: feed and render telemetry.
    Telemetry,
    /// Floating theme tuning window (F12).
    Tuning,
}

impl PanelId {
    /// Every panel, in View menu order.
    pub const ALL: [Self; 4] = [
        Self::Information,
        Self::Alerts,
        Self::Telemetry,
        Self::Tuning,
    ];

    /// The name shown in the View menu.
    pub fn title(self) -> &'static str {
        match self {
            Self::Information => "Current information",
            Self::Alerts => "Alerts",
            Self::Telemetry => "Telemetry",
            Self::Tuning => "Theme tuning (F12)",
        }
    }
}

/// Which panels are shown.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct PanelVisibility {
    information: bool,
    alerts: bool,
    telemetry: bool,
    tuning: bool,
}

impl Default for PanelVisibility {
    fn default() -> Self {
        Self {
            information: true,
            alerts: true,
            telemetry: false,
            tuning: false,
        }
    }
}

impl PanelVisibility {
    fn slot(&mut self, id: PanelId) -> &mut bool {
        match id {
            PanelId::Information => &mut self.information,
            PanelId::Alerts => &mut self.alerts,
            PanelId::Telemetry => &mut self.telemetry,
            PanelId::Tuning => &mut self.tuning,
        }
    }

    /// Whether a panel is shown.
    pub fn is_open(&self, id: PanelId) -> bool {
        match id {
            PanelId::Information => self.information,
            PanelId::Alerts => self.alerts,
            PanelId::Telemetry => self.telemetry,
            PanelId::Tuning => self.tuning,
        }
    }

    /// Shows or hides a panel.
    pub fn set(&mut self, id: PanelId, open: bool) {
        *self.slot(id) = open;
    }

    /// Flips a panel between shown and hidden.
    pub fn toggle(&mut self, id: PanelId) {
        let slot = self.slot(id);
        *slot = !*slot;
    }
}

/// Who the screen is for. Care shows what a caregiver needs (FR-08);
/// Engineering adds telemetry.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewMode {
    /// Caregiver view.
    #[default]
    Care,
    /// Developer view with telemetry.
    Engineering,
}

/// Smoothed render rate in frames per second.
#[derive(Resource, Debug, Default)]
struct RenderRate(f32);

/// Draws the viewer's panels.
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        // The 3D camera renders only the map rectangle, so egui gets its own
        // full-window camera (as in bevy_egui's side_panel example).
        app.insert_resource(EguiGlobalSettings {
            auto_create_primary_context: false,
            ..default()
        })
        .add_plugins(EguiPlugin::default())
        .init_resource::<PanelVisibility>()
        .init_resource::<ViewMode>()
        .init_resource::<RenderRate>()
        .add_systems(Startup, spawn_ui_camera)
        .add_systems(Update, (toggle_tuning, measure_render_rate))
        .add_systems(
            EguiPrimaryContextPass,
            layout.after(ApplyTheme).run_if(fonts_ready),
        )
        .configure_sets(
            PostUpdate,
            EguiPostUpdateSet::EndPass
                .after(CameraUpdateSystems)
                .after(TransformSystems::Propagate),
        );
    }
}

fn spawn_ui_camera(mut commands: Commands) {
    commands.spawn((
        PrimaryEguiContext,
        Camera2d,
        RenderLayers::none(),
        Camera {
            order: 1,
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
    ));
}

fn toggle_tuning(keys: Res<ButtonInput<KeyCode>>, mut panels: ResMut<PanelVisibility>) {
    if keys.just_pressed(KeyCode::F12) {
        panels.toggle(PanelId::Tuning);
    }
}

fn measure_render_rate(time: Res<Time>, mut rate: ResMut<RenderRate>) {
    let delta = time.delta_secs();
    if delta > 0.0 {
        let fps = 1.0 / delta;
        rate.0 = if rate.0 <= 0.0 {
            fps
        } else {
            rate.0 * 0.95 + fps * 0.05
        };
    }
}

/// Read-only data the panels show.
#[derive(SystemParam)]
struct Feed<'w> {
    stats: Res<'w, BridgeStats>,
    occupancy: Res<'w, LatestOccupancy>,
    tracks: Res<'w, LatestTracks>,
    name: Res<'w, FeedName>,
    render_rate: Res<'w, RenderRate>,
    room: Res<'w, Room>,
    time: Res<'w, Time>,
}

/// State the panels change.
#[derive(SystemParam)]
struct ViewState<'w> {
    theme: ResMut<'w, Theme>,
    theme_file: ResMut<'w, ThemeFile>,
    panels: ResMut<'w, PanelVisibility>,
    mode: ResMut<'w, ViewMode>,
    alarms: ResMut<'w, Alarms>,
}

fn layout(
    mut contexts: EguiContexts,
    feed: Feed,
    mut view: ViewState,
    camera: Single<(&mut Camera, &GlobalTransform), With<Camera3d>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut tuning_status: Local<Option<String>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let ViewState {
        theme: live_theme,
        theme_file,
        panels,
        mode,
        alarms,
    } = &mut view;
    // Panels draw with a snapshot; the tuning window edits the live theme below.
    let theme = (**live_theme).clone();
    let session_ns = feed.occupancy.0.as_ref().map(|frame| frame.timestamp);
    let now = feed.time.elapsed_secs_f64();

    let mut root = egui::Ui::new(
        ctx.clone(),
        egui::Id::new("viewer-root"),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );

    let status = top_bar::Status {
        stats: &feed.stats,
        feed_name: feed.name.0,
        session_ns,
        theme_message: theme_file.message.as_deref(),
        alarms,
    };
    top_bar::show(&mut root, &theme, &status, mode, panels);

    if panels.is_open(PanelId::Information) {
        egui::Panel::left("information")
            .exact_size(theme.size.left_panel_width)
            .resizable(false)
            .frame(widgets::panel_frame(&theme))
            .show(&mut root, |ui| {
                info_panel::show(ui, &theme, &feed.room, &feed.tracks.0, alarms);
            });
    }

    let (show_alerts, show_telemetry) = (
        panels.is_open(PanelId::Alerts),
        panels.is_open(PanelId::Telemetry),
    );
    if show_alerts || show_telemetry {
        egui::Panel::right("alert-rail")
            .exact_size(theme.size.right_panel_width)
            .resizable(false)
            .frame(widgets::panel_frame(&theme))
            .show(&mut root, |ui| {
                if show_alerts {
                    let reserved = if show_telemetry {
                        theme.space(32.0)
                    } else {
                        0.0
                    };
                    let height = (ui.available_height() - reserved).max(theme.space(16.0));
                    alert_rail::show(ui, &theme, alarms, now, height);
                }
                if show_telemetry {
                    telemetry::show(
                        ui,
                        &theme,
                        &feed.stats,
                        session_ns,
                        feed.tracks.0.len(),
                        feed.render_rate.0,
                    );
                }
            });
    }

    let map_rect = root.available_rect_before_wrap();
    let (mut camera, transform) = camera.into_inner();
    let window_size = UVec2::new(window.physical_width(), window.physical_height());
    if let Some((position, size)) = map_viewport(map_rect, ctx.pixels_per_point(), window_size) {
        let unchanged = camera
            .viewport
            .as_ref()
            .is_some_and(|v| v.physical_position == position && v.physical_size == size);
        if !unchanged {
            camera.viewport = Some(Viewport {
                physical_position: position,
                physical_size: size,
                ..default()
            });
        }
    }

    let projection = map_labels::Projection {
        camera: &camera,
        transform,
        factor: window.scale_factor() / ctx.pixels_per_point(),
    };
    map_labels::show(
        &root.painter().with_clip_rect(map_rect),
        &theme,
        &projection,
        &feed.room,
        &feed.tracks.0,
    );

    alert_rail::popup(&ctx, &theme, alarms, now);

    let mut tuning_open = panels.is_open(PanelId::Tuning);
    if tuning_open {
        let mut draft = theme.clone();
        tuning::show(
            &ctx,
            &mut draft,
            theme_file,
            &mut tuning_open,
            &mut tuning_status,
        );
        if draft != theme {
            **live_theme = draft;
        }
        if !tuning_open {
            panels.set(PanelId::Tuning, false);
        }
    }
    Ok(())
}

/// Converts the map rectangle in egui points to a viewport in physical pixels,
/// clamped to the window. None if nothing of the map is visible.
fn map_viewport(rect: egui::Rect, pixels_per_point: f32, window: UVec2) -> Option<(UVec2, UVec2)> {
    let to_pixels = |points: f32, limit: u32| {
        let pixels = (points * pixels_per_point).round();
        if pixels.is_finite() {
            (pixels.max(0.0) as u32).min(limit)
        } else {
            0
        }
    };
    let (left, top) = (
        to_pixels(rect.min.x, window.x),
        to_pixels(rect.min.y, window.y),
    );
    let (right, bottom) = (
        to_pixels(rect.max.x, window.x),
        to_pixels(rect.max.y, window.y),
    );
    (right > left && bottom > top).then(|| {
        (
            UVec2::new(left, top),
            UVec2::new(right - left, bottom - top),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_viewport_scales_and_clamps_to_the_window() {
        let rect = egui::Rect::from_min_max(egui::pos2(260.0, 56.0), egui::pos2(800.0, 740.0));
        assert_eq!(
            map_viewport(rect, 1.5, UVec2::new(1680, 1110)),
            Some((UVec2::new(390, 84), UVec2::new(810, 1026)))
        );
        assert_eq!(
            map_viewport(rect, 2.0, UVec2::new(1000, 1000)),
            Some((UVec2::new(520, 112), UVec2::new(480, 888)))
        );
        let collapsed = egui::Rect::from_min_max(egui::pos2(300.0, 56.0), egui::pos2(300.0, 740.0));
        assert_eq!(map_viewport(collapsed, 1.0, UVec2::new(1120, 740)), None);
    }

    #[test]
    fn panels_toggle_independently() {
        let mut panels = PanelVisibility::default();
        assert!(panels.is_open(PanelId::Information));
        assert!(!panels.is_open(PanelId::Tuning));
        panels.toggle(PanelId::Tuning);
        panels.set(PanelId::Alerts, false);
        assert!(panels.is_open(PanelId::Tuning));
        assert!(!panels.is_open(PanelId::Alerts));
        assert!(panels.is_open(PanelId::Information));
        assert_eq!(PanelId::ALL.len(), 4);
    }

    #[test]
    fn f12_toggles_the_tuning_panel() {
        let mut app = App::new();
        app.init_resource::<PanelVisibility>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, toggle_tuning);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F12);
        app.update();
        assert!(
            app.world()
                .resource::<PanelVisibility>()
                .is_open(PanelId::Tuning)
        );
    }
}
