#!/usr/bin/env python3
"""Chooses who runs the next agent task: DeepSeek (default) or Claude (escalation).

The next task is the first unchecked one (`- [ ] ...`) that is not marked `(claimed: claude)` or
`(claude session)`, and that is not marked `(after: NAME)` while some unchecked task is still marked
`(tag: NAME)` (a dependency: the bindings wait for the JavaScript foundation).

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
  choose.py decide --backlog BACKLOG.md --prs prs.json [--cap N] [--has-key true|false]
      Print `mode=deepseek|claude` and `task=...` lines (also appended to $GITHUB_OUTPUT).
      prs.json is `gh pr list --label deepseek --state all --json
      number,state,mergedAt,labels,body,createdAt`.
"""

import argparse
import datetime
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


def first_open_task(backlog_text):
    return next(eligible_tasks(backlog_text), None)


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


def completed_task(before, after, reported="", forced=""):
    """Track the original task even when split or when the agent skipped a failed task."""
    def tasks(text, pattern):
        return {normalize(line) for line in text.splitlines() if pattern.match(line)}

    pending = tasks(before, OPEN_TASK)
    remaining = tasks(after, OPEN_TASK)
    checked = tasks(after, DONE_TASK) - tasks(before, DONE_TASK)
    if pending:
        # A split ticks the original and the first subtask. Keep the original key so
        # failures and escalations are attributed to the same task across attempts.
        removed = pending - remaining
        if len(removed) != 1 or not removed <= checked:
            raise ValueError("Tick exactly one existing task and keep its first line unchanged.")
        task = next(iter(removed))
        if task not in eligible_tasks(before):
            raise ValueError("The completed task is reserved or has an open dependency.")
    else:
        # PROMPT.md allows seeding a completely empty queue from the roadmap.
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
    return completed_task(backlog(base), backlog(""), reported, os.getenv("FORCED_TASK"))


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


def decide(backlog_text, prs, has_key, cap, now=None):
    now = now or datetime.datetime.now(datetime.timezone.utc)
    task = first_open_task(backlog_text)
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
    d = sub.add_parser("decide")
    d.add_argument("--backlog", required=True)
    d.add_argument("--prs", required=True)
    d.add_argument("--cap", type=int, default=3)
    d.add_argument("--has-key", default="false")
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
    mode, task = decide(backlog, prs, args.has_key == "true", args.cap)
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
