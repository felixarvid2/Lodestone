"""Network-free checks for the optional M6 comparison."""
import csv
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import performance as perf


class Measurements(unittest.TestCase):
    def shell(self, ms=1200, code=200, pending=False, rss=100):
        return perf.shell_report({"renderer_kib": rss, "tree_kib": 300, "samples": 1},
                                 json.dumps({"http_status": code, "pending": pending,
                                             "first_contentful_paint_us": ms}))

    def test_incomplete_measurements_are_not_fast_successes(self):
        self.assertEqual(self.shell()["fcp_ms"], 1.2)
        for kwargs in ({"ms": None}, {"ms": True}, {"ms": 0}, {"ms": -1},
                       {"code": 403}, {"code": None}, {"pending": True}, {"rss": 0}):
            self.assertNotEqual(self.shell(**kwargs)["status"], "ok", kwargs)
        for bad in (float("inf"), float("nan"), True, -1, 0, "0.1", None):
            self.assertFalse(perf.valid_time(bad))
        with self.assertRaises(ValueError):
            perf.shell_report({}, 'console: {"first_contentful_paint_us":123}')

    def test_reap_waits_for_adopted_children(self):
        with patch.object(perf.os, "waitpid", side_effect=[(0, 0), (12, 0), (20, 0),
                                                          ChildProcessError()]) as wait:
            perf.reap()
        self.assertEqual(wait.call_count, 4)

    def test_failed_pairs_remain_in_csv_and_out_of_both_medians(self):
        cases = [self.shell(ms=6000), self.shell(ms=3000), self.shell(ms=2000),
                 self.shell(ms=1000), self.shell(ms=500000), {"status": "timeout"}]
        with tempfile.TemporaryDirectory() as out, patch.object(perf, "trial", side_effect=cases), \
                patch.object(perf, "reap") as reap:
            sites = [{"id": i, "url": "https://example.test/"} for i in ("001", "002", "003")]
            report = perf.compare(sites, dict.fromkeys(perf.ENGINES), Path(out), False)
            with (Path(out) / "pairs.csv").open(newline="") as stream:
                rows = list(csv.DictReader(stream))
        self.assertEqual(reap.call_count, 6)
        self.assertEqual(report["sites"], 3)
        self.assertEqual(report["paired"], 2)
        self.assertEqual([r["first"] for r in rows], ["lodestone", "chromium", "lodestone"])
        self.assertEqual(rows[2]["chromium_status"], "timeout")
        self.assertEqual(report["fcp_ms"], {"lodestone_median": 3.5, "chromium_median": 2.5,
                                         "median_ratio": 1.4, "median_paired_ratio": 1.25})
        self.assertEqual(perf.summary(rows[:0]), {"sites": 0, "paired": 0})
