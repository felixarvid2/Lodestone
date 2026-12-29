"""Offline tests for choose.py."""

import datetime
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))
import choose  # noqa: E402

BACKLOG = """# Agent backlog

## HTML

- [x] Done thing.
- [ ] `template`: template contents as a separate document fragment, the "in template" insertion
  mode and the template stack.
- [ ] Fragment parsing.
"""
TASK = "`template`: template contents as a separate document fragment, the \"in template\" insertion"
NOW = datetime.datetime(2026, 12, 5, 20, 0, tzinfo=datetime.timezone.utc)


def pr(state, merged=False, claude=False, task=TASK, created="2026-12-05T19:00:00Z"):
    labels = [{"name": "deepseek"}] + ([{"name": "claude"}] if claude else [])
    body = "text\n<!-- agent-task: %s -->\n" % choose.task_key(task) if task else "no marker"
    return {"state": state, "mergedAt": "2026-12-05T19:30:00Z" if merged else None,
            "labels": labels, "body": body, "createdAt": created}


class ChooseTest(unittest.TestCase):
    def decide(self, prs, has_key=True, cap=3):
        return choose.decide(BACKLOG, prs, has_key, cap, now=NOW)

    def test_first_open_task_and_key(self):
        self.assertEqual(choose.first_open_task(BACKLOG), TASK)
        self.assertEqual(choose.task_key("- [ ]  " + TASK + "  "), choose.task_key(TASK))
        self.assertEqual(len(choose.task_key(TASK)), 16)

    def test_tasks_still_being_published_are_skipped(self):
        backlog = "# B\n\n- [ ] A.\n- [x] Done.\n- [ ] B.\n- [ ] C.\n- [ ] D.\n"
        def decide(busy, max_busy=2):
            return choose.decide(backlog, [], False, 3, now=NOW, busy=busy, max_busy=max_busy)
        self.assertEqual(decide([]), ("deepseek", "A."))
        # A and its neighbours (here a done task) are skipped; B is two entries away.
        self.assertEqual(decide(["- [ ] A."]), ("deepseek", "B."))
        # B's neighbours: Done and C. D is free.
        self.assertEqual(decide(["B."]), ("deepseek", "A."))
        self.assertEqual(decide(["A.", "C."], max_busy=3), ("idle", ""))
        self.assertEqual(decide(["A.", "D."], max_busy=3), ("deepseek", "B."))
        # At most max_busy changes in flight per lane; blank lines do not count.
        self.assertEqual(decide(["A.", "D."]), ("idle", ""))
        self.assertEqual(decide(["", " "]), ("deepseek", "A."))

    def test_open_agent_prs_count_as_busy(self):
        backlog = "# B\n\n- [ ] A.\n- [x] Done.\n- [ ] B.\n- [ ] C.\n- [ ] D.\n"
        self.assertEqual(choose.decide(backlog, [pr("OPEN", task="A.")], False, 3, now=NOW),
                         ("deepseek", "B."))
        self.assertEqual(choose.decide(backlog, [pr("CLOSED", task="A.")], False, 3, now=NOW),
                         ("deepseek", "A."))
        # Counted once when the busy file names the same task.
        self.assertEqual(choose.decide(backlog, [pr("OPEN", task="A.")], False, 3, now=NOW,
                                       busy=["- [ ] A."]), ("deepseek", "B."))
        self.assertEqual(choose.decide(backlog, [pr("OPEN", task="A.")], False, 3, now=NOW,
                                       busy=["D."]), ("idle", ""))

    def test_no_second_refill_while_one_is_being_published(self):
        self.assertEqual(choose.decide("# B\n\n- [x] Old.\n", [], False, 3, now=NOW,
                                       busy=["New roadmap task."]), ("idle", ""))
        self.assertEqual(choose.decide("# B\n\n- [x] Old.\n", [], False, 3, now=NOW),
                         ("deepseek", ""))

    def test_busy_file_splits_only_on_newlines(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            backlog = os.path.join(d, "B.md")
            with open(backlog, "w") as f:
                f.write("# B\n\n- [ ] A.\n- [x] x.\n- [x] y.\n- [ ] B.\n")
            busy = os.path.join(d, "busy.txt")
            with open(busy, "w", newline="") as f:
                f.write("One.\rTwo.\u2028Three.\n")
            out = os.path.join(d, "out")
            os.environ["GITHUB_OUTPUT"] = out
            try:
                choose.main(["decide", "--backlog", backlog, "--prs", os.devnull, "--busy", busy])
            finally:
                del os.environ["GITHUB_OUTPUT"]
            with open(out) as f:
                self.assertEqual(f.read(), "mode=deepseek\ntask=A.\n")

    def test_a_task_after_one_being_published_waits(self):
        backlog = ("# B\n\n- [ ] (tag: a) First.\n- [x] x.\n- [ ] (after: a) Second.\n"
                   "- [x] y.\n- [ ] Third.\n")
        self.assertEqual(choose.decide(backlog, [], False, 3, now=NOW,
                                       busy=["- [ ] (tag: a) First."]),
                         ("deepseek", "Third."))

    def test_claimed_tasks_are_skipped(self):
        backlog = BACKLOG.replace("- [ ] `template`", "- [ ] (claimed: claude) `template`")
        self.assertEqual(choose.first_open_task(backlog), "Fragment parsing.")

    def test_claude_session_tasks_are_skipped(self):
        backlog = BACKLOG.replace("- [ ] `template`", "- [ ] (claude session) `template`")
        self.assertEqual(choose.first_open_task(backlog), "Fragment parsing.")
        both = backlog.replace("- [ ] Fragment", "- [ ] (claimed: claude) Fragment")
        self.assertIsNone(choose.first_open_task(both))

    def test_after_waits_for_open_tags(self):
        foundation = "- [ ] (claude session) (tag: js-core) Wire lode-js.\n"
        binding = "- [ ] (after: js-core) `classList`.\n"
        backlog = "# B\n\n" + binding + foundation
        # The binding waits while the foundation is open, and the foundation is Claude's.
        self.assertIsNone(choose.first_open_task(backlog))
        done = backlog.replace("- [ ] (claude session)", "- [x] (claude session)")
        self.assertEqual(choose.first_open_task(done), "(after: js-core) `classList`.")
        # An unknown or finished tag does not block.
        other = "# B\n\n- [ ] (after: nothing-open) Task.\n"
        self.assertEqual(choose.first_open_task(other), "(after: nothing-open) Task.")

    def test_two_deepseek_failures_escalate(self):
        self.assertEqual(self.decide([pr("CLOSED"), pr("CLOSED")]), ("claude", TASK))

    def test_one_failure_or_merged_does_not(self):
        self.assertEqual(self.decide([pr("CLOSED")])[0], "deepseek")
        self.assertEqual(self.decide([pr("CLOSED"), pr("MERGED", merged=True)])[0], "deepseek")
        # An open PR is not a failure; it is in flight, so its task (and here the only other one,
        # its neighbour) is skipped.
        self.assertEqual(self.decide([pr("CLOSED"), pr("OPEN")]), ("idle", ""))

    def test_closes_for_a_conflict_with_main_do_not_count(self):
        conflict = pr("CLOSED")
        conflict["labels"].append({"name": "conflict"})
        self.assertEqual(self.decide([conflict, pr("CLOSED")])[0], "deepseek")
        self.assertEqual(self.decide([conflict, pr("CLOSED"), pr("CLOSED")])[0], "claude")

    def test_failures_for_other_tasks_do_not_count(self):
        other = [pr("CLOSED", task="Fragment parsing."), pr("CLOSED", task=None)]
        self.assertEqual(self.decide(other + [pr("CLOSED")])[0], "deepseek")

    def test_claude_tries_a_task_only_once(self):
        prs = [pr("CLOSED"), pr("CLOSED"), pr("CLOSED", claude=True)]
        self.assertEqual(self.decide(prs)[0], "deepseek")

    def test_no_key_or_cap_reached(self):
        prs = [pr("CLOSED"), pr("CLOSED")]
        self.assertEqual(self.decide(prs, has_key=False)[0], "deepseek")
        self.assertEqual(self.decide(prs, cap=0)[0], "deepseek")
        busy = [pr("MERGED", merged=True, claude=True, task="x%d" % i) for i in range(3)]
        self.assertEqual(self.decide(prs + busy, cap=3)[0], "deepseek")
        old = [pr("MERGED", merged=True, claude=True, task="y%d" % i,
                  created="2026-12-03T10:00:00Z") for i in range(3)]
        self.assertEqual(self.decide(prs + old, cap=3)[0], "claude")

    def test_forged_marker_in_agent_text_is_ignored(self):
        forged = pr("CLOSED", task="Fragment parsing.")
        forged["body"] = "<!-- agent-task: %s -->\n" % choose.task_key(TASK) + forged["body"]
        self.assertEqual(self.decide([forged, pr("CLOSED")])[0], "deepseek")

    def test_bad_input_is_harmless(self):
        self.assertEqual(choose.decide("", [], True, 3, now=NOW), ("deepseek", ""))
        self.assertEqual(self.decide(["junk", {"labels": "x"}, {}])[0], "deepseek")


LANES = ["openscale", "runcomputer"]
MANY = "# B\n\n" + "".join("- [ ] Task number %d.\n" % i for i in range(40))


class LaneTest(unittest.TestCase):
    def test_every_task_has_exactly_one_lane(self):
        tasks = list(choose.eligible_tasks(MANY))
        owners = {lane: [t for t in tasks if choose.in_lane(t, lane, LANES)] for lane in LANES}
        self.assertEqual(sorted(owners["openscale"] + owners["runcomputer"]), sorted(tasks))
        self.assertFalse(set(owners["openscale"]) & set(owners["runcomputer"]))
        # Both lanes get work from a backlog of any size.
        self.assertTrue(owners["openscale"] and owners["runcomputer"])

    def test_each_lane_takes_its_own_first_task(self):
        first = {lane: choose.first_open_task(MANY, lane, LANES) for lane in LANES}
        self.assertNotEqual(first["openscale"], first["runcomputer"])
        for lane, task in first.items():
            self.assertEqual(choose.lane_of(task, LANES), lane)
            self.assertEqual(choose.decide(MANY, [], False, 3, now=NOW, lane=lane, lanes=LANES),
                             ("deepseek", task))

    def test_one_lane_or_none_takes_every_task(self):
        expected = choose.first_open_task(MANY)
        self.assertEqual(choose.first_open_task(MANY, "openscale", ["openscale"]), expected)
        self.assertEqual(choose.first_open_task(MANY, None, LANES), expected)
        self.assertEqual(choose.parse_lanes(" openscale, ,runcomputer "), LANES)
        self.assertEqual(choose.parse_lanes(None), [])

    def test_a_lane_without_tasks_idles(self):
        task = choose.first_open_task(MANY, "openscale", LANES)
        only = "# B\n\n- [ ] %s\n" % task
        self.assertEqual(choose.decide(only, [], False, 3, now=NOW, lane="runcomputer", lanes=LANES),
                         ("idle", ""))
        self.assertEqual(choose.decide(only, [], False, 3, now=NOW, lane="openscale", lanes=LANES),
                         ("deepseek", task))
        # An empty queue is refilled by the first lane only.
        empty = "# B\n\n- [x] Done.\n"
        self.assertEqual(choose.decide(empty, [], False, 3, now=NOW, lane="openscale", lanes=LANES),
                         ("deepseek", ""))
        self.assertEqual(choose.decide(empty, [], False, 3, now=NOW, lane="runcomputer", lanes=LANES),
                         ("idle", ""))

    def test_verify_refuses_another_lanes_task(self):
        task = choose.first_open_task(MANY, "runcomputer", LANES)
        done = MANY.replace("- [ ] " + task, "- [x] " + task)
        self.assertEqual(choose.completed_task(MANY, done, lane="runcomputer", lanes=LANES), task)
        with self.assertRaisesRegex(ValueError, "lane"):
            choose.completed_task(MANY, done, lane="openscale", lanes=LANES)
        # Without lanes, or with a single one, any eligible task is accepted as before.
        self.assertEqual(choose.completed_task(MANY, done), task)
        self.assertEqual(choose.completed_task(MANY, done, lane="openscale", lanes=["openscale"]), task)

    def test_decide_cli_reads_the_lane(self):
        import json
        import subprocess
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            backlog, prs = os.path.join(tmp, "B.md"), os.path.join(tmp, "prs.json")
            with open(backlog, "w") as f:
                f.write(MANY)
            with open(prs, "w") as f:
                json.dump([], f)
            env = dict(os.environ)
            env.pop("GITHUB_OUTPUT", None)
            for lane in LANES:
                out = subprocess.check_output(
                    [sys.executable, "-I", os.path.join(os.path.dirname(__file__), "choose.py"),
                     "decide", "--backlog", backlog, "--prs", prs, "--lane", lane,
                     "--lanes", ",".join(LANES)], encoding="utf-8", env=env)
                self.assertIn("task=" + choose.first_open_task(MANY, lane, LANES) + "\n", out)


class CompletionTest(unittest.TestCase):
    def test_wrapped_task_report_must_match_the_original_description(self):
        before = "- [ ] Row lanes\n  size the rows and\n  place items.\n- [ ] Other task\n"
        done = before.replace("[ ] Row", "[x] Row")
        full = "Row lanes size the rows and place items."
        self.assertEqual(choose.completed_task(before, done, full), "Row lanes")
        for bad in ("Row lanes size the rows", full + " Other task", "Row lanes edited"):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "TASK.txt"):
                choose.completed_task(before, done, bad)

    def test_infers_actual_task_when_the_first_was_skipped(self):
        done = BACKLOG.replace("[ ] Fragment", "[x] Fragment")
        self.assertEqual(choose.completed_task(BACKLOG, done), "Fragment parsing.")
        with self.assertRaisesRegex(ValueError, "escalated"):
            choose.completed_task(BACKLOG, done, forced=TASK)
        with self.assertRaisesRegex(ValueError, "TASK.txt"):
            choose.completed_task(BACKLOG, done, reported=TASK)

    def test_split_retains_parent_key_and_accepts_child_report(self):
        done = BACKLOG.replace("[ ] `template`", "[x] `template`")
        done += "- [x] Part one.\n- [ ] Part two.\n"
        self.assertEqual(choose.completed_task(BACKLOG, done, "Part one.", TASK), TASK)

    def test_refilling_a_queue_whose_only_open_task_is_reserved(self):
        # The agent sees no task it may take, adds new ones and ticks the first; the reserved task
        # stays open (runs 50852620068 and 50862542200 were refused here).
        before = "- [x] Done.\n- [ ] (claude session) Ferrite opt-in.\n"
        after = before + "\n## Part 32\n\n- [x] `accent-color` on controls\n- [ ] `appearance: none`\n"
        self.assertEqual(choose.completed_task(before, after, "`accent-color` on controls"),
                         "`accent-color` on controls")
        with self.assertRaisesRegex(ValueError, "reserved"):
            choose.completed_task(before, after.replace("- [ ] (claude", "- [x] (claude"))
        with self.assertRaisesRegex(ValueError, "one new task"):
            choose.completed_task(before, after.replace("[ ] `appearance", "[x] `appearance"))
        # A dependency that waits counts the same way.
        waiting = "- [ ] (claude session) Base (tag: js).\n- [ ] (after: js) Bindings.\n"
        self.assertEqual(choose.completed_task(waiting, waiting + "- [x] New task\n"), "New task")

    def test_missing_deleted_or_multiple_tasks(self):
        for after in (BACKLOG, BACKLOG.replace("- [ ] Fragment parsing.", ""),
                      BACKLOG.replace("[ ]", "[x]")):
            with self.subTest(after=after), self.assertRaises(ValueError):
                choose.completed_task(BACKLOG, after)

    def test_reserved_and_blocked_tasks(self):
        for marker in ("(claimed: claude)", "(claude session)", "(after: foo)"):
            before = f"- [ ] {marker} Task\n- [ ] (tag: foo) Foundation\n"
            with self.subTest(marker=marker), self.assertRaisesRegex(ValueError, "reserved"):
                choose.completed_task(before, before.replace("[ ]", "[x]", 1))

    def test_roadmap_refill(self):
        self.assertEqual(choose.completed_task("- [x] Old", "- [x] Old\n- [x] New\n- [ ] Later"), "New")



class MergeBacklogTest(unittest.TestCase):
    BASE = "# Part\n\n- [x] A\n  Done: a.\n- [ ] B\n  More on B\n  and on.\n"

    def merge(self, ours, theirs, base=BASE):
        return choose.merge_backlog(base, ours, theirs)

    def test_a_tick_beside_a_task_main_added(self):
        ours = self.BASE.replace("[ ] B", "[x] B") + "  Done: b.\n"
        theirs = self.BASE + "- [ ] C\n  More on C.\n"
        self.assertEqual(self.merge(ours, theirs), ours + "- [ ] C\n  More on C.\n")

    def test_new_tasks_of_both_sides_are_kept(self):
        ours = self.BASE.replace("[ ] B", "[x] B") + "- [ ] B2\n"
        theirs = self.BASE + "- [ ] C\n"
        self.assertEqual(self.merge(ours, theirs), ours + "- [ ] C\n")
        # A change may add tasks without ticking the one before them.
        self.assertEqual(self.merge(self.BASE + "- [ ] D\n", theirs), self.BASE + "- [ ] D\n- [ ] C\n")

    def test_what_cannot_be_told_is_refused(self):
        ticked = self.BASE.replace("[ ] B", "[x] B")
        for ours, theirs in [
            # Both changed the task, main dropped it, or both added the same one.
            (ticked, self.BASE.replace("and on", "and so on")),
            (ticked, "# Part\n\n- [x] A\n  Done: a.\n"),
            (self.BASE + "- [ ] C\n  One way.\n", self.BASE + "- [ ] C\n  Another.\n"),
            # The change removes or renames a task, or changes other text.
            ("# Part\n\n- [x] A\n  Done: a.\n", self.BASE + "- [ ] C\n"),
            (self.BASE.replace("[ ] B", "[x] Other"), self.BASE + "- [ ] C\n"),
            (self.BASE.replace("# Part", "# Chapter"), self.BASE + "- [ ] C\n"),
        ]:
            with self.assertRaises(ValueError):
                self.merge(ours, theirs)


if __name__ == "__main__":
    unittest.main()
