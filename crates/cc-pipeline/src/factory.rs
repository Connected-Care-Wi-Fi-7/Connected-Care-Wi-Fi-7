//! Builds the pipeline stages named by a plug-in config.

use cc_core::{
    AlertSink, AlertSinkSelection, AuxSensor, AuxSensorSelection, CsiSource, CsiSourceSelection,
    FallClassifier, FallClassifierSelection, PluginConfig, ThresholdFallSettingsError,
};
use cc_fall::ThresholdFallClassifier;
use thiserror::Error;

use crate::{
    fakes::{
        FakeAlertRules, FakeAlertSink, FakeAuxSensor, FakeCsiSource, FakeFallClassifier,
        FakeOptions, FakeOptionsError, fake_dsp, fake_mapping,
    },
    pipeline::Stages,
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
/// DSP, mapping and alert rules are always the fakes until their crates exist.
///
/// # Errors
///
/// Returns an error if `fakes` or the selected classifier's settings are invalid.
pub fn build_stages(
    config: &PluginConfig,
    fakes: &FakeOptions,
) -> Result<Stages, BuildStagesError> {
    fakes.validate()?;
    // Each match is exhaustive, so a new selection in cc-core breaks the build here.
    let source: Box<dyn CsiSource> = match config.csi_source {
        CsiSourceSelection::Fake => Box::new(FakeCsiSource::new(fakes)?),
    };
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
        mapping: Box::new(fake_mapping),
        classifier,
        rules: Box::new(move |_, events| rules.apply(events)),
        aux,
        sink,
    })
}
