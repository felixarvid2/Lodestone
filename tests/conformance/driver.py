"""Loopback-only, one-window WebDriver Classic endpoint for local WPT."""
import argparse
import json
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import unquote
import resource
import secrets
import signal
import subprocess
import sys
import tempfile
import time

ELEMENTS = Path(__file__).with_name("elements.js").read_text(encoding="utf-8")
ELEMENT_ERRORS = {
    "invalid element state": 400, "invalid selector": 400, "no such element": 404, "stale element reference": 404,
    "element click intercepted": 400, "element not interactable": 400,
}

MAX_BODY = 1 << 20
MAX_RESULT = 12 << 20
MAX_TIMEOUT = 30_000


class Error(Exception):
    def __init__(self, status, code, message):
        super().__init__(message)
        self.status, self.code = status, code


def invalid(message):
    raise Error(400, "invalid argument", message)


def alarm(*_):
    raise TimeoutError()


class Session:
    def __init__(self, binary, port, server=()):
        self.id = secrets.token_hex(16)
        self.element_slot = "__wdElements" + secrets.token_hex(16)
        self.timeout = {"implicit": 0, "pageLoad": 15000, "script": 10000}
        self.command = [binary, str(port)]
        if server:
            self.command += ["--server", *server]
        self.proc = None
        self.errors = None

    def start(self):
        self.close()
        self.errors = tempfile.TemporaryFile()
        self.proc = subprocess.Popen(self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.errors)

    def close(self):
        if self.proc is not None:
            self.proc.kill()
            self.proc.wait()
            self.proc.stdin.close()
            self.proc.stdout.close()
            self.proc = None
            self.errors.seek(0)
            text = self.errors.read(MAX_BODY).decode(errors="replace")
            self.errors.close()
            sys.stderr.write(text)
            return text
        return ""

    def call(self, op, **args):
        # Keep the Classic session and timeouts, never a previous WPT realm,
        # origin store, or a previous navigation's native memory.
        if self.proc is None or op == "navigate":
            self.start()
        try:
            signal.setitimer(signal.ITIMER_REAL, 2 + self.timeout[
                "pageLoad" if op == "navigate" else "script"] / 1000)
            self.proc.stdin.write(json.dumps(dict(op=op, **args)).encode() + b"\n")
            self.proc.stdin.flush()
            line = self.proc.stdout.readline(MAX_RESULT + 1)
            if not line or len(line) > MAX_RESULT:
                raise BrokenPipeError()
            reply = json.loads(line)
        except (BrokenPipeError, TimeoutError, ValueError) as exc:
            text = self.close()
            if isinstance(exc, TimeoutError):
                raise Error(500, "timeout", "page host timed out") from exc
            raise Error(500, "unknown error", "page host failed\n" + text[-600:]) from exc
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0)
        if "error" in reply:
            code = "javascript error" if op == "evaluate" else "unknown error"
            raise Error(500, code, reply["error"])
        return reply["value"]

    def execute(self, body, asynchronous):
        script, args = body.get("script"), body.get("args")
        if not isinstance(script, str) or not isinstance(args, list):
            invalid("expected script and args")
        key = "__wd" + secrets.token_hex(16)
        deadline = time.monotonic() + self.timeout["script"] / 1000
        # Resolve callbacks and promises in the page itself. Never read a
        # console marker, which can be truncated or emitted by another task.
        source = """
        (() => {
          const key = %s, wd = %s(%s, %s);
          const async = %s;
          const failed = e => {
            window[key] = JSON.stringify({error:true, value:String(e), code:e?.driverError});
          };
          const finish = (error, value) => {
            if (window[key] === null) {
              try { window[key] = JSON.stringify({error, value}, wd.replace); }
              catch (e) { failed(e); }
            }
          };
          window[key] = null;
          try {
            const args = JSON.parse(%s, wd.revive);
            if (async) args.push(v => finish(false, v));
            const result = (function() {
        %s
            }).apply(window, args);
            if (!async || (result && typeof result.then === 'function'))
              Promise.resolve(result).then(v => finish(false,v), e => finish(true,String(e)));
          } catch(e) { if (window[key] === null) failed(e); }
          return "null";
        })()
        """ % (json.dumps(key), ELEMENTS, json.dumps(self.element_slot), json.dumps(secrets.token_hex(16)),
               json.dumps(asynchronous), json.dumps(json.dumps(args)), script)
        self.call("evaluate", source=source)
        while True:
            result = self.call("evaluate", source=(
                f"(() => {{const v=window.{key}; if(v!==null) delete window.{key};"
                "return v===null?'null':v;})()"))
            if result is not None:
                if not isinstance(result, dict) or type(result.get("error")) is not bool:
                    raise Error(500, "javascript error", "invalid result envelope")
                if result["error"]:
                    code = result.get("code")
                    if isinstance(code, str) and code in ELEMENT_ERRORS:
                        raise Error(ELEMENT_ERRORS[code], code, code)
                    if code == "element limit exceeded":
                        raise Error(500, "unknown error", code)
                    raise Error(500, "javascript error", str(result.get("value")))
                return result.get("value")
            if time.monotonic() >= deadline:
                self.call("evaluate", source=f"delete window.{key};'null'")
                raise Error(500, "script timeout", "callback did not complete")
            time.sleep(.01)

    def element(self, op, node=None, name=None, selector=None):
        data = {"op": op, "id": node, "name": name, "selector": selector}
        return self.execute({"script": "return wd.run(arguments[0]);", "args": [data]}, False)

    def find(self, op, node, body):
        selector = body.get("value")
        if (body.get("using") != "css selector" or not isinstance(selector, str)
                or len(selector.encode("utf-8")) > 4096):
            invalid("expected CSS selector up to 4096 bytes")
        deadline = time.monotonic() + self.timeout["implicit"] / 1000
        while True:
            result = self.element(op, node, selector=selector)
            if result:
                return result
            if time.monotonic() >= deadline:
                if op == "elements":
                    return []
                raise Error(404, "no such element", "no element matched")
            time.sleep(.02)

    def element_command(self, method, parts, body):
        if method == "POST" and len(parts) == 1 and parts[0] in ("element", "elements"):
            return self.find(parts[0], None, body)
        if method == "GET" and parts == ["element", "active"]:
            return self.element("active")
        if len(parts) >= 3 and parts[0] == "element":
            node, op = parts[1:3]
            if method == "POST" and len(parts) == 3:
                if op in ("element", "elements"):
                    return self.find(op, node, body)
                if op in ("clear", "value"):
                    if op == "value":
                        text = body.get("text")
                        if (not isinstance(text, str) or len(text.encode("utf-8")) > 256
                                or any("\ue000" <= c <= "\uf8ff" for c in text)):
                            invalid("expected plain text up to 256 bytes")
                    # Focus handlers can redirect focus or navigate. Check again
                    # after pumping before sending input to the actual View.
                    target = self.element(op, node)
                    if target != self.element("active"):
                        raise Error(400, "element not interactable", "focus changed")
                    if op == "clear":
                        return self.call("backspace")
                    return self.call("text", text=text) if text else None
                if op == "click":
                    x, y = checked_geometry(self.element("click", node), 2)
                    return self.call("click", x=x, y=y)
            if method == "GET":
                if len(parts) == 3 and op in ("name", "text", "rect", "enabled", "selected"):
                    return self.element(op, node)
                if len(parts) == 3 and op == "screenshot":
                    clip = checked_geometry(self.element(op, node), 4)
                    return self.call("screenshot", clip=clip)
                if len(parts) == 4 and op in ("attribute", "property", "css"):
                    name = unquote(parts[3], errors="strict")
                    if not name or len(name.encode("utf-8")) > 256:
                        invalid("expected a name up to 256 bytes")
                    return self.element(op, node, name)
        raise Error(404, "unknown command", "unsupported element command")


def checked_geometry(values, count):
    if (not isinstance(values, list) or len(values) != count
            or any(type(v) is not int or v < 0 for v in values)
            or values[0] >= 800 or values[1] >= 600
            or count == 4 and not (0 < values[2] <= 800 - values[0]
                                   and 0 < values[3] <= 600 - values[1])):
        raise Error(400, "element not interactable", "invalid viewport geometry")
    return values


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def setup(self):
        super().setup()
        self.connection.settimeout(5)

    def dispatch(self, method, path, body):
        server = self.server
        session = server.session
        if method == "GET" and path == "/status":
            return {"ready": session is None, "message": "Lodestone WPT"}
        if method == "POST" and path == "/session":
            if session:
                raise Error(500, "session not created", "one session per server")
            caps = body.get("capabilities")
            if not isinstance(caps, dict) or not isinstance(caps.get("alwaysMatch", {}), dict):
                invalid("expected capabilities")
            if caps.get("alwaysMatch", {}).get("browserName", "lodestone") != "lodestone":
                raise Error(500, "session not created", "unsupported browser")
            server.session = Session(server.binary, server.wpt_port, server.wpt_server)
            return {"sessionId": server.session.id, "capabilities": {
                "browserName": "lodestone", "platformName": "linux",
                "browserVersion": "0.1.0", "setWindowRect": False,
                "pageLoadStrategy": "normal", "timeouts": server.session.timeout}}
        parts = path.split("/")
        if not session or len(parts) < 3 or parts[1:3] != ["session", session.id]:
            raise Error(404, "invalid session id", "no such session")
        cmd = "/".join(parts[3:])
        if len(parts) >= 4 and parts[3] in ("element", "elements"):
            return session.element_command(method, parts[3:], body)
        if (method, cmd) in (("DELETE", ""), ("DELETE", "window")):
            session.close()
            server.session = None
            return [] if cmd else None
        if method == "GET":
            if cmd in ("url", "title", "screenshot"):
                return session.call(cmd)
            if cmd == "window":
                return "main"
            if cmd == "window/handles":
                return ["main"]
            if cmd == "window/rect":
                return dict(x=0, y=0, width=800, height=600)
            if cmd == "timeouts":
                return session.timeout
        if method == "POST":
            if cmd == "window":
                if body.get("handle") != "main":
                    raise Error(404, "no such window", "only one window")
                return None
            if cmd == "timeouts":
                for name, value in body.items():
                    if name not in session.timeout or type(value) is not int or not 0 <= value <= MAX_TIMEOUT:
                        invalid("unsupported timeout")
                session.timeout.update(body)
                return None
            if cmd == "url":
                if not isinstance(body.get("url"), str):
                    invalid("expected URL")
                return session.call("navigate", url=body["url"])
            if cmd in ("lode/click", "lode/drag"):
                limits = {"x": 800, "y": 600}
                if cmd == "lode/drag":
                    limits.update(toX=800, toY=600)
                coords = {key: body.get(key) for key in limits}
                if any(type(v) is not int or not 0 <= v < limits[k] for k, v in coords.items()):
                    invalid("expected integer points inside the viewport")
                return session.call(cmd.split("/")[1], **coords)
            if cmd == "lode/text":
                text = body.get("text")
                if not isinstance(text, str) or not text or len(text.encode("utf-8")) > 256:
                    invalid("expected 1 to 256 bytes of text")
                return session.call("text", text=text)
            if cmd == "lode/wheel":
                delta = body.get("delta")
                if type(delta) is not int or not -600 <= delta <= 600:
                    invalid("expected an integer wheel delta within one viewport")
                return session.call("wheel", delta=delta)
            if cmd == "lode/tab":
                return session.call("tab")
            if cmd == "lode/enter":
                return session.call("enter")
            if cmd in ("execute/sync", "execute/async"):
                return session.execute(body, cmd.endswith("/async"))
        raise Error(404, "unknown command", "unsupported Classic command")

    def handle_command(self):
        status = 200
        try:
            port = self.server.server_port
            if (self.headers.get("Host") not in (f"127.0.0.1:{port}", f"localhost:{port}")
                    or "Origin" in self.headers or "Transfer-Encoding" in self.headers):
                raise Error(403, "unknown error", "local automation clients only")
            size = int(self.headers.get("Content-Length", 0))
            if not 0 <= size <= MAX_BODY:
                invalid("request too large")
            data = self.rfile.read(size)
            body = json.loads(data) if data else {}
            if not isinstance(body, dict):
                invalid("expected object")
            result = self.dispatch(self.command, self.path, body)
        except (ValueError, RecursionError):
            status, result = 400, dict(error="invalid argument", message="bad JSON", stacktrace="")
        except Error as e:
            status, result = e.status, dict(error=e.code, message=str(e), stacktrace="")
        response = json.dumps({"value": result}).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(response)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(response)

    do_GET = do_POST = do_DELETE = handle_command


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--port", required=True, type=int)
    parser.add_argument("--wpt-port", type=int, default=8000)
    parser.add_argument("--wpt-server", nargs=2, default=(), metavar=("PLAIN", "SECURE"),
                        help="all ports of the WPT server, comma separated; the system must know its names")
    args = parser.parse_args()
    if args.port == args.wpt_port or not 0 < args.wpt_port <= 65535:
        parser.error("provide separate driver and WPT ports")
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    resource.setrlimit(resource.RLIMIT_AS, (2048 << 20, 2048 << 20))
    signal.signal(signal.SIGALRM, alarm)
    with HTTPServer(("127.0.0.1", args.port), Handler) as server:
        server.session = None
        server.binary, server.wpt_port = args.binary, args.wpt_port
        server.wpt_server = args.wpt_server
        try:
            server.serve_forever()
        finally:
            if server.session:
                server.session.close()


if __name__ == "__main__":
    main()
