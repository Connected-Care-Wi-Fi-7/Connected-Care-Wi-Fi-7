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

/// The care-alert pop-up (Figma "Dashboard notification state"), shown over
/// everything for the newest open possible fall until it is acknowledged or
/// dismissed. Dismissing keeps the alarm open in the rail.
pub(super) fn popup(ctx: &egui::Context, theme: &Theme, alarms: &mut Alarms, now: f64) {
    let Some(alarm) = alarms.popup().cloned() else {
        return;
    };
    enum Action {
        Acknowledge,
        Dismiss,
    }
    let mut action = None;
    let reduced = theme.behaviour.reduced_motion;
    let stroke = if reduced || flash_on(now, theme.behaviour.flash_hz) {
        Stroke::new(2.0, theme.alarm.high.egui())
    } else {
        Stroke::new(2.0, theme.alarm.high_line.egui())
    };
    let frame = Frame::NONE
        .fill(theme.surface.panel.egui())
        .stroke(stroke)
        .corner_radius(CornerRadius::same(widgets::margin(theme.space(2.0)) as u8))
        .inner_margin(Margin::same(widgets::margin(theme.space(4.0))))
        .shadow(theme.danger_shadow());
    let response = egui::Modal::new(egui::Id::new(("care-alert", alarm.id)))
        .backdrop_color(theme.text.primary.egui_alpha(110))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.spacing_mut().item_spacing.y = theme.space(1.5);
            ui.horizontal(|ui| {
                widgets::priority_icon(ui, theme, Priority::High, 32.0);
                ui.label(
                    RichText::new("High priority")
                        .font(theme.strong(TypeStep::Meta))
                        .color(theme.alarm.high.egui()),
                );
                ui.label(widgets::muted(theme, "· Active"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(widgets::number(
                        theme,
                        format!("Detected at {}", time(&alarm)),
                        Tone::Muted,
                    ));
                });
            });
            ui.label(
                RichText::new("A person may have fallen")
                    .font(theme.strong(TypeStep::Page))
                    .color(theme.alarm.high.egui()),
            );
            ui.label(widgets::muted(
                theme,
                "Movement in the Wi-Fi signal suggests someone may need immediate assistance.",
            ));
            Frame::NONE
                .fill(theme.surface.canvas.egui())
                .corner_radius(theme.radius())
                .inner_margin(Margin::symmetric(
                    widgets::margin(theme.space(2.0)),
                    widgets::margin(theme.space(1.5)),
                ))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let track = alarm
                        .track_id
                        .map_or_else(|| "Unknown".to_owned(), |id| format!("Track {id}"));
                    Grid::new("care-alert-meta")
                        .num_columns(3)
                        .spacing([theme.space(4.0), theme.space(0.5)])
                        .show(ui, |ui| {
                            for label in ["Who", "Detected at", "Detection method"] {
                                ui.label(widgets::muted(theme, label));
                            }
                            ui.end_row();
                            for value in [track.as_str(), &time(&alarm), "Wi-Fi CSI"] {
                                ui.label(
                                    RichText::new(value)
                                        .font(theme.strong(TypeStep::Body))
                                        .color(theme.text.primary.egui()),
                                );
                            }
                            ui.end_row();
                        });
                });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Immediate assistance may be needed")
                        .font(theme.strong(TypeStep::Meta))
                        .color(theme.alarm.high.egui()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(ui, theme, "Acknowledge", ButtonKind::Danger).clicked() {
                        action = Some(Action::Acknowledge);
                    }
                    if widgets::button(ui, theme, "Dismiss for now", ButtonKind::DangerOutline)
                        .clicked()
                    {
                        action = Some(Action::Dismiss);
                    }
                });
            });
        });
    if action.is_none() && response.should_close() {
        action = Some(Action::Dismiss);
    }
    match action {
        Some(Action::Acknowledge) => {
            alarms.acknowledge(alarm.id);
        }
        Some(Action::Dismiss) => alarms.dismiss_popup(alarm.id),
        None => {}
    }
}
