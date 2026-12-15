#![forbid(unsafe_code)]

mod background_remover;
mod feature_extraction;
mod frame_buffer;
#[cfg(feature = "heatmaps")]
mod graphs;
mod hampel_filter;
mod phase_residuals;
mod phase_unwrapper;
mod pipeline;
mod processed_frame;
mod signal_frame;
mod signal_session;
mod wavelet_denoiser;

pub use feature_extraction::{Antennas, Side};
#[cfg(feature = "heatmaps")]
pub use graphs::HeatmapError;
pub use pipeline::{Pipeline, PipelineError, Stage};
pub use signal_frame::SignalFrame;
pub use signal_session::SessionConfig;

use background_remover::{Background, remove_background};
use frame_buffer::FrameBuffer;
#[cfg(feature = "heatmaps")]
use graphs::render_heatmap;
use hampel_filter::{HampelConfig, hampel_filter};
use phase_residuals::remove_linear_offset;
use phase_unwrapper::{unwrap_over_frames, unwrap_over_subcarriers};
use processed_frame::{ProcessedFrameError, ProcessedFrameExt};
use signal_frame::SignalFrameError;
use signal_session::{SignalSession, SignalSessionError};
use wavelet_denoiser::{WaveletConfig, wavelet_denoise};

#[cfg(test)]
#[path = "../tests/pipeline.rs"]
mod tests;
