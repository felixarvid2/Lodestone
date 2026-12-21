"""Run an offline Linux tab smoke test in a disposable X server.

Usage: python3 shell/tests/isolated_tabs.py target/release/lode-shell
Requires Xvfb, xauth, xvfb-run and xdotool. No window manager needed.
"""
from pathlib import Path
import os
import signal
import subprocess
import sys
import tempfile
import time


def x(*args):
    return subprocess.check_output(["xdotool", *args], text=True, timeout=5).strip()


def wait_for(probe, expected):
    for _ in range(100):
        result = probe()
        if result == expected:
            return
        time.sleep(0.05)
    raise AssertionError(f"expected {expected!r}, got {result!r}")


def exercise(shell, log):
    def renderers():
        live = set()
        for line in log.read_text().splitlines():
            if line.startswith("renderer pid: "):
                pid = int(line.split()[-1])
                try:
                    status = Path(f"/proc/{pid}/status").read_text().splitlines()
                except FileNotFoundError:
                    continue
                if f"PPid:\t{shell.pid}" in status:
                    live.add(pid)
        return live

    def crash_second():
        # Pin the PID before checking that it is our own other renderer.
        pid, = renderers() - original
        fd = os.pidfd_open(pid)
        try:
            args = Path(f"/proc/{pid}/cmdline").read_bytes().split(bytes([0]))
            if pid not in renderers() or args[1:2] != [b"--renderer-process"]:
                raise AssertionError("not a renderer of this test window")
            signal.pidfd_send_signal(fd, signal.SIGKILL)
        finally:
            os.close(fd)

    def title():
        return x("getwindowname", window).split(" — ")[-1]

    def key(combo):
        x("key", combo)

    def click(xpos, ypos):
        x("mousemove", "--window", window, str(xpos), str(ypos), "click", "1")

    window = x("search", "--sync", "--onlyvisible", "--name", "First tab").splitlines()[0]
    x("windowfocus", "--sync", window)
    wait_for(lambda: len(renderers()), 1)
    original = renderers()
    click(50, 62)
    wait_for(title, "Count 1")
    key("ctrl+t")
    wait_for(title, "New tab")
    wait_for(lambda: len(renderers()), 2)
    if not original < renderers():
        raise AssertionError("opening a new tab replaced the original renderer")
    key("ctrl+Tab")
    wait_for(title, "Count 1")
    click(50, 62)
    wait_for(title, "Count 2")
    click(250, 20)
    wait_for(title, "New tab")
    for action in ("F5", "ctrl+r", "button", "close"):
        crash_second()
        wait_for(title, "Tab stopped")
        wait_for(renderers, original)
        key("ctrl+1")
        wait_for(title, "Count 2")
        key("ctrl+2")
        wait_for(title, "Tab stopped")
        if action == "close":
            break
        if action == "button":
            click(60, 106)
        else:
            key(action)
        wait_for(title, "New tab")
        wait_for(lambda: len(renderers()), 2)
        if not original < renderers():
            raise AssertionError("recovery replaced the other tab")
    key("ctrl+w")
    wait_for(title, "Count 2")
    click(50, 62)
    wait_for(title, "Count 3")
    wait_for(renderers, original)
    key("ctrl+w")
    if shell.wait(timeout=5) != 0:
        raise AssertionError("closing the last tab failed")


def run(binary, options=(), expected=None):
    with tempfile.TemporaryDirectory() as work:
        page = Path(work) / "first.html"
        page.write_text("""<!doctype html><title>First tab</title>
            <body style="margin:0"><button style="width:160px;height:40px">Count</button>
            <script>let n = 0;
            document.querySelector("button").onclick = () => document.title = "Count " + ++n;
            </script>""")
        log = Path(work) / "events.log"
        with log.open("w") as stream, subprocess.Popen(
            [binary, "--isolated", *options, "--window", "--events", "--enable-javascript",
             "--width", "900", "--height", "560", page], stderr=stream
        ) as shell:
            try:
                exercise(shell, log)
            finally:
                if shell.poll() is None:
                    shell.terminate()
        messages = log.read_text().splitlines()
        backend = next((line for line in messages
                        if line.startswith(("isolated GPU:", "GPU unavailable", "isolated CPU display"))), None)
        if not backend or (expected and not backend.startswith(expected)):
            raise AssertionError(f"unexpected display selection: {backend!r}")
    print("PASS isolated tab input, renderer identity, crash, recovery and cleanup", backend)


def verify(binary):
    run(binary)
    run(binary, ["--cpu"], "isolated CPU display")
    # DX12 cannot create a Linux window surface. Make sure a failed
    # adapter request still presents a working, interactive CPU window.
    os.environ["WGPU_BACKEND"] = "dx12"
    run(binary, expected="GPU unavailable")


if __name__ == "__main__":
    # Always launch the test inside its own X server, never the desktop.
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "SESSION_MANAGER", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(name, None)
    env.update(XDG_SESSION_TYPE="x11", WINIT_X11_SCALE_FACTOR="1")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1280x900x24 -nolisten tcp",
                    sys.executable, "-B", "-c",
                    "from isolated_tabs import verify; import sys; verify(sys.argv[1])",
                    str(Path(sys.argv[1]).resolve())],
                   cwd=Path(__file__).parent, env=env, check=True, timeout=60)
