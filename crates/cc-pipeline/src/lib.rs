#![doc = include_str!("../../../docs/PIPELINE.md")]
#![forbid(unsafe_code)]

mod config;
mod delivery;
mod estimated;
pub mod factory;
pub mod fakes;
mod ground_truth;
pub mod metrics;
pub mod pipeline;
mod real_stages;
mod stages;

pub use config::{
    GroundTruthConfig, GroundTruthInputs, PipelineConfigError, PipelineConfigLoadError,
    RealStagesConfig, RealStagesInputs, load_pipeline_config, parse_pipeline_config,
};
pub use delivery::{DeliveryError, LoggedDelivery, alert_delivery};
pub use estimated::{ESTIMATED_TRACK_ID, EstimatedMapping};
pub use factory::{BuildStagesError, SpawnGroundTruthError, build_stages, spawn_ground_truth};
pub use fakes::{
    FakeAlertRules, FakeAlertSink, FakeAuxSensor, FakeCsiSource, FakeFallClassifier, FakeOptions,
    FakeOptionsError, SharedAlerts, fake_dsp, fake_mapping,
};
pub use ground_truth::{GroundTruthError, ground_truth_occupancy};
pub use metrics::{LatencyRecorder, LatencyReport, LatencySummary, SAMPLE_WINDOW, Stage};
pub use pipeline::{
    AlertRules, DspStage, FrameDiagnostics, HeightSource, IngestClock, MappingOutput, MappingStage,
    PipelineError, PipelineOptions, PipelineOutput, PipelineReport, RunningPipeline, StageError,
    StageTimings, Stages, StopHandle, spawn,
};
pub use real_stages::{
    Geometry, RealStagesError, SpawnRealStagesError, real_stage_source, spawn_real_stages,
};
