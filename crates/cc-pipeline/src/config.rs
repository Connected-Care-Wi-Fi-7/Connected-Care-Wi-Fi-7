use std::{
    fs, io,
    path::{Path, PathBuf},
};

use cc_core::{PluginConfig, PluginConfigError};
use cc_mapping::{SpaceConfig, SpaceConfigLoadError};
use cc_sim::{Scene, SceneLoadError};
use serde::Deserialize;
use thiserror::Error;

/// Settings for scripted occupancy and its paired simulator source.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundTruthConfig {
    /// Path to the simulator scene TOML, relative to the pipeline config file.
    pub scene: PathBuf,
    /// Path to the mapped space TOML, relative to the pipeline config file.
    pub space: PathBuf,
    /// Simulated captures per second, in hertz.
    pub frame_rate_hz: u64,
    /// Seed for reproducible simulated CSI noise.
    pub seed: u64,
}

/// Scripted replay inputs resolved relative to the pipeline config file.
pub struct GroundTruthInputs {
    /// Validated simulator scene.
    pub scene: Scene,
    /// Validated mapped space.
    pub space: SpaceConfig,
    /// Simulated captures per second, in hertz.
    pub frame_rate_hz: u64,
    /// Seed for reproducible simulated CSI noise.
    pub seed: u64,
}

/// A failure loading a pipeline config or one of its replay inputs.
#[derive(Debug, Error)]
pub enum PipelineConfigLoadError {
    /// The pipeline config could not be read.
    #[error("could not read pipeline config {path}")]
    Read {
        /// Pipeline config path.
        path: PathBuf,
        /// File access error.
        #[source]
        source: io::Error,
    },
    /// The pipeline config could not be parsed or validated.
    #[error("invalid pipeline config {path}")]
    Config {
        /// Pipeline config path.
        path: PathBuf,
        /// Config parsing or validation error.
        #[source]
        source: PipelineConfigError,
    },
    /// The configured simulator scene could not be loaded.
    #[error("could not load scene {path}")]
    Scene {
        /// Resolved scene path.
        path: PathBuf,
        /// Scene loading error.
        #[source]
        source: SceneLoadError,
    },
    /// The configured mapped space could not be loaded.
    #[error("could not load space {path}")]
    Space {
        /// Resolved space path.
        path: PathBuf,
        /// Space loading error.
        #[source]
        source: SpaceConfigLoadError,
    },
}

/// Loads plug-in settings and, when configured, the scene and space for replay.
///
/// # Errors
/// Returns an error if the config or a referenced file cannot be read or validated.
pub fn load_pipeline_config(
    path: &Path,
) -> Result<(PluginConfig, Option<GroundTruthInputs>), PipelineConfigLoadError> {
    let contents = fs::read_to_string(path).map_err(|source| PipelineConfigLoadError::Read {
        path: path.to_owned(),
        source,
    })?;
    let (plugins, settings) =
        parse_pipeline_config(&contents).map_err(|source| PipelineConfigLoadError::Config {
            path: path.to_owned(),
            source,
        })?;
    let Some(settings) = settings else {
        return Ok((plugins, None));
    };
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let scene_path = directory.join(settings.scene);
    let space_path = directory.join(settings.space);
    let scene = Scene::load(&scene_path).map_err(|source| PipelineConfigLoadError::Scene {
        path: scene_path,
        source,
    })?;
    let space =
        SpaceConfig::load(&space_path).map_err(|source| PipelineConfigLoadError::Space {
            path: space_path,
            source,
        })?;
    Ok((
        plugins,
        Some(GroundTruthInputs {
            scene,
            space,
            frame_rate_hz: settings.frame_rate_hz,
            seed: settings.seed,
        }),
    ))
}

/// An invalid pipeline config.
#[derive(Debug, Error)]
pub enum PipelineConfigError {
    /// The original TOML could not be parsed.
    #[error(transparent)]
    Parse(#[from] toml::de::Error),
    /// The ground-truth settings could not be read.
    #[error("invalid [ground_truth] settings: {0}")]
    GroundTruth(String),
    /// The plug-in settings could not be read.
    #[error("invalid plug-in settings: {0}")]
    Plugins(String),
    /// The extracted plug-in settings could not be serialised.
    #[error(transparent)]
    Serialise(#[from] toml::ser::Error),
}

/// Parses plug-in settings and the optional scripted occupancy settings.
///
/// # Errors
/// Returns an error when the TOML or the settings are invalid.
pub fn parse_pipeline_config(
    contents: &str,
) -> Result<(PluginConfig, Option<GroundTruthConfig>), PipelineConfigError> {
    let mut table: toml::Table = toml::from_str(contents)?;
    let Some(settings) = table.remove("ground_truth") else {
        return PluginConfig::from_toml(contents)
            .map(|config| (config, None))
            .map_err(|error| PipelineConfigError::Plugins(error.to_string()));
    };
    let ground_truth = settings.try_into().map_err(|error: toml::de::Error| {
        PipelineConfigError::GroundTruth(error.message().to_owned())
    })?;
    let plugin_toml = toml::to_string(&table)?;
    let plugs = PluginConfig::from_toml(&plugin_toml).map_err(|error| {
        // The extracted table has different line numbers from the input.
        let message = match error {
            PluginConfigError::Parse(error) => {
                let field = error.span().and_then(|span| {
                    let before = plugin_toml.get(..span.start)?;
                    before
                        .lines()
                        .last()?
                        .split_once('=')
                        .map(|(key, _)| key.trim())
                });
                match field {
                    Some(key) => format!("{key}: {}", error.message()),
                    None => error.message().to_owned(),
                }
            }
            error => error.to_string(),
        };
        PipelineConfigError::Plugins(message)
    })?;
    Ok((plugs, Some(ground_truth)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_replay_inputs_relative_to_the_pipeline_config() {
        let path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/ground-truth.example.toml"
        ));
        let (_, inputs) = load_pipeline_config(path).unwrap();
        let inputs = inputs.unwrap();
        assert_eq!(inputs.scene.duration_ns(), 4_000_000_000);
        assert_eq!(inputs.space.width, 5.0);
        assert_eq!(inputs.frame_rate_hz, 30);
    }

    #[test]
    fn reports_the_plugin_field_without_a_synthetic_line_number() {
        let config = include_str!("../../../config/ground-truth.example.toml")
            .replace("alert_sink = \"fake\"", "alert_sink = 3");
        let error = parse_pipeline_config(&config).unwrap_err().to_string();
        assert!(error.contains("alert_sink"), "{error}");
        assert!(!error.contains("line "), "{error}");
    }
}
