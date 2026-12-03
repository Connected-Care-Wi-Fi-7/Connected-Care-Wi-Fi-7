//! Stub threshold fall classifier (FR-03, edge-based fall detection classifier).
//!
//! **TEMPORARY.** This crate is a placeholder. It must be replaced by Mariha's
//! fall-classification model, which is developed outside the team. The stub only
//! exists so the pipeline, alert rules and viewer can raise a fall alert before
//! that model is ready. Do not tune it into a real detector or add ML code here;
//! see `docs/FALL_CLASSIFIER.md` for how the real model plugs in.
//!
//! The rule: a track whose height drops by at least `min_drop_m` within
//! `window_ms` raises one [`FallEvent`], then stays quiet for `cooldown_ms`.
#![forbid(unsafe_code)]

use std::collections::{HashMap, VecDeque};

use cc_core::{
    FallClassifier, FallClassifierError, FallEvent, ProcessedFrame, ThresholdFallSettings,
    ThresholdFallSettingsError, Track,
};

const NS_PER_MS: u64 = 1_000_000;

/// TEMPORARY stub that flags a fall from a fast drop in a track's height.
///
/// To be replaced by Mariha's fall-classification model. It ignores the
/// processed CSI and looks only at `Track` heights; samples without a height
/// are skipped.
#[derive(Debug)]
pub struct ThresholdFallClassifier {
    min_drop_m: f64,
    window_ns: u64,
    cooldown_ns: u64,
    tracks: HashMap<u64, TrackHistory>,
}

#[derive(Debug, Default)]
struct TrackHistory {
    /// `(timestamp, height)` samples inside the window, oldest first.
    samples: VecDeque<(u64, f64)>,
    /// No new fall is raised before this time.
    quiet_until: u64,
    /// Latest time the track was seen, with or without a height.
    last_seen: u64,
}

impl ThresholdFallClassifier {
    /// Creates a classifier from validated settings.
    ///
    /// # Errors
    ///
    /// Returns an error if the settings are invalid; see
    /// [`ThresholdFallSettings::validate`].
    pub fn new(settings: ThresholdFallSettings) -> Result<Self, ThresholdFallSettingsError> {
        settings.validate()?;
        Ok(Self {
            min_drop_m: settings.min_drop_m,
            window_ns: settings.window_ms.saturating_mul(NS_PER_MS),
            cooldown_ns: settings.cooldown_ms.saturating_mul(NS_PER_MS),
            tracks: HashMap::new(),
        })
    }

    fn update(&mut self, track: &Track) -> Option<FallEvent> {
        let history = self.tracks.entry(track.id).or_default();
        let now = track.timestamp;
        history.last_seen = history.last_seen.max(now);
        let height = track.position.z.filter(|z| z.is_finite())?;
        if history.samples.back().is_some_and(|&(last, _)| now <= last) {
            return None; // Repeated or out-of-order sample.
        }
        history.samples.push_back((now, height));
        while history
            .samples
            .front()
            .is_some_and(|&(time, _)| time.saturating_add(self.window_ns) < now)
        {
            history.samples.pop_front();
        }
        if now < history.quiet_until {
            return None;
        }
        let peak = history
            .samples
            .iter()
            .map(|&(_, z)| z)
            .fold(height, f64::max);
        if peak - height < self.min_drop_m {
            return None;
        }
        history.samples.clear();
        history.quiet_until = now.saturating_add(self.cooldown_ns);
        Some(FallEvent {
            timestamp: now,
            track_id: Some(track.id),
        })
    }
}

impl FallClassifier for ThresholdFallClassifier {
    fn classify(
        &mut self,
        frame: &ProcessedFrame,
        tracks: &[Track],
    ) -> Result<Vec<FallEvent>, FallClassifierError> {
        let events = tracks
            .iter()
            .filter_map(|track| self.update(track))
            .collect();
        // Forget tracks that have not been seen for a full window plus cooldown.
        let horizon = self.window_ns.saturating_add(self.cooldown_ns);
        let now = frame.captured_at_ns;
        self.tracks
            .retain(|_, history| history.last_seen.saturating_add(horizon) >= now);
        Ok(events)
    }
}
