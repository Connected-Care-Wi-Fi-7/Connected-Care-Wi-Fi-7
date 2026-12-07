//! Top bar: product name, view mode, feed status, session time, open alerts
//! and the View menu.

use bevy_egui::egui::{self, Align, Layout, Margin, RichText};

use super::{
    PanelId, PanelVisibility, ViewMode,
    widgets::{self, Tone},
};
use crate::{
    alarms::Alarms,
    bridge::BridgeStats,
    theme::{Theme, TypeStep},
};

/// What the top bar reports.
pub(super) struct Status<'a> {
    pub stats: &'a BridgeStats,
    pub feed_name: &'a str,
    pub session_ns: Option<u64>,
    pub theme_message: Option<&'a str>,
    pub alarms: &'a Alarms,
}

pub(super) fn show(
    root: &mut egui::Ui,
    theme: &Theme,
    status: &Status,
    mode: &mut ViewMode,
    panels: &mut PanelVisibility,
) {
    let frame = egui::Frame::NONE
        .fill(theme.surface.panel.egui())
        .inner_margin(Margin::symmetric(widgets::margin(theme.space(3.0)), 0));
    egui::Panel::top("top-bar")
        .exact_size(theme.space(7.0))
        .resizable(false)
        .frame(frame)
        .show(root, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(
                    RichText::new("Connected Care")
                        .font(theme.strong(TypeStep::Panel))
                        .color(theme.accent.selection.egui()),
                );
                ui.add_space(theme.space(2.0));
                let modes = [
                    (ViewMode::Care, "Care"),
                    (ViewMode::Engineering, "Engineering"),
                ];
                if widgets::segmented(ui, theme, mode, &modes) {
                    panels.set(PanelId::Telemetry, *mode == ViewMode::Engineering);
                }
                ui.add_space(theme.space(1.0));
                if status.stats.connected {
                    widgets::chip(
                        ui,
                        theme,
                        &format!("Live · {}", status.feed_name),
                        Tone::Normal,
                    );
                } else {
                    widgets::chip(ui, theme, "Feed disconnected", Tone::Muted);
                }
                let session = status
                    .session_ns
                    .map_or_else(|| "-".to_owned(), widgets::session_seconds);
                ui.label(widgets::number(
                    theme,
                    format!("Session {session}"),
                    Tone::Muted,
                ));
                if let Some(message) = status.theme_message {
                    widgets::chip(ui, theme, "Theme file invalid", Tone::Muted)
                        .on_hover_text(message);
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.menu_button("View", |ui| {
                        for id in PanelId::ALL {
                            let mut open = panels.is_open(id);
                            if ui.checkbox(&mut open, id.title()).changed() {
                                panels.set(id, open);
                            }
                        }
                    });
                    let (open, falls) = (
                        status.alarms.unacknowledged(),
                        status.alarms.unacknowledged_high(),
                    );
                    if falls > 0 {
                        let text = format!("{falls} possible fall{} · {open} open", plural(falls));
                        widgets::chip(ui, theme, &text, Tone::Danger);
                    } else if open > 0 {
                        let text = format!("{open} open alert{}", plural(open));
                        widgets::chip(ui, theme, &text, Tone::Normal);
                    } else {
                        widgets::chip(ui, theme, "No open alerts", Tone::Muted);
                    }
                });
            });
        });
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
