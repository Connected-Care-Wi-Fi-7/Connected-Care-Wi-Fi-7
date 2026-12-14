//! Two-chain sessions, determinism and replay for receive antenna pairs (#85).

use std::io::Cursor;

use cc_core::{ComplexCsi, CsiFrame, CsiPoll, CsiSource};
use cc_sim::recording::{RecordingSource, ReplaySource, SourceKind, record};
use cc_sim::{Channel, RadioLayout, Sampling, Scene, SimulatedSource};

const LAYOUT: &str = r#"
router = [0.0, 0.0, 1.0]
[channel]
bandwidth_mhz = 160
sampling = "uniform"
tone_step = 64
[[receivers]]
id = "rx1"
position = [4.0, 0.0, 1.0]
[receivers.antennas]
count = 2
spacing_m = 0.025
orientation_deg = 90
"#;

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn layout_frames(layout: &str, seed: u64) -> (cc_core::CsiSession, Vec<CsiFrame>) {
    let scene = Scene::load(concat!(env!("CARGO_MANIFEST_DIR"), "/scenes/walk.toml")).unwrap();
    let layout = RadioLayout::from_toml(layout).unwrap();
    let mut streams = SimulatedSource::from_layout(scene, 10, seed, &layout).unwrap();
    let mut source = streams.remove("rx1").unwrap();
    let mut frames = Vec::new();
    while let CsiPoll::Frame(frame) = source.poll_frame().unwrap() {
        frames.push(frame);
    }
    (source.session().clone(), frames)
}

fn bits(frame: &CsiFrame, layout: &cc_core::CsiLayout, rx: usize) -> Vec<(u64, u64)> {
    (0..layout.subcarrier_indices.len())
        .map(|tone| {
            let ComplexCsi { real, imaginary } =
                frame.csi.get(layout, 0, rx, tone).unwrap().clone().unwrap();
            (real.to_bits(), imaginary.to_bits())
        })
        .collect()
}

#[test]
fn session_describes_two_chains_and_the_configured_channel() {
    let (session, frames) = layout_frames(LAYOUT, 42);
    let expected_tones: Vec<i32> = (-15..=15).map(|k| k * 64).collect();
    assert_eq!((session.layout.tx_count, session.layout.rx_count), (1, 2));
    assert_eq!(session.layout.subcarrier_indices, expected_tones);
    assert_eq!(session.channel_bandwidth_hz, 160_000_000);
    assert_eq!(session.center_frequency_hz, 5_955_000_000);
    assert_eq!(session.subcarrier_spacing_hz, 78_125);
    assert_eq!(frames.len(), 40);
    for frame in &frames {
        frame.csi.validate_for(&session.layout).unwrap();
        assert!(frame.csi.get(&session.layout, 0, 1, 0).unwrap().is_some());
    }
}

#[test]
fn fixed_seed_runs_repeat_and_chain_zero_matches_a_single_antenna_receiver() {
    let (session, first) = layout_frames(LAYOUT, 42);
    let (_, second) = layout_frames(LAYOUT, 42);
    let single_text = LAYOUT.replace(
        "[receivers.antennas]\ncount = 2\nspacing_m = 0.025\norientation_deg = 90\n",
        "",
    );
    let (single_session, single) = layout_frames(&single_text, 42);
    assert_eq!(single_session.layout.rx_count, 1);
    for ((a, b), one) in first.iter().zip(&second).zip(&single) {
        assert_eq!(a.captured_at_ns, b.captured_at_ns);
        for rx in 0..2 {
            assert_eq!(bits(a, &session.layout, rx), bits(b, &session.layout, rx));
        }
        // Noise is drawn in tensor order, so adding a chain leaves chain 0 untouched.
        assert_eq!(
            bits(a, &session.layout, 0),
            bits(one, &single_session.layout, 0)
        );
    }
}

#[test]
fn two_chain_sessions_record_and_replay_bit_for_bit() {
    let scene = Scene::load(concat!(env!("CARGO_MANIFEST_DIR"), "/scenes/walk.toml")).unwrap();
    let layout = RadioLayout::from_toml(LAYOUT).unwrap();
    let mut streams = SimulatedSource::from_layout(scene, 10, 42, &layout).unwrap();
    let mut source = streams.remove("rx1").unwrap();
    let origin = RecordingSource {
        kind: SourceKind::Simulator,
        description: "walk.toml, two antennas".into(),
    };
    let (bytes, count) = record(&mut source, Vec::new(), 10, origin).unwrap();
    let (session, expected) = layout_frames(LAYOUT, 42);
    let mut replay = ReplaySource::from_reader(Cursor::new(bytes)).unwrap();
    assert_eq!(replay.session().layout.rx_count, 2);
    let mut replayed = Vec::new();
    while let CsiPoll::Frame(frame) = replay.poll_frame().unwrap() {
        replayed.push(frame);
    }
    assert_eq!(replayed.len(), count);
    for (a, b) in replayed.iter().zip(&expected) {
        for rx in 0..2 {
            assert_eq!(bits(a, &session.layout, rx), bits(b, &session.layout, rx));
        }
    }
}

#[test]
fn default_source_still_matches_the_committed_v2_recording() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/recordings/walk-2hz.ccrec.jsonl"
    );
    let mut recorded = ReplaySource::open(path).unwrap();
    let scene = Scene::load(concat!(env!("CARGO_MANIFEST_DIR"), "/scenes/walk.toml")).unwrap();
    let mut fresh = SimulatedSource::new(scene, 2, 42).unwrap();
    let layout = fresh.session().layout.clone();
    assert_eq!(
        layout.subcarrier_indices,
        recorded.session().layout.subcarrier_indices
    );
    while let CsiPoll::Frame(old) = recorded.poll_frame().unwrap() {
        let CsiPoll::Frame(new) = fresh.poll_frame().unwrap() else {
            panic!("fresh simulation ended early");
        };
        assert_eq!(old.captured_at_ns, new.captured_at_ns);
        for tone in 0..layout.subcarrier_indices.len() {
            let [a, b] =
                [&old, &new].map(|f| f.csi.get(&layout, 0, 0, tone).unwrap().clone().unwrap());
            // Tolerate last-bit libm differences between machines.
            assert!((a.real - b.real).abs() < 1e-12 && (a.imaginary - b.imaginary).abs() < 1e-12);
        }
    }
}

#[test]
fn documented_two_antenna_layout_loads() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/layouts/two-antenna-uniform.toml"
    );
    let layout = RadioLayout::load(path).unwrap();
    let receivers: Vec<_> = layout.antenna_positions().collect();
    assert_eq!(receivers.len(), 1);
    let (id, antennas) = &receivers[0];
    assert_eq!(*id, "rx1");
    assert_eq!(antennas.len(), 2);
    assert!((distance(antennas[0], antennas[1]) - 0.025).abs() < 1e-12);
    assert_eq!(
        layout.channel(),
        Channel::new(5_955_000_000, 160, Sampling::Uniform { step: 8 }).unwrap()
    );
}
