//! Headless runner: `cc-pipeline <plugins.toml> [--frames N]`.
//!
//! Runs with fake stages by default and supports scripted occupancy with simulated CSI.
#![forbid(unsafe_code)]

use std::{fs, path::PathBuf};

use anyhow::{Context, Result, bail};
use cc_core::{AlertKind, PluginConfig};
use cc_mapping::SpaceConfig;
use cc_pipeline::{
    FakeOptions, PipelineOptions, PipelineOutput, build_stages, spawn, spawn_ground_truth,
};
use cc_sim::{Scene, SimulatedSource};
use serde::Deserialize;

const USAGE: &str = "usage: cc-pipeline <plugins.toml> [--frames N]";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroundTruthConfig {
    scene: PathBuf,
    space: PathBuf,
    frame_rate_hz: u64,
    seed: u64,
}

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
    let contents = fs::read_to_string(&path)
        .with_context(|| format!("failed to load plug-in config {}", path.display()))?;
    let mut table: toml::Table = toml::from_str(&contents)
        .with_context(|| format!("invalid pipeline config {}", path.display()))?;
    let ground_truth: Option<GroundTruthConfig> = table
        .remove("ground_truth")
        .map(toml::Value::try_into)
        .transpose()
        .context("invalid [ground_truth] configuration")?;
    let config = PluginConfig::from_toml(&toml::to_string(&table)?)
        .with_context(|| format!("invalid plug-in config {}", path.display()))?;
    let mut fakes = FakeOptions::default();
    if let Some(frames) = frames {
        fakes.frame_count = frames;
    }
    let ((pipeline, outputs), verification) = if let Some(settings) = ground_truth {
        let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let scene_path = directory.join(settings.scene);
        let space_path = directory.join(settings.space);
        let scene = Scene::load(&scene_path)
            .with_context(|| format!("failed to load scene {}", scene_path.display()))?;
        let space = SpaceConfig::load(&space_path)
            .with_context(|| format!("failed to load space {}", space_path.display()))?;
        let source = SimulatedSource::new(scene, settings.frame_rate_hz, settings.seed)?
            .with_frame_limit(frames);
        (
            spawn_ground_truth(&config, &fakes, source, &space)?,
            "Scripted occupancy from simulated CSI timestamps; figures are simulator-verified.",
        )
    } else {
        (
            spawn(build_stages(&config, &fakes)?, PipelineOptions::default())?,
            "Stages are fakes: these figures are fake-verified, not hardware-verified.",
        )
    };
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
    println!("{verification}");
    Ok(())
}
