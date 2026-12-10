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
}
