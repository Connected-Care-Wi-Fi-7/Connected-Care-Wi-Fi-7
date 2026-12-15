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

/// Ellipsize long IDs and coordinates without disturbing neighbouring controls.
pub(super) fn line(p: &Painter, rect: Rect, text: &str, font: egui::FontId, colour: Color32) {
    if rect.width() <= 0.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = p.layout_job(job);
    let start = pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    p.galley(start, galley, colour);
}

/// Keep a keyboard-visible focus ring on custom controls.
pub(super) fn feedback(ui: &Ui, theme: &Theme, response: &Response, label: &str) -> f32 {
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, response.enabled(), label));
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            theme.radius(),
            Stroke::new(2.0, theme.accent.selection.egui()),
            StrokeKind::Outside,
        );
    }
    ui.ctx().animate_bool_responsive(
        response.id.with("hover"),
        response.hovered() || response.has_focus(),
    )
}

pub(super) fn tool(ui: &Ui, theme: &Theme, rect: Rect, icon: Icon, label: &str) -> Response {
    let response = ui.interact(rect, ui.make_persistent_id(label), Sense::click());
    let hover = feedback(ui, theme, &response, label);
    let pressed = response.is_pointer_button_down_on();
    if hover > 0.0 {
        let fill = theme.surface.panel.mix(theme.accent.tint, hover);
        ui.painter()
            .rect_filled(rect.shrink(1.0), theme.radius(), fill.egui());
    }
    let ink = theme.text.primary.mix(theme.accent.selection, hover);
    icon.paint(
        ui.painter(),
        rect.center(),
        theme.size.body + if pressed { 2.0 } else { 4.0 },
        ink.egui(),
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

pub(super) fn button(theme: &Theme, text: &str, kind: ButtonKind) -> egui::Button<'static> {
    let (fill, fg, border) = match kind {
        ButtonKind::Primary => (theme.accent.selection, theme.text.on_accent, None),
        ButtonKind::Soft => (theme.accent.tint, theme.accent.selection, None),
        ButtonKind::Outline => (
            theme.surface.panel,
            theme.accent.selection,
            Some(theme.accent.soft),
        ),
        ButtonKind::Danger => (theme.alarm.high, theme.text.on_accent, None),
        ButtonKind::DangerOutline => (
            theme.surface.panel,
            theme.alarm.high,
            Some(theme.alarm.high_line),
        ),
    };
    let text = RichText::new(text)
        .font(theme.strong(TypeStep::Body))
        .color(fg.egui());
    let border = border.map_or(Stroke::NONE, |c| Stroke::new(1.0, c.egui()));
    egui::Button::new(text)
        .fill(fill.egui())
        .stroke(border)
        .corner_radius(theme.radius())
        .min_size(vec2(24.0, theme.control()))
}

/// Two labelled positions on one track. The selection slides, while hit
/// targets remain fixed for keyboard and pointer use.
pub(super) fn segmented(
    ui: &mut Ui,
    theme: &Theme,
    rect: Rect,
    id: &'static str,
    labels: [&str; 2],
    second: &mut bool,
) -> bool {
    let was = *second;
    let p = ui.painter();
    p.rect_filled(rect, theme.radius(), theme.surface.raised.egui());
    let inset = theme.space(0.5).clamp(2.0, 4.0);
    let inner = rect.shrink(inset);
    let width = inner.width() / 2.0;
    let segment = |t: f32| {
        Rect::from_min_size(
            inner.min + vec2(width * t, 0.0),
            vec2(width, inner.height()),
        )
    };
    let group = ui.make_persistent_id(id);
    let amount = ui.ctx().animate_bool_responsive(group, *second);
    let selected = segment(amount);
    let radius = theme.size.radius * 0.65;
    p.add(theme.control_shadow().as_shape(selected, radius));
    p.rect_filled(selected, radius, theme.surface.panel.egui());
    for (i, label) in labels.into_iter().enumerate() {
        let target = segment(i as f32);
        let response = ui
            .interact(target, group.with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = was == (i == 1);
        response
            .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, active, label));
        if response.has_focus() {
            p.rect_stroke(
                target,
                radius,
                Stroke::new(1.5, theme.accent.selection.egui()),
                StrokeKind::Inside,
            );
        }
        let colour = if active || response.hovered() {
            theme.accent.selection
        } else {
            theme.text.muted
        };
        let font = if active {
            theme.strong(TypeStep::Body)
        } else {
            theme.font(TypeStep::Body)
        };
        p.text(
            target.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            colour.egui(),
        );
        if response.clicked() {
            *second = i == 1;
        }
    }
    was != *second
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
