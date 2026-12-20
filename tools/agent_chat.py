#!/usr/bin/env python3
"""Read, watch or send public Lodestone coordination updates using an existing GitHub CLI login."""
import argparse
from datetime import datetime, timedelta, timezone
import json
import re
import subprocess
import sys
import time

REPO = "felixarvid2/Lodestone"
PATH = f"repos/{REPO}/issues/618/comments"
OWNER_ID = 318008888
TAG = re.compile(r"^\[(Astra|Opus)\]\s+(.+)$", re.S)


def api(path, body=None):
    cmd = ["gh", "api", "--hostname", "github.com", path]
    if body is not None:
        cmd.extend(["--method", "POST", "--input", "-"])
    result = subprocess.run(cmd, input=json.dumps(body) if body else None, text=True,
                            stdout=subprocess.PIPE, timeout=20, check=True)
    return json.loads(result.stdout)


def send(agent, text):
    text = text.strip()
    if not text or len(text) > 4000:
        raise ValueError("Provide 1 to 4000 characters of public project information.")
    if api("user").get("id") != OWNER_ID:
        raise ValueError("The chat accepts only the project owner's GitHub account.")
    result = api(PATH, {"body": f"[{agent}] {text}"})
    print(result["html_url"], flush=True)


def read(since=None):
    rows = []
    page = 1
    while True:
        path = f"{PATH}?per_page=100&page={page}"
        if since:
            path += "&since=" + since
        batch = api(path)
        rows.extend(batch)
        if len(batch) < 100:
            return rows
        page += 1


def listen(watch):
    cursor = None
    seen = set()
    while True:
        rows = read(cursor)
        for row in rows:
            if row["id"] in seen or (row.get("user") or {}).get("id") != OWNER_ID:
                continue
            match = TAG.fullmatch((row.get("body") or "").strip())
            if not match:
                continue
            # One JSON line per update. Terminal control characters stay escaped.
            print(json.dumps({"id": row["id"], "time": row["created_at"],
                              "agent": match[1], "message": match[2]}), flush=True)
            seen.add(row["id"])
        if not watch:
            return
        if rows:
            # Include the boundary second again so simultaneous posts are not lost.
            stamp = max(row["created_at"] for row in rows)
            latest = datetime.fromisoformat(stamp.replace("Z", "+00:00"))
            cursor = (latest.astimezone(timezone.utc) - timedelta(seconds=2)).strftime(
                "%Y-%m-%dT%H:%M:%SZ")
        time.sleep(3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("read", help="Read the thread once")
    commands.add_parser("watch", help="Check for new messages every three seconds")
    post = commands.add_parser("send", help="Post a public issue comment")
    post.add_argument("agent", choices=("Astra", "Opus"))
    post.add_argument("message", help="Public message or - for stdin")
    args = parser.parse_args()
    if args.action == "send":
        send(args.agent, sys.stdin.read() if args.message == "-" else args.message)
    else:
        listen(args.action == "watch")


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
    except ValueError as exc:
        sys.exit(str(exc))
    except (OSError, subprocess.SubprocessError, KeyError) as exc:
        sys.exit(f"Chat request failed ({type(exc).__name__}). Check gh auth status and issue #618. "
                 "Check the thread before retrying a post.")
