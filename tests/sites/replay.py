"""Loopback-only fixture server, Classic client and optional Chromium recorder."""
import base64
from contextlib import contextmanager
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import threading
import time
from urllib.parse import urlsplit
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
MIME = {"css": "text/css", "html": "text/html", "svg": "image/svg+xml", "jpg": "image/jpeg"}
CSP = ("default-src 'none'; script-src 'unsafe-inline'; style-src 'self' 'unsafe-inline'; "
       "img-src 'self' data:; form-action 'none'; base-uri 'none'")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        path = urlsplit(self.path).path
        if path not in self.server.files:
            self.send_error(404)
            return
        data = self.server.files[path]
        self.send_response(200)
        self.send_header("Content-Type", MIME[path.rsplit(".", 1)[1]] + "; charset=utf-8")
        self.send_header("Content-Security-Policy", CSP)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        try:
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            # A navigation may cancel a pending subresource.
            pass


@contextmanager
def serve(*, workflows=False, instrument=b""):
    with ZipFile(HERE / "pages.zip") as archive:
        if sum(item.file_size for item in archive.infolist()) > 32 << 20:
            raise ValueError("archive over 32 MiB")
        files = {"/" + name: archive.read(name) for name in archive.namelist()}
    if workflows:
        files["/search.html"] = (HERE / "search.html").read_bytes()
    if instrument:
        for path in files:
            if path.endswith(".html"):
                files[path] += instrument
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.files = files
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


class Classic:
    def __init__(self, port):
        self.port = port
        self.prefix = ""

    def call(self, cmd, data=None, method=None):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=35)
        try:
            conn.request(method or ("GET" if data is None else "POST"), self.prefix + cmd,
                         None if data is None else json.dumps(data))
            reply = conn.getresponse()
            result = json.loads(reply.read())["value"]
            if reply.status != 200:
                raise RuntimeError(f"{cmd}: {result}")
            return result
        finally:
            conn.close()

    def goto(self, url):
        self.call("/url", {"url": url})

    def evaluate(self, script):
        return self.call("/execute/sync", {"script": "return (" + script + ")()", "args": []})

    def screenshot(self):
        return base64.b64decode(self.call("/screenshot"), validate=True)

    def follow(self, href, url):
        selector = json.dumps(f'a[href="{href}"]')
        focus = """() => {
            const links = Array.from(document.querySelectorAll(%s));
            const a = links.find(n => n.getBoundingClientRect().width > 0 &&
                                     n.getBoundingClientRect().height > 0);
            if (!a) return false;
            a.focus();
            return document.activeElement === a;
        }""" % selector
        if not self.evaluate(focus):
            return False
        self.call("/lode/enter", {})
        return self.call("/url") == url


@contextmanager
def driver(binary, origin):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    command = [sys.executable, "-B", str(HERE.parent / "conformance/driver.py"),
               "--binary", str(binary.resolve()), "--port", str(port),
               "--wpt-port", str(urlsplit(origin).port)]
    with subprocess.Popen(command) as proc:
        client = Classic(port)
        try:
            for _ in range(100):
                if proc.poll() is not None:
                    raise RuntimeError("driver exited")
                try:
                    if client.call("/status")["ready"]:
                        break
                except ConnectionRefusedError:
                    time.sleep(.05)
            session = client.call("/session", {"capabilities": {
                "alwaysMatch": {"browserName": "lodestone"}}})
            client.prefix = "/session/" + session["sessionId"]
            yield client
            client.call("", method="DELETE")
        finally:
            proc.terminate()


@contextmanager
def chromium():
    from playwright.sync_api import sync_playwright
    with sync_playwright() as api:
        browser = api.chromium.launch(executable_path=shutil.which("chromium") or
                                      shutil.which("google-chrome"))
        try:
            yield browser
        finally:
            browser.close()


@contextmanager
def tab(browser, origin):
    ctx = browser.new_context(viewport={"width": 800, "height": 600}, device_scale_factor=1,
                              service_workers="block", locale="en-US", timezone_id="UTC")
    ctx.route("**/*", lambda route: route.continue_() if route.request.url.startswith(origin + "/")
              else route.abort())
    try:
        page = ctx.new_page()
        page.set_default_timeout(10000)
        yield page
    finally:
        ctx.close()
