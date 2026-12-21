"""Measure key response after a mouse burst in a private Linux X server.

Usage: python3 shell/tests/isolated_input.py target/release/lode-shell
Requires Xvfb, xauth, xvfb-run and xdotool.
"""
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

from isolated_tabs import x


def exercise(window):
    x("windowfocus", "--sync", window)
    moves = ["mousemove", "--window", window]
    burst = []
    for i in range(160):
        burst.extend([*moves, str(20 + i), str(100 + (i % 5))])
    samples = []
    for i in range(101):
        if i:
            x(*burst)
        start = time.perf_counter()
        x("key", "x")
        while x("getwindowname", window).split(" — ")[-1] != f"Key {i + 1}":
            if time.perf_counter() - start > 3:
                raise AssertionError(f"lost or delayed key {i + 1}")
            time.sleep(0.002)
        if i:
            samples.append(1000 * (time.perf_counter() - start))
    p95 = sorted(samples)[math.ceil(len(samples) * 0.95) - 1]
    print(f"{len(samples)} bursts of 160 moves, key to title update "
          f"median {statistics.median(samples):.1f} ms, p95 {p95:.1f} ms, "
          f"max {max(samples):.1f} ms")
    if p95 > 200:
        raise AssertionError("input response exceeded 200 ms at p95")


def run(binary):
    with tempfile.TemporaryDirectory() as work:
        page = Path(work) / "input.html"
        page.write_text("""<!doctype html><title>Input fixture</title>
            <body><p>Move the mouse and press x</p>
            <script>let n = 0;
            document.onkeydown = e => {
                if (e.key === "x") document.title = "Key " + ++n;
            };</script>""", encoding="utf-8")
        with subprocess.Popen([binary, "--window", "--isolated", "--enable-javascript",
                               "--width", "1280", "--height", "800", page]) as shell:
            try:
                window = x("search", "--sync", "--onlyvisible", "--name", "Input fixture")
                exercise(window)
                x("key", "ctrl+w")
                if shell.wait(timeout=5) != 0:
                    raise AssertionError("shell failed")
            finally:
                if shell.poll() is None:
                    shell.terminate()


if __name__ == "__main__":
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS", "SESSION_MANAGER"):
        env.pop(name, None)
    env.update(XDG_SESSION_TYPE="x11", WINIT_X11_SCALE_FACTOR="1")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1440x960x24 -nolisten tcp",
                    sys.executable, "-B", "-c",
                    "from isolated_input import run; import sys; run(sys.argv[1])",
                    str(Path(sys.argv[1]).resolve())],
                   cwd=Path(__file__).parent, env=env, check=True, timeout=90)
