# ADR 0007: Viewer design system

## Status

Proposed

## Date

2026-12-06

## Context

The status window and alert panel (#30) compete with the floor plan for space. More panels are planned for zone editing (#29) and the occupancy heatmap (#31). Shared colours, interaction rules and a layout that reserves space for the plan allow these panels to evolve independently.

The team's visual standard is the Connected Care Figma design: a light blueprint look with Inter, one primary blue and red only for urgent alerts. ADR 0004 chose egui through `bevy_egui`; FR-08 (caregiver dashboard) asks for a native app and FR-05 (local edge processing) rules out anything hosted. Issue #79 asks for the design to be applied to the native app.

## Decision

We will keep egui and give the viewer one design system, in `apps/viewer/src/theme.rs`:

- A `Theme` resource holds colour, size, spacing and behaviour tokens named `group.name`. The defaults come from Figma. The panels and map use the same tokens. The viewer applies them to egui's `Style` and `Visuals` at start-up and whenever they change.
- No colour is built from raw values outside `theme.rs`. A workspace `clippy.toml` lists the egui and Bevy colour constructors under `disallowed-methods`; `theme.rs` is the only module that allows them.
- Inter (SIL OFL 1.1) is bundled in `apps/viewer/assets/fonts/` with its licence, compiled in with `include_bytes!` and registered before egui's default fonts, which stay as fallback. Only the Regular and SemiBold weights are bundled, to keep the repository small.
- An optional, uncommitted `config/viewer-theme.toml` overrides any token. A missing file uses the defaults; an invalid file uses the defaults and shows a message. A tuning window (F12) edits the theme live and saves only that file.
- The top bar, left information panel and right alert rail reserve their own space. A central egui panel draws the top-down vector plan and its labels together through one Bevy camera. A single projection handles pan, zoom, hit tests and display scaling.
- Alarms follow three priorities adapted from IEC 60601-1-8 (inspiration only): high for possible falls, medium for zone events, low for technical conditions. Each has a colour, an icon shape and a text label. High alarms flash at no more than 3 Hz until acknowledged, or show a steady outline when reduced motion is on.
- Palette rules: WCAG 2.2 AA contrast (checked by a unit test), and Okabe–Ito track colours. A sequential colour scale for the occupancy heatmap is left to #31, which adds it together with the layer that draws it.

The viewer uses the existing workspace crates `serde`, `toml`, `cc-sim` and `cc-pipeline`. No new third-party crate is required.

## Consequences

- The look changes in one place, and new panels reuse `ui::widgets` and the tokens instead of inventing their own.
- Accessibility rules (contrast, colour not the only cue, target size, flash rate) are tested or built into shared components.
- Everyone who changes the viewer must add a token rather than a colour literal; clippy enforces this.
- The fonts add about 830 KB to the repository and the binary.
- The build omits Bevy's audio and Bevy UI features. The 3D room view (#27) enables Bevy's 3D renderer (`bevy_pbr`, `bevy_mesh` and `bevy_gizmos_render`). It renders into an image that the plan panel draws inside the central panel bounds, and its colours come from the same tokens through `Rgb::bevy`.
- The alert log from PR #77 owns display confirmations, acknowledgements and technical conditions. Priority sorting and filtering affect presentation only. See the [viewer guide](../VIEWER.md) for the delivery contract.

## Alternatives considered

- **Keep egui's default look and fix colours per panel:** no shared rules, and the Figma standard would drift with every panel.
- **A web stack (HTML/CSS in a local webview):** would match the Figma file exactly, but contradicts ADR 0004 and needs a new ADR; ruled out for this issue.
- **`egui_dock` or `egui_tiles` for a dockable layout:** more flexible, but a new dependency that needs its own network check. Possible later for Engineering mode, in its own issue.
- **Load fonts from disk at run time:** would need error handling for a missing file and a working-directory assumption; compiling them in cannot fail.
