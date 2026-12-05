use std::{error::Error, f64::consts::PI, io, ops::Range, path::Path};

use cc_core::CsiLayout;
use plotters::{coord::Shift, prelude::*, style::register_font};

use crate::SignalFrame;

const SIZE: (u32, u32) = (1440, 1000);
const FONT: &str = "Ubuntu";
const MISSING: RGBColor = RGBColor(206, 212, 220);

type PlotResult<T> = Result<T, Box<dyn Error>>;
type Canvas<'a> = DrawingArea<BitMapBackend<'a>, Shift>;

/// Writes paired amplitude and phase heatmaps for one TX/RX link.
///
/// Frames are borrowed in capture order. Supply the stage title and mark
/// wrapped phase to fix its colour scale at −π to +π with distinct endpoints.
pub(crate) fn plot_heatmap<'a>(
    frames: impl IntoIterator<Item = &'a SignalFrame>,
    layout: &CsiLayout,
    tx: usize,
    rx: usize,
    stage_title: &str,
    wrapped_phase: bool,
    path: &Path,
) -> PlotResult<()> {
    let frames: Vec<_> = frames.into_iter().collect();
    if frames.is_empty() || layout.subcarrier_indices.is_empty() {
        return Err(
            io::Error::new(io::ErrorKind::InvalidInput, "No captures or tones to plot").into(),
        );
    }
    if tx >= layout.tx_count || rx >= layout.rx_count {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TX/RX link is outside the layout",
        )
        .into());
    }
    for frame in &frames {
        frame.validate_for(layout).map_err(io::Error::other)?;
    }

    let time_edges = capture_time_edges(&frames)?;
    let tones = &layout.subcarrier_indices;
    let start = (tx * layout.rx_count + rx) * tones.len();
    let link = start..start + tones.len();
    let amplitudes = frames
        .iter()
        .flat_map(|frame| frame.amplitudes[link.clone()].iter().copied())
        .collect();
    let phases = frames
        .iter()
        .flat_map(|frame| frame.phases[link.clone()].iter().copied())
        .collect();
    let amplitude = Panel::new("Amplitude", "Linear amplitude", amplitudes, false);
    let phase_units = if wrapped_phase {
        "Phase (±π rad)"
    } else {
        "Phase (rad)"
    };
    let phase = Panel::new("Phase", phase_units, phases, wrapped_phase);

    register_font(FONT, FontStyle::Normal, epaint_default_fonts::UBUNTU_LIGHT)
        .map_err(|_| io::Error::other("Could not load the heatmap font"))?;
    let mut pixels = vec![0; SIZE.0 as usize * SIZE.1 as usize * 3];
    {
        let canvas = BitMapBackend::with_buffer(&mut pixels, SIZE).into_drawing_area();
        canvas.fill(&WHITE)?;
        let title = format!("{stage_title} | TX {tx} / RX {rx}");
        let content = canvas.margin(22, 18, 22, 22).titled(&title, (FONT, 34))?;
        let (plots, footer) = content.split_vertically(content.dim_in_pixel().1 - 30);
        let panels = plots.split_evenly((2, 1));
        draw_panel(&panels[0], &time_edges, tones, &amplitude)?;
        draw_panel(&panels[1], &time_edges, tones, &phase)?;
        footer.draw(&Rectangle::new([(72, 6), (89, 23)], MISSING.filled()))?;
        footer.draw(&Text::new("Unavailable sample", (100, 4), (FONT, 18)))?;
        canvas.present()?;
    }

    image::save_buffer_with_format(
        path,
        &pixels,
        SIZE.0,
        SIZE.1,
        image::ColorType::Rgb8,
        image::ImageFormat::Png,
    )?;
    Ok(())
}

fn capture_time_edges(frames: &[&SignalFrame]) -> PlotResult<Vec<f64>> {
    let times: Vec<_> = frames
        .iter()
        .map(|frame| frame.captured_at_ns as f64 / 1_000_000.0)
        .collect();
    if times.len() == 1 {
        return Ok(vec![times[0] - 0.5, times[0] + 0.5]);
    }

    let mut midpoints = Vec::with_capacity(times.len() + 1);
    let first_half_step = (times[1] - times[0]) / 2.0;
    midpoints.push(times[0] - first_half_step);
    for pair in times.windows(2) {
        if pair[0] >= pair[1] {
            return Err(
                io::Error::new(io::ErrorKind::InvalidInput, "Capture times must increase").into(),
            );
        }
        midpoints.push(pair[0].midpoint(pair[1]));
    }
    let last = times.len() - 1;
    let last_half_step = (times[last] - times[last - 1]) / 2.0;
    midpoints.push(times[last] + last_half_step);
    Ok(midpoints)
}

enum Palette {
    Sequential,
    Diverging,
}

struct Panel {
    title: &'static str,
    units: &'static str,
    values: Vec<Option<f64>>,
    range: Range<f64>,
    palette: Palette,
}

impl Panel {
    fn new(
        title: &'static str,
        units: &'static str,
        values: Vec<Option<f64>>,
        wrapped: bool,
    ) -> Self {
        let mut finite = values
            .iter()
            .flatten()
            .copied()
            .filter(|value| value.is_finite());
        let first = finite.next().unwrap_or(0.0);
        let (min, max) = finite.fold((first, first), |(min, max), value| {
            (min.min(value), max.max(value))
        });
        let (range, palette) = if wrapped {
            (-PI..PI, Palette::Diverging)
        } else if min < 0.0 {
            let extent = min.abs().max(max.abs());
            (-extent..extent, Palette::Diverging)
        } else if min == max {
            let padding = (min * 0.05).max(0.01);
            ((min - padding).max(0.0)..max + padding, Palette::Sequential)
        } else {
            (min..max, Palette::Sequential)
        };
        Self {
            title,
            units,
            values,
            range,
            palette,
        }
    }

    fn colour(&self, value: Option<f64>) -> RGBAColor {
        let Some(value) = value.filter(|value| value.is_finite()) else {
            return MISSING.to_rgba();
        };
        let fraction =
            ((value - self.range.start) / (self.range.end - self.range.start)).clamp(0.0, 1.0);
        match self.palette {
            Palette::Sequential => ViridisRGB.get_color(fraction).to_rgba(),
            Palette::Diverging => {
                let hue = if fraction < 0.5 { 0.61 } else { 0.01 };
                let strength = (2.0 * fraction - 1.0).abs();
                HSLColor(hue, 0.78, 0.97 - 0.55 * strength).to_rgba()
            }
        }
    }
}

