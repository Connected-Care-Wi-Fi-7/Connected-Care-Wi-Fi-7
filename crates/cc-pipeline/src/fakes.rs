//! Fake stages that stand in for real implementations until they exist.

use std::time::{Duration, Instant};

use cc_core::{
    ComplexCsi, CsiFrame, CsiLayout, CsiPoll, CsiSession, CsiSource, CsiSourceError, CsiTensor,
    FallClassifier, FallClassifierError, FallEvent, ProcessedFrame, Track,
};
use thiserror::Error;

/// Settings for the fake source and classifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeOptions {
    /// Frames the source emits before it ends the stream.
    pub frame_count: u64,
    /// Capture rate in frames per second; sets the frame timestamps.
    pub frame_rate_hz: u64,
    /// When true, the source paces frames at `frame_rate_hz` in wall-clock time.
    pub real_time: bool,
    /// The classifier reports a fall on every `fall_every`-th update.
    pub fall_every: u64,
}

impl Default for FakeOptions {
    fn default() -> Self {
        Self {
            frame_count: 300,
            frame_rate_hz: 100,
            real_time: true,
            fall_every: 100,
        }
    }
}

/// An invalid [`FakeOptions`] value.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FakeOptionsError {
    /// `frame_rate_hz` is zero.
    #[error("fake frame rate must be greater than zero")]
    ZeroFrameRate,
    /// `fall_every` is zero.
    #[error("fake fall interval must be greater than zero")]
    ZeroFallInterval,
}

impl FakeOptions {
    /// Checks that the options can drive the fakes.
    ///
    /// # Errors
    ///
    /// Returns an error if the frame rate or the fall interval is zero.
    pub fn validate(&self) -> Result<(), FakeOptionsError> {
        if self.frame_rate_hz == 0 {
            return Err(FakeOptionsError::ZeroFrameRate);
        }
        if self.fall_every == 0 {
            return Err(FakeOptionsError::ZeroFallInterval);
        }
        Ok(())
    }
}

/// A CSI source that emits a fixed number of deterministic frames.
#[derive(Debug)]
pub struct FakeCsiSource {
    session: CsiSession,
    options: FakeOptions,
    next: u64,
    started: Option<Instant>,
}

impl FakeCsiSource {
    /// Creates a source with one transmit stream, one receive chain and four subcarriers.
    ///
    /// # Errors
    ///
    /// Returns an error if the options are invalid.
    pub fn new(options: &FakeOptions) -> Result<Self, FakeOptionsError> {
        options.validate()?;
        Ok(Self {
            session: CsiSession {
                layout: CsiLayout {
                    tx_count: 1,
                    rx_count: 1,
                    subcarrier_indices: vec![-2, -1, 1, 2],
                },
                center_frequency_hz: 6_000_000_000,
                channel_bandwidth_hz: 320_000_000,
                subcarrier_spacing_hz: 78_125,
                amplitude_convention: "fake linear units".to_owned(),
            },
            options: options.clone(),
            next: 0,
            started: None,
        })
    }

    fn timestamp(&self, index: u64) -> u64 {
        let nanos = u128::from(index) * 1_000_000_000 / u128::from(self.options.frame_rate_hz);
        u64::try_from(nanos).unwrap_or(u64::MAX)
    }
}

impl CsiSource for FakeCsiSource {
    fn session(&self) -> &CsiSession {
        &self.session
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        if self.next >= self.options.frame_count {
            return Ok(CsiPoll::EndOfStream);
        }
        let captured_at_ns = self.timestamp(self.next);
        if self.options.real_time {
            let started = *self.started.get_or_insert_with(Instant::now);
            if started.elapsed() < Duration::from_nanos(captured_at_ns) {
                return Ok(CsiPoll::Pending);
            }
        }
        let phase = (self.next % 10) as f64 * 0.1;
        let values = (0..self.session.layout.subcarrier_indices.len())
            .map(|k| {
                Some(ComplexCsi {
                    real: 1.0 + phase + k as f64,
                    imaginary: 0.5 * k as f64,
                })
            })
            .collect();
        let csi = CsiTensor::new(&self.session.layout, values)
            .map_err(|e| CsiSourceError::ReadFailed { source: e.into() })?;
        self.next += 1;
        Ok(CsiPoll::Frame(CsiFrame {
            captured_at_ns,
            csi,
        }))
    }
}

/// A classifier that reports one fall on every `fall_every`-th update.
#[derive(Debug)]
pub struct FakeFallClassifier {
    fall_every: u64,
    calls: u64,
}

impl FakeFallClassifier {
    /// Creates a classifier that fires on updates `fall_every`, `2 * fall_every`, and so on.
    /// A `fall_every` of zero never fires.
    pub fn new(fall_every: u64) -> Self {
        Self {
            fall_every,
            calls: 0,
        }
    }
}

impl FallClassifier for FakeFallClassifier {
    fn classify(
        &mut self,
        frame: &ProcessedFrame,
        tracks: &[Track],
    ) -> Result<Vec<FallEvent>, FallClassifierError> {
        self.calls += 1;
        if self.fall_every == 0 || !self.calls.is_multiple_of(self.fall_every) {
            return Ok(Vec::new());
        }
        Ok(vec![FallEvent {
            timestamp: frame.captured_at_ns,
            track_id: tracks.first().map(|t| t.id),
        }])
    }
}

#[cfg(test)]
mod tests {
    use cc_core::{CsiPoll, CsiSource, FallClassifier, ProcessedFrame, Track};

    use super::*;

    fn opts(frame_count: u64, frame_rate_hz: u64, real_time: bool) -> FakeOptions {
        FakeOptions {
            frame_count,
            frame_rate_hz,
            real_time,
            ..FakeOptions::default()
        }
    }

    #[test]
    fn source_emits_frame_count_then_end_of_stream() {
        let mut source = FakeCsiSource::new(&opts(3, 100, false)).unwrap();
        let mut stamps = Vec::new();
        for _ in 0..3 {
            match source.poll_frame().unwrap() {
                CsiPoll::Frame(f) => {
                    f.csi.validate_for(&source.session().layout).unwrap();
                    stamps.push(f.captured_at_ns);
                }
                other => panic!("expected a frame, got {other:?}"),
            }
        }
        assert_eq!(stamps, [0, 10_000_000, 20_000_000]);
        for _ in 0..2 {
            assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
        }
    }

    #[test]
    fn real_time_source_is_pending_before_its_next_frame() {
        let mut source = FakeCsiSource::new(&opts(5, 1, true)).unwrap();
        assert!(matches!(source.poll_frame().unwrap(), CsiPoll::Frame(_)));
        assert!(matches!(source.poll_frame().unwrap(), CsiPoll::Pending));
    }

    #[test]
    fn zero_rate_or_zero_fall_interval_is_rejected() {
        assert!(matches!(
            FakeCsiSource::new(&opts(1, 0, false)),
            Err(FakeOptionsError::ZeroFrameRate)
        ));
        let zero_fall = FakeOptions {
            fall_every: 0,
            ..FakeOptions::default()
        };
        assert!(matches!(
            zero_fall.validate(),
            Err(FakeOptionsError::ZeroFallInterval)
        ));
        assert!(FakeOptions::default().validate().is_ok());
    }

    #[test]
    fn classifier_fires_every_nth_update() {
        let session = FakeCsiSource::new(&FakeOptions::default())
            .unwrap()
            .session()
            .clone();
        let frame = ProcessedFrame {
            captured_at_ns: 7,
            signals: cc_core::CsiTensor::new(&session.layout, vec![None; 4]).unwrap(),
            motion_energy: None,
        };
        let tracks = [Track {
            id: 9,
            position: cc_core::Position {
                x: 0.0,
                y: 0.0,
                z: None,
            },
            timestamp: 7,
        }];
        let mut classifier = FakeFallClassifier::new(3);
        let fired: Vec<usize> = (1..=9)
            .filter(|_| !classifier.classify(&frame, &tracks).unwrap().is_empty())
            .collect();
        assert_eq!(fired, [3, 6, 9]);
        let event = &FakeFallClassifier::new(1)
            .classify(&frame, &tracks)
            .unwrap()[0];
        assert_eq!((event.timestamp, event.track_id), (7, Some(9)));
    }
}
