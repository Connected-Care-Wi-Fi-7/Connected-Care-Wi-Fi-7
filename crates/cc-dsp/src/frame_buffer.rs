use std::collections::VecDeque;

use crate::SignalFrame;

/// A bounded queue of frame snapshots, ordered from oldest to newest.
#[derive(Debug)]
pub struct FrameBuffer {
    /// The number of frames stored in the buffer.
    length: usize,
    /// A double ended queue of frames. Newest frames pushed to the back.
    frames: VecDeque<SignalFrame>,
}

/// A rejected buffer layout or snapshot.
#[derive(Debug, thiserror::Error)]
pub enum FrameBufferError {
    /// The snapshot does not match the buffer layout.
    #[error("snapshot must contain {0} amplitudes and phases")]
    LengthMismatch(usize),
}

impl FrameBuffer {
    /// Creates an empty buffer for the supplied layout. Zero length disables storage.
    pub fn new(length: usize) -> Self {
        Self {
            length,
            frames: VecDeque::new(),
        }
    }

    /// Maximum number of retained snapshots.
    pub fn length(&self) -> usize {
        self.length
    }

    /// Returns the stored snapshots in capture order.
    pub fn frames(&self) -> &VecDeque<SignalFrame> {
        &self.frames
    }

    /// Returns the newest snapshot, if one is stored.
    pub fn back(&self) -> Option<&SignalFrame> {
        self.frames.back()
    }

    fn push(&mut self, frame: SignalFrame) -> Result<(), FrameBufferError> {
        if self.length == 0 {
            return Ok(());
        }
        if self.frames.len() == self.length {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(captured_at_ns: u64) -> SignalFrame {
        SignalFrame {
            captured_at_ns,
            amplitudes: vec![Some(1.0)],
            phases: vec![Some(0.0)],
        }
    }

    #[test]
    fn evicts_the_oldest_frame() {
        let mut buffer = FrameBuffer::new(2);
        for timestamp in 0..3 {
            buffer.push_copy(&frame(timestamp));
        }

        let timestamps: Vec<_> = buffer
            .read_frames()
            .iter()
            .map(|frame| frame.captured_at_ns)
            .collect();
        assert_eq!(timestamps, [1, 2]);
        assert_eq!(buffer.read_back().unwrap().captured_at_ns, 2);
    }

    #[test]
    fn saves_a_copy_of_the_frame() {
        let mut buffer = FrameBuffer::new(1);
        let mut input = frame(0);
        buffer.push_copy(&input);
        input.captured_at_ns = 100;
        input.amplitudes[0] = None;
        input.phases[0] = Some(2.0);
        let copy = buffer.read_back().unwrap();
        assert_eq!(copy.captured_at_ns, 0);
        assert_eq!(copy.amplitudes, [Some(1.0)]);
        assert_eq!(copy.phases, [Some(0.0)]);
    }

    #[test]
    fn zero_capacity_discards_copied_and_owned_frames() {
        let mut buffer = FrameBuffer::new(0);

        buffer.push_copy(&frame(0));
        buffer.push_snapshot(frame(1));

        assert!(buffer.read_frames().is_empty());
        assert!(buffer.read_back().is_none());
    }
}
