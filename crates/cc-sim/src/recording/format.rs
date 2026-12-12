use cc_core::CsiSession;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Value of the header's `format` field, identifying a CSI recording.
pub const FORMAT_NAME: &str = "cc-csi-recording";

/// The only recording format version this build reads and writes.
pub const FORMAT_VERSION: u32 = 1;

const MAX_FRAME_RATE_HZ: u64 = 1_000_000_000;

/// The kind of source that produced a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Synthetic frames from the scripted simulator.
    Simulator,
    /// Frames captured from radio hardware.
    Hardware,
    /// Frames converted from a public dataset with a provenance entry.
    Dataset,
}

/// Where a recording's frames came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingSource {
    /// The kind of source.
    pub kind: SourceKind,
    /// Free-text detail, such as the scene file, seed and receiver ID.
    pub description: String,
}

/// The first line of a recording: format identity, nominal rate, origin and session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingHeader {
    format: String,
    version: u32,
    /// Nominal frame rate in hertz. Replay timing uses frame timestamps instead.
    pub frame_rate_hz: u64,
    /// Where the frames came from.
    pub source: RecordingSource,
    /// Session metadata that every recorded frame matches.
    pub session: CsiSession,
}

/// A failure while writing or reading a recording.
#[derive(Debug, Error)]
pub enum RecordingError {
    /// Reading or writing the underlying file failed.
    #[error("recording I/O failed: {0}")]
    Io(#[from] std::io::Error),
    /// A line is not valid JSON for the expected record.
    #[error("line {line}: invalid recording JSON: {source}")]
    Json {
        /// One-based line number.
        line: usize,
        /// The parser error.
        #[source]
        source: serde_json::Error,
    },
    /// The file has no header line.
    #[error("recording is empty")]
    Empty,
    /// The header's `format` field is missing or not [`FORMAT_NAME`].
    #[error("not a CSI recording: expected format {FORMAT_NAME:?}")]
    NotARecording,
    /// The header names a version this build cannot read.
    #[error("unsupported recording version {found}; this build reads version {FORMAT_VERSION}")]
    UnsupportedVersion {
        /// The version stated in the header.
        found: u64,
    },
    /// The header's frame rate is outside 1 Hz to 1 GHz.
    #[error("frame rate must be between 1 and {MAX_FRAME_RATE_HZ} Hz, got {0} Hz")]
    InvalidFrameRate(u64),
    /// A frame's tensor does not match the session layout.
    #[error("line {line}: {reason}")]
    LayoutMismatch {
        /// One-based line number of the frame.
        line: usize,
        /// Why the tensor does not match.
        reason: &'static str,
    },
    /// A frame's timestamp is not after the previous frame's timestamp.
    #[error("line {line}: timestamp {found} ns is not after the previous {previous} ns")]
    NonIncreasingTimestamp {
        /// One-based line number of the frame.
        line: usize,
        /// The previous frame's timestamp in nanoseconds.
        previous: u64,
        /// This frame's timestamp in nanoseconds.
        found: u64,
    },
    /// A frame holds NaN or an infinity, which JSON cannot represent.
    #[error("frame at {captured_at_ns} ns holds a non-finite CSI value")]
    NonFiniteValue {
        /// The frame's timestamp in nanoseconds.
        captured_at_ns: u64,
    },
    /// The source returned `Pending`; `record` only drains sources that never wait.
    #[error("source returned Pending; drive live sources with RecordingWriter instead")]
    SourcePending,
    /// The file ends without the footer line, so it was cut off or never finished.
    #[error("line {line}: recording ends without its end_of_recording footer")]
    Truncated {
        /// One-based number of the last line read.
        line: usize,
    },
    /// The footer's frame count differs from the number of frames read.
    #[error("line {line}: footer counts {expected} frames but {found} were read")]
    FrameCountMismatch {
        /// One-based line number of the footer.
        line: usize,
        /// The count stated in the footer.
        expected: u64,
        /// The number of frames read.
        found: u64,
    },
    /// Content follows the footer line.
    #[error("line {line}: unexpected content after the footer")]
    TrailingContent {
        /// One-based line number of the extra content.
        line: usize,
    },
    /// The source failed to produce a frame.
    #[error("source failed: {0}")]
    Source(#[from] cc_core::CsiSourceError),
}

impl RecordingHeader {
    /// Creates a header for the current format version.
    ///
    /// # Errors
    /// Returns [`RecordingError::InvalidFrameRate`] if the rate is zero or
    /// exceeds one frame per nanosecond.
    pub fn new(
        frame_rate_hz: u64,
        source: RecordingSource,
        session: CsiSession,
    ) -> Result<Self, RecordingError> {
        validate_frame_rate(frame_rate_hz)?;
        Ok(Self {
            format: FORMAT_NAME.to_owned(),
            version: FORMAT_VERSION,
            frame_rate_hz,
            source,
            session,
        })
    }

    /// The format version stated in the header.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Serialises the header as one JSON line without a trailing newline.
    ///
    /// # Errors
    /// Returns [`RecordingError::Json`] if serialisation fails.
    pub fn to_json_line(&self) -> Result<String, RecordingError> {
        serde_json::to_string(self).map_err(|source| RecordingError::Json { line: 1, source })
    }

    /// Parses and validates a header line.
    ///
    /// The format name and version are checked before the remaining fields, so
    /// a future version reports [`RecordingError::UnsupportedVersion`] rather
    /// than a field error.
    ///
    /// # Errors
    /// Returns an error if the line is not JSON, is not a CSI recording header,
    /// has an unsupported version, has invalid fields or has an invalid rate.
    pub fn from_json_line(line: &str) -> Result<Self, RecordingError> {
        let json = |source| RecordingError::Json { line: 1, source };
        let value: serde_json::Value = serde_json::from_str(line).map_err(json)?;
        if value.get("format").and_then(|f| f.as_str()) != Some(FORMAT_NAME) {
            return Err(RecordingError::NotARecording);
        }
        match value.get("version").and_then(|v| v.as_u64()) {
            Some(version) if version == u64::from(FORMAT_VERSION) => {}
            Some(found) => return Err(RecordingError::UnsupportedVersion { found }),
            None => return Err(RecordingError::NotARecording),
        }
        let header: Self = serde_json::from_value(value).map_err(json)?;
        validate_frame_rate(header.frame_rate_hz)?;
        Ok(header)
    }
}

/// The key that marks a recording's final line.
pub(crate) const FOOTER_KEY: &str = "end_of_recording";

/// The last line of a recording: `{"end_of_recording":{"frame_count":N}}`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FooterLine {
    pub end_of_recording: Footer,
}

/// The footer's contents.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Footer {
    pub frame_count: u64,
}

fn validate_frame_rate(frame_rate_hz: u64) -> Result<(), RecordingError> {
    if !(1..=MAX_FRAME_RATE_HZ).contains(&frame_rate_hz) {
        return Err(RecordingError::InvalidFrameRate(frame_rate_hz));
    }
    Ok(())
}
