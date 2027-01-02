![A dark crystal floating above a mountain valley at sunset](.github/pages/lodestone.webp)

# Lodestone

Lodestone is a new browser engine written in Rust. HTML and CSS parsing, the DOM, style
computation, layout and painting are implemented in this repository. It does not use Chromium,
Blink, CEF, WebKit or a system WebView. Lodestone is an independent engine; it does not
copy the architecture of other browser engines or reuse their code, with one exception: two parts of
[its JavaScript engine](https://github.com/felixarvid2/JavaScript-lodestone) are adapted from the
[Sanderling](https://github.com/sanderlingbrowser/sanderling) browser's (see [Licence](#licence)).

The engine is at an early stage. It is not a general-purpose browser engine and must not be used
for general web browsing.

Progress page: <https://felixarvid2.github.io/Lodestone/> (backlog, tests, agent activity; updated automatically).

## Status

Last updated: 2027-01-02

- The `rlh` unit (CSS Values 4 §6.1.2): `1rlh` is the root element's computed line height, with
  `normal` measured from the root's first available font and the initial line height used in the
  root's own `font-size` and `line-height`; its computed value stays unscaled so CSS `zoom` scales
  it once at layout. Elements using `rlh` are restyled when the root's line height changes. `lh`
  and `rlh` resolve to 0 in media and container queries.
- Gap decoration value lists (CSS Gaps 1 §4): `column-rule-width`, `column-rule-style`,
  `column-rule-color` and their `row-rule-*` counterparts accept comma-separated lists and
  `repeat(<integer> | auto, …)`; values compute (lengths resolved and snapped as border widths,
  `currentcolor` and relative colours resolved, integer calculations rounded half up) and
  serialize with the repeater kept, and the bidirectional `rule-width` / `rule-style` /
  `rule-color` shorthands set both axes and serialize only when the axes agree. Lists are capped
  (32 items, 32 values per repeat, repeat counts clamped to 1000). Assigning the lists to
  individual gaps and painting gap decorations outside multicol are not implemented yet: multicol
  paints the first value of each list.
- Web Animations 2 progress and timeline duration: `Animation.overallProgress` reports null without an
  effect or resolved current time, 0 for a negative current time or an infinite effect end, 1 for a
  non-negative current time with a zero effect end, and the current time divided by the effect end
  clamped to 0..1 otherwise. `AnimationTimeline.duration` is null on document timelines and a
  `CSSUnitValue` of `100%` on the scroll-driven timeline that `Animation.timeline` of a CSS
  scroll-driven animation returns; `ScrollTimeline` and `ViewTimeline` constructors are not
  implemented yet.
- CSSOM View GeometryUtils (`getBoxQuads({box, relativeTo})` and `convertQuadFromNode`,
  `convertRectFromNode`, `convertPointFromNode`): elements, text nodes and documents report
  border, margin, padding and content box quads per fragment (inline fragments included) with
  the existing transform code, so rotated corners survive; same-origin iframe chains convert
  across documents and unreachable documents throw `SecurityError`. `CSSPseudoElement` and
  `Element.pseudo()` expose `::before` and `::after` (one object per element and type, `type`,
  `element`, `parent`, `selectorText`, `pseudo()`); GeometryUtils on them measures the generated
  block, flex, grid, table and out-of-flow boxes and returns no quads when the pseudo-element
  generates none. Generated inline content without its own box (`display: inline`) is not
  measured yet, and `::marker` is not exposed through `Element.pseudo()`.
- Milestones: **M1 (minimal pipeline)** is functionally complete; most of **M2 (static web)** and
  **M3 (interactive static web)** is implemented; **M4 (scripted basics)** passes both
  application tests with scripting enabled; **M5 (modern sites)** was reached on 2026-12-21 on
  Linux ([M5 verification](docs/M5_VERIFICATION.md), with its limits). CI measures [Test262 and selected upstream WPT
  pages](tests/conformance/README.md) through the script host and WebDriver Classic.
  The [100-page site corpus](tests/sites/) measures rendering against Chromium and checks
  interactions on local snapshots.
  Timeline: M6 (Ferrite beta) from April to June 2027,
  estimated from the pace so far ([LONG_TERM_PLAN.md](docs/LONG_TERM_PLAN.md#pace-and-timeline)).
- A standalone program loads a local HTML file, parses it, computes styles, lays it out and renders
  a frame with Lodestone's own pipeline (CPU rasterization with tiny-skia).
- `::target-text` (CSS Pseudo-Elements 4) styles the passages a `#:~:text=` fragment
  names with `color`, `background-color`, `text-decoration-*` and `text-shadow`, inherited
  along the flat tree, falling back to the default violet background and black text.
- `<meta name="theme-color">`: the first valid meta outside `<template>` contents in the page
  document whose `content` is a CSS colour and whose optional `media` query matches the
  viewport and environment is reported through `ViewEvent::ThemeColorChanged` (also on
  mutations and media changes) and read with `View::theme_color()`; frame documents are not
  read and nothing is fetched.
- CSS Namespaces 3 `@namespace` resolves namespace prefixes and the default namespace in
  type and universal selectors (`ns|E`, `*|E`, `|E`, `ns|*`, `*|*`, `|*`) and attribute
  selectors (`ns|a`, `*|a`, `|a`, with the default namespace never applying to attributes)
  for HTML, SVG, MathML and inert XML elements and attributes, in sheets, `@supports selector()`,
  queries, `@scope`, `:has()` and `:nth-child(of S)`; default namespace does not apply to the
  subject compound of `:not()`/`:is()`/`:where()`, and attribute namespaces resolve from
  `xmlns` declarations under the matcher budget.
- Registered custom property animations (CSS Properties and Values API 1 §2.4): list syntaxes
  (`+`, `#`) interpolate item by item when both lists have the same length, colours interpolate
  premultiplied in sRGB, transform functions and lists interpolate function-wise or through
  matrices, and `<image>`, `<url>`, `<custom-ident>` and keyword values are discrete; Web
  Animations `composite: add/accumulate` and `iterationComposite: accumulate` apply to typed
  values, and animated values resolve through `var()` and inheritance in the same style flush.
  Computed registered colours serialize as `rgb()`/`rgba()` and comma lists with `, `.
  Registered and unregistered custom properties can transition (`transition: --x`, `all`):
  registered syntaxes interpolate by type, unregistered and `*` properties are discrete and
  start only with `transition-behavior: allow-discrete`; `<transform-function>` and
  `<transform-list>` do not interpolate across types. Custom property transition events and
  Web Animations controls follow the same rules as longhands.
- Typed `attr()` (CSS Values 5 §8.7) takes namespaced attribute names (`ns|attr`, `*|attr`,
  `|attr`) resolved through the stylesheet's `@namespace` map (`*|` matches namespaced
  attributes only), with an undeclared prefix making the attribute missing, and a `<url>`
  syntax component (`type(<url>)`, `type(<url>+)`,
  `type(<url>#)`) accepting a url token or `url(<string>)` without modifiers under the URL
  length cap; as for every `attr()` value, the result stays tainted, so using it as or in a
  `<url>` is invalid at computed-value time.
- List boxes (`<select multiple>` or `size > 1`) style `option` and `optgroup` rows with the
  author's CSS (background, colour, font, padding and the other box properties), show each
  shown `optgroup`'s `label` as a non-selectable row above its options (inheriting the group's
  text properties and greyed when the group is disabled, `optgroup:disabled`), paint a disabled
  option greyed (`option:disabled`, overridable by author rules) and a hovered row with a hover
  highlight that leaves the selection unchanged; click and keyboard selection skip group label
  rows, and clicking a label changes no selection.
- Corner shaping (`corner-shape`, CSS Borders 4 §3.7–3.9): the four physical `corner-*-shape`
  and four logical `corner-*-*-shape` longhands accept `round | scoop | bevel | notch | square |
  squircle | superellipse()` (with `calc()`, `infinity` and `-infinity`), compute and serialize
  as `superellipse(K)`, and interpolate through the normalized superellipse parameter in
  transitions. The `corner-shape` and side shorthands and the `corner` / `corner-*` sizing and
  shaping shorthands (physical and logical) set both the shapes and the corner radii. Borders
  (inner and outer curves, including differing widths), backgrounds, outlines, box-shadows,
  overflow and `clip-path` clips and hit testing paint the shaped corners with a bounded
  superellipse path (inner curves reduce the radii by the inset and keep the shape, an
  approximation of the spec's exact parallel-offset contour).
- The CSS `contain` property (CSS Containment 2): `none | strict | content | [ size ||
  inline-size || layout || style || paint ]`, with `layout` and `paint` establishing a
  formatting context, stacking context and positioned containing block, `paint` clipping to
  the overflow clip edge, `size` and `inline-size` reusing `container-type` containment, and
  `style` scoping counters and quotes to the subtree. Size containment from `contain` or
  `container-type` does not apply to non-atomic inline, internal table/ruby, table or cell
  boxes; atomic replaced inline boxes keep it.
- `calc-size()` in grid track breadths (`grid-template-columns`/`rows`, `grid-auto-columns`/`rows`,
  `minmax()` and `repeat()`): a definite basis evaluates once at layout, an intrinsic basis maps
  to its track sizing function with the calculation applied once to the base size (minimum
  breadth) or finite growth limit (maximum breadth); `auto` and `stretch` use the grid
  container's content box when definite, and `fit-content` caps at the available space;
  `fit-content()` arguments do not accept `calc-size()`, and table/replaced boxes still treat
  keyword bases as `auto` / none.
- CSS animations and Web Animations keyframes honor `interpolate-size: allow-keywords` for
  sizing properties (`width`, `height` and their `min-` / `max-` forms): a sizing keyword and a
  length interpolate through `calc-size()`, an existing `calc-size()` interpolates regardless,
  different keywords stay discrete, and extrapolated values clamp at zero in layout while the
  computed value keeps its calculation.
- CSS `zoom` (CSS Viewport 1 §4) scales layout used lengths and replaced, background and
  border-image natural sizes by the effective zoom; computed values stay unscaled, script CSSOM
  reports unscaled values (`getBoundingClientRect` uses the zoomed boxes and `currentCSSZoom`
  the effective zoom), hit testing uses the zoomed boxes, and zoom resets to 1 inside SVG.
- `visibility: collapse` on flex items (CSS Flexbox 1 §4.4): a collapsed item is removed from
  the main axis and from rendering (visible descendants too) while a strut keeps its
  first-round flex line cross size, using the spec's two-pass layout bounded by the flex
  re-layout budgets.
- `sizes="auto"` on `<img loading=lazy>` (HTML §4.8.4.2.2, §4.8.4.3.11): an allowed `auto`
  entry uses the image's laid-out width from the most recent layout (its last width when not
  rendered, otherwise the rest of the list or `100vw`), and the source is chosen again when a
  re-layout changes that width, in a bounded number of layout passes.
- `<input type=file>` draws its button with `::file-selector-button` (CSS Pseudo-Elements 4
  §3.5): author rules style its box, font, colour, background, border, padding, radius and
  other properties, `:hover` / `:active` / `:focus` / `:focus-visible` / `:focus-within` after
  the pseudo-element match the input's state, `display: none` hides the button, the UA sheet
  keeps the default look and disabled colours, and `getComputedStyle` reads the style.
- Anchor functions (CSS Anchor Positioning 1 §3.1, §5.1) also work as terms inside `calc()`,
  `min()`, `max()` and `clamp()` (at most 8 terms per math function; `anchor()` only in the
  inset properties) and as nested fallbacks: `anchor()` and `anchor-size()` may be the
  fallback of another anchor function, directly or inside a math function, where the property
  permits them and up to 8 nested anchor functions deep. Layout resolves each term and nested
  fallback against the chosen anchor box under the anchor work budget, with its own fallback
  (else `0` in math, or the property's initial value) when the anchor is missing. In CSSOM
  specified values they parse with the name and side or size in either order, serialize with
  the name first, keep percentages, `calc()` and nested functions in fallbacks, and simplify
  math functions containing anchor terms.
- CSS `if()` (CSS Values 5) also substitutes in generated `content` (`::before` / `::after`):
  its `style()`, `media()` and `supports()` conditions select a content list at computed-value
  time, keeping untyped `attr()` lazy and the existing branch, nesting and token caps.
- Gradient images in generated content (CSS Generated Content 3 §2, CSS Images 3 §3):
  `linear-gradient()`, `radial-gradient()`, `conic-gradient()` and their `repeating-` forms are
  `content` items of `::before` / `::after` and of elements. Each is an inline replaced box sized
  by the replaced-element rules (the default object size, 300 x 150 CSS px, when no size is
  given), filled in its content box and clipped by `border-radius`; `currentcolor`,
  `light-dark()` and zoomed lengths resolve at computed-value time under the existing
  content-item, gradient-stop and paint caps. An element whose `content` is one gradient is
  replaced by it; gradient items in `::marker` content are not painted.
- Block containers apply `justify-items` to normal-flow block children whose `justify-self` is
  `auto`, and resolve `justify-self`'s `left`, `right`, `self-start` and `self-end` against the
  containing block's and item's directions (CSS Box Alignment 3 §6.1). A non-`stretch` effective
  alignment makes an `auto` inline size shrink to fit (the width in horizontal modes, the height
  in vertical ones); auto margins take precedence and overflow follows `safe` / `unsafe`; floats
  stay unaligned. Works in vertical containers and for orthogonal children in either vertical
  mode.
- An absolutely positioned box with both insets set in an axis is aligned in its inset-modified
  containing block by `justify-self` (the containing block's inline axis) and `align-self` (its
  block axis) (CSS Position 3 §4.3, CSS Box Alignment 3 §6.1.2, §6.2.2): `normal` and `stretch`
  stretch an `auto` size of a non-replaced, non-table box (a replaced or table box keeps
  its fit-content size), while `start`, `center`, `end`,
  `baseline` and `last baseline` give it a fit-content size and align it by the containing
  block's writing mode and direction; `self-start` and `self-end` follow the box's own writing
  mode and direction and `left` / `right` are physical, in all writing-mode and direction
  combinations. Overflow alignment follows the default and `safe` rules in a later step.
- `<canvas>` is a replaced element while scripting is enabled (HTML §4.12.5): its intrinsic size
  is the `width` / `height` attribute pair parsed as non-negative integers (default 300 x 150),
  CSS sizing and `object-fit` / `object-position` work as for `<img>`, and it paints
  transparently until a 2D context draws into its bitmap (pixels are scaled into its content
  box). While scripting is disabled, its children are laid out as fallback content instead.
- `<video>` is a replaced element (HTML §4.8.6) with intrinsic size from its `width` / `height`
  attributes parsed as non-negative integers (default 300 x 150) and presentational hints; an
  already decoded `poster` image is painted into the box with `object-fit` (the UA sheet uses
  `contain`), otherwise the box paints transparently. Its `<source>` / `<track>` children and
  fallback content are not laid out. Media playback, decoding, poster fetching and controls are
  not supported.
- Permission requests are answered first by `EmbedderDelegate::permission_request(origin, request)`
  with `Allow` or `Deny` (denied by default, so `AllowAll` stays navigation-only and headless
  permissions are denied), before a page's script sees a result; an `Allow` reaches the
  `View::set_permission_handler` handler (or grants without one), the `WebPermission` event
  stream stays, and `View::permission_decisions()` returns a bounded record (at most 256
  decisions and about 1 MiB of request data).
- Test results (2026-12-17, Linux x86_64, Rust 1.97, `cargo test --workspace` on `main` at `9eb3c29`): 6280 passed, 0 failed, 13 ignored. `cargo fmt --all --check` and
  `cargo clippy --workspace --all-targets -- -D warnings` pass; `cargo deny check bans licenses
  sources` passes in CI.
- Test counts in the table below are all tests of a crate (unit, integration and doc tests) in
  that run.
- Detailed status and verified results: [docs/ENGINE_ROADMAP.md](docs/ENGINE_ROADMAP.md)

| Crate | Purpose | Status |
|---|---|---|
| `lode-dom` | Arena DOM (`Document`, `NodeId`) | **Implemented** (76 tests) |
| `lode-html` | HTML tokenizer and tree builder | **Implemented** (135 tests, including the html5lib conformance harness) |
| `lode-css` | CSS tokenizer, parser, cascade, computed values | **Implemented** (minimal scope; 1008 tests) |
| `lode-text` | Bundled fonts, shaping, metrics, line breaking | **Implemented** (minimal scope; 74 tests) |
| `lode-layout` | Box generation, CSS 2.1 block and inline layout, inline-block, list markers, inline element boxes (`box-decoration-break: slice | clone`), `position: relative | absolute | fixed | sticky`, flexbox, grid (with subgrid), `grid-lanes` column and row lanes, tables, multi-column | **Implemented** (minimal scope; 1165 tests) |
| `lode-svg` | Bounded SVG image rasterization for `<img>`, CSS images and canvas | **Partial** (8 tests; inline SVG roots are snapshotted as images) |
| `lode-av1` | AV1 still pictures (intra frames) to YUV planes, for AVIF; written from the AV1 specification | **Implemented** (3 tests) |
| `lode-image` | Bounded image decoding (BMP, PNG, JPEG, GIF, WebP, AVIF) to premultiplied RGBA8 | **Implemented** (31 tests) |
| `lode-net` | URL policy, origins, fetch types, limits, `data:` and `file:` loading, opt-in cookie jar (no transport of its own) | **Implemented** (minimal scope; 250 tests) |
| `lode-js` | Bounded script context on our own engine, [JavaScript-lodestone](https://github.com/felixarvid2/JavaScript-lodestone) (D21): limits, benchmarks; phase 7 groundwork (event loop, DOM wrappers, core DOM bindings: interfaces, lookup, selectors, tree mutation, `DOMException`, D17). Wired into `lodestone` behind the opt-in `EngineConfig::scripting` (off by default, D16): classic scripts | **Partial** (648 tests; inline and external scripts, core DOM, timers, events, navigation, storage, Fetch and CSSOM basics) (see [docs/design/JS_GATE.md](docs/design/JS_GATE.md)) |
| `lode-wasm` | WebAssembly interpreter in safe Rust, `wasmparser` as validator (D32) |
| `lode-crypto` | The algorithms and key formats of Web Crypto over RustCrypto, dalek and ring (D35) |
| `lode-paint` | Display list and CPU rasterization (tiny-skia), PNG | **Implemented** (minimal scope; 427 tests) |
| `lode-gpu` | wgpu compositor: CPU-rastered tiles composited on the GPU on a thread of its own, scrolling without painting, tiles kept across display lists (D13, steps 1–3) | **Partial** (91 tests; used by `lode-shell --window --gpu`) |
| `lodestone` | Public embedding API | **Implemented** (minimal scope; 2393 tests) |
| `lode-shell` | Test host (render a file to PNG, or show it in a window) | **Implemented** (minimal scope; 35 tests) |
| `lode-fuzz` | Fuzzing entry points, generators and a stable-toolchain fuzz driver | **Implemented** (45 tests) |

## Pipeline

```
HTML text -> lode-html -> Document -> lode-css (UA + <style> sheets) -> StyledDocument
          -> lode-layout (+ lode-text) -> LayoutTree -> lode-paint -> DisplayList -> Frame (RGBA / PNG)
```

See [docs/ENGINE_ARCHITECTURE.md](docs/ENGINE_ARCHITECTURE.md) for crate boundaries.

## Build and test

The JavaScript engine is a submodule: clone with `--recurse-submodules`, or run
`git submodule update --init` once in a clone you have.

Toolchain: Rust 1.97 (pinned in `rust-toolchain.toml`), edition 2024.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check bans licenses sources
```

Independence: `cargo-deny` bans browser engine and WebView crates, and CI fails if `cargo tree`
lists a Chromium, CEF or WebView crate. See [docs/ENGINE_TESTING.md](docs/ENGINE_TESTING.md).

## Shell usage

`lode-shell` is a local test host. It enables `file:` URLs because it only loads local files.

```sh
cargo run -p lode-shell -- [--png OUT] [--width N] [--height N] [--scale F] [--full-page] [--window] [--enable-javascript] [--wait MS] [--events] <FILE|URL>
```

For example, this renders the fixture to a PNG:

```sh
cargo run -p lode-shell -- tests/fixtures/hello.html --png out.png
```

`--window` shows the page in a window (winit and softbuffer). It was checked to start under Xvfb
with a screenshot of the rendered page. `--window --gpu` presents through the wgpu compositor
instead (`lode-gpu`), which runs on a thread of its own: on pages without script listeners that
may cancel the wheel, a wheel that is not over a frame scrolls there (gliding for line-based
wheels), and so do the scroll keys while nothing that takes them has focus, moving tiles rather than painting
the page again. Most scrollable boxes are scrolled there too, as layers of their own.
Without a usable GPU it falls back to the CPU frame. It was checked the same way on lavapipe,
with wheel input sent through XTest. Wheel handling in the window has not been
exercised. On Linux, window mode needs `libxkbcommon-x11` at runtime.

### Read and select with the keyboard

Press **F7** in either window to place a caret in the top document. Use
the arrow keys or Home and End. Hold Shift to select. Ctrl or Meta with
Home or End goes to the first or last selectable text. Press F7 again to
turn the caret off and keep the selection. A new document starts with it
off. Form controls, editors and focused frames keep their normal keys.

Shift-click on text to extend the selection. Double-click and drag for
whole words, or triple-click and drag for whole blocks. To keep selecting
below or above the viewport, hold the pointer just inside its lower or
upper edge. This scrolls the top page.

### Find in page

Press **Ctrl+F** (or Cmd+F) in either window mode. Type to highlight matches.
Enter or F3 moves forward, Shift+Enter or Shift+F3 moves back. Use Alt+C for
match case, Alt+W for whole words and Alt+I to ignore accents. Escape closes the find window and
clears the highlights. A click in the search field selects the query.
The dialog accepts up to 256 Unicode characters and reports up to 1000
matches. The page receives no search keystrokes. The top renderer processes
the query, including in isolation. Separate remote renderers are excluded.

The same search can highlight a specific match in a viewport PNG.

```sh
cargo run -p lode-shell -- --find cafe --find-ignore-accents --find-word --find-index 2 --png result.png page.html
```

The example finds the second whole word matching “cafe” or “café”.
Add `--find-case` for case-sensitive comparison. Match numbers start at
1 and follow document order. Without an explicit index, search starts
at the viewport and reports 0 of 0 on a miss. An unavailable explicit
index fails before writing the PNG. The query is a command-line argument,
so avoid private text. As in the window, matching uses the original text
and highlighting does not change it.

## Limitations

- Networking is opt-in. By default only `about:blank`, `file:` URLs (off by default in the engine,
  enabled by the shell) and HTML strings passed in by the embedder are loaded. `http(s)` documents
  load when the embedder supplies a `Fetcher` (`ViewServices`; `lode-shell --allow-network` supplies
  the built-in `HttpFetcher`): redirects are followed (20 hops, URL policy per hop), the type is
  sniffed, `text/html` renders and `text/plain` renders as preformatted text, a BMP, PNG, JPEG, GIF or WebP response as an image document; attachments and other types (SVG included) are reported as downloads (`ViewEvent::DownloadRequested`, the engine saves nothing). Cookies only with the opt-in `--cookies` (in memory, third-party blocked), in `--isolated` mode always; an in-memory HTTP cache (RFC 9111, private; `--no-cache` turns it off); no
  proxy; HTTP/1.1 only. Without a fetcher `http(s)` fails with `UnsupportedScheme`; `data` and
  other schemes fail the same way.
- JavaScript is **off by default** (`EngineConfig::scripting`, `lode-shell --enable-javascript`). When on, inline
  classic `<script>` elements run while the page is parsed (`lode-js`; the view needs a thread with a
  64 MiB or larger stack) and `noscript` contents are raw text (`ParserOptions::scripting`).
  With scripting enabled, the window wakes for timers and animation frames without input.
  For PNGs, `--wait 500` waits up to 500 ms for scheduled work. With `--allow-network`
  the shell listens for Fetch and XHR replies for the full interval. Offline it exits early when idle.
  Without `--wait`, snapshots drain only work already due, with a 100 ms limit on repeated pumps.
  Scripts can read and write `innerHTML` and `outerHTML`, insert adjacent nodes, and parse separate
  inert HTML documents with `DOMParser` (1 MiB of HTML per call). Scripts parsed from HTML fragments stay inert.
  Scripts can also read and set live input and textarea values and input checkedness.
  `location` (including `location.ancestorOrigins`, up to 256 ancestor origins masked by the iframe's referrer policy), `history`, `popstate` and `hashchange` support client-side routing. Obsolete `<marquee>` members (`start()`, `stop()` and the conditional `loop` reflection, without scrolling animation), `getSVGDocument()` on `iframe`, `embed` and `object`, and `HTMLFrameElement.contentWindow` / `contentDocument` (null: frame elements do not create browsing contexts) are available. History edits take
  effect immediately. `View::pump` runs pending loads, traversals and form submissions. Forms expose
  `submit()` and `requestSubmit()` and follow CSP `form-action`, including on redirects.
  Web origins get in-memory `localStorage` per engine and `sessionStorage` per view. Configure
  persistence and private storage with `Engine::with_web_storage`. `document.cookie` uses the
  transport's opt-in jar, which `lode-shell --cookie-file` keeps across runs. HTML strings and error pages have opaque origins and no site data.
  With a fetcher, HTTP(S) pages can call `fetch` with a URL or `Request`. The view handles
  CSP, CORS, preflight, credentials and cancellation. Drive `View::pump` to settle promises.
  `Response` supports status, filtered headers and UTF-8 text. `AbortController` and
  `AbortSignal.timeout` can cancel requests.
  With the same opt-ins, HTTP(S) pages can load classic `<script src>` elements. Parser-blocking
  scripts run in place. Deferred scripts run before `DOMContentLoaded`. Async scripts and
  scripts made with `document.createElement("script")` use the worker pool and `View::pump`.
  The loader checks CSP, SRI and `crossorigin`. See the [security model](docs/SECURITY_MODEL.md).
  Module scripts (`type=module`, static and literal dynamic `import`, import maps) load the
  whole graph first with module CORS, CSP and the strict MIME check.
  `<iframe>` documents run scripts in a context of their own, with the frame's origin and
  `sandbox`. Documents of one origin use each other's objects; windows of different origins talk
  through `postMessage`.
  The two M4 task-list pages exercise form input, delegated events and history through the public API.
  Scripts can observe layout changes and scroll containers. The viewport scrolls vertically.
  Not supported: scripts in XHTML documents, `mouseover`-style events,
  most DOM APIs.
- The default shell and library run in a single process. On Linux, try
  `lode-shell --isolated --events --png page.png example.html` for a separate CPU renderer,
  a mandatory syscall filter and origin-restricted networking. With `--allow-network`,
  add `--remote-frames` for nested cross-origin iframes in separate processes (eight slots total).
  Isolated windows use wgpu in the parent with CPU fallback. Use `--cpu` for CPU display
  or `--gpu` to request GPU readback for an isolated PNG. `--mcp` lets an AI agent use the window
  as a person does ([MCP server](docs/MCP.md)). See the
  [limits and threat model](docs/design/RENDERER_ISOLATION.md) before use.
- Loads are synchronous. Input: wheel scrolling and pointer events (hover, `:hover` / `:active`,
  cursor, link clicks, new-view requests); keyboard scrolling, Tab / Shift+Tab focus over links and `tabindex` elements with
  `:focus` / `:focus-visible` / `:focus-within` and a focus ring (`outline-style: auto`: two pixels in the UA focus colour `#1A73E8` following `border-radius`), Enter on a focused link (also inside an `<iframe>`, with its own focus sequence, scroll keys and link rules), `autofocus` after a load (the first focusable shown element with a box in the page document's tree order if nothing else has focus, once per page; a `<dialog>`'s `autofocus` element takes focus when `show()` / `showModal()` runs; not in frame documents), `accesskey` (Alt+key, or Alt+Shift+key; Ctrl+Alt+key on macOS) focusing and activating the first match in the page document (not in frames), text selection in the page or in an `<iframe>`'s document (drag, double / triple click, Ctrl+A / C; only one document selects at a time) and find in page across the page's and every frame's text, and typing into a focused form control (see below); there is
  with scripting on, clicks, mouse moves, keys, focus, `submit` and `reset` reach listeners and `on*` attributes and `preventDefault` cancels the default action. `View::hit_test` finds the topmost element under a point, including inline
  elements and links, and honours `pointer-events` (no `opacity: 0` targets).
- Form controls: `<input>` (text-like types, checkbox, radio, buttons, hidden), `<textarea>`,
  `<button>` and `<select>` (closed state) are drawn from their attributes, and `:checked`, `:disabled`,
  `:required` and the other form pseudo-classes match. Controls take focus (click, Tab) and can be
  edited: typing, Backspace / Delete, arrows, Home / End, undo and redo (Ctrl / Meta + Z,
  Ctrl / Meta + Y or Shift + Z), a caret placed by click, selection inside
  fields (Shift + keys, Shift + click, drag in page and frame documents, double click, Ctrl + A / C / X),
  long values scrolling, a drag outside the content box auto-scrolling the field toward the pointer at
  most 16 CSS px per frame, ArrowUp / ArrowDown in a textarea moving along its laid-out visual lines
  (soft wraps, empty lines and preserved newlines, keeping the preferred column, in page and frame
  documents),
  `maxlength`, `readonly`, a textarea's Enter; a click or Space toggles a checkbox and checks a
  radio (its group unchecks);
  the arrow keys change a select's option (no pop-up). A list box (`<select multiple>` or `size`
  above 1) is N rows high (4 by default with `multiple`, `size` overrides it), shows each option
  on its own row (white space preserved, clipped to its rows) with author styles on the option
  and optgroup rows, paints disabled options greyed and the hovered row with a hover highlight
  (without changing the selection), and highlights the selected options over their rows; a
  click, Shift + click, Ctrl / Meta + click and the arrow keys (Shift extends a range) select
  its options, skipping disabled ones, and form submission sends every selected option (one
  without `multiple`). Forms submit: a submit button (click, Enter,
  Space) or Enter in a field sends the form with `GET` (query replaced) or `POST`
  (`application/x-www-form-urlencoded`, `text/plain` or `multipart/form-data` with the files chosen
  through the host picker, 16 MiB at most) through the view's `Fetcher`, with
  `formaction` / `formmethod` / `formenctype`, the `form` attribute, a text field or textarea
  `dirname` entry (`ltr` or `rtl` from its computed `direction`), redirects as in Fetch (a POST
  followed by 301, 302 or 303 becomes a GET), reset buttons, and `<label>` clicks that toggle or focus
  the labelled control; reload and back / forward never re-submit. Constraint validation
  (`required`, `pattern`, `novalidate` / `formnovalidate`, `:valid` / `:invalid`) blocks a
  submission. A submission (`GET` or `POST`, with its body and `Origin`) whose `formtarget`,
  `target` or `<base target>` names an `<iframe name>` of the page loads in that frame; every other
  target navigates this view. Forms inside frame documents submit too (buttons, Enter, Space,
  `requestSubmit()`), under the frame's own `form-action`, `allow-forms` and the frame link rules
  for their target; `<base target>` also applies to links of the page and of frames. Not supported: IME, spellcheck, a
  clipboard API (copy is an event, paste is `InputEvent::Text`), bidi-aware caret movement in
  fields, the select pop-up, built-in `date` / `time` /
  colour / file pickers (`date` and `time` are drawn as text, `color` as a swatch and `file` as a
  button styled by `::file-selector-button` with the text after it; with scripting, a click on a file input and `showPicker()` ask the
  host through `WebRequest::Picker`, and without a host nothing happens), vertical sliders and tick marks, `<datalist>`, `<dialog>`'s `showModal`, top layer and
  `::backdrop`. `<progress>` and `<meter>` are drawn as bars, `input type=range` as a slider (mouse and
  keys) and `<dialog open>` as a centred box. `accent-color` (inherited, `auto` or a colour) recolours the accent parts of checkboxes, radio
  buttons, `range` sliders and `progress` bars (disabled controls stay grey and `meter` keeps its
  own colours); `caret-color` (inherited, `auto` or a colour) colours the text caret in fields and
  contenteditable hosts. `appearance: none | auto | <compat keywords>` is parsed and
  computed, the UA sheet sets `appearance: auto` on the controls, and `appearance: none` removes
  the checkbox, radio, range, progress and meter marks and the select arrow (the colour swatch is
  the input's value and stays), leaving the author's background, border and content.
- Subresources: `<img>` images (BMP, PNG, JPEG, GIF first frame, WebP) load from `data:` URLs and, next to a
  `file:` document, from `file:` URLs, and are decoded under size limits; `http(s)` images load
  asynchronously through the embedder `Fetcher` on the worker pool (broken until they arrive), `<link rel=stylesheet>` and `@import` load from `data:`, `file:` and an embedder
  `Fetcher` (on the worker pool in deferred mode: the first paint waits at most 2 s for the sheets pending at the build, later arrivals restyle the page; inline with a 2 s budget in the default immediate mode), and a broken image with nonempty `alt` shows a small
  icon and its alternative text. The JPEG EXIF orientation is applied (`image-orientation: from-image`, the
  initial value); `image-orientation: none` shows the pixels and the intrinsic size as stored in
  the file (so a 90° or 270° orientation gives the transposed natural size).
  `<base href>` is honoured for links, images and sheets, and `url()` in a sheet is relative to the sheet. `srcset`, `sizes` and `<picture>` choose the source (re-chosen on resize and zoom). `image-set()` (and `-webkit-image-set()`) in `background-image`, `content`, `list-style-image`, `mask-image`, `border-image-source` and `mask-border-source` picks the candidate for the device pixel ratio (and a supported `type()`), scales the intrinsic size by its resolution and is re-chosen when the pixel ratio changes. Not supported: animated GIFs
  (first frame only).
  Bounded SVG images work in `<img>`, CSS backgrounds, list markers, generated content and
  canvas. See [the image subset](crates/lode-svg/README.md). Inline fragments lack backgrounds.
- HTML: SVG and MathML foreign content is parsed (namespaces, name adjustments, breakout tags,
  integration points, `<![CDATA[`), but not rendered: the elements are laid out and painted as
  ordinary boxes. XHTML (`application/xhtml+xml`, `.xht`/`.xhtml`, `application/xml` with an XHTML root) is parsed as XML (CDATA, namespaces, the HTML named
  references under an XHTML DOCTYPE, XML declaration encoding; a malformed document shows an "XML Parsing Error" page; `<?xml-stylesheet?>` and external DTDs are not supported). Encoding sniffing is partial (BOM and `<meta>` prescan for UTF-8, UTF-16, the WHATWG single-byte encodings and the multi-byte decoders (Shift_JIS, EUC-JP, ISO-2022-JP, GBK, gb18030, Big5, EUC-KR, replacement, x-user-defined; no encoders); the HTTP `Content-Type` charset of documents, frames, style sheets and classic scripts is honoured; module scripts are UTF-8; the default is UTF-8). Fragment
  parsing (section 13.4) is implemented for HTML and foreign context elements, including their
  attributes (an `annotation-xml` context with an `encoding` attribute is an HTML integration
  point). A `template` element's contents are an arena node in the document tree, not a fragment
  with its own owner document.
- CSS: selectors include `+`, `~`, the structural and `:nth-*` pseudo-classes, and `:not()`,
  `:is()`, `:where()` with complex arguments (combinators, forgiving lists for `:is()`/`:where()`).
  `:has()` with relative selector lists (descendant, `>`, `+`, `~`; budgeted).
  `:nth-child(An+B of S)` takes a complex selector list. `:lang()` takes a list of identifiers or
  strings, matched against the element's content language (the nearest `lang` or `xml:lang`
  attribute) with the RFC 4647 extended filtering algorithm. `:heading` and `:heading()` match
  HTML headings at their computed heading level (`headingoffset` and `headingreset` on ancestors,
  crossing shadow roots; `headingOffset` and `headingReset` IDL attributes). `:hover`, `:active`, `:focus`, `:focus-visible`, `:focus-within`, `:link` and `:any-link` are supported. Not supported: other pseudo-classes and pseudo-elements (only `::before` and
  `::after` with `content` made of strings, counters, `attr()`, quotes and a single `url()` / `image-set()`, `::marker`,
  `::first-letter`, `::first-line`, `::placeholder`, `::details-content` and `::file-selector-button`
  (the last accepting user action pseudo-classes after it) are supported).
  `@import layer()`,
  `env()` and `attr()` work outside `content` (other substitution functions are not supported). `display: grid-lanes | inline-grid-lanes`,
  `grid-lanes-direction` and `fit-tolerance` parse and compute; column and row lanes are laid out (placement in the
  lowest lane run within the `fit-tolerance`, `dense` packing into a skipped space with `grid-auto-flow`,
  stacking, `track-reverse`, `fill-reverse`, `align-content`, `justify-items` / `justify-self` in the
  lane and `align-items` / `align-self` in the stacking axis (each item's opening below it is its
  alignment space, so `stretch` grows over it), with `flow-start` / `flow-end`; an out-of-flow child's
  static position is the content box start of the stacking axis, not moved by `align-content` (with
  `track-reverse` it is the end of the lanes axis instead); a row subgrid's own row is the lanes'
  stacking row it takes, sized only by its items in that row (its whole content overflows); in row
  lanes the runs tie within the `fit-tolerance`, `dense` packs into a skipped space, `fill-reverse`
  mirrors the items from the inline end, `align-items` / `align-self` align an item in the rows it
  spans (`first baseline` and `last baseline` share per start lane, first shifted down to the
  largest baseline and last against the lane's block end) and `justify-items` /
  `justify-self` in the stacking axis (the opening after it, the last one
  reaching the inline content end), the container's own first and last baselines are those of
  the items intersecting its first and last non-empty lane (a subgrid's items included), but an
  item's percentage height, `justify-content` and stacking-axis `stretch` and `last baseline`
  there, and lane sizing from the final placement, are not supported; a `grid-lanes` row subgrid (`grid-template-rows: subgrid`) takes the parent's rows as
  its lanes, at the parent's gap and merged line names, its items contributing per track and its
  auto inline size stretched over its lane run). `stretch` and `stretch()` size both axes
  (`width`, `min-width`, `max-width` and the logical inline forms, and `height`, `min-height`,
  `max-height` and the logical block forms); block-axis `stretch` applies to normal-flow,
  floated, `inline-block`, replaced and absolutely positioned boxes (replaced boxes keep their
  ratio and transfer `min-*` / `max-*` through it; positioned boxes fill the padding box between
  the insets or from the static position), flex items (row cross size and column main size,
  including wrapping lines) and grid items (their grid area and definite tracks), with replaced
  flex/grid items transferring the ratio and `aspect-ratio` boxes transferring through the ratio;
  table boxes, row groups, rows and cells resolve block-axis `stretch` against the table's
  definite content height, and table cells take `stretch()` widths and width limits (lengths as
  the border box, percentages of the table's column space; a bare `stretch` width acts as `auto`
  while columns are measured); in vertical writing modes the physical axes map through the
  writing mode, so `stretch` works on both axes including percentage children (intrinsic
  keywords in a vertical subtree still lay it out horizontally). `@media` has `update` (fast),
  `display-mode` (browser), `prefers-reduced-transparency` (no-preference) and `scripting`
  (`enabled` or `none` from the document's scripting flag, including each frame's sandbox;
  `initial-only` never matches). See the roadmap for the full list.
- Layout: `baseline-source: auto | first | last` picks the first or last baseline of an
  `inline-block`, `inline-flex`, `inline-grid` or `inline-table` box for alignment in its line
  (`auto`: the last line for an inline-block, the first baseline otherwise).
  `alignment-baseline` (not inherited, initial `baseline`) and `dominant-baseline` (inherited,
  initial `auto`) align the matching `<baseline-metric>` baseline of an inline box or atomic
  inline with its parent's (`middle`/`mathematical` use the x-middle, `central` the content
  area midpoint, `hanging` the 0.6em fallback, `ideographic` text-under; the legacy SVG aliases
  `text-before-edge`/`text-after-edge` are accepted as `text-top`/`text-bottom` and serialize
  canonically; `vertical-align` does not reset
  `alignment-baseline`, and its `text-top`/`text-bottom`/`middle` keywords keep their CSS 2.1
  offsets while `alignment-baseline` is `baseline`; `vertical-align: baseline`, `sub`, `super`
  and lengths align to the parent's dominant baseline). Floats are placed
  (`float: left | right` for block boxes, at most 128 per block formatting
  context), lines are shortened around them (also in nested blocks), boxes that establish a block
  formatting context are narrowed to fit beside them and are as tall as the floats they contain
  (unless the height is definite or size-contained), and `clear` moves a box below the floats it
  clears. `initial-letter` drop caps (`::first-letter`, the full `<size> [<integer> | drop | raise]`
  grammar with `calc()` sizes and sinks) size the letter from the cap height of the surrounding
  text and the number of lines, place a raised or sunken cap by its alphabetic alignment (its
  baseline `sink - 1` line heights below the first line's baseline, or its cap line on the first
  line's cap line when the size is less than the sink), and move the line down when the cap's
  top would rise above the block's content edge, with the following lines (and those of the
  following blocks) wrapping beside its exclusion area like a float (shifted inward or down to
  clear the block formatting context's floats, with inline-start floats on later lines clearing
  the cap, and the area extended down to the glyph ink; a right-to-left cap sits at the right edge
  and wraps lines on its left; in `vertical-rl` and `vertical-lr` the cap spans columns along the
  block axis and excludes the following columns beside it). The cap aligns to the first line's
  actual baseline, so a ruby annotation that makes that line taller moves the cap with it, while
  the sink shift and font sizing use the containing block's line height. The used font size is
  capped at `MAX_FONT_SIZE`; only alphabetic alignment is supported (`initial-letter-align` and
  `initial-letter-wrap` are not), `clear` does not clear an initial letter, and a cap extending
  below its lines does not grow the block.
  `float` drop caps (`::first-letter`) float the letter on either side, shortening the following
  lines and growing a block formatting context that contains it.
  (`relative`, `sticky`, `absolute` and
  `fixed` are implemented; `fixed` stays in the viewport, in an `<iframe>` document in the frame's), no
  replaced elements other than `<img>`, `<iframe>`, `<video>` and `<canvas>` (while scripting is enabled) (nested documents without scripts; links inside a frame navigate it by `target` (a sandboxed frame only itself and its descendants, the page with `allow-top-navigation`, a new view with `allow-popups` and `allow-popups-to-escape-sandbox`; a name reaches only frames the link's document is familiar with), the pointer's `:hover` / `:active` and a press's focus apply there, its focus takes the scroll keys, Enter and Tab across the page's and every frame's focusables, a frame's own scroll covers both axes (wheel and ArrowLeft / ArrowRight, its viewport and scroll containers; it chains horizontally to the page's containers only), and with `EngineConfig::show_scrollbars` a frame shows its own overlay scrollbars for its document's scroll and its scroll containers, no frame history, see `docs/ENGINE_ROADMAP.md`). Multi-column layout (`column-count`, `column-width`, `columns`, `column-gap`, `column-rule*`,
  `column-fill`) cuts between blocks and lines only (out-of-flow boxes do not lengthen the columns; content before a `column-span: all` box is balanced even with `column-fill: auto`, and `column-fill: auto` with an auto height fills one column sequentially): `column-span: all` on block children and in-flow block or float descendants (nested spanners are promoted; flex, grid, table, replaced, out-of-flow and inner multicol boxes are boundaries), `break-before` / `break-after` / `break-inside` (with the legacy `page-break-*` aliases) (`column`, `always` and `all` force a column break, also in nested blocks; `avoid` / `avoid-column` avoid a break before, after or inside the box, moving a box that fits a column whole to the next column and still cutting one taller than a column; a forced break wins over avoid; `page`, `avoid-page` and `avoid-region` have no effect on screen), no `orphans` / `widows`, and tables, flex
  and grid containers and inner multicol containers are not cut. Grid supports explicit tracks, `repeat(auto-fill | auto-fit)`, named lines and areas, line, name and `span` placement,
  row / column and `dense` auto-placement and `justify-content` / `align-content` (`align-items: baseline` supported; an item's `aspect-ratio` sizes an auto row from its width and an intrinsic `height` keyword keeps its content block size; `grid-template-rows/columns: subgrid` takes the parent's tracks across the item's span with the parent's gap and line names, subtracts the subgrid's own edges, and its items size the parent's tracks per track on both axes (its own `grid-template-areas` name its lines); no `last baseline`; `grid-lanes` column and row lanes are laid out (see CSS above); `grid` and `grid-template` shorthands are supported). Tables support `table-layout: fixed`, percentage column
  widths and `<col>` / `<colgroup>` (`width`, `span`, backgrounds, collapsed borders), `colspan` /
  `rowspan`, `border-collapse`, `caption-side`, `vertical-align` in cells, `empty-cells`
  and `min-width` / `max-width` on cells and columns (no table wrapper box).
  Flexbox supports `flex-wrap`, `order` and `gap` (baseline alignment in rows only); an item's `aspect-ratio` gives its auto cross size from its main size, and `flex-basis: content` takes it from a definite cross size. A flex container's intrinsic sizes follow CSS Flexbox 1 §9.9: single-line rows use the ideal algorithm's desired flex fractions, min/max sizes and contributions (a multi-line row's min-content is its widest contribution), and a wrapping column whose `height` or `max-height` is definite (a percentage resolved against a definite containing-block height) sums its lines' widths.
  Image markers use a one-em box. `line-clamp: auto` and the block-ellipsis forms of
  `line-clamp` are not supported (`text-wrap: balance` handles blocks of up to 6 lines and
  `text-wrap: pretty` the last line of blocks of up to 16 lines; `text-wrap: stable` lays out as
  `auto`). `white-space-trim` (`none | discard-before || discard-after || discard-inner`, also in
  the `white-space` shorthand) trims collapsible white space at inline elements and inline-block
  boxes and, with `discard-inner`, all white space (across segment breaks) at a block container's
  start and end, in line layout and intrinsic widths.
- Fonts: the bundled Liberation Sans and Serif (the generic `sans-serif` and `serif`), DejaVu
  faces (`monospace` and fallback), Open Sans and a fixed Noto Sans for `system-ui` (regular and bold), plus opt-in system fonts
  (`EngineConfig::system_fonts`, `lode-shell --system-fonts`; named `font-family` entries only, no
  `font-stretch`); the `font` shorthand accepts the system font keywords `caption`, `icon`, `menu`,
  `message-box`, `small-caption` and `status-bar` as its whole value, mapping each to fixed bundled
  `sans-serif` longhands independent of the host; `@font-face` loads TrueType, OpenType, WOFF 1.0, WOFF2, and TrueType/OpenType collections (`.ttc`/`.otc`, also inside WOFF2; a usable member face is selected for the rule's family, weight, style and width; no `local()`; `size-adjust` and ascent/descent/line-gap overrides scale its outlines, advances and metrics, and `font-feature-settings` / `font-variation-settings` descriptors set defaults (including per-code-point ranges for feature settings) that element properties override); Liberation and Open Sans include italic and bold italic faces, other bundled italics use a synthetic oblique and bold monospace is synthesized (`font-synthesis` controls both); `font-kerning` (the `kern` feature),
  `font-size-adjust` (an ex-height ratio, scaling the used font size; the other aspect ratios and
  `from-font` are not supported) and `math-style` / `math-depth` with `font-size: math`
  (`math-style: normal | compact`, inherited; `math-depth` inherited, initial `0`, `auto-add`
  adding one in compact style; `font-size: math` scales the parent's font size by 0.71 per depth
  level, bounded, and `math-depth` transitions and animates as an integer; the UA sheet sets
  `math-style: compact` on `math` and the script-depth rules on script and fraction children;
  MathML `mspace` boxes, `mrow` rows with aligned baselines and preferred widths, unknown
  elements as `mrow`, and `display: block math` / `inline math` are laid out; fractions,
  radicals, scripts, operator spacing, `math-shift`, `math-auto` and the OpenType MATH table
  constants are not supported). Bidirectional text (`direction`, `unicode-bidi`, `dir`, `<bdo>`, `<bdi>`, UAX #9 reordering) works in block, inline, flex, grid and table layout (`text-overflow` with `clip`, `ellipsis`, `<string>` and two values included). `writing-mode: vertical-rl | vertical-lr` lays out block-level boxes with block-level children or inline content in vertical columns, lays out a horizontal box inside a vertical one in its own axes (nested orthogonal boxes up to 8 deep), supports mixed vertical writing modes, vertical inline-blocks in horizontal parents, inline-blocks and floats on vertical lines, and paints text rotated 90° clockwise or upright per character (`text-orientation`), with a small Unicode Vertical_Orientation table; logical properties resolve their axes through the writing mode and direction; `text-decoration` lines (with styles, thickness and `text-decoration-skip-ink`), `text-emphasis`, shadows, overflow markers, bidi and ellipsis follow the columns, and `initial-letter` drop caps span and exclude columns along the block axis; tables, flex, grid, multicol, list items, `::first-line` and relative inline positioning in vertical modes are not supported.
- Floats accept `shape-outside` (`inset()` with round, `rect()`, `xywh()`, `circle()`, `ellipse()`,
  `polygon()` with nonzero or evenodd fill and at most 1024 points, `shape()` and `path()` (SVG
  path data; flattened within a 1024-point budget across contours), a reference box
  `margin-box | border-box | padding-box | content-box`, and an image: `url()` or a
  linear/radial/conic gradient), `shape-margin` (a non-negative length-percentage of the
  containing block's width) and `shape-image-threshold` (a number, percentage or `calc()`
  clamped to `0..=1`): lines beside a float wrap around the resolved shape, clipped to its
  reference box and grown by the margin (an unclipped polygon is dilated exactly with rounded
  joins), or around the alpha channel above the threshold of an image sized to the float's
  content box (sampled on at most 256 x 256 cells and grown within the margin box). `url()`
  shape images load in CORS anonymous mode; float placement, `clear` and
  block-formatting-context height keep the margin box. `image-set()` is not accepted for
  `shape-outside`.
- Rendering: CPU only. GPU rendering (wgpu) is **Planned**. `dashed`, `dotted` and `double` borders
  and `outline` are painted (also on rounded corners; `groove`/`ridge`/`inset`/`outset` borders
  are painted solid; `outline-style: auto` draws a two-pixel focus ring in the UA focus colour
  `#1A73E8` following `border-radius`, whatever its width and colour). Rounded corners, opacity, `filter`, `backdrop-filter` (blur, drop-shadow and the colour functions; no `url()`), `clip-path` basic shapes, `mask-image` masks (gradients and loaded `url()` images), 2D transforms and projective 3D transforms (`perspective()`, the `perspective` and `perspective-origin` properties, `transform-style: preserve-3d` without depth sorting, `backface-visibility`), text decorations (with `text-decoration-style`, `-thickness` and `-skip-ink`) and `overflow: hidden` clipping (to the
  padding box, with rounded corners) and `box-shadow` (outer and inset, blur capped at 100 px) and `text-shadow` are implemented; gradient backgrounds are supported, images are not, and `background-blend-mode` blends each background image layer with the background colour and the layers below it (never with the content behind the element). The straight
  edges of backgrounds, borders (inner edges too), decoration lines and background painting areas
  snap to device pixels, and a computed `border-width` and `outline-width` snap as a line width
  (the cascade does it, so layout uses the widths paint draws), so boxes that abut do not blend at
  a fractional position; curved corners, text and images stay anti-aliased. `overflow-x`/`-y`
  clip per axis; `scroll`/`auto` boxes scroll from the wheel, keys and overlay scrollbars (opt-in: `EngineConfig::show_scrollbars`; overlay bars take no layout space, and `scrollbar-gutter: auto | stable | stable both-edges` reserves the gutter on scroll containers and the root's viewport whether or not the content overflows: 8 px for `scrollbar-width: auto`, 4 px for `thin`, none for `none`, on the physical right edge or both edges with `both-edges`; `overflow: hidden` reserves only for `stable`; no classic gutter scrollbars, vertical writing modes or RTL gutter placement), `hidden` by script only. Tab focus and fragment navigation align the target's `scroll-margin`-grown box to each container's and the viewport's `scroll-padding`-inset region (both also as logical properties). Scroll snapping (`scroll-snap-type`, `scroll-snap-align`, `scroll-snap-stop`) settles wheel, scroll-key, Tab-focus and fragment scrolling on the nearest snap position, with `scroll-padding` and `scroll-margin` applied; programmatic scrolling and scrollbar dragging do not snap. After a layout or style change a container snapped to a target stays on it when the target still exists and aligns, and otherwise snaps immediately to the nearest position (also with `scroll-behavior: smooth`; among aligned boxes the focused element, then the `:target` element, is preferred); `scroll-snap-align` changes animate discretely through transitions (`allow-discrete`) and keyframes. `overscroll-behavior` (`auto | contain | none`, `-x`/`-y`/`-block`/`-inline`) stops a scroll container at its end from chaining wheel and key scrolling to its ancestors and the page with `contain` or `none` (no bounce or glow exists, so both behave alike).
- No standards compliance is claimed. Parser behaviour is checked against a small set of
  html5lib tree-construction tests (vendored from web-platform-tests, plus 48 hand-written cases
  in the same format: 1877 passed, 0 failed, 0 skipped; see the testing document). A vendored
  subset of 1000 WPT CSS reftests is rendered and compared with a pass-count floor (864 pass; a
  measuring tool, see `tests/wpt/README.md`).

## Security

The threat model and the controls in place or planned are described in
[docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md). The engine is not safe for untrusted content
in its current state.

## Documentation

- [docs/ENGINE_ARCHITECTURE.md](docs/ENGINE_ARCHITECTURE.md): crates, data flow, embedding API
- [docs/ENGINE_ROADMAP.md](docs/ENGINE_ROADMAP.md): phases, milestone 1 tasks, statuses
- [docs/ENGINE_TESTING.md](docs/ENGINE_TESTING.md): test types and commands
- [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md): threat model and controls
- [docs/DECISIONS.md](docs/DECISIONS.md): design decisions and their consequences
- [docs/agent/README.md](docs/agent/README.md): the DeepSeek coding agent that works through `docs/agent/BACKLOG.md`
- [docs/COMPETITIVE_ENGINE_PLAN.md](docs/COMPETITIVE_ENGINE_PLAN.md): proposed plan from today to an engine that competes with Chromium

## Relationship to Ferrite

Ferrite (https://github.com/felixarvid2/Ferrite) is a desktop browser written in Rust on
CEF/Chromium. Lodestone is a separate project in a separate repository. It does not depend on
any Ferrite crate and is usable on its own.

Integration of Lodestone into Ferrite is phase 8 of the roadmap. It requires explicit
approval. CEF remains in Ferrite as the fallback engine. See
[docs/ENGINE_ARCHITECTURE.md](docs/ENGINE_ARCHITECTURE.md) for the integration notes.

## Licence

Dual-licensed under MIT OR Apache-2.0. See `LICENSE-MIT` and `LICENSE-APACHE`.
Bundled fonts keep their own licences (DejaVu: Bitstream Vera; Liberation and Noto Sans: SIL Open
Font License 1.1; Open Sans: Apache 2.0); see `crates/lode-text/fonts/README.md`. The locale data of `Intl` is made from Unicode's CLDR
and keeps its license, in `crates/lode-js/src/dom/web/intl/LICENSE-CLDR`. The tables in
`crates/lode-av1` (`tables.rs`, `cdf_tables.rs`, `qmatrix.bin`) come from the AV1 Bitstream &
Decoding Process Specification of the Alliance for Open Media.
The JavaScript engine is MIT-licensed. How it ends exponential searches of regular expressions and
finds names for error messages is adapted from Sanderling (Copyright (c) 2026, Jabberwocky238,
BSD-3-Clause); its `NOTICE` and `LICENSES/` have the texts.
