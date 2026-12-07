//! The dashboard alert sink: delivers alerts to the viewer's alert panel.

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use cc_core::{Alert, AlertSink, AlertSinkError};

use crate::bridge::{PipelineOutput, PipelineSender};

/// How long [`DashboardSink::publish`] waits for the panel to show an alert.
/// The panel normally confirms within one or two frames.
pub const DEFAULT_DISPLAY_TIMEOUT: Duration = Duration::from_millis(100);

/// Publishes alerts to the viewer's alert panel through the bridge.
///
/// `Ok(())` from [`AlertSink::publish`] means the alert is displayed in the
/// alert panel: the panel drew it, with its window open and not collapsed.
/// If the viewer has closed, or the panel does not confirm within the
/// timeout, `publish` returns an error so the caller can retry. Resending an
/// alert that did reach the panel does not add it twice.
///
/// `publish` blocks for up to the timeout, so call it from a pipeline thread,
/// never from a Bevy system.
#[derive(Debug)]
pub struct DashboardSink {
    sender: PipelineSender,
    shown: Receiver<u64>,
    timeout: Duration,
}

/// The viewer's end of the confirmations. Insert it as a resource; the alert
/// panel uses it to report each alert it has drawn.
#[derive(Resource, Debug)]
pub struct AlertConfirmations(Sender<u64>);

impl AlertConfirmations {
    /// Reports that the alert with this ID is displayed. Ignored if the sink
    /// has gone away.
    pub fn confirm(&self, id: u64) {
        let _ = self.0.send(id);
    }
}

impl DashboardSink {
    /// Creates a sink that sends through `sender` and waits up to `timeout`
    /// for each alert to be displayed. Insert the returned
    /// [`AlertConfirmations`] into the app.
    pub fn new(sender: PipelineSender, timeout: Duration) -> (Self, AlertConfirmations) {
        let (tx, rx) = mpsc::channel();
        let sink = Self {
            sender,
            shown: rx,
            timeout,
        };
        (sink, AlertConfirmations(tx))
    }
}

impl AlertSink for DashboardSink {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        // Confirmations left over from an earlier timed-out attempt are stale.
        while self.shown.try_recv().is_ok() {}
        self.sender
            .send(PipelineOutput::Alert(alert.clone()))
            .map_err(|_| failed(io::ErrorKind::BrokenPipe, "the viewer has closed"))?;

        let deadline = Instant::now() + self.timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.shown.recv_timeout(left) {
                Ok(id) if id == alert.id => return Ok(()),
                // Another alert's confirmation; keep waiting for this one.
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(failed(
                        io::ErrorKind::TimedOut,
                        "the alert panel did not show the alert in time",
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(failed(io::ErrorKind::BrokenPipe, "the viewer has closed"));
                }
            }
        }
    }
}

fn failed(kind: io::ErrorKind, message: &'static str) -> AlertSinkError {
    AlertSinkError::PublishFailed {
        source: Box::new(io::Error::new(kind, message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert_log::AlertLogPlugin;
    use crate::bridge::{self, BridgePlugin};
    use cc_core::AlertKind;
    use std::thread;

    fn alert(id: u64) -> Alert {
        Alert {
            id,
            timestamp: 0,
            kind: AlertKind::PossibleFall,
            track_id: Some(1),
            zone_id: None,
        }
    }

    /// A headless viewer with the bridge and alert log, but no panel: the
    /// test plays the panel by confirming what the log holds.
    fn viewer() -> (App, PipelineSender) {
        let mut app = App::new();
        app.add_plugins((BridgePlugin, AlertLogPlugin));
        let (tx, rx) = bridge::channel();
        app.insert_resource(rx);
        (app, tx)
    }

    /// Runs one frame, then confirms every row, as the panel does when all
    /// of them fit on screen.
    fn draw_frame(app: &mut App, confirmations: &AlertConfirmations) {
        app.update();
        let mut log = app.world_mut().resource_mut::<crate::alert_log::AlertLog>();
        let drawn: Vec<u64> = log.entries().iter().map(|e| e.alert.id).collect();
        for id in log.confirm_drawn(&drawn) {
            confirmations.confirm(id);
        }
    }

    #[test]
    fn publish_succeeds_once_the_panel_shows_the_alert() {
        let (mut app, tx) = viewer();
        let (mut sink, confirmations) = DashboardSink::new(tx, Duration::from_secs(5));
        let publisher = thread::spawn(move || sink.publish(&alert(7)).is_ok());
        // Keep drawing frames until the publisher has its answer.
        while !publisher.is_finished() {
            draw_frame(&mut app, &confirmations);
            thread::yield_now();
        }
        assert!(publisher.join().unwrap());
    }

    #[test]
    fn publish_times_out_when_nothing_is_shown() {
        let (_app, tx) = viewer();
        let (mut sink, _confirmations) = DashboardSink::new(tx, Duration::from_millis(10));
        let err = sink.publish(&alert(1)).unwrap_err();
        let AlertSinkError::PublishFailed { source } = err;
        let io = source.downcast_ref::<io::Error>().unwrap();
        assert_eq!(io.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn publish_fails_when_the_viewer_has_closed() {
        let (app, tx) = viewer();
        let (mut sink, confirmations) = DashboardSink::new(tx, Duration::from_secs(5));
        drop(app);
        drop(confirmations);
        assert!(sink.publish(&alert(1)).is_err());
    }

    #[test]
    fn a_confirmation_for_another_alert_does_not_count() {
        let (_app, tx) = viewer();
        let (mut sink, confirmations) = DashboardSink::new(tx, Duration::from_millis(20));
        let publisher = thread::spawn(move || sink.publish(&alert(2)));
        confirmations.confirm(1);
        assert!(publisher.join().unwrap().is_err());
    }
}
