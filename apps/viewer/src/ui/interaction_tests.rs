//! Run the actual egui widgets headlessly, with the bundled fonts and no GPU.
use super::*;
use cc_core::{Alert, AlertKind};

fn context(theme: &Theme) -> egui::Context {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::theme::font_definitions());
    ctx.all_styles_mut(|style| *style = theme.egui_style());
    ctx
}

fn input(width: f32, height: f32) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..default()
    }
}

// Drive the production dashboard with real pointer events. In particular,
// checking a standalone card does not exercise the surrounding panel clip.
struct Harness {
    app: App,
    ctx: egui::Context,
    controls: Controls,
    state: bevy::ecs::system::SystemState<(Feed<'static>, ViewState<'static>)>,
    width: f32,
    height: f32,
    t: f64,
}

impl Harness {
    fn new(width: f32, height: f32) -> Self {
        let mut app = App::new();
        let theme = Theme::default();
        let ctx = context(&theme);
        let space = toml::from_str(include_str!("../../../../config/space.example.toml")).unwrap();
        app.add_plugins(crate::scene::ScenePlugin::new(space))
            .insert_resource(theme)
            .insert_resource(ThemeFile {
                path: default(),
                message: None,
            })
            .insert_resource(BridgeStats {
                connected: true,
                ..default()
            })
            .insert_resource(FeedName("Simulated feed"))
            .insert_resource(log_with_events(3))
            .init_resource::<LatestOccupancy>()
            .init_resource::<InputRate>()
            .init_resource::<DiagnosticsStore>()
            .init_resource::<Time>()
            .init_resource::<PanelVisibility>()
            .init_resource::<ViewMode>();
        let state = bevy::ecs::system::SystemState::new(app.world_mut());
        Self {
            app,
            ctx,
            controls: default(),
            state,
            width,
            height,
            t: 0.0,
        }
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        self.t += 0.3;
        let mut raw = input(self.width, self.height);
        raw.events = events;
        raw.time = Some(self.t);
        let (feed, mut view) = self.state.get_mut(self.app.world_mut()).unwrap();
        let mut output = self.ctx.run_ui(raw, |ui| {
            dashboard(ui, &feed, &mut view, &mut self.controls)
        });
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|s| {
                let egui::Shape::Text(text) = s.shape else {
                    return None;
                };
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                s.clip_rect
                    .expand(1.0)
                    .contains_rect(rect)
                    .then(|| (text.galley.text().to_owned(), rect))
            })
            .collect()
    }

    fn position(&mut self, label: &str) -> egui::Pos2 {
        self.draw(vec![]);
        let labels = self.draw(vec![]);
        labels
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| {
                panic!(
                    "missing {label} at {}x{}: {labels:?}",
                    self.width, self.height
                )
            })
            .1
            .center()
    }

    fn click(&mut self, label: &str) {
        let pos = self.position(label);
        self.draw(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.draw(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: default(),
            }]);
        }
    }

    fn fall(&mut self) {
        self.app.world_mut().resource_mut::<AlertLog>().push(
            Alert {
                id: 77,
                kind: AlertKind::PossibleFall,
                timestamp: 17_000_000_000,
                track_id: Some(1),
                zone_id: None,
            },
            None,
        );
    }

    fn log(&self) -> &AlertLog {
        self.app.world().resource::<AlertLog>()
    }
}

#[test]
fn dashboard_has_no_unaligned_egui_panels_during_a_resize() {
    let mut h = Harness::new(1280.0, 760.0);
    h.click("Engineering");
    for (width, height) in [
        (640., 480.),
        (809., 591.),
        (927., 657.),
        (945., 715.),
        (1066., 707.),
        (1397., 842.),
    ] {
        h.width = width;
        h.height = height;
        for _ in 0..2 {
            let labels = h.draw(vec![]);
            assert!(
                !labels.iter().any(|(s, _)| s == "Unaligned"),
                "unaligned at {width} x {height}"
            );
        }
    }
}
