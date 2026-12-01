//! The loop each stage thread runs.
// `spawn` starts these loops on threads in the next change; until then only the tests call them.
#![cfg_attr(not(test), expect(dead_code, reason = "wired up by spawn"))]

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use cc_core::{CsiFrame, CsiPoll, CsiSource};

use crate::{metrics::LatencyRecorder, pipeline::PipelineError};

/// A frame or stage result travelling between stages.
pub(crate) struct Timed<T> {
    /// Sequence number assigned by the source.
    pub(crate) seq: u64,
    /// When the source received the frame.
    pub(crate) ingested_at: Instant,
    /// The stage result.
    pub(crate) item: T,
}

/// What a stage thread hands back when it is joined.
#[derive(Debug, Default)]
pub(crate) struct StageOutcome {
    pub(crate) latency: LatencyRecorder,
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
    rx: Receiver<Timed<I>>,
    tx: SyncSender<Timed<O>>,
    mut work: impl FnMut(I) -> Result<O, PipelineError>,
) -> StageResult {
    let mut outcome = StageOutcome::default();
    for Timed {
        seq,
        ingested_at,
        item,
    } in rx
    {
        let started = Instant::now();
        let item = work(item)?;
        outcome.latency.record(started.elapsed());
        if tx
            .send(Timed {
                seq,
                ingested_at,
                item,
            })
            .is_err()
        {
            break;
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::sync_channel;

    use super::*;
    use crate::fakes::{FakeCsiSource, FakeOptions};
    use crate::{Stage, StageError};

    fn timed<T>(seq: u64, item: T) -> Timed<T> {
        Timed {
            seq,
            ingested_at: Instant::now(),
            item,
        }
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
        let outcome = run_stage(in_rx, out_tx, |x: u64| Ok(x + 1)).unwrap();
        let out: Vec<(u64, u64)> = out_rx.iter().map(|t| (t.seq, t.item)).collect();
        assert_eq!(out, [(0, 1), (1, 11), (2, 21)]);
        assert_eq!(outcome.latency.summary().count, 3);

        let (in_tx, in_rx) = sync_channel(1);
        let (out_tx, _out_rx) = sync_channel::<Timed<u64>>(1);
        in_tx.send(timed(0, 0_u64)).unwrap();
        let failed = run_stage(in_rx, out_tx, |_| {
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
}
