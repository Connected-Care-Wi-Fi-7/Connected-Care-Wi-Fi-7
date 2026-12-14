#![doc = include_str!("../../../docs/SIMULATOR.md")]
#![forbid(unsafe_code)]

mod channel;
mod layout;
pub mod recording;
mod scene;
mod signal;
mod source;

pub use channel::{Channel, ChannelError, SUBCARRIER_SPACING_HZ, Sampling};
pub use layout::{LayoutError, RadioLayout};
pub use scene::{Keyframe, Occupant, OccupantSample, Scene, SceneLoadError};
pub use signal::{SignalError, SyntheticSignal};
pub use source::{InvalidFrameRate, SimulatedSource};
