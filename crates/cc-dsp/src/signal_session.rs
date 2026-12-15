use cc_core::CsiLayout;

use crate::{
    Background, FrameBuffer, HampelConfig, SignalFrame, WaveletConfig,
    background_remover::BackgroundError, hampel_filter::HampelConfigError,
    wavelet_denoiser::WaveletConfigError,
};

/// Settings for a new stream. Changing settings requires starting a new session.
#[derive(Debug, Clone, Copy)]
pub struct SessionConfig {
    /// Number of completed captures retained per stage. Zero disables history.
    pub history_length: usize,
    /// Trailing window including the current capture, at least three.
    pub hampel_window: usize,
    /// Non-negative outlier cutoff in scaled median absolute deviations.
    pub hampel_threshold: f64,
    /// Haar decomposition depth, from zero (disabled) through two.
    pub wavelet_levels: u32,
    /// Non-negative denoising threshold in linear amplitude units.
    pub amplitude_threshold: f64,
    /// Non-negative denoising threshold in radians.
    pub phase_threshold: f64,
    /// Weight given to the latest amplitude, from zero to one inclusive.
    pub background_rate: f64,
}

impl Default for SessionConfig {
    fn default() -> Self {
        let hampel = HampelConfig::default();
        let wavelet = WaveletConfig::default();
        Self {
            history_length: 16,
            hampel_window: hampel.window_size(),
            hampel_threshold: hampel.threshold(),
            wavelet_levels: wavelet.levels(),
            amplitude_threshold: wavelet.amplitude_threshold(),
            phase_threshold: wavelet.phase_threshold(),
            background_rate: 0.1,
        }
    }
}

/// Fixed CSI layout, processing settings, and frame history for one DSP session.
#[derive(Debug)]
pub struct SignalSession {
    layout: CsiLayout,
    hampel_config: HampelConfig,
    wavelet_config: WaveletConfig,
    background: Background,
    inputs: FrameBuffer,
    unwrapped_subcarriers: FrameBuffer,
    unwrapped_frames: FrameBuffer,
    phase_residuals: FrameBuffer,
    hampel_filtered: FrameBuffer,
    wavelet_denoised: FrameBuffer,
    background_removed: FrameBuffer,
}

/// A rejected session setting or capture.
#[derive(Debug, thiserror::Error)]
pub enum SignalSessionError {
    /// Invalid outlier filter settings.
    #[error(transparent)]
    Hampel(#[from] HampelConfigError),
    /// Invalid denoising settings.
    #[error(transparent)]
    Wavelet(#[from] WaveletConfigError),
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
    /// Validates settings and sizes all state from the same fixed layout.
    pub fn new(layout: &CsiLayout, config: SessionConfig) -> Result<Self, SignalSessionError> {
        let history_length = config.history_length;
        let hampel_config = HampelConfig::new(config.hampel_window, config.hampel_threshold)?;
        let wavelet_config = WaveletConfig::new(
            config.wavelet_levels,
            config.amplitude_threshold,
            config.phase_threshold,
        )?;
        let background = Background::new(layout, config.background_rate)?;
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
    #[cfg(any(test, feature = "heatmaps"))]
    pub fn wavelet_denoised(&self) -> &FrameBuffer {
        &self.wavelet_denoised
    }

    /// Returns the history after background subtraction.
    pub fn background_removed(&self) -> &FrameBuffer {
        &self.background_removed
    }

    /// Returns a mutable reference to the background.
    pub(crate) fn background_mut(&mut self) -> &mut Background {
        &mut self.background
    }

    /// Checks all snapshot shapes and timestamps before advancing the buffers.
    pub fn commit_capture(&mut self, frames: [SignalFrame; 7]) -> Result<(), SignalSessionError> {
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
