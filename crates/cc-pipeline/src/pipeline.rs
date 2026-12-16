//! Stage threads, channels and the running pipeline.

use std::{
    error::Error,
    fmt, io,
    sync::mpsc::{Receiver, sync_channel},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{Builder, JoinHandle},
    time::{Duration, Instant},
};

use cc_core::{
    Alert, AlertSink, AuxSensor, CsiFrame, CsiSession, CsiSource, CsiSourceError, FallClassifier,
    FallClassifierError, FallEvent, OccupancyFrame, ProcessedFrame, ReflectionObservation, Track,
};
use thiserror::Error;

use crate::{
    metrics::{LatencyReport, Stage},
    stages::{StageOutcome, StageResult, run_alerts, run_source, run_stage},
};

/// An error raised by a DSP, mapping or alert-rules stage.
#[derive(Debug, Error)]
#[error("{0}")]
pub struct StageError(#[source] pub Box<dyn Error + Send + Sync>);

/// What the mapping stage produces for one frame.
#[derive(Debug, Clone)]
pub struct MappingOutput {
    /// Occupancy estimate for the frame.
    pub occupancy: OccupancyFrame,
    /// Current track estimates.
    pub tracks: Vec<Track>,
    /// What the frame shows beyond occupancy and tracks, for display.
    pub diagnostics: FrameDiagnostics,
}

/// Where a track's height comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HeightSource {
    /// Set by the mapping stage, as scripted replay does.
    #[default]
    Mapped,
    /// Borrowed from the nearest scripted occupant, because the planar mapper
    /// cannot estimate height. Simulator only.
    Scripted,
}

/// Per-frame figures for display and comparison. They do not affect alerts.
#[derive(Debug, Clone, Default)]
pub struct FrameDiagnostics {
    /// Scripted positions at the frame's capture time, when a scene is known.
    pub ground_truth: Vec<Track>,
    /// Motion energy from the DSP stage. The pipeline copies it from the
    /// processed frame.
    pub motion_energy: Option<f64>,
    /// Reflected paths from the DSP stage. The pipeline copies them from the
    /// processed frame.
    pub reflections: Vec<ReflectionObservation>,
    /// Where the tracks' heights come from.
    pub height_source: HeightSource,
    /// Whether the tracks come from the real stages' estimate rather than
    /// scripted replay or fakes. Only then is there a scripted position to
    /// compare.
    pub estimated: bool,
}

/// How long one frame spent in each stage, and from ingest to publish.
///
/// These are the same durations the [`crate::LatencyRecorder`]s record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StageTimings {
    /// Time in the DSP stage.
    pub dsp: Duration,
    /// Time in the mapping stage.
    pub mapping: Duration,
    /// Time in the fall classifier.
    pub classifier: Duration,
    /// Time in the alerts stage, rules, publishing and aux poll included.
    pub alerts: Duration,
    /// Time from ingest until the frame's alerts were published.
    pub end_to_end: Duration,
}

impl StageTimings {
    /// The time recorded for `stage`, or `None` for the source, which is
    /// not timed per frame.
    pub fn get(&self, stage: Stage) -> Option<Duration> {
        match stage {
            Stage::Source => None,
            Stage::Dsp => Some(self.dsp),
            Stage::Mapping => Some(self.mapping),
            Stage::Classifier => Some(self.classifier),
            Stage::Alerts => Some(self.alerts),
        }
    }

    pub(crate) fn set(&mut self, stage: Stage, elapsed: Duration) {
        match stage {
            Stage::Source => {}
            Stage::Dsp => self.dsp = elapsed,
            Stage::Mapping => self.mapping = elapsed,
            Stage::Classifier => self.classifier = elapsed,
            Stage::Alerts => self.alerts = elapsed,
        }
    }
}

/// When the source received the frame whose alerts are being published.
///
/// The alerts stage sets it before publishing, so a sink can measure an
/// alert's latency from ingest, as the pipeline does.
///
/// This is a temporary workaround. It is correct only because the sink runs
/// on the alerts thread, so the clock still holds this frame's ingest time
/// during `publish`. Carrying the ingest time in `AlertSink::publish` would
/// change `cc-core` and needs an ADR.
#[derive(Debug, Clone, Default)]
pub struct IngestClock(Arc<Mutex<Option<Instant>>>);

impl IngestClock {
    /// The ingest time of the frame being published, if any.
    pub fn get(&self) -> Option<Instant> {
        self.0.lock().ok().and_then(|at| *at)
    }

    pub(crate) fn set(&self, at: Instant) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(at);
        }
    }
}

/// Turns one raw CSI frame into a processed frame.
pub type DspStage =
    Box<dyn FnMut(&CsiSession, CsiFrame) -> Result<ProcessedFrame, StageError> + Send>;

/// Turns one processed frame into occupancy and tracks.
pub type MappingStage = Box<dyn FnMut(&ProcessedFrame) -> Result<MappingOutput, StageError> + Send>;

/// Turns the tracks and fall events of one frame into alerts.
pub type AlertRules =
    Box<dyn FnMut(&[Track], &[FallEvent]) -> Result<Vec<Alert>, StageError> + Send>;

/// Every stage the pipeline runs, in pipeline order.
pub struct Stages {
    /// Supplies CSI frames.
    pub source: Box<dyn CsiSource>,
    /// Processes raw CSI.
    pub dsp: DspStage,
    /// Estimates occupancy and tracks.
    pub mapping: MappingStage,
    /// Detects possible falls.
    pub classifier: Box<dyn FallClassifier>,
    /// Turns fall events into alerts.
    pub rules: AlertRules,
    /// Polled once per frame in the alerts stage; readings are counted, then discarded.
    pub aux: Box<dyn AuxSensor>,
    /// Receives every alert.
    pub sink: Box<dyn AlertSink>,
    /// Set to each frame's ingest time before its alerts are published.
    pub ingest_clock: Option<IngestClock>,
}

/// Tuning for the channels and the source loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineOptions {
    /// Capacity of every bounded channel. A full channel blocks the sender.
    pub channel_capacity: usize,
    /// How long the source waits after a `Pending` poll before polling again.
    pub idle_poll: Duration,
}

impl Default for PipelineOptions {
    fn default() -> Self {
        Self {
            channel_capacity: 64,
            idle_poll: Duration::from_millis(1),
        }
    }
}

/// One output of the alerts stage: a frame, followed by that frame's alerts.
// Frames are nearly every output and alerts are rare, so boxing the frame
// would allocate per frame to save space in the rare variant.
#[expect(
    clippy::large_enum_variant,
    reason = "the frame variant is the common case"
)]
#[derive(Debug, Clone)]
pub enum PipelineOutput {
    /// A frame that finished every stage.
    Frame {
        /// Sequence number assigned by the source, starting at 0.
        seq: u64,
        /// Occupancy estimate for the frame.
        occupancy: OccupancyFrame,
        /// Track estimates for the frame.
        tracks: Vec<Track>,
        /// When the source received the frame. `ingested_at.elapsed()` gives
        /// the frame's latency so far.
        ingested_at: Instant,
        /// DSP features, scripted positions and height source for display.
        diagnostics: FrameDiagnostics,
        /// Time the frame spent in each stage.
        timings: StageTimings,
    },
    /// An alert raised by the frame before it.
    Alert(Alert),
}

/// Asks a running pipeline to stop polling its source.
#[derive(Debug, Clone, Default)]
pub struct StopHandle(Arc<AtomicBool>);

impl StopHandle {
    /// Stops the source; the other stages then drain their queues and exit.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Counts and latency figures from a finished run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineReport {
    /// Frames that finished every stage.
    pub frames: u64,
    /// Alerts raised by the rules. Each is sent to the sink and the output channel.
    pub alerts: u64,
    /// Alerts the sink failed to accept. The pipeline keeps running.
    pub alerts_failed: u64,
    /// Auxiliary sensor readings received.
    pub aux_readings: u64,
    /// Auxiliary sensor polls that failed. The pipeline keeps running.
    pub aux_failed: u64,
    /// Why the most recent failed publish failed, if any did.
    pub last_alert_error: Option<String>,
    /// Why the most recent failed auxiliary poll failed, if any did.
    pub last_aux_error: Option<String>,
    /// Per-stage and end-to-end latency.
    pub latency: LatencyReport,
}

impl fmt::Display for PipelineReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "frames: {}", self.frames)?;
        writeln!(f, "alerts: {}", self.alerts)?;
        writeln!(f, "alerts failed: {}", self.alerts_failed)?;
        writeln!(f, "aux readings: {}", self.aux_readings)?;
        writeln!(f, "aux failed: {}", self.aux_failed)?;
        if let Some(error) = &self.last_alert_error {
            writeln!(f, "last alert error: {error}")?;
        }
        if let Some(error) = &self.last_aux_error {
            writeln!(f, "last aux error: {error}")?;
        }
        writeln!(f)?;
        write!(f, "{}", self.latency)
    }
}

/// An error that stopped the pipeline.
#[derive(Debug, Error)]
pub enum PipelineError {
    /// A stage thread could not be started.
    #[error("failed to start a pipeline thread: {0}")]
    Spawn(#[source] io::Error),
    /// The CSI source failed.
    #[error("CSI source failed: {0}")]
    Source(#[source] CsiSourceError),
    /// The DSP, mapping or alert-rules stage failed.
    #[error("{stage} stage failed: {source}")]
    Stage {
        /// The stage that failed.
        stage: Stage,
        /// The error it returned.
        #[source]
        source: StageError,
    },
    /// The fall classifier failed.
    #[error("fall classifier failed: {0}")]
    Classifier(#[source] FallClassifierError),
    /// A stage thread panicked.
    #[error("{stage} stage panicked")]
    Panicked {
        /// The stage whose thread panicked.
        stage: Stage,
    },
}

/// A pipeline whose stages are running on their own threads.
#[derive(Debug)]
pub struct RunningPipeline {
    threads: Vec<(Stage, JoinHandle<StageResult>)>,
    stop: StopHandle,
}

impl RunningPipeline {
    /// Returns a handle that stops the source from another thread.
    pub fn stop_handle(&self) -> StopHandle {
        self.stop.clone()
    }

    /// Waits for every stage to finish and collects the report.
    ///
    /// # Errors
    ///
    /// Returns the first error in pipeline order if any stage failed or panicked.
    pub fn join(self) -> Result<PipelineReport, PipelineError> {
        let mut first_error = None;
        let mut stages = Vec::new();
        let mut last = StageOutcome::default();
        for (stage, thread) in self.threads {
            match thread.join() {
                Ok(Ok(outcome)) => {
                    stages.push((stage, outcome.latency.summary()));
                    last = outcome;
                }
                Ok(Err(error)) => {
                    first_error.get_or_insert(error);
                }
                Err(_) => {
                    first_error.get_or_insert(PipelineError::Panicked { stage });
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        // The alerts stage runs last, so its outcome carries the counts and end-to-end figures.
        Ok(PipelineReport {
            frames: last.frames,
            alerts: last.alerts,
            alerts_failed: last.alerts_failed,
            aux_readings: last.aux_readings,
            aux_failed: last.aux_failed,
            last_alert_error: last.last_alert_error,
            last_aux_error: last.last_aux_error,
            latency: LatencyReport {
                stages,
                end_to_end: last.end_to_end.summary(),
                alert_end_to_end: last.alert_end_to_end.summary(),
            },
        })
    }
}

/// Starts every stage on its own thread, joined by bounded channels.
///
/// The returned receiver yields every [`PipelineOutput`]. It must be drained
/// or dropped: a receiver that is held but not read fills its channel, which
/// blocks the alerts stage and, through backpressure, the whole pipeline.
/// Dropping it is safe; outputs are then discarded.
///
/// # Errors
///
/// Returns [`PipelineError::Spawn`] if a thread cannot be started. Threads
/// already started are told to stop and wind down on their own.
pub fn spawn(
    stages: Stages,
    options: PipelineOptions,
) -> Result<(RunningPipeline, Receiver<PipelineOutput>), PipelineError> {
    let Stages {
        source,
        mut dsp,
        mut mapping,
        mut classifier,
        rules,
        aux,
        sink,
        ingest_clock,
    } = stages;
    let session = source.session().clone();
    let capacity = options.channel_capacity;
    let (raw_tx, raw_rx) = sync_channel(capacity);
    let (dsp_tx, dsp_rx) = sync_channel(capacity);
    let (map_tx, map_rx) = sync_channel(capacity);
    let (cls_tx, cls_rx) = sync_channel(capacity);
    let (out_tx, out_rx) = sync_channel(capacity);
    let stop = StopHandle::default();
    let flag = Arc::clone(&stop.0);

    let bodies: [(Stage, Box<dyn FnOnce() -> StageResult + Send>); 5] = [
        (
            Stage::Source,
            Box::new(move || run_source(source, raw_tx, &flag, options.idle_poll)),
        ),
        (
            Stage::Dsp,
            Box::new(move || {
                run_stage(Stage::Dsp, raw_rx, dsp_tx, |frame| {
                    dsp(&session, frame).map_err(|source| stage_error(Stage::Dsp, source))
                })
            }),
        ),
        (
            Stage::Mapping,
            Box::new(move || {
                run_stage(Stage::Mapping, dsp_rx, map_tx, |frame: ProcessedFrame| {
                    let mut mapped = mapping(&frame).map_err(|e| stage_error(Stage::Mapping, e))?;
                    mapped.diagnostics.motion_energy = frame.motion_energy;
                    mapped
                        .diagnostics
                        .reflections
                        .clone_from(&frame.reflections);
                    Ok((frame, mapped))
                })
            }),
        ),
        (
            Stage::Classifier,
            Box::new(move || {
                run_stage(
                    Stage::Classifier,
                    map_rx,
                    cls_tx,
                    |(frame, mapped): (ProcessedFrame, MappingOutput)| {
                        let events = classifier
                            .classify(&frame, &mapped.tracks)
                            .map_err(PipelineError::Classifier)?;
                        Ok((mapped, events))
                    },
                )
            }),
        ),
        (
            Stage::Alerts,
            Box::new(move || run_alerts(cls_rx, out_tx, rules, aux, sink, ingest_clock)),
        ),
    ];

    let mut threads = Vec::with_capacity(bodies.len());
    for (stage, body) in bodies {
        let guard = StopOnExit(Arc::clone(&stop.0));
        match Builder::new()
            .name(format!("cc-pipeline-{stage}"))
            .spawn(move || {
                let _guard = guard;
                body()
            }) {
            Ok(thread) => threads.push((stage, thread)),
            Err(error) => {
                stop.stop();
                return Err(PipelineError::Spawn(error));
            }
        }
    }
    Ok((RunningPipeline { threads, stop }, out_rx))
}

/// Sets the stop flag when dropped, so the source stops polling as soon as any
/// stage thread ends, fails or panics. Without it, a source that keeps
/// returning `Pending` never notices that a later stage has gone.
struct StopOnExit(Arc<AtomicBool>);

impl Drop for StopOnExit {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn stage_error(stage: Stage, source: StageError) -> PipelineError {
    PipelineError::Stage { stage, source }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    fn running(results: Vec<(Stage, fn() -> StageResult)>) -> RunningPipeline {
        let threads = results
            .into_iter()
            .map(|(stage, body)| (stage, thread::spawn(body)))
            .collect();
        RunningPipeline {
            threads,
            stop: StopHandle::default(),
        }
    }

    fn ok() -> StageResult {
        Ok(StageOutcome::default())
    }

    #[test]
    fn join_reports_counts_from_the_alerts_stage() {
        let alerts: fn() -> StageResult = || {
            let mut outcome = StageOutcome {
                frames: 2,
                alerts: 1,
                ..StageOutcome::default()
            };
            outcome.end_to_end.record(Duration::from_millis(3));
            Ok(outcome)
        };
        let mut stages: Vec<(Stage, fn() -> StageResult)> = Stage::ALL[..4]
            .iter()
            .map(|&s| (s, ok as fn() -> StageResult))
            .collect();
        stages.push((Stage::Alerts, alerts));
        let report = running(stages).join().unwrap();
        assert_eq!(
            (report.frames, report.alerts, report.aux_readings),
            (2, 1, 0)
        );
        assert_eq!(report.latency.stages.len(), 5);
        assert_eq!(report.latency.end_to_end.count, 1);
    }

    #[test]
    fn join_returns_the_first_failure_in_pipeline_order() {
        let panics: fn() -> StageResult = || panic!("test panic");
        let fails: fn() -> StageResult = || {
            Err(PipelineError::Stage {
                stage: Stage::Mapping,
                source: StageError("boom".into()),
            })
        };
        let stages = vec![
            (Stage::Source, ok as fn() -> StageResult),
            (Stage::Dsp, panics),
            (Stage::Mapping, fails),
        ];
        assert!(matches!(
            running(stages).join(),
            Err(PipelineError::Panicked { stage: Stage::Dsp })
        ));
    }
}
