"""Offline checks for the replay inputs, comparison metric and regression policy."""
from collections import Counter
import hashlib
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import Mock, call
from zipfile import ZipFile

from PIL import Image

from interactions import completed
from run import BASE, HERE, inventory, measure, pixels, regressions, sha, similarity


class Markup(HTMLParser):
    def __init__(self):
        super().__init__()
        self.scripts = []
        self.handlers = []
        self.in_script = False

    def handle_starttag(self, name, attrs):
        if name in ("iframe", "embed", "base", "object"):
            raise ValueError(f"unexpected {name}")
        if name == "script":
            if attrs:
                raise ValueError("unexpected script attributes")
            self.scripts.append("")
            self.in_script = True
        for key, value in attrs:
            if key.startswith("on"):
                self.handlers.append((key, value))
            if key == "src" and not re.fullmatch(r"/[0-9a-f]{64}\.(svg|jpg)", value):
                raise ValueError(f"unexpected source {value}")

    def handle_data(self, data):
        if self.in_script:
            self.scripts[-1] += data

    def handle_endtag(self, name):
        if name == "script":
            self.in_script = False


class Sites(unittest.TestCase):
    def test_local_task_gate(self):
        for action in ("activate", "unknown", None):
            self.assertFalse(completed(dict(path="/001.html", keyboard=True, action=action)))
        for path, action, field, value in [
            ("/036.html", "select", "label", "Cover your page."),
            ("/038.html", "read", "section", "1,015 random tabular information text"),
            ("/054.html", "navigate", "to", "/060.html"),
            ("/094.html", "chapter", "to", "/094.html#getting-started"),
        ]:
            row = dict(path=path, keyboard=True, action=action)
            self.assertFalse(completed(row))
            row[field] = value
            self.assertTrue(completed(row))
            self.assertFalse(completed(dict(row, keyboard=False)))
            self.assertFalse(completed(dict(row, action="activate")))
            self.assertFalse(completed(dict(row, error="wrong result")))
            row[field] = value[:-1]
            self.assertFalse(completed(row))

    def test_inventory(self):
        baseline = json.loads(BASE.read_text())
        urls = inventory(100)
        self.assertEqual({k: p["url"] for k, p in baseline["pages"].items()}, urls)
        for name in ("selection.txt", "pages.zip", "probe.js", "reference.zip"):
            self.assertEqual(baseline["inputs"][name], sha(name))
        with ZipFile(HERE / "pages.zip") as archive:
            names = archive.namelist()
            self.assertEqual(names, sorted(set(names)))
            self.assertEqual({n for n in names if n.endswith(".html")},
                             {k + ".html" for k in urls})
            self.assertLessEqual(sum(i.file_size for i in archive.infolist()), 32 << 20)
            scripts = []
            for n in names:
                self.assertRegex(n, r"^(?:\d{3}\.html|[a-f0-9]{64}\.(?:jpg|svg|css))$")
                if n.endswith((".html", ".svg")):
                    page = Markup()
                    page.feed(archive.read(n).decode())
                    page.close()
                    self.assertEqual(page.handlers, [("onclick", "toggle_search()")] * len(page.scripts))
                    scripts.extend(hashlib.sha256(s.encode()).hexdigest() for s in page.scripts)
            self.assertEqual(Counter(scripts), {
                "b617625f204fa90ef57e024533d03b10682ccc6f2bacb6f38e46e6150add6242": 8})
        with ZipFile(HERE / "reference.zip") as archive:
            self.assertEqual(set(archive.namelist()), {"expected.json"} | {k + ".png" for k in urls})
            meta = json.loads(archive.read("expected.json"))
            self.assertEqual(meta["pages"].keys(), urls.keys())
            for key, entry in meta["pages"].items():
                self.assertTrue(entry["title"] and entry["heading"])
                self.assertTrue(any(lo < hi for lo, hi in pixels(archive.read(key + ".png")).getextrema()))
                if "target" in entry:
                    self.assertIn(entry["target"], {f"/{n}.html" for n in urls if n != key})

    def test_metric(self):
        white = Image.new("RGB", (800, 600), "white")
        black = Image.new("RGB", white.size)
        half = white.copy()
        half.paste(black, (400, 0))
        self.assertEqual(similarity(half, half), 100)
        self.assertAlmostEqual(similarity(white, half), 50, delta=.1)
        self.assertLess(similarity(white, black), 1)
        self.assertEqual(similarity(half, white), similarity(white, half))

    def test_navigation_has_its_own_document(self):
        # The SQLite handler schedules focus after the probe has returned.
        # Enter must never be sent into that page's timer queue.
        client = Mock()
        origin = "http://127.0.0.1:8080"
        with ZipFile(HERE / "reference.zip") as refs:
            expected = json.loads(refs.read("expected.json"))["pages"]["012"]
            png = refs.read("012.png")
        client.screenshot.return_value = png
        client.evaluate.side_effect = [expected, 240]
        client.follow.return_value = True
        with tempfile.TemporaryDirectory() as out:
            row = measure(client, origin, "012", pixels(png), expected, "probe", Path(out))
        self.assertTrue(row["usable"])
        target = expected["target"]
        self.assertEqual(client.method_calls[-2:], [
            call.goto(origin + "/012.html"), call.follow(target, origin + target)])

    def test_gate_is_per_page(self):
        page = dict(url="https://example.org", score=90, checks=["title"], failed=[], usable=True)

        def report(first, second):
            return dict(inputs={}, pages={"001": first, "002": second})

        old = report(page, page)
        gain = dict(page, score=100)
        self.assertFalse(regressions(old, report(dict(page, score=88), gain)))
        for change in (dict(score=87), dict(failed=["title"]), dict(usable=False),
                       dict(checks=[]), dict(url="https://example.net")):
            self.assertTrue(regressions(old, report(dict(page, **change), gain)))
        self.assertTrue(regressions(old, dict(old, pages={})))
        self.assertTrue(regressions(old, dict(old, inputs={"probe.js": "changed"})))
