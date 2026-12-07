//! Theme tuning window (F12): edits every token live and saves them to the
//! local theme file. It writes no other file.

use bevy_egui::egui::{self, CollapsingHeader, ComboBox, Grid, RichText, Slider};

use super::widgets::{self, ButtonKind, Tone};
use crate::theme::{self, Colormap, Theme, ThemeFile, limits};

pub(super) fn show(
    ctx: &egui::Context,
    theme: &mut Theme,
    file: &ThemeFile,
    open: &mut bool,
    status: &mut Option<String>,
) {
    let style = theme.clone();
    egui::Window::new("Theme tuning")
        .open(open)
        .default_width(380.0)
        .default_pos(egui::pos2(300.0, 80.0))
        .vscroll(true)
        .show(ctx, |ui| {
            ui.label(widgets::muted(
                &style,
                format!(
                    "Edits apply live. Save writes {} and no other file.",
                    file.path.display()
                ),
            ));
            ui.horizontal(|ui| {
                if widgets::button(ui, &style, "Save", ButtonKind::Primary).clicked() {
                    *status = Some(match theme.save(&file.path) {
                        Ok(()) => format!("Saved to {}.", file.path.display()),
                        Err(err) => format!("Not saved: {err}."),
                    });
                }
                if widgets::button(ui, &style, "Reload", ButtonKind::Soft).clicked() {
                    let (loaded, message) = theme::load(&file.path);
                    *theme = loaded;
                    *status = Some(message.unwrap_or_else(|| "Reloaded.".to_owned()));
                }
                if widgets::button(ui, &style, "Figma defaults", ButtonKind::Soft).clicked() {
                    *theme = Theme::default();
                    *status = Some("Reset to the Figma defaults. Save to keep them.".to_owned());
                }
            });
            if let Some(status) = status {
                ui.label(widgets::muted(&style, status.as_str()));
            }

            CollapsingHeader::new("Colours")
                .default_open(true)
                .show(ui, |ui| {
                    Grid::new("tuning-colours").num_columns(2).show(ui, |ui| {
                        for (name, colour) in theme.colours_mut() {
                            ui.label(RichText::new(name).font(style.mono()));
                            ui.color_edit_button_srgb(&mut colour.0);
                            ui.end_row();
                        }
                    });
                });

            CollapsingHeader::new("Sizes")
                .default_open(true)
                .show(ui, |ui| {
                    let size = &mut theme.size;
                    ui.add(
                        Slider::new(&mut size.body, limits::BODY)
                            .text("size.body")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.spacing, limits::SPACING)
                            .text("size.spacing")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.radius, limits::RADIUS)
                            .text("size.radius")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.left_panel_width, limits::LEFT_PANEL)
                            .text("size.left_panel_width")
                            .suffix(" pt"),
                    );
                    ui.add(
                        Slider::new(&mut size.right_panel_width, limits::RIGHT_PANEL)
                            .text("size.right_panel_width")
                            .suffix(" pt"),
                    );
                });

            CollapsingHeader::new("Behaviour")
                .default_open(true)
                .show(ui, |ui| {
                    let behaviour = &mut theme.behaviour;
                    ui.add(
                        Slider::new(&mut behaviour.flash_hz, limits::FLASH_HZ)
                            .text("behaviour.flash_hz")
                            .suffix(" Hz"),
                    );
                    ui.checkbox(&mut behaviour.reduced_motion, "behaviour.reduced_motion");
                    ui.add(
                        Slider::new(&mut behaviour.trail_frames, limits::TRAIL_FRAMES)
                            .text("behaviour.trail_frames"),
                    );
                    ui.add(
                        Slider::new(&mut behaviour.heatmap_window_s, limits::HEATMAP_WINDOW_S)
                            .text("behaviour.heatmap_window_s")
                            .suffix(" s"),
                    );
                    ui.add(
                        Slider::new(&mut behaviour.heatmap_opacity, limits::HEATMAP_OPACITY)
                            .text("behaviour.heatmap_opacity"),
                    );
                    ui.add(
                        Slider::new(&mut behaviour.grid_every, limits::GRID_EVERY)
                            .text("behaviour.grid_every"),
                    );
                    ComboBox::from_label("behaviour.colormap")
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
                                ui.label(widgets::value(&style, text, Tone::Danger));
                            }
                            ui.end_row();
                        }
                    });
                });
        });
}
