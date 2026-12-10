#![forbid(unsafe_code)]
//! Records a scripted scene to a CSI recording file.
//!
//! Usage: `record_scene SCENE.toml RATE_HZ SEED OUT.ccrec.jsonl`

use cc_sim::recording::{RecordingSource, SourceKind, record};
use cc_sim::{Scene, SimulatedSource};
use std::{env, error::Error, fs::File, io::BufWriter, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [scene_path, rate, seed, out] = args.as_slice() else {
        return Err("usage: record_scene SCENE.toml RATE_HZ SEED OUT.ccrec.jsonl".into());
    };
    let rate: u64 = rate.parse()?;
    let seed: u64 = seed.parse()?;
    // Only the file name goes in the header, so local paths are never recorded.
    let scene_name = Path::new(scene_path)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("scene path has no file name")?;
    let mut source = SimulatedSource::new(Scene::load(scene_path)?, rate, seed)?;
    let origin = RecordingSource {
        kind: SourceKind::Simulator,
        description: format!("{scene_name}, {rate} Hz, seed {seed}"),
    };
    let sink = BufWriter::new(File::create(out)?);
    let (_, count) = record(&mut source, sink, rate, origin)?;
    println!("wrote {count} frames to {out}");
    Ok(())
}
