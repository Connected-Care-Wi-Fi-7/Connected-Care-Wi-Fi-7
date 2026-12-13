//! Shared panel, action and status widgets. Colours come from the active theme.

use bevy_egui::egui::{
    self, Align2, Color32, Frame, Margin, Painter, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

use super::icons::Icon;
use crate::{
    alarms::Priority,
    theme::{Theme, TypeStep},
};

#[derive(Clone, Copy)]
pub(super) enum Tone {
    Normal,
    Muted,
    Warning,
}

#[derive(Clone, Copy)]
pub(super) enum ButtonKind {
    Primary,
    Soft,
    Outline,
    Danger,
    DangerOutline,
}

/// Compact, fixed-width session time. Never use the host's wall clock.
pub(super) fn clock(timestamp_ns: u64) -> String {
    let s = timestamp_ns / 1_000_000_000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub(super) fn margin(points: f32) -> i8 {
    points.round().clamp(0.0, 127.0) as i8
}

pub(super) fn panel_frame(theme: &Theme) -> Frame {
    Frame::NONE
        .fill(theme.surface.panel.egui())
        .stroke(Stroke::new(1.0, theme.line.subtle.egui()))
        .corner_radius(theme.radius())
        .inner_margin(Margin::same(margin(theme.inset())))
}

pub(super) fn tone_colour(theme: &Theme, tone: Tone) -> Color32 {
    match tone {
        Tone::Normal => theme.accent.selection,
        Tone::Muted => theme.text.muted,
        Tone::Warning => theme.status.warning,
    }
    .egui()
}

pub(super) fn value(theme: &Theme, text: impl Into<String>, tone: Tone) -> RichText {
    RichText::new(text)
        .font(theme.strong(TypeStep::Body))
        .color(tone_colour(theme, tone))
}

pub(super) fn number(theme: &Theme, text: impl Into<String>, tone: Tone) -> RichText {
    RichText::new(text)
        .font(theme.mono())
        .color(tone_colour(theme, tone))
}

pub(super) fn muted(theme: &Theme, text: impl Into<String>) -> RichText {
    RichText::new(text)
        .font(theme.font(TypeStep::Meta))
        .color(theme.text.muted.egui())
}

/// A Figma-style button, at least 32 points high.
pub fn button(ui: &mut Ui, theme: &Theme, text: &str, kind: ButtonKind) -> Response {
    let (fill, fg, stroke) = match kind {
        ButtonKind::Primary => (theme.accent.selection, theme.text.on_accent, Stroke::NONE),
        ButtonKind::Soft => (theme.accent.tint, theme.accent.selection, Stroke::NONE),
        ButtonKind::Danger => (theme.alarm.high, theme.text.on_accent, Stroke::NONE),
        ButtonKind::DangerOutline => (
            theme.surface.panel,
            theme.alarm.high,
            Stroke::new(1.0, theme.alarm.high_line.egui()),
        ),
    };
    ui.add(
        egui::Button::new(
            RichText::new(text)
                .font(theme.strong(TypeStep::Body))
                .color(fg.egui()),
        )
        .fill(fill.egui())
        .stroke(stroke)
        .corner_radius(theme.radius())
        .min_size(vec2(0.0, 32.0)),
    )
}

/// A segmented control on a tinted track. Returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    Frame::NONE
        .fill(theme.accent.tint.egui())
        .corner_radius(theme.radius())
        .inner_margin(Margin::same(4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for &(option, label) in options {
                    let selected = *value == option;
                    let (font, colour, fill) = if selected {
                        (
                            theme.strong(TypeStep::Body),
                            theme.accent.selection,
                            theme.surface.panel.egui(),
                        )
                    } else {
                        (
                            theme.font(TypeStep::Body),
                            theme.text.muted,
                            Color32::TRANSPARENT,
                        )
                    };
                    let button =
                        egui::Button::new(RichText::new(label).font(font).color(colour.egui()))
                            .fill(fill)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(4))
                            .min_size(vec2(0.0, 28.0));
                    if ui.add(button).clicked() && !selected {
                        *value = option;
                        changed = true;
                    }
                }
            });
        });
    changed
}

pub(super) fn priority_colours(theme: &Theme, priority: Priority) -> (Color32, Color32) {
    match priority {
        Priority::High => (theme.alarm.high.egui(), theme.alarm.high_soft.egui()),
        Priority::Medium => (theme.alarm.medium.egui(), theme.accent.tint.egui()),
        Priority::Low => (theme.alarm.low.egui(), theme.surface.raised.egui()),
    }
}

pub(super) fn priority_icon(p: &Painter, theme: &Theme, priority: Priority, rect: Rect) {
    let (fg, bg) = priority_colours(theme, priority);
    p.circle_filled(rect.center(), rect.width() * 0.5, bg);
    Icon::from(priority).paint(p, rect.center(), rect.width() * 0.64, fg);
}
