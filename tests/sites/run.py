"""Measure the archived pages through WebDriver and enforce the per-page baseline."""
import argparse
import hashlib
from io import BytesIO
import json
from pathlib import Path
import re
from zipfile import ZipFile

import numpy as np
from PIL import Image, ImageChops

from replay import HERE, driver, serve

BASE = HERE / "baseline.json"
MIN_SCORE = 80
MARGIN = 2


def pixels(data):
    with Image.open(BytesIO(data), formats=["PNG"]) as image:
        if image.size != (800, 600):
            raise ValueError(f"wrong viewport: {image.size}")
        return image.convert("RGB")


def similarity(left, right):
    """Mean of local RGB SSIM at original and 1/5 resolution, on 8x8 tiles."""
    scores = []
    for size in [(800, 600), (160, 120)]:
        def blocks(image):
            arr = np.asarray(image.resize(size, Image.Resampling.BOX), dtype=np.float64)
            return arr.reshape(size[1] // 8, 8, size[0] // 8, 8, 3)

        def average(arr):
            return arr.mean(axis=(1, 3), keepdims=True)

        x, y = blocks(left), blocks(right)
        a, b = average(x), average(y)
        c1, c2 = (255 * .01) ** 2, (255 * .03) ** 2
        lightness = (2 * a * b + c1) / (a * a + b * b + c1)
        x, y = x - a, y - b
        structure = (2 * average(x * y) + c2) / (average(x * x + y * y) + c2)
        scores.append(float((lightness * structure).mean()))
    return round(max(0, sum(scores) * 50), 2)


def inventory(size):
    rows = [line.split() for line in (HERE / "selection.txt").read_text().splitlines()
            if line and not line.startswith("#")]
    if len(rows) != 100 or len({url for _, url in rows}) != 100:
        raise ValueError("expected 100 distinct source URLs")
    return {f"{i:03}": "https://" + url for i, (_, url) in enumerate(rows[:size], 1)}


def regressions(old, new):
    if old["inputs"] != new["inputs"] or old["pages"].keys() != new["pages"].keys():
        return ["archive, reference, probe or selection changed"]
    issues = []
    for key, before in old["pages"].items():
        after = new["pages"][key]
        if after["url"] != before["url"] or after["checks"] != before["checks"]:
            issues.append(f"{key} changed URL or coverage")
        if after["score"] < before["score"] - MARGIN:
            issues.append(f"{key} similarity {before['score']} -> {after['score']}")
        lost = set(after["failed"]) - set(before["failed"])
        if lost:
            issues.append(f"{key} newly failed {sorted(lost)}")
        if before["usable"] and not after["usable"]:
            issues.append(f"{key} no longer usable")
    return issues


def measure(client, origin, key, reference, expected, probe, out):
    source = f"{origin}/{key}.html"
    client.goto(source)
    actual = pixels(client.screenshot())
    actual.save(out / f"{key}.png")
    score = similarity(reference, actual)
    if score < 100:
        ImageChops.difference(reference, actual).save(out / f"{key}-diff.png")
    result = client.evaluate(probe)
    result["scroll"] = client.evaluate("() => window.scrollY") > 20
    checks = {"title": result["title"] == expected["title"],
              "heading": result["heading"] == expected["heading"],
              "paint": any(lo != hi for lo, hi in actual.getextrema())}
    for name in ("box", "link", "scroll", "form", "checkbox", "search"):
        if expected.get(name) is True:
            checks[name] = result.get(name) is True
    if href := expected.get("target"):
        if not re.fullmatch(r"/[0-9]{3}\.html", href):
            raise ValueError("expected internal link")
        # Run keyboard activation in a fresh document. A previous interaction
        # can otherwise steal focus asynchronously (SQLite's 30 ms search timer).
        client.goto(source)
        checks["navigate"] = client.follow(href, origin + href)
    failed = sorted(name for name, ok in checks.items() if not ok)
    return {"score": score, "checks": sorted(checks), "failed": failed,
            "usable": not failed and score >= MIN_SCORE}


def sha(name):
    return hashlib.sha256((HERE / name).read_bytes()).hexdigest()


def run(args):
    inputs = {path: sha(path) for path in ["pages.zip", "reference.zip", "probe.js", "selection.txt"]}
    urls = inventory(10 if args.pilot else 100)
    out = args.output
    out.mkdir(exist_ok=True, parents=True)
    results = {}
    errors = []
    with ZipFile(HERE / "reference.zip") as refs, serve() as origin, driver(args.binary, origin) as client:
        meta = json.loads(refs.read("expected.json"))
        if (meta["archive"] != inputs["pages.zip"] or meta["probe"] != inputs["probe.js"]
                or meta["selection"] != inputs["selection.txt"]
                or not urls.keys() <= meta["pages"].keys()):
            raise ValueError("stale reference captures")
        probe = (HERE / "probe.js").read_text()
        for key, url in urls.items():
            ref = pixels(refs.read(f"{key}.png"))
            try:
                row = measure(client, origin, key, ref, meta["pages"][key], probe, out)
            except (RuntimeError, ValueError, OSError) as exc:
                errors.append(f"{key} {url}: {exc}")
                print(errors[-1], flush=True)
                continue
            row["url"] = url
            results[key] = row
            print(key, row["score"], row["failed"], flush=True)
    report = {"chromium": meta["chromium"], "inputs": inputs, "pages": results,
              "usable": sum(row["usable"] for row in results.values())}
    text = json.dumps(report, indent=2, sort_keys=True) + "\n"
    (out / "results.json").write_text(text)
    if errors or results.keys() != urls.keys():
        raise SystemExit("incomplete run\n" + "\n".join(errors))
    print(f"Usable: {report['usable']} / {len(results)}")
    if args.record:
        BASE.write_text(text)
    elif not args.pilot:
        problems = regressions(json.loads(BASE.read_text()), report)
        if problems:
            raise SystemExit("\n".join(problems))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--output", type=Path, default=Path("site-results"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--record", action="store_true")
    mode.add_argument("--pilot", action="store_true")
    run(parser.parse_args())
