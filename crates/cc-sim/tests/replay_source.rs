use std::io::Cursor;

use cc_core::{ComplexCsi, CsiFrame, CsiPoll, CsiSource, CsiSourceError, CsiTensor};
use cc_sim::SyntheticSignal;
use cc_sim::recording::{
    RecordingError, RecordingHeader, RecordingSource, RecordingWriter, ReplaySource, SourceKind,
};

fn recording(timestamps: &[u64]) -> String {
    let session = SyntheticSignal::new(0).session().clone();
    let layout = session.layout.clone();
    let origin = RecordingSource {
        kind: SourceKind::Simulator,
        description: "replay test".to_owned(),
    };
    let header = RecordingHeader::new(10, origin, session).unwrap();
    let mut writer = RecordingWriter::create(Vec::new(), header).unwrap();
    for &captured_at_ns in timestamps {
        let values = (0..layout.subcarrier_indices.len())
            .map(|i| {
                Some(ComplexCsi {
                    real: 0.1 + i as f64,
                    imaginary: -0.3,
                })
            })
            .collect();
        let csi = CsiTensor::new(&layout, values).unwrap();
        let frame = CsiFrame {
            captured_at_ns,
            csi,
        };
        writer.write_frame(&frame).unwrap();
    }
    String::from_utf8(writer.finish().unwrap()).unwrap()
}

fn replay(text: String) -> ReplaySource<Cursor<Vec<u8>>> {
    ReplaySource::from_reader(Cursor::new(text.into_bytes())).unwrap()
}

fn recording_error(result: Result<CsiPoll, CsiSourceError>) -> RecordingError {
    let Err(CsiSourceError::ReadFailed { source }) = result else {
        panic!("expected a read failure");
    };
    *source.downcast::<RecordingError>().unwrap()
}

fn timestamp(poll: CsiPoll) -> u64 {
    let CsiPoll::Frame(frame) = poll else {
        panic!("expected a frame");
    };
    frame.captured_at_ns
}

#[test]
fn replays_frames_in_order_then_ends() {
    let mut source = replay(recording(&[0, 100, 250]));
    assert_eq!(source.header().frame_rate_hz, 10);
    assert_eq!(source.session().layout.subcarrier_indices.len(), 8);
    for expected in [0, 100, 250] {
        assert_eq!(timestamp(source.poll_frame().unwrap()), expected);
    }
    for _ in 0..2 {
        assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
    }
}

#[test]
fn a_header_only_recording_is_an_empty_stream() {
    let mut source = replay(recording(&[]));
    assert!(matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream));
}

#[test]
fn a_cut_off_last_line_fails_after_the_complete_frames() {
    let text = recording(&[0, 100]);
    let lines: Vec<&str> = text.lines().collect();
    let cut = &lines[2][..lines[2].len() / 2];
    let mut source = replay(format!("{}\n{}\n{cut}", lines[0], lines[1]));
    assert_eq!(timestamp(source.poll_frame().unwrap()), 0);
    assert!(matches!(
        recording_error(source.poll_frame()),
        RecordingError::Json { line: 3, .. }
    ));
}

#[test]
fn rejects_timestamps_that_do_not_increase() {
    let text = recording(&[0, 100]).replace(r#""captured_at_ns":100"#, r#""captured_at_ns":0"#);
    let mut source = replay(text);
    source.poll_frame().unwrap();
    assert!(matches!(
        recording_error(source.poll_frame()),
        RecordingError::NonIncreasingTimestamp {
            line: 3,
            previous: 0,
            found: 0
        }
    ));
}

#[test]
fn rejects_frames_that_do_not_match_the_session_layout() {
    let mut lines: Vec<String> = recording(&[0]).lines().map(str::to_owned).collect();
    lines[1] = r#"{"captured_at_ns":0,"csi":{"values":[null]}}"#.to_owned();
    let mut source = replay(lines.join("\n"));
    assert!(matches!(
        recording_error(source.poll_frame()),
        RecordingError::LayoutMismatch { line: 2, .. }
    ));
}

#[test]
fn construction_rejects_empty_and_invalid_headers() {
    assert!(matches!(
        ReplaySource::from_reader(Cursor::new(Vec::new())),
        Err(RecordingError::Empty)
    ));
    assert!(matches!(
        ReplaySource::from_reader(Cursor::new(b"{}\n".to_vec())),
        Err(RecordingError::NotARecording)
    ));
}

#[test]
fn opens_a_recording_file_from_disk() {
    let path =
        std::env::temp_dir().join(format!("cc-sim-replay-{}.ccrec.jsonl", std::process::id()));
    std::fs::write(&path, recording(&[0, 100])).unwrap();
    let mut source = ReplaySource::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(timestamp(source.poll_frame().unwrap()), 0);
    assert!(matches!(
        ReplaySource::open(&path),
        Err(RecordingError::Io(_))
    ));
}

/// The recording's lines with the footer replaced by `footer`, if given.
fn with_footer(timestamps: &[u64], footer: Option<&str>) -> String {
    let text = recording(timestamps);
    let mut lines: Vec<&str> = text.lines().collect();
    lines.pop();
    lines.extend(footer);
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn drain_to_error(mut source: ReplaySource<Cursor<Vec<u8>>>) -> (Vec<u64>, RecordingError) {
    let mut timestamps = Vec::new();
    loop {
        match source.poll_frame() {
            Ok(poll) => timestamps.push(timestamp(poll)),
            Err(error) => return (timestamps, recording_error(Err(error))),
        }
    }
}

#[test]
fn a_recording_without_its_footer_is_truncated() {
    let (frames, error) = drain_to_error(replay(with_footer(&[0, 100], None)));
    assert_eq!(frames, [0, 100], "complete frames come first");
    assert!(matches!(error, RecordingError::Truncated { line: 3 }));

    let (frames, error) = drain_to_error(replay(with_footer(&[], None)));
    assert!(frames.is_empty());
    assert!(matches!(error, RecordingError::Truncated { line: 1 }));
}

#[test]
fn the_footer_count_must_match_the_frames_read() {
    let footer = r#"{"end_of_recording":{"frame_count":3}}"#;
    let (frames, error) = drain_to_error(replay(with_footer(&[0, 100], Some(footer))));
    assert_eq!(frames, [0, 100]);
    assert!(matches!(
        error,
        RecordingError::FrameCountMismatch {
            line: 4,
            expected: 3,
            found: 2
        }
    ));
}

#[test]
fn rejects_a_malformed_footer_and_content_after_it() {
    let footer = r#"{"end_of_recording":{"frames":1}}"#;
    let (_, error) = drain_to_error(replay(with_footer(&[0], Some(footer))));
    assert!(matches!(error, RecordingError::Json { line: 3, .. }));

    let mut text = recording(&[0]);
    text.push_str("{}\n");
    let (frames, error) = drain_to_error(replay(text));
    assert_eq!(frames, [0]);
    assert!(matches!(error, RecordingError::TrailingContent { line: 4 }));
}

#[test]
fn replay_ends_after_the_first_error() {
    let text =
        recording(&[0, 100, 200]).replace(r#""captured_at_ns":100"#, r#""captured_at_ns":0"#);
    let mut source = replay(text);
    assert_eq!(timestamp(source.poll_frame().unwrap()), 0);
    assert!(matches!(
        recording_error(source.poll_frame()),
        RecordingError::NonIncreasingTimestamp { line: 3, .. }
    ));
    for _ in 0..2 {
        assert!(
            matches!(source.poll_frame().unwrap(), CsiPoll::EndOfStream),
            "the valid frame after the error is not replayed"
        );
    }
}
