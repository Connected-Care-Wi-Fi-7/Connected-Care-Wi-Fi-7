use cc_core::CsiLayout;

use crate::{
    Background, FrameBuffer, HampelConfig, SignalFrame, WaveletConfig,
    background_remover::BackgroundError, frame_buffer::FrameBufferError,
};

/// Fixed CSI layout, processing settings, and frame history for one DSP session.
#[derive(Debug)]
pub struct SignalSession {
    layout: CsiLayout,
    /// Settings for the Hampel filter.
    hampel_config: HampelConfig,
    /// Settings for the wavelet denoiser.
    wavelet_config: WaveletConfig,
    /// Background estimate for background remover.
    background: Background,
    /// Frames before processing.
    inputs: FrameBuffer,
    /// Frames after phase unwrapping across subcarriers.
    unwrapped_subcarriers: FrameBuffer,
    /// Frames after phase unwrapping across captures.
    unwrapped_frames: FrameBuffer,
    /// Frames after linear phase offset removal.
    phase_residuals: FrameBuffer,
    /// Snapshots for the Hampel filter stage.
    hampel_filtered: FrameBuffer,
    /// Snapshots for the wavelet denoising stage.
    wavelet_denoised: FrameBuffer,
    /// Snapshots for the background amplitude removal stage.
    background_removed: FrameBuffer,
}

/// A rejected session setting or capture.
#[derive(Debug, thiserror::Error)]
pub enum SignalSessionError {
    /// The history layout or a snapshot is invalid.
    #[error(transparent)]
    Buffer(#[from] FrameBufferError),
    /// The background adaptation rate is invalid.
    #[error(transparent)]
    Background(#[from] BackgroundError),
    /// The background contains an invalid rate or estimate, or has the wrong size.
    #[error("invalid background for the session layout")]
    InvalidBackground,
    /// A snapshot does not fit the session layout.
    #[error(transparent)]
    Frame(#[from] crate::signal_frame::SignalFrameError),
    /// The snapshots belong to different captures.
    #[error("stage snapshots must share a capture timestamp")]
    TimestampMismatch,
}

impl SignalSession {
    /// Copies the layout and creates empty stage histories with the given capacity.
    /// `history_length` is the length of the rolling window of past frames being stored.
    pub fn new(
        layout: &CsiLayout, 
        history_length: usize,
        hampel_config: HampelConfig,
        wavelet_config: WaveletConfig,
        background: Background
    ) -> Result<Self, SignalSessionError> {

        Ok(Self {
            layout: layout.clone(),
            hampel_config,
            wavelet_config,
            background,
            inputs: FrameBuffer::new(history_length),
            unwrapped_subcarriers: FrameBuffer::new(history_length),
            unwrapped_frames: FrameBuffer::new(history_length),
            phase_residuals: FrameBuffer::new(history_length),
            hampel_filtered: FrameBuffer::new(history_length),
            wavelet_denoised: FrameBuffer::new(history_length),
            background_removed: FrameBuffer::new(history_length),
        })
    }

    /// Borrows the fixed CSI layout for this session.
    pub fn layout(&self) -> &CsiLayout {
        &self.layout
    }

    /// Returns the current Hampel settings.
    pub fn hampel_config(&self) -> &HampelConfig {
        &self.hampel_config
    }

    /// Returns the current wavelet settings.
    pub fn wavelet_config(&self) -> &WaveletConfig {
        &self.wavelet_config
    }

    /// Borrows the current background estimates and adaptation rate.
    pub fn background(&self) -> &Background {
        &self.background
    }

    /// Returns the history before processing.
    pub fn inputs(&self) -> &FrameBuffer {
        &self.inputs
    }

    /// Returns the history after subcarrier unwrapping.
    pub fn unwrapped_subcarriers(&self) -> &FrameBuffer {
        &self.unwrapped_subcarriers
    }

    /// Returns the history after temporal unwrapping.
    pub fn unwrapped_frames(&self) -> &FrameBuffer {
        &self.unwrapped_frames
    }

    /// Returns the history after linear phase removal.
    pub fn phase_residuals(&self) -> &FrameBuffer {
        &self.phase_residuals
    }

    /// Returns the history after Hampel filtering.
    pub fn hampel_filtered(&self) -> &FrameBuffer {
        &self.hampel_filtered
    }

    /// Returns the history after wavelet denoising.
    pub fn wavelet_denoised(&self) -> &FrameBuffer {
        &self.wavelet_denoised
    }

    /// Returns the history after background subtraction.
    pub fn background_removed(&self) -> &FrameBuffer {
        &self.background_removed
    }

    /// Returns a mutable reference to the background.
    pub fn background_mut(&mut self) -> &mut Background {
        &mut self.background
    }

    /// Checks all snapshot shapes and timestamps before advancing the buffers.
    pub fn commit_capture(
        &mut self,
        frames: [SignalFrame; 7],
    ) -> Result<(), SignalSessionError> {

        for frame in &frames {
            frame.validate_for(&self.layout)?;
            if frame.captured_at_ns() != frames[0].captured_at_ns() {
                return Err(SignalSessionError::TimestampMismatch);
            }
        }
        let buffers = [
            &mut self.inputs,
            &mut self.unwrapped_subcarriers,
            &mut self.unwrapped_frames,
            &mut self.phase_residuals,
            &mut self.hampel_filtered,
            &mut self.wavelet_denoised,
            &mut self.background_removed,
        ];
        for (buffer, frame) in buffers.into_iter().zip(frames) {
            buffer.push(frame);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(layout: &CsiLayout) -> SignalSession {
        SignalSession::new(
            layout,
            2,
            HampelConfig::default(),
            WaveletConfig::default(),
            Background::new(layout, 0.1).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn owns_a_copy_of_the_session_layout() {
        let mut layout = SignalFrame::synthetic_layout(1, 1, 1);
        let session = session(&layout);
        layout.tx_count = 2;
        layout.rx_count = 2;
        layout.subcarrier_indices.push(2);
        assert_eq!(session.layout().tx_count, 1);
        assert_eq!(session.layout().rx_count, 1);
        assert_eq!(session.layout().subcarrier_indices, [1]);
        assert_eq!(session.background().amplitudes(), [None]);
    }

    #[test]
    fn keeps_stage_queues_independent() {
        let mut session = session(&SignalFrame::synthetic_layout(10, 10, 30));
        let snapshots = std::array::from_fn(|stage| {
            let mut frame = SignalFrame::synthetic(1);
            frame.amplitudes_mut()[0] = Some(stage as f64);
            frame
        });
        session.commit_capture(snapshots).unwrap();
        for (stage, buffer) in histories(&session).into_iter().enumerate() {
            assert_eq!(buffer.frames().len(), 1);
            assert_eq!(buffer.back().unwrap().amplitudes()[0], Some(stage as f64));
        }
    }

    fn histories(session: &SignalSession) -> [&FrameBuffer; 7] {
        [
            session.inputs(),
            session.unwrapped_subcarriers(),
            session.unwrapped_frames(),
            session.phase_residuals(),
            session.hampel_filtered(),
            session.wavelet_denoised(),
            session.background_removed(),
        ]
    }
}
