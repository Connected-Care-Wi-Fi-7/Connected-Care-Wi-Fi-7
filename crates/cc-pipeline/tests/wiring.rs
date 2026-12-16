//! Frames flow through every stage in order and without loss.

mod common;

use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use cc_core::{
    CsiFrame, CsiLayout, CsiPoll, CsiSession, CsiSource, CsiSourceError, CsiTensor, OccupancyState,
    ReflectionObservation,
};
use cc_mapping::{PlanarMapper, SpaceConfig, VoxelGrid};
use cc_pipeline::{
    FrameDiagnostics, MappingOutput, PipelineOptions, PipelineOutput, Stage, fake_dsp, spawn,
};

#[test]
fn frames_arrive_in_order_without_loss() {
    let (stages, alerts) = common::fake_stages(&common::options(500, 50));
    let options = PipelineOptions {
        channel_capacity: 4,
        ..PipelineOptions::default()
    };
    let (pipeline, outputs) = spawn(stages, options).unwrap();

    let mut seqs = Vec::new();
    let mut timestamps = Vec::new();
    let mut alert_outputs = 0;
    for output in outputs {
        match output {
            PipelineOutput::Frame { seq, occupancy, .. } => {
                seqs.push(seq);
                timestamps.push(occupancy.timestamp);
            }
            PipelineOutput::Alert(_) => alert_outputs += 1,
        }
    }
    let report = pipeline.join().unwrap();

    assert_eq!(seqs, (0..500).collect::<Vec<_>>());
    assert!(timestamps.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(alert_outputs, 10);
    let ids: Vec<u64> = alerts.lock().unwrap().iter().map(|a| a.id).collect();
    assert_eq!(ids, (1..=10).collect::<Vec<_>>());
    assert_eq!((report.frames, report.alerts), (500, 10));
    for stage in Stage::ALL {
        let (_, summary) = report
            .latency
            .stages
            .iter()
            .find(|(s, _)| *s == stage)
            .unwrap();
        assert_eq!(summary.count, 500, "{stage}");
    }
    assert_eq!(report.latency.end_to_end.count, 500);
    assert_eq!(report.latency.alert_end_to_end.count, 10);
}

struct TwoChainSource {
    session: CsiSession,
    frames: std::array::IntoIter<CsiFrame, 2>,
}

impl CsiSource for TwoChainSource {
    fn session(&self) -> &CsiSession {
        &self.session
    }

    fn poll_frame(&mut self) -> Result<CsiPoll, CsiSourceError> {
        Ok(self
            .frames
            .next()
            .map_or(CsiPoll::EndOfStream, CsiPoll::Frame))
    }
}

#[test]
fn maps_a_synthetic_dsp_reflection_through_the_pipeline() {
    const CAPTURE_NS: u64 = 20_000_000;
    const TRANSMITTERS: [[f64; 3]; 1] = [[0.0, 1.0, 1.5]];
    const RECEIVERS: [[f64; 3]; 2] = [[1.0, 1.0, 1.5], [1.1, 1.0, 1.5]];

    let layout = CsiLayout {
        tx_count: 1,
        rx_count: 2,
        subcarrier_indices: vec![0],
    };
    let frames = [0, CAPTURE_NS].map(|captured_at_ns| CsiFrame {
        captured_at_ns,
        csi: CsiTensor::new(&layout, vec![None, None]).unwrap(),
    });
    let source = TwoChainSource {
        session: CsiSession {
            layout: layout.clone(),
            center_frequency_hz: 6_000_000_000,
            channel_bandwidth_hz: 320_000_000,
            subcarrier_spacing_hz: 78_125,
            amplitude_convention: "synthetic linear units".into(),
        },
        frames: frames.into_iter(),
    };
    let space = SpaceConfig::from_toml(include_str!("../../../config/space.example.toml")).unwrap();
    let grid = VoxelGrid::new(&space).unwrap();
    let expected_cell = grid.cell_index([4, 2, 0]).unwrap();
    let mapper = PlanarMapper::new(
        &layout,
        TRANSMITTERS.to_vec(),
        RECEIVERS.to_vec(),
        0.5,
        grid,
    )
    .unwrap();

    let (mut stages, _) = common::fake_stages(&common::options(2, 100));
    stages.source = Box::new(source);
    stages.dsp = Box::new(|session, frame| {
        let mut processed = fake_dsp(session, frame)?;
        if processed.captured_at_ns == CAPTURE_NS {
            // The reflector is at (2.25, 1.0, 0.5), one metre below both antennas.
            processed.reflections.push(ReflectionObservation {
                tx: 0,
                rxs: [0, 1],
                path_length_m: 2.25_f64.hypot(1.0) + 1.25_f64.hypot(1.0),
                bearing_rad: 0.0,
            });
        }
        Ok(processed)
    });
    stages.mapping = Box::new(move |frame| {
        Ok(MappingOutput {
            occupancy: mapper.map(frame),
            tracks: Vec::new(),
            diagnostics: FrameDiagnostics::default(),
        })
    });

    let (pipeline, outputs) = spawn(stages, PipelineOptions::default()).unwrap();
    let timeout = Duration::from_secs(3);
    let PipelineOutput::Frame { seq, occupancy, .. } = outputs.recv_timeout(timeout).unwrap()
    else {
        panic!("expected an occupancy frame");
    };
    assert_eq!(seq, 0);
    assert_eq!(occupancy.timestamp, 0);
    assert!(occupancy.centroids.is_empty());
    assert!(
        occupancy
            .grid
            .cells
            .iter()
            .all(|state| matches!(state, OccupancyState::Unknown))
    );

    let PipelineOutput::Frame {
        seq,
        occupancy,
        tracks,
        diagnostics,
        timings,
        ..
    } = outputs.recv_timeout(timeout).unwrap()
    else {
        panic!("expected a mapped reflection");
    };
    assert_eq!(seq, 1);
    // The pipeline copies the DSP features into the frame's diagnostics.
    assert_eq!(diagnostics.reflections.len(), 1);
    assert_eq!(diagnostics.motion_energy, None);
    assert!(timings.end_to_end > Duration::ZERO);
    assert!(timings.end_to_end >= timings.dsp + timings.mapping + timings.classifier);
    assert_eq!(occupancy.timestamp, CAPTURE_NS);
    assert!(tracks.is_empty());
    let [centroid] = occupancy.centroids.as_slice() else {
        panic!("expected one centroid");
    };
    assert!((centroid.x - 2.25).abs() < 1e-12);
    assert!((centroid.y - 1.0).abs() < 1e-12);
    assert!(centroid.z.is_none());
    for (index, state) in occupancy.grid.cells.iter().enumerate() {
        if index == expected_cell {
            assert!(matches!(state, OccupancyState::Occupied));
        } else {
            assert!(matches!(state, OccupancyState::Unknown));
        }
    }
    assert!(matches!(
        outputs.recv_timeout(timeout),
        Err(RecvTimeoutError::Disconnected)
    ));
    assert_eq!(pipeline.join().unwrap().frames, 2);
}
