//! Optional local pipeline input. Scripted replay uses the simulator's
//! real-time pacing; the headless runner keeps its unpaced, deterministic replay.

use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use bevy::prelude::{
    App, IntoScheduleConfigs, Local, PreUpdate, Resource, World, error, info, warn,
};
use cc_core::PluginConfig;
use cc_mapping::SpaceConfig;
use cc_pipeline::{
    FakeOptions, PipelineOptions, PipelineOutput, RunningPipeline, Stages, StopHandle,
};
use cc_sim::{Scene, SimulatedSource, recording::Pacing};

use crate::{
    bridge::{self, FeedName, SendError},
    dashboard_sink::{DEFAULT_DISPLAY_TIMEOUT, DashboardSink},
};

/// A pipeline ready to start once the window has drawn.
enum Launch {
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
}

impl Launch {
    fn spawn(self) -> Result<(RunningPipeline, Receiver<PipelineOutput>)> {
        Ok(match self {
            Self::Scripted {
                config,
                source,
                space,
                ..
            } => {
                cc_pipeline::spawn_ground_truth(&config, &FakeOptions::default(), *source, &space)?
            }
            Self::Stages(stages, options) => cc_pipeline::spawn(stages, options)?,
        })
    }
}

struct Prepared(Launch, bridge::PipelineSender);

/// Load the same config as the headless runner. Start after the window is ready
/// so GPU initialisation time is never counted as a frame delay.
pub(crate) fn configure(app: &mut App, path: &Path, space: Option<&Path>) -> Result<SpaceConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("could not read pipeline config {}", path.display()))?;
    let (config, scripted) = cc_pipeline::parse_pipeline_config(&contents)
        .with_context(|| format!("invalid pipeline config {}", path.display()))?;
    let (space, launch, name) = if let Some(settings) = scripted {
        ensure!(
            space.is_none(),
            "the ground_truth section already specifies the space"
        );
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let scene_path = parent.join(settings.scene);
        let space_path = parent.join(settings.space);
        let scene = Scene::load(&scene_path)
            .with_context(|| format!("could not load {}", scene_path.display()))?;
        let mut space = SpaceConfig::load(&space_path)
            .with_context(|| format!("could not load {}", space_path.display()))?;
        // The factory budgets 11 grids. Allow four more queued by the viewer
        // and one on screen while keeping total cell data within 64 MiB.
        space.max_grid_bytes = space.max_grid_bytes.min(4 * 1024 * 1024);
        // The clock starts at the first poll, after the window has drawn.
        let source = SimulatedSource::new(scene, settings.frame_rate_hz, settings.seed)?
            .with_pacing(Pacing::RealTime);
        let launch = Launch::Scripted {
            config,
            source: Box::new(source),
            space: space.clone(),
            period: Duration::from_nanos(1_000_000_000 / settings.frame_rate_hz),
        };
        (space, launch, "Scripted replay")
    } else {
        let space =
            SpaceConfig::load(space.unwrap_or_else(|| Path::new("config/space.example.toml")))?;
        let stages = cc_pipeline::build_stages(&config, &FakeOptions::default())?;
        (
            space,
            Launch::Stages(stages, PipelineOptions::default()),
            "Fake pipeline",
        )
    };
    // Keep the bridge connected while the first render and the following
    // font upload complete. Start the capture clock on the next pass.
    let (tx, mut rx) = bridge::with_capacity(4);
    if let Launch::Scripted { period, .. } = &launch {
        rx = rx.with_playback(*period);
    }
    tx.begin_replay();
    app.insert_non_send(Prepared(launch, tx))
        .insert_resource(rx)
        .insert_resource(FeedName(name))
        .add_systems(
            PreUpdate,
            start
                .before(bridge::drain_pipeline)
                .run_if(after_initial_render),
        );
    Ok(space)
}

fn after_initial_render(mut pass: Local<u8>) -> bool {
    *pass = pass.saturating_add(1);
    *pass == 3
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
    let in_order = matches!(launch, Launch::Scripted { .. });
    let cancel = Arc::new(AtomicBool::new(false));
    let cancelled = Arc::clone(&cancel);
    let (pipeline, outputs) = match launch.spawn() {
        Ok(running) => running,
        Err(err) => {
            error!("could not start pipeline: {err:#}");
            tx.fail(format!("{err:#}"));
            return;
        }
    };
    let (mut sink, confirmations) = DashboardSink::new(tx.clone(), DEFAULT_DISPLAY_TIMEOUT);
    let stop = pipeline.stop_handle();
    // The configured sink still belongs to the pipeline. The dashboard is
    // a separate consumer of its frame-then-alert output stream.
    let worker = thread::Builder::new()
        .name("viewer-pipeline".into())
        .spawn(move || {
            let mut origin = None;
            for output in outputs {
                match output {
                    PipelineOutput::Frame {
                        occupancy,
                        tracks,
                        ingested_at,
                        ..
                    } => {
                        origin = Some(ingested_at);
                        let frame = bridge::PipelineOutput::Frame {
                            occupancy,
                            tracks,
                            ingested_at,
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
                    PipelineOutput::Alert(alert) => {
                        if let Err(err) = sink.publish_timed(&alert, origin) {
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
    use crate::bridge::{BridgePlugin, BridgeStats, LatestOccupancy, ReplayStatus};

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
}
