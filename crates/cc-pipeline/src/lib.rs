#![doc = include_str!("../../../docs/PIPELINE.md")]
#![forbid(unsafe_code)]

pub mod fakes;
pub mod metrics;

pub use fakes::{FakeCsiSource, FakeFallClassifier, FakeOptions, FakeOptionsError};
pub use metrics::{LatencyRecorder, LatencyReport, LatencySummary, SAMPLE_WINDOW, Stage};
