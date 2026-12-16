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

fn log_with_events(n: u64) -> AlertLog {
    let mut log = AlertLog::default();
    for id in 1..=n {
        log.push(
            Alert {
                id,
                kind: AlertKind::ZoneEntry,
                timestamp: id * 1_000_000_000,
                track_id: Some(id),
                zone_id: Some(42),
            },
            None,
        );
    }
    log
}

#[test]
fn rail_only_confirms_visible_events_and_respects_open_filter() {
    let theme = Theme::default();
    let ctx = context(&theme);
    let mut log = log_with_events(1_000);
    log.acknowledge(1000);
    let mut output = ctx.run_ui(input(320.0, 405.0), |ui| {
        let drawn = alert_rail::Rail::default().show(ui, &theme, &mut log, 0.0);
        log.confirm_drawn(&drawn);
    });
    output.textures_delta.clear();
    assert_eq!(
        log.confirm_drawn(&[1000, 999, 995, 1]),
        [1, 995, 1000],
        "only the first open card in this sample has been confirmed"
    );
}

#[test]
fn top_bar_never_pushes_session_or_actions_out_of_a_narrow_window() {
    let theme = Theme::default();
    let ctx = context(&theme);
    let log = log_with_events(104);
    let mut mode = ViewMode::Care;
    let mut panels = PanelVisibility::default();
    let stats = BridgeStats {
        connected: true,
        ..default()
    };
    let status = top_bar::Status {
        stats: &stats,
        feed_name: "Demo feed (simulated)",
        session_ns: Some(6_123_000_000_000),
        theme_message: Some("bad theme"),
        alarms: &log,
    };
    for width in [640.0, 860.0, 1120.0] {
        let mut output = ctx.run_ui(input(width, 560.0), |ui| {
            top_bar::show(ui, &theme, &status, &mut mode, &mut panels, None);
        });
        output.textures_delta.clear();
        let mut labels = Vec::new();
        for shape in &output.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                let rect = text.galley.rect.translate(text.pos.to_vec2()).shrink(1.0);
                assert!(
                    rect.left() >= 0.0 && rect.right() <= width,
                    "clipped {} at width {width}",
                    text.galley.text()
                );
                for &(other, label) in &labels {
                    assert!(
                        !rect.intersects(other),
                        "{} overlaps {label} at width {width}",
                        text.galley.text()
                    );
                }
                labels.push((rect, text.galley.text()));
            }
        }
        assert!(labels.len() >= 4);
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
            .init_resource::<StageLatency>()
            .init_resource::<crate::bridge::LatestDiagnostics>()
            .init_resource::<DiagnosticsStore>()
            .init_resource::<Time>();
        init_resources(&mut app);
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

#[test]
fn tuning_exposes_reduced_motion_without_scrolling_or_saving() {
    let mut h = Harness::new(860., 590.);
    h.app
        .world_mut()
        .resource_mut::<PanelVisibility>()
        .set(PanelId::Tuning, true);
    h.click("Reduce motion");
    assert!(h.app.world().resource::<Theme>().behaviour.reduced_motion);
    h.click("Figma defaults");
    assert!(!h.app.world().resource::<Theme>().behaviour.reduced_motion);
}

#[test]
fn compact_telemetry_expands_and_returns_to_the_same_session() {
    let mut h = Harness::new(640., 480.);
    h.click("Engineering");
    h.click("Telemetry");
    h.position("Updates dropped");
    h.click("Alerts");
    h.position("Acknowledge");
    assert_eq!(h.log().unacknowledged(), 3);
}

#[test]
fn short_engineering_window_still_has_an_actionable_first_card() {
    for (width, height) in [(640., 480.), (860., 590.), (1120., 740.), (1366., 768.)] {
        let mut h = Harness::new(width, height);
        h.click("Engineering");
        assert_eq!(*h.app.world().resource::<ViewMode>(), ViewMode::Engineering);
        h.position("Telemetry");
        h.position("Zone entry");
        h.click("Acknowledge");
        assert_eq!(h.log().unacknowledged(), 2);
        h.click("All alerts");
        h.click("Open");
    }
}

#[test]
fn possible_fall_presents_balanced_actions_that_fit_and_record_acknowledgement() {
    for width in [640., 1280.] {
        let mut h = Harness::new(width, 480.);
        h.app
            .world_mut()
            .resource_mut::<PanelVisibility>()
            .set(PanelId::Alerts, false);
        h.fall();
        h.position("Care alert");
        let pass = h.draw(Vec::new());
        let center = |label: &str| {
            pass.iter()
                .find(|(text, _)| text == label)
                .unwrap()
                .1
                .center()
        };
        let first = center("Dismiss for now");
        let middle = center("Show alerts");
        let last = center("Acknowledge");
        assert!((width * 0.5 - middle.x).abs() < 3.0);
        assert!((first.x + last.x - width).abs() < 3.0);
        assert!(
            (first.y - last.y).abs() < 1.0 && last.y <= 456.0,
            "{first:?} {middle:?} {last:?}"
        );
        h.click("Acknowledge");
        assert_eq!(h.log().unacknowledged_high(), 0);
        assert_eq!(h.log().entries().len(), 4);
    }
}

#[test]
fn dismiss_and_show_leave_a_fall_open_and_the_rail_can_acknowledge_it() {
    for action in ["Dismiss for now", "Show alerts"] {
        let mut h = Harness::new(1280., 760.);
        h.app
            .world_mut()
            .resource_mut::<PanelVisibility>()
            .set(PanelId::Alerts, false);
        h.fall();
        h.click(action);
        assert_eq!(h.log().unacknowledged_high(), 1);
        assert!(h.log().popup().is_none());
        let open = h
            .app
            .world()
            .resource::<PanelVisibility>()
            .is_open(PanelId::Alerts);
        assert_eq!(open, action == "Show alerts");
        if open {
            h.click("Acknowledge");
            assert_eq!(h.log().unacknowledged_high(), 0);
            assert_eq!(h.log().unacknowledged(), 3);
        }
    }
}

#[test]
fn engineering_telemetry_lists_the_latency_of_each_pipeline_stage() {
    let mut h = Harness::new(1280.0, 900.0);
    h.click("Engineering");
    let labels: Vec<_> = h.draw(vec![]).into_iter().map(|(text, _)| text).collect();
    assert!(
        !labels.iter().any(|l| l.starts_with("Stage latency")),
        "{labels:?}"
    );
    h.app
        .world_mut()
        .resource_mut::<StageLatency>()
        .record(cc_pipeline::StageTimings {
            dsp: std::time::Duration::from_millis(2),
            ..default()
        });
    h.draw(vec![]);
    let labels: Vec<_> = h.draw(vec![]).into_iter().map(|(text, _)| text).collect();
    for expected in [
        "Stage latency · latest / mean",
        "dsp",
        "end-to-end",
        "2 ms / 2 ms",
    ] {
        assert!(
            labels.iter().any(|l| l == expected),
            "missing {expected}: {labels:?}"
        );
    }
}

#[test]
fn demo_radios_replace_the_room_devices_on_the_plan_and_in_current_information() {
    let mut h = Harness::new(1280.0, 900.0);
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/demo.example.toml");
    crate::pipeline_source::configure(&mut h.app, &path, None).unwrap();
    let labels = h.draw(vec![]);
    for name in ["Router", "rx1"] {
        let places: Vec<_> = labels.iter().filter(|(text, _)| text == name).collect();
        assert_eq!(
            places.len(),
            2,
            "{name} on both the plan and panel: {labels:?}"
        );
    }
    for coords in ["0.0, 0.0 m", "3.0, 0.0 m"] {
        assert!(labels.iter().any(|(text, _)| text == coords), "{labels:?}");
    }
    assert!(!labels.iter().any(|(text, _)| text == "AP 1"));
    h.click("rx1");
    assert_eq!(
        h.controls.plan.selection,
        Some(plan::Selection::Receiver(0))
    );

    h.app.world_mut().insert_resource(StageOverlay::default());
    let labels = h.draw(vec![]);
    assert!(labels.iter().any(|(text, _)| text == "AP 1"));
    assert!(
        !labels
            .iter()
            .any(|(text, _)| text == "Router" || text == "rx1")
    );
    assert_eq!(h.controls.plan.selection, None);
}

#[test]
fn real_stage_layers_show_zones_and_the_scripted_position() {
    let mut h = Harness::new(1280.0, 900.0);
    let labels: Vec<_> = h.draw(vec![]).into_iter().map(|(text, _)| text).collect();
    assert!(
        !labels
            .iter()
            .any(|l| l == "Bed" || l == "Scripted position")
    );
    let world = h.app.world_mut();
    world.insert_resource(crate::pipeline_source::StageOverlay {
        zones: vec![
            ("Doorway".into(), [0.0, 0.0], [1.0, 1.5]),
            ("Bed".into(), [3.0, 1.5], [4.5, 3.0]),
        ],
        ..default()
    });
    let truth = cc_core::Track {
        id: 1,
        position: cc_core::Position {
            x: 2.0,
            y: 2.0,
            z: Some(0.9),
        },
        timestamp: 0,
    };
    world
        .resource_mut::<crate::bridge::LatestDiagnostics>()
        .frame = cc_pipeline::FrameDiagnostics {
        ground_truth: vec![truth],
        height_source: cc_pipeline::HeightSource::Scripted,
        ..default()
    };
    h.draw(vec![]);
    let labels: Vec<_> = h.draw(vec![]).into_iter().map(|(text, _)| text).collect();
    for expected in ["Doorway", "Bed", "Scripted position"] {
        assert!(
            labels.iter().any(|l| l == expected),
            "missing {expected}: {labels:?}"
        );
    }
}

#[test]
fn a_reflection_gap_holds_only_the_plan_marker_until_recovery_or_timeout() {
    use crate::bridge::{self, LatestTracks};
    let mut h = Harness::new(1280., 760.);
    let layout = cc_sim::RadioLayout::from_toml(include_str!(
        "../../../../crates/cc-sim/layouts/demo-two-antenna.toml"
    ))
    .unwrap();
    h.app.world_mut().resource_mut::<StageOverlay>().devices =
        Some(Devices::from_layout(&layout, [0.; 3]));
    let (tx, rx) = bridge::channel();
    h.app.add_plugins(bridge::BridgePlugin).insert_resource(rx);
    let frame = |h: &mut Harness, ms: u64, measured: bool| {
        let timestamp = ms * 1_000_000;
        // During the first Long walk crossing the scripted ring moves
        // away from the estimate and competes with its label for space.
        let mut track = cc_core::Track {
            id: cc_pipeline::ESTIMATED_TRACK_ID,
            timestamp,
            position: cc_core::Position {
                x: 0.84,
                y: 0.77,
                z: Some(1.75),
            },
        };
        let tracks = measured.then(|| track.clone()).into_iter().collect();
        if !measured {
            track.position.x = 2.16;
        }
        tx.send(bridge::PipelineOutput::Frame {
            occupancy: cc_core::OccupancyFrame {
                timestamp,
                grid: cc_core::OccupancyGrid {
                    origin: [0.; 3],
                    dimensions: [1; 3],
                    extent: [5., 4., 2.5],
                    voxel_size: [5., 4., 2.5],
                    cells: vec![cc_core::OccupancyState::Unknown],
                },
                centroids: measured
                    .then(|| track.position.clone())
                    .into_iter()
                    .collect(),
            },
            tracks,
            diagnostics: Box::new(cc_pipeline::FrameDiagnostics {
                height_source: cc_pipeline::HeightSource::Scripted,
                ground_truth: vec![track],
                ..default()
            }),
            ingested_at: std::time::Instant::now(),
            timings: default(),
        })
        .unwrap();
        h.app.update();
        h.draw(vec![])
            .into_iter()
            .any(|(text, _)| text == "no reflection")
    };
    assert!(!frame(&mut h, 0, false), "no position during warm-up");
    assert!(!frame(&mut h, 100, true));
    assert!(frame(&mut h, 135, false), "show the last measured position");
    let world = h.app.world();
    assert!(world.resource::<LatestTracks>().0.is_empty());
    assert!(
        world
            .resource::<LatestOccupancy>()
            .0
            .as_ref()
            .unwrap()
            .centroids
            .is_empty()
    );
    assert_eq!(world.resource::<LatestDiagnostics>().position_error_m, None);
    assert!(!frame(&mut h, 500, true), "live estimate replaces the hold");
    assert!(frame(&mut h, 535, false));
    (h.width, h.height) = (640., 480.);
    assert!(frame(&mut h, 2565, false), "cover the Long walk crossing");
    assert!(
        !frame(&mut h, 2635, false),
        "empty frames must not extend the hold"
    );
}

#[test]
fn estimated_feeds_show_the_position_error_and_reflection() {
    let mut h = Harness::new(1280.0, 1000.0);
    h.click("Engineering");
    let labels: Vec<_> = h.draw(vec![]).into_iter().map(|(text, _)| text).collect();
    assert!(
        !labels
            .iter()
            .any(|l| l == "Position error" || l == "Motion energy")
    );
    let mut diagnostics = h
        .app
        .world_mut()
        .resource_mut::<crate::bridge::LatestDiagnostics>();
    diagnostics.position_error_m = Some(0.034);
    diagnostics.frame = cc_pipeline::FrameDiagnostics {
        motion_energy: Some(0.25),
        reflections: vec![cc_core::ReflectionObservation {
            tx: 0,
            rxs: [0, 1],
            path_length_m: 4.5,
            bearing_rad: std::f64::consts::FRAC_PI_2,
        }],
        height_source: cc_pipeline::HeightSource::Scripted,
        ..default()
    };
    h.draw(vec![]);
    let labels: Vec<_> = h.draw(vec![]).into_iter().map(|(text, _)| text).collect();
    for expected in [
        "Position error",
        "0.03 m",
        "Simulator-verified · height: scripted",
        "Alert zone",
        "0.250",
        "4.50 m",
        "90°",
    ] {
        assert!(
            labels.iter().any(|l| l == expected),
            "missing {expected}: {labels:?}"
        );
    }
}
