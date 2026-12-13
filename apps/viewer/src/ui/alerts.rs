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
