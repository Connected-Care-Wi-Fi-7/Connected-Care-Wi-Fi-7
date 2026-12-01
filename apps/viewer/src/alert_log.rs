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
}

impl AlertLog {
    /// Adds a new, unacknowledged alert at the front of the log.
    pub fn push(&mut self, alert: Alert, latency: Option<Duration>) {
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

    /// All entries, newest first.
    pub fn entries(&self) -> &VecDeque<AlertEntry> {
        &self.entries
    }

    /// Number of alerts not yet acknowledged.
    pub fn unacknowledged(&self) -> usize {
        self.unacknowledged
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
    fn log_drops_the_oldest_past_the_cap() {
        let mut log = AlertLog::default();
        for id in 0..=MAX_ALERTS as u64 {
            log.push(alert(id), None);
        }
        assert_eq!(log.entries().len(), MAX_ALERTS);
        assert_eq!(log.entries().back().map(|e| e.alert.id), Some(1));
        assert_eq!(log.unacknowledged(), MAX_ALERTS);
    }
}
