//! Switch the feed between the walking demo and the configured pipeline
//! without restarting the viewer.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use bevy::prelude::{App, IntoScheduleConfigs, Plugin, PreUpdate, Resource, World, error};
use cc_mapping::SpaceConfig;

use crate::{
    alert_log::AlertLog,
    bridge::{self, BridgeStats, LatestOccupancy, LatestTracks, PipelineReceiver},
    dashboard_sink::AlertConfirmations,
    fake_source,
    pipeline_source::{self, PipelineSourcePlugin},
    scene::TrackTrails,
    telemetry::InputRate,
};

/// A feed the caregiver can select from the View menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scenario {
    /// The continuous walking demo.
    Demo,
    /// The file passed with `--pipeline`.
    Configured,
}

impl Scenario {
    /// The name shown in the menu and, while it runs, in the top bar.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Demo => "Walking demo",
            Self::Configured => "Configuration file",
        }
    }
}

/// The running scenario and a switch requested by the interface.
#[derive(Resource, Clone)]
pub(crate) struct Scenarios {
    /// The scenario now running.
    pub(crate) current: Scenario,
    requested: Option<Scenario>,
    space: SpaceConfig,
    /// The `--pipeline` file and the space given with it, if any.
    configured: Option<(PathBuf, Option<PathBuf>)>,
}

impl Scenarios {
    /// Every selectable scenario, in menu order.
    pub(crate) fn available(&self) -> impl Iterator<Item = Scenario> + use<> {
        let configured = self.configured.as_ref().map(|_| Scenario::Configured);
        [Scenario::Demo].into_iter().chain(configured)
    }

    /// Switch on the next update. Requesting the current scenario restarts it.
    pub(crate) fn request(&mut self, scenario: Scenario) {
        self.requested = Some(scenario);
    }
}

/// Lets the interface restart or replace the feed while the app runs.
pub(crate) struct ScenarioPlugin(Scenarios);

impl ScenarioPlugin {
    /// `space` is the room on screen. Every scenario maps into it.
    pub(crate) fn new(space: SpaceConfig, configured: Option<(PathBuf, Option<PathBuf>)>) -> Self {
        Self(Scenarios {
            current: configured
                .as_ref()
                .map_or(Scenario::Demo, |_| Scenario::Configured),
            requested: None,
            space,
            configured,
        })
    }
}

impl Plugin for ScenarioPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<PipelineSourcePlugin>() {
            app.add_plugins(PipelineSourcePlugin);
        }
        app.insert_resource(self.0.clone())
            .add_systems(PreUpdate, switch.before(bridge::drain_pipeline));
    }
}

fn switch(world: &mut World) {
    let Some(mut scenarios) = world.get_resource_mut::<Scenarios>() else {
        return;
    };
    let Some(choice) = scenarios.requested.take() else {
        return;
    };
    scenarios.current = choice;
    let scenarios = scenarios.clone();
    // Without confirmations or a receiver, the old producer stops waiting.
    world.remove_resource::<AlertConfirmations>();
    world.remove_resource::<PipelineReceiver>();
    pipeline_source::stop(world);
    // A new session: no positions, trails, alerts or counters carry over.
    reset::<BridgeStats>(world);
    reset::<LatestOccupancy>(world);
    reset::<LatestTracks>(world);
    reset::<TrackTrails>(world);
    reset::<AlertLog>(world);
    reset::<InputRate>(world);
    if let Err(err) = launch(world, choice, &scenarios) {
        error!("could not start {}: {err:#}", choice.label());
        pipeline_source::fail(world, choice.label(), format!("{err:#}"));
    }
}

fn launch(world: &mut World, choice: Scenario, scenarios: &Scenarios) -> Result<()> {
    match choice {
        Scenario::Demo => fake_source::spawn_demo(world, fake_source::demo_room(&scenarios.space)?),
        Scenario::Configured => {
            let (path, space) = scenarios
                .configured
                .as_ref()
                .context("no configuration file was given")?;
            let (_, launch, name) = pipeline_source::load(path, space.as_deref())?;
            pipeline_source::queue(world, launch, name);
        }
    }
    Ok(())
}

fn reset<T: Resource + Default>(world: &mut World) {
    if world.contains_resource::<T>() {
        world.insert_resource(T::default());
    }
}
