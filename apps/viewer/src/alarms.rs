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

