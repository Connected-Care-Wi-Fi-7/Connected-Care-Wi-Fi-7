//! Persistent mode, connection, session clock and direct access to open alerts.

use bevy_egui::egui::{self, Align2, Frame, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::{PanelId, PanelVisibility, ViewMode, icons::Icon, widgets};
use crate::{
    alert_log::AlertLog,
    bridge::{BridgeStats, ReplayStatus},
    scenario::{DOES_NOT_FIT, Scenarios},
    theme::{Theme, TypeStep},
};

pub(super) struct Status<'a> {
    pub(super) stats: &'a BridgeStats,
    pub(super) feed_name: &'a str,
    pub(super) session_ns: Option<u64>,
    pub(super) theme_message: Option<&'a str>,
    pub(super) alarms: &'a AlertLog,
}

/// Returns true when the caregiver requests the open-alert list.
pub(super) fn show(
    root: &mut Ui,
    theme: &Theme,
    status: &Status,
    mode: &mut ViewMode,
    panels: &mut PanelVisibility,
    scenarios: Option<&mut Scenarios>,
) -> bool {
    let w = root.available_width();
    let body = theme.size.body;
    let h = theme.control();
    let gap = theme.space(2.0).clamp(10.0, (w / 58.0).clamp(10.0, 20.0));
    let pad = theme.inset().min(w / 48.0);
    let bar = (h + gap * 1.75).round();
    let view_w = if w < body * 52.0 { h } else { body * 6.1 };
    let open = status.alarms.unacknowledged();
    let alert_width = body * (3.25 + (open.to_string().len() as f32) * 0.66);
    let tabs_width = body * 15.0;
    let brand = root.painter().layout_no_wrap(
        "Connected Care".into(),
        theme.strong(TypeStep::Panel),
        theme.text.primary.egui(),
    );
    // Omit the wordmark before giving up vertical room for the status.
    // Reserve enough space for a disconnect or an extra digit on the clock.
    let remaining = w - 2.0 * pad - h - tabs_width - view_w - alert_width - gap * 3.75;
    let name_width = root
        .painter()
        .layout_no_wrap(
            status.feed_name.into(),
            theme.strong(TypeStep::Meta),
            theme.text.primary.egui(),
        )
        .size()
        .x;
    let needed = name_width.max(body * 6.8)
        + body * 5.4
        + theme.space(1.5).clamp(8.0, 16.0) * 5.5
        + if status.theme_message.is_some() {
            body * 9.5
        } else {
            0.0
        };
    let compact = remaining < needed;
    let wordmark = brand.size().x + gap * 2.0 < remaining - if compact { 0.0 } else { needed };
    let height = if compact { bar + h.round() } else { bar };
    egui::Panel::top("top-bar")
        .exact_size(height)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE.fill(theme.surface.panel.egui()))
        .show(root, |ui| {
            let r = ui.max_rect();
            let p = ui.painter();
            let y = r.top() + bar * 0.5;
            let right = r.right() - pad;
            let left = r.left() + pad;
            p.hline(
                r.x_range(),
                r.bottom() - 0.5,
                Stroke::new(1.0, theme.line.subtle.egui()),
            );
            let button = |x: f32, width: f32| {
                Rect::from_center_size(pos2(x + width * 0.5, y), vec2(width, h))
            };
            let view = button(right - view_w, view_w);
            view_menu(ui, theme, view, panels, scenarios, w);
            let alerts = button(view.left() - gap * 0.75 - alert_width, alert_width);
            let jump = alert_button(ui, theme, alerts, status.alarms);
            if jump {
                panels.set(PanelId::Alerts, true);
            }

            let brand_icon = button(left, h);
            p.rect_filled(
                brand_icon,
                theme.size.radius * 1.25,
                theme.accent.selection.egui(),
            );
            Icon::Pulse.paint(p, brand_icon.center(), h * 0.7, theme.text.on_accent.egui());
            let mut tab_x = brand_icon.right() + gap;
            if wordmark {
                p.galley(
                    pos2(tab_x, y - brand.size().y * 0.5),
                    brand.clone(),
                    theme.text.primary.egui(),
                );
                tab_x += brand.size().x + gap * 2.0;
            }
            let tabs = button(tab_x, tabs_width).expand2(vec2(0.0, 2.0));
            let mut engineer = *mode == ViewMode::Engineering;
            if widgets::segmented(
                ui,
                theme,
                tabs,
                "mode",
                ["Care", "Engineering"],
                &mut engineer,
            ) {
                *mode = if engineer {
                    ViewMode::Engineering
                } else {
                    ViewMode::Care
                };
                panels.set(PanelId::Telemetry, engineer);
            }
            let status_rect = if compact {
                Rect::from_min_max(
                    pos2(left, r.top() + bar - gap * 0.4),
                    pos2(right, r.bottom() - gap * 0.4),
                )
            } else {
                Rect::from_min_max(
                    pos2(tabs.right() + gap, r.top()),
                    pos2(alerts.left() - gap, r.bottom()),
                )
            };
            if feed_status(ui, theme, status_rect, status) {
                panels.set(PanelId::Tuning, true);
            }
            jump
        })
        .inner
}

fn feed_status(ui: &Ui, theme: &Theme, rect: Rect, status: &Status) -> bool {
    let p = ui.painter();
    let font = theme.strong(TypeStep::Meta);
    let gap = theme.space(1.5).clamp(8.0, 16.0);
    let y = rect.center().y;
    let mono = theme.mono();
    let elapsed = status
        .session_ns
        .map(widgets::clock)
        .unwrap_or_else(|| "--:--:--".into());
    let time = p.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        elapsed,
        mono,
        theme.text.primary.egui(),
    );
    Icon::Clock.paint(
        p,
        pos2(time.left() - gap, y),
        theme.size.body + 2.0,
        theme.text.muted.egui(),
    );
    ui.interact(time, ui.id().with("timer"), Sense::hover())
        .on_hover_text("Elapsed session time");
    let line_x = time.left() - gap * 2.7;
    p.vline(
        line_x,
        y - theme.size.body * 0.6..=y + theme.size.body * 0.6,
        Stroke::new(1.0, theme.line.subtle.egui()),
    );
    let (name, colour) = match &status.stats.replay {
        ReplayStatus::Finished => ("Replay complete", theme.text.muted),
        ReplayStatus::Failed(_) => ("Replay failed", theme.status.warning),
        _ if status.stats.connected => (status.feed_name, theme.status.ok),
        _ => ("Disconnected", theme.status.warning),
    };
    let name_rect = p.text(
        pos2(line_x - gap, y),
        Align2::RIGHT_CENTER,
        name,
        font.clone(),
        colour.egui(),
    );
    if let ReplayStatus::Failed(reason) = &status.stats.replay {
        ui.interact(name_rect, ui.id().with("replay-failure"), Sense::hover())
            .on_hover_text(reason);
    }
    let dot = pos2(name_rect.left() - gap, y);
    p.circle_filled(dot, theme.size.body * 0.53, colour.egui_alpha(25));
    p.circle_filled(dot, theme.size.body * 0.26, colour.egui());
    if let Some(error) = status.theme_message {
        let bounds = Rect::from_min_max(
            pos2(rect.left(), y - theme.control() * 0.5),
            pos2(dot.x - gap * 1.75, y + theme.control() * 0.5),
        );
        let warning = ui
            .interact(bounds, ui.id().with("invalid-theme"), Sense::click())
            .on_hover_text(error)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        widgets::line(
            p,
            bounds,
            "Theme file invalid",
            font,
            theme.status.warning.egui(),
        );
        return warning.clicked();
    }
    false
}

fn view_menu(
    ui: &Ui,
    theme: &Theme,
    rect: Rect,
    panels: &mut PanelVisibility,
    scenarios: Option<&mut Scenarios>,
    width: f32,
) {
    let response = ui
        .interact(rect, ui.id().with("view"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = widgets::feedback(ui, theme, &response, "View");
    let fill = theme.surface.panel.mix(theme.accent.tint, hover);
    let p = ui.painter();
    p.rect(
        rect,
        theme.radius(),
        fill.egui(),
        Stroke::new(1.0, theme.line.subtle.egui()),
        StrokeKind::Inside,
    );
    let has_text = rect.width() > rect.height();
    let body = theme.size.body;
    let centre = if has_text {
        rect.left_center() + vec2(body * 1.45, 0.0)
    } else {
        rect.center()
    };
    Icon::Panels.paint(p, centre, body + 4.0, theme.text.primary.egui());
    if has_text {
        p.text(
            centre + vec2(body * 1.2, 0.0),
            Align2::LEFT_CENTER,
            "View",
            theme.strong(TypeStep::Body),
            theme.text.primary.egui(),
        );
    }
    egui::Popup::menu(&response)
        .gap(theme.space(1.0))
        .show(|ui| {
            ui.set_min_width(theme.size.body * 15.5);
            if let Some(scenarios) = scenarios {
                scenario_menu(ui, scenarios);
                ui.separator();
            }
            for panel in PanelId::ALL {
                let mut checked = panels.visible(panel, width, theme);
                if ui.checkbox(&mut checked, panel.title()).changed() {
                    panels.set(panel, checked);
                }
            }
            ui.separator();
            if ui.button("Reset layout").clicked() {
                panels.restore();
                ui.close();
            }
        });
    response.on_hover_text("View panels and theme settings");
}

/// Replace or restart the feed without restarting the viewer.
fn scenario_menu(ui: &mut Ui, scenarios: &mut Scenarios) {
    ui.label(egui::RichText::new("Scenario").strong());
    let current = scenarios.current;
    for scenario in scenarios.available() {
        let radio = egui::RadioButton::new(scenario == current, scenario.label());
        let response = ui
            .add_enabled(scenarios.fits(scenario), radio)
            .on_disabled_hover_text(DOES_NOT_FIT);
        if response.clicked() {
            scenarios.request(scenario);
            ui.close();
        }
    }
    let mut estimated = scenarios.estimated;
    ui.checkbox(&mut estimated, "Estimate positions")
        .on_hover_text(
            "Run example scenes through the DSP, mapping and alert stages. \
             Off replays the scripted positions.",
        );
    scenarios.set_estimated(estimated);
    if ui.button("Restart scenario").clicked() {
        scenarios.request(current);
        ui.close();
    }
}

fn alert_button(ui: &Ui, theme: &Theme, rect: Rect, alarms: &AlertLog) -> bool {
    let falls = alarms.unacknowledged_high();
    let open = alarms.unacknowledged();
    let help = if falls > 0 {
        format!("{open} open alerts, including {falls} possible falls")
    } else {
        format!("Show open alerts ({open})")
    };
    let response = ui
        .interact(rect, ui.id().with("alert-button"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = widgets::feedback(ui, theme, &response, &help);
    let (ink, fill) = if falls > 0 {
        (theme.text.on_accent, theme.alarm.high)
    } else {
        (theme.accent.selection, theme.accent.tint)
    };
    let p = ui.painter();
    p.rect_filled(
        rect,
        theme.radius(),
        fill.mix(theme.text.primary, hover * 0.055).egui(),
    );
    Icon::Bell.paint(
        p,
        rect.left_center() + vec2(theme.size.body * 1.4, 0.0),
        theme.size.body + 5.0,
        ink.egui(),
    );
    p.text(
        rect.right_center() - vec2(theme.size.body * 0.9, 0.0),
        Align2::RIGHT_CENTER,
        open.to_string(),
        theme.strong(TypeStep::Body),
        ink.egui(),
    );
    response.on_hover_text(help).clicked()
}
