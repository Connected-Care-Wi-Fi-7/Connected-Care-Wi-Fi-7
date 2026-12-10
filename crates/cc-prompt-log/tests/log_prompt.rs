//! End-to-end: a hook payload goes in, a log line comes out, in a throwaway git repository.

use cc_prompt_log::entry::{Kind, LogEntry};
use cc_prompt_log::hook::Agent;
use cc_prompt_log::log_prompt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo(name: &str, with_logs: bool) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-prompt-log-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Without the developer's global or system config, so settings such as
    // commit.gpgsign or core.hooksPath cannot break the test.
    let empty = std::env::temp_dir().join("cc-prompt-log-empty.gitconfig");
    std::fs::write(&empty, "").unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .env("GIT_CONFIG_GLOBAL", &empty)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(["-c", "commit.gpgsign=false"])
                .arg("-C")
                .arg(&dir)
                .args(args)
                .status()
                .unwrap()
                .success()
        )
    };
    git(&["init", "-q", "-b", "feat/demo"]);
    git(&["config", "user.name", "Ada Lovelace"]);
    git(&["config", "user.email", "ada@example.invalid"]);
    git(&[
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "chore(x): start (#1)",
    ]);
    if with_logs {
        std::fs::create_dir(dir.join("ai-logs")).unwrap();
    }
    std::fs::write(dir.join("work.txt"), "dirty").unwrap();
    dir
}

fn payload(agent: Agent, cwd: &Path) -> String {
    let cwd = cwd.display().to_string();
    let v = match agent {
        Agent::Claude => {
            serde_json::json!({ "hook_event_name": "UserPromptSubmit", "session_id": "s", "cwd": cwd, "prompt": "hello claude" })
        }
        Agent::Codex => {
            serde_json::json!({ "session_id": "s", "model": "gpt", "cwd": cwd, "prompt": "hello codex" })
        }
        Agent::Cursor => {
            serde_json::json!({ "conversation_id": "s", "workspace_roots": [cwd], "prompt": "hello cursor" })
        }
        Agent::Gemini => {
            serde_json::json!({ "hook_event_name": "BeforeAgent", "session_id": "s", "cwd": cwd, "prompt": "hello gemini" })
        }
        Agent::Copilot => {
            serde_json::json!({ "sessionId": "s", "cwd": cwd, "prompt": "hello copilot" })
        }
    };
    v.to_string()
}

#[test]
fn logs_every_agent_to_the_member_file() {
    let dir = repo("all", true);
    for agent in Agent::ALL {
        let path = log_prompt(
            agent,
            &payload(agent, &dir),
            Path::new("/"),
            "2026-12-02T11:24:03Z".into(),
            None,
        )
        .unwrap()
        .unwrap();
        assert!(path.ends_with("ai-logs/ada-lovelace.jsonl"));
    }
    let text = std::fs::read_to_string(dir.join("ai-logs/ada-lovelace.jsonl")).unwrap();
    let entries: Vec<LogEntry> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(entries.len(), 5);
    let e = &entries[0];
    assert_eq!(
        (e.agent.as_str(), e.kind, e.prompt.as_str()),
        ("claude", Kind::Prompt, "hello claude")
    );
    assert_eq!(e.branch.as_deref(), Some("feat/demo"));
    assert_eq!(e.last_commit.as_deref(), Some("chore(x): start (#1)"));
    // work.txt is dirty; the log file itself does not count.
    assert_eq!(entries[2].dirty_files, 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn parses_a_payload_with_a_bom() {
    let dir = repo("bom", true);
    let text = format!("\u{feff}{}", payload(Agent::Claude, &dir));
    let path = log_prompt(Agent::Claude, &text, Path::new("/"), "t".into(), None)
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap().lines().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn does_nothing_without_an_ai_logs_folder() {
    let dir = repo("off", false);
    let got = log_prompt(
        Agent::Claude,
        &payload(Agent::Claude, &dir),
        Path::new("/"),
        "t".into(),
        None,
    )
    .unwrap();
    assert_eq!(got, None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rejects_a_payload_that_is_not_json() {
    assert!(log_prompt(Agent::Codex, "not json", Path::new("/"), "t".into(), None).is_err());
}

#[test]
fn two_configs_one_entry() {
    let dir = repo("twice", true);
    let body = payload(Agent::Cursor, &dir);
    let results = [Agent::Claude, Agent::Cursor].map(|hint| {
        log_prompt(
            hint,
            &body,
            Path::new("/"),
            "2026-12-02T11:24:03Z".into(),
            None,
        )
        .unwrap()
    });
    assert!(results[0].is_some());
    assert_eq!(results[1], None);
    let text = std::fs::read_to_string(dir.join("ai-logs/ada-lovelace.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 1);
    let e: LogEntry = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(e.agent, "cursor");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn concurrent_hooks_one_entry() {
    let dir = repo("race", true);
    let body = payload(Agent::Claude, &dir);
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let body = body.clone();
            std::thread::spawn(move || {
                log_prompt(
                    Agent::Claude,
                    &body,
                    Path::new("/"),
                    "2026-12-02T11:24:03Z".into(),
                    None,
                )
                .unwrap()
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let text = std::fs::read_to_string(dir.join("ai-logs/ada-lovelace.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn name_override_picks_the_file() {
    let dir = repo("name", true);
    let run = |name: Option<&str>| {
        log_prompt(
            Agent::Claude,
            &payload(Agent::Claude, &dir),
            Path::new("/"),
            "t".into(),
            name,
        )
        .unwrap()
        .unwrap()
    };
    assert!(run(Some("Grace Hopper")).ends_with("ai-logs/grace-hopper.jsonl"));
    assert!(run(Some("  ")).ends_with("ai-logs/ada-lovelace.jsonl"));
    std::fs::remove_dir_all(&dir).unwrap();
}
