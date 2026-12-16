//! Adapts the real `cc-dsp`, `cc-mapping` and `cc-alerts` stages to the pipeline.

use cc_dsp::{Antennas, Side};
use cc_mapping::SpaceConfig;
use cc_sim::RadioLayout;
use thiserror::Error;

/// A radio layout or space the real stages cannot use.
#[derive(Debug, Error, PartialEq)]
pub enum RealStagesError {
    /// The layout has more than one receiver; the demo maps one.
    #[error("the real stages map one receiver, but the layout has {0}")]
    ReceiverCount(usize),
    /// The receiver lacks the antenna pair `cc-dsp` needs for a bearing.
    #[error("receiver {0:?} needs two antennas for path length and bearing")]
    OneAntenna(String),
    /// The room centre lies on the antenna line, so the bearing is ambiguous.
    #[error("the room centre lies on the line through receiver {0:?}'s antennas")]
    AmbiguousSide(String),
}

/// Positions and `cc-dsp` antenna settings derived from one radio layout.
#[derive(Debug, Clone)]
pub struct Geometry {
    /// Receiver ID, which names the simulator stream.
    pub receiver: String,
    /// Router (transmitter) position in metres.
    pub router: [f64; 3],
    /// Receive antenna positions in chain order, in metres.
    pub antennas: Vec<[f64; 3]>,
    /// Antenna settings for the `cc-dsp` reflection estimator.
    pub dsp: Antennas,
}

impl Geometry {
    /// Derives the geometry from a layout with one two-antenna receiver.
    ///
    /// The bearing side is the side of the antenna line holding the room
    /// centre. The longest expected path is twice the room's diagonal.
    ///
    /// # Errors
    /// Returns an error if the layout does not have exactly one receiver with
    /// two antennas, or the room centre lies on the antenna line.
    pub fn from_layout(layout: &RadioLayout, space: &SpaceConfig) -> Result<Self, RealStagesError> {
        let receivers: Vec<_> = layout.antenna_positions().collect();
        let [(id, antennas)] = receivers.as_slice() else {
            return Err(RealStagesError::ReceiverCount(receivers.len()));
        };
        let receiver = (*id).to_owned();
        let [first, second] = antennas.as_slice() else {
            return Err(RealStagesError::OneAntenna(receiver));
        };
        let router = layout.router();
        let [dx, dy] = [second[0] - first[0], second[1] - first[1]];
        // The z component of the cross product of the antenna direction and
        // the offset to the room centre: positive means the centre is on the left.
        let centre = [
            space.origin[0] + space.width / 2.0,
            space.origin[1] + space.depth / 2.0,
        ];
        let cross = dx * (centre[1] - first[1]) - dy * (centre[0] - first[0]);
        let side = if cross > 1e-9 {
            Side::Left
        } else if cross < -1e-9 {
            Side::Right
        } else {
            return Err(RealStagesError::AmbiguousSide(receiver));
        };
        let distance =
            |a: &[f64; 3], b: &[f64; 3]| (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2]);
        let diagonal = space.width.hypot(space.depth).hypot(space.height);
        Ok(Self {
            router,
            antennas: antennas.clone(),
            dsp: Antennas {
                spacing_m: distance(first, second),
                orientation_rad: dy.atan2(dx),
                side,
                direct_m: distance(&router, first),
                max_path_m: 2.0 * diagonal,
            },
            receiver,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO: &str = include_str!("../../cc-sim/layouts/demo-two-antenna.toml");

    fn space() -> SpaceConfig {
        SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap()
    }

    #[test]
    fn derives_the_demo_geometry() {
        let layout = RadioLayout::from_toml(DEMO).unwrap();
        let geometry = Geometry::from_layout(&layout, &space()).unwrap();
        assert_eq!(geometry.receiver, "rx1");
        assert_eq!(geometry.router, [0.0, 0.0, 1.0]);
        assert_eq!(geometry.antennas.len(), 2);
        let dsp = geometry.dsp;
        assert!((dsp.spacing_m - 0.02).abs() < 1e-12);
        assert!(dsp.orientation_rad.abs() < 1e-12);
        assert!(matches!(dsp.side, Side::Left));
        assert!((dsp.direct_m - 3.0).abs() < 1e-12);
        let diagonal = (5.0_f64 * 5.0 + 4.0 * 4.0 + 2.5 * 2.5).sqrt();
        assert!((dsp.max_path_m - 2.0 * diagonal).abs() < 1e-12);
    }

    #[test]
    fn a_reversed_pair_sees_the_room_on_its_right() {
        let layout =
            RadioLayout::from_toml(&DEMO.replace("orientation_deg = 0", "orientation_deg = 180"))
                .unwrap();
        let dsp = Geometry::from_layout(&layout, &space()).unwrap().dsp;
        assert!(matches!(dsp.side, Side::Right));
        assert!((dsp.orientation_rad - std::f64::consts::PI).abs() < 1e-9);
    }

    #[test]
    fn rejects_layouts_the_estimator_cannot_use() {
        let single =
            RadioLayout::from_toml(include_str!("../../cc-sim/layouts/one-receiver.toml")).unwrap();
        assert_eq!(
            Geometry::from_layout(&single, &space()).unwrap_err(),
            RealStagesError::OneAntenna("rx1".into())
        );
        let two = RadioLayout::from_toml(&format!(
            "{DEMO}\n[[receivers]]\nid = \"rx2\"\nposition = [5.0, 0.0, 1.0]\n"
        ))
        .unwrap();
        assert_eq!(
            Geometry::from_layout(&two, &space()).unwrap_err(),
            RealStagesError::ReceiverCount(2)
        );
        // Pointing the pair at the room centre leaves the side ambiguous.
        let deg = (2.0_f64).atan2(-0.5).to_degrees();
        let aimed = RadioLayout::from_toml(
            &DEMO.replace("orientation_deg = 0", &format!("orientation_deg = {deg}")),
        )
        .unwrap();
        assert_eq!(
            Geometry::from_layout(&aimed, &space()).unwrap_err(),
            RealStagesError::AmbiguousSide("rx1".into())
        );
    }
}
