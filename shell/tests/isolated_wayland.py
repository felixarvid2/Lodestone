"""Private Wayland session for M6. Run on Linux as a non-root user with
Sway, wtype and wl-clipboard. No display, login session or X server needed.

python3 shell/tests/isolated_wayland.py target/release/lode-shell
"""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

from isolated_navigation import site


def wait(probe, expected):
    end = time.monotonic() + 5
    while True:
        result = probe()
        if result == expected:
            return
        if time.monotonic() >= end:
            raise AssertionError(f"expected {expected!r}, got {result!r}")
        time.sleep(0.03)


@contextmanager
def process(args, env, **kwargs):
    with subprocess.Popen(args, env=env, **kwargs) as child:
        try:
            yield child
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    child.kill()


@contextmanager
def desktop():
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        # Do not inherit a display, seat, desktop bus, IPC socket or user config.
        # Both clipboard clients and all input must stay on the private seat.
        env = {name: os.environ[name] for name in
               ("PATH", "LD_LIBRARY_PATH", "VK_DRIVER_FILES", "VK_ICD_FILENAMES",
                "WGPU_BACKEND", "LIBGL_ALWAYS_SOFTWARE") if name in os.environ}
        env.update(HOME=work, XDG_RUNTIME_DIR=work, XDG_SESSION_TYPE="wayland",
                   LANG="C.UTF-8", WLR_BACKENDS="headless", WLR_RENDERER="pixman",
                   WLR_LIBINPUT_NO_DEVICES="1")
        config = root / "sway.conf"
        config.write_text("default_border none\nxwayland disable\nswaybg_command -\n"
                          "output * mode 800x500\n"
                          "focus_follows_mouse no\n")
        with process(["sway", "-c", config], env) as sway:
            def sockets():
                if sway.poll() is not None:
                    raise RuntimeError("private Sway exited")
                return all(any(p.is_socket() for p in root.glob(glob))
                           for glob in ("wayland-*", "sway-ipc.*.sock"))

            wait(sockets, True)
            env["WAYLAND_DISPLAY"] = next(p.name for p in root.glob("wayland-*")
                                           if p.is_socket())
            env["SWAYSOCK"] = str(next(root.glob("sway-ipc.*.sock")))
            yield env


def run(binary, cpu):
    with desktop() as env, site("North") as north, site("South") as south:
        def command(*args):
            return subprocess.check_output(args, timeout=5, env=env)

        def focused():
            nodes = [json.loads(command("swaymsg", "-rt", "get_tree"))]
            while nodes:
                node = nodes.pop()
                if node["focused"] and node.get("pid") == shell.pid:
                    return (node.get("name") or "").removeprefix("Lodestone (isolated) — ")
                nodes.extend(node["nodes"] + node["floating_nodes"])
            return None

        def key(k, mod=None):
            # Allow the new virtual keyboard's keymap to reach the client
            # before typing. Each step checks the resulting native title.
            modifiers = ["-M", mod, "-s", "40"] if mod else []
            command("wtype", "-s", "120", *modifiers, "-k", k, "-s", "80")

        args = [binary, "--window", "--isolated", "--enable-javascript",
                "--events", "--width", "800", "--height", "500"]
        if cpu:
            args.append("--cpu")
        with process([*args, "--allow-network", north], env) as shell:
            wait(focused, "North 1")
            key("x")
            wait(focused, "top")
            key("l", "ctrl")
            wait(focused, "Location — Lodestone")
            command("wtype", "-s", "150", "-d", "20", south)
            key("Return")
            wait(focused, "South 1")
            for k, mod, title in [("Left", "alt", "North 2"), ("Right", "alt", "South 2"),
                                  ("r", "ctrl", "South 3"), ("equal", "ctrl", "110% — South 3"),
                                  ("0", "ctrl", "South 3")]:
                key(k, mod)
                wait(focused, title)
            key("f", "ctrl")
            wait(focused, "Find in page — Lodestone")
            command("wtype", "-s", "150", "-d", "40", "needle")
            # Move focus like a user clicking back into the page. Escape
            # would close find and discard the matches needed for F3.
            command("swaymsg", f"[pid={shell.pid} title=^Lodestone]", "focus")
            wait(focused, "South 3")
            key("x")
            wait(focused, "first")
            for modifier, result in [(None, "second"), ("shift", "first")]:
                key("F3", modifier)
                key("x")
                wait(focused, result)
            command("swaymsg", f"[pid={shell.pid} title=^Find]", "focus")
            wait(focused, "Find in page — Lodestone")
            key("Escape")
            wait(focused, "first")
            key("t", "ctrl")
            wait(focused, "New tab")
            key("w", "ctrl")
            wait(focused, "first")
            key("w", "ctrl")
            if shell.wait(timeout=5) != 0:
                raise AssertionError("shell failed")
        print("PASS Wayland navigation")

        page = Path(env["HOME"]) / "page.html"
        page.write_text("""<!doctype html><meta charset="utf-8"><title>Clipboard</title>
            <input id="a"><input id="b" value="Lodestone åäö 🌍">
            <script>
            let a = document.getElementById("a");
            a.oninput = e => document.title = e.inputType + " " + a.value;
            document.getElementById("b").onfocus = () => document.title = "Copy field";
            a.focus();
            </script>""", encoding="utf-8")

        def clipboard():
            result = subprocess.run(
                ["wl-paste", "--type", "text", "--no-newline"], env=env,
                capture_output=True, timeout=5,
            )
            return result.stdout.decode() if result.returncode == 0 else None

        with process(["wl-copy", "--foreground", "--type", "text/plain;charset=utf-8"],
                     env, stdin=subprocess.PIPE) as owner:
            owner.stdin.write(b"Wayland pasted")
            owner.stdin.close()
            wait(clipboard, "Wayland pasted")
            with process([*args, page], env) as shell:
                wait(focused, "Clipboard")
                key("v", "ctrl")
                wait(focused, "insertFromPaste Wayland pasted")
                key("Tab")
                wait(focused, "Copy field")
                key("a", "ctrl")
                key("c", "ctrl")
                wait(clipboard, "Lodestone åäö 🌍")
                key("w", "ctrl")
                if shell.wait(timeout=5) != 0:
                    raise AssertionError("shell failed")
        print("PASS Wayland clipboard")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--cpu", action="store_true")
    args = parser.parse_args()
    run(args.binary.resolve(strict=True), args.cpu)
