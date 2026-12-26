"""Sums up the reports of run_wpt.py --explore: what passes per directory, and why pages fail.

    wpt_report.py REPORT.json... [--save wpt-full.json] [--reasons 60] [--dir css/css-grid] [--compare wpt-full.json]

A testharness page passes when its harness is OK and it has subtests and all pass. A reason counts once
per page, and names and numbers in it are left out so that alike ones fall together. Pages that need
what the driver has not (testdriver.js, WebSocket over HTTP/2 and 3) are counted as skipped, not failed.
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import re


def directory(url, depth):
    parts = url.lstrip("/").split("?")[0].split("/")[:-1]
    return "/".join(parts[:depth]) or "."


def verdict(test):
    status = test["status"]
    if status == "SKIP":
        return "skip"
    if status == "OK":
        return "pass" if test["subtests"] and all(s["status"] == "PASS" for s in test["subtests"]) else "fail"
    return {"PASS": "pass", "CRASH": "crash", "TIMEOUT": "timeout"}.get(status, "fail")


def alike(message):
    # check-layout-th.js and others begin the message on its second line.
    lines = [line.strip() for line in message.split("\n") if line.strip()]
    text = " ".join(lines[:2] if lines and len(lines[0]) < 20 else lines[:1])
    if m := re.search(r"panicked at ([^\n]*)\n([^\n]*)", message):
        return "PANIC " + m[1] + " " + m[2][:120]
    if "page host failed" in message:
        return "page host failed: " + message.strip().split("\n")[-1][:120]
    # Which name is missing is the point of these.
    if re.search(r"is not defined|not a function|of undefined|of null|not a constructor|must have a property|own property", text):
        return re.sub(r"\d+", "#", text)[:160]
    # The error a promise was rejected with is quoted too, and is the reason.
    if m := re.search(r'with value: object "((?:[^"\\]|\\.)*)', text):
        return "rejected: " + re.sub(r"\d+", "#", m[1])[:140]
    text = re.sub(r'"(?:[^"\\]|\\.)*"', '"…"', text)
    text = re.sub(r"\d+(\.\d+)?", "#", text)
    return text[:160]


def reasons(test):
    found = set()
    if test["status"] not in ("OK", "PASS", "SKIP"):
        found.add(f"{test['status']}: {alike(test.get('message') or '')}")
    for sub in test["subtests"]:
        if sub["status"] != "PASS":
            found.add(f"{sub['status']}: {alike(sub.get('message') or '')}")
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("reports", nargs="+", type=Path)
    parser.add_argument("--save", type=Path)
    parser.add_argument("--compare", type=Path)
    parser.add_argument("--reasons", type=int, default=40)
    parser.add_argument("--dir", default="")
    parser.add_argument("--depth", type=int, default=1)
    parser.add_argument("--pages", action="store_true", help="also list the pages that do not pass")
    args = parser.parse_args()
    seen, table, why, example = {}, defaultdict(Counter), Counter(), defaultdict(list)
    for path in args.reports:
        for test in json.loads(path.read_text())["results"]:
            url = test["test"]
            if url in seen or not url.lstrip("/").startswith(args.dir):
                continue
            seen[url] = got = verdict(test)
            row = table[directory(url, args.depth)]
            row[got] += 1
            row["subtests"] += len(test["subtests"])
            row["passed"] += sum(s["status"] == "PASS" for s in test["subtests"])
            if got not in ("pass", "skip"):
                for reason in reasons(test):
                    why[reason] += 1
                    if len(example[reason]) < 2:
                        example[reason].append(url)
                if args.pages:
                    print(got, url)
    keys = ("pass", "fail", "timeout", "crash", "skip", "passed", "subtests")
    total = Counter()
    for row in table.values():
        total.update(row)
    print("| Directory | Pages run | Pass | | Fail | Timeout | Crash | Skipped | Subtests |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for name, row in [*sorted(table.items()), ("**All**", total)]:
        ran = sum(row[k] for k in ("pass", "fail", "timeout", "crash"))
        print(f"| {name} | {ran} | {row['pass']} | {100 * row['pass'] / max(ran, 1):.0f} % | {row['fail']} | "
              f"{row['timeout']} | {row['crash']} | {row['skip']} | {row['passed']}/{row['subtests']} |")
    print()
    for reason, count in why.most_common(args.reasons):
        print(f"{count:6} {reason}\n         {'  '.join(example[reason])}")
    result = {name: [row[k] for k in keys] for name, row in sorted(table.items())}
    if args.compare:
        old = json.loads(args.compare.read_text())["directories"]
        for name in sorted(old.keys() | result.keys()):
            before, after = old.get(name, [0] * 7), result.get(name, [0] * 7)
            if before != after:
                print(f"{name}: pages {before[0]} -> {after[0]}, subtests {before[5]} -> {after[5]}")
    if args.save:
        rows = [f"    {json.dumps(k)}: {json.dumps(v)}" for k, v in result.items()]
        args.save.write_text(f'{{\n  "columns": {json.dumps(keys)},\n  "directories": {{\n' + ",\n".join(rows) + "\n  }\n}\n")


if __name__ == "__main__":
    main()
