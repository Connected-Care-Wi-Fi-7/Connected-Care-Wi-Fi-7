//! The stub flags the simulator's scripted fall and ignores its sit-down.
//!
//! Heights follow the keyframes of `crates/cc-sim/scenes/fall.toml` and
//! `sit.toml`, sampled at 20 Hz. Simulator-verified only.

use cc_core::{
    CsiLayout, CsiTensor, FallClassifier, FallEvent, Position, ProcessedFrame,
    ThresholdFallSettings, ThresholdFallSettingsError, Track,
};
use cc_fall::ThresholdFallClassifier;

const STEP_MS: u64 = 50;
const FALL: &[(u64, f64)] = &[(0, 1.75), (1000, 1.75), (1250, 0.25), (3000, 0.25)];
const SIT: &[(u64, f64)] = &[(0, 1.75), (1000, 1.75), (2000, 1.0), (3000, 1.0)];
const STAND: &[(u64, f64)] = &[(0, 1.75), (3000, 1.75)];

fn height_at(keyframes: &[(u64, f64)], t_ms: u64) -> f64 {
    for pair in keyframes.windows(2) {
        let [(t0, z0), (t1, z1)] = [pair[0], pair[1]];
        if t_ms <= t1 {
            return z0 + (z1 - z0) * (t_ms - t0) as f64 / (t1 - t0) as f64;
        }
    }
    keyframes[keyframes.len() - 1].1
}

fn frame(t_ns: u64) -> ProcessedFrame {
    let layout = CsiLayout {
        tx_count: 1,
        rx_count: 1,
        subcarrier_indices: vec![0],
    };
    ProcessedFrame {
        captured_at_ns: t_ns,
        signals: CsiTensor::new(&layout, vec![None]).unwrap(),
        motion_energy: None,
        reflections: Vec::new(),
    }
}

fn track(id: u64, t_ms: u64, z: Option<f64>) -> Track {
    Track {
        id,
        position: Position { x: 2.0, y: 1.5, z },
        timestamp: t_ms * 1_000_000,
    }
}

/// Runs each occupant's script through the classifier and collects the events.
fn run(
    classifier: &mut ThresholdFallClassifier,
    scripts: &[&[(u64, f64)]],
    end_ms: u64,
) -> Vec<FallEvent> {
    let mut events = Vec::new();
    for t_ms in (0..=end_ms).step_by(STEP_MS as usize) {
        let tracks: Vec<Track> = scripts
            .iter()
            .zip(1..)
            .map(|(script, id)| track(id, t_ms, Some(height_at(script, t_ms))))
            .collect();
        events.extend(
            classifier
                .classify(&frame(t_ms * 1_000_000), &tracks)
                .unwrap(),
        );
    }
    events
}

fn stub() -> ThresholdFallClassifier {
    ThresholdFallClassifier::new(ThresholdFallSettings::default()).unwrap()
}

#[test]
fn flags_the_scripted_fall_once() {
    let events = run(&mut stub(), &[FALL], 3000);
    let [event] = events.as_slice() else {
        panic!("expected one fall, got {events:?}");
    };
    assert_eq!(event.track_id, Some(1));
    assert!((1_000_000_000..=1_250_000_000).contains(&event.timestamp));
}

#[test]
fn ignores_the_sit_down_and_standing_still() {
    assert!(run(&mut stub(), &[SIT], 3000).is_empty());
    assert!(run(&mut stub(), &[STAND], 3000).is_empty());
}

#[test]
fn tracks_are_judged_separately() {
    let events = run(&mut stub(), &[SIT, FALL], 3000);
    let ids: Vec<_> = events.iter().map(|event| event.track_id).collect();
    assert_eq!(ids, [Some(2)]);
}

#[test]
fn thresholds_come_from_the_settings() {
    let strict = ThresholdFallSettings {
        min_drop_m: 2.0,
        ..ThresholdFallSettings::default()
    };
    let mut classifier = ThresholdFallClassifier::new(strict).unwrap();
    assert!(run(&mut classifier, &[FALL], 3000).is_empty());

    let loose = ThresholdFallSettings {
        min_drop_m: 0.5,
        window_ms: 1000,
        ..ThresholdFallSettings::default()
    };
    let mut classifier = ThresholdFallClassifier::new(loose).unwrap();
    assert_eq!(run(&mut classifier, &[SIT], 3000).len(), 1);
}

#[test]
fn cooldown_suppresses_a_second_fall_until_it_ends() {
    // Falls at 1 s, stands up, falls again at 2 s (inside the 2 s cooldown)
    // and at 4.5 s (after it).
    let script: &[(u64, f64)] = &[
        (0, 1.75),
        (1000, 1.75),
        (1100, 0.25),
        (1500, 1.75),
        (2000, 1.75),
        (2100, 0.25),
        (3500, 1.75),
        (4500, 1.75),
        (4600, 0.25),
        (5000, 0.25),
    ];
    let events = run(&mut stub(), &[script], 5000);
    let times: Vec<_> = events
        .iter()
        .map(|event| event.timestamp / 1_000_000)
        .collect();
    assert_eq!(times.len(), 2, "{times:?}");
    assert!(times[0] <= 1100 && times[1] >= 4500, "{times:?}");
}

#[test]
fn samples_without_a_height_are_skipped() {
    let mut classifier = stub();
    let updates = [Some(1.75), None, None, Some(1.7)];
    for (step, z) in (0..).zip(updates) {
        let t_ms = step * STEP_MS;
        let events = classifier
            .classify(&frame(t_ms * 1_000_000), &[track(1, t_ms, z)])
            .unwrap();
        assert!(events.is_empty());
    }
}

#[test]
fn invalid_settings_are_rejected() {
    let zero_window = ThresholdFallSettings {
        window_ms: 0,
        ..ThresholdFallSettings::default()
    };
    assert_eq!(
        ThresholdFallClassifier::new(zero_window).unwrap_err(),
        ThresholdFallSettingsError::ZeroWindow
    );
}
