"""Run the same probes as script_storage::part_30_against_chromium.

Requires Playwright for Python and a local chromium or google-chrome.
The page and all its data live only in a fresh browser context.
"""
import shutil
from pathlib import Path

from playwright.sync_api import sync_playwright


def main():
    source = Path(__file__).with_name("part30.js").read_text(encoding="utf-8")
    with sync_playwright() as api:
        browser = api.chromium.launch(
            executable_path=shutil.which("chromium") or shutil.which("google-chrome")
        )
        print("Chromium", browser.version)
        page = browser.new_page()
        page.route("**/*", lambda route: route.fulfill(content_type="text/html", body="<!doctype html><body>"))
        page.goto("https://a.test/")
        output = []
        page.on("console", lambda msg: output.append(msg.text))
        page.add_script_tag(content="window.probes = " + source)
        page.evaluate("() => {window.probes.then(() => window.finished = true)}")
        page.wait_for_function("() => window.finished", timeout=15000)
        browser.close()
        print(*output, sep="\n")
        if output != ["pass " + k for k in ("patterns", "namespaces", "bodies", "iteration", "versions")]:
            raise SystemExit(1)


if __name__ == "__main__":
    main()
