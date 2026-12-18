#!/usr/bin/env python3
"""Find the previous attempt at a task, so the next run can continue it instead of starting over.

A run whose change did not merge (its session ran out of time, it conflicted with main, its CI
failed, its review rejected it) leaves the change in its `agent-out` artifact. When the next run
of the same lane takes the same task, the agent job applies that change on top of the new main and
the agent continues from it.

  previous.py pick --runs RUNS.json --lane LANE --current RUN_ID --repo OWNER/NAME
      Print the ids of the lane's last failed runs before RUN_ID (newest first, up to three, and
      stopping at a run that succeeded). Cancelled and skipped runs are passed over, and so is
      every run that this repository's own schedule or dispatch of this workflow did not start
      (a fork's pull request can run a workflow file of its own under the same name).
      RUNS.json is the workflow runs API response.
  previous.py match --task TASK --dir DIR
      Exit 0 when DIR (a downloaded agent-out) holds a non-empty change for TASK: the task the
      run was assigned (assigned-task.txt), or else the one its agent ticked (TASK.txt).
"""
import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import choose  # noqa: E402

PASSED_OVER = {"cancelled", "skipped", None}
EVENTS = {"schedule", "workflow_dispatch"}
WORKFLOW = ".github/workflows/deepseek-agent.yml"
MOST = 3


def lane_of_title(title):
    m = re.search(r"\(([\w-]+)\)\s*$", title or "")
    return m.group(1) if m else None


def ours(run, repo):
    head = run.get("head_repository")
    return (
        run.get("event") in EVENTS
        and run.get("path") == WORKFLOW
        and isinstance(head, dict)
        and head.get("full_name") == repo
        and (run.get("repository") or {}).get("full_name") == repo
    )


def pick(runs, lane, current, repo):
    """The ids of the lane's last failed runs before `current`, newest first."""
    runs = [r for r in runs if isinstance(r, dict) and isinstance(r.get("id"), int)]
    found = []
    for run in sorted(runs, key=lambda r: r["id"], reverse=True):
        if run["id"] >= current or not ours(run, repo):
            continue
        if run.get("status") != "completed" or run.get("head_branch") != "main":
            continue
        if lane_of_title(run.get("display_title")) != lane:
            continue
        if run.get("conclusion") in PASSED_OVER:
            continue
        if run.get("conclusion") != "failure":
            break
        found.append(run["id"])
        if len(found) == MOST:
            break
    return found


def match(task, directory):
    d = Path(directory)
    patch = d / "change.patch"
    done = d / "assigned-task.txt"
    if not done.is_file():
        done = d / "TASK.txt"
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
    a.add_argument("--repo", required=True)
    b = sub.add_parser("match")
    b.add_argument("--task", required=True)
    b.add_argument("--dir", required=True)
    args = p.parse_args(argv)
    if args.cmd == "pick":
        data = json.loads(Path(args.runs).read_text())
        runs = data.get("workflow_runs", []) if isinstance(data, dict) else data
        for run in pick(runs, args.lane, args.current, args.repo):
            print(run)
        return 0
    return 0 if match(args.task, args.dir) else 1


if __name__ == "__main__":
    sys.exit(main())
