//! Care notification for the newest open possible fall. Dismissing and
//! navigating leave its card active. Only an explicit acknowledgement clears it.

use bevy_egui::egui::{self, Align2, Frame, Margin, RichText, Stroke, Ui, vec2};

use super::{
    PanelId, PanelVisibility,
    alert_rail::Rail,
    widgets::{self, ButtonKind},
};
use crate::{
    alarms::{Alarm, Priority, flash_on},
    alert_log::AlertLog,
    theme::{Theme, TypeStep},
};

enum Action {
    Later,
    Show,
    Acknowledge,
}

pub(super) fn popup(
    ctx: &egui::Context,
    theme: &Theme,
    log: &mut AlertLog,
    now: f64,
    feed_name: &str,
    panels: &mut PanelVisibility,
    rail: &mut Rail,
) {
    let Some(alarm) = log.popup() else {
        return;
    };
    let id = alarm.id();
    let active = theme.behaviour.reduced_motion || flash_on(now, theme.behaviour.flash_hz);
    let stroke = if active {
        theme.alarm.high
    } else {
        theme.alarm.high_line
    };
    let pad = theme.inset() * 1.25;
    let width = (ctx.viewport_rect().width() - pad * 3.0).clamp(180.0, theme.size.body * 39.0);
    let frame = Frame::NONE
        .fill(theme.surface.panel.egui())
        .stroke(Stroke::new(1.5, stroke.egui()))
        .corner_radius(theme.size.radius * 2.0)
        .inner_margin(Margin::same(widgets::margin(pad)))
        .shadow(theme.danger_shadow());
    let dialog = egui::Id::new(("care-alert", id));
    let modal = egui::Modal::new(dialog)
        // Render the warning at full contrast on its first visible frame.
        .area(egui::Modal::default_area(dialog).fade_in(false))
        .backdrop_color(theme.surface.canvas.egui_alpha(184))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = theme.space(1.5).clamp(8.0, 16.0);
            heading(ui, theme, alarm, feed_name);
            let message = RichText::new("A person may have fallen")
                .font(theme.strong(TypeStep::Page))
                .color(theme.alarm.high.egui());
            ui.label(message);
            ui.label("Dismiss to keep this alert open, or acknowledge it to mark it as seen.");
            ui.add_space(theme.space(0.5));
            actions(ui, theme)
        });
    let dismiss = modal.should_close().then_some(Action::Later);
    match modal.inner.or(dismiss) {
        Some(Action::Acknowledge) => {
            log.acknowledge(id);
        }
        Some(Action::Show) => {
            log.dismiss_popup(id);
            panels.set(PanelId::Alerts, true);
            rail.show_open();
        }
        Some(Action::Later) => log.dismiss_popup(id),
        None => {}
    }
}
