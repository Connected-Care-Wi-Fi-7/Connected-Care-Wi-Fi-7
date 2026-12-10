# Prompt logging

Every prompt a team member sends to an AI coding agent is saved to that member's own file in `ai-logs/`, and every pull request shows a collapsible list of the prompts it added. This backs up the team's AI-use declaration (see "AI-assisted work" in `CONTRIBUTING.md`).

The hook is `scripts/prompt-log.py`. It reads the hook input, asks git for some context and appends one line. It uses only the Python standard library, makes no network calls and no model calls, so it costs no tokens.

## Turn on logging on your device

Do this once on every computer you use for this project. There is nothing to build or install from this repository: the hook configs are committed, so every clone and worktree is already wired up. Each agent just has to be allowed to run them.

### 1. Check Python 3

Run this in a terminal:

```sh
python3 --version || python --version
```

It must print `Python 3.x`. If it does not, install Python 3 from <https://www.python.org/downloads/>. On Windows, tick "Add python.exe to PATH" in the installer.

### 2. Get the configs

```sh
git switch main
git pull
```

If `git pull` stops with "untracked working tree files would be overwritten" for `.claude/settings.json`, `.codex/hooks.json` or `.cursor/hooks.json`, you have a personal copy from before. Move any settings you want to keep into `.claude/settings.local.json` (Claude Code) or your user-level config, delete the file and pull again.

### 3. Remove the old set-up, if you had it

If you ever ran `cc-prompt-log install`, open `.claude/settings.local.json` and delete the two hook entries whose command contains `cc-prompt-log`. Delete the file if nothing else is left in it. Otherwise every Claude Code prompt is logged twice.

### 4. Allow the hooks in each agent you use

| Agent | Where it works | What to do |
| --- | --- | --- |
| Claude Code | CLI, Claude desktop app (Code), VS Code and JetBrains extensions | Open the repository folder. Approve the project hooks if asked |
| Codex | CLI; the Codex app and IDE extension run the same hooks but are not tested yet | Trust the project when asked. Then run `/hooks` and trust the prompt-log hook. Codex runs no project hooks until both are done |
| Cursor | Cursor editor (not tested yet) | `python` (not only `python3`) must run Python 3. On macOS and Linux, check with `python --version` |

Then quit and restart any agent that was already open, so it reads the configs again.

### 5. Check that it logs

Send the prompt `ping` to your agent from inside the repository, then run:

```sh
tail -n 1 ai-logs/*.jsonl                 # macOS, Linux, Git Bash
```

```powershell
Get-Content ai-logs\*.jsonl -Tail 1     # Windows PowerShell
```

The last line of your file must hold `"prompt":"ping"`. Your file is `ai-logs/<your-git-user-name>.jsonl`, for example `ai-logs/ada-lovelace.jsonl`. Do this check once per agent.

### If nothing is logged

| Symptom | Fix |
| --- | --- |
| The agent shows a hook error mentioning `python` | Python 3 is missing from PATH. Go back to step 1 |
| No error and no line, in Codex | The project or the hook is not trusted. Run `/hooks` |
| No error and no line, in any agent | Restart the agent. Check you opened the repository itself: logging only happens in a repository with an `ai-logs/` folder |
| Every prompt appears twice | The old `cc-prompt-log` entries are still in `.claude/settings.local.json`. See step 3 |
| The line goes to the wrong file | Set `git config user.name` to your name, or set the `CC_PROMPT_LOG_NAME` environment variable |

### What cannot be logged

Only agents that run project hooks can log. Chats on claude.ai, the chat tab of the Claude desktop app, ChatGPT and other chat apps never see the repository, so their prompts are not logged. Declare that use yourself, as "AI-assisted work" in `CONTRIBUTING.md` asks.

### How the hooks are wired

| Agent | File | Hook | Runs |
| --- | --- | --- | --- |
| Claude Code | `.claude/settings.json` | `UserPromptSubmit`, and `PreToolUse` on the `Agent`/`Task` tool for subagent prompts | `python3`, or `python` when `python3` is missing or is the Windows Store stub |
| Codex | `.codex/hooks.json` | `UserPromptSubmit` | Same as Claude Code; on Windows, `python` through PowerShell |
| Cursor | `.cursor/hooks.json` | `beforeSubmitPrompt` | `python`, from the workspace root |

Cursor also runs the hooks in `.claude/settings.json`; the script ignores those calls, so Cursor prompts are logged once. If the script fails, the agent shows a hook error, but your prompt still goes through.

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
