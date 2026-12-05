# AI prompt logs

One file per team member, `<git-user-name>.jsonl`, with one line per prompt sent to an AI coding agent (Claude Code, Codex, Cursor). The `cc-prompt-log` hook writes them automatically. Logging is on in a clone only while this folder exists.

Set-up, the entry format, the commit rules and the privacy check are in [`docs/PROMPT_LOGGING.md`](../docs/PROMPT_LOGGING.md).

Check your log for personal data before you commit it. Anything committed here stays in git history.
