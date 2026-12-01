//! Floor-area trigger zones.

use cc_core::Position;
use thiserror::Error;

/// A rectangular area of the floor, aligned with the room's axes, in metres.
///
/// Zones are 2D for now: localisation gives floor positions and the height
/// is often unknown, so a zone covers its area of the floor at every height.
/// Following ADR 0002, the lower bound is included and the upper bound
/// excluded on each axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    id: u64,
    name: String,
    min: [f64; 2],
    max: [f64; 2],
}

/// Why a zone could not be created.
#[derive(Debug, Error, PartialEq)]
pub enum ZoneError {
    /// A bound is NaN or infinite.
    #[error("zone bounds must be finite numbers")]
    NotFinite,
    /// The zone has zero or negative size along an axis.
    #[error("zone has no size along the {axis} axis")]
    Empty {
        /// The axis with no size: "x" or "y".
        axis: &'static str,
    },
}

impl Zone {
    /// Creates a zone from its lower (`min`) and upper (`max`) corners as
    /// `[x, y]` in metres.
    ///
    /// # Errors
    ///
    /// Returns [`ZoneError`] if a bound is not finite or the zone has no size.
    pub fn new(
        id: u64,
        name: impl Into<String>,
        min: [f64; 2],
        max: [f64; 2],
    ) -> Result<Self, ZoneError> {
        if min.iter().chain(&max).any(|v| !v.is_finite()) {
            return Err(ZoneError::NotFinite);
        }
        for (axis, (lo, hi)) in ["x", "y"].into_iter().zip(min.iter().zip(&max)) {
            if lo >= hi {
                return Err(ZoneError::Empty { axis });
            }
        }
        Ok(Self {
            id,
            name: name.into(),
            min,
            max,
        })
    }

    /// The zone's identifier, carried on its alerts.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The zone's display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The lower corner `[x, y]` in metres.
    pub fn min(&self) -> [f64; 2] {
        self.min
    }

    /// The upper corner `[x, y]` in metres.
    pub fn max(&self) -> [f64; 2] {
        self.max
    }

    /// Whether a position is inside the zone. Only x and y are checked; the
    /// height, if known, is ignored.
    pub fn contains(&self, position: &Position) -> bool {
        let within = |axis: usize, v: f64| self.min[axis] <= v && v < self.max[axis];
        within(0, position.x) && within(1, position.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bed() -> Zone {
        Zone::new(1, "Bed", [1.0, 1.0], [3.0, 2.0]).unwrap()
    }

    fn at(x: f64, y: f64, z: Option<f64>) -> Position {
        Position { x, y, z }
    }

    #[test]
    fn contains_points_inside_and_not_outside() {
        let zone = bed();
        assert!(zone.contains(&at(2.0, 1.5, None)));
        assert!(!zone.contains(&at(0.5, 1.5, None)), "left of the zone");
        assert!(!zone.contains(&at(2.0, 2.5, None)), "behind the zone");
    }

    #[test]
    fn lower_bound_is_inside_and_upper_bound_is_outside() {
        let zone = bed();
        assert!(zone.contains(&at(1.0, 1.0, None)));
        assert!(!zone.contains(&at(3.0, 1.5, None)));
        assert!(!zone.contains(&at(2.0, 2.0, None)));
    }

    #[test]
    fn height_is_ignored() {
        let zone = bed();
        assert!(zone.contains(&at(2.0, 1.5, Some(0.2))), "lying down");
        assert!(zone.contains(&at(2.0, 1.5, Some(5.0))), "far above");
        assert!(!zone.contains(&at(0.5, 1.5, Some(0.2))));
    }

    #[test]
    fn invalid_zones_are_rejected() {
        assert_eq!(
            Zone::new(1, "Flat", [0.0, 0.0], [1.0, 0.0]),
            Err(ZoneError::Empty { axis: "y" })
        );
        assert_eq!(
            Zone::new(1, "Inverted", [2.0, 0.0], [1.0, 1.0]),
            Err(ZoneError::Empty { axis: "x" })
        );
        assert_eq!(
            Zone::new(1, "Broken", [f64::NAN, 0.0], [1.0, 1.0]),
            Err(ZoneError::NotFinite)
        );
    }

    #[test]
    fn accessors_return_what_was_given() {
        let zone = bed();
        assert_eq!(zone.id(), 1);
        assert_eq!(zone.name(), "Bed");
        assert_eq!(zone.min(), [1.0, 1.0]);
        assert_eq!(zone.max(), [3.0, 2.0]);
    }
}
