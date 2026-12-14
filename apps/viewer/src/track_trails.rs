//! Recent floor positions, grouped by track ID.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use bevy::prelude::Resource;
use cc_core::Track;

const TRAIL_NS: u64 = 1_000_000_000;
const MAX_POINTS: usize = 32;

type Trail = VecDeque<(u64, [f64; 2])>;

/// Up to one second and 32 positions per visible track.
#[derive(Default, Resource)]
pub(crate) struct TrackTrails(BTreeMap<u64, Trail>);

impl TrackTrails {
    /// Updates the trails from one complete snapshot of the active tracks.
    pub(crate) fn record(&mut self, tracks: &[Track]) {
        let mut active = BTreeSet::new();
        for track in tracks {
            let point = [track.position.x, track.position.y];
            if !point.iter().all(|coordinate| coordinate.is_finite()) {
                continue;
            }
            active.insert(track.id);
            let trail = self.0.entry(track.id).or_default();
            if let Some(&(last, _)) = trail.back() {
                if track.timestamp < last {
                    trail.clear();
                } else if track.timestamp == last {
                    trail.pop_back();
                }
            }
            let cutoff = track.timestamp.saturating_sub(TRAIL_NS);
            while trail
                .front()
                .is_some_and(|(timestamp, _)| *timestamp < cutoff)
            {
                trail.pop_front();
            }
            // A stationary pose must not extend the lifetime of the old path.
            if trail
                .back()
                .is_some_and(|(_, last_point)| *last_point == point)
            {
                continue;
            }
            if trail.len() == MAX_POINTS {
                trail.pop_front();
            }
            trail.push_back((track.timestamp, point));
        }
        self.0.retain(|id, _| active.contains(id));
    }

    /// Clears the trails when the replay finishes.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Visits drawable trails in capture order, omitting tracks with only one point.
    pub(crate) fn paths(&self) -> impl Iterator<Item = impl Iterator<Item = [f64; 2]> + '_> + '_ {
        self.0
            .values()
            .filter(|trail| trail.len() > 1)
            .map(|trail| trail.iter().map(|&(_, point)| point))
    }
}

#[cfg(test)]
mod tests {
    use cc_core::Position;

    use super::*;

    fn track(id: u64, timestamp: u64, x: f64) -> Track {
        Track {
            id,
            timestamp,
            position: Position { x, y: 1.0, z: None },
        }
    }

    #[test]
    fn tracks_keep_separate_paths_and_disappear_when_missing() {
        let mut trails = TrackTrails::default();
        trails.record(&[track(9, 0, 0.0), track(2, 0, 3.0)]);
        trails.record(&[track(2, 1, 2.0), track(9, 1, 1.0)]);
        let paths: Vec<Vec<_>> = trails.paths().map(Iterator::collect).collect();
        assert_eq!(
            paths,
            [vec![[3.0, 1.0], [2.0, 1.0]], vec![[0.0, 1.0], [1.0, 1.0]]]
        );

        trails.record(&[track(9, 2, 2.0)]);
        assert_eq!(trails.0.keys().copied().collect::<Vec<_>>(), [9]);
        trails.record(&[]);
        assert_eq!(trails.paths().count(), 0);
    }

    #[test]
    fn trails_are_bounded_by_time_and_sample_count() {
        let mut trails = TrackTrails::default();
        for timestamp in 0..40 {
            trails.record(&[track(1, timestamp, timestamp as f64)]);
        }
        assert_eq!(trails.0[&1].len(), MAX_POINTS);
        assert_eq!(trails.0[&1].front().unwrap().0, 8);

        trails.record(&[track(1, TRAIL_NS + 39, 1.0)]);
        assert_eq!(trails.0[&1].len(), 2);
        assert_eq!(trails.0[&1].front().unwrap().0, 39);

        trails.record(&[track(1, TRAIL_NS + 39, 2.0)]);
        assert_eq!(trails.0[&1].len(), 2);
        assert_eq!(trails.0[&1].back().unwrap().1, [2.0, 1.0]);

        trails.record(&[track(1, 0, 3.0)]);
        assert_eq!(trails.0[&1], [(0, [3.0, 1.0])]);
    }

    #[test]
    fn a_stationary_track_does_not_keep_its_old_path() {
        let mut trails = TrackTrails::default();
        trails.record(&[track(1, 0, 0.0)]);
        trails.record(&[track(1, 50_000_000, 1.0)]);
        trails.record(&[track(1, 500_000_000, 1.0)]);
        assert_eq!(trails.0[&1].len(), 2);

        trails.record(&[track(1, TRAIL_NS + 50_000_001, 1.0)]);
        assert_eq!(trails.paths().count(), 0);
    }
}
