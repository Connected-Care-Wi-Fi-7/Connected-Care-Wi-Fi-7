# CSI signal processing with `cc-dsp`

[Architecture](DSP_ARCHITECTURE.md) · [Testing and propositions](DSP_TESTING.md) · [Public exports](../../crates/cc-dsp/src/lib.rs)

Use one `Pipeline` per Wi-Fi Channel State Information (CSI) stream. It processes captures locally, in order, and retains the history needed to distinguish signal changes from the room’s background.

## Commands

Run these from the workspace root.

| Task | Command |
| --- | --- |
| Run the walking demo | `cargo run -p cc-dsp --example demo` |
| Run the full DSP suite | `cargo test -p cc-dsp` |
| Run the generated cases only | `cargo test -p cc-dsp generated_pipelines_satisfy_propositions` |
| List tests | `cargo test -p cc-dsp -- --list` |
| Build the crate | `cargo build -p cc-dsp` |
| Build and open the API reference | `cargo doc -p cc-dsp --no-deps --open` |
| Check workspace formatting | `cargo fmt --all -- --check` |
| Lint all targets | `cargo clippy --workspace --all-targets -- -D warnings` |
| Run all workspace tests | `cargo test --workspace` |

## Input · `CsiFrame`

The [shared contracts](../../crates/cc-core/src/lib.rs) use the session’s `CsiLayout`. Each tensor stores one optional value per transmit stream, receive chain and subcarrier, with subcarrier varying fastest. Missing or non-finite complex measurements become missing samples.

```rust
/// CSI measurements from one capture instant in the active session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsiFrame {
    /// Nanoseconds since the session time origin, preserved during replay.
    pub captured_at_ns: u64,
    /// Complex measurements interpreted using the active session layout.
    pub csi: CsiTensor<ComplexCsi>,
}

/// One complex CSI coefficient in the session's amplitude convention.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComplexCsi {
    /// Real component.
    pub real: f64,
    /// Imaginary component.
    pub imaginary: f64,
}

/// Tensor axes ordered transmit stream, receive chain, then subcarrier.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsiLayout {
    /// Number of transmit streams with stable indices during the session.
    pub tx_count: usize,
    /// Number of receive chains with stable indices during the session.
    pub rx_count: usize,
    /// Actual OFDM tone indices in increasing frequency order; gaps are allowed.
    pub subcarrier_indices: Vec<i32>,
}
```

## Output · `ProcessedFrame`

`finish()` returns an owned frame with the original timestamp. Use `output.signals.get(&layout, tx, rx, tone_offset)` to read a sample. The last index is a position in `layout.subcarrier_indices`.

```rust
/// DSP output for one capture, using the active session layout.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessedFrame {
    /// Capture time in nanoseconds since the session origin, not processing time.
    pub captured_at_ns: u64,
    /// Processed CSI samples provided to the fall classifier.
    ///
    /// Unavailable samples are `None`. The initial ellipse-and-ray mapper
    /// uses `reflections` and the configured antenna positions.
    pub signals: CsiTensor<ProcessedSample>,
    /// Aggregate motion feature, if available; formula and units need agreement.
    pub motion_energy: Option<f64>,
    /// Usable reflections at this capture. An empty list does not establish an empty room.
    #[serde(default)]
    pub reflections: Vec<ReflectionObservation>,
}

/// Processed signal and feature values at one tensor position.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessedSample {
    /// Denoised linear amplitude before background subtraction.
    pub amplitude: f64,
    /// Corrected, unwrapped phase in radians, if available.
    pub phase_rad: Option<f64>,
    /// Signed amplitude residual after background subtraction.
    pub dynamic_amplitude: f64,
    /// Temporal variance; definition, units and window require agreement.
    pub variance: Option<f64>,
}

/// Path length and bearing of the same reflection at the enclosing frame's capture time.
///
/// DSP supplies valid observations. Mapping checks the channel indices against
/// the active layout before looking up antenna positions.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ReflectionObservation {
    /// Zero-based transmit stream index in the active CSI layout.
    pub tx: usize,
    /// Ordered pair of distinct receive chain indices in the active CSI layout.
    ///
    /// With one configured pair, DSP uses the phase difference between the two
    /// receive chains to estimate bearing. Mapping uses `rxs[0]` as the
    /// receiver focus of the ellipse and the origin of the bearing ray.
    pub rxs: [usize; 2],
    /// Finite, positive total path length in metres from the transmitter via
    /// the reflector to the reference antenna.
    pub path_length_m: f64,
    /// Finite horizontal bearing from reference receiver to reflector in floor-plan radians.
    /// Zero points along +x and positive rotation is towards +y.
    pub bearing_rad: f64,
}

/// Contiguous tensor values ordered [tx, rx, subcarrier], subcarrier fastest.
///
/// `None` marks an unavailable value. Deserialized tensors must be checked
/// against their session layout with `validate_for` before use.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsiTensor<T> {
    values: Vec<Option<T>>,
}
```

`amplitude` is the denoised value and `dynamic_amplitude` is the signed difference from the previous background. The first observation gives zero difference. This pipeline leaves variance and motion energy unset and returns an empty reflection list.

## Public API

| Method | Behaviour |
| --- | --- |
| `Pipeline::new(layout: &CsiLayout, config: SessionConfig) -> Result<Self, PipelineError>` | Validate settings and start a session. Create another pipeline if the layout changes. |
| `start_frame(&mut self, capture: CsiFrame) -> Result<(), PipelineError>` | Discard any unfinished capture and convert the new one. |
| `next_stage(&mut self) -> Result<Option<(Stage, &SignalFrame)>, PipelineError>` | Run one stage. Inspect its borrowed snapshot before advancing. Returns `None` when idle or complete. |
| `finish(&mut self) -> Result<ProcessedFrame, PipelineError>` | Validate the output and commit the six stages and input together. |
| `heatmap(&self, stage: Option<Stage>, tx: usize, rx: usize) -> Result<Vec<u8>, HeatmapError>` | Rows use zero-based subcarrier positions within the selected TX/RX link. Grey marks missing samples. Use `None` for input or `Some(stage)` for stage history. |
| `SignalFrame::captured_at_ns(&self) -> u64` | Capture time in nanoseconds. |
| `SignalFrame::amplitudes(&self) -> &[Option<f64>]` | Linear amplitudes, or signed residuals after background subtraction. |
| `SignalFrame::phases(&self) -> &[Option<f64>]` | Phase in radians at each tensor position. |

`SessionConfig::default()` supplies the following settings. Override individual fields at construction.

| Field | Type | Default | Valid values |
| --- | --- | --- | --- |
| `history_length` | `usize` | 16 | Captures per stage. Zero disables history and plots. |
| `hampel_window` | `usize` | 5 | At least three frames including the current frame. |
| `hampel_threshold` | `f64` | 3.0 | Finite, non-negative cutoff in scaled median absolute deviations. |
| `wavelet_levels` | `u32` | 2 | 0, 1 or 2. Zero disables denoising. |
| `amplitude_threshold` | `f64` | 0.1 | Finite, non-negative linear amplitude threshold. |
| `phase_threshold` | `f64` | 0.1 | Finite, non-negative threshold in radians. |
| `background_rate` | `f64` | 0.1 | From 0 (keep the first estimate) to 1 (use the latest sample). |

| Enum | Variants and handling |
| --- | --- |
| `Stage` | In order, `SubcarrierUnwrap`, `TemporalUnwrap`, `PhaseResiduals`, `Hampel`, `Wavelet`, `Background`. |
| `PipelineError` | `Session` covers invalid settings or state. Correct rejected settings before retrying construction. For `Frame`, `Output` or an early or repeated finish (`Incomplete`), resume with the next valid capture. |
| `HeatmapError` | `InvalidInput`, `Frame`, `Font`, `Draw`, `Encode`. Check the link and ensure history is nonempty with increasing timestamps. Plot failures leave the completed output intact. |

## Walking demo

[demo.rs](../../crates/cc-dsp/examples/demo.rs) replays a four-second walk at 20 frames per second. It records the stage order during the first capture. Every 20 frames it saves seven amplitude and phase heatmaps for the same captures, from raw input through background subtraction.

Change `SECONDS_PER_GRAPH` to adjust the interval. The default run writes 28 PNGs in four folders under `target/cc-dsp-demo/`. For frames 1–20, open `through-frame-20/` and compare `00-Input.png` through `06-Background.png` in order. Check each colour scale when comparing values across stages.

```rust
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
```
