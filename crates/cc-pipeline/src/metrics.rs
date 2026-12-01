//! Latency recording and reporting for the pipeline stages.

use std::{fmt, time::Duration};

/// One stage of the pipeline, in pipeline order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Polls the CSI source.
    Source,
    /// Turns raw CSI into processed frames.
    Dsp,
    /// Turns processed frames into occupancy and tracks.
    Mapping,
    /// Runs the fall classifier.
    Classifier,
    /// Applies alert rules, publishes alerts and polls the auxiliary sensor.
    Alerts,
}

impl Stage {
    /// Every stage, in pipeline order.
    pub const ALL: [Stage; 5] = [
        Stage::Source,
        Stage::Dsp,
        Stage::Mapping,
        Stage::Classifier,
        Stage::Alerts,
    ];
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Stage::Source => "source",
            Stage::Dsp => "dsp",
            Stage::Mapping => "mapping",
            Stage::Classifier => "classifier",
            Stage::Alerts => "alerts",
        })
    }
}

/// How many recent samples a [`LatencyRecorder`] keeps for percentiles.
pub const SAMPLE_WINDOW: usize = 100_000;

/// Records latency samples with exact totals and a bounded sample window.
#[derive(Debug, Clone, Default)]
pub struct LatencyRecorder {
    count: u64,
    min: Option<Duration>,
    max: Option<Duration>,
    total_nanos: u128,
    samples: Vec<Duration>,
    next: usize,
}

impl LatencyRecorder {
    /// Creates an empty recorder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one sample. Count, min, max and mean stay exact; percentiles
    /// use the last [`SAMPLE_WINDOW`] samples.
    pub fn record(&mut self, d: Duration) {
        self.count += 1;
        self.min = Some(self.min.map_or(d, |m| m.min(d)));
        self.max = Some(self.max.map_or(d, |m| m.max(d)));
        self.total_nanos += d.as_nanos();
        if self.samples.len() < SAMPLE_WINDOW {
            self.samples.push(d);
        } else if let Some(slot) = self.samples.get_mut(self.next) {
            *slot = d;
        }
        self.next = (self.next + 1) % SAMPLE_WINDOW;
    }

    /// Summarises the recorded samples.
    pub fn summary(&self) -> LatencySummary {
        let mut sorted = self.samples.clone();
        sorted.sort_unstable();
        let percentile = |p: usize| {
            let rank = (p * sorted.len()).div_ceil(100);
            sorted.get(rank.checked_sub(1)?).copied()
        };
        let mean = u64::try_from(self.total_nanos / u128::from(self.count.max(1)))
            .ok()
            .filter(|_| self.count > 0)
            .map(Duration::from_nanos);
        LatencySummary {
            count: self.count,
            min: self.min,
            mean,
            p50: percentile(50),
            p95: percentile(95),
            p99: percentile(99),
            max: self.max,
        }
    }
}

/// Latency statistics for one measurement. Fields are `None` with no samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencySummary {
    /// Number of samples recorded.
    pub count: u64,
    /// Smallest sample.
    pub min: Option<Duration>,
    /// Mean of all samples.
    pub mean: Option<Duration>,
    /// Median of the sample window (nearest rank).
    pub p50: Option<Duration>,
    /// 95th percentile of the sample window (nearest rank).
    pub p95: Option<Duration>,
    /// 99th percentile of the sample window (nearest rank).
    pub p99: Option<Duration>,
    /// Largest sample.
    pub max: Option<Duration>,
}

/// Latency figures for every stage and for the whole trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatencyReport {
    /// Per-stage latency, in pipeline order.
    pub stages: Vec<(Stage, LatencySummary)>,
    /// From the source receiving a frame to the alerts stage publishing its
    /// alerts, before the frame is sent to the output channel.
    pub end_to_end: LatencySummary,
    /// [`LatencyReport::end_to_end`] for frames with at least one alert that
    /// the sink accepted. Frames whose alerts all failed to publish are left out.
    pub alert_end_to_end: LatencySummary,
}

fn write_row(f: &mut fmt::Formatter<'_>, name: &str, s: &LatencySummary) -> fmt::Result {
    write!(f, "{name:<18}{:>8}", s.count)?;
    for value in [s.min, s.mean, s.p50, s.p95, s.p99, s.max] {
        match value {
            Some(d) => write!(f, "{:>10.3}", d.as_secs_f64() * 1_000.0)?,
            None => write!(f, "{:>10}", "-")?,
        }
    }
    writeln!(f)
}

impl fmt::Display for LatencyReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{:<18}{:>8}{:>10}{:>10}{:>10}{:>10}{:>10}{:>10}",
            "latency (ms)", "count", "min", "mean", "p50", "p95", "p99", "max"
        )?;
        for (stage, summary) in &self.stages {
            write_row(f, &stage.to_string(), summary)?;
        }
        write_row(f, "end-to-end", &self.end_to_end)?;
        write_row(f, "alert end-to-end", &self.alert_end_to_end)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn empty_recorder_summarises_to_none() {
        let s = LatencyRecorder::new().summary();
        assert_eq!(s.count, 0);
        assert_eq!(
            [s.min, s.mean, s.p50, s.p95, s.p99, s.max],
            [None, None, None, None, None, None]
        );
    }

    #[test]
    fn summary_uses_nearest_rank_percentiles() {
        let mut r = LatencyRecorder::new();
        for n in (1..=100).rev() {
            r.record(ms(n));
        }
        let s = r.summary();
        assert_eq!(s.count, 100);
        assert_eq!(s.min, Some(ms(1)));
        assert_eq!(s.max, Some(ms(100)));
        assert_eq!(s.mean, Some(Duration::from_micros(50_500)));
        assert_eq!(s.p50, Some(ms(50)));
        assert_eq!(s.p95, Some(ms(95)));
        assert_eq!(s.p99, Some(ms(99)));
    }

    #[test]
    fn window_caps_memory_but_count_stays_exact() {
        let mut r = LatencyRecorder::new();
        r.record(ms(1_000));
        r.record(Duration::ZERO);
        for _ in 0..SAMPLE_WINDOW + 8 {
            r.record(ms(5));
        }
        assert_eq!(r.samples.len(), SAMPLE_WINDOW);
        let s = r.summary();
        assert_eq!(s.count, SAMPLE_WINDOW as u64 + 10);
        assert_eq!(s.min, Some(Duration::ZERO));
        assert_eq!(s.max, Some(ms(1_000)));
        assert_eq!(s.p99, Some(ms(5)));
    }

    #[test]
    fn report_display_lists_every_stage() {
        let mut r = LatencyRecorder::new();
        r.record(ms(2));
        let report = LatencyReport {
            stages: Stage::ALL.iter().map(|&s| (s, r.summary())).collect(),
            end_to_end: r.summary(),
            alert_end_to_end: LatencyRecorder::new().summary(),
        };
        let text = report.to_string();
        for stage in Stage::ALL {
            assert!(text.contains(&stage.to_string()), "{text}");
        }
        assert!(text.contains("end-to-end"), "{text}");
        assert!(text.contains("alert end-to-end"), "{text}");
        assert!(text.contains("2.000"), "{text}");
        assert!(text.contains(" -"), "{text}");
    }
}
