use cc_core::{CsiFrame, CsiLayout, ProcessedFrame, ReflectionObservation};

use crate::{
    Background, HeatmapError, ProcessedFrameError, ProcessedFrameExt, SessionConfig, SignalFrame,
    SignalFrameError, SignalSession, SignalSessionError, hampel_filter, remove_background,
    remove_linear_offset, render_heatmap, unwrap_over_frames, unwrap_over_subcarriers,
    wavelet_denoise,
};

/// The transform that produced a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Unwrap phase across tones.
    SubcarrierUnwrap,
    /// Align phase with the previous capture.
    TemporalUnwrap,
    /// Remove the linear phase offset.
    PhaseResiduals,
    /// Filter outliers.
    Hampel,
    /// Denoise amplitude and phase.
    Wavelet,
    /// Subtract the background amplitude.
    Background,
}

/// A capture rejected before committing its history.
#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    /// Conversion or phase unwrapping failed.
    #[error(transparent)]
    Frame(#[from] SignalFrameError),
    /// Session configuration, background or history validation failed.
    #[error(transparent)]
    Session(#[from] SignalSessionError),
    /// Output conversion failed.
    #[error(transparent)]
    Output(#[from] ProcessedFrameError),
    /// A stage is missing.
    #[error("all stages must complete before finishing a capture")]
    Incomplete,
}

enum Progress {
    Idle,
    Next(Stage),
    Complete(Background),
}

/// Processes successive captures in one session.
pub struct Pipeline {
    session: SignalSession,
    snapshots: Vec<SignalFrame>,
    stage: Progress,
}

impl Pipeline {
    /// Starts one session for a CSI stream. Reuse it for successive captures.
    pub fn new(layout: &CsiLayout, config: SessionConfig) -> Result<Self, PipelineError> {
        Ok(Self {
            session: SignalSession::new(layout, config)?,
            snapshots: Vec::new(),
            stage: Progress::Idle,
        })
    }

    #[cfg(test)]
    pub(crate) fn session(&self) -> &SignalSession {
        &self.session
    }

    /// Returns a PNG of committed amplitude and phase history for a zero-based
    /// transmitter and receiver pair. Select a stage or use None for raw input.
    /// Requires a nonempty history with increasing capture timestamps.
    pub fn heatmap(
        &self,
        stage: Option<Stage>,
        tx: usize,
        rx: usize,
    ) -> Result<Vec<u8>, HeatmapError> {
        let s = &self.session;
        let (history, title) = match stage {
            None => (s.inputs(), "Raw CSI"),
            Some(Stage::SubcarrierUnwrap) => {
                (s.unwrapped_subcarriers(), "Unwrapped across subcarriers")
            }
            Some(Stage::TemporalUnwrap) => (s.unwrapped_frames(), "Unwrapped across captures"),
            Some(Stage::PhaseResiduals) => (s.phase_residuals(), "Phase residuals"),
            Some(Stage::Hampel) => (s.hampel_filtered(), "Outlier filtering"),
            Some(Stage::Wavelet) => (s.wavelet_denoised(), "Wavelet denoising"),
            Some(Stage::Background) => (s.background_removed(), "Background subtraction"),
        };
        render_heatmap(history.frames(), s.layout(), tx, rx, title, stage.is_none())
    }

    /// Discards any unfinished capture and converts the new input.
    pub fn start_frame(&mut self, capture: CsiFrame) -> Result<(), PipelineError> {
        self.stage = Progress::Idle;
        self.snapshots.clear();
        self.snapshots.push(SignalFrame::from_csi_frame(
            self.session.layout(),
            &capture,
        )?);
        self.stage = Progress::Next(Stage::SubcarrierUnwrap);
        Ok(())
    }

    /// Advances once and lends the new snapshot. Returns None after background subtraction.
    pub fn next_stage(&mut self) -> Result<Option<(Stage, &SignalFrame)>, PipelineError> {
        let Progress::Next(stage) = self.stage else {
            return Ok(None);
        };
        let mut frame = self
            .snapshots
            .last()
            .ok_or(PipelineError::Incomplete)?
            .clone();
        self.stage = match stage {
            Stage::SubcarrierUnwrap => {
                unwrap_over_subcarriers(&mut frame, &self.session)?;
                Progress::Next(Stage::TemporalUnwrap)
            }
            Stage::TemporalUnwrap => {
                unwrap_over_frames(&mut frame, &self.session)?;
                Progress::Next(Stage::PhaseResiduals)
            }
            Stage::PhaseResiduals => {
                remove_linear_offset(&mut frame, &self.session);
                Progress::Next(Stage::Hampel)
            }
            Stage::Hampel => {
                hampel_filter(&mut frame, &self.session);
                Progress::Next(Stage::Wavelet)
            }
            Stage::Wavelet => {
                wavelet_denoise(&mut frame, &self.session);
                Progress::Next(Stage::Background)
            }
            Stage::Background => {
                let previous = self.session.background().clone();
                remove_background(&mut frame, &mut self.session)?;
                // Keep the updated estimates pending until the output is valid.
                Progress::Complete(std::mem::replace(self.session.background_mut(), previous))
            }
        };
        Ok(Some((stage, self.snapshots.push_mut(frame))))
    }

    /// Commits a complete capture without reflection observations.
    pub fn finish(&mut self) -> Result<ProcessedFrame, PipelineError> {
        self.finish_with_reflections(Vec::new())
    }

    /// Validates the output before committing all snapshots and the updated background.
    pub(crate) fn finish_with_reflections(
        &mut self,
        reflections: Vec<ReflectionObservation>,
    ) -> Result<ProcessedFrame, PipelineError> {
        let snapshots = std::mem::take(&mut self.snapshots);
        let Progress::Complete(background) = std::mem::replace(&mut self.stage, Progress::Idle)
        else {
            return Err(PipelineError::Incomplete);
        };
        let frames: [SignalFrame; 7] = snapshots
            .try_into()
            .map_err(|_| PipelineError::Incomplete)?;
        let [.., denoised, residual] = &frames;
        let output = ProcessedFrame::from_signal_frame_with_reflections(
            self.session.layout(),
            residual,
            denoised.amplitudes(),
            reflections,
        )?;
        self.session.commit_capture(frames)?;
        *self.session.background_mut() = background;
        Ok(output)
    }
}
