use cc_core::CsiLayout;

use crate::{Background, FrameBuffer, HampelConfig, WaveletConfig};

/// Fixed CSI layout, processing settings, and frame history for one DSP session.
#[derive(Debug)]
pub struct SignalSession {
    layout: CsiLayout,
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

impl SignalSession {
    /// Copies the layout and creates empty stage histories with the given capacity.
    pub fn new(layout: &CsiLayout, length: usize) -> Self {
        Self {
            layout: layout.clone(),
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

    /// Borrows the fixed CSI layout for this session.
    pub fn layout(&self) -> &CsiLayout {
        &self.layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SignalFrame;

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
    fn owns_a_copy_of_the_session_layout() {
        let mut layout = layout();
        let session = SignalSession::new(&layout, 1);
        layout.tx_count = 2;
        layout.rx_count = 2;
        layout.subcarrier_indices.push(1);

        let session_layout = session.layout();
        assert_eq!((session_layout.tx_count, session_layout.rx_count), (1, 1));
        assert_eq!(session_layout.subcarrier_indices, [0]);
        assert_eq!(session.background.amplitudes.len(), 1);
    }

    #[test]
    fn keeps_stage_queues_independent() {
        let mut session = SignalSession::new(&layout(), 2);
        session.unwrapped_frames.push_copy(&frame(0));
        session.inputs.push_copy(&frame(1));

        assert_eq!(session.inputs.read_back().unwrap().captured_at_ns, 1);
        assert_eq!(
            session.unwrapped_frames.read_back().unwrap().captured_at_ns,
            0
        );
        assert!(session.unwrapped_subcarriers.read_frames().is_empty());
    }
}
