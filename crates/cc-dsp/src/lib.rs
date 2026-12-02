//! Signal processing for Connected Care CSI frames.
#![forbid(unsafe_code)]

mod phase_residuals;
mod phase_unwrapper;
mod pipeline;
mod signal_frame;
mod signal_history;

pub use phase_residuals::remove_linear_offset;
pub use phase_unwrapper::{unwrap_over_frames, unwrap_over_subcarriers};
pub use pipeline::process_frame;
pub use signal_frame::{SignalFrame, SignalFrameError};
pub use signal_history::{SignalHistory, SignalStage};
