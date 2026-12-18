import tempfile
import unittest
from pathlib import Path

import previous


def run(i, conclusion, lane="openscale", status="completed", branch="main"):
    return {"id": i, "conclusion": conclusion, "status": status, "head_branch": branch,
            "display_title": f"DeepSeek agent ({lane})"}


class PickTest(unittest.TestCase):
    def test_last_failed_run_of_the_lane(self):
        runs = [run(5, "failure"), run(4, "success"), run(9, None, status="in_progress")]
        self.assertEqual(previous.pick(runs, "openscale", 9), 5)

    def test_success_means_nothing_to_resume(self):
        self.assertIsNone(previous.pick([run(5, "success"), run(4, "failure")], "openscale", 9))

    def test_cancelled_other_lanes_and_branches_are_passed_over(self):
        runs = [run(8, "cancelled"), run(7, "failure", lane="runcomputer"),
                run(6, "failure", branch="other"), run(5, "failure")]
        self.assertEqual(previous.pick(runs, "openscale", 9), 5)

    def test_only_runs_before_the_current_one(self):
        self.assertIsNone(previous.pick([run(10, "failure")], "openscale", 9))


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


if __name__ == "__main__":
    unittest.main()
