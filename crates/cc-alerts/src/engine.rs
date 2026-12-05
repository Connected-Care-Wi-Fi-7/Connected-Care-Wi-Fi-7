//! Runs the alert rules and delivers what they raise to a sink.

use cc_core::{Alert, AlertSink, AlertSinkError, FallEvent, Track};

use crate::AlertRules;

/// An alert the sink did not accept.
#[derive(Debug)]
pub struct DeliveryFailure {
    /// The alert that was not delivered.
    pub alert: Alert,
    /// Why the sink refused it.
    pub error: AlertSinkError,
}

/// Feeds tracks and fall events through [`AlertRules`] and publishes every
/// alert they raise to one [`AlertSink`].
///
/// A sink error never stops the engine or loses the alert silently: each
/// failure is returned to the caller with its alert. To retry failed
/// deliveries, give the engine a [`crate::RetryingSink`] around the sink.
#[derive(Debug)]
pub struct AlertEngine<S> {
    rules: AlertRules,
    sink: S,
}

impl<S: AlertSink> AlertEngine<S> {
    /// Creates an engine that publishes to `sink`.
    pub fn new(rules: AlertRules, sink: S) -> Self {
        Self { rules, sink }
    }

    /// Checks the latest tracks against the zones and publishes any entries.
    /// Returns the alerts the sink did not accept.
    pub fn handle_tracks(&mut self, tracks: &[Track]) -> Vec<DeliveryFailure> {
        let alerts = self.rules.on_tracks(tracks);
        alerts
            .into_iter()
            .filter_map(|alert| self.publish(alert))
            .collect()
    }

    /// Publishes a possible-fall alert for this event. Returns it with the
    /// error if the sink did not accept it.
    pub fn handle_fall(&mut self, fall: &FallEvent) -> Option<DeliveryFailure> {
        let alert = self.rules.on_fall(fall);
        self.publish(alert)
    }

    /// The sink alerts are published to.
    pub fn sink(&self) -> &S {
        &self.sink
    }

    fn publish(&mut self, alert: Alert) -> Option<DeliveryFailure> {
        self.sink
            .publish(&alert)
            .err()
            .map(|error| DeliveryFailure { alert, error })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Zone;
    use cc_core::{AlertKind, Position};
    use std::io;

    /// Keeps published alerts, or refuses every one when `refuse` is set.
    #[derive(Default)]
    struct TestSink {
        published: Vec<Alert>,
        refuse: bool,
    }

    impl AlertSink for TestSink {
        fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
            if self.refuse {
                return Err(AlertSinkError::PublishFailed {
                    source: Box::new(io::Error::other("sink unavailable")),
                });
            }
            self.published.push(alert.clone());
            Ok(())
        }
    }

    fn engine(sink: TestSink) -> AlertEngine<TestSink> {
        let zone = Zone::new(1, "Door", [0.0, 0.0], [1.0, 1.0]).unwrap();
        AlertEngine::new(AlertRules::new(vec![zone]).unwrap(), sink)
    }

    fn in_zone(timestamp: u64) -> Track {
        let position = Position {
            x: 0.5,
            y: 0.5,
            z: Some(1.0),
        };
        Track {
            id: 1,
            position,
            timestamp,
        }
    }

    const FALL: FallEvent = FallEvent {
        timestamp: 10,
        track_id: Some(1),
    };

    #[test]
    fn raised_alerts_reach_the_sink() {
        let mut engine = engine(TestSink::default());
        assert!(engine.handle_tracks(&[in_zone(0)]).is_empty());
        assert!(engine.handle_tracks(&[in_zone(1)]).is_empty());
        assert!(engine.handle_fall(&FALL).is_none());

        let kinds: Vec<_> = engine.sink().published.iter().map(|a| &a.kind).collect();
        assert!(matches!(
            kinds[..],
            [AlertKind::ZoneEntry, AlertKind::PossibleFall]
        ));
    }

    #[test]
    fn refused_alerts_are_returned_not_lost() {
        let refusing = TestSink {
            refuse: true,
            ..TestSink::default()
        };
        let mut engine = engine(refusing);
        let failures = engine.handle_tracks(&[in_zone(0)]);
        assert_eq!(failures.len(), 1);
        assert!(matches!(failures[0].alert.kind, AlertKind::ZoneEntry));

        let failure = engine.handle_fall(&FALL);
        assert!(failure.is_some_and(|f| matches!(f.alert.kind, AlertKind::PossibleFall)));
    }
}
