//! 2D user interface drawn with egui (see ADR 0004).
//!
//! A telemetry panel and the alert feed (#30). The zone editor (#29) adds its
//! own panel here.

use std::time::Duration;

use bevy::{
    camera::CameraUpdateSystems,
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    prelude::*,
    transform::TransformSystems,
    window::PrimaryWindow,
};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPostUpdateSet, EguiPrimaryContextPass, egui};
use cc_core::AlertKind;

use crate::{
    alert_log::{AlertEntry, AlertLog},
    bridge::{BridgeStats, LatestOccupancy, LatestTracks},
    dashboard_sink::AlertConfirmations,
    scene::{AP_RGB, PERSON_RGB, Room},
    telemetry::{InputRate, LATENCY_TARGET, within_target},
};

/// Colour for fall alerts, which must stand out from everything else. Used
/// for nothing else, so red always means a possible fall.
const FALL_COLOUR: egui::Color32 = egui::Color32::from_rgb(220, 50, 47);
/// Colour for a latency within the target.
const OK_COLOUR: egui::Color32 = egui::Color32::from_rgb(60, 160, 80);
/// Colour for a latency over the target: a warning, not an alarm.
const WARNING_COLOUR: egui::Color32 = egui::Color32::from_rgb(230, 150, 20);

/// Formats a session timestamp in nanoseconds as seconds.
fn seconds(timestamp_ns: u64) -> String {
    format!("{:.1} s", timestamp_ns as f64 / 1e9)
}

/// Formats a latency in milliseconds, or "-" when unknown.
fn millis(latency: Option<Duration>) -> String {
    latency.map_or("-".to_owned(), |d| format!("{} ms", d.as_millis()))
}

/// The text marker after a latency, so the result does not rely on colour.
fn target_marker(within: Option<bool>) -> &'static str {
    match within {
        Some(true) => " (within target)",
        Some(false) => " (over target)",
        None => "",
    }
}

/// Draws a latency in green within the target and amber over it, with a text
/// marker saying which.
fn latency_label(ui: &mut egui::Ui, name: &str, latency: Option<Duration>) {
    let within = within_target(latency);
    let text = egui::RichText::new(format!(
        "{name}: {}{}",
        millis(latency),
        target_marker(within)
    ));
    ui.label(match within {
        Some(true) => text.color(OK_COLOUR),
        Some(false) => text.color(WARNING_COLOUR).strong(),
        None => text,
    });
}

/// Formats a rate in frames per second, or "-" when unknown.
fn per_second(rate: Option<f64>) -> String {
    rate.map_or("-".to_owned(), |r| format!("{r:.0} /s"))
}

/// The live alert feed, newest first, with an acknowledge button per alert.
///
/// Once the feed has been drawn, with the window open and not collapsed, the
/// alerts whose rows were actually drawn are confirmed as displayed to the
/// dashboard sink. Rows scrolled out of view or hidden by the filter are not
/// confirmed.
fn alert_panel(
    mut contexts: EguiContexts,
    mut log: ResMut<AlertLog>,
    mut unacknowledged_only: Local<bool>,
    confirmations: Option<Res<AlertConfirmations>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let drawn = egui::Window::new("Alerts")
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
                return Vec::new();
            }

            let mut acknowledge = None;
            let mut drawn = Vec::new();
            // Only the visible rows are laid out, so a long log stays cheap.
            let row_height = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                ui,
                row_height,
                shown.len(),
                |ui, rows| {
                    for &i in &shown[rows] {
                        let entry = &log.entries()[i];
                        drawn.push(entry.alert.id);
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
            drawn
        })
        .and_then(|response| response.inner);
    if let Some(confirmations) = confirmations {
        confirmations.set_panel_open(drawn.is_some());
        for id in log.confirm_drawn(&drawn.unwrap_or_default()) {
            confirmations.confirm(id);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_has_a_text_marker_as_well_as_a_colour() {
        assert_eq!(target_marker(Some(true)), " (within target)");
        assert_eq!(target_marker(Some(false)), " (over target)");
        assert_eq!(target_marker(None), "");
    }

    #[test]
    fn warning_colour_is_not_the_fall_colour() {
        assert_ne!(WARNING_COLOUR, FALL_COLOUR);
    }
}
