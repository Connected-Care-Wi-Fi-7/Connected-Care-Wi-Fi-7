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
pub mod markup;
pub mod setup;
pub mod summary;
pub mod time;

use entry::LogEntry;
use hook::Agent;
use std::path::{Path, PathBuf};

/// This build's version: the package version, `+`, and a fingerprint of the
/// crate's sources set by `build.rs`. Two builds of the same sources agree;
/// a build from older sources does not.
pub const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    "+",
    env!("CC_PROMPT_LOG_FINGERPRINT")
);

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

/// Picks the log-file name for this clone: `name_override` when it is not blank,
/// otherwise `git config user.name`, slugged either way.
pub fn member_slug(root: &Path, name_override: Option<&str>) -> String {
    let name = match name_override.map(str::trim) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => git::git(root, &["config", "user.name"]).unwrap_or_default(),
    };
    entry::slug(&name)
}

/// Logs one hook payload. Returns the log file written, or `None` when there
/// was nothing to log: no prompt in the payload, not in a git repository, or
/// a repository without an `ai-logs/` folder, or a repeat of a prompt logged
/// in the last [`entry::DEDUPE_WINDOW_SECS`] seconds. `name_override` replaces the
/// git user name in the file name (see [`member_slug`]).
pub fn log_prompt(
    agent: Agent,
    payload: &str,
    fallback_cwd: &Path,
    ts: String,
    name_override: Option<&str>,
) -> Result<Option<PathBuf>, LogError> {
    // Windows PowerShell pipes add a byte order mark.
    let value: serde_json::Value = serde_json::from_str(payload.trim_start_matches('\u{feff}'))?;
    let agent = hook::detect(agent, &value);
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
    let member = member_slug(&root, name_override);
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
    Ok(entry::append_once(&path, &line, entry::DEDUPE_WINDOW_SECS)?.then_some(path))
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_carries_a_source_fingerprint() {
        let (pkg, fingerprint) = super::VERSION.split_once('+').unwrap();
        assert_eq!(pkg, env!("CARGO_PKG_VERSION"));
        assert_eq!(fingerprint.len(), 16);
        assert!(fingerprint.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
