use cc_core::{CsiFrame, CsiLayout, ProcessedFrame};

#[cfg(feature = "history-heatmap")]
use std::{
    env,
    error::Error,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(feature = "history-heatmap")]
use crate::history_heatmap::render_heatmap;
use crate::{
    ProcessedFrameExt, SignalFrame, SignalSession, hampel_filter, remove_background,
    remove_linear_offset, unwrap_over_frames, unwrap_over_subcarriers, wavelet_denoise,
};

#[cfg(feature = "history-heatmap")]
static HEATMAP_DIRECTORY_UPDATE: Mutex<()> = Mutex::new(());

/// Creates a DSP session with its own layout and bounded stage histories.
pub fn create_session(layout: &CsiLayout, history_length: usize) -> SignalSession {
    SignalSession::new(layout, history_length)
}

/// Consumes a raw CSI frame and returns an owned processed frame.
///
/// Reuse the session for captures in order with the same layout.
pub fn process_frame(
    frame: CsiFrame,
    session: &mut SignalSession,
) -> Result<ProcessedFrame, &'static str> {
    // pushing to history is always one stage delayed
    // this is because the next stage may need the history of the previous stage without the newest frame

    let mut frame = SignalFrame::from_csi_frame(&session.layout, &frame)?;
    session.inputs.push_copy(&frame);

    unwrap_over_subcarriers(&mut frame, session);
    let unwrap_subcarriers = frame.clone();

    unwrap_over_frames(&mut frame, session);
    let unwrap_frames = frame.clone();
    session
        .unwrapped_subcarriers
        .push_snapshot(unwrap_subcarriers);

    remove_linear_offset(&mut frame, session);
    let residuals = frame.clone();
    session.unwrapped_frames.push_snapshot(unwrap_frames);

    hampel_filter(&mut frame, session);
    let hampel_filtered = frame.clone();
    session.phase_residuals.push_snapshot(residuals);

    wavelet_denoise(&mut frame, session);
    let denoised = frame.clone();
    session.hampel_filtered.push_snapshot(hampel_filtered);

    remove_background(&mut frame, session);
    session.background_removed.push_copy(&frame);
    session.wavelet_denoised.push_copy(&denoised);

    ProcessedFrame::from_signal_frame(&session.layout, &frame, &denoised.amplitudes)
}

/// A processing or PNG export failure from [`process_and_plot_frame`].
#[cfg(feature = "history-heatmap")]
#[derive(Debug, thiserror::Error)]
pub enum ProcessAndPlotError {
    /// The pipeline could not process the CSI frame.
    #[error("CSI processing failed: {0}")]
    Processing(&'static str),
    /// Processing succeeded and the output is available for downstream use.
    #[error("Heatmap export failed: {source}")]
    Plotting {
        /// The processed frame from the successful DSP pass.
        frame: ProcessedFrame,
        /// The rendering or file-system error.
        #[source]
        source: Box<dyn Error>,
    },
}

/// Consumes a CSI frame and exports the retained stage history for a TX/RX link.
///
/// Requires the `history-heatmap` feature and nonzero session history. Once all
/// plots are rendered, clears `output_dir` and writes one PNG per stage.
/// Use a dedicated output directory because existing contents are removed.
/// The returned frame is owned. On an export failure it is available in the error.
#[cfg(feature = "history-heatmap")]
pub fn process_and_plot_frame(
    frame: CsiFrame,
    session: &mut SignalSession,
    tx: usize,
    rx: usize,
    output_dir: &Path,
) -> Result<ProcessedFrame, ProcessAndPlotError> {
    let frame = process_frame(frame, session).map_err(ProcessAndPlotError::Processing)?;
    match plot_stage_heatmaps(session, tx, rx, output_dir) {
        Ok(()) => Ok(frame),
        Err(source) => Err(ProcessAndPlotError::Plotting { frame, source }),
    }
}

#[cfg(feature = "history-heatmap")]
fn plot_stage_heatmaps(
    session: &SignalSession,
    tx: usize,
    rx: usize,
    output_dir: &Path,
) -> Result<(), Box<dyn Error>> {
    if tx >= session.layout.tx_count || rx >= session.layout.rx_count {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TX/RX link is outside the layout",
        )
        .into());
    }
    if session.inputs.read_frames().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Heatmaps require a nonzero session history",
        )
        .into());
    }
    let stages = [
        ("01-input", "Input CSI", &session.inputs, true),
        (
            "02-subcarriers",
            "Subcarrier unwrapping",
            &session.unwrapped_subcarriers,
            false,
        ),
        (
            "03-temporal",
            "Temporal unwrapping",
            &session.unwrapped_frames,
            false,
        ),
        (
            "04-phase-residuals",
            "Linear phase offset removed",
            &session.phase_residuals,
            false,
        ),
        (
            "05-hampel",
            "Hampel filtering",
            &session.hampel_filtered,
            false,
        ),
        (
            "06-wavelet",
            "Haar wavelet denoising",
            &session.wavelet_denoised,
            false,
        ),
        (
            "07-background",
            "Background subtraction",
            &session.background_removed,
            false,
        ),
    ];
    let mut plots = Vec::with_capacity(stages.len());
    for (name, title, buffer, wrapped) in stages {
        let png = render_heatmap(
            buffer.read_frames(),
            &session.layout,
            tx,
            rx,
            title,
            wrapped,
        )?;
        plots.push((format!("{name}-tx{tx}-rx{rx}.png"), png));
    }

    let _update = HEATMAP_DIRECTORY_UPDATE
        .lock()
        .map_err(|_| io::Error::other("Heatmap directory update lock was poisoned"))?;
    let output_dir = clear_heatmap_directory(output_dir)?;
    for (name, png) in plots {
        fs::write(output_dir.join(name), png)?;
    }
    Ok(())
}

#[cfg(feature = "history-heatmap")]
fn clear_heatmap_directory(output_dir: &Path) -> io::Result<PathBuf> {
    let output_dir: PathBuf = output_dir.components().collect();
    fs::create_dir_all(&output_dir)?;
    if output_dir.symlink_metadata()?.is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Heatmap output path is a symbolic link",
        ));
    }
    let output_dir = output_dir.canonicalize()?;
    if env::current_dir()?.canonicalize()?.starts_with(&output_dir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The heatmap output path is the working directory or one of its ancestors",
        ));
    }
    for entry in fs::read_dir(&output_dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(output_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::{ComplexCsi, CsiTensor};

    const PHASE_RESIDUALS: [f64; 4] = [0.25, -0.25, -0.25, 0.25];

    fn capture(
        layout: &CsiLayout,
        captured_at_ns: u64,
        phase_offset: f64,
        amplitudes: [f64; 4],
    ) -> CsiFrame {
        let samples = layout
            .subcarrier_indices
            .iter()
            .zip(PHASE_RESIDUALS)
            .zip(amplitudes)
            .map(|((&tone, residual), amplitude)| {
                let phase = phase_offset + 0.75 * f64::from(tone) + residual;
                Some(ComplexCsi {
                    real: amplitude * phase.cos(),
                    imaginary: amplitude * phase.sin(),
                })
            })
            .collect();
        CsiFrame {
            captured_at_ns,
            csi: CsiTensor::new(layout, samples).unwrap(),
        }
    }

    #[test]
    fn returns_denoised_amplitudes_and_signed_residuals() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-3, -1, 1, 3],
        };
        let mut session = create_session(&layout, 4);
        let baseline = capture(&layout, 0, 4.8, [1.0, 2.0, 3.0, 4.0]);
        process_frame(baseline, &mut session).unwrap();

        let amplitudes = [1.25, 1.5, 3.5, 3.75];
        let next = capture(&layout, 10_000_000, 5.6, amplitudes);
        let output = process_frame(next, &mut session).unwrap();
        drop(session);

        assert_eq!(output.captured_at_ns, 10_000_000);
        assert_eq!(output.motion_energy, None);
        output.signals.validate_for(&layout).unwrap();
        for (tone, expected_residual) in [0.25, -0.5, 0.5, -0.25].into_iter().enumerate() {
            let sample = output
                .signals
                .get(&layout, 0, 0, tone)
                .unwrap()
                .as_ref()
                .unwrap();
            assert!((sample.amplitude - amplitudes[tone]).abs() < 1e-12);
            assert!((sample.dynamic_amplitude - expected_residual).abs() < 1e-12);
            assert!((sample.phase_rad.unwrap() - PHASE_RESIDUALS[tone]).abs() < 1e-12);
            assert_eq!(sample.variance, None);
        }
    }

    #[test]
    fn treats_non_finite_coefficients_as_missing_before_phase_processing() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![0, 1, 2, 3, 4],
        };
        let coefficients = [
            (1.0, 0.0),
            (1.0, 0.0),
            (0.0, f64::INFINITY),
            (f64::NEG_INFINITY, 0.0),
            (f64::NAN, 0.0),
        ];
        let samples = coefficients
            .into_iter()
            .map(|(real, imaginary)| Some(ComplexCsi { real, imaginary }))
            .collect();
        let input = CsiFrame {
            captured_at_ns: 0,
            csi: CsiTensor::new(&layout, samples).unwrap(),
        };
        let mut session = create_session(&layout, 1);

        let output = process_frame(input, &mut session).unwrap();

        let raw = session.inputs.read_back().unwrap();
        assert_eq!(raw.amplitudes, [Some(1.0), Some(1.0), None, None, None]);
        assert_eq!(raw.phases, [Some(0.0), Some(0.0), None, None, None]);
        for tone in 0..2 {
            let sample = output.signals.get(&layout, 0, 0, tone).unwrap();
            assert_eq!(sample.as_ref().unwrap().phase_rad, Some(0.0));
        }
        for tone in 2..5 {
            assert!(output.signals.get(&layout, 0, 0, tone).unwrap().is_none());
        }
    }

    #[cfg(feature = "history-heatmap")]
    #[test]
    fn returns_processed_frame_in_the_export_error() {
        let layout = CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-3, -1, 1, 3],
        };
        let mut session = create_session(&layout, 1);
        let input = capture(&layout, 42, 4.8, [1.0; 4]);

        let error =
            process_and_plot_frame(input, &mut session, 1, 0, Path::new("imgs")).unwrap_err();
        let ProcessAndPlotError::Plotting { frame, .. } = error else {
            panic!("Expected a plotting error");
        };

        assert_eq!(frame.captured_at_ns, 42);
        assert_eq!(session.inputs.read_frames().len(), 1);
    }
}
