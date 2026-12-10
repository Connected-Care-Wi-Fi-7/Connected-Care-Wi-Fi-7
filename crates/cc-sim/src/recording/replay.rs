use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
    time::Duration,
};

use cc_core::{CsiFrame, CsiPoll, CsiSession, CsiSource, CsiSourceError};

use super::{
    Pacing, RecordingError, RecordingHeader, ReplayClock, SystemClock,
    format::{FOOTER_KEY, FooterLine},
};

/// A [`CsiSource`] that replays a recording's frames with their recorded timestamps.
///
/// Frames are released as fast as possible by default; see [`Pacing`] for
/// real-time replay. Polling never blocks.
///
/// The header is read and validated on construction, so the session is known
/// before the first poll. Each frame is checked as it is read: it must match
/// the session layout and have a timestamp after the previous frame's.
/// A malformed or cut-off line is reported as a
/// [`CsiSourceError::ReadFailed`] wrapping a [`RecordingError`] with its line
/// number, after every complete frame before it has been returned. The error
/// ends the stream: later polls return `EndOfStream`. The stream
/// must close with the footer written by [`super::RecordingWriter::finish`];
/// reaching end of file without it is [`RecordingError::Truncated`].
pub struct ReplaySource<R> {
    reader: R,
    header: RecordingHeader,
    line: usize,
    previous_ns: Option<u64>,
    frames_read: u64,
    ended: bool,
    pacing: Pacing,
    clock: Box<dyn ReplayClock>,
    started_at: Option<Duration>,
    first_ns: Option<u64>,
    held: Option<CsiFrame>,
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
            frames_read: 0,
            ended: false,
            pacing: Pacing::default(),
            clock: Box::new(SystemClock::new()),
            started_at: None,
            first_ns: None,
            held: None,
        })
    }

    /// Sets how quickly frames are released. Call before the first poll.
    pub fn with_pacing(mut self, pacing: Pacing) -> Self {
        self.pacing = pacing;
        self
    }

    /// Replaces the system clock used for real-time pacing, for example with
    /// a manually advanced clock in tests. Call before the first poll.
    pub fn with_clock(mut self, clock: impl ReplayClock + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// The recording's header.
    pub fn header(&self) -> &RecordingHeader {
        &self.header
    }

    /// Reads and validates the next frame, or returns `None` once the footer
    /// has been read. After any error the stream is over and later calls
    /// return `None`.
    fn read_frame(&mut self) -> Result<Option<CsiFrame>, RecordingError> {
        if self.ended {
            return Ok(None);
        }
        let result = self.read_next();
        if result.is_err() {
            self.ended = true;
        }
        result
    }

    fn read_next(&mut self) -> Result<Option<CsiFrame>, RecordingError> {
        let mut text = String::new();
        if self.reader.read_line(&mut text)? == 0 {
            return Err(RecordingError::Truncated { line: self.line });
        }
        self.line += 1;
        let line = self.line;
        if text.contains(&format!("\"{FOOTER_KEY}\"")) {
            self.read_footer(&text)?;
            return Ok(None);
        }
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
        self.frames_read += 1;
        Ok(Some(frame))
    }

    /// Checks the footer's count and that nothing follows it, then ends the stream.
    fn read_footer(&mut self, text: &str) -> Result<(), RecordingError> {
        let line = self.line;
        let footer: FooterLine =
            serde_json::from_str(text).map_err(|source| RecordingError::Json { line, source })?;
        let expected = footer.end_of_recording.frame_count;
        if expected != self.frames_read {
            return Err(RecordingError::FrameCountMismatch {
                line,
                expected,
                found: self.frames_read,
            });
        }
        let mut rest = String::new();
        if self.reader.read_line(&mut rest)? != 0 {
            return Err(RecordingError::TrailingContent { line: line + 1 });
        }
        self.ended = true;
        Ok(())
    }
}

impl<R: BufRead + Send> CsiSource for ReplaySource<R> {
    fn session(&self) -> &CsiSession {
        &self.header.session
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        let frame = match self.held.take() {
            Some(frame) => frame,
            None => match self.read_frame() {
                Ok(Some(frame)) => frame,
                Ok(None) => return Ok(CsiPoll::EndOfStream),
                Err(error) => {
                    return Err(CsiSourceError::ReadFailed {
                        source: Box::new(error),
                    });
                }
            },
        };
        if self.pacing == Pacing::RealTime {
            let now = self.clock.now();
            let started_at = *self.started_at.get_or_insert(now);
            let first_ns = *self.first_ns.get_or_insert(frame.captured_at_ns);
            // Timestamps increase, so the offset from the first frame cannot underflow.
            let due = Duration::from_nanos(frame.captured_at_ns - first_ns);
            if now.saturating_sub(started_at) < due {
                self.held = Some(frame);
                return Ok(CsiPoll::Pending);
            }
        }
        Ok(CsiPoll::Frame(frame))
    }
}
