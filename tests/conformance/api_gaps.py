"""Lists the APIs that Chromium has and Lodestone lacks.

    api_gaps.py BINARY [--all]                      compare with chromium-api.txt
    api_gaps.py --record CHROMIUM COMPAT_DATA       write chromium-api.txt anew

BINARY is lode-webdriver. COMPAT_DATA is data.json of the npm package @mdn/browser-compat-data (CC0):
it says which other browsers have an API. Without --all only what Chromium, Firefox and Safari all
have is listed: what only one of them has is rarely what a page needs.

A name is a gap when it is missing. That it is there does not say that it works: WPT tells.
"""
import argparse
import http.server
import json
from pathlib import Path
import subprocess
import threading

HERE = Path(__file__).resolve().parent
KNOWN = HERE / "chromium-api.txt"
CSS = "(CSS properties)"


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        script = (HERE / "surface.js").read_text().strip().rstrip(";")
        body = "<!doctype html><title>t</title><body>"
        if self.path == "/show":
            body += f"<script>const surface={script};document.body.textContent=surface</script>"
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(body.encode())

    def log_message(self, *_):
        pass


def of_chromium(binary, port):
    page = subprocess.run([binary, "--headless", "--no-sandbox", "--dump-dom", f"http://localhost:{port}/show"],
                          check=True, capture_output=True, text=True, timeout=60).stdout
    version = subprocess.check_output([binary, "--version"], text=True).split()[-1]
    return version, json.loads(page[page.index('{"interfaces"'):page.rindex("}") + 1])


def of_lodestone(binary, port):
    with subprocess.Popen([binary, str(port)], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as host:
        def call(**command):
            host.stdin.write(json.dumps(command).encode() + b"\n")
            host.stdin.flush()
            reply = json.loads(host.stdout.readline())
            if "error" in reply:
                raise SystemExit(reply["error"])
            return reply["value"]
        call(op="navigate", url=f"http://localhost:{port}/")
        surface = call(op="evaluate", source=(HERE / "surface.js").read_text())
        host.stdin.close()
        return surface


class Support:
    """Who has an API: C, F and S for Chromium, Firefox and Safari, ? when nobody says."""

    def __init__(self, path):
        data = json.loads(Path(path).read_text())
        self.version = data["__meta"]["version"]
        self.css = data["css"]["properties"]
        api = data["api"]
        self.roots = [api, data["javascript"]["builtins"], data["webassembly"]["api"]]
        self.handlers = [api[k] for k in ("Window", "Element", "HTMLElement", "HTMLMediaElement", "Document")]

    @staticmethod
    def read(entry):
        if not isinstance(entry, dict) or "__compat" not in entry:
            return None
        found = ""
        for browser in ("chrome", "firefox", "safari"):
            versions = entry["__compat"]["support"].get(browser, {})
            for v in versions if isinstance(versions, list) else [versions]:
                if (v.get("version_added") not in (None, False, "preview") and "version_removed" not in v
                        and "flags" not in v and "prefix" not in v and "alternative_name" not in v):
                    found += browser[0].upper()
                    break
        return found or "-"

    def interface(self, name):
        for root in self.roots:
            if found := self.read(root.get(name)):
                return found
        for root in self.handlers:
            for key in (name, name[2:] + "_event" if name.startswith("on") else name):
                if found := self.read(root.get(key)):
                    return found
        return "?"

    def member(self, name, member):
        if name == CSS:
            dashed = "".join("-" + c.lower() if c.isupper() else c for c in member)
            return self.read(self.css.get(dashed)) or "?"
        plain = member.removeprefix("static:")
        for root in self.roots:
            entry = root.get(name, {})
            for key in (plain + "_static" if plain != member else plain, plain,
                        plain[2:] + "_event" if plain.startswith("on") else plain):
                if found := self.read(entry.get(key)):
                    return found
        return "?"


def record(chromium, compat, port):
    version, surface = of_chromium(chromium, port)
    support = Support(compat)
    lines = [f"# Chromium {version}, browser-compat-data {support.version}. Written by api_gaps.py."]
    for name, members in sorted(surface["interfaces"].items()):
        # What the object of a page has and the interface has not is no API: brand checks, expandos.
        by = {}
        for member in members:
            by.setdefault(support.member(name, member), []).append(member)
        line = f"{name.replace(' ', '_')} {support.interface(name)}"
        for who in sorted(by):
            line += f" | {who}: " + " ".join(by[who])
        lines.append(line)
    KNOWN.write_text("\n".join(lines) + "\n")
    print(f"{len(lines) - 1} globals of Chromium {version}")


def known():
    for line in KNOWN.read_text().splitlines()[1:]:
        head, *groups = line.split(" | ")
        name, who = head.split(" ")
        members = {}
        for group in groups:
            others, listed = group.split(": ")
            members.update(dict.fromkeys(listed.split(" "), others))
        yield name.replace("_", " ") if name.startswith("(") else name, who, members


def compare(ours, everything):
    """(missing globals, missing members, members that only the object has). A star: surface.js has no
    object of the interface, so the member may be there on one."""
    absent, missing, misplaced = [], [], []
    for name, who, members in known():
        if name not in ours["interfaces"]:
            if everything or who == "CFS":
                absent.append((name, who))
            continue
        have = set(ours["interfaces"][name])
        reachable = set(ours["objects"].get(name, []))
        for member, others in members.items():
            if member not in have and (everything or others == "CFS"):
                star = "" if ours["objects"].get(name) or member.startswith("static:") or name in (CSS, "Intl") else "*"
                (misplaced if member in reachable else missing).append((name + star, member, others))
    return absent, missing, misplaced


def show(title, rows):
    print(f"\n{title}: {len(rows)}")
    by = {}
    for name, *rest in rows:
        by.setdefault(name, []).append(rest[0] if rest[-1] == "CFS" else f"{rest[0]}({rest[-1]})")
    for name, members in by.items():
        print(f"  {name}: {' '.join(members)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary", nargs="?")
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--record", nargs=2, metavar=("CHROMIUM", "COMPAT_DATA"))
    args = parser.parse_args()
    if bool(args.binary) == bool(args.record):
        parser.error("give a binary or --record")
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            if args.record:
                record(*args.record, server.server_port)
                return
            ours = of_lodestone(args.binary, server.server_port)
        finally:
            server.shutdown()
    absent, missing, misplaced = compare(ours, args.all)
    print(f"Missing globals: {len(absent)}")
    print("  " + " ".join(name if who == "CFS" else f"{name}({who})" for name, who in absent))
    show("Missing members (*: or on the object)", missing)
    show("Members of the object that its interface lacks", misplaced)


if __name__ == "__main__":
    main()
