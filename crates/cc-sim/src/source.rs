use cc_core::{CsiFrame, CsiPoll, CsiSession, CsiSource, CsiSourceError};
use thiserror::Error;

use crate::{RadioLayout, Scene, SyntheticSignal};
use std::{collections::BTreeMap, sync::Arc};

const NANOS_PER_SECOND: u64 = 1_000_000_000;

/// A frame rate outside the supported range for distinct nanosecond timestamps.
#[derive(Debug, Error)]
#[error("frame rate must be between 1 and {NANOS_PER_SECOND} Hz, got {frame_rate_hz} Hz")]
pub struct InvalidFrameRate {
    /// Rejected frame rate in frames per second.
    pub frame_rate_hz: u64,
}

/// An on-demand CSI source that plays one scene on its simulated timeline.
///
/// Capture timestamps start at zero and each frame falls strictly before the
/// scene endpoint. Polling generates the next frame immediately, with no
/// wall-clock pacing and no `Pending` results.
pub struct SimulatedSource {
    scene: Arc<Scene>,
    signal: SyntheticSignal,
    frame_rate_hz: u64,
    next_frame: u64,
    frame_limit: Option<u64>,
}

impl SimulatedSource {
    /// Creates a source from a validated scene, a frame rate in hertz, and a seed.
    ///
    /// # Errors
    /// Returns [`InvalidFrameRate`] if the rate is zero or exceeds one frame
    /// per nanosecond.
    pub fn new(scene: Scene, frame_rate_hz: u64, seed: u64) -> Result<Self, InvalidFrameRate> {
        validate_frame_rate(frame_rate_hz)?;

        Ok(Self {
            scene: Arc::new(scene),
            signal: SyntheticSignal::new(seed),
            frame_rate_hz,
            next_frame: 0,
            frame_limit: None,
        })
    }
    /// Returns the immutable scene shared by this source.
    pub fn shared_scene(&self) -> Arc<Scene> {
        Arc::clone(&self.scene)
    }

    /// Limits the stream to at most this many frames when set.
    pub fn with_frame_limit(mut self, frame_limit: Option<u64>) -> Self {
        self.frame_limit = frame_limit;
        self
    }

    /// Builds independent receiver streams on one immutable scene timeline.
    ///
    /// Each stream has one receive chain per configured antenna, and every stream
    /// uses the layout's channel.
    pub fn from_layout(
        scene: Scene,
        frame_rate_hz: u64,
        seed: u64,
        layout: &RadioLayout,
    ) -> Result<BTreeMap<String, Self>, InvalidFrameRate> {
        validate_frame_rate(frame_rate_hz)?;
        let scene = Arc::new(scene);
        let config = &layout.file;
        Ok(config
            .receivers
            .iter()
            .map(|receiver| {
                let antennas = receiver.antenna_positions();
                let signal = SyntheticSignal::new(receiver_seed(seed, &receiver.id))
                    .with_link(
                        config.router,
                        receiver.position,
                        config.distance_attenuation_enabled,
                    )
                    .with_antennas(receiver.position, &antennas[1..])
                    .with_channel(layout.channel())
                    .with_noise(config.noise_enabled);
                (
                    receiver.id.clone(),
                    Self {
                        scene: Arc::clone(&scene),
                        signal,
                        frame_rate_hz,
                        next_frame: 0,
                        frame_limit: None,
                    },
                )
            })
            .collect())
    }
}

fn validate_frame_rate(frame_rate_hz: u64) -> Result<(), InvalidFrameRate> {
    if !(1..=NANOS_PER_SECOND).contains(&frame_rate_hz) {
        return Err(InvalidFrameRate { frame_rate_hz });
    }
    Ok(())
}

impl CsiSource for SimulatedSource {
    fn session(&self) -> &CsiSession {
        self.signal.session()
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        // Divide after multiplying to avoid accumulating rounding at rates like 30 Hz.
        let time_ns = u128::from(self.next_frame) * u128::from(NANOS_PER_SECOND)
            / u128::from(self.frame_rate_hz);
        if time_ns >= u128::from(self.scene.duration_ns())
            || self
                .frame_limit
                .is_some_and(|limit| self.next_frame >= limit)
        {
            return Ok(CsiPoll::EndOfStream);
        }
        let captured_at_ns = time_ns as u64;
        let csi = self
            .signal
            .coefficients_at(&self.scene, captured_at_ns)
            .map_err(|source| CsiSourceError::ReadFailed {
                source: Box::new(source),
            })?;

        // A valid frame index is at most its timestamp, so it can still be incremented.
        self.next_frame += 1;
        Ok(CsiPoll::Frame(CsiFrame {
            captured_at_ns,
            csi,
        }))
    }
}

// FNV-1a over UTF-8 gives a stable ID salt across runs and layout orderings.
fn receiver_seed(run_seed: u64, id: &str) -> u64 {
    let salt = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    crate::signal::mix64(run_seed) ^ salt
}
