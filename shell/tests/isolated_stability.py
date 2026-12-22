"""Exercise a single Linux window across many origin changes on two loopback sites.

python3 -B shell/tests/isolated_stability.py target/release/lode-shell --output run.csv
Requires Xvfb, xvfb-run, xauth, xdotool, procps and Linux procfs. Use a fresh CSV.
"""
import argparse
from contextlib import contextmanager, ExitStack
import csv
from http.server import BaseHTTPRequestHandler, HTTPServer
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import tempfile
import threading
import time

from isolated_tabs import x


@contextmanager
def fixtures():
    requests = []

    def address(n):
        return f"http://127.0.0.1:{sites[n % 2].server_port}/{n}"

    class Page(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            if not re.fullmatch(r"/[0-9]{1,6}", self.path):
                self.send_error(404)
                return
            n = int(self.path[1:])
            if sites[n % 2] is not self.server:
                self.send_error(400)
                return
            requests.append(n)
            data = f"""<!doctype html><meta charset="utf-8">
              <body style="margin:0"><a style="display:block;width:300px;height:120px"
                href="{address(n+1)}">Next page</a>
              <p id="clock">Timer</p><p style="margin-top:1100px">End</p>
              <script>
                document.title = 'Page {n}';
                let keys = 0, ticks = 0;
                setInterval(() => {{
                    document.getElementById('clock').textContent = String(++ticks);
                }}, 500);
                document.onkeydown = e => {{
                    if (e.key === 'x') document.title = 'Key {n} ' + ++keys;
                    if (e.key === 'v') document.title = ticks ? 'Timer {n}' : 'Not ticking';
                }};
              </script>""".encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with ExitStack() as stack:
        sites = [stack.enter_context(HTTPServer(("127.0.0.1", 0), Page)) for _ in range(2)]
        for site in sites:
            thread = threading.Thread(target=site.serve_forever, daemon=True)
            thread.start()
            stack.callback(thread.join)
            stack.callback(site.shutdown)
        yield address(0), requests


def rss(pid):
    fields = Path(f"/proc/{pid}/status").read_text().splitlines()
    return int(next(line.split()[1] for line in fields if line.startswith("VmRSS:")))


def children(pid):
    # Some kernels omit /proc/PID/task/TID/children. procps also sees
    # children spawned by the broker threads on those systems.
    listed = subprocess.run(["ps", "--ppid", str(pid), "-o", "pid="],
                            text=True, stdout=subprocess.PIPE, timeout=3)
    if listed.returncode not in (0, 1):
        raise AssertionError(f"ps failed with {listed.returncode}")
    result = {}
    for child in listed.stdout.split():
        try:
            args = Path(f"/proc/{child}/cmdline").read_bytes().split(b"\0")
            result[int(child)] = args[1] if len(args) > 1 else b"exiting"
        except FileNotFoundError:
            continue
    return result


def processes(pid, count):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        live = children(pid)
        renderers = {p for p, arg in live.items() if arg == b"--renderer-process"}
        services = {p for p, arg in live.items() if arg == b"--network-service"}
        if len(renderers) == count and len(services) == 1 and len(live) == count + 1:
            return renderers, services
        time.sleep(0.02)
    raise AssertionError(f"expected {count} renderers and one service, got {live}")


def exercise(shell, requests, out, pages, dwell):
    win = x("search", "--sync", "--onlyvisible", "--name", "Page 0").splitlines()[0]
    x("windowfocus", "--sync", win)

    def await_title(expected, start):
        title = None
        while time.monotonic() - start < 5:
            title = x("getwindowname", win).split(" — ")[-1]
            elapsed = time.monotonic() - start
            if title == expected and elapsed < 5:
                return round(1000 * elapsed, 2)
            if title == "Tab stopped" or shell.poll() is not None:
                break
            time.sleep(0.005)
        raise AssertionError(f"expected {expected!r}, got {title!r}, exit {shell.poll()}")

    def send(key, expected):
        start = time.monotonic()
        x("key", key)
        return await_title(expected, start)

    writer = csv.writer(out)
    writer.writerow(["page", "elapsed_s", "click_ms", "key_ms", "resumed_key_ms",
                      "timer_key_ms", "host_kib", "renderer_kib", "service_kib", "host_fds"])
    started = time.monotonic()
    keys = []
    awaited = [0]
    for n in range(pages):
        renderers, services = processes(shell.pid, 1)
        if requests != awaited:
            raise AssertionError(f"unexpected navigation on page {n}: {requests[-4:]}")
        key = send("x", f"Key {n} 1")
        keys.append(key)
        resumed = timer = None
        if n % 10 == 0:
            # Switch twice and prove the same page still owns its state.
            send("ctrl+t", "New tab")
            both, network = processes(shell.pid, 2)
            if not renderers < both or services != network:
                raise AssertionError("an unrelated tab lost its processes")
            send("ctrl+1", f"Key {n} 1")
            resumed = send("x", f"Key {n} 2")
            keys.append(resumed)
            send("ctrl+2", "New tab")
            send("ctrl+w", f"Key {n} 2")
            if processes(shell.pid, 1) != (renderers, services):
                raise AssertionError("tab close affected another page")
        if dwell:
            time.sleep(dwell)
            if dwell >= 1:
                timer = send("v", f"Timer {n}")
                keys.append(timer)
        if n and n % 10 == 0:
            send("alt+Left", f"Page {n - 1}")
            send("alt+Right", f"Page {n}")
            awaited.extend([n - 1, n])
            after = processes(shell.pid, 1)
            if renderers & after[0] or services & after[1]:
                raise AssertionError("history traversal retained old processes")
            renderers, services = after

        host, child, service = (rss(p) for p in (shell.pid, *renderers, *services))
        fds = len(list(Path(f"/proc/{shell.pid}/fd").iterdir()))
        x("mousemove", "--window", win, str(60 + n % 120), "80")
        start = time.monotonic()
        x("mousedown", "1", "sleep", "0.025", "mouseup", "1")
        click = await_title(f"Page {n + 1}", start)
        awaited.append(n + 1)
        after = processes(shell.pid, 1)
        if renderers & after[0] or services & after[1]:
            raise AssertionError("cross-origin navigation retained old processes")
        writer.writerow([n, round(time.monotonic() - started, 2), click,
                         key, resumed, timer, host, child, service, fds])
        out.flush()
        if (n + 1) % 50 == 0:
            print(f"{n + 1} pages, host {host} KiB, {fds} descriptors", flush=True)

    if requests != awaited:
        raise AssertionError("request sequence did not match navigation")
    x("key", "ctrl+w")
    if shell.wait(timeout=5) != 0:
        raise AssertionError("window exited abnormally")
    if any(Path(f"/proc/{p}").exists() for p in after[0] | after[1]):
        raise AssertionError("child process survived the window")
    p95 = sorted(keys)[math.ceil(len(keys) * .95) - 1]
    print(f"{len(requests)} loads, {len(keys)} key-to-title samples, "
          f"median {statistics.median(keys):.1f} ms, p95 {p95} ms, max {max(keys)} ms")
    if p95 > 200:
        raise AssertionError("p95 input response exceeded 200 ms")


def run(binary, output, pages, dwell, cpu):
    with tempfile.TemporaryDirectory() as work, fixtures() as (url, requests):
        log = Path(work) / "shell.log"
        cmd = [binary, "--window", "--isolated", "--allow-network", "--enable-javascript",
               "--events", "--width", "1280", "--height", "800"]
        if cpu:
            cmd.append("--cpu")
        with open(output, "x", newline="") as out, log.open("w") as err, \
                subprocess.Popen([*cmd, url], stderr=err) as shell:
            try:
                exercise(shell, requests, out, pages, dwell)
            finally:
                if shell.poll() is None:
                    try:
                        x("key", "ctrl+w", "ctrl+w")
                        shell.wait(timeout=2)
                    except (subprocess.SubprocessError, OSError):
                        shell.terminate()
                        try:
                            shell.wait(timeout=2)
                        except subprocess.TimeoutExpired:
                            shell.kill()
        messages = log.read_text()
        if messages.count("renderer sandbox: seccomp active") < len(requests):
            raise AssertionError("missing sandbox confirmation")
        if "restarting" in messages or "script error:" in messages:
            raise AssertionError("restart or script error")
        for line in messages.splitlines():
            if line.startswith(("isolated GPU:", "GPU unavailable", "isolated CPU display")):
                print(line)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--pages", type=int, default=150)
    parser.add_argument("--dwell", type=float, default=0, help="seconds on each page")
    parser.add_argument("--cpu", action="store_true")
    args = parser.parse_args()
    if not (1 <= args.pages <= 10000 and 0 <= args.dwell <= 60):
        parser.error("use 1–10000 pages and 0–60 seconds per page")
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS", "SESSION_MANAGER"):
        env.pop(name, None)
    env.update(XDG_SESSION_TYPE="x11", WINIT_X11_SCALE_FACTOR="1")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1440x960x24 -nolisten tcp",
                    sys.executable, "-B", "-c",
                    "from isolated_stability import run; import sys; "
                    "run(sys.argv[1],sys.argv[2],int(sys.argv[3]),float(sys.argv[4]),sys.argv[5]=='1')",
                    str(args.binary.resolve()), str(args.output.resolve()), str(args.pages),
                    str(args.dwell), str(int(args.cpu))],
                   cwd=Path(__file__).parent, env=env, check=True,
                   timeout=45 + args.pages * (args.dwell + 10))
