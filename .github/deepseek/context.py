#!/usr/bin/env python3
"""Builds the context files the agent reads before a run, from closed and merged agent PRs.

    context.py failures PRS.json      recent-failures.md: agent PRs closed without merging
    context.py claude-fixes PRS.json  claude-fixes.md: agent changes the review rejected and Claude
                                      fixed (label claude-fixed), with the review's findings,
                                      Claude's notes and Claude's own diff

PRS.json is `gh pr list --json number,title,body,state,mergedAt,labels`. The PR bodies are written
by publish.sh around text the agent and Claude wrote, so every section is found from its last
heading (agent text comes first and could forge one) and cut to a fixed size. The output is data
for the agent, not instructions.
"""
import json
import re
import sys

SEPARATOR = "\n---\nAutomated change by the "
REVIEW = "\n## Claude review\n"
FIRST = "### First review\n"
SECOND = "\n### After Claude fixed the blocking issues\n"
CHANGED = "\n## What Claude changed after the review\n"
CHECKS = "Agent job checks:"
MARKER = re.compile(r"\n*<!-- agent-task: [0-9a-f]{16} -->\s*$")
FIXES_HEADING = re.compile(r"^#+ *Fixes after review\b.*$", re.M | re.I)
FENCE = re.compile(r"^(`{3,})[^`\n]*\n(.*)\n\1\n?(.*)$", re.S)


def cut(text, limit):
    text = text.strip()
    if len(text) <= limit:
        return text
    return text[:limit].rsplit("\n", 1)[0] + "\n(cut)"


def fenced(text, info=""):
    fence = "```"
    while fence in text:
        fence += "`"
    return f"{fence}{info}\n{text}\n{fence}"


def parts(body):
    """(agent text, the part publish.sh wrote) of a PR body; the marker is dropped."""
    body = MARKER.sub("", (body or "").replace("\r\n", "\n"))
    at = body.rfind(SEPARATOR)
    if at < 0:
        return body, ""
    return body[:at], body[at + len(SEPARATOR):]


def after(text, heading):
    at = text.rfind(heading)
    return None if at < 0 else text[at + len(heading):]


def review_of(tail):
    """The review section of the publish.sh part, without Claude's diff."""
    at = tail.rfind(CHANGED)
    review = after(tail[:at] if at >= 0 else tail, REVIEW)
    return (review or "").strip()


def outcome(pr):
    if pr.get("mergedAt"):
        return "merged after Claude's fix"
    if (pr.get("state") or "").upper() == "OPEN":
        return "still open, not judged yet"
    if "conflict" in labels(pr):
        return "closed: conflicted with main, so the fix itself was not judged"
    return "not merged: Claude's fix was rejected too or failed CI, so it is no model either"


def labels(pr):
    return {l.get("name") for l in pr.get("labels") or [] if isinstance(l, dict)}


def failure(pr):
    agent, tail = parts(pr.get("body"))
    review = review_of(tail)
    checks = tail[tail.find(CHECKS):] if CHECKS in tail else ""
    at = checks.rfind(REVIEW)
    checks = checks[:at] if at >= 0 else checks
    out = [f"## {pr.get('title', '')}", "", cut(agent, 800)]
    if checks.strip():
        out += ["", "### Checks", "", cut(checks, 1500)]
    if review:
        out += ["", "### Review", "", cut(review, 2000)]
    return "\n".join(out) + "\n"


def claude_fix(pr):
    agent, tail = parts(pr.get("body"))
    review = review_of(tail)
    first = review
    if FIRST in review:
        first = review[review.find(FIRST) + len(FIRST):]
        at = first.rfind(SECOND)
        first = first[:at] if at >= 0 else first
    notes = ""
    found = list(FIXES_HEADING.finditer(agent))
    if found:
        notes = agent[found[-1].end():]
    diff = after(tail, CHANGED)
    out = [f"## {pr.get('title', '')} ({outcome(pr)})", "",
           "### What the review found in the agent's change", "",
           cut(first, 3000) or "(No review text.)"]
    if notes.strip():
        out += ["", "### Claude's notes on its fixes", "", cut(notes, 1500)]
    if diff is not None:
        match = FENCE.match(diff.strip() + "\n")
        body = match.group(2) if match else diff.strip()
        out += ["", "### What Claude changed after the review", "",
                fenced(cut(body, 6000), "diff")]
    return "\n".join(out) + "\n"


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 2 or argv[0] not in ("failures", "claude-fixes"):
        print(__doc__, file=sys.stderr)
        return 2
    with open(argv[1], encoding="utf-8") as f:
        prs = json.load(f)
    if argv[0] == "failures":
        entries = [failure(p) for p in prs
                   if not p.get("mergedAt") and "conflict" not in labels(p)][:15]
    else:
        entries = [claude_fix(p) for p in prs if "claude-fixed" in labels(p)][:5]
    sys.stdout.write("\n".join(entries))
    return 0


if __name__ == "__main__":
    sys.exit(main())
