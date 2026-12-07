//! Connected Care desktop viewer. See `docs/VIEWER.md` for the plugin layout.
#![forbid(unsafe_code)]
// No console window behind the app in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alert_log;
mod alarms;
mod bridge;
mod dashboard_sink;
mod fake_source;
mod scene;
mod telemetry;
mod theme;
mod ui;

use std::{env, path::PathBuf};

use anyhow::{Context, Result};

use bevy::prelude::{App, DefaultPlugins, PluginGroup, Window, WindowPlugin};
use cc_mapping::SpaceConfig;

fn main() -> Result<()> {
    let path = env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("config/space.example.toml"), PathBuf::from);
    let space = SpaceConfig::load(&path)
        .with_context(|| format!("could not load space config {}", path.display()))?;

    let fake_source =
        fake_source::FakeSourcePlugin::new(&space).context("could not build demo grid")?;

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Connected Care".into(),
                name: Some("Connected Care".into()),
                resolution: (1120, 740).into(),
                ..Default::default()
            }),
            ..Default::default()
        }))
        .add_plugins((
            theme::ThemePlugin::new(PathBuf::from(theme::DEFAULT_PATH)),
            bridge::BridgePlugin,
            alert_log::AlertLogPlugin,
            alarms::AlarmsPlugin,
            fake_source,
            scene::ScenePlugin::new(space),
            telemetry::TelemetryPlugin,
            ui::UiPlugin,
        ))
        .run();
    Ok(())
}
