"""Protocol checks against a real View, with a second local fixture server."""
import base64
import http.client
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import socket
import subprocess
import sys
import threading
import time
import unittest
from pathlib import Path


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "http://example.invalid/")
            self.end_headers()
            return
        self.send_response(200)
        if self.path == "/blocked":
            self.send_header("Content-Security-Policy", "script-src 'none'")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(b"<!doctype html><title>Fixture</title><script>window.count=17;</script>"
                         b"<a href='/next'>Next</a>")


class Driver(unittest.TestCase):
    def request(self, method, path, body=None, status=200, **headers):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=20)
        try:
            conn.request(method, path, None if body is None else json.dumps(body), headers)
            reply = conn.getresponse()
            result = json.loads(reply.read())["value"]
            self.assertEqual(reply.status, status, result)
            return result
        finally:
            conn.close()

    def setUp(self):
        httpd = HTTPServer(("127.0.0.1", 0), Fixture)
        self.addCleanup(httpd.server_close)
        self.addCleanup(httpd.shutdown)
        threading.Thread(target=httpd.serve_forever, daemon=True).start()
        self.url = f"http://web-platform.test:{httpd.server_port}/"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            self.port = sock.getsockname()[1]
        proc = subprocess.Popen([sys.executable, "-B", str(Path(__file__).with_name("driver.py")),
                                 "--binary", BINARY, "--port", str(self.port),
                                 "--wpt-port", str(httpd.server_port)])
        self.addCleanup(proc.wait, 5)
        self.addCleanup(proc.terminate)
        for _ in range(100):
            try:
                self.assertTrue(self.request("GET", "/status")["ready"])
                break
            except ConnectionRefusedError:
                time.sleep(.05)
        caps = {"capabilities": {"alwaysMatch": {"browserName": "lodestone"}}}
        self.session = "/session/" + self.request("POST", "/session", caps)["sessionId"]
        self.addCleanup(self.request, "DELETE", self.session)

    def test_isolation(self):
        self.request("POST", "/session", {}, 500)
        self.request("GET", "/status", None, 403, Origin="null")
        self.request("GET", "/status", None, 403, Host="example.org")
        self.request("GET", "/session/bad/url", None, 404)
        self.request("POST", self.session + "/timeouts", {"script": 30001}, 400)
        for target in ("file:///etc/hosts", "http://example.org/", self.url + "redirect",
                       f"http://127.0.0.1:{self.port}/status"):
            self.request("POST", self.session + "/url", {"url": target}, 500)
        self.request("POST", self.session + "/url", {"url": self.url + "blocked"})
        self.assertEqual(self.script("return typeof window.count"), "undefined")

    def script(self, source, args=(), mode="sync", status=200):
        return self.request("POST", self.session + "/execute/" + mode,
                            {"script": source, "args": args}, status)

    def test_view_input_bounds(self):
        for x, y in [(-1, 0), (800, 0), (0, 600), (0, True), (1.5, 0)]:
            self.request("POST", self.session + "/lode/click", {"x": x, "y": y}, 400)
            for coords in (dict(x=x, y=y, toX=0, toY=0), dict(x=0, y=0, toX=x, toY=y)):
                self.request("POST", self.session + "/lode/drag", coords, 400)
        self.request("POST", self.session + "/lode/drag", {"x": 1, "y": 2}, 400)
        for text in ["", None, "é" * 129]:
            self.request("POST", self.session + "/lode/text", {"text": text}, 400)
        self.request("POST", self.session + "/url", {"url": self.url})
        for delta in (-601, 601, True, 2.5, None):
            self.request("POST", self.session + "/lode/wheel", {"delta": delta}, 400)
        self.request("POST", self.session + "/lode/click", {"x": 799, "y": 599})
        self.script("document.body.innerHTML='<input>'; document.querySelector('input').focus()")
        self.request("POST", self.session + "/lode/text", {"text": "é" * 128})
        self.assertEqual(self.script("return document.activeElement.value"), "é" * 128)

    def test_pointer_selection(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.script("document.body.innerHTML='<p style=line-height:40px>Select me</p>'")
        coords = dict(x=9, y=35, toX=300, toY=35)
        self.assertEqual(self.request("POST", self.session + "/lode/drag", coords), "Select me")
        self.script("document.body.innerHTML='<div style=font-size:10px;line-height:20px>'"
                    "+ 'é '.repeat(120) + '</div>'")
        coords = dict(x=8, y=16, toX=770, toY=100)
        error = self.request("POST", self.session + "/lode/drag", coords, 500)
        self.assertIn("256 bytes", error["message"])

    def test_link_activation(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.script("document.querySelector('a').focus()")
        self.request("POST", self.session + "/lode/enter", {})
        self.assertEqual(self.request("GET", self.session + "/url"), self.url + "next")

    def test_classic(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.assertEqual(self.request("GET", self.session + "/url"), self.url)
        self.assertEqual(self.request("GET", self.session + "/title"), "Fixture")
        self.assertEqual(self.request("GET", self.session + "/window/handles"), ["main"])
        self.assertEqual(self.script("return [count,arguments[0]]", [{"s": "ä"}]), [17, {"s": "ä"}])
        self.assertEqual(self.script("return Promise.resolve(7)"), 7)
        self.assertEqual(self.script("setTimeout(arguments[0],5,42)", mode="async"), 42)
        self.assertEqual(self.script("throw Error('bad')", status=500)["error"], "javascript error")
        png = base64.b64decode(self.request("GET", self.session + "/screenshot"), validate=True)
        self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")
        self.request("POST", self.session + "/timeouts", {"script": 30})
        self.assertEqual(self.script("", mode="async", status=500)["error"], "script timeout")


if __name__ == "__main__":
    BINARY = sys.argv.pop(1)
    unittest.main()
