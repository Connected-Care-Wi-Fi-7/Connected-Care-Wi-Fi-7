//! Headless runner: `cc-pipeline <plugins.toml> [--frames N]`.
//!
//! Runs every stage with fakes, prints each alert, then prints the frame
//! counts and latency report. Figures from fakes are fake-verified only.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use cc_core::{AlertKind, PluginConfig};
use cc_pipeline::{FakeOptions, PipelineOptions, PipelineOutput, build_stages, spawn};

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
    let config = PluginConfig::load(&path)
        .with_context(|| format!("failed to load plug-in config {}", path.display()))?;
    let mut fakes = FakeOptions::default();
    if let Some(frames) = frames {
        fakes.frame_count = frames;
    }
    let stages = build_stages(&config, &fakes)?;
    let (pipeline, outputs) = spawn(stages, PipelineOptions::default())?;
    for output in outputs {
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
    println!("Stages are fakes: these figures are fake-verified, not hardware-verified.");
    Ok(())
}
