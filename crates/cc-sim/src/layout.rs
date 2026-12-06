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
    Invalid(String),
}

impl RadioLayout {
    /// Router position in metres.
    pub fn router(&self) -> [f64; 3] {
        self.0.router
    }
    /// Receiver IDs and positions in declaration order.
    pub fn receivers(&self) -> impl Iterator<Item = (&str, [f64; 3])> {
        self.0.receivers.iter().map(|r| (r.id.as_str(), r.position))
    }
    /// Whether to add receiver noise.
    pub fn noise_enabled(&self) -> bool {
        self.0.noise_enabled
    }
    /// Whether path length attenuates amplitude.
    pub fn distance_attenuation_enabled(&self) -> bool {
        self.0.distance_attenuation_enabled
    }

    /// Loads a local TOML layout.
    ///
    /// # Errors
    /// Returns an error if the file cannot be read or its contents cannot be parsed or validated.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LayoutError> {
        Self::from_toml(&fs::read_to_string(path)?)
    }

    /// Parses and validates a TOML layout.
    ///
    /// # Errors
    /// Returns an error for malformed TOML or invalid receiver identities or geometry.
    pub fn from_toml(text: &str) -> Result<Self, LayoutError> {
        let file: LayoutFile = toml::from_str(text)?;
        if file.receivers.is_empty() {
            return Err(LayoutError::Invalid(
                "at least one receiver is required".into(),
            ));
        }
        let mut ids = HashSet::new();
        if !file.router.iter().all(|x| x.is_finite()) {
            return Err(LayoutError::Invalid(
                "router coordinates must be finite".into(),
            ));
        }
        if file.router[2] < 0. {
            return Err(LayoutError::Invalid("router is below floor level".into()));
        }
        for (index, receiver) in file.receivers.iter().enumerate() {
            let id = &receiver.id;
            if id.trim().is_empty() {
                return Err(LayoutError::Invalid(format!(
                    "receiver {} has an empty ID",
                    index + 1
                )));
            }
            if !ids.insert(id.trim()) {
                return Err(LayoutError::Invalid(format!(
                    "duplicate receiver ID {id:?}"
                )));
            }
            if receiver.position[2] < 0. {
                return Err(LayoutError::Invalid(format!(
                    "receiver {id:?} is below floor level"
                )));
            }
            if receiver.position == file.router {
                return Err(LayoutError::Invalid(format!(
                    "receiver {id:?} coincides with router"
                )));
            }
            if !receiver.position.iter().all(|x| x.is_finite()) {
                return Err(LayoutError::Invalid(format!(
                    "receiver {id:?} coordinates must be finite"
                )));
            }
        }
        Ok(Self(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = "router=[0,0,1]\n[[receivers]]\nid='desk'\nposition=[2,0,1]";

    #[test]
    fn validates_receiver_identity_and_geometry() {
        assert!(
            RadioLayout::from_toml(&VALID.replace("[2,0,1]", "[nan,0,1]"))
                .unwrap_err()
                .to_string()
                .contains("desk")
        );
        for invalid in [
            VALID.replace("[0,0,1]", "[0,0,-1]"),
            VALID.replace("[2,0,1]", "[2,0,-1]"),
            VALID.replace("[2,0,1]", "[0,0,1]"),
            format!("{VALID}\n[[receivers]]\nid='desk '\nposition=[2,2,1]"),
            VALID.replace("router", "unknown"),
            VALID.replace("'desk'", "''"),
            VALID.replace("[2,0,1]", "[nan,0,1]"),
            VALID.replace("[2,0,1]", "[2,0]"),
            format!("{VALID}\n[[receivers]]\nid='desk'\nposition=[1,2,3]"),
            "router=[0,0,1]\nreceivers=[]".into(),
        ] {
            assert!(RadioLayout::from_toml(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn switches_default_on_and_are_independent() {
        let default = RadioLayout::from_toml(VALID).unwrap();
        assert_eq!(default.router(), [0., 0., 1.]);
        assert_eq!(
            default.receivers().collect::<Vec<_>>(),
            [("desk", [2., 0., 1.])]
        );
        assert!(default.noise_enabled() && default.distance_attenuation_enabled());
        for noise in [true, false] {
            for attenuation in [true, false] {
                let text = format!(
                    "noise_enabled={noise}\ndistance_attenuation_enabled={attenuation}\n{VALID}"
                );
                let layout = RadioLayout::from_toml(&text).unwrap().0;
                assert_eq!(
                    (layout.noise_enabled, layout.distance_attenuation_enabled),
                    (noise, attenuation)
                );
            }
        }
    }
}
