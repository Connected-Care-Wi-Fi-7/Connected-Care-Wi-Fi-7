//! Fake stages that stand in for real implementations until they exist.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use cc_core::{
    Alert, AlertKind, AlertSink, AlertSinkError, AuxReading, AuxSensor, AuxSensorError, ComplexCsi,
    CsiFrame, CsiLayout, CsiPoll, CsiSession, CsiSource, CsiSourceError, CsiTensor, FallClassifier,
    FallClassifierError, FallEvent, OccupancyFrame, OccupancyGrid, OccupancyState, Position,
    ProcessedFrame, ProcessedSample, Track,
};
use thiserror::Error;

use crate::pipeline::{FrameDiagnostics, MappingOutput, StageError};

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
    /// [`FakeOptions::validate`] rejects a zero interval; a classifier built
    /// directly with zero never fires rather than dividing by zero.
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

/// Converts raw CSI into amplitude and phase without filtering.
///
/// # Errors
///
/// Returns an error if the frame does not match the session layout.
pub fn fake_dsp(session: &CsiSession, frame: CsiFrame) -> Result<ProcessedFrame, StageError> {
    let layout = &session.layout;
    let mut values = Vec::new();
    for tx in 0..layout.tx_count {
        for rx in 0..layout.rx_count {
            for sc in 0..layout.subcarrier_indices.len() {
                let value = frame
                    .csi
                    .get(layout, tx, rx, sc)
                    .ok_or_else(|| StageError("CSI frame does not match the layout".into()))?;
                values.push(value.as_ref().map(|c| ProcessedSample {
                    amplitude: c.real.hypot(c.imaginary),
                    phase_rad: Some(c.imaginary.atan2(c.real)),
                    dynamic_amplitude: 0.0,
                    variance: None,
                }));
            }
        }
    }
    let signals = CsiTensor::new(layout, values).map_err(|e| StageError(e.into()))?;
    Ok(ProcessedFrame {
        captured_at_ns: frame.captured_at_ns,
        signals,
        motion_energy: None,
        reflections: Vec::new(),
    })
}

/// Returns a one-voxel grid in state `Unknown` and a single track at its centre.
///
/// # Errors
///
/// Never fails; the signature matches [`crate::MappingStage`].
pub fn fake_mapping(frame: &ProcessedFrame) -> Result<MappingOutput, StageError> {
    let centre = || Position {
        x: 0.5,
        y: 0.5,
        z: None,
    };
    Ok(MappingOutput {
        occupancy: OccupancyFrame {
            timestamp: frame.captured_at_ns,
            grid: OccupancyGrid {
                origin: [0.0; 3],
                dimensions: [1; 3],
                extent: [1.0; 3],
                voxel_size: [1.0; 3],
                cells: vec![OccupancyState::Unknown],
            },
            centroids: vec![centre()],
        },
        tracks: vec![Track {
            id: 1,
            position: centre(),
            timestamp: frame.captured_at_ns,
        }],
        diagnostics: FrameDiagnostics::default(),
    })
}

/// Turns every fall event into one `PossibleFall` alert, numbered from 1.
#[derive(Debug, Default)]
pub struct FakeAlertRules {
    issued: u64,
}

impl FakeAlertRules {
    /// Creates rules whose first alert has id 1.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns one alert per event.
    ///
    /// # Errors
    ///
    /// Never fails; the signature matches [`crate::AlertRules`].
    pub fn apply(&mut self, events: &[FallEvent]) -> Result<Vec<Alert>, StageError> {
        Ok(events
            .iter()
            .map(|event| {
                self.issued += 1;
                Alert {
                    id: self.issued,
                    timestamp: event.timestamp,
                    kind: AlertKind::PossibleFall,
                    track_id: event.track_id,
                    zone_id: None,
                }
            })
            .collect())
    }
}

/// An auxiliary sensor that never has a reading.
#[derive(Debug, Default, Clone, Copy)]
pub struct FakeAuxSensor;

impl AuxSensor for FakeAuxSensor {
    fn poll_reading(&mut self) -> Result<Option<AuxReading>, AuxSensorError> {
        Ok(None)
    }
}

/// Alerts collected by a [`FakeAlertSink`], shared with the caller.
pub type SharedAlerts = Arc<Mutex<Vec<Alert>>>;

/// An alert sink that keeps every published alert in memory.
#[derive(Debug, Default)]
pub struct FakeAlertSink {
    alerts: SharedAlerts,
}

impl FakeAlertSink {
    /// Creates an empty sink.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a handle to the published alerts, which stays valid after the sink moves.
    pub fn alerts(&self) -> SharedAlerts {
        Arc::clone(&self.alerts)
    }
}

impl AlertSink for FakeAlertSink {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        let mut alerts = self
            .alerts
            .lock()
            .map_err(|_| AlertSinkError::PublishFailed {
                source: "fake alert sink lock is poisoned".into(),
            })?;
        alerts.push(alert.clone());
        Ok(())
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
            reflections: Vec::new(),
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

    fn session() -> cc_core::CsiSession {
        FakeCsiSource::new(&FakeOptions::default())
            .unwrap()
            .session()
            .clone()
    }

    #[test]
    fn dsp_keeps_timestamp_and_layout() {
        let session = session();
        let c = |real, imaginary| Some(cc_core::ComplexCsi { real, imaginary });
        let values = vec![c(3.0, 4.0), None, c(1.0, 0.0), c(0.0, 1.0)];
        let frame = cc_core::CsiFrame {
            captured_at_ns: 42,
            csi: cc_core::CsiTensor::new(&session.layout, values).unwrap(),
        };
        let processed = fake_dsp(&session, frame).unwrap();
        assert_eq!(processed.captured_at_ns, 42);
        assert!(processed.reflections.is_empty());
        processed.signals.validate_for(&session.layout).unwrap();
        let first = processed.signals.get(&session.layout, 0, 0, 0).unwrap();
        assert_eq!(first.as_ref().unwrap().amplitude, 5.0);
        assert!(
            processed
                .signals
                .get(&session.layout, 0, 0, 1)
                .unwrap()
                .is_none()
        );
        let mapped = fake_mapping(&processed).unwrap();
        assert_eq!(mapped.occupancy.timestamp, 42);
        assert_eq!(mapped.tracks[0].timestamp, 42);
    }

    #[test]
    fn rules_number_alerts_from_one() {
        let mut rules = FakeAlertRules::new();
        let event = FallEvent {
            timestamp: 5,
            track_id: Some(1),
        };
        let mut ids = Vec::new();
        for _ in 0..2 {
            for alert in rules.apply(std::slice::from_ref(&event)).unwrap() {
                assert!(matches!(alert.kind, cc_core::AlertKind::PossibleFall));
                assert_eq!((alert.timestamp, alert.zone_id), (5, None));
                ids.push(alert.id);
            }
        }
        assert_eq!(ids, [1, 2]);
    }

    #[test]
    fn sink_collects_published_alerts() {
        let mut sink = FakeAlertSink::new();
        let shared = sink.alerts();
        let alerts = FakeAlertRules::new()
            .apply(&[FallEvent {
                timestamp: 1,
                track_id: None,
            }])
            .unwrap();
        cc_core::AlertSink::publish(&mut sink, &alerts[0]).unwrap();
        assert_eq!(shared.lock().unwrap().len(), 1);
        assert_eq!(
            cc_core::AuxSensor::poll_reading(&mut FakeAuxSensor).unwrap(),
            None
        );
    }
}
