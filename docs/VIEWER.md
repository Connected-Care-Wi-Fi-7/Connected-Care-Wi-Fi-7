# Viewer structure

The viewer (`apps/viewer`, package `cc-viewer`) is the Bevy desktop app. It is split into plugins so that the floor plan, the panels and the data feed can be worked on separately.

## Plugins

| Module | Plugin | Responsibility | Extended by |
| --- | --- | --- | --- |
| `theme.rs` | `ThemePlugin` | Design tokens, Inter fonts, the optional theme file and the egui style ([ADR 0006](adr/0006-viewer-design-system.md)) | Every panel and scene colour |
| `bridge.rs` | `BridgePlugin` | Receives pipeline output and exposes it to Bevy | `cc-pipeline` integration (#5) |
| `alarms.rs` | `AlarmsPlugin` | Alarm priorities, acknowledgement and technical conditions | Alert panel (#30) |
| `fake_source.rs` | `FakeSourcePlugin` | Sends a synthetic walking scene until `cc-pipeline` exists | Removed once #5 lands |
| `alert_log.rs` | `AlertLogPlugin` | The session's alerts, newest first, capped at 1000, with acknowledgement state | `cc-alerts` integration (#28) |
| `dashboard_sink.rs` | (none) | `DashboardSink`, the `AlertSink` whose `Ok(())` means the alert panel has drawn the alert's row | Built by the viewer and handed to `cc-pipeline`, which wraps it in `cc_alerts::RetryingSink` (#42) |
| `telemetry.rs` | `TelemetryPlugin` | Input and render frame rates; the 250 ms latency target | Pipeline latency metrics (#5) |
| `scene.rs` | `ScenePlugin` | Top-down camera, room outline, position markers and track trails | Room view (#27) |
| `ui/` | `UiPlugin` | Docked egui panels ([ADR 0004](adr/0004-viewer-ui-toolkit.md)), one module per panel | Zone editor (#29), heatmap (#31) |

From the repository root, run `cargo run -p cc-viewer` to render the room from
`config/space.example.toml`. Pass a different file with
`cargo run -p cc-viewer -- path/to/space.toml`. The viewer draws the configured
room as a top-down plan with labelled access points, a faint voxel grid and
a trail behind each track.
Fine grids show every few voxel boundaries to keep the room readable. The person marker follows
the first occupancy centroid from the demo feed and hides if the feed
disconnects. The demo uses the same config as the floor plan and limits
each queued occupancy grid to 256 KiB of cell data.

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

`cc-pipeline` already stamps each frame with `ingested_at`, the `Instant` its source received the frame, and measures its own latency from it (see `docs/PIPELINE.md`). When `cc-pipeline` feeds the viewer, the viewer measures from `ingested_at` too, so the viewer and the pipeline report one latency figure, not two that disagree. `start_session` stays only for the fake source and is removed with it.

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

## Swapping in the real pipeline

When `cc-pipeline` exists, replace `FakeSourcePlugin` with a plugin that starts the pipeline and gives it a `PipelineSender` from `bridge::channel()`. Nothing else in the viewer needs to change.

## Design system

The look follows the Connected Care Figma design (page "Polished · 1920 × 1080"): a light blueprint style with Inter, one primary blue for everything normal and red only for possible falls. [ADR 0006](adr/0006-viewer-design-system.md) records the decision.

### Tokens

Every colour, size, spacing and behaviour value is a field of the `Theme` resource in `apps/viewer/src/theme.rs`. Tokens are named `group.name`, after the W3C Design Tokens Community Group format:

| Group | Tokens | Used for |
| --- | --- | --- |
| `surface` | `canvas`, `panel`, `raised`, `shadow` | Map background, panels and the room floor, information lists, shadow base |
| `line` | `subtle`, `strong` | Hairlines and the voxel grid, room outline |
| `text` | `primary`, `muted`, `on_accent` | Body text, labels, text on filled buttons |
| `accent` | `selection`, `tint`, `soft` | Titles, values and primary buttons; chips and segmented controls; pressed widgets |
| `marker` | `access_point`, `receiver`, `person` | Map markers |
| `alarm` | `high`, `high_soft`, `high_line`, `medium`, `low` | Alarm priorities |
| `status` | `ok` | Healthy states |
| `size` | `body`, `spacing`, `radius`, `left_panel_width`, `right_panel_width` | Type scale (13 / 14 / 20 / 24 / 28 at body 14), 4-point spacing grid, corners, panel widths |
| `behaviour` | `flash_hz`, `reduced_motion`, `trail_frames`, `heatmap_window_s`, `heatmap_opacity`, `colormap`, `grid_every` | Alarm flashing, track trails, heatmap legend, voxel grid density |

Track colours come from the Okabe–Ito palette by track ID (`theme::track_colour`). Heatmaps use one shared function, `Colormap::sample` (Blues by default; viridis, cividis and inferno also available), with its legend in the information panel.

### Rules

- No colour is built from raw values outside `theme.rs`. `clippy.toml` lists the egui and Bevy colour constructors under `disallowed-methods`, and only `theme.rs` allows them. Add a token instead.
- Text reaches at least 4.5:1 contrast and markers at least 3:1 (WCAG 2.2, 1.4.3 and 1.4.11). `Theme::contrast_checks` lists the pairs; a unit test checks the defaults and the tuning panel shows them live. Light track colours get a `text.primary` outline.
- Colour is never the only cue: each alarm priority has its own icon shape and a text label.
- Targets are at least 24 × 24 points (WCAG 2.2, 2.5.8); buttons are 32 points high.
- Live numbers use monospace and always show their unit.
- Copy is sentence case and plain English ("Possible fall", not "FALL_EVT").

### Alarm priorities

Adapted from IEC 60601-1-8 as inspiration only; the viewer is not a certified medical device.

| Priority | Raised for | Icon | Behaviour |
| --- | --- | --- | --- |
| High | Possible fall (FR-03) | Red triangle with "!" | Pinned to the top of the rail; the card flashes at `behaviour.flash_hz` (at most 3 Hz) until acknowledged, or shows a steady outline when `behaviour.reduced_motion` is on. A care-alert pop-up opens until it is acknowledged or dismissed; dismissing keeps the alarm open. Never acknowledged in bulk. |
| Medium | Zone entry (FR-04) | Blue disc | Steady, newest first, needs acknowledgement. |
| Low | Feed disconnected, updates dropped | Grey square | Steady. Repeated drops are merged into one alarm. |

Latency over the 250 ms target becomes a low alarm once the viewer measures latency (PR #77).

### Theme file and tuning panel

`config/viewer-theme.toml` is optional and not committed. Any token it sets overrides the default; missing tokens keep their defaults. A missing file uses the defaults. An unreadable or invalid file (bad TOML, an unknown token, a malformed colour or a value out of range) uses the defaults and shows "Theme file invalid" in the top bar, with the reason on hover.

```toml
[alarm]
high = "#cc2200"

[behaviour]
reduced_motion = true
```

Press F12 (or use View > Theme tuning) to edit every token live. Save writes `config/viewer-theme.toml` and no other file. Reload reads it again; "Figma defaults" resets the values in the window.

## Layout

One system, `ui::layout`, draws the docked panels every frame in this order: top bar, left information panel, right alert rail with telemetry. The map is the rectangle left over in the middle. The 3D camera's viewport is set to that rectangle, so no panel covers the map; egui draws on its own full-window camera (as in bevy_egui's `side_panel` example).

- **Top bar**: product name, view mode (Care or Engineering), feed status, session time, open alerts and the View menu.
- **Left panel** (Figma "Current information"): alert counts, people (tracks), access points, legend and heatmap scale.
- **Right rail**: alert cards, then telemetry in Engineering mode.
- **Care-alert pop-up** and **theme tuning** float above the layout.

Care mode shows what a caregiver needs (FR-08); switching to Engineering also opens telemetry. The View menu shows or hides each panel.

## Adding a panel

1. Add a variant to `ui::PanelId` with its View menu title, and a field to `PanelVisibility`.
2. Create `apps/viewer/src/ui/<panel>.rs` with a `show(ui, theme, ...)` function. Read bridge resources and the `Theme`; do not reach into other panels.
3. Call it from `ui::layout` inside an `egui::Panel` (or inside an existing panel), before the map rectangle is taken.
4. Build it from `ui::widgets` (cards, info lists, chips, buttons, segmented controls, markers) so it matches the rest. If you need a colour that is not a token, add a token to `theme.rs`.
5. Keep state and logic in plain resources with unit tests, as `alarms.rs` does; keep drawing code thin.
