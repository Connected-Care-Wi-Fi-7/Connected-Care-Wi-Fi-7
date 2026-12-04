use cc_core::{CsiPoll, CsiSource};
use cc_sim::{RadioLayout, Scene, SimulatedSource};
use std::collections::BTreeMap;

type Snapshot = (u64, Vec<(u64, u64)>);

fn record(
    count: usize,
    second_x: usize,
    reverse: bool,
    noise: bool,
    attenuation: bool,
) -> BTreeMap<String, Vec<Snapshot>> {
    let mut text = format!(
        "router=[0,0,1]\nnoise_enabled={noise}\ndistance_attenuation_enabled={attenuation}\n"
    );
    for id in 1..=count {
        let x = if id == 2 { second_x } else { id };
        text.push_str(&format!("[[receivers]]\nid='rx{id}'\nposition=[{x},2,1]\n"));
    }
    let layout = RadioLayout::from_toml(&text).unwrap();
    let scene = Scene::from_toml(include_str!("../scenes/walk.toml")).unwrap();
    let streams = SimulatedSource::from_layout(scene, 2, 42, &layout).unwrap();
    let mut streams: Vec<_> = streams.into_iter().collect();
    if reverse {
        streams.reverse();
    }
    streams
        .into_iter()
        .map(|(id, mut source)| {
            let mut frames = Vec::new();
            for n in 0..8 {
                let CsiPoll::Frame(frame) = source.poll_frame().unwrap() else {
                    panic!("missing frame")
                };
                assert_eq!(frame.captured_at_ns, n * 500_000_000);
                let layout = &source.session().layout;
                let bits = (0..layout.subcarrier_indices.len())
                    .map(|i| {
                        let c = frame.csi.get(layout, 0, 0, i).unwrap().as_ref().unwrap();
                        (c.real.to_bits(), c.imaginary.to_bits())
                    })
                    .collect();
                frames.push((frame.captured_at_ns, bits));
            }
            assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
            (id, frames)
        })
        .collect()
}

#[test]
fn every_receiver_replays_on_the_same_timeline() {
    for count in [1, 3, 5] {
        for noise in [false, true] {
            for attenuation in [false, true] {
                let first = record(count, 2, false, noise, attenuation);
                assert_eq!(first.len(), count);
                assert!((1..=count).all(|id| first.contains_key(&format!("rx{id}"))));
                assert_eq!(first, record(count, 2, true, noise, attenuation));
            }
        }
    }
    let baseline = record(1, 2, false, false, false);
    assert_ne!(baseline, record(1, 2, false, true, false));
    assert_ne!(baseline, record(1, 2, false, false, true));
}

#[test]
fn moving_receiver_two_changes_only_its_frames() {
    let first = record(3, 2, false, true, true);
    let moved = record(3, 5, false, true, true);
    assert_ne!(first["rx2"], moved["rx2"]);
    for id in ["rx1", "rx3"] {
        assert_eq!(first[id], moved[id]);
    }
}
