//! Measures alert latency in `cc-alerts` against the 250 ms end-to-end target
//! (`SPECIFICATION.md`, "End-to-End Alert Latency").
//!
//! A scripted scene, a person walking into a zone and then falling, runs
//! through the rules into the real file log sink. Each alert is timed from
//! when its event is handed to the engine until the sink has written it.
//! This covers `cc-alerts` only; the full pipeline figure comes with
//! `cc-pipeline` (#5) and the simulator (#10). Run with `--nocapture` to see
//! the numbers.

use std::time::{Duration, Instant};

use cc_alerts::{AlertEngine, AlertRules, FileLogSink, Zone};
use cc_core::{Alert, AlertSink, AlertSinkError, FallEvent, Position, Track};

const TARGET: Duration = Duration::from_millis(250);
const FRAME_NS: u64 = 100_000_000; // 10 frames per second

/// Wraps a sink and records when each alert was accepted.
struct Timed<S> {
    inner: S,
    accepted_at: Vec<Instant>,
}

impl<S: AlertSink> AlertSink for Timed<S> {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        self.inner.publish(alert)?;
        self.accepted_at.push(Instant::now());
        Ok(())
    }
}

/// A person walking along x at 0.5 m/s, starting outside the zone.
fn walker(frame: u64) -> Track {
    Track {
        id: 1,
        position: Position {
            x: 0.05 * frame as f64,
            y: 1.5,
            z: None,
        },
        timestamp: frame * FRAME_NS,
    }
}

#[test]
fn alerts_reach_the_sink_within_the_latency_target() {
    let path = std::env::temp_dir().join(format!("cc-alerts-latency-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let sink = Timed {
        inner: FileLogSink::open(&path).unwrap(),
        accepted_at: Vec::new(),
    };
    // Two zones along the walk, so the scene raises several entries.
    let zones = vec![
        Zone::new(1, "Door", [1.0, 1.0], [1.5, 2.0]).unwrap(),
        Zone::new(2, "Bed", [3.0, 1.0], [4.0, 2.0]).unwrap(),
    ];
    let mut engine = AlertEngine::new(AlertRules::new(zones).unwrap(), sink);

    let mut latencies = Vec::new();
    let mut measure = |engine: &mut AlertEngine<Timed<FileLogSink>>, handed_at: Instant| {
        for accepted in engine.sink().accepted_at.iter().skip(latencies.len()) {
            latencies.push(accepted.duration_since(handed_at));
        }
    };
    for frame in 0..80 {
        let handed_at = Instant::now();
        assert!(engine.handle_tracks(&[walker(frame)]).is_empty());
        measure(&mut engine, handed_at);
    }
    let handed_at = Instant::now();
    let fall = FallEvent {
        timestamp: 80 * FRAME_NS,
        track_id: Some(1),
    };
    assert!(engine.handle_fall(&fall).is_none());
    measure(&mut engine, handed_at);
    let _ = std::fs::remove_file(&path);

    assert_eq!(latencies.len(), 3, "two zone entries and one fall");
    let worst = latencies.iter().max().copied().unwrap_or_default();
    let mean = latencies.iter().sum::<Duration>() / latencies.len() as u32;
    println!(
        "cc-alerts latency over {} alerts: mean {mean:?}, worst {worst:?}, target {TARGET:?}",
        latencies.len()
    );
    assert!(
        worst <= TARGET,
        "worst latency {worst:?} exceeds {TARGET:?}"
    );
}
