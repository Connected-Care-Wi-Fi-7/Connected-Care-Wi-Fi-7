# ADR 0006: Viewer design system

## Status

Proposed

## Date

2026-12-06

## Context

The viewer's colours and sizes were spread across `scene.rs` and `ui.rs` as literals, and its only panel was a floating window over the map. More panels are coming: the alert panel (#30), zone editor (#29), occupancy heatmap (#31), receiver markers for multi-receiver layouts (PR #76) and DSP signal panels (PR #78). Without one system, each would pick its own colours and layout.

The team's visual standard is the Connected Care Figma design: a light blueprint look with Inter, one primary blue and red only for urgent alerts. ADR 0004 chose egui through `bevy_egui`; FR-08 (caregiver dashboard) asks for a native app and FR-05 (local edge processing) rules out anything hosted. Issue #79 asks for the design to be applied to the native app.

## Decision

We will keep egui and give the viewer one design system, in `apps/viewer/src/theme.rs`:

- A `Theme` resource holds every colour, size, spacing and behaviour value, named `group.name`. Its defaults are the Figma tokens. It is applied to egui's `Style` and `Visuals` at start-up and whenever it changes, and to the scene's materials and gizmos.
- No colour is built from raw values outside `theme.rs`. A workspace `clippy.toml` lists the egui and Bevy colour constructors under `disallowed-methods`; `theme.rs` is the only module that allows them.
- Inter (SIL OFL 1.1) is bundled in `apps/viewer/assets/fonts/` with its licence, compiled in with `include_bytes!` and registered before egui's default fonts, which stay as fallback. Only the Regular and SemiBold weights are bundled, to keep the repository small.
- An optional, uncommitted `config/viewer-theme.toml` overrides any token. A missing file uses the defaults; an invalid file uses the defaults and shows a message. A tuning window (F12) edits the theme live and saves only that file.
- The layout is docked egui panels (top bar, left information panel, right alert rail) with the map in the remaining rectangle. The 3D camera's viewport is set to that rectangle and egui draws on its own camera, so panels never cover the map.
- Alarms follow three priorities adapted from IEC 60601-1-8 (inspiration only): high for possible falls, medium for zone events, low for technical conditions. Each has a colour, an icon shape and a text label. High alarms flash at no more than 3 Hz until acknowledged, or show a steady outline when reduced motion is on.
- Palette rules: WCAG 2.2 AA contrast (checked by a unit test), Okabe–Ito track colours, and sequential colormaps from one shared function.

No new crates are added: `serde` and `toml` were already workspace dependencies, and egui's built-in panels are used instead of a docking crate.

## Consequences

- The look changes in one place, and new panels reuse `ui::widgets` and the tokens instead of inventing their own.
- Accessibility rules (contrast, colour not the only cue, target size, flash rate) are tested or built into shared components.
- Everyone who changes the viewer must add a token rather than a colour literal; clippy enforces this.
- The fonts add about 830 KB to the repository and the binary.
- The viewer now has its own camera for egui, so code that projects scene positions to the screen must use the 3D camera, whose viewport no longer starts at the window corner.
- PR #77 (alert panel and telemetry) overlaps with `alarms.rs` and the alert rail and must be rebased onto this, using the tokens.

## Alternatives considered

- **Keep egui's default look and fix colours per panel:** no shared rules, and the Figma standard would drift with every panel.
- **A web stack (HTML/CSS in a local webview):** would match the Figma file exactly, but contradicts ADR 0004 and needs a new ADR; ruled out for this issue.
- **`egui_dock` or `egui_tiles` for a dockable layout:** more flexible, but a new dependency that needs its own network check. Possible later for Engineering mode, in its own issue.
- **Load fonts from disk at run time:** would need error handling for a missing file and a working-directory assumption; compiling them in cannot fail.
