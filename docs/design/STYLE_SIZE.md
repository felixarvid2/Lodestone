# The size of `ComputedStyle`

Status: analysis, with step B1 and track A (below) implemented.

## Why it matters

`lode_css::ComputedStyle` measured **4,992 bytes** (Rust 1.97, x86-64). It is shared through
`SharedStyle` (an `Arc` with copy-on-write through `DerefMut` / `Arc::make_mut`). A massif
run on a 540 KB page found:

- 4,379 element styles, about 22 MB;
- 6,608 derived text-item styles, about 33 MB (`box_gen::boxed_text_style`: one
  `inherit_from` copy per text item);
- a peak heap of about 100 MB.

So styles are more than half of the peak heap. Every `inherit_from`, `clone` and `make_mut`
also copies the whole struct. Halving the struct halves all of that.

## Measurement

Measured with `size_of_val` / `offset_of!` on every field of `ComputedStyle::default()` in a
throwaway integration test (stable toolchain; no nightly is installed, so
`-Zprint-type-sizes` was not used). Padding is negligible: the fields sum to 4,991 bytes.

### The root cause: `Calc` is stored inline

| Type | Bytes |
| --- | ---: |
| `Linear` (`px + percent`) | 8 |
| `Option<Linear>` | 12 |
| `Option<Nl>` | 24 |
| **`Calc`** (`value`, `lo: [Option<Linear>; 2]`, `hi: [..; 2]`, `nl`) | **80** |
| `LengthPercentage` (`Px` / `Percent` / `Calc`) | 80 |
| `LengthPercentageAuto` | 80 |
| `SizeKeyword` (`FitContentLp(LP)` / `StretchLp(LP)`) | 84 |
| `BorderImageWidth` (`Length(LP)`) | 80 |
| `TrackSize` (in `Vec`s, off the struct) | 160 |

A plain `10px` costs 80 bytes because the enum reserves room for a full `calc()` with two
lower bounds, two upper bounds and a non-linear term. `ComputedStyle` holds **48**
length-percentage slots:

| Holder | Slots |
| --- | ---: |
| `margin`, `padding`, `scroll_padding`, `inset` (`Edges`) | 16 |
| `border_radius` (4 corners x 2 radii) | 8 |
| `size_keywords` (6 keywords) | 6 |
| `border_image.width` | 4 |
| `transform_origin` | 2 |
| `width`, `height`, `min-/max-width`, `min-/max-height` | 6 |
| `text_indent`, `vertical_align`, `row_gap`, `column_gap`, `flex_basis`, `fit_tolerance` | 6 |
| **Total** | **48 slots, about 3,860 bytes (77 %)** |

### Top fields (ranked by bytes)

"Non-default" is a judgment from the code and from what typical pages use.

| # | Field (group) | Bytes | Non-default on typical pages |
| ---: | --- | ---: | --- |
| 1 | `border_radius` | 640 | Uncommon: buttons, cards, avatars (a few % of elements) |
| 2 | `size_keywords` | 504 | Rare: `min-content` / `max-content` / `fit-content` / `stretch` |
| 3 | `border_image` | 456 | Very rare (< 0.1 % of elements) |
| 4 | `margin` | 320 | Common (UA sheet: `body`, `p`, headings, lists) |
| 4 | `padding` | 320 | Common |
| 4 | `scroll_padding` | 320 | Very rare |
| 4 | `inset` | 320 | Only positioned elements (a few %) |
| 8 | `transform_origin` | 160 | Rare (only matters with `transform`) |
| 9 | `width`, `height`, `min_*`, `max_*` (6 fields) | 6 x 80 | `width` / `max-width` common; `min-*` / `max-height` uncommon |
| 10 | `text_indent`, `vertical_align`, `row_gap`, `column_gap`, `flex_basis`, `fit_tolerance` | 6 x 80 | `vertical-align` on table cells and images; gaps on flex/grid containers; `fit-tolerance` essentially never |
| 11 | `grid_column`, `grid_row` | 2 x 48 | Grid items only |
| 12 | 18 `Vec`s (`background_*` 3, shadows 2, `text_decorations`, grid tracks 4, `transform`, `filter`, `mask`, `container_name`, counters 3, `font_feature_settings`) and `quotes`, `list_style_type`, `text_emphasis_style` | 21 x 24 | `background_layers` and `text_decorations` common; the rest rare |
| | Everything else (about 110 scalar / enum fields) | about 300 | |

The groups that are rare *and* commonly named for a Servo-style split are small on their own:

| Rare group | Fields | Bytes today |
| --- | --- | ---: |
| Grid | 4 track `Vec`s, 3 `Option<Arc>`, `grid_column`/`row`, `fit_tolerance`, `grid_auto_flow`, `grid_lanes_direction`, `justify_items`/`self` | about 310 (80 of it is `fit_tolerance`'s inline `Calc`) |
| Transforms and effects | `transform`, `transform_origin`, `filter`, `clip_path`, `mask`, `mix_blend_mode`, `isolate` | about 250 (160 of it `transform_origin`) |
| Multicol | `column_count`, `column_width`, `column_rule_*`, `column_fill`, `column_span` | about 30 |
| Text emphasis | `text_emphasis_style`/`color`/`position` | about 31 |
| Generated content | `content`, `counter_*`, `quotes` | about 112 |
| Scroll | `scroll_margin`, `scroll_padding` | 336 |

Moving the textbook groups (grid, multicol, transforms, filters, masks, emphasis) out of line
saves only a few hundred bytes **unless the length representation is fixed first**: most of
what they cost is inline `Calc`s.

## Proposal

Two tracks. Track A is the large win; track B is the safe incremental one.

### Track A: store `Calc` out of line (the big lever)

Change `LengthPercentage::Calc(Calc)` and `LengthPercentageAuto::Calc(Calc)` to hold a
pointer, e.g. `Calc(Arc<Calc>)`. `Calc` is only produced when a percentage is involved, so
almost every value stays `Px` / `Percent` and never allocates.

Measured with mock enums of the same shape (the `Option<Arc<T>>` of track B measured 8):

| Representation | `size_of` | Per slot saved | x 48 slots |
| --- | ---: | ---: | ---: |
| today (`Calc` inline) | 80 | | |
| `Calc(Box<Calc>)` or `Calc(Arc<Calc>)` | 16 | 64 | about 3,070 bytes |
| `Calc(u32)` index into a table | 8 | 72 | about 3,460 bytes |

With `Arc<Calc>`, `ComputedStyle` goes from about 4,990 to about **1,900 bytes (-62 %)**:
about 34 MB less on the massif page.

Costs and risks:

- `LengthPercentage`, `LengthPercentageAuto` and everything embedding them (`Edges<LP>`,
  `CornerRadius`, `BorderRadius`, `SizeKeyword(s)`, `TransformOrigin`, `VerticalAlign`,
  `FlexBasis`, `Gap`, `FitTolerance`, `BorderImageWidth`, ...) lose `Copy`. There are about 90
  `Calc` construction / match sites and many by-value copies in `lode-layout` and
  `lode-paint` that become `.clone()` or borrows. It is mechanical, but wide (several
  hundred lines over three crates), so it is a change of its own, not a side step.
- Do **not** keep `Copy` with a leaked `&'static Calc` interner: distinct `calc()` values are
  unbounded (script-driven styles, hostile pages), so it leaks without bound.
- A `u32` index needs a per-document table that outlives every style and layout box using it;
  that is a lifetime problem the `Arc` avoids. Prefer `Arc`.

### Track B: move rare groups behind a shared pointer

A generic `StyleGroup<T>` (`Option<Arc<T>>`, `None` meaning "the initial value", which lives in
a `static`). Reads deref to the value or to the static default, so `style.group.field` keeps
working; writes go through `DerefMut` (allocate on first write, then `Arc::make_mut`); a
value equal to the default is stored as `None` so the common case never allocates; equality
is pointer first, then by value. 8 bytes per group.

Order, by bytes saved today and risk:

| Step | Group | Saves today | Saves after track A | Risk |
| --- | --- | ---: | ---: | --- |
| **B1 (done)** | `border_image` | 448 | about 190 | Lowest: 2 write sites, not `Copy` |
| B2 | `size_keywords` | 496 | about 140 | `Copy` with about 126 uses (mostly tests) |
| B3 | `scroll_padding` + `scroll_margin` | 328 | about 72 | Low; used by scrolling only |
| B4 | Grid (tracks, areas, placement, `fit_tolerance`, lanes) | about 300 | about 240 | Medium: read in many grid paths |
| B5 | Transforms and effects (`transform`, `transform_origin`, `filter`, `clip_path`, `mask`) | about 240 | about 110 | Medium: read in paint and stacking-context code |
| B6 | Generated content and counters | about 100 | about 100 | Low |
| B7 | Multicol, text emphasis | about 50 | about 50 | Low |

`border_radius` (640) and `inset` (320) are not rare enough to box blindly, but after track A
they are 128 and 64 bytes and no longer matter.

### Estimated end state

- Track A alone: about 1,900 bytes.
- Track A plus B1 to B7: about 1,000 bytes.
- Then: `Vec<T>` (24 bytes) to `Arc<[T]>` (16) or a thin pointer (8) for the 18 rarely
  non-empty lists, and grouping the remaining inherited text properties (Servo's
  `InheritedText` / `Font` structs, which children share with the parent by pointer):
  about 700 bytes.

### Independent of the struct size: share text-item styles

`boxed_text_style` makes a fresh `inherit_from` copy for every text item (6,608 on the
massif page, more than the elements). All text items of one element with the same opacity
could share one `SharedStyle` (cache the last `(parent pointer, alpha)` in box generation).
That removes most of those copies whatever the struct size.

## Results of step B1

| | `size_of::<ComputedStyle>()` |
| --- | ---: |
| Before | 4,992 |
| After B1 (`border_image: StyleGroup<BorderImage>`) | 4,544 (-448, -9.0 %) |

On the massif page that is about 11,000 styles x 448 bytes, about 4.9 MB, before the
text-item sharing above.

Checks: `cargo test -p lode-css -p lode-layout -p lode-paint` and `-p lodestone` pass (two
wall-clock timing asserts in `lode-css` failed under a load average of about 32 on 4 cores;
one is pure selector matching and still misses its 10 s limit by 0.1 s alone under that load, the other passes when run alone); clippy `-D warnings` is
clean; the 21 demo pages render byte-identical PNGs (release `lode-shell --png
--full-page`) before and after, `borders.html` (which uses `border-image`) included.

## Results of track A

`LengthPercentage::Calc` and `LengthPercentageAuto::Calc` hold an `Arc<Calc>`. Both types, and
the values that embed them, are no longer `Copy`: the resolvers in layout and paint take
references and the other call sites clone. Equality still compares by value (the derived
`PartialEq` of `Arc<Calc>`; no pointer shortcut, which would make a NaN `calc()` equal to itself).

| | `size_of` |
| --- | ---: |
| `LengthPercentage`, `LengthPercentageAuto` | 80 -> 16 |
| `ComputedStyle` (after B1) | 4,544 -> 1,752 (-2,792, -61.4 %) |
| `ComputedStyle` (without B1, measured on the branch before it) | 4,992 -> 1,944 (-61.1 %) |

Allocation stays bounded: style computation allocates one fixed 80-byte `Calc` (96 bytes with
the `Arc` header) per calc-valued slot, only when a `calc()` keeps a percentage, and clones share
it; the `calc()` nesting and term caps of the parser are unchanged. A slot holding a `calc()` costs
16 + 96 bytes instead of 80, which only matters for styles that are mostly unshared `calc()`s.

Callgrind (`measure_one_edit_in_a_nested_page`, `LODE_MEASURE_PASSES=4`, `--toggle-collect=
'*measured_relayout*'`, measured without B1): 190,073,487 instructions before, 182,184,819 after
(-4.2 %).

Checks: `cargo test -p lode-css -p lode-layout -p lode-paint` and `-p lodestone` pass (the
`nth_child_of_complex_s_is_bounded_on_many_siblings` wall-clock assert failed under a load
average of about 30 and passes alone); clippy `-D warnings` is clean; the 21 demo pages render
byte-identical PNGs (release `lode-shell --png --full-page`) before and after, `boxmodel.html`
(which uses `calc(100% - 120px)`) included.
