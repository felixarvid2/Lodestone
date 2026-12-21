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
stays responsive. Tasks are not automated yet.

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
