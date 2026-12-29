"""Do the tasks of the M6 live-site corpus and record one CSV row per site.

`lode-shell --mcp` runs the browser with its window, its sandbox and the site's own scripts, and
this script uses it as a person would: it reads what is visible, clicks, types and scrolls. The
steps of each site are in `tasks.txt`. A row says whether every step had its result, how fast
the page answered, the longest wait for an answer and whether a renderer ended. Whether the first
view is readable, and with it the verdict, is left for a person who looks at the pictures.

This reaches live sites on the public internet, so CI never runs it. See README.md.
"""
import argparse
import base64
import csv
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import threading
import time

import review
from run import SITES, check, parse

HERE = Path(__file__).resolve().parent
TASKS = HERE / "tasks.txt"
FIELDS = ["id", "category", "url", "task_result", "failed_step", "seconds", "answer_p95_ms",
          "longest_ms", "renderer_ends", "address", "title", "first_view", "usable", "reason"]
# How long a step waits for what it names, and the longest one answer may take.
PATIENCE = 30
# What a person takes to find a control that has come: a page is often drawn before its scripts
# listen, and a press at that moment is lost in every browser.
FIND = 1
# How long a question about cookies may take to come.
MAYBE = 6
ANSWER = 60
# Steps and whether each takes an argument.
STEPS = {"open": True, "click": True, "maybe": True, "also": True, "type": True, "key": True, "scroll": True,
         "text": True, "control": True, "address": True, "title": True, "moved": False,
         "follow": True, "named": False, "article": False}


def parse_tasks(text, sites):
    """The steps by site id: `id: step argument` lines, in order."""
    known = {s["id"] for s in sites}
    tasks = {}
    for number, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        m = re.fullmatch(r"([0-9]{3}): ([a-z]+)(?: (.+))?", line)
        if not m or m[2] not in STEPS or (m[3] is not None) != STEPS[m[2]]:
            raise ValueError(f"line {number}: expected id: step argument")
        if m[1] not in known:
            raise ValueError(f"line {number}: no site {m[1]}")
        step = (m[2], m[3])
        if m[2] == "also":
            if not any(name == "maybe" for name, _ in tasks.get(m[1], [])):
                raise ValueError(f"line {number}: also without a maybe before it")
            m = re.fullmatch(r"([0-9]{3}): ([a-z]+)(?: (.+))?", f"{m[1]}: {m[3]}")
            if not m or m[2] in ("also", "maybe") or m[2] not in STEPS \
                    or (m[3] is not None) != STEPS[m[2]]:
                raise ValueError(f"line {number}: expected also STEP")
        if m[2] == "type":
            pattern, sep, _ = m[3].partition(" <- ")
            if not sep:
                raise ValueError(f"line {number}: expected type FIELD <- TEXT")
        elif m[2] == "scroll":
            pattern = "."
            float(m[3])
        else:
            pattern = m[3] or "."
        try:
            re.compile(pattern)
        except re.error as e:
            raise ValueError(f"line {number}: {e}") from None
        tasks.setdefault(m[1], []).append(step)
    missing = known - tasks.keys()
    if missing:
        raise ValueError(f"no task for {', '.join(sorted(missing))}")
    return tasks


def ends(log):
    """How many processes of tabs and frames ended before their page did, by the shell's log."""
    return len(re.findall(r"^(?:Tab|Frame) stopped:", log, re.M))


def percentile(values, share):
    """The smallest of `values` that at least `share` of them do not exceed."""
    values = sorted(values)
    return values[max(0, -(-len(values) * share // 100) - 1)] if values else None


def words(text):
    return re.findall(r"\w{3,}", text.lower())


def says(text, name):
    """Whether `text` has most of the words of `name`: sites shorten and dress them up."""
    wanted = set(words(name))
    return bool(wanted) and len(wanted & set(words(text))) >= 0.6 * len(wanted)


def is_article(title, text, link):
    """Whether the page shows a headline, and more text than that. The title alone is no sign: it
    can come before the article does. A front page often words its
    link in another way than the article does, and then the page's own title is its headline."""
    top = text[:3000]
    return len(words(text)) > 80 and (says(top, link) or says(top, title))


class Failed(Exception):
    pass


class Browser:
    """One `lode-shell --mcp` with a profile of its own that ends with it."""

    def __init__(self, shell, log):
        command = [str(shell), "--mcp", "--allow-network", "--enable-javascript",
                   "--remote-frames", "--system-fonts", "--width", "1280", "--height",
                   "800"]
        env = dict(os.environ)
        self.display = None
        if not (env.get("DISPLAY") or env.get("WAYLAND_DISPLAY")):
            if not shutil.which("Xvfb"):
                raise SystemExit("a window needs a display, or Xvfb")
            read, write = os.pipe()
            self.display = subprocess.Popen(
                ["Xvfb", "-displayfd", str(write), "-screen", "0", "1400x1000x24", "-nolisten",
                 "tcp"], pass_fds=[write], stderr=subprocess.DEVNULL)
            os.close(write)
            with os.fdopen(read) as number:
                env["DISPLAY"] = ":" + number.readline().strip()
            command.append("--cpu")
        self.log = open(log, "w")
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=self.log, text=True, env=env)
        self.number = 0
        self.times = []
        self.longest = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                "clientInfo": {"name": "sites-live", "version": "1"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        try:
            self.process.stdin.write(json.dumps(message) + "\n")
            self.process.stdin.flush()
        except OSError:
            raise Failed("the browser ended") from None

    def ask(self, method, params):
        self.number += 1
        self.send({"jsonrpc": "2.0", "id": self.number, "method": method, "params": params})
        timer = threading.Timer(ANSWER, self.process.kill)
        timer.start()
        line = self.process.stdout.readline()
        timer.cancel()
        if not line:
            raise Failed("the browser ended or did not answer")
        answer = json.loads(line)
        if "result" not in answer:
            raise Failed(str(answer.get("error"))[:200])
        return answer["result"]

    def call(self, tool, **arguments):
        result = self.ask("tools/call", {"name": tool, "arguments": arguments})
        content = result["content"]
        if result.get("isError"):
            raise Failed(content[0].get("text", tool)[:200])
        return content

    def read(self, whole=False):
        """Where the browser is, the text and the controls. The page's own thread answers this,
        so the time it takes is at least that of an answer to a key or a press."""
        start = time.monotonic()
        parts = [c.get("text", "") for c in self.call("read_page", whole=whole)] + ["", ""]
        ms = (time.monotonic() - start) * 1000
        if not whole:
            self.times.append(ms)
        self.longest = max(self.longest, ms)
        m = re.match(r"Tab .*\nTitle: (.*)\nAddress: (.*)", parts[0])
        return (m[2] if m else ""), (m[1] if m else ""), parts[1], parts[2].splitlines()

    def picture(self, path):
        for c in self.call("screenshot"):
            if c.get("type") == "image":
                path.write_bytes(base64.b64decode(c["data"]))

    def close(self):
        try:
            self.process.stdin.close()
            self.process.wait(20)
        except (OSError, subprocess.TimeoutExpired):
            self.process.kill()
            self.process.wait()
        self.log.close()
        if self.display:
            self.display.terminate()
            self.display.wait()


class Task:
    """The steps of one site. What they name are regular expressions, without regard to case:
    for controls over their line in `read_page` (`[7] link "Name" ...`)."""

    def __init__(self, browser, patience=PATIENCE, find=FIND):
        self.browser = browser
        self.find = find
        self.patience = patience
        self.before = None
        self.name = ""
        self.found = False

    def until(self, look, what):
        """What `look` finds in the part in view, or else in the whole page."""
        end = time.monotonic() + self.patience
        while True:
            for whole in (False, True):
                found = look(*self.browser.read(whole))
                if found:
                    return found
            if time.monotonic() > end:
                raise Failed(what)
            self.browser.call("wait", seconds=0.5)

    @staticmethod
    def pick(controls, pattern):
        for line in controls:
            m = re.match(r"\s*\[(\d+)\]\s*(.*)", line)
            if m and re.search(pattern, m[2], re.I):
                return int(m[1]), m[2]
        return None

    def press(self, pattern):
        """Presses the first control that fits. A page that redraws can take it away between
        the reading and the press, and then it is looked up again."""
        self.until(lambda a, t, x, c: self.pick(c, pattern), f"no control {pattern}")
        self.browser.call("wait", seconds=self.find)
        for last in (False, False, True):
            # A number holds until the page is read again.
            self.before, (number, line) = self.until(
                lambda a, t, x, c: (found := self.pick(c, pattern)) and (a, found),
                f"no control {pattern}")
            try:
                self.browser.call("click", control=number)
                return line
            except Failed:
                if last or self.browser.process.poll() is not None:
                    raise

    def step(self, name, argument):
        browser = self.browser
        if name == "open":
            browser.call("open_url", url=argument)
        elif name == "click":
            self.press(argument)
        elif name == "maybe":
            # A question about cookies that not every visitor gets.
            self.found = False
            end = time.monotonic() + MAYBE
            while time.monotonic() < end:
                found = self.pick(browser.read(True)[3], argument)
                if found:
                    browser.call("click", control=found[0])
                    self.found = True
                    break
                browser.call("wait", seconds=0.5)
        elif name == "also":
            if self.found:
                also, _, argument = argument.partition(" ")
                self.step(also, argument)
        elif name == "follow":
            line = self.press(argument)
            quoted = re.search(r'"(.*?)"', line)
            self.name = quoted[1] if quoted else line
        elif name == "type":
            field, _, text = argument.partition(" <- ")
            if ' = "' in self.press(field):
                browser.call("press_key", key="Control+a")
            browser.call("type", text=text)
        elif name == "key":
            self.before = browser.read()[0]
            browser.call("press_key", key=argument)
        elif name == "scroll":
            browser.call("scroll", down=float(argument))
        elif name == "moved":
            self.until(lambda a, t, x, c: a != self.before, f"still at {self.before}")
        elif name == "named":
            self.until(lambda a, t, x, c: says(t + " " + x[:3000], self.name),
                       f"no {name} {self.name[:80]!r}")
        elif name == "article":
            self.until(lambda a, t, x, c: is_article(t, x, self.name),
                       f"no {name} {self.name[:80]!r}")
        else:
            part = {"address": 0, "title": 1, "text": 2, "control": 3}[name]

            def look(*page):
                if name == "control":
                    return self.pick(page[3], argument)
                return re.search(argument, page[part], re.I)
            self.until(look, f"no {name} {argument}")


def run(shell, site, steps, out):
    row = dict.fromkeys(FIELDS, "") | {k: site[k] for k in ("id", "category", "url")}
    start = time.monotonic()
    log = out / f"{site['id']}.log"
    browser = Browser(shell, log)
    try:
        browser.call("open_url", url=site["url"])
        browser.call("wait", seconds=2)
        browser.picture(out / f"{site['id']}-first.png")
        task = Task(browser)
        for number, (name, argument) in enumerate(steps, 1):
            try:
                task.step(name, argument)
            except Failed as e:
                row["failed_step"] = f"{number} {name}: {e}"
                break
        row["task_result"] = "failed" if row["failed_step"] else "done"
        row["address"], row["title"], text, controls = browser.read(True)
        (out / f"{site['id']}-last.txt").write_text("\n".join([row["address"], text, *controls]))
        browser.picture(out / f"{site['id']}-last.png")
    except Failed as e:
        row["task_result"] = "failed"
        row["failed_step"] = row["failed_step"] or str(e)
    finally:
        browser.close()
    row["seconds"] = round(time.monotonic() - start, 1)
    p95 = percentile(browser.times, 95)
    row["answer_p95_ms"] = "" if p95 is None else round(p95)
    row["longest_ms"] = round(browser.longest)
    row["renderer_ends"] = ends(log.read_text(errors="replace"))
    return row


def find(path):
    """The `lode-shell` at `path`, or in the unpacked Ferrite Lodestone release there."""
    inside = path / "lib" / "lode-shell"
    return inside if path.is_dir() and inside.exists() else path


def about(shell):
    """The build and the machine, for the record of a counted run."""
    revision = None
    # A release says which commit it is of; a build of one's own does not.
    note = shell.resolve().parent.parent / "LODESTONE_REV"
    if note.exists():
        revision = note.read_text().strip()
    processor = ""
    try:
        m = re.search(r"^model name\s*: (.*)", Path("/proc/cpuinfo").read_text(), re.M)
        processor = m[1] if m else ""
    except OSError:
        pass
    return {"started": datetime.datetime.now().isoformat(timespec="seconds"),
            "revision": revision, "sha256": hashlib.sha256(shell.read_bytes()).hexdigest(),
            "system": platform.platform(), "processor": processor, "cores": os.cpu_count(),
            "window": "display" if os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY")
            else "Xvfb"}


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("shell", type=Path, help="path to lode-shell, or to an unpacked release")
    parser.add_argument("--only", help="comma-separated site ids, e.g. 011,029")
    parser.add_argument("--output", type=Path, default=Path("site-results/live-tasks"))
    args = parser.parse_args()
    shell = find(args.shell)
    if not os.access(shell, os.X_OK) or shell.is_dir():
        parser.error(f"no lode-shell at {args.shell}")
    sites = parse(SITES.read_text())
    check(sites)
    asks = {s["id"]: s["task"] for s in sites}
    tasks = parse_tasks(TASKS.read_text(), sites)
    if args.only:
        wanted = set(args.only.split(","))
        sites = [s for s in sites if s["id"] in wanted]
    out = args.output / datetime.date.today().isoformat()
    out.mkdir(parents=True, exist_ok=True)
    (out / "run.json").write_text(json.dumps(about(shell), indent=1) + "\n")
    rows = []
    for site in sites:
        rows.append(row := run(shell, site, tasks[site["id"]], out))
        print(row["id"], row["task_result"], row["seconds"], "s, p95", row["answer_p95_ms"],
              "ms, longest", row["longest_ms"], "ms", row["failed_step"], flush=True)
        with open(out / "results.csv", "w", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=FIELDS)
            writer.writeheader()
            writer.writerows(rows)
    done = sum(r["task_result"] == "done" for r in rows)
    print(f"{done} of {len(rows)} tasks done; open {review.page(out, asks)} to review them")
    return 0


if __name__ == "__main__":
    sys.exit(main())
