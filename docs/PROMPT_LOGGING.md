# Prompt logging

Every prompt a team member sends to an AI coding agent is saved to that member's own file in `ai-logs/`, and every pull request shows a collapsible list of the prompts it added. This backs up the team's AI-use declaration (see "AI-assisted work" in `CONTRIBUTING.md`).

The hook is `scripts/prompt-log.py`. It reads the hook input, asks git for some context and appends one line. It uses only the Python standard library, makes no network calls and no model calls, so it costs no tokens.

## Set up

Nothing to install beyond Python 3. The hook configs are committed, so every clone and worktree logs prompts as soon as an agent opens it:

| Agent | File | Hook | Runs |
| --- | --- | --- | --- |
| Claude Code | `.claude/settings.json` | `UserPromptSubmit`, and `PreToolUse` on the `Agent`/`Task` tool for subagent prompts | `python3`, or `python` when `python3` is missing or is the Windows Store stub |
| Codex | `.codex/hooks.json` | `UserPromptSubmit` | Same as Claude Code; on Windows, `python` through PowerShell |
| Cursor | `.cursor/hooks.json` | `beforeSubmitPrompt` | `python`, from the workspace root |

Agent-specific steps:

- **Claude Code:** approve the project hooks if asked. If you set up logging with the old `cc-prompt-log install`, delete its two `cc-prompt-log` entries from `.claude/settings.local.json`, or every prompt is logged twice.
- **Codex:** trust the project, then run `/hooks` and trust the hook. Codex runs no project hooks until both are done.
- **Cursor:** `python` must be on PATH and run Python 3. On macOS and Linux that is often only `python3`. Cursor also runs the hooks in `.claude/settings.json`; the script ignores those calls, so Cursor prompts are logged once.

Restart an agent that was already open. If Python is missing, the agent shows a hook error and the prompt is not logged, but it still goes through.

Logging only happens inside a repository that has an `ai-logs/` folder, so the hook does nothing in other projects.

To test the script:

```sh
python3 -m unittest discover -s scripts -p "test_prompt_log.py"
```

## What is logged

`ai-logs/<name>.jsonl`. The name comes from the `CC_PROMPT_LOG_NAME` environment variable if it is set, otherwise from `git config user.name`, lower-cased with hyphens. One JSON object per line:

```json
{"ts":"2026-12-02T11:24:03Z","agent":"claude","kind":"prompt","session":"6dc1639d","branch":"feat/hampel-filter","last_commit":"feat(cc-dsp): add window config (#12)","dirty_files":3,"prompt":"add Hampel filter to cc-dsp with window 7"}
```

| Field | Meaning |
| --- | --- |
| `ts` | UTC time of the prompt |
| `agent` | `claude`, `codex` or `cursor` |
| `kind` | `prompt` if you typed it, `subagent` if an agent wrote it for one of its subagents |
| `session` | The agent's session or conversation id |
| `model` | The model, when the agent reports it. Codex and Cursor do; Claude Code only does for subagents given a model |
| `branch`, `last_commit`, `dirty_files` | Git context: current branch, last commit subject, uncommitted files (not counting the logs) |
| `prompt` | The prompt as sent. The Claude desktop app wraps it in thread markup; only your own message is kept. Turns the agent injects itself, such as task notifications, are not logged |

AI responses and tool output are not logged.

## Committing your log

Commit your log in its own commit, alongside the work it belongs to:

```sh
git add ai-logs/
git commit -m "chore(ai-logs): update prompt log (#<issue>)"
```

The commit-size check does not count `ai-logs/`. Each member only appends to their own file, so logs do not conflict.

**Check your log for personal data before you commit it.** Names, room numbers or anything else that identifies a person must not be committed (see "Privacy and data rules" in `CONTRIBUTING.md`). Edit or delete such lines first: once pushed, they stay in git history.

## The pull request summary

`.github/workflows/ai-prompt-summary.yml` runs on every push to a pull request. It runs `cc-prompt-log pr-summary <base> <head> <body-file>`, which reads the lines the PR added to `ai-logs/`, and replaces the part of the PR body between `<!-- ai-prompts:start -->` and `<!-- ai-prompts:end -->`. If the markers are missing, the section is added at the end. Prompts are shortened to 120 characters there; the full text is in the log.

Preview it locally with:

```sh
cargo run -p cc-prompt-log -- pr-summary origin/main HEAD
```

The workflow skips pull requests from forks, whose token cannot edit the body.
