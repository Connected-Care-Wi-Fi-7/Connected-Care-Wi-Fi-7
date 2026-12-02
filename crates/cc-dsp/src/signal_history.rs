use std::{collections::VecDeque, num::NonZeroUsize};

use crate::SignalFrame;

/// Stages of the DSP pipeline.
#[derive(Clone, Copy, Debug)]
pub enum SignalStage {
    Input,
    UnwrapSubcarriers,
    UnwrapFrames,
    /// After removing linear phase offsets.
    PhaseResiduals,
}

/// Rolling window history of frames at each stage of the pipeline.
#[derive(Debug)]
pub struct SignalHistory {
    capacity: NonZeroUsize,
    frames: [VecDeque<SignalFrame>; 4],
}

impl SignalHistory {
    /// Creates empty queues with the same maximum frame count per stage.
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            frames: Default::default(),
        }
    }

    /// Returns the saved frames for a stage, oldest first.
    pub fn frames(&self, stage: SignalStage) -> &VecDeque<SignalFrame> {
        &self.frames[stage as usize]
    }

    /// Push a copy of the frame to the end of the history (closest temporally).
    /// Pops from the front automatically if the history is full.
    pub fn push_back(&mut self, stage: SignalStage, frame: &SignalFrame) {
        self.push_snapshot(stage, frame.clone());
    }

    pub(crate) fn push_snapshot(&mut self, stage: SignalStage, frame: SignalFrame) {
        let frames = &mut self.frames[stage as usize];
        if frames.len() == self.capacity.get() {
            frames.pop_front();
        }
        frames.push_back(frame);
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
    fn evicts_the_oldest_frame_in_the_selected_queue() {
        let mut history = SignalHistory::new(NonZeroUsize::new(2).unwrap());
        history.push_back(SignalStage::UnwrapFrames, &frame(0));
        for timestamp in 0..3 {
            history.push_back(SignalStage::Input, &frame(timestamp));
        }

        let timestamps: Vec<_> = history
            .frames(SignalStage::Input)
            .iter()
            .map(|frame| frame.captured_at_ns)
            .collect();
        assert_eq!(timestamps, [1, 2]);
        assert_eq!(
            history.frames(SignalStage::UnwrapFrames)[0].captured_at_ns,
            0
        );
        assert!(history.frames(SignalStage::UnwrapSubcarriers).is_empty());
    }

    #[test]
    fn saves_a_copy_of_the_frame() {
        let mut history = SignalHistory::new(NonZeroUsize::MIN);
        let mut input = frame(0);
        history.push_back(SignalStage::Input, &input);
        input.phases[0] = None;

        assert_eq!(history.frames(SignalStage::Input)[0].phases, [Some(0.0)]);
    }
}
