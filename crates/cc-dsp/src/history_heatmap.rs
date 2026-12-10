use std::{error::Error, f64::consts::PI, io, ops::Range};

use cc_core::CsiLayout;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use plotters::{coord::Shift, prelude::*, style::register_font};

use crate::SignalFrame;

const SIZE: (u32, u32) = (1440, 1000);
const FONT: &str = "Ubuntu";
const MISSING: RGBColor = RGBColor(206, 212, 220);

type PlotResult<T> = Result<T, Box<dyn Error>>;
type Canvas<'a> = DrawingArea<BitMapBackend<'a>, Shift>;

/// Encodes paired amplitude and phase heatmaps for one TX/RX link as a PNG.
///
/// Frames are borrowed in capture order. Supply the stage title and mark
/// wrapped phase to fix its colour scale at −π to +π with distinct endpoints.
pub(crate) fn render_heatmap<'a>(
    frames: impl IntoIterator<Item = &'a SignalFrame>,
    layout: &CsiLayout,
    tx: usize,
    rx: usize,
    stage_title: &str,
    wrapped_phase: bool,
) -> PlotResult<Vec<u8>> {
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

    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&pixels, SIZE.0, SIZE.1, ExtendedColorType::Rgb8)?;
    Ok(png)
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

fn draw_panel(
    area: &Canvas<'_>,
    time_edges: &[f64],
    tones: &[i32],
    panel: &Panel,
) -> PlotResult<()> {
    let (plot, legend) = area.split_horizontally(area.dim_in_pixel().0 - 155);
    let time_range = time_edges[0]..time_edges[time_edges.len() - 1];
    let tone_range = (f64::from(tones[0]) - 0.5)..(f64::from(tones[tones.len() - 1]) + 0.5);
    let mut chart = ChartBuilder::on(&plot)
        .caption(panel.title, (FONT, 26))
        .margin(12)
        .margin_right(24)
        .x_label_area_size(52)
        .y_label_area_size(80)
        .build_cartesian_2d(time_range, tone_range)?;

    let cells = panel
        .values
        .chunks_exact(tones.len())
        .zip(time_edges.windows(2));
    for (samples, edges) in cells {
        chart.draw_series(tones.iter().zip(samples).map(|(&tone, &sample)| {
            let tone = f64::from(tone);
            Rectangle::new(
                [(edges[0], tone - 0.5), (edges[1], tone + 0.5)],
                panel.colour(sample).filled(),
            )
        }))?;
    }
    chart
        .configure_mesh()
        .disable_mesh()
        .x_desc("Capture time (ms)")
        .y_desc("OFDM subcarrier index")
        .axis_desc_style((FONT, 19))
        .label_style((FONT, 16))
        .x_labels(8)
        .y_labels(7)
        .y_label_formatter(&|tone| format!("{tone:.0}"))
        .draw()?;

    draw_colour_key(&legend, panel)
}

fn draw_colour_key(area: &Canvas<'_>, panel: &Panel) -> PlotResult<()> {
    let mut key = ChartBuilder::on(area)
        .caption(panel.units, (FONT, 17))
        .margin_top(43)
        .margin_bottom(70)
        .margin_left(12)
        .margin_right(63)
        .right_y_label_area_size(57)
        .build_cartesian_2d(0..1, panel.range.clone())?;
    let bottom = panel.range.start;
    let step = (panel.range.end - bottom) / 128.0;
    key.draw_series((0..128).map(|index| {
        let low = bottom + step * f64::from(index);
        let high = low + step;
        Rectangle::new(
            [(0, low), (1, high)],
            panel.colour(Some(low.midpoint(high))).filled(),
        )
    }))?;
    key.configure_mesh()
        .disable_mesh()
        .disable_x_axis()
        .y_labels(5)
        .label_style((FONT, 15))
        .draw()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProcessAndPlotError, SignalSession, process_and_plot_frame, process_frame};
    use cc_core::{ComplexCsi, CsiFrame, CsiTensor};
    use rand::{RngExt, SeedableRng, rngs::SmallRng};
    use rand_distr::{Distribution, Normal};
    use std::{
        env,
        f64::consts::TAU,
        fs,
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    const CAPTURES: usize = 160;
    const SEED: u64 = 42;
    const MISSING_PROBABILITY: f64 = 0.005;
    const SPIKE_PROBABILITY: f64 = 0.008;
    const SPIKE_AMPLITUDE: f64 = 0.75;

    fn synthetic_session(
        output_dir: &Path,
        tx: usize,
        rx: usize,
    ) -> (SignalSession, Vec<Vec<usize>>) {
        // Model a 2×2 radio with 64 active tones around the DC gap.
        let layout = CsiLayout {
            tx_count: 2,
            rx_count: 2,
            subcarrier_indices: (-32..=32).filter(|&tone| tone != 0).collect(),
        };
        // Use one seeded stream for dropouts, noise, and interference spikes.
        let mut rng = SmallRng::seed_from_u64(SEED);
        // Model receiver noise as zero-mean Gaussian noise in each component.
        let noise = Normal::new(0.0, 0.012).unwrap();
        // Retain every capture for plotting and record the injected spike positions.
        let mut session = SignalSession::new(&layout, CAPTURES);
        let mut spikes_by_capture = Vec::new();
        for capture in 0..CAPTURES {
            let (frame, spikes) = synthetic_capture(&layout, capture, &mut rng, &noise);
            if capture == CAPTURES - 1 {
                let timestamp = frame.captured_at_ns;
                let processed =
                    process_and_plot_frame(frame, &mut session, tx, rx, output_dir).unwrap();
                assert_eq!(processed.captured_at_ns, timestamp);
            } else {
                process_frame(frame, &mut session).unwrap();
            }
            spikes_by_capture.push(spikes);
        }
        (session, spikes_by_capture)
    }

    fn synthetic_capture(
        layout: &CsiLayout,
        capture: usize,
        rng: &mut SmallRng,
        noise: &Normal<f64>,
    ) -> (CsiFrame, Vec<usize>) {
        // Model nominal 100 Hz captures with small variations in timing.
        let captured_at_ns = capture as u64 * 10_000_000 + (capture as u64 % 7) * 150_000;
        // Use seconds for the phase rates and the motion envelope.
        let time = captured_at_ns as f64 / 1_000_000_000.0;
        // Store coefficients in tensor order and track which slots received spikes.
        let mut samples = Vec::new();
        let mut spikes = Vec::new();

        // Visit each TX/RX link and its tones in tensor order.
        for link in 0..layout.tx_count * layout.rx_count {
            for &tone in &layout.subcarrier_indices {
                // Model an occasional unavailable CSI measurement.
                if rng.random_bool(MISSING_PROBABILITY) {
                    samples.push(None);
                    continue;
                }
                // Express the tone's frequency offset as a fraction of the outermost offset.
                let frequency = f64::from(tone) / 32.0;
                // Give each antenna pair a different reflection phase.
                let link_offset = link as f64 * 0.3;
                // A fixed reflected path has phase that varies with tone but is stable in time.
                let static_angle = TAU * frequency * 0.60 + link_offset;
                // A moving reflection rotates over time at a slightly different rate per tone.
                let moving_angle = TAU * (time * (2.0 + frequency * 0.45)) + link_offset;
                // Fade the moving reflection in and out over the capture.
                let moving_strength = 0.18 * (PI * time / 1.6).sin().powi(2);
                // Draw independent receiver noise for the real and imaginary components.
                let real_noise = noise.sample(rng);
                let imaginary_noise = noise.sample(rng);
                // Model impulsive interference as a rare positive jump in the real component.
                let spike = if rng.random_bool(SPIKE_PROBABILITY) {
                    spikes.push(samples.len());
                    SPIKE_AMPLITUDE
                } else {
                    0.0
                };
                // Combine the direct path, reflected paths, noise, and any interference.
                let real = 1.0
                    + 0.32 * static_angle.cos()
                    + moving_strength * moving_angle.cos()
                    + real_noise
                    + spike;
                let imaginary = 0.32 * static_angle.sin()
                    + moving_strength * moving_angle.sin()
                    + imaginary_noise;
                // Simulate common phase drift over time and a linear bias across tones.
                let phase_bias = time * 4.0 + frequency * 1.6;
                // Rotate the complex signal by that bias while preserving its magnitude.
                let (sin, cos) = phase_bias.sin_cos();
                samples.push(Some(ComplexCsi {
                    real: real * cos - imaginary * sin,
                    imaginary: real * sin + imaginary * cos,
                }));
            }
        }

        // Assemble one timestamped capture with the coefficients in the expected tensor shape.
        let frame = CsiFrame {
            captured_at_ns,
            csi: CsiTensor::new(layout, samples).unwrap(),
        };
        (frame, spikes)
    }

    fn assert_hampel_reduces_spikes(
        session: &SignalSession,
        spikes_by_capture: &[Vec<usize>],
        tx: usize,
        rx: usize,
    ) {
        let layout = session.layout();
        let tones = layout.subcarrier_indices.len();
        let first_sample = (tx * layout.rx_count + rx) * tones;
        let link_samples = first_sample..first_sample + tones;
        let before = session.phase_residuals.read_frames();
        let after = session.hampel_filtered.read_frames();
        let mut injected = 0;
        let mut reduced = 0;

        // Measure only the plotted link after the Hampel window has warmed up.
        for (capture, spikes) in spikes_by_capture
            .iter()
            .enumerate()
            .skip(session.hampel_config.window_size - 1)
        {
            for &sample in spikes.iter().filter(|sample| link_samples.contains(sample)) {
                injected += 1;
                let raw = before[capture].amplitudes[sample].unwrap();
                let filtered = after[capture].amplitudes[sample].unwrap();
                if raw - filtered > SPIKE_AMPLITUDE / 2.0 {
                    reduced += 1;
                }
            }
        }
        assert!(injected >= 20, "Only {injected} spikes in the plotted link");
        assert!(
            reduced * 5 >= injected * 4,
            "Hampel reduced {reduced} of {injected} spikes"
        );
        println!("Hampel reduced {reduced} of {injected} spikes on TX {tx} / RX {rx}");
    }

    #[test]
    fn writes_heatmaps_for_every_dsp_stage() -> PlotResult<()> {
        let wrapped_phase = Panel::new("Phase", "Phase (rad)", Vec::new(), true);
        assert_ne!(
            wrapped_phase.colour(Some(-PI)),
            wrapped_phase.colour(Some(PI))
        );

        let (tx, rx) = (0, 1);
        let input_plot = format!("01-input-tx{tx}-rx{rx}.png");
        let other_link_plot = "01-input-tx1-rx0.png";
        let unrelated_file = "notes/readme.txt";
        let configured_output = env::var_os("CC_DSP_HEATMAP_OUTPUT_DIR");
        let temporary = configured_output.is_none();
        let output = if let Some(path) = configured_output {
            PathBuf::from(path)
        } else {
            let run = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let directory = env::temp_dir().join(format!("cc-dsp-{}-{run}", std::process::id()));
            fs::create_dir(&directory)?;
            fs::write(directory.join(&input_plot), b"old input plot")?;
            fs::write(directory.join(other_link_plot), b"other link plot")?;
            fs::create_dir(directory.join("notes"))?;
            fs::write(directory.join(unrelated_file), b"keep these notes")?;
            directory
        };
        let (mut session, spikes_by_capture) = synthetic_session(&output, tx, rx);
        assert_hampel_reduces_spikes(&session, &spikes_by_capture, tx, rx);
        let stages = [
            ("01-input", &session.inputs),
            ("02-subcarriers", &session.unwrapped_subcarriers),
            ("03-temporal", &session.unwrapped_frames),
            ("04-phase-residuals", &session.phase_residuals),
            ("05-hampel", &session.hampel_filtered),
            ("06-wavelet", &session.wavelet_denoised),
            ("07-background", &session.background_removed),
        ];

        for (name, buffer) in stages {
            assert_eq!(buffer.read_frames().len(), CAPTURES);
            let path = output.join(format!("{name}-tx{tx}-rx{rx}.png"));
            let png = image::ImageReader::open(path)?.with_guessed_format()?;
            assert_eq!(png.format(), Some(image::ImageFormat::Png));
            assert_eq!(png.into_dimensions()?, SIZE);
        }
        let first_plot = output.join(input_plot);
        let previous_png = fs::read(&first_plot)?;
        let latest = session.inputs.read_back().unwrap();
        let duplicate = CsiFrame {
            captured_at_ns: latest.captured_at_ns,
            csi: CsiTensor::new(session.layout(), vec![None; latest.amplitudes.len()])?,
        };
        let result = process_and_plot_frame(duplicate, &mut session, tx, rx, &output);
        assert!(matches!(result, Err(ProcessAndPlotError::Plotting { .. })));
        assert_eq!(fs::read(&first_plot)?, previous_png);

        if temporary {
            assert_eq!(fs::read(output.join(other_link_plot))?, b"other link plot");
            assert_eq!(fs::read(output.join(unrelated_file))?, b"keep these notes");
            fs::remove_dir_all(output)?;
        }
        Ok(())
    }
}
