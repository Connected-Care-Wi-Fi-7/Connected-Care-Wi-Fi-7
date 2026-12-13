//! Theme tuning window (F12): edits every token live and saves them to the
//! local theme file. It writes no other file.

use bevy_egui::egui::{self, CollapsingHeader, ComboBox, Grid, RichText, Slider};

use super::widgets::{self, ButtonKind, Tone};
use crate::theme::{self, Colormap, Theme, ThemeFile, limits};

pub(super) fn show(
    ctx: &egui::Context,
    theme: &mut Theme,
    file: &mut ThemeFile,
    open: &mut bool,
    status: &mut Option<String>,
) {
    let style = theme.clone();
    egui::Window::new("Theme tuning")
        .open(open)
        .collapsible(false)
        .default_width(408.0)
        .default_height((ctx.viewport_rect().height() - 196.0).clamp(260.0, 510.0))
        .default_pos(egui::pos2(
            (ctx.viewport_rect().width() - 440.0) * 0.5,
            80.0,
        ))
        .vscroll(true)
        .show(ctx, |ui| {
            ui.label(widgets::muted(
                &style,
                "Preview changes here. Save to use them next time.",
            ))
            .on_hover_text(file.path.display().to_string());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(widgets::button(&style, "Save", ButtonKind::Primary))
                    .clicked()
                {
                    *status = Some(match theme.save(&file.path) {
                        Ok(()) => {
                            file.message = None;
                            format!("Saved to {}.", file.path.display())
                        }
                        Err(err) => format!("Could not save the theme. {err}"),
                    });
                }
                if ui
                    .add(widgets::button(&style, "Reload", ButtonKind::Soft))
                    .clicked()
                {
                    let (loaded, message) = theme::load(&file.path);
                    file.message.clone_from(&message);
                    *theme = loaded;
                    *status = Some(message.unwrap_or_else(|| "Reloaded.".to_owned()));
                }
                if ui
                    .add(widgets::button(&style, "Figma defaults", ButtonKind::Soft))
                    .clicked()
                {
                    *theme = Theme::default();
                    *status = Some("Reset to the Figma defaults. Save to keep them.".to_owned());
                }
            });
            if let Some(status) = status {
                ui.label(widgets::muted(&style, status.as_str()));
            }

            ui.separator();
            ui.checkbox(&mut theme.behaviour.reduced_motion, "Reduce motion")
                .on_hover_text(
                    "Use steady alert outlines and turn off transitions and marker interpolation.",
                );
            ui.separator();

            CollapsingHeader::new("Colours").show(ui, |ui| {
                Grid::new("tuning-colours").num_columns(3).show(ui, |ui| {
                    for (name, colour) in theme.colours_mut() {
                        ui.label(RichText::new(name).font(style.mono()));
                        ui.color_edit_button_srgb(&mut colour.0);
                        ui.label(widgets::number(&style, colour.to_string(), Tone::Muted));
                        ui.end_row();
                    }
                });
            });

            CollapsingHeader::new("Type and layout")
                .default_open(true)
                .show(ui, |ui| {
                    let size = &mut theme.size;
                    ui.add(
                        Slider::new(&mut size.body, limits::BODY)
                            .text("Text size")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.spacing, limits::SPACING)
                            .text("Spacing")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.radius, limits::RADIUS)
                            .text("Corner radius")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.left_panel_width, limits::LEFT_PANEL)
                            .text("Information width")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.right_panel_width, limits::RIGHT_PANEL)
                            .text("Alert rail width")
                            .suffix(" pt"),
                    );
                });

            CollapsingHeader::new("Motion, alerts and map").show(ui, |ui| {
                let behaviour = &mut theme.behaviour;
                ui.add(
                    Slider::new(&mut behaviour.flash_hz, limits::FLASH_HZ)
                        .text("Alert flash rate")
                        .suffix(" Hz"),
                );

                ui.add(
                    Slider::new(&mut behaviour.motion_ms, limits::MOTION_MS)
                        .text("Transitions")
                        .suffix(" ms"),
                );
                ui.add(
                    Slider::new(&mut behaviour.trail_frames, limits::TRAIL_FRAMES)
                        .text("Trail length"),
                );
                ui.add(
                    Slider::new(&mut behaviour.heatmap_window_s, limits::HEATMAP_WINDOW_S)
                        .text("Heatmap duration")
                        .suffix(" s"),
                );
                ui.add(
                    Slider::new(&mut behaviour.heatmap_opacity, limits::HEATMAP_OPACITY)
                        .text("Heatmap opacity"),
                );
                ui.add(
                    Slider::new(&mut behaviour.grid_every, limits::GRID_EVERY)
                        .text("Grid interval"),
                );
                ComboBox::from_label("Colour scale")
                    .selected_text(behaviour.colormap.label())
                    .show_ui(ui, |ui| {
                        for map in Colormap::ALL {
                            ui.selectable_value(&mut behaviour.colormap, map, map.label());
                        }
                    });
            });

            CollapsingHeader::new("Contrast (WCAG 2.2 AA)")
                .default_open(false)
                .show(ui, |ui| {
                    Grid::new("tuning-contrast").num_columns(3).show(ui, |ui| {
                        for check in theme.contrast_checks() {
                            ui.label(check.label);
                            ui.label(widgets::number(
                                &style,
                                format!("{:.2}:1", check.ratio),
                                Tone::Normal,
                            ));
                            if check.passes() {
                                ui.label(widgets::value(&style, "Pass", Tone::Normal));
                            } else {
                                let text = format!("Fails, needs {:.1}:1", check.minimum);
                                ui.label(widgets::value(&style, text, Tone::Warning));
                            }
                            ui.end_row();
                        }
                    });
                });
        });
}
