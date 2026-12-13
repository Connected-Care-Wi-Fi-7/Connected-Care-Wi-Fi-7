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

fn feed_status(ui: &Ui, theme: &Theme, rect: Rect, status: &Status) -> bool {
    let p = ui.painter();
    let font = theme.strong(TypeStep::Meta);
    let gap = theme.space(1.5).clamp(8.0, 16.0);
    let y = rect.center().y;
    let mono = theme.mono();
    let elapsed = status
        .session_ns
        .map(widgets::clock)
        .unwrap_or_else(|| "--:--:--".into());
    let time = p.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        elapsed,
        mono,
        theme.text.primary.egui(),
    );
    Icon::Clock.paint(
        p,
        pos2(time.left() - gap, y),
        theme.size.body + 2.0,
        theme.text.muted.egui(),
    );
    ui.interact(time, ui.id().with("timer"), Sense::hover())
        .on_hover_text("Elapsed session time");
    let line_x = time.left() - gap * 2.7;
    p.vline(
        line_x,
        y - theme.size.body * 0.6..=y + theme.size.body * 0.6,
        Stroke::new(1.0, theme.line.subtle.egui()),
    );
    let (name, colour) = if status.stats.finished {
        ("Replay complete", theme.text.muted)
    } else if status.stats.connected {
        (status.feed_name, theme.status.ok)
    } else {
        ("Disconnected", theme.status.warning)
    };
    let name_rect = p.text(
        pos2(line_x - gap, y),
        Align2::RIGHT_CENTER,
        name,
        font.clone(),
        colour.egui(),
    );
    let dot = pos2(name_rect.left() - gap, y);
    p.circle_filled(dot, theme.size.body * 0.53, colour.egui_alpha(25));
    p.circle_filled(dot, theme.size.body * 0.26, colour.egui());
    if let Some(error) = status.theme_message {
        let bounds = Rect::from_min_max(
            pos2(rect.left(), y - theme.control() * 0.5),
            pos2(dot.x - gap * 1.75, y + theme.control() * 0.5),
        );
        let warning = ui
            .interact(bounds, ui.id().with("invalid-theme"), Sense::click())
            .on_hover_text(error)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        widgets::line(
            p,
            bounds,
            "Theme file invalid",
            font,
            theme.status.warning.egui(),
        );
        return warning.clicked();
    }
    false
}

fn view_menu(ui: &Ui, theme: &Theme, rect: Rect, panels: &mut PanelVisibility, width: f32) {
    let response = ui
        .interact(rect, ui.id().with("view"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = widgets::feedback(ui, theme, &response, "View");
    let fill = theme.surface.panel.mix(theme.accent.tint, hover);
    let p = ui.painter();
    p.rect(
        rect,
        theme.radius(),
        fill.egui(),
        Stroke::new(1.0, theme.line.subtle.egui()),
        StrokeKind::Inside,
    );
    let has_text = rect.width() > rect.height();
    let body = theme.size.body;
    let centre = if has_text {
        rect.left_center() + vec2(body * 1.45, 0.0)
    } else {
        rect.center()
    };
    Icon::Panels.paint(p, centre, body + 4.0, theme.text.primary.egui());
    if has_text {
        p.text(
            centre + vec2(body * 1.2, 0.0),
            Align2::LEFT_CENTER,
            "View",
            theme.strong(TypeStep::Body),
            theme.text.primary.egui(),
        );
    }
    egui::Popup::menu(&response)
        .gap(theme.space(1.0))
        .show(|ui| {
            ui.set_min_width(theme.size.body * 15.5);
            for panel in PanelId::ALL {
                let mut checked = panels.visible(panel, width, theme);
                if ui.checkbox(&mut checked, panel.title()).changed() {
                    panels.set(panel, checked);
                }
            }
            ui.separator();
            if ui.button("Reset layout").clicked() {
                panels.restore();
                ui.close();
            }
        });
    response.on_hover_text("View panels and theme settings");
}

fn alert_button(ui: &Ui, theme: &Theme, rect: Rect, alarms: &AlertLog) -> bool {
    let falls = alarms.unacknowledged_high();
    let open = alarms.unacknowledged();
    let help = if falls > 0 {
        format!("{open} open alerts, including {falls} possible falls")
    } else {
        format!("Show open alerts ({open})")
    };
    let response = ui
        .interact(rect, ui.id().with("alert-button"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = widgets::feedback(ui, theme, &response, &help);
    let (ink, fill) = if falls > 0 {
        (theme.text.on_accent, theme.alarm.high)
    } else {
        (theme.accent.selection, theme.accent.tint)
    };
    let p = ui.painter();
    p.rect_filled(
        rect,
        theme.radius(),
        fill.mix(theme.text.primary, hover * 0.055).egui(),
    );
    Icon::Bell.paint(
        p,
        rect.left_center() + vec2(theme.size.body * 1.4, 0.0),
        theme.size.body + 5.0,
        ink.egui(),
    );
    p.text(
        rect.right_center() - vec2(theme.size.body * 0.9, 0.0),
        Align2::RIGHT_CENTER,
        open.to_string(),
        theme.strong(TypeStep::Body),
        ink.egui(),
    );
    response.on_hover_text(help).clicked()
}
