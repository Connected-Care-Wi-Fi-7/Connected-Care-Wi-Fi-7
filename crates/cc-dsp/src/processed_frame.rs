use cc_core::{CsiLayout, CsiTensor, ProcessedFrame, ProcessedSample};

use crate::SignalFrame;

/// DSP conversion methods for the shared processed frame type.
pub trait ProcessedFrameExt: Sized {
    /// Builds a processed frame from a background-subtracted signal frame.
    /// Supply the denoised amplitudes from before background subtraction.
    /// Missing or non-finite amplitudes produce unavailable tensor positions.
    fn from_signal_frame(
        layout: &CsiLayout,
        frame: &SignalFrame,
        denoised_amplitudes: &[Option<f64>],
    ) -> Result<Self, &'static str>;
}

impl ProcessedFrameExt for ProcessedFrame {
    fn from_signal_frame(
        layout: &CsiLayout,
        frame: &SignalFrame,
        denoised_amplitudes: &[Option<f64>],
    ) -> Result<Self, &'static str> {
        if denoised_amplitudes.len() != frame.amplitudes.len() {
            return Err("Denoised amplitude length does not match layout.");
        }

        let amplitudes = denoised_amplitudes.iter().zip(&frame.amplitudes);
        let samples = amplitudes
            .zip(&frame.phases)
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
            captured_at_ns: frame.captured_at_ns,
            signals: CsiTensor::new(layout, samples)?,
            motion_energy: None,
            reflections: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> CsiLayout {
        CsiLayout {
            tx_count: 1,
            rx_count: 1,
            subcarrier_indices: vec![-1, 0, 1],
        }
    }

    fn frame() -> SignalFrame {
        SignalFrame {
            captured_at_ns: 42,
            amplitudes: vec![Some(-2.0), None, Some(1.0)],
            phases: vec![Some(0.25), None, Some(f64::NAN)],
        }
    }

    #[test]
    fn keeps_denoised_amplitude_separate_from_the_residual() {
        let layout = layout();
        let processed = ProcessedFrame::from_signal_frame(
            &layout,
            &frame(),
            &[Some(10.0), Some(9.0), Some(8.0)],
        )
        .unwrap();
        let sample = processed
            .signals
            .get(&layout, 0, 0, 0)
            .unwrap()
            .as_ref()
            .unwrap();

        assert_eq!(processed.captured_at_ns, 42);
        assert_eq!(sample.amplitude, 10.0);
        assert_eq!(sample.dynamic_amplitude, -2.0);
        assert_eq!(sample.phase_rad, Some(0.25));
        assert_eq!(sample.variance, None);
        assert_eq!(processed.motion_energy, None);
        assert!(processed.reflections.is_empty());
    }

    #[test]
    fn represents_unavailable_amplitude_and_phase() {
        let layout = layout();
        let processed = ProcessedFrame::from_signal_frame(
            &layout,
            &frame(),
            &[Some(f64::INFINITY), Some(9.0), Some(8.0)],
        )
        .unwrap();

        assert!(processed.signals.get(&layout, 0, 0, 0).unwrap().is_none());
        assert!(processed.signals.get(&layout, 0, 0, 1).unwrap().is_none());
        let sample = processed
            .signals
            .get(&layout, 0, 0, 2)
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(sample.phase_rad, None);
    }

    #[test]
    fn rejects_a_mismatched_denoised_amplitude_length() {
        let result = ProcessedFrame::from_signal_frame(&layout(), &frame(), &[Some(10.0)]);

        assert_eq!(
            result.unwrap_err(),
            "Denoised amplitude length does not match layout."
        );
    }
}
