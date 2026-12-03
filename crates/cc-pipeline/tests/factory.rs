//! The example plug-in config builds a pipeline that runs end to end.

use cc_core::PluginConfig;
use cc_pipeline::{FakeOptions, PipelineOptions, build_stages, spawn};

const EXAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../config/plugins.example.toml"
);

#[test]
fn example_config_builds_a_runnable_pipeline() {
    let config = PluginConfig::load(EXAMPLE).unwrap();
    let fakes = FakeOptions {
        frame_count: 30,
        real_time: false,
        ..FakeOptions::default()
    };
    let stages = build_stages(&config, &fakes).unwrap();
    let (pipeline, outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    drop(outputs);
    assert_eq!(pipeline.join().unwrap().frames, 30);
}

#[test]
fn invalid_fake_options_are_rejected() {
    let config = PluginConfig::load(EXAMPLE).unwrap();
    let fakes = FakeOptions {
        frame_rate_hz: 0,
        ..FakeOptions::default()
    };
    assert!(build_stages(&config, &fakes).is_err());
}

#[test]
fn threshold_selection_builds_a_runnable_pipeline() {
    let contents = std::fs::read_to_string(EXAMPLE).unwrap().replace(
        "fall_classifier = \"fake\"",
        "fall_classifier = \"threshold\"",
    );
    let config = PluginConfig::from_toml(&contents).unwrap();
    let fakes = FakeOptions {
        frame_count: 30,
        real_time: false,
        ..FakeOptions::default()
    };
    let stages = build_stages(&config, &fakes).unwrap();
    let (pipeline, outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    drop(outputs);
    // The fake mapping reports no heights, so the stub raises no falls here.
    let report = pipeline.join().unwrap();
    assert_eq!(report.frames, 30);
}
