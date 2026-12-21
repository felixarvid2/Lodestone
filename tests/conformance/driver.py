"""Loopback-only, one-window WebDriver Classic endpoint for local WPT."""
import argparse
import json
from http.server import BaseHTTPRequestHandler, HTTPServer
import resource
import secrets
import signal
import subprocess
import time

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
    def __init__(self, binary, port):
        self.id = secrets.token_hex(16)
        self.timeout = {"implicit": 0, "pageLoad": 15000, "script": 10000}
        self.command = [binary, str(port)]
        self.proc = None

    def start(self):
        self.close()
        self.proc = subprocess.Popen(self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def close(self):
        if self.proc is not None:
            self.proc.kill()
            self.proc.wait()
            self.proc.stdin.close()
            self.proc.stdout.close()
            self.proc = None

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
            self.close()
            if isinstance(exc, TimeoutError):
                raise Error(500, "timeout", "page host timed out") from exc
            raise Error(500, "unknown error", "page host failed") from exc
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
          const key = %s, args = JSON.parse(%s);
          const async = %s;
          const finish = (error, value) => {
            if (window[key] === null) {
              try { window[key] = JSON.stringify({error, value}); }
              catch (e) { window[key] = JSON.stringify({error:true, value:String(e)}); }
            }
          };
          window[key] = null;
          if (async) args.push(v => finish(false, v));
          try {
            const result = (function() {
        %s
            }).apply(window, args);
            if (!async || (result && typeof result.then === 'function'))
              Promise.resolve(result).then(v => finish(false,v), e => finish(true,String(e)));
          } catch(e) { finish(true,String(e)); }
          return "null";
        })()
        """ % (json.dumps(key), json.dumps(json.dumps(args)), json.dumps(asynchronous), script)
        self.call("evaluate", source=source)
        while True:
            result = self.call("evaluate", source=(
                f"(() => {{const v=window.{key}; if(v!==null) delete window.{key};"
                "return v===null?'null':v;})()"))
            if result is not None:
                if not isinstance(result, dict) or type(result.get("error")) is not bool:
                    raise Error(500, "javascript error", "invalid result envelope")
                if result["error"]:
                    raise Error(500, "javascript error", str(result.get("value")))
                return result.get("value")
            if time.monotonic() >= deadline:
                self.call("evaluate", source=f"delete window.{key};'null'")
                raise Error(500, "script timeout", "callback did not complete")
            time.sleep(.01)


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
            server.session = Session(server.binary, server.wpt_port)
            return {"sessionId": server.session.id, "capabilities": {
                "browserName": "lodestone", "platformName": "linux",
                "browserVersion": "0.1.0", "setWindowRect": False,
                "pageLoadStrategy": "normal", "timeouts": server.session.timeout}}
        parts = path.split("/")
        if not session or len(parts) < 3 or parts[1:3] != ["session", session.id]:
            raise Error(404, "invalid session id", "no such session")
        cmd = "/".join(parts[3:])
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
    args = parser.parse_args()
    if args.port == args.wpt_port or not 0 < args.wpt_port <= 65535:
        parser.error("provide separate driver and WPT ports")
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    resource.setrlimit(resource.RLIMIT_AS, (2048 << 20, 2048 << 20))
    signal.signal(signal.SIGALRM, alarm)
    with HTTPServer(("127.0.0.1", args.port), Handler) as server:
        server.session = None
        server.binary, server.wpt_port = args.binary, args.wpt_port
        try:
            server.serve_forever()
        finally:
            if server.session:
                server.session.close()


if __name__ == "__main__":
    main()
