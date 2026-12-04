use std::collections::VecDeque;

use crate::SignalFrame;

/// A bounded queue of frame snapshots, ordered from oldest to newest.
#[derive(Debug, Default)]
pub struct FrameBuffer {
    length: usize,
    frames: VecDeque<SignalFrame>,
}

impl FrameBuffer {
    /// Creates an empty buffer. A length of zero disables storage.
    pub fn new(length: usize) -> Self {
        Self {
            length,
            ..Default::default()
        }
    }

    /// Returns the stored snapshots in capture order.
    pub fn read_frames(&self) -> &VecDeque<SignalFrame> {
        &self.frames
    }

    /// Returns the newest snapshot, if one is stored.
    pub fn read_back(&self) -> Option<&SignalFrame> {
        self.frames.back()
    }

    /// Saves a copy of the frame, evicting the oldest snapshot if full.
    pub fn push_copy(&mut self, frame: &SignalFrame) {
        if self.length != 0 {
            self.push_snapshot(frame.clone());
        }
    }

    /// Saves an owned snapshot, evicting the oldest snapshot if full.
    pub(crate) fn push_snapshot(&mut self, frame: SignalFrame) {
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
