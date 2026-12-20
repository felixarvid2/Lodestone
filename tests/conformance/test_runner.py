"""Small, deterministic host and baseline tests independent of suite downloads."""
import json
import subprocess
import sys
import unittest

import test262
import wpt_baseline


class Host(unittest.TestCase):
    def evaluate(self, source, **options):
        request = dict(source=source, harness=[], url="https://test262.invalid/main.js", **options)
        line = subprocess.check_output([BINARY], input=json.dumps(request) + "\n",
                                       timeout=15, text=True)
        return json.loads(line)["error"]

    def test_negative(self):
        parse = dict(phase="parse", type="SyntaxError")
        self.assertIsNone(self.evaluate("const ;", **parse))
        self.assertIsNotNone(self.evaluate("throw new SyntaxError()", **parse))
        self.assertIsNone(self.evaluate("null.x", phase="runtime", type="TypeError"))
        self.assertIsNotNone(self.evaluate("null.x", phase="runtime", type="RangeError"))

    def test_module(self):
        self.assertIsNone(self.evaluate("import {n} from './n.js'; if(n!==2) throw Error()",
                                        module=True, files={"https://test262.invalid/n.js":
                                                            "export const n = 2"}))
        self.assertIsNotNone(self.evaluate("import './missing.js'", module=True))

    def test_async(self):
        done = "print('Test262:AsyncTestComplete')"
        opts = {"async": True}
        self.assertIsNone(self.evaluate("Promise.resolve().then(() => " + done + ")", **opts))
        self.assertIsNotNone(self.evaluate("void 0", **opts))
        self.assertIsNotNone(self.evaluate(done + ";" + done, **opts))
        self.assertIsNotNone(self.evaluate("print('Test262:AsyncTestFailure: error')", **opts))

    def test_variants(self):
        self.assertEqual(test262.variants([]), ["sloppy", "strict"])
        for flag, variant in [("raw", "sloppy"), ("noStrict", "sloppy"),
                              ("module", "module"), ("onlyStrict", "strict")]:
            self.assertEqual(test262.variants([flag]), [variant])


class Gates(unittest.TestCase):
    def test_js(self):
        def counts(**values):
            return {"revision": "rev", "files": 2, "groups": {"dir": values}}

        base = counts(PASS=1, FAIL=1)
        test262.check(counts(PASS=2), base)
        for regressed in (counts(FAIL=2), counts(PASS=1, CRASH=1),
                          counts(PASS=1, TIMEOUT=1), counts(PASS=1)):
            with self.assertRaises(SystemExit):
                test262.check(regressed, base)

    def test_deadlines(self):
        case = "test/dir/example.js strict"
        old = {"revision": "rev", "files": 1, "groups": {"dir": {"PASS": 1}},
               "variable_deadlines": [case]}
        new = dict(old, groups={"dir": {"FAIL": 1}})
        test262.check(new, old, {case})
        for deadlines in (set(), {"test/dir/example.js sloppy"}):
            with self.assertRaises(SystemExit):
                test262.check(new, old, deadlines)

    def test_wpt(self):
        base = {"/x": ["OK", 1, 2]}
        wpt_baseline.check({"/x": ["OK", 2, 2]}, base)
        for new in ({}, {"/x": ["OK", 0, 2]}, {"/x": ["TIMEOUT", 1, 2]}, {"/x": ["OK", 1, 1]}):
            with self.assertRaises(SystemExit):
                wpt_baseline.check(new, base)
        report = {"run_info": {"product": "lodestone"}, "results": []}
        with self.assertRaises(SystemExit):
            wpt_baseline.summarize(report, {"/x"})
        for status in ("SKIP", "CRASH", "INTERNAL-ERROR"):
            report["results"] = [{"test": "/x", "status": status, "subtests": []}]
            with self.assertRaises(SystemExit):
                wpt_baseline.summarize(report, {"/x"})


if __name__ == "__main__":
    BINARY = sys.argv.pop(1)
    unittest.main()
