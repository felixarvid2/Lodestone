#!/usr/bin/env python3
"""Find the previous attempt at a task, so the next run can continue it instead of starting over.

A run whose change did not merge (its session ran out of time, it conflicted with main, its CI
failed, its review rejected it) leaves the change in its `agent-out` artifact. When the next run
of the same lane takes the same task, the agent job applies that change on top of the new main and
the agent continues from it.

  previous.py pick --runs RUNS.json --lane LANE --current RUN_ID
      Print the id of the lane's last finished run before RUN_ID if it failed; nothing otherwise.
      Cancelled and skipped runs are passed over. RUNS.json is the workflow runs API response.
  previous.py match --task TASK --dir DIR
      Exit 0 when DIR (a downloaded agent-out) holds a non-empty change for TASK.
"""
import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import choose  # noqa: E402

PASSED_OVER = {"cancelled", "skipped", None}


def lane_of_title(title):
    m = re.search(r"\(([\w-]+)\)\s*$", title or "")
    return m.group(1) if m else None


def pick(runs, lane, current):
    """The id of the lane's last finished run before `current`, if that run failed."""
    for run in sorted(runs, key=lambda r: r.get("id", 0), reverse=True):
        if not isinstance(run, dict) or run.get("id", 0) >= current:
            continue
        if run.get("status") != "completed" or run.get("head_branch") != "main":
            continue
        if lane_of_title(run.get("display_title")) != lane:
            continue
        if run.get("conclusion") in PASSED_OVER:
            continue
        return run["id"] if run.get("conclusion") == "failure" else None
    return None


def match(task, directory):
    d = Path(directory)
    patch, done = d / "change.patch", d / "TASK.txt"
    if not patch.is_file() or patch.stat().st_size == 0 or not done.is_file():
        return False
    lines = done.read_text(errors="replace").splitlines()
    return bool(lines) and choose.task_key(lines[0]) == choose.task_key(task)


def main(argv=None):
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("pick")
    a.add_argument("--runs", required=True)
    a.add_argument("--lane", required=True)
    a.add_argument("--current", required=True, type=int)
    b = sub.add_parser("match")
    b.add_argument("--task", required=True)
    b.add_argument("--dir", required=True)
    args = p.parse_args(argv)
    if args.cmd == "pick":
        data = json.loads(Path(args.runs).read_text())
        runs = data.get("workflow_runs", []) if isinstance(data, dict) else data
        found = pick(runs, args.lane, args.current)
        if found:
            print(found)
        return 0
    return 0 if match(args.task, args.dir) else 1


if __name__ == "__main__":
    sys.exit(main())
