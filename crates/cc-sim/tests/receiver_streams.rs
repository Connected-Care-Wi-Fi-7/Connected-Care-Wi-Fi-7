use cc_core::{CsiPoll, CsiSource};
use cc_sim::{RadioLayout, Scene, SimulatedSource};
use std::collections::BTreeMap;

type Snapshot = (u64, Vec<(u64, u64)>);

fn record(
    seed: u64,
    count: usize,
    second_x: usize,
    reverse: bool,
    noise: bool,
    attenuation: bool,
) -> BTreeMap<String, Vec<Snapshot>> {
    let mut text = format!(
        "router=[0,0,1]\nnoise_enabled={noise}\ndistance_attenuation_enabled={attenuation}\n"
    );
    let mut ids: Vec<_> = (1..=count).collect();
    if reverse {
        ids.reverse();
    }
    for id in ids {
        let x = if id == 2 { second_x } else { id };
        text.push_str(&format!("[[receivers]]\nid='rx{id}'\nposition=[{x},2,1]\n"));
    }
    let layout = RadioLayout::from_toml(&text).unwrap();
    let scene = Scene::from_toml(include_str!("../scenes/walk.toml")).unwrap();
    let streams = SimulatedSource::from_layout(scene, 2, seed, &layout).unwrap();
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
                let first = record(42, count, 2, false, noise, attenuation);
                assert_eq!(first.len(), count);
                assert!((1..=count).all(|id| first.contains_key(&format!("rx{id}"))));
                assert_eq!(first, record(42, count, 2, true, noise, attenuation));
            }
        }
    }
    let baseline = record(42, 1, 2, false, false, false);
    assert_ne!(baseline, record(42, 1, 2, false, true, false));
    assert_ne!(baseline, record(42, 1, 2, false, false, true));
}

#[test]
fn moving_receiver_two_changes_only_its_frames() {
    let first = record(42, 3, 2, false, true, true);
    let moved = record(42, 3, 5, false, true, true);
    assert_ne!(first["rx2"], moved["rx2"]);
    let baseline = record(42, 3, 2, false, false, true);
    let moved_baseline = record(42, 3, 5, false, false, true);
    for (frame, (_, tones)) in first["rx2"].iter().enumerate() {
        for (tone, &(real, imag)) in tones.iter().enumerate() {
            let (br, bi) = baseline["rx2"][frame].1[tone];
            let (mr, mi) = moved["rx2"][frame].1[tone];
            let (mbr, mbi) = moved_baseline["rx2"][frame].1[tone];
            for (a, b, c, d) in [(real, br, mr, mbr), (imag, bi, mi, mbi)] {
                let noise = f64::from_bits(a) - f64::from_bits(b);
                let moved_noise = f64::from_bits(c) - f64::from_bits(d);
                assert!((noise - moved_noise).abs() < 1e-14);
            }
        }
    }
    for id in ["rx1", "rx3"] {
        assert_eq!(first[id], moved[id]);
    }
}

#[test]
fn configured_noise_controls_seed_dependence_with_either_attenuation_setting() {
    for attenuation in [false, true] {
        let frames = |seed, noise| record(seed, 1, 2, false, noise, attenuation);
        assert_eq!(frames(0, false), frames(42, false));
        assert_ne!(frames(0, true), frames(42, true));
    }
}

#[test]
fn receiver_id_changes_only_the_noise_for_fixed_geometry() {
    let capture = |id: &str, noise: bool| {
        let text = format!(
            "router=[0,0,1]\nnoise_enabled={noise}\n[[receivers]]\nid='{id}'\nposition=[3,4,1]"
        );
        let layout = RadioLayout::from_toml(&text).unwrap();
        let scene = Scene::from_toml("duration_ms=1\noccupants=[]").unwrap();
        let mut sources = SimulatedSource::from_layout(scene, 1, 42, &layout).unwrap();
        let source = sources.get_mut(id).unwrap();
        let CsiPoll::Frame(frame) = source.poll_frame().unwrap() else {
            panic!("missing first frame")
        };
        let layout = &source.session().layout;
        (0..layout.subcarrier_indices.len())
            .map(|i| {
                let sample = frame.csi.get(layout, 0, 0, i).unwrap().as_ref().unwrap();
                (sample.real.to_bits(), sample.imaginary.to_bits())
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(capture("desk", false), capture("door", false));
    assert_ne!(capture("desk", true), capture("door", true));
    assert_eq!(capture("desk", true), capture("desk", true));
}
