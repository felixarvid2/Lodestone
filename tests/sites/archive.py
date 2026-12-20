"""Offline maintainer step. Build a deterministic, reduced replay from the download cache."""
import argparse
import hashlib
from itertools import islice
from pathlib import Path
import re
from urllib.parse import urljoin
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

from lxml import html

from fetch import HERE, IMPORT, cache, local, pages, styles

SEARCH = "b617625f204fa90ef57e024533d03b10682ccc6f2bacb6f38e46e6150add6242"


def digest(data):
    return hashlib.sha256(data).hexdigest()


class Pack:
    def __init__(self, root, selection):
        self.root = root
        self.resources = {}
        self.paths = {url: f"/{i:03}.html" for i, (_, url) in enumerate(selection, 1)}
        self.images = set((HERE / "assets.txt").read_text().splitlines())

    def resource(self, url, ext):
        data = cache(self.root, url).read_bytes()
        path = "/" + digest(data) + "." + ext
        if path not in self.resources:
            self.resources[path] = data
            if ext == "css":
                def replace(match):
                    child = local(url, match[1])
                    if not child or not cache(self.root, child).exists():
                        raise ValueError(f"unarchived CSS import: {match[1]} from {url}")
                    return match[0].replace(match[1], self.resource(child, "css"))

                self.resources[path] = IMPORT.sub(replace, data.decode()).encode()
        return path

    def page(self, group, url):
        raw = cache(self.root, url).read_bytes()
        tree = html.document_fromstring(raw.decode("utf-8"))
        # No third-party execution. Keep one reviewed, unmodified function
        # and its click handler so a probe can exercise actual site JavaScript.
        search = None
        if group == "sqlite":
            search = re.search(r"function toggle_search\(\).*?\n}\n}", raw.decode(), re.S)[0]
            if digest(search.encode()) != SEARCH:
                raise ValueError("review changed SQLite script")
        for el in tree.xpath("//script|//base|//iframe|//object|//embed|//meta[@http-equiv]|//video|//audio"):
            el.drop_tree()
        for el in tree.xpath("//meta[@name]|//input[@type='hidden']"):
            if re.search(r"token|csrf|nonce|authenticity", el.get("name", ""), re.I):
                el.drop_tree()
        sheets = set(styles(tree))
        for link in list(tree.iter("link")):
            css = local(url, link.get("href", "")) if link in sheets else None
            if not css:
                link.drop_tree()
                continue
            link.set("href", self.resource(css, "css"))
        for el in tree.iter():
            if not isinstance(el.tag, str):
                continue
            for key in list(el.attrib):
                if key.lower().startswith("on") or key in {
                    "srcset", "ping", "action", "formaction", "target", "integrity",
                    "nonce", "crossorigin", "autofocus", "srcdoc", "poster", "xlink:href"
                }:
                    del el.attrib[key]
            if "src" in el.attrib:
                src = urljoin(url, el.attrib.pop("src"))
                if el.tag == "img" and src in self.images:
                    el.set("src", self.resource(src, src.rsplit(".", 1)[1]))
            if "href" in el.attrib and el.tag != "link":
                href = el.get("href")
                if not href.startswith("#"):
                    target, sep, frag = urljoin(url, href).partition("#")
                    if target in self.paths:
                        el.set("href", self.paths[target] + sep + frag)
                    elif target.startswith(("https://", "http://")) and el.tag == "a":
                        el.set("href", target + sep + frag)
                    else:
                        del el.attrib["href"]
        if search:
            trigger = tree.xpath('//*[@id="search_menubutton"]/a')[0]
            trigger.set("onclick", "toggle_search()")
            script = html.Element("script")
            script.text = search
            tree.body.append(script)
        path = self.paths[url]
        self.resources[path] = html.tostring(tree, encoding="utf-8", doctype="<!doctype html>")
        print(path, group, len(self.resources[path]), tree.findtext(".//title", "")[:65])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    parser.add_argument("--limit", type=int, default=100)
    args = parser.parse_args()
    selection = list(islice(pages(), args.limit))
    pack = Pack(args.cache, selection)
    if len(pack.paths) != args.limit:
        raise SystemExit("missing or duplicate URLs")
    for group, url in selection:
        pack.page(group, url)
    with ZipFile(HERE / "pages.zip", "w") as out:
        for path, data in sorted(pack.resources.items()):
            out.writestr(ZipInfo(path[1:]), data, compress_type=ZIP_DEFLATED, compresslevel=9)
    print("pages.zip", digest((HERE / "pages.zip").read_bytes()))


if __name__ == "__main__":
    main()
