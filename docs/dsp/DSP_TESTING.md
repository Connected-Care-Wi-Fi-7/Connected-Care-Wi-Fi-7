# Testing the DSP pipeline

[Usage and API](DSP_README.md) · [Architecture](DSP_ARCHITECTURE.md)

Run the full suite from the workspace root.

```sh
cargo test -p cc-dsp --features heatmaps
```

Run `cargo test -p cc-dsp` to exercise the default build without the two PNG tests.

## QuickCheck-style testing

A proposition is a rule that should hold across many inputs. The [runner](../../crates/cc-dsp/tests/support/generated.rs) checks **10 streams × 100 captures × 6 stages = 6,000 stage results**. Each stream reuses its own session. Settings vary across streams to exercise history limits, disabled filters and background adaptation.

[The generator](../../crates/cc-dsp/tests/pipeline.rs) uses SplitMix64 with seeds 0–999. Each capture has 10 TX channels × 10 RX channels × 30 tones. Roughly 2% of positions are missing and 2% have spikes before targeted cases add half turns, alternating noise, gaps and a fully missing capture.

The suite uses fixed cases without automatic shrinking. To reproduce a failure, run `cargo test -p cc-dsp generated_pipelines_satisfy_propositions`. Replay the stream from its first capture because earlier frames affect later results. The seed is `100 × stream + capture`, both zero-based.

## Global propositions

The runner checks raw CSI conversion, then verifies stage order and compares each result with its input. [Shared propositions](../../crates/cc-dsp/tests/support/propositions.rs) use a separate history of snapshots to check committed state.

| At every stage | Required result |
| --- | --- |
| `preserves_structure` | Timestamp unchanged and both channel lengths match the layout. |
| `preserves_missing` | Missing amplitudes and phases stay at exactly the same positions. |
| `preserves_finite_values` | Every available amplitude and phase is finite. |
| `preserves_committed_state` | Settings, estimates and all seven histories remain unchanged. The current timestamp follows the last retained capture. |

## Stage-specific propositions

[Phase checks](../../crates/cc-dsp/tests/support/phase.rs) apply separately to each TX and RX antenna combination. A tone is a subcarrier. A shared tone is available in both captures.

| Stage | Proposition | Required result |
| --- | --- | --- |
| Both unwrap stages and phase residuals | `preserves_amplitude` | Every amplitude stays unchanged. |
| Both unwrap stages | `preserves_phase_modulo_tau` | Each correction is a whole number of turns. |
| Subcarrier unwrap | `anchors_first_tone` | The first available phase stays fixed. |
| Subcarrier unwrap | `preserves_half_turn` | An exact ±π jump keeps its sign and size. |
| Subcarrier unwrap | `no_jump_more_than_pi_rad_between_neighbouring_subcarriers_on_same_frame` | Consecutive available phases differ by at most π, skipping gaps. |
| Temporal unwrap | `no_jump_more_than_pi_rad_between_same_subcarriers_on_neighbouring_frames` | Each shared tone stays within π of its previous unwrapped phase. |
| Temporal unwrap | `preserves_unanchored_links` | Without a shared tone, the link stays unchanged. |
| Temporal unwrap | `inherits_neighbour_shift` | Newly visible tones use the preceding shared correction. Leading tones use the first shared correction. |
| Phase residuals | `removes_offset` | Mean residual is approximately zero. |
| Phase residuals | `removes_slope` | Residuals have approximately zero covariance with signed tone indices. |
| Phase residuals | `removes_only_a_line` | The removed phases fall on one straight line across the link. |
| Phase residuals | `preserves_underdetermined_links` | Fewer than two usable tones leave the link unchanged. |

[Filter checks](../../crates/cc-dsp/tests/support/filters.rs) reconstruct the trailing window at each position. The Hampel limit is the configured threshold times 1.4826 times the median absolute deviation. Background checks use the estimate saved before processing.

| Stage | Proposition | Required result |
| --- | --- | --- |
| Hampel | `no_spike_more_than_threshold_mads_above_or_below_window_median` | With at least three values, the output lies within the limit of the median. |
| Hampel | `replaces_only_outliers` | Only values strictly beyond the limit become the median. |
| Hampel | `preserves_short_windows` | Fewer than three available samples leave the value unchanged. |
| Wavelet | `bypasses_inactive_channels` | A change requires a positive threshold, full window and available previous sample. |
| Wavelet | `preserves_constants` | A constant run ending at the current sample stays constant. |
| Wavelet | `reduces_known_noise` | Across 16 alternating samples around amplitude 1, noise power falls by at least 3 dB relative to Hampel output. Checked with two levels, amplitude threshold 0.1 and at least 15 retained frames. |
| Background | `preserves_phase` | Every phase stays unchanged. |
| Background | `seeds_first_observation` | The first available amplitude at a position produces zero residual. |
| Background | `subtracts_previous_background` | The residual equals denoised amplitude minus the previous estimate. |

## After the last stage

Repeated calls to `next_stage()` must return `None`. The runner then calls `finish()` once.

| Proposition | Required result |
| --- | --- |
| `adapts_once_on_commit` | The first sample seeds the estimate. Later samples add the adaptation rate times the residual once. Missing samples leave the estimate unchanged. |
| `preserves_output` | Timestamp, positions, missing samples, denoised amplitude, signed residual and phase match the snapshots. Variance requires prior readings and motion energy requires current data. Unconfigured pipelines emit no reflections. See the [paired simulator tests](DSP_ASSUMPTIONS.md#simulator-verified-results). |
| `matches_history` | Each queue has the expected capacity, length, timestamps and samples in order, including after eviction. |

Separate tests cover repeatability, non-finite input, invalid settings and shapes, interrupted captures, failed output, zero history and plots of committed captures.
