//! One bounded session history for alerts from the dashboard sink and local
//! feed conditions. Display confirmation and human acknowledgement are separate.

use std::{
    collections::{HashMap, VecDeque},
    sync::OnceLock,
    time::Duration,
};

use bevy::prelude::*;
use cc_core::Alert;

use crate::{
    alarms::{Alarm, AlarmId, Condition, Priority, Source},
    bridge::{AlertReceived, BridgeStats, LatestOccupancy},
    telemetry::within_target,
};

/// Total history limit, including acknowledged and technical entries.
pub const MAX_ALERTS: usize = 1000;

/// Indices into the newest-first history. Rebuilt only when content or
/// acknowledgement changes, never as a side effect of a new rendered frame.
#[derive(Debug, Default)]
struct Order {
    rows: Vec<usize>,
    open: usize,
    falls: usize,
    popup: Option<usize>,
}

/// The alerts for this session. No data persists across restarts.
#[derive(Resource, Debug, Default)]
pub struct AlertLog {
    entries: VecDeque<Alarm>,
    order: OnceLock<Order>,
    unconfirmed: HashMap<u64, u64>,
    deliveries: u64,
    raised: u64,
    worst_latency: Option<Duration>,
    connected: Option<bool>,
    dropped: u64,
    slow: bool,
}

impl AlertLog {
    /// A retried ID requests another confirmation without creating or reopening an alert.
    pub fn push(&mut self, alert: Alert, latency: Option<Duration>) {
        self.deliveries += 1;
        self.unconfirmed.entry(alert.id).or_insert(self.deliveries);
        if self
            .entries
            .iter()
            .any(|e| e.pipeline_id() == Some(alert.id))
        {
            return;
        }
        self.worst_latency = self.worst_latency.max(latency);
        if within_target(latency) == Some(false) {
            self.technical(Condition::OverTarget, Some(alert.timestamp), 1, latency);
        }
        self.insert(Source::Pipeline(alert), latency);
    }

    fn insert(&mut self, source: Source, latency: Option<Duration>) {
        self.order.take();
        self.raised += 1;
        self.entries.push_front(Alarm {
            source,
            latency,
            acknowledged: false,
            popup_dismissed: false,
        });
        if self.entries.len() > MAX_ALERTS {
            // Prefer the oldest acknowledged entry, then routine entries. Never
            // evict an open fall for a zone entry or a technical condition.
            let oldest = self
                .entries
                .iter()
                .rposition(|a| a.acknowledged)
                .or_else(|| {
                    self.entries
                        .iter()
                        .rposition(|a| a.priority() != Priority::High)
                })
                .unwrap_or(MAX_ALERTS);
            if let Some(id) = self.entries.remove(oldest).and_then(|a| a.pipeline_id()) {
                self.unconfirmed.remove(&id);
            }
        }
    }

    /// Chronological log, newest event first.
    pub fn entries(&self) -> &VecDeque<Alarm> {
        &self.entries
    }

    /// Total since launch, including events no longer retained.
    pub fn raised(&self) -> u64 {
        self.raised
    }

    /// Confirm each waiting ID once, only when its card was actually visible.
    pub fn confirm_drawn(&mut self, drawn: &[u64]) -> Vec<u64> {
        // Preserve delivery order, even when priority order is different.
        let mut ready: Vec<_> = drawn
            .iter()
            .filter_map(|id| self.unconfirmed.remove(id).map(|seq| (seq, *id)))
            .collect();
        ready.sort_unstable();
        ready.into_iter().map(|(_, id)| id).collect()
    }

    /// Worst alert latency measured over the whole session, excluding state frames.
    pub fn worst_latency(&self) -> Option<Duration> {
        self.worst_latency
    }
}

/// Keeps the [`AlertLog`] up to date from incoming alerts.
pub struct AlertLogPlugin;

impl Plugin for AlertLogPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AlertLog>()
            .add_systems(Update, record_alerts);
    }
}

fn record_alerts(mut received: MessageReader<AlertReceived>, mut log: ResMut<AlertLog>) {
    for AlertReceived { alert, latency } in received.read() {
        log.push(alert.clone(), *latency);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::AlertKind;

    fn alert(id: u64) -> Alert {
        Alert {
            id,
            timestamp: id * 1_000_000,
            kind: AlertKind::ZoneEntry,
            track_id: Some(1),
            zone_id: Some(1),
        }
    }

    fn ids(log: &AlertLog) -> Vec<u64> {
        log.entries().iter().map(|e| e.alert.id).collect()
    }

    #[test]
    fn newest_alert_comes_first() {
        let mut log = AlertLog::default();
        for id in 1..=3 {
            log.push(alert(id), None);
        }
        assert_eq!(ids(&log), vec![3, 2, 1]);
        assert_eq!(log.unacknowledged(), 3);
    }

    #[test]
    fn acknowledging_targets_the_alert_by_id() {
        let mut log = AlertLog::default();
        for id in 1..=150 {
            log.push(alert(id), None);
        }
        assert!(log.acknowledge(42));
        assert!(!log.acknowledge(42), "already acknowledged");
        assert!(!log.acknowledge(999), "no such alert");
        let acked: Vec<u64> = log
            .entries()
            .iter()
            .filter(|e| e.acknowledged)
            .map(|e| e.alert.id)
            .collect();
        assert_eq!(acked, vec![42]);
        assert_eq!(log.unacknowledged(), 149);
    }

    #[test]
    fn log_drops_the_oldest_past_the_cap() {
        let mut log = AlertLog::default();
        log.push(alert(0), None);
        log.acknowledge(0);
        for id in 1..=MAX_ALERTS as u64 {
            log.push(alert(id), None);
        }
        assert_eq!(log.entries().len(), MAX_ALERTS);
        assert_eq!(log.entries().back().map(|e| e.alert.id), Some(1));
        assert_eq!(
            log.unacknowledged(),
            MAX_ALERTS,
            "dropping an acknowledged alert"
        );

        log.push(alert(MAX_ALERTS as u64 + 1), None);
        assert_eq!(
            log.unacknowledged(),
            MAX_ALERTS,
            "dropping an unacknowledged alert"
        );
    }

    #[test]
    fn worst_latency_is_the_highest_seen() {
        let mut log = AlertLog::default();
        log.push(alert(1), Some(Duration::from_millis(40)));
        log.push(alert(2), None);
        log.push(alert(3), Some(Duration::from_millis(12)));
        assert_eq!(log.worst_latency(), Some(Duration::from_millis(40)));
    }

    #[test]
    fn a_resent_alert_is_not_added_twice_but_is_confirmed_again() {
        let mut log = AlertLog::default();
        log.push(alert(1), None);
        assert_eq!(log.confirm_drawn(&[1]), vec![1]);
        log.push(alert(1), None);
        assert_eq!(ids(&log), vec![1]);
        assert_eq!(log.unacknowledged(), 1);
        assert_eq!(log.confirm_drawn(&[1]), vec![1]);
        assert!(log.confirm_drawn(&[1]).is_empty());
    }

    #[test]
    fn only_drawn_alerts_are_confirmed() {
        let mut log = AlertLog::default();
        for id in 1..=3 {
            log.push(alert(id), None);
        }
        // Alert 1 is scrolled out of view or filtered out.
        assert_eq!(log.confirm_drawn(&[3, 2]), vec![2, 3]);
        assert!(log.confirm_drawn(&[3, 2]).is_empty());
        // Once its row is drawn, it is confirmed.
        assert_eq!(log.confirm_drawn(&[1]), vec![1]);
    }

    #[test]
    fn a_resend_before_drawing_waits_once() {
        let mut log = AlertLog::default();
        log.push(alert(1), None);
        log.push(alert(1), None);
        assert_eq!(log.confirm_drawn(&[1]), vec![1]);
    }

    #[test]
    fn waiting_ids_are_capped_like_the_log() {
        let mut log = AlertLog::default();
        for id in 0..=MAX_ALERTS as u64 {
            log.push(alert(id), None);
        }
        let all: Vec<u64> = (0..=MAX_ALERTS as u64).collect();
        let confirmed = log.confirm_drawn(&all);
        assert_eq!(confirmed.len(), MAX_ALERTS);
        assert_eq!(confirmed.first(), Some(&1), "the oldest is dropped");
    }
}
