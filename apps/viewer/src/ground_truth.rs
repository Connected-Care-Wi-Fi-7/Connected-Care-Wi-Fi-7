//! Connects the scripted occupancy pipeline to the viewer.

use std::{
    fs,
    path::Path,
    sync::{
        Arc, OnceLock,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use cc_core::{PluginConfig, Position, Track};
use cc_mapping::SpaceConfig;
use cc_pipeline::{
    FakeOptions, PipelineError, PipelineOutput, PipelineReport, RunningPipeline,
    parse_pipeline_config, spawn_ground_truth,
};
use cc_sim::{
    Scene, SimulatedSource,
    recording::{Pacing, ReplayClock},
};

/// Owns the bounded pipeline output queue and stops the worker threads on exit.
pub(crate) struct GroundTruthFeed {
    pipeline: Option<(RunningPipeline, Receiver<PipelineOutput>)>,
    clock: ViewerReplayClock,
    scene: Arc<Scene>,
    playback: PlaybackSchedule,
}

#[derive(Clone, Default)]
struct ViewerReplayClock(Arc<OnceLock<Instant>>);

impl ReplayClock for ViewerReplayClock {
    fn now(&self) -> Duration {
        self.0.get().map_or(Duration::ZERO, Instant::elapsed)
    }
}

struct PlaybackSchedule {
    period: Duration,
    next_due: Option<Instant>,
}

impl PlaybackSchedule {
    fn is_due(&self, now: Instant) -> bool {
        self.next_due.is_none_or(|due| now >= due)
    }

    fn presented(&mut self, now: Instant) {
        // Keep the cadence for ordinary render jitter. A longer stall resets
        // the deadline so the viewer never races through queued captures.
        let base = self
            .next_due
            .filter(|&due| now.saturating_duration_since(due) < self.period)
            .unwrap_or(now);
        self.next_due = Some(base + self.period);
    }
}

impl GroundTruthFeed {
    /// Opens the pipeline and returns the same space config used to build its occupancy grid.
    pub(crate) fn open(path: &Path) -> Result<(SpaceConfig, Self)> {
        let contents = fs::read_to_string(path)
            .with_context(|| format!("could not load pipeline config {}", path.display()))?;
        let (plugins, settings) = parse_pipeline_config(&contents)
            .with_context(|| format!("invalid pipeline config {}", path.display()))?;
        let settings = settings.context("ground-truth mode requires a [ground_truth] table")?;
        let directory = path.parent().unwrap_or_else(|| Path::new("."));
        let scene_path = directory.join(settings.scene);
        let space_path = directory.join(settings.space);
        let scene = Scene::load(&scene_path)
            .with_context(|| format!("could not load scene {}", scene_path.display()))?;
        let space = SpaceConfig::load(&space_path)
            .with_context(|| format!("could not load space config {}", space_path.display()))?;
        let feed = Self::start(
            &plugins,
            scene,
            &space,
            settings.frame_rate_hz,
            settings.seed,
        )
        .with_context(|| format!("could not start replay from {}", path.display()))?;
        Ok((space, feed))
    }

    fn start(
        plugins: &PluginConfig,
        scene: Scene,
        space: &SpaceConfig,
        rate_hz: u64,
        seed: u64,
    ) -> Result<Self> {
        let origin_z = space.origin[2];
        let ceiling = origin_z + space.height;
        ensure!(
            origin_z <= 0.0 && ceiling > 0.0,
            "ground-truth replay uses a floor at z = 0 m, outside the configured vertical range [{origin_z}, {ceiling}) m"
        );
        let clock = ViewerReplayClock::default();
        let source = SimulatedSource::new(scene, rate_hz, seed)?
            .with_pacing(Pacing::RealTime)
            .with_clock(clock.clone());
        let scene = source.shared_scene();
        let feed = spawn_ground_truth(plugins, &FakeOptions::default(), source, space)?;
        let playback = PlaybackSchedule {
            period: Duration::from_nanos(1_000_000_000 / rate_hz),
            next_due: None,
        };
        Ok(Self {
            pipeline: Some(feed),
            clock,
            scene,
            playback,
        })
    }

    /// Whether the viewer still owns a pipeline to poll.
    pub(crate) fn is_running(&self) -> bool {
        self.pipeline.is_some()
    }

    /// Reads the next available output when the floor plan is ready for it.
    pub(crate) fn try_recv(&mut self, now: Instant) -> Result<PipelineOutput, TryRecvError> {
        let (_, outputs) = self.pipeline.as_ref().ok_or(TryRecvError::Disconnected)?;
        self.clock.0.get_or_init(|| now);
        if !self.playback.is_due(now) {
            return Err(TryRecvError::Empty);
        }
        let output = outputs.try_recv()?;
        if matches!(output, PipelineOutput::Frame { .. }) {
            self.playback.presented(now);
        }
        Ok(output)
    }

    /// Reads the scripted occupant IDs and centroids at the frame's capture time.
    pub(crate) fn tracks_at(&self, timestamp: u64) -> Vec<Track> {
        self.scene
            .sample_at_ns(timestamp)
            .into_iter()
            .flatten()
            .map(|occupant| Track {
                id: occupant.id,
                timestamp,
                position: Position {
                    x: occupant.x_m,
                    y: occupant.y_m,
                    z: Some(occupant.height_m / 2.0),
                },
            })
            .collect()
    }

    /// Stops and joins the pipeline once, preserving the outcome for the UI.
    pub(crate) fn finish(&mut self) -> Option<Result<PipelineReport, PipelineError>> {
        let (pipeline, outputs) = self.pipeline.take()?;
        pipeline.stop_handle().stop();
        // Release any sender blocked on the full output queue before joining.
        drop(outputs);
        Some(pipeline.join())
    }
}

impl Drop for GroundTruthFeed {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use bevy::prelude::App;

    use super::*;
    use crate::bridge::{BridgePlugin, BridgeStats, LatestOccupancy, LatestTracks, ReplayStatus};

    fn space_and_plugins() -> (SpaceConfig, PluginConfig) {
        let space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        let (plugins, _) =
            parse_pipeline_config(include_str!("../../../config/viewer-walk.example.toml"))
                .unwrap();
        (space, plugins)
    }

    #[test]
    fn playback_preserves_cadence_and_recovers_after_a_stall() {
        let start = Instant::now();
        let period = Duration::from_millis(33);
        let mut schedule = PlaybackSchedule {
            period,
            next_due: None,
        };
        schedule.presented(start);
        assert!(!schedule.is_due(start + Duration::from_millis(32)));
        schedule.presented(start + Duration::from_millis(36));
        assert!(schedule.is_due(start + period * 2));

        let resumed = start + Duration::from_millis(300);
        assert!(schedule.is_due(resumed));
        schedule.presented(resumed);
        assert!(!schedule.is_due(resumed + Duration::from_millis(16)));
        assert!(schedule.is_due(resumed + period));
    }

    #[test]
    fn replay_rejects_a_space_that_excludes_the_ground_truth_floor() {
        let (mut space, plugins) = space_and_plugins();
        space.origin[2] = 1.0;
        space.validate().unwrap();
        let scene = Scene::from_toml("duration_ms = 1\noccupants = []").unwrap();
        let result = GroundTruthFeed::start(&plugins, scene, &space, 30, 0);
        assert!(matches!(result, Err(error) if error.to_string().contains("floor at z = 0 m")));
    }

    #[test]
    fn invalid_pose_remains_a_replay_failure_in_the_bridge() {
        let (space, plugins) = space_and_plugins();
        let scene = Scene::from_toml(
            r#"
            duration_ms = 100
            [[occupants]]
            id = 9
            keyframes = [
                { time_ms = 0, x_m = 7.0, y_m = 1.0, height_m = 1.75 },
                { time_ms = 100, x_m = 7.0, y_m = 1.0, height_m = 1.75 },
            ]
        "#,
        )
        .unwrap();
        let feed = GroundTruthFeed::start(&plugins, scene, &space, 30, 0).unwrap();
        let mut app = App::new();
        app.add_plugins(BridgePlugin).insert_non_send(feed);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            app.update();
            if matches!(
                &app.world().resource::<BridgeStats>().replay,
                ReplayStatus::Failed(_)
            ) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "invalid replay did not report a failure"
            );
            thread::sleep(Duration::from_millis(1));
        }
        app.update();
        let stats = app.world().resource::<BridgeStats>();
        assert!(!stats.connected);
        assert!(
            matches!(&stats.replay, ReplayStatus::Failed(reason) if reason.contains("occupant 9"))
        );
        assert!(app.world().resource::<LatestOccupancy>().0.is_none());
    }

    #[test]
    fn two_occupants_stay_in_sync_with_each_presented_capture_after_a_stall() {
        let (space, plugins) = space_and_plugins();
        let scene = Scene::from_toml(include_str!(
            "../../../crates/cc-sim/scenes/two-occupants.toml"
        ))
        .unwrap();
        let feed = GroundTruthFeed::start(&plugins, scene, &space, 30, 0).unwrap();
        let mut app = App::new();
        app.add_plugins(BridgePlugin).insert_non_send(feed);
        let deadline = Instant::now() + Duration::from_secs(3);
        for expected in 1..=2 {
            while app.world().resource::<BridgeStats>().frames < expected {
                assert!(
                    Instant::now() < deadline,
                    "replay did not produce capture {expected}"
                );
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
            assert_eq!(frame.centroids.len(), tracks.len());
            for (track, centroid) in tracks.iter().zip(&frame.centroids) {
                assert_eq!(track.timestamp, frame.timestamp);
                assert_eq!(track.position.x, centroid.x);
                assert_eq!(track.position.y, centroid.y);
                assert_eq!(track.position.z, centroid.z);
            }
            if expected == 1 {
                thread::sleep(Duration::from_millis(300));
            }
        }
    }
}
