# Connected Care viewer

Run the native Bevy application from the repository root. Everything runs locally. The examples use synthetic data and their results are **simulator-verified**.

| Command | Input |
| --- | --- |
| `cargo run -p cc-viewer` | Continuous walking demo in `config/space.example.toml`. One track updates at 10 Hz, zone entries arrive every 5 s and possible falls every 17 s. The demo body is an upright cylinder 0.25 m in radius and 1.7 m tall, and every voxel it overlaps is occupied. |
| `cargo run -p cc-viewer -- path/to/space.toml` | Same demo in a different configured space. |
| `cargo run -p cc-viewer -- --pipeline config/ground-truth.example.toml` | The scripted walk through the local pipeline. Scene and space paths resolve relative to the pipeline file. This example uses a timer-based fake classifier, so the fall during walking is intentional. |
| `cargo run -p cc-viewer -- --ground-truth config/viewer-walk.example.toml` | The 18-second walk from #96. It pauses for one second, walks at a steady pace and stops at the centre of a cell. `--ground-truth` is another name for `--pipeline`. |
| `cargo run -p cc-viewer -- --pipeline config/demo.example.toml` | The end-to-end demo: simulated CSI through `cc-dsp`, the planar mapper, the threshold classifier and `cc-alerts`. See [DEMO.md](DEMO.md). |
| `cargo run -p cc-viewer -- --pipeline config/plugins.example.toml` | The headless runner's short fake session. An optional positional space chooses the viewport when the pipeline does not specify one. |
| `cargo run -p cc-viewer -- --layout crates/cc-sim/layouts/one-receiver.toml` | Overlay configured receivers alongside the space's access points. When the real stages run, the plan and Current information use the router and receiver from the active simulation layout instead. |

Scripted replay shows each capture once, at most one per render update, at the scene's capture rate. After a render stall it resumes in order instead of skipping captures, so the run can take longer than the scene. Ground-truth scenes use a floor at z = 0 m. A space that excludes that floor fails when the replay starts.

A completed pipeline leaves the final frame labelled **Replay complete** for inspection. A failed replay shows **Replay failed** in the header, with the reason on hover, and clears positions. An unexpected disconnect clears live positions and raises a technical alert. Restart the viewer for a new session. Acknowledgements and alert history stay in memory.

## Using the dashboard

- **Care** shows current information, the plan and the alert rail. **Engineering** adds telemetry, pointer coordinates, receiver information and the shared colour scale. Both modes share the same session.
- Use **View → Scenario** to switch between the walking demo, the `--pipeline` file and the `cc-sim` example scenes (walk, long walk, sit down, fall, two occupants) without rebuilding or restarting. **Restart scenario** replays the current one. Each switch starts a new session: positions, trails, alerts and counters are cleared. The example scenes are built into the viewer and run in the room on screen through the real stages, with the demo layout and zones ([DEMO.md](DEMO.md)). Untick **Estimate positions** to replay their scripted positions instead, with the threshold fall classifier from `config/viewer-walk.example.toml`; the running example restarts. They were written for `config/space.example.toml`; an example that would leave a custom room is greyed out, and hovering it says why. Scripted replay also limits each grid to 4 MiB of cells, so a space the headless runner accepts may need a larger voxel size in the viewer.
- Use **View** to toggle panels. In a narrow window the last requested side remains visible. Widening the window restores both sides. Short windows let you expand Telemetry and return through Alerts. The bell jumps to open alerts even from an expanded map.
- Click a track or device on the plan or in the left panel to focus it. Click again or double-click the plan to fit the room. Scroll to zoom at the pointer and drag to pan. The layers menu toggles the grid, occupied cells, labels, trails, and for real-stage feeds the scripted position ring, the reflection ray and the alert zones. Occupied cells shade each floor cell with an occupied voxel at any height, clipped at the room edge. The expand button temporarily hides the side panels.
- The **2D | 3D** switch above the plan changes between the top-down plan (the default) and the 3D room view. Both show the same session, layers and selection. See [3D room view](#3d-room-view) for its controls.
- **Open** lists alerts requiring acknowledgement. **All alerts** also shows acknowledged cards. Open falls come first, then zone entries and technical conditions, newest first in each group. The actions menu can acknowledge medium and low alerts together.
- **Dismiss for now**, Escape and **Show alerts** leave a possible fall open. **Acknowledge** marks that individual event as seen. It makes no claim about the person's condition.

### 3D room view

The 3D view (#27) draws the configured room as a floor with a wireframe outline of its walls and ceiling. Access points (balls) and receivers (cubes) sit at their mounting height. Real-stage scenarios show their own router and receiver, as the left panel lists them. Occupied voxels are translucent cubes in their own height layer. Each track is a ball in its track colour on a stick down to the floor, at the centroid height the source reports, or at 1 m when it reports none. Its trail runs along the floor. A centroid without a track ID is a wire ball in the person colour. The layers menu applies to both views: **Occupied cells** shows or hides the voxels, **Movement trails** the trails and **Labels** the labels. For real-stage feeds, **Scripted position** rings appear on the floor, **Zones** outlines each alert zone on the floor with its name, and **Reflection ray** draws the latest reflection's bearing level with the receiver, out to the estimate or the room edge.

| Control | Action |
| --- | --- |
| Left-drag | Rotate around the point in the centre of the view. The camera stays above the floor. |
| Right-drag, middle-drag or Shift + left-drag | Pan. This also clears the selection. |
| Scroll, or **−** and **+** | Zoom. The readout between the buttons shows the zoom against the fitted view. |
| Double-click, or the fit button | Clear the selection and fit the whole room. |
| Hover a ball, AP or receiver | Show its label and a ring, even with labels turned off. |
| Click a ball, AP or receiver, or its row in the left panel | Select it. The view glides to keep it in the centre while it moves. Rotate and zoom keep the selection. Click again to deselect and fit the room. |

To try it, run `cargo run -p cc-viewer`, select **3D** above the plan and watch Track 1 walk its circle. Use **View → Scenario → Two occupants** with **Estimate positions** unticked to see two tracks and their labels; the real stages estimate one person. Leave it ticked on **Fall** to see the zones, the receiver and the reflection ray.

## Data flow and plugins

| Module | Responsibility |
| --- | --- |
| `fake_source.rs` | `FakeSourcePlugin` sends demo occupancy, tracks and unique alert IDs. |
| `scenario.rs` | `ScenarioPlugin` stops the current producer, clears the session and starts the scenario chosen in the View menu. |
| `pipeline_source.rs` | Loads the runner's configuration. Scripted replay starts `spawn_ground_truth` after the first render, with the simulator's real-time pacing. A worker consumes the ordered output and stops the pipeline on exit. |
| `bridge.rs` | `BridgePlugin` drains bounded state updates and a separate alert lane in PreUpdate. `LatestOccupancy`, `LatestTracks`, `LatestDiagnostics`, `StageLatency`, `BridgeStats` and `AlertReceived` are shared with the other plugins. |
| `dashboard_sink.rs` | `DashboardSink` waits on the producer thread for a matching display confirmation. For real stages the pipeline publishes to it directly, through `cc-alerts` retries. |
| `alert_log.rs`, `alarms.rs` | `AlertLogPlugin` keeps one bounded history, deduplicates retries, groups technical conditions and tracks acknowledgement separately from display. |
| `telemetry.rs` | `TelemetryPlugin` measures input frames independently of Bevy's render rate. |
| `scene.rs` | `ScenePlugin` owns room geometry, device positions and heights, tracks and display-only interpolation. |
| `room_view.rs` | `RoomViewPlugin` builds the 3D room and renders it into an image only while the 3D view is shown. The plan panel draws that image inside its own bounds, so menus and pop-ups stay on top. |
| `orbit.rs` | `Orbit` holds the 3D camera's focus, angles and distance. The plan steers it and uses its projection to place labels and click targets on the 3D markers. |
| `theme.rs` | `ThemePlugin` loads tokens and installs the fonts and egui style. |
| `ui/` | `UiPlugin` owns the camera and the egui pass. One module per panel, following [ADR 0004](adr/0004-viewer-ui-toolkit.md) and [ADR 0007](adr/0007-viewer-design-system.md). |

### Timing and delivery

For the walking demo, the bridge measures elapsed time from the session start plus each event's timestamp. Pipeline frames and their alerts share the frame's `ingested_at` instant. The dashboard measures through arrival at the bridge. The headless runner reports its own stage timings through the configured sink. The dashboard consumes the output separately. An unknown measurement displays a dash. Engineering shows dropped updates, current frame latency and the session's worst alert latency against the 250 ms target.

A full state queue counts skipped updates. Scripted replay waits for room instead, so it skips none. The demo allows 256 updates with at most 256 KiB of cell data per grid. The pipeline adapter queues four complete frames, each pairing tracks with occupancy. Scripted grids are limited to 4 MiB apiece to respect the combined 64 MiB cell budget. Alerts have their own unbounded channel. Each pass handles at most 1,024 items per lane.

The rail lays out only visible rows of the 1,000-entry session history. Acknowledged entries are evicted first, then routine events before open falls. A retry of a retained ID keeps its acknowledgement. The sink succeeds only after a visible card title is drawn on a retained egui pass. A closed rail fails immediately. A filtered or scrolled-out card cannot confirm delivery and the default timeout is 100 ms. In either case the alert is still logged. Seeing the pop-up alone does not confirm the rail.

### Coordinates and animation

Project coordinates are in metres with z up ([ADR 0002](adr/0002-shared-data-contracts.md)). The plan subtracts the configured origin, maps project x to screen right and project y to screen up, and clips the plan and its labels to the same central panel. The 3D view keeps those metres and uses Bevy's axes: project x is Bevy x, project y is Bevy −z and project z is Bevy y (up). Occupancy over time (#31) is not built, so the viewer shows no heatmap or heatmap scale.

A reactive window wakes for input and requests updates at approximately 60 Hz while focused and 30 Hz in the background. Track markers interpolate between measured positions without extrapolation. Long gaps, corrections and restarts reset the trail. Numeric positions, alarm timing and the session clock always use the source readings. Reduced motion disables interpolation and UI transitions and keeps urgent outlines steady.

When the real stages lose a reflection, the plan shows the last measured position as a faded marker labelled “no reflection” for up to 2.1 seconds. This covers the [Doppler blind spot](DEMO.md#known-limits) in Long walk. The marker does not count as a live track or contribute to occupied cells, position error, fall detection or alerts.

## Design system

The defaults follow the light blueprint palette from the Connected Care Figma page “Polished · 1920 × 1080”. Inter Regular and SemiBold ship under the SIL Open Font License in `apps/viewer/assets/fonts/`. The default egui fonts provide fallback glyphs. Live telemetry uses monospace with units.

### Tokens

| Group | Tokens | Used for |
| --- | --- | --- |
| `surface` | `canvas`, `panel`, `raised`, `shadow` | Map background, panels and the room floor, information lists, shadow base |
| `line` | `subtle`, `strong` | Hairlines and the voxel grid, room outline |
| `text` | `primary`, `muted`, `on_accent` | Body text, labels, text on filled buttons |
| `accent` | `selection`, `tint`, `soft` | Buttons, selections and pressed states |
| `marker` | `access_point`, `receiver`, `person` | Map markers |
| `alarm` | `high`, `high_soft`, `high_line`, `medium`, `low` | Alarm priorities |
| `status` | `ok`, `warning` | Healthy and degraded conditions |
| `size` | `body`, `spacing`, `radius`, `left_panel_width`, `right_panel_width` | Type scale (13 / 14 / 16 / 20 / 24 / 28 at body 14), 4-point spacing grid, corners, panel widths |
| `behaviour` | `flash_hz`, `reduced_motion`, `motion_ms`, `trail_frames`, `grid_every` | Alarm flashing, track trails, voxel grid density |

Track colours come from the Okabe–Ito palette by track ID (`theme::track_colour`). There is no heatmap colour scale yet: the occupancy heatmap (#31) adds its colour scale, token and legend together with the layer that uses them.

### Rules

- Add colours only in `theme.rs`. The workspace `clippy.toml` disallows raw egui and Bevy colour constructors elsewhere.
- Check normal text at 4.5:1 and meaningful icons and marker outlines at 3:1. `Theme::contrast_checks` supplies the tests and live contrast checks. Each priority has its own icon and label. Controls target at least 24 × 24 logical points.
- Use the shared typography, spacing, radius, shadow and motion helpers. The default body is 14 points, spacing unit 8, radius 8 and preferred side widths 320. Smaller screens reserve space for the plan.

| Priority | Trigger | Appearance |
| --- | --- | --- |
| High | Possible fall | Red warning triangle and a care dialog. The outline flashes at 2 Hz by default, capped at 3 Hz until acknowledgement. |
| Medium | Zone entry | Blue entry icon and steady card. |
| Low | Disconnect, dropped updates or latency over 250 ms | Information icon and descriptive text. Repeated drops are grouped. |

The priority scheme takes inspiration from IEC 60601-1-8. No medical certification is claimed.

### Local theme and F12

A missing `config/viewer-theme.toml` uses the defaults. A partial file overrides only its supplied values. Unknown tokens, invalid colours or out-of-range values restore the defaults and show **Theme file invalid** in the header. Hover for the reason or click to open tuning.

```toml
[behaviour]
reduced_motion = true
trail_frames = 20
```

Press **F12** or choose **View → Theme tuning**. Edits preview immediately. **Save** writes only the ignored local TOML file. **Reload** reads it back. **Figma defaults** restores the built-in values in memory.

## Adding a panel

1. Add a `PanelId`, title and entry in `PanelId::ALL`. Add the default visibility and toggle logic in `PanelVisibility`. The View menu uses this list.
2. Implement the panel in `apps/viewer/src/ui/<panel>.rs`. Read bridge resources and the shared `Theme`. Keep input and blocking work outside the UI pass.
3. Allocate its space before `CentralPanel` in `ui::dashboard`. Give scrolling views and actions stable IDs and preserve the user's panel choices when resizing.
4. Add a headless interaction test in `ui/interaction_tests.rs`. Check keyboard operation, reduced motion, long labels and the 640 × 480 window as well as the normal size.
