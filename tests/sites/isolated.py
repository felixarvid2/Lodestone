"""Linux M5 checks through the shell broker and a real sandbox, loopback only."""
import argparse
from contextlib import contextmanager
import json
import os
import re
from pathlib import Path
import subprocess
from urllib.parse import urlsplit
from zipfile import ZipFile

import interactions
import workflows
from replay import HERE, driver, serve
from run import BASE, MARGIN, MIN_SCORE, inventory, pixels, similarity


def snapshot(shell, url, dest, *options):
    result = subprocess.run([shell, "--isolated", "--allow-network", "--remote-frames",
                             "--enable-javascript", "--events", "--width", "800",
                             "--height", "600", *options, "--png", dest, url],
                            capture_output=True, timeout=60, text=True)
    log = result.stderr
    if (result.returncode or "seccomp active" not in log or "restarting" in log
            or "script error:" in log):
        raise RuntimeError(f"{url}: {log}")
    return pixels(dest.read_bytes())


def capture(shell, out):
    # No instrumentation in either screenshot pass.
    reading = out / "reading"
    reading.mkdir(parents=True, exist_ok=True)
    finds = out / "find"
    finds.mkdir(exist_ok=True)
    scores = {}
    changed = []
    baseline = json.loads(BASE.read_text())["pages"]
    with serve() as origin, ZipFile(HERE / "reference.zip") as refs:
        expected = json.loads(refs.read("expected.json"))["pages"]
        for key in inventory(100):
            url = f"{origin}/{key}.html"
            image = snapshot(shell, url, out / (key + ".png"))
            refit = snapshot(shell, url, reading / (key + ".png"), "--readable")
            if image.tobytes() != refit.tobytes():
                changed.append(key)
                print("Reading reflow", key, flush=True)
                # Compare the result with an independent, manually scaled
                # render. The ordinary Chromium comparison below still runs.
                scale = {"033": "1.1", "046": "1.5"}.get(key)
                if scale:
                    manual = snapshot(shell, url, out / (key + "-manual.png"), "--scale", scale)
                    if refit.tobytes() != manual.tobytes():
                        raise RuntimeError(f"{key}: reading and manual reflow differ")
            # Select an actual match rather than trusting a message in
            # the console. Out-of-range selection fails the process.
            term = max(re.findall(r"\w+", expected[key]["heading"]), key=len)
            snapshot(shell, url, finds / (key + ".png"), "--find", term,
                     "--find-ignore-accents", "--find-index", "1")
            score = similarity(pixels(refs.read(key + ".png")), image)
            if not any(lo != hi for lo, hi in image.getextrema()):
                raise RuntimeError(f"{key}: blank viewport")
            scores[key] = score
            print(key, score, flush=True)
    (out / "scores.json").write_text(json.dumps(scores, indent=2) + "\n")
    bad = [k for k, v in scores.items() if v < max(MIN_SCORE, baseline[k]["score"] - MARGIN)]
    print("Found a heading word on", len(scores), "pages", flush=True)
    if changed != ["033", "046"]:
        raise SystemExit(f"review changed reading reflows: {changed}")
    if bad:
        raise SystemExit(f"isolated screenshot regressions: {bad}")


class Catalog(workflows.Browser):
    """Collect just the test suite's JS expressions, never page results."""
    def __init__(self, client, origin):
        super().__init__(client, origin)
        self.queries = []

    def evaluate(self, expression):
        if expression not in self.queries:
            self.queries.append(expression)
        return super().evaluate(expression)

    def script(self):
        # The same closed set of probes is served to every fixture. No eval,
        # remote debugging, arbitrary renderer commands or CSP changes.
        if len(self.queries) > 256 or any("</script" in q.lower() for q in self.queries):
            raise ValueError("invalid test probe")
        probes = ",\n".join(f"() => ({q})" for q in self.queries)
        return ("""<script>(() => {
            const probes = [""" + probes + """];
            addEventListener("keydown", e => {
                const probe = probes[e.key.charCodeAt(0) - 0xe000];
                if (!probe) return;
                e.preventDefault();
                e.stopImmediatePropagation();
                console.log("M5_RESULT " + JSON.stringify([probe()]));
            }, true);
        })()</script>""").encode()


class Sandbox(workflows.Browser):
    def __init__(self, proc, origin, queries):
        super().__init__(self, origin)
        self.proc = proc
        self.queries = queries
        self.exchange()

    def exchange(self, command=None):
        if command:
            print(command, file=self.proc.stdin, flush=True)
        lines = []
        for line in self.proc.stdout:
            if line.strip() == "M5 READY":
                if any("restarting" in s or "script error:" in s for s in lines):
                    raise RuntimeError(str(lines))
                return lines
            lines.append(line.strip())
        raise RuntimeError(f"broker stopped: {lines[-12:]}")

    def goto(self, url):
        path = urlsplit(url).path
        if url != self.origin + path or not re.fullmatch(r"/(search|[0-9]{3})\.html", path):
            raise ValueError(url)
        lines = self.exchange("open " + path[1:-5])
        if not any("seccomp active" in line for line in lines):
            raise RuntimeError("no sandbox")

    def evaluate(self, expression):
        if expression not in self.queries:
            raise RuntimeError(f"unregistered probe: {expression}")
        key = chr(0xe000 + self.queries.index(expression))
        lines = self.exchange("key " + key)
        results = [s.split("M5_RESULT ", 1)[1] for s in lines
                   if s.startswith("console.") and "M5_RESULT " in s]
        if len(results) != 1:
            raise RuntimeError(f"missing or ambiguous probe: {lines}")
        return json.loads(results[0])[0]

    def call(self, cmd, data):
        if cmd in ("/lode/tab", "/lode/enter"):
            self.exchange("key " + cmd[6:].title())
        elif cmd == "/lode/wheel":
            self.exchange(f"wheel {data['delta']}")
        elif cmd == "/lode/text":
            self.exchange("text " + data["text"])
        elif cmd in ("/lode/click", "/lode/drag"):
            p = f"{data['x']} {data['y']}"
            self.exchange("move " + p)
            self.exchange("down " + p)
            if cmd == "/lode/drag":
                p = f"{data['toX']} {data['toY']}"
                self.exchange("move " + p)
            self.exchange("up " + p)
            if cmd == "/lode/drag":
                # Ctrl+C reports View::selected_text via a host event. The
                # headless broker never accesses the system clipboard.
                copies = [m[1] for line in self.exchange("copy")
                          if (m := re.fullmatch(r'event: CopyRequested \{ text: (".*") \}', line))]
                if len(copies) != 1:
                    raise RuntimeError("expected one copy request")
                return json.loads(copies[0])
        else:
            raise ValueError(cmd)


@contextmanager
def broker(binary, origin, queries):
    env = dict(os.environ, LODE_CORPUS_PORT=str(urlsplit(origin).port))
    with subprocess.Popen([binary, "--ignored", "--exact", "corpus_input", "--nocapture"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, env=env) as proc:
        try:
            yield Sandbox(proc, origin, queries)
            proc.stdin.close()
            if proc.wait(timeout=15):
                raise RuntimeError("broker test failed")
        finally:
            proc.terminate()


def check_caret(binary):
    # No probes, DOM queries or platform clipboard. Check both document
    # edges and make sure a plain arrow collapses the selected range.
    with serve() as origin, broker(binary, origin, []) as browser:
        for key in inventory(100):
            browser.goto(f"{origin}/{key}.html")
            browser.exchange("caret")
            for edge, arrow in (("Home", "ArrowRight"), ("End", "ArrowLeft")):
                browser.exchange("ctrl " + edge)
                browser.exchange("shift " + arrow)
                copies = [s for s in browser.exchange("copy")
                          if s.startswith("event: CopyRequested ")]
                if len(copies) != 1 or not re.fullmatch(r'event: CopyRequested \{ text: ".+" \}', copies[0]):
                    raise RuntimeError(f"{key} {edge}: expected one nonempty copy request")
                browser.exchange("key " + arrow)
                if any(s.startswith("event: CopyRequested ") for s in browser.exchange("copy")):
                    raise RuntimeError(f"{key} {edge}: selection did not collapse")
            browser.exchange("caret")
    print("Keyboard selection passed at both edges of 100 sandboxed pages", flush=True)


def exercise(binary, webdriver, out):
    check_caret(binary)
    with serve(workflows=True) as origin, driver(webdriver, origin) as client:
        catalog = Catalog(client, origin)
        workflows.run(catalog)
        interactions.run(catalog, out / "reference-input.json", None)
    with serve(workflows=True, instrument=catalog.script()) as origin:
        with broker(binary, origin, catalog.queries) as browser:
            workflows.run(browser)
            interactions.run(browser, out / "input.json", None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--shell", type=Path)
    parser.add_argument("--test-binary", type=Path)
    parser.add_argument("--webdriver", type=Path)
    parser.add_argument("--output", type=Path, default=Path("site-results/isolated"))
    args = parser.parse_args()
    if bool(args.test_binary) != bool(args.webdriver) or not (args.shell or args.webdriver):
        parser.error("provide --shell and/or both --test-binary and --webdriver")
    if args.shell:
        capture(args.shell, args.output)
    if args.test_binary and args.webdriver:
        exercise(args.test_binary, args.webdriver, args.output)
