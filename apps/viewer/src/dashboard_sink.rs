//! The dashboard alert sink: delivers alerts to the viewer's alert panel.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use cc_core::{Alert, AlertSink, AlertSinkError};
use cc_pipeline::IngestClock;

use crate::bridge::PipelineSender;

/// How long [`DashboardSink::publish`] waits for an open panel to show an
/// alert. The panel normally confirms within one or two frames.
pub const DEFAULT_DISPLAY_TIMEOUT: Duration = Duration::from_millis(100);

/// Publishes alerts to the viewer's alert panel through the bridge.
///
/// Only the viewer can build one, because it needs the viewer's end of the
/// bridge. The viewer builds it and hands it to `cc-pipeline`.
///
/// `Ok(())` from [`AlertSink::publish`] means the alert is displayed in the
/// alert panel: the panel drew its row, with the window open and not
/// collapsed, the row scrolled into view and not hidden by a filter.
///
/// `publish` returns an error so the caller can retry when:
///
/// - the viewer has closed;
/// - the panel is collapsed, or has not been drawn yet. This fails at once,
///   without waiting, so this sink adds no latency for a collapsed panel and
///   a retrying caller does not wait on every attempt. A retrying caller still
///   sleeps between attempts: with `cc-alerts` retries, as for real-stage
///   launches, each failed alert holds the alerts stage for the retry delays.
///   The alert is still added to the log, so it is there when the panel is
///   opened;
/// - the panel is open but does not confirm within the timeout.
///
/// Resending an alert that did reach the panel does not add it twice.
///
/// While the panel is open, `publish` blocks until it confirms (normally one
/// or two frames) or the timeout passes, so call it from a pipeline thread,
/// never from a Bevy system.
#[derive(Debug)]
pub struct DashboardSink {
    sender: PipelineSender,
    shown: Receiver<u64>,
    panel_open: Arc<AtomicBool>,
    timeout: Duration,
    ingest_clock: Option<IngestClock>,
}

/// The viewer's end of the confirmations. Insert it as a resource; the alert
/// panel uses it to report whether it is open and each alert it has drawn.
#[derive(Resource, Debug)]
pub struct AlertConfirmations {
    shown: Sender<u64>,
    panel_open: Arc<AtomicBool>,
}

impl AlertConfirmations {
    /// Reports that the alert with this ID is displayed. Ignored if the sink
    /// has gone away.
    pub fn confirm(&self, id: u64) {
        let _ = self.shown.send(id);
    }

    /// Reports whether the alert panel was drawn open (not collapsed) this
    /// frame. Until the first call, the panel counts as not open.
    pub fn set_panel_open(&self, open: bool) {
        self.panel_open.store(open, Ordering::Relaxed);
    }
}

impl DashboardSink {
    /// Creates a sink that sends through `sender` and waits up to `timeout`
    /// for each alert to be displayed. Insert the returned
    /// [`AlertConfirmations`] into the app.
    pub fn new(sender: PipelineSender, timeout: Duration) -> (Self, AlertConfirmations) {
        let (tx, rx) = mpsc::channel();
        let panel_open = Arc::new(AtomicBool::new(false));
        let sink = Self {
            sender,
            shown: rx,
            panel_open: Arc::clone(&panel_open),
            timeout,
            ingest_clock: None,
        };
        let confirmations = AlertConfirmations {
            shown: tx,
            panel_open,
        };
        (sink, confirmations)
    }
}

impl AlertSink for DashboardSink {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        let ingested_at = self.ingest_clock.as_ref().and_then(IngestClock::get);
        self.publish_timed(alert, ingested_at)
    }
}

impl DashboardSink {
    /// Measures each alert's latency from the ingest time of the frame that
    /// raised it, when `cc-pipeline` publishes to this sink itself.
    pub(crate) fn with_ingest_clock(mut self, clock: IngestClock) -> Self {
        self.ingest_clock = Some(clock);
        self
    }
}

impl DashboardSink {
    /// Deliver a pipeline alert using the same clock as the frame that
    /// generated it. The demo uses the bridge's session clock.
    pub(crate) fn publish_timed(
        &mut self,
        alert: &Alert,
        ingested_at: Option<Instant>,
    ) -> Result<(), AlertSinkError> {
        // Confirmations left over from an earlier timed-out attempt are stale.
        while self.shown.try_recv().is_ok() {}
        self.sender
            .send_alert(alert.clone(), ingested_at)
            .map_err(|_| failed(io::ErrorKind::BrokenPipe, "the viewer has closed"))?;
        if !self.panel_open.load(Ordering::Relaxed) {
            return Err(failed(
                io::ErrorKind::Other,
                "the alert panel is collapsed, so the alert is not displayed",
            ));
        }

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
        let drawn: Vec<u64> = log
            .entries()
            .iter()
            .filter_map(|e| e.pipeline_id())
            .collect();
        for id in log.confirm_drawn(&drawn) {
            confirmations.confirm(id);
        }
    }

    /// The kind of the I/O error inside a sink error.
    fn kind(err: AlertSinkError) -> io::ErrorKind {
        let AlertSinkError::PublishFailed { source } = err;
        source.downcast_ref::<io::Error>().unwrap().kind()
    }

    fn logged(app: &App, id: u64) -> bool {
        let log = app.world().resource::<crate::alert_log::AlertLog>();
        log.entries().iter().any(|e| e.pipeline_id() == Some(id))
    }

    #[test]
    fn publish_succeeds_once_the_panel_shows_the_alert() {
        let (mut app, tx) = viewer();
        let (mut sink, confirmations) = DashboardSink::new(tx, Duration::from_secs(5));
        confirmations.set_panel_open(true);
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
        let (mut sink, confirmations) = DashboardSink::new(tx, Duration::from_millis(10));
        confirmations.set_panel_open(true);
        let err = sink.publish(&alert(1)).unwrap_err();
        assert_eq!(kind(err), io::ErrorKind::TimedOut);
    }

    #[test]
    fn publish_fails_at_once_when_the_panel_is_collapsed() {
        let (mut app, tx) = viewer();
        let (mut sink, _confirmations) = DashboardSink::new(tx, Duration::from_secs(5));
        let started = Instant::now();
        let err = sink.publish(&alert(1)).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(1), "did not wait");
        assert_eq!(kind(err), io::ErrorKind::Other);
        // The alert is still logged, ready for when the panel is opened.
        app.update();
        assert!(logged(&app, 1));
    }

    #[test]
    fn publish_fails_when_the_viewer_has_closed() {
        let (app, tx) = viewer();
        let (mut sink, confirmations) = DashboardSink::new(tx, Duration::from_secs(5));
        drop(app);
        drop(confirmations);
        let err = sink.publish(&alert(1)).unwrap_err();
        assert_eq!(kind(err), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn a_confirmation_for_another_alert_does_not_count() {
        let (mut app, tx) = viewer();
        let (mut sink, confirmations) = DashboardSink::new(tx, Duration::from_millis(500));
        confirmations.set_panel_open(true);
        let publisher = thread::spawn(move || sink.publish(&alert(2)));
        // Confirm another alert only once the viewer has received this one,
        // so the sink is already waiting and cannot discard it as stale.
        while !logged(&app, 2) {
            app.update();
            thread::yield_now();
        }
        confirmations.confirm(1);
        let err = publisher.join().unwrap().unwrap_err();
        assert_eq!(kind(err), io::ErrorKind::TimedOut);
    }
}
