//! 2D user interface drawn with egui (see ADR 0004).
//!
//! For now this is a status panel with the live frame counter. The alert
//! panel (#30) and zone editor (#29) add their own panels here.

use bevy::{
    camera::CameraUpdateSystems, prelude::*, transform::TransformSystems, window::PrimaryWindow,
};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPostUpdateSet, EguiPrimaryContextPass, egui};

use crate::{
    alert_log::AlertLog,
    bridge::{BridgeStats, LatestOccupancy, LatestTracks},
    scene::{AP_RGB, PERSON_RGB, Room},
};

/// Draws the viewer's panels.
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default())
            .add_systems(EguiPrimaryContextPass, (status_panel, map_labels))
            .configure_sets(
                PostUpdate,
                EguiPostUpdateSet::EndPass
                    .after(CameraUpdateSystems)
                    .after(TransformSystems::Propagate),
            );
    }
}

/// Formats a latency in milliseconds, or "-" when unknown.
fn millis(latency: Option<std::time::Duration>) -> String {
    latency.map_or("-".to_owned(), |d| format!("{} ms", d.as_millis()))
}

/// Formats a session timestamp in nanoseconds as seconds.
fn seconds(timestamp_ns: u64) -> String {
    format!("{:.1} s", timestamp_ns as f64 / 1e9)
}

fn status_panel(
    mut contexts: EguiContexts,
    stats: Res<BridgeStats>,
    occupancy: Res<LatestOccupancy>,
    tracks: Res<LatestTracks>,
    alerts: Res<AlertLog>,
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
            ui.label(format!(
                "Unacknowledged alerts: {}",
                alerts.unacknowledged()
            ));
            let last = alerts.entries().front().map_or("-".to_owned(), |e| {
                format!(
                    "{:?} at {} ({})",
                    e.alert.kind,
                    seconds(e.alert.timestamp),
                    millis(e.latency)
                )
            });
            ui.label(format!("Last alert: {last}"));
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
