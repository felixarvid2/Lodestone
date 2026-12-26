"""Launch upstream wptrunner against the pinned checkout and local Classic endpoint."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import sys

import wpt_baseline

HERE = Path(__file__).resolve().parent
REV = "f85d2804f3a5e92a65afdb3f8d6db6d9eaf3c0c3"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--output", type=Path, default=Path("wpt-results.json"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--record", action="store_true")
    mode.add_argument("--explore", action="store_true",
                      help="pass test selection to wptrunner without changing CI floors")
    parser.add_argument("--server", action="store_true",
                        help="with --explore: all WPT names and ports, TLS, cookies and WebSockets")
    args, extra = parser.parse_known_args()
    if args.server:
        if not args.explore:
            parser.error("--server is for --explore")
        try:
            known = socket.gethostbyname("www1.web-platform.test") == "127.0.0.1"
        except OSError:
            known = False
        if not known:
            parser.error("the system does not know the WPT names (see README.md)")
    if not args.explore:
        extra.extend(["--include-file", str(wpt_baseline.SELECTION)])
    root = args.suite.resolve()
    sha = subprocess.check_output(["git", "-C", root, "rev-parse", "HEAD"], text=True).strip()
    if sha != REV:
        raise SystemExit(f"expected wpt at {REV}, got {sha}")
    sys.path.insert(0, str(root))
    sys.path.insert(0, str(root / "tools"))
    import localpaths  # upstream Python path bootstrap
    from wptrunner import wptrunner

    certs = root / "tools" / "certs"
    ports = {"http": ["auto", "auto"], "http-local": [], "http-public": [],
             "https": ["auto", "auto"], "https-local": [], "https-public": ["auto"],
             "h2": [], "ws": [], "wss": [],
             "webtransport-h3": [], "websocket-h3": [],
             "websocket-h3-https": [], "dns": []}
    types = ["testharness", "reftest"]
    if args.server:
        os.environ["LODESTONE_WPT_SERVER"] = "1"
        # The platform verifier of the page host reads the trusted roots from here.
        os.environ["SSL_CERT_FILE"] = str(certs / "cacert.pem")
        # Those that the runner does not start still have numbers, which test files name.
        ports = {kind: ["auto"] * (len(numbers) or 1) for kind, numbers in ports.items()}
        types.append("crashtest")
    sys.argv[1:] = [
        "--product", "lodestone", "--binary", str(args.binary.resolve()),
        "--webdriver-binary", str(HERE / "driver.py"),
        "--tests", str(root), "--metadata", str(root), "--manifest", str(root / "MANIFEST.json"),
        "--no-manifest-download", "--no-pause-after-test",
        "--ssl-type", "pregenerated", "--ca-cert-path", str(certs / "cacert.pem"),
        "--host-key-path", str(certs / "web-platform.test.key"),
        "--host-cert-path", str(certs / "web-platform.test.pem"),
        "--no-restart-on-unexpected", "--no-restart-on-new-group", "--no-fail-on-unexpected",
        "--log-wptreport", str(args.output.resolve()), "--log-mach", "-",
        *([] if "--test-types" in extra else ["--test-types", *types]), *extra,
    ]
    # WPT templates require HTTPS ports even on HTTP pages. Only the primary
    # HTTP port is reachable from the View. Never replace user configuration.
    config = root / "config.json"
    with config.open("x") as out:
        json.dump({"ports": ports}, out)
    try:
        code = wptrunner.main()
    finally:
        config.unlink()
    if code:
        raise SystemExit(code)
    if not args.explore:
        wpt_baseline.verify(args.output, REV, args.record)


if __name__ == "__main__":
    main()
