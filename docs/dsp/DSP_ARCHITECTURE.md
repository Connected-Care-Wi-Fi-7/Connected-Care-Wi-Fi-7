# DSP crate architecture

[Usage and API](DSP_README.md) · [Testing and propositions](DSP_TESTING.md)

[`cc-dsp`](../../crates/cc-dsp/src/) is a synchronous, local signal processor. The caller supplies one stream of Wi-Fi Channel State Information (CSI) in capture order. Each `Pipeline` owns a private `SignalSession` with a fixed radio layout, validated settings, bounded histories and one background estimate per signal position.

## Data flow

```text
cc_core::CsiFrame
    │ start_frame() converts complex samples to amplitude and phase
    ▼
SignalFrame ──► six calls to next_stage() ──► (Stage, &SignalFrame) per step
    │
    │ finish() validates the output and commits the capture
    ├──► cc_core::ProcessedFrame
    └──► SignalSession ──► heatmap() ──► PNG bytes
```

Each signal position identifies a transmit stream, receive chain and subcarrier. The subcarrier varies fastest. A missing or non-finite complex coefficient leaves a gap in both channels.

## Crate layout

| File under `crates/cc-dsp/` | Responsibility |
| --- | --- |
| `src/lib.rs` | Exposes the public types and includes the private-state tests in test builds. |
| `src/feature_extraction.rs` | Measure motion from amplitude residuals and path length and bearing from raw CSI. See [assumptions](DSP_ASSUMPTIONS.md). |
| `src/pipeline.rs` | Controls stage order, pending snapshots, output and plot selection. |
| `src/signal_session.rs` | Validates configuration, owns the layout and commits all histories together. |
| `src/frame_buffer.rs` | Stores snapshots oldest first and evicts the oldest when full. |
| `src/signal_frame.rs` | Converts raw CSI and lends read-only amplitude and phase slices. |
| `src/processed_frame.rs` | Combines denoised amplitudes, signed residuals and phases into an owned output. |
| `src/graphs.rs` | Optional `heatmaps` feature. Renders committed amplitude and phase history for one transmitter and receiver pair. |
| `examples/demo.rs` | Drives the public API with a simulated walk and plots input and all six stages at each interval. |
| `tests/feature_extraction.rs` | Compare measurements with simulated CSI and scripted ground truth. |
| `tests/pipeline.rs`, `tests/support/` | Generate repeatable inputs, run streams and check stage results. |

## Six stages in order

| Stage | Source module | Operation |
| --- | --- | --- |
| 1. `SubcarrierUnwrap` | `phase_unwrapper.rs` | Correct phase jumps larger than π across available tones on each link. |
| 2. `TemporalUnwrap` | `phase_unwrapper.rs` | Align shared tones with the previous capture. Keep links with no shared tones unchanged. |
| 3. `PhaseResiduals` | `phase_residuals.rs` | Fit and subtract a straight line using signed tone indices when at least two phases are available. |
| 4. `Hampel` | `hampel_filter.rs` | Replace outliers with the trailing median independently for amplitude and phase. Require three usable values. |
| 5. `Wavelet` | `wavelet_denoiser.rs` | Once the window fills, reduce noise by soft-thresholding Haar coefficients and reconstructing the latest sample. |
| 6. `Background` | `background_remover.rs` | Subtract the previous estimate and prepare its update. The first observation seeds the estimate with zero residual. |

## What persists between captures

Stages read committed history. The input and six stage outputs remain pending until `finish()` succeeds. The caller can inspect each borrowed snapshot before advancing. The final output keeps both the stage 5 amplitude and the stage 6 signed residual.

Each of the seven queues holds up to `history_length` captures. Zero capacity disables storage while background adaptation continues. With `heatmaps` enabled, a plot reads only completed captures and never advances the pipeline.

Starting another capture discards unfinished work. Early finish or failed validation leaves the last committed state intact. Reuse the pipeline for the next valid capture, or create a new one when the layout or settings change.
