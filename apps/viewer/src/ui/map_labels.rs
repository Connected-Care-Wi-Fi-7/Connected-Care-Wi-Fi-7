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
