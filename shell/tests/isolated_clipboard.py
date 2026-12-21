"""Private, offline Linux clipboard test. Requires Xvfb, xauth, xdotool and xclip.

Usage: python3 shell/tests/isolated_clipboard.py target/release/lode-shell
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from isolated_tabs import x, wait_for


def clipboard():
    return subprocess.check_output(
        ["xclip", "-selection", "clipboard", "-out", "-target", "UTF8_STRING"],
        timeout=3, stderr=subprocess.DEVNULL,
    )


def run(binary):
    with tempfile.TemporaryDirectory() as work:
        page = Path(work) / "clipboard.html"
        page.write_text("""<!doctype html><meta charset="utf-8"><title>Clipboard fixture</title>
            <style>body{margin:0}input{display:block;width:380px;height:40px}</style>
            <input id="a" value="Lodestone åäö 🌍"><input id="b">
            <input type="password" value="never copy">
            <script>
            let b = document.getElementById("b");
            b.oninput = e => document.title = e.inputType + " " + b.value;
            document.dispatchEvent(new KeyboardEvent("keydown",{key:"c",ctrlKey:true}));
            if(navigator.clipboard) navigator.clipboard.writeText("fake").catch(()=>{});
            </script>""", encoding="utf-8")
        # Force one read to stay in flight until we have switched tabs.
        # All other operations use the real X selection owner.
        real = shutil.which("xclip")
        assert real
        delay = Path(work) / "delay"
        started = Path(work) / "reading"
        helper = Path(work) / "xclip"
        helper.write_text(f"""#!/usr/bin/env python3
import os, sys, time
from pathlib import Path
if "-out" in sys.argv and Path({str(delay)!r}).exists():
    Path({str(started)!r}).touch()
    time.sleep(0.5)
os.execv({real!r}, [{real!r}, *sys.argv[1:]])
""", encoding="utf-8")
        helper.chmod(0o700)
        env = dict(os.environ, PATH=work + os.pathsep + os.environ["PATH"])
        original = "first line\nÅäö 🌍".encode()
        # Seed the private CLIPBOARD. Stay in the foreground so the owner
        # can be reaped even if an assertion fails.
        with subprocess.Popen(
            ["xclip", "-selection", "clipboard", "-in", "-quiet"],
            stdin=subprocess.PIPE, stderr=subprocess.DEVNULL,
        ) as owner:
            try:
                owner.stdin.write(original)
                owner.stdin.close()
                time.sleep(0.1)
                with subprocess.Popen(
                    [binary, "--isolated", "--enable-javascript", "--window", page], env=env,
                ) as shell:
                    try:
                        window = x("search", "--sync", "--onlyvisible", "--name", "Clipboard fixture")
                        x("windowfocus", "--sync", window)
                        if clipboard() != original:
                            raise AssertionError("script changed clipboard on load")
                        x("mousemove", "--window", window, "40", "105", "click", "1")
                        x("key", "ctrl+v")
                        wait_for(lambda: "insertFromPaste first line" in x("getwindowname", window), True)
                        previous = x("getwindowname", window)
                        delay.touch()
                        x("key", "ctrl+v")
                        wait_for(started.exists, True)
                        x("key", "ctrl+t")
                        wait_for(lambda: "New tab" in x("getwindowname", window), True)
                        time.sleep(0.65)
                        x("key", "ctrl+w")
                        wait_for(lambda: x("getwindowname", window), previous)
                        delay.unlink()
                        x("mousemove", "--window", window, "40", "62", "click", "1")
                        x("key", "ctrl+a", "ctrl+c")
                        wait_for(clipboard, "Lodestone åäö 🌍".encode())
                        x("mousemove", "--window", window, "40", "155", "click", "1")
                        x("key", "ctrl+a", "ctrl+c")
                        time.sleep(0.25)
                        if clipboard() != "Lodestone åäö 🌍".encode():
                            raise AssertionError("password copied")
                        x("key", "ctrl+w")
                        if shell.wait(timeout=5) != 0:
                            raise AssertionError("window failed")
                    finally:
                        if shell.poll() is None:
                            shell.terminate()
            finally:
                if owner.poll() is None:
                    owner.terminate()
    print("PASS external paste, abandoned read, Unicode copy, password and synthetic event guards")


if __name__ == "__main__":
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "SESSION_MANAGER", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(name, None)
    env.update(XDG_SESSION_TYPE="x11", WINIT_X11_SCALE_FACTOR="1")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1280x900x24 -nolisten tcp",
                    sys.executable, "-B", "-c",
                    "from isolated_clipboard import run; import sys; run(sys.argv[1])",
                    str(Path(sys.argv[1]).resolve())],
                   cwd=Path(__file__).parent, env=env, check=True, timeout=60)
