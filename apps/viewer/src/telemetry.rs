//! Live telemetry shown in the status panel: input frame rate, render frame
//! rate and end-to-end latency against the project's target.

use std::time::{Duration, Instant};

use bevy::diagnostic::FrameTimeDiagnosticsPlugin;
use bevy::prelude::*;

use crate::bridge::BridgeStats;

/// End-to-end alert latency target: event to alert dispatch in at most 250 ms
/// (`SPECIFICATION.md`, "End-to-End Alert Latency").
pub const LATENCY_TARGET: Duration = Duration::from_millis(250);

/// How often the input frame rate is recalculated.
const RATE_WINDOW: Duration = Duration::from_secs(1);

/// Occupancy frames per second arriving from the pipeline, over the last
/// complete window.
#[derive(Resource, Debug, Default)]
pub struct InputRate {
    window_start: Option<Instant>,
    frames_at_start: u64,
    per_second: Option<f64>,
}

impl InputRate {
    /// The latest measured rate, or `None` before the first full window.
    pub fn per_second(&self) -> Option<f64> {
        self.per_second
    }

    /// Updates the rate from the total frames received so far.
    fn update(&mut self, frames: u64, now: Instant) {
        let Some(start) = self.window_start else {
            self.window_start = Some(now);
            self.frames_at_start = frames;
            return;
        };
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= RATE_WINDOW {
            let new_frames = frames.saturating_sub(self.frames_at_start);
            self.per_second = Some(new_frames as f64 / elapsed.as_secs_f64());
            self.window_start = Some(now);
            self.frames_at_start = frames;
        }
    }
}

/// Whether a latency meets [`LATENCY_TARGET`], or `None` if it is unknown.
pub fn within_target(latency: Option<Duration>) -> Option<bool> {
    latency.map(|d| d <= LATENCY_TARGET)
}

/// Measures the input and render frame rates.
pub struct TelemetryPlugin;

impl Plugin for TelemetryPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<FrameTimeDiagnosticsPlugin>() {
            app.add_plugins(FrameTimeDiagnosticsPlugin::default());
        }
        app.init_resource::<InputRate>()
            .add_systems(Update, measure_input_rate);
    }
}

fn measure_input_rate(stats: Res<BridgeStats>, mut rate: ResMut<InputRate>) {
    rate.update(stats.frames, Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_is_frames_over_the_window() {
        let start = Instant::now();
        let mut rate = InputRate::default();
        rate.update(100, start);
        assert_eq!(rate.per_second(), None, "no full window yet");
        rate.update(105, start + Duration::from_millis(500));
        assert_eq!(rate.per_second(), None, "window not finished");
        rate.update(120, start + Duration::from_secs(2));
        assert_eq!(rate.per_second(), Some(10.0));
    }

    #[test]
    fn target_is_inclusive_and_unknown_stays_unknown() {
        assert_eq!(within_target(Some(LATENCY_TARGET)), Some(true));
        assert_eq!(
            within_target(Some(LATENCY_TARGET + Duration::from_millis(1))),
            Some(false)
        );
        assert_eq!(within_target(None), None);
    }
}
