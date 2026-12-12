//! Checks the committed synthetic sample still reads with the current format.
//!
//! Values are not compared with a fresh simulation: the sample is produced on
//! one machine, and floating-point maths may differ in the last bit elsewhere.

use cc_core::{CsiPoll, CsiSource};
use cc_sim::recording::{ReplaySource, SourceKind};

#[test]
fn the_committed_sample_is_a_synthetic_walk_recording() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/recordings/walk-2hz.ccrec.jsonl"
    );
    let mut source = ReplaySource::open(path).unwrap();
    assert_eq!(source.header().source.kind, SourceKind::Simulator);
    assert_eq!(source.header().frame_rate_hz, 2);

    let mut timestamps = Vec::new();
    while let CsiPoll::Frame(frame) = source.poll_frame().unwrap() {
        timestamps.push(frame.captured_at_ns);
    }
    let expected: Vec<u64> = (0..8).map(|n| n * 500_000_000).collect();
    assert_eq!(timestamps, expected);
}
