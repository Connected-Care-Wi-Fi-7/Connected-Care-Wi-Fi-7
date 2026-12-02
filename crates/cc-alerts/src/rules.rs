//! Rules that turn tracks and fall events into alerts.

use std::collections::{HashMap, HashSet};

use cc_core::{Alert, AlertKind, FallEvent, Track};
use thiserror::Error;

use crate::Zone;

/// How long a track can go unseen before it is forgotten, in nanoseconds.
pub const DEFAULT_STALE_AFTER_NS: u64 = 2_000_000_000;

/// Why a set of alert rules could not be created.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AlertRulesError {
    /// Two zones share an ID, so their alerts could not be told apart.
    #[error("more than one zone has ID {id}")]
    DuplicateZoneId {
        /// The repeated zone ID.
        id: u64,
    },
}

/// Raises an alert when a track enters a zone, and for every fall event.
///
/// A track inside a zone raises one alert on entry, not one per update. It
/// raises another only after it leaves and comes back, or after it has gone
/// unseen for longer than the stale timeout, because the tracker may have
/// lost it.
///
/// Alert timestamps are the session time of the data that raised them.
#[derive(Debug)]
pub struct AlertRules {
    zones: Vec<Zone>,
    stale_after_ns: u64,
    /// Track and zone pairs currently inside, with when the track was last seen.
    inside: HashMap<(u64, u64), u64>,
    next_id: u64,
}

impl AlertRules {
    /// Creates rules for these zones with [`DEFAULT_STALE_AFTER_NS`].
    ///
    /// # Errors
    ///
    /// Returns [`AlertRulesError::DuplicateZoneId`] if two zones share an ID.
    /// Each zone's ID must be unique: alerts name their zone by ID, and the
    /// rules track who is inside each zone by it.
    pub fn new(zones: Vec<Zone>) -> Result<Self, AlertRulesError> {
        let mut seen = HashSet::new();
        if let Some(zone) = zones.iter().find(|zone| !seen.insert(zone.id())) {
            return Err(AlertRulesError::DuplicateZoneId { id: zone.id() });
        }
        Ok(Self {
            zones,
            stale_after_ns: DEFAULT_STALE_AFTER_NS,
            inside: HashMap::new(),
            next_id: 1,
        })
    }

    /// Sets how long a track can go unseen before it is forgotten.
    #[must_use]
    pub fn with_stale_after_ns(mut self, stale_after_ns: u64) -> Self {
        self.stale_after_ns = stale_after_ns;
        self
    }

    /// Checks the latest tracks against every zone and returns an alert for
    /// each track that has just entered a zone.
    pub fn on_tracks(&mut self, tracks: &[Track]) -> Vec<Alert> {
        let Some(now) = tracks.iter().map(|t| t.timestamp).max() else {
            return Vec::new();
        };
        // Forget stale tracks first, so one that reappears inside alerts again.
        let stale_after = self.stale_after_ns;
        self.inside
            .retain(|_, last_seen| now.saturating_sub(*last_seen) <= stale_after);

        let mut alerts = Vec::new();
        for track in tracks {
            for zone in &self.zones {
                let key = (track.id, zone.id());
                if !zone.contains(&track.position) {
                    self.inside.remove(&key);
                } else if self.inside.insert(key, track.timestamp).is_none() {
                    alerts.push(Alert {
                        id: take_id(&mut self.next_id),
                        timestamp: track.timestamp,
                        kind: AlertKind::ZoneEntry,
                        track_id: Some(track.id),
                        zone_id: Some(zone.id()),
                    });
                }
            }
        }
        alerts
    }

    /// Returns a possible-fall alert for a fall event.
    pub fn on_fall(&mut self, fall: &FallEvent) -> Alert {
        Alert {
            id: take_id(&mut self.next_id),
            timestamp: fall.timestamp,
            kind: AlertKind::PossibleFall,
            track_id: fall.track_id,
            zone_id: None,
        }
    }
}

/// Returns the next alert ID and advances the counter.
fn take_id(next_id: &mut u64) -> u64 {
    let id = *next_id;
    *next_id = next_id.wrapping_add(1);
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::Position;

    const SECOND: u64 = 1_000_000_000;

    fn rules() -> AlertRules {
        let bed = Zone::new(7, "Bed", [1.0, 1.0], [3.0, 2.0]).unwrap();
        AlertRules::new(vec![bed]).unwrap()
    }

    fn track(id: u64, x: f64, timestamp: u64) -> Track {
        Track {
            id,
            position: Position { x, y: 1.5, z: None },
            timestamp,
        }
    }

    const INSIDE: f64 = 2.0;
    const OUTSIDE: f64 = 0.5;

    #[test]
    fn entering_a_zone_raises_one_alert() {
        let mut rules = rules();
        assert!(rules.on_tracks(&[track(1, OUTSIDE, 0)]).is_empty());
        let alerts = rules.on_tracks(&[track(1, INSIDE, SECOND)]);
        assert_eq!(alerts.len(), 1);
        let alert = &alerts[0];
        assert!(matches!(alert.kind, AlertKind::ZoneEntry));
        assert_eq!((alert.track_id, alert.zone_id), (Some(1), Some(7)));
        assert_eq!(alert.timestamp, SECOND);
    }

    #[test]
    fn staying_in_a_zone_does_not_repeat_the_alert() {
        let mut rules = rules();
        assert_eq!(rules.on_tracks(&[track(1, INSIDE, 0)]).len(), 1);
        for tick in 1..50 {
            let update = track(1, INSIDE, tick * SECOND / 10);
            assert!(rules.on_tracks(&[update]).is_empty());
        }
    }

    #[test]
    fn leaving_and_coming_back_alerts_again() {
        let mut rules = rules();
        assert_eq!(rules.on_tracks(&[track(1, INSIDE, 0)]).len(), 1);
        assert!(rules.on_tracks(&[track(1, OUTSIDE, SECOND)]).is_empty());
        assert_eq!(rules.on_tracks(&[track(1, INSIDE, 2 * SECOND)]).len(), 1);
    }

    #[test]
    fn a_track_lost_for_longer_than_the_timeout_alerts_again() {
        let mut rules = rules().with_stale_after_ns(SECOND);
        assert_eq!(rules.on_tracks(&[track(1, INSIDE, 0)]).len(), 1);
        // Another track keeps updates flowing while track 1 is unseen.
        assert!(rules.on_tracks(&[track(2, OUTSIDE, SECOND / 2)]).is_empty());
        assert!(
            rules.on_tracks(&[track(1, INSIDE, SECOND)]).is_empty(),
            "a gap within the timeout is the same visit"
        );
        assert_eq!(rules.on_tracks(&[track(1, INSIDE, 3 * SECOND)]).len(), 1);
    }

    #[test]
    fn each_track_is_tracked_separately() {
        let mut rules = rules();
        let alerts = rules.on_tracks(&[track(1, INSIDE, 0), track(2, INSIDE, 0)]);
        let tracks: Vec<_> = alerts.iter().map(|a| a.track_id).collect();
        assert_eq!(tracks, vec![Some(1), Some(2)]);
    }

    #[test]
    fn a_fall_event_raises_a_fall_alert() {
        let mut rules = rules();
        let alert = rules.on_fall(&FallEvent {
            timestamp: 5 * SECOND,
            track_id: Some(3),
        });
        assert!(matches!(alert.kind, AlertKind::PossibleFall));
        assert_eq!(alert.track_id, Some(3));
        assert_eq!(alert.zone_id, None);
        assert_eq!(alert.timestamp, 5 * SECOND);
    }

    #[test]
    fn alert_ids_are_unique() {
        let mut rules = rules();
        let entry = rules.on_tracks(&[track(1, INSIDE, 0)]).remove(0);
        let fall = rules.on_fall(&FallEvent {
            timestamp: 0,
            track_id: None,
        });
        assert_ne!(entry.id, fall.id);
    }

    #[test]
    fn zones_with_the_same_id_are_rejected() {
        let bed = Zone::new(7, "Bed", [1.0, 1.0], [3.0, 2.0]).unwrap();
        let chair = Zone::new(3, "Chair", [4.0, 0.0], [5.0, 1.0]).unwrap();
        let door = Zone::new(7, "Door", [0.0, 3.0], [1.0, 4.0]).unwrap();
        assert_eq!(
            AlertRules::new(vec![bed, chair, door]).unwrap_err(),
            AlertRulesError::DuplicateZoneId { id: 7 }
        );
    }

    #[test]
    fn zones_with_different_ids_alert_separately() {
        // Overlapping zones with their own IDs each raise one alert on entry.
        let bed = Zone::new(1, "Bed", [1.0, 1.0], [3.0, 2.0]).unwrap();
        let room = Zone::new(2, "Room", [0.0, 0.0], [5.0, 5.0]).unwrap();
        let mut rules = AlertRules::new(vec![bed, room]).unwrap();

        let mut zone_ids: Vec<_> = rules
            .on_tracks(&[track(1, INSIDE, 0)])
            .iter()
            .map(|a| a.zone_id)
            .collect();
        zone_ids.sort_unstable();
        assert_eq!(zone_ids, [Some(1), Some(2)]);
        assert!(rules.on_tracks(&[track(1, INSIDE, SECOND)]).is_empty());
    }
}
