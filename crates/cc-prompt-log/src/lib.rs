//! Logs AI agent prompts to per-member files in `ai-logs/`, and summarises
//! the prompts added by a pull request.
//!
//! The agents call `cc-prompt-log hook <agent>` on every prompt. The hook
//! makes no network calls and no model calls; it only reads git and appends
//! one JSON line. See `docs/PROMPT_LOGGING.md`.

#![forbid(unsafe_code)]

pub mod entry;
pub mod git;
pub mod hook;
pub mod install;
pub mod summary;
pub mod time;

use entry::LogEntry;
use hook::Agent;
use std::path::{Path, PathBuf};

/// Why a prompt could not be logged.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// The hook payload was not valid JSON.
    #[error("hook payload is not JSON: {0}")]
    Payload(#[from] serde_json::Error),
    /// The log file could not be written.
    #[error("cannot write the log: {0}")]
    Io(#[from] std::io::Error),
}

/// Logs one hook payload. Returns the log file written, or `None` when there
/// was nothing to log: no prompt in the payload, not in a git repository, or
/// a repository without an `ai-logs/` folder.
pub fn log_prompt(
    agent: Agent,
    payload: &str,
    fallback_cwd: &Path,
    ts: String,
) -> Result<Option<PathBuf>, LogError> {
    let value: serde_json::Value = serde_json::from_str(payload)?;
    let Some(event) = hook::parse(agent, &value) else {
        return Ok(None);
    };
    let cwd = event
        .cwd
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| fallback_cwd.to_path_buf());
    let Some(root) = git::toplevel(&cwd) else {
        return Ok(None);
    };
    if !root.join(entry::LOG_DIR).is_dir() {
        return Ok(None);
    }
    let member = entry::slug(&git::git(&root, &["config", "user.name"]).unwrap_or_default());
    let ctx = git::context(&root);
    let path = entry::log_path(&root, &member);
    let line = LogEntry {
        ts,
        agent: agent.name().into(),
        kind: event.kind,
        session: event.session,
        model: event.model,
        branch: ctx.branch,
        last_commit: ctx.last_commit,
        dirty_files: ctx.dirty_files,
        prompt: event.prompt,
    };
    entry::append(&path, &line)?;
    Ok(Some(path))
}
