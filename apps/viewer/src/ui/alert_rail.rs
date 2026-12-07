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

/// One alert card. Returns true when "Acknowledge" was clicked.
fn card(ui: &mut Ui, theme: &Theme, alarm: &Alarm, now: f64) -> bool {
    let high = alarm.priority == Priority::High;
    let open_fall = high && !alarm.acknowledged;
    let reduced = theme.behaviour.reduced_motion;
    let (accent, _) = widgets::priority_colours(theme, alarm.priority);

    let fill = if open_fall && !reduced && flash_on(now, theme.behaviour.flash_hz) {
        theme.alarm.high_soft.egui()
    } else {
        theme.surface.panel.egui()
    };
    let stroke = if open_fall && reduced {
        // Reduced motion: a steady outline instead of flashing.
        Stroke::new(2.0, theme.alarm.high.egui())
    } else if high {
        Stroke::new(1.0, theme.alarm.high_line.egui())
    } else {
        Stroke::new(1.0, theme.line.subtle.egui())
    };
    let shadow = if open_fall {
        theme.danger_shadow()
    } else {
        egui::Shadow::NONE
    };
    let pad = |steps| widgets::margin(theme.space(steps));

    let mut clicked = false;
    let response = Frame::NONE
        .fill(fill)
        .stroke(stroke)
        .corner_radius(theme.radius())
        .shadow(shadow)
        .inner_margin(Margin {
            left: pad(2.0),
            right: pad(2.0),
            top: pad(1.75),
            bottom: pad(1.5),
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if alarm.acknowledged {
                ui.multiply_opacity(0.6);
            }
            ui.horizontal(|ui| {
                widgets::priority_icon(ui, theme, alarm.priority, 24.0);
                ui.label(
                    RichText::new(alarm.priority.label())
                        .font(theme.strong(TypeStep::Meta))
                        .color(accent),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(widgets::number(theme, time(alarm), Tone::Muted));
                });
            });
            let (title, step) = if high {
                (theme.alarm.high, TypeStep::Card)
            } else {
                (theme.text.primary, TypeStep::Panel)
            };
            ui.label(
                RichText::new(&alarm.title)
                    .font(theme.strong(step))
                    .color(title.egui()),
            );
            ui.label(widgets::muted(theme, &alarm.detail));
            ui.horizontal(|ui| {
                let state = if alarm.acknowledged {
                    "Acknowledged"
                } else {
                    "Active"
                };
                ui.label(widgets::muted(theme, state));
                if !alarm.acknowledged {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let kind = if high {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Primary
                        };
                        clicked = widgets::button(ui, theme, "Acknowledge", kind).clicked();
                    });
                }
            });
        })
        .response;

    // Priority strip along the top edge, as in the Figma alert cards.
    let rect = response.rect;
    let radius = theme.radius().nw;
    let strip = if alarm.acknowledged {
        accent.gamma_multiply(0.6)
    } else {
        accent
    };
    ui.painter().rect_filled(
        egui::Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + 3.0)),
        CornerRadius {
            nw: radius,
            ne: radius,
            sw: 0,
            se: 0,
        },
        strip,
    );
    clicked
}

fn time(alarm: &Alarm) -> String {
    alarm
        .session_ns
        .map_or_else(|| "-".to_owned(), widgets::session_seconds)
}

