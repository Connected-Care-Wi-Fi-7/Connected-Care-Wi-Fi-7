//! Alarm state behind the alert rail: priorities, acknowledgement and
//! technical conditions. Drawing lives in `ui::alert_rail`.
//!
//! Priorities are adapted from IEC 60601-1-8 (inspiration only, no compliance
//! claim): high for a possible fall, medium for zone events, low for technical
//! conditions such as a disconnected feed or dropped updates.

use bevy::prelude::*;
use cc_core::{Alert, AlertKind};

use crate::bridge::{AlertReceived, BridgeStats, LatestOccupancy};

/// The rail keeps at most this many alarms; the oldest acknowledged go first.
pub const MAX_ALARMS: usize = 200;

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
}

/// One entry in the alert rail.
#[derive(Clone, Debug, PartialEq)]
pub struct Alarm {
    /// Unique within this session.
    pub id: u64,
    /// How urgent it is.
    pub priority: Priority,
    /// Short plain-English title.
    pub title: String,
    /// One sentence of detail.
    pub detail: String,
    /// Session time in nanoseconds, if known.
    pub session_ns: Option<u64>,
    /// The track involved, if any.
    pub track_id: Option<u64>,
    /// Set for technical conditions raised by the viewer.
    pub condition: Option<Condition>,
    /// How many times it happened; above 1 for merged technical conditions.
    pub occurrences: u64,
    /// Whether a caregiver has acknowledged it.
    pub acknowledged: bool,
    /// Whether the care-alert pop-up was dismissed without acknowledging.
    pub popup_dismissed: bool,
}

/// All alarms of this session.
#[derive(Resource, Debug, Default)]
pub struct Alarms {
    entries: Vec<Alarm>,
    next_id: u64,
    raised: u64,
    feed_seen: Option<bool>,
    dropped_seen: u64,
}

impl Alarms {
    fn push(&mut self, mut alarm: Alarm) {
        alarm.id = self.next_id;
        self.next_id += 1;
        self.raised += 1;
        self.entries.push(alarm);
        while self.entries.len() > MAX_ALARMS {
            let oldest = self
                .entries
                .iter()
                .position(|a| a.acknowledged)
                .or_else(|| {
                    self.entries
                        .iter()
                        .position(|a| a.priority != Priority::High)
                })
                .unwrap_or(0);
            self.entries.remove(oldest);
        }
    }

    fn new_alarm(priority: Priority, title: &str, detail: String) -> Alarm {
        Alarm {
            id: 0,
            priority,
            title: title.to_owned(),
            detail,
            session_ns: None,
            track_id: None,
            condition: None,
            occurrences: 1,
            acknowledged: false,
            popup_dismissed: false,
        }
    }

    /// Adds an alert from the pipeline.
    pub fn raise_alert(&mut self, alert: &Alert) {
        let track = alert
            .track_id
            .map_or_else(|| "Someone".to_owned(), |id| format!("Track {id}"));
        let mut alarm = match alert.kind {
            AlertKind::PossibleFall => Self::new_alarm(
                Priority::High,
                "Possible fall",
                format!("{track} may have fallen. Check on them now."),
            ),
            AlertKind::ZoneEntry => {
                let zone = alert
                    .zone_id
                    .map_or_else(|| "a zone".to_owned(), |id| format!("zone {id}"));
                Self::new_alarm(
                    Priority::Medium,
                    "Zone entry",
                    format!("{track} entered {zone}."),
                )
            }
        };
        alarm.session_ns = Some(alert.timestamp);
        alarm.track_id = alert.track_id;
        self.push(alarm);
    }

    /// Raises low-priority alarms when the feed disconnects or drops updates.
    pub fn observe_feed(&mut self, stats: &BridgeStats, session_ns: Option<u64>) {
        if self.feed_seen != Some(stats.connected) {
            if !stats.connected && !self.has_open(Condition::FeedDisconnected) {
                let mut alarm = Self::new_alarm(
                    Priority::Low,
                    "Feed disconnected",
                    "No data is arriving. The map shows the last known state.".to_owned(),
                );
                alarm.condition = Some(Condition::FeedDisconnected);
                alarm.session_ns = session_ns;
                self.push(alarm);
            }
            self.feed_seen = Some(stats.connected);
        }

        if stats.dropped > self.dropped_seen {
            let new = stats.dropped - self.dropped_seen;
            let open = self
                .entries
                .iter_mut()
                .find(|a| a.condition == Some(Condition::UpdatesDropped) && !a.acknowledged);
            match open {
                Some(alarm) => {
                    alarm.occurrences += new;
                    alarm.detail = dropped_detail(alarm.occurrences);
                    alarm.session_ns = session_ns;
                }
                None => {
                    let mut alarm =
                        Self::new_alarm(Priority::Low, "Updates dropped", dropped_detail(new));
                    alarm.condition = Some(Condition::UpdatesDropped);
                    alarm.occurrences = new;
                    alarm.session_ns = session_ns;
                    self.push(alarm);
                }
            }
        }
        self.dropped_seen = stats.dropped;
    }

    fn has_open(&self, condition: Condition) -> bool {
        self.entries
            .iter()
            .any(|a| a.condition == Some(condition) && !a.acknowledged)
    }

    /// Marks an alarm as acknowledged. Returns false if there is no such alarm.
    pub fn acknowledge(&mut self, id: u64) -> bool {
        let found = self.entries.iter_mut().find(|a| a.id == id);
        found.map(|alarm| alarm.acknowledged = true).is_some()
    }

    /// Acknowledges every medium and low alarm. High alarms are acknowledged one
    /// at a time, so a fall is never cleared in bulk.
    pub fn acknowledge_routine(&mut self) {
        for alarm in &mut self.entries {
            if alarm.priority != Priority::High {
                alarm.acknowledged = true;
            }
        }
    }

    /// Hides the care-alert pop-up for an alarm; it stays open in the rail.
    pub fn dismiss_popup(&mut self, id: u64) {
        if let Some(alarm) = self.entries.iter_mut().find(|a| a.id == id) {
            alarm.popup_dismissed = true;
        }
    }

    /// Number of alarms not yet acknowledged.
    pub fn unacknowledged(&self) -> usize {
        self.entries.iter().filter(|a| !a.acknowledged).count()
    }

    /// Number of high alarms not yet acknowledged.
    pub fn unacknowledged_high(&self) -> usize {
        self.entries
            .iter()
            .filter(|a| !a.acknowledged && a.priority == Priority::High)
            .count()
    }

    /// Whether any medium or low alarm is waiting.
    pub fn has_unacknowledged_routine(&self) -> bool {
        self.entries
            .iter()
            .any(|a| !a.acknowledged && a.priority != Priority::High)
    }

    /// Alarms raised since start-up, including any no longer kept.
    pub fn raised(&self) -> u64 {
        self.raised
    }

    /// Rail order: unacknowledged first, most urgent first, newest first;
    /// then acknowledged, newest first.
    pub fn ordered(&self) -> Vec<&Alarm> {
        let mut alarms: Vec<&Alarm> = self.entries.iter().collect();
        alarms.sort_by(|a, b| {
            a.acknowledged
                .cmp(&b.acknowledged)
                .then_with(|| {
                    if a.acknowledged {
                        std::cmp::Ordering::Equal
                    } else {
                        a.priority.cmp(&b.priority)
                    }
                })
                .then_with(|| b.id.cmp(&a.id))
        });
        alarms
    }

    /// The newest high alarm that still needs the care-alert pop-up.
    pub fn popup(&self) -> Option<&Alarm> {
        self.entries
            .iter()
            .rev()
            .find(|a| a.priority == Priority::High && !a.acknowledged && !a.popup_dismissed)
    }
}

fn dropped_detail(count: u64) -> String {
    format!("{count} map updates were skipped because the viewer fell behind.")
}

/// Whether a flashing alarm is in its "on" phase at `seconds`. The rate is
/// capped at [MAX_FLASH_HZ].
pub fn flash_on(seconds: f64, hz: f32) -> bool {
    let hz = f64::from(hz.clamp(0.0, MAX_FLASH_HZ));
    hz <= 0.0 || (seconds * hz).fract() < 0.5
}

/// Collects alerts and technical conditions into [Alarms].
pub struct AlarmsPlugin;

impl Plugin for AlarmsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Alarms>()
            .add_systems(Update, collect_alarms);
    }
}

fn collect_alarms(
    mut received: MessageReader<AlertReceived>,
    stats: Res<BridgeStats>,
    occupancy: Res<LatestOccupancy>,
    mut alarms: ResMut<Alarms>,
) {
    for AlertReceived(alert) in received.read() {
        alarms.raise_alert(alert);
    }
    let session_ns = occupancy.0.as_ref().map(|frame| frame.timestamp);
    alarms.observe_feed(&stats, session_ns);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(kind: AlertKind, timestamp: u64) -> Alert {
        Alert {
            id: 0,
            timestamp,
            kind,
            track_id: Some(1),
            zone_id: Some(2),
        }
    }

    fn connected(connected: bool, dropped: u64) -> BridgeStats {
        BridgeStats {
            received: 0,
            dropped,
            connected,
        }
    }

    #[test]
    fn alert_kinds_map_to_priorities() {
        let mut alarms = Alarms::default();
        alarms.raise_alert(&alert(AlertKind::ZoneEntry, 1));
        alarms.raise_alert(&alert(AlertKind::PossibleFall, 2));
        let ordered = alarms.ordered();
        assert_eq!(ordered[0].priority, Priority::High);
        assert_eq!(ordered[0].title, "Possible fall");
        assert_eq!(ordered[1].priority, Priority::Medium);
        assert_eq!(ordered[1].detail, "Track 1 entered zone 2.");
        assert_eq!(alarms.unacknowledged_high(), 1);
    }

    #[test]
    fn acknowledged_alarms_sink_and_bulk_ack_skips_falls() {
        let mut alarms = Alarms::default();
        alarms.raise_alert(&alert(AlertKind::PossibleFall, 1));
        alarms.raise_alert(&alert(AlertKind::ZoneEntry, 2));
        alarms.raise_alert(&alert(AlertKind::ZoneEntry, 3));
        assert!(alarms.has_unacknowledged_routine());

        alarms.acknowledge_routine();
        assert_eq!(alarms.unacknowledged(), 1, "the fall stays open");
        assert!(!alarms.has_unacknowledged_routine());
        let ids: Vec<u64> = alarms.ordered().iter().map(|a| a.id).collect();
        assert_eq!(ids, [0, 2, 1], "open fall first, then newest acknowledged");

        assert!(alarms.acknowledge(0));
        assert!(!alarms.acknowledge(99));
        assert_eq!(alarms.unacknowledged(), 0);
    }

    #[test]
    fn popup_shows_newest_open_fall_until_dismissed() {
        let mut alarms = Alarms::default();
        assert!(alarms.popup().is_none());
        alarms.raise_alert(&alert(AlertKind::PossibleFall, 1));
        alarms.raise_alert(&alert(AlertKind::PossibleFall, 2));
        assert_eq!(alarms.popup().map(|a| a.id), Some(1));

        alarms.dismiss_popup(1);
        assert_eq!(alarms.popup().map(|a| a.id), Some(0));
        assert_eq!(
            alarms.unacknowledged_high(),
            2,
            "dismissing does not acknowledge"
        );
        alarms.acknowledge(0);
        assert!(alarms.popup().is_none());
    }

    #[test]
    fn feed_conditions_raise_one_low_alarm_each() {
        let mut alarms = Alarms::default();
        alarms.observe_feed(&connected(true, 0), None);
        assert_eq!(alarms.raised(), 0);

        alarms.observe_feed(&connected(false, 0), Some(5));
        alarms.observe_feed(&connected(false, 0), Some(6));
        assert_eq!(alarms.raised(), 1);
        assert_eq!(alarms.ordered()[0].priority, Priority::Low);
        assert_eq!(alarms.ordered()[0].session_ns, Some(5));

        alarms.observe_feed(&connected(true, 3), None);
        alarms.observe_feed(&connected(true, 5), None);
        assert_eq!(alarms.raised(), 2, "drops are merged into one alarm");
        let dropped = alarms.ordered()[0];
        assert_eq!(dropped.condition, Some(Condition::UpdatesDropped));
        assert!(
            dropped.detail.starts_with("5 map updates"),
            "{}",
            dropped.detail
        );

        alarms.acknowledge(dropped.id);
        alarms.observe_feed(&connected(true, 6), None);
        assert_eq!(alarms.raised(), 3, "a new drop after acknowledging is new");
    }

    #[test]
    fn rail_keeps_a_bounded_history_and_never_drops_open_falls_first() {
        let mut alarms = Alarms::default();
        alarms.raise_alert(&alert(AlertKind::PossibleFall, 0));
        for t in 0..MAX_ALARMS as u64 + 10 {
            alarms.raise_alert(&alert(AlertKind::ZoneEntry, t));
        }
        assert_eq!(alarms.ordered().len(), MAX_ALARMS);
        assert_eq!(alarms.unacknowledged_high(), 1);
        assert_eq!(alarms.raised(), MAX_ALARMS as u64 + 11);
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
