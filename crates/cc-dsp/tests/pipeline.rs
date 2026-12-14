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

