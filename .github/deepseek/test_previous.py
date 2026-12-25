import tempfile
import unittest
from pathlib import Path

import previous


REPO = "owner/repo"


def run(i, conclusion, lane="openscale", status="completed", branch="main", event="workflow_dispatch",
        head=REPO, path=".github/workflows/deepseek-agent.yml"):
    return {"id": i, "conclusion": conclusion, "status": status, "head_branch": branch,
            "display_title": f"DeepSeek agent ({lane})", "event": event, "path": path,
            "head_repository": {"full_name": head}, "repository": {"full_name": REPO}}


def pick(runs):
    return previous.pick(runs, "openscale", 9, REPO)


class PickTest(unittest.TestCase):
    def test_last_failed_runs_of_the_lane_past_successes(self):
        # Runs overlap: a success in between can be another task's.
        runs = [run(5, "failure"), run(4, "failure", event="schedule"), run(3, "success"),
                run(2, "failure"), run(9, None, status="in_progress"),
                run(6, None, status="in_progress")]
        self.assertEqual(pick(runs), [5, 4, 2])

    def test_at_most_three(self):
        self.assertEqual(pick([run(i, "failure") for i in range(1, 9)]), [8, 7, 6])

    def test_successes_alone_mean_nothing_to_resume(self):
        self.assertEqual(pick([run(5, "success"), run(4, "success")]), [])

    def test_cancelled_other_lanes_and_branches_are_passed_over(self):
        runs = [run(8, "cancelled"), run(7, "failure", lane="runcomputer"),
                run(6, "failure", branch="other"), run(5, "failure")]
        self.assertEqual(pick(runs), [5])

    def test_runs_this_repository_did_not_start_are_passed_over(self):
        runs = [run(8, "failure", event="pull_request"), run(7, "failure", head="fork/repo"),
                run(6, "failure", path=".github/workflows/other.yml"), run(5, "failure")]
        self.assertEqual(pick(runs), [5])
        broken = run(4, "failure")
        broken["head_repository"] = None
        self.assertEqual(pick([broken]), [])

    def test_only_runs_before_the_current_one(self):
        self.assertEqual(pick([run(10, "failure")]), [])


class BusyTest(unittest.TestCase):
    def test_the_lanes_unfinished_runs_other_than_this_one(self):
        runs = [run(9, None, status="in_progress"), run(7, None, status="in_progress"),
                run(6, None, status="queued"), run(5, "failure"),
                run(4, None, status="in_progress", lane="runcomputer"),
                run(3, None, status="in_progress", event="pull_request"),
                run(2, None, status="in_progress", head="fork/repo"),
                run(1, None, status="in_progress", branch="other")]
        self.assertEqual(previous.busy(runs, "openscale", 9, REPO), [6, 7])


class MatchTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)

    def test_same_task_with_a_change(self):
        (self.dir / "TASK.txt").write_text("First   task\nmore\n")
        (self.dir / "change.patch").write_text("diff\n")
        self.assertTrue(previous.match("- [ ] First task", self.dir))
        self.assertFalse(previous.match("Second task", self.dir))

    def test_no_change_or_no_task(self):
        (self.dir / "TASK.txt").write_text("First\n")
        (self.dir / "change.patch").write_text("")
        self.assertFalse(previous.match("First", self.dir))
        (self.dir / "change.patch").write_text("diff\n")
        (self.dir / "TASK.txt").unlink()
        self.assertFalse(previous.match("First", self.dir))

    def test_a_task_the_agent_picked_itself_is_continued_until_it_is_done(self):
        (self.dir / "TASK.txt").write_text("Undo in text fields\n")
        (self.dir / "change.patch").write_text("diff\n")
        self.assertTrue(previous.match("", self.dir, "- [ ] Undo in text fields\n- [x] Other\n"))
        self.assertTrue(previous.match("", self.dir, "- [x] Other\n"))
        self.assertFalse(previous.match("", self.dir, "- [x] Undo in  text fields\n"))
        # A run that has a task of its own takes no other.
        self.assertFalse(previous.match("Other", self.dir, ""))
        # An assigned task stays in the backlog, so the chooser hands it out again.
        (self.dir / "assigned-task.txt").write_text("Undo in text fields\n")
        self.assertFalse(previous.match("", self.dir, ""))
        (self.dir / "assigned-task.txt").unlink()
        (self.dir / "TASK.txt").write_text("\n")
        self.assertFalse(previous.match("", self.dir, ""))

    def test_the_assigned_task_wins_over_the_ticked_one(self):
        (self.dir / "TASK.txt").write_text("Other task\n")
        (self.dir / "assigned-task.txt").write_text("First task\n")
        (self.dir / "change.patch").write_text("diff\n")
        self.assertTrue(previous.match("First task", self.dir))
        self.assertFalse(previous.match("Other task", self.dir))


if __name__ == "__main__":
    unittest.main()
