use crate::{
    Background, Pipeline, PipelineError, SessionConfig, SignalFrame, SignalSession, Stage,
};
use cc_core::{ComplexCsi, CsiFrame, CsiLayout, CsiTensor, ProcessedFrame, ReflectionObservation};

/// contains the strict stage ordering from start to end
const ORDER: [Stage; 6] = [
    Stage::SubcarrierUnwrap,
    Stage::TemporalUnwrap,
    Stage::PhaseResiduals,
    Stage::Hampel,
    Stage::Wavelet,
    Stage::Background,
];

/// splits the subcarriers either side of zero, skipping the DC tone
fn synthetic_layout(txs: usize, rxs: usize, subcarriers: u16) -> CsiLayout {
    let count = i32::from(subcarriers);
    let negative = count / 2;
    let positive = count - negative;
    CsiLayout {
        tx_count: txs,
        rx_count: rxs,
        subcarrier_indices: (-negative..0).chain(1..=positive).collect(),
    }
}

/// gets the next repeatable draw between 0 and 1 using SplitMix64
fn synthetic_draw(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let bits = (z ^ (z >> 31)) >> 11;
    bits as f64 / (1_u64 << 53) as f64
}

/// generates the same complex samples for a given layout and seed
/// roughly 2% are missing and another 2% have an amplitude spike
fn synthetic_samples(layout: &CsiLayout, seed: u64) -> Vec<Option<ComplexCsi>> {
    use std::f64::consts::{PI, TAU};

    let mut samples =
        Vec::with_capacity(layout.tx_count * layout.rx_count * layout.subcarrier_indices.len());
    let mut state = seed;
    let offset = (seed % 16) as f64 * TAU / 16.0;
    for tx in 0..layout.tx_count {
        for rx in 0..layout.rx_count {
            let drift = offset + tx as f64 - rx as f64;
            for &tone in &layout.subcarrier_indices {
                let draw = synthetic_draw(&mut state);
                if draw < 0.02 {
                    samples.push(None);
                    continue;
                }
                let tone = f64::from(tone);
                let gain = if draw < 0.04 { 8.0 } else { 1.0 };
                let amplitude = (5.0 + tone.sin() + drift.sin()) * gain;
                let phase = drift + 0.75 * tone + 0.25 * tone.cos();
                let phase = (phase + PI).rem_euclid(TAU) - PI;
                samples.push(Some(ComplexCsi {
                    real: amplitude * phase.cos(),
                    imaginary: amplitude * phase.sin(),
                }));
            }
        }
    }
    samples
}

/// uses the seed as the capture timestamp so a failed case can be replayed
fn capture(layout: &CsiLayout, seed: u64) -> CsiFrame {
    frame(layout, seed, synthetic_samples(layout, seed))
}

/// packs the samples into a CsiFrame in transmitter, receiver and subcarrier order
fn frame(layout: &CsiLayout, timestamp: u64, samples: Vec<Option<ComplexCsi>>) -> CsiFrame {
    CsiFrame {
        captured_at_ns: timestamp,
        csi: CsiTensor::new(layout, samples).unwrap(),
    }
}

/// adds known noise, half turns, spikes and gaps at fixed positions in each stream
fn inject_edge_cases(samples: &mut [Option<ComplexCsi>], n: usize) {
    if n == 80 {
        samples.fill(None);
        return;
    }
    let real = |x| {
        Some(ComplexCsi {
            real: x,
            imaginary: 0.0,
        })
    };
    for (i, sample) in samples.iter_mut().take(65).enumerate() {
        *sample = match i {
            0 => real(if n.is_multiple_of(2) { 1.1 } else { 0.9 }),
            1 => real(-1.0),
            2 => real(1.0),
            3 => real(match n % 10 {
                4 => 50.0,
                9 => 0.1,
                _ => 4.0,
            }),
            4 if n < 5 || n.is_multiple_of(7) => None,
            4 => real(if n < 50 { 2.0 } else { 6.0 }),
            30..60 if n.is_multiple_of(3) || i != 43 => None,
            60..65 if n.is_multiple_of(2) => None,
            _ => continue,
        };
    }
}

/// gives each stream 100 seeds and checks the converted frame against the raw
/// samples before using it as the starting point for the stage checks
fn captures(layout: &CsiLayout, stream: usize) -> impl Iterator<Item = (CsiFrame, SignalFrame)> {
    (0..100).map(move |n| {
        let seed = (stream * 100 + n) as u64;
        let mut samples = synthetic_samples(layout, seed);
        inject_edge_cases(&mut samples, n);
        let capture = frame(layout, seed, samples.clone());
        let input = SignalFrame::from_csi_frame(layout, &capture).unwrap();
        assert_eq!(input.captured_at_ns(), seed);
        for (i, sample) in samples.iter().enumerate() {
            let z = sample.as_ref();
            assert_eq!(
                input.amplitudes()[i],
                z.map(|v| v.real.hypot(v.imaginary)),
                "seed {seed}, sample {i}"
            );
            assert_eq!(
                input.phases()[i],
                z.map(|v| v.imaginary.atan2(v.real)),
                "seed {seed}, sample {i}"
            );
        }
        (capture, input)
    })
}

/// constructs a session for testing using default implementations
/// for hampel, wavelet, and background configuration
fn test_session(layout: &CsiLayout, length: usize) -> SignalSession {
    SignalSession::new(
        layout,
        SessionConfig {
            history_length: length,
            ..Default::default()
        },
    )
    .unwrap()
}

/// starts a new pipeline with empty histories
fn test_pipeline(layout: &CsiLayout, length: usize) -> Pipeline {
    Pipeline::new(
        layout,
        SessionConfig {
            history_length: length,
            ..Default::default()
        },
    )
    .unwrap()
}

/// asserts that the pipeline follows the strict stage ordering,
/// and the frame's timestamp is unchanged throughout each stage,
/// then retrieves the ProcessedFrame from the end of the pipeline
fn stepped(pipeline: &mut Pipeline, input: CsiFrame) -> ProcessedFrame {
    let timestamp = input.captured_at_ns;
    pipeline.start_frame(input).unwrap();
    for expected in ORDER {
        let (stage, frame) = pipeline.next_stage().unwrap().unwrap();
        assert_eq!(stage, expected);
        assert_eq!(frame.captured_at_ns(), timestamp);
    }
    assert!(pipeline.next_stage().unwrap().is_none());
    assert!(pipeline.next_stage().unwrap().is_none());
    pipeline.finish().unwrap()
}

/// contains the snapshots of previous frames after they pass through each
/// stage of the pipeline
fn histories(session: &SignalSession) -> [&crate::FrameBuffer; 7] {
    [
        session.inputs(),
        session.unwrapped_subcarriers(),
        session.unwrapped_frames(),
        session.phase_residuals(),
        session.hampel_filtered(),
        session.wavelet_denoised(),
        session.background_removed(),
    ]
}

/// asserts that two SignalSessions have the exact same state,
/// but not necessarily the same data in memory
fn assert_same_state(actual: &SignalSession, control: &SignalSession) {
    assert_eq!(
        actual.background().amplitudes(),
        control.background().amplitudes()
    );
    for (left, right) in histories(actual).into_iter().zip(histories(control)) {
        assert_eq!(left.frames().len(), right.frames().len());
        for (a, b) in left.frames().iter().zip(right.frames()) {
            assert_eq!(a.captured_at_ns(), b.captured_at_ns());
            assert_eq!(a.amplitudes(), b.amplitudes());
            assert_eq!(a.phases(), b.phases());
        }
    }
}

/// asserts that two ProcessedFrames have the exact same signal after going through the pipeline
/// verifies that the pipeline is deterministic
fn assert_same_output(layout: &CsiLayout, actual: ProcessedFrame, control: ProcessedFrame) {
    assert_eq!(actual.captured_at_ns, control.captured_at_ns);
    for tx in 0..layout.tx_count {
        for rx in 0..layout.rx_count {
            for tone in 0..layout.subcarrier_indices.len() {
                let sample = |frame: &ProcessedFrame| {
                    frame
                        .signals
                        .get(layout, tx, rx, tone)
                        .unwrap()
                        .as_ref()
                        .map(|s| (s.amplitude, s.dynamic_amplitude, s.phase_rad))
                };
                assert_eq!(sample(&actual), sample(&control));
            }
        }
    }
}

#[path = "support/generated.rs"]
mod generated;
#[path = "support/propositions.rs"]
mod propositions;

/// asserts an invalid frame doesn't change the session state
/// asserts that session state doesn't change after each stage of the pipeline
/// asserts that pipelines are deterministic in their output, and their final state
/// by comparing against a control pipeline with the same input frame
#[test]
fn rejected_and_abandoned_captures_leave_the_next_output_unchanged() {
    let layout = synthetic_layout(10, 10, 30);
    let mut pipeline = test_pipeline(&layout, 1);
    let mut control = test_pipeline(&layout, 1);
    stepped(&mut pipeline, capture(&layout, 0));
    stepped(&mut control, capture(&layout, 0));
    let short = synthetic_layout(1, 1, 1);
    let invalid = frame(&short, 1, vec![None]);
    assert!(matches!(
        pipeline.start_frame(invalid),
        Err(PipelineError::Frame(_))
    ));
    assert_same_state(pipeline.session(), control.session());
    for count in 0..=ORDER.len() {
        pipeline.start_frame(capture(&layout, 1)).unwrap();
        for _ in 0..count {
            pipeline.next_stage().unwrap().unwrap();
        }
        assert_same_state(pipeline.session(), control.session());
    }
    let output = stepped(&mut pipeline, capture(&layout, 2));
    assert_eq!(output.captured_at_ns, 2);
    let expected = stepped(&mut control, capture(&layout, 2));
    assert_same_output(&layout, output, expected);
    assert_same_state(pipeline.session(), control.session());
}

/// asserts that calling finish() on the pipeline before all stages were called
/// produces an Incomplete error, and the session state is unchanged
/// asserts that finishing the pipeline with invalid reflections produces
/// an Output error, and the session state is unchanged
#[test]
fn early_finish_and_failed_output_do_not_commit() {
    let layout = synthetic_layout(10, 10, 30);
    let mut pipeline = test_pipeline(&layout, 1);
    let control = test_pipeline(&layout, 1);
    pipeline.start_frame(capture(&layout, 0)).unwrap();
    pipeline.next_stage().unwrap();
    assert!(matches!(pipeline.finish(), Err(PipelineError::Incomplete)));
    assert_same_state(pipeline.session(), control.session());
    pipeline.start_frame(capture(&layout, 1)).unwrap();
    let early = pipeline.finish_with_reflections(|_, _| panic!("estimated an incomplete capture"));
    assert!(matches!(early, Err(PipelineError::Incomplete)));
    pipeline.start_frame(capture(&layout, 2)).unwrap();
    while pipeline.next_stage().unwrap().is_some() {}
    let invalid = ReflectionObservation {
        tx: 0,
        rxs: [0, 0],
        path_length_m: 1.0,
        bearing_rad: 0.0,
    };
    let result = pipeline.finish_with_reflections(|_, _| vec![invalid]);
    assert!(matches!(result, Err(PipelineError::Output(_))));
    assert_same_state(pipeline.session(), control.session());
}

/// asserts that disabling frame history doesn't prevent background subtraction
/// or adaptation from working
#[test]
fn zero_history_keeps_both_amplitudes_and_adapts_background() {
    let layout = synthetic_layout(1, 1, 1);
    let mut pipeline = test_pipeline(&layout, 0);
    for (timestamp, amplitude) in [(0, 10.0), (1, 12.0)] {
        let sample = ComplexCsi {
            real: amplitude,
            imaginary: 0.0,
        };
        let input = frame(&layout, timestamp, vec![Some(sample)]);
        let output = stepped(&mut pipeline, input);
        let position = output.signals.get(&layout, 0, 0, 0).unwrap();
        let signal = position.as_ref().unwrap();
        assert_eq!(signal.amplitude, amplitude);
        assert_eq!(signal.dynamic_amplitude, amplitude - 10.0);
    }
    assert_eq!(pipeline.session().background().amplitudes(), [Some(10.2)]);
    assert!(
        histories(pipeline.session())
            .iter()
            .all(|b| b.frames().is_empty())
    );
}

/// checks that replaying a seed gives the same samples including gaps and spikes
#[test]
fn seeded_captures_are_repeatable() {
    let layout = synthetic_layout(10, 10, 30);
    let replay = || SignalFrame::from_csi_frame(&layout, &capture(&layout, 2)).unwrap();
    let first = replay();
    let second = replay();
    assert_eq!(first.amplitudes(), second.amplitudes());
    assert_eq!(first.phases(), second.phases());
    assert!(first.amplitudes().iter().any(Option::is_none));
    assert!(first.amplitudes().iter().flatten().any(|&a| a > 7.0));
}

/// checks that bad coefficients are treated as missing without losing the valid one
#[test]
fn non_finite_samples_leave_gaps_in_the_output() {
    let layout = synthetic_layout(1, 1, 3);
    let mut pipeline = test_pipeline(&layout, 1);
    let samples = [(f64::NAN, 0.0), (3.0, 4.0), (0.0, f64::INFINITY)]
        .map(|(real, imaginary)| Some(ComplexCsi { real, imaginary }));
    let output = stepped(&mut pipeline, frame(&layout, 0, samples.into()));
    for i in [0, 2] {
        assert!(output.signals.get(&layout, 0, 0, i).unwrap().is_none());
    }
    assert_eq!(
        pipeline.session().background().amplitudes(),
        [None, Some(5.0), None]
    );
}

#[test]
fn rejected_replacement_keeps_the_active_pipeline_and_history() {
    let layout = synthetic_layout(1, 1, 8);
    let mut active = test_pipeline(&layout, 16);
    let mut control = test_pipeline(&layout, 16);
    for pipeline in [&mut active, &mut control] {
        pipeline.process(capture(&layout, 0)).unwrap();
    }

    let invalid = SessionConfig {
        wavelet_levels: 3,
        ..Default::default()
    };
    assert!(matches!(
        Pipeline::new(&layout, invalid),
        Err(PipelineError::Session(_))
    ));
    let next = active.process(capture(&layout, 1)).unwrap();
    assert_eq!(next.captured_at_ns, 1);
    assert_same_output(&layout, next, control.process(capture(&layout, 1)).unwrap());
    assert_same_state(active.session(), control.session());
}

/// checks that invalid settings are rejected before they can be used in a session
#[test]
fn rejects_invalid_stage_settings() {
    let layout = synthetic_layout(1, 1, 1);
    let defaults = SessionConfig::default();
    let reject = |config| {
        assert!(matches!(
            Pipeline::new(&layout, config),
            Err(PipelineError::Session(_))
        ))
    };
    reject(SessionConfig {
        hampel_window: 2,
        ..defaults
    });
    reject(SessionConfig {
        wavelet_levels: 3,
        ..defaults
    });
    reject(SessionConfig {
        background_rate: 1.1,
        ..defaults
    });
    for x in [-0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        reject(SessionConfig {
            hampel_threshold: x,
            ..defaults
        });
        reject(SessionConfig {
            amplitude_threshold: x,
            ..defaults
        });
        reject(SessionConfig {
            phase_threshold: x,
            ..defaults
        });
        reject(SessionConfig {
            background_rate: x,
            ..defaults
        });
    }
}

/// checks that a wrong sized frame or invalid estimate doesn't leave a partially
/// processed frame or a partially updated background
#[test]
fn invalid_stage_inputs_are_rejected_before_mutation() {
    let layout = synthetic_layout(1, 1, 3);
    let short = synthetic_layout(1, 1, 1);
    let mut session = test_session(&short, 1);
    let mut signal = SignalFrame::from_csi_frame(&layout, &capture(&layout, 0)).unwrap();
    let before = signal.clone();
    assert!(crate::unwrap_over_subcarriers(&mut signal, &session).is_err());
    assert!(crate::unwrap_over_frames(&mut signal, &session).is_err());
    assert!(crate::remove_background(&mut signal, &mut session).is_err());
    assert_eq!(session.background().amplitudes(), [None]);
    let mut session = test_session(&layout, 1);
    session.background_mut().amplitudes_mut()[2] = Some(f64::INFINITY);
    assert!(crate::remove_background(&mut signal, &mut session).is_err());
    assert_eq!(
        session.background().amplitudes(),
        [None, None, Some(f64::INFINITY)]
    );
    *session.background_mut() = Background::new(&short, 0.1).unwrap();
    assert!(crate::remove_background(&mut signal, &mut session).is_err());
    assert_eq!(signal.amplitudes(), before.amplitudes());
    assert_eq!(signal.phases(), before.phases());
}

/// checks that each plot uses only finished captures and a bad link doesn't
/// stop the current capture from finishing
#[cfg(feature = "heatmaps")]
#[test]
fn heatmaps_only_show_committed_history() {
    let layout = synthetic_layout(1, 1, 8);
    let mut pipeline = test_pipeline(&layout, 2);
    assert!(pipeline.heatmap(None, 0, 0).is_err());
    stepped(&mut pipeline, capture(&layout, 0));
    let first = pipeline.heatmap(None, 0, 0).unwrap();
    pipeline.start_frame(capture(&layout, 1_000_000)).unwrap();
    while pipeline.next_stage().unwrap().is_some() {}
    assert!(pipeline.heatmap(None, 1, 0).is_err());
    assert_eq!(pipeline.heatmap(None, 0, 0).unwrap(), first);
    pipeline.finish().unwrap();
    assert_ne!(pipeline.heatmap(None, 0, 0).unwrap(), first);
    for stage in ORDER {
        let png = pipeline.heatmap(Some(stage), 0, 0).unwrap();
        assert!(image::load_from_memory(&png).is_ok(), "{stage:?}");
    }
}

/// checks that changing the spacing between tones doesn't move the rows
/// when the samples for the selected link stay the same
#[cfg(feature = "heatmaps")]
#[test]
fn heatmap_rows_follow_frame_order_for_sparse_subcarriers() {
    let mut layout = synthetic_layout(1, 2, 8);
    let input = capture(&layout, 0);
    let plot = |layout: &CsiLayout| {
        let mut pipeline = test_pipeline(layout, 1);
        stepped(&mut pipeline, input.clone());
        pipeline.heatmap(None, 0, 1).unwrap()
    };
    let dense = plot(&layout);
    layout.subcarrier_indices = vec![-48, -32, -16, -1, 1, 16, 32, 48];
    assert!(plot(&layout) == dense, "tone spacing changed the heatmap");
}
