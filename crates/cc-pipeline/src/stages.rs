//! The loop each stage thread runs.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use cc_core::{AlertSink, AuxSensor, CsiFrame, CsiPoll, CsiSource, FallEvent};

use crate::{
    metrics::{LatencyRecorder, Stage},
    pipeline::{
        AlertRules, IngestClock, MappingOutput, PipelineError, PipelineOutput, StageTimings,
    },
};

/// A frame or stage result travelling between stages.
pub(crate) struct Timed<T> {
    /// Sequence number assigned by the source.
    pub(crate) seq: u64,
    /// When the source received the frame.
    pub(crate) ingested_at: Instant,
    /// Time the frame has spent in each stage so far.
    pub(crate) timings: StageTimings,
    /// The stage result.
    pub(crate) item: T,
}

/// What a stage thread hands back when it is joined.
#[derive(Debug, Default)]
pub(crate) struct StageOutcome {
    pub(crate) latency: LatencyRecorder,
    pub(crate) end_to_end: LatencyRecorder,
    pub(crate) alert_end_to_end: LatencyRecorder,
    pub(crate) frames: u64,
    pub(crate) alerts: u64,
    pub(crate) alerts_failed: u64,
    pub(crate) aux_readings: u64,
    pub(crate) aux_failed: u64,
    pub(crate) last_alert_error: Option<String>,
    pub(crate) last_aux_error: Option<String>,
}

/// The result of one stage thread.
pub(crate) type StageResult = Result<StageOutcome, PipelineError>;

/// Polls the source until end of stream, a stop request or a gone consumer.
pub(crate) fn run_source(
    mut source: Box<dyn CsiSource>,
    tx: SyncSender<Timed<CsiFrame>>,
    stop: &AtomicBool,
    idle_poll: Duration,
) -> StageResult {
    let mut outcome = StageOutcome::default();
    let mut seq = 0;
    while !stop.load(Ordering::Relaxed) {
        let polled_at = Instant::now();
        match source.poll_frame().map_err(PipelineError::Source)? {
            CsiPoll::Frame(item) => {
                let ingested_at = Instant::now();
                outcome.latency.record(ingested_at - polled_at);
                if tx
                    .send(Timed {
                        seq,
                        ingested_at,
                        timings: StageTimings::default(),
                        item,
                    })
                    .is_err()
                {
                    break;
                }
                seq += 1;
            }
            CsiPoll::Pending => thread::sleep(idle_poll),
            CsiPoll::EndOfStream => break,
        }
    }
    Ok(outcome)
}

/// Runs `work` on every item until the input closes or the output's consumer is gone.
pub(crate) fn run_stage<I, O>(
    stage: Stage,
    rx: Receiver<Timed<I>>,
    tx: SyncSender<Timed<O>>,
    mut work: impl FnMut(I) -> Result<O, PipelineError>,
) -> StageResult {
    let mut outcome = StageOutcome::default();
    for Timed {
        seq,
        ingested_at,
        mut timings,
        item,
    } in rx
    {
        let started = Instant::now();
        let item = work(item)?;
        let elapsed = started.elapsed();
        outcome.latency.record(elapsed);
        timings.set(stage, elapsed);
        if tx
            .send(Timed {
                seq,
                ingested_at,
                timings,
                item,
            })
            .is_err()
        {
            break;
        }
    }
    Ok(outcome)
}

/// Applies the alert rules, publishes alerts, polls the auxiliary sensor and
/// sends each frame, then its alerts, to the output channel.
pub(crate) fn run_alerts(
    rx: Receiver<Timed<(MappingOutput, Vec<FallEvent>)>>,
    out: SyncSender<PipelineOutput>,
    mut rules: AlertRules,
    mut aux: Box<dyn AuxSensor>,
    mut sink: Box<dyn AlertSink>,
    ingest_clock: Option<IngestClock>,
) -> StageResult {
    let mut outcome = StageOutcome::default();
    for Timed {
        seq,
        ingested_at,
        mut timings,
        item: (mapped, events),
    } in rx
    {
        let started = Instant::now();
        if let Some(clock) = &ingest_clock {
            clock.set(ingested_at);
        }
        let alerts = rules(&mapped.tracks, &events).map_err(|source| PipelineError::Stage {
            stage: Stage::Alerts,
            source,
        })?;
        let mut delivered = 0_u64;
        for alert in &alerts {
            // A failed publish must not stop fall detection, so it is counted
            // and the alert still goes to the output channel. Retrying is #42.
            match sink.publish(alert) {
                Ok(()) => delivered += 1,
                Err(error) => {
                    outcome.alerts_failed += 1;
                    outcome.last_alert_error = Some(error.to_string());
                }
            }
        }
        // Stop the clock at the publish, before the aux poll and the output
        // sends, so neither a slow sensor nor a slow viewer can inflate it.
        let elapsed = ingested_at.elapsed();
        // Polled after publishing, and a failure is only counted, so a faulty
        // sensor can neither delay nor stop fall alerts.
        match aux.poll_reading() {
            Ok(Some(_)) => outcome.aux_readings += 1,
            Ok(None) => {}
            Err(error) => {
                outcome.aux_failed += 1;
                outcome.last_aux_error = Some(error.to_string());
            }
        }
        timings.alerts = started.elapsed();
        timings.end_to_end = elapsed;
        outcome.latency.record(timings.alerts);
        let raised = alerts.len() as u64;
        // A send fails only once the receiver is dropped; outputs are then discarded.
        let frame = PipelineOutput::Frame {
            seq,
            occupancy: mapped.occupancy,
            tracks: mapped.tracks,
            ingested_at,
            diagnostics: mapped.diagnostics,
            timings,
        };
        let _ = out.send(frame);
        for alert in alerts {
            let _ = out.send(PipelineOutput::Alert(alert));
        }
        outcome.end_to_end.record(elapsed);
        // Only frames whose alerts reached the sink count as delivered.
        if delivered > 0 {
            outcome.alert_end_to_end.record(elapsed);
        }
        outcome.frames += 1;
        outcome.alerts += raised;
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::sync_channel;

    use cc_core::FallEvent;

    use super::*;
    use crate::fakes::{FakeAlertRules, FakeAlertSink, FakeAuxSensor, FakeCsiSource, FakeOptions};
    use crate::{Stage, StageError, fake_mapping};

    fn timed<T>(seq: u64, item: T) -> Timed<T> {
        Timed {
            seq,
            ingested_at: Instant::now(),
            timings: StageTimings::default(),
            item,
        }
    }

    #[test]
    fn each_stage_records_its_own_time_on_the_frame() {
        let (in_tx, in_rx) = sync_channel(1);
        let (out_tx, out_rx) = sync_channel(1);
        in_tx.send(timed(0, 0_u64)).unwrap();
        drop(in_tx);
        run_stage(Stage::Mapping, in_rx, out_tx, |x: u64| {
            thread::sleep(Duration::from_millis(5));
            Ok(x)
        })
        .unwrap();
        let timings = out_rx.recv().unwrap().timings;
        assert!(timings.mapping >= Duration::from_millis(5));
        assert_eq!(timings.dsp, Duration::ZERO);
        assert_eq!(timings.get(Stage::Mapping), Some(timings.mapping));
        assert_eq!(timings.get(Stage::Source), None);
    }

    #[test]
    fn alerts_stage_sets_the_ingest_clock_and_frame_timings() {
        let mut source = FakeCsiSource::new(&FakeOptions::default()).unwrap();
        let Ok(cc_core::CsiPoll::Frame(raw)) = source.poll_frame() else {
            panic!("expected a frame");
        };
        let frame = crate::fake_dsp(source.session(), raw).unwrap();
        let mut mapped = fake_mapping(&frame).unwrap();
        mapped.diagnostics.motion_energy = Some(0.25);
        let (tx, rx) = sync_channel(1);
        let item = timed(0, (mapped, Vec::new()));
        let ingested_at = item.ingested_at;
        tx.send(item).unwrap();
        drop(tx);
        let clock = IngestClock::default();
        let (out_tx, out_rx) = sync_channel(4);
        let mut rules = FakeAlertRules::new();
        run_alerts(
            rx,
            out_tx,
            Box::new(move |_, events| rules.apply(events)),
            Box::new(FakeAuxSensor),
            Box::new(FakeAlertSink::new()),
            Some(clock.clone()),
        )
        .unwrap();
        assert_eq!(clock.get(), Some(ingested_at));
        let Ok(PipelineOutput::Frame {
            diagnostics,
            timings,
            ..
        }) = out_rx.recv()
        else {
            panic!("expected a frame");
        };
        assert_eq!(diagnostics.motion_energy, Some(0.25));
        assert!(timings.end_to_end >= timings.alerts);
    }

    #[test]
    fn source_sends_numbered_frames_until_end_of_stream() {
        let options = FakeOptions {
            frame_count: 3,
            real_time: false,
            ..FakeOptions::default()
        };
        let source = Box::new(FakeCsiSource::new(&options).unwrap());
        let (tx, rx) = sync_channel(8);
        let outcome = run_source(source, tx, &AtomicBool::new(false), Duration::ZERO).unwrap();
        let seqs: Vec<u64> = rx.iter().map(|t| t.seq).collect();
        assert_eq!(seqs, [0, 1, 2]);
        assert_eq!(outcome.latency.summary().count, 3);
    }

    #[test]
    fn stage_forwards_in_order_and_stops_on_error() {
        let (in_tx, in_rx) = sync_channel(8);
        let (out_tx, out_rx) = sync_channel(8);
        for seq in 0..3 {
            in_tx.send(timed(seq, seq * 10)).unwrap();
        }
        drop(in_tx);
        let outcome = run_stage(Stage::Dsp, in_rx, out_tx, |x: u64| Ok(x + 1)).unwrap();
        let out: Vec<(u64, u64)> = out_rx.iter().map(|t| (t.seq, t.item)).collect();
        assert_eq!(out, [(0, 1), (1, 11), (2, 21)]);
        assert_eq!(outcome.latency.summary().count, 3);

        let (in_tx, in_rx) = sync_channel(1);
        let (out_tx, _out_rx) = sync_channel::<Timed<u64>>(1);
        in_tx.send(timed(0, 0_u64)).unwrap();
        let failed = run_stage(Stage::Dsp, in_rx, out_tx, |_| {
            Err(PipelineError::Stage {
                stage: Stage::Dsp,
                source: StageError("boom".into()),
            })
        });
        assert!(matches!(
            failed,
            Err(PipelineError::Stage {
                stage: Stage::Dsp,
                ..
            })
        ));
    }

    #[test]
    fn rules_receive_the_frame_tracks() {
        let mut source = FakeCsiSource::new(&FakeOptions::default()).unwrap();
        let Ok(cc_core::CsiPoll::Frame(raw)) = source.poll_frame() else {
            panic!("expected a frame");
        };
        let frame = crate::fake_dsp(source.session(), raw).unwrap();
        let mapped = fake_mapping(&frame).unwrap();
        let expected: Vec<u64> = mapped.tracks.iter().map(|t| t.id).collect();
        let (tx, rx) = sync_channel(1);
        tx.send(timed(0, (mapped, Vec::new()))).unwrap();
        drop(tx);
        let (out_tx, _out_rx) = sync_channel(4);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = std::sync::Arc::clone(&seen);
        run_alerts(
            rx,
            out_tx,
            Box::new(move |tracks, _| {
                record.lock().unwrap().extend(tracks.iter().map(|t| t.id));
                Ok(Vec::new())
            }),
            Box::new(FakeAuxSensor),
            Box::new(FakeAlertSink::new()),
            None,
        )
        .unwrap();
        assert_eq!(*seen.lock().unwrap(), expected);
    }

    #[test]
    fn end_to_end_excludes_a_slow_output_reader() {
        let mut source = FakeCsiSource::new(&FakeOptions::default()).unwrap();
        let Ok(cc_core::CsiPoll::Frame(raw)) = source.poll_frame() else {
            panic!("expected a frame");
        };
        let frame = crate::fake_dsp(source.session(), raw).unwrap();
        let mapped = fake_mapping(&frame).unwrap();
        let (tx, rx) = sync_channel(1);
        tx.send(timed(0, (mapped, Vec::new()))).unwrap();
        drop(tx);
        // A rendezvous channel: the send blocks until the slow reader takes it.
        // The reader's delay is far above the bound so a busy CI host cannot flake.
        let (out_tx, out_rx) = sync_channel(0);
        let reader = thread::spawn(move || {
            thread::sleep(Duration::from_millis(1_000));
            out_rx.iter().count()
        });
        let mut rules = FakeAlertRules::new();
        let outcome = run_alerts(
            rx,
            out_tx,
            Box::new(move |_, events| rules.apply(events)),
            Box::new(FakeAuxSensor),
            Box::new(FakeAlertSink::new()),
            None,
        )
        .unwrap();
        assert_eq!(reader.join().unwrap(), 1);
        let max = outcome.end_to_end.summary().max.unwrap();
        assert!(max < Duration::from_millis(500), "{max:?}");
    }

    /// An aux sensor that takes a long time to answer each poll.
    struct SlowAuxSensor;

    impl AuxSensor for SlowAuxSensor {
        fn poll_reading(&mut self) -> Result<Option<cc_core::AuxReading>, cc_core::AuxSensorError> {
            thread::sleep(Duration::from_millis(1_000));
            Ok(None)
        }
    }

    #[test]
    fn end_to_end_excludes_a_slow_aux_sensor() {
        let mut source = FakeCsiSource::new(&FakeOptions::default()).unwrap();
        let Ok(cc_core::CsiPoll::Frame(raw)) = source.poll_frame() else {
            panic!("expected a frame");
        };
        let frame = crate::fake_dsp(source.session(), raw).unwrap();
        let mapped = fake_mapping(&frame).unwrap();
        let (tx, rx) = sync_channel(1);
        tx.send(timed(0, (mapped, Vec::new()))).unwrap();
        drop(tx);
        let (out_tx, out_rx) = sync_channel(4);
        let mut rules = FakeAlertRules::new();
        let outcome = run_alerts(
            rx,
            out_tx,
            Box::new(move |_, events| rules.apply(events)),
            Box::new(SlowAuxSensor),
            Box::new(FakeAlertSink::new()),
            None,
        )
        .unwrap();
        assert_eq!(out_rx.iter().count(), 1);
        // The sensor's delay is far above the bound so a busy CI host cannot flake.
        let max = outcome.end_to_end.summary().max.unwrap();
        assert!(max < Duration::from_millis(500), "{max:?}");
    }

    #[test]
    fn alerts_stage_publishes_counts_and_times_alerting_frames() {
        let mut source = FakeCsiSource::new(&FakeOptions::default()).unwrap();
        let Ok(cc_core::CsiPoll::Frame(raw)) = source.poll_frame() else {
            panic!("expected a frame");
        };
        let frame = crate::fake_dsp(source.session(), raw).unwrap();
        let mapped = fake_mapping(&frame).unwrap();
        let event = FallEvent {
            timestamp: 0,
            track_id: Some(1),
        };
        let (tx, rx) = sync_channel(4);
        let first = timed(0, (mapped.clone(), vec![event]));
        let first_ingested_at = first.ingested_at;
        tx.send(first).unwrap();
        tx.send(timed(1, (mapped, Vec::new()))).unwrap();
        drop(tx);
        let sink = FakeAlertSink::new();
        let published = sink.alerts();
        let mut rules = FakeAlertRules::new();
        let (out_tx, out_rx) = sync_channel(8);
        let outcome = run_alerts(
            rx,
            out_tx,
            Box::new(move |_, events| rules.apply(events)),
            Box::new(FakeAuxSensor),
            Box::new(sink),
            None,
        )
        .unwrap();
        assert_eq!(
            (outcome.frames, outcome.alerts, outcome.aux_readings),
            (2, 1, 0)
        );
        assert_eq!(outcome.end_to_end.summary().count, 2);
        assert_eq!(outcome.alert_end_to_end.summary().count, 1);
        assert_eq!(published.lock().unwrap().len(), 1);
        let outputs: Vec<PipelineOutput> = out_rx.iter().collect();
        let kinds: Vec<bool> = outputs
            .iter()
            .map(|o| matches!(o, PipelineOutput::Frame { .. }))
            .collect();
        assert_eq!(kinds, [true, false, true]);
        assert!(matches!(
            outputs[0],
            PipelineOutput::Frame { ingested_at, .. } if ingested_at == first_ingested_at
        ));
    }
}
