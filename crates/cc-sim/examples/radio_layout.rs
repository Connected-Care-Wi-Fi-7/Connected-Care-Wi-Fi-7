#![forbid(unsafe_code)]
use cc_core::{CsiPoll, CsiSource};
use cc_sim::{RadioLayout, Scene, SimulatedSource};
use std::{env, error::Error};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [scene, layout] = args.as_slice() else {
        return Err("usage: radio_layout SCENE.toml LAYOUT.toml".into());
    };
    let streams =
        SimulatedSource::from_layout(Scene::load(scene)?, 2, 42, &RadioLayout::load(layout)?)?;
    for (id, mut source) in streams {
        let layout = source.session().layout.clone();
        while let CsiPoll::Frame(frame) = source.poll_frame()? {
            // One line per receive chain; chains share the frame's capture time.
            for rx in 0..layout.rx_count {
                let tone = frame
                    .csi
                    .get(&layout, 0, rx, 0)
                    .and_then(Option::as_ref)
                    .ok_or("missing first tone")?;
                let chain = if layout.rx_count > 1 {
                    format!(" chain {rx}")
                } else {
                    String::new()
                };
                println!(
                    "{id}{chain} {} ns real={} imaginary={}",
                    frame.captured_at_ns, tone.real, tone.imaginary
                );
            }
        }
    }
    Ok(())
}
