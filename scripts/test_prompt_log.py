"""Tests for scripts/prompt-log.py. Run: python3 -m unittest discover -s scripts -p "test_prompt_log.py"."""

import importlib.util
import io
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("prompt_log", HERE / "prompt-log.py")
pl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pl)

WAKE = (
    '<wake reason="mention">\n  <thread ts="t">\n'
    '    <message trigger="true" from="human" trust="principal" id="m1">fix &amp; test</message>\n'
    '    <message trigger="false" from="human" trust="other" id="m2">not mine</message>\n'
    "  </thread>\n</wake>\n"
)


class Repo(unittest.TestCase):
    """Each test gets a throwaway git repository with an ai-logs/ folder."""

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="prompt-log-")
        env = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
        patcher = mock.patch.dict(os.environ, env)
        patcher.start()
        self.addCleanup(patcher.stop)
        os.environ.pop("CC_PROMPT_LOG_NAME", None)
        self.addCleanup(shutil.rmtree, self.dir, True)
        for args in (
            ["init", "-q", "-b", "feat/demo"],
            ["config", "user.name", "Ada Lovelace"],
            ["config", "user.email", "ada@example.invalid"],
            ["commit", "-q", "--allow-empty", "-m", "chore(x): start (#1)"],
        ):
            subprocess.run(["git", "-C", self.dir, *args], check=True)
        os.mkdir(os.path.join(self.dir, "ai-logs"))
        pathlib.Path(self.dir, "work.txt").write_text("dirty")

    def run_hook(self, agent, payload):
        return pl.log(agent, json.dumps(payload), "/")

    def lines(self, name="ada-lovelace"):
        path = pathlib.Path(self.dir, "ai-logs", name + ".jsonl")
        if not path.exists():
            return []
        return [json.loads(l) for l in path.read_text(encoding="utf-8").splitlines()]

    def test_logs_each_agent_with_git_context(self):
        self.run_hook("claude", {"hook_event_name": "UserPromptSubmit", "session_id": "s1",
                                 "cwd": self.dir, "prompt": "hello claude"})
        self.run_hook("codex", {"session_id": "s2", "model": "gpt-5", "cwd": self.dir,
                                "prompt": "hello codex"})
        self.run_hook("cursor", {"conversation_id": "s3", "workspace_roots": [self.dir],
                                 "prompt": "hello cursor"})
        got = self.lines()
        self.assertEqual([e["agent"] for e in got], ["claude", "codex", "cursor"])
        first = got[0]
        self.assertEqual(list(first), ["ts", "agent", "kind", "session", "branch",
                                       "last_commit", "dirty_files", "prompt"])
        self.assertEqual(first["kind"], "prompt")
        self.assertEqual(first["branch"], "feat/demo")
        self.assertEqual(first["last_commit"], "chore(x): start (#1)")
        self.assertRegex(first["ts"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")
        # work.txt is dirty; the log file itself does not count.
        self.assertEqual(got[2]["dirty_files"], 1)
        self.assertEqual(got[1]["model"], "gpt-5")

    def test_logs_claude_subagent_prompts_only_for_agent_tool(self):
        base = {"hook_event_name": "PreToolUse", "cwd": self.dir}
        self.run_hook("claude", {**base, "tool_name": "Bash", "tool_input": {"command": "ls"}})
        self.run_hook("claude", {**base, "tool_name": "Agent",
                                 "tool_input": {"prompt": "search", "model": "haiku"}})
        got = self.lines()
        self.assertEqual([(e["kind"], e["prompt"], e["model"]) for e in got],
                         [("subagent", "search", "haiku")])

    def test_keeps_only_the_members_text_from_app_markup(self):
        self.run_hook("claude", {"hook_event_name": "UserPromptSubmit", "cwd": self.dir,
                                 "prompt": WAKE})
        self.assertEqual([e["prompt"] for e in self.lines()], ["fix & test"])

    def test_skips_injected_turns_and_cursor_copies(self):
        for prompt in ("<task-notification>done</task-notification>",
                       "<local-command-caveat>x</local-command-caveat>",
                       '<relay from="x">hi</relay>', "   "):
            self.run_hook("claude", {"hook_event_name": "UserPromptSubmit", "cwd": self.dir,
                                     "prompt": prompt})
        # Cursor running the hooks in .claude/settings.json.
        self.run_hook("claude", {"conversation_id": "c", "cursor_version": "2",
                                 "cwd": self.dir, "prompt": "dup"})
        self.assertEqual(self.lines(), [])

    def test_name_override(self):
        with mock.patch.dict(os.environ, {"CC_PROMPT_LOG_NAME": "Grace Hopper"}):
            self.run_hook("codex", {"cwd": self.dir, "prompt": "hi"})
        self.assertEqual(len(self.lines("grace-hopper")), 1)
        self.assertEqual(self.lines(), [])

    def test_does_nothing_without_ai_logs(self):
        os.rmdir(os.path.join(self.dir, "ai-logs"))
        self.assertIsNone(self.run_hook("codex", {"cwd": self.dir, "prompt": "hi"}))

    def test_keeps_non_ascii_prompts(self):
        self.run_hook("codex", {"cwd": self.dir, "prompt": "Žluťoučký kůň"})
        self.assertEqual(self.lines()[0]["prompt"], "Žluťoučký kůň")


class Unit(unittest.TestCase):
    def test_slug_matches_the_rust_slug(self):
        self.assertEqual(pl.slug("Ada Lovelace"), "ada-lovelace")
        self.assertEqual(pl.slug("  O'Brien__Jr. "), "o-brien-jr")
        self.assertEqual(pl.slug("Šárka Nováková"), "šárka-nováková")
        self.assertEqual(pl.slug(""), "unknown")
        self.assertEqual(pl.slug("!!!"), "unknown")

    def test_main_never_fails_and_answers_cursor(self):
        stdin = mock.Mock(buffer=io.BytesIO(b"not json"))
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(sys, "stdin", stdin), \
                mock.patch.object(sys, "stdout", out), mock.patch.object(sys, "stderr", err):
            self.assertEqual(pl.main(["prompt-log.py", "cursor"]), 0)
        self.assertEqual(out.getvalue(), '{"continue":true}\n')
        self.assertIn("prompt not logged", err.getvalue())


if __name__ == "__main__":
    unittest.main()
