#!/usr/bin/env python3
"""Logs one AI agent prompt to ai-logs/<member>.jsonl.

Called by the hook configs in .claude/settings.json, .codex/hooks.json and
.cursor/hooks.json as "prompt-log.py <claude|codex|cursor>", with the hook
payload on stdin. Standard library only: no install step, no network calls.

Never blocks or changes the prompt: it always exits 0 and reports problems on
stderr. See docs/PROMPT_LOGGING.md.
"""

import datetime
import json
import os
import re
import subprocess
import sys

LOG_DIR = "ai-logs"
AGENTS = ("claude", "codex", "cursor")

# Turns agents inject as user prompts that the member did not type.
INJECTED = ("<task-notification>", "<local-command-caveat>")

MESSAGE = re.compile(r"<message(\s[^>]*)?>(.*?)</message>", re.DOTALL)


def text(payload, key):
    """The non-empty string at payload[key], or None."""
    value = payload.get(key) if isinstance(payload, dict) else None
    return value if isinstance(value, str) and value else None


def has_attr(tag, name, value):
    """True when the start tag holds name="value" as a whole attribute."""
    return re.search(r"(^|\s)" + name + '="' + value + '"', tag) is not None


def unescape(s):
    """Undoes the XML escaping of a message body."""
    return (
        s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", '"')
        .replace("&apos;", "'")
        .replace("&amp;", "&")
    )


def member_text(prompt):
    """The text the member typed, or None when the prompt is not theirs.

    The Claude desktop app wraps the typed text in thread markup: a <wake>
    element holding <message> elements. Only messages with from="human",
    trust="principal" and trigger="true" count, so another person's message
    in a shared thread is not logged as this member's.
    """
    t = prompt.strip()
    if not t or t.startswith(INJECTED) or re.match(r"<relay[\s>]", t):
        return None
    if not re.match(r"<wake[\s>]", t):
        return t
    parts = [
        unescape(body.strip())
        for attrs, body in MESSAGE.findall(t)
        if has_attr(attrs, "from", "human")
        and has_attr(attrs, "trust", "principal")
        and has_attr(attrs, "trigger", "true")
    ]
    return "\n".join(parts) or None


def parse(agent, payload):
    """Returns (kind, prompt, session, model, cwd), or None if nothing to log."""
    if agent == "claude":
        # Cursor also runs the hooks in .claude/settings.json. It logs
        # through .cursor/hooks.json, so skip its copy here.
        if "cursor_version" in payload or "conversation_id" in payload:
            return None
        session, cwd = text(payload, "session_id"), text(payload, "cwd")
        if text(payload, "hook_event_name") == "PreToolUse":
            if text(payload, "tool_name") not in ("Agent", "Task"):
                return None
            tool_input = payload.get("tool_input") or {}
            prompt = text(tool_input, "prompt")
            if not prompt:
                return None
            return ("subagent", prompt, session, text(tool_input, "model"), cwd)
        prompt = member_text(text(payload, "prompt") or "")
        return ("prompt", prompt, session, None, cwd) if prompt else None
    prompt = text(payload, "prompt")
    if not prompt:
        return None
    if agent == "codex":
        return ("prompt", prompt, text(payload, "session_id"),
                text(payload, "model"), text(payload, "cwd"))
    roots = payload.get("workspace_roots") or []
    cwd = roots[0] if roots and isinstance(roots[0], str) else None
    return ("prompt", prompt, text(payload, "conversation_id"),
            text(payload, "model"), cwd)


def git(cwd, *args):
    """git's stdout without the final newline, or None on failure."""
    try:
        out = subprocess.run(
            ["git", "-C", cwd, *args], capture_output=True,
            encoding="utf-8", errors="replace", check=False,
        )
    except OSError:
        return None
    return out.stdout.rstrip("\n") if out.returncode == 0 else None


def slug(name):
    """Lower-case letters and digits, each run of anything else one hyphen.

    Keeps non-ASCII letters such as "š", like slug() in cc-prompt-log.
    """
    out = "".join(c if c.isalnum() else "-" for c in name.lower())
    return re.sub(r"-+", "-", out).strip("-") or "unknown"


def log(agent, raw, fallback_cwd):
    """Appends one line for this payload. Returns the log path, or None."""
    payload = json.loads(raw)
    if not isinstance(payload, dict):
        return None
    event = parse(agent, payload)
    if event is None:
        return None
    kind, prompt, session, model, cwd = event
    root = git(cwd or fallback_cwd, "rev-parse", "--show-toplevel")
    if not root or not os.path.isdir(os.path.join(root, LOG_DIR)):
        return None
    name = os.environ.get("CC_PROMPT_LOG_NAME") or git(root, "config", "user.name") or ""
    status = git(root, "status", "--porcelain") or ""
    entry = {
        "ts": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "agent": agent,
        "kind": kind,
        "session": session,
        "model": model,
        "branch": git(root, "branch", "--show-current") or None,
        "last_commit": git(root, "log", "-1", "--format=%s") or None,
        "dirty_files": sum(
            1 for line in status.splitlines() if line and " " + LOG_DIR + "/" not in line
        ),
        "prompt": prompt,
    }
    line = json.dumps(
        {k: v for k, v in entry.items() if v is not None},
        ensure_ascii=False, separators=(",", ":"),
    )
    path = os.path.join(root, LOG_DIR, slug(name) + ".jsonl")
    with open(path, "a", encoding="utf-8", newline="\n") as f:
        f.write(line + "\n")
    return path


def main(argv):
    """Hook entry point. Always returns 0."""
    agent = argv[1] if len(argv) > 1 else ""
    try:
        if agent not in AGENTS:
            raise ValueError("unknown agent: " + repr(agent))
        raw = sys.stdin.buffer.read().decode("utf-8", errors="replace")
        log(agent, raw, os.getcwd())
    except Exception as e:  # never block the agent
        sys.stderr.write("prompt-log: prompt not logged (%s)\n" % e)
    if agent == "cursor":
        sys.stdout.write('{"continue":true}\n')
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
