#!/usr/bin/env python3
"""Chooses who runs the next agent task: DeepSeek (default) or Claude (escalation).

The next task is the first unchecked one (`- [ ] ...`) that is not marked `(claimed: claude)` or
`(claude session)`, and that is not marked `(after: NAME)` while some unchecked task is still marked
`(tag: NAME)` (a dependency: the bindings wait for the JavaScript foundation).

Lanes: several agents can run in parallel, one per lane (a model provider; the repository variable
DEEPSEEK_LANES lists them, in order). Each task belongs to exactly one lane, chosen by its marker key,
so two agents never take the same task; with one lane every task is that lane's. `decide` takes only
tasks of the given lane and answers `mode=idle` when the lane has none (only the first lane may
refill an empty queue from the roadmap), and `verify` refuses a change that ticks another lane's task (read from the
AGENT_LANE and AGENT_LANES environment variables, unset meaning a single lane).

A task is escalated to Claude when DeepSeek's PRs for it were closed without merging at least
twice (PRs closed only because they conflicted with main, labelled `conflict`, do not count),
Claude has not tried it yet, an Anthropic API key is configured, and fewer than the daily
cap of Claude runs started in the last 24 hours. Agent PRs carry a marker
`<!-- agent-task: KEY -->` (written by publish.sh) that ties them to a backlog task.

Usage:
  choose.py key TEXT
      Print the marker key for a task's first line.
  choose.py verify BASE AGENT_OUT
      Check the staged backlog and PR metadata. Print the task for the PR marker.
  choose.py merge-backlog
      In a merge that stopped at BACKLOG.md, write it merged task by task. Fails, writing
      nothing, when both sides changed the same task.
  choose.py decide --backlog BACKLOG.md --prs prs.json [--cap N] [--has-key true|false]
                   [--lane NAME --lanes NAME,NAME] [--busy BUSY.txt --max-busy N]
      Print `mode=deepseek|claude|idle` and `task=...` lines (also appended to $GITHUB_OUTPUT).
      prs.json is `gh pr list --label deepseek --state all --json
      number,state,mergedAt,labels,body,createdAt`.
      BUSY.txt lists the first lines of the tasks earlier runs of this lane are still publishing
      (their PR waits for CI); the tasks of open agent PRs count too. They and the tasks next to
      them are skipped, and with N or more of them the lane is idle.
"""

import argparse
import datetime
import difflib
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

MARKER = re.compile(r"<!-- agent-task: ([0-9a-f]{16}) -->")
FAILURES_BEFORE_ESCALATION = 2
# Tasks a Claude session is working on; agents skip them (see PROMPT.md).
CLAIMED = "(claimed: claude)"
# Tasks only a Claude session may take (JavaScript and other engine-wide work); agents skip them.
CLAUDE_ONLY = "(claude session)"
SKIP_MARKERS = (CLAIMED, CLAUDE_ONLY)
# Dependencies: `(after: NAME)` waits until no unchecked task carries `(tag: NAME)`.
TAG = re.compile(r"\(tag: ([\w-]+)\)")
AFTER = re.compile(r"\(after: ([\w-]+)\)")
OPEN_TASK = re.compile(r"^\s*-\s*\[ \]\s+\S")
DONE_TASK = re.compile(r"^\s*-\s*\[[xX]\]\s+\S")


def normalize(text):
    text = re.sub(r"^\s*-\s*\[[ xX]\]\s*", "", text or "")
    return " ".join(text.split())


def task_key(text):
    return hashlib.sha256(normalize(text).encode("utf-8")).hexdigest()[:16]


def parse_lanes(text):
    return [l for l in (part.strip() for part in (text or "").split(",")) if l]


def lane_of(task, lanes):
    """The lane that owns a task: a stable split by the task's marker key."""
    if len(lanes) < 2:
        return lanes[0] if lanes else None
    return lanes[int(task_key(task), 16) % len(lanes)]


def in_lane(task, lane, lanes):
    return not lane or len(lanes) < 2 or lane_of(task, lanes) == lane


def eligible_tasks(backlog_text):
    """Read skip and dependency markers from each task's first line."""
    open_lines = [l for l in backlog_text.splitlines() if OPEN_TASK.match(l)]
    open_tags = {t for l in open_lines for t in TAG.findall(l)}
    for line in open_lines:
        if any(m in line for m in SKIP_MARKERS):
            continue
        if any(t in open_tags for t in AFTER.findall(line)):
            continue
        yield normalize(line)


def neighbours(backlog_text, busy):
    """The tasks right before and after each busy one in the backlog. A change ticks its task and
    adds a line under it, so a change to the next task conflicts with it in BACKLOG.md."""
    entries = [normalize(l) for l in backlog_text.splitlines()
               if OPEN_TASK.match(l) or DONE_TASK.match(l)]
    keys = {task_key(b) for b in busy}
    near = []
    for i, entry in enumerate(entries):
        if task_key(entry) in keys:
            near += entries[max(i - 1, 0):i] + entries[i + 1:i + 2]
    return near


def first_open_task(backlog_text, lane=None, lanes=(), busy=()):
    busy = {task_key(b) for b in busy}
    return next((t for t in eligible_tasks(backlog_text)
                 if in_lane(t, lane, lanes) and task_key(t) not in busy), None)


def full_description(backlog, task):
    """Some TASK.txt files join the wrapped lines of the assigned task."""
    lines = iter(backlog.splitlines())
    for line in lines:
        if OPEN_TASK.match(line) and normalize(line) == task:
            parts = [task]
            for continuation in lines:
                if (not continuation.strip() or not continuation[0].isspace()
                        or OPEN_TASK.match(continuation) or DONE_TASK.match(continuation)):
                    break
                parts.append(continuation)
            return normalize(" ".join(parts))
    return None


def completed_task(before, after, reported="", forced="", lane=None, lanes=()):
    """Track the original task even when split or when the agent skipped a failed task."""
    def tasks(text, pattern):
        return {normalize(line) for line in text.splitlines() if pattern.match(line)}

    pending = tasks(before, OPEN_TASK)
    remaining = tasks(after, OPEN_TASK)
    checked = tasks(after, DONE_TASK) - tasks(before, DONE_TASK)
    # The queue counts as empty when every open task is reserved for a Claude session or waits on
    # a dependency: the agent was told to refill it (PROMPT.md), and the reserved tasks stay open.
    if set(eligible_tasks(before)):
        # A split ticks the original and the first subtask. Keep the original key so
        # failures and escalations are attributed to the same task across attempts.
        removed = pending - remaining
        if len(removed) != 1 or not removed <= checked:
            raise ValueError("Tick exactly one existing task and keep its first line unchanged.")
        task = next(iter(removed))
        if task not in eligible_tasks(before):
            raise ValueError("The completed task is reserved or has an open dependency.")
        if not forced and not in_lane(task, lane, lanes):
            raise ValueError("The completed task belongs to another agent's lane; take only the chosen task.")
    else:
        # PROMPT.md allows seeding an empty queue from the roadmap.
        if not pending <= remaining:
            raise ValueError("Leave the reserved tasks open when replenishing an empty queue.")
        if len(checked) != 1:
            raise ValueError("Tick one new task when replenishing an empty queue.")
        task = next(iter(checked))
    if forced and normalize(forced) != task:
        raise ValueError("The completed task differs from the escalated task.")
    report = normalize(reported)
    if reported and report not in checked and report != full_description(before, task):
        raise ValueError("TASK.txt must name the task just checked off in BACKLOG.md.")
    return task


def staged_task(base, out):
    def backlog(rev):
        return subprocess.check_output(
            ["git", "show", rev + ":docs/agent/BACKLOG.md"], encoding="utf-8")

    report = out / "TASK.txt"
    reported = report.read_text(encoding="utf-8").partition("\n")[0].strip() if report.exists() else ""
    return completed_task(backlog(base), backlog(""), reported, os.getenv("FORCED_TASK"),
                          os.getenv("AGENT_LANE"), parse_lanes(os.getenv("AGENT_LANES")))


def entries(text):
    """The backlog as blocks: a task with the indented lines under it, any other line alone."""
    blocks = []
    in_task = False
    for line in text.splitlines(keepends=True):
        if OPEN_TASK.match(line) or DONE_TASK.match(line):
            blocks.append(line)
            in_task = True
        elif in_task and line.strip() and line[0].isspace():
            blocks[-1] += line
        else:
            blocks.append(line)
            in_task = False
    return blocks


def merge_backlog(base, ours, theirs):
    """Main's backlog (`theirs`) with the change's own tasks put in. Git takes tasks that follow each
    other for one place, so a task ticked next to one that main added is a conflict to it. Raises
    ValueError when both sides changed the same task, or when the change did more than change
    tasks and add some."""
    base, ours, merged = entries(base), entries(ours), entries(theirs)

    def place(block):
        if merged.count(block) != 1 or base.count(block) != 1:
            raise ValueError("Main changed the same task.")
        return merged.index(block)

    def is_task(block):
        return bool(OPEN_TASK.match(block) or DONE_TASK.match(block))

    changes = difflib.SequenceMatcher(None, base, ours, autojunk=False).get_opcodes()
    for op, a, b, c, d in changes:
        if op == "equal":
            continue
        old, new = base[a:b], ours[c:d]
        if len(new) < len(old) or not all(map(is_task, old + new)):
            raise ValueError("The change is more than tasks changed and added.")
        if any(task_key(o.split("\n")[0]) != task_key(n.split("\n")[0]) for o, n in zip(old, new)):
            raise ValueError("The change moves or renames a task.")
        # New tasks follow the last one changed here, or else the block before them.
        if not old and a == 0:
            raise ValueError("Nothing says where the new tasks go.")
        at = None
        for o, n in zip(old, new):
            at = place(o)
            merged[at] = n
        if at is None:
            before = ours[c - 1]
            if not before.strip() or merged.count(before) != 1:
                raise ValueError("Nothing says where the new tasks go.")
            at = merged.index(before)
        added = new[len(old):]
        known = {task_key(m.split("\n")[0]) for m in merged if is_task(m)}
        if any(task_key(n.split("\n")[0]) in known for n in added):
            raise ValueError("Main has one of the new tasks.")
        merged[at + 1:at + 1] = added
    return "".join(merged)


def resolve_backlog():
    """Writes the merged backlog in the middle of a merge that stopped at it."""
    path = "docs/agent/BACKLOG.md"
    sides = [subprocess.check_output(["git", "show", f":{n}:{path}"], encoding="utf-8")
             for n in (1, 2, 3)]
    if any(s and not s.endswith("\n") for s in sides):
        raise ValueError("The backlog does not end its last line.")
    merged = merge_backlog(*sides)
    Path(path).write_text(merged, encoding="utf-8")


def verify_metadata(out):
    for name in ("PR_TITLE.txt", "PR_BODY.md"):
        value = (out / name).read_text(encoding="utf-8")
        if name == "PR_TITLE.txt":
            value = value.partition("\n")[0]
        if not value.strip():
            raise ValueError(name + " is empty.")


def labels(pr):
    return {l.get("name") for l in pr.get("labels") or [] if isinstance(l, dict)}


def pr_key(pr):
    # The last marker counts: publish.sh appends it after the agent-written PR text, which could
    # contain a forged one.
    keys = MARKER.findall(pr.get("body") or "")
    return keys[-1] if keys else None


def parse_time(s):
    try:
        return datetime.datetime.fromisoformat(str(s).replace("Z", "+00:00"))
    except ValueError:
        return None


def decide(backlog_text, prs, has_key, cap, now=None, lane=None, lanes=(), busy=(), max_busy=2):
    now = now or datetime.datetime.now(datetime.timezone.utc)
    busy = [b for b in busy if b.strip()]
    # An open agent PR is in flight too, also when its run ended without merging or closing it
    # (a publish job that timed out waiting for CI leaves the PR open).
    open_keys = {pr_key(p) for p in prs if isinstance(p, dict) and p.get("state") == "OPEN"}
    busy_keys = {task_key(b) for b in busy}
    busy += [t for t in (normalize(l) for l in backlog_text.splitlines() if OPEN_TASK.match(l))
             if task_key(t) in open_keys - busy_keys]
    if busy and len(busy) >= max_busy:
        return "idle", ""
    task = first_open_task(backlog_text, lane, lanes, busy + neighbours(backlog_text, busy))
    if not task and busy:
        # The lane's tasks are all being published, or an earlier run is refilling the queue:
        # wait rather than refill it again.
        return "idle", ""
    if not task and lane and len(lanes) > 1:
        # Nothing for this lane: the other lanes' tasks are theirs, and only the first lane refills an
        # empty queue, so parallel agents never do the same work.
        if first_open_task(backlog_text) or lane != lanes[0]:
            return "idle", ""
    if not task or not has_key or cap <= 0:
        return "deepseek", task or ""
    key = task_key(task)
    mine = [p for p in prs if isinstance(p, dict) and pr_key(p) == key]
    deepseek_failures = sum(
        1 for p in mine
        if p.get("state") == "CLOSED" and not p.get("mergedAt")
        and not labels(p) & {"claude", "conflict"})
    claude_tried = any("claude" in labels(p) for p in mine)
    day_ago = now - datetime.timedelta(hours=24)
    recent_claude = sum(
        1 for p in prs
        if isinstance(p, dict) and "claude" in labels(p)
        and (parse_time(p.get("createdAt")) or now) >= day_ago)
    if deepseek_failures >= FAILURES_BEFORE_ESCALATION and not claude_tried and recent_claude < cap:
        return "claude", task
    return "deepseek", task


def main(argv=None):
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    k = sub.add_parser("key")
    k.add_argument("text")
    v = sub.add_parser("verify")
    v.add_argument("base")
    v.add_argument("out", type=Path)
    sub.add_parser("merge-backlog")
    d = sub.add_parser("decide")
    d.add_argument("--backlog", required=True)
    d.add_argument("--prs", required=True)
    d.add_argument("--cap", type=int, default=3)
    d.add_argument("--has-key", default="false")
    d.add_argument("--lane", default="")
    d.add_argument("--lanes", default="")
    d.add_argument("--busy", default="")
    d.add_argument("--max-busy", type=int, default=2)
    args = ap.parse_args(argv)

    if args.cmd == "key":
        print(task_key(args.text))
        return 0
    if args.cmd == "verify":
        try:
            # Keep the actual task on stdout even if the PR description is missing.
            print(staged_task(args.base, args.out))
            verify_metadata(args.out)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            print(f"Incomplete change: {error}", file=sys.stderr)
            return 1
        return 0
    if args.cmd == "merge-backlog":
        try:
            resolve_backlog()
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            print(f"The backlog cannot be merged: {error}", file=sys.stderr)
            return 1
        return 0
    try:
        with open(args.backlog, encoding="utf-8") as f:
            backlog = f.read()
    except OSError:
        backlog = ""
    try:
        with open(args.prs, encoding="utf-8") as f:
            prs = json.load(f)
        if not isinstance(prs, list):
            prs = []
    except (OSError, ValueError):
        prs = []
    busy = []
    if args.busy:
        try:
            with open(args.busy, encoding="utf-8", errors="replace", newline="") as f:
                # Only newlines: the lines are written by agents, and other line breaks must not
                # turn one into several.
                busy = f.read().split("\n")
        except OSError:
            busy = []
    mode, task = decide(backlog, prs, args.has_key == "true", args.cap,
                        lane=args.lane or None, lanes=parse_lanes(args.lanes),
                        busy=busy, max_busy=args.max_busy)
    task = task.replace("\n", " ")[:500]
    lines = f"mode={mode}\ntask={task}\n"
    sys.stdout.write(lines)
    gh_out = os.environ.get("GITHUB_OUTPUT")
    if gh_out:
        with open(gh_out, "a", encoding="utf-8") as f:
            f.write(lines)
    return 0


if __name__ == "__main__":
    sys.exit(main())
