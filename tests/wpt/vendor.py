#!/usr/bin/env python3
"""Vendors the script-free CSS reftest subset of web-platform-tests into this directory.

Not run by tests or CI: run it by hand to refresh the subset (see README.md).

    python3 tests/wpt/vendor.py --work /path/to/scratch [--commit <sha>]

Needs `git` and network access to github.com. It makes a blobless, sparse, shallow clone of
the pinned WPT commit in the scratch directory, picks the reftests, and rewrites this
directory (`css/`, `fonts/`, `manifest.txt`, `COMMIT`, `LICENSE.md`). Python 3 standard library
only.

Selection (a test is taken only when all hold):
  * an .html/.htm/.xht/.xhtml file outside `reference`, `support`, `resources`, `tools` dirs
    whose name does not end in `-ref` and has no `.sub.` part;
  * exactly one `<link rel=match>` (or `rel=mismatch` with --include-mismatch), and the reference has no
    `rel=match`/`rel=mismatch` itself (no chains);
  * neither file contains `<script`, `testharness`, `reftest-wait`, `<iframe`, `<object`,
    `<embed`, `<video`, `<audio`, `<canvas`;
  * test and reference are each at most MAX_FILE bytes, and every local file they load
    (stylesheets, images, fonts, transitively through CSS `url()` and `@import`) exists in the
    checkout and is at most MAX_SUPPORT bytes.
The one change made to the files: a root-relative URL (`/fonts/Ahem.ttf`, `/css/...`) is
rewritten to the equivalent relative path, so the tree loads from `file:` URLs without reading
anything outside it.
"""
import argparse
import hashlib
import os
import posixpath
import re
import shutil
import subprocess
import sys

PINNED = "5897dd7e32164f2e6af4527caddafad334c164f1"
REPO = "https://github.com/web-platform-tests/wpt"

MAX_TESTS = 1000
MAX_BYTES = 8 * 1024 * 1024
MAX_FILE = 8 * 1024
MAX_SUPPORT = 256 * 1024

CSS2_SUBDIRS = [
    "abspos", "backgrounds", "borders", "box", "box-display", "colors", "floats",
    "floats-clear", "linebox", "margin-padding-clear", "normal-flow", "positioning",
    "stacking-context", "text", "values", "generated-content", "lists", "tables",
]
OTHER_DIRS = [
    "css-flexbox", "css-grid", "css-backgrounds", "css-text", "css-values", "selectors",
    "css-cascade", "css-display", "css-sizing", "css-position", "css-transforms", "css-color",
]
SKIP_DIRS = {"reference", "support", "resources", "tools"}
EXTS = (".html", ".htm", ".xht", ".xhtml")
REJECT = re.compile(
    r"<script|testharness|reftest-wait|<iframe|<object|<embed|<video|<audio|<canvas", re.I)
LINK = re.compile(r"<link\b[^>]*>", re.I)
ATTR = re.compile(r"""([a-zA-Z-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))""")
# Each pattern has one group: the URL text of a file reference (markup attribute, CSS url(),
# @import).
URL_PATTERNS = [
    re.compile(r"""\b(?:href|src)\s*=\s*"([^"]*)\"""", re.I),
    re.compile(r"""\b(?:href|src)\s*=\s*'([^']*)'""", re.I),
    re.compile(r"""url\(\s*"([^"]*)\"""", re.I),
    re.compile(r"""url\(\s*'([^']*)'""", re.I),
    re.compile(r"""url\(\s*([^)"'\s]+)""", re.I),
    re.compile(r"""@import\s+"([^"]*)\"""", re.I),
    re.compile(r"""@import\s+'([^']*)'""", re.I),
]
CSS_PATTERNS = URL_PATTERNS[2:]


def attrs(tag):
    out = {}
    for m in ATTR.finditer(tag):
        v = next(g for g in m.groups()[1:] if g is not None)
        out[m.group(1).lower()] = v
    return out


def local_ref(value):
    """The path part of a local reference, or None (absolute URL, data:, fragment, empty)."""
    value = value.strip()
    if not value or value.startswith("#") or value.startswith("//"):
        return None
    if re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", value):
        return None
    return re.split(r"[?#]", value)[0] or None


def resolve(from_file, ref):
    """WPT-root-relative path a reference names."""
    if ref.startswith("/"):
        return posixpath.normpath(ref[1:])
    return posixpath.normpath(posixpath.join(posixpath.dirname(from_file), ref))


def read(root, rel):
    with open(os.path.join(root, rel), "rb") as f:
        return f.read()


def text_of(data):
    return data.decode("utf-8", errors="replace")


def refs_in(rel, text):
    """(start, end, value) of every file reference in a markup or CSS file."""
    pats = CSS_PATTERNS if rel.endswith(".css") else URL_PATTERNS
    return [(m.start(1), m.end(1), m.group(1)) for p in pats for m in p.finditer(text)]


def links(text):
    """(rel tokens, href) for each <link> that has both."""
    out = []
    for tag in LINK.findall(text):
        a = attrs(tag)
        if "rel" in a and "href" in a:
            out.append((a["rel"].lower().split(), a["href"]))
    return out


def closure(root, rel, text, seen, ignore):
    """Adds every local file `rel` loads to `seen`; False if one is missing or too big."""
    for _, _, value in refs_in(rel, text):
        ref = local_ref(value)
        if ref is None:
            continue
        target = resolve(rel, ref)
        if target == ignore or target in seen:
            continue
        path = os.path.join(root, target)
        if not os.path.isfile(path) or os.path.getsize(path) > MAX_SUPPORT:
            return False
        seen.add(target)
        if target.endswith(".css") and not closure(
                root, target, text_of(read(root, target)), seen, None):
            return False
    return True


def candidate(root, rel, include_mismatch=False):
    data = read(root, rel)
    if len(data) > MAX_FILE:
        return None
    text = text_of(data)
    if REJECT.search(text):
        return None
    rels = links(text)
    refs = [(h, kind) for r, h in rels for kind in ("match", "mismatch") if kind in r]
    if len(refs) != 1:
        return None
    href, kind = refs[0]
    if kind == "mismatch" and not include_mismatch:
        return None
    ref_local = local_ref(href)
    if ref_local is None:
        return None
    ref = resolve(rel, ref_local)
    ref_path = os.path.join(root, ref)
    if not os.path.isfile(ref_path) or os.path.getsize(ref_path) > MAX_FILE:
        return None
    ref_text = text_of(read(root, ref))
    if REJECT.search(ref_text):
        return None
    if any("match" in r or "mismatch" in r for r, _ in links(ref_text)):
        return None
    files = {rel, ref}
    if not closure(root, rel, text, files, ref):
        return None
    if not closure(root, ref, ref_text, files, None):
        return None
    return rel, ref, files, kind


def walk_tests(root, base):
    for dirpath, dirnames, filenames in os.walk(os.path.join(root, base)):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS)
        for name in sorted(filenames):
            stem = name.rsplit(".", 1)[0]
            if not name.endswith(EXTS) or ".sub." in name:
                continue
            if stem.endswith("-ref") or re.search(r"-ref-?\d*$|-notref", stem):
                continue
            yield os.path.relpath(os.path.join(dirpath, name), root).replace(os.sep, "/")


def rewrite(rel, data):
    """Root-relative URLs become relative paths (the only change to a vendored file)."""
    if not rel.endswith(EXTS + (".css",)):
        return data
    text = text_of(data)
    edits = []
    for s, e, value in refs_in(rel, text):
        ref = local_ref(value)
        if ref is not None and ref.startswith("/"):
            new = posixpath.relpath(ref[1:], posixpath.dirname(rel) or ".")
            edits.append((s, e, new + value[len(ref):]))
    for s, e, new in sorted(edits, reverse=True):
        text = text[:s] + new + text[e:]
    return text.encode("utf-8") if edits else data


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True, help="scratch directory for the WPT checkout")
    ap.add_argument("--commit", default=PINNED)
    ap.add_argument("--include-mismatch", action="store_true")
    args = ap.parse_args()
    out = os.path.dirname(os.path.abspath(__file__))
    src = os.path.join(args.work, "wpt")
    dirs = ["css/CSS2/" + d for d in CSS2_SUBDIRS] + ["css/" + d for d in OTHER_DIRS]
    os.makedirs(src, exist_ok=True)

    def git(*a):
        subprocess.run(["git", "-C", src, *a], check=True)

    if not os.path.isdir(os.path.join(src, ".git")):
        git("init", "-q")
        git("remote", "add", "origin", REPO)
    git("fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", args.commit)
    # The sampled directories plus the shared support trees tests load files from.
    git("sparse-checkout", "set", "--no-cone", "/LICENSE.md", "/fonts/", "/css/CSS2/",
        "/css/support/", "/css/reference/", "/css/css-*/", "/css/selectors/")
    git("checkout", "-q", "--force", "FETCH_HEAD")

    buckets = []
    for d in dirs:
        cands = [c for c in (candidate(src, r, args.include_mismatch) for r in walk_tests(src, d)) if c]
        cands.sort(key=lambda c: hashlib.sha1(c[0].encode()).hexdigest())
        buckets.append((d, cands))
        print(f"{d}: {len(cands)} candidates", file=sys.stderr)

    # Round-robin over the directories so no one of them dominates the subset.
    chosen, files, total, index = [], {"fonts/Ahem.ttf"}, 0, 0
    total = os.path.getsize(os.path.join(src, "fonts/Ahem.ttf"))
    while len(chosen) < MAX_TESTS and any(index < len(c) for _, c in buckets):
        for _, cands in buckets:
            if index >= len(cands) or len(chosen) >= MAX_TESTS:
                continue
            t, r, fs, kind = cands[index]
            size = sum(os.path.getsize(os.path.join(src, f)) for f in fs - files)
            if total + size > MAX_BYTES - 512 * 1024:
                continue
            chosen.append((t, r, kind))
            files |= fs
            total += size
        index += 1

    for sub in ("css", "fonts"):
        shutil.rmtree(os.path.join(out, sub), ignore_errors=True)
    for rel in sorted(files):
        dest = os.path.join(out, rel)
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with open(dest, "wb") as f:
            f.write(rewrite(rel, read(src, rel)))
    with open(os.path.join(out, "manifest.txt"), "w") as f:
        for t, r, kind in sorted(chosen):
            op = " != " if kind == "mismatch" else " "
            f.write(f"{t}{op}{r}\n")
    with open(os.path.join(out, "COMMIT"), "w") as f:
        f.write(args.commit + "\n")
    with open(os.path.join(out, "LICENSE.md"), "wb") as f:
        f.write(read(src, "LICENSE.md"))
    print(f"{len(chosen)} tests, {len(files)} files, {total} bytes", file=sys.stderr)


if __name__ == "__main__":
    main()
