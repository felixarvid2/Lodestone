"""Load the M6 live-site corpus over the network and record one CSV row per site.

Each site is loaded by `lode-shell` with its own scripts at 1280 x 800, scale 1: by default
in the sandboxed renderer (`--isolated`), or in one process with `--in-process`. The run saves
a PNG of the first view per site and a CSV of what can be measured without a person: whether
the load finished, the sandbox was active, the renderer restarted, scripts threw, resources
were blocked, and whether the view is blank. The task, the readability of the first view and
the final verdict (`usable`, `reason`) are left for the reviewer to fill in, as in
`tests/sites/m5-review.csv`.

This reaches live sites on the public internet, so CI never runs it. See README.md.
"""
import argparse
import csv
import datetime
import json
from pathlib import Path
import re
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
SITES = HERE / "sites.txt"
CATEGORIES = {"news": 10, "docs": 10, "shop": 8, "reference": 6, "search": 6, "login": 5,
              "gov": 5}
FIELDS = ["id", "category", "url", "status", "seconds", "sandbox", "restarts",
          "script_errors", "blocked", "title", "nonblank", "task", "task_result",
          "first_view", "usable", "reason"]
TIMEOUT = 90
IN_PROCESS_WAIT_MS = 5000


def parse(text):
    """The sites of a `sites.txt` text: a list of dicts with id, category, url and task."""
    sites = []
    for number, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        parts = [p.strip() for p in line.split("|")]
        if len(parts) != 4 or not all(parts):
            raise ValueError(f"line {number}: expected id | category | url | task")
        site_id, category, url, task = parts
        if not re.fullmatch(r"[0-9]{3}", site_id):
            raise ValueError(f"line {number}: bad id {site_id!r}")
        if category not in CATEGORIES:
            raise ValueError(f"line {number}: unknown category {category!r}")
        if not url.startswith("https://") or any(c.isspace() for c in url):
            raise ValueError(f"line {number}: not an https URL: {url!r}")
        sites.append({"id": site_id, "category": category, "url": url, "task": task})
    return sites


def check(sites):
    """Raises unless `sites` is the corpus the exit test fixes: 50 sites, unique ids and
    URLs, and the fixed number per category."""
    if len(sites) != sum(CATEGORIES.values()):
        raise ValueError(f"{len(sites)} sites, expected {sum(CATEGORIES.values())}")
    for key in ("id", "url"):
        values = [s[key] for s in sites]
        if len(set(values)) != len(values):
            raise ValueError(f"duplicate {key}")
    for category, count in CATEGORIES.items():
        got = sum(s["category"] == category for s in sites)
        if got != count:
            raise ValueError(f"{category}: {got} sites, expected {count}")


def summarize(log):
    """What the shell's stderr (`--events`) says about a load."""
    return {
        "sandbox": "seccomp active" in log,
        "restarts": log.count("restarting"),
        # `script error:` lines from the sandboxed renderer, `ScriptError` events in one process.
        "script_errors": log.count("script error:") + log.count("event: ScriptError"),
        "blocked": log.count("event: ResourceBlocked"),
        "finished": "event: LoadFinished" in log,
        "title": title(log),
    }


def title(log):
    """The page title the shell printed: a `title:` line (sandboxed renderer) or the last
    `TitleChanged` event (`--events` in one process)."""
    found = ""
    for line in log.splitlines():
        if line.startswith("title: "):
            found = line[len("title: "):].strip()
        elif m := re.match(r'event: TitleChanged \{ title: Some\((".*")\) \}$', line):
            try:
                found = json.loads(m.group(1))
            except ValueError:
                found = m.group(1).strip('"')
    return found


def nonblank(png):
    """Whether the PNG at `png` has more than one colour (None without Pillow)."""
    try:
        from PIL import Image
    except ImportError:
        return None
    with Image.open(png, formats=["PNG"]) as image:
        return any(lo != hi for lo, hi in image.convert("RGB").getextrema())


def command(shell, url, png, in_process):
    args = [str(shell)]
    if in_process:
        # One process renders as soon as the document is parsed; give pending loads and
        # scripts time to settle, as the sandboxed shell does on its own.
        args += ["--wait", str(IN_PROCESS_WAIT_MS)]
    else:
        args += ["--isolated", "--remote-frames"]
    return args + ["--allow-network", "--enable-javascript", "--system-fonts", "--events", "--width", "1280",
                   "--height", "800", "--png", str(png), url]


def load(shell, site, out, in_process):
    png = out / f"{site['id']}.png"
    log_path = out / f"{site['id']}.log"
    start = time.monotonic()
    try:
        result = subprocess.run(command(shell, site["url"], png, in_process),
                                capture_output=True, text=True, timeout=TIMEOUT)
        log, code = result.stderr, result.returncode
        status = "ok" if code == 0 else f"exit {code}"
    except subprocess.TimeoutExpired as e:
        log = e.stderr.decode(errors="replace") if isinstance(e.stderr, bytes) else (e.stderr or "")
        status = "timeout"
    seconds = round(time.monotonic() - start, 1)
    log_path.write_text(log)
    facts = summarize(log)
    if status == "ok" and not facts["finished"]:
        status = "unfinished"
    return {
        "id": site["id"], "category": site["category"], "url": site["url"],
        "status": status, "seconds": seconds,
        "sandbox": "n/a" if in_process else ("yes" if facts["sandbox"] else "no"),
        "restarts": facts["restarts"], "script_errors": facts["script_errors"],
        "blocked": facts["blocked"], "title": facts["title"],
        "nonblank": "" if not png.exists() else {True: "yes", False: "no", None: ""}[nonblank(png)],
        "task": site["task"], "task_result": "", "first_view": "", "usable": "", "reason": "",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("shell", type=Path, help="path to lode-shell")
    parser.add_argument("--in-process", action="store_true",
                        help="load in one process instead of the sandboxed renderer")
    parser.add_argument("--only", help="comma-separated site ids, e.g. 001,029")
    parser.add_argument("--output", type=Path, default=Path("site-results/live"))
    args = parser.parse_args()
    sites = parse(SITES.read_text())
    check(sites)
    if args.only:
        wanted = set(args.only.split(","))
        sites = [s for s in sites if s["id"] in wanted]
    day = datetime.date.today().isoformat()
    out = args.output / (day + ("-in-process" if args.in_process else ""))
    out.mkdir(parents=True, exist_ok=True)
    rows = []
    for site in sites:
        row = load(args.shell, site, out, args.in_process)
        rows.append(row)
        print(row["id"], row["status"], row["seconds"], "s", "blocked", row["blocked"],
              "errors", row["script_errors"], row["title"][:60], flush=True)
    with open(out / "results.csv", "w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=FIELDS)
        writer.writeheader()
        writer.writerows(rows)
    loaded = sum(r["status"] == "ok" and r["nonblank"] != "no" for r in rows)
    print(f"{loaded} of {len(rows)} loaded with a nonblank first view; review in {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
