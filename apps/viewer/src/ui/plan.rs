//! Top-down floor plan, in egui points. One projection drives the grid, the
//! moving markers, hit testing and labels, even mid-resize on a scaled display.

use bevy::prelude::{Vec2, Vec3};
use bevy_egui::egui::{
    self, Align2, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::{Feed, PanelVisibility, ViewMode, icons::Icon, map_labels, widgets};
use crate::{
    alert_log::AlertLog,
    scene::{Room, grid_lines},
    theme::{Theme, TypeStep},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Selection {
    Track(u64),
    AccessPoint(usize),
    Receiver(usize),
}

pub(super) struct Plan {
    pub(super) selection: Option<Selection>,
    displayed: CameraPose,
    zoom: f32,
    offset: egui::Vec2,
    grid: bool,
    pub(super) labels: bool,
    pub(super) trails: bool,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            selection: None,
            displayed: CameraPose::default(),
            zoom: 1.0,
            offset: egui::Vec2::ZERO,
            grid: true,
            labels: true,
            trails: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CameraPose {
    zoom: f32,
    offset: egui::Vec2,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            offset: egui::Vec2::ZERO,
        }
    }
}

impl CameraPose {
    // Use the existing frame clock. egui's animate_value would request an
    // immediate extra repaint on every frame a tracked person moves.
    fn advance(&mut self, goal: Self, delta: f32, duration: f32) {
        if duration <= 0.0
            || delta >= duration
            || ((goal.zoom - self.zoom).abs() < 0.0001
                && (goal.offset - self.offset).length_sq() < 0.01)
        {
            *self = goal;
            return;
        }
        // Frame-rate independent exponential easing, 99% there at duration.
        let fraction = 1.0 - 0.01_f32.powf(delta / duration);
        self.zoom += (goal.zoom - self.zoom) * fraction;
        self.offset += (goal.offset - self.offset) * fraction;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Projection {
    pub(super) floor: Rect,
    pub(super) scale: f32,
}

impl Projection {
    fn fit(rect: Rect, footprint: Vec2) -> Self {
        let scale = (rect.width() / footprint.x).min(rect.height() / footprint.y);
        let floor = Rect::from_center_size(rect.center(), vec2(footprint.x, footprint.y) * scale);
        Self { floor, scale }
    }

    pub(super) fn project(self, position: Vec3) -> Pos2 {
        self.floor.left_bottom() + vec2(position.x, position.z) * self.scale
    }
}

impl Plan {
    fn reset(&mut self) {
        self.selection = None;
        self.offset = egui::Vec2::ZERO;
        self.zoom = 1.0;
    }

    pub(super) fn select(&mut self, selection: Selection) {
        if self.selection == Some(selection) {
            self.reset();
        } else {
            self.selection = Some(selection);
            self.zoom = 1.65;
        }
    }

    fn zoom_by(&mut self, factor: f32, pointer: egui::Vec2) {
        let zoom = (self.zoom * factor).clamp(1.0, 4.0);
        self.offset = pointer + (self.offset - pointer) * (zoom / self.zoom);
        self.zoom = zoom;
        if zoom == 1.0 {
            self.reset();
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_motion_uses_elapsed_time_and_respects_reduced_motion() {
        let mut pose = CameraPose::default();
        let goal = CameraPose {
            zoom: 2.0,
            offset: vec2(200., -40.),
        };
        pose.advance(goal, 1. / 60., 0.18);
        assert!(pose.zoom > 1.0 && pose.zoom < goal.zoom);
        assert!((pose.offset.x / 200.0 - (pose.zoom - 1.0)).abs() < 1e-5);
        let mut faster = CameraPose::default();
        for _ in 0..2 {
            faster.advance(goal, 1. / 120., 0.18);
        }
        assert!((faster.zoom - pose.zoom).abs() < 1e-5);
        pose.advance(goal, 1. / 60., 0.0);
        assert_eq!(pose, goal);
    }

    #[test]
    fn fit_keeps_room_in_view_at_every_panel_width_and_scale() {
        for (w, h) in [(310., 510.), (600., 680.), (1720., 740.)] {
            let area = Rect::from_min_size(pos2(151., 72.), vec2(w, h));
            let viewport = Projection::fit(area, bevy::prelude::Vec2::new(5., 4.));
            assert!(area.expand(0.01).contains_rect(viewport.floor));
            assert_eq!(viewport.project(Vec3::ZERO), viewport.floor.left_bottom());
            assert!(
                (viewport.project(Vec3::new(5., 0., -4.)) - viewport.floor.right_top()).length()
                    < 0.01
            );
            assert!((viewport.floor.width() / viewport.floor.height() - 1.25).abs() < 0.001);
        }
    }

    #[test]
    fn zoom_keeps_the_inspected_point_fixed_and_fit_restores_defaults() {
        let mut plan = Plan::default();
        let pointer = vec2(33., -12.);
        plan.zoom_by(1.5, pointer);
        assert_eq!(pointer * plan.zoom + plan.offset, pointer);
        plan.zoom_by(f32::MAX, pointer);
        assert!(plan.zoom.is_finite() && plan.offset.is_finite());
        plan.reset();
        assert_eq!(plan.zoom, 1.0);
        assert_eq!(plan.offset, egui::Vec2::ZERO);
    }

    #[test]
    fn selecting_an_item_twice_returns_to_the_whole_plan() {
        let mut plan = Plan::default();
        plan.select(Selection::Track(2));
        assert!(plan.zoom > 1.0);
        plan.select(Selection::Track(2));
        assert!(plan.selection.is_none());
        assert_eq!(plan.zoom, 1.0);
    }
}
