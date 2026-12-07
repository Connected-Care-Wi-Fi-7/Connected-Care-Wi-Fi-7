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

/// The shared heatmap colormap as a gradient bar.
fn heatmap_legend(ui: &mut Ui, theme: &Theme) {
    let behaviour = &theme.behaviour;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
    let painter = ui.painter();
    let steps = 48;
    for step in 0..steps {
        let (from, to) = (step as f32 / steps as f32, (step + 1) as f32 / steps as f32);
        let sample = behaviour
            .colormap
            .sample((step as f32 + 0.5) / steps as f32);
        // Drawn opaque, as the heatmap will look over the white floor.
        let colour = theme
            .surface
            .panel
            .mix(sample, behaviour.heatmap_opacity)
            .egui();
        let slice = Rect::from_min_max(
            pos2(rect.left() + rect.width() * from, rect.top()),
            pos2(rect.left() + rect.width() * to, rect.bottom()),
        );
        painter.rect_filled(slice, CornerRadius::ZERO, colour);
    }
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, theme.line.subtle.egui()),
        StrokeKind::Outside,
    );
    ui.horizontal(|ui| {
        ui.label(widgets::muted(theme, "Never"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(widgets::muted(
                theme,
                format!("{:.0} s", behaviour.heatmap_window_s),
            ));
        });
    });
    ui.label(widgets::muted(
        theme,
        format!(
            "{}: time occupied in the last {:.0} s. Shown once the heatmap (#31) lands.",
            behaviour.colormap.label(),
            behaviour.heatmap_window_s
        ),
    ));
}
