//! Optional local pipeline input. Only the source clock is paced here.
//! The headless runner retains its unpaced, deterministic replay.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use bevy::prelude::{
    App, IntoScheduleConfigs, Local, PreUpdate, Resource, World, error, info, warn,
};
use cc_core::{CsiFrame, CsiPoll, CsiSession, CsiSource, CsiSourceError};
use cc_mapping::SpaceConfig;
use cc_pipeline::{FakeOptions, PipelineOptions, PipelineOutput, Stages, StopHandle};
use cc_sim::{Scene, SimulatedSource};

use crate::{
    bridge::{self, FeedName, SendError},
    dashboard_sink::{DEFAULT_DISPLAY_TIMEOUT, DashboardSink},
};

struct Prepared(Stages, PipelineOptions, bridge::PipelineSender);

/// Load the same config as the headless runner. Start after the window is ready
/// so GPU initialisation time is never counted as a frame delay.
pub(crate) fn configure(app: &mut App, path: &Path, space: Option<&Path>) -> Result<SpaceConfig> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("could not read pipeline config {}", path.display()))?;
    let (config, scripted) = cc_pipeline::parse_pipeline_config(&contents)
        .with_context(|| format!("invalid pipeline config {}", path.display()))?;
    let fakes = FakeOptions::default();
    let (space, stages, options, name) = if let Some(settings) = scripted {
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
        let source = SimulatedSource::new(scene, settings.frame_rate_hz, settings.seed)?;
        let (mut stages, options) =
            cc_pipeline::factory::build_ground_truth_stages(&config, &fakes, source, &space)?;
        stages.source = Box::new(Paced {
            source: stages.source,
            start: None,
            next: None,
        });
        (space, stages, options, "Scripted replay")
    } else {
        let space =
            SpaceConfig::load(space.unwrap_or_else(|| Path::new("config/space.example.toml")))?;
        (
            space,
            cc_pipeline::build_stages(&config, &fakes)?,
            PipelineOptions::default(),
            "Fake pipeline",
        )
    };
    // Keep the bridge connected while the first render and the following
    // font upload complete. Start the capture clock on the next pass.
    let (tx, rx) = bridge::with_capacity(4);
    app.insert_non_send(Prepared(stages, options, tx))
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

struct Paced {
    source: Box<dyn CsiSource>,
    start: Option<Instant>,
    next: Option<CsiFrame>,
}

impl CsiSource for Paced {
    fn session(&self) -> &CsiSession {
        self.source.session()
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        let frame = match self.next.take() {
            Some(frame) => frame,
            None => match self.source.poll_frame()? {
                CsiPoll::Frame(frame) => frame,
                other => return Ok(other),
            },
        };
        let start = self.start.get_or_insert_with(Instant::now);
        if start.elapsed() >= Duration::from_nanos(frame.captured_at_ns) {
            Ok(CsiPoll::Frame(frame))
        } else {
            self.next = Some(frame);
            Ok(CsiPoll::Pending)
        }
    }
}
