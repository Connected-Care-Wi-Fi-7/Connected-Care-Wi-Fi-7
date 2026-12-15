# Scripted CSI simulator

`cc-sim` is a headless Rust library that turns scripted room scenes into synthetic Channel State Information (CSI) frames. It gives pipeline and DSP tests repeatable input using local files and fictional occupants for FR-06 (privacy-first synthetic and controlled testing).

## Run an example scene

The `crates/cc-sim/scenes/` directory contains four TOML files.

| File | Scripted movement | Duration |
| --- | --- | --- |
| `walk.toml` | One occupant walks horizontally and turns a corner at standing height. | 4 s |
| `sit.toml` | One occupant stands, lowers over one second, and stays seated. | 3 s |
| `fall.toml` | One occupant stands, drops over 250 ms with a horizontal shift, and stays low. | 3 s |
| `two-occupants.toml` | Two occupants walk along distinct paths with overlapping movement. | 4 s |

From the repository root, run `cargo test -p cc-sim --test example_scenes` to exercise all four scenes. In Rust code, load a scene, construct `SimulatedSource` with a rate and seed, then read frames through the `CsiSource` trait. The example below runs as a `cc-sim` documentation test and locates the walking scene relative to the crate directory. To use it from another crate, pass your own scene path to `Scene::load`, as shown below.

```rust
use std::path::Path;

use cc_core::{CsiPoll, CsiSource};
use cc_sim::{Scene, SimulatedSource};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes/walk.toml");
    let scene = Scene::load(path)?;
    let mut source = SimulatedSource::new(scene, 30, 42)?;

    assert_eq!(source.session().layout.subcarrier_indices.len(), 8);
    let mut frame_count = 0;
    while let CsiPoll::Frame(frame) = source.poll_frame()? {
        if frame_count == 0 {
            assert_eq!(frame.captured_at_ns, 0);
        }
        frame_count += 1;
    }
    assert_eq!(frame_count, 120);
    Ok(())
}
```

## Scene files and timestamps

- `duration_ms` is a positive integer in milliseconds. Its nanosecond equivalent must fit in an unsigned 64-bit integer.
- Each `[[occupants]]` entry has an unsigned integer `id` unique within the scene and a `keyframes` array. An explicit `occupants = []` describes an empty room.
- Each keyframe has an integer `time_ms` and finite `x_m`, `y_m`, and `height_m` values in metres. The x and y coordinates describe a floor position, and `height_m` is the occupant's positive vertical extent above the floor.
- Each path starts at time zero and ends at `duration_ms`, with strictly increasing keyframe times. Repeat the same pose at two times to hold it. The loader rejects unknown fields.

`Scene::sample_at_ns` takes nanoseconds since scene start. It returns exact poses at keyframes, linearly interpolates each coordinate and height between keyframes, and yields occupants in file order. Queries at the endpoint are valid. Later queries return `None`.

`SimulatedSource` generates one frame on demand per successful poll until the scene ends. For frame index `n`, the capture timestamp is `floor(n × 1,000,000,000 / rate_hz)` nanoseconds. The rate must be a whole number between 1 and 1,000,000,000 Hz, inclusive. At 30 Hz, example timestamps are `0`, `33_333_333`, `66_666_666`, and `100_000_000`. Only timestamps strictly before the scene endpoint produce frames. Polls at and after the end return `EndOfStream`.

The source is unpaced by default. Call `with_pacing(Pacing::RealTime)` to release
frames on the clock at their capture offsets from the first poll. Early polls
return `Pending`, and due frames are delivered in order without changing their
timestamps.

## How movement changes the signal

The fixed session has one transmit stream, one receive chain, and eight sampled OFDM tone indices (`-48, -32, -16, -1, 1, 16, 32, 48`). The metadata describes a 20 MHz channel centred at 5.955 GHz with 78.125 kHz tone spacing. Every tone has a complex coefficient in arbitrary linear amplitude units. Its real and imaginary components encode the length and angle of the same complex value.

The direct path joins the router to the receiver. Each occupant contributes one additional path through the point halfway up their height. Its length is the sum of both legs. For path length L in metres and tone frequency f in hertz, the phase is −2πfL / 299792458 radians. Sum the complex path contributions before adding noise.

The direct path has base amplitude 1. A reflection has base amplitude 0.10 + 0.15h/(1+h), with height h in metres. When distance attenuation is enabled each path amplitude is divided by (1 + L/1 m). A zero-length path retains its full weight. Disabling attenuation preserves the distance-dependent phase and interference.

## Radio layout and replay

Run the one-receiver example from the repository root. It prints the receiver ID, simulated timestamp and first sampled tone at 2 Hz.

```sh
cargo run -p cc-sim --example radio_layout -- crates/cc-sim/scenes/walk.toml crates/cc-sim/layouts/one-receiver.toml
```

```toml
router = [0.0, 0.0, 1.0]
distance_attenuation_enabled = true
noise_enabled = true

[[receivers]]
id = "rx1"
position = [3.0, 0.0, 1.0]
```

Coordinates are finite metres from the designated floor corner, with x and y along the floor edges and z upwards. Add one receiver table per link, with a unique non-empty string ID. Both switches default to true. The single-source constructor uses the example geometry. Existing scenes and layouts use the v2 model unless the v3 options below are set.

Each ID maps to an independently polled source sharing the scene and frame schedule. Enabled noise uses SplitMix64 and adds samples in [-0.01, 0.01) to each component. Configured links mix the run seed with the SplitMix64 finalizer before XOR with the receiver ID’s FNV-1a hash. Each frame mixes the resulting seed again before XOR with its timestamp. Each radio therefore has a repeatable receiver-specific noise sequence. Moving a radio or reordering the layout preserves its noise sequence. Renaming a receiver changes its noise seed. Disable noise for seed-independent geometric comparisons. Replay is bitwise reproducible within the same build.

## Receive antennas and channel sampling (v3)

v3 adds two optional parts to the radio layout: a pair of phase-coherent receive antennas on a receiver, and a configurable channel. A layout without them behaves exactly like v2, and `SimulatedSource::new` always uses the v2 defaults. These options let you test ellipse-and-ray localisation (#83, #23) with simulated CSI.

Run the two-antenna example from the repository root. It prints one line per receive chain for each frame.

```sh
cargo run -p cc-sim --example radio_layout -- crates/cc-sim/scenes/walk.toml crates/cc-sim/layouts/two-antenna-uniform.toml
```

```toml
router = [0.0, 0.0, 1.0]

[channel]
bandwidth_mhz = 160
center_frequency_mhz = 6025
sampling = "uniform"
tone_step = 8

[[receivers]]
id = "rx1"
position = [3.0, 0.0, 1.0]

[receivers.antennas]
count = 2
spacing_m = 0.02
orientation_deg = 90
```

### Receive antennas

- `count` is 1 or 2. With 1, leave out `spacing_m` and `orientation_deg`; this is the same as leaving out the table.
- The receiver's `position` is antenna 0, which is receive chain 0. This is the reference receiver (`rxs[0]`) in ADR 0006.
- Antenna 1 is receive chain 1. It sits `spacing_m` metres from antenna 0, at the same height, in the floor-plan direction `orientation_deg`. That angle is measured from +x towards +y, the same convention as the ADR 0006 bearing.
- `spacing_m` must be finite and positive. A spacing above half a wavelength (about 2.5 cm at 6 GHz) makes the bearing ambiguous. The simulator allows it, so you can test that case.
- `RadioLayout::antenna_positions` returns each receiver's antenna positions in chain order, for code that needs the geometry. The positions are not part of `CsiSession`.

The direct path and every occupant reflection are calculated separately for each antenna, from its own position. With no noise, the phase of `H1 × conj(H0)` at a tone of frequency f is −2πf(L1 − L0)/299792458, where L0 and L1 are the path lengths to the two antennas. Both chains are in the same `CsiFrame`, ordered `[tx, rx, subcarrier]`, so they share one capture timestamp. `CsiSession.layout.rx_count` is 2.

Noise for a frame is drawn in tensor order from the receiver's stream. Chain 0 gets exactly the samples a one-antenna receiver would get, and chain 1 continues the same stream. Adding the second antenna therefore leaves chain 0 bit-for-bit unchanged, and moving a receiver still keeps its noise sequence.

### Channel

| Key | Values | Default |
| --- | --- | --- |
| `bandwidth_mhz` | 20, 40, 80, 160 or 320 | 20 |
| `center_frequency_mhz` | above half the bandwidth | 5955 |
| `sampling` | `"legacy"` or `"uniform"` | `"legacy"` |
| `tone_step` | at least 1, and only with `"uniform"` | none |

`"legacy"` keeps the eight v2 tones at any bandwidth. `"uniform"` samples every multiple of `tone_step` from −edge to +edge, where the edge tone is 122, 244, 500, 1012 or 2036 for 20, 40, 80, 160 or 320 MHz. The tone spacing is always 78.125 kHz. Uniform sampling includes the DC tone (index 0) and the tones beside it, which real EHT hardware leaves empty: ±1 at 20 MHz and ±1 and ±2 at wider bandwidths. The BE200 will not report those tones. `CsiSession` reports the bandwidth, centre frequency and tone indices you configured.

Delay resolution is about c/B: around 15 m of path length at 20 MHz and around 0.94 m at 320 MHz. The tone step sets the longest path length that can be measured without ambiguity: c / (step × 78.125 kHz), which is about 480 m at a step of 8.

## Recording and replay

The `cc_sim::recording` module saves any `CsiSource` stream to a file and plays it back through `ReplaySource`, which also implements `CsiSource`. Recordings give tests and benchmarks repeatable input, and later give hardware captures and converted datasets the same entry point.

### Format, version 1

A recording is a UTF-8 JSON Lines file with the extension `.ccrec.jsonl`. The recorder ends every line with a newline.

- **Line 1, the header:** `format` is always `"cc-csi-recording"` and `version` is `1`. `frame_rate_hz` is the required nominal rate, from 1 to 1,000,000,000 Hz. `source` has a `kind` (`"simulator"`, `"hardware"` or `"dataset"`) and a free-text `description`. `session` is the `CsiSession`, which holds the bandwidth, centre frequency, tone spacing, amplitude convention and subcarrier layout.
- **Each following line, one frame:** a `CsiFrame` serialised with serde. Tensor values are listed transmit stream, receive chain and then subcarrier, with `null` for an unavailable value.
- **Last line, the footer:** `{"end_of_recording":{"frame_count":N}}`, where `N` is the number of frame lines. `RecordingWriter::finish` writes it. A file without the footer was cut off or never finished, so replay reports `Truncated` after returning every complete frame. Replay also rejects a footer whose count differs from the frames read, and any content after the footer.

Frame timestamps must strictly increase and every tensor must match the session layout. Replay is timed by the timestamps alone; the header rate is descriptive. JSON cannot hold NaN or infinities, so the recorder rejects frames that contain them. Values are written and parsed with serde_json's `float_roundtrip` feature, so every coefficient replays bit for bit.

The reader checks `format` and `version` before any other field. A file with another version fails with `UnsupportedVersion`. A change that alters or adds fields needs a new version number and an update to this section.

### Record and replay in code

`record` drains a source that never returns `Pending`, such as `SimulatedSource`, and returns an error if it does. For a live source, poll it in your own loop, pass each frame to `RecordingWriter::write_frame`, and call `RecordingWriter::finish` when you stop, which writes the footer.

```rust
use std::{io::Cursor, path::Path};

use cc_core::{CsiPoll, CsiSource};
use cc_sim::recording::{Pacing, RecordingSource, ReplaySource, SourceKind, record};
use cc_sim::{Scene, SimulatedSource};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let scene_file = "walk.toml";
    // The same rate drives the simulator and goes in the recording header.
    let frame_rate_hz = 30;
    // A fixed seed makes the synthetic noise, and so the recording, repeatable.
    let seed = 42;
    let ms_per_second = 1_000;

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes").join(scene_file);
    let scene = Scene::load(path)?;
    // walk.toml lasts 4,000 ms, so 30 Hz gives 120 frames.
    let expected_frames = scene.duration_ms() * frame_rate_hz / ms_per_second;
    let mut source = SimulatedSource::new(scene, frame_rate_hz, seed)?;
    let origin = RecordingSource {
        kind: SourceKind::Simulator,
        description: format!("{scene_file}, {frame_rate_hz} Hz, seed {seed}"),
    };
    let (bytes, count) = record(&mut source, Vec::new(), frame_rate_hz, origin)?;
    assert_eq!(count as u64, expected_frames);

    let mut replay =
        ReplaySource::from_reader(Cursor::new(bytes))?.with_pacing(Pacing::AsFastAsPossible);
    let mut replayed = 0;
    while let CsiPoll::Frame(_) = replay.poll_frame()? {
        replayed += 1;
    }
    assert_eq!(replayed, count);
    Ok(())
}
```

Use `ReplaySource::open(path)` to read a file. A malformed, cut-off or out-of-order line fails with `CsiSourceError::ReadFailed`, wrapping a `RecordingError` that gives the line number. Every complete frame before that line has already been returned. The error ends the stream: later polls return `EndOfStream`, and no frames after the bad line are replayed.

### Pacing

`Pacing::AsFastAsPossible` is the default and returns each frame as soon as it is polled. `Pacing::RealTime` releases each frame once its offset from the first recorded frame has passed on the clock. The clock starts at the first poll, so a slow start does not cause a burst of frames. Polls before a frame is due return `Pending`, and polling never blocks. A consumer that falls behind gets every due frame in order, one per poll, with none dropped. Tests can replace the system clock with `with_clock` and any `ReplayClock`.

### Record and replay from the command line

```sh
cargo run -p cc-sim --example record_scene -- crates/cc-sim/scenes/walk.toml 2 42 walk-2hz.ccrec.jsonl
```

The arguments are the scene file, rate in hertz, seed and output path. Only the scene's file name goes in the header, so no local path is recorded.

Replay a recording and print each frame's recorded time next to the time elapsed since replay started:

```sh
cargo run -p cc-sim --example replay_recording -- crates/cc-sim/recordings/walk-2hz.ccrec.jsonl --real-time
```

With `--real-time` the eight frames appear half a second apart, and the elapsed times track the recorded ones. Without it they all appear at once. A damaged recording prints the error with its line number and exits with status 1.

### Recordings in the repository

`crates/cc-sim/recordings/walk-2hz.ccrec.jsonl` is a synthetic sample of eight frames and a footer, made with the command above. Committed recordings must come from the simulator, contain no personal data and stay small. Real captures belong under the ignored `/data/` directory and must never be committed. A converted public dataset needs an entry in `docs/DATA_PROVENANCE.md` first.

## Model limits

The attenuation and reflection weights are synthetic. Reflected amplitude decays with total path length as 1/(1 + d1 + d2), while a simple bistatic spreading model scales it approximately as 1/(d1 × d2) for leg lengths d1 and d2 in metres. Walls, furniture, antenna patterns, shared interference, hardware calibration and physical clock synchronisation are outside the model. The two receive chains are perfectly phase-coherent, with no mutual coupling, per-chain phase or gain offset, or null DC tone. Report results as simulator-verified.
