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
        while let CsiPoll::Frame(frame) = source.poll_frame()? {
            println!(
                "{id} {} ns {:?}",
                frame.captured_at_ns,
                frame.csi.get(&source.session().layout, 0, 0, 0)
            );
        }
    }
    Ok(())
}
