use std::collections::VecDeque;

use cc_core::CsiLayout;

use crate::{Background, HampelConfig, SignalFrame, WaveletConfig};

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

/// Independent frame histories for input and each DSP stage.
#[derive(Debug)]
pub struct SignalHistory {
    /// Settings for the Hampel filter.
    pub hampel_config: HampelConfig,
    /// Settings for the wavelet denoiser.
    pub wavelet_config: WaveletConfig,
    /// Background estimate for background remover.
    pub background: Background,
    /// Frames before processing.
    pub inputs: FrameBuffer,
    /// Frames after phase unwrapping across subcarriers.
    pub unwrapped_subcarriers: FrameBuffer,
    /// Frames after phase unwrapping across captures.
    pub unwrapped_frames: FrameBuffer,
    /// Frames after linear phase offset removal.
    pub phase_residuals: FrameBuffer,
    /// Snapshots for the Hampel filter stage.
    pub hampel_filtered: FrameBuffer,
    /// Snapshots for the wavelet denoising stage.
    pub wavelet_denoised: FrameBuffer,
    /// Snapshots for the background amplitude removal stage.
    pub background_removed: FrameBuffer,
}

impl SignalHistory {
    /// Creates empty histories with the same capacity for each stage.
    pub fn new(layout: &CsiLayout, length: usize) -> Self {
        Self {
            hampel_config: HampelConfig::default(),
            wavelet_config: WaveletConfig::default(),
            background: Background::new(layout),
            inputs: FrameBuffer::new(length),
            unwrapped_subcarriers: FrameBuffer::new(length),
            unwrapped_frames: FrameBuffer::new(length),
            phase_residuals: FrameBuffer::new(length),
            hampel_filtered: FrameBuffer::new(length),
            wavelet_denoised: FrameBuffer::new(length),
            background_removed: FrameBuffer::new(length),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> CsiLayout {
        CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![0],
        }
    }

    fn frame(captured_at_ns: u64) -> SignalFrame {
        SignalFrame {
            captured_at_ns,
            amplitudes: vec![Some(1.0)],
            phases: vec![Some(0.0)],
        }
    }

    #[test]
    fn evicts_the_oldest_frame_in_the_selected_queue() {
        let mut history = SignalHistory::new(&layout(), 2);
        history.unwrapped_frames.push_copy(&frame(0));
        for timestamp in 0..3 {
            history.inputs.push_copy(&frame(timestamp));
        }
        let timestamps: Vec<_> = history
            .inputs
            .read_frames()
            .iter()
            .map(|frame| frame.captured_at_ns)
            .collect();

        assert_eq!(timestamps, [1, 2]);
        assert_eq!(history.inputs.read_back().unwrap().captured_at_ns, 2);
        assert_eq!(
            history.unwrapped_frames.read_back().unwrap().captured_at_ns,
            0
        );
        assert!(history.unwrapped_subcarriers.read_frames().is_empty());
    }

    #[test]
    fn saves_a_copy_of_the_frame() {
        let mut history = SignalHistory::new(&layout(), 1);
        let mut input = frame(0);
        history.inputs.push_copy(&input);
        input.captured_at_ns = 100;
        input.amplitudes[0] = None;
        input.phases[0] = Some(2.0);
        let copy = history.inputs.read_back().unwrap();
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
