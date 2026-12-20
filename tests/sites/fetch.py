"""Maintainer tool. Fetch the explicit page list and first-party assets into a private cache."""
import argparse
import hashlib
from pathlib import Path
import re
import subprocess
import time
from urllib.parse import urljoin, urlsplit

from lxml import html

HERE = Path(__file__).resolve().parent
IMPORT = re.compile(r"""@import\s+(?:url\()?['"]?([^'")\s;]+)['"]?\)?[^;]*;""", re.I)


def pages():
    for line in (HERE / "selection.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            group, host_path = line.split()
            yield group, "https://" + host_path


def cache(root, url):
    return root / hashlib.sha256(url.encode()).hexdigest()


def styles(tree):
    for elem in tree.iter("link"):
        rel = elem.get("rel", "").lower().split()
        if "stylesheet" in rel and "alternate" not in rel and elem.get("href"):
            yield elem


def get(root, url):
    file = cache(root, url)
    if not file.exists():
        time.sleep(.25)
        # No credentials or redirect to a different authority.
        run = subprocess.run(["curl", "-q", "--globoff", "--proto", "=https", "--max-time", "25",
                              "--max-filesize", "3000000", "--fail", "--silent",
                              "--show-error", "--write-out", "%{response_code}",
                              "--output", str(file), url], capture_output=True)
        if run.returncode or run.stdout != b"200":
            file.unlink(missing_ok=True)
            print("unavailable", url, run.stdout, run.stderr[:110], flush=True)
            return None
        print(url, file.stat().st_size, flush=True)
    return file.read_bytes()


def local(base, path):
    url = urljoin(base, path)
    if urlsplit(base).hostname == "www.djangoproject.com" and urlsplit(url)[:2] == ("https", "static.djangoproject.com"):
        return url
    return url if urlsplit(url)[:2] == urlsplit(base)[:2] else None


def fetch(root, url):
    data = get(root, url)
    if not data:
        return
    tree = html.document_fromstring(data.decode("utf-8", "replace"))
    for link in styles(tree):
        css = local(url, link.get("href"))
        if css and (sheet := get(root, css)):
            for sub in IMPORT.findall(sheet.decode("utf-8", "replace")):
                if child := local(css, sub):
                    get(root, child)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    args = parser.parse_args()
    args.cache.mkdir(parents=True, exist_ok=True)
    for _, url in pages():
        fetch(args.cache, url)
    for asset in (HERE / "assets.txt").read_text().splitlines():
        get(args.cache, asset)
