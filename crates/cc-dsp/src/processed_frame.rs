use cc_core::{CsiLayout, CsiTensor, ProcessedFrame, ProcessedSample, ReflectionObservation};

use crate::{FrameBuffer, SignalFrame, signal_frame::SignalFrameError};

/// A capture or reflection that cannot be represented in the active layout.
#[derive(Debug, thiserror::Error)]
pub enum ProcessedFrameError {
    /// Signal samples do not match the layout.
    #[error(transparent)]
    Frame(#[from] SignalFrameError),
    /// The separately retained amplitudes do not match the signal frame.
    #[error("denoised amplitude length does not match layout")]
    DenoisedLengthMismatch,
    /// The observation at this index has invalid channels, path length or bearing.
    #[error("invalid reflection at index {0}")]
    InvalidReflection(usize),
}

/// DSP conversion methods for the shared processed frame type.
pub trait ProcessedFrameExt: Sized {
    /// Attaches observations from the same capture in the supplied order.
    /// Each path ends at the first RX and its bearing is in floor-plan radians.
    /// An empty list means no usable observation was supplied.
    fn from_signal_frame_with_reflections(
        layout: &CsiLayout,
        frame: &SignalFrame,
        denoised_amplitudes: &[Option<f64>],
        history: &FrameBuffer,
        reflections: Vec<ReflectionObservation>,
    ) -> Result<Self, ProcessedFrameError>;
}

impl ProcessedFrameExt for ProcessedFrame {
    fn from_signal_frame_with_reflections(
        layout: &CsiLayout,
        frame: &SignalFrame,
        denoised_amplitudes: &[Option<f64>],
        history: &FrameBuffer,
        reflections: Vec<ReflectionObservation>,
    ) -> Result<Self, ProcessedFrameError> {
        frame.validate_for(layout)?;
        if denoised_amplitudes.len() != frame.amplitudes().len() {
            return Err(ProcessedFrameError::DenoisedLengthMismatch);
        }
        for (index, observation) in reflections.iter().enumerate() {
            let [reference, other] = observation.rxs;
            if observation.tx >= layout.tx_count
                || reference.max(other) >= layout.rx_count
                || reference == other
                || !observation.path_length_m.is_finite()
                || observation.path_length_m <= 0.0
                || !observation.bearing_rad.is_finite()
            {
                return Err(ProcessedFrameError::InvalidReflection(index));
            }
        }

        let amplitudes = denoised_amplitudes.iter().zip(frame.amplitudes());

        // use the same index in each earlier frame to get variance for this subcarrier
        let samples: Vec<_> = amplitudes
            .zip(frame.phases())
            .enumerate()
            .map(|(index, ((amplitude, residual), phase))| {
                let amplitude = amplitude.filter(|value| value.is_finite())?;
                let dynamic_amplitude = residual.filter(|value| value.is_finite())?;
                Some(ProcessedSample {
                    amplitude,
                    dynamic_amplitude,
                    phase_rad: phase.filter(|value| value.is_finite()),
                    variance: crate::feature_extraction::variance(
                        history,
                        index,
                        dynamic_amplitude,
                    ),
                })
            })
            .collect();

        Ok(Self {
            captured_at_ns: frame.captured_at_ns(),
            // motion energy is shared by the whole frame
            motion_energy: crate::feature_extraction::motion_energy(&samples),
            signals: CsiTensor::new(layout, samples)
                .map_err(|_| SignalFrameError::LengthMismatch)?,
            reflections,
        })
    }
}
