//! Real-stage layers on the plan: alert zones and the reflection ray.

use bevy_egui::egui::{Align2, Painter, Rect, Shape, Stroke, StrokeKind, vec2};
use cc_pipeline::ESTIMATED_TRACK_ID;

use super::{Feed, plan::Projection};
use crate::theme::{Theme, TypeStep};

/// Alert zones as outlined rectangles, each named in its top-left corner.
pub(super) fn zones(p: &Painter, t: &Theme, projection: Projection, feed: &Feed) {
    let ink = t.accent.selection;
    let stroke = Stroke::new(1.5, ink.egui_alpha(170));
    for (name, min, max) in &feed.overlay.zones {
        let [a, b] = [min, max].map(|&[x, y]| projection.project(feed.room.floor_position(x, y)));
        let rect = Rect::from_two_pos(a, b);
        p.rect(rect, 0.0, ink.egui_alpha(18), stroke, StrokeKind::Inside);
        p.text(
            rect.left_top() + vec2(t.space(0.5), t.space(0.4)),
            Align2::LEFT_TOP,
            name,
            t.font(TypeStep::Meta),
            ink.egui(),
        );
    }
}

/// The latest reflection's bearing from the reference receiver. It ends at
/// the estimated position when there is one, otherwise past the room edge.
pub(super) fn ray(p: &Painter, t: &Theme, projection: Projection, feed: &Feed) {
    let Some((_, [x, y])) = feed.overlay.receiver else {
        return;
    };
    let Some(reflection) = feed.pipeline.frame.reflections.first() else {
        return;
    };
    let reach = feed.trails.0.get(&ESTIMATED_TRACK_ID).map_or_else(
        || f64::from(feed.room.footprint().length()),
        |trail| {
            let [tx, ty] = feed.room.project_position(trail.latest);
            (tx - x).hypot(ty - y)
        },
    );
    let (sin, cos) = reflection.bearing_rad.sin_cos();
    let [start, end] = [(x, y), (x + cos * reach, y + sin * reach)]
        .map(|(x, y)| projection.project(feed.room.floor_position(x, y)));
    let stroke = Stroke::new(1.75, t.marker.receiver.egui_alpha(210));
    p.with_clip_rect(projection.floor)
        .extend(Shape::dashed_line(&[start, end], stroke, 6.0, 4.0));
}
