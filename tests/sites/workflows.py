"""Small end-to-end checks, separate from the 100-page similarity score."""
import argparse
import json
from pathlib import Path
import time

from replay import chromium, driver, serve, tab


class Browser:
    """Issue real input to either host, using identical CSS-pixel coordinates."""

    def __init__(self, client, origin, chrome=False):
        self.client = client
        self.origin = origin
        self.chrome = chrome

    def open(self, path):
        self.client.goto(self.origin + path)
        self.arrived(path)

    def evaluate(self, expression):
        return self.client.evaluate("() => (" + expression + ")")

    def expect(self, expression, expected=True):
        deadline = time.monotonic() + 3
        while True:
            result = self.evaluate(expression)
            if result == expected and type(result) is type(expected):
                return
            if time.monotonic() >= deadline:
                raise AssertionError(f"{expression}: expected {expected!r}, got {result!r}")
            time.sleep(.025)

    def arrived(self, path):
        if self.chrome:
            self.client.wait_for_url(self.origin + path, wait_until="load", timeout=5000)
        self.expect("location.href", self.origin + path)
        self.expect("document.readyState", "complete")

    def click(self, selector):
        coords = self.evaluate("""(() => {
            const node = document.querySelector(%s);
            if (!node) return null;
            const r = node.getBoundingClientRect();
            if (!(r.width > 0 && r.height > 0)) return null;
            return [Math.floor(r.x + r.width / 2), Math.floor(r.y + r.height / 2)];
        })()""" % json.dumps(selector))
        if not coords or not (0 <= coords[0] < 800 and 0 <= coords[1] < 600):
            raise AssertionError(f"{selector}: no visible click target at {coords}")
        x, y = coords
        if self.chrome:
            self.client.mouse.click(x, y)
        else:
            self.client.call("/lode/click", {"x": x, "y": y})

    def text(self, value):
        if self.chrome:
            self.client.keyboard.insert_text(value)
        else:
            self.client.call("/lode/text", {"text": value})

    def enter(self):
        if self.chrome:
            self.client.keyboard.press("Enter")
        else:
            self.client.call("/lode/enter", {})


def documentation(b):
    # A local, authored index replaces the remote search backend. After the
    # first navigation every target and disclosure is from the archived site.
    b.open("/search.html")
    b.click("input")
    b.text("SqLite")
    b.enter()
    b.expect("document.querySelector('#status').textContent", "1 match")
    b.expect("document.querySelectorAll('li:not([hidden])').length", 1)
    b.click("li:not([hidden]) a")
    b.arrived("/011.html")
    b.expect("document.title", "SQLite Documentation")
    b.click('a[href="/014.html"]')
    b.arrived("/014.html")
    b.expect("document.querySelector('details').open", False)
    height = "document.querySelector('details').getBoundingClientRect().height"
    closed = b.evaluate(height)
    b.click("details summary")
    b.expect("document.querySelector('details').open")
    b.expect(f"{height} > {closed}")
    b.expect("document.querySelector('#toc_sub a').getBoundingClientRect().width > 0")
    b.click("details summary")
    b.expect("document.querySelector('details').open", False)
    b.expect(height, closed)


def search_menu(b):
    b.open("/001.html")
    b.click("#search_menubutton a")
    b.expect("document.activeElement.id", "searchbox")
    b.text("index")
    b.expect("new FormData(document.querySelector('#searchmenu form')).get('q')", "index")
    b.click("#search_menubutton a")
    b.expect("document.querySelector('#searchmenu').getBoundingClientRect().height", 0)
    b.click('.menu a[href="/011.html"]')
    b.arrived("/011.html")
    b.expect("document.title", "SQLite Documentation")


def form(b):
    # The archive has no backend. Observe the browser's own validation and
    # cancel the successful submit at the form boundary, before any request.
    b.open("/035.html")
    b.evaluate("""(() => {
        window.events = [];
        const f = document.querySelector('form');
        f.addEventListener('invalid', e => events.push('invalid:' + e.target.id), true);
        f.addEventListener('submit', e => {
            e.preventDefault();
            events.push('submit:' + e.submitter.type);
        });
    })()""")
    b.click("#floatingInput")
    b.text("reader")
    b.click('button[type="submit"]')
    b.expect("events", ["invalid:floatingInput"])
    b.click("#floatingInput")
    b.text("@example.invalid")
    b.expect("document.querySelector('#floatingInput').value", "reader@example.invalid")
    b.click("#checkDefault")
    b.expect("document.querySelector('#checkDefault').checked")
    b.click('button[type="submit"]')
    b.expect("events", ["invalid:floatingInput", "submit:submit"])
    b.arrived("/035.html")


def news(b):
    b.open("/047.html")
    b.click('nav a[href="/048.html"]')
    b.arrived("/048.html")
    b.expect("document.title.startsWith('Quickstart |')")
    b.click('nav a[href="/047.html"]')
    b.arrived("/047.html")
    b.expect("document.title.startsWith('News |')")


def shop(b):
    # The published sample has no cart backend. Observe the requested
    # quantity at the boundary of the actual product button.
    b.open("/041.html")
    b.expect("document.querySelector('section h1').textContent", "Shop item template")
    b.expect("document.querySelector('section h1 + div span:last-child').textContent", "$40.00")
    b.evaluate("""(() => {
        const input = document.getElementById("inputQuantity");
        input.value = "";
        input.nextElementSibling.addEventListener("click", () => {
            window.requestedQuantity = input.value;
        });
    })()""")
    if b.chrome:
        b.client.mouse.wheel(0, 360)
        b.client.wait_for_timeout(120)
    else:
        b.client.call("/lode/wheel", {"delta": 360})
    b.click("#inputQuantity")
    b.text("3")
    b.click("#inputQuantity + button")
    b.expect("window.requestedQuantity", "3")


def run(browser):
    for case in (documentation, search_menu, form, news, shop):
        case(browser)
        print(f"PASS {case.__name__}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--chromium", action="store_true", help="also check a local Chromium")
    args = parser.parse_args()
    with serve(workflows=True) as origin:
        if args.chromium:
            with chromium() as engine, tab(engine, origin) as page:
                run(Browser(page, origin, True))
        with driver(args.binary, origin) as client:
            run(Browser(client, origin))
