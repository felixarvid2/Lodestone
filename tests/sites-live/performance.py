"""Measure paired navigation and renderer RSS on Linux for M6 gate 5.

Use --archive for the local M5 pages. Without it this visits the public M6
corpus, in a fresh sandboxed browser for each site. See README.md for limits.
"""
import argparse
from contextlib import contextmanager, nullcontext
import csv
import datetime
import json
import math
import os
from pathlib import Path
import platform
import shutil
import signal
from statistics import median
import subprocess
import sys
import threading
import time

import run

INTERVAL = 0.01
ENGINES = ("lodestone", "chromium")
FIELDS = ("status", "http_status", "fcp_ms", "renderer_kib", "tree_kib", "samples")


def snapshot(root):
    """Simultaneous sum across renderers, including out-of-process frames."""
    import psutil
    tree = renderers = 0
    for process in [root, *root.children(recursive=True)]:
        try:
            with process.oneshot():
                args = process.cmdline()
                rss = process.memory_info().rss
        except psutil.NoSuchProcess:
            continue
        tree += rss
        if "--renderer-process" in args or "--type=renderer" in args:
            renderers += rss
    return renderers // 1024, tree // 1024


@contextmanager
def sampling(pid):
    import psutil
    root = psutil.Process(pid)
    data = {"renderer_kib": 0, "tree_kib": 0, "samples": 0}
    stop = threading.Event()

    def sample():
        try:
            while not stop.is_set():
                rss, tree = snapshot(root)
                data["renderer_kib"] = max(data["renderer_kib"], rss)
                data["tree_kib"] = max(data["tree_kib"], tree)
                data["samples"] += int(rss > 0)
                stop.wait(INTERVAL)
        except psutil.NoSuchProcess:
            return
        except (psutil.Error, OSError):
            data["status"] = "rss unavailable"

    thread = threading.Thread(target=sample, daemon=True)
    thread.start()
    try:
        yield data
    finally:
        stop.set()
        thread.join()


def valid_time(value):
    return type(value) in (float, int) and 0 < value <= run.TIMEOUT * 1000 and math.isfinite(value)


def measurement(data, code, ms):
    if type(code) is not int or not 200 <= code < 300:
        status = "http error"
    elif not valid_time(ms):
        status = "no contentful paint"
    elif not data.get("renderer_kib"):
        status = "no renderer sample"
    else:
        status = "ok"
    return dict(data, status=data.get("status", status), http_status=code,
                fcp_ms=round(ms, 3) if valid_time(ms) else None)


def shell_report(data, stdout):
    # Console messages, page titles and exceptions only go to stderr.
    report = json.loads(stdout)
    if report["pending"]:
        data["status"] = "unfinished"
    us = report["first_contentful_paint_us"]
    return measurement(data, report["http_status"], us / 1000 if type(us) is int else None)


def lodestone(binary, url, png):
    cmd = [str(binary), "--isolated", "--remote-frames", "--enable-javascript",
           "--allow-network", "--system-fonts", "--measure-paint", "--width", "1280", "--height", "800",
           "--png", str(png), url]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as proc:
        try:
            with sampling(proc.pid) as data:
                stdout, _ = proc.communicate()
        finally:
            if proc.poll() is None:
                proc.kill()
        if proc.returncode:
            return dict(data, status=f"exit {proc.returncode}")
        return shell_report(data, stdout)


def chromium(binary, url, png):
    from playwright.sync_api import sync_playwright
    with sync_playwright() as api:
        browser = api.chromium.launch(executable_path=str(binary), chromium_sandbox=True)
        try:
            info = browser.new_browser_cdp_session().send("SystemInfo.getProcessInfo")
            pid = next(p["id"] for p in info["processInfo"] if p["type"] == "browser")
            page = browser.new_page(viewport={"width": 1280, "height": 800}, device_scale_factor=1)
            with sampling(pid) as data:
                response = page.goto(url, wait_until="load", timeout=75000)
                # Read native Paint Timing in an isolated world. Do not rely on
                # page replacements for performance.getEntriesByName.
                cdp = page.context.new_cdp_session(page)
                frame = cdp.send("Page.getFrameTree")["frameTree"]["frame"]["id"]
                world = cdp.send("Page.createIsolatedWorld", {"frameId": frame})
                ms = None
                for _ in range(50):
                    value = cdp.send("Runtime.evaluate", {
                        "contextId": world["executionContextId"],
                        "expression": "performance.getEntriesByName('first-contentful-paint','paint')[0]?.startTime",
                        "returnByValue": True, "timeout": 1000})
                    ms = value["result"].get("value")
                    if ms is not None:
                        break
                    page.wait_for_timeout(20)
                page.screenshot(path=str(png), timeout=5000)
            return measurement(data, response.status if response else None, ms)
        finally:
            browser.close()


def adopt_orphans():
    """Take responsibility for detached grandchildren in this Linux runner.

    Minimal containers may have no init process that waits for Chromium's
    crash handlers. This affects only descendants of this process.
    """
    import ctypes
    pr_set_child_subreaper = 36  # linux/prctl.h
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(pr_set_child_subreaper, 1, 0, 0, 0) != 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def reap():
    # Trials are serial. The worker has already been waited for, and
    # the fixture server uses threads, so only adopted descendants remain.
    deadline = time.monotonic() + 3
    while True:
        try:
            pid, _ = os.waitpid(-1, os.WNOHANG)
        except ChildProcessError:
            return
        if not pid:
            if time.monotonic() >= deadline:
                raise RuntimeError("browser child still running after worker shutdown")
            time.sleep(0.01)


def trial(engine, binary, url, png):
    # Bound even startup and shutdown. A worker owns one fresh browser tree.
    cmd = [sys.executable, "-B", __file__, "--worker", engine, str(binary), url, str(png)]
    with subprocess.Popen(cmd, start_new_session=True, stdout=subprocess.PIPE) as proc:
        try:
            result, _ = proc.communicate(timeout=run.TIMEOUT)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            return {"status": "timeout"}
    if proc.returncode:
        return {"status": "worker failed"}
    return json.loads(result)


def summary(rows):
    report = {"sites": len(rows)}
    pairs = [row for row in rows if all(row[f"{e}_status"] == "ok" for e in ENGINES)]
    report["paired"] = len(pairs)
    for field in ("fcp_ms", "renderer_kib", "tree_kib"):
        if pairs:
            lod, chrome = ([r[f"{e}_{field}"] for r in pairs] for e in ENGINES)
            report[field] = {
                "lodestone_median": median(lod), "chromium_median": median(chrome),
                "median_ratio": round(median(lod) / median(chrome), 3),
                "median_paired_ratio": round(median(a / b for a, b in zip(lod, chrome)), 3),
            }
    return report


def compare(sites, binaries, out, reverse):
    rows = []
    fields = ["id", "first"] + [f"{e}_{f}" for e in ENGINES for f in FIELDS]
    with (out / "pairs.csv").open("x", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=fields)
        writer.writeheader()
        for i, site in enumerate(sites):
            order = ENGINES[::-1] if (i + reverse) % 2 else ENGINES
            row = {"id": site["id"], "first": order[0]}
            for engine in order:
                png = out / f"{site['id']}-{engine}.png"
                try:
                    result = trial(engine, binaries[engine], site["url"], png)
                finally:
                    reap()
                row.update({f"{engine}_{k}": result.get(k) for k in FIELDS})
                print(site["id"], engine, result["status"], result.get("fcp_ms"), flush=True)
            rows.append(row)
            writer.writerow(row)
            stream.flush()
    return summary(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path)
    parser.add_argument("--chromium", type=Path, default=shutil.which("chromium"))
    parser.add_argument("--archive", action="store_true")
    parser.add_argument("--reverse", action="store_true", help="swap which browser goes first")
    parser.add_argument("--only", help="comma-separated ids")
    parser.add_argument("--output", type=Path, required=True, help="new directory")
    args = parser.parse_args()
    if sys.platform != "linux" or not args.chromium:
        parser.error("Linux and Chromium are required")
    binaries = {"lodestone": args.shell.resolve(), "chromium": args.chromium.resolve()}
    for binary in binaries.values():
        if not binary.is_file() or not os.access(binary, os.X_OK):
            parser.error(f"not executable: {binary}")
    try:
        import psutil
        import playwright.sync_api
    except ImportError:
        parser.error("install psutil and playwright for this measurement")
    adopt_orphans()
    sites = run.parse(run.SITES.read_text())
    run.check(sites)
    serve = nullcontext
    if args.archive:
        sys.path.insert(0, str(run.HERE.parent / "sites"))
        from replay import serve
    with serve() as origin:
        if origin:
            sites = [{"id": f"{i:03}", "url": f"{origin}/{i:03}.html"} for i in range(1, 101)]
        if args.only is not None:
            wanted = set(args.only.split(","))
            sites = [s for s in sites if s["id"] in wanted]
            if len(sites) != len(wanted):
                parser.error("unknown site id")
        args.output.mkdir(parents=True, exist_ok=False)
        meta = {"date": datetime.datetime.now(datetime.timezone.utc).isoformat(),
                "platform": platform.platform(), "archive": args.archive,
                "reverse": args.reverse, "sample_interval_s": INTERVAL,
                "versions": {e: subprocess.check_output([b, "--version"], text=True).strip()
                             for e, b in binaries.items()}}
        (args.output / "machine.json").write_text(json.dumps(meta, indent=2))
        report = compare(sites, binaries, args.output, args.reverse)
        (args.output / "summary.json").write_text(json.dumps(report, indent=2))
        print(json.dumps(report, indent=2))


if __name__ == "__main__":
    if sys.argv[1:2] == ["--worker"]:
        _, _, engine, binary, url, png = sys.argv
        runner = {"lodestone": lodestone, "chromium": chromium}[engine]
        try:
            print(json.dumps(runner(binary, url, png)))
        except Exception as error:
            print(json.dumps({"status": type(error).__name__}))
    else:
        main()
