use serde::Deserialize;
use std::{collections::HashSet, fs, io, path::Path};
use thiserror::Error;

use crate::{Channel, Sampling};

const HZ_PER_MHZ: u64 = 1_000_000;

/// Local transmitter and receiver geometry in metres, plus the simulated channel.
#[derive(Debug)]
pub struct RadioLayout {
    pub(crate) file: LayoutFile,
    channel: Channel,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayoutFile {
    pub router: [f64; 3],
    pub receivers: Vec<Receiver>,
    #[serde(default = "enabled")]
    pub noise_enabled: bool,
    #[serde(default = "enabled")]
    pub distance_attenuation_enabled: bool,
    #[serde(default)]
    pub channel: ChannelFile,
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct ChannelFile {
    bandwidth_mhz: u32,
    center_frequency_mhz: u64,
    sampling: SamplingName,
    tone_step: Option<u32>,
}

impl Default for ChannelFile {
    fn default() -> Self {
        let channel = Channel::default();
        Self {
            bandwidth_mhz: channel.bandwidth_hz() / 1_000_000,
            center_frequency_mhz: channel.center_frequency_hz() / HZ_PER_MHZ,
            sampling: SamplingName::Legacy,
            tone_step: None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SamplingName {
    #[default]
    Legacy,
    Uniform,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AntennaFile {
    count: u8,
    spacing_m: Option<f64>,
    orientation_deg: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receiver {
    pub id: String,
    pub position: [f64; 3],
    #[serde(default)]
    pub antennas: Option<AntennaFile>,
}

impl Receiver {
    /// Antenna positions in receive chain order; the first is `position`.
    pub(crate) fn antenna_positions(&self) -> Vec<[f64; 3]> {
        let mut positions = vec![self.position];
        if let Some(AntennaFile {
            count: 2,
            spacing_m: Some(spacing),
            orientation_deg: Some(orientation),
        }) = self.antennas
        {
            let (sin, cos) = orientation.to_radians().sin_cos();
            let [x, y, z] = self.position;
            positions.push([x + spacing * cos, y + spacing * sin, z]);
        }
        positions
    }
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
        self.file.router
    }
    /// Receiver IDs and reference antenna positions in declaration order.
    pub fn receivers(&self) -> impl Iterator<Item = (&str, [f64; 3])> {
        self.file
            .receivers
            .iter()
            .map(|r| (r.id.as_str(), r.position))
    }
    /// Receiver IDs and every antenna position in receive chain order, in declaration order.
    ///
    /// Chain 0 is the receiver's `position`, the reference receiver of ADR 0006.
    pub fn antenna_positions(&self) -> impl Iterator<Item = (&str, Vec<[f64; 3]>)> {
        self.file
            .receivers
            .iter()
            .map(|r| (r.id.as_str(), r.antenna_positions()))
    }
    /// Simulated channel shared by every receiver.
    pub fn channel(&self) -> Channel {
        self.channel
    }
    /// Whether to add receiver noise.
    pub fn noise_enabled(&self) -> bool {
        self.file.noise_enabled
    }
    /// Whether path length attenuates amplitude.
    pub fn distance_attenuation_enabled(&self) -> bool {
        self.file.distance_attenuation_enabled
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
            if let Some(antennas) = &receiver.antennas {
                validate_antennas(id, antennas)?;
                // Derived positions carry rounding error, so compare within a nanometre.
                let at_router =
                    |p: &[f64; 3]| p.iter().zip(file.router).all(|(a, r)| (a - r).abs() < 1e-9);
                if receiver.antenna_positions()[1..].iter().any(at_router) {
                    return Err(LayoutError::Invalid(format!(
                        "receiver {id:?} has an antenna at the router"
                    )));
                }
            }
        }
        let channel = parse_channel(&file.channel)?;
        Ok(Self { file, channel })
    }
}

fn validate_antennas(id: &str, antennas: &AntennaFile) -> Result<(), LayoutError> {
    let invalid = |reason: &str| Err(LayoutError::Invalid(format!("receiver {id:?} {reason}")));
    match (antennas.count, antennas.spacing_m, antennas.orientation_deg) {
        (1, None, None) => Ok(()),
        (1, ..) => invalid("has one antenna, so takes no spacing or orientation"),
        (2, Some(spacing), Some(orientation)) => {
            if !(spacing.is_finite() && spacing > 0.) {
                return invalid("antenna spacing must be finite and positive");
            }
            if !orientation.is_finite() {
                return invalid("antenna orientation must be finite");
            }
            Ok(())
        }
        (2, ..) => invalid("needs spacing_m and orientation_deg for two antennas"),
        _ => invalid("antenna count must be 1 or 2"),
    }
}

fn parse_channel(file: &ChannelFile) -> Result<Channel, LayoutError> {
    let sampling = match (&file.sampling, file.tone_step) {
        (SamplingName::Legacy, None) => Sampling::Legacy,
        (SamplingName::Uniform, Some(step)) => Sampling::Uniform { step },
        (SamplingName::Legacy, Some(_)) => {
            return Err(LayoutError::Invalid(
                "tone_step applies only to uniform sampling".into(),
            ));
        }
        (SamplingName::Uniform, None) => {
            return Err(LayoutError::Invalid(
                "uniform sampling needs a tone_step".into(),
            ));
        }
    };
    let center_hz = file
        .center_frequency_mhz
        .checked_mul(HZ_PER_MHZ)
        .ok_or_else(|| LayoutError::Invalid("centre frequency is too large".into()))?;
    Channel::new(center_hz, file.bandwidth_mhz, sampling)
        .map_err(|error| LayoutError::Invalid(error.to_string()))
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
                let layout = RadioLayout::from_toml(&text).unwrap().file;
                assert_eq!(
                    (layout.noise_enabled, layout.distance_attenuation_enabled),
                    (noise, attenuation)
                );
            }
        }
    }

    const PAIR: &str = "\n[receivers.antennas]\ncount=2\nspacing_m=0.5\norientation_deg=90";

    #[test]
    fn second_antenna_follows_spacing_and_orientation() {
        let layout = RadioLayout::from_toml(&format!("{VALID}{PAIR}")).unwrap();
        let receivers: Vec<_> = layout.antenna_positions().collect();
        assert_eq!(receivers.len(), 1);
        let (id, antennas) = &receivers[0];
        assert_eq!(*id, "desk");
        assert_eq!(antennas[0], [2., 0., 1.]);
        let expected = [2., 0.5, 1.];
        assert!(
            antennas[1]
                .iter()
                .zip(expected)
                .all(|(a, e)| (a - e).abs() < 1e-12)
        );
        let single = RadioLayout::from_toml(VALID).unwrap();
        assert_eq!(single.antenna_positions().next().unwrap().1, [[2., 0., 1.]]);
        assert_eq!(single.channel(), Channel::default());
    }

    #[test]
    fn rejects_invalid_antennas() {
        for antennas in [
            "count=3\nspacing_m=0.5\norientation_deg=0",
            "count=2\nspacing_m=0.5",
            "count=2\nspacing_m=0\norientation_deg=0",
            "count=2\nspacing_m=-1\norientation_deg=0",
            "count=2\nspacing_m=nan\norientation_deg=0",
            "count=2\nspacing_m=0.5\norientation_deg=inf",
            "count=1\nspacing_m=0.5",
            "count=2\nspacing_m=2\norientation_deg=180",
            "count=2\nspacing_m=0.5\norientation_deg=0\nextra=1",
        ] {
            let text = format!("{VALID}\n[receivers.antennas]\n{antennas}");
            assert!(RadioLayout::from_toml(&text).is_err(), "{antennas}");
        }
    }

    #[test]
    fn parses_and_validates_the_channel() {
        let text = format!(
            "{VALID}\n[channel]\nbandwidth_mhz=160\ncenter_frequency_mhz=6105\nsampling='uniform'\ntone_step=8"
        );
        let channel = RadioLayout::from_toml(&text).unwrap().channel();
        assert_eq!(
            channel,
            Channel::new(6_105_000_000, 160, Sampling::Uniform { step: 8 }).unwrap()
        );
        for invalid in [
            "bandwidth_mhz=60",
            "sampling='uniform'",
            "tone_step=4",
            "sampling='uniform'\ntone_step=0",
            "sampling='sparse'",
            "center_frequency_mhz=5",
            "unknown=1",
        ] {
            let text = format!("{VALID}\n[channel]\n{invalid}");
            assert!(RadioLayout::from_toml(&text).is_err(), "{invalid}");
        }
    }
}
