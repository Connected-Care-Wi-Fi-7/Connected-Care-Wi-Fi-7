//! Session diagnostics. Live measurements use the clocks from the bridge
//! and the same target predicate as technical alarms.

use std::time::Duration;

use bevy_egui::egui::{self, Align2, Color32, Rect, Sense, Ui, vec2};

use super::{Feed, icons::Icon, widgets};
use crate::{
    alert_log::AlertLog,
    telemetry::{LATENCY_TARGET, within_target},
    theme::{Theme, TypeStep},
};

pub(super) fn millis(value: Option<Duration>) -> String {
    match value {
        None => "—".into(),
        Some(d) if !d.is_zero() && d.as_millis() == 0 => "<1 ms".into(),
        Some(d) => format!("{} ms", d.as_millis()),
    }
}

fn target_marker(within: Option<bool>) -> &'static str {
    match within {
        Some(true) => "Within target",
        Some(false) => "Over target",
        None => "No reading",
    }
}

pub(super) fn description(latency: Option<Duration>) -> String {
    format!(
        "{} · {} ({} ms)",
        millis(latency),
        target_marker(within_target(latency)),
        LATENCY_TARGET.as_millis()
    )
}

pub(super) fn latency_ink(theme: &Theme, latency: Option<Duration>) -> Color32 {
    match within_target(latency) {
        Some(true) => theme.status.ok,
        Some(false) => theme.status.warning,
        None => theme.text.muted,
    }
    .egui()
}

fn rate(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), |rate| format!("{rate:.0} fps"))
}

pub(super) fn height(theme: &Theme) -> f32 {
    // The pipeline sections are shown only for pipeline feeds and scroll if
    // they do not fit.
    theme.control() + theme.size.body * 24.0 + theme.inset() * 2.0
}

/// One measured row: muted name on the left, mono value on the right.
fn row(ui: &mut Ui, theme: &Theme, name: &str, text: String) {
    let body = theme.size.body;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), body * 1.4), Sense::hover());
    let value = ui.painter().text(
        r.right_center(),
        Align2::RIGHT_CENTER,
        text,
        theme.mono(),
        theme.text.primary.egui(),
    );
    widgets::line(
        ui.painter(),
        Rect::from_min_max(r.min, r.max - vec2(value.width() + theme.space(1.0), 0.0)),
        name,
        theme.font(TypeStep::Meta),
        theme.text.muted.egui(),
    );
}

/// Per-stage latency of the running pipeline: latest frame and recent mean.
fn stage_latency(ui: &mut Ui, theme: &Theme, feed: &Feed) {
    let rows = feed.stage_latency.rows();
    if rows.iter().all(|(_, latest, _)| latest.is_none()) {
        return;
    }
    ui.separator();
    ui.label(widgets::muted(theme, "Stage latency · latest / mean"));
    for (name, latest, mean) in rows {
        row(
            ui,
            theme,
            name,
            format!("{} / {}", millis(latest), millis(mean)),
        );
    }
    ui.label(widgets::muted(theme, "Simulator-verified"));
}

/// What the DSP reported for the latest real-stage frame.
fn reflection(ui: &mut Ui, theme: &Theme, feed: &Feed) {
    if !feed.pipeline.estimated() {
        return;
    }
    let frame = &feed.pipeline.frame;
    let first = frame.reflections.first();
    ui.separator();
    for (name, text) in [
        (
            "Motion energy",
            frame.motion_energy.map(|e| format!("{e:.3}")),
        ),
        (
            "Path length",
            first.map(|r| format!("{:.2} m", r.path_length_m)),
        ),
        (
            "Bearing",
            first.map(|r| format!("{:.0}°", r.bearing_rad.to_degrees())),
        ),
    ] {
        row(ui, theme, name, text.unwrap_or_else(|| "—".to_owned()));
    }
}

pub(super) fn show(ui: &mut Ui, theme: &Theme, feed: &Feed, log: &AlertLog) {
    ui.spacing_mut().item_spacing.y = theme.space(0.5).min(5.0);
    egui::ScrollArea::vertical()
        .id_salt("telemetry-scroll")
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            let body = theme.size.body;
            let w = ui.available_width();
            let (r, _) = ui.allocate_exact_size(vec2(w, theme.control()), Sense::hover());
            ui.painter().text(
                r.left_center(),
                Align2::LEFT_CENTER,
                "Telemetry",
                theme.strong(TypeStep::Section),
                theme.text.primary.egui(),
            );
            Icon::Pulse.paint(
                ui.painter(),
                r.right_center() - vec2(body * 0.85, 0.0),
                body * 1.55,
                theme.accent.selection.egui(),
            );
            let stats = &feed.stats;
            for (name, text) in [
                ("Input rate", rate(feed.input_rate.per_second())),
                ("Render rate", rate(feed.render_fps())),
                ("Updates received", stats.received.to_string()),
                ("Updates dropped", stats.dropped.to_string()),
            ] {
                let (r, _) = ui.allocate_exact_size(vec2(w, body * 1.4), Sense::hover());
                let value = ui.painter().text(
                    r.right_center(),
                    Align2::RIGHT_CENTER,
                    text,
                    theme.mono(),
                    theme.text.primary.egui(),
                );
                widgets::line(
                    ui.painter(),
                    Rect::from_min_max(r.min, r.max - vec2(value.width() + theme.space(1.0), 0.0)),
                    name,
                    theme.font(TypeStep::Meta),
                    theme.text.muted.egui(),
                );
            }
            ui.separator();
            for (name, duration) in [
                ("Frame latency", stats.state_latency),
                ("Worst alert", log.worst_latency()),
            ] {
                let (r, response) = ui.allocate_exact_size(vec2(w, body * 1.55), Sense::hover());
                let value = ui.painter().text(
                    r.right_center(),
                    Align2::RIGHT_CENTER,
                    millis(duration),
                    theme.mono(),
                    latency_ink(theme, duration),
                );
                let left =
                    Rect::from_min_max(r.min, r.max - vec2(value.width() + theme.space(1.0), 0.0));
                widgets::line(
                    ui.painter(),
                    left,
                    name,
                    theme.font(TypeStep::Meta),
                    theme.text.muted.egui(),
                );
                response.on_hover_text(description(duration));
            }
            stage_latency(ui, theme, feed);
            reflection(ui, theme, feed);
            let worst = stats.state_latency.max(log.worst_latency());
            let target = format!("{} ms target", LATENCY_TARGET.as_millis());
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::muted(theme, target));
                ui.label(
                    egui::RichText::new(target_marker(within_target(worst)))
                        .font(theme.strong(TypeStep::Meta))
                        .color(latency_ink(theme, worst)),
                );
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_has_a_text_marker_as_well_as_a_colour() {
        assert_eq!(target_marker(Some(true)), "Within target");
        assert_eq!(target_marker(Some(false)), "Over target");
        assert_eq!(target_marker(None), "No reading");
        assert_ne!(millis(Some(Duration::ZERO)), millis(None));
        assert_eq!(millis(Some(Duration::from_micros(50))), "<1 ms");
    }

    #[test]
    fn warning_colour_is_not_the_fall_colour() {
        let theme = Theme::default();
        let slow = Some(Duration::from_millis(251));
        assert_ne!(latency_ink(&theme, slow), theme.alarm.high.egui());
        assert!(description(slow).contains("Over target"));
    }
}
