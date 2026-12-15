use thiserror::Error;

/// Tone spacing shared by every supported bandwidth, in hertz.
pub const SUBCARRIER_SPACING_HZ: u32 = 78_125;

const LEGACY_TONES: [i32; 8] = [-48, -32, -16, -1, 1, 16, 32, 48];
const DEFAULT_CENTER_FREQUENCY_HZ: u64 = 5_955_000_000;
const DEFAULT_BANDWIDTH_MHZ: u32 = 20;
/// Hertz in one megahertz.
pub(crate) const HZ_PER_MHZ: u32 = 1_000_000;

/// Which OFDM tone indices the simulator samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sampling {
    /// The eight irregular v2 tones `-48, -32, -16, -1, 1, 16, 32, 48`.
    Legacy,
    /// Every multiple of `step` within the bandwidth's outermost tone, including DC.
    Uniform {
        /// Distance between sampled tone indices; at least one.
        step: u32,
    },
}

/// An invalid channel configuration.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChannelError {
    /// The bandwidth is not 20, 40, 80, 160 or 320 MHz.
    #[error("bandwidth must be 20, 40, 80, 160 or 320 MHz, got {0} MHz")]
    UnsupportedBandwidth(u32),
    /// The centre frequency is not above half the bandwidth.
    #[error("centre frequency must exceed half the bandwidth")]
    CenterFrequencyTooLow,
    /// A uniform tone step of zero.
    #[error("tone step must be at least 1")]
    ZeroToneStep,
}

/// Simulated RF channel: centre frequency, bandwidth and tone sampling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    center_frequency_hz: u64,
    bandwidth_mhz: u32,
    sampling: Sampling,
}

impl Default for Channel {
    /// The v2 channel: 20 MHz at 5.955 GHz with the eight legacy tones.
    fn default() -> Self {
        Self {
            center_frequency_hz: DEFAULT_CENTER_FREQUENCY_HZ,
            bandwidth_mhz: DEFAULT_BANDWIDTH_MHZ,
            sampling: Sampling::Legacy,
        }
    }
}

impl Channel {
    /// Creates a channel after checking the bandwidth, centre frequency and step.
    ///
    /// # Errors
    /// Returns an error unless the bandwidth is 20, 40, 80, 160 or 320 MHz, the centre
    /// frequency is positive and above half the bandwidth, and a uniform step is at least one.
    pub fn new(
        center_frequency_hz: u64,
        bandwidth_mhz: u32,
        sampling: Sampling,
    ) -> Result<Self, ChannelError> {
        if outermost_tone(bandwidth_mhz).is_none() {
            return Err(ChannelError::UnsupportedBandwidth(bandwidth_mhz));
        }
        if center_frequency_hz <= u64::from(bandwidth_mhz) * u64::from(HZ_PER_MHZ) / 2 {
            return Err(ChannelError::CenterFrequencyTooLow);
        }
        if sampling == (Sampling::Uniform { step: 0 }) {
            return Err(ChannelError::ZeroToneStep);
        }
        Ok(Self {
            center_frequency_hz,
            bandwidth_mhz,
            sampling,
        })
    }

    /// RF centre frequency in hertz.
    pub fn center_frequency_hz(&self) -> u64 {
        self.center_frequency_hz
    }

    /// Channel bandwidth in megahertz.
    pub fn bandwidth_mhz(&self) -> u32 {
        self.bandwidth_mhz
    }

    /// Channel bandwidth in hertz.
    pub fn bandwidth_hz(&self) -> u32 {
        self.bandwidth_mhz * HZ_PER_MHZ
    }

    /// Tone sampling scheme.
    pub fn sampling(&self) -> Sampling {
        self.sampling
    }

    /// Sampled tone indices in increasing frequency order.
    pub fn tones(&self) -> Vec<i32> {
        match self.sampling {
            Sampling::Legacy => LEGACY_TONES.to_vec(),
            Sampling::Uniform { step } => {
                // Validated in `new`; both values are small positive integers.
                let edge = outermost_tone(self.bandwidth_mhz).unwrap_or(0);
                let step = i32::try_from(step).unwrap_or(i32::MAX);
                let first = -(edge / step) * step;
                (first..=edge).step_by(step as usize).collect()
            }
        }
    }
}

/// Outermost used tone index for an EHT channel of this bandwidth.
fn outermost_tone(bandwidth_mhz: u32) -> Option<i32> {
    match bandwidth_mhz {
        20 => Some(122),
        40 => Some(244),
        80 => Some(500),
        160 => Some(1012),
        320 => Some(2036),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_reproduces_the_v2_channel() {
        let channel = Channel::default();
        assert_eq!(channel.center_frequency_hz(), 5_955_000_000);
        assert_eq!(channel.bandwidth_mhz(), 20);
        assert_eq!(channel.bandwidth_hz(), 20_000_000);
        assert_eq!(channel.tones(), [-48, -32, -16, -1, 1, 16, 32, 48]);
    }

    #[test]
    fn uniform_tones_are_evenly_spaced_within_the_band_and_include_dc() {
        for (bandwidth, edge) in [(20, 122), (40, 244), (80, 500), (160, 1012), (320, 2036)] {
            for step in [1, 4, 7, 16] {
                let channel =
                    Channel::new(6_000_000_000, bandwidth, Sampling::Uniform { step }).unwrap();
                let tones = channel.tones();
                assert!(tones.contains(&0));
                assert!(tones.iter().all(|tone| tone.abs() <= edge));
                assert!(
                    tones
                        .windows(2)
                        .all(|pair| pair[1] - pair[0] == step as i32)
                );
                assert!(tones[0] - (step as i32) < -edge);
                assert!(tones[tones.len() - 1] + (step as i32) > edge);
            }
        }
    }

    #[test]
    fn rejects_unsupported_settings() {
        assert_eq!(
            Channel::new(5_955_000_000, 60, Sampling::Legacy),
            Err(ChannelError::UnsupportedBandwidth(60))
        );
        assert_eq!(
            Channel::new(5_955_000_000, 20, Sampling::Uniform { step: 0 }),
            Err(ChannelError::ZeroToneStep)
        );
        assert_eq!(
            Channel::new(10_000_000, 20, Sampling::Legacy),
            Err(ChannelError::CenterFrequencyTooLow)
        );
    }
}
