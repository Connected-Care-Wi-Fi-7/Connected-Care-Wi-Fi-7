//! Connected Care desktop viewer. See `docs/VIEWER.md` for the plugin layout.
#![forbid(unsafe_code)]
// No console window behind the app in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod bridge;
mod fake_source;
mod scene;
mod ui;

use std::{env, io, path::PathBuf};

use bevy::prelude::*;
use cc_mapping::SpaceConfig;

fn main() -> io::Result<()> {
    let path = env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("config/space.example.toml"), PathBuf::from);
    let space = SpaceConfig::load(&path).map_err(|error| {
        io::Error::other(format!(
            "could not load space config {}: {error}",
            path.display()
        ))
    })?;

    let fake_source = fake_source::FakeSourcePlugin::new(&space)
        .map_err(|error| io::Error::other(format!("could not build demo grid: {error}")))?;

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Connected Care".into(),
                name: Some("Connected Care".into()),
                resolution: (1120, 740).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins((
            bridge::BridgePlugin,
            fake_source,
            scene::ScenePlugin::new(space),
            ui::UiPlugin,
        ))
        .run();
    Ok(())
}
