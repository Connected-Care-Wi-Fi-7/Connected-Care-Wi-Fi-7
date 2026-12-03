#![doc = include_str!("../../../docs/PIPELINE.md")]
#![forbid(unsafe_code)]

pub mod factory;
pub mod fakes;
pub mod metrics;
pub mod pipeline;
mod stages;

pub use factory::{BuildStagesError, build_stages};
pub use fakes::{
    FakeAlertRules, FakeAlertSink, FakeAuxSensor, FakeCsiSource, FakeFallClassifier, FakeOptions,
    FakeOptionsError, SharedAlerts, fake_dsp, fake_mapping,
};
pub use metrics::{LatencyRecorder, LatencyReport, LatencySummary, SAMPLE_WINDOW, Stage};
pub use pipeline::{
    AlertRules, DspStage, MappingOutput, MappingStage, PipelineError, PipelineOptions,
    PipelineOutput, PipelineReport, RunningPipeline, StageError, Stages, StopHandle, spawn,
};
