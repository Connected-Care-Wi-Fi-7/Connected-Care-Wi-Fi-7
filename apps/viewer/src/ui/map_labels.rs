//! Diagram markers with short leaders and collision-aware label placement.

use bevy_egui::egui::{self, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, vec2};
use cc_pipeline::ESTIMATED_TRACK_ID;

use bevy::prelude::Vec3;

use super::{
    Feed,
    icons::Icon,
    plan::{Lens, Plan, Projection, Selection},
};
use crate::{
    alert_log::AlertLog,
    room_view::{PERSON_HEIGHT, track_position},
    scene::Trail,
    theme::{Theme, TypeStep, track_colour},
};

struct Mark {
    position: Pos2,
    selection: Option<Selection>,
    label: String,
    urgent: bool,
    style: MarkStyle,
}

#[derive(PartialEq)]
enum MarkStyle {
    Normal,
    Scripted,
    Held,
}

pub(super) fn show(
    ui: &Ui,
    p: &Painter,
    theme: &Theme,
    lens: Lens,
    feed: &Feed,
    log: &AlertLog,
    plan: &mut Plan,
) {
    let now = feed.time.elapsed_secs_f64();
    let mut points = Vec::new();
    let mut add = |at: Vec3, selection, label: String, urgent, style| {
        if let Some(position) = lens.project(at) {
            points.push(Mark {
                position,
                selection,
                label,
                urgent,
                style,
            });
        }
    };
    if plan.ghost && feed.pipeline.estimated() {
        for truth in &feed.pipeline.frame.ground_truth {
            let at = feed.room.floor_position(truth.position.x, truth.position.y);
            add(
                at,
                None,
                "Scripted position".into(),
                false,
                MarkStyle::Scripted,
            );
        }
    }
    if let Some(point) = feed.trails.held_position() {
        let selection = Some(Selection::Track(ESTIMATED_TRACK_ID));
        add(
            point,
            selection,
            "no reflection".into(),
            false,
            MarkStyle::Held,
        );
    }
    let trails = &feed.trails.active;
    for (&id, trail) in trails {
        let floor = trail.position(now, theme);
        // The 3D view draws its own trails on the floor.
        if let (Lens::Plan(projection), true) = (lens, plan.trails) {
            trail_line(p, theme, projection, id, trail, floor);
        }
        let urgent = log
            .ordered()
            .take(log.unacknowledged_high())
            .any(|a| a.track_id() == Some(id));
        let at = track_position(id, floor, &feed.room, &feed.tracks);
        add(
            at,
            Some(Selection::Track(id)),
            format!("Track {id}"),
            urgent,
            MarkStyle::Normal,
        );
    }
    for centre in feed
        .room
        .centroids(&feed.occupancy, feed.stats.positions_available())
    {
        // The demo delivers both an occupancy centroid and the corresponding
        // track on each tick. Do not draw a second person at that reading.
        if !trails.values().any(|t| t.latest == centre) {
            add(
                centre.with_y(PERSON_HEIGHT),
                None,
                "Person".into(),
                false,
                MarkStyle::Normal,
            );
        }
    }
    for (i, (name, ap)) in feed.devices().access_points.iter().enumerate() {
        let selection = Some(Selection::AccessPoint(i));
        add(*ap, selection, name.clone(), false, MarkStyle::Normal);
    }
    for (i, (id, point)) in feed.devices().receivers.iter().enumerate() {
        let selection = Some(Selection::Receiver(i));
        add(*point, selection, id.clone(), false, MarkStyle::Normal);
    }
    let bounds = p.clip_rect();
    let size = theme.control();
    points.retain(|point| bounds.contains(point.position));
    let marker_rect = |position| Rect::from_center_size(position, vec2(size, size));
    let mut occupied: Vec<_> = points.iter().map(|m| marker_rect(m.position)).collect();
    // Reserve the warning first, even with ordinary labels hidden. The
    // scripted ring still paints behind the last measured position.
    if let Some(held) = points.iter().find(|m| m.style == MarkStyle::Held) {
        label(
            p,
            theme,
            held,
            &mut occupied,
            held.selection == plan.selection,
        );
    }
    for mark in &points {
        let target = marker_rect(mark.position);
        let selected = mark.selection.is_some() && mark.selection == plan.selection;
        let mut hovered = false;
        if let Some(selection) = mark.selection {
            let response = ui
                .interact(
                    target.intersect(bounds),
                    egui::Id::new(("marker", selection)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(&mark.label);
            hovered = response.hovered() || response.has_focus();
            if response.clicked() {
                plan.select(selection);
            }
        }
        // The 3D scene draws people and radios itself, but not scripted or held
        // positions.
        if matches!(lens, Lens::Plan(_)) || mark.style != MarkStyle::Normal {
            marker(p, theme, mark, selected || hovered);
        } else if selected || hovered || mark.urgent {
            // The 3D scene draws the marker itself; ring it like the plan does.
            let ink = if mark.urgent {
                theme.alarm.high
            } else {
                theme.accent.selection
            };
            let ring = Stroke::new(2.0, ink.egui_alpha(200));
            p.circle_stroke(mark.position, size * 0.6, ring);
        }
        if mark.style != MarkStyle::Held && (plan.labels || selected || hovered) {
            label(p, theme, mark, &mut occupied, selected);
        }
    }
}

fn trail_line(
    p: &Painter,
    theme: &Theme,
    projection: Projection,
    id: u64,
    trail: &Trail,
    floor: Vec3,
) {
    let len = trail.history.len();
    let colour = track_colour(id);
    let points: Vec<_> = trail
        .history
        .iter()
        .chain([&floor])
        .map(|&v| projection.project(v))
        .collect();
    for (index, pair) in points.windows(2).enumerate() {
        let t = (index + 1) as f32 / len.max(1) as f32;
        p.line_segment(
            [pair[0], pair[1]],
            Stroke::new(
                1.5 + t * 2.0,
                theme.surface.canvas.mix(colour, 0.15 + t * 0.85).egui(),
            ),
        );
    }
}

fn marker(p: &Painter, t: &Theme, mark: &Mark, selected: bool) {
    let c = mark.position;
    let size = t.control();
    let access = matches!(mark.selection, Some(Selection::AccessPoint(_)));
    let receiver = matches!(mark.selection, Some(Selection::Receiver(_)));
    let ink = if mark.urgent {
        t.alarm.high
    } else if receiver {
        t.marker.receiver
    } else if access {
        t.marker.access_point
    } else {
        t.marker.person
    };
    let colour = match mark.selection {
        Some(Selection::Track(id)) if !mark.urgent => track_colour(id),
        _ => ink,
    };
    let radius = size * 0.48;
    if mark.style == MarkStyle::Scripted {
        let ring = Stroke::new(2.0, t.text.muted.egui());
        p.circle_stroke(c, radius * 1.1, ring);
        p.circle_stroke(c, radius * 0.45, Stroke::new(1.0, t.text.muted.egui()));
        return;
    }
    if selected || mark.urgent {
        p.circle_stroke(c, radius * 1.8, Stroke::new(1.5, ink.egui_alpha(156)));
    }
    if access || receiver {
        let r = Rect::from_center_size(c, vec2(size, size));
        p.add(t.control_shadow().as_shape(r, t.radius()));
        p.rect(
            r,
            t.radius(),
            t.surface.panel.egui(),
            Stroke::new(1.5, ink.egui()),
            StrokeKind::Inside,
        );
        let icon = if receiver {
            Icon::Receiver
        } else {
            Icon::Signal
        };
        icon.paint(p, c, size * 0.69, ink.egui());
    } else if mark.style == MarkStyle::Held {
        p.circle_filled(c, radius, t.surface.panel.egui());
        p.circle_filled(c, radius, ink.egui_alpha(42));
        p.circle_stroke(c, radius, Stroke::new(1.25, ink.egui_alpha(135)));
        Icon::Person.paint(p, c, size * 0.68, ink.egui());
    } else {
        p.circle_filled(c, radius * 1.68, colour.egui_alpha(38));
        p.circle_stroke(c, radius * 1.68, Stroke::new(1.25, colour.egui_alpha(95)));
        p.circle_filled(c, radius + 2.5, t.surface.panel.egui());
        p.circle_filled(c, radius, ink.egui());
        Icon::Person.paint(p, c, size * 0.68, t.text.on_accent.egui());
    }
}

fn place(
    c: Pos2,
    size: egui::Vec2,
    distance: f32,
    bounds: Rect,
    occupied: &[Rect],
) -> Option<Rect> {
    let vertical = vec2(0.0, distance + size.y * 0.5);
    let horizontal = vec2(distance + size.x * 0.5, 0.0);
    [-vertical, vertical, horizontal, -horizontal]
        .into_iter()
        .map(|delta| Rect::from_center_size(c + delta, size))
        .find(|r| bounds.contains_rect(*r) && occupied.iter().all(|other| !other.intersects(*r)))
}

fn label(p: &Painter, t: &Theme, mark: &Mark, occupied: &mut Vec<Rect>, selected: bool) {
    let accent = if mark.urgent {
        t.alarm.high
    } else {
        t.accent.selection
    };
    let solid = mark.urgent || selected;
    let (ink, fill) = if solid {
        (t.text.on_accent, accent)
    } else {
        (t.text.primary, t.surface.panel)
    };
    let text = p.layout_no_wrap(mark.label.clone(), t.strong(TypeStep::Meta), ink.egui());
    let body = t.size.body;
    let track = if let Some(Selection::Track(id)) = mark.selection
        && mark.style != MarkStyle::Held
    {
        Some(id)
    } else {
        None
    };
    let dot = if track.is_some() && !solid { body } else { 0.0 };
    let size = text.size() + vec2(body * 1.35 + dot, body * 0.6);
    let c = mark.position;
    let Some(rect) = place(
        c,
        size,
        t.control() * 1.08,
        p.clip_rect().shrink(2.0),
        occupied,
    ) else {
        return;
    };
    occupied.push(rect.expand(3.0));
    let end = rect.clamp(c);
    let start = c + (end - c).normalized() * t.control() * 0.54;
    p.extend(Shape::dashed_line(
        &[start, end],
        Stroke::new(1.2, accent.egui()),
        2.2,
        2.2,
    ));
    let radius = size.y * 0.5;
    p.add(t.control_shadow().as_shape(rect, radius));
    p.rect(
        rect,
        radius,
        fill.egui(),
        Stroke::new(1.0, accent.egui()),
        StrokeKind::Inside,
    );
    if let Some(id) = track
        && !solid
    {
        let centre = rect.left_center() + vec2(body, 0.0);
        p.circle_filled(centre, body * 0.3, track_colour(id).egui());
        p.circle_stroke(centre, body * 0.3, Stroke::new(1.0, t.text.primary.egui()));
    }
    p.galley(
        rect.center() - (text.size() - vec2(dot, 0.0)) * 0.5,
        text,
        ink.egui(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_avoid_other_markers_and_stay_inside_the_plan() {
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(200., 140.));
        let point = egui::pos2(100., 15.);
        let taken = Rect::from_center_size(egui::pos2(100., 70.), vec2(50., 28.));
        let result = place(point, vec2(48., 24.), 28., bounds, &[taken]).unwrap();
        assert!(bounds.contains_rect(result));
        assert!(!result.intersects(taken));
        assert!(place(point, vec2(300., 24.), 28., bounds, &[]).is_none());
    }
}
