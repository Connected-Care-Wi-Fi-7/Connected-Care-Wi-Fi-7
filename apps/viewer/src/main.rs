//! Connected Care desktop viewer. See `docs/VIEWER.md` for the plugin layout.
#![forbid(unsafe_code)]
// No console window behind the app in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alarms;
mod alert_log;
mod bridge;
mod dashboard_sink;
mod fake_source;
mod pipeline_source;
mod scenario;
mod scene;
mod telemetry;
mod theme;
mod ui;

use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};

use bevy::{
    prelude::{App, DefaultPlugins, PluginGroup, Window, WindowPlugin},
    window::WindowResizeConstraints,
    winit::{UpdateMode, WinitSettings},
};
use cc_mapping::SpaceConfig;

/// Space config the viewer loads when none is given on the command line.
const DEFAULT_SPACE: &str = "config/space.example.toml";

/// Built-in copy of the default space config. An app started by
/// double-clicking runs in a folder without `config/` (`/` on macOS), so the
/// viewer falls back to this copy.
const BUILT_IN_SPACE: &str = include_str!("../../../config/space.example.toml");

/// Loads the space config from `explicit` when given. Otherwise loads
/// `default` if it exists, or the built-in copy if it does not.
fn load_space(explicit: Option<&Path>, default: &Path) -> Result<SpaceConfig> {
    let path = match explicit {
        Some(path) => path,
        None if default.is_file() => default,
        None => {
            return SpaceConfig::from_toml(BUILT_IN_SPACE)
                .context("could not load the built-in space config");
        }
    };
    SpaceConfig::load(path)
        .with_context(|| format!("could not load space config {}", path.display()))
}

#[derive(Default)]
struct ViewerArgs {
    space: Option<PathBuf>,
    pipeline: Option<PathBuf>,
    layout: Option<PathBuf>,
}

impl ViewerArgs {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let mut options = Self::default();
        while let Some(arg) = args.next() {
            // `--ground-truth` is the name #96 used for the same option.
            let slot = if arg == "--pipeline" || arg == "--ground-truth" {
                &mut options.pipeline
            } else if arg == "--layout" {
                &mut options.layout
            } else if !arg.to_string_lossy().starts_with('-') && options.space.is_none() {
                options.space = Some(arg.into());
                continue;
            } else {
                bail!(
                    "usage: cc-viewer [space.toml] [--pipeline plugins.toml] [--layout radios.toml]"
                )
            };
            ensure!(slot.is_none(), "duplicate option {arg:?}");
            let value = args
                .next()
                .filter(|v| !v.to_string_lossy().starts_with("--"))
                .with_context(|| format!("missing path after {arg:?}"))?;
            *slot = Some(value.into());
        }
        Ok(options)
    }
}

fn main() -> Result<()> {
    let args = ViewerArgs::parse(env::args_os().skip(1))?;
    let mut app = App::new();
    let (space, configured) = if let Some(path) = args.pipeline {
        let space = pipeline_source::configure(&mut app, &path, args.space.as_deref())?;
        (space, Some((path, args.space)))
    } else {
        let space = load_space(args.space.as_deref(), Path::new(DEFAULT_SPACE))?;
        app.add_plugins(
            fake_source::FakeSourcePlugin::new(&space).context("could not build demo grid")?,
        );
        (space, None)
    };
    app.add_plugins(scenario::ScenarioPlugin::new(space.clone(), configured));
    let mut scene = scene::ScenePlugin::new(space);
    if let Some(path) = args.layout {
        let layout = cc_sim::RadioLayout::load(&path)
            .with_context(|| format!("could not load radio layout {}", path.display()))?;
        scene = scene.with_layout(&layout)?;
    }
    app
        // React to input immediately. Between events, leave enough time for
        // animation and for display confirmations within the sink's deadline.
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::reactive_low_power(Duration::from_secs_f64(1.0 / 60.0)),
            unfocused_mode: UpdateMode::reactive_low_power(Duration::from_secs_f64(1.0 / 30.0)),
        })
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Connected Care".into(),
                name: Some("Connected Care".into()),
                resolution: (1280, 760).into(),
                resize_constraints: WindowResizeConstraints {
                    min_width: 640.0,
                    min_height: 480.0,
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        }))
        .add_plugins((
            theme::ThemePlugin::new(PathBuf::from(theme::DEFAULT_PATH)),
            bridge::BridgePlugin,
            alert_log::AlertLogPlugin,
            scene,
            telemetry::TelemetryPlugin,
            ui::UiPlugin,
        ))
        .run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_keeps_the_demo_and_accepts_one_configured_pipeline() {
        let parse = |args: &[&str]| ViewerArgs::parse(args.iter().map(std::ffi::OsString::from));
        let demo = parse(&[]).unwrap();
        assert!(demo.pipeline.is_none());
        assert_eq!(
            parse(&["my space.toml"]).unwrap().space.unwrap(),
            PathBuf::from("my space.toml")
        );
        let configured = parse(&["--pipeline", "plugins.toml", "--layout", "radios.toml"]).unwrap();
        assert_eq!(configured.pipeline.unwrap(), PathBuf::from("plugins.toml"));
        assert_eq!(configured.layout.unwrap(), PathBuf::from("radios.toml"));
        let replay = parse(&["--ground-truth", "config/viewer-walk.example.toml"]).unwrap();
        assert_eq!(
            replay.pipeline.unwrap(),
            PathBuf::from("config/viewer-walk.example.toml")
        );
        for invalid in [
            &["--pipeline"][..],
            &["--layout"],
            &["--unknown"],
            &["a", "b"],
            &["--pipeline", "a", "--pipeline", "b"],
            &["--pipeline", "a", "--ground-truth", "b"],
        ] {
            assert!(parse(invalid).is_err());
        }
    }

    #[test]
    fn space_falls_back_to_the_built_in_copy_only_without_a_path() {
        let missing = Path::new("no-such-dir/space.toml");
        let repo_copy =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/space.example.toml");
        // SpaceConfig has no PartialEq, so compare the debug output.
        let show = |space: SpaceConfig| format!("{space:?}");
        let built_in = show(SpaceConfig::from_toml(BUILT_IN_SPACE).unwrap());
        assert_eq!(show(load_space(None, missing).unwrap()), built_in);
        assert_eq!(show(load_space(None, &repo_copy).unwrap()), built_in);
        assert_eq!(
            show(load_space(Some(&repo_copy), missing).unwrap()),
            built_in
        );
        let error = load_space(Some(missing), &repo_copy).unwrap_err();
        assert!(format!("{error:#}").contains("no-such-dir/space.toml"));
    }
}
