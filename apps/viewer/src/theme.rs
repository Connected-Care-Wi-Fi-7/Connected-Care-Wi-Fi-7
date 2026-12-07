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

