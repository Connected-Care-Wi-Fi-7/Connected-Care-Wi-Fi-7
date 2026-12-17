//! Adapts the real `cc-dsp`, `cc-mapping` and `cc-alerts` stages to the pipeline.

use std::sync::mpsc::Receiver;

use cc_alerts::AlertRulesError;
use cc_core::{AlertSink, CsiSource, PluginConfig};
use cc_dsp::{Antennas, SessionConfig, Side};
use cc_mapping::{PlanarMapper, PlanarMapperError, SpaceConfig};
use cc_sim::{InvalidFrameRate, RadioLayout, Scene, SimulatedSource};
use thiserror::Error;

use crate::{
    config::RealStagesInputs,
    delivery::{DeliveryError, alert_delivery},
    estimated::EstimatedMapping,
    factory::{BuildStagesError, SpawnGroundTruthError, assemble_stages, budgeted_grid},
    fakes::FakeOptions,
    pipeline::{IngestClock, PipelineError, PipelineOutput, RunningPipeline, StageError, spawn},
};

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
                // Measured to the first antenna on purpose: with 2 cm spacing
                // the midpoint differs by under 1 cm.
                direct_m: distance(&router, first),
                max_path_m: 2.0 * diagonal,
            },
            receiver,
        })
    }
}

/// Builds the simulator stream for the layout's single receiver.
///
/// # Errors
/// Returns an error if the frame rate is invalid or the layout does not have
/// exactly one receiver.
pub fn real_stage_source(
    scene: Scene,
    frame_rate_hz: u64,
    seed: u64,
    layout: &RadioLayout,
) -> Result<SimulatedSource, SpawnRealStagesError> {
    let mut streams = SimulatedSource::from_layout(scene, frame_rate_hz, seed, layout)?;
    let count = streams.len();
    match streams.pop_first() {
        Some((_, source)) if count == 1 => Ok(source),
        _ => Err(RealStagesError::ReceiverCount(count).into()),
    }
}

/// A failure starting the real-stage pipeline.
#[derive(Debug, Error)]
pub enum SpawnRealStagesError {
    /// The frame rate is invalid.
    #[error(transparent)]
    FrameRate(#[from] InvalidFrameRate),
    /// The radio layout cannot be used.
    #[error(transparent)]
    Geometry(#[from] RealStagesError),
    /// The space, its grid or the plug-in stages are invalid, or the threads
    /// could not start.
    #[error(transparent)]
    Spawn(#[from] SpawnGroundTruthError),
    /// The `cc-dsp` session could not be set up for this layout.
    #[error("cc-dsp cannot measure reflections with this layout: {0}")]
    Dsp(#[from] cc_dsp::PipelineError),
    /// The planar mapper rejected the geometry.
    #[error(transparent)]
    Mapper(#[from] PlanarMapperError),
    /// The alert zones cannot be used together.
    #[error(transparent)]
    Rules(#[from] AlertRulesError),
    /// An alert log could not be opened.
    #[error(transparent)]
    Log(#[from] DeliveryError),
}

impl From<BuildStagesError> for SpawnRealStagesError {
    fn from(error: BuildStagesError) -> Self {
        Self::Spawn(error.into())
    }
}

impl From<PipelineError> for SpawnRealStagesError {
    fn from(error: PipelineError) -> Self {
        Self::Spawn(error.into())
    }
}

/// Starts the simulator through the real `cc-dsp`, `PlanarMapper`, configured
/// fall classifier and `cc-alerts` rules.
///
/// Every alert is appended to the alert log, then published to `sink`
/// through a [`RetryingSink`] that records alerts it gives up on in the
/// undelivered log. Missing log directories are created. Each frame also
/// carries the scripted positions. The estimated track borrows its height
/// from the nearest scripted occupant, because the planar mapper cannot
/// estimate height (simulator only).
///
/// # Errors
/// Returns an error if the layout, space, settings or log files are unusable,
/// or the pipeline threads cannot be started.
pub fn spawn_real_stages(
    config: &PluginConfig,
    fakes: &FakeOptions,
    source: SimulatedSource,
    space: &SpaceConfig,
    inputs: &RealStagesInputs,
    sink: Box<dyn AlertSink>,
    ingest_clock: Option<IngestClock>,
) -> Result<(RunningPipeline, Receiver<PipelineOutput>), SpawnRealStagesError> {
    let geometry = Geometry::from_layout(&inputs.layout, space)?;
    let (grid, options) = budgeted_grid(space)?;
    let session = source.session().clone();
    let reflector_height_m = inputs.reflector_height_m.unwrap_or(geometry.antennas[0][2]);
    let mapper = PlanarMapper::new(
        &session.layout,
        vec![geometry.router],
        geometry.antennas.clone(),
        reflector_height_m,
        grid,
    )?;
    let mut dsp =
        cc_dsp::Pipeline::with_antennas(&session, SessionConfig::default(), geometry.dsp)?;
    let mut rules = inputs.alerts.rules()?;
    let sink = alert_delivery(
        &inputs.alert_log,
        &inputs.undelivered_log,
        inputs.alerts.retry,
        sink,
    )?;
    let mapping = EstimatedMapping::new(mapper, source.shared_scene());

    let mut stages = assemble_stages(
        config,
        fakes,
        Box::new(source),
        Box::new(move |frame| mapping.map(frame)),
    )?;
    stages.dsp = Box::new(move |_, frame| {
        dsp.process(frame)
            .map_err(|error| StageError(Box::new(error)))
    });
    stages.rules = Box::new(move |tracks, events| {
        let mut alerts = rules.on_tracks(tracks);
        alerts.extend(events.iter().map(|event| rules.on_fall(event)));
        Ok(alerts)
    });
    stages.sink = sink;
    stages.ingest_clock = ingest_clock;
    Ok(spawn(stages, options)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO: &str = include_str!("../../cc-sim/layouts/demo-two-antenna.toml");

    fn space() -> SpaceConfig {
        SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap()
    }

    #[test]
    fn the_source_streams_the_single_receiver_with_both_antennas() {
        use cc_core::CsiSource;
        let walk = || Scene::from_toml(include_str!("../../cc-sim/scenes/walk.toml")).unwrap();
        let demo = RadioLayout::from_toml(DEMO).unwrap();
        let source = real_stage_source(walk(), 200, 1, &demo).unwrap();
        assert_eq!(source.session().layout.rx_count, 2);
        assert!(matches!(
            real_stage_source(walk(), 0, 1, &demo),
            Err(SpawnRealStagesError::FrameRate(_))
        ));
        let two = format!("{DEMO}\n[[receivers]]\nid = \"rx2\"\nposition = [5.0, 0.0, 1.0]\n");
        assert!(matches!(
            real_stage_source(walk(), 200, 1, &RadioLayout::from_toml(&two).unwrap()),
            Err(SpawnRealStagesError::Geometry(
                RealStagesError::ReceiverCount(2)
            ))
        ));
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
