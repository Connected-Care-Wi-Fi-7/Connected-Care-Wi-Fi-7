//! Frames flow through every stage in order and without loss.

mod common;

use cc_pipeline::{PipelineOptions, PipelineOutput, Stage, spawn};

#[test]
fn frames_arrive_in_order_without_loss() {
    let (stages, alerts) = common::fake_stages(&common::options(500, 50));
    let options = PipelineOptions {
        channel_capacity: 4,
        ..PipelineOptions::default()
    };
    let (pipeline, outputs) = spawn(stages, options).unwrap();

    let mut seqs = Vec::new();
    let mut timestamps = Vec::new();
    let mut alert_outputs = 0;
    for output in outputs {
        match output {
            PipelineOutput::Frame { seq, occupancy, .. } => {
                seqs.push(seq);
                timestamps.push(occupancy.timestamp);
            }
            PipelineOutput::Alert(_) => alert_outputs += 1,
        }
    }
    let report = pipeline.join().unwrap();

    assert_eq!(seqs, (0..500).collect::<Vec<_>>());
    assert!(timestamps.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(alert_outputs, 10);
    let ids: Vec<u64> = alerts.lock().unwrap().iter().map(|a| a.id).collect();
    assert_eq!(ids, (1..=10).collect::<Vec<_>>());
    assert_eq!((report.frames, report.alerts), (500, 10));
    for stage in Stage::ALL {
        let (_, summary) = report
            .latency
            .stages
            .iter()
            .find(|(s, _)| *s == stage)
            .unwrap();
        assert_eq!(summary.count, 500, "{stage}");
    }
    assert_eq!(report.latency.end_to_end.count, 500);
    assert_eq!(report.latency.alert_end_to_end.count, 10);
}
