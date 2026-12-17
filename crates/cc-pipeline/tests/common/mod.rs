//! Helpers shared by the integration tests.
#![allow(dead_code)]

use cc_pipeline::{
    FakeAlertRules, FakeAlertSink, FakeAuxSensor, FakeCsiSource, FakeFallClassifier, FakeOptions,
    SharedAlerts, Stages, fake_dsp, fake_mapping,
};

/// Options for a fast, deterministic run.
pub fn options(frame_count: u64, fall_every: u64) -> FakeOptions {
    FakeOptions {
        frame_count,
        real_time: false,
        fall_every,
        ..FakeOptions::default()
    }
}

/// Builds every stage from fakes and returns the sink's alert handle.
pub fn fake_stages(options: &FakeOptions) -> (Stages, SharedAlerts) {
    let sink = FakeAlertSink::new();
    let alerts = sink.alerts();
    let mut rules = FakeAlertRules::new();
    let stages = Stages {
        source: Box::new(FakeCsiSource::new(options).unwrap()),
        dsp: Box::new(fake_dsp),
        mapping: Box::new(fake_mapping),
        classifier: Box::new(FakeFallClassifier::new(options.fall_every)),
        rules: Box::new(move |_, events| rules.apply(events)),
        aux: Box::new(FakeAuxSensor),
        sink: Box::new(sink),
        ingest_clock: None,
    };
    (stages, alerts)
}
