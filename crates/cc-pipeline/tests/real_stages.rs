//! The real DSP, mapping and alert stages run end to end on the simulator.
//! Every figure here is simulator-verified.

use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use cc_alerts::AlertsConfig;
use cc_core::{Alert, AlertKind};
use cc_mapping::SpaceConfig;
use cc_pipeline::{
    FakeAlertSink, FakeOptions, HeightSource, PipelineOutput, RealStagesInputs,
    parse_pipeline_config, real_stage_source, spawn_real_stages,
};
use cc_sim::{RadioLayout, Scene};

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

/// Runs a scene at 200 Hz and returns its frames, its alerts and the number
/// of lines in the alert log.
fn run(scene: &str) -> (Vec<PipelineOutput>, Vec<Alert>, usize) {
    // Tests run in parallel, so each run gets its own directory.
    static RUN: AtomicUsize = AtomicUsize::new(0);
    let run = RUN.fetch_add(1, Ordering::Relaxed);
    let logs = std::env::temp_dir().join(format!("cc-pipeline-real-{}-{run}", std::process::id()));
    let _ = fs::remove_dir_all(&logs);
    let inputs = RealStagesInputs {
        layout: RadioLayout::load(repo("crates/cc-sim/layouts/demo-two-antenna.toml")).unwrap(),
        alerts: AlertsConfig::load(repo("config/alerts.example.toml")).unwrap(),
        reflector_height_m: None,
        alert_log: logs.join("alerts.jsonl"),
        undelivered_log: logs.join("undelivered.jsonl"),
    };
    let scene_path = repo(&format!("crates/cc-sim/scenes/{scene}.toml"));
    let source =
        real_stage_source(Scene::load(scene_path).unwrap(), 200, 42, &inputs.layout).unwrap();
    let plugins = "csi_source = 'fake'\nfall_classifier = 'threshold'\naux_sensor = 'fake'\nalert_sink = 'fake'\n";
    let (pipeline, outputs) = spawn_real_stages(
        &parse_pipeline_config(plugins).unwrap().0,
        &FakeOptions::default(),
        source,
        &SpaceConfig::load(repo("config/space.example.toml")).unwrap(),
        &inputs,
        Box::new(FakeAlertSink::new()),
        None,
    )
    .unwrap();
    let (alerts, frames): (Vec<_>, Vec<_>) = outputs
        .into_iter()
        .partition(|output| matches!(output, PipelineOutput::Alert(_)));
    let alerts = alerts
        .into_iter()
        .filter_map(|output| match output {
            PipelineOutput::Alert(alert) => Some(alert),
            PipelineOutput::Frame { .. } => None,
        })
        .collect();
    assert_eq!(pipeline.join().unwrap().frames as usize, frames.len());
    let logged = fs::read_to_string(&inputs.alert_log)
        .unwrap()
        .lines()
        .count();
    fs::remove_dir_all(&logs).unwrap();
    (frames, alerts, logged)
}

#[test]
fn walk_produces_estimated_tracks_near_the_scripted_position() {
    let (frames, _, _) = run("walk");
    assert_eq!(frames.len(), 800);
    let mut errors = Vec::new();
    for frame in &frames {
        let PipelineOutput::Frame {
            tracks,
            diagnostics,
            timings,
            ..
        } = frame
        else {
            unreachable!()
        };
        assert_eq!(diagnostics.ground_truth.len(), 1);
        assert_eq!(diagnostics.height_source, HeightSource::Scripted);
        assert!(timings.end_to_end > timings.dsp);
        if let [track] = tracks.as_slice() {
            assert_eq!(track.position.z, Some(1.75), "scripted body height");
            assert_eq!(diagnostics.reflections.len(), 1);
            let truth = &diagnostics.ground_truth[0].position;
            errors.push((track.position.x - truth.x).hypot(track.position.y - truth.y));
        }
    }
    // Most frames have a reflection once the history has warmed up.
    assert!(errors.len() > 400, "{} estimates", errors.len());
    let mean = errors.iter().sum::<f64>() / errors.len() as f64;
    assert!(mean < 0.25, "mean error {mean} m");
}

#[test]
fn fall_raises_one_possible_fall_and_logs_every_alert() {
    let (_, alerts, logged) = run("fall");
    let falls: Vec<_> = alerts
        .iter()
        .filter(|a| matches!(a.kind, AlertKind::PossibleFall))
        .collect();
    assert_eq!(falls.len(), 1, "{alerts:?}");
    assert_eq!(falls[0].track_id, Some(1));
    assert_eq!(logged, alerts.len());
}

#[test]
fn walking_into_a_zone_raises_a_zone_entry() {
    let (_, alerts, _) = run("walk");
    let zones: Vec<_> = alerts
        .iter()
        .filter(|a| matches!(a.kind, AlertKind::ZoneEntry))
        .map(|a| a.zone_id)
        .collect();
    // walk.toml starts in the Doorway zone (id 1) and ends in the Bed zone (id 2).
    assert!(zones.contains(&Some(2)), "{alerts:?}");
}
