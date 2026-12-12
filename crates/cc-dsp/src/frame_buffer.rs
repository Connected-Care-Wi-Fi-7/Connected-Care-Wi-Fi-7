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

    pub(crate) fn push(&mut self, frame: SignalFrame) {
        if self.length == 0 {
            return;
        }
        if self.frames.len() == self.length {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_the_oldest_frame() {
        let mut buffer = FrameBuffer::new(2);
        for seed in 0..3 {
            buffer.push(SignalFrame::synthetic(seed));
        }
        let timestamps: Vec<_> = buffer
            .frames()
            .iter()
            .map(SignalFrame::captured_at_ns)
            .collect();
        assert_eq!(timestamps, [1, 2]);
        assert_eq!(buffer.back().unwrap().captured_at_ns(), 2);
    }

    #[test]
    fn stored_snapshot_is_independent_of_the_original() {
        let mut buffer = FrameBuffer::new(1);
        let mut input = SignalFrame::synthetic(0);
        let amplitude = input.amplitudes()[0];
        let phase = input.phases()[0];
        buffer.push(input.clone());
        input.amplitudes_mut()[0] = Some(-1.0);
        input.phases_mut()[0] = Some(10.0);
        let snapshot = buffer.back().unwrap();
        assert_eq!(snapshot.captured_at_ns(), 0);
        assert_eq!(snapshot.amplitudes()[0], amplitude);
        assert_eq!(snapshot.phases()[0], phase);
    }

    #[test]
    fn zero_capacity_discards_copied_and_owned_frames() {
        let mut buffer = FrameBuffer::new(0);
        let frame = SignalFrame::synthetic(1);
        buffer.push(frame.clone());
        buffer.push(frame);
        assert!(buffer.frames().is_empty());
        assert!(buffer.back().is_none());
    }
}
