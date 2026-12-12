# Viewer structure

The viewer (`apps/viewer`, package `cc-viewer`) is the Bevy desktop app. It is split into plugins so that the floor plan, the panels and the data feed can be worked on separately.

## Plugins

| Module | Plugin | Responsibility | Extended by |
| --- | --- | --- | --- |
| `bridge.rs` | `BridgePlugin` | Receives demo or ground-truth output and exposes it to Bevy | Viewer pipeline integration |
| `fake_source.rs` | `FakeSourcePlugin` | Supplies the default circular walking demo | Demo mode |
| `ground_truth.rs` | (none) | Starts the scripted occupancy pipeline and owns its output queue | Room view (#27) |
| `scene.rs` | `ScenePlugin` | Top-down camera, room outline and position markers | Room view (#27) |
| `alert_log.rs` | `AlertLogPlugin` | The session's alerts, newest first, capped at 1000, with acknowledgement state | `cc-alerts` integration (#28) |
| `dashboard_sink.rs` | (none) | `DashboardSink`, the `AlertSink` whose `Ok(())` means the alert panel has drawn the alert's row | Built by the viewer and handed to `cc-pipeline`, which wraps it in `cc_alerts::RetryingSink` (#42) |
| `telemetry.rs` | `TelemetryPlugin` | Input and render frame rates; the 250 ms latency target | Pipeline latency metrics (#5) |
| `ui.rs` | `UiPlugin` | 2D panels drawn with egui ([ADR 0004](adr/0004-viewer-ui-toolkit.md)): the floor plan legend with telemetry, and the alert feed (#30) | Zone editor (#29), heatmap (#31) |

From the repository root, run `cargo run -p cc-viewer` to render the room from
`config/space.example.toml`. Pass a different file with
`cargo run -p cc-viewer -- path/to/space.toml`. The viewer draws the configured
room as a top-down plan with labelled access points and a faint voxel grid.
Blue outlines mark occupied floor cells, including partial cells along the room
edges. Occupied voxels stacked at the same x/y location share one outline. Scroll
or pinch over the map to zoom, drag to pan, and use **Fit** in the Floor plan
panel to restore the starting view.
Fine grids show every few voxel boundaries to keep the room readable. The person marker follows
the first occupancy centroid from the demo feed and hides if the feed
disconnects. The demo uses the same config as the floor plan and limits
each queued occupancy grid to 256 KiB of cell data.

To display the simulator's scripted occupancy through the headless pipeline, run
`cargo run -p cc-viewer -- --ground-truth config/viewer-walk.example.toml`.
The viewer uses the room config and scene selected by that file. Playback starts
when the viewer first polls the feed. The example captures at 30 Hz. The viewer
presents at most one capture per render update and resumes in order after a
render stall, which can extend the wall-clock runtime. It holds the final pose
after the scene finishes. Ground-truth scenes use a floor at `z = 0` metres.
A replay failure is shown in the Floor plan panel, with the reason on hover.
The 18-second viewer example pauses for one second before walking at a steady
pace, then stops at the centre of a cell. The original four-second walk is
available through `config/ground-truth.example.toml`. Copy the viewer config and change its
`scene` path to play a different route, for example
`../crates/cc-sim/scenes/two-occupants.toml`.
Track labels use the scene's scripted occupant IDs. Each trail shows up to one
second of recent floor positions, capped at 32 points. A stationary track's
trail disappears as its old positions expire. At the end of replay the viewer
clears the trails and keeps the final markers and labels. These tracks are
scripted for the demo. The actual tracker and alert integration are separate work.

## How data reaches the app

```
pipeline thread                                Bevy app (one pass per rendered frame)
PipelineSender --[state: bounded channel]--+--> drain_pipeline --> LatestOccupancy, LatestTracks  (resources)
               --[alerts: own channel]-----+                   --> AlertReceived                  (message per alert)
                                                               --> BridgeStats                    (received, dropped, connected)
```

- The producer runs on its own thread and calls `PipelineSender::send`, which never blocks. It sends on two lanes:
  - **State** (occupancy and tracks) uses a bounded channel. If it is full, the update is counted in `BridgeStats::dropped` and handed back in `SendError::Full`, so the producer can retry or let it go.
  - **Alerts** use their own unbounded channel, so a busy state lane can never push an alert out.
- `drain_pipeline` runs in `PreUpdate`, takes everything waiting without blocking, and updates the resources and messages above before other systems run.
- Occupancy and tracks keep only the latest value. Every alert is delivered as an `AlertReceived` message: alerts are never dropped by the bridge, and if more arrive than one frame handles, the rest wait for the next frame.
- Other plugins read only these resources and messages. They do not know about threads or channels.

## Latency

Pipeline timestamps count nanoseconds from the session's first capture, not wall-clock time. The producer calls `PipelineSender::start_session` with the `Instant` of that first capture, and the bridge then measures end-to-end latency as the time from an item's timestamp to its arrival in the viewer:

- `BridgeStats::state_latency` for the most recent occupancy or track update.
- `AlertReceived::latency` for each alert, kept on its entry in the alert log.

Until `start_session` is called, latency shows as unknown. The fake source sends each tick at its scheduled time, so its latency does not drift. Latency measured with the fake source is simulator-verified only; the real end-to-end figure comes with `cc-pipeline` (#5).

`cc-pipeline` stamps each frame with `ingested_at`, the `Instant` its source received the frame, and measures its own latency from it (see `docs/PIPELINE.md`). The viewer leaves latency blank for ground-truth playback.

The telemetry shows each latency in green with "(within target)" or in amber with "(over target)", so the result does not depend on colour alone. Red is used only for possible falls.

## Adding a feature

- New visuals: add a plugin (or systems in `ScenePlugin`) that reads `LatestOccupancy` or `LatestTracks`.
- New panels: add a system to `UiPlugin` in the `EguiPrimaryContextPass` schedule.
- Delivering alerts: the viewer builds a `DashboardSink` (it needs the viewer's end of the bridge) and hands it to the pipeline, which publishes through it from a pipeline thread. `publish` returns `Ok(())` only once the alert panel has drawn the alert's row: the window open and not collapsed, the row scrolled into view and not hidden by the "Unacknowledged only" filter. If the panel is collapsed, `publish` fails at once without waiting, so it adds no latency, but the alert is still logged for when the panel is opened. If the panel is open but does not draw the row in time (100 ms by default), `publish` fails so the caller can retry. A resent alert is not shown twice.
- Reacting to alerts: read `MessageReader<AlertReceived>`, or read the `AlertLog` resource for the session's history.

## Coordinates

The project frame (ADR 0002) is z-up; Bevy is y-up. The floor plan subtracts the configured room origin and displays project x to
the right and y upwards. Access points and person positions are projected onto
the plan using their horizontal coordinates.

## Selecting the viewer feed

The demo uses `FakeSourcePlugin` and `bridge::channel()`. Ground-truth mode starts
`cc-pipeline` and drains its bounded output queue directly in the bridge. Both
feeds update `LatestOccupancy`, so the position marker uses the same rendering
system in either mode.
