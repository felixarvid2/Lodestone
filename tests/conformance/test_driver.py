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

    def find(self, selector, root="", plural=False, status=200):
        path = self.session + root + ("/elements" if plural else "/element")
        return self.request("POST", path, {"using": "css selector", "value": selector}, status)

    @staticmethod
    def node(ref):
        return "/element/" + ref["element-6066-11e4-a52e-4f735466cecf"]

    def test_elements_and_script_identity(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        root = self.node(self.find("body"))
        link = self.find("a", root)
        path = self.session + self.node(link)
        self.assertEqual(self.find("a", plural=True), [link])
        self.assertEqual(self.find("aside", plural=True), [])
        self.assertEqual(self.find("aside", status=404)["error"], "no such element")
        self.assertEqual(self.find("[", status=400)["error"], "invalid selector")
        self.assertEqual(self.request("GET", path + "/name"), "a")
        self.assertEqual(self.request("GET", path + "/text"), "Next")
        self.assertEqual(self.request("GET", path + "/attribute/href"), "/next")
        self.assertIsNone(self.request("GET", path + "/attribute/missing"))
        self.assertEqual(self.request("GET", path + "/property/href"), self.url + "next")
        self.assertEqual(self.request("GET", path + "/css/display"), "inline")
        self.assertTrue(self.request("GET", path + "/enabled"))
        self.assertFalse(self.request("GET", path + "/selected"))
        self.assertEqual(self.script("return [document.querySelector('a')]"), [link])
        self.assertEqual(self.script("return arguments[0].nested[0].textContent",
                                     [{"nested": [link]}]), "Next")
        self.assertEqual(self.script("arguments[0](document.querySelector('a'))",
                                     mode="async"), link)
        self.request("POST", path + "/click", {})
        self.assertEqual(self.request("GET", self.session + "/url"), self.url + "next")

    def test_stale_detached_or_replaced(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        link = self.find("a")
        path = self.session + self.node(link)
        self.script("window.old = arguments[0]; old.remove()", [link])
        self.assertEqual(self.request("GET", path + "/rect", status=404)["error"],
                         "stale element reference")
        self.script("document.body.append(old)")
        self.assertEqual(self.find("a"), link)
        self.request("POST", self.session + "/url", {"url": self.url})
        self.assertNotEqual(self.find("a"), link)
        self.assertEqual(self.script("return 1", [link], status=404)["error"],
                         "stale element reference")
        self.assertEqual(self.request("GET", path + "/name", status=404)["error"],
                         "stale element reference")
        self.request("GET", self.session + "/element/bad/text", status=404)

    def test_element_geometry_and_interception(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.script("""
          document.body.innerHTML='<div id="target" style="position:absolute;left:777px;top:50px;width:50px;height:20px;background:red"></div>';
        """)
        path = self.session + self.node(self.find("#target"))
        self.assertEqual(self.request("GET", path + "/rect"),
                         {"x": 777, "y": 50, "width": 50, "height": 20})
        png = base64.b64decode(self.request("GET", path + "/screenshot"), validate=True)
        self.assertEqual(int.from_bytes(png[16:20], "big"), 23)
        self.assertEqual(int.from_bytes(png[20:24], "big"), 20)
        self.script("""
          const cover=document.createElement('div');
          cover.style.cssText='position:fixed;inset:0;background:blue;z-index:10';
          document.body.append(cover);
        """)
        self.assertEqual(self.request("POST", path + "/click", {}, 400)["error"],
                         "element click intercepted")
        self.script("document.getElementById('target').style.display='none'")
        self.request("GET", path + "/screenshot", status=400)

    def test_element_scrolling_focus_and_implicit_wait(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.request("POST", self.session + "/timeouts", {"implicit": 1200})
        self.script("""
          setTimeout(() => {
            document.body.innerHTML='<div style="height:1200px"></div><input id="late"><input id="off" disabled>';
          },80)
        """)
        late = self.find("#late")
        disabled = self.session + self.node(self.find("#off"))
        self.assertFalse(self.request("GET", disabled + "/enabled"))
        self.assertEqual(self.request("GET", disabled + "/attribute/disabled"), "true")
        path = self.session + self.node(late)
        self.request("POST", path + "/click", {})
        self.assertEqual(self.request("GET", self.session + "/element/active"), late)
        self.assertGreater(self.script("return scrollY"), 0)

    def test_element_limits_and_literal_selector(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.find("a" * 4097, status=400)
        self.request("POST", self.session + "/element", {"using": "xpath", "value": "*"}, 400)
        self.find("a'],window.count=50,//", status=400)
        self.assertEqual(self.script("return count"), 17)
        self.script("document.body.innerHTML='<b>z</b>'.repeat(513)")
        self.assertEqual(self.find("b", plural=True, status=500)["error"], "unknown error")
        self.assertEqual(self.script("return count"), 17)

    def test_text_entry_and_clear_use_view(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.script("""
          document.body.innerHTML='<input id="a" value="hi" maxlength="5"><textarea></textarea>' +
            '<input id="b" readonly><input id="c" disabled><input type="file">';
          window.events = [];
          document.addEventListener('input', e => events.push(e.inputType));
        """)
        path = self.session + self.node(self.find("#a"))
        self.request("POST", path + "/value", {"text": " där!"})
        self.assertEqual(self.request("GET", path + "/property/value"), "hi dä")
        self.request("POST", path + "/clear", {})
        self.assertEqual(self.request("GET", path + "/property/value"), "")
        self.assertEqual(self.script("return events"), ["insertText", "deleteContentBackward"])
        for text in ("ä" * 129, "\ue006", 0):
            self.request("POST", path + "/value", {"text": text}, 400)
        for selector in ("#b", "#c", "input[type=file]"):
            field = self.session + self.node(self.find(selector))
            self.request("POST", field + "/value", {"text": "no"}, 400)
            self.request("POST", field + "/clear", {}, 400)
        area = self.session + self.node(self.find("textarea"))
        self.request("POST", area + "/value", {"text": "line 1\nline 2"})
        self.assertEqual(self.request("GET", area + "/property/value"), "line 1\nline 2")
        self.script("document.querySelector('textarea').onbeforeinput = e => e.preventDefault()")
        self.request("POST", area + "/clear", {})
        self.assertEqual(self.request("GET", area + "/property/value"), "line 1\nline 2")

    def test_focus_redirect_and_checked_state(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        self.script("""
          document.body.innerHTML='<input id="from"><input id="to"><input type="checkbox">';
          document.getElementById("from").onfocus = () => document.getElementById("to").focus();
        """)
        src = self.session + self.node(self.find("#from"))
        self.request("POST", src + "/value", {"text": "wrong target"}, 400)
        self.assertEqual(self.script("return document.getElementById('to').value"), "")
        check = self.session + self.node(self.find("input[type=checkbox]"))
        self.assertFalse(self.request("GET", check + "/selected"))
        self.request("POST", check + "/click", {})
        self.assertTrue(self.request("GET", check + "/selected"))
        self.assertIsNone(self.request("GET", check + "/attribute/checked"))
        self.assertTrue(self.request("GET", check + "/property/checked"))

    def test_document_handle_cap(self):
        self.request("POST", self.session + "/url", {"url": self.url})
        for _ in range(8):
            self.script("document.body.innerHTML='<i></i>'.repeat(512)")
            items = self.find("i", plural=True)
            self.assertEqual(len(items), 512)
        self.assertEqual(self.find("i"), items[0])
        self.assertIn("element limit", self.find("body", status=500)["message"])
        self.assertEqual(self.find("i"), items[0])
        self.request("POST", self.session + "/url", {"url": self.url})
        self.assertTrue(self.find("body"))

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
