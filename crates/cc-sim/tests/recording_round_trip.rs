//! Records simulated scenes and checks replay reproduces every frame bit for bit.

use std::io::Cursor;

use cc_core::{CsiFrame, CsiPoll, CsiSession, CsiSource};
use cc_sim::recording::{RecordingSource, ReplaySource, SourceKind, record};
use cc_sim::{RadioLayout, Scene, SimulatedSource};

/// A frame's timestamp and each value's bit patterns, with `None` kept.
type Bits = (u64, Vec<Option<(u64, u64)>>);

fn drain(source: &mut dyn CsiSource) -> Vec<Bits> {
    let layout = source.session().layout.clone();
    let mut frames = Vec::new();
    while let CsiPoll::Frame(frame) = source.poll_frame().unwrap() {
        frames.push(bits(&frame, &layout));
    }
    frames
}

fn bits(frame: &CsiFrame, layout: &cc_core::CsiLayout) -> Bits {
    let mut values = Vec::new();
    for tx in 0..layout.tx_count {
        for rx in 0..layout.rx_count {
            for tone in 0..layout.subcarrier_indices.len() {
                let value = frame.csi.get(layout, tx, rx, tone).unwrap();
                values.push(
                    value
                        .as_ref()
                        .map(|v| (v.real.to_bits(), v.imaginary.to_bits())),
                );
            }
        }
    }
    (frame.captured_at_ns, values)
}

fn assert_same_session(a: &CsiSession, b: &CsiSession) {
    assert_eq!(a.layout.tx_count, b.layout.tx_count);
    assert_eq!(a.layout.rx_count, b.layout.rx_count);
    assert_eq!(a.layout.subcarrier_indices, b.layout.subcarrier_indices);
    assert_eq!(a.center_frequency_hz, b.center_frequency_hz);
    assert_eq!(a.channel_bandwidth_hz, b.channel_bandwidth_hz);
    assert_eq!(a.subcarrier_spacing_hz, b.subcarrier_spacing_hz);
    assert_eq!(a.amplitude_convention, b.amplitude_convention);
}

fn walk() -> Scene {
    Scene::from_toml(include_str!("../scenes/walk.toml")).unwrap()
}

fn round_trip(mut recorded: impl CsiSource, mut expected: impl CsiSource, description: &str) {
    let origin = RecordingSource {
        kind: SourceKind::Simulator,
        description: description.to_owned(),
    };
    let (bytes, count) = record(&mut recorded, Vec::new(), 30, origin.clone()).unwrap();
    let mut replay = ReplaySource::from_reader(Cursor::new(bytes)).unwrap();
    assert_eq!(replay.header().source, origin);
    assert_eq!(replay.header().frame_rate_hz, 30);
    assert_same_session(replay.session(), expected.session());

    let replayed = drain(&mut replay);
    let fresh = drain(&mut expected);
    assert_eq!(replayed.len(), count);
    assert!(!fresh.is_empty());
    assert_eq!(replayed, fresh);
    assert!(matches!(replay.poll_frame().unwrap(), CsiPoll::EndOfStream));
}

#[test]
fn a_recorded_scene_replays_identical_frames() {
    let source = || SimulatedSource::new(walk(), 30, 42).unwrap();
    round_trip(source(), source(), "walk.toml, 30 Hz, seed 42");
}

#[test]
fn every_receiver_in_a_layout_replays_identical_frames() {
    let layout = RadioLayout::from_toml(
        "router = [0, 0, 1]\n\
         [[receivers]]\nid = 'rx1'\nposition = [3, 0, 1]\n\
         [[receivers]]\nid = 'rx2'\nposition = [0, 3, 1]\n\
         [[receivers]]\nid = 'rx3'\nposition = [3, 3, 2]\n",
    )
    .unwrap();
    let recorded = SimulatedSource::from_layout(walk(), 30, 7, &layout).unwrap();
    let expected = SimulatedSource::from_layout(walk(), 30, 7, &layout).unwrap();
    assert_eq!(recorded.len(), 3);
    for ((id, recorded), (_, expected)) in recorded.into_iter().zip(expected) {
        round_trip(recorded, expected, &format!("walk.toml, seed 7, {id}"));
    }
}
