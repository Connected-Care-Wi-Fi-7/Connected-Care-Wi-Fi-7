//! Registers the hook in each agent's project-level config.
//!
//! All three files live in folders git ignores (`.claude/`, `.codex/`,
//! `.cursor/`), so the hook is set up per clone and never committed.

use crate::hook::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Text that identifies a hook entry written by this tool.
const MARK: &str = "cc-prompt-log";

/// The config file for an agent, relative to the repository root.
pub fn config_path(root: &Path, agent: Agent) -> PathBuf {
    match agent {
        Agent::Claude => root.join(".claude").join("settings.local.json"),
        Agent::Codex => root.join(".codex").join("hooks.json"),
        Agent::Cursor => root.join(".cursor").join("hooks.json"),
        Agent::Gemini => root.join(".gemini").join("settings.json"),
        Agent::Copilot => root
            .join(".github")
            .join("hooks")
            .join("cc-prompt-log.json"),
    }
}

/// The shell command an agent runs for its hook.
pub fn command(exe: &Path, agent: Agent) -> String {
    format!("\"{}\" hook {}", exe.display(), agent.name())
}

/// Removes this tool's entries from one event's list of hook groups.
fn strip(list: &mut Value) {
    if let Some(groups) = list.as_array_mut() {
        groups.retain(|g| !g.to_string().contains(MARK));
    }
}

/// Returns `config` with this tool's hook registered for `agent`. Earlier
/// entries from this tool are replaced, other hooks are kept, so running
/// it again changes nothing.
pub fn register(mut config: Value, agent: Agent, command: &str) -> Value {
    if !config.is_object() {
        config = json!({});
    }
    if agent == Agent::Cursor && config.get("version").is_none() {
        config["version"] = json!(1);
    }
    if !config.get("hooks").is_some_and(Value::is_object) {
        config["hooks"] = json!({});
    }
    let hooks = &mut config["hooks"];
    let mut add = |event: &str, group: Value| {
        if !hooks.get(event).is_some_and(Value::is_array) {
            hooks[event] = json!([]);
        }
        strip(&mut hooks[event]);
        if let Some(list) = hooks[event].as_array_mut() {
            list.push(group);
        }
    };
    match agent {
        Agent::Claude => {
            let handler = json!([{ "type": "command", "command": command }]);
            add("UserPromptSubmit", json!({ "hooks": handler }));
            add(
                "PreToolUse",
                json!({ "matcher": "Agent|Task", "hooks": handler }),
            );
        }
        Agent::Codex => add(
            "UserPromptSubmit",
            json!({ "hooks": [{ "type": "command", "command": command, "timeout": 10 }] }),
        ),
        Agent::Cursor => add("beforeSubmitPrompt", json!({ "command": command })),
        // Registering these two is a later task; `install` refuses them for now.
        Agent::Gemini | Agent::Copilot => {}
    }
    config
}

/// Reads an agent's config under `root`, registers the hook and writes it back.
/// Returns the path written.
pub fn install(root: &Path, exe: &Path, agent: Agent) -> std::io::Result<PathBuf> {
    if matches!(agent, Agent::Gemini | Agent::Copilot) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!("installing the {} hook is not supported yet", agent.name()),
        ));
    }
    let path = config_path(root, agent);
    let current = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(std::io::Error::other)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    let updated = register(current, agent, &command(exe, agent));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = serde_json::to_string_pretty(&updated).map_err(std::io::Error::other)?;
    text.push('\n');
    std::fs::write(&path, text)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_claude_prompt_and_subagent_hooks() {
        let c = register(json!({}), Agent::Claude, "\"/x/cc-prompt-log\" hook claude");
        assert_eq!(
            c["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
            "\"/x/cc-prompt-log\" hook claude"
        );
        assert_eq!(c["hooks"]["PreToolUse"][0]["matcher"], "Agent|Task");
    }

    #[test]
    fn keeps_other_settings_and_is_idempotent() {
        let start = json!({
            "permissions": { "allow": ["Bash(ls)"] },
            "hooks": { "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "other" }] }] }
        });
        let once = register(start, Agent::Claude, "cc-prompt-log hook claude");
        let twice = register(once.clone(), Agent::Claude, "cc-prompt-log hook claude");
        assert_eq!(once, twice);
        assert_eq!(twice["permissions"]["allow"][0], "Bash(ls)");
        assert_eq!(
            twice["hooks"]["UserPromptSubmit"].as_array().map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn registers_codex_and_cursor_formats() {
        let codex = register(json!(null), Agent::Codex, "cc-prompt-log hook codex");
        assert_eq!(
            codex["hooks"]["UserPromptSubmit"][0]["hooks"][0]["type"],
            "command"
        );
        let cursor = register(json!({}), Agent::Cursor, "cc-prompt-log hook cursor");
        assert_eq!(cursor["version"], 1);
        assert_eq!(
            cursor["hooks"]["beforeSubmitPrompt"][0]["command"],
            "cc-prompt-log hook cursor"
        );
    }

    #[test]
    fn writes_config_files() {
        let root =
            std::env::temp_dir().join(format!("cc-prompt-log-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for agent in [Agent::Claude, Agent::Codex, Agent::Cursor] {
            let path = install(&root, Path::new("/bin/cc-prompt-log"), agent).unwrap();
            install(&root, Path::new("/bin/cc-prompt-log"), agent).unwrap();
            let text = std::fs::read_to_string(path).unwrap();
            assert_eq!(
                text.matches("cc-prompt-log").count(),
                if agent == Agent::Claude { 2 } else { 1 }
            );
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
