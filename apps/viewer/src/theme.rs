//! Design tokens for the viewer: every colour, size, spacing and behaviour value.
//!
//! The defaults are the Connected Care Figma design (ADR 0006). An optional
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

    /// The colour with an alpha (0 transparent, 255 opaque) for egui.
    pub fn egui_alpha(self, alpha: u8) -> egui::Color32 {
        let [r, g, b] = self.0;
        egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
    }

    /// The colour for Bevy materials and gizmos.
    pub fn bevy(self) -> Color {
        let [r, g, b] = self.0;
        Color::srgb_u8(r, g, b)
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

