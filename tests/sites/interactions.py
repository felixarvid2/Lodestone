"""Exercise keyboard, scrolling and visible targets across the reduced offline archive."""
import argparse
from collections import Counter
import json
from pathlib import Path

from replay import driver, serve, chromium, tab
from workflows import Browser


# Follow the chapter permalink and check the new URL and :target.
CHAPTERS = {
    "/030.html": "#common-programming-concepts",
    "/031.html": "#understanding-ownership",
    "/032.html": "#using-structs-to-structure-related-data",
    "/094.html": "#getting-started",
    "/095.html": "#cargo-guide",
}

# Identify a target in the current viewport. No synthetic click, focus or
# navigation. A link outside the fixture must never leave the archive.
PICK = r"""(chapter => {
    const selectors = chapter ? [['chapter','main h1[id] a[href^="#"]']] : [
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
            if (kind === 'chapter' && (href !== chapter || location.hash ||
                n.closest('h1').id !== href.slice(1))) continue;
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
            return {kind,x,y,label:label.slice(0,60),href,
                    checked:!!n.checked,open:!!n.parentElement.open};
        }
    }
    return null;
})"""


def pick(b, path):
    return b.evaluate(f"{PICK}({json.dumps(CHAPTERS.get(path))})")


# On pages with no actionable local links, check that a reader can reach
# an initially offscreen section, then return to the start using the wheel.
READ = r"""(selector => {
    for (const n of document.querySelectorAll(selector)) {
        const r = n.getBoundingClientRect();
        if (r.top < 600 || r.top > 1800 || r.height < 8 || r.width < 8 ||
            r.left >= 800 || r.right <= 0) continue;
        const text = n.textContent.trim().replace(/\s+/g,' ');
        if (text.length < 8) continue;
        window.probeSection = n;
        return text.slice(0,60);
    }
    return null;
})"""

# Prefer the article title and the final data row to a decorative card
# or an unlabelled control on these two Bootstrap examples.
SECTIONS = {
    "/037.html": ("main h2", "Sample blog post"),
    "/038.html": ("tbody tr:last-child", "1,015 random tabular information text"),
}

VISIBLE = """(() => {
    const n = window.probeSection;
    const r = n.getBoundingClientRect();
    const x = (Math.max(0,r.left)+Math.min(800,r.right))/2;
    const y = r.top + Math.min(8,r.height/2);
    return y >= 0 && y < 600 && n.contains(document.elementFromPoint(x,y));
})()"""


def select_heading(b, row):
    # The static cover has neither an internal destination nor overflow.
    # Select the actual heading as a reader preparing to copy it would.
    points = b.evaluate("""(() => {
        const n = document.querySelector("main h1");
        if (!n || n.textContent.trim() !== 'Cover your page.') return null;
        // The text is centred. A press on an empty part of its block
        // does not start a selection in the View.
        const range = document.createRange();
        range.selectNodeContents(n);
        const r = range.getBoundingClientRect();
        const x = Math.ceil(r.left), end = Math.floor(r.right);
        const y = Math.floor(r.top + r.height/2);
        if (![x,end].every(px => document.elementFromPoint(px,y) === n)) return null;
        return [x,y,end];
    })()""")
    if not points:
        raise AssertionError("cover heading not visible")
    x, y, end = points
    if b.chrome:
        mouse = b.client.mouse
        mouse.move(x, y)
        mouse.down()
        try:
            mouse.move(end, y, steps=5)
        finally:
            mouse.up()
        text = b.evaluate("String(getSelection())")
    else:
        text = b.client.call("/lode/drag", dict(x=x, y=y, toX=end, toY=y))
    if text.strip() != "Cover your page.":
        raise AssertionError(f"wrong selection: {text!r}")
    row.update(action="select", label=text.strip(), drag=points)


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
    target = pick(b, path)
    if not target or target["kind"] == "activate":
        # Some archives have a navigation bar consisting entirely of
        # external links. The Rust release archive starts over 6000px down.
        selector, expected = SECTIONS.get(path, ("h1,h2,h3,h4,p,li", None))
        section = b.evaluate(f"{READ}({json.dumps(selector)})")
        if expected and section != expected:
            raise AssertionError(f"missing reading target: {expected}")
        steps = 14 if path == "/054.html" else 3
        for _ in range(steps):
            before = b.evaluate("window.scrollY")
            wheel(460)
            if b.evaluate("window.scrollY") == before:
                break
            if section and b.evaluate(VISIBLE):
                row["section"] = section
            candidate = pick(b, path)
            if candidate and candidate["kind"] != "activate":
                target = candidate
                break
        if not target or target["kind"] == "activate":
            if row.get("section"):
                for _ in range(steps):
                    wheel(-460)
                    if b.evaluate("window.scrollY") == 0:
                        break
                b.expect("window.scrollY", 0)
                b.expect(VISIBLE, False)
            b.open(path)
            target = pick(b, path)
    if not target:
        raise AssertionError("no visible control or link")
    kind = row["action"] = target["kind"]
    row["label"] = target["label"]
    row["at"] = [target["x"], target["y"], b.evaluate("window.scrollY")]
    x, y = target["x"], target["y"]
    if capture:
        (capture / (path[1:4] + ".png")).write_bytes(b.client.screenshot())
    if b.chrome:
        b.client.mouse.click(x, y)
    else:
        b.client.call("/lode/click", {"x": x, "y": y})
    if kind == "chapter":
        b.expect("window.probeClicked")
        b.arrived(path + target["href"])
        b.expect("""(() => {
            const heading = document.querySelector('main h1:target');
            if (!heading || !heading.contains(probeNode)) return false;
            const r = heading.getBoundingClientRect();
            return r.width > 0 && r.height > 0 && r.bottom > 0 && r.top < 600;
        })()""")
        row["to"] = path + target["href"]
        return
    if kind == "navigate":
        b.arrived(target["href"])
        b.expect("document.body.textContent.trim().length > 0")
        if path == "/054.html":
            b.expect("document.title.includes('Announcing Rust 1.90.0')")
        row["to"] = target["href"]
        return
    b.expect("window.probeClicked")
    if kind == "activate" and path == "/036.html":
        select_heading(b, row)
    elif kind == "activate" and row.get("section"):
        row["action"] = "read"
    elif kind == "type":
        b.text("Reader")
        b.expect("probeNode.value.includes('Reader')")
    elif kind == "check":
        b.expect("probeNode.checked", not target["checked"])
    elif kind == "disclosure":
        b.expect("probeNode.parentElement.open", not target["open"])


def completed(row):
    # A click alone, an unknown action or a different task on a pinned
    # page must never fill a gap in the 100-page result.
    if "error" in row or not row.get("keyboard"):
        return False
    path, action = row["path"], row.get("action")
    if path in CHAPTERS:
        return action == "chapter" and row.get("to") == path + CHAPTERS[path]
    if path in SECTIONS:
        return action == "read" and row.get("section") == SECTIONS[path][1]
    if path == "/054.html":
        return action == "navigate" and row.get("to") == "/060.html"
    if path == "/036.html":
        return action == "select" and row.get("label") == "Cover your page."
    return action in ("navigate", "read", "type", "check", "disclosure")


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
        row["completed"] = completed(row)
        if not row["completed"] and "error" not in row:
            print(path, "no verified local task", flush=True)
        results.append(row)
        if i % 10 == 0:
            print("Checked", i, flush=True)
    output.parent.mkdir(exist_ok=True, parents=True)
    output.write_text(json.dumps(results, indent=2) + "\n")
    print(Counter(r.get("action") for r in results))
    print("Scrolled", sum(bool(r.get("scroll")) for r in results))
    failed = sum("error" in r for r in results)
    print(f"{100-failed}/100 interactions passed")
    tasks = sum(r["completed"] for r in results)
    print(f"{tasks}/100 completed a local task")
    if failed or tasks != 100:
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
