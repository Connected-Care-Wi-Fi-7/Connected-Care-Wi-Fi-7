//! One line of a member's prompt log, and where it is written.

use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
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
