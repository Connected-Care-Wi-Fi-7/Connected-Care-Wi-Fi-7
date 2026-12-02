# Prompt logging

Every prompt a team member sends to an AI coding agent is saved to that member's own file in `ai-logs/`, and every pull request shows a collapsible list of the prompts it added. This backs up the team's AI-use declaration (see "AI-assisted work" in `CONTRIBUTING.md`).

The hook is the `cc-prompt-log` binary (`crates/cc-prompt-log`). It reads the hook input, asks git for some context and appends one line. It makes no network calls and no model calls, so it costs no tokens.

## Set up, once per clone

```sh
cargo install --locked --path crates/cc-prompt-log   # puts cc-prompt-log in ~/.cargo/bin
cc-prompt-log install                                # registers the hook for Claude Code, Codex and Cursor
```

`install` writes to project-level config files that git ignores, so it never changes anyone else's set-up:

| Agent | File | Hook |
| --- | --- | --- |
| Claude Code | `.claude/settings.local.json` | `UserPromptSubmit`, and `PreToolUse` on the `Agent`/`Task` tool for subagent prompts |
| Codex | `.codex/hooks.json` | `UserPromptSubmit`. Codex only loads project hooks once you have trusted the project |
| Cursor | `.cursor/hooks.json` | `beforeSubmitPrompt` |

Running `install` again is safe: it replaces its own entries and keeps any other hooks. Pass agent names to set up only some, for example `cc-prompt-log install claude`. Run it again after you rebuild or move the binary, because the configs store its full path. Restart the agent if it was already open.

Logging only happens inside a repository that has an `ai-logs/` folder, so the hook does nothing in other projects.

## What is logged

`ai-logs/<git-user-name>.jsonl`, where the name comes from `git config user.name`, lower-cased with hyphens. One JSON object per line:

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
| `prompt` | The prompt exactly as sent |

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
