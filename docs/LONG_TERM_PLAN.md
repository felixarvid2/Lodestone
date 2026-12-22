# Long-term plan

Last updated: 2026-12-17

This plan runs from where Lodestone is today (a rendering pipeline with a large CSS feature set,
loading over the network, interaction and opt-in JavaScript that runs TodoMVC-style applications;
most of milestones M2 and M3, and the M4 application tests) to a working web engine that can serve as an engine in Ferrite. The decisions it relies on are D10 to
D14 in [DECISIONS.md](DECISIONS.md). Per-feature status stays in
[ENGINE_ROADMAP.md](ENGINE_ROADMAP.md) and [features.toml](features.toml); the agent queue is
[agent/BACKLOG.md](agent/BACKLOG.md).

Durations are estimates from the pace measured in [Pace and timeline](#pace-and-timeline)
(Claude sessions, Codex sessions and the DeepSeek agent working in parallel). They are not
commitments.

What comes after milestone M6 (the road to an engine that competes with Chromium) is proposed in
[COMPETITIVE_ENGINE_PLAN.md](COMPETITIVE_ENGINE_PLAN.md).

## Where we are

Status on 2026-12-17 (6280 tests pass, 13 ignored; details in [ENGINE_ROADMAP.md](ENGINE_ROADMAP.md) and
[features.toml](features.toml)):

- Parsing: HTML tokenizer and tree builder (html5lib: 1877 pass), XHTML, CSS syntax, selectors
  level 4 including `:has()`, nesting and `@scope`, legacy and multi-byte encodings (HTTP
  `Content-Type` charsets are still ignored).
- Style: cascade with layers, custom properties, `@property`, media and container queries,
  colour level 4/5 functions, incremental restyle with change kinds, CSS transitions.
- Layout: block, inline (bidi reordering across inline boxes, `box-decoration-break`), floats,
  flex, grid with subgrid, grid lanes, tables, multi-column, positioning including `sticky` and
  `fixed`, and the first steps of vertical writing modes (block containers only). Incremental
  relayout (step 7) can reuse unchanged normal-flow blocks including moved mixed text
  and decorated subtrees. Unsupported layouts and exhausted budgets use fresh layout.
- Paint: tiny-skia with borders, radii, shadows, gradients, filters, masks, `border-image`, the
  CSS 2.1 Appendix E paint order. SVG images (not inline SVG documents) render through
  `lode-svg`. WPT CSS reftest subset: 871 of 1000.
- Text: shaping with harfrust, bundled fonts with per-cluster fallback, opt-in system fonts,
  `@font-face` with WOFF and WOFF2, synthesized bold (serif, mono) and oblique.
- Networking (phase B): done in substance. `lode-net` policy, the ureq + rustls fetcher (opt-in
  in the shell with `--allow-network`), redirects, sniffing, history, style sheets and `@import`,
  images (PNG, JPEG, GIF first frame, WebP, SVG), web fonts, memory HTTP cache and cookies
  (opt-in), CSP, CORS and `Referrer-Policy` (partial), mixed content blocking; security review
  M3.12 done. Missing: HTTP charsets, a disk cache.
- Interaction (phase C): done in substance. Hit testing, focus and keyboard, pointer states,
  scroll containers and scrollbars, text selection, form controls with GET and POST, find in
  page, zoom, `<iframe>` with navigation, input, fonts and images, editable hosts and clipboard
  events. Missing: IME, frame scrollbars and selection.
- JavaScript (phase D): opt-in (Boa, D11, D16). Both M4 application tests pass (vanilla and
  routed to-do lists, 2026-12-14). Classic and module scripts with CSP, SRI and CORS, script
  contexts per iframe, the core DOM and events, timers, `fetch` and `XMLHttpRequest`, storage,
  `MutationObserver`, `ResizeObserver` and `IntersectionObserver`, autonomous custom elements,
  shadow DOM, canvas 2D, an in-memory IndexedDB and many smaller APIs (backlog parts 17 to 27).
- Missing: workers from network URLs,
  WebAssembly, CSS animations, GPU rendering, process isolation, Ferrite integration.

## Phases

### A. Engine core (about 6 weeks)

Status: mostly done (invalidation steps 2, 4, 5 and 6, text, the listed layout items); open:
incremental relayout (step 7, partial), vertical writing modes beyond block containers,
bidi-aware selection and justification across reordered runs.

- Invalidation and dirty tracking, stable node ids and a mutation API, as designed in
  [design/INVALIDATION_AND_NODE_IDS.md](design/INVALIDATION_AND_NODE_IDS.md). Needed before
  input, animations and scripts are practical.
- Text: complete bidi (reordering across inline boxes), synthesized bold and oblique, system
  fonts through fontique, `@font-face` with WOFF2.
- Finish the open layout items in the backlog: floats parts 1b and 2, logical properties,
  `place-*`, `line-clamp`, `text-wrap`.

### B. Networking and resources (about 6 weeks, phase 6)

Status: done in substance (M3.0 to M3.7, M3.12, SVG images); open: HTTP charsets, disk cache.

Following [design/PHASE6_NETWORK_INPUT.md](design/PHASE6_NETWORK_INPUT.md) and D10:

- `lode-net`: URL policy, origins, limits, the `Fetcher` trait and the built-in ureq + rustls
  transport behind `http-client`.
- Navigation and the load lifecycle: redirects, content type sniffing, encodings from headers,
  history.
- Subresources: external stylesheets, `@import`, images (PNG, JPEG, GIF, WebP), fonts.
- Security review of phase 6 before it is enabled by default.

Milestone **M2, static web**: real static pages load over HTTPS with their stylesheets, images and
fonts.

### C. Interaction (about 3 weeks)

Status: done in substance (M3.8 to M3.11, forms, iframes, editing and clipboard events from
script); open: IME, frame scrollbars and selection.

- Input events, hit testing, focus, keyboard navigation.
- `:hover`, `:active`, `:focus-visible` driven by real state.
- Scroll containers, `position: sticky`, text selection and copy.
- Form controls: text inputs, buttons, checkboxes, selects, form submission (GET and POST).

Milestone **M3, interactive static web**: links, forms, focus and scrolling work. This opens the
Ferrite integration (D14).

### D. JavaScript (estimated at 2 to 3 months, phase 7; the M4 application tests took about a week)

Status: the Boa gate and both M4 application tests pass. Scripting is opt-in. The View drives
DOM events, timers, animation frames and post-layout observers. CI checks the M4
[Test262 and WebDriver baselines](../tests/conformance/README.md). The remaining platform gaps are tracked in
[JS_GATE.md](design/JS_GATE.md).

- The Boa evaluation gate (D11): startup, DOM micro-benchmark, memory per wrapper, interrupts.
- `lode-js`: Web IDL code generation, the event loop (tasks, microtasks, timers), script loading
  (`async`, `defer`, modules).
- DOM APIs: Node, Element, Document, events, `classList`, `querySelector`, CSSOM basics,
  `fetch` and `XMLHttpRequest` through the `Fetcher`, `localStorage`.
- Cookies through the embedder `CookieStore`.

Milestone **M4, scripted basics**: TodoMVC-style applications work.

### E. GPU rendering and animation (about 3 to 6 weeks at the measured pace)

CSS transitions, keyframes and Web Animations use the document timeline. The wgpu compositor supports independent opacity and transform layers
(`lode-gpu`: CPU-rastered tiles composited on the GPU, presented in `lode-shell --window --gpu`,
and scrolled on a compositor thread for pages without non-passive `wheel` listeners; every
corpus page with somewhere to scroll scrolls there while the main thread is held; see
[design/GPU_COMPOSITOR.md](design/GPU_COMPOSITOR.md)). GPU rasterization (Vello) is not part
of M5.

- wgpu backend (D13): layers, compositing, tiling, scrolling without repaint.
- CSS transitions and animations, transforms on the compositor, `requestAnimationFrame`.
- Reftests compare the wgpu and tiny-skia backends.

### F. Security and isolation (about 3 to 6 weeks at the measured pace)

Status: [Linux process isolation](design/RENDERER_ISOLATION.md) is available in
`lode-shell --isolated`. The prototype has an origin-bound renderer, a network service,
seccomp, optional Landlock, crash recovery and IPC fuzzing. Nested cross-origin frames can
run in separate processes with `--allow-network --remote-frames`. The parent can present
bitmaps with `--gpu`. Other hosts still run in one process.

- Renderer process per site with OS sandboxing and a network process (D12).
- Site isolation rules, CSP, `Referrer-Policy`, mixed content blocking, CORS.
- Fuzzing extended to the network parsers and the IPC layer.

Milestone **M5, modern sites**, reached on 2026-12-21: common news, documentation and shop sites
render and work with scripts, in a sandboxed renderer. [M5 verification](M5_VERIFICATION.md) records
98/100 readable first views at default zoom and 100/100 with reading reflow on Linux.

### G. Conformance (continuous)

Status: html5lib parsing (1877 pass) and a 1000-test WPT CSS reftest subset (871 pass, floor
869) run in CI with pass-count floors. The M4 jobs also run Test262 and an upstream WPT
selection including scripted DOM, Fetch and HTML tests. Whole-suite WPT measurement remains open.

- Run the relevant web-platform-tests directories (CSS, DOM, HTML parsing, fetch) in CI and
  track pass rates per area.
- Performance budgets: page load, restyle and relayout timings on a fixed page corpus.

### H. Ferrite integration (from M3)

Status: Lodestone ships to Ferrite users as a separate alpha download (D19). The opt-in engine
inside Ferrite (D14) waits for the owner's approval; D19's condition for revisiting that, a
renderer sandbox (D12), is met with M5.

- An opt-in experimental engine in Ferrite behind a setting, for static sites first (D14).
- CEF stays the default and is never removed.
- JavaScript in Ferrite after phase F.

Milestone **M6, Ferrite beta**: Lodestone is usable as an everyday opt-in engine in Ferrite. The
[M6 exit test](M6_EXIT_TEST.md) makes that measurable in eight gates.
Estimated April to June 2027 (see [Pace and timeline](#pace-and-timeline)).

## Order and dependencies

A comes first because input, animations and scripts all need incremental updates. B and C can
overlap once the network boundary exists. D needs A (mutation API) and B (fetch). E can start in
parallel with D. F must be done before JavaScript runs for untrusted sites in a shipped browser.
G runs throughout.

## Pace and timeline

Measured on 2026-12-17 from the history of `main` (the last commit of each day, UTC) and the
merged pull requests. Claude sessions, Codex sessions and the DeepSeek agent (two lanes since
2026-12-17) work in parallel. Test functions are `#[test]` items in the source, not a test run.

| Date | Test functions | Rust lines (`crates`, `shell`) | Backlog tasks done | WPT CSS subset | PRs merged that day |
|---|---|---|---|---|---|
| 12-05 | 1 321 | 69 000 | 58 | not run | 11 |
| 12-07 | 4 392 | 223 000 | 193 | 801 | 18 |
| 12-10 | 4 728 | 243 000 | 205 | 801 | 1 |
| 12-12 | 4 885 | 251 000 | 228 | 825 | 10 |
| 12-14 | 5 500 | 301 000 | 298 | 859 | 44 |
| 12-15 | 5 815 | 334 000 | 394 | 871 | 53 |
| 12-16 | 6 261 | 356 000 | 405 | 871 | 101 |
| 12-17 (10:00) | 6 293 | 358 000 | 408 | 871 | 6 |

Slopes over the last seven days (12-10 to 12-17), when the agents and sessions ran at full
capacity: about 220 test functions, 16 000 lines of Rust and 29 backlog tasks a day, and 30 to
100 merged pull requests a day since 12-13. The WPT CSS subset gained 70 passes from 12-10 to
12-15 and has been flat since. Not every pull request closes a backlog task, so the task count
understates the work of the last two days.

Against the plan of 2026-12-08: phases A to C (estimated at 15 weeks) are done in substance, and
phase D reached the M4 application tests (estimated at 2 to 3 months) six days after that plan
was written. Work that splits into independent tasks (CSS properties, layout cases, web APIs)
runs about ten times faster than that plan assumed.

What the slope does not carry over to:

- M5 now has bounded reuse for nested normal-flow layout, nested isolated frames on
  Linux and a GPU compositor. Hardware frame pacing and independent review of the
  sandbox remain important. These estimates assume a speed-up of three to five times.
- Lines and tests measure volume, not quality, and the conformance slope has flattened.
- Some exit tests depend on people and machines outside the agents: the owner's approval for the
  Ferrite integration (D14), an external security audit (M9), Windows and macOS build machines
  (M8). The [100-page corpus](../tests/sites/) now runs in CI. Its automated checks include
  [keyboard, pointer and reading tasks](../tests/sites/README.md#interaction-coverage)
  on the offline pages. They remain a proxy for real-world usability.
- Capacity grew during these twelve days. The estimates assume it stays at the current level.

### Timeline from 2026-12-17

| Milestone | What remains for its exit test (COMPETITIVE_ENGINE_PLAN section 8) | Estimate | Estimate of 2026-12-07/08 |
|---|---|---|---|
| M4 Scripted basics | Test262 in CI and a WebDriver baseline for selected WPT pages | December 2026 | within M4 to M6 |
| M5 Modern sites | Reached 2026-12-21 ([M5 verification](M5_VERIFICATION.md)); open within it: incremental layout beyond normal flow, an outside review of the sandbox, Landlock on a host that has it | February to April 2027 | July to September 2027 |
| M6 Ferrite beta | the opt-in engine in Ferrite (D14, needs the owner's approval), measured by the [M6 exit test](M6_EXIT_TEST.md) | April to June 2027 | September to December 2027 |
| M7 Application web | workers, service workers, WebSocket, shadow DOM, editing; an async network service with HTTP/2; WPT at 75 percent of all subtests; test262 at 90 percent; a 1000-page corpus at 85 percent | late 2027 to early 2028 | 2 to 3 years |
| M8 Graphics and media | WebGL, WebGPU, WebAssembly, audio and video, full SVG, HTTP/3; Windows and macOS builds with sandbox | 2028 | 2 to 3 years |
| M9 Daily driver | WPT 90 percent, test262 95 percent, site isolation, external audit, accessibility, developer tools, WebRTC | 2029 | 3 to 5 years |
| M10, M11 | a compiled JavaScript tier and the performance band; Android; extensions | 2030 or later | 5 to 8 years |

The forecast is redone each month from the same measurements while the pace stays this high,
and each quarter after that.
