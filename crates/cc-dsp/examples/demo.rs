//! Run with `cargo run -p cc-dsp --features heatmaps --example demo` from the workspace root.
#![forbid(unsafe_code)]

use anyhow::{Context, ensure};
use cc_core::{CsiFrame, CsiLayout, CsiPoll, CsiSource, CsiTensor, ProcessedFrame};
use cc_dsp::{Antennas, Pipeline, SessionConfig, Side, Stage};
use cc_sim::{RadioLayout, Scene, SimulatedSource};
use std::{fs, path::Path, time::Duration};

const WALK: &str = include_str!("../../cc-sim/scenes/walk.toml");
const FRAMES_PER_SECOND: usize = 200;
const SECONDS_PER_GRAPH: usize = 1;
const FRAMES_PER_GRAPH: usize = FRAMES_PER_SECOND * SECONDS_PER_GRAPH;
const OUTPUT_DIR: &str = "target/cc-dsp-demo";
const NOISE: bool = true;

/// cc-sim polls one antenna path at a time
/// use the two RX antenna positions for each of the two TX antennas
fn antenna_paths(tx_x: f64, seed: u64) -> anyhow::Result<[SimulatedSource; 2]> {
    let layout = RadioLayout::from_toml(&format!(
        r#"
        router = [{tx_x}, 0, 0.875]
        noise_enabled = {NOISE}

        [[receivers]]
        id = "rx0"
        position = [0, 0, 0.875]

        [[receivers]]
        id = "rx1"
        position = [0.02, 0, 0.875]
    "#
    ))?;

    let scene = Scene::from_toml(WALK)?;
    let mut paths = SimulatedSource::from_layout(scene, FRAMES_PER_SECOND as u64, seed, &layout)?;

    let rx0 = paths.remove("rx0").context("missing RX antenna 0")?;
    let rx1 = paths.remove("rx1").context("missing RX antenna 1")?;
    Ok([rx0, rx1])
}

/// poll the four paths in TX, RX order and keep the simulator's timestamp
fn poll_frame(
    paths: &mut [SimulatedSource; 4],
    layout: &CsiLayout,
) -> anyhow::Result<Option<CsiFrame>> {
    let mut timestamp = None;
    let mut samples = Vec::new();

    for path in paths {
        let frame = match path.poll_frame()? {
            CsiPoll::Frame(frame) => frame,
            CsiPoll::EndOfStream => continue,
            CsiPoll::Pending => anyhow::bail!("unexpected pending simulator frame"),
        };

        let time = *timestamp.get_or_insert(frame.captured_at_ns);
        ensure!(frame.captured_at_ns == time, "antenna timestamps differ");

        let single = &path.session().layout;
        for k in 0..single.subcarrier_indices.len() {
            let sample = frame
                .csi
                .get(single, 0, 0, k)
                .context("missing subcarrier")?;
            samples.push(sample.clone());
        }
    }

    let Some(captured_at_ns) = timestamp else {
        return Ok(None);
    };

    // the tensor length check also catches a path that ended early
    let csi = CsiTensor::new(layout, samples).map_err(anyhow::Error::msg)?;
    Ok(Some(CsiFrame {
        captured_at_ns,
        csi,
    }))
}

fn main() -> anyhow::Result<()> {
    let [tx0_rx0, tx0_rx1] = antenna_paths(3.0, 42)?;
    let [tx1_rx0, tx1_rx1] = antenna_paths(3.02, 43)?;
    let mut paths = [tx0_rx0, tx0_rx1, tx1_rx0, tx1_rx1];

    let mut session = paths[0].session().clone();
    session.layout.tx_count = 2;
    session.layout.rx_count = 2;

    // the RX antennas run along +x and the walk is on the +y side
    let antennas = Antennas {
        spacing_m: 0.02,
        orientation_rad: 0.,
        side: Side::Left,
        direct_m: 3.,
        max_path_m: 12.,
    };

    let settings = SessionConfig {
        history_length: FRAMES_PER_GRAPH,
        ..SessionConfig::default()
    };

    let mut pipeline = Pipeline::with_antennas(&session, settings, antennas)?;
    let mut plots = vec![(None, String::from("Input"))];
    let mut shown_reflection = false;
    let mut frame_number = 0_usize;

    println!("One transmitter and one receiver, each with two antennas");
    println!("Raw input + history -> path length and bearing from TX 0 to RX antennas 0 and 1");

    while let Some(frame) = poll_frame(&mut paths, &session.layout)? {
        pipeline.start_frame(frame)?;
        frame_number += 1;

        // record the order of the stages on the first frame
        while let Some((stage, _)) = pipeline.next_stage()? {
            if frame_number == 1 {
                plots.push((Some(stage), format!("{stage:?}")));
            }
        }

        // finish uses the saved snapshots to fill ProcessedFrame
        let output = pipeline.finish()?;
        let graph_ready = frame_number.is_multiple_of(FRAMES_PER_GRAPH);
        let has_reflection = !output.reflections.is_empty();

        if frame_number == 1 || (!shown_reflection && has_reflection) || graph_ready {
            show_features(&output, &session.layout);
        }
        shown_reflection |= has_reflection;

        if graph_ready {
            save_heatmaps(&pipeline, &plots, frame_number)?;
        }
    }

    Ok(())
}

/// print one subcarrier as an example alongside the features for the whole frame
fn show_features(output: &ProcessedFrame, layout: &CsiLayout) {
    let elapsed = Duration::from_nanos(output.captured_at_ns);
    println!("\nfinish() -> ProcessedFrame at {elapsed:?}");

    if let Some(energy) = output.motion_energy {
        println!("  motion_energy = {energy:.8}");
    }

    if let Some(Some(sample)) = output.signals.get(layout, 0, 0, 0) {
        println!("  TX 0, RX 0, tone {}", layout.subcarrier_indices[0]);
        println!("    amplitude = {:.6}", sample.amplitude);
        println!("    dynamic_amplitude = {:.6}", sample.dynamic_amplitude);

        if let Some(phase) = sample.phase_rad {
            println!("    phase_rad = {phase:.6}");
        }

        match sample.variance {
            Some(value) => println!("    variance = {value:.8}"),
            None => println!("    variance needs a previous sample"),
        }
    }

    if let Some(path) = output.reflections.first() {
        println!(
            "  path_length_m = {:.3}, bearing_rad = {:.3}",
            path.path_length_m, path.bearing_rad
        );
    } else {
        println!("  no usable reflection for this frame");
    }
}

/// compare the same TX and RX antennas before and after each stage
fn save_heatmaps(
    pipeline: &Pipeline,
    plots: &[(Option<Stage>, String)],
    frame: usize,
) -> anyhow::Result<()> {
    let folder = Path::new(OUTPUT_DIR).join(format!("through-frame-{frame}"));
    fs::create_dir_all(&folder)?;

    for (order, (stage, name)) in plots.iter().enumerate() {
        let png = pipeline.heatmap(*stage, 0, 0)?;
        fs::write(folder.join(format!("{order:02}-{name}.png")), png)?;
    }

    println!("Saved {} heatmaps in {}", plots.len(), folder.display());
    Ok(())
}
