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

