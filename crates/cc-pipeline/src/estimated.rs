//! Turns `PlanarMapper` occupancy into a track, beside the scripted occupants.

use std::sync::Arc;

use cc_core::{Position, ProcessedFrame, Track};
use cc_mapping::PlanarMapper;
use cc_sim::Scene;

use crate::{
    ground_truth::scripted_tracks,
    pipeline::{FrameDiagnostics, HeightSource, MappingOutput, StageError},
};

/// The track ID given to the single estimated position. Multi-occupant
/// tracking is #24.
pub const ESTIMATED_TRACK_ID: u64 = 1;

/// Maps each processed frame with a [`PlanarMapper`] and pairs the estimate
/// with the scripted occupants of the scene that produced it.
///
/// The first centroid becomes track [`ESTIMATED_TRACK_ID`]. The mapper
/// cannot estimate height, so the track takes half the body height of the
/// nearest scripted occupant, the same z scripted replay gives, so both modes
/// feed the stub fall classifier the same drop. This only works on the
/// simulator.
pub struct EstimatedMapping {
    mapper: PlanarMapper,
    scene: Arc<Scene>,
}

impl EstimatedMapping {
    /// Pairs `mapper` with the scene the simulator is playing.
    pub fn new(mapper: PlanarMapper, scene: Arc<Scene>) -> Self {
        Self { mapper, scene }
    }

    /// Maps one frame.
    ///
    /// # Errors
    /// Returns an error if the capture time is outside the scene.
    pub fn map(&self, frame: &ProcessedFrame) -> Result<MappingOutput, StageError> {
        let timestamp = frame.captured_at_ns;
        let occupancy = self.mapper.map(frame);
        let scripted = scripted_tracks(&self.scene, timestamp).ok_or_else(|| {
            StageError(format!("capture at {timestamp} ns is outside the scene").into())
        })?;
        let tracks = occupancy
            .centroids
            .first()
            .map(|centroid| {
                let distance = |track: &Track| {
                    (track.position.x - centroid.x).hypot(track.position.y - centroid.y)
                };
                let height = scripted
                    .iter()
                    .min_by(|(a, _), (b, _)| distance(a).total_cmp(&distance(b)))
                    .map(|(_, height)| *height / 2.0);
                Track {
                    id: ESTIMATED_TRACK_ID,
                    position: Position {
                        x: centroid.x,
                        y: centroid.y,
                        z: height,
                    },
                    timestamp,
                }
            })
            .into_iter()
            .collect();
        Ok(MappingOutput {
            occupancy,
            tracks,
            diagnostics: FrameDiagnostics {
                ground_truth: scripted.into_iter().map(|(track, _)| track).collect(),
                height_source: HeightSource::Scripted,
                estimated: true,
                ..FrameDiagnostics::default()
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use cc_core::{CsiLayout, CsiTensor, ReflectionObservation};
    use cc_mapping::{SpaceConfig, VoxelGrid};

    use super::*;

    const SCENE: &str = r#"
        duration_ms = 100
        [[occupants]]
        id = 4
        keyframes = [{ time_ms = 0, x_m = 2.0, y_m = 1.2, height_m = 1.6 }, { time_ms = 100, x_m = 2.0, y_m = 1.2, height_m = 1.6 }]
        [[occupants]]
        id = 5
        keyframes = [{ time_ms = 0, x_m = 4.0, y_m = 3.0, height_m = 0.4 }, { time_ms = 100, x_m = 4.0, y_m = 3.0, height_m = 0.4 }]
    "#;

    fn mapping() -> EstimatedMapping {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 2,
            subcarrier_indices: vec![0],
        };
        let space =
            SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
        let mapper = PlanarMapper::new(
            &layout,
            vec![[0.0, 1.0, 1.5]],
            vec![[1.0, 1.0, 1.5], [1.1, 1.0, 1.5]],
            0.5,
            VoxelGrid::new(&space).unwrap(),
        )
        .unwrap();
        EstimatedMapping::new(mapper, Arc::new(Scene::from_toml(SCENE).unwrap()))
    }

    fn frame(captured_at_ns: u64, reflections: Vec<ReflectionObservation>) -> ProcessedFrame {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 2,
            subcarrier_indices: vec![0],
        };
        ProcessedFrame {
            captured_at_ns,
            signals: CsiTensor::new(&layout, vec![None, None]).unwrap(),
            motion_energy: None,
            reflections,
        }
    }

    #[test]
    fn the_estimate_takes_the_nearest_scripted_body_height() {
        // The reflector is at (2.25, 1.0, 0.5), one metre below both antennas.
        let reflection = ReflectionObservation {
            tx: 0,
            rxs: [0, 1],
            path_length_m: 2.25_f64.hypot(1.0) + 1.25_f64.hypot(1.0),
            bearing_rad: 0.0,
        };
        let mapped = mapping().map(&frame(10, vec![reflection])).unwrap();
        let [track] = mapped.tracks.as_slice() else {
            panic!("expected one track");
        };
        assert_eq!(track.id, ESTIMATED_TRACK_ID);
        assert!((track.position.x - 2.25).abs() < 1e-12);
        assert_eq!(track.position.z, Some(0.8), "half of occupant 4's 1.6 m");
        assert_eq!(track.timestamp, 10);
        let ids: Vec<_> = mapped
            .diagnostics
            .ground_truth
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, [4, 5]);
        assert_eq!(mapped.diagnostics.ground_truth[0].position.z, Some(0.8));
        assert_eq!(mapped.diagnostics.height_source, HeightSource::Scripted);
        assert!(mapped.diagnostics.estimated);
    }

    #[test]
    fn no_reflection_means_no_track_but_keeps_the_scripted_positions() {
        let mapped = mapping().map(&frame(0, Vec::new())).unwrap();
        assert!(mapped.tracks.is_empty() && mapped.occupancy.centroids.is_empty());
        assert_eq!(mapped.diagnostics.ground_truth.len(), 2);
    }

    #[test]
    fn a_capture_after_the_scene_is_an_error() {
        assert!(mapping().map(&frame(200_000_000, Vec::new())).is_err());
    }
}
