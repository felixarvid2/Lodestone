"""Offline Linux download test. Requires Xvfb, xauth and xdotool.

Usage: python3 shell/tests/isolated_downloads.py target/release/lode-shell
"""
from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

from isolated_tabs import x, wait_for


class Fixture(BaseHTTPRequestHandler):
    attempts = 0

    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path == "/":
            data = b"""<!doctype html><title>Download fixture</title><body style="margin:0">
                <a download href="/file" style="display:block;width:160px;height:40px">Get file</a>"""
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
        elif self.path == "/file":
            Fixture.attempts += 1
            data = b"test\x00" + bytes([Fixture.attempts])
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", 'attachment; filename="../../sample.bin"')
        else:
            self.send_error(404)
            return
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def exercise(shell, folder):
    window = x("search", "--sync", "--onlyvisible", "--name", "Download fixture")
    for action in ("switch", "cancel", "save", "repeat"):
        x("windowraise", window, "windowfocus", "--sync", window)
        x("mousemove", "--window", window, "100", "124")
        x("mousemove", "--window", window, "32", "52")
        time.sleep(0.15)
        x("click", "1")
        dialog = x("search", "--sync", "--onlyvisible", "--name", "^Confirm download")
        x("windowraise", dialog, "windowfocus", "--sync", dialog)
        x("key", "Return")
        time.sleep(0.12)
        if action != "repeat" and list(folder.iterdir()):
            raise AssertionError("wrote before confirmation")
        if action == "switch":
            x("windowraise", window, "windowfocus", "--sync", window)
            x("key", "ctrl+t")
            def title():
                return x("getwindowname", window).split(" — ")[-1]
            wait_for(title, "New tab")
            # A stale prompt must disappear even if the original renderer lives on.
            def visible():
                status = subprocess.run(
                    ["xdotool", "search", "--onlyvisible", "--name", "^Confirm download"],
                    capture_output=True, timeout=5,
                )
                if status.returncode not in (0, 1):
                    raise AssertionError("failed to query download dialog")
                return bool(status.stdout.strip())
            wait_for(visible, False)
            x("key", "ctrl+w")
            wait_for(title, "Download fixture")
            if list(folder.iterdir()) or visible():
                raise AssertionError("a tab switch retained the pending offer")
            continue
        if action == "cancel":
            x("mousemove", "--window", dialog, "370", "200", "click", "1")
            if list(folder.iterdir()):
                raise AssertionError("cancel wrote a file")
            continue
        x("mousemove", "--window", dialog, "500", "200", "click", "1")
        expected = "Download saved" if action == "save" else "File already exists"
        wait_for(lambda: x("getwindowname", dialog).split(" — ")[0], expected)
        saved, = folder.iterdir()
        if (saved.name != "lodestone-sample.bin.download" or
                saved.read_bytes() != b"test\x00\x03" or saved.stat().st_mode & 0o177):
            raise AssertionError("unsafe path, mode or payload")
        x("key", "Escape")
    if Fixture.attempts != 4:
        raise AssertionError("unexpected network fetch while saving")
    x("windowfocus", "--sync", window)
    x("key", "ctrl+w")
    if shell.wait(timeout=5) != 0:
        raise AssertionError("shell failed")


def run(binary):
    with tempfile.TemporaryDirectory() as work, HTTPServer(("127.0.0.1", 0), Fixture) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([
                binary, "--isolated", "--window", "--events", "--enable-javascript",
                "--allow-network", "--download-dir", work,
                f"http://127.0.0.1:{server.server_port}/",
            ]) as shell:
                try:
                    exercise(shell, Path(work))
                finally:
                    if shell.poll() is None:
                        shell.terminate()
        finally:
            server.shutdown()
    print("PASS tab switch, confirm, cancel, no overwrite, private permissions and no refetch")


if __name__ == "__main__":
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "SESSION_MANAGER", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(name, None)
    env.update(XDG_SESSION_TYPE="x11", WINIT_X11_SCALE_FACTOR="1")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1280x900x24 -nolisten tcp",
                    sys.executable, "-B", "-c",
                    "from isolated_downloads import run; import sys; run(sys.argv[1])",
                    str(Path(sys.argv[1]).resolve())],
                   cwd=Path(__file__).parent, env=env, check=True, timeout=60)
