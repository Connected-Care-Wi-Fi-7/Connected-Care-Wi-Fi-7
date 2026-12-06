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

`SimulatedSource` generates one frame on demand per successful poll until the scene ends. For frame index `n`, the capture timestamp is `floor(n × 1,000,000,000 / rate_hz)` nanoseconds. The rate must be a whole number between 1 and 1,000,000,000 Hz, inclusive. At 30 Hz, example timestamps are `0`, `33_333_333`, `66_666_666`, and `100_000_000`. Only timestamps strictly before the scene endpoint produce frames. Polls at and after the end return `EndOfStream`. The rate specifies simulation time, and callers can poll without waiting between frames.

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

Coordinates are finite metres from the designated floor corner, with x and y along the floor edges and z upwards. Add one receiver table per link, with a unique non-empty string ID. Both switches default to true. The single-source constructor uses the example geometry. Existing scenes use the v2 model when replayed.

Each ID maps to an independently polled source sharing the scene and frame schedule. Enabled noise uses SplitMix64 and adds samples in [-0.01, 0.01) to each component. Configured links mix the run seed with the SplitMix64 finalizer before XOR with the receiver ID’s FNV-1a hash. Each frame mixes the resulting seed again before XOR with its timestamp. Each radio therefore has a repeatable receiver-specific noise sequence. Moving a radio or reordering the layout preserves its noise sequence. Renaming a receiver changes its noise seed. Disable noise for seed-independent geometric comparisons. Replay is bitwise reproducible within the same build.

## Model limits

The attenuation and reflection weights are synthetic. Reflected amplitude decays with total path length as 1/(1 + d1 + d2), while a simple bistatic spreading model scales it approximately as 1/(d1 × d2) for leg lengths d1 and d2 in metres. Walls, furniture, antenna patterns, shared interference, hardware calibration and physical clock synchronisation are outside the model. Equal path lengths can produce identical phases. Report results as simulator-verified.
