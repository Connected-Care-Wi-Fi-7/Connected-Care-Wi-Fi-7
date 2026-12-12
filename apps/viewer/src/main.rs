//! Connected Care desktop viewer. See `docs/VIEWER.md` for the plugin layout.
#![forbid(unsafe_code)]
// No console window behind the app in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alert_log;
mod bridge;
mod dashboard_sink;
mod fake_source;
mod ground_truth;
mod scene;
mod telemetry;
mod track_trails;
mod ui;

use std::{env, ffi::OsStr, path::PathBuf};

use anyhow::{Context, Result, ensure};

use bevy::prelude::{App, DefaultPlugins, PluginGroup, Window, WindowPlugin};
use cc_mapping::SpaceConfig;

fn main() -> Result<()> {
    const USAGE: &str = "usage: cc-viewer [space.toml | --ground-truth pipeline.toml]";
    let mut args = env::args_os().skip(1);
    let first = args.next();
    let replay = first.as_deref() == Some(OsStr::new("--ground-truth"));
    let path = if replay {
        PathBuf::from(args.next().context(USAGE)?)
    } else {
        first.map_or_else(|| PathBuf::from("config/space.example.toml"), PathBuf::from)
    };
    ensure!(args.next().is_none(), "{USAGE}");

    let (space, ground_truth) = if replay {
        let (space, feed) = ground_truth::GroundTruthFeed::open(&path)?;
        (space, Some(feed))
    } else {
        let space = SpaceConfig::load(&path)
            .with_context(|| format!("could not load space config {}", path.display()))?;
        (space, None)
    };

    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Connected Care".into(),
            name: Some("Connected Care".into()),
            resolution: (1120, 740).into(),
            ..Default::default()
        }),
        ..Default::default()
    }))
    .add_plugins((
        bridge::BridgePlugin,
        alert_log::AlertLogPlugin,
        telemetry::TelemetryPlugin,
        ui::UiPlugin,
    ));
    if let Some(feed) = ground_truth {
        app.insert_non_send(feed);
    } else {
        let fake_source =
            fake_source::FakeSourcePlugin::new(&space).context("could not build demo grid")?;
        app.add_plugins(fake_source);
    }
    app.add_plugins(scene::ScenePlugin::new(space)).run();
    Ok(())
}
