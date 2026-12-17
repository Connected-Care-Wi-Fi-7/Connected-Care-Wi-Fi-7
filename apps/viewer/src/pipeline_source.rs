//! Optional local pipeline input. Scripted replay uses the simulator's
//! real-time pacing; the headless runner keeps its unpaced, deterministic replay.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
    },
    thread,
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use bevy::prelude::{
    App, IntoScheduleConfigs, Local, Plugin, PreUpdate, Resource, World, error, info, warn,
};
use cc_alerts::AlertsConfig;
use cc_core::PluginConfig;
use cc_mapping::SpaceConfig;
use cc_pipeline::{
    FakeOptions, IngestClock, PipelineOptions, PipelineOutput, RealStagesInputs, RunningPipeline,
    Stages, StopHandle,
};
use cc_sim::{RadioLayout, Scene, SimulatedSource, recording::Pacing};

use crate::{
    bridge::{self, FeedName, SendError},
    dashboard_sink::{DEFAULT_DISPLAY_TIMEOUT, DashboardSink},
    scene::{Devices, Room},
};

/// A pipeline ready to start once the window has drawn.
pub(crate) enum Launch {
    /// Scripted replay, released by the simulator's real-time clock.
    Scripted {
        config: PluginConfig,
        source: Box<SimulatedSource>,
        space: SpaceConfig,
        /// Time between captures, used to present them at the same cadence.
        period: Duration,
    },
    /// Fake stages with the default options.
    Stages(Stages, PipelineOptions),
    /// The real DSP, mapping and alert stages on simulated CSI. The pipeline
    /// publishes alerts to the dashboard itself.
    RealStages {
        config: PluginConfig,
        source: Box<SimulatedSource>,
        space: SpaceConfig,
        inputs: Box<RealStagesInputs>,
    },
}

/// Alert zones and radios for a real-stage launch. Empty for other launches.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub(crate) struct StageOverlay {
    /// Trigger zones from the alerts config, by name and floor corners in metres.
    pub(crate) zones: Vec<(String, [f64; 2], [f64; 2])>,
    /// The layout used by the running simulator, including the ray's origin.
    pub(crate) devices: Option<Devices>,
}

impl StageOverlay {
    /// The radios on show: the running layout's, otherwise the room's.
    pub(crate) fn devices<'a>(&'a self, room: &'a Room) -> &'a Devices {
        self.devices.as_ref().unwrap_or(&room.devices)
    }

    fn of(launch: &Launch) -> Self {
        let Launch::RealStages { inputs, space, .. } = launch else {
            return Self::default();
        };
        Self {
            zones: (inputs.alerts.zones.iter())
                .map(|zone| (zone.name().to_owned(), zone.min(), zone.max()))
                .collect(),
            devices: Some(Devices::from_layout(&inputs.layout, space.origin)),
        }
    }
}

/// A started pipeline, and the dashboard sink if the pipeline did not take it.
type Running = (
    RunningPipeline,
    Receiver<PipelineOutput>,
    Option<DashboardSink>,
);

impl Launch {
    fn spawn(self, sink: DashboardSink) -> Result<Running> {
        match self {
            Self::RealStages {
                config,
                source,
                space,
                inputs,
            } => {
                let clock = IngestClock::default();
                let sink = Box::new(sink.with_ingest_clock(clock.clone()));
                let (pipeline, outputs) = cc_pipeline::spawn_real_stages(
                    &config,
                    &FakeOptions::default(),
                    *source,
                    &space,
                    &inputs,
                    sink,
                    Some(clock),
                )?;
                Ok((pipeline, outputs, None))
            }
            Self::Scripted {
                config,
                source,
                space,
                ..
            } => {
                let (pipeline, outputs) = cc_pipeline::spawn_ground_truth(
                    &config,
                    &FakeOptions::default(),
                    *source,
                    &space,
                )
                .with_context(|| {
                    format!(
                        "the viewer limits scripted replay to {} MiB of cells per grid",
                        space.max_grid_bytes / (1024 * 1024)
                    )
                })?;
                Ok((pipeline, outputs, Some(sink)))
            }
            Self::Stages(stages, options) => {
                let (pipeline, outputs) = cc_pipeline::spawn(stages, options)?;
                Ok((pipeline, outputs, Some(sink)))
            }
        }
    }
}

struct Prepared(Launch, bridge::PipelineSender);

/// Plug-in choices for the built-in example scenes. The threshold classifier
/// raises a possible fall from the scripted fall.
const EXAMPLE_PLUGINS: &str = include_str!("../../../config/viewer-walk.example.toml");

/// Plug-ins, radio layout and alert zones for example scenes run through the
/// real stages, the same files the demo config names.
const DEMO_PLUGINS: &str = include_str!("../../../config/demo.example.toml");
const DEMO_LAYOUT: &str = include_str!("../../../crates/cc-sim/layouts/demo-two-antenna.toml");
const DEMO_ALERTS: &str = include_str!("../../../config/alerts.example.toml");

/// Capture rate for the real stages. `cc-dsp` needs about 200 Hz to follow
/// walking and falling without the phase wrapping between captures.
const REAL_STAGE_RATE_HZ: u64 = 200;

/// Real-stage frames shown per second of capture time. The bridge presents
/// one frame per render update, so the rest are skipped, not queued.
const DISPLAY_RATE_HZ: u64 = 30;

/// Cell memory per grid in scripted replay. The factory budgets 11 grids;
/// four more queued by the viewer and one on screen keep the total cell data
/// within 64 MiB. A space the headless runner accepts can exceed this.
const VIEWER_MAX_GRID_BYTES: usize = 4 * 1024 * 1024;

/// The update pass that starts a queued pipeline. Pass 1 draws the first
/// frame and pass 2 uploads the fonts it laid out, so GPU start-up is never
/// counted as frame delay.
const START_PASS: u8 = 3;

/// Starts queued pipelines once the window has drawn, so GPU initialisation
/// time is never counted as a frame delay.
pub(crate) struct PipelineSourcePlugin;

impl Plugin for PipelineSourcePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PreUpdate,
            start
                .before(bridge::drain_pipeline)
                .run_if(after_initial_render),
        );
    }
}

/// Load the same config as the headless runner and start it after the window is ready.
pub(crate) fn configure(app: &mut App, path: &Path, space: Option<&Path>) -> Result<SpaceConfig> {
    let (space, launch, name) = load(path, space)?;
    install(app, launch, name);
    Ok(space)
}

/// Load a pipeline config and the space it maps into.
pub(crate) fn load(
    path: &Path,
    space: Option<&Path>,
) -> Result<(SpaceConfig, Launch, &'static str)> {
    // The headless runner's loader, so both resolve the scene and space alike.
    let (config, scripted) = cc_pipeline::load_pipeline_config(path)?;
    let (space, launch, name) = if let Some(mut inputs) = scripted {
        ensure!(
            space.is_none(),
            "the ground_truth section already specifies the space"
        );
        if let Some(real) = inputs.real_stages.take() {
            let (space, launch) = prepare_real(
                config,
                inputs.scene,
                inputs.space,
                inputs.frame_rate_hz,
                inputs.seed,
                real,
            )?;
            return Ok((space, launch, "Real stages"));
        }
        let (space, launch) = prepare_scripted(
            config,
            inputs.scene,
            inputs.space,
            inputs.frame_rate_hz,
            inputs.seed,
        )?;
        (space, launch, "Scripted replay")
    } else {
        let path = space.unwrap_or_else(|| Path::new("config/space.example.toml"));
        let space = SpaceConfig::load(path)
            .with_context(|| format!("could not load space config {}", path.display()))?;
        let stages = cc_pipeline::build_stages(&config, &FakeOptions::default())?;
        (
            space,
            Launch::Stages(stages, PipelineOptions::default()),
            "Fake pipeline",
        )
    };
    Ok((space, launch, name))
}

/// A built-in example scene in `space`, through the real stages when
/// `estimated`, otherwise scripted replay. Alert logs go under `logs`.
pub(crate) fn example(
    scene: &str,
    space: SpaceConfig,
    estimated: bool,
    logs: &Path,
) -> Result<Launch> {
    let scene = Scene::from_toml(scene)?;
    if !estimated {
        let (config, _) = cc_pipeline::parse_pipeline_config(EXAMPLE_PLUGINS)?;
        return Ok(prepare_scripted(config, scene, space, 30, 42)?.1);
    }
    let (config, _) = cc_pipeline::parse_pipeline_config(DEMO_PLUGINS)?;
    let inputs = RealStagesInputs {
        layout: RadioLayout::from_toml(DEMO_LAYOUT)?,
        alerts: AlertsConfig::from_toml(DEMO_ALERTS)?,
        reflector_height_m: None,
        alert_log: logs.join("alerts.jsonl"),
        undelivered_log: logs.join("undelivered.jsonl"),
    };
    Ok(prepare_real(config, scene, space, REAL_STAGE_RATE_HZ, 42, inputs)?.1)
}

/// Default directory for the example scenes' alert logs.
pub(crate) fn default_log_dir() -> PathBuf {
    PathBuf::from("logs")
}

/// Prepare the real stages on simulated CSI and return the space they map into.
fn prepare_real(
    config: PluginConfig,
    scene: Scene,
    space: SpaceConfig,
    rate_hz: u64,
    seed: u64,
    inputs: RealStagesInputs,
) -> Result<(SpaceConfig, Launch)> {
    let space = limit_grid(space);
    let source = cc_pipeline::real_stage_source(scene, rate_hz, seed, &inputs.layout)?
        .with_pacing(Pacing::RealTime);
    let launch = Launch::RealStages {
        config,
        source: Box::new(source),
        space: space.clone(),
        inputs: Box::new(inputs),
    };
    Ok((space, launch))
}

fn limit_grid(mut space: SpaceConfig) -> SpaceConfig {
    if space.max_grid_bytes > VIEWER_MAX_GRID_BYTES {
        info!(
            "limiting scripted replay to {} MiB of cells per grid (space allows {} bytes)",
            VIEWER_MAX_GRID_BYTES / (1024 * 1024),
            space.max_grid_bytes
        );
        space.max_grid_bytes = VIEWER_MAX_GRID_BYTES;
    }
    space
}

/// Prepare scripted replay and return the space it maps into.
fn prepare_scripted(
    config: PluginConfig,
    scene: Scene,
    space: SpaceConfig,
    rate_hz: u64,
    seed: u64,
) -> Result<(SpaceConfig, Launch)> {
    let space = limit_grid(space);
    // The clock starts at the first poll, after the window has drawn.
    let source = SimulatedSource::new(scene, rate_hz, seed)?.with_pacing(Pacing::RealTime);
    let launch = Launch::Scripted {
        config,
        source: Box::new(source),
        space: space.clone(),
        period: Duration::from_nanos(1_000_000_000 / rate_hz),
    };
    Ok((space, launch))
}

fn install(app: &mut App, launch: Launch, name: &'static str) {
    if !app.is_plugin_added::<PipelineSourcePlugin>() {
        app.add_plugins(PipelineSourcePlugin);
    }
    queue(app.world_mut(), launch, name);
}

/// Connect the bridge now and start `launch` on the next permitted pass.
pub(crate) fn queue(world: &mut World, launch: Launch, name: &'static str) {
    // Keep the bridge connected while the first render and the following
    // font upload complete. Start the capture clock on a later pass.
    let (tx, mut rx) = bridge::with_capacity(4);
    match &launch {
        Launch::Scripted { period, .. } => rx = rx.with_playback(*period),
        Launch::RealStages { .. } => {
            rx = rx.with_playback(Duration::from_nanos(1_000_000_000 / DISPLAY_RATE_HZ));
        }
        Launch::Stages(..) => {}
    }
    tx.begin_replay();
    world.insert_resource(StageOverlay::of(&launch));
    world.insert_non_send(Prepared(launch, tx));
    world.insert_resource(rx);
    world.insert_resource(FeedName(name));
}

/// Stop the running or queued pipeline, waiting for its threads to end.
pub(crate) fn stop(world: &mut World) {
    world.remove_non_send::<Prepared>();
    world.remove_resource::<Worker>();
}

/// Show a pipeline that could not be started as a failed replay.
pub(crate) fn fail(world: &mut World, name: &'static str, reason: String) {
    let (tx, rx) = bridge::with_capacity(1);
    tx.fail(reason);
    world.insert_resource(rx);
    world.insert_resource(FeedName(name));
}

fn after_initial_render(mut pass: Local<u8>) -> bool {
    *pass = pass.saturating_add(1);
    *pass >= START_PASS
}

#[derive(Resource)]
struct Worker {
    stop: StopHandle,
    cancel: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Release a scripted send waiting for room before joining.
        self.cancel.store(true, Ordering::Release);
        self.stop.stop();
        if let Some(worker) = self.thread.take()
            && worker.join().is_err()
        {
            error!("pipeline viewer thread failed");
        }
    }
}

fn start(world: &mut World) {
    let Some(Prepared(launch, tx)) = world.remove_non_send::<Prepared>() else {
        return;
    };
    // Scripted replay shows every capture; a live source drops stale state.
    let in_order = matches!(launch, Launch::Scripted { .. } | Launch::RealStages { .. });
    // Real stages run faster than the display, so only some frames are shown.
    let display_every_ns = match launch {
        Launch::RealStages { .. } => 1_000_000_000 / DISPLAY_RATE_HZ,
        _ => 0,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let cancelled = Arc::clone(&cancel);
    let (sink, confirmations) = DashboardSink::new(tx.clone(), DEFAULT_DISPLAY_TIMEOUT);
    // The real stages take the sink; other pipelines leave it to this worker.
    let (pipeline, outputs, mut sink) = match launch.spawn(sink) {
        Ok(running) => running,
        Err(err) => {
            error!("could not start pipeline: {err:#}");
            tx.fail(format!("{err:#}"));
            return;
        }
    };
    let stop = pipeline.stop_handle();
    // The configured sink still belongs to the pipeline. The dashboard is
    // a separate consumer of its frame-then-alert output stream.
    let worker = thread::Builder::new()
        .name("viewer-pipeline".into())
        .spawn(move || {
            let mut origin = None;
            let mut next_shown_ns = 0;
            for output in outputs {
                match output {
                    PipelineOutput::Frame {
                        occupancy,
                        tracks,
                        ingested_at,
                        diagnostics,
                        timings,
                        ..
                    } => {
                        origin = Some(ingested_at);
                        // Diagnostics and stage latency update only on shown
                        // frames (one per 1/30 s of capture time, about 1 in 7
                        // at 200 Hz), so gaps look longer and the latency mean
                        // is sampled.
                        if occupancy.timestamp < next_shown_ns {
                            continue;
                        }
                        next_shown_ns = occupancy.timestamp + display_every_ns;
                        let frame = bridge::PipelineOutput::Frame {
                            occupancy,
                            tracks,
                            ingested_at,
                            diagnostics: Box::new(diagnostics),
                            timings,
                        };
                        let sent = if in_order {
                            tx.send_in_order(frame, &cancelled)
                        } else {
                            tx.send(frame)
                        };
                        if let Err(SendError::Disconnected) = sent {
                            pipeline.stop_handle().stop();
                            break;
                        }
                    }
                    // The real stages have already published this alert.
                    PipelineOutput::Alert(alert) => {
                        if let Some(sink) = sink.as_mut()
                            && let Err(err) = sink.publish_timed(&alert, origin)
                        {
                            warn!("alert {} not confirmed by the panel: {err}", alert.id);
                        }
                    }
                }
            }
            match pipeline.join() {
                Ok(report) => {
                    info!(
                        "replay complete, {} frames, {} alerts",
                        report.frames, report.alerts
                    );
                    tx.finish();
                }
                Err(err) => {
                    error!("pipeline stopped: {err}");
                    tx.fail(err.to_string());
                }
            }
        });
    match worker {
        Ok(thread) => {
            world.insert_resource(confirmations);
            world.insert_resource(Worker {
                stop,
                cancel,
                thread: Some(thread),
            });
        }
        Err(err) => {
            stop.stop();
            error!("could not start dashboard consumer: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::alert_log::{AlertLog, AlertLogPlugin};
    use crate::bridge::{BridgePlugin, BridgeStats, LatestOccupancy, LatestTracks, ReplayStatus};

    #[test]
    fn scripted_pipeline_has_a_final_frame_and_preserves_the_alert() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/ground-truth.example.toml");
        let mut app = App::new();
        app.add_plugins((BridgePlugin, AlertLogPlugin));
        configure(&mut app, &path, None).unwrap();
        app.update();
        assert!(app.world().resource::<BridgeStats>().connected);
        assert!(
            !app.world().contains_resource::<Worker>(),
            "wait until the first render has completed"
        );
        assert_eq!(app.world().resource::<AlertLog>().raised(), 0);
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            app.update();
            let stats = app.world().resource::<BridgeStats>();
            if stats.replay == ReplayStatus::Finished {
                break;
            }
            assert!(stats.connected && Instant::now() < end);
            thread::sleep(Duration::from_millis(5));
        }
        let stats = app.world().resource::<BridgeStats>();
        assert_eq!((stats.frames, stats.dropped), (120, 0));
        assert!(stats.state_latency.is_some());
        let frame = app
            .world()
            .resource::<LatestOccupancy>()
            .0
            .as_ref()
            .unwrap();
        assert_eq!(frame.centroids.len(), 1);
        assert!(frame.centroids[0].y > 1.8);
        let log = app.world().resource::<AlertLog>();
        assert_eq!(log.unacknowledged_high(), 1);
        assert!(log.worst_latency().is_some());
    }

    fn temp_logs(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-viewer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn fall_example_through_the_real_stages_raises_one_open_possible_fall() {
        let logs = temp_logs("real-fall");
        let fall = include_str!("../../../crates/cc-sim/scenes/fall.toml");
        let launch = example(fall, example_space(), true, &logs).unwrap();
        assert!(matches!(launch, Launch::RealStages { .. }));
        let mut app = App::new();
        app.add_plugins((BridgePlugin, AlertLogPlugin));
        install(&mut app, launch, "Fall");
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            app.update();
            let stats = app.world().resource::<BridgeStats>();
            if stats.replay == ReplayStatus::Finished {
                break;
            }
            assert!(Instant::now() < end, "replay did not finish: {stats:?}");
            thread::sleep(Duration::from_millis(5));
        }
        let stats = app.world().resource::<BridgeStats>();
        // 3 s of capture at 200 Hz, shown at 30 Hz.
        assert!((85..=95).contains(&stats.frames), "{} frames", stats.frames);
        assert_eq!(stats.dropped, 0);
        let diagnostics = app.world().resource::<crate::bridge::LatestDiagnostics>();
        assert_eq!(
            diagnostics.frame.height_source,
            cc_pipeline::HeightSource::Scripted
        );
        let log = app.world().resource::<AlertLog>();
        assert_eq!(log.unacknowledged_high(), 1);
        assert_eq!(log.raised(), 1);
        assert!(log.worst_latency().is_some());
        let written = std::fs::read_to_string(logs.join("alerts.jsonl")).unwrap();
        assert_eq!(written.lines().count(), 1);
        let _ = std::fs::remove_dir_all(&logs);
    }

    #[test]
    fn demo_config_launches_the_real_stages() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/demo.example.toml");
        let (_, launch, name) = load(&path, None).unwrap();
        assert!(matches!(launch, Launch::RealStages { .. }));
        assert_eq!(name, "Real stages");
    }

    #[test]
    fn real_stage_examples_draw_the_alert_zones_and_the_receiver() {
        let fall = include_str!("../../../crates/cc-sim/scenes/fall.toml");
        let launch = example(fall, example_space(), true, &temp_logs("overlay")).unwrap();
        let overlay = StageOverlay::of(&launch);
        let names: Vec<_> = overlay
            .zones
            .iter()
            .map(|(name, ..)| name.as_str())
            .collect();
        assert_eq!(names, ["Doorway", "Bed"]);
        assert_eq!(overlay.zones[1].1, [3.0, 1.5]);
        let devices = overlay.devices.unwrap();
        assert_eq!(
            devices.receivers,
            [("rx1".into(), bevy::prelude::Vec3::new(3.0, 1.0, 0.0))]
        );
        assert_eq!(
            devices.access_points,
            [("Router".into(), bevy::prelude::Vec3::Y)]
        );
    }

    #[test]
    fn scripted_examples_still_replay_without_the_real_stages() {
        let fall = include_str!("../../../crates/cc-sim/scenes/fall.toml");
        let launch = example(fall, example_space(), false, &temp_logs("scripted")).unwrap();
        assert!(matches!(launch, Launch::Scripted { .. }));
        assert_eq!(StageOverlay::of(&launch), StageOverlay::default());
    }

    fn walk_plugins() -> PluginConfig {
        let config = include_str!("../../../config/viewer-walk.example.toml");
        cc_pipeline::parse_pipeline_config(config).unwrap().0
    }

    fn example_space() -> SpaceConfig {
        SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap()
    }

    /// An app whose scripted pipeline starts on the third update.
    fn replay_app(scene: Scene, space: SpaceConfig) -> App {
        let mut app = App::new();
        app.add_plugins(BridgePlugin);
        let (_, launch) = prepare_scripted(walk_plugins(), scene, space, 30, 0).unwrap();
        install(&mut app, launch, "Scripted replay");
        app
    }

    #[test]
    fn replay_reports_a_space_that_excludes_the_ground_truth_floor() {
        let mut space = example_space();
        space.origin[2] = 1.0;
        space.validate().unwrap();
        let scene = Scene::from_toml("duration_ms = 1\noccupants = []").unwrap();
        let mut app = replay_app(scene, space);
        for _ in 0..START_PASS {
            app.update();
        }
        let stats = app.world().resource::<BridgeStats>();
        assert!(!stats.connected);
        assert!(
            matches!(&stats.replay, ReplayStatus::Failed(reason) if reason.contains("floor at z = 0 m"))
        );
    }

    #[test]
    fn replay_error_names_the_viewer_grid_limit() {
        // About 6 MB of cells: within the space's own limit, over the viewer's.
        let mut space = example_space();
        space.voxel_size = 0.02;
        space.validate().unwrap();
        let scene = Scene::from_toml("duration_ms = 1\noccupants = []").unwrap();
        let mut app = replay_app(scene, space);
        for _ in 0..START_PASS {
            app.update();
        }
        let stats = app.world().resource::<BridgeStats>();
        assert!(
            matches!(&stats.replay, ReplayStatus::Failed(reason) if reason.contains("viewer limits scripted replay to 4 MiB")),
            "{:?}",
            stats.replay
        );
    }

    #[test]
    fn invalid_pose_clears_the_last_valid_replay_frame() {
        let scene = Scene::from_toml(
            r#"
            duration_ms = 150
            [[occupants]]
            id = 9
            keyframes = [
                { time_ms = 0, x_m = 1.0, y_m = 1.0, height_m = 1.75 },
                { time_ms = 50, x_m = 2.0, y_m = 1.0, height_m = 1.75 },
                { time_ms = 150, x_m = 12.0, y_m = 1.0, height_m = 1.75 },
            ]
        "#,
        )
        .unwrap();
        let mut app = replay_app(scene, example_space());
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut showed_valid_frame = false;
        loop {
            app.update();
            let stats = app.world().resource::<BridgeStats>();
            if let ReplayStatus::Failed(reason) = &stats.replay {
                assert!(reason.contains("occupant 9"), "{reason}");
                break;
            }
            assert!(Instant::now() < deadline, "invalid replay did not fail");
            if app.world().resource::<LatestOccupancy>().0.is_some() {
                assert_eq!(app.world().resource::<LatestTracks>().0[0].id, 9);
                showed_valid_frame = true;
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert!(showed_valid_frame);
        app.update();
        assert!(!app.world().resource::<BridgeStats>().positions_available());
        assert!(app.world().resource::<LatestOccupancy>().0.is_none());
        assert!(app.world().resource::<LatestTracks>().0.is_empty());
    }

    #[test]
    fn two_occupants_stay_in_sync_with_each_presented_capture_after_a_stall() {
        let scene = include_str!("../../../crates/cc-sim/scenes/two-occupants.toml");
        let mut app = replay_app(Scene::from_toml(scene).unwrap(), example_space());
        let deadline = Instant::now() + Duration::from_secs(3);
        for expected in 1..=2 {
            while app.world().resource::<BridgeStats>().frames < expected {
                assert!(Instant::now() < deadline, "no capture {expected}");
                app.update();
                thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(app.world().resource::<BridgeStats>().frames, expected);
            let frame = app
                .world()
                .resource::<LatestOccupancy>()
                .0
                .as_ref()
                .unwrap();
            assert_eq!(frame.timestamp, (expected - 1) * 1_000_000_000 / 30);
            let tracks = &app.world().resource::<LatestTracks>().0;
            assert_eq!(tracks.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2]);
            for (track, centroid) in tracks.iter().zip(&frame.centroids) {
                assert_eq!(track.timestamp, frame.timestamp);
                assert_eq!(
                    (track.position.x, track.position.y),
                    (centroid.x, centroid.y)
                );
            }
            if expected == 1 {
                thread::sleep(Duration::from_millis(300));
            }
        }
    }
}
