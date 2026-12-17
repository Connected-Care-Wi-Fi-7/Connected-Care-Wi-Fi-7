# End-to-end demo

The demo runs every merged stage on simulated CSI, with no hardware and no network:

```text
cc-sim (two-antenna layout, 200 Hz) --> cc-dsp --> cc-mapping PlanarMapper --> cc-fall threshold
    --> cc-alerts rules --> log file and retrying dashboard sink --> viewer
```

All results here are **simulator-verified**. None are hardware-verified.

## Run it

```sh
cargo run -p cc-viewer -- --pipeline config/demo.example.toml
```

The config runs the 18-second walk in `config/space.example.toml` with the two-antenna layout in `crates/cc-sim/layouts/demo-two-antenna.toml` and the zones in `config/alerts.example.toml`. Log paths are relative to the config file. `config/demo.example.toml` sets `../logs/`, so the demo writes alerts to the repository's `logs/alerts.jsonl`, and alerts the dashboard did not confirm after the retries go to `logs/undelivered.jsonl`. A `[real_stages]` table without `alert_log` or `undelivered_log` writes to `logs/` next to its config file. Example scenes chosen from **View → Scenario** write to `logs/` under the directory the viewer was started from. The `logs/` directory is git-ignored.

Without the viewer, `cargo run -p cc-pipeline -- config/demo.example.toml` runs the same stages unpaced and prints the alerts, the latency table and the mean and 95th-percentile position error. The position error is the floor distance to the nearest scripted occupant, which flatters it when two occupants are present. On the development machine, that run gave a mean position error of 0.025 m (p95 0.043 m) over the 2,038 of 3,600 frames with an estimate, and a mean end-to-end time of 4.5 ms per frame (p95 7.5 ms). Both are simulator-verified.

## What each scene shows

Use **View → Scenario** in the viewer. The example scenes run through the real stages by default. Untick **Estimate positions** in the same menu to replay their scripted positions instead; the running example restarts in the new mode.

| Scene | What to look for |
| --- | --- |
| Walk, Long walk | Find **Router** at (0, 0) m and **rx1** at (3, 0) m on the lower wall. The reflection ray starts at **rx1**. Compare the estimate with the scripted ring and the position error in Current information. Long walk raised two zone-entry cards in the headless run. |
| Fall | A possible-fall card in the alert rail, once. The card comes from the scripted height, not from CSI (see limits). |
| Sit down | The estimate stops while the occupant is still (see limits). |
| Two occupants | One estimate only (see limits). |

In **Engineering** mode, telemetry adds the latest and mean time of each stage, the motion energy, and the latest reflection's path length and bearing.

## Panels and their sources

| Panel or layer | Crate | Issue | Area lead |
| --- | --- | --- | --- |
| Simulated CSI, two-antenna layout | `cc-sim` | #69, #85 | Daniel Harrington |
| Reflection ray, motion energy, path length and bearing | `cc-dsp` | #18, #83 | Ben Dalton |
| Estimated track, position error | `cc-mapping` (`PlanarMapper`) | #100 | Daniel Wheeler |
| Possible-fall card (from the scripted height, not CSI) | `cc-fall` threshold classifier | #74 | Matej Pechoucek |
| Zones, zone-entry and fall alerts, alert log, retries | `cc-alerts` | #28, #42 | Magizh Umashankar |
| Stage latency, wiring | `cc-pipeline` | #104 | Matej Pechoucek |
| Plan, rail and panels | `apps/viewer` | #79, #80 | Magizh Umashankar |

## Known limits

- **One reflection per frame.** `cc-dsp` reports at most one reflection, so the mapper gives at most one estimate, even with two occupants.
- **Doppler blind spot.** Even a moving person can disappear from the estimate when the total distance from the router to the person and back to the receiver barely changes. Watch the first horizontal crossing in Long walk. The two legs of the path change in opposite directions and `cc-dsp` can lose the reflection. A person standing or sitting still also gives no usable Doppler shift.
- **Last known position.** During a gap the plan holds the last estimate in place for up to 2.1 seconds, faded and labelled “no reflection”. The ray and position error disappear immediately. A new estimate replaces the marker as soon as it arrives. Only the display holds the point. The fall classifier and alert rules still receive the current frame's tracks, which can be empty.
- **Scripted height.** The planar mapper estimates floor position only. The estimate's height is half the nearest scripted occupant's body height, the same height scripted replay gives, so the threshold fall classifier sees the scripted drop. Fall alerts in the demo therefore come from the scripted height, not from CSI, and the demo does not show FR-03 (fall detection classifier) end to end. Current information says "height: scripted". At half height `fall.toml` drops 0.75 m, and the real stages only see about the last 0.5 m because the reflection appears partway through the fall, so the demo configs set `min_drop_m = 0.35` under `[threshold_fall]`. Sitting down in `sit.toml` drops less than 0.2 m in any 500 ms window and raises no fall.
- **Warm-up.** The first frames have no estimate while the DSP fills its window.
- **Retries hold the alerts stage.** With the alert panel collapsed, each alert is retried (3 attempts, 50 ms apart in `config/alerts.example.toml`) before it goes to the undelivered log, so that frame's end-to-end time grows by about 100 ms. A slow window can add the 100 ms confirmation timeout to each attempt.
- **200 Hz capture.** At 30 Hz the phase wraps between captures and almost no reflections are found, so the demo captures at 200 Hz. The viewer shows one frame per 1/30 s of capture time; the others are processed but not drawn. The viewer's diagnostics and stage latency update only on drawn frames, so gaps look longer and the latency mean is sampled.
