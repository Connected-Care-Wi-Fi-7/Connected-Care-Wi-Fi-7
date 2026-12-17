//! Top-down floor plan, in egui points. One projection drives the grid, the
//! moving markers, hit testing and labels, even mid-resize on a scaled display.

use bevy::prelude::{Mat4, UVec2, Vec2, Vec3, Vec4Swizzles};
use bevy_egui::egui::{
    self, Align2, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::{Feed, PanelVisibility, ViewMode, icons::Icon, map_labels, overlays, widgets};
use crate::{
    alert_log::AlertLog,
    orbit::Orbit,
    room_view::track_position,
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
    pub(super) cells: bool,
    pub(super) labels: bool,
    pub(super) trails: bool,
    /// Draw the scripted occupant behind each estimated position.
    pub(super) ghost: bool,
    ray: bool,
    zones: bool,
    /// Show the 3D room view instead of the 2D plan. 2D is the default.
    pub(super) three_d: bool,
    /// The rendered 3D room, when the app has the 3D view.
    pub(super) room_texture: Option<egui::TextureId>,
    /// The size the 3D image should be, in physical pixels.
    pub(super) room_size: UVec2,
    /// The 3D camera, once the 3D view has been shown. `None` refits it.
    pub(super) orbit: Option<Orbit>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            selection: None,
            displayed: CameraPose::default(),
            zoom: 1.0,
            offset: egui::Vec2::ZERO,
            grid: true,
            cells: true,
            labels: true,
            trails: true,
            ghost: true,
            ray: true,
            zones: true,
            three_d: false,
            room_texture: None,
            room_size: UVec2::ONE,
            orbit: None,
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

/// Where a room point is drawn: on the 2D plan, or seen by the 3D camera.
#[derive(Clone, Copy)]
pub(super) enum Lens {
    /// The top-down plan. Height is ignored.
    Plan(Projection),
    /// The 3D view in `viewport`, through the orbit camera.
    Room {
        clip_from_world: Mat4,
        viewport: Rect,
    },
}

impl Lens {
    /// Screen position of a room point, or `None` behind the 3D camera.
    pub(super) fn project(self, position: Vec3) -> Option<Pos2> {
        match self {
            Self::Plan(projection) => Some(projection.project(position)),
            Self::Room {
                clip_from_world,
                viewport,
            } => {
                let clip = clip_from_world * position.extend(1.0);
                if clip.w <= f32::EPSILON {
                    return None;
                }
                let ndc = clip.xy() / clip.w;
                let x = viewport.left() + (ndc.x + 1.0) * 0.5 * viewport.width();
                let y = viewport.top() + (1.0 - ndc.y) * 0.5 * viewport.height();
                Some(pos2(x, y))
            }
        }
    }
}

impl Plan {
    /// The real-stage layers the layers menu has switched on.
    fn overlays(&self, p: &Painter, theme: &Theme, lens: Lens, feed: &Feed) {
        if self.zones {
            overlays::zones(p, theme, lens, feed);
        }
        if self.ray {
            overlays::ray(p, theme, lens, feed);
        }
    }

    fn reset(&mut self) {
        self.selection = None;
        self.orbit = None;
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

    /// Steers the 3D camera with the pointer: drag turns, right-drag or
    /// Shift-drag pans, scrolling zooms, double-click refits. A selected item
    /// stays in the centre. Returns where room points land in the viewport.
    fn orbit_view(&mut self, ui: &Ui, theme: &Theme, viewport: Rect, feed: &Feed) -> Lens {
        let drag = ui.interact(viewport, ui.id().with("orbit"), Sense::click_and_drag());
        if drag.double_clicked() {
            self.reset();
        }
        let now = feed.time.elapsed_secs_f64();
        let followed = self.selection.and_then(|selection| match selection {
            Selection::Track(id) => (feed.trails.active.get(&id))
                .map(|trail| {
                    track_position(id, trail.position(now, theme), &feed.room, &feed.tracks)
                })
                // Keep following the estimate through a brief reflection gap.
                .or_else(|| {
                    (feed.trails.held_position()).filter(|_| id == cc_pipeline::ESTIMATED_TRACK_ID)
                }),
            Selection::AccessPoint(i) => feed.devices().access_points.get(i).map(|(_, p)| *p),
            Selection::Receiver(i) => feed.devices().receivers.get(i).map(|(_, p)| *p),
        });
        if followed.is_none() {
            self.selection = None;
        }
        let orbit = self.orbit.get_or_insert_with(|| Orbit::fit(&feed.room));
        if let Some(point) = followed {
            // Glide to the selection rather than jump.
            let t = 1.0 - (-feed.time.delta_secs() * 8.0).exp();
            orbit.focus = orbit.focus.lerp(point, t);
        }
        let delta = drag.drag_delta();
        let shift = ui.input(|input| input.modifiers.shift);
        let pan = drag.dragged_by(egui::PointerButton::Secondary)
            || drag.dragged_by(egui::PointerButton::Middle)
            || (shift && drag.dragged_by(egui::PointerButton::Primary));
        if pan {
            self.selection = None;
            orbit.pan(Vec2::new(delta.x, delta.y), viewport.height());
            ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        } else if drag.dragged_by(egui::PointerButton::Primary) {
            orbit.rotate(Vec2::new(delta.x, delta.y));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if drag.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if drag.hover_pos().is_some() {
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            if wheel.abs() > 0.01 {
                orbit.zoom((-wheel * 0.004).exp());
            }
        }
        Lens::Room {
            clip_from_world: orbit.clip_from_world(viewport.aspect_ratio()),
            viewport,
        }
    }

    /// One press of the zoom buttons, in whichever view is shown.
    fn zoom_step(&mut self, factor: f32) {
        if self.three_d
            && let Some(orbit) = self.orbit.as_mut()
        {
            orbit.zoom(1.0 / factor);
        } else {
            self.zoom_by(factor, egui::Vec2::ZERO);
        }
    }

    fn zoom_percent(&self) -> f32 {
        match self.orbit {
            Some(orbit) if self.three_d => orbit.zoom_percent(),
            _ => self.zoom * 100.0,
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

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        feed: &Feed,
        log: &AlertLog,
        panels: &mut PanelVisibility,
        mode: ViewMode,
    ) {
        let rect = ui.max_rect();
        let h = theme.control();
        if rect.width() < h * 3.0 || rect.height() < h * 3.0 {
            return;
        }
        let p = ui.painter_at(rect);
        p.rect(
            rect,
            theme.radius(),
            theme.surface.raised.egui(),
            Stroke::new(1.0, theme.line.subtle.egui()),
            StrokeKind::Inside,
        );
        let inset = theme.inset().min(rect.width() * 0.045);
        let inner = rect.shrink(inset);
        let viewport = inner.shrink2(vec2(0.0, h + theme.space(1.0)));
        let dimensions =
            viewport.width() > theme.size.body * 23.0 && viewport.height() > theme.size.body * 15.0;
        if let Some(texture) = self.room_texture.filter(|_| self.three_d) {
            // The 3D camera renders at the panel's physical pixel size.
            let pixels = (viewport.size() * ui.ctx().pixels_per_point()).round();
            self.room_size = UVec2::new(pixels.x as u32, pixels.y as u32);
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            let area = p.with_clip_rect(viewport);
            area.image(texture, viewport, uv, egui::Color32::WHITE);
            let lens = self.orbit_view(ui, theme, viewport, feed);
            self.overlays(&area, theme, lens, feed);
            map_labels::show(ui, &area, theme, lens, feed, log, self);
            self.tools(ui, theme, inner, panels);
            return;
        }
        let margin = theme.size.body * if dimensions { 3.3 } else { 1.35 };
        let available = viewport.shrink(margin);
        if !available.is_positive() {
            return;
        }
        let base = Projection::fit(available, feed.room.footprint());
        if !base.scale.is_finite() || base.scale <= 0.0 {
            return;
        }
        let projection = self.navigate(ui, theme, viewport, base, feed);
        let area = p.with_clip_rect(viewport);
        blueprint(&area, theme, projection, &feed.room, self.grid, dimensions);
        if self.cells {
            occupied_cells(&area, theme, projection, feed);
        }
        self.overlays(&area, theme, Lens::Plan(projection), feed);
        map_labels::show(ui, &area, theme, Lens::Plan(projection), feed, log, self);
        self.tools(ui, theme, inner, panels);
        scale_bar(&p, theme, inner, projection.scale);

        if mode == ViewMode::Engineering && inner.width() > theme.size.body * 32.0 {
            let hovered = ui
                .input(|input| input.pointer.hover_pos())
                .filter(|point| viewport.contains(*point) && projection.floor.contains(*point));
            let text = if let Some(point) = hovered {
                let local = (point - projection.floor.left_bottom()) / projection.scale;
                let [x, y] = feed.room.project_position(Vec3::new(local.x, 0., local.y));
                format!("{x:.2}, {y:.2} m")
            } else {
                format!("{} m grid", feed.room.voxel_size)
            };
            p.text(
                inner.center_bottom() - vec2(0.0, h * 0.5),
                Align2::CENTER_CENTER,
                text,
                theme.mono(),
                theme.text.muted.egui(),
            );
        }
    }

    fn navigate(
        &mut self,
        ui: &Ui,
        theme: &Theme,
        rect: Rect,
        base: Projection,
        feed: &Feed,
    ) -> Projection {
        let drag = ui.interact(rect, ui.id().with("navigate"), Sense::click_and_drag());
        let now = feed.time.elapsed_secs_f64();
        if let Some(selection) = self.selection {
            let point = match selection {
                Selection::Track(id) => feed
                    .trails
                    .active
                    .get(&id)
                    .map(|t| t.position(now, theme))
                    .or_else(|| {
                        feed.trails
                            .held_position()
                            .filter(|_| id == cc_pipeline::ESTIMATED_TRACK_ID)
                    }),
                Selection::AccessPoint(i) => feed.devices().access_points.get(i).map(|(_, p)| *p),
                Selection::Receiver(i) => feed.devices().receivers.get(i).map(|(_, p)| *p),
            };
            if let Some(point) = point {
                self.offset = (base.project(feed.room.centre()) - base.project(point)) * self.zoom;
            } else {
                self.reset();
            }
        }
        if drag.double_clicked() {
            self.reset();
        }
        if let Some(pointer) = drag.hover_pos() {
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            if wheel.abs() > 0.01 {
                self.selection = None;
                self.zoom_by((wheel * 0.004).exp(), pointer - rect.center());
            }
        }
        let panning = drag.dragged() && self.zoom > 1.0;
        if panning {
            self.selection = None;
            self.offset += drag.drag_delta();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if drag.hovered() && self.zoom > 1.0 {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let limit = base.floor.size() * ((self.zoom - 1.0) * 0.5);
        self.offset = self.offset.clamp(-limit, limit);
        let duration = if panning { 0.0 } else { theme.motion() };
        self.displayed.advance(
            CameraPose {
                zoom: self.zoom,
                offset: self.offset,
            },
            feed.time.delta_secs(),
            duration,
        );
        let CameraPose { zoom, offset } = self.displayed;
        Projection {
            floor: Rect::from_center_size(base.floor.center() + offset, base.floor.size() * zoom),
            scale: base.scale * zoom,
        }
    }

    fn tools(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect, panels: &mut PanelVisibility) {
        let h = theme.control();
        if self.room_texture.is_some() {
            let w = h * 3.4;
            let gap = h * 2.0 + theme.space(1.0);
            let switch = Rect::from_min_size(rect.right_top() - vec2(gap + w, 0.0), vec2(w, h));
            let labels = ["2D", "3D"];
            widgets::segmented(ui, theme, switch, "plan-view", labels, &mut self.three_d);
        }
        let p = ui.painter();
        let title = if rect.width() > theme.size.body * 21.0 {
            "Floor plan"
        } else {
            "Plan"
        };
        p.text(
            rect.left_top() + vec2(0.0, h * 0.5),
            Align2::LEFT_CENTER,
            title,
            theme.strong(TypeStep::Section),
            theme.text.primary.egui(),
        );
        let pair = Rect::from_min_size(rect.right_top() - vec2(h * 2.0, 0.0), vec2(h * 2.0, h));
        p.add(theme.control_shadow().as_shape(pair, theme.radius()));
        p.rect_filled(pair, theme.radius(), theme.surface.panel.egui());
        let layer = widgets::tool(
            ui,
            theme,
            pair.with_max_x(pair.center().x),
            Icon::Layers,
            "Map layers",
        );
        egui::Popup::menu(&layer).gap(theme.space(1.0)).show(|ui| {
            ui.checkbox(&mut self.labels, "Labels");
            ui.checkbox(&mut self.grid, "Grid");
            ui.checkbox(&mut self.cells, "Occupied cells");
            ui.checkbox(&mut self.trails, "Movement trails");
            ui.checkbox(&mut self.ghost, "Scripted position");
            ui.checkbox(&mut self.ray, "Reflection ray");
            ui.checkbox(&mut self.zones, "Zones");
        });
        let (icon, label) = if panels.expanded {
            (Icon::Restore, "Restore panels")
        } else {
            (Icon::Expand, "Expand map")
        };
        if widgets::tool(ui, theme, pair.with_min_x(pair.center().x), icon, label).clicked() {
            panels.expanded = !panels.expanded;
        }
        let wide = rect.width() > h * 8.2;
        let w = if wide { h * 4.7 } else { h * 3.0 };
        let region = Rect::from_min_size(rect.max - vec2(w, h), vec2(w, h));
        p.add(theme.control_shadow().as_shape(region, theme.radius()));
        p.rect_filled(region, theme.radius(), theme.surface.panel.egui());
        let at = |x: f32| Rect::from_min_size(pos2(x, region.top()), vec2(h, h));
        if widgets::tool(ui, theme, at(region.left()), Icon::Minus, "Zoom out").clicked() {
            self.zoom_step(0.8);
        }
        if wide {
            p.text(
                pos2(region.center().x - h * 0.5, region.center().y),
                Align2::CENTER_CENTER,
                format!("{:.0}%", self.zoom_percent()),
                theme.mono(),
                theme.text.primary.egui(),
            );
        }
        if widgets::tool(
            ui,
            theme,
            at(region.right() - h * 2.0),
            Icon::Plus,
            "Zoom in",
        )
        .clicked()
        {
            self.zoom_step(1.25);
        }
        if widgets::tool(
            ui,
            theme,
            at(region.right() - h),
            Icon::Fit,
            "Fit room · double-click the map",
        )
        .clicked()
        {
            self.reset();
        }
        let border = Stroke::new(1.0, theme.line.subtle.egui());
        for box_rect in [pair, region] {
            p.rect_stroke(box_rect, theme.radius(), border, StrokeKind::Inside);
            p.vline(
                box_rect.right() - h,
                box_rect.shrink(h * 0.25).y_range(),
                border,
            );
        }
    }
}

fn blueprint(
    p: &Painter,
    t: &Theme,
    projection: Projection,
    room: &Room,
    grid: bool,
    dimensions: bool,
) {
    let floor = projection.floor;
    let scale = projection.scale;
    let edge = t.line.strong;
    let blue = Stroke::new(1.25, edge.egui());
    let wall = t.space(1.0).clamp(5.0, 10.0);
    // A double outline and a shallow return on the lower edge give the
    // configured perimeter depth, without implying extra rooms or furniture.
    let rim = floor.expand(wall);
    let base = rim.translate(vec2(0.0, wall * 0.72));
    p.add(t.card_shadow().as_shape(base, 1.0));
    p.rect(
        base,
        1.0,
        t.surface.panel.mix(edge, 0.24).egui(),
        blue,
        StrokeKind::Middle,
    );
    p.rect(rim, 1.0, t.surface.panel.egui(), blue, StrokeKind::Middle);
    p.rect_filled(floor, 0.0, t.surface.canvas.egui());
    let inner = p.with_clip_rect(floor);
    inner.rect_filled(
        floor.with_max_y(floor.top() + wall * 0.7),
        0.0,
        edge.egui_alpha(22),
    );
    inner.rect_filled(
        floor.with_max_x(floor.left() + wall * 0.6),
        0.0,
        edge.egui_alpha(15),
    );
    let [w, d] = room.footprint().to_array();
    if grid {
        let hair = Stroke::new(1.0, t.line.subtle.egui());
        let every = t.behaviour.grid_every;
        for x in grid_lines(w, room.voxel_size, every) {
            inner.vline(floor.left() + x * scale, floor.y_range(), hair);
        }
        for y in grid_lines(d, room.voxel_size, every) {
            inner.hline(floor.x_range(), floor.bottom() - y * scale, hair);
        }
    }
    p.rect_stroke(floor, 0.0, blue, StrokeKind::Middle);
    for (a, b) in [
        (rim.left_top(), floor.left_top()),
        (rim.left_bottom(), floor.left_bottom()),
        (rim.right_top(), floor.right_top()),
        (rim.right_bottom(), floor.right_bottom()),
    ] {
        p.line_segment([a, b], Stroke::new(1.0, t.accent.soft.egui()));
    }
    if dimensions {
        let shift = t.size.body * 1.55;
        dimension(
            p,
            t,
            rim.left_top() - vec2(0., shift),
            rim.right_top() - vec2(0., shift),
            w,
        );
        dimension(
            p,
            t,
            rim.left_top() - vec2(shift, 0.),
            rim.left_bottom() - vec2(shift, 0.),
            d,
        );
    }
}

/// Floor cells under any occupied voxel in the latest frame.
fn occupied_cells(p: &Painter, t: &Theme, projection: Projection, feed: &Feed) {
    let Some(frame) = feed.occupancy.0.as_ref() else {
        return;
    };
    if !feed.stats.positions_available() {
        return;
    }
    let fill = t.marker.person.egui_alpha(36);
    let edge = Stroke::new(1.0, t.marker.person.egui_alpha(120));
    for [a, b] in feed.room.occupied_cells(&frame.grid) {
        let cell = Rect::from_two_pos(projection.project(a), projection.project(b));
        p.rect(cell, 0.0, fill, edge, StrokeKind::Inside);
    }
}

fn dimension(p: &Painter, t: &Theme, a: Pos2, b: Pos2, length: f32) {
    let stroke = Stroke::new(1.0, t.accent.soft.egui());
    let cap = vec2(3., -3.);
    p.line_segment([a, b], stroke);
    for end in [a, b] {
        p.line_segment([end - cap, end + cap], stroke);
    }
    let text = p.layout_no_wrap(format!("{length} m"), t.mono(), t.text.muted.egui());
    let rect = Rect::from_center_size(a.lerp(b, 0.5), text.size());
    p.rect_filled(
        rect.expand2(vec2(t.space(0.6), 1.0)),
        0.0,
        t.surface.raised.egui(),
    );
    p.galley(rect.min, text, t.text.muted.egui());
}

fn scale_bar(p: &Painter, t: &Theme, r: Rect, scale: f32) {
    let available = (r.width() - t.control() * 5.0).min(t.size.body * 7.0);
    if available < t.size.body * 3.0 {
        return;
    }
    let units = available / scale;
    let power = 10.0_f32.powf(units.log10().floor());
    let length = power
        * if units / power >= 5.0 {
            5.0
        } else if units / power >= 2.0 {
            2.0
        } else {
            1.0
        };
    let start = r.left_bottom() - vec2(0.0, t.space(0.5));
    let end = start + vec2(length * scale, 0.);
    let ink = t.text.muted.egui();
    p.line_segment([start, end], Stroke::new(1.5, ink));
    for point in [start, end] {
        p.line_segment([point, point - vec2(0., 5.)], Stroke::new(1.5, ink));
    }
    p.text(
        start - vec2(0., t.space(1.0)),
        Align2::LEFT_BOTTOM,
        format!("{length} m"),
        t.mono(),
        ink,
    );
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
