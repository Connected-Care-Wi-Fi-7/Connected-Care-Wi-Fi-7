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

use anyhow::{Context, Result};
use cc_core::PluginConfig;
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
}

#[derive(Clone, Default)]
struct ViewerReplayClock(Arc<OnceLock<Instant>>);

impl ReplayClock for ViewerReplayClock {
    fn now(&self) -> Duration {
        self.0.get().map_or(Duration::ZERO, Instant::elapsed)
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
        let clock = ViewerReplayClock::default();
        let source = SimulatedSource::new(scene, rate_hz, seed)?
            .with_pacing(Pacing::RealTime)
            .with_clock(clock.clone());
        let feed = spawn_ground_truth(plugins, &FakeOptions::default(), source, space)?;
        Ok(Self {
            pipeline: Some(feed),
            clock,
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
        outputs.try_recv()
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
