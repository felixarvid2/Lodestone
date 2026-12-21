"""Linux host controls with two loopback origins in a private X server.

Usage: python3 shell/tests/isolated_navigation.py target/release/lode-shell
Requires Xvfb, xauth, xvfb-run and xdotool. No desktop session needed.
"""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import subprocess
import sys
import threading
import time

from isolated_tabs import wait_for, x


@contextmanager
def site(name):
    class Fixture(BaseHTTPRequestHandler):
        loads = 0

        def log_message(self, *_):
            pass

        def do_GET(self):
            if self.path != "/page":
                self.send_error(404)
                return
            Fixture.loads += 1
            body = f"""<!doctype html><title>{name} {Fixture.loads}</title>
                <p>Top</p><p style="margin-top:1100px">needle</p>
                <p style="margin-top:1200px">needle</p>
                <script>
                let leaked = false;
                document.onkeydown = e => {{
                    if (e.key === 'x') {{
                        document.title = leaked ? "leak" :
                            scrollY > 1500 ? "second" : scrollY > 400 ? "first" : "top";
                    }} else if (e.key.length === 1 && !e.ctrlKey && !e.altKey) {{
                        leaked = true;
                    }}
                }};
                </script>""".encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with HTTPServer(("127.0.0.1", 0), Fixture) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/page"
        finally:
            server.shutdown()
            worker.join()


def focus(window):
    x("windowraise", window, "windowfocus", "--sync", window)


def exercise(shell, destination):
    main = x("search", "--sync", "--onlyvisible", "--name", "North 1")

    def title():
        return x("getwindowname", main).split(" — ", 1)[-1]

    def open_panel(shortcut, name):
        focus(main)
        x("key", shortcut)
        dialog = x("search", "--sync", "--onlyvisible", "--name", "^" + name)
        focus(dialog)
        return dialog

    def send(key, expected):
        focus(main)
        x("key", key)
        wait_for(title, expected)

    # rchar counts all reads by the test host, including renderer IPC.
    # Allow startup to settle. A single 800 x 500 RGBA bitmap is 1.6 MB.
    def reads():
        lines = Path(f"/proc/{shell.pid}/io").read_text().splitlines()
        return int(next(line.split()[1] for line in lines if line.startswith("rchar:")))

    time.sleep(0.6)
    before = reads()
    time.sleep(1)
    traffic = reads() - before
    print(f"Idle tab: {traffic} host bytes read in one second", flush=True)
    if traffic >= 800 * 500 * 4:
        raise AssertionError("idle poll transferred a frame")

    # Enter the search UI without sending any query outside this test.
    open_panel("ctrl+k", "Location")
    x("type", "cancel this query")
    x("key", "Escape")
    send("x", "top")

    # The current URL should already be selected. A denied scheme must
    # leave the editor open for correction, with the original page intact.
    bar = open_panel("ctrl+l", "Location")
    x("type", "file:///denied")
    x("key", "Return")
    x("key", "ctrl+a")
    x("type", "--delay", "18", destination)
    if x("getwindowfocus") != bar or title() != "top":
        raise AssertionError("invalid input escaped the location editor")
    x("key", "Return")
    wait_for(title, "South 1")
    send("alt+Left", "North 2")
    send("alt+Right", "South 2")
    send("ctrl+r", "South 3")
    send("ctrl+equal", "110% — South 3")
    send("ctrl+0", "South 3")

    # Confirm a real find operation by observing where the page scrolled.
    # Neither the query nor the opening shortcut may reach page script.
    send("x", "top")
    open_panel("ctrl+f", "Find in page")
    x("type", "needle")
    send("x", "first")
    x("key", "F3")
    send("x", "second")
    x("key", "shift+F3")
    send("x", "first")
    open_panel("ctrl+f", "Find in page")
    x("key", "Escape")
    focus(main)
    x("key", "ctrl+w")
    if shell.wait(timeout=5) != 0:
        raise AssertionError("shell failed")


def run(binary):
    with site("North") as north, site("South") as south:
        with subprocess.Popen([binary, "--window", "--isolated", "--allow-network",
                               "--enable-javascript", "--width", "800", "--height", "500",
                               north]) as shell:
            try:
                exercise(shell, south)
            finally:
                if shell.poll() is None:
                    shell.terminate()
    print("PASS search cancellation, location, cross-origin history, reload, zoom and find")


if __name__ == "__main__":
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS", "SESSION_MANAGER"):
        env.pop(name, None)
    env.update(XDG_SESSION_TYPE="x11", WINIT_X11_SCALE_FACTOR="1")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1280x900x24 -nolisten tcp",
                    sys.executable, "-B", "-c",
                    "from isolated_navigation import run; import sys; run(sys.argv[1])",
                    str(Path(sys.argv[1]).resolve())],
                   cwd=Path(__file__).parent, env=env, check=True, timeout=60)
