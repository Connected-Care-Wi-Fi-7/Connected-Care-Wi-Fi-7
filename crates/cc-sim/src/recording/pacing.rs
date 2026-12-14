use std::time::{Duration, Instant};

/// How quickly a simulator or replay source releases frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pacing {
    /// Return every frame as soon as it is polled.
    #[default]
    AsFastAsPossible,
    /// Return each frame once its capture offset from the first frame has
    /// elapsed on the clock, counted from the first poll. Earlier polls return
    /// `Pending`. A consumer that falls behind receives every due frame in
    /// order, one per poll, with none dropped.
    RealTime,
}

/// A monotonic clock for real-time replay, injectable for tests.
pub trait ReplayClock: Send {
    /// Time elapsed since an arbitrary fixed origin. Must never decrease.
    fn now(&self) -> Duration;
}

/// The default [`ReplayClock`], backed by [`Instant`].
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    /// Creates a clock whose origin is the current instant.
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayClock for SystemClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }
}
