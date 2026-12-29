# Engine architecture

## Status

Last updated: 2026-12-12

- Crate layout and data flow: **Implemented** (minimal scope, milestone 1)
- The embedding API supports local files, HTML strings, opt-in networking, subresources,
  history, pointer and keyboard input. See the roadmap for phase 6 limitations.
- JavaScript is **partial** (phase 7). The embedder can enable inline and external classic scripts, timers,
  events, navigation, Web Storage, Fetch, core DOM methods and CSSOM reads with
  `EngineConfig::scripting`.
- Ferrite integration: **Planned** (phase 8, requires explicit approval)

## Goals and non-goals

Goal: a small, understandable engine written in this repository, with each stage testable on its
own and output that is deterministic enough for reference-image tests.

Full web compatibility, a sandbox and GPU rendering remain future work.

## Crates

| Crate | Role | Status |
|---|---|---|
| `lode-dom` | Arena DOM. `Document` owns nodes; `NodeId` is a slot index plus a generation. No `Rc`/`RefCell`. Detached nodes stay in the arena until `Document::collect` frees them (slots are reused, with a new generation). | **Implemented** |
| `lode-html` | WHATWG-style tokenizer state machine and a simplified tree builder that writes into `lode-dom`. | **Implemented** (minimal scope) |
| `lode-css` | CSS Syntax 3 tokenizer and parser, selector subset, cascade, inheritance, computed values. Includes the UA stylesheet. | **Implemented** (minimal scope) |
| `lode-text` | Bundled Liberation, DejaVu, Open Sans and Noto Sans faces, font selection, shaping (harfrust), metrics and glyph outlines (skrifa), UAX #14 line-break opportunities (unicode-linebreak), right-to-left shaping. | **Implemented** (minimal scope) |
| `lode-layout` | Box generation (anonymous blocks), CSS 2.1 block layout with margin collapsing, inline text with greedy line breaking, whitespace processing, `text-align`. | **Implemented** (minimal scope) |
| `lode-av1` | AV1 still pictures (intra frames) to YUV planes, no dependencies, written from the specification; hostile input, sizes checked against the caller's limits. | **Implemented** |
| `lode-image` | Bounded image decoding (PNG, JPEG, GIF first frame, WebP with `image` 0.25, no default features, D10; BMP; AVIF with `lode-av1`) to premultiplied RGBA8; size limits checked from the header before allocating. | **Implemented** (phase 6 M3.7 part 1) |
| `lode-js` | Bounded context on JavaScript-lodestone, event loop and DOM bindings (D16, D17, D21). See `docs/design/JS_GATE.md`. | **Partial**, off by default |
| `lode-wasm` | WebAssembly (D32): modules are validated with `wasmparser`, translated to register code on a function's first call and interpreted. No `unsafe`. | **Implemented** without vectors and threads |
| `lode-crypto` | Web Crypto without JavaScript (D35): key pairs and their formats (SPKI, PKCS #8, raw, JWK numbers), signatures, key agreement, AES modes and key wrap. No `unsafe` of its own. | **Implemented** without Ed448, X448 and post-quantum algorithms |
| `lode-paint` | Display list (solid rectangles, borders, text runs), CPU rasterization with tiny-skia to RGBA, PNG encode/decode, image diff for reftests. | **Implemented** (minimal scope) |
| `lode-net` | Network policy without transport (phase 6, M3.1): `Origin`/`Site`, URL policy (schemes per destination, bad ports, mixed content, `file:` and `data:` gating), `FetchRequest`/`FetchResponse`/`Fetcher`, `CancelToken`, `MockFetcher`, bounded body reading, `data:` decoding, the `file:` loader, referrer policy, limits. Plus the redirect driver, MIME sniffing and `HttpFetcher` (feature `http-client`, ureq + rustls). `lodestone` uses its `Fetcher` for async navigation (M3.2); the redirect driver and `HttpFetcher` are not wired in yet. | **Implemented** (M3.1–M3.4) |
| `lodestone` | Public embedding API: `Engine`, `EngineConfig`, `View`, `ViewConfig`, `EmbedderDelegate`, `ViewEvent`, `Frame`. Re-exports `Url`. | **Implemented** (minimal scope) |
| `lode-shell` (in `shell/`) | Test host: render a file to PNG, or show it in a window (winit and softbuffer). | **Implemented** (minimal scope) |

The shell still holds the window code planned for `lode-platform`.

## Pipeline

```
HTML text
  -> lode-html        tokenizer + tree builder
  -> Document          lode-dom arena
  -> lode-css         UA sheet + <style> sheets -> cascade -> StyledDocument
  -> lode-layout      box tree, block and inline layout (uses lode-text for shaping and metrics)
  -> LayoutTree
  -> lode-paint       display list -> CPU rasterization
  -> DisplayList -> Frame (RGBA, optionally PNG)
```

## Dependency graph

- `lode-dom` <- `lode-html`
- `lode-dom` <- `lode-css`
- `lode-dom`, `lode-css`, `lode-html` <- `lode-js` (DOM mutations, selector matching and inert HTML parsing)
- `lode-wasm`, `lode-crypto` (standalone) <- `lode-js`
- `lode-text` (standalone)
- `image`, `lode-av1` <- `lode-image`
- `lode-dom`, `lode-css`, `lode-text`, `lode-image` <- `lode-layout`
- `lode-layout`, `lode-css`, `lode-text`, `lode-image` <- `lode-paint`
- `lode-net` (depends on `url` only; standalone)
- all engine crates <- `lodestone` (`lode-net` supplies the `file:` loader, the `data:` decoder and the URL policy for images; `lode-image` the decoder)
- `lodestone` <- `lode-shell`

Internal types (DOM, style and layout structures) are not part of the public API. The public
API is in `crates/lodestone/src/lib.rs`.

## Embedding API

Principles:

- `Engine` and `View` are `!Send`. They are used on the embedder's thread. `FontContext` is shared
  between views through an `Arc` and is itself thread-safe.
- Threads (M3.2): the embedder thread owns `Engine`, `View`, the delegate, history and the page.
  An `http(s)` document is fetched on a worker of the engine's pool: up to 16 threads
  named `lode-net-0` and so on, each started when a job finds no idle one, fed by a bounded queue
  (64 jobs more than idle threads), plain `std::thread`, no async runtime. At most 6 of them fetch
  a page's files from one host. What the first frame needs (sheets, the scripts that the parser
  waits for, fonts) goes before the other scripts and the requests of scripts, and those before
  images. A worker runs the
  `Fetcher` and the limited body read. What can be done with the body without the page, decoding an
  image, parsing a stylesheet or compiling a script, runs on at most 4 `lode-work-0` threads of
  the process (`net::compute`), fewer than the machine has processors. A worker
  holds clones of `Arc`s (fetcher, cancel token, result sender, waker hub) and never the view.
  Results come back on the view's channel and are committed by `View::pump`, which
  drops results of cancelled navigations. At most one navigation per view is in flight. Pool
  threads exit when the engine and all its views are gone; they are never joined. `file:`,
  `about:blank` and `load_html` stay synchronous inside `pump()`; in `LoadMode::Immediate` an
  `http(s)` load runs inline on the calling thread and blocks until done. The worker's fetch goes
  through the redirect driver of `lode-net` (policy per hop) and sniffs the response; the page is
  committed under the final URL. The delegate is asked on the embedder thread, before the fetch
  (first URL) and after it (final URL, only if redirects changed it).
- The source of a page with scripts is first run through the tokenizer alone (`preload`), and the
  scripts that its tags ask for are fetched at once, under the same URL, policy, referrer and
  limits as later. When subresources are fetched on the pool (`LoadMode::Deferred`) so are its
  modules, module preloads, sheets, first images and `<link rel=preload>` files. The parser finds these fetches under way
  instead of starting each after the script before it has run. Frames are not scanned. This begins
  while the document still arrives (`preload::Ahead`): the page then takes the requests over.
- Events are queued. The embedder drains them with `view.drain_events()`.
- No re-entrant callbacks into the embedder while a view is borrowed.
- The exception is the decision method of `EmbedderDelegate`. It must not call back into the view.

Usage surface (as implemented):

```
Engine::new(EngineConfig { allow_file_urls, max_document_bytes })
  .create_view(ViewConfig { width, height, scale_factor }, Box<dyn EmbedderDelegate>) -> View

View::load_url(&str), View::load_html(html, base_url: Url)
View::go_back(), go_forward(), can_go_back(), can_go_forward(), reload()
View::stop()            // no-op: loads are synchronous
View::resize(ViewConfig)
View::send_input(InputEvent::Wheel { delta_y })
View::render() -> Frame // straight-alpha RGBA8; Frame::to_png()
View::drain_events() -> Vec<ViewEvent>
View::title(), url(), scroll_y(), document_height(), html_source()
```

Defaults: `allow_file_urls` is `false`; `max_document_bytes` is 16 MiB. `AllowAll` is a delegate
that allows every navigation the configuration permits.

Supported URLs: `about:blank`, and `file:` when enabled in the configuration and allowed by the
delegate. The delegate is consulted again on back, forward and reload. Other schemes (`http`,
`https`, `data`, ...) fail with `LoadError::UnsupportedScheme`.

Events for a successful load, in order: `NavigationStarted`, `UrlChanged`, `TitleChanged` (only if
the title changed), `Diagnostics` (only if there were HTML or CSS errors), `FrameInvalidated`,
`LoadFinished`. A failed load emits `LoadFailed { nav, url, error }`. The navigation events carry
the `NavigationId` that `load_url`, `load_html`, `reload`, `go_back` and `go_forward` return.

View lifecycle: a load request queues a navigation. `View::pump(now)` performs the newest queued
navigation (older ones are dropped with `LoadFailed { error: Aborted }`) and then runs one coalesced
rendering update for all document changes made since the last pump (`View::mutate`, the
embedder and test interface for what scripts will do): at most one restyle, relayout and display
list build, and no work at all when nothing changed. `View::render(&mut self)` runs the same
rendering update before it rasterizes, so a frame is never stale. `LoadMode::Immediate` (default)
runs a queued navigation before the request call returns; `LoadMode::Deferred` leaves it to
`pump()`, which is how an embedder with an event loop uses it (with `View::set_waker` to learn
when to pump, and `PumpStatus::wants_frame` to learn when to render). Accessors such as `title()`
and `hit_test()` show the state of the last navigation or update. `View::debug_counters()` counts
restyles, relayouts and display-list builds for tests.

Errors (`LoadError`): `InvalidUrl`, `UnsupportedScheme`, `FileAccessDisabled`, `Denied` (the
delegate refused), `TooLarge`, `Io` (includes `not a regular file` for directories, devices and
FIFOs).

When scripting is enabled, `script_navigation` gives the realm a copy of the active history
position. It applies synchronous History API changes when the document lease ends. The initial
parse and load handlers can already see those changes before the first history commit. The
view runs the latest queued script navigation once per pump through its normal navigation path.
This avoids re-entering the JavaScript VM or recursively loading a page from its script.

With automatic scroll restoration, back and forward restore the last position of each entry (a
re-fetched page after layout; fragment entries without a rebuild). Reload and new navigations
start at the top or at the URL's fragment target. A navigation that only changes the fragment
is same-document: no fetch, no rebuild, `UrlChanged` only (no `NavigationStarted` or
`LoadFinished`). `View::load_error_page` and `View::document_origin` are described in
`crates/lodestone/src/fragment.rs`.

`EmbedderDelegate` has two decision methods: `navigation_request` and `permission_request`
(`Allow` / `Deny` for a `WebRequest` and origin, denied by default, before the page's script sees
a result; the view records the answers in a bounded list). `AllowAll` stays navigation-only, so
headless views deny permissions unless their delegate allows them. Subresource decisions go
through the embedder's `ResourcePolicy`.

This matches how Ferrite handles CEF callbacks: thread-local state on the UI thread and deferred
closures.

## Known design risks

These are open problems. They are not decisions.

- `navigation_request` is synchronous.
- Inline element boxes are flattened. Hit testing finds inline elements through the paint-order hit map (per-line text and background fragments); focus rings (M3.10) would need `InlineFragment`s.
- The display list uses absolute document coordinates with no scroll or clip nodes. The layout tree
  does not: its positions are relative to the content-box origin of the box that holds them
  (`lode-layout/src/coords.rs`, step 5 of the invalidation design); `build_display_list` and the
  other walks accumulate the offsets, and `LayoutTree::into_absolute` gives the whole tree in
  document coordinates.
- `load_html` and error pages get an opaque `View::document_origin()` before parsing.
  Storage and script cookie access check that identity. Images and stylesheets still use
  the base URL as initiator. Subresource `file:` access remains gated by configuration and
  the delegate.
- The tokenizer uses about 12 bytes of memory per input byte.
- `NodeId { index, generation }`: freeing a detached subtree (`Document::collect`, run by the engine at
  the end of a rendering update, keeping what it pins) bumps the slot's generation and puts the slot
  on a free list. `Document::get(id)` is the checked access (`None` for a stale id); `Document::node`
  panics on one and is for pipeline code that took the id from the tree in the same pass. Side tables
  indexed by `NodeId::index()` store the generation (`StyledDocument`) or are keyed by the whole id.
- Dirty tracking restyles incrementally (step 6) but every layout is a full one. A resize of a
  5.4 MB page measured 6.9 s.
- Node data is no longer publicly mutable: `Node.data` is private and all mutation goes through
  `Document` methods (`set_attribute`, `remove_attribute`, `set_text`, ...), which append to a
  bounded mutation log (on after the parse); `lodestone` turns it into dirty bits and runs one
  coalesced rendering update (step 2 of `design/INVALIDATION_AND_NODE_IDS.md`). The restyle is
  incremental where the sheets allow it (`lode_css::restyle`, step 6); the layout is still a full
  relayout (step 7) except for a paint-only change; `NodeId`s are generation-checked (step 4).

## Future integration with Ferrite

Notes for phase 8. These are open questions, not decisions.

- Ferrite's own UI (tab strip, toolbar) is HTML/CSS/JS rendered by CEF. Lodestone would serve
  content tabs only at first.
- Ferrite's ad blocking needs a resource-request hook. The planned resource decision in
  `EmbedderDelegate` (phase 6) is intended to provide it. It does not exist yet.
- Ferrite's AI control uses the Chrome DevTools protocol. Lodestone does not implement it. It
  would need a dedicated automation interface.
- Ferrite windows are CEF Views. Presenting a non-CEF surface inside them is an open integration
  problem.
- CEF stays in Ferrite as the fallback engine.
