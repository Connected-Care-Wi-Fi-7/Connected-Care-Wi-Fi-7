//! Signal processing for Connected Care CSI frames.
#![forbid(unsafe_code)]

mod background_remover;
mod frame_buffer;
pub mod graphs;
mod hampel_filter;
mod phase_residuals;
mod phase_unwrapper;
mod pipeline;
mod processed_frame;
mod signal_frame;
mod signal_session;
mod wavelet_denoiser;

pub use background_remover::{Background, BackgroundError, remove_background};
pub use frame_buffer::{FrameBuffer, FrameBufferError};
pub use graphs::{HeatmapError, render_heatmap};
pub use hampel_filter::{HampelConfig, HampelConfigError, hampel_filter};
pub use phase_residuals::remove_linear_offset;
pub use phase_unwrapper::{unwrap_over_frames, unwrap_over_subcarriers};
pub use pipeline::{Pipeline, PipelineError, Stage};
pub use processed_frame::{ProcessedFrameError, ProcessedFrameExt};
pub use signal_frame::{SignalFrame, SignalFrameError};
pub use signal_session::{SignalSession, SignalSessionError};
pub use wavelet_denoiser::{WaveletConfig, WaveletConfigError, wavelet_denoise};
