use std::collections::VecDeque;

use cc_core::{ComplexCsi, CsiFrame, CsiPoll, CsiSession, CsiSource, CsiSourceError, CsiTensor};
use cc_sim::SyntheticSignal;
use cc_sim::recording::{
    RecordingError, RecordingHeader, RecordingSource, RecordingWriter, SourceKind, record,
};

fn session() -> CsiSession {
    SyntheticSignal::new(0).session().clone()
}

fn origin() -> RecordingSource {
    RecordingSource {
        kind: SourceKind::Simulator,
        description: "unit test".to_owned(),
    }
}

fn frame(captured_at_ns: u64, real: f64) -> CsiFrame {
    let layout = session().layout;
    let mut values: Vec<_> = (0..layout.subcarrier_indices.len())
        .map(|i| {
            Some(ComplexCsi {
                real,
                imaginary: i as f64,
            })
        })
        .collect();
    values[1] = None;
    CsiFrame {
        captured_at_ns,
        csi: CsiTensor::new(&layout, values).unwrap(),
    }
}

fn writer() -> RecordingWriter<Vec<u8>> {
    let header = RecordingHeader::new(10, origin(), session()).unwrap();
    RecordingWriter::create(Vec::new(), header).unwrap()
}

struct ScriptedSource {
    session: CsiSession,
    polls: VecDeque<CsiPoll>,
}

impl CsiSource for ScriptedSource {
    fn session(&self) -> &CsiSession {
        &self.session
    }
    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        Ok(self.polls.pop_front().unwrap_or(CsiPoll::EndOfStream))
    }
}

#[test]
fn writes_a_header_one_line_per_frame_and_a_footer() {
    let mut writer = writer();
    writer.write_frame(&frame(0, 1.0)).unwrap();
    writer.write_frame(&frame(100, 2.0)).unwrap();
    assert_eq!(writer.frames_written(), 2);
    let text = String::from_utf8(writer.finish().unwrap()).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 4);
    RecordingHeader::from_json_line(lines[0]).unwrap();
    assert!(lines[1].contains(r#""captured_at_ns":0"#));
    assert!(lines[2].contains("null"), "unavailable values are kept");
    assert_eq!(lines[3], r#"{"end_of_recording":{"frame_count":2}}"#);
    assert!(text.ends_with('\n'));
}

#[test]
fn rejects_frames_that_do_not_follow_the_previous_timestamp() {
    let mut writer = writer();
    writer.write_frame(&frame(50, 1.0)).unwrap();
    for found in [50, 10] {
        assert!(matches!(
            writer.write_frame(&frame(found, 1.0)),
            Err(RecordingError::NonIncreasingTimestamp { line: 3, previous: 50, found: f }) if f == found
        ));
    }
    assert_eq!(writer.frames_written(), 1);
}

#[test]
fn rejects_non_finite_values_and_wrong_layouts() {
    let mut writer = writer();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(
            writer.write_frame(&frame(7, bad)),
            Err(RecordingError::NonFiniteValue { captured_at_ns: 7 })
        ));
    }
    let mut short_layout = session().layout;
    short_layout.subcarrier_indices.truncate(2);
    let short = CsiFrame {
        captured_at_ns: 7,
        csi: CsiTensor::new(&short_layout, vec![None, None]).unwrap(),
    };
    assert!(matches!(
        writer.write_frame(&short),
        Err(RecordingError::LayoutMismatch { line: 2, .. })
    ));
    let text = String::from_utf8(writer.finish().unwrap()).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 2, "rejected frames are not written");
    assert_eq!(lines[1], r#"{"end_of_recording":{"frame_count":0}}"#);
}

#[test]
fn record_drains_a_source_until_end_of_stream() {
    let mut source = ScriptedSource {
        session: session(),
        polls: [frame(0, 1.0), frame(5, 2.0), frame(9, 3.0)]
            .into_iter()
            .map(CsiPoll::Frame)
            .collect(),
    };
    let (sink, count) = record(&mut source, Vec::new(), 10, origin()).unwrap();
    assert_eq!(count, 3);
    assert_eq!(String::from_utf8(sink).unwrap().lines().count(), 5);
}

#[test]
fn record_refuses_a_source_that_waits() {
    let mut source = ScriptedSource {
        session: session(),
        polls: [CsiPoll::Frame(frame(0, 1.0)), CsiPoll::Pending].into(),
    };
    assert!(matches!(
        record(&mut source, Vec::new(), 10, origin()),
        Err(RecordingError::SourcePending)
    ));
}
