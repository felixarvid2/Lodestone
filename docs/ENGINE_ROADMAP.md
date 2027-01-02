# Engine roadmap

## Status

Last updated: 2027-01-01

- **M1 (minimal pipeline)** is functionally complete. Most of the scope of **M2 (static web)**
  and **M3 (interactive static web)** in [LONG_TERM_PLAN.md](LONG_TERM_PLAN.md) is implemented.
  Networking remains opt-in in the shell.
- **M4 (scripted basics)** passes both application tests with scripting enabled.
  On 2026-12-14, `cargo test -p lodestone --test integration dom_events::` exercised the vanilla and
  routed task lists through the public input API. The tests verify DOM state and pixels.
  JavaScript remains opt-in and runs in process. The other M4 exit checks are
  [Test262 and upstream WPT through WebDriver](../tests/conformance/README.md).
  CI compares the whole pinned Test262 suite and a fixed cross-directory WPT selection
  against measured floors. Whole-suite WPT coverage remains open.
- Conformance: html5lib 1877 pass; WPT CSS reftest subset 871 of 1000 (CI floor 869).
- Test results (2026-12-17, Linux x86_64, Rust 1.97, `cargo test --workspace` on `main` at `9eb3c29`): 6280 passed, 0 failed, 13 ignored. Per crate: lode-css 1008, lode-dom 76, lode-fuzz 45, lode-html 135, lode-image 16, lode-js 648, lode-layout 1165, lode-net 250, lode-paint 427, lode-shell 35, lode-svg 8, lode-text 74, lodestone 2393.
- M5 (modern sites) was reached on 2026-12-21 ([M5 verification](M5_VERIFICATION.md)). The pace
  so far and the timeline it gives (M6 from April to June 2027) are in [LONG_TERM_PLAN.md](LONG_TERM_PLAN.md#pace-and-timeline).
- A status is changed to **Implemented** only after the relevant tests have actually run and
  passed. Update this section with the date and the command used.

| Phase | Content | Status |
|---|---|---|
| 0 | Assessment | **Implemented** |
| 1 | Foundation: workspace, CI, smoke test | **Implemented** (minimal scope; CI runs fmt, clippy, tests, deny and the independence check) |
| 2 | HTML and DOM | **Implemented** (minimal scope) |
| 3 | CSS and style | **Implemented** (minimal scope) |
| 4 | Layout | **Implemented** (minimal scope; block and inline layout) |
| 5 | Paint and render (tiny-skia; wgpu evaluation later) | **Implemented** (minimal scope; CPU only) |
| 6 | Resource loading, navigation, input, security boundaries | **Implemented** (partial; M3.0 to M3.12 done, including the phase 6 security review M3.12). Loading: async navigation, redirects, MIME sniffing, session history, `http(s)` through `http-client` (the shell enables the network only with `--allow-network`), external style sheets and `@import`, images (PNG, JPEG, GIF first frame, WebP), web fonts (WOFF, WOFF2, TTC/OTC collections), an opt-in memory HTTP cache and cookie jar, CSP, CORS and `Referrer-Policy` (partial), mixed content blocking. Input: hit testing, focus and keyboard navigation, `:hover`/`:active`/`:focus-visible` from real state, scroll containers and overlay scrollbars, text selection, form controls with GET and POST submission, find in page, zoom, `<iframe>` (parts 1 to 3i). Not done: clipboard and download handling in the shell. See [design/PHASE6_NETWORK_INPUT.md](design/PHASE6_NETWORK_INPUT.md) |
| 7 | JavaScript (evaluate Boa; DOM bindings) | **Partial**. The Boa gate (D11) passed with caveats; `lodestone` runs inline classic `<script>` elements while parsing behind `EngineConfig::scripting` (off by default, D16) with a minimal `console`, error events and the core DOM bindings (D17: interfaces, lookup, selectors, tree mutation) and CSSOM basics (`getBoundingClientRect`, `getComputedStyle`, GeometryUtils `getBoxQuads`/`convert*` on elements, text nodes, documents and `::before`/`::after` pseudo-elements with `CSSPseudoElement`/`Element.pseudo()`, a forced flush from script). Timers, `requestAnimationFrame`, `queueMicrotask`, `performance.now()` and unhandled-rejection reports run from `View::pump`. Events: `EventTarget`, `Event` and the mouse/keyboard/focus/input/custom interfaces, listeners and `on*` handlers, input dispatch with `preventDefault`. HTTP(S) classic script loading supports blocking, async and deferred execution; module scripts load with import maps; frames get script contexts of their own. Both M4 application tests pass (2026-12-14). Remaining work: test262 and WPT through WebDriver in CI, workers, WebSocket, shadow DOM, WebAssembly and the sandbox |
| 8 | Ferrite integration (opt-in engine after M3, see D14) | **Planned** (not started; the phase 6 security review it waits on is done) |

## Milestone 1: minimal pipeline

Goal: load a local HTML file, parse it to a DOM, parse a CSS subset, compute styles, run block
layout, and render one frame with Lodestone's own pipeline. Show that no Chromium, CEF or WebView
code is involved.

Milestone 1 covers phases 1 to 5 in minimal form.

| Task | Content | Status |
|---|---|---|
| M1.1 | Skeleton, CI, docs | **Implemented** (`.github/workflows/ci.yml`: fmt, clippy, test, deny, independence check) |
| M1.2 | DOM (`lode-dom`) | **Implemented** (8 unit tests) |
| M1.3 | Tokenizer (`lode-html`) | **Implemented** (`lode-html`, minimal scope) |
| M1.4 | Tree builder (`lode-html`) | **Implemented** (`lode-html`; html5lib tree-construction harness: 1877 passed, 0 failed, 0 skipped; see ENGINE_TESTING) |
| M1.5 | CSS parser (`lode-css`) | **Implemented** (`lode-css`) |
| M1.6 | Cascade and computed style (`lode-css`) | **Implemented** (`lode-css`) |
| M1.7 | Text (`lode-text`) | **Implemented** (`lode-text`, bundled fonts only) |
| M1.8 | Layout (`lode-layout`) | **Implemented** (`lode-layout`, block and inline) |
| M1.9 | Paint and reftests (`lode-paint`) | **Implemented** (`lode-paint`; 5 reftest pages) |
| M1.10 | Engine API (`lodestone`) and shell (`lode-shell`) | **Implemented** (`lodestone`, `lode-shell`) |
| M1.11 | Independence proof (cargo-deny bans, `cargo tree` check in CI) | **Implemented** (`lodestone` and CI; see ENGINE_TESTING) |

## Feature status by area

### HTML

- Tokenizer: WHATWG state machine. **Implemented**, including the script-data escape states and
  processing instructions (`<?target data?>`, with the `xml`/`xml-stylesheet` targets turned into
  bogus comments) and `<![CDATA[` sections when the adjusted current node is not an HTML element
  (a bogus comment otherwise).
- XHTML (`lode_html::parse_xhtml`, XML syntax via `roxmltree`): **Implemented**. Documents served as
  `application/xhtml+xml`, `.xht`/`.xhtml` files, and `application/xml` / `text/xml` with an XHTML root
  (other roots stay downloads) are parsed as XML into the same DOM shape as HTML: XHTML-namespace elements
  are HTML elements, SVG/MathML get their namespaces, other namespaces give unknown elements, CDATA
  sections are text, numeric and predefined references work, and the HTML named references (`&nbsp;`)
  work under an XHTML DOCTYPE or none (no DTD is ever fetched). Encoding: BOM or UTF-16 signature, transport label, leading XML declaration
  `encoding=`, else UTF-8. A well-formedness error shows an "XML Parsing Error" page (message, line,
  column), never a partial page. Caps: 1 000 000 nodes, 512 nesting levels, entity depth 10 and 255
  references (`roxmltree`). CSS stylesheet instructions before the root can apply. **Not supported:**
  external DTDs and entities, the tree corrections of the HTML builder (no implied
  `head`/`body`/`tbody`, as in browsers), XML rendering of non-XHTML documents (they are downloads),
  and column numbers after a rewritten named reference on the same line can be off. Used by iframes too.
- Tree builder: WHATWG tree construction. **Implemented**. Caps: 512 open elements (deeper elements are appended but not pushed), 512 attributes per tag, 1000 recorded errors,
  64 entries in the active formatting list.
- Quirks and limited-quirks mode: **Implemented** from the spec's doctype name, public and
  system identifier lists.
  In quirks mode lengths need no unit and colours no `#`, percentage heights go by the box around
  `auto` high ones, `html` and `body` fill the window, tables do not inherit the font, margins do
  not count at the start of cells, and `body` scrolls the page; in both modes only the text on a
  line makes it high. Not done: classes and ids that match in any case, and the `:hover` quirk.
- Adoption agency algorithm (misnested formatting elements): **Implemented** (bounded)
- Tables and foster parenting: **Implemented**
- Select (current spec, `selectedcontent`), frameset, in-head-noscript and ruby: **Implemented**
- Scripting flag (`ParserOptions::scripting`, off by default): **Implemented** (it switches
  `noscript` to raw text; `#script-on` html5lib cases run)
- Fragment parsing (`parse_fragment`, section 13.4): **Implemented** for HTML and foreign context
  elements (an optional `svg`/`math` prefix; the context supplies the tokenizer state and the
  insertion mode; a template context pushes "in template" and counts as template contents for form
  start tags; a `select` context ignores `input` and `select` start tags). The context element's
  attributes are tokenized like a start tag's; an `annotation-xml` context with an `encoding`
  attribute is an HTML integration point.
- Foreign content (SVG and MathML, section 13.2.6.5): **Implemented** for parsing. `svg` and
  `math` create elements in their namespaces; the SVG tag-name and attribute adjustments, the
  MathML `definitionurl` adjustment, the adjusted foreign attributes (`xlink:`, `xml:`), breakout
  start tags (and `br`/`p` end tags), the foreign end-tag walk and the MathML text and HTML
  integration points (an `annotation-xml` with an `encoding` attribute) are implemented.
  `Namespace` in `lode-dom` keeps HTML names lower-cased and foreign names as adjusted; the
  document element, `head`, `body` and `title` only consider HTML elements. The serializer dumps
  foreign elements as `<svg name>` / `<math name>`. Event attributes retain their source locations.
  SVG rendering and math layout are separate from parser support.
- Template fragments in the live document share one inert owner charged to the live parsed-document
  quota. The parser keeps nodes in their arena and wrappers follow the fragment on insertion.
  Nodes detached from that fragment use the arena document.
- Encoding sniffing: **Implemented**. `lode_html::decode` handles a BOM (UTF-8, UTF-16LE/BE), the
  `<meta charset>` / `<meta http-equiv content>` prescan of the first 1024 bytes (WHATWG HTML
  13.2.3.2, including UTF-16 XML signatures and XML declaration fallback) and decodes UTF-8, UTF-16 and the WHATWG single-byte encodings
  (IBM866, ISO-8859-2..8/8-I/10/13..16, KOI8-R/U, macintosh, windows-874 and 1250..1258,
  x-mac-cyrillic, with all their Encoding-standard labels; index tables generated into
  `crates/lode-html/src/single_byte_tables.rs` by `crates/lode-html/tools/gen_single_byte.py` from
  `indexes.json`, regeneration command in its header) with the standard decoders; `file:` loads use it and
  `View::document_encoding()` reports the result. The multi-byte decoders follow the Encoding
  standard's algorithms (gb18030 and GBK, Big5 incl. the two-code-point pointers, EUC-JP, ISO-2022-JP
  with its state machine and output flag, Shift_JIS, EUC-KR, `replacement`, `x-user-defined`; a meta
  result of `x-user-defined` becomes windows-1252); their index tables and all labels are generated into
  `src/multi_byte_tables.rs` by `tools/gen_multi_byte.py` from `indexes.json` and `encodings.json`.
  The HTTP `Content-Type` charset of a document, frame, plain text or XHTML response comes
  between the BOM and the prescan (`decode_with_encoding_hint`); style sheets follow CSS Syntax
  (BOM, HTTP charset, `@charset`, `<link charset>`, the referrer's encoding); external classic
  scripts decode by BOM, HTTP charset, a valid `<script charset>`, then the document's encoding
  (`decode_with_bom`), and module scripts always as UTF-8.
  **Not supported:** encoders, the "change the encoding" algorithm for a late `<meta>`, and
  locale or detected defaults (the default is UTF-8)
- Named character references: all 2231 defined by the standard. **Implemented**
- html5lib-tests with a pass-count floor: the upstream tree-construction files (55 `.dat` files from
  web-platform-tests) are vendored in `crates/lode-html/tests/html5lib/`, alongside 48 hand-written
  cases in `crates/lode-html/tests/conformance/`. Result: 1877 passed, 0 failed, 0 skipped. **Done**.
- WPT CSS reftest harness: a vendored, script-free subset (1000 tests, pinned commit, `tests/wpt/`)
  is rendered through the public API and compared with its `rel=match` reference (exact, or
  `<meta name=fuzzy>`), with a checked-in pass list and a pass-count floor
  (`crates/lodestone/tests/wpt_css.rs`). 864 pass today. A measuring tool, not a compliance claim;
  no script, `reftest-wait`, `rel=mismatch` or server tests. **Done**.
- Foreign-content html5lib cases: **Done** (SVG and MathML insertion, adjustments, breakout,
  integration points, CDATA and fragment contexts all run).

### CSS

- CSS Animations Level 1 (M5). `@keyframes`, `animation` and the eight longhands
  drive the same computed-value and layout path as transitions. Names are case-sensitive.
  The last definition in the winning origin and layer applies. Duplicate offsets cascade
  together. Each property has its own offsets and segment easing. Missing endpoints use the
  underlying value, including earlier animations in the list. Important declarations and
  running transitions take precedence. The timeline supports negative delays, fractional and
  infinite repeats, direction, fill and pause/resume. Changing the list matches names from
  right to left. The clock comes from `View::pump`, including for iframe documents and
  `::before`, `::after` and `::marker`. Script can edit `CSSKeyframesRule` and
  `CSSKeyframeRule`, read the sampled style and listen for the four `AnimationEvent` types
  (each carrying its `CSSAnimation` object in `animation`).
  Registered custom properties animate by computed type in transitions and keyframes: list
  syntaxes (`+`, `#`) interpolate item by item when both lists have the same length, colours
  interpolate premultiplied in sRGB, transform functions and lists interpolate function-wise
  or through matrices, and `<image>`, `<url>`, `<custom-ident>` and keyword values are
  discrete. `composite: add`/`accumulate` and `iterationComposite: accumulate` apply to typed
  registered values (256 tokens per endpoint, 32 transform functions). Unregistered custom
  properties switch discretely in keyframes. Custom property transitions snapshot at most 32
  named, registered or `all` properties per style (reading before-change values from the previous
  custom property map when a transition is newly declared): registered properties interpolate by
  type, while unregistered and universal-syntax properties are discrete and start only with
  `transition-behavior: allow-discrete`; `<transform-function>` against `<transform-list>` does
  not interpolate. The sampled variables feed substitution and inheritance before layout in the
  same style flush.
- Web Animations (M5). Element.animate, document.timeline, DocumentTimeline, Animation,
  KeyframeEffect, playback events and getAnimations on documents and elements share the
  style and frame machinery. Scripts can seek, pause, reverse, edit keyframes, commit
  styles and inspect computed timing. CSSAnimation and CSSTransition expose author effects.
  Effects and individual keyframes can add numbers, linear lengths, colors and transforms
  to the underlying value. Compatible transform lists can accumulate. Other values use
  replacement. KeyframeEffect.iterationComposite can accumulate an explicit last endpoint
  over completed iterations (saturating the index at u32::MAX, at most 32 doubling steps).
  Custom properties and implicit endpoints use one iteration. `getAnimations()` and computed
  style see CSS animations from the style flush that starts, updates or cancels them, including
  while parsing; subtree and document queries list `::before`, `::after` and `::marker`
  animations with `effect.pseudoElement`, while an element without `subtree` lists only its
  own. Script creating effects on pseudo-elements and script-created scroll timelines remain open.
  `Animation.overallProgress` follows Web Animations 2 §2.3.11 and `AnimationTimeline.duration` is
  null on document timelines and `100%` (a `CSSUnitValue`) on the scroll-driven timeline returned
  for a CSS scroll-driven animation; `ScrollTimeline` and `ViewTimeline` constructors and
  progress-based timeline times remain open.
  CSS transitions start, retarget (with reversing shortening) or cancel at the style flush a
  script read causes, return their value from the same read, and transitions started during
  parsing continue in the built page. Transitions created, cancelled or hidden by such a flush
  emit `transitionrun` / `transitionstart` / `transitioncancel` (with the active time for negative
  delays and cleared timelines), and Web Animations controls of them queue their phase events.
  See [limits](SECURITY_MODEL.md#css-animations).
- The [GPU compositor](design/GPU_COMPOSITOR.md) can sample eligible opacity, filter and transform
  effects independently of the view. Layout, hit testing, events and script readback use
  the document timeline. Mixed and unsupported effects stay on the normal paint path.

- Paged media (parser only). Stylesheets keep named and pseudo-class page selectors, `size`,
  page margins and margin boxes. Screen layout ignores them. There is no print path.
- Colour font palettes. `font-palette` computes and inherits. `@font-palette-values` stores
  family names, the base palette and colour overrides. `lode-text` draws COLR v0 layers
  with them (COLR v1 is not drawn) and embedded colour bitmaps (CBDT, sbix), which ignore them.

- CSS Syntax 3 tokenizer and parser: **Implemented** (minimal scope)
- CSS Writing Modes 4 `writing-mode` and `text-orientation` (`lode-css`): **Partial**. Both are parsed,
  inherited and serialized (SVG 1.1 aliases mapped, `sideways-*` invalid). Vertical block and
  inline flow (`vertical.rs`): a `vertical-rl | vertical-lr` block container whose subtree is
  block boxes (with block-level children and inline content) is an orthogonal flow root:
  children stack right to left or left to right, sizes, margins, padding and borders map
  through the writing mode (margins collapse along the block axis), inline content is laid out
  along the physical height into vertical columns stacked along the block axis, and the root is
  placed by its horizontal parent. Text is painted rotated 90° clockwise (`sideways`, and
  `mixed` for characters without an upright orientation) or upright per character (`upright`,
  and `mixed` for upright characters using a small Unicode Vertical_Orientation table); glyphs
  advance by horizontal advances and upright glyphs are centred in the column;
  `text-combine-upright: all` sets a run horizontally inside one em of the column (see the
  `text-combine-upright` entry). A horizontal
  box inside a vertical one (the reverse orthogonal flow) is laid out in a horizontal copy of
  its subtree in its own axes, with the vertical parent's block content size (or the viewport
  width when indefinite) as the available inline size for `auto` and percentage `width`, and
  placed in the transposed flow by its physical size and margins. Bidi runs and isolates
  resolve in the logical inline direction before the column is mapped to physical coordinates; nested orthogonal boxes
  alternate up to 8 deep. Text decoration lines (`text-decoration-line`, `-style`,
  `-thickness` and `-skip-ink`; `text-underline-position: left | right`) and `text-emphasis`
  marks run along the vertical column, and shadows, overflow markers and line clamps follow
  it. Not supported (laid out horizontally as before): tables, flex, grid, multicol, list
  items, replaced boxes, nested positioned containers, transformed or size-contained boxes,
  intrinsic size keywords, a mixed writing mode in the subtree (a vertical box of the other
  vertical mode included), a vertical `<html>` root, a vertical box as a flex/grid item, a
  vertical box beside floats, an orthogonal child that floats, float or `inline-block` in a
  horizontal parent, `::first-line`, relative inline positioning on inline
  content, a horizontal child with replaced boxes, list markers, collapsed table borders or
  out-of-flow boxes in its subtree, and more than 10 000 boxes, 20 000 inline items or
  100 000 text bytes in one subtree. Selection and find highlights stay horizontal. A vertical box in a horizontal
  parent is sized with the fallback available size (CSS Writing Modes 4 §7.3.1: the containing
  block's height, or the viewport's when that is indefinite; `auto` and percentages of its
  `height`, `min-height` and `max-height` resolve against it; ancestors' `max-height` is not
  consulted).
- CSS Logical Properties 1 (`lode-css`, `logical.rs`): **Implemented** for `margin-`, `padding-`,
  `inset-` and `border-` `{inline,block}[-start|-end][-width|-style|-color]`,
  `border-{start,end}-{start,end}-radius`, `overflow-{inline,block}`,
  `overscroll-behavior-{inline,block}`, `{,min-,max-}{inline,block}-size`,
  `contain-intrinsic-{inline,block}-size` and the `inset` shorthand. Both axes map through the element's computed `writing-mode` and `direction`: in
  `horizontal-tb` block-start/-end are top/bottom and inline-start/-end are left/right under
  `ltr` (reversed under `rtl`); in `vertical-rl` block-start/-end are right/left; in
  `vertical-lr` they are left/right; in both vertical modes inline-start/-end are top/bottom
  under `ltr` and bottom/top under `rtl`; `inline-size` / `block-size` and
  `overflow-inline` / `overflow-block` and `overscroll-behavior-inline` / `-block` map to the
  matching physical axes. The parser keeps one
  physical reading per `(writing-mode, direction)` flow (`DeclKind::Logical`) and the cascade
  picks one per element in cascade order, so a later physical declaration beats an earlier
  logical one and vice versa, with origin, layer, specificity and `!important` as for any
  declaration. A corner names its block side first and its inline side second
  (`border-start-start-radius` is the top-left corner under `horizontal-tb` `ltr` and the
  top-right under `rtl`, and maps through the writing mode too); its value is the corner's
  horizontal and vertical radius, which is physical either way. `writing-mode` and `direction`
  are each found first in the same declaration set (the winning declaration, or the parent's
  computed one if none; `initial` is `horizontal-tb` / `ltr`; `inherit`/`unset` are the
  parent's). The bounded first-strong scan supplies a presentational hint for `dir=auto`
  and `<bdi>`. The cascade resolves both axes, including pending values, before it
  compares logical declarations with physical ones. Two-side logical shorthands split the substituted
  value, validate both sides and reject the pair when either side fails. This also applies
  to logical scroll margins and scroll padding.
- CSS Box Alignment 3 `place-items`, `place-content`, `place-self`: **Implemented** as shorthands for
  the `align-*` and `justify-*` longhands (one value sets both and must be valid for both, so
  `place-items: auto` is invalid; `place-self` takes `auto`).
- Block alignment (`justify-items`, `justify-self`): **Implemented** (CSS Box Alignment 3 §6.1).
  Block containers apply `justify-items` to normal-flow block children whose `justify-self` is
  `auto`; `left` and `right` are physical, `start` and `end` follow the containing block's
  direction and `self-start` and `self-end` the item's. A non-`stretch` effective alignment makes
  an `auto` width shrink to fit, auto margins take precedence, overflow follows `safe` / `unsafe`;
  floats stay unaligned. Vertical writing modes are not tested.
- Absolutely positioned boxes with both insets set in an axis are aligned in the inset-modified
  containing block by `justify-self` (the containing block's inline axis) and `align-self` (its
  block axis) (CSS Position 3 §4.3, CSS Box Alignment 3 §6.1.2, §6.2.2): `normal` and `stretch`
  stretch an `auto` size of a non-replaced, non-table box (a replaced or table box keeps its
  fit-content size), other values give it a fit-content size;
  `start` / `end` / `baseline` / `last baseline` follow the containing block's writing mode and
  direction, `self-start` / `self-end` the box's own, and `left` / `right` are physical. Overflow
  alignment follows the default and `safe` rules in a later step.
- Selectors: type, universal, id, class, attribute selectors (`[attr]`, `=`, `~=`, `|=`, `^=`, `$=`,
  `*=`, identifier or string values, `i`/`s` flags; empty values never match `^=`, `$=`, `*=`;
  names match ASCII case-insensitively except inert XML elements, which are case-sensitive;
  attribute selectors take namespace prefixes: `[ns|attr]`, `[*|attr]` and `[|attr]`), with
  descendant, child, `+` and `~` combinators.
  **Implemented**.
  - `@namespace` (CSS Namespaces 3) at the top of a sheet (after `@import`, before every
    other rule): prefix and default namespace declarations, last declaration wins, string
    or `url()` URLs not resolved against the base URL. `ns|E`, `*|E`, `|E`, `ns|*`, `*|*`
    and `|*` resolve at parse time for HTML, SVG, MathML and inert XML elements (inert XML
    namespace URIs resolve from `xmlns` declarations under the matcher budget). Attribute
    selectors resolve `ns|a`, `*|a` and `|a` with the same declarations; the default
    namespace never applies to attributes, `xlink` on HTML, SVG and MathML elements is the
    XLink namespace, `xml` and `xmlns` are fixed, and other attribute prefixes resolve from
    `xmlns` declarations under the matcher budget. The default
    namespace applies to unprefixed type and universal selectors and to implied universal
    selectors, except the subject compound of a selector inside `:not()`/`:is()`/`:where()`.
    Unknown prefixes and malformed declarations drop the rule. `@supports selector()`,
    queries, `@scope`, `:has()` and `:nth-child(of S)` use the declarations. Caps: 256
    declarations per sheet, 256-byte prefixes, 4096-byte URIs. **Implemented**.
  - `:empty` counts element children and non-empty text, including whitespace, as in Chromium.
    Comments and zero-length text do not count. The sibling index records emptiness during
    its existing tree walk for both stylesheet matching and DOM queries.
  - Pseudo-classes: `:root`, `:scope` (see `@scope`), `:first-child`, `:last-child`, `:only-child`, `:first-of-type`,
    `:last-of-type`, `:only-of-type`, `:nth-child()`, `:nth-last-child()`, `:nth-of-type()` and
    `:nth-last-of-type()` (an+b syntax); `:not()`, `:is()` and `:where()` with complex-selector
    arguments (descendant, `>`, `+`, `~`, nesting up to 8; each argument is matched against the
    element on its own, its combinators reaching outside the pseudo-class). `:is()`/`:where()` lists
    are forgiving (invalid arguments are dropped, an empty list matches nothing), `:not()` is not;
    pseudo-elements and the caps are never forgiven. Specificity per Selectors 4. Ancestor steps in
    arguments spend the ancestor budget and a per-match cap of 8192 (exhaustion fails the match,
    also under `:not()`). **Implemented**.
  - Caps: nesting 8; 512 compounds per selector; 512 sibling steps per match. Consequence: `a ~ b`
    does not match when the nearest `a` is more than 512 siblings back (documented deviation).
  - `:nth-child(An+B of S)` and `:nth-last-child(An+B of S)`: S is a list of complex selectors
    (descendant, `>`, `+`, `~`, nested up to the usual depth 8; matched like the arguments of
    `:not()`); the list is unforgiving (one invalid selector invalidates the rule). Specificity:
    the pseudo-class plus the most specific selector of S. The sibling walk spends the same 512
    sibling steps per match as `+`/`~` (and, for combinators inside S, the 8192 complex-argument
    steps and the global budget); when exhausted the whole match fails, even under `:not()`, so
    a 2000-sibling list with a complex S stays linear (tested). Elements further than 512
    siblings from the counting end do not match `of S` (documented deviation).
    **Implemented** (partial: no `of S` on `*-of-type`).
  - `:heading` and `:heading(<integer>#)` (Selectors 5 §8, HTML §4.3.11.1): `:heading`
    matches HTML-namespace `h1`–`h6` elements and `:heading(1, 3)` matches when the computed
    heading level is one of the listed integers (unforgiving integer list; decimals, `an+b`
    forms, `calc()` and `var()` are invalid; specificity `(0,1,0)`). The level is the tag digit
    plus the `headingoffset` values of the element and its HTML ancestors up to and including
    the first with `headingreset`, crossing shadow roots to their hosts, clamped to 9; offsets on
    non-HTML elements are ignored, negative or unparsable values add 0, and `aria-level` /
    `role=heading` are not read. Prefixed inert XML elements in the XHTML namespace match like
    HTML ones. Computed offsets are cached per node in the sibling index for one style
    computation or query (`O(n)` total), and changes to `headingoffset`, `headingreset` or `xmlns`
    restyle the affected elements incrementally. `HTMLElement.headingOffset` and
    `HTMLElement.headingReset` reflect the content attributes (`headingOffset` clamped to 0–8).
    **Implemented**.
  - `:has()` (Selectors 4): relative selector lists (`:has(p)`, `:has(> p)`, `:has(+ p)`,
    `:has(~ p)`, compound and complex arguments such as `:has(> ul li.active)`, comma lists),
    matched forward from the anchor. Specificity of the most specific argument; allowed inside
    `:is()`/`:where()`/`:not()`; not forgiving (any invalid argument invalidates the rule);
    nested `:has()` and pseudo-elements inside are invalid. Cap: each node visited spends a
    per-document budget of 2^22 + 32 per node and a per-match cap of 2^18; running out fails the
    match (also under `:not()`), so on hostile or huge pages `:has()` stops matching (documented
    deviation). Styles are computed once, so there is no invalidation. **Implemented**.
  - `:focus`, `:focus-visible` and `:focus-within` read the focused element the document keeps
    (see keyboard input below). `:hover`, `:active` (the element under the pointer or being pressed, and its ancestors; the page
    keeps that state in the document and a change goes through the mutation log like a DOM edit,
    so it restyles through the dirty-tracking path; a document whose author sheets mention neither
    is not restyled when the pointer moves), `:link` and `:any-link` (`a` / `area` with `href`).
    `:visited` parses in selector lists and always matches nothing. Styling and queries never
    consult history. Each counts `(0,1,0)`. **Implemented**.
  - Pseudo-elements `::before` and `::after` (and the legacy `:before` / `:after`) with
    `content: normal | none | [<string> | counter() | counters() | attr() | url() | image-set() |
    <gradient> | open-quote | close-quote | no-open-quote | no-close-quote]+` (CSS Pseudo-Elements 4,
    CSS Generated Content 3). **Implemented** (partial). They parse only at the end of a complex
    selector (not inside `:not()`/`:is()`/`:where()`, not followed by a pseudo-class); other
    pseudo-elements make the rule invalid. Specificity: the pseudo-element counts like a type
    selector. A box is generated when `content` is not `normal` / `none` (an empty string counts)
    and `display` is not `none`; it inherits from its originating element and is the first
    (`::before`) or last (`::after`) child, inline, `inline-block` or block by its `display`. The
    DOM is untouched (box generation reads the pseudo styles from `StyledDocument::pseudo`). A
    single `url()`, `image-set()` or gradient item is a generated image (a `::before` / `::after`
    box sized at its font size when `width`/`height` are `auto`, painted with the chosen
    `image-set()` option's density; a gradient is an inline replaced box sized by the replaced
    element rules, the default object size 300 x 150 CSS px when no size is given, filled in its
    content box and clipped by `border-radius`; `object-fit` and `object-position` leave it
    filling the box); typed attributes and fallbacks use the normal substitution and URL taint
    checks. An element whose `content` is one image or gradient is replaced by it (an image once
    it has loaded, a gradient at once); other `content` values have no effect on elements.
    Gradient items in `::marker` content are not painted. Not generated for `<br>`. Caps: 64 KiB
    of text per pseudo-element (`MAX_CONTENT_BYTES`, longer strings are cut), 64 items per
    `content`, 256 stops per gradient with the shared calculation caps, and 4 MiB of generated
    text per document (later pseudo-elements generate no box; computed items are charged 32 bytes
    each there). `::first-letter` (also `:first-letter`) wraps the first letter of a block container's first
    line in an inline box (CSS Pseudo-Elements 4 §2.2 with the full Unicode 16.0.0 punctuation
    table: preceding punctuation of every P* category and preceding space separators Zs other
    than U+3000, following punctuation of P* except Ps and Pd with intervening Zs other than
    U+3000 and the word separators U+0020 and U+00A0, combining marks; collapsible preceding white
    space skipped and preserved space separators kept, any number of punctuation characters,
    `::before` text counts, plain block children and list items entered with their marker boxes
    ignored; not inline-blocks, tables or flex/grid); the allowed properties are font, color, line-height, text-transform,
    letter/word-spacing, text-decoration, text-shadow, vertical-align, background, margin,
    padding, border and border-radius, `initial-letter` and `float` (a floated letter becomes a
    block-level float with an anonymous block for the rest, so following lines wrap beside it
    and a block formatting context grows to include it).
    `::first-line` (also `:first-line`; CSS Pseudo 4 §2.1, CSS 2.1 §5.12.1) styles the first
    formatted line of a block container (`block`, `list-item`, `flow-root`, `inline-block`,
    `table-cell`, `table-caption`; not inline) and of its first in-flow plain block child,
    recursively (floats, empty and white-space-only children skipped; tables, flex/grid, list items
    and `flow-root` children end the search); not the text inside inline-blocks, tables, floats
    or out-of-flow boxes. The allowed properties are the font properties, `color`,
    `background-color`, `line-height`, `text-transform`, letter/word-spacing, `text-decoration*`
    and `text-shadow`, plus inline gradient layers (separate `vertical-align` and unrelated properties are
    ignored; custom properties are used by the rule's own `var()`s but not inherited by the
    line's elements). Elements on the line inherit from the first-line style, their own
    declarations win (a second cascade for the subtrees of blocks with rules); the nearest
    block with rules is used (it does not combine with the rules of outer blocks). Layout lays
    the first line out with the first-line styles (a bigger font moves the break), finds where it
    ends and lays the rest out with the normal ones; the first line's strut has the first-line
    `font-size` and `line-height`; the line is justified like any wrapped line; its
    `background-color` is one box behind the content of the line (font-ascent to descent of the
    first-line font). Approximations: `min-content` / `max-content` sizing ignores first-line
    styles; when the first line ends inside a word (`overflow-wrap`), `text-transform:
    capitalize` starts a new word at the cut; a marker with `::marker` rules and the text of
    flex/grid items keep their own style on the first line; `::first-letter` on the same block
    inherits from the first-line style (its relative sizes resolve against it).
    Caps: at most 1024 first-line styles per block with rules and 16 384 per document (later
    elements keep their normal style on the line; later blocks with rules get none); the search
    for the block of the first line visits at most 100 000 boxes and items.
    `::selection` supports `color`, `background-color` and `text-shadow` (inherited down the tree).
    `::target-text` styles the passages a `#:~:text=` fragment names with `color`, `background-color`,
    `text-decoration-*` and `text-shadow`, inherited down the flat tree with Chromium's violet
    background and black text as defaults (see links to text in `docs/features.toml`).
    `::placeholder` (CSS Pseudo-Elements 4 §3.4) styles the placeholder text of text fields
    (`input` of a text type) and `textarea`; first-line properties and `opacity` apply.
    Layout geometry is ignored, it inherits from the control, and the UA default is
    the grey `#757575` (`input::placeholder, textarea::placeholder` in the UA sheet); its rule
    takes part in the cascade and `getComputedStyle(el, '::placeholder')`; selectors for other
    elements match nothing.
- Cascade: origins, `!important`, specificity, source order, `style` attribute. **Implemented**.
  Budgets: 65 536 selectors per stylesheet (extra rules are dropped with a diagnostic) and 131 072
  in total.
- Inheritance and computed values for: display, color, background-color, margin, padding,
  border, width, height, font-size, font-weight, font-style, font-family, line-height,
  text-align, white-space. **Implemented** (minimal scope).
  - Lengths are clamped to ±1e7 px; font-size is limited to 0..=10 000 px.
  - `display: grid | inline-grid` lay out as grid containers (Layout, "Grid"); `display: grid-lanes |
    inline-grid-lanes` (CSS Grid 3) parse and compute; a `grid-lanes` container in column lanes (`grid-lanes-direction: column`, or
    `normal` unless only `grid-template-rows` has tracks) lays out its items in lanes (the grid columns): each auto item goes to the lane run with the lowest running position (every run within `fit-tolerance` of it ties — `normal` is 1em of the container's font, a percentage of the grid-axis content width, `infinite` ties every run — and the first tied run at or after the cursor wins; spans, `track-reverse`) and stacks at its own height (`row-gap`, `fill-reverse`, `align-content`); `justify-items` / `justify-self` align an item in its lane, and `align-items` / `align-self` in the stacking axis for the items that have free space there (the track opening below an item, which a spanning item or the end of the lane leaves; `flow-start` / `flow-end` follow the placement and fill directions, `stretch` grows over it); `grid-auto-flow: dense` backtracks into a skipped space (the first opening within the tie threshold of the lowest and before the item's normal position, over tracks of the same total size); an out-of-flow child's static position is the content box start of the stacking axis (not moved by `align-content`; with `track-reverse` it is the end of the lanes axis instead); a row lanes container lays out the rows of its explicit grid as the lanes, sized from the items measured at their shrink-to-fit inline size (every run within `fit-tolerance` ties — a percentage of the block-axis content size — and the first tied run at or after the cursor wins; `grid-auto-flow: dense` packs into a skipped space of a lane row; `track-reverse`, `align-content`; `fill-reverse` mirrors the items from the inline end and `justify-content` packs the stack; `align-items` / `align-self` align an item in the lanes — the block axis — with `stretch` growing an auto height over its rows, `first baseline` shifting a member down to the largest baseline of its start lane and `last baseline` placing it against the lane's block end, the container's own first and last baselines being those of the items intersecting its first and last non-empty lane (a row subgrid's items included), and `justify-items` / `justify-self` move it through the track opening after it in the stacking axis — the smallest one, the end of the lane reaching the inline content end — with `flow-start` / `flow-end` following the placement and fill directions; stacking-axis `stretch`, `justify-content`, stacking-axis `last baseline` and an item's percentage height in row lanes are not supported yet); a row subgrid's own row is the lanes' stacking row it takes, sized only by its items in that row (its whole content overflows, like a grid parent's rows; a numeric `repeat(<integer>, <line-names>)` in a subgrid template is still invalid); `display: flow-root` is a block that establishes a block formatting context; `display: contents` generates no box (the children and the `::before` / `::after` text take part in the parent's layout; computes to `none` behaviour on `br`, `img`, form controls, `iframe`, media, `canvas`, `meter`, `progress`, `hr`, `wbr`; on the root it is `block`); on SVG it follows CSS Display 3 Appendix B.2 (hoisted for renderable containers, text content children and `use`, `none` for the outer `svg`, `text` and other elements; SVG text content children always lay out inline, `<use>` renders its referenced element as shadow content, and never-rendered containers such as `defs` generate no box); `display: run-in` runs a box into the block that follows it (CSS Display 3 §5; the CSS 2 rule of the tests: collapsible white space and out-of-flow boxes are skipped, a run-in followed by a run-in or inline content lays out as a block, and only inline-only contents run in); multi-keyword `display` (`block flow`, `inline flex`, `flow-root list-item`, ...) maps to the legacy values, while `inline list-item` and `block ruby` are invalid (not supported; the single-keyword ruby display types are supported, see the ruby entry); `inline-block`, `inline-flex`, `inline-grid` and `inline-table` are atomic
    inlines (see Layout). `table`, `inline-table` and the
    `table-*` values (row groups, header / footer groups, row, column (group), cell, caption) are
    their own computed values (Layout, Tables); `border-spacing` (one or two non-negative lengths,
    inherited), `border-collapse: collapse | separate`, `caption-side: top | bottom` and
    `empty-cells: show | hide` (all inherited) and `table-layout: auto | fixed` (not inherited) are computed. `border-style: hidden` is its own
    value (no border, width 0; it wins conflicts in collapsed tables).
  - `flex-direction`, `flex-flow`, `flex-grow`, `flex-shrink`, `flex-basis`
    (`auto`, `content`, lengths, percentages), `flex`, `justify-content`, `align-items` and
    `align-self` are computed (see Layout, Flexbox), as are `flex-wrap` (also in `flex-flow`),
    `align-content`, `order`, `gap`, `row-gap` and `column-gap`.
  - Font metrics in layout: a face's ascent, descent and line gap are rounded to whole px at the
    used font size, as browsers do, so `line-height: normal` lines (18 px for 16 px Liberation Sans)
    and the boxes under them sit on whole pixels.
  - `white-space` supports `normal`, `nowrap`, `pre`, `pre-wrap`, `pre-line` and `break-spaces`
    (CSS Text 3 §3, §4): `pre-wrap` preserves spaces, tabs (`tab-size`, see below) and line
    feeds but wraps after spaces, and preserved spaces at the end of a line hang (they do not
    cause a wrap, count in neither fitting, alignment nor min-content, and also hang before a
    forced break); `pre-line` collapses spaces and tabs like `normal`, removes the spaces around a
    line feed and breaks lines at line feeds; `break-spaces` is `pre-wrap` without hanging, with a
    wrap opportunity after every preserved space. A run of spaces and tabs that overflows the line
    hangs as a whole (a tab ends its soft wrap segment, so such a run is several segments, and none
    of them wraps to a line of its own); in a right-to-left line the hung spaces stick out at the
    left. The other space separators (U+1680, U+2000..U+200A, U+202F, U+205F, U+3000) hang at the
    end of a line in wrapping text that is not `break-spaces`, also with collapsing `white-space`
    (they are never removed; not in `pre`, where they count, and not U+00A0). Deviations: hanging
    before a forced break is unconditional (spec: conditional). Whitespace-only text between
    table boxes (a table, row group or row) is dropped whatever `white-space` says.
  - `tab-size` (CSS Text 3 §4.2; `<number>` or `<length>`, non-negative, inherited, initial 8)
    applies to every mode that preserves tabs (`pre`, `pre-wrap`, `break-spaces`). A tab stays a
    tab character in the text and is laid out as a piece of its own: a number is that many
    advances of U+0020 including `letter-spacing` and `word-spacing` (fractions allowed), a length is used as is, and
    `0` gives tabs no width; stops are measured from the content edge, the first line's
    `text-indent` counting, and a segment that wraps to a new line is shaped again from the new
    origin. Also used for inline-block intrinsic widths. Negative values, percentages and `auto`
    are invalid; computed values are clamped to 1e7. Limits: `overflow-wrap` emergency breaks measure a tab as the
    font's tab glyph, not its stop; with `text-align: center/right/justify` stops are still
    measured from the unaligned line start; a tab at the end of a `pre-wrap` line hangs.
  - `line-break` (`auto`, `loose`, `normal`, `strict`, `anywhere`), inherited (CSS Text 3 §5.3);
    other values are invalid. `anywhere` adds a soft wrap opportunity between every two
    grapheme clusters (UAX #29), also around punctuation and spaces, unlike `break-all`, and
    counts in min-content (the widest cluster, not the widest word); never under `nowrap`/`pre`.
    `strict` keeps small kana and prolonged sound marks with preceding ideographs or kana.
    `normal` allows those breaks and `loose` adds iteration marks and selected punctuation.
    Other language conventions follow the default breaker. Soft wrap opportunities before and after an atomic inline are kept except next to
    no-break glue other than U+00A0 (U+0F12, U+202F, ...), a word joiner or a zero-width joiner.
    `auto`, `loose`, `normal` and `strict` are parsed and inherited but all break like `auto`
    (plain UAX #14, no per-strictness tailoring of small kana, iteration marks or punctuation).
  - `word-break` (`normal`, `break-all`, `keep-all`, `break-word`) and `overflow-wrap` /
    `word-wrap` (`normal`, `break-word`, `anywhere`), both inherited (CSS Text 3 §5.2, §5.5).
    `break-word` and `anywhere` break a word that does not fit a line of its own between shaped
    clusters (the word first moves to a fresh line); `anywhere` also makes the widest cluster, not
    the widest word, the min-content width of its text (`break-word` does not), so inline-blocks
    shrink-to-fit accordingly. `word-break: break-word` is `overflow-wrap: anywhere`. `break-all`
    treats letters and digits as ideographs in UAX #14 (so no break before closing punctuation or
    inside combining sequences, and Thai/other letters break between every letter); `keep-all`
    removes the breaks between two letters/digits, which this line breaker only has between
    ideographs, kana and Hangul. Deviations: chunks of a broken word are chosen from single-cluster
    widths (kerning ignored when deciding), edge widths of inline boxes inside the word are not
    counted when choosing breaks, and nothing breaks when `white-space`
    is `nowrap` or `pre`.
  - `hyphens: manual | none | auto` (inherited, initial `manual`, there are no
    hyphenation dictionaries) and soft hyphens (CSS Text 3 §5.4). U+00AD never stays in the
    text. Under `manual` or `auto` it is a soft wrap opportunity (not for `nowrap`/`pre`, not next to white
    space or a hyphen character, not at the start or end of a paragraph): a line broken there ends
    in U+2010 (U+002D when the font has no glyph for it), shaped in the font of the preceding text
    and counted in the fit (so a word part only fits if its hyphen does); otherwise it is
    invisible and zero-width, also in max-content. Min-content includes the hyphen of a part that
    ends at a soft hyphen. Under `none` it is dropped. Deviations: no hyphen is added by
    `overflow-wrap` emergency breaks.
  - `text-align: justify` stretches the free space of soft-wrapped lines (hanging spaces
    excluded); the last line and lines before a forced break use `text-align-last`. `text-justify`
    picks the opportunities. `inter-word`
    widens U+0020 / U+00A0 separators; `inter-character` (also the legacy `distribute`) adds
    the space between grapheme clusters (the shaper's clusters: never inside a combining cluster
    or ligature, and across inline element boundaries in visual order); `none` leaves justified
    lines at the start. `start` and `end` follow the writing direction. `match-parent`
    swaps these keywords when parent and child directions differ. `justify-all` is `justify` plus
    `text-align-last: justify` (the two longhands are set together, so a later
    `text-align-last` declaration wins). In table cells a quoted alignment character lines
    up the first matching shaped cluster per column. A missing character aligns the run end.
    The shift is clamped to available space. This pass does not widen columns, descend into
    nested blocks or reposition vertical lines.
  - Border styles: see "Border styles" below (`groove`, `ridge`, `inset`, `outset` are drawn solid).
  - Font families map to three generics: serif, sans-serif, monospace. The named families before the
    first generic keyword are also kept (`ComputedStyle::font_family_names`, at most 16 of at most 128
    bytes) for system fonts, see Text.
- UA stylesheet from the HTML Rendering section. **Implemented** (minimal scope)
- Units: `vw`, `vh`, `vmin`, `vmax` against the viewport; styles are recomputed on `View::resize`.
  `ch` is the advance of "0" and `ex` the x-height of the first available font of `font-family`: a web face (or, with
  system fonts on, a system face) whose `unicode-range` includes the space character is measured at style time
  through `lode_css::FontMetricsSource` (x-height from the `x` outline, `ch` from the `0` advance, 0.5em for a
  face lacking either; a web font that arrives restyles the page); otherwise the bundled face that `font-family` and
  `font-weight` select (constants in `lode_css::font_unit_ratios`, checked against
  the real fonts by a test; the metrics of a synthesized bold serif or monospace are the regular face's); in `font-size`
  they use the parent's font, in media queries and container queries the initial font (16px sans-serif). The OS/2
  `sxHeight` field is not read.
  **Implemented**. `lh` is the element's used line height (the parent's in `font-size` and
  `line-height`) and `rlh` the root's (the initial line height in the root's own `font-size` and
  `line-height`); `normal` is measured from the first available font of the element or root. Their
  computed values are unscaled, so CSS `zoom` applies once at layout; both are 0 in media and
  container queries. A changed root line height restyles the document.
- `calc()`, `min()`, `max()` and `clamp()` for lengths, percentages and numbers, in width, height,
  min/max sizes, margin, padding, border widths, font-size, line-height and border-radius.
  **Implemented**. Caps: nesting 16, 64 operands; division by zero gives an infinity or NaN
  (CSS Values 4 §10.9), clamped at computed-value time (§10.12). Specified values
  serialize math functions canonically (CSS Values 4 §10.13): simplified, nested `calc()`
  flattened, absolute units in px, terms sorted number, percentage and dimensions alphabetically,
  with `min()`/`max()`/`clamp()` arguments without an inner `calc()`, and `1 *` kept before a
  NaN- or infinity-containing product. `clamp()` accepts `none` as its first or third argument
  (CSS Values 4 §10.2), leaving that side open in every property and in colour channels
  (`clamp(none, VAL, MAX)` is `min(VAL, MAX)`, `clamp(MIN, VAL, none)` is `max(MIN, VAL)`, both
  `none` gives `VAL`) and serializing partially as `min()`/`max()`; negating a `clamp()` whose
  minimum exceeds its maximum keeps the minimum winning. A number or angle whose value needs relative units
  (`calc(10 + sign(2cqw - 10px) * 5)`) is resolved at computed-value time in numeric properties
  (z-index, order, opacity, flex factors, tab-size, line-height, scale, aspect-ratio,
  font-size-adjust, border-image-outset/width, counter-increment/reset/set, filter amounts,
  animation duration/delay/iteration-count and registered property values). Not yet resolved
  there: transform function numbers such as `scale()`, `column-count`, `orphans`/`widows`,
  `hue-rotate`, `font-weight` and `transition-duration`/`transition-delay`.
- `progress()` (CSS Values 5): **Implemented**. `progress(<value>, <start>, <end>)` in
  `calc()` and the other math contexts returns a number clamped to 0..1; a zero range returns 0
  and NaN returns 0. Numbers, angles and compatible time, frequency and resolution literals fold at parse time. Length and percentage arguments
  fold when the three linear combinations are collinear in unit space (same unit, compatible sums,
  or a scalar multiple such as `2em, 1em, 3em` or `50%, 0px, 100%`); mixed number/dimension
  arguments, wrong argument counts, non-plain expressions (bounded `min()`/`max()`/`clamp()` or
  `round()` terms) and non-collinear mixes are invalid at parse time. Not supported: ratios whose
  value depends on the used length or percentage basis (for example `progress(calc(10px + 5%),
  0px, 100px)`). Relative length arguments resolve at computed-value time in the numeric
  properties listed under `calc()` above; the same properties are not yet supported elsewhere
  (for example transform function numbers, `column-count`, `orphans`/`widows`, `hue-rotate`,
  `font-weight` and `transition-duration`/`transition-delay`).
  Same math caps (16 nesting, 64 terms) as the other math functions.
- Math functions part 2 (CSS Values 4 §10): `round()` (`nearest` default, `up`, `down`, `to-zero`; the
  step is optional only for numbers), `mod()`, `rem()`, `abs()`, `sign()` and the constants `e`, `pi`,
  `infinity`, `-infinity`, `NaN`, in every context that takes `calc()`. **Implemented** with limits:
  arguments must have the same type (number or length-percentage), otherwise the declaration is
  invalid. Number arguments and all-px arguments fold at parse time; with em/vw/... units they fold at
  computed-value time, and with a percentage the operation is evaluated at layout (`Calc::nl`).
  Arguments of a length `round()`/`mod()`/`rem()`/`abs()` must be plain sums (no nested
  `min()`/`round()`/...), only one such term fits in a sum, and it cannot be an argument of
  `min()`/`max()`/`clamp()` (all invalid). `sign()` of a length is accepted only for a single unit
  (e.g. `sign(-3em)`; `sign(10% - 3px)` is invalid). `sign()`, `abs()` and `progress()` of
  relative lengths are numbers resolved at computed-value time in the numeric properties listed
  under `calc()` above (not in transform function numbers, `column-count`, `orphans`/`widows`,
  `hue-rotate`, `font-weight` or `transition-duration`/`transition-delay`). At
  computed-value time NaN becomes 0 and
  infinities clamp to the property's range, including when a NaN propagates across mixed-unit
  sums, bounds and terms; division by zero is accepted everywhere (`calc(1 / 0)` is infinity).
  Scalar functions include `pow()`, `sqrt()`, `hypot()`, `log()`, `exp()`,
  trigonometric and inverse functions. Numbers in trigonometry are radians. Angles retain
  their type through arithmetic and can be used in transforms. Dimensional `atan2()` and
  `hypot()` require comparable units. These calls use the same term and depth budgets.
- `calc-size()` and `interpolate-size` (CSS Box Sizing 4 §7, formerly CSS Values 5 §10.4, §10.5):
  **Implemented**. `calc-size(<basis>, <calc>)` is accepted in `width`, `height` and their `min-` / `max-`
  forms (also through the logical size properties); `size` in the `<calc-sum>` stands for the basis.
  The basis is `auto`, `min-content`, `max-content`, `fit-content`, `any`, a `<length-percentage>`,
  a nested `calc-size()` (at most 8 deep) or `stretch`; `any` cannot use `size`
  in its calculation. A plain length-percentage basis is substituted into the calculation and a
  calculation without `size` or just `size` simplifies to a `calc()` or the basis at
  computed-value time; a keyword basis stays a `SizeKeyword::CalcSize` and resolves in block
  layout (`lode_layout::block`): `auto` is the available width (or the content's block size), the
  intrinsic keywords the content measure, `fit-content` the clamp of the available space,
  `stretch` the available dimension less margins and edges; percentages in the calculation
  resolve against the property's percentage basis and `size` against the basis. Flex, table and
  replaced boxes treat the keyword bases as `auto` / none (their own algorithms size them),
  with `stretch` available on both axes in block layout. `interpolate-size: numeric-only | allow-keywords` is
  inherited, parsed, computed and serialized. Transitions, CSS animations and Web Animations
  keyframes (`lode_css::transition`, CSS Transitions 1 / CSS Box Sizing 4 §7.2, §7.3) interpolate
  sizing values: a `<length-percentage>` and a sizing keyword (`auto`, `min-content`, `max-content`,
  `fit-content`, `stretch`) go through `calc-size()` when the after-change style (transitions) or
  the animated element's style (animations) has `interpolate-size: allow-keywords`, while
  `numeric-only` keeps them discrete (a half-way flip with `transition-behavior: allow-discrete`).
  A `calc-size()` interpolates with a `<length-percentage>` or a compatible keyword /
  `calc-size()` regardless of `interpolate-size`, and different keywords never interpolate.
  Preparation folds a nested basis into the outer calculation and substitutes a length basis as
  `any` or a de-percentified percentage basis as `100%`; the linear calculations then interpolate
  and the result is simplified like a computed `calc-size()` (a calculation without `size` becomes
  its length-percentage, exactly `size` becomes its basis), leaving a `calc-size()` in the
  non-`any` basis (or `any`); extrapolated calculations keep negative values in the computed
  value and clamp at zero in layout. **Not supported:**
  transitions or animations with a bounded or `round()`-like calculation or with `fit-content()` /
  `stretch()` keyword values (discrete), `calc-size()` in other length properties (beyond
  width/height, `flex-basis` and grid track breadths) and as the argument of `fit-content()`.
  `flex-basis` accepts `calc-size()` (also in the `flex` shorthand): a row item resolves
  it like a width, a column item uses its measured content size for a keyword basis. Grid track
  breadths (`grid-template-columns` / `rows`, `grid-auto-columns` / `rows`, `minmax()` and
  `repeat()`) accept `calc-size()`: a definite basis evaluates once at layout, while an
  intrinsic basis maps to its track sizing function and its calculation applies once to the
  base size for a minimum breadth or to the finite growth limit for a maximum breadth; `auto`
  and `stretch` use the grid container's content box when definite (else the content) and
  `fit-content` caps at the available space, and a content-sized track of an auto repeat
  applies its calculation to its hypothetical size. Caps: nesting 8 (checked again while layout
  resolves a basis), the usual 16-level and 64-term calculation limits;
  values clamp to ±1e7 px ([SECURITY_MODEL.md](SECURITY_MODEL.md)).
- CSS keyframe animations and scroll-driven timelines (`lode_css::animation`, CSS Animations 1,
  CSS Scroll-driven Animations 1): **partial** (not inherited). The `animation-*` longhands and
  shorthand, `animation-composition` (also in keyframes), `animation-timeline` (`auto | none |
  scroll() | view() | <dashed-ident>`),
  `animation-range` (`normal`, `<length-percentage>`, or a named range with an optional offset),
  `scroll-timeline-*` and `view-timeline-*` parse, compute and serialize. Every animation is
  resolved against its element's computed style and sampled in `lode_css::Transitions`; a
  scroll-driven one takes its progress from the timeline (`Transitions::set_timelines`, after
  each layout and scroll) instead of the clock, so `var()`, custom properties, pseudo-elements,
  fill modes, events and `getAnimations()` work for both. Scroll-driven animations report a
  scroll-driven `Animation.timeline` whose `duration` is `100%` (`AnimationTimeline.duration` is
  null for document timelines). Not supported: the `ScrollTimeline` and `ViewTimeline`
  constructors and progress-based timeline times (`getAnimations()` reports scroll-driven ones as
  running at time 0), timeline range names in keyframe selectors, `view()` on pseudo-elements,
  relative units in view-timeline insets, the `contain` range when the subject is larger than its
  scrollport, and active timelines in frame documents.
- Custom properties and `var()`: **Implemented**. Cascade and inheritance, fallback, cycle detection
  (Tarjan; every property in a cycle is guaranteed-invalid), invalid at computed-value time,
  `initial`, `inherit`, `unset`, and `var()` inside calc and shorthands. In custom properties `revert`
  and `revert-layer` act as `unset`. The security caps are listed in [SECURITY_MODEL.md](SECURITY_MODEL.md).
- `if()` (CSS Values 5): **Implemented**. `if(<condition>: <value>; ...; else: <value>)`
  is a substitution function like `var()`, parsed into branches (`MAX_IF_BRANCHES` 64, shared
  32-level nesting with the other substitution functions) and chosen at computed-value time. A
  condition is `else`, or a boolean expression (`not`, `and`, `or`, parentheses) of `style()`,
  `media()` and `supports()` tests. `style()` tests the element's own computed custom properties
  (`style(--name)` for any non-invalid value and `style(--name: value)` with whitespace-
  insensitive token comparison); its custom property names are dependency edges for ordering and
  cycle detection. `media()` evaluates a media feature or condition against the viewport and
  `Environment` of the style pass. `supports()` accepts a declaration or supports condition and
  is decided at parse time with the engine's real support. The first matching branch is
  substituted; when none matches and there is no `else`, an empty token stream is substituted
  (invalid at computed-value time for a normal property, an empty value for a custom property).
  `var()`/`env()`/`attr()`, sibling functions and nested `if()` work inside branches, and `if()`
  works in custom properties, `var()` fallbacks, `calc()`, `@supports` and generated `content`
  (the chosen branch is parsed as a content list at computed-value time, and untyped `attr()`
  there stays lazy for box generation). Malformed conditions,
  empty branches, unsupported tests and non-custom-property `style()` features make the
  declaration invalid at parse time. Not supported: `if()` in `@property`
  `initial-value`, and in `@media`/`@container` conditions; `style()` queries on regular
  properties; general-enclosed tests (invalid instead of false); media/print media other than
  the screen view. Style ranges compare one numeric custom property with one or two
  bounds of a compatible type, including in container queries. Relative units must match.
- `sibling-index()` and `sibling-count()`: **Implemented** (CSS Values 5). The zero-argument
  functions are substituted at computed-value time with the element's 1-based index among its
  element siblings and their count, as integer tokens, so they work in `calc()` and anywhere a
  number or integer is valid (sizing, margins, `z-index`, `order`, custom properties and
  shorthands) and in `@supports`. Positions come from the per-pass `SiblingIndex` (one O(n)
  pass); elements whose cascade uses either function are never style-shared, and inserting or
  removing a child restyles the parent subtree so siblings update. Malformed argument lists or
  unclosed calls make the declaration invalid at parse time. The originating element's
  index and count can supply counters displayed in generated content. Bare numbers are
  invalid as content items. Tree-dependent expressions require an element and cannot
  supply a computationally independent registered initial value.
- `@property`: **Implemented** (Properties and Values API 1 §2, §3 and §4). `syntax` is `*` or
  `|`-separated `<length>`, `<number>`, `<percentage>`, `<length-percentage>`, `<color>`, `<integer>`,
  `<angle>`, `<time>`, `<resolution>`, `<string>`, `<custom-ident>`, `<url>`, `<image>`,
  `<transform-function>`, `<transform-list>` and literal keyword components (an `<ident>` that is not a CSS-wide
  keyword or `default`) with `+` and `#`; keywords match identifiers ASCII case-insensitively and
  compute to the lowercase keyword. Any other syntax string, a missing `syntax` or
  `inherits`, a missing `initial-value` (unless `*`) and a non-absolute or `var()` initial value make
  the rule invalid (except that a relative `<url>` initial value is accepted and resolved against
  the sheet or document base URL). `CSS.registerProperty({name, syntax, inherits, initialValue})` validates the
  descriptor through the same parser into an `@property` rule of the document's registry: missing
  required members and symbol conversions throw `TypeError`; a missing `initialValue` is accepted
  for any syntax and makes the initial value the guaranteed-invalid value (recorded by the internal
  `-lodestone-initial-value: guaranteed-invalid` descriptor, since an authored `@property` rule
  still requires `initial-value` unless the syntax is `*`); an invalid name, syntax or initial
  value `SyntaxError`; a name already
  registered by script or an `@property` rule `InvalidModificationError`; and the caps
  `QuotaExceededError`. Any
  valid `@property` rule in the document's sheets counts as registered for duplicate checks, also
  inside `@media`. Unset properties take the initial value (found by `var()`, else the
  guaranteed-invalid value), `inherits: false`
  resets children to it, declared values are computed (lengths in px, times in s, resolutions
  in dppx, strings as written, colours resolved and serialized as `rgb()`/`rgba()`, URLs as
  canonical quoted `url("...")` tokens, absolute when the sheet parser resolved them against the
  sheet or document base; a relative URL from a style attribute or CSSOM stays as written, as for
  other URL properties) before they are inherited, and a value that does not match is invalid at
  computed-value time (`unset`). A `<url>` accepts a url token or `url(<string>)` without
  modifiers, and a tainted `attr()` URL is invalid at computed-value time. The last rule wins,
  also inside `@media` and `@supports`. Math functions are accepted for
  `<percentage>` (pure percentage math folds to one percentage), `<angle>` (canonical degrees),
  `<time>` (canonical seconds), `<resolution>` (canonical dppx), `<integer>` (rounded to the
  nearest integer, ties toward +infinity) and `<length-percentage>`
  values that mix lengths and percentages (a canonical `calc()`, relative units resolved at
  computed-value time); initial values must be computationally independent (absolute units only).
  `<transform-function>` is one transform function and `<transform-list>` is one or more (at
  most 32); both use the `transform` parser and compute the same way (lengths to px against the
  element, angles to degrees, aliases to two-axis forms, 3D functions to `matrix3d()`,
  percentages kept), serialize as canonical function lists, reject `none` (write
  `none | <transform-list>` to accept it), and their initial values use absolute lengths only.
  `<image>` accepts the engine's supported images: a `url()` (canonical quoted token, at most
  8192 bytes), a gradient (`linear-`, `radial-`, `conic-` and `repeating-` forms computed like a
  background gradient to canonical tokens, lengths resolved to px, angles to degrees,
  `currentcolor` kept, at most 256 stops) or an `image-set()` (canonical URLs, resolutions in
  dppx as `x`, at most 64 options); `none` is not part of `<image>` (write `none | <image>`),
  and `image()`, `cross-fade()`, `element()`, `paint()`, `src()` and gradient options of
  `image-set()` are unsupported and make the value invalid. Initial gradient values use absolute
  lengths or percentages only. Not supported: other syntax components, `<url>`
  modifiers, and a `font-size` set with `var()` for the `em` of registered values on the same
  element. Caps: 256 rules per
  stylesheet and 256 registrations per document, 256-byte name and syntax, 1024-token and 64 KiB
  initial value, 256 KiB of script registration source
  ([SECURITY_MODEL.md](SECURITY_MODEL.md)).- `@media`: **Implemented**. Media types `all`, `screen` and `print`, with `only` and `not`.
  Features: width, height and aspect-ratio (plain, `min-`, `max-`), orientation,
  `prefers-color-scheme` (light), `prefers-reduced-motion` (no-preference), `hover`, `any-hover`,
  `pointer` and `any-pointer`; `color` (8), `color-index` (0) and `monochrome` (0) with `<integer>`
  values; `color-gamut` (srgb), `prefers-contrast` (no-preference), `forced-colors` (none),
  `inverted-colors` (none), `dynamic-range` and `video-dynamic-range` (standard); `resolution`
  (the view's scale factor; `dpi`, `dpcm`, `dppx`, `x` and `infinite`). These display features are
  false in `@container` conditions. Range syntax; `and`, `or` and `not` with three-valued evaluation;
  unknown features evaluate false. Nested `@media` is supported, and queries are re-evaluated on
  resize. `<link media>` and `@import` media lists gate the whole sheet the same way.
  Nested media rules also work inside style rules. The `scripting` feature reports `enabled`
  or `none` from the document's scripting flag, including each frame's sandbox restrictions.
  A live `matchMedia` context reports enabled. `initial-only` never matches.
  Desktop values are fixed for
  `update` (fast), `display-mode` (browser) and `prefers-reduced-transparency` (no-preference).
- `@supports`: **Implemented**. Declarations (`(prop: value)`, true only when the cascade's own
  parser accepts the property and value; custom properties and `var()` values count), `not`, `and`,
  `or`, parentheses and `selector()` (one complex selector accepted by the selector parser).
  Values the parser accepts but the engine does not implement are false (none at the moment; table in `properties.rs`, remove an entry when implementing it); `overflow: auto | scroll` stay true. Unknown functions and other `<general-enclosed>` blocks are false; mixing `and` and `or` without
  parentheses drops the rule. Evaluated once at parse time; nests with `@media`.
  `font-tech()` and `font-format()` share the font loader's checks for OpenType features,
  variations, COLR v0, palettes and supported formats.
- Typed `attr()` accepts space and comma lists, `<url>` (`url` token or `url(<string>)` without
  modifiers, up to `MAX_URL_LEN`), URL-free images, transform functions and transform lists,
  and namespaced attribute names (`ns|attr`, `*|attr`, `|attr`) resolved at parse time through
  the stylesheet's `@namespace` map (`*|` matches namespaced attributes only; an undeclared
  prefix makes the attribute missing).
  Substituted values still carry URL taint, including values typed as `<url>`.
- `@page` parsing stores selectors, size, margins, rotation, bleed, marks and margin boxes.
  Limits per sheet are 256 rules, with 256 selectors and 64 boxes per rule. These descriptors
  have no effect on screen styles. There is no print renderer.
- `@layer`: **Implemented**. Named, anonymous (unique each time) and nested layers, dotted names,
  layer statements, in `@media` / `@supports` / other layers. Order per Cascade 5: unlayered beats
  layers, later layers beat earlier ones, a layer's own rules beat its sublayers, `!important`
  reverses it (earlier layers win, layered important beats unlayered important), `style`
  attributes beat layers. Order is by first appearance over all author `<style>` sheets; layer
  statements in a non-matching `@media` establish nothing. `revert-layer` and `revert` (Cascade 5 §7.3) on
  longhands and `all`: the declaration rolls back to the winning declaration of the earlier layers
  of its origin (layers from the current one on are ignored whatever their importance; the style
  attribute counts as above the unlayered rules; `revert` goes to the user agent sheet), `unset`
  when there is none; for a custom property they act as `unset`. In keyframes they are not
  supported. `all` takes a CSS-wide keyword and sets every longhand except `direction` and
  `unicode-bidi`. Leading named layer statements order subsequent imports. Imports accept
  `layer`, `layer(name)` and `supports()`. Capped at 1024 layers and at 131072 history entries
  looked at per element's rollbacks (see `SECURITY_MODEL.md`).
- `@scope` (CSS Cascade 6 §2.5): **Implemented**. `@scope [(<scope-start>)] [to
  (<scope-end>)] { rules }` with selector lists in both preludes (no pseudo-elements), the
  prelude-less form (scoping root = parent element of the `<style>` element, or the document
  element for a sheet without an owner node), `:scope` (a pseudo-class `(0,1,0)`; outside
  `@scope` it matches the document element), and `&` behaving like `:where(:scope)` (specificity
  zero, matching the scoping root) in scoped rules, `<scope-end>` and nested `<scope-start>`.
  `@scope` nests inside style rules (CSS Nesting 1 §3.3.1): its `<scope-start>` is relative to
  the nearest ancestor style rule (`&` refers to that rule's elements), its block contents are
  scoped rules and scoped declarations, and the CSSOM exposes it among the parent style rule's
  `cssRules`. Direct declarations in a top-level `@scope` are not supported yet. Style rules inside match the root and its
  descendants minus the limit elements (and their subtrees; a root inside a limit starts a new
  scope); selectors without `:scope` get an implicit `:scope ` descendant combinator (specificity
  zero, so the root itself only matches through `:scope`), and a leading `>`, `+` or `~` is
  relative to the root. Relative selectors in the `to` prelude and a nested `<scope-start>`
  accept the same leading combinators: `>` stays in the root's subtree, while `+` and `~` establish horizontal scope
  over the root's following element siblings (and their descendants); a sibling limit (`to
  (+ .b)` or `to (~ .b)`) excludes the limit and cuts off later siblings' horizontal scope, and
  a nested `<scope-start>` may root an inner scope at a following sibling. The scope-start
  selector adds nothing to the specificity. Scope proximity counts generational and
  sibling-element hops to the nearest root the selector matches through (a root itself is 0, a
  child or next sibling 1); it sorts after layers and specificity and before order of
  appearance; unscoped rules have infinite proximity. Nests in `@media`, `@supports`, `@layer`,
  `@container` and itself (an inner `@scope` is rooted at elements in the outer scope and its
  start is relative to the outer root). The CSSOM exposes kept blocks as `CSSScopeRule`
  (§2.5.1) with `start`, `end`, `cssRules` and `cssText`; malformed preludes are dropped when
  parsing and throw `SyntaxError` from `insertRule`. Caps: 64 `@scope` blocks per sheet (256
  tracked per document), 8 nested levels, 8 roots remembered per scope and element, and a
  match/evaluation budget (see `SECURITY_MODEL.md`).
- CSS Nesting Module 1: **Implemented** (lode-css parser, no cascade changes: nested rules are
  flattened into ordinary rules in source order). Style rules nest inside style rules
  (`.a { & .b {} }`, the relative forms `.a { .b {} }` and `> .b`, `+ .b`, `~ .b`, `&` in any
  position and any number of times: `.b &`, `&.c`, `& + &`), with selector lists on both levels.
  `&` is `:is(<parent list>)` (specificity of the most specific parent selector; a single parent
  selector is inlined, which has the same meaning); a top-level `&` is `:root`. Parent selectors
  that end in a pseudo-element are not represented by `&` (it matches nothing for them);
  `&::before` itself works. Declarations after nested rules (CSSNestedDeclarations) form their
  own rule that applies like `& { ... }`, so they keep their place in the cascade relative to
  the nested rules (`p { &.b { width: 2px } width: 3px }` gives 2px, as in the spec). `@media`,
  `@supports`, `@container` and `@layer { }` blocks nest inside style rules (their declarations
  apply to the parent selector, and they nest further); other at-rules (`@font-face`,
  `@keyframes`, `@counter-style`, `@property`, `@layer` statements, unknown ones) are invalid
  there and dropped with a diagnostic. An invalid nested selector drops only that nested rule.
  Caps: 16 levels (shared with `@media`), `&` expansion limited to 512 compounds and 8 levels
  of `:is()` per selector and 262144 added compounds per sheet (see `SECURITY_MODEL.md`).
  `@starting-style` and `@scope` nest too (their declarations apply to the parent selector in
  starting styles only, or as scoped declarations for `@scope`). In the CSSOM `CSSStyleRule` is
  a `CSSGroupingRule`: declarations before the first nested rule are its `style`, later
  declaration runs and nested rules are its `cssRules` (declarations after nested rules, and all
  declarations directly in a nested group rule, are `CSSNestedDeclarations` rules with `style`
  and `cssText`). Nested selectors serialize absolutized (`> .a` becomes `& > .a`),
  `insertRule` accepts nested rules and declaration runs (including nested `@scope`), and the
  16-level, 32768-rule and 2 MiB limits apply.
- `contain-intrinsic-size`, `contain-intrinsic-width`, `contain-intrinsic-height` and the logical
  `contain-intrinsic-inline-size` / `-block-size` (CSS Sizing 4 §5.1): **Implemented**. Grammar
  `auto? [none | <length>]` (non-negative length or `calc()`, no percentage); the shorthand takes
  one or two values (width, then height). Not inherited; computed to px and serialized by
  `getComputedStyle`. The size replaces the contents' size on a box with size containment
  (`content-visibility: hidden`, `container-type: size`; the width also for `inline-size`): the
  block size of an `auto` height in normal flow, a float, an inline-block or the root (`height`,
  `min-height`, `max-height` and `aspect-ratio` win), and the shrink-to-fit width of a float and an
  inline-block (the intrinsic width other layout modes ask for follows, `none` is 0). Limits: `auto` is parsed and
  serialized, but no last remembered size is kept, so the length is always used. Flex and grid
  items, cells and positioned boxes use the fallback for an unresolved auto height.
  Skipped `content-visibility: auto` boxes keep their normal
  layout (they are only left out of painting), so the property does not apply to them.
- `@container` size queries and `container-type`, `container-name`, `container`: **Implemented for size and scroll-state queries**
  (CSS Containment 3 §2, §3, §5; CSS Conditional Rules 5 §5.1, §6.3). `container-type: normal |
  [ size | inline-size ] || scroll-state`, `container-name: none | <custom-ident>+` (at most 16
  names) and the `container` shorthand (`<name>+ [/ <type>]`). `@container [<name>] <condition> { rules }` with the `@media` condition
  grammar: `width`, `height`, `inline-size`, `block-size`, `aspect-ratio` and `orientation`
  (plain, `min-` / `max-` and range syntax), `and`, `or`, `not`, nesting; `em` resolves against the
  container's font. A rule applies when its condition holds for the nearest ancestor container
  (the originating element for a pseudo-element; with a name, the nearest one with that name)
  against its content-box size; without such a container the rule does not match, even under
  `not`. All axes in the condition participate in selecting that ancestor, including both
  branches of `or`. An `inline-size` container answers width in horizontal writing and height
  in vertical writing. Block-axis, aspect ratio and orientation queries need a size container.
  `style(--name)` and `style(--name: value)` queries (also joined by `and`, `or`, `not` and
  combined with size features) compare the container's computed custom properties, inherited
  ones included, with whitespace-insensitive and numerically equal tokens; a registered
  property's initial value is used when it is not set, and its boolean form is true when the
  value differs from the initial value. A condition of `style()` queries alone selects the
  nearest ancestor element (also `container-type: normal`), filtered by the name; a condition
  with a size feature still needs a size container. `scroll-state(stuck: ...)`,
  `scroll-state(snapped: ...)`, `scroll-state(scrollable: ...)` and `scroll-state(scrolled: ...)`
  (also boolean forms, `none`, physical and logical edges/axes, `and` / `or` / `not` and nesting)
  query the nearest `scroll-state` container: `stuck` when a sticky box is shifted toward the
  edge, `snapped` when it is a snap target at its snap position, `scrollable` when its
  user-scrollable scrollport can still move past the edge/axis, and `scrolled` the direction of
  its most recent relative scroll (a wheel, key, touch, scrollbar, compositor or script `scrollBy`
  scroll; absolute scrolls do not change it, and no value matches on a non-scroll container)
  (logical values follow the query container's writing mode and direction, snapped block/inline
  the snap container's); scrollable queries select only a container scrollable on the queried
  axis and scrolled queries only a scroll container. Scroll state is snapshotted after layout
  (`lode_layout::stuck_states`, `lode_layout::scrolled_direction`, the snap positions and the
  scroll offsets) into `ContainerSizes::insert_scroll`, restyle runs when it changes (including
  scrolling), and the viewport is queried through the root element; unknown features are unknown
  (false). Containment: `inline-size` and `size` make the box's
  intrinsic inline size (shrink-to-fit, `fit-content`, flex basis) that of an empty box; `size`
  also gives an `auto` height of 0 for block boxes (the contents overflow). Style and layout are
  separate passes, so `lodestone` lays out with all `@container` rules false, records the container
  sizes (`lode_layout::container_sizes`), re-runs the cascade with them
  (`compute_styles_with_containers`) and lays out again, until the sizes stop changing or
  `MAX_STYLE_LAYOUT_PASSES` (4) passes have run; the last pass wins as it is. A document without
  `@container` rules takes one pass. **Deviations:** layer order declared inside `@container`
  counts whether or not the query holds; `@counter-style` inside `@container` is dropped;
  a scrollable query with a bare/`none` value requires a user-scrollable axis; `snapped` uses
  the settled snap position; snap state is not computed for the initial
  `style_and_layout` of an `<iframe>` document until its first refresh.
  **`contain` property** (CSS Containment 2 §2): **Implemented**. `none | strict | content |
  [ [size | inline-size] || layout || style || paint ]`, with `strict` = `size layout style
  paint` and `content` = `layout style paint`, parsed, cascaded and serialized (the computed
  keywords `strict` and `content` are kept; other combinations use canonical order `size` or
  `inline-size`, `layout`, `style`, `paint`). `layout` and `paint` establish
  an independent formatting context, a stacking context and a containing block for absolute
  and fixed descendants; `paint` clips painting, hit testing and scrollable overflow to the
  overflow clip edge (padding box, rounded corners and `overflow-clip-margin`), treating a
  `visible` axis as `clip` at used-value time. `size` and `inline-size` reuse
  `container-type`'s size containment (intrinsic size, `contain-intrinsic-*`, auto height
  0); `size` contains both axes, `inline-size` the inline axis. `style` scopes
  `counter-increment`, `counter-set` (including implicit `list-item` increments) and quote
  depth to the subtree (the element itself is outside) and has no effect without a
  principal box; blocks with `contain: style` are not reused by box reuse and styles with
  containment are not cached by the layout caches. `layout`, `paint` and size containment
  exclude non-atomic inline boxes and internal table (other than cells) and ruby boxes
  (size containment also tables and cells); atomic inline replaced boxes keep size
  containment and the size containment of `container-type` follows the same exclusions, and
  synthetic ruby boxes do not apply the element's containment; style containment applies to
  any element with a principal box. Tests: `lode-css/tests/contain.rs` and
  `crates/lodestone/tests/containment.rs`.
  **Container query length units** (CSS Containment 3 §6): `cqw`, `cqh`, `cqi`, `cqb`, `cqmin`
  and `cqmax` are valid wherever lengths are (also in `calc()`, `min()`, `max()`, `clamp()`,
  `font-size`, custom properties and `style` attributes). Physical units (`cqw`, `cqh`) and logical units
  (`cqi`, `cqb`) each use the nearest container supporting their axis. `cqmin` and `cqmax`
  use the smaller and larger logical values. Both size container types establish independent
  formatting contexts. Vertical block containers and flow roots stack content in columns.
  Each axis falls back to the viewport (`svw` / `svh`, which the engine does not distinguish from
  `vw` / `vh`) when no container is eligible for it or its size is not recorded (the first pass).
  An element never resolves the units against itself, a pseudo-element's nearest container may be
  its originating element. The container sizes are those of the previous pass, as for
  `@container`; a document that uses the units but has no `@container` rule is restyled when its
  first pass shows containers (`lode_css::needs_container_pass`: the sheets' source or a `style`
  attribute mentions `cq`; a false positive costs nothing without containers). Horizontal writing
  mode only, so `cqi` is `cqw` and `cqb` is `cqh`. Units in an `@container` condition resolve
  against the viewport, not the parent container. **Size containment in flex and grid:** flex
  items' flex basis and content-based minimum size, grid items' track contributions and the
  intrinsic inline size of a contained flex or grid container all come from the empty-box
  intrinsic size, and a `size` container's `auto` height is 0 for flex and grid boxes too (tests
  in `crates/lodestone/tests/container_units.rs`).
- Anchor positioning (CSS Anchor Positioning 1 §2.3, §3, §4.1, §5): **Implemented**. Explicit `anchor-center` works independently on either axis of a named anchor. `anchor-name:
  none | <dashed-ident>#` (not inherited), `position-anchor: auto | <dashed-ident>` (not
  inherited), `anchor-scope: none | all | <dashed-ident>#` (not inherited) and
  `position-area: none | <position-area>` (not inherited), and the `anchor()` and
  `anchor-size()` functions below, are parsed, computed and serialized by
  `getComputedStyle`. `<dashed-ident>` is case-sensitive, starts
  with `--` and has at least one more character, at most 256 bytes; `anchor-name` and
  `anchor-scope` take at most 16 comma-separated names. A longer name or list makes the
  declaration invalid. `anchor()` in `top`, `right`, `bottom`, `left` and `inset` of
  absolutely and fixed positioned boxes takes an optional `<dashed-ident>` name (omitted uses
  the `position-anchor` default anchor; `auto` has none, so the fallback applies), the
  physical sides, `inside`/`outside` (the inset's own or opposite side), `start`/`end`
  (resolved in the positioned box's containing block's writing mode and direction),
  `self-start`/`self-end` (in the positioned box's own), `center`, a percentage side and a
  fallback that is a `<length-percentage>` (including `calc()`/`min()`/`max()`/`clamp()` with
  anchor terms) or a nested `anchor()` / `anchor-size()` function (nested up to
  `MAX_ANCHOR_DEPTH` 8 anchor functions, and `anchor-size()` only where the property permits
  it). In CSSOM specified values (`element.style`), `anchor()` and `anchor-size()` take the
  name and side or size in either order and serialize with the name first
  (`anchor(--foo inside)`), keep percentages, `calc()` and nested anchor functions in
  fallbacks (unitless `0` as `0px`), simplify math functions that contain anchor terms
  (`calc(0.5 * (...))`, `calc(10% + anchor(...))`), and reject a use in a property that
  does not take the function. `anchor()` also works as a term of a math function in the
  inset properties. Layout resolves it against block-level anchors in the
  containing block element and its already laid out subtree (the nearest ancestor anchor is
  tried first, else the last in tree order), rejects anchors inside the positioned box and
  applies `anchor-scope` (`all` or names: an anchor defined in a scope element's subtree is
  visible only to its descendants, and those descendants match only anchors in the subtree);
  a missing, wrong-axis, out-of-scope or unacceptable anchor uses the fallback, else `auto`.
  `anchor-size()` in `width`, `height`, `min-*`, `max-*`, the margins and the insets
  (`top`, `right`, `bottom`, `left` and `inset`) of absolutely and fixed positioned boxes
  takes an optional `<dashed-ident>` name (omitted uses `position-anchor`; `auto` has none),
  an optional `<anchor-size>` keyword (`width`, `height`, `block`, `inline`, `self-block`,
  `self-inline`; omitted uses the axis of the property, so `width: anchor-size()` is
  `width: anchor-size(width)` and `margin-top: anchor-size()` is `height`) and a
  fallback that is a `<length-percentage>` or a nested `anchor-size()` function (and a nested
  `anchor()` in the inset properties; nested up to `MAX_ANCHOR_DEPTH` 8). Layout resolves it
  to the anchor border box's width or
  height (no axis match restriction): `block`/`inline` use the containing block's writing
  mode and `self-block`/`self-inline` the positioned box's. A missing, out-of-scope or
  unacceptable anchor uses the fallback, else the initial value (`auto` for sizes and
  insets, `0` for margins). It also works as a term inside `calc()`, `min()`, `max()` and
  `clamp()` (at most `MAX_CALC_ANCHORS` 8 terms per math function; `anchor()` terms are
  allowed only in the inset properties): layout replaces each term with the anchor's size,
  or its fallback (resolved recursively when it is a nested anchor function) evaluated
  against the property's containing block basis (else `0`) when the anchor is missing, out
  of scope, on the wrong side or the work budget is spent; nested anchor functions in
  fallbacks use the same lookup and work budget and at most `MAX_ANCHOR_DEPTH` 8 nested
  functions. Anchors outside that subtree (in an earlier
  containing block) and anchors generated by inline boxes are not found. `position-area`
  takes the physical, `x-*`/`y-*`, `block`/`inline`, `self-block`/`self-inline` and short
  logical/self keyword families (long logical keywords compute to short forms; mixing
  families or two tracks of one axis is invalid); layout finds the default anchor from
  `position-anchor` with the acceptable-anchor rules, builds the 3x3 grid from the
  pre-modification containing block and anchor box in the containing block's writing mode,
  uses the selected region as the containing block, resolves auto insets and margins to 0,
  and applies the area default alignment (centre, anchor-centre over the anchor box, or
  towards the non-specified side; towards the non-auto inset when only one inset is auto)
  and explicit `justify-self` / `align-self` of positioned boxes with `position-area`
  (`stretch` fills auto sizes). `position-try-fallbacks` (`none | [<dashed-ident> ||
  <try-tactic>]#`, at most 16 items), `position-try-order` (`normal | most-width |
  most-height | most-block-size | most-inline-size`), the `position-try` shorthand and
  `@position-try <dashed-ident>` rules (at most 1024 per sheet) parse, compute and
  serialize; the cascade computes up to 4096 fallback styles per pass with the rule's
  accepted properties applied (insets, margins, sizing, self-alignment, `position-anchor`
  and `position-area`; other declarations and `!important` are ignored, and unknown rule
  names add no option) and `flip-block` / `flip-inline` mirroring and `flip-start`
  swapping diagonally the insets, margins, `anchor()` sides (including `start`/`end` on
  both axes), `position-area` and `align-self`/`justify-self` in the box's writing mode. Layout tries the fallback styles
  when the base margin box overflows its inset-modified containing block (at most 1024
  fallback layouts per pass), using the first fitting option, or the largest available
  inset-modified containing block size for `most-width`/`most-height`/`most-block-size`/
  `most-inline-size` (the base style is one of the options, sorted stably), else the last
  fallback tried. Not supported: implicit anchor elements (popovers), `match-parent`, percentage sides resolved against the writing
  mode, overflow safe-alignment shifting;
  fallback declarations are applied to the positioned box only (descendants keep the base
  style's inherited values) and not to generated boxes (`::before`/`::after`);
  `@position-try` custom properties are also accepted to resolve `var()` there (a deviation
  from the accepted-property list of §6.4), and `flip-start` swaps the start sides
  diagonally (top↔left, bottom↔right; top↔right, bottom↔left in `vertical-rl`) without
  taking `direction` into account. Tests in `crates/lode-css/tests/anchor.rs`,
  `crates/lode-layout/src/tests/anchor.rs`,
  `crates/lodestone/tests/anchor_position.rs` and `crates/lode-fuzz/tests/regressions.rs`.
  Caps in
  [SECURITY_MODEL.md](SECURITY_MODEL.md).
- `font` shorthand: **Implemented**. Style, variant (`normal` and `small-caps`; `small-caps` sets
  `font-variant-caps`), weight, stretch (ignored), size with optional `/line-height`, and family.
  It resets the unset subproperties (including `font-variant-caps`, `font-variant-ligatures`,
  `font-variant-numeric` and `font-feature-settings`). The system font keywords `caption`, `icon`,
  `menu`, `message-box`, `small-caption` and `status-bar` are accepted only as the whole value
  (mixing them with other font components is invalid) and map to fixed longhands independent of
  the host: the bundled `sans-serif` family at 13px (`caption`, `menu`, `message-box`), 12px
  (`icon`, `status-bar`) or 10px (`small-caption`), weight 400, upright, with the other font
  subproperties reset to their initial values. The fixed mapping is a deliberate deviation from
  CSS Fonts 4 §7, which leaves system fonts to the platform. Computed values serialize as the
  resulting longhands.
- `font-feature-settings`, `font-variant-ligatures`, `font-variant-numeric`: **Implemented**
  (partial; inherited). `font-feature-settings: normal | <string> [<integer >= 0> | on | off]?
  [<start> <end>]?` (comma list; the string is exactly 4 printable ASCII characters; more than 32
  entries makes the declaration invalid; `<start>` and `<end>` are inclusive Unicode code point
  integers in `0..=0x10FFFF` with `start <= end`, omitted value means 1 and the feature applies
  only to characters in the range), `font-variant-ligatures: normal | none | [common-ligatures |
  no-common-ligatures] || [discretionary-ligatures | no-discretionary-ligatures] ||
  [historical-ligatures | no-historical-ligatures] || [contextual | no-contextual]` and
  `font-variant-numeric: normal | [lining-nums | oldstyle-nums] || [proportional-nums |
  tabular-nums] || [diagonal-fractions | stacked-fractions] || ordinal || slashed-zero`. They
  become OpenType features of the run (`liga`+`clig`, `dlig`, `hlig`, `calt`, `lnum` /
  `onum`, `pnum` / `tnum`, `frac` / `afrc`, `ordn`, `zero`; `none` turns the first four groups
  off) passed to harfrust in that order with `font-feature-settings` last, so it wins for a tag;
  `ComputedStyle::font_features` builds the list with each entry's optional Unicode range.
  `lode-text::FontContext::shape_features_ranged` splits text at range boundaries and shapes each
  run with the features active for its code points (at most 4096 runs, `MAX_RANGE_RUNS`);
  clusters remain byte offsets into the whole text and emoji variation selectors follow their
  base character's range. The features are part of the shaping cache key and are used for line
  shaping, intrinsic widths, tabs, hyphens and emergency breaks alike. A feature a face lacks is
  accepted and has no effect, as in browsers: the DejaVu faces have `liga`/`clig` (e.g. "fi",
  "fl", "ffi") and `dlig` ("st"), but no `tnum`, `onum`, `lnum`, `pnum`, `frac`, `afrc`, `ordn`
  or `zero` (their numerals are tabular already), so the numeric keywords only change text in a
  system or other face that has them. The `font-variant` shorthand also takes both properties'
  keywords (see the caps entry below). The `@font-face` `font-feature-settings` descriptor sets
  default features for the face with the same grammar and 32-entry cap, including inclusive
  Unicode code point ranges; a ranged default applies only to the characters in its range
  (shaping splits the face's text at the range boundaries under `MAX_RANGE_RUNS`) and the
  element's features win per tag (`normal` leaves the descriptor unchanged).
  Ligatures are not disabled for non-zero `letter-spacing` (see below).
- `font-kerning`: **Implemented** (inherited). `auto | normal | none`: `normal` adds `kern` 1 and
  `none` `kern` 0 to the front of the feature list (`auto`, the initial value, adds nothing, so the
  face's own kerning applies); `font-feature-settings` still wins for the `kern` tag.
- `font-size-adjust` is inherited. An optional metric (`ex-height`, `cap-height`, `ch-width`,
  `ic-width` or `ic-height`) selects the reference for a non-negative number or `from-font`.
  The latter resolves against the selected face before inheritance. An absent ideograph
  falls back to one em in both axes. The existing caps of 1000 on ratios and 10 000 px on
  used font sizes apply. The computed font size still determines em lengths.
- `math-depth`, `font-size: math` and `math-style` (MathML Core §4.3, §4.5,
  Appendix A) are implemented. The MathML namespace isolates script, fraction
  and root-index rules from embedded HTML. Display math defaults to normal,
  inline math to compact. Author declarations override the `scriptlevel` and
  `displaystyle` presentation hints. The two OpenType MATH script percentages
  give sizes relative to depth zero. Both must be in 1…100. Missing or invalid
  metrics and steps beyond these levels use the 0.71 factor. The existing
  512-step exponent cap and font size clamp apply. `math-depth` transitions and
  animates as an integer (`add()`, `auto-add` and integers resolve in the cascade
  first), and an animated depth rescales `font-size: math`.
  MathML layout has started: `display: block math` and `display: inline math`
  parse, compute and serialize; `mspace` uses its `width`, `height` and `depth`
  attributes; `mrow`, grouping elements and unknown MathML elements lay their
  children out in a row with aligned alphabetic baselines, margins, backgrounds
  and tree-order painting, and their preferred widths sum the children.
  `semantics` and `maction` show their first child only; legacy `mathcolor`,
  `mathbackground`, `mathsize` and `dir` attributes map to CSS. Fractions,
  radicals, scripts, stretchy operators, operator spacing, tables, out-of-flow
  MathML children, raising scripts and `math-shift` remain open.
  The tests cover computation in `lode-css/tests/css.rs` and painting in
  `lodestone/tests/mathml.rs`.
- `font-optical-sizing` and `font-variation-settings`: **Implemented** (inherited).
  `font-optical-sizing: auto | none` and `font-variation-settings: normal | [<string> <number>]#`
  (four printable ASCII tag characters, at most 32 settings, values clamped to ±1 000 000) parse,
  inherit, serialize and are reset by the `font` shorthand. With `auto`, layout passes the used
  font size in CSS px (after `font-size-adjust`) as `opsz` unless the settings contain `opsz`;
  `none` adds no implicit `opsz`. Explicit settings always override the basic font properties.
  `FontContext::vary_font` builds a `skrifa` instance for the normalized axis coordinates (axes the
  face lacks are ignored; the default face is used when no coordinate changes or past the cap),
  caches it in the page-wide variation registry (`MAX_VARIATION_INSTANCES` 4096, shared with
  frames) and returns its id for shaping, metrics and outlines. The `font-variation-settings`
  `@font-face` descriptor sets default axis values, applied after the basic font properties and
  overridden by `font-optical-sizing` and the element's settings. Variable web fonts receive
  `wght`, `wdth` and `slnt`, with `ital` used for faces without a slant axis. Explicit settings win.
  Feature value definitions follow origin, layer and source order across document sheets.
  Emoji presentation overrides preserve selectors and skin-tone modifier sequences.
- `font-variant-caps` and `font-variant`: **Implemented** (inherited). `font-variant-caps: normal |
  small-caps | all-small-caps | petite-caps | all-petite-caps | unicase | titling-caps`. The `font-variant` shorthand accepts the keywords of all seven
  sub-properties (ligatures, caps, alternates, numeric, east-asian, position and emoji) in any
  order, each group at most once: `normal` and `none` must stand alone (`none` turns the
  ligatures off and resets the other groups), and omitted sub-properties reset to their initial
  values. `inherit` and `initial` cover every longhand, and `getComputedStyle` serializes the
  shorthand in canonical order, expanding `none` when another group is set.
  The selected face's GSUB records determine whether the shaper receives `smcp`, `c2sc`,
  `pcap` and `c2pc`. Petite variants fall back to small capitals. A missing pair uses
  synthesis if allowed. After text transforms, lowercase becomes uppercase at 70% of
  normal size, with uppercase also scaled for the all-caps variants. Unicase and titling
  request `unic` and `titl`. Outside markers retain their own styling.
- `font-variant-position` uses native `sups` or `subs` on faces that advertise them. When
  missing, synthetic runs use 70% of the size and rise 0.35em or drop 0.2em. The decision
  is per primary face, so individual missing substitutions do not trigger synthesis.
- `text-transform`: **Implemented** (inherited). `none | [capitalize | uppercase | lowercase] ||
  full-width || full-size-kana` (each part once, `none` alone), applied after white-space
  processing and before shaping with Rust's full Unicode case mappings (the text may change length:
  `ß` becomes `SS`). `capitalize` titlecases the first letter or digit of each word (a word starts
  at the paragraph start, after white space or after an atomic inline, also across inline element
  boundaries; leading punctuation is skipped): the digraph letters (`ǆ` becomes `ǅ`), the Latin and
  Armenian ligatures (`ﬁ` becomes `Fi`) and `ß` (`Ss`) have their titlecase forms, other letters
  their uppercase one. `full-width` maps ASCII `!`..`~` to U+FF01..U+FF5E, U+0020 to U+3000, the
  cent, pound, not, macron, broken bar and yen signs, and the halfwidth katakana, Hangul and symbol
  forms (U+FF61..U+FFEE) to their wide counterparts; `full-size-kana` maps small kana (hiragana,
  katakana, katakana phonetic extensions, halfwidth katakana) to full-size ones, before
  `full-width`. In Greek text (`lang` of the nearest ancestor that has one is `el` or `el-*`)
  `uppercase` removes the tonos (`ά` becomes `Α`, `ΐ` becomes `Ϊ`; precomposed letters only, no
  disjunctive-eta exception). Deviations: no final-sigma rule, no other language-specific rules
  (Turkish, Lithuanian, Dutch `ij`, Irish), a composed-with-tonos sequence of base letter and U+0301
  is not rewritten.
- `letter-spacing`: **Implemented** (inherited). `normal` (0), a length or a
  percentage of the font size; computed as an absolute px length; negative values are allowed. The spacing
  is added after every cluster (including the last one of a run) in layout widths, intrinsic
  widths and the painted glyph advances. Deviation: ligatures are not disabled for non-zero spacing.
- `word-spacing`: **Implemented** (inherited). `normal` (0), a length or a percentage of the
  font size; computed as an absolute px length; negative values are allowed. Added after every
  word-separator cluster (U+0020, U+00A0, U+1361, U+10100, U+10101, U+1039F, U+1091F) in line
  breaking, intrinsic widths and painted glyph advances, also for preserved spaces in `pre`;
  collapsed-away spaces get none. `text-align: justify` adds on top.
- `text-indent`: **Implemented** (inherited). `[ <length-percentage> ] && hanging? && each-line?`,
  in any order; a length or percentage (of the block container's content width), also in `calc()`,
  and negative values are allowed. Without the keywords it indents the first line of each block
  container's inline formatting context only; `each-line` also indents the first line after a
  forced break (`<br>`, a preserved newline), and `hanging` inverts which lines are indented
  (together with `each-line`: every line after a soft wrap). It is included in the
  shrink-to-fit width of `inline-block`s for the lines it indents (percentages count as 0 there).
- `text-justify`: **Implemented** (inherited). `auto | none | inter-word | inter-character`,
  with `distribute` as the legacy alias of `inter-character` (serialized as
  `inter-character`). `auto` uses inter-character spacing on lines containing Han, kana or Hangul
  with no U+0020, and inter-word spacing elsewhere. See `text-align: justify` for the
  justification opportunities each value gives.
- `text-combine-upright`: **Implemented** (inherited). `none | all | digits [2-4]?`; in
  vertical writing modes `all` draws a shaped run horizontally inside a one-em cell of the
  column, scaled down when wider than one em; `digits` combines ASCII digit runs from two to the given maximum (default two). Runs longer
  than 256 bytes stay uncombined. With `all`, touching runs in adjacent inline elements on one line (zero-width edges only) share one cell. `text-autospace` (normal, auto, no-autospace and ideograph-alpha or ideograph-numeric or both) and
  `text-spacing-trim` (`normal | space-all | space-first | trim-start | trim-both | trim-all |
  punctuation`) use 1/8 em between ideographs/kana/Hangul and letters or digits, and
  half-advance trimming of blank halves between adjacent fullwidth punctuation, at line starts
  (`trim-start`, `space-first`, `trim-both`) and at line ends (`trim-both` always; `normal`,
  `space-first` and `trim-start` trim a closing punctuation at line end only when the line
  would otherwise not fit, the `allow-end` fit trimming, which also lets the line breaker keep
  the punctuation on the line); `trim-all` trims every fullwidth opening, closing and middle
  dot punctuation, and `punctuation` trims adjacent pairs only. Pairs and `trim-all` are
  applied while shaping runs; pairs split across inline element boundaries and line-edge
  trimming are applied when a line is finished, on lines separated by forced breaks as well.
  Only glyphs of a face with `halt`/`chws` (`vhal`/`vchw` in vertical text) are trimmed.
- Ruby layout, `ruby-position` and `ruby-align`: **Implemented** (both properties
  inherited). `display: ruby | ruby-base | ruby-text | ruby-base-container |
  ruby-text-container` parse, compute, serialize, blockify out of flow and work in
  `@supports`; the UA sheet styles `<ruby>`, `<rb>`, `<rt>`, `<rtc>` and hides `<rp>`. A ruby
  container generates one atomic inline segment per base (anonymous bases and annotations
  included, with their children collected); each segment has two synthetic block children
  (annotation then base for `over`; base then annotation for `under`), laid out by the ordinary
  block and vertical code, so the annotation is centred above (or below) its base and the line
  box grows to fit both. `ruby-position: over | under | alternate | inter-character`: `under`
  places the annotation below the base, `alternate` flips with the ruby nesting level, and
  `inter-character` is parsed and computed but drawn as `over`. `ruby-align: start | center |
  space-between | space-around` shifts the annotation over the base or widens its glyph
  advances to spread it. In `vertical-rl` the annotation is placed to the right of the base.
  `inline ruby` and `ruby inline` select inline ruby layout. Horizontal text annotations
  distribute spacing across clusters on each line. An annotation whose content is only atomic
  inline boxes ignores `line-height` (CSS Ruby 1 §3.2), so its strut does not add height. Vertical columns and atomic children retain
  natural placement. `block ruby` and `inter-character` placement are unsupported.
- Media and container size queries evaluate `env()` in length math using the current insets.
  The same insets reach picture sources, sizes conditions, module preloads and conditional font,
  palette, property and page rules. Safe-area changes reselect responsive images in the page
  and frames. Background and gradient positions accept calculated offsets on either edge,
  including two length units alongside a percentage.
  Substitution shares the prelude and nesting limits. The selected fallback can only
  shrink the token stream.
- External stylesheets (phase 6 M3.6): **Implemented** (partial, see the deviations). `<link rel=stylesheet href>` (`rel`
  token matching is ASCII case-insensitive; `alternate`, `disabled` and a `type` other than empty or `text/css` are
  ignored) and `@import url(...)` / `@import "..."` (only before other rules, `@charset` allowed first, with a media
  list) load from `data:`, `file:` (when `EngineConfig::allow_file_urls`, only from a `file:` document) and, for
  `http(s)`, the view's `Fetcher` through the redirect driver. `lode_net::policy` (destination `Style`) and the
  embedder's `ResourcePolicy` (also per redirect hop) decide; a policy block queues `ViewEvent::ResourceBlocked`.
  Sheets apply in tree order with `<style>` elements, a sheet's imports in place before its own rules. `media` on a
  link or import gates the sheet like an `@media` block: the sheet is loaded either way and follows the viewport. At
  most 8 import levels and 1024 sheets per page, 4 MiB per sheet, cycles skipped; `View::stylesheet_stats`.
  **Asynchronous loading: Implemented** (`LoadMode::Deferred`): `http(s)` sheets (also `@import`s of a late sheet and
  `<link>`s inserted or changed later) are fetched on the worker pool with a cancel token and generation, applied by
  `pump`, which restyles and relays out and queues `FrameInvalidated`; sheets stay in document order whatever the
  arrival order. The first paint of a page waits for the sheets pending at the build for at most 2 s from the start of
  the build (blank frame, no `FrameInvalidated`, `next_wakeup` = deadline), then paints with what arrived;
  `LoadFinished` waits for pending sheets and images; `stop()` and a new navigation cancel them. `LoadMode::Immediate`
  (default) keeps the deterministic inline fetch with the 2 s shared budget (a sheet past the budget then loads
  asynchronously); `ResourcePolicy` runs on a worker in `Deferred` mode and on the embedder thread in `Immediate`
  mode. **Deviations from the design:** the render block covers the first paint only and shows a blank page, not the
  previous page; no `load`/`error` events, no `rel=preload`; the design's "no `@import`" is lifted. Network sheets must be 2xx and, if they
  name a type, `text/css`. Decoded by BOM, HTTP charset, `@charset`, `<link charset>`, then the referrer's encoding (UTF-8 only at the time of this entry); `<base href>` is honoured
  (see the pointer entry: first `<base href>`, `data:` / `javascript:` / unparsable bases fall back to the document
  URL) for `<link href>`, the `@import` of `<style>` elements (now loaded, resolved against the base) and `<img src>`;
  `url()` resolves against the URL of the sheet it is written in (an imported sheet: its own URL; `<style>`: the
  document base) because the sheet parser makes it absolute (`parse_stylesheet_with_base`); a `url()` produced by
  `var()` substitution is not resolved that way. The loader checks CORS for `<link crossorigin>`
  and its imports. Alternate style sets are not implemented.
- Further selectors and properties: **Planned**

### Text

- **Implemented** bundled fonts. The generic `sans-serif` and `serif` are Liberation Sans and
  Liberation Serif, as in Chromium on Linux, and `monospace` is DejaVu Sans Mono. Named families
  also include Open Sans and the DejaVu faces. Bundled Noto Sans supplies `system-ui`. Liberation
  Sans substitutes for Arial, Helvetica, Verdana and Roboto, and Liberation Serif for Times New
  Roman. These are approximations, particularly for Verdana. Matching follows the CSS list in order. Within each family a web
  face wins, followed by an opt-in system match and then a bundled face. The same choice drives
  line breaks and the `ch` and `ex` units. See [licenses](../crates/lode-text/fonts/README.md).
- System fonts: **Implemented, opt-in** (`EngineConfig::system_fonts`, default false;
  `lode-shell --system-fonts`; `FontContext::with_system_fonts`). Discovery is `fontique` (fontconfig
  loaded with `dlopen` on Linux, so no build-time library; DirectWrite, Core Text elsewhere). A named
  `font-family` (the entries before the first generic keyword, tried in order) is matched
  case-insensitively against the system collection by weight, style and width
  (`font-stretch` or `font-width`). Generic families keep their bundled faces, and so does a list with no installed
  name. Faces load lazily and get new `FontId`s from 20 on. Fallback order: requested face, system faces
  matched by name, the DejaVu faces, system faces loaded earlier as script fallbacks, then a new lookup
  through the platform's fallback list for a rough script of the character (regular weight, upright).
  Caps: 64 system faces, 32 MiB per file, unparsable files skipped (`docs/SECURITY_MODEL.md`). Named faces
  support synthetic bold on static regular faces and variable wght and wdth axes, with explicit
  variation settings taking priority. Remaining limitations: locale-aware fallback. Output with
  system fonts on depends on the machine; tests, reftests and demos use the bundled fonts only.
- `@font-face` (phase 6 / long-term plan C, part 1): **Implemented** (partial). `lode-css` parses the rule
  (`font_face.rs`; also inside `@media`, `@supports` and `@layer`, dropped in `@container`) with `font-family`,
  `src` (`url()` with `format()` and `tech()`, `local()`), `font-weight` and `font-style` ranges, `font-stretch`
  (parsed, not matched), `unicode-range` (a tokenizer special case inside that declaration), `font-display`
  (parsed), `size-adjust` (a non-negative percentage, invalid descriptor dropped, clamped to
  `MAX_SIZE_ADJUST_DESCRIPTOR` 1000%) and `ascent-override`, `descent-override` and
  `line-gap-override` (`normal | <percentage>`, negative invalid, invalid descriptor dropped,
  clamped to `MAX_METRIC_OVERRIDE` 1000%); an invalid descriptor is dropped, an invalid rule dropped, entries that do not parse skipped.
  `lodestone` (`fonts.rs`, next to `images.rs`) loads a face only when some computed `font-family` names its
  family (also after a restyle or a resize that makes a `@media` rule apply): `data:` and `file:` synchronously
  before the first layout, `http(s)` on the worker pool with destination `Font` (mixed content blocked, the
  resource policy asked per hop, `ResourceBlocked` events with destination `Font`); the `src` list is tried in
  order, an entry that is blocked, unreadable, too big or not a font moves on. TrueType, OpenType, WOFF 1.0
  (zlib) and WOFF2 (Brotli, glyf/loca/hmtx transforms undone, `lode_text::woff2`), all rebuilt into an `sfnt` by
  `lode_text::WebFont`; `.ttc`/`.otc` collections and WOFF2 collections are rebuilt as a TTC and registered as
  one face, choosing among the usable member faces by matching `name` family and the rule's weight, style and
  width (midpoint of a weight range, or 400 when the rule leaves it to the font; the first member wins ties); a
  face skrifa rejects, without a usable character map or metrics, or a bad container is a failed load (unusable
  members of a collection are skipped). `lode-text` keeps the faces per page
  (`FontContext::fork`, `add_web_face`), tries them before system and bundled faces of the same
  family, matches style then weight per CSS Fonts 4 §5.2 (later rule wins ties) and picks the
  face per character from the `unicode-range` (sibling faces of the family, then the usual fallback).
  `font-display` is always `swap`: no invisible text; on arrival the page is laid out again, the shaped-text
  cache dropped and a frame invalidated, and `LoadFinished` waits for pending fonts. Variable axes are
  applied through `lode_text::FontContext::vary_font` instances shared by the page
  (`MAX_VARIATION_INSTANCES` 4096); the metric overrides replace ascent, descent and line gap in
  `FontContext::metrics` as ratios of the adjusted font size, and `size-adjust` scales the face's
  outlines, advances and metrics (overrides included) in shaping, metrics, decorations, outlines and
  `ex` / `ch` units. Not done: collection named instances and selecting a collection member by variation axes
  (the member's default attributes are used), WOFF 1.0 collection containers, `local()` sources, `font-stretch` matching,
  synthetic bold or oblique for web families, `@font-face` in `@container`, `FontFace` API,
  `font-display` timing. `font-feature-settings` and `font-variation-settings` descriptors set
  default features and axis values for the face, overridden by element properties;
  `font-feature-settings` accepts inclusive code point ranges that limit its defaults to the
  characters in them. Caps: 256
  rules per sheet and per page, 16 `src` entries, 256 `unicode-range` ranges, 256 faces per page, 16 MiB per
  font and 64 MiB of font data per page, 64 MiB decoded WOFF / WOFF2 table data (collections: up to 64 MiB + 512 KiB
  of headers, at most 256 faces and 64 tables per face), 16384 points per WOFF2 glyph (`docs/SECURITY_MODEL.md`).
  Fonts are fetched in CORS mode with same-origin credentials (CSS Fonts 4 section 4.9): a cross-origin `http(s)`
  font needs `Access-Control-Allow-Origin` (`*` or the page origin), else that `src` entry fails (see the CORS entry).
- Shaping (harfrust), metrics and outlines (skrifa): **Implemented** (minimal scope)
- Line-break opportunities (UAX #14, unicode-linebreak): **Implemented** (minimal scope). Kerning
  is lost across break points.
- `font-style: italic | oblique [<angle>]`: **Implemented**. Bundled Liberation and Open Sans use italic
  and bold italic faces, with their own advances and outlines. Other bundled faces use
  a synthetic oblique. Their glyph outlines
  are sheared about the baseline at paint time (14deg for `italic` and bare `oblique`, the given angle
  for `oblique <angle>` outside +-90deg is invalid, and clamped to +-30deg for synthesis); advances,
  shaping and layout are those of the upright text, decorations stay unskewed.
- Font fallback (CSS Fonts 4 §5, bundled faces; with system fonts on, see the order above): **Implemented**. When the requested face has no glyph for a
  character, `FontContext::shape` takes it from the first face with one in a fixed order:
  requested face, for a Liberation face the DejaVu face of its kind and weight, then DejaVu Sans,
  Sans Bold, Serif and Sans Mono. The unit is the grapheme cluster, so a
  base with its combining marks, a variation selector or a ZWJ sequence stays on one face (all of
  its non-invisible characters must be covered, else the first face that has the base character);
  white space, controls and invisible format characters stay on the preceding cluster's face. A
  character no bundled face has stays the `.notdef` tofu of the requested face. Consecutive
  clusters on a face are shaped together as a sub-run (each `ShapedGlyph` carries its `font`, and
  `cluster` stays a byte offset into the whole text), so line breaking, justification and
  letter/word-spacing work across boundaries unchanged. Kerning and ligatures do not cross a face
  boundary (each sub-run is shaped alone). Cost: pure ASCII text and text the requested face
  covers are one shaping call with no splitting (coverage is a per-face range table built on first
  non-ASCII use); at most `MAX_FALLBACK_RUNS` (64) sub-runs per shaped text, the rest of it then
  uses the requested face (tofu for what it lacks). Line height and baseline still follow the
  requested face. DejaVu Sans Mono and Serif lack some of what Sans has (for example Coptic),
  which now appears in Sans instead of tofu. Monospace has no bold face: a bold
  request gets a synthetic bold (see `font-synthesis`); system fonts are opt-in (above).
- Bidirectional text (UAX #9, CSS Writing Modes 3 §2): **Implemented** (partial). `direction: ltr |
  rtl` (inherited) and `unicode-bidi: normal | embed | isolate | bidi-override | isolate-override |
  plaintext` (not inherited) are parsed (other values are invalid). The HTML `dir` attribute maps
  to `direction` and `unicode-bidi: isolate` in the UA sheet (`ltr`, `rtl`, case-insensitive);
  `dir=auto` and `<bdi>` resolve the direction from the first strong character of their text
  (`lode-css` `bidi.rs`; skips `script`, `style`, `textarea`, `bdi` and elements with their own
  `dir`; none: ltr); `<bdo>` is `isolate-override`. Layout runs the algorithm per paragraph (text
  between forced breaks) with the `unicode-bidi` crate: the paragraph level comes from the block's
  `direction` (`unicode-bidi: plaintext` on the block: P2 / P3), inline elements with embed,
  isolate, override and plaintext become LRE/RLE, LRI/RLI, LRO/RLO and FSI with their closers
  (an override on a block wraps its content), atomic inlines are U+FFFC. Lines break in logical
  order; each line's runs are then reordered (L2, with L1 for trailing white space); RTL runs
  are shaped right to left (mirrored brackets, Arabic joining, L4) and cut at level changes. The
  start and end edges of inline boxes (padding, border, margin, background) follow the visual
  sides; an inline box split visually by reordering is painted as one rectangle over its extent.
  `text-align` `start` / `end` / `match-parent` and `text-align-last` resolve against `direction`
  at layout time (initial value `start`; `left` / `right` stay physical); an overflowing RTL line
  is aligned to its right edge; `text-indent` and an outside list marker are on the inline-start
  side (the UA sheet pads `ul` / `ol` with `padding-inline-start`, so every list whose computed
  `direction` is `rtl` gets the padding on the right). `direction: rtl` also applies to
  flex, grid and table layout (horizontal writing mode only): a flex `row` runs right to left
  (`row-reverse` left to right; `justify-content` `flex-start` / `start` pack at the right, auto
  margins and `gap` mirror; a column's cross-start, so `align-items` `flex-start` / `start`, and
  the order of its wrapped lines, is the right side), grid column line 1 is the rightmost (explicit
  placement, areas, `justify-content` / `justify-items` / `justify-self` `start` / `end` and the
  start margin mirror) and the first column of a table is the rightmost (`colspan`, collapsed
  borders, column backgrounds and `visibility: collapse` follow); `text-overflow: ellipsis` on an
  RTL block truncates at the left end. Caps: embedding depth 125, 4096
  inserted formatting characters per paragraph, 4096 runs per reordered line (see
  `SECURITY_MODEL.md`). Not supported: vertical
  writing modes and `text-orientation`, horizontal
  alignment of the static position of an out-of-flow child of an RTL grid container (it is
  still the left start of the content box; the flex case follows the direction), justification across
  reordered runs is per run as on LTR lines, the
  `::first-line` / `::first-letter` boxes are not bidi-aware beyond what falls out of the text,
  a forced line break inside an element with `unicode-bidi` restarts the embedding after it, a
  list marker's number is shaped left to right.
- Synthesized bold for the serif and mono families: **Implemented**. `FontContext::select_with`
  returns `SYNTHETIC_BOLD_SERIF` / `SYNTHETIC_BOLD_MONO` (face ids 4 and 5 that share the regular
  face's metrics, coverage and fallback) for `font-weight >= 600` when `font-synthesis-weight` is
  `auto`; sans has a real bold face and never synthesizes. The outline grows by half of
  `synthetic_bold_extra(size)` (Skia's fake bold: `size/24` up to 9px text, `size/32` from 36px) on
  every side (FreeType-style bisector offset of every point, limited miter; holes shrink), shifted
  right by that half, and every non-zero advance grows by the full amount, so layout and paint agree.
  Glyphs taken from another face by fallback are not emboldened. `ex` / `ch` and the font metrics
  are those of the regular face. Not done: emboldening glyphs from fallback faces, an optical
  correction for very small sizes.
- `font-synthesis` (CSS Fonts 4 §6.9) is inherited. `none` disables all synthesis. The
  shorthand accepts `weight`, `style`, `small-caps` and `position` in any order, each at most
  once. The corresponding longhands accept `auto` and `none`.

### Layout

- Box generation with anonymous blocks: **Implemented** (minimal scope). Block-in-inline hoists
  the block. Boxes deeper than 256 levels are dropped.
- CSS `zoom` (CSS Viewport 1 §4): **Implemented** (partial). `zoom: normal | reset |
  <number [0,∞]> | <percentage [0,∞]>` (`normal` and `0` compute to 1, percentages convert to
  a number, `calc()` accepted; legacy `reset` resets the effective zoom to 1; values clamp to
  `MAX_ZOOM`), not inherited. `ComputedStyle::effective_zoom` is the product down the tree (1
  for `reset` and inside SVG content; the outer `<svg>` keeps its ancestor zoom as a replaced
  element). Layout uses a copy of each element, pseudo-element and first-line style with
  the used values of lengths pre-multiplied by the effective zoom (`scaled_for_zoom`), leaving
  percentages and `auto` unchanged; replaced elements, background images and border images
  scale their natural sizes too. Computed values stay unscaled. In script `getComputedStyle`
  reports used values unscaled, `offset*`/`client*`/`scroll*` are unscaled (element scroll
  offsets are stored scaled; `Element.currentCSSZoom` returns the effective zoom, 1 when not
  rendered; `offsetParent` breaks at a different effective zoom), while
  `getBoundingClientRect`/`getClientRects` and `IntersectionObserver` return scaled rects.
  Hit testing uses the zoomed boxes. Tests: `lode-css/tests/zoom.rs`,
  `lode-layout/src/tests/zoom.rs`, `lodestone/tests/zoom_property.rs`,
  `lodestone/tests/hit_test.rs` and `lodestone/tests/cssom.rs`. Not done: per-element zoom
  inside SVG content (it resets to 1), zoom in nested frames, and SVG text content zoom.
- CSS 2.1 block layout with margin collapsing: **Implemented** (minimal scope). An
  over-constrained in-flow block width (§10.3.3) gives way on the end side of the containing
  block's `direction`: the right margin for `ltr`, the left one for `rtl` (block flow only; flex,
  grid, table and inline-block contexts keep the left-to-right resolution).
- Block formatting contexts (CSS 2.1 §8.3.1, CSS Display 3 §2.7): **Implemented** for margin
  collapsing. `display: flow-root`, `overflow` other than `visible`/`clip` on either axis,
  `inline-block`, flex items and containers, table cells and out-of-flow boxes (and
  the root) do not collapse margins with their in-flow children and are never collapsed
  through. Floats themselves establish one (`float` other than `none` in
  `establishes_bfc` in `lode-layout`'s `block.rs`, and `Flow::Float`). A BFC box in flow
  avoids the floats beside it (see Floats below) and is as tall as the floats it establishes
  (§10.6.7) unless its height is definite or size-contained. `contain: layout` and
  `contain: paint` establish an independent formatting context, a stacking context and a
  containing block for absolute and fixed descendants (see the `contain` property entry above).
  `transform` and `filter` do not establish one (they make a stacking
  context and a containing block), so margins collapse through them as in browsers.
- Inline text, greedy line breaking, whitespace processing, `text-align`: **Implemented**
  (minimal scope).
- Inline element boxes (CSS 2.1 §8, §10.8; `box-decoration-break: slice | clone`):
  **Implemented**. An inline element with a background, border, horizontal padding or horizontal
  margin is bracketed by `Open` / `Close` markers in the inline items. Its start and end edges
  (padding + border + margin) take width in the line, count when fitting and in
  min-/max-content widths, and never separate from their text at a line break; when the element
  is split over lines the start edge exists on the first fragment only and the end edge on the
  last (`slice`), or every fragment gets both (`clone`, whose end edges are reserved where a line
  breaks, so the break moves earlier; the margins stay outside every fragment's border box). `clone`
  is not applied in a bidi paragraph (right-to-left block or mixed-direction text), which slices,
  and not to multi-column column fragments (those always slice: multicol column fragments are not
  done); inline fragments are rectangular, so there is no per-fragment `border-radius` or
  `box-shadow` for `clone` to repeat (`border-image` follows the fragments: sliced at the break
  edges or repeated per fragment with `clone`). Each line gets one fragment per element
  that paints a background or border (`LineBox::inline_boxes`), covering the element's own font
  ascent above to descent below the baseline plus vertical padding and border, painted outer
  first, before the element's text (background, then solid borders with per-side colours; the
  inline's `opacity` fades both like its text). Inline gradients use the fragment's boxes
  for local positioning and the viewport for fixed attachment outside transformed or filtered
  groups. They restart on each line. Text clipping and blend modes for these layers remain
  unsupported. Vertical padding, border and margin never change the
  line height. Deviations: `border-radius` is ignored on inline fragments (rectangular), border
  styles other than `solid` are not drawn, an element's own font and `line-height` do not enlarge
  the line when it has no text, a block inside an inline element ends the element's box (it is not
  re-opened after the block), and such a block still takes the inline elements' `opacity` (one
  group of its own) and, from the outermost `position: relative` one, its `z-index` (so it paints
  in that element's layer). See
  `vertical-align` below.
  Tabs in `pre` advance to multiples of 8 characters.
- Min and max sizes (`min-width`, `max-width`, `min-height`, `max-height`; CSS 2.1 §10.4, §10.7)
  and `box-sizing: content-box | border-box`, for block boxes: **Implemented**.
- `<details>` and `<summary>` (HTML §4.11.1, §15.5.4): **Implemented** (partial). The UA sheet makes the
  first `summary` child of a `details` a `display: list-item` with `list-style: disclosure-closed inside`
  (`disclosure-open` under `details[open]`; both are predefined counter styles, drawn as the glyphs
  U+25B8 / U+25BE) and `counter-increment: none`. The summary slot holds the first `summary` child;
  the content slot is the `::details-content` pseudo-element (`lode-css` selector, cascade and
  computed style; `lode-layout` box generation) wrapping every other child including text, generated
  for open and closed `details`. `::details-content` inherits from the `details` element and accepts
  every supported property (display, background, margins, padding, custom properties, ...); its
  display can be `none`, `contents`, `block`, flex, grid, table or inline-level (`display: contents`
  and `display: inline` still respect `content-visibility: hidden`). The UA sheet sets it to
  `display: block; content-visibility: hidden` closed and `content-visibility: visible` open, so a
  closed `details` renders only its summary while the wrapper's own box, background, margins and
  size still apply; `getComputedStyle(details, "::details-content")` reads its computed style.
  The slot children keep inheriting from the `details` element (like slotted children), not from
  the pseudo-element's declarations. Without a `summary` child a generated
  "Details" block (`::before`, glyph in its text) is the default summary. A primary press and release
  on the summary or a non-interactive descendant (not links, controls, `label`, ...) flips `open`
  through the DOM mutation API (restyle and relayout by the dirty tracking, `FrameInvalidated`); the
  first summary is focusable (Tab like a link) and Enter / Space toggle it. `name` groups are exclusive:
  opening one closes the others, and at load only the first open one of a group stays open.
  Later changes to open and name enforce exclusivity and coalesce toggle events. The host of a
  generated summary handles Tab, Enter and Space. Find and fragment navigation can reveal hidden
  matches. Remaining deviations include disclosure animations and transitions on `::details-content`.
- List markers for `display: list-item`: **Implemented**. `list-style-type` none, any counter
  style (see "CSS Counter Styles 3" below: every predefined style of §6 and §7.1, `@counter-style`
  rules and `symbols()`) or a string; the `list-style` shorthand; `ol start`, `li value`, `ol reversed`. `list-style-position: outside` draws
  the marker left of the content box; `inside` makes it the first inline of the first line (in the
  first line of the first plain block descendant; before a table, flex container, scroll container
  or atomic box it gets an anonymous line of its own), with bullets as the glyphs U+2022 / U+25E6 /
  U+25AA instead of shapes. An outside image marker has its natural size, 7 px beside the content with its bottom
  edge on the baseline (a tall one does not make its line taller), an inside one is an inline image; `list-style-image` takes a `url()`
  or an `image-set()` chosen by the device pixel ratio. The markers are the value of the
  implicit `list-item` counter (next item), so `counter-reset: list-item`, `counter-increment:
  list-item`, `counter()` / `counters()` on `list-item` and `ol start` / `reversed` / `li value`
  interact as in CSS Lists 3; the one non-unified part is that a `display: list-item` generated
  by `::before` / `::after` increments the counter but has no marker.
  `::marker` (CSS Pseudo 4 §4.2, CSS Lists 3 §3.1.1): **Implemented** (partial). `li::marker` /
  `::marker` (double colon only, last in the selector) match the marker of a `display: list-item`
  element (any element, not just `li`). The properties that apply to `::marker` (CSS Lists 3
  §3.1.1: font properties and the `font` shorthand, `line-height`, `white-space`, `direction`,
  `unicode-bidi`, `text-combine-upright`, `color`, `content`, `quotes`, animation and transition
  properties, inherited text properties such as `text-transform`, `letter-spacing`,
  `word-spacing`, `text-shadow`, `text-decoration-skip-ink`, `text-emphasis-*`, `hyphens`,
  `word-break`, `overflow-wrap`, `line-break`, `tab-size`, `cursor`, `visibility`,
  `pointer-events`, `-webkit-text-fill-color`, `-webkit-text-stroke-*` and `paint-order`) are
  cascaded; every other property keeps its initial value, and the inherited ones come from the
  list item. The UA defaults `unicode-bidi: isolate; font-variant-numeric: tabular-nums;
  white-space: pre; text-transform: none` apply. `content`: `normal` keeps the `list-style-type`
  marker, `none` removes the marker, strings, `counter()`, `counters()`, `attr()` and quotes
  replace its text as is (no added `". "`), also with `list-style-type: none`; evaluated at the
  item, before its children. Works for `outside` and `inside`. `getComputedStyle` exposes the
  marker's `display` (`inline` for inside, `inline-block` for outside) and its resolved
  `width`/`height` (text line metrics, a bullet's box, an image's natural size with the baseline
  position for an image content item; `auto` when no marker box exists); `all: revert` restores
  the default style. `::first-letter` ignores marker boxes and descends into list items. Limits:
  an outside marker is one unwrapped run in the marker's font and colour (`white-space`,
  `text-transform` and `letter-spacing` only take effect for `inside` markers); bullets scale
  with the marker's `font-size`; `::marker` has no pseudo-classes and no box properties; gradient
  items in `::marker` content are not painted; `::before::marker` / `::after::marker` selectors
  are not supported.
- CSS counters and quotes (CSS Lists 3 §4, CSS Content 3 §2): **Implemented**.
  `counter-reset` (`none | [<name> <integer>? | reversed(<name>) <integer>?]+`), `counter-increment`
  and `counter-set` (`none | [<name> <integer>?]+`, at most 64 entries, integers saturate at the
  `i32` range, applied in that order), `counter()` /
  `counters()` in `content` with any counter style (see "CSS Counter Styles 3" below; `none`
  gives nothing, an unknown name is decimal), `attr(<name>)` (string form: the
  originating element's attribute, empty when missing), `open-quote`, `close-quote`,
  `no-open-quote`, `no-close-quote` and `quotes: auto | none | [<string> <string>]+` (inherited;
  `auto` is the English “ ” ‘ ’, the language is not consulted; deeper levels reuse the last
  pair; `close-quote` at depth 0 generates nothing). `<q>` generates quotes through the
  user-agent sheet. Counters are computed in box generation, not in the cascade: they depend on
  the tree order of elements that generate boxes (`display: none` subtrees, and the
  pseudo-elements of `display: none` elements, neither reset nor increment), which the cascade
  does not know, and generation is already the single document-order walk. A counter lives in
  its parent's child list (the element, later siblings, their descendants, and the parent's
  `::before` / `::after`); a reset by a sibling replaces it, a reset in a descendant nests.
  `reversed(<name>)` creates a reversed counter (CSS Lists 3 §4.1): it counts down on the
  implicit `list-item` increment of `display: list-item` (including `ol reversed`), and without
  an `<integer>` its starting value is calculated at layout time per §4.4.2 from the negated
  increments of its whole scope up to the first `counter-set` (a document with such a counter is
  generated twice: a recording pass and the pass using the calculated values; its boxes are not
  reused across passes while it has one). Reversed counters without a starting value use a
  lookahead log of at most `MAX_REVERSED_LOG_EVENTS` (262 144) events and
  `MAX_REVERSED_LOG_OPS` (1 048 576) operations; beyond it later starting values are 0.
  Not supported: counters on elements deeper than the 256-level box generation limit (they
  generate nothing). Caps: 64 counter entries per property, 64 `content`
  items, 64 KiB per generated string, 65 536 counters in scope at once, `counters()` joins at
  most 256 nested counters (one per frame), 4 MiB of computed generated text per document
  (later computed items generate nothing).
- CSS Counter Styles 3 (`@counter-style`, predefined styles): **Implemented** (partial).
  `lode-css` `counter_style.rs`. The algorithms of §3.1 (`cyclic`, `fixed [<integer>]`,
  `symbolic`, `alphabetic`, `numeric`, `additive`, `extends <name>`) with `negative`, `prefix`,
  `suffix` (default `". "`), `range` (`auto` per system, lists, `infinite`), `pad`, `fallback`
  (default `decimal`; a value outside the range or one the algorithm cannot represent uses it,
  and fallback loops end in decimal) and `speak-as` (parsed, ignored). Symbols are strings and
  identifiers; a `url()` symbol makes the descriptor invalid, so do invalid rules (a system
  without the symbols it needs, `extends` with `symbols`, additive weights not strictly
  descending). The anonymous counter style `symbols([<symbols-type>]? <string>+)` of §4 is
  accepted by `list-style-type`, `list-style`, `counter()` and `counters()`: its optional system
  is `cyclic`, `symbolic`, `alphabetic`, `numeric` or `fixed` (default `symbolic`, `fixed`
  starts at 1, `alphabetic` and `numeric` need two symbols); it has an empty prefix, a single
  space suffix, range `auto`, `decimal` fallback, `-` negative and no padding. Only strings are
  accepted: `<image>` symbols are not supported and make the function invalid, like a `url()`
  symbol in a descriptor. It is held by `ListStyleType::Symbols` (`SymbolsStyle`); computed
  serialization writes `symbols(` with the system keyword only when it was given and the
  strings CSSOM-escaped, and uses the same symbol count and length caps. Cascade: later rules with the same name win (UA sheet first, then author sheets in
  order; `@media` is evaluated, `@layer` order is ignored); `decimal`, `disc`, `square`,
  `circle`, `disclosure-open`, `disclosure-closed`, `none` and CSS-wide keywords cannot be
  defined; `extends` cycles, an unknown target and chains deeper than 16 extend `decimal`.
  Predefined styles of §6 are a Rust table of the same rules (`builtin_rules`): decimal,
  decimal-leading-zero, the positional digit sets (arabic-indic, persian, bengali, devanagari,
  gujarati, gurmukhi, kannada, malayalam, oriya, tamil, telugu, thai, lao, tibetan, myanmar,
  khmer / cambodian, mongolian, cjk-decimal), lower- / upper-alpha and -latin, lower-greek,
  lower- / upper-roman, armenian / upper-armenian / lower-armenian, georgian, hebrew, hiragana,
  hiragana-iroha, katakana, katakana-iroha, cjk-earthly-branch, cjk-heavenly-stem, and the
  bullets disc, circle, square, disclosure-open, disclosure-closed. The complex longhand East
  Asian styles of §7.1 are implemented with the extended-range algorithm of §7.1.2:
  `japanese-informal`, `japanese-formal`, `korean-hangul-formal`, `korean-hanja-informal`,
  `korean-hanja-formal`, `simp-chinese-informal`, `simp-chinese-formal`, `trad-chinese-informal`
  and `trad-chinese-formal`, plus their current names and aliases (`japanese`, `korean-hangul`,
  `korean-hanja`, `simp-chinese`, `trad-chinese`, `cjk-ideographic`). They use groups of four
  digits, digit and group markers, the drop-ones and zero rules (and Korean spaces between
  groups) over the range ±(10^16 − 1), with `cjk-decimal` outside; an author rule can `extends`
  one of them. The predefined `ethiopic-numeric` style of §7.2 is its own algorithm: two-digit
  groups from the least significant digit, dropping the digits of zero groups and of a 1 in the
  most significant or an odd-indexed group, ፻ after odd non-zero groups and ፼ after even groups
  except group 0; range 1 infinite, suffix `"/ "`, and zero and negatives use the `decimal`
  fallback; an author rule can `extends` it too. Used by `list-style-type`
  (and the shorthand, with strings), `counter()` / `counters()` and `::marker`; a marker is
  `prefix` + representation + `suffix` of the named style (suffix `" "` for the bullets, `"/ "` for
  `ethiopic-numeric`, `、` for the Japanese and CJK branch/stem styles and the §7.1 Japanese and
  Chinese styles, `, ` for the Korean styles). An unknown name is `decimal`. Not supported: the
  additional styles such as `lower-hexadecimal` (unknown names, so decimal), image symbols and
  speech; `symbols()` accepts strings only.
  Deviations: implementing the optional extended range of §7.1.2 means values above 9999 use
  longhand groups rather than the required implementation's `cjk-decimal`; pad counts `char`s
  and not the negative sign (`-03`); `lower-latin` /
  `upper-latin` are the same value as `lower-alpha` / `upper-alpha`, so an author rule named
  `lower-latin` is not used. Caps: 256 rules per stylesheet and 1024 per document, 256 symbols
  per rule, 64 bytes per symbol, 16 ranges, pad at most 64, `extends` / `fallback` chains of 16,
  512 symbols in an additive or symbolic representation (a larger value uses the fallback).
- `display: inline-block`: **Implemented**. Atomic inline with shrink-to-fit width from intrinsic
  min-content and max-content sizes (memoized, linear). Aligned with `vertical-align` (below); its baseline is that of its last line box, or its bottom margin edge when it has none or `overflow` is not `visible`. The content
  shares the counters in scope (CSS counters scope like any other box). An `inline-grid` is atomic like it.
- `baseline-source: auto | first | last` (CSS Inline Layout 3 §4.2.1): **Implemented** on
  `inline-block`, `inline-flex`, `inline-grid` and `inline-table` boxes. `auto` keeps the last
  line for an `inline-block` and the first baseline for the others; `first` / `last` pick the
  first / last baseline of the box's contents, or its bottom margin edge when it has none (scroll
  containers keep the bottom margin edge). Parsed, inherited as no, computed, serialized and
  answered by `@supports` / `getComputedStyle`.
- `alignment-baseline` (CSS Inline Layout 3 §4.2.2) and `dominant-baseline` (CSS Inline
  Layout 3 §4.1): **Implemented**. `alignment-baseline: baseline | <baseline-metric>` (not
  inherited, initial `baseline`, no legacy `auto`) and `dominant-baseline: auto |
  <baseline-metric>` (inherited, initial `auto`; `auto` is `alphabetic`, or `central` in
  vertical writing modes with mixed or upright `text-orientation`), with `<baseline-metric>`
  `text-bottom | alphabetic | ideographic | middle | central | mathematical | hanging |
  text-top`; parsed, computed, cascaded, serialized and answered by `@supports` /
  `getComputedStyle`. On inline boxes and atomic inlines the matching baselines are aligned
  (`alignment-baseline: baseline` uses the parent's dominant baseline, an explicit value
  overrides it, and a parent's dominant baseline is the default alignment baseline of its
  inline contents); atomic inlines synthesize their baselines from the margin box (CSS Inline
  Layout 3 §A.3). Deviations: `middle` and `mathematical` use the x-middle baseline (the
  mathematical baseline has no metric table), `central` the midpoint of the content area,
  `hanging` the §A.2 0.6em fallback, and `ideographic` the text-under baseline; the legacy
  SVG aliases `text-before-edge` / `text-after-edge` are accepted as `text-top` / `text-bottom`
  and serialize canonically; `vertical-align` is not
  expanded into `alignment-baseline` / `baseline-shift` (its `top` / `bottom` still align
  with the line box, its `sub` / `super` and lengths still shift, it resets `baseline-source` and
  `alignment-baseline`, and its `text-top` / `text-bottom` / `middle` keywords keep the
  CSS 2.1 offsets while `alignment-baseline` is `baseline`, also in vertical writing
  modes); table cells and flex and grid items ignore both properties.
  Tests in `lode-css/tests/css.rs` and `lode-layout/src/tests.rs`.

- Flexbox (CSS Flexbox 1 §9): **Implemented**. `display: flex | inline-flex`;
  `flex-direction` (all four values), `flex-grow`, `flex-shrink`, `flex-basis` and the `flex`
  shorthand; `justify-content` (`flex-start`, `flex-end`, `center`, `space-between`,
  `space-around`, `space-evenly`, `start`, `end`); `align-items` / `align-self` (`stretch`,
  `flex-start`, `flex-end`, `center`, `baseline`, `last baseline`, `start`, `end`); auto margins; `min-*` /
  `max-*` clamping with the freeze loop; the automatic minimum size of items (`min-width: auto`);
  anonymous items for text; items are blockified; `flex-wrap` with multi-line containers (lines
  collected per §9.3, cross sizes per line, `align-content` including `stretch`, `wrap-reverse`),
  `order` (stable sort; layout, paint and hit-test order follow it) and `row-gap` / `column-gap`
  / `gap` (percentages against the content box; a row gap against an indefinite height counts 0).
  Limits: an auto-height column wraps only at its `max-height`; a stretched item of a wrapping
  column is measured at its fit-content width first, then laid out again at the line's width (the
  same re-layout cap); `align-content: space-*` with negative free space start-aligns the lines;
  `align-content: baseline | left | right` are invalid; a generated `::before` / `::after` that is
  plain text takes only the pseudo-element's `order` (not its other flex properties), while an
  `inline` one is blockified into a box of its own with its background and flex properties;
  baseline alignment in rows only (a column falls back
  to `flex-start` / `flex-end`); a row flex container's min-/max-content main size follows CSS
  Flexbox 1 §9.9.1 (desired flex fractions, flex base size cap/floor, preferred size and min/max
  main sizes; a multi-line row's min-content is its widest contribution), and a wrapping column
  with a definite `height` or `max-height` (percentage against a definite containing-block
  height) sums its lines' widths when every item's height is definite without a layout; a stretched or
  grown item is laid out a second time at its final size, at most 1024 such re-layouts per layout
  pass (then only the box's content height is set, so descendants with percentage heights do not
  see it, except that a stretched item re-lays out when a block-level descendant, among its first
  64 boxes, has a percentage `height` / `min-height` / `max-height`); `space-around` /
  `space-evenly` act as `safe center` (`flex-start`) and `space-between` as `flex-start`
  when the free space is negative (`justify-content: stretch` / `normal` act as `flex-start`). Physical `justify-content: left | right`
  follows the screen edge in rows and falls back to start in columns.
  Intrinsic cross heights are preserved during row stretching.
  `align-items: self-start | self-end` are invalid.
  `position: absolute | fixed` children of a flex container are not items (§4.1): they use the
  absolute machinery with a static position aligned as the sole flex item in the container's
  content box (following its `direction` and axis reversals);
  `::before` / `::after` generate items (generated text an anonymous one); `vertical-align` has
  no effect on items. A flex item with a `z-index` other than `auto` creates a stacking context
  even when it is `position: static` (§4.3; see the `z-index` entry below). Items paint
  atomically (§4.2) in the inline content step, in `order`-modified order (see the paint-order entry). `overflow: clip` items keep their content-based minimum size
  (only `hidden`, `scroll` and `auto` make it 0). A wrapping column container's line widths are
  measured for its max-content width when the line packing is definite (otherwise it is as wide
  as its widest item); a flex or grid container floats (shrink-to-fit width). Not
  supported: `align-items: self-start` / `self-end`, vertical writing
  modes. Remaining WPT failures of `css/css-flexbox`: `flexbox-align-self-baseline-horiz-006`
  (`writing-mode`), `flexbox-writing-mode-002` (`writing-mode`),
  `intrinsic-size/auto-min-size-001` (an SVG `data:` image: no SVG decoding),
  `flexbox-mbp-horiz-001-rtl` (a 1-pixel sub-pixel difference of a dotted border in an `rtl` row).
- `ComputedStyle` is boxed in the layout tree, so recursion frames stay small. **Implemented**.
- Intrinsic sizing memoizes each box's content measure for the layout pass (`content_intrinsic`,
  by box address), so nested flex containers and inline-blocks are measured once per layout
  instead of once per nesting level; flex re-layouts are also bounded by the work they cost
  (`MAX_FLEX_RELAYOUT_WORK`). **Implemented** (`lode-fuzz all --iterations 20000` stays under
  0.7 s per pipeline input on seeds 2, 4 and 51).
- `vertical-align` (CSS 2.1 §10.8.1): **Implemented** for inline elements and `inline-block`:
  `baseline`, `sub`, `super`, `text-top`, `text-bottom`, `middle`, `top`, `bottom`, `<length>` and
  `<percentage>` (of the element's own `line-height`); not inherited; nested elements are relative
  to their parent inline box. The line box grows to fit the aligned boxes, then to the tallest
  `top` / `bottom` box. Every inline element that has a box in the line (background, border,
  horizontal padding or margin, `vertical-align`, a `position: relative` offset, or an empty
  element whose `line-height` or `font-size` differs from its parent's) contributes its own
  `line-height` box to the line, so an empty `<span style="line-height: 5">` grows the line it is
  in (a line with nothing but such edges is left to the strut). Other elements contribute through
  their text. Deviations: `sub` / `super` are fixed offsets of 0.2em / 0.34em of the
  parent's font size (no font subscript metrics), `middle` uses the x-height of the parent's font (its `ex`),
  `text-top` / `text-bottom` use the font ascent / descent (the margin box for an inline-block),
  extra height from a `top` / `bottom` box is added below the baseline. In table cells
  `vertical-align` aligns the cell's content (see Tables, part 2).
- Floats (`float: left | right`, CSS 2.1 §9.5) and `clear` (CSS 2.1 §9.5.2): **Supported**.
  `float: left | right | none` (not inherited; `inline-start`/`inline-end` invalid) blockifies
  `display` per §9.7 and computes to `none` on absolute/fixed boxes. A float is generated in its
  parent's flow order like a block, with its §10.3.5 width (shrink-to-fit when `auto`, auto
  margins 0), placed at the flow position (the top of the next line box) against the left or right
  content edge and below the floats laid out before it that it does not fit beside. Its margins do
  not collapse, it takes no flow space and it does not advance the parent's height; it counts in
  the parent's intrinsic widths (its min-content width in the minimum; floats that can sit side by
  side, not separated by an in-flow block or a `clear`, add up in the maximum), so a shrink-to-fit
  box holding only floats is as wide as they are; at most 128 floats are laid out per block formatting context
  (`MAX_FLOATS`), further ones stay in flow. A float is a block formatting context root, paints
  in the float step of its stacking context (above the in-flow blocks' backgrounds, below the inline
  content) and is not a containing block. `clear: none | left | right |
  both` (not inherited; `inline-start`/`inline-end` invalid) moves a block-level box or a float so
  that its top border edge is below the bottom margin edge of the floats it clears, computed from
  its hypothetical position (where it would be with `clear: none`, after its top margin collapsed
  with the preceding margins); the clearance is above the top margin edge, so the collapsed margins
  stay below it and the top border edge ends at the float's bottom, and the parent's height includes
  the clearance. A float or an empty box before the first content of its parent is placed at the top
  the parent has once the margins after it have collapsed into the parent's (`margins_after`, which
  looks at up to 64 boxes); a box that clears such a float always clears it, with a negative clearance
  when its own margin is larger than the float (CSS 2.1 §9.5.2). Margins that collapse with the top
  margin of a box with clearance stay inside the parent (§8.3.1).
  Part 1b: the floats of a block formatting context are shared (absolute coordinates, `BlockLayout::floats`)
  by the in-flow blocks nested in it that do not establish one (a box that does, such as
  `overflow` other than `visible`, `flow-root`, an inline-block, flex item, table cell, absolutely
  positioned box or float, gets an empty set and its floats stay inside it), so a float reaches the
  blocks after it at any depth and `clear` sees an ancestor's floats. A line starts after the
  left floats and ends before the right floats whose margin box intersects its vertical extent
  (its top edge plus the height of its strut, the height it has before its content is known: a
  line that turns out taller keeps that range, so a float that starts below the estimate does not
  shorten it); `text-indent`, `text-align` (also `start`/`end` in `rtl` blocks), justification
  and bidi reordering work within the shortened range. A line whose first unbreakable piece (word
  or atomic inline) does not fit beside the floats moves down to the next float bottom and tries
  again, until it fits or no float is beside it (at most one step per float). A float that follows
  text in the same paragraph is placed beside the last line of that text when it fits next to the
  text on it (the text is laid out again around it, at most 256 times per layout pass), otherwise
  below it at the flow position. An in-flow block that establishes a block formatting context
  (and a flex, grid or table container, and a block-level replaced element) is narrowed to the space beside the floats at its top edge
  (its margin box does not overlap them), or moved below them to the next float bottom where
  its definite width (plus margins) fits; an `auto` width fills the space beside the floats and
  does not go beside a float that leaves none. Such a box is laid out once at the space beside
  the floats at its top edge, and laid out again (budget `MAX_FLOAT_RELAYOUTS`) when the floats
  that start lower but intersect its border box leave less room, so it moves below them; only the
  border box avoids floats (a margin may reach under one), and a float with an empty margin box
  (zero or negative width) is not avoided. A line holding an atomic inline taller than its strut is
  matched against the floats over the atomic's height, so it breaks before it or moves down when
  it does not fit; a float with
  no height still sits below floats covering its top edge and shortens a line that straddles it,
  and a float wider than its containing block may stick out of it on the side of a float beside it
  (rule 3). Deviations: percentage margins resolve
  against the narrowed width; the relayout of a box beside floats is skipped once the budget is spent; text after a float in the same paragraph starts a new line (box
  generation splits the paragraph into anonymous blocks around the float); only
  block-level block, flex and grid boxes float (a floated table is laid out in flow).
  A box that establishes a block formatting context is as tall as the floats laid out in its own
  flow (CSS 2.1 §10.6.7): an auto content height grows to the bottom margin edge of the lowest
  one, unless it has a definite height or size containment (the floats then overflow it), and
  `min-height` / `max-height` clamp the grown height (§10.7).
  `shape-outside`, `shape-margin` and `shape-image-threshold` (CSS Shapes 1 §3, §4, §6.3):
  **Implemented**. On a float, `shape-outside: none | [<basic-shape> || <shape-box>] | <image>`
  accepts `inset()`, `rect()`, `xywh()` (with round), `circle()`, `ellipse()` (including edge
  offsets), `shape()` and `path()` (SVG path data, computing to `shape()` commands; both flattened
  within the 1024-point budget across all contours, a larger exclusion empty), `polygon()` (nonzero
  or evenodd, at most 1024 vertices), a reference box
  (`margin-box`, `border-box`, `padding-box`, `content-box`; `margin-box` when not given), and an
  `<image>`: a `url()` or a linear/radial/conic (repeating) gradient. `shape-margin` is a
  non-negative length-percentage of the containing block's width; `shape-image-threshold` is a
  number, percentage or `calc()` clamped to `0..=1` (initial 0, not inherited). Basic shapes are
  resolved against the reference box, clipped to it and grown by the margin; image shapes are
  sized to the float's used content box and their first frame (or gradient) is sampled on a
  bounded grid (at most 256 cells per side and 65 536 cells in total) into row extents where the
  alpha is above the threshold, with `shape-margin` dilating the rows and clipped to the float's
  margin box. Line boxes beside the float wrap around the shape's edge over their vertical
  extent, and the horizontal extent for a left/right float is the maximum right / minimum left
  edge across the line; an empty shape shortens no line. Float placement, `clear` and a BFC's
  auto height still use the float's margin box. For a polygon the fill rule does not change its
  outer horizontal edge; an unclipped polygon is dilated exactly by `shape-margin` (rounded
  joins), and a shape clipped by its reference box grows its clipped horizontal extent by the
  margin (no rounded offset corners there). `url()` shape images load through the image loader
  in CORS anonymous mode (CSS Shapes 1 §3); a missing or failed image is an empty shape.
  Deviations: sampling quantises large boxes to the grid (a CSS-px cell for boxes up to
  256 x 256), and `image-set()` is not an accepted `<image>` for `shape-outside`. Tests:
  `lode-css/tests/css.rs`, `lode-css/src/computed_value/specified.rs`,
  `lode-layout/src/tests/shape_outside.rs` and `lodestone/tests/shape_outside.rs`.
- `initial-letter: normal | <number [1,∞]> <integer [1,∞]> | <number [1,∞]> && [drop | raise]?` on
  `::first-letter` (CSS Inline Layout 3 §7.3): **Implemented** for `::first-letter` only (not a
  block container's first inline child), not inherited. The number and the integer accept
  `calc()` (a math result is clamped to its allowed range and a math integer is rounded to the
  nearest integer, ties towards positive infinity); an omitted sink and `drop` use the floor of
  the size, `raise` sinks one line; size and sink are clamped to `MAX_INITIAL_LETTER_LINES`
  (1 000 000). The computed value keeps the keyword form (`1.23 drop`, `1.23 raise`), omits an
  omitted sink, and CSSOM specified serialization puts the number first. Layout chooses the
  letter's font size from the cap height of the surrounding text and the number of lines
  (CSS Inline Layout 3 §7.5.3: the letter's cap height is `(size - 1)` line heights plus the
  surrounding cap height; the used font size is capped at `MAX_FONT_SIZE`, so a huge cap spans
  fewer lines). With alphabetic alignment it places the cap by its under alignment — its baseline
  on the first line's baseline, then shifted `sink - 1` line heights down — or, when the size is
  less than the sink, by its over alignment (its cap line on the surrounding text's cap line);
  a cap whose top would rise above the block's content edge moves its line and what follows down
  without growing the line box. The exclusion area (`InitialExclusion` in `Floats`) wraps the
  following lines like a float, counts towards `MAX_FLOATS`, is left out of the line height (a cap
  extending below its lines does not grow the block) and continues into the following blocks of
  the formatting context for a short paragraph; the area is extended down to the glyph ink bottom
  from the text system's outlines. A cap box overlapping a float is shifted inward past a float
  on its own side or down below an opposite-side float or a previous initial letter (within the
  bound of the float count), moving its line box with it, and an inline-start float met on a
  later line clears the cap. A right-to-left cap sits at the right edge and wraps lines on its
  left. In vertical writing modes the cap is laid out in the transposed axes: it spans columns
  along the block axis (left in `vertical-rl`, right in `vertical-lr`), its baseline aligns to
  the sink-th column's baseline, and the following columns are excluded beside it. The cap
  aligns to the first line's actual baseline, so a ruby annotation or other tall inline that
  raises that baseline moves the cap with it, while the `sink - 1` line-height shift and the
  font sizing still use the containing block's line-height (CSS Inline Layout 3 §7.5.3,
  §7.6.1). Only alphabetic alignment is supported (`initial-letter-align` and
  `initial-letter-wrap` are not); `clear` and independent formatting contexts do not clear an
  initial letter, and a `::first-letter` box's padding, border or background stays on the line,
  not on the cap.
  Tests: `lode-css/tests/css.rs`, `lode-layout/src/tests.rs` and `lode-layout/src/block.rs`
  (Ahem metrics), and `lodestone/tests/first_letter.rs` (Ahem pixels).
- Float drop caps on `::first-letter` (`float: left | right | inline-start | inline-end` in a
  `::first-letter` rule): **Implemented**. The floated letter computes to `display: block` and
  becomes a block-level float box (with the pseudo-element's padding, border, margins, background
  and font) followed by an anonymous block with the rest of the content; following lines wrap
  beside it (CSS 2.1 §9.5) and a block formatting context grows to include it (§10.6.7), while a
  plain block whose auto height ignores floats stays as tall as its lines. Tests:
  `lode-css/tests/css.rs`, `lode-layout/src/tests.rs` and `lodestone/tests/first_letter.rs`
  (Ahem pixels).
- `position: relative` with `top`/`left`/`right`/`bottom` (lengths, percentages, calc; `left` wins over
  `right` and `top` over `bottom`): **Implemented**. The box and its descendants are offset after
  layout without affecting siblings. Inline elements (their text, background and border on every
  line, offsets of nested elements add up), `inline-block`s and replaced inlines such as `<img>`
  are offset too, after the line is laid out (the line box and the siblings stay). Deviations: the
  offset of an inline element resolves its percentages against the width of the line's block
  (`top` / `bottom` percentages against an indefinite height are `auto`), and a relatively
  positioned inline element does not form its own paint layer (it paints with the inline content
  of its block).
- `position: sticky`: **Implemented**. In flow like `relative` (a containing block and always a
  stacking context); `lode_layout::apply_sticky` moves it for a scroll offset inside the sticky
  view rectangle (viewport, or an `overflow: hidden | scroll | auto` ancestor's padding box (the
  container's content is scrolled first, see "Scroll containers"), inset by `top`/`right`/`bottom`/`left`; `auto` is no constraint, `top`/`left` win
  when over-constrained) without leaving the parent's content box (margin box). Deviations: block-level
  boxes only (an inline element or `inline-block` is not moved); `View` rebuilds the display list
  and hit map from a copy of the layout tree on every scroll change of a page with sticky boxes
  (cost linear in the page); `direction` is always `ltr`.
- `position: absolute` and `fixed`: **Implemented** (part 1). Out-of-flow boxes (display blockified)
  leave normal flow and are laid out against the padding box of the nearest positioned ancestor
  (or the initial containing block, the viewport at the canvas origin) with the CSS 2.1 §10.3.7
  and §10.6.4 equations: every auto combination of `top`/`right`/`bottom`/`left`, size and margins,
  shrink-to-fit width, `min-*`/`max-*`, percentages of the containing block. A replaced `<img>`
  takes its used width as an inline replaced box (CSS 2.2 §10.3.8): an `auto` width is the
  natural width even when two offsets are set (the box is then over-constrained); a form control
  and a frame keep the §10.3.7 equation. Static position: among
  blocks it is the block position after the preceding in-flow siblings (before the parent's first
  in-flow content it is where that content starts, after the margins that collapse through the
  parent are resolved); among inline content a zero-width marker in the line records the pen
  position and line top, so a box whose `display` as specified was inline-level stays on the line
  and a block-level one is at the container's content edge below the line it follows (or at the
  line's top when nothing precedes it on the line); a flex container's out-of-flow child is
  aligned as the sole flex item (Flexbox §4.1: `justify-content`, `align-self` / `align-items`,
  main-axis and `wrap-reverse` reversal, the container's `direction` for a row's main axis and a
  column's cross axis, with the shrink-to-fit width limited to the room on the aligned side). The
  root element may itself be `absolute` / `fixed` (laid out against the
  initial containing block) and a `relative` root is a containing block. A `position: relative`
  inline element is the containing block of the out-of-flow boxes in its own inline content
  (CSS 2.1 §10.1): from the start edge and top of its first line fragment's padding box to the end
  edge and bottom of its last. Deviations: the marker belongs to the anonymous block or block
  container whose inline content holds it, so an out-of-flow box inside a block child of a
  positioned inline does not see that inline as its containing block; fragmentation by multicol
  does not split an inline containing block; with `text-wrap: balance` the positions follow the
  balanced lines. A vertical block root positions its direct absolute descendants against
  physical padding edges after mapping the columns. Fixed boxes continue to the initial containing
  block. This path shares the vertical budget of 10,000 boxes, with at most 10,000 direct
  out-of-flow children and eight levels of orthogonal flow. Nested positioned vertical
  containers keep the horizontal fallback. An inline static position uses the column edge.
  `fixed` is laid out against the initial containing block
  (the viewport at the canvas origin) and stays in the viewport when the page scrolls (see below); an `inline-block` is treated as
  a containing block for its out-of-flow descendants (so are block-level boxes and `position:
  relative` inline elements, see above); the box is appended to its containing block's
  children, so it paints in its containing block's stacking order (z-index applies) and is clipped by that
  box's `overflow` and its ancestors' (§11.1.1) (a `fixed` box is a child of the root box, or of a `transform`ed or `filter`ed
  ancestor, so no other ancestor's `overflow`, `opacity`, `clip-path` or `mask` reaches it); out-of-flow boxes do not extend the scrollable
  document height; at most 10 000 per document.
- `position: fixed` stays in the viewport: **Implemented** (part 2). The display list stays
  scroll-independent: a fixed box and its whole subtree (its stacking context content, with its own
  transform, opacity, filter and so on inside) sit in a `PushFixed` / `PopFixed` group in the
  viewport coordinates layout used; the rasteriser paints the group with the page scroll taken off
  (horizontal and vertical, at any scale), outside the clips opened around it, and the
  `DisplayIndex` always visits its items (the rasteriser culls them against the viewport).
  `HitMap::hit_scrolled` tests a fixed group's targets at the point minus the scroll, so
  `View::hit_test`, the pointer (hover, links, clicks) and selection by pointer agree with what is
  painted at any `View::scroll_y`; selection and find highlights are display items inside the
  group and follow it. A fixed box inside a `transform`ed or `filter`ed ancestor (its containing
  block, CSS Transforms 1 §2) scrolls with that ancestor and is not grouped, as is a fixed box
  inside another fixed box (one group). A fixed box inside an `<iframe>` document
  stays in the frame's viewport (`lode_paint::frame_fixed`). Deviations: `will-change` naming a
  containing-block property makes a containing block, as does `contain: layout` or `contain: paint`;
  pointer selection that is
  not over text (nearest-fragment mode) and scrolling a find match into view use document
  coordinates and are wrong for text in a fixed box.
- `z-index` and stacking contexts: **Implemented** (partial). `z-index: auto | <integer>` (not
  inherited; integers beyond the `i32` range clamp to it; fractions are invalid). Paint order per CSS 2.1
  Appendix E inside each stacking context: own background and border, negative layers (lowest
  first), in-flow content, then positioned boxes and `opacity < 1` boxes at layer 0 / `auto` in
  tree order, then positive layers (ascending); equal layers keep document tree order (every
  `LayoutBox` carries an `order` key from a DOM walk: element, its `::before`, descendants, its
  `::after`; layout appends out-of-flow boxes after the in-flow ones of their containing block, so
  painting sorts each context's layered boxes by `(z-index, order)`, once per context, and hit testing
  follows the same list). Positioned `::before` / `::after` are out of flow. Flex and grid items reordered
  by `order` have their keys renumbered into the order-modified order. Floats paint per Appendix E
  steps 4, 5 and 7: in each context (and in each box that paints atomically: a float, an atomic
  inline, a positioned box) the in-flow blocks' backgrounds and borders first,
  then its floats in tree order (each as if it were a stacking context, so a float's own nested floats
  and blocks paint inside it while its positioned descendants go to the enclosing context), then the
  inline content (text, markers, atomic inlines, outlines); hit testing follows. A float inside a
  clipping block stays clipped. Box edges snap to device pixels (see "Pixel snapping of box
  edges" in the paint section).
  Flex and grid items paint atomically like inline blocks at step 7 (Flexbox 1 §4.2, Grid 1 §5.4), in order-modified order, over the block backgrounds of in-flow siblings; a float that is a stacking context (opacity, transform, ...) or positioned paints with the
  layer 0 boxes, as the spec says; flow outlines follow positive layers of their own
  stacking context (step 10). They remain local across intervening clips and effects, on
  pseudos and split 3D surfaces, and when 4096 outlines are already pending. A positioned box with
  an integer `z-index`, every `position: fixed` or `sticky` box (CSS Positioned Layout 3) and any box
  with `opacity < 1` start a context (an opacity box that is not
  positioned counts as layer 0; its `z-index` is ignored, like on any non-positioned box). A
  relative or absolute box with `z-index: auto` paints in the layer 0 step with its own layered descendants
  joining the enclosing context. Keyed off `position != static`, so out-of-flow positioning slots in.
  A block hoisted out of an inline element (block-in-inline) takes that element's `opacity` and
  the outermost positioned element's `z-index` in its own style (see the inline section), so it
  joins the element's layer instead of painting at layer 0 of the enclosing context.
  Grid (`lode_layout::grid`, parts 1 and 2): `display: grid | inline-grid`, `grid-template-columns/rows`
  (lengths, percentages, `fr`, `auto`, `min-content`, `max-content`, `minmax()`, `repeat(<integer>, ...)`,
  `repeat(auto-fill | auto-fit, <fixed sizes>)` with `auto-fit` collapsing empty repetitions, line names in `[...]`),
  `grid-template-rows/columns: subgrid` (CSS Grid 2 §9: the subgridded axis takes the parent's used tracks across the
  item's span, the parent's gap and its line names, with the subgrid's margin / border / padding taken off its edge
  tracks; the subgrid's items are placed in those tracks, and they contribute to the parent's tracks per track on
  both axes — the rows take the subgrid's items at their used widths, so a row subgrid's own columns are sized
  first — with the subgrid's own `grid-template-areas` naming its lines),
  `grid-template-areas`, `grid-column` / `grid-row` / `grid-area` (line numbers, negative lines, `span`, area
  names, `<area>-start` / `-end`, `name`, `name N`, `span name`), auto-placement with `grid-auto-flow: row | column`
  and `dense`, `grid-auto-rows/columns`, `gap`, `justify-content` / `align-content` (`start`, `end`, `center`,
  `space-between | around | evenly`; `normal` / `stretch` stretch `auto` tracks), `justify-items/self` and
  `align-items/self`, `order`, the `grid` and `grid-template` shorthands (`<rows> / <columns>`, the areas form with
  row sizes and line names, `auto-flow` forms; the `grid` forms reset the auto longhands) and the legacy `grid-gap`,
  `grid-row-gap`, `grid-column-gap` aliases. A percentage row gap in an auto-height grid is 0 while the rows are
  sized and then resolves against the content height. Out-of-flow children of a grid container: when the container is
  positioned their containing block is the grid area their `grid-row` / `grid-column` lines name (`auto`, a missing
  line and `auto-fit` grids use the padding edges; a line between tracks is in the middle of the gutter), and their static position is aligned in the content box by
  `justify-self` / `align-self` (`normal`, `stretch`, `baseline` act as `start`; no horizontal alignment in an `rtl`
  grid). Track sizing
  follows CSS Grid 1 §11 (spanning items by span, flexible tracks, fr expansion, stretch of `auto`
  tracks). A `fit-content()` track caps its max-content growth at the resolved length or
  percentage, respecting its automatic minimum. Physical left and right alignment follows
  the screen edge in either direction. Percentage tracks of an indefinite size behave as `auto`. Simplifications are listed in the
  module doc (`align-items: baseline` / `last baseline` share first / last baselines per start row, inline-axis baseline groups use the border end of horizontal items, overflow alignment is unsafe, and no masonry
  (a single legacy `masonry` axis uses the opposite axis as lanes, two masonry axes fall back to ordinary grid); an item's intrinsic `height` keyword keeps its content
  block size instead of a stretched one; a row subgrid's items take no part in its start row's first-baseline group, and a subgrid
  outside a grid parent is a plain grid; a row subgrid of a row lanes container takes the parent's rows as its lanes; auto repeats need fixed sizes and count once without a definite size;
  `span <name>` without a definite other side counts plain tracks). Caps: 1000 template tracks and line names,
  1000 area rows / columns / names, line numbers clamped to ±10 000, 10 000 tracks per axis, 4 000 000 work units,
  see SECURITY_MODEL.md.
  Multi-column layout, part 1 (`lode_layout::multicol`, CSS Multicol 1): **Implemented**. `column-count` (integer >= 1, clamped
  to 1000), `column-width` (positive length), `columns`, `column-gap` (shared with flex / grid; `normal` is 1em here),
  `column-rule-width / -style / -color` and `column-rule` (painted by the border painter between two columns that both have
  content, centred in the gap) and `column-fill: balance | auto`. The CSS Gaps 1 §4 gap decoration lists
  (`column-rule-*`, `row-rule-*` and the bidirectional `rule-width / -style / -color` shorthands with
  `repeat(<integer> | auto, …)`) parse, compute and serialize under the list caps, but assigning values to
  individual gaps and painting gap decorations outside multicol are still pending: multicol paints the first
  value of each list. A block container with a `column-count` or `column-width`
  other than `auto` is a multicol container and establishes a block formatting context. The used count and width follow the
  §3.4 pseudo-algorithm. There is no fragmentation engine: the content is laid out once as one column of the used width, then
  cut between sibling blocks, stacked flex/grid items and line boxes (never inside a line; tables, non-linear flex/grid containers, boxes with
  `overflow` other than `visible`, transformed / filtered boxes, floats, out-of-flow boxes and inner multicol containers are
  monolithic and move whole, and may overflow and be clipped at the column's bottom) and each slice is translated into its
  column, which clips it vertically. `balance` bisects for the smallest column height that
  fits `column-count` columns; `auto` with an auto height fills one column sequentially and takes the content height;
  with a `height` (or `max-height`) the columns are at most that tall: `auto` fills
  sequentially, `balance` balances within it, and what does not fit goes into overflow columns to the inline end (1000
  columns in all; the rest stays in the last one and is clipped). Out-of-flow boxes are not part of the column content:
  they do not lengthen the columns or the container and are moved whole with the fragment at their static position. A box cut across a break is sliced like
  `box-decoration-break: slice`: the cut edge loses its border, padding, margin and rounded corners; the margin at a break
  and the last margin of the content are truncated; a list marker stays with the first fragment. Hit testing follows the
  painted slices. `column-span: none | all` (not inherited): a block-level in-flow direct child of a multicol container with `all` is a spanner that splits the content: the children before it are laid out in columns and balanced on their own, the spanner takes the full content width, and the children after it form a new, separately balanced column set below it (at most 64 spanners per container in tree order, further ones act as `none`; a fixed `height` does not apply to the segments; the segment before a spanner is always balanced, also with `column-fill: auto`). A `column-span: all` block nested inside an in-flow block child or a float is promoted to a direct child of the multicol container before layout: its ancestor boxes are split into fragments around it (cut edges lose margin, border, padding and rounded corners like column slices; out-of-flow children stay with their boundary; a side with no content keeps an empty fragment only for a visible block-start or block-end edge). A spanner inside a flex, grid, table, replaced, out-of-flow or inner multicol box, or nested deeper than 64 wrapper levels, is not promoted (those formatting contexts and the fragment depth are boundaries). `break-before` / `break-after` / `break-inside` (CSS Fragmentation 3 §3.1–3.2, not inherited) and the legacy `page-break-before` / `-after` / `-inside` aliases parse, cascade and serialize every value; `column`, `always` and `all` force a column break before / after the box (also in nested blocks) when columns are filled and balanced, overflowing past `column-count` into additional columns up to 1000, and a forced break at the start or end of the content is ignored. `break-before` / `break-after` `avoid` and `avoid-column`, and `break-inside` `avoid` and `avoid-column`, mark break opportunities avoided: filling a column and balancing pick the latest non-avoided fitting opportunity while one exists (so an unbreakable box that fits in a column moves whole to the next column), and take an avoided one only when none fits (a box taller than a column is still cut); a forced break wins over avoid. The page break keywords (`page`, `left`, `right`, `recto`, `verso`, `avoid-page`) and `avoid-region` have no effect on screen. `orphans` and `widows` (CSS Fragmentation 3 §3.3; inherited, initial 2, positive integers clamped to 10 000) are kept by line breaks inside a block: a break leaves at least `orphans` lines at the bottom of the column and at least `widows` lines at the top of the next (a fragment between two breaks keeps both), a block whose first lines do not fit with its `orphans` moves whole to the next column when it fits there, and when no fitting break satisfies the rules they are given up and the block is cut anyway. Not supported: fragmentation inside an inner multicol container, a table, a flex or grid container (they are not cut), a
  box-shadow or outline per fragment (they use the fragment's box), and the static position of an absolutely positioned child
  with auto offsets (computed against the single column). Percentage `height`s inside a container with an auto height
  resolve as `auto`; an `inline-block` / float / flex item multicol container with an auto width is sized from the single-column
  content widths times `column-count` (approximate). `min-height` does not widen the columns.
  `overflow` clips of ancestors apply to the layered descendants. A flex or grid item (a child of a `flex`, `inline-flex`, `grid` or
  `inline-grid` container, in order-modified document order) with an integer `z-index` starts a stacking context even with
  `position: static` (Flexbox §4.3, Grid §9.5); `z-index: auto` items paint in flow like inline-blocks, and
  `position: absolute | fixed` children are not items. Hit testing follows the same display list. Layout containment, transforms,
  filters and qualifying `will-change` hints also start stacking contexts.
- Tables (CSS 2.1 §17): **Implemented with the limits below**. `display: table | inline-table | table-row-group |
  table-header-group | table-footer-group | table-row | table-column-group | table-column |
  table-cell | table-caption`; the UA style sheet styles `table`, `caption`, `thead`, `tbody`,
  `tfoot`, `tr`, `td`, `th` (bold, centred), `col` and `colgroup`, and gives rows and row groups
  `vertical-align: middle` that cells inherit (as in the HTML rendering section). Anonymous table
  objects follow §17.2.1 (all three stages: orphan cells and rows get anonymous rows, row groups
  and tables; table-internal boxes under a non-table get an anonymous table; whitespace between
  table parts generates nothing). Widths use the automatic table layout algorithm of §17.5.2.2:
  column minimum / maximum from the cells, table width from `width` (never below the minimum) or
  shrink-to-fit, extra width shared among the auto columns (the fixed ones when there are none)
  in proportion to their maximum widths, in-between widths in proportion to `max - min`. Cells
  are block formatting context roots, rows are as tall as their tallest cell (a cell, row or
  table `height` is a minimum; extra table height is shared among the rows), `border-spacing`
  separates the cells and surrounds the grid, and the first `thead` / `tfoot` come first / last.
  Integration: stacking and `z-index`, `overflow` clips, `position: relative | absolute` on
  tables, rows and cells, `::before` / `::after` (a generated cell or caption is a table part,
  other generated tables / rows / groups are blocks), hit testing, and intrinsic sizing (tables
  in `inline-block`, `inline-table`, flex items and shrink-to-fit abspos boxes).
  - Part 2 (**Implemented**, with the limits below). `colspan` (1..=1000) and `rowspan`
    (0..=65 534; 0 spans to the end of the row group, a `rowspan` never leaves its group; invalid
    values are 1) on `td` / `th` place the cells in the slot grid of the HTML table processing
    model (cells skip slots held by `rowspan` cells; overlapping cells are all laid out). A
    spanning cell's minimum and maximum width are spread over the columns it spans (after the
    single-column cells, narrow spans first): the missing width goes to the spanned columns in
    proportion to their maximum widths (equally when those are 0), to the auto columns only unless
    all are fixed; the `border-spacing` between spanned columns counts as part of the cell. A
    cell taller than the rows it spans (and the spacing between them) adds the difference to
    those rows in proportion to their heights (equally when 0), fewest rows first. A cell that
    spans rows is a child of the last row it spans, so that it paints over the rows above.
  - Presentational hints (found with the WPT reftests): `<table cellspacing>` is `border-spacing`,
    `<table cellpadding>` is the padding of the `td` / `th` of that table (the nearest `table`
    ancestor; author CSS wins), `width` / `height` on `table`, `td`, `th` and `width` on `col` are
    dimensions as on `<img>`; `cellspacing` / `cellpadding` are non-negative integers capped at
    10 000 px. `border`, `align`, `valign`, `bgcolor` and `nowrap` are mapped too, as are `<font>`,
    `<hr>`, `<body bgcolor text>` and `align` of blocks and images (`lode-css/src/legacy_html.rs`).
    Not mapped: `rules`, `frame`, `bordercolor`.
  - Anonymous tables: the table wrapped around table parts whose parent is an inline element is an
    `inline-table` (an atomic inline in the line, CSS 2.1 §17.2.1), not a block that splits it. A
    table in a block formatting context next to floats goes below them when its minimum content
    width does not fit beside them. In `table-layout: fixed` a percentage `width` on a first-row
    cell is the content width: the cell's padding and border add to the column (not with
    `box-sizing: border-box`). Percentage columns that do not fit beside the fixed ones shrink
    together, and fixed columns share what is left when there is no `auto` column. A cell whose padding and
    border exceed its column (a fixed column given less than the cells need) keeps its border box at the
    column's width: the content box is 0, the borders shrink only when they alone exceed it, the padding
    takes what is left (proportionally).
  - `border-collapse: collapse` (inherited; §17.6.2): `border-spacing` is ignored, the table has
    no padding of its own, and every grid line segment gets one border by §17.6.2.1: `hidden`
    removes it, then the widest wins, then style (`double`, `solid`, `dashed`, `dotted`,
    `ridge`, `outset`, `groove`, `inset`), then the origin (cell, row, row group, column, column
    group, table), then
    the cell to the left / above. Borders of rows, row groups, columns, column groups and the table take part (at the
    table's edges / their own edges; a column's or column group's border counts at the grid lines
    along its own edges, once for a `span`, and only where a cell is next to the line). A cell gets the half of each line inside it (the later cell
    `ceil(w / 2)`, the earlier one `floor(w / 2)`, so whole-pixel widths stay whole pixels; at the
    table's outer edges the other half is the table's own border width, so its border box
    includes the outer halves of the border and nothing spills into the margin) and its own
    border is not painted: the table paints each run of equal segments along a grid line as one
    box (so dashed, dotted and double lines are drawn by the normal border code), horizontal
    lines over vertical ones, line ends reaching over the crossing line's half width. Limits:
    the table's `width` with
    `box-sizing: content-box` does not add the outer halves of the border; corners take the
    horizontal line's colour; the captions of a collapsed table start above the table's
    border and span its border box; the table's own `border` (as opposed to the collapsed lines)
    adds no space of its own.
  - `caption-side: top | bottom` (inherited): captions span the wrapper outside the grid
    border, padding and background. A specified table height applies to the grid alone. The
    wrapper shares a layout node with its grid, whose paint bounds are derived from caption
    margin boxes. A relatively shifted caption may affect these bounds.
  - `vertical-align` in cells: `top`, `middle`, `bottom` and `baseline`; every other value acts as
    `baseline`. Baseline cells of a row share a baseline (§17.5.3: the row is as tall as the
    largest height above plus the largest below the shared baseline; a cell without a line box
    uses the bottom of its content); a baseline-aligned cell that spans rows is aligned to the
    top, and a cell's content moves within the cell box (which is stretched over its rows).
  - `empty-cells: hide` (inherited): in the separated model an empty cell (no boxes, text,
    atomic inlines or marker; collapsed white space is empty, `&nbsp;` is not) paints no
    background, background image, border or shadow; it has no effect with `border-collapse:
    collapse`.
  - Caps: see SECURITY_MODEL.md (1000 columns, 65 534 rows, 262 144 slots; a table counts
    towards `MAX_DEPTH`).
  - Tables, part 3 (CSS 2.1 §17.5.1, §17.5.2.1): **Implemented**.
    - `table-layout: auto | fixed` (not inherited; other values are invalid). Fixed applies only
      when the table's `width` is not `auto`: the column widths come from the `<col>` widths
      (px or %), then the cells of the first row (`width` + padding + border, shared equally over
      the columns a cell spans; percentages too); later rows and cell contents are never
      measured. The columns without a width share the rest equally; when all have one the extra
      width is spread over them in proportion; the table is at least as wide as the columns'
      sum. Content wider than its column overflows. Intrinsic widths of a fixed table are that
      sum (or its px `width`); captions do not count.
    - Percentage column widths in automatic layout: a `width: N%` on a cell that spans one
      column, or on its `<col>` / `<colgroup>`, makes the column `max(N% of the column space,
      its minimum)` (the column space is the table's width minus the spacing); the other columns
      share the rest. Percentages over 100% in total are cut in column order; with only
      percentage columns they are scaled to fill the table. The table's maximum content width is
      raised so that each percentage column has its percentage of its maximum width (so
      shrink-to-fit tables are wide enough). Simplifications: a percentage on a cell that spans
      columns, and `calc()` mixing px and % in a column or cell `width`, act as `auto`;
      percentages are of the column space, not the table's border box.
    - `<col>` / `<colgroup>` (`display: table-column(-group)`): a `col`'s `width` (px or %) sets
      its column (a px width is the column's maximum, never below its minimum); `span` is 1..1000
      (invalid or 0 is 1); a `colgroup` with `col` children is made of them (its own `span` is
      ignored), one without stands for `span` columns and its `width` applies to them (it does
      not apply to the `col`s of a group). Columns beyond the cells' make empty columns when the
      table has rows. Columns outside a table, and in rows, generate nothing.
    - Backgrounds paint in the CSS 2.1 §17.5.1 order: table, column groups, columns, row groups,
      rows, cells. A column's or column group's background is painted over the cells of its
      column(s) (not over spacing or slots without a cell; a cell that spans rows also covers the
      spacing between its rows); its images are positioned in the whole column or column group
      (all the columns it covers, over all the rows), not in each run of cells; row and row group
      backgrounds fill their boxes, so unlike column
      backgrounds they also cover the `border-spacing` and empty slots inside the row.
    - Borders and padding of rows and row groups do not apply in the separated model (no space,
      nothing painted: §17.6.1, §17.5); in the collapsing model the borders of rows, row groups,
      columns and column groups take part in the conflict resolution (cell > row > row group >
      column > column group > table).
    - Caps: see SECURITY_MODEL.md (`<col span>` counts towards the 1000 columns; column and
      column group backgrounds are at most 10 000 boxes per table).
    - `min-width` / `max-width` on cells, `<col>` and `<colgroup>` (px lengths): in the automatic
      algorithm a minimum raises the minimum and maximum width of the column, a maximum caps the
      maximum width but never below the minimum (the minimum wins); in `table-layout: fixed` they
      clamp the widths taken from the `<col>`s and the first row. Percentages and intrinsic
      keywords there act as `auto` (`width: <percentage>` works as before). Extra table width can
      still stretch an auto column past its `max-width`; the `min-width` of an `auto`-width
      first-row cell is ignored in the fixed algorithm.
    - Not supported: the percentage-of-table-border-box nuances above, a row group without rows
      generates no box. Anonymous tables inherit `border-spacing` and `border-collapse` from their parent.
- Replaced elements: `<img>` is **Implemented** (phase 6, M3.7, `http(s)` images asynchronous);
  `<canvas>` is **Implemented** (HTML §4.12.5: a replaced box while scripting is enabled and its
  fallback children otherwise); `<video>` is **Implemented, partial** (HTML §4.8.6: a replaced box
  with the intrinsic size from its `width` / `height` attributes, 300 x 150 by default, an already
  decoded `poster` image or transparent paint, children not laid out; no playback, decoding,
  poster fetch or controls); `<iframe>` is **Implemented, partial** (parts 1 to 3i, see below);
  `<svg>` is **Implemented** (see the SVG section below).
  - A `<canvas>` is a replaced box while scripting is enabled: its natural size is the `width` /
    `height` attribute pair parsed with the HTML rules for parsing non-negative integers (default
    300 x 150) and it has a natural ratio when both are non-zero. CSS sizing, `min-*` / `max-*`,
    `aspect-ratio`, percentages and `object-fit` / `object-position` work as for `<img>`; the box
    paints transparently until a 2D context draws its bitmap, which is scaled into the content box
    (`lode-dom` `canvas_size`, `lode-layout` `replaced`, `lode-paint` images; the 2D context is in
    `lode-js`, see "Canvas 2D" in `docs/design/JS_GATE.md`). Its children are not laid out; while
    scripting is disabled the element is not replaced and its children are the fallback content
    laid out in its place (HTML §4.12.5). Not supported: a drawing context here (Canvas 2D is
    script-only) and WebGL/WebGPU.
  - A `<video>` is always a replaced box (HTML §4.8.6): its natural size is the `width` / `height`
    attribute pair parsed with the HTML non-negative integer rules (default 300 x 150), with a
    natural ratio when both are non-zero, and those attributes are also presentational hints
    (HTML §15.3.1). CSS sizing, `min-*` / `max-*`, `aspect-ratio` and `object-fit` /
    `object-position` work as for `<img>`. A `poster` image that the page has already decoded is
    painted in the content box (`object-fit: contain` from the UA sheet); without one the box
    paints transparently. Its `<source>` / `<track>` children and fallback content are not laid
    out, and `display: contents` gives it no box (CSS Display 3 §2.5.1). Not supported: media
    playback, decoding, `<source>` fetching, poster requests (a poster reuses a decoded image of
    the same URL; see `docs/SECURITY_MODEL.md`) and media controls.
  - An `<img>` generates one replaced box without children or `::before` / `::after`, whatever its
    `display`: atomic inline by default (baseline on the bottom margin edge, laid out by the
    atomic-inline path of the inline formatting context), a block with `display: block` (auto
    margins centre it), also a float, a flex or grid item or an out-of-flow box.
  - Size: CSS 2.2 §10.3.2 / §10.6.2 with the natural size of the decoded image in CSS px, the
    ratio from `aspect-ratio` or the image, `min-*` / `max-*` (the §10.4 table keeps the
    proportions when `width` and `height` are both `auto`) and `box-sizing`. The `width` and
    `height` attributes are presentational hints (author level, specificity 0, below every author
    rule; numbers and percentages, no `border`, `align`, `hspace` or `vspace`).
  - A broken image (no `src`, blocked, not loadable, undecodable) has no natural size.
    With a nonempty `alt` it shows a 16 CSS pixel icon and up to 1024 characters of text.
    In standards mode the inline fallback sizes to the label. Blocks, inline blocks and
    quirks-mode images keep explicit dimensions. The text wraps below the icon when space
    is tight. An empty or missing `alt` keeps specified dimensions and paints nothing.
    Images still loading do not show the fallback.
  - Responsive images (`lodestone::responsive`, `lode_css::source_size`): `srcset` is parsed with
    the specification's tokenizer (commas inside URLs, trailing commas, `w`, `x` and an ignored
    `h` descriptor; a candidate with an invalid or repeated descriptor is dropped; `0w` and `0x`
    are invalid; at most 64 candidates are read). `sizes` is a list of `<media-condition>?
    <length>` evaluated with the `@media` machinery (`px`, `em` and `rem` = 16px, `vw`, `vh`,
    absolute units, `calc()` / `min()` / `max()` / `clamp()` without percentages; an invalid entry
    is skipped; default `100vw`; at most 64 entries). An `auto` entry (HTML §4.8.4.2.2,
    §4.8.4.3.11) is allowed only when the `<img>` has `loading=lazy` and its own `sizes` value is
    literally `auto` or starts with `auto,` (ASCII case-insensitive); it resolves to the image's
    laid-out content width from the most recent layout, or its last such width when the image is
    not rendered, and otherwise is ignored while the remaining entries are evaluated (falling
    back to `100vw`). A new auto image waits for the layout after it appears; when a re-layout
    changes its width the source is chosen again, in at most 4 layout passes so the choice cannot
    loop. The choice is the smallest density that
    covers the device pixel ratio, else the largest; with `w` descriptors the density is width
    over source size (below 1px counts as 1px) and `src` and `x` candidates are not used; else
    `src` is an implicit `1x` candidate and a later candidate with the same density is dropped.
    In `<picture>` the first `<source>` before the `<img>` whose `srcset` has a candidate, whose
    `media` matches and whose `type` is `image/png`, `jpeg`, `gif` or `webp` supplies `srcset`
    and `sizes` (`<source src>` is ignored; at most 64 `<source>` elements are examined). The
    natural size of the image is its pixel size over the chosen density (clamped to 0.01 ..
    100). `View::resize` (size or scale factor) chooses again; a changed choice is fetched (only
    the chosen URL ever is) and the old image shows until the new one arrives; a choice is
    revisited only by a resize, an attribute / child-list mutation or a layout that changes an
    auto-sizes width, so there is no refetch loop. Not supported: `<source width/height>`,
    `h`-based sizing, `type` of other formats. AVIF images are decoded but not
    offered: the `Accept` header does not name
    `image/avif` and `type="image/avif"` does not match, so a site that also has WebP or JPEG
    goes on sending those, which decode faster. Sites that send AVIF regardless (Contentful,
    Webflow, linear.app) are shown.
  - AVIF: `lode-av1`, our own decoder of AV1 intra frames written from the specification, and
    the HEIF container in `lode-image`. rav1d needs `unsafe` code behind a C API, re_rav1d has
    not been maintained since 2024 and the other decoders are AGPL (D9). Shown: the primary
    item or grid, alpha, `clap`, `irot`, `imir`, nclx colour; 8, 10 and 12 bits, reduced to 8.
    Not supported: animation (`avis` shows its primary item), layered images (the first frame
    that is shown), `iovl`, ICC profiles, HDR transfer functions.
  - `object-fit` (`fill`, `contain`, `cover`, `none`, `scale-down`) and `object-position` (the
    `background-position` syntax: keywords, percentages, lengths, edge offsets) place the image
    in the content box, which clips it (also with `border-radius`). `image-rendering: auto |
    smooth | high-quality | pixelated | crisp-edges` (inherited; `crisp-edges` is drawn like
    `pixelated`, nearest neighbour).
  - `image-orientation: from-image | none` (inherited, CSS Images 3 §5.2; `from-image` is the
    initial value): `from-image` applies the JPEG EXIF orientation, so the pixels and the
    intrinsic size are those of the upright image; `none` shows the pixels and the intrinsic
    size as stored in the file, so a 90° or 270° orientation gives the transposed natural size.
    The deprecated `<angle> || flip` forms are invalid. The stored pixels are permuted back on
    the first use and kept once per decoded image (one buffer at most, not one per element).
    Background images are not affected (the property applies to content images only); they keep
    showing the oriented pixels (not checked against other browsers).
  - Images added or changed by a DOM mutation (`View::mutate`): the rendering update resolves and
    loads a newly inserted or changed `<img src>` with the same policy, the same page-wide caps
    and the per-page URL map (a known URL is reused), drops the entry of a removed node or of an
    `<img>` whose `src` was removed, and relayouts. Images that nothing shows are given up once half of a budget is used.
    Node ids carry a generation and the sync compares with the live document, so an entry of a
    freed node cannot reach the node that reuses its slot.
  - `<img crossorigin>` (`anonymous`, empty or invalid, `use-credentials`) fetches in CORS mode; a failed CORS check
    is a failed load (see the CORS entry). The same URL with and without the attribute is two loads. There is
    no canvas, so there is no tainting to observe beyond the failure.
  - Every `<img src>` loads, also under `display: none`, except `http(s)` ones with `loading="lazy"`
    in a document with scripting: they are requested when a box of theirs comes near the viewport,
    and do not hold back `load`.
  - Not supported: `usemap` and the intrinsic size keywords (`min-content`, ...) on an image,
    which act as `auto`; `stretch` and `stretch()` work on both axes (see the `stretch` item).
  - `<iframe>` (`lodestone::frames`, parts 1 to 3i, **Implemented, partial**): a replaced box
    (`ControlMark::Frame`, `display: inline` is atomic inline) with the natural size 300 x 150
    px and no natural ratio (a lone `width` leaves the height 150), the UA border `2px inset`,
    `width` / `height` attributes as presentational hints and CSS sizing as for `<img>`, no
    children or fallback content. Each iframe that has a box holds a nested document in the same
    process: its own DOM, `<style>` / `<link rel=stylesheet>` cascade, layout and display list
    with the iframe's content box as viewport (so `@media` and `vw` use the frame size), its own
    scroll offsets on both axes (`scroll_x` and `scroll_y`), scroll containers (`overflow` other
    than `visible` / `clip`, with the offsets of the `scroll` module) and `position: sticky` boxes
    (which follow the frame's scroll offsets), painted clipped to the content box (the frame's
    items are one translation group in the page's display list, shifted by whole px). Source: `srcdoc`
    (wins; URL `about:srcdoc`, the parent's base URL, policy, CSP and Referrer Policy), else
    `src`: none, empty, unparsable or `about:blank` is an empty document (white canvas),
    `data:` (HTML or plain text), `file:` (from a `file:` page when files are on) and `http(s)`
    through the view's fetcher (redirects, the embedder's `ResourcePolicy` asked for every hop
    with `Destination::Frame`, the document's `Referrer-Policy` and `referrerpolicy` on the
    iframe, 2xx and HTML or plain text only, `X-Frame-Options` DENY / SAMEORIGIN honoured).
    URL policy (`check_request` with the destination `Frame`: schemes, bad ports, `file:`
    gating, mixed content) and the CSP `frame-src` directive (fallback `child-src`, then
    `default-src`) decide first; a blocked or failed load leaves the frame empty (nothing is
    painted, no error page). Caps: 8 levels of nesting, 64 frames per page (nested ones count,
    tree order), a frame whose URL equals an ancestor's stays empty, 2 s of network time per
    synchronisation (see `docs/SECURITY_MODEL.md`). Input: `hit_test` reports the iframe element
    and, in `HitTestResult::frame`, the element in the innermost frame. The wheel scrolls the
    innermost frame under the pointer, then the scroll containers around the element under it
    (both axes), then that frame itself (both axes); what nobody takes chains on to the page's
    containers and scroll on both axes.
    Part 2: a click on an `<a href>` in a frame navigates by `target` (none, `_self` or an unknown
    name: that frame; `_parent`: the enclosing frame, the view for a frame of the page; `_top`:
    the view, as a click on the page's own link; `_blank`, Ctrl, Meta, middle click:
    `OpenInNewViewRequested`; an `<iframe name>` of the page: that frame), also for a link of the
    page that names an iframe. A frame navigation loads through the same checks as the first load
    (URL policy, CSP, embedder policy, `X-Frame-Options`, recursion guard, caps, referrer of the
    link), keeps the old document until the new one is ready and leaves the frame empty when it
    is blocked; `#fragment` links scroll the frame. Frame history is not supported: frame
    navigations never touch the view's URL or history. In `LoadMode::Deferred` `http(s)` frames
    are fetched on the worker pool (at most 4 at once, counted in `pending_subresources`,
    cancelled by `stop`) and laid out when they arrive; `LoadMode::Immediate` keeps the inline
    fetch with its 2 s budget. Blocked frames (policy, CSP, `X-Frame-Options`, recursion guard,
    depth and count caps) are reported with `ViewEvent::ResourceBlocked` (`Destination::Frame`).
    Part 3b: the pointer's `:hover` and `:active` apply in the innermost frame under it (on the
    element under the point and on the `<iframe>` element in each document on the way, the page
    included), a frame without such rules stores nothing, and a change restyles and lays out that
    frame at the next rendering update. A primary press focuses the nearest focusable element of
    that frame and clears the page's and every other frame's focus; only one document has focus,
    so `focused_id` and `has_focus` report the frame's too.
    Part 3c: with a frame's document focused, the scroll keys act on that frame: ArrowUp / ArrowDown
    by 40 px, PageUp / PageDown / Space (Shift+Space) by 90% of the innermost user-scrollable
    container around the focused element (else of the frame viewport), Home / End to its start or end
    (no chaining); the relative keys scroll the frame's containers and then its own vertical
    scroll and hand what is left to the page's containers around the `<iframe>` and the page. Enter on the
    focused element's nearest followable `a[href]` goes through the same rules as a click there
    (`target`, checks, delegate, new-view request). Tab and Shift+Tab visit the page's and every
    frame's focusables in one sequence in document tree order (a frame's at its `<iframe>`), positive
    `tabindex` values first across all documents, then `0` and links; focus scrolls the element
    through its frame and the page (the page aligns the outermost iframe, a documented
    simplification) and matches `:focus-visible` in the frame.
    Part 3e-1: a primary press or drag inside a frame's document selects its rendered text
    (the char boundary nearest the pointer, a double click a word and a triple click the block);
    Ctrl or Meta + A selects all of the document that has a selection or the focus and + C copies
    it (`View::selected_text`, a form field's selection first). Only one document selects at a
    time: a press in the page clears every frame's and one in a frame clears the page's and the
    other frames', a press that starts no selection clears them all, and a navigation drops them.
    The highlight is painted in the frame's own display list below its find marks;
    `context_info` reports the selection under a point in a frame, and `selected_text` /
    `has_selection` report whichever document selects. A drag that started in a frame stops
    extending when the pointer leaves it (a documented simplification).
    Part 3e-2: `View::find` searches the page's and every frame's rendered text in tree order
    (a frame's matches sit at its `<iframe>`, nested frames likewise), counts them together
    (one cap of 1000 for the whole find) and paints each document's share in its own display
    list (all yellow, the active one orange). Next and Previous wrap across the page and all
    frames; the active match is revealed through its document's scroll containers and its own
    scroll, then each enclosing frame's, and then the page's around the outermost `<iframe>`
    (the page aligns that iframe, a documented simplification). The find is searched again
    when a frame is styled and laid out, not only when the page is, so a frame's new document,
    a resize or a restyle of it never leaves stale matches; `stop_finding` and a navigation
    clear the frames' matches and highlights too.
    Parts 3d-1 and 3d-2: with `EngineConfig::show_scrollbars` on, a frame's document paints
    its own overlay scrollbars at the page's geometry: a viewport bar at the right edge of the
    frame's content box when the document is taller than the frame and one at its bottom edge
    when it is wider (a corner between them), with the root element's `scrollbar-width` and
    `scrollbar-color`, and a bar per axis for each of the frame's scroll
    containers whose `overflow` is `scroll` or that overflows with `auto`, with that container's
    `scrollbar-width`, `scrollbar-color`, corner gap and transformed-box rule. They are the last
    items of the frame's display list (above the frame's content, nested frames included, inside
    the page's frame clip); a press pages that track or drags the thumb to scroll the frame's own
    scroll or that container, and never focuses, selects, activates or hovers what is under it,
    and a drag keeps acting on the bar when the pointer leaves the frame. The page's bars are hit
    first, then each frame's own from the outermost inward.
    `View::scrollbars` still reports the page's bars only.
    Part 3i: a frame's own scroll offsets cover both axes. Every frame hit path (the hit, the
    selection, `element_at`, `link_at` and the bars) adds `scroll_x`, painting shifts the frame's
    items left by it and clips to the frame's content box, the wheel scrolls that frame
    horizontally too, and ArrowLeft / ArrowRight scroll its user-scrollable horizontal containers
    and then its own `scroll_x`, chaining what is left to the page's containers around the
    `<iframe>` (the page itself never scrolls horizontally). `position: sticky` boxes and Tab and
    find reveal follow `scroll_x` too, and with `EngineConfig::show_scrollbars` on the frame's
    viewport gets a horizontal bar at its bottom edge (a corner beside the vertical one) whose
    thumb pages and drags `scroll_x`. A document's width is the right edge of its content's
    scrollable overflow (a box's used width fits its containing block).
    Parts 3f to 3h: a frame's own `@font-face` faces (declared by its own sheets, loaded through
    the frame's policy, base URL, CSP and referrer, fetched on the worker pool and waited for by
    `LoadFinished` like the page's; the face lives in a context linked to the page's, so it never
    matches text of another document and the page paints it), `http(s)` images in a frame
    (`<img>`, `srcset`, `background-image`; the frame's CSP, referrer, embedder policy and
    `ResourceBlocked`; the page's async image loader, so `pending_subresources` and `stop` cover
    them) and CSP `frame-ancestors` (header only, checked against the origin of every embedding
    document, the page down to the parent; a blocked frame stays empty and is reported with
    `ResourceBlocked`; it supersedes `X-Frame-Options`).
  - `<iframe>` not supported: scripts and `sandbox` (parsed, no effect: no script runs
    in a frame document, even with `EngineConfig::scripting`), `allow`, frame history, forms
    (submission and keys), `<area>` and downloads from a frame's link, a fragment on a
    navigated frame's URL (dropped), `loading`, `frame-ancestors` for `data:`, `file:` and
    `srcdoc` frames (they have no response headers), a frame's own `<link>` sheets on the
    worker pool (they load on the embedder thread), and the frame's image counts in
    `View::image_stats` / `font_stats` (those report the page). An iframe without a box
    (`display: none`) has a document in a viewport of 0 x 0 and keeps it while the page hides
    and shows it; with `loading=lazy` it waits for its box.

### Paint

- Display list: solid rectangles, borders, text runs, images. **Implemented** (minimal scope). `<img>` content paints as `DisplayItem::Image` (bilinear; shown below half size it is first reduced by a 2x2 box filter per level, once per draw, no cache; `image-rendering: pixelated` is nearest neighbour; placed by `object-fit` / `object-position`; clipped like other content, faded by opacity layers, rounded by `border-radius`); other images are gradients only. Text is rendered without
  hinting and with grayscale anti-aliasing.
- Pixel snapping of box edges: **Implemented**. The straight edges of a background rectangle, a
  decoration line, a rounded rectangle's straight sides, a border ring's outer and inner edges, a
  square list marker, a `background` layer's painting area and the area of each of its tiles
  (their positioning area with `background-size: auto`) and a `border-image`'s painting area snap
  to the nearest whole device pixel, as clip edges do; every border width and border-image piece
  width snaps as a line width (CSS Values 4 §"snap a length as a line width"): at least one
  device pixel while it is above zero (a hairline, so a border that paints never vanishes),
  otherwise rounded down to whole device pixels. The cascade snaps a computed `border-width`
  (each side) and `outline-width` with the same function (`snap_line_width` in `lode-css`, the
  device pixel ratio of the viewport as an input), so layout allocates the widths paint draws.
  Only the area a tile paints snaps, not its place or the
  distance between repeated tiles, so the number of tiles (and a `round` or `space` tiling's
  whole number) does not change. **Deviation:** an exact rendering would anti-alias each edge at
  its fractional position, so a border and the background under it got different coverage and
  overlapping rectangles blended along their edges; snapping makes boxes that abut cover
  exactly the pixels between them in any paint order. Each edge rounds on its own (an edge moves
  by less than half a device pixel), and a box above zero that would snap to nothing keeps one
  device pixel instead of vanishing; curved edges (corners, discs), text, shadows, `<img>`
  content and mask layers are anti-aliased as drawn.
- Border styles: `dashed`, `dotted` and `double` are painted on straight edges
  (CSS Backgrounds 3 §4.2 geometry: dots of diameter = width spaced evenly with whole dots at both
  ends; dashes 3x the width with equal gaps, stretched so a side starts and ends with a dash;
  double = two lines of a third of the width, solid below 3px). Sides with different styles or
  colours are cut on the corner diagonal. On rounded corners (`border-radius` > 0) the pattern
  follows the curve: dashed and dotted are strokes along the border's centre line (the border box
  inset by half of each border width, radii reduced likewise; dots are round caps), with the
  count stretched to a whole number round the closed path; double is two nested rings (thirds of
  the width, filled even-odd). When all four sides agree the pattern runs unbroken round the
  corners; when sides differ in colour, style or width each side's pattern is cut to its own
  mitre trapezoid (the diagonal from the outer to the inner corner), so patterns of different
  sides meet on that diagonal and may be out of phase there. **Deviations:** `groove`, `ridge`,
  `inset` and `outset` are parsed but painted solid (no shading), also on rounded corners; at
  most 10 000 dashes or dots per side (per border when rounded), beyond that it is solid; a
  double border under 3px is solid.
- `outline` (`outline-width`, `outline-style` incl. `auto`, `outline-color` defaulting to
  `currentcolor`, `outline-offset` incl. negative, and the shorthand): **Implemented**. The ring is
  painted outside the border box, inflated by the offset, and never affects layout. Paint order:
  after the box's own background, border, content and descendants (and outside its `overflow`
  clip, inside its opacity layer), so it covers them. It follows `border-radius` (CSS UI 4): the
  curve is the border edge grown by the offset, a rounded corner's radii become `radius + offset +
  width` (clamped at 0 for a negative offset, a square corner stays square) and `solid`, `dashed`,
  `dotted` and `double` run along it (the rounded border painter). An inline (non-atomic) element
  gets one ring per line fragment, painted after the content of its line, with the element's
  `border-radius` resolved against the fragment (inline backgrounds and borders stay unrounded);
  at most `MAX_INLINE_OUTLINES` (4096) such rings per display list. `outline-style: auto` (CSS
  UI 4 §4.5) is the UA focus ring: two pixels (`lode_css::FOCUS_RING_WIDTH`) in the UA focus
  colour (`lode_css::FOCUS_RING_COLOR`, `#1A73E8`), following `border-radius` like a solid ring,
  whatever `outline-width` and `outline-color` compute to (a deviation: browsers use the
  author's width and colour); `getComputedStyle` serializes the style as `auto`. The UA sheet
  gives `:focus-visible` `outline: 2px auto #1A73E8; outline-offset: 1px`, so an author rule
  that only replaces the style keeps the width and colour. **Deviations:** `hidden` and
  `invert` are invalid; it follows the same style painting rules as borders (so `groove` etc.
  are solid) and is not clipped by ancestors beyond their own `overflow` clips; a ring is not
  merged across the fragments of a block inside an inline.
- Colour functions beyond `rgb()`/`hsl()` (CSS Color 4/5): **Implemented** (partial). `hwb()`, `lab()`,
  `lch()`, `oklab()`, `oklch()` in the modern space-separated syntax (`none`, percentages with the
  spec's reference ranges, hue units deg/rad/grad/turn, `/ alpha`) and `color-mix(in <space>, ...)`
  for srgb, srgb-linear, lab, lch, oklab, oklch, hsl and hwb (percentage normalisation, alpha
  premultiplication, `shorter|longer|increasing|decreasing hue`, nesting up to 8 levels). They go
  through the shared colour parser, so they work in every colour property, gradient stops and
  shadows. Lab/LCH use D50 with Bradford adaptation, OKLab goes through LMS (CSS Color 4 sample code).
  `color(<space> c1 c2 c3 [/ alpha])` for srgb, srgb-linear, display-p3, display-p3-linear, a98-rgb,
  prophoto-rgb, rec2020 (pure 2.4 gamma, as CSS Color 4 now says), xyz (= xyz-d65) and xyz-d50.
  Out-of-gamut colours are mapped into sRGB with the CSS gamut mapping algorithm (Color 4 §13.2,
  OKLCH chroma reduction with clipping, lightness >= 1 white and <= 0 black). The system colours
  (`Canvas`, `ButtonBorder`, ... and the deprecated aliases such as `ThreeDShadow`) use fixed
  light and dark palettes selected by the used scheme, independent of OS settings.
  `color-scheme: normal | [light | dark]+ && only?` (inherited; `normal` is the initial value) is
  parsed and computed, and `light-dark(<color>, <color>)` (CSS Color Adjust 1 §2.2) picks its
  first colour when the element's used scheme is light and its second when it is dark. The
  environment is light, so the used scheme is light for `normal`, for a list that has `light`
  (the environment's scheme) and for `only light`; it is dark for `dark`, for a list without
  `light` and for `only dark` (the first scheme is what `only` uses). A colour that contains
  `light-dark()` is kept as tokens (at most 256) and resolved at computed-value time, also inside
  `color-mix()` and when a gradient stop or a shadow holds it; `currentcolor` may be an arm.
  Form controls use `light-dark()` defaults for field, select and button backgrounds,
  text, placeholders and disabled colours. Authors can override them.
  **Deviations:** colours are stored as 8-bit sRGB after parsing; in `color-mix()` a
  `none` component carries over only when the operand is already in the mixing space (otherwise it
  reads as 0). A colour with `light-dark()` is resolved when its property is computed, so a
  descendant that changes `color-scheme` but inherits such a colour (`color`, `text-emphasis-color`,
  `scrollbar-color`, `accent-color`, `caret-color`, shadows and gradients copied by
  `inherit`) keeps the ancestor's colour; `background-color` and the border colours inherit it
  unresolved, so `background-color: inherit` resolves it against the child's scheme (like
  `currentcolor` below). Relative colour syntax (Color 5 §4): `rgb()`, `hsl()`, `hwb()`,
  `lab()`, `lch()`, `oklab()`, `oklch()` and `color(<space> ...)` with `from <color>`; the
  origin's channels
  (`r g b`, `h s l`, `h w b`, `l a b`, `l c h`, `x y z`, `alpha`) are numbers usable as components
  and inside `calc()`/`min()`/`max()`/`clamp()`/`round()`... (a `none` origin channel reads as 0);
  the origin may itself be relative; at most 8 levels deep. With `currentcolor` as origin the colour
  stays unresolved (stored as tokens, at most 256) and is resolved against the element's own
  `color` when computing: `background-color` and the border colours inherit it unresolved, so a
  child with `background-color: inherit` resolves it against its own `color`
  (WPT `relative-currentcolor-*`); in `box-shadow`, `text-shadow`, gradient stops, `filter:
  drop-shadow()`, `scrollbar-color`, `column-rule-color`, `text-decoration-color` and
  `text-emphasis-color` it resolves against the element's `color` once, and inheriting those
  copies the resolved value. `color-mix()` accepts every predefined `color()` space as well as
  the polar and Lab families. System colours and `currentcolor` also work in nested mixes
  and nested relative origins, with the same 256-token limit. The modern functions reject
  legacy comma syntax. Adding a numeric hue channel to an angle is invalid.
  ICC profiles in images are outside CSS colour parsing.
- `paint-order` controls the fill and stroke order on HTML text and SVG image shapes.
  SVG shapes inherit the order. The markers keyword is accepted, with no marker drawing.
- `box-shadow` (`none | <shadow>#`: offsets, optional blur and spread, `inset`, colour defaulting to
  `currentcolor`, several layers, `calc()` and all supported units): **Implemented**. Outer shadows
  paint below the background (last layer first) and are clipped to outside the border box; inset
  shadows paint above the background and below the border, clipped to the padding box. The shape
  follows `border-radius` (spread grows or shrinks curved corners). Blur is three box blurs per
  axis approximating a Gaussian of standard deviation `blur / 2`. **Limits:** blur radius capped at
  100 px, at most 16 layers (extra ones dropped), a shadow needing more than 2^26 mask pixels is
  not painted; negative blur, percentages and unitless numbers are invalid. **Deviations:** the
  box blur is an approximation (results differ slightly from a true Gaussian); the shadow of an
  inline (non-atomic) element is not painted.
- `text-shadow` (`none | [<color>? && <length>{2,3}]#`, inherited, colour defaulting to
  `currentcolor`, `calc()` and all supported units): **Implemented**. Each layer paints the glyphs
  and the decoration lines (underline, overline, line-through) of the fragment, moved by the offset
  and blurred like `box-shadow` (three box blurs approximating a Gaussian of standard deviation
  `blur / 2`), below the text and its underlines and overlines, the first layer on top; the
  ellipsis of `text-overflow` has its own shadow from the block's `text-shadow`. Culling, layer and
  transform bounds include the offset and the blur reach. **Limits:** blur radius capped at 100 px,
  at most 16 layers (extra ones dropped), a layer needing more than 2^26 mask pixels is not
  painted; negative blur, spread, `inset`, percentages and unitless numbers are invalid.
  **Deviations:** the box blur is an approximation; `text-shadow` is a first-line property too
  (see `::first-line`).
- `text-decoration-line` underline, overline and line-through, `text-decoration-color`, and the
  `text-decoration` shorthand: **Implemented**. Decorations propagate per CSS Text Decoration 3, at
  most 8 decorations. Places and thicknesses are those of Chromium: `auto` is a tenth of the font
  size, in whole px and at least 1, an underline starts half of that (at least 1 px) below the
  baseline, an overline ends at the ascent and a line-through is centred a third of the ascent up.
  `text-decoration-style` (`solid`, `double`,
  `dotted`, `dashed`, `wavy`) and `text-decoration-thickness` (`auto`, `from-font` (the thickness of the
  font's underline), non-negative lengths, percentages of 1em, `calc()`; at most 1000 px) are
  **Implemented**, also in the shorthand (there thickness is a single length or percentage token, no
  `calc()`). Limits: dots are squares, the wave is a stepped triangle wave, the second line of `double` is 1 px below the
  first, always downward (also for `overline`), at most 512 rectangles per dotted, dashed or
  wavy line (longer lines get longer dots and steps), and the `text-shadow` of a decorated text
  shadows non-solid lines as solid bars. Invalid values drop the declaration. The UA sheet underlines `a[href]`, `u` and `ins`, and strikes through `s`, `strike` and
  `del`.
- `text-underline-offset` (`auto`, lengths, percentages of 1em, `calc()`, negative allowed) and
  `text-underline-position` (`auto`, `under`, `left`, `right`, `under left`, `under right`): **Implemented**, both inherited. The decorating
  element's values are used for its underline, also on descendants. A given offset is measured
  from the baseline (from 1 px below the font's descent with `under`); `auto` is described above and
  `from-font` is the font's underline position. A side keyword selects the vertical side and combines with `under` or `from-font` in either
  order. `from-font` uses the face metric for an automatic offset. These properties move only the underline in horizontal text and also apply in `::first-letter` rules.
- `hanging-punctuation: none | [first || [force-end | allow-end] || last]` (CSS Text 3 §8.2.1):
  **Implemented**, inherited. The first opening bracket or quote and the last closing one
  can hang outside a block. Stops and commas hang with `force-end` or on overflow with
  `allow-end`. Fitting and alignment discount the measured glyph advances. For mixed
  and right-to-left lines the paragraph level identifies the visual edge. Borders, padding
  or a separate embedding level can prevent a character from hanging.
- `text-box-trim: none | trim-start | trim-end | trim-both`, `text-box-edge: auto | <text-edge>`,
  `line-fit-edge: leading | <text-edge>` and the `text-box` shorthand (CSS Inline Layout 3
  §§5.2, 6.3): **Implemented**. `<text-edge>` accepts an over keyword (`text`, `cap`, `ex`,
  `ideographic`, `ideographic-ink`), an under keyword (`text`, `alphabetic`, `ideographic`,
  `ideographic-ink`) or one keyword (a single `text`, `ideographic` or `ideographic-ink` sets
  both edges; `cap`/`ex` imply `text` under; a lone `alphabetic` is invalid), and serializes
  to the canonical single keyword when one suffices. `text-box-trim` is not inherited;
  `text-box-edge` and `line-fit-edge` are inherited. The shorthand sets an omitted trim to
  `trim-both`, an omitted edge to `auto`, and `normal` to both initial values. An ordinary block
  container trims the block-start edge of its first formatted line and the block-end edge of
  its last formatted line to the `text-box-edge` metric of its root inline box: `text` is the
  font's ascent (descent), `cap` its cap height (`OS/2` `sCapHeight` when usable, else the
  uppercase `H` outline, else 0.7 em), `ex` its x-height, `alphabetic` the baseline,
  `ideographic` the ideographic em-box edges (OpenType BASE `idtp`/`ideo`, one derived 1 em
  from the other, else the ascent/descent), and `ideographic-ink` the face ink edges (BASE
  `icft`/`icfb`, else the U+6C38 永 outline, else the em box); metrics outside 0..=2 em are
  ignored. `text-box-edge: auto` uses `line-fit-edge`, interpreting `leading` as `text`. Trimming
  removes the half-leading and the space above or below the metric, moving the text and
  baselines up (on the start edge) and shrinking the box; out-of-flow static positions follow
  the trimmed lines. A trim propagates to the first / last in-flow descendant block that holds
  the line (the start trim skips an empty child); non-zero padding or a border on the way blocks
  an ancestor's trim, while the block's own padding does not. Vertical columns trim
  the logical block dimension before physical placement. Deviations: `line-fit-edge` does not
  yet change inline box layout bounds or line box sizing; inline boxes, multi-column columns,
  fragmentation are not supported; trimming does not apply to or propagate through flex, grid
  or table formatting contexts, flex items or table cells; a propagated end trim goes to the
  last in-flow child that may contain a line (a nested empty block is not skipped); a trim on
  a box that is not an ordinary block container does nothing.
- `text-decoration-skip-ink` (`auto`, `none`, `all`): **Implemented**, inherited, and the
  decoration uses the value of the element that declared it. A line is cut into segments
  between the ink of the glyphs it crosses (`auto`: underlines and overlines; `all`:
  line-throughs too; `none`: nothing), using the outline of each glyph from the
  decorating fragment's font (`lode-text`). A glyph whose outline crosses the line removes the
  line from the first to the last crossing and, on both sides, as far again as the line is thick
  (at most 13 px); touching gaps merge and what is left between two gaps is dropped up to 0.75 px. Limits: at most 4096 glyphs of a
  fragment and 256 gaps of a line are measured (the rest of the line is drawn over the ink);
  a curve counts as 8 straight lines; a synthetic oblique measures the upright ink (its lean is not applied, so
  the gap can be a fraction of the line off); right-to-left text is measured in visual order,
  as it is drawn; a dotted, dashed or wavy line starts its pattern again in each segment.
  It also applies in `::first-letter` and `::first-line` rules.
- `text-emphasis-style`, `text-emphasis-color`, `text-emphasis-position` and the `text-emphasis`
  shorthand: **Implemented**, all inherited. Styles: `none`, `[filled | open] ||
  [dot | circle | double-circle | triangle | sesame]` (a missing shape is `circle`, a missing fill
  `filled`) and a `<string>` (its first grapheme cluster, at most 8 characters). A mark is the
  style's character (U+2022/25E6 dot, U+25CF/25CB circle, U+25C9/25CE double circle, U+25B2/25B3
  triangle, U+FE45/FE46 sesame) shaped at half the font size with the text's family (font
  fallback applies), centred over (`over`) or under (`under`) each cluster whose first character
  is not a separator (Z*), control (Cc) or punctuation (P*; a table for ASCII, Latin-1, General
  Punctuation, CJK and fullwidth forms). The line box ascent (descent) grows to the text's
  ascent (descent) plus the mark's height unless the leading already has room, so marks do not
  overlap other lines. At most 4096 marks per text fragment. In vertical text `left` and `right` pick the side.
  Marks and text share shadow transforms in both orientations. A ligature receives one
  mark. If the face lacks sesame marks the corresponding open or filled diamond is used.
  The stroke and shadow passes use the COLR v0 layer outlines for colour glyphs. The
  shadow mask includes visible stroke width before the existing bounded blur.
- `opacity`: **Implemented**. Group compositing with offscreen layers. At most 32 nested layers;
  deeper layers are flattened by multiplying alpha. Layer budget 2^27 pixels. Documented deviation:
  opacity on inline elements is applied per text fragment (a block hoisted out of one is an
  opacity group of its own, so the group around the element's text and its block content differs).
- `transform` and `transform-origin` (2D): **Implemented** (not inherited). `matrix()`, `translate()`,
  `translateX/Y()`, `scale()`, `scaleX/Y()`, `rotate()`, `skew()`, `skewX/Y()`; angles in deg, rad, grad
  and turn; percentages in `translate` are of the border box; at most 32 functions per value. The 3D
  functions `translateZ()`, `translate3d()`, `scaleZ()`, `scale3d()`, `rotateX/Y/Z()`, `rotate3d()`,
  `matrix3d()` (CSS Transforms 2 §13; a zero `rotate3d()` axis is no rotation) and `perspective()`
  (distance clamped to at least 1px; negative or percentage literals and malformed values
  invalid, a negative `calc()` clamps to 1px at computed-value time) compute to a 4x4
  `matrix3d()` and are composed in 4x4 before projecting; 3D matrices interpolate by decomposition
  into perspective, translation, rotation, skew and scale. The quaternion follows the shortest
  arc. Singular endpoints, unrepresentable matrices and mismatched lists requiring a
  percentage basis use discrete changes. When the plane `z = 0` projects without a
  perspective row the painter projects orthographically (z dropped); with a perspective row (or a
  parent's `perspective`, a length clamped to at least 1px, not inherited) it composites the box's
  offscreen surface through a homography: bilinear sampling of premultiplied pixels at destination
  pixel centres through the inverse homography, bounded by `MAX_TRANSFORM_PIXELS` source and
  destination pixels. A box with a corner on or behind the viewer plane (`w <= 0`) paints nothing.
  `perspective` and `perspective-origin` (one or two position values, initial `50% 50%`) apply to
  the children of the element (not its own background or content), create a stacking context
  and the containing block of absolute and fixed descendants.
  `transform-style: flat | preserve-3d` (not inherited, initial `flat`): with `preserve-3d` on a
  box that is in a 3D rendering context, has a transform or has `perspective`, and with no
  grouping property (`opacity < 1`, `filter`, `backdrop-filter`, `clip-path`, `mask`,
  `mix-blend-mode`, `isolation`, an `overflow` clip, or `position: fixed`/`sticky`, which all
  flatten as in CSS Transforms 2 §9.1), children stay in the box's 3D space: each descendant in
  the context accumulates the 4x4 matrices and `perspective` matrices of the context root
  through its ancestors, and each plane is projected once through its accumulated matrix
  (painted in paint order, no depth sorting). With `flat` (or a flattened box) children are
  flattened into the box's plane as before. For `translate`, `rotate` and `scale` see
  part 26.
  `backface-visibility: visible | hidden` (not inherited): a `hidden` box whose projected normal has
  a negative z component (`rotateY(180deg)`, `rotateX(180deg)`, `scaleX(-1)`, also through a
  perspective row or the accumulated transform of a 3D rendering context; the inverse-transpose
  normal) paints nothing, nor does anything in it.
  **Deviations:** 3D rendering contexts are not depth sorted (paint order is kept); a flattened
  descendant's backface check ignores ancestors outside its own context, and a parent's
  `perspective` applies only to its direct children when the parent is not in a 3D rendering
  context; an edge-on box paints nothing anyway; a box that establishes a 3D rendering context
  is not peeled off into compositor motion layers (its animated or transitioned descendants
  stay on the CPU). A grouping property named by `will-change` flattens the group.
  Layout containment alone does not require paint containment.
  `transform-origin` takes one to three values (keywords, lengths, percentages; the z length is parsed
  and ignored) relative to the border box. Applies to block-level boxes and `inline-block`; non-replaced
  inline boxes ignore it. Painted by compositing an offscreen surface of the box and its descendants
  through the matrix (bilinear, exact when pixel-aligned), so layout and hit areas are unaffected; the
  scrollable overflow around it includes it where it is shown. A transformed box is a stacking context (like `opacity < 1`; at layer 0 unless it is
  positioned, then its `z-index`): the whole context, negative and positive z layers included, paints
  inside one transform group. It is also the containing block of `absolute` and `fixed` descendants. A non-invertible, non-finite or absurd matrix (also `skewX(90deg)`) paints nothing for the
  box. **Deviations:** upscaling resamples the 1x surface (blurry rather than re-rasterized); a surface
  over 2^25 pixels paints nothing; groups nest at most 32 deep together with opacity layers.
- `filter` (Filter Effects 1): **Implemented** (not inherited). `none | <filter-function>+` with
  `blur()`, `brightness()`, `contrast()`, `grayscale()`, `hue-rotate()`, `invert()`, `opacity()`,
  `saturate()`, `sepia()` and `drop-shadow()`; at most 32 functions per value (more is invalid). Numbers
  and percentages must not be negative (`grayscale`, `sepia`, `invert`, `opacity` clamp to 1), a missing
  argument takes the spec default, `blur()` takes a non-negative length (the standard deviation),
  `drop-shadow()` is `<color>? <length>{2,3}` (no spread; `currentcolor` by default). The `url()` form
  (SVG filters) is invalid. The colour functions use the Filter Effects §12 matrices in sRGB on
  unpremultiplied colour; blur is three box passes (as for `box-shadow`). A filtered box is a
  stacking context and the containing block of `absolute` and `fixed` descendants, and the whole context
  paints into one offscreen group (opacity outside, then the transform, then the filter innermost, so the
  filter runs in the box's own coordinates). The group's bounds grow by the blur and drop-shadow reach, so
  culling, the display index and clips see the blur; clips outside the group apply to the filtered result
  (content outside a clip can still blur into it). Hit testing is unaffected. **Limits:** blur and
  drop-shadow deviation capped at 100 px, drop-shadow offsets at 10 000 px, only the first 8 `blur()` /
  `drop-shadow()` functions of a chain are applied, a surface over 2^24 pixels paints nothing, groups nest
  at most 32 deep with the other offscreen groups; `calc()` is not accepted for percentages or angles.
- `backdrop-filter` (Filter Effects 2 §3): **Implemented** (not inherited). `none |
  <filter-function>+` with the same functions and limits as `filter` (`blur()`,
  `brightness()`, `contrast()`, `grayscale()`, `hue-rotate()`, `invert()`, `opacity()`,
  `saturate()`, `sepia()` and `drop-shadow()`, at most 32 functions; `url()` is invalid). A
  box with `backdrop-filter` other than `none` is a stacking context, a containing block for
  `absolute` and `fixed` descendants and a backdrop root: it paints into one offscreen group
  whose surface is first filled inside its border box (clipped by an anti-aliased mask of
  `border-radius`) with the parent backdrop behind it run through the filter functions, then
  its own background, border and content paint over that result (Filter Effects 2). Spatial
  functions sample the backdrop image with the mirror edge mode at the border box (a part of
  the border box cut away by an outer clip is clamped to the available edge). The group's
  `opacity` (folded into the group instead of a separate layer) fades the filtered backdrop
  too; clips outside the group apply to the result and the backdrop is read only inside them.
  A descendant's `backdrop-filter` samples the group's surface, not the page behind it. Hit
  testing is unaffected. **Limits:** blur and drop-shadow deviation capped at 100 px,
  drop-shadow offsets at 10 000 px, only the first 8 `blur()` / `drop-shadow()` functions of
  a chain are applied (like `filter`). **Deviations:** the box's own `transform`, `mask`,
  `clip-path`, `filter` and `mix-blend-mode` apply to its own content and not to the filtered
  backdrop, which is read in the box's untransformed coordinates; a group that does not fit
  the layer limits (32 nested surfaces, 2^27 live pixels) paints its content without the
  backdrop effect; a backdrop over 2^24 pixels, or filter work past 2^27 pixel passes per
  frame, is left unfiltered.
- `clip-path` (CSS Masking 1 §5, CSS Shapes 1 §3): **Implemented** for basic shapes (not inherited).
  `none | [<basic-shape> || <geometry-box>]` with `inset(<lp>{1,4} [round <border-radius>]?)`,
  `circle([<radius>]? [at <position>]?)`, `ellipse([<radius>{2}]? [at <position>]?)`,
  `polygon([nonzero|evenodd,]? <lp> <lp>#)`, `rect(<lp>{1,4} [round <border-radius>]?)` and
  `xywh(<lp>{2} <length-percentage [0,∞]>{2} [round <border-radius>]?)` (the rectangles lower to
  insets; `rect()` accepts `auto` as the box edge); a radius is a length-percentage, `closest-side` or
  `farthest-side`; `shape([nonzero|evenodd,]? from <position>, <command>#)` with `move`, `line`,
  `hline`, `vline` (`by` or `to`; axis keywords for `to`), `curve` (`by` or `to` with one or two
  control points separated by `/`, each optionally `from start|origin|end`), `smooth` (optional one
  control point), `arc` (`by` or `to`, `of <rx> [<ry>]`, `cw`/`ccw`, `large`/`small`, `rotate
  <angle>`) and `close`; `path([nonzero|evenodd,]? <string>)` takes SVG path data with absolute and
  relative `M`/`L`/`H`/`V`/`C`/`S`/`Q`/`T`/`A`/`Z` commands, implicit repeats and exponents
  (SVG 2 §9.3); `S`/`T` reflect only a cubic/quadratic predecessor and otherwise use the current
  point as the control. `path()` becomes the equivalent `shape()` commands in px with the same
  fill rule, so it computes and serializes as `shape()`. A `shape()` or `path()` is capped at 1024
  commands and flattened to at most 65 536 points, with coordinates clamped to 1e7 px. `clip-path` transitions interpolate two `shape()`
  values at the same reference box when the fill rule, command kinds, directions, control counts and
  reference kinds, and arc `cw`/`large` flags match; otherwise the change is discrete. `shape-outside`
  shares this flattener. A move starts a separate contour. The 1024-point polygon limit applies
  across all contours of a float exclusion. Larger exclusions are empty. The geometry box (`border-box` by default,
  `padding-box`, `content-box`, `margin-box`)
  may come before or after the shape and alone clips to that box. `url()` is invalid on a CSS box,
  and a polygon with more than 1024 points is invalid. The SVG boxes `fill-box`, `stroke-box` and
  `view-box` stand for `content-box`, `border-box` and `border-box`. Percentages resolve against the reference box (the circle radius against
  `sqrt(w^2 + h^2) / sqrt(2)`). A clipped box is a stacking context (not a containing block) and paints
  into one offscreen group, inside its transform group and outside its filter group, cut by an
  anti-aliased mask of the shape; descendants are clipped with it. Hit testing treats the shape as a clip.
  `@supports` is true for the supported forms. **Deviations:** a group that does not fit the layer limits
  (32 nested surfaces, 2^27 live pixels) paints nothing rather than showing unclipped content; `inset()`
  whose opposite offsets exceed the box is the empty shape (hides the box); a lone `<geometry-box>` follows
  `border-radius` only for `border-box`; circle and ellipse centres take one or two values.
  `shape()` starting points and absolute end points also take edge offsets (three or four
  components). Relative `by` commands still require coordinate pairs. As before,
  non-atomic inline elements ignore `clip-path`; coordinates and radii are capped at 1e7 px.
- Image masks (CSS Masking 1 §6): **Implemented** for `none`, gradients, `url()` images and
  `image-set()`. `mask-image: none | <image>#`,
  `mask-mode: alpha | luminance | match-source` (`match-source` is alpha for gradients and images;
  luminance uses the `feColorMatrix` luminance-to-alpha coefficients times the alpha, in sRGB),
  `mask-repeat`, `mask-position`, `mask-size`, `mask-origin`, `mask-clip` (the three CSS boxes and
  `no-clip`; `fill-box` stands for `content-box` and `stroke-box`/`view-box` for `border-box`),
  `mask-composite: add | subtract | intersect | exclude` and the `mask` shorthand,
  with up to 16 layers parsed and placed like background layers (positions, sizes,
  `repeat`/`space`/`round`). A `url()` is resolved against the sheet's base URL when it has one,
  is an image reference (there is no SVG `<mask>` support: `url(#id)` fails to load), and loads
  through the same resource map, URL policy, CSP, decode limits and restyle-on-arrival path as
  `background-image` (one decode per URL; a broken, missing or unloaded image is a transparent
  black layer, so the box is not painted); `image-set()` shares the background candidate limits
  and density selection. The layers compose bottom-up; the last layer's operator is ignored; a
  `none` layer is transparent black and an all-`none` list is no mask. A masked box is a stacking
  context (not a containing block) painted into one offscreen group inside its transform group and
  outside its clip-path and filter groups; descendants are masked with it. The mask does not
  affect hit testing (§6.1). Not inherited. **Not supported:** SVG `<mask>` references,
  `image()`/`cross-fade()` and other image functions, `margin-box`, `mask-type`, and the other
  `-webkit-mask-*` aliases (`-webkit-mask-box-image` is supported with `mask-border` below).
  **Limits:** a group over 2^24 pixels, or past 2^28 mask pixel passes per frame (layers with a
  gradient, `url()` image or `mask-border` source each count a pass), paints nothing; at most
  4096 tiles of a layer's image paint (then only the first tile; `repeat`/`round` are one
  repeating shader when the tile aligns and `space` paints tiles one by one); image geometry is
  capped at `MAX_TILE_SIZE` (10^7 px); the layer limits of the other groups apply (32 nested
  surfaces, 2^27 live pixels). Non-atomic inline elements ignore masks like `clip-path`.
- `mask-border-*` and `mask-border` (CSS Masking 1 §8, plus the `-webkit-mask-box-image` alias):
  **Implemented** (partial; not inherited). `mask-border-source`, `-slice` (with `fill`), `-width`,
  `-outset`, `-repeat`, `-mode` (`alpha` initial or `luminance`), the `mask-border` shorthand and
  the `-webkit-mask-box-image` shorthand and longhand aliases parse, compute, serialize and work
  in `@supports`. Omitted shorthand parts take the mask-border initial values (`none 0 / auto /
  0 stretch alpha`); the `mask-border` shorthand resets omitted parts and the `mask` shorthand
  resets all `mask-border-*` longhands. The image (a gradient or a loaded `url()`) uses the
  `border-image` nine-slice geometry and piece layout and is painted into the box's mask group
  as the bottom layer, converted through `mask-border-mode`; a `url()` that has not loaded is a
  transparent black layer. `-webkit-mask-box-image*` maps to the same longhands (its shorthand
  accepts the same grammar with an optional mode and does not reset `mask-border-mode`). Limits:
  the mask group limits (`MAX_MASK_PIXELS`, `MAX_MASK_WORK`), `MAX_BORDER_IMAGE_TILES` per region,
  and the image resource caps. Not supported: SVG `<mask>` references, other image functions,
  and other legacy WebKit `-webkit-mask-box-image` quirks.
- `background-blend-mode` (Compositing and Blending 1 §7.1): **Implemented** (not inherited).
  all 16 separable and non-separable modes (`plus-lighter` invalid), a list of at most 16 values
  repeated or truncated to the `background-image` layer count, computed and serialized per layer;
  the `background` shorthand resets it. A box with a blended image layer paints its background
  colour and image layers in an isolated offscreen group (`PushBackgroundBlend`/`PopBackgroundBlend`)
  so each layer blends with the colour and the layers below it, never with the content behind the
  element; each non-normal layer is its own offscreen group (`PushBlend`/`PopBlend`) composited
  with its mode (for `background-clip: text` that group wraps the text clip group). On the root
  box (or a `<body>` background propagated to the canvas) the group starts with the canvas
  colour, or transparent when the root has no background colour, so the canvas base is not part
  of the blend. **Deviations:** past the layer limits (32 nested surfaces, 2^27 live pixels) the
  background group is flattened and its layer blend groups paint with normal blending; on the
  root box the group starts from the canvas colour as composited over the white canvas.
- `mix-blend-mode` and `isolation` (Compositing and Blending 1): **Implemented** (neither inherited).
  `mix-blend-mode: normal | multiply | screen | overlay | darken | lighten | color-dodge | color-burn |
  hard-light | soft-light | difference | exclusion | hue | saturation | color | luminosity`, each mapped to
  the tiny-skia blend mode of the same name; `plus-lighter` is invalid. `isolation: auto | isolate`. A box
  with a blend mode other than `normal`, or with `isolation: isolate`, is a stacking context (but, unlike
  `filter` and `transform`, not a containing block for `absolute` / `fixed` boxes) and paints into one
  offscreen group, outermost of its opacity layer, transform and filter groups. The group is composited
  onto the surface below (the backdrop: the nearest enclosing group, or the page) with the blend mode, and
  because it has its own surface it isolates its descendants' blending. Opacity < 1, transform and filter
  groups isolate too; `isolate` on a box that already has one adds no extra surface. **Deviations:** a group
  that does not fit the layer limits (32 nested surfaces, 2^27 live pixels) is painted straight into the
  surface below with normal blending, so its content still shows but neither blends nor isolates; blending
  is done on premultiplied colour by tiny-skia; the page background is the backdrop of top-level groups
  (no separate canvas group). Hit testing is unaffected.
- `aspect-ratio` (CSS Box Sizing 4 §7): **Implemented for block, `inline-block`, flex and grid
  items** (not inherited).
  `auto`, `<ratio>` (`16 / 9`, `1.5`) and `auto && <ratio>` in either order; negative, zero (except the
  degenerate `0 / 0`, which is `auto`), non-numeric and `calc()` parts are invalid, and the computed ratio is
  clamped to 1e-6..1e6. `@supports (aspect-ratio: 1)` is true. With `height: auto` the height is
  `width / ratio` (the width being definite, stretched or shrink-to-fit), clamped by `min-` / `max-height`;
  an `inline-block` with `width: auto` and a definite (or definite percentage) height gets
  `height * ratio`, clamped by `min-` / `max-width`, and that width also feeds shrink-to-fit
  contributions; a block-level box in normal flow with an auto width and a definite height takes its width
  from the ratio too (also as an intrinsic contribution). Out-of-flow boxes derive an auto width from a definite
  height and an auto height from the used width. `box-sizing` selects the box the ratio applies
  to, except for `auto && <ratio>`, which applies to the content box. When the height came from the ratio, `min-height: auto` is the automatic minimum size: the box grows
  to fit taller content unless `overflow-y` is not `visible`, and never beyond `max-height`.
  A flex item's auto cross size follows from its used main size (rows take the height, columns the
  width), and a content `flex-basis` with a definite cross size takes the flex base size from the
  ratio (CSS Flexbox 1 §9.2 step 3B, including wrapping containers with an explicit cross size). A grid item's row contribution is
  the ratio-derived height, so an auto row grows to it (§11.5).
  **Simplifications:** the transferred min/max constraints of §7.2 are implied (the width is already
  clamped, so the derived height respects `min-` / `max-width`; a clamped height does not re-derive the
  width). A normal-flow block with a ratio-derived automatic width and non-scrollable overflow
  takes the min-content width as its automatic minimum, capped by max-width. Out-of-flow
  boxes have no `min-height: auto` growth. Tables and table cells
  ignore the property.
- `width` / `min-width` / `max-width` keywords `min-content`, `max-content`, `fit-content` and
  `fit-content(<length-percentage>)` (CSS Box Sizing 3 §2.1, Box Sizing 4): **Implemented for block,
  `inline-block` and out-of-flow boxes**, and for flex items. `min-content` / `max-content` are the box's content-box
  min- / max-content widths (`crate::intrinsic`, memoized in `content_intrinsic`; padding and border come on
  top whatever `box-sizing` says); `fit-content` is `min(max-content, max(min-content, available))` with the
  space left by margins, padding and border; `fit-content(L)` clamps `L` (a `<length-percentage>`, resolved
  against the containing block and as a border-box length under `box-sizing: border-box`) the same way.
  A `calc-size()` value evaluates its calculation with `size` standing for its basis (see the
  `calc-size()` item above), and its keyword bases use the same sizes.
  On `min-width` they are floors, on `max-width` caps. A keyword replaces the shrink-to-fit width of an
  `inline-block`. `auto`, negative lengths, `fit-content(auto)`, `fit-content()` and the prefixed
  `-webkit-` / `-moz-` forms are invalid. On the block axis (`height`, `min-height`,
  `max-height`) all four keywords take the content's block size (CSS Box Sizing 3 §3.2: the
  min-content block size of a block container is its max-content one, so `fit-content` and
  `fit-content(L)` are the same size there), applied once the content is laid out: a preferred
  `height` of that size (the `top` / `bottom` stretch does not apply), a cap on `max-height` and
  a floor on `min-height`. Block flow, floats, out-of-flow boxes and `inline-block` boxes apply
  them. Intrinsic preferred heights prevent cross-axis stretching in flex rows and grids.
  Table boxes, cells and replaced boxes keep their own sizing rules. In an intrinsic contribution (an ancestor's shrink-to-fit) `fit-content` and
  `fit-content(%)` act as `auto`, as the available space is unknown. A descendant's percentage
  height resolves against the height before these keywords clamp it (there is no second layout).
  `flex-basis` and `flex` accept the intrinsic keywords and `fit-content(L)`. Rows use
  the measured inline widths and columns use the measured block content size.
- `stretch` and `stretch(<length-percentage>)` on `width`, `min-width`, `max-width`, `height`,
  `min-height`, `max-height` and their logical `inline-size` / `block-size` forms (CSS Box Sizing 3
  §3.2, Box Sizing 4 §4.2): **Implemented on both axes.** The stretch-fit size is the argument
  (or the containing block's size in the axis) minus the margins, border and padding, floored at
  zero (the inner size is never negative); `box-sizing` does not change it, a percentage is of the
  containing block's size in the axis, and a block-axis margin that would be adjoining to the
  parent's if its sizing properties were initial is treated as zero (a box in a block formatting
  context subtracts all of them). On `min-*` the size is a floor and on `max-*` a cap; an
  indefinite containing block size leaves `stretch` and percentage `stretch()` `auto` (a length
  argument still resolves; an intrinsic contribution treats `stretch` the same way). On the block
  axis it applies to a box in normal flow, the root, a float, an `inline-block`, a block-level
  table (as that table's minimum height), a replaced element (which keeps its ratio in the other
  axis and transfers `min-*` / `max-*` through it) and an absolutely positioned box (the
  stretch-fit area is the containing block's padding box between the insets, or from the static
  position to its far edge; an aligned static position in a flex or grid container uses the
  padding box), and a positioned box with an `aspect-ratio` transfers a definite `min-*` /
  `max-*` block size to the inline axis. On flex items it resolves against the flex line: the
  cross size of a row or column line (including wrapping lines, where the stretch-fit size
  contributes to the line before resolving against it) and the container's main size in a
  column. On grid items it resolves against the grid area and definite tracks, including
  replaced items, whose ratio transfers the stretch size to the other axis. On the inline axis
  it applies to width and the width limits through the ordinary box sizing of block boxes,
  floats, `inline-block` and other atomic inlines, flex and grid items, out-of-flow boxes,
  replaced elements and block-level tables. Table row groups, rows and cells resolve block-axis
  `stretch` against the table's definite content height (an indefinite table height acts as
  `auto`), as minimums on the row group's rows, the row or the cell; a cell's stretched height is
  a definite base for percentage-height children. Table cells take `stretch()` widths and
  `min-width` / `max-width` length limits (the border box, margins not applying); a percentage
  goes to the column's percentage share and a bare `stretch` width or percentage limit acts as
  `auto` while columns are measured. A table wrapper's block margins are subtracted by the
  stretch-fit size even as a parent's last child. In vertical writing modes the physical size
  keywords map through the writing mode in the transposed layout (width and height swap, with
  their minimums and maximums): `stretch` works on both axes for vertical roots and their
  descendants, including percentage children. **Not supported:** intrinsic size keywords
  (`min-content`, `max-content`, `fit-content`, `calc-size()`) in a vertical subtree, which is
  still laid out horizontally; table-cell `max-height: stretch` only caps the cell's minimum
  height (taller content is not clipped).
- `visibility: visible | hidden | collapse`: **Implemented**. Inherited;
  `collapse` computes to `collapse`, paints like `hidden`, and on flex items (CSS Flexbox 1 §4.4)
  removes the item from the main axis and from rendering (including descendants with
  `visibility: visible`) while leaving a strut equal to its first-round line cross size: the
  first round runs uncollapsed, the second collects collapsed items with zero main size and no
  gap, ignores them in flex distribution, alignment and baselines, and floors each line's cross
  size by its struts before `align-content: stretch`. The second round is bounded by the flex
  re-layout budgets; when they are spent the first round is kept (collapsed items keep their
  space, painting like `hidden`). On table rows, row groups, columns
  and column groups, it removes the track (CSS 2.1 §17.5.5): it is sized like the others, then takes
  no height / width and no `border-spacing`, so the table shrinks; its cells are not shown (even
  `visibility: visible` ones), cells that span into it start at their first track and are clipped
  to the tracks that remain; a collapsed row group / column group collapses all its rows / columns.
  Deviations: a table that itself computes to `collapse` (inherited) collapses nothing; collapsed
  borders are not re-resolved around a collapsed track (its two border lines overlap, its own
  segments are not painted); the table's intrinsic widths still count collapsed columns. A hidden box keeps its layout but paints none of its own
  items: background, border, outline, list marker, text, decorations and inline box fragments. Its
  opacity layer and `overflow` clip stay, so a descendant with `visibility: visible` still paints
  (faded and clipped as usual).
- Canvas background propagation (CSS Backgrounds 3 §2.11.2): **Implemented**. The root element's
  background (else, only when the root has neither a colour nor an image and is an `<html>` root,
  `<body>`'s) becomes the canvas: the colour is the display list's canvas colour, which clears the
  whole frame at any scroll position (white when there is none), and the gradient / `url()` layers
  are painted over the whole canvas (`viewport` width by document height), positioned in the root
  element's box (a propagated `<body>` list moves onto the root box in the layout tree); the
  element that supplied them does not paint them again. Each canvas image layer is clipped by its
  `background-clip` value relative to the canvas: `border-box` (and `text`) clips to the whole
  canvas, `padding-box` to the canvas inset by the root's border, and `content-box` to the canvas
  inset by its border and padding (a propagated `<body>` background is treated as specified on
  the root, so those insets are the root's). The canvas colour is never clipped: it still fills
  the whole frame. Canvas image corners stay square (the root's `border-radius` is not applied to
  the canvas). A `display: none` root generates no box
  but its `background-color` still colours the canvas (an image on it paints nothing; its `<body>`
  is not consulted). `background-attachment: fixed` on the root works (see below).
- Gradient backgrounds (`background-image` and the `background` shorthand): `linear-gradient()`, `radial-gradient()`,
  `conic-gradient()` and the three `repeating-` forms: **Implemented**.
  CSS Images 3 §3.1: `<angle>` (deg, grad, rad, turn, unitless 0) or `to <side-or-corner>` (default
  `to bottom`; "magic corners" for corners; line length `abs(W sin A) + abs(H cos A)`), colour stops
  with one or two `<length-percentage>` positions, the §3.4.3 stop fixup, transition hints (the
  exponential midpoint curve, approximated by 32 linear pieces), stops outside the line, hard stops,
  and premultiplied-sRGB interpolation (segments with differing alpha are split into 16 pieces for
  the shader). Several comma-separated layers stack, the first on top, over `background-color`. The
  image is sized to the padding box and repeats (the initial `background-origin: padding-box`,
  `background-repeat: repeat`) into the border box (initial `background-clip: border-box`), with
  `border-radius` clipping. Caps: 256 stops per gradient, 16 layers, 64 repeated tiles per box (conic: also at most the surface's pixels per layer). The same gradient images are `<image>` items of generated `content` (CSS Generated Content 3 §2): there a gradient is an inline replaced box of the default 300 x 150 CSS px object size or the element's given size, painted once filling its content box and clipped by `border-radius`, under the 64-content-item cap; `::marker` content gradients are not painted.
  `radial-gradient()` (CSS Images 3 §3.2): `circle | ellipse` with `closest-side | farthest-side |
  closest-corner | farthest-corner` (the corner ellipses keep the side ellipse's aspect ratio) or
  explicit non-negative sizes (one length for a circle, two lengths or percentages of the box for an
  ellipse), `at <position>` with the one to four value forms; stops are fractions of the horizontal
  radius; a zero radius becomes 0.001 px. `conic-gradient()` (CSS Images 4 §3.3): `from <angle>`,
  `at <position>`, stops as angles or percentages of a turn; tiny-skia has no sweep shader, so each
  pixel's colour is computed from its angle into a scratch pixmap (bounded by the surface) that fills
  the box as a pattern, so conic edges between hard stops are not anti-aliased. `repeating-*`: the
  stop pattern (first to last stop) repeats outward (conic: around); a period shorter than 0.01 px
  (1e-4 turn), such as equal first and last stops, paints the average colour. Colours interpolate in
  sRGB by default. An explicit `in <colorspace>` and optional polar hue direction reuse
  color-mix conversions, sampling 32 steps per interval after stop colors resolve to sRGB.
  Calculated stops and hints accept a percentage and up to two length units, or angles
  or percentages separately in conic gradients. A URL cannot be a stop. `background-size` (`auto | cover | contain |
  <length-percentage>{1,2}`; a gradient has no intrinsic size, so `auto`, `cover` and `contain` are
  the positioning area), `background-position` (the one to four value syntax, plus `-x` / `-y`),
  `background-repeat` (`repeat-x | repeat-y` and the two-value form of `repeat | no-repeat | space |
  round`), `background-origin` and `background-clip` (`border-box | padding-box | content-box`;
  the clip also clips `background-color`, with the matching inner `border-radius` radii) are
  per layer, and the `background` shorthand takes `<position> / <size>` and one or two box keywords
  (CSS Backgrounds 3 §3, lists repeat or truncate to the image count). Sizes and positions take
  lengths and percentages. Sizes also accept linear `calc()` expressions with percentages and
  up to two length units. Mixed dimensions resolve against each positioning area. Inline
  fragments can paint gradient tiles. `background-attachment: scroll | fixed | local`
  (CSS Backgrounds 3 §3.4) per layer, also in the shorthand: `fixed` positions the layer in the
  viewport (the initial containing block, whatever `background-origin` says) and the rasteriser
  moves it by the page scroll (`DisplayItem::Gradient` / `BackgroundImage` carry a `fixed` flag, so
  one display list is right at every scroll offset and the index culls by the painting area), still
  clipped to `background-clip`; inside an ancestor with `transform` or `filter` (and in an
  `<iframe>`'s document, whose scroll is a translation) it behaves like `scroll`. `local` in a
  scroll container positions the layer in the scrollable overflow area, which moves with the
  content (`background-origin` `border-box` / `content-box` grow / shrink that area by the border
  / padding), while the painting area of a `local` layer of a scroll container is cut to the padding
  box (not under the border, CSS Backgrounds 3 §3.10; the colour follows the last layer); in any
  other box it is `scroll`. A scrolled
  container rebuilds the display list (as for its content), a page scroll does not.
  `background-clip: text` (CSS Backgrounds 4 §3.8; in the longhand and the shorthand, where a lone
  `text` leaves the origin at `padding-box` and `text` is only valid as the last box) paints the layer
  and the colour only inside the glyphs of the box's text and its descendants' text (one
  `ClipShape::Text` group per layer, the glyphs filled one by one so touching glyphs combine like
  painted text; at most 65 536 glyphs from 16 384 boxes are collected). The painting area is the
  border box grown to the text, with square corners. Deviations: decorations, shadows and emphasis
  marks are not part of the area, the text of transformed descendants stays at its laid-out place, and
  on the root box (a background propagated to the canvas) `text` is `border-box`. `background-blend-mode`
  is described below; `url()` images are described under Images. A size that would need more
  than 64 tiles paints only the first tile. Painted for block-level boxes and `inline-block`s,
  not for inline elements' own fragments; `currentcolor` in stops is resolved against the element's
  own colour (also through `inherit`, using the parent's resolved colour).
- `border-image` (CSS Backgrounds 3 §6): **Partial**. `border-image-source` (`none | <gradient> |
  <url()> | <image-set()>`: gradients are linear, radial,
  conic and the `repeating-` forms; a `url()` loads through the same resource map, policy, CSP,
  decode limits and restyle-on-arrival path as `background-image`, resolved against the sheet's
  base URL when it has one, and `image-set()` shares the background candidate limits and density
  selection),
  `-slice` (1 to 4 numbers or percentages, `fill`), `-width` (lengths, percentages, numbers as multiples of
  the border width, `auto` = the border width for a gradient and the slice size for a `url()` image; 1 to 4 values),
  `-outset` (lengths and numbers, 1 to 4), `-repeat` (`stretch | repeat | round | space`, 1 or 2 values) and
  the `border-image` shorthand (any order, `/` forms); not inherited; the `border` shorthand resets it.
  A gradient is sized to the border image area (the border box grown by the outset) and cut into nine slices;
  a `url()` image's natural pixels are the slice units (numbers are image px, percentages of the natural
  size); corners stretch, the edges and the `fill` middle follow the repeat modes (`repeat` centres a tile, `round`
  rescales to a whole number, `space` shares the leftover space around whole tiles), widths that do not fit
  are scaled down together (§6.4). A missing or failed `url()` image paints nothing, so the border style
  shows. It replaces the border styles' painting (border widths still lay out), is
  not clipped by `border-radius` (box-shadow and background still use it) and follows `opacity`. Limits: at
  most 64 tiles per region (more: stretched), `calc()` not accepted for the plain numbers of the slice, width
  and outset, no `image()` or `cross-fade()`, not painted on `::first-line`, collapsed table borders ignore
  it; pieces are snapped to device pixels (no anti-aliasing). Inline (non-atomic) fragments and `::first-letter`
  boxes paint it too: with `box-decoration-break: slice` the image is cut at the fragment break edges from the
  assembled box, with `clone` every fragment repeats the whole box; an inline fragment's gradient stops share
  the `MAX_INLINE_GRADIENT_STOPS` budget.
- `border-radius` (all longhands, the shorthand with `/`, §5.5 overlap scaling, calc): **Implemented**.
  Rounded backgrounds and borders (solid, dashed, dotted and double; see "Border styles"). Mixed
  side colours are clipped per side. Descendants of a box with `overflow` other than `visible` on
  both axes are clipped to the rounded padding edge (inner radius = outer radius minus the border
  width, floored at 0; CSS Backgrounds 3 §5.3), also for layered descendants and nested rounded
  clips (they intersect), and hit testing honours it. With `overflow` clipping one axis only the
  clip stays rectangular.
- `overflow` / `overflow-x` / `overflow-y` clipping: **Implemented**. `overflow` is a shorthand for the
  two longhands (`visible | hidden | clip | scroll | auto`, one or two values, x first) with the CSS
  Overflow 3 §3.1 computed rule (`visible` next to `hidden`/`scroll`/`auto` computes to `auto`, `clip` to
  `hidden`). Descendants are clipped to the padding box on each clipping axis (the other axis is
  unbounded) with a clip stack in the display list (a rounded padding edge is clipped through a clip-path group, see `border-radius`). Nested clips intersect; at
  most 256 nested clip entries (`MAX_CLIP_DEPTH`), deeper clips are folded into the innermost entry.
  Scrolling: a box with `hidden`, `scroll` or `auto` on an axis is a scroll container (see "Scroll containers"
  below); overlay scrollbars are painted by the engine on request; `scrollbar-gutter: stable` still
  reserves the gutter on a scroll container and the root's viewport whether or not it overflows (see
  "Scroll containers"). Deviations: `overflow` other than
  `visible` and `clip` establishes a block formatting context (children's margins stay inside and its
  floats stay inside and grow its auto height), so `hidden` and `clip` also differ there;
  `overflow-clip-margin: <visual-box> || <length [0,inf)>` (default `padding-box`; not inherited) is
  implemented for `overflow: clip` only: the clip starts from the content, padding or border edge and
  grows outward by the length on every `clip` axis, and rounded corners (both axes `clip`) grow their
  radius by the same amount (a square corner stays square); `hidden`/`scroll`/`auto` ignore it. The
  computed length including math is clamped to 0–1e7 px. Percentages and negative literals are invalid.
- Scroll containers (CSS Overflow 3 §2): **Implemented** (partial). Boxes with `overflow-x/y` of `auto`,
  `scroll` or `hidden` have a scroll offset per element (`lode_layout::scroll_containers` gives each box's
  padding box and scrollable overflow area: padding box united with the non-empty border boxes and lines of
  the descendants, where their transforms show them, and with the margin boxes of the in-flow children and
  floats plus the end padding; a nested box contributes nothing past the axes it clips; start
  overflow is not scrollable). The viewport scrolls to positioned and transformed boxes too. Offsets are clamped, re-clamped after layout, kept
  across restyle and relayout (resize) and dropped on navigation; the content is painted translated inside
  the clip (`lode_layout::apply_scroll`) and hit tests agree. `InputEvent::WheelAt` (position and both
  deltas) chains innermost box, ancestors, page; `overflow: hidden` is not user-scrollable but
  `View::set_scroll_offset_of` scrolls it; keys scroll the container around the focused element; Tab focus
  and fragments scroll through the container ancestors. `scroll-margin` (CSS Scroll Snap 1 §3; `1` to `4`
  `<length>` values, negative allowed, no percentages; not inherited) grows the target's border box into
  its scroll snap area, and `scroll-padding` (`auto` or a `1` to `4` value `<length-percentage [0,inf]>`;
  not inherited) insets each container's padding box into its optimal viewing region (percentages of the
  scrollport width/height) and the root element's insets the viewport's; Tab focus and fragment
  navigation align the snap area to that region (least movement, or the top edge for fragments) with the
  usual clamping, and both have their logical forms (`scroll-{margin,padding}-{inline,block}[-start|-end]`)
  and the one-to-four-value physical shorthands. `overscroll-behavior` (`auto | contain | none`,
  the `-x`/`-y` longhands, the `overscroll-behavior` shorthand with one or two keywords, x then y,
  and `overscroll-behavior-block` / `-inline` mapped through the writing mode; not inherited) is
  parsed, computed and serialized; wheel and key scroll chaining (also in frame documents) stops at
  a user-scrollable box at its end with `contain` or `none` instead of chaining to its ancestor
  scroll containers or the page (no bounce or glow exists, so `contain` and `none` behave alike).
  `scrollbar-gutter` (`auto | stable && both-edges?`,
  not inherited) is parsed, computed and serialized; on scroll containers and the root element's
  viewport `stable` reserves the gutter whether or not the content overflows (8 px with
  `scrollbar-width: auto`, 4 px with `thin`, none with `none`) on the inline end edge in horizontal writing
  (left in RTL, `both-edges` both edges), keeping the border and padding boxes: the content width shrinks by the
  gutter, the scrollport excludes it and an overlay scrollbar paints in it; `auto` reserves none and
  `overflow: hidden` reserves only for `stable`. Vertical writing reserves the bottom edge (top for RTL),
  or both edges, reducing the available height and the CSSOM client height. Scroll snapping (CSS Scroll Snap 1 §2, §6):
  **Partial**. `scroll-snap-type` (`none | [ x | y | block | inline | both ] [ mandatory |
  proximity ]?`, not inherited; `block`/`inline` map to `y`/`x`, the strictness defaults to
  `proximity`), `scroll-snap-align` (`[ none | start | end | center ]{1,2}`, block then inline,
  not inherited) and `scroll-snap-stop` (`normal | always`, not inherited) are parsed, computed
  and serialized. Each snap container's targets are the descendants whose nearest scroll
  container ancestor is that container; the viewport uses the root element's
  `scroll-snap-type`. A target's snap area is its border box grown by `scroll-margin`, aligned
  to the `scroll-padding`-inset snapport (`start`/`end` follow `direction` on the horizontal
  axis), clamped to the scroll range; at most 4 096 targets per document, in tree order.
  Wheel scrolling, scroll keys, Tab focus and fragment navigation settle on the nearest snap
  position (`mandatory` always; `proximity` when it is within half the snapport on that axis;
  `scroll-snap-stop: always` stops at the first such position crossed in the direction of the
  scroll; fragment navigation takes the nearest position). After a layout or style change a
  container snapped to a target stays on it when the target still exists and aligns, and
  otherwise snaps immediately to the nearest position (also with `scroll-behavior: smooth`);
  among several aligned boxes the focused element, then the `:target` element, is preferred.
  `scroll-snap-align` animates discretely through transitions (`allow-discrete`) and keyframes.
  Limits: programmatic scrolling
  (`set_scroll_offset_of`, CSSOM `scrollTo`), scrollbar dragging, smooth scroll animation
  targets and find's page scroll do not snap. Page snapping works on both axes. Targets are attached to the nearest scroll container, so an outer container does
  not see targets inside an inner scroll container. Scrollbars: **overlay** scrollbars (like macOS, Android and GTK: they take no layout space and are
  drawn over the content at the right and bottom edges of the padding box), on when
  `EngineConfig::show_scrollbars` is set (off by default, so existing pages and reftests render unchanged; the
  `lode-shell` window turns it on). The viewport gets one bar per overflowing axis.
  `overflow: scroll` always shows its axis, `auto` only when that axis overflows, `hidden` and `clip` none.
  8 px track (`scrollbar-width: thin`: 4 px, `none`: hidden but still scrollable), rounded thumb inset by a quarter
  of the thickness, at least 24 px long, proportional to the visible part; semi-transparent dark grey thumb and
  transparent track unless `scrollbar-color: <thumb> <track>` (inherited; `scrollbar-width` is not). A primary press
  on the thumb drags (proportional scrolling), on the track it pages by one visible size; a bar press never
  focuses, selects or activates the content under it. `View::scrollbars()` reports the geometry. Bars are added to the
  display list last (above everything, clipped by the ancestors' padding boxes; a later overlapping sibling,
  ancestor opacity, filters and clip paths do not affect them), 1024 boxes at most; none for containers inside
  transforms. Not supported: classic gutter scrollbars (a reserved gutter is blank without a bar), arrow buttons, hover feedback, auto-hide
  timers, a light variant for dark backgrounds, the root's `overflow`
  (`hidden` on `<html>` still shows a viewport bar). The main viewport and its nested scrollers preserve a
  visible in-flow block on vertical relayout (`overflow-anchor: auto`), excluding subtrees with
  `none`, transforms, sticky, absolute or fixed positioning, and ports with scroll snapping.
  Each pass examines up to 16,384 block boxes and keeps at most 128 anchors. The adjustment
  requires a surviving box in the same port with unchanged size. Horizontal page scrolling uses the right overflow edge and resets on navigation.
  Wheel steps, arrow keys, focus, fragments and CSSOM update the same offset.
  History restoration and compositor glides remain vertical. `position: sticky` inside a
  container uses its scrolled padding box as scrollport; the viewport-level sticky offset is unchanged.
- `text-wrap-mode: wrap | nowrap`, `text-wrap-style: auto | balance | pretty | stable` and the
  `text-wrap` shorthand (CSS Text 4 §5): **Implemented**. `text-wrap-mode` and
  `text-wrap-style` are inherited. Soft
  wrapping follows `text-wrap-mode` alone; the `white-space` shorthand sets it as in Text 4 (`pre`
  and `nowrap` give `nowrap`, the others `wrap`) in declaration order, so `white-space: nowrap;
  text-wrap-mode: wrap` collapses spaces and wraps, and `white-space: pre-wrap; text-wrap-mode:
  nowrap` preserves spaces and does not wrap. `balance` applies to a block that breaks into 2 to 6
  lines (`MAX_BALANCE_LINES`, the cap Chrome uses): the block is laid out again at the narrowest
  width, found by 12 bisection steps, that keeps the line count (each trial stops once it has more
  lines), and the lines are aligned within the full width (`text-align` and `direction` as usual),
  also inside the range left beside floats. The static positions of the block's out-of-flow
  children are those of the balanced lines (a marker that moves to another line moves its box).
  Justified lines use the full alignment width. Measurement passes reuse the dimensions
  of inline blocks. Only the final layout places them and consumes the inline box budget.
  Over 6 lines and with `nowrap`, balance uses ordinary wrapping. `pretty` keeps the last line of a block
  of 2 to 16 lines (`MAX_PRETTY_LINES`) from being shorter than a quarter of the line width: the
  block is laid out again with the line before the last one broken up to `PRETTY_STEPS` (4) break
  opportunities earlier, and the first trial that keeps the line count and ends in a last line of
  at least a quarter of the width (and inside it) wins, so the words of the line before move
  down. The static positions of the out-of-flow children follow the re-broken lines, the line
  before the last stays a middle line for `text-align` / `text-align-last` and justification, and
  no word moves across a forced break (a last line after a `<br>` stays short). Over 16 lines,
  and with `nowrap`, pretty uses ordinary wrapping. The last line of the block is measured
  with its atomic advances. `stable` keeps forward greedy wrapping, preserving earlier
  breaks on edits to the final word.
- `white-space-collapse: collapse | preserve | preserve-breaks | preserve-spaces | break-spaces`
  (CSS Text 4 §4.1, inherited) and the `white-space` shorthand's Text 4 syntax `normal | pre |
  pre-wrap | pre-line | <'white-space-collapse'> || <'text-wrap-mode'> || <'white-space-trim'>`:
  **Implemented**. The longhands are what the cascade stores and layout reads
  (`ComputedStyle::white_space_collapse`, `text_wrap_mode`, `white_space_trim`); the shorthand
  sets them (`normal` = collapse + wrap, `pre` = preserve + nowrap, `pre-wrap` = preserve + wrap,
  `pre-line` = preserve-breaks + wrap, `nowrap` = collapse + nowrap, `break-spaces` =
  break-spaces + wrap, `none` = trim none) in declaration order, and the parts may come in any
  order (`nowrap preserve discard-before`). `preserve-spaces` keeps spaces and tabs and turns each
  line feed into a preserved space (preserved spaces hang at the end of a wrapped line, as with
  `preserve`). `pre`, `pre-wrap`, `pre-line` and `normal` cannot be combined with another
  keyword; a repeated or unknown keyword makes the declaration invalid.
- `white-space-trim: none | discard-before || discard-after || discard-inner` (CSS Text 4
  §4.2): **Implemented**. Not inherited; parses, computes, serializes in canonical keyword order
  and is set and reset by the `white-space` shorthand. `discard-before` and `discard-after`
  discard collapsible white space immediately before the start and after the end of an inline
  element or an inline-block block container (across empty inline boxes and enclosing inline
  edges; not preserved white space, not inline-flex, replaced boxes or across atomics).
  `discard-inner` discards all white space at the start and end of an inline element (also
  preserved white space and segment breaks) and, for a block container, white space up to and
  including the last segment break before the first content and from the first segment break
  after the last content. Trimming happens before Phase I collapsing, in line layout and in
  intrinsic widths (which removes the wrap opportunity at a discarded space); trimming whitespace
  around block-level boxes (done by Phase I at line ends) and across block containers inside a
  block-in-inline are not implemented.
- `line-clamp: none | <integer>` and `-webkit-line-clamp` (CSS Overflow 4 §3, legacy): **Implemented**
  for block containers. A block container (`block`, `flow-root`, `list-item`, `inline-block`) shows at most N
  lines, counted over its own lines and those of its in-flow block-level descendants in document
  order; lines and boxes after line N are dropped (they take no space or paint), the content (with
  `height: auto`) ends at the bottom of line N, boxes cut through lose their bottom padding, border
  and margin, and line N ends in U+2026 (the `text-overflow` ellipsis code, forced: the line is cut
  to make room; at the left end in a right-to-left block). With N at least the number of lines
  nothing changes. `-webkit-line-clamp` applies only with `display: -webkit-box` and
  `-webkit-box-orient: vertical` (the one use browsers support; a `-webkit-box` is laid out as a
  block, there is no legacy flex-like box layout, `-webkit-box-orient: horizontal` is accepted but
  makes the clamp inert). `line-clamp: auto` uses the last line fitting a definite height or
  max-height. An integer with `auto` takes the earlier of the two limits. A flex or grid item can clamp its own block text. A trailing custom string
  (up to 256 UTF-8 bytes) or `no-ellipsis` controls the marker on an unprefixed clamp,
  including when the cut falls in a descendant. Floats beginning on discarded lines are dropped before
  computing the enclosing formatting context's height. Tables, flex, grid and inline-blocks
  participate atomically in an ancestor's line count. Percentage counts are invalid.
- `text-overflow` (CSS Overflow 3 §5.1, CSS Overflow 4 §4.1): **Implemented** for the
  edges of a line in a block with `overflow-x` other than `visible` (also in the anonymous blocks
  of such a block). Not inherited. `[ clip | ellipsis | <string> ]{1,2}`: one value applies only
  to the inline-end edge (line-right in a left-to-right block, line-left in a right-to-left one);
  two values give the line-left edge first and the line-right edge second (left and right in
  horizontal writing mode, whatever the direction). A line whose content overflows an applicable
  edge loses whole shaping clusters and atomic inlines that do not fit entirely from that visual
  edge until the U+2026 or the string of the block's own font fits; the marker is placed next to
  the remaining content as a text fragment, so painting and hit boxes see only the shortened
  line, also when both edges are marked (the inline element boxes end where the cut ends). With
  `white-space` other than `nowrap` it only affects lines that overflow (unbreakable words).
  If not even the marker fits, it is placed at the line start and clipped. `clip` (initial) is
  the previous behaviour. A `<string>` is at most `MAX_TEXT_OVERFLOW_BYTES` (256) bytes (a
  longer string makes the declaration invalid); its forced line breaks collapse (CR/LF/FF,
  U+2028 and U+2029: consecutive breaks and surrounding spaces/tabs become one, replaced by a
  space or removed between two East Asian wide or full-width characters). Markers
  take the block’s decorations and skip-ink settings. Clusters are the shaper's, so ligature parts may separate; markers
  have independent bidi ordering and follow vertical columns. Clamps count columns
  before transposition. In a right-to-left block an overflowing line (aligned to its right edge)
  loses whole clusters from its visual left end; mixed-direction lines are cut by position, not
  logical order.
- Render culls and translates the display list per frame. `lodestone` builds a `DisplayIndex` (an
  interval tree over item vertical extents) once per display list, so a frame visits `O(log n + k)`
  leaf items for `k` visible ones, in paint order. Layer and clip push/pop items are always
  visited (they are cheap and keep nesting identical), as are items with NaN extents, so the
  remaining per-frame cost is linear only in the number of push/pop items. Output is
  pixel-identical to the unindexed `rasterize_viewport`.
  A seeded random-list test checks this (M3.11); `View::debug_counters` reports items visited per raster;
  1080p raster of a 50 000 px page takes about 15-25 ms (see PHASE6_NETWORK_INPUT.md M3.11).
- CPU rasterization with tiny-skia to RGBA. **Implemented**. Frame size is clamped to 1..=16384 px
  per side.
- PNG encode and decode, image diff for reftests. **Implemented**
- GPU rendering with wgpu: **Implemented**. The compositor rasterizes device-aligned solid
  rectangles with rectangular clips on the GPU and uses tiny-skia for other tiles. It supports
  scrolling without painting, fixed layers and a main-thread fallback
  for scroll-dependent pages; see [design/GPU_COMPOSITOR.md](design/GPU_COMPOSITOR.md).
  Eligible transform, opacity and colour filter layers animate over cached tiles.
  `lode-shell --window --gpu` presents through it (a wgpu surface, no readback) on a compositor
  thread that scrolls pages without non-passive `wheel` listeners by itself (a wheel over a
  scrollable box or a frame goes to the view), for wheels and for scroll keys without focus.

### Embedding and shell

- `Engine`, `View`, `load_url`, `load_html`, `resize`, `render`, `drain_events`: **Implemented**
- Page zoom (`View::set_zoom` / `zoom` / `effective_scale`): **Implemented**. Zoom 0.25 to 5.0 (non-finite ignored) multiplies the
  scale factor, so layout, `@media` (`width`, `resolution`), `vw`/`vh`, `srcset` density, raster and hit testing all use the effective scale and text is laid
  out again, not scaled. API coordinates are CSS px of the zoomed layout. The page scroll keeps its fraction of the document height; container
  offsets keep their CSS px and are clamped. The shell maps Ctrl+= / Ctrl++ / Ctrl+- (steps of 1.1) and Ctrl+0.
  F9 in either window and `--readable` for viewport PNGs call
  [`View::fit_reading`](../crates/lodestone/src/reading.rs).
  In isolated windows zoom survives reload and is limited to a combined scale of 0.25 to 8.
  Not supported: text-only zoom,
  per-site memory, pinch zoom, animation.
  (minimal scope; see [ENGINE_ARCHITECTURE.md](ENGINE_ARCHITECTURE.md))
- Session history (back, forward, reload): **Implemented**. Each entry remembers its scroll
  position; back and forward restore it (after the re-fetched page is laid out, or between
  fragment entries). Reload and new navigations start at the top or the URL fragment's target.
- CORS (Fetch Standard request modes and the CORS check, phase F / security): **Implemented**.
  `lode_net::FetchRequest` has a `mode` (`RequestMode`: `NoCors`, `Cors`, `SameOrigin`, `Navigate`; documents
  default to `Navigate`, subresources to `NoCors`) and a `credentials` mode (`CredentialsMode`: `Omit`,
  `SameOrigin`, `Include`; default `Include`, so nothing changes for existing callers). The redirect driver
  enforces them for every `Fetcher` (`lode_net::cors`): in `cors` mode a cross-origin response (redirect
  responses too) must carry exactly one `Access-Control-Allow-Origin` that is `*` (not with credentials mode
  `include`) or the byte-equal serialized request origin (`null` for opaque origins), and with `include` also
  `Access-Control-Allow-Credentials: true`; a redirect to a URL with credentials fails, a cross-origin redirect
  from a cross-origin URL taints the origin so later hops send `Origin: null`, and cors tainting is sticky
  across hops; `same-origin` mode fails a cross-origin URL or hop; a `cors` request without an initiator fails.
  `FetchRequest::origin_header` is the `Origin` value (only with cors tainting, and for `POST`) and
  `include_credentials` the cookie decision; `HttpFetcher` sends `Origin` and, under credentials `omit` (or
  `same-origin` for a cross-origin URL), neither sends nor stores cookies; the HTTP cache varies on `Origin`.
  `lodestone`: `@font-face` loads use `cors` + `same-origin` credentials (CSS Fonts 4 section 4.9: a
  cross-origin font without a passing check fails, the next `src` entry or the fallback face is used; `data:`
  and same-origin fonts are unaffected); `<img crossorigin>` and `<link rel=stylesheet crossorigin>`
  (`anonymous`, empty or invalid = same-origin credentials, `use-credentials` = include) use `cors` mode, and
  a failed check is a failed load (broken image, sheet not applied); an `@import` of such a sheet inherits the
  mode; without the attribute the load stays `no-cors`. A `file:` URL with `crossorigin` fails; `data:` passes.
  Loads of one URL in different modes are separate loads. `ResourceRequest::mode` tells the embedder the mode.
  The script Fetch adapter checks preflight at every cross-origin hop that needs one, enforces
  `connect-src` and filters the response through `Access-Control-Expose-Headers`. The
  supported request and response types are described in `docs/design/JS_GATE.md`.
  EventSource uses these checks for live HTTP(S) streams and retries. The view
  delivers events incrementally and cancels sources on stop or page replacement.
  `Timing-Allow-Origin` (`lode_net::timing`): the redirect driver runs the TAO check on every hop and one failure
  hides the detailed Resource Timing of the whole chain; every subresource loader carries that result into the
  page's timeline (see `docs/design/JS_GATE.md`).
  Classic scripts read `crossorigin`. Modules use CORS by default. Combined exposure
  lists never expose cookies and a credentialed request treats `*` as a literal name.
  Not done: `crossorigin` on `<link rel=icon>`, `<video>` / `<audio>`
  (not supported), `Cross-Origin-Resource-Policy` and the `Cross-Origin-*-Policy` headers, Private Network
  Access, a `crossorigin` change after load for stylesheets of an already collected page beyond the normal re-collection.
- Referrer Policy: **Implemented**. `lode_net::ReferrerPolicy` (the eight policies and an empty
  default that behaves as `strict-origin-when-cross-origin`) and `referrer_for_policy` (the spec's "determine
  request's referrer": credentials and fragment removed, origin-only where required, 4096-byte cap falls back
  to the origin, `strict-*` and `no-referrer-when-downgrade` strip on a downgrade, `unsafe-url` keeps it;
  `referrer_for` is the default-policy wrapper). The document policy is the `Referrer-Policy` header (comma
  list, last recognised token wins), replaced by each valid `<meta name=referrer>` (the last wins; legacy
  `never`, `default`, `always`, `origin-when-crossorigin` accepted; read at load only). `referrerpolicy` on
  `<a>`, `<area>`, `<img>` and `<link rel=stylesheet>` overrides it; `rel=noreferrer` on `<a>`, `<area>` and
  `<form>` sends none (`noopener` has nothing to do without `window.opener`). Applied to link clicks, form
  submissions, URL `Refresh`, images, stylesheets, `@import` (referrer is the importing sheet, policy narrowed by its response)
  and fonts (referrer is the document); `FetchRequest::referrer_policy` is kept per hop by the redirect driver
  and a `Referrer-Policy` on a redirect response replaces it for later hops, narrowing only. Address bar,
  `load_url`, reload and back / forward send none. Not done: CSP `referrer`, workers, per-element
  policy for CSS `url()` images, later DOM changes of the policy.
- Declarative refresh and favicon discovery: **Implemented**. `<meta http-equiv=refresh>`
  and the `Refresh` response header (the header wins; else the first valid meta) start a timer at the
  first `pump(now)` after the commit, `PumpStatus::next_wakeup` is the deadline, and the navigation
  has cause `NavigationCause::Refresh` (delay 0 or same URL replaces the entry, else adds one; no
  target reloads). Link-click policy; delay over 24 h ignored; 20 instant refreshes in a row stop.
  The first valid meta can arrive in a mutation. A new navigation, `stop()` (and a
  fragment-only navigation) cancels the timer. `ViewEvent::FaviconChanged { nav, url }` reports the
  `<link rel=icon | shortcut icon | apple-touch-icon>` pick (`sizes` 32x32 or `any`, then the nearest larger square, then the largest smaller one, then the first;
  policy-checked as an image) at a commit when it differs from the last reported one (`None` after an icon page, no event
  for an icon-less first page; the embedder may then try `/favicon.ico`) and again when a mutation changes it; nothing is fetched or decoded. Not done:
  other `http-equiv` values, a `RefreshScheduled` event.
- `<meta name=theme-color>`: **Implemented**. The first `<meta name=theme-color>` outside
  `<template>` contents in tree order of the page document whose `content` is a valid CSS colour
  (the bounded declaration colour grammar, at most 1024 bytes; `currentcolor` resolves to black)
  and whose optional `media` query matches the viewport and environment is the theme colour.
  `Color` is re-exported and `ViewEvent::ThemeColorChanged { nav, color }` reports `Some(color)`
  when the pick changes at a commit (after `FaviconChanged`), on a mutation of nodes or `name`,
  `content` or `media`, and when a resize, zoom or safe-area change flips a media query (`None`
  clears a previous colour; an uncoloured page emits no event when the previous page had none);
  `View::theme_color()` returns the current colour. Frame documents are not read; nothing is
  fetched. Tests in `lodestone/tests/theme_color.rs`.
- Fragment navigation (M3.5): **Implemented**. A URL that only changes the fragment (link click,
  `load_url`, back/forward between such entries) pushes an entry, scrolls to the element with
  that `id`, else the first `<a name>` (percent-decoded; empty, `top` and a missing target go to
  the top), and emits `UrlChanged` only: no fetch, no rebuild, no `NavigationStarted` or
  `LoadFinished`. A fresh load scrolls to its fragment. Limits: an element without a box (empty
  inline anchor, `display: none`) scrolls to the next box in tree order; scroll containers other
  than the viewport are scrolled too: the target's scroll containers align it to their top edge and the page
  follows (horizontal alignment is not done).
- `EmbedderDelegate`: `navigation_request` and `permission_request`. **Implemented**. Subresource
  decisions go through the embedder's `ResourcePolicy` (`ResourceRequest`, `ResourceDecision`).
  **Implemented**. Permission requests from a non-opaque origin are answered first by the
  delegate's `permission_request` (`Allow` / `Deny`, denied by default; `AllowAll` stays
  navigation-only so headless permissions are denied), then by the handler installed with
  `View::set_permission_handler` when allowed (or granted without one), with the `WebPermission`
  event stream kept; a denied `beforeunload` permission lets the document leave. The view records
  the delegate's decisions in a bounded list (256 records, about 1 MiB of request data) returned
  by `View::permission_decisions()`.
- `lode-shell` PNG output: **Implemented**
- Window mode in the shell (winit and softbuffer): **Implemented**; keys go to the engine (Tab, Enter, Space, arrows, Page, Home, End) next to the
  shell shortcuts (Esc and Ctrl+Q quit, Ctrl+R / F5 reload, Alt+arrows history); wheel handling (`WheelAt` with the pointer position and both deltas; see "Scroll containers")
  not exercised. A right click prints `View::context_info` to stderr (no menu).
- Context menu information (`View::context_info`, `ViewEvent::ContextMenuRequested`): **Implemented** (partial).
  A secondary-button press emits `ContextMenuRequested { x, y }` once (on press) and does nothing else (no link
  activation, toggle, submit, focus or selection change; the release is ignored). `context_info(x, y)` reports
  the nearest `<a href>` (resolved and policy-checked like a click, `javascript:` gives none) with its rendered
  text (collapsed, 1000 chars), the `<img>` with its current `srcset` source and `alt`, the selection under the
  point (the field's own, or the document selection when the point is on it; 100 000 chars), whether the point
  is on an editable (not `readonly`, not disabled) text field, and the page URL. Not done: `<area>` (no image
  maps) and the menu itself.
- Hit testing (`View::hit_test`): **Implemented**: topmost element by display-list paint
  order, overflow clips, `visibility`, scroll offset and `border-radius`; text resolves to its element,
  misses return `<html>`. Follows 2D transforms (nested, with clips inside and outside groups; the
  returned point is in the element's local coordinates). Inline elements are targets through the
  text and the background/border fragments they have on each line, so a link wrapping across lines
  or nested spans hit per line fragment (M3.8; the design's `InlineFragment` table was not needed:
  the paint-order hit map already has per-line fragments). `pointer-events` (inherited; the
  SVG keywords count as `auto`); `HitTestResult` also carries `text` and the nearest `<a href>`
  as a resolved URL (`link`). Transparent subtrees and transformed boxes without ink keep their
  hit regions. A zero-opacity layer contributes no pixels.
- Pointer input (M3.9): **Implemented** (partial). `InputEvent::PointerMove | PointerLeave |
  PointerDown | PointerUp` (CSS px in the viewport, scroll added by the view; `Modifiers`,
  `PointerButton`). Events: `CursorChanged` (computed `cursor` keyword, `auto` resolved to text over
  text and the arrow elsewhere; the UA sheet gives `a[href]` `cursor: pointer`; up to eight cursor image URLs
  precede the required keyword. The regular CSS image loader applies CSP and image budgets.
  `View::cursor_image` supplies the first usable main-document image up to 128 by 128 pixels
  and a clamped hotspot. The native window displays a static frame, falling back to the keyword), `HoveredLinkChanged`, `OpenInNewViewRequested` (Ctrl or Meta
  click, middle click, `target=_blank`). A primary press and release on the same link navigates with
  `NavigationCause::LinkClick` through the delegate's `navigation_request` (which may deny); a press
  and release on different links, or the secondary button, does nothing. Only `http`, `https` and
  `file` links are followed; `javascript:`, `data:` (D10), `about:` and other schemes are ignored
  (no click, no hovered link). The window shell sets the window cursor and navigates on click.
  Keyboard (M3.10, `crates/lodestone/src/keyboard.rs`, `InputEvent::Key`): ArrowUp/Down scroll 40 CSS px,
  PageUp/PageDown/Space/Shift+Space a viewport minus 10%, Home/End the ends (clamped). Focus: `a[href]` and
  elements with an integer `tabindex` (negative: pointer-focusable only); Tab / Shift+Tab visit positive
  `tabindex` first, then 0 and links in tree order, wrapping, skipping `display: none`, non-visible
  `visibility` and box-less elements, and scroll the element into view. A press focuses the nearest
  focusable element or clears focus. `:focus-visible` (keyboard only) gets a UA ring (`outline:
  2px auto #1A73E8; outline-offset: 1px`, painted as a two-pixel focus ring in the UA focus
  colour following `border-radius`). Enter on a focused link activates it like a click
  (Ctrl/Meta+Enter: new view). `autofocus` takes the first focusable, shown element with a box
  in the page document's tree order after load if nothing else has focus (once per page; a
  closed `<dialog>` hides its `autofocus` element, and `show()` / `showModal()` focus the first
  `autofocus` descendant later). `accesskey` with Alt+key (Ctrl+Alt+key on macOS) or
  Alt+Shift+key focuses the first match in the page document (not inert or in template contents; tree order,
  space-separated tokens, case-insensitive) and runs a primary click (cancelable), then its
  activation (link, label, button, checkbox / radio, summary). No
  `FocusChanged` event (`View::focused_id` instead). **Implemented** (partial). Not done: text input,
  `autofocus` and `accesskey` in a frame's document, `accesskey` with other modifiers,
  `target` names other than `_blank` (the `target` of `<base>` is ignored),
  `rel=noopener`, OS drags, touch, context menus. Event dispatch to scripts: see the scripting entries (J3).
  Downloads: **Implemented** (`crates/lodestone/src/download.rs`). A document response with `Content-Disposition:
  attachment` (HTML too; `inline` is ignored), or of a type the engine cannot render (the old `NotRenderable`
  case, images included until image documents land), and an `<a download>` link activated by click or Enter
  whose URL is same-origin or `data:` (cross-origin: normal navigation) end the navigation with
  `ViewEvent::DownloadRequested { nav, url, suggested_filename, mime }` followed by `LoadFinished`; the page,
  history and scroll stay, there is no `LoadFailed`, and the body is not read (a link is fetched for its
  headers only). Name: `filename*` (UTF-8 only), `filename`, the `download` attribute, the URL's last path
  segment, `"download"`, sanitised (200 bytes, no separators, controls, bidi controls or leading dots, Windows
  device names prefixed). The engine never writes files. The embedder handles saving and progress.
  Mapped image areas use the link policy, and accepted data downloads emit `NavigationStarted`.
  Local map hit testing admits 16,384 nodes per lookup stage, 1,024 bytes per name, 65,536
  bytes per map for shape and coordinates and 2,048 numbers per area.
  Text selection and copy: **Implemented** (partial, `crates/lodestone/src/selection.rs`). Primary press and
  drag select text, a double click a word, a triple click a block; Ctrl or Meta + A selects all and + C queues
  `ViewEvent::CopyRequested` (no clipboard access); `View::selected_text()` (blocks and `<br>` are `\n`, soft
  wraps a space, collapsed white space stays collapsed). Painted as a translucent `#3390FF` highlight behind
  the glyphs (text colour unchanged); `::selection { color; background-color; text-shadow }`; `user-select: auto | none |
  text | all` and `-webkit-user-select`. A press in selectable text under
  `all` selects the outermost contiguous element with that used value.
  Dragging into it or extending a keyboard selection includes the whole
  unit. Explicit `none` descendants and inert content are skipped.
  Offsets count characters of a node's rendered text. Form field selection is separate
  (form controls part 4, below) and exclusive with it. Shift-click extends a
  selection in its own document. Double- and triple-click drags keep whole
  words and blocks in either direction. A top-document drag inside the
  top or bottom 24 CSS px (at most one quarter of the viewport) scrolls
  the page by up to 16 CSS px per frame at most 60 times a second.
  Not done: drag scrolling inside nested scrollports and frames, dragging to another window, list markers and generated content in the copy,
  paragraph spacing in the copy, bidi-aware visual selection across runs of a mixed line.
  Caret browsing (**partial**) uses the top document's rendered text and
  the existing 250,000 fragment selection limit. F7 and `View::set_caret_browsing`
  toggle a steady caret. Horizontal steps follow logical graphemes within
  a fragment, Ctrl or Meta steps by Unicode word segments. Up and Down
  target the nearest boundary to the preferred column on the next line
  with text. Home and End use the line or, with Ctrl or Meta, the document.
  Shift extends a range. Movement reveals the destination through enclosing
  scroll containers. Inert text is skipped. The mode resets on document
  replacement. Cross-frame movement, vertical writing, visual bidi movement
  and grapheme clusters split between fragments are outside this subset.
  Find in page: **Implemented** (`crates/lodestone/src/find.rs`). `View::find(query, FindOptions)` ->
  `FindResult { matches, active }`, `find_next`, `find_previous` (wrap-around), `stop_finding`. Searches the
  rendered text (collapsed white space, `text-transform` applied, a soft wrap is a space) per block; matches span
  inline element boundaries, not blocks; hidden text (`display: none`, `visibility: hidden`, closed `<details>`)
  is not searched, `user-select: none` text is. Case-insensitive by simple one-to-one Unicode lowercase folding;
  optional `case_sensitive` and `whole_word`; matches do not overlap. At most 1000 matches, 256 char queries.
  All matches are painted `#FFFF00` (alpha 0.6) and the active one `#FF9632` (alpha 0.8) behind the glyphs
  (`TextFragment::find`), coexisting with the selection highlight; the active match is scrolled into view through
  scroll containers and the page (centred); the first find activates the first match at or below the viewport top.
  Matches are recomputed after every relayout. The page's and every `<iframe>` document's text is
  searched in one tree order (a frame's matches at its `<iframe>`, counted together, painted in that
  frame's own display list, revealed through the frame and the page); see the `<iframe>` entry.
  `View::current_find` returns the latest result or None after close or navigation.
  Ctrl+F opens a separate shell window. Remote renderer documents are excluded.
  `FindOptions::ignore_accents` optionally ignores marks with a nonzero Unicode
  canonical combining class. Single-base canonical decompositions compare by base.
  A decomposed input needs at most one extra u32 index per cell, bounded by the
  4,000,000 cell cap per document including wrap separators. Highlight offsets
  still include trailing combining marks. No transliteration or compatibility folding.
  `View::find_at` selects a zero-based match without stepping through earlier ones.
  Displayed text field values and selected option labels are searchable, excluding passwords,
  placeholders and hidden values. Find keeps its own control offsets for painting.
  With `FindOptions::regex`, regex-lite searches each visible block independently.
  Case-insensitive regex matching uses ASCII folding. Invalid patterns produce no results,
  empty matches are ignored. Each search shares a 4 MiB budget for the sum of input suffixes
  supplied to regex searches, including retries and frame searches. Expressions have at most
  32 nesting levels and a compiled size limit of 64 KiB. Exhaustion can truncate results.
  `<base href>`: **Implemented** (`crates/lodestone/src/base_url.rs`). The base is the first `<base>` with an `href`
  in tree order (not inside `<template>`), resolved against the document URL; a value that does not parse or whose
  scheme is `data` or `javascript` leaves the document URL as the base (later `<base>` elements are not tried).
  `<a href>` (hover and click, fragment-only hrefs included), `<img src>`, `<link href>` and `<style>` `@import` /
  `url()` and `style=""` `url()` use it; the document URL stays the initiator for policy and mixed-content checks.
  A mutation that changes the base re-resolves everything in the next rendering update.
- `View::pump`, waker, `NavigationId` on navigation events, `LoadMode`: **Implemented** (phase 6,
  M3.0). Since M3.2, `http(s)` documents load asynchronously on the worker pool through an
  embedder `Fetcher` (`create_view_with`, `ViewServices`), `stop()`, a new navigation and dropping
  the view cancel for real; `file:` stays synchronous.
- Document mutation log, `DirtySet`, one coalesced rendering update per `pump()`/`render()`,
  `View::mutate`, debug counters: **Implemented** (step 2 of the invalidation design). Since
  step 6 a flush restyles incrementally (`lode_css::restyle`, change kinds, see
  [design/INVALIDATION_AND_NODE_IDS.md](design/INVALIDATION_AND_NODE_IDS.md)) and a change that
  only alters a block's `background-color` skips layout. Simple explicit `@scope` boundaries invalidate the affected subtree.
  Nested roots and limits count up to eight checks per selector toward a 32-check
  budget per tree entry. Complex, implicit-owner and over-budget scopes (including scoped
  selectors whose sibling combinator after `:scope` leaves the root's subtree), unsupported
  sheet or container changes, `::first-line` rules, unanchored
  `:has()` and viewport changes restyle everything. Parent-relative layout coordinates are **Implemented**
  (step 5: the layout tree stores every position relative to the content-box origin of the box that
  holds it; layout still computes in document coordinates and converts at the end). Incremental
  relayout is **Partial** (step 7). Normal-flow blocks with one plain text item can reuse
  their layout under identical placement, margin, text and style inputs.

### Later phases

- Content Security Policy (phase F, subresources): **Implemented**. `lode_net::csp` parses the
  `Content-Security-Policy` response header (every header field, comma-separated policies, each must
  allow) and `<meta http-equiv="Content-Security-Policy">` (only as a child of `<head>`, not in a
  template) and enforces `default-src`, `style-src`, `style-src-elem`, `style-src-attr`, `img-src`
  and `font-src` with the spec fallbacks for stylesheets (`<link>`, `@import`), images (`<img>`,
  `srcset`, `<picture>`, CSS `background-image` and the other CSS images the engine loads) and
  fonts (`@font-face`). Sources: `'none'`, `'self'`, scheme sources, host sources (scheme, `*.`
  wildcard, port or `*`, path), `*`, `'unsafe-inline'` and `'nonce-...'`; blocked inline `<style>`
  elements and `style` attributes are not applied. The check runs on the first URL and on every
  redirect hop (path ignored on hops, per CSP3) through the same hook as the embedder's
  `ResourcePolicy`; a blocked load makes no request, fails like any failed load and queues
  `ResourceBlocked`. Favicon URLs offered to the embedder go through `img-src`.
  Report-only policies produce local events for inline styles, image, stylesheet,
  font and Fetch requests without preventing the load. Not supported:
  network reporting, style hash sources (`'sha256-...'` parse but never match, and they disable
  `'unsafe-inline'` for `<style>` as in the spec), `nonce` on `<link>`, `'unsafe-hashes'`,
  `upgrade-insecure-requests` (recognised, URLs are not rewritten), `navigate-to`,
  `sandbox`; a `<meta>` policy applies to the whole document, not only to what
  follows it; a nonce changed after load does not re-check the `<style>`. Caps in
  [SECURITY_MODEL.md](SECURITY_MODEL.md).

- Images (phase 6, M3.7 part 1): **Implemented** without a network. `lode-image` decodes PNG, JPEG,
  GIF (first frame) and WebP under limits (16384 px per side, 2^25 px, 16 MiB encoded, checked from
  the header before allocating); `lodestone` loads `<img src>` from `data:` URLs and from `file:`
  URLs next to a `file:` document (when file access is enabled), through `lode_net::policy`
  (destination `Image`), synchronously while the page is built, with a per-page resource map keyed by
  URL (one decode per URL) and page caps (1024 URLs, 128 MiB encoded, 512 MiB decoded). `http(s)`
  images: see part 2b below.
  Part 2b, `http(s)` images: **Implemented**. Images and background images that need the network
  are fetched on the engine's worker pool through the view's `Fetcher` (redirects through
  `fetch_with_redirects`, mixed content upgraded to https, the embedder `ResourcePolicy` asked for
  the URL and every hop, `ResourceBlocked` events with destination `Image`) and decoded on the
  worker. Until `View::pump` applies the result the image is broken (specified size only); an
  arrival relayouts the page and invalidates the frame. One fetch per URL, at most 6 in flight per
  view, the rest queued; the page caps and the 16 MiB per image limit
  apply. A new document or `View::stop` cancels the page's fetches; late results are ignored by a
  per-page generation. `LoadFinished` waits until the page's images arrived, failed or were
  blocked; `View::pending_subresources()` tells how many are pending. No fetcher: they stay
  broken. Not done: no retry, no per-host connection limit, no
  `Content-Type` check (the type is sniffed); `<link>` sheets are fetched asynchronously too (see the stylesheet entry).
  Part 2a, `background-image: url()`: **Implemented**. `url()` (unquoted, quoted, with escapes; at
  most 8192 bytes, no modifiers) is a `background-image` layer value next to gradients and `none`,
  in several layers and in the `background` shorthand (computed as `ComputedStyle::background_urls`,
  indexed like `background_layers`). After the cascade the page build collects the `url()`s of the
  layout tree's boxes and loads them through the same loader, policy, limits and per-page resource
  map as `<img>` (one decode per URL, also when an `<img>` uses it); they are re-collected after
  each restyle. A `url()` in an external sheet is resolved against that sheet's URL, one in an imported sheet against the
  imported sheet's URL and one in a `<style>` element against the document base URL, all while the sheet is parsed
  (so `ComputedStyle::background_urls` holds absolute URLs for them); a relative one from a `style` attribute is
  resolved against the document base URL when it is loaded.
  Painting (`DisplayItem::BackgroundImage`): `background-size` `auto | cover | contain | <length-percentage>{1,2}`
  with the image's intrinsic size (1 image px = 1 CSS px) and ratio, `background-position`,
  `background-repeat` (`repeat`, `no-repeat`, `repeat-x/-y`, `space`, `round`), `background-origin`,
  `background-clip` and `border-radius` clipping, layers stacked in order over `background-colour`,
  bilinear filtering (`image-rendering` applies to `<img>` only). `repeat` and `round` are one
  repeating shader pattern (no tile cap); `space` paints tiles one by one, at most 10 000
  (`MAX_BACKGROUND_IMAGE_TILES`; a layer needing more paints only its first tile). A broken or unloaded image
  paints nothing for its layer; the other layers and the colour still paint.
  `image-set()` (and `-webkit-image-set()`): `url()` or bare-string candidates with a resolution
  (`x`/`dppx`/`dpi`/`dpcm`, default `1x`; positive and finite) and an optional `type()` (supported:
  bmp, png, jpeg, gif, webp, svg+xml; other types are skipped), at most 64 candidates and 256
  bytes per type string; URLs resolve against the sheet's base URL when the sheet has one. The
  cascade picks the smallest resolution at least the device pixel ratio (within 1e-6), else the
  largest (the first of equal resolutions), stores it in `BackgroundLayerStyle::image_density` and
  divides the intrinsic size by it; `getComputedStyle` serializes `image-set(...)` with every
  option in `dppx` (`x`) and its `type()`. The same value is accepted in `content` (a single item,
  the chosen option's density scaling the content image placement), `list-style-image`,
  `mask-image`, `border-image-source` and `mask-border-source`, including the shorthands.
  Only selected URLs enter the loader. An unsupported mask set gives a transparent layer.
  Gradients in `image-set()` and URL backgrounds on inline fragments are unsupported. `http(s)` background images load
  asynchronously with relayout on arrival (images part 2b).
  `object-fit`, `object-position`, `image-rendering` and images inserted or changed by DOM mutation
  are done for `<img>` (see Replaced elements).
- Resource loading and networking (`lode-net`): **In progress** (phase 6). M3.1 is **Implemented**:
  URL policy, origins, `data:` decoding, the `file:` loader, the `Fetcher` trait, limits and
  `MockFetcher`. M3.2 is **Implemented**: `ViewServices`, the `ResourcePolicy` trait (consulted for
  stylesheets since M3.6), the fixed worker pool, async document navigation,
  cancellation and limits. M3.3 is **Implemented** and wired into `View`: document navigation goes
  through the redirect driver (20 hops, URL policy per hop with destination `Document`; a redirect
  to `file:` or another blocked scheme fails with `LoadError::Blocked`, a loop with
  `LoadError::TooManyRedirects`), the final URL becomes the page URL and the history entry, and the
  response type is sniffed (`nosniff`, HTML and image signatures): `text/html` renders, `text/plain`
  renders as an escaped `<pre>` document, a PNG, JPEG, GIF or WebP response renders as an image
  document (centred on a dark page, fit to the window, a click toggles actual size, title `NAME (W×H)`;
  SVG and BMP are not supported), other types and every `Content-Disposition: attachment` response
  are downloads (`ViewEvent::DownloadRequested`, see below), not `LoadError::NotRenderable`. The embedder delegate is asked about the first URL and, if redirects led
  elsewhere, about the final URL after the fetch (it is `!Send`, so not per hop on the worker);
  there is no `Redirected` event yet. M3.4 is **Implemented**: `HttpFetcher` (ureq 3, rustls with
  ring and the platform verifier, gzip/deflate/br) behind the non-default feature `http-client`,
  no way to disable certificate verification; HTTP/1.1 only, no proxy; an opt-in memory HTTP cache (`CachingFetcher`, request `min-fresh` and `only-if-cached`, RFC 9111 as a private cache, see `docs/SECURITY_MODEL.md`; on with `lode-shell --allow-network`, `--no-cache` turns it off; reload revalidates; no disk cache, no `stale-while-revalidate`, no ranges); cookies are
  opt-in (`CookieJar`, RFC 6265bis, in memory, third-party cookies blocked, no public suffix list:
  see `docs/SECURITY_MODEL.md`; `lode-shell --cookies`; the document accessor respects `HttpOnly`. No cookie persistence or CHIPS);
  `lode-shell --allow-network` gives the shell view an `HttpFetcher` (compiled into the shell
  binary, unused without the flag). M3.5 is **partly Implemented**: `EngineConfig::error_pages`
  (off by default) shows a built-in minimal error page for a failed top-level navigation (failed
  URL and reason escaped as text, no subresources); reload retries the real URL. Still missing from
  M3.5 (now done, see "Embedding and shell"): scroll restore on back/forward, fragment navigation
  without a fetch, `View::load_error_page` for embedder-supplied pages, `View::document_origin`
  (opaque for `load_html`; reported only, not yet enforced). `http(s)` images are loaded
  asynchronously since images part 2 (see "Images").
- URL validation, origin model, limits: **Implemented** in `lode-net` (M3.1) and applied to
  document navigation and subresource requests (`lode_net::policy::check_request`). TLS verification: **Implemented** in
  `HttpFetcher` (platform verifier, no bypass; see [SECURITY_MODEL.md](SECURITY_MODEL.md)),
  reachable from `View` through an embedder-supplied fetcher and the shell's `--allow-network`. The `file:` gate and size limit are **Implemented**.
- Form controls, phase C part 1 (rendering only, `lode-dom::forms`, UA sheet, `box_gen`, `lode-paint::controls`):
  **Done** (partial; editing, toggling and submission are part 2). `<input>` types text, password,
  search, email, url, tel, number, checkbox, radio, submit, reset, button, hidden (`display: none`);
  every other `type` (including `date`, `image`) acts as text (`file`, `color` and `range` since part 5). `<textarea>`,
  `<button>` (lays out its children), `<select>` are inline-block boxes with UA styles (13.333px
  sans-serif, `2px inset` borders, `1px 2px` padding, a grey button face, the font not inherited).
  Intrinsic sizes: a text field is `size` characters wide (default 20, as `width: <n>ch`, a
  presentational hint below author rules; browsers use the average character width, `ch` is the
  advance of `0`), a textarea `cols` x `rows` (default 20 x 2, line-height 1.2), checkbox and radio
  13 x 13, a button or `input type=submit | reset | button` its label (`value`, else "Submit" /
  "Reset"), a select the selected option's label plus the arrow room. Content: the value (a password as
  U+2022 bullets, `number` only when it parses, line breaks removed), else the `placeholder` styled by
  `::placeholder` (default grey #757575, first-line properties and opacity apply), one line clipped
  to the content box; a textarea shows its text, wrapped; an empty
  control keeps one line (a no-break space). Checkbox and radio are replaced boxes
  (`ReplacedContent::control`) painted with a check or dot from rounded rects and discs, accent blue
  when checked, grey when disabled; a select draws a four-row arrow (`BoxExtra::Decor`). A select shows
  the last `selected` option, else the first that is not disabled. Selectors: `:checked`, `:disabled`,
  `:enabled` (including a disabled `fieldset` except its first `legend`), `:placeholder-shown`,
  `:default`, `:indeterminate` (radio groups without a checked member, `progress` without `value`),
  `:read-only`, `:read-write` (also `contenteditable`), `:required`, `:optional`, all from the
  attributes. Hit testing reports the controls like any element. Caps: see "Form controls" in
  SECURITY_MODEL.md. List boxes (`<select multiple>` or `size` above 1; HTML §4.10.7): **Implemented**
  (partial). A list box is N rows high (`size` when positive, else 4 with `multiple`, capped at
  `MAX_SELECT_ROWS` 1000), with presentational hints `line-height: 1.2`,
  `height: calc(N * 1.2em + 2px)` (the 1px border on each side, with the UA `border-box`) and
  `padding: 0 4px` (no arrow room, and no arrow). Each shown `optgroup` with a non-empty
  `label` has a non-selectable label row above its options: an anonymous block box inheriting
  the group's computed text properties (colour, font, line height, white space, decoration) in
  a group box that keeps the group's background, padding, borders and margins. Each shown
  option and group label is a block row box
  (`lode_dom::forms::list_box_rows`: rows in tree order, including `optgroup` labels and the
  options of `optgroup`s, each capped at `MAX_LABEL_CHARS`, at most `MAX_SCAN_NODES` nodes and
  `MAX_LIST_BOX_CHARS` 64 KiB of option and group labels per list box), options styled by
  their computed style (author background, colour, font, padding, borders and margins;
  `optgroup`s wrap their label and options in a box of their own), white space preserved and
  clipped to the rows. The label rows are in the group box and in the list box's scroll
  extent. A selected option's row is painted with the selection highlight
  (`LIST_BOX_HIGHLIGHT`, `#3390FF` at alpha 0.4) behind the row. A disabled option (also
  through its `optgroup`) and a disabled group's label are greyed by the UA sheet
  (`option:disabled` and `optgroup:disabled`, which author rules override), and a hovered row
  gets a hover highlight (`LIST_BOX_HOVER`) without changing the selection; author `:hover`
  rules on the option apply. Options and `optgroup`s inside a list box get a lowest-priority
  `display: block` hint (so options show, and an author `display: none` on either hides the
  option or the group's label and options). A list box has no implicit first selection (only
  `multiple` keeps several selected options); a click on a row selects it (a plain click
  replaces the selection, Ctrl/Cmd + click toggles a row in a `multiple` list box, Shift +
  click selects the range from the anchor), a click on a group label row changes no selection,
  and ArrowUp/ArrowDown move the selection (skipping disabled options and group label rows;
  Shift extends a `multiple` selection from the anchor). Not done: the
  drop-down pop-up, `<label>`, `<fieldset>` / `<legend>`
  borders beyond the generic block UA style, `<datalist>`, the `form` attribute,
  `:valid` / `:invalid` / `:in-range`, `:user-valid`. `field-sizing: fixed | content` (CSS UI 4, not
  inherited) is parsed, computed and serialized: with `content` on `input`, `textarea` or
  `select` the `width` / `height` hints from `size` / `cols` / `rows` give way (not an author
  `width` / `height`), so the control sizes to its value or placeholder within `min-*` / `max-*`
  (a `textarea`'s auto height to its lines); a drop-down `select` is always sized to its
  selected option, and a list box to its widest option (its rows), and an empty field without a
  placeholder reserves 1 CSS px for the caret and keeps its line height. `accent-color` and `caret-color`
  (inherited; `auto` or a colour, `currentcolor` against the element's own `color`) and
  `appearance: none | auto | <compat-auto>` (the 14 legacy keywords kept as written, all like
  `auto`; `base` and `base-select` invalid) are parsed and computed: `accent-color` colours the
  checked checkbox and radio accent marks, the `range` fill and thumb and the `progress` fill
  (disabled controls stay grey, `meter` keeps its colours), and `caret-color` colours the caret
  (`auto` uses the text colour); the UA sheet sets
  `appearance: auto` on `input`, `textarea`, `select`, `button`, `progress` and `meter`, and an
  author `appearance: none` removes the marks of checkboxes, radio buttons, `range`, `progress`
  and `meter` and the `select` arrow so only the author's background, border and content show
  (the colour input's swatch is its value and stays).
- Form controls, phase C part 5 (`progress`, `meter`, `range`, `color`, `file`, `<dialog open>`;
  `lode-dom::forms`, UA sheet, `box_gen`, `lode-paint::controls`, `crates/lodestone/src/forms.rs`):
  **Done** (partial). `<progress>` and `<meter>` are inline-block replaced boxes, 10em x 1em, a pill
  track with a rounded fill: progress is blue (#1A73E8), determinate when `value` parses (clamped to
  0..`max`, `max` default 1 and above 0), else indeterminate, drawn as a static partial bar (the middle
  40%, no animation; `:indeterminate` matches it). Meter follows HTML §4.10.14 (`min` 0, `max` 1, `low`,
  `high`, `optimum` clamped) and colours the fill green (optimum region), yellow (suboptimal) or red
  (even less good). `input type=range` is a 129 x 16 slider (4 px track, accent part up to a round
  16 px thumb) whose value is sanitized (`min` 0, `max` 100, `step` 1 or `any`, default the midpoint,
  snapped to the step from `min`, ties up, `max < min` gives `min`) and kept in `FormState`; a primary
  press or drag sets it from x, ArrowRight / Up and ArrowLeft / Down move one step (1% for `any`),
  PageUp / PageDown 10% of the range in whole steps (at least one), Home / End go to `min` / `max`,
  Enter submits; each change queues `FormControlChanged`; disabled ignores all. `input type=color` shows
  a 50 x 27 button-like box with a swatch of its value (`#rrggbb` lower-cased, default `#000000`);
  clicking does nothing (no picker) and the value is submitted. `input type=file` shows a
  disabled-looking "Choose file  No file chosen" button, never takes focus and is never submitted (no
  file picker). `View::form_value` returns the range number and the colour string; `set_form_value`
  sets a range. `<dialog>`: UA styles of the HTML rendering section, `dialog:not([open])` is
  `display: none`, an open one is absolutely positioned, centred horizontally (`inset-inline: 0`,
  `margin: auto`, `width: fit-content`), white with a black border and 1em padding. Not done:
  `showModal`, the top layer and `::backdrop` (no script), `form method=dialog` (still refused),
  date / time pickers (`date`, `time`, `datetime-local`, `month`, `week` stay text fields), `datalist`,
  tick marks and animation of the indeterminate bar. Range controls follow writing mode and
  direction for painting, pointer input and keyboard steps in documents and frames.
- Form controls, phase C part 2 (editing and toggling, `lode-dom::forms::FormState`,
  `crates/lodestone/src/forms.rs`): **Done** (partial). User state lives in a map inside the
  `Document` that the forms readers prefer over the attributes (value, checkedness, selected
  option); the attributes stay as parsed, so `:default` is right and a navigation starts clean. A
  write is logged as the attribute it shadows, so restyle and relayout use the existing dirty
  tracking. Enabled controls are focusable (click, Tab). Click (press and release on the same
  control) or Space toggles a checkbox and checks a radio (same non-empty `name` and form owner
  unchecked); disabled controls ignore input. `InputEvent::Text` and `Key::Backspace`, `Delete`,
  arrows, `Home`, `End`, `Space`, `Enter` (textarea) edit a focused text field or textarea:
  Backspace, Delete and the arrows work on extended grapheme clusters; `maxlength` counts chars;
  `readonly` blocks edits; `number` fields take only `0-9+-.eE`; ArrowUp / Down in a select pick
  the previous / next enabled option. The edit keys do not scroll. A 1 px caret in the text
  colour is appended to the display list. API: `View::form_value`, `set_form_value`,
  `is_checked`, `set_checked`, `ViewEvent::FormControlChanged`. Not done: IME, spellcheck, `input` /
  `change` events, caret blink, a pop-up for select, multiple selection (caret placement, selection and
  scrolling of fields: part 4, below).
- Form controls, phase C part 4 (caret from the pointer, selection in fields and field scrolling,
  `crates/lodestone/src/forms.rs`, `FormState` anchor in `lode_dom::forms`): **Done** (partial). A primary
  press in a focused text field or textarea puts the caret at the nearest grapheme cluster boundary of the
  laid-out text (the line under the pointer in a textarea). The field has a selection anchor (the caret is
  the focus): Shift + ArrowLeft / Right / Home / End (and Up / Down in a textarea) extend it, a drag selects,
  a Shift + click in a field that already has focus extends it from the anchor to the pressed boundary (a
  press that moves focus places the caret only), a double click selects a word, a triple click a textarea
  line or the whole field, Ctrl or Meta + A selects the field's text, typing, Backspace and Delete replace
  or remove it. It is painted with the document
  highlight (`::selection` applies) without a caret and is exclusive with the document selection
  (`View::selected_text` / `has_selection` report the focused field's). Ctrl or Meta + C queues
  `CopyRequested` with the selection (nothing for `password`), + X also deletes, + V is taken and does
  nothing: the embedder pastes by sending `InputEvent::Text` (no clipboard API). A field is a scroll
  container (UA `overflow: hidden`): its offset in the page's scroll offsets follows the caret (horizontal
  for a field, vertical for a textarea), clamped, so the caret is always painted inside the content box.
  Ctrl or Meta + Z undoes the last value-changing edit of the focused editable field or textarea,
  and Ctrl or Meta + Y or Shift + Z redoes it, restoring the value, caret and selection, in page
  and frame documents; each edit is one step (no grouping of typed runs), at most
  `MAX_UNDO_STEPS` (64) steps are kept for each of at most `MAX_UNDO_CONTROLS` (32) controls per
  document (a new control drops the others) within `MAX_UNDO_BYTES` (16 MiB), a new edit clears the redo steps, and a script or
  embedder value write or a form reset clears the history. ArrowUp / ArrowDown in a textarea
  move along its laid-out visual lines (soft wraps, empty lines and preserved newlines), keeping
  the preferred column across consecutive moves (and with Shift), in page and frame documents;
  the layout is brought current first, so a move after an edit or from a script sees the new
  lines. A primary drag works in page and frame documents, and a pointer outside the field's
  content box clamps the caret to the nearest visible grapheme boundary and auto-scrolls the
  field's scroll container toward the pointer by at most 16 CSS px per frame with no catch-up
  (stopping on release, pointer leave, hiding, focus loss or the scroll end). Not done: IME,
  spellcheck, drag and drop of text, bidi-aware caret movement and selection
  in fields (logical order), caret blink.
- Form controls, phase C part 3 (submission, reset and `<label>`, `crates/lodestone/src/submit.rs`,
  `lode_dom::forms::entry_list`, `lode_net::form`): **Done** (partial). A submit button (click, Enter
  or Space when focused; `<button>` without `type`, `type=submit`, `<input type=submit>`) or Enter in
  a field (implicit submission: the default button, else at most one text field) submits the
  form; disabled buttons do nothing. The entry list follows "constructing the entry list" (tree order,
  form owner by the `form` attribute or the nearest ancestor `<form>`, current state, checked
  checkboxes and radios with default value `on`, every selected option of a list box (one without
  `multiple`, none for a single-selection list box without a selection), only the submitter among the
  buttons, disabled controls and those in a disabled fieldset skipped, CRLF newlines, `_charset_`;
  a named text field or textarea with a non-empty `dirname` adds a following entry named by
  `dirname` with `ltr` or `rtl` from the control's computed `direction`).
  `formaction` / `formmethod` / `formenctype` override the form. `GET` replaces the query of the
  action (default: the document URL) and keeps its fragment; `POST` sends
  `application/x-www-form-urlencoded` (or `text/plain`, or `multipart/form-data` with file parts
  from the script realm's picker selection and the script Fetch encoder's caps) with
  `Content-Type` and `Origin`.
  `lode_net::Request` has `Method::Post`, `body` and `content_type`; `HttpFetcher` and `MockFetcher`
  implement POST; the redirect driver turns a POST into a GET after 301, 302 and 303 (body dropped)
  and keeps it after 307 and 308. Only `http(s)` is POSTed to; `javascript:`, `mailto:`, `data:` and
  other schemes and `method=dialog` are refused with
  `ViewEvent::FormSubmissionBlocked` (the page stays); `target` is ignored. The body is capped at 1 MiB
  (a larger form is refused). The history entry never keeps the body, so reload and back / forward
  re-request the final URL with GET and never re-submit. `<input type=reset>` / `<button type=reset>`
  clear the user state of the form's controls. A click on a `<label>` (`for` or the first labelable
  descendant) toggles a checkbox or radio, focuses a field or clicks a button. Not done:
  `type=image`, target browsing contexts, a "confirm resubmission" prompt, the parser's
  form-element pointer (nearest ancestor `<form>` is the owner), radio groups across the `form`
  attribute.
- JavaScript (`lode-js`, Boa evaluation, DOM bindings): **Partial** (phase 7, D16). The D11 evaluation gate
  is **done: pass with caveats** (2026-12-06, `docs/design/JS_GATE.md`): `crates/lode-js` wraps
  `boa_engine` 0.22.0 with source, nesting, loop, recursion, stack and wall-clock limits and a
  benchmark example. **Wired into `lodestone` (D16), opt-in:** with `EngineConfig::scripting`
  (default off; `lode-shell --enable-javascript` in window and PNG modes) the page is parsed with the scripting
  flag and **inline classic `<script>` elements run while the parser reaches them** (through
  `lode_html::parse_document_with_script_hook`, called after each parser-inserted HTML `script`
  end tag: a script sees the tree up to itself and may change it). The page keeps its `Document`
  by value; the context sees a leased `Rc<RefCell<Document>>` that is empty between runs. `type`
  and `language` pick classic scripts. HTTP(S) pages with a fetcher can run `src` scripts
  in blocking, async or deferred order. Script insertion, `document.currentScript` and
  element `load`/`error` events are supported. `nomodule` scripts run. Modules, XHTML,
  SVG, template contents and iframe documents stay inert. The host checks CSP (including
  nonces, hashes and `'unsafe-eval'`), SRI and `crossorigin`. See `SECURITY_MODEL.md`.
  `console.log` / `info` / `warn` / `error` / `debug` give `ViewEvent::Console` (`String()`
  conversion, no format specifiers, 4 KiB per message, 1000 per page), an uncaught error or syntax
  error gives `ViewEvent::ScriptError` and the next script runs; a script that hits the loop
  limit, the deadline or a microtask cap ends scripting for the page, which still renders. Per
  page: 1000 scripts, 4 MiB of source, 5 s of script time. The embedder must run the view on a
  thread with a 64 MiB or larger stack. **Not a security boundary**: in-process Boa can still
  abort the process (see SECURITY_MODEL). **Timers and the frame loop (implemented):**
  `setTimeout` / `setInterval` fire from `View::pump` on a clock that starts at the first pump of
  the page; a pump runs due tasks (about 16 ms or 100 tasks per pump, the rest waits and
  `next_wakeup` says so), then one `requestAnimationFrame` frame (60 a second at most, only while
  callbacks are queued), then the rendering update, so a timer's change is painted by the same
  pump. `queueMicrotask`, `performance.now()` (100 microsecond resolution) and
  `performance.timeOrigin`, `window.setTimeout === setTimeout`, and unhandled promise rejections
  as `ScriptError` "Uncaught (in promise) ..." are in; a runaway timer or frame callback ends
  scripting for the page; navigation drops the timers; `View::stop` does not stop them. Limits:
  string timer handlers throw, no `rejectionhandled` / `unhandledrejection` events, no
  throttling of timers in background pages, a microtask callback's long native work is only
  bounded by the loop limit.
  Remaining work includes modules and the DOM APIs beyond the core bindings below. Caveats that phase 7 must solve: no interrupt for long native calls, no heap cap
  (allocation failure aborts), a recursive parser that needs a nesting guard and a large
  script-thread stack.
  Phase 7 groundwork in `lode-js`, used by `lodestone` behind the scripting flag (see "Phase 7 groundwork" in
  `docs/design/JS_GATE.md`): `EventLoop` (task queue, bounded microtask queue drained after every
  task and script, `setTimeout` / `setInterval` / `clearTimeout` / `clearInterval` with the 4 ms
  clamp after 5 nesting levels, on a caller-supplied clock, every task under the gate's limits and
  deadline) and a DOM wrapper layer over `Rc<RefCell<lode_dom::Document>>` (identity map of weak
  pointers, a pin per wrapper released through the Boa finalizer plus an explicit sweep, stale
  wrappers throw) with the **core DOM bindings** (D17, `docs/design/JS_BINDINGS.md`; partial):
  `Node`, `CharacterData`, `Element`, `HTMLElement`, `Text`, `Comment`, `Document`, `DocumentType`,
  `HTMLCollection`, `HTMLAllCollection`, `NodeList` and `DOMException` as globals with prototype
  chains and `instanceof`
  (their constructors throw), `window` / `self` / `globalThis` as one object, `document`; `nodeType`,
  `nodeName`, `parentNode`, `firstChild`, `nextSibling`, `textContent` (get and set),
  `getAttribute`, `setAttribute`, `removeAttribute`, `getElementById`, `getElementsByTagName` /
  `getElementsByClassName` (live collections), `querySelector` / `querySelectorAll` on `Document`
  and `Element` through the cascade's own selector matcher (`lode_css::SelectorList`; a bad selector is
  a `SyntaxError` `DOMException`; a selector with a pseudo-element selects nothing; `:has`, `:is`,
  structural and form-state pseudo-classes work, interaction states come from the document),
  `createElement` / `createTextNode` / `createComment`, `appendChild`, `insertBefore`,
  `removeChild`, `replaceChild`, `remove` with the DOM Standard's validity checks, all through the
  mutation log; caps on live nodes (1 000 000), text (16 MiB), tree depth (512) and selector length
  (64 KiB). CharacterData keeps unpaired UTF-16 surrogates exactly for script in a per-node side
  table while layout keeps its UTF-8 U+FFFD view; edits, splits, joins, `textContent`, `normalize`,
  clone/adopt, serialization and MutationObserver oldValue preserve them.
  `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `insertAdjacentElement`,
  `insertAdjacentText`, `ownerDocument`, `document.body` and `document.head` work.
  `DOMParser.parseFromString` supports inert HTML documents only. The HTML input cap is
  16 KiB per call. Inputs and textareas expose live and default values. Inputs also expose
  live and default checkedness. Live form controls, option and label lists, text selection,
  reset, focus and user edit events share the editor state. The View delivers bounded resize
  and intersection notifications after layout. Element and viewport scrolling work on both axes.
  Both M4 task-list pages pass. The second page clones a template, delegates clicks and
  switches filters using `history`, `popstate` and `hashchange`. Script navigation includes
  form submission under CSP `form-action`. Web Storage is partitioned by origin, with
  optional local persistence. `document.cookie` uses the opt-in jar. See
  [JS_GATE.md](design/JS_GATE.md) for the remaining limitations.
- Ferrite integration: **Planned** (phase 8, explicit approval required)

## Next steps

The plan from here to a working engine is [LONG_TERM_PLAN.md](LONG_TERM_PLAN.md), with the
measured pace and the timeline in its last section. The decisions behind it (networking
dependencies, JavaScript engine, process model, GPU, Ferrite integration) are D10 to D14 in
[DECISIONS.md](DECISIONS.md).

Done since milestone M1 (2026-12-08): steps 2, 4, 5 and 6 of the invalidation design and part of
step 7, resize timings and the shaping cache, the html5lib conformance floor (1877 pass), the WPT
CSS reftest subset (871 of 1000 pass), the fuzzers, phase 6 (loading, input and security
boundaries, M3.0 to M3.12), and phase 7 up to the M4 application tests and the web platform parts
17 to 27 of the backlog.

Next, in order (the milestone each item serves in brackets):

1. Extend WebDriver coverage to more WPT directories and track full-suite results (W1).
   Investigate the Boa failures recorded in the Test262 baseline.
2. Step 7 of [design/INVALIDATION_AND_NODE_IDS.md](design/INVALIDATION_AND_NODE_IDS.md):
   moved mixed runs and nested decorated blocks now reuse normal-flow layout.
   Extend coverage to more formatting contexts where measurements justify it.
3. Review and extend the [isolated Linux renderer](design/RENDERER_ISOLATION.md)
   (phase F, D12). Nested cross-origin slots, affine transforms, Tab traversal,
   bounded messaging and GPU bitmap presentation are opt-in. The broker follows
   focus revocation and primary mouse capture. GET navigations within the remote
   origin are bounded by the [isolation rules](design/RENDERER_ISOLATION.md). The wgpu compositor
   with off-thread scrolling (phase E, D13) is in place for M5: tiles composited on the GPU,
   presented in the shell's window and scrolled on a compositor thread, which scrolls every
   corpus page with somewhere to scroll while the main thread is held (the M5 exit check, see
   [design/GPU_COMPOSITOR.md](design/GPU_COMPOSITOR.md); on an integrated Intel GPU every
   frame arrives within 1/60 s at 1280 × 800 and at 390 × 844 @3, so the check is met there). CSS animations and compositor sampling are in place.
4. [M5 verification](M5_VERIFICATION.md) covers bounded inline SVG and the
   [100 archived pages](../tests/sites/). All 100 tasks passed in isolation and
   98 initial views passed visual review at default zoom, 100 with reading reflow. Keep testing more diverse scripts,
   external services and accessibility with users.
5. The remaining phase 6 gaps: clipboard and download handling in the shell.
6. Ferrite integration (phase 8, D14) as an opt-in engine, once approved (M6).

### Web platform part 29

- Block containers apply `justify-items` to normal-flow block children whose `justify-self` is
  `auto`, and `justify-self`'s `left`, `right`, `self-start` and `self-end` resolve against the
  containing block's and the item's directions (CSS Box Alignment 3 §6.1). A non-`stretch`
  effective alignment makes an `auto` inline size shrink to fit; auto margins take precedence and
  overflow follows `safe` / `unsafe`; floats and out-of-flow boxes stay unaligned. This also
  applies in vertical containers and to orthogonal or other-vertical-mode children, which are laid
  out in their own axes and aligned in the container's inline axis; mixed vertical modes and
  vertical inline-blocks in horizontal parents are supported, with the nesting cap transposing a
  deeper mixed child in the enclosing axes.

### Web platform part 28

- Scripts have the SVG DOM: `node.transform.baseVal.consolidate()`, `svg.createSVGPoint()` with
  `getScreenCTM().inverse()`, `a.href.baseVal`, `viewBox.baseVal`, `points` and the other lists
  and animated values reflect the attributes, on the interfaces of SVG 2 (SMIL `<animate>`/`<set>`
  value sampling with `calcMode` linear/discrete/spline/paced, `keyTimes`, `keySplines` and
  `additive="sum"` feeds `animVal`, computed styles and geometry attributes through the cascade,
  inline `<svg>` painting and `getBBox`/`getTotalLength`; the clock is set only by
  `setCurrentTime()` and never advances on its own, and a clock or pause change restyles and
  redraws inline `<svg>`; text metrics per character and hit tests against fills and strokes are
  not done; see `features.toml`).
- `iframe.sandbox`, `link.sizes`, `blocking`, `form.relList` and `element.part` are token lists,
  and `IDBVersionChangeEvent` has `oldVersion` and `newVersion` on its prototype.

- Form controls have the size, baseline and look of Chromium's. A field is as wide as its `size` in
  average characters and one of the widest, a `textarea` keeps room for a scroll bar, a drop-down
  is as wide as its widest option (also when a script changes one), and a row of a list box is
  1.2em and 1px. Their computed padding is what the style sheet says; the room in a drop-down
  around its label is in a box of its own.
- The thin rounded line and the face of a button, field or drop-down (`lode-paint/src/controls.rs`)
  are painted while the page sets neither border nor background. The computed values are those of
  the user agent style sheet, so a page that sets one of the two gets the plain other one. The
  arrow of a drop-down has the color of its text, at the left in a right-to-left one. Bars,
  sliders, checks and dots are drawn as in Chromium, in both color schemes.
- `inset`, `outset`, `groove` and `ridge` borders have two tones (`lode-paint/src/shade.rs`).
- `<legend>` is in the top border of its `<fieldset>`, which has a gap behind it, and as wide as its
  content. The rest of the fieldset is a box of its own, which `display: flex` and `grid` apply to.
  A legend stays below a border thicker than its font size, where browsers center it on the border.
- `<input type=image>` shows its image, or its `alt` text, and submits its form with `name.x` and
  `name.y`, which are 0. It was a text field before.
- `<input type=file>` has a button styled by `::file-selector-button` (CSS Pseudo-Elements 4 §3.5)
  and a text after it: author rules cascade font, colour, background, border, padding,
  border-radius and the other supported properties from the input's `::file-selector-button`
  style, `:hover` / `:active` / `:focus` / `:focus-visible` / `:focus-within` after it match the
  input's state, `display: none` hides the button, the UA sheet keeps the default look and
  disabled colours, and `getComputedStyle` reads it. Other `display` values keep it an atomic
  inline box. Date and time fields are still text fields for the value as it is submitted.
- An inline element without a box of its own shows `url()` images, `border-radius`, `box-shadow`,
  `background-clip: text`, `mask-image`, `clip-path` and `border-image` (`InlineLook`): cut over
  several lines it is one box in parts, or a whole one on each with `box-decoration-break: clone`.
  Its text is not masked or clipped. `::first-letter` boxes paint `border-image` as well.
- An image, a video, a frame or another replaced element with a percentage `width` or `max-width`
  adds nothing to the min-content width of its container (CSS Box Sizing 3 §5.2.2), so a flex item
  with a wide banner can shrink. As a flex item itself it keeps its size as its automatic minimum.
- `element.style` works under a Content Security Policy without `'unsafe-inline'`, which blocks
  `style` attributes only. Scripted menus and hidden texts of such sites were shown before.

### Web platform part 27

- The user agent style sheet has what HTML §15 asks for: `sub` and `sup`, `mark`, `address`,
  `figure`, `menu` and `dir`, `nobr`, `marquee`, `search`, `listing`, `xmp`, `plaintext`,
  `fieldset` and `legend`, and a hidden `datalist` and `audio` without controls.
- `font-family: monospace` on its own makes text without a font size of its own 13px where other
  families give 16px, as in browsers, also through percentages, `em` and keywords.
- An absolutely placed box inside a static inline-block belongs to the nearest positioned ancestor
  outside it. An inline-block was a containing block before.
- Between two offsets `justify-self` and `align-self` place an out-of-flow box
  (CSS Position 3 §4.1), a table there is as wide as its content, and what does not fit is
  cut at the end side of the direction.
- `justify-self` on a block in normal flow makes it as wide as its content and places it in the room
  its margins leave (CSS Box Alignment 3 §6.1), as in Chromium. `justify-items` on its container
  and the direction-aware `left`, `right`, `self-start` and `self-end` sides followed in part 29.
- `safe` and `unsafe` in every alignment property and shorthand, in flex, grid and block
  containers. `safe end` and `safe center` start at the start when the content does not fit.
- Bullets have the size and place of Chromium's: a disc or square of about a third of the ascent,
  7px before the text.
- The leading above a line of text is whole pixels, so text sits on the pixels browsers put it on.
- Computed values: lengths and percentages in six significant digits, and `font-family` as a list
  with the quotes it needs.
- A page loaded in one go (`--png`) fetches its style sheets before the time limit of the script
  that waits for them starts.

### Web platform part 26

- Icons from a file of their own: `<use href="icons.svg#menu">` in an inline `<svg>` shows the
  element with that id, or the whole file. As in browsers the file has to be of the document's own
  origin, also after redirects, and is loaded under the policies for images; its own sheets apply to
  it and those of the document do not. A URL of the document itself is the same as `#id`.
- `<image>` in an inline `<svg>` shows what an `<img>` can; in an SVG file, the pictures in it.
- An inline script that script inserts runs inside the insertion, as in browsers.
- Percentage heights work beside loose text (Bootstrap's progress bars) and in the cells of a
  table or a cell with a height (`td { height: 1px }`). A page can load 1024 modules.
- `insertRule()` in a `<style>` element leaves the element's text alone and costs the same with
  thousands of rules in the sheet, for the CSS-in-JS libraries (Emotion, styled-components).
- `translate`, `rotate` and `scale` (`lode-css/src/individual.rs`), in 2D and 3D: they come before
  the functions of `transform`, animate and transition each on its own, and any value but `none`
  makes a stacking context and places fixed boxes. An animation of them runs on the main thread.
- `offsetLeft` and `offsetTop` against a static `<body>` are those from the document's corner.
- A page may measure as often as it wants while it parses, up to 4 000 000 nodes in all, where 64
  measurements after changes were the limit.
- Computed `calc()` values have the percentage first, as in browsers.
- `display: -webkit-box` and `-webkit-inline-box` are flex containers with `-webkit-box-align`,
  `-webkit-box-pack`, `-webkit-box-orient`, `-webkit-box-direction` and, on their items,
  `-webkit-box-flex`. One that clamps its lines is a block container as before.
  `-webkit-box-ordinal-group` is not supported, and an inline child is an item of its own.
- Web fonts (`lode-text/src/stack.rs`): a variable face gets `font-weight`, `font-stretch` and
  `font-style` on its `wght`, `wdth` and `slnt` axes, clamped to the ranges of its `@font-face`
  rule or, without the descriptor, to those of the font; the rule's `font-variation-settings`
  descriptor overrides those values and `font-optical-sizing` and the element's
  `font-variation-settings` override the descriptor. A face below 600 is emboldened for a bold
  request, and one that is italic already is not leaned once more. `font-stretch` takes part in
  the matching. `format("woff2-variations")`, `font-feature-settings` and
  `font-variation-settings` in the rule work.
- Each character takes the first face of the whole `font-family` list that has it, while the line
  height comes from the first face whose `unicode-range` has the space. Text outside the first
  family fell back to the bundled sans-serif before, and a space on its own was as wide as in the
  subset declared last.
- Math functions nest and add in every length and percentage (`max(160px, min(50%, 420px))`,
  `min(1%, 2px) + min(3%, 4px)`), at most 128 parts in one value, also in `flex`, grid tracks,
  background sizes and positions. Computed values print them as browsers do.
- `clip: rect()` on absolutely positioned boxes, in painting and hit testing. It does not cut fixed
  boxes inside.
- An empty `::before` or `::after` of a flex or grid container is an item with its own size, as
  icons are made. The computed `display` of an item is the blockified one.
- An item with a percentage height is placed again when its container gets its final height.
  An `<svg>` or image with one gets its width from its ratio. Not done in grids.
- White space between flex or grid items is no item under any `white-space`, and an element with
  `display: contents` draws no text decoration.

### Web platform part 25

- SVG files used as images are sharp at every size: `<img>`, backgrounds, masks, border images and
  generated content draw the file for the device pixels it covers. A file without a width and
  height is sized by its box (CSS Images 3 §4.3), and one with a DOCTYPE is read.
- `width` and `height` of an `<img>` are the size it is shown at.
- The `-webkit-` names of properties are other spellings of the standard ones
  (`lode-css/src/alias.rs`), also for scripts, and so are the prefixed gradients and keywords.
- `stretch` (and `-webkit-fill-available`) works on widths.
- Computed styles answer to logical names (`marginInlineStart`), and can be iterated.
- Form controls have the sizes of browsers: `size`, `cols` and `rows` are the natural size of the
  content, so `width: auto` keeps it, flex and grid containers stretch it, and a block-level
  button is as wide as its content. A button's content is in the middle of its height.
- An out-of-flow `::before` or `::after` is placed by the positioned inline element around it.

### Web platform part 24

- Inline `<svg>` is painted with the computed styles of its elements: 16 SVG properties (`fill`,
  `stroke`, `stroke-width`, `stop-color` and so on) are real ones in the cascade, with their
  presentation attributes below every author rule (`lode-css/src/svg.rs`). So has its geometry
  (`cx`, `cy`, `r`, `rx`, `ry`, `x`, `y`; `d` only from rules). It is drawn after layout,
  at the size of its box and the pixels of the screen, and takes gradients, symbols and masks from
  the rest of the document. Without a size of its own it is as wide as a block (CSS 2.2 §10.3.2).
  Not done: `<foreignObject>`, drawing outside the box, a gradient in a `display: none`
  `<svg>`.
- An absolutely placed or fixed box is painted in the stacking context of its ancestor in
  the document, not that of its containing block (`lode-paint/src/adopt.rs`), and `clip-path`
  clips it too.
- `align-content` works in block containers (CSS Box Alignment 3 §5.1.1), without the `safe` and
  `unsafe` keywords. Buttons, text fields and drop-down lists centre their content with it.
- Automatic table columns share the width as in CSS Tables 3 §3.9.3: the minimum, percentage,
  fixed and maximum guesses, then what is left by kind of column.
- `:dir()` reads the nearest `dir`, `dir=auto` from the text and the direction of fields.
- `scrollIntoView()` and Tab leave the page still for what is in a fixed box.

### Web platform part 23

- Pointer and mouse boundary transitions track the hit target after moves and layout.
  Validation, invalid events and validation selectors use the same DOM state as submission.
  Form-associated elements can contribute values and custom validity through ElementInternals.
- The [script gate](design/JS_GATE.md) describes editing, in-page drag and drop,
  clipboard, fullscreen, timing and messaging. Permission decisions belong to the host.
- [SVG images](../crates/lode-svg/README.md) render in image elements, CSS backgrounds,
  markers, generated content and canvas. Inline SVG and standalone SVG navigation are separate.
