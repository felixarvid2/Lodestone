# Plan: from today's engine to an engine that competes with Chromium

Last updated: 2026-12-21

Status: **Proposed**. Nothing in this document is a decision. Where it proposes to change a
recorded decision (D1 to D15), the change takes effect only when a new entry is added to
[DECISIONS.md](DECISIONS.md).

This plan starts where [LONG_TERM_PLAN.md](LONG_TERM_PLAN.md) stops. That plan runs to milestone
M6 (Lodestone as an opt-in engine in Ferrite). This one keeps its phases A to H and milestones M1
to M6 unchanged and adds what comes after: everything between "an opt-in engine for some sites" and
"an engine a person can use instead of Chromium without noticing what is missing".

Per-feature status stays in [ENGINE_ROADMAP.md](ENGINE_ROADMAP.md) and
[features.toml](features.toml). The task queue stays in [agent/BACKLOG.md](agent/BACKLOG.md).
This document only says what has to exist, in which order, and how we know a stage is done.

## Contents

1. [What "competes with Chromium" means](#1-what-competes-with-chromium-means)
2. [The size of the job](#2-the-size-of-the-job)
3. [Where Lodestone is today](#3-where-lodestone-is-today)
4. [Principles](#4-principles)
5. [Decisions that have to be revisited](#5-decisions-that-have-to-be-revisited)
6. [Target architecture](#6-target-architecture)
7. [Workstreams](#7-workstreams)
8. [Milestones](#8-milestones)
9. [Order and dependencies](#9-order-and-dependencies)
10. [The next 90 days](#10-the-next-90-days)
11. [How the work is organised](#11-how-the-work-is-organised)
12. [Risks](#12-risks)
13. [What this plan leaves out on purpose](#13-what-this-plan-leaves-out-on-purpose)
14. [Keeping this plan current](#14-keeping-this-plan-current)

## 1. What "competes with Chromium" means

"Competes" has to be measurable, otherwise the project never knows whether it is there. The
definition used here has five axes. Each has a number that a script can produce.

| Axis | Measure | Bar for "competitive" (milestone M11) |
|---|---|---|
| Compatibility | Share of web-platform-tests subtests passed (whole suite, run with the upstream runner); test262 pass rate; a fixed corpus of real sites that render and work | WPT within 2 percentage points of Chromium's own score; test262 at 99 percent or above; 98 percent of the site corpus usable without a visible defect |
| Performance | Speedometer (responsiveness of web apps), JetStream (JavaScript and WebAssembly throughput), MotionMark (graphics), page-load metrics (first contentful paint, largest contentful paint, interaction to next paint) on the site corpus, memory per tab | Within 1.3 times Chromium on every benchmark and on the 75th percentile of the load metrics; memory within 1.5 times |
| Security | Sandboxed renderer on every platform, site isolation, a security response process with a fixed patch time, continuous fuzzing, an external audit | No known unpatched sandbox escape or universal cross-site scripting bug older than the patch window; isolation on by default everywhere |
| Platforms | Operating systems with a supported, sandboxed build | Windows, macOS, Linux (X11 and Wayland), Android |
| Product surface | Accessibility, developer tools, automation (WebDriver), media playback, printing, extensions hook points | Screen readers work on all desktop platforms; WebDriver passes its own WPT directory; common video sites play |

Two intermediate bars are worth naming because outside parties already use them:

- **90 percent of WPT and 80 percent of test262.** This is the threshold Apple published for
  alternative browser engines on iOS in the EU (as published at the time of writing; verify before
  relying on it). It is a reasonable external definition of "a real engine" and is the bar for
  milestone M9.
- **Baseline.** The web platform community maintains "Baseline Widely available", the set of
  features that all major engines have shipped for 30 months. It is the scope definition for this
  plan: a feature in Baseline Widely available is required; a feature that is only "Newly
  available" is wanted within a year of becoming Baseline; a feature that only Chromium ships is
  not planned (section 13).

Pass rates are not linear in usefulness. The first 60 percent of WPT comes from getting common
things right; the last 10 percent is thousands of unrelated edge cases, and the last 3 percent is
where the major engines themselves disagree. Milestones below are therefore defined by several
measures at once, never by a WPT number alone.

## 2. The size of the job

This section exists so that nobody plans against a wrong picture.

- Chromium is tens of millions of lines of code, written by thousands of engineers over more than
  fifteen years, on a WebKit base that is itself older. Its JavaScript engine alone is a project
  the size of a compiler suite, with several execution tiers.
- Only three engine families run today's web at full speed: Blink with V8, WebKit with
  JavaScriptCore, and Gecko with SpiderMonkey. No independent project started after them has
  reached their performance. The independent efforts that exist (Servo, Ladybird) are multi-year
  projects with full-time staff, and as far as is publicly known neither claims parity with
  Chromium.
- Lodestone today is about 208 000 lines of Rust (measured 2026-12-07, tests included). A
  competitive engine is at least an order of magnitude more, before counting the JavaScript engine.
- The web platform moves. Chromium ships a new milestone about every four weeks. An engine that
  reaches today's Chromium in five years is five years behind. "Competing" is a rate, not a state:
  the project has to end up implementing features as fast as they become Baseline.

What makes the attempt reasonable anyway:

- The specifications and the test suites are public and very good. WPT (on the order of two
  million subtests) and test262 define "done" far more precisely than any engine team had in 2008.
- Lodestone is written in safe Rust. A large share of browser security bugs are memory-safety
  bugs in C++; an engine that does not have that class of bug in most of its code needs a much
  smaller security team for the same result.
- Much of what an engine needs that is not engine-specific exists as maintained Rust crates under
  licences on the allowlist: TLS, HTTP/2 and HTTP/3, GPU abstraction, font parsing and shaping,
  Unicode data, a WebAssembly compiler, accessibility bridges. D8 bans engine code, not these.
- The project already runs on autonomous agents around the clock with a merge gate. Implementation
  throughput is not the scarce resource in the way it is for a human team. Section 11 says what is.

What agent throughput does **not** compress: verification on real sites, security hardening,
performance tuning on real hardware, and the long tail of web compatibility. Those scale with
exposure to the real world, not with lines written per day. The plan is built around that: test and
measurement infrastructure comes before features in every workstream.

## 3. Where Lodestone is today

Measured on 2026-12-17 from the repository (see the README and ENGINE_ROADMAP for detail; the
first version of this table, from 2026-12-07, is in the git history).

| Area | State | Evidence |
|---|---|---|
| HTML parsing | Complete for documents and fragments; XHTML through XML parsing; legacy encodings | html5lib tree construction: 1877 passed, 0 failed |
| DOM | Arena DOM with generation-checked ids, a mutation log, pins; script-visible through hand-written Boa bindings (D17) | `lode-dom`, 7 000 lines; `lode-js`, 49 000 lines |
| CSS parsing and cascade | Broad: selectors level 4 with `:has()`, nesting, `@scope`, layers, custom properties, `@property`, media and container queries, colour 4 and 5, transitions | `lode-css`, 67 000 lines |
| Layout | Block, inline, floats, positioning, flexbox, grid with subgrid, grid lanes, tables, multi-column, bidi, first steps of vertical writing modes; gaps in each (see the README limitations) | Vendored WPT CSS reftest subset: 871 of 1000 |
| Text | harfrust shaping, bundled DejaVu, opt-in system fonts, `@font-face` with WOFF2, UAX #9 and #14, vertical text in block containers; no colour emoji, synthetic italics | `lode-text` |
| Paint | CPU only (tiny-skia): borders, radii, shadows, gradients, filters, masks, 2D transforms, clip paths, SVG images, canvas 2D | `lode-paint`, 23 000 lines; `lode-svg` |
| Incremental updates | Restyle is incremental; layout reuses unchanged blocks of plain containers and text, everything else is a full relayout | INVALIDATION_AND_NODE_IDS step 7 (partial) |
| Networking | HTTP/1.1 through ureq and rustls, redirects, sniffing, in-memory cache and cookies, CSP, CORS with preflight, SRI, referrer policy, `fetch` and XHR from script | `lode-net`, 12 000 lines |
| Interaction | Hit testing, focus, keyboard, selection, find in page, scroll containers, form controls with editing and submission, `<details>`, iframes with their own script contexts, editable hosts | `lodestone`, 101 000 lines |
| JavaScript | **Partial, off by default.** Boa (D11); classic and module scripts with CSP, SRI and CORS; core DOM and events, timers, fetch and XHR, storage, observers, custom elements, canvas 2D, in-memory IndexedDB; both M4 application tests pass. Classic dedicated blob workers only. No WebSocket, shadow DOM or WebAssembly | [design/JS_GATE.md](design/JS_GATE.md) |
| Animation | CSS transitions and `@keyframes`, registered variables, `requestAnimationFrame`, Web Animations effects, compositor transform and opacity layers | |
| SVG, MathML, canvas, media | SVG as images (bounded, `lode-svg`); canvas 2D; MathML parsed only; no audio or video | |
| GPU (updated 2026-12-21) | wgpu composites CPU-rasterised tiles and scrolls off the main thread | [D13 compositor and hardware results](design/GPU_COMPOSITOR.md#on-a-hardware-gpu) |
| Process model | Linux shell opt-in renderer and HTTP service, seccomp and optional Landlock, one network origin per renderer | [D12 prototype](design/RENDERER_ISOLATION.md) |
| Accessibility, developer tools, automation, printing | None | |
| Platforms | Linux in CI; a winit and softbuffer test shell | `lode-shell` |
| Tests | 6280 passing, 13 ignored; fuzzers for the parsers and network code | ENGINE_TESTING |
| Performance | 10 000 elements: about 150 ms parse to raster, three quarters of it layout | `lode-shell --bench` |

Summary: the static rendering pipeline is unusually broad for its age, and scripting now covers
TodoMVC-style applications. Most of what makes a browser engine hard is still ahead: script
performance, incremental layout, GPU rasterisation, isolation, media, and the long tail of web
APIs.

The inventory of what is missing, grouped the way section 7 handles it:

- **Engine core**: incremental layout, fragmentation, parallel style, streaming and speculative
  parsing, memory accounting per page.
- **Script**: an engine wired into pages, Web IDL bindings, the HTML event loop, modules, workers,
  WebAssembly, and later a compiled execution tier.
- **DOM and HTML APIs**: events, the whole script-visible DOM, shadow DOM and custom elements,
  editing, the top layer, history and navigation APIs, storage.
- **CSS**: transitions, animations, Web Animations, 3D transforms, writing modes, CSSOM,
  fragmentation and print, scroll snap, anchor positioning, view transitions and the rest of
  Baseline.
- **Graphics**: property trees, wider compositor coverage, GPU rasterisation, SVG, canvas, WebGL and
  WebGPU, image formats (animated images, AVIF), colour management.
- **Media**: audio and video elements, codecs, media source extensions, Web Audio, capture, WebRTC.
- **Network**: HTTP/2 and HTTP/3, a disk cache, the full Fetch model, WebSocket, service workers,
  proxies, authentication, a network process.
- **Security**: sandbox, site isolation, hardened IPC, cross-origin policies, permissions.
- **Platform and product**: Windows, macOS, Android, accessibility, WebDriver, developer tools,
  printing, IME, clipboard, drag and drop, extension hook points.

## 4. Principles

These decide between alternatives in the rest of the plan.

1. **Tests define done.** A feature is finished when the relevant WPT directory passes at the
   target rate in CI, not when the code exists. Every workstream starts by getting its tests to
   run and recording the failing baseline. This is the existing rule ("Implemented" only after
   tests ran) applied to the whole platform.
2. **Architecture before features where retrofitting is expensive.** Five things are cheap to
   design in now and very expensive to change later: incremental layout, the split between main
   thread and compositor, the process boundary, the script binding layer, and security checks on
   every cross-origin data path. Each of them is scheduled before the features that depend on it,
   even when the feature would demo sooner.
3. **Measure performance from the first day of each subsystem.** Every subsystem lands with a
   benchmark and a budget, and CI fails on a regression beyond noise. Performance that is "added
   later" is a rewrite.
4. **Independence stays.** No code from Chromium, WebKit, Gecko or Servo, and no design copied from
   their source (D1, D2, D8). Designs come from the specifications, published papers and
   Lodestone's own design documents in `docs/design/`. Where this plan uses a common term (a
   fragment tree, property trees, a compositor), it means the concept as the specifications and
   literature describe it.
5. **Safe Rust by default; `unsafe` only in named, small, audited crates.** See section 5.2.
6. **Buy what is not the engine.** TLS, HTTP framing, QUIC, font parsing, shaping, Unicode data,
   image and media codecs, the GPU abstraction, the WebAssembly compiler and the accessibility
   platform bridges are dependencies under D9. Parsing, DOM, style, layout, paint, compositing,
   bindings and the security model are written here.
7. **No stubs, and honest status.** An API that is not implemented is absent, so that feature
   detection on real sites works. Status documents keep saying what is not supported.
8. **Scope by Baseline.** Section 1. This is what stops the list in section 7 from being endless.
9. **Never trade the default security posture for compatibility.** Features that weaken isolation
   (shared memory, high-resolution timers) ship only behind the cross-origin isolation rules the
   specifications define for them.

## 5. Decisions that have to be revisited

Several accepted decisions were right for a static renderer and cannot hold for a competitive
engine. Each needs a new entry in DECISIONS.md at the point noted. The recommendations are this
plan's; the decisions are the owner's.

### 5.1 JavaScript engine (D11)

Boa is a bytecode interpreter in safe Rust. That is the right choice up to milestone M5. It cannot
by itself meet the performance bar of section 1: the engines Lodestone would be compared with
compile hot code to machine code in several tiers, and on script-heavy benchmarks an interpreter
is several times slower. The D11 gate also found that Boa has no interrupt hook, no heap cap and a
recursive parser.

The options, to be decided at the gate after M4 (call it the JS-2 gate) with measurements from
real pages:

| Option | What it means | For | Against |
|---|---|---|---|
| A. Stay on Boa and invest upstream | Contribute limits, interrupts, inline caches, a generational collector, and eventually a compiled tier, to Boa | Shared maintenance; keeps the safe-Rust story | The project's performance depends on a roadmap it does not control |
| B. Lodestone's own engine (`lode-script`) | An interpreter designed for inline caching and tiering from the start, a baseline compiler, later an optimising compiler; Cranelift as the code generator (Apache-2.0 WITH LLVM-exception, on the allowlist) | Full control of object model, collector and DOM integration, which is where browser JavaScript performance is won | The largest single item in this plan; years to reach competitive throughput |
| C. Lift D8 for a JavaScript engine only | Embed V8, JavaScriptCore or SpiderMonkey | The only route to parity on JavaScript benchmarks within a few years | Ends the independence claim for the component that runs hostile code; a large C++ dependency with its own security cadence |

Recommendation: keep D11 until M5, keep the bindings engine-neutral as D11 already requires, and
plan for B, starting its design during M5 to M7 and switching when it passes test262 at Boa's rate
and beats it on Speedometer. C contradicts the reason the project exists; it is listed so that the
trade-off is explicit. If independence is kept, **JavaScript throughput is the least certain goal
in this plan**, and the realistic intermediate target is "within two to three times Chromium on
Speedometer", which is fast enough for everyday sites.

### 5.2 `unsafe_code = "forbid"` (workspace lint)

Some parts of a competitive engine cannot be written without `unsafe`: executing generated machine
code, system calls for sandboxing, shared-memory IPC, mapping GPU surfaces, calling platform media
decoders and accessibility APIs.

Proposal: keep `forbid` in every existing crate and in all new engine logic. Add a short, named
list of system crates where the lint is `deny` with explicit `allow` per module:

- `lode-sandbox` (seccomp, Landlock, AppContainer, Seatbelt set-up),
- `lode-ipc` (shared memory and handle passing only; message parsing stays safe),
- `lode-jit` (executable memory and calls into generated code),
- `lode-platform-*` (windowing, media and accessibility FFI not covered by a dependency).

Rules for those crates: every `unsafe` block carries a safety comment, each crate has Miri and
sanitizer jobs in CI and its own fuzz targets, changes to them need review by a second reviewer,
and the DeepSeek guard treats them as protected paths.

### 5.3 Networking stack (D10)

ureq with blocking threads and HTTP/1.1 is enough for M2 to M5. Competitive page-load time needs
HTTP/2 and HTTP/3, connection pooling and prioritisation, and those need an asynchronous
transport. Proposal, at M6: a network service in its own process on an async runtime with HTTP/2
and QUIC crates, behind the existing `Fetcher` trait, so the renderer does not change. D10 already
anticipates this ("the `Fetcher` trait lets a second transport be added").

### 5.4 Rendering backend (D4, D13)

D13 keeps tiny-skia as the CPU fallback and reftest reference. M5 uses it to rasterise tiles
and wgpu to composite them. **After M5**, evaluate Linebender's `vello_gpu` first. It processes
paths on the CPU and rasterises on the GPU without requiring compute shaders, which suits the
compositor's low-power adapter policy. The original `vello` compute renderer is experimental.

Use a [gate like D11's](design/GPU_RASTER_GATE.md) once a published `vello_gpu` release
supports the compositor's wgpu version. Compare MotionMark-style throughput, scrolling, text
quality, memory, reftest determinism and safe fallback against the existing pipeline. Review
dependencies under D9. Consider a tile rasteriser of our own on wgpu if a measured bottleneck
remains and `vello_gpu` cannot address it. Record the decision before adopting a backend.

### 5.5 Fonts (D5)

Bundled DejaVu as the only default cannot stay: real pages are designed against system fonts.
System fonts become the default outside test mode, with per-platform fallback lists, colour emoji
and variable fonts. The bundled faces stay for deterministic tests.

### 5.6 Process model (D12)

D12 plans "a renderer process per site and a network process". The competitive model has more
roles (section 6.1) and stricter rules about which process may see which origin's data. D12 is
extended, not reversed.

### 5.7 Dependency policy and licences (D9, `deny.toml`)

The allowlist is short on purpose. Several likely dependencies need a check when they are chosen:
Unicode and internationalisation data (ICU4X is under Unicode-3.0, which is allowed), media
codecs (several Rust audio crates are MPL-2.0, which is not allowed today, the same reason Nova was
rejected in D11), and platform SDK bindings. Each gets its own D-entry; this plan does not assume
any of them.

### 5.8 Crate layout (D6)

"Small workspace" has already been outgrown by `lodestone` (55 000 lines). Section 6.2 proposes the
target layout. Splits happen when a workstream needs the boundary, not in one large move.

## 6. Target architecture

### 6.1 Processes

```
                       +--------------------------------------+
                       |  Browser process (embedder: Ferrite) |
                       |  UI, profiles, permissions, policy   |
                       |  broker for every other process      |
                       +---+--------+--------+--------+-------+
                           |        |        |        |
              +------------+   +----+----+   |   +----+---------------+
              |                |         |   |   |                    |
   +----------+-------+  +-----+-----+   |   |   |  +-----------------+--+
   | Renderer (one per|  | Network   |   |   |   |  | Utility processes  |
   | site instance)   |  | service   |   |   |   |  | (media decode,     |
   | DOM, style,      |  | HTTP, TLS,|   |   |   |  | image decode for   |
   | layout, paint,   |  | cache,    |   |   |   |  | risky formats,     |
   | script; no file, |  | cookies,  |   |   |   |  | font sanitising)   |
   | socket or GPU    |  | DNS       |   |   |   |  +--------------------+
   | access           |  +-----------+   |   |
   +------------------+                  |   +---------------+
                                +--------+---------+  +------+----------+
                                | GPU process      |  | Storage service |
                                | raster, composite|  | IndexedDB, cache|
                                | present          |  | storage, quota  |
                                +------------------+  +-----------------+
```

Rules that make the diagram mean something:

- A renderer holds documents of one site only (scheme plus registrable domain). Cross-site frames
  are in another renderer and are composited by the GPU process.
- A renderer never opens a file, a socket or a GPU device. It asks the broker. This is what D12's
  "the renderer never opens sockets or files itself" already guarantees for network and files.
- The network service decides whether a response may reach a renderer at all (CORS, opaque
  response blocking, cross-origin resource policy), so a compromised renderer cannot read another
  site's data by asking for it.
- Every IPC message is treated as hostile by its receiver. Messages are defined in one interface
  description, and parsers for them are generated and fuzzed.
- Single-process mode keeps working for tests and for `lode-shell`, through the same interfaces.

### 6.2 Crates

Existing crates keep their roles. New ones are added when the workstream that needs them starts.

| Crate | Role | Workstream |
|---|---|---|
| `lode-dom`, `lode-html`, `lode-css`, `lode-text`, `lode-layout`, `lode-paint`, `lode-image`, `lode-net` | As today | |
| `lode-webidl` | Web IDL parser and binding generator (build-time) | W4 |
| `lode-script` | Engine-neutral script host: realms, wrappers, event loop, modules | W4 |
| `lode-js` | The JavaScript engine adapter (Boa first) | W4 |
| `lode-events` | Event dispatch, input event model, focus | W5 |
| `lode-api-*` | Web API implementations grouped by specification family (`dom`, `html`, `fetch`, `storage`, `workers`, ...) | W5 |
| `lode-anim` | Timelines, transitions, CSS animations, Web Animations | W6 |
| `lode-svg` | SVG layout and painting | W8 |
| `lode-canvas` | Canvas 2D, and the WebGL and WebGPU front ends | W8 |
| `lode-compositor` | Property trees, layers, frame scheduling | W8 |
| `lode-gpu` | wgpu device, tile rasterisation, presentation | W8 |
| `lode-media` | Demuxing, decoding pipeline, audio output, A/V sync | W9 |
| `lode-net-service` | The async network service (HTTP/2, HTTP/3, cache, cookies) | W10 |
| `lode-storage` | Storage back ends and quota | W10 |
| `lode-ipc`, `lode-sandbox` | Process boundary and OS sandbox | W11 |
| `lode-a11y` | Accessibility tree and platform bridge | W13 |
| `lode-webdriver`, `lode-devtools` | Automation and inspection protocols | W14 |
| `lode-platform` | Windowing, input, clipboard, IME per operating system (planned since D6) | W15 |
| `lode-jit`, `lode-wasm` | Compiled tier and WebAssembly | W4 |
| `lodestone` | Public embedding API; shrinks to orchestration | |

### 6.3 The frame pipeline

Today the CPU path paints the viewport with tiny-skia. In GPU mode the view commits a display
list to the compositor, which schedules CPU tile rasterisation and presents through wgpu.

Target, with the thread that owns each stage:

| Stage | Thread | Property that matters |
|---|---|---|
| Parse (streaming, with a lookahead scanner that starts fetches early) | Main, scanner off-thread | The first bytes of a page start its subresource fetches |
| Script and event loop | Main | Tasks are sliced; rendering opportunities are not starved |
| Style | Main plus workers | Invalidation touches only affected elements; sibling subtrees resolve in parallel |
| Layout | Main | Each box's layout is a function of its style, children and constraints, cached on those inputs, producing an immutable fragment; a change relays out only what depended on it |
| Pre-paint | Main | Transforms, clips, effects and scroll offsets live in separate trees, so changing one of them needs no layout and no repaint |
| Paint | Main | A display list divided into chunks keyed by those trees; unchanged chunks are reused |
| Commit | Main to compositor | A cheap, atomic hand-over; the main thread is free afterwards |
| Layerise, raster | Compositor, raster workers and GPU process | Prepare tiles ahead of scrolling, using GPU rasterisation only if it passes the gate in section 5.4 |
| Composite, present | Compositor and GPU process | Scrolling, pinch zoom and compositor-driven animations run at display rate even when the main thread is busy |

The two properties users feel are both in this table: scrolling that never waits for script, and
updates whose cost is proportional to what changed.

## 7. Workstreams

Each workstream lists where it starts, its stages, and its exit test. Stage numbers say order
within the workstream; section 9 gives the order between workstreams.

### W1. Conformance and measurement infrastructure

This comes first because every other workstream reports through it.

1. **Run WPT with the upstream runner.** Today a vendored subset of 1000 script-free reftests runs
   in a cargo test. Needed: Lodestone as a product in the upstream `wptrunner`, which requires a
   WebDriver endpoint (W14 stage 1) and the WPT server. Before scripts exist, extend the current
   harness to every script-free reftest in the CSS directories (tens of thousands) and record the
   result per directory.
2. **Results database and dashboard.** Per-directory pass counts over time on the progress page,
   with the diff per merge. A merge that lowers a directory's count fails unless the expectation
   file is updated with a reason.
3. **test262** in CI through the script host, with the same floor mechanism.
4. **Site corpus.** A fixed list of real pages, archived locally so runs are reproducible
   (start with 100, grow to 1000 and then 10 000), each rendered by Lodestone and compared with a
   reference screenshot from a mainstream browser by a perceptual metric, plus scripted
   interaction checks for the top entries. This is the only measure that catches "passes the
   tests, breaks the site".
5. **Performance lab.** Dedicated machines (shared CI runners are too noisy; ENGINE_TESTING
   already notes 10 to 30 percent variation). Benchmarks: the existing `--bench` and `--timings`,
   then Speedometer, JetStream and MotionMark once scripts run, plus load metrics over the corpus.
   Results per commit, with automatic regression bisection.
6. **Fuzzing at scale.** Continuous fuzzing of every parser, of IPC, of the script bindings
   (generated from Web IDL, so every API gets a fuzzer for free) and differential fuzzing of the
   JavaScript engine. Crashes become backlog tasks automatically.
7. **Crash and compatibility reporting** from Ferrite builds (opt-in), feeding the corpus.

Exit test: every other workstream's progress is a number on the dashboard that moves on merge.

### W2. Engine core: incremental and parallel

1. **Incremental layout** (step 7 of [design/INVALIDATION_AND_NODE_IDS.md](design/INVALIDATION_AND_NODE_IDS.md),
   the open item of phase A). Layout results become immutable fragments cached on their inputs;
   dirty bits say which boxes need layout; intrinsic sizes are cached separately.
   Exit: typing a character into a field on the 5.4 MB test page relays out in under 2 ms; a
   resize of it in under 100 ms (today about 4 s).
2. **Fragmentation as part of layout**: one mechanism for multi-column, pagination (print) and
   later regions of overflow. Today multi-column cuts between blocks and lines only.
3. **Style performance**: invalidation sets computed from the selectors, sharing of computed
   styles between elements with identical inputs, parallel resolution over subtrees. A work-stealing
   pool is a dependency to choose under D9.
4. **Streaming parse and incremental rendering**: parse as bytes arrive, first paint before the
   document is complete, a lookahead scanner for subresource URLs.
5. **Memory**: per-page accounting, caps and eviction for every cache (the layout cache already has
   one), compact style and box representations, a target of bytes per DOM node.
6. **Scheduler**: one place that owns task queues with priorities (input, rendering, timers, idle)
   for a page, used by the event loop and by rendering.

Exit test: update cost on the corpus is proportional to the size of the change; the main thread
never blocks on network or disk.

### W3. HTML and DOM completeness

1. The script-visible DOM: Node, Element, Document, CharacterData, DocumentFragment, collections,
   Range, TreeWalker, NodeIterator, MutationObserver, attributes with namespaces, adoption,
   multiple documents per page (`template` contents with their own owner document, which the
   README lists as missing).
2. Parser integration with script: `document.write`, parser pausing for scripts and blocking
   stylesheets, `innerHTML` and friends on the existing fragment parser, declarative shadow DOM.
3. Shadow DOM and custom elements: shadow trees, slots, event retargeting, styling across the
   boundary (`:host`, `::slotted`, `::part`), custom element reactions, form-associated custom
   elements.
4. Forms to the end: constraint validation, `multipart/form-data` and file inputs, the select
   pop-up and list boxes, date and time controls, `datalist`, autofill hook points for the
   embedder, IME composition.
5. The top layer: `dialog.showModal`, popover, fullscreen, `::backdrop`, `inert`.
6. Editing: `contenteditable`, Selection and Range APIs, input events, `execCommand` (legacy but
   widely used), undo, spellcheck hook points, drag and drop, clipboard APIs.
7. Navigation and session history as the HTML specification defines it: the navigation API,
   history state, back/forward cache, prerendering later.
8. Frames: out-of-process iframes (with W11), `sandbox`, `srcdoc`, `loading=lazy`, `postMessage`.
9. The remaining elements: `object`, `embed` (for the types that still matter), `map` and `area`,
   `track`, media elements (W9), `canvas` (W8).

Exit test: the `dom`, `html`, `shadow-dom`, `custom-elements`, `editing`, `selection` and
`input-events` WPT directories at 95 percent.

### W4. Script: JavaScript and WebAssembly

Stages follow the gates of section 5.1.

1. **JS-1, wire Boa in (phase D of the long-term plan, to M4).** Decide document ownership for
   script access (the JS gate notes the document is not behind shared ownership today), run the
   script on its own thread with a large stack inside a process with a memory limit (JS gate,
   "what phase 7 needs next"), `<script>` loading and ordering (`async`, `defer`, modules, import
   maps), the HTML event loop with rendering opportunities.
2. **Bindings from Web IDL.** `lode-webidl` reads the IDL published with the specifications and
   generates glue, argument conversion, exposure checks and a fuzzer per interface. Hand-written
   bindings do not scale to the thousands of interfaces of the platform.
3. **Engine hardening needed for hostile pages**: interrupts in native loops, heap and string
   limits, a non-recursive or depth-limited parser (all three are open caveats of the D11 gate),
   termination of runaway scripts without killing the process.
4. **Language completeness**: test262 as the measure; `Intl` on ICU4X data; Temporal; realms for
   frames; structured clone and transferables; weak references and finalisation; shared memory
   and Atomics behind cross-origin isolation.
5. **Workers**: dedicated, shared and service workers; worklets later. Each is a realm on its own
   thread with its own event loop; message passing through structured clone.
6. **JS-2 gate (after M4)**: measure Speedometer, memory and test262 on Boa in real pages and
   decide between options A, B and C of section 5.1.
7. **Performance tiers** (if A or B): inline caches and hidden classes in the interpreter; a
   generational, incremental collector that also traces DOM wrappers so that cycles between script
   and DOM are collected; a baseline compiler; an optimising compiler with deoptimisation; code
   caching between visits. Each tier lands with differential fuzzing against the interpreter.
8. **WebAssembly**: a compiler crate under D9 (the Cranelift family is on the licence allowlist),
   the JavaScript API for it, streaming compilation, threads, SIMD, and the garbage-collection
   proposal once it can share the JavaScript heap.
9. **Debugging hooks** for W14: breakpoints, stepping, heap snapshots, a sampling profiler.

Exit tests: M4, TodoMVC-style applications; M7, test262 at 90 percent and the major frameworks'
own test suites; M10, Speedometer within two times Chromium; M11, section 1.

### W5. Web APIs

Grouped into tiers by what breaks without them. Each API lands through W4 stage 2 with its WPT
directory as the exit test.

- **Tier 1, required for M4** (pages with ordinary scripts): events and dispatch (mouse, keyboard,
  focus, input, pointer events), timers, `requestAnimationFrame`, `console`, `fetch` and
  `XMLHttpRequest`, `URL` and `URLSearchParams`, `FormData`, `Blob` and `File`, text encoding,
  `AbortController`, `localStorage` and `sessionStorage`, `document.cookie`, `history`,
  `location`, CSSOM basics (`style`, `classList`, `getComputedStyle`), geometry
  (`getBoundingClientRect`, scroll APIs), `matchMedia`.
- **Tier 2, required for M7** (applications and frameworks): `IntersectionObserver`,
  `ResizeObserver`, `MutationObserver`, Streams, `MessageChannel` and `BroadcastChannel`,
  WebSocket, IndexedDB, Cache API, service workers, Web Crypto, the Performance APIs, Clipboard,
  Fullscreen, Page Visibility, Permissions, Notifications, drag and drop, pointer lock, Web
  Locks, `structuredClone`, Intl, the Navigation API, View Transitions.
- **Tier 3, required for M8** (graphics and media): Canvas 2D and `OffscreenCanvas`, WebGL 1 and
  2, WebGPU, media elements and Media Source Extensions, Web Audio, WebCodecs, `getUserMedia`,
  Gamepad, Screen Wake Lock, Picture-in-Picture, Media Session.
- **Tier 4, required for M9 and later**: WebAuthn and credential management, Payment Request,
  WebRTC, WebTransport, Push and background sync, the application manifest and installation,
  Encrypted Media Extensions (see W9), Web Share, Speech, File System Access (origin-private part
  first), Storage Access, reporting APIs.

Exit test per tier: its WPT directories at 90 percent, then 95.

### W6. CSS completeness

Layout and style gaps the README already lists come first; they are in the backlog and are not
repeated here.

1. **Animation**: transitions, `@keyframes` animations, the Web Animations API, interpolation for
   every animatable property, `@starting-style`, discrete transitions; compositor-driven
   animations for transform, opacity and filter (with W8); scroll-driven animations; view
   transitions.
2. **Transforms and effects**: 3D transforms and perspective, `backdrop-filter`, blend modes and
   isolation in the compositor, `will-change`, `mask` and `clip-path` with image and SVG sources.
3. **Layout modes still missing**: vertical writing modes and `text-orientation`, ruby, subgrid,
   `last baseline` alignment, the table wrapper box, anchor positioning, `display: contents`
   everywhere, `content-visibility` and containment as performance tools, masonry if it reaches
   Baseline.
4. **Scrolling**: viewport-fixed positioning (claimed in the backlog), scroll snap, `overscroll-behavior`,
   `scrollbar-gutter` and classic scrollbars, `scroll-behavior: smooth`, scroll anchoring.
5. **Paged media**: `@page`, break properties, widows and orphans, headers and footers, output to
   PDF. Shares W2 stage 2.
6. **CSSOM and CSS Typed OM**: style sheets and rules visible to script, constructable style
   sheets, `CSS.supports`, `CSS.registerProperty`, the Font Loading API.
7. **Colour**: wide-gamut output, colour-managed images, `color-scheme` and system colours,
   forced colours mode, `prefers-*` media features wired to the platform.
8. **The rest of Baseline**, taken directory by directory from the dashboard: remaining
   pseudo-classes and pseudo-elements, `@import layer()`, `attr()` and `env()`, image sets,
   `list-style-image`, counter styles, highlights (`::highlight`, `::spelling-error`).

Exit test: every `css/*` WPT directory for a Baseline module at 95 percent.

### W7. Text and internationalisation

1. System fonts as the default with per-platform fallback chains; a font cache; variable fonts
   (axes, `font-variation-settings`, optical sizing); `font-stretch`; real italics; font
   collections; `local()`.
2. Colour fonts: COLR versions 0 and 1, bitmap and SVG-in-OpenType glyphs, emoji presentation
   selection and sequences.
3. Text quality: subpixel positioning, hinting policy per platform, gamma-correct blending, LCD
   antialiasing where the platform uses it. Evaluate glyph atlas quality and memory in W8.
4. Line breaking and justification per language: `line-break`, `word-break`, hyphenation with
   dictionaries, justification for CJK and Arabic (kashida), `text-wrap: pretty`, `hanging-punctuation`,
   `text-spacing-trim`.
5. Vertical text and the features that go with it (with W6 stage 3).
6. Internationalisation data: one Unicode data provider (ICU4X is the candidate) for
   segmentation, collation, case mapping, IDNA and `Intl`.
7. Input: IME composition on every platform, bidi-aware caret movement and selection, spellcheck
   through the embedder.
8. Font security: every web font is validated before it reaches the shaper, in a utility process
   once W11 exists.

Exit test: `css/css-text`, `css/css-fonts`, `css/css-writing-modes`, `css/css-text-decor` and the
international layout tests at 95 percent; side-by-side text rendering review per platform.

### W8. Graphics

1. **Display list redesign**: the ENGINE_ARCHITECTURE risk list already notes that the display
   list has absolute coordinates and no scroll or clip nodes. Introduce the separate transform,
   clip, effect and scroll trees and chunked display lists of section 6.3. Scrolling stops
   rebuilding anything. This lands on the CPU backend first, so reftests cover it.
2. **Frame scheduling**: a frame clock tied to the display's refresh, `requestAnimationFrame`,
   damage tracking, and the commit step. Prerequisite for all animation.
3. **GPU compositing (phase E, D13)** uses CPU-rasterised tiles, texture upload and caching.
   Compare composited frames with tiny-skia within the existing reftest tolerances.
4. **Compositor thread**: layers chosen from the trees, scrolling and pinch zoom off the main
   thread, compositor-driven animations, checkerboarding policy, input handled on the compositor
   when no listener can cancel it.
5. **GPU process**: device ownership moves out of the renderer; device loss and driver crashes are
   recovered by restarting it; a blocklist of bad drivers with fallback to the CPU backend.
6. **Images**: asynchronous, off-thread, size-aware decoding with a shared cache; animated GIF,
   APNG and WebP; AVIF; SVG as an image; lazy loading; `decode()`; EXIF orientation; colour
   profiles.
7. **SVG** (`lode-svg`): shapes, paths, strokes and markers, text and text on a path, gradients
   and patterns, clipping and masking, filters, `use` and symbols, `foreignObject`, CSS styling
   and animation of SVG, SVG DOM interfaces, declarative (SMIL) animation last. SVG is on almost
   every real page as icons, so stage one (inline icons and SVG images) is needed for M5.
8. **Canvas 2D** sharing the path, text and image code with paint; then `OffscreenCanvas`.
9. **WebGL 1 and 2, WebGPU**: wgpu is already the planned abstraction and is designed for WebGPU;
   WebGL needs shader translation and validation, which is the security-critical part.
10. **Video frames** in the compositor (with W9), HDR and wide colour output where the platform
    supports it.

After M5, run the [section 5.4 gate](design/GPU_RASTER_GATE.md) independently of stages 5 to 10.
Exercise text, images, gradients, clips and filters on the same display lists as tiny-skia.
If the candidate passes, propose GPU rasterisation as an opt-in path.

Exit tests: M5, scrolling at display rate on the corpus while script runs; M8, WebGL and WebGPU
conformance suites and the canvas WPT directory at 95 percent; M10, MotionMark within 1.5 times.

### W9. Media

1. `audio` and `video` elements with the container and codec set that is free to implement
   (WebM and Ogg containers; VP8, VP9 and AV1 video; Opus, Vorbis, FLAC, MP3 and PCM audio), a
   decode pipeline in a utility process, audio output per platform, A/V sync, seeking, buffering
   over HTTP range requests, text tracks and WebVTT, default controls.
2. Patent-encumbered codecs (H.264, HEVC, AAC) through the operating system's decoders only, which
   also gives hardware decoding (VA-API, VideoToolbox, Media Foundation, MediaCodec).
3. Media Source Extensions: adaptive streaming, which is how the large video sites deliver video.
4. Web Audio: the graph, the built-in nodes, audio worklets, real-time constraints on the audio
   thread.
5. WebCodecs, Picture-in-Picture, Media Session, media capabilities, autoplay policy.
6. Capture: `getUserMedia`, screen capture, with permission prompts through the embedder.
7. WebRTC: ICE, DTLS, SRTP, congestion control, codecs, data channels, simulcast. This is a
   multi-year project on its own and the item most likely to need a dependency decision of its own.
8. Encrypted Media Extensions: Clear Key can be implemented; the commercial content decryption
   modules need an agreement with their vendors, which is a business matter outside this
   repository. Without it, subscription video services do not play. See section 12.

Exit tests: M8, common free video sites play adaptive streams with hardware decoding; M9, a video
call works in the two most used web conferencing applications.

### W10. Networking and storage

1. **Transport**: the async network service of section 5.3: HTTP/2, HTTP/3, connection pooling
   and limits per host, request priorities, early hints, preconnect and preload, compression
   (zstd and shared dictionaries when Baseline), happy eyeballs, DNS over HTTPS and HTTPS records,
   encrypted client hello, proxies and PAC, HTTP authentication, client certificates.
2. **Fetch to the specification**: every request mode and destination, streams for request and
   response bodies, abort, keepalive, the full CORS protocol with preflights (today only images),
   cross-origin resource, embedder and opener policies, opaque response blocking, subresource
   integrity, mixed content levels, private network access.
3. **Cache**: a disk cache with partitioning by top-level site, revalidation,
   `stale-while-revalidate`, range requests, the back/forward cache interaction.
4. **Cookies and state**: the public suffix list (D10 planned it), SameSite, partitioned cookies,
   persistence, HSTS with a preload list, storage partitioning, clearing data per site.
5. **Certificates**: the platform verifier stays (D10); add certificate transparency policy and
   an interstitial model for the embedder, with no way for a page to bypass it.
6. **Streaming protocols**: WebSocket, server-sent events, WebTransport.
7. **Storage**: IndexedDB, Cache API, origin-private file system, quota management and eviction,
   persistence requests, in a storage service outside the renderer.
8. **Service workers**: registration, lifecycle, fetch interception, navigation preload, push.
9. **Content Security Policy to the end**: script directives, nonces and hashes, strict-dynamic,
   reporting, Trusted Types, frame directives, sandbox.
10. **Embedder hooks**: request interception for content blocking (Ferrite's ad blocker needs it,
    as ENGINE_ARCHITECTURE notes), downloads, a safe-browsing check supplied by the embedder.

Exit tests: the `fetch`, `cors`, `cookies`, `service-workers`, `IndexedDB`, `websockets` and
`content-security-policy` WPT directories at 95 percent; page-load metrics on the corpus within the
section 1 bar.

### W11. Security and isolation

1. **Threat model rewrite** before scripts are enabled: the attacker controls page content and
   scripts, and, in the second tier, a compromised renderer. SECURITY_MODEL.md today describes a
   trusted-content engine.
2. **Process split (phase F, D12)**: `lode-ipc`, renderer and network processes, the broker.
   Single-process mode remains for tests.
3. **OS sandbox** per platform (`lode-sandbox`): seccomp and Landlock plus namespaces on Linux,
   AppContainer and restricted tokens on Windows, the sandbox profile mechanism on macOS, isolated
   services on Android. Each with tests that try to escape.
4. **Site isolation**: one site per renderer, out-of-process iframes, the network-side blocking of
   cross-site responses from W10, process reuse limits, isolated origins on request.
5. **Side channels**: reduced timer precision outside cross-origin isolated contexts, shared
   memory only with cross-origin isolation, no cross-site data in a renderer's address space.
6. **JIT hardening** when a compiled tier exists: write-xor-execute, constant blinding, guard
   regions, a "no JIT" mode for high-risk contexts.
7. **Permissions and user prompts**: one model for every powerful API, decided by the embedder,
   keyed by site, with policy headers (Permissions Policy) enforced in the engine.
8. **Process**: a security policy with a private reporting channel (exists) and a patch window, a
   bounty when users exist, an external audit before milestone M9, a rule that security fixes ship
   to Ferrite within days, and release notes that say what was fixed.
9. **Supply chain**: cargo-deny stays; add review records for dependency updates, a vendored and
   reproducible build, and signed releases.

Exit tests: M5, sandboxed renderer on Linux; M9, on every desktop platform with site isolation on
by default and the audit's high-severity findings closed.

### W12. Performance

Not a set of features but a standing workstream that owns the budgets.

1. Budgets per pipeline stage on the lab machines, enforced in CI (W1 stage 5).
2. Start-up: process launch to first paint of a local page, and renderer spare-process warm-up.
3. Load: the lookahead scanner, fetch priorities, render-blocking rules, font loading without
   layout shifts, lazy loading, back/forward cache, prefetch and prerender through the embedder.
4. Runtime: W4 stage 7, DOM binding fast paths, style and layout from W2, input latency on the
   compositor, idle-time work.
5. Memory: per-tab accounting visible to the embedder, purging in the background, tab discard
   support, a compact representation review every milestone.
6. Energy: timer and frame throttling for background and occluded views, wake-up audits.

Exit test: the performance row of section 1.

### W13. Accessibility

1. An accessibility tree built from DOM, style and layout: roles, names and descriptions computed
   as the ARIA and accessible-name specifications define, states, relations, text and caret
   information, live regions.
2. Platform bridges: UI Automation on Windows, the macOS accessibility protocol, AT-SPI on Linux,
   the Android accessibility service. A Rust bridge crate exists for the desktop platforms
   (AccessKit); evaluate it under D9.
3. Keyboard access to everything: caret browsing, spatial order checks, focus management in the
   top layer.
4. User preferences wired through: reduced motion, contrast, forced colours, text scaling, zoom.
5. Testing with real screen readers on each platform, and the accessibility WPT directories.

Accessibility needs the tree to be updated incrementally from the same invalidation as layout, so
it is designed with W2, even though the bridges come later. Exit test: M9.

### W14. Automation and developer tools

1. **WebDriver** (classic first, then BiDi). Scheduled early because WPT needs it (W1 stage 1).
2. **An inspection protocol** for developer tools. Decision needed: Lodestone's own protocol with
   its own front end, or a server that speaks an existing protocol so existing front ends and
   automation tools (and Ferrite's AI control, which uses the Chrome DevTools protocol today) can
   attach. The second is far less work; whether a front end from another engine's project is
   acceptable next to D8 is an owner decision.
3. **Tools**: element and style inspection, console, network log, script debugger, performance
   profiler, memory tools, storage inspection, accessibility inspection.
4. **Headless mode** as a first-class product: it is how the engine is tested, and a use of its own.

Exit test: the `webdriver` WPT directory at 95 percent; a web developer can debug a layout bug and
a script bug in a Lodestone tab.

### W15. Platforms and embedding

1. `lode-platform`: windows, surfaces, input (mouse, keyboard, touch, pen, gestures), IME,
   clipboard, drag and drop, cursors, system theme and colours, display scale and multiple
   monitors, native file and colour pickers through the embedder.
2. Tier-one platforms in this order: Linux (X11 and Wayland), Windows, macOS, then Android. Each
   needs CI machines, a sandbox (W11), a font back end (W7), media back ends (W9) and an
   accessibility bridge (W13).
3. A stable embedding API: versioned, documented, message-shaped as D12 requires, with a C
   interface for embedders that are not Rust.
4. Native-looking form controls and scrollbars per platform, and `appearance`.
5. Printing through the platform's print system (with W6 stage 5).

Exit test: the same test suites pass on every tier-one platform in CI.

### W16. Browser integration (Ferrite)

The browser product is Ferrite's, not the engine's (D1). The engine has to offer the hook points:
profiles and private sessions (separate storage and network contexts), downloads, session restore
(serialisable history entries), permission prompts, password and autofill hooks, find in page
(exists), page zoom (exists), translation and reader-mode hooks (access to content), content
blocking (W10 stage 10), crash recovery per tab, and a task manager view of processes.

**Extensions** are the largest item here. The WebExtensions model needs isolated script worlds in
the binding layer, content script injection, a privileged API surface and a background context.
It is designed into W4 stage 2 (isolated worlds are cheap to plan and hard to retrofit) and
implemented after M9.

**PDF** viewing is either a viewer written against the engine's own canvas and script support, or a
native renderer in a utility process. Decide after M8.

## 8. Milestones

M1 to M6 are those of LONG_TERM_PLAN.md and are repeated only as headings. Each later milestone
has an exit test on several axes.

| Milestone | Name | Exit test |
|---|---|---|
| M1 | Minimal pipeline | Done |
| M2 | Static web | Real static pages load over HTTPS with stylesheets, images and fonts (largely reached; see ENGINE_ROADMAP phase 6) |
| M3 | Interactive static web | Links, forms, focus and scrolling work (largely reached) |
| M4 | Scripted basics | TodoMVC-style applications; tier 1 APIs; test262 run in CI; WPT run through WebDriver with a recorded baseline |
| M5 | Modern sites | News, documentation and shop sites work with scripts in a sandboxed renderer on Linux; incremental layout; transitions and animations; inline SVG; GPU compositing with off-thread scrolling; site corpus (100 pages) at 80 percent usable |
| M6 | Ferrite beta | Everyday opt-in engine in Ferrite (D14) |
| M7 | Application web | The major frameworks' applications work: workers, service workers, IndexedDB, WebSocket, shadow DOM and custom elements, editing; async network service with HTTP/2; WPT at 75 percent of all subtests; test262 at 90 percent; corpus (1000 pages) at 85 percent |
| M8 | Graphics and media | Canvas, WebGL, WebGPU, WebAssembly, audio and video with adaptive streaming and hardware decoding, Web Audio; full SVG; HTTP/3; Windows and macOS builds with sandbox |
| M9 | Daily driver | WPT at 90 percent and test262 at 95 percent; site isolation by default on all desktop platforms; external security audit passed; accessibility with screen readers; developer tools; WebRTC calls; corpus (10 000 pages) at 95 percent; Ferrite can offer Lodestone as its default engine with CEF as fallback |
| M10 | Performance band | A compiled JavaScript tier; Speedometer and JetStream within 2 times Chromium, MotionMark within 1.5 times, load metrics within 1.3 times, memory within 1.5 times |
| M11 | Competitive | Section 1 on every axis; Android; extensions; features reach Lodestone within a year of becoming Baseline |
| After M11 | Keeping up | A standing release train; the measure is the lag behind Baseline and the patch time for security bugs |

Example targets per milestone, as a sanity check a person can run by hand: M4, a to-do
application and a static blog with a comment form; M5, an encyclopedia article, a documentation
site with search, a news front page; M7, a code hosting site's pull request page, a web mail
client, a chat application; M8, a video site, a map, a design tool built on WebGL and WebAssembly;
M9, a video call, an office suite, online banking with a hardware key.

### Planning horizons

These are horizons for planning, not commitments, and the later ones carry very wide uncertainty.

| Horizon | Milestones | Estimate from today | What dominates the uncertainty |
|---|---|---|---|
| 1 | M4 to M6 | M4 in January 2027, M5 from February to April 2027, M6 from April to June 2027 (was 9 to 12 months on 2026-12-07) | Incremental layout; the process split and sandbox; the GPU compositor; the owner's approval for Ferrite |
| 2 | M7, M8 | Late 2027 to 2028 (was 2 to 3 years) | Breadth of APIs; media; second and third platform |
| 3 | M9 | 2029 (was 3 to 5 years) | The compatibility long tail on real sites; the security audit; WebRTC |
| 4 | M10, M11 | 2030 or later, with sustained capacity (was 5 to 8 years) | JavaScript performance (section 5.1); keeping up with a moving target |

The estimates of 2026-12-17 come from the slopes measured over the first twelve days (see
[LONG_TERM_PLAN.md, Pace and timeline](LONG_TERM_PLAN.md#pace-and-timeline)). Breadth work ran
about ten times faster than the first plan assumed; the serial pieces that dominate horizons 1
and 3 are assumed to run three to five times faster, not ten.

The forecast is redone every month while the pace stays this high, and every quarter after that,
from measured slopes (WPT subtests gained per month, corpus
pages fixed per month, benchmark ratios), not from this table. If a slope is flat for a quarter,
that workstream's approach is reviewed rather than its date moved.

## 9. Order and dependencies

What must precede what, and why:

```
W1 measurement ----------------------------------------------> (always)
W2 incremental layout --> W6 animation --> W8 compositor animations
        |                      ^
        v                      |
W4 JS-1 wiring --> W4 bindings --> W5 tier 1 --> M4 --> W5 tier 2 --> M7
        |               |
        |               +--> W14 WebDriver --> W1 full WPT runs
        v
W11 threat model --> W11 process split --> W11 sandbox --> M5 --> site isolation --> M9
                            |
                            +--> W10 network service --> HTTP/2, HTTP/3, service workers
W8 display list trees --> W8 frame clock --> W8 compositing --> compositor --> GPU process
                                                    |
                                                    +--> canvas, WebGL, WebGPU, video --> M8
M5 + shared wgpu version --> W8 GPU rasterisation gate --> backend decision
W7 system fonts --> platform ports (W15) --> W13 bridges --> M9
W4 JS-2 gate --> engine decision --> tiers --> M10
```

The rules behind the picture:

- **Incremental layout before script is widely enabled.** Scripts mutate the DOM constantly; with
  full relayout every mutation costs a whole-page layout.
- **WebDriver right after the first bindings.** Most of WPT cannot run without it, and every later
  workstream is steered by WPT.
- **The threat model and the process split before JavaScript runs on untrusted sites in a shipped
  browser.** D12 and D14 already say this.
- **Display list trees and the frame clock before the GPU backend.** They change what the backend
  consumes; doing the backend first means doing it twice.
- **Animation after the frame clock, before the compositor.** The main-thread implementation
  defines the behaviour that the compositor later accelerates.
- **Bindings generated from Web IDL before the API tiers.** Otherwise tier 1 is hand-written and
  rewritten.
- **The network service before service workers and HTTP/3.** Both belong in it.
- **The second platform (Windows) starts no later than M6.** Platform assumptions are cheap to
  remove early. CI for it starts when `lode-platform` is created.
- **Media and WebRTC can run in parallel with almost everything** once the compositor accepts
  external frames.

## 10. The next 90 days

Concrete work that follows from the current state of the repository. Each item becomes backlog
tasks; items marked (decision) need a DECISIONS.md entry first.

1. **Finish incremental layout** (W2 stage 1): immutable, cached layout results per box; dirty
   propagation; the timing targets as CI benchmarks on the generated 540 KB and 5.4 MB pages.
2. **Wire script into pages** (W4 stage 1): (decision) document ownership model for script
   access; script thread with a large stack; `<script>` loading and ordering; the event loop
   driving `View::pump`; `window`, events, tree mutation methods, `querySelector`, `innerHTML`.
3. **Web IDL generator** (W4 stage 2): parse the IDL of the DOM and HTML specifications and
   generate the bindings that item 2 would otherwise write by hand.
4. **WebDriver classic, minimal** (W14 stage 1) and Lodestone as a `wptrunner` product (W1
   stage 1); record the first whole-suite baseline, however low.
5. **Widen the script-free reftest run** from 1000 vendored tests to every eligible CSS reftest,
   with per-directory floors, run in a separate CI job (it will not fit in `cargo test`).
6. **Site corpus version 1** (W1 stage 4): 100 archived pages, reference screenshots, a perceptual
   diff score per page on the progress page. Implemented in [tests/sites](../tests/sites/).
   The usability target remains open.
7. **Frame clock and transitions** (W8 stage 2, W6 stage 1): a frame-driven `pump`, CSS
   transitions and `@keyframes` animations on the main thread.
8. **Display list trees** (W8 stage 1) on the CPU backend, which also completes viewport-fixed
   positioning and makes scrolling free of rebuilds.
9. **SVG stage one** (W8 stage 7): inline SVG icons and SVG as an image.
10. **Threat model rewrite and IPC design document** (W11 stages 1 and 2): `docs/design/PROCESS_MODEL.md`,
    including (decision) the list of crates where `unsafe` is permitted (section 5.2).
11. **Performance lab** (W1 stage 5): one dedicated machine, per-commit numbers for the existing
    benchmarks.
12. **System fonts on by default outside test mode** (W7 stage 1) (decision, supersedes part of D5).
13. **Split the backlog and the status documents by workstream** (section 11) before the number
    of parallel sessions grows.

## 11. How the work is organised

The project's production line is already unusual: a DeepSeek agent every half hour, Claude
sessions in waves, an automatic review and a guarded merge ([agent/README.md](agent/README.md)).
At this plan's scale the constraints move from "who writes the code" to four other things.

1. **Verification capacity.** An agent can write a feature in one run; proving that it works on
   real pages cannot be done by its own unit tests. Hence W1 first: the WPT floors, the corpus and
   the performance lab are what let unattended merges stay safe as the surface grows. A rule to
   add to the merge gate: no feature merge without a WPT directory (or corpus page) whose count it
   raises.
2. **Merge contention.** One `BACKLOG.md`, one `ENGINE_ROADMAP.md`, one `features.toml` and
   test-count lines edited by every change already cause conflicts (the agent README has rules
   for it). Proposal: one backlog file per workstream (`docs/agent/backlog/W4-script.md`, ...),
   generated status (test counts and feature tables produced by CI from test results, never
   edited by hand), and crate ownership per lane so that parallel sessions rarely touch the same
   files.
3. **CI time.** 4207 tests plus the WPT subset fit in one job today. Tens of thousands of WPT
   files, test262, three operating systems and GPU tests do not. Needed: sharded CI, a merge queue
   that tests batches, and nightly full runs with per-merge smoke subsets chosen by changed crate.
4. **Design authority.** Agents implement well against a clear specification and badly against an
   unclear internal design. Each architectural item of principle 2 gets a design document in
   `docs/design/` (as invalidation, phase 6 and the JS gate did) written and reviewed by a lead
   session, with the owner's decisions recorded, before its tasks enter a backlog.
5. **Task generation from failures.** Failing WPT directories, corpus diffs, fuzz crashes and
   benchmark regressions should create backlog tasks automatically, each with the failing test as
   its exit criterion. The "WPT-driven fixes" tasks in the backlog are this, done by hand.
6. **What needs people.** Decisions in section 5; security review of the `unsafe` crates and the
   sandbox; the external audit; platform hardware (a Mac, Windows machines, Android devices,
   GPUs from each vendor); relationships outside the repository (codec and DRM licensing,
   participation in standards discussions, a vulnerability disclosure contact).
7. **Cost.** Dedicated performance and platform runners, storage for the corpus and results, model
   usage for agents and reviews. A budget line per quarter belongs next to the forecast.

## 12. Risks

| Risk | Why it matters | Mitigation |
|---|---|---|
| JavaScript performance never reaches the band | It gates M10 and M11; no independent engine has done it | The JS-2 gate with explicit options (5.1); an intermediate target that is good enough for daily use; M9 does not depend on it |
| Architecture retrofits | Incremental layout, compositor split, process boundary or bindings done late mean rewrites of everything built on top | Principle 2 and the order in section 9 |
| The compatibility long tail | Sites depend on unspecified behaviour and on bugs of the dominant engine | The corpus as a first-class measure; compat reports from Ferrite; the WHATWG Compatibility standard |
| Security incident after scripts ship | One exploited bug in an engine with few users can end trust in it | Sandbox before scripts on untrusted sites (D12); `unsafe` confined (5.2); audit before M9; fast patch path |
| DRM and codec licensing | Subscription video does not play without a commercial decryption module; some codecs are patented | OS decoders for patented codecs; treat DRM as a business track with its own owner; be explicit to users |
| Verification falls behind implementation | Unattended merges with weak tests produce a broad, wrong engine | Section 11 item 1; floors that only go up |
| The moving target | Chromium keeps shipping | Scope by Baseline; measure lag, not completeness |
| Dependency stagnation | A key crate (shaping, GPU abstraction, script engine) stops being maintained | D9 checks at each upgrade; engine-neutral internal interfaces so a dependency can be replaced; D5 already records one such replacement |
| Platform-specific bugs, especially GPU drivers | They cannot be found on Linux CI | Hardware in the lab; a driver blocklist with CPU fallback; the CPU backend stays a supported path |
| Loss of determinism in tests | GPU output, system fonts and threads make reftests flaky | Test mode keeps bundled fonts and the CPU backend as the reference (D13) |
| Scope explosion | Section 7 is already very large | Baseline as the scope rule; section 13 |
| Single point of failure in people | One owner decides everything | Decisions recorded with their reasons (the existing practice), so that others can continue |

## 13. What this plan leaves out on purpose

- **Features outside Baseline that only Chromium ships** (for example device APIs such as WebUSB,
  Web Bluetooth and Web Serial). Considered case by case when a site in the corpus needs one.
- **Plugins and legacy technologies** that the platform has removed.
- **iOS.** Apple permits other engines only in a few jurisdictions and under conditions; revisit
  when M9 is reached.
- **A browser user interface.** That is Ferrite (D1).
- **Embedding another engine as a fallback inside Lodestone.** The fallback is Ferrite's CEF (D14).
- **Bug-for-bug emulation of one engine** beyond what the Compatibility standard documents.
- **Benchmarks as goals in themselves.** A benchmark-specific optimisation that does not help the
  corpus is not done.

## 14. Keeping this plan current

- This document changes when a milestone's exit test is met, when a gate decides one of the
  options in section 5, or when the quarterly forecast moves a horizon. It does not track tasks.
- Each change updates the "Last updated" date and adds a line below.
- When a proposal here becomes a decision, the DECISIONS.md entry is the authority and this
  document links to it.

Change log:

- 2026-12-07: first version.
