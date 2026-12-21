"""Cross-check Classic element screenshots against full 800 × 600 captures."""
import argparse
import base64
from io import BytesIO
import math
from pathlib import Path

from PIL import Image

from replay import driver, serve
from run import inventory


def check(client, key):
    # Some documents only have a visually hidden heading. Prefer an in-view
    # heading, then a header, without scrolling between the two captures.
    for selector in ("h1,h2,h3", "header"):
        refs = client.call("/elements", {"using": "css selector", "value": selector})
        for ref in refs[:12]:
            path = "/element/" + ref["element-6066-11e4-a52e-4f735466cecf"]
            rect = client.call(path + "/rect")
            x, y, w, h = (rect[k] for k in ("x", "y", "width", "height"))
            if min(w, h) < 1 or x >= 800 or y >= 600 or x + w <= 0 or y + h <= 0:
                continue
            bounds = (max(0, math.floor(x)), max(0, math.floor(y)),
                      min(800, math.ceil(x + w)), min(600, math.ceil(y + h)))
            data = base64.b64decode(client.call(path + "/screenshot"), validate=True)
            with Image.open(BytesIO(client.screenshot()), formats=["PNG"]) as window:
                if window.size != (800, 600):
                    raise ValueError(f"{key}: wrong viewport")
                expected = window.crop(bounds).convert("RGBA")
            with Image.open(BytesIO(data), formats=["PNG"]) as clip:
                if (clip.size != expected.size
                        or clip.convert("RGBA").tobytes() != expected.tobytes()):
                    raise ValueError(f"{key}: element differs from viewport at {bounds}")
            return
    raise ValueError(f"{key}: no visible heading or header")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    pages = inventory(100)
    with serve() as origin, driver(parser.parse_args().binary, origin) as client:
        for key in pages:
            client.goto(f"{origin}/{key}.html")
            check(client, key)
    print(f"{len(pages)} element screenshots matched the viewport pixel for pixel")
