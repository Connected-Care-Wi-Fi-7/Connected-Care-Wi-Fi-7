//! Real-stage layers on the plan and in the 3D view: alert zones and the
//! reflection ray.

use bevy::prelude::{Vec2, Vec3};
use bevy_egui::egui::{Align2, Painter, Shape, Stroke, vec2};
use cc_pipeline::ESTIMATED_TRACK_ID;

use super::{Feed, plan::Lens};
use crate::theme::{Theme, TypeStep};

/// Alert zones as outlined floor areas, each named in the corner that is
/// top-left on the plan. A zone partly behind the 3D camera is skipped.
pub(super) fn zones(p: &Painter, t: &Theme, lens: Lens, feed: &Feed) {
    let ink = t.accent.selection;
    let stroke = Stroke::new(1.5, ink.egui_alpha(170));
    for (name, [x0, y0], [x1, y1]) in &feed.overlay.zones {
        // Clockwise on screen, from the plan's top-left corner.
        let corners = [[x0, y1], [x1, y1], [x1, y0], [x0, y0]]
            .map(|[&x, &y]| lens.project(feed.room.floor_position(x, y)));
        let Some(corners) = corners.into_iter().collect::<Option<Vec<_>>>() else {
            continue;
        };
        let label = corners[0] + vec2(t.space(0.5), t.space(0.4));
        p.add(Shape::convex_polygon(corners, ink.egui_alpha(18), stroke));
        p.text(
            label,
            Align2::LEFT_TOP,
            name,
            t.font(TypeStep::Meta),
            ink.egui(),
        );
    }
}

/// The latest reflection's bearing from the reference receiver, level with
/// it. It ends at the estimated position when there is one, otherwise at the
/// room edge.
pub(super) fn ray(p: &Painter, t: &Theme, lens: Lens, feed: &Feed) {
    let Some((_, receiver)) = feed
        .overlay
        .devices
        .as_ref()
        .and_then(|d| d.receivers.first())
    else {
        return;
    };
    let Some(reflection) = feed.pipeline.frame.reflections.first() else {
        return;
    };
    let (sin, cos) = reflection.bearing_rad.sin_cos();
    // Project +y runs into the screen, which is Bevy -z.
    let direction = Vec3::new(cos as f32, 0.0, -sin as f32);
    let edge = edge_distance(*receiver, direction, feed.room.footprint());
    let reach = feed
        .trails
        .active
        .get(&ESTIMATED_TRACK_ID)
        .map_or(edge, |trail| {
            receiver.with_y(0.0).distance(trail.latest).min(edge)
        });
    let (Some(start), Some(end)) = (
        lens.project(*receiver),
        lens.project(*receiver + direction * reach),
    ) else {
        return;
    };
    let stroke = Stroke::new(1.75, t.marker.receiver.egui_alpha(210));
    p.extend(Shape::dashed_line(&[start, end], stroke, 6.0, 4.0));
}

/// How far a level ray from `start` runs before it leaves the floor plan.
fn edge_distance(start: Vec3, direction: Vec3, size: Vec2) -> f32 {
    let exit = |from: f32, towards: f32, low: f32, high: f32| {
        if towards > f32::EPSILON {
            (high - from) / towards
        } else if towards < -f32::EPSILON {
            (low - from) / towards
        } else {
            f32::INFINITY
        }
    };
    let x = exit(start.x, direction.x, 0.0, size.x);
    let z = exit(start.z, direction.z, -size.y, 0.0);
    x.min(z).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ray_stops_at_the_room_edge() {
        let size = Vec2::new(5.0, 4.0);
        // The demo receiver on the y = 0 wall, 1 m up.
        let receiver = Vec3::new(3.0, 1.0, 0.0);
        let into_room = Vec3::NEG_Z;
        assert_eq!(edge_distance(receiver, into_room, size), 4.0);
        assert_eq!(edge_distance(receiver, Vec3::X, size), 2.0);
        assert_eq!(edge_distance(receiver, Vec3::NEG_X, size), 3.0);
        let diagonal = Vec3::new(1.0, 0.0, -1.0).normalize();
        assert!((edge_distance(receiver, diagonal, size) - 2.0 * 2f32.sqrt()).abs() < 1e-5);
        // Pointing out through the wall it stands on, nothing is drawn.
        assert_eq!(edge_distance(receiver, Vec3::Z, size), 0.0);
    }
}
