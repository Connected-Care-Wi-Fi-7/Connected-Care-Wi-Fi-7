//! Headless runner: `cc-pipeline <plugins.toml> [--frames N]`.
//!
//! Runs with fake stages by default and supports scripted occupancy with simulated CSI.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use cc_core::{AlertKind, Track};
use cc_pipeline::{
    FakeAlertSink, FakeOptions, HeightSource, PipelineOptions, PipelineOutput, build_stages,
    load_pipeline_config, real_stage_source, spawn, spawn_ground_truth, spawn_real_stages,
};
use cc_sim::SimulatedSource;

const USAGE: &str = "usage: cc-pipeline <plugins.toml> [--frames N]";

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<(PathBuf, Option<u64>)> {
    let mut path = None;
    let mut frames = None;
    while let Some(arg) = args.next() {
        if arg == "--frames" {
            let value = args.next().context(USAGE)?;
            frames = Some(
                value
                    .parse()
                    .with_context(|| format!("invalid frame count {value:?}; {USAGE}"))?,
            );
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            bail!("unexpected argument {arg:?}; {USAGE}");
        }
    }
    Ok((path.context(USAGE)?, frames))
}

fn main() -> Result<()> {
    let (path, frames) = parse_args(std::env::args().skip(1))?;
    let (config, ground_truth) = load_pipeline_config(&path)?;
    let mut fakes = FakeOptions::default();
    if let Some(frames) = frames {
        fakes.frame_count = frames;
    }
    let ((pipeline, outputs), verification) = match ground_truth {
        Some(mut inputs) => match inputs.real_stages.take() {
            Some(real) => {
                let source = real_stage_source(
                    inputs.scene,
                    inputs.frame_rate_hz,
                    inputs.seed,
                    &real.layout,
                )?
                .with_frame_limit(frames);
                // The alert log records every alert; the console prints them below.
                let sink = Box::new(FakeAlertSink::new());
                (
                    spawn_real_stages(&config, &fakes, source, &inputs.space, &real, sink, None)?,
                    "Real cc-dsp, cc-mapping and cc-alerts stages on simulated CSI: every figure is simulator-verified, not hardware-verified. Latency is measured during unpaced replay and does not represent a real-time run.",
                )
            }
            None => {
                let source = SimulatedSource::new(inputs.scene, inputs.frame_rate_hz, inputs.seed)?
                    .with_frame_limit(frames);
                (
                    spawn_ground_truth(&config, &fakes, source, &inputs.space)?,
                    "Scripted occupancy is simulator-verified. Latency is measured during unpaced replay and does not represent a real-time run.",
                )
            }
        },
        None => (
            spawn(build_stages(&config, &fakes)?, PipelineOptions::default())?,
            "Stages are fakes: these figures are fake-verified, not hardware-verified.",
        ),
    };
    let mut errors = Vec::new();
    for output in outputs {
        if let PipelineOutput::Frame {
            tracks,
            diagnostics,
            ..
        } = &output
            && let [track] = tracks.as_slice()
            && diagnostics.height_source == HeightSource::Scripted
        {
            errors.extend(position_error(track, &diagnostics.ground_truth));
        }
        if let PipelineOutput::Alert(alert) = output {
            let kind = match alert.kind {
                AlertKind::PossibleFall => "possible fall",
                AlertKind::ZoneEntry => "zone entry",
            };
            let seconds = alert.timestamp as f64 / 1e9;
            println!("alert {}: {kind} at {seconds:.2} s", alert.id);
        }
    }
    let report = pipeline.join()?;
    println!();
    println!("{report}");
    if !errors.is_empty() {
        errors.sort_by(f64::total_cmp);
        let mean = errors.iter().sum::<f64>() / errors.len() as f64;
        let p95 = errors[(errors.len() * 95 / 100).min(errors.len() - 1)];
        println!(
            "position error: mean {mean:.3} m, p95 {p95:.3} m over {} of {} frames with an estimate",
            errors.len(),
            report.frames
        );
    }
    println!("{verification}");
    Ok(())
}

/// Floor distance from an estimated track to the nearest scripted occupant.
fn position_error(track: &Track, scripted: &[Track]) -> Option<f64> {
    scripted
        .iter()
        .map(|truth| {
            (track.position.x - truth.position.x).hypot(track.position.y - truth.position.y)
        })
        .min_by(f64::total_cmp)
}
