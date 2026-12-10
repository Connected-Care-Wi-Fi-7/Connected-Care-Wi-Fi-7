//! The alerts received this session, newest first, with acknowledgement state.
//!
//! The alert panel (`ui.rs`) draws this log; this module holds the state so it
//! can be tested without a window. History is not kept across restarts.

use std::collections::VecDeque;
use std::time::Duration;

use bevy::prelude::*;
use cc_core::Alert;

use crate::bridge::AlertReceived;

/// Most alerts kept. Past this, the oldest is dropped so a long session
/// cannot grow the log without bound.
pub const MAX_ALERTS: usize = 1000;

/// One alert as shown in the panel.
#[derive(Debug, Clone)]
pub struct AlertEntry {
    /// The alert as raised by the pipeline.
    pub alert: Alert,
    /// Time from the alert's timestamp to its arrival in the viewer, if known.
    pub latency: Option<Duration>,
    /// Whether a user has acknowledged the alert.
    pub acknowledged: bool,
}

/// The session's alerts, newest first.
#[derive(Resource, Debug, Default)]
pub struct AlertLog {
    entries: VecDeque<AlertEntry>,
    unacknowledged: usize,
    worst_latency: Option<Duration>,
    /// IDs that arrived and have not yet been drawn by the alert panel,
    /// oldest first.
    unconfirmed: VecDeque<u64>,
}

impl AlertLog {
    /// Adds a new, unacknowledged alert at the front of the log.
    ///
    /// An alert whose ID is already in the log is not added again: a sink
    /// that retries after a missed confirmation resends the same alert. Either
    /// way the ID waits until the panel draws its row.
    pub fn push(&mut self, alert: Alert, latency: Option<Duration>) {
        if !self.unconfirmed.contains(&alert.id) {
            self.unconfirmed.push_back(alert.id);
            // Rows that are never drawn are never confirmed; keep this as
            // bounded as the log.
            if self.unconfirmed.len() > MAX_ALERTS {
                self.unconfirmed.pop_front();
            }
        }
        if self.entries.iter().any(|e| e.alert.id == alert.id) {
            return;
        }
        self.worst_latency = self.worst_latency.max(latency);
        self.entries.push_front(AlertEntry {
            alert,
            latency,
            acknowledged: false,
        });
        self.unacknowledged += 1;
        if self.entries.len() > MAX_ALERTS
            && let Some(oldest) = self.entries.pop_back()
            && !oldest.acknowledged
        {
            self.unacknowledged -= 1;
        }
    }

    /// Acknowledges the alert with this ID. Returns `false` if no
    /// unacknowledged alert has that ID.
    pub fn acknowledge(&mut self, id: u64) -> bool {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.alert.id == id && !e.acknowledged);
        match entry {
            Some(entry) => {
                entry.acknowledged = true;
                self.unacknowledged -= 1;
                true
            }
            None => false,
        }
    }

    /// All entries, newest first.
    pub fn entries(&self) -> &VecDeque<AlertEntry> {
        &self.entries
    }

    /// Number of alerts not yet acknowledged.
    pub fn unacknowledged(&self) -> usize {
        self.unacknowledged
    }

    /// Takes the waiting IDs among `drawn`, the alerts whose rows the panel
    /// has just drawn, so it can confirm them as displayed. Alerts that were
    /// not drawn (scrolled out of view or hidden by a filter) keep waiting.
    pub fn confirm_drawn(&mut self, drawn: &[u64]) -> Vec<u64> {
        let mut confirmed = Vec::new();
        self.unconfirmed.retain(|id| {
            let shown = drawn.contains(id);
            if shown {
                confirmed.push(*id);
            }
            !shown
        });
        confirmed
    }

    /// The highest alert latency seen this session, if any was measured.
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
