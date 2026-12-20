"""External wptrunner product for Lodestone's single-window Classic driver."""
import sys
from pathlib import Path

from webdriver import error
from wptrunner.browsers.base import WebDriverBrowser, get_timeout_multiplier, require_arg
from wptrunner.executors import executor_kwargs as common_kwargs
from wptrunner.executors.base import TestharnessExecutor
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
    "executor": {"testharness": "Harness", "reftest": "Reference"},
}


def product():
    return Product._from_dunder_wptrunner(sys.modules[__name__])


def check_args(**kwargs):
    for name in ("binary", "webdriver_binary"):
        require_arg(kwargs, name)


def browser_kwargs(logger, test_type, run_info_data, config, **kwargs):
    return dict(binary=kwargs["binary"], webdriver_binary=kwargs["webdriver_binary"],
                supports_pac=False, webdriver_args=[str(config["ports"]["http"][0])])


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
                "--binary", self.binary, "--wpt-port", self.webdriver_args[0]]


class Protocol(WebDriverProtocol):
    implements = [WebDriverBaseProtocolPart]

    def after_connect(self):
        # The default protocol opens a second window for testdriver actions.
        pass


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
            message = wd.execute_async_script(self.wait_script, args=[test.url])
            if message != [test.url, "complete", []]:
                return False, ("ERROR", "invalid reftest completion")
            return True, wd.screenshot()
        except (error.TimeoutException, error.ScriptTimeoutException) as exc:
            return False, ("TIMEOUT", str(exc))
        except error.JavascriptErrorException as exc:
            return False, ("ERROR", str(exc))
