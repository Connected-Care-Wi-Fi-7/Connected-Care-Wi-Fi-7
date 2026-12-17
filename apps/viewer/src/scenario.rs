//! Switch the feed between the walking demo, the configured pipeline and the
//! simulator's example scenes without restarting the viewer.

use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use bevy::prelude::{App, IntoScheduleConfigs, Plugin, PreUpdate, Resource, World, error};
use cc_mapping::{SpaceConfig, VoxelGrid};
use cc_sim::Scene;

use crate::{
    alert_log::AlertLog,
    bridge::{
        self, BridgeStats, LatestDiagnostics, LatestOccupancy, LatestTracks, PipelineReceiver,
        StageLatency,
    },
    dashboard_sink::AlertConfirmations,
    fake_source,
    pipeline_source::{self, PipelineSourcePlugin},
    scene::TrackTrails,
    telemetry::InputRate,
};

/// The `cc-sim` example scenes, built into the viewer so the menu works from
/// any directory.
const EXAMPLES: [(&str, &str); 5] = [
    (
        "Walk",
        include_str!("../../../crates/cc-sim/scenes/walk.toml"),
    ),
    (
        "Long walk",
        include_str!("../../../crates/cc-sim/scenes/viewer-walk.toml"),
    ),
    (
        "Sit down",
        include_str!("../../../crates/cc-sim/scenes/sit.toml"),
    ),
    (
        "Fall",
        include_str!("../../../crates/cc-sim/scenes/fall.toml"),
    ),
    (
        "Two occupants",
        include_str!("../../../crates/cc-sim/scenes/two-occupants.toml"),
    ),
];

/// A feed the caregiver can select from the View menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scenario {
    /// The continuous walking demo.
    Demo,
    /// The file passed with `--pipeline`.
    Configured,
    /// One of the built-in example scenes, by index.
    Example(usize),
}

impl Scenario {
    /// The name shown in the menu and, while it runs, in the top bar.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Demo => "Walking demo",
            Self::Configured => "Configuration file",
            Self::Example(i) => EXAMPLES.get(i).map_or("Example", |e| e.0),
        }
    }
}

/// Why an example scene cannot run, shown on its greyed-out menu entry.
pub(crate) const DOES_NOT_FIT: &str =
    "This scene was written for config/space.example.toml and leaves the loaded room";

/// Whether every occupant in each example stays inside the grid for `space`,
/// from the floor to the top of their body. Poses between keyframes are
/// linear blends, so checking the keyframes covers the whole box.
fn examples_fitting(space: &SpaceConfig) -> Vec<bool> {
    let Ok(grid) = VoxelGrid::new(space) else {
        return vec![false; EXAMPLES.len()];
    };
    let inside = |x, y, z| grid.world_to_voxel([x, y, z]).is_ok();
    EXAMPLES
        .iter()
        .map(|(_, scene)| {
            Scene::from_toml(scene).is_ok_and(|scene| {
                scene
                    .occupants()
                    .iter()
                    .flat_map(|o| &o.keyframes)
                    .all(|k| {
                        inside(k.x_m, k.y_m, 0.0) && inside(k.x_m, k.y_m, k.height_m.next_down())
                    })
            })
        })
        .collect()
}

/// The running scenario and a switch requested by the interface.
#[derive(Resource, Clone)]
pub(crate) struct Scenarios {
    /// The scenario now running.
    pub(crate) current: Scenario,
    requested: Option<Scenario>,
    space: SpaceConfig,
    /// Whether each example scene stays inside `space`, by index.
    fits: Vec<bool>,
    /// The `--pipeline` file and the space given with it, if any.
    configured: Option<(PathBuf, Option<PathBuf>)>,
    /// Run example scenes through the real DSP, mapping and alert stages
    /// rather than replaying their scripted positions.
    pub(crate) estimated: bool,
    /// Where example scenes run through the real stages log their alerts.
    logs: PathBuf,
}

impl Scenarios {
    /// Every selectable scenario, in menu order.
    pub(crate) fn available(&self) -> impl Iterator<Item = Scenario> + use<> {
        let configured = self.configured.as_ref().map(|_| Scenario::Configured);
        [Scenario::Demo]
            .into_iter()
            .chain(configured)
            .chain((0..EXAMPLES.len()).map(Scenario::Example))
    }

    /// Whether `scenario` can run in the loaded room. Only an example scene
    /// written for another room cannot.
    pub(crate) fn fits(&self, scenario: Scenario) -> bool {
        match scenario {
            Scenario::Example(i) => self.fits.get(i).copied().unwrap_or(false),
            Scenario::Demo | Scenario::Configured => true,
        }
    }

    /// Choose estimated or scripted positions for the example scenes. A
    /// running example restarts in the new mode on the next update.
    pub(crate) fn set_estimated(&mut self, estimated: bool) {
        if self.estimated != estimated {
            self.estimated = estimated;
            if let Scenario::Example(_) = self.current {
                self.requested = Some(self.current);
            }
        }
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
            estimated: true,
            logs: pipeline_source::default_log_dir(),
            fits: examples_fitting(&space),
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
    reset::<LatestDiagnostics>(world);
    reset::<StageLatency>(world);
    reset::<pipeline_source::StageOverlay>(world);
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
        Scenario::Example(i) => {
            let (name, scene) = EXAMPLES.get(i).context("unknown example scene")?;
            ensure!(scenarios.fits(choice), "{name}: {DOES_NOT_FIT}");
            let launch = pipeline_source::example(
                scene,
                scenarios.space.clone(),
                scenarios.estimated,
                &scenarios.logs,
            )?;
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

#[cfg(test)]
mod tests {
    use std::{
        thread,
        time::{Duration, Instant},
    };

    use cc_pipeline::{FakeOptions, PipelineOutput};
    use cc_sim::{Scene, SimulatedSource};

    use super::*;
    use crate::bridge::LatestDiagnostics;
    use crate::bridge::{BridgePlugin, FeedName, ReplayStatus};
    use cc_pipeline::HeightSource;

    fn example_space() -> SpaceConfig {
        SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap()
    }

    /// Alert logs for examples run through the real stages, outside the repo.
    fn test_logs() -> PathBuf {
        std::env::temp_dir().join(format!("cc-viewer-scenario-{}", std::process::id()))
    }

    #[test]
    fn examples_that_leave_a_custom_room_are_refused() {
        assert!(examples_fitting(&example_space()).iter().all(|&fits| fits));
        let mut small = example_space();
        small.width = 1.0;
        small.depth = 1.0;
        small.validate().unwrap();
        let mut app = App::new();
        app.add_plugins((BridgePlugin, ScenarioPlugin::new(small, None)));
        app.world_mut().resource_mut::<Scenarios>().logs = test_logs();
        let walk = Scenario::Example(0);
        assert!(!app.world().resource::<Scenarios>().fits(walk));
        assert!(app.world().resource::<Scenarios>().fits(Scenario::Demo));
        app.world_mut().resource_mut::<Scenarios>().request(walk);
        app.update();
        assert!(matches!(
            &app.world().resource::<BridgeStats>().replay,
            ReplayStatus::Failed(reason) if reason.contains("leaves the loaded room")
        ));
    }

    #[test]
    fn every_example_scene_replays_in_the_default_space() {
        let plugins = include_str!("../../../config/viewer-walk.example.toml");
        let config = cc_pipeline::parse_pipeline_config(plugins).unwrap().0;
        for (name, scene) in EXAMPLES {
            let source = SimulatedSource::new(Scene::from_toml(scene).unwrap(), 30, 42).unwrap();
            let (pipeline, outputs) = cc_pipeline::spawn_ground_truth(
                &config,
                &FakeOptions::default(),
                source,
                &example_space(),
            )
            .unwrap();
            let frames = outputs
                .iter()
                .filter(|o| matches!(o, PipelineOutput::Frame { .. }))
                .count();
            pipeline.join().unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(frames > 0, "{name} produced no frames");
        }
    }

    fn wait_for_frame(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.world().resource::<BridgeStats>().frames == 0 {
            assert!(Instant::now() < deadline, "no frame arrived");
            app.update();
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn switching_replaces_the_feed_and_starts_a_new_session() {
        let space = example_space();
        let mut app = App::new();
        app.add_plugins((
            BridgePlugin,
            fake_source::FakeSourcePlugin::new(&space).unwrap(),
            ScenarioPlugin::new(space, None),
        ));
        app.world_mut().resource_mut::<Scenarios>().logs = test_logs();
        wait_for_frame(&mut app);
        assert_eq!(app.world().resource::<FeedName>().0, "Simulated feed");

        let fall = Scenario::Example(3);
        let menu: Vec<_> = app.world().resource::<Scenarios>().available().collect();
        assert!(menu.contains(&fall) && !menu.contains(&Scenario::Configured));
        app.world_mut().resource_mut::<Scenarios>().request(fall);
        app.update();
        assert_eq!(app.world().resource::<FeedName>().0, "Fall");
        assert_eq!(
            app.world().resource::<BridgeStats>().replay,
            ReplayStatus::Playing
        );
        wait_for_frame(&mut app);
        assert_eq!(app.world().resource::<Scenarios>().current, fall);
        let height = |app: &App| {
            app.world()
                .resource::<LatestDiagnostics>()
                .frame
                .height_source
        };
        assert_eq!(
            height(&app),
            HeightSource::Scripted,
            "examples start estimated"
        );
        let estimated = |app: &App| app.world().resource::<LatestDiagnostics>().frame.estimated;
        assert!(estimated(&app), "real stages");

        app.world_mut()
            .resource_mut::<Scenarios>()
            .set_estimated(false);
        app.update();
        wait_for_frame(&mut app);
        assert_eq!(app.world().resource::<FeedName>().0, "Fall");
        assert_eq!(height(&app), HeightSource::Mapped, "scripted replay");
        assert!(!estimated(&app), "scripted replay");

        app.world_mut()
            .resource_mut::<Scenarios>()
            .request(Scenario::Demo);
        app.update();
        let stats = app.world().resource::<BridgeStats>();
        assert_eq!(stats.replay, ReplayStatus::Inactive);
        assert_eq!(app.world().resource::<FeedName>().0, "Simulated feed");
        wait_for_frame(&mut app);
    }
}
