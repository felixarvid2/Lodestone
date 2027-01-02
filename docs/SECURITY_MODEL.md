# Security model

## Status

Last updated: 2026-12-27

- Current state: **not safe for general web browsing**.
- The default engine runs in the host process. The Linux shell has an opt-in
  [isolated renderer](design/RENDERER_ISOLATION.md) with separate HTTP service, an origin
  lock, mandatory seccomp and optional Landlock. Cross-origin network subframes are blocked
  by default. With `--remote-frames --allow-network`, a compromised unsandboxed renderer
  can request frames at permitted origins. Each has a separate renderer and network services, and
  cookies only when it is of the page's site (D25). One that goes on to another origin gets new ones there,
  if the CSP of its owner lets a redirect lead to that origin (D27). Such a frame sends the
  tab elsewhere only from the page's own origin or after a press or key that the parent sent into it, and
  from a sandbox by its flags (D28).
  The broker limits the tree to eight slots and 48 starts, supplies the outer origin
  chain and refuses delegation through sandboxed slots. Messages between a frame and its parent are
  at most 1 MiB each, 256 and 4 MiB per exchange. The receiving renderer checks the graph of each
  one before a script sees it ([messages](design/RENDERER_ISOLATION.md#direct-cross-origin-frames)).
  The services, broker and optional GPU presentation stack are trusted. A compromised
  renderer retains access to its network origin with that origin's cookies, except that it cannot
  read the HttpOnly ones ([requests and cookies](design/RENDERER_ISOLATION.md#requests-and-cookies)).
  It can also read what public servers of other origins give to a GET without cookies, and send
  them requests of other kinds that they have allowed (CORS preflight, made by the service). Loopback and
  private addresses are out of reach of a public page, of its frames and of its own host's name when
  that changes address
  ([other origins](design/RENDERER_ISOLATION.md#subresources-and-redirects-of-other-origins)). Treat messages and geometry as untrusted.
  The network services run no programs, open no local sockets and, with Landlock, read no files of
  the user. The [review of the sandbox](M6_SECURITY_REVIEW.md) lists its findings and
  what came of them.
- No network access (opt-in), no JavaScript by default: **Implemented** (by design today). Scripting is an
  opt-in engine flag (`EngineConfig::scripting`, off) and is **not a security boundary**, see
  "Scripting in `lodestone`" below
- `file:` access gating (off by default, delegate consulted before any read, regular files only,
  size limit): **Implemented**
- Controls listed under "Controls" below: status per item, see that section
- Security review checklist: **Planned**; the network and input surface had its review in M3.12 (section "M3.12 review")
- Fuzzing: **Implemented** (stable driver and cargo-fuzz targets; see ENGINE_TESTING)

## Conformance tools

The [M4 test services](../tests/conformance/README.md) execute code from pinned
upstream checkouts. Run them in a disposable environment without credentials.
The Test262 worker has no fetcher. The WebDriver listener binds to loopback and
executes commands from local clients. Its transport only contacts the configured
local HTTP fixture port, including for redirects and page subresources. The WPT
server itself can execute upstream Python handlers. The command limits, process
budgets and origin checks do not isolate the host from untrusted test code.
The shell and embedding library never start these services.

## Scope today

The engine currently loads only local files and strings that the embedder passes in. It does not
fetch resources, run scripts, or load plugins. Its inputs are HTML and CSS (from strings or from
`file:` URLs when enabled), and font files bundled with the repository.

Because the content is trusted in the current scope, the main risks are crashes, unbounded
resource use and memory-safety bugs in parsers.

## Threat model (current)

| Asset / risk | Source | Status of mitigation |
|---|---|---|
| Crash or hang on malformed HTML or CSS | Input from the embedder | Parsers are bounded for HTML and CSS parsing (see Controls); fuzzing **Implemented** |
| Memory corruption | Parser or renderer code | No `unsafe` code: **Implemented** (`unsafe_code = "forbid"`) |
| Stack overflow on deep nesting | Deep HTML or CSS | Depth caps and iterative traversal; the recursive layout is tested on a 1.5 MiB stack in debug builds (see the layout stack budget below): **Implemented** |
| Unbounded layout or style cost | Adversarial HTML or CSS | Budgets and fixes (see Controls): **Implemented** |
| Reading unexpected files | `file:` URLs | Gated: **Implemented** (see Controls) |
| Dependency supply chain | Crates | cargo-deny bans, licences and sources: **Implemented** (CI) |

## Out of scope today

Not handled, because the features do not exist yet:

- Hostile web content, untrusted origins, cross-site attacks
- Network protocols and TLS
- Cookies, storage, private browsing
- Script execution and its isolation (script exists only behind an opt-in flag, in process, see "Scripting in `lodestone`")
- Filesystem access beyond `file:` URLs that the configuration and the delegate allow
- Process isolation and sandboxing

## Controls

In place or being built:

- No `unsafe` code in the workspace (`unsafe_code = "forbid"`). **Implemented**
- Parsers do not panic on malformed input (random and malformed input tests). **Implemented** for
  the tested inputs. Fuzzing (`lode-fuzz` and cargo-fuzz targets) **Implemented**.
- Encoding sniffing (`lode_html::encoding`): the `<meta>` prescan reads at most 1024 bytes in one
  forward pass (no backtracking beyond the bounded `charset` search in one attribute value), the
  decoders (single-byte and multi-byte, whose "prepend" steps re-read at most two bytes per error) are linear and the output is at most 3 bytes per input byte (no new caps); a file is still capped by
  `max_document_bytes` before decoding.
- Keyboard focus (`keyboard.rs`): one Tab press considers at most 10 000 focusable elements
  (`MAX_FOCUSABLE`, later ones are ignored) and walks the layout tree once; ancestor walks are bounded by
  the 512 open-element depth.
- SVG DOM (`lode-js/src/dom/svg.js`): a list read from an attribute or changed by a script holds at
  most 65536 items (`MAX_ITEMS`; more is a `RangeError`), and `getCTM` / `getScreenCTM` climb at
  most 512 ancestors (`MAX_DEPTH`).
- SMIL value animation (`lode-css/src/smil.rs`): one element lookup evaluates at most 64
  animation elements (`MAX_ANIMATIONS`), each with at most 1024 values (`MAX_VALUES`) of at most
  4096 bytes (`MAX_VALUE_BYTES`), and child and `href` scans visit at most 16384 nodes
  (`MAX_SCAN_NODES`). The document scan for `href` animations builds a `SmilHrefIndex` (id to
  animation elements, at most 64 per id); the cascade and `lode-svg` snapshots build it once per
  pass and look every element up in it, so a pass costs one scan plus the elements, not the
  elements times the document (`animVal` builds one per call). A document without SVG
  `<animate>` or `<set>` elements skips the scan. Clock values are clamped to 0..=1e9 seconds;
  numbers, lengths, colours, `keyTimes` and `keySplines` lists are parsed strictly and linearly
  in the attribute length with the value cap, `keySplines` cubic Bézier inversion uses the
  bounded 64-step bisection of `transition::cubic_bezier`, and point lists and path data are
  parsed iteratively with at most 1024 path commands (`MAX_PATH_COMMANDS`) per value; no
  recursion and no allocation proportional to hostile input beyond the value caps, and paced
  distances are computed over at most the value count. Moving or pausing the clock logs one
  mutation, which restyles the document and redraws inline `<svg>` (bounded by the document's
  size).
- `<details>` (`details.rs`): the click target walk goes at most 256 ancestors up (`MAX_ANCESTORS`);
  a toggle and the load-time exclusivity pass walk the document once (O(nodes), no new cap); box
  generation scans each `details` element's children once to find its first `summary` and wrap the
  rest in one `::details-content` box, which adds one nesting level to the existing `MAX_DEPTH`
  box-generation cap and generates no children when its `content-visibility` is `hidden`.
- Declarative refresh (`refresh.rs`): a delay over 24 h (`MAX_DELAY`, also any digit run that
  overflows) is ignored; after 20 consecutive delay-0 refreshes (`MAX_INSTANT_REFRESHES`) with no
  other navigation between them the next is dropped (loop guard); the target is checked like a link
  click (no `javascript:`, `file:` only from `file:`) and a blocked one does nothing.
  The first valid directive can be added later. Favicon sizes are square, positive
  and at most 65535 pixels for ranking. Out-of-range sizes count as unspecified. Favicon
  discovery (`favicon.rs`) walks the document once per commit and per mutation batch that touches
  nodes, `rel`, `href` or `sizes` (O(nodes), like the `<base>` scan); candidates go through
  `check_request` for images and the embedder's resource policy; nothing is fetched.
- `<meta name=theme-color>` (`theme_color.rs`): `content` uses the bounded CSS declaration colour
  grammar (at most 1024 bytes; a longer value is ignored) and `media` uses the bounded media query
  parser (a malformed or over-cap list matches nothing). Discovery walks the page document once
  per commit, per mutation batch that touches nodes or `name`, `content` or `media`, and per
  viewport, zoom or safe-area change (O(nodes)); nothing is fetched.
- Bounded parsing: open-element stack cap (512), attribute cap (512 per tag), recorded-error cap
  (1000), a stack of template insertion modes bounded by the open-element stack, foreign end tags
  that walk the stack once per token (so at most 512 steps), non-recursive CSS block parsing, and
  iterative DOM traversal. **Implemented**
- Fixed groups (`position: fixed`): one `PushFixed` / `PopFixed` pair per fixed box outside every
  transform, filter and other fixed group, so the display list grows by at most two items per box
  (boxes are capped by layout). The rasteriser keeps one saved state per open group (bounded by the
  list's nesting, which the builder keeps at one level), and a fixed group adds a constant
  `FIXED_REACH` (1e7 px, no allocation) to the bounds of the opacity or blend layer around it, so
  that layer still covers the group at any scroll; layer surfaces stay limited to the visible
  region and `MAX_LAYER_PIXELS`. Hit testing a fixed group costs the same query as any other group
  (its items are always in the index's visit list). **Implemented**
- Bounded style and layout:
  - Layout stack budget: the layout recurses once per nesting level, at most `MAX_DEPTH` (256) levels.
    A debug build (opt-level 0, default debuginfo) uses at most about 5.4 KiB of stack per level
    for the worst kind (`inline-table` in `inline-table`, down from 8.2 KiB), 4.7 KiB for tables
    and about 4 KiB for grids, flex, blocks, multicol and absolutely positioned boxes (box
    generation, not layout, is the deepest part for those), so `MAX_DEPTH` levels need under
    1.4 MiB (measured with the test alone, see below). `lode-layout` `tests::stack` lays out
    `MAX_DEPTH` nested boxes of every kind (block, inline-block, table, inline-table, table cell,
    grid, flex, multicol, absolutely positioned and fixed) on a 1.5 MiB thread stack (25% below
    the 2 MiB default of spawned threads). glibc may give a new thread a
    larger cached stack that an earlier thread left behind, so in a full test run an overflow can
    show only now and then: measure a kind with the test run alone. `lode-fuzz`
    `tests::survive` (each target's `generated_inputs`) passes with `RUST_MIN_STACK=1400000`
    (its deepest input nests tables in box generation). The frames on the recursive path
    are kept small by moving cold branches and large temporaries into separate `#[inline(never)]`
    functions and by boxing state that lives across the recursion (`BlockState`, `BlockResult`,
    the flex and grid state). New code on that path must do the same. **Implemented**
  - MathML space-like walk (`lode_layout::is_space_like`): the recursive walk over a subtree is
    capped at 256 nesting levels and 65 536 visited nodes, so a hostile MathML tree cannot make
    it unbounded. **Implemented**
  - CSS `zoom`: the specified factor is clamped to `MAX_ZOOM` (1e6) at parse time and the
    effective zoom (the product down the tree) to the same limit, so scaled lengths stay
    clamped to `±MAX_LENGTH` (or `MAX_FONT_SIZE`) and no huge or non-finite value leaves the
    style crate. **Implemented**
  - Drop caps (`initial-letter`, `lode_layout::inline`): `size` and `sink` (including `calc()`
    results) are clamped to
    `MAX_INITIAL_LETTER_LINES` (1 000 000) at parse time, the font size chosen from the text's
    cap heights (measured through the text system, falling back to 0.7 em, with all coordinates
    clamped finite) is capped at `MAX_FONT_SIZE` (10 000 px), and the synthetic float counts
    towards `MAX_FLOATS` (dropped when the list is full, also when added to the block formatting
    context for the following blocks). A cap is created once on the first line of an inline
    formatting context; a cap whose top would rise above the block's content edge moves that
    line and what follows down (bounded by the clamped size and line height), while a cap
    extending below its lines does not grow the block. Clearing floats tries at most
    `2 * floats + 2` steps (each inward shift passes a same-side float and each move down ends
    at least one overlapping float), the outer shift loop is bounded by the float count, and
    glyph ink bounds come from the same font outlines the painter and `text-decoration-skip-ink`
    use. Right-to-left caps are placed like left-to-right ones. It exists in horizontal writing
    modes only. **Implemented**
  - Vertical writing modes: a vertical block container is laid out through a transposed copy of its subtree, made once per layout; a horizontal box inside it through a horizontal copy of its subtree. A subtree of more than 10 000 boxes (`lode_layout::vertical::MAX_VERTICAL_BOXES`), 20 000 inline items or 100 000 bytes of text, or deeper than `MAX_DEPTH`, is laid out horizontally instead; nested orthogonal flows (alternating vertical and horizontal boxes, each copying its subtree) are at most `lode_layout::vertical::MAX_ORTHOGONAL_DEPTH` (8) deep, a deeper one falls back to horizontal layout. Each glyph of a vertical text fragment carries one upright flag (bounded by the text bytes) and is classified by a binary search in a small table.
  - Floats: at most 4096 floats laid out per block formatting context (`lode_layout::block::MAX_FLOATS`); further
    ones are laid out in flow like a block. The context knows how far down the floats up to each
    of them reach, so a query at a height starts at the first float that can matter there: a list
    of floats in rows costs a few steps per float. At worst (the first float is the tallest) a
    query scans all of them; a move down skips at least one, which bounds the retries. Float widths, heights and margins are
    clamped finite like all layout coordinates.
  - Lines beside floats: the range of a line is a scan of the context's floats from that first one on
    (at most `MAX_FLOATS`); a line that does not fit beside the
    floats moves to the next float bottom, which passes at least one float, so at most
    `MAX_FLOATS` moves per line start. A block that establishes a formatting context beside floats does the
    same bounded scan once per float bottom. Emergency word breaking sizes the following lines
    with one scan each. The work is therefore bounded by `MAX_FLOATS` x lines. A float after text is laid out ahead and the text laid out a second time to
    put the float beside its last line, at most `MAX_FLOAT_RELAYOUTS` (16 384) times per layout
    pass and within the layout work of `MAX_FLEX_RELAYOUT_WORK` below; further floats go below the text. The same budget bounds the second layout of a block
    that establishes a formatting context beside floats (done when the floats starting below its
    top edge leave it less room once its height is known; a block is laid out at most twice and
    nested ones draw on the shared per-pass budget, so nesting cannot multiply the work). A line
    with an atomic inline re-matches the floats once per atomic piece (the same scan).
    Heights, widths and negative margins of floats are
    finite and non-negative in the rectangles used, so a huge float only moves lines to a huge
    but finite y. Pathological tests: 128 floats with 10 000 lines, huge heights, negative margins.
  - `clear`: a cleared box looks up the lowest bottom of the floats of its block formatting context
    that it must clear, in one step; a cleared float is still placed by
    the bounded float scan. Clearances are clamped finite like all layout coordinates.
  - Float containment: when a block formatting context closes, its lowest float bottom is known
    without a scan; the grown auto height is clamped finite and by `min-height` /
    `max-height`. Pathological test: 128 floats with huge heights and negative margins.
  - Flexbox: at most 65 536 flex item re-layouts per layout pass (`lode_layout::flex`,
    `MAX_FLEX_RELAYOUTS`); further items keep their first layout with the final size set, so
    nested flex containers cannot make layout exponential. The freeze loop runs at most once per
    item, and `flex-grow` / `flex-shrink` are clamped to 1e9. Wrapping adds no cap of its own:
    lines are bounded by the item count, a wrapping column's stretch re-layouts count against the
    same number, and `gap` values are clamped like every length (1e9 px). The re-layouts of one pass
    may also spend at most 600 000 units of layout work together (`MAX_FLEX_RELAYOUT_WORK`: one per
    box laid out plus about one per four glyphs), because each re-layout costs the item's whole
    subtree. Content intrinsic widths are memoized per box for the layout pass, so nested
    `inline-flex` boxes and inline-blocks measure each subtree once. The test whether a stretched
    item needs a re-layout for a percentage height below it looks at no more than 64 descendant
    boxes (`PCT_WALK_BUDGET`, `lode_layout::flex`) per item and layout.
    `visibility: collapse` on flex items (Flexbox 1 §4.4) restarts a container once for its
    second round; each second round and the item layout work it does are charged to both
    `MAX_FLEX_RELAYOUTS` and `MAX_FLEX_RELAYOUT_WORK`, and a container that starts with either
    spent keeps its first-round layout (collapsed items then keep their space like `hidden`), so
    nested collapsed flex containers stay bounded.
    Table cells with percentage heights in them are laid out again for the final height of their
    rows (only when the cell or the table has a height), and count against both budgets.
  - Grid (`lode_css`, `lode_layout::grid`): at most 1000 tracks in `grid-template-columns/rows`
    (`MAX_GRID_TEMPLATE_TRACKS`, also after `repeat()` expansion) and in `grid-auto-*`
    (`MAX_GRID_AUTO_TRACKS`); line numbers clamp to ±10 000 (`MAX_GRID_LINE`) and spans to 1000
    (`MAX_GRID_SPAN`); the implicit grid is at most 10 000 tracks per axis (`MAX_GRID_TRACKS`) with
    at most 1000 leading implicit tracks (`MAX_LEAD_TRACKS`); items placed past the last track are
    put into it and overlap. Occupancy checks and spanning-item distribution share a work budget of
    4 000 000 steps per container and layout (`MAX_GRID_WORK`); what is left over is ignored
    (overlap checks pass, further spanning items add nothing). Per layout pass, all grids together
    may create 2 000 000 tracks (`MAX_GRID_TRACK_BUDGET`; afterwards grids have at most 32 tracks
    per axis, `FALLBACK_TRACKS`) and the re-layouts of stretched items may spend 600 000 units of
    layout work, a box counting 1 and text 1 per fragment plus 1 per 4 glyphs
    (`MAX_GRID_RELAYOUT_WORK`; afterwards only the item's height is set). Stretched-item
    re-layouts also count against the flex budget (65 536 per pass). Nested grid item
    measuring layouts (auto-height measurements and stretched-item re-layouts that run while
    another grid is measuring one of its items) together may spend 60 000 units of layout work
    per pass, a box counting 1 and text 1 per fragment plus 1 per 4 glyphs
    (`MAX_GRID_MEASURE_WORK`); once it is spent, further nested measurements use the cached item
    size or zero height and further nested stretched items keep their measured layout with the
    new height set, so the total measuring work no longer grows with the nesting depth. A grid
    that is not inside another grid's measuring is never charged or cut short, so a large flat
    grid (thousands of items) keeps its layout; a grid of more than about a thousand items that
    each contain a grid of their own can spend the budget, and its later inner grids then
    measure as empty (a known limit). Content intrinsic widths are memoized per box,
    so nested grids are measured once. Lengths, `fr` factors and gaps are clamped and
    NaN-guarded like other lengths. The `grid` / `grid-template` shorthands reuse the track,
    line-name and area caps above (a row of `grid-template` counts as a row track, at most
    1000); the grid areas of a container's out-of-flow children are computed per child and
    bounded by the abs-box cap (`MAX_ABS_BOXES`). Part 2: `repeat(auto-fill | auto-fit)` repeats at most as often as
    the 1000-track cap allows (at least once; an indefinite size or a zero-size repetition counts as
    described in the module doc), `grid-template-columns/rows` keep at most 1000 line names
    (`MAX_GRID_LINE_NAMES`, also per auto repeat) and the expansion of an auto repeat's names is
    capped at 10 000 (`MAX_EXPANDED_LINE_NAMES`), `grid-template-areas` is invalid with more than
    1000 rows, columns or named areas (`MAX_GRID_AREAS`). CSSOM builds the matrix one row at a
    time. Above 1 MiB of serialized area text (`MAX_AREA_BYTES`), the area property and dependent
    shorthands read as empty. Each axis also allows at most 1 MiB of UTF-8 line names
    before escaping, counting every occurrence in repeated tracks. A named line is looked up in a hash map
    and `span <name>` counts are clamped to `MAX_GRID_SPAN`. A subgrid sees at most 1000 of the
    parent's line names per axis (`MAX_GRID_LINE_NAMES`, the parent's names within its span),
    inherits at most `MAX_GRID_TRACKS` parent tracks, and expands its own name repeat to at most
    `MAX_EXPANDED_LINE_NAMES` (10 000) line names. While a grid sizes its columns or its
    rows (or a column lanes container sizes the stacking row of a row subgrid item) it looks
    at at most 512 items of its nested subgrids (`MAX_SUBGRID_ITEMS`, each placed into at most
    `MAX_GRID_TRACKS` tracks) and through at most 16 nested subgrids (`MAX_SUBGRID_DEPTH`);
    what is left over contributes nothing. The row subgrid of a column lanes container is
    then laid out once more at its stacking row, and its items once more (for the row's
    height). Dense placement restarts its search for every item, but every occupancy check
    is charged to the same 4 000 000 step work budget
    (`MAX_GRID_WORK`), after which items are put at the cursor and overlap; `auto-fit` collapsing
    is linear in the items and tracks. A `grid-lanes` container charges every lane-run scan on
    either axis (one per auto item, linear in the lanes) and every definite item's span to the
    same `MAX_GRID_WORK` budget; once it is spent the remaining auto items go into the first lane
    run without scanning. Its `fit-tolerance` is resolved once per container (`normal` is the
    container's font size, a percentage is of the grid-axis content size: the content width in
    column lanes, the content height in row lanes), and every run is compared with the minimum
    within one subtraction, so an `infinite` tolerance costs no more than any other.
    Each item is measured once at its final lane width (in row lanes once at its
    shrink-to-fit inline size before the rows are sized) and laid out once more when it is
    placed; a stretched item (or, in column lanes, a percentage-height item) may be laid out a
    second time, within the same `MAX_FLEX_RELAYOUTS` and `MAX_GRID_RELAYOUT_WORK` budgets.
    With `grid-auto-flow: dense` an item searches the spans of its size for a skipped space:
    each span is tried once, and the opening path of a span is charged one unit per opening it
    inspects (the recursion over the lanes backtracks against the same budget), so once
    `MAX_GRID_WORK` is spent the remaining items keep their normal run, in row lanes too.
    The track openings are linear in the items and the lanes, and the stacking-axis
    self-alignment is one pass over the openings and the items (each opening yields the item
    before it once), linear in the items and the lanes, in both lanes directions.
    First-baseline sharing of a row lanes container is one pass over the items and one over
    the lanes of their start lanes, both linear, and an out-of-flow child's static position is
    resolved per child without a scan.
  - Multi-column layout (`lode_css`, `lode_layout::multicol`): `column-count` (also in `columns`)
    is clamped to 1000 (`MAX_COLUMN_COUNT`), and so is the used count from a tiny `column-width`;
    a container lays out at most 1000 columns in all (`MAX_COLUMNS`), overflow columns of a fixed
    height included (`column-fill: auto`, or a `balance` that does not fit): content past the
    last column stays in it and is clipped by its column box. The balancing search is 40
    bisection steps over the break opportunities (each step is one pass over the break
    opportunities to index the next forced break and the last non-avoided break, then linear
    in the columns it tries, at most `max(column-count, forced column breaks + 1)`, capped at
    1000 columns, plus a backward scan over the clean candidates of the fitting range when an
    `orphans` / `widows` line rule rejects the latest one); the single-column layout, the break
    collection (the forced and avoided break flags included) and the cutting are each linear in
    the boxes and lines of the container. `orphans` and `widows` are clamped to
    `MAX_ORPHANS_WIDOWS` (10 000), so a block's line thresholds and the backward scan stay
    bounded.
    Boxes nested more than 64 deep inside a
    container are not cut (they move whole), so a deep chain cannot make a cut cost more than
    64 fragments per column per chain. A multicol container is laid out once (not per column).
    Before layout, one iterative pre-order walk of the box tree promotes `column-span: all`
    blocks from in-flow block and float wrappers to direct children of their multicol container,
    splitting each ancestor into fragments; every wrapper is visited once and the split
    recursion is limited to `MAX_FRAG_DEPTH` (64) levels, so promotion is linear in the boxes of
    the container with a bounded stack.
    Spanners split a container into segments, each cut and balanced on its own: at most 64
    spanners per container (`lode_layout::multicol::MAX_SPANNERS`), counting direct and promoted
    ones in tree order, further ones act as `column-span: none`, so the extra work is linear in
    the boxes plus at most 65 segment passes.
  - Gap decoration value lists (`lode_css`, CSS Gaps 1 §4): `column-rule-*`, `row-rule-*` and
    `rule-*` lists keep at most `MAX_GAP_RULE_ITEMS` (32) top-level items and each `repeat()` at
    most `MAX_GAP_RULE_REPEAT_VALUES` (32) values; integer repeat counts are clamped to
    `MAX_GAP_RULE_REPEAT_COUNT` (1000) at parse/computed-value time. A list is never expanded
    while parsing or computing; expanding one for gap assignment can produce at most 32 x 1000 x
    32 values, so painting work must stay bounded by that when it is added.
  - Tables: at most 1000 columns (`lode_layout::table_grid::MAX_TABLE_COLUMNS`: also the most
    cells taken from one row, the cap of `colspan` and of a `<col>` / `<colgroup>` `span`, and
    the total of the columns that `<col>` elements make; a `<colgroup>` keeps at most that many
    `<col>` children) and 65 534 rows per table
    (`MAX_TABLE_ROWS`, also the cap of `rowspan`); further cells and rows generate no layout box.
    The grid is at most 262 144 slots (`MAX_TABLE_SLOTS`, columns x rows): rows beyond
    `MAX_TABLE_SLOTS / columns` generate no box, and a cell whose `colspan` x `rowspan` would take
    the summed area of the table's cells over that total generates no box, so spanning and
    overlapping cells cost at most 262 144 slot visits (width and height distribution, the
    collapsed border resolution and its line segments are all bounded by it). `rowspan` never
    leaves its row group. Column and column group backgrounds add one box per run of cells in a column, at most
    10 000 per table (`MAX_COLUMN_BACKGROUND_BOXES`); further runs are not painted. A fixed-layout
    table measures no cell content. Collapsed borders add one line box per run of equal border segments
    along a grid line (at most two per slot). A table's
    column metrics are measured once (cached by box address), so nested tables cannot make
    intrinsic sizing exponential; each cell is laid out once (cells are stretched to the rows they span and moved
    afterwards, never laid out again). Table, row group, row and cell elements count
    towards `MAX_DEPTH` like any element, and anonymous wrappers add no depth. Spacing, widths
    and heights are clamped finite like all layout coordinates.
  - Selectors: 65 536 per stylesheet (extra rules dropped with a diagnostic) and 131 072 in total.
    Nesting 8 (`:not()`, `:is()`, `:where()`), 512 compounds per selector, 512 sibling steps per match.
    `:nth-child(An+B of S)` with a complex S: no new cap; the sibling walk and S's combinators spend
    the 512 sibling steps and the 8192 complex-argument steps of the match call and the global budget.
    Complex arguments of `:not()`/`:is()`/`:where()`: 8192 ancestor steps per match call (on top of
    the global ancestor budget below; exhaustion fails the match, also under `:not()`).
    Inert XML element and prefixed attribute namespace lookups walk `xmlns` declarations up the
    ancestors, one unit of the global ancestor budget per element visited.
  - `:lang()`: an element's language tag (its inherited `lang` / `xml:lang` value) is compared with
    at most its first 256 bytes and 32 subtags (`MAX_LANG_TAG_BYTES`, `MAX_LANG_SUBTAGS`). A longer
    tag is truncated as RFC 5646 §4.4.2 describes (whole subtags removed from the right, then a
    trailing single-character subtag), which §4.4.1 allows when documented; a tag whose first subtag
    alone is longer keeps nothing and matches only ranges made of `*` subtags. Truncation only
    removes subtags, so a range can stop matching an overlong tag but never starts matching one. The
    tag is truncated and split once per `:lang()` test, so the work per range is bounded by the
    range and the caps, not by the attribute (a 100 KB `lang` on the root no longer makes every
    element × every range rescan it). Real tags are far shorter (§4.4.1 asks buffers for 35
    characters).
  - `:heading`: the computed heading level reads `headingoffset` and `headingreset` on the
    element and its HTML ancestors (crossing shadow roots to hosts) and is cached per node in the
    sibling index for one style computation or query: each element's offset is computed at most
    once per index, with an iterative walk and O(nodes) memory, so no new match budget is spent.
    `headingoffset` is parsed with a scan that stops once the value reaches 9 (bounded by the
    attribute length and parsed once per element per index). An inert XML element without a
    recorded namespace resolves `xmlns` declarations within `MAX_ATTR_NAMESPACE_STEPS` steps per
    element, and XML namespace lookups otherwise use the recorded namespace. Attribute changes to either name restyle affected descendants through
    the ordinary ancestor-invalidation path.
  - `:has()`: every node visited while matching a relative selector (descendants, children,
    following siblings) spends one unit of a per-document budget of 2^22 + 32 × node-count visits
    and one of 2^18 per match call. Running out fails the whole match, also under `:not()`, so
    on a hostile tree (say 10 000 nested divs with `div:has(span)`) `:has()` stops matching after
    the budget instead of going quadratic. Nested `:has()` is invalid at parse time and the walk
    is iterative. Styles are computed once per load, so there is no invalidation to bound. This
    is a deliberate deviation that affects only adversarial or very large pages.
  - Ancestor tests: 2^25 + 256 × node-count per document. After this budget, selectors that still
    need an ancestor walk stop matching. This is a deliberate deviation that affects only
    adversarial pages.
  - Math functions: nesting 16 and 64 operands per `calc()`, `min()`, `max()`, `clamp()`, `round()`,
    `mod()`, `rem()`, `abs()` or `sign()`; the extra `round()`/`mod()`/`rem()`/`abs()` term of a
    length is one boxed node (no recursion), NaN and infinite results are clamped where used
    (NaN becomes 0 and infinities clamp to the property's range); division by zero gives ±infinity
    or NaN (not a panic or an unbounded value). Inside `calc-size()` the `<calc-sum>` has the same 16-level and
    64-term caps, a nested `calc-size()` basis is at most 8 deep (`MAX_CALC_SIZE_DEPTH`, also
    checked while layout resolves a basis), and resolved values are clamped to ±1e7 px. A grid
    track resolves a `calc-size()` breadth once (a definite basis at track setup, an intrinsic
    basis after intrinsic sizing into the base size or finite growth limit), within the grid's
    track and work caps.
    `stretch(<length-percentage>)` parses its argument with the same length and `calc()` caps; the
    resolved stretch-fit size is floored at zero and clamped to `MAX_COORD` (1e9 px).
  - Custom properties and `var()`:
    - 65 536 tokens per substituted value;
    - `var()` nested in fallbacks: 32;
    - reference chain: 64;
    - work budget: 2^20 per element and 2^22 + 64 per node per document;
    - cycles are detected (Tarjan); every property in a cycle is guaranteed-invalid;
    - inherited maps are shared via a persistent hash trie with a random per-computation hash key.
  - `sibling-index()` and `sibling-count()` are substituted as one integer token each at
    computed-value time from the per-pass `SiblingIndex` (built in one O(n) pass with one sort
    of each parent's element children by tag); the substitution copies one token and uses the
    same per-element and per-document work budgets as `var()`. Elements whose cascade uses either
    function are never style-shared, and a child mutation restyles their parent's subtree.
  - `if()` (CSS Values 5) has at most 64 branches per call (`MAX_IF_BRANCHES`); its nesting shares
    the `var()` cap of 32 with `var()`/`env()`/`attr()` and the parser's recursion guard
    (`MAX_IF_PARSE_DEPTH` 64) bounds the stack even through nested `supports()` declarations. The
    chosen branch's tokens count against the same 65 536-token cap and per-element/per-document
    work budgets as `var()`. Conditions are evaluated in order once per substitution: `supports()`
    at parse time with the existing 4096-token prelude and 32-level condition caps, `media()`
    against the pass viewport with the media query caps, and `style()` against the element's
    custom property map with the condition nesting capped at 32. `style()` references are
    dependency edges of the custom property graph (cycle detection and broadcast ordering), and
    `attr()`/`sibling-index()`/`sibling-count()` in any branch keep the element out of style
    sharing. A malformed condition, an empty branch or too many branches make the declaration
    invalid at parse time.
  - Typed `attr()`: attribute values are read up to 64 KiB (`MAX_ATTR_VALUE_BYTES`) and are
    never parsed as CSS substitutions; every token an `attr()` contributes is tainted and a
    tainted value used as or in a `<url>` is invalid at computed-value time. Namespace prefixes
    resolve at parse time through the stylesheet's `@namespace` map under the existing namespace
    caps (`MAX_NAMESPACE_DECLARATIONS` 256, prefix 256 bytes, URI 4096 bytes); an undeclared
    prefix makes the attribute missing so the fallback applies. A namespaced lookup scans the
    element's attributes (at most 1024 from script, 512 from the HTML parser) and resolves
    `xmlns` attribute namespaces from the element and its ancestors, all within one shared
    budget of `MAX_ATTR_NAMESPACE_STEPS` (8192) steps per lookup (each attribute examined, each
    ancestor visited and each ancestor attribute scanned costs one); an exhausted lookup finds
    no attribute. A `<url>` type matches the `@property` URL forms (one url token or
    `url(<string>)`, no modifiers, at most `MAX_URL_LEN` 8192 bytes); relative attribute URLs
    stay as written and resolve against the document base when loaded, as for style attributes.
  - `progress()` is a math function under the same 16-level and 64-term caps as `calc()`;
    its three arguments are folded at parse time only when they are numbers or collinear linear
    combinations, so it allocates no new recursion or unbounded work.
  - Style sharing (`cascade::ShareEntry`): each style computation keeps at most 256
    (`cascade::SHARE_CACHE_SIZE`) recent element results, a constant that page content cannot
    grow, and drops them when it ends. An entry holds the element's matched rule list, the text
    of its presentational hints and `style` attribute, and a copy of its computed style, extra
    data and custom property map handle, so it costs at most 256 times what one element already
    allocates. An entry is found by a hash with keys the page does not know, and then every input
    is compared exactly.
    Matching still runs for every element, so the `MatchBudget`, `:has()`, `@scope` and
    `@container` budgets are spent as before; a shared result whose custom property
    substitution charged N units charges the document budget N again (an element whose own
    computation would have had a charge refused does not share), so the budgets run out at the
    same element with and without sharing.
  - Clip stack (`overflow: hidden`): at most 256 nested clip entries (`MAX_CLIP_DEPTH`); deeper clips
    are intersected into the innermost entry, so the stack stays bounded. A rounded `overflow` clip
    (`border-radius` with `overflow` clipping on both axes) additionally opens a clip-path group,
    an offscreen surface limited to the padding box and the visible region, so it is subject to
    the layer caps (`MAX_LAYER_DEPTH` 32 nested groups, `MAX_LAYER_PIXELS`): a group beyond them
    paints nothing (content is lost, never shown outside the clip).
  - `@media`: 64 queries per list, 4096 prelude tokens, 32 parenthesis levels, 16 nested `@media`
    levels, 4096 `@media` blocks per sheet.
  - `@container`: shares the `@media` caps (4096 prelude tokens, 32 parenthesis levels, the
    16-level nesting cap and the 4096 blocks per sheet); `container-name` takes at most 16 names of
    at most 256 bytes. Evaluation: a block is evaluated once per element, only the nearest 256
    container ancestors are searched for a name (a farther match is not found, the query is
    false), and a document-wide budget of 4096 + 16 per node block evaluations turns later
    ones false. A `scroll-state()` query only reads the post-layout snapshot: the due containers'
    content-box sizes, sticky, snap and scrollable state, and the physical direction of each
    container's most recent relative scroll (at most one byte per node in a `NodeMap`, pruned to
    the live scroll containers and root element on every layout; `scrollBy`, wheel, key, touch,
    scrollbar and compositor scrolls record it, absolute scrolls do not). The container query
    length units (`cqw` ...) search the same nearest 256 container ancestors (no container found:
    the viewport) and add no budget of their own. Style + layout runs at most
    `MAX_STYLE_LAYOUT_PASSES` = 4 times (once for a document without `@container` rules or `cq`
    units), so the work is at most four times that of one pass.
  - Anchor positioning (`anchor-name`, `position-anchor`, `anchor-scope`, `position-area`): `anchor-name` and
    `anchor-scope` take at most `lode_css::MAX_ANCHOR_NAMES` (16) comma-separated
    `<dashed-ident>` names of at most `MAX_ANCHOR_NAME_BYTES` (256) bytes each; a longer list
    or name makes the declaration invalid, so no names are stored. The token count is checked
    before splitting at commas (at most 31 tokens for a valid list), so the work is linear in
    the declaration and bounded by allocation for the names stored. `position-anchor` takes one
    name (at most 256 bytes). `position-area` takes at most two keywords (the token count is
    checked before parsing) and no allocation. `anchor()` (in an inset property),
    `anchor-size()` (in a sizing, margin or inset property, directly or as a term in `calc()`,
    `min()`, `max()` or `clamp()`) and `position-area` (on a positioned box with a default
    anchor) are resolved by layout only for an absolutely or fixed positioned box; each takes
    one optional name (at most 256 bytes) and a fallback that is a `<length-percentage>` or a
    nested anchor function. A math function takes at most `MAX_CALC_ANCHORS` (8) anchor
    terms (`anchor-size()` anywhere it is valid, and `anchor()` in inset properties); each
    term is one lookup under the same index, work and DOM budgets, so the work per value is
    at most 8 lookups and a missing anchor or spent budget uses the term's fallback (else
    `0`). Anchor functions nest in fallbacks at most `MAX_ANCHOR_DEPTH` (8) deep; a deeper
    value makes the declaration invalid, and layout resolves nested fallbacks with a
    remaining-depth counter, so recursion and the number of nested lookups are bounded (each
    nested fallback is evaluated at most once and its lookup spends the same work budget).
    Canonicalizing a specified `anchor()` or `anchor-size()` value for CSSOM follows nested
    anchor functions at most `MAX_ANCHOR_TEXT_DEPTH` (16) deep with work linear in the value
    tokens and the produced text limited to the declaration byte limit; a deeper or
    unrecognized value falls back to generic token serialization without recursion.
    The anchor index of a containing block is built only when such a box is resolved,
    indexes at most `MAX_ANCHOR_BOXES` (16 384) element boxes and at most `MAX_ANCHOR_ENTRIES`
    (1 024) anchors, and one layout pass spends at most `MAX_ANCHOR_WORK` (1 048 576) box and
    ancestor steps across all anchor lookups; an exhausted budget makes the lookup use its
    fallback. Resolving anchor functions copies the box's style once and shares the same
    index and budget; `position-area` uses the same index
    and lookup budget. The ancestor walks of a lookup (the DOM
    parents of the anchor and positioned element, the `anchor-scope` ancestors of both, and the
    containing-block chain) each stop after `MAX_ANCHOR_DOM` (1 024) DOM steps or
    `MAX_ANCHOR_CHAIN` (256) chain boxes, and the scope checks spend the same
    `MAX_ANCHOR_WORK` budget. Indices and chains are bounded by allocation, so no anchor()
    or anchor-size() lookup is quadratic in the document. `position-try-fallbacks` takes at
    most `lode_css::MAX_POSITION_TRY_FALLBACKS` (16) comma-separated items, each a
    `<dashed-ident>` name (at most 256 bytes) and/or try tactic keywords (each once); the
    token count (at most 79) is checked before splitting, so a longer or malformed value
    makes the declaration invalid. `position-try-order` takes one keyword with no allocation.
    Each stylesheet keeps at most `MAX_POSITION_TRY_RULES` (1024) `@position-try` rules
    (later ones are dropped); a rule's name must be a `<dashed-ident>` of at most 256 bytes
    and its declarations are parsed like any declaration block. A style pass computes at
    most `MAX_POSITION_TRY_STYLES_PER_PASS` (4096) fallback styles (each one more style
    computed from the element's cascade values with a fallback's declarations, bounded by
    the custom property and `var()` budgets), and layout tries at most
    `MAX_POSITION_TRY_LAYOUTS` (1024) fallback layouts per document; past either cap the
    element keeps/uses its base layout. Fallback layouts reuse the anchor index and work
    budget above.
  - `@scope`: nesting shares the 16-level cap and is also capped at 8 `@scope` levels; 64 blocks
    per stylesheet (later ones dropped with a diagnostic) and 256 tracked per style computation
    (rules of the others never match). `@scope` nested inside a style rule uses the same caps;
    its `<scope-start>` `&` expansion counts against the CSS Nesting compound budget and its
    scoped declarations count against the selectors-per-sheet cap. Per element and scope at most 8 scoping roots are
    remembered (the farthest are forgotten); sibling combinators relative to a root carry roots
    at the sibling's own depth to the next element sibling with the hop count increased by one
    (saturating), sharing the same 8-root cap and never adding memory per sibling or depth.
    Every scope-start / scope-end / rule selector test spends from the `MatchBudget`, and root
    and limit tests also spend from a document-wide budget of 65536 + 64 per node, after which
    no element becomes a root or limit; a selector that the element's names and states rule out
    spends nothing (one comparison). Work per element is therefore at most (tracked scopes x 8
    roots) selector tests, all budgeted.
    ones false. Style + layout runs at most `MAX_STYLE_LAYOUT_PASSES` = 4 times (once for a
    document without `@container` rules), so the work is at most four times that of one pass.
  - CSS Nesting: style rules nest at most 16 levels (the `@media` / `@supports` / `@layer`
    counter is shared). Expanding `&` (it becomes `:is(<parent list>)`, a copy of the parent
    selectors) is bounded per selector (512 compounds, counting copies, and 8 levels of `:is()`,
    checked before copying; a longer or deeper selector invalidates its nested rule) and per
    sheet (262144 compounds added by `&`; later nested rules are dropped with one diagnostic),
    and nested selectors count against the 65536 selectors per sheet, so `.a, .b { & &, & & { ...`
    cannot grow exponentially. Parsing is iterative per block (recursion only per nesting
    level, at most 16 deep).
  - `@supports`: 4096 prelude tokens (longer drops the rule), 32 parenthesis levels (deeper blocks
    evaluate to false); nested `@supports` / `@media` share the 16-level nesting cap.
  - `revert` / `revert-layer`: the cascade of one element keeps a per-longhand history only when
    a declaration uses them, and each rollback scans it backwards; all rollbacks of one element
    together look at most 131072 entries (`MAX_ROLLBACK_STEPS`), later ones resolve as `unset`.
    `all` expands to the 184 longhands at parse time (no new cap). A logical property
    declaration holds a fixed six readings (`logical::FLOWS`, one per writing-mode and
    direction pair), so it costs constant work per declaration. `color()` and the gamut
    mapping are constant work per colour (a binary search of at most ~1100 steps even for a 1e308 chroma; non-finite
    components are handled). `@import supports()` shares the `@supports` condition caps.
  - `@layer`: nesting shares the 16-level cap; 1024 layers per stylesheet and, merged over the
    sheets of one origin, per document (rules of layers past the cap are dropped with a
    diagnostic); 4096 `@layer` rules (statements and blocks) per sheet; layer names up to 256 bytes
    per component. Layer ranking is linear in the number of layers (iterative post-order walk).
  - Paint: stacking contexts are collected iteratively, once per box (no recursion, so nesting is
    bounded only by the layout depth cap); a layered box records the `overflow` clips between it
    and its context root (at most `MAX_DEPTH` = 256 per box). `z-index` is an `i32` (out-of-range
    integers clamp). Flex and grid items with a `z-index` add no new caps: they are entries in the
    same single pass and count against the same context and layer limits.
  - Hit testing: the hit map holds one target per box, inline fragment and text fragment (bounded by
    the layout tree) plus the clip pairs of the display list; a query is `O(log n + k + c)`.
  - Paint: opacity layers nest at most 32 deep (deeper layers are flattened by multiplying alpha),
    with a 2^27-pixel layer budget.
  - `transform`: at most 32 functions per value (more makes the declaration invalid); a transform
    group's offscreen surface is limited to 2^25 pixels (larger groups paint nothing) and counts
    against the layer depth and pixel budget; matrices that are not finite, not invertible or have
    entries beyond 1e7 (translation 1e9) paint nothing for the box. 3D functions and
    `perspective()` compute to one fixed-size 4x4 each (at most 64 after `translate3d()` splits in
    two), composed with 64 multiplications of 4x4 matrices per box; a parent's `perspective`
    combines with each direct child's own 4x4; `backface-visibility` computes a 3x3 cofactor of
    that matrix and no allocation. A projective transform group (`PushTransform3d`) allocates its
    offscreen surface within the same `MAX_TRANSFORM_PIXELS` (2^25) and live-layer budget and
    composites by scanning at most `MAX_TRANSFORM_PIXELS` destination pixels (each sampled with
    one inverse homography and four texels, all in f64, clamped to the surface and the frame),
    so a frame does at most two such scans per projective group and none crosses the viewer
    plane (`w <= 0`) or has a non-finite or non-invertible homography.
    `perspective` is clamped to 1px..1e7px; `perspective-origin` is two length-percentages
    resolved against the border box.
  - `overflow-clip-margin`: the computed length is clamped to 1e7 px (non-negative, NaN is 0), so the
    grown clip rectangle and corner radii stay finite; no loops or allocation.
  - `word-spacing` (like `letter-spacing`): the computed length is clamped to +-1e9 px
    (`MAX_LENGTH`), and every shaped advance and run width is clamped to the layout coordinate
    limit afterwards, so hostile values keep geometry finite. It adds one per-cluster check, no
    loops beyond shaping and no allocation.
  - `aspect-ratio`: the computed ratio is clamped to 1e-6..1e6 (`lode_css::MIN_ASPECT_RATIO` /
    `MAX_ASPECT_RATIO`), so `1e30 / 1e-30` cannot overflow; layout does the arithmetic in f64 and
    clamps every derived size to the coordinate limit; it adds no loops or recursion.
  - `filter`: at most 32 functions per value (more makes the declaration invalid); amounts are
    clamped finite (at most 1e6, and at most 1 for `grayscale`, `sepia`, `invert`, `opacity`);
    blur and drop-shadow deviations are capped at 100 px and drop-shadow offsets at 10 000 px; only
    the first 8 `blur()` / `drop-shadow()` functions of a chain run; a filter group's offscreen surface
    is limited to 2^24 pixels (larger groups paint nothing), covers only the part that can reach the
    visible region, and counts against the layer depth and pixel budget. All filter groups of one
    frame together may make at most 2^27 pixel passes (`lode_paint::MAX_FILTER_WORK`: a group costs
    its surface's pixels times six per blur or drop-shadow plus one per other function and one for
    compositing); groups past it paint nothing, so many nested or sibling filtered boxes stay
    bounded.
  - `backdrop-filter`: the filter functions are accepted (at most 32, like `filter`; `url()`
    makes the declaration invalid, and amounts, blur deviations and drop-shadow offsets are
    clamped like `filter`'s; only the first 8 `blur()` / `drop-shadow()` of a chain run).
    Spatial functions sample the backdrop image with the mirror edge mode at the border box,
    each box pass costing one linear pass per axis (three box passes, radii bounded by the
    blur cap; window sums use a prefix sum of the line, so a large radius never makes the
    cost quadratic). A backdrop group is one offscreen surface of at most the
    visible region, counted against the 32-deep layer stack and the 2^27 live-pixel budget, and
    a scratch copy of its border-box region is capped at 2^24 pixels
    (`lode_paint::MAX_FILTER_PIXELS`); its prefix sums use at most one `u32` per pixel of one
    line and its blur and shadow scratch at most three one-byte planes per pixel. Its passes (one per colour function, six per blur or
    drop-shadow, plus compositing) spend the frame's `MAX_FILTER_WORK` (2^27) budget with the
    `filter` groups; a region over the pixel cap or work past the budget is left unfiltered,
    and a group that does not fit the layer caps paints its content without the backdrop
    effect, so hostile nesting or many backdrop boxes stay bounded and never allocate
    unboundedly.
  - Colour functions: `color-mix()` nests at most 8 levels (`MAX_MIX_DEPTH`; deeper is invalid) and
    takes exactly two operands, so parsing stays linear per level; all components are checked finite
    or clamped before conversion, which is a fixed number of matrix products with no loops.
  - Relative colours (`rgb(from ...)` etc.): at most 8 nested origins (`MAX_RELATIVE_DEPTH`) and 256
    tokens for one whose origin is `currentcolor` (`MAX_RELATIVE_TOKENS`, kept per declaration and
    per inherited background/border colour); the `calc()` inside them keeps the usual 16-level and
    64-term caps. `calc()` in media-query length features is the same parser (no extra loops); a
    `calc()` gradient position keeps at most two distinct units besides the percentage.
  - `clip-path`: a `polygon()` with more than 1024 points (`lode_css::MAX_CLIP_PATH_POINTS`) makes
    the declaration invalid; `url()` is invalid on a CSS box. A `shape()` or `path()` is capped
    at 1024 commands (`lode_css::MAX_SHAPE_COMMANDS`; more makes the declaration invalid), and its
    painting flattens at most 65 536 points (`lode_paint::MAX_SHAPE_FLATTEN_POINTS`; later curve and
    arc points add none, and each of the 1024 commands appends only a constant or bounded number
    of points). Path data is parsed in linear time with no recursion; numbers that overflow f32
    make the path invalid. `path()` becomes the same `shape()` commands, so it shares every cap.
    `rect()` and `xywh()` lower to insets; the SVG boxes stand for the CSS boxes. Resolved
    coordinates and radii are clamped to ±1e7 px and non-finite values to 0
    (arc radii are scaled to fit as SVG requires). A clip-path group is one offscreen surface of at
    most the visible region, counted against the 32-deep layer stack and the 2^27 live-pixel
    budget (shared with the other groups) plus a coverage mask of one byte per surface pixel while
    it closes; a group that does not fit paints nothing (never unclipped content), so hostile
    nesting or sibling counts stay bounded. Painting and hit testing are iterative.
  - `shape-outside` / `shape-margin`: `inset()`, `rect()`, `xywh()`, `circle()`, `ellipse()`,
    `polygon()`, `shape()`, `path()`, reference boxes and `url()`/gradient image shapes are
    accepted; a `polygon()` with more than 1024 points (`lode_css::MAX_CLIP_PATH_POINTS`) is
    invalid, and a `shape()`/`path()` whose flattened contours exceed 1024 points leaves the
    exclusion empty (later points add none past the paint cap of 65 536).
    Resolved coordinates, radii and the margin are clamped to ±1e7 px and non-finite values to
    0. A line-box query scans at most `MAX_FLOATS` (4096) floats, and each shape's edge over the
    line's vertical extent evaluates a constant number of candidate rows for a rect, ellipse or
    clipped polygon or one pass over at most 1024 polygon vertices (checking its endpoints and
    the analytic stationary points of the margin-dilated edges), so each query is bounded and
    no layout loop is unbounded. Baseline sharing in row lanes is linear in the items (one pass
    over them per group), and a grid container's first and last baselines take the maximum over
    its items in one pass.
  - `mask-image` and the other mask properties: `none`, gradients, `url()` images (resolved against
    the sheet's base URL when it has one; an SVG `<mask>` reference is an ordinary image reference
    and fails to load) and `image-set()` (at most 64 candidates, each URL at most 8192 bytes and a
    `type()` string at most 256 bytes, sharing the background selection and `MAX_TILE_SIZE`);
    other image functions invalidate the declaration. At most 16 layers (`MAX_BACKGROUND_LAYERS`,
    more is invalid). `url()` images load through the same `<img>` resource map, URL policy, CSP
    and page caps as `background-image` (4096 distinct URLs, 128 MiB encoded, 512 MiB decoded, one
    decode per URL, the URLs collected from the layout tree after each restyle); a missing,
    broken, unloaded or blocked image is a transparent black layer (the box is not painted). A
    mask group is one offscreen surface of at most the visible region, counted against the 32-deep
    layer stack and the 2^27 live-pixel budget, and additionally limited to 2^24 pixels
    (`lode_paint::MAX_MASK_PIXELS`) because it needs a scratch surface and a 4-byte coverage value
    per pixel and per accumulated layer while it closes. Each frame may spend 2^28 pixel passes
    (`MAX_MASK_WORK`: group pixels times one plus the layers with a gradient, `url()` image or
    `mask-border` source) on masks. A group over either cap paints nothing, never unmasked content.
    A layer paints at most 4096 tiles of its image (`MAX_MASK_TILES`; beyond that only the first
    tile paints; `repeat`/`round` are one repeating shader when the tile aligns and `space` paints
    tiles one by one), so a huge element with a 1px repeating mask costs a bounded amount of work.
    `mask-border` (and `-webkit-mask-box-image`) is one more layer in the same mask group: it
    reuses the `border-image` nine-slice geometry and piece layout, painting at most
    `MAX_BORDER_IMAGE_TILES` (64) tiles per edge or middle region (a region that would need more
    is stretched) and reusing the image loading caps for `url()` sources. Its gradient or image
    is rasterized into the same group scratch surface, counted once against `MAX_MASK_PIXELS` and
    `MAX_MASK_WORK` (a border layer counts as an image layer for the work estimate), so hostile
    slices, widths, repeats or source sizes cannot grow memory or time past those caps; a mask
    border whose source fails to load is a transparent black layer. Painting is iterative.
  - `mix-blend-mode` / `isolation`: keyword values only (anything else, including `plus-lighter`,
    invalidates the declaration). A blend or isolate group is one offscreen surface of at most the
    visible region, counted against the 32-deep layer stack and the 2^27 live-pixel budget (shared
    with opacity, transform and filter groups). A group that does not fit is painted with normal
    blending straight into the surface below, so hostile nesting or sibling counts stay bounded and
    never drop content. `isolate` on a box that already has a group adds no surface.
  - `background-blend-mode`: the same keyword values only (at most 16 values per declaration,
    more is invalid; `plus-lighter` is invalid). A background with a blended image layer is one
    offscreen group for its background colour and layers, and each non-normal layer is one group
    while it paints, counted against the same 32-deep layer stack and 2^27 live-pixel budget.
    A background group that does not fit suppresses the blend groups of its layers, so they
    paint with normal blending straight into the surface below (never blended with the content
    behind the element) and nothing is dropped.
  - Numeric clamps: computed lengths to ±1e7 px, font-size to 0..=10 000 px, layout coordinates to
    ±1e9. `font-size-adjust` ratios are clamped to 0..=1000 (`lode_css::MAX_SIZE_ADJUST`) and the
    used size it scales `font-size` to is capped at 10 000 px too, so it cannot make a font
    larger than any other `font-size`.
  - `ch` / `ex` from named fonts (bundled, system or web): measured once per distinct (`font-family` names, generic family,
    weight, style) per style pass at a fixed 1000 px size (no document-controlled size); the
    per-pass cache holds at most 4096 entries (more are measured again, never stored). A face
    without an `x` or `0` glyph gives 0.5em; the lengths then fall under the usual ±1e7 px clamp.
  - `tab-size`: the computed value (a number of spaces or a length) is clamped to 0..=1e7 and a
    non-finite value is 0; a tab stop distance in px (count times the advance of a space, or the
    length) is clamped to 0..=1e7 again at layout. Placing a tab is one division and remainder
    (O(1) per tab, the tab count is bounded by the text), so a huge value only makes a wide line,
    never loops. A segment holding tabs is shaped again at most once when it moves to a new line.
  - Boxes deeper than 256 levels are dropped.
  - `::first-line`: the cascade makes at most 1024 first-line styles for the subtree of a block
    with `::first-line` rules (`MAX_FIRST_LINE_PER_ROOT`, the block and its elements in tree order)
    and 16 384 per document (`MAX_FIRST_LINE_TOTAL`, counted over all such blocks: later blocks
    get no first-line style); elements past the cap keep their normal style on the first line, so
    memory stays at most 16 384 computed styles whatever the document. Box generation looks for
    the block that holds the first line among at most 100 000 boxes and items per block with
    rules (`first_line::MAX_WORK`), recursing only through the block children it enters (at most the
    depth cap of 256 deep). Layout of a block with a first-line style processes and breaks its
    inline content twice (the first pass stops after the first line), so text work for such a
    block is at most twice linear in its text; atomic inlines are laid out once and shared by both
    passes, so nested first-line blocks do not multiply the work. A 100 000 character unbreakable
    first line and a first line that is many blocks deep are covered by tests.
  - Frame size clamped to 1..=16384 px per side.
  - `lode-shell --bench`: N limited to 4..=1 000 000 elements and `--bench-iterations` to
    1..=1000; larger values are rejected before any page is generated (local test tool).
  - `lode-shell --timings [BYTES]`: BYTES limited to 1000..=67 108 864, `--timings-iterations` to
    1..=100, `--resize-width` at least 1; larger values are rejected before any page is generated
    (local test tool).
  - `LayoutCache` (shaped text kept by a `View` across resizes): at most
    `lode_layout::MAX_CACHE_BYTES` = 64 MiB per page (estimated: 24 bytes per glyph, the text, 96
    bytes per entry). It is keyed by the shaped text itself (with font, size, spacing, features
    and direction), so the same word anywhere on the page is shaped once, in the first layout
    too. As the text is page-controlled, the key (text included) is hashed with a randomly keyed
    SipHash per cache (the hash is stored with the key, not replaced by a weaker one), so a page
    cannot pick words that collide; two texts that do share a slot only replace each other. The
    OpenType feature list (from page CSS) enters the key as a 64-bit hash under the same random
    key, so a page cannot pick two lists that would share entries. Past
    the cap the cache stops storing and lookups go on, so the cost is
    shaping as before, never an error. An entry is used only if its stored text, font, size,
    spacing, features and direction equal the ones being shaped, so a stale or colliding entry
    cannot change output. It holds glyph ids and advances only, never a shaping plan (web fonts'
    plans stay unkept, as `lode-text` decides).
    A slice of more than 65 535 bytes or glyphs, a glyph with an offset or a cluster beyond 65 535
    is not stored. The cache is dropped with the page (a rebuild starts empty).
  - Top-level pages also retain up to 8192 normal-flow text blocks and at most 32 MiB
    estimated owned data for reuse. Each text input is at most 16 KiB. Entries share
    reference-counted styles with the page but are charged for each at its full size. Unused entries are evicted after
    each layout pass and a font-context change starts a fresh cache. Reuse requires
    equal node generations, styles, placement inputs (not the vertical position: such a
    block is always laid out at y = 0 and then moved) and text. A hit charges the same
    block work as a fresh layout to preserve the flex and grid work limits.
  - The same cache keeps up to 2048 (`block_cache::MAX_CONTAINERS`) block containers whose
    subtree is at most 256 boxes (`MAX_CONTAINER_BOXES`) of plain containers and plain text
    blocks, each with its results at its last two vertical positions. They share the 32 MiB
    budget with the text blocks and are charged for every box and style of both results at full
    size and for each text block as a text block entry, so nested containers are charged once
    per level; when the budget is spent, new entries of either kind are not stored (nothing is
    evicted for them). Checking an entry walks its subtree with an explicit stack (no recursion)
    and stops after 256 boxes; a container laid out again (also one that cannot be stored, for
    example because the budget is spent) is walked once more to store it, copying the texts of its
    text blocks, so a text block nested in k containers costs up to k such steps per pass. A
    stored subtree is at most 256 boxes, so cloning and dropping it recurses at most 256 deep.
    Reuse requires equal placement inputs including the vertical
    position and box for box equal nodes, styles and texts. Single-position entries
    additionally check incoming floats and restore outgoing floats (128 per context).
    They count nested atomic boxes in the same 256 boxes, at most 1024 inline items,
    and charge their retained text, shadow and emphasis runs, images and float
    snapshots against the same 32 MiB. A hit deducts the recorded float retries and
    inline fragments from the pass budgets. In both paths
    a hit charges the stored block work like a text block hit. Unused entries are evicted after
    each pass, like the text blocks.
  - With the block cache, the box tree of the last pass is not dropped, when it has at most
    131 072 (`box_reuse::MAX_BOXES`) boxes of elements. The boxes share their styles with the page
    and refer to text nodes by id (no text is kept). Box generation takes the kept box of an
    element with everything in it where it would generate an equal one: at the same nesting depth,
    of the same style allocation, when nothing at or below the element changed since (the document
    stamps what changes, with 4 bytes per node slot), and when the counters and quotes it used have
    the values they had. A box notes at most 8 counters; one that uses more is generated again, and
    so is one of what a `<use>` shows. At most 1024 (`box_reuse::MAX_IDS`) names of SVG elements
    are looked up again per pass; a page with more keeps no boxes. So the work of a pass is at most
    that of generating all boxes, and a look at each box that is opened.
    A taken box also has the hashes under which its layouts are kept (`subtree::Mark`; keyed with
    random numbers), so what is in it is not walked. The kept layouts and styles that two passes
    did not use are dropped when their number has grown by a quarter (at least 64 and 256), or is
    at its limit.
- `file:` access (**Implemented**):
  - Off by default (`EngineConfig::allow_file_urls`). The shell enables it because it is a local
    test host.
  - Even when enabled, the delegate's `navigation_request` is consulted before any read. It is
    checked again on back, forward and reload.
  - Only regular files are read. Directories, devices and FIFOs fail with `not a regular file`
    without being opened.
  - The size limit (`max_document_bytes`, default 16 MiB) uses saturating arithmetic. An earlier
    version overflowed with `u64::MAX`.
  - Review found no way around this gating.
- Architecture review (2026-12-05) fixes, with measured results in release builds:
  - Root background: the canvas is opaque, and the propagated background is not painted twice.
  - Output frames are never non-opaque because of the root background.
  - Huge lengths no longer produce NaN or infinite geometry.
  - Quadratic style, layout and class-matching cases are fixed (see ENGINE_TESTING).

- Border painting: at most 10 000 dashes or dots per border side
  (`lode_paint::MAX_BORDER_SEGMENTS`); a side that would need more is painted solid, so the path
  built per side stays bounded whatever the box size. A rounded border counts the dashes or dots
  round its whole perimeter against the same cap (solid beyond it). A shaped corner
  (`corner-shape`) is flattened iteratively with at most 64 line segments each
  (`lode_paint::MAX_CORNER_SEGMENTS`; the subdivision stack holds at most that many entries), and
  non-finite or NaN superellipse parameters and radii are clamped before use, so every rounded
  path — border rings, backgrounds, shadows, outlines and clips — has a bounded size. A rounded
  border allocates at most four coverage masks at a time, each the size of the target pixmap (the
  viewport or the clipped scratch region, already bounded by the surface caps). Outlines reuse the
  border painter and add
  one display item per box with a bounded extent. The outline rings of inline elements (one per
  line fragment) are capped at 4096 per display list (`lode_paint::MAX_INLINE_OUTLINES`); later
  fragments get no outline. The fragments themselves are bounded by the line count.
- `font-variation-settings` and variation instances: at most 32 settings per value
  (`lode_css::MAX_FONT_VARIATIONS`; a longer list makes the declaration invalid), tags exactly four
  printable ASCII characters, and finite values clamped to ±1 000 000 (`MAX_FONT_VARIATION_VALUE`).
  The `@font-face` descriptor has the same caps (`MAX_WEB_VARIATION_SETTINGS`, 32, and
  `lode_text::MAX_WEB_VARIATION_VALUE`, ±1 000 000; the registration API drops non-finite
  values, non-printable tags and entries past the cap).
  A page shares at most 4096 varied `skrifa::Font` instances across its frames
  (`lode_text::MAX_VARIATION_INSTANCES`; past the cap the base face is used), each with its own
  shaping cache (web faces keep no shaping plans, bundled and system faces keep at most 32), so
  memory is bounded by the cap and the font files already counted. `font-optical-sizing: auto`
  adds at most one `opsz` setting. `@font-face` metric overrides clamp each percentage to 1000%
  of the font size (`lode_css::MAX_METRIC_OVERRIDE`), and `size-adjust` clamps its multiplier to
  1000% (`lode_css::MAX_SIZE_ADJUST_DESCRIPTOR`), keeping outlines, advances and line metrics
  finite and at most 10 times the font size. Ideographic metrics for `text-box-edge` and
  `line-fit-edge` read at most the four horizontal BASE entries (`idtp`, `ideo`, `icft`, `icfb`)
  through the bounds-checked font parser; values outside 0..=2 em are ignored, the U+6C38
  outline is measured at most once per trimmed block, and missing metrics fall back to the
  finite ascent and descent.
- `font-feature-settings`: at most 32 settings per value (`lode_css::MAX_FONT_FEATURES`; a longer
  list makes the declaration invalid, so no partial list is kept); the `@font-face` descriptor
  shares that cap and accepts the same character ranges (its ranged defaults apply per face and
  code point, with the element's features winning per tag); the shaper takes at most 64 features
  per call (`lode_text::MAX_SHAPE_FEATURES`, the variants and alternates add at most 31 to the 32,
  and descriptor features are dropped first when the combined list would exceed it).
  Tags are exactly four printable ASCII characters and values saturate at `u32::MAX`; the feature
  list is cloned per style and per shaped run (and a face's descriptor list once per face run),
  so its cost is bounded by those caps. A character range is two inclusive Unicode code point
  endpoints in `0..=0x10FFFF` (`lode_css::MAX_UNICODE_CODE_POINT`) with `start <= end`; each run
  checks membership of at most 64 style features and 64 face descriptor features per character
  and splits at range boundaries into at most `lode_text::MAX_RANGE_RUNS` (4096) runs per style
  segment and per face run, the rest of a hostile alternating text joining the last run's
  features, so shaping work is linear in the text length. A bundled or
  system face keeps at most 32 shaping plans (one per direction, script, language and feature list
  in use, `MAX_SHAPE_PLANS` in `lode-text`), dropping the least recently used one when full; output
  is the same either way. A plan's size depends on the font's lookups, so a web font keeps no plans:
  each shaped run builds its own and frees it, as every face did before the cache. Each thread
  keeps one harfrust shaping buffer for runs of bundled and system faces, reset before every run
  (output is the same as with a fresh buffer); it is freed instead of kept after a run of more
  than 16 KiB of text or 16 384 glyphs (`MAX_KEPT_BUFFER_ITEMS`). A web face shapes with a
  buffer of its own, freed after the run, since its lookups can grow the buffer far beyond the
  text.
- `@font-feature-values` and `font-variant-alternates` (`lode-css` `font_feature_values.rs`): at
  most 256 rules per stylesheet (`MAX_FONT_FEATURE_VALUES_RULES`, more are dropped with one
  diagnostic), 64 family names per prelude (`MAX_FEATURE_FAMILIES`; more makes the rule invalid),
  256 names per rule across all blocks (`MAX_FEATURE_NAMES`; more declarations are dropped), 16
  indexes per declaration (`MAX_FEATURE_INDEXES`; more makes the declaration invalid) and names of
  at most 256 bytes (`MAX_FEATURE_NAME_BYTES`); a `font-variant-alternates` value has at most 16
  name references (`MAX_ALTERNATE_REFS`, more makes the declaration invalid). The rules of one pass
  are indexed once by lower-cased family name (at most 64 entries per rule); resolving one element
  checks at most 16 families x 256 matching rules with hash lookups, and keeps at most 16 features
  (`MAX_ALTERNATE_FEATURES`; further ones are dropped) that join the bounded shaping feature list.
  Large numbers saturate at `u32::MAX` (indexes above 99 enable no feature).
- `-webkit-text-stroke-*`: the computed stroke width is clamped to `0..=1000` CSS px
  (`lode_css::MAX_TEXT_STROKE_WIDTH`; a non-finite width becomes 0 and draws nothing; zoom scaling
  is clamped again when painted). The width parser takes one length (no percentages, `calc()` of
  lengths) or one keyword, and the shorthand at most two components, rejecting any other value in
  linear time in the declaration tokens. A width of 0, a non-finite width or a transparent colour
  emits no display item and strokes no path. Each stroked glyph reuses the cached glyph outline and
  strokes it once with tiny-skia's stroker (miter limit 4, so ink stays within two widths of the
  outline; the display-list extent, culling and the rasterizer's bounds include that padding); the
  stroked path is temporary per glyph draw and no new cache is kept. Work is linear in the glyph
  count of the text, already bounded by layout. `paint-order` rejects more than three tokens before
  inspecting any keyword and only swaps the order of two display items.
- Colour bitmap glyphs (CBDT/CBLC, sbix) come from untrusted fonts: PNG only, at most 1 MiB and
  512x512 px per glyph, 8 MiB of decoder allocation; the decoded cache holds at most 256 glyphs
  and 8 MiB per thread. A glyph over a limit or that does not decode draws nothing.
- `font-variant-emoji`: `text` and `emoji` expand the shaped text by at most 4x (one 3-byte selector
  per participating code point) in linear time, remap glyph cluster offsets back to the original
  text, and are part of the shaping cache key.
- `text-overflow` and the `line-clamp` marker: a `<string>` is at most `lode_css::MAX_TEXT_OVERFLOW_BYTES` (256) bytes; a
  longer string makes the declaration invalid, so a marker is at most 256 bytes. Each line
  shapes at most two markers once, and collapsing the forced line breaks in a string is one
  linear pass over it. Layout trimming is linear in the line's fragments and glyphs and creates
  at most two marker fragments per line, so the work stays bounded by the line and string
  caps.
- `text-emphasis-*`: a `<string>` mark is its first grapheme cluster and at most 8 characters
  (`lode_css::MAX_EMPHASIS_MARK_CHARS`; longer makes the declaration invalid). A text fragment
  carries at most 4096 marks (`lode_layout::MAX_EMPHASIS_MARKS`; later characters get none), one
  glyph run per fragment, so the work and the display list are bounded by the fragment's glyph
  count and that cap. The mark is shaped once per fragment.
- `text-combine-upright`: one combined run (or, across inline elements, all pieces of one cell together) is at most `MAX_COMBINED_UPRIGHT_BYTES` (256) bytes
  of text; a longer run is left uncombined, so the scale factor stays finite and non-zero and
  the painted transform stays bounded. The pass is linear in the run's glyphs. `text-autospace`
  and `text-spacing-trim` make one linear pass over the shaped run's glyphs (bounded by the
  layout text caps and the vertical `MAX_VERTICAL_TEXT` budget of 100 000 bytes); `trim-all`
  trims every fullwidth punctuation glyph, and the other values change at most one advance per
  character boundary. The line-end fit check scans each shaped segment's pieces once from the
  end, so the work over a line stays linear in its pieces; when a line is finished,
  `text-spacing-trim` makes one linear pass over its pieces for pairs split across inline
  element boundaries and for line-start/line-end trimming, bounded by the line's pieces and
  glyphs, and takes at most one glyph per piece boundary; it creates no caches or display items
  of its own.
- `white-space-trim`: one linear pass over the inline items and text of a block container (plus
  sorting at most one range per open element or trimmed edge), building one skip list per text
  item; the ranges are only whitespace characters, so the pass allocates at most linear memory
  in the text and items and changes no shaping.
- Ruby layout: `display: ruby` and the four internal ruby display types generate one atomic
  inline segment per ruby base from the container's children, within the existing box-generation
  depth and count caps. Each segment adds two synthetic block boxes (base and annotation);
  annotation alignment (`ruby-align`) and placement (`ruby-position`) change at most the origin
  and glyph advances of one annotation line, linear in its glyphs, and create no caches or
  display items of their own beyond the ordinary inline atoms. The UA annotation font size is a
  fixed 50% of the base, so no unbounded size ratio is possible.
- Bundled glyph outlines are shared in font units across sizes and views. Each of the four
  built-in faces has 128 lazy slots (glyph IDs 0–127), each holding at most 64 path commands
  (32,768 commands total). Longer paths and other glyphs are drawn directly. System and web
  fonts never use these slots. The cache stores no page text or size-dependent data.
- Synthetic bold (`font-synthesis-weight`): the emboldened outline is computed per glyph from its
  outline in one pass over its points (linear, no new allocation beyond one copy of the points) and
  cached like any glyph path; the added advance is a constant fraction of the font size, so no
  size beyond the existing font-size limits is reachable. Non-finite or negative sizes give no
  growth.
- `box-shadow`: at most 16 layers per box (`lode_css::MAX_BOX_SHADOWS`, the first ones are kept,
  the rest dropped at parse time); the blur radius is capped at 100 CSS px
  (`lode_paint::MAX_SHADOW_BLUR`, larger values paint as 100, and the display-list extent uses the
  capped value); each shadow is rasterized only inside the visible surface (frame or layer, and
  the open clip), padded by the blur reach (at most about 150 CSS px times the scale), into
  one-byte masks, and a shadow whose masks would exceed 2^26 pixels (`MAX_SHADOW_PIXELS`) is not
  painted. Blur cost is linear in the mask size (three box passes in each direction, no
  per-radius cost). Non-finite offsets, spreads and blurs are treated as 0.
- `text-shadow`: at most 16 layers per text (the `box-shadow` cap, `lode_css::MAX_BOX_SHADOWS`,
  the first ones are kept) and the blur radius is capped at 100 CSS px like `box-shadow`
  (`lode_paint::MAX_SHADOW_BLUR`; the display-list extent, `lode_paint::text_shadow_bounds`, uses
  the capped value and the offset, so culling and offscreen layer bounds include the shadow). Each
  layer is one display item per text fragment (holding a copy of the fragment's glyphs and decoration
  lines, so memory is bounded by 16 times the fragment). It is rasterized only inside the visible
  surface (frame or layer, and the open clip), padded by the blur reach, into a one-byte mask
  bounded by `MAX_SHADOW_PIXELS` (2^26 pixels; a larger shadow is not painted), so the offscreen
  surface per text run is bounded whatever the text size. Non-finite offsets and blurs are treated
  as 0.
- Text decoration styles: a dotted, dashed or wavy decoration line is drawn as at most 512
  rectangles (`lode_paint::MAX_DECORATION_SEGMENTS`); a longer line gets proportionally longer
  dots, dashes and wave steps, so the display list holds at most 512 items per decoration line
  and fragment whatever the width or thickness. `text-decoration-thickness` is capped at
  1000 px in layout and non-finite or negative values become 0 or 1 px. At most 8 decorations
  (distinct colour, style, thickness, underline offset and position) propagate to a text
  (`MAX_TEXT_DECORATIONS`). `text-underline-offset` is clamped to the style length bound
  (`MAX_LENGTH`) when computed and to +-1000 px in layout (non-finite becomes 0), so underline
  geometry stays finite.
- `text-decoration-skip-ink`: layout measures the ink of at most 4096 glyphs of a fragment
  (`lode_layout::inline::MAX_INK_GLYPHS`; the rest of the line is drawn over their ink) and keeps
  at most 256 gaps of one decoration line (`MAX_INK_GAPS`; later glyphs do not interrupt the
  line), so a fragment's decorations become at most 257 segments per decoration whatever the
  text length, each segment one display item per stroke. A gap is clamped to the fragment,
  and the crossings of a glyph outline drop non-finite points, so gap geometry stays finite.
  A curve of an outline is cut into 8 lines. One inline layout caches at most 256 crossings,
  including misses (`MAX_INK_ENTRIES`), keyed by font, glyph, exact size and the line's place. Later uncached glyphs are still measured. The cache
  retains no outlines and is dropped at the end of the inline layout.
- Generated content: `content` strings are cut at 64 KiB per `::before` / `::after`
  (`lode_css::MAX_CONTENT_BYTES`, at a character boundary), and a document generates at most 4 MiB
  of such text in total (`cascade::MAX_GENERATED_BYTES`, in document order; later pseudo-elements
  generate no box), so text layout stays linear in the input however many elements a page
  styles. Pseudo-element rules are indexed apart from element rules and cost one extra selector
  match per element and pseudo-element, charged to the same match budget. `::marker` adds no new
  cap: its `content` is the same value (64 items, 64 KiB per string, counters and `attr()` as
  above), it is only cascaded for `display: list-item` elements (one more selector match each,
  charged to the match budget), its content is charged to the same 4 MiB `MAX_GENERATED_BYTES`
  budget (past it the marker keeps the default `list-style-type` marker) and only the allowed
  properties are cascaded, so a marker can add no box, size or paint beyond one text run per item.
  Gradient images in `content` are bounded by the same gradient caps as backgrounds (at most
  `MAX_GRADIENT_STOPS` 256 per gradient, with the calculation and nesting limits) and the 64
  content items; each gradient is one replaced box painted once in its content box as one display
  item, `zoom` scales its stop lengths and its default 300 x 150 CSS px natural size, and
  `::marker` ignores gradient content items, so they add no marker paint.
  `::placeholder` adds one selector match per text field and `textarea` (charged to the same
  match budget), cascades only `color`, the font properties and `opacity` in one computed style
  per such control, and the placeholder text stays one text run capped by `MAX_LABEL_CHARS` (2000).
  `::file-selector-button` adds one selector match per HTML file input (charged to the same
  match budget), cascades one computed style per such input (every supported property, no extra
  cap), and layout builds one inline button box from it; `display: none` omits the box.
- Counters, `attr()` and quotes in `content` (`lode-layout` `counters.rs`, evaluated in tree-order
  box generation; a document with a `counter-reset: reversed(<name>)` without a starting value is
  generated twice, the first pass recording the counter operations): at most 64 `<name> <integer>`
  entries per `counter-reset` / `counter-increment` / `counter-set` and 64 items per `content`
  (`lode_css::MAX_COUNTER_ENTRIES`, `MAX_CONTENT_ITEMS`), at most 16 pairs of at most 256 bytes
  in `quotes` and 256 bytes per `counters()` separator (over a cap the declaration is invalid);
  the reversed-counter lookahead log holds at most `MAX_REVERSED_LOG_EVENTS` (262 144) events
  and `MAX_REVERSED_LOG_OPS` (1 048 576) counter operations, after which later reversed counters
  without a starting value start at 0; at most 65 536 counters in scope
  at once (`MAX_LIVE_COUNTERS`; further instantiations are ignored and read as 0), and one counter
  per name and nesting level, so `counters()` joins at most 256 values (the box generation depth
  limit); a generated string is cut at 64 KiB, and the computed text of a document (counter,
  `counters()`, `attr()` and quote output, `MAX_DYNAMIC_BYTES`) at 4 MiB, after which those items
  generate nothing; the cascade also charges 32 bytes per computed item to the 4 MiB static-text
  budget. Counter values saturate at the `i32` range, the quote depth saturates, counters are
  looked up in a hash map by name (O(1) per operation) and removed in creation order when their
  frame ends, so the work is O(elements x 192 counter operations + output bytes). Elements below
  the depth limit are not visited and generate no counters.
- `@property` (`lode-css` `registered.rs`): at most 256 rules per stylesheet (`MAX_PROPERTY_RULES`,
  more are dropped with one diagnostic) and 256 registered properties in a document
  (`MAX_REGISTRATIONS`, rules for further names are ignored); a `syntax` over 256 bytes
  (`MAX_SYNTAX_BYTES`) or an `initial-value` over 1024 tokens (`MAX_INITIAL_TOKENS`) makes the rule
  invalid. Syntax matching (including literal keyword components, matched ASCII case-insensitively)
  is linear in the value; each typed value is charged one `var()`
  substitution budget unit per token, and resetting non-inheriting properties costs one lookup
  per such registration per element (at most 256). Math functions in typed values (percentages,
  angles, times, resolutions, integers and length-percentages) use the existing `calc()` limits (`MAX_DEPTH` 16,
  `MAX_TERMS` 64, `MAX_PARTS` 128), fold to canonical tokens or a canonical `calc()` whose
  serialization is linear in the parsed expression, and an initial value that depends on a relative
  unit is rejected as not computationally independent. `<time>` values are canonical seconds,
  `<resolution>` values canonical positive `dppx`, and `<string>` is one string token; their
  matching and serialization are linear in the token count, and time and resolution math map
  units to a synthetic unit before parsing under the same `calc()` caps. `<url>` values accept a single URL token
  or `url(<string>)` (no modifiers); matching and canonical `url("...")` serialization are linear
  in the URL length, relative URLs are resolved only by the existing stylesheet parser (which has
  its own base) or not at all, registration and computation fetch nothing, and a tainted `attr()`
  URL is invalid at computed-value time. `<transform-function>` and `<transform-list>` reuse the
  `transform` parser and its 32-function cap (`MAX_TRANSFORM_FUNCTIONS`): matching is linear in
  the input token count, initial values reject relative length units, and canonical function
  serialization is bounded by the capped function list and its `calc()` limits. `<image>` reuses
  the existing image limits: a `url()` of at most `MAX_URL_LEN` (8192 bytes), a gradient parsed
  by the gradient parser under `MAX_GRADIENT_STOPS` (256 stops) and the calculation caps, and an
  `image-set()` under `MAX_IMAGE_SET_OPTIONS` (64 options), 8192-byte URLs and
  `MAX_IMAGE_SET_TYPE_BYTES` (256 bytes); matching is linear in the token count,
  canonical serialization is bounded by those caps, relative gradient lengths are rejected in
  initial values, and a tainted `attr()` URL is invalid at computed-value time. Unsupported
  image functions are invalid and fetch nothing.
  `CSS.registerProperty` (`lode-js` `dom/sheets.rs`) reads the descriptor members once in IDL order,
  caps each string conversion at 2 MiB (`QuotaExceededError`), then validates the name, syntax and
  initial value through the same parser: a name over 256 bytes (`MAX_PROPERTY_NAME_BYTES`), a
  syntax over 256 bytes, an initial value over 1024 tokens or 64 KiB (`MAX_INITIAL_BYTES`), or a
  non-computationally-independent or mismatching initial value is a `SyntaxError`; a missing
  `initialValue` is accepted for any syntax and registers the guaranteed-invalid initial value
  (recorded by the internal `-lodestone-initial-value: guaranteed-invalid` descriptor, since an
  authored `@property` rule still requires `initial-value` unless the syntax is `*`). The
  registration is stored as one serialized `@property` rule per call (the descriptor tokens are
  re-escaped, so they cannot inject CSS); all script registrations of a document share a 256 KiB cap
  (`MAX_REGISTERED_SOURCE_BYTES`) and the 256-name cap with the document's stylesheets (every valid
  `@property` rule in the document's sheets counts as registered, including ones in non-matching
  `@media` blocks), and reaching either throws `QuotaExceededError`. Duplicate checks scan the
  document's parsed sheet rules (at most the registration cap is remembered, with the sheets' rule
  limits bounding the walk), so the cost is linear in the document's `@property` rules per call.
- Counter styles (`lode-css` `counter_style.rs`): at most 256 `@counter-style` rules per stylesheet
  (`MAX_COUNTER_STYLE_RULES`, more are dropped with one diagnostic) and 1024 author styles in a
  document's registry (`MAX_COUNTER_STYLES_TOTAL`); at most 256 symbols or additive tuples per
  rule (`MAX_COUNTER_SYMBOLS`), 64 bytes per symbol (`MAX_SYMBOL_BYTES`), 16 `range` pairs
  (`MAX_RANGES`) and a `pad` of at most 64 (`MAX_PAD`); a descriptor over a cap is invalid and
  dropped (the rule is dropped when that leaves it without symbols). `extends` chains and
  `fallback` chains are followed at most 16 steps (`MAX_EXTENDS_DEPTH`); cycles are detected by
  rule identity and extend `decimal`, so resolution is O(16) per use. An additive or symbolic
  representation has at most 512 symbols (`MAX_REPRESENTATION_SYMBOLS`; the additive count is
  computed arithmetically, never by looping on the value): a huge value such as 2^31 - 1 is out of
  the style's reach and uses the fallback (ending in decimal). Numeric and alphabetic output is
  at most 32 symbols for an `i32`. `range` limits apply before the algorithm; a value outside
  every range uses the fallback. The complex longhand East Asian styles of CSS Counter Styles 3
  §7.1 work on at most four four-digit groups (range ±(10^16 − 1)) and append at most a bounded
  number of digit and group markers per group (under 64 characters for any value), so their work
  is constant and independent of the value's magnitude. The predefined `ethiopic-numeric` style of
  §7.2 works on at most ten two-digit groups for an `i64` and emits at most two digits and one
  separator per group (under 32 characters), also constant work. A representation is at most 512 x 64 bytes plus 64 x 64 bytes of
  padding and counts towards the existing 64 KiB per generated string and 4 MiB computed text
  budgets. `url()` and other non-string, non-identifier symbols are invalid, so no resource is
  ever requested. An inline `symbols()` style is parsed per declaration and capped by the same
  `MAX_COUNTER_SYMBOLS` and `MAX_SYMBOL_BYTES` limits (a longer symbol or list makes the
  declaration invalid); only `<string>` symbols are accepted, and formatting one does the same
  bounded work as an `@counter-style` rule.
- Font fallback: a shaped text is split into at most 64 face runs (`lode_text::MAX_FALLBACK_RUNS`);
  past that the rest is shaped with the requested face, so a string that alternates faces every
  character costs at most 64 shaping calls plus one linear grapheme and coverage scan (binary
  search in a per-face range table, built once per face). Pure ASCII skips the scan.
- Gradients: at most 256 colour stops per gradient function, any kind (a two-position stop counts as two;
  `lode_css::MAX_GRADIENT_STOPS`) and 16 background layers per declaration
  (`MAX_BACKGROUND_LAYERS`); a value over either cap is invalid. Resolving a gradient subdivides
  each segment with differing alpha into 16 pieces and each transition hint into 32, so a display
  item holds at most about 8 200 colour stops. A gradient image repeats into the border area at
  most `lode_paint::MAX_GRADIENT_TILES` (64) times per item (then only the first tile, at the
  `background-position`, paints). `background-size`, `-position`, `-repeat`, `-origin` and
  `-clip` take at most 16 comma-separated layers like the image list (more is invalid); a
  computed image size is capped at `lode_paint::MAX_TILE_SIZE` (10^7 px), a zero or non-finite
  size paints no image, and `round` / `space` only compute a tile count with floating-point
  arithmetic (no allocation per tile), so a tiny size under them hits the same 64-tile cap.
  `background-clip: text` collects at most `MAX_TEXT_CLIP_GLYPHS` (65 536) glyphs from at most
  `MAX_TEXT_CLIP_BOXES` (16 384) boxes of the element's subtree (iteratively, no recursion); text
  past either cap is not part of the clip. The group is a clip-path group, so it is bounded by the
  layer pixel and depth caps like any other. A scaled `url()` image whose tiles all start on device
  pixels is painted tile by tile when there are at most 64 tiles per axis (else as one repeating
  pattern).
  `image-set()` (in `background-image`, `content`, `list-style-image`, `mask-image`,
  `border-image-source` and `mask-border-source`): at most
  `MAX_IMAGE_SET_OPTIONS` (64) `url()`/string candidates, each URL at most 8192 bytes and a
  `type()` string at most `MAX_IMAGE_SET_TYPE_BYTES` (256) bytes; a resolution is a finite positive
  `<dimension>` (converted to `f32`; a non-finite or non-positive result or an unknown unit is
  invalid); a longer list or string is invalid. Selection is one linear pass over the options
  plus one sort of at most 64 entries; the type string is compared as a MIME essence. Each option
  keeps at most one URL and type string (at most 64 x 8448 bytes per value; `content` also
  charges them against `MAX_CONTENT_BYTES`).
  `background-image: url()` layers: a `url()` longer than 8192 bytes is invalid; the images load
  through the `<img>` loader with its policy and page caps (4096 distinct URLs, 128 MiB encoded,
  512 MiB decoded, one decode per URL, the `url()`s collected from the layout tree after each
  restyle); a layer that is not loaded paints nothing. `repeat` and `round` are one repeating
  shader (no tile loop, so the tile count does not cost anything); `space` paints at most
  `lode_paint::MAX_BACKGROUND_IMAGE_TILES` (10 000) tiles per layer, then only the first tile;
  the tile size is capped at `MAX_TILE_SIZE` like gradients, and non-finite geometry is skipped. Non-finite geometry is skipped and stop positions are clamped to 10^6 line lengths.
  Radial radii and centres are clamped to 10^7 px (a zero radius is 0.001 px). A repeating
  gradient with a period under 0.01 px (conic: 10^-4 turn) paints its average colour instead of
  a pattern. A conic gradient is rendered per pixel into a scratch pixmap no larger than the
  target surface (clipped to it), so its work and memory are bounded by the surface size per
  layer (at most 16 layers); the other kinds are shader-based.
- `shape-outside` image shapes and `shape-image-threshold`: an `<image>` value is a `url()` or a
  gradient (`image-set()` and other image functions are invalid). A `url()` longer than 8192 bytes
  is invalid; shape images load through the image loader in CORS anonymous mode with its URL
  policy, CSP, limits and page budgets (4096 distinct URLs, 128 MiB encoded, 512 MiB decoded),
  and only a CORS-approved response supplies pixels. The first frame of an image (or the
  gradient's alpha stops) is sampled over the float's content box on at most 256 cells per side
  and 65 536 cells in total (a 256 x 256 grid), so a float of any size costs a bounded number of
  samples and rows; coordinates and `shape-margin` are clamped to 10^7 px and the dilated rows
  are clipped to the float's margin box. A missing, failed or fully transparent image is an empty
  shape that shortens no line.
- `border-image` (gradient and `url()` image sources): a region of a border image (one of the
  four edges or the `fill` middle) in the `repeat`, `round` or `space` modes paints at most
  `lode_paint::MAX_BORDER_IMAGE_TILES` (64) tiles (the middle: 64 in total over both axes); a
  region that would need more is stretched instead, so tiny slices on a huge box cost at most
  8 x 64 + 4 fills per item. Nothing is rasterised at the image's size: linear and radial
  sources are shaders mapped onto each piece, a conic source is evaluated per pixel into a
  scratch pixmap no larger than the target surface per piece (the pieces do not overlap, so the
  total stays about the surface size); `url()` images use the image loader's caps. Slice offsets
  are clamped to the image, widths that overflow the area are scaled down together (§6.4), outsets
  and widths are clamped to 10^7 px like every computed length, a non-finite or empty area paints
  nothing, and `calc()` takes the usual `calc()` limits. Non-atomic inline fragments and
  `::first-letter` boxes paint the same pieces per fragment, bounded by `MAX_INLINE_BOX_FRAGMENTS`
  in layout; their gradient stops are charged to `MAX_INLINE_GRADIENT_STOPS` (65 536 per display
  list), shared with inline background gradients, so a long inline cannot multiply its stops
  without bound, and a fragment after the budget is spent paints no border image.

- Out-of-flow boxes in inline content: each box is one zero-width marker item in its block's line
  items; the work is linear in the markers and lines. The `position: relative` inline elements
  that contain such boxes are tracked through their line fragments, which are charged against the
  same `MAX_INLINE_BOX_FRAGMENTS` budget (past it the box falls back to the containing block of the
  block container). No new cap: the number of boxes is bounded by `MAX_ABS_BOXES` (200 000 per
  document). Tested with 3000 markers and positioned spans on one line.

- Inline box fragments: a line gets one fragment per open inline element with a background,
  border or outline, so many lines inside deeply nested such elements multiply (lines x depth;
  a fuzz input with 150 nested bordered spans took 3.3 s). At most `MAX_INLINE_BOX_FRAGMENTS`
  (100 000) are created per layout pass (the budget is shared by the whole document and is also
  spent by discarded relayouts). Past it an element paints no background, border or outline on
  further lines; its text still lays out and paints, and hit regions of those boxes are gone.
  Inline gradient fragments share their computed style. Each display list allows at most
  65,536 resolved inline gradient stops (`lode_paint::MAX_INLINE_GRADIENT_STOPS`). If a layer
  exceeds the remaining budget, it and subsequent inline gradient layers are omitted.
  Text and borders continue to paint.

- Out-of-flow boxes: at most `MAX_ABS_BOXES` (200 000) `position: absolute | fixed` boxes are laid
  out per document (later ones generate no box); each is laid out once, so the work stays linear
  in the box tree (plus one subtree shift for a `bottom`-anchored box with an auto height).
  Recursion depth is bounded by the box tree depth (`MAX_DEPTH`). Non-finite offsets are `auto`
  and results are clamped finite.

- Layout stack use: block layout recurses once per nesting level, so the frames of the recursive
  path (`layout_block`, `flow_content`, `layout_inline`, `layout_atomic`, `layout_flex`) are kept
  small by moving the large parts into `#[inline(never)]` helpers and plain loops. Measured in a
  debug build at `MAX_DEPTH` nesting (minimum thread stack): nested inline-blocks about 1.0 MiB
  (was 1.9), nested flex containers about 1.1 MiB (was 1.8), nested blocks about 0.7 MiB (was
  1.2). `maximum_nesting_fits_in_a_two_mib_stack` and the other deep-nesting tests lay out on a
  2 MiB thread; do not grow these frames without re-measuring.

- Bidirectional text (`crates/lode-layout/src/bidi.rs`, UAX #9 through the `unicode-bidi` crate):
  the embedding depth is 125 (UAX #9 `max_depth`, so levels never exceed 126); at most 4096
  explicit formatting characters (`MAX_BIDI_CONTROLS`) are inserted per paragraph for
  `unicode-bidi` elements, and elements past that behave like `unicode-bidi: normal`; a line of
  more than 4096 runs (`MAX_BIDI_RUNS_PER_LINE`) is not reordered and stays in logical order; the
  reordering (L2) is at most 126 linear passes over a line's runs; a paragraph of plain
  left-to-right text skips the algorithm (every level 0). `dir=auto` / `<bdi>` resolution
  (`crates/lode-css/src/bidi.rs`) spends at most 1 000 000 node visits per document
  (`MAX_AUTO_DIR_VISITS`); after that such elements are `ltr`. Hostile tests: 20 000 nested embeds
  and a 200 000 character mixed paragraph (`bidi.rs`), 5000 nested `<bdo>` / `<span dir>` and a
  20 000 word mixed line (`crates/lodestone/tests/bidi.rs`).

Known limits of these controls:

- The display-list spatial index (`lode_paint::DisplayIndex`) takes O(items) memory: four 4-byte
  values per item with a bounded vertical extent and one `u32` per push/pop or NaN-extent item, so
  at most about 20 bytes per item. It has no per-pixel structure and no bucket count that depends
  on coordinates, so huge or non-finite coordinates cannot grow it, and queries with NaN or
  infinite bounds are well-defined. Per frame the cost is `O(log n + k)` plus the number of
  layer and clip push/pop items, which are always visited.
- The twelve fixed bundled faces each have 128 outline cache slots, each limited to
  64 path commands in font units. Size and synthetic weight add no keys. The cache is
  shared across documents and excludes system and web fonts.
- System fonts (opt-in, `EngineConfig::system_fonts`, `lode-shell --system-fonts`; off by default):
  the font files come from the local machine (the OS font database, found through `fontique`),
  never from the page, which can only name a family in `font-family`. They are still bounded and
  parsed defensively: at most 64 system faces are loaded per `FontContext`
  (`lode_text::MAX_SYSTEM_FACES`, named matches and script fallbacks together), a file over
  32 MiB (`lode_text::MAX_FONT_FILE_BYTES`) is skipped by its size before it is read, and a font
  skrifa cannot parse is skipped (the lookup then ends on the bundled faces). A `font-family` list
  keeps at most 16 names of at most 128 bytes each; the name and fallback lookup caches hold at most
  1024 entries. A page can only choose among fonts the user already has installed, but which of them
  exist is observable through layout (a fingerprinting surface), which is why the default is off.
  In isolated Linux mode, the same opt-in selects a bounded subset of public root-owned files
  under `/usr/share/fonts`. The host skips links, writable-by-group or world-writable entries
  and non-regular files. It scans at most 4096 entries over six levels. It sends at most
  64 files totalling 48 MiB after the sandbox handshake. The renderer registers up to 64
  faces from memory. It cannot ask the host for fonts or open paths. The snapshot is specific
  to the machine and observable through layout. See [the isolated renderer design](design/RENDERER_ISOLATION.md#system-fonts-in-isolated-linux-processes).
  In ordinary mode font files are memory mapped by `fontique`. A file truncated while mapped
  could fault the process, as with any mapped system font. With system fonts off, `fontique` is
  never called and output depends only on the bundled fonts.
- An adversarial page can exhaust its own ancestor budget and lose matching on some selectors.
- A page can exhaust its `:has()` visit budget (2^22 + 32 per node; 2^18 per match call): `:has()`
  then stops matching for the rest of the document. A legitimate `:has()` on a huge flat page
  (more than about 260 000 nodes below the anchor) may be cut off too. This is a deliberate
  deviation.
- The sibling budget (512 steps per `~` match) makes `a ~ b` fail when the nearest `a` is more than
  512 siblings back. This is a deliberate deviation.
- `text-wrap: balance` (CSS Text 4) re-runs line breaking of a block that already broke into 2 to 6
  lines (`lode_css::MAX_BALANCE_LINES`; longer blocks, justified text, blocks with atomic inlines
  and `nowrap` blocks are left alone) by bisection on the line width: `BALANCE_STEPS` = 12
  trials, each abandoned as soon as it has more lines than the unbalanced layout. The work is
  therefore at most 13 layouts of a block of at most 6 lines (about 13 x the text of those lines)
  plus one line more per trial, independent of the page's values; `line-clamp` (CSS Overflow 4)
  adds one pass over the lines and boxes of the clamped block (linear, and it only removes
  content). `line-clamp` counts are clamped to `lode_css::MAX_LINE_CLAMP` (1 000 000).
- `text-wrap-style: pretty` (CSS Text 4) lays a block of 2 to 16 lines (`MAX_PRETTY_LINES`) out
  again up to `PRETTY_STEPS` = 4 times, each trial abandoned as soon as it has more lines than
  the block had and only for a last line shorter than a quarter of the width: at most 4 layouts of
  a block of at most 16 lines (about 4 x the text of those lines), independent of the page's
  values. Inline box fragments created by a losing trial count against
  `MAX_INLINE_BOX_FRAGMENTS` (they are freed with the trial).
- Memory use is not bounded per document beyond the input size and the caps above. The tokenizer
  uses about 12 bytes of memory per input byte.

### Mutation log and rendering updates (`lode-dom`, `lodestone`)

- The mutation log is compacted when it has `max(8192, nodes / 2)` records
  (`Document::mutation_log_cap`), and again when it has twice what that left, so the work stays in
  proportion to the edits. When more than four times the cap is left (records and the nodes they
  list) they are all freed and `overflowed` is set, which `lodestone` treats as "everything dirty",
  so a script that edits the tree in a loop cannot grow the log, and the cost of a flush after any number of edits is at most one full restyle and
  relayout. The log is off while the parser builds the tree, so a document costs nothing until it
  is edited. A record is two ids and, for an attribute, a name; a `Children` record holds the ids
  of the nodes inserted or removed by that one call.
- The incremental restyle (`lode_css::restyle`) takes at most `MAX_RESTYLE_ROOTS` (4096) dirty
  roots, at most 16 attribute names per root (more makes the root a whole-subtree root), and
  otherwise returns `None` so the caller restyles everything. It reuses the cascade's budgets
  (rule matching, `:has()`, custom property substitution, generated content, `dir=auto`) with
  fresh counters per call and gives up (`None`) if any of them runs out, because a spent budget
  makes results depend on the order of the walk; the generated-content total carries over as an
  upper bound, so repeated incremental updates cannot exceed the document cap. Per element it
  stores one `Extra` (24 bytes) and one shared custom property map handle (16 bytes), and the
  walk recomputes each ancestor of a dirty element once, so one call costs at most the nodes it
  recomputes plus an O(nodes) sibling index and the rule index. A paint-only update clones no
  layout; the patch (`lode_layout::patch_background`) refuses anything it cannot prove equal to a
  fresh layout.
- Dirty bits are one byte per node, allocated when the first mutation of a flush is absorbed;
  marking a node walks its ancestors and stops at the first one already marked, so a flush costs
  at most the cap times the tree depth.
- The mutation methods and the embedder's `DomEditor` never panic on a stale id or one outside the
  arena (the call fails): `NodeId` and `NodeHandle` carry the slot's generation, so an id of a freed
  node never acts on the node that reuses the slot. `Document::node` (the unchecked access for
  pipeline code) does panic on a stale id; nothing that holds an id across a mutation uses it.
- Node memory is bounded by collection (step 4): `Document::collect_keeping` frees every detached
  component that is not pinned (counted pins, the caller's `keep` list, the hover, active and
  focused elements) and puts its slots on a free list that `create_*` pops, so an embedder or a
  script that creates and removes nodes in a loop uses a bounded number of slots (the peak of
  live plus not yet collected nodes, tested with 100 000 rounds). Limits: the free list holds at
  most one entry per slot (4 bytes each); the garbage candidate list is pruned when it reaches
  `max(1024, 2 x its length after the last prune)` entries; a slot whose generation reaches
  `u32::MAX` is retired and never reused; the arena has at most `u32::MAX` slots, as before (there is no
  other node cap: the parser's input limits bound a document, the engine collects at the end of
  every rendering update, but a single mutate closure can create arbitrarily many nodes). The engine
  keeps alive the nodes it holds an id of across updates (pointer targets, find matches, the
  selection, an image document's `<img>`) and the last 4096 (`EDITOR_KEEP`) nodes the `DomEditor`
  created or detached, so an embedder's handle stays usable for a while; older handles read as
  absent. Collection never runs while mutation records are unread.
- The 64 MiB shaping cache and separate block cache check text equality on every hit.
  The mutation log helps eviction. A missed invalidation cannot return stale text.
- `View::pump` and `View::render` do the rendering update on the caller's thread; the waker is
  called from the thread that queued the work and must only schedule a pump.

### URL policy and limits (`lode-net`, phase 6 M3.1, M3.3, M3.4)

Applied by the engine to document navigation (M3.2, M3.3: URL policy and the redirect driver per
hop, sniffing of the final response) and to `<img>` requests (M3.7 part 1, below). Networking is
reachable from `View` only when the embedder passes a `Fetcher` in `ViewServices`; without one
`http(s)` fails with `UnsupportedScheme` and no socket is opened. The library has no HTTP client,
TLS or socket code unless the cargo feature `http-client` of `lode-net` is on (not a default
feature; `lodestone` does not enable it). `lode-shell` compiles it in but builds an `HttpFetcher`
only with `--allow-network` (off by default; the shell then refuses `http(s)` URLs before any
connection). Document redirects: the delegate (`!Send`) is asked about the first URL and, when
redirects led elsewhere, about the final URL after the fetch, so a vetoed redirect target has
already been requested by the fetcher; per hop only URL policy runs (a `ResourcePolicy` for
documents is not consulted, by design).

- Schemes: `Document` allows `http`, `https`, `file`, `data` and `about:blank`; `Style` and
  `Image` allow `http`, `https`, `file` and `data`. Everything else (`javascript:`, `ftp:`,
  `blob:`, other `about:`) is blocked. The image, script and font loaders, the sheet cache
  and the frame loader (an `<iframe>`'s own `src`, or a link or form that targets a frame)
  alone resolve `blob:` URLs, in the document's own store, without `check_request` (see
  `blob:` URLs below).
- Bad ports: `http(s)` URLs to the Fetch Standard "bad ports" list are blocked (default ports
  count, so `http://host:25/` is blocked).
- Non-canonical URLs: a URL whose serialization parses to a different URL (the `url` crate is
  not idempotent for a few `file:` paths with a drive-letter segment, found by `fuzz-libfuzzer`)
  is blocked with `BlockReason::NonCanonicalUrl`, so a request is never made for a URL other
  than the one the page and the embedder see (`policy::is_canonical`).
- Reference resolution: every reference taken from page content (links, `<base href>`, images,
  stylesheets, fonts, iframes, form actions, `Refresh`, favicons, redirect `Location`, cache
  invalidation, CSS `url()`) is resolved through `lode_net::join_url` (CSS through a copy in
  `lode-css`). `url` 2.5.9 fails a `debug_assert!` in `Url::join` for a `file:` base with two or
  more path segments whose last segment is a drive letter (`file:///a/M:`, `file::/s:`) and a
  reference starting with `..` (fuzz-libfuzzer finds); release builds do not panic, but builds with
  debug assertions do, and libFuzzer aborts even on a caught panic. `join_url` therefore never
  calls `Url::join` with such a base for a reference that uses the base path: it resolves against
  the base without its last segment, which is the URL Standard's result (the url crate's own
  answers there keep the drive letter, `x` giving `file:///a/M:x`). Any other panic inside
  `Url::join` is caught and the reference is unparsable.
- Mixed content (answered question 4): on an `https` document an `http` image is upgraded to
  `https` (no fallback to `http` if the upgrade fails), an `http` stylesheet is blocked, a
  top-level navigation is not subresource content. Loopback (`localhost`, `*.localhost`,
  `127.0.0.0/8`, `::1`) is potentially trustworthy and never mixed content.
- `file:`: only the embedder or a `file:` document may request `file:` URLs, whatever the
  delegate says later. `data:` top-level navigation only when the embedder starts it (question 7);
  `data:` subresources are allowed from any document.
- Origins: tuple for `http(s)`, opaque for `data:`, `file:` and `about:blank`. Sites are scheme
  plus registrable domain, by the public suffix list that is built in; `SameSite` and the partitions
  of the HTTP cache go by site, all else by origin.
- CORS (`lode_net::cors`, enforced by the redirect driver for every `Fetcher`): a `cors`-mode request
  (`@font-face`, `<img crossorigin>`, `<link rel=stylesheet crossorigin>`) that is or becomes cross-origin sends
  `Origin` and its response, redirect responses included, must pass the Fetch CORS check (exactly one
  `Access-Control-Allow-Origin`, `*` only without credentials, else the byte-equal origin; with credentials
  `include` also `Access-Control-Allow-Credentials: true`), otherwise the load fails. A cross-origin redirect
  from a cross-origin URL makes later hops send `Origin: null`; a redirect to a URL with credentials fails;
  `same-origin` mode fails cross-origin URLs and hops; a `cors` request without an initiator fails. The
  initiator of a frame document's images, fonts, sheets and frames is the document's real origin, not
  its URL's: a frame with an opaque origin (a `sandbox` without `allow-same-origin`, `data:`, or a
  `srcdoc` / `about:blank` / `blob:` document that inherits an opaque origin) sends `Origin: null`, and
  even a URL of the origin its URL has is cross-origin to it (`*` or `null` must answer, no cookies in
  `same-origin` credentials mode, no `no-cors` image or sheet is origin-clean), and
  `X-Frame-Options: SAMEORIGIN` refuses a frame such a document embeds. Unchanged on purpose: CSP
  `'self'`, mixed content and the referrer still use the document URL (the policy's self-origin, as
  browsers do for sandboxed documents); the scripts of such a frame load
  classic scripts and modules and use `fetch()` and XHR as `Origin: null` when the page in the tab has a
  real origin (D29), but no WebSocket, worker or `blob:` script; and an opaque document's canvas treats every non-`data:` image as tainted, even a
  CORS-approved one (stricter). Credentials
  mode `omit` (and `same-origin` towards another origin) sends and stores no cookies, on top of the cookie
  jar's own third-party policy. The CORS origin and credentials checks cap each value at
  `lode_net::cors::MAX_CORS_VALUE_BYTES` (1024 bytes). Script Fetch also checks preflight
  and exposed headers as described below. A `file:`
  response never passes a CORS-enabled request. Fuzzed by `fuzz_redirects` (mode, credentials and random
  `Access-Control-Allow-*` headers).
- Referrer Policy (`lode_net::referrer`): the default stays `strict-origin-when-cross-origin`. All eight
  policies are supported (the sandbox gives another origin the page's origin at most, whatever the
  policy: [renderer isolation](design/RENDERER_ISOLATION.md#subresources-and-redirects-of-other-origins)), set by the `Referrer-Policy` header, `<meta name=referrer>` (last valid wins,
  legacy keywords mapped), `referrerpolicy` on `<a>`, `<area>`, `<img>`, `<link rel=stylesheet>`,
  the `referrerPolicy` option of `fetch()` and `rel=noreferrer`. Whatever the policy: only `http(s)` documents send a referrer, only to `http(s)`
  targets; credentials and fragments are removed; a value over 4096 bytes (`MAX_REFERRER_BYTES`) is reduced
  to the origin, also under `unsafe-url`. `unsafe-url` and `origin*` may leave an `https` page for an `http`
  target (a downgrade, as the specification allows); `strict-*` and `no-referrer-when-downgrade` do not.
  A stylesheet response can narrow the document policy for imports. When the
  intersection requires an origin-only referrer on same-origin requests and none
  elsewhere, no single keyword represents it and the referrer is omitted.
  A redirect response's `Referrer-Policy` can only narrow the referrer (the next hop's source is the
  referrer sent so far). `Referer` is never taken from the caller's headers: it is on
  `http::IGNORED_HEADERS` and only the computed `FetchRequest::referrer` is sent. Embedder requests
  (address bar, `load_url`), reload and back / forward send none.
- `data:` decoding follows the Fetch "data: URL processor" (forgiving base64, percent-decoding,
  MIME type parser) and rejects bodies over `MAX_DATA_URL_BYTES` while decoding (no intermediate
  buffer beyond the input size). Fuzz target `data_url` in `lode-fuzz`.
- Bodies are read through `take(limit + 1)` in 16 KiB chunks; cancel token and deadline are
  checked before each read. A blocking `read` cannot be interrupted, so transports must apply
  their own read timeout. A `Content-Length` over the limit fails without reading.

- Redirects (`redirect::fetch_with_redirects`): the fetcher never follows them. Per hop the driver
  resolves `Location`, inherits the fragment, accepts only `http(s)` targets (a redirect to `file:`
  is denied for every initiator), re-runs the full URL policy (bad ports, mixed content upgrade or
  block), asks the embedder hook (which can veto), and recomputes `Referer`. At most 20 hops
  (`TooManyRedirects`, which also ends loops). A missing, empty or unparsable `Location` is an error.
  With `FetchLimits::stop_at_redirect`, for a script's `redirect: "manual"`, the first redirect is the
  response; the page sees neither its status nor its headers (`opaqueredirect`).
  The body of a redirect is read, so that its connection can be used again, only when its
  `Content-Length` is at most 16 KiB.
- MIME sniffing (`sniff`, WHATWG subset): `X-Content-Type-Options: nosniff` disables sniffing and
  requires `text/css` for stylesheets and a matching `image/*` type for images (both enforced by the loaders since M3.12); `text/plain` is
  never sniffed as HTML; only the first 1445 bytes are examined; only a missing or unknown type
  is sniffed for documents. Images are decided by signature (PNG, JPEG, GIF, WebP, BMP).
- TLS (`HttpFetcher`, feature `http-client`): rustls with the ring provider and the platform
  verifier (OS trust store). There is no API to disable verification, add roots or accept
  certificates; the test suite includes a self-signed server that must fail. HTTP/1.1 only, no
  proxy (an opt-in cache wrapper exists, see the next item), no client certificates, URL credentials and a caller-supplied `Cookie`
  header are never sent. An `Authorization` header is sent only when a page's own script sets it:
  to its own origin as it is, to another only after a preflight whose
  `Access-Control-Allow-Headers` names it (`*` does not stand for it), and a redirect to another
  origin drops it for the rest of the chain. The engine has no HTTP authentication of its own and
  never adds one. Cookies are off unless the embedder attaches a
  `CookieJar` (see the next item). Timeouts: connect 30 s, read 30 s, total 120 s.
- HTTP memory cache (`lode_net::CachingFetcher`, opt-in; `lode-shell --allow-network` turns it
  on, `--no-cache` off): a private, in-memory RFC 9111 cache around any `Fetcher`, keyed by the
  request's top-level site and the URL without fragment (partitioned like browsers' caches, so
  a page cannot probe from load times or Resource Timing whether another site loaded a resource;
  requests without a top-level URL share one partition), `Vary`-aware, never written to disk, per wrapper (shared between views
  only if the embedder shares the `Arc<HttpCache>`). **Caps:** 8 MiB per stored body (a bigger
  response streams through unstored; only the prefix read so far plus one 16 KiB chunk is held
  while deciding; the body of a `progressive` request is stored when it has been read to its end),
  64 MiB for all entries together (bodies, headers, keys, 128 bytes overhead
  each), 4096 entries, 8 `Vary` variants per URL, 64 KiB of response headers per entry; least
  recently used entries are evicted, and an entry bigger than the total is not stored.
  Buffering a body checks cancellation per chunk and a 120 s deadline. **Policy still applies:**
  URL policy, mixed-content upgrade, `ResourcePolicy`, the delegate and every redirect hop run in
  the engine before `Fetcher::fetch`, and sniffing, status checks and body limits run on the
  response after it, so a cached response is checked like a network one (tested in
  `crates/lodestone/tests/http_cache.rs`). The cache is single-user: responses to requests with
  `Cookie` or `Authorization` are stored (fine for a private cache), the latter only for requests
  with the same `Authorization`, whatever `Vary` says. The cookie jar adds
  `Cookie` below the wrapper, so the cache cannot see it: `Vary: Cookie` responses are not
  stored, and `Set-Cookie` is not kept in entries (a cache hit sets no cookies). A stale entry is
  never served, also not when validation fails; `Range` and conditional requests bypass it.
- Cookies (`lode_net::CookieJar`, opt-in through `HttpFetcher::with_cookie_jar`; `lode-shell
  --cookies`, and always in the parent process of `--isolated --allow-network`): in memory, gone with the process, `clear()` empties it. Persistence is a
  separate opt-in: `CookieJar::save` writes the persistent (expiring) cookies as text and
  `CookieJar::load` reads them back, checking every line again as if it came from
  `Set-Cookie` (size cap, prefixes, `SameSite=None` without `Secure`, the 400-day lifetime,
  the per-domain and total caps); session cookies are never saved. `lode-shell --cookie-file`
  uses them: read at start, written at exit through a temporary
  file created with mode 0600 on Unix and renamed over the old one. The file holds login
  sessions in plain text, like a browser profile. RFC 6265bis parsing and matching (domain, default-path, path, `Secure`, `__Secure-` and
  `__Host-` prefixes, `SameSite`, `HttpOnly`, no CHIPS). `document.cookie` sees only the
  current document URL's visible cookies. Script writes cannot create, replace, expire or
  evict `HttpOnly` cookies. Without a jar, reads are empty and writes are ignored.
  **Third-party cookies are blocked**: a request sends
  and stores cookies only if it is same-site with the top-level document (`top_level_url`, or
  the initiator when that is missing; no context at all counts as a top-level navigation).
  Sites are scheme plus registrable domain, so `www.shop.example` and `login.shop.example` are one,
  as in browsers. A top-level
  navigation started from another site (`Request::initiator`, an opaque one included) withholds
  `SameSite=Strict` cookies, and with an unsafe method (a form `POST`) also `Lax` ones (and
  those without `SameSite`): only `SameSite=None` goes. A frame navigation (a frame's form
  submission included) or any unsafe-method request whose initiator is of another site than
  its URL, or opaque, is third-party whatever the top-level site, so a cross-site or sandboxed
  frame's `POST` to the page's site carries no cookies. Redirect hops are evaluated one by one, so a cross-site hop of a subresource gets
  and sets nothing. `SameSite=None` is accepted only with `Secure` and is also blocked as a
  third-party cookie; a missing `SameSite` is `Lax`. A `Secure` cookie is neither set from nor
  sent over `http:`, and an `http:` response cannot overwrite one. **Public suffixes**: a
  `Domain` attribute is refused if it is an IP address, has a single label, is in the public
  suffix list (both its parts, so also `github.io`; the `psl` crate has it built in, and a new
  release of the crate updates it) or does not domain-match the host; the same holds for saved
  cookies that are read back; a `Domain` equal to the host is
  stored host-only, which is always safe. Caps: 4096 bytes per `Set-Cookie` field value (name,
  value and attributes; larger is ignored), 50 cookies per domain and 3000 in total (the oldest
  are evicted), 64 `Set-Cookie` headers looked at per response (the rest ignored), an 8 KiB
  `Cookie` request header (cookies that do not fit are left out), lifetimes capped at 400 days.
  Tests: unit tests in `lode-net/src/cookies.rs`, local-socket tests in
  `lode-net/tests/cookies.rs`, `lode-shell/tests/cli.rs`.
  `document.hasStorageAccess()` says whether a document has its cookies and storage, and
  `requestStorageAccess()` gives none: where they are blocked it is refused (`NotAllowedError`).
- Decompression (`HttpFetcher`): `gzip`, `deflate` and `br`, streaming, at most 4 stacked layers,
  unknown codings are an error. The decoded size counts against the body limit, so a compression
  bomb stops at the limit (read in 16 KiB chunks, never fully expanded). The brotli window is
  bounded by the decoder (at most 16 MiB).

Limits (constants in `lode_net::limits`; starting values accepted by the owner, answered question 6):

| Limit | Value |
|---|---|
| Document body | 16 MiB (`MAX_DOCUMENT_BYTES`) |
| Stylesheet body | 4 MiB (`MAX_STYLESHEET_BYTES`) |
| Encoded image body | 16 MiB each (`MAX_IMAGE_BYTES`) |
| Encoded web font body / all web fonts of a page | 16 MiB (`MAX_FONT_BYTES`) / 64 MiB (`MAX_FONTS_TOTAL_BYTES`) |
| Subresource bytes per document / requests per document | 128 MiB / 4096 images, 4096 font sources, 1024 style sheets |
| Concurrent fetches | 16 images and 16 fonts per view, 6 per host |
| Decoded image | at most 65535 px per side and 2^25 px, checked from the header |
| Decoded images per document | 512 MiB |
| Redirects | 20 |
| Request body (form `POST` and script requests) | 16 MiB (`MAX_REQUEST_BODY_BYTES`), as a `Blob`, so that a photo can be uploaded |
| Request bodies held by one document | 64 MiB (`MAX_PENDING_BODY_BYTES`) |
| Time | connect 30 s, read 30 s, total 120 s |
| Decoded `data:` body | 16 MiB (`MAX_DATA_URL_BYTES`) |
| `Referer` length | 4096 bytes |
| Body read chunk | 16 KiB (`BODY_CHUNK_BYTES`) |

Web fonts (`@font-face`, `lodestone::fonts`, `lode_css::font_face`, `lode_text::web`) add these caps: at most 2048
`@font-face` rules per stylesheet (`MAX_FONT_FACE_RULES`) and 2048 declared per page (`MAX_DECLARED_FACES`; later ones are
ignored), 16 `src` entries per rule, 256 `unicode-range` ranges (a longer list makes that descriptor invalid), a
`size-adjust` multiplier clamped to 0..=1000%, family and `local()` names up to 256 bytes, at most 1024 source attempts per page (`MAX_SUBRESOURCE_REQUESTS`), 6 font
fetches in flight, 16 MiB per font body and 64 MiB of font data per page, at most 256 registered faces per page
(`MAX_WEB_FACES`), and for WOFF 1.0 at most 64 tables and 64 MiB decoded (`MAX_WEB_FONT_BYTES`, `MAX_WOFF_TABLES`; each
table is inflated under its declared size plus one byte, so a compression bomb stops at the declared limits and a
mismatch is an error). WOFF2 (`lode_text::woff2`, Brotli through `brotli-decompressor`) has the same 64 tables; the
sums of the declared original lengths and of the stream lengths are each capped at 64 MiB before anything is
decompressed, the Brotli output is read under the declared stream size plus one byte and must match it exactly, the
rebuilt `sfnt` (glyf reconstruction included) is capped at 64 MiB, a glyph has at most 16384 points
(`MAX_WOFF2_GLYPH_POINTS`) and a font at most 65535 glyphs (`MAX_WOFF2_GLYPHS`, the 16-bit field); every read of the
seven glyf streams is bounds checked, UIntBase128 and 255UInt16 values are validated as the spec requires, coordinates
that leave 16 bits, reserved bits and versions, and inconsistent `glyf`/`loca`/`hmtx` transforms are errors.
Font collections (`.ttc`/`.otc`, and WOFF2 `ttcf` collections rebuilt into a TTC) are validated before
use: TTC header version 1.0 or 2.0, at most 256 faces (`MAX_COLLECTION_FACES`), every face offset inside the file
on a 4-byte boundary, at most 64 tables per face (`MAX_WOFF_TABLES`), and for WOFF2 at most 64 × 256 directory
entries with in-range unique per-face table indices and the same `glyf`/`loca`/`hmtx` transform checks per face.
Collection output (including per-font directories and padding) is capped at `MAX_WEB_COLLECTION_BYTES` (64 MiB +
512 KiB); table data slots share one 64 MiB budget. Family names of collection faces are read up to 256 characters
for selection. Unusable member faces are skipped. WOFF 1.0 containers with a `ttcf` flavor are refused with
`UnsupportedFormat`. The `lode-fuzz` target `woff2` covers the decoder and `WebFont::parse` covers raw collections. A face is fetched only when a computed style names its family, so declaring many faces costs
nothing until they are used. Fonts are parsed lazily by skrifa; one it rejects, or without a usable character map or
metrics, fails the load and the next `src` entry is tried. The parse of a fetched font runs on a worker thread. Fonts
follow the image policy except mixed content: an `http:` font on an `https:` page is blocked (not upgraded); `file:`
fonts need a `file:` document and `EngineConfig::allow_file_urls`; the resource policy sees destination `Font`. A page's
faces live in its own `FontContext` fork and never reach another page or view.

External stylesheets (`lodestone::stylesheets`, M3.6) add these caps per page: at most 1024 external sheets (links and
imports, every use counted; `MAX_SHEETS_PER_PAGE`), `@import` nesting of at most 8 levels below the `<link>` sheet
(`MAX_IMPORT_DEPTH`), at most 256 `@import` rules kept per sheet (`lode_css::MAX_IMPORTS_PER_SHEET`), 4 MiB per sheet and
128 MiB of sheet text per page, and 2 s (`BLOCKING_TIMEOUT`) both as the total budget of the inline network fetches of
one build in `LoadMode::Immediate` (a sheet past it loads asynchronously) and as the longest the first paint waits for
pending sheets in `Deferred` mode. Asynchronous sheet fetches share the 6-fetch per-view concurrency limit, wait in a
queue bounded by the 1024-sheet cap, run on the fixed worker pool and are cancelled by `stop()`, a new navigation or
dropping the view; each arrival collects the sheets again, so the work per arrival is bounded by the 1024-sheet and
4 MiB caps and arrivals of one pump are coalesced. An import that repeats a URL of its own import chain is skipped, so cycles end. `file:` sheets load
only from a `file:` document with file access enabled, an `http:` sheet on an `https:` page is blocked before any
request, and the embedder's `ResourcePolicy` sees every sheet and every redirect hop of one before it is requested.
Media lists are bound by the `@media` caps (64 queries, 4096 tokens), over which the gate never matches.

`<link rel=preload as=style>` fetches (with scripting on, at most 64 per document,
`sheet_events::MAX_STYLE_PRELOADS`) go through the same loader: the same CSP, mixed content, resource policy, CORS,
MIME type, size and page caps as a `<link rel=stylesheet>`. A preloaded sheet applies nothing. The `load` and `error`
events of links and styles tell a page only whether a sheet loaded, as in other browsers.
`<link rel=preload>` with `as=font`, `script` or `image` (scripting on, a fetcher that keeps responses, at most 64
files per document, 8 at a time, `link_preload.rs`) reads the file into the HTTP cache and nowhere else. Every
request and redirect hop passes the same scheme, mixed-content, CSP and resource-policy checks as the later request,
with the cap of a font or an image (16 MiB); a script that the CSP allows only for its nonce is not preloaded. The
bytes are not decoded or run, and the page learns only `load` or `error`, as from any image.

The redirect limit (M3.3) and the time limits (M3.4, in `HttpFetcher` and the driver) are
enforced in `lode-net`. The image limits are enforced since M3.7 part 1 (next section), and the
subresource totals (1024 URLs, 128 MiB) apply to images and, separately, to stylesheets (1024 sheets, 128 MiB). The concurrency limits wait
for M3.2.

### Images (`lode-image`, phase 6 M3.7 part 1)

- Format sniffing is by content (magic bytes); a MIME type or file name is never trusted.
  BMP uses a bounded scanline decoder for uncompressed 1/4/8/24/32-bit images and RLE4/RLE8.
  It borrows the palette, validates offsets, limits each run to its row and writes one RGBA buffer.
  The reserved byte of 32-bit BI_RGB is ignored. PNG, JPEG, GIF and WebP decode (`image` 0.25 with no default features, D10: `png`, `jpeg`
  (zune-jpeg), `gif` and `webp`).
- SVG images use `lode-svg`. Network images require `image/svg+xml` and the isolated XML
  renderer verifies the root. The document sniffer is unchanged. No DTD, external reference,
  embedded script, event handler, embedded document or network font runs or loads. Only ID
  fragments in that image may resolve. Canvas uses the existing image origin check.
  Limits per SVG are 4 MiB UTF-8, 65536 XML nodes, 16384 elements, 128 attributes per element,
  depth 48, 65536 visits, 4096 expansions, 262144 segment units, 16 KiB of shaped text,
  512 style rules, 128 gradient stops and 32 MiB of repeated attribute and rule work. The
  raster is at most 4096 px per axis and 4194304 pixels. Offscreen layers, masks and the
  pictures of a filter that are in use at the same time have a 32 MiB budget. A separate
  64 Mi-unit budget charges area and path scan work, also for every layer and every pass of a
  filter. A filter has at most 32 primitives, a deviation of 100 px and a radius of 64 px; one
  that would use more than half of the work that is left is not applied.
  A DOCTYPE is taken out before the XML parser, which accepts none. Of its declarations only
  entities of plain text count (no markup, no reference in them, at most 64 and 1 KiB each); their
  text is put in once, and what comes out is at most 4 MiB. An external DTD or entity is never
  asked for.
  The file is drawn again for each size it is shown at, with the same limits per drawing. An
  image keeps at most 8 such rasters and 16 MiB of them, and has 2^31 units of work for all of
  them; after that its last or natural raster is scaled.
  An `<image>` in a file shows a PNG, JPEG, GIF or WebP picture of a `data:` URL, and nothing
  else: no file and no address is asked for, and no SVG goes into another that way. The pictures
  of one drawing have 64 MiB decoded, within the limits for images. In an inline `<svg>` it shows
  what the page's image loader gives, under the same policies, request count and decoded bytes
  as an `<img>`.
  Stricter caller limits on input, dimensions, pixels and buffer allocation take precedence.
- Per image (`lode_image::ImageLimits`, defaults from `lode_net::limits`): at most 16 MiB of encoded
  bytes (checked before a decoder exists), 16384 px per side and 2^25 px (checked from the
  **header** before any pixel buffer is allocated: a PNG claiming 100000 x 100000 fails without
  allocating) and 768 MiB of decoder allocation (`max_alloc`, passed to the decoder as well). A
  decoder error, truncated or corrupt data is an `ImageError`, never a panic; the `image_decode`
  fuzz target and tests with truncated files cover it. An animated GIF decodes its first frame
  only, so an animation cannot multiply the memory.
- `image-orientation: none` on an `<img>` makes layout use the pixels as stored in the file:
  `lode_image::DecodedImage::stored` permutes the decoded pixels back on the first call (one
  buffer of at most 2^25 px, 128 MiB) and keeps it in a `OnceLock` on the decoded image, so
  every element that shows the same URL shares the one buffer and the cost does not grow with the
  number of elements. A page that never uses `none` allocates nothing extra, and the permutation
  is a single pass over the pixels (already capped by the decode limits), not a per-draw cost.
- Per page (`lodestone::images`): `<img>` URLs are looked up once each (a resource map keyed by URL
  without fragment; a failure is remembered). At most 4096 distinct URLs, 128 MiB of encoded
  bytes and 512 MiB of decoded pixels per page: the pixels left in that budget become the
  `max_pixels` of the next decode, so a later image that does not fit is a broken image. When a page
  has used half of one of the three, images that nothing shows are given up, the oldest first, and
  what they took is given back. Decoding is synchronous during the page build, so a hostile page can make the load
  take as long as decoding 512 MiB of pixels; moving it off-thread is part of the async work.
- Mutations: an `<img>` inserted or given a new `src` by `View::mutate` loads at the next
  rendering update through the same path and counts against the same per-page totals. The caps bound
  what a page holds at a time. Over its life it can load more, as with `fetch()`: at most
  `MAX_CONCURRENT_FETCHES_PER_VIEW` at once. The sync is a linear walk of the document, once per
  update that has child-list or `src` mutations. No new cap was added.
- Smoothing: an image shown at under half size is reduced by a 2x2 box filter per level (at most
  12 levels) at each draw; the temporary is smaller than the image and the work is linear in its
  pixels (already capped by the decoder limits). There is no cache.
- Policy: every image request goes through `lode_net::policy::check_request` with destination
  `Image` and the document as initiator. `file:` images load only from a `file:` document **and**
  when `EngineConfig::allow_file_urls` is on (a web page, or `load_html` with a `file:` base URL
  while file access is off, cannot read local files through an image). `data:` images are decoded
  with the 16 MiB body limit. `http(s)` images are fetched asynchronously (below).
- `http(s)` images (M3.7 part 2): the fetch and the decode run on the engine's worker pool, never on
  the embedder thread. The first URL goes through `check_request` (an `http:` image on an `https:`
  page is upgraded to `https:` before any request; if the upgraded load fails the image stays
  broken), then the embedder's `ResourcePolicy` (on the worker; every redirect hop is asked
  again, and a block is reported as `ResourceBlocked` with destination `Image`), then
  `fetch_with_redirects` (20 hops, per-hop URL policy, 120 s total, cancel token). `data:` and
  `file:` images are asked of the `ResourcePolicy` too, on the embedder thread. The body is read
  under 16 MiB and decoded under the image limits above; the type is sniffed from the bytes, the
  `Content-Type` is not trusted, a non-2xx status is a broken image. Caps added: **at most 6 image
  fetches in flight per view** (`MAX_CONCURRENT_FETCHES_PER_VIEW`; the pool runs 4 at a time and
  holds 16 queued jobs; a submit the full queue refuses waits and is retried, see the worker pool
paragraph below); further URLs wait in a queue of
  at most 4096 (the per-page URL cap counts pending URLs). The per-page encoded (128 MiB) and
  decoded (512 MiB) budgets are checked when a result arrives (parallel fetches may each read up
  to 16 MiB before the check, so at most 16 x 16 MiB of transient encoded data and what the decoders
  allocate (<= 768 MiB each at the extreme, bounded by the pixel limit) exist at once); an image
  that does not fit is broken. A new document cancels the old page's fetches (cancel token, queue
  dropped, results of an old page ignored by generation), so a page cannot use up the next page's
  budget. A hostile server can keep an image pending for 120 s, which delays `LoadFinished`
  (it waits for images) but never `pump()`.
- Image documents (`lodestone::image_document`): a document response whose type is `image/png`,
  `jpeg`, `gif`, `webp` or `bmp` (declared, or sniffed from the signature when the type is missing or
  generic) renders as a synthetic document. SVG stays `NotRenderable`. The body is decoded
  once, on the embedder thread when the navigation commits (like `data:` and `file:` images), under
  the same limits as an `<img>` (16 MiB encoded, 16384 px per side, 2^25 px; the document fetch is
  also bounded by `max_document_bytes`), and handed to the page's image map under the document URL:
  no second request is made, also when the decode failed (a broken image with its `alt` text). The
  document is built as escaped HTML text (name and URL escaped as text and attribute values) with
  no script, no `<link>`, no `@import` and no URL besides the one `<img src>`, so a hostile URL or
  file name cannot inject markup or cause a request. The click toggle only sets or removes one
  class on that `<img>` through the DOM mutation API. No new cap was added.
- Paint: an image is a pattern over the content box, so its work is bounded by the box area,
  clipped to the surface. A replaced element's size comes from its image (or for `<canvas>` and
  `<video>`, from the `width` / `height` attributes parsed with the bounded non-negative integer
  rules, default 300 x 150) and the style, clamped to the layout coordinate bound like every other
  length.

Planned, for the phases that need them:

- Enforce opaque origin checks for all remaining subresource types. A `load_html`
  document has an opaque origin regardless of its base URL, but the top-level page's own
  image, sheet, font and favicon requests still use its base URL's origin as initiator. Its
  `<iframe>` requests already carry its opaque origin: they are cross-site for cookies and
  `X-Frame-Options: SAMEORIGIN` refuses them even from its base URL's origin; its frames'
  subresources use their own real origin (see CORS above).
- Permission decisions are delegated to the embedder through `EmbedderDelegate::permission_request`
  (phase 6): see "Editing, data transfer and host permissions".
- Full private browsing support, including the embedder transport, HTTP cache and cookie jar.
- Script isolation (phase 7)
- Process isolation, evaluated in phases 6 to 8

### Content Security Policy (`lode-net::csp`, `lodestone::csp`)

The page's policy is the `Content-Security-Policy` header fields of its response plus its
`<meta http-equiv="Content-Security-Policy">` elements (a child of `<head>`, not inside a
`<template>`); `file:` and embedder-loaded (`load_html`) pages have no header policy, the meta one
applies. Every policy must allow. Enforced: `default-src`, `style-src`, `style-src-elem`,
`style-src-attr`, `img-src`, `font-src`, `frame-src` and `child-src` for stylesheets, images (including CSS images and the
favicon URLs offered to the embedder), fonts and `<iframe>` documents, and inline styles (`'unsafe-inline'`,
`'nonce-...'` for `<style>`; a blocked `<style>` is not parsed, blocked `style` attributes are
ignored by the cascade). Declarations a script sets through `element.style` are not restricted
(CSP 3 §8.3): the attribute they are written to is marked (`Attribute::from_cssom`). The text of a
blocked attribute is not among the element's declarations, so a script that sets one property does
not bring the others in, and `setAttribute` takes the mark away. Markup and clones of blocked
elements never get it. Classic scripts, handler attributes and dynamic compilation follow
`script-src-elem`, `script-src-attr` and `script-src` with `default-src` fallback. See “Scripting in
`lodestone`” below. The check runs before the embedder's `ResourcePolicy` and
before every request, for `data:` and `file:` loads too, and on every redirect hop (the final URL
is the last hop); a blocked load makes no request. Report-only headers monitor styles,
images, fonts and Fetch requests in the page. Up to 16 resource policies are stored
separately from enforced policies and share the existing queue of 64 reports.
Unsupported features include network reporting, `'unsafe-hashes'` for `style` attributes (they stay refused; a
hash source does allow the `<style>` element whose text has that digest), `nonce` on `<link>`, `upgrade-insecure-requests`
(recognised, not applied). A `<meta>` policy applies to the whole document.

Caps (an input over a cap is replaced by a policy that blocks everything the parser knows, never
by a truncated, weaker one):

- 16 KiB per header field or `<meta content>` value.
- 16 policies per document (headers and meta together); the 17th and later become one block-all
  policy.
- 32 directive names per policy (unknown ones count).
- 64 source expressions per directive, 1 KiB per token.
- Matching is linear in the source count; no regular expressions, no recursion. Nonce and path
  comparisons are exact after percent-decoding.

`lode-fuzz csp` checks that any input parses and matches without a panic and that `'none'` as the
first directive never allows.

#### Trusted Types (`lode-net::csp`, `lode_js::dom::trusted`, `lodestone::csp`)

The core parses `trusted-types` (policy names per the spec grammar, `*`, `'none'`,
`'allow-duplicates'`; an empty value or `'none'` alone allows no policy, `'none'` beside a name is
ignored, a token outside the grammar allows nothing) and `require-trusted-types-for` (only
`'script'`, ASCII case-insensitive) from header and `<meta>` policies, the first of each per
policy. The rules live beside the load checks (`Csp::trusted_types`), so a policy that has only
these directives still counts, and they survive `extend` and `retain_constraints` (removing a
`<meta>` does not lift them). `Content-Security-Policy-Report-Only` headers are now read for these
two directives as well. Their violations are reported in the page with the `report` disposition and
they refuse nothing themselves (nothing is sent; `report-uri` stays unsent). As the spec says, a
report-only requirement still runs the page's default policy at a sink: its conversion is used
and its exception propagates, as under an enforced one (page code either way). Decisions: `requires_trusted_types`,
`trusted_types_sink_violations`, `trusted_types_policy_violations(name, created)`; every policy
with a directive must allow.

Enforcement only adds refusals. Without a requirement every sink converts its argument as before.
With an enforced `require-trusted-types-for 'script'`, a plain string is a `TypeError` at
`innerHTML`, `outerHTML`, `insertAdjacentHTML`, `setHTMLUnsafe`, `DOMParser.parseFromString`,
`Document.parseHTMLUnsafe`, `HTMLScriptElement.text`, `textContent` of an HTML `<script>`, and
`HTMLScriptElement.src`, and at `setAttribute` of an event handler content attribute (`on*`, any
case, any element: `TrustedScript`, sink `Element on...`) or of an HTML `<iframe>`'s `srcdoc`
(`TrustedHTML`, sink `HTMLIFrameElement srcdoc`), checked before the attribute changes, unless
the default policy converts it (its exceptions propagate; null or
undefined is a refusal). String timer handlers are checked as script sinks and then refused as
before (they are never compiled). `eval` and `Function` are checked after `'unsafe-eval'`, so a
`TrustedScript` never lifts that refusal, and a trusted script URL is still loaded only if
`script-src` allows it (the loader's check is unchanged). A script-inserted `<script>` runs only
if its `src` or text is a trusted value made in this context (by a policy, or a default-policy
conversion at the `HTMLScriptElement` `src` or text sink; a conversion at another sink, such as a
string timer, is trusted for that sink alone and never for compilation), whatever path set it
(`setAttribute`, appended text nodes); the default policy is not called there (fail closed). The
same holds for a parser-inserted `<script>` that another script changed between the parser
finishing it and its preparation (an async script in that window, or an earlier script of a frame,
whose document is parsed whole first): the host keeps the text and `src` the parser made (the
script text slot, `ScriptHost::parsed_sources`) and refuses a changed one that is not trusted.
The policy is refreshed (including `<meta>` policies parsed since) before every script runs,
async and module scripts included. Trusted values are brand-checked through a frozen record
the lazy binding hands to Rust at install; page code cannot forge or reach it.

`eval(trustedScript)` compiles the data of the value (HostGetCodeForEval) after the
`'unsafe-eval'` check and the size limits, which it cannot lift; that compilation alone is
trusted. Any other object is returned unevaluated.

Deviations: the engine's compilation hook sees strings, not the arguments of `Function`, so its
compilation (and a script-inserted script) is trusted when its source equals trusted data made in
this context: a string equal to code a policy already approved passes. `document.write` and `writeln` are HTML sinks
("Document write"), and `innerText` of a script element is the script sink its `textContent` is.
Writes to attached attributes through `Attr.value`, `Node.nodeValue` and
`Node.textContent` use the same sink check as `setAttribute` before updating the DOM.
After value conversion and any default policy callback the engine checks the original
attribute's identity again. A detached write can only update the detached value.
`setAttributeNode` (and `setNamedItem`) puts a detached Attr's value through the same sink
check, checks again afterwards that the Attr is still detached, and refuses an Attr in use by
another element (`InUseAttributeError`) or a namespaced one (`NotSupportedError`).
`createAttribute` names pass the `setAttribute` name check.
`toggleAttribute` can only set an empty value. `setAttribute('src')` on a script is checked when the script is
prepared, not when it is set. `Function` without parameters reaches
the default policy as `eval` with its body. Reports carry a sample (sink name and 40 characters,
or 40 characters of a policy name) only if the policy's script source list has
`'report-sample'` and the caller is the page's: a page location is in effect and every script
frame on the stack is the page's (so not when page script calls a muted script's function that
sets the sink). `emptyScript` counts as trusted
data once the binding is installed. `createHTMLDocument` parses engine markup through a private
hook, never through the sink.

Caps: 64 names (or keywords) per `trusted-types` directive and 256 bytes per name (over either,
no policy may be created); a `require-trusted-types-for` value over 64 tokens or with a token over
1 KiB requires. A value or policy over the general caps (16 KiB, 16 policies, 32 directives) is a
block-all policy, which now also requires Trusted Types and allows no policy name. Report-only
rules: 16 per document, more are dropped. A context remembers 64 created policy names (past that
every name counts as a duplicate), and the newest 64 `TrustedScript` and 64 `TrustedScriptURL`
values of at most 1 MiB (UTF-16 units) each type in all; a forgotten value only makes a later
check fail. Violations share the in-page queue of 64 reports. `lode-fuzz csp` checks that a
leading `require-trusted-types-for 'script'` or `trusted-types 'none'` holds whatever follows and
that report-only policies never require or refuse.

### Nested documents: `<iframe>` (`lodestone::frames`, `lode-net`)

An `<iframe>` document is untrusted input like any page. It goes through the same URL policy as
other loads (`check_request` with `Destination::Frame`: scheme allowlist, bad ports, `file:` only
from a `file:` document, blockable mixed content, canonical URLs; `data:` and `about:blank` are
allowed, `about:srcdoc`, `javascript:` and the rest are not; a `blob:` URL skips it and
resolves only in the store of the embedding document, or of the document whose link or form
navigated the frame, see "`blob:` URLs"), then the page's CSP (`frame-src`,
else `child-src`, else `default-src`, run by the wrapped `ResourcePolicy`, so it also covers every
redirect hop) and the embedder's `ResourcePolicy` (asked with `Destination::Frame`). A blocked
load makes no request. A `srcdoc` or `about:blank` frame keeps its parent's URL for policy checks,
its CSP and its Referrer Policy (it cannot widen them; its own `<meta>` policies only add), so a
`srcdoc` cannot reach `file:` from an `https:` page. `X-Frame-Options` `DENY` and `SAMEORIGIN` are
honoured unless the response has a `frame-ancestors` directive, which then supersedes them (CSP 3
section 6.4.2). Only an enforced response header supplies `frame-ancestors`. A `<meta>`
directive or report-only policy cannot override `X-Frame-Options`. Each list must allow
every embedding document's real origin. A `srcdoc` or `about:blank` document normally
inherits its parent's origin. The framed document supplies the origin for `'self'`.
A source with a path cannot match an origin.

A sandbox without `allow-same-origin`, a `data:` or `load_html` document, or a descendant
that inherits an opaque origin serializes its origin as `null`. That is no URL and matches
no `frame-ancestors` source, including `*`, `'self'`, schemes and hosts. This agrees with
Chromium 156. Without an enforced ancestor list, `SAMEORIGIN` requires the final response
to match **every** embedding document's origin, including scheme, host and port.
An opaque or foreign ancestor blocks even above a same-origin network frame. The request keeps the immediate parent's actual
origin as initiator. An opaque ancestor alone does not restrict embedding in the absence
of either policy. A blocked frame makes its request (the policy is in the response), stays
unparsed and produces `ResourceBlocked`.

A header over the size cap, a policy with too many directives and a directive with
too many sources all fail closed (`'none'`), and the 17th and later policies of a response
count as one `'none'` list. `data:`, `file:` and `srcdoc` frames have no response headers and no
ancestor check. The frame's own
subresources (stylesheets, images, `@font-face` fonts) are checked against the frame's CSP and the
same embedder policy as the page's, with the frame's URL as the document URL (a frame's request
has the page as its top-level URL); they are fetched by the page's image and font loaders on the
worker pool, so the page's per-view concurrency limit, request cap, byte caps and cancellation
(`stop`, a page that goes away) apply to them as to the page's own. A frame's `@font-face`
faces are registered in a context of their own: they are never matched by another document's
text, and the page's context only resolves their ids to paint the frame (191 live frame
contexts at most; one more accepts no face). Caps: every frame document has its own declared-face
cap (256) and request cap (1024), so the total work of a page is bounded by the 64-frame cap
times those, and by the shared worker pool. Every restyle of a frame document (after its
script changed it, a CSSOM edit of one of its link sheets, a pointer or focus change, a
resize) loads the images of inserted or changed `<img>` elements under the same rules (the
frame's CSP, the embedder's policy, the frame's caps and its own `blob:` store); before, a
frame loaded only the images present at its build.
Frame scripts (`lodestone::frame_script`, decisions D18 and D33). A frame document with scripting gets
its own script context, event loop, module map and script loaders. The contexts of documents with the
same origin value (`lode_net::Origin`, as the host computed it, never compared by URL) are realms of
one engine and use each other's objects; HTML makes them one agent. Documents of different origins are
in different engines, an engine refuses the objects of another, and no context has a handle on the
document of another engine. A document with an opaque origin (a `sandbox` without
`allow-same-origin`, `data:`) shares with nobody, not even a `srcdoc` frame of its own. A page
that frames its own origin with both `allow-scripts` and `allow-same-origin` gives the sandbox away, as
in every browser: such a frame can run code of the page. What script holds of a frame's window is
looked up at each access (`lode_js::dom::windows::names`): once the frame shows another origin, a
reference taken before gives the stub below; objects taken out of the old document reach that
document only, which has no layout and no window any more. Another window of another origin
(`parent`, `top`, `iframe.contentWindow`, `event.source`) is a stub with a `null` prototype, made in
the caller's own realm, that holds only the host's window id (`lode_js::dom::windows::stub`). It has the
members HTML gives a cross-origin window: `window`, `self`, `frames`, `location`, `close`, `closed`,
`focus`, `blur`, `length`, `top`, `opener` (`null`), `parent`, `postMessage`, and the windows of its frames
by index and by the `name` of the `iframe`, which any page can read in a browser too. `close`, `focus` and
`blur` do nothing. Its location can be set and has `replace`. Everything else, reads and writes alike,
throws `SecurityError`; only a window that is closed, blank or of the caller's own origin says
`undefined`. `contentDocument` and `frameElement` are `null`. The exception is a frame that has loaded nothing and runs no scripts (`sandbox="allow-same-origin"`, decision D31): its `document` is an
inert one in the caller's own context, and what the page writes there reaches the frame as text, loaded like
a `srcdoc` under the page's CSP and origin (64 documents a frame, 64 frames a page).
`postMessage` copies the message as plain data (no functions or DOM nodes; an accessor is read once;
16 MiB and 262,144 properties, else `DataCloneError` or `QuotaExceededError`), and the host
(`lodestone::windows`) queues it; `View::pump` delivers it as a `message` event, never inside
another script. The `targetOrigin` is checked at delivery against the target document's origin
value as the host computed it (a URL's origin, `/` for the sender's own, `*` for any; an opaque
target matches `*`, and `/` only from a sender with that very opaque origin: itself, or a
`srcdoc` / `about:blank` document of an opaque page, which inherits it), and `event.origin` is the sender's origin value (`"null"` when opaque),
never one derived from a document URL. A frame has its window from the moment its element is in the document, and
keeps it while its documents come and go; what was on its way to one document never reaches the
next. Messages to a window that is gone (its frame removed) or has no document, that runs no scripts, or that fail the check are dropped. Caps: 4096
queued messages and iframe `load` events per view (more are dropped), 64 delivered per pump and
the 16 ms frame budget (at least one). The `<iframe>` element gets a `load` event when its
document has loaded (once, after the frame document's own `load`). The frame waits for
its scripts, sheets, images and fonts to settle, and for the `load` events of the frames in it. The rendering update discovers links and
images inserted by scripts, imports, background images and newly used fonts under the
current base URL and policy. A sheet arrival or script change can leave every queue empty
until that update, so the pump checks again after it. A newly ready load gets a turn before
the next timer, even if a timer changes the DOM on every turn. Frames without scripting
also delay their parent's iframe event until their own resources settle.
A failed or blocked in-process HTTP(S) iframe `src` also queues a single element `load`
without an error reason or access to a document.
If a page removes or retargets an iframe during a pump, the outgoing subtree skips
script turns, queued message delivery and transition ticks before synchronisation.
The page's own
`load` and `LoadFinished` already waited for a link a parser-run script or a
`DOMContentLoaded` listener inserts and for `@import`s, since its rendering update (which
collects its sheets) runs before `pump` decides them. A page with nothing pending fires `load`
at its commit, before a 0 ms timer runs (HTML allows this order), so a link such a timer inserts
does not hold it. Not checked: a link a page idle callback (`requestIdleCallback`) inserts in
the pump whose arrivals settle the page's last subresource (no rendering update runs between
`idle_scripts` and the check). A pending sheet holds the frame's `load` event, and with it
the page's `LoadFinished` (frame sheets count in `pending_subresources`), until it arrives,
fails or is given up: at most the fetch's `lode_net::limits::TOTAL_TIMEOUT` (120 s) after it
started, plus the pool-refusal deadline (10 s) if the full worker queue held it back first;
`View::stop` gives it up at once.
The frame's script services use the frame's own origin: the response URL's for `http(s)`, the
owner's origin value (never one recomputed from a URL) for `srcdoc`, `about:blank` and `blob:`, a fresh
opaque origin for `data:` and for a `sandbox` without `allow-same-origin`. A `srcdoc` frame of a
page loaded with `load_html` (opaque) is therefore opaque too, and neither the page nor
any opaque frame in it gets `fetch()`, external classic scripts or modules. An opaque frame of a page
from the web gets them as a stranger: every server, its own included, sees `Origin: null`, or no
`Origin` for a classic script, and must answer `*` or `null` for what a script may read (D29). Scripts, `fetch()` and modules follow the
frame's own CSP (header and `<meta>`, or the parent's for `srcdoc`, `about:blank` and `blob:`), and the
embedder's `ResourcePolicy`. The parent's policy is the one in force when the frame is created
(`csp::InForce`): its policy when it was built, plus every `<meta>` policy seen among the
children of its `<head>` since (one a script inserted after the build, even in the same task)
and what its scripts were checked under. It only gets stricter: a `<meta>` policy that was
removed again is kept once a rendering update or a script check saw it (one inserted and
removed in the same task with no script check in between is never seen). The parent's own
subresource loads (images, sheets, fonts) and `frame-src` checks use the same policy in force:
its wrapped resource policy reads it from a shared cell that is swapped when a `<meta>` makes it
stricter, so a check made after the swap uses it (a load the next rendering update starts, a
queued load a worker checks late, a redirect hop; a request already sent is not stopped). An image
already decoded, or being fetched, for the same URL is shown for a new use (an `<img>` that
chooses it, a background first looked up, a new `<video poster>`) only if the policy in force
still allows what the fetch was checked on: the URL after a mixed-content upgrade, then each
redirect hop it followed (as a redirect). An `<img>` refused while the fetch is in flight does
not get the image when it arrives; a revoked `blob:` URL gives a new use nothing. What is
already shown stays. Inline `<style>`, `style` attributes and `form-action` still
follow the build-time policy. `sandbox` without `allow-scripts` runs nothing; nested frames inherit
the flags. A link in a sandboxed frame (HTML "allowed by sandboxing to navigate") navigates only
the frame itself or a descendant; `_top`, and `_parent` of a frame of the page, need
`allow-top-navigation` or `allow-top-navigation-by-user-activation` (a click is a user
activation); `_parent` of a nested frame and the name of any other frame do nothing; `_blank`
and Ctrl, Meta or middle clicks ask for a new view only with both `allow-popups` and
`allow-popups-to-escape-sandbox`, because `OpenInNewViewRequested` carries no sandbox flags and
the view the embedder opens would not be sandboxed (fail closed). Every sandbox on the way must
allow a token. A named target of any frame link (sandboxed or not) is followed only to a frame
the link's document is familiar with: the frame itself, an ancestor or descendant, or a frame
whose current document is same-origin with the link's (opaque origins match only themselves); a
name that finds any other frame does nothing, so a cross-origin frame (an ad) cannot replace
another frame of the page by name. An ancestor frame (by `_parent` or by name; the view keeps
the `_top` rules above) is navigated only from a document same-origin with it (stricter than
Chrome's `CanNavigate`, which also accepts a same-origin ancestor of that frame), so a cross-origin frame cannot replace the frame that embeds it either. A sandboxed frame submits forms only with `allow-forms`
(inherited like the other tokens; without it a click or key on a submit button validates
nothing and fires no `submit` event, a script's `requestSubmit()` fires its own event in the
frame's realm but sends nothing, and `FormSubmissionBlocked` reports `Sandboxed`), and its submissions follow the link rules above
for their target (see Part 3 of the form controls). The CSP `sandbox` directive is not honoured. A frame document that is
same-origin with the page and with every frame between them shares the page's `localStorage`,
`sessionStorage`, IndexedDB and `document.cookie`, as in any browser; it could read them through the
page as well. A frame of another origin, or inside such a frame (even of the page's own origin), has
storage and databases apart from these, by its origin. They are in memory and end with the page
(D25), so that no site finds a reader again in the frames of another. It has `document.cookie` only
when the page and every frame between them are of its site. A frame without a tuple origin, or
sandboxed without `allow-same-origin`, has neither.
A change to storage that documents of one view share is told to the others by a `storage` event, queued
like a message, with the address of the document that made it; views (tabs) do not tell each other. A frame's requests (document, sheets, images, fonts, scripts, modules, `fetch()`)
carry the top-level page's URL, so the third-party cookie rule applies to them: a frame of another
site sends and stores no cookies, even towards its own site. The navigations a frame script asks
for (`location`, `link.click()`, `form.submit()`, `requestSubmit()`; the last one counts) are
carried out by the view at the next pump, under the rules of the frame's links and forms and
through every check of a frame navigation, as without user activation: the view only from a
sandboxed frame with plain `allow-top-navigation`, or from an unsandboxed frame that is same-origin
with the page or that the user has used (D28: put the focus in it with a press or Tab, and pressed or
typed there; a key that lands there because a script took the focus does not count), never a new view,
and no download. `top.location` and `parent.location` can be set under the same rules. `location` set to a `javascript:` URL throws, and a frame has no history to go back in.
Frame scripts never run inside a page script: a frame built during a forced layout runs its
scripts at the next `View::pump`. A script a frame inserts later (from a timer, a listener or a
promise job) is prepared after that run or event in the frame, with the page's checks (CSP and
nonces, Trusted Types, SRI and `crossorigin`, `blob:` from the frame's own store, module CORS and
MIME) under the frame's own policy. Caps: 16 frame documents per page run scripts (later ones
render without); each frame context has the per-document limits of a page (by default 1000
scripts, 4 MiB of source, 5 s of script time while loading, the 1 s per-task deadline, the
microtask and console caps; `ScriptLimits` sets them), counted on its own, so a page with frames can use at most 17 times those. A runaway frame
script ends scripting for that frame only. Removing or replacing a frame, `View::stop` and a page
that goes away cancel the frame's script, module and `fetch()` requests. The contexts share one
process and one thread with the page: this is isolation of script-visible state, not a security
boundary against an engine bug.
Input in frames (`lodestone::dom_events`). A pointer event whose point is inside an `<iframe>`'s
content box is dispatched only in the context of the innermost frame document under it, and a
key event only in the context of the document that has the focus; the page and every enclosing
frame get no event for it (the `<iframe>` element neither), so a parent never learns where or
when the user clicks or types in a frame of another origin, and a frame never sees the page's
input. The coordinates a frame sees are in its own viewport (`screenX`/`screenY` equal
`clientX`/`clientY`): it learns nothing of where it sits in the page. `blur`/`focus` go to each
document's own context and carry a `relatedTarget` only within one document, so no node id of
one document is handed to another context. A frame without a script context (scripting off,
`sandbox` without `allow-scripts`, past the 16-frame cap, its scripts not started yet or ended)
receives no script events. Native controls still work with scripting disabled. While the
frame's scripts are waiting to start, cancelable edits and submissions wait for a new input.
Event dispatch runs outside the page's script lease. Each event in the fixed sequence of
input and focus events runs under the receiving context's deadline.
The press and its `click` must be in the same document (the press records the iframe path), and
while a button is down only the document that got the `mousedown` receives `mousemove` and the
`mouseup`, so a press in one document dragged or released over another tells that one nothing
(not even a `buttons` bit); a node that is gone ends the dispatch. Frame link activation after a `click` goes through the frame
navigation rules (a frame navigates itself or a named frame, `_top` goes through the delegate as
a page link click), never a script navigation. Descending into frames for hit testing and
dispatch follows the frame document tree, which `MAX_FRAME_DEPTH` (8) bounds.

Frame input review (`ferrite-security`, checks applicable to the engine). Untrusted
frame documents can change their own form state. Keyboard scrolling and editing use
the same document path as key dispatch, even when only the document has focus. A
canceled keydown suppresses its text even on a scriptless parent. Host-supplied paste
uses the existing 524,288-byte limit and never passes through the parent's clipboard
handler. The engine neither reads nor writes the system clipboard here. The control
limit remains 524,288 characters. After `beforeinput` the default edit checks attachment,
focus, control type and editability again. Only that frame sees the input and change
events. No frame node becomes a page handle. Reset acts on the owning document.
Submission still uses the sandbox, CSP, destination and user activation checks below.
No privileged scheme, new host command, persistent state or permission is involved.
See `iframe_input.rs`, `form_frames.rs` and `iframes_resources.rs`.

User activation across frames (`lodestone::windows`, HTML "activation notification" and "consume
user activation"). Transient and sticky activation are kept per window in the view's window tree,
not per context. A primary mouse or pen `pointerdown`, a touch `pointerup` (so starting a scroll
or swipe is not a gesture) or a non-shortcut `keydown` that is not an autorepeat, dispatched in a
document's context (compatibility mouse events and `click` never renew it, a synthetic event
never notifies), stamps that window, every ancestor window whatever its origin, and
every descendant window whose origin is same origin with the document's. A cross-origin child, a
`sandbox` child without `allow-same-origin` (a fresh opaque origin) and a sibling are never
activated by it. An opaque origin is same origin with nothing here, not even an inherited copy of
itself (stricter than the standard, which treats an `about:srcdoc` child of an opaque document as
same origin). `navigator.userActivation` reads the window's own state; transient activation lasts
five seconds of monotonic time. An API that needs it (clipboard writes, fullscreen, pointer lock,
sharing, notification permission, vibration, speech, gamepad haptics, pickers) consumes it in
every window of the top-level window's tree, every origin included, so one gesture unlocks at most
one such call anywhere in the tree. A window that is gone, or a frame of a replaced page, activates
and consumes nothing. Decision: a gesture inside a frame, also a cross-origin or opaque one, gives
its ancestors (up to the top-level page) transient activation, as the standard and browsers do.
This is a behaviour change: before, a click in a cross-origin frame let only that frame pass
the activation gate; now its ancestors (the top-level page included) pass it too. It widens the
gate to what HTML allows and no further: the gesture is real input the user gave inside the
page's area, it is spent by the first use anywhere in the tree, and every grant still goes through
the requesting window's own origin, budget and flags (`View::set_permission_handler` sees the page's
origin for a page request, the frame's for a frame request; opaque contexts are still refused
without asking, fullscreen still needs `allowfullscreen` on every embedding iframe). A frame cannot
spend its parent's activation for a host grant unless the gesture also activated the frame (the
frame is an ancestor or a same-origin descendant of the document that received it; a same-origin
sibling is not activated). Stricter than the
standard: the page's `beforeunload` confirmation still needs a gesture dispatched in the page
itself (a frame's gesture does not unlock it), and a frame without a script context (scripting
off, `sandbox` without `allow-scripts`, past the 16-frame cap, scripts not started, ended by a
runaway) notifies nothing, so a click in it activates no ancestor. The same holds for a page whose
context was never created (no `<script>` and no `on*` attribute): a gesture in it activates none
of its frames. Both fail closed.

A frame's scroll containers and sticky boxes add no unbounded work: `scroll_containers` and
`has_sticky` are one linear pass over the frame's layout tree, each offset is clamped to its
scrollable overflow area, and a wheel descends at most the 8 nesting levels and walks each
document's ancestor chain once (at most 64 frames per page), so its cost is bounded by the
layout and depth caps above. A pointer or focus state change restyles and lays out the affected
frame's document once, at the next rendering update, and a press clears the focus of at most the
64 frames of the page (one linear walk each): the work is bounded by the same caps and by the
document size limit, and the frame tree is walked iteratively (no recursion on DOM depth).

Frame navigation (part 2). A click on an `<a href>` inside a frame follows only `http`, `https` and
`file` URLs (`data:`, `about:` and `mailto:` links do nothing, as on the page; for `javascript:`
see "Links and windows from script"). The `target` picks what navigates: none, `_self` or an unknown name the frame
itself; `_parent` the enclosing frame (the view for a frame of the page); `_top` the view, through
the same path as a click on the page's own link (the delegate decides, history and referrer as for
the page); `_blank`, Ctrl, Meta and a middle click only emit `OpenInNewViewRequested`; another name
an `<iframe name>` of the same page (searched in tree order inside this page's frame tree only: a
link can never reach a frame of another view, and an unknown name never opens a window). A frame
navigation sets the iframe's source and loads it through exactly the code of a first load: URL
policy, CSP `frame-src` / `child-src` of the document that embeds the frame, the embedder's
policy on the URL and every hop, `X-Frame-Options` against the embedding document's origin, the
recursion guard, the depth and count caps, the size limit. It never asks the delegate and never
changes the view's URL or history (frame history is not supported). The referrer is the link's
document and its `referrerpolicy` (none for `rel=noreferrer`). A blocked navigation leaves the
frame empty. A fragment link scrolls the frame without a request.

Blocked frames (URL policy, CSP, the embedder's policy, `X-Frame-Options`, the recursion guard, the
depth and count caps) are reported to the embedder with `ViewEvent::ResourceBlocked` (destination
`Frame`, the requested URL), once per URL and page, so the set of reported URLs is at most the 64
frames of a page plus their navigations; the event carries nothing the page's own markup did not
already name.

Caps (a frame over a cap stays empty; no request is made for it):

- At most 8 levels of nesting (`frames::MAX_FRAME_DEPTH`; the page's frames are level 1).
- At most 64 `<iframe>` elements per page (`frames::MAX_FRAMES_PER_PAGE`), nested ones included,
  counted in tree order across the whole page, in each document those with a box first. One
  without a box (`display: none`) loads and runs scripts under every rule here, but takes no
  focus. With `--remote-frames` one of another site gets no process before it has a box.
- A frame whose URL (after redirects, fragment removed) equals the URL of an ancestor, the page
  included, stays empty: a page cannot frame itself, and mutual recursion ends at the first repeat.
  `srcdoc` and `about:blank` frames are finite text and are bounded by the two caps above.
- A frame document is at most `EngineConfig::max_document_bytes` (16 MiB by default; a `srcdoc`
  attribute over it is an empty document), read under the redirect driver's limits and 20 redirects.
- In `LoadMode::Immediate` all network fetches of one synchronisation of the frames (frame
  documents and the stylesheets of the frames built in it) share `frames::FETCH_BUDGET` (2 s); a
  frame that finds it used up stays empty. In `LoadMode::Deferred` `http(s)` frame documents are
  fetched on the worker pool: at most `frames::MAX_FRAME_FETCHES_IN_FLIGHT` (4) frame fetches per
  view run at the same time (the others wait for a slot, counted in `pending_subresources`), each
  under the redirect driver's 120 s and 20-hop limits and the document size limit; a worker's
  answer is only applied to the frame and navigation it was started for (a unique fetch id), and a
  page that goes away, a frame that navigates again or `View::stop` cancels the fetch. In
  `LoadMode::Immediate` the `http(s)` sheets of a frame load on the embedder thread at its
  build, under the 2 s budget; in `LoadMode::Deferred` (and for one the budget does not reach,
  and every `http(s)` sheet the frame needs after its build: a link its scripts insert or
  change) they are fetched on the worker pool like the page's async sheets, and count in
  `pending_subresources` (`LoadFinished` waits for them). An Immediate-mode embedder gets the
  sheets a frame needs after its build only through `pump()`. The pool fetches use
  the frame's own CSP in force and the embedder's policy for the URL and every redirect hop,
  mixed content, the frame document's URL for policy checks and its real origin as initiator
  (opaque for a sandbox without `allow-same-origin`: `Origin: null`), its Referrer Policy, the page as
  top-level site, at most `MAX_CONCURRENT_FETCHES_PER_VIEW` running per frame document, the
  fetch cancelled when the frame goes away or by `View::stop`. So in `LoadMode::Deferred` no
  frame sheet makes a pump wait, whether a script inserts a link or a whole (`srcdoc`) frame.
  Known gaps: in `LoadMode::Immediate` the inline fetches at a frame's build check the budget
  only between redirect hops, so one slow response can hold the build longer (the fetcher's own
  timeouts bound it), and a script that inserts a frame reaches that path. The pool has 4 workers and a queue of
  16 jobs shared by the engine: hanging sheet (or image, font) fetches of one document delay the
  others' fetches. A sheet, image or font fetch (the page's or a frame's, nested frames
  included; images of `<img>`, `background-image`, `border-image` and `mask-image`; `@font-face` `src` entries) the full queue
  refuses stays pending and is submitted again every 100 ms (`net::POOL_RETRY_DELAY`, the view
  asks for a pump then, and the first refusal wakes it), in order; one document's queued sheets
  share one bound, its queued images another and its queued font sources a third
  (`net::MAX_POOL_WAIT`, 10 s from the first pump after a refusal with no job of theirs accepted
  since, until the queue drains), after which all of them fail at once, whatever their number.
  Both are measured on the clock the embedder passes to `View::pump` only. Each new submission
  is a new job: the queue entry keeps only what any queued fetch keeps (the URL, its
  mixed-content upgrade and the Referrer Policy chosen at the first lookup), and the URL policy
  on that URL, the document's CSP and the embedder's policy for the URL and every redirect hop
  and the referrer are decided again on the worker for the same document (for a font also the
  CORS check of the response, credentials `same-origin`). `View::stop` drops waiting fetches like
  queued ones. A refusal is not a failed load: an `@font-face` rule stays on the refused entry
  (it does not move to its next `src` entry, so a one-source rule loads once the pool has room);
  at the deadline its waiting entry counts as failed and the rule tries its next entry (whose
  fetch may wait for the pool in turn, with a new bound; at most one entry per rule waits at a
  time, and the per-page cap on source attempts still holds) or keeps the fallback faces.
  A frame's sheet the resource policy blocks (its CSP included), on the embedder thread at the
  build or on a worker, is reported with `ViewEvent::ResourceBlocked` (destination `Style`,
  the page's navigation, no frame named), once per URL and frame document, like the page's.
- The nested display list is one offscreen translation group per frame, bounded by the existing
  `MAX_TRANSFORM_PIXELS` and `MAX_LAYER_DEPTH` of the rasterizer; a frame's viewport is its
  content box, so a huge frame is bounded by the layout's own coordinate caps.
- Frame results are remembered per iframe and source: a rebuild of the display list, a scroll or
  a resize never fetches again; a changed `src` or `srcdoc` loads again on the next update.

Hit tests and wheel scrolling descend at most 8 levels (the nesting cap).

### XHTML documents (`lode-html::xhtml`, `lodestone::net`)
- XML is parsed by `roxmltree` (no `unsafe`), which has no entity resolver installed: external DTDs,
  external entities and parameter entities are never fetched or read, whatever the DOCTYPE says.
- Caps: 1 000 000 nodes per document (`MAX_XML_NODES`, `roxmltree`'s `nodes_limit`; beyond it the
  error page), 512 levels of element nesting (`MAX_XML_DEPTH`, the HTML parser's open-element cap;
  checked while converting, which is iterative, so depth costs no stack), internal entity expansion
  limited by `roxmltree` (depth 10, 255 references per reference, which stops billion-laughs and
  loops). The rewrite of HTML named references (`&nbsp;` to numeric ones, only under an XHTML DOCTYPE
  or none) grows the text at most four-fold and runs at most once; the document size itself is
  bounded by `max_document_bytes`.
- A well-formedness error never builds a partial document: the page is the "XML Parsing Error"
  document, with the message escaped as text. `application/xml` / `text/xml` bodies are parsed once to
  find the root element (bounded the same way) and are downloads unless the root is `html` in the
  XHTML namespace. The `xhtml` fuzz target feeds the XML path and the whole pipeline.

### Network workers and cancellation (`lodestone`, phase 6 M3.2)

- A pool of at most 16 threads per `Engine` (`lode-net-0` and so on), each started when a job of a
  deferred view finds no idle one. Jobs wait in a bounded queue (64 more than there are idle
  threads); when it is full the load fails at once with `LoadError::Network("network busy ...")`
  instead of spawning or queueing more. At most 6 threads fetch the files of pages from one host.
  At most one navigation per view is in flight, and starting another cancels
  the first, so one view cannot hold more than one worker with them (a cancelled fetch that
  ignores its token still occupies a worker until it returns; `Fetcher`s must honour the token and
  apply their read timeouts, `limits::READ_TIMEOUT`).
- At most 4 other threads (`lode-work-0` and so on) decode images, parse stylesheets and compile
  scripts for the workers, all without the page and under the same limits as on the page's thread.
  A panic there fails that one load. The threads are shared by the views of the process, so work
  of one page can wait for work of another. Compiled scripts are handed over, and from their second
  use on kept in the engine's code cache, per top-level and document origin
  (`lode_js::prepare::CodePartition`): the time a compilation takes tells a page nothing about
  what another site has loaded.
- The built-in fetcher keeps the addresses of a name for 60 s (256 names at most), or until a
  request to it fails. Which of them a page may reach is decided for every request, so an answer
  kept for one page opens nothing for another, and a name cannot change address within that time.
- Workers never see the view, the delegate or the DOM: they hold `Arc`s to the fetcher, the cancel
  token, the result channel and the waker. A panicking fetcher is caught and becomes
  `LoadError::Network`; the worker survives. Results of cancelled navigations are dropped by id.
- Dropping a view sets the cancel token; workers are not joined (a transport read cannot be
  interrupted), so the embedder never blocks on a hung server. Pool threads exit when the engine
  and its views are dropped.
- The body is read under `max_document_bytes` (`LoadError::TooLarge`), the 120 s total deadline
  and the cancel token (checked per 16 KiB chunk). Document URL policy (scheme, bad ports) runs
  before the delegate and the fetcher.
- Redirects are followed by `lode_net::redirect::fetch_with_redirects` on the worker (20 hops,
  `LoadError::TooManyRedirects`), with URL policy per hop: a redirect to `file:`, `data:`,
  `javascript:` or a bad port fails with `LoadError::Blocked` before the target is requested. The
  fragment is inherited when `Location` has none.
- The response type is sniffed from the first 1445 bytes (`nosniff` honoured). `text/plain` is
  rendered by escaping the text into a `<pre>` document (`&`, `<`, `>`, `"`, `'`), so its markup
  never reaches the parser as markup. Other types, including images, become downloads (next item).
- Downloads (`lodestone::download`). The engine never writes a file and never reads a download
  body: a response with `Content-Disposition: attachment`, or of a type it cannot render, ends
  the navigation with `ViewEvent::DownloadRequested`; the page and history stay. The
  `suggested_filename` comes from an untrusted server and is only a suggestion: it takes
  `filename*` (UTF-8 only) over `filename` over the `download` attribute over the URL's last
  path segment over `"download"`, and is sanitised (only the last path component after `/` or
  `\`; control, bidi (U+202A..202E, U+2066..2069, U+200E/F, U+061C) and zero-width characters
  dropped; `< > : " | ? *` replaced by `_`; whitespace collapsed; leading dots and trailing dots
  and spaces removed; Windows device names such as `CON`, `NUL`, `COM1` get a `_` prefix; never
  empty). The embedder must still choose the directory, avoid overwriting, treat the file as
  untrusted (no execution, mark-of-the-web where the platform has it) and ask the user. Caps: a
  `Content-Disposition` value is parsed up to 8 KiB, a name is at most 200 bytes (cut on a char
  boundary, a short extension kept). An `<a download>` link only starts a download when its URL
  is same-origin with the document (opaque origins, such as `load_html` pages, never match) or a
  `data:` URL; a cross-origin `download` link is an ordinary navigation, so a page cannot make
  the embedder fetch other origins as downloads. A `data:` download URL is passed whole in the
  event (bounded by the document size cap). The link-click URL policy still applies and the
  delegate is asked first.
- Isolated Linux windows allow saving only with `--allow-network --download-dir DIR`
  and a separate native confirmation. Within five seconds of top-level activation the
  broker pairs the exact same-origin DownloadRequested URL with a 200 document response
  from its service (one candidate per tab, 16 MiB). The host never refetches or takes
  file bytes from a renderer. A compromised renderer may solicit a prompt. The directory
  stays pinned at the host. A host-prefixed ASCII name ending in `.download` is created
  exclusively with mode 0600. The host never opens downloads for execution.
  See [download limits and controls](design/RENDERER_ISOLATION.md#downloads-in-isolated-linux-windows).
- The built-in error page (`EngineConfig::error_pages`) escapes the failed URL and the error text;
  it has no subresources and no script, and uses only the document's own inline style.

### Form controls (`lode-dom::forms`, `lode-css`, `lode-layout`, part 1: rendering)

- Controls are rendered from attributes only; no value, selection or checked state is stored, and
  nothing is submitted or sent anywhere. A password's characters are never painted (U+2022 per
  character); the value stays in the DOM attribute as for any other attribute.
- Text a control paints is capped at `MAX_CONTROL_CHARS` (524 288 characters, what other browsers
  long had as the default `maxlength`) per value or textarea content and `MAX_LABEL_CHARS` (2000) per
  placeholder or label, taken lazily from the attribute or text nodes. The value of a hidden field is
  not cut or changed.
- Every scan of the DOM that a form pseudo-class or a control needs is bounded: at most
  `MAX_SCAN_NODES` (512) nodes per query (the options of a select, the members of a radio group, the
  buttons of a form, the text of an option) and `MAX_ANCESTOR_STEPS` (512) ancestors (form owner,
  disabled fieldset, `contenteditable`). Options or radios beyond the cap are not seen by the query.
  The worst case is still linear in the number of controls times the cap (for example 100000 radio
  buttons cost about 5 x 10^7 node visits for `:indeterminate`), measured in the tests with 5000 options
  and 3000 radios.
- `size` and `cols` are clamped to 1000 and `rows` to 1000 (`MAX_CONTROL_COLS`, `MAX_CONTROL_ROWS` in
  `lode-css`); zero, negative and non-numeric values use the defaults. A control is one box with one line
  or a wrapped text: no new layout recursion.
- A list box (`multiple`, or `size` above 1; `lode-dom::forms::select_display_size`) shows at
  most `MAX_SELECT_ROWS` (1000) rows (the computed `height` is `calc(N * 1.2em + 2px)`).
  `list_box_rows` scans at most `MAX_SCAN_NODES` (16 384) nodes for its rows (the
  selected-options lookup uses the same budget), returns an `optgroup` label row for each group
  with a non-empty `label` and a row for each `option`, each label at most `MAX_LABEL_CHARS`
  (2000) characters, with a total of `MAX_LIST_BOX_CHARS` (64 KiB) of option and group labels
  per list box; later rows are not painted. Option labels are the text nodes
  of disjoint option subtrees (the same bounded walk as `option_label`) and group labels are
  read from the `label` attribute, so the work stays linear in the DOM plus the caps. Each
  shown option and group label is one block row box (each shown `optgroup` is one box around
  its label row and options, at most two levels, no recursion into option children), holding
  one generated text item; a selected or hovered option paints one solid rectangle per line
  fragment of its row (`LIST_BOX_HIGHLIGHT` / `LIST_BOX_HOVER`, full line box), bounded by the
  same lines and at most one hovered row per document. Label rows are never marked selected or
  hovered.
- Table attributes as presentational hints: `cellspacing` and `cellpadding` read at most 9 digits and are
  clamped to 10 000 px (`MAX_TABLE_ATTR` in `lode-css`); `width` / `height` on `table`, `td`, `th`, `col` use
  the `<img>` dimension rules. A `td` / `th` looks for its `cellpadding` by walking up to the nearest `table`
  ancestor, bounded by the document depth (the box tree is depth-capped), so the cost is linear in depth per cell.

Part 2 (editing and toggling): the user's state is a per-document map (`FormState`) with an entry
only for a control the user or embedder changed; a text value holds at most `MAX_CONTROL_CHARS`
(524 288) characters (typed text beyond it, `InputEvent::Text` payloads of any size and
`View::set_form_value` are cut; one `Text` event is cut to the same length before it is processed), so
the map is bounded by the number of nodes times that. Radio group and option lookups use
the same scan caps as above. Grapheme-aware editing runs over at most that many characters per key press.
The state is dropped with the document on navigation.

Part 3 (submission, reset, `<label>`; `lodestone::submit`, `lode_dom::forms::entry_list`,
`lode_net::form`):
- A submission sends only what the user's state and the attributes say, to a URL the page chose, but
  never anything the engine adds: no cookies, no credentials. `POST` goes only to `http(s)` (the
  redirect driver and policy then run on every hop as for any document); `javascript:` is never run,
  and `mailto:`, `data:`, `file:` (for POST) and every other scheme are refused with
  `ViewEvent::FormSubmissionBlocked`. A `GET` to `file:` is a normal `file:` navigation and needs
  `allow_file_urls`. A form cannot open another view: the target (the submitter's `formtarget`,
  else the form's `target`, else the document's first `<base target>`) only routes a submission
  whose target names an `<iframe name>` of the page into that frame, after the CSP `form-action`
  check, through every check of a frame navigation (URL policy with mixed content blocking,
  `frame-src`, `X-Frame-Options` and `frame-ancestors`, the embedder's policy, the caps); every
  other submission of the page (the keywords, `_blank`, unknown names) navigates the view as
  before.
- A form inside a frame document (submit button click, Enter or Space on it, implicit submission,
  `requestSubmit()` / `submit()` from the frame's script) submits only if the frame's sandbox has
  `allow-forms` (every sandbox on the way), is checked against the frame's own CSP `form-action`
  (never the page's), and reaches what the frame's links may reach (`View::frame_destination`,
  shared by both): the frame itself and its descendants, a same-origin ancestor or a
  same-origin frame by name (a sandboxed frame only itself and its descendants), the view only with
  `allow-top-navigation` (or `-by-user-activation` for a click or key; a script's submission has
  no activation: plain `allow-top-navigation`, or for an unsandboxed frame the page's origin or earlier use, D28),
  and `_blank` only with `allow-popups` and `allow-popups-to-escape-sandbox`, where
  it navigates the view under the `_top` rule (no new view). Anything else does nothing. A frame
  fires no `invalid` events (an invalid form just does not submit), and a `submit` while the
  frame's scripts have not run yet does nothing (no listener could have seen it). File controls
  of a frame have no selection; one its realm holds is refused (`FilesUnavailable`).
- A `POST` into a frame (from the page or a frame) goes through the frame loader with its body
  and the submitting document's `Origin` (`null` for an opaque, e.g. sandboxed, document), never
  the embedder's. Its cookies follow the submitter's site (see the cookie rules: a
  cross-site or opaque submitter gets none). A key on a frame's button or field counts as a user
  activation only if the user focused that element (pointer press or Tab); after a frame
  script's `focus()` the script rules apply. The body is taken out when the load starts, so a later load of that frame
  (cancelled fetch, resynchronisation) is a `GET`; frame navigations have no history. Every
  redirect hop of a submission into a frame is checked against the submitter's `form-action` as
  well as `frame-src` and the embedder's policy. A frame's submission that navigates the view
  sends the frame's `Origin` and is held to the frame's `form-action` on redirects.
- The body of a `POST` is at most 16 MiB (`lode_net::limits::MAX_REQUEST_BODY_BYTES`, also checked by
  the redirect driver and `HttpFetcher`), the limit of a `Blob` and of a response, so that a user can
  upload a photo; a `GET` query is held to the same limit. Waiting `POST`s of the frames of one
  document hold at most 64 MiB together; one over it does not navigate. The entry list is
  built with a running byte count and gives up at 16 MiB of names and values (before encoding, so the
  encoded form is never built for a huge list) and at 10 000 controls (`MAX_FORM_CONTROLS`). A
  named text field or textarea with a non-empty `dirname` adds at most one entry (`ltr` or `rtl`
  from its computed direction), counted in the same entry and byte caps.
- `multipart/form-data` (a `POST` whose `enctype`, or the submitter's `formenctype`, says so) is
  built natively in `lodestone::submit` after the same scheme, `method`, entry-list (disabled,
  form-less and `datalist` controls excluded) and size checks, and before CSP `form-action`, the
  delegate and transport, exactly like the other encodings. It is encoded only by
  `lode_js::dom::fetch::encode_form_data` (the script Fetch encoder): at most **1,024 parts**
  (`MAX_FORM_PARTS`, one per text entry and one per file; more is `TooManyEntries`) and at most
  **16 MiB for the encoded body**, framing included (`TooLarge`), both checked before the body is
  allocated; names and file names escape `"`, CR and LF as `%22`, `%0D`, `%0A`; a part type that
  is not printable ASCII becomes `application/octet-stream`; the boundary carries 128 random bits
  and a part containing the delimiter is refused. The two 16 MiB caps are one constant (a compile
  time assertion ties them). File controls contribute only bytes from the private selection store
  of the page's script realm (`lode_js::dom::fetch::FormFiles`): the host picker's or a drop's
  bytes, read through the private Blob reader, never through `files`, `File.name`, `FileList`
  or any other public API, and never from a path or `value` the page supplies (no filesystem
  access). Reading is bounded before it happens: at most 1,024 files and 16 MiB of file bytes,
  names and types per submission, stopping at the first file over the budget (each Blob read is
  itself capped at 16 MiB); over the budget the submission is refused. A file control without a
  selection (always, without scripting) sends one empty part with `filename=""`; a control whose
  selection can no longer be read (scripting ended for the page) refuses the submission
  (`FilesUnavailable`) instead of sending it without the files. A `formdata`
  listener's edits carry their `File` values the same way. The body is dropped from history like
  any other `POST` body.
- A `POST` carries an `Origin` header (`null` for `load_html` documents); callers cannot set `Origin`
  or `Content-Type` through request headers.
- The POST body is never stored in history, so reload and back / forward cannot
  re-submit a form (they re-request the final URL with `GET`).
- Scans: the control list scans at most 200 000 nodes (`MAX_FORM_ID_SCAN`); a label's control search at most 512 nodes; click activation walks at most 64
  ancestors.

Part 5 (`progress`, `meter`, `range`, `color`, `file`; `lode_dom::forms`): no new caps are needed.
Numbers (`value`, `min`, `max`, `step`, `low`, `high`, `optimum`) are parsed by a strict scanner that
rejects text over 400 bytes and non-finite results; the range sanitization is closed-form `f64`
arithmetic with no loop whose length depends on the input (a tiny `step` over a huge range gives a huge
but finite value, never a long computation); a range value is stored as text of at most about 330
characters (inside the `MAX_CONTROL_CHARS` budget). A slider drag reads one layout box
per pointer move. File inputs have no filesystem access. Only the host can supply picker bytes.
See "Host devices and pickers" for limits and multipart handling.

### Text selection (`lodestone`)

- At most 250 000 text fragments of a document take part in selection (`selection::MAX_RUNS`); later
  ones cannot be selected, highlighted or copied. A gap of `<br>` elements writes at most 1000 newlines.
  The page and each `<iframe>` document have their own budget; a press or drag walks at most
  `frames::MAX_FRAME_DEPTH` nested frames to find its document.
- To pick a position a pointer move while selecting walks the layout once. Resolving a
  word, block or `user-select: all` unit can also walk document order. Keyboard caret
  movement uses the same fragment cap. The only layout hint kept is a checked run index.
  Edge scrolling needs a primary text drag within the top or bottom 24 CSS px of the
  viewport (at most one quarter of its height). It moves at most 16 CSS px per frame,
  with no catch-up on late ticks. Release, pointer leave and hiding stop it.
  Copying raises an event. The engine never reads or writes the OS clipboard.

- `View::context_info` caps the link text at 1000 chars (`context::MAX_LINK_TEXT`) and the selection it
  reports at 100 000 chars (`context::MAX_SELECTION`); it walks the layout once per call (linear), and
  never returns the selection of a password field.

### Find in page (`lodestone::find`)

- A find counts and highlights at most 1000 matches (`find::MAX_MATCHES`; the search stops there). A query
  of more than 256 chars after white space is collapsed (`find::MAX_QUERY_CHARS`) finds nothing. At most
  4 000 000 chars of the document are searched (`find::MAX_CELLS`); at most 250 000 text fragments take
  part (`selection::MAX_RUNS`). The search is linear in the searched text (KMP, no backtracking), so a
  hostile query or page cannot make it quadratic. It runs once per `find` command and once per relayout
  while a find is active (recomputing the matches); nothing runs without a find. The find reads no form
  values and never touches the clipboard.

### Selection and caret in form fields (`lodestone::forms`)

- A field's text is at most `MAX_CONTROL_CHARS` (524 288 characters), so a press, a drag
  step, a caret reveal, a vertical caret move or a highlight walks at most that many chars of one
  control's fragments; a vertical move also collects the grapheme cluster boundaries of the value
  once (linear in its characters) and keeps one preferred x per document. A drag whose pointer
  leaves the field's content box maps to the nearest visible grapheme boundary with one layout
  walk per pointer move and one per frame step, and auto-scrolls the field's scroll container
  toward the pointer by at most one step per frame (`FRAME_INTERVAL`, by the distance outside the
  content box clamped to 1..=`forms::MAX_FIELD_SCROLL_STEP`, 16 CSS px), with no catch-up on late
  ticks; a frame drag stores the frame origin at the press and maps the pointer through it, so a
  pointer outside the frame still addresses its field. Release, pointer leave, hiding, focus loss
  and the scroll end stop it; non-finite pointer coordinates stop it on the frame. The
  selection anchor is one index per control and is clamped to the value. Copy and cut are events
  (`CopyRequested`) and a `password` field never produces one (its text is neither copied nor cut);
  `selected_text()` is empty for it. Paste is `InputEvent::Text` from the embedder, cleaned and
  limited like typing (`maxlength`, 524 288 characters). The scroll offset of a field is clamped by the
  scroll container code. The undo history is bounded: a control keeps at most `MAX_UNDO_STEPS` (64)
  steps each way, a document has histories for at most `MAX_UNDO_CONTROLS` (32) controls (a new one
  drops the others), and their text is at most `MAX_UNDO_BYTES` (16 MiB) in all (past it the other
  controls' histories go, then the oldest steps). An undo or redo copies one value and moves one step.

### Scrollbars (`lodestone`)

- Responsive images: at most 64 `srcset` candidates are read per attribute (`MAX_SRCSET_CANDIDATES`;
  the parser is linear in the attribute), at most 64 `<source>` elements before an `<img>` are
  examined (`MAX_PICTURE_SOURCES`), at most 64 `sizes` entries are evaluated
  (`lode_css::MAX_SIZES_ENTRIES`, each under the `@media` condition caps and the calc term caps),
  and only the chosen URL is looked up, so the per-page URL / byte / pixel caps count one URL per
  element. A density is clamped to 0.01 .. 100 in layout. The alt text of a broken image is cut to
  1024 characters (`lode_layout::MAX_ALT_CHARS`). All labels share one fixed 16 × 16 RGBA
  icon (1024 pixel bytes). It is generated locally and never enters the loader. A resize runs the selection once per `<img>`
  (linear in the document). `sizes="auto"` stores at most one last laid-out width per `<img>`
  (bounded by the document's elements, dropped when a node is gone), defers a new auto image's
  selection until the layout after it appears, and reads widths in one linear walk of the layout
  tree. A layout that changes an auto width selects again in at most
  `images::MAX_AUTO_SIZES_LAYOUTS` (4) extra layout passes per pass, and a fetch result only
  triggers a layout; an oscillating source therefore cannot loop the selection or the layout.
- At most 1024 scroll containers per document get scrollbars (`MAX_SCROLLBAR_BOXES`, tree order); each
  adds at most two bars of at most five display items. The bars are recomputed from the layout on
  every paint rebuild and on viewport scrolls (linear in the bars; a viewport scroll also rebuilds the
  culling index). Drag input is clamped to the scroll range and non-finite coordinates are ignored.

### M3.12 review (`lode-net`, `lodestone` resource loading, phase 6)

Scope: `crates/lode-net` (policy, origin, `data:`, sniffing, redirects, bodies, referrer, `HttpFetcher`) and the loaders
in `crates/lodestone` (`net.rs`, `images.rs`, `stylesheets.rs`, `fonts.rs`, link activation in `pointer.rs` and
`load_entry` in `lib.rs`), read against this document. Each invariant, where it is enforced and the test that holds it:

| Invariant | Enforced in | Tests |
|---|---|---|
| `file:` only from the embedder or a `file:` document, and only with `allow_file_urls` | `policy::file_access_allowed` in `check_request` (images, sheets, fonts, redirect hops); link clicks in `View::load_entry` (fixed in M3.12) | `lode-net/tests/policy.rs` (`file_gating`, fonts), `lodestone/tests/net_security.rs` (images, sheets, fonts, link click), `tests/stylesheets.rs` |
| A redirect only leads to `http(s)`; `file:`, `data:`, `javascript:` and bad ports are refused without being requested | `redirect::fetch_with_redirects` | `lode-net/tests/redirect.rs`, `tests/redirects.rs` (documents), `net_security.rs` (images, sheets, fonts), fuzz `redirects` |
| Mixed content: image upgraded, sheet and font blocked, also after a redirect; loopback exempt | `policy::mixed_content` (per hop) | `policy.rs` (`mixed_content_table`, fonts), `redirect.rs`, `net_security.rs`, fuzz `url_policy` |
| Request header injection: CR, LF or NUL in a header name or value, or in a URL, cannot split a request | engine headers are constants; `Referer` is a serialized URL; `HttpFetcher` rejects invalid header names and values (http crate) before connecting; the URL parser removes CR/LF | `lode-net/tests/http.rs` (`header_injection_is_refused_before_connecting`, `forbidden_request_headers_are_dropped`) |
| Forbidden headers (`Host`, `Cookie`, `Proxy-Authorization`, framing, hop-by-hop) supplied by the caller are never sent (`Cookie` comes only from an attached `CookieJar`) | `http::IGNORED_HEADERS` | same file |
| Size caps per response type: document 16 MiB, image 16 MiB, stylesheet 4 MiB, font 16 MiB, `data:` 16 MiB, `file:` per type | `FetchLimits::max_body_bytes`, `read_body` (counts the real body, so a lying or missing `Content-Length` does not help), `decode_data_url` and `read_file` limits per caller | `lode-net/tests/body.rs`, `http_images.rs` (`the_size_caps_apply`), `net_security.rs` (stylesheet and font over the network, lying `Content-Length`), `stylesheets.rs`, `lode-net/tests/data_url.rs` |
| Links to text (`#:~:text=`): a page does not learn whether another origin's page has a text | the directive is dropped when script, a form or a refresh leads to another origin, also by a redirect (`text_fragment::by_user`), and frames never search; only a click, the address bar and the embedder keep it; the document never sees it | `lodestone/tests/text_fragments.rs` (`a_page_cannot_ask_another_origin_for_a_text`, `script_sees_an_address_without_the_text`) |
| Credentials: those of a URL are never sent, a script's `Authorization` is never forwarded to another origin by a redirect, and none are in `Referer` | `HttpFetcher` strips URL userinfo and ignores `Cookie`; `redirect::fetch_with_redirects` drops `Authorization`; `referrer_for_policy` strips userinfo and fragment | `http.rs` (`url_credentials_are_not_sent`, `credentials_do_not_follow_a_cross_origin_redirect`), `referrer.rs`, fuzz `url_policy`, `redirects` |
| `data:` navigation only from the embedder; `data:` subresources limited to 16 MiB decoded | `policy::data_navigation_allowed`, `decode_data_url` | `policy.rs`, `data_url.rs`, fuzz `data_url` |
| Sniffing: a declared known type is never upgraded; `nosniff` honoured for documents, stylesheets and images | `sniff.rs`, `stylesheets::fetch_network_body`, `images::fetch_image` (both fixed in M3.12) | `lode-net/tests/sniff.rs`, `net_security.rs`, fuzz `sniff` |
| Hop and time limits; cancel | `FetchLimits` (20 hops, 120 s), checked per hop and per 16 KiB chunk | `redirect.rs`, `body.rs`, fuzz `redirects` |

Embedder-supplied `Fetcher` results are untrusted input. Where they are used: the status (a 3xx drives the redirect
driver; a non-2xx subresource is a failure), `Location` (resolved and policy-checked per hop, fuzzed), `Content-Type`
and `X-Content-Type-Options` (sniffer, fuzzed), `Content-Length` (only a pre-check; the body is counted anyway), and
the body reader (read through `read_body`). A fetcher that panics is caught on the worker pool (documents, images,
sheets, fonts); one that returns an error or a hostile body fails that resource only (`net_security.rs`,
`a_misbehaving_fetcher_fails_the_resource_not_the_page`).

Findings and fixes:

1. **`Content-Type` with Unicode whitespace** (found by the `sniff` fuzz target): `mime_essence` trimmed Unicode
   whitespace, so `\u{a0}text/html` was HTML (browsers trim only HTTP whitespace and sniff such a response). Now only
   space, tab, CR and LF are trimmed.
2. **Page-initiated `file:` navigation**: `View::load_entry` ran URL policy only for `http(s)` and as the embedder, so
   a link click (`NavigationCause::LinkClick`, M3.9) on an `https` page to a `file:` URL loaded the local file when
   `allow_file_urls` was on (the delegate was the only remaining gate). A link click now runs `check_request` with the
   current document as initiator (`file:` from a web document is `Blocked`).
3. **`nosniff` not applied by the loaders**: `stylesheet_allowed` and `sniff_image` existed but the engine did not
   use them: a network stylesheet without a type loaded under `nosniff`, and an image declared as `text/html` loaded
   under `nosniff`. Both loaders call them now.
4. **`read_body` panic on a broken `Read`**: a body reader returning more bytes than the buffer made `take` panic. It
   is an `Io` error now. (The worker pool caught the panic; an `Immediate` document fetch did not.)

Known remaining gaps (not fixed, by decision or scope):

- URLs with userinfo (`http://user:pw@host/`) are passed to the embedder's `Fetcher` unchanged for subresources and
  documents; only `HttpFetcher` drops them. Browsers block such subresource requests. An embedder with its own
  fetcher must not use them.
- `OpenInNewViewRequested` carries any followable URL, `file:` included, to the embedder; the embedder decides.
- Document redirects: the delegate is asked about the final URL only after the fetch (see above), so a vetoed target
  has been requested.
- `Content-Encoding` parsing of `HttpFetcher` (the only header parser of its own that is not in the fuzz targets)
  is tested with sockets, not fuzzed. Header injection through an embedder's own `Fetcher` is that embedder's concern.
- Sniffing remains a subset (no audio, video, font, archive, PDF, XML signatures; no charset handling of the header).
- Time-of-check differences between a `file:` path check and its read (a symlink swapped in between) are not
  addressed: the loader opens the path it checked with `metadata` but does not pin the handle.

### Script-visible stylesheets

The sheet cache (`lodestone::stylesheets`) keeps, for every fetched sheet (links
and imports), its text, its final URL after redirects and an origin-clean flag.
A sheet is origin-clean when every URL of its redirect chain is same-origin with
the requesting document's origin (a frame's real origin; never for an opaque one)
in `no-cors` mode, or when it was fetched in `cors`
mode (`<link crossorigin>`), where the redirect driver CORS-checks every
cross-origin response and fails the sheet otherwise. One cross-origin hop makes
a `no-cors` sheet opaque even when a later hop returns to the document's origin.
`data:` sheets are clean; `file:` sheets never are (fail closed). `url()` and
`@import` in a fetched sheet resolve against its final URL.

CSSOM reads of a `<link>` sheet go through `LayoutHost::link_sheet_text`, which
returns the text only for an arrived, clean entry, and only when the document's
real origin is that of its URL (a sandboxed, opaque document reads none). Every
other case (pending, failed, blocked, CORS rejected, cross-origin without CORS, a
host without the query, such as the parse-time host) throws `SecurityError` on
`cssRules`, `insertRule` and `deleteRule`, and on edits through rule objects
taken earlier.

Frame documents answer the same queries with the same rules, for their own sheets only
(`lodestone::frames::layout_host`). Each frame document keeps its own sheet cache
(results, clean flags and replacement text), never shared with the page or another frame,
even for the same URL. Clean is decided against the frame's document URL (the parent's for
`srcdoc` and `about:blank`), and the reader must have the frame document's real origin, so a
frame of `b.test` cannot read the page's `a.test` sheet through its own `<link>`, and a
`sandbox` without `allow-same-origin` reads none. The host is in the frame context's layout
slot only while that frame's own scripts run (a guard empties it, also on a panic). For the
sheets it holds only that frame's cache, base URL and origin, and reads the document the query
passes in, which is the frame context's own. No handle reaches the sheets of a document of another
origin: its window is a stub (`parent.document`, `top.document`, `frameElement`, `contentDocument` and
`contentWindow.document` give nothing or throw), and a `NodeId` is looked up only in the document of the
wrapper it came from. A sheet that is opaque to its own document is so to every other.

The same host answers the other layout queries of a frame script (geometry, computed style, hit
testing, scrolling, canvas images, font rules) about the frame's own document. For a run the
frame's document state (styles, layout, images, fonts, scroll offsets) moves out of the page
into that lease, so nothing of the page or of another frame is reachable through it. For a run in one
of several documents that share an engine (D33), each has its own lease with its own frame's state
(`frames::shared::Loans`), and a query about a node goes to the lease of the node's document. Coordinates are relative to the
frame's own viewport: a frame learns nothing of where the page shows it, and its
`IntersectionObserver` with the implicit root reports it visible even where the page clips it or
has scrolled it away. A frame draws its own images to its own canvas under the same origin-clean
rule as the page, with the frame document's origin (a sandboxed frame's is opaque). A query
brings only that document up to date, under its policy in force: it starts the loads the change
needs as a synchronisation would, and leaves the frames inside to the next synchronisation,
which alone counts them against the frame and script caps. An unchanged frame is answered
without restyling or layout.
A frame link sheet is
readable only when its URL (and CORS mode) was fetched for the frame. A link a frame script
inserts is loaded on the worker pool once the frame's next refresh collects the author sheets again after any
`<style>`, `<link>` or `<base>` change, a CSSOM edit or adopted sheets, as the page does: inline
`<style>` under the build-time CSP, links under the policy in force, the frame's origin, store
and caps; until it is loaded it has no text (`SecurityError`). The base these sheets resolve
against follows the frame's `<base>`. Before each query the host drops the
replacement text of links that left the document or name another sheet now, as the page's
collection does. A mutation the host takes makes the frame collect its author sheets again. The caps below
(per-sheet text, 1024 links, 8 MiB) apply to each frame document separately. A mutation of a clean link sheet hands the sheet's new text to
the core (`LayoutHost::set_link_sheet_text`), which checks again that the sheet
is readable as above and caps the text at 2 MiB
(`stylesheets::MAX_LINK_OVERRIDE_BYTES`); the text replaces the fetched text in
the cascade while the link names the same URL and CORS mode, and is dropped when
it names another or is no longer in the document (each collection of the sheets
keeps only the text of the links it saw). A page holds replacement text for at
most 1024 links and 8 MiB together (`MAX_LINK_OVERRIDE_TOTAL_BYTES`). A mutation
of the sheet of a removed link is refused: the CSSOM keeps the sheet object, but
its rules apply to nothing. Reads of that sheet still answer with the clean
fetched text, which the document could read anyway. A refused mutation throws `SecurityError` and is rolled back
in the CSSOM. `CSSImportRule.styleSheet` is always `null`, so an
imported sheet's rules are never exposed, whatever its origin; `href` is the
request URL, not the final URL. Inline and constructed rules are readable. `style-src`
does not govern a constructed sheet, as in browsers: only a script that already runs can make one,
and that script may set any style through the CSSOM. It cannot load imports. Each CSSOM sheet is
limited to 2 MiB and each rule list to 32 768 rules with 16 levels of nesting
(`lode_css::rule_text`). A style rule's own `cssRules` list (nested rules and
`CSSNestedDeclarations`, split by `lode_css::split_nested_body`) counts against the same
32 768-rule and 16-level limits; every declaration run and nested selector is bounded by the
2 MiB text cap and a bounded token walk. Serializing the specified value of a declaration
simplifies math functions in one linear pass with the calc parser's 16-level and 64-term caps,
and falls back to the tokens as written when a function is longer or malformed; the result stays
within the same 2 MiB value cap. A document adopts up to 64 sheets totaling 8 MiB.

The rules that script puts in the sheet of a `<style>` element are kept in the document beside
the element's text (`lode_dom::style_sheets`), at most 2 MiB for an element and 8 MiB for the
document. They go when the text changes or the element leaves the document. The CSP decides about
the element by its nonce; as in browsers, what an allowed script puts in the sheet is not
checked. A rule is taken as one rule: what the end of its text leaves open is closed,
and a rule with an open string is refused, so that no rule takes in the one after it.

### CSS animations

Each stylesheet retains at most 256 keyframe definitions. Each definition supports up to
128 offsets and 512 expanded declarations across those offsets. Oversized definitions are
ignored. Names are limited to 1024 UTF-8 bytes and each longhand list to 32 entries. The
transition parser bounds duration and delay to 10 million seconds in magnitude. Iteration
counts can be infinite. Sampling uses division and a binary search per property. A clock
jump across many iterations produces at most one iteration event per effect per sample.

A cascade pass spends at most 65,536 units on resolving animations, one per effect, offset
and expanded declaration. Effects exceeding the remaining budget are skipped. A document
retains at most 4096 effects, including pseudo-elements, paused and finished effects. Only
advancing effects request frames. Events share the 16384-entry transition queue. Stylesheet
edits use the existing origin-clean checks, size limits and rollback path.

Web Animations keeps up to 4096 tracked effects per document and 32 script inputs
per element. Each input has up to 128 keyframes, 256 keys per dictionary, 1024
code units for property names, 65,536 for easing (`linear()` takes up to 8192 points) and 1 MiB of serialized declarations. Script effects with more than 512 expanded
declarations are ignored.
Timing numbers and rates have magnitude at most 10^10, with infinite iteration counts
allowed. CSS effect enumeration reads computed values, never stylesheet text. A query
returns up to 256 effects with a combined 1 MiB budget for computed keyframe points.
The lazy binding captures the document clock, frame callback and promise constructor.

Composition combines transform lists up to 256 functions and falls back to replacement
for larger lists. Variable interpolation compares at most 256 canonical tokens per endpoint
(and parses registered typed values by syntax, with transform lists up to 32 functions) and
preserves the combined taint; list interpolation requires equal lengths and stays within the
same token cap. Unsupported pairs switch discretely. A transition
style retains up to 32 matching typed registrations in name order. Variable
transitions share the normal running and event limits. Compositor promotion is
limited to 32 groups and 64 tiles per scene within the existing layer limit.

### CSS transitions (`lode-css::transition`, `lodestone::transitions`)

A page can start transitions on every element at every style change, and on its
`::before`, `::after` and `::marker` boxes. A hidden marker retains its computed
style under the same generated-content budget. First-line generated text reuses the
box's running values without extra transition records or events. At most 64 transitions run per
element and per generated box, and 4096 per document, those of generated boxes
included (`MAX_RUNNING_PER_ELEMENT`, `MAX_RUNNING_PER_DOCUMENT`); a transition
past a cap is not started and the property takes its new value at once. A
box's transitions are recorded under its element (an element has at most three
such boxes) and restyle that element; a box that is no longer generated
cancels its transitions. A `transition-*` list holds at most 256
items, a `linear()` easing at most 256 stops, durations and delays are clamped
to 10^7 s and `steps()` to 10^6 steps. A transition style snapshots at most 32
custom properties for transitions (`MAX_SNAPSHOT`, explicitly named ones first,
then registered ones and, for `all`, entries of the element's custom property map
visited without recursing past the trie's 17 levels); the before-change values of
a newly declared custom property transition are kept only for the elements whose
new style has a transition style (one vector of at most 32 values per element).
Time comes only from `View::pump(now)`:
while transitions run, `next_wakeup` is one frame (1/60 s) after `now`, never
`now` itself, so a page cannot make the embedder busy-loop with transitions.
Each frame restyles only the elements with running transitions (and what
inherits from them) and relayouts incrementally. A frame document does the same
for its own transitions and its scripts' changes (its layout runs in full, with
its shaped text cached), and restyles in full where the page would. In a rendering update only
the elements it restyled and those with running transitions are examined for new
transitions, each with its generated boxes that have a transition style or a
record (at most 65 536 elements noted between two updates; more fall back to one
walk over the document), before the layout: the elements whose animated values
changed are restyled once more (one incremental restyle of at most
`MAX_RESTYLE_ROOTS` roots, else one full restyle) and the update lays out once,
or, in a document with container queries, within its `MAX_STYLE_LAYOUT_PASSES`
passes. After a full restyle the replaced styles are kept until the
transitions are decided, as the before-change styles (one vector of shared
pointers, no copies). The after-change values of animated inherited properties
that the cascade passes down are at most one per inherited animatable property
(six) per element. Elements taken out of the tree are noted (at most
65 536 waiting at once) so that they come back without a before-change style.
Interpolated lengths and
numbers are clamped to the property's range (non-negative widths, paddings and
blur, opacity in 0..1), and every animated length, number, `calc-size()` coefficient
and transform argument to ±10^7 with NaN as 0, however far an easing function
overshoots. A transition or animation keyframe interpolation through `calc-size()`
reads `interpolate-size: allow-keywords` from the element style, folds at most the 8 stored
nested bases and keeps the calculation's 16-level and 64-term limits; a calculation with
bounds or a `round()`-like term is not interpolated. Transition events are dispatched once per pump; at most
16384 wait between two pumps (`MAX_QUEUED_EVENTS`), later ones are dropped.
`@starting-style` rules (top level, nested in style rules, inside `@media`,
`@supports`, `@layer`) are ordinary rules with a flag: they count toward the
sheet's selector, nesting and block-depth caps (16 levels, shared) and are
indexed apart, so they never apply to after-change styles. A starting style is
one more cascade of an element or generated box the cascade computes anyway,
only for one with a transition style that a starting rule matches, at most 4096
per cascade pass (`MAX_STARTING_STYLES_PER_PASS`; past it, targets get none and
transition from nothing). They are taken when the transitions are decided; the
restyle that shows the newly animated values (or the full restyle that replaces
it) computes them again, and those stay until the next decision: one entry per
element or box, freed nodes pruned, at most about 2 × 4096 at a time.
A page whose first styles start transitions runs one more rendering update when
it is installed. A script that reads styles while the page parses uses the partial
document's transitions and CSS animations under the same limits; that state and its queued
events are carried into the built page. A sheet that arrives while the first paint waits for the sheets
pending at the build is part of the first styles: the build's transition records
and events are dropped and the starting styles are computed again.

### CSS keyframe animations and scroll-driven timelines (`lode-css::animation`)

A `@keyframes` rule keeps at most 128 selectors and 512 declarations; a longer one is dropped.
Animation, scroll-timeline and view-timeline lists hold at most 32 items (longer values are
invalid) and `scroll-timeline-name` / `view-timeline-name` at most 16 names
(`MAX_SCROLL_TIMELINE_NAMES`); view-timeline insets are clamped to ±1e7 px or percent units.
At most 16 animations of one element are scroll-driven (`MAX_ANIMATIONS_PER_ELEMENT`), and they
run under the same per-document effect cap as time-driven ones. A scroll visits only the
elements with such an animation, and walks at most 4096 ancestors for each timeline. Values are
recomputed only during a rendering update or a scroll, and the page update runs at most 4
style/layout passes (`flush_page`) to settle layout-dependent scroll ranges, so a page cannot
make the update loop without bound. An inactive timeline has no effect.

### DOM positions and device information

The network default supplies the user agent and app version. It has the form other browsers
use, names Lodestone and its version, and tells the kind of system (Linux, macOS or Windows) in
the fixed words that other browsers use, never the actual version. The remaining Navigator
values are constant, including the language list and reported processor count. The
bindings read no device, system locale, network or cookie configuration.

Each document tracks at most 256 live ranges and 256 iterators. Dead handles stop
keeping nodes alive at collection, and a document whose places are all taken collects once before
it refuses another. A selection holds at most one range. Range rects
are capped at 16,384, text at 16 MiB. GeometryUtils (`getBoxQuads` and `convert*FromNode`) also
caps quads at 16,384 per call; mapping between documents follows at most 64 same-origin container
frames, and documents without a reachable common ancestor throw `SecurityError`. A `CSSPseudoElement` is cached per originating element and type (at most two per element), pins its originating element like a node wrapper and parses the selector without storing it. Imports and adoption check the existing node,
text and depth limits before detaching anything. CharacterData edits use UTF-16
offsets. Each resulting text or comment node must fit in 16 MiB of UTF-8.
A node with unpaired surrogates keeps its exact UTF-16 code units in a per-node side table
(at most 2 bytes per unit plus the map entry; nodes without one pay nothing) while the arena's
UTF-8 view used by layout and the host holds U+FFFD for each unpaired surrogate. Substring reads
can return individual UTF-16 units; edits, splits and joins across surrogate halves keep them
exactly, and text that becomes well formed returns to the arena string with its side entry
removed. State-preserving moves, clones and adoption carry the entry, and freeing a node drops it.
The limit on `wholeText` is 16,777,216 UTF-16 units across adjacent text nodes; serialization
holds at most 16 MiB (2 bytes per side-table UTF-16 unit).
TreeWalker and NodeIterator receive original
node accessors at installation. A filter gets the candidate node and never the traversal stack.
A detached ARIA lookup examines at most 8192 descendant elements for each of 256 ID tokens.

### File data, idle callbacks and custom elements

Immutable blob data is limited to 4096 parts and 16 MiB per object with a
64 MiB per-context total: a page can hold as much in its own arrays, and the renderer's
address space bounds both. Argument conversion stages at most 32 Mi UTF-16
code units of text across the parts, allowing for CRLF pairs that become a
single byte. Failed part conversion releases the partial allocation.
Blob streams copy at most 1 MiB per byte pull or 64 KiB per text pull.
Blob data stays in memory. Uploads go through the Fetch host and do not
grant filesystem access. The idle queue has 4096 slots. Remaining frame
time is rounded down to whole milliseconds.

### `blob:` URLs (`lode_net::blob`, `lodestone::script_fetch`, `lodestone::images`, `lodestone::script_loader`, `lodestone::stylesheets`, `lodestone::fonts`, `lodestone::frames`)

`URL.createObjectURL` copies a blob's bytes into the `blob:` URL store of the calling
document. Rules:

- One store per document, owned by the document's script Fetch host and shared with its
  image loader, its classic and module script loaders, its sheet cache and its font loader;
  it is dropped with the document (navigation, frame removal, view
  teardown). Same-origin frames have separate stores and cannot resolve each other's URLs.
  A frame document's image loader uses the frame's own store (that of the frame's script
  Fetch host) with the frame's real origin, never the page's: the page's URLs fail in a
  frame, a frame's URLs fail in the page and in other frames, and a frame without a script
  context (or a sandbox without `allow-same-origin`, which cannot create URLs) has none that
  resolve.
- Caps: 256 live URLs and 64 MiB of bytes per document (`MAX_BLOB_URLS`,
  `MAX_BLOB_URL_BYTES`; a blob registered twice counts twice), a type of at most 256
  printable ASCII bytes (otherwise empty). Over a cap, creation fails with
  `QuotaExceededError`. Revocation frees the bytes.
- Origin: a document with an opaque origin cannot create URLs (`SecurityError`). A lookup
  succeeds only for a requester of the store's own origin and only for URLs the store
  created and has not revoked; the origin recorded at creation decides, never the origin
  parsed from the URL string, so a forged `blob:https://victim/<uuid>` finds nothing.
- Revocation: `revokeObjectURL` removes the entry. Fetch and XHR resolve the URL when the
  completion is delivered, not when the request is made, so a fetch queued before the
  revocation fails too. An image already decoded from the URL stays in the page's image
  cache, as for other URLs.
- Fetch and XHR: GET without a body only; the script Fetch host checks the request caps,
  the document's own non-opaque origin, CSP `connect-src` and the embedder's
  `ResourcePolicy` (`Destination::Connect`) before accepting it. The response is `basic`,
  status 200, with `Content-Type` and `Content-Length`, at most the 16 MiB response cap. A
  redirect can never lead to a `blob:` URL (the redirect driver allows only `http(s)`).
- `<img>` and CSS images: the image loader resolves `blob:` URLs in the document's store
  after the page's CSP (`img-src`) and the embedder's policy allow them; the URL policy
  (`check_request`) still refuses `blob:` for every other caller. CSP matches `blob:` only
  through an explicit `blob:` scheme source, never through `*` or `'self'`. A frame's
  images are checked against the frame's own CSP and the embedder's policy the same way.
- Canvas: a `blob:` image is origin-clean for a canvas of the same document only when the
  image loader decoded it from that document's own store, with the lookup made with the
  store's recorded origin (the loader records this at the decode, not from the URL string),
  and the drawing document's origin is that non-opaque origin. Revoking the URL after the
  decode does not taint the image already decoded (its pixels came from the document's own
  store); a new `<img>` of a revoked URL is broken, and drawing it throws `InvalidStateError`.
  Every other image keeps the earlier rules (`data:` clean, `http(s)` clean only when
  CORS-same-origin, everything else tainted). Frame documents have no canvas image host, so
  drawing an `<img>` there throws `InvalidStateError` (fail closed).
- Classic and module scripts (`<script src>`, `<script type=module src>`, static and dynamic
  imports): resolved on the main thread, when the script is prepared (a module when its
  fetch would start), in the document's own store with its origin; a URL of another document
  or origin, or a revoked one, fails like a network error (`error` event). Before the lookup
  the page's CSP (`script-src`/`script-src-elem`; URL matching needs an explicit `blob:`
  scheme source, never `'self'` or `*`, while a matching nonce, matching integrity hashes and
  `'strict-dynamic'` trust apply as for any script) and the embedder's
  policy (`Destination::Script`) must allow the URL. The source cap of the network path
  applies, and its type rules: a classic script may have no type, a module needs a
  JavaScript type, any other type fails. `integrity` (SRI) is checked against the blob's
  bytes. The script is same-origin with the document (not muted: errors are reported in
  full); a module's `import.meta.url` and base are the `blob:` URL. The redirect hook still
  refuses `blob:` (the network path's `valid_url` is unchanged), `modulepreload` hints stay
  `http(s)` only, and a frame resolves only in its own store.
- Stylesheets (`<link rel=stylesheet>` and `@import`): the sheet cache resolves `blob:` URLs
  in the document's own store with its origin, after the page's CSP (`style-src`/
  `style-src-elem`, `blob:` only by an explicit scheme source) and the embedder's policy
  (`Destination::Style`); `text/css` or no type, at most the 2 MiB sheet cap and within the
  page's subresource byte budget. The sheet is clean (same-origin): its `cssRules` are
  readable. A new use needs the URL live: the cache keeps the sheets each `<link>` used at
  the last collection, so the link that loaded a sheet keeps it after a revocation, while
  another link, or the same link after it named another URL, gets nothing. A frame's sheets
  resolve in the frame's own store (also those of links its scripts insert, collected at the
  frame's next refresh); the parent's URLs fail there.
- `@font-face`: the font loader resolves a `blob:` source in the document's own store with
  its origin (a frame's in the frame's store), when the rule's source is tried, after the
  page's CSP (`font-src`, `blob:` only by an explicit scheme source) and the embedder's
  policy (`Destination::Font`), within the per-font and per-page font byte caps; a revoked
  URL fails like a network error. A `FontFace` object whose source string is `url(blob:...)`
  takes the same path: the URL resolves when the source is tried (at `load()` or first use),
  not when the object is constructed, so one revoked in between fails, and so does a forged
  one.
- Frames (`<iframe src=blob:...>`, `lodestone::frames::load_blob`): the iframe's own `src`
  attribute, which only the document holding the iframe can set (no document reaches
  another's DOM), may name a `blob:` URL (for links and forms see the next item). It resolves when the frames are synchronised (the
  rendering update after the attribute changed), synchronously on the embedder thread, in
  the store of the document that holds the iframe (the page's, or a frame document's own for
  its nested frames), for that document's origin, after its CSP (`frame-src`, else
  `child-src`, else `default-src`; `blob:` matches only an explicit `blob:` scheme source,
  never `*` or `'self'`) and the embedder's policy (`Destination::Frame`); a refusal is a
  block (`ResourceBlocked`, the frame stays empty). A revoked, foreign (another document's or
  frame's store, a same-origin one included) or forged URL, an owner with an opaque origin or
  without a script context (no store), a blob over `EngineConfig::max_document_bytes`, or a
  type that is not HTML, plain text or XHTML fails like a network error: the frame stays
  empty and gets no `load` event, as for other failed frame loads. An untyped blob is sniffed
  like a response without `Content-Type`. The document takes the creator's (the store's
  recorded) origin, never one parsed from the URL string, and, as `srcdoc` does, the
  creator's CSP (header and `<meta>`, as in force when the frame is created; its own `<meta>`
  policies only add), Referrer Policy,
  policy URL (also what its scripts' `location` reports) and base URL; only `FrameHit::url`
  reports the `blob:` URL. Referrer: its referrer source is the `blob:` URL, which Fetch
  strips to no referrer, so none of its requests or navigations sends a `Referer`, whatever
  its `<meta name=referrer>` or an element's `referrerpolicy` says: its loaders (images,
  fonts, sheets, scripts, modules, `fetch`, XHR, `EventSource`) use a transport that clears
  the request's referrer on every request and redirect hop (`net::NoReferrer`), and its
  nested frames, links and form submissions use the `blob:` URL as the referrer source. A
  `srcdoc` or `about:blank` document inside a `blob:` document inherits that. So a page cannot use a
  `blob:` frame to escape its own `script-src` (the blob's inline scripts need the creator's
  nonce, hash or `'unsafe-inline'`), and `*` or `'self'` never admit `blob:` inside it. The
  frame document has a store of its own (it cannot resolve its creator's URLs). `sandbox`
  applies as for any frame: without `allow-same-origin` the document is opaque (it creates
  no URLs; its `postMessage` origin is `"null"`), without `allow-scripts` nothing runs, and
  the flags are inherited. Revocation: a URL revoked before the synchronisation (also in the
  same task that set `src`) leaves the frame empty; a frame that loaded keeps its document
  after a revocation (setting the same `src` again does not reload); a new iframe, or a new
  `src`, of a revoked URL stays empty. The recursion guard sees the `blob:` URL. A
  `#fragment` link inside a `blob:` document only scrolls it (as in `srcdoc`), although it
  resolves against the creator's base.
- Frame navigation to `blob:` by a link or form (`View::navigate_frame`,
  `lodestone::frames::BlobNav`): a link (`<a target>` naming a frame, or a link inside the
  frame) or a `GET` form whose target is a frame may name a `blob:` URL. The navigation
  records the document that started it (the page or a frame document). When it starts, the
  URL is checked against that document's CSP in force (`frame-src`, else `child-src`, else
  `default-src`, `blob:` only by an explicit scheme source) and the embedder's policy, and
  resolved in that document's own store for its origin; the entry is taken then, so a later
  revocation does not undo it. When the frame loads, the embedding document's policy is
  checked too. A refusal by either is a block; a revoked, foreign or forged URL empties the
  frame like a network error. The new document inherits from the document that started the
  navigation (origin, opaque under a sandbox without `allow-same-origin`, CSP, Referrer
  Policy, policy URL, base), as `<iframe src=blob:>` does from its owner. A `GET` form goes
  to its action URL as it is (no query is added, as for `data:`); a `POST` is refused. The
  view itself never goes to `blob:`: a link without a frame target, `_blank`, Ctrl or a
  middle click does nothing, and such a form is refused (`UnsupportedScheme`). A frame's own
  script goes to a `blob:` URL under the same rules.
- Navigation: links and forms follow `blob:` only into a frame (previous item). A frame
  navigation records the document that started it, so the URL resolves in that document's
  own store, never the embedding document's (a child's link cannot reach its parent's URLs).
  Navigation of the view to `blob:` is refused (`check_request` refuses the scheme for
  `Document`).
- Dedicated workers, classic and module, run the document's own `blob:` URLs and same-origin network scripts.
  Both need the embedder's script resource permission and a match in every
  applicable enforced list (worker-src, child-src, script-src, default-src in fallback order);
  a network script also a JS MIME type (HTML asks for it only over HTTP), and
  a `blob:` URL a non-opaque owner, its own store and an explicit `blob:` source. Startup
  rechecks the policy and revocation after the creating turn. A redirect to another origin
  fails. Eval is disabled if the creator disallows it or requires Trusted Types, and in the
  latter case `importScripts` as well.
- A worker has no network, window or page host. Its thread sends owned data to its page, and the
  page makes the worker's requests as its own: the same CSP, policy, origin and cap of 256 per
  document. The page forces the flags that a worker may not choose, so a worker cannot ask for a
  script load, whose bytes skip the CORS check, through `fetch()`. The bytes of a script load go
  to the worker's parser, never to script; errors of another origin's script are generic. The
  policy in a worker script's own response is not applied (the creator's is).
  A module that a worker imports is requested by the page too, under `script-src`, in `cors` mode
  (its text is script's to use, so another origin has to allow it) and with the credentials mode
  the page gave the worker, which the worker cannot change. A worker loads at most 4096 modules,
  16 requests at a time, of at most the page's script budget in bytes together.
  Four workers per view share 16 384 queued messages and 64 MiB across both
  directions. Each has a 64 MiB thread stack, a 16 MiB source cap, the page's deadline
  per turn. A message copies at most 16 MiB (`MAX_DATA_BYTES`).
  See [Dedicated workers](design/DEDICATED_WORKERS.md).
- A view without a transport has no `blob:` URLs: no document there has a tuple origin
  (`load_html` commits an opaque origin, `file:` origins are opaque, `http(s)` needs the
  fetcher), so `URL.createObjectURL` throws `SecurityError` and no loader has a URL to
  resolve.

### Custom element registry

Registry methods check for the original per-document receiver. An object
inheriting its prototype cannot define elements or trigger upgrades.
The registry allows 4096 definitions, 4096 outstanding names and 256 observed
attribute names per definition. Names for registration are limited to 1024
UTF-16 units, and a definition's `disabledFeatures` list is read up to 257
entries; a longer iterable fails with `QuotaExceededError`. Instances and failed upgrades are held weakly, by element: the
document's node limit bounds them. A mutation batch carries up to 65,536
reactions and 16 MiB of attribute data. Excess records and reactions beyond 100
nested calls are dropped; the engine's own limit of nested native calls
bounds the stack. Constructors and callbacks run after releasing the DOM borrow.

### Shadow trees

A closed shadow root is an encapsulation aid, not a security boundary: every
script of the document runs in one realm. The list of constructed sheets that
shadow roots adopt is bounded by 4096 sheets and 16 MiB of text per document,
the sheet lists of all trees together by 65,536 entries, and one `exportparts`
attribute by 256 names. Delegated focus follows at most 16 nested hosts.
Slot assignment is computed when it is read and is linear in the host's
children and the tree's slots. The CSP and the sheet budgets of the document
apply to sheets in shadow trees.

### Simple dialogs

Up to eight requests per top-level page across all its windows. Dialog strings
are truncated at 2048 UTF-16 units. Every sandbox in the ancestor chain must
grant `allow-modals`. Suppressed calls use the same headless return values.

### Dialogs and popovers

The DOM holds at most 32 top-layer entries. Layer changes use the normal
dirty path. Detached subtrees lose layer membership. Focus, pointer hits and
document hit queries exclude content outside the topmost modal and newer layers.
Each invoker stores at most two weak node IDs, one per target attribute. The target
must still share its root. Name lookup uses the existing 1,000,000-node scan bound.

### Buffered streams

Default stream queues allow 1024 chunks and 32 MiB of string or binary
storage per stream. A view charges its backing buffer. Object chunks are
counted by reference. Up to 1024 reads may be pending at once. Each asynchronous
stream iterator also allows at most 1024 outstanding calls to `next` and `return`
combined. Further calls reject with `QuotaExceededError`.

A root abort signal and its followers share 256 active subscriptions across stream
pipes, half-duplex uploads, scheduled jobs and queued Web Locks requests. An operation
over this limit rejects with `QuotaExceededError` before acquiring locks or scheduling
a job. Starting a job or granting a lock releases its subscription. Stream completion
and cancellation release theirs. Interrupts use the private signal
reason, independent of synthetic events, overridden listener methods and event propagation.
Stream, reader, writer and controller brands are distinct. Built-in transforms and tees use
the original controller methods. Stream job ordering uses private promises independently of
changes to a writer's public promise. The implementation never pins a constructor on a
promise supplied by a source, sink or transformer.

A reader's `closed` and a writer's `closed` and `ready` belong to one lock.
Releasing it rejects pending lock promises without discarding writes already accepted.
A new writer observes the pressure of the remaining queue. A pipe keeps at most
one read pending and waits for destination capacity before requesting another chunk.
A zero high water mark therefore stops pulls by the pipe, even on an empty queue.
Strategy weights cannot override the chunk or backing-store limits. Internal pipes
observe both ends while blocked and keep their read results off page prototypes.
Cancellation and abort use the original stream operations and release both locks.
A tee keeps internal reads private. Cancelling one branch waits for its sibling or
for the stream to end. Cancelling both forwards their reasons in branch order and
settles both promises from a single cancellation of the source.

### Canvas 2D

Canvas backing storage is limited to the image decoder's maximum side and pixel count,
with the pixel budget shared by the document. The `width` / `height` attributes are parsed
with the HTML rules for non-negative integers in time linear in the attribute length, saturating
at `u32::MAX`. The DOM keeps taint alongside each bitmap.
The core reports the origin status of the decoded image. Unknown provenance fails closed.
A `blob:` image is clean only when decoded from the drawing document's own store (see
"`blob:` URLs").
No JavaScript drawing state can declare a bitmap origin-clean. Paths have at most 262,144
commands, with 32 clips, 64 saved states and 256 stops or dash entries. The options of a
draw command (gradient, dashes, text, shadow, filter) are capped at 1,048,576 UTF-16 units
and text at 16,384 UTF-8 bytes. Paths and clips are native objects that the JS heap limit does
not see: together a context's hold at most 4,194,304 commands and points (some 100 MB). At the
limit the context collects its garbage, and then throws `QuotaExceededError`. One clip mask,
the size of the canvas, is kept per context.

### CSS Font Loading

The registry retains at most 2048 face identities per document, including removed
ones. Constructor sources have a 262,144 UTF-16 unit limit and individual descriptors
4,096. Binary data is copied under the core's 16 MiB per face and 64 MiB total caps.
The loader charges encoded bytes against the same budget as CSS faces and uses the
same WebFont parser. URL sources go through the existing Font destination, policy,
CSP, CORS, credential and redirect checks. The registry only exposes descriptors
and status to script, never a stylesheet's source URLs or the fetched bytes.

### Pointer boundaries

The view retains at most 128 element IDs for boundary events per pointer and
checks the frame generation before reusing a target. Layout-induced crossings run
at most once per pump.

### Validation and form-associated elements

The document retains at most 4,096 custom errors of 4,096 bytes and 4,096 associated
elements. Their aggregate submission values have a 16 MiB budget (file contents are not copied into them) and at most 1,024
entries per control. Each custom state set has up to 64 names of 128 bytes.
Its backing set is private so a borrowed Set method cannot skip those checks.
Submission and restoration snapshots together use at most 32 MiB per realm, room for 16 MiB of files,
(32 bytes per pair, two per UTF-16 unit plus file bytes, with a shared
submission and state list charged once). Same-document history keeps at most
32 of those snapshots within a separate 4 MiB budget, including 32 bytes per
saved control. Oldest snapshots are evicted first.
Form patterns use a linear matcher, 1,024 bytes of source, nesting 32 and 32 KiB of
compiled state. Pattern matching rejects values over 65,536 bytes. Unsupported or
invalid patterns are ignored. Validation shares the existing bounded control scan.

### Editing, data transfer and host permissions

Every non-opaque permission request is first answered by
`EmbedderDelegate::permission_request(origin, request)` (`Allow` or `Deny`, denied by default)
before a script sees a result: `Deny` refuses the request (for `beforeunload` it means no prompt,
so the document may still leave; only `Cancel` from an allowed handler keeps it), while `Allow`
uses the answer of the permission handler installed with `View::set_permission_handler`, or
grants the request when there is none. `AllowAll` stays navigation-only and denies permissions,
so headless views deny every request unless their delegate allows it. The `WebPermission` event
stream stays for requests with a handler. The view records the delegate's answers in a bounded
list (`View::permission_decisions()`): at most 256 records and about 1 MiB of origin and request
data (`MAX_PERMISSION_DECISIONS`, `MAX_PERMISSION_DECISION_BYTES`), oldest dropped first; one
larger request is recorded alone. Requests from opaque origins are refused without asking and
not recorded.
Clipboard writes, sharing and fullscreen require a host grant and an unconsumed
primary pointer press or non-shortcut key press that activated the requesting window.
Transient activation expires after five seconds of monotonic time. Compatibility
mouse and click events do not renew it. Synthetic events cannot grant it. Activation
crosses frames only as HTML's activation notification allows, and one use consumes it
in the whole tree (see "User activation across frames"). Opaque contexts cannot call the handler. Every embedding iframe
must have allowfullscreen. Requests are capped at 128 per document and clipboard
strings at 64 KiB. Clipboard writes accept one item with up to two representations.
PNG bytes take precedence and are limited to 1 MiB. The binding checks the PNG
signature only. Hosts must treat the bytes as untrusted. External drops take up
to 512 KiB of UTF-8 and 32 host files totalling at most 16 MiB (the `Blob` limit, so that a
photo can be dropped). File names and MIME
types have the same 255-byte limits and path checks as file selection.
Protected drag events expose types only. File construction is deferred until the target
accepts the drop by canceling dragover.
A drag store has at most 64 items including files and 524288 UTF-16 code units of text.
Script may add genuine File objects in write mode, up to 32 files and 16 MiB of file data.
Each script file name and MIME type is limited to 255 UTF-16 units. Host file checks
still apply independently to external drops. Earlier event facades close after dispatch.
A FileList copied into a file input during an accepted drop retains the permitted files. Editor traversal stops at 8192 nodes and a single insertion at 65536 code units. Editing commands read the caret element's computed style, walk at most 512 ancestors and 8192 siblings, clone at most the DOM's bounded inline ancestor path into a new paragraph, and mark empty-block `<br>` placeholders in a private WeakMap keyed by the created nodes.

### Performance timeline and messaging

A realm has up to 64 registered PerformanceObservers with 512 queued entries each.
One observe call accepts at most 128 entry type names, including unknown and
duplicate types. Conversion stops and throws QuotaExceededError on the next item.
Until first use the native queue retains early timings, reserving eight slots
for navigation milestones and paint. The resource
buffer defaults to 250 and setResourceTimingBufferSize is clamped at 1024. Native batches
have at most 512 entries with names up to 4096 bytes. Times retain the coarse clock resolution.
No unfiltered response headers reach the timeline.

Resource Timing detail is decided in `lode-net`, never in script. The redirect driver runs the
Fetch TAO check on every response, redirect responses included. One failure is final, so a
later hop that sends `Timing-Allow-Origin: *` cannot restore access. After a redirect back
from another origin the request origin is serialized as `null`. A request without an
initiator matches only `*`. The only reader is `ResourceTiming::report`, which applies the
filter before any value leaves the network layer. After a failed check an entry keeps its
start and end times. All other phases and the transfer, encoded and decoded sizes are 0. This
is stricter than Fetch for a CORS response, which hides only the times there. An opaque
response reports status 0 and no body sizes even with timing allowed. A cache hit has
transferSize 0, so no network transfer is implied; the HTTP cache is partitioned by top-level
site, so a hit only reveals a load made under the same top-level site. TAO values are split as
Fetch's "get, decode, and split" (a comma inside a quoted string does not split). transferSize otherwise adds Resource
Timing's fixed 300 bytes instead of the real header length. A page with an opaque origin
(`load_html`, error pages) still sends its base URL's origin as the initiator of image, sheet
and font requests, so its entries are redacted entirely, whatever the check said. That
redaction is at the top-level view's call site. Frame loaders do not report entries yet; their
requests already carry the frame document's real origin as initiator (opaque for a sandboxed
frame without `allow-same-origin`), so the TAO check would see it.

A view has 128 channel endpoints, up to 16 objects in a transfer (ports and `ArrayBuffer`s; the
buffers are detached only once the whole message is copied) and 1024 bytes per broadcast name.
`structuredClone` takes buffers only. The 4096-message queue includes paused ports. Each message has the budget of
`structuredClone`, and the queue holds at most 64 MiB of charged payload. A pump delivers up to 64
messages. The window tree checks owner identity and target origins. A closed or replaced window
cannot accept a transfer. Opaque contexts cannot reach any broadcast subscribers.

### Stream compression, cryptography and structured values

- CompressionStream and DecompressionStream allow 32 simultaneous codecs per realm.
  Input per stream is at most 1024 chunks and 16 MiB. The native output sink enforces a
  16 MiB decompressed ceiling (the `Blob` limit; 256 ordinary chunks of 64 KiB fill it) and expansion up to 128 times the input received so far.
  Encoded output allows another 4096 bytes for framing. The existing stream queue limits
  still apply. Corruption, missing stream ends and excess data stop the stream.
- Only a nonopaque origin with a complete chain of potentially trustworthy window origins
  gets SubtleCrypto. The signal comes from the window tree and the existing network policy.
  Key material stays in native opaque handles, whose secret bytes are overwritten when the last
  copy goes. A structured clone of a key, to a worker or into IndexedDB, shares the material and
  what may be done with it; script never sees the bytes of a key that is not extractable. The
  copy never leaves the process or reaches a disk: IndexedDB is in memory only.
  A realm may hold 4096 keys, and the material of a key counts against the size of a clone.
  Secret keys, salts and `info` have at most 4096 bytes. A JWK
  `key_ops` array is limited to 64 entries. Each BufferSource is at most 16 MiB. PBKDF2 gives at
  most 512 bytes and runs at most 2000000 iterations summed across output blocks, which is what
  the common advice for passwords needs (600000 with SHA-256, 1300000 with SHA-1) and blocks the
  page for up to about 1.7 seconds. HKDF gives at most the 255 hashes of RFC 5869. RSA keys are
  generated with at most 4096 bits, which takes a few tenths of a second.
  Private key operations use constant-time arithmetic (D35).
- URLPattern allows 4096 UTF-16 units across pattern components after canonicalization.
  Generation accepts at most 8192 UTF-16 units across the enumerable group names
  and values combined and produces at most 8192 units in the generated component.
  Individual URL inputs, generated expressions and match components have a limit of
  8192 units. Each expression allows 32 captures, nesting 24 and a 64 KiB compiled
  size limit in regex-lite. Local named groups are validated and converted to
  non-capturing groups (at most 32 per custom expression). ASCII set operations use
  128-bit masks, at most 24 levels and the same 8192-unit expression limit after
  expansion. Page-supplied expressions never run in the JavaScript regexp engine.
- Script XML uses the 4 MiB markup input and 16 MiB serialization budgets. It accepts
  4096 XML nodes, depth 128, 128 attributes per element including new namespace declarations,
  1024-byte names and 4096-byte namespace URIs. The parser permits at most 1 MiB
  of namespace URIs stored on expanded element and attribute names per document,
  counting repeated references to inherited bindings. Generated declarations count
  towards the serialization limit. Up to 16 inert documents share
  the parser registry. DTDs are disabled. The XML parser has no resolver or scripting hook.
- ARIA references accept 256 targets or IDs per property. Detached ID lookup walks at most
  8192 elements per ID. Internals defaults allow 4096 UTF-16 units per string.
- Typed OM allows 32 numeric operands or conversion units, 128 math nodes per expression,
  keywords of 4096 units, up to 256 list entries per operation and 65536 UTF-16 units of
  input, joined list text (including separators) or serialized math per value. Normal inline
  style limits and CSP still apply.

### Cookie Store, keepalive and IndexedDB

The document cookie serializer supplies both the text and Cookie Store metadata. Selection,
HttpOnly, path, domain, SameSite, transport and header size decisions are shared. Cookie Store
actions use the active document URL only (up to 4096 units for a supplied URL). Set and delete
go through the document setter and the existing 4096-byte jar limit. Events compare only
visible entries. What a frame has is under the rule for frames above.

Beacon and keepalive share a 65536-byte pending body budget per document, charged in bytes
after encoding and released on completion or abort. Request construction, header filtering,
CORS safelisting, connect-src, redirect and embedder decisions belong to the script Fetch host.
Dropping the host cancels pending requests as before.

IndexedDB uses the same origin and engine lifetime as in-memory local storage. Up to 64 origins
have separate areas. Each is capped at 64 MiB, or at the configured storage byte quota when that
is below the web storage maximum, with up to 32 databases and 65,536 records in total. A schema
copies at most 64 KiB and each record (value and key) at most 16 MiB (`MAX_DATA_BYTES`). Index
entries count towards the bytes. Records are kept natively in key order. A transaction copies
none of them when it begins: it holds only its own changes, which may reach twice the area's cap
(plus 64 KiB) before a request fails, and a commit applies them only if the result fits and no
other commit changed the database since. After such a commit every read or write of the older
transaction fails with `AbortError`. Each request is answered in a task of its own, and a transaction
takes requests from its creation, or an event of its, until the microtasks after that are done. A
transaction that writes waits for those of other documents on the same database, and they for it. A
document that is gone holds nobody up, and one whose transaction does not end does so for ten seconds;
the commit's own check decides then. Each database allows 16 object stores with 16 indexes per
store. Names and key paths allow 256 UTF-16 units. Key-path lists allow 16 paths, keys allow 8192
string or binary bytes, 256 components, arrays of length 32 and depth 8. Multi-entry indexes
allow 128 values per record. A record whose index keys are over a limit is refused by a unique
index; another index accepts it and then fails every read. One read returns at most 65,536
results; a read with a count stops there, and `count()` and cursors hold no result set. A value
is copied out only when it is read, and record fields are cloned on first access.
A realm holds up to 256 open connections. An additional open fails with
`QuotaExceededError`. Closing releases a slot once pending transactions finish.
The 4,096 queued operations or transactions per realm include blocked upgrades and
deletions. They wait for connection release without polling or retaining records.
A transaction queues 4,096 requests at once and allows 65,536 requests in total including
cursor steps. Binary keys are charged for the actual view span before copying, even
when the page shadows buffer properties. Schema limits are
checked again after reading options and converting names. Mutators check the receiver brand.
Only cloned keys and values leave the transaction, including in cursor reads.
Each transaction reuses handles for the same store and index definitions. Deleting and
recreating a name leaves the old handle invalid. Already queued requests retain their
original targets. Only upgrade transactions can rename stores or indexes. For rollback
they keep a single copy of the original names and definition references, bounded by the
same store and index limits regardless of how often the schema changes. The handle
cache and rollback information stay in the realm and never enter the stored schema.

### Paths, bitmaps and inline SVG

Path2D uses the SVG parser with a 65,536-byte path source and 8,192 segments;
a path that script builds or composes has the 262,144 commands of "Canvas 2D". Bitmap crops and resizes have a 16,384 px side,
4,194,304 pixels each and 16,777,216 live pixels per realm including pattern
snapshots. Blob input and PNG export are bounded by 16 MiB, raster decoding
by 64 MiB of allocation. Native handles carry origin cleanliness through
cropping, resizing, pattern creation and drawing. Closing a bitmap releases
its charge. No JS property can mark a snapshot clean.

At most 64 outer SVG roots are serialized per page pass. The snapshot budget
is 2 MiB total, 1 MiB per root, depth 48, 4,096 visited nodes and 128 attributes
per element. Only flat author sheets approved by the loader are considered
for SVG presentation rules, up to 64 KiB per sheet and 64 KiB per snapshot
before escaping. Media gates still apply. The image rules limit remains 128.
Numeric nth-of-type matches are limited to 128 within 256 sibling visits.
Pattern tiles charge the renderer's existing layer and expansion budgets.
Shape measurement uses 64 KiB, 128 XML nodes and 8,192 path
segments. The snapshot excludes scripts and foreignObject and respects blocked
inline styles. It goes to the isolated SVG decoder under its existing limits
and the shared decoded-image budget. No new resource loader is involved.

### Touch, visibility and scrolling

Touch input is opt-in. The default is zero active contacts, the maximum
is 16 per view and per TouchList. Non-finite points, unmatched identifiers
and contacts in subframes are ignored. Only the host input path can create
trusted pointer and touch events. A single uncancelled tap within six CSS
pixels may enter the existing mouse activation path. CSS touch-action none
on the target or an ancestor suppresses panning.

Hidden views stop animation frame callbacks and apply a 1,000 ms minimum
timer interval. At most 32 scrolling boxes can animate at once, with
additional requests falling back to instant scroll. Up to 256 scrollend
targets are tracked, using the existing 128-box scroll delivery batches.
Scroll snapping builds at most 4,096 snap targets per document
(`MAX_SNAP_TARGETS`, in tree order; further elements with
`scroll-snap-align` are ignored) in one iterative walk of the DOM and one
of the layout tree, one snap position per applicable axis and target; each
scroll event walks only the snap containers of the document and clamps
every offset to the scrollable overflow area. All arithmetic is finite
and the proximity threshold is half the snapport on that axis
(`SNAP_PROXIMITY_FRACTION`). A re-snap after layout walks only the old
and new snap groups and their positions, bounded by the same 4,096 targets
and the scroll containers, keeping every offset clamped and finite.

### Custom text highlights

The registry holds up to 32 names of up to 128 UTF-8 bytes. Each Highlight
accepts 64 distinct ranges and the document can register 256 range entries
including repeats under other names. Live entries count toward the existing
position budget. Invalid static endpoints do not produce paint commands.
The cascade indexes at most 32 distinct highlight names and computes
highlight declarations for up to 4,096 elements at a time. Painting has
a two-million-step projection budget (boundary conversion, interval tests
and ancestor style lookup), at most 16,384 spans, and at most 32 spans
per shaped fragment. Excess spans are omitted. Only text paint properties
are taken from these rules. `::target-text` passage marks look up their
inherited highlight style along the flat tree under a two-million-step budget
(the same limit, charged separately per marking pass).

### HTML collections and image events

Table lists are pinned live views bounded by the DOM. The select and options collection
setters and `add()` check growth against the same 512-node scan as reads,
selection, validation and submission. Each direct child costs one visit,
as does each child of a direct HTML optgroup, including text and comments.
Moves reuse their old visits. An edit that needs more visits throws
`QuotaExceededError` before insertion. Markup and general DOM methods can
still create longer lists. A length change on a truncated list throws until
the excess nodes are removed. Padding checks the destination's
node and depth budgets, the incoming node's document and the hierarchy
before it adds any nodes. Collapsed option text is capped at 16 MiB of
UTF-8. Radio lists use the existing bounded form owner search and read
the checked state from the controls. Output token lists use the same limits
as classList.
Up to 4096 pending decode promises are retained per context. The active document
also tracks up to 128 weak image IDs created by script for detached source
selection. Untracked images can load normally on insertion. Unpinned nodes
and template contents are excluded. The page loader serves connected images
first and applies its existing origin, CSP, CORS, referrer, byte and request
limits. An abandoned detached request still consumes a request attempt. A
running fetch occupies its slot until cancellation is acknowledged. Shared
requests continue for other consumers. The image loader reports one terminal
event per synchronized choice in batches of 128. Event
tracking is bounded by the document's image nodes. No image bytes are exposed.
Video posters can reuse an already decoded image with matching request mode.
Media source and poster properties never start a request.

### Task and rejection delivery, page locks and storage estimates

The rejection tracker retains at most 128 unhandled, 128 notified and 128 late-handled
promises per context. Events for unknown or muted origins are suppressed. Dispatch runs
under the normal evaluation limits and reporting an error inside a handler cannot recurse.
Signal composition accepts 128 inputs and at most 128 distinct roots after flattening.
Each root retains at most 256 dependent signals across Request and `AbortSignal.any`.
A composite is removed from every root on the first abort. A subscription on a
composite counts against each of its roots. A realm may queue 4096 prioritized tasks, also
charged against the ordinary timer limit, with delays up to 2,147,483,647 ms.
Web Locks has 1024 held and 1024 pending requests with names up to 1,024 UTF-16 units.
State belongs only to the realm and never crosses a document or frame boundary.
Storage estimates consult the same origin check and backend quotas as Web Storage and
IndexedDB. Hardware concurrency stays at 2, languages at en-US and en. The screen
dimensions are the viewport rounded to 100 CSS pixels (minimum 100), depth 24.
Connectivity is an explicit host hint and reveals no network probe.

### Geometry, grouping rules and offscreen bitmaps

A matrix holds 16 double-precision entries. Transform strings accept up to
16,384 UTF-8 bytes and 32 functions with absolute lengths. CSS.supports
takes up to 16,384 UTF-8 bytes and 4,096 tokens, CSS.escape up to 16,384
UTF-16 units. Grouping and page rules share the existing sheet, rule and
nesting budgets and origin checks. Offscreen surfaces use the same DOM
bitmap and image budgets as canvas (16,384 per axis, 33,554,432 pixels).
Only resizing or replacing the backing bitmap clears its taint. Transfers
preserve taint on the returned image. PNG conversion checks readability.

### Pointer and text input

Only host pointer events create contacts, at most 32 per context, with
one pending and one current capture each. Pointer lock consumes native
activation, a permission request and an affirmative host response. Detached
owners lose capture and lock. IME updates and commits accept at most 65,536
UTF-8 bytes each and use the existing editor limits. Caret queries reuse the
selection walk (at most 250,000 text fragments), without retaining a layout.

### Host devices and pickers

Secure-context device requests use WebPermission and the existing 128-request
page budget. No host means no grant. Explicit notification permission, sharing,
vibration and pickers consume trusted activation. A page may keep 16 open
notifications (8,192 UTF-8 bytes of title, body and tag), 16 location watches
(one poll per second and a single cached position), 65,536 UTF-8 bytes per
share, or 99 vibration steps of at most 10,000 ms each. Position timeouts and
maximum ages are unsigned milliseconds. Only credential-free HTTP(S) share
links are offered to the embedder.

Pickers accept 4,096 UTF-8 bytes of filters, at most 32 files and 16 MiB of
file data per selection (the `Blob` limit, so that a photo can be chosen), 255 bytes per basename and type, or 128 bytes of
date, time or color. No filesystem access occurs. Standard Blob storage
limits still apply. At most 1,024 input controls per script context can hold a
nonempty selection, including assignments of the same FileList. At the limit
a new selection throws QuotaExceededError without changing the control.
Replacing a selection or clearing it is still possible. The selection store
uses weak document identities and generational node ids, never filesystem
paths. The native multipart encoder enforces 1,024 parts and
16 MiB including framing before the Fetch host checks a request. Native
multipart form navigation uses the same encoder and caps, and reads the
selected bytes only from this store (see form controls part 3).

### Session navigation and departure

The Navigation API mirrors at most 256 entries from this document. It
copies state through the existing 1 MiB structured history codec. URL,
action and history limits are shared with location and history. Only one
operation is pending and at most 32 intercept handlers may be registered on
one navigate event. A handler can edit only a URL the core allows history
to rewrite. A real load still uses the navigation delegate.

Window names accept up to 4,096 UTF-8 bytes and survive only a same-origin,
non-opaque document change. A beforeunload handler can request a host
confirmation only after trusted activation and with modals enabled. A
missing answer permits navigation. Only an explicit Cancel keeps the page.
`location.ancestorOrigins` is fixed when a document is created from its parent's list and the
iframe element's `referrerpolicy` (HTML "internal ancestor origin objects list creation steps"):
`no-referrer`, or `same-origin` with a cross-origin parent, masks the parent and each further
ancestor same origin with it as an opaque origin (`"null"`). The list holds at most 256 origins
(nearest first) and later navigations of an ancestor do not change it; the `Location` returns
the one cached `DOMStringList` of that `Location`, and a `DOMStringList` holds at most 65,536
items.

### View input and autofocus

Autofocus considers up to 10,000 eligible elements once per document, using one
layout lookup for the whole candidate set. `accesskey` scans the page document once
per key press in tree order (bounded by the document node limit) and runs one
synthetic click; frame documents are not searched. Change detection retains the
initial bounded value of one text field until commit, script assignment or reset.
Mouse boundary paths keep the existing limit of 128 elements per side.

### Form events, details and restoration

The document queues at most 1,024 distinct details elements per checkpoint.
FormData holds up to 1,024 pairs and a combined 16 MiB of file bytes and
text code units. The internal JSON bridge accepts 8 Mi UTF-16 code units for
escaping overhead. Submission checks the normalized entry list and the encoded
request against the native 16 MiB limits. Associated controls have a combined
32 MiB allowance for live values and restoration data, counting two bytes per
text code unit including filenames, file sizes and 32 bytes per pair. File
sizes come from internal blob data even if script overrides the size getter. Same-document history keeps
up to 32 snapshots within another 4 MiB. The native custom-entry cap still applies.

### Numeric control conversion

Calendar fields accept positive years with four to six digits within the
ECMAScript time range of ±8,640,000,000,000,000 ms. Fractional seconds have
at most three digits. Stepping uses arithmetic and a bounded year search,
independent of the requested step count. Existing control size limits apply.

### Document and hyperlink bindings

HTML parsing and replacement reuse the 4 MiB input, tree depth, document and
node limits. Serialization retains the 16 MiB output limit, including escaping
and XML namespace declarations. Rel lists use the class token limits.
The final request's already-filtered referrer is passed to the document.
No navigation or additional network request is performed by link reflection.
Setting document.domain always raises SecurityError.

### Byte streams and text conversion

Each readable byte stream has separate 32 MiB budgets for queued chunks
and pending reads. Both queues are limited to 1,024 entries. A subview
charges the full backing buffer. This includes caller-supplied buffers
and automatic allocation. A source request retained after reader release
continues to count against both pending limits. Requeuing copies only its
filled prefix. A tee forwards only the producer's written bytes from a BYOB
request to the other branch. Transferring a buffer detaches the old view.
Each tee branch has its own queue limits. Overflow errors the branches
and cancels the source. Text decoding accepts at most 16 MiB per input.
A body and a `Blob` are read as streams in parts of 1 MiB.
The decoder retains the encoding's incremental state across chunks.
The encoding stream holds at most one trailing high surrogate.

### Document, language and media bindings

Pages have no `SharedArrayBuffer` constructor: shared memory makes an exact clock for side channels, and
no page here is isolated from other origins (`crossOriginIsolated` is `false`). Shared
`WebAssembly.Memory` is not supported either.

Locale handling uses the fixed navigator language en-US. No system or network
locale lookup runs. The default time zone is the machine's (D34): its name is read from `TZ`,
`/etc/localtime` or `/etc/timezone`, and a page can see it. Locale lists take up to 64 names of 128 UTF-16 units. Formatting a list
accepts 1,024 entries and 65,536 units including separators. Collation accepts up to 65,536
units per operand. Segmentation accepts 65,536 units and 16,384 parts.
XPath bounds each expression to 4,096 units, 512 tokens and 32 nesting levels, each set to
1,000,000 nodes (as many as a document can have), a comparison of two sets to as many pairs and
the traversal of one evaluation to 16,000,000 visits. Concatenation,
substring, string-length, normalize-space and translation work are bounded to 1,048,576 units
or comparisons. The lazily installed NamedNodeMap caches at most 1,024 Attr wrappers per
element, matching the attribute count limit. XPath uses the same cache.

Created documents share the inert parser's 16-document budget. Doctype public and system
identifiers share 16 KiB. Whole-text reads stop at 16 Mi UTF-16 units. State-preserving moves
require a common tree. Host-approved local search reads up to 1 MiB of text for a 1,024-byte
query and reveals up to 256 ancestors. A streaming prefix search retains a table and a ring
of node IDs bounded by the lowercased query length. Block boundaries reset the match.
Headless views refuse search through this entry point. Auto content uses one extra viewport
on every edge for paint and hit testing. Its geometry stays in the normal layout budget.
Media selection requests no playback bytes. Inline text tracks take up to 196,608 encoded
units and 65,536 decoded units, 512 cues per track and 32 tracks per media list. Script-created
tracks use the same limits. A track holds at most 65,536 UTF-16 units of cue identifiers and
text combined, including edits. A label or language passed to addTextTrack takes up to 65,536
units each. A refused insertion leaves the cue with its previous owner. At most 128
image decode waits are queued. Only the image loader decides which candidate is decoded.

### Canvas effects, CSS registrations and in-page reports

Canvas filters and conic gradients use up to 2^24 pixels of temporary surface per layer.
The CSS filter grammar and painter enforce their existing chain, blur and work limits.
Filter strings take 1,024 bytes. Spacing accepts at most 32 characters of px text.
Typed lists take 256 components and 65,536 units of serialized text. Script registrations
share the 256-property ceiling and have 256 KiB of source per document. Names and descriptor
bodies each take at most 16,384 UTF-16 units. Registrations are held to no `style-src`, like constructed sheets.

A native refusal queue carries up to 64 entries with 4,096-byte URLs. Redirects to another
origin expose only its origin. Other non-HTTP schemes expose the scheme alone. Credentials
and fragments are removed. Reports share the refusing CSP text (up to the existing
16 KiB header limit). Policy metadata never participates in constraint deduplication.
The effective source list must opt in to samples, capped at 40 Unicode scalars per
report. Dynamic compilation discloses its source file, position and sample only when the code
that compiles is the page's: a page location is in effect and every script frame on the stack
is the page's (`origin::stack_is_page`). A muted function the page calls directly runs under the
page's location, so the location alone is not enough; its `eval` or `Function` is reported with
the directive and the policy only (no file, line 0, column 0, no sample), as is any muted or
unattributed compilation.
Later inline-style checks use at most 4096 node and attribute visits per mutation batch,
coalescing changes to the same node and style kind. Missing or over-limit metadata is
omitted. A document retains 64 recent reports and 32 observers, each
with 32 type filters and 64 pending reports. No report transmission runs. Trusted Types
factories take 64 policies of up to 256 name units and 1,048,576 units per value. Brands grant
no privileges. HTML sanitization uses the parser's 4 MiB input bound and up to 256 configuration
names, including per-element attribute lists. Each name or namespace takes up to 128 UTF-16
units within a 16,384-unit serialized configuration. The isolated tree is cleaned before
import. No configuration enables foreign content, active markup, event attributes or script URLs.

### Accessibility, peripherals, speech and stream uploads

All host requests pass the delegate's permission hook and, when installed, the document
permission handler, under the existing 128-request budget.
Announcements accept 1,024 bytes and eight messages per second. Headless announcements
are dropped. The gamepad interfaces and polling method are exposed only in secure contexts.
Snapshots require a host-confirmed physical button press.
At most four slots with 128-byte IDs, 16 axes and 32 buttons are sampled. Axes and button
values are clamped. Haptics need a reported actuator and an explicit grant and stop at
5,000 ms. A disconnected or replaced pad's actuator cannot target a new device in the same
slot. The current actuator identity is checked after option conversion. Speech accepts 32 voices with 128-byte names, 64-byte languages and 256-byte URIs.
Each utterance takes at most 8,192 bytes of text. The queue holds 16 entries. Speaking
consumes transient native activation. No synthetic event can supply it.

Fetch accepts up to 16 concurrent stream body reads across half-duplex requests and
script-created responses. Body readers consume at most 4,096 Uint8Array chunks and 16 MiB
total per read, the limit of a request body and of a `Blob`.
A busy reader pool refuses the next read before locking its source.
Direct stream access uses the ordinary queue limits. Fetch clones copy byte chunks
between active branches. Uploads are buffered before core validation and dispatch.
Streaming bodies cannot use keepalive or no-cors. Keepalive and beacons share the existing
65,536-byte in-flight budget. Each signal supports up to 256 dependent request signals.
Upload interruption uses the same private subscription pool as stream pipes. The host
receives bytes only after the read completes and the abort state is checked again.

### JavaScript evaluation gate (`lode-js`, D11)

`crates/lode-js` was an evaluation crate; `lodestone` now depends on it behind the opt-in
`EngineConfig::scripting` flag (see "Scripting in `lodestone`" below). Its caps
(measurements in `docs/design/JS_GATE.md`):

- Source size: 1 MiB (`Limits::max_source_bytes`), checked in bytes before parsing.
- Parser stack: source is refused before parsing when bracket nesting exceeds 1024 (`max_nesting`) or
  a run of prefix-operator characters exceeds 128 (`max_operator_run`). The scan is lexical and does
  not cover every recursive construct. What keeps the stack safe is the parser's own guard: it throws
  a `SyntaxError` before the thread's stack ends, whatever nests (brackets at the limit, a
  100 000-long `a?b:` chain). Scripts still run on a thread with a large explicit stack (64 MiB or more).
- Runtime: the engine (D21) bounds recursion itself, in plain calls and through native code, and
  throws a `RangeError` that the page can catch. This is tested on a worker's 64 MiB stack in a
  debug build, for each kind of native call. `Limits::recursion_limit`, `native_recursion_limit` and
  `stack_size_limit` are kept in the API and not enforced. `loop_iteration_limit` counts all loops
  and calls of an entry together and is off by default: the deadline stops loops.
- Wall clock: 1 s deadline. The engine checks it in bytecode and inside long native calls (`sort`,
  `fill`, regular expressions), and no `catch` or `finally` of the page sees it. The context is
  poisoned afterwards and must be dropped.
- Strings end at 2^29 - 1 units with a `RangeError`.
- **Not bounded**: memory. The engine has a heap cap (`HeapLimits`) that `lode-js` does not set yet,
  so a script can take what it can allocate before its deadline, and an allocation failure aborts
  the process. That needs the sandboxed renderer or an address-space limit (D12).

#### WebAssembly (`lode-wasm`, D32)

A module is hostile input and so is what it does when it runs. `wasmparser` validates it before
anything else reads it, and the interpreter is safe Rust: an index that validation should have ruled
out would be a panic, not a read outside a memory.

- **Policy**: compiling needs `'wasm-unsafe-eval'` or `'unsafe-eval'` when the CSP governs scripts,
  in a page and in its workers (`Csp::allows_wasm`). `validate` compiles nothing that can run.
- **Size**: 64 MiB for a module; the validator's own limits on functions, locals and types.
- **Memory**: the memories of one context hold 1 GiB together, each grow is checked against it, and a
  table 10,000,000 elements.
- **Time**: a module asks the script's deadline each 65,536 jumps or calls, also in its start
  function; filling and copying memories and tables, and calls out of the module, count as many
  (`crates/lode-wasm/tests/time.rs`). No `catch` of the page sees that stop.
- **Stack**: calls use a stack of their own (1,048,576 values, 50,000 calls deep) and end in a
  `RangeError`; calls that go through script are bounded by the script engine's stack guard.
- **Sharing**: a module reaches only its own memories and what the page gave it. The page cannot
  detach or transfer the buffer of a memory. There is no shared memory, so no clock from a counting
  thread.
- **Tests**: the specification's tests (`crates/lode-wasm/tests/spec.rs`), the interface
  (`crates/lode-js/tests/web_assembly.rs`) and the fuzz target `wasm`, which runs damaged and valid
  modules.

#### Event loop and DOM wrapper caps (`lode-js`, phase 7 groundwork)

`lodestone` hosts one `EventLoop` per scripted page: parser-inserted scripts run through
`EventLoop::run_script_now`, timers, `requestAnimationFrame` callbacks and promise jobs from
`View::pump` (caps below, and under "Scripts of a page"). These bound a script
(`LoopLimits`, `lode_js::dom`):

- Queued tasks: 1024 (`max_tasks`); `queue_script` returns `QueueError::Full` beyond it.
- Live timers: 4096 (`max_timers`); `setTimeout` / `setInterval` throw a `RangeError` beyond it.
  Timer ids are never reused and stop at 2^31 - 1. A timer delay is clamped to `i32::MAX` ms; a
  timer nested more than 5 levels deep waits at least 4 ms, so a self-re-arming `setTimeout(f, 0)`
  cannot spin. Extra `setTimeout` arguments: 64 (`max_timer_args`).
- Promise jobs queued: 524 288 (`max_microtasks`); one more drops the job and **poisons** the
  context. Promise jobs per microtask checkpoint: 2 000 000 (`max_microtasks_per_checkpoint`), one
  more poisons the context. The checkpoint also checks the task's wall-clock deadline between jobs (a
  single long job is still only bounded by the gate's limits), and that is what normally stops
  `function f(){ Promise.resolve().then(f) }`: the counts are for a host without a deadline. They
  were 65 536 and 100 000, but the code sandbox of react.dev unpacks its files with an `await` for
  each value: 408 000 jobs, 161 000 of them waiting at a time.
- Tasks one `run_until_idle` / `run_until` call runs: 10 000 (`max_tasks_per_run`); the rest stay
  queued, so the host regains control.
- Queued `requestAnimationFrame` callbacks: 512 (`max_animation_callbacks`); one more throws a
  `RangeError`. Ids are never reused and stop at 2^31 - 1. `queueMicrotask` shares the promise-job
  caps above.
- Unhandled rejections: at most 128 promises are tracked between two task ends and 128 messages
  wait for the host; more are dropped (a script can reject without bound).
- `performance.now()`, `Event.timeStamp` and `performance.timeOrigin` are **coarsened to 100
  microseconds** (`PERFORMANCE_RESOLUTION_US`) and the clock they read is the embedder's `pump`
  clock, not a high-resolution timer, so script cannot time other origins' loads or CPU side
  channels to the microsecond. During a task that clock moves in whole milliseconds
  (`EventLoop::follow_time`): that is the resolution of `Date.now()`, which is the engine's own
  (wall clock). A finer clock must not be added without revisiting this.
- Every task (script or timer callback) runs under the gate's `Limits`, including the deadline;
  a task that exceeds it, or a microtask overflow, poisons the context and the loop stops.
  Timer callbacks are entered through a bytecode trampoline so that the deadline reaches them.
- DOM wrappers: `getElementById` looks at the elements that have the id (an index the document
  keeps, of at most twice as many entries as there are ids), and walks the document at most once
  when several have it; attribute names at most 1024 bytes, values 1 MiB, 1024 attributes per element; `setAttribute` rejects names with
  whitespace, control characters or any of `/ > < = " '`. A wrapper holds one pin on its node, so a
  script can keep at most as many nodes alive as the document has. A wrapper of a freed node throws
  (`InvalidStateError`); a document borrowed by the host makes wrapper calls throw instead of
  panicking. Not bounded: the number of live wrappers (bounded by the document size) and the
  script heap (see above).

#### Core DOM binding caps (`lode-js`, `lode_js::dom`, `lode_css::query`)

The binding tests in `crates/lode-js/tests/dom_core.rs` and `markup.rs` cover these bounds
on the documents that scripts can create and modify.

- Live nodes: `createElement`, `createTextNode`, `createComment` and a non-empty `textContent`
  assignment throw `QuotaExceededError` when the document already holds 1 000 000 live nodes
  (`MAX_DOC_NODES`; detached nodes count until the host runs `Document::collect`, so the host should
  call `JsContext::collect_garbage` and then `Document::collect` between tasks). `lode_dom` itself
  only fails at 2^32 nodes.
- Text: one text or comment node holds at most 16 MiB (`MAX_TEXT_BYTES`); more is
  `QuotaExceededError`. Element names for `createElement` are at most 1024 bytes
  (`InvalidCharacterError`).
- HTMLCollection and HTMLAllCollection key enumeration counts each distinct
  nonempty ID or HTML name once (for `HTMLAllCollection`, the name only on the
  all-named HTML elements), including names hidden by other properties. More than
  16 MiB of UTF-8 name data in one enumeration throws `QuotaExceededError` before
  returning any keys. Indexed and individual named reads remain available. A
  realm can retain one collection's first-match index (with a second-match flag
  for `HTMLAllCollection`) at a time. It holds no document or node pins.
- Repeated indexing of table, anchor, option and label lists keeps at most
  one computed list of node IDs per document, bounded by its live nodes.
  The list holds no pins or JavaScript objects. Selected options are recomputed
  under the existing option scan limit.
- Form collection lookup retains the last form's control IDs per document,
  subject to the existing core form scan and control limits. Its optional
  lookup table uses at most 1 MiB of distinct ID and name text. Larger
  sets fall back to scanning these same IDs. No control values are cached.
- Tree depth: an insertion (`appendChild`, `insertBefore`, `replaceChild`, a text node added by
  `textContent`) that would make the tree deeper than 512 nodes (`MAX_TREE_DEPTH`, the HTML parser's
  open-element cap, and layout is recursive) is a `HierarchyRequestError` and changes nothing. The
  check walks the inserted subtree once (stopping above the cap) and the ancestors once, so one call
  is `O(subtree + depth)`.
- Pre-insertion validity (cycles, a second document element, ...) is checked before any change, so a
  refused call leaves the tree and the mutation log untouched.
- A script can assign at most 1 MiB to `input.value` or `textarea.value` per call. Live
  text edits retain at most 524,288 characters (`MAX_CONTROL_CHARS`). A textarea's
  `defaultValue` uses the 16 MiB text limit, including when reading multiple text nodes.
  A nonempty assignment to a file input raises `InvalidStateError`.
- `innerHTML`, `outerHTML`, `insertAdjacentHTML` and `DOMParser.parseFromString` accept up to
  4 MiB of UTF-8 per call (`MAX_MARKUP_BYTES`; 16 KiB until M6, too little for real sites). Parsing uses `lode-html` without a script
  hook. Before importing a fragment, the binding checks depth, live node capacity and the
  4 MiB budget for expanded node data (`MAX_FRAGMENT_BYTES`). Serialization stops at 16 MiB
  (`MAX_SERIALIZED_BYTES`, the cap of text data) as it writes, including character escapes: sites
  read the markup of their whole page. Size violations throw `QuotaExceededError`.
  Dynamic HTML is not sanitized. Handler attributes on the active page remain subject to its CSP.
- `DOMParser` parses HTML and inert XML. Parsed and cloned documents retain
  their displayed URL and base URL as data only. They acquire no navigation,
  storage or fetch host. Local base resolution and the computed base copied
  into a shallow clone use the 16 KiB URL limit. Up to 256 live parsed documents per realm
  (`MAX_PARSED_DOCUMENTS`) share the page's prototypes; from the 17th on
  (`MAX_LARGE_PARSED_DOCUMENTS`) all of them together hold at most `MAX_DOC_NODES` nodes. Each has a separate node arena and
  wrapper map, with no script execution, layout or resource loader. An insertion adopts
  a node of another document within the caps of `adoptNode`; its scripts stay inert. The registry holds only weak references.
- Processing instruction attributes are a view of character data. The view
  accepts at most 1024 names of up to 1024 bytes each and decoded values of
  up to 1 MiB each. Malformed or oversized data yields an empty view. Writes
  use the 16 MiB text limit and report one character data mutation. Only
  numeric references and the five predefined XML entities are decoded, once.
  Reading or editing the view invokes no XML parser or external resolver.
- Selectors: `querySelector` / `querySelectorAll` take at most 64 KiB of selector text
  (`MAX_SELECTOR_BYTES`, else `SyntaxError`); the selector parser's own caps apply (128 compounds,
  nesting 8, 512 nodes). One query builds the sibling index of its tree (`O(n)`) and walks the scope's
  subtree once, with the matcher's work budget `QUERY_BUDGET_BASE` (2^24) plus `QUERY_BUDGET_PER_NODE`
  (256) per node of the document for ancestor and sibling steps and a separate `:has()` budget; a
  query that exhausts it throws `QuotaExceededError` instead of returning a partial list. The result
  of `querySelectorAll` has at most one entry per element of the document (it pins them: 8 bytes and
  one pin each, released when the list is collected).
- Collections: a live `HTMLCollection` recomputes on each access (`length` is a walk of its subtree,
  `item(i)` a walk to the i-th match), so a loop over a large collection is quadratic in the
  document; each call is `O(document)` and the deadline and loop limits of the gate apply between
  calls. Iterators and `NodeList.forEach` walk a snapshot of at most one wrapper per node.
- Not bounded: the total number of wrappers script can create over time (bounded per moment by the
  document size and reclaimed by the collector), and the script heap.
- JavaScript shims: `Proxy` handlers, property descriptors and check-gating lookup tables that the
  shims hand to the engine have no prototype, so properties a page puts on `Object.prototype` are
  never called as traps with an internal target (the `adoptedStyleSheets` array, a rule's style
  declaration, a storage object, the native object behind an `HTMLCollection` or `NodeList`) and do not change what a shim defines (for example a writable
  `ImageData.data`) or let a canvas setter skip its validation (`tests/inherited_traps.rs`; rules in
  [design/JS_BINDINGS.md](design/JS_BINDINGS.md)). Built-ins a page replaces after the shims are
  installed (`Array.prototype` methods, iterators and index accessors, `Function.prototype.bind`,
  `call` and `apply`, `Reflect` and `Object` statics, `Map`/`Set`/`WeakMap` methods) and a
  superclass a page swaps under a derived interface never receive an internal object from the
  audited shims (CSSOM sheets and rules, collections, reflection, traversal, canvas, Typed OM,
  fonts, SVG, patterns, validation, channels, tree walking, ARIA, media, layout observers,
  `URLSearchParams`, `URLPattern`, streams and compression transformers, `IndexedDB` requests,
  transaction snapshots,
  keys and cursor state, fetch, `Headers`,
  `FormData`, `Request`, `Response`, XHR, abort signals, file reader, drag and clipboard data,
  blob, structured clone, cookie store, idle callbacks, user timing, the timeline's entry buffers,
  range edit plans, selection state, highlights, custom element definitions and Web Crypto key
  records): they call
  originals captured before any page script and loop by index over prototype-less internal arrays
  and records. `tests/call_time_builtins.rs` includes a cookie jar and a database area. The
  events these bindings fire themselves (progress, font loading, cookie change, version change,
  drag, clipboard, toggle and composition) are made by the original
  parent constructor, and every init record they hand an event constructor has no prototype, so
  that a parent the page swaps under the interface never runs. The remaining promise audit
  covers `await` and `.then` in fetch, XHR and file reader. The
  `adoptedStyleSheets` array applies its quota, checks and sync to `defineProperty`, `delete` and
  `length` writes as to assignments, and the canvas option lists and the options handed to the
  painter (serialized with `JSON.stringify`, which reads `toJSON`) are out of reach too. Not
  covered: shims still call such built-ins on objects the page already holds and on temporary
  values that carry no binding state (strings, fresh regular expressions); see
  [design/JS_GATE.md](design/JS_GATE.md) for the stricter rules of a lazy install.

### Scripting in `lodestone` (`lodestone::script`, `lode-html` script hook, D16)

**Off by default.** `EngineConfig::scripting` is `false`; then no script context exists, no hook is
passed to the parser and `<noscript>` is parsed as markup. An embedder that turns it on takes on
these facts:

- **Not a security boundary.** By default the script engine runs in the embedder's process (see the
  gate section above): a script can abort the process by allocation failure. Use trusted pages only, including during testing of the D12 prototype.
  The view must run on a thread with a **64 MiB or larger stack** (`lode-shell
  --enable-javascript` reserves 256 MiB for the view thread in both window and PNG modes).
- **Engine panics stay inside the page.** None is known in the engine since D21 (Boa 0.22 had one
  that a page could reach through its inline caches), but it is a large body of code. The workspace does not abort on panic, so the view
  catches them: every entry into a document's context (`View::run_in_page`, which covers
  scripts, tasks, timers, microtask checkpoints, animation frames, events, fetch and
  observer delivery and idle callbacks after the parse; the parser's script hook and the end of
  the parse; a frame's runs, its `online`, `offline` and `visibilitychange` dispatch and its
  delivered events) goes through `ScriptHost::guarded`, which catches the unwind, drops the
  context without calling it again, gives up the document's script and module loads as a
  deadline does (so the page's load still finishes), ends scripting for that document (an error
  event "internal engine error") and returns. The document and layout
  leases are given back by their guards while the panic unwinds, so the view keeps pumping and
  rendering; other frames' contexts are not touched. `crates/lodestone/tests/engine_panic.rs`
  panics in a page timer, during the parse, in a `DOMContentLoaded` listener, and in a frame's
  script, `visibilitychange` and `message` listeners, and checks that a frame that panicked
  with a script load in flight lets the page's load finish; each fails when its guard (or the
  load cancellation) is removed. This is defence in depth, not a boundary: the panic hook still
  prints; a panic that leaves shared state (the GC heap of the thread) broken may still
  misbehave later; a second panic while the first unwinds (in a destructor inside the engine, or while
  the dropped context's parts are dropped) aborts the process, as any double panic does; and an
  abort (allocation failure, stack overflow) is not caught.
- **Classic scripts.** The top-level HTML parser can run inline scripts. HTTP(S) pages with
  a fetcher can load external scripts. Data blocks, XHTML, SVG scripts, templates,
  iframe documents, HTML fragments and DOMParser documents remain inert. A classic inline
  script from an explicit `createElement("script")` (or a copy of one, or a contextual fragment)
  runs inside the operation that inserts it, as in browsers. The host's gate decides that with
  the checks it makes for any other script, on the document as it is then: the CSP with every
  `<meta>` policy so far and all observed ones, and the page's count and byte limits. The size
  and nesting limits hold too, and it runs under the deadline and the loop and recursion limits
  of the script around it. What the gate does not let through, every such script while a policy
  requires trusted types, and one that is more than 8 deep in others (`MAX_NESTED`), goes the way
  of the external ones: the host prepares them at the end of the script turn, where a refusal is
  reported.
- **`document.write()`.** Text written by a script the parser waits for becomes the parser's next
  input, before the rest of the source. Scripts in it pass the same CSP, Trusted Types, count, byte
  and time limits as any other parser-inserted script. One document can write 4 MiB
  (`MAX_WRITTEN`). Written text has no position in the source, so it does not move the lines of
  later errors. A loaded document is only replaced after `document.open()`, or when a script of
  another document of its origin writes to a frame: a parser of its own then takes what is
  written, under the same bound and the node cap. Its inline scripts pass the gate of inserted
  ones and run in the document's own context, the others are the host's to load. The document
  keeps its origin and every policy observed so far. Everywhere else (a deferred, async, module or
  inserted script, a timer, the scripts of a frame that is parsed) `write()` does nothing.
- **A frame that script just inserted.** The empty document of a frame without a source is made when a
  script of its origin first asks for it (`frames::early`), with what the page would give it when it
  takes the frame in: the origin, the sandbox, the policy in force, the referrer and the storage of
  the document it is in, and the caps on depth and on documents that run scripts. An opaque origin,
  or a sandbox without `allow-scripts` and `allow-same-origin`, gets none. Such a document has no
  layout, and it goes with its frame.
- **Links and windows from script.** `a.click()` and `window.open()` go through
  `View::follow_link`, the path of a user's click, with cause `Script`, so the delegate, the URL
  policy, the `blob:` rule and the download rule apply. A `javascript:` link that is clicked, by
  the user or by script, runs in the document that holds it and nowhere else, at the next turn, under
  the document's rules for an inline script: `script-src` must allow inline scripts without a nonce or
  a hash, `require-trusted-types-for 'script'` refuses it, and it counts against the limits on scripts.
  One with a `target` other than `_self` does nothing, and at most 16 wait (D22). `window.open()`
  refuses the scheme. A new
  view needs transient user activation, which one request spends, and is only an
  `OpenInNewViewRequested` event: the embedder decides about its URL, as for a user's click. The
  page gets no handle to it: `window.open()` returns null or a frozen stub that says it is closed,
  and the new view has no opener. In a frame neither navigates.
- **The location of another window.** Script reads the URL of a window of its own origin, as
  strings; for any other origin, and for every opaque one, reading throws `SecurityError`. The
  host compares the `Origin` values it computed, never URLs. A frame that has not loaded anything
  reads as `about:blank`; one whose load failed throws, as one of another origin does, so a page
  does not learn from it that a load was refused. `iframe.contentWindow.location` can
  be set for every origin: a page may always navigate the frames it shows. The
  navigation takes the path of a link with that frame as `target`: URL policy, `frame-src`, the
  frame's sandbox flags and `X-Frame-Options` apply, `javascript:` is refused, and 64 can wait
  (`MAX_FRAME_REQUESTS`). Set by a script of a frame, on any window, it does nothing.
- **Module scripts.** The engine's module loader never fetches and never reads the
  filesystem; it only returns sources the host fetched. The host fetches a module graph with
  CORS, the page's CSP and resource policy on every request and redirect, and the root's
  nonce. Untyped imports require a JavaScript MIME type. Only an explicit type attribute
  permits JSON (application/json, text/json or a +json suffix) or CSS (text/css).
  `style-src` must allow the URL of a CSS module as well as `script-src`, redirects included.
  The module cache separates types. JSON is parsed as data. CSS uses the constructed
  sheet parser with its 262144-byte cap and no @import fetches. Only HTTP(S) URLs resolve, `blob:` URLs of the document's own
  store (see "`blob:` URLs") and `data:` URLs of at most 1 MiB; never `file:`. A `data:` module
  has the page's rights, as inline script has, so CSP must name `data:` in `script-src` (`*` and
  `'self'` do not cover it) or the graph must have a nonce that it allows. Its type is checked as
  a server's is, it reaches no network, and nothing resolves relative to it. Caps: 4096 modules per page, 16 fetches in flight, 4096 requests per module, the
  page's script byte budget (a module or `fetch()` the full worker queue refuses is tried again
  when a worker is free, inside the same caps and timeouts), a 10 s timeout per fetch and a shared wait for deferred
  graphs (`ScriptLimits::fetch_wait`: 10 s, 20 s in the sandboxed renderer). A document can submit up to 1024 uncached dynamic import requests, including
  concurrent waiters. Suspended jobs resume on the script thread and count against the
  microtask limits. Inline import maps share 256 KiB of input and 4096 entries. After
  4096 recorded resolutions or 1 MiB of normalized specifiers and referrer URLs, further
  map registrations fail closed. Existing mappings continue to resolve. Module preload hints share the page's
  count, byte and concurrency limits. A hint is never executed by itself. Reuse requires
  matching request URL, document, nonce, CSP, credentials, referrer policy and integrity.
- **Script CSP.** Each policy observed up to the element must grant access. `script-src-elem`
  falls back to `script-src` then `default-src`. A nonce or hash disables the blanket
  `'unsafe-inline'` grant. External grants can use URLs, a nonce or a list covering all
  supported integrity digests. SHA-256, SHA-384 and SHA-512 cover UTF-8 inline text or raw
  external bytes. `'strict-dynamic'` turns the sources by URL off and passes trust on, as in
  CSP 3: a script, module or worker that a running script asks for (an inserted element,
  `import()`, `new Worker`, `importScripts`) needs no nonce or digest of its own, while what
  the parser finds, `document.write` included, still does. Handler attributes and
  `javascript:` links never get that trust, and `worker-src` or `child-src` decide for
  workers when they are there (D30).
  `script-src-attr` controls handler attributes separately. `eval` and `Function` require
  `'unsafe-eval'` under `script-src` or its default fallback.
- **Script transport.** Only HTTP(S) sources without embedded credentials are accepted.
  The host checks CSP and embedder policy on each hop. For classic scripts a supplied
  MIME type must be JavaScript, and `nosniff` requires one. The loader decodes UTF-8 after checking SRI
  against the strongest supported algorithm. Invalid or unsupported-only integrity
  metadata fails closed. `crossorigin` enables CORS and `use-credentials` includes cookies.
  A cross-origin no-CORS response cannot satisfy SRI. Its evaluation errors and immediate
  unhandled rejections report only `Script error.` to the embedder.
- **Script bounds.** Each page can start 64 external loads with 16 pending at once and
  1 MiB per body (1024 and 16 MiB in the sandboxed renderer, `ScriptLimits`). A script started
  while 16 are pending is queued (it counts toward the 64)
  and fetched when one of them is taken, or at once when the parser waits on it, so at most
  17 bodies are held. A `blob:` script resolves at once. A script refused by the count or
  over the body cap fires `error` and logs a console warning. Parser-blocking and deferred waits share
  10 seconds (20 in the sandboxed renderer, where the browser process answers no request of a
  command after that); when they are used up, the scripts that have not arrived fire `error` and
  one console warning says so. Each async
  request has a 10 second deadline. `View::stop` and page destruction cancel pending
  work. The host tracks at most 1000 script elements created by script. Integrity
  metadata is capped at 16 KiB and 64 tokens.
- **Script Fetch.** Available to HTTP(S) documents with a transport. Opaque pages have no client; an opaque
  frame of a page from the web has one that sends `Origin: null` (D29).
  Local `Request` objects may represent URLs and methods that cannot be sent.
  Their creation, cloning and header edits do not open a transport or allocate a request ID.
  Local header values allow Fetch byte strings without NUL, CR or LF after trimming.
  The byte limits and forbidden names still apply. The sending path checks the final URL,
  method and printable ASCII or tab header values independently, including worker requests.
  Only HTTP(S) URLs without embedded credentials reach the network. Each hop is constrained by URL
  policy, `connect-src` with `default-src` fallback and the embedder's resource policy.
  Removing a CSP meta element cannot revoke restrictions already seen by a script.
  The host controls framing, cookies, origin, referrer, authentication and proxy headers.
  Non-simple cross-origin requests require a successful uncredentialed OPTIONS preflight.
  The actual credentials mode governs wildcard grants. There is no preflight cache.
  Cross-origin `no-cors` responses expose no status, URL, headers or body. CORS responses
  expose only safelisted or explicitly allowed headers. Script can never read `Set-Cookie`.
- **Fetch bounds.** Per page, 8 simultaneous requests, 65,536 total, and at most 4096 waiting.
  Requests and constructed responses accept up to 16 MiB of binary or UTF-8 data, including
  multipart overhead: as much as a `Blob`, so that a script can upload a photo or send a large
  JSON body. The bodies not yet sent, of waiting and running requests together and of aborted
  ones whose job still holds them, are at most 64 MiB per document; a request over it is a
  network error.
  `FormData` stores at most 1024 fields with a combined budget of 16,777,216 units.
  Text, names and media types count UTF-16 units and file contents count bytes.
  FileReader uses the same 16 MiB Blob limit for binary strings. It ignores charset
  hints in Blob types above 64 KiB and never follows metadata to another resource.
  Fetch and XHR parse at most 65,536 UTF-16 code units of MIME metadata. A longer
  XHR override falls back to `application/octet-stream`. Only the response metadata
  exposed by the host is available. Overrides do not change transport decisions.
  `Request.formData()` and `Response.formData()` read at most 16 MiB of encoded bytes
  and use the same field and Blob limits. Multipart decoding accepts a 1–70 byte
  boundary, at most 128 header lines and 64 KiB of headers per part. It checks the
  complete body before creating any files. Part headers never become network headers.
  Binary `FormData` file parts have one core entry, `lode_js::dom::fetch::encode_form_data`:
  at most 1024 parts and 16 MiB for the encoded body (delimiters and part headers
  included), checked before the body is built. Names and file names escape `"`, CR and
  LF; a part type that is not printable ASCII becomes `application/octet-stream`; the
  boundary has 128 random bits, and a part that contains the delimiter is refused. The
  script Fetch host refuses every request body over 16 MiB (`MAX_REQUEST_BODY_BYTES`) in
  `normalize` and again in `start`, before transport, whatever binding built it.
  Script File and Blob parts use this path. ArrayBuffer and view inputs are copied
  from their native byte ranges. Native multipart form navigation uses the same encoder.
  **Cache API** (`caches`, secure contexts only, `fetch/cache.js`). A document or worker has caches of
  its own that end with it and never reach a disk or another document: nothing in them can follow a
  reader. Per context: 32 MiB with headers and URLs, 4096 entries and 256 names, past which a
  `QuotaExceededError` says so. `add()` fetches through the same host as `fetch()`, and a response
  comes out as it went in, with its type and filtered headers: an opaque one stays opaque.
  `XMLHttpRequest` uses the same Fetch host, cancellation, guards and filtered headers.
  A `document` response is parsed into an inert document: nothing in it runs or loads. An
  overridden MIME type changes only how the page's own copy is decoded.
  **XHR progress.** Any listener or handler on `xhr.upload` at `send()` (sampled natively,
  so a page wrapper of `addEventListener` cannot hide one) sets the request's
  use-CORS-preflight flag: every cross-origin hop, including one reached by a redirect, gets
  the uncredentialed OPTIONS preflight even for a safelisted method and headers, before any
  body byte is sent. The host reports progress only for XHR requests and only after the
  final response passed every hop's URL, CSP, embedder, CORS and header checks: the upload
  completion, then the filtered head (`HEADERS_RECEIVED`), then body byte counts, at most
  one per 50 ms and 64 per request, never the final count. They travel in the completion
  channel, so none follows a completion, an abort or `View::stop`. A request that fails
  before its final response is accepted (preflight, CORS, redirect, credentials or a
  declared length over the 16 MiB cap) gets no head, no byte count and no upload
  completion: script sees `error`/`loadend` with 0 and 0, also on `xhr.upload`. An accepted
  response whose body later overruns the cap or the deadline may have shown its head and
  partial counts first, as in browsers; its bytes are never exposed. Upload
  completion is reported once the response is accepted, not when the last byte leaves, so
  its timing reveals nothing about a response script may not read.
  It cannot make synchronous requests. Responses are capped at 16 MiB after decompression, and
  a document makes at most 65,536 requests in its life. Script header
  processing is limited to 128 pairs and 64 KiB. Workers return owned data to the realm.
  `AbortController` cancels by request, `View::stop` cancels outstanding requests, and
  replacing the page cancels its workers without resolving into the new realm. Network
  errors reject with a generic TypeError. Script deadlines and job caps apply on delivery.
- **EventSource.** Each document may keep two HTTP(S) sources, including sources
  waiting to reconnect. Each occupies one of the eight script Fetch slots. Each GET,
  including a retry, spends one of the document's requests. The worker uses the same URL
  policy, embedder hook, CSP, mixed content, CORS, credentials and redirect checks
  as Fetch. The HTTP cache neither supplies nor buffers these responses. Only a
  successful 200 `text/event-stream` can open. The 16 MiB decoded body cap and
  normal read and total deadlines apply to each response. A 16 KiB read buffer
  feeds a UTF-8 parser with a 16 KiB raw line limit, a 256 byte event name, a
  4 KiB id, 64 KiB of joined data per message and at most 4096 messages per
  response. The name, id and data limits count UTF-8 bytes after decoding.
  A source queues at most four notifications plus one terminal result. The
  worker may hold one further message while waiting up to two seconds for space.
  A stalled queue, an exceeded limit, a policy denial or an invalid status or type
  closes the source. EOF and transport failures may reconnect after 3 seconds
  by default. A decimal `retry` overrides this, clamped to 250 ms through 60 seconds.
  Consecutive attempts without messages double the delay up to 60 seconds.
  `Last-Event-ID` uses the ordinary header guard and CORS preflight rules.
  Unsupported header bytes fail closed. Close, stop and page replacement discard
  queued data, cancel reads and suppress retries.
- **WebSocket.** Pages only: a worker has none. The URL passes the embedder hook, CSP
  `connect-src` (as the `http(s)` URL of its handshake), mixed content and the blocked ports as a
  fetch does, and a public page cannot connect to a loopback or private address: the check is on
  the address that the connection uses. Redirects are not followed and a failed handshake says
  nothing more than an `error` and a `close` with 1006. The handshake carries the page's `Origin`,
  and cookies only to the page's own origin. A page has 32 sockets open at a time with its frames,
  a document opens at most 256 and keeps at most 16 MiB unsent; past a bound the socket fails the same
  way. Frames are checked for masking, reserved bits, lengths, fragment order and UTF-8, a message
  is at most `MAX_SOCKET_MESSAGE_BYTES`, and the transport stops reading while 1 MiB waits for the
  page. In the sandbox the renderer has no socket: it asks the browser process
  ([the design](design/RENDERER_ISOLATION.md#websockets)). A connection is made directly, never through a
  proxy from the environment.
- **Web storage.** Only a tuple origin can use `localStorage`, `sessionStorage` and the script
  cookie accessor. An opaque document, including HTML from the embedder or an error page,
  cannot access the base URL's data even in its first script. A DOMParser document has no
  storage host. The engine partitions local storage by origin and each view owns a separate
  session partition. Quotas count UTF-16 bytes of keys and values, with at most 10 MiB
  (the default) and 4096 entries per origin and area. Each area holds at most 64 origins.
  The optional backend must apply updates atomically. The engine checks limits before
  calling it and commits successful updates only. Private Web Storage never accesses the
  backend. Embedders should supply a separate network context for private browsing.
- **Script navigation.** A location assignment or form submission uses the view's navigation
  delegate and document URL checks. A web page cannot navigate to a file. `javascript:`
  locations are refused. `form-action` constrains both the initial action and every redirect,
  including on the worker and when `rel=noreferrer` is in effect. The policy has no
  `default-src` fallback. No form body is kept in session history.
- **History.** Only URLs with unchanged scheme, credentials, host and port can replace the
  document URL through the History API. File URLs also keep their path and other non-HTTP
  URLs keep the path and query. Redirects that violate this rule cannot read the previous
  entry's state or share its same-document entries. History stores a bounded graph including built-ins,
  without retaining VM objects or invoking accessors. The limits are 1 MiB of serialized
  payload (8 bytes or more a value) and 64 levels per state, 16 KiB per script URL, 256 script navigation
  operations per realm and a 256-entry limit for adding script history state. One script
  navigation can run per pump. A page may still reload on subsequent pumps.
- **Document lease.** The page owns its `Document`; the context sees an empty one except while a
  script runs (`Lease`, a swap that a `Drop` guard undoes, also on a panic). A wrapper used
  outside a run throws and touches nothing; pins are released only inside a lease.
- **The parser hook** pins every node the tree builder holds while the script runs, so a script
  that detaches or moves open elements, `head`, `body` or the form pointer, or frees detached
  nodes, cannot make the builder panic (`lode-html` tests and `lode-fuzz html`). A hook must not
  unpin a node it did not pin itself.
- **Caps** (a script over a cap is not run and gets one `ScriptError`; the rest of the page
  loads):
  - 1000 scripts, 4 MiB of script source and 5 s of script time per page. The time budget is
    checked after each script: a script is stopped by its own 1 s deadline, so the page may
    overshoot by one script.
  - These four, the 1 MiB cap on one script's source and the 64 classic script fetches (see
    "Script bounds") are the defaults of `EngineConfig::script_limits` (`ScriptLimits`), which
    an embedder can raise or lower; frames share the page's values. The single-process shell
    uses the defaults. The sandboxed renderer (D12), a process the browser can stop, uses
    `ScriptLimits::renderer()`: 10 s per task, 30 s of script time per load, 16 MiB per script,
    24 MiB of script per page and 1024 classic script fetches, with the same 1000 scripts. Sites
    written for faster engines can need several seconds in one task under Boa and ship large
    bundles: 6.9 MB on Dropbox's sign-in page (2.8 s and 450 MB to parse and start in a release
    build) and 13.6 MB on Discord's (5.8 s and 900 MB). Elgiganten's front
    page renders for 7 s in one task. Parsing is not interruptible, so the 10 s count from its end. Denser code takes more memory (about 650 MB for 4 MiB), so a hostile page
    can reach the renderer's 2 GiB of address space: that ends the renderer, not the browser.
    The renderer's C library keeps at most four memory arenas (`MALLOC_ARENA_MAX`), as each
    reserves 64 MiB of that space.
    Worker sources have the 16 MiB cap of scripted responses in both.
  - Per script: the `lode-js` limits (1 MiB source unless `ScriptLimits::source_bytes` says
    otherwise, nesting 1024, 1 000 000 loop iterations, recursion
    256, 1 s deadline). A script that reaches the loop limit, the deadline or a microtask cap
    **ends scripting for the page** ("script stopped: ...; scripting is disabled for this page");
    the context is dropped with the page and the page still renders.
  - 1000 `Console` events per page, then one final `Warn` "further console messages are
    dropped"; 4 KiB per console message and per `ScriptError` message (cut at a character
    boundary, `...` appended). Conversion of a message stops at the cap, so one huge argument is
    not copied whole. Console previews show up to 16 own data properties and do not call
    getters. Indentation stops at 32 levels. Counters and timers each hold up to 128 labels
    of at most 4096 bytes per realm. Formatting runs under the current script limits.
  - Base64 and text encoding accept at most 16,777,216 UTF-16 code units per input string.
    TextDecoder takes at most 16 MiB per call and retains only decoder state across chunks.
    Buffer views use the internal byte offset and length. URL input and serialized URLs or
    parameters are capped at 16 KiB, with up to 2048 pairs. Constructing a URL performs
    no navigation or fetch. `structuredClone` copies at most 16 MiB, 262,144 fields and
    64 levels, and transfers buffers only.
  - Multi-node edits validate hierarchy, node count and tree depth before moving nodes.
    String arguments together are capped at 16 MiB per edit. A clone is limited to 16 MiB
    of names, attributes and text, the document node budget and 512 levels. Document
    clones share the existing cap on live parsed documents. The attribute map caches at
    most 1024 attribute objects per element. `matches` and `closest` share the selector
    parser, matcher budgets and 64 KiB selector limit with `querySelector`.
  - `crypto.getRandomValues` accepts at most 65536 bytes of an integer typed array
    view. It and `crypto.randomUUID` use the operating system random source and fail
    on source errors. User Timing retains up to 4096 marks and measures per realm,
    with names up to 1024 UTF-16 code units and the structured clone limits for detail.
  - Script errors at the window retain a single thrown value for dispatch and cap
    messages at 4096 characters. Timers, animation callbacks, DOM listeners and microtasks
    are reported under the origin of their function's code, the loader's muted flag and the
    script URL included (see Events below). Muted errors expose no URL, location or thrown
    value.
    Named storage operations use the existing origin checks and UTF-16 quota.
  - Inline style edits use the attribute byte limit and at most 4096 declarations.
    Per-page keyboard repeat tracking retains at most 64 pressed keys. Pointer and
    wheel events target one document. Coordinates and focus targets stay local to it.
  - `classList` accepts up to 4096 tokens per call and per resulting list. Reflected
    attributes and `dataset` use the document's attribute count, name and value limits.
  - `MutationObserver` allows 4096 registrations per realm, with up to 64 names per
    attribute filter. Each observed document captures up to 65,536 changes and 64 MiB of
    payload, including up to 1024 ancestors per change. The realm queues at most 65,536
    records and 64 MiB of names, old values and child IDs across observers. Excess changes
    are dropped. Rendering still consumes its own invalidation log. Each registration
    tracks up to 1024 removed subtree roots until notification. Delivery stops after
    1024 rounds per checkpoint and uses the existing microtask and execution limits.
  - `matchMedia` accepts up to 4096 UTF-8 bytes per query, subject to the CSS parser's
    media limits. At most 256 lists per realm can subscribe to changes. The host batches
    viewport changes until the next pump and uses normal event dispatch limits. The media
    binding installs on first use. The window and visual viewport still receive resize events
    without a query listener. Orientation observation starts when the page reads the orientation.
  - Resize and intersection observers together allow 1024 active observers and 4096 targets per
    realm. An intersection observer takes at most 256 thresholds and root and scroll margins of
    at most 256 trimmed UTF-16 units each. Geometry sampling uses the native rectangle values
    and dispatch transfers only complete batches of entries to callbacks.
  - Timers, animation frames and promise jobs run from `View::pump` (4096 live timers and 512
    queued frame callbacks, as in `LoopLimits`): a pump starts at most **100 tasks** and stops
    starting tasks (and cuts a frame) after **16 ms** of wall-clock time
    (`script_loop::MAX_TASKS_PER_PUMP`, `TICK_BUDGET`); the rest waits for the next pump, so a
    page that keeps 4096 timers busy cannot hold the embedder's thread for more than about 16 ms
    plus one task (at most the 1 s deadline) per pump. Frames run at most 60 times a second and
    only while callbacks are queued. A loop-limit, deadline or microtask-cap stop in a timer or
    frame callback ends scripting for the page. Errors of tasks after the parse (including
    "Uncaught (in promise) ...") are capped at 1000 per page, then one "further script errors are
    dropped" (`script::MAX_TASK_ERRORS`), each cut at 4 KiB. There is no total script-time budget
    for tasks after the parse; a page that burns most of every pump is slow, not unbounded.
    Navigating away drops the loop with the page; `View::stop` does not stop timers.
  - Events (`lode-js` `dom/events.rs`, `lodestone::dom_events`): listeners are stored per node
    (keyed by `NodeId`, traced by the collector, dropped when the host frees the node) and per
    standalone `EventTarget`. Caps: `MAX_LISTENERS_PER_TARGET` = 4096 and `MAX_LISTENERS_TOTAL` =
    100 000 per context. A single AbortSignal controls at most 4096 registrations across
    targets. Weak references avoid pinning standalone targets and stale entries are
    reclaimed before rejecting a registration. Exceeding any of these limits throws
    `QuotaExceededError`. Additional bounds include
    `MAX_DISPATCH_DEPTH` = 100 nested `dispatchEvent` calls (`QuotaExceededError`),
    `MAX_EVENT_TYPE_BYTES` = 256 per listener type, `MAX_PENDING_REPORTS` = 64 listener
    exceptions queued for the host between two takes (the rest are only counted). The legacy
    `initMessageEvent()` converts its `ports` sequence with at most 65,536 entries (more throws
    `RangeError`), and argument conversions run under the same script limits. Listeners run
    in bytecode under the same loop, recursion, stack and deadline limits as any script (a runaway
    listener ends scripting for the page); like timers they do not count against the 5 s parse-time
    budget (each runs under the 1 s deadline). A listener's exception is reported as HTML's
    "report an exception": a cancelable `ErrorEvent` at `window` (and `window.onerror`), then a
    `ScriptError` unless a handler canceled it, and dispatch goes on with the next listener.
    Muted errors follow the origin of the **code** that runs, not of its registration
    (`lode-js` `origin.rs`): every script and module evaluated under a known location (URL and
    the loader's muted flag) is parsed with a Boa source path that keys a per-context table (at
    most 4096 locations; later scripts get no path). Boa copies the path into every function's
    code block, so a listener, an `on*` property value, a
    timer, an animation frame callback, a promise reaction, a `queueMicrotask` or a
    `MutationObserver` callback is reported under the location of its function's code, read
    from internal slots without running script: a function a muted script created stays muted
    when the page registers it, and a page function stays the page's when a muted script
    registers it. Boa prints the path in `Error.prototype.stack` and in error text, so it is
    what script sees as a frame's file. A script that is not muted has its own URL as its path
    (an inline script the document's URL; a module its own response URL, its
    `import.meta.url`, also when imported): `stack`, `ErrorEvent.message` and the embedder's
    error text show it with line and column, as browsers do. A parser-inserted inline script
    counts lines and columns from where its text starts in the document's source (the tree
    builder records the place; `JsContext::eval_at` parses the text behind that many line feeds
    and spaces, never for a muted location, and at most 4 Mi characters of padding per context,
    `lode_js::MAX_START_PADDING`, after which scripts count from their own start). A
    parser-inserted inline module does the same (`JsContext::eval_module_at`, the same padding
    rules and budget, only for the root module, whose size and nesting limits, CSP hash and
    import scan see its own text) when the document's base URL, which it is reported under,
    is the document's URL; the modules it imports count from their own start. A script or
    module another script inserts counts from its own start. An `on*` content attribute counts
    from where its value starts in the document's source, under the document's URL, only when
    the document parser created its element from the start tag's own attributes while parsing
    a document the host displays (the tokenizer records the value's start, the tree builder
    keeps it in a `Document` side table with the value it saw; not for fragments, `innerHTML`,
    `DOMParser` documents, clones, adoption-agency copies or attributes merged into
    `<html>`/`<body>`), the value is still that one (a write or removal forgets the
    entry, freeing the element drops it, and ids carry a generation), and the value's stored
    origin is known and not muted (never the location in effect when it is compiled, which is
    lazy). The intrinsic `Function` constructor compiles the body first. Boa 0.22 can
    silently accept a prefix ending at an unmatched closing brace or parenthesis.
    After the applicable policy and source checks, the host uses Boa's UTF-16 parser
    to check for unconsumed input in dynamic function bodies and parameter lists.
    Trailing input raises `SyntaxError`. This also covers page calls to the constructors.
    For a located copy the host wraps the body and its padding (the same budget) inside
    `({ anonymous: function (event) {` ... `\n}}).anonymous` with the origin's source path.
    An independent structural check still requires a single expression and a function
    spanning the whole body before evaluation. The copy keeps global scope, the name
    `anonymous` and length 1. A private weak map keyed by the compiled function supplies
    `Function.prototype.toString` with the handler's event name and original attribute value,
    without any position padding. Ordinary functions use Boa's intrinsic. The located handler
    resolves to the page's location like an inline script's (a muted script that registers it as its own
    listener does not mute the page's markup), and a line-1 value left of column 33 (where the
    wrapper's head ends) counts from its own start. Nothing rewrites text into a URL,
    so no function name and no `//# sourceURL=` comment (Boa ignores them; `eval` and
    `Function` frames show Boa's `eval at `/`unknown at ` with positions inside the string,
    also for code a muted script compiled, since Boa does not record who compiled it) can make
    a frame show another script's URL. An empty URL, one over 2048 bytes, one with
    control characters or one containing `lodestone:` gets an opaque `lodestone:script:<n>`
    path instead, shown as `unknown at `. Every muted script has the one path
    `lodestone:muted` and one table entry, whatever its URL, so nothing in a `stack` tells
    which URL a cross-origin load asked for or ended at (redirects included), or whether two
    loads ended at the same URL. The `stack` getter and all host-facing error text show a
    muted frame as `at <name> (cross-origin script)`: no URL, no line, no column (positions
    would tell the page about text it cannot read, such as the length of personal data in it);
    the function name and the frames of built-ins it calls stay, as in browsers
    (`Function.prototype.toString` of a muted function the page holds gives its source
    anyway), so a page can tell two muted scripts apart by the names of their functions on
    its stack. The rewrite only drops a muted position or an opaque index, so a page name that
    imitates either loses that part of its own text and cannot hide or move a real muted
    frame. `ErrorEvent.lineno`/`colno` of a page report come from the innermost frame with a
    position, which is never a muted one. Muted reports stay `Script error.` with an empty
    filename and no position. A module is muted only while a muted script's location is in
    effect when it is parsed; otherwise (also while a graph's imports load in promise jobs,
    which have no location) its code is the page's: modules are fetched with CORS or come from
    the document. The host's base frame (`lodestone:base-frame`) is never in the table. Bound functions are followed to their
    target (at most 64 levels); a bound native (`Function.prototype.call.bind(f)`) is opaque.
    A `handleEvent` object is settled once the driver looked up the function; the lookup
    itself (getters, proxy traps) runs as opaque code. Natives keep the registration's location:
    for `addEventListener`, timers, animation frames, `MutationObserver`, promise reactions and
    `queueMicrotask`, the code of the calling frame when it is an attributed script (so a muted
    function that sets `setTimeout(Reflect.apply, ...)` during a page task, or the continuation
    of an `await` in a muted async function, is muted), and when it is the host's own JS or
    `eval`/`Function` code, which may run on behalf of any script, only a muted location in
    effect, else unknown (a page `eval` function that awaits is unknown after the `await`); the
    same for an `on*` assignment. A `scheduler.postTask` callback keeps the task's location only
    when every frame on the stack at the call is the page's, else it is muted.
    Code from `eval` or `Function` has no path that leads to its creator: it keeps the
    registration's location until a caller that is not attributed page script (or any caller
    while a muted location is in effect) compiles a string; from then on it is muted unless the
    registration is muted already. A `Proxy` (Boa keeps its target and handler private) and
    other opaque callables keep the registration's location until a muted script has run in
    the context, then they are muted. A content attribute has the document's URL, muted only
    when `setAttribute` set it, or its handler was first created, while a muted script ran;
    its compiled handler keeps that origin. Handler markup a muted script inserts with
    `innerHTML` or `insertAdjacentHTML` is usually materialized later and then gets the page's
    origin; the page can read that source anyway, so no detail of the muted script's own code
    is exposed. A content attribute that does not compile is reported at `window` under the
    attribute's origin when a dispatch compiles it (an `ErrorEvent` with the `SyntaxError`, or
    `Script error.`); when the IDL getter compiles it, it goes to the embedder only, as
    `Script error.` unless the origin is the page's. Callbacks run with the location they are
    reported under in effect, so what they register inherits it. Muted origins give the page and
    the embedder only `Script error.` (empty filename, line and column 0, `error` null). The
    dispatcher's origin never unmutes a listener. An unknown origin (no event loop, a
    host-run setup script, a layout observer callback, a reaction to a `fetch` or
    `XMLHttpRequest` completion) fails closed: muted for the page, the full message for the
    embedder only. The microtask checkpoint starts every job under an unknown location (the
    muted one in a muted task); a promise reaction, `queueMicrotask` or `MutationObserver`
    callback then runs under the location of its code, and so does the rest of its job (the
    rejection of the derived promise when a handler throws). An exception that comes out of the
    checkpoint is reported under the location of the job that threw: the page's own microtask
    errors are reported in full again (message, filename, position and the thrown value), a
    muted script's are `Script error.` for the page and the embedder. Unhandled rejections
    reach the page only when the location in effect is the page's and every frame on the stack
    resolves to the page (no muted script's code, and no `eval`/`Function` or opaque code once a
    muted script may have made it). Custom element reactions that run before a script (for
    elements the parser inserted), and other checkpoint errors without a job, keep the unknown
    location: `Script error.` for the page, the full message for the embedder only (muted for
    the embedder as well when the task is muted). The `ErrorEvent` is dispatched by the bytecode
    driver, so its listeners run under the same limits and deadline as any listener. While it
    is dispatched the window is in error reporting mode, so an `error` listener or `onerror`
    that throws is reported only to the embedder and cannot recurse; a failure of the error
    dispatch itself (for example `MAX_DISPATCH_DEPTH`) never stops the outer dispatch.
    Handler content attributes (`onclick="..."`) compile lazily through the intrinsic `Function` constructor, under the same
    source size and nesting caps, and only when the page's CSP allows inline script (otherwise
    one `ResourceBlocked` with `Destination::Script`); the located copy of a parsed attribute
    (above) is made only after that succeeded and changes none of these checks. A listener that captures the detached node
    it is registered on forms a cycle the collector cannot see through the host-owned store: the
    node and its listeners stay until the context is dropped (bounded by the caps above).
- Not bounded: the script heap, wrappers (bounded by the document size), and everything under
  "Not bounded" in the gate section.

## Review checklist (planned)

Before a change is merged, a reviewer checks:

1. Does the change add `unsafe` code, or a dependency that brings it in?
2. Can any input from the embedder cause a panic, an unbounded loop, or unbounded recursion?
3. Are sizes and counts that come from input capped?
4. Does the change add network, file or process access? If so, is it covered by the model above?
5. Are new dependencies allowed by the policy in [DECISIONS.md](DECISIONS.md) (D9) and by
   `cargo deny`?

## Reporting vulnerabilities

Report security issues privately to the repository owner via GitHub (private vulnerability
reporting / security advisories). There is no bug bounty.

- Geometry and computed style from script (the page lease, `lodestone::cssom`): a query runs a full
  rendering update, so a script that alternates writes and reads costs one restyle and relayout per
  read; this is bounded only by the script limits (loop, recursion, task time), the same layout
  caps apply to each. Reads during parse are answered from the partial document's layout
  (cached while the document is unchanged). Those layouts have at most `MAX_PARSE_LAYOUT_NODES`
  (4 000 000) nodes together, a small document counting as 1000; then `QuotaExceededError`. The layout host is
  filled only during a run and removed when the parse ends; outside a run the queries throw.
- Reading ahead (`crates/lodestone/src/preload.rs`): the source of a page with scripts, up to
  8 MiB, first goes through the tokenizer alone, and what its first 1024 elements that matter name
  is requested before the parser gets to them: at most 64 classic scripts, module scripts and
  `modulepreload` links, style sheets and 24 images. The requests pass the same checks (schemes,
  mixed content, the embedder's policy, every redirect hop). A script is requested under the
  Content Security Policy of the header and of every `<meta>` before it, as the parser would;
  sheets and images under those of the whole source, so never a laxer one, and if the page ends up
  with another policy they are dropped. The answers are used only by an element whose URL, mode,
  credentials, nonce, integrity and referrer policy are the same; a script's
  refusal is not reported before the element asks. A page can cause requests that its scripts
  would have prevented, as in other browsers.
- The beginning of a document (`preload::Ahead`): an `http(s)` HTML document of a view with
  scripting is read ahead in the same way while it arrives, from its first KiB and each time it
  has doubled, so sheets are then requested under the policies seen so far: a `<meta>` one applies
  from its place on. The type, the attachment check, the headers and every redirect hop are
  settled before, and the delegate has been asked about the final URL (once). The requests belong
  to the navigation: they end with it, and a page of another URL, encoding, header policy or
  referrer policy does not get their answers. A document that fails after its beginning has
  caused requests but shows nothing.
