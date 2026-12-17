//! Builds the pipeline stages named by a plug-in config.

use std::sync::mpsc::Receiver;

use cc_core::{
    AlertSink, AlertSinkSelection, AuxSensor, AuxSensorSelection, CsiSource, CsiSourceSelection,
    FallClassifier, FallClassifierSelection, PluginConfig, ThresholdFallSettingsError,
};
use cc_fall::ThresholdFallClassifier;
use cc_mapping::{SpaceConfig, VoxelGrid, VoxelGridError};
use cc_sim::SimulatedSource;
use thiserror::Error;

use crate::{
    fakes::{
        FakeAlertRules, FakeAlertSink, FakeAuxSensor, FakeCsiSource, FakeFallClassifier,
        FakeOptions, FakeOptionsError, fake_dsp, fake_mapping,
    },
    ground_truth::ground_truth_mapping,
    pipeline::{
        MappingStage, PipelineError, PipelineOptions, PipelineOutput, RunningPipeline, StageError,
        Stages, spawn,
    },
};

/// An error building the stages named by a plug-in config.
#[derive(Debug, Error)]
pub enum BuildStagesError {
    /// The fake source or classifier settings are invalid.
    #[error(transparent)]
    Fakes(#[from] FakeOptionsError),
    /// The threshold fall classifier settings are invalid.
    #[error(transparent)]
    ThresholdFall(#[from] ThresholdFallSettingsError),
}

/// Builds every stage from the selections in `config`.
///
/// Uses the default fake DSP, mapping and alert rules.
///
/// # Errors
///
/// Returns an error if `fakes` or the selected classifier's settings are invalid.
pub fn build_stages(
    config: &PluginConfig,
    fakes: &FakeOptions,
) -> Result<Stages, BuildStagesError> {
    // Match exhaustively so new selections must be wired in here.
    let source = match config.csi_source {
        CsiSourceSelection::Fake => Box::new(FakeCsiSource::new(fakes)?),
    };
    assemble_stages(config, fakes, source, Box::new(fake_mapping))
}

/// A failure starting the scripted occupancy pipeline.
#[derive(Debug, Error)]
pub enum SpawnGroundTruthError {
    /// The space excludes the floor used by scripted occupants.
    #[error(
        "ground-truth replay uses a floor at z = 0 m, outside the configured vertical range [{origin_z}, {ceiling}) m"
    )]
    FloorOutsideSpace {
        /// Lowest height in the space, in metres.
        origin_z: f64,
        /// Exclusive ceiling height, in metres.
        ceiling: f64,
    },
    /// The space configuration or its grid memory budget is invalid.
    #[error(transparent)]
    Grid(#[from] VoxelGridError),
    /// The plug-in stages could not be built.
    #[error(transparent)]
    Stages(#[from] BuildStagesError),
    /// The pipeline threads could not be started.
    #[error(transparent)]
    Pipeline(#[from] PipelineError),
}

/// Starts a simulator pipeline that maps each capture to occupancy and tracks from its own scene.
///
/// # Errors
/// Returns an error if the space excludes the floor at z = 0 or exceeds the occupancy budget, the settings
/// are invalid, or the pipeline threads cannot be started.
pub fn spawn_ground_truth(
    config: &PluginConfig,
    fakes: &FakeOptions,
    source: SimulatedSource,
    space: &SpaceConfig,
) -> Result<(RunningPipeline, Receiver<PipelineOutput>), SpawnGroundTruthError> {
    let (grid, options) = budgeted_grid(space)?;
    let scene = source.shared_scene();
    let mapping = Box::new(move |frame: &cc_core::ProcessedFrame| {
        ground_truth_mapping(&scene, &grid, frame.captured_at_ns)
            .map_err(|error| StageError(Box::new(error)))
    });
    let stages = assemble_stages(config, fakes, Box::new(source), mapping)?;
    Ok(spawn(stages, options)?)
}

/// Checks that the space holds the scripted floor and builds its grid
/// within the memory budget for occupancy frames in flight.
pub(crate) fn budgeted_grid(
    space: &SpaceConfig,
) -> Result<(VoxelGrid, PipelineOptions), SpawnGroundTruthError> {
    let origin_z = space.origin[2];
    let ceiling = origin_z + space.height;
    if origin_z > 0.0 || ceiling <= 0.0 {
        return Err(SpawnGroundTruthError::FloorOutsideSpace { origin_z, ceiling });
    }

    const OCCUPANCY_BUDGET_BYTES: usize = 64 * 1024 * 1024;
    // Mapping, classifier and output queues carry full occupancy grids.
    // Check these counts against the channels and stage bodies in pipeline::spawn.
    // The space limit covers one grid; this budget covers all copies in flight.
    const OCCUPANCY_QUEUES: usize = 3;
    // Template, mapping/classifier/alerts working frames, and one consumed frame.
    const WORKING_GRIDS: usize = 5;

    let options = PipelineOptions {
        channel_capacity: 2,
        ..PipelineOptions::default()
    };
    let grids_in_memory = OCCUPANCY_QUEUES * options.channel_capacity + WORKING_GRIDS;
    let mut space = space.clone();
    space.max_grid_bytes = space
        .max_grid_bytes
        .min(OCCUPANCY_BUDGET_BYTES / grids_in_memory);
    Ok((VoxelGrid::new(&space)?, options))
}

pub(crate) fn assemble_stages(
    config: &PluginConfig,
    fakes: &FakeOptions,
    source: Box<dyn CsiSource>,
    mapping: MappingStage,
) -> Result<Stages, BuildStagesError> {
    fakes.validate()?;
    let classifier: Box<dyn FallClassifier> = match config.fall_classifier {
        FallClassifierSelection::Fake => Box::new(FakeFallClassifier::new(fakes.fall_every)),
        // TEMPORARY stub until Mariha's fall-classification model is integrated.
        FallClassifierSelection::Threshold(settings) => {
            Box::new(ThresholdFallClassifier::new(settings)?)
        }
    };
    let aux: Box<dyn AuxSensor> = match config.aux_sensor {
        AuxSensorSelection::Fake => Box::new(FakeAuxSensor),
    };
    let sink: Box<dyn AlertSink> = match config.alert_sink {
        AlertSinkSelection::Fake => Box::new(FakeAlertSink::new()),
    };
    let mut rules = FakeAlertRules::new();
    Ok(Stages {
        source,
        dsp: Box::new(fake_dsp),
        mapping,
        classifier,
        rules: Box::new(move |_, events| rules.apply(events)),
        aux,
        sink,
        ingest_clock: None,
    })
}
