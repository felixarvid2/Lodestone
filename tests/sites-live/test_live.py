"""Checks of the live-site list and the runner's log parsing (no network)."""
import unittest

import run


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


if __name__ == "__main__":
    unittest.main()
