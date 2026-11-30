//! Scripted room simulation for Connected Care.
#![forbid(unsafe_code)]

mod scene;

pub use scene::{Keyframe, Occupant, OccupantSample, Scene, SceneLoadError};
