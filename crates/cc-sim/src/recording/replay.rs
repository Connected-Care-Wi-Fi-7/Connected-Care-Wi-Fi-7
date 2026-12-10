use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

use cc_core::{CsiFrame, CsiPoll, CsiSession, CsiSource, CsiSourceError};

use super::{RecordingError, RecordingHeader};

/// A [`CsiSource`] that replays a recording's frames with their recorded timestamps.
///
/// The header is read and validated on construction, so the session is known
/// before the first poll. Each frame is checked as it is read: it must match
/// the session layout and have a timestamp after the previous frame's.
/// A malformed or cut-off line is reported as a
/// [`CsiSourceError::ReadFailed`] wrapping a [`RecordingError`] with its line
/// number, after every complete frame before it has been returned.
pub struct ReplaySource<R> {
    reader: R,
    header: RecordingHeader,
    line: usize,
    previous_ns: Option<u64>,
    ended: bool,
}

impl ReplaySource<BufReader<File>> {
    /// Opens a recording file and reads its header.
    ///
    /// # Errors
    /// Returns an error if the file cannot be opened or its header is invalid.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, RecordingError> {
        Self::from_reader(BufReader::new(File::open(path)?))
    }
}

impl<R: BufRead> ReplaySource<R> {
    /// Reads and validates the header from any buffered reader.
    ///
    /// # Errors
    /// Returns [`RecordingError::Empty`] for an empty input, or an error if
    /// the header line cannot be read or is invalid.
    pub fn from_reader(mut reader: R) -> Result<Self, RecordingError> {
        let mut text = String::new();
        if reader.read_line(&mut text)? == 0 {
            return Err(RecordingError::Empty);
        }
        let header = RecordingHeader::from_json_line(&text)?;
        Ok(Self {
            reader,
            header,
            line: 1,
            previous_ns: None,
            ended: false,
        })
    }

    /// The recording's header.
    pub fn header(&self) -> &RecordingHeader {
        &self.header
    }

    /// Reads and validates the next frame, or returns `None` at end of file.
    pub(crate) fn read_frame(&mut self) -> Result<Option<CsiFrame>, RecordingError> {
        if self.ended {
            return Ok(None);
        }
        let mut text = String::new();
        if self.reader.read_line(&mut text)? == 0 {
            self.ended = true;
            return Ok(None);
        }
        self.line += 1;
        let line = self.line;
        let frame: CsiFrame =
            serde_json::from_str(&text).map_err(|source| RecordingError::Json { line, source })?;
        frame
            .csi
            .validate_for(&self.header.session.layout)
            .map_err(|reason| RecordingError::LayoutMismatch { line, reason })?;
        if let Some(previous) = self.previous_ns
            && frame.captured_at_ns <= previous
        {
            return Err(RecordingError::NonIncreasingTimestamp {
                line,
                previous,
                found: frame.captured_at_ns,
            });
        }
        self.previous_ns = Some(frame.captured_at_ns);
        Ok(Some(frame))
    }
}

impl<R: BufRead + Send> CsiSource for ReplaySource<R> {
    fn session(&self) -> &CsiSession {
        &self.header.session
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        match self.read_frame() {
            Ok(Some(frame)) => Ok(CsiPoll::Frame(frame)),
            Ok(None) => Ok(CsiPoll::EndOfStream),
            Err(error) => Err(CsiSourceError::ReadFailed {
                source: Box::new(error),
            }),
        }
    }
}
