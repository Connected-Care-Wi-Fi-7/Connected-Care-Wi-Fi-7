//! Bounded, virtualised alert feed. The visible title of an alert is the
//! delivery boundary. egui also prepares an extra, offscreen row for scrolling.

use bevy_egui::egui::{self, Align2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::{icons::Icon, telemetry, widgets};
use crate::{
    alarms::{Alarm, Priority, flash_on},
    alert_log::AlertLog,
    theme::{Theme, TypeStep},
};

#[derive(Default)]
pub(super) struct Rail {
    all: bool,
    jump: bool,
    /// On short windows, expand one pane at a time so actions stay reachable.
    pub(super) metrics_expanded: bool,
}

impl Rail {
    pub(super) fn show_open(&mut self) {
        self.all = false;
        self.jump = true;
        self.metrics_expanded = false;
    }

    /// Return only the pipeline IDs actually shown on this pass.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        log: &mut AlertLog,
        now: f64,
    ) -> Vec<u64> {
        ui.spacing_mut().item_spacing.y = theme.space(1.5).clamp(8.0, 16.0);
        let w = ui.available_width();
        let h = theme.control();
        let (head, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let title = ui.painter().text(
            head.left_center(),
            Align2::LEFT_CENTER,
            "Alerts",
            theme.strong(TypeStep::Panel),
            theme.text.primary.egui(),
        );
        let count = log.unacknowledged();
        let high = log.unacknowledged_high() > 0;
        let ink = if high {
            theme.alarm.high
        } else {
            theme.accent.selection
        };
        let fill = if high {
            theme.alarm.high_soft
        } else {
            theme.accent.tint
        };
        let size = theme.size.body;
        let badge = Rect::from_center_size(
            title.right_center() + vec2(size * 1.9, 0.0),
            vec2(
                size * (1.1 + count.to_string().len() as f32 * 0.68),
                size * 1.65,
            ),
        );
        ui.painter()
            .rect_filled(badge, theme.size.radius * 0.75, fill.egui());
        ui.painter().text(
            badge.center(),
            Align2::CENTER_CENTER,
            count.to_string(),
            theme.strong(TypeStep::Meta),
            ink.egui(),
        );

        let menu = widgets::tool(
            ui,
            theme,
            Rect::from_center_size(head.right_center() - vec2(h * 0.5, 0.0), vec2(h, h)),
            Icon::More,
            "Alert actions",
        );
        egui::Popup::menu(&menu).show(|ui| {
            if ui.button("Jump to open alerts").clicked() {
                self.show_open();
                ui.close();
            }
            if ui
                .add_enabled(
                    log.has_unacknowledged_routine(),
                    egui::Button::new("Acknowledge medium and low"),
                )
                .clicked()
            {
                log.acknowledge_routine();
                ui.close();
            }
            ui.label(widgets::muted(theme, "Acknowledge each fall separately."));
        });
        let (tabs, _) = ui.allocate_exact_size(vec2(w, h + 4.0), Sense::hover());
        if widgets::segmented(
            ui,
            theme,
            tabs,
            "filter",
            ["Open", "All alerts"],
            &mut self.all,
        ) {
            self.jump = true;
        }
        let total = if self.all {
            log.entries().len()
        } else {
            log.unacknowledged()
        };
        if total == 0 {
            empty(ui, theme, self.all);
            return Vec::new();
        }
        let mut scroll = egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .id_salt("alert-cards");
        if self.jump {
            scroll = scroll.vertical_scroll_offset(0.0);
            self.jump = false;
        }
        let mut acknowledge = None;
        let mut drawn = Vec::new();
        let height = card_height(theme);
        scroll.show_rows(ui, height, total, |ui, rows| {
            for alarm in log.ordered().skip(rows.start).take(rows.len()) {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let (title, clicked) = card(ui, theme, rect, alarm, now);
                if ui.clip_rect().contains_rect(title)
                    && let Some(id) = alarm.pipeline_id()
                {
                    drawn.push(id);
                }
                if clicked {
                    acknowledge = Some(alarm.id());
                }
            }
        });
        if let Some(id) = acknowledge {
            log.acknowledge(id);
        }
        drawn
    }
}

fn empty(ui: &mut Ui, theme: &Theme, all: bool) {
    let r = ui.available_rect_before_wrap();
    let h = theme.control();
    let p = ui.painter_at(r);
    let y = r.top() + (r.height() * 0.34).min(h * 3.0);
    let center = pos2(r.center().x, y);
    if r.height() > h * 3.5 {
        p.circle_filled(center, h * 0.8, theme.surface.raised.egui());
        Icon::Bell.paint(&p, center, h * 0.8, theme.accent.selection.egui());
        let check = center + vec2(h * 0.32, h * 0.23);
        p.circle_filled(check, h * 0.27, theme.accent.selection.egui());
        p.circle_stroke(
            check,
            h * 0.27,
            Stroke::new(2.0, theme.surface.panel.egui()),
        );
        Icon::Check.paint(&p, check, h * 0.36, theme.text.on_accent.egui());
    }
    let title = if all {
        "No alerts this session"
    } else {
        "No open alerts"
    };
    let y = if r.height() > h * 3.5 {
        y + h * 1.4
    } else {
        r.top() + h * 0.55
    };
    p.text(
        pos2(center.x, y),
        Align2::CENTER_CENTER,
        title,
        theme.strong(TypeStep::Section),
        theme.text.primary.egui(),
    );
    if r.height() > h * 3.5 {
        p.text(
            pos2(center.x, y + theme.size.body * 1.8),
            Align2::CENTER_CENTER,
            "New alerts appear here.",
            theme.font(TypeStep::Meta),
            theme.text.muted.egui(),
        );
    }
}

fn card_height(theme: &Theme) -> f32 {
    theme.size.body * 5.8 + theme.control() + theme.inset() * 1.6
}

/// Enough room for the title, filter, one entire card and the frame margins.
pub(super) fn minimum_height(theme: &Theme) -> f32 {
    let gap = theme.space(1.5).clamp(8.0, 16.0);
    2.0 * (theme.inset() + theme.control() + gap) + 8.0 + card_height(theme)
}
