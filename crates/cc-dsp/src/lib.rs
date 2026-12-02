//! Signal processing for Connected Care CSI frames.
#![forbid(unsafe_code)]

mod signal_frame;

pub use signal_frame::{SignalFrame, SignalFrameError};
