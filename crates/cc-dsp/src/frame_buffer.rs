use std::collections::VecDeque;

use crate::SignalFrame;

/// A bounded queue of frame snapshots, ordered from oldest to newest.
#[derive(Debug)]
pub struct FrameBuffer {
    length: usize,
    frames: VecDeque<SignalFrame>,
}

impl FrameBuffer {
    /// Creates an empty buffer with the supplied capacity. Zero length disables storage.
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
        if self.length() == 0 {
            return;
        }
        if self.frames.len() == self.length {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }
}
