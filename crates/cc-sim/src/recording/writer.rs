use std::io::Write;

use cc_core::{CsiFrame, CsiPoll, CsiSource};

use super::{
    RecordingError, RecordingHeader, RecordingSource,
    format::{Footer, FooterLine},
};

/// Writes a header and then frames to any [`Write`] sink as JSON Lines.
///
/// Frames are checked against the header's session layout, must have strictly
/// increasing timestamps and must hold only finite values. Wrap files in a
/// [`std::io::BufWriter`]. Call [`RecordingWriter::finish`] to write the
/// footer and flush: without the footer, replay reports the file as truncated.
pub struct RecordingWriter<W: Write> {
    sink: W,
    header: RecordingHeader,
    previous_ns: Option<u64>,
    frames_written: usize,
}

impl<W: Write> RecordingWriter<W> {
    /// Writes the header line and returns a writer ready for frames.
    ///
    /// # Errors
    /// Returns an error if the header cannot be serialised or written.
    pub fn create(mut sink: W, header: RecordingHeader) -> Result<Self, RecordingError> {
        writeln!(sink, "{}", header.to_json_line()?)?;
        Ok(Self {
            sink,
            header,
            previous_ns: None,
            frames_written: 0,
        })
    }

    /// Validates and appends one frame.
    ///
    /// # Errors
    /// Returns an error if the frame does not match the session layout, does
    /// not follow the previous timestamp, holds a non-finite value, or cannot
    /// be written. Nothing is written for a rejected frame.
    pub fn write_frame(&mut self, frame: &CsiFrame) -> Result<(), RecordingError> {
        let line = self.frames_written + 2;
        let layout = &self.header.session.layout;
        frame
            .csi
            .validate_for(layout)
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
        if !is_finite(frame, layout) {
            return Err(RecordingError::NonFiniteValue {
                captured_at_ns: frame.captured_at_ns,
            });
        }
        let json =
            serde_json::to_string(frame).map_err(|source| RecordingError::Json { line, source })?;
        writeln!(self.sink, "{json}")?;
        self.previous_ns = Some(frame.captured_at_ns);
        self.frames_written += 1;
        Ok(())
    }

    /// The number of frames written so far.
    pub fn frames_written(&self) -> usize {
        self.frames_written
    }

    /// Writes the footer with the frame count, flushes the sink and returns it.
    ///
    /// # Errors
    /// Returns an error if the footer cannot be written or flushing fails.
    pub fn finish(mut self) -> Result<W, RecordingError> {
        let footer = FooterLine {
            end_of_recording: Footer {
                frame_count: self.frames_written as u64,
            },
        };
        let line = self.frames_written + 2;
        let json = serde_json::to_string(&footer)
            .map_err(|source| RecordingError::Json { line, source })?;
        writeln!(self.sink, "{json}")?;
        self.sink.flush()?;
        Ok(self.sink)
    }
}

/// Records every frame of a source that never returns `Pending`, such as the
/// simulator, until it reaches end of stream. Returns the sink and frame count.
///
/// The header takes its session from the source. For live sources, poll in
/// your own loop and pass each frame to [`RecordingWriter::write_frame`].
///
/// # Errors
/// Returns [`RecordingError::SourcePending`] if the source returns `Pending`,
/// or any source, validation or write error.
pub fn record<W: Write>(
    source: &mut dyn CsiSource,
    sink: W,
    frame_rate_hz: u64,
    origin: RecordingSource,
) -> Result<(W, usize), RecordingError> {
    let header = RecordingHeader::new(frame_rate_hz, origin, source.session().clone())?;
    let mut writer = RecordingWriter::create(sink, header)?;
    loop {
        match source.poll_frame()? {
            CsiPoll::Frame(frame) => writer.write_frame(&frame)?,
            CsiPoll::Pending => return Err(RecordingError::SourcePending),
            CsiPoll::EndOfStream => break,
        }
    }
    let count = writer.frames_written();
    Ok((writer.finish()?, count))
}

fn is_finite(frame: &CsiFrame, layout: &cc_core::CsiLayout) -> bool {
    (0..layout.tx_count).all(|tx| {
        (0..layout.rx_count).all(|rx| {
            (0..layout.subcarrier_indices.len()).all(|tone| {
                match frame.csi.get(layout, tx, rx, tone) {
                    Some(Some(value)) => value.real.is_finite() && value.imaginary.is_finite(),
                    _ => true,
                }
            })
        })
    })
}
