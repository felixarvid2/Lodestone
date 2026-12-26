"""External wptrunner product for Lodestone's single-window Classic driver."""
import os
import sys
from pathlib import Path

from webdriver import error
from wptrunner.browsers.base import WebDriverBrowser, get_timeout_multiplier, require_arg
from wptrunner.executors import executor_kwargs as common_kwargs
from wptrunner.executors.base import CrashtestExecutor, TestharnessExecutor
from wptrunner.executors.executorwebdriver import (
    WebDriverBaseProtocolPart, WebDriverProtocol, WebDriverRefTestExecutor,
)
from wptrunner.products import Product

__wptrunner__ = {
    "product": "lodestone",
    "browser": "Browser",
    "check_args": "check_args",
    "browser_kwargs": "browser_kwargs",
    "executor_kwargs": "executor_kwargs",
    "env_options": "env_options",
    "env_extras": "env_extras",
    "timeout_multiplier": "get_timeout_multiplier",
    "executor": {"testharness": "Harness", "reftest": "Reference", "crashtest": "Crash"},
}


def product():
    return Product._from_dunder_wptrunner(sys.modules[__name__])


def check_args(**kwargs):
    for name in ("binary", "webdriver_binary"):
        require_arg(kwargs, name)


def browser_kwargs(logger, test_type, run_info_data, config, **kwargs):
    ports = config["ports"]
    args = ["--wpt-port", str(ports["http"][0])]
    if os.environ.get("LODESTONE_WPT_SERVER"):
        args.append("--wpt-server")
        for kinds in (("http", "http-local", "http-public", "ws"),
                      ("https", "https-local", "https-public", "wss", "h2")):
            args.append(",".join(str(p) for kind in kinds for p in ports.get(kind, [])))
    return dict(binary=kwargs["binary"], webdriver_binary=kwargs["webdriver_binary"],
                supports_pac=False, webdriver_args=args)


def executor_kwargs(logger, test_type, test_environment, run_info_data, **kwargs):
    options = common_kwargs(test_type, test_environment, run_info_data, **kwargs)
    options["capabilities"] = {}
    return options


def env_options():
    return {"server_host": "127.0.0.1", "bind_address": True,
            "testharnessreport": str(Path(__file__).with_name("report.js"))}


def env_extras(**kwargs):
    return []


class Browser(WebDriverBrowser):
    def make_command(self):
        return [sys.executable, "-B", self.webdriver_binary, "--port", str(self.port),
                "--binary", self.binary, *self.webdriver_args]


class Protocol(WebDriverProtocol):
    implements = [WebDriverBaseProtocolPart]

    def after_connect(self):
        # The default protocol opens a second window for testdriver actions.
        pass


def without_scripts(test, exc):
    """Whether the page is an XML document. They run no scripts here (docs/DECISIONS.md), so nothing
    in the page can answer, and the navigation has already waited for every subresource."""
    path = test.url.split("?")[0].split("#")[0]
    return path.endswith((".xht", ".xhtml", ".xml", ".svg")) and "script produced no string" in str(exc)


def failed(test, exc):
    """The result of a page whose process ended, or that could not be loaded."""
    status = "CRASH" if "page host failed" in str(exc) else "ERROR"
    return test.make_result(status, str(exc))


class Harness(TestharnessExecutor):
    protocol_cls = Protocol
    supports_testdriver = False

    def __init__(self, logger, browser, server_config, **kwargs):
        super().__init__(logger, browser, server_config, **kwargs)
        self.protocol = Protocol(self, browser, capabilities={})

    def do_test(self, test):
        wd = self.protocol.webdriver
        # The harness itself signals timeout after 10s. Allow it to deliver
        # completed subtests before the transport gives up on its callback.
        wd.timeouts.script = min(30, int(test.timeout * self.timeout_multiplier) + 2)
        try:
            wd.url = self.test_url(test)
            result = wd.execute_async_script("""
                if (!window.__lodeReport) throw Error('missing testharness report');
                window.__lodeReport.then(arguments[arguments.length - 1]);
            """)
        except (error.TimeoutException, error.ScriptTimeoutException) as exc:
            return test.make_result("TIMEOUT", str(exc)), []
        except error.JavascriptErrorException as exc:
            return test.make_result("ERROR", str(exc)), []
        except error.UnknownErrorException as exc:
            return failed(test, exc), []
        return self.convert_result(test, [test.url, *result])


class Reference(WebDriverRefTestExecutor):
    protocol_cls = Protocol
    supports_testdriver = False

    def do_test(self, test):
        return self.convert_result(test, self.implementation.run_test(test))

    def screenshot(self, test, viewport_size, dpi, page_ranges):
        if viewport_size or dpi or page_ranges:
            return False, ("ERROR", "non-default viewport or print")
        wd = self.protocol.webdriver
        try:
            wd.url = self.test_url(test)
            # Use upstream's load, fonts, two frames and reftest-wait handshake.
            try:
                message = wd.execute_async_script(self.wait_script, args=[test.url])
            except error.JavascriptErrorException as exc:
                if not without_scripts(test, exc):
                    raise
                message = [test.url, "complete", []]
            if message != [test.url, "complete", []]:
                return False, ("ERROR", "invalid reftest completion")
            return True, wd.screenshot()
        except (error.TimeoutException, error.ScriptTimeoutException) as exc:
            return False, ("TIMEOUT", str(exc))
        except error.JavascriptErrorException as exc:
            return False, ("ERROR", str(exc))
        except error.UnknownErrorException as exc:
            return False, ("CRASH" if "page host failed" in str(exc) else "ERROR", str(exc))


CRASHTEST_WAIT = """
const done = arguments[arguments.length - 1], root = document.documentElement;
const ready = () => root && root.classList.contains("test-wait")
    ? setTimeout(ready, 20)
    : requestAnimationFrame(() => requestAnimationFrame(() => done(true)));
if (document.readyState === "complete") ready();
else addEventListener("load", ready);
"""


class Crash(CrashtestExecutor):
    """Passes when the page loads, drops `test-wait` and leaves its process alive."""
    protocol_cls = Protocol
    supports_testdriver = False

    def __init__(self, logger, browser, server_config, **kwargs):
        super().__init__(logger, browser, server_config, **kwargs)
        self.protocol = Protocol(self, browser, capabilities={})

    def do_test(self, test):
        wd = self.protocol.webdriver
        try:
            wd.url = self.test_url(test)
            try:
                wd.execute_async_script(CRASHTEST_WAIT)
            except error.JavascriptErrorException as exc:
                if not without_scripts(test, exc):
                    raise
            wd.screenshot()
        except (error.TimeoutException, error.ScriptTimeoutException) as exc:
            return test.make_result("TIMEOUT", str(exc)), []
        except error.JavascriptErrorException as exc:
            return test.make_result("ERROR", str(exc)), []
        except error.UnknownErrorException as exc:
            return failed(test, exc), []
        return test.make_result("PASS", None), []
