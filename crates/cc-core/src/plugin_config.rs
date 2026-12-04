use std::{fs, io, path::Path};

use serde::Deserialize;
use thiserror::Error;

/// Named implementation of the CSI source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsiSourceSelection {
    /// Selects the in-memory source for testing.
    Fake,
}

/// Named implementation of the fall classifier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FallClassifierSelection {
    /// Selects the in-memory classifier for testing.
    Fake,
    /// Selects the temporary stub threshold classifier with its tunable settings.
    ///
    /// The stub stands in until the external collaborator's model is integrated
    /// (FR-03, edge-based fall detection classifier).
    Threshold(ThresholdFallSettings),
}

/// Tunable settings for the stub threshold fall classifier, read from the
/// optional `[threshold_fall]` table of the plug-in config.
///
/// A fall is reported when a track's height drops by at least `min_drop_m`
/// within `window_ms`. Missing keys take the values from [`Default`].
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThresholdFallSettings {
    /// Smallest height drop, in metres, that counts as a fall.
    pub min_drop_m: f64,
    /// Time window, in milliseconds, in which the drop must happen.
    pub window_ms: u64,
    /// Time, in milliseconds, after a fall during which the same track cannot
    /// raise another fall.
    pub cooldown_ms: u64,
}

impl Default for ThresholdFallSettings {
    /// A 0.8 m drop within 500 ms, then a 2 s cooldown. This separates the
    /// simulator's `fall.toml` (1.5 m in 250 ms) from `sit.toml` (0.75 m in 1 s).
    fn default() -> Self {
        Self {
            min_drop_m: 0.8,
            window_ms: 500,
            cooldown_ms: 2000,
        }
    }
}

impl ThresholdFallSettings {
    /// Checks that the settings describe a usable rule.
    ///
    /// # Errors
    ///
    /// Returns an error if `min_drop_m` is not finite and positive or
    /// `window_ms` is zero.
    pub fn validate(&self) -> Result<(), ThresholdFallSettingsError> {
        if !self.min_drop_m.is_finite() || self.min_drop_m <= 0.0 {
            return Err(ThresholdFallSettingsError::MinDrop(self.min_drop_m));
        }
        if self.window_ms == 0 {
            return Err(ThresholdFallSettingsError::ZeroWindow);
        }
        Ok(())
    }
}

/// An invalid setting for the stub threshold fall classifier.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum ThresholdFallSettingsError {
    /// The minimum drop is not a finite, positive number of metres.
    #[error("threshold_fall.min_drop_m must be finite and positive, got {0}")]
    MinDrop(f64),
    /// The time window is zero.
    #[error("threshold_fall.window_ms must be greater than zero")]
    ZeroWindow,
}

/// Named implementation of the auxiliary sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuxSensorSelection {
    /// Selects the in-memory sensor for testing.
    Fake,
}

/// Named implementation of the alert sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertSinkSelection {
    /// Selects the in-memory sink for testing.
    Fake,
}

/// Validated plug-in selections for the caller to resolve into implementations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PluginConfig {
    /// CSI source selection.
    pub csi_source: CsiSourceSelection,
    /// Fall classifier selection.
    pub fall_classifier: FallClassifierSelection,
    /// Auxiliary sensor selection.
    pub aux_sensor: AuxSensorSelection,
    /// Alert sink selection.
    pub alert_sink: AlertSinkSelection,
}

/// An error loading or validating a local plug-in configuration.
#[derive(Debug, Error)]
pub enum PluginConfigError {
    /// The local file could not be read as UTF-8.
    #[error("failed to read plug-in config: {0}")]
    Read(#[source] io::Error),
    /// The TOML syntax or structure is invalid.
    #[error("invalid plug-in config TOML: {0}")]
    Parse(#[from] toml::de::Error),
    /// A field names an unsupported implementation.
    #[error("unknown implementation {name:?} for plug-in config field {field:?}")]
    UnknownImplementation {
        /// Name of the field holding the rejected value.
        field: &'static str,
        /// Implementation name supplied in the file.
        name: String,
    },
    /// The `[threshold_fall]` table holds an invalid setting.
    #[error("invalid plug-in config: {0}")]
    ThresholdFall(#[from] ThresholdFallSettingsError),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginNames {
    csi_source: String,
    fall_classifier: String,
    aux_sensor: String,
    alert_sink: String,
    #[serde(default)]
    threshold_fall: Option<ThresholdFallSettings>,
}

impl PluginConfig {
    /// Loads plug-in selections from a local TOML file.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read, its TOML is invalid, or an
    /// implementation name is unsupported.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, PluginConfigError> {
        let contents = fs::read_to_string(path).map_err(PluginConfigError::Read)?;
        Self::from_toml(&contents)
    }

    /// Parses TOML with four required top-level plug-in names and an optional
    /// `[threshold_fall]` table.
    ///
    /// The table is validated even when another classifier is selected, so a
    /// typo is caught before the selection is switched.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed TOML, missing or unexpected fields,
    /// unsupported implementation names or invalid threshold settings.
    pub fn from_toml(contents: &str) -> Result<Self, PluginConfigError> {
        let names: PluginNames = toml::from_str(contents)?;
        let threshold = names.threshold_fall.unwrap_or_default();
        threshold.validate()?;

        Ok(Self {
            csi_source: select("csi_source", names.csi_source, CsiSourceSelection::Fake)?,
            fall_classifier: match names.fall_classifier.as_str() {
                "threshold" => FallClassifierSelection::Threshold(threshold),
                _ => select(
                    "fall_classifier",
                    names.fall_classifier,
                    FallClassifierSelection::Fake,
                )?,
            },
            aux_sensor: select("aux_sensor", names.aux_sensor, AuxSensorSelection::Fake)?,
            alert_sink: select("alert_sink", names.alert_sink, AlertSinkSelection::Fake)?,
        })
    }
}

fn select<T>(field: &'static str, name: String, fake: T) -> Result<T, PluginConfigError> {
    match name.as_str() {
        "fake" => Ok(fake),
        _ => Err(PluginConfigError::UnknownImplementation { field, name }),
    }
}
