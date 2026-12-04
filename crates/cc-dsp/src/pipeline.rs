use cc_core::{CsiFrame, CsiLayout, ProcessedFrame};

use crate::{
    ProcessedFrameExt, SignalFrame, SignalSession, hampel_filter, remove_background,
    remove_linear_offset, unwrap_over_frames, unwrap_over_subcarriers, wavelet_denoise,
};

/// Creates a new session which is required for the pipeline to process frames.
pub fn create_session(layout: &CsiLayout, history_length: usize) -> SignalSession {
    SignalSession::new(layout, history_length)
}

/// Runs the full DSP pipeline on a CsiFrame.
/// Consumes the CsiFrame, and returns a ProcessedFrame.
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
    session.unwrapped_subcarriers.push_snapshot(unwrap_subcarriers);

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
