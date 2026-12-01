use cc_core::{CsiFrame, CsiPoll, CsiSource};
use cc_sim::{Scene, SimulatedSource, SyntheticSignal};

const ONE_OCCUPANT: &str = include_str!("fixtures/valid.toml");

fn next_frame(source: &mut dyn CsiSource) -> CsiFrame {
    let CsiPoll::Frame(frame) = source.poll_frame().unwrap() else {
        panic!("expected an immediate CSI frame");
    };
    frame
}

#[test]
fn streams_frames_with_session_layout_and_seed() {
    let scene = Scene::from_toml(ONE_OCCUPANT).unwrap();
    let seed = 42;
    let mut source =
        SimulatedSource::new(Scene::from_toml(ONE_OCCUPANT).unwrap(), 2, seed).unwrap();
    let model = SyntheticSignal::new(seed);
    let layout = source.session().layout.clone();
    assert_eq!(
        layout.subcarrier_indices,
        model.session().layout.subcarrier_indices
    );

    for time_ns in [0, 500_000_000] {
        let frame = next_frame(&mut source);
        assert_eq!(frame.captured_at_ns, time_ns);
        frame.csi.validate_for(&layout).unwrap();
        let expected = model.coefficients_at(&scene, time_ns).unwrap();
        for tone in 0..layout.subcarrier_indices.len() {
            let actual = frame
                .csi
                .get(&layout, 0, 0, tone)
                .unwrap()
                .as_ref()
                .unwrap();
            let expected = expected.get(&layout, 0, 0, tone).unwrap().as_ref().unwrap();
            assert_eq!(actual.real.to_bits(), expected.real.to_bits());
            assert_eq!(actual.imaginary.to_bits(), expected.imaginary.to_bits());
        }
    }
    for _ in 0..2 {
        assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
    }
}

#[test]
fn rounds_each_timestamp_from_the_frame_index() {
    let scene = Scene::from_toml("duration_ms = 101\noccupants = []").unwrap();
    let mut source = SimulatedSource::new(scene, 30, 0).unwrap();
    for time_ns in [0, 33_333_333, 66_666_666, 100_000_000] {
        assert_eq!(next_frame(&mut source).captured_at_ns, time_ns);
    }
    assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
}

#[test]
fn short_scenes_still_emit_at_time_zero() {
    let scene = Scene::from_toml("duration_ms = 1\noccupants = []").unwrap();
    let mut source = SimulatedSource::new(scene, 1, 0).unwrap();
    assert_eq!(next_frame(&mut source).captured_at_ns, 0);
    assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
}

#[test]
fn accepts_only_rates_with_distinct_nanosecond_timestamps() {
    for frame_rate_hz in [0, 1_000_000_001, u64::MAX] {
        let scene = Scene::from_toml(ONE_OCCUPANT).unwrap();
        let Err(error) = SimulatedSource::new(scene, frame_rate_hz, 0) else {
            panic!("accepted an invalid frame rate");
        };
        assert_eq!(error.frame_rate_hz, frame_rate_hz);
    }

    let scene = Scene::from_toml(ONE_OCCUPANT).unwrap();
    let mut source = SimulatedSource::new(scene, 1_000_000_000, 0).unwrap();
    assert_eq!(next_frame(&mut source).captured_at_ns, 0);
    assert_eq!(next_frame(&mut source).captured_at_ns, 1);
}
