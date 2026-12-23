"""Build a release `lode-shell` that is optimised with a profile of itself.

    rustup component add llvm-tools
    python3 tools/pgo.py [--out target/pgo/lode-shell]

The build is done twice. The first binary counts what it executes while it loads the 100 saved
pages of tests/sites and tools/pgo/app.html, a page with a small web app; the second is compiled
with these counts, so the compiler lays out and inlines the code that pages use. Everything comes
from this repository and from the loopback interface: a build gives the same training each time.

The source is the same as that of an ordinary release build, and so is what the program does.
A profile fits only the compiler and the source it was made with, so none is stored.
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tests/sites"))
import replay  # noqa: E402

VIEW = ["--width", "1280", "--height", "800", "--enable-javascript"]


def output(*command):
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip()


def build(target, host, flag):
    """Builds the shell with one more compiler flag, in a target directory of its own."""
    flags = f"{os.environ.get('RUSTFLAGS', '')} {flag}".strip()
    # With `--target`, build scripts and macros are built without the flags.
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "lode-shell", "--target", host],
                   cwd=ROOT, check=True, env={**os.environ, "RUSTFLAGS": flags, "CARGO_TARGET_DIR": str(target)})
    return target / host / "release/lode-shell"


def train(shell, profiles, jobs):
    """Loads the pages. The counters of one process at a time are added to a file."""
    env = {k: v for k, v in os.environ.items() if "proxy" not in k.lower()}
    env["LLVM_PROFILE_FILE"] = str(profiles / f"%{jobs}m.profraw")
    pages = (ROOT / "tests/sites/selection.txt").read_text()
    count = sum(1 for line in pages.splitlines() if line.strip() and not line.startswith("#"))

    def load(url, *more):
        run = subprocess.run([shell, *VIEW, *more, "--png", os.devnull, url], env=env, timeout=300,
                             stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        if run.returncode:
            raise RuntimeError(f"{url}: {run.stderr[-2000:]}")
        return run.stderr

    with replay.serve() as origin, ThreadPoolExecutor(jobs) as pool:
        urls = [f"{origin}/{i:03}.html" for i in range(1, count + 1)]
        list(pool.map(lambda url: load(url, "--allow-network", "--wait", "500"), urls))
    app = load(str(ROOT / "tools/pgo/app.html"), "--wait", "15000", "--events")
    if "trained" not in app:
        raise RuntimeError(f"the app did not finish: {app[-2000:]}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--out", type=Path, default=ROOT / "target/pgo/lode-shell")
    parser.add_argument("--jobs", type=int, default=min(os.cpu_count() or 1, 4))
    args = parser.parse_args()
    host = next(line.split()[1] for line in output("rustc", "-vV").splitlines() if line.startswith("host:"))
    tool = Path(output("rustc", "--print", "sysroot")) / "lib/rustlib" / host / "bin/llvm-profdata"
    if not tool.exists():
        sys.exit("llvm-profdata is missing: run `rustup component add llvm-tools`")
    base = args.out.resolve().parent
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=base) as tmp:
        counting = build(base / "counting", host, f"-Cprofile-generate={tmp}")
        train(counting, Path(tmp), args.jobs)
        profile = base / "lode-shell.profdata"
        subprocess.run([tool, "merge", "-o", profile, *Path(tmp).glob("*.profraw")], check=True)
    shutil.copy2(build(base / "optimised", host, f"-Cprofile-use={profile}"), args.out)
    print(args.out)


if __name__ == "__main__":
    main()
