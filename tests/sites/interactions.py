"""Exercise keyboard, scrolling and visible targets across the reduced offline archive."""
import argparse
from collections import Counter
import json
from pathlib import Path

from replay import driver, serve, chromium, tab
from workflows import Browser


# Identify a target in the current viewport. No synthetic click, focus or
# navigation. A link outside the fixture must never leave the archive.
PICK = r"""(() => {
    const selectors = [
      ['check','input[type="checkbox"]:not([disabled])'],
      ['disclosure','details > summary'],
      ['type','input[type="text"], input[type="search"], input[type="email"], textarea'],
      ['navigate','a[href^="/"]'],
      ['activate','a[href],button']
    ];
    for (const [kind, selector] of selectors) {
        for (const n of document.querySelectorAll(selector)) {
            if (n.disabled || n.readOnly || n.closest('[inert]')) continue;
            const href = n.getAttribute("href") || "";
            if (kind === 'navigate' && (!/^\/\d{3}\.html$/.test(href) ||
                href === location.pathname || n.hasAttribute("download"))) continue;
            const r = n.getBoundingClientRect();
            const x = Math.floor((Math.max(0,r.left)+Math.min(800,r.right))/2);
            const y = Math.floor((Math.max(0,r.top)+Math.min(600,r.bottom))/2);
            if (!(r.width>0 && r.height>0 && x>=0 && x<800 && y>=0 && y<600)) continue;
            const hit = document.elementFromPoint(x,y);
            if (!hit || !n.contains(hit)) continue;
            window.probeNode = n;
            window.probeClicked = false;
            n.addEventListener('click', e => {
                window.probeClicked = true;
                if (kind === 'activate') e.preventDefault();
            }, true);
            const label = (n.textContent.trim() || n.getAttribute('aria-label') ||
                           n.getAttribute('name') || n.title || n.tagName).replace(/\s+/g,' ');
            return {kind,x,y,label:label.slice(0,60),href:kind==='navigate'?href:'',
                    checked:!!n.checked,open:!!n.parentElement.open};
        }
    }
    return null;
})()"""


# On pages with no actionable local links, check that a reader can reach
# an initially offscreen section, then return to the start using the wheel.
READ = r"""(() => {
    for (const n of document.querySelectorAll("h1,h2,h3,h4,p,li")) {
        const r = n.getBoundingClientRect();
        if (r.top < 600 || r.top > 1800 || r.height < 8 || r.width < 8 ||
            r.left >= 800 || r.right <= 0) continue;
        const text = n.textContent.trim().replace(/\s+/g,' ');
        if (text.length < 8) continue;
        window.probeSection = n;
        return text.slice(0,60);
    }
    return null;
})()"""

VISIBLE = """(() => {
    const n = window.probeSection;
    const r = n.getBoundingClientRect();
    const x = (Math.max(0,r.left)+Math.min(800,r.right))/2;
    const y = r.top + Math.min(8,r.height/2);
    return y >= 0 && y < 600 && n.contains(document.elementFromPoint(x,y));
})()"""


def exercise(b, path, row, capture):
    b.open(path)
    row["title"] = b.evaluate("document.title")
    if b.chrome:
        b.client.keyboard.press("Tab")
    else:
        b.client.call("/lode/tab", {})
    b.expect("document.activeElement != null && document.activeElement !== document.body")
    row["keyboard"] = True

    def wheel(delta):
        if b.chrome:
            b.client.mouse.move(400, 300)
            b.client.mouse.wheel(0, delta)
            b.client.wait_for_timeout(120)
        else:
            b.client.call("/lode/wheel", {"delta": delta})

    start = b.evaluate("window.scrollY")
    wheel(360)
    moved = b.evaluate("window.scrollY") > start
    if not moved:
        wheel(-360)
        moved = b.evaluate("window.scrollY") < start
    if not moved and b.evaluate("document.documentElement.scrollHeight > 601 && document.body.scrollHeight > 601"):
        raise AssertionError("no response to vertical scroll")
    row["scroll"] = moved
    # Restart at the top after Tab or wheel reveal a different area.
    b.open(path)
    target = b.evaluate(PICK)
    if not target or target["kind"] == "activate":
        # Some archives have a navigation bar consisting entirely of
        # external links. Try three more viewports before a dispatch-only check.
        section = b.evaluate(READ)
        for _ in range(3):
            before = b.evaluate("window.scrollY")
            wheel(460)
            if b.evaluate("window.scrollY") == before:
                break
            if section and b.evaluate(VISIBLE):
                row["section"] = section
            candidate = b.evaluate(PICK)
            if candidate and candidate["kind"] != "activate":
                target = candidate
                break
        if not target or target["kind"] == "activate":
            if row.get("section"):
                for _ in range(3):
                    wheel(-460)
                    if b.evaluate("window.scrollY") == 0:
                        break
                b.expect("window.scrollY", 0)
                b.expect(VISIBLE, False)
            b.open(path)
            target = b.evaluate(PICK)
    if not target:
        raise AssertionError("no visible control or link")
    kind = row["action"] = target["kind"]
    row["label"] = target["label"]
    row["at"] = [target["x"], target["y"], b.evaluate("window.scrollY")]
    x, y = target["x"], target["y"]
    if kind == "activate" and row.get("section"):
        row["action"] = "read"
    if capture:
        (capture / (path[1:4] + ".png")).write_bytes(b.client.screenshot())
    if b.chrome:
        b.client.mouse.click(x, y)
    else:
        b.client.call("/lode/click", {"x": x, "y": y})
    if kind == "navigate":
        b.arrived(target["href"])
        b.expect("document.body.textContent.trim().length > 0")
        row["to"] = target["href"]
        return
    b.expect("window.probeClicked")
    if kind == "type":
        b.text("Reader")
        b.expect("probeNode.value.includes('Reader')")
    elif kind == "check":
        b.expect("probeNode.checked", not target["checked"])
    elif kind == "disclosure":
        b.expect("probeNode.parentElement.open", not target["open"])


def run(browser, output, capture):
    if capture:
        capture.mkdir(exist_ok=True, parents=True)
    results = []
    for i in range(1, 101):
        path = f"/{i:03}.html"
        row = {"path": path}
        try:
            exercise(browser, path, row, capture)
        except (RuntimeError, AssertionError, TimeoutError) as error:
            row["error"] = str(error)[:200]
            print(path, row["error"], flush=True)
        results.append(row)
        if i % 10 == 0:
            print("Checked", i, flush=True)
    output.parent.mkdir(exist_ok=True, parents=True)
    output.write_text(json.dumps(results, indent=2) + "\n")
    print(Counter(r.get("action") for r in results))
    print("Scrolled", sum(bool(r.get("scroll")) for r in results))
    failed = sum("error" in r for r in results)
    print(f"{100-failed}/100 interactions passed")
    tasks = sum("error" not in r and r["action"] != "activate" for r in results)
    print(f"{tasks}/100 completed a local task")
    if failed or tasks < 80:
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--capture", type=Path, help="directory for pre-click viewport PNGs")
    parser.add_argument("--chromium", action="store_true")
    parser.add_argument("--output", type=Path, default=Path("site-results/interactions.json"))
    args = parser.parse_args()
    with serve() as origin:
        if args.chromium:
            with chromium() as engine, tab(engine, origin) as page:
                run(Browser(page, origin, True), args.output, args.capture)
        else:
            with driver(args.binary, origin) as client:
                run(Browser(client, origin), args.output, args.capture)
