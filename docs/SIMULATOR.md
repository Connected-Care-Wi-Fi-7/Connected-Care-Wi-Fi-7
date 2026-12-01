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

For each tone, the simulator starts with a fixed complex baseline, adds one complex contribution per occupant, and adds noise to each component. Position and height change the angle of an occupant contribution, while height also changes its magnitude. The angle is scaled slightly differently for each tone. As an occupant moves, their contribution can reinforce or cancel part of the baseline or another occupant's contribution, changing the combined amplitude and phase.

The following expressions describe the model for tone index `k` and one sampled pose.

```text
s = k / 48
b(v) = v / (1 + abs(v))
baseline = (1 + 0.10 × s, 0.15 × s)
amplitude = 0.10 + 0.15 × b(height_m)
phase = 2π × (0.6 × b(x_m) + 0.4 × b(y_m) + 0.5 × b(height_m)) × (1 + 0.25 × s)
occupant contribution = (amplitude × cos(phase), amplitude × sin(phase))
```

The noise generator starts from `seed ^ captured_at_ns` for each frame, where `^` is bitwise XOR. SplitMix64 supplies a sample in `[-0.01, 0.01)` for each real and imaginary component. The same scene, frame rate, and seed repeat bit for bit in the same build. The tests compare complete streams for all four example scenes. Floating-point trigonometry can vary across platforms.

## Model limits

The weights are chosen to exercise downstream algorithms. The model omits physical path lengths, wall and furniture materials, antenna geometry, and device-specific radio impairments. The eight synthetic tones provide a compact test input for the CSI interface and its consumers.

Every tone uses the same weighted combination of the x and y coordinates. Distinct floor positions at the same height can therefore produce effectively identical CSI at the same timestamp and seed. For example, `(0.5, 0.0)` and `(0.0, 1.0)` metres give the same horizontal phase term in the model. This limits what the scenes can establish about localisation accuracy. Results measured with these scenes should be reported as simulator-verified.
