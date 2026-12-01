use cc_core::{CsiFrame, CsiPoll, CsiSession, CsiSource, CsiSourceError};
use thiserror::Error;

use crate::{Scene, SyntheticSignal};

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
    scene: Scene,
    signal: SyntheticSignal,
    frame_rate_hz: u64,
    next_frame: u64,
}

impl SimulatedSource {
    /// Creates a source from a validated scene, a frame rate in hertz, and a seed.
    ///
    /// # Errors
    /// Returns [`InvalidFrameRate`] if the rate is zero or exceeds one frame
    /// per nanosecond.
    pub fn new(scene: Scene, frame_rate_hz: u64, seed: u64) -> Result<Self, InvalidFrameRate> {
        if !(1..=NANOS_PER_SECOND).contains(&frame_rate_hz) {
            return Err(InvalidFrameRate { frame_rate_hz });
        }

        Ok(Self {
            scene,
            signal: SyntheticSignal::new(seed),
            frame_rate_hz,
            next_frame: 0,
        })
    }
}

impl CsiSource for SimulatedSource {
    fn session(&self) -> &CsiSession {
        self.signal.session()
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        // Divide after multiplying to avoid accumulating rounding at rates like 30 Hz.
        let time_ns = u128::from(self.next_frame) * u128::from(NANOS_PER_SECOND)
            / u128::from(self.frame_rate_hz);
        if time_ns >= u128::from(self.scene.duration_ns()) {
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
