# cc-pipeline

`cc-pipeline` connects the pipeline stages on separate threads joined by bounded channels, records how long each stage and the whole trip take, and prints those figures on shutdown. It is headless: it does not depend on Bevy. The default runner uses fake stages. A simulator mode provides scripted occupancy for tests.

## Stages

```text
 source --> dsp --> mapping --> classifier --> alerts --> outputs
 CsiFrame   ProcessedFrame      MappingOutput  Frame, then that frame's alerts
            (ProcessedFrame,    + FallEvents
             MappingOutput)
```

Each stage runs on its own thread, named `cc-pipeline-<stage>`, and reads from a `std::sync::mpsc::sync_channel`. A full channel blocks the sender, so the pipeline applies backpressure and never drops a frame. Frames keep the order the source produced them in, and each carries a sequence number from 0.

The alerts stage applies the alert rules to the frame's tracks and fall events, so zone-entry rules can use track positions. It then publishes every alert to the sink, polls the auxiliary sensor once per frame and sends the frame to the output channel, followed by its alerts. A failed publish does not stop the pipeline: it is counted as `alerts failed` in the report, and the alert still goes to the output channel. `spawn_real_stages` retries failed alerts through `cc-alerts` (#42). The sensor is polled after publishing, and a failed poll is counted as `aux failed` without stopping the pipeline, so a faulty sensor cannot delay or block fall alerts. For both kinds of failure, the report also prints the most recent error message. Auxiliary readings are counted and then discarded.

## Stage seam

`cc-core` defines traits for the CSI source, the fall classifier, the auxiliary sensor and the alert sink. It has none for DSP, mapping or alert rules, and adding them would change the `cc-core` contracts. So `cc-pipeline` takes these three stages as boxed closures over `cc-core` types (`DspStage`, `MappingStage` and `AlertRules`). The future `cc-dsp`, `cc-mapping` and `cc-alerts` crates expose plain functions or structs, and `cc-pipeline` adapts them. No stage crate depends on `cc-pipeline`.

`build_stages` turns a plug-in config into stages. Each `*Selection` is matched exhaustively, so a new selection in `cc-core` fails to compile here until it is wired up.

## Latency figures

| Figure | What it measures |
| --- | --- |
| `source` | Time inside a `poll_frame` call that returned a frame |
| `dsp`, `mapping`, `classifier`, `alerts` | Time from taking an item off the input channel to finishing the work, before the send |
| `end-to-end` | From the source receiving a frame (the clock starts at ingestion) to the alerts stage finishing the sink publish, before the output send, so a slow viewer does not inflate it |
| `alert end-to-end` | `end-to-end`, recorded only for frames with at least one alert the sink accepted. Frames whose alerts all failed to publish are left out |

Count, minimum, maximum and mean are exact. Percentiles use nearest rank over the last 100,000 samples, so memory stays bounded on long runs.

`alert end-to-end` approximates the "End-to-End Alert Latency" acceptance criterion in `SPECIFICATION.md`. Figures from fake stages are fake-verified only. They are not hardware-verified and do not by themselves show that the 250 ms target is met.

## Running it

```text
cargo run -p cc-pipeline -- config/plugins.example.toml [--frames N]
```

With the default fakes, the source emits 300 frames at 100 Hz in real time, so a run ends by itself after about 3 s, with one possible-fall alert every 100 frames. The binary prints each alert, then the frame counts and the latency table. It does not handle Ctrl-C: an interrupted run prints no report.

### Scripted occupancy

```text
cargo run -p cc-pipeline -- config/ground-truth.example.toml [--frames N]
```

The optional `[ground_truth]` table selects simulated CSI and scripted occupancy together.
Set `scene` and `space` to local TOML paths relative to the pipeline config, and set
`frame_rate_hz` and `seed` for the simulator. The simulator takes over the source in
this mode; the other plug-in selections still apply. The run ends with the scene or
at the optional `--frames` limit. The ground-truth pipeline queues at most two
frames per channel and budgets 64 MiB for occupancy cells across queued and working
grids. It rejects a grid before starting if it exceeds its share of that budget or
the space configuration's own grid limit. Replay is unpaced. The latency table
measures processing during that replay and should not be interpreted as latency
at the configured real-time capture rate.

At each CSI capture timestamp, mapping samples the same scene. Each occupant marks
the voxel column from the floor at z = 0 up to their scripted height, with a centroid
halfway up. Its z coordinate is height above the floor at the centroid, equal to
half the scripted full body height. The space must include the floor at z = 0 and contain the full poses. Each frame carries tracks with the scripted occupant IDs and centroid positions.
It is a fake for integration and a reference for comparisons. It must not be used
to claim localisation accuracy because the positions come directly from the script.

### Real stages

```text
cargo run -p cc-pipeline -- config/demo.example.toml [--frames N]
```

A `[real_stages]` table inside `[ground_truth]` replaces the scripted mapping with the real stages: `cc-dsp` on the simulated CSI, the `cc-mapping` `PlanarMapper`, the configured fall classifier and the `cc-alerts` rules. Its keys are `layout` (a `cc-sim` radio layout with one two-antenna receiver), `alerts` (the zones and retry policy), the optional `reflector_height_m` (default: the receiver's height), `alert_log` and `undelivered_log`. Paths resolve against the pipeline config. `spawn_real_stages` starts this pipeline. Alerts go to the alert log and, through a `RetryingSink`, to the given sink; alerts the sink never accepts go to the undelivered log.

The estimated track has ID 1. Its z is the nearest scripted occupant's body height, because the planar mapper gives floor position only. The binary prints the mean and 95th-percentile floor distance to the scripted occupant. See [DEMO.md](DEMO.md) for the limits.

## Using the library

Each `PipelineOutput::Frame` carries `ingested_at`, the `Instant` the source received it, so a consumer such as the dashboard can show `ingested_at.elapsed()` as the frame's true end-to-end latency. It also carries `timings`, the time the frame spent in each stage, and `diagnostics`: the scripted tracks, the DSP motion energy and reflections, and whether the track height is mapped or scripted. An optional `IngestClock` passed to `spawn_real_stages` holds the ingest time of the frame being published, so a sink can measure alert latency.

For a visual run, use `cargo run -p cc-viewer -- --pipeline config/ground-truth.example.toml`. The [viewer](VIEWER.md) starts the same `spawn_ground_truth` pipeline with its `SimulatedSource` set to `Pacing::RealTime`, so each capture is released at its capture time. The headless command keeps unpaced replay.

`spawn` returns a `RunningPipeline` and the output receiver. The receiver must be drained or dropped. A receiver that is held but never read fills its channel, which blocks the alerts stage and, through backpressure, the whole pipeline. Dropping it is safe: outputs are then discarded.

The pipeline stops when the source reports end of stream, when `StopHandle::stop` is called, or when a stage fails or panics. Any stage thread that ends sets the stop flag, so a source that keeps returning `Pending` still stops. In each case every stage drains its queue and exits, and `RunningPipeline::join` returns the report, or the first error in pipeline order, naming the stage that failed or panicked.
