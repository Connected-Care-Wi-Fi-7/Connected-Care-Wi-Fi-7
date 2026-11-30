use std::{collections::HashSet, fs, io, path::Path};

use serde::Deserialize;
use thiserror::Error;

const NANOS_PER_MILLISECOND: u64 = 1_000_000;

/// A room scene whose duration and occupant paths have been validated.
#[derive(Debug)]
pub struct Scene(SceneFile);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneFile {
    duration_ms: u64,
    occupants: Vec<Occupant>,
}

/// One synthetic occupant and their path through the scene.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Occupant {
    /// Numeric ID, unique within the scene.
    pub id: u64,
    /// Poses in increasing time order, including the scene start and end.
    pub keyframes: Vec<Keyframe>,
}

/// A scripted occupant pose at a particular time.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keyframe {
    /// Milliseconds since the start of the scene.
    pub time_ms: u64,
    /// Horizontal x position in metres.
    pub x_m: f64,
    /// Horizontal y position in metres.
    pub y_m: f64,
    /// Vertical extent above the floor in metres.
    pub height_m: f64,
}

/// An occupant's pose at a sampled scene time.
#[derive(Debug)]
pub struct OccupantSample {
    /// Numeric ID of the scripted occupant.
    pub id: u64,
    /// Horizontal x position in metres.
    pub x_m: f64,
    /// Horizontal y position in metres.
    pub y_m: f64,
    /// Vertical extent above the floor in metres.
    pub height_m: f64,
}

/// A failure reading, parsing or validating a scripted scene.
#[derive(Debug, Error)]
pub enum SceneLoadError {
    /// The scene file could not be read as UTF-8.
    #[error("failed to read scene file: {0}")]
    Read(#[source] io::Error),
    /// The scene file has invalid TOML syntax or structure.
    #[error("invalid scene TOML: {0}")]
    Parse(#[from] toml::de::Error),
    /// The duration is zero or falls outside the capture timestamp range.
    #[error("scene duration must be positive and fit in a u64 nanosecond timestamp")]
    InvalidDuration,
    /// More than one occupant uses the same ID.
    #[error("duplicate occupant ID {0}")]
    DuplicateOccupant(u64),
    /// An occupant's keyframes are unordered or do not cover the full scene.
    #[error(
        "occupant {0} must have strictly increasing keyframe times from 0 to the scene duration"
    )]
    InvalidTimeline(u64),
    /// An occupant's keyframe has a non-finite coordinate or an invalid height.
    #[error("occupant {0} at {1} ms must have finite coordinates and a finite, positive height")]
    InvalidPose(u64, u64),
}

impl Scene {
    /// Reads and validates a scene from a local TOML file.
    ///
    /// # Errors
    /// Returns an error if the file cannot be read, parsed or validated.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SceneLoadError> {
        let contents = fs::read_to_string(path).map_err(SceneLoadError::Read)?;
        Self::from_toml(&contents)
    }

    /// Parses and validates a scene from TOML text.
    ///
    /// # Errors
    /// Returns an error for malformed TOML or an invalid scene.
    pub fn from_toml(contents: &str) -> Result<Self, SceneLoadError> {
        let file: SceneFile = toml::from_str(contents)?;
        if file.duration_ms == 0
            || file
                .duration_ms
                .checked_mul(NANOS_PER_MILLISECOND)
                .is_none()
        {
            return Err(SceneLoadError::InvalidDuration);
        }
        let mut ids = HashSet::new();
        for occupant in &file.occupants {
            if !ids.insert(occupant.id) {
                return Err(SceneLoadError::DuplicateOccupant(occupant.id));
            }
            let keyframes = &occupant.keyframes;
            if keyframes.first().map(|frame| frame.time_ms) != Some(0)
                || keyframes.last().map(|frame| frame.time_ms) != Some(file.duration_ms)
                || keyframes
                    .windows(2)
                    .any(|pair| pair[0].time_ms >= pair[1].time_ms)
            {
                return Err(SceneLoadError::InvalidTimeline(occupant.id));
            }
            for frame in keyframes {
                if !frame.x_m.is_finite()
                    || !frame.y_m.is_finite()
                    || !frame.height_m.is_finite()
                    || frame.height_m <= 0.0
                {
                    return Err(SceneLoadError::InvalidPose(occupant.id, frame.time_ms));
                }
            }
        }
        Ok(Self(file))
    }

    /// Returns the scene duration in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        self.0.duration_ms
    }

    /// Returns the scene duration in nanoseconds.
    pub fn duration_ns(&self) -> u64 {
        self.duration_ms() * NANOS_PER_MILLISECOND
    }

    /// Returns the occupants in file order. An empty slice describes an empty room.
    pub fn occupants(&self) -> &[Occupant] {
        &self.0.occupants
    }

    /// Samples all occupants in file order at a time in nanoseconds from scene start.
    ///
    /// Exact keyframe times return the scripted pose. Times between keyframes
    /// use linear interpolation. The end of the scene is valid. Later times
    /// return `None`, and an empty room returns an empty iterator.
    pub fn sample_at_ns(&self, time_ns: u64) -> Option<impl Iterator<Item = OccupantSample> + '_> {
        if time_ns > self.duration_ns() {
            return None;
        }
        Some(
            self.occupants()
                .iter()
                .map(move |occupant| occupant.sample(time_ns)),
        )
    }
}

impl Occupant {
    fn sample(&self, time_ns: u64) -> OccupantSample {
        let keyframes = &self.keyframes;
        let time_of = |frame: &Keyframe| frame.time_ms * NANOS_PER_MILLISECOND;
        let [x_m, y_m, height_m] = match keyframes.binary_search_by_key(&time_ns, time_of) {
            Ok(index) => {
                let frame = &keyframes[index];
                [frame.x_m, frame.y_m, frame.height_m]
            }
            // The validated path spans the scene, so a non-exact time has two neighbours.
            Err(next) => {
                let start = &keyframes[next - 1];
                let end = &keyframes[next];
                let start_ns = time_of(start);
                let fraction = (time_ns - start_ns) as f64 / (time_of(end) - start_ns) as f64;
                [
                    interpolate(start.x_m, end.x_m, fraction),
                    interpolate(start.y_m, end.y_m, fraction),
                    interpolate(start.height_m, end.height_m, fraction),
                ]
            }
        };
        OccupantSample {
            id: self.id,
            x_m,
            y_m,
            height_m,
        }
    }
}

fn interpolate(start: f64, end: f64, fraction: f64) -> f64 {
    // Opposite-sign coordinates can overflow when subtracted, even when both are finite.
    if start.is_sign_negative() != end.is_sign_negative() {
        (1.0 - fraction) * start + fraction * end
    } else {
        (start + fraction * (end - start)).clamp(start.min(end), start.max(end))
    }
}
