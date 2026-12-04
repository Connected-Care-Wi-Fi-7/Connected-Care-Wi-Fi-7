# Fall classifier interface

This document is for the developer of the fall-detection model (FR-03, edge-based fall detection classifier). It describes how a model plugs into the Connected Care pipeline. The team builds the seam and a stub; the model itself is developed outside the team.

> **The current classifier is temporary.** `crates/cc-fall` holds a stub threshold classifier that must be replaced by Mariha's fall-classification model. The stub exists only so the walking skeleton can raise a fall alert before the model is ready.

## Where the classifier sits

```text
CsiSource -> DSP -> mapping/tracking -> FallClassifier -> alert rules -> AlertSink
 CsiFrame    ProcessedFrame   Track[]       FallEvent[]       Alert
```

The pipeline calls the classifier once per processed frame, after mapping and tracking. All types are defined in `cc-core` (`crates/cc-core/src/lib.rs`).

## The trait

```rust
pub trait FallClassifier: Send {
    fn classify(
        &mut self,
        frame: &ProcessedFrame,
        tracks: &[Track],
    ) -> Result<Vec<FallEvent>, FallClassifierError>;
}
```

### Inputs

| Input | Contents | Units |
| --- | --- | --- |
| `frame.captured_at_ns` | Capture time of the frame | Nanoseconds since the session's first capture |
| `frame.signals` | Processed CSI, indexed by transmit stream, receive chain and subcarrier; missing values are `None` | Defined by the DSP stage |
| `frame.motion_energy` | Aggregate motion feature, if available | Not yet agreed |
| `tracks[i].id` | Temporary track number, not a person's identity | |
| `tracks[i].position` | Centroid `x`, `y` and optional height `z` | Metres, room frame (ADR 0002) |
| `tracks[i].timestamp` | Time the estimate is valid for | Nanoseconds, same timeline |

### Output

Return one `FallEvent { timestamp, track_id }` per detected fall, or an empty vector. `timestamp` uses the session timeline; `track_id` is `None` if the fall cannot be tied to a track. Report each fall once; the alert rules do not deduplicate. Return `FallClassifierError::ClassificationFailed` for a failure; the pipeline stops on a stage error, so use it only for faults, not uncertain input.

### State

The classifier is called in time order and may keep a rolling window (`&mut self`). Track IDs can appear and disappear; forget old ones so memory stays bounded.

## Rates and latency

| Item | Value |
| --- | --- |
| Call rate | Once per frame; the fake source runs at 100 Hz, real capture rates are not yet measured |
| End-to-end budget | Fall to alert dispatch in 250 ms or less (SPECIFICATION acceptance targets) |
| Classifier share | Keep `classify` well under 10 ms per call so the other stages fit in the budget |
| Accuracy target | At least 90% sensitivity with at most 5% false positives in controlled trials |

The pipeline measures per-stage latency; see `docs/PIPELINE.md`.

## Plugging in a model

1. Create a crate `crates/cc-fall-<model>` (or a module in `cc-fall` behind a cargo feature that is off by default). Take `version`, `edition`, `rust-version` and `publish` from the workspace and add `#![forbid(unsafe_code)]`.
2. Depend only on `cc-core` and implement `FallClassifier`. Load model weights from a local file path; no network access, no dynamic library loading.
3. Add a selection variant in `cc-core` (`FallClassifierSelection`) and its config key. This is a `cc-core` change, so the Platform & Integration lead reviews it.
4. Add a match arm in `crates/cc-pipeline/src/factory.rs` that builds the classifier.
5. Add tests that run without hardware or network, for example against the simulator's `fall.toml` and `sit.toml` scenes.
6. Once the model is accepted, delete the stub and its `threshold` selection.

If the model needs input the trait does not provide (for example raw CSI windows), raise it with the Platform & Integration lead; changing the trait needs an ADR.

## The stub

`ThresholdFallClassifier` in `crates/cc-fall` reports a fall when a track's height drops by at least `min_drop_m` within `window_ms`, then ignores that track for `cooldown_ms`. It ignores the CSI and any track without a height. Select it and tune it in the plug-in config:

```toml
fall_classifier = "threshold"

[threshold_fall]   # every key is optional; these are the defaults
min_drop_m = 0.8
window_ms = 500
cooldown_ms = 2000
```

With the defaults it flags the simulator's `fall.toml` (1.5 m in 250 ms) and ignores `sit.toml` (0.75 m in 1 s). This is simulator-verified only. The fake mapping stage reports no heights, so the stub raises no falls until mapping supplies them.
