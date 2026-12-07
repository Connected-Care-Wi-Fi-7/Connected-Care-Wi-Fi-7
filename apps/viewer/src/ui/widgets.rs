//! Reusable components after the Figma design, drawn only from theme tokens.

use bevy_egui::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Painter, Rect, Response,
    RichText, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::{
    alarms::Priority,
    theme::{Theme, TypeStep, track_colour},
};

/// Colour role of chips and values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Primary blue: normal states and values.
    Normal,
    /// Red: high-priority alarms only.
    Danger,
    /// Muted ink: inactive or technical states.
    Muted,
}

/// Button styles from the Figma design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Filled blue.
    Primary,
    /// Tinted blue.
    Soft,
    /// Filled red, for acknowledging a possible fall.
    Danger,
    /// Red outline on white.
    DangerOutline,
}

/// Map and legend markers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    /// Access point diamond.
    AccessPoint,
    /// Person position disc.
    Person,
    /// Track disc with outline, coloured by track ID.
    Track(u64),
    /// Room outline.
    Room,
}

/// Formats a session timestamp in nanoseconds as seconds.
pub fn session_seconds(timestamp_ns: u64) -> String {
    format!("{:.1} s", timestamp_ns as f64 / 1e9)
}

/// A margin in points, rounded for egui.
pub fn margin(points: f32) -> i8 {
    points.round().clamp(0.0, 127.0) as i8
}

/// Background and padding of a docked panel.
pub fn panel_frame(theme: &Theme) -> Frame {
    Frame::NONE
        .fill(theme.surface.panel.egui())
        .inner_margin(Margin::same(margin(theme.space(2.0))))
}

/// Panel title in blue with an optional muted subtitle.
pub fn panel_title(ui: &mut Ui, theme: &Theme, title: &str, subtitle: &str) {
    ui.label(
        RichText::new(title)
            .font(theme.strong(TypeStep::Panel))
            .color(theme.accent.selection.egui()),
    );
    if !subtitle.is_empty() {
        ui.label(RichText::new(subtitle).color(theme.text.muted.egui()));
    }
}

/// Small blue label above a group.
pub fn section_label(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.add_space(theme.space(1.0));
    ui.label(
        RichText::new(text)
            .font(theme.strong(TypeStep::Meta))
            .color(theme.accent.selection.egui()),
    );
}

/// The colour of a tone.
pub fn tone_colour(theme: &Theme, tone: Tone) -> Color32 {
    match tone {
        Tone::Normal => theme.accent.selection.egui(),
        Tone::Danger => theme.alarm.high.egui(),
        Tone::Muted => theme.text.muted.egui(),
    }
}

/// A value in semibold.
pub fn value(theme: &Theme, text: impl Into<String>, tone: Tone) -> RichText {
    RichText::new(text)
        .font(theme.strong(TypeStep::Body))
        .color(tone_colour(theme, tone))
}

/// A live number in monospace, so digits do not jump.
pub fn number(theme: &Theme, text: impl Into<String>, tone: Tone) -> RichText {
    RichText::new(text)
        .font(theme.mono())
        .color(tone_colour(theme, tone))
}

/// A muted line of text.
pub fn muted(theme: &Theme, text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme.text.muted.egui())
}

/// A raised list of label and value rows (Figma "Current information").
pub fn info_list<R>(ui: &mut Ui, theme: &Theme, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(theme.surface.raised.egui())
        .stroke(Stroke::new(1.0, theme.line.subtle.egui()))
        .corner_radius(theme.radius())
        .inner_margin(Margin::symmetric(
            margin(theme.space(1.5)),
            margin(theme.space(0.75)),
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// One row of an info list: muted label on the left, value on the right.
pub fn info_row(ui: &mut Ui, theme: &Theme, marker: Option<Marker>, label: &str, value: RichText) {
    ui.horizontal(|ui| {
        if let Some(marker) = marker {
            marker_swatch(ui, theme, marker);
        }
        ui.label(muted(theme, label));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(value));
    });
}

/// A pill-shaped status chip with a dot, text and colour.
pub fn chip(ui: &mut Ui, theme: &Theme, text: &str, tone: Tone) -> Response {
    let (fg, bg) = match tone {
        Tone::Normal => (theme.accent.selection, theme.accent.tint),
        Tone::Danger => (theme.alarm.high, theme.alarm.high_soft),
        Tone::Muted => (theme.text.muted, theme.surface.raised),
    };
    Frame::NONE
        .fill(bg.egui())
        .corner_radius(CornerRadius::same(u8::MAX))
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (dot, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.0, fg.egui());
                ui.label(
                    RichText::new(text)
                        .font(theme.strong(TypeStep::Meta))
                        .color(fg.egui()),
                );
            });
        })
        .response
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

/// Foreground and background colours of a priority.
pub fn priority_colours(theme: &Theme, priority: Priority) -> (Color32, Color32) {
    match priority {
        Priority::High => (theme.alarm.high.egui(), theme.alarm.high_soft.egui()),
        Priority::Medium => (theme.alarm.medium.egui(), theme.accent.tint.egui()),
        Priority::Low => (theme.alarm.low.egui(), theme.surface.raised.egui()),
    }
}

/// A round priority icon. The shape differs per priority (triangle, disc,
/// square), so colour is never the only cue.
pub fn priority_icon(ui: &mut Ui, theme: &Theme, priority: Priority, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    let (fg, bg) = priority_colours(theme, priority);
    let c = rect.center();
    let s = size * 0.25;
    painter.circle_filled(c, size * 0.5, bg);
    match priority {
        Priority::High => {
            let triangle = vec![
                c + vec2(0.0, -s * 1.15),
                c + vec2(s * 1.2, s * 0.9),
                c + vec2(-s * 1.2, s * 0.9),
            ];
            painter.add(Shape::convex_polygon(triangle, fg, Stroke::NONE));
            let mut font = theme.strong(TypeStep::Meta);
            font.size = size * 0.4;
            painter.text(
                c + vec2(0.0, s * 0.2),
                Align2::CENTER_CENTER,
                "!",
                font,
                theme.text.on_accent.egui(),
            );
        }
        Priority::Medium => {
            painter.circle_filled(c, s * 0.75, fg);
        }
        Priority::Low => {
            painter.rect_filled(
                Rect::from_center_size(c, vec2(s * 1.3, s * 1.3)),
                CornerRadius::same(1),
                fg,
            );
        }
    }
}

/// A 14-point legend swatch for a map marker.
pub fn marker_swatch(ui: &mut Ui, theme: &Theme, marker: Marker) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    paint_marker(ui.painter(), theme, marker, rect.center());
}

/// Paints a marker centred on `c`.
pub fn paint_marker(painter: &Painter, theme: &Theme, marker: Marker, c: egui::Pos2) {
    match marker {
        Marker::AccessPoint => {
            let diamond = vec![
                c + vec2(0.0, -6.0),
                c + vec2(6.0, 0.0),
                c + vec2(0.0, 6.0),
                c + vec2(-6.0, 0.0),
            ];
            painter.add(Shape::convex_polygon(
                diamond,
                theme.marker.access_point.egui(),
                Stroke::NONE,
            ));
        }
        Marker::Person => {
            painter.circle_filled(c, 5.5, theme.marker.person.egui());
        }
        Marker::Track(id) => {
            painter.circle_filled(c, 5.0, track_colour(id).egui());
            painter.circle_stroke(c, 5.5, Stroke::new(1.5, theme.text.primary.egui()));
        }
        Marker::Room => {
            let rect = Rect::from_center_size(c, vec2(11.0, 11.0));
            painter.rect_stroke(
                rect,
                CornerRadius::same(1),
                Stroke::new(1.5, theme.line.strong.egui()),
                StrokeKind::Inside,
            );
        }
    }
}

/// A map label pill: white with a blue outline, optionally with a coloured dot.
pub fn pill(
    painter: &Painter,
    theme: &Theme,
    anchor: egui::Pos2,
    align: Align2,
    text: &str,
    dot: Option<Marker>,
) {
    let colour = theme.accent.selection.egui();
    let galley = painter.layout_no_wrap(text.to_owned(), theme.strong(TypeStep::Meta), colour);
    let padding = vec2(8.0, 3.0);
    let dot_width = if dot.is_some() { 16.0 } else { 0.0 };
    let size = galley.size() + padding * 2.0 + vec2(dot_width, 0.0);
    let rect = align.anchor_size(anchor, size);
    painter.rect(
        rect,
        CornerRadius::same(u8::MAX),
        theme.surface.panel.egui(),
        Stroke::new(1.0, colour),
        StrokeKind::Inside,
    );
    if let Some(marker) = dot {
        paint_marker(
            painter,
            theme,
            marker,
            pos2(rect.left() + padding.x + 5.0, rect.center().y),
        );
    }
    painter.galley(
        pos2(rect.left() + padding.x + dot_width, rect.top() + padding.y),
        galley,
        colour,
    );
}
