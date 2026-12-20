"""Generate Chromium reference captures from the archive, never from a live site."""
import argparse
import hashlib
import json
from zipfile import ZipFile, ZipInfo

from replay import HERE, chromium, serve, tab


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pilot", action="store_true")
    args = parser.parse_args()
    size = 10 if args.pilot else 100
    archive = (HERE / "pages.zip").read_bytes()
    probe = (HERE / "probe.js").read_text()
    meta = {"selection": hashlib.sha256((HERE / "selection.txt").read_bytes()).hexdigest(),
            "pages": {}, "archive": hashlib.sha256(archive).hexdigest(),
            "probe": hashlib.sha256(probe.encode()).hexdigest()}
    temp = HERE / "reference.tmp"
    with serve() as origin, chromium() as browser, ZipFile(temp, "w") as out:
        meta["chromium"] = browser.version
        for num in range(1, size + 1):
            key = f"{num:03}"
            with tab(browser, origin) as page:
                source = origin + "/" + key + ".html"
                response = page.goto(source)
                if not response.ok or page.evaluate("document.styleSheets.length") < 1:
                    raise RuntimeError(f"{key}: bad document or missing CSS")
                data = page.screenshot(animations="disabled")
                result = page.evaluate(probe)
                result["scroll"] = page.evaluate("window.scrollY") > 20
                href = result.get("target")
                if href:
                    # Isolate keyboard navigation from timers started by the probe.
                    with tab(browser, origin) as fresh:
                        fresh.goto(source)
                        fresh.locator(f'a[href="{href}"]:visible').first.focus()
                        fresh.keyboard.press("Enter")
                        fresh.wait_for_url(origin + href)
                if not result["title"] or any(k in result and result[k] is not True
                                             for k in ("form", "checkbox", "search")):
                    raise ValueError(f"{key}: {result}")
                print(key, result["title"][:45], len(data), href or "", flush=True)
                meta["pages"][key] = result
                out.writestr(ZipInfo(key + ".png"), data)
        out.writestr(ZipInfo("expected.json"), json.dumps(meta, sort_keys=True))
    temp.replace(HERE / "reference.zip")


if __name__ == "__main__":
    main()
