//! Reads the JSON each agent sends to its prompt hook.

use crate::entry::Kind;
use serde_json::Value;

/// An agent whose prompt hook this tool understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    /// Claude Code: `UserPromptSubmit`, and `PreToolUse` on the Agent tool.
    Claude,
    /// OpenAI Codex CLI: `UserPromptSubmit`.
    Codex,
    /// Cursor: `beforeSubmitPrompt`.
    Cursor,
}

impl Agent {
    /// Every supported agent.
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Cursor];

    /// The name used on the command line and in the log.
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Cursor => "cursor",
        }
    }

    /// Looks an agent up by its name.
    pub fn from_name(name: &str) -> Option<Agent> {
        Agent::ALL.into_iter().find(|a| a.name() == name)
    }

    /// What the hook must print on stdout so the agent carries on unchanged.
    pub fn continue_output(self) -> &'static str {
        match self {
            // Claude Code and Codex add any stdout to the model's context.
            Agent::Claude | Agent::Codex => "",
            Agent::Cursor => "{\"continue\":true}",
        }
    }
}

/// Claude Code also runs its prompt hook for events it injects as user
/// turns, such as background task results. Those are not member prompts.
const CLAUDE_SYSTEM_TAGS: [&str; 1] = ["<task-notification>"];

/// The parts of a hook payload that go into the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptEvent {
    /// Typed by the member or sent to a subagent.
    pub kind: Kind,
    /// The prompt text.
    pub prompt: String,
    /// Session or conversation id.
    pub session: Option<String>,
    /// Model name, when the agent sends one.
    pub model: Option<String>,
    /// Directory the agent was working in.
    pub cwd: Option<String>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Extracts a prompt event from a hook payload. Returns `None` when the
/// payload has no prompt, for example a `PreToolUse` call for another tool.
pub fn parse(agent: Agent, payload: &Value) -> Option<PromptEvent> {
    match agent {
        Agent::Claude => {
            let session = text(payload, "session_id");
            let cwd = text(payload, "cwd");
            if text(payload, "hook_event_name").as_deref() == Some("PreToolUse") {
                let tool = text(payload, "tool_name")?;
                if tool != "Agent" && tool != "Task" {
                    return None;
                }
                let input = payload.get("tool_input")?;
                return Some(PromptEvent {
                    kind: Kind::Subagent,
                    prompt: text(input, "prompt")?,
                    session,
                    model: text(input, "model"),
                    cwd,
                });
            }
            let prompt = text(payload, "prompt")?;
            if CLAUDE_SYSTEM_TAGS
                .iter()
                .any(|t| prompt.trim_start().starts_with(t))
            {
                return None;
            }
            Some(PromptEvent {
                kind: Kind::Prompt,
                prompt,
                session,
                model: None,
                cwd,
            })
        }
        Agent::Codex => Some(PromptEvent {
            kind: Kind::Prompt,
            prompt: text(payload, "prompt")?,
            session: text(payload, "session_id"),
            model: text(payload, "model"),
            cwd: text(payload, "cwd"),
        }),
        Agent::Cursor => Some(PromptEvent {
            kind: Kind::Prompt,
            prompt: text(payload, "prompt")?,
            session: text(payload, "conversation_id"),
            model: text(payload, "model"),
            cwd: payload
                .get("workspace_roots")
                .and_then(Value::as_array)
                .and_then(|roots| roots.first())
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_claude_prompt() {
        let p = json!({ "hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": "/r", "prompt": "hi" });
        let e = parse(Agent::Claude, &p).unwrap();
        assert_eq!(
            (e.kind, e.prompt.as_str(), e.session.as_deref()),
            (Kind::Prompt, "hi", Some("s1"))
        );
    }

    #[test]
    fn reads_a_claude_subagent_prompt_and_ignores_other_tools() {
        let agent = json!({ "hook_event_name": "PreToolUse", "tool_name": "Agent",
            "tool_input": { "prompt": "search", "model": "haiku" } });
        let e = parse(Agent::Claude, &agent).unwrap();
        assert_eq!(
            (e.kind, e.model.as_deref()),
            (Kind::Subagent, Some("haiku"))
        );
        let bash = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": "ls" } });
        assert_eq!(parse(Agent::Claude, &bash), None);
    }

    #[test]
    fn reads_codex_and_cursor_prompts() {
        let codex = json!({ "session_id": "c", "model": "gpt", "cwd": "/r", "prompt": "fix" });
        assert_eq!(
            parse(Agent::Codex, &codex).unwrap().model.as_deref(),
            Some("gpt")
        );
        let cursor = json!({ "conversation_id": "k", "workspace_roots": ["/w"], "prompt": "go" });
        let e = parse(Agent::Cursor, &cursor).unwrap();
        assert_eq!(
            (e.session.as_deref(), e.cwd.as_deref()),
            (Some("k"), Some("/w"))
        );
    }

    #[test]
    fn skips_claude_task_notifications() {
        let p = json!({ "hook_event_name": "UserPromptSubmit",
            "prompt": "<task-notification>\n<status>completed</status>\n</task-notification>" });
        assert_eq!(parse(Agent::Claude, &p), None);
    }

    #[test]
    fn skips_payloads_without_a_prompt() {
        assert_eq!(parse(Agent::Codex, &json!({ "prompt": "" })), None);
        assert_eq!(parse(Agent::Cursor, &json!({})), None);
    }

    #[test]
    fn names_round_trip() {
        for a in Agent::ALL {
            assert_eq!(Agent::from_name(a.name()), Some(a));
        }
        assert_eq!(Agent::from_name("copilot"), None);
    }
}
