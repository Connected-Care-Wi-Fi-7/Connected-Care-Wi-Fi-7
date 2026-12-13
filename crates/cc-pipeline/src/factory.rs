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
    ground_truth_occupancy,
    pipeline::{
        MappingOutput, MappingStage, PipelineError, PipelineOptions, PipelineOutput,
        RunningPipeline, StageError, Stages, spawn,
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

/// Starts a simulator pipeline that maps each capture to occupancy from its own scene.
///
/// # Errors
/// Returns an error if the space exceeds the occupancy budget, the settings
/// are invalid, or the pipeline threads cannot be started.
pub fn spawn_ground_truth(
    config: &PluginConfig,
    fakes: &FakeOptions,
    source: SimulatedSource,
    space: &SpaceConfig,
) -> Result<(RunningPipeline, Receiver<PipelineOutput>), SpawnGroundTruthError> {
    let (stages, options) = build_ground_truth_stages(config, fakes, source, space)?;
    Ok(spawn(stages, options)?)
}

/// Prepare the simulator and its paired mapping stage without starting threads.
/// This lets a viewer pace the source before ingestion. Use the returned channel
/// limits when spawning so the grid memory budget still holds.
///
/// # Errors
/// Returns an error if the grid or the selected stages cannot be built.
pub fn build_ground_truth_stages(
    config: &PluginConfig,
    fakes: &FakeOptions,
    source: SimulatedSource,
    space: &SpaceConfig,
) -> Result<(Stages, PipelineOptions), SpawnGroundTruthError> {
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
    let grid = VoxelGrid::new(&space)?;
    let scene = source.shared_scene();
    let mapping = Box::new(move |frame: &cc_core::ProcessedFrame| {
        let occupancy = ground_truth_occupancy(&scene, &grid, frame.captured_at_ns)
            .map_err(|error| StageError(Box::new(error)))?;
        Ok(MappingOutput {
            occupancy,
            tracks: Vec::new(),
        })
    });
    let stages = assemble_stages(config, fakes, Box::new(source), mapping)?;
    Ok((stages, options))
}

fn assemble_stages(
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
    })
}
