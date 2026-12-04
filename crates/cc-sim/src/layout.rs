use serde::Deserialize;
use std::{collections::HashSet, fs, io, path::Path};
use thiserror::Error;

/// Local transmitter and receiver geometry in metres.
#[derive(Debug)]
pub struct RadioLayout(pub(crate) LayoutFile);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayoutFile {
    pub router: [f64; 3],
    pub receivers: Vec<Receiver>,
    #[serde(default = "enabled")]
    pub noise_enabled: bool,
    #[serde(default = "enabled")]
    pub distance_attenuation_enabled: bool,
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receiver {
    pub id: String,
    pub position: [f64; 3],
}

/// Failure to read or validate a radio layout.
#[derive(Debug, Error)]
pub enum LayoutError {
    /// File access failed.
    #[error("failed to read radio layout: {0}")]
    Read(#[from] io::Error),
    /// TOML structure was invalid.
    #[error("invalid radio layout: {0}")]
    Parse(#[from] toml::de::Error),
    /// Layout violates a geometry or identity constraint.
    #[error("{0}")]
    Invalid(&'static str),
}

impl RadioLayout {
    /// Loads a local TOML layout.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LayoutError> {
        Self::from_toml(&fs::read_to_string(path)?)
    }

    /// Parses and validates a TOML layout.
    pub fn from_toml(text: &str) -> Result<Self, LayoutError> {
        let file: LayoutFile = toml::from_str(text)?;
        if file.receivers.is_empty() {
            return Err(LayoutError::Invalid("at least one receiver is required"));
        }
        let mut ids = HashSet::new();
        for receiver in &file.receivers {
            if receiver.id.trim().is_empty() || !ids.insert(&receiver.id) {
                return Err(LayoutError::Invalid(
                    "receiver IDs must be non-empty and unique",
                ));
            }
        }
        if std::iter::once(&file.router)
            .chain(file.receivers.iter().map(|r| &r.position))
            .flatten()
            .any(|x| !x.is_finite())
        {
            return Err(LayoutError::Invalid("radio coordinates must be finite"));
        }
        Ok(Self(file))
    }
}
