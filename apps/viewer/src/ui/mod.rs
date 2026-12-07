//! 2D user interface drawn with egui (ADR 0004) and styled by the theme (ADR 0006).
//!
//! [layout] draws the docked panels every frame: the top bar, the left
//! information panel and the right alert rail with telemetry. The map is the
//! rectangle left in the middle, and the 3D camera's viewport is set to it, so
//! no panel covers the map. See "Adding a panel" in `docs/VIEWER.md`.

mod alert_rail;
mod info_panel;
mod map_labels;
mod telemetry;
mod top_bar;
mod tuning;
mod widgets;

use bevy::{
    camera::{CameraOutputMode, CameraUpdateSystems, Viewport, visibility::RenderLayers},
    ecs::system::SystemParam,
    prelude::*,
    render::render_resource::BlendState,
    transform::TransformSystems,
    window::PrimaryWindow,
};
use bevy_egui::{
    EguiContexts, EguiGlobalSettings, EguiPlugin, EguiPostUpdateSet, EguiPrimaryContextPass,
    PrimaryEguiContext, egui,
};

use crate::{
    alarms::Alarms,
    bridge::{BridgeStats, FeedName, LatestOccupancy, LatestTracks},
    scene::Room,
    theme::{ApplyTheme, Theme, ThemeFile, fonts_ready},
};

