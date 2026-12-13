//! Map labels drawn with egui over the Bevy scene: access point and track
//! pills (Figma blueprint labels) and the room size.

use bevy::prelude::*;
use bevy_egui::egui::{self, Align2, Painter, vec2};
use cc_core::Track;

use super::widgets::{self, Marker};
use crate::{
    scene::Room,
    theme::{Theme, TypeStep},
};

/// Projects scene positions to egui points.
pub(super) struct Projection<'a> {
    pub camera: &'a Camera,
    pub transform: &'a GlobalTransform,
    /// Logical pixels per egui point, inverted.
    pub factor: f32,
}

impl Projection<'_> {
    fn project(&self, position: Vec3) -> Option<egui::Pos2> {
        self.camera
            .world_to_viewport(self.transform, position)
            .ok()
            .map(|point| egui::pos2(point.x * self.factor, point.y * self.factor))
    }
}

pub(super) fn show(
    painter: &Painter,
    theme: &Theme,
    projection: &Projection,
    room: &Room,
    tracks: &[Track],
) {
    for (index, &ap) in room.access_points().iter().enumerate() {
        if let Some(point) = projection.project(ap) {
            let text = format!("AP {}", index + 1);
            widgets::pill(
                painter,
                theme,
                point + vec2(12.0, 0.0),
                Align2::LEFT_CENTER,
                &text,
                None,
            );
        }
    }

    for track in tracks {
        let (x, y) = (track.position.x, track.position.y);
        if !(x.is_finite() && y.is_finite()) {
            continue;
        }
        if let Some(point) = projection.project(room.floor_position(x, y)) {
            let text = format!("Track {}", track.id);
            let dot = Some(Marker::Track(track.id));
            widgets::pill(
                painter,
                theme,
                point + vec2(0.0, -16.0),
                Align2::CENTER_BOTTOM,
                &text,
                dot,
            );
        }
    }

    if let Some(corner) = projection.project(Vec3::ZERO) {
        let [width, depth] = room.footprint().to_array();
        painter.text(
            corner + vec2(0.0, 10.0),
            Align2::LEFT_TOP,
            format!("{width} m × {depth} m"),
            theme.font(TypeStep::Meta),
            theme.text.muted.egui(),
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
    let track = if let Some(Selection::Track(id)) = mark.selection {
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
