# M6 exit test: Ferrite beta

M6 means that Lodestone works as an everyday engine for Ferrite users, delivered as a separate
Ferrite release ([COMPETITIVE_ENGINE_PLAN.md](COMPETITIVE_ENGINE_PLAN.md) section 8, D19). This document
turns that sentence into checks that pass or fail. M6 is reached when every gate below
passes on the same commit of `main`, and the result is recorded in an `M6_VERIFICATION.md`
like [M5's](M5_VERIFICATION.md). The owner declares it, as for M5.

The platform is Linux (X11 and Wayland). Windows and macOS come later (gate 8 only asks
that Windows work has started).

## Gates

### 1. Delivery

- Ferrite users get Lodestone as a separate Ferrite release (D19), next to the CEF build: the
  owner decided on 2026-12-21 that the opt-in setting inside the CEF build (D14) is not part of
  M6. Nothing is published to the Ferrite repository without the owner's approval.
- Installing the Lodestone release leaves an installed CEF Ferrite as it is: the two have their
  own binaries, profile directories and settings, and either can be removed without the other.
- JavaScript runs only in the sandboxed renderer (D12), and is on by default there.
- **Pass:** a release built from the tested commit is published (as a prerelease if the owner
  prefers). A clean install starts on a fresh Linux user account and loads a page, and on a
  machine with CEF Ferrite installed both still start and keep their own profiles.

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

- Over both corpus runs (at least 100 page loads plus their tasks) and the agent runs in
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

### 7. Use by an AI agent

The owner replaced the two weeks of use by a person with local runs in which an AI agent uses
the release (decided on 2026-12-21).

- An MCP server for the release build (stdio, started by the agent's client on the same
  machine) lets an agent use the browser the way a person does: open a URL or search from the
  address bar, back, forward and reload, open, switch and close tabs, read the visible text and
  the links and controls with their labels, take a screenshot, click, type, press keys, scroll,
  find in page, zoom, copy and paste, and accept or refuse a download. It drives the same
  sandboxed windows and renderers a person uses, through the same input path, with no access to
  the page's DOM or scripts other than what a person could see or do. It has tests in CI against
  local pages.
- The runs are local, on a Linux machine, with the release from gate 1 and a clean profile. An
  AI agent (a model other than the one that wrote the MCP server may be used, but need not be)
  gets a written brief per scenario and only the MCP tools: the 50 live-corpus tasks of gate 2
  and one scenario per everyday feature of gate 4 (a login round trip on a local test server, a
  download, cookies kept across a restart, find, zoom, the clipboard and two tabs). It reports
  for each one whether it was done, what it saw, and every problem, with the screenshot and the
  step.
- Each problem the agent reports is filed as an issue with its transcript, and the owner marks
  which ones block. The agent's own failures (a misread page, a wrong click on a page that
  works) are checked against a manual replay and not counted against the browser.
- **Pass:** two complete runs on different days, the second on the tested commit, with their
  transcripts and a per-scenario CSV linked from the verification document; every gate 4
  scenario done in the second run, at least 40 of the 50 corpus tasks done in each, and no
  issue the owner marks as blocking is open.

### 8. Second platform started

- CI builds the workspace on Windows and runs its unit tests, without a sandbox (the plan's
  rule that Windows starts no later than M6).
- **Pass:** that CI job is green on the tested commit.

## Status

Progress against the gates, newest first. Nothing here counts until the gate's pass rule is
checked on the tested commit.

- 2026-12-27: gate 2, all 41 tasks that this container can reach are done in a development run of
  `dea4243c`, so a day of changes since 0.1.0-alpha.3 broke none of them. The proxy or the sites refuse it the
  other nine.
- 2026-12-25, late afternoon: gate 1, Ferrite Lodestone 0.1.0-alpha.3 is published, and passed every
  check of the gate ([the record](M6_VERIFICATION.md#gate-1-delivery)). It is the release for the first counted
  runs of gates 2 and 7.
- 2026-12-25, afternoon: gate 2, 41 of the 50 tasks are done in a development run with stricter
  steps, and the nine others are refused to the container by its proxy or by the sites. Forum posts, Discord's
  sign-in form and Biltema's cart are what was mended. [The counted runs](../tests/sites-live/README.md#a-counted-run-of-gate-2)
  have a page for the review and a check of the rules.
- 2026-12-25, midday: gate 4, every item has its test in CI
  ([the list](M6_VERIFICATION.md#gate-4-everyday-features)). The one that was missing was a window without a
  GPU driver. And gate 2: Kjell's search (027) works with the script engine that is on `main` now, and
  a page paints nothing but its canvas in the gutter of `scrollbar-gutter: stable`, where tv4.se had a red line.
- 2026-12-25, morning: gate 2, the 50 tasks run by themselves
  ([tasks.py](../tests/sites-live/README.md#the-tasks)), and 41 are done in one development run. The
  other nine are refused to this container by its proxy or by the sites. What stopped tasks before:
  policies with `'strict-dynamic'` (Bing, D30), and links stretched over a card by an empty `::after`,
  which no click hit (Elgiganten). Kjell's search (027) needed a fix of `for…in` in the script engine. Counted runs need an ordinary internet connection, a week apart.
- 2026-12-25: gate 1, Ferrite Lodestone 0.1.0-alpha.2 is published, with scripts on in the sandbox and a
  profile of its own. A new user can start it, and it and an installed Ferrite do not notice each other
  ([the record](M6_VERIFICATION.md#gate-1-delivery)). It takes another release, from the tested commit.
- 2026-12-24, late night: gate 2, a frame of another origin may go on to a third, as a card payment does
  by way of the buyer's bank, and back to the shop's own origin (D27). A CSP around it no longer holds
  it to one address. The page may send its frame to another origin with a form, a script, a link or a
  redirect of its own server. A frame may send the tab on, as to the shop's receipt, from the origin
  of the page or after the user has used it (D28). Hidden frames of other origins run, as silent logins
  need, and a frame of a full page no longer stays empty for its size.
- 2026-12-24, evening: gate 2, `javascript:` links run in the document that holds them (D22), as the
  owner decided. Steam's (022) cart takes a game, so 40 of the 50 tasks are done in development runs:
  the number gate 2 asks for, but not a counted run.
- 2026-12-24, night: gates 2 and 6, frames and drawings, decided by the agent. Eight frames of other
  origins at a time instead of four, and messages between them are structured clones of up to 1 MiB
  (D26). SVG files may define entities of plain text and be 4 MiB. Gate 3: the fuzzer found text left
  as it was painted when the host repeated its size after a script had read a style, corrected.
  Images that nothing shows make room for new ones once a page has used half of its budget. A page that
  goes on before it has loaded replaces its history entry, so Back does not lead to it.
- 2026-12-24, late evening: gate 2 and gate 6, limits and policies the owner left to the agent.
  A page in the sandbox may leave for another origin by script, refresh and form (D23). A site is a
  registrable domain, so a form from `www` to `login` of one shop keeps its cookies. `style-src` hashes match.
  Hidden fields and long lists are submitted whole. A page may make any number of requests, with
  images up to 65,535 px on a side and 4,096 per page. All with their bounds in SECURITY_MODEL.
  Scripts reach other hosts of the page's site with cookies when the server allows it (D24). Frames of
  other origins POST, open WebSockets and have storage that ends with the page (D25).
- 2026-12-24, evening: gate 3, the 5 s on the main thread. The longest single step of a renderer
  while each of 38 reachable sites loads in the sandbox: Discord 3.2 s, Apple 3.0 s, Webhallen
  2.2 s, Dropbox 1.3 s, all others at most 1.2 s. Elgiganten (028), whose own first script takes
  some 7 s, was not among them. Measured on the machine here; not a counted run.
- 2026-12-24, last of the day: gate 3, a first count. 39 of the live sites, each loaded three times in
  the sandbox with its scripts on: 117 loads, and no renderer ended or was started again. The other 11
  are blocked by the proxy here or turn automated visitors away. IKEA, Apple, Dictionary.com and
  Discord had not finished when `run.py` took its picture; with a longer wait all four do, after 4 to
  13 s. Not a counted run: it says nothing of the 5 s on the main thread.
- 2026-12-24, last of the day: gate 2, layout. The box of every element on 35 of the corpus pages, without
  their scripts and in one font, was compared with Chromium's. What differed and is now the same: `<br>`
  whatever its style, and its `clear`; where a line may break between two ASCII characters; floats
  with negative margins wider than themselves; flex items with a percentage height, which do not
  stretch; what scripts measure of a fixed box in a box with a transform, and of a box scaled to
  nothing. A page loaded in one go (a one-shot run or a test, not
  the window or the sandbox) lost the style sheet that was on its way when its 2 s for sheets ended;
  IKEA, with 84 sheets, lost one in every load. Known to differ still: kerning beside spaces (up to
  2 px on a line), `justify-items` in block containers, and links in a closed `<details>`, which have
  a size in Chromium.
- 2026-12-24, late night: gate 2, Elgiganten (028) and Target (024). A script task in the sandbox may
  now take 10 s, before 5 s: Elgiganten starts with one of some 7 s, about as long as V8 needs for it
  without its JIT. That task still counts as a hang under gate 3 as it is worded. Dialogs and popovers
  in shadow trees open (Elgiganten's cookie question), a grid item with a percentage height is aligned
  with the height it ends up with, and a box fixed to the viewport no longer makes the page wider.
  Search and the product page work there; the cart does not: the site's own bot check fails in
  our engine, and we do not work around such checks. Target answers a search with "currently unavailable",
  and Chromium from the same machine with status 429, so 024 says nothing yet.
- 2026-12-24, night: gate 5, measured on 37 live sites on a machine without a GPU: first contentful
  paint at 0.94 times Chromium's and memory at 0.82 times (medians). 30 of the 31 sites that scroll do
  so on the compositor while the main thread is held, before 22 of 33: a listener that may cancel a
  wheel holds back only the wheels over its element, a fixed background of the canvas and a coloured
  scrollbar track scroll with the rest, and a scroll that has begun is not caught by the boxes that
  pass. That leaves 60 Hz on a real GPU ([the record](M6_VERIFICATION.md)). And gate 2: fixed boxes in
  an `<iframe>` stay in the frame's viewport, and the caret of a field in a fixed box stays in it.
- 2026-12-24, evening: gates 2 and 5, waiting in the sandbox. An answer from the network lay there
  until the page's next look, up to 50 ms later, and only then could the next request leave. Now an
  answer wakes the host, and a page looks again 1 ms after something came. A local page with 300
  scripts loads in 0.2 s, before 3.3 s; with 100 ms for each answer 6.2 s, before 8.4 s. The
  `load` event of discord.com/login came after 11.6 s, before 15.6 s (one run each).
- 2026-12-24, afternoon: gate 3, idle pages with animations. IKEA's start page has some 150 endless
  fading placeholders below the fold, and each frame of theirs painted the page and had its layout
  observers measure every target: 68 % of a processor at rest, now 14 %. Animations that nobody sees
  rest (`crates/lodestone/src/transitions.rs`), and the observers look only where something moved.
- 2026-12-24, afternoon: gate 3, idle pages. The host asked every page for news and painted it 20
  times a second, also one that had nothing to do. Now it asks when a timer is due, every 50 ms only
  while a request, a worker or a socket is open, and paints only what changed
  ([the rules](design/RENDERER_ISOLATION.md)). And gate 2: the sandbox blocked every `blob:` URL of
  the page's own (images, sheets, scripts, `fetch`, workers), and a worker's blob had to name a type.
- 2026-12-24, afternoon: the measuring itself. A one-shot render and the MCP tools counted a page
  as loaded when nothing was on its way, so the live corpus photographed 15 pages before their
  `load` event. And on a page that never stops fetching, an agent waited 8 s after every scroll;
  now 1.5 s once the page has had its 8 s. 31 sites opened, scrolled and read in three browsers
  over MCP: no crash and no restart.
- 2026-12-24, afternoon: gate 2, `Referer` in the sandbox, as the owner decided: another origin gets
  the page's origin, never its address, also when a link or a frame leads there, and a frame's
  document is asked for with `Sec-Fetch-Dest: iframe`
  ([the rules](design/RENDERER_ISOLATION.md#subresources-and-redirects-of-other-origins)).
- 2026-12-24, afternoon: gate 2, frames: `window.name` is the iframe's `name`, and a frame's script can
  navigate its frame (`location`, `link.click()`, `reload()`, fragments with `hashchange`) under the rules of
  the frame's links. Seen on the live sites with these and the changes below: IKEA (021) puts an article in
  the cart, Dropbox (044) shows its cookie choice and the message about an empty field, MDN shows its
  interactive examples and SMHI its forecasts. ICA and NPR still answer "Access Denied".
- 2026-12-24, midday: gate 2, four things that sites need, as the owner decided. A page's script
  may send `Authorization` (IKEA's cart, 021), a frame that is same-origin with everything above it
  has the page's storage and cookies, `data:` modules load where CSP names `data:`, and the
  `User-Agent` has the form of other browsers' with this one's name
  ([the rules](SECURITY_MODEL.md)).
- 2026-12-24, morning: gate 6, the two limits that were open. The whole public suffix list decides
  which `Domain` cookies are refused, and a renderer has at most 512 threads. No finding of the
  review is open ([findings and outcomes](M6_SECURITY_REVIEW.md)).
- 2026-12-23, morning: gate 2, script requests with a body, another method or headers of their own
  to other origins, as the owner decided. The network service asks the server first (CORS
  preflight) and sends nothing before it agrees
  ([the rules](design/RENDERER_ISOLATION.md#subresources-and-redirects-of-other-origins)).
  Biltema's (026) cart now takes a product, and Merriam-Webster (031) shows its menu. That makes 38
  of 50 in one development run. IKEA's (021) cart still fails: it sends an `Authorization` header,
  which the engine did not then; that is the owner's to decide, like Steam's
  (022) `javascript:` link. Not a counted run.
- 2026-12-23, morning: gate 2, five more tasks: a definition at Dictionary.com (034), topics of the
  Rust and Python forums (039, 040), a search at Skatteverket (048) and a topic page of the EU (050).
  That makes 37 of 50 in one development run, with fixes on the way for the sizes of form controls, content in
  buttons, generated boxes beside links and SVG images. Left are the three carts below, two
  search engines and two shops that turn automated visitors away, and six sites that the proxy here
  blocks. Not a counted run.
- 2026-12-23, night: gate 2, the tasks themselves. An agent did them over MCP in the sandbox, one
  site at a time, and what stopped it was fixed when it was ours: SVG icons and masks in the wrong
  size and colour, menus painted below the page, table columns, content that was not centred in
  buttons, `pointer-events: all`, `:dir()`, and no word of why a form was not sent. Of the sites
  that the proxy here lets through, 32 tasks are done, among them search, product and cart at Kjell
  (027) and Webhallen (025). Three carts are not: IKEA (021) and Biltema (026) send theirs to another
  origin with a preflight, and Steam's (022) button is a `javascript:` link; both are blocked on
  purpose and are the owner's to decide. Not a counted run.
- 2026-12-22, late night: gate 6, an independent review of the sandbox and the broker's IPC. Its
  three findings are fixed: DNS rebinding through the page's own origin, frames of local addresses,
  and a window that never named the page's host. The network services lost their right to programs,
  local sockets and the user's files. A public suffix list and a limit on a renderer's threads were
  open then ([findings and outcomes](M6_SECURITY_REVIEW.md)).
- 2026-12-22, late night: gate 2, workers. A classic worker runs same-origin network scripts as well
  as `blob:` ones, and has `fetch`, `XMLHttpRequest`, timers, streams, `importScripts` and transferred
  ports, all through its page ([the design](design/DEDICATED_WORKERS.md)). About 12 of the 50 sites
  start one. In sandboxed loads of the ones the proxy here lets through, Merriam-Webster's (031)
  `DataCloneError` is gone, and its worker now asks for a message over 64 KiB, which a message may
  not be; Dictionary.com, Discord and Dropbox draw the same first view as before. Left: module
  workers, `WebAssembly` and RSA/EC keys. Not a counted run.
- 2026-12-22, late night: gate 2, `Intl` in every language of CLDR, where it wrote English in all of
  them. On Elgiganten (028) React threw away the server's page because `Intl.NumberFormat("sv")`
  wrote "1,499.00". In 100 languages every number, date, list, plural and relative time of a
  comparison with V8 is the same, but for a few interval formats and calendars other than the
  Gregorian. The error is gone, but one event of the page still runs into the 5 s of a task, which
  ends its scripts; the first view is drawn in full. Web Crypto has HKDF, which Microsoft Learn (020)
  imports a key for. Not a counted run.
- 2026-12-22, night: gate 2, the corpus on our own JavaScript engine (D21) in the sandbox. 42 of 50
  sites load with a nonblank first view, against 40 with Boa the same hour, and the run takes 123 s
  of CPU time instead of 190. Al Jazeera, Apple, Dropbox and React.dev load in about half
  the time. Discord (042) was blank in that run: its main script has a regular expression with more
  than 254 groups, which the engine refused. The engine now allows 65,534, and the sign-in page
  is drawn again. Not a counted run.
- 2026-12-22, evening: gate 2, Discord's sign-in page (042) shows its whole form in the sandbox,
  styles and fonts included. It needed `WebSocket`, 1024 stylesheets per page instead of 256, and
  longer waiting for its 311 deferred scripts: the page's 10 s for them ran out at number 260, and
  the rest failed without a word. That wait is now 20 s in the sandbox and says so when it ends.
  Most of it was our own doing: the fetcher looked up the host name for every file, and each lost
  DNS answer cost 2 s. It keeps an answer for a minute now, and the scripts arrive in 3 s instead
  of 11. The page is drawn in full after about 26 s, nearly all of it script under Boa, so `run.py`,
  which takes its picture 5 s after the first view, still lists it as unfinished: review it with
  `--wait 20000`. `new Worker()` with a network URL gives an `error` event instead of throwing.
  Not a counted run.
- 2026-12-22, afternoon: gate 2, the blank sign-in pages. LinkedIn (041) and Dropbox (044) show
  their forms in the sandbox. LinkedIn sizes its page in `dvh`, which was no unit here, and has
  absolutely positioned pseudo-elements in its flex boxes, which counted as items. Dropbox's
  script is 6.9 MB, over the old 4 MiB, and its components wait for the `load` event of their
  `<link>`. Discord (042) is still blank: its main module needs `WebSocket`, and its page has 275
  stylesheets in the markup alone, over the 256 of a page. A local build with a stand-in for
  `WebSocket` and a higher cap shows its whole form; its colours needed `calc()` inside `hsl()`,
  which works now. Not a counted run.
- 2026-12-22, morning: gate 2, the script errors that were left. Boa gave `this` in an arrow
  function inside an arrow function the global object (Yahoo's sign-in page), and did not parse a
  variable named `using` (Wikidata). On 43 of the live sites, in process with network access and a
  6 s wait, the script errors went from 31 on 14 sites to 15 on 10. Left: WebSocket, workers from
  network URLs, a Web Crypto operation, playback, history state over 64 KiB and the script deadline
  on three sites. Not a counted run.
- 2026-12-22, night: gate 2, the script gaps the 50 sites use most: element interfaces and
  their attributes, `document.write()`, `a.click()`, `window.open()`, `innerText`, every
  `XMLHttpRequest` response type, `createEvent`, `Intl` time zones and the rest of the list in
  [features.toml](features.toml) ("Element interfaces and legacy page scripts"). Not measured
  against the gate's pass rule yet.
- 2026-12-22, night: gate 2, Shadow DOM: `attachShadow`, declarative roots, slots, retargeted
  events, styles per tree (`:host`, `::slotted()`, `::part()`) and adopted sheets
  ([JS_GATE.md](design/JS_GATE.md)). Skatteverket and rustdoc, which needed it, are not measured
  again yet. Of the missing features the corpus reported, non-`blob:` workers and `WebAssembly`
  are left.

- 2026-12-22, evening: gate 2, load time. The scripts and style sheets of a page are requested
  together before it is parsed, where every blocking script waited for the one before it, and the
  sandbox no longer fetches style sheets and frames one at a time. Skatteverket (048) waited 1.6 s
  for its scripts, before about 9 s, and was done after 7.9 and 11.2 s, before 15.5 and 16.6 s.
  Most of eleven other sites changed by less than the noise between runs. Scripts now see the
  `<link>` sheets before them.
- 2026-12-22, noon: gate 2, the sandbox makes the page's own requests in parallel too, where it
  made one at a time ([the design](design/RENDERER_ISOLATION.md)). 30 images of 100 ms load in
  1.2 s, before in 4.4 s, against 1.0 s in one process. In sandboxed development runs of the 50
  sites the tool counts 39 and 38 as loaded, and 37 in one run of the build before. That is about
  the noise between runs, though 048 and 049 finished in both new runs and not before. The numbers
  include the error pages of the six sites that the proxy here refuses, so none is the gate's
  count. Most other load times differ little.
- 2026-12-22, morning: gate 2, other origins in the sandbox, as the owner decided. A page now gets
  images, styles, fonts, scripts and `fetch()` (GET) from other origins without cookies, and a
  top-level redirect to another origin opens there
  ([the design](design/RENDERER_ISOLATION.md#subresources-and-redirects-of-other-origins)). In a
  sandboxed development run of the 50 sites 025 and 050 load, which failed on their redirects, and
  4 requests in all are blocked. No renderer restarted. 17 loads had not finished when the picture
  was taken, 5 s after the first view. 8 of those 17 are unfinished in one process too. LinkedIn, Discord and Dropbox are blank in
  both modes now that their scripts and styles load. Left: WebSocket, network workers,
  WebAssembly and RSA/EC keys. Not decided: forms that post to another origin.

- 2026-12-22, night: style speed on the gate 2 sites. An incremental restyle now covers animated
  frames, container queries, `:has()` and most form changes, and pages with custom properties on
  `:root` no longer recompute every element. On the 50 sites,
  one run each: before, 55 incremental and 636 full restyles, about 70 ms per update with its
  layout. Now 1402 incremental ones at 11 ms, and 244 full ones. See
  [the design](design/INVALIDATION_AND_NODE_IDS.md).
- 2026-12-21, late night: the MCP server for gate 7 exists: `lode-shell --mcp`
  ([MCP.md](MCP.md)), with tests in CI that drive the real isolated window on Xvfb against local
  pages. The agent runs themselves are not started; they need gate 1's release, and the login and
  cookie scenarios need gate 4's POST and cookies in the sandbox (the next entry).
- 2026-12-21, late night: gate 4, forms and cookies in the sandbox. Same-origin POST, `fetch()` with
  a body and page headers, and cookies kept by the parent process, shared by the tabs, blocked for
  third parties, and kept across restarts with `--cookie-file`. Tests in `shell/tests/isolated.rs`
  (a login round trip, HttpOnly, SameSite, a foreign frame) and `shell/tests/mcp.rs` (an agent logs
  in and is still logged in after a restart). Left: a form that posts to another origin.

- 2026-12-21, night: the owner chose the separate release for gate 1 and AI agent runs over MCP
  for gate 7, and left the script bounds to us. The sandboxed renderer now uses
  `ScriptLimits::renderer()`: 5 s per task, 30 s per load, 4 MiB per script, 8 MiB per page and
  512 classic script fetches (raised on 2026-12-22 to 16 MiB, 24 MiB and 1024; the single-process shell keeps 1 s, 5 s, 1 MiB, 4 MiB and 64). The
  gate 2 runs must use the sandbox to see them; `run.py --in-process` still has the defaults.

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
