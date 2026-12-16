//! Current information, linked to the same tracks and devices as the plan.

use bevy_egui::egui::{self, Align2, Sense, Stroke, StrokeKind, Ui, vec2};

use super::{
    Feed, ViewMode,
    icons::Icon,
    plan::{Plan, Selection},
    widgets,
};
use crate::{
    alert_log::AlertLog,
    bridge::ReplayStatus,
    theme::{Theme, TypeStep, track_colour},
};

pub(super) fn show(
    ui: &mut Ui,
    theme: &Theme,
    feed: &Feed,
    log: &AlertLog,
    plan: &mut Plan,
    mode: ViewMode,
) {
    let body = theme.size.body;
    let gap = theme.space(1.0);
    ui.spacing_mut().item_spacing.y = gap * 0.75;
    let title = if ui.available_width() > body * 14.5 {
        "Current information"
    } else {
        "Overview"
    };
    let (r, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), theme.control()), Sense::hover());
    widgets::line(
        ui.painter(),
        r,
        title,
        theme.strong(TypeStep::Panel),
        theme.text.primary.egui(),
    );
    egui::ScrollArea::vertical()
        .id_salt("information-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let count = feed
                .room
                .centroids(&feed.occupancy, feed.stats.positions_available())
                .count()
                .max(feed.trails.active.len());
            let occupancy = if !feed.stats.positions_available() {
                "Feed offline".to_owned()
            } else if feed.occupancy.0.is_none() && count == 0 {
                "Waiting for data".into()
            } else if count == 0 && feed.pipeline.estimated() {
                "No estimate".into()
            } else if count == 1 {
                "1 person".into()
            } else {
                format!("{count} people")
            };
            let (r, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), body * 5.7), Sense::hover());
            let p = ui.painter();
            p.rect(
                r,
                theme.radius(),
                theme.surface.raised.egui(),
                Stroke::new(1.0, theme.line.subtle.egui()),
                StrokeKind::Inside,
            );
            let inside = r.shrink(theme.inset() * 0.68);
            let label = inside.with_max_y(inside.center().y - body * 0.2);
            let value = inside.with_min_y(inside.center().y - body * 0.2);
            widgets::line(
                p,
                label,
                if feed.stats.replay == ReplayStatus::Finished {
                    "Final occupancy"
                } else {
                    "Occupancy"
                },
                theme.font(TypeStep::Body),
                theme.text.muted.egui(),
            );
            let step = if inside.width() > body * 12.0 {
                TypeStep::Card
            } else {
                TypeStep::Panel
            };
            widgets::line(
                p,
                value,
                &occupancy,
                theme.strong(step),
                theme.text.primary.egui(),
            );
            if inside.width() > body * 13.0 {
                Icon::Person.paint(
                    p,
                    inside.right_center() - vec2(body, 0.0),
                    body * 1.9,
                    theme.accent.selection.egui(),
                );
            }

            section(ui, theme, "Session");
            let high = log.unacknowledged_high();
            for (name, number, urgent) in [
                ("Open alerts", log.unacknowledged() as u64, false),
                ("Possible falls", high as u64, high > 0),
                ("Total alerts", log.raised(), false),
            ] {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), body * 1.55), Sense::hover());
                let colour = if urgent {
                    theme.alarm.high
                } else {
                    theme.text.primary
                };
                let val = ui.painter().text(
                    r.right_center(),
                    Align2::RIGHT_CENTER,
                    number.to_string(),
                    theme.mono(),
                    colour.egui(),
                );
                widgets::line(
                    ui.painter(),
                    r.with_max_x(val.left() - gap),
                    name,
                    theme.font(TypeStep::Body),
                    theme.text.muted.egui(),
                );
            }

            if feed.pipeline.estimated() {
                estimate(ui, theme, feed);
            }

            section(ui, theme, "Tracks");
            if feed.trails.active.is_empty() {
                let label = if !feed.stats.positions_available() {
                    "Feed disconnected"
                } else if count > 0 {
                    "No track IDs supplied"
                } else {
                    "No active tracks"
                };
                ui.label(widgets::muted(theme, label));
            }
            for (&id, trail) in &feed.trails.active {
                item(
                    ui,
                    theme,
                    plan,
                    Selection::Track(id),
                    &format!("Track {id}"),
                    feed.room.project_position(trail.latest),
                );
            }
            let devices = feed.devices();
            section(ui, theme, "Access points");
            if devices.access_points.is_empty() {
                ui.label(widgets::muted(theme, "None configured"));
            }
            for (i, (name, ap)) in devices.access_points.iter().enumerate() {
                item(
                    ui,
                    theme,
                    plan,
                    Selection::AccessPoint(i),
                    name,
                    feed.room.project_position(*ap),
                );
            }

            if mode == ViewMode::Engineering || !devices.receivers.is_empty() {
                section(ui, theme, "Receivers");
                if devices.receivers.is_empty() {
                    ui.label(widgets::muted(theme, "No receiver layout supplied"));
                }
                for (i, (id, point)) in devices.receivers.iter().enumerate() {
                    item(
                        ui,
                        theme,
                        plan,
                        Selection::Receiver(i),
                        id,
                        feed.room.project_position(*point),
                    );
                }
            }

            let estimated = feed.pipeline.estimated();
            let legend_height = theme.size.body * if estimated { 14.65 } else { 10.0 } + gap * 4.0;
            if mode == ViewMode::Care {
                ui.add_space((ui.available_height() - legend_height).clamp(0.0, body * 7.0));
            }
            section(ui, theme, "Map key");
            for (icon, name) in [
                (Icon::Person, "Person"),
                (Icon::Signal, "Access point"),
                (Icon::Trail, "Movement trail"),
            ]
            .into_iter()
            .chain(
                estimated
                    .then_some([
                        (Icon::Person, "Scripted position"),
                        (Icon::Zone, "Alert zone"),
                        (Icon::Receiver, "Reflection ray"),
                    ])
                    .into_iter()
                    .flatten(),
            ) {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), body * 1.55), Sense::hover());
                icon.paint(
                    ui.painter(),
                    r.left_center() + vec2(body * 0.7, 0.0),
                    body * 1.25,
                    theme.accent.selection.egui(),
                );
                widgets::line(
                    ui.painter(),
                    r.with_min_x(r.left() + body * 2.0),
                    name,
                    theme.font(TypeStep::Meta),
                    theme.text.muted.egui(),
                );
            }
        });
}

/// How far the real-stage estimate is from the scripted occupant.
fn estimate(ui: &mut Ui, theme: &Theme, feed: &Feed) {
    section(ui, theme, "Estimate");
    let body = theme.size.body;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), body * 1.55), Sense::hover());
    let error = (feed.pipeline.position_error_m)
        .map_or_else(|| "—".to_owned(), |metres| format!("{metres:.2} m"));
    let value = ui.painter().text(
        r.right_center(),
        Align2::RIGHT_CENTER,
        error,
        theme.mono(),
        theme.text.primary.egui(),
    );
    widgets::line(
        ui.painter(),
        r.with_max_x(value.left() - theme.space(1.0)),
        "Position error",
        theme.font(TypeStep::Body),
        theme.text.muted.egui(),
    );
    ui.label(widgets::muted(
        theme,
        "Simulator-verified · height: scripted",
    ));
}

fn section(ui: &mut Ui, theme: &Theme, label: &str) {
    ui.add_space(theme.space(0.85));
    ui.separator();
    ui.add_space(theme.space(0.5));
    ui.label(
        egui::RichText::new(label)
            .font(theme.strong(TypeStep::Body))
            .color(theme.text.primary.egui()),
    );
}

fn item(
    ui: &mut Ui,
    theme: &Theme,
    plan: &mut Plan,
    selection: Selection,
    name: &str,
    position: [f64; 2],
) {
    let body = theme.size.body;
    let (r, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme.control() + theme.space(0.5)),
        Sense::hover(),
    );
    let selected = plan.selection == Some(selection);
    let response = ui
        .interact(r, ui.id().with(selection), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = widgets::feedback(ui, theme, &response, name);
    let p = ui.painter();
    let fill = if selected {
        theme.accent.tint
    } else {
        theme.surface.panel.mix(theme.surface.raised, hover)
    };
    if selected || hover > 0.0 {
        p.rect_filled(r, theme.radius(), fill.egui());
    }
    let c = r.left_center() + vec2(body, 0.0);
    match selection {
        Selection::Track(id) => {
            p.circle_filled(c, body * 0.4, track_colour(id).egui());
            p.circle_stroke(c, body * 0.42, Stroke::new(1.5, theme.text.primary.egui()));
        }
        Selection::AccessPoint(_) => {
            Icon::Signal.paint(p, c, body * 1.45, theme.marker.access_point.egui())
        }
        Selection::Receiver(_) => {
            Icon::Receiver.paint(p, c, body * 1.45, theme.marker.receiver.egui())
        }
    }
    let [x, y] = position;
    let coords = format!("{x:.1}, {y:.1} m");
    let ink = if selected || response.hovered() {
        theme.accent.selection
    } else {
        theme.text.primary
    };
    let label = r.with_min_x(c.x + body * 1.3);
    let end = if r.width() >= body * 12.0 {
        let g = p.layout_no_wrap(coords.clone(), theme.mono(), theme.text.muted.egui());
        if g.size().x < label.width() * 0.6 {
            let start =
                label.right_center() - vec2(g.size().x + theme.space(0.5), g.size().y * 0.5);
            p.galley(start, g, theme.text.muted.egui());
            start.x - theme.space(0.5)
        } else {
            label.right()
        }
    } else {
        label.right()
    };
    widgets::line(
        p,
        label.with_max_x(end),
        name,
        theme.strong(TypeStep::Body),
        ink.egui(),
    );
    if response.clicked() {
        plan.select(selection);
    }
    response.on_hover_text(format!(
        "{name} · {coords}\nClick to focus or return to the room."
    ));
}
