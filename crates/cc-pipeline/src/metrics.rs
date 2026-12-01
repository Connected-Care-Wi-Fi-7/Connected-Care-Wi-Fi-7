//! Latency recording and reporting for the pipeline stages.

use std::fmt;

/// One stage of the pipeline, in pipeline order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Polls the CSI source.
    Source,
    /// Turns raw CSI into processed frames.
    Dsp,
    /// Turns processed frames into occupancy and tracks.
    Mapping,
    /// Runs the fall classifier.
    Classifier,
    /// Applies alert rules, polls the auxiliary sensor and publishes alerts.
    Alerts,
}

impl Stage {
    /// Every stage, in pipeline order.
    pub const ALL: [Stage; 5] = [
        Stage::Source,
        Stage::Dsp,
        Stage::Mapping,
        Stage::Classifier,
        Stage::Alerts,
    ];
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Stage::Source => "source",
            Stage::Dsp => "dsp",
            Stage::Mapping => "mapping",
            Stage::Classifier => "classifier",
            Stage::Alerts => "alerts",
        })
    }
}
