//! One line of a member's prompt log.

use serde::{Deserialize, Serialize};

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
    fn serialises_one_line_and_skips_missing_fields() {
        let json = serde_json::to_string(&entry("line one\nline two")).unwrap();
        assert!(!json.contains('\n'));
        assert!(!json.contains("model"));
        assert!(json.contains(r#""kind":"prompt""#));
        let back: LogEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entry("line one\nline two"));
    }
}
