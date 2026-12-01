//! Stage threads, channels and the running pipeline.

use std::error::Error;

use cc_core::{OccupancyFrame, Track};
use thiserror::Error;

/// An error raised by a DSP, mapping or alert-rules stage.
#[derive(Debug, Error)]
#[error("{0}")]
pub struct StageError(#[source] pub Box<dyn Error + Send + Sync>);

/// What the mapping stage produces for one frame.
#[derive(Debug, Clone)]
pub struct MappingOutput {
    /// Occupancy estimate for the frame.
    pub occupancy: OccupancyFrame,
    /// Current track estimates.
    pub tracks: Vec<Track>,
}
