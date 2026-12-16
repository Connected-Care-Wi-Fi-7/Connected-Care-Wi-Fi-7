//! The 3D room view's orbit camera (#27), kept free of Bevy systems and egui
//! so the plan panel can steer it and project labels with the same maths.

use bevy::{
    camera::{CameraProjection, PerspectiveProjection},
    prelude::*,
};

use crate::scene::Room;

/// Steepest look down, in radians. Straight down would lose the yaw.
const MAX_PITCH: f32 = 1.45;
/// Shallowest look down, in radians, so the camera stays above the floor.
const MIN_PITCH: f32 = 0.05;
/// Radians turned per point dragged.
const TURN_PER_POINT: f32 = 0.008;

/// Where the 3D camera is: looking at `focus` from `distance` metres away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Orbit {
    /// The point the camera looks at and turns around.
    pub(crate) focus: Vec3,
    /// Turn around the vertical axis, in radians.
    yaw: f32,
    /// Angle below the horizon, in radians.
    pitch: f32,
    /// Distance from the focus, in metres.
    distance: f32,
    /// The distance that shows the whole room, which bounds zoom.
    fit: f32,
}

impl Orbit {
    /// A three-quarter view that shows the whole room.
    pub(crate) fn fit(room: &Room) -> Self {
        let size = room.footprint();
        let fit = size.x.max(size.y).max(room.height()) * 1.6;
        Self {
            focus: room.centre().with_y(room.height() * 0.5),
            yaw: -0.6,
            pitch: 0.6,
            distance: fit,
            fit,
        }
    }

    /// Turns around the focus by a pointer drag, in points.
    pub(crate) fn rotate(&mut self, drag: Vec2) {
        self.yaw -= drag.x * TURN_PER_POINT;
        self.pitch = (self.pitch + drag.y * TURN_PER_POINT).clamp(MIN_PITCH, MAX_PITCH);
    }

    /// Moves the focus so the room follows the pointer. `drag` is in points
    /// and `height` is the viewport height in points.
    pub(crate) fn pan(&mut self, drag: Vec2, height: f32) {
        let fov = PerspectiveProjection::default().fov;
        let metres_per_point = 2.0 * self.distance * (fov * 0.5).tan() / height.max(1.0);
        let rotation = self.transform().rotation;
        let shift = (rotation * Vec3::X * -drag.x + rotation * Vec3::Y * drag.y) * metres_per_point;
        self.focus += shift;
    }

    /// Moves closer (factor below 1) or further away, within sensible limits.
    pub(crate) fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.distance = (self.distance * factor).clamp(self.fit * 0.15, self.fit * 2.5);
        }
    }

    /// How far in the view is, as a percentage like the 2D zoom readout.
    pub(crate) fn zoom_percent(&self) -> f32 {
        self.fit / self.distance * 100.0
    }

    /// The camera's place and direction.
    pub(crate) fn transform(&self) -> Transform {
        let turn = Quat::from_euler(EulerRot::YXZ, self.yaw, -self.pitch, 0.0);
        Transform::from_translation(self.focus + turn * Vec3::Z * self.distance)
            .looking_at(self.focus, Vec3::Y)
    }

    /// World to clip space for a viewport with this width-to-height ratio,
    /// matching what Bevy renders, so labels sit on the 3D markers.
    pub(crate) fn clip_from_world(&self, aspect: f32) -> Mat4 {
        let projection = PerspectiveProjection {
            aspect_ratio: aspect,
            ..default()
        };
        projection.get_clip_from_view() * self.transform().to_matrix().inverse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ScenePlugin;

    fn orbit() -> Orbit {
        let space =
            cc_mapping::SpaceConfig::from_toml(include_str!("../../../config/space.example.toml"))
                .unwrap();
        Orbit::fit(&ScenePlugin::new(space).room_for_tests())
    }

    #[test]
    fn the_focus_projects_to_the_centre_of_the_view() {
        let orbit = orbit();
        let clip = orbit.clip_from_world(1.5) * orbit.focus.extend(1.0);
        assert!(clip.w > 0.0);
        assert!((clip.truncate().truncate() / clip.w).abs().max_element() < 1e-4);
    }

    #[test]
    fn rotating_keeps_the_camera_above_the_floor_and_at_its_distance() {
        let mut orbit = orbit();
        orbit.rotate(Vec2::new(300.0, -10_000.0));
        let eye = orbit.transform().translation;
        assert!(eye.y > orbit.focus.y);
        assert!((eye.distance(orbit.focus) - orbit.distance).abs() < 1e-3);
        orbit.rotate(Vec2::new(0.0, 10_000.0));
        assert!(orbit.transform().translation.y > orbit.focus.y);
    }

    #[test]
    fn panning_moves_the_focus_with_the_pointer_and_zoom_is_bounded() {
        let mut orbit = orbit();
        let before = orbit.focus;
        orbit.pan(Vec2::new(100.0, 0.0), 400.0);
        // Dragging right moves the room right, so the focus moves left.
        let right = orbit.transform().rotation * Vec3::X;
        assert!((orbit.focus - before).dot(right) < 0.0);
        orbit.zoom(0.0001);
        assert!(orbit.distance > 0.0);
        orbit.zoom(f32::NAN);
        orbit.zoom(1e6);
        assert_eq!(orbit.zoom_percent(), 40.0);
    }
}
