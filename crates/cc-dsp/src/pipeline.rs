use cc_core::{CsiFrame, ProcessedFrame, ReflectionObservation};

use crate::{
    Background, ProcessedFrameError, ProcessedFrameExt, SignalFrame, SignalFrameError,
    SignalSession, SignalSessionError, hampel_filter, remove_background, remove_linear_offset,
    unwrap_over_frames, unwrap_over_subcarriers, wavelet_denoise,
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
    /// Background or history validation failed.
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
    /// Starts with the supplied session and its existing history.
    pub fn new(session: SignalSession) -> Self {
        Self {
            session,
            snapshots: Vec::new(),
            stage: Progress::Idle,
        }
    }

    /// Borrows the committed session, excluding any pending capture.
    pub fn session(&self) -> &SignalSession {
        &self.session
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
    pub fn finish_with_reflections(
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
