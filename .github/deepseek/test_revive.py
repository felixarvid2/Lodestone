"""revive.sh restarts only the other lanes that are stopped, have a task and are not failing."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

import choose

TOOLS = Path(__file__).resolve().parent
LANES = ["openscale", "runcomputer"]


def task_for(lane):
    """A backlog task line owned by the given lane."""
    for i in range(100):
        task = f"Task number {i}."
        if choose.lane_of(task, LANES) == lane:
            return f"- [ ] {task}"
    raise AssertionError("no task for " + lane)


def run(title, status="completed", conclusion="success"):
    return {"display_title": f"DeepSeek agent ({title})", "status": status, "conclusion": conclusion}


class ReviveTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        self.log = self.tmp / "gh.log"
        self.runs = self.tmp / "runs.json"
        # The stand-in gh answers the run list with runs.json (through --jq) and logs dispatches.
        (self.bin / "gh").write_text(f"""#!/usr/bin/env bash
if [ "$1" = api ]; then
  [ -f "{self.tmp}/api-fails" ] && {{ echo "HTTP 500"; exit 1; }}
  shift; while [ "$#" -gt 0 ] && [ "$1" != --jq ]; do shift; done
  jq "$2" "{self.runs}"; exit
fi
echo "$*" >>"{self.log}"
""")
        (self.bin / "gh").chmod(0o755)
        self.backlog = self.tmp / "BACKLOG.md"
        self.backlog.write_text(task_for("openscale") + "\n" + task_for("runcomputer") + "\n")

    def revive(self, runs, lane="openscale", lanes="openscale,runcomputer"):
        self.log.unlink(missing_ok=True)
        self.runs.write_text(json.dumps({"workflow_runs": runs}))
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", AGENT_LANE=lane,
                   AGENT_LANES=lanes, GH_REPO="o/r", BACKLOG=str(self.backlog),
                   CHOOSE=str(TOOLS / "choose.py"), GITHUB_STEP_SUMMARY=str(self.tmp / "summary"))
        env.pop("GITHUB_OUTPUT", None)
        out = subprocess.run(["bash", str(TOOLS / "revive.sh")], env=env, text=True,
                             capture_output=True)
        self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
        started = self.log.read_text().splitlines() if self.log.exists() else []
        return out.stdout, started

    def test_restarts_a_stopped_lane(self):
        out, started = self.revive([run("openscale", "in_progress", None),
                                    run("runcomputer", conclusion="failure")])
        self.assertEqual(started, ["workflow run deepseek-agent.yml --ref main -f lane=runcomputer"])
        self.assertIn("Restarting lane runcomputer", out)

    def test_never_restarts_its_own_lane(self):
        _, started = self.revive([], lane="runcomputer")
        self.assertEqual(started, ["workflow run deepseek-agent.yml --ref main -f lane=openscale"])

    def test_leaves_a_queued_or_running_lane(self):
        for status in ("queued", "in_progress", "waiting", "pending"):
            _, started = self.revive([run("runcomputer", status, None)])
            self.assertEqual(started, [], status)

    def test_other_titles_do_not_count_as_runs_of_the_lane(self):
        _, started = self.revive([run("runcomputerx", "in_progress", None),
                                  {"display_title": "runcomputer", "status": "queued"}])
        self.assertEqual(len(started), 1)

    def test_three_failures_in_a_row_stop_the_lane(self):
        failed = [run("runcomputer", conclusion="failure")] * 3
        out, started = self.revive(failed + [run("runcomputer")])
        self.assertEqual(started, [])
        self.assertIn("failed its last three runs", out)
        _, started = self.revive([run("runcomputer")] + failed)
        self.assertEqual(len(started), 1)
        _, started = self.revive([run("runcomputer", conclusion="cancelled")] * 3)
        self.assertEqual(len(started), 1)
        # Cancelled runs between failures do not hide them; timeouts count as failures.
        mixed = [run("runcomputer", conclusion=c) for c in
                 ("failure", "cancelled", "timed_out", "skipped", "startup_failure", "success")]
        _, started = self.revive(mixed)
        self.assertEqual(started, [])

    def test_idle_lane_is_not_started(self):
        self.backlog.write_text(task_for("openscale") + "\n")
        out, started = self.revive([])
        self.assertEqual(started, [])
        self.assertIn("no task of its own", out)

    def test_first_lane_is_restarted_to_refill_an_empty_queue(self):
        self.backlog.write_text("- [x] Done.\n")
        _, started = self.revive([], lane="runcomputer")
        self.assertEqual(started, ["workflow run deepseek-agent.yml --ref main -f lane=openscale"])

    def test_unknown_or_single_lanes_start_nothing(self):
        _, started = self.revive([], lanes="openscale,evil;id")
        self.assertEqual(started, [])
        _, started = self.revive([], lanes="openscale")
        self.assertEqual(started, [])

    def test_a_failing_choice_starts_nothing(self):
        self.backlog.unlink()
        self.revive([])  # no backlog: the first lane may refill, others are idle
        env_choose = self.tmp / "choose.py"
        env_choose.write_text("import sys; sys.exit(1)\n")
        self.runs.write_text(json.dumps({"workflow_runs": []}))
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", AGENT_LANE="openscale",
                   AGENT_LANES="openscale,runcomputer", GH_REPO="o/r", BACKLOG=str(self.backlog),
                   CHOOSE=str(env_choose))
        self.log.unlink(missing_ok=True)
        out = subprocess.run(["bash", str(TOOLS / "revive.sh")], env=env, text=True,
                             capture_output=True)
        self.assertEqual(out.returncode, 0)
        self.assertFalse(self.log.exists())
        self.assertIn("Could not choose a task", out.stdout)

    def test_api_failure_starts_nothing_and_does_not_fail(self):
        (self.tmp / "api-fails").write_text("")
        out, started = self.revive([])
        self.assertEqual(started, [])
        self.assertIn("Could not list runs", out)


if __name__ == "__main__":
    unittest.main()
