//! Diagram markers with short leaders and collision-aware label placement.

use bevy_egui::egui::{self, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, vec2};
use cc_pipeline::ESTIMATED_TRACK_ID;

use super::{
    Feed,
    icons::Icon,
    plan::{Plan, Projection, Selection},
};
use crate::{
    alert_log::AlertLog,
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
    projection: Projection,
    feed: &Feed,
    log: &AlertLog,
    plan: &mut Plan,
) {
    let now = feed.time.elapsed_secs_f64();
    let mut points = Vec::new();
    if plan.ghost && feed.pipeline.estimated() {
        for truth in &feed.pipeline.frame.ground_truth {
            let at = feed.room.floor_position(truth.position.x, truth.position.y);
            points.push(Mark {
                position: projection.project(at),
                selection: None,
                label: "Scripted position".into(),
                urgent: false,
                style: MarkStyle::Scripted,
            });
        }
    }
    if let Some(point) = feed.trails.held_position() {
        points.push(Mark {
            position: projection.project(point),
            selection: Some(Selection::Track(ESTIMATED_TRACK_ID)),
            label: "no reflection".into(),
            urgent: false,
            style: MarkStyle::Held,
        });
    }
    let trails = &feed.trails.active;
    for (&id, trail) in trails {
        let position = projection.project(trail.position(now, theme));
        if plan.trails {
            let mut prev = None;
            let len = trail.history.len();
            let colour = track_colour(id);
            for (index, point) in trail
                .history
                .iter()
                .map(|&v| projection.project(v))
                .chain([position])
                .enumerate()
            {
                if let Some(previous) = prev {
                    let t = index as f32 / len.max(1) as f32;
                    p.line_segment(
                        [previous, point],
                        Stroke::new(
                            1.5 + t * 2.0,
                            theme.surface.canvas.mix(colour, 0.15 + t * 0.85).egui(),
                        ),
                    );
                }
                prev = Some(point);
            }
        }
        let urgent = log
            .ordered()
            .take(log.unacknowledged_high())
            .any(|a| a.track_id() == Some(id));
        points.push(Mark {
            position,
            selection: Some(Selection::Track(id)),
            label: format!("Track {id}"),
            urgent,
            style: MarkStyle::Normal,
        });
    }
    for centre in feed
        .room
        .centroids(&feed.occupancy, feed.stats.positions_available())
    {
        // The demo delivers both an occupancy centroid and the corresponding
        // track on each tick. Do not draw a second person at that reading.
        if !trails.values().any(|t| t.latest == centre) {
            points.push(Mark {
                position: projection.project(centre),
                selection: None,
                label: "Person".into(),
                urgent: false,
                style: MarkStyle::Normal,
            });
        }
    }
    for (i, (name, ap)) in feed.devices().access_points.iter().enumerate() {
        points.push(Mark {
            position: projection.project(*ap),
            selection: Some(Selection::AccessPoint(i)),
            label: name.clone(),
            urgent: false,
            style: MarkStyle::Normal,
        });
    }
    for (i, (id, point)) in feed.devices().receivers.iter().enumerate() {
        points.push(Mark {
            position: projection.project(*point),
            selection: Some(Selection::Receiver(i)),
            label: id.clone(),
            urgent: false,
            style: MarkStyle::Normal,
        });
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
        marker(p, theme, mark, selected || hovered);
        if mark.style != MarkStyle::Held && (plan.labels || selected || hovered) {
            label(p, theme, mark, &mut occupied, selected);
        }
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
