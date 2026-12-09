use std::path::PathBuf;

use cc_core::{PluginConfig, PluginConfigError};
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
    fn reports_the_plugin_field_without_a_synthetic_line_number() {
        let config = include_str!("../../../config/ground-truth.example.toml")
            .replace("alert_sink = \"fake\"", "alert_sink = 3");
        let error = parse_pipeline_config(&config).unwrap_err().to_string();
        assert!(error.contains("alert_sink"), "{error}");
        assert!(!error.contains("line "), "{error}");
    }
}
