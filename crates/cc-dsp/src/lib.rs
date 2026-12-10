//! Signal processing for Connected Care CSI frames.
#![forbid(unsafe_code)]

mod background_remover;
mod frame_buffer;
mod hampel_filter;
#[cfg(feature = "history-heatmap")]
mod history_heatmap;
mod phase_residuals;
mod phase_unwrapper;
mod pipeline;
mod processed_frame;
mod signal_frame;
mod signal_session;
mod wavelet_denoiser;

pub use background_remover::{Background, remove_background};
pub use frame_buffer::FrameBuffer;
pub use hampel_filter::{HampelConfig, hampel_filter};
pub use phase_residuals::remove_linear_offset;
pub use phase_unwrapper::{unwrap_over_frames, unwrap_over_subcarriers};
#[cfg(feature = "history-heatmap")]
pub use pipeline::{ProcessAndPlotError, process_and_plot_frame};
pub use pipeline::{create_session, process_frame};
pub use processed_frame::ProcessedFrameExt;
pub use signal_frame::SignalFrame;
pub use signal_session::SignalSession;
pub use wavelet_denoiser::{InvalidHaarLevels, WaveletConfig, wavelet_denoise};
