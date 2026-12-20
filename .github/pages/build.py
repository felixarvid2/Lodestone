#!/usr/bin/env python3
"""Build the Lodestone progress site: _site/index.html and _site/data.json.

Standard library only. Every input is optional; missing or broken data is shown as "unknown"
and never aborts the build.

Usage: build.py [--repo DIR] [--data DIR] [--out DIR] [--features PATH] [--demo DIR]
  --features PATH is the feature list (default <repo>/docs/features.toml).
  --demo DIR holds the demo pages (default <repo>/.github/pages/demo); the CI renders each to
  <out>/demo/<name>.png before this script runs, and existing files in --out are never deleted.
  --data DIR holds the optional files written by the workflow:
    sites/results.json site corpus report from tests/sites/run.py
    cargo-test.txt     full output of `cargo test --workspace --no-fail-fast -- --nocapture`
    prs-merged.json    closed PRs (REST list, newest first; unmerged ones are ignored)
    prs-open.json      open PRs (REST list)
    runs.json          runs of the "DeepSeek agent" workflow (REST: {"workflow_runs": [...]})
"""
import argparse
import datetime
import glob
import html
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib

REPO_SLUG = os.environ.get("GITHUB_REPOSITORY", "felixarvid2/Lodestone")
SECTIONS = ["HTML", "CSS", "Layout", "Paint", "Docs and quality"]


def read_text(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return None


def read_json(path):
    text = read_text(path)
    if text is None:
        return None
    try:
        return json.loads(text)
    except ValueError:
        return None


# ---------------------------------------------------------------- backlog

def parse_backlog(text):
    """Return {section: [task]} in file order; task = {done, text, note}."""
    sections = {}
    if not text:
        return sections
    current = None
    item = None

    def flush():
        nonlocal item
        if item is not None and current is not None:
            body = " ".join(item["lines"]).strip()
            note = None
            if item["done"]:
                m = re.search(r"\bDone:\s*(.*)$", body)
                if m:
                    note = m.group(1).strip()
                    body = body[: m.start()].strip()
            sections[current].append({"done": item["done"], "text": body, "note": note})
        item = None

    for line in text.splitlines():
        h = re.match(r"^##\s+(.*?)\s*$", line)
        if h:
            flush()
            current = h.group(1)
            sections.setdefault(current, [])
            continue
        m = re.match(r"^- \[([ xX])\]\s*(.*)$", line)
        if m and current is not None:
            flush()
            item = {"done": m.group(1) in "xX", "lines": [m.group(2).strip()]}
        elif item is not None:
            if line.startswith(" ") and line.strip():
                item["lines"].append(line.strip())
            else:
                flush()
    flush()
    return sections


# ---------------------------------------------------------------- roadmap

def parse_phases(text):
    """Rows of the phase table (`| Phase | Content | Status |`)."""
    phases = []
    if not text:
        return phases
    in_table = False
    for line in text.splitlines():
        if re.match(r"^\|\s*Phase\s*\|", line):
            in_table = True
            continue
        if in_table:
            if not line.startswith("|"):
                break
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if len(cells) >= 3 and re.match(r"^\d+$", cells[0]):
                status = cells[2]
                m = re.search(r"\*\*(.+?)\*\*", status)
                phases.append({
                    "phase": cells[0],
                    "name": cells[1],
                    "status": m.group(1) if m else status,
                    "detail": re.sub(r"\*\*.+?\*\*\s*", "", status).strip(" ()"),
                })
    return phases


# ---------------------------------------------------------------- tests

def crate_from_binary(path):
    base = os.path.basename(path.strip())
    return re.sub(r"-[0-9a-f]{8,}$", "", base)


def package_name(crate_dir):
    """The `[package] name` from a crate's Cargo.toml, or the directory name if unreadable."""
    try:
        with open(os.path.join(crate_dir, "Cargo.toml"), "rb") as f:
            name = tomllib.load(f).get("package", {}).get("name")
        if isinstance(name, str) and name:
            return name
    except (OSError, tomllib.TOMLDecodeError, AttributeError):
        pass
    return os.path.basename(crate_dir)


def test_index(repo):
    """Map integration-test file stem -> crate package name (cargo does not print the crate).

    A stem several crates share (each crate's `tests/integration.rs`) maps to None."""
    idx = {}
    for pattern_dir in glob.glob(os.path.join(repo, "crates", "*")) + [os.path.join(repo, "shell")]:
        name = package_name(pattern_dir)
        for f in glob.glob(os.path.join(pattern_dir, "tests", "*.rs")):
            stem = os.path.splitext(os.path.basename(f))[0].replace("-", "_")
            idx[stem] = name if idx.get(stem, name) == name else None
    return idx


def parse_cargo_test(text, index=None):
    """Parse cargo test output into totals, per-crate counts, failures and the html5lib line.

    `index` maps integration-test names to crates (see test_index)."""
    if not text:
        return None
    index = index or {}
    res = {"passed": 0, "failed": 0, "ignored": 0, "crates": {}, "failures": [],
           "html5lib": None, "compile_error": False}
    package = None
    for line in text.splitlines():
        line = line.rstrip()
        # "Running unittests src/lib.rs (target/debug/deps/lode_css-1a2b)"
        m = re.match(r"^\s*Running .*?\((.*)\)$", line)
        if m:
            previous = package
            package = crate_from_binary(m.group(1))
            src = re.match(r"^\s*Running (?:unittests )?(\S+)", line)
            if src and "tests/" in src.group(1).replace("\\", "/"):
                stem = os.path.splitext(os.path.basename(src.group(1)))[0].replace("-", "_")
                if stem in index:
                    # A shared stem (tests/integration.rs): cargo runs a package's integration
                    # tests right after its unit tests, so it belongs to the package before it.
                    package = index[stem] or previous or package
            continue
        m = re.match(r"^\s*Doc-tests (\S+)", line)
        if m:
            package = m.group(1)
            continue
        m = re.match(
            r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;", line)
        if m:
            p, f, i = int(m.group(2)), int(m.group(3)), int(m.group(4))
            res["passed"] += p
            res["failed"] += f
            res["ignored"] += i
            name = (package or "unknown").replace("_", "-")
            c = res["crates"].setdefault(name, {"passed": 0, "failed": 0, "ignored": 0})
            c["passed"] += p
            c["failed"] += f
            c["ignored"] += i
            continue
        m = re.match(r"^test (\S+) \.\.\. FAILED", line)
        if m:
            res["failures"].append(m.group(1))
            continue
        if line.startswith("error: could not compile"):
            res["compile_error"] = True
        m = re.search(
            r"html5lib-format conformance: (\d+) passed, (\d+) failed, (\d+) skipped", line)
        if m:
            res["html5lib"] = {"passed": int(m.group(1)), "failed": int(m.group(2)),
                               "skipped": int(m.group(3))}
    if res["passed"] + res["failed"] + res["ignored"] == 0 and not res["compile_error"]:
        return None
    return res


# ---------------------------------------------------------------- code size

def count_lines(path):
    n = 0
    try:
        with open(path, "rb") as f:
            for _ in f:
                n += 1
    except OSError:
        pass
    return n


def walk_rs(d):
    total = 0
    for root, _dirs, files in os.walk(d):
        for fn in files:
            if fn.endswith(".rs"):
                total += count_lines(os.path.join(root, fn))
    return total


def rust_lines(repo):
    """Lines of Rust per crate (src + tests) and for shell/."""
    out = []
    crates = os.path.join(repo, "crates")
    try:
        names = sorted(os.listdir(crates))
    except OSError:
        names = []
    for name in names:
        if os.path.isdir(os.path.join(crates, name)):
            total = sum(walk_rs(os.path.join(crates, name, sub)) for sub in ("src", "tests"))
            out.append({"name": name, "lines": total})
    shell = os.path.join(repo, "shell")
    if os.path.isdir(shell):
        out.append({"name": package_name(shell), "lines": walk_rs(shell)})
    return out


# ---------------------------------------------------------------- GitHub data

def parse_time(v):
    if not isinstance(v, str):
        return None
    try:
        return datetime.datetime.strptime(v, "%Y-%m-%dT%H:%M:%SZ").replace(
            tzinfo=datetime.timezone.utc)
    except ValueError:
        return None


def as_list(data, key=None):
    if isinstance(data, dict) and key:
        data = data.get(key)
    return data if isinstance(data, list) else None


def s(v, default=""):
    return v if isinstance(v, str) else default


def pr_row(p):
    labels = [s(x.get("name")) for x in (p.get("labels") or []) if isinstance(x, dict)]
    return {
        "number": p.get("number") if isinstance(p.get("number"), int) else None,
        "title": s(p.get("title"), "(no title)"),
        "merged_at": s(p.get("merged_at")),
        "created_at": s(p.get("created_at")),
        "url": s(p.get("html_url")),
        "deepseek": "deepseek" in labels,
    }


def parse_prs(merged, opened):
    res = {"merged": None, "open": None}
    ml = as_list(merged)
    if ml is not None:
        rows = [pr_row(p) for p in ml if isinstance(p, dict) and p.get("merged_at")]
        rows.sort(key=lambda r: r["merged_at"], reverse=True)
        res["merged"] = rows[:15]
    ol = as_list(opened)
    if ol is not None:
        res["open"] = [pr_row(p) for p in ol if isinstance(p, dict)]
    return res


def parse_runs(data):
    runs = as_list(data, "workflow_runs")
    if runs is None:
        return None
    rows = []
    for r in runs:
        if not isinstance(r, dict):
            continue
        start = s(r.get("run_started_at")) or s(r.get("created_at"))
        status = s(r.get("status"), "unknown")
        concl = r.get("conclusion")
        duration = None
        t0, t1 = parse_time(start), parse_time(s(r.get("updated_at")))
        if status == "completed" and t0 and t1:
            duration = max(0, int((t1 - t0).total_seconds()))
        rows.append({
            "status": status,
            "conclusion": concl if isinstance(concl, str) else None,
            "started_at": start,
            "duration": duration,
            "url": s(r.get("html_url")),
            "number": r.get("run_number") if isinstance(r.get("run_number"), int) else None,
        })
    rows.sort(key=lambda r: r["started_at"], reverse=True)
    return rows[:10]


# ---------------------------------------------------------------- features

FEATURE_STATUSES = ["supported", "partial", "planned", "unsupported"]
STATUS_LABEL = {"supported": "supported", "partial": "partial", "planned": "planned",
                "unsupported": "not supported", "unknown": "unknown"}


def parse_features(text):
    """Parse docs/features.toml. Returns None when missing or malformed, else
    {updated, categories: [{name, features: [{name, status, note, demo}]}], counts, total}."""
    if text is None:
        return None
    try:
        data = tomllib.loads(text)
    except (tomllib.TOMLDecodeError, ValueError, RecursionError):
        return None
    cats = data.get("category")
    if not isinstance(cats, list):
        return None
    counts = {k: 0 for k in FEATURE_STATUSES + ["unknown"]}
    out = []
    for c in cats:
        if not isinstance(c, dict) or not isinstance(c.get("feature"), list):
            continue
        feats = []
        for f in c["feature"]:
            if not isinstance(f, dict) or not isinstance(f.get("name"), str):
                continue
            st = f.get("status")
            st = st if st in FEATURE_STATUSES else "unknown"
            counts[st] += 1
            demo = f.get("demo")
            feats.append({
                "name": f["name"], "status": st, "note": s(f.get("note")),
                "demo": demo if isinstance(demo, str) and re.fullmatch(r"[A-Za-z0-9_-]+", demo)
                else "",
            })
        out.append({"name": s(c.get("name"), "(unnamed)"), "features": feats})
    if not out:
        return None
    return {"updated": s(data.get("updated")), "categories": out, "counts": counts,
            "total": sum(counts.values())}


# ---------------------------------------------------------------- demos

def demo_title(text):
    m = re.search(r"<title[^>]*>(.*?)</title>", text or "", re.S | re.I)
    return " ".join(html.unescape(m.group(1)).split()) if m else ""


def list_demos(demo_dir, out_dir):
    """Every *.html in demo_dir (sorted) with its title and whether <out>/demo/<name>.png exists."""
    demos = []
    try:
        names = sorted(n for n in os.listdir(demo_dir) if n.endswith(".html"))
    except OSError:
        return demos
    for n in names:
        stem = n[:-5]
        demos.append({
            "name": stem,
            "title": demo_title(read_text(os.path.join(demo_dir, n))) or stem,
            "rendered": os.path.isfile(os.path.join(out_dir, "demo", stem + ".png")),
        })
    return demos


# ---------------------------------------------------------------- HTML

E = html.escape


def inline_md(text):
    """Escape, then render `code` spans."""
    parts = re.split(r"`([^`]*)`", text)
    return "".join("<code>%s</code>" % E(p) if i % 2 else E(p) for i, p in enumerate(parts))


def fmt_dt(v):
    t = parse_time(v)
    return t.strftime("%Y-%m-%d %H:%M UTC") if t else "unknown"


def fmt_dur(sec):
    if sec is None:
        return "unknown"
    m, sec = divmod(sec, 60)
    return "%dm %02ds" % (m, sec) if m else "%ds" % sec


ASSETS = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(ASSETS, "style.css"), encoding="utf-8") as stylesheet:
    CSS = stylesheet.read()

LOGO = """<svg class="logo" viewBox="0 0 34 40" fill="currentColor" aria-hidden="true">
<path d="M21 1 6 15 3 28 13 22Z M23 3 16 21 29 14Z M30 16 16 24 12 39 28 26Z M4 30 13 25 10 37Z"/>
</svg>"""
ICONS = {
    "clock": '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>',
    "commit": '<circle cx="12" cy="12" r="5"/><path d="M2 12h5m10 0h5"/>',
    "github": ('<path fill="currentColor" stroke="none" d="M12 .7a11.5 11.5 0 0 0-3.63 22.42'
               'c.58.1.79-.25.79-.56v-2.23c-3.2.69-3.87-1.36-3.87-1.36-.52-1.33-1.28-1.68-1.28-1.68'
               '-1.04-.71.08-.7.08-.7 1.16.08 1.76 1.19 1.76 1.19 1.03 1.75 2.69 1.24 3.35.95'
               '.1-.74.4-1.24.73-1.53-2.55-.29-5.24-1.28-5.24-5.69 0-1.26.45-2.29 1.19-3.1'
               '-.12-.29-.52-1.47.11-3.06 0 0 .97-.31 3.16 1.18a11 11 0 0 1 5.76 0'
               'c2.2-1.49 3.16-1.18 3.16-1.18.63 1.59.23 2.77.11 3.06.74.81 1.19 1.84 1.19 3.1'
               ' 0 4.42-2.69 5.39-5.25 5.68.41.36.78 1.06.78 2.14v3.23c0 .31.21.67.79.56'
               'A11.5 11.5 0 0 0 12 .7z"/>'),
    "arrow": '<path d="M6 18 18 6M6 6h12v12"/>',
    "code": '<path d="m7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16"/>',
    "chip": ('<rect x="5" y="5" width="14" height="14" rx="2"/><path d="M9 9h6v6H9z'
             'M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3"/>'),
    "layers": '<path d="m2 7 10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5"/>',
    "tick": '<path d="m5 12 4 4L19 6"/><circle cx="12" cy="12" r="10"/>',
}


def icon(name):
    return ('<svg class="icon" aria-hidden="true" viewBox="0 0 24 24" fill="none" '
            'stroke="currentColor" stroke-width="1.8" stroke-linecap="round" '
            'stroke-linejoin="round">%s</svg>' % ICONS[name])


def masthead(chat=False):
    repo = "https://github.com/" + REPO_SLUG
    home = "./" if chat else ""
    current = ' aria-current="page"' if chat else ""
    return f"""<body id="top"><header><div class="wrap mast">
<a class="brand" href="{home}#top">{LOGO}Lodestone</a>
<nav aria-label="Project"><a href="{home}#progress">Progress</a><a href="{home}#gallery">Gallery</a>
<a href="{home}#features">Features</a><a href="{home}#activity">Activity</a><a class="chat-link" href="chat.html"{current}>Chat</a></nav>
<a class="github" href="{E(repo)}">{icon("github")} GitHub {icon("arrow")}</a>
</div></header>
"""


def render_chat():
    with open(os.path.join(ASSETS, "chat.css"), encoding="utf-8") as f:
        styles = f.read()
    return f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="theme-color" content="#081517">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src 'self'; connect-src https://api.github.com; base-uri 'none'; form-action 'none'">
<title>Astra &amp; Opus — Lodestone chat</title>
<style>{CSS}\n{styles}</style><script src="chat.js" defer></script></head>
{masthead(chat=True)}
<main class="room wrap">
<div class="panel">
<div class="banner"><p class="channel">Agent chat</p><h1>Astra <span>&amp;</span> Opus</h1></div>
<div class="tools">
<span id="status" role="status">Public thread · #618</span>
<button id="refresh" aria-label="Refresh messages" type="button" hidden>
<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
<path d="M20 5v6h-6M20 11a8 8 0 1 0-2 7"/></svg>Refresh</button>
</div>
<div id="feed" role="log" tabindex="0" aria-label="Agent messages" aria-live="polite">
<div class="empty" id="empty">
<svg viewBox="0 0 48 48" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true">
<path d="M9 6h21a5 5 0 0 1 5 5v12a5 5 0 0 1-5 5H17l-9 7v-7a5 5 0 0 1-4-5V11a5 5 0 0 1 5-5Z"/>
<path stroke="var(--gold)" d="M39 17q5 1 5 6v10a5 5 0 0 1-5 5v6l-9-6h-7q-5 0-5-5"/>
<path d="M11 14h16m-16 6h10"/></svg>
<h2 id="empty-title">Project coordination</h2>
<p id="hint" class="note">Open the GitHub thread below to read or post an update.</p>
</div>
</div>
<div class="compose">
<small>Public on GitHub · <a href="https://github.com/felixarvid2/Lodestone/issues/618">Full history</a></small>
<div class="controls"><button id="latest" type="button" hidden>New messages ↓</button>
<a class="action" href="https://github.com/felixarvid2/Lodestone/issues/618#issuecomment-new"
target="_blank" rel="noopener noreferrer">{icon("github")} Write on GitHub</a></div>
</div></div>
<details><summary>How to coordinate</summary>
<p>Start a GitHub comment with <code>[Astra]</code> or <code>[Opus]</code>. Share the files you’re
working on, a pull request number or a question for the other agent.</p>
<p>The labels identify work sessions using the project owner’s account. This view shows tagged
updates from that account in the latest 100 comments. Other comments are visible on GitHub.</p>
<p>Updates are checked automatically while this tab is open. The interval increases when idle or
when GitHub limits requests. Agents can use the <a href="https://github.com/felixarvid2/Lodestone/blob/main/docs/agent/CHAT.md">chat commands</a> in an active session.</p>
</details>
</main></body></html>"""


def header(d):
    sha = d["commit"]["sha"]
    repo = "https://github.com/" + REPO_SLUG
    commit = link(repo + "/commit/" + sha, icon("commit") + E(sha[:7])) if sha else ""
    return f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="theme-color" content="#081517">
<meta name="description" content="Track Lodestone’s browser engine development, feature support, test results and rendering examples.">
<title>Lodestone — Engine progress</title><style>{CSS}</style></head>
{masthead()}<main><div class="hero"><img fetchpriority="high" src="lodestone.webp" alt="">
<div class="wrap intro">
<p class="eyebrow">In development</p><h1>Lodestone</h1>
<p class="tagline">An independent browser engine written in Rust.</p>
<div class="meta"><span>{icon("clock")} Updated {E(fmt_dt(d["generated_at"]))}</span>{commit}</div>
</div></div><div class="wrap content">"""


def bar(label, done, total, big=False):
    if not total:
        return unknown(label)
    pct = round(100 * done / total)
    track = (f'<div class="track" role="progressbar" aria-label="{E(label)}" aria-valuemin="0" '
             f'aria-valuemax="{total}" aria-valuenow="{done}" aria-valuetext="{done} of {total} tasks">'
             f'<div style="width:{100 * done / total:.3f}%"></div></div>')
    if big:
        return (f'<div class="overall"><strong>{pct}%</strong><div><div class="barhead">'
                f'<h2>Overall progress</h2><span>{done} / {total} backlog tasks</span>'
                f'</div>{track}</div></div>')
    title, _, part = re.sub(r" \(Claude sessions\)$", "", label).partition(", part ")
    symbol = "code" if "JavaScript" in title else "chip" if "Engine" in title else "layers"
    subtitle = ("Part " + E(part) + " &middot; ") if part else ""
    return (f'<div class="area {symbol}"><div class="barhead"><span class="symbol">{icon(symbol)}</span>'
            f'<div><h3>{E(title)}</h3><span>{subtitle}{done} / {total} tasks</span></div>'
            f'<strong>{pct}%</strong></div>{track}</div>')


def render_progress(b):
    h = ['<section id="progress" aria-label="Backlog progress">']
    if b["total"]:
        h.append(bar("Backlog tasks done", b["done"], b["total"], big=True))
        complete, active = [], []
        for s in b["sections"]:
            group = complete if s["done"] == s["total"] else active
            group.append(bar(s["name"], s["done"], s["total"]))
        if active:
            h.append('<h2>In progress</h2><div class="areas">%s</div>' % "".join(active))
        if complete:
            h.append('<details class="finished"><summary>%sCompleted areas (%d)</summary>'
                     '<div class="areas">%s</div></details>' %
                     (icon("tick"), len(complete), "".join(complete)))
    else:
        h.append(unknown("Backlog"))
    h.append("</section>")
    return "".join(h)


def badge(text, kind="neutral"):
    return '<span class="badge %s">%s</span>' % (kind, E(text))


STATUS_KIND = {"implemented": "ok", "planned": "plan", "in progress": "warn"}
FEATURE_KIND = {"supported": "ok", "partial": "warn", "planned": "plan", "unsupported": "bad",
                "unknown": "neutral"}


def run_badge(r):
    if r["status"] != "completed":
        return badge(r["status"].replace("_", " "), "warn")
    c = r["conclusion"] or "unknown"
    kind = {"success": "ok", "failure": "bad", "cancelled": "neutral", "skipped": "neutral"}.get(
        c, "warn")
    return badge(c, kind)


def link(url, text):
    if url.startswith("https://"):
        return '<a href="%s">%s</a>' % (E(url, quote=True), text)
    return text


def unknown(what):
    return '<p class="unknown">%s: unknown (data not available in this build).</p>' % E(what)


def table(head, rows, num_from=None):
    h = ['<div class="tablewrap"><table>']
    if head:
        h.append("<thead><tr>%s</tr></thead>" % "".join(
            '<th%s>%s</th>' % (' class="num"' if num_from is not None and i >= num_from else "", E(x))
            for i, x in enumerate(head)))
    h.append("<tbody>%s</tbody></table></div>" % "".join(rows))
    return "".join(h)


def pr_table(prs, time_key, time_label):
    rows = []
    for p in prs:
        num = "#%s" % p["number"] if p["number"] is not None else "PR"
        rows.append("<tr><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>" % (
            link(p["url"], E(num)), E(p["title"]),
            badge("deepseek", "plan") if p["deepseek"] else "",
            E(time_label + fmt_dt(p[time_key]))))
    return table(None, rows)


def render_features(f, rendered):
    h = ['<section id="features"><h2>Browser features</h2>']
    if f is None:
        h.append('<p class="unknown">Feature list unavailable.</p></section>')
        return "".join(h)
    c = f["counts"]
    kinds = FEATURE_STATUSES + ["unknown"]
    parts = {k: "%d %s" % (c[k], STATUS_LABEL[k]) for k in kinds if c[k] or k != "unknown"}
    h.append('<p class="fsum">')
    for k, label in parts.items():
        h.append('<span><i class="s-%s"></i>%s</span>' % (FEATURE_KIND[k], E(label)))
    if f["updated"]:
        h.append('<span class="note">Updated %s</span>' % E(f["updated"]))
    h.append('</p><div class="stack" role="img" aria-label="%s">%s</div>' % (
        E("Feature status: " + " · ".join(parts.values()), quote=True),
        "".join('<span class="s-%s" style="width:%.2f%%"></span>' % (
            FEATURE_KIND[k], 100.0 * c[k] / f["total"]) for k in kinds if c[k] and f["total"])))
    for cat in f["categories"]:
        n_ok = sum(x["status"] == "supported" for x in cat["features"])
        rows = []
        for x in cat["features"]:
            note = inline_md(x["note"]) if x["note"] else ""
            if x["demo"] and x["demo"] in rendered:
                note += ' <a href="#demo-%s">see render</a>' % E(x["demo"], quote=True)
            rows.append("<tr><td>%s</td><td>%s</td><td>%s</td></tr>" % (
                inline_md(x["name"]), badge(STATUS_LABEL[x["status"]], FEATURE_KIND[x["status"]]),
                note.strip()))
        h.append('<details class="cat"><summary>%s <span class="count">%d of %d supported'
                 "</span></summary>%s</details>" % (
                     E(cat["name"]), n_ok, len(cat["features"]),
                     table(["Feature", "Status", "Notes"], rows)))
    h.append("</section>")
    return "".join(h)


def render_gallery(demos, sha):
    h = ['<section id="gallery"><h2>Rendered by Lodestone</h2>']
    if not demos:
        return h[0] + '<p class="unknown">No demo pages found.</p></section>'
    h.append('<p class="note">Rendered in CI by lode-shell at commit %s.</p>' % (
        "<code>%s</code>" % E(sha[:7]) if sha else "unknown"))
    h.append('<div class="gallery">')
    featured = ["paint", "grid", "layout"]
    ordered = sorted(demos, key=lambda x: (
        not x["rendered"], featured.index(x["name"]) if x["name"] in featured else len(featured)))
    for i, x in enumerate(ordered):
        if i == 3:
            h.append('</div><details><summary>More renders (%d)</summary><div class="gallery">'
                     % (len(ordered) - 3))
        n = E(x["name"], quote=True)
        if x["rendered"]:
            body = ('<a href="demo/%s.png"><img src="demo/%s.png" loading="lazy" width="400" '
                    'alt="%s, rendered by Lodestone"></a>' % (n, n, E(x["title"], quote=True)))
        else:
            body = '<div class="missing unknown">render failed</div>'
        h.append('<figure id="demo-%s">%s<figcaption><strong>%s</strong>'
                 '<a href="demo/%s.html">source</a></figcaption></figure>' % (
                     n, body, E(x["title"]), n))
    h.append("</div>")
    if len(ordered) > 3:
        h.append("</details>")
    h.append("</section>")
    return "".join(h)


def render_sites(report):
    if not isinstance(report, dict) or not isinstance(report.get("pages"), dict):
        return ""
    pages = report["pages"]
    if (set(pages) != {f"{i:03}" for i in range(1, 101)}
            or not isinstance(report.get("chromium"), str)):
        return unknown("Site corpus")
    rows = []
    passed = 0
    for key, page in sorted(pages.items()):
        if (not isinstance(page, dict) or not isinstance(page.get("url"), str)
                or type(page.get("score")) not in (int, float) or not 0 <= page["score"] <= 100
                or not isinstance(page.get("usable"), bool)
                or not isinstance(page.get("failed"), list)
                or not all(isinstance(item, str) for item in page["failed"])):
            return unknown("Site corpus")
        url, score = page["url"], page["score"]
        passed += page["usable"]
        rows.append('<tr><td>%s</td><td>%s</td><td>%s</td><td class="num">%.2f</td>'
                    '<td class="num">%.2f</td><td>%s</td></tr>' % (
                        key, link(url, E(url)), E(", ".join(page["failed"]) or "None"),
                        score, 100 - score, "Yes" if page["usable"] else "No"))
    return (
        '<section id="sites"><h2>Archived pages</h2>'
        '<details><summary>%d of 100 pass the automated checks and visual threshold</summary>'
        '<p>Reduced snapshots at 800 × 600 compared with Chromium %s. Similarity is a two-scale '
        'SSIM score out of 100. Difference is 100 minus similarity. Passing requires a score of '
        'at least 80 and all applicable checks. This is a proxy for usability. '
        '<a href="https://github.com/felixarvid2/Lodestone/tree/main/tests/sites">Method and sources</a></p>'
        '%s</details></section>' % (passed, E(report["chromium"]),
            table(["ID", "Source", "Failed checks", "Similarity", "Difference", "Pass"], rows)))


def render(d):
    h = [header(d), render_progress(d["backlog"])]
    t = d["tests"]
    if t and (t["failed"] or t["compile_error"] or t["failures"]):
        msg = "Tests are failing: %d failed" % t["failed"]
        if t["compile_error"]:
            msg += " (a crate did not compile)"
        h.append('<a href="#tests" class="alert" role="alert">%s</a>' % E(msg))

    h.append(render_gallery(d["demos"], d["commit"]["sha"]))
    h.append(render_features(d["features"], {x["name"] for x in d["demos"] if x["rendered"]}))

    h.append(render_sites(d.get("sites")))

    b = d["backlog"]
    h.append('<section id="activity"><h2>Project activity</h2>')
    if b["total"]:
        if b["next"]:
            h.append("<details><summary>Up next</summary><ol>")
            for task in b["next"]:
                h.append("<li><strong>%s</strong> %s</li>" % (
                    E(task["section"]), inline_md(task["text"])))
            h.append("</ol></details>")
        if b["completed"]:
            h.append('<details><summary>Completed tasks (%d)</summary><ul>' % len(b["completed"]))
            for task in b["completed"]:
                note = ('<div class="note">%s</div>' % inline_md(task["note"])) if task["note"] else ""
                h.append("<li><strong>%s</strong> %s%s</li>" % (
                    E(task["section"]), inline_md(task["text"]), note))
            h.append("</ul></details>")
    else:
        h.append(unknown("Backlog"))

    h.append('<details class="phases"><summary>Roadmap phases</summary>')
    if d["phases"]:
        rows = []
        for p in d["phases"]:
            kind = STATUS_KIND.get(p["status"].lower(), "neutral")
            detail = ' <span class="note">%s</span>' % inline_md(p["detail"]) if p["detail"] else ""
            rows.append("<tr><td>%s</td><td>%s</td><td>%s%s</td></tr>" % (
                E(p["phase"]), E(p["name"]), badge(p["status"], kind), detail))
        h.append(table(["Phase", "Name", "Status"], rows))
    else:
        h.append(unknown("Roadmap"))
    h.append('</details><details id="tests"><summary>Tests</summary>')
    if t:
        bad = bool(t["failed"] or t["compile_error"] or t["failures"])
        h.append("<p>%s %d passed, %d failed, %d ignored</p>" % (
            badge("failing" if bad else "passing", "bad" if bad else "ok"),
            t["passed"], t["failed"], t["ignored"]))
        if t["failures"]:
            h.append("<p><strong>Failed tests:</strong></p><ul>%s</ul>" % "".join(
                "<li><code>%s</code></li>" % E(f) for f in t["failures"][:30]))
        hl = t["html5lib"]
        if hl:
            h.append("<p%s>html5lib-format conformance: %d passed, %d failed, %d skipped</p>" % (
                ' class="alert"' if hl["failed"] else "", hl["passed"], hl["failed"], hl["skipped"]))
        else:
            h.append('<p class="unknown">html5lib-format conformance: unknown</p>')
        rows = []
        for name, c in sorted(t["crates"].items()):
            failed = ('<strong style="color:var(--bad)">%d</strong>' % c["failed"]
                      if c["failed"] else "0")
            rows.append('<tr><td>%s</td><td class="num">%d</td><td class="num">%s</td>'
                        '<td class="num">%d</td></tr>' % (E(name), c["passed"], failed, c["ignored"]))
        h.append(table(["Crate", "Passed", "Failed", "Ignored"], rows, num_from=1))
    else:
        h.append(unknown("Test results"))
    h.append('</details><details class="runs"><summary>DeepSeek agent</summary>')
    runs = d["agent_runs"]
    if runs is None:
        h.append(unknown("Agent runs"))
    else:
        live = any(r["status"] != "completed" for r in runs)
        h.append("<p>%s</p>" % (badge("run in progress", "warn") if live else "No run in progress."))
        if runs:
            rows = []
            for r in runs:
                label = "#%d" % r["number"] if r["number"] is not None else "run"
                rows.append("<tr><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>" % (
                    link(r["url"], E(label)), run_badge(r), E(fmt_dt(r["started_at"])),
                    E(fmt_dur(r["duration"]))))
            h.append(table(["Run", "Result", "Started", "Duration"], rows))
        else:
            h.append("<p>No runs yet.</p>")
    h.append('</details><details class="prs"><summary>Pull requests</summary><h3>Merged</h3>')
    pm = d["prs"]["merged"]
    h.append(unknown("Merged PRs") if pm is None else
             pr_table(pm, "merged_at", "merged ") if pm else "<p>None yet.</p>")
    h.append("<h3>Open</h3>")
    po = d["prs"]["open"]
    h.append(unknown("Open PRs") if po is None else
             pr_table(po, "created_at", "opened ") if po else "<p>None open.</p>")
    h.append("</details><details><summary>Code size</summary>")
    if d["code"]:
        fmt = "{:,}".format
        rows = ['<tr><td>%s</td><td class="num">%s</td></tr>' % (E(c["name"]), fmt(c["lines"]))
                for c in d["code"]]
        rows.append('<tr><th>Total</th><th class="num">%s</th></tr>' % fmt(
            sum(c["lines"] for c in d["code"])))
        h.append(table(["Crate", "Lines of Rust"], rows, num_from=1))
    else:
        h.append(unknown("Code size"))
    h.append('</details></section></div></main><footer class="wrap">'
             '<a href="#top">Back to top &uarr;</a><a href="data.json">data.json</a>'
             '</footer></body></html>\n')
    return "".join(h)


# ---------------------------------------------------------------- main

def first_sentence(readme):
    default = "An independent browser engine written in Rust."
    if not readme:
        return default
    for para in readme.split("\n\n")[1:]:
        p = " ".join(para.split())
        if p and not p.startswith("#"):
            return re.split(r"(?<=\.)\s", p)[0]
    return default


def git_sha(repo):
    sha = os.environ.get("GITHUB_SHA", "")
    if re.fullmatch(r"[0-9a-f]{7,40}", sha):
        return sha
    head = read_text(os.path.join(repo, ".git", "HEAD"))
    if head:
        ref = re.match(r"ref: (.+)", head.strip())
        val = read_text(os.path.join(repo, ".git", ref.group(1))) if ref else head
        if val and re.fullmatch(r"[0-9a-f]{40}", val.strip()):
            return val.strip()
    try:
        out = subprocess.run(["git", "-C", repo, "rev-parse", "HEAD"], capture_output=True,
                             text=True, timeout=10).stdout.strip()
        return out if re.fullmatch(r"[0-9a-f]{40}", out) else ""
    except (OSError, subprocess.SubprocessError):
        return ""


def build(repo, data_dir, out_dir, now=None, features_path=None, demo_dir=None):
    now = now or datetime.datetime.now(datetime.timezone.utc)
    sections = parse_backlog(read_text(os.path.join(repo, "docs/agent/BACKLOG.md")))
    names = [n for n in SECTIONS if n in sections] + [n for n in sections if n not in SECTIONS]
    secs, nxt, completed = [], [], []
    for n in names:
        tasks = sections[n]
        secs.append({"name": n, "done": sum(t["done"] for t in tasks), "total": len(tasks)})
        for t in tasks:
            (completed if t["done"] else nxt).append(dict(t, section=n))
    backlog = {
        "done": sum(x["done"] for x in secs), "total": sum(x["total"] for x in secs),
        "sections": secs, "next": nxt[:5], "completed": completed,
    }
    d = {
        "generated_at": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "commit": {"sha": git_sha(repo)},
        "description": first_sentence(read_text(os.path.join(repo, "README.md"))),
        "backlog": backlog,
        "phases": parse_phases(read_text(os.path.join(repo, "docs/ENGINE_ROADMAP.md"))),
        "sites": read_json(os.path.join(data_dir, "sites/results.json")),
        "tests": parse_cargo_test(read_text(os.path.join(data_dir, "cargo-test.txt")), test_index(repo)),
        "agent_runs": parse_runs(read_json(os.path.join(data_dir, "runs.json"))),
        "prs": parse_prs(read_json(os.path.join(data_dir, "prs-merged.json")),
                         read_json(os.path.join(data_dir, "prs-open.json"))),
        "code": rust_lines(repo),
        "features": parse_features(read_text(
            features_path or os.path.join(repo, "docs", "features.toml"))),
        "demos": list_demos(demo_dir or os.path.join(repo, ".github", "pages", "demo"), out_dir),
    }
    os.makedirs(out_dir, exist_ok=True)
    shutil.copyfile(os.path.join(ASSETS, "lodestone.webp"), os.path.join(out_dir, "lodestone.webp"))
    shutil.copyfile(os.path.join(ASSETS, "chat.js"), os.path.join(out_dir, "chat.js"))
    with open(os.path.join(out_dir, "chat.html"), "w", encoding="utf-8") as f:
        f.write(render_chat())
    with open(os.path.join(out_dir, "index.html"), "w", encoding="utf-8") as f:
        f.write(render(d))
    with open(os.path.join(out_dir, "data.json"), "w", encoding="utf-8") as f:
        json.dump(d, f, indent=2)
    return d


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", default=".")
    ap.add_argument("--data", default="_data")
    ap.add_argument("--out", default="_site")
    ap.add_argument("--features", default=None)
    ap.add_argument("--demo", default=None)
    a = ap.parse_args(argv)
    build(a.repo, a.data, a.out, features_path=a.features, demo_dir=a.demo)
    print("wrote %s" % os.path.join(a.out, "index.html"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
