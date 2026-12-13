"""Exercise the actual shell scripts with a local Git remote and stand-in CLIs."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import choose

TOOLS = Path(__file__).resolve().parent
BACKLOG = "docs/agent/BACKLOG.md"
WPT = "crates/lodestone/tests/wpt_css.rs"
PASSES = "tests/wpt/expected-pass.txt"


class WorkflowTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.out = self.root / "out"
        self.bin = self.root / "bin"
        self.bin.mkdir()
        remote = self.root / "origin.git"
        self.env = dict(
            HOME=str(self.root), PATH=f"{self.bin}:{os.environ['PATH']}",
            GIT_ALLOW_PROTOCOL="file", GIT_CONFIG_NOSYSTEM="1",
            RUNNER_TEMP=str(self.root), AGENT_OUT=str(self.out), AGENT_TOOLS=str(self.bin),
            AGENT_CONTEXT=str(self.root), AGENT_REPAIR_ROUNDS="0", NEXT_TASK="First",
            GITHUB_STEP_SUMMARY=str(self.root / "summary"), GITHUB_REPOSITORY="test/repo",
            GH_TOKEN="test", GITHUB_RUN_ID="42", RUN_URL="example", REVIEW_VERDICT="skipped",
            GUARD=str(TOOLS / "guard.sh"), CHOOSE=str(TOOLS / "choose.py"),
            REVIEW_MD=str(self.root / "review.md"))
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.org")
        self.git("config", f"url.{remote}.insteadOf", "https://x-access-token:test@github.com/test/repo.git")
        self.write(BACKLOG, "- [ ] First\n- [ ] Second\n")
        self.write("Cargo.toml", 'unsafe_code = "forbid"\n')
        self.write("crates/lode-html/tests/conformance.rs", "const BASELINE: usize = 1;\n")
        self.write(WPT, "const BASELINE: usize = 2;\n#[test]\nfn cases() {}\n")
        self.write(PASSES, "# Known passes\na\nb\n")
        self.write("tests/wpt/manifest.txt", "a a-ref\nb b-ref\n")
        self.git("add", ".")
        self.git("commit", "-qm", "base")
        self.git("clone", "--bare", ".", str(remote))
        self.env["BASE_SHA"] = self.git("rev-parse", "HEAD").strip()
        for name in ("PROMPT.md", "choose.py"):
            shutil.copy(TOOLS / name, self.bin)
        self.stub("checks.sh", 'echo "ok: checks"')
        self.stub("claude", """
            sed -i 's/\\[ \\] First/[x] First/' docs/agent/BACKLOG.md
            echo 'Title' >"$AGENT_OUT/PR_TITLE.txt"
            echo 'Body' >"$AGENT_OUT/PR_BODY.md"
            echo '{"type":"result","subtype":"success","is_error":false}'
        """)
        self.stub("gh", """
            echo "$*" >>"$RUNNER_TEMP/gh.log"
            case "$1 $2" in
                "pr create") echo "https://example.test/pull/42" ;;
                "run list") echo 123 ;;
            esac
        """)

    def stub(self, name, script):
        path = self.bin / name
        path.write_text("#!/bin/bash\nset -eu\n" + script + "\n")
        path.chmod(0o700)

    def write(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def command(self, *args, ok=True):
        proc = subprocess.run(args, cwd=self.repo, env=self.env, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True, timeout=15)
        self.assertEqual(proc.returncode == 0, ok, proc.stdout)
        return proc.stdout

    def git(self, *args):
        return self.command("git", *args)

    def agent(self, expected, *, ok=True):
        self.command("bash", TOOLS / "agent.sh", ok=ok)
        self.assertEqual((self.out / "status").read_text().strip(), expected)

    def publish(self, ok):
        # A separate runner starts from the base. Only the patch crosses jobs.
        self.git("restore", "--source=HEAD", "--staged", "--worktree", ".")
        self.command("bash", TOOLS / "publish.sh", ok=ok)
        body = (self.root / "body.md").read_text()
        self.assertEqual(choose.pr_key({"body": body}), choose.task_key("First"))
        commands = (self.root / "gh.log").read_text()
        self.assertEqual("pr merge" in commands, ok)
        self.assertEqual("workflow run" in commands, ok)
        self.assertEqual("pr close" in commands, not ok)

    def test_complete_run_infers_task_and_runs_ci(self):
        self.agent("passed")
        self.publish(True)

    def test_timeout_keeps_a_failed_attempt_for_escalation(self):
        with (self.bin / "claude").open("a") as script:
            script.write("exit 124\n")
        self.agent("failed")
        self.assertIn("exit 124", (self.out / "checks.md").read_text())
        self.publish(False)

    def test_turn_limit_even_on_zero_exit(self):
        self.stub("claude", """echo '{"type":"result","subtype":"error_max_turns","is_error":false}'""")
        self.agent("failed", ok=False)
        self.assertIn("without a successful result", (self.out / "checks.md").read_text())

    def test_reverted_task_fails_without_checking_main_or_spending_a_repair(self):
        self.env["AGENT_REPAIR_ROUNDS"] = "2"
        with (self.bin / "claude").open("a") as script:
            script.write("git restore docs/agent/BACKLOG.md\n")
        self.agent("failed", ok=False)
        self.assertEqual((self.out / "change.patch").read_bytes(), b"")
        self.assertEqual(len((self.out / "agent-exits.txt").read_text().splitlines()), 1)
        checks = (self.out / "checks.md").read_text()
        self.assertIn("assigned task produced no patch", checks)
        self.assertNotIn("ok: checks", checks)

    def test_empty_patch_for_escalated_task_fails_too(self):
        self.env["FORCED_TASK"] = self.env.pop("NEXT_TASK")
        self.stub("claude", """echo '{"type":"result","subtype":"success","is_error":false}'""")
        self.agent("failed", ok=False)

    def test_repair_needs_its_own_result(self):
        self.env["AGENT_REPAIR_ROUNDS"] = "1"
        self.stub("checks.sh", "exit 1")
        with (self.bin / "claude").open("a") as script:
            script.write('touch "$AGENT_OUT/tried"\n')
        cli = self.bin / "claude"
        self.stub("claude", '[ ! -f "$AGENT_OUT/tried" ] || exit 0\n' + cli.read_text())
        self.agent("failed")
        self.assertIn("without a successful result", (self.out / "checks.md").read_text())

    def test_missing_body_is_repairable(self):
        self.env["AGENT_REPAIR_ROUNDS"] = "1"
        with (self.bin / "claude").open("a") as script:
            script.write('if [ "$1" != -c ]; then echo " " >"$AGENT_OUT/PR_BODY.md"; fi\n')
        self.agent("passed")
        self.assertEqual(len((self.out / "agent-exits.txt").read_text().splitlines()), 2)

    def test_publisher_rechecks_metadata(self):
        self.agent("passed")
        (self.out / "PR_TITLE.txt").write_text(" \t\r\n")
        self.publish(False)
        self.assertIn("--title DeepSeek agent run 42 --body-file", (self.root / "gh.log").read_text())

    def test_patch_without_a_backlog_tick_cannot_merge(self):
        self.stub("claude", """
            echo 'change' >> Cargo.toml
            echo 'Title' >"$AGENT_OUT/PR_TITLE.txt"
            echo 'Body' >"$AGENT_OUT/PR_BODY.md"
            echo '{"type":"result","subtype":"success","is_error":false}'
        """)
        self.agent("failed")
        self.assertIn("Tick exactly one", (self.out / "checks.md").read_text())
        self.publish(False)

    def guard(self, ok):
        self.git("add", ".")
        return self.command("bash", TOOLS / "guard.sh", self.env["BASE_SHA"], ok=ok)

    def test_new_pass_and_higher_floor_allowed(self):
        self.write(PASSES, "a\nb\nc\n")
        self.write(WPT, "const BASELINE: usize = 3;\n#[test]\nfn cases() {}\n")
        self.assertIn("WPT 2 -> 3", self.guard(True))

    def test_new_pass_cannot_replace_an_old_one(self):
        self.write(PASSES, "a\nc\n")
        self.assertIn("pass list", self.guard(False))

    def test_lower_or_missing_floor(self):
        for floor in ("const BASELINE: usize = 1;", ""):
            self.write(WPT, floor + "\n#[test]\nfn cases() {}\n")
            self.assertIn("WPT CSS BASELINE", self.guard(False))

    def test_manifest_rename_rejected(self):
        self.git("mv", "tests/wpt/manifest.txt", "other.txt")
        self.assertIn("protected path", self.guard(False))


if __name__ == "__main__":
    unittest.main()
