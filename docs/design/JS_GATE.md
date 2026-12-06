# JavaScript evaluation gate (D11)

Status: **evaluation finished, 2026-12-06. Verdict: pass with caveats.** This is the gate that D11 in
[../DECISIONS.md](../DECISIONS.md) puts in front of phase 7 (step 8 of
[INVALIDATION_AND_NODE_IDS.md](INVALIDATION_AND_NODE_IDS.md); phase D of
[../LONG_TERM_PLAN.md](../LONG_TERM_PLAN.md)). It is an **evaluation, not script support**: the crate
`crates/lode-js` is not a dependency of `lodestone` or `lode-shell`, pages do not run JavaScript, and
there are no DOM bindings (the benchmark fixture below is a throw-away class).

## What was built

- `crates/lode-js`, Rust 2024, `unsafe_code = "forbid"`, workspace licence fields.
- Dependency: `boa_engine` **0.22.0** (the newest 0.x on crates.io; licence `Unlicense OR MIT`,
  so MIT is taken), `default-features = false`. The defaults (`float16`, `xsum`, `temporal`) are off;
  everything below ran without them, so `Date` works at its basic level but there is no `Temporal`.
  The `intl*` features are off too (no `Intl`). Dev-dependency for the benchmark example only:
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
  nests more than `max_nesting` = 64 brackets or has more than `max_operator_run` = 128 prefix
  operator characters (a lexical, deliberately over-approximating scan; it counts brackets in
  strings and comments too, because skipping them without a full lexer lets hostile input hide
  nesting). It does not cover other recursive constructs (`a?b:...` chains abort at 100 000), so it is
  a mitigation, not a proof. A caller must also run scripts on a thread with a large explicit stack
  (the tests use 256 MiB reserved, not committed, for nesting at the limit in a debug build).

### Defaults and caps

| Cap | Default | Notes |
|---|---|---|
| source size | 1 MiB | checked before parsing, counts bytes |
| bracket nesting | 64 | lexical guard |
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
4. Decide the event loop (tasks, microtasks, timers) around `Script::evaluate_async_with_budget`:
   the budgeted future is also the natural place to run a slice per frame.
5. Re-measure with `Intl` and `Temporal` features only if a page needs them: they pull in the large ICU
   data, and the 67 crates above are already the cost of the minimal build.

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
