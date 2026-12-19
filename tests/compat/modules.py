"""Run the same module graph as script_modules::part_32_against_chromium."""
import shutil
from pathlib import Path

from playwright.sync_api import sync_playwright


def main():
    root = Path(__file__).with_name("modules")
    types = {".js": "text/javascript", ".html": "text/html",
             ".css": "text/css", ".json": "application/json"}
    routes = {"https://a.test/app/" + f.name: f for f in root.iterdir()}

    def serve(route):
        path = routes.get(route.request.url)
        if path is None:
            route.fulfill(status=404, body="")
        else:
            route.fulfill(content_type=types[path.suffix], body=path.read_bytes())

    with sync_playwright() as api:
        browser = api.chromium.launch(
            executable_path=shutil.which("chromium") or shutil.which("google-chrome")
        )
        print("Chromium", browser.version)
        page = browser.new_page()
        page.route("**/*", serve)
        output = []
        page.on("console", lambda m: output.append(m.text) if m.type == "log" else None)
        page.on("pageerror", lambda e: output.append(str(e)))
        page.goto("https://a.test/app/page.html")
        page.wait_for_function("() => globalThis.finished", timeout=15000)
        browser.close()
        print(*output, sep="\n")
        if output != ["pass " + k for k in ("maps", "computed", "json", "css", "types")]:
            raise SystemExit(1)


if __name__ == "__main__":
    main()
