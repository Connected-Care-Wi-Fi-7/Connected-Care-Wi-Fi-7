# CSI signal processing

`cc-dsp` processes one Wi-Fi Channel State Information (CSI) capture at a time. It takes raw complex coefficients from `cc-core` and produces a `cc-core::ProcessedFrame` for downstream consumers. All processing runs locally.

## Pipeline API

```rust
pub fn create_session(layout: &CsiLayout, history_length: usize) -> SignalSession;

pub fn process_frame(
    frame: CsiFrame,
    session: &mut SignalSession,
) -> Result<ProcessedFrame, &'static str>;
```

- `create_session` borrows and copies the layout. It returns an owned session containing the filter settings, per-tone background estimates, and bounded snapshot queues. `SignalSession::new` is equivalent. Use `session.layout()` to borrow the session's fixed layout as `&CsiLayout`.
- `process_frame` **consumes** the `CsiFrame` by value. It borrows the session mutably to update histories and background estimates. Submit frames in capture order, reuse the session for a single CSI stream, and create a fresh session if the stream or layout changes.
- On success, the function returns an **owned** `ProcessedFrame`. Its tensor does not borrow from the input or session. You can send it downstream and immediately reuse the session. A frame whose tensor does not match the session layout returns an error.

The pipeline converts complex samples to amplitude and phase, unwraps phase across tones and captures, subtracts a fitted linear phase offset, applies Hampel filtering and Haar denoising, then subtracts the running amplitude background. A CSI coefficient with a non-finite real or imaginary component is treated as missing before conversion.

### `process_and_plot_frame`

Enable the `history-heatmap` Cargo feature to use this configurable pipeline entry point.

```rust
pub fn process_and_plot_frame(
    frame: CsiFrame,
    session: &mut SignalSession,
    tx: usize,
    rx: usize,
    output_dir: &Path,
) -> Result<ProcessedFrame, ProcessAndPlotError>;
```

Each call consumes one `CsiFrame` and returns an owned `ProcessedFrame` on success. Set the zero-based TX/RX indices and destination with `tx`, `rx`, and `output_dir`. Set a nonzero history length when creating the session to control how many captures the plots can show. The caller controls how often to export by choosing which frames use this function.

Each export writes seven PNGs for the selected link, covering input CSI, subcarrier unwrapping, temporal unwrapping, phase residuals, Hampel filtering, wavelet denoising, and background subtraction. Each PNG shows amplitude and phase against capture time and OFDM subcarrier index. The input phase uses a fixed −π to +π colour scale.

Once all seven plots render, the function creates `output_dir` as needed and overwrites PNG files with matching names. Other files and directories stay in place. For example, TX 0 / RX 1 exported to `imgs/` produces files from `imgs/01-input-tx0-rx1.png` through `imgs/07-background-tx0-rx1.png`, so plots for multiple links can share one directory. Keep plots derived from real captures local.

If processing fails, the function returns `ProcessAndPlotError::Processing`. If exporting fails after processing, `ProcessAndPlotError::Plotting` still contains the owned processed frame. Use that frame downstream and continue with the next capture.

### Plot at a configurable interval

Choose a positive `plot_interval`. Starting the counter at zero plots the first frame and then every `plot_interval` frames.

```text
session = create_session(source.layout, history_length)
frames_processed = 0
plot_interval = 100

loop:
    csi_frame = read next CSI frame from source
    if source has ended:
        break

    if frames_processed % plot_interval == 0:
        result = process_and_plot_frame(csi_frame, session, tx, rx, "imgs")
    else:
        result = process_frame(csi_frame, session)

    if result is a processing error:
        report error and stop
    if result is a plotting error:
        report export error
        processed_frame = frame carried by the error
    else:
        processed_frame = frame returned by result

    send processed_frame to the next stage
    frames_processed += 1
```

To regenerate the seven synthetic stage PNGs in an `imgs/` directory:

```sh
CC_DSP_HEATMAP_OUTPUT_DIR="$PWD/imgs" cargo test -p cc-dsp --features history-heatmap writes_heatmaps_for_every_dsp_stage
```

## Output fields

| Field | Meaning |
| --- | --- |
| `captured_at_ns` | The original capture timestamp in nanoseconds since session start. |
| `signals` | Owned tensor in `[TX, RX, subcarrier]` order, with subcarrier varying fastest. A position with unavailable amplitude is `None`. |
| `ProcessedSample::amplitude` | Denoised linear amplitude before background subtraction. |
| `ProcessedSample::dynamic_amplitude` | Signed amplitude residual against the previous running background estimate, in the same linear units. |
| `ProcessedSample::phase_rad` | Corrected, unwrapped and denoised phase, in radians. A missing or non-finite phase is `None`. |
| `ProcessedSample::variance` | Reserved for the per-subcarrier motion feature. Currently `None`. |
| `motion_energy` | Reserved for the aggregate motion feature. Currently `None`. |

Read a tensor position with `output.signals.get(&layout, tx, rx, tone_offset)`. Here `tone_offset` is the zero-based position in `layout.subcarrier_indices`. For example, if the indices are `[-3, 2]`, offset `1` selects tone `2`.

## Stage and history API

| Export | Use |
| --- | --- |
| `SignalFrame::from_csi_frame`, `SignalFrame::validate_for` | Convert borrowed raw CSI to an owned amplitude/phase frame, or check a signal frame's shape against a layout. |
| `unwrap_over_subcarriers`, `unwrap_over_frames`, `remove_linear_offset`, `hampel_filter`, `wavelet_denoise` | Modify a `&mut SignalFrame` in place using a shared `&SignalSession`. Call `process_frame` to handle stage order and the timing of snapshot writes. |
| `remove_background` | Modifies a `&mut SignalFrame` in place and updates the running estimate in a `&mut SignalSession`. |
| `HampelConfig`, `WaveletConfig`, `Background` | Configure the trailing windows, denoising thresholds, and background adaptation weight through the session. |
| `FrameBuffer` | Bounded stage queue. `read_frames()` borrows the snapshots oldest first. `read_back()` borrows the newest snapshot if one is available. `push_copy()` records a copy. |
| `ProcessedFrameExt::from_signal_frame` | Builds an owned `ProcessedFrame` from a borrowed residual frame and borrowed denoised amplitudes. Import the trait to call the method on `cc_core::ProcessedFrame`. |

The history length applies to each queue. Four prior frames are enough for the full default five-frame Hampel window, and three prior frames are enough for the default two-level Haar window. For a real capture, choose a larger history if you want to see more time in the plot. A zero-length history disables snapshot storage and the stages that need previous snapshots.

Use `WaveletConfig::new(levels)` to set the Haar level and `levels()` to read it. The constructor accepts zero through two levels and starts both thresholds at 0.1. Zero disables denoising. Higher levels are rejected because soft-thresholded reconstruction can produce negative amplitudes from non-negative inputs.

## Pending work

- Need to decide motion features which need calculating, update ProcessedFrame accordingly, and then calculate the features as the last stage of the pipeline.
