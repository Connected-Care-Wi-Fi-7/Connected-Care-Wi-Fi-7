use std::{
    fs, io,
    path::{Path, PathBuf},
};

use cc_alerts::{AlertsConfig, AlertsConfigError};
use cc_core::{PluginConfig, PluginConfigError};
use cc_mapping::{SpaceConfig, SpaceConfigLoadError};
use cc_sim::{LayoutError, RadioLayout, Scene, SceneLoadError};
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
    /// The optional `[real_stages]` table, read beside `[ground_truth]`.
    #[serde(skip)]
    pub real_stages: Option<RealStagesConfig>,
}

/// Settings that run the real DSP, mapping and alert stages on the simulator.
///
/// Paths are relative to the pipeline config file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RealStagesConfig {
    /// Path to the `cc-sim` radio layout with one two-antenna receiver.
    pub layout: PathBuf,
    /// Path to the `cc-alerts` config with the retry policy and zones.
    pub alerts: PathBuf,
    /// Height in metres the mapper assumes for the reflector. Defaults to
    /// the receiver height.
    #[serde(default)]
    pub reflector_height_m: Option<f64>,
    /// File that every raised alert is appended to, relative to the pipeline
    /// config file. Defaults to `logs/alerts.jsonl`, so a config in `config/`
    /// writes to `config/logs/` when the field is left out.
    #[serde(default = "default_alert_log")]
    pub alert_log: PathBuf,
    /// File that alerts the sink never accepted are appended to, relative to
    /// the pipeline config file. Defaults to `logs/undelivered.jsonl`, next to
    /// the alert log's default.
    #[serde(default = "default_undelivered_log")]
    pub undelivered_log: PathBuf,
}

fn default_alert_log() -> PathBuf {
    PathBuf::from("logs/alerts.jsonl")
}

fn default_undelivered_log() -> PathBuf {
    PathBuf::from("logs/undelivered.jsonl")
}

/// Real-stage inputs loaded and resolved relative to the pipeline config file.
#[derive(Debug)]
pub struct RealStagesInputs {
    /// Validated radio layout.
    pub layout: RadioLayout,
    /// Validated alerts config.
    pub alerts: AlertsConfig,
    /// Assumed reflector height in metres, or `None` for the receiver height.
    pub reflector_height_m: Option<f64>,
    /// Resolved path of the alert log.
    pub alert_log: PathBuf,
    /// Resolved path of the undelivered-alert log.
    pub undelivered_log: PathBuf,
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
    /// Real-stage inputs, when the config has a `[real_stages]` table.
    pub real_stages: Option<RealStagesInputs>,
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
    /// The configured radio layout could not be loaded.
    #[error("could not load radio layout {path}")]
    Layout {
        /// Resolved layout path.
        path: PathBuf,
        /// Layout loading error.
        #[source]
        source: LayoutError,
    },
    /// The configured alerts config could not be loaded.
    #[error("could not load alerts config {path}")]
    Alerts {
        /// Resolved alerts config path.
        path: PathBuf,
        /// Alerts config loading error.
        #[source]
        source: AlertsConfigError,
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
    let real_stages = settings
        .real_stages
        .map(|real| load_real_stages(directory, real))
        .transpose()?;
    Ok((
        plugins,
        Some(GroundTruthInputs {
            scene,
            space,
            frame_rate_hz: settings.frame_rate_hz,
            seed: settings.seed,
            real_stages,
        }),
    ))
}

fn load_real_stages(
    directory: &Path,
    real: RealStagesConfig,
) -> Result<RealStagesInputs, PipelineConfigLoadError> {
    let layout_path = directory.join(real.layout);
    let alerts_path = directory.join(real.alerts);
    let layout =
        RadioLayout::load(&layout_path).map_err(|source| PipelineConfigLoadError::Layout {
            path: layout_path,
            source,
        })?;
    let alerts =
        AlertsConfig::load(&alerts_path).map_err(|source| PipelineConfigLoadError::Alerts {
            path: alerts_path,
            source,
        })?;
    Ok(RealStagesInputs {
        layout,
        alerts,
        reflector_height_m: real.reflector_height_m,
        alert_log: directory.join(real.alert_log),
        undelivered_log: directory.join(real.undelivered_log),
    })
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
    /// The real-stage settings could not be read.
    #[error("invalid [real_stages] settings: {0}")]
    RealStages(String),
    /// A `[real_stages]` table was given without `[ground_truth]`.
    #[error("[real_stages] needs a [ground_truth] table for its scene and space")]
    RealStagesWithoutGroundTruth,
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
    let real_stages = table.remove("real_stages");
    let Some(settings) = table.remove("ground_truth") else {
        if real_stages.is_some() {
            return Err(PipelineConfigError::RealStagesWithoutGroundTruth);
        }
        return PluginConfig::from_toml(contents)
            .map(|config| (config, None))
            .map_err(|error| PipelineConfigError::Plugins(error.to_string()));
    };
    let mut ground_truth: GroundTruthConfig =
        settings.try_into().map_err(|error: toml::de::Error| {
            PipelineConfigError::GroundTruth(error.message().to_owned())
        })?;
    ground_truth.real_stages = real_stages
        .map(|real| {
            real.try_into().map_err(|error: toml::de::Error| {
                PipelineConfigError::RealStages(error.message().to_owned())
            })
        })
        .transpose()?;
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
    fn loads_real_stage_inputs_relative_to_the_pipeline_config() {
        let path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/demo.example.toml"
        ));
        let (_, inputs) = load_pipeline_config(path).unwrap();
        let inputs = inputs.unwrap();
        assert_eq!(inputs.frame_rate_hz, 200);
        let real = inputs.real_stages.unwrap();
        assert_eq!(real.layout.antenna_positions().count(), 1);
        assert_eq!(real.alerts.zones.len(), 2);
        assert_eq!(real.reflector_height_m, None);
        let directory = path.parent().unwrap();
        assert_eq!(real.alert_log, directory.join("../logs/alerts.jsonl"));
        assert_eq!(
            real.undelivered_log,
            directory.join("../logs/undelivered.jsonl")
        );
    }

    const REAL_STAGES: &str =
        "\n[real_stages]\nlayout = \"radios.toml\"\nalerts = \"alerts.toml\"\n";

    #[test]
    fn real_stages_take_default_log_paths() {
        let config = format!(
            "{}{REAL_STAGES}",
            include_str!("../../../config/ground-truth.example.toml")
        );
        let (_, ground_truth) = parse_pipeline_config(&config).unwrap();
        let real = ground_truth.unwrap().real_stages.unwrap();
        assert_eq!(real.layout, Path::new("radios.toml"));
        assert_eq!(real.alert_log, Path::new("logs/alerts.jsonl"));
        assert_eq!(real.undelivered_log, Path::new("logs/undelivered.jsonl"));
        assert_eq!(real.reflector_height_m, None);
    }

    #[test]
    fn real_stages_need_ground_truth() {
        let config = format!(
            "{}{REAL_STAGES}",
            include_str!("../../../config/plugins.example.toml")
        );
        let error = parse_pipeline_config(&config).unwrap_err();
        assert!(
            matches!(error, PipelineConfigError::RealStagesWithoutGroundTruth),
            "{error}"
        );
    }

    #[test]
    fn real_stages_reject_unknown_keys() {
        let config = format!(
            "{}{REAL_STAGES}speed = 2\n",
            include_str!("../../../config/ground-truth.example.toml")
        );
        let error = parse_pipeline_config(&config).unwrap_err().to_string();
        assert!(
            error.contains("[real_stages]") && error.contains("speed"),
            "{error}"
        );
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
