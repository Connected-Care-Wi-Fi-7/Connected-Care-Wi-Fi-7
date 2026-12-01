//! Stage threads, channels and the running pipeline.

use std::{
    error::Error,
    fmt, io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use cc_core::{
    Alert, AlertSink, AlertSinkError, AuxSensor, AuxSensorError, CsiFrame, CsiSession, CsiSource,
    CsiSourceError, FallClassifier, FallClassifierError, FallEvent, OccupancyFrame, ProcessedFrame,
    Track,
};
use thiserror::Error;

use crate::metrics::{LatencyReport, Stage};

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
}

/// Turns one raw CSI frame into a processed frame.
pub type DspStage =
    Box<dyn FnMut(&CsiSession, CsiFrame) -> Result<ProcessedFrame, StageError> + Send>;

/// Turns one processed frame into occupancy and tracks.
pub type MappingStage = Box<dyn FnMut(&ProcessedFrame) -> Result<MappingOutput, StageError> + Send>;

/// Turns the fall events of one frame into alerts.
pub type AlertRules = Box<dyn FnMut(&[FallEvent]) -> Result<Vec<Alert>, StageError> + Send>;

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
    /// Alerts published to the sink.
    pub alerts: u64,
    /// Auxiliary sensor readings received.
    pub aux_readings: u64,
    /// Per-stage and end-to-end latency.
    pub latency: LatencyReport,
}

impl fmt::Display for PipelineReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "frames: {}", self.frames)?;
        writeln!(f, "alerts: {}", self.alerts)?;
        writeln!(f, "aux readings: {}", self.aux_readings)?;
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
    /// The alert sink failed.
    #[error("alert sink failed: {0}")]
    Sink(#[source] AlertSinkError),
    /// The auxiliary sensor failed.
    #[error("auxiliary sensor failed: {0}")]
    Aux(#[source] AuxSensorError),
    /// A stage thread panicked.
    #[error("{stage} stage panicked")]
    Panicked {
        /// The stage whose thread panicked.
        stage: Stage,
    },
}
