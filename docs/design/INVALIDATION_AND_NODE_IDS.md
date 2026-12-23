# Design: invalidation and node ids (preparing for JavaScript, phase 7)

Status: **Proposal** (2026-12-05); steps 0, 1, 2, 3, 4 and 6 of the migration plan are **implemented**
(2026-12-06, see below), the rest is not. It addresses four known design risks in
[../ENGINE_ARCHITECTURE.md](../ENGINE_ARCHITECTURE.md): no `NodeId` generation, no dirty tracking,
publicly mutable node data, and (indirectly) absolute layout coordinates. Changes to CONTRACT types
in `lode-dom`, `lode-css` and `lode-layout` need the architect's agreement.

## Decisions

| # | Topic | Decision |
|---|---|---|
| I1 | Node ids | Arena with free list + 32-bit generation: `NodeId { index: u32, gen: u32 }`. Slots are reused only after a DOM collection proves a detached component unreachable. |
| I2 | Side tables | Store the generation next to each entry; a stale id reads as absent. No cross-table cleanup protocol. |
| I3 | Liveness | `Document` owns nodes. Roots: the document tree, engine pins, JS wrapper pins. The unit of collection is a detached connected component. |
| I4 | JS engine | Boa first (pure Rust, MIT OR Unlicense), behind an engine-neutral DOM handle/pin API. QuickJS via rquickjs is the fallback; V8 rejected. |
| I5 | Mutation | `Node.data`, `data_mut`, `element_mut` stop being public. Mutation methods append to a bounded mutation log; `lodestone` turns it into dirty bits. |
| I6 | Restyle | Restyle dirty roots (self or subtree), stop where computed style and inherited inputs are unchanged; report change kind (paint / layout / box-tree). Sheet changes restyle everything. |
| I7 | Relayout | First: shaping cache plus full relayout. Then: parent-relative coordinates and per-box layout caching keyed by constraints, walking up to the nearest boundary. |
| I8 | Coalescing | All invalidation is applied once per rendering update (in `pump()`/`render()`), or synchronously when script forces layout. |
| I9 | Event loop | `pump()` runs tasks with a microtask checkpoint after each, under a time budget; `render()` runs the rendering steps. Scripts never call the embedder directly. |

## 1. Today

- (Before step 4.) `NodeId(u32)` was an arena index; slots were never reused and detached nodes
  lived until the document was dropped (`crates/lode-dom/src/lib.rs`, D3).
- Side tables keyed by `NodeId::index()`: `StyledDocument.styles: Vec<Option<ComputedStyle>>`
  (`crates/lode-css/src/lib.rs`) and the cascade's `extras` (`cascade.rs`). Layout boxes and text
  fragments store `NodeId`.
- `Node.data` is a public field; `Document::data_mut` and `element_mut` are public. The only
  current mutating caller outside `lode-dom` is the tree builder's `merge_attrs`
  (`crates/lode-html/src/tree_builder.rs`).
- Every change is a full pipeline run (`View::build_page` in `crates/lodestone/src/lib.rs`).
  `View::resize` re-runs `lode_layout::layout` and `build_display_list`, not the cascade.
- Layout coordinates are absolute document pixels (`crates/lode-layout/src/lib.rs`), and inline
  layout reshapes every segment on every layout (`shape_segment` in `inline.rs`).

**Measured baseline** (2026-12-05 review; re-measured by step 0 on 2026-12-06, see
[../ENGINE_TESTING.md](../ENGINE_TESTING.md) "Resize timings": shaping is 80 percent of a resize): resize relayout of a
5.4 MB page took **6.9 s**; a 540 KB page **0.5 s**. (Correction from step 0: `View::resize` does recompute styles, because viewport units and media queries
depend on the size; the cascade is 7 to 8 percent of a resize.) Ten times the input cost about fourteen times the time. Where
the time goes (box generation, whitespace, shaping, line breaking, block layout, display list) has
not been measured; step 0 below does that before any optimisation is chosen.

## 2. Node ids and liveness

### Options

| Option | Pros | Cons |
|---|---|---|
| A. Never reuse, no compaction (today) | Simplest; ids are permanent | Unbounded growth: a page replacing `innerHTML` every second leaks forever |
| B. Free list + generation (chosen) | Bounded memory; stale handles detectable in O(1); side tables stay `Vec`s | `NodeId` grows to 8 bytes; every external access must be checked |
| C. Never reuse + periodic compaction (renumbering) | 4-byte ids | Every id held anywhere (styles, layout, JS wrappers, focus, pending image loads) must be remapped; needs an indirection table, which is B with extra steps |

`NodeId` becomes `{ index: u32, gen: u32 }`. Freeing a slot bumps its generation and pushes it on
the free list; `create_*` pops from the free list. A wrapped generation (2^32 reuses of one slot)
retires the slot instead of reusing it.

Access API: `Document::get(id) -> Option<&Node>` (checked) for anything that may hold an id across a
mutation (JS bindings, the focused element, hover target, pending loads). `Document::node(id)` keeps
panicking on a stale id and is for pipeline code that derived the id from the tree in the same pass.

### Side tables (I2)

`StyledDocument` and future per-node tables store `(gen, T)`. `get(id)` returns `None` when the
generations differ, so a reused slot never shows its previous owner's style. Cost: 4 bytes per
entry. The alternative, having `Document` publish a "freed" list that every table must process, was
rejected: one forgotten consumer is a silent use-after-free of data. Layout and display lists are
rebuilt from the tree and do not outlive a rendering update, so they need no check. Anything that
does (hover, focus, image-load targets) holds a checked id.

### Who owns liveness (I3)

The `Document` owns every node. A node is live if its connected component contains the document
node, or any node in it is **pinned**. Pins are counted per slot and come from:

- the engine (focused element, `<img>` with a load in flight, a running event dispatch path);
- JS wrappers (phase 7): creating the wrapper for a node pins it; the wrapper's finalizer unpins.

A component, not a node, is the unit: from a wrapped detached node, script can reach its parent and
children, so the whole detached tree must stay. `Document::collect()` runs at the end of a task when
detached-node bytes exceed a threshold: it finds detached components with zero pins and frees all
their slots.

### JS wrappers

- A per-document weak map `slot -> wrapper` gives identity (`a.firstChild === a.firstChild`).
  Wrappers hold the `NodeId`; every binding call goes through `Document::get` and throws on a stale id
  (which should not happen while the wrapper pins the node).
- Cross-heap cycles: if Rust held strong references to JS objects (listeners) on nodes, and those
  closures referenced the node's wrapper, neither GC could collect the cycle. Rule: **event
  listeners and expandos live on the JS side** (in the wrapper or a JS-side weak map), so these
  cycles stay inside one GC. Rust keeps strong roots only for wrappers of *attached* nodes that
  carry JS state, so listeners survive while script holds no reference; detaching a component
  releases those roots.

### JS engine (I4)

| Engine | Licence, language | For | Against |
|---|---|---|---|
| Boa | MIT OR Unlicense, pure Rust | No C toolchain; tracing GC (`boa_gc`) with `Trace` derives fits pins and weak maps; same safety story as the rest of the workspace | Much slower than JIT engines; conformance below the big engines; API still moving; whether it has an execution interrupt for runaway scripts must be checked |
| QuickJS via rquickjs | MIT, C | Small, mature, fast startup, interrupt handler exists | C memory-safety risk on hostile input (QuickJS has had CVEs); needs a C compiler; refcount + cycle collector interacts differently with pins; `unsafe` boundary must live in a separate crate exempt from `forbid(unsafe_code)` |
| V8 (rusty_v8) | BSD, C++ | Fastest, most conformant | Rejected: Chromium-adjacent (against D8's intent), very large prebuilt binaries, huge build |

Recommendation: Boa, gated by an evaluation in early phase 7 (startup time, a DOM micro-benchmark,
memory per wrapper, an interrupt or fuel mechanism). The DOM side (checked ids, pins, weak wrapper
map, JS-side listeners) is engine-neutral so a switch rewrites only the bindings crate.

## 3. Mutation API and invalidation

### API (I5)

`Node.data` becomes private; `data_mut` and `element_mut` become crate-private. New methods:
`set_attribute`, `remove_attribute`, `set_text` (text and comment data), plus the existing
`append_child`, `insert_before`, `detach`. Each appends a record:

```rust
pub enum Mutation {
    Attribute { node: NodeId, name: LocalName },
    Text { node: NodeId },
    Children { parent: NodeId, added: SmallList<NodeId>, removed: SmallList<NodeId> },
}
```

The parser does not log: logging starts after the initial parse (or after `merge_attrs` moves to a
crate-private parser API). The log is bounded: past `max(1024, nodes / 8)` records it collapses to
"everything dirty". A log rather than dirty bits inside `lode-dom` keeps the DOM ignorant of style
rules; the style crate decides what an attribute change invalidates. JS `MutationObserver` needs
the same records later.

### Dirty state (owned by `lodestone`'s page)

Per-node bits in a side table: `STYLE_SELF`, `STYLE_SUBTREE`, `STYLE_DESCENDANT` (some descendant is
dirty; set up the ancestor chain so traversal can skip clean subtrees), `BOX_TREE` (box generation
must re-run for this subtree), `LAYOUT_SELF`, `LAYOUT_DESCENDANT`. Paint has no per-node bit: any
paint change rebuilds the display list, which is linear and has no shaping.

Mapping from mutations (conservative for the current selector subset: descendant and child
combinators, `:first-child`, no `+`/`~`):

| Mutation | Invalidation |
|---|---|
| `style` attribute | `STYLE_SELF` |
| `class`, `id`, other attribute | `STYLE_SUBTREE` on the element (descendant selectors may depend on it). Later: only `STYLE_SELF` when the rule index shows the name never appears in a non-rightmost compound. |
| Text change | `LAYOUT_SELF` on the containing block; `STYLE_SUBTREE` if the parent is `<style>` (sheet change) |
| Insert/remove | `STYLE_SUBTREE` + `BOX_TREE` on the inserted node / parent; `STYLE_SELF` on the old and new first element child (`:first-child`) |
| `<style>`/`<link>` added, removed or loaded | The elements its rules can match; a full restyle when it does more than match elements (see step 6) |

### Incremental restyle (I6)

`lode_css::restyle(doc, sheets, &mut StyledDocument, dirty) -> RestyleOutcome`:

1. For each dirty root in tree order, rebuild the ancestor path and Bloom filter by walking
   ancestors (O(depth)), then run the existing per-element cascade (`cascade::run` body) for the
   root.
2. Descend: a child is recomputed if it is dirty, its parent's inherited properties changed, or the
   root is `STYLE_SUBTREE`. Otherwise skip the child's subtree.
3. Compare old and new `ComputedStyle` and classify: **paint** (`color`, `background_color`,
   `border_color`), **box tree** (`display`), otherwise **layout**. Record per node.

Caching cascaded declarations (to skip re-matching on inheritance-only changes) waits until
measurements show matching dominates.

### Incremental relayout (I7)

Two obstacles in today's layout make fine-grained relayout expensive:

1. **Absolute coordinates.** Moving a box rewrites every descendant. Proposal: `LayoutBox` stores
   its border-box origin relative to its parent's content box; `build_display_list` and `hit_test`
   accumulate offsets during their (already iterative) walks. Shifting the siblings after a box
   that grew becomes O(siblings), not O(their subtrees). This changes the layout contract and every
   layout test that reads absolute positions.
2. **No identity across layouts.** Proposal: keep the previous `LayoutTree` and a per-box cache
   keyed by its inputs `(containing block width, definite height, incoming collapsed margin)`. A
   clean box with an equal key reuses its result.

Algorithm: re-run box generation only for `BOX_TREE` subtrees. Lay out each dirty box in its old
constraints. If its margin-box height and outgoing collapsed margin are unchanged, stop. Otherwise
the parent re-places its children (reusing cached children) and the change walks up. A **layout
boundary** is a box whose size cannot depend on its content: in today's subset, a block with
`px` width and height. Few pages have them, so the walk often reaches the root, but along the way
it costs O(children per ancestor), not O(document).

**Resize is different.** A viewport width change invalidates nearly every box, so per-box caching
does not help. What should help is caching work that does not depend on width: shaped segments and
whitespace processing per text node. Line breaking then sums cached widths. A
`LayoutCache` owned by the page and passed to `layout` holds them, keyed by `(NodeId, gen, font,
size)` with text-change invalidation from the log. Kerning is already lost across break points
(roadmap, Text), so caching per segment changes no output. Step 0 confirmed it: shaping is 80
percent of a resize.

**As built (step 5).** The contract is documented in `crates/lode-layout/src/coords.rs`:

- Every position a `LayoutTree` holds is relative to the **content-box origin of the box that holds
  it** (its *frame*). The root box is in document px (its frame is the origin). For every other box
  `dimensions.content.{x, y}` is the offset of its content-box origin from the frame of its parent:
  the parent `LayoutBox` for `children` (out-of-flow boxes included: they sit in `children` of the
  box that holds them in the tree), the box that owns the line for an atomic inline in
  `LineBox::atomics`. The border, padding and margin boxes derive from the content rectangle, so
  `border_box()` is in the same frame. Line rects, the baseline, text fragment `origin`, decoration
  `y`, emphasis mark `origin`, inline element fragment rects and the list marker are relative to
  the content-box origin of the box whose `lines` / `marker` they are in. Sizes are unchanged.
  (This differs from the proposal's "border-box origin relative to the parent's content box" only
  in which corner of the box is stored: the content origin; the border box is one subtraction away
  and shares the frame.)
- Moving a box rewrites its own offset only. `apply_sticky` changes one offset per sticky box;
  `apply_scroll` shifts the direct children, lines and atomic inlines of a container (O(direct
  content), not O(subtree)). `translate` is now only an internal helper of the layout algorithms.
- Layout itself still computes in document coordinates (flex, grid, table and multicol move
  finished subtrees with `translate`), and `coords::make_relative` converts the finished tree in
  one iterative O(boxes) pass at the end of `layout`. Making the algorithms relative themselves,
  so that a box can be re-placed without that pass, belongs to step 7 (it needs the per-box
  cache anyway). The emphasis mark origin used to stay behind when a box was translated; it now
  moves with its text.
- Consumers accumulate on their own explicit stacks: `build_display_list` carries the frame in
  every `Work` item and `Entry` (z-ordered layered boxes are painted out of tree order), so the
  display list, the hit map and the DOM-facing geometry are unchanged and still in document px;
  `scroll_containers`, `scroll_frames`, `apply_scroll`, `apply_sticky`; in `lodestone`: text runs
  (`Run::line`, `Run::origin_x`, used by find, selection and caret placement), form-control caret
  and range geometry, `<details>` hit area, fragment navigation and `element_rects` (focus and
  scroll into view). Helpers: `lode_layout::content_origin(box, frame)` and `placed(box, frame)`
  (the box model in document px), `LayoutTree::for_each_box` (every box with its frame, one
  addition per box), `LayoutTree::absolute_border_box(node)` (the absolute rectangle of one box:
  it searches the tree, O(boxes) per call, for one-off questions only) and
  `LayoutTree::into_absolute()` (the whole tree in document coordinates, O(boxes), in place: the
  layout tests and diagnostics use it). All walks are iterative (the stack tests are unchanged).
- Numbers: a document coordinate is now `frame + offset`, summed from the root. For integral and
  dyadic layouts this is exact; for fractional ones it can differ from the old stored value by an
  ulp, which did not change a single pixel of the demo pages or reftests.

**As built (step 3).** The key is `(node index, offset of the slice in its paragraph, font, size,
letter-spacing, word-spacing, direction)` and an entry is used only when its stored text equals the
text being shaped, so correctness does not depend on invalidation (there is no `gen` and no
mutation log yet; a rebuilt document gets a new empty cache, a resize keeps it). Only shaping is
cached; white-space processing (1.5 percent) is not. The cache is capped at 64 MiB, so a 5.4 MB
page is cached only for its first 40 percent and its resize is 4.1 s instead of 5.0 s; reaching
the 1 s target there needs a smaller per-word footprint (or a larger cap), and then the remaining
cascade (0.35 s) and line filling (1.2 s) dominate.

Full relayout stays the fallback and the reference: every incremental path is tested against it.
Targets, to confirm after step 0: resize of the 540 KB page under 100 ms; of the 5.4 MB page under
1 s. Interactive resize coalesces to the last size per `pump()`.

**As built (step 2).**

- `lode-dom`: `Document::enable_mutation_log()` (off after `Document::new()`; `lodestone` turns it
  on right after the parse), `take_mutations() -> MutationBatch { records, overflowed }`,
  `has_pending_mutations()`, `mutation_log_cap() = max(8192, nodes / 2)`. `Mutation` is
  `#[non_exhaustive]`: `Attribute { node, name: String }` (no `LocalName` type exists),
  `Text { node }`, `Children { parent, added: Vec<NodeId>, removed: Vec<NodeId> }` (a `Vec`, not a
  `SmallList`; the log is bounded). `set_attribute`, `remove_attribute`, `set_text`,
  `append_child`, `insert_before` and `detach` record; moving a node records the old and the new
  parent separately. Setting an attribute or text to the value it already has, removing an absent
  attribute and a failed insertion record nothing. Past the cap the log is compacted
  (`compact_mutations`: one record for each node and what changed at it, in no order, as the
  consumers read them against the tree as it is at the update); a list that a script writes again
  for each new row changes the same few nodes tens of thousands of times. What still holds more
  than four times the cap is freed and the batch says `overflowed`: the consumer marks everything
  dirty. The pixels of a canvas (`Canvas`), and the edited range and the highlights (`Editing`), are
  records of their own that ask for no style and no layout. The mutation methods and `detach` no
  longer panic on an id outside the arena; `Document::get` and `Document::id_at(index)` are the
  checked accessors. Generations came with step 4 (below); an id of another document that
  has a node of the same generation in that slot is still not detected.
- `lodestone` (`dirty.rs`): `DirtySet` with the bits from the design (`STYLE_SELF`,
  `STYLE_SUBTREE`, `STYLE_DESCENDANT`, `BOX_TREE`, `LAYOUT_SELF`, `LAYOUT_DESCENDANT`) and the
  mapping table. Mutations of nodes outside the document tree (a detached subtree) and of
  comments are ignored. A `<style>` or `<link>` (attribute change, text change, insertion or
  removal of one or of a subtree containing one) sets "everything dirty" and re-collects the author
  sheets; text changes mark `LAYOUT_SELF` on the parent element (not the containing block: layout
  reruns for the whole document anyway).
- `View::flush_rendering()` (private) runs in `pump()` and `render()` (and before a `resize`): it
  absorbs the log, and if nothing is dirty it returns without work. Otherwise, with any style bit
  (or a container-query document) it restyles the whole document and lays out, once however many
  mutations arrived; with layout bits only (text changed) it keeps the styles and runs layout
  alone. Either way the display list is rebuilt once. There is no paint-only flush: no mutation
  maps to "paint only" before step 6 (a change to `color` is only known to be paint-only after a
  restyle). A `TitleChanged` event is queued when a mutation changes the title.
- `LayoutCache` is kept across flushes (as across a resize). Its shaping entries are keyed and
  verified by the text itself, so a stale entry can never be used, and so keeping it is safe
  whatever the log says; they are not tied to nodes (the same word in many nodes is one entry), so
  `LayoutCache::forget_nodes` only drops reused blocks of the nodes whose text changed, and shaped
  text stays until a rebuild, bounded by the 64 MiB cap.
- `View::mutate(|editor| ...)` is the embedder and test interface: `DomEditor` takes and returns
  `NodeHandle`s (arena indices) and offers lookup (`element_by_id`, `elements_by_tag`, `children`,
  `text_content`), `create_element`, `create_text`, `set_attribute`, `remove_attribute`,
  `set_text`, `append_child`, `insert_before` and `detach`. A bad handle makes a call fail and never
  panics. After the closure the view is marked dirty and the waker called. `render()` is `&mut self`.
- `View::debug_counters()` returns `DebugCounters { restyles, relayouts, display_list_builds }`
  (`#[non_exhaustive]`), counting what the view ran for a load, a resize or a flush.

**As built (step 6).**

- `lode_css::restyle(doc, sheets, viewport, &mut StyledDocument, &[DirtyRoot]) -> Option<RestyleOutcome>`
  (`crates/lode-css/src/restyle.rs`). The cascade loop became `cascade::Pass` (all the state shared
  by consecutive elements: ancestor path, Bloom filter, custom property maps, `rem`, budgets) with
  one method, `visit(element)`, used by the full pass (every element in order) and by the
  incremental one (a pruned depth-first walk). `StyledDocument` keeps, per element, the extra
  inherited data and the custom property map, and the walk's state (hash key of the maps, `rem`,
  generated-content total, the selector features of the sheets).
- A `DirtyRoot` is what the mutation log says happened at one element: changed attribute names,
  state, structure (children inserted or removed) or text. `restyle` widens it by what the sheets
  can depend on (`selector::Features`, scanned once per full restyle): names that occur left of a
  descendant or child combinator recompute the subtree when the attribute changes; names left of
  `+` or `~`, or in `:nth-child(.. of S)`, recompute the parent's subtree; a state pseudo-class in
  those positions makes every attribute and state change count; a `:has()` is asked again at the
  anchors a change can reach, and only an anchor whose answer differs is a change
  (`crates/lode-css/src/has.rs`); `dir=auto` / `<bdi>` elements above a change are
  recomputed; `:disabled` and friends make `disabled`, `contenteditable` and `readonly` subtree
  changes. Inserted or removed children recompute the parent's subtree (`:first-child`, `:nth-*`,
  `+`, `~`). `DirtySet` is unchanged for the bits and keeps one `DirtyRoot` per element beside
  them.
- The walk passes by a root's ancestors with the styles they have (this rebuilds the matching
  state in O(depth)), and recomputes the roots, and below a recomputed element only the children
  when the parent's computed style, extra data or custom properties differ from before (`inherit`
  can read any property, so all of the style is compared, not only the inherited ones), or
  everything below a subtree root. `opacity`, `transform` and `background-color`, which are
  animated often, count only while some element takes them by `inherit` (`cascade::LONERS`).
  Custom properties are compared by value: an element that declares some gets a new map each time. Elements below a node that is not an element (template contents) are styled as
  roots, as the full pass does.
- Container queries: the styles keep the container sizes they were computed with. The layout after
  an incremental restyle must give the same sizes, else the page is restyled in full with the new
  ones. A container that changed its type or name recomputes what is below it.
- Web fonts: a face that arrives restyles the elements whose style was computed from a `ch` or
  `ex` (`StyledDocument::font_unit_elements`), and the document is laid out again.
- Style sheets: `StyledDocument` keeps the sheets it was computed with. When `restyle` gets others,
  the elements that a rule of the added and removed ones can match become roots
  (`cascade::candidates`), and those with an animation when keyframes changed. The mutations are
  judged by the old sheets' features: what only a new sheet asks for is an element it can match.
  A sheet with layers, scopes, container queries or units, `:has()`, `::part()`, highlights,
  `@starting-style`, `@property`, `@counter-style`, `@position-try` or font palettes and feature
  values restyles everything, and so does another order, a document with shadow roots, and the
  first styles of a page.
- Fallback (`None`, then `lodestone` runs the full restyle): `@scope`, the first query units in a
  `style` attribute, `::first-line` rules, a change that the arguments of a `:has()` name and can match outside its anchor, a
  different viewport, a changed root `font-size` (`rem`), more than 4096 roots, and any spent budget (rule
  matching, `:has()`, custom properties, generated content, `dir=auto`). Text-only edits keep the
  old behaviour (layout only) in documents where `restyle` declines.
- Change kinds (`lode_css::classify`): the old style is cloned, the paint-only properties copied
  from the new one (`color`, `background-color`, the border colours, `outline-color`,
  `text-decoration-color`, `text-emphasis-color`, and the background layer list while neither
  style has a background image), and if that equals the new style the change is **paint**;
  `display`, `position` or `float` differing, or an element styled for the first time, is **box
  tree**; the rest is **layout**. A changed pseudo-element style is layout (box tree if a box
  appeared or vanished, and as for an element for `::before` and `::after`), `::selection` colours
  are paint. `opacity` and `transform` are paint while both values are something else than none;
  `visibility` is deliberately layout.
- Form controls: a changed control recomputes the elements with a form state (`:checked`,
  `:disabled`, validity ...) and what selectors reach from them.
- Classes: only those an element gained or lost count, compared with the class it was styled with.
- `lodestone`: `flush_rendering` takes the roots, runs `restyle`, and then (a) nothing differs and
  no layout bit is set: nothing at all (no layout, no display list); (b) only paint changes and no
  layout bit: `lode_layout::repaint_styles` replaces the `background-color` (and the background
  layer bookkeeping), `opacity` and `transform` of the changed block boxes, generated ones too, in
  the existing layout after checking that each box's style equals the old one, then only the display
  list is rebuilt
  (`rebuild_paint`); it refuses (and the layout is redone) for inline elements, the root element
  and `<body>` (canvas propagation) and for any change in a text colour, because fragments carry
  copies of colours; (c) otherwise the layout runs again on the new styles.
  `DebugCounters` gained `incremental_restyles` and `paint_only_updates`; `restyles` counts only
  full restyles.
- Tests: `crates/lode-css/tests/restyle_diff.rs` (seeded random attribute, class, id, `style`,
  text, insert, remove, move and hover mutations against sheets with descendant, child, sibling,
  `:nth-*`, `:has`, attribute and state selectors; incremental equals full after every batch, and
  disabling the ancestor or sibling widening makes it fail), unit tests of the classification
  and of the sheet features, `crates/lodestone/tests/incremental_restyle.rs` (counter checks for
  paint-only, width change, text colour, no-op, sheet change, insertion, root `font-size`,
  container queries, and a pixel differential between a view that restyles incrementally and one
  that restyles everything after each step), and the `restyle` target of `lode-fuzz`.
- Measured (4000 rows, 12000 elements, 600x400, test profile): a class change that only sets a
  background colour takes 37 ms from mutation to display list, against 700 ms for a full restyle
  and relayout; one that sets a width takes 238 ms (incremental restyle, full relayout).

### Coalescing (I8)

Mutations and resource arrivals only mark dirty state. One **rendering update** (restyle, box
generation, relayout, display list) runs per `pump()` and in `render()`, which becomes `&mut self`
so it can flush (rejected alternative: keep `&self` and render stale content when the embedder
forgets to pump). Script layout queries (`offsetHeight`, `getBoundingClientRect`) force the same
update synchronously, which is why it is one function, `flush_rendering()`.

With `EngineConfig::frame_pacing`, which the shell turns on, a `pump()` leaves its update to a later
one when the last was less than a frame ago, or, after a slow one, less than the time it took (at
most 50 ms). A page that waits for its first stylesheets has no update before they are there.

**As built (step 4).**

- `lode-dom`: `NodeId { index: u32, generation: u32 }` (the field is `generation`: `gen` is a
  reserved word in edition 2024), accessors `index()` and `generation()`, `Debug` prints `#3` or
  `#3g2`. `Node` has a private generation and live flag; `Document::get` is checked (stale: `None`),
  `Document::node` and `data` panic on a stale id, `element` returns `None` for one. `contains`,
  `id_at(index)` (the live id of a slot), `len()` (slots), `live_count()`, `free_slots()`.
- Liveness: a list of garbage candidates (created and detached nodes; pruned past a bound, see
  SECURITY_MODEL). `Document::collect_keeping(keep)` finds the detached roots among them whose
  component holds no pinned node, no node of `keep` and not the hover, active or focused element, and
  frees each whole component: data dropped, links cleared, generation bumped, slot pushed on the free list
  (a slot whose generation would wrap is retired), form state of the freed nodes forgotten.
  `collect()` is `collect_keeping(&[])`; `pin`, `unpin` and `is_pinned` are the counted pins for
  script wrappers (phase 7). Collection does nothing while mutation records are unread: they may
  name the nodes. Cost: candidates plus freed nodes plus the depth of each kept node.
- `lode-css`: `StyledDocument` tags each `Vec` entry (style, extras, custom properties) with the
  generation, and keys the pseudo-element, first-letter, first-line and selection maps by the whole
  `NodeId`; `forget_dead(doc)` releases the entries of freed nodes. `lode-layout`'s shaping cache is
  verified by text, so it needs no change; layout and display lists are rebuilt from the tree.
- `lodestone`: `View::collect_garbage` runs at the end of `pump` and of `render`, after the
  rendering update, with these pins: the pointer's hover, active, press, control, details, image,
  range and field targets and the scrollbar drag owner, the selection's anchor and focus text
  nodes, the find matches' text nodes, the image document's `<img>`, the marked form field, the
  control to reveal. The document itself keeps hover, active and focus. Scroll offsets and styles
  of freed nodes are dropped; images follow the tree (`PageImages::sync`). `NodeHandle` holds a
  `NodeId`: a handle of a freed node fails every call. Because an embedder cannot pin, the
  `DomEditor` keeps the last `EDITOR_KEEP` (4096) nodes it created or detached alive.
- Not done: `Document::collect` is not time-sliced or triggered by a byte threshold (it runs at
  every rendering update, in time proportional to the garbage); script wrappers (phase 7) will
  use `pin` and `unpin`.

## 4. Event loop for scripts (I9)

Mapped onto the phase 6 API ([PHASE6_NETWORK_INPUT.md](PHASE6_NETWORK_INPUT.md)):

`View::pump(now) -> PumpStatus { next_wakeup: Option<Instant>, wants_frame: bool }`

1. Move worker results into task queues (networking source) and queued input into the
   user-interaction source.
2. Move due timers into the timer source.
3. Run tasks, input first, until the queues are empty or an 8 ms budget is used. After each task,
   run a **microtask checkpoint** (promise jobs, later `MutationObserver` delivery).
4. Optionally `Document::collect()`.
5. Return when the next timer is due and whether a frame is wanted; the embedder schedules
   accordingly. `FrameInvalidated` means "a rendering opportunity is wanted".

`View::render()` runs the **rendering steps**: `requestAnimationFrame` callbacks (each followed by a
microtask checkpoint), `flush_rendering()`, then rasterization.

Rules: scripts run on the embedder thread inside `pump()`/`render()` while the view is borrowed.
Anything that reaches the embedder (navigation, `window.open`, `alert`, permissions) becomes a
queued request or event, never a direct call, preserving the "no re-entry while borrowed" rule.
Runaway scripts are stopped by the engine's interrupt or fuel mechanism; a missing one blocks
untrusted content.

## 5. Migration plan

| Step | Change | Tests / evidence |
|---|---|---|
| 0 (**done**) | Timing breakdown of the resize path (`lode-shell --timings`, or a bench) on the 540 KB and 5.4 MB pages | Numbers recorded in ENGINE_TESTING; decides step 3's priority. Done: `lode-shell --timings` (generated pages, `lode_layout::LayoutTimings`, `Engine::time_resize`); shaping is 80 percent of a resize, so step 3 is the priority |
| 1 (**smallest first step**, **done**) | Make `Node.data` private; `data_mut`/`element_mut` crate-private; add `set_attribute`, `remove_attribute`, `set_text`; `merge_attrs` became the public `merge_attrs_if_absent` (and `append_text_data` serves the parser). No behaviour change. | Existing 226 tests pass; unit tests for the new methods |
| 2 (**done**) | Mutation log (off during parse, bounded); `DirtySet` in `lodestone`; one coalesced rendering update per `pump()`; phase 6 sheet/image arrivals use it | Two arrivals in one pump → one restyle (debug counters). Done, see "As built (step 2)" below; the sheet and image arrivals will use it when M3.6 and M3.7 land |
| 3 (**done**, shaping only) | `LayoutCache` for shaping and whitespace; resize uses it | Pixel-identical reftests; step 0 timing re-run. Done: `lode_layout::LayoutCache` (64 MiB cap) caches shaped slices, owned by the `View`'s page, kept on resize, dropped on rebuild; 540 KB resize 514 to 175 ms; all 17 demo pages byte-identical with `--png`. White-space processing is not cached: it is 1.5 percent of a resize |
| 4 (**done**) | `NodeId { index, gen }`, free list, checked `get`, generation-tagged `StyledDocument`; `Document::collect()` with engine pins | Stale id after free reads `None`; reused slot never shows the old style; collection keeps pinned components. Done, see "As built (step 4)" below |
| 5 (**done**) | Parent-relative layout coordinates (contract change) | Reftests byte-identical; layout tests ported. Done, see "As built (step 5)" below: all 21 demo pages in `lode-shell/.github/pages/demo` byte-identical with `--png` (three renderings each, base commit against this change), reftests and pixel tests unchanged, layout tests assert the same geometry through `LayoutTree::into_absolute`, `lode-fuzz pipeline` clean |
| 6 (**done**, relayout still full) | Incremental restyle with change kinds; paint-only fast path skips layout | Differential test: random mutation sequences, incremental styles equal full restyle. Done: `lode_css::restyle` (below, "As built (step 6)"); incremental for attribute, class, id, `style`, state, text and child changes whenever the sheets allow it; a block's `background-color` change skips layout; every other change relays out the whole document, and sheet changes, `@scope`, container queries, `::first-line`, unanchored `:has()` and viewport changes restyle everything |
| 7 (**done for normal block flow**) | Reuse unchanged plain text blocks with identical placement and inputs. Box generation also reuses unchanged plain container subtrees whole, and blocks with plain inline elements (`lode_layout::box_reuse`). Complex block inputs use bounded single-position entries. | Compare boxes and display lists after random mutations (see below) |
| 8 (phase 7) | `lode-js` on Boa: wrappers, pins, weak map, event loop, forced layout | Evaluation report; GC tests for wrapper identity and detached-tree collection |

Steps 1 to 3 pay off in phase 6 already. Step 5 must precede step 7.

### Step 7, first supported case

A top-level page uses `LayoutCache::with_block_reuse`. Box generation and ancestor
flow still run. At the point where a parent would lay out a normal-flow block with
one text item, `block_cache.rs` compares the block id and tree order, text node id
and contents, both computed styles, containing block, vertical position, adjoining
edges and incoming collapsed margin. The ids include their generations. The font
context stays fixed for the lifetime of the cache.

A match reuses the block geometry, lines, baselines, outgoing margin and collapse
state, and charges the same work to the flex/grid limits. The copy is made before
relative placement and the usual conversion to parent-relative coordinates. A
later selection, find highlight or scroll cannot mutate a cached entry.

**Moved blocks (2026-12-13).** Such a block is laid out in its own frame: at y = 0,
then moved down to its place with `translate`, and its baselines with it. This
happens in every layout, with or without a cache, so a block reused at a new
position equals a fresh layout there bit for bit. The vertical position is no
longer part of the key, and the tree-order key is copied from the box instead of
compared (an insert or removal shifts it for every later box). An edit that changes
the height of one paragraph in a page of 100 sections with 8 paragraphs each now
lays out 103 blocks per pass instead of 551 (release: 18.5 to 9.7 ms for box
generation and layout). Full layouts change by a few ulps in some positions: on the
`columns` and `nesting` demo pages the box and line structure is identical and the
largest change is 3e-4 px; there, 2 and 8 edge pixels differ by at most 14/255. The
other 19 demo pages are byte-identical. Floats in the current
formatting context, mixed inline content, generated text, out-of-flow descendants,
first-line styling, multicolumn layout and oversized inputs take the regular path.

`lodestone/src/incremental_layout.rs` compares the complete tree and display list
to an uncached pass after each of 160 deterministic edits and resizes. It also
checks a geometry read during a script turn. `lode-layout/src/tests/block_reuse.rs`
covers movement, memory caps and fallback cases. `DebugCounters::reused_text_blocks`
records hits during mutation flushes, and `DebugCounters::last_laid_out_blocks` the
blocks the last mutation flush laid out itself. Remaining work: skipping box
generation, and keeping unchanged containers instead of laying out each one and
copying its reused text blocks: a pass over a page of 900 text blocks still costs
about 9.5 ms in release, a third of it box generation; the profile before this change
put most of the rest in copying the reused blocks and dropping the old tree.

**Unchanged containers (2026-12-14).** A block container whose subtree is only plain
containers (element block boxes in normal flow holding block boxes: no float, spanner,
out-of-flow child, list marker, replaced content, multicol, scroll container, line clamp,
size keyword or `::first-line`) and plain text blocks is reused as a whole when it is laid
out with the same containing block, incoming margin, adjoining edges and vertical position,
no float in its formatting context, and box for box the same nodes, styles, texts, text
styles and Greek upper-casing (`block_cache::container`). Nothing inside such a subtree reads
or writes state outside it, so the stored result is the fresh one bit for bit. The entry
can keep two results at different positions for blocks that need document coordinates.

**Moving containers.** A self-contained normal-flow block subtree now starts at y = 0.
The cache key still includes the containing block (including its width and horizontal
position), incoming collapsed margin and adjoining edges. After a hit or a fresh pass,
`block_cache::place` translates the geometry and both baselines by the actual y. The
normal and cached paths make the same choice before layout. This changes rounding in
full layouts too. Repeated movement always starts at the same local origin, so it
cannot accumulate rounding error.

The eligibility walk uses the existing 256-box and 1,024-item limits, counting atomic
inlines too. Larger subtrees, escaping floats, out-of-flow descendants, vertical writing,
columns and relative inline offsets retain the document-coordinate path. An ordinary
container reached by an external float requires matching float geometry. A formatting
context can reuse its own layout beside such a float once the parent has resolved
clearance and the available width. The surrounding floats are restored for the next
sibling. The tests vary fractional positions, reorder sections, change float width
and compare geometry, painting and scroll frames to a fresh pass.

**Generated content.** The box check validates both edges of an inline pseudo-element's
box, including style identity and opacity. A counter reset opens a frame at its first
use on that inline element. The frame survives through its `::after` and closes before
walking the next sibling. A failed check restores the saved counter state before box
generation starts over. A missing anonymous block at a container edge remains valid
when its generated text is collapsible white space and its style wraps.

**Text blocks laid out in place (2026-12-14).** A reused container may also hold blocks with
the box conditions of a plain text block whose inline content is no item (an empty element)
or several plain text items (the text of inline elements without a box of their own, such as
`em`). They are laid out in place in every layout, as before, so full layouts are unchanged,
and they have no entry of their own: the container entry keys each text item (node, text,
text style, Greek upper-casing) and the number of items of each block, since moving an inline
element from one block to the next can keep every text in order. Their inline layout reads no
budget (no inline box), no float and no out-of-flow box, so the stored result is still the
fresh one bit for bit. Atomic inlines, line breaks, generated text and anonymous blocks
still make a container be laid out again (inline boxes no longer do, see below).

**Kept boxes of blocks with inline elements (2026-12-14).** Box generation
(`lode_layout::box_reuse`) keeps the boxes of plain containers whole and of blocks whose inline
content is text and plain inline elements (`a`, `em`, `strong`, `code`, `span` and the like,
with or without an inline box of their own). When it takes such a block's box, one walk over the
block's DOM subtree checks every item as `collect` would push it now: each text item's node, its
style derived from the parent's current allocation with the current opacity of the inline
elements around it, and `Open` and `Close` items exactly around the elements that get an inline
box now (background, border, padding, margin, `vertical-align`, `position: relative`,
`unicode-bidi`, or an empty element with its own font size or line height). Every inline element
must be an HTML `inline` element that is not `<br>`, a replaced element, form control or
`details`, with no counter change, no `::before` or `::after` and no first-line style; anything
else (`display` changes, generated content, atomic inlines) is
generated again. Text, `white-space`, `text-transform`, `direction` and `lang` are not part of the
box (styles are compared by allocation, the text is read by layout). Builds with debug
assertions generate every reused box again and compare the two, so every differential test also
compares box trees.

**Kept blocks with `<br>` (2026-12-14).** The walk also accepts an HTML `<br>` with `display:
inline` and no counter properties: box generation gives it exactly one line break (no generated
content, none of its children, no style, so its `clear` is not part of the box; layout does not
read a line break's `clear`), so the next item must be a line break, and each one costs a check.
Remaining: anonymous blocks (their style is a fresh allocation per generation, whether a run of
inline content between blocks gets one depends on its text, which changes without a new node,
and a parent writes inline effects into the blocks next to them), atomic inlines and generated
content.

**Inline boxes in text blocks laid out in place (2026-12-14).** A text block laid out in place
inside a reused container may now also hold the inline boxes of elements (`Open` and `Close`
items: a `code` with a background, an `a` with padding or a border, a `span` with a margin,
`vertical-align`, an outline or a relative offset) and text items whose style carries text
decorations (the underline of a link; the list is at most `MAX_TEXT_DECORATIONS` long). A block
whose one text item is underlined is not laid out in its own frame (that path still refuses
decorations), so it is laid out in place too, as it always was. The styles of the items may
also hold the one `none` image layer of the `background` shorthand, and an entry charges each
style allocation once. The container entry keys every
item in order with its kind: text items as before, an `Open` item by its element, its style and
the opacity of the inline elements around it, a `Close` item by its position. Inline layout reads
one more input for inline boxes, the budget of inline box fragments of the pass
(`MAX_INLINE_BOX_FRAGMENTS`): an entry records the fragments its layout created and is stored
only from a pass that had budget left at its end, so no box went without its fragments; a hit
needs at least that many left and takes them, so the rest of the pass sees the budget of a fresh
layout. Out-of-flow markers and first-line items require fresh layout.

**Complex normal flow.** If the simple walk fails, a single-position entry can
retain the result. Its flattened key includes child boundaries, order, complete
styles, generated text, control and selection state, image identity, marker
specifications, and nested atomic boxes. An incoming float must match in side,
position, size and order. The hit restores the outgoing float rectangles and
charges the recorded float retries as well as work and inline fragments. A
pass that exhausts either budget produces no such entry. The existing box,
item, text and total memory limits also apply to these entries. Columns,
vertical flow, grids, flex and positioned descendants retain fresh layout.

Box generation checks a sequence of block children with list items or generated
edges as a unit. It visits siblings in DOM order inside a saved counter frame,
recomputes markers and generated edges, and checks the contents of each
ordinary child before accepting it. Failure restores the counters and splits
the sequence for independent reuse. Mixed inline runs can still fall back.

**Step 7, moving mixed runs and nested blocks.** A standalone paragraph
with 2 to 64 inline items can use the existing exact container key. A
self-contained normal-flow block with no incoming floats can use a local
vertical origin even when the simple key is insufficient. Cold and warm
layout both use that origin before translating the result. The bounded
subtree walk rejects escaping floats, out-of-flow markers, positioned
descendants, vertical and multicolumn layout and unsupported box types.
The same limits on work, items, fragments, text and memory apply.
A failed eligibility check still allows exact-position reuse or fresh layout.

The `moved_mixed_runs_and_decorated_subtrees_skip_reflow` differential test
moves 32 mixed paragraphs and 32 decorated nested sections by changing a
header's fractional height. The measured number of blocks laid out fell
from 67 to 3 per repeated move. This measures work, not elapsed time. The
test allows at most five after warm-up, compares against fresh layout and
also edits text and the widths of atomic inlines to exercise invalidation.

## 6. Risks

- **Stale caches** are the main correctness risk of incremental work. Mitigation: differential
  tests and a debug option that runs the full pipeline after every incremental update and compares.
- **Contract churn**: steps 4, 5 and 7 touch the CONTRACT types and most of
  `crates/lode-layout/src/tests.rs` (about 1500 lines).
- **Memory**: 8-byte ids, generation tags, the shaping cache and the kept layout tree.
- **Cross-heap leaks** if any Rust code stores strong JS references outside the documented roots.
- **Boa performance or missing interrupt** could force QuickJS, which brings C and `unsafe`.
- **The resize hypothesis may be wrong**; step 0 exists so effort goes where the time is.

## Answered questions (2026-12-06)

The owner left the JavaScript engine and the process model to the lead (D11 and D12 in
[../DECISIONS.md](../DECISIONS.md)). The former open questions are settled as follows. The owner
can still change a policy answer.

1. An 8-byte `NodeId { index, gen }` is accepted. Detecting a stale handle is worth 4 bytes per id.
2. Boa is the phase 7 engine, subject to the evaluation gate. QuickJS through rquickjs is the
   fallback, in a separate crate that is exempt from `forbid(unsafe_code)` (D11).
3. The resize targets stand: 540 KB under 100 ms, 5.4 MB under 1 s. After step 3 the generated
   540 KB page takes 175 ms (ENGINE_TESTING, "Resize timings"), so the targets are not met yet.
4. `View::render()` may become `&mut self` when step 2 lands. The API is pre-1.0 and has no
   external users besides the shell.
5. `alert`, `confirm` and `prompt` become queued embedder requests in phase 7. The script waits
   for the answer at the next task boundary instead of blocking the engine thread. The exact
   shape is decided with the event loop.
6. Detached-node collection waits for phase 7. In phase 6 only the parser and the embedder
   mutate the tree, so there is little to collect, and a navigation drops the whole document.
   (Superseded: step 4 added collection in the engine's rendering update, because the embedder's
   `DomEditor` can already create nodes in a loop.)
