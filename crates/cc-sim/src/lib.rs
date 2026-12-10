#![doc = include_str!("../../../docs/SIMULATOR.md")]
#![forbid(unsafe_code)]

mod layout;
pub mod recording;
mod scene;
mod signal;
mod source;

pub use layout::{LayoutError, RadioLayout};
pub use scene::{Keyframe, Occupant, OccupantSample, Scene, SceneLoadError};
pub use signal::{SignalError, SyntheticSignal};
pub use source::{InvalidFrameRate, SimulatedSource};
