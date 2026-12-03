//! Retries alerts a sink did not accept.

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

/// Why [`RetryingSink`] gave up on an alert. It is the source of the
/// [`AlertSinkError`] the retrying sink returns.
#[derive(Debug, Error)]
#[error("gave up after {attempts} attempts")]
pub struct GaveUp {
    /// How many times the sink was tried.
    pub attempts: u32,
    /// The error from the last attempt.
    #[source]
    pub last: AlertSinkError,
}

/// Wraps a sink and retries each alert it refuses, following a
/// [`RetryPolicy`].
///
/// `Ok(())` means the inner sink returned `Ok(())`, so it carries the inner
/// sink's own documented meaning. An alert still refused after the last
/// attempt is returned as an error whose source is a [`GaveUp`].
///
/// Retrying blocks the caller for up to `(max_attempts - 1) * delay`.
#[derive(Debug)]
pub struct RetryingSink<S, C = SystemClock> {
    inner: S,
    policy: RetryPolicy,
    clock: C,
}

impl<S: AlertSink, C: Clock> RetryingSink<S, C> {
    /// Retries `inner` under `policy`, waiting on `clock`.
    pub fn new(inner: S, policy: RetryPolicy, clock: C) -> Self {
        Self {
            inner,
            policy,
            clock,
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
                    return Err(AlertSinkError::PublishFailed {
                        source: Box::new(GaveUp { attempts, last }),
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
    use std::io;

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

    const DELAY: Duration = Duration::from_millis(50);

    fn sink(failures: u32) -> RetryingSink<FlakySink, FakeClock> {
        let inner = FlakySink { failures, calls: 0 };
        let policy = RetryPolicy::new(3, DELAY).unwrap();
        RetryingSink::new(inner, policy, FakeClock::default())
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
        let mut sink = sink(0);
        sink.publish(&alert(1)).unwrap();
        assert_eq!(sink.inner.calls, 1);
        assert!(sink.clock.waits.is_empty());
    }

    #[test]
    fn succeeds_on_a_retry() {
        let mut sink = sink(2);
        sink.publish(&alert(1)).unwrap();
        assert_eq!(sink.inner.calls, 3);
        assert_eq!(sink.clock.waits, vec![DELAY, DELAY]);
    }

    #[test]
    fn each_alert_gets_its_own_attempts() {
        let mut sink = sink(2);
        sink.publish(&alert(1)).unwrap();
        sink.publish(&alert(2)).unwrap();
        assert_eq!(sink.inner.calls, 4);
    }

    #[test]
    fn gives_up_at_the_limit() {
        let mut sink = sink(u32::MAX);
        let err = sink.publish(&alert(7)).unwrap_err();

        assert_eq!(sink.inner.calls, 3);
        assert_eq!(sink.clock.waits.len(), 2, "no wait after the last attempt");
        let AlertSinkError::PublishFailed { source } = err;
        let gave_up = source.downcast_ref::<GaveUp>().unwrap();
        assert_eq!(gave_up.attempts, 3);
    }

    #[test]
    fn a_single_attempt_policy_never_waits() {
        let policy = RetryPolicy::new(1, DELAY).unwrap();
        let flaky = FlakySink {
            failures: 1,
            calls: 0,
        };
        let mut sink = RetryingSink::new(flaky, policy, FakeClock::default());
        assert!(sink.publish(&alert(1)).is_err());
        assert_eq!(sink.inner.calls, 1);
        assert!(sink.clock.waits.is_empty());
    }
}
