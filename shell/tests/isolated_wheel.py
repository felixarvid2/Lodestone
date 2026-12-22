"""Check wheel delivery, cancellation and host traffic in a private X server.

python3 shell/tests/isolated_wheel.py target/release/lode-shell
Requires Linux with procfs, Xvfb, xauth, xvfb-run and xdotool.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from isolated_tabs import x


def exercise(shell):
    window = x("search", "--sync", "--onlyvisible", "--name", "Wheel fixture")
    x("windowfocus", "--sync", window, "mousemove", "--window", window, "100", "150")
    time.sleep(0.3)

    def reads():
        lines = Path(f"/proc/{shell.pid}/io").read_text().splitlines()
        return int(next(line.split()[1] for line in lines if line.startswith("rchar:")))

    for i, button in enumerate(["5", "4"] * 3):
        before = reads()
        start = time.monotonic()
        # Xvfb presents discrete button 4/5 presses and releases. The
        # pinned winit X11 backend maps each to a 40 px line event.
        x("click", "--repeat", "20", "--delay", "0", button)
        x("key", "x")
        expected = f"Wheel {(i + 1) * 40} at {1200 if button == '5' else 0}"
        while True:
            title = x("getwindowname", window).split(" — ")[-1]
            if title == expected:
                break
            if time.monotonic() - start > 5:
                raise AssertionError(f"expected {expected!r}, got {title!r}")
            time.sleep(.005)
        elapsed = 1000 * (time.monotonic() - start)
        print(f"{title}, {reads() - before} bytes read in {elapsed:.1f} ms", flush=True)
    x("key", "ctrl+w")
    if shell.wait(timeout=5) != 0:
        raise AssertionError("shell failed")


def run(binary):
    with tempfile.TemporaryDirectory() as work:
        page = Path(work) / "wheel.html"
        page.write_text("""<!doctype html><title>Wheel fixture</title>
            <body style="height:5000px;margin:0;background:lightblue">
            <p>Wheel fixture</p><script>
            let n = 0;
            window.addEventListener("wheel", e => {
                if (++n % 4 === 0) e.preventDefault();
            }, {passive:false});
            document.onkeydown = e => {
                if (e.key === "x") document.title = "Wheel " + n + " at " + scrollY;
            };
            </script>""", encoding="utf-8")
        with subprocess.Popen([binary, "--window", "--isolated", "--enable-javascript",
                               "--width", "1280", "--height", "800", page]) as shell:
            try:
                exercise(shell)
            finally:
                if shell.poll() is None:
                    shell.terminate()


if __name__ == "__main__":
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS",
                 "SESSION_MANAGER"):
        env.pop(name, None)
    env.update(XDG_SESSION_TYPE="x11", WINIT_X11_SCALE_FACTOR="1")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1440x960x24 -nolisten tcp",
                    sys.executable, "-B", "-c",
                    "from isolated_wheel import run; import sys; run(sys.argv[1])",
                    str(Path(sys.argv[1]).resolve(strict=True))],
                   cwd=Path(__file__).parent, env=env, check=True, timeout=60)
