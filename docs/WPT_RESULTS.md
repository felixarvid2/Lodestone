# The whole of web-platform-tests: first run

Measured 2026-12-26 on Lodestone `1adba1702` with WPT `f85d2804f`, on Linux, with the whole WPT
server ([how to run it](../tests/conformance/README.md#the-whole-suite)). Results per directory are
in [`wpt-full.json`](../tests/conformance/wpt-full.json); `wpt_report.py --compare` shows what
changed since. This is a measurement, not a CI gate.

| Kind | Pages run | Pass | | Fail | Timeout | Crash | Skipped |
|---|---:|---:|---:|---:|---:|---:|---:|
| Script tests | 37,664 | 14,126 | 38 % | 20,871 | 2,667 | 0 | 4,153 |
| Reference tests | 30,311 | 18,607 | 61 % | 11,182 | 515 | 7 | 87 |
| Crash tests | 2,238 | 2,153 | 96 % | 3 | 81 | 1 | 32 |
| All | 70,213 | 34,886 | 50 % | 32,056 | 3,263 | 8 | 4,272 |

A script page passes only if all its subtests do. Of the subtests that reported, 1,620,647 of
1,983,768 pass (82 %), but `encoding` alone is 1.15 million of them; without it the figure is 56 %.

How to read this:

- 3,953 of the skipped pages need `testdriver.js` (real mouse and keyboard input, permissions), which
  our driver lacks. They are not counted as failures.
- Pages of APIs that few sites use count as much as any other: WebNN, WebXR, Bluetooth, speculation
  rules and the like are about 1,650 pages with almost no passes.
- WPT runs many script tests once per kind of worker, so a missing kind repeats every failure.
- XML documents run no scripts here, so reference and crash tests in them are judged without the page's
  own say on when it is ready. The few of those that have scripts are judged without their effect.

## What stops the most pages

"Only this" is the pages where every failure has this one cause: the most that a fix could turn
green, since the next problem may be behind it.

| Cause | Pages | Only this |
|---|---:|---:|
| No `SharedWorker` | 1,121 | 1,083 |
| No service workers (planned for M7) | 1,052 | 963 |
| Scripts do not run in XML documents: XHTML, SVG (script tests) | 565 | 565 |
| Form controls keep or lose their native look differently (`css-ui`, reference tests) | 494 | |
| No `CSSVariableReferenceValue` | 256 | 253 |
| Web Crypto algorithms: Ed25519, X25519, RSA-OAEP key generation, key wrapping | 239 | 198 |
| No `indexedDB` in workers | 226 | 216 |
| Synchronous `XMLHttpRequest` is disabled | 147 | 131 |
| No view transitions | 99 | 92 |
| `document.domain` cannot be set | 85 | 37 |
| No customized built-in elements | 52 | 44 |
| No `WebSocket` in workers | 48 | 44 |
| No `EventSource` in workers | 47 | 45 |
| No `FontFace` in workers | 47 | 47 |

Besides these single causes, 310 `idlharness` pages fail 18,073 subtests, mostly for missing interfaces
and for properties that sit on the object instead of its prototype (see below).

Reference tests that fail most by area: fragmentation (`css-break`, 938), grid (802, mostly
absolute positioning, subgrid and grid lanes), vertical writing (770), CSS 2 (733 of 6,266, of which 203
are `::first-letter`), gap decorations (538) and text (507).

## Crashes

- Seven pages stop in `lode-layout/src/grid.rs` with an index out of bounds: rows of `grid-lanes` where
  an item spans more rows than there are.
- `new Int32Array(536870911)` ends the page's process when the 2 GB are not there, where a script
  should get a `RangeError`.

## APIs that Chromium has

From `api_gaps.py --all`, against Chromium 159. What Chromium, Firefox and Safari all have and we lack:

- **222 globals.** Web Audio, WebGL and WebGPU, WebRTC and `MediaStream`, `MediaSource`, `MediaRecorder` and
  encrypted media, WebCodecs, WebTransport, service workers and `SharedWorker`, WebAuthn, file system
  handles, view transitions, `ScrollTimeline` and `ViewTimeline`, `Temporal`, geolocation, `CloseWatcher`,
  `DOMRectList`, and the rest of CSS Typed OM (`CSSVariableReferenceValue`, `CSSNumericArray`, skews).
- **256 members**, such as `document.all`, `HTMLMediaElement.srcObject`, `requestVideoFrameCallback`,
  `Selection.getComposedRanges`, `isPointInFill`, and the CSS properties `offset-*`, `resize`, `marker-*`,
  `transform-box` and `text-rendering`.
- **193 members that work, but on the object and not on its interface**, such as
  `HTMLElement.prototype.offsetWidth`, `style`, the properties of events and `MutationRecord`. Scripts that
  look at or patch the prototype miss them.

The other way round, our pages had `SharedArrayBuffer` without cross-origin isolation, and
`InternalError`, which only Firefox has and browser detection can take for it. Both are hidden since
2026-12-27.

## Since then

Fixed since the run: both crashes (a script that asks for memory that is not there gets a `RangeError`),
Typed OM, IndexedDB, WebSocket, EventSource and `FontFace` in workers, Web Crypto, and the members that sat
on the object (3 are left of `api_gaps.py`'s 181, all where their standards have them). Script tests of the
pages concerned, 2026-12-26, before and after:

| Pages | Run | Pass before | Pass now | Subtests before | Subtests now |
|---|---:|---:|---:|---:|---:|
| `WebCryptoAPI` | 340 | 12 | 214 | 13,381 of 64,804 | 43,916 of 61,939 |
| `css/css-typed-om` | 399 | 38 | 259 | 763 of 1,650 | 12,363 of 13,186 |
| Worker variants that lacked an API | 674 | 37 | 404 | 62 of 1,891 | 1,835 of 2,192 |
| `idlharness` | 326 | 15 | 20 | 17,067 of 35,140 | 19,408 of 35,169 |
| Together, each page once | 1,730 | 100 | 895 | 30,816 of 102,476 | 76,637 of 111,448 |

Of 9,821 pages that had passing subtests before, in the areas that the changes touch, none is worse for a
reason other than the time a development build takes. What is left in Web Crypto is mostly Ed448, X448 and
the algorithms of proposals. `wpt-full.json` still has the first run.

2026-12-27, WebAssembly 3.0 and the canvas:

| Pages | Run | Pass before | Pass now | Subtests before | Subtests now |
|---|---:|---:|---:|---:|---:|
| `wasm` | 603 | 81 | 376 | 28,080 of 85,937 | 85,630 of 85,937 |
| `html/canvas` | 3,563 | 2,669 | 3,040 | 3,958 of 6,976 | 4,474 of 6,976 |

What is left of `wasm` is threads and proposals after 3.0: modules as ES modules, promises, type reflection
and custom descriptors. In `wasm/core`, two pages fail four subtests.

2026-12-27, `document.write()` that parses at once, referrers after redirects, refreshes in frames and
the errors of modules:

| Pages | Run | Pass before | Pass now | Subtests before | Subtests now |
|---|---:|---:|---:|---:|---:|
| `referrer-policy`, `html/semantics/document-metadata/the-meta-element` | 1,520 | 855 | 1,057 | 6,437 of 8,158 | 7,025 of 8,158 |
| `html/webappapis/dynamic-markup-insertion`, `html/syntax/parsing-html-fragments` | 182 | 101 | 132 | 256 of 397 | 287 of 397 |
| `html/semantics/scripting-1/the-script-element/module`, one of `processing-model-2` | 141 | 53 | 72 | 263 of 411 | 281 of 411 |

Most of what is left of `referrer-policy` needs `SharedWorker` or workers in workers.
