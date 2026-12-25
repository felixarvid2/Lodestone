# M6 live-site corpus

The [50 sites](sites.txt) for gate 2 of the [M6 exit test](../../docs/M6_EXIT_TEST.md): 10
news, 10 documentation, 8 shops, 6 reference, 6 search or forum, 5 login and 5 government
sites, each with one task. Unlike the [archived M5 corpus](../sites/), these are live pages
with their own scripts, loaded over the network, so results change as the sites change.

CI runs only the list and parser checks (`test_live.py`), never the sites.

## Run

From the repository root on Linux, with network access:

```sh
cargo build --release -p lode-shell
python3 -B tests/sites-live/run.py target/release/lode-shell
python3 -B tests/sites-live/run.py target/release/lode-shell --only 001,029
python3 -B tests/sites-live/run.py target/release/lode-shell --in-process
```

Each site loads in `lode-shell --isolated --remote-frames --allow-network
--enable-javascript` at 1280 × 800, scale 1, with a 90 s limit; `--in-process` drops the
sandbox for comparison. Pillow (from `tests/sites/requirements.txt`) is optional and adds the
blank-view check.

The run writes `site-results/live/<date>/`: a PNG of the first view and the shell's log per
site, and `results.csv` with what a script can tell:

| Column | Meaning |
| --- | --- |
| `status` | `ok`, `exit N`, `timeout`, or `unfinished` (no `LoadFinished`) |
| `seconds` | wall time of the load, start of the shell to the PNG |
| `sandbox` | the renderer reported seccomp active |
| `restarts` | renderer restarts (crashes) during the load |
| `script_errors` | uncaught script errors |
| `blocked` | resources blocked by CSP, the embedder or the sandbox policy |
| `nonblank` | the first view has more than one colour |

The reviewer fills in `task_result`, `first_view` (readable or not), `usable` and `reason`,
following the rule in the exit test: the primary content is readable in the first view, the
task completes with an observable result, nothing covers the main content, and the browser
stays responsive.

## The tasks

`tasks.py` does the task of each site as a person would, in a window through the browser's own
MCP server: it reads what the page shows, clicks, types and scrolls. The steps are in
[tasks.txt](tasks.txt), and each one waits up to 30 s for its result.

```sh
python3 -B tests/sites-live/tasks.py target/release/lode-shell
python3 -B tests/sites-live/tasks.py target/release/lode-shell --only 011,029
```

It needs a display, or Xvfb to start one of its own. Every site gets a new profile. It buys
nothing and signs in nowhere: a shop's task ends with the cart, a login's with the message about
an empty form. The run writes `site-results/live-tasks/<date>/`: for each site a picture of
the first view, a picture and the text of the last page, the browser's log, and a row in
`results.csv`:

| Column | Meaning |
| --- | --- |
| `task_result` | `done` when every step had its result, else `failed` |
| `failed_step` | the step that did not, and what it waited for |
| `seconds` | wall time, start of the browser to the last picture |
| `answer_p95_ms`, `longest_ms` | how long the browser took to answer (waits for the page left out) |
| `renderer_ends` | processes of tabs and frames that ended before their page did |
| `address`, `title` | the page it ended at |

`run.json` records the build (the commit, when it is a release), the machine and the time.

When a site changes, change its steps, not what its task asks for.

### A counted run of gate 2

Two of them are needed, at least 7 days apart, on an ordinary computer with an ordinary
connection. The path can be the unpacked archive of a release. Python 3 is all it takes besides.

1. `python3 -B tests/sites-live/tasks.py ferrite-lodestone-alpha-0.1.0-alpha.3-linux-x86_64`
   takes about 20 minutes. Leave its window alone meanwhile.
2. Open `site-results/live-tasks/<date>/review.html` in a web browser. It shows each site's two
   pictures and how its task went, and asks whether the first view is readable and the site
   usable, by the rule above. `done` alone is not `usable`. It keeps the answers while you work.
3. "Save reviewed.csv" and move the file into the run's directory.
4. `python3 -B tests/sites-live/review.py check RUN1 RUN2` says whether gate 2 passes, and what
   the runs say of gate 3: processes that ended and answers over 5 s. With one run it checks that
   one. It refuses a `usable` whose task failed or that answered slower than the exit test allows.

## Changing the list

A site that disappears or refuses every automated client is replaced by one of the same
category. Record the change at the end of `sites.txt` with the date and the reason, and keep
the ids stable for the sites that stay.

Run it from an ordinary internet connection. A cloud or CI host often gets 403 or 429 from
bot protection, and a sandboxed agent container may have an egress proxy that refuses some
hosts outright (the page then reads "Blocked by egress policy"). Such a run says nothing
about the engine and does not count for the exit test.

## Runs

| Date | Where, mode | Loaded, nonblank | Notes |
| --- | --- | ---: | --- |
| 2026-12-21 | Agent container, sandboxed (development run, does not count) | 37 / 50 | About 28 first views readable at a glance. 6 news sites (001, 004–007, 009) refused by the container's egress proxy. 025 and 050 fail: the sandbox refuses their redirect to another origin (`isolated request denied`). The sandbox blocks cross-origin style sheets, scripts and images, so 003, 022–024, 034, 041 and 045 render unstyled or without their assets. Found and fixed in the same PR: the CSP source cap (Wikipedia was unstyled). Script errors on 015, 016, 026 and 048. |
| 2026-12-22 | Agent container, sandboxed (development run, does not count) | 31 / 50 | Other origins are open to subresources and redirects: 025 and 050 load, and 003, 022–024, 034 and 045 have their styles and images. 4 blocked requests, no restarts. 17 loads unfinished after 5 s, so fewer count as loaded than before; their first views are not blank except 042. 041, 042 and 044 are blank, in one process too: their own scripts and styles now load. The proxy still refuses 001, 004–007 and 009. |
| 2026-12-22 | Agent container, sandboxed (development run, does not count) | 39 / 50 | The page's own requests run in parallel. A second run counts 38, and the build before that 37 on the same day, so most of the difference from 31 is the network. 048 and 049 are new in both runs. 9 loads unfinished: 003, 010, 015, 021, 023, 025, 028, 031 and 042. 041 and 044 are blank. The count includes the error pages of 001, 004–007 and 009, which the proxy refuses. |
| 2026-12-22 | Agent container, sandboxed (development run, does not count) | 40 / 50 | 041 and 044 show their sign-in forms. 042 is blank. 9 loads unfinished: 003, 010, 021, 023, 025, 026, 028, 031 and 034. 002 shows only its loading state, as before. The count includes the error pages of 001, 004–007 and 009, which the proxy refuses, and of 039 and 040, which answer that there are too many requests. |
| 2026-12-22 | Agent container, sandboxed (development run, does not count) | 40 / 50 | 042 shows its whole sign-in form with `--wait 20000`; in the run it is still unfinished when the picture is taken. 10 loads unfinished: 003, 010, 021, 023–026, 028, 031 and 042. The run shared the machine with a build. The count includes the same error pages as the run before. |

Runs of `tasks.py`:

| Date | Where | Tasks done | Notes |
| --- | --- | ---: | --- |
| 2026-12-25 | Agent container, in the sandbox (development run, does not count) | 41 / 50 | The nine others are refused here: 001, 004–007 and 009 by the container's egress proxy, 024, 028 (the cart) and 036 by the sites' own protection. 027 needs a fix of `for…in` in the script engine that is not on `main` yet. No process of a tab or frame ended. The browser answered within 252 ms at the longest, and 95 % within 161 ms on all sites but 020 and 022 (229 and 250 ms). |
| 2026-12-25 | Agent container, in the sandbox (development run, does not count) | 38 / 50 | A build of 780bf71d. The same eight hosts and shops are refused as before. 008 was done: its article words the headline in another way than the front page, which the check now allows. 022 and 042 are new, and not looked into yet. The steps of 026 and 027 now open the product first, and those of 025–027 look for the count in the cart. That showed that an agent that reads a page twice a second kept its timers from running, which is fixed. |
| 2026-12-25 | Agent container, in the sandbox (development run, does not count) | 41 / 50 | The first build with the fixes the run before led to, three browsers side by side. The nine others are the ones refused here from the start. 042 shows its sign-in form, 039 and 040 their posts (listeners in created documents), and 026 its count. 022 counts with a second run: it answers the question of age now, and its cart had the game although its message did not come within 30 s next to the other browsers. No process ended. Answers within 314 ms at the 95th percentile, 515 ms at most. |

## Paired performance comparison (gate 5)

Use a release build on Linux, a system Chromium with its sandbox available, and
Python with Playwright and psutil. The runner needs read access to the child
processes' RSS via procfs. It registers as a child subreaper so detached
browser helpers can be reaped even in a container without a reaping init. Use an ordinary network connection for the live run.
The optional dependencies below are needed only to make measurements.

```sh
cargo build --release --locked -p lode-shell
python3 -m pip install playwright psutil
python3 -B tests/sites-live/performance.py target/release/lode-shell --archive --output site-results/archive-a
python3 -B tests/sites-live/performance.py target/release/lode-shell --archive --reverse --output site-results/archive-b
python3 -B tests/sites-live/performance.py target/release/lode-shell --output site-results/live-perf
```

With no `--archive` flag, the last command visits all 50 public sites. Use
`--only 011,013` for a subset or `--chromium /path/to/chromium` to choose a
binary. Each site gets fresh processes, one tab per browser and a viewport of
1280 × 800 at scale 1. Browser order alternates by site. The reverse pass swaps
that order. Use a new output directory each time.

- `machine.json` identifies the setup. Record the exact tested commit, hardware,
  power settings, OS, compositor and other running workloads alongside it.
- `pairs.csv` includes failures, status codes, first contentful paint in ms,
  sampled peak renderer RSS and peak RSS of the whole process tree in KiB.
  Each sample sums the processes present together. A sample is attempted every
  10 ms plus collection time until the screenshot. Shared mappings can count
  more than once, spare Chromium renderers are included and short peaks can be
  missed. Check the sample counts before interpreting small differences.
- `summary.json` gives both medians, their ratio and the median of per-site
  ratios. Both distributions use the same pairs. HTTP errors, renderer restarts
  detected by the top-level broker, outstanding loads, missing paint, missing
  RSS and 90 s timeouts cannot count as fast loads. Check successful screenshots
  too. An HTTP 200 challenge or a partially styled page may give a timing
  without showing the requested content.
- Chromium supplies Paint Timing in an isolated world. The opt-in shell flag
  `--measure-paint` starts the clock just before creating the isolated session,
  including renderer startup. It reports when the broker first has a composed
  frame meeting Lodestone's text-or-image criterion in the top-level document.
  Sampling while waiting for resources runs at most once per 16.667 ms at pump
  boundaries. This includes IPC and rasterization, excludes PNG encoding and
  does not measure scanout. Offscreen items may count and occlusion is not
  checked. Keep the methods and startup difference with any reported ratio.
- The shell flag requires `--isolated --enable-javascript --png` on a viewport
  with no find or reading reflow. It writes one JSON record on stdout.
  `first_contentful_paint_us` and `http_status` are null when absent. Script
  output remains on stderr. A sample cannot authorize any browser operation.

The archive is a local development control with scripts removed. Neither that
control nor this comparison alone verifies task completion, responsiveness,
live GPU scrolling, or either of the two human-reviewed corpus runs.
