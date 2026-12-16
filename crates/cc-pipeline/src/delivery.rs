//! Alert delivery for the real stages: a local log of every alert, then the
//! caller's sink with bounded retries. Nothing leaves the machine.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use cc_alerts::{FileLogSink, RetryPolicy, RetryingSink, SystemClock, UndeliveredLog};
use cc_core::{Alert, AlertSink, AlertSinkError};
use thiserror::Error;

/// An alert log that could not be opened.
#[derive(Debug, Error)]
#[error("could not open alert log {path}: {source}")]
pub struct DeliveryError {
    /// The log file.
    pub path: PathBuf,
    /// Why it could not be opened.
    #[source]
    pub source: io::Error,
}

/// Writes each alert to a local log, then publishes it to the delivering
/// sink, whose result alone decides whether the alert was delivered.
///
/// The log is local bookkeeping: a failed write is reported on stderr but
/// does not fail an alert the dashboard sink accepted, so that alert still
/// counts as delivered and stays in the end-to-end latency.
pub struct LoggedDelivery {
    log: Box<dyn AlertSink>,
    sink: Box<dyn AlertSink>,
}

impl LoggedDelivery {
    /// Logs every alert to `log` before publishing it to `sink`.
    pub fn new(log: Box<dyn AlertSink>, sink: Box<dyn AlertSink>) -> Self {
        Self { log, sink }
    }
}

impl AlertSink for LoggedDelivery {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        if let Err(error) = self.log.publish(alert) {
            eprintln!(
                "could not write alert {} to the alert log: {error}",
                alert.id
            );
        }
        self.sink.publish(alert)
    }
}

/// Lets a boxed sink be wrapped by a generic one.
struct BoxedSink(Box<dyn AlertSink>);

impl AlertSink for BoxedSink {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        self.0.publish(alert)
    }
}

/// Appends every alert to `alert_log`, then publishes it to `sink` under
/// `policy`. Alerts `sink` never accepts are appended to `undelivered_log`.
/// Missing parent directories are created.
///
/// # Errors
/// Returns an error if a log directory or file cannot be created or opened.
pub fn alert_delivery(
    alert_log: &Path,
    undelivered_log: &Path,
    policy: RetryPolicy,
    sink: Box<dyn AlertSink>,
) -> Result<Box<dyn AlertSink>, DeliveryError> {
    let file_log = open(alert_log, |path| FileLogSink::open(path))?;
    let undelivered = open(undelivered_log, |path| UndeliveredLog::open(path))?;
    let retrying = RetryingSink::new(BoxedSink(sink), policy, SystemClock, undelivered);
    Ok(Box::new(LoggedDelivery::new(
        Box::new(file_log),
        Box::new(retrying),
    )))
}

fn open<T>(path: &Path, open: impl FnOnce(&Path) -> io::Result<T>) -> Result<T, DeliveryError> {
    let failed = |source| DeliveryError {
        path: path.to_owned(),
        source,
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    open(path).map_err(failed)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use cc_core::AlertKind;

    use super::*;

    /// Records every alert and refuses all of them when `refuse` is set.
    struct Recording {
        calls: Arc<Mutex<Vec<u64>>>,
        refuse: bool,
    }

    impl AlertSink for Recording {
        fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
            self.calls.lock().unwrap().push(alert.id);
            if self.refuse {
                return Err(AlertSinkError::PublishFailed {
                    source: Box::new(io::Error::other("panel closed")),
                });
            }
            Ok(())
        }
    }

    fn recording(refuse: bool) -> (Box<dyn AlertSink>, Arc<Mutex<Vec<u64>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let sink = Recording {
            calls: Arc::clone(&calls),
            refuse,
        };
        (Box::new(sink), calls)
    }

    fn alert(id: u64) -> Alert {
        Alert {
            id,
            timestamp: id,
            kind: AlertKind::PossibleFall,
            track_id: Some(1),
            zone_id: None,
        }
    }

    #[test]
    fn a_log_failure_does_not_fail_a_delivered_alert() {
        let (log, logged) = recording(true);
        let (sink, delivered) = recording(false);
        let mut delivery = LoggedDelivery::new(log, sink);
        assert!(delivery.publish(&alert(4)).is_ok());
        assert_eq!(*logged.lock().unwrap(), [4]);
        assert_eq!(*delivered.lock().unwrap(), [4]);
    }

    #[test]
    fn a_refused_alert_fails_even_when_logged() {
        let (log, logged) = recording(false);
        let (sink, refused) = recording(true);
        let mut delivery = LoggedDelivery::new(log, sink);
        assert!(delivery.publish(&alert(5)).is_err());
        assert_eq!(*logged.lock().unwrap(), [5]);
        assert_eq!(*refused.lock().unwrap(), [5]);
    }

    #[test]
    fn a_refused_alert_is_logged_retried_and_recorded_as_undelivered() {
        let dir = std::env::temp_dir().join(format!("cc-pipeline-delivery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (alert_log, undelivered_log) =
            (dir.join("a/alerts.jsonl"), dir.join("b/undelivered.jsonl"));
        let (sink, calls) = recording(true);
        let policy = RetryPolicy::new(3, Duration::ZERO).unwrap();
        let mut delivery = alert_delivery(&alert_log, &undelivered_log, policy, sink).unwrap();
        assert!(delivery.publish(&alert(7)).is_err());
        assert_eq!(*calls.lock().unwrap(), [7, 7, 7]);
        let read = |path: &Path| fs::read_to_string(path).unwrap();
        assert_eq!(read(&alert_log).lines().count(), 1);
        let undelivered = read(&undelivered_log);
        assert!(undelivered.contains("\"attempts\":3"), "{undelivered}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reports_a_log_that_cannot_be_created() {
        let dir =
            std::env::temp_dir().join(format!("cc-pipeline-delivery-file-{}", std::process::id()));
        fs::write(&dir, "not a directory").unwrap();
        let (sink, _) = recording(false);
        let error = alert_delivery(
            &dir.join("alerts.jsonl"),
            &dir.join("u.jsonl"),
            RetryPolicy::default(),
            sink,
        )
        .err()
        .unwrap();
        assert_eq!(error.path, dir.join("alerts.jsonl"));
        fs::remove_file(&dir).unwrap();
    }
}
