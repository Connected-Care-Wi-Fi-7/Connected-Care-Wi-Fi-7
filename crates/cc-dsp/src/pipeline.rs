use cc_core::CsiLayout;

use crate::{
    SignalFrame, SignalHistory, SignalStage, remove_linear_offset, unwrap_over_frames,
    unwrap_over_subcarriers,
};

/// Runs the DSP stages and saves their snapshots in the session history.
///
/// Pass valid signal frames in capture order with a fixed session layout.
pub fn process_frame(
    layout: &CsiLayout,
    mut frame: SignalFrame,
    history: &mut SignalHistory,
) -> SignalFrame {
    history.push_back(SignalStage::Input, &frame);

    unwrap_over_subcarriers(layout, &mut frame);
    let subcarriers = frame.clone();
    // Keep the previous subcarrier snapshot available until temporal alignment.
    unwrap_over_frames(layout, &mut frame, history);
    history.push_snapshot(SignalStage::UnwrapSubcarriers, subcarriers);
    history.push_back(SignalStage::UnwrapFrames, &frame);

    remove_linear_offset(layout, &mut frame);
    history.push_back(SignalStage::PhaseResiduals, &frame);

    return frame;
}
