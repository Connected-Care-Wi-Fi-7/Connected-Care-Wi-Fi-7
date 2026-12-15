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

fn heading(ui: &mut Ui, theme: &Theme, alarm: &Alarm, feed_name: &str) {
    let body = theme.size.body;
    let h = theme.control() + theme.space(1.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::hover());
    let p = ui.painter();
    let icon = r.with_max_x(r.left() + h);
    widgets::priority_icon(p, theme, Priority::High, icon);
    let left = icon.right() + theme.space(1.5);
    let badge = egui::Rect::from_center_size(
        r.right_center() - vec2(body * 4.0, 0.0),
        vec2(body * 8.0, body * 2.0),
    );
    let high = theme.alarm.high.egui();
    p.rect_filled(badge, badge.height() * 0.5, theme.alarm.high_soft.egui());
    p.circle_filled(badge.left_center() + vec2(body, 0.), body * 0.23, high);
    p.text(
        badge.center() + vec2(body * 0.35, 0.),
        Align2::CENTER_CENTER,
        "High priority",
        theme.strong(TypeStep::Meta),
        high,
    );
    let available = r
        .with_min_x(left)
        .with_max_x(badge.left() - theme.space(1.0));
    let title = available.with_max_y(r.center().y);
    let subtitle = available.with_min_y(r.center().y);
    widgets::line(
        p,
        title,
        "Care alert",
        theme.strong(TypeStep::Section),
        high,
    );
    let detail = format!("{} · {feed_name}", alarm.detail());
    if let Some(timestamp) = alarm.session_ns() {
        let time = p.text(
            subtitle.right_center(),
            Align2::RIGHT_CENTER,
            widgets::clock(timestamp),
            theme.mono(),
            theme.text.muted.egui(),
        );
        widgets::line(
            p,
            subtitle.with_max_x(time.left() - theme.space(1.0)),
            &detail,
            theme.font(TypeStep::Meta),
            theme.text.muted.egui(),
        );
    } else {
        widgets::line(
            p,
            subtitle,
            &detail,
            theme.font(TypeStep::Meta),
            theme.text.muted.egui(),
        );
    }
    ui.interact(subtitle, ui.id().with("detail"), egui::Sense::hover())
        .on_hover_text(detail);
}

fn actions(ui: &mut Ui, theme: &Theme) -> Option<Action> {
    let gap = theme.space(1.5).clamp(8.0, 16.0);
    let width = ((ui.available_width() - 2.0 * gap) / 3.0).floor();
    let height = theme.control() + theme.space(1.0);
    let mut chosen = None;
    ui.spacing_mut().interact_size.y = height;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.spacing_mut().button_padding.x = theme.space(0.5);
        for (label, kind, action) in [
            ("Dismiss for now", ButtonKind::DangerOutline, Action::Later),
            ("Show alerts", ButtonKind::Outline, Action::Show),
            ("Acknowledge", ButtonKind::Danger, Action::Acknowledge),
        ] {
            let button = widgets::button(theme, label, kind);
            if ui.add_sized(vec2(width, height), button).clicked() {
                chosen = Some(action);
            }
        }
    });
    chosen
}
