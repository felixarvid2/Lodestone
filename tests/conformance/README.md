# M4 conformance checks

Two Linux CI jobs complement the two task-list applications in
`crates/lodestone/tests/dom_events.rs` and the vendored CSS reftests. Test262 runs
through the script host. The WPT job uses the upstream manifest, HTTP server,
testharness, WebDriver client, reftest comparator and report format. The local
product starts a real Lodestone View for each navigation.

## Reproduce

Use Python 3.12, Git 2.49 or newer, Rust from the repository toolchain and a disposable work directory.
Run the following from the Lodestone checkout. The paths in the examples assume
Cargo's default target directory. Both runners verify their upstream Git revision.

```sh
work=$(mktemp -d)
python3.12 -m venv "$work/env"
. "$work/env/bin/activate"
git clone --depth 1 --revision=2d7b22ad527737bf5017469aacffb5fa7ba19c60 https://github.com/tc39/test262 "$work/test262"
git clone --depth 1 --revision=f85d2804f3a5e92a65afdb3f8d6db6d9eaf3c0c3 https://github.com/web-platform-tests/wpt "$work/wpt"
python -m pip install PyYAML==6.0.2
cargo build --locked --release -p lode-js --example test262
python tests/conformance/test_runner.py target/release/examples/test262
TZ=UTC python tests/conformance/test262.py "$work/test262" target/release/examples/test262 --jobs 3
python -m pip install -r "$work/wpt/tools/wptrunner/requirements.txt" \
    -r "$work/wpt/tools/serve/requirements.txt" -e tests/conformance
cargo build --locked --release -p lode-webdriver
python tests/conformance/test_driver.py target/release/lode-webdriver
python tests/conformance/run_wpt.py "$work/wpt" target/release/lode-webdriver --processes 2
```

The WPT checkout must be dedicated to this run. The launcher creates an exclusive
temporary `config.json` there and lets upstream build its manifest locally. No hosts
file changes, trusted root installation or WebDriver downloads are needed. The
editable install registers `lodestone` as a `wptrunner.products` entry point.

The initial 521-page pilot used 25 areas of the manifest. The CI selection
covers 464 pages, including known failures. The other 57 are in
`wpt-extended.txt` for repeat runs. They include tests near the time or script
budget, XHTML documents without scripting, cases that lose the reporter on
navigation and large HTML reflection groups. To rerun them, add
`--explore --include-file tests/conformance/wpt-extended.txt --output extended.json`.

To explore another directory, add `--explore --include /dom/events` to the last
command. In exploration mode, selection and sharding belong to upstream
(`--total-chunks 10 --this-chunk 1`, for example). This mode never updates or
enforces the CI baseline. Use a separate `--output` path per shard.

### The whole suite

`--server` with `--explore` uses the whole WPT server: every WPT name, both ports of each
scheme, HTTPS with WPT's certificates, WebSockets and cookies, and crashtests as well. CI does
not use it. [The results so far](../../docs/WPT_RESULTS.md) say what fails most. The system must then know the WPT names. A mount namespace gives them to this
run alone, without a change to the hosts file of the machine (as root, or with `unshare -r`):

```sh
(cat /etc/hosts; cd "$work/wpt" && python wpt make-hosts-file) > "$work/hosts"
unshare -m sh -c 'mount --make-rprivate / && mount --bind "$1" /etc/hosts && shift && exec "$@"' sh "$work/hosts" \
  python tests/conformance/run_wpt.py "$work/wpt" target/release/lode-webdriver --explore --server \
  --processes 20 --test-types testharness --total-chunks 24 --this-chunk 1 --output "$work/part-1.json"
python tests/conformance/wpt_report.py "$work"/part-*.json --reasons 60
```

Most of the time goes to pages that wait for their time limit, so far more processes than
cores are fine for testharness pages. Reference tests compute all the time. `wpt_report.py`
gives the pages and subtests that pass per directory and the most common reasons for failure,
counted once per page. Pages that need `testdriver.js` are skipped. In this mode a WebSocket
handshake names the server's own origin as `Origin`: the fetcher keeps pages of a public name
from this machine, and the test host asks for the page's own origin instead.

### APIs that Chromium has

`python tests/conformance/api_gaps.py target/release/lode-webdriver` lists the globals, members
and CSS properties that Chromium, Firefox and Safari have and Lodestone lacks, and those
that work on an object while its interface lacks them. `--all` adds what only some browsers
have. The names come from `chromium-api.txt`. A name that is there may still not work.

### URL constructor and setter checks

The pinned WPT checkout contains 987 constructor cases in
`url/resources/urltestdata.json` and 284 setter cases in
`url/resources/setters_tests.json`. To run those cases with the upstream
harness after the setup above, select the window tests by path. The runner
includes all four query variants of each test.

```sh
printf '%s\n' /url/url-constructor.any.html /url/url-setters.any.html /url/url-origin.any.html > "$work/url-tests.txt"
python tests/conformance/run_wpt.py "$work/wpt" target/release/lode-webdriver \
  --explore --include-file "$work/url-tests.txt" --output "$work/url-results.json"
```

Check the subtest results in the report. The harness also counts data loading,
JavaScript-only inputs and origin assertions, so its total exceeds 1,271.
Exploration leaves the CI baseline unchanged.

## Test262

The runner enumerates every non-fixture JS test, with no feature filter. Regular
scripts get sloppy and strict variants. Module, raw, noStrict and onlyStrict flags
select a single variant. Each variant has a fresh realm with Lodestone's usual
limits. The host evaluates the upstream harness and requested includes, preflights
parse negatives with Boa without running them, and checks runtime and link errors
by their reported type name. Asynchronous tests must signal completion exactly
once after draining queued work. The module resolver sees the supplied in-memory
sibling JS fixtures. There is no network or filesystem loader.

This measures the embedded host, including its limitations. The host supplies
`$262.global` and indirect `evalScript`. Agent threads, extra realms, detachment
hooks, non-JS module fixtures and other missing features can cause failures.
The host combines linking and evaluation after a successful module parse.
The suite is unsuitable as a standalone ECMAScript certification.

The driver uses at most four workers by default (`--jobs` overrides this).
Each child handles at most 128 variants, with a 256 MiB stack, a 1.5 GiB address
space limit, no core dumps and a 30-second outer alarm per variant. A terminated
child records CRASH, an alarm records TIMEOUT, and the next variant starts in a
new process. Ordinary script errors and engine budget failures count as FAIL.
Error details are limited to 240 characters. See `test262-results.jsonl` for
[path, mode, status, reason]. CI checks the file count, variant counts and pass
floors per directory (first two levels), and rejects new crashes or timeouts.
The optional `variable_deadlines` list names exact variants that both passed and
exceeded Lodestone's one-second script deadline in local runs. Only that specific
engine deadline can reduce a floor for a listed case. The raw report still says
FAIL. Assertion failures and process timeouts never get this allowance.

## WebDriver and WPT

The endpoint is a test-only Classic subset. For manual use on a dedicated local
test server, run `python tests/conformance/driver.py --binary target/release/lode-webdriver --port 4444 --wpt-port 8000`.
It supports status, one session, one 800×600 window, URL, title, timeouts, JSON
script arguments and results, async callbacks, promises and PNG screenshots.
Navigation resets page state including origin storage. There are no action
sequences, secondary windows, BiDi, workers or testdriver automation.

The Classic element subset operates in the top document. Find one or many with
`{"using":"css selector","value":"main a"}` at `POST /session/{id}/element` or
`/elements`, or relative to a previously returned element. The implicit timeout
applies to empty results. Handles round-trip in nested script arguments and
results, including callbacks. Detached nodes and handles from previous documents
are stale. The fixture shares the script realm with the driver and must be
trusted. It can observe or modify the document's handle table.

Under `/element/{handle}`, GET supports name, text (innerText with a textContent
fallback), attribute, property, css, enabled, selected, rect (document CSS
pixels) and screenshot. `GET /element/active` returns the focused element.
POST click sends a View click at the visible center after hit testing. Click
and screenshot try to scroll offscreen elements into view. Screenshots crop
the actual viewport PNG area, including occluders, to the outward-rounded
visible bounds. A covered center blocks clicks. Empty bounds fail both commands.
POST value with a text field sends up to 256 UTF-8 bytes as plain View input.
POST clear selects the field and sends Backspace. Both respect input event
cancellation. Supported controls are textarea and text, password, search, tel
and url inputs. File uploads and WebDriver special keys are excluded.

CSS selectors are limited to 4096 UTF-8 bytes, property/attribute/style names to
256 bytes, plural queries to 512 results and each document to 4096 distinct
handles, retained until navigation. Exceeding a limit fails the command.

The reftest executor waits for the upstream completion signal before comparison.
Harness transport waits two seconds beyond the WPT timeout, up to 30 seconds,
so a harness timeout can still deliver its subtests.
The harness reporter registers before load so even synchronous tests are observed.

Only use trusted fixtures in an isolated environment. The endpoint accepts
loopback traffic with the expected Host and no Origin or transfer encoding.
Other local processes can control it. View requests are restricted at each fetch,
including redirects, to HTTP on the selected port and these logical host names
`localhost`, `127.0.0.1`, `web-platform.test` and its subdomains. The transport
always connects to 127.0.0.1, so server-side Host-dependent tests have limitations.
The View keeps the logical URL. It can also open `about:blank`. HTTPS ports in
server templates use WPT's test certificates. The View cannot connect to them.
CSP, CORS and the engine's usual limits still apply. One task may run for 5 s, as in the
browser's renderer process, and not 1 s. The test service does not
provide a sandbox and the normal browser never starts it.

Limits are 1 MiB per command, 8 MiB per script completion, 12 MiB per host reply,
2 GiB of address space per process and a 256 MiB page thread stack. The endpoint
uses a five-second socket timeout, 10 s default script and 15 s default navigation
timeouts (configurable from 0 to 30 s), a two-second host watchdog margin and a
12 s cap on pumping pending loads. A timed-out process is discarded.

`wpt.txt` lists the exact CI URLs. The JSON report `wpt-results.json` includes
individual subtest names and outcomes. `wpt.json` stores [page status, passing
subtests, total subtests] by URL. A harness OK means the harness completed, even
when some assertions failed. Reference comparisons use PASS and FAIL. CI rejects
a missing, repeated or unexpected URL, a crash, lost passes, lost subtests or
worse page status. Only the baseline checker accepts known failures. The result
is a cross-directory sample and cannot establish a whole-suite WPT percentage.

## Initial Test262 measurement

The 54,110 files produced 103,968 variants. The recorded Linux run passed 82,490,
failed 21,451 and lost the host process 27 times. Those exits include 23 Boa
panics and four memory allocation failures. The 30-second outer alarm gives
large native operations time to finish on busy machines. With a ten-second
watchdog, giant JSON parsing and block nesting sometimes reached the watchdog
first. The default engine script limits are unchanged.

## Test262 on JavaScript-lodestone

On 2026-12-22 the engine changed (D21). The same 103,968 variants gave 86,868 passes and 17,100
failures, and no lost process. The figure is up in nearly every directory; six `intl402` variants
that passed on Boa do not.

The same day `Intl` got the locales of CLDR, and 892 more `intl402` variants passed: 87,760 in all.
Most of what fails there needs `Temporal`, `DurationFormat` or another calendar than the Gregorian.

## Initial WPT measurement

On 2026-12-20 the CI selection covered 32 directories. Of 362 harness pages,
341 completed and 21 reported errors. The 4,737 subtests included 3,695 passes,
1,017 failures, 19 not run and six timeouts. Of 102 reference comparisons,
85 matched expectations and 17 failed. A repeat with the final transport timeout
reproduced the per-page floors.

The separate 57-page run reported seven completed harness pages, 28 errors
and 22 timeouts. Its 2,072 subtests included 1,002 passes, 1,018 failures, 33
not run and 19 timeouts. These measurements include missing engine features
and host limitations. They do not measure other WPT directories.

## Updating expectations

Both commands accept `--record` for explicit local updates. Review the raw reports
and commit an explanation for any reduced floor or changed selection. Keep the
revision constants and CI checkout steps in sync. Never record during CI.

The [site corpus](../sites/) uses six test-only vendor commands under
`POST /session/{id}/lode/`. The `enter` and `tab` commands send the corresponding key
down and up. The `wheel` command accepts a signed integer `delta` from −600 to
600 CSS pixels. The `click` command takes integer CSS coordinates `x` and `y`
in the 800 × 600 viewport and sends a pointer move, primary press and release.
The `drag` command validates the same start point plus `toX` and `toY` inside
that viewport before pressing. It moves to the endpoint with the primary
button held, releases it and returns the View's selected text. A response
over 256 UTF-8 bytes fails the command. No system clipboard is involved.
The `text` command inserts 1–256 UTF-8 bytes from the `text` field. All use
View input and the same loopback transport limits. W3C Actions remain unsupported.
