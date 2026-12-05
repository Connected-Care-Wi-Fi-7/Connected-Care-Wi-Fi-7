//! Retries alerts a sink did not accept, and records the ones it never does.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use cc_core::{Alert, AlertSink, AlertSinkError};
use thiserror::Error;

use crate::RetryPolicy;

/// Waits between delivery attempts. Tests pass a fake that only records the
/// waits, so they run instantly.
pub trait Clock: Send {
    /// Blocks the caller for `duration`.
    fn sleep(&mut self, duration: Duration);
}

/// The real clock: sleeps the current thread.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Appends alerts that were given up on to a local file, one JSON line each,
/// so an undelivered alert is never dropped silently.
///
/// Keep it a separate file from any [`crate::FileLogSink`] being retried: if
/// that file cannot be written, this one should still have a chance.
#[derive(Debug)]
pub struct UndeliveredLog {
    file: File,
}

impl UndeliveredLog {
    /// Opens `path` for appending, creating it if needed. Existing lines are kept.
    ///
    /// # Errors
    ///
    /// Returns the I/O error if the file cannot be opened or created.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self { file })
    }

    fn record(&mut self, alert: &Alert, attempts: u32, error: &AlertSinkError) -> io::Result<()> {
        let entry = serde_json::json!({
            "attempts": attempts,
            "error": error.to_string(),
            "alert": alert,
        });
        let mut line = serde_json::to_vec(&entry)?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        self.file.flush()
    }
}

/// Why [`RetryingSink`] gave up on an alert. It is the source of the
/// [`AlertSinkError`] the retrying sink returns.
#[derive(Debug, Error)]
#[error("gave up after {attempts} attempts{}", match .record_error {
    Some(e) => format!(", and could not record the alert as undelivered: {e}"),
    None => String::new(),
})]
pub struct GaveUp {
    /// How many times the sink was tried.
    pub attempts: u32,
    /// The error from the last attempt.
    #[source]
    pub last: AlertSinkError,
    /// Set if writing to the [`UndeliveredLog`] failed as well.
    pub record_error: Option<io::Error>,
}

/// Wraps a sink and retries each alert it refuses, following a
/// [`RetryPolicy`].
///
/// `Ok(())` means the inner sink returned `Ok(())`, so it carries the inner
/// sink's own documented meaning. An alert still refused after the last
/// attempt is written to the [`UndeliveredLog`] and returned as an error whose
/// source is a [`GaveUp`].
///
/// Retrying blocks the caller for up to `(max_attempts - 1) * delay`.
#[derive(Debug)]
pub struct RetryingSink<S, C = SystemClock> {
    inner: S,
    policy: RetryPolicy,
    clock: C,
    undelivered: UndeliveredLog,
}

impl<S: AlertSink, C: Clock> RetryingSink<S, C> {
    /// Retries `inner` under `policy`, waiting on `clock` and recording
    /// alerts it gives up on in `undelivered`.
    pub fn new(inner: S, policy: RetryPolicy, clock: C, undelivered: UndeliveredLog) -> Self {
        Self {
            inner,
            policy,
            clock,
            undelivered,
        }
    }

    /// The wrapped sink.
    pub fn inner(&self) -> &S {
        &self.inner
    }
}

impl<S: AlertSink, C: Clock> AlertSink for RetryingSink<S, C> {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        let mut attempts = 1;
        loop {
            match self.inner.publish(alert) {
                Ok(()) => return Ok(()),
                Err(last) if attempts >= self.policy.max_attempts() => {
                    let record_error = self.undelivered.record(alert, attempts, &last).err();
                    return Err(AlertSinkError::PublishFailed {
                        source: Box::new(GaveUp {
                            attempts,
                            last,
                            record_error,
                        }),
                    });
                }
                Err(_) => {
                    self.clock.sleep(self.policy.delay());
                    attempts += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::AlertKind;
    use std::path::PathBuf;

    /// Refuses the next `failures` alerts, then accepts; counts every call.
    #[derive(Default)]
    struct FlakySink {
        failures: u32,
        calls: u32,
    }

    impl AlertSink for FlakySink {
        fn publish(&mut self, _alert: &Alert) -> Result<(), AlertSinkError> {
            self.calls += 1;
            if self.failures > 0 {
                self.failures -= 1;
                return Err(AlertSinkError::PublishFailed {
                    source: Box::new(io::Error::other("sink unavailable")),
                });
            }
            Ok(())
        }
    }

    /// Records each requested wait instead of sleeping.
    #[derive(Default)]
    struct FakeClock {
        waits: Vec<Duration>,
    }

    impl Clock for FakeClock {
        fn sleep(&mut self, duration: Duration) {
            self.waits.push(duration);
        }
    }

    /// A fresh path in the system temp directory, removed when dropped.
    struct TempLog(PathBuf);

    impl TempLog {
        fn new(name: &str) -> Self {
            let file = format!("cc-alerts-retry-{}-{name}.jsonl", std::process::id());
            let path = std::env::temp_dir().join(file);
            let _ = std::fs::remove_file(&path);
            Self(path)
        }

        fn lines(&self) -> Vec<serde_json::Value> {
            std::fs::read_to_string(&self.0)
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }
    }

    impl Drop for TempLog {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    const DELAY: Duration = Duration::from_millis(50);

    fn sink(failures: u32, log: &TempLog) -> RetryingSink<FlakySink, FakeClock> {
        let inner = FlakySink { failures, calls: 0 };
        let policy = RetryPolicy::new(3, DELAY).unwrap();
        let undelivered = UndeliveredLog::open(&log.0).unwrap();
        RetryingSink::new(inner, policy, FakeClock::default(), undelivered)
    }

    fn alert(id: u64) -> Alert {
        Alert {
            id,
            timestamp: id * 1_000,
            kind: AlertKind::PossibleFall,
            track_id: Some(1),
            zone_id: None,
        }
    }

    #[test]
    fn does_not_retry_after_a_success() {
        let log = TempLog::new("success");
        let mut sink = sink(0, &log);
        sink.publish(&alert(1)).unwrap();
        assert_eq!(sink.inner.calls, 1);
        assert!(sink.clock.waits.is_empty());
        assert!(log.lines().is_empty());
    }

    #[test]
    fn succeeds_on_a_retry() {
        let log = TempLog::new("retry");
        let mut sink = sink(2, &log);
        sink.publish(&alert(1)).unwrap();
        assert_eq!(sink.inner.calls, 3);
        assert_eq!(sink.clock.waits, vec![DELAY, DELAY]);
        assert!(log.lines().is_empty());
    }

    #[test]
    fn each_alert_gets_its_own_attempts() {
        let log = TempLog::new("fresh");
        let mut sink = sink(2, &log);
        sink.publish(&alert(1)).unwrap();
        sink.publish(&alert(2)).unwrap();
        assert_eq!(sink.inner.calls, 4);
    }

    #[test]
    fn gives_up_at_the_limit_and_records_the_alert() {
        let log = TempLog::new("give-up");
        let mut sink = sink(u32::MAX, &log);
        let err = sink.publish(&alert(7)).unwrap_err();

        assert_eq!(sink.inner.calls, 3);
        assert_eq!(sink.clock.waits.len(), 2, "no wait after the last attempt");
        let AlertSinkError::PublishFailed { source } = err;
        let gave_up = source.downcast_ref::<GaveUp>().unwrap();
        assert_eq!(gave_up.attempts, 3);
        assert!(gave_up.record_error.is_none());

        let lines = log.lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["attempts"], 3);
        assert_eq!(lines[0]["alert"]["id"], 7);
        assert!(
            lines[0]["error"]
                .as_str()
                .unwrap()
                .contains("sink unavailable")
        );
    }

    #[test]
    fn a_single_attempt_policy_never_waits() {
        let log = TempLog::new("single");
        let policy = RetryPolicy::new(1, DELAY).unwrap();
        let undelivered = UndeliveredLog::open(&log.0).unwrap();
        let flaky = FlakySink {
            failures: 1,
            calls: 0,
        };
        let mut sink = RetryingSink::new(flaky, policy, FakeClock::default(), undelivered);
        assert!(sink.publish(&alert(1)).is_err());
        assert_eq!(sink.inner.calls, 1);
        assert!(sink.clock.waits.is_empty());
        assert_eq!(log.lines().len(), 1);
    }
}
