//! Context read from git: the repository root, branch and member name.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs git in `dir` and returns its trimmed stdout, or `None` on failure.
pub fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// The root of the repository that contains `dir`.
pub fn toplevel(dir: &Path) -> Option<PathBuf> {
    git(dir, &["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

/// Branch, last commit subject and number of uncommitted files outside the logs folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    /// Current branch, if not detached.
    pub branch: Option<String>,
    /// Subject of the last commit.
    pub last_commit: Option<String>,
    /// Uncommitted files, not counting the logs themselves.
    pub dirty_files: usize,
}

/// Reads the git context of the repository at `root`.
pub fn context(root: &Path) -> Context {
    let non_empty = |s: Option<String>| s.filter(|s| !s.is_empty());
    let status = git(root, &["status", "--porcelain"]).unwrap_or_default();
    Context {
        branch: non_empty(git(root, &["branch", "--show-current"])),
        last_commit: non_empty(git(root, &["log", "-1", "--format=%s"])),
        dirty_files: status
            .lines()
            .filter(|l| !l.is_empty() && !l.contains(&format!(" {}/", crate::entry::LOG_DIR)))
            .count(),
    }
}
