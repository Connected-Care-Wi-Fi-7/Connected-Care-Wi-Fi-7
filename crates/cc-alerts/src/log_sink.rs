//! An alert sink that appends to a local log file.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use cc_core::{Alert, AlertSink, AlertSinkError};

/// Appends each alert to a local file as one line of JSON.
///
/// `Ok(())` from [`AlertSink::publish`] means the whole line was written to
/// the file and handed to the operating system. It does not wait for the disk
/// (`fsync`), so a power cut straight afterwards could still lose the line.
#[derive(Debug)]
pub struct FileLogSink {
    file: File,
}

impl FileLogSink {
    /// Opens `path` for appending, creating it if needed. Existing lines are kept.
    ///
    /// # Errors
    ///
    /// Returns the I/O error if the file cannot be opened or created.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self { file })
    }
}

impl AlertSink for FileLogSink {
    fn publish(&mut self, alert: &Alert) -> Result<(), AlertSinkError> {
        let mut line = serde_json::to_vec(alert).map_err(failed)?;
        line.push(b'\n');
        // One write per line, so a reader never sees half of one alert
        // followed by another.
        self.file.write_all(&line).map_err(failed)?;
        self.file.flush().map_err(failed)
    }
}

fn failed(err: impl std::error::Error + Send + Sync + 'static) -> AlertSinkError {
    AlertSinkError::PublishFailed {
        source: Box::new(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::AlertKind;
    use std::path::PathBuf;

    /// A fresh path in the system temp directory, removed when dropped.
    struct TempLog(PathBuf);

    impl TempLog {
        fn new(name: &str) -> Self {
            let file = format!("cc-alerts-{}-{name}.jsonl", std::process::id());
            let path = std::env::temp_dir().join(file);
            let _ = std::fs::remove_file(&path);
            Self(path)
        }

        fn alerts(&self) -> Vec<Alert> {
            std::fs::read_to_string(&self.0)
                .unwrap()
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

    fn alert(id: u64, kind: AlertKind) -> Alert {
        Alert {
            id,
            timestamp: id * 1_000,
            kind,
            track_id: Some(1),
            zone_id: None,
        }
    }

    #[test]
    fn writes_one_json_line_per_alert() {
        let log = TempLog::new("lines");
        let mut sink = FileLogSink::open(&log.0).unwrap();
        sink.publish(&alert(1, AlertKind::ZoneEntry)).unwrap();
        sink.publish(&alert(2, AlertKind::PossibleFall)).unwrap();

        let written = log.alerts();
        assert_eq!(written.len(), 2);
        assert_eq!(written[0].id, 1);
        assert!(matches!(written[1].kind, AlertKind::PossibleFall));
    }

    #[test]
    fn reopening_appends_instead_of_overwriting() {
        let log = TempLog::new("append");
        FileLogSink::open(&log.0)
            .unwrap()
            .publish(&alert(1, AlertKind::ZoneEntry))
            .unwrap();
        FileLogSink::open(&log.0)
            .unwrap()
            .publish(&alert(2, AlertKind::ZoneEntry))
            .unwrap();
        let ids: Vec<u64> = log.alerts().iter().map(|a| a.id).collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn opening_in_a_missing_directory_fails() {
        let path = std::env::temp_dir()
            .join("cc-alerts-no-such-dir")
            .join("alerts.jsonl");
        assert!(FileLogSink::open(path).is_err());
    }
}
