//! Dock the viewer around one central floor plan. The map and labels share
//! the same clipped, logical-point viewport on all display scales (ADR 0007).

mod alert_rail;
mod alerts;
mod icons;
mod info_panel;
#[cfg(test)]
mod interaction_tests;
mod map_labels;
mod overlays;
mod plan;
mod telemetry;
mod top_bar;
mod tuning;
mod widgets;

use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    ecs::system::SystemParam,
    prelude::*,
};
use bevy_egui::{
    EguiContexts, EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext, egui,
};

use crate::{
    alert_log::AlertLog,
    bridge::{
        BridgeStats, FeedName, LatestDiagnostics, LatestOccupancy, LatestTracks, StageLatency,
    },
    dashboard_sink::AlertConfirmations,
    pipeline_source::StageOverlay,
    room_view::RoomView,
    scenario::Scenarios,
    scene::{Devices, Room, TrackTrails},
    telemetry::InputRate,
    theme::{ApplyTheme, Theme, ThemeFile, fonts_ready},
};

/// Every panel the View menu can show or hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelId {
    /// Left panel: alert counts, people, access points and legend.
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
    expanded: bool,
    prefer_info: bool,
}

impl Default for PanelVisibility {
    fn default() -> Self {
        Self {
            information: true,
            alerts: true,
            telemetry: false,
            tuning: false,
            expanded: false,
            prefer_info: false,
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
        if open && id != PanelId::Tuning {
            self.expanded = false;
            self.prefer_info = id == PanelId::Information;
        }
    }

    /// Flips a panel between shown and hidden.
    pub fn toggle(&mut self, id: PanelId) {
        self.set(id, !self.is_open(id));
    }

    fn restore(&mut self) {
        self.information = true;
        self.alerts = true;
        self.expanded = false;
        self.prefer_info = false;
    }

    // At laptop widths keep a usable plan and the last requested side.
    // Growing the window restores both without changing anyone's choices.
    fn visible(&self, id: PanelId, width: f32, theme: &Theme) -> bool {
        if id == PanelId::Tuning {
            return self.tuning;
        }
        if self.expanded || !self.is_open(id) {
            return false;
        }
        if !compact(width, theme) || !self.information || !(self.alerts || self.telemetry) {
            return true;
        }
        (id == PanelId::Information) == self.prefer_info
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

fn compact(width: f32, theme: &Theme) -> bool {
    width < 850.0 + theme.inset() * 4.0
}

/// Owns the single camera used for the native floor plan and all controls.
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        // The egui camera is named below. Left on, bevy_egui would also give
        // the 3D room camera a primary context when both spawn together.
        app.insert_resource(EguiGlobalSettings {
            auto_create_primary_context: false,
            ..default()
        })
        .add_plugins(EguiPlugin::default());
        init_resources(app);
        app.add_systems(Startup, |mut commands: Commands| {
            commands.spawn((Camera2d, Msaa::Off, PrimaryEguiContext));
        })
        .add_systems(Update, toggle_tuning)
        .add_systems(
            EguiPrimaryContextPass,
            layout.after(ApplyTheme).run_if(fonts_ready),
        );
    }
}

/// Resources the dashboard reads that no other plugin is sure to provide.
fn init_resources(app: &mut App) {
    app.init_resource::<PanelVisibility>()
        .init_resource::<ViewMode>()
        // Only real-stage launches fill it; the walking demo has none.
        .init_resource::<StageOverlay>();
}

fn toggle_tuning(keys: Res<ButtonInput<KeyCode>>, mut panels: ResMut<PanelVisibility>) {
    if keys.just_pressed(KeyCode::F12) {
        panels.toggle(PanelId::Tuning);
    }
}

#[derive(SystemParam)]
struct Feed<'w> {
    stats: Res<'w, BridgeStats>,
    occupancy: Res<'w, LatestOccupancy>,
    tracks: Res<'w, LatestTracks>,
    trails: Res<'w, TrackTrails>,
    name: Res<'w, FeedName>,
    input_rate: Res<'w, InputRate>,
    stage_latency: Res<'w, StageLatency>,
    pipeline: Res<'w, LatestDiagnostics>,
    overlay: Res<'w, StageOverlay>,
    diagnostics: Res<'w, DiagnosticsStore>,
    room: Res<'w, Room>,
    time: Res<'w, Time>,
    confirmations: Option<Res<'w, AlertConfirmations>>,
}

impl Feed<'_> {
    fn devices(&self) -> &Devices {
        self.overlay.devices.as_ref().unwrap_or(&self.room.devices)
    }

    fn render_fps(&self) -> Option<f64> {
        self.diagnostics
            .get(&FrameTimeDiagnosticsPlugin::FPS)
            .and_then(|d| d.smoothed())
    }
    fn session_ns(&self) -> Option<u64> {
        self.occupancy.0.as_ref().map(|frame| frame.timestamp)
    }
}

#[derive(SystemParam)]
struct ViewState<'w> {
    theme: ResMut<'w, Theme>,
    file: ResMut<'w, ThemeFile>,
    panels: ResMut<'w, PanelVisibility>,
    mode: ResMut<'w, ViewMode>,
    log: ResMut<'w, AlertLog>,
    scenarios: Option<ResMut<'w, Scenarios>>,
    room_view: Option<ResMut<'w, RoomView>>,
}

#[derive(Default)]
struct Controls {
    plan: plan::Plan,
    rail: alert_rail::Rail,
    tuning_status: Option<String>,
}

fn layout(
    mut contexts: EguiContexts,
    feed: Feed,
    mut view: ViewState,
    mut controls: Local<Controls>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut root = egui::Ui::new(
        ctx.clone(),
        egui::Id::new("viewer-root"),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    dashboard(&mut root, &feed, &mut view, &mut controls);
    Ok(())
}

fn dashboard(root: &mut egui::Ui, feed: &Feed, view: &mut ViewState, controls: &mut Controls) {
    let ViewState {
        theme,
        file,
        panels,
        mode,
        log,
        scenarios,
        room_view,
    } = view;
    let width = root.available_width();
    let now = feed.time.elapsed_secs_f64();
    root.painter()
        .rect_filled(root.max_rect(), 0.0, theme.surface.canvas.egui());
    let status = top_bar::Status {
        stats: &feed.stats,
        feed_name: feed.name.0,
        session_ns: feed.session_ns(),
        theme_message: file.message.as_deref(),
        alarms: log,
    };
    if top_bar::show(root, theme, &status, mode, panels, scenarios.as_deref_mut()) {
        controls.rail.show_open();
    }
    let gap = if width < 1100.0 {
        theme.space(1.5).clamp(8.0, 14.0)
    } else {
        theme.inset()
    };
    let gap = gap.round();
    let bounds = root.available_rect_before_wrap().shrink(gap);
    if !bounds.is_positive() {
        return;
    }
    let mut content = root.new_child(egui::UiBuilder::new().max_rect(bounds));
    let ui = &mut content;
    ui.set_clip_rect(bounds);
    let mut left = panels.visible(PanelId::Information, width, theme);
    let alerts = panels.visible(PanelId::Alerts, width, theme);
    let telemetry = panels.visible(PanelId::Telemetry, width, theme);
    let mut right = alerts || telemetry;
    let small = compact(width, theme);
    let side_space = width
        - gap * 4.0
        - if small {
            width * 0.38
        } else {
            (width * 0.44).clamp(340.0, 640.0)
        };
    let right_w = theme
        .size
        .right_panel_width
        .min(if small {
            side_space
        } else {
            side_space - 240.0
        })
        .max(240.0);
    let left_w = theme
        .size
        .left_panel_width
        .min(if small {
            side_space
        } else {
            side_space - right_w
        })
        .max(200.0);

    let info = egui::Panel::left("information")
        .exact_size(left_w.round() + gap)
        .resizable(false)
        .show_separator_line(false)
        .frame(widgets::panel_frame(theme).outer_margin(egui::Margin {
            right: widgets::margin(gap),
            ..default()
        }));
    let info_content =
        |ui: &mut egui::Ui| info_panel::show(ui, theme, feed, log, &mut controls.plan, **mode);
    if small {
        if left {
            info.show(ui, info_content);
        }
    } else {
        info.show_collapsible(ui, &mut left, info_content);
    }

    let mut drawn = None;
    let side = egui::Panel::right("alert-rail")
        .exact_size(right_w.round() + gap)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: widgets::margin(gap),
            ..default()
        }));
    let rail_content = |ui: &mut egui::Ui| {
        let rect = ui.max_rect();
        let mut paint_alerts =
            |ui: &mut egui::Ui, area, rail: &mut alert_rail::Rail, log: &mut AlertLog| {
                panel_at(ui, theme, area, "alert-feed", |ui| {
                    let open = ui.clip_rect().expand(0.5).contains_rect(ui.max_rect())
                        && !ui.is_sizing_pass();
                    let cards = rail.show(ui, theme, log, now);
                    if open {
                        drawn = Some(cards);
                    }
                });
            };
        let desired = telemetry::height(theme);
        let t = ui
            .ctx()
            .animate_bool_responsive(egui::Id::new("telemetry"), telemetry);
        let rail = &mut controls.rail;
        if alerts && telemetry && rect.height() < alert_rail::minimum_height(theme) + gap + desired
        {
            let summary = theme.control() + theme.space(2.0).clamp(12.0, 24.0);
            if rail.metrics_expanded {
                let header = rect.with_max_y(rect.top() + summary);
                let count = format!("{} open", log.unacknowledged());
                if disclosure(ui, theme, header, PanelId::Alerts, &count) {
                    rail.show_open();
                }
                let metrics = rect.with_min_y(header.bottom() + gap);
                panel_at(ui, theme, metrics, "telemetry", |ui| {
                    telemetry::show(ui, theme, feed, log)
                });
            } else {
                let footer = rect.with_min_y(rect.bottom() - summary);
                paint_alerts(ui, rect.with_max_y(footer.top() - gap), rail, log);
                let latency = telemetry::millis(feed.stats.state_latency);
                if disclosure(ui, theme, footer, PanelId::Telemetry, &latency) {
                    rail.metrics_expanded = true;
                }
            }
            return;
        }
        let reserved = if alerts {
            (desired + gap) * t
        } else {
            rect.height()
        };
        if alerts {
            let alert_rect = rect.with_max_y(rect.bottom() - reserved);
            paint_alerts(ui, alert_rect, rail, log);
        }
        if t > 0.0 && reserved > gap {
            let area = rect.with_min_y(rect.bottom() - reserved + if alerts { gap } else { 0.0 });
            let mut clip = ui.new_child(egui::UiBuilder::new().max_rect(area));
            clip.shrink_clip_rect(area);
            let full = area.with_max_y(area.top() + desired.max(area.height()));
            panel_at(&mut clip, theme, full, "telemetry", |ui| {
                telemetry::show(ui, theme, feed, log)
            });
        }
    };
    if small {
        if right {
            side.show(ui, rail_content);
        }
    } else {
        side.show_collapsible(ui, &mut right, rail_content);
    }

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            let plan = &mut controls.plan;
            plan.room_texture = room_view.as_deref().map(|view| view.texture);
            plan.show(ui, theme, feed, log, panels, **mode);
            if let Some(view) = room_view.as_deref_mut() {
                view.enabled = plan.three_d;
                view.size = plan.room_size;
                view.cells = plan.cells;
                view.trails = plan.trails;
                view.orbit = plan.orbit;
            }
        });

    if panels.tuning {
        let mut draft = (**theme).clone();
        tuning::show(
            root.ctx(),
            &mut draft,
            file,
            &mut panels.tuning,
            &mut controls.tuning_status,
        );
        if draft != **theme {
            **theme = draft;
        }
    }
    alerts::popup(
        root.ctx(),
        theme,
        log,
        now,
        feed.name.0,
        panels,
        &mut controls.rail,
    );
    if let Some(confirmations) = &feed.confirmations
        && !root.ctx().will_discard()
    {
        confirmations.set_panel_open(drawn.is_some());
        if let Some(drawn) = drawn {
            for id in log.confirm_drawn(&drawn) {
                confirmations.confirm(id);
            }
        }
    }
}

/// The other pane stays one click away when there is too little height
/// to fit both the metrics and a complete alert.
fn disclosure(ui: &egui::Ui, theme: &Theme, area: egui::Rect, panel: PanelId, value: &str) -> bool {
    use crate::theme::TypeStep;
    use egui::{Align2, Sense, Stroke, StrokeKind, vec2};
    let response = ui
        .interact(area, ui.id().with(("expand", panel)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = widgets::feedback(ui, theme, &response, panel.title());
    let p = ui.painter();
    p.rect(
        area,
        theme.radius(),
        theme.surface.panel.mix(theme.accent.tint, hover).egui(),
        Stroke::new(1.0, theme.line.subtle.egui()),
        StrokeKind::Inside,
    );
    let inner = area.shrink2(vec2(theme.inset(), 0.0));
    let icon = if panel == PanelId::Alerts {
        icons::Icon::Down
    } else {
        icons::Icon::Up
    };
    let body = theme.size.body;
    icon.paint(
        p,
        inner.right_center() - vec2(body * 0.5, 0.0),
        body * 1.25,
        theme.accent.selection.egui(),
    );
    let label = p.text(
        inner.left_center(),
        Align2::LEFT_CENTER,
        panel.title(),
        theme.strong(TypeStep::Section),
        theme.text.primary.egui(),
    );
    let right = inner.right_center() - vec2(body * 2.0, 0.0);
    if right.x - label.right() > body * 5.5 {
        p.text(
            right,
            Align2::RIGHT_CENTER,
            value,
            theme.mono(),
            theme.text.muted.egui(),
        );
    }
    response.clicked()
}

fn panel_at(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    name: &str,
    draw: impl FnOnce(&mut egui::Ui),
) {
    if !rect.is_positive() {
        return;
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(rect));
    child.shrink_clip_rect(rect);
    widgets::panel_frame(theme).show(&mut child, |ui| {
        ui.set_min_size(ui.available_size());
        ui.shrink_clip_rect(ui.max_rect());
        draw(ui);
    });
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
