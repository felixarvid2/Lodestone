"""Validate the complete selected inventory and compare per-URL WPT floors."""
from collections import Counter
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = HERE / "wpt.json"
SELECTION = HERE / "wpt.txt"


def summarize(report, expected):
    if report["run_info"]["product"] != "lodestone":
        raise SystemExit("wrong WPT product")
    results = {}
    pages, subs = Counter(), Counter()
    for test in report["results"]:
        path, status = test["test"], test["status"]
        if path in results or status not in {"OK", "ERROR", "TIMEOUT", "PASS", "FAIL"}:
            raise SystemExit(f"duplicate or invalid result: {path} {status}")
        if "Exception in TestExecutor" in (test.get("message") or ""):
            raise SystemExit(f"executor failed: {path}")
        counts = Counter(item["status"] for item in test["subtests"])
        if set(counts) - {"PASS", "FAIL", "TIMEOUT", "NOTRUN", "PRECONDITION_FAILED"}:
            raise SystemExit(f"invalid subtest result: {path}")
        results[path] = [status, counts["PASS"], counts.total()]
        pages[status] += 1
        subs.update(counts)
    if not results or set(results) != expected:
        raise SystemExit(f"wrong WPT inventory: {sorted(set(results) ^ expected)}")
    print(f"WPT pages: {pages}\nWPT subtests: {subs}")
    return results


def check(results, previous):
    if results.keys() != previous.keys():
        raise SystemExit("WPT selection changed")
    problems = []
    for path, (status, passed, total) in results.items():
        old, minimum, size = previous[path]
        if (status != old and (old in ("OK", "PASS") or status not in ("OK", "PASS"))
                or passed < minimum or total < size):
            problems.append(f"{path}: {previous[path]} -> {results[path]}")
    if problems:
        raise SystemExit("\n".join(sorted(problems)))


def verify(output, revision, record):
    paths = SELECTION.read_text().splitlines()
    if len(set(paths)) != len(paths):
        raise SystemExit("duplicate WPT URL")
    results = summarize(json.loads(output.read_text()), set(paths))
    if record:
        rows = [f"    {json.dumps(k)}: {json.dumps(results[k])}" for k in sorted(results)]
        BASE.write_text('{' + f'\n  "revision": "{revision}",\n  "tests": {{\n'
                        + ',\n'.join(rows) + '\n  }\n}\n')
    else:
        previous = json.loads(BASE.read_text())
        if previous["revision"] != revision:
            raise SystemExit("WPT revision changed")
        check(results, previous["tests"])
