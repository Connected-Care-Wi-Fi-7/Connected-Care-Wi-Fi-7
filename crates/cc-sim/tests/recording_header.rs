use cc_sim::SyntheticSignal;
use cc_sim::recording::{
    FORMAT_VERSION, RecordingError, RecordingHeader, RecordingSource, SourceKind,
};

fn source() -> RecordingSource {
    RecordingSource {
        kind: SourceKind::Simulator,
        description: "walk.toml, seed 42".to_owned(),
    }
}

fn header() -> RecordingHeader {
    let session = SyntheticSignal::new(0).session().clone();
    RecordingHeader::new(30, source(), session).unwrap()
}

#[test]
fn header_round_trips_through_one_json_line() {
    let line = header().to_json_line().unwrap();
    assert!(!line.contains('\n'));
    assert!(line.contains(r#""format":"cc-csi-recording""#));
    assert!(line.contains(r#""kind":"simulator""#));

    let parsed = RecordingHeader::from_json_line(&line).unwrap();
    assert_eq!(parsed.version(), FORMAT_VERSION);
    assert_eq!(parsed.frame_rate_hz, 30);
    assert_eq!(parsed.source, source());
    let expected = header().session;
    assert_eq!(
        parsed.session.layout.subcarrier_indices,
        expected.layout.subcarrier_indices
    );
    assert_eq!(
        parsed.session.channel_bandwidth_hz,
        expected.channel_bandwidth_hz
    );
}

#[test]
fn rejects_a_future_version_before_checking_fields() {
    let line = r#"{"format":"cc-csi-recording","version":2,"new_field":true}"#;
    assert!(matches!(
        RecordingHeader::from_json_line(line),
        Err(RecordingError::UnsupportedVersion { found: 2 })
    ));
}

#[test]
fn rejects_files_that_are_not_recordings() {
    for line in [
        r#"{"format":"something-else","version":1}"#,
        r#"{"version":1}"#,
        r#"{"format":"cc-csi-recording"}"#,
        r#"{"format":"cc-csi-recording","version":"1"}"#,
    ] {
        assert!(
            matches!(
                RecordingHeader::from_json_line(line),
                Err(RecordingError::NotARecording)
            ),
            "{line}"
        );
    }
}

#[test]
fn rejects_invalid_json_and_unknown_fields() {
    assert!(matches!(
        RecordingHeader::from_json_line("not json"),
        Err(RecordingError::Json { line: 1, .. })
    ));
    let mut value: serde_json::Value =
        serde_json::from_str(&header().to_json_line().unwrap()).unwrap();
    value["extra"] = serde_json::Value::Bool(true);
    assert!(matches!(
        RecordingHeader::from_json_line(&value.to_string()),
        Err(RecordingError::Json { line: 1, .. })
    ));
}

#[test]
fn requires_a_valid_frame_rate() {
    let session = SyntheticSignal::new(0).session().clone();
    for rate in [0, 1_000_000_001] {
        assert!(matches!(
            RecordingHeader::new(rate, source(), session.clone()),
            Err(RecordingError::InvalidFrameRate(r)) if r == rate
        ));
    }
    let mut value: serde_json::Value =
        serde_json::from_str(&header().to_json_line().unwrap()).unwrap();
    value["frame_rate_hz"] = 0.into();
    assert!(matches!(
        RecordingHeader::from_json_line(&value.to_string()),
        Err(RecordingError::InvalidFrameRate(0))
    ));
    value.as_object_mut().unwrap().remove("frame_rate_hz");
    assert!(matches!(
        RecordingHeader::from_json_line(&value.to_string()),
        Err(RecordingError::Json { .. })
    ));
}

#[test]
fn rejects_an_unknown_source_kind() {
    let line = header()
        .to_json_line()
        .unwrap()
        .replace("simulator", "webcam");
    assert!(matches!(
        RecordingHeader::from_json_line(&line),
        Err(RecordingError::Json { .. })
    ));
}
