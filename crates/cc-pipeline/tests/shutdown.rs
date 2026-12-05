//! The pipeline shuts down cleanly on end of stream, on stop and on failure.

mod common;

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use cc_core::{
    Alert, AlertSink, AlertSinkError, AuxReading, AuxSensor, AuxSensorError, CsiPoll, CsiSession,
    CsiSource, CsiSourceError,
};
use cc_pipeline::{
    FakeCsiSource, FakeOptions, PipelineError, PipelineOptions, PipelineReport, RunningPipeline,
    Stage, StageError, spawn,
};

/// Joins on a helper thread so that a hang fails the test instead of blocking CI.
fn join_within(
    pipeline: RunningPipeline,
    limit: Duration,
) -> Result<PipelineReport, PipelineError> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        // The receiver is gone only if the test already timed out.
        let _ = tx.send(pipeline.join());
    });
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| panic!("pipeline did not finish within {limit:?}"))
}

/// A live source that never has a frame ready.
struct PendingSource(CsiSession);

impl CsiSource for PendingSource {
    fn session(&self) -> &CsiSession {
        &self.0
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        Ok(CsiPoll::Pending)
    }
}

/// A source that yields one frame and then fails.
struct FailingSource(FakeCsiSource, u32);

impl CsiSource for FailingSource {
    fn session(&self) -> &CsiSession {
        self.0.session()
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        self.1 += 1;
        if self.1 >= 2 {
            return Err(CsiSourceError::ReadFailed {
                source: "test read failure".into(),
            });
        }
        self.0.poll_frame()
    }
}

/// A live source that yields one frame and then never has another ready.
struct OneThenPending(FakeCsiSource, bool);

impl CsiSource for OneThenPending {
    fn session(&self) -> &CsiSession {
        self.0.session()
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        if self.1 {
            return Ok(CsiPoll::Pending);
        }
        self.1 = true;
        self.0.poll_frame()
    }
}

/// A sink that rejects every alert.
struct FailingSink;

impl AlertSink for FailingSink {
    fn publish(&mut self, _alert: &Alert) -> Result<(), AlertSinkError> {
        Err(AlertSinkError::PublishFailed {
            source: "test publish failure".into(),
        })
    }
}

/// An auxiliary sensor that fails on every poll.
struct FailingAux;

impl AuxSensor for FailingAux {
    fn poll_reading(&mut self) -> Result<Option<AuxReading>, AuxSensorError> {
        Err(AuxSensorError::ReadFailed {
            source: "test aux failure".into(),
        })
    }
}

fn fake_source(options: &FakeOptions) -> FakeCsiSource {
    FakeCsiSource::new(options).unwrap()
}

#[test]
fn source_end_shuts_down_cleanly() {
    let (stages, _) = common::fake_stages(&common::options(20, 50));
    let (pipeline, outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let report = join_within(pipeline, Duration::from_secs(5)).unwrap();
    assert_eq!(report.frames, 20);
    assert_eq!(outputs.try_iter().count(), 20);
    assert!(matches!(
        outputs.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
}

#[test]
fn empty_source_reports_zero_frames() {
    let (stages, _) = common::fake_stages(&common::options(0, 50));
    let (pipeline, _outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let report = join_within(pipeline, Duration::from_secs(5)).unwrap();
    assert_eq!(report.frames, 0);
    assert!(report.to_string().contains('-'), "{report}");
}

#[test]
fn stop_handle_ends_a_pending_source() {
    let (mut stages, _) = common::fake_stages(&common::options(1, 50));
    let session = stages.source.session().clone();
    stages.source = Box::new(PendingSource(session));
    let (pipeline, _outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    thread::sleep(Duration::from_millis(50));
    let stopped_at = Instant::now();
    pipeline.stop_handle().stop();
    let report = join_within(pipeline, Duration::from_secs(1)).unwrap();
    assert_eq!(report.frames, 0);
    assert!(stopped_at.elapsed() < Duration::from_secs(1));
}

#[test]
fn stage_error_stops_pipeline_and_names_stage() {
    let (mut stages, _) = common::fake_stages(&common::options(100, 50));
    let mut calls = 0;
    stages.mapping = Box::new(move |frame| {
        calls += 1;
        if calls == 4 {
            return Err(StageError("mapping failed".into()));
        }
        cc_pipeline::fake_mapping(frame)
    });
    let (pipeline, _outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let result = join_within(pipeline, Duration::from_secs(5));
    assert!(
        matches!(
            result,
            Err(PipelineError::Stage {
                stage: Stage::Mapping,
                ..
            })
        ),
        "{result:?}"
    );
}

#[test]
fn stage_panic_is_reported() {
    let (mut stages, _) = common::fake_stages(&common::options(10, 50));
    stages.dsp = Box::new(|_, _| panic!("test dsp panic"));
    let (pipeline, _outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let result = join_within(pipeline, Duration::from_secs(5));
    assert!(
        matches!(result, Err(PipelineError::Panicked { stage: Stage::Dsp })),
        "{result:?}"
    );
}

#[test]
fn stage_error_stops_a_pending_source_without_a_stop_request() {
    let options = common::options(10, 50);
    let (mut stages, _) = common::fake_stages(&options);
    stages.source = Box::new(OneThenPending(fake_source(&options), false));
    stages.dsp = Box::new(|_, _| Err(StageError("dsp failed".into())));
    let (pipeline, _outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let result = join_within(pipeline, Duration::from_secs(1));
    assert!(
        matches!(
            result,
            Err(PipelineError::Stage {
                stage: Stage::Dsp,
                ..
            })
        ),
        "{result:?}"
    );
}

#[test]
fn stage_panic_stops_a_pending_source_without_a_stop_request() {
    let options = common::options(10, 50);
    let (mut stages, _) = common::fake_stages(&options);
    stages.source = Box::new(OneThenPending(fake_source(&options), false));
    stages.dsp = Box::new(|_, _| panic!("test dsp panic"));
    let (pipeline, _outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let result = join_within(pipeline, Duration::from_secs(1));
    assert!(
        matches!(result, Err(PipelineError::Panicked { stage: Stage::Dsp })),
        "{result:?}"
    );
}

#[test]
fn source_error_is_reported() {
    let options = common::options(10, 50);
    let (mut stages, _) = common::fake_stages(&options);
    stages.source = Box::new(FailingSource(fake_source(&options), 0));
    let (pipeline, _outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let result = join_within(pipeline, Duration::from_secs(5));
    assert!(
        matches!(result, Err(PipelineError::Source(_))),
        "{result:?}"
    );
}

#[test]
fn sink_failure_is_counted_and_the_pipeline_keeps_running() {
    let (mut stages, _) = common::fake_stages(&common::options(200, 50));
    stages.sink = Box::new(FailingSink);
    let (pipeline, outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    // Draining ends when the alerts stage exits, so a stall would hang here;
    // join_within below still bounds the run.
    let alert_outputs = outputs
        .iter()
        .filter(|o| matches!(o, cc_pipeline::PipelineOutput::Alert(_)))
        .count();
    let report = join_within(pipeline, Duration::from_secs(5)).unwrap();
    assert_eq!(
        (report.frames, report.alerts, report.alerts_failed),
        (200, 4, 4)
    );
    assert_eq!(alert_outputs, 4);
    let reason = report.last_alert_error.as_deref().unwrap_or_default();
    assert!(reason.contains("test publish failure"), "{reason:?}");
    // Undelivered alerts must not count towards alert delivery latency.
    assert_eq!(report.latency.alert_end_to_end.count, 0);
    assert_eq!(report.latency.end_to_end.count, 200);
}

#[test]
fn aux_failure_is_counted_and_alerts_are_still_published() {
    let (mut stages, alerts) = common::fake_stages(&common::options(200, 50));
    stages.aux = Box::new(FailingAux);
    let (pipeline, outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    drop(outputs);
    let report = join_within(pipeline, Duration::from_secs(5)).unwrap();
    assert_eq!(
        (report.frames, report.alerts, report.aux_failed),
        (200, 4, 200)
    );
    let reason = report.last_aux_error.as_deref().unwrap_or_default();
    assert!(reason.contains("test aux failure"), "{reason:?}");
    assert_eq!(alerts.lock().unwrap().len(), 4);
}

#[test]
fn dropped_output_receiver_does_not_stall() {
    let (stages, alerts) = common::fake_stages(&common::options(200, 50));
    let (pipeline, outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    drop(outputs);
    let report = join_within(pipeline, Duration::from_secs(5)).unwrap();
    assert_eq!(report.frames, 200);
    assert_eq!(alerts.lock().unwrap().len(), 4);
}
