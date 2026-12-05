//! Zone and fall rules that turn tracks and fall events into alerts.
//!
//! A [`Zone`] is a rectangle on the floor in the room's coordinate frame
//! (ADR 0002); zones are 2D for now. Delivery stays local: alerts go to an
//! `AlertSink` from `cc-core`, never over the network.
#![forbid(unsafe_code)]

mod config;
mod engine;
mod log_sink;
mod retry;
mod rules;
mod zone;

pub use config::{AlertsConfig, AlertsConfigError, RetryPolicy, RetryPolicyError};
pub use engine::{AlertEngine, DeliveryFailure};
pub use log_sink::FileLogSink;
pub use retry::{Clock, GaveUp, RetryingSink, SystemClock, UndeliveredLog};
pub use rules::{AlertRules, AlertRulesError, DEFAULT_STALE_AFTER_NS};
pub use zone::{Zone, ZoneError};
