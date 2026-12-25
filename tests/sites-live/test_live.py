"""Checks of the live-site list and the runner's log parsing (no network)."""
import datetime
import json
from pathlib import Path
import tempfile
import unittest

import review
import run
import tasks


class SitesTest(unittest.TestCase):
    def test_the_checked_in_list_is_the_fixed_corpus(self):
        sites = run.parse(run.SITES.read_text())
        run.check(sites)
        self.assertEqual([s["id"] for s in sites], [f"{i:03}" for i in range(1, 51)])

    def test_malformed_lines_are_refused(self):
        for line in ["001 | news | https://a.test/",
                     "1 | news | https://a.test/ | task",
                     "001 | blogs | https://a.test/ | task",
                     "001 | news | http://a.test/ | task",
                     "001 | news | https://a.test/ x | task",
                     "001 | news |  | task"]:
            with self.assertRaises(ValueError, msg=line):
                run.parse(line)
        self.assertEqual(run.parse("# comment\n\n001 | news | https://a.test/ | Read it.")[0],
                         {"id": "001", "category": "news", "url": "https://a.test/",
                          "task": "Read it."})

    def test_check_refuses_wrong_counts_and_duplicates(self):
        sites = run.parse(run.SITES.read_text())
        with self.assertRaises(ValueError):
            run.check(sites[:-1])
        with self.assertRaises(ValueError):
            run.check(sites[:-1] + [dict(sites[0], id="050")])
        with self.assertRaises(ValueError):
            run.check(sites[:-1] + [dict(sites[-1], category="news")])

    def test_summarize_reads_the_shell_events(self):
        log = ("renderer sandbox: seccomp active, Landlock active\n"
               "title: Example\n"
               "event: ResourceBlocked { url }\n"
               "event: ResourceBlocked { url }\n"
               "script error: boom\n"
               "event: LoadFinished { nav }\n")
        self.assertEqual(run.summarize(log), {"sandbox": True, "restarts": 0,
                                              "script_errors": 1, "blocked": 2,
                                              "finished": True, "title": "Example"})
        self.assertFalse(run.summarize("")["finished"])
        events = ('event: TitleChanged { title: Some("A \\"quoted\\" one") }\n'
                  'event: TitleChanged { title: None }\n')
        self.assertEqual(run.summarize(events)["title"], 'A "quoted" one')
        # In one process the errors are `ScriptError` events.
        self.assertEqual(run.summarize('event: ScriptError { message: "x" }\n')["script_errors"], 1)

    def test_the_sandboxed_command_isolates_and_the_other_does_not(self):
        sandboxed = run.command("shell", "https://a.test/", "a.png", False)
        self.assertIn("--isolated", sandboxed)
        # As the released program starts.
        self.assertIn("--system-fonts", sandboxed)
        self.assertNotIn("--isolated", run.command("shell", "https://a.test/", "a.png", True))
        self.assertEqual(sandboxed[-1], "https://a.test/")
        self.assertIn("1280", sandboxed)
        self.assertIn("--wait", run.command("shell", "https://a.test/", "a.png", True))


class TasksTest(unittest.TestCase):
    def setUp(self):
        self.sites = [{"id": "001"}, {"id": "002"}]

    def test_every_site_has_steps_that_end_with_a_result(self):
        steps = tasks.parse_tasks(tasks.TASKS.read_text(), run.parse(run.SITES.read_text()))
        self.assertEqual(len(steps), 50)
        for site, list_ in steps.items():
            self.assertIn(list_[-1][0], {"text", "title", "control", "article", "named", "moved"}, site)

    def test_steps_keep_their_order(self):
        text = "# note\n\n002: moved\n001: type box <- a <- b\n001: key Enter\n"
        self.assertEqual(tasks.parse_tasks(text, self.sites),
                         {"001": [("type", "box <- a <- b"), ("key", "Enter")],
                          "002": [("moved", None)]})

    def test_a_step_can_depend_on_the_question_before_it(self):
        text = "001: maybe button\n001: also type box <- a\n001: moved\n002: moved\n"
        steps = tasks.parse_tasks(text, self.sites)["001"]
        self.assertEqual(steps[1], ("also", "type box <- a"))
        for step in ["also click", "also maybe x", "also also moved", "also press x"]:
            with self.assertRaises(ValueError, msg=step):
                tasks.parse_tasks(f"001: maybe x\n001: {step}\n002: moved\n", self.sites)
        done = []

        class Page:
            def read(self, whole=False):
                return "", "", "", ['[3] button "Yes"']

            def call(self, tool, **arguments):
                done.append((tool, arguments))

        task = tasks.Task(Page())
        for pattern, clicks in [('button "Yes"', [3, 3]), ('button "No"', [])]:
            done.clear()
            tasks.MAYBE, kept = 0.01, tasks.MAYBE
            task.step("maybe", pattern)
            tasks.MAYBE = kept
            task.step("also", 'click button "Yes"')
            self.assertEqual([a["control"] for t, a in done if t == "click"], clicks)

    def test_malformed_steps_are_refused(self):
        for line in ["001 click x", "1: click x", "001: press x", "001: click", "001: moved x",
                     "001: type x", "001: also click x", "001: click (", "001: scroll far", "009: moved"]:
            with self.assertRaises(ValueError, msg=line):
                tasks.parse_tasks(f"001: moved\n002: moved\n{line}\n", self.sites)
        with self.assertRaisesRegex(ValueError, "002"):
            tasks.parse_tasks("001: moved\n", self.sites)

    def test_percentile_and_ends(self):
        self.assertIsNone(tasks.percentile([], 95))
        self.assertEqual(tasks.percentile([3, 1, 2], 95), 3)
        self.assertEqual(tasks.percentile(range(1, 101), 95), 95)
        log = ("title: Tab stopped: no\nFrame stopped: Broken pipe\nTab stopped: timed out\n"
               "renderer sandbox: seccomp active\n")
        self.assertEqual(tasks.ends(log), 2)

    def test_a_name_is_shown_when_most_of_its_words_are(self):
        self.assertTrue(tasks.says("Storm over the north sea closes ports", "Storm closes ports"))
        self.assertFalse(tasks.says("We value your privacy", "Storm closes ports"))
        self.assertFalse(tasks.says("Anything", ""))

    def test_an_article_has_its_headline_and_text(self):
        body = " more words of the story" * 30
        self.assertTrue(tasks.is_article("Storm closes ports - News", "Storm closes ports" + body,
                                         "Ferries wait for better weather"))
        self.assertTrue(tasks.is_article("News", "Storm closes ports" + body, "Storm closes ports"))
        self.assertFalse(tasks.is_article("Storm closes ports", "Storm closes ports", "Storm"))
        self.assertFalse(tasks.is_article("Before you continue", "We value privacy" + body,
                                          "Storm closes ports"))

    def test_controls_are_picked_by_their_line(self):
        controls = ['[0] link "Cart, 0" -> https://a.test/ at 1,2', "note",
                    '[12] button "Add to cart" at 3,4']
        self.assertEqual(tasks.Task.pick(controls, 'button "add'),
                         (12, 'button "Add to cart" at 3,4'))
        self.assertIsNone(tasks.Task.pick(controls, "textbox"))

    def test_a_release_is_found_by_its_folder(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.assertEqual(tasks.find(root), root)
            (root / "lib").mkdir()
            shell = root / "lib" / "lode-shell"
            shell.write_bytes(b"x")
            (root / "LODESTONE_REV").write_text("abc\n")
            self.assertEqual(tasks.find(root), shell)
            self.assertEqual(tasks.find(shell), shell)
            self.assertEqual(tasks.about(shell)["revision"], "abc")
            self.assertEqual(len(tasks.about(shell)["sha256"]), 64)


class ReviewTest(unittest.TestCase):
    def rows(self, passing=40, **changes):
        rows = []
        for i in range(1, 51):
            good = i <= passing
            rows.append(dict.fromkeys(tasks.FIELDS, "") | {
                "id": f"{i:03}", "task_result": "done" if good else "failed",
                "first_view": "readable", "usable": "yes" if good else "no",
                "reason": "" if good else "refused", "answer_p95_ms": "90", "longest_ms": "300",
                "renderer_ends": "0"})
        rows[0].update(changes)
        return rows

    def passes(self, *runs):
        return review.check(runs)[1]

    def test_two_good_runs_a_week_apart_pass(self):
        day = datetime.date(2027, 1, 1)
        first = (day, "abc", self.rows())
        self.assertTrue(self.passes(first, (day + datetime.timedelta(7), "abc", self.rows())))
        self.assertFalse(self.passes(first, (day + datetime.timedelta(6), "abc", self.rows())))
        self.assertFalse(self.passes(first, (day + datetime.timedelta(7), "abc", self.rows(39))))

    def test_a_usable_site_meets_the_rule(self):
        day = datetime.date(2027, 1, 1)
        for changes in [{"usable": ""}, {"task_result": "failed"}, {"first_view": "not readable"},
                        {"answer_p95_ms": "201"}, {"answer_p95_ms": ""}, {"longest_ms": "5001"},
                        {"renderer_ends": "2"}, {"usable": "no"}]:
            self.assertFalse(self.passes((day, "abc", self.rows(41, **changes))), changes)
        self.assertFalse(self.passes((day, "abc", self.rows()[:-1])))
        self.assertTrue(self.passes((day, "abc", self.rows(41, usable="no", reason="covered"))))

    def test_the_page_holds_what_a_site_wrote_as_data(self):
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder)
            row = self.rows()[0] | {"title": "</script><b>@DATE@", "url": "https://a.test/"}
            with open(out / "results.csv", "w", newline="") as f:
                writer = tasks.csv.DictWriter(f, fieldnames=tasks.FIELDS)
                writer.writeheader()
                writer.writerow(row)
            (out / "run.json").write_text(json.dumps({"revision": "<i>", "started": "2027-01-01"}))
            text = review.page(out, {"001": "Read it."}).read_text()
            self.assertEqual(text.count("</script>"), 2)
            data = text.split("id=data>")[1].split("</script>")[0]
            self.assertEqual(json.loads(data)["rows"][0]["title"], row["title"])
            self.assertIn("&lt;i&gt;", text)
            self.assertEqual(review.day(out), datetime.date(2027, 1, 1))


if __name__ == "__main__":
    unittest.main()
