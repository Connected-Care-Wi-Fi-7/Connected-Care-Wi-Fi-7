# Prompt logging

Every prompt a team member sends to an AI coding agent is saved to that member's own file in `ai-logs/`, and every pull request shows a collapsible list of the prompts it added. This backs up the team's AI-use declaration (see "AI-assisted work" in `CONTRIBUTING.md`).

The hook is the `cc-prompt-log` binary (`crates/cc-prompt-log`). It reads the hook input, asks git for some context and appends one line. It makes no network calls and no model calls, so it costs no tokens.

## Set up, once per machine

```sh
cargo run -p cc-prompt-log -- setup
```

`setup` does four things, then runs `doctor` and prints the trust steps below:

1. Runs `cargo install --locked --path crates/cc-prompt-log`, which puts `cc-prompt-log` in `~/.cargo/bin`.
2. Runs `git config core.hooksPath .githooks`.
3. Removes entries left in `.claude/settings.local.json` by the old `install` command.
4. Checks the result. It exits with status 1 if a check fails.

Use `cargo run`, not an installed `cc-prompt-log`. On Windows a running program cannot replace its own file, so the installed binary cannot update itself. Run `setup` again after `git pull` changes the crate; `doctor` reports the installed binary as stale until you do.

The hook configs are committed to the repository, so there is nothing else to register. Restart any agent that was already open, then do the trust step for your agent:

| Agent | Trust step |
| --- | --- |
| Claude Code | None. Approve the project hooks if asked |
| Codex | The project must be trusted. Run `/hooks` and choose Trust |
| Cursor | None |
| Gemini CLI | Trust the folder when asked |
| GitHub Copilot (CLI and VS Code) | Trust the folder |

Logging only happens inside a repository that has an `ai-logs/` folder, so the hook does nothing in other projects.

## Supported agents

| Agent | Config file | Event | Windows shell | Verified |
| --- | --- | --- | --- | --- |
| Claude Code (CLI, desktop app) | `.claude/settings.json` | `UserPromptSubmit`, and `PreToolUse` on `Agent`/`Task` for subagent prompts | Git Bash | CLI verified on Windows. Desktop app thread markup handled from real transcripts |
| Codex | `.codex/hooks.json` | `UserPromptSubmit` | `commandWindows` runs the PowerShell wrapper | Not verified yet |
| Cursor | `.cursor/hooks.json` | `beforeSubmitPrompt` | Needs Git's `sh` on PATH | Not verified yet |
| Gemini CLI | `.gemini/settings.json` (also sets `context.fileName` to `AGENTS.md`) | `BeforeAgent` | Needs Git's `sh` on PATH | Not verified yet |
| GitHub Copilot (CLI, VS Code) | `.github/hooks/prompt-log.json` | `userPromptSubmitted` | PowerShell wrapper | Not verified yet |

The configs for agents marked "not verified yet" follow the vendors' documentation. Report anything that does not log.

Every config calls `scripts/prompt-log-hook` (sh) or `scripts/prompt-log-hook.ps1`. The wrapper:

- uses `cc-prompt-log` from your PATH if there is one;
- otherwise, when `cargo` is on PATH, builds a private copy into `target/prompt-log` on every prompt and runs it. The build is incremental, so it only recompiles after the crate changed. The first prompt can take a minute, and the agent may time out that once. If the build fails, the previous private copy is used;
- otherwise runs the previous private copy, if there is one;
- otherwise prints `cc-prompt-log: prompt not logged (...)` on stderr;
- never blocks or changes your prompt, and always exits 0;
- does nothing when `GITHUB_ACTIONS=true`, which is how the Copilot cloud agent runs.

## Check that it works

```sh
cargo run -p cc-prompt-log -- doctor
```

`doctor` runs six checks and exits with status 1 if one fails. `cc-prompt-log --version` shows which build is on your PATH: the package version, `+`, and a fingerprint of the crate's sources, for example `cc-prompt-log 0.1.0+40e6a12b2758ed95`.

| Check | Passes when |
| --- | --- |
| `binary` | `cc-prompt-log` is on PATH and was built from this checkout's sources (same version and fingerprint). Otherwise it reports the binary as stale |
| `git hooks` | `core.hooksPath` is `.githooks` |
| `agent configs` | All five shared configs exist and call the wrapper |
| `old install` | No old `install` entries are left in `.claude/settings.local.json`, and git tracks `.claude/settings.json`, `.codex/hooks.json`, `.cursor/hooks.json` and `.gemini/settings.json` (no untracked personal copies) |
| `ai-logs` | The `ai-logs/` folder exists |
| `log file` | Your log file name is known (see "Log file name") |

Then send the prompt `ping` to your agent and run:

```sh
tail -n 1 ai-logs/<you>.jsonl
```

The last line should hold `"prompt":"ping"`.

## Upgrading from `install`

The old `cc-prompt-log install` command is gone: it now stops with an error that points to `setup`. Older installs wrote `.codex/hooks.json` and `.cursor/hooks.json` locally, and `.claude/settings.json` and `.gemini/settings.json` used to be ignored by git, so you may have personal copies. The repository now tracks all four.

1. Before `git pull`, clear any of the four that you have:
   - `.claude/settings.json`: move your personal settings to `.claude/settings.local.json`, then delete the file.
   - `.gemini/settings.json`: move your personal settings to `~/.gemini/settings.json`, then delete the file.
   - `.codex/hooks.json` and `.cursor/hooks.json`: delete them if they hold nothing but the old entry; otherwise move your other hooks to the user-level file first.

   Without this, `git pull` fails with "untracked working tree files would be overwritten", and a personal copy left behind could later be committed by mistake.
2. Run `git pull`.
3. Run `cargo run -p cc-prompt-log -- setup`. It also removes the old entries from `.claude/settings.local.json`.

## Exactly once

Cursor and Copilot also run the hooks in `.claude/settings.json`, so one prompt can reach the logger twice. The logger finds the real agent from the hook input and drops a repeat of the same prompt within 30 seconds (`DEDUPE_WINDOW_SECS`), so each prompt is logged once. A side effect: an identical prompt sent twice within 30 seconds is logged once.

Claude Code desktop app threads wrap messages in markup. Only your own message is logged. Notes from other Claude sessions (`<relay>`), task notifications and local-command caveats are skipped.

## Not supported

- Agents without hooks, for example Windsurf, Cline, Aider and JetBrains AI.
- Cloud sessions: the Copilot cloud agent, Codex cloud and Claude Code on the web.
- Messages queued while an agent is still working on the previous turn.

## What is logged

`ai-logs/<name>.jsonl`. One JSON object per line:

```json
{"ts":"2026-12-02T11:24:03Z","agent":"claude","kind":"prompt","session":"6dc1639d","branch":"feat/hampel-filter","last_commit":"feat(cc-dsp): add window config (#12)","dirty_files":3,"prompt":"add Hampel filter to cc-dsp with window 7"}
```

| Field | Meaning |
| --- | --- |
| `ts` | UTC time of the prompt |
| `agent` | `claude`, `codex`, `cursor`, `gemini` or `copilot` |
| `kind` | `prompt` if you typed it, `subagent` if an agent wrote it for one of its subagents |
| `session` | The agent's session or conversation id |
| `model` | The model, when the agent reports it. Codex and Cursor do; Claude Code only does for subagents given a model; Gemini CLI and Copilot do not |
| `branch`, `last_commit`, `dirty_files` | Git context: current branch, last commit subject, uncommitted files (not counting the logs) |
| `prompt` | The prompt you sent, trimmed, with app thread markup removed (see "Exactly once") |

AI responses and tool output are not logged.

### Log file name

The name comes from `git config user.name`, lower-cased with hyphens. Set `CC_PROMPT_LOG_NAME` to use another name; it is slugged the same way. `doctor` shows the file it will write.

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
