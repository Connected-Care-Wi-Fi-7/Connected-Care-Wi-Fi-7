//! Run with `cargo run -p cc-dsp --example demo` from the workspace root.
#![forbid(unsafe_code)]

use cc_core::{CsiPoll, CsiSource, ProcessedFrame};
use cc_dsp::{Pipeline, SessionConfig};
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

    // Start with raw input, then record the pipeline's actual stage order on the first frame.
    let mut plots = vec![(None, String::from("Input"))];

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
                plots.push((Some(stage), format!("{stage:?}")));
                let available = snapshot.amplitudes().iter().flatten().count();
                println!("{stage:?} processed {available} samples");
            }
        }

        // convert the SignalFrame into a ProcessedFrame for passing to the
        // localisation engine
        let output: ProcessedFrame = pipeline.finish()?;

        // Compare the same window of captures before and after each processing step.
        if frame_number.is_multiple_of(FRAMES_PER_GRAPH) {
            let folder = Path::new(OUTPUT_DIR).join(format!("through-frame-{frame_number}"));
            fs::create_dir_all(&folder)?;
            for (order, (stage, name)) in plots.iter().enumerate() {
                let png = pipeline.heatmap(*stage, FIRST_TRANSMITTER, FIRST_RECEIVER)?;
                fs::write(folder.join(format!("{order:02}-{name}.png")), png)?;
            }
            let elapsed = Duration::from_nanos(output.captured_at_ns);
            println!(
                "Saved {} heatmaps in {} at {elapsed:?}",
                plots.len(),
                folder.display()
            );
        }
    }
    Ok(())
}
