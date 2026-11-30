//! Scripted room simulation for Connected Care.
#![forbid(unsafe_code)]

mod scene;
mod signal;
mod source;

pub use scene::{Keyframe, Occupant, OccupantSample, Scene, SceneLoadError};
pub use signal::{SignalError, SyntheticSignal};
pub use source::{InvalidFrameRate, SimulatedSource};
