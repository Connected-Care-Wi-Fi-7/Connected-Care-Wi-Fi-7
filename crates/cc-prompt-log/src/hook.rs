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
    /// Gemini CLI: `BeforeAgent`.
    Gemini,
    /// GitHub Copilot: the CLI's `userPromptSubmitted` and VS Code's `UserPromptSubmit`.
    Copilot,
}

impl Agent {
    /// Every supported agent.
    pub const ALL: [Agent; 5] = [
        Agent::Claude,
        Agent::Codex,
        Agent::Cursor,
        Agent::Gemini,
        Agent::Copilot,
    ];

    /// The name used on the command line and in the log.
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Cursor => "cursor",
            Agent::Gemini => "gemini",
            Agent::Copilot => "copilot",
        }
    }

    /// Looks an agent up by its name.
    pub fn from_name(name: &str) -> Option<Agent> {
        Agent::ALL.into_iter().find(|a| a.name() == name)
    }

    /// What the hook must print on stdout so the agent carries on unchanged.
    pub fn continue_output(self) -> &'static str {
        match self {
            // Claude Code, Codex and Copilot add or read any stdout.
            Agent::Claude | Agent::Codex | Agent::Copilot => "",
            Agent::Cursor => "{\"continue\":true}",
            Agent::Gemini => "{}",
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

/// Works out which agent really sent a payload. Several agents can be pointed
/// at one hook command (for example VS Code reads Claude's settings), so the
/// command-line `hint` is only used when the payload shape says nothing.
pub fn detect(hint: Agent, payload: &Value) -> Agent {
    let has = |k: &str| payload.get(k).is_some();
    let event = payload.get("hook_event_name").and_then(Value::as_str);
    if has("cursor_version") || has("conversation_id") {
        Agent::Cursor
    } else if event == Some("BeforeAgent") {
        Agent::Gemini
    } else if has("sessionId") {
        Agent::Copilot
    } else if has("turn_id") {
        Agent::Codex
    } else if payload.get("timestamp").is_some_and(Value::is_string)
        && event == Some("UserPromptSubmit")
    {
        Agent::Copilot
    } else {
        hint
    }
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
        Agent::Gemini => {
            let event = text(payload, "hook_event_name");
            if event.is_some_and(|e| e != "BeforeAgent") {
                return None;
            }
            Some(PromptEvent {
                kind: Kind::Prompt,
                prompt: text(payload, "prompt")?,
                session: text(payload, "session_id"),
                model: None,
                cwd: text(payload, "cwd"),
            })
        }
        Agent::Copilot => Some(PromptEvent {
            kind: Kind::Prompt,
            prompt: text(payload, "prompt")?,
            session: text(payload, "sessionId").or_else(|| text(payload, "session_id")),
            model: None,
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
        assert_eq!(Agent::from_name("vim"), None);
    }

    #[test]
    fn detects_the_real_sender() {
        let cursor = json!({ "cursor_version": "2", "prompt": "x" });
        assert_eq!(detect(Agent::Claude, &cursor), Agent::Cursor);
        let copilot = json!({ "sessionId": "s", "prompt": "x" });
        assert_eq!(detect(Agent::Claude, &copilot), Agent::Copilot);
        let claude =
            json!({ "session_id": "s", "hook_event_name": "UserPromptSubmit", "prompt": "x" });
        assert_eq!(detect(Agent::Claude, &claude), Agent::Claude);
    }

    #[test]
    fn reads_gemini_and_copilot_prompts() {
        let g = json!({ "hook_event_name": "BeforeAgent", "session_id": "g", "cwd": "/r", "prompt": "hi" });
        let e = parse(Agent::Gemini, &g).unwrap();
        assert_eq!(
            (e.prompt.as_str(), e.session.as_deref(), e.cwd.as_deref()),
            ("hi", Some("g"), Some("/r"))
        );
        let other = json!({ "hook_event_name": "AfterAgent", "prompt": "hi" });
        assert_eq!(parse(Agent::Gemini, &other), None);
        let c = json!({ "sessionId": "c", "cwd": "/w", "prompt": "yo" });
        let e = parse(Agent::Copilot, &c).unwrap();
        assert_eq!(
            (e.session.as_deref(), e.cwd.as_deref()),
            (Some("c"), Some("/w"))
        );
        let v = json!({ "session_id": "v", "prompt": "yo" });
        assert_eq!(
            parse(Agent::Copilot, &v).unwrap().session.as_deref(),
            Some("v")
        );
    }
}
