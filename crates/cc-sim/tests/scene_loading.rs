use std::path::Path;

use cc_sim::{Scene, SceneLoadError as Error};

const VALID: &str = include_str!("fixtures/valid.toml");

fn load_error(input: &str) -> Error {
    Scene::from_toml(input).unwrap_err()
}

#[test]
fn loads_occupant_keyframes_from_a_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let scene = Scene::load(root.join("tests/fixtures/valid.toml")).unwrap();
    assert_eq!((scene.duration_ms(), scene.occupants().len()), (1000, 1));
    let occupant = &scene.occupants()[0];
    assert_eq!(occupant.id, 1);
    let end = &occupant.keyframes[1];
    assert_eq!((end.time_ms, end.height_m), (1000, 1.2));
}

#[test]
fn rejects_invalid_structure_and_duration() {
    assert!(matches!(load_error("duration_ms = ["), Error::Parse(_)));
    let unknown_field = "duration_ms = 1\noccupants = []\ntypo = 1";
    assert!(matches!(load_error(unknown_field), Error::Parse(_)));
    for duration in [0, u64::MAX / 1_000_000 + 1] {
        let input = format!("duration_ms = {duration}\noccupants = []");
        assert!(matches!(load_error(&input), Error::InvalidDuration));
    }
}

#[test]
fn rejects_duplicate_ids_and_invalid_paths() {
    let input = format!("{VALID}\n[[occupants]]\nid = 1\nkeyframes = []");
    let error = load_error(&input);
    assert!(matches!(error, Error::DuplicateOccupant(1)));
    for replacement in ["time_ms = 1", "time_ms = 1000"] {
        let input = VALID.replacen("time_ms = 0", replacement, 1);
        assert!(matches!(load_error(&input), Error::InvalidTimeline(1)));
    }
}

#[test]
fn rejects_invalid_poses() {
    for input in [
        VALID.replace("x_m = 0.5", "x_m = inf"),
        VALID.replace("y_m = 1.0", "y_m = nan"),
        VALID.replace("height_m = 1.7", "height_m = 0.0"),
    ] {
        assert!(matches!(load_error(&input), Error::InvalidPose(1, 0)));
    }
}
