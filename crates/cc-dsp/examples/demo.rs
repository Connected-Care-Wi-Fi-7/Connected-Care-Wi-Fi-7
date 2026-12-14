//! Run with `cargo run -p cc-dsp --example demo` from the workspace root.
#![forbid(unsafe_code)]

use cc_core::{CsiPoll, CsiSource, ProcessedFrame};
use cc_dsp::{Pipeline, SessionConfig, Stage};
use cc_sim::{Scene, SimulatedSource};
use std::{fs, path::Path, time::Duration};

const WALK: &str = include_str!("../../cc-sim/scenes/walk.toml");
const FRAMES_PER_SECOND: u64 = 20;
const SIMULATION_SEED: u64 = 42;
const SECONDS_PER_GRAPH: u64 = 1;
const FRAMES_PER_GRAPH: u64 = FRAMES_PER_SECOND * SECONDS_PER_GRAPH;
const FIRST_FRAME: u64 = 1;
const FIRST_TRANSMITTER: usize = 0;
const FIRST_RECEIVER: usize = 0;
const OUTPUT_DIR: &str = "target/cc-dsp-demo";

fn main() -> anyhow::Result<()> {
    // create the simulation source 
    let mut source =
        SimulatedSource::new(Scene::from_toml(WALK)?, FRAMES_PER_SECOND, SIMULATION_SEED)?;

    // create the pipeline session configuration
    // history length = frames per graph, so each graph displays a mutually exclusive list of frames
    let settings = SessionConfig {
        history_length: FRAMES_PER_GRAPH.try_into()?,
        ..SessionConfig::default()
    };

    // create the pipeline with a layout and the config
    let mut pipeline = Pipeline::new(&source.session().layout, settings)?;

    // create the output directory for graphs
    fs::create_dir_all(OUTPUT_DIR)?;

    // process simulation frames until the source ends
    for frame_number in FIRST_FRAME.. {
        let CsiPoll::Frame(capture) = source.poll_frame()? else {
            break;
        };

        // feed the CsiFrame into the pipeline
        // internally this converts CsiFrame to SignalFrame
        pipeline.start_frame(capture)?;

        // the snapshot is an immutable reference to the frame after going through 
        // that stage of the pipeline
        while let Some((stage, snapshot)) = pipeline.next_stage()? {
            if frame_number == FIRST_FRAME {
                let available = snapshot.amplitudes().iter().flatten().count();
                println!("{stage:?} processed {available} samples");
            }
        }

        // convert the SignalFrame into a ProcessedFrame for passing to the 
        // localisation engine
        let output: ProcessedFrame = pipeline.finish()?;

        // plot the heatmap
        if frame_number.is_multiple_of(FRAMES_PER_GRAPH) {
            let png =
                pipeline.heatmap(Some(Stage::Background), FIRST_TRANSMITTER, FIRST_RECEIVER)?;
            let path = Path::new(OUTPUT_DIR).join(format!("through-frame-{frame_number}.png"));
            fs::write(&path, png)?;
            let elapsed = Duration::from_nanos(output.captured_at_ns);
            println!("Saved {} at {elapsed:?}", path.display());
        }
    }
    Ok(())
}
