# Decisions

## Status

Last updated: 2026-12-06

Decisions are recorded with context, the decision, and its consequences. A decision is only
revised by adding a new entry that supersedes it; old entries are kept.

| ID | Decision | Status |
|---|---|---|
| D1 | Separate repository, no Ferrite dependency | Accepted |
| D2 | Own HTML and CSS parsers | Accepted |
| D3 | Arena DOM with `NodeId` | Accepted |
| D4 | CPU rasterization with tiny-skia first, wgpu later | Accepted |
| D5 | Text stack: skrifa, harfrust, unicode-linebreak, bundled DejaVu | Accepted |
| D6 | Small workspace; net, platform and js crates deferred | Accepted |
| D7 | Licence MIT OR Apache-2.0 | Accepted |
| D8 | cargo-deny bans on browser engine and WebView crates | Accepted |
| D9 | Dependency policy | Accepted |
| D10 | Networking in `lode-net`: ureq 3, rustls with ring, platform verifier | Accepted (supersedes the net part of D6) |
| D11 | JavaScript engine: Boa, behind engine-neutral bindings | Superseded by D21 |
| D12 | Process model: single process first, built for a sandboxed renderer | Accepted |
| D13 | GPU rendering with wgpu, tiny-skia kept as reference | Accepted (extends D4) |
| D14 | Ferrite integration as an opt-in engine, timed by the lead | Accepted |
| D15 | `unicode-bidi` for UAX #9 | Accepted |
| D16 | Scripting wiring: document lease, parse-time scripts, off by default | Accepted |
| D17 | JavaScript bindings: hand-written over Boa's builders, with a small helper layer | Accepted |
| D18 | One script context per frame document | Accepted; same-origin access by D33 |
| D19 | Ferrite gets Lodestone first as a separate alpha download | Accepted (narrows D14 for now) |
| D20 | A patched copy of Boa | Superseded by D21 |
| D21 | Our own JavaScript engine, JavaScript-lodestone | Accepted (supersedes D11 and D20) |
| D22 | `javascript:` links run, other `javascript:` URLs do not | Accepted |
| D23 | A page in the sandbox may leave for another origin on its own | Accepted |
| D24 | Scripts reach other origins of the page's site with cookies | Accepted |
| D25 | Frames of other origins work like pages, with storage that ends with the page | Accepted |
| D26 | Eight frames of other origins at a time, and whole structured clones between them | Accepted |
| D27 | A frame of another origin may go on to a third, in a new process | Accepted |
| D28 | A frame may send the tab elsewhere after the user has used it | Accepted |
| D29 | A sandboxed frame uses the network as a stranger | Accepted |
| D30 | `'strict-dynamic'` passes trust on | Accepted |
| D31 | A blank frame has a document its page can fill | Accepted; the real one by D33 where the frame runs scripts |
| D32 | WebAssembly: our own interpreter, `wasmparser` to validate | Accepted |
| D33 | Documents of one origin in a page share a script engine | Accepted (supersedes D18 and D31 in part) |
| D34 | A page's dates are in the machine's time zone | Accepted |
| D35 | Web Crypto on RustCrypto and dalek | Accepted |
| D36 | Code from the Sanderling browser in the JavaScript engine | Accepted |

## D1: Separate repository, no Ferrite dependency

Date: 2026-12-05

**Context.** Ferrite is a browser on CEF/Chromium. Lodestone is meant to become an
independent engine that can be evaluated on its own.

**Decision.** Lodestone lives in its own repository. No crate in it depends on a Ferrite
crate. Integration into Ferrite is phase 8 and needs explicit approval.

**Consequences.** The engine can be built, tested and used without Ferrite. Integration work will
need an explicit interface, and it cannot be done by sharing internal types.

## D2: Own HTML and CSS parsers

Date: 2026-12-05

**Context.** Existing Rust crates (html5ever, cssparser) are mature. Using them would be faster to
start.

**Decision.** Write the HTML tokenizer, tree builder and CSS parser in this repository. Test the
HTML tree builder against html5lib-format cases.

**Consequences.** Full control over behaviour and bounds, and the project learns how the parsers
work. Cost: time, and the risk of differences from the reference behaviour, which is reduced by
the html5lib-format tests. The parsers are not claimed to be conformant.

## D3: Arena DOM with `NodeId`

Date: 2026-12-05

**Context.** A DOM in Rust usually uses `Rc<RefCell<_>>` or raw pointers, which are awkward to
reason about and to traverse without recursion.

**Decision.** `lode-dom` stores all nodes in one arena. Nodes refer to each other by `NodeId`
indices. There is no `Rc` or `RefCell`. Detached nodes stay in the arena.

**Consequences.** Ownership is simple, side tables (style, layout) are cheap to key by `NodeId`,
and iterative traversal is straightforward. Update (2026-12-06, invalidation design step 4):
`NodeId` is `{ index, generation }`; detached subtrees are freed by `Document::collect` and their
slots reused with a new generation, and side tables store the generation, so a stale id reads as
absent.

## D4: CPU rasterization first, wgpu later

Date: 2026-12-05

**Context.** Reftests need output that is the same from run to run.

**Decision.** Rasterize on the CPU with tiny-skia. Evaluate wgpu in phase 5 and add it later if
it is needed.

**Consequences.** Deterministic output for reference images and no GPU dependency in tests.
Rendering is slower than a GPU path, and the GPU path is not available yet.

## D5: Text stack

Date: 2026-12-05

**Context.** Text output must be deterministic, and the system font setup differs between
machines.

**Decision.** Use skrifa (fontations) for font data, metrics and outlines, harfrust for shaping, and
unicode-linebreak for UAX #14 line breaks. Bundle DejaVu faces (Sans, Sans Bold, Serif, Sans
Mono). Do not discover system fonts yet. (Later: `sans-serif` and `serif` are the bundled Liberation
faces, whose advances are those pages are designed for, and system fonts are opt-in.)
ttf-parser and rustybuzz were replaced (RUSTSEC-2026-0192, RUSTSEC-2026-0206: unmaintained);
skrifa and harfrust share one read-fonts. winit uses `wayland-csd-adwaita-notitle` so that
ab_glyph/ttf-parser stay out of the tree.

**Consequences.** Tests produce the same glyphs on every machine. Pages that name other fonts fall
back to the bundled faces. Open Sans now includes italic and bold italic faces. Other bundled families use synthetic obliques. Characters a face lacks
fall back to the other bundled faces (see ENGINE_ROADMAP, Text). System font discovery is needed later for real use.

## D6: Small workspace

Date: 2026-12-05

**Context.** Every crate adds boundaries and maintenance.

**Decision.** Seven engine crates plus the shell. `lode-net`, `lode-platform` and `lode-js` are
created only when phases 6 and 7 need them.

**Consequences.** Fewer crates to maintain now. Some code may need to move later when those
crates are added. The window code currently lives in the shell, so `lode-platform` may take it over
later.

## D7: Licence MIT OR Apache-2.0

Date: 2026-12-05

**Context.** The licence must be stated for the repository.

**Decision.** Dual-licence under MIT OR Apache-2.0, following the usual Rust convention.

**Rationale.** Dual MIT OR Apache-2.0 is the Rust ecosystem convention. It keeps the engine
embeddable by permissive and Apache-licensed projects. Ferrite itself is MIT, which is compatible.

**Consequences.** `LICENSE-MIT` and `LICENSE-APACHE` are in the repository. The bundled DejaVu
fonts keep their own licence (Bitstream Vera), in `crates/lode-text/fonts/LICENSE-DejaVu.txt`.

## D8: cargo-deny bans on other engines

Date: 2026-12-05

**Context.** The project must show that no browser engine or WebView is used, not just claim it.

**Decision.** `cargo deny` bans crates named cef, wry, webkit2gtk, webview2, tauri, servo,
html5ever, cssparser, selectors and markup5ever. CI runs a `cargo tree` check that fails if a
Chromium, CEF or WebView crate is listed.

**Consequences.** The independence claim can be checked automatically. The ban on html5ever and
cssparser follows from D2. The list may need updating when dependencies change.

## D9: Dependency policy

Date: 2026-12-05

**Context.** Each dependency adds code that must be trusted and maintained.

**Decision.** A new dependency needs: a stated reason, a check of its maintenance status, a
licence from the allowlist, and no framework that takes over core browser behaviour.

**Consequences.** Fewer dependencies and a clearer record of why each one exists. Adding a
dependency takes more review time.

**TextDecoder (2026-12-14).** `lode-js` uses `encoding_rs` 0.8.44 for incremental
decoding, BOM handling across chunks, and fatal errors. The document decoders produce a
complete string with replacement, so they cannot distinguish malformed input from a
literal replacement character. The JS binding checks labels against `lode_html::Encoding`.
The HTML parser and its decoding path stay unchanged. The current crates.io release
requires Rust 1.88. Its licence permits MIT and BSD-3-Clause. The lockfile adds
`core_detect` and `multiversion_no_op` alongside it. Base64 and URL parsing already use
workspace dependencies.

**Constraint validation (2026-12-15).** `regex-lite` 0.1.9 is the current crates.io
release from rust-lang/regex, maintained together with regex and licensed MIT or
Apache-2.0. It has no dependencies. Its linear-time engine supports size and nesting
limits for untrusted form patterns. ECMAScript-only syntax is outside this subset.

**AVIF (2026-12-24).** No dependency: `lode-av1` is our own AV1 still-picture decoder, written
from the specification. rav1d needs `unsafe` code behind a C API, re_rav1d has not been
maintained since 2024, and the other decoders are AGPL.

## D10: Networking in `lode-net`

Date: 2026-12-06

**Context.** Phase 6 needs real network loads. The owner approved networking and asked for the
dependencies that fit the project best. `docs/design/PHASE6_NETWORK_INPUT.md` already fixes the
architecture: a `lode-net` crate with the URL policy, origins and limits, and an embedder-supplied
`Fetcher` trait, with no async runtime.

**Decision.** Versions and licences checked on crates.io on 2026-12-06; all are on the allowlist.
- Transport: `ureq` 3 (MIT OR Apache-2.0, maintained, blocking, no async runtime). It is the
  built-in `Fetcher` behind the `http-client` feature. HTTP/1.1 only for now.
- TLS: `rustls` 0.23 (Apache-2.0 OR ISC OR MIT) with the `ring` provider (Apache-2.0 AND ISC).
  `aws-lc-rs` is rejected because it needs CMake and a C build and brings no benefit here.
- Certificates: `rustls-platform-verifier` (MIT OR Apache-2.0), so the OS trust store and its
  revocation data apply. There is no API to turn verification off.
  Note (M3.4): `cargo deny check licenses` reports `webpki-root-certs` (CDLA-Permissive-2.0), a
  dependency of `rustls-platform-verifier` that is compiled only for `wasm32`; it is not in any
  desktop build. `deny.toml` therefore checks only the desktop targets (`[graph] targets`),
  which keeps the licence allowlist unchanged; a wasm32 build would need this revisited.
- URLs: the `url` crate (WHATWG URL Standard, MIT OR Apache-2.0). URL parsing is security
  critical and well covered by that crate. D2 (own HTML and CSS parsers) is about the rendering
  pipeline, not this.
- Content encodings: gzip and deflate through `flate2` with the pure-Rust `miniz_oxide` backend,
  and brotli through `brotli-decompressor`. Decoded sizes count against the same limits.
- Images: `image` with no default features and only the `png`, `jpeg` (zune-jpeg), `gif` and
  `webp` decoders (all MIT OR Apache-2.0). Header dimensions are checked before allocation.
- Cookies, when phase 7 needs them: `cookie_store` with `psl` for the public suffix list,
  behind an embedder `CookieStore` trait so a browser can keep its own jar. (Update: the built-in
  `HttpFetcher` got a small hand-written in-memory `CookieJar` first, opt-in, with a public suffix
  heuristic instead of `psl`. Later: `psl` 2 (MIT OR Apache-2.0, with `psl-types`) replaced the
  heuristic. It has the list built in as code, 3 s to compile. `cookie_store` is not used.)
- System fonts and web fonts: `fontique` (same Linebender stack as skrifa and harfrust) for
  discovery; WOFF2 decoding is chosen when `@font-face` is built.
  Added (system fonts, opt-in): `fontique` 0.14 (Apache-2.0 OR MIT) with `default-features = false`
  and `std`, `system`, `fontconfig-dlopen`. On Linux the `system` backend uses `yeslogic-fontconfig-sys`
  (MIT); with `dlopen` it needs no pkg-config or fontconfig headers at build time and loads
  `libfontconfig` at run time (without it, only the bundled fonts and named paths work). New crates:
  fontique, parlance, linebender_resource_handle, hashbrown 0.17, memmap2, dlib, libloading and
  yeslogic-fontconfig-sys; `cargo deny check` passes. `fontique` memory-maps font files (its own
  `unsafe`; `lode-text` still forbids it).
- HTTP/2 needs `hyper`/`h2` and an async runtime. It is deferred. The `Fetcher` trait lets a
  second transport be added without changing the engine.

**Consequences.** Phase 6 can start, following the milestones of the phase 6 design. Each crate
lands with the change that needs it, with a check that its licence and maintenance still hold.
HTTP/2-only sites still work over HTTP/1.1, only more slowly.

## D11: JavaScript engine

Date: 2026-12-06

**Context.** The owner asked for the engine that would work best. D8 rules out V8,
SpiderMonkey and JavaScriptCore, the engines of Chromium, Gecko and WebKit. The candidates are
compared in `docs/design/INVALIDATION_AND_NODE_IDS.md` (I4).

**Decision.** Boa (`boa_engine` 0.22, MIT OR Unlicense, pure Rust, active).
- It keeps the memory-safety story of the rest of the workspace, which matters most for a
  component that runs hostile code.
- Its tracing GC fits the planned pins and weak wrapper map.
- QuickJS (through `rquickjs`, MIT) is faster at startup but is C with a history of CVEs, and
  would need an `unsafe` FFI crate. It stays the fallback.
- Nova is MPL-2.0, which is not on the allowlist, and is immature.

An evaluation gate opens phase 7. It covers startup time, a DOM micro-benchmark, memory per
wrapper, and an interrupt or fuel mechanism for runaway scripts. If Boa fails the gate, the
decision is revisited. The DOM side (checked ids, pins, the wrapper map, event listeners) is
engine-neutral, so a switch rewrites only `lode-js`.

**Consequences.** Script execution is slower than in mainstream browsers. Bindings are
generated from Web IDL rather than written by hand. Performance work in Boa can be contributed
upstream.

**Gate result (2026-12-06): pass with caveats.** Evaluated with `boa_engine` 0.22.0 (default
features off) in `crates/lode-js`, which no other crate depends on; pages still run no script.
Startup about 0.1 ms and 106 KiB per context; native wrappers over a Rust arena cost 0.6 to 1.3 x a
plain-JS object model per operation and about 155 bytes each (a plain object: about 355); loop,
recursion and stack limits plus Boa's budgeted async evaluation stop bytecode runaways in
milliseconds. Caveats: Boa has no interrupt hook, so a long native call (huge `sort`, `fill`,
catastrophic regex) is not stopped; it has no heap or string-length cap, so `s += s` aborts the
process on allocation failure; its recursive parser overflows the native stack on hostile nesting
(`lode-js` refuses the common cases lexically). Phase 7 therefore needs a script thread with a big
stack and a sandboxed or address-space-limited process (D12), and upstream limits or a QuickJS
re-check. `deny.toml` and the independence check pass unchanged (67 new crates). Numbers, method
and the list of what phase 7 needs: `docs/design/JS_GATE.md`. The decision above is unchanged.

## D12: Process model

Date: 2026-12-06

**Context.** The owner left the process model to the lead. Real web content is hostile, and
process isolation is the main defence once JavaScript runs.

**Decision.** Build in one process first, but design every boundary for a sandboxed renderer:
- The renderer never opens sockets or files itself. All loads go through the embedder's
  `Fetcher` and `ResourcePolicy` (D10), so the network can live in another process.
- The public API stays message-shaped: commands in, events out, and no borrowed DOM handles
  across it. A `View` can then move into a child process behind a small IPC layer without
  changing embedders.
- Phase F adds a renderer process per site with OS sandboxing (seccomp and Landlock on Linux,
  AppContainer on Windows, Seatbelt on macOS) and a network process.
- JavaScript is not enabled for untrusted sites in a shipped browser (Ferrite, D14) until the
  sandboxed renderer exists.

**Consequences.** There is no IPC cost while the engine matures, and the security boundary is
designed in rather than retrofitted.

## D13: GPU rendering with wgpu

Date: 2026-12-06

**Context.** D4 deferred GPU work. The owner approved wgpu.

**Decision.** Add a wgpu backend (`wgpu` 31, MIT OR Apache-2.0) in phase E. It covers
compositing, layers, tiling, scrolling and animation without repainting, and replays the same
display list. tiny-skia stays as the CPU fallback and as the reference for reftests.

**Consequences.** A large dependency and GPU-specific bugs. Reftests compare both backends
within a tolerance.

**Update 2026-12-20.** Step 1 is `lode-gpu` (see
[design/GPU_COMPOSITOR.md](design/GPU_COMPOSITOR.md)): tiny-skia still paints, in tiles, and wgpu
composites them. It asks for the low-power adapter by default and uses the WebGL 2 limits, so
integrated GPUs and GL drivers work. CI has no GPU and runs its tests on Mesa's lavapipe.
`lodestone` itself does not depend on wgpu; it hands out its display list
(`View::paint_snapshot`).

## D14: Ferrite integration

Date: 2026-12-06

**Context.** The owner allowed Ferrite integration when the lead judges the engine ready.

**Decision.** The integration starts once these hold:
- milestone M3 is reached: static pages load over the network, images and stylesheets work,
  and links, forms, focus and scrolling are interactive;
- the security review of phase 6 is done.

Lodestone then enters Ferrite as an opt-in, experimental engine behind a setting. CEF stays the
default and is never removed. JavaScript in Ferrite waits for the sandboxed renderer (D12).

**Consequences.** Ferrite users can try Lodestone early on static sites without risk to the
default browser.

## D15: unicode-bidi for UAX #9

Date: 2026-12-06

**Context.** Right-to-left text needs the Unicode Bidirectional Algorithm (UAX #9): explicit
embeddings and isolates, weak and neutral type resolution, bracket pairing and the Unicode class
tables.

**Decision.** Use the `unicode-bidi` crate (0.3, `MIT OR Apache-2.0`, no required dependencies, with only
its `std` and `hardcoded-data` features). Lodestone builds the
crate's input (CSS `unicode-bidi` / `direction` become explicit formatting characters, CSS Writing
Modes 3 §2.4) and does the visual reordering of runs (L2) itself. Reimplementing the class tables
and the W, N and I rules was not worth the risk of subtle errors.

**Consequences.** One small, widely used dependency (also in `lode-css` for the first strong
character of `dir=auto`). The algorithm's embedding depth cap (125) comes with it.

## D16: Scripting wiring

Date: 2026-12-08

**Context.** `lode-js` (D11) has a bounded Boa context, an event loop and DOM wrappers, but
nothing used them. A wrapper holds the document as `Rc<RefCell<Document>>`, while a `lodestone`
page owns its `Document` by value and the whole pipeline (styles, layout, the mutation log, hit
testing, `DomEditor`) borrows it directly.

**Decision.**

- **Opt-in.** `EngineConfig::scripting` (default `false`). Off: no context exists, `<noscript>`
  is parsed as markup, nothing about a page changes. On: documents are parsed with
  `ParserOptions { scripting: true }` and inline scripts run.
- **Document lease, not shared ownership.** `Page` keeps its `Document` by value. A page with
  scripts owns a script host (`lodestone::script`) with an `EventLoop` whose context has a
  `Rc<RefCell<Document>>` attached that holds an **empty** document between runs. A run swaps the
  real document into the cell (`std::mem::swap`, O(1)) through a guard whose `Drop` swaps it back,
  so a panic or an early return cannot lose the page's tree. A wrapper used outside a run sees
  the empty document and throws (stale node); it can never touch freed or foreign data. The
  wrapper sweep that releases pins runs inside the lease (the loop sweeps after each task, and the
  host collects once when the parse ends). The alternative, `Page.document: Rc<RefCell<Document>>`,
  would put a `RefCell` borrow on every access of the pipeline and make a held borrow a panic
  instead of a thrown error.
- **Scripts run during parsing.** `lode-html` gets `parse_document_with_script_hook`: the tree
  builder calls the hook right after it popped a parser-inserted HTML `script` element at its end
  tag in the "text" insertion mode (not at the end of the file, not for SVG `script`, not in
  `template` contents, not for fragments or XHTML). The hook gets `&mut Document`, so a script
  sees exactly the tree up to its end tag and can change it; the builder pins every node it
  holds for the call, so a script that detaches or moves open elements, the form or head pointer
  (or frees detached nodes) cannot make it panic, and it keeps inserting into detached nodes as
  the spec says. The script runs through `EventLoop::run_script_now`, not the task queue: a
  parser-inserted script runs at a point the HTML Standard fixes, and no due timer may run
  before or after it.
- **What runs.** Classic scripts run inline or, on HTTP(S) pages with a fetcher, from `src`.
  The parser waits for blocking scripts. Deferred scripts run before `DOMContentLoaded` and
  async scripts hold `load`. The host checks CSP, SRI and CORS as described in
  [the security model](SECURITY_MODEL.md). `nomodule` scripts run. Modules, data blocks,
  iframe documents and XHTML documents stay inert.
- **Errors and runaways.** `console` (`log`, `info`, `warn`, `error`, `debug`; `String()`
  conversion, no format specifiers) becomes `ViewEvent::Console`, an uncaught exception or syntax
  error `ViewEvent::ScriptError`, and the next script runs. A script that hits the loop-iteration
  limit, the wall-clock deadline or a microtask cap ends scripting for the page; the page still
  renders. Caps are in `SECURITY_MODEL.md`.
- **Stack.** Boa recurses on the native stack: an embedder that enables scripting runs the view on
  a thread with 64 MiB or more (the tests use 256 MiB; `lode-shell --enable-javascript` does too,
  headless only).
- **Off by default until phase F** (the sandboxed renderer, D12): in-process Boa is not a security
  boundary (JS_GATE.md); it can abort the process by allocation failure or stack overflow.

**Consequences.** The page's tree is mutated while parsing, before the mutation log exists, so
the first render needs no special case. Timers now fire: `View::pump` gives the page's loop a
clock (the `now` of its first pump is time zero) and runs due timers, microtasks and one
`requestAnimationFrame` frame before the rendering update, within a per-pump budget (about 16 ms,
100 tasks); `next_wakeup` reports the next timer and frame, navigation drops the loop, `View::stop`
does not stop timers (see `crates/lodestone/src/script_loop.rs`, `docs/design/JS_GATE.md`).
Later DOM bindings only need the `Rc<RefCell<Document>>` they already use. A frame document's
scripting needs its own security review and is not part of this decision.
## D17: JavaScript bindings

Date: 2026-12-08

**Context.** D11 chose Boa and "engine-neutral bindings" without saying how the bindings are
written. The wrapper layer (identity map, pins, stale wrappers) exists in `lode-js`; the core DOM
interfaces now have to sit on it (`Node`, `Element`, `Document`, collections, tree mutation,
`DOMException`), and many more follow (events, forms, style, `fetch`).

**Decision.** Bindings are **hand-written Rust over Boa's `ConstructorBuilder` and native
functions, with a small helper layer** (`lode-js/src/dom.rs`: `method`, `getter`, `accessor`,
`this_wrapper` and its variants, `arg_node`, `arg_string_required`, `read`, `wrap`, the
`Shared::exc` error constructor). One module per interface family
(`dom/node.rs`, `tree.rs`, `lookup.rs`, `collections.rs`, `errors.rs`), one `*_members` function
per interface that adds its properties, and `dom/interfaces.rs` that defines the interfaces and
their prototype chain. Bindings are **not generated from Web IDL**. How to add one:
`docs/design/JS_BINDINGS.md`.

Rules the layer enforces: wrappers hold a `NodeId`, never tree data; every read and write goes
through `lode_dom::Document` (so the mutation log sees script's changes); the document is borrowed
inside one native call and never across a call back into script; DOM errors are `DOMException`s
with the standard names; every cap is a named constant with a test and an entry in
`docs/SECURITY_MODEL.md`.

**Alternatives.** A Web IDL code generator (as browsers do): the right tool once there are
thousands of members, but it needs an IDL parser, a type-conversion generator and a build step,
and today there are a few dozen members. Boa's `#[boa_class]` attribute macro: it generates the
constructor and member glue per Rust struct, but our wrappers are one native type
(`NodeWrapper`) shared by a whole prototype chain, created on demand by the identity map with the
prototype chosen by node kind, and their constructors always throw; the macro fits that poorly and
ties the exposed layout to Boa's API at 0.22.

**Revisit** when the bindings pass a few hundred members, or when a second interface family needs
the same conversions as the first and the helpers start to repeat (nullable and union types,
dictionaries, overloads, `[LegacyNullToEmptyString]`). The helpers were shaped so that a generator
could emit calls to them.

**Consequences.** Each new member is a few lines of Rust and a test, with no tool to learn. The
costs are conversions and error messages written by hand (the guide lists the patterns), no check
that a binding matches the IDL, and the indexed access of collections going through a `Proxy`
because Boa offers no exotic-object hook to a crate that forbids `unsafe`.

## D18: One script context per frame document

Date: 2026-12-13

**Context.** `<iframe>` documents rendered but never ran scripts. Running them needs a decision on
how a frame's script relates to the page's: HTML puts same-origin frames in one agent, where one
document's script can reach another's objects synchronously, and cross-origin frames behind
`WindowProxy` and `Location` objects that expose only a few members.

**Decision.** Every frame document that runs scripts gets **its own `ScriptHost`**: its own Boa
context, event loop, module map and loaders, created for the frame's own origin. **No
JavaScript object or value ever crosses two contexts.** `parent`, `top`, `contentWindow` and
`event.source` are stubs made in the caller's own realm that carry only a window id (one per frame,
whatever document it shows), with
message data copied as plain data and delivered as a queued task after an origin check against
the host's origin values. Synchronous same-origin access (`contentDocument`,
`parent.document`) is not offered. `javascript:` URLs stay blocked as an iframe `src` and
through `location` (it throws `SecurityError`); a link to one runs when clicked (D22). Frame
scripts run from `View::pump`, never inside another script.

**Alternatives.** Several realms in one Boa context (`Context::create_realm`): it would allow
same-origin access, but the DOM host is attached per context, so every binding would have to
find its document through the realm; a mistake there would let one document's script write
another's tree. Sharing one context between same-origin frames: same problem, and a runaway in
one frame would stop the others.

**Revisit** when real pages need synchronous same-origin frame access (frameworks that write
into a same-origin iframe), or when the engine moves to process isolation (D12).

**Consequences.** A frame cannot reach the page and the page cannot reach a frame, whatever the
origins; pages that rely on same-origin access see `undefined`. Each frame context costs a Boa
context (16 at most per page). A frame script sees the whole frame document when it runs, not
the part parsed before it.

## D19: Ferrite Lodestone alpha

Date: 2026-12-13

**Context.** D14 planned Lodestone as an opt-in engine inside Ferrite, behind a setting. On
2026-12-13 the owner asked for Lodestone to ship as a separate alpha release instead.

**Decision.** Ferrite builds and publishes "Ferrite Lodestone alpha" as a download of its own
(Ferrite's `lodestone-alpha/` and `.github/workflows/lodestone-alpha.yml`): Lodestone's
`lode-shell` at a pinned commit of `main`, with a one-page launcher (network on, cookies in
memory, no JavaScript), released as the prerelease `lodestone-alpha-v<version>`. Ferrite's own
code, packages and updates do not change, and CEF stays Ferrite's engine. JavaScript stays off
(D12): `lode-shell` cannot run scripts in a window.

**Alternatives.** The opt-in engine of D14: it needs Lodestone inside Ferrite's build (edition
2024 and Rust 1.97 against Ferrite's toolchain and lockfile) and a Ferrite UI for a second
engine, and it would run unsandboxed pages inside the browser people use every day.

**Revisit** when the engine has a renderer sandbox (D12) or the owner wants the setting of D14.

**Update, 2026-12-25.** The sandboxed renderer of D12 exists, so 0.1.0-alpha.2 runs JavaScript in it by
default and has an address bar, tabs and a profile of its own. It stays a separate download: the
owner decided on 2026-12-21 that the setting of D14 is not part of M6.

**Consequences.** People can try the engine without touching Ferrite. The release notes must
say what it is: a test host with no sandbox and no JavaScript, one process, HTTP/1.1, no
address bar. A new Lodestone in the alpha is a change of the pinned commit in Ferrite.

## D20: A patched copy of Boa

Date: 2026-12-21

**Context.** On the live sites two thirds of the CPU time is Boa's, more of it parsing than
running ([JS_ENGINE_COMPARISON.md](design/JS_ENGINE_COMPARISON.md)). The owner looked at the
alternatives and chose to stay with Boa. The largest costs are a few quadratic algorithms inside
Boa (scope lookups, cloned syntax trees, sticky regular expressions) that `lode-js` cannot reach
from outside. The gate already named "upstream or local patches" as the next step
([JS_GATE.md](design/JS_GATE.md)).

**Decision.** `third_party/boa` holds `boa_ast`, `boa_engine` and `boa_parser` 0.22.0 as
published, plus small patches, used through `[patch.crates-io]`. Every patch is marked in the
source, listed in [its README](../third_party/boa/README.md) with the reason, and tested in
`crates/lode-js/tests/boa_patches.rs`; test262 in CI covers the rest. The copy is third-party
code: it is outside the workspace, its formatting and lints, and its own `unsafe` is upstream's.
Patches add none.

**Alternatives.** Wait for upstream: the fixes should go there, but M6 cannot wait for a
release. A Git fork: `deny.toml` forbids Git sources, and a second repository hides the changes
from review. Replacing the built-ins from `lode-js`, as `sort.rs` did: not possible for the
parser.

**Revisit** when a Boa release has the patches (drop them, and the copy when none is left), or
at the JS-2 gate.

**Consequences.** The repository grows by 9 MB of source. A Boa update means copying the
packages again and reapplying what is left. Security fixes in Boa have to be taken in by hand,
and `cargo deny` does not match advisories against path crates: whoever updates dependencies
checks these three.

## D21: Our own JavaScript engine

Date: 2026-12-22

**Context.** Boa costs more than half of the CPU time on the live sites (D20), and its patches only
remove the worst cases. [JavaScript-lodestone](https://github.com/felixarvid2/JavaScript-lodestone)
is a fork of quickjs-oxide, MIT-licensed and written in safe Rust without code from any browser
engine, so D8 holds. The owner decided to switch.

**Decision.** `lode-js` runs on that engine through its `lodestone/boa`, crates with the names and
the API of `boa_engine` and `boa_gc`, used through `[patch.crates-io]`. The bindings keep their
code. The engine is a Git submodule in `third_party/javascript-lodestone`, pinned to a commit:
`deny.toml` forbids Git sources, and the engine is developed and reviewed in its own repository. An
update is a new pin, checked by this repository's CI.

**Measured** here on the day of the switch, both engines against the same sites:

| | Boa with patches | JavaScript-lodestone |
|---|---:|---:|
| Test262, passes of 103,968 | 83,911 | 86,868 |
| Test262, crashes of the host | 27 | 0 |
| 50 live sites, CPU time of a run | 190 s | 123 s |
| 50 live sites, loads that finish with a nonblank view | 40 | 42 |

The archived 100 pages, their interactions and the test suites pass as before. Scripts that Boa
could not stop now end at the deadline: long native calls, catastrophic regular expressions and
allocation loops; `s += s` throws a `RangeError` instead of aborting the process.

**Teardown.** When a context is dropped, the engine lets go of the data of every host object, so
rings among them go too. It cannot see a wrapper that no script ever got; `Shared::close` in
lode-js undoes the rings of those.

**Alternatives.** Stay with Boa: slower everywhere, and its patches are ours to carry. An engine
from scratch: months for the same result. LibJS: code from another browser engine, which the README
rules out.

**Consequences.** We own an engine of about 130,000 lines, and take upstream's fixes one by one. A
clone needs `git submodule update --init`, and so does Ferrite's build when its pin moves past this
change. The engine's own gate for the switch has parts left (two
Octane figures under four times Boa's, the engine's own share of the time on live sites). The unused
copy in `third_party/boa` goes two weeks after the switch, on 2027-01-05, so that a return is one
change of `Cargo.toml` and a revert of the port.

## D22: `javascript:` links run, other `javascript:` URLs do not

Date: 2026-12-24

**Context.** All `javascript:` URLs were refused. Shops and older sites use them as buttons:
`<a href="javascript:addToCart(1)">` is Steam's cart. The owner decided that such links may run.

**Decision.** A click that activates such a link (by the user's pointer or keyboard, or by
`link.click()`) runs its script in the document that holds the link, in that document's own context,
at the next turn, if nothing canceled the click. It is held to what an inline script there is held to:
scripts on, the frame's `sandbox`, a policy that allows inline scripts (a nonce or a hash allows no
URL), no required Trusted Types, and the document's limits on scripts. Its value is not used: a string
does not replace the document.

It runs nowhere else. A link with a `target` other than `_self`, a Ctrl, Meta or middle click and a
`download` link do nothing, so no script passes from one document to another. `location`, an iframe's
`src`, a form's `action`, a redirect, a refresh, `window.open()` and the address bar still refuse the
scheme.

**Alternatives.** The whole standard, with navigation of other same-origin windows: more ways for a
URL that a page takes from its user to become a script, for uses not seen on the sites of the corpus.

**Consequences.** A page that puts an unchecked URL in a link can be made to run a script, as in
other browsers. `script-src` without `'unsafe-inline'` stops that.

## D23: A page in the sandbox may leave for another origin on its own

Date: 2026-12-24

**Context.** In the sandbox a tab went to another origin only by a clicked link or a redirect. Sites use
the other ways every day: a search box or a login that posts to another host, a script that sets
`location` after a choice, `link.click()`. They did nothing. The refusal protected little, because any
page could do the same by a redirect on its own server. The owner left such decisions to the agent.

**Decision.** A script, a refresh and a form may take the tab to another origin, with GET and with a
form's POST. The parent process opens the address in new processes, under the rules that redirects
have. Frames of another origin still stay in their origin.

**Alternatives.** Only after a click: scripts often go on after an answer from their server, when the click
is long past, and the redirect remains open anyway.

**Consequences.** A page can take the user away without a click, as in every browser; the address bar
shows where, and the way back stays. A hostile page can post a form to any public site. That
request has no `SameSite=Lax` or `Strict` cookies of the other site and names its origin, which is
what servers check. It cannot reach the local network.

## D24: Scripts reach other origins of the page's site with cookies

Date: 2026-12-24

**Context.** A site is often several hosts: the page is at `www`, the cart and the account at `api`. Its
script asks there with `credentials: 'include'`. The sandbox sent no cookies, so the user was a
stranger there however often they logged in.

**Decision.** Such a request, and a WebSocket, has the cookies when the target is of the page's site
(scheme and registrable domain by the public suffix list). It goes through a service process of its own,
which gives the renderer an answer only if the server allows the page's origin by name, with
credentials (CORS). Processes stay divided by origin.

**Alternatives.** Cookies for every request to the site, as browsers do: images and scripts carry no
such leave, so a compromised renderer could read what they return. Cookies for all sites
(third-party cookies): no.

**Consequences.** Logins that live on a host beside the page work. A server that names an origin of its
own site trusts that origin with the user's data, as in every browser.

## D25: Frames of other origins work like pages, with storage that ends with the page

Date: 2026-12-24

**Context.** A payment form, a login, a chat or a map is a frame of another origin. In the sandbox such a
frame could only GET, opened no WebSocket and had no `localStorage`; reading the name was an error that
ended its script. No frame had cookies, not even that of `login.shop.example` in `www.shop.example`.

**Decision.** (1) The frame's scripts and forms may use every method and WebSockets, under the rules of a
page. (2) It has storage and IndexedDB of its own, in memory, for as long as the page is open.
(3) It has cookies when the page and all frames between are of its site and none is sandboxed.

**Alternatives.** Storage by the pair of page and frame that stays, as other browsers keep it: useful once
storage is kept on disk, and nothing here prevents it. The frame's normal storage: it would let a
site follow a reader over all pages that embed it.

**Consequences.** What the methods reach is what the frame's own server can do itself: no cookies go along
from another site, a third server is asked first, and the local network stays closed. A
site that is embedded in another of its own hosts knows its user, as in every browser.

## D26: Eight frames of other origins at a time, and whole structured clones between them

Date: 2026-12-24

**Context.** A page in the sandbox showed four frames of other origins; a fifth was empty. Between
processes a message was plain JSON of at most 4096 bytes, and others vanished without an error. A
payment form, a map or a login widget sends `undefined`, dates, buffers and longer texts.

**Decision.** Eight frames at a time and 48 starts per page. A message is any structured clone, up to
1 MiB (at first without ports and Blobs; a Blob crosses as its bytes and type). What does not fit in one exchange goes with the next.

**Alternatives.** A frame per origin without a limit: each is a process with its services, and a page
could take the machine's memory. A binary format for the clones: faster for large buffers, but one
more parser that reads what a compromised renderer wrote.

**Consequences.** A page may hold up to eight renderers beside its own. The reader of a message checks
every index and field, so a compromised frame can send only what a script there could have sent. Ports
(`MessageChannel`) to a frame of another origin remain a gap.

## D27: A frame of another origin may go on to a third, in a new process

Date: 2026-12-24

**Context.** In the sandbox a frame of another origin was held to its first origin, and to its first
address when the page around it had any CSP. A card payment that the buyer's bank must confirm, and
a login that goes by way of another host, stopped there with an empty frame.

**Decision.** The frame may go on by redirect, link, script, refresh and form. Each origin gets a
renderer and services of its own, and the old ones end first. The parent process decides and writes
who led there. The owner's renderer is asked whether its CSP allows the new origin, and labels messages
with it from then on. Within its origin a frame goes where it likes, whatever CSP the owner has.

**Alternatives.** Telling the owner the whole address, to compare the paths of its `frame-src` too: the
address can hold a secret of the bank or the shop. A redirect of an allowed server already escapes
those paths in CSP, so only the origin is compared. Keeping the old renderer and unlocking its
origin: a page of one origin could then read what is left of another.

**Consequences.** A payment can go from the shop's frame to a bank and back to the shop. `frame-src` with
a path holds for the address the owner gives, not for where the frame goes later within that origin.
A page back at the owner's origin is still in another process, so the two reach each other by messages only.
The owner may also send its frame there with a form, a link or a script, as a shop opens the bank's
question about a card, and by a redirect of its own server.

## D28: A frame may send the tab elsewhere after the user has used it

Date: 2026-12-24

**Context.** A payment or login in a frame ends with the whole tab at the shop's receipt, by a link or
form with the target `_top` or by `top.location`. In the sandbox a frame in its own process could not
do that at all, and `top.location` and `parent.location` did nothing in any mode.

**Decision.** A frame without a sandbox may do it from the origin of the page in the tab, or once the
user has gone into it with a press or Tab and pressed or typed there. In a sandbox its flags decide.
In the process sandbox the parent process decides, from the input that it sent itself.

**Alternatives.** Only within five seconds of a click: the bank's page often waits longer for its
server. Always, as the standard has it for a frame without a sandbox: an advertisement could then take
the reader away unasked, which other browsers stop too.

**Consequences.** A frame that the user has clicked in can take the tab to any address that a link in
it could. The address bar shows where. A key that lands in a frame because a script in it took the
focus does not count.

## D29: A sandboxed frame uses the network as a stranger

Date: 2026-12-25

**Context.** The scripts of a frame with `sandbox` but without `allow-same-origin` had no network at
all. Widgets, players and advertisements that a page keeps apart this way stayed empty.

**Decision.** Such a frame of a page from the web loads scripts and modules and uses `fetch()` and XHR.
Its origin is `null` to every server, the one it came from included. In the process sandbox all its
subresources go through the service for other origins, which has no cookies, never through the one that
speaks for the page.

**Alternatives.** The page's own service with a mark on each request: a mistake there would give the
frame the user's cookies, and the sandbox is there to prevent just that. Text that the embedder loads
with `load_html` stays without a network, and so do opaque frames in it.

**Consequences.** What the frame may read is what a server gives to anyone (`*` or `null`). In the
process sandbox its images and style sheets come without cookies too, also those with `SameSite=None`.
Because that service checks addresses, a sandboxed frame of a site that a public name gives a local
address loads nothing there. WebSockets, workers and `blob:` scripts stay refused in such a frame.

## D30: `'strict-dynamic'` passes trust on

Date: 2026-12-25

**Context.** A policy with `'strict-dynamic'` turned its sources by URL off and gave nothing in their
place. Pages with such a policy load a first script by nonce and the rest from it. On bing.com the search
field had no suggestions and Enter put a line break in it, because the scripts for it were refused.

**Decision.** As in CSP 3 and other browsers: a script, module or worker that a running script asks for is
allowed under such a policy without a nonce or digest of its own. What the parser finds still needs one, the
markup of `document.write` included. Handler attributes and `javascript:` links get no trust this way.
Every policy of the page has to allow the script, so another without the keyword still decides for itself.

**Alternatives.** To keep the refusal: stricter than what the page's author asked for, and it breaks the
pages that follow the usual advice for a strict policy.

**Consequences.** Under such a policy, a page's own script that inserts a script from data an attacker
controls runs it, as in other browsers. Trusted Types is there for that. An `import()` in a classic script
still has no nonce of that script, so a policy with nonces alone refuses it, where Chromium allows it.

## D31: A blank frame has a document its page can fill

Date: 2026-12-25

**Context.** Pages make an `iframe` without an address and fill it from outside, in the same task: airbnb.se
measures the font size in one and stayed on its placeholders, since `contentWindow.document` was `undefined`.
D18 gives every frame document a context of its own, so none can reach into another.

**Decision.** `contentDocument` and `contentWindow.document` give a document for a frame that has loaded
nothing (no `srcdoc`, no address or `about:blank`, no `sandbox` without `allow-same-origin`). It is an inert
document in the page's own context, like that of a `DOMParser`: no scripts, no layout, every box zero. What the
page makes of it crosses to the frame as markup, which the frame loads as it does a `srcdoc`: under the page's
policy and origin, with scripts in the frame's own context. D18 stands: no object crosses two contexts.

**Alternatives.** Synchronous access between contexts of one origin: all of D18 again, for the sake of
frames that hold nothing. Answering `null`: what broke the pages.

**Consequences.** Two copies: what the frame's own scripts do is not seen in the page's document, and listeners
the page puts on its nodes do not hear the user. Something changed beside scripts that have run is not shown
until the document is opened again, so that nothing runs twice. A frame loads at most 64 such documents, and a
page keeps 64.

## D32: WebAssembly in our own interpreter

Date: 2026-12-24

**Context.** Sites such as duolingo.com do not start without `WebAssembly`. The owner asked for it.
D9 allows an existing WebAssembly compiler, but a compiler needs `unsafe` and executable memory,
which the sandbox's rules do not give a renderer today.

**Decision.** `lode-wasm` is an interpreter in safe Rust. The crate `wasmparser` decodes and
validates modules: it is the Bytecode Alliance's, is Apache-2.0 WITH LLVM-exception, MIT or
Apache-2.0, has no `unsafe` with the features used here, and is the one that most engines in Rust
trust with hostile modules. Each function is translated on its first call to code on registers. The
JavaScript interface is in `lode-js` (`src/dom/web/wasm`).

**What it has.** WebAssembly 2.0 without vectors, and extended constant expressions. A module that
needs vectors, threads, exceptions, tail calls, garbage collection, several memories or 64-bit
memories does not validate, which is how pages find out and fall back.

**Measured.** The specification's tests for that set pass (27,000 assertions), but for two that
version 3.0 changed. 24,512 generated modules gave the same results, traps, memories and globals as
the interpreter `wasmi`, at about its speed: `fib(32)` 112 ms and 121 ms, a sieve 20 ms and 26 ms. A
call from script takes 0.2 µs. A compiler would be several times faster.

**Alternatives.** `wasmi`: `unsafe` inside, a store of its own for the memory that script and module
share, and no faster. `wasmtime` with Cranelift: fast, but it is the executable memory that the
decision about a compiled tier for script has to settle first. A validator of our own: more code for
hostile input, for nothing a page would notice.

**Consequences.** Memories are ordinary buffers of the script engine while script runs, and the
interpreter's while a module does: their bytes move between the two without a copy. Nothing a store
holds is freed before the document ends, but for the values of `externref`s.

## D33: Documents of one origin share an engine

Date: 2026-12-24

**Context.** D18 gave every frame document an engine of its own, so no script could reach the
objects of another document, also where HTML allows it. Pages rely on that access: libraries that
write into a frame of their own, take clean built-ins from one, or let a frame call its page. The
owner asked for it.

**Decision.** The documents of a page that have the same *origin value* are contexts (realms) of one
engine, an `Agent`. Their objects are each other's: `contentDocument`, `contentWindow.f()`,
`parent.document` and `frameElement` work, with one identity for each object. Every other document
keeps an engine of its own, and an engine refuses the objects of another. So the boundary between
origins is still that no object exists that crosses it, not a check at each access.

- The host decides who joins, by comparing the `Origin` it computed, never a URL. A document with
  an opaque origin (sandboxed, `data:`) shares with nobody, not even a `srcdoc` frame of its own.
- What script holds of a frame's window is a *name* (HTML's `WindowProxy`). It looks up at each access
  what the window shows now: a document of the agent, or else the stub of D18. A frame that
  goes to another origin is out of reach at once, through references taken before too.
- For a run in one of the documents, the host lends each its own tree and its own frame's layout. A
  `NodeId` never leaves a wrapper without the document it belongs to.

**Alternatives.** A membrane between two engines: calls back into the caller cannot work without
`unsafe`, and every trap would be attack surface. Wrappers of the page's engine over the frame's
tree: no globals or built-ins of the frame, and two wrappers for a node.

**Consequences.** Documents of one origin in a page have to stay in one process. A document that does
not run scripts (`sandbox=allow-same-origin`) has no context: a blank one has the inert document of D31,
and the `contentDocument` of any other is `null`.
A frame's function that the page calls runs on the page's time limit, and the other way round.
`document.domain` stays without effect. A frame without a source has its empty document from the
moment a script asks for it, so its context can be made inside a call (`frames::early`); a frame that
loads something has none until that is there. `document.write()` writes the document of a frame.
The parser of a frame stops at its scripts, as the page's does, so a frame script no longer sees the
whole frame document as D18 says.

## D34: A page's dates are in the machine's time zone

Date: 2026-12-25

**Context.** `Intl` used UTC unless a page named a zone, so that a page would not learn the machine's.
But `Date` follows the machine (`getHours()`, `getTimezoneOffset()`), so a page learned the offset
anyway, while the dates it wrote with `toLocaleString()` were an hour or two wrong in Sweden.

**Decision.** `Intl` and `document.lastModified` use the machine's zone, as other browsers do. The owner
chose it. The name comes from `TZ`, `/etc/localtime` or `/etc/timezone`, and counts only if it has the
offset that `Date` has. The offsets are those of `Date`, so that the two never disagree.

**Consequences.** A page can read the name of the zone (`Europe/Stockholm`), which says more than the
offset. The language stays `en-US` whatever the machine's is. On Windows the engine does not read the
system's zone, so dates there are in UTC unless `TZ` is set.

## D35: Web Crypto on RustCrypto and dalek

Date: 2026-12-26

**Context.** `crypto.subtle` had digests, HMAC, AES-GCM, HKDF and PBKDF2, all from `ring`. Sites use the
rest for sign-in, passkeys, end-to-end encryption and tokens: ECDSA, ECDH, Ed25519, X25519, RSA, the
other AES modes and wrapped keys. `ring` cannot give them. It has no P-521, no AES-CBC and no RSA
encryption, does not export private keys, and agrees only on keys that it made itself and used once.

**Decision.** `lode-crypto` has the algorithms and the key formats, without JavaScript, on the crates
`p256`, `p384`, `p521`, `rsa`, `aes`, `cbc`, `aes-kw` and `ghash` of RustCrypto and `ed25519-dalek` and
`x25519-dalek`. `ring` stays for digests, HMAC, HKDF, PBKDF2 and AES-GCM with the usual parameters.

**Checked, 2026-12-26.** All have releases of 2026, are among the most used crates of Rust, and are MIT,
Apache-2.0 or BSD-3-Clause. Their private key operations are written to take the same time whatever
the key. Advisories: RUSTSEC-2023-0071 (`rsa`, the Marvin attack) is fixed in 0.10.0, RUSTSEC-2026-0662
(`p521`) in 0.14.1, RUSTSEC-2026-0620 (`curve25519-dalek`) in 5.1.0 and RUSTSEC-2026-0387
(`crypto-bigint`) in 0.7.6; the manifests and the lock file have those versions or later. None is ignored.

**Alternatives.** `aws-lc-rs` has nearly everything, but it is a large library in C with a build of its
own, where a mistake is a memory error. Writing the arithmetic ourselves: the same work without the
years of review.

**Consequences.** Some 50 small crates more in the tree. Operations run on the thread of the script, so
a page that makes an RSA key of 4096 bits waits for a few tenths of a second. Development builds
optimize these crates, since a key would take minutes otherwise.

## D36: Code from the Sanderling browser in the JavaScript engine

Date: 2026-12-31

**Context.** The engine had no code from any browser engine (D21).
[Sanderling](https://github.com/sanderlingbrowser/sanderling) has solutions to two things that ours
lacked: a search with a regular expression that ends whatever the pattern, and names in error messages
(`g.patch is not a function`), which scripts and error reports expect.

**Decision.** The owner allows code of Sanderling's JavaScript engine, its `js/` directory, under
BSD-3-Clause. Two files of JavaScript-lodestone are adapted from it, `regexp/src/tried.rs` and
`core/src/vm/naming.rs`. Each names its source, and the licence is in the engine's `NOTICE` and
`LICENSES/`, which Ferrite's releases include. Sanderling's `engine/` comes from Servo under MPL 2.0
and is not used, nor is code of any other browser engine.

**Consequences.** The engine is written by this project but for those two files. A pattern such as
`/^(a+)+$/` answers in milliseconds; before, it took the script's whole time limit. The texts of
errors follow Chrome's, so scripts that match on them work.

**Alternatives.** A linear-time engine cannot do back-references and would be a second one to maintain.
Our own code for both: possible, with the same result later.
