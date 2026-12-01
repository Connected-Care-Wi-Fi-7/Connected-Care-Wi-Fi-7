//! 2D user interface drawn with egui (see ADR 0004).
//!
//! A status panel with live pipeline counters and the alert feed (#30). The
//! zone editor (#29) adds its own panel here.

use std::time::Duration;

use bevy::{
    camera::CameraUpdateSystems, prelude::*, transform::TransformSystems, window::PrimaryWindow,
};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPostUpdateSet, EguiPrimaryContextPass, egui};
use cc_core::AlertKind;

use crate::{
    alert_log::{AlertEntry, AlertLog},
    bridge::{BridgeStats, LatestOccupancy, LatestTracks},
    scene::{AP_RGB, PERSON_RGB, Room},
};

/// Colour for fall alerts, which must stand out from everything else.
const FALL_COLOUR: egui::Color32 = egui::Color32::from_rgb(220, 50, 47);

/// Draws the viewer's panels.
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default())
            .add_systems(
                EguiPrimaryContextPass,
                ((alert_panel, status_panel).chain(), map_labels),
            )
            .configure_sets(
                PostUpdate,
                EguiPostUpdateSet::EndPass
                    .after(CameraUpdateSystems)
                    .after(TransformSystems::Propagate),
            );
    }
}

/// Formats a session timestamp in nanoseconds as seconds.
fn seconds(timestamp_ns: u64) -> String {
    format!("{:.1} s", timestamp_ns as f64 / 1e9)
}

/// Formats a latency in milliseconds, or "-" when unknown.
fn millis(latency: Option<Duration>) -> String {
    latency.map_or("-".to_owned(), |d| format!("{} ms", d.as_millis()))
}

fn status_panel(
    mut contexts: EguiContexts,
    stats: Res<BridgeStats>,
    occupancy: Res<LatestOccupancy>,
    tracks: Res<LatestTracks>,
) -> Result {
    let session_time = occupancy
        .0
        .as_ref()
        .map_or("-".to_owned(), |f| seconds(f.timestamp));

    egui::Window::new("Floor plan")
        .default_pos(egui::pos2(16.0, 16.0))
        .show(contexts.ctx_mut()?, |ui| {
            let [r, g, b] = AP_RGB;
            ui.colored_label(egui::Color32::from_rgb(r, g, b), "◆ Access point");
            let [r, g, b] = PERSON_RGB;
            ui.colored_label(egui::Color32::from_rgb(r, g, b), "● Person position");
            ui.separator();
            ui.label(if stats.connected {
                "Demo feed connected"
            } else {
                "Demo feed disconnected"
            });
            ui.label(format!("Updates received: {}", stats.received));
            ui.label(format!("Updates dropped: {}", stats.dropped));
            ui.label(format!("Session time: {session_time}"));
            ui.label(format!("Latency: {}", millis(stats.state_latency)));
            ui.label(format!("Tracks: {}", tracks.0.len()));
        });
    Ok(())
}

fn map_labels(
    mut contexts: EguiContexts,
    camera: Single<(&Camera, &GlobalTransform), With<Camera3d>>,
    window: Single<&Window, With<PrimaryWindow>>,
    room: Res<Room>,
) -> Result {
    let context = contexts.ctx_mut()?;
    let painter = context.layer_painter(egui::LayerId::background());
    let (camera, transform) = *camera;
    let factor = window.scale_factor() / context.pixels_per_point();
    let project = |position| {
        camera
            .world_to_viewport(transform, position)
            .ok()
            .map(|point| egui::pos2(point.x * factor, point.y * factor))
    };
    let ink = egui::Color32::from_rgb(174, 184, 170);
    let font = egui::FontId::proportional(13.0);
    for (index, &ap) in room.access_points().iter().enumerate() {
        if let Some(point) = project(ap) {
            painter.text(
                point + egui::vec2(13.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("AP {}", index + 1),
                font.clone(),
                ink,
            );
        }
    }

    if let Some(corner) = project(Vec3::ZERO) {
        let [width, depth] = room.footprint().to_array();
        painter.text(
            corner + egui::vec2(0.0, 11.0),
            egui::Align2::LEFT_TOP,
            format!("{width} m × {depth} m"),
            font,
            ink,
        );
    }
    Ok(())
}

/// The live alert feed, newest first, with an acknowledge button per alert.
fn alert_panel(
    mut contexts: EguiContexts,
    mut log: ResMut<AlertLog>,
    mut unacknowledged_only: Local<bool>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    egui::Window::new("Alerts")
        .anchor(egui::Align2::RIGHT_TOP, [-8.0, 8.0])
        .default_size([380.0, 420.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{} unacknowledged", log.unacknowledged()));
                ui.checkbox(&mut unacknowledged_only, "Unacknowledged only");
            });
            ui.separator();

            let shown: Vec<usize> = (0..log.entries().len())
                .filter(|&i| !*unacknowledged_only || !log.entries()[i].acknowledged)
                .collect();
            if shown.is_empty() {
                ui.weak("No alerts");
                return;
            }

            let mut acknowledge = None;
            // Only the visible rows are laid out, so a long log stays cheap.
            let row_height = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                ui,
                row_height,
                shown.len(),
                |ui, rows| {
                    for &i in &shown[rows] {
                        let entry = &log.entries()[i];
                        // Keyed by alert ID, so a new alert arriving at the top
                        // cannot move a click onto a different row.
                        ui.push_id(entry.alert.id, |ui| {
                            if alert_row(ui, entry) {
                                acknowledge = Some(entry.alert.id);
                            }
                        });
                    }
                },
            );
            if let Some(id) = acknowledge {
                log.acknowledge(id);
            }
        });
    Ok(())
}

/// Draws one alert. Returns whether its acknowledge button was clicked.
fn alert_row(ui: &mut egui::Ui, entry: &AlertEntry) -> bool {
    let alert = &entry.alert;
    let kind = match alert.kind {
        AlertKind::PossibleFall => egui::RichText::new("Possible fall")
            .color(FALL_COLOUR)
            .strong(),
        AlertKind::ZoneEntry => egui::RichText::new("Zone entry"),
    };
    let zone = alert
        .zone_id
        .map_or("-".to_owned(), |id| format!("Zone {id}"));

    ui.horizontal(|ui| {
        ui.monospace(seconds(alert.timestamp));
        ui.label(kind);
        ui.label(zone);
        ui.weak(millis(entry.latency));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if entry.acknowledged {
                ui.weak("Acknowledged");
                false
            } else {
                ui.small_button("Acknowledge").clicked()
            }
        })
        .inner
    })
    .inner
}
