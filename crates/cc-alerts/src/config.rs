//! The local alerts configuration file and the delivery retry policy.

use std::{fs, io, path::Path, time::Duration};

use serde::Deserialize;
use thiserror::Error;

/// A bounded policy for retrying an alert the sink did not accept.
///
/// The sink is tried up to `max_attempts` times in total, waiting `delay`
/// between attempts. In the worst case one alert waits
/// `(max_attempts - 1) * delay` before it is given up, and that wait counts
/// against the 250 ms end-to-end alert latency target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    max_attempts: u32,
    delay: Duration,
}

impl RetryPolicy {
    /// Attempts per alert when the config file does not set `max_attempts`.
    pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;
    /// Wait between attempts when the config file does not set `delay_ms`.
    pub const DEFAULT_DELAY: Duration = Duration::from_millis(50);

    /// Creates a policy of `max_attempts` tries in total, `delay` apart.
    ///
    /// # Errors
    ///
    /// Returns [`RetryPolicyError::ZeroAttempts`] if `max_attempts` is zero.
    pub fn new(max_attempts: u32, delay: Duration) -> Result<Self, RetryPolicyError> {
        if max_attempts == 0 {
            return Err(RetryPolicyError::ZeroAttempts);
        }
        Ok(Self {
            max_attempts,
            delay,
        })
    }

    /// Total attempts per alert, the first one included. Always at least 1.
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// How long to wait after a failed attempt before the next one.
    pub fn delay(&self) -> Duration {
        self.delay
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: Self::DEFAULT_MAX_ATTEMPTS,
            delay: Self::DEFAULT_DELAY,
        }
    }
}

/// Why a retry policy was rejected.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RetryPolicyError {
    /// `max_attempts` was 0, so the sink would never be tried.
    #[error("max_attempts must be at least 1")]
    ZeroAttempts,
}

/// Settings for `cc-alerts` read from a local TOML file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AlertsConfig {
    /// How failed deliveries are retried.
    pub retry: RetryPolicy,
}

/// A failure reading, parsing or validating the alerts configuration file.
#[derive(Debug, Error)]
pub enum AlertsConfigError {
    /// The configuration file could not be read.
    #[error("failed to read alerts configuration: {0}")]
    Read(#[source] io::Error),
    /// The configuration is not valid TOML or has the wrong fields.
    #[error("invalid alerts configuration TOML: {0}")]
    Parse(#[from] toml::de::Error),
    /// The `[retry]` table describes an unusable policy.
    #[error("invalid retry policy: {0}")]
    Retry(#[from] RetryPolicyError),
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    retry: RawRetry,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct RawRetry {
    max_attempts: u32,
    delay_ms: u64,
}

impl Default for RawRetry {
    fn default() -> Self {
        Self {
            max_attempts: RetryPolicy::DEFAULT_MAX_ATTEMPTS,
            delay_ms: RetryPolicy::DEFAULT_DELAY.as_millis() as u64,
        }
    }
}

impl AlertsConfig {
    /// Reads and validates a local TOML file.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read, parsed or validated.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, AlertsConfigError> {
        let contents = fs::read_to_string(path).map_err(AlertsConfigError::Read)?;
        Self::from_toml(&contents)
    }

    /// Parses and validates the configuration from TOML text. A missing
    /// `[retry]` table or key takes its default.
    ///
    /// # Errors
    ///
    /// Returns an error if the input cannot be parsed or validated.
    pub fn from_toml(contents: &str) -> Result<Self, AlertsConfigError> {
        let raw: RawConfig = toml::from_str(contents)?;
        let retry = RetryPolicy::new(
            raw.retry.max_attempts,
            Duration::from_millis(raw.retry.delay_ms),
        )?;
        Ok(Self { retry })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_retry_table() {
        let config = AlertsConfig::from_toml("[retry]\nmax_attempts = 5\ndelay_ms = 20\n").unwrap();
        assert_eq!(config.retry.max_attempts(), 5);
        assert_eq!(config.retry.delay(), Duration::from_millis(20));
    }

    #[test]
    fn missing_values_take_the_defaults() {
        assert_eq!(
            AlertsConfig::from_toml("").unwrap(),
            AlertsConfig::default()
        );
        let config = AlertsConfig::from_toml("[retry]\nmax_attempts = 2\n").unwrap();
        assert_eq!(config.retry.delay(), RetryPolicy::DEFAULT_DELAY);
    }

    #[test]
    fn rejects_zero_attempts() {
        let err = AlertsConfig::from_toml("[retry]\nmax_attempts = 0\n").unwrap_err();
        assert!(matches!(
            err,
            AlertsConfigError::Retry(RetryPolicyError::ZeroAttempts)
        ));
    }

    #[test]
    fn rejects_unknown_keys() {
        let err = AlertsConfig::from_toml("[retry]\nattempts = 3\n").unwrap_err();
        assert!(matches!(err, AlertsConfigError::Parse(_)));
    }

    #[test]
    fn the_example_file_loads() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/alerts.example.toml"
        );
        assert_eq!(AlertsConfig::load(path).unwrap(), AlertsConfig::default());
    }
}
