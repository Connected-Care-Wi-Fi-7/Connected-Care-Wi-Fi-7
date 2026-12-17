//! The headless binary runs a config file and prints the latency report.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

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

/// A copy of the demo config in a fresh temp directory, with its inputs
/// pointing back at the repository and its logs in that directory, so the
/// test leaves the checkout's `logs/` alone.
fn demo_config_in(dir: &Path) -> PathBuf {
    let config_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config");
    let text = fs::read_to_string(config_dir.join("demo.example.toml")).unwrap();
    let rewritten: Vec<String> = text
        .lines()
        .map(|line| {
            let Some((key, value)) = line.split_once(" = \"") else {
                return line.to_owned();
            };
            let path = match key {
                "scene" | "space" | "layout" | "alerts" => {
                    config_dir.join(&value[..value.len() - 1])
                }
                "alert_log" | "undelivered_log" => dir.join(format!("{key}.jsonl")),
                _ => return line.to_owned(),
            };
            format!("{key} = '{}'", path.display())
        })
        .collect();
    let config = dir.join("demo.toml");
    fs::write(&config, rewritten.join("\n")).unwrap();
    config
}

#[test]
fn demo_config_runs_the_real_stages_and_reports_the_position_error() {
    let dir = std::env::temp_dir().join(format!("cc-pipeline-binary-demo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let config = demo_config_in(&dir);
    let output = Command::new(BIN)
        .arg(&config)
        .args(["--frames", "600"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("frames: 600"), "{stdout}");
    assert!(
        stdout.contains("dsp") && stdout.contains("mapping"),
        "{stdout}"
    );
    assert!(
        stdout.contains("position error to the nearest scripted occupant: mean"),
        "{stdout}"
    );
    assert!(stdout.contains("simulator-verified"), "{stdout}");
    assert!(stdout.contains("zone entry"), "{stdout}");
    let logged = fs::read_to_string(dir.join("alert_log.jsonl")).unwrap();
    assert!(logged.lines().count() >= 1, "{logged}");
    let _ = fs::remove_dir_all(&dir);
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
