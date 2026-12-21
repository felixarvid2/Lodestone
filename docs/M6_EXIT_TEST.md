# M6 exit test: Ferrite beta

M6 means that Lodestone works as an everyday opt-in engine for Ferrite users
([COMPETITIVE_ENGINE_PLAN.md](COMPETITIVE_ENGINE_PLAN.md) section 8, D14). This document
turns that sentence into checks that pass or fail. M6 is reached when every gate below
passes on the same commit of `main`, and the result is recorded in an `M6_VERIFICATION.md`
like [M5's](M5_VERIFICATION.md). The owner declares it, as for M5.

The platform is Linux (X11 and Wayland). Windows and macOS come later (gate 8 only asks
that Windows work has started).

## Gates

### 1. Delivery

- Ferrite users can get Lodestone either as the opt-in engine inside Ferrite behind a setting
  (D14) or as the separate download (D19). The owner chooses which, and nothing in Ferrite
  ships without the owner's approval.
- CEF stays Ferrite's default engine. Choosing Lodestone and switching back takes one setting
  and a restart at most, and the choice persists.
- JavaScript runs only in the sandboxed renderer (D12), and is on by default there.
- **Pass:** a release built from the tested commit is published (as a prerelease if the owner
  prefers). A clean install starts on a fresh Linux user account, loads a page, and the same
  setup can go back to CEF.

### 2. Live-site corpus

- A list of 50 live public sites, checked in as `tests/sites-live/sites.txt`, with one task
  per site. The categories are fixed: 10 news, 10 documentation, 8 shops (browsing and the
  cart, no purchase), 6 encyclopedias or reference sites, 6 search or forum sites, 5 sites
  with a login form (the form is shown and validated; no real account is used) and 5
  government or public-service sites. A site that disappears is replaced by one of the same
  category, and the change is noted.
- Every site loads over the network with its own scripts, in the sandboxed renderer, at
  1280 × 800 and scale 1, without the archive's script removal.
- A site counts as usable when its primary content is readable in the first view, its task
  completes with an observable result (as in the M5 review), nothing covers the main content,
  and the browser stays responsive (input answered within 200 ms at the 95th percentile during
  the task).
- **Pass:** at least 40 of the 50 sites (80 percent) are usable in two runs at least a week
  apart. Each run is recorded per site in a CSV like `m5-review.csv`, with the reason for each
  failure.

### 3. Stability

- Over both corpus runs (at least 100 page loads plus their tasks) and the owner's use in
  gate 7:
  - no crash of the browser process;
  - renderer crashes at most 1 per 100 page loads, and each one shows an error page in that
    tab only, without losing the other tabs;
  - no hang longer than 5 s on the main thread.
- The fuzz jobs in CI pass on the tested commit, including the IPC and network parsers.

### 4. Everyday features

Each of these works in the sandboxed mode with scripts, and has an automated test:

- an address bar with search, back, forward and reload, and history across navigations
  between origins;
- at least two tabs, each with its own renderer;
- form submission with POST, including a login form's round trip on a local test server;
- cookies, in memory by default and kept across restarts when the user turns that on, with
  third-party cookies blocked;
- downloads to a folder the user chooses, with a visible prompt;
- copy and paste of text (clipboard in both directions);
- find in page;
- zoom and the reading reflow;
- the `Content-Type` charset, and system fonts where the user's pages need them;
- GPU compositing on by default, with fallback to the CPU frame.

**Pass:** each item has a test in CI or in the verification script, and that test passes on
the tested commit.

### 5. Performance

On the same machine as Chromium, over the live corpus:

- the median time from navigation to first contentful paint is at most 3 times Chromium's;
- peak resident memory per tab is at most 2 times Chromium's for the median site;
- scrolling keeps 60 Hz on the GPU compositor for at least 95 percent of the scrollable sites
  while the main thread runs scripts (the M5 check, now on live sites).

**Pass:** the measurements and the machine are recorded in the verification document.

### 6. Security

- seccomp is mandatory, and Landlock is verified on a host whose kernel supports it.
- The sandbox and the broker's IPC have had a review by someone other than their authors (a
  person or a separate review with its own brief). Every finding is fixed or recorded with the
  owner's acceptance.
- [SECURITY_MODEL.md](SECURITY_MODEL.md) states what the beta does and does not protect
  against, and the release notes repeat it.
- **Pass:** the review's findings list is linked from the verification document with each
  finding's outcome.

### 7. Use by a person

- The owner (or someone they choose) uses Lodestone as their opt-in engine for two weeks and
  files each problem as an issue.
- **Pass:** at the end, no issue the owner marks as blocking is open.

### 8. Second platform started

- CI builds the workspace on Windows and runs its unit tests, without a sandbox (the plan's
  rule that Windows starts no later than M6).
- **Pass:** that CI job is green on the tested commit.

## Status

Progress against the gates, newest first. Nothing here counts until the gate's pass rule is
checked on the tested commit.

- 2026-12-21, late evening: gate 2 again, in process, after `document.defaultView`, the script
  queue and sort without panics. 44 of 50 loads finish, and 42 show a nonblank first view. More
  scripts now run: no site loses scripts to the 16-pending cap any more, which six did, and none
  loses all scripting to a panic in `Array.prototype.sort`, as Target did. As a result, more
  sites now reach the limits that are left. The run counts 41 script errors on 21 sites, 20 of
  them muted cross-origin ones. What blocks most now:
  - Time: the 1 s task limit and the 5 s load budget stop scripting on 9 sites (now including
    SVT and IKEA).
  - Size: the per-page caps of 64 classic scripts (Discord has 311 `defer` scripts) and 4 MiB of
    script (CBC, Elgiganten), and the 1 MiB per-script cap. That cap keeps a bundle from running
    on 9 sites, among them Steam, Target, Biltema, Kjell, Dropbox, MS Learn and Wikidata.
  - Shadow DOM (Skatteverket, rustdoc), non-`blob:` workers and `WebAssembly`, as before.

- 2026-12-21, evening: gate 2, an in-process run of the corpus (`run.py --in-process`, not the
  sandbox) after the script fixes from the live sites: Annex B, `Window` and `HTMLDocument`,
  Navigation Timing 1, markup up to 1 MiB, nesting up to 128, `createAttribute`, and global
  `let`/`const` seen by earlier scripts. 43 of 50 loads finish, and 41 show a nonblank first view.
  35 script errors on 20 sites, 12 of them muted cross-origin ones. What blocks most now:
  - The 1 s limit per script task and the 5 s budget per load stop scripting on 9 sites,
    including React.dev, Steam, Apple and SVT. Boa is far slower than the engines these sites
    are written for, so this is a policy decision for M6, not a bug.
  - Shadow DOM is missing (`attachShadow`), which breaks Lit and other web components:
    Skatteverket's cookie banner and rustdoc's top bar.
  - Workers from URLs other than `blob:`, `WebAssembly` (Discord) and at most 512 live timers
    (Merriam-Webster) each break one site.

- 2026-12-21: gate 8 has its CI job (`windows` in `ci.yml`): the workspace builds on
  `windows-latest` and 2881 unit tests across 18 binaries pass. Gate 2 has its list and runner
  ([tests/sites-live](../tests/sites-live/README.md)). A development run from an agent
  container found the CSP source cap (fixed) and two sandbox limits that block the gate:
  cross-origin subresources, and top-level redirects to another origin. Gate 4: the
  `Content-Type` charset now covers external classic scripts (documents and style sheets
  already had it), with tests. Cookies can be kept across runs (`CookieJar::save` / `load`,
  `lode-shell --cookie-file`), in one process only; the sandboxed network process has no jar
  yet.

## Not part of M6

The following are left to later milestones: Windows and macOS releases with a sandbox (M8);
site isolation by default, an external security audit, accessibility with screen readers and
developer tools (M9); HTTP/2, service workers and the major application frameworks (M7). An
async network service in its own process is proposed for M6 (section 5.3 of the plan). It
helps gates 3 and 5 but is not a gate itself.
