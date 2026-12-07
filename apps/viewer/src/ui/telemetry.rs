//! Telemetry (Engineering mode): feed health and render rate.

use bevy_egui::egui::{RichText, Ui};

use super::widgets::{self, Tone};
use crate::{
    bridge::BridgeStats,
    theme::{Theme, TypeStep},
};

pub(super) fn show(
    ui: &mut Ui,
    theme: &Theme,
    stats: &BridgeStats,
    session_ns: Option<u64>,
    tracks: usize,
    render_fps: f32,
) {
    ui.add_space(theme.space(1.0));
    ui.separator();
    ui.label(
        RichText::new("Telemetry")
            .font(theme.strong(TypeStep::Panel))
            .color(theme.accent.selection.egui()),
    );
    widgets::info_list(ui, theme, |ui| {
        let feed = if stats.connected {
            widgets::value(theme, "Connected", Tone::Normal)
        } else {
            widgets::value(theme, "Disconnected", Tone::Muted)
        };
        widgets::info_row(ui, theme, None, "Feed", feed);
        let session = session_ns.map_or_else(|| "-".to_owned(), widgets::session_seconds);
        let rows = [
            ("Session time", session),
            ("Updates received", stats.received.to_string()),
            ("Updates dropped", stats.dropped.to_string()),
            ("Tracks", tracks.to_string()),
            ("Render rate", format!("{render_fps:.0} fps")),
        ];
        for (label, value) in rows {
            widgets::info_row(
                ui,
                theme,
                None,
                label,
                widgets::number(theme, value, Tone::Normal),
            );
        }
    });
}
