//! Standalone PNG plots of signal history.

use std::f64::consts::PI;

use cc_core::CsiLayout;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use plotters::{prelude::*, style::register_font};

use crate::{SignalFrame, SignalFrameError};

/// A rejected history or failed PNG render.
#[derive(Debug, thiserror::Error)]
pub enum HeatmapError {
    /// Missing data, invalid link or unordered timestamps.
    #[error("{0}")]
    InvalidInput(&'static str),
    /// A capture does not match the layout.
    #[error(transparent)]
    Frame(#[from] SignalFrameError),
    /// The embedded font could not be loaded.
    #[error("could not register heatmap font")]
    Font,
    /// Drawing failed.
    #[error(transparent)]
    Draw(#[from] DrawingAreaErrorKind<<BitMapBackend<'static> as DrawingBackend>::ErrorType>),
    /// PNG encoding failed.
    #[error(transparent)]
    Encode(#[from] image::ImageError),
}

/// Returns a PNG of amplitude and phase for one zero-based TX/RX link.
/// Pass frames in increasing capture order. Use `wrapped_phase` for a fixed ±π scale.
pub fn render_heatmap<'a>(
    frames: impl IntoIterator<Item = &'a SignalFrame>,
    layout: &CsiLayout,
    tx: usize,
    rx: usize,
    title: &str,
    wrapped_phase: bool,
) -> Result<Vec<u8>, HeatmapError> {
    use HeatmapError::InvalidInput;
    const SIZE: (u32, u32) = (1280, 900);
    const FONT: &str = "Ubuntu";

    let tone_count = layout.subcarrier_indices.len();
    let frames: Vec<_> = frames.into_iter().collect();
    if frames.is_empty() || tone_count == 0 || tx >= layout.tx_count || rx >= layout.rx_count {
        return Err(InvalidInput(
            "expected a nonempty history and a valid TX/RX link",
        ));
    }
    for frame in &frames {
        frame.validate_for(layout)?;
    }
    let start = (tx * layout.rx_count + rx) * tone_count;
    let link = start..start + tone_count;
    let origin = frames[0].captured_at_ns();
    let times: Vec<_> = frames
        .iter()
        .map(|f| (i128::from(f.captured_at_ns()) - i128::from(origin)) as f64 / 1e6)
        .collect();
    let mut edges = vec![0.0];
    for pair in times.windows(2) {
        if pair[0] >= pair[1] {
            return Err(InvalidInput("capture times must increase"));
        }
        edges.push(pair[0].midpoint(pair[1]));
    }
    let last = times.len() - 1;
    edges.push(if last == 0 {
        0.5
    } else {
        2.0 * times[last] - edges[last]
    });
    edges[0] = -edges[1];

    register_font(FONT, FontStyle::Normal, epaint_default_fonts::UBUNTU_LIGHT)
        .map_err(|_| HeatmapError::Font)?;
    let mut pixels = vec![255; (SIZE.0 * SIZE.1 * 3) as usize];
    {
        let canvas = BitMapBackend::with_buffer(&mut pixels, SIZE).into_drawing_area();
        let heading = format!("{title}  |  TX {tx} / RX {rx}  |  Grey = missing");
        let panels = canvas.titled(&heading, (FONT, 28))?.split_evenly((2, 1));
        for (i, label) in ["Amplitude", "Phase (rad)"].into_iter().enumerate() {
            let samples = frames.iter().map(|frame| {
                let values = if i == 0 {
                    frame.amplitudes()
                } else {
                    frame.phases()
                };
                &values[link.clone()]
            });
            let (mut low, mut high) = samples
                .clone()
                .flatten()
                .flatten()
                .filter(|x| x.is_finite())
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| {
                    (lo.min(x), hi.max(x))
                });
            if i == 1 && wrapped_phase {
                (low, high) = (-PI, PI);
            } else if low < 0.0 {
                high = high.max(-low);
                low = -high;
            } else if low >= high {
                (low, high) = (0.0, high.max(1.0));
            }
            let colour = |x: f64| {
                ViridisRGB
                    .get_color(((x - low) / (high - low)).clamp(0.0, 1.0))
                    .filled()
            };
            let (plot, key) = panels[i].split_horizontally(SIZE.0 - 120);
            // Use half-row units so even coordinates are edges and odd ones are tick centres.
            let ticks = (0..tone_count)
                .step_by(tone_count.div_ceil(10))
                .map(|index| 2 * index + 1)
                .collect();
            let mut chart = ChartBuilder::on(&plot)
                .caption(label, (FONT, 23))
                .margin(12)
                .x_label_area_size(50)
                .y_label_area_size(75)
                .build_cartesian_2d(
                    edges[0]..edges[frames.len()],
                    (0..2 * tone_count).with_key_points(ticks),
                )?;
            for (row, t) in samples.zip(edges.windows(2)) {
                chart.draw_series(row.iter().enumerate().map(|(index, value)| {
                    let y = 2 * index;
                    let style = value
                        .filter(|x| x.is_finite())
                        .map_or(RGBColor(205, 210, 215).filled(), colour);
                    Rectangle::new([(t[0], y), (t[1], y + 2)], style)
                }))?;
            }
            chart
                .configure_mesh()
                .disable_mesh()
                .label_style((FONT, 16))
                .x_desc("Time from first capture (ms)")
                .y_desc("Subcarrier position in frame")
                .y_label_formatter(&|y| (y / 2).to_string())
                .draw()?;
            let mut bar = ChartBuilder::on(&key)
                .margin_top(45)
                .margin_bottom(62)
                .right_y_label_area_size(85)
                .build_cartesian_2d(0..1, low..high)?;
            bar.draw_series((0..128).map(|k| {
                let step = (high - low) / 128.0;
                let y = low + f64::from(k) * step;
                Rectangle::new([(0, y), (1, y + step)], colour(y))
            }))?;
            bar.configure_mesh()
                .disable_mesh()
                .disable_x_axis()
                .label_style((FONT, 15))
                .draw()?;
        }
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&pixels, SIZE.0, SIZE.1, ExtendedColorType::Rgb8)?;
    Ok(png)
}
