//! Persistent mode, connection, session clock and direct access to open alerts.

use bevy_egui::egui::{self, Align2, Frame, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::{PanelId, PanelVisibility, ViewMode, icons::Icon, widgets};
use crate::{
    alert_log::AlertLog,
    bridge::BridgeStats,
    theme::{Theme, TypeStep},
};

pub(super) struct Status<'a> {
    pub(super) stats: &'a BridgeStats,
    pub(super) feed_name: &'a str,
    pub(super) session_ns: Option<u64>,
    pub(super) theme_message: Option<&'a str>,
    pub(super) alarms: &'a AlertLog,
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
