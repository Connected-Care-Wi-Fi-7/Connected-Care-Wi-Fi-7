//! The headless binary runs a config file and prints the latency report.

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_cc-pipeline");
const EXAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../config/plugins.example.toml"
);

#[test]
fn binary_runs_example_config_and_prints_latency() {
    let output = Command::new(BIN)
        .args([EXAMPLE, "--frames", "30"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("frames: 30"), "{stdout}");
    assert!(stdout.contains("end-to-end"), "{stdout}");
}

#[test]
fn demo_config_runs_the_real_stages_and_reports_the_position_error() {
    let config = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/demo.example.toml"
    );
    let output = Command::new(BIN)
        .args([config, "--frames", "600"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("frames: 600"), "{stdout}");
    assert!(
        stdout.contains("dsp") && stdout.contains("mapping"),
        "{stdout}"
    );
    assert!(stdout.contains("position error: mean"), "{stdout}");
    assert!(stdout.contains("simulator-verified"), "{stdout}");
    assert!(stdout.contains("zone entry"), "{stdout}");
}

#[test]
fn binary_rejects_missing_config() {
    let output = Command::new(BIN)
        .arg("does/not/exist.toml")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!output.stderr.is_empty());
}

#[test]
fn binary_rejects_bad_arguments() {
    for args in [
        &[][..],
        &[EXAMPLE, "--frames"],
        &[EXAMPLE, "--frames", "x"],
        &[EXAMPLE, EXAMPLE],
    ] {
        let output = Command::new(BIN).args(args).output().unwrap();
        assert!(!output.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("usage"), "{args:?}: {stderr}");
    }
}

#[test]
fn ground_truth_config_selects_simulator_mode_and_honours_the_frame_limit() {
    let config = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/ground-truth.example.toml"
    );
    let output = Command::new(BIN)
        .args([config, "--frames", "3"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("frames: 3"), "{stdout}");
    assert!(stdout.contains("simulator-verified"), "{stdout}");
    assert!(stdout.contains("unpaced replay"), "{stdout}");
}
