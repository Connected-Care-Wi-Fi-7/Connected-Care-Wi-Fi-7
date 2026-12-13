//! Left panel (Figma "Current information"): alert counts, people, access
//! points, the map legend and the heatmap scale.

use bevy_egui::egui::{self, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use cc_core::Track;

use super::widgets::{self, Marker, Tone};
use crate::{alarms::Alarms, scene::Room, theme::Theme};

pub(super) fn show(ui: &mut Ui, theme: &Theme, room: &Room, tracks: &[Track], alarms: &Alarms) {
    widgets::panel_title(
        ui,
        theme,
        "Current information",
        "Live status and recent activity.",
    );
    egui::ScrollArea::vertical()
        .id_salt("information")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section_label(ui, theme, "Alerts");
            widgets::info_list(ui, theme, |ui| {
                let falls = alarms.unacknowledged_high();
                let fall_tone = if falls > 0 {
                    Tone::Danger
                } else {
                    Tone::Normal
                };
                let open = widgets::number(theme, alarms.unacknowledged().to_string(), fall_tone);
                widgets::info_row(ui, theme, None, "Open alerts", open);
                let falls = widgets::number(theme, falls.to_string(), fall_tone);
                widgets::info_row(ui, theme, None, "Possible falls open", falls);
                let raised = widgets::number(theme, alarms.raised().to_string(), Tone::Normal);
                widgets::info_row(ui, theme, None, "Raised this session", raised);
            });

            widgets::section_label(ui, theme, "People");
            widgets::info_list(ui, theme, |ui| {
                if tracks.is_empty() {
                    ui.label(widgets::muted(theme, "No one detected"));
                }
                for track in tracks {
                    let position = format!("{:.1}, {:.1} m", track.position.x, track.position.y);
                    widgets::info_row(
                        ui,
                        theme,
                        Some(Marker::Track(track.id)),
                        &format!("Track {}", track.id),
                        widgets::number(theme, position, Tone::Normal),
                    );
                }
            });

            widgets::section_label(ui, theme, "Access points");
            widgets::info_list(ui, theme, |ui| {
                if room.access_points().is_empty() {
                    ui.label(widgets::muted(theme, "None configured"));
                }
                for (index, &ap) in room.access_points().iter().enumerate() {
                    let [x, y] = room.project_position(ap);
                    widgets::info_row(
                        ui,
                        theme,
                        Some(Marker::AccessPoint),
                        &format!("AP {}", index + 1),
                        widgets::number(theme, format!("{x:.1}, {y:.1} m"), Tone::Normal),
                    );
                }
            });

            widgets::section_label(ui, theme, "Legend");
            widgets::info_list(ui, theme, |ui| {
                for (marker, label) in [
                    (Marker::AccessPoint, "Access point"),
                    (Marker::Person, "Person position"),
                    (Marker::Track(0), "Track and trail, colour by ID"),
                    (Marker::Room, "Room outline"),
                ] {
                    ui.horizontal(|ui| {
                        widgets::marker_swatch(ui, theme, marker);
                        ui.label(label);
                    });
                }
            });

            widgets::section_label(ui, theme, "Heatmap scale");
            heatmap_legend(ui, theme);
        });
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

fn heatmap_legend(ui: &mut Ui, theme: &Theme) {
    let b = &theme.behaviour;
    let (r, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme.size.body * 0.8),
        Sense::hover(),
    );
    let steps = 48;
    for i in 0..steps {
        let t = i as f32 / steps as f32;
        let next = (i + 1) as f32 / steps as f32;
        let colour = theme
            .surface
            .panel
            .mix(b.colormap.sample(t), b.heatmap_opacity);
        let slice = Rect::from_min_max(
            pos2(r.left() + r.width() * t, r.top()),
            pos2(r.left() + r.width() * next, r.bottom()),
        );
        ui.painter().rect_filled(slice, 0.0, colour.egui());
    }
    ui.painter().rect_stroke(
        r,
        0.0,
        Stroke::new(1.0, theme.line.subtle.egui()),
        StrokeKind::Inside,
    );
    response.on_hover_text(format!(
        "{} · Colour preview for time occupied",
        b.colormap.label()
    ));
    ui.horizontal_wrapped(|ui| {
        ui.label(widgets::muted(theme, b.colormap.label()));
        ui.label(widgets::number(
            theme,
            format!("0 – {:.0} s", b.heatmap_window_s),
            widgets::Tone::Muted,
        ));
    });
}
