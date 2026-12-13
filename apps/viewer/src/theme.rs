//! Design tokens for the viewer: every colour, size, spacing and behaviour value.
//!
//! The defaults are the Connected Care Figma design (ADR 0007). An optional
//! local file, [DEFAULT_PATH], overrides any of them, and the tuning panel
//! (F12) edits them live and saves them back to that file.
//!
//! This is the only module allowed to build colours from raw values:
//! `clippy.toml` lists the colour constructors under `disallowed-methods`.
#![allow(clippy::disallowed_methods)]

use std::{
    fmt, fs, io,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::Arc,
};

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Where the optional local theme file lives, relative to the working directory.
pub const DEFAULT_PATH: &str = "config/viewer-theme.toml";

/// Minimum contrast for text (WCAG 2.2, 1.4.3).
pub const TEXT_CONTRAST: f64 = 4.5;
/// Minimum contrast for icons, markers and other graphics (WCAG 2.2, 1.4.11).
pub const GRAPHIC_CONTRAST: f64 = 3.0;

/// Font family name of the semibold weight of Inter.
const STRONG_FAMILY: &str = "Inter-SemiBold";
static INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
static INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");

/// The allowed range of every numeric token. The tuning panel uses the same ranges.
pub mod limits {
    use std::ops::RangeInclusive;

    /// Body text size in points.
    pub const BODY: RangeInclusive<f32> = 10.0..=20.0;
    /// Spacing unit in points.
    pub const SPACING: RangeInclusive<f32> = 4.0..=16.0;
    /// Corner radius in points.
    pub const RADIUS: RangeInclusive<f32> = 0.0..=16.0;
    /// Left information panel width in points.
    pub const LEFT_PANEL: RangeInclusive<f32> = 200.0..=420.0;
    /// Right alert rail width in points.
    pub const RIGHT_PANEL: RangeInclusive<f32> = 240.0..=480.0;
    /// High alarm flash rate in hertz. WCAG 2.2 (2.3.1) allows at most 3.
    pub const FLASH_HZ: RangeInclusive<f32> = 0.5..=3.0;
    /// Track trail length in frames.
    pub const TRAIL_FRAMES: RangeInclusive<u32> = 0..=120;
    /// Heatmap time window in seconds.
    pub const HEATMAP_WINDOW_S: RangeInclusive<f32> = 10.0..=600.0;
    /// Heatmap opacity.
    pub const HEATMAP_OPACITY: RangeInclusive<f32> = 0.2..=1.0;
    /// Draw every Nth voxel grid line.
    pub const GRID_EVERY: RangeInclusive<u32> = 1..=8;
    /// Duration of layout and selection transitions in milliseconds.
    pub const MOTION_MS: RangeInclusive<u32> = 0..=400;
}

/// An sRGB colour token, written as `"#rrggbb"` in the theme file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    const fn hex(value: u32) -> Self {
        Self([(value >> 16) as u8, (value >> 8) as u8, value as u8])
    }

    /// The colour for egui.
    pub fn egui(self) -> egui::Color32 {
        let [r, g, b] = self.0;
        egui::Color32::from_rgb(r, g, b)
    }

    /// Premultiply in linear light. The Bevy egui shader decodes vertex
    /// colours from sRGB before blending into the window's sRGB target.
    /// Premultiplying in sRGB instead turns a translucent white veil grey.
    pub fn egui_alpha(self, alpha: u8) -> egui::Color32 {
        let [r, g, b] = self.0.map(|channel| {
            let linear = egui::ecolor::linear_f32_from_gamma_u8(channel);
            egui::ecolor::gamma_u8_from_linear_f32(linear * f32::from(alpha) / 255.0)
        });
        egui::Color32::from_rgba_premultiplied(r, g, b, alpha)
    }

    fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(digits, 16).ok().map(Self::hex)
    }

    /// Mixes towards `other` by `t` (0 keeps this colour, 1 gives `other`),
    /// in sRGB, as a heatmap at an opacity looks over a background.
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self(std::array::from_fn(|i| {
            let (a, b) = (f32::from(self.0[i]), f32::from(other.0[i]));
            (a + (b - a) * t).round().clamp(0.0, 255.0) as u8
        }))
    }

    /// Relative luminance as defined by WCAG 2.2.
    pub fn luminance(self) -> f64 {
        let channel = |value: u8| {
            let v = f64::from(value) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let [r, g, b] = self.0;
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b] = self.0;
        write!(f, "#{r:02x}{g:02x}{b:02x}")
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| {
            serde::de::Error::custom(format!("{text:?} is not a colour; use \"#rrggbb\""))
        })
    }
}

/// WCAG 2.2 contrast ratio between two colours, from 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (a.luminance(), b.luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Okabe–Ito colours for tracks, distinct for colour-blind users (FR-09).
const OKABE_ITO: [Rgb; 7] = [
    Rgb::hex(0xe69f00),
    Rgb::hex(0x56b4e9),
    Rgb::hex(0x009e73),
    Rgb::hex(0xf0e442),
    Rgb::hex(0x0072b2),
    Rgb::hex(0xd55e00),
    Rgb::hex(0xcc79a7),
];

/// The colour of a track, by track ID. Several of these are light, so track
/// markers always get a `text.primary` outline to reach 3:1 contrast.
pub fn track_colour(track_id: u64) -> Rgb {
    OKABE_ITO[(track_id % OKABE_ITO.len() as u64) as usize]
}

/// A sequential colormap, shared by the occupancy heatmap (#31) and signal panels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colormap {
    /// ColorBrewer Blues, which matches the Figma palette.
    #[default]
    Blues,
    /// Matplotlib viridis.
    Viridis,
    /// Cividis, tuned for colour-vision deficiency.
    Cividis,
    /// Matplotlib inferno.
    Inferno,
}

impl Colormap {
    /// Every colormap, in menu order.
    pub const ALL: [Self; 4] = [Self::Blues, Self::Viridis, Self::Cividis, Self::Inferno];

    /// The name shown to users.
    pub fn label(self) -> &'static str {
        match self {
            Self::Blues => "Blues",
            Self::Viridis => "Viridis",
            Self::Cividis => "Cividis",
            Self::Inferno => "Inferno",
        }
    }

    fn stops(self) -> &'static [Rgb] {
        const BLUES: [Rgb; 9] = [
            Rgb::hex(0xf7fbff),
            Rgb::hex(0xdeebf7),
            Rgb::hex(0xc6dbef),
            Rgb::hex(0x9ecae1),
            Rgb::hex(0x6baed6),
            Rgb::hex(0x4292c6),
            Rgb::hex(0x2171b5),
            Rgb::hex(0x08519c),
            Rgb::hex(0x08306b),
        ];
        const VIRIDIS: [Rgb; 10] = [
            Rgb::hex(0x440154),
            Rgb::hex(0x482878),
            Rgb::hex(0x3e4989),
            Rgb::hex(0x31688e),
            Rgb::hex(0x26828e),
            Rgb::hex(0x1f9e89),
            Rgb::hex(0x35b779),
            Rgb::hex(0x6ece58),
            Rgb::hex(0xb5de2b),
            Rgb::hex(0xfde725),
        ];
        const CIVIDIS: [Rgb; 10] = [
            Rgb::hex(0x00224e),
            Rgb::hex(0x123570),
            Rgb::hex(0x3b496c),
            Rgb::hex(0x575d6d),
            Rgb::hex(0x707173),
            Rgb::hex(0x8a8678),
            Rgb::hex(0xa59c74),
            Rgb::hex(0xc3b369),
            Rgb::hex(0xe1cc55),
            Rgb::hex(0xfee838),
        ];
        const INFERNO: [Rgb; 10] = [
            Rgb::hex(0x000004),
            Rgb::hex(0x1b0c41),
            Rgb::hex(0x4a0c6b),
            Rgb::hex(0x781c6d),
            Rgb::hex(0xa52c60),
            Rgb::hex(0xcf4446),
            Rgb::hex(0xed6925),
            Rgb::hex(0xfb9b06),
            Rgb::hex(0xf7d13d),
            Rgb::hex(0xfcffa4),
        ];
        match self {
            Self::Blues => &BLUES,
            Self::Viridis => &VIRIDIS,
            Self::Cividis => &CIVIDIS,
            Self::Inferno => &INFERNO,
        }
    }

    /// The colour at `t`, from 0 (low) to 1 (high). Values outside are clamped.
    pub fn sample(self, t: f32) -> Rgb {
        let stops = self.stops();
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let scaled = t * (stops.len() - 1) as f32;
        let index = (scaled.floor() as usize).min(stops.len() - 2);
        let fraction = scaled - index as f32;
        let (a, b) = (stops[index].0, stops[index + 1].0);
        Rgb(std::array::from_fn(|i| {
            let mixed = f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * fraction;
            mixed.round().clamp(0.0, 255.0) as u8
        }))
    }
}

/// Backgrounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Surface {
    /// Window and map background.
    pub canvas: Rgb,
    /// Docked panels, cards and the room floor.
    pub panel: Rgb,
    /// Information lists and other raised areas.
    pub raised: Rgb,
    /// Base colour of shadows (drawn mostly transparent).
    pub shadow: Rgb,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            canvas: Rgb::hex(0xf7fbff),
            panel: Rgb::hex(0xffffff),
            raised: Rgb::hex(0xeef5fd),
            shadow: Rgb::hex(0x002959),
        }
    }
}

/// Lines and outlines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Line {
    /// Hairlines, separators and the voxel grid.
    pub subtle: Rgb,
    /// Room outline.
    pub strong: Rgb,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            subtle: Rgb::hex(0xdce8f5),
            strong: Rgb::hex(0x0066cc),
        }
    }
}

/// Text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Text {
    /// Body text and titles.
    pub primary: Rgb,
    /// Labels, descriptions and inactive tabs.
    pub muted: Rgb,
    /// Text on filled primary and danger buttons.
    pub on_accent: Rgb,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            primary: Rgb::hex(0x173b5e),
            muted: Rgb::hex(0x4b6b8a),
            on_accent: Rgb::hex(0xffffff),
        }
    }
}

/// The primary blue and its tints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Accent {
    /// Selection, focus, primary buttons and panel titles.
    pub selection: Rgb,
    /// Segmented controls, soft buttons and normal chips.
    pub tint: Rgb,
    /// Pressed widgets and decorative fills.
    pub soft: Rgb,
}

impl Default for Accent {
    fn default() -> Self {
        Self {
            selection: Rgb::hex(0x0066cc),
            tint: Rgb::hex(0xeaf1ff),
            soft: Rgb::hex(0x7fb0e3),
        }
    }
}

/// Map markers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Marker {
    /// Access point diamonds.
    pub access_point: Rgb,
    /// Receiver triangles (multi-receiver layouts, PR #76).
    pub receiver: Rgb,
    /// The person position disc.
    pub person: Rgb,
}

impl Default for Marker {
    fn default() -> Self {
        Self {
            access_point: Rgb::hex(0x0066cc),
            receiver: Rgb::hex(0x0b2e59),
            person: Rgb::hex(0x0066cc),
        }
    }
}

/// Alarm priorities (see "Alarm priorities" in `docs/VIEWER.md`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Alarm {
    /// High priority: possible falls only.
    pub high: Rgb,
    /// Background of high-priority chips and flashing cards.
    pub high_soft: Rgb,
    /// Border of high-priority cards.
    pub high_line: Rgb,
    /// Medium priority: zone events.
    pub medium: Rgb,
    /// Low priority: technical conditions.
    pub low: Rgb,
}

impl Default for Alarm {
    fn default() -> Self {
        Self {
            high: Rgb::hex(0xcc2200),
            high_soft: Rgb::hex(0xffebee),
            high_line: Rgb::hex(0xffcdd2),
            medium: Rgb::hex(0x0066cc),
            low: Rgb::hex(0x4b6b8a),
        }
    }
}

/// Healthy states.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Status {
    /// Connected feed and healthy telemetry.
    pub ok: Rgb,
    /// Text for a missed latency target or a configuration problem.
    pub warning: Rgb,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            ok: Rgb::hex(0x0066cc),
            warning: Rgb::hex(0x885400),
        }
    }
}

/// Sizes in egui points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Size {
    /// Body text size; the other type steps scale from it.
    pub body: f32,
    /// Spacing unit; layouts use 0.5, 1, 1.5, 2 and 3 times it.
    pub spacing: f32,
    /// Corner radius of cards, buttons and windows.
    pub radius: f32,
    /// Width of the left information panel.
    pub left_panel_width: f32,
    /// Width of the right alert rail.
    pub right_panel_width: f32,
}

impl Default for Size {
    fn default() -> Self {
        Self {
            body: 14.0,
            spacing: 8.0,
            radius: 8.0,
            left_panel_width: 320.0,
            right_panel_width: 320.0,
        }
    }
}

/// Behaviour values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Behaviour {
    /// How often an unacknowledged high alarm flashes, in hertz.
    pub flash_hz: f32,
    /// Replace flashing with a steady outline.
    pub reduced_motion: bool,
    /// Time to transition panels, focus and controls. Zero for instant changes.
    pub motion_ms: u32,
    /// How many past positions each track trail keeps.
    pub trail_frames: u32,
    /// Time window the heatmap legend covers, in seconds.
    pub heatmap_window_s: f32,
    /// Heatmap opacity over the floor plan.
    pub heatmap_opacity: f32,
    /// Colormap for heatmaps.
    pub colormap: Colormap,
    /// Draw every Nth voxel grid line.
    pub grid_every: u32,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            flash_hz: 2.0,
            reduced_motion: false,
            motion_ms: 180,
            trail_frames: 30,
            heatmap_window_s: 60.0,
            heatmap_opacity: 0.75,
            colormap: Colormap::Blues,
            grid_every: 1,
        }
    }
}

/// Every colour, size, spacing and behaviour value the viewer uses.
///
/// Token names are `group.name`, for example `surface.canvas`, matching the
/// tables of the theme file.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    /// Backgrounds.
    pub surface: Surface,
    /// Lines and outlines.
    pub line: Line,
    /// Text.
    pub text: Text,
    /// The primary blue.
    pub accent: Accent,
    /// Map markers.
    pub marker: Marker,
    /// Alarm priorities.
    pub alarm: Alarm,
    /// Healthy states.
    pub status: Status,
    /// Sizes.
    pub size: Size,
    /// Behaviour values.
    pub behaviour: Behaviour,
}

/// Steps of the type scale, after the Figma design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeStep {
    /// Meta text, chips and section labels.
    Meta,
    /// Body text.
    Body,
    /// Section and small card headings.
    Section,
    /// Panel titles.
    Panel,
    /// Card titles.
    Card,
    /// Page titles and the care-alert pop-up.
    Page,
}

/// One contrast requirement and how the theme meets it.
#[derive(Clone, Debug, PartialEq)]
pub struct ContrastCheck {
    /// What is checked, for example "Body text on panel".
    pub label: &'static str,
    /// Measured contrast ratio.
    pub ratio: f64,
    /// Required ratio.
    pub minimum: f64,
}

impl ContrastCheck {
    /// Whether the ratio meets the requirement.
    pub fn passes(&self) -> bool {
        self.ratio >= self.minimum
    }
}

/// Why a theme could not be read or written.
#[derive(Debug)]
pub enum ThemeError {
    /// The file could not be read.
    Read(io::Error),
    /// The file is not a valid theme.
    Parse(toml::de::Error),
    /// A numeric token is outside its allowed range.
    OutOfRange {
        /// Token name.
        token: &'static str,
        /// Value found.
        value: f64,
        /// Allowed range.
        range: RangeInclusive<f64>,
    },
    /// The theme could not be turned into TOML.
    Serialize(toml::ser::Error),
    /// The file could not be written.
    Write(io::Error),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(err) => write!(f, "could not read the theme file: {err}"),
            Self::Parse(err) => write!(f, "{}", err.message()),
            Self::OutOfRange {
                token,
                value,
                range,
            } => write!(
                f,
                "{token} is {value}, outside {} to {}",
                range.start(),
                range.end()
            ),
            Self::Serialize(err) => write!(f, "could not write the theme as TOML: {err}"),
            Self::Write(err) => write!(f, "could not save the theme file: {err}"),
        }
    }
}

impl std::error::Error for ThemeError {}

fn check<T: Into<f64> + Copy>(
    token: &'static str,
    value: T,
    range: &RangeInclusive<T>,
) -> Result<(), ThemeError> {
    let (value, start, end) = (value.into(), (*range.start()).into(), (*range.end()).into());
    if value.is_finite() && (start..=end).contains(&value) {
        Ok(())
    } else {
        Err(ThemeError::OutOfRange {
            token,
            value,
            range: start..=end,
        })
    }
}

impl Theme {
    /// Parses a theme file. Missing tokens keep their defaults.
    ///
    /// # Errors
    ///
    /// Returns [ThemeError::Parse] for invalid TOML, unknown tokens or
    /// malformed colours, and [ThemeError::OutOfRange] for values outside
    /// [limits].
    pub fn from_toml(text: &str) -> Result<Self, ThemeError> {
        let theme: Self = toml::from_str(text).map_err(ThemeError::Parse)?;
        theme.validate()?;
        Ok(theme)
    }

    /// Writes the theme as TOML.
    ///
    /// # Errors
    ///
    /// Returns [ThemeError::Serialize] if the theme cannot be represented.
    pub fn to_toml(&self) -> Result<String, ThemeError> {
        toml::to_string_pretty(self).map_err(ThemeError::Serialize)
    }

    /// Checks every numeric token against [limits].
    ///
    /// # Errors
    ///
    /// Returns the first token outside its range.
    pub fn validate(&self) -> Result<(), ThemeError> {
        let (size, behaviour) = (&self.size, &self.behaviour);
        check("size.body", size.body, &limits::BODY)?;
        check("size.spacing", size.spacing, &limits::SPACING)?;
        check("size.radius", size.radius, &limits::RADIUS)?;
        check(
            "size.left_panel_width",
            size.left_panel_width,
            &limits::LEFT_PANEL,
        )?;
        check(
            "size.right_panel_width",
            size.right_panel_width,
            &limits::RIGHT_PANEL,
        )?;
        check("behaviour.flash_hz", behaviour.flash_hz, &limits::FLASH_HZ)?;
        check(
            "behaviour.motion_ms",
            behaviour.motion_ms,
            &limits::MOTION_MS,
        )?;
        check(
            "behaviour.trail_frames",
            behaviour.trail_frames,
            &limits::TRAIL_FRAMES,
        )?;
        check(
            "behaviour.heatmap_window_s",
            behaviour.heatmap_window_s,
            &limits::HEATMAP_WINDOW_S,
        )?;
        check(
            "behaviour.heatmap_opacity",
            behaviour.heatmap_opacity,
            &limits::HEATMAP_OPACITY,
        )?;
        check(
            "behaviour.grid_every",
            behaviour.grid_every,
            &limits::GRID_EVERY,
        )
    }

    /// Saves the theme to `path`. This is the only file the viewer writes.
    ///
    /// # Errors
    ///
    /// Returns an error if the theme is invalid or the file cannot be written.
    pub fn save(&self, path: &Path) -> Result<(), ThemeError> {
        self.validate()?;
        let text = format!(
            "# Local viewer theme. Not committed; delete it to return to the defaults.\n\
             # Written by the tuning panel (F12). See docs/VIEWER.md.\n\n{}",
            self.to_toml()?
        );
        fs::write(path, text).map_err(ThemeError::Write)
    }

    /// Every colour token with its name, for the tuning panel.
    pub fn colours_mut(&mut self) -> [(&'static str, &mut Rgb); 22] {
        let Self {
            surface,
            line,
            text,
            accent,
            marker,
            alarm,
            status,
            ..
        } = self;
        [
            ("surface.canvas", &mut surface.canvas),
            ("surface.panel", &mut surface.panel),
            ("surface.raised", &mut surface.raised),
            ("surface.shadow", &mut surface.shadow),
            ("line.subtle", &mut line.subtle),
            ("line.strong", &mut line.strong),
            ("text.primary", &mut text.primary),
            ("text.muted", &mut text.muted),
            ("text.on_accent", &mut text.on_accent),
            ("accent.selection", &mut accent.selection),
            ("accent.tint", &mut accent.tint),
            ("accent.soft", &mut accent.soft),
            ("marker.access_point", &mut marker.access_point),
            ("marker.receiver", &mut marker.receiver),
            ("marker.person", &mut marker.person),
            ("alarm.high", &mut alarm.high),
            ("alarm.high_soft", &mut alarm.high_soft),
            ("alarm.high_line", &mut alarm.high_line),
            ("alarm.medium", &mut alarm.medium),
            ("alarm.low", &mut alarm.low),
            ("status.ok", &mut status.ok),
            ("status.warning", &mut status.warning),
        ]
    }

    /// The WCAG 2.2 AA contrast requirements the palette must meet.
    pub fn contrast_checks(&self) -> Vec<ContrastCheck> {
        let (s, t, a, m, al) = (
            &self.surface,
            &self.text,
            &self.accent,
            &self.marker,
            &self.alarm,
        );
        let pairs = [
            ("Body text on panel", t.primary, s.panel, TEXT_CONTRAST),
            ("Body text on canvas", t.primary, s.canvas, TEXT_CONTRAST),
            ("Body text on raised", t.primary, s.raised, TEXT_CONTRAST),
            ("Muted text on panel", t.muted, s.panel, TEXT_CONTRAST),
            ("Muted text on canvas", t.muted, s.canvas, TEXT_CONTRAST),
            ("Muted text on raised", t.muted, s.raised, TEXT_CONTRAST),
            ("Muted text on tint", t.muted, a.tint, TEXT_CONTRAST),
            (
                "Warning on panel",
                self.status.warning,
                s.panel,
                TEXT_CONTRAST,
            ),
            (
                "Warning on raised",
                self.status.warning,
                s.raised,
                TEXT_CONTRAST,
            ),
            (
                "Warning on canvas",
                self.status.warning,
                s.canvas,
                TEXT_CONTRAST,
            ),
            ("Medium priority text", al.medium, s.panel, TEXT_CONTRAST),
            ("Low priority text", al.low, s.panel, TEXT_CONTRAST),
            (
                "Room edge on raised",
                self.line.strong,
                s.raised,
                GRAPHIC_CONTRAST,
            ),
            ("Accent text on panel", a.selection, s.panel, TEXT_CONTRAST),
            (
                "Accent text on raised",
                a.selection,
                s.raised,
                TEXT_CONTRAST,
            ),
            ("Accent text on tint", a.selection, a.tint, TEXT_CONTRAST),
            ("High alarm text on panel", al.high, s.panel, TEXT_CONTRAST),
            (
                "High alarm text on soft",
                al.high,
                al.high_soft,
                TEXT_CONTRAST,
            ),
            ("Low alarm text on raised", al.low, s.raised, TEXT_CONTRAST),
            (
                "Button text on accent",
                t.on_accent,
                a.selection,
                TEXT_CONTRAST,
            ),
            (
                "Button text on high alarm",
                t.on_accent,
                al.high,
                TEXT_CONTRAST,
            ),
            (
                "Status text on panel",
                self.status.ok,
                s.panel,
                TEXT_CONTRAST,
            ),
            (
                "Access point on floor",
                m.access_point,
                s.panel,
                GRAPHIC_CONTRAST,
            ),
            ("Receiver on floor", m.receiver, s.panel, GRAPHIC_CONTRAST),
            ("Person on floor", m.person, s.panel, GRAPHIC_CONTRAST),
            (
                "Track outline on floor",
                t.primary,
                s.panel,
                GRAPHIC_CONTRAST,
            ),
            (
                "Room outline on canvas",
                self.line.strong,
                s.canvas,
                GRAPHIC_CONTRAST,
            ),
            (
                "Medium alarm icon on tint",
                al.medium,
                a.tint,
                GRAPHIC_CONTRAST,
            ),
        ];
        pairs
            .into_iter()
            .map(|(label, fg, bg, minimum)| ContrastCheck {
                label,
                ratio: contrast(fg, bg),
                minimum,
            })
            .collect()
    }

    /// Text size of a type step, in points.
    pub fn text_size(&self, step: TypeStep) -> f32 {
        let ratio = match step {
            TypeStep::Meta => 13.0 / 14.0,
            TypeStep::Body => 1.0,
            TypeStep::Section => 16.0 / 14.0,
            TypeStep::Panel => 20.0 / 14.0,
            TypeStep::Card => 24.0 / 14.0,
            TypeStep::Page => 28.0 / 14.0,
        };
        (self.size.body * ratio).round()
    }

    /// Regular Inter at a type step.
    pub fn font(&self, step: TypeStep) -> egui::FontId {
        egui::FontId::proportional(self.text_size(step))
    }

    /// Semibold Inter at a type step, for titles and values.
    pub fn strong(&self, step: TypeStep) -> egui::FontId {
        egui::FontId::new(
            self.text_size(step),
            egui::FontFamily::Name(STRONG_FAMILY.into()),
        )
    }

    /// Monospace for live numbers, so digits do not jump.
    pub fn mono(&self) -> egui::FontId {
        egui::FontId::monospace((self.size.body * 0.95).round())
    }

    /// `steps` spacing units, in points.
    pub fn space(&self, steps: f32) -> f32 {
        self.size.spacing * steps
    }

    /// Duration in seconds. Reduced motion takes priority over custom timing.
    pub fn motion(&self) -> f32 {
        if self.behaviour.reduced_motion {
            0.0
        } else {
            self.behaviour.motion_ms as f32 / 1000.0
        }
    }

    /// Height of an action or map tool, independent of window scale.
    pub fn control(&self) -> f32 {
        (self.size.body + self.space(2.5)).clamp(32.0, 44.0)
    }

    /// Common inset for cards and panel content.
    pub fn inset(&self) -> f32 {
        self.space(2.5).clamp(12.0, 24.0)
    }

    /// A small shadow for the raised selection in a segmented control.
    pub fn control_shadow(&self) -> egui::Shadow {
        egui::Shadow {
            offset: [0, 1],
            blur: 3,
            spread: 0,
            color: self.surface.shadow.egui_alpha(28),
        }
    }

    /// Corner radius of cards, buttons and windows.
    pub fn radius(&self) -> egui::CornerRadius {
        egui::CornerRadius::same(self.size.radius.round().clamp(0.0, 255.0) as u8)
    }

    /// Soft card shadow (Figma: 0 8 24, 8 % opacity).
    pub fn card_shadow(&self) -> egui::Shadow {
        egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: self.surface.shadow.egui_alpha(20),
        }
    }

    /// Red shadow reserved for high-priority alerts (Figma: 0 4 12, 15 % opacity).
    pub fn danger_shadow(&self) -> egui::Shadow {
        egui::Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: self.alarm.high.egui_alpha(38),
        }
    }

    /// The egui style built from these tokens.
    pub fn egui_style(&self) -> egui::Style {
        use egui::{Stroke, TextStyle, style::WidgetVisuals};

        let mut style = egui::Style {
            visuals: egui::Visuals::light(),
            animation_time: self.motion(),
            ..Default::default()
        };
        style.text_styles = [
            (TextStyle::Small, self.font(TypeStep::Meta)),
            (TextStyle::Body, self.font(TypeStep::Body)),
            (TextStyle::Button, self.font(TypeStep::Body)),
            (TextStyle::Heading, self.strong(TypeStep::Panel)),
            (TextStyle::Monospace, self.mono()),
        ]
        .into();

        let unit = self.size.spacing;
        let spacing = &mut style.spacing;
        // Keep the last visible line legible and let the scroll thumb
        // indicate overflow instead of darkening the text.
        spacing.scroll.fade.strength = 0.0;
        spacing.item_spacing = egui::vec2(unit, unit * 0.75);
        spacing.button_padding = egui::vec2(unit * 1.5, unit * 0.5);
        // WCAG 2.2 (2.5.8): targets at least 24 x 24.
        spacing.interact_size.y = (self.size.body + self.space(1.5)).max(24.0);
        spacing.interact_size.x = spacing.interact_size.x.max(24.0);
        spacing.window_margin = egui::Margin::same((unit * 2.0) as i8);
        spacing.menu_margin = egui::Margin::same(unit as i8);

        let radius = self.radius();
        let visuals = &mut style.visuals;
        visuals.override_text_color = None;
        visuals.weak_text_color = Some(self.text.muted.egui());
        visuals.panel_fill = self.surface.panel.egui();
        visuals.window_fill = self.surface.panel.egui();
        visuals.extreme_bg_color = self.surface.canvas.egui();
        visuals.text_edit_bg_color = Some(self.surface.panel.egui());
        visuals.faint_bg_color = self.surface.raised.egui();
        visuals.code_bg_color = self.surface.raised.egui();
        visuals.window_stroke = Stroke::new(1.0, self.line.subtle.egui());
        visuals.window_corner_radius = radius;
        visuals.menu_corner_radius = radius;
        visuals.window_shadow = self.card_shadow();
        visuals.popup_shadow = egui::Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: self.surface.shadow.egui_alpha(20),
        };
        visuals.hyperlink_color = self.accent.selection.egui();
        visuals.warn_fg_color = self.status.warning.egui();
        visuals.error_fg_color = self.status.warning.egui();
        visuals.selection.bg_fill = self.accent.tint.egui();
        visuals.selection.stroke = Stroke::new(1.0, self.accent.selection.egui());
        visuals.slider_trailing_fill = true;
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

        let accent = self.accent.selection.egui();
        let widget = |fill: Rgb, weak: Rgb, stroke: Stroke, fg: Stroke, expansion| WidgetVisuals {
            bg_fill: fill.egui(),
            weak_bg_fill: weak.egui(),
            bg_stroke: stroke,
            corner_radius: radius,
            fg_stroke: fg,
            expansion,
        };
        let widgets = &mut visuals.widgets;
        widgets.noninteractive = widget(
            self.surface.panel,
            self.surface.panel,
            Stroke::new(1.0, self.line.subtle.egui()),
            Stroke::new(1.0, self.text.primary.egui()),
            0.0,
        );
        widgets.inactive = widget(
            self.line.subtle,
            self.accent.tint,
            Stroke::NONE,
            Stroke::new(1.0, accent),
            0.0,
        );
        widgets.hovered = widget(
            self.line.subtle,
            self.line.subtle,
            Stroke::new(1.0, accent),
            Stroke::new(1.5, accent),
            1.0,
        );
        widgets.active = widget(
            self.accent.soft,
            self.line.subtle,
            Stroke::new(1.0, accent),
            Stroke::new(2.0, accent),
            1.0,
        );
        widgets.open = widgets.hovered;
        style
    }
}

/// Inter (SIL OFL 1.1, `assets/fonts/`) first, with egui's default fonts as fallback.
pub fn font_definitions() -> egui::FontDefinitions {
    use egui::{FontData, FontFamily};

    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "Inter-Regular".into(),
        Arc::new(FontData::from_static(INTER_REGULAR)),
    );
    fonts.font_data.insert(
        STRONG_FAMILY.into(),
        Arc::new(FontData::from_static(INTER_SEMIBOLD)),
    );
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    let fallback = proportional.clone();
    proportional.insert(0, "Inter-Regular".into());
    let mut strong = vec![STRONG_FAMILY.to_owned()];
    strong.extend(fallback);
    fonts
        .families
        .insert(FontFamily::Name(STRONG_FAMILY.into()), strong);
    fonts
}

/// Reads the theme file. A missing file gives the defaults and no message; an
/// unreadable or invalid file gives the defaults and a message for the user.
pub fn load(path: &Path) -> (Theme, Option<String>) {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return (Theme::default(), None),
        Err(err) => {
            let message = format!(
                "{}: {}. Using the default theme.",
                path.display(),
                ThemeError::Read(err)
            );
            return (Theme::default(), Some(message));
        }
    };
    match Theme::from_toml(&text) {
        Ok(theme) => (theme, None),
        Err(err) => (
            Theme::default(),
            Some(format!(
                "{} is invalid: {err}. Using the default theme.",
                path.display()
            )),
        ),
    }
}

/// The theme file in use and any problem reading it.
#[derive(Resource, Debug, Clone)]
pub struct ThemeFile {
    /// Path of the local theme file.
    pub path: PathBuf,
    /// Shown in the top bar when the file could not be used.
    pub message: Option<String>,
}

/// Loads the theme and applies it to egui whenever it changes.
pub struct ThemePlugin {
    path: PathBuf,
}

impl ThemePlugin {
    /// Uses the theme file at `path` if it exists.
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

/// Whether egui has loaded the Inter fonts. egui loads fonts at the start of
/// the pass after `set_fonts`, so panels must wait one pass before using them.
#[derive(Resource, Debug, Default)]
pub struct FontsReady(pub bool);

/// Run condition: the Inter fonts are loaded.
pub fn fonts_ready(ready: Res<FontsReady>) -> bool {
    ready.0
}

/// Systems that apply the theme to egui. Panels run after this set.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ApplyTheme;

impl Plugin for ThemePlugin {
    fn build(&self, app: &mut App) {
        let (theme, message) = load(&self.path);
        if let Some(message) = &message {
            warn!("{message}");
        }
        app.insert_resource(theme)
            .insert_resource(ThemeFile {
                path: self.path.clone(),
                message,
            })
            .init_resource::<FontsReady>()
            .add_systems(EguiPrimaryContextPass, apply_to_egui.in_set(ApplyTheme));
    }
}

fn apply_to_egui(
    mut contexts: EguiContexts,
    theme: Res<Theme>,
    mut fonts: ResMut<FontsReady>,
    mut fonts_set: Local<bool>,
    mut applied: Local<Option<Theme>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if !*fonts_set {
        ctx.set_fonts(font_definitions());
        ctx.set_theme(egui::ThemePreference::Light);
        *fonts_set = true;
        // The new fonts take effect next pass; the style uses them, so wait too.
        return Ok(());
    }
    if !fonts.0 {
        fonts.0 = true;
    }
    if applied.as_ref() != Some(&*theme) {
        let style = theme.egui_style();
        ctx.all_styles_mut(|current| *current = style.clone());
        *applied = Some(theme.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_palette_meets_wcag_contrast() {
        let failures: Vec<_> = Theme::default()
            .contrast_checks()
            .into_iter()
            .filter(|check| !check.passes())
            .map(|check| format!("{} is {:.2}:1", check.label, check.ratio))
            .collect();
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    fn contrast_matches_known_values() {
        let black = Rgb::hex(0x000000);
        let white = Rgb::hex(0xffffff);
        assert!((contrast(black, white) - 21.0).abs() < 1e-9);
        assert!((contrast(white, white) - 1.0).abs() < 1e-9);
        // Figma's placeholder grey, replaced because it is below 4.5:1.
        assert!(contrast(Rgb::hex(0x828282), white) < TEXT_CONTRAST);
    }

    #[test]
    fn theme_round_trips_through_toml() {
        let mut theme = Theme::default();
        theme.alarm.high = Rgb::hex(0xaa0000);
        theme.behaviour.colormap = Colormap::Cividis;
        let text = theme.to_toml().unwrap();
        assert!(text.contains("high = \"#aa0000\""), "{text}");
        assert_eq!(Theme::from_toml(&text).unwrap(), theme);
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let theme =
            Theme::from_toml("[alarm]\nhigh = \"#AA0000\"\n\n[behaviour]\nreduced_motion = true\n")
                .unwrap();
        let mut expected = Theme::default();
        expected.alarm.high = Rgb::hex(0xaa0000);
        expected.behaviour.reduced_motion = true;
        assert_eq!(theme, expected);
        assert_eq!(Theme::from_toml("").unwrap(), Theme::default());
    }

    #[test]
    fn invalid_files_are_rejected() {
        for text in [
            "[alarm]\nhigh = \"red\"\n",
            "[alarm]\nhigh = \"#ff00\"\n",
            "[alarm]\nhigh = \"#+12345\"\n",
            "[alarm]\nhihg = \"#ff0000\"\n",
            "[size]\nbody = \"big\"\n",
            "not toml",
        ] {
            assert!(
                matches!(Theme::from_toml(text), Err(ThemeError::Parse(_))),
                "{text}"
            );
        }
        let err = Theme::from_toml("[behaviour]\nflash_hz = 5.0\n").unwrap_err();
        assert!(matches!(
            err,
            ThemeError::OutOfRange {
                token: "behaviour.flash_hz",
                ..
            }
        ));
        assert!(err.to_string().contains("outside 0.5 to 3"), "{err}");
    }

    #[test]
    fn load_falls_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("cc-viewer-theme-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing.toml");
        assert_eq!(load(&missing), (Theme::default(), None));

        let invalid = dir.join("invalid.toml");
        fs::write(&invalid, "[size]\nbody = 99.0\n").unwrap();
        let (theme, message) = load(&invalid);
        assert_eq!(theme, Theme::default());
        assert!(message.unwrap().contains("size.body"));

        let saved = dir.join("saved.toml");
        let mut custom = Theme::default();
        custom.size.body = 16.0;
        custom.save(&saved).unwrap();
        assert_eq!(load(&saved), (custom, None));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saving_an_invalid_theme_writes_nothing() {
        let path = std::env::temp_dir().join(format!("cc-viewer-bad-{}.toml", std::process::id()));
        let mut theme = Theme::default();
        theme.behaviour.flash_hz = 10.0;
        assert!(theme.save(&path).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn colormaps_interpolate_and_clamp() {
        for map in Colormap::ALL {
            let stops = map.stops();
            assert_eq!(map.sample(0.0), stops[0]);
            assert_eq!(map.sample(1.0), stops[stops.len() - 1]);
            assert_eq!(map.sample(-3.0), stops[0]);
            assert_eq!(map.sample(7.0), stops[stops.len() - 1]);
            assert_eq!(map.sample(f32::NAN), stops[0]);
        }
        // Halfway between the first two Blues stops.
        let between = Colormap::Blues.sample(0.5 / 8.0);
        assert_eq!(between, Rgb([235, 243, 251]));
    }

    #[test]
    fn mix_blends_towards_the_other_colour() {
        let (white, blue) = (Rgb::hex(0xffffff), Rgb::hex(0x0066cc));
        assert_eq!(white.mix(blue, 0.0), white);
        assert_eq!(white.mix(blue, 1.0), blue);
        assert_eq!(white.mix(blue, 0.5), Rgb([128, 179, 230]));
        assert_eq!(white.mix(blue, f32::NAN), white);
    }

    #[test]
    fn track_colours_cycle_through_okabe_ito() {
        assert_eq!(track_colour(0), track_colour(7));
        assert_ne!(track_colour(1), track_colour(2));
        assert_eq!(track_colour(1), Rgb::hex(0x56b4e9));
    }

    #[test]
    fn type_scale_follows_body_size() {
        let mut theme = Theme::default();
        let steps = [
            TypeStep::Meta,
            TypeStep::Body,
            TypeStep::Section,
            TypeStep::Panel,
            TypeStep::Card,
            TypeStep::Page,
        ];
        assert_eq!(
            steps.map(|s| theme.text_size(s)),
            [13.0, 14.0, 16.0, 20.0, 24.0, 28.0]
        );
        theme.size.body = 16.0;
        assert_eq!(theme.text_size(TypeStep::Panel), 23.0);
    }

    #[test]
    fn reduced_motion_disables_egui_transitions_too() {
        let mut theme = Theme::default();
        assert!(theme.egui_style().animation_time > 0.0);
        theme.behaviour.reduced_motion = true;
        assert_eq!(theme.egui_style().animation_time, 0.0);
    }

    #[test]
    fn style_uses_the_tokens() {
        let theme = Theme::default();
        let style = theme.egui_style();
        assert_eq!(style.visuals.panel_fill, theme.surface.panel.egui());
        assert_eq!(
            style.visuals.window_corner_radius,
            egui::CornerRadius::same(8)
        );
        assert!(style.spacing.interact_size.y >= 24.0);
        let fonts = font_definitions();
        assert_eq!(
            fonts.families[&egui::FontFamily::Proportional][0],
            "Inter-Regular"
        );
        assert!(
            fonts.families[&egui::FontFamily::Proportional].len() > 1,
            "fallback kept"
        );
    }
}
