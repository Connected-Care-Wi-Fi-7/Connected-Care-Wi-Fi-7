//! One-time setup for a clone: removes the hook entries the old `install`
//! command wrote, and checks that prompt logging will work (`doctor`).
//!
//! The hook configs themselves are committed and call [`WRAPPER`], so setup
//! no longer writes them.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Text in every hook entry this tool has ever written.
const MARK: &str = "cc-prompt-log";

/// The committed wrapper script that every current hook entry calls.
pub const WRAPPER: &str = "scripts/prompt-log-hook";

/// Per-clone files the old `install` command wrote hook entries into.
/// `.codex/hooks.json` and `.cursor/hooks.json` are committed now, so they
/// are not listed: an old copy of them is removed before `git pull`.
pub fn legacy_paths(root: &Path) -> [PathBuf; 1] {
    [root.join(".claude").join("settings.local.json")]
}

/// Whether a hook group was written by the old `install`: it runs this tool
/// by its absolute path instead of through [`WRAPPER`].
fn is_legacy(group: &Value) -> bool {
    let text = group.to_string();
    text.contains(MARK) && !text.contains(WRAPPER)
}

/// Removes every hook group written by the old `install` from a config and
/// returns the config with the number of groups removed. Everything else is
/// kept, including event arrays that are, or become, empty.
pub fn strip_legacy(mut config: Value) -> (Value, usize) {
    let mut removed = 0;
    if let Some(events) = config.get_mut("hooks").and_then(Value::as_object_mut) {
        for groups in events.values_mut().filter_map(Value::as_array_mut) {
            let before = groups.len();
            groups.retain(|g| !is_legacy(g));
            removed += before - groups.len();
        }
    }
    (config, removed)
}

/// Reads a JSON file, or `None` when it does not exist.
fn read_json(path: &Path) -> std::io::Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map(Some)
            .map_err(std::io::Error::other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Strips old `install` entries from each of [`legacy_paths`] under `root`.
/// Only files that had such entries are rewritten. Returns the number of
/// hook groups removed.
pub fn remove_legacy(root: &Path) -> std::io::Result<usize> {
    let mut total = 0;
    for path in legacy_paths(root) {
        let Some(config) = read_json(&path)? else {
            continue;
        };
        let (stripped, removed) = strip_legacy(config);
        if removed > 0 {
            let mut text =
                serde_json::to_string_pretty(&stripped).map_err(std::io::Error::other)?;
            text.push('\n');
            std::fs::write(&path, text)?;
            total += removed;
        }
    }
    Ok(total)
}

/// The committed hook configs, one per agent, relative to the repository root.
pub const SHARED_CONFIGS: [&str; 5] = [
    ".claude/settings.json",
    ".codex/hooks.json",
    ".cursor/hooks.json",
    ".gemini/settings.json",
    ".github/hooks/prompt-log.json",
];

/// Configs that were per clone before and are committed now: the old
/// `install` wrote the Codex and Cursor ones, and `.claude/settings.json` and
/// `.gemini/settings.json` were gitignored, so a member may hold a personal
/// copy. An untracked copy blocks `git pull` and could be committed by mistake.
const NOW_TRACKED: [&str; 4] = [
    ".claude/settings.json",
    ".codex/hooks.json",
    ".cursor/hooks.json",
    ".gemini/settings.json",
];

/// The result of one `doctor` check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// Short name of what was checked.
    pub name: &'static str,
    /// Whether the check passed.
    pub ok: bool,
    /// What was found, and how to fix it when the check failed.
    pub detail: String,
}

impl Check {
    fn new(name: &'static str, ok: bool, detail: impl Into<String>) -> Self {
        Self {
            name,
            ok,
            detail: detail.into(),
        }
    }
}

/// Checks that prompt logging will work in the clone at `root`. Always
/// returns six checks, in this order: the binary on `PATH`, git hooks,
/// agent configs, old install leftovers, `ai-logs/` and the log file.
///
/// `path_binary_version` is the version printed by the `cc-prompt-log` found
/// on `PATH`, or `None` when there is none. It must equal [`crate::VERSION`],
/// which includes a fingerprint of the sources, so a stale build fails. `name_override` is passed to
/// [`crate::member_slug`].
pub fn doctor(
    root: &Path,
    path_binary_version: Option<&str>,
    name_override: Option<&str>,
) -> Vec<Check> {
    vec![
        binary_check(path_binary_version),
        hooks_path_check(root),
        configs_check(root),
        legacy_check(root),
        logs_check(root),
        log_file_check(root, name_override),
    ]
}

/// The text a failed check gives as its fix.
const RUN_SETUP: &str = "run `cargo run -p cc-prompt-log -- setup`";

fn binary_check(version: Option<&str>) -> Check {
    let want = crate::VERSION;
    match version.map(str::trim) {
        Some(v) if v == want => Check::new("binary", true, format!("cc-prompt-log {v} is on PATH")),
        Some(v) => Check::new(
            "binary",
            false,
            format!(
                "cc-prompt-log on PATH is {v}, this checkout is {want}; stale: rerun `cargo run -p cc-prompt-log -- setup`"
            ),
        ),
        None => Check::new(
            "binary",
            false,
            format!("cc-prompt-log is not on PATH; {RUN_SETUP}"),
        ),
    }
}

fn hooks_path_check(root: &Path) -> Check {
    match crate::git::git(root, &["config", "core.hooksPath"]) {
        Some(p) if p == ".githooks" => Check::new("git hooks", true, "core.hooksPath is .githooks"),
        found => Check::new(
            "git hooks",
            false,
            format!(
                "core.hooksPath is {}; run `git config core.hooksPath .githooks`",
                found.unwrap_or_else(|| "not set".into())
            ),
        ),
    }
}

fn configs_check(root: &Path) -> Check {
    let problems: Vec<String> = SHARED_CONFIGS
        .iter()
        .filter_map(|rel| match std::fs::read_to_string(root.join(rel)) {
            Ok(text) if text.contains(WRAPPER) => None,
            Ok(_) => Some(format!("{rel} does not call {WRAPPER}")),
            Err(_) => Some(format!("{rel} is missing")),
        })
        .collect();
    if problems.is_empty() {
        Check::new(
            "agent configs",
            true,
            format!("all {} call {WRAPPER}", SHARED_CONFIGS.len()),
        )
    } else {
        Check::new(
            "agent configs",
            false,
            format!("{}; run `git pull`", problems.join("; ")),
        )
    }
}

fn legacy_check(root: &Path) -> Check {
    let mut problems = Vec::new();
    for path in legacy_paths(root) {
        let shown = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        match read_json(&path) {
            Ok(Some(config)) => {
                let (_, n) = strip_legacy(config);
                if n > 0 {
                    problems.push(format!("{n} old install entries in {shown}; {RUN_SETUP}"));
                }
            }
            Ok(None) => {}
            Err(e) => problems.push(format!("cannot read {shown}: {e}")),
        }
    }
    for rel in NOW_TRACKED {
        if crate::git::git(root, &["ls-files", "--error-unmatch", rel]).is_none() {
            problems.push(format!(
                "{rel} is not tracked by git; move any personal settings out of it, delete it and run `git pull`"
            ));
        }
    }
    if problems.is_empty() {
        Check::new("old install", true, "no leftovers")
    } else {
        Check::new("old install", false, problems.join("; "))
    }
}

fn logs_check(root: &Path) -> Check {
    let dir = crate::entry::LOG_DIR;
    if root.join(dir).is_dir() {
        Check::new("ai-logs", true, format!("{dir}/ exists"))
    } else {
        Check::new(
            "ai-logs",
            false,
            format!("{dir}/ is missing, so nothing is logged in this clone"),
        )
    }
}

fn log_file_check(root: &Path, name_override: Option<&str>) -> Check {
    let slug = crate::member_slug(root, name_override);
    let path = crate::entry::log_path(root, &slug).display().to_string();
    if slug == "unknown" {
        Check::new(
            "log file",
            false,
            format!("{path}; set `git config user.name` or CC_PROMPT_LOG_NAME"),
        )
    } else {
        Check::new("log file", true, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("cc-prompt-log-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        dir
    }

    fn old_group() -> Value {
        json!({ "hooks": [{ "type": "command", "command": "\"C:/Users/x/.cargo/bin/cc-prompt-log.exe\" hook claude" }] })
    }

    #[test]
    fn strips_absolute_path_entries_only() {
        let wrapper = json!({ "hooks": [{ "type": "command", "command": "sh \"$CLAUDE_PROJECT_DIR/scripts/prompt-log-hook\" claude" }] });
        let other = json!({ "hooks": [{ "type": "command", "command": "other" }] });
        let config = json!({
            "permissions": { "allow": ["Bash(ls)"] },
            "hooks": {
                "UserPromptSubmit": [old_group(), wrapper.clone(), other.clone()],
                "Stop": []
            }
        });
        let (stripped, removed) = strip_legacy(config);
        assert_eq!(removed, 1);
        assert_eq!(
            stripped["hooks"]["UserPromptSubmit"],
            json!([wrapper, other])
        );
        assert_eq!(stripped["hooks"]["Stop"], json!([]));
        assert_eq!(stripped["permissions"]["allow"][0], "Bash(ls)");
    }

    #[test]
    fn remove_legacy_leaves_unrelated_files_untouched() {
        let root = temp_dir("untouched");
        let [path] = legacy_paths(&root);
        let text = "{ \"hooks\": {\"Stop\": [ ]},\n \"model\": \"x\" }";
        std::fs::write(&path, text).unwrap();
        assert_eq!(remove_legacy(&root).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn remove_legacy_rewrites_a_file_with_old_entries() {
        let root = temp_dir("rewrite");
        let [path] = legacy_paths(&root);
        let mut pre = old_group();
        pre["matcher"] = json!("Agent|Task");
        let config = json!({ "hooks": { "UserPromptSubmit": [old_group()], "PreToolUse": [pre] } });
        std::fs::write(&path, config.to_string()).unwrap();
        assert_eq!(remove_legacy(&root).unwrap(), 2);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("cc-prompt-log"));
        assert_eq!(remove_legacy(&root).unwrap(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn remove_legacy_skips_a_missing_file() {
        let root = temp_dir("missing");
        assert_eq!(remove_legacy(&root).unwrap(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Runs git in `dir` without the developer's global or system config, so
    /// settings such as `commit.gpgsign` or `core.hooksPath` cannot break tests.
    fn git(dir: &Path, args: &[&str]) {
        let empty = std::env::temp_dir().join("cc-prompt-log-empty.gitconfig");
        std::fs::write(&empty, "").unwrap();
        let ok = std::process::Command::new("git")
            .env("GIT_CONFIG_GLOBAL", &empty)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "commit.gpgsign=false"])
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    fn repo(name: &str) -> PathBuf {
        let dir = temp_dir(name);
        git(&dir, &["init", "-q"]);
        git(&dir, &["config", "user.name", "Ada Lovelace"]);
        git(&dir, &["config", "user.email", "ada@example.invalid"]);
        dir
    }

    #[test]
    fn doctor_reports_each_failure() {
        let root = repo("doctor-fail");
        let checks = doctor(&root, None, None);
        assert_eq!(checks.len(), 6);
        let ok: Vec<bool> = checks.iter().map(|c| c.ok).collect();
        assert_eq!(ok, [false, false, false, false, false, true]);
        assert!(checks[2].detail.contains(".cursor/hooks.json"));
        for rel in [
            ".claude/settings.json",
            ".gemini/settings.json",
            ".cursor/hooks.json",
        ] {
            assert!(checks[3].detail.contains(rel), "{}", checks[3].detail);
        }
        assert!(checks[5].detail.contains("ada-lovelace.jsonl"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn doctor_flags_version_mismatch() {
        let root = temp_dir("doctor-version");
        assert!(!doctor(&root, Some("0.0.0"), None)[0].ok);
        assert!(doctor(&root, Some(crate::VERSION), None)[0].ok);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn doctor_flags_a_stale_build_of_the_same_version() {
        let root = temp_dir("doctor-stale");
        let stale = format!("{}+0000000000000000", env!("CARGO_PKG_VERSION"));
        let check = &doctor(&root, Some(&stale), None)[0];
        assert!(!check.ok);
        assert!(check.detail.contains("stale"), "{}", check.detail);
        assert!(!doctor(&root, Some(env!("CARGO_PKG_VERSION")), None)[0].ok);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn doctor_passes_in_a_set_up_clone() {
        let root = repo("doctor-pass");
        for rel in SHARED_CONFIGS {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("{{\"command\": \"sh {WRAPPER} x\"}}")).unwrap();
        }
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "chore(x): configs (#1)"]);
        git(&root, &["config", "core.hooksPath", ".githooks"]);
        std::fs::create_dir(root.join("ai-logs")).unwrap();
        let checks = doctor(&root, Some(crate::VERSION), Some("Grace Hopper"));
        assert!(checks.iter().all(|c| c.ok), "{checks:?}");
        assert!(checks[5].detail.contains("grace-hopper.jsonl"));

        let [legacy] = legacy_paths(&root);
        let config = serde_json::json!({ "hooks": { "UserPromptSubmit": [old_group()] } });
        std::fs::write(&legacy, config.to_string()).unwrap();
        let check = &doctor(&root, None, None)[3];
        assert!(!check.ok);
        assert!(check.detail.contains("settings.local.json"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
