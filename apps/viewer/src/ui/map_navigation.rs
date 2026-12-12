//! Pointer controls for the orthographic floor plan.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use crate::scene::Room;

const MAX_ZOOM: f32 = 5.0;
const ZOOM_STEP: f32 = 1.25;

/// Navigation input from one egui frame, applied before the next camera update.
#[derive(Default, Resource)]
pub(super) struct MapNavigation {
    pan: Vec2,
    zoom: Option<(f32, Vec2)>,
    fit: bool,
}

impl MapNavigation {
    /// Adds navigation buttons to the existing floor-plan panel.
    pub(super) fn buttons(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (label, tooltip, factor) in [
                ("−", "Zoom out", ZOOM_STEP.recip()),
                ("+", "Zoom in", ZOOM_STEP),
            ] {
                if ui.button(label).on_hover_text(tooltip).clicked() {
                    self.zoom = Some((factor, Vec2::ZERO));
                }
            }
            self.fit = ui.button("Fit").clicked();
        });
        ui.weak("Scroll to zoom · Drag to pan");
    }

    fn capture(&mut self, ctx: &egui::Context) {
        let rect = ctx.viewport_rect();
        if !rect.is_positive() {
            return;
        }
        let ui = egui::Ui::new(
            ctx.clone(),
            egui::Id::new("map-navigation"),
            egui::UiBuilder::new()
                .layer_id(egui::LayerId::background())
                .max_rect(rect),
        );
        let map = ui
            .interact(rect, ui.id().with("pan"), egui::Sense::drag())
            .on_hover_and_drag_cursor(egui::CursorIcon::Grab);
        let mut pan = map.drag_delta();
        if let Some(pointer) = map.hover_pos() {
            let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
            pan.x += scroll.x;
            let factor = pinch * (scroll.y / 180.0).clamp(-1.0, 1.0).exp();
            if factor != 1.0 && factor.is_finite() && factor > 0.0 {
                let anchor = (pointer - rect.center()) / rect.size();
                self.zoom = Some((factor, Vec2::new(anchor.x, anchor.y)));
            }
        }
        let pan = pan / rect.size();
        self.pan = Vec2::new(pan.x, pan.y);
    }

    fn camera_view(&self, footprint: Vec2, centre: Vec2, span: Vec2, scale: f32) -> (Vec2, f32) {
        let min = Vec2::new(0.0, -footprint.y);
        let max = Vec2::new(footprint.x, 0.0);
        if self.fit {
            return ((min + max) * 0.5, 1.0);
        }
        let mut centre = centre - self.pan * span;
        let mut new_scale = scale;
        if let Some((factor, anchor)) = self.zoom {
            new_scale = (scale / factor).clamp(MAX_ZOOM.recip(), 1.0);
            // Shift the camera so the floor point under the cursor stays fixed.
            centre += anchor * span * (1.0 - new_scale / scale);
        }
        (centre.clamp(min, max), new_scale)
    }
}

/// Reads the map gesture after the panels have registered their controls.
pub(super) fn capture(mut contexts: EguiContexts, mut navigation: ResMut<MapNavigation>) -> Result {
    navigation.capture(contexts.ctx_mut()?);
    Ok(())
}

/// Updates the camera before Bevy projects both the floor plan and its labels.
pub(super) fn apply(
    mut navigation: ResMut<MapNavigation>,
    room: Res<Room>,
    camera: Single<(&mut Projection, &mut Transform), With<Camera3d>>,
) {
    let input = std::mem::take(&mut *navigation);
    if input.pan == Vec2::ZERO && input.zoom.is_none() && !input.fit {
        return;
    }
    let (mut projection, mut transform) = camera.into_inner();
    let Projection::Orthographic(ortho) = projection.as_mut() else {
        return;
    };
    let centre = Vec2::new(transform.translation.x, transform.translation.z);
    let span = ortho.area.size();
    let (new_centre, scale) = input.camera_view(room.footprint(), centre, span, ortho.scale);
    transform.translation.x = new_centre.x;
    transform.translation.z = new_centre.y;
    ortho.scale = scale;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_over_a_panel_leaves_the_map_alone() {
        let context = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let run_frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..default()
            };
            let mut navigation = MapNavigation::default();
            let mut output = context.run_ui(input, |ui| {
                let panel = egui::Window::new("Floor plan").fixed_pos(egui::pos2(16.0, 16.0));
                panel.show(ui.ctx(), |ui| navigation.buttons(ui));
                navigation.capture(ui.ctx());
            });
            output.textures_delta.clear();
            navigation.zoom
        };
        let scroll_at = |position| {
            run_frame(vec![
                egui::Event::PointerMoved(position),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 100.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ])
        };
        run_frame(vec![]);
        run_frame(vec![]);
        assert_eq!(scroll_at(egui::pos2(30.0, 40.0)), None);
        let (factor, anchor) = scroll_at(screen.center()).unwrap();
        assert!(factor > 1.0);
        assert_eq!(anchor, Vec2::ZERO);
    }

    #[test]
    fn zoom_keeps_the_cursor_over_the_same_floor_point() {
        let room = Vec2::new(8.0, 6.0);
        let centre = Vec2::new(4.0, -3.0);
        let span = Vec2::new(10.0, 8.0);
        let anchor = Vec2::new(0.2, -0.25);
        let input = MapNavigation {
            zoom: Some((2.0, anchor)),
            ..default()
        };
        let (position, scale) = input.camera_view(room, centre, span, 1.0);
        assert_eq!(scale, 0.5);
        assert_eq!(position + anchor * span * scale, centre + anchor * span);
    }

    #[test]
    fn pan_and_zoom_are_bounded_and_fit_restores_the_original_view() {
        let room = Vec2::new(8.0, 6.0);
        let input = MapNavigation {
            pan: Vec2::new(5.0, -5.0),
            zoom: Some((100.0, Vec2::ZERO)),
            ..default()
        };
        let (position, scale) = input.camera_view(room, Vec2::new(4.0, -3.0), room, 1.0);
        assert_eq!(position, Vec2::ZERO);
        assert_eq!(scale, 0.2);
        let fit = MapNavigation {
            fit: true,
            ..default()
        };
        let restored = fit.camera_view(room, position, room, scale);
        assert_eq!(restored, (Vec2::new(4.0, -3.0), 1.0));
    }
}
