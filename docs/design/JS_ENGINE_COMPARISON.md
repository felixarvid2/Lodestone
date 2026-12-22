# JavaScript engine comparison (2026-12-21)

The owner asked for faster alternatives to Boa and for a measurement on real pages. The outcome:
Boa stays (D11), and its worst costs are fixed in a patched copy (D20). This page keeps the
numbers for the next time the question comes up (the JS-2 gate of
[COMPETITIVE_ENGINE_PLAN.md](../COMPETITIVE_ENGINE_PLAN.md), section 5.1).

Machine: 4 virtual CPUs, Linux 6.18, release builds with default settings (link-time optimization
made no difference). Three processes ran at a time, so treat differences under 10 percent as noise.

## Where the time goes on live sites

The 50 sites of `tests/sites-live/sites.txt`, loaded in one process with
`ScriptLimits::renderer()` and 5 s of waiting, sampled at 199 Hz of CPU time. Six news sites gave
this host no page. 207 s of CPU in total, before the patches:

| Share | Seconds | What |
|---:|---:|---|
| 28 % | 57.7 | Boa's parser and scope analysis |
| 17 % | 35.7 | Outside scripts: layout, style, paint, decoding, network |
| 16 % | 33.2 | Regular expressions, 32.0 of them in one `split` on svt.se |
| 16 % | 32.7 | Native DOM work called from scripts, mostly style recalculation (Steam 13.1, NRK 6.1, Apple 4.3) |
| 14 % | 29.9 | Boa's interpreter and built-ins |
| 6 % | 12.9 | Boa's garbage collector |
| 2 % | 3.3 | Boa's bytecode compiler |

So about two thirds of the time is the engine's, and more of it is parsing than running.

## The three engines

(After this measurement the owner chose a fork of quickjs-oxide: D21.)

Boa 0.22.0, [quickjs-oxide](https://github.com/pocket-nexus/quickjs-oxide) 0.5.0 (safe Rust,
MIT) and QuickJS through `rquickjs` 0.15.0 (C, MIT).

Parsing and compiling the 4460 classic scripts of those pages (66 MB), without running them:

| | Seconds | Errors |
|---|---:|---|
| Boa 0.22.0 | 53.8 | 0 |
| quickjs-oxide | 14.7 | 2 (`with`, which it leaves out) |
| QuickJS | 8.3 | 0 |

Running Octane's programs (score, higher is faster):

| Program | Boa | quickjs-oxide | QuickJS |
|---|---:|---:|---:|
| Richards | 142 | 1327 | 615 |
| DeltaBlue | 136 | 1488 | 622 |
| Crypto | 168 | 1549 | 768 |
| RayTrace | 231 | 2171 | 1152 |
| EarleyBoyer | 291 | 2860 | 1485 |
| RegExp | did not finish in 40 s | 918 | 338 |
| Splay | 607 | 3172 | 2332 |
| NavierStokes | 372 | 2000 | 1607 |

A million calls of a native function: 176 ms, 106 ms, 123 ms.

## Why Boa stays for now

- The DOM bindings use Boa's API directly in 99 files (36 000 lines): a switch is a rewrite of
  `lode-js`.
- quickjs-oxide is young, has one realm per runtime, treats direct `eval` as indirect and has
  no `with`. It is the first alternative that keeps the safe-Rust story and is fast, so it
  replaces QuickJS as the candidate to try first if Boa's speed blocks a milestone.
- V8, JavaScriptCore and SpiderMonkey are out by D11's reading of D8.

## After the patches of D20

Parsing and compiling the same 4460 scripts went from 53.8 s to 22.3 s: still 1.5 times
quickjs-oxide and 2.7 times QuickJS, with no single hot spot left. A second run over the live
sites took 151 s of CPU instead of 207 s (live pages differ between runs, so compare the large
rows only): parsing 29.9 s, regular expressions 0.8 s, native DOM work 23.9 s, the interpreter
32.1 s, the collector 13.7 s. svt.se loads in 7 s instead of 38 s and runs all its scripts.

What costs most now: the interpreter and collector on script-heavy shops (Webhallen 6.7 s,
Dictionary.com 4.0 s), and style recalculation forced by scripts (NRK 6.1 s, Apple 4.3 s,
Steam 3.3 s).
