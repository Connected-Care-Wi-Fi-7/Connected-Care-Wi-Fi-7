#![forbid(unsafe_code)]
//! Replays a CSI recording and prints each frame's recorded and elapsed time.
//!
//! Usage: `replay_recording RECORDING.ccrec.jsonl [--real-time]`

use cc_core::{CsiPoll, CsiSource};
use cc_sim::recording::{Pacing, ReplaySource};
use std::{env, error::Error, process::ExitCode, thread, time::Duration, time::Instant};

/// Nanoseconds in one second, to print frame timestamps in seconds.
const NANOS_PER_SECOND: f64 = 1e9;

/// How long to sleep after a `Pending` poll before polling again.
const PENDING_RETRY_DELAY: Duration = Duration::from_millis(1);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Replay errors already include their cause and line number.
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (path, pacing) = match args.as_slice() {
        [path] => (path, Pacing::AsFastAsPossible),
        [path, flag] if flag == "--real-time" => (path, Pacing::RealTime),
        _ => return Err("usage: replay_recording RECORDING.ccrec.jsonl [--real-time]".into()),
    };
    let mut source = ReplaySource::open(path)?.with_pacing(pacing);
    let header = source.header();
    println!(
        "{:?} source: {}, {} Hz, {:?} pacing",
        header.source.kind, header.source.description, header.frame_rate_hz, pacing
    );

    let start = Instant::now();
    let mut frames = 0;
    loop {
        match source.poll_frame()? {
            CsiPoll::Frame(frame) => {
                let tone = frame
                    .csi
                    .get(&source.session().layout, 0, 0, 0)
                    .and_then(Option::as_ref)
                    .ok_or("missing first tone")?;
                println!(
                    "recorded {:>7.3} s  elapsed {:>7.3} s  first tone {:+.5} {:+.5}i",
                    frame.captured_at_ns as f64 / NANOS_PER_SECOND,
                    start.elapsed().as_secs_f64(),
                    tone.real,
                    tone.imaginary
                );
                frames += 1;
            }
            // The source never blocks, so wait briefly before polling again.
            CsiPoll::Pending => thread::sleep(PENDING_RETRY_DELAY),
            CsiPoll::EndOfStream => break,
        }
    }
    println!("replayed {frames} frames");
    Ok(())
}
