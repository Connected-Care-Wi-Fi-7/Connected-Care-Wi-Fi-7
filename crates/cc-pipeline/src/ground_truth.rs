//! Scripted occupancy for tests and simulator runs.

use cc_core::{OccupancyFrame, OccupancyGrid, OccupancyState, Position, Track};
use cc_mapping::{VoxelGrid, VoxelGridError};
use cc_sim::Scene;
use thiserror::Error;

use crate::pipeline::{FrameDiagnostics, MappingOutput};

/// A scene sample that cannot be represented in the configured grid.
#[derive(Debug, Error)]
pub enum GroundTruthError {
    /// The timestamp falls after the end of the scene.
    #[error("ground-truth timestamp {timestamp_ns} ns is outside the scene")]
    OutsideScene {
        /// Capture timestamp since the start of the scene.
        timestamp_ns: u64,
    },
    /// The grid does not contain the full scripted occupant.
    #[error("ground-truth occupant {id} at {timestamp_ns} ns is outside the grid: {source}")]
    OutsideGrid {
        /// Identifier from the scene file, for diagnostics.
        id: u64,
        /// Capture timestamp since the start of the scene.
        timestamp_ns: u64,
        /// Grid lookup failure.
        #[source]
        source: VoxelGridError,
    },
}

/// Builds reference occupancy from a scripted scene at a CSI capture timestamp.
///
/// Each occupant fills a vertical column from the floor at z = 0 up to their
/// scripted full body height. The centroid's z is height above the floor at
/// the column midpoint, half the scripted body height. Unoccupied cells
/// are empty because the script describes every occupant. This is a test fake.
///
/// # Errors
/// Returns an error if the timestamp is outside the scene or if the configured
/// grid cannot contain an occupant at the sampled pose.
pub fn ground_truth_occupancy(
    scene: &Scene,
    grid: &VoxelGrid,
    timestamp_ns: u64,
) -> Result<OccupancyFrame, GroundTruthError> {
    ground_truth_mapping(scene, grid, timestamp_ns).map(|mapped| mapped.occupancy)
}

/// Scripted occupants at a capture time as tracks, each at half its body
/// height like [`ground_truth_occupancy`]'s centroids, with that body height.
///
/// Returns `None` if the timestamp is outside the scene.
pub(crate) fn scripted_tracks(scene: &Scene, timestamp_ns: u64) -> Option<Vec<(Track, f64)>> {
    let poses = scene.sample_at_ns(timestamp_ns)?;
    Some(
        poses
            .map(|pose| {
                let track = Track {
                    id: pose.id,
                    position: Position {
                        x: pose.x_m,
                        y: pose.y_m,
                        z: Some(pose.height_m / 2.0),
                    },
                    timestamp: timestamp_ns,
                };
                (track, pose.height_m)
            })
            .collect(),
    )
}

pub(crate) fn ground_truth_mapping(
    scene: &Scene,
    grid: &VoxelGrid,
    timestamp_ns: u64,
) -> Result<MappingOutput, GroundTruthError> {
    let poses = scene
        .sample_at_ns(timestamp_ns)
        .ok_or(GroundTruthError::OutsideScene { timestamp_ns })?;
    let template = grid.occupancy();
    let mut occupancy = OccupancyGrid {
        origin: template.origin,
        dimensions: template.dimensions,
        extent: template.extent,
        voxel_size: template.voxel_size,
        cells: vec![OccupancyState::Empty; template.cells.len()],
    };
    let mut centroids = Vec::new();
    let mut tracks = Vec::new();

    for pose in poses {
        let cell_at = |z| {
            grid.world_to_voxel([pose.x_m, pose.y_m, z])
                .map_err(|source| GroundTruthError::OutsideGrid {
                    id: pose.id,
                    timestamp_ns,
                    source,
                })
        };
        let [x, y, bottom] = cell_at(0.0)?;
        // The top of the body is exclusive, including at a voxel or room boundary.
        let [_, _, top] = cell_at(pose.height_m.next_down())?;
        for z in bottom..=top {
            let index =
                grid.cell_index([x, y, z])
                    .map_err(|source| GroundTruthError::OutsideGrid {
                        id: pose.id,
                        timestamp_ns,
                        source,
                    })?;
            occupancy.cells[index] = OccupancyState::Occupied;
        }
        let position = Position {
            x: pose.x_m,
            y: pose.y_m,
            z: Some(pose.height_m / 2.0),
        };
        centroids.push(position.clone());
        tracks.push(Track {
            id: pose.id,
            position,
            timestamp: timestamp_ns,
        });
    }

    Ok(MappingOutput {
        occupancy: OccupancyFrame {
            timestamp: timestamp_ns,
            grid: occupancy,
            centroids,
        },
        diagnostics: FrameDiagnostics {
            ground_truth: tracks.clone(),
            ..FrameDiagnostics::default()
        },
        tracks,
    })
}
