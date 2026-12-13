//! Right alert rail (Figma alert cards) and the care-alert pop-up for possible falls.

use bevy_egui::egui::{
    self, Align, CornerRadius, Frame, Grid, Layout, Margin, RichText, Stroke, Ui, pos2,
};

use super::widgets::{self, ButtonKind, Tone};
use crate::{
    alarms::{Alarm, Alarms, Priority, flash_on},
    theme::{Theme, TypeStep},
};

pub(super) fn show(ui: &mut Ui, theme: &Theme, alarms: &mut Alarms, now: f64, max_height: f32) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Alerts")
                .font(theme.strong(TypeStep::Panel))
                .color(theme.accent.selection.egui()),
        );
        let open = alarms.unacknowledged();
        let tone = if alarms.unacknowledged_high() > 0 {
            Tone::Danger
        } else if open > 0 {
            Tone::Normal
        } else {
            Tone::Muted
        };
        widgets::chip(ui, theme, &format!("{open} open"), tone);
    });
    ui.label(widgets::muted(
        theme,
        "Possible falls stay on top until acknowledged.",
    ));
    if alarms.has_unacknowledged_routine()
        && widgets::button(ui, theme, "Acknowledge medium and low", ButtonKind::Soft)
            .on_hover_text("Possible falls are always acknowledged one at a time.")
            .clicked()
    {
        alarms.acknowledge_routine();
    }
    ui.add_space(theme.space(1.0));

    let ordered = alarms.ordered();
    if ordered.is_empty() {
        ui.label(widgets::muted(theme, "No alerts this session."));
        return;
    }
    let mut acknowledged = None;
    egui::ScrollArea::vertical()
        .id_salt("alert-rail")
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for alarm in ordered {
                if card(ui, theme, alarm, now) {
                    acknowledged = Some(alarm.id);
                }
                ui.add_space(theme.space(1.0));
            }
        });
    if let Some(id) = acknowledged {
        alarms.acknowledge(id);
    }
}

fn empty(ui: &mut Ui, theme: &Theme, all: bool) {
    let r = ui.available_rect_before_wrap();
    let h = theme.control();
    let p = ui.painter_at(r);
    let y = r.top() + (r.height() * 0.34).min(h * 3.0);
    let center = pos2(r.center().x, y);
    if r.height() > h * 3.5 {
        p.circle_filled(center, h * 0.8, theme.surface.raised.egui());
        Icon::Bell.paint(&p, center, h * 0.8, theme.accent.selection.egui());
        let check = center + vec2(h * 0.32, h * 0.23);
        p.circle_filled(check, h * 0.27, theme.accent.selection.egui());
        p.circle_stroke(
            check,
            h * 0.27,
            Stroke::new(2.0, theme.surface.panel.egui()),
        );
        Icon::Check.paint(&p, check, h * 0.36, theme.text.on_accent.egui());
    }
    let title = if all {
        "No alerts this session"
    } else {
        "No open alerts"
    };
    let y = if r.height() > h * 3.5 {
        y + h * 1.4
    } else {
        r.top() + h * 0.55
    };
    p.text(
        pos2(center.x, y),
        Align2::CENTER_CENTER,
        title,
        theme.strong(TypeStep::Section),
        theme.text.primary.egui(),
    );
    if r.height() > h * 3.5 {
        p.text(
            pos2(center.x, y + theme.size.body * 1.8),
            Align2::CENTER_CENTER,
            "New alerts appear here.",
            theme.font(TypeStep::Meta),
            theme.text.muted.egui(),
        );
    }
}

fn card_height(theme: &Theme) -> f32 {
    theme.size.body * 5.8 + theme.control() + theme.inset() * 1.6
}

/// Enough room for the title, filter, one entire card and the frame margins.
pub(super) fn minimum_height(theme: &Theme) -> f32 {
    let gap = theme.space(1.5).clamp(8.0, 16.0);
    2.0 * (theme.inset() + theme.control() + gap) + 8.0 + card_height(theme)
}
