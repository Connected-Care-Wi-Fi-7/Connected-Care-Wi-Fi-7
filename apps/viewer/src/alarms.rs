//! Priorities and presentation of the entries in the single session alert log.
//! Technical events have their own ID space, so they can never confirm a
//! pipeline delivery, even when the source uses the entire u64 range.

use std::time::Duration;

use cc_core::{Alert, AlertKind};

use crate::telemetry::LATENCY_TARGET;

/// Highest flash rate allowed, in hertz (WCAG 2.2, 2.3.1).
pub const MAX_FLASH_HZ: f32 = 3.0;

/// How urgent an alarm is. Sorts from most to least urgent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// A possible fall (FR-03). Flashes until acknowledged.
    High,
    /// A zone event (FR-04). Steady, needs acknowledgement.
    Medium,
    /// A technical condition. Steady.
    Low,
}

impl Priority {
    /// The label shown next to the icon.
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "High priority",
            Self::Medium => "Medium priority",
            Self::Low => "Low priority",
        }
    }
}

/// A technical condition raised by the viewer itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    /// The pipeline feed stopped.
    FeedDisconnected,
    /// The bridge dropped state updates because the viewer fell behind.
    UpdatesDropped,
    /// A state update or an alert exceeded the latency target.
    OverTarget,
}

/// Stable key for an action, including when the rail changes under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlarmId {
    /// Original pipeline ID, shared with the dashboard sink.
    Pipeline(u64),
    /// Local technical event, never reported to the sink.
    Technical(u64),
}

impl From<u64> for AlarmId {
    fn from(id: u64) -> Self {
        Self::Pipeline(id)
    }
}

/// Origin and detail of a single alarm.
#[derive(Debug, Clone)]
pub enum Source {
    /// Keep the original event, including its optional track and zone.
    Pipeline(Alert),
    /// Technical conditions have no pipeline alert or track.
    Technical {
        /// Sequence number in the viewer.
        id: u64,
        /// Which condition triggered this alarm.
        condition: Condition,
        /// Session time of the most recent occurrence.
        session_ns: Option<u64>,
        /// Number of affected updates.
        count: u64,
    },
}

/// One session log entry and the caregiver's actions on it.
#[derive(Debug, Clone)]
pub struct Alarm {
    /// Original alert or local condition.
    pub source: Source,
    /// Measured time to the bridge, if known.
    pub latency: Option<Duration>,
    /// True only after explicit acknowledgement.
    pub acknowledged: bool,
    /// Suppress only this fall's notification.
    pub popup_dismissed: bool,
}

impl Alarm {
    /// The key used for clicks, focus and animation.
    pub fn id(&self) -> AlarmId {
        match &self.source {
            Source::Pipeline(alert) => alert.id.into(),
            Source::Technical { id, .. } => AlarmId::Technical(*id),
        }
    }

    /// Original ID for display confirmations, if any.
    pub fn pipeline_id(&self) -> Option<u64> {
        match self.id() {
            AlarmId::Pipeline(id) => Some(id),
            AlarmId::Technical(_) => None,
        }
    }

    /// Urgency for sorting, labels and emphasis.
    pub fn priority(&self) -> Priority {
        match &self.source {
            Source::Pipeline(alert) => match alert.kind {
                AlertKind::PossibleFall => Priority::High,
                AlertKind::ZoneEntry => Priority::Medium,
            },
            Source::Technical { .. } => Priority::Low,
        }
    }

    /// Local condition, if any.
    pub fn condition(&self) -> Option<Condition> {
        match self.source {
            Source::Technical { condition, .. } => Some(condition),
            Source::Pipeline(_) => None,
        }
    }

    /// Event time on the session clock, when available.
    pub fn session_ns(&self) -> Option<u64> {
        match &self.source {
            Source::Pipeline(alert) => Some(alert.timestamp),
            Source::Technical { session_ns, .. } => *session_ns,
        }
    }

    /// Temporary track associated with the original event.
    pub fn track_id(&self) -> Option<u64> {
        match &self.source {
            Source::Pipeline(alert) => alert.track_id,
            Source::Technical { .. } => None,
        }
    }

    /// Plain-English event name.
    pub fn title(&self) -> &'static str {
        match &self.source {
            Source::Pipeline(alert) => match alert.kind {
                AlertKind::PossibleFall => "Possible fall",
                AlertKind::ZoneEntry => "Zone entry",
            },
            Source::Technical { condition, .. } => match condition {
                Condition::FeedDisconnected => "Feed disconnected",
                Condition::UpdatesDropped => "Updates dropped",
                Condition::OverTarget => "High latency",
            },
        }
    }

    /// Detail for a visible card. Omit unavailable location claims.
    pub fn detail(&self) -> String {
        match &self.source {
            Source::Pipeline(alert) => {
                let track = alert
                    .track_id
                    .map_or_else(|| "Unknown track".to_owned(), |id| format!("Track {id}"));
                match alert.zone_id {
                    Some(zone) => format!("{track} · Zone {zone}"),
                    None => track,
                }
            }
            Source::Technical {
                condition, count, ..
            } => match condition {
                Condition::FeedDisconnected => "Live positions unavailable".into(),
                Condition::UpdatesDropped => format!(
                    "{count} map update{} skipped",
                    if *count == 1 { "" } else { "s" }
                ),
                Condition::OverTarget => {
                    format!("Over the {} ms target", LATENCY_TARGET.as_millis())
                }
            },
        }
    }
}

/// Whether a flashing alarm is in its "on" phase at `seconds`. The rate is
/// capped at [MAX_FLASH_HZ].
pub fn flash_on(seconds: f64, hz: f32) -> bool {
    let hz = f64::from(hz.clamp(0.0, MAX_FLASH_HZ));
    hz <= 0.0 || (seconds * hz).fract() < 0.5
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        alert_log::{AlertLog, MAX_ALERTS},
        bridge::BridgeStats,
    };

    fn alert(kind: AlertKind, timestamp: u64) -> Alert {
        Alert {
            id: timestamp,
            timestamp,
            kind,
            track_id: Some(1),
            zone_id: Some(2),
        }
    }

    fn connected(connected: bool, dropped: u64) -> BridgeStats {
        BridgeStats {
            dropped,
            connected,
            ..BridgeStats::default()
        }
    }

    #[test]
    fn an_alert_retried_after_acknowledgement_stays_acknowledged() {
        let mut alarms = AlertLog::default();
        let fall = alert(AlertKind::PossibleFall, 1);
        alarms.push(fall.clone(), None);
        alarms.acknowledge(fall.id);
        alarms.push(fall.clone(), None);
        assert_eq!(alarms.unacknowledged(), 0);
        assert!(alarms.popup().is_none());
    }

    #[test]
    fn latency_alert_rearms_only_after_recovery() {
        let mut alarms = AlertLog::default();
        let mut stats = connected(true, 0);
        stats.state_latency = Some(std::time::Duration::from_millis(250));
        alarms.observe_feed(&stats, Some(0));
        assert_eq!(alarms.raised(), 0);
        stats.state_latency = Some(std::time::Duration::from_millis(251));
        alarms.observe_feed(&stats, Some(1));
        assert_eq!(alarms.raised(), 1);
        alarms.acknowledge_routine();
        alarms.observe_feed(&stats, Some(2));
        assert_eq!(alarms.unacknowledged(), 0);
        alarms.observe_feed(&connected(true, 0), Some(3));
        alarms.observe_feed(&stats, Some(4));
        assert_eq!(alarms.unacknowledged(), 1);
    }

    #[test]
    fn alert_kinds_map_to_priorities() {
        let mut alarms = AlertLog::default();
        alarms.push(alert(AlertKind::ZoneEntry, 1), None);
        alarms.push(alert(AlertKind::PossibleFall, 2), None);
        let ordered: Vec<_> = alarms.ordered().collect();
        assert_eq!(ordered[0].priority(), Priority::High);
        assert_eq!(ordered[0].title(), "Possible fall");
        assert_eq!(ordered[1].priority(), Priority::Medium);
        assert_eq!(ordered[1].detail(), "Track 1 · Zone 2");
        assert_eq!(alarms.unacknowledged_high(), 1);
    }

    #[test]
    fn acknowledged_alarms_sink_and_bulk_ack_skips_falls() {
        let mut alarms = AlertLog::default();
        alarms.push(alert(AlertKind::PossibleFall, 1), None);
        alarms.push(alert(AlertKind::ZoneEntry, 2), None);
        alarms.push(alert(AlertKind::ZoneEntry, 3), None);
        assert!(alarms.has_unacknowledged_routine());

        alarms.acknowledge_routine();
        assert_eq!(alarms.unacknowledged(), 1, "the fall stays open");
        assert!(!alarms.has_unacknowledged_routine());
        let ids: Vec<u64> = alarms.ordered().filter_map(Alarm::pipeline_id).collect();
        assert_eq!(ids, [1, 3, 2], "open fall first, then newest acknowledged");

        assert!(alarms.acknowledge(1));
        assert!(!alarms.acknowledge(99));
        assert_eq!(alarms.unacknowledged(), 0);
    }

    #[test]
    fn popup_shows_newest_open_fall_until_dismissed() {
        let mut alarms = AlertLog::default();
        assert!(alarms.popup().is_none());
        alarms.push(alert(AlertKind::PossibleFall, 1), None);
        alarms.push(alert(AlertKind::PossibleFall, 2), None);
        assert_eq!(alarms.popup().and_then(Alarm::pipeline_id), Some(2));

        alarms.dismiss_popup(2);
        assert_eq!(alarms.popup().and_then(Alarm::pipeline_id), Some(1));
        assert_eq!(
            alarms.unacknowledged_high(),
            2,
            "dismissing does not acknowledge"
        );
        alarms.acknowledge(1);
        assert!(alarms.popup().is_none());
    }

    #[test]
    fn feed_conditions_raise_one_low_alarm_each() {
        let mut alarms = AlertLog::default();
        alarms.observe_feed(&connected(true, 0), None);
        assert_eq!(alarms.raised(), 0);

        alarms.observe_feed(&connected(false, 0), Some(5));
        alarms.observe_feed(&connected(false, 0), Some(6));
        assert_eq!(alarms.raised(), 1);
        assert_eq!(alarms.ordered().next().unwrap().priority(), Priority::Low);
        assert_eq!(alarms.ordered().next().unwrap().session_ns(), Some(5));

        alarms.observe_feed(&connected(true, 3), None);
        alarms.observe_feed(&connected(true, 5), None);
        assert_eq!(alarms.raised(), 2, "drops are merged into one alarm");
        let dropped = alarms.ordered().next().unwrap();
        assert_eq!(dropped.condition(), Some(Condition::UpdatesDropped));
        assert!(
            dropped.detail().starts_with("5 map updates"),
            "{}",
            dropped.detail()
        );

        alarms.acknowledge(dropped.id());
        alarms.observe_feed(&connected(true, 6), None);
        assert_eq!(alarms.raised(), 3, "a new drop after acknowledging is new");
    }

    #[test]
    fn rail_keeps_a_bounded_history_and_never_drops_open_falls_first() {
        let mut alarms = AlertLog::default();
        alarms.push(alert(AlertKind::PossibleFall, 0), None);
        for t in 1..=MAX_ALERTS as u64 + 10 {
            alarms.push(alert(AlertKind::ZoneEntry, t), None);
        }
        assert_eq!(alarms.ordered().len(), MAX_ALERTS);
        assert_eq!(alarms.unacknowledged_high(), 1);
        assert_eq!(alarms.raised(), MAX_ALERTS as u64 + 11);
    }

    #[test]
    fn flashing_is_capped_at_three_hertz() {
        let changes = |hz| {
            (0..1000)
                .map(|ms| flash_on(f64::from(ms) / 1000.0, hz))
                .collect::<Vec<_>>()
                .windows(2)
                .filter(|w| w[0] != w[1])
                .count()
        };
        assert_eq!(changes(2.0), 3, "2 Hz: on, off, on, off within one second");
        assert!(changes(50.0) <= 6, "rate clamped to 3 Hz");
        assert!(flash_on(0.7, 0.0), "no flashing means steady on");
    }
}
