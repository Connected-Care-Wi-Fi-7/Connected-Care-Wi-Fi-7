use cc_core::{CsiLayout, CsiTensor, ProcessedFrame, ProcessedSample, ReflectionObservation};

use crate::{SignalFrame, signal_frame::SignalFrameError};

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
    /// Builds a processed frame from a background-subtracted signal frame.
    /// Supply the denoised amplitudes from before background subtraction.
    /// Missing or non-finite amplitudes produce unavailable tensor positions.
    fn from_signal_frame(
        layout: &CsiLayout,
        frame: &SignalFrame,
        denoised_amplitudes: &[Option<f64>],
    ) -> Result<Self, ProcessedFrameError> {
        Self::from_signal_frame_with_reflections(layout, frame, denoised_amplitudes, Vec::new())
    }

    /// Attaches observations from the same capture in the supplied order.
    /// Each path ends at the first RX and its bearing is in floor-plan radians.
    /// An empty list means no usable observation was supplied.
    fn from_signal_frame_with_reflections(
        layout: &CsiLayout,
        frame: &SignalFrame,
        denoised_amplitudes: &[Option<f64>],
        reflections: Vec<ReflectionObservation>,
    ) -> Result<Self, ProcessedFrameError>;
}

impl ProcessedFrameExt for ProcessedFrame {
    fn from_signal_frame_with_reflections(
        layout: &CsiLayout,
        frame: &SignalFrame,
        denoised_amplitudes: &[Option<f64>],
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
        let samples = amplitudes
            .zip(frame.phases())
            .map(|((amplitude, residual), phase)| {
                let amplitude = amplitude.filter(|value| value.is_finite())?;
                let dynamic_amplitude = residual.filter(|value| value.is_finite())?;
                Some(ProcessedSample {
                    amplitude,
                    dynamic_amplitude,
                    phase_rad: phase.filter(|value| value.is_finite()),
                    variance: None,
                })
            })
            .collect();

        Ok(Self {
            captured_at_ns: frame.captured_at_ns(),
            signals: CsiTensor::new(layout, samples)
                .map_err(|_| SignalFrameError::LengthMismatch)?,
            motion_energy: None,
            reflections,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ProcessedFrameError::{DenoisedLengthMismatch, InvalidReflection};

    fn layout() -> CsiLayout {
        SignalFrame::synthetic_layout(10, 10, 30)
    }

    fn capture() -> (SignalFrame, Vec<Option<f64>>) {
        let mut session = crate::phase_unwrapper::subcarrier_tests::synthetic_session(0);
        let mut frame = crate::wavelet_denoiser::wavelet_tests::denoise_and_check(42, &session);
        let amplitudes = frame.amplitudes().to_vec();
        crate::remove_background(&mut frame, &mut session).unwrap();
        (frame, amplitudes)
    }

    fn observation(tx: usize, rxs: [usize; 2], path: f64, angle: f64) -> ReflectionObservation {
        ReflectionObservation {
            tx,
            rxs,
            path_length_m: path,
            bearing_rad: angle,
        }
    }

    fn convert(paths: Vec<ReflectionObservation>) -> Result<ProcessedFrame, ProcessedFrameError> {
        let (frame, amplitudes) = capture();
        ProcessedFrame::from_signal_frame_with_reflections(&layout(), &frame, &amplitudes, paths)
    }

    #[test]
    fn keeps_denoised_amplitude_separate_from_the_residual() {
        let layout = layout();
        let (mut frame, mut amplitudes) = capture();
        amplitudes[0] = Some(10.0);
        frame.amplitudes_mut()[0] = Some(-2.0);
        frame.phases_mut()[0] = Some(0.25);
        let processed = ProcessedFrame::from_signal_frame(&layout, &frame, &amplitudes).unwrap();
        let position = processed.signals.get(&layout, 0, 0, 0).unwrap();
        let sample = position.as_ref().unwrap();
        assert_eq!(sample.amplitude, 10.0);
        assert_eq!(sample.dynamic_amplitude, -2.0);
        assert_eq!(sample.phase_rad, Some(0.25));
        assert_eq!(sample.variance, None);
    }

    #[test]
    fn preserves_capture_without_observations() {
        let (frame, amplitudes) = capture();
        let output = ProcessedFrame::from_signal_frame(&layout(), &frame, &amplitudes).unwrap();
        assert_eq!(output.captured_at_ns, 42);
        assert_eq!(output.motion_energy, None);
        assert!(output.reflections.is_empty());
    }

    #[test]
    fn represents_unavailable_amplitude_and_phase() {
        let layout = layout();
        let (mut frame, mut amplitudes) = capture();
        amplitudes[..3].copy_from_slice(&[f64::INFINITY, 9.0, 8.0].map(Some));
        frame.amplitudes_mut()[..3].copy_from_slice(&[Some(1.0), None, Some(1.0)]);
        frame.phases_mut()[2] = Some(f64::NAN);
        let processed = ProcessedFrame::from_signal_frame(&layout, &frame, &amplitudes).unwrap();
        let sample = |tone| processed.signals.get(&layout, 0, 0, tone).unwrap();
        assert!(sample(0).is_none());
        assert!(sample(1).is_none());
        assert_eq!(sample(2).as_ref().unwrap().phase_rad, None);
    }

    #[test]
    fn rejects_a_mismatched_denoised_amplitude_length() {
        let (frame, amplitudes) = capture();
        let n = amplitudes.len();
        for size in [n - 1, n + 1] {
            let result = ProcessedFrame::from_signal_frame(&layout(), &frame, &vec![None; size]);
            assert!(matches!(result, Err(DenoisedLengthMismatch)));
        }
    }

    #[test]
    fn preserves_reflections_and_reference_receiver_order() {
        let first = observation(1, [2, 0], 5.5, -0.3);
        let second = observation(3, [0, 2], 4.0, 0.7);
        let output = convert(vec![first, second]).unwrap();
        assert_eq!(output.captured_at_ns, 42);
        assert_eq!(output.reflections.len(), 2);
        for (actual, expected) in output.reflections.iter().zip([first, second]) {
            assert_eq!(actual.tx, expected.tx);
            assert_eq!(actual.rxs, expected.rxs);
            assert_eq!(actual.path_length_m, expected.path_length_m);
            assert_eq!(actual.bearing_rad, expected.bearing_rad);
        }
    }

    #[test]
    fn rejects_invalid_reflections() {
        for invalid in [
            observation(10, [0, 1], 1.0, 0.0),
            observation(0, [2, 2], 1.0, 0.0),
            observation(0, [10, 1], 1.0, 0.0),
            observation(0, [0, 10], 1.0, 0.0),
            observation(0, [0, 1], 0.0, 0.0),
            observation(0, [0, 1], f64::INFINITY, 0.0),
            observation(0, [0, 1], 1.0, f64::NAN),
        ] {
            let result = convert(vec![observation(0, [0, 1], 1.0, 0.0), invalid]);
            assert!(matches!(result, Err(InvalidReflection(1))));
        }
    }
}
