//! One line of a member's prompt log, and where it is written.

use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Name of the folder, at the repository root, that holds the logs.
/// Logging is on for a repository only when this folder exists.
pub const LOG_DIR: &str = "ai-logs";

/// Whether a prompt was typed by the member or sent by an agent to a subagent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Typed by the member.
    Prompt,
    /// Written by an agent for one of its subagents.
    Subagent,
}

/// One logged prompt. Serialised as one JSON line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// UTC time the prompt was submitted, RFC 3339.
    pub ts: String,
    /// The agent that received it, for example `claude`.
    pub agent: String,
    /// Typed by the member or sent to a subagent.
    pub kind: Kind,
    /// The agent's session or conversation id, if it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The model name, if the agent gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Current git branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Subject of the last commit on the branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit: Option<String>,
    /// Uncommitted files, not counting the logs themselves.
    #[serde(default)]
    pub dirty_files: usize,
    /// The prompt text exactly as submitted.
    pub prompt: String,
}

/// Turns a git user name into a file-name-safe slug: lower-case letters and digits, with each
/// run of other characters replaced by one hyphen. Empty input gives `unknown`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "unknown".into()
    } else {
        out
    }
}

/// Path of a member's log file under a repository root.
pub fn log_path(root: &Path, member_slug: &str) -> PathBuf {
    root.join(LOG_DIR).join(format!("{member_slug}.jsonl"))
}

/// Two identical prompts closer together than this many seconds count as one.
pub const DEDUPE_WINDOW_SECS: u64 = 30;

/// How much of the end of the log `append_once` reads to look for a duplicate.
const TAIL_BYTES: u64 = 64 * 1024;

/// Appends `entry` unless the log already ends with the same `prompt` and `kind`
/// within `window_secs` of its time. Returns `true` when it appended.
///
/// The file is locked while it is checked and written, so overlapping hooks
/// (several agent configs, or parallel processes) log a prompt once. Only whole
/// lines in the last 64 KiB are compared. Entries whose time does not parse are
/// never treated as duplicates.
pub fn append_once(path: &Path, entry: &LogEntry, window_secs: u64) -> std::io::Result<bool> {
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    file.lock()?;
    if let Some(now) = crate::time::parse_rfc3339(&entry.ts) {
        let len = file.metadata()?.len();
        let start = len.saturating_sub(TAIL_BYTES);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text.lines();
        if start > 0 {
            // The first line may be cut in half.
            lines.next();
        }
        let duplicate = lines
            .filter_map(|l| serde_json::from_str::<LogEntry>(l).ok())
            .filter(|e| e.prompt == entry.prompt && e.kind == entry.kind)
            .filter_map(|e| crate::time::parse_rfc3339(&e.ts))
            .any(|t| t.abs_diff(now) <= window_secs);
        if duplicate {
            return Ok(false);
        }
    }
    let mut line = serde_json::to_string(entry)?;
    line.push('\n');
    file.write_all(line.as_bytes())?;
    Ok(true)
}

/// Appends an entry as one JSON line to `path`, creating the file if needed.
pub fn append(path: &Path, entry: &LogEntry) -> std::io::Result<()> {
    let mut line = serde_json::to_string(entry)?;
    line.push('\n');
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(prompt: &str) -> LogEntry {
        LogEntry {
            ts: "2026-12-02T11:24:03Z".into(),
            agent: "claude".into(),
            kind: Kind::Prompt,
            session: Some("abc".into()),
            model: None,
            branch: Some("feat/x".into()),
            last_commit: None,
            dirty_files: 2,
            prompt: prompt.into(),
        }
    }

    #[test]
    fn slugs_names() {
        assert_eq!(slug("Ada Lovelace"), "ada-lovelace");
        assert_eq!(slug("  O'Brien__Jr. "), "o-brien-jr");
        assert_eq!(slug("Šárka Nováková"), "šárka-nováková");
        assert_eq!(slug(""), "unknown");
        assert_eq!(slug("!!!"), "unknown");
    }

    #[test]
    fn serialises_one_line_and_skips_missing_fields() {
        let json = serde_json::to_string(&entry("line one\nline two")).unwrap();
        assert!(!json.contains('\n'));
        assert!(!json.contains("model"));
        assert!(json.contains(r#""kind":"prompt""#));
        let back: LogEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entry("line one\nline two"));
    }

    fn temp_log(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("cc-prompt-log-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.jsonl");
        let _ = std::fs::remove_file(&path);
        (dir, path)
    }

    fn at(prompt: &str, secs: u64) -> LogEntry {
        LogEntry {
            ts: crate::time::rfc3339(1_765_000_000 + secs),
            ..entry(prompt)
        }
    }

    #[test]
    fn append_once_skips_a_duplicate_within_the_window() {
        let (dir, path) = temp_log("once-dup");
        assert!(append_once(&path, &at("a", 0), DEDUPE_WINDOW_SECS).unwrap());
        assert!(!append_once(&path, &at("a", 5), DEDUPE_WINDOW_SECS).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn append_once_keeps_a_repeat_after_the_window() {
        let (dir, path) = temp_log("once-late");
        assert!(append_once(&path, &at("a", 0), DEDUPE_WINDOW_SECS).unwrap());
        assert!(append_once(&path, &at("a", 31), DEDUPE_WINDOW_SECS).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn append_once_keeps_different_prompts() {
        let (dir, path) = temp_log("once-diff");
        assert!(append_once(&path, &at("a", 0), DEDUPE_WINDOW_SECS).unwrap());
        assert!(append_once(&path, &at("b", 1), DEDUPE_WINDOW_SECS).unwrap());
        let mut sub = at("a", 2);
        sub.kind = Kind::Subagent;
        assert!(append_once(&path, &sub, DEDUPE_WINDOW_SECS).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn append_once_tolerates_a_partial_first_line_in_the_tail() {
        let (dir, path) = temp_log("once-tail");
        let big = "x".repeat(TAIL_BYTES as usize + 10);
        assert!(append_once(&path, &at(&big, 0), DEDUPE_WINDOW_SECS).unwrap());
        assert!(append_once(&path, &at("a", 1), DEDUPE_WINDOW_SECS).unwrap());
        assert!(!append_once(&path, &at("a", 2), DEDUPE_WINDOW_SECS).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn appends_lines() {
        let dir = std::env::temp_dir().join(format!("cc-prompt-log-entry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.jsonl");
        let _ = std::fs::remove_file(&path);
        append(&path, &entry("a")).unwrap();
        append(&path, &entry("b")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
