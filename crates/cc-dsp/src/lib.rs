//! Signal processing for Connected Care CSI frames.
#![forbid(unsafe_code)]

mod phase_unwrapper;
mod signal_frame;

pub use phase_unwrapper::unwrap_over_subcarriers;
pub use signal_frame::{SignalFrame, SignalFrameError};
