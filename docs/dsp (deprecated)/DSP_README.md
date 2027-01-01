# CSI signal processing with `cc-dsp`

[Architecture](DSP_ARCHITECTURE.md) · [Testing and propositions](DSP_TESTING.md) · [Public exports](../../crates/cc-dsp/src/lib.rs)

Use one `Pipeline` per Wi-Fi Channel State Information (CSI) stream. It processes captures locally, in order, and retains the history needed to distinguish signal changes from the room’s background.

## Commands

Run these from the workspace root.

| Task | Command |
| --- | --- |
| Run the walking demo | `cargo run -p cc-dsp --features heatmaps --example demo` |
| Run the full DSP suite | `cargo test -p cc-dsp --features heatmaps` |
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
    /// Mean squared residual across available samples.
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
    /// Temporal population variance of available residuals.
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
    /// Finite horizontal bearing from RX antenna 0 to reflector in floor-plan radians.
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

`amplitude` is the denoised value and `dynamic_amplitude` is the signed difference from the previous background. The first observation gives zero difference.

## Processed features

Both features use squared linear amplitude units under the source's amplitude convention. They are sensitive to gain changes.

- `motion_energy` is the mean squared signed residual across all available TX/RX/tone positions in this capture. An all-missing capture returns `None`.
- Each `variance` is the population variance of that position's residuals over the current capture and up to `history_length` preceding committed captures (17 total by default). Missing readings are skipped. Fewer than two usable values give `None`. An unavailable current sample leaves the whole position absent. Non-finite feature results are omitted.
- `reflections` is empty by default. For a calibrated pair, see [geometry, Doppler, units and limitations](DSP_ASSUMPTIONS.md). With antennas configured, a history length below 2 is rejected. Lengths 2–15 support only the short fit. At 16 or above the Doppler fallback becomes available once 16 past captures are present. Rejected captures never enter either history.

Run `cargo test -p cc-dsp --test feature_extraction walking_has -- --nocapture` for the motion comparison. With the 2 × 2 antenna setup at 20 Hz for four seconds, mean energy was 0.00001116 in the empty room and 0.00025940 while walking (simulator-verified).

## Public API

| Method | Behaviour |
| --- | --- |
| `Pipeline::new(layout: &CsiLayout, config: SessionConfig) -> Result<Self, PipelineError>` | Validate settings and start a session. Create another pipeline if the layout changes. |
| `Pipeline::with_antennas(session, config, antennas)` | Use TX antenna 0 and RX antennas 0 and 1 for reflections. Invalid settings return `PipelineError::InvalidAntennas`. |
| `process(capture)` | Run start, all stages and finish for one capture. |
| `start_frame(&mut self, capture: CsiFrame) -> Result<(), PipelineError>` | Discard any unfinished capture and convert the new one. |
| `next_stage(&mut self) -> Result<Option<(Stage, &SignalFrame)>, PipelineError>` | Run one stage. Inspect its borrowed snapshot before advancing. Returns `None` when idle or complete. |
| `finish(&mut self) -> Result<ProcessedFrame, PipelineError>` | Validate the output and commit the six stages and input together. |
| `heatmap(&self, stage: Option<Stage>, tx: usize, rx: usize) -> Result<Vec<u8>, HeatmapError>` | Requires the `heatmaps` feature. Rows use zero-based subcarrier positions within the selected TX/RX link. Grey marks missing samples. Use `None` for input or `Some(stage)` for stage history. |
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
| `HeatmapError` (feature `heatmaps`) | `InvalidInput`, `Frame`, `Font`, `Draw`, `Encode`. Check the link and ensure history is nonempty with increasing timestamps. Plot failures leave the completed output intact. |

Settings are fixed at construction. To change them, build a replacement pipeline
and swap it in only after construction succeeds. If validation fails, keep using
the original pipeline with its history and background intact. At first startup,
correct the rejected settings or explicitly retry with `SessionConfig::default()`.
A successful replacement starts with empty histories.

## Walking demo

PNG rendering is optional. The default build excludes `plotters`, `image` and
`epaint_default_fonts`. Enable `heatmaps` for the demo, plotting API and PNG tests.

[demo.rs](../../crates/cc-dsp/examples/demo.rs) replays a four-second walk with one transmitter and one receiver, each with two antennas spaced 2 cm apart at 200 frames per second. The first pass records the order of the stages for the heatmaps.

| Snapshot | Features in `ProcessedFrame` |
| --- | --- |
| Raw input and earlier input frames | Path length and bearing of one moving reflection |
| Wavelet | Amplitude before background subtraction |
| Background | Dynamic amplitude, corrected phase and whole-frame motion energy |
| Background and earlier background frames | Variance for each subcarrier |

The demo prints the first frame, the first usable reflection and the last frame in each graph. The first sample seeds the background. Variance needs a previous sample and the reflection needs at least three captures.

Change `SECONDS_PER_GRAPH` to adjust the interval. The default run saves seven heatmaps each second, giving 28 PNGs in four folders under `target/cc-dsp-demo/`. For frames 1–200, open `through-frame-200/` and compare `00-Input.png` through `06-Background.png` in order.

The demo polls `SimulatedSource` for each of the four antenna paths. Each poll supplies its own timestamp. The demo checks that they agree and groups the samples into one 2 × 2 frame. Polling stops at the end of the scene, just before 4 seconds. The [feature tests](../../crates/cc-dsp/tests/feature_extraction.rs) sample specific times directly so they can also check the endpoint and deliberately late frames. The two setups use different noise seeds.
