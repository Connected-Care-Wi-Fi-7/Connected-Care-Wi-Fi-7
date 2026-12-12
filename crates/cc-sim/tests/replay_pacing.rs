use std::{
    io::Cursor,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use cc_core::{CsiFrame, CsiPoll, CsiSource};
use cc_sim::recording::{
    Pacing, RecordingHeader, RecordingSource, RecordingWriter, ReplayClock, ReplaySource,
    SourceKind,
};
use cc_sim::{Scene, SyntheticSignal};

const MS: u64 = 1_000_000;

#[derive(Clone, Default)]
struct ManualClock(Arc<AtomicU64>);

impl ManualClock {
    fn advance(&self, by: Duration) {
        self.0.fetch_add(by.as_nanos() as u64, Ordering::SeqCst);
    }
}

impl ReplayClock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
}

/// A recording whose frames carry the given timestamps in milliseconds.
fn recording(timestamps_ms: &[u64]) -> Vec<u8> {
    let scene = Scene::from_toml("duration_ms = 10000\noccupants = []").unwrap();
    let signal = SyntheticSignal::new(1);
    let origin = RecordingSource {
        kind: SourceKind::Simulator,
        description: "pacing test".to_owned(),
    };
    let header = RecordingHeader::new(10, origin, signal.session().clone()).unwrap();
    let mut writer = RecordingWriter::create(Vec::new(), header).unwrap();
    for &ms in timestamps_ms {
        let captured_at_ns = ms * MS;
        let csi = signal.coefficients_at(&scene, captured_at_ns).unwrap();
        writer
            .write_frame(&CsiFrame {
                captured_at_ns,
                csi,
            })
            .unwrap();
    }
    writer.finish().unwrap()
}

fn paced(timestamps_ms: &[u64], clock: &ManualClock) -> impl CsiSource {
    ReplaySource::from_reader(Cursor::new(recording(timestamps_ms)))
        .unwrap()
        .with_pacing(Pacing::RealTime)
        .with_clock(clock.clone())
}

fn frame_ms(source: &mut impl CsiSource) -> Option<u64> {
    match source.poll_frame().unwrap() {
        CsiPoll::Frame(frame) => Some(frame.captured_at_ns / MS),
        CsiPoll::Pending => None,
        CsiPoll::EndOfStream => panic!("unexpected end of stream"),
    }
}

#[test]
fn holds_each_frame_until_its_recorded_offset_has_elapsed() {
    let clock = ManualClock::default();
    clock.advance(Duration::from_secs(1000));
    let mut source = paced(&[0, 100, 250], &clock);

    assert_eq!(frame_ms(&mut source), Some(0));
    assert_eq!(frame_ms(&mut source), None);
    clock.advance(Duration::from_millis(99));
    assert_eq!(frame_ms(&mut source), None);
    clock.advance(Duration::from_millis(1));
    assert_eq!(frame_ms(&mut source), Some(100));
    clock.advance(Duration::from_millis(149));
    assert_eq!(frame_ms(&mut source), None);
    clock.advance(Duration::from_millis(1));
    assert_eq!(frame_ms(&mut source), Some(250));
    assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
}

#[test]
fn a_late_consumer_receives_every_due_frame_in_order() {
    let clock = ManualClock::default();
    let mut source = paced(&[0, 100, 200, 300, 900], &clock);
    assert_eq!(frame_ms(&mut source), Some(0));
    clock.advance(Duration::from_millis(500));
    for expected in [100, 200, 300] {
        assert_eq!(frame_ms(&mut source), Some(expected));
    }
    assert_eq!(frame_ms(&mut source), None);
}

#[test]
fn offsets_count_from_the_first_recorded_frame_and_first_poll() {
    let clock = ManualClock::default();
    let mut source = paced(&[5000, 5040], &clock);
    clock.advance(Duration::from_secs(60));
    assert_eq!(
        frame_ms(&mut source),
        Some(5000),
        "construction does not start the clock"
    );
    assert_eq!(frame_ms(&mut source), None, "no burst after a slow start");
    clock.advance(Duration::from_millis(40));
    assert_eq!(frame_ms(&mut source), Some(5040));
}

#[test]
fn as_fast_as_possible_ignores_the_clock() {
    let clock = ManualClock::default();
    let mut source = ReplaySource::from_reader(Cursor::new(recording(&[0, 100, 5000])))
        .unwrap()
        .with_clock(clock);
    for expected in [0, 100, 5000] {
        assert_eq!(frame_ms(&mut source), Some(expected));
    }
}
