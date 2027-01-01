# JavaScript evaluation gate (D11)

> `lode-js` left Boa on 2026-12-22 (D21 in [../DECISIONS.md](../DECISIONS.md)). What this page says
> about Boa is history; the bounds that hold today are in the module documentation of
> `crates/lode-js/src/lib.rs` and in [../SECURITY_MODEL.md](../SECURITY_MODEL.md).

Status: **evaluation finished, 2026-12-06. Verdict: pass with caveats.** This is the gate that D11 in
[../DECISIONS.md](../DECISIONS.md) puts in front of phase 7 (step 8 of
[INVALIDATION_AND_NODE_IDS.md](INVALIDATION_AND_NODE_IDS.md); phase D of
[../LONG_TERM_PLAN.md](../LONG_TERM_PLAN.md)). It is an **evaluation, not script support**: the crate
`crates/lode-js` is not a dependency of `lodestone` or `lode-shell` and pages do not run JavaScript.
The gate itself has no DOM bindings (the benchmark fixture below is a throw-away class); the later
"Phase 7 groundwork" section lists the event loop, wrapper layer and core DOM bindings (D17) added on top. Since D16 they
are wired into `lodestone` behind an opt-in flag (see "Wired in (D16)" below).

## What was built

- `crates/lode-js`, Rust 2024, `unsafe_code = "forbid"`, workspace licence fields.
- Dependency: `boa_engine` **0.22.0** (the newest 0.x on crates.io; licence `Unlicense OR MIT`,
  so MIT is taken), `default-features = false`. The defaults (`float16`, `xsum`, `temporal`) are off;
  everything below ran without them, so `Date` works at its basic level but there is no `Temporal`.
  The `intl*` features are off too (no `Intl`). `annex-b` is on since M6: real sites call
  `substr`, `escape`/`unescape`, `trimLeft` and the like, which exist only with it (test262: 1,004
  more passes, the same 27 crashes). A Boa 0.22 gap is worked around in `src/global_names.rs`:
  a function compiled by an earlier script misses a top-level `let`, `const` or `class` that a later
  script declares ("x is not defined"; Skatteverket's menu script). When a later script declares a
  name that earlier code mentioned, the context runs one sloppy top-level `eval('')`, which makes Boa
  check the realm's declarations at such lookups from then on. It is not done up front because it
  slows name lookups by a fifth to a third in closure-heavy code. Dev-dependency for the benchmark example only:
  `boa_gc` 0.22.0 (already in the tree, for the `Trace` derive).
- API (`src/lib.rs`): `JsContext::new(Limits)`, `JsContext::eval(&str) -> Result<Value, JsError>`.
  `Value` is plain Rust data; no engine handle leaves the crate. Errors: `SourceTooLarge`,
  `TooDeeplyNested`, `Syntax`, `Thrown`, `LimitExceeded(LoopIteration | Recursion | StackSize)`,
  `DeadlineExceeded`, `Poisoned`.
- `examples/gate.rs`: the measurements (`startup`, `bench`, `mem`, `runaway`). `examples/probe.rs`:
  parser nesting probe. Both are examples, not tests.

## Dependency cost

| | |
|---|---|
| New crates in `Cargo.lock` | 67 (plus `lode-js`): `boa_*` (7), `icu_*` data for normalisation and properties, `regress`, `phf`, `time`, `num-bigint`, `rand`, `serde_json`, ... |
| Clean build of `lode-js` and its dependencies, dev profile, `-j4` | 31 s wall, 73 s CPU |
| Clean build, release profile, `-j4` | 1 min 54 s wall, 4 min 0 s CPU |
| `gate` example binary, release, no LTO | 17.5 MB; 13.8 MB after `strip` (includes the benchmark code, a small part) |
| `cargo deny check bans licenses sources advisories` with the unchanged `deny.toml` | **passes** (only the existing `license-not-encountered` warning for `Unicode-DFS-2016`) |
| CI independence check (`cargo tree --workspace --edges normal,build --prefix none`, grep for `cef`, `wry`, `webkit2gtk`, `webview2-com`, `tauri`) | **passes**, no match |

Boa dominates the workspace's build time; it is large for what the gate needs. Nothing links it into
the shipped engine today.

## Machine

Intel Xeon 2.30 GHz (cloud VM, 4 vCPU, 15 GiB), Linux 6.18, `rustc` 1.97.1, release profile
(`opt-level 3`, no LTO; the workspace has no `[profile]` section), glibc
allocator. Numbers are one run on a shared VM: read them as orders of magnitude, not as benchmarks.

## Measurements

### Context startup

`cargo run --release -p lode-js --example gate -- startup`, 200 runs each:

| | median | min |
|---|---|---|
| `Context::default()` | 164 us | 98 us |
| `JsContext::new(Limits::default())` | 103 us | 94 us |
| ... plus `eval("1+1")` | 104 us | 97 us |
| `Context` plus registering a native class | 102 us | 96 us |

Resident memory of an empty context: about 106 KiB (20 contexts, `/proc/self/statm`). One context per
document is cheap; a context per frame or per worker is too.

### Context startup with the DOM bindings (2026-12-15)

The empty context above is cheap; a context with the bindings is not. Every context evaluates the
bindings' trusted JavaScript (about 220 KB in 33 scripts: `dom::web::install` when the context is
made, `dom::install` from `attach_document`, `attach_fetch`, `EventLoop::new`), and Boa parses and
compiles all of it each time. `crates/lodestone/tests/script_startup.rs` (ignored; see
`docs/ENGINE_TESTING.md`) loads a page with one `<script>console.log(1)</script>`, and a page with
16 `srcdoc` frames holding the same script (17 contexts). Callgrind instructions of the measured
load (the one-context figure is the mean of the warm-up load and one measured load; later loads on
the same thread cost somewhat more because the collector also marks what earlier loads left):

| | release | debug (`dev` profile, Boa at `opt-level` 3) |
|---|---|---|
| one page context | 375M | 561M |
| 16 `srcdoc` frames | 6 812M (400M per context) | 9 993M (588M per context) |
| `attach_document` per context | 264M | 391M |
| *with canvas and style sheets lazy (below):* | | |
| one page context | 334M (-11%) | 505M (-10%) |
| 16 `srcdoc` frames | 6 089M (-11%) | 9 001M (-10%) |
| `attach_document` per context | 226M (-14%) | 337M (-14%) |

Measured again the same way in release at 157229c (the commit that made canvas and style sheets
lazy) in another build of the same VM, the figures do not reproduce: 450M for one page context,
8 099M for the 16 frames, `attach_document` 313M per context (19 calls); the cause was not
established. Against that baseline, with IndexedDB, streams with compression, `URLPattern`, the
layout observers and (then) ranges lazy as well: 345M (-23%), 6 195M (-24%) and 234M (-25%).
After merging the shim hardening and the highlights work (e805333: 475M, 8 557M and 340M), with
ranges eager again (below): 390M (-18%), 7 071M (-17%) and 281M (-17%). Ported onto main at
ae04cda, whose web platform parts 25 and 26 added more eager bindings and, to the lazy ones,
`OffscreenCanvas`, `DOMMatrix` reads and the grouping, layer and page rules (ae04cda: 613M,
11 054M and 458M, `attach_document` over its 19 calls): 526M (-14%), 9 451M (-14.5%) and 395M
(-14%). The saving per context is that of before (about 87M per page context, 63M per
`attach_document`); what is still eager has grown. Debug was not measured again.

Of the release 16-frame load: `Script::parse` 66 percent (of which scope analysis 8 percent and Boa's AST
optimizer about 1.3 percent), bytecode compilation of the shims 17 percent, garbage collection 11
percent (the forced collection at the end of each document's parse alone is 8.5 percent of the
load; Boa's collector heap is per thread, so every collection marks every context of the thread
and that share grows with the number of frames: 3 percent of the one-context load), the HTML parse
5 percent. The profile is flat: no shim stands out per byte (about 1 400 instructions per
source byte), the largest installs are custom elements and validation (8.6 percent), interaction and
data transfer (6.5), streams (6.2), canvas (5.8) and style sheets (5.3). Wall time on the shared
4-core VM (load average between 5 and 15 while measured, so only an order of magnitude): best of
5 to 7 runs, 68 ms for one page context and 1.57 s for the 16-frame page in release, 85 ms and
1.90 s in a debug build (see the profile comment in the root `Cargo.toml`); with the two lazy
bindings 59 ms and 1.41 s in release, 1.84 s for the 16 frames in debug (the debug one-context time
was lost in the noise). The figures above the "lazy" row describe the eager install.

What Boa 0.22 allows for cutting this, checked against its source:

- **Parsing once and evaluating per context is not possible with the public API.** `Script::parse`
  is the only constructor of a `Script` and its AST phase is private; `ByteCompiler::new` and
  `global_declaration_instantiation_context` are `pub(crate)`, and nothing public takes a
  `boa_ast::Script`. The AST is also not context-free: its identifiers are `Sym`s of the parsing
  context's interner, and `parse_script_with_source` runs scope analysis against the realm's global
  scope, so a cached AST would need its symbols remapped and its scopes analysed again for each
  context. A compiled `CodeBlock` is a `Gc` value compiled against one realm, and no `Gc`, `JsObject`
  or `JsValue` may cross contexts (frames are separate origins). Doing this needs a Boa change (a
  public constructor from an unanalysed AST plus a symbol remap, or a re-scopable `CodeBlock`); the
  upper bound of the saving is the parse share minus scope analysis, roughly half of the startup.
- **Installing bindings lazily on first access is safe only for a shim rewritten for it.** Every
  one of the 32 `.js` shims captured page-mutable intrinsics when it was evaluated (checked by a grep
  for `bind(` of `WeakMap`, `Function`, `Object`, ... and, for the six it missed, by reading their
  preambles): `Function.call.bind`, `WeakMap.prototype.get` and `set`, `Object.defineProperty`,
  `Promise`, DOM prototypes and constructors such as `DOMRect` or `ReadableStream`. Evaluated
  eagerly, before any page script, they capture the original values; a deferred install runs after
  the page could have replaced them, so page code would run inside the install (with the shim's
  private `WeakMap`s and tokens as arguments). Object literals used as property descriptors read
  `get`, `value`, `enumerable`, ... through `Object.prototype`, and `for`-`of`, spread,
  destructuring and `new Map(iterable)` call `Symbol.iterator` and `Map.prototype.set`, so these
  are page-reachable as well. At least 12 of the 32 also write to existing prototypes; others are
  read by other shims at install (`fetch/api.js` reads `ReadableStream`, `xhr.js` reads
  `ProgressEvent`, `interaction.js` calls `document.getSelection()`, `ranges.js` needs native
  `Node` methods and `DOMRect`) or are entered from Rust (`__lodeCustom`,
  `__lodeInput`, `__lodeFonts`, `__lodeIdle`, `__lodeMediaChange`), which forces them, or what
  they depend on, to install early anyway. The first six became lazy after their callers were
  changed to go through the host. They were canvas, style sheets, IndexedDB,
  streams with compression, URL patterns and layout observers. The ceiling of the approach:
  parsing the rarely used shims (canvas, ranges, walk, traversal, streams, XHR, fonts, sheets,
  layout observers, custom elements, idle, reader, geometry, media) is about half of the 16-frame
  load before their bytecode compilation, but most of them first need the shims that read them
  made lazy or changed.
- **Merging or minifying the sources** was not tried. An inference from the profile, not a
  measurement: the cost is spread over the parser per token and AST node, there are only 33 parses
  per context, and the per-character lexer functions are about 4 percent of the instructions while
  leading whitespace and comment lines are about 20 percent of the bytes, so either would save a few
  percent at most.
- **Switching off Boa's AST optimizer** around the trusted installs would save about its 1.3 percent;
  not done.

### Startup after deferring additional JavaScript APIs (2026-12-16)

All three revisions used the same `script_startup` fixture and release
profile. Each Callgrind run used `LODE_MEASURE_RUNS=1` and collected
`measured_startup_single` or `measured_startup_frames`. The table
gives instruction counts. The single page column averages the warm-up and
the measured load. The frame column counts one complete load of the parent
and its 16 child documents.

| Revision | One page | Page with 16 `srcdoc` frames |
|---|---:|---:|
| `585eab9a` | 522,781,505 | 9,583,445,152 |
| `14806276` | 377,789,622 | 6,939,136,366 |
| `6dc9fe73` | 235,067,046 | 4,555,013,238 |

That is a reduction of 55.0% on the single page and 52.5% with frames.
Repeating both measurements on the first and last binaries gave counts
within 0.01% of the first runs. This checks repeatability within a build.
The earlier measurements above show why the baseline matters across builds.

These pages log one value per document. A page that uses an API pays its
installation cost on first use. Page code may have changed descriptors by
then, so each binding captures its dependencies before script runs and
keeps all objects local to the realm. The first-use and eager comparison
tests are in `crates/lode-js/tests/lazy_bindings.rs`. See
[Lazy bindings](#lazy-bindings) for the surfaces and limitations.

### Element interfaces (2026-12-22)

One page context costs 226 million instructions with an interface for every element and a
`Symbol.toStringTag` on every interface prototype, against 210 million before (`fa0ddffd`), measured
as above. Naming the prototypes in JavaScript made it 249 million: the loop allocated a descriptor
for every global name and forced one more garbage collection. It is in Rust now.

### Native tree operations and lazy form collections (2026-12-16)

The follow-up profile attributed roughly 11.1 million instructions on a
single page to loading `walk.js` and 16.9 million to `elements.js`. The
table repeats the release fixture above on uninstrumented builds. The
first row is the baseline immediately before this series.

| Revision | One page | Page with 16 `srcdoc` frames |
|---|---:|---:|
| `4bccda7b` | 235,114,988 | 4,555,931,295 |
| `ff2df7e9` | 224,733,108 | 4,371,473,333 |
| `6d0d571f` | 212,772,223 | 4,170,898,251 |

Native node comparisons, character edits and transfer operations replace
`walk.js`. Traversal, XPath, ARIA and ranges share their captured operations
within the realm. The form helpers retain small interceptors for a first
`form.nameOfControl` or `select[0]` access. They create collection classes,
proxies and caches on demand, even if a public property was replaced.
The media and track constants are permanent native data properties.

The full series saved 9.5% of the single-page instructions and 8.5% on the
frame fixture. A script that uses a form collection pays for its installation
on the first access. The two-context test in `lazy_bindings.rs` checks that
an indexed lookup in one realm leaves the other realm's binding dormant.

### DOM micro-benchmark

Fixture: a Rust arena of N = 10 000 nodes (parent, first child, next sibling, attributes) and one
native class `Element` (derive `Trace`/`Finalize`/`JsData`, holding an `Rc` to the arena and a `u32`
id) with accessors `id`, `parentNode`, `firstChild`, `nextSibling` and methods `getAttribute` /
`setAttribute`. A getter allocates a **new wrapper per call** (no identity map: `a.firstChild ===
a.firstChild` is false here; the weak map of the design is not part of the gate). Baseline: the same
tree as plain JS objects of a JS class (same API, state in object fields, links through an array).
Median of 5 runs, loop-iteration limit disabled.

| Operation | native Element | plain JS objects | native / plain |
|---|---|---|---|
| create 10 000 wrappers (vs `new PEl(i)`) | 5.1 ms (507 ns each) | 26.1 ms (2605 ns each) | 0.19 |
| `setAttribute` + `getAttribute`, 100 000 pairs, wrapper created per call | 100.6 ms (1006 ns per pair) | 130.0 ms (1300 ns) | 0.77 |
| same on pre-made wrappers (no creation) | 69.0 ms (690 ns) | 120.7 ms (1207 ns) | 0.57 |
| tree walk with `firstChild` / `nextSibling` / `parentNode`, 10 passes over 10 000 nodes | 132.9 ms (1329 ns per node) | 103.8 ms (1038 ns) | 1.28 |

A native method call costs about the same as a JS method call in Boa (a few hundred ns); a getter that
allocates a wrapper is the expensive part of a walk, which is where an identity map (and not
allocating for `null`) will matter. Raw bytecode speed for scale: 1 000 000 empty `while` iterations
take about 17 ms. A DOM-heavy page script (TodoMVC scale) is far inside this budget; a framework
that touches 100 000 nodes per frame is not.

### Memory per wrapper

`gate mem native|plain N` reads resident memory (`/proc/self/statm`) after creating the context, class
and arena (or the plain-JS class), runs a script that keeps N wrappers in a JS array, forces a
collection, and reports (RSS after - RSS before) / N. Method: RSS, not Boa's allocation statistics
(Boa 0.22 exposes none); the glibc allocator rounds, so treat it as +/- 10 %.

| N | native wrapper | plain JS object (id, attrs `{}`) |
|---|---|---|
| 100 000 | 154 to 156 bytes | 357 bytes |
| 400 000 | 154 bytes | 352 bytes |

The array slot is included in both. The Rust arena node (3 x `u32` + an empty `Vec`, 36 bytes) is
counted in the "before" figure, not here. After `K = null` and a forced collection the memory is
reused (re-creating the same 100 000 wrappers grew RSS by 0.8 MiB), so the wrapper finalizers and
the collector work as the pin design assumes; RSS itself does not shrink (allocator). Not measured:
finalizer-driven unpin (the design's `Finalize` hook) and weak-map cost.

### Interrupts and runaway scripts

`gate runaway NAME` (script thread with a 64 MiB stack; address space limited to 6 GB with
`ulimit -v 6000000` for the memory cases, `timeout 60`):

| Script | Result | Time |
|---|---|---|
| `while (true) {}` (default limits) | stopped, `LimitExceeded(LoopIteration)` at 1 000 000 iterations | 17 ms |
| `while (true) {}` with no loop limit | stopped by the deadline, `DeadlineExceeded` (context poisoned) | 1.000 s (deadline 1 s) |
| unbounded JS recursion | stopped, `LimitExceeded(Recursion)` at depth 256 | 0.4 ms |
| recursion through a native callback (`[1].map(f)`) | stopped, `LimitExceeded(Recursion)` | 0.8 ms |
| `a.push(a.length)` forever | stopped by the loop limit | 494 ms (1 M pushes) |
| `s += s` forever, loop limit 24 | stopped by the loop limit, 405 MB resident | 330 ms |
| `s += s` forever, default loop limit, 6 GB address space | **process abort** (`memory allocation of 4294967360 bytes failed`) | 3.5 s |
| `'a'.repeat(536870000)`, 6 GB address space | **process abort** (12.9 GB allocation failed) | 0.1 s |
| `new Array(4294967295).fill(0)` | **not stopped**: still running after 60 s (killed by `timeout`) | > 60 s |
| `new Array(3e6).fill(0).map(f).sort(cmp)`, deadline 200 ms | **not stopped**: ran to completion | 14.1 s |
| `/(a+)+$/.test('a'.repeat(40) + 'b')`, deadline 200 ms | **not stopped**: still running after 60 s | > 60 s |
| source with 100 000 nested `(` | refused before parsing, `TooDeeplyNested` | 3 us |
| the same with the guard off | **process abort** (native stack overflow, 64 MiB stack) | 41 ms |
| `1?1:1?1:...` x 100 000 (not covered by the guard) | **process abort** (native stack overflow, 64 MiB stack) | |

What the limits are and are not:

- **Stops**: bytecode loops (loop-iteration limit, counted per call frame; not catchable by script:
  `while(1){ try { while(1){} } catch(e){} }` still stops), JS recursion (recursion limit), value-stack
  growth (stack-size limit; a test recurses with a large recursion limit and trips it), bytecode that
  runs past a wall-clock deadline.
- **Interrupt hook**: Boa 0.22 has no interrupt callback or fuel API. What it has is
  `Script::evaluate_async_with_budget`, which yields to the caller every `budget` bytecode "cycles".
  `lode-js` polls that future with a no-op waker and drops it after the deadline. That is a real,
  cooperative wall-clock interrupt for bytecode (precision a few ms at the default budget of 256), but:
  - it never fires inside one native call, nor inside a JS callback that a native function runs
    (`map`, `sort` comparators, getters), because those use the synchronous run loop: the
    14 s sort above;
  - dropping the future leaves Boa's call frames on its VM stack, so after `DeadlineExceeded` the context
    is **poisoned** and must be discarded (`JsContext::is_poisoned`);
  - promise jobs drained after the script (`run_jobs`) are under the loop and recursion limits but not under the deadline.
- **Not stopped at all**: single long native calls (`new Array(2**32-1).fill`, huge `sort`, catastrophic
  regular expressions in `regress`), and anything that allocates: Boa has **no heap limit and no
  string-length cap**, so one `s += s` per iteration reaches gigabytes in ~30 iterations and the
  allocation-failure handler aborts the process. The loop limit only bounds how many doublings
  happen. Hostile script can therefore kill an in-process engine, and Boa itself cannot prevent it.
- **Parser stack safety**: Boa's parser is recursive and uses a lot of native stack per nesting level
  and has no depth limit. Measured on 2 MiB / 8 MiB threads (`gate`'s sibling `probe`): release
  builds overflow at roughly 30 to 50 levels of `({a:` or `(function(){return` per 2 MiB (about 40 KiB
  per level), ~3 KB per `!` in a prefix chain; **debug builds need roughly 100 to 250 KiB per level** (40
  levels of `({a:` do not fit in 8 MiB). An overflow is a process abort, not a panic. `lode-js` refuses source that
  nests more than `max_nesting` = 1024 brackets (64 until M6, then 128; salesforce.com nests 237 deep. Since D21 the parser has a stack guard of its own and answers with a `SyntaxError`: 20 000 levels of any construct `probe` knows end that way, on a 4 MiB thread too) or has more than `max_operator_run` = 128 prefix
  operator characters (a lexical scan that skips string literals, template text, comments and
  regular expression literals; minified bundles keep parser tables with hundreds of unmatched
  brackets in strings. Whether a `/` starts a regular expression is guessed from the token before
  it, so crafted source can hide nesting from it, as closers in strings already could). It does
  not cover other recursive constructs (`a?b:...` chains abort at 100 000), so it is
  a mitigation, not a proof. A caller must also run scripts on a thread with a large explicit stack
  (the tests use 256 MiB reserved, not committed, for nesting at the limit in a debug build).

### Defaults and caps

| Cap | Default | Notes |
|---|---|---|
| source size | 1 MiB | checked before parsing, counts bytes |
| bracket nesting | 1024 | lexical guard; the parser's own stack guard comes first for most constructs |
| prefix operator run | 128 | lexical guard |
| loop iterations per call frame | 1 000 000 | Boa `RuntimeLimits` |
| recursion depth | 256 | Boa `RuntimeLimits` (Boa's own default is 512) |
| VM value stack | 10 240 values | Boa's default |
| deadline | 1 s, checked every 256 cycles | cooperative |

## Verdict: pass with caveats

Against the four criteria of D11:

1. **Startup time**: pass. About 0.1 ms and 106 KiB per context.
2. **DOM micro-benchmark**: pass. Native wrappers over a Rust arena cost 0.6 to 1.3 x a plain-JS
   object model per operation, at roughly 0.5 to 1.3 us per call; creation is 5 x cheaper.
3. **Memory per wrapper**: pass. About 155 bytes per retained wrapper (2.3 x smaller than a plain
   object), reclaimed by the collector.
4. **Interrupt or fuel mechanism**: **partial**. Boa has no interrupt hook, but its loop, recursion
   and stack limits plus `evaluate_async_with_budget` stop every runaway that stays in bytecode, in
   milliseconds. They do not stop long native calls, and nothing bounds memory, which can abort the
   process. The parser can overflow the native stack on hostile nesting.

Boa stays the choice (D11 says to revisit only on a failed gate, and nothing here fails it outright),
**provided phase 7 does not treat in-process Boa as a security boundary**. The failures above are
availability failures of the renderer, not memory-safety failures: Boa is safe Rust, the aborts are
allocation failure and stack overflow.

### What phase 7 needs next

1. Run scripts under the process model of D12: a script thread with a large explicit stack (64 MiB or
   more), and ideally a sandboxed renderer process with an address-space or cgroup memory limit so
   that an allocation abort or a hung native call kills the renderer only. Until then the engine is
   "not safe for general web browsing" for this reason too.
2. Upstream or local patches in Boa: a parser nesting limit, a maximum string and array length, and
   an interrupt flag checked in native loops. The guard in `check_nesting` is a stopgap. If upstream
   does not take them, weigh QuickJS (D11 fallback) again.
3. Build the real wrapper layer on the engine-neutral DOM side: the weak identity map, pin and unpin
   in the wrapper finalizer (the fixture shows the `Trace`/`Finalize` derives work with a
   forbid-unsafe crate), JS-side listeners, and measure that again with a realistic DOM, not an
   index into an arena.
   (Started: identity map, pins and the core DOM bindings, see "Phase 7 groundwork"; listeners and a
   realistic-DOM measurement are not done.)
4. Decide the event loop (tasks, microtasks, timers) around `Script::evaluate_async_with_budget`:
   the budgeted future is also the natural place to run a slice per frame.
   (Started: `EventLoop`, see "Phase 7 groundwork"; per-frame slicing and `<script>` ordering are not
   done.)
5. Re-measure with `Intl` and `Temporal` features only if a page needs them: they pull in the large ICU
   data, and the 67 crates above are already the cost of the minimal build.

## Phase 7 groundwork (inside `lode-js`)

Items 3 and 4 of the list above were started in the same crate. Since D16, `lodestone` uses it
behind the opt-in `EngineConfig::scripting` flag (off by default; see "Wired in (D16)"). Tests:
`crates/lode-js/tests/event_loop.rs`, `tests/dom_wrappers.rs` and `tests/dom_core.rs`.

### What exists

- **Event loop** (`event_loop.rs`, `EventLoop`, `LoopLimits`; I9 of
  [INVALIDATION_AND_NODE_IDS.md](INVALIDATION_AND_NODE_IDS.md)). A task queue of scripts, due timers
  appended behind queued tasks, and a microtask checkpoint after every task and script. Boa's
  `SimpleJobExecutor` is replaced by a bounded one (`Microtasks`): a capped FIFO of promise jobs, a
  per-checkpoint job cap and a wall-clock deadline checked between jobs. Timers:
  `setTimeout`, `setInterval`, `clearTimeout`, `clearInterval`, ids from 1 and never reused, the
  4 ms clamp when the nesting level is above 5 (an interval raises the level every time it
  re-arms), delays converted like a WebIDL `long` and capped at `i32::MAX`. The clock is
  `EventLoop::set_time` (monotonic, caller-supplied), so tests never sleep; `run_until(ms)` walks
  timer by timer. Every task goes through `JsContext::eval`, so it runs under the gate's `Limits`
  (loop, recursion, stack, deadline); a timer callback is entered through a JS trampoline
  (`f(...args)` is a bytecode call) so that the deadline also stops a runaway callback. A task that
  exceeds the deadline, or overflows a microtask cap, is reported and **poisons** the context; the loop
  then refuses and returns nothing. Caps are in [../SECURITY_MODEL.md](../SECURITY_MODEL.md).
  `JsContext::eval` now also runs the microtask checkpoint when the script threw (as HTML does).
- **DOM wrappers** (`dom.rs`, `JsContext::attach_document(Rc<RefCell<lode_dom::Document>>)`).
  A native wrapper holds a `NodeId` and the document handle; every access is `Document::get`, so a
  freed node throws an `InvalidStateError` error. Identity: `NodeId` -> `WeakGc` of a traced cell
  that points back at the wrapper (Boa 0.22 gives a `forbid(unsafe)` crate no public weak pointer to
  a `JsObject`, hence the cell; the cycle is collectable), so `getElementById('a') ===
  getElementById('a')` while it lives and a dead wrapper does not stay alive through the map.
  Bindings (D17, [JS_BINDINGS.md](JS_BINDINGS.md)): see the next bullet; attribute writes call
  `Document::set_attribute` / `remove_attribute`, so the mutation log records them, and so does every
  tree mutation below.
- **Core DOM bindings** (`dom.rs` and `dom/`, hand-written over Boa's `ConstructorBuilder`, D17).
  Interfaces with prototype chains and `instanceof`: `Node`, `CharacterData`, `Element`,
  `HTMLElement` (every HTML-namespace element; other namespaces get `Element`), `Text`, `Comment`,
  `Document`, `DocumentType`, `HTMLCollection`, `NodeList`, `DOMException`; their constructors throw
  `TypeError: Illegal constructor`; `Node.ELEMENT_NODE` and the other type constants. Globals:
  `window`, `self` and `globalThis` are one object, `document`. Members: `nodeType`, `nodeName`,
  `parentNode`, `firstChild`, `nextSibling`, `textContent` (get and set); `getAttribute`,
  `setAttribute`, `removeAttribute`; `documentElement`, `getElementById`, `createElement`,
  `createTextNode`, `createComment`; `getElementsByTagName` and `getElementsByClassName` (live
  `HTMLCollection`: `length`, `item`, indexed access, iteration), `querySelector` and
  `querySelectorAll` (static `NodeList`: `length`, `item`, indexed access, `forEach`, `keys`,
  `values`, `entries`, iteration) on `Document` and `Element`, matched by the cascade's own selector matcher
  (`lode_css::SelectorList`; a bad selector is a `SyntaxError` `DOMException`; no stylesheet or layout
  is needed, interaction states come from the document); `appendChild`, `insertBefore`, `removeChild`,
  `replaceChild`, `remove` with the DOM Standard's pre-insertion validity (`HierarchyRequestError`,
  `NotFoundError`, `WrongDocumentError`), cycles refused, moves detach first. Every error is a
  `DOMException` (`name`, `message`, legacy `code`, `instanceof Error`). Caps: live nodes, text size,
  tree depth, selector length (SECURITY_MODEL.md). Tests: `crates/lode-js/tests/dom_core.rs`.
- **Pins.** A wrapper takes one `Document::pin` when it is created. Boa 0.22 has a `Finalize` hook
  that runs when the collector finds the wrapper unreachable, but a finalizer must not borrow the
  document (a collection can start inside a native call that holds the borrow), so it only pushes the
  node id on a release list. **An explicit sweep** (`JsContext::sweep_wrappers`, run after every
  event-loop task, and `JsContext::collect_garbage`, which forces a Boa collection first) calls
  `unpin` for those ids and drops dead map entries. A pin therefore outlives its wrapper until the
  next sweep (never the other way round), so `Document::collect` keeps a detached node while script
  can reach it and frees it after the wrapper was collected and swept. Pins are counted, so a
  finalized-then-recreated wrapper leaves exactly one.

### What Boa could not do

- Boa 0.22 retained an argument after an uncaught throw crossed a script
  function frame (worked around, see below). Repro: attach a document, run
  `var el=document.getElementById('p')`, then `(function(node){throw Error()})(el)`,
  then `el=null` as three calls to `JsContext::eval`; the paragraph stayed
  pinned after any number of collections. Cause, in `vm/mod.rs`: `handle_throw`
  pops the callee frame, finds no handler in the next frame, and when that frame
  is the host's entry frame (`EXIT_EARLY`: a script, a module, a function the
  host called) returns the error **without** `truncate_to_frame`. The caller
  (`Script::evaluate*`, `JsObject::call`) then only `pop_frame`s, so the callee's
  `this`, function, arguments and registers stay on the value stack, and every
  later frame starts above them. The non-catchable path of `handle_error` (limit
  errors) truncates only to the last callee it pops, so the entry frame's own
  registers (where the script held the argument) stay. Measured: with a 2 000-value stack limit
  the 118th uncaught `(function(a,b,c,d){throw 1})(1,2,3,4)` failed with a
  stack-size error, and so would every later call. A frame that **returns**
  truncates to its own frame pointer, which is why catching inside the script,
  or the same throw under `try { (0,eval)(...) } catch {}`, released the pin.
  Workaround (`crates/lode-js/src/base_frame.rs`): the host never enters Boa
  directly. It calls a private JS function whose body calls a native that runs
  the real work (the script under its deadline, reactions, the microtask
  checkpoint, a module) and always returns normally, handing the result over on
  the Rust side; the base frame then returns and truncates. Global declarations
  are unchanged (the script is still a classic script), the recursion limit is
  raised by the two frames the base adds (a test compares the reachable depth with
  bare Boa), and when a deadline abandons frames the native returns a
  non-catchable error so the abandoned bytecode never resumes. `BaseFrame::run`
  takes the context's poison flag and sets it itself in that case, so a caller
  cannot leave a stale base frame usable; every entry goes through
  `JsContext::on_base`, which hands it over. Boa describes an
  `Error` by its outermost frame, now the base frame, so error text is cleaned:
  the base frame's lines go and the description gets the outermost remaining
  frame's position, as before (unhandled rejection text keeps its position too).
  An `Error` shown as a completion value (no backtrace) loses the position.
  `Error.prototype.stack` is Boa's own getter and lists every captured frame, so
  it would end with the base frame's two lines (`at lodestone:base-frame (native)`
  and `at <main> (lodestone:base-frame:1:43)`). The accessor is configurable, so
  `base_frame::filter_stack` replaces the getter, on the fresh realm before any
  web global can capture it, with a native of the same name and length that calls
  Boa's and drops those two lines from the end of the text when they are exactly
  as Boa writes them (a page function whose name contains the path keeps its
  line); the setter and the attributes are Boa's. Stacks still show the host
  trampolines of listeners and timers (`__lodeRunTimer()` and the like).
  Host entries that are not scripts: making a trusted event's object
  (`dom::host::create`; touch lists with node wrappers, message data, popstate
  state, lazy bindings) and reading the files of a multipart submission through
  the Blob reader (`JsContext::form_files`) call JS directly, so they run on the
  base frame too. A rejected module's evaluation promise used to be marked
  handled with `JsPromise::catch`, whose species lookup ran a page getter on
  `Promise.prototype.constructor` outside any script, without a deadline and
  even after the checkpoint poisoned the context; the host now takes it off the
  rejection tracker directly (`Rejections::handle`) and runs no script (page
  script never sees that promise, so no handler can come later). The listener
  check before an event object stays off the base frame and runs no script, so
  an event nobody listens to costs no call.
  Every other host method enters through a trampoline script (`self.eval`):
  input actions (`__lodeInput()`, which also runs the navigation `signal` and the
  interaction `take` hooks), timers and animation frames, idle, image, font,
  layout, media, cookie, timing, policy, rejection and fetch deliveries, and the
  error event of `report_exception`. Natives that call JS (`history.pushState`'s
  `signal`, console formatting, the observer and promise callbacks of the
  checkpoint) only run inside such an entry, whose base frame truncates whatever
  they leave when it returns. The `attach_*` methods, `install_console` and the
  event loop's install call internal JS once per context on a fresh realm before
  any page script; they stay direct. With the base frame bypassed, the four
  `dom_wrappers.rs` release tests, the stack test, the depth test and the two
  white-box tests (`touch.rs`, `web/blob.rs`, which make the callee throw from a
  nested frame; no page-reachable throw was found on those two paths) fail, and
  so does `..._species_getter_throws_for_a_rejected_module` without its
  change (the getter then runs twice instead of once); the declaration and exception tests pass either way, and
  `..._limit_stops_an_input_listener` guards the input trampoline path. Tests:
  `dom_wrappers.rs` (`..._released...`), `lib.rs`
  (`the_base_frame_costs_no_recursion_depth`,
  `uncaught_throws_across_a_frame_do_not_exhaust_the_stack`,
  `a_base_frame_job_that_abandons_frames_poisons_the_context`,
  `error_stacks_do_not_show_the_base_frame`,
  `declarations_before_an_uncaught_throw_stay_global`,
  `caught_exceptions_keep_their_value_and_position`), `dom/touch.rs`
  (`a_wrapper_given_to_the_event_object_is_released_after_an_uncaught_throw`) and
  `dom/web/blob.rs` (`reading_form_files_releases_the_stack_after_an_uncaught_throw`).

- No public weak reference to a `JsObject` (`WeakRef` internals are `pub(crate)`); worked around with
  the traced cell above, using `boa_gc::WeakGc` directly. `WeakRef` itself was not used because it
  puts every target on the context's kept-alive list until the end of the job.
- No way to run a call to a JS function under `evaluate_async_with_budget` (it exists for `Script`
  only); the trampoline script above is the workaround. Native code that calls back into script
  (`map`, `sort`, getters, `Reflect.apply`) is still unbudgeted.
- Limit errors (loop, recursion) escape promise reactions as errors instead of rejecting the promise,
  so one of them fails the task whose checkpoint ran the job.
- The heap and native-call caveats of the gate are unchanged (see the sections above).

### Lazy bindings

`dom::lazy` installs a trusted binding on first use instead of when the context is made or the
document attached. The complete list is in `lazy.rs` (`BINDINGS`). Each binding's `install`
lists the shared properties in definition order. Examples include

- `matrix.js` installs the DOM matrix, point and quad classes. The CSS namespace stays eager.
  Canvas and Typed OM capture a private function that installs geometry when a matrix is
  actually requested. Using `CSS.supports`, numeric units or a drawing context alone needs
  no matrix class.
- `canvas.js`: `HTMLCanvasElement.prototype` `transferControlToOffscreen`, `width`, `height`,
  `getContext`, `toDataURL`, `toBlob`; the `OffscreenCanvas`,
  `OffscreenCanvasRenderingContext2D`, `CanvasRenderingContext2D`, `ImageData`,
  `CanvasGradient`, `Path2D`, `CanvasPattern`, `ImageBitmap` and `createImageBitmap` globals.
- `sheets.js`: the CSSOM sheet and rule classes (with the grouping, supports, layer, container,
  page, scope and starting-style rules) and `MediaList`; `sheet` and `disabled` of `<style>` and
  `<link>`; `document.styleSheets` and `adoptedStyleSheets`.
- `storage/indexed.js`: the eleven `IDB*` interfaces and `indexedDB`.
- `web/streams.js` with `web/compression.js` (one binding): `Blob.prototype.stream` and the
  stream globals (`ReadableStream` and its readers and controllers, `WritableStream`,
  `TransformStream`, the queuing strategies, `TextEncoderStream`, `TextDecoderStream`,
  `CompressionStream`, `DecompressionStream`).
- `web/pattern.js`: `URLPattern`.
- `geometry.js` installs the CSSOM View metrics, scroll methods, visibility and
  fragment queries and `VisualViewport`. The host only retains the viewport target once
  script has read `visualViewport`. Resizing a window without observers needs no geometry
  binding. Forms, ranges and navigation bind method stand-ins without calling them.
- `layout_observers.js`: `ResizeObserver` and `IntersectionObserver`.
- `reflection.js` installs the token, dataset and link component members on
  first use. Both HTML and SVG have their own dataset placeholder. A
  temporary URL is read and written only through the original accessors.
- `image.js` and `playback.js` install independently. Permanent media and
  track constants remain eager. The image driver runs only for a pending
  decode and a host checkpoint. The two bindings use each element's
  original base URI and never issue a request themselves.
- `tables.js` installs the row, cell and section members on first use.
  Edits use the owning document and original tree operations. Native
  position queries use the same traversal order as their live collections.
- `markup/xml.js` installs the document factories, XMLSerializer and namespace
  accessors on first use. DOMImplementation captures the original parser,
  document and node operations. Namespace lookups read the DOM directly.
- `forms.js` installs the control reflectors, selection, numeric stepping,
  focus, output and reset on first use. Reset walks a private bounded
  snapshot of the form's controls. The original URL and text operations
  remain available even if a page replaces the public descriptors.
- `constraints.js` installs validity, control constraints and interactive
  submission on first use. Trusted activation and ElementInternals share
  its original submission and validation paths. The early form association
  record owns the flag order, without reading a public ValidityState.
- `aria.js` installs the ARIA attributes and element references on
  Element and ElementInternals. Direct references use weak generational
  node IDs in the document. An attribute write, even to the same empty
  string, clears that explicit list without changing internals defaults.
  Every read checks the current tree scope. Removed and collected targets
  cannot be replaced by a later element reusing the same node slot.
- `attributes.js` installs `Element.attributes`, `getAttributeNode`, `getAttributeNodeNS`,
  `removeAttributeNode`, `Attr` and `NamedNodeMap` together.
  `traversal.js` captures the attribute operations when attaching the document. XPath uses
  the same private attribute cache. Ordinary node queries need no attribute wrappers.
- `iterators.js` installs `TreeWalker`, `NodeIterator`, `NodeFilter` and both document factories.
  The factories are enumerable prototype methods. The frozen traversal record captures
  native tree order and root operations. Neither ARIA nor a document load needs an iterator.
  Node equality walks both trees without creating descendant wrappers. It uses stored
  character data, doctype identifiers and expanded attribute names. Disconnected roots
  have stable relative order within the document registry. Template contents form separate trees.
- `media.js` installs `matchMedia`, the query list and event, `screen`, `Screen` and
  `ScreenOrientation`. The getters for viewport dimensions and pixel ratio stay eager so
  layout can use the original getters. Host resize delivery only calls into the binding
  after a list has a listener or the page has read the screen orientation.
- `ranges.js` installs `Range`, `Selection`, the selection getters and the document factories,
  `CaretPosition`, `StaticRange`, `Highlight`, `HighlightRegistry` and `CSS.highlights` together.
  They share private position handles. A range uses a private CSSOM View factory
  for rectangle lists. Creating a range alone leaves that binding lazy.
  The editor uses a private snapshot
  of both live endpoints and their direction. A `beforeinput` listener can
  move the selection. The editor reads it again and checks the editing
  host before committing a change.
- `interaction.js` installs contentEditable, designMode and CompositionEvent
  on demand. A host edit or composition can also install them. Copy reads
  the private selection string, and a picker, notification or drag does
  not need the editor. The original access key action is saved when the
  button and dialog methods become available.
- `fonts.js` installs `document.fonts`, `FontFace`, `FontFaceSet` and `FontFaceSetLoadEvent`.
  A layout publishing CSS rules does not install these bindings. The host checks for interest
  from a font query or an explicit face before delivering a registry change.
- `idle.js` installs the two idle callback functions and `IdleDeadline` along with the
  document hit-test methods. Only a queued callback requests an idle delivery. The host
  sets the deadline and opens the delivery gate for a single snapshot.
- `reader.js` installs `FileReader` and `ProgressEvent` together. A private driver retained
  by XHR installs them at the first progress event if necessary. File reads use the original
  Blob byte operation at a microtask checkpoint and check the read identity after each event.
  FileReader, XHR, Performance, AbortSignal, EventSource and IndexedDB share a private native
  hook for event handler properties.
  Replacing a handler updates its script origin and keeps its place in the listener list,
  independent of addEventListener. Clearing the property releases the listener slot.
- Attaching the network captures the private transport, abort, binary and text
  operations in `fetch/capture.js`. The first use of Fetch, FormData, sendBeacon,
  XHR or the form submission driver installs `fetch/api.js`. The latter two
  use a private installer even when the page removed the public classes.
  Only using XHR installs `fetch/xhr.js`. Its request and response operations
  are captured before exposing the new classes. Private replies have no
  inherited promise hooks. The public fetch still resolves with a Response.
- `layers.js` installs the dialog, popover and command APIs on demand.
  Host submissions, details changes, clicks and Escape can also install
  them. Unrelated lifecycle events leave the binding untouched. Capture
  the original form, focus and exit operations. Validate a button through
  the same native submitter check before and after constraint validation.
  Dialog methods and properties require an HTML dialog.
- `navigation/api.js` installs the Navigation classes on first access or
  history change. The native location and history API remain available at
  attachment. Capture the initial position there, so a first push after a
  URL change preserves both entries. The entry and event use different
  private records. Interception checks its existing 32 handler limit
  again after script-supplied options, before committing the new handler.
- `reporting.js` installs PromiseRejectionEvent on access or the first
  rejection batch. Host events use the original Event constructor even if
  the page replaces or reparents the public class. Only cancellation of
  an unhandled event suppresses the corresponding host report.
- `touch.js` installs Touch, TouchList and TouchEvent together. The first
  host touch also installs them if necessary. Only the public constructor
  consumes an iterable. The trusted path copies the bounded rows by index
  and shares a point across the three lists. Pointer capture and pointer lock
  install separately in `capture.js`. Native pointer tracking and the host
  grant checks run independently of either installer.
- `transfer.js` installs DataTransfer, its item and list types, the two
  event classes and draggable together. A host drag or clipboard dispatch
  can also install them through the private driver. An item follows its
  original record, even when another item is removed. Closing the dispatch
  detaches every item. An accepted string read queues its snapshot on the
  original job queue before the store is released. The first read of
  DataTransfer.files requests the private FileList constructor from the
  picker installer without triggering a host request.
- `picker.js` installs FileList and the input selection, value and picker
  operations. A trusted picker click uses the same installer. File selection
  and accepted external drops use the private Blob byte operation.
  `devices.js` installs notifications, geolocation, sharing and vibration
  separately, in secure contexts only. Notification delivery uses the
  original target. Neither binding consults page promise hooks for delivery.
- `custom.js` installs the registry on first access to `customElements` or
  `CustomElementRegistry`. Only the first successful definition connects the
  registry to the construction, adoption and reaction hooks. References saved
  before that point keep working, including when their prototypes are frozen.
- `timeline.js` installs PerformanceObserver, PerformanceMark, PerformanceMeasure
  and the timeline methods on the original performance object. The first read drains the bounded native buffer,
  using the initial document URL even after same-document navigation. Neither
  a paint nor a call to `performance.now()` installs the binding.
- `permissions.js` installs the clipboard, permission snapshots, activation and
  fullscreen interfaces as a group. Permanent getters on the original navigator
  and document stay read-only before and after the first use. Editing gives the
  group its copy handler. The selection reader is installed only if needed.
- Only secure contexts register the lazy `CryptoKey` and `SubtleCrypto` constructors.
  The original crypto object's permanent read-only `subtle` getter shares the
  same installer. Using `getRandomValues` does not install Web Crypto keys.
- `tasks.js` installs Web Locks and, on pages with a timer clock, the scheduler
  on first use. It retains the original signal, priority, collection and promise
  operations. Using AbortController alone does not install these bindings.

At the point of the install sequence where the binding used to be evaluated, each of these
properties gets a configurable placeholder with the property's final enumerability (declared with
the property in Rust and checked by the surface test): an accessor, without a setter for a
read-only data property (`indexedDB`, so that an assignment fails as before without installing),
or, for a method on a prototype, a data property holding a stand-in function (see the inline
caches below). The first get or set of an accessor placeholder, or the first call of a stand-in,
parses and evaluates the binding, defines all of its properties and forwards the access to the
real property (with the original receiver, so accessors and assignments behave as before).
Trusted code that needs a binding (fetch bodies need the streams, Rust delivers observations
through `__lodeLayoutObservers`)
gets an `ensure` function from `defer` that installs it and returns what the binding returned;
the page never sees it. Invariants, tested in `crates/lode-js/tests/lazy_bindings.rs`:

- **No page code during an install.** Two records of built-ins are taken per context before any
  page script, frozen and prototype-less: `primordials.js` when the context is made (right after
  `URL`, so it holds the language built-ins, `structuredClone`, `Symbol.asyncIterator`,
  `Object.defineProperty` and friends, uncurried `WeakMap` and `Map` methods, `Reflect.get`/`set`,
  `Proxy`, the global object), and `primordials_dom.js` at the start of `dom::install`, a copy of
  the first with the DOM values added (`EventTarget`, `Event`, `dispatchEvent`, `queueMicrotask`,
  `Blob` and its bytes, the DOM prototypes, the matrix installer, a
  maker of `<canvas>` elements and `setAttribute`). A binding that needs values made later in the install
  sequence (streams: `TextEncoder`, the compression natives' prototypes; layout observers:
  `performance.now`, the `devicePixelRatio` getter) gets a third, per-binding record, evaluated by the host at the point where
  the binding used to be installed (so before any page script as well). Records are never stored
  on an object page code can reach: the host passes them to `lazy.js` and to each binding as
  arguments. A lazy binding reads nothing else while it installs: descriptors are prototype-less
  (`{__proto__: null, ...}`), loops index own elements of array literals (no `for`-`of`, spread or
  destructuring), maps are filled through the uncurried `Map.prototype.set`, globals are defined
  through `expose` on the recorded global object. Built-ins its functions use later, when page
  code calls them, follow the call-time rule of [JS_BINDINGS.md](JS_BINDINGS.md) ("JavaScript
  shims"): any that receive an internal object come from the record too (`sheets.js`,
  `web/pattern.js`, `storage/indexed.js` and the font and idle queues);
  an eager install has the same call-time behaviour. The test
  replaces `Function.prototype.call`, `bind` and `apply`, `Object.defineProperty` and the other
  `Object` and `Reflect` statics, `WeakMap` and `Map` methods, `Array.prototype.push`, `keys`,
  `values`, `entries`, `map`, `forEach`, the array iterator's `next`, `String.prototype.split`,
  `Symbol.iterator` and `Symbol.asyncIterator`, `Array.from`, `Number.isFinite`, `Math.min`,
  `max` and `round`, `Array.isArray`, `dispatchEvent`, `addEventListener`,
  `getBoundingClientRect`, `Node.prototype.contains`, `compareDocumentPosition` and
  `getRootNode`, the `Symbol`, `Map`, `Proxy`, `WeakMap`, `String`, `TypeError`, `DOMException`,
  `URL`, `Uint8Array`, `ArrayBuffer`, `DataView`, `Blob`, `DOMRect`, `DOMRectReadOnly` and DOM
  constructor globals (with throwing statics), replaces `Event`, `EventTarget`,
  `structuredClone`, `queueMicrotask` and `Promise` with functions that have a throwing
  `prototype` getter, and puts throwing accessors for `get`, `set`, `value`, `writable`,
  `enumerable`, `configurable`, `length` and indexes on `Object.prototype` and
  `Array.prototype`; installing through every kind of placeholder of every lazy binding (global
  read, prototype read, set, stand-in call, a fetch body, `__lodeLayoutObservers`) calls none of
  them. Turning install-time reads back into global or prototype reads (tried for several in each
  binding: `EventTarget` instead of the recorded one, `new WeakMap()`, `for`-`of` over keys,
  `[Symbol.asyncIterator]`, `Function.call.bind`, the `Blob.prototype` of the
  global) fails that test. Not detected: a binding that keeps a value it
  read from the page at install time without calling it (for example `String` instead of the
  recorded `String`, or `Math.min`); the test only notices code that runs.
- **The eager surface.** The binding hands each definition on a shared object to `expose`; the
  installer applies it after the binding has returned, with a complete descriptor, so the
  attributes are those of an eager install and the property keeps the place its placeholder had in
  the property order. A test compares the own property names (in order) of the global object and of
  every interface prototype before the first use, and names, kinds, attributes and value types
  after it, with an eager install (`set_eager_bindings`, for tests), including after page code
  assigned, deleted, redefined or declared (`var`, `function`, `class`) the names first. A
  placeholder the page deleted or replaced keeps the page's choice. Saved getters and setters
  for actual accessors invoke the original binding on the supplied receiver. This also covers
  replacing just one half of a getter and setter pair, before or after the first script.
  A placeholder the page made
  non-configurable (`Object.freeze` or `seal` of the prototype or the global before the first use)
  cannot be redefined: it stays and serves the binding's definition (value, getter, setter; writes
  follow the writability a frozen or sealed eager property would have), tested against an eager
  install. What differs: until its first use an accessor placeholder reads as an accessor (with
  getter and setter functions) in `Object.getOwnPropertyDescriptor`, and a page that redefines it
  then with a partial descriptor (`Object.defineProperty(window, "ImageData", {writable: false})`)
  turns it into a data property holding `undefined`, where an eager install would keep the class;
  until its first call a method on a prototype holds a stand-in (a different function object, with
  another `name`, `length` and source text, not a constructor), which a page that kept it can still
  call after the install. `typeof`, `in`, `Object.keys`, `for`-`in`
  and the property order are the same.
- **Inline caches.** Boa 0.22 filled its inline caches after the getter had run, so a placeholder
  that redefined its own object left an entry with a wrong slot; the installer therefore served
  the definitions from the placeholders until a promise job replaced them. Lodestone's engine fills
  a cache before it calls the getter, and a change to a prototype clears the entries that lead
  through it. The install now replaces every placeholder at once, so a script that uses a lazy
  property first, and then a million times, does not pay for the detour. The tests reuse a site
  that installed a binding in the same script (loops), in later scripts, and from a page getter on
  the global.
- **All or nothing, and again after a failure.** Nothing shared changes until the binding has run
  to its end. An install that throws (the recursion limit, reached because the first use was deep
  in the page's calls) leaves the placeholders, and the next access installs again.
- **Host code, under the page's limits.** The install is a native function that parses the trusted
  source, as an eager install does, so a CSP without `unsafe-eval` does not block it. It runs
  inside the page's script, synchronously: the recursion and stack limits count its frames (see
  above), the deadline is not checked inside it (it does not yield) and fires afterwards as usual.
  The tests cover a CSP without `unsafe-eval` (in `lode-js` and on a page), a script stopped by its
  deadline before it reaches the first use and one stopped after an install; an install that
  starts after the deadline has passed is not tested (the deadline stops the script at its next
  check first).
- **Per context.** Each context has its own records, placeholders and parsed binding; no
  `JsObject`, `JsValue` or `Gc` crosses contexts.
- **Rules for making another binding lazy:** nothing installed eagerly reads its names at install
  (or it reads them through `ensure`, as `fetch/api.js` does), Rust does not call
  into it before page code could have created something with it (or calls through `ensure`), its
  install-time code follows the first invariant, and its methods on prototypes are declared
  `METHOD`. Add its properties, in definition order, to its `install` in Rust and the `lazy` list
  of the surface test, and a trigger for it to the hostile test.
- **What stays eager, and why.** Native character data, transfer and
  tree operations captured at installation, the native `DOMRect` and `getBoundingClientRect` operations captured by ranges
  and observers, the native transport and completion callback in `fetch.rs`,
  and the shared DOM entry points in `custom_core.js`.
  These include `HTMLElement`, `localName`, `tagName`, `createElement`, `cloneNode`,
  `importNode` and `adoptNode`. They delegate to the registry after activation.

### Wired in (D16)

`lodestone` now hosts the loop behind `EngineConfig::scripting` (off by default): inline classic
`<script>` elements run while the parser reaches them (`lode_html::parse_document_with_script_hook`),
`console` becomes `ViewEvent::Console`, errors `ViewEvent::ScriptError`, and the page keeps its
`Document` by value while the context sees a leased `Rc<RefCell<Document>>` (empty between runs).
See `crates/lodestone/src/script.rs` and D16 in [../DECISIONS.md](../DECISIONS.md).

On HTTP(S) pages with a fetcher, `script_loader.rs` loads classic external scripts. The
parser waits for blocking scripts and joins deferred scripts in document order before
`DOMContentLoaded`. Async completions run at script boundaries and from `View::pump`.
Where style sheets are fetched by the pump (`LoadMode::Deferred`, the browser), the page is built
right after the parse and shown first: the deferred scripts and `DOMContentLoaded` then run in the
following pumps (`ScriptHost::finish_ready`), as they arrive but in document order, for about 50 ms
a pump, and `load` waits for them. A page whose sheets are not there yet waits for those first.
The parser itself can stop too (`script_parse.rs`): at a blocking script that has not arrived, or
before the next script when the parse has gone on for 50 ms, once the body has something to show. The
page is then built from the document so far and shown, and the parser goes on in the pumps, before the
deferred scripts. Nothing after a script is in the document before the script has run, so scripts see
the same document either way. Before a script the parser also lets the page request the sheets of
the `<link>` elements it made since, and the script waits for those. A frame's document, a page with
a fragment in its URL or from the history, and `LoadMode::Immediate` are parsed in one go.
Before the parse, `preload.rs` scans the source without running anything, and the scripts
(at most 64) and style sheets that it names are requested together. A script that then asks for
just the same takes that answer over; another makes its own request. A script also waits for the
`<link>` sheets before it, for two seconds in all per page.
Pending requests count towards `load` and `View::pending_subresources`. The host prepares
scripts created with `document.createElement` at the end of the current script turn,
including turns started by timers and listeners. External insertions default to async.
Setting `async = false` before insertion preserves insertion order. Fragment parsing
and `DOMParser` do not create executable scripts. `document.currentScript` is cleared
before the microtask checkpoint. Uncaught script, timer and animation callback errors
dispatch a cancelable `ErrorEvent` at the window. `window.onerror` receives the message,
filename, line, column and thrown value. Returning true suppresses the embedder report.
Muted errors expose only "Script error.", an empty filename, zero coordinates and null.
Coordinates refer to the script source and default to zero when Boa supplies no position.
Exceptions thrown by DOM listeners and event handlers are reported the same way, right
away, and dispatch goes on with the next listener. Their filename and muted flag come
from the origin of the function's code (`lode-js` `origin.rs`): scripts and modules evaluated
under a known location are parsed with an opaque source path that indexes a per-context table,
so a function a muted script created stays muted when the page registers it, and a page
function stays the page's when a muted script registers it. Bound functions are followed to
their target, a `handleEvent` function is settled after the driver looked it up, natives keep
the registration's location (at `addEventListener` or the `on*` assignment; a content attribute
has the document's URL, muted only if a muted script set it with `setAttribute` or its handler
was first created while one ran; markup a muted script inserted with `innerHTML` is usually
materialized later with the page's origin, and the page can read that source anyway). Code
from `eval` or `Function` and proxies keep the registration's location until a muted script may
have made them, then they are muted. A listener whose origin is unknown is muted for the page
and reported in full only to the embedder. An `error` listener or `onerror` that throws while
the `ErrorEvent` is dispatched is reported only to the embedder (HTML's error reporting mode),
so it cannot recurse. Timers, animation frames, promise reactions, `queueMicrotask` and
`MutationObserver` callbacks follow the same rule; each microtask job runs under the origin of
its callback's code, and an exception that comes out of the checkpoint is reported under the
location of the job that threw (the page's own in full, a muted script's as `Script error.`).
Custom element reactions and layout observers delivered after layout and fetch completions run
with an unknown location. A content attribute that does not compile is reported at `window`
under the attribute's origin when a dispatch compiles it.

### Timers and the frame loop (`View::pump`)

`View::pump(now)` runs the page's loop (`crates/lodestone/src/script_loop.rs`; the model is in the
module docs of `crates/lode-js/src/event_loop.rs`). The loop's clock is the time since the page's
origin, the `now` of the first pump after the commit (monotonic; the wall clock is read once, for
`performance.timeOrigin`). One pump runs, inside the document lease: due tasks and timers (each
under the gate's limits and followed by its microtask checkpoint; at most 100 tasks or about 16 ms
of wall clock, the rest waits and `next_wakeup` is `now`), then one `requestAnimationFrame` frame
(at most 60 a second, only while callbacks are queued; a callback queued during a frame runs in
the next; a frame is cut off after the same 16 ms budget), then the rendering update, so a
timer's DOM change is painted by the same pump. `next_wakeup` carries the next timer and the next
frame. `View::render` never runs script and `View::stop` does not stop timers. Navigation drops
the loop with the page. `queueMicrotask` enqueues a promise job; `performance.now()` is the clock
rounded down to 100 microseconds. During a task it moves with the real time, in whole
milliseconds: schedulers such as React's stop after 5 ms by it. Timers are due against the time of
the pump. A page whose scripts read the time during the parse has its zero there and not at the
first pump. `performance.mark` and `measure` use that clock, support
named marks and numeric options, and expose snapshots via `getEntries`, `getEntriesByName`
and `getEntriesByType`. Clear entries with `clearMarks` and `clearMeasures`.
`crypto.getRandomValues` fills integer typed arrays via the OS. `crypto.randomUUID` creates
version 4 UUIDs. These globals are also available in standalone realms.
Unhandled rejections come from Boa's
`HostPromiseRejectionTracker` hook (`HostHooks::promise_rejection_tracker`): promises rejected
without a handler are remembered until a handler is added, and the ones left at the end of a task
(after its microtask checkpoint) become `ScriptError` "Uncaught (in promise) ...". A runaway timer
or frame callback (loop limit, deadline, microtask cap) ends scripting for the page like a
parse-time one. A microtask or promise callback runs on Boa's job path, so, as before, a single
callback is bounded by the loop limit but the deadline is only checked between jobs.

### Geometry and computed style (the page lease, J5)

`Element.getBoundingClientRect()` (a `DOMRect`) and `window.getComputedStyle(el, pseudo?)` (a
read-only `CSSStyleDeclaration` with resolved values) need layout, which the context cannot own.
The names by index (`style[0]`) are on one object between the declarations and their prototype.
Like the document lease, a second lease hands the context a `LayoutHost` (`LayoutSlot`, filled only
during a run; outside a run the queries throw `InvalidStateError`). A query swaps the real
document into the page, runs the view's own rendering update (`flush_page`, the same code `pump`
runs: restyle, relayout, no frame event) and answers from the fresh layout, so a script that writes
and reads sees its own writes. Reads of a clean page cost no relayout. Reads after writes are
bounded only by the script limits (one flush per read-after-write). While the page parses, scripts
get the partial document's layout (`ParseHost`) with the `<style>` and `<link>` sheets before the
parser's place (only the inline ones while a `<meta>` policy later in the source is still to
come); the result is cached until the document changes and then brought up to date like a page's,
and the page that is built in the end starts from its styles. The layouts of a parse have at most
4 000 000 nodes together (`MAX_PARSE_LAYOUT_NODES`, a small document counting as 1000), then
`QuotaExceededError`. Rects are viewport-relative (scroll applied, fixed boxes
unscrolled), include transforms (bounding box, non-invertible ones ignored), and are zeros for
boxless elements (`display: none`, `display: contents`, detached). Computed values cover shadows, layered
backgrounds and masks, grid tracks and placement, filters and clipping, font features, emphasis,
scroll and column properties, aspect ratios, generated content and counters. Named shorthands
include margin, padding, borders, background, font, flex and grid. The indexed property list
contains only longhands. A shorthand with incompatible components reads as the empty string.
Grid reports the computed track list, retaining fr units and auto repeats. Layout has no
per-track used-value list for CSSOM. Layers follow the lists retained by the cascade.
Grid area serialization stops at 1 MiB.

`getClientRects()` on elements and ranges returns a snapshot of up to 16,384
viewport-relative fragments. The iterable `DOMRectList` supports indexing,
`length` and `item()`. The individual `DOMRect` objects are mutable. Offset and client
metrics use untransformed layout. Element scroll offsets support both axes and clamp
to the layout scroll range. The top-level viewport scrolls vertically (`scrollX` is
zero). `scrollTo`, `scrollBy` and `scrollIntoView` honor the host's scroll behavior.
`scrollIntoView` reads its options once before moving any ancestor. The default container
is `all`. Choosing `nearest` stops after the first scroll container identified by layout.
Invalid behavior, alignment or container values throw a TypeError. `scrollIntoViewIfNeeded`
leaves an element in full view where it is. The host coalesces
`scroll` notifications per pump and delivers up to 128 changed containers per turn.

The top-level View samples `ResizeObserver` and `IntersectionObserver` after layout.
Content, border and device-pixel sizes come from the layout snapshot. Intersections use
axis-aligned bounds, intermediate overflow clips, the viewport or a same-document root,
one to four px or percentage margins and sorted thresholds. The two APIs share a budget
of 1024 active observers and 4096 observed pairs per realm. Each intersection observer has
at most 256 thresholds. Exceeding these caps throws `QuotaExceededError`. The host
samples before running callbacks and defers the next sample until a later pump.

### Events (J3)

`EventTarget` sits above `Node.prototype` (and is the prototype of `window`); it is constructible.
`addEventListener` takes `capture`, `once`, `passive` and `signal`, ignores duplicates
(same type, callback and capture) and accepts `handleEvent` objects. An already aborted
signal skips registration. An abort removes only the registrations attached to that
signal before its own abort event. Dependent signals run their steps after the source event.
Manual removal and once delivery release the slot. Signals keep at most 1,024 weak
registrations each. Synthetic events cannot trigger removal. See
`tests/compat/event-signals.js` for the shared Chromium test.
`removeEventListener` and `dispatchEvent` follow the DOM standard: capture from `window`
down, at target, bubble up (`window` is on the path of any attached node and of `document`,
except `load`), the listener list is cloned per target so removals during dispatch take effect
and additions do not, `once` listeners are removed before they run, `stopPropagation`,
`stopImmediatePropagation`, `preventDefault` (a no-op for non-cancelable events and inside
`passive` listeners), `cancelBubble` and `returnValue`, `composedPath`, and re-dispatching an event
that is being dispatched throws `InvalidStateError`. Event interfaces: `Event`, `CustomEvent`,
`UIEvent`, `MouseEvent`, `PointerEvent`, `WheelEvent`, `KeyboardEvent`, `FocusEvent`, `InputEvent`, `TransitionEvent` (constructors read their
dictionaries as WebIDL does and subclass through `new.target`). `isTrusted` is a prototype getter
(a deviation: it is an own, unforgeable property in browsers).

Listeners live in a host-side store keyed by `NodeId` (a node's wrapper may be collected and made
again; the listeners stay) and are traced by the collector; a store entry is dropped when the
host frees the node. The dispatch loop is a small JavaScript driver, so every listener is called
from bytecode and runs under the loop limits, recursion limit and deadline of the evaluation that
started it; the host starts it through `JsContext::dispatch_event`, which does nothing (and
creates no wrapper) when no listener or handler attribute is on the event's path. `on*`
properties and content attributes (`pointerdown`, `pointerup`, `pointermove`, `dblclick`,
`contextmenu`, `wheel`, `focusin`, `focusout`, `click`, `mousedown`, `mouseup`, `mousemove`, `keydown`,
`keyup`, `focus`, `blur`, `submit`, `reset`, `load`; `<body>` reflects `onload`, `onfocus`,
`onblur` to `window`) are listeners of a special kind that keep their place in registration
order; an attribute compiles on first dispatch or read as `function (event) { ... }` and
`return false` cancels. Caps and the CSP rule are in SECURITY_MODEL.md. Known limits: a listener
that captures the detached node it is registered on keeps both until the context is dropped;
`timeStamp` is on the clock of `performance.now()`.

`lodestone` turns input into events (see `crates/lodestone/src/dom_events.rs` for the table):
`pointerdown`, `pointerup`, `pointermove`, `mousedown`, `mouseup`, `click`, `dblclick`, `mousemove`,
`contextmenu`, `wheel`, `keydown`, `keyup`, `focus`, `blur`, `focusin`, `focusout`, `submit`,
`reset`, `DOMContentLoaded` and `load`, and `preventDefault` cancels the engine's own action
(link following, toggles, form submission and reset, focus on press, the text of a key). The
`click` of a checkbox is dispatched before it toggles and a canceled click leaves it as it was.

The host reports one primary mouse pointer. Offsets use the hit box, including text
fragments, and page coordinates include the receiving document's scroll. Keyboard
repeat follows key-down and key-up input. See “Pointer, IME and selection” for composition input.
Canceling `wheel` prevents scroll chaining, and canceling `contextmenu` suppresses
the embedder's menu request.

### Inline CSS declarations

`element.style` is a live `CSSStyleDeclaration` over the attribute. Both `cssText`
and property edits use the `lode-css` declaration parser. The object exposes the
specified declarations, including custom properties, priorities and shorthands as
written. It does not synthesize shorthands from longhands. Attribute mutations
follow the usual observer and restyle path. Computed styles remain read-only.

### Form control properties

`HTMLInputElement` and `HTMLTextAreaElement` expose `value` and `defaultValue`.
Inputs also expose `checked` and `defaultChecked`. The current values use the same
state as editing, painting and submission. A reset restores the defaults. Assigning a value
does not dispatch events. A file input can only be cleared. Text fields and textareas keep
at most 524,288 characters, just like edits through the input API.

### Element interfaces

Every HTML and SVG element has the interface its specification names. The plain reflecting
attributes are one table (`crates/lode-js/src/dom/idl.rs`); members with behavior of their own stay
in the module that owns it. Interface prototypes carry `Symbol.toStringTag`: without it
`Object.prototype.toString.call(element)` is `[object Object]`, and libraries take elements for
plain objects. The members of `window` and `document` that say the same for every page are in
`legacy.rs`.

`innerText` reads the text as rendered (`crates/lodestone/src/inner_text.rs`); an element that is
not rendered, and every element in a frame, gives its `textContent`. `outerText` reads the same
and puts its text in the place of the element. `document.write()` works for the script the
parser waits for, in the page and in frames, and for a document that `document.open()` opened, as
does writing to a loaded frame (`written.rs`); elsewhere it does nothing.

### HTML from script

`Element.innerHTML`, `outerHTML` and `insertAdjacentHTML` use the fragment parser with the
element's context and no script hook. `insertAdjacentElement` moves an existing element and
`insertAdjacentText` inserts literal text. `DOMParser.parseFromString(input, "text/html")`
returns a separate inert document. Its nodes support the tree and query methods, including
`ownerDocument`, `document.body` and `document.head`. An insertion adopts a
node of another document, and the children of its fragment, as `adoptNode` does; the scripts of a
parsed document stay inert. Layout in such a document remains unsupported.

Event listeners and handlers work in every document that script made, and go with a node that moves
to another document. There is no window on the event path there, and no handler content attribute
runs: `onclick` is `null` until the element is in a document with a window, and the handlers a
`body` has for its window do nothing. The listeners are part of the node's wrapper, not of the
document's table: a created document lives as long as script refers to it or into it, and a listener
that refers to its own document does not change that.

### Navigation and forms

`form.elements`, `select.options` and control `labels` are live. Controls expose their
form owner. `form.reset()` dispatches a cancelable event and restores the default state.
Selectedness is separate from the `selected` attribute. The selection API converts UTF-16
indices to the character offsets used by the editor. An offset inside a surrogate pair
snaps to the preceding character boundary, including for range replacement. Direction lives
with the editor anchor and clears on a new value or reset. Repeating a selection does not
queue another notification. `focus()` and `blur()` update document focus.
The View emits bubbling `input` events for edits. Text controls commit on blur or
single-line Enter, while toggles, selects and sliders commit each change. Assigning a
value in script is silent.

The active top-level document and window share a `Location` object. `href`, `assign`,
`replace`, `reload` and the `hash`, `pathname` and `search` setters schedule work on the
view. The remaining URL parts are read-only. `document.location` is null on inert documents.
The host validates URL rewrites for `history.pushState` and `replaceState`. These update the
script-visible URL, length and state immediately without dispatching events. Same-document
back/forward traversal restores the stored state and fires `popstate` before any `hashchange`.
The events are trusted `Event` objects with the relevant extra fields. Cross-document
traversal rebuilds the page. A new realm sees the restored state during parsing.
`history.scrollRestoration` can be `auto` or `manual` per entry.

The state copier handles null, undefined, booleans, numbers, strings, arrays and ordinary
objects with enumerable string data properties. It preserves cycles and repeated references.
Accessors, functions, symbols as values, BigInt, DOM nodes and exotic objects are rejected.
See the limits in [the security model](../SECURITY_MODEL.md).

`HTMLFormElement.requestSubmit(button)` validates the submitter and fires a cancellable
`submit` event with `submitter` synchronously. `submit()` skips that event. Successful
controls and submitter overrides are captured before returning to the caller. The latest
queued request runs on the next pump. `stop()` or a newer embedder navigation cancels it.
Interactive validation runs before the submit event.

### Web storage

`localStorage` and `sessionStorage` implement `length`, `key`, `getItem`, `setItem`,
`removeItem` and `clear`, including named reads, writes, deletion and enumeration.
Names on the prototype remain accessible through `getItem`. A `storage` event
tells the other documents of the view that share the storage of a change.
String keys and values preserve UTF-16 code units. An optional `StorageBackend` provides
local persistence. Private storage and session storage stay in memory.
`document.cookie` reads and writes through the transport's `CookieJar`. The host checks
the active page's origin and uses its current URL, including same-document URL changes.

### Script Fetch

`fetch(urlOrRequest, init)` returns a promise. `Request` accepts a URL or another request,
method, mode, credentials, headers, an abort signal and a string, `URLSearchParams`,
`FormData`, `Blob`, `File`, `ArrayBuffer`, typed array or `DataView` body. Fetch and
XHR copy the source view's byte range and leave untyped bytes without an inferred MIME type.
The core entry for multipart text and file parts is `lode_js::dom::fetch::encode_form_data`.
A plain Blob part has the default filename `blob`. A filename argument overrides the name of
a Blob or File part. The script Fetch host refuses any body over 16 MiB (the limit of a `Blob`, for uploads) before transport.
Constructing a `Request` is local. For example, a script can parse its own form data
with `new Request("about:blank", {method:"LADIDA", body:params}).formData()`.
The local guard accepts HTTP method tokens other than CONNECT, TRACE and TRACK,
with the additional method restriction for no-cors. It rejects credentials in URLs,
invalid options, invalid ByteString headers and bodies on GET or HEAD.
The host filters reserved headers both at construction and on later edits.

Script requests have both navigation flags set to false. RequestInit validates
`window` (null or absent), `priority`, `cache` and `redirect` before taking a body.
Clones and derived requests retain the cache and redirect values. Only
`same-origin` requests can specify `only-if-cached`. The current host cannot serve
cache-only requests, so that setting rejects with TypeError before dispatch.
Error mode sets the existing network redirect limit to zero. An ordinary
response can succeed and no redirect is followed. Manual mode ends at the first
redirect, once it has passed the CORS check, with a response of the type
`opaqueredirect`: status 0, no headers and no body, and the URL that was asked
for, never the target. A no-cors request to another origin cannot have either
mode.
Other cache values and priority hints do not change the host's caching or
scheduling.

Sending still requires GET, HEAD, POST, PUT, PATCH or DELETE and transport-safe
ASCII headers. Fetch validates before moving or reading a request stream, and the
host checks the final request before it queues anything. The same applies to a
cloned request and to headers or options supplied at fetch time.
`Headers` accepts records and pairs,
sorts and combines names for iteration, and makes received headers immutable.
`Request` and `Response` support `clone`, `bodyUsed`, `text`, `json`, `bytes`, `blob`,
`arrayBuffer` and `formData`. The last reads URL-encoded pairs or a flat CRLF-delimited
multipart form starting with a boundary line. It preserves duplicate names, UTF-8 text
and binary files in entry order. File parts with no type default to `text/plain`.
Malformed multipart data, missing or unsupported media types and oversized form bodies
reject with `TypeError`. Form parsing does not enable multipart navigation.
A consumed buffered body keeps a closed, disturbed stream, even on first access after
reading. Local buffered reads leave it unlocked. A null body still has no stream.
An explicit replacement body can be supplied for a request with a locked or used
body. An attempt to inherit that body fails before transport.
For a usable body, `new Request(original)` moves the existing stream to the new request.
The original exposes a distinct locked, disturbed stream. Fetch also locks any saved view
of the uploaded buffer. A clone keeps two independently readable bodies.
Readable stream iterators serialize `next()` and `return()`. Returning waits for earlier
reads, starts cancellation unless `preventCancel` is set and releases the reader before
waiting for cancellation to settle.
Constructed responses support `Response.json`, `Response.redirect` and `Response.error`.
An HTTP error status resolves normally. A network or access failure rejects with TypeError.

Requests use the view's HTTP(S) transport and worker pool, including in immediate mode.
A worker wakes the view when a result arrives. Each completion runs inside the document
lease as a bounded task and drains microtasks. `AbortController`, `AbortSignal.abort` and
`AbortSignal.timeout` support cancellation, the abort event, `reason` and `throwIfAborted`.
The embedding page must have a web origin. See the [security model](../SECURITY_MODEL.md)
for limits. Network response streams read the filtered, buffered body. Scripts can also
construct a local `Response` from an unused `ReadableStream`. Fetch readers require
Uint8Array chunks and apply the same limits as half-duplex uploads. Cloning tees the
stream and gives each branch independent bytes. Service workers remain unsupported.

`XMLHttpRequest` supports asynchronous requests with every response type (text, JSON,
`arraybuffer`, `blob`, `document`), `responseXML` and `overrideMimeType()` through the same Fetch
host. The text uses the charset of the final MIME type.
`open()` rejects malformed method tokens and unparseable URLs with a `SyntaxError`
DOMException and rejects CONNECT, TRACE and TRACK with `SecurityError`. Argument
conversions and validation precede replacement of the current request. The optional
username and password undergo Web IDL conversion but do not supply credentials.
The host still enforces the same method, URL and header restrictions as Fetch.
It dispatches `readystatechange` and `ProgressEvent` for `loadstart`, `progress`, `load`,
`error`, `timeout`, `abort` and `loadend`. Once the final response passed its checks the
host reports the filtered head (`HEADERS_RECEIVED`, status and headers readable) and then
body byte counts (`LOADING`, `progress`) at most every 50 ms and 64 times per request; the
last `progress`, `load` and `loadend` carry the buffered byte count. A valid positive
exposed Content-Length supplies the total. `xhr.upload` (`XMLHttpRequestUpload`, with
`XMLHttpRequestEventTarget` as the shared base, neither constructible) gets `loadstart`,
then `progress`, `load` and `loadend` with the body's byte length when the response is
accepted, or the error, `abort` or `timeout` event and `loadend` with 0 and 0. A listener
on it at `send()` forces a CORS preflight for cross-origin requests (see
`docs/SECURITY_MODEL.md`). The transport sends the body in one call, so there is no
per-chunk upload progress. `open(method, url, false)` throws `NotSupportedError`. The
transport returns a status code only, so `statusText` uses a conventional phrase for
common codes and otherwise an empty string. Bodies are buffered before delivery.

### Modules

#### JavaScript modules, part 32

The [Chromium comparison](../ENGINE_TESTING.md) covers import maps, computed imports,
JSON modules, CSS modules and rejection of incorrect types.

`<script type=module>` runs on HTTP(S) pages (`crates/lode-js/src/modules.rs`,
`crates/lodestone/src/script_modules.rs`). The engine never fetches and never touches the
filesystem: both standalone contexts and page event loops use `WebModuleLoader`, which only
looks up sources the host added. Without a resolver every import is a `TypeError`.

The host fetches each static graph before any of it runs. It scans imports and re-exports,
resolves them and fetches new dependencies. A module fetch is a CORS request for a script
with the root's nonce, credentials mode (`same-origin` unless `crossorigin=use-credentials`)
and referrer policy. The page's CSP and resource policy apply to every module and every
redirect. The response must have the expected MIME type. `integrity` applies to the root.
Graphs share a module map keyed by type and URL without the fragment.

- `<link rel=modulepreload>` hints fetch the root through the module loader. The parser
  reports hints as it encounters them. Links created with `document.createElement('link')`
  are eligible once, when connected with a URL and the matching relation. Fragment markup stays inert.
  Each eligible link gets `load` or `error`. Links neither evaluate code nor freeze the import map.
  A matching script or import can share an in-flight or completed fetch. Dependencies resolve
  when a script uses the source. Changing the CSP, nonce, credentials, document, referrer policy
  or integrity metadata requires a separate fetch. Up to 256 hints share the module fetch limits.
- Parser-inserted modules without `async` are deferred and run in document order together with
  classic `defer` scripts, before `DOMContentLoaded`. `async` modules and modules inserted by
  script run when their graph is ready. Inline modules resolve against the document base URL.
- A static import that fails to fetch fails the graph: `error` fires at the script element and
  nothing runs. A failed dynamic import only rejects that `import()` with `TypeError`. A syntax
  error, a link error or a throw is a `ScriptError`; an external root still gets `load`.
- A classic script or module can use `import(expr, options)`. A missing source starts a
  fetch when the expression runs, including for string literals. Relative imports in
  modules use the response URL. Visible external HTTP(S) classic scripts use their source
  URL. Other classic imports use the document base and default credentials.
- HTTP(S) and the document's own live `blob:` URLs can load. `data:` and `file:` reject.
- `import.meta.url` and `import.meta.resolve()` work. `document.currentScript` is null.
- Inline import maps merge in order. Each uses its own base. Duplicate keys, blocked keys and
  already resolved specifiers keep their earlier meaning, including within matching scopes.
  External maps fire `error` and invalid maps report a script error. See the
  [security model](../SECURITY_MODEL.md) for the aggregate limits.
- A JavaScript MIME type is required without attributes. With `with { type: "json" }`,
  JSON or a +json response supplies one default export. With `with { type: "css" }`,
  a text/css response supplies a constructed CSSStyleSheet for adoptedStyleSheets.
  The sheet parser skips @import. Adoption uses the existing document-relative CSS URL
  handling. No automatic application or separate stylesheet fetch occurs.
- The host fetches up to 1024 modules per page with 16 in flight. Per-source requests are
  bounded at 256. The page script byte budget and 10 s fetch timeout apply. Deferred
  graphs share one 10 s wait budget per page.
- A classic script with `nomodule` does not run. Module workers: see [Dedicated workers](DEDICATED_WORKERS.md).
  Top-level await on a timer finishes in a later task.

Module bodies run under the loop-iteration, recursion and stack limits of classic scripts and
count against the page's script count, bytes and time; the wall-clock deadline is checked
between promise jobs. A runaway module ends scripting for the page. Import jobs share the capped microtask FIFO.
A waiting job releases the page context until the host signals its completion. It resumes
in a new task under a document lease and the same deadline and job limits.

### Encoding, URLs and console output

Standalone and page contexts expose `atob` and `btoa` for byte strings, `TextEncoder`
(UTF-8 including `encodeInto`), and streaming `TextDecoder` for the HTML encodings other
than replacement. The decoder accepts buffers and views, respects offsets and supports
`fatal` and `ignoreBOM`. `URL` uses the URL crate's web setters. Its `searchParams`
object stays live across changes to `search` and `href`. Opaque paths preserve a
final space before a query or fragment as `%20`. Non-special hostless paths retain
their leading empty segments when assigning a host. The `/.` disambiguator appears
only in serialization. File URLs preserve leading empty path segments and inherit
the base host until a new authority is given. Only an initial file drive letter
is protected from parent segments, and its vertical bar becomes a colon.
The string API preserves ASCII domain labels beginning with `xn--` even when
they would fail a Unicode round trip. Non-ASCII names retain IDNA validation.
These rules also apply to URL inputs for `URLPattern` and the `href` getters of
HTML anchors and areas. Reading a link leaves the content attribute alone. In
links, HTTP, HTTPS, FTP and file queries use the document's output encoding.
Unencodable characters become percent-escaped numeric references. Fragments and
the URL constructor always use UTF-8. No binding here starts a load. Fetch and
navigation still parse and authorize the serialized input independently.
`URLSearchParams` preserves duplicates in sequences and sorts stably by UTF-16 name.
Record keys that coincide after USVString conversion share the first position and
use the last value. Iterators check their receiver at creation, follow mutations
until exhaustion and stay done after later appends. `structuredClone` shares the history and
message graph copier for primitives including BigInt, arrays, plain objects, boxed
primitives, Map, Set, Date, RegExp, Error types, ArrayBuffer and its typed and
DataView views, Blob and File. Cycles and shared buffers survive. Functions,
accessors, symbols, DOM nodes, proxies and transfers are outside this subset.

The optional console implements `log`, `info`, `warn`, `error`, `debug`, `assert`,
`count`, `countReset`, `time`, `timeEnd`, `group`, `groupCollapsed` and `groupEnd`.
The text sink consumes `%c` without styling, handles `%s %d %i %f %o %O` and `%%`,
and indents groups. Object previews are shallow. The sink receives the same `ViewEvent`
levels as before. See `tests/web_globals.rs`, `src/console.rs` and the View scripting tests.

### DOM traversal, mutation and document lifecycle

The DOM exposes `hasAttribute`, `toggleAttribute`, `getAttributeNames` and a live
`NamedNodeMap` with read-only indices and names. `removeNamedItem` and
`removeNamedItemNS` return the detached attribute or throw `NotFoundError`.
`removeAttributeNode` requires the attached object itself. `removeAttributeNS`
does nothing for an absent attribute and requires no attribute wrapper.
The two `getAttributeNode` methods, map lookups and XPath share
a weak cache of up to 1,024 live, attached wrappers per element. Only an embedder can
supply more attributes. Creating a wrapper over this limit throws `QuotaExceededError`
until a slot is freed. Existing objects and ordinary string reads still work.
A live wrapper owns a removal handle. The arena only stores weak slots,
at most one per attribute on the element. Removal transfers the final string to that handle, even for host
changes with mutation recording off. Reusing the name creates a distinct Attr.
Writes to `Attr.value`, `nodeValue` and `textContent` update that same object. When
attached, the write uses the same Trusted Types checks and mutation path as
`setAttribute`. After removal it updates only the detached object. All writes keep
the 1 MiB attribute value limit. The two nullable Node setters map null and
undefined to the empty string. `Attr.value` converts them to strings.
Adoption retargets attached attributes only. Detached attributes retain the
document they belonged to at removal. A weak table shares identical namespace
strings between live wrappers. `hasChildNodes` uses the visible child
list and `hasAttributes` checks the element itself. An Attr is its own root,
has an empty child list and does not belong to the owner's subtree.
`compareDocumentPosition` uses the owner and attribute order where available.
A detached attribute uses a stable order within the realm. `isEqualNode` compares
its namespace, local name and value without reading page-defined properties.

Qualified attribute reads, writes and removals fold ASCII case on HTML
elements. XML and foreign elements preserve case, so `viewBox` and
`viewbox` can coexist. Updating an existing qualified name preserves its
prefix. A newly created attribute with a literal colon has no namespace.
The host's existing case-insensitive lookup and mutation methods are unchanged.

Namespace-aware lookups, including
`hasAttributeNS` and `getNamedItemNS`, match the local name exactly and use the same
namespace resolver as `getAttributeNS`. Indexed map access and iteration read the
current attribute order. `Object.keys` lists the indices. `Reflect.ownKeys` also
lists visible attribute names in their original spelling. These names are
non-enumerable and cannot shadow prototype members. `getNamedItem` still finds
a shadowed attribute and folds ASCII case on HTML elements. `getElementsByTagNameNS` on documents and elements returns
a live HTMLCollection in tree order. It reads namespaces as `namespaceURI` does,
compares local names case-sensitively even in HTML and accepts a wildcard for
either argument. `children` and `childNodes` are live collections. HTMLCollection
and NodeList iterators read each position when advanced. A change to a live
collection affects the next step while static query results keep their membership. `forEach` uses the initial length
and visits the positions that still exist. `Object.keys`, `for...in` and property
descriptors reflect the current indices of NodeList, HTMLCollection, form controls and
option lists. Only the option collection permits indexed writes. An index is a
virtual property, so the collections reject `preventExtensions`.
HTMLCollection also exposes the first match for a nonempty ID or HTML
`name` in collection order. Indices and existing properties take precedence.
Use `namedItem` for names such as `length` or `item`. Visible names appear as
read-only, non-enumerable own properties after the indices. Enumerating
all keys is subject to the 16 MiB name budget in SECURITY_MODEL.md. Named lookups do not
apply to NodeList or RadioNodeList. Parent, child and
sibling navigation, `contains`, `matches` and `closest` work on detached trees too.
Selector matching shares the cascade matcher and its work budgets. `:scope` stays
bound to the starting element throughout `closest`.

`append`, `prepend`, `before`, `after`, `replaceWith` and `replaceChildren` accept nodes
and strings. After argument conversion, a detached sibling operation returns without
adopting any inputs. Mixed-document batches check cycles, document order, depth,
node count and transfer sizes before moving foreign children. Repeated nodes occupy
their last position in the batch. Inserting a `DocumentFragment` moves
its children and empties the fragment. `template.content` is a separate tree for
traversal, selectors, text and observation. `cloneNode` copies structure and attributes
without event listeners. Document clones are inert. `normalize` merges adjacent text
and removes empty text nodes.

`document.title` reads and writes the HTML title. `forms`, `images`, `links`, `scripts`
and `getElementsByName` are live. `readyState` changes to `interactive` before deferred
scripts and to `complete` before `load`. Both transitions fire `readystatechange`.
`URL` follows session history, `characterSet` uses the loader's encoding and `compatMode`
uses the parser's mode. `activeElement` falls back to the body or root in active documents.
`hasFocus()` follows the document's focused node. The host has no window visibility
input, so active documents are visible and inert documents hidden. See `tests/traversal.rs`
and the View scripting tests.

### Attribute reflection, observation and viewport changes

`id` and `className` reflect element attributes. HTML elements also expose `hidden`,
`title`, `lang`, `dir`, `tabIndex` and `dataset`. Retained `classList` and `dataset`
objects read the current attributes. Their writes use the same path as `setAttribute`
and `removeAttribute`, so styling and script see the same changes.
The `classList`, `relList` and output `htmlFor` iterators read each position
on demand. `forEach` stops at the original length and skips missing indices.
A document can reuse one set of up to 4,096 unique tokens from an attribute
of at most 1 MiB. The key includes the node ID, attribute and tree revision.
Longer host values are parsed without caching. More than 4,096 tokens still
raise `RangeError`.

`MutationObserver` records child changes, attributes and character data, including
subtree observation, attribute filters and optional old values. `CharacterData.data`
and `textContent` both participate. The document records ancestry and adjacent siblings
when a change happens. This queue drains separately from style invalidation. An observer
can consume its records synchronously with `takeRecords()` or drop them with `disconnect()`.
Otherwise the first pending records queue a microtask. Within a realm, `adoptNode`
queues the source removal before transferring the nodes. An observer follows its target
into the new document. Subtree observers on the old parent keep tracking a removed root
until delivery. The 1024 removed-root limit per registration spans all documents.
Host edits reach the next script
checkpoint or `View::pump`. Excess records are dropped at the limits in `SECURITY_MODEL.md`.

`matchMedia` uses the same media conditions as CSS, including resolution and the CSS
dimensions of each frame. `MediaQueryList.media` exposes the trimmed query text.
`matches`, `innerWidth`, `innerHeight` and `devicePixelRatio` reflect the current viewport.
The next pump reports a window `resize` for changed dimensions, then a `MediaQueryListEvent`
for each subscribed query whose truth value changed. Both `onchange` and the legacy
`addListener` / `removeListener` work alongside `addEventListener`. See the `reflection`,
`observers`, `media` and View scripting tests.

### Navigation identity and DOM positions

`navigator.userAgent` and `appVersion` use the network default (`Lodestone`).
`appName` is `Netscape`, `vendor` and `platform` are empty, `language` is `en-US`,
`languages` is the frozen list `["en-US","en"]`, `hardwareConcurrency` is 2,
`maxTouchPoints` is 0, `onLine` is true and `cookieEnabled` and `webdriver` are
false. These are compatibility values independent of the host. A document gets
`pageshow` after load and `pagehide` on replacement, with `persisted` false.

A node iterator follows removals and cross-document adoption of its root.
Each document has 256 live iterator slots and a separate 256 live range slots.
An attribute can hold a live range at offset zero. It is its own root and has
no children. The range keeps its slot and has no painted extent. Static ranges
reject attribute and doctype endpoints with `InvalidNodeTypeError`.
Adoption reserves every required iterator slot before copying any node. If the
destination is full it throws `QuotaExceededError` without detaching the source.
Importing a copy takes no iterator slots. If a filter removes a candidate it
accepts, the caller gets that node and the iterator keeps its repaired position.
A walker keeps its current node. Ranges follow
DOM mutations and report text rects using layout glyph boundaries. Offsets count
UTF-16 units. The scalar string representation replaces isolated surrogates.
The single script selection is independent of the View's painted user selection.
Script selections are not painted.

### Binary files

`Blob` and `File` copy input bytes and return fresh output buffers. Each
object can contain 16 MiB from up to 4096 parts. Slices count toward the
64 MiB per-context total until collection. `FileReader` completes at a
microtask checkpoint with one progress sample per successful buffered read.
`readAsText` uses the existing TextDecoder. A UTF-8 or UTF-16 byte order mark
wins over the explicit encoding label, then a Blob charset and finally UTF-8.
`readAsBinaryString` returns one code unit per byte. `Response.blob()` uses
only bytes and Content-Type visible to Fetch. Binary request bodies go through
the Fetch host, including multipart file parts.

`URL.createObjectURL(blob)` copies the blob's bytes and type into the document's
`blob:` URL store in the core (`lode_net::blob`, one store per document, owned by
its script Fetch host) and returns `blob:<origin>/<uuid>`; `URL.revokeObjectURL`
removes it. A document with an opaque origin (a sandboxed frame, HTML loaded with
an opaque origin) gets `SecurityError`; over the store's caps, `QuotaExceededError`.
`MediaSource` objects are not accepted (`TypeError`). The URLs work in `fetch`
and `XMLHttpRequest` (GET only; a network error once revoked, even for a request
already queued), in `<img>` and in CSS images, in classic and module scripts
(and imports), stylesheets (and `@import`), `@font-face` and `FontFace` sources and
`<iframe src>` of the document that created them, each under its CSP directive with an
explicit `blob:` source (see "`blob:` URLs" in `docs/SECURITY_MODEL.md`). Downloads and
navigation of the view refuse them. Classic dedicated workers resolve them
through the same store under the worker CSP fallback chain, and also run same-origin
network scripts, with `fetch`, timers, ports and `importScripts`. See
[Dedicated workers](DEDICATED_WORKERS.md) for admission, scheduling and quotas. Other documents, including same-origin frames, do not see a
document's URLs; a frame's loads use the frame's own store. An image decoded from the document's own store is origin-clean for a canvas of that
document, also after the URL is revoked.

### Hit testing and idle work

The document's point queries use CSS viewport pixels and the paint hit map,
including clipping, transforms, scroll and `pointer-events`. Idle work runs
after the top-level View's rendering update. At most 128 callbacks wait for
the remaining part of a 16.666 ms frame. Expired callbacks receive a zero
budget. A callback queued by another waits for a later pump.

### Autonomous custom elements

`customElements` supports `define`, `get`, `getName`, `whenDefined` and
`upgrade`. Existing connected elements are upgraded in tree order. DOM
operations deliver reactions synchronously after releasing document borrows.
Parser-created elements are upgraded at the next script or event checkpoint.
Successful construction updates `:defined`. The registry retains the wrapper
of each attempted upgrade for this realm's lifetime, including failed attempts.
Customized built-ins (`is=`) are unsupported.

### Shadow DOM

`lode-dom` keeps a shadow root as the hidden first child of its host
(`shadow.rs`), so walks over the arena tree reach shadow trees. The bindings
hide that link: a root is not in `childNodes`, its `parentNode` is null and
selectors, `getElementById` and ranges stay in one tree. Style inheritance,
layout, painting, input and focus order read the flat tree instead, where a
host has the children of its root and a slot has the nodes assigned to it. A
child that no slot takes has no computed style.

- The parser makes a root of `<template shadowrootmode>`. `innerHTML`,
  `insertAdjacentHTML` and `DOMParser` keep the template as an element, and
  `setHTMLUnsafe` and `parseHTMLUnsafe` make roots. `getHTML` writes the roots
  that its options name.
- Events are retargeted per tree. `composedPath()` leaves out closed trees that
  the listener is outside of. `slotchange` runs as a microtask.
- `offsetParent` never returns a box in a shadow tree the element is outside of.
- `lode-css` has one rule index per distinct list of sheets (`trees.rs`), so
  the many roots of one component share it. Constructed sheets are kept once
  per document: at most 4096 sheets and 16 MiB of text. All lists together hold
  at most 65,536 sheets, and one `exportparts` at most 256 names.
- An incremental restyle follows the flat tree. A changed slot assignment
  restyles everything below the host. The `restyle` and `relayout` fuzz targets
  compare it with a full cascade and a layout from scratch.

Missing: scoped custom element registries.

### Simple dialogs

The host receives `ViewEvent::SimpleDialog`. Alert and print return undefined,
confirm returns false and prompt returns null. No native UI blocks the script.

### Dialogs and popovers

A modal dialog and its `::backdrop` use the top layer. Escape requests a
cancelable close. A dialog form closes its ancestor without navigation.
Auto popovers support nested invokers and light dismissal. Hint popovers can open above an auto popover. Anchor positioning is unsupported. Toggle and close
events run synchronously in this implementation.

### Buffered streams

Default streams support queuing strategies, piping, transforms, tee, async
iteration and incremental text encoding and decoding. Transforms wait for
read demand by default. `pipeTo` accepts an abort signal and releases its
locks on cancellation, including while awaiting the first read. `Blob.stream()`
copies up to 1 MiB per pull from immutable storage. `Blob.textStream()`
decodes up to 64 KiB of input per pull as UTF-8 regardless of the declared
charset. Each text stream has its own decoder. `Response.body` reads
buffered data. Network delivery remains
a complete, filtered Fetch response. Incremental network transport remains unsupported.

### Canvas 2D

`HTMLCanvasElement` owns a transparent 300 × 150 bitmap by default. The bitmap is painted
as replaced content while scripting is enabled; while it is disabled the element is not
replaced and its children are laid out as fallback content (HTML §4.12.5). Its intrinsic size
is the `width` / `height` attribute pair parsed as non-negative integers (default 300 × 150).
Changing either dimension resets the bitmap, drawing state, current
path and origin-clean flag, even when setting the same dimension. `getContext("2d")`
supports transforms, save/restore, rectangles, paths, clipping, dashed strokes, solid CSS
colours, linear and radial gradients and global alpha. Curved arcs are tessellated.
Every `globalCompositeOperation` is supported; a shadow is composited together with what casts
it. Scaled images are smoothed (`imageSmoothingEnabled`, bilinear, halved first when they get
much smaller; the three qualities are the same). Text uses `lode-text` outlines in
the fonts of the document, web fonts included (using one loads it). `font` is parsed as the CSS
shorthand; relative sizes refer to the initial 10px, not to the style of the element. `drawImage` accepts loaded page images and canvas bitmaps. Pixel reads
and writes use unpremultiplied RGBA. `toDataURL` encodes PNG.

The drawing state is in `canvas.js`. Paths and clips are native (`dom/canvas/path.rs`), and a
command that only fills, strokes or clears passes its few numbers to the painter as arguments.
What few commands have (gradients, patterns, dashes, text, shadows, filters) goes along as JSON.
The painter keeps the mask of the last clip and the last colour it parsed.

A successful CORS load, a same-origin image throughout its redirect chain, a `data:` image
or an image decoded from the document's own `blob:` store can be read back. Other image draws propagate taint, including canvas-to-canvas copies. Reading a
tainted bitmap through `getImageData` or `toDataURL` throws `SecurityError`. Clearing or
overwriting pixels does not restore permission.

### CSS Font Loading

`document.fonts` is a `FontFaceSet` for the document's applicable `@font-face` rules
and script additions. The set supports iteration, `add`, `has`, `delete`, `clear`,
`check`, `load`, `status`, `ready` and loading events. CSS-connected faces cannot be
removed by script. `FontFace` accepts a source list or a copy of an ArrayBuffer or
view. For a view the native registry checks the byte offset, length and existing
font budgets before copying just the requested slice. Binary sources start loading
on construction. Concurrent set loads share per-face completion from the registry
and return their own ordered lists. Calling `load` on a detached
face works without making it selectable. Adding or removing a loaded face updates
the next layout and keeps existing display-list font IDs valid.

The loader reports completion after a rendering update. `ready` resolves after layout
even when a face failed. Individual failures reject `loaded` and `load()`. Font
queries support common size and family shorthands, style, weight and Unicode ranges.
Descriptor properties are read-only in this implementation. The existing font
loader's limits on supported formats, local sources and font selection still apply.

### Pointer boundaries

Boundary events use the previous hit and its inclusive ancestors. The view rechecks the
last pointer position after rendering, also when a stationary mouse crosses a moved
element. Enter and leave do not bubble. Related targets stay inside the same document.
Canceling a middle-button `auxclick` prevents default link activation.

### Validation and form-associated elements

`ValidityState` is live. A checked control receives a cancelable `invalid` event
on failure. Interactive submission honors `novalidate` and `formnovalidate`.
The first unsuppressed error gets focus and a `ValidationMessage` report.
Direct `form.submit()` skips validation. Patterns use the regex-lite subset,
with full-string matching. Time and date controls retain their text-field behavior.

`static formAssociated` opts an autonomous element into form ownership, validation,
reset and disabled callbacks. `attachInternals()` also exposes `states` for `:state()`.
Cross-document adoption moves validation errors, interaction flags, custom
states and form association, including submitted entries. Before detaching
the subtree, the destination checks its existing limits of 4,096 nodes per
registry (errors, custom states and associations) and 1 MiB of custom entry
data (UTF-8 strings plus 16 bytes per entry). A transfer that would exceed
a limit throws QuotaExceededError. Importing markup copies none of this state.

FormData retains files and form entry lists use the filename for text encodings.
The navigation host still disallows multipart submissions. Same-document
history traversal calls `formStateRestoreCallback` for connected controls with
saved state. Private FormData snapshots preserve repeated names and files even
if the page changes the constructor, iterator or append method. No control
state moves between document contexts. `CustomStateSet` implements the setlike
interface over a private set. Its mutations go through the native state quota.

### Editing, data transfer and host permissions

With scripting enabled, the top document edits contenteditable hosts and designMode using
the live selection. Click, drag, Shift, arrows, Home and End work on rendered text and logical
lines. The caret and selection are painted. Backspace, Delete, Enter and inserted text run
cancelable beforeinput followed by input on success. execCommand supports insertText, delete,
forwardDelete, insertParagraph, insertLineBreak, selectAll, defaultParagraphSeparator (div or p),
italic (a temporary typing style at a collapsed caret) and host-mediated copy. It returns false
for other commands. Line breaks follow the caret's computed white-space: a line feed where
white-space-collapse keeps segment breaks, else `<br>`, with a trailing break when at the end of
the block. insertParagraph and insertText of a line feed split the nearest p/div/li or the block
editing host (cloning its attributes and inline ancestors, wrapping an inline paragraph in a div);
an inline or inline-block host inserts a line break instead, and plaintext-only inserts a newline.
The host displays preedit text. There is no rich text toolbar, italic on a selected range, or undo.

Send InputEvent::Paste for an explicit paste, or Text immediately after Ctrl/Meta+V. Copy, cut
and paste use string DataTransfer items. CopyRequested remains the host output. Within the page
a primary pointer drag starts at four CSS pixels. Cancel dragover to accept a drop. Only dragstart
can add strings and files to the drag and only drop can read them after that.
DataTransfer.items preserves mixed insertion order. clearData removes text,
while items.clear removes files as well. The files getter returns a FileList
snapshot that an input can accept. Closing the dispatch prevents further reads
from that transfer. setDragImage is accepted without
painting. View::drop_external delivers only host-supplied text and file bytes.
It requires a target in the current page that accepts dragover. Protected items
do not expose file contents. No cross-frame drags or OS data access are implicit.

Permission requests are answered first by EmbedderDelegate::permission_request(origin,
WebRequest) (Allow or Deny, denied by default) before a script sees a result. AllowAll stays
navigation-only, so headless permissions are denied. Set View::set_permission_handler before
loading to handle WebPermission events synchronously and return WebDecision for a detailed grant:
an Allow from the delegate reaches the handler (or grants the request when there is none), a Deny
refuses it before the handler's answer is used, and the same request appears in the event queue
whenever a handler is installed. A denied beforeunload permission means no prompt, so the
document may leave. The view records the delegate's answers in View::permission_decisions() (at
most 256 records and about 1 MiB of request data). Without a handler or an allowing delegate,
permission queries return denied and clipboard promises reject.
A clipboard read needs an explicit Text or ClipboardPng reply. Writes use
WriteClipboard or WriteClipboardPng with one preferred representation. User
activation is single-use and expires after five seconds. In a view it is kept per window in the
window tree (`lodestone::windows`): a gesture activates its window, its ancestors and its
same-origin descendants, and one use consumes it in every window of the tree. A context without
a windows host keeps it local.
execCommand copy uses the same host grant. It dispatches the same scoped clipboard
event as keyboard copy. A cancelled event supplies the handler's text, otherwise
copy reads the current selection. The transfer closes after dispatch, including on
errors. Clipboard items use the backing Blob bytes and original media type.
Print uses the dialog budget and
host event. Print queries match during beforeprint and afterprint. The window
continues to render the screen stylesheet. Fullscreen needs Grant,
uses the top layer and exits on Escape or exitFullscreen. A second top layer prevents entry.
The host manages the OS window. PermissionStatus is a snapshot.

### Performance timeline and messaging

Recorded marks and measures retain one public PerformanceEntry object across
queries and observer delivery. The timeline stores up to 256 user entries.
`new PerformanceMark(name, options)` creates a detached mark without adding
it to the timeline or notifying an observer. It uses the same limit of 1,024
UTF-16 units for names and the same structured-clone limits for detail.

PerformanceObserver reads User Timing, navigation, resource and paint entries on the
performance.now clock. It supports entryTypes or type with buffered delivery. A pump delivers
completed network images, stylesheets, fonts, external classic scripts and Fetch responses.
First paint is recorded by render, first contentful paint when the list includes text or an
image. The navigation entry follows ready-state changes, DOMContentLoaded and load, and
reaches observers after load dispatch. Times use the last pump clock, so several milestones
can share a timestamp. Unavailable network phases and sizes are zero.
The resource buffer defaults to 250 entries and can grow to 1,024. Up to
512 additional entries wait for the resourcetimingbufferfull handler. If it
clears or enlarges the buffer, entries move into the new space in order.
A notification that frees no space drops the remaining overflow. Observers
receive each timing once, independently of these buffers. The first callback
after observe() gets droppedEntriesCount in its third argument. It reports
cumulative primary resource buffer overflows for observers of resources,
including entries later recovered from the secondary buffer, and zero for
other types. The count excludes native and per-observer queue limits.
takeRecords() and clearResourceTimings() do not reset it.
Resource entries come from images, stylesheets, fonts, classic and module scripts,
`modulepreload` links (`link`), fetch and XMLHttpRequest (`xmlhttprequest`). Each loader hands the timeline the record of its redirect
driver run (`lode_net::timing`). The driver runs the Fetch TAO check on every response,
redirects included, and one failure is sticky. After same-origin, cross-origin and back the
request origin serializes as `null`, so only `*` or `null` passes on the last hop. A failed
check keeps startTime, fetchStart (equal to startTime) and responseEnd. Every other phase and
every size is 0. An opaque (`no-cors` cross-origin) response reports status 0 and no body
sizes even when timing is allowed, as in Fetch. A CORS response reports its status.
Phases are measured with `Instant` around the transport call. redirectStart is startTime and
redirectEnd and fetchStart are the moment the last redirect was followed. requestStart is
just before the final request, and responseStart is when the final status and headers
arrived. The `Fetcher` interface does not report DNS, connection or TLS phases. They lie
between requestStart and responseStart, and domainLookup* and connect* equal fetchStart
(Fetch's value for a reused connection). secureConnectionStart is fetchStart over https,
else 0. firstInterimResponseStart is 0 and finalResponseHeadersStart is responseStart.
decodedBodySize is the bytes read. encodedBodySize counts the bytes before content decoding
when the transport decodes, as `HttpFetcher` does, else the bytes read. transferSize follows
Resource Timing: 0 for a cache hit, 300 after a 304, else encodedBodySize plus 300.
Instants are placed on the page clock through its origin, the first pump after the commit.
A load that finished before that, such as a parser-blocking script, has all times clamped to
0. In a frame, classic and module scripts, fetch and XMLHttpRequest add entries to the
frame's own timeline. Its images, sheets and fonts add none, and a frame document adds no
entry to its parent. The loaders hand records to the script host, which records them right
after the clock is set in a pump. The flush in the same pump reaches observers. A page with
an opaque origin (`load_html`, error pages) still names its base URL's origin in image, sheet
and font requests. Its entries keep only start and end times.

MessageChannel pairs start paused. Setting onmessage starts a port, while addEventListener
needs start(). Window and port messages accept arrays of transferred ports and clone the rest
of the graph using the history codec. Only the receiver can use a transferred endpoint.
BroadcastChannel connects nonopaque contexts with the same core origin in one View. Delivery
uses the existing window task pump.

### Compression, keys, URL patterns, XML, ARIA and Typed OM

gzip, deflate and deflate-raw transform streams use flate2. The secure context gate considers
each window ancestor. SubtleCrypto has the operations and algorithms of the Web Cryptography
Level 2 draft: SHA-1/256/384/512, HMAC, AES-CBC, AES-CTR, AES-GCM and AES-KW,
RSASSA-PKCS1-v1_5, RSA-PSS and RSA-OAEP, ECDSA and ECDH on P-256, P-384 and P-521, Ed25519, X25519,
HKDF and PBKDF2, with raw, SPKI, PKCS #8 and JWK keys. The algorithms of the "modern algorithms"
proposal (ML-KEM, ML-DSA, ChaCha20-Poly1305, Argon2, `getPublicKey` and others), Ed448 and X448 are not there.
`subtle.js` has what Web IDL and the specification say of parameters: each member of a dictionary
is read once, in order, before the data is copied. `subtle.rs` keeps the key material and calls
`lode-crypto` (D35), or ring for digests, HMAC, HKDF and PBKDF2. Everything runs synchronously, under
the limits in docs/SECURITY_MODEL.md; the promises settle as if it had not.
Algorithm and usage objects are frozen. JWK export returns its own usage array.
A structured clone carries the native handle and what describes it (`navigation/clone.js`).

URLPattern supports URL and dictionary inputs, Unicode identifier names, optional
and repeated parts, IPv6 patterns and opaque paths. Parsing distinguishes separators
from modifiers, bracketed addresses and expression or brace contents. Component
getters serialize the parsed parts with grouping where needed to preserve their
boundaries. Only fixed text goes through URL component encoding, including IDNA hosts,
numeric ports and special-scheme path normalization. Protocol expressions that can
match a special scheme use the special pathname grammar.

The experimental `URLPattern.compareComponent` compares the parts of a single
component by kind, modifier, prefix, value and suffix. Capture names do not affect
the order. `pattern.generate` uses that same parsed representation. It substitutes
named segments, canonicalizes their values using the component's URL rules, and
rejects delimiters in a hostname or a special pathname segment. Missing values,
modifiers, anonymous captures, custom expressions and full wildcards throw a
`TypeError`. Neither operation executes a pattern or initiates a request.

Matching uses bounded regex-lite expressions. Non-capturing groups and nested
named captures are local to the expression. Only the enclosing URLPattern group
appears in the result. Finite positive ASCII sets support intersection and
subtraction. Lookaround, backreferences and general Unicode set operations remain
outside the subset. URLPattern parses and compares strings without starting a load.

DOMParser builds inert XMLDocument trees for XML, XHTML and SVG MIME types.
DOMImplementation.createDocument selects the MIME type from the namespace even for an
empty document. Shallow and deep document clones retain their MIME type and have no
browsing context. Import copies a DocumentType and adoption moves it, preserving the
public and system identifiers. XMLSerializer writes those identifiers within the usual
serialization budget. The XML parser still rejects DTDs and never resolves external
identifiers. The child insertion methods check the receiving document's root and
doctype order before detaching a foreign node or emptying a foreign fragment.
Element and attribute namespaces are fixed when XML is parsed or created. Moves,
clones, import and adoption retain those names, including a null namespace.
Live collections and CSS namespace selectors use the same stored URI. Namespace
lookups also consider declarations in the current ancestry. Fragments and doctypes
have no namespace context. XMLSerializer reconstructs missing bindings on detached
subtrees, resets the default namespace as needed, and generates prefixes for
namespaced attributes that cannot use their original prefix. These declarations
exist only in the output. The HTML fragment serializer is unchanged.

ARIA strings reflect
nullable attributes. Reference lists use the same tree and internals provide separate defaults.

Typed OM installs on first use of a unit factory, typed value or style map. Numeric
conversions read the current magnitudes. Sums group units and products can cancel dimensions.
A compound result that cannot be expressed in one unit fails conversion. CSS token boundaries
keep strings, nested functions and escapes intact in value and transform lists. The writable map uses the inline declaration path. The computed map reads the
same live serialization as getComputedStyle. Complex property values retain CSS text.

### Cookie Store, beacon and IndexedDB

cookieStore reads visible entries from the HTTP jar. Its change event covers local changes
and detects external changes on the next pump. As with document.cookie the jar may ignore a
rejected assignment. Partitioned cookies are unsupported. sendBeacon reports queue acceptance.
An unsafe content type uses CORS. Keepalive requests and beacons share the Fetch worker pool.
Pending requests can be dropped when a page goes away. Neither interface guarantees delivery
after navigation.

IndexedDB is in memory only. Versions, upgrades, key paths, auto-increment, indexes, key
ranges, cursors and scoped transactions use the part 22 structured clone codec. Work is
serialized in the realm's microtask queue. Returning false from a request's onerror
handler cancels the error's default abort action. An abort rolls back schema and record edits.
Concurrent writes from different realms use revision checks: after another realm commits, the
older transaction's reads and writes abort. Records stay native, ordered by an encoding of their
keys, and a transaction holds only its own changes.
In one realm, upgrades and deletions dispatch `versionchange` to open connections.
If connections remain, the request fires `blocked` once. It resumes after they close and
pending transactions finish. Requests for the same database keep their order. Other
databases can proceed during the wait. Call `close()` to release a connection.
Store and index batch reads accept a query, direction and count. A zero count
selects all matching rows within the scan limit. `getAllRecords()` returns
`IDBRecord` snapshots with lazily cloned keys, primary keys and values.
Both unique directions select the lowest primary key for each index key.
`continuePrimaryKey()` seeks by the index and primary key together on ordinary
index cursors. At each position, repeated reads of a cursor field return the
same public clone. Changing a public array key leaves the internal seek position
intact. The shared test is `tests/compat/indexed-reads.js`.
Cross-realm notifications and durable persistence remain unsupported.

### Canvas paths and inline vector images

Path2D accepts path strings and transformed paths. The context supports point
tests, stroke tests and transformed repeat, repeat-x, repeat-y and no-repeat
patterns. createImageBitmap accepts an image, bitmap, canvas, ImageData or
Blob, with cropping and nearest-neighbour scaling. toBlob exports PNG with
a null result for empty or oversized exports. A tainted canvas rejects export.

An inline SVG is one replaced box with intrinsic dimensions from the image
renderer. In roots without graphic shapes, direct `use` references to HTML
elements in this document retain the previous bounded box layout.
Descendant edits refresh the image. Hit testing returns the outer
svg, so links inside are inert. Attributes and inline style use the SVG image
subset. SVGElement exposes dataset, style, a live SVGAnimatedString className
and local getBBox for shapes (percentage fallback viewport 300 × 150).
HTML script handling is unchanged.

### View input and lifecycle

Use `View::set_max_touch_points` and `View::send_touch` with TouchPhase
Start, Move, End and Cancel. Contacts are bound to their starting element
in the main document. Compatibility mouse events for taps follow the
existing hit testing and default actions. Pinch zoom and touch input into
frames are unsupported.

`View::set_visible` updates document visibility. Frame documents pick up
the new state on their next script turn. A hidden view retains pending
animation callbacks for the next visible pump. visualViewport has scale
one and no independent pan. CSS scroll-behavior and the JS behavior option
can animate viewport and element offsets over 250 ms on the pump clock.
Scroll changes are delivered after layout, followed by scrollend on the
last change for each target.

### Named highlights

CSS.highlights is a map-like HighlightRegistry. Each Highlight is a
set-like collection of Range or StaticRange objects. Live ranges use
the existing DOM position updates. Static ranges read their endpoints once.
The registry checks its receiver before converting names or changing the
paint list. The set and map keep their original iterator aliases even if
the page later replaces the public values or entries method.
Backgrounds, glyph colors, text shadows and decorations come from the
normal selector and declaration cascade for `::highlight(name)`. Priority
orders the layers, registration order breaks ties, and selection is
painted last. The spelling-error and grammar-error types are exposed as
metadata without a default platform squiggle. Text positions use the same
shaped fragment boundaries as selection, including its limitations for
collapsed whitespace.

### HTML elements and media

Tables, select controls, forms and document collections use the live document.
Image metadata is supplied by the page loader after synchronization, including
the chosen URL and density-corrected size. Images created by `new Image()` or
`document.createElement("img")` in the active page can load before insertion.
The document tracks up to 128 script-created images weakly. Connected candidates
have priority, and inserting a decoded image with the same choice does not fire
a second load. Replacing the selected source invalidates an outstanding decode.
Decode promises are serviced at a rendering update. Video has a 300 by 150 fallback box, audio
and video have no playback.

### Server-sent events

`EventSource` is lazy and uses the document's script Fetch host. Ordinary
Fetch and XHR still return buffered responses. For a live HTTP(S) source the
same worker, redirect and policy path returns the checked response to a
bounded incremental parser. The cache is bypassed on each hop. Credentials
default to same-origin and `withCredentials` selects include. Cross-origin
responses must pass CORS, including on redirects.

The worker never touches JS. The view alternates ready sources and gives
timers a turn between notifications. It dispatches `open`, named or default
`MessageEvent` objects with the final URL's origin and the last committed id,
and `error` on retry or closure. EOF discards an unfinished event. A retry
uses the original URL and the current policy, with its deadline exposed by
`next_wakeup`. A 204 or any other non-200 status closes the source.
`Last-Event-ID` uses the existing printable ASCII and tab header guard. It
can require a cross-origin preflight. The normal Fetch limits, additional
parser and queue caps and retry intervals are in `docs/SECURITY_MODEL.md`.
This streaming path is specific to server-sent events.

### Reporting, priorities, locks and the screen

reportError uses the existing window error dispatcher. A rejection remaining unhandled
at a task boundary may fire unhandledrejection, followed by rejectionhandled on later
handling while retained. Reporting is suppressed when the origin is unknown or muted.
Scheduler jobs with equal priority retain FIFO order among due jobs and run as separate
event-loop tasks. LockManager arbitrates only within one realm. Queued locks and
tasks subscribe to internal abort steps until granted or started. Signal composition
flattens the input roots, marks all affected signals before notifying listeners and
unsubscribes from the remaining roots on the first abort. A synthetic abort event or
a listener stopping event propagation cannot change cancellation. Storage estimates sum
local, session and indexed usage. Persistence requests return false. View::set_online
sets a connectivity hint, and screen orientation follows coarse viewport dimensions.
No orientation lock is available.

### Geometry and CSSOM

DOMMatrix uses column-major coordinates and accepts absolute transforms
through lode-css. Matrix, point and quad methods check separate receiver types.
Their JSON snapshots contain copies of the coordinates. Matrix typed array
factories check the original element type and accept exactly six or sixteen
entries. Geometry's 3D math does not imply 3D page rendering.
CSS.supports shares the @supports parser. Layer, supports, container and page
rules round-trip through the sheet mutation path. Page rules have no print
renderer. OffscreenCanvas runs on the page thread, with a transferred HTML
canvas acting as the visible backing surface. No worker transfer is exposed.

### Pointer, IME and selection

Capture redirects pointer input within the current document. Pointer lock
uses WebPermission and the embedder supplies motion. View::ime_preedit,
ime_commit and ime_cancel report composition to the focused editor. The
host displays preedit text until committed. Alt activates access keys
(Control and Alt on macOS). View::send_key_at accepts left, right and keypad
locations. InputEvent::Key defaults to the standard location. Selection
movement and point lookups operate on visible, selectable text runs in
layout order. Vertical movement assumes horizontal, unidirectional text.

### Device callbacks and file inputs

The embedder may answer WebPermission with a location in ten-millionths of
a degree, an accuracy in millimetres, a picked value or named byte buffers.
A watch ID is converted once before removal. Sharing resolves a relative link
using the original document URL and URL accessors before the native checks.
The location provider must honour the requested deadline. View can relay
notification clicks and closures by id. In-page FileList, required validation
and FormData reflect a selection. A nonempty FileList is retained by the
context for the control, even if its JS wrapper is collected. Adoption moves
the selection with the node. Cloning and importing never copy selected files.
Reset, clearing the value and leaving the file state drop the selection.
The context keeps up to 1,024 nonempty selections, each subject to the picker
and Blob limits in SECURITY_MODEL.md. File data can be sent in multipart Fetch
requests. The existing navigation refusal for multipart form POST remains
a separate core task in part 17. Date and time controls retain text rendering.

### Navigation and document lifetime

Navigation entries reflect push, replacement and traversal in the current
document. Handler promises settle before navigatesuccess. A document load
uses the existing location path, with no transfer of callbacks into a
new realm. There is no back-forward cache. Pageshow and pagehide therefore
report persisted false. A WebPermission BeforeUnload request carries no
page-supplied prompt text. Last-modified dates are shown in UTC, using
the response header when present and the context creation time otherwise.
Focus requires a connected focused element and a visible scripted page.

### Part 26 – view editing and focus

Pointer and mouse boundary transitions precede movement, including a layout
rehit at a stationary pointer. Form edits dispatch cancelable beforeinput
before reading the current selection, then input on a value change. Text fields
commit on blur or Enter. Script value assignments are silent. Focus moves
deliver blur, focusout, focusin and focus in that order. Script focus reveals
the control unless preventScroll is set. Autofocus runs once at page load.

### Part 26 – submission, layers and associated elements

FormData(form, submitter) reads successful controls in tree order through
the DOM's form-owner, disabled, checked and selected state. Script overrides
of public properties cannot substitute another form, submitter or file list.
Text retains its original line endings until encoding. The scan is limited
to 10,000 controls. Before formdata dispatch the expanded list is limited to
1,024 entries and a total of 1,048,576 UTF-16 units for strings, file names
and MIME types plus file bytes. Encoded bodies have a separate byte limit.

requestSubmit validates and dispatches SubmitEvent. Editing a formdata list
affects that submission through the usual navigation planner. submit() skips
events. The submitter can override method, encoding, action and validation.
formTarget reflects the attribute. The core still navigates only the current
view and still refuses native multipart POST. JS Fetch has its own existing
multipart support. Associated element state is restored on same-document
history traversal. No persistent autofill database is involved.

Modal dialogs and popovers use the existing painted top layer. Escape honors
closedby. Hint popovers dismiss above their auto parent and manual ones stay
open. Changes to open on details coalesce per checkpoint. Name groups use
the same document mutation path for pointer, key and script changes.

### Part 26 – number and calendar fields

Date, ISO week, month, time and local date-time use Gregorian arithmetic with
no access to the machine time zone. Month numbers count from January 1970,
weeks start on Mondays and time values count milliseconds from midnight.
The editor still renders calendar fields as text. Numeric value conversion,
validity and stepping share the step base. The value attribute supplies that
base when min is absent. Number and range keyboard steps fire input and change.

### Part 26 – documents and CSSOM View

Document.parseHTMLUnsafe uses the inert DOMParser path. getHTML and
setHTMLUnsafe use the element context (shadow roots: see Shadow DOM above). HTML and XML
serialization use separate escaping for raw text and empty HTML elements.
Link components, relList and ping reflect attributes. Ping never sends a request.
checkVisibility reads current layout boxes and can check visibility and ancestor
opacity. With `contentVisibilityAuto` it also checks the current scroll-dependent
paint decision for auto boxes. Layout retains auto contents for geometry and
search. Paint and hit testing omit their descendants outside the viewport plus
one viewport in each direction. This uses the positioned, untransformed border
box. There is no `contentvisibilityautostatechange` event or remembered intrinsic size.

`hidden=until-found` applies `content-visibility: hidden` in the UA sheet.
Box generation keeps the container's own size, border, padding and background
and skips its children. As with layout containment, ordinary non-atomic inline
spans do not establish a separate container. Fragment navigation and the
host-approved `View::find_in_page` reveal hidden ancestors and closed details.
Search can span adjacent inline text nodes. The view validates the target again
after each `beforematch` listener before changing attributes or scrolling.

### Part 26 – encoding and readable byte streams

Byte sources can supply a BYOB request, enqueue a view, or use automatic
allocation for default readers. Blob and Response streams expose already
buffered bytes. ReadableStream.from accepts iterables. Iterator cancellation,
pipe propagation and abort signals honor the corresponding options. Each
branch of a byte tee receives its own storage. A pending BYOB read can span
queued chunks. Releasing the lock rejects its reads while a producer can
still finish the first request. Its data precedes a later enqueue. Cancellation
discards pending bytes. When a byte source closes with a pending BYOB read
it returns the buffer with `respond(0)` or an empty replacement view. Internal
Blob, Response and tee producers do this as part of closing.

TextDecoder uses the core label table, supports fatal decoding and BOM
handling, and retains split sequences in streaming mode. TextEncoder.encodeInto
writes complete scalars. TextEncoderStream joins surrogate pairs split across
chunks. Text and compression transforms construct their internal transformer
through captured bindings.

### Documents, language, media and controls

`Intl` (`web/intl/`) knows the 573 locales of CLDR 48.2. `intl.js` reads the options, and
`number.rs`, `date.rs` and `collate.rs` format and compare. `tools/intl_locales.py` packs what
they need of CLDR into `locales.bin` (1.4 MiB, one deflate stream per language); a page unpacks
only the languages it names, and a context keeps six. The defaults stay `en-US` and UTC whatever
the machine's are, so a page does not learn them. The choice of a date pattern, compact and
currency patterns, plural rules and ranges follow ICU's algorithms as documented, and
`tests/intl/expected.txt` is V8's output with the same data for 39 locales. Not supported:
calendars other than the Gregorian (Thai and Persian dates have its years), the order of Chinese
characters by reading, collation types such as `phonebk`, and `DurationFormat`.

XPath supports HTML case folding, predicates, axes, scalar
expressions, namespace resolvers and all ten result kinds. There are no variables or namespace
axis. Iterators observe document revisions independently of the observer queue. XPath
uses the original DOM getters and attribute slots for traversal, name tests and string values.
Attribute nodes precede the owner's children and use the owner's revision for invalidation.

Created documents have no browsing context. Opening a document resets listeners and children
without navigating. Controls coalesce selection notifications. Command buttons dispatch a
cancelable event from both pointer and keyboard activation. Explicit command and popover
references apply only in the same tree. Rewriting or removing the corresponding attribute
clears the reference, even for a same-value write. State-preserving moves retain open
layers, focus and selection. Fragment navigation and
host-approved searches across adjacent text nodes reveal hidden ancestors. Media reports unsupported playback and can list inline WebVTT cues from
a text node or a percent-encoded text/vtt data URL. The media element skips an invalid source
URL when selecting from children. Track and cue lists stay live across child, source and text
edits. Scripted cue insertion, removal and timing edits preserve cue order. With no playback
clock, activeCues stays empty and no cuechange is dispatched. External tracks are not fetched.
The WebVTT subset skips NOTE, STYLE and REGION blocks. Cue settings are not rendered. Image status, reselection and completion use the view's existing image loader.

### Canvas, CSSOM and local security notifications

Canvas 2D supports raster shadows, the painter's filter functions, conic gradients and text
measurements from bundled glyph outlines. Baselines for the em square and hanging text are
estimated. Letter and word spacing take px, stretch scales glyphs horizontally and feature
selection depends on font support. Typed transforms use DOMMatrix. Registered descriptors
use the stylesheet parser, with script registrations following the other author sheets through
the constructed stylesheet gate. Style queries fall back to the computed registered initial value.

SecurityPolicyViolationEvent and ReportingObserver deliver local script, style, image,
connection and compilation denials. The observer also records use of the deprecated
execCommand API. Reports describe the first refusing policy, the document status
and up to 40 source characters when that effective list includes `'report-sample'`.
Compilation denials include the caller's position when Boa supplies one. Unattributed
or muted compilation has no source, location or sample. The parser has no source
positions for blocked markup, so those fields remain empty or zero. Style changes
are reported from the final connected DOM at a rendering update. Listeners receive
the document event and observers receive the corresponding local report.
Trusted Types provides the factory and realm-local brands. The factory builds each value
without invoking a constructor that page code can replace. Omitted policy options
supply no callbacks, even when Object.prototype has callback names. Script URL
outputs replace isolated UTF-16 surrogates with U+FFFD. HTML and script
values keep their original UTF-16 units. Introspection uses the document's
handler table and distinct attribute and element namespaces. Enforcement of the two policy
directives is still a core task in part 17. Sanitizer removes foreign trees,
active and raw-text containers, templates and custom elements even if explicitly requested.
Configurations are copied once. An element can add attributes to an allowlist or remove
attributes for that element only. Explicit removals and the baseline always win. Only HTML
element names and attributes without a namespace can match.

### Host integrations and upload streams

ARIA references are filtered to the same root. ElementInternals defaults remain separate
from author attributes. The embedding application receives ariaNotify, speech and gamepad
requests as WebPermission events. Host notifications reach the lazy binding through an
immutable driver. They do not depend on the current page's polling methods. Only secure
contexts expose the gamepad globals. A slot reuses its actuator while the same device is
present and invalidates it on removal, replacement or loss of vibration support. Speech end
events use the UTF-16 length of the text submitted to the host. Gamepad samples use
fixed-point thousandths and a real
button press flag. The host can notify a view using gamepads_changed and speech_voices_changed.
The headless host provides no devices or voices and speech yields a not-allowed error. The
synchronous host grant acknowledges speech. Completion is delivered at a microtask checkpoint.
There is no hardware driver, speech clock or synthesized audio in the engine.

Request signals follow the source's reason independently of event cancellation. Byte reads
return copies. Upload streams require duplex half, consume Uint8Array chunks once and
finish before dispatch. Fetch policy, CORS, forbidden headers and transport stay in the core.

### What does not exist

The document of a frame before what it loads is there, `MessageEvent` as an interface
(a `message` event is an `Event` with its members), indexed `window[0]`, `setAttributeNode`,
string timer handlers (they throw), a full developer console, and any process or sandbox boundary. `features.toml`
lists JavaScript as "partial" (classic scripts behind an engine flag, off by default).

## Reproduce

```text
cargo build --release -p lode-js --examples -j4
target/release/examples/gate startup
target/release/examples/gate bench
target/release/examples/gate mem native 100000
target/release/examples/gate mem plain 100000
(ulimit -v 6000000; timeout 60 target/release/examples/gate runaway string-doubling-default)
target/release/examples/probe paren 50 2097152     # kind, depth, thread stack bytes (unguarded)
cargo deny check bans licenses sources advisories
cargo test -p lode-js
```

Runaway names: `while-default`, `while-deadline-only`, `recursion`, `recursion-native-callback`,
`string-doubling-default` (aborts; use `ulimit -v`), `string-doubling-low-loop-limit`,
`array-push-default`, `array-fill-huge` (hangs), `string-repeat-huge`, `native-sort-huge`,
`regex-backtracking` (hangs), `nested-parens`, `nested-parens-unguarded` (aborts),
`ternary-chain-unguarded` (aborts).
