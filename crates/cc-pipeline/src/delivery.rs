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

/// Publishes each alert to every sink in order and returns the first error.
pub struct FanOut(pub Vec<Box<dyn AlertSink>>);

impl AlertSink for FanOut {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        let mut first_error = None;
        for sink in &mut self.0 {
            if let Err(error) = sink.publish(alert) {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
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
    Ok(Box::new(FanOut(vec![
        Box::new(file_log),
        Box::new(retrying),
    ])))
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
    fn fan_out_reaches_every_sink_and_returns_the_first_error() {
        let (refusing, refused) = recording(true);
        let (accepting, accepted) = recording(false);
        let mut fan_out = FanOut(vec![refusing, accepting]);
        assert!(fan_out.publish(&alert(4)).is_err());
        assert_eq!(*refused.lock().unwrap(), [4]);
        assert_eq!(*accepted.lock().unwrap(), [4]);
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
