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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_layout_preserves_panel_choices_when_resized() {
        let mut panels = PanelVisibility::default();
        let theme = Theme::default();
        assert!(!panels.visible(PanelId::Information, 800.0, &theme));
        assert!(panels.visible(PanelId::Alerts, 800.0, &theme));
        panels.set(PanelId::Information, true);
        assert!(panels.visible(PanelId::Information, 800.0, &theme));
        assert!(!panels.visible(PanelId::Alerts, 800.0, &theme));
        for panel in [PanelId::Information, PanelId::Alerts] {
            assert!(panels.visible(panel, 1280.0, &theme));
        }
        panels.expanded = true;
        panels.set(PanelId::Alerts, true);
        assert!(panels.visible(PanelId::Alerts, 640.0, &theme));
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
