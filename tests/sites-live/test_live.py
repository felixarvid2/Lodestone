"""Checks of the live-site list and the runner's log parsing (no network)."""
import unittest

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
            self.assertIn(list_[-1][0], {"text", "control", "article", "named", "moved"}, site)

    def test_steps_keep_their_order(self):
        text = "# note\n\n002: moved\n001: type box <- a <- b\n001: key Enter\n"
        self.assertEqual(tasks.parse_tasks(text, self.sites),
                         {"001": [("type", "box <- a <- b"), ("key", "Enter")],
                          "002": [("moved", None)]})

    def test_malformed_steps_are_refused(self):
        for line in ["001 click x", "1: click x", "001: press x", "001: click", "001: moved x",
                     "001: type x", "001: click (", "001: scroll far", "009: moved"]:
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

    def test_controls_are_picked_by_their_line(self):
        controls = ['[0] link "Cart, 0" -> https://a.test/ at 1,2', "note",
                    '[12] button "Add to cart" at 3,4']
        self.assertEqual(tasks.Task.pick(controls, 'button "add'),
                         (12, 'button "Add to cart" at 3,4'))
        self.assertIsNone(tasks.Task.pick(controls, "textbox"))


if __name__ == "__main__":
    unittest.main()
