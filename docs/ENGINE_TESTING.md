# Engine testing

## Status

Last updated: 2027-01-01

- [Isolated renderer](design/RENDERER_ISOLATION.md). Linux tests exercise restricted
  threads, script timers and PNG parity, cross-origin input and navigation, denied loads,
  malformed IPC and recovery after killing the renderer. Local origins exercise
  separate renderer IDs, iframe composition under overlays, postMessage, sandbox and
  embedding restrictions, navigation lifetime and focus loss. Three-origin tests
  exercise nesting, outer ancestor checks and keyboard traversal. Other cases cover
  affine input mapping, inert slots, pointer transparency and the shared slot budget. The `ipc` target runs in
  both fuzz suites.
- [Site corpus v1](../tests/sites/) (2026-12-20). CI replays 100 pages from 14 hosts
  with scripting enabled. Fixes for checkbox activation and viewport scrolling raised
  functional passes from 65 to 100. Pages passing both functional checks and the visual
  threshold rose from 15 to 23 without changes to the similarity scores. Named bundled
  fonts, HTML alignment hints, nested list margins and `:empty` then raised that count
  to 82/100. Fixed UI font metrics, link selectors, float clearance and closed disclosure
  margins raised the score to 97/100. Open Sans italics and broken-image layout
  brought the combined result to **100/100**. Mean similarity rose from 92.65 to 93.66.
  No score fell. Four separate [input workflows](../tests/sites/workflows.py) cover local
  search, disclosure, validation and cross-page navigation with the same test host.
  A separate [100-page input check](../tests/sites/README.md#interaction-coverage)
  requires 100 verified local tasks, including chapter links, text selection,
  a dashboard row and navigation to a release post below the fold.
  The archives, Chromium references and similarity threshold are unchanged. See the [per-page
  results](https://felixarvid2.github.io/Lodestone/#sites) for the latest run on main.
- Module loading, part 32 (2026-12-19). Five groups passed with Chromium 156.0.8078.79
  and Lodestone using the same files in `tests/compat/modules/`. Run
  `python3 -B tests/compat/modules.py` with Python Playwright and local Chromium or
  Google Chrome. The runner intercepts every request. Lodestone uses its mock transport
  with `cargo test -p lodestone --test integration script_modules::part_32_against_chromium`.
- JavaScript compatibility, part 30 (2026-12-19). All five groups in
  `tests/compat/part30.js` passed with Chromium 156.0.8078.79 using
  `python3 -B tests/compat/chromium.py`. The reference runner uses Python Playwright,
  a local Chromium or Google Chrome and an intercepted HTTPS page in a fresh context.
  Run the same fixture in Lodestone with
  `cargo test -p lodestone --test integration script_storage::part_30_against_chromium`.
  This integration test uses the local mock transport and requires no browser.

- Test results (2026-12-06, Linux x86_64, Rust 1.97, `cargo test --workspace`): 3722 passed,
  0 failed, 0 ignored.
  - lode-css 763 (152 unit, 17 in `tests/background_layers.rs`, 8 in `tests/bidi.rs`, 17 in
    `tests/border_image.rs`, 29 in `tests/calc.rs`, 4 in `tests/clear.rs`, 17 in
    `tests/container.rs`, 13 in `tests/container_units.rs`, 18 in `tests/counter_style.rs`, 12
    in `tests/counters.rs`, 222 in `tests/css.rs`, 40 in `tests/custom_properties.rs`, 8 in
    `tests/details.rs`, 10 in `tests/emphasis.rs`, 10 in `tests/first_line.rs`, 6 in
    `tests/float.rs`, 4 in `tests/font_family_names.rs`, 12 in `tests/font_features.rs`, 11 in
    `tests/form_states.rs`, 7 in `tests/has.rs`, 3 in `tests/img_hints.rs`, 13 in
    `tests/layer.rs`, 20 in `tests/logical.rs`, 8 in `tests/marker.rs`, 12 in
    `tests/multicol.rs`, 18 in `tests/nesting.rs`, 5 in `tests/overflow_clip_margin.rs`, 7 in
    `tests/pointer.rs`, 14 in `tests/property_rule.rs`, 10 in `tests/pseudo.rs`, 24 in
    `tests/scope.rs`, 2 in `tests/sheet_base_url.rs`, 10 in `tests/text_wrap.rs`), lode-dom 53,
    lode-fuzz 27 (3 unit, 24 in `tests/regressions.rs`), lode-html 95 (55 unit, 39 robustness, 1
    html5lib conformance harness), lode-layout 872, lode-net 181 (52 unit, 9 in `tests/body.rs`,
    11 in `tests/cache.rs`, 6 in `tests/cookies.rs`, 9 in `tests/data_url.rs`, 6 in
    `tests/fetch.rs`, 25 in `tests/http.rs`, 5 in `tests/origin.rs`, 11 in `tests/policy.rs`, 28
    in `tests/redirect.rs`, 5 in `tests/referrer.rs`, 14 in `tests/sniff.rs`), lode-image 11,
    lode-paint 376, lode-text 64, lode-shell 27 (14 unit, 13 CLI), lodestone 1254 (66 API tests,
    6 in `tests/absolute_position.rs`, 5 in `tests/aspect_ratio.rs`, 12 in
    `tests/async_stylesheets.rs`, 19 in `tests/background_images.rs`, 13 in
    `tests/background_layers.rs`, 13 in `tests/base_url.rs`, 13 in `tests/bidi.rs`, 10 in
    `tests/blend_modes.rs`, 22 in `tests/border_image.rs`, 12 in `tests/borders.rs`, 8 in
    `tests/box_shadow.rs`, 9 in `tests/clip_path.rs`, 3 in `tests/color_functions.rs`, 3 in
    `tests/complex_selectors.rs`, 16 in `tests/container_queries.rs`, 20 in
    `tests/container_units.rs`, 5 in `tests/counter_style.rs`, 16 in `tests/counters.rs`, 18 in
    `tests/details.rs`, 5 in `tests/encoding.rs`, 16 in `tests/filters.rs`, 24 in
    `tests/find.rs`, 17 in `tests/first_letter.rs`, 41 in `tests/first_line.rs`, 5 in
    `tests/float_lines.rs`, 2 in `tests/font_fallback.rs`, 6 in `tests/font_features.rs`, 7 in
    `tests/font_synthesis.rs`, 3 in `tests/font_units.rs`, 13 in `tests/form_controls.rs`, 19 in
    `tests/form_controls_part5.rs`, 18 in `tests/form_editing.rs`, 18 in
    `tests/form_selection.rs`, 23 in `tests/form_submission.rs`, 14 in `tests/fragments.rs`, 7
    in `tests/generated_content.rs`, 21 in `tests/gradients.rs`, 9 in `tests/grid.rs`, 4 in
    `tests/grid_baseline.rs`, 6 in `tests/grid_part2.rs`, 2 in `tests/has_selector.rs`, 16 in
    `tests/hit_test.rs`, 2 in `tests/http_cache.rs`, 13 in `tests/http_images.rs`, 36 in
    `tests/images.rs`, 8 in `tests/justify.rs`, 17 in `tests/keyboard.rs`, 3 in
    `tests/layout_cache.rs`, 16 in `tests/line_clamp.rs`, 5 in `tests/list_inside.rs`, 6 in
    `tests/logical_properties.rs`, 11 in `tests/marker.rs`, 17 in `tests/mask.rs`, 3 in
    `tests/math_round.rs`, 3 in `tests/media_features.rs`, 12 in `tests/multicol.rs`, 3 in
    `tests/nesting.rs`, 7 in `tests/net_security.rs`, 11 in `tests/network_nav.rs`, 6 in
    `tests/oblique.rs`, 7 in `tests/outline_radius.rs`, 7 in `tests/overflow.rs`, 4 in
    `tests/overflow_clip_margin.rs`, 25 in `tests/pointer.rs`, 4 in `tests/property_rule.rs`, 19
    in `tests/pump_mutation.rs`, 1 in `tests/raster_counters.rs`, 19 in `tests/redirects.rs`, 23
    in `tests/refresh_favicon.rs`, 18 in `tests/responsive_images.rs`, 11 in
    `tests/rounded_borders_clip.rs`, 8 in `tests/rtl_layout.rs`, 3 in `tests/scope.rs`, 13 in
    `tests/scroll_containers.rs`, 17 in `tests/scrollbars.rs`, 23 in `tests/selection.rs`, 6 in
    `tests/size_keywords.rs`, 5 in `tests/small_caps.rs`, 5 in `tests/soft_hyphens.rs`, 7 in
    `tests/sticky.rs`, 19 in `tests/stylesheets.rs`, 4 in `tests/system_fonts.rs`, 5 in
    `tests/tab_size.rs`, 19 in `tests/tables.rs`, 12 in `tests/tables_collapse.rs`, 4 in
    `tests/tables_minmax.rs`, 15 in `tests/tables_part3.rs`, 7 in
    `tests/text_decoration_style.rs`, 8 in `tests/text_emphasis.rs`, 3 in
    `tests/text_overflow.rs`, 8 in `tests/text_shadow.rs`, 5 in
    `tests/text_underline_offset.rs`, 13 in `tests/text_wrap.rs`, 18 in `tests/transforms.rs`, 7
    in `tests/vertical_align.rs`, 11 in `tests/visibility_canvas.rs`, 16 in
    `tests/web_fonts.rs`, 15 in `tests/z_index.rs`, 8 in `tests/zoom.rs`, and 1 reftest harness
    over 5 pages).
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo deny check bans licenses sources` pass on the same date.
- html5lib-tests (tree construction): **Implemented**. Upstream files vendored from
  web-platform-tests, plus 48 hand-written cases. Result: 1877 passed, 0 failed, 0 skipped.
- Reftests (rendered PNG vs committed reference): **Implemented** (5 pages)
- Robustness tests (random and malformed input, deep nesting): **Implemented** (39 tests in
  `lode-html`, including fragment parsing and foreign content; see Robustness below)
- Fuzzing: **Implemented**. cargo-fuzz targets in `fuzz/`; `lode-fuzz` grammar-aware fuzzer
  (1M+ iterations, 0 failures). CI jobs `fuzz-smoke` and `fuzz-libfuzzer`.
- WPT CSS reftests (vendored subset, pass-count floor): **Implemented** (1000 tests with 864 passing, see
  WPT below)
- CI workflow (`.github/workflows/ci.yml`: fmt, clippy, test, deny, independence check):
  **Implemented**
- Last recorded run: 2026-12-06, command above. Results are recorded here only after the command
  has actually run.

## Test types

### Unit tests

Each crate has unit tests for its own behaviour. Run with `cargo test --workspace`.

### Integration test binaries

`lodestone`, `lode-css`, `lode-js` and `lode-net` build one integration test binary each, not one
per file (`autotests = false` and a single `[[test]] name = "integration"` in the crate's
`Cargo.toml`): linking the engine once instead of 177 times is most of the test build time. Every
`tests/*.rs` file stays where it is and is a module of `tests/integration.rs`
(`#[path = "foo.rs"] mod foo;`, sorted). A new test file must be added there;
`every_test_file_is_a_module` fails otherwise. Run one file's tests with
`cargo test -p lodestone --test integration foo::` (a substring filter: `keyboard::` also runs
`iframes_keyboard::`). The tests of all files share one process, so a
test that changes process-wide state (environment variables, the panic hook, the working
directory) must restore it and must not run in parallel with tests that read it.
`crates/lode-css/tests/specified_values.rs` checks the canonical text of declared values,
including math function serialization (CSS Values 4 §10.13); `lode-css` unit tests in
`src/fold.rs` check the serializer's depth and operand caps and malformed inputs.

### html5lib-tests (tree construction)

The harness in `crates/lode-html/tests/conformance.rs` runs every `.dat` file in
`tests/conformance/` and `tests/html5lib/`. The upstream tree-construction files (55 `.dat` files from web-platform-tests
`html/syntax/parsing/resources/`) are vendored in `crates/lode-html/tests/html5lib/` (see its
README), with 48 hand-written cases in `crates/lode-html/tests/conformance/`.

Result: 1877 passed, 0 failed, 0 skipped. Cases whose expected tree contains SVG or MathML
elements run, and so do `#document-fragment` cases whose context element is an SVG or MathML
element (an optional `svg`/`math` prefix, section 13.2.6.5, with optional attributes such as
`encoding="text/html"`). `#document-fragment` cases run through
`parse_fragment_with_options`, serialized with `serialize_html5lib_fragment`. `#script-on` cases are
parsed with `ParserOptions { scripting: true }`. The processing-instruction cases that used to fail
now pass; see `crates/lode-html/tests/html5lib/FAILURES.md`.

The tree builder is checked with a pass-count floor (`BASELINE = 1877`): the number of passing cases
must not drop below the recorded value. The floor is raised when the count rises. History: 951, then
1017, then 1319, then 1325, then 1337, then 1457 (the `template.dat` cases and one `tests18.dat`
template case now run), then 1577 (the 120 `#document-fragment` cases with an HTML context element
run), then 1875 (the 298 SVG/MathML foreign-content cases, including the foreign fragment
contexts, now run), then 1877 (two hand-written `annotation-xml` context cases with and without
an `encoding` attribute). This is a non-regression check, not a claim of conformance. No other WPT
tests are run yet.

### JavaScript through the public input API

Run `cargo test -p lodestone --test integration dom_events::todo_page` for the first M4 task list.
The fixture in `crates/lodestone/tests/pages/todos.html` runs with scripting enabled.
The test types into a real input, submits with Enter, clicks the filter and action buttons,
and checks the live DOM and rendered pixels after each change. The same test suite checks
that a script-set colour swatch returns to its default when the user clicks Reset.

Run `cargo test -p lodestone --test integration script_navigation::` for Location and History, same-document
events, scroll restoration, bounded state cloning, form submission and CSP redirects. These
tests use `MockFetcher`, including for deferred loads. `tests/form_submission.rs` and
`tests/form_frames.rs` cover `dirname` submission entries (from `dir` attributes and computed
`direction`) in GET and every POST encoding, in page and frame documents.

Run `cargo test -p lodestone --test integration script_sources::` for classic script loading. A mock fetcher
and a gated worker check parser order, `DOMContentLoaded`, `load`, cancellation, insertion,
redirect policy, CSP, SRI, CORS, error muting and `document.currentScript`.

Run `cargo test -p lodestone --test integration -- script_storage:: script_fetch::` for origin isolation,
cookie visibility, asynchronous requests, cancellation, CSP, CORS and preflights. The HTTP
transport tests in `lode-net` with `http-client` use loopback sockets.

### Keyboard input and focus

Run `cargo test -p lodestone --test integration keyboard::` for scrolling keys, Tab and Shift+Tab focus
order, `:focus` / `:focus-visible` / `:focus-within`, the UA focus ring, autofocus after load
(including a dialog shown later), access keys and Enter on links. Scripted cases run on a thread
with a 256 MiB stack. `cargo test -p lodestone --test integration iframes_keyboard::` covers keys and focus
inside frames. `crates/lodestone/tests/overscroll_behavior.rs` checks `overscroll-behavior` on
scroll containers: wheel and key chaining past a box's end with `auto`, `contain` and `none`,
axis independence, nested containers and boxes without overflow;
`crates/lode-css/tests/overscroll_behavior.rs` covers its parsing, cascade, logical longhands,
serialization and `@supports`.

### CSS animations, transitions and time

The keyframe tests in `crates/lodestone/tests/transitions.rs` use the same explicit clock.
They check pixels during delays, alternating iterations, fractional fills, pause and resume,
cancellation when hidden, idle wakeups, script edits, generated boxes and frame events.
`crates/lode-css/tests/css.rs` covers list parsing, serialization and limits.
`crates/lode-js/tests/platform.rs` exercises live keyframe lists, selector edits,
timing, playback handles and quotas, and `platform::motion_overall_progress_and_timeline_duration`
checks `Animation.overallProgress` (missing effect, unresolved time, zero and infinite effect ends,
delays, clamping) and `AnimationTimeline.duration` on document timelines;
`scroll_animation::scroll_animation_timeline_duration_is_100_percent` checks that a CSS
scroll-driven animation's timeline is not `document.timeline`, reports `100%` as a fresh
`CSSUnitValue` even after the page replaces `CSS.percent`, and that document timelines report
null. View tests also cover registered and discrete
variables, inheritance, priority, reversal, script controls and computed style, and
`transitions::css_animations_start_in_the_script_that_sets_them` checks that a script during
parsing sees CSS animations it starts (setting `animation-name`, inserting an element or a
`@keyframes` rule), their `pending`/`ready` state, same-flush cancellation, pseudo-element
listing order and `effect.pseudoElement`; `css_animation_control_from_script_clears_and_pauses_the_style`
checks cancel, seek and style-driven pause from retained objects.
The GPU compositor test samples one scene at five instants, compares it with
freshly pumped CPU frames and checks that tile uploads stay constant. A separate
test covers fallback for layout changes and clipping.

Transitions are timed only by the `now` given to `View::pump`, never by the clock, so their
tests are deterministic: they take one `Instant::now()` as an origin and pump at explicit
offsets (`t0`, `t0 + 250 ms`, `t0 + 500 ms`, ...), never sleeping. A style change made with
`View::mutate` (or by a script timer) starts its transitions at the `now` of the pump whose
rendering update sees it. A style flush that a script read causes is a style change event
(CSS Transitions 1 §3): `transitions_start_at_a_script_style_flush` checks that a change made
before a computed style, geometry or `getAnimations()` read starts, reverses or retargets a
transition there and returns its value (a negative delay included) from the same read.
`parse_time_transitions_start_at_the_flush_and_continue`,
`parse_time_insertions_and_starting_style_at_a_flush` and
`generated_boxes_and_shown_elements_at_a_script_flush` check the same during parsing, that
the transitions, CSS animations and events of the partial document continue in the built page,
that inserted or reinserted elements start none without `@starting-style`, and generated boxes.
`flush_started_transition_events_come_before_a_flush_cancel`,
`flush_cancel_events_report_the_active_time`,
`paused_and_finished_flush_transitions_fire_their_events`,
`cancelling_a_flush_transition_clears_its_timeline_or_hides_it` and
`transition_all_and_repeated_lists_fire_one_event_per_longhand` check the events of
flush-started transitions: run/start before a same-change cancel, the active time for negative
delays and removal, `display: none` or a cleared timeline, the paused-seek and `finish()` phase
events, and one event per longhand for `all` and repeated lists.
`registered_custom_property_transitions_use_named_and_all_lists` checks named and `all` custom
property transitions from a script flush with negative delays and `transitionProperty`;
`unregistered_custom_properties_transition_discretely_with_allow_discrete` checks the discrete
rule, newly declared transitions, keyframes and `finish()`, and
`a_custom_property_transition_overrides_important_and_its_var_uses_follow` checks the cascade
order of a transitioned custom property over an `!important` declaration and in `var()` uses
(its element and a child); `lode-css` covers that `<transform-function>` and `<transform-list>`
do not interpolate across types.
`crates/lodestone/tests/transitions.rs` renders frames at chosen
times and checks pixels (the colour half way through a 1 s transition, a reversed transition,
delays and `steps()`, opacity and width), the wakeup of one frame, and with scripting the order
and details of `transitionrun` / `transitionstart` / `transitionend` / `transitioncancel` and
the animated value `getComputedStyle` returns (sampled at the frame's time for a script read, also
during parsing), transitions inside `<iframe>` documents (their
pixels, their events, and no wakeup once the frame navigates or is removed), a container
query that flips while its container's width transitions, and `display: none` with a
`display` transition (`allow-discrete`) that keeps the element and its children rendered until
the fade ends. `incremental_layout.rs` checks that every frame of
a width transition equals a full style and layout with the same animated values (block reuse
and the block cache stay exact) and that a finished transition leaves exactly the after-change
style. Timing functions and interpolation have unit tests in `lode-css` (`transition.rs`),
including `math-depth` transitions between `add()`, `auto-add` and integer values
and the rescaling of `font-size: math`.
`crates/lodestone/tests/calc_size.rs` pumps transitions between lengths and sizing keywords
(`auto`, `min-content`, `max-content`, `fit-content`, `min-` / `max-` forms) and `calc-size()`
values through `interpolate-size: allow-keywords` and checks the used width and height half
way through, that the after-change `interpolate-size` is the one used, and that
`numeric-only` keeps the discrete jump. With scripting it also animates `min-width` through
Web Animations and CSS animations with `interpolate-size: allow-keywords` (including negative
timing, extrapolation beyond 1 clamped to zero only in layout, implicit endpoints, discrete
different keywords and `none`), compares each computed value with an element declaring the
expected `calc-size()` text, and checks a transition's computed value at its endpoints. It
also checks `calc-size()` in flex-basis and grid
tracks end to end; `crates/lode-layout/src/tests/grid_calc_size.rs` covers each keyword basis,
`minmax()` breadth separation, `fit-content` capping, auto repeats and `grid-auto-columns`.
`an_edit_examines_only_the_restyled_transition_elements` checks through
`Transitions::last_scanned` that an edit on a page with 300 transition elements examines only
what the update restyled. `a_pump_that_starts_a_transition_lays_out_once` counts layouts
(`DebugCounters::relayouts`) and `FrameInvalidated` events: the update that starts a transition
lays out once. `a_stylesheet_edit_starts_transitions_from_the_old_styles` and
`a_media_change_starts_transitions_from_the_old_styles` check that a full restyle transitions
from the replaced styles; `an_inherited_property_transitions_to_the_parents_after_change_value`
(`lode-css`) that a child inheriting an animated `color` is not restarted each frame; and
`transition_events` (`lode-js`, `dom_events.rs`) the `TransitionEvent` interface, and
`transition_and_animation_events_carry_an_animation_member` (`dom_events.rs`) and
`transition_and_animation_events_carry_their_animation_objects` (`lodestone`, `transitions.rs`)
the `animation` member of both event types, including host-dispatched events.

The `relayout` and `restyle` fuzz targets (`lode-fuzz`) declare transitions of a few frames in
some documents and `style` values (`RELAYOUT_TRANSITION_CSS`, `RESTYLE_TRANSITION_CSS`, `*
{ transition: all ... }`) and advance time by seeded steps of a few milliseconds, pumping up to
two frames without edits after each step; every frame must equal a full cascade (and, for
`relayout`, a layout from scratch) with the same animated values.
`relayout_exercises_the_layout_cache` and `restyle_exercises_transitions` check that frames
with running transitions are compared at all.

The `frames` fuzz target does the same for iframe documents: a page of one to three `srcdoc`
iframes (some nested one level deeper, some sandboxed) whose documents have their own sheets
(transitions, media queries on the frame viewport, `:hover`). In half the runs scripting is on
and frame scripts edit their own documents (classes, `style`, attributes, text, insertions,
moves, removals, `<style>` text, the nested iframe) at once, from timers, intervals, animation
frames and `message` listeners the page script posts to. Between pumps the page edits the
iframes through `View::mutate` (size, `display`, `sandbox`, a new `srcdoc`, moves, removals, a
new iframe), resizes the view or moves the pointer. After every pump (repeated at one time while
the wall-clock frame script budget leaves work over, so runs reproduce) the frame documents must
pass `View::debug_check_frames` and the render must have the viewport's size.
`frames_exercise_incremental_frame_restyles` checks that frame documents are restyled
incrementally at all and that the generated scripts throw nothing uncaught. It is slow (a page
with script contexts per input), so `all` leaves it out and CI runs it on its own:
`cargo run --release -p lode-fuzz -- frames --iterations 300 --seed 1`.

`measure_one_style_edit_in_a_page_with_transitions` (release, `--ignored`) changes the style of
one plain element on a page with 800 links and buttons that have a `transition`; the measured
function is `measured_relayout_update` (one `pump`), so the callgrind command above selects it.
Instructions (`LODE_MEASURE_PASSES=4`, the 4 measured passes), 2026-12-15: 248.5M before
`after_style` was limited to the restyled elements, 239.8M after; `Transitions::after_style`
itself went from 9.31M (a walk over every element with a transition style) to 0.04M. Layout
(204M) dominates both. Deciding the transitions before the layout (one rendering update) and
passing inherited after-change values down the cascade: 241.07M to 240.52M on this page, and
57.15M to 56.99M on `measure_one_edit_in_a_nested_page` (same command, 2026-12-15).

### Reftests

The engine renders a test page to RGBA and compares it with a committed PNG reference. Reference
images and pages are in `tests/reftests/` (`blocks`, `margin-collapse`, `text-wrap`, `pre`,
`cascade`). They are rendered at 400x300. The comparison uses a per-channel tolerance of 2, and at
most 0.1% of pixels may differ. Rendering is CPU-only (tiny-skia), so output is deterministic on the
same platform and the bundled fonts are used. `LODE_UPDATE_REFTESTS=1` regenerates the
references. The references are Lodestone's own reviewed output, so these tests are regression
tests. They are not browser-verified. Image diff tools live in `lode-paint`.

### Robustness

- Random and malformed input must not panic. Parsers are fed random bytes and strings.
- Deep nesting must not overflow the stack. The DOM iterators are iterative, and CSS block
  parsing is non-recursive.
- Foreign content is bounded: breakout tags pop until an HTML element or an integration point,
  the foreign end-tag walk visits each open element at most once per token (the stack is capped at
  512), and CDATA sections and NULL characters cannot recurse. `foreign_content_is_bounded` covers
  2 048 nested SVG elements, 10 000 breakout tags, unterminated CDATA and huge foreign attribute
  sets under a 20 s budget.
- Frame scrollbars are bounded work per frame (a viewport bar per overflowing axis and one bar per scroll container, 1 024 containers at most, and a constant number of items), and
  `crates/lodestone/tests/iframes_scrollbars.rs` feeds a 10^8 px frame document, a 100 000 px
  frame and NaN / infinite pointer points through rendering, press, drag and release, asserting
  no panic and a finite scroll offset.
- `::file-selector-button` (CSS Pseudo-Elements 4 §3.5): `crates/lode-css/tests/pseudo.rs` checks
  matching on file inputs only, inherited values, custom properties, pseudo-classes and hostile
  selectors (20 000 trailing `:hover` tokens and 5 000 rules under the selector budgets);
  `lode-layout` (`tests/forms.rs`) and `lode-paint` (`file_selector_button_tests.rs`) check the
  button box's style and paint; `crates/lodestone/tests/form_controls_part5.rs` and `cssom.rs`
  check author styles, hover, incremental restyle, `display: none` and `getComputedStyle`.
- `CSSPseudoElement` and `Element.pseudo()`: `crates/lode-js/tests/dom_cssom.rs` checks the
  interface members and shape, the one object per element and type, argument conversion and error
  cases, and selector parsing of 20 000-byte and NUL-laden strings without panics;
  `crates/lodestone/tests/geometry_utils.rs` checks the generated block, inline-block and
  out-of-flow `::before`/`::after` boxes, every box kind, transforms, conversions between the
  pseudo-element and its origin, boxless pseudo-elements and identity under bounded inputs.
- `:heading` and `:heading()` (Selectors 5 §8, HTML §4.3.11.1): `crates/lode-css/tests/heading.rs`
  checks parsing (integer lists, decimals, `an+b` forms, `calc()`/`var()` and empty lists),
  `h1`–`h6` matching with `aria-level` and `role=heading` ignored, nested `headingoffset` and
  `headingreset`, clamping, negative and unparsable offsets, non-HTML ancestors, shadow roots and
  slots, inert XML elements in the XHTML and SVG namespaces, specificity, DOM queries, incremental
  restyle equality after `headingoffset`, `headingreset` and `xmlns` changes, and a 5 000-deep
  chain with a 20 000-digit offset; `crates/lode-js/tests/reflection.rs` checks the
  `headingOffset`/`headingReset` IDL reflection and `matches()` on prefixed XHTML elements.
- Scroll snapping considers at most 4,096 targets per document (`MAX_SNAP_TARGETS`), built in
  one iterative walk of the DOM and the layout tree; wheel, key, fragment and after-layout
  re-snaps clamp every offset to the scrollable overflow. The re-snap walks only the old and
  new snap groups and their positions, bounded by the same targets and containers.
  `hostile_scroll_snap_properties` in `crates/lode-fuzz/tests/regressions.rs` feeds huge,
  negative and `calc()` padding and margins with every snap axis and stop on 300 nested scroll
  containers under the budget. `crates/lodestone/tests/scroll_snap.rs` covers targets moved by
  layout, lost alignment, proximity, smooth behavior, focused/targeted preference and an
  animated `scroll-snap-align`.
- Anchor functions inside math functions and nested anchor fallbacks are bounded: at most
  `lode_css::MAX_CALC_ANCHORS` (8) anchor terms per math function and at most
  `lode_css::MAX_ANCHOR_DEPTH` (8) nested anchor functions per value (a deeper value is
  invalid), each falling back on the existing attribute and token budgets; layout resolves
  each term as one anchor lookup and nested fallbacks with a remaining-depth counter under
  the existing `MAX_ANCHOR_WORK` budget. Tests in `crates/lode-css/tests/anchor.rs`,
  `crates/lode-layout/src/tests/anchor.rs` and `crates/lodestone/tests/anchor_position.rs`
  cover the functions, nested fallbacks in each permitted property, missing anchors,
  self-reference cycles, scope and caps, as well as every `anchor-parse-valid` and
  `anchor-size-parse-valid` CSSOM serialization case, the parse-invalid cases and bounded
  serialization (the canonicalizer follows at most `MAX_ANCHOR_TEXT_DEPTH` 16 nested anchor
  functions and leaves deeper or malformed text to the generic token serializer);
  `hostile_nested_anchor_fallbacks` in
  `crates/lode-fuzz/tests/regressions.rs` feeds deep nesting, huge token lists and malformed
  functions through parsing, style and layout.
- `image-set()` parsing is bounded: at most 64 options, 8192-byte URLs and 256-byte `type()`
  strings, with one linear pass and one sort of at most 64 resolutions per computed value.
  `hostile_image_set_values` in `crates/lode-fuzz/tests/regressions.rs` feeds 64, 65 and 500
  candidates, huge and tiny resolutions, 5000-byte type strings, nested and unclosed calls
  through `background-image`, `content` and `list-style-image` under the budget.
- Gradients in generated `content` use the gradient parser's caps (at most 256 stops per
  gradient and the shared calculation limits) and the content item cap (64 items); a gradient is
  one replaced box painted once in its content box. `crates/lode-css/tests/pseudo.rs` covers
  parsing, computation, serialization, zoom scaling and the stop cap; `crates/lode-css/tests/zoom.rs`
  covers zoomed stop lengths; `crates/lode-paint/src/image_tests.rs` and
  `crates/lodestone/tests/generated_content.rs` cover layout, paint, the default object size,
  replaced elements, restyle and malformed values; `hostile_gradient_content_values` in
  `crates/lode-fuzz/tests/regressions.rs` feeds malformed, deep and huge gradients through
  parsing, style, layout and paint under the budget.
- SMIL animated attribute values (`crates/lode-css/src/smil.rs`) use the same bounded lookup for
  the cascade, `lode-svg` snapshots and `animVal`: at most 64 animation elements, 1024 values of
  at most 4096 bytes each, 1024 path commands per value and 16384 nodes per scan, skipped when
  the document has no SVG `<animate>` or `<set>` element. Moving or pausing the clock logs one
  mutation that restyles and redraws inline `<svg>`. `smil::tests` covers `calcMode` `spline` and
  `paced`, `keyTimes`, `keySplines`, `additive="sum"`, malformed key controls and bounded path
  and point parsing. Tests also live in `crates/lode-css/tests/svg.rs`,
  `crates/lode-css/src/share_tests.rs`, `crates/lode-svg/src/tests.rs` and
  `crates/lodestone/tests/smil.rs`.
- `<meta name="theme-color">` discovery is bounded: the colour parser is capped at 1024-byte
  content, the media query list uses the media parser's query and token caps, and one walk of
  the page document runs per commit, relevant mutation batch or media-affecting change.
  `hostile_theme_color_metas` in `crates/lode-fuzz/tests/regressions.rs` feeds 100 000-byte
  colours and media lists, 5000 invalid metas followed by a valid one and thousands of media
  queries under the budget.
- Measured in release builds (2026-12-05, architecture review). HTML and CSS parsing stays linear:
  1M unclosed `(` in 0.23 s, 1M stray end tags in 0.14 s, 200k nested divs in 0.44 s.
- Regressions found and fixed in the review, each with a measured before and after:
  - Inline layout was quadratic: 2.4 MB of spans took 90 s; 100 000 spans now render in 0.92 s.
  - Duplicate classes made selector matching quadratic: 80 KB took 2.9 s; now 0.02 s.
  - Selector matching cost rules times depth per element: 241 KB took 47 s; now 0.51 s, using an
    ancestor counting Bloom filter and budgets (see [SECURITY_MODEL.md](SECURITY_MODEL.md)).
  - Each frame cost as much as the whole document. Rendering now translates and culls; it is still
    linear in the number of display items per frame.
  - Intrinsic sizing re-measured every subtree once per nesting level: 150 nested wrapping flex
    containers with 600 nested flex spans (750 boxes) took 3.6 s, above the fuzz check's 2 s
    threshold. Each `BoxNode` now memoizes its content measure, so the same input takes about
    410 ms in a release fuzz run; `nested_wrapping_flex_measures_each_box_once` is the regression
    test.
- Adversarial pages can hit the matching budget. Selectors that still need an ancestor walk then
  stop matching. This is a deliberate deviation that affects only such pages.
- The `~` combinator scans at most 512 sibling steps per match. `a ~ b` does not match when the
  nearest `a` is more than 512 siblings back. This is a documented deviation; see
  [SECURITY_MODEL.md](SECURITY_MODEL.md).

### Fuzzing

Two layers, both calling the same entry points in `crates/lode-fuzz` (`fuzz_html`, `fuzz_css`,
`fuzz_style_attr`, `fuzz_pipeline`, `fuzz_decode`, `fuzz_data_url`, and the later ones below). None may panic on any input. The pipeline target loads the
bytes at 64x64, applies a byte-chosen resize and scroll, renders, and asserts: frame size equals
viewport, fully opaque, `document_height()` finite and >= 0, `scroll_y()` within bounds.

- Stable driver (grammar-aware generators plus byte mutation of `tests/fixtures` and
  `tests/reftests`; catches panics; flags inputs slower than 2 s):
  `cargo run --release -p lode-fuzz -- <html|xhtml|css|style_attr|pipeline|restyle|relayout|frames|decode|data_url|image_decode|svg|woff2|sniff|redirects|url_policy|http_headers|csp|ipc|websocket|script|all> --iterations 20000 --seed 1`
  (also `--max-len`, `--slow-ms`, `--artifacts`). A failing input is written to
  `fuzz/artifacts/<target>/` and the exit code is non-zero. `--replay FILE` (repeatable) runs saved
  inputs once each and prints the time per input, which separates a real slow input from a
  machine that was busy when it was flagged. CI runs this as `fuzz-smoke`.
- libFuzzer (coverage-guided, needs nightly and `cargo install cargo-fuzz --locked`). The root
  `rust-toolchain.toml` pins stable, so name nightly explicitly:
  `cd fuzz && cargo +nightly fuzz run script -- -max_total_time=60`.
  Targets that run scripts (`script`, `pipeline`) need
  `ASAN_OPTIONS=detect_stack_use_after_return=0`: AddressSanitizer otherwise moves locals off the
  stack, and the script engine measures its depth by the address of one.
  The `fuzz-libfuzzer` job in `.github/workflows/ci.yml` lists the targets it runs.
- The generators cover the newer features too: `calc()`/`min()`/`max()`/`clamp()` (including
  division by zero and overflow), `var()` chains and cycles, `@media` queries and nesting,
  `:is()`/`:not()`/`+`/`~` selectors, `border-radius`, `opacity`, `overflow`, `position` offsets,
  `font` shorthand, list-style types, `<ol start>`/`type`/`reversed`, and 3 to 600 levels of
  nested boxes with those styles.
- Confirmed bugs found this way get a test in `crates/lode-fuzz/tests/regressions.rs` (use
  `#[ignore = "BUG: ..."]` until fixed). The file also holds hand-picked adversarial inputs for
  the features above (deep calc, var() cycles and fallback chains, 3000 nested
  overflow/opacity boxes, huge radii and offsets, huge `<ol start>`).

The `script` target selects up to 24 operations from a fixed set of JavaScript statements.
Each input starts with a fresh document and event loop. The generator combines DOM edits
and form values with dispatched events, microtasks, and timers on a simulated clock.
For nonempty inputs the first and last bytes of the bounded sequence also
select two short checks, one before and one after those operations. They
cover transfer items, touch lists, matrix transforms, popovers, live range
offsets, editability, performance marks, image data (at most 16 by 16
pixels), node equality and order, UTF-16 splits, named radio groups and
indexed option edits. Checks that transfer nodes to inert documents cover
static and live lists, form collections, overlapping observer registrations
and the observation of recently removed subtrees across a return trip.
The 28 checks also exercise attribute handles and reflection, token iterators,
qualified XML and SVG names, rejected attribute insertions, and live node
iterators. Conversion and filter callbacks can move the target, an earlier
argument or the iterator root. A rejected edit must preserve its fragment.
Each check runs as a separate task, with the same 4096 byte source
and queue limits. The input never supplies JavaScript text. A single byte
repeats a check across task boundaries. The target checks callback counts,
checkbox state, queue limits, tree links and reachability after collection.
Only the document wrapper and its pin should remain. Run
`cargo run --release -p lode-fuzz -- script --iterations 20000 --seed 1` or use `all`.
CI also runs the matching libFuzzer target on nightly for 60 seconds.

Image decoding has the `image_decode` target (`lode_fuzz::fuzz_image_decode`: PNG, JPEG, GIF and WebP
under small limits, checking that a success matches the probed size and is premultiplied), seeded
with 1x1 images and signature-prefixed noise. Both CI drivers include `image_decode`.
The SVG target runs in `lode-fuzz all`. It generates paths with arcs, gradients and internal
reuse, mutates XML and checks the pixel limits and premultiplied colours. Replay a seed with
`cargo run --release -p lode-fuzz -- svg --iterations 20000 --seed 23` or run the standalone
`cargo +nightly fuzz run svg` target in `fuzz/`.

Networking targets (phase 6 M3.12), each with a structure-aware generator in `crates/lode-fuzz/src/generate.rs`
(inputs use the length-prefixed byte format of `lode_fuzz::wire`, so any byte string is valid) and checks beyond
"does not panic" (the invariants are listed in the doc comments of `crates/lode-fuzz/src/net.rs`):

- `sniff`: MIME sniffer over arbitrary declared types, `nosniff` and bodies. A declared known type is never changed
  (nothing is upgraded to HTML or text), sniffing happens only for a missing or unknown type and never under
  `nosniff`, bytes past 1445 do not matter, images need their signature and a matching type under `nosniff`, the
  essence is lowercase, token-only and idempotent.
- `redirects`: `fetch_with_redirects` over a `MockFetcher` scripted from the input (chains, loops, relative, odd
  scheme and huge `Location` values, a hook that denies a hop, every initiator and destination). At most
  `max_redirects + 1` requests, every requested URL passes `check_request` as `Allow`, no hop to a non-`http(s)`
  URL, chain and hook counts agree, `TooManyRedirects` after exactly the limit, `Referer` has no credentials or
  fragment and never downgrades.
- `url_policy`: URL parsing, `check_request` for every destination (fonts included), origins, sites and
  `referrer_for`. `file:` never from a web or opaque document, page-initiated `data:` navigation blocked, mixed
  content never allowed (image upgrade only changes the scheme), bad ports and unsupported schemes never allowed,
  origin round trips.
- `http_headers`: header lookup, `has_nosniff`, `Content-Length` pre-check and bounded body read
  (`FetchResponse::read_limited`) with arbitrary headers. The HTTP client's own header code (`Content-Encoding`
  parsing, request header filtering) needs sockets and is covered by `crates/lode-net/tests/http.rs` instead; it is
  not fuzzed.

- `csp`: the Content Security Policy parsers and matcher with arbitrary header and meta values, documents,
  targets and nonces. Invariants: no panic, the policy count cap, an empty policy allows everything,
  `'none'` as the first directive never allows (URL or inline), however the rest looks.

CI's `fuzz-libfuzzer` job runs every target in `fuzz/Cargo.toml`, `csp` included.

Recorded runs (release build, `target/release/lode-fuzz <target> --iterations N --seed S`, 2026-12-06, after the fixes
below; every run 0 failures):

| Target | Iterations | Seed | Result |
|---|---|---|---|
| `sniff` | 20 000 | 1 | 0 failures |
| `sniff` | 200 000 | 2612 | 0 failures |
| `redirects` | 20 000 | 1 | 0 failures |
| `redirects` | 200 000 | 2612 | 0 failures |
| `url_policy` | 20 000 | 1 | 0 failures |
| `url_policy` | 200 000 | 2612 | 0 failures |
| `http_headers` | 20 000 | 1 | 0 failures |
| `http_headers` | 200 000 | 2612 | 0 failures |
| `all` (12 targets) | 20 000 each | 7 | 0 failures |

Findings of the first runs: `sniff` (seed 1, iteration 53) found that `mime_essence` trimmed Unicode whitespace, so a
`Content-Type` of `\u{a0}text/html` was taken as HTML where browsers sniff it; fixed in `lode_net::sniff`, tests
`only_http_whitespace_is_trimmed_around_the_type` and `sniff_target_hostile_declared_types`. The `url_policy` and
`redirects` runs found no engine bug (the failures were three wrong expectations in the checks: `blob:` URLs take the
origin of their inner URL, and an `http` to `https` upgrade maps the default ports 80 and 443 to each other).

### M4 conformance checks

The [reproduction guide](../tests/conformance/README.md) covers the pinned Test262
checkout, local WebDriver service, upstream wptrunner product and both CI jobs. Each job
publishes the raw results even on a regression. The WPT job measures scripted pages and
reference pairs separately from the vendored CSS tests below. Counts from the two
runners can overlap and should never be added together.

### WPT CSS reftests

`crates/lodestone/tests/wpt_css.rs` renders a vendored, script-free subset of the web-platform-tests
CSS reftests (`tests/wpt/`; its README says where the files come from and how to refresh them with
`tests/wpt/vendor.py`). It is a measuring tool: no engine behaviour changed for it, and no
compliance is claimed.

- Source: web-platform-tests commit `5897dd7e32164f2e6af4527caddafad334c164f1` (BSD-3-Clause,
  `tests/wpt/LICENSE.md`; `fonts/Ahem.ttf` is public domain / CC0). 1000 tests, 1721 files, about 2 MB.
- Subset rules: HTML/XHTML tests with exactly one `<link rel=match>`, no `rel=mismatch`, a
  reference that is not itself a test (no chains), no `<script>`, `testharness`, `reftest-wait`,
  `<iframe>`, `<object>`, `<embed>`, `<video>`, `<audio>`, `<canvas>`, no `.sub.` or server-side
  files, test and reference at most 8 KB, every loaded file present and at most 256 KB. Taken
  round-robin (pseudo-randomly by path hash) from `css/CSS2/*` (18 topic directories) and 12
  modules (flexbox, grid, backgrounds, text, values, selectors, cascade, display, sizing, position,
  transforms, color). The only edit to the files: root-relative URLs (`/fonts/Ahem.ttf`) became
  relative paths so everything loads from `file:` URLs inside the tree.
- Method: test and reference are loaded with `load_url` from `file:` URLs, rendered at 800x600,
  scale 1, and compared pixel by pixel; exact unless the test has `<meta name=fuzzy>`
  (`maxDifference` and `totalPixels` upper bounds are honoured, lower bounds are not). Four worker
  threads, one engine each; a panic in the engine fails that test only.
- Gate: `tests/wpt/expected-pass.txt` lists the passing tests. The test fails if a listed test
  fails, or if fewer than `BASELINE` (864) pass; newly passing tests are printed. After a fix run
  `LODE_WPT_UPDATE=1 cargo test -p lodestone --test integration wpt_css:: -- --nocapture` and raise `BASELINE`
  (never lower it). `LODE_WPT_VERBOSE=1` lists every failure with its pixel difference.
- Run time: about 40 to 50 s in the debug profile on a loaded 4-core machine (slow tests are listed).
- On 2026-12-15, 864 of 1000 pass. History: 336 when the harness landed; 420 after XHTML
  parsing and the table fixes (wave 35); 625 after wave 36, mostly from rounding font ascent,
  descent and line gap to whole px (boxes under `line-height: normal` text no longer sit at
  fractional positions, whose anti-aliased edges differed between test and reference). 636 after
  wave 37 (float paint order, canvas and column-group backgrounds, solid rectangles snapped to
  device pixels). 660 after wave 38 (`ex`/`ch` from web fonts, abspos static
  position, fixed-layout cell clamp, `background-attachment`). 705 after wave 39 (inline `position: relative`,
  empty inline boxes, `revert`/`revert-layer`, `all`, `color()`, gamut mapping)
  759 after wave 40 (grid shorthands and abspos in grid areas, `display: contents` and multi-keyword
  `display`, `aspect-ratio` transfer, static positions among inline content and in flex and grid
  containers, inline containing blocks, positioned root, same-colour borders filled as one ring) 780 after wave 41 (float placement against tall atomics,
  zero-height floats, BFC boxes beside floats and CSS 2.1 float rule 5; relative colour syntax and
  `calc()` with cancelling percentages, in media queries and in positions; `background-clip: text`,
  `local` backgrounds of scroll containers, scaled repeating image tiles). 799 after wave 42
  (`justify-content` with negative free space, flex percentage sizing, floating flex and grid
  containers; hanging spaces, `text-transform` parts, glue around atomic inlines). 804 after
  wave 43 (box edges and border widths snapped to whole device pixels: abutting boxes and a
  border over its own background no longer blend at a fractional position). 810 after wave 44
  (`aspect-ratio` on flex and grid items, `flex-basis: content` from a definite cross size, and a
  grid item's content-based minimum keeping its definite `width`). 846 with `:lang()` (the
  `css/selectors/selectors-4/lang-*` tests: the element's content language from the nearest
  `lang` attribute, matched with RFC 4647 extended filtering). SVG backgrounds and list markers
  raised the baseline from 857 to 864.

  | Directory | Pass / total |
  |---|---|
  | css/CSS2/abspos | 15 / 15 |
  | css/CSS2/backgrounds | 37 / 37 |
  | css/CSS2/borders | 37 / 37 |
  | css/CSS2/box | 10 / 16 |
  | css/CSS2/box-display | 34 / 37 |
  | css/CSS2/colors | 19 / 19 |
  | css/CSS2/floats | 33 / 37 |
  | css/CSS2/floats-clear | 34 / 37 |
  | css/CSS2/generated-content | 34 / 37 |
  | css/CSS2/linebox | 35 / 37 |
  | css/CSS2/lists | 33 / 37 |
  | css/CSS2/margin-padding-clear | 37 / 37 |
  | css/CSS2/normal-flow | 34 / 37 |
  | css/CSS2/positioning | 34 / 37 |
  | css/CSS2/stacking-context | 3 / 3 |
  | css/CSS2/tables | 37 / 37 |
  | css/CSS2/text | 32 / 37 |
  | css/CSS2/values | 18 / 24 |
  | css/css-backgrounds | 25 / 37 |
  | css/css-cascade | 31 / 35 |
  | css/css-color | 35 / 37 |
  | css/css-display | 33 / 37 |
  | css/css-flexbox | 33 / 37 |
  | css/css-grid | 36 / 37 |
  | css/css-position | 22 / 37 |
  | css/css-sizing | 27 / 37 |
  | css/css-text | 28 / 37 |
  | css/css-transforms | 26 / 37 |
  | css/css-values | 21 / 37 |
  | css/selectors | 31 / 37 |

### Performance

`lode-shell --bench [N] [--bench-iterations n]` generates a deterministic page of exactly N elements
(default 10 000, at most 1 000 000; a mix of nested `div`s, paragraphs with text, lists, inline
`span`/`b`, and a `<style>` block with class, descendant and child selectors) and times each stage
of `Engine::time_pipeline` with `std::time::Instant`. It runs the stages `n` times (default 5, at
most 1000) and prints min and median per stage. `paint` is display-list construction plus the
culling index; `raster` is one viewport (800x600 by default, `--width`/`--height`) at scroll 0.
Run it with a release build: `cargo build --release -p lode-shell && target/release/lode-shell --bench`.
No test asserts on timings; the CLI tests only check the shape of the table.

Measured 2026-12-05 on a 4-core (`nproc` 4) `x86_64` Intel Xeon @ 2.10GHz container, release build,
default options (10 000 elements, 5 iterations). The numbers are indicative only: a shared
container, a single run of the command, no warm-up control, and they vary by several percent to
tens of percent between runs (second run of the same command included below).

```
elements:      10000
html bytes:    254790
dom nodes:     19166
display items: 15827
viewport:      800x600
iterations:    5

stage        min (ms)  median (ms)
parse            5.30         8.79
style           15.68        20.01
layout         110.01       127.69
paint            5.66         6.09
raster           3.63         4.16
total          147.99       168.06
```

Second run: total min 152.05 ms, median 167.16 ms (layout 114.98 / 122.77, style 19.53 / 21.30).
Layout dominates (about three quarters of the total); raster is cheap because only the viewport
is drawn.

### A build with a profile

`python3 tools/pgo.py` (after `rustup component add llvm-tools`) builds `lode-shell` twice: the first
binary counts what it executes while it loads the 100 saved pages of `tests/sites` and
`tools/pgo/app.html`, the second is compiled with these counts. The result is
`target/pgo/lode-shell`. The source and what the program does are the same as in an ordinary
release build. A profile fits only the compiler and the source it was made with, so none is stored.

Measured 2026-12-23 on the same kind of container, one run each, against an ordinary release build:

| | ordinary | with a profile |
|---|---:|---:|
| Speedometer 3.1, geometric mean of 31 suites | 206 ms | 187 ms |
| 50 recorded live sites, processor time | 67.3 s | 64.4 s |
| 50 recorded live sites, main thread | 55.2 s | 52.2 s |
| 50 recorded live sites, load | 82.3 s | 79.9 s |

The time to the first content did not change (38.1 and 38.3 s). A profile made from the measured
sites themselves gave twice as much on them, which says more about the measurement than the build.

### Script context startup

`cargo test --release -p lodestone --test integration script_startup:: -- --ignored --nocapture` loads a page with
one `<script>console.log(1)</script>` and a page with 16 `srcdoc` frames holding the same script (17
script contexts), `LODE_MEASURE_RUNS` times each (default 5) after one warm-up load, and prints the
median and minimum wall time of each. The loads are the functions `measured_startup_single` and
`measured_startup_frames`, so callgrind can select one of them
(`valgrind --tool=callgrind --collect-atstart=no --toggle-collect='*measured_startup_frames*'`, with
`LODE_MEASURE_RUNS=1`; `measured_startup_single` also runs for the warm-up, so its count covers two
loads). Baseline (2026-12-15), the effect of lazy bindings and what the cost consists of: "Context
startup with the DOM bindings" in `docs/design/JS_GATE.md`. `crates/lode-js/tests/lazy_bindings.rs`
checks that lazily installed bindings have the surface of an eager install and never call page
code while they install. No test asserts on these timings.

### Plain text block reuse

`cargo test -p lode-layout --lib block_reuse` checks the cache limit, stale entries,
geometry inputs and fallbacks. `cargo test -p lodestone --lib incremental_layout`
compares layout and paint against an uncached pass after each mutation. It also
checks a forced layout during JavaScript execution.

For a local comparison run `cargo test --release -p lodestone --lib measure_plain_block_reuse -- --ignored --nocapture`.
The test edits one of 300 paragraphs, warms both paths with two layouts and times 50
more passes. Both paths use the shaping cache. The test alternates which path runs
first and prints elapsed time and the number of reused blocks including warmup.
It measures layout only. There is no wall-clock threshold in CI.

`measure_one_edit_in_a_nested_page` (same flags) times one edit in 100 sections of 8
paragraphs three ways: a text change that keeps the height, one that changes it, and a
removal and re-insertion. It prints the blocks reused and laid out and the stage timings
(`LODE_MEASURE_PASSES` sets the number of passes, 20 by default). The measured pass is
the function `measured_relayout`, so a profiler can select it
(`valgrind --tool=callgrind --collect-atstart=no --toggle-collect='*measured_relayout*'`).
`measure_one_edit_in_a_page_with_inline_elements` is the same with an `em` and a `strong` in
every paragraph and an empty `div` in every section.
`measure_one_edit_in_a_mixed_inline_page` (same flags) makes the same edits in a page whose
paragraphs hold a link, emphasis, strong text and `code` with a background, as article text
does. `measure_one_edit_in_a_page_with_anonymous_blocks` (same flags) puts each section's
paragraphs in a `div` with text and an inline element between them (anonymous blocks), and
gives two of every three paragraphs a `::before` or `::after` of a string from a style rule.

### Resize timings

`lode-shell --timings [BYTES] [--resize-width px] [--timings-iterations n] [--width px]` (or
`--timings FILE.html`) times a full style + layout + display list pass and then a resize to
another width, by stage, as `View::load_html` and `View::resize` run them (a resize recomputes
styles, lays out again and rebuilds the display list). Without a file it generates a deterministic
text-heavy page of about BYTES (default 540 000): headings, paragraphs with `em`, `strong`, `a` and
`code`, lists, quotes and a table every 40 blocks, from a 69-word vocabulary (the generator is in
`shell/src/timings.rs`; the original 540 KB and 5.4 MB pages are not in the repository). The
stages are leaf timers inside layout (`lode_layout::LayoutTimings`): box generation, white-space
processing, shaping, line break opportunities; "block/inline/flex/grid" is the rest of layout
(line filling, boxes, tables, intrinsic sizing). The minimum over the runs is printed per stage.

Command: `cargo build --release -p lode-shell && target/release/lode-shell --timings 540000` and
`--timings 5400000`. Measured 2026-12-06, 4-core Intel Xeon @ 2.30GHz container (shared, so
variation of 10 to 30 percent between runs; before and after were run back to back), release
build, 800 px to 640 px, 3 iterations, minimum per stage, ms:

| Stage | 540 KB full | 540 KB resize, before | 540 KB resize, after | 5.4 MB full | 5.4 MB resize, before | 5.4 MB resize, after |
|---|---|---|---|---|---|---|
| cascade | 44 | 36 | 34 | 393 | 337 | 348 |
| box generation | 15 | 11 | 12 | 138 | 122 | 122 |
| white-space | 8 | 8 | 7 | 75 | 72 | 77 |
| shaping | 367 | 380 | 8 | 3670 | 3590 | 2150 |
| line break opportunities | 7 | 6 | 6 | 69 | 65 | 67 |
| block/inline/flex/grid | 62 | 60 | 98 | 649 | 601 | 1199 |
| layout total | 461 | 466 | 131 | 4601 | 4489 | 3615 |
| display list + index | 11 | 13 | 10 | 122 | 134 | 132 |
| style + layout + display list | 516 | 514 | 175 | 5115 | 4959 | 4095 |

"Full" is the first pass of the binary before the layout cache (the first pass with the cache is
slower by the cost of filling it: 540 KB layout 461 to 520 ms). Findings: shaping is 80 percent of
a resize (366 of 466 ms, 3590 of 4489 ms); the cascade is 7 to 8 percent, everything else small.
The 6.9 s and 0.5 s figures of the design review are reproduced (5.0 s and 0.51 s on this
machine for pages of about these sizes, so the generated pages are a fair stand-in, though not the
same). With the `LayoutCache` (design step 3) the 540 KB resize drops from 514 to 175 ms (2.9
times) and shaping from 380 to 8 ms. The 5.4 MB page is only partly helped: its shaped text needs
about 160 MiB and the cache is capped at 64 MiB (`lode_layout::MAX_CACHE_BYTES`), so about 40
percent of the document is cached (the start), shaping falls from 3590 to 2150 ms and the resize
from 4959 to 4095 ms. A hit costs about 0.2 microseconds (hash, text compare, glyph copy), which
is the rise of "block/inline/flex/grid". What remains on a resize of the 540 KB page: cascade 34,
layout 98 (line filling, boxes), display list 10 ms.

**Shaping plans (2026-12-13).** `lode-text` built a harfrust shaping plan for every shaped run,
which compiles the font's feature lookups and cost more than shaping a short run. Each face now
keeps its plans (at most 32, least recently used dropped first, reused only where harfrust's
`ShapePlanKey` matches, so the glyphs are unchanged: the 21 demo pages and the hello fixture render
byte-identically). Web fonts keep none, because a hostile font can make each plan megabytes large;
the timings below use bundled fonts. Same command and
machine type, back to back, ms:

| Stage | 540 KB full, before | 540 KB full, after | 540 KB resize, before | 540 KB resize, after | 5.4 MB full, before | 5.4 MB full, after | 5.4 MB resize, before | 5.4 MB resize, after |
|---|---|---|---|---|---|---|---|---|
| shaping | 510 | 92 | 15 | 3 | 4231 | 772 | 2478 | 461 |
| layout total | 778 | 323 | 235 | 189 | 6446 | 2728 | 4280 | 2142 |
| style + layout + display list | 877 | 409 | 324 | 275 | 7346 | 3588 | 5182 | 3022 |

**Shared styles (2026-12-13).** A `ComputedStyle` is about 5 KB. The styled document, the box
tree and the layout tree each held their own copy per box, and a reused block compared two of
them field by field. They now share one `lode_css::SharedStyle` (reference counted; a write
through it copies first when it is shared). A restyle that computes an equal style keeps the
stored one, so a reused block finds its style by pointer. Text items still get their inherited
style built per pass (keeping it would cost about 5 KB more per element with text), but it is
derived from the element's shared style (`SharedStyle::derived`), and two styles derived the same
way from one allocation compare equal without a field comparison. The 21 demo pages and the hello fixture render byte-identically. Same
command and machine type, back to back, ms:

| Stage | 540 KB full, before | 540 KB full, after | 540 KB resize, before | 540 KB resize, after | 5.4 MB full, before | 5.4 MB full, after | 5.4 MB resize, before | 5.4 MB resize, after |
|---|---|---|---|---|---|---|---|---|
| cascade | 69 | 38 | 70 | 39 | 706 | 386 | 719 | 443 |
| box generation | 19 | 14 | 18 | 14 | 183 | 130 | 182 | 129 |
| style + layout + display list | 348 | 328 | 245 | 203 | 3480 | 3048 | 2991 | 2797 |

`measure_one_edit_in_a_nested_page`, totals over 20 passes, before and after sharing (the
blocks reused and laid out are the same, 18879 and 2060), ms:

| Edit | box generation + layout, before | after | display list, before | after |
|---|---|---|---|---|
| same height | 227 | 94 | 30 | 18 |
| new height | 236 | 88 | 29 | 19 |
| insert/remove | 192 | 109 | 25 | 20 |

Instructions (callgrind, `LODE_MEASURE_PASSES=4`, the measured passes of the three edits):
260.5 million with shared styles, 238.3 million with derived text styles. The field-by-field
style comparison (2.8 percent of the instructions) is gone; building the text styles is about
12 percent of what remains.

**Shared fragment text (2026-12-13).** A reused block was copied out of the cache with every
fragment's text and glyph list, and the display list copied the glyphs again. `TextFragment`'s
`text` and `glyphs` and the glyphs of `DisplayItem::Text` and `TextShadow` are now reference
counted (`Arc<str>`, `Arc<[ShapedGlyph]>`), so these copies share them. Same measurement: 238.3
to 188.9 million instructions. The full and resize timings of the 540 KB page are unchanged
within noise, except the display list (about 10 to 7.5 ms); the demo pages render
byte-identically.

**Shared lines of reused blocks (2026-12-13).** A block cache hit copied the stored line boxes
and fragments, moved them to the block's place and then to parent-relative coordinates, and the
next pass dropped them. `LayoutBox::lines` is now `lode_layout::Lines`, a list of its own or one
shared (reference counted) with the cache; a write copies a shared list first. A block placed at
the same `y` as on the last pass gets the stored placed lines and their stored parent-relative
conversion, so it copies nothing; the stored copies are the same arithmetic done once, so the
tree is bit for bit the one a fresh layout gives (the 21 demo pages render byte-identically). A
block that moves still copies its lines once. The cache charges its entries for three copies of
the lines. Same measurement: 187.9 to 170.6 million instructions (`LayoutBox` clone 19.8 to 1.8
million, line list clone 18.1 to 6.6 million).

**Shrink-to-fit measuring through the shaping cache (2026-12-14).** Min- and max-content
measuring (`Measure::text_widths`, used for table cells, inline blocks and floats) shaped every
slice again outside the `LayoutCache`: 4 992 uncached shapings cost 26.4M instructions on the
`--timings` page. It now looks the slice up by the same key as line layout (left to right) and
reads only the stored width, which is the width of the same shaping; a miss shapes and stores.
Under callgrind (`lode-shell --timings 540000 --timings-iterations 1`): total 1 129.7M to
1 105.2M instructions (minus 2.2 percent); layout 769.5M to 745.1M.

**Line assembly buffers and display index sort (2026-12-14).** Profile of the 540 KB page
(`lode-shell --timings 540000 --timings-iterations 1`, 1 071.7M instructions): line layout
(`layout_paragraph`, 571M inclusive) is dominated by `shape_segment` (266.5M) and `finish_line`
(180.8M, with about 120 000 allocations for 15 055 lines); the cascade is 177.9M and HTML parsing
85.9M. Two changes. `InlineContext::finish_line` keeps its run list, the joined glyphs of
multi-piece runs and `align_line`'s three frame and run buffers between the lines of a paragraph
instead of allocating them per line; a multi-piece run copies its glyphs into its shared slice
directly. `each_line_is_aligned_from_its_own_runs_and_open_elements` lays out four lines (a
raised element, lines starting inside one and two of them, a plain line) and fails when any of
the frame, open-element or run placement buffers is not emptied for the next line; not emptying
the joined glyphs fails two justification and wrapping tests. `DisplayIndex::build` sorted `(top, bottom, item)` tuples with a comparator
(`total_cmp`, then the item index); it now sorts one `u64` per entry, the top's bits mapped so
that unsigned order is `total_cmp` order, then the entry's position (entries are pushed in item
order, so the position orders like the index), and gathers the tuples in that order. The order
is total, so the result is the same. `index_order_matches_the_pair_comparator` compares it with
the old comparator on random lists with signed zeros, infinities, subnormals, extremes and
repeated tops; mapping negative or positive tops without the bit flip, or breaking ties in the
other direction, makes it fail. Totals: 1 071.7M to 1 053.0M (minus 1.74 percent);
`finish_line` 180.8M to 171.0M, `DisplayIndex::build` 28.7M to 17.8M, `_int_malloc` plus
`_int_free` 59.6M to 54.2M. `--timings` of the demo pages: typography 20.14M to 20.14M (minus
0.02 percent), tables 17.15M to 17.13M (minus 0.13 percent); their lines are short and their
display lists small. The counts (nodes, display items, cache entries) are unchanged; the 21
demo pages and the hello fixture render byte-identically (`--png` and `--full-page --png`);
`lode-fuzz relayout --iterations 3000` passes for seeds 1, 2 and 3. Not kept: a single-entry
memo of the SipHash state after the shaping key's fields (so each word hashes only its text)
saved about 3.7M (0.35 percent), too little for the extra state. Remaining larger costs: the
cascade computes each element's declarations again even when an earlier sibling matched the same
rules (sharing matched results could save an estimated 8 to 9 percent, not tried here); hashing
the shaping key per word (45M); and in `--png` runs of the demo pages about three quarters of
the instructions are PNG encoding in the shell, and about a fifth of the total is zero-filling
the encoder's 32 KB spare output space on every row write.

**Style sharing (2026-12-14).** The cascade of an element (`cascade_declarations`, then
`compute_element_into`) is a pure function of its matched rules (after `@container`
filtering), its presentational hints, its `style` attribute, its parent's computed style, extra
inherited data and custom properties, the root font size and the container query units; the
sheets, layer order, registrations, viewport, fonts and hash key are fixed for a pass. Rule
matching still runs for every element, so everything a selector reads (classes, attributes,
`:hover`, `:checked`, `:nth-child()`, `:has()`, `:lang()`, `@scope`, `@media`,
`@container`) ends up in the matched list. `Pass` keeps the last 256 results
(`cascade::SHARE_CACHE_SIZE`; 16 until 2026-12-23, when a list of rows in five styles was found
to share nothing); an element whose inputs equal an entry's exactly (the matched
list as `(sheet, rule, specificity, scope proximity)`, the hint and `style` text byte for byte,
`rem` and the `cq` units by bits) takes a copy of its style, extra data and custom property
map instead of computing them. Parents are compared by the id of their result: a fresh result
gets a new id, a shared one the id of its source, so siblings and cousins whose parents were
shared match and no float comparison is involved. Each element still gets a style allocation
of its own, so nothing in layout that keys by style pointer sees a change. Not shared: the
root, `dir=auto` and `<bdi>` elements (their direction comes from their text after the
cascade; their children get a fresh parent id), documents with `::first-line` rules (a
first-line style reads the element's cascaded values) and, in an incremental restyle, an
element whose earlier style allocation is kept (it gets a fresh id and is not offered). A
shared result charges the custom property document budget what its source charged, and only
when the budget can pay it all, so the budget runs out at the same element; pseudo-elements
are still matched and computed per element. Under callgrind (`lode-shell --timings 540000
--timings-iterations 1`, release): total 1 059.9M to 974.3M instructions (minus 8.1 percent);
`cascade::run` 178.5M to 93.3M, `cascade_declarations` 51.8M to 2.2M and `compute_element_into`
44.3M to 1.7M inclusive (their Ir suggest that about 96 percent of the elements share; the
hits were not counted on this page), plus 17.7M for copying the
shared styles (`ComputedStyle::clone`); `matching_rules` is unchanged (26.8M). Tests
(`share_tests.rs`, 13): every test styles its document with and without sharing and compares
every element's style, pseudo-element, placeholder, first-letter, first-line and selection
styles and custom properties (`Debug`, which tells `-0.0` from `0.0`); negative tests for classes,
attribute selectors, structural and state pseudo-classes, the `style` attribute, hints (`img`
`width`, `cellpadding`), parent results, custom properties, `dir=auto`, `::first-line`,
pseudo-elements, `cq` units and the custom property budget running out midway; 12 generated
documents of 400 random elements plus 40 stamped near-duplicate subtrees each, with `@property`,
`@scope`, `@layer`, `!important`, `revert`, logical properties and `em`/`rem` (over 800
shared results). `lode-fuzz/tests/style_sharing.rs` compares the 21 demo pages and the hello
fixture the same way (it fails too without the matched list check). Mutations (each guard removed in turn, `cargo test -p lode-css --lib
share_tests`): the parent id, matched list, hints, `style` text, `cq` units, budget check,
budget replay, `::first-line` and `dir=auto` checks each make a test fail. No test fails
without these, kept as guards: the `rem` key and the root check (only the root changes `rem`,
and the root has no parent result), the refused-charge check (given the budget check a source
with a refused charge gives the same result again; kept so a change to the budget cannot make
it differ), and the three restyle-only rules (a parent not visited in the pass, and the kept
earlier allocation's fresh id and not being offered; they matter only when the kept style
equals the new one but not bit for bit). The 21 demo pages and the hello fixture render
byte-identically (44 PNGs, `--png` and `--full-page --png`); `lode-fuzz relayout --iterations
3000` passes for seeds 1, 2 and 3, and `lode-fuzz restyle --iterations 3000 --seed 1` passes.
At the time of this measurement, `:empty`, `:dir()` and `:visited` were unimplemented. Not tried:
sharing the style allocation itself instead of copying it (would save most of the 17.7M, but
layout's caches compare styles by pointer).

**Shared cached glyphs (2026-12-14).** A cache hit built a new glyph vector from the cache's
compact arena for every word (171 906 hits for 333 entries on that page), and line layout copied
it again into a fragment's shared slice. Each entry now keeps its glyphs as one shared slice: a
hit hands it out, a fragment of one piece keeps it, and a piece whose glyphs change
(justification) copies it first. The size estimate is 24 bytes per glyph and 96 per entry under
the same 64 MiB cap. Same command: total 1 105.2M to 1 071.8M (minus 3.0 percent);
`get_hashed` 58.6M to 24.6M, `shape_segment` 298.0M to 266.6M, allocation 61.4M to 50.6M.
Together with the entry above: 1 129.7M to 1 071.8M (minus 5.1 percent). The 21 demo pages and
the hello fixture render byte-identically (`--png` and `--full-page --png`); `lode-fuzz relayout
--iterations 3000` passes for seeds 1, 2 and 3. Not kept: a stable sort for `DisplayIndex::build`
(meant to merge the ascending runs of a list in paint order) added 4M instructions, as the runs are
too short and the sort falls back to its quicksort. Run-to-run noise of the total (random hash
keys) is about 0.25M.

**Line-break opportunities of simple ASCII text (2026-12-14).** `lode_text::break_opportunities`
answers text made only of ASCII letters, digits, spaces and `, . : ; ' " )` without the UAX #14
state machine: among those classes the only break is after spaces, before a letter, digit or
quote, so one scan with a 128-entry class table finds them. A test compares it with
`unicode_linebreak` for every string of those characters up to three long, every string of one
character per class up to seven long, and 20 000 random longer ones; any other text goes to the
library. Same callgrind command, after the text-keyed cache: total 1 180M to 1 128M instructions
(minus 4.5 percent; `break_opportunities` 68.9M to 16.7M). The demo pages and the hello
fixture render byte-identically.

**Shaping cache keyed by text (2026-12-14).** The `LayoutCache` was keyed by node and offset, so
the first layout shaped every word of the page again (85 953 entries, all misses, for the 540 KB
page). Each slice is shaped on its own, so its shaping depends only on the text, font, size,
spacing, features and direction: the key is now those with the text itself, hashed with the same
randomly keyed SipHash and verified by text on every hit. Under callgrind (`lode-shell --timings
540000 --timings-iterations 1`): total 1 680M to 1 180M instructions (minus 29.8 percent); the cache
holds 333 entries instead of 85 953. The 21 demo pages and the hello fixture render
byte-identically (`--png` and `--full-page --png`).

**Shaping cache key hash (2026-12-13).** Measured on the code before the shared styles. Under callgrind (`lode-shell --timings 540000
--timings-iterations 1`, one full pass and one resize), hashing the `LayoutCache` key cost
375M of 4 360M instructions (8.6 percent, about 530 per hash): the derived `Hash` made one
SipHash `write` per field, paid on every lookup, insert and table growth, about half the cost of
shaping itself (`FontContext::shape_with`, 729M). The key is now packed into 32 bytes and hashed
in one `write` (same randomly keyed hasher), and `LayoutCache::put` converts glyphs straight into
its arena instead of a temporary vector. Instructions: total 4 360M to 4 082M (minus 6.4
percent), `shape_segment` 1 638M to 1 362M, key hashing 375M to 149M, `put` 330M to 153M, `get`
230M to 128M. The 21 demo pages and the hello fixture render byte-identically. Wall-clock times
on the shared container (load average about 36 on 4 cores) were too noisy to show it reliably.

**Container reuse one level deep: no-go (2026-12-13).** The proposal was to reuse a block whose
children are all reused text blocks as a whole. Before building it, its potential was measured with
the `measure_one_edit_in_a_nested_page` callgrind command above, using `--separate-recs=6` so that
the nesting levels of `layout_block_adjoining` are separate (`'3` is the sections, `'4` the
paragraphs). Total: 190.6M instructions. The section frames cost 49.9M inclusive. 36.8M of that is
their children, nearly all of them cache hits: the `LayoutBox` clone (19.8M), `translate` (5.9M)
and `own_frame` (2.0M). A container hit would still pay for these, because the layout tree owns
its children. Only the frames above the hits would go: 13.1M, or 6.9 percent. That is the
`flow_blocks_range` loop (3.6M), moving the results into the parent (2.8M of memcpy), growing the
`children` vector (2.6M), `begin_block` and `end_block` (2.6M), and freeing the boxed results
(1.0M). Adding the per-hit result boxing gives at most about 8 percent, before any cost of
validating the children. This page is the best case, since every section holds only text blocks.
The rest of the cost is box generation (36.7 percent, of which text-style derivation is 17.7), the
display list (21 percent), and cloning and then dropping the reused boxes (about 16 percent).

**Kept text block boxes (2026-12-14).** With the block cache, the box tree is no longer dropped
after layout: its plain text blocks (a block box holding only the text items of its element's own
text children) are kept by element (`lode_layout::box_reuse`, at most 8192), and the next box
generation takes such a box instead of generating it again where that would give an equal box:
the same style allocation, the same text children in order, no element children, no generated
content, `::first-letter` or `::first-line`, not a replaced element or form control (only its
tree-order key is set anew). A box something wrote to after its generation (a parent's
`::first-letter` or `::first-line`, a run-in, a marker, inline effects, overflow propagation) is
not kept. Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes): 88.4 to 78.3
million instructions (minus 11.4 percent); `build_root` 25.8 to 17.1 million, of which checking
the kept boxes is 4.6 million (10 796 of the 10 800 text blocks of those passes reused);
`layout_images` 68.3 to 58.2 million. The display list (18.2 million) and the drop of the layout
tree are unchanged. `kept_text_block_boxes_follow_edits_around_them` edits around kept boxes
(pseudo-elements, own and parent `::first-letter`, counters, a run-in, a list item, an own style
change, element and text children, moves) and checks each pass against a layout from scratch;
removing any one of the style, pseudo-element, `::first-letter` or text-children checks makes it
fail. A sheet with `::first-line` rules restyles the whole document on every edit, so the styles
are new and nothing is reused there. The 21 demo pages and the hello fixture render
byte-identically; `lode-fuzz relayout --iterations 3000` passes for seeds 1, 2 and 3.

**Unchanged containers (2026-12-14).** The block cache now also keeps block containers whose whole
subtree is plain containers and plain text blocks (`block_cache::container`, at most 2048 of at
most 256 boxes). Such a container laid out again with the same containing block, incoming
margin, adjoining edges and vertical position (bits), with no float in its formatting context and,
box for box, the same nodes, styles, texts, text styles and Greek upper-casing, gets a copy of the
stored result; its text blocks' entries are kept, with their stored parent-relative lines. The
entry holds the results at the last two positions, so a container that an edit above it moves
back and forth is reused at both. The vertical position is part of the key because containers are
laid out in document coordinates: moving a stored subtree would round differently from laying it
out at the new place, and laying containers out in their own frame (as text blocks are) would
change every full layout. Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured
passes): 78.7 to 67.4 million instructions (minus 14.3 percent); `layout_images` 58.6 to 44.2
million, of which the block layout itself 28.5 to 14.3 million; box generation (17.1 million)
and the conversion to parent-relative coordinates (6.5 to 6.3 million) are about unchanged, and
the display list rose from 18.2 to 19.4 million. Blocks laid out over the 4 measured passes of each case: 16 (same height), 16
(new height), 14 (insert/remove; before the two positions per entry and the copied tree-order
keys, 212 and 210). This is more than the 2026-12-13 estimate for one level of reuse because
the sections below the edit are now reused as a whole at their previous positions instead of
copying and moving each of their text blocks. `cargo test -p lode-layout --lib block_reuse`
checks reuse and misses (edits inside, moves, tree-order shifts, collapsing margins through the
edges, floats before and inside, clearance, percentages, direction, positioned descendants, other
elements, text styles and languages) against an uncached layout;
`containers_are_reused_around_floats_margins_and_positioned_boxes` and the nested random edits in
`lodestone/src/incremental_layout.rs` compare with a full layout and paint and require container
hits. Mutations (each check removed in turn, `cargo test -p lode-layout --lib block_reuse` only,
not the `lodestone` harness): removing the check of the placement, the position, the node, the
style, the number of children, the text, the text style, the Greek upper-casing or the copy of
the tree-order key makes a test fail. Removing the out-of-flow checks (none in the subtree,
none pending in the result) together makes a test fail; each alone is backed up by the other.
No test fails without these: the three float checks (the text block check inside the subtree
also fails with a float in the formatting context, at the lookup and after a pass that
registered one), the text node and the number of text blocks (backed up by the node, text and
child checks), `::first-line`, markers and replaced content (a box with them is not a plain text
block or holds inline content), the inline-relative offset (applied by the parent after the
hit; a box inside such an inline is next to anonymous blocks, so its parent is not plain), and
the exclusions that only keep the argument short (display type, scroll containers, multicol,
spanners, line clamp, size keywords, and the equal work and margins of a result kept at a
second position). The 21 demo pages and the hello fixture render byte-identically (`--png` and
`--full-page --png`); `lode-fuzz relayout --iterations 3000` passes for seeds 1, 2 and 3.

**Kept container boxes (2026-12-14).** `lode_layout::box_reuse` now also keeps a plain container
(a `block` or `flow-root` box whose child boxes are all plain text blocks or plain containers,
one per element child, with only collapsible white space between them) with its whole subtree,
and box generation takes it after one iterative walk over the subtree checks every element: the
same style allocation, the same element and text children in order (the text between blocks
still collapsible white space, since text changes keep the node), no generated content,
`::first-letter` or `::first-line`, no replaced element or form control, below the root no
counter properties and no `li`, `ol`, `ul` or `menu` (implicit `list-item` changes), and a
nesting depth under `MAX_DEPTH`. A container that fails puts its other child boxes back, so the
leaves around an edit are still reused. The store counts every box against its 8192 cap; one box
generation checks at most 32 768 boxes. Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12
measured passes), base commit e01d360 (78.98 million there, #199 merged after the last entry):
78.98 to 70.96 million instructions (minus 10.2 percent); `build_root` 17.15 to 10.31
million, of which the walk (`Builder::reused`) is 6.94 million. A text edit now reuses the
whole `<body>` subtree (its boxes do not hold text), so box generation is the walk and the
tree-order keys. `kept_container_boxes_follow_edits_inside_and_around_them` makes 170 edits inside
and around kept subtrees (pseudo-elements, `::first-letter`, `::first-line`, a counter and list
numbers read after the subtree, quotes, run-ins, `display` and `position` changes, white space
between blocks turned into text and back, empty blocks swapped, moves) and checks each pass, and
the pass after an unrelated edit, against a layout from scratch;
`kept_containers_follow_new_white_space_and_closed_details` inserts white space between the blocks
of a `white-space: pre` container and closes and opens a `details` inside a kept subtree, and
`a_kept_container_moved_too_deep_is_cut_off` moves a kept section to depths around `MAX_DEPTH`.
Removing any one of the depth, style, counter, list-element, `details`, `::before`, `::after`,
`::first-letter`, text-children, white-space text, white-space style, missing-child or
extra-child checks makes one of them fail, and so does keeping a container whose child is not
kept whole. Removing the `::first-line` checks, the node-id check, or the keep-time checks for
out-of-flow children and the `first_line` field does not: a sheet with `::first-line` rules
restyles everything on every edit, the cascade computes every element's style into an allocation
of its own (so the style check implies the node), and an out-of-flow child makes the walk's child lists differ.
They are kept as guards. A flex item's box is generated with a copied style, so it is never kept
whole and its text blocks are still kept on their own
(`the_text_blocks_of_a_flex_item_are_still_reused`). The 21 demo pages and the hello fixture
render byte-identically (`--png` and `--full-page --png`); `lode-fuzz relayout --iterations
3000` passes for seeds 1, 2 and 3.

**Text blocks laid out in place (2026-12-14).** A reused container may now also hold text
blocks that hold no inline item (an empty element) or several plain text items (the text of
inline elements without a box of their own, such as `em` or `strong`). They meet the box
conditions of a text block laid out in its own frame, but are laid out in place, as before,
so full layouts do not change; the container entry keys each of their text items (node, text,
text style, Greek upper-casing) and the number of items of each block, at most 1024 items per
entry. Items with an inline box (background, border, padding, margin, relative position,
`vertical-align`, bidi), atomic inlines, line breaks, generated text and anonymous blocks are
still refused. The walk that stores an entry is skipped after a plain count when the subtree
has more than 256 boxes (before, an ancestor of many sections checked 256 boxes on every pass
and then failed). Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes),
base commit 2c66c8e (59.6 million there for `measure_one_edit_in_a_nested_page`, not the
70.96 million of the last entry; same command, this container): the nested page 59.6 to 57.5
million instructions (minus 3.6 percent, from skipping that walk; nothing else on the page
changes); `measure_one_edit_in_a_page_with_inline_elements` 899.5 to 251.9 million (minus 72
percent): blocks laid out over the 4 measured passes of each case 4008 to 48 (4006 to 46 for
insert/remove). Of the 252 million, box generation is 112.5 million (`box_reuse` did not keep
such text blocks yet; see the next entry), the conversion to parent-relative coordinates 29.2 million and the
display list 35.4 million. `text_blocks_with_inline_elements_and_empty_blocks_are_reused_in_place`
edits a section with such blocks (an `em`'s text and style, the `em` moved to the next
paragraph with every text and style kept in order, text put into and taken out of the empty
block and moved into it, an `em` that gets a background or a font feature list, loose text next
to the blocks) and compares each pass with an uncached layout;
`in_place_text_blocks_count_their_items_against_the_cap` checks the item cap across blocks and
`in_place_text_blocks_hold_texts_up_to_the_text_cap` the length of one item's text; the
nested random edits in `lodestone/src/incremental_layout.rs` already hold paragraphs with `b`
and `i`. Mutations (`cargo test -p lode-layout --lib block_reuse`): removing the check of the
number of items per block (the moved `em` is then reused at its old place and the layout
differs), the item cap, the text length cap, the plain-text-item check of a block laid out in place (the font
feature case), or counting every text item instead of the blocks laid out in their own frame
as reused text blocks makes a test fail. Removing the check that no block count is left over
does not: a missing block is a missing box, which the box walk refuses; nor does removing the
item cap of a single block, which only saves checking the items of a block that the entry's cap
refuses anyway. Making the box count before the walk always refuse makes tests fail; it only
refuses subtrees the walk refuses. For `Open` items,
generated text and first-line items, the plain-text-item check is backed up by the key
building (an item that is not text, or whose node is not a text node, is refused) and by the
box conditions (`::first-line`). The demo pages and the hello fixture (44 PNGs, `--png` and
`--full-page --png`) render byte-identically; `lode-fuzz relayout --iterations 3000` passes
for seeds 1, 2, 3, 7 and 11.

**Kept boxes of blocks with inline elements (2026-12-14).** `lode_layout::box_reuse` now also
keeps a block whose inline content holds plain inline elements (`a`, `em`, `strong`, `code` and
the like, with or without an inline box of their own), and so the containers of such blocks
whole. Taking the box walks the block's DOM subtree against its items as box generation would
push them now: text nodes in order with styles derived from the parent's current allocation and
the current opacity of the inline elements around them, and `Open` and `Close` items exactly
around the elements that get an inline box now (same allocation and opacity). The inline
elements must be HTML `inline` elements that are not `<br>`, replaced elements, form controls or
`details`, with no counter change, no `::before` or `::after` and no first-line style. Each one
costs a check of the 32 768 per box generation, and the walk stops at `MAX_DEPTH`; at most 64
items per kept block. Builds with debug assertions generate every reused box again and compare
the two field for field, so every differential test in debug also compares box trees. Same
callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), base: the previous entry's
code: `measure_one_edit_in_a_page_with_inline_elements` 252.3 to 139.2 million instructions
(minus 44.8 percent), box generation (`build_root`) 112.5 to 34.7 million, of which the walk
(`Builder::reused`) is 24.8 million; `measure_one_edit_in_a_mixed_inline_page` (whose `code`
has an inline box, so its paragraphs are still laid out again) 1 533.3 to 1 340.5
million (minus 12.6 percent; `build_root` 201.3 to 60.4 million);
`measure_one_edit_in_a_nested_page` 57.37 to 57.75 million (plus 0.7 percent; `build_root`
10.27 to 10.46 million: the text items are now checked for their style's derivation and opacity
at take time instead of at keep time, by the general walk that replaced the text-only one).
`lode-layout/src/tests/box_reuse.rs` checks reuse counts and refusals (opacity and an inline box
on an element without text of its own, an inline box that goes away, `::before`, `::after`,
`inline-block`, `contents`, `<br>`, `<img>`, an empty element with its own font size that gets
content, inline elements moved below `MAX_DEPTH`, the check budget), and
`kept_inline_blocks_follow_edits_inside_and_around_them` makes 349 edits of inline elements and
around them (23 classes on 7 elements, among them generated content, quotes, counters read after
the block, `display`, `position`, `unicode-bidi`, `white-space`, text-transform, floats and
run-ins; `dir`, `lang`, `href`; `<br>`, `<img>`, `<input>`, `<button>`, ruby and `<wbr>`
inserted and removed; an empty span filled; text edits and moves), in a document with and one
without a `::first-line` rule, and checks the pass after each edit and the pass after an
unrelated edit against a layout from scratch. The debug check also puts the counter and quote
state back after generating the reused box again and checks that it did not change. Mutations
(each check removed in turn, `cargo test -p lode-layout --lib box_reuse`, then `cargo test -p
lodestone --lib incremental_layout`): removing the text item's node, opacity or derivation check,
the check budget charge, the depth check, the `inline` display check, `<br>`, `<img>`,
`<input>`/`<button>`, `li`, the counter properties, `::before`, `::after`, either half of the
inline-box decision (`has_inline_box`, the empty-element rule), the `Open` item's style or
opacity, the `Close` item or the check that no item is left over makes a test fail. No test fails
without these, kept as guards: the text item's `generated` and `first_line` and the `Open` item's
`first_line` and marker checks (the keep-time filter rejects such items, and the take-time walk
backs up the keep-time filter in turn), the `Open` item's node (every element's style is an
allocation of its own), the HTML namespace (no test has a non-HTML inline element; an SVG
`<use>` would generate its target's content, which the walk does not look at) and the
first-line context of an inline element (a sheet with `::first-line` rules restyles everything
on every edit). The 21 demo pages, the hello
fixture and the 5 reftest pages render byte-identically (`--png` and `--full-page --png`);
`lode-fuzz relayout --iterations 3000` passes for seeds 1, 2, 3, 7 and 11 (its documents have
`span`, `b` and `em` in paragraphs, not nested, with the classes of its sheet), and with debug
assertions (the box comparison on) 300 to 400 iterations for seeds 1, 3 and 7.

**PNG encoding without per-row zero-filling (2026-12-14).** `lode_paint::encode_png` (used by
`Frame::to_png`, so by `lode-shell --png`) went through `png` 0.18's `write_image_data`, which hands
each row to flate2 as two writes (the filter byte, then the row). flate2 zero-fills its 32 KiB
output buffer before every write, so an 800-pixel row (3 200 bytes) cost 64 KiB of `memset`.
`lode-paint/src/png_encode.rs` now filters the rows itself with the same adaptive filter (Up, Sub,
Avg, Paeth in that order, smallest sum of signed magnitudes, ties to the later filter, stop at
zero), collects them in 256 KiB batches and writes each batch once to a flate2 `ZlibEncoder` at
the same level (6, miniz_oxide); the `png` crate still writes the signature, `IHDR`, the `IDAT`
chunk and `IEND`. The deflate stream does not depend on how its input is split into writes, so
the files are byte-identical. `Frame::to_png` also no longer copies the frame's pixels first
(the new `encode_png_rgba` borrows them). Under callgrind (release build, `lode-shell <page>
--full-page --png`, 800 pixels wide), base e534461: `images.html` (800x1319) 489.6 to 402.5
million instructions (minus 17.8 percent), `tables.html` (800x1088) 420.8 to 349.5 million (minus
17.0 percent), `floats.html` (800x1068) 406.8 to 336.4 million (minus 17.3 percent);
`tables.html --png` (800x600) 198.2 to 158.8 million (minus 19.9 percent). In `images.html`,
`memset` fell from 91.5 to 9.9 million and the row filter from 25.1 to 21.5 million (the Paeth
predictor in `png`'s all-`u8` form); deflate itself (`miniz_oxide::deflate::core::compress_inner`,
220.5 million, 55 percent of the run) is unchanged and is now most of what is left, since the
level, and so the bytes, stay the same. Wall time barely moves: `memset` is cheap per
instruction, and on this shared 4-core container (load average about 18 during the runs) 40
alternated runs per page gave CPU time medians of 65.0 to 61.4 ms, 60.9 to 62.9 ms and 52.7 to
51.0 ms, within the noise. `cargo test -p lode-paint --lib png_encode` compares whole files with
the `png` crate's own path for noise, gradients, flat fills, stripes and their mix at 8 sizes from
1x1 to 800x61 and three batch sizes (one row, three rows and a bit, the default), and for 400x300
noise (about 480 KB of zlib output, two batches); keeping the first of equal costs instead of the
last, or a wrong first-pixel Paeth prediction, makes both fail. The 21 demo pages, the hello
fixture and the 5 reftest pages render byte-identically (`--png` and `--full-page --png`, 54
files).

**A cheaper take-time walk, and kept blocks with `<br>` (2026-12-14).** The walk that checks a
kept block's items when box generation takes it (`Builder::reused`, 24.8 of the 34.7 million of
box generation on the page with inline elements) cost most in calls and allocations, not in its
checks: one allocation of the list of open inline elements per block with inline elements (about
2.4 million with the free), cross-crate calls for every DOM child (`Children::next`,
`Document::data`, `Document::children`: 6.5 million) and for every element's style lookups
(`pseudo_shared`, `first_line`, `has_first_line`, `has_first_letter`: 2.5 million, on maps that
are empty on these pages), a second `children` lookup and `next` for the empty-element rule of
every inline element, and copies of the two horizontal margins in `has_inline_box`. The list is
now kept for a whole kept subtree, the empty-element rule tests the line height and font size
first and the children last (the same condition), `has_inline_box` reads the margins by
reference, and those DOM and style accessors are `#[inline]` (the panic of `Document::node` is
a cold function). No check is removed. Box generation now also reuses blocks whose inline
content holds `<br>`: an HTML `<br>` with `display: inline` and no counter properties generates
exactly one line break (no generated content, none of its children, no style; layout does not
read a line break's `clear`), so the walk checks that the next item is a line break and charges
one check. Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), base
e534461 (the code before is the previous entry's):

| Measurement | total, before | after | `build_root`, before | after | `Builder::reused`, before | after |
|---|---|---|---|---|---|---|
| `measure_one_edit_in_a_nested_page` | 57.74M | 54.89M | 10.46M | 7.77M | 7.12M | 5.43M |
| `measure_one_edit_in_a_page_with_inline_elements` | 139.29M | 127.76M | 34.66M | 23.30M | 24.85M | 16.65M |
| `measure_one_edit_in_a_mixed_inline_page` | 1 342.47M | 1 324.48M | 65.38M | 49.15M | 38.77M | 26.72M |

The nested page is now below its 57.37 million before the general walk. The measurement pages
have no `<br>`, so the numbers are the walk changes alone; a block with `<br>` is still laid out
again by the block cache, which refuses line breaks. `lode-layout/src/tests/box_reuse.rs` checks
blocks with line breaks (a `<br>` alone in a paragraph, in an inline box, a `<br>` replaced by a
new one, a new color, children appended to a `<br>`), a `<br>` with each `clear` value next to
a float (reused and equal to a layout from scratch), and refusals: a `<br>` added, removed,
moved past text, into and out of an inline element and to the next paragraph, `display:
block`, `none`, `contents` and `inline-block`, an SVG `br`, a counter increment read after the
block, two `<br>` in place of an empty inline box (as many items, the same text) and the check
budget spent on line breaks. Mutations (each check removed in turn, `cargo test -p lode-layout
--lib box_reuse`): removing the line-break item check, the keep-time `LineBreak` arm, the
counter checks, the `display` check or the budget charge of a `<br>` makes a test fail, and so
does dropping the empty-element term that now comes last. Removing the namespace check makes the
SVG `br` test fail on its count only: box generation gives an SVG `br` with `display: inline` a
line break too, so the check is a conservative refusal. Kept as guards: `br` in
`plain_inline`'s list (a `<br>` that `plain_br` refuses for a counter property reaches it, and
the counter checks there refuse it too),
the `<br>`'s test for a spent budget (the next box or inline element of the subtree tests it
too, so at most one block's items are checked past the budget) and emptying the list of open
inline elements at the start of a block's walk (a walk that fails ends the check of the whole
subtree, and one that succeeds leaves the list empty). The walk changes remove no check, so the
mutations of the previous entry still apply. `lode-fuzz relayout` documents now hold `<br>` (with the sheet's classes, `clr` among
them) inside and between inline elements, and its edits pick `<br>` elements too. The 21 demo
pages and the hello fixture (44 PNGs, `--png` and `--full-page --png`) render byte-identically;
`lode-fuzz relayout --iterations 3000` passes for seeds 1, 2, 3, 7 and 11, and with debug
assertions (the box comparison on) 300 iterations for seeds 1 and 7.

**Inline boxes in text blocks laid out in place (2026-12-14).** A text block laid out in place
in a reused container may now also hold the inline boxes of elements (`Open` and `Close` items:
`code` with a background, `a` or `span` with padding, a border, a horizontal margin, an outline,
`vertical-align` or a relative offset), and its text items may carry text decorations (a link's
underline). A block whose only text item is underlined is not laid out in its own frame (that
path still refuses decorations), so it is laid out in place as before and is now accepted as
such. The styles of these items may hold text decorations (at most `MAX_TEXT_DECORATIONS`) and
the one `none` image layer that the `background` shorthand gives. Box and own-frame text block
styles are unchanged. The container entry keys every item in order with its kind. Text items
are keyed as before. An `Open` item is keyed by its element, its style and the opacity of the
inline elements around it; a `Close` item by its position. The item cap (1024 per entry) now
counts all items. Inline layout reads one more input for inline boxes: the inline box fragment
budget of the pass (`MAX_INLINE_BOX_FRAGMENTS`). An entry records how many fragments its layout
created and is stored only if the pass still had budget left at the end, so no box went without
its fragments. A hit needs at least that many fragments left and takes them. The memory charge
of an entry now counts each style allocation once (the text items of one element, and equal
elements with shared styles, hold the same allocations); without that, a section of the mixed
page was charged 413 KB and only 77 of its 100 sections fitted in the 32 MiB cap. Still refused:
out-of-flow markers, first-line items, atomic inlines, `<br>`, generated text, emphasis marks,
text shadows, floats and anonymous blocks. Full layouts do not change.
Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), base e534461 (this
container): `measure_one_edit_in_a_mixed_inline_page` 1 343.5 to 216.7 million instructions
(minus 83.9 percent; blocks laid out over the 4 measured passes of each case 4008 to 48, 4006 to
46 for insert/remove); `measure_one_edit_in_a_page_with_inline_elements` 139.3 to 140.2 million
(plus 0.7 percent) and `measure_one_edit_in_a_nested_page` 57.76 to 58.48 million (plus 1.3
percent). Those two pages lay out nothing new; the profile moves cost between
`block_cache::single_text`, `Store::relative_lines` and `coords::convert` (inlining) and adds a
little to the container lookup. `text_blocks_with_inline_boxes_are_reused_in_place` checks each
property of a `code` box that its layout reads (left and top padding, border, margin,
background, `vertical-align`, a relative offset, an outline), text in the box, a nested box,
links with and without an underline (and an underlined heading of one text item), and refusals
(a box whose style holds a list, an `inline-block`, a `<br>`).
`inline_box_keys_hold_the_element_its_opacity_and_its_end` swaps the element of a box (equal
style, same text node), changes the opacity of a span without a box around an empty box, moves a
text across the end of a box (same texts, styles and item count) and gives the empty box a
style with a list. `reused_inline_boxes_take_the_fragment_budget_of_a_fresh_layout` uses
nested boxes over many lines to leave three, then one, then ten fragments for a section of two
boxes followed by a paragraph of two more. Every pass is compared with an uncached layout.
Mutations (`cargo test -p lode-layout --lib block_reuse`): removing the check of the `Open`
item's element, opacity or style, the item kind match (any mismatch accepted), the budget
check on a hit, taking the budget on a hit, storing only when the budget lasted, the list check
of an `Open` style, the list check of a text style, the fallback of a single underlined text
item to a block laid out in place, the item cap or the text cap makes a test fail. Kept as
guards (no test fails without them): the out-of-flow marker and first-line checks of an `Open`
item and the nesting checks (a block with out-of-flow children or a first line is refused by the
box conditions, and box generation splits an inline element only around a block, into
anonymous blocks, which are refused), the list
check of the style a text style was derived from (a `display: contents` parent, as for the
blocks laid out in their own frame), the refusal of atomic inlines, emphasis marks and shadows
on the lines (atomic inlines and shadows are refused with the items and styles; emphasis marks
only cost memory), the budget checks of a container entry stored again at another position, and
the memory charge of each style allocation once. `containers_with_inline_boxes_are_reused_whole`
(`lodestone/src/incremental_layout.rs`) runs the mixed page's markup through the real cascade
(the UA underline of `a[href]`, `code{background:#eee}`), makes the three kinds of edit of the
measurement in four sections, compares each pass with a full layout and checks the sections
reused; allowing no text decorations or no image layer in item styles makes it fail. The relayout
fuzz sheet gives inline boxes to `span`, `b` and `em` (`.pad`, `.rel`, `[title]`, and `.bdr`,
whose border paints a fragment); its documents are far from the fragment budget, which only the
unit test above reaches. The 21 demo pages and the hello fixture
(44 PNGs, `--png` and `--full-page --png`) render byte-identically to base e534461;
`lode-fuzz relayout --iterations 3000` passes with 0 failures for seeds 1, 2, 3, 7 and 11.

**Line breaks and atomic inlines in text blocks laid out in place (2026-12-14).** A text block
laid out in place in a reused container may now also hold `<br>` and atomic inlines. A line
break is keyed as a bare item in sequence: box generation makes one for a `<br>` with
`display: inline` and nothing of the element enters the layout, so a break that moves, appears
or goes away changes the item sequence (or a block's item count). Atomic inlines are accepted
when they are an element's box (not generated content) without out-of-flow boxes, a first line,
a relative inline offset, a size keyword, scrolling, columns or clamping, and are either an
image (replaced content without a control mark; form controls and frames stay refused) or an
`inline-block` whose content is no item, or text, inline boxes and line breaks (an atomic inline
or a block inside it is refused). The key of an atomic inline holds its element, its box style
(compared by value: the box takes the element's style, with the opacity of the inline elements
around it), whether lines may wrap before and after it (from the `white-space` of the element
around it, not its own style), its replaced content (image identity, density) and its item
count; the keys of its own items follow it in the entry's flat list, so the item cap, the text
cap and `forget` see them. Its line width and containing block are the text block's, which the
container key fixes. Layout only copies the tree-order key into the atomic box, as into block
boxes, so a hit copies the current keys into the stored atomic boxes on the lines (copying the
lines once when one moved, then sharing them again); an entry is stored only when the atomic
boxes on the lines pair one for one, in order, with the atomic items. The shrink-to-fit width of
an `inline-block` reads and fills the pass's intrinsic size memo, which has no budget and only
saves work, so skipping it on a hit changes nothing a later read gets. Memory: the atomic boxes
and their lines are charged five times, like the lines that hold them, their styles once per
allocation, and the pixels of each image the entry holds once (8 bytes a pixel: the decoded
pixels and the copy as stored in the file that a decoded image may keep), because the entry may
be the last holder of an image the page has replaced; an entry over the 32 MiB cap is not
stored. Anonymous blocks holding inline content (text next to block siblings, the parts of an
inline element around a block) are now text blocks laid out in place too, with the box
conditions of a text block but for the element and the `display` (a table wrapper or a block
with out-of-flow boxes, a first line or a float beside it is refused). Their style is inherited
from the parent's, a new allocation with every box tree, so the walk compares it by value as it
does every box style. Full layouts do not change. Still refused: generated text, emphasis marks,
text shadows, floats, inline-blocks holding blocks or atomic inlines, form controls with
generated text or marks, and an inline element with a box of its own split around a block.
Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), base 8631bc3 (the
previous code with the new measurement): `measure_one_edit_in_a_page_with_breaks_and_atomic_inlines`
(new: every paragraph holds a `<br>`, an `<img width=16 height=16>` and an `inline-block` with
padding and a border) 1 578.4 to 312.2 million instructions (minus 80.2 percent; blocks laid out
over the 4 measured passes of each case 10 008 to 108, 10 002 to 102 for insert/remove; of what
is left, with the anonymous blocks below, box generation (`build_root`, which does not keep
blocks with atomic inlines yet) is 108.0 million, the rest of layout 132.0 million and the
display list 47.6 million);
`measure_one_edit_in_a_nested_page` 55.48 to 55.53 million,
`measure_one_edit_in_a_page_with_inline_elements` 128.88 to 128.45 million and
`measure_one_edit_in_a_mixed_inline_page` 199.54 to 198.34 million, unchanged within the noise
(two runs of one binary differed by up to 0.16 percent). With the anonymous blocks as well
(none of these pages has one): 312.24, 55.63, 128.60 and 198.39 million.
`lode-layout/src/tests/block_reuse.rs`: `text_blocks_with_line_breaks_are_reused_in_place`
(a break moved after a text, into an `em`, doubled, removed, put between texts, the texts around
it changed, a break that is a block), `text_blocks_with_atomic_inlines_are_reused_in_place`
(an image's width and height, the opacity of the element around it, its wrapping, an
`inline-block`'s padding, `vertical-align` and text; refused: an image moved into the
`inline-block`, a block in the `inline-block`, a scrolling `inline-block`, an image that is a
block), `atomic_inline_keys_hold_whether_lines_wrap_around_them` (a `nowrap` paragraph whose
wide image may go to the next line only when the span around it wraps),
`atomic_inline_keys_hold_the_image_and_entries_charge_its_pixels` (an image that loads, another
image of another size, a new image of the same size, the same image at another density; a
2100 x 2100 image is over the cap, so its section is laid out on every pass) and
`reused_atomic_inlines_take_their_new_tree_order` (an element inserted before a reused section
and removed again), `atomic_inline_keys_hold_the_element` (two images of equal styles trade
places) and `anonymous_blocks_are_reused_in_place` (loose text before and after a block, an
inline element split around a block: their texts and its style change; refused: the split
element with a box of its own, a float before the loose text). Every pass is compared with an uncached layout. Mutations (`cargo test -p lode-layout
--lib block_reuse`): removing the patch of the atomic boxes' tree-order keys, the element key,
the `wrap` key, the replaced-content key or the image charge makes a test fail. Kept as guards
(no test fails without them): the atomic inline's item count (the flat keys of its items follow
it, so a different count shifts the keys after it) and the refusal of control marks (no test has
a checkbox, radio button or other marked control in a reused container; the replaced-content
key holds the mark, so a changed state would miss anyway). Form controls reach layout only
through their box: a text field, `select` or `textarea` holds generated text (refused), a
checkbox or radio button is a replaced box with a mark (refused), and a `<button>` with DOM
text is a plain `inline-block` (accepted: block, inline and intrinsic layout read no attribute
or form state). `containers_with_breaks_and_atomic_inlines_are_reused_whole`
(`lodestone/src/incremental_layout.rs`) runs the new page's markup in four sections through the
real cascade, makes the text edits of the measurement (sections reused per pass: 3, 3, 1, 3, 3,
3), then seven edits in another section (an image's `width` and `height` attributes, a class
that widens an `inline-block`, its text, a break moved after the image, a break removed from the
`inline-block`, a new break) and checks layout and display list against a full layout after
each, and that the three other sections are reused on the pass after; removing the atomic style
key makes it fail. `containers_with_anonymous_blocks_are_reused_whole` does the same for
sections with loose text next to a paragraph and an `em` split around a block (edits of the
loose text, of the block's text and of the `em`'s class). The relayout fuzz documents now put an image of a known size (never loaded)
or an `inline-block` of text in some paragraphs with inline formatting, and its edits pick `img`
elements, set `width` and `height` attributes and apply a fixed size or an `inline-block` with
padding and a border through `style`. `lode-fuzz relayout --iterations 2000` passes with 0
failures for seeds 1, 2, 3, 7 and 11 (run with the new generator, before and after the
anonymous blocks; its documents have loose text next to blocks through `display: contents`
wrappers and `.il` paragraphs, and inline elements split by `.blk` blocks; the fuzz does not count
how many reused containers held atomic inlines). Risk: an entry charges the pixels of each image
it holds, and a container nested in another reused container is charged again, against the one
32 MiB cap that text block entries share; a page of large loaded images (a 1200 x 800 photo is
7.7 MB) under two levels of containers can fill the cap, after which new text block entries
are not stored, where before such containers cost nothing (`block_cache::image_bytes`,
`lines_bytes`). Refusing atomic inlines whose image is above a size threshold would be tighter.

**Kept inline-blocks, anonymous blocks and generated strings (2026-12-14).** `lode_layout::box_reuse`
now also keeps three more shapes, each checked against the DOM when box generation takes it.
An `inline-block` in a kept block's inline content: an HTML element with `display:
inline-block` whose atomic item has the `wrap` of its parent's style and whose box has the
element's style allocation (the opacity of the inline elements around it is 1, so box
generation writes none); its box is then checked as a kept block of its own with its whole
subtree, and its intrinsic sizes (memoised by the last layout) are dropped. Its box is kept only
with its block, never as an entry of its own. An HTML `img` (`display: inline` or
`inline-block`, no counter properties) in a kept block's inline content is generated again in
place of its kept atomic item (its box reads the image map and `alt`, which the walk does not
prove unchanged), so the block around it is still kept; form controls are not kept. Anonymous blocks in a kept container: the container's children are walked run by
run; a run of inline content between block children must match the kept anonymous block's items
as an inline block's items are matched, must still not be blank (text changes keep the node, and
a blank run gets no anonymous block), and the anonymous block's style must equal by value the
one made from the container's style (it has no provenance to check); a run without an anonymous
block must still be only collapsible white space. A block child inside an inline element
(block-in-inline) is not part of a run, so such a container is generated again (the block's own
box is still taken). Generated content: the `::before` and `::after` of a kept block of inline
content and of its inline elements, when `display: inline`, without an inline box, counter
properties or first-line style, and with `content` of strings only; the walk checks the text
item's element, its style's derivation from the pseudo-element's style allocation, its opacity
and its text. Content with `counter()`, quotes or `attr()` is never kept, nor is a container with
`::before` or `::after`, nor list markers. The debug-build comparison with a box generated again
now also compares atomic items (`wrap`, no memoised sizes, the box recursively) and anonymous
blocks. Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), base 75bbed5
(which adds the new measurement page to 30d35a9):

| Measurement | total, before | after | `build_root`, before | after |
|---|---|---|---|---|
| `measure_one_edit_in_a_nested_page` | 55.51M | 56.77M | 7.77M | 9.15M |
| `measure_one_edit_in_a_page_with_inline_elements` | 128.88M | 130.85M | 23.30M | 25.41M |
| `measure_one_edit_in_a_mixed_inline_page` | 199.51M | 201.85M | 38.58M | 41.35M |
| `measure_one_edit_in_a_page_with_anonymous_blocks` | 819.45M | 744.84M | 92.86M | 50.65M |

The first three pages have none of the new shapes; their totals rise 1.2 to 2.3 percent (the
walk of inline content is now a function of its own that also stops at block children, and
every block and inline element looks up its `::before` and `::after`; looking them up inline
and calling out only for one that exists took the nested page from 57.09M to 56.32M before
the image check added 0.45M). On the new page (minus 9.1 percent) box generation costs 45
percent less. A line-level profile of the nested page (lode-layout built with line tables)
showed that the `::before` and `::after` lookups are not the added cost: the walk makes as many
as the checks it replaced (`plain_block` and `plain_inline` looked both up for every element),
so a flag on kept entries could not skip them exactly. The cost was the call of the run walk
(about 35 instructions per block for moving arguments and registers) and of the blank-run walk
(once per block child of a container). Both are now `#[inline(always)]`. Same command, after
that change (base 75bbed5 as above):

| Measurement | total | change from base | `build_root` |
|---|---|---|---|
| `measure_one_edit_in_a_nested_page` | 56.14M | plus 1.1 percent | 8.55M |
| `measure_one_edit_in_a_page_with_inline_elements` | 130.82M | plus 1.5 percent | 25.44M |
| `measure_one_edit_in_a_mixed_inline_page` | 202.82M | plus 1.7 percent | 42.09M |
| `measure_one_edit_in_a_page_with_anonymous_blocks` | 742.54M | minus 9.4 percent | 48.53M |

Inlining wins back 0.6 million on the nested page and 2.1 million in box generation on the new
page; the pages with inline elements do not gain (the mixed page's `build_root` rises 0.7
million), as their walk is dominated by the per-element checks of inline elements, which the
calls did not dominate. The new page is still dominated by layout (4412
blocks laid out over the 12 passes), since the block cache does not reuse anonymous blocks or
generated text. `lode-layout/src/tests/box_reuse.rs` checks reuse counts and refusals: an
inline-block with text, an inline element and a block (text edits reused; a new style for a
descendant block or inline, an element with text added to a descendant, a descendant moved out
or removed, `display: inline`, opacity around it); a container with two anonymous blocks (text
edits reused; an inline moved into a block, a block moved into an inline, an inline moved from
one run to the other, a block moved to the end, a run made blank, a blank run made non-blank, the
last block removed, every block removed, an inline made a block); generated strings on a block
and an inline element (reused; refused for a changed string, a new `::after`, a counter property
on the pseudo-element, `display: block`, an inline box); and generated content with `counter()`
and `attr()`, never kept, with the counter changed before it; images (`inline` and
`inline-block`, reused around a new style of the image; refused for an image removed, added or
moved, `display: block` and a counter property). `lode-fuzz relayout` containers
now sometimes hold text and an inline element between their blocks (`relayout_mixed_run`); its
sheet already gives `::before` and `::after` strings, quotes, counters and `attr()` through
classes, and its edits change classes, text, insert inline and block elements into containers
and move elements. A quarter of its containers mix inline content with their blocks, and the
inline element of such a run sometimes has the `bef` or `aft` class; with temporary markers, 100
debug iterations of seed 1 took 193 kept anonymous blocks, 304 kept inline-blocks and 85 kept
generated strings (each then compared with a box generated again). The mixed containers lowered
the containers the layout cache reuses whole in the 40 documents of
`relayout_exercises_the_layout_cache` from 9 to 4 (its threshold is more than 5), so the test
now runs 80 documents with the same thresholds (25 containers, 688 text blocks). `lode-fuzz relayout --iterations 2000` passes for seeds 1, 2, 3, 7 and 11,
and with debug assertions (the box comparison on) 300 iterations for the same seeds.

**Kept list items and `flow-root` containers with floats (2026-12-15).** `lode_layout::box_reuse`
now also keeps the box of a list item (`display: list-item`, `flow-root list-item`, with an
outside or inside marker of any counter style or none) as the root of a kept box. It is kept
without its marker: the store takes off the outside marker (the box's extra data) or the inside
marker (the first item of the item's inline content, generated text of the element whose style
is not derived from a pseudo-element's), and box generation computes the marker of a taken item
anew from the counters at its place and attaches it as for a generated box. So no marker text is
compared, and a renumbered item (an item inserted or removed before it, `start`, `value`,
`reversed`, a `counter-reset` on the list), a new `list-style-type` or a `::marker` style give the
marker a fresh pass gives. A container with a list item child is not kept whole: a `ul` or `ol`
and its ancestors are generated again, and the items are taken each on its own. An inside marker
that box generation put into a block below the item, or that was all of its content, is not
kept. The layout container cache (`lode_layout::block_cache`) now also takes a `display:
flow-root` root whose subtree holds floating text blocks: the root takes the floats around it
(none, as for every entry) and gives them back after its content, so its floats are its own and
its stored height contains them. The walk of the subtree goes in tree order and takes a text
block after the first float, and the float itself, as laid out in place (whether a block is laid
out in its own frame depends on the floats when it is laid out). A float after an anonymous block
(placed beside its last line, which takes from the pass's budget of float relayouts), a block
that avoids floats (`overflow` other than `visible`, which can take from the same budget) and a
128th float are refused. Not done: `overflow: hidden` roots (scroll containers are still refused
as roots), list items in the container cache (their markers are extra data), keying the incoming
float state of a container, and `counter()` in `::before` and `::after` in box reuse. A box whose
style has the `none` image layer of the `background` shorthand is not taken into the container
cache (`simple` in `block_cache.rs`, for the memory accounting), float or not. Same callgrind
command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), both binaries built from 94515aa's
tests: before with the `lode-layout` sources of the start commit ca68033, after with those of
this change. The new measurement page `measure_one_edit_in_a_page_with_lists_and_floats` has 100
sections, each with an ordered list of four items with an `em`, an unordered list of three with
inside markers, and a `flow-root` box and an `overflow: hidden` box each with an empty float
(fixed size, a background color) and two paragraphs:

| Measurement | total, before | after | change | blocks laid out, before | after |
|---|---|---|---|---|---|
| `measure_one_edit_in_a_nested_page` | 56.84M | 56.88M | plus 0.06 percent | 46 | 46 |
| `measure_one_edit_in_a_page_with_inline_elements` | 130.93M | 130.55M | minus 0.29 percent | 142 | 142 |
| `measure_one_edit_in_a_mixed_inline_page` | 209.89M | 208.73M | minus 0.55 percent | 142 | 142 |
| `measure_one_edit_in_a_page_with_breaks_and_atomic_inlines` | 200.13M | 199.87M | minus 0.13 percent | 318 | 318 |
| `measure_one_edit_in_a_page_with_anonymous_blocks` | 846.43M | 846.50M | plus 0.01 percent | 13234 | 13234 |
| `measure_one_edit_in_a_page_with_lists_and_floats` | 858.82M | 704.28M | minus 18.0 percent | 21634 | 16834 |

The first five pages have none of the new shapes; their changes (plus 0.06 to minus 0.55
percent) are within what code placement moves between builds (an earlier pair of builds, before
the measurement page's floats lost the `background` shorthand, gave plus 0.16 percent for the
nested page and minus 0.32, minus 0.56, minus 0.17 and plus 0.03 percent for the others). On the
new page the `flow-root` boxes are reused whole (1600 fewer blocks laid out in each of the three
edits, over their 4 passes) and box generation takes the boxes of the list items instead of
generating them again. `lode-layout/src/tests/
box_reuse.rs` checks list items reused and renumbered (an item removed and one inserted before
the others, the marker texts checked) and the edits after which an item is generated again or
reused with a new marker (`list-style-type`, `list-style-position`, a `counter-reset` on the
list, a `::marker` style, an item that is no longer a list item, a block in an item with an
inside marker); `block_reuse.rs` checks a `flow-root` container with a float reused whole and an
`overflow: hidden` one not, and equality when the float grows or moves and when the containers
stop being block formatting contexts (the float then reaches the paragraph after them);
`lodestone/src/incremental_layout.rs` checks 16 list and float edits against full layouts
(`list_items_and_floats_in_block_formatting_contexts_follow_edits`) and a `flow-root` container
with an empty and a text float reused whole (`flow_root_containers_with_floats_are_reused_whole`).
`lode-fuzz relayout` now makes lists of up to six items (classes for inside markers, `decimal-
leading-zero`, `none`, `square`), items with an `em` or a paragraph, and `flow-root` and
`overflow: hidden` containers with floats (fixed and shrink-to-fit widths) and paragraphs; a new
edit inserts or removes list items and gives a `div` or `section` a class that makes it a block
formatting context or not (its floats escape). With temporary counters, 100 debug iterations of
seed 1 took 1240 kept list items and 38 `flow-root` container hits with floats in their subtree,
0 failures. On the final code (2026-12-15), `lode-fuzz relayout --iterations 2000` passes for
seeds 1, 2, 3, 7 and 11 (0 failures), and with debug assertions (the box comparison on) 300
iterations for seeds 3 and 7 (and, before the `flow-root` change, for seeds 1 and 2).
`cargo test -p lode-layout -p lodestone -p lode-fuzz`, `cargo clippy` on the three crates with
`-D warnings` and `cargo fmt --all --check` pass.

**Generated counters, quotes and attributes in kept boxes (2026-12-15).** `lode_layout::box_reuse`
now keeps the `::before` and `::after` text of kept blocks and their inline elements also when
`content` holds `counter()`, `counters()`, `attr()` or quotes (`open-quote`, `close-quote`,
`no-open-quote`, `no-close-quote`), not only strings. The text is never compared: box generation
computes it again when it takes the box (`Builder::generated_text`), from the counter and quote
state at that point and the element's attributes, as it computes a fresh one, and writes it to
the kept item; an item that is missing or left over (empty text has none) fails the check. Three
rules make the computed text exact. A counter read must be in scope (reading one that is not
instantiates it in the current counter frame, and the check enters no frames); in scope, reading
changes nothing, and nothing below the root of a kept box changes a counter, so any order of the
walk reads the values of the box's place. Quotes change the quote depth for what follows, so
they are computed only in the walk of the kept root's own inline content, which is the first
of the check and in tree order (`Builder::in_root_content`: the pseudo-element's element is the
root or reached from it through `display: inline` elements only); a box holding quoted text is
kept as a root only (`ROOT_ONLY` in the store, looked for only after a pass that computed quotes),
like a list item. Computed text counts against the document's budget of computed text and is
computed only while a whole string still fits, so the budget does not depend on the order. A
failed check puts the quote depth and the budget back (`Builder::render_state`) before the box
is generated; a run between a container's blocks that would be blank but for computed text is
generated again. Still refused: a pseudo-element with counter properties of its own, an inline
box, a first-line style or an image, `display` other than `inline`, and a container's own
`::before` and `::after`. The layout container cache still refuses generated text, so such
blocks are laid out again (the new page shows 4008 blocks laid out over each edit's 4 passes,
before and after). Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes),
one pair of release builds: before from the start commit d7e4ea2 with the new measurement page
added, after this change. The new page `measure_one_edit_in_a_page_with_generated_counters_and_quotes`
has 100 sections of a heading numbered with `counter()` and eight paragraphs, a quarter of them
numbered with `counters()` and `counter()` of a counter each paragraph increments, a quarter
quoted with `open-quote` and `close-quote` around a `q` element, and a quarter ending with
`attr()` text:

| Measurement | total, before | after | change |
|---|---|---|---|
| `measure_one_edit_in_a_nested_page` | 57.15M | 56.56M | minus 1.04 percent |
| `measure_one_edit_in_a_page_with_inline_elements` | 130.60M | 130.38M | minus 0.17 percent |
| `measure_one_edit_in_a_mixed_inline_page` | 225.09M | 224.97M | minus 0.05 percent |
| `measure_one_edit_in_a_page_with_breaks_and_atomic_inlines` | 199.98M | 199.22M | minus 0.38 percent |
| `measure_one_edit_in_a_page_with_anonymous_blocks` | 857.36M | 854.48M | minus 0.34 percent |
| `measure_one_edit_in_a_page_with_lists_and_floats` | 710.75M | 709.64M | minus 0.16 percent |
| `measure_one_edit_in_a_page_with_generated_counters_and_quotes` | 1 015.49M | 932.06M | minus 8.2 percent |

The first six pages have none of the new shapes; their changes are within what code placement
moves. A first version that marked quoted boxes by looking at every kept text item in every pass
cost the pages with inline elements 0.3 to 0.4 percent (`Store::inline_size` plus 31 percent);
the walk now looks only after a pass that computed quotes. `lode-layout/src/tests/box_reuse.rs`
checks counters and attributes reused with their new text (a counter changed before the block and
the block before removed, an attribute changed, removed and set again; the texts compared), a
counter out of scope refused and then reused once a reset brings it in scope, quoted paragraphs
reused on their own (moved after a quote left open, and with a new open quote in front; the
quote marks compared), a container kept whole with counter and `attr()` text but not with a
quote, a check that fails after computing an open quote (the next paragraph keeps its quote
depth; removing the restore makes it fail) and a container run of computed text alone, generated
again (removing that guard makes it fail). `lodestone/src/incremental_layout.rs` (`generated_counters_quotes_and_attributes_follow_edits`)
makes ten edits on numbered headings, quoted paragraphs, `q` elements and `attr()` notes (headings
removed and inserted, a subheading inserted, attributes changed and removed, a quote left open
before the quoted paragraphs, a quoted paragraph moved, a counter reset) and checks layout and
display list against a full layout after each, and that a pass after each reuses at least 8 boxes.
`lode-fuzz relayout` now draws paragraphs numbered with `counter()` of a counter they increment,
`counters()`, quotes with their own `quotes` pairs and `attr()`, `q` elements and inline elements
with quotes, `no-open-quote`, `counter()` and `attr()` in them and in container runs, containers
that reset the counter, and edits of `title`. With temporary counters, 100 debug iterations of
seed 1 took 813 kept boxes whose check computed such text (each then compared with a box
generated again, and the counter and quote state after both compared), 0 failures. On the
final code, `lode-fuzz relayout --iterations 2000` passes for seeds 1, 2, 3, 7 and 11 (0
failures), and with debug assertions 300 iterations for seeds 1 and 3.

**Pseudo-element counter properties in kept boxes, `overflow: hidden` and `clip` containers in
the container cache (2026-12-15).** `lode_layout::box_reuse` now also keeps the `::before` and
`::after` text of a pseudo-element with counter properties of its own (the usual way to number
headings, `h2::before { counter-increment: h; content: counter(h) ". " }`). When box generation
takes the box it applies them again at the item's place, before computing the text, as a fresh
pass does (`Builder::counter_ops`): only in the walk of the kept root's own inline content (in
tree order, which is the order they change the counters in; a box with such a pseudo-element is
kept as a root only, as with quotes), `counter-increment` and `counter-set` only of counters in
scope after the pseudo-element's own reset (else applying them instantiates one in the current
frame), and `counter-reset` only on the root's own `::before` and `::after`: the check enters the
frame of the root's children for it and leaves it when the check succeeds, as box generation
leaves it after the root's `::after` (an inline element's frame is not entered, so a reset there
is refused). Once a pseudo-element changed counters in a check, generated text outside the
root's own content (inline-blocks and child blocks, which the check visits after the walk) may
not read counters. The whole counter state before the first change is saved and put back when
the check fails. The layout container cache (`lode_layout::block_cache`) now takes containers with
`overflow: clip` at any level (`clip` makes no formatting context and no scroll container, and
the other reads of `overflow` in layout, `text-overflow` and the automatic height of
`aspect-ratio`, read the box's own style, which is in the key; an anonymous block takes its
container's `text-overflow` into its style, compared by value) and roots with `overflow: hidden`
(with `hidden` or `clip` on the other axis): such a root establishes a block formatting context,
so it is taken with its floats as a `flow-root` root is (`hidden_root`, `bfc_root`). Layout is
done for scroll offset zero and the scrollport, scrollable overflow area and script scroll
offsets are computed from the laid-out tree after layout (`lode_layout::scroll`), so a stored
result gives them as a fresh one. `auto` and `scroll` stay refused: their layout is the same
function (overlay scrollbars; the gutter reserved by `scrollbar-gutter` is part of the box's
style and of the containing block the root's content is laid out in, both compared by the
entry's key, see `lode_layout` docs), but the check of user scroll state and
scrollbars against a fresh pass is not done. A clipping paragraph beside floats in a
formatting context is still refused (it avoids floats, which can take from the pass's budget of
float relayouts).

Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), one pair of release
builds: before from 0626241 (the change above) with the new measurement page added, after this
change. The new page `measure_one_edit_in_a_page_with_numbered_headings` has 100 sections, each
a heading numbered by its `::before` (`counter-increment` on the pseudo-element), two subheadings
numbered within the section (the section resets their counter) and eight paragraphs, every
other one ending with an `::after` that increments a counter by 2 and shows it:

| Measurement | total, before | after | change |
|---|---|---|---|
| `measure_one_edit_in_a_nested_page` | 56.53M | 56.51M | minus 0.05 percent |
| `measure_one_edit_in_a_page_with_inline_elements` | 130.38M | 130.44M | plus 0.05 percent |
| `measure_one_edit_in_a_mixed_inline_page` | 225.04M | 225.31M | plus 0.12 percent |
| `measure_one_edit_in_a_page_with_breaks_and_atomic_inlines` | 199.26M | 199.09M | minus 0.08 percent |
| `measure_one_edit_in_a_page_with_anonymous_blocks` | 854.41M | 854.02M | minus 0.05 percent |
| `measure_one_edit_in_a_page_with_lists_and_floats` | 709.44M | 599.20M | minus 15.5 percent |
| `measure_one_edit_in_a_page_with_generated_counters_and_quotes` | 932.33M | 932.61M | plus 0.03 percent |
| `measure_one_edit_in_a_page_with_numbered_headings` | 649.60M | 610.05M | minus 6.1 percent |

The page with lists and floats has an `overflow: hidden` box with a float in each section, now
a container entry; the numbered headings are kept instead of generated again. The other pages
have none of the new shapes; their changes are within what code placement moves.

`lode-layout/src/tests/box_reuse.rs` checks numbered headings reused and renumbered (a heading
removed, one inserted, a `counter-set` with a larger step on it; the texts compared), a failed
check after a `counter-increment` putting the counters back (removing the restore makes it
fail), a `counter-reset` on a root's `::before` whose counter ends with the root (a later read
of it refused; leaving the frame out makes the debug comparison of counter states fail), a reset
on an inline element's `::before` refused and an `inline-block` reading a counter after a change
refused. `block_reuse.rs` checks a `hidden` root with a float, loose text and `text-overflow:
ellipsis` and a section holding a `clip` container with a clipping paragraph reused whole (with
a script scroll offset on the `hidden` root, the scrolled trees and scroll frames compared), an
`auto` and a `scroll` root and a `clip` root with a float refused, text edits in both, and the
`hidden` container that stops clipping (its float then reaches the content after it); every pass
also compares the scroll containers with a fresh layout's. The `flow-root` test now expects its
`overflow: hidden` container reused whole too. `lodestone/src/incremental_layout.rs`
(`headings_numbered_by_their_pseudo_elements_follow_edits`) makes nine edits on headings and
subheadings numbered by their `::before`, a `counter-set` and a `counter-reset` on
pseudo-elements (headings removed, inserted, a section moved to the end, classes) and checks
each pass against a full layout and that a pass after each reuses at least 8 boxes; the existing
list and float test covers `overflow: hidden` containers (a float moved into one, one that stops
clipping, a `flow-root` box that becomes one). `lode-fuzz relayout` now draws paragraphs and
inline elements whose `::before` and `::after` increment, set and reset counters (`hn`, `hr`,
`hs`), and its block formatting contexts also as `overflow: hidden` with an ellipsis, `clip`
and `auto` containers with loose text; its container class edit also picks those. On the
final code, with temporary counters, 300 debug iterations took 23 and 32 `hidden` roots from
the container cache (6 and 19 with floats), 16 and 23 entries holding a `clip` box, and applied
133 and 118 pseudo-element `counter-increment`s or `counter-set`s and 150 and 99
`counter-reset`s in checks (seeds 1 and 3), 0 failures. `lode-fuzz relayout --iterations 2000`
passes for seeds 1, 2, 3, 7 and 11 (0 failures), and with debug assertions (every kept box
compared with one generated again, counter and quote state included) 300 iterations for seeds
1 and 3.

**List items, generated text and scroll containers in the container cache, containers' own
`::before`/`::after` in box generation (2026-12-15).** The layout container cache
(`lode_layout::block_cache`) now takes list items, both as containers and as text blocks laid
out in place (`list_item`, `list_text_block`). An outside marker is placed from its spec (text,
position) and its `::marker` style alone, so the entry keeps one key per list item box in tree
order (`MarkerKey`, both by value) and a lookup fails when a counter change before the container
renumbers its items or a `::marker` rule changes. Marker images and `list-style-image` are
refused. Generated text items (`::before`, `::after`, inside markers) are keyed by element, text
and style by value (`ItemKey::Generated`), so text from a changed counter or attribute fails the
lookup too. Roots with `overflow: auto` or `scroll` are taken as `hidden` roots are
(`scroll_root`): the three lay out the same (overlay scrollbars; a root's `scrollbar-gutter`
is in the containing block its content is laid out in and a nested one is in the box's style,
both compared by the entry's key), the layout is done
for scroll offset zero and the scroll state (scrollport, scrollable overflow, clamped offsets,
scrollbars) is computed from the finished tree. `View::debug_check_incremental_layout` now
checks that each kept scroll offset is one a fresh layout allows and compares the display list
scrolled by them. Box generation (`lode_layout::box_reuse`) now keeps a container with its own
`::before` and `::after` (before only as the start of its first inline run, after only as the
end of its last run, the text computed again as for other generated text); a blank run at the
start or end needs the pseudo-element to generate nothing (`generates_nothing`). A run that is
blank but for computed generated text is kept when its new text is not blank, and generated
again when it is (a fresh pass then makes no anonymous block).

Same callgrind command (`LODE_MEASURE_PASSES=4`, the 12 measured passes), one pair of release
builds: before from 157229c with the two new measurement pages added, after this change. The
new page `measure_one_edit_in_a_page_with_scroll_containers` has 100 sections, each with an
`overflow: auto` box of a fixed height holding three paragraphs that overflow it and an
`overflow: scroll` box with two. `measure_one_edit_in_a_page_with_container_pseudo_elements` has
100 sections numbered by their own `::before` (a counter the sections increment), each with a box
of three paragraphs with a `::before` string and an `::after` of `attr()`, and five paragraphs:

| Measurement | total, before | after | change |
|---|---|---|---|
| `measure_one_edit_in_a_nested_page` | 56.64M | 56.67M | plus 0.05 percent |
| `measure_one_edit_in_a_page_with_inline_elements` | 130.43M | 130.47M | plus 0.03 percent |
| `measure_one_edit_in_a_mixed_inline_page` | 225.33M | 225.22M | minus 0.05 percent |
| `measure_one_edit_in_a_page_with_breaks_and_atomic_inlines` | 199.18M | 199.51M | plus 0.16 percent |
| `measure_one_edit_in_a_page_with_anonymous_blocks` | 854.39M | 410.38M | minus 52.0 percent |
| `measure_one_edit_in_a_page_with_lists_and_floats` | 599.41M | 254.86M | minus 57.5 percent |
| `measure_one_edit_in_a_page_with_generated_counters_and_quotes` | 932.72M | 937.21M | plus 0.48 percent |
| `measure_one_edit_in_a_page_with_numbered_headings` | 609.80M | 612.47M | plus 0.44 percent |
| `measure_one_style_edit_in_a_page_with_transitions` | 241.26M | 240.92M | minus 0.14 percent |
| `measure_one_edit_in_a_page_with_scroll_containers` | 221.55M | 92.86M | minus 58.1 percent |
| `measure_one_edit_in_a_page_with_container_pseudo_elements` | 193.67M | 132.53M | minus 31.6 percent |

The page with anonymous blocks has paragraphs with `::before` or `::after` text in each
section's container, and the page with lists and floats has lists in each section: those
containers are now entries. The two pages with generated text pay for keying it by value in their
containers (each lookup compares the text) and for the kept containers' own pseudo-element
checks; the other pages have none of the new shapes.

`lode-layout/src/tests/block_reuse.rs` checks sections of list items sharing a `list-item`
counter reused whole, an item inserted in the first (the others renumbered, the markers
compared: none reused), a `counter-reset` on the body changed (none reused) and an item's text
edited (the other two reused); removing the marker key or the generated text comparison makes it
fail. `clipping_containers_are_reused_whole` now expects `auto` and `scroll` roots reused, with
script scroll offsets clamped on all of them and the scrolled trees and scroll frames compared.
`box_reuse.rs` checks containers with their own `::before` and `::after` of `counter()` and
`attr()` kept and renumbered, an attribute removed and added back, and a blank `attr()` (the
anonymous block then not made); leaving out the first-run or last-run rule, either
`generates_nothing` check or the blank-run rule each makes it fail.
`lodestone/src/incremental_layout.rs` adds `lists_in_reused_containers_follow_renumbering_edits`
(nine edits: an item inserted and one removed, `value`, `start`, inside markers, `::marker`
content, a `counter-reset` on the body, a marker style, a section moved to the end; each pass
checked against a full layout, at least 4 containers reused on a quiet pass),
`scrolled_auto_and_scroll_containers_follow_edits` (wheel and script scrolling between edits in
two views, one without a layout cache; layout, offsets, scrollbars and display list compared,
and each view checked against a layout from scratch, which fails when the check leaves out the
scroll offsets; at least 6 containers reused; taking scroll containers below an entry's root
too is not caught by the tests or by 600 fuzz iterations of seeds 1 to 3, but stays refused) and `containers_with_their_own_pseudo_elements_follow_edits` (nine
edits; at least 12 boxes reused on a quiet pass). `lode-fuzz relayout` now draws lists in `div`
and `section` containers sharing counters, `ol` with `start`, `reversed` and a `counter-reset`,
items with `value` and `::marker` content, `overflow: scroll` and `overflow-x: auto` formatting
contexts, containers with their own `::before`/`::after` of `counter()` and `attr()` (also a
blank one), and a step that scrolls (a wheel event at a random point or a script offset on a
random container) before a check. With temporary counters, 2000 release iterations took 3949 to
4144 list item entries from the container cache (3611 to 3749 with outside markers, 3182 to 3494
with generated items, 23 to 46 lookups failed on a marker key), 371 to 460 `auto` or `scroll`
roots, checked 301 to 404 passes with scroll offsets, and 890 to 1051 kept-box checks of
containers with their own pseudo-elements (seeds 1, 2, 3, 7 and 11), 0 failures; 300 debug
iterations for seeds 1 and 3 took 576 and 589 list item entries, 66 and 59 scroll roots and 110
and 133 container pseudo-element checks, 0 failures. On the final code, `lode-fuzz relayout
--iterations 2000` passes for seeds 1, 2, 3, 7 and 11 (0 failures), and with debug assertions
300 iterations for seeds 1 and 3.

**Whole boxes taken by what changed (2026-12-25).** The check of a kept box described above (a
walk over the subtree, for some kinds of boxes only) is gone. The document stamps every node that
changes and the nodes around it (`lode_dom::stamps`), the styles tell it which elements have
another one (`lode_css::lineage`), and box generation (`Builder::reused`) takes the box of an
element with nothing changed at or below it, of any kind and with all in it. What a box reads
elsewhere is noted while it is generated (`counters::Notes`, `box_reuse::Whole`). A taken box also
has the hashes its layouts are kept under (`subtree::Mark`), so `Store::begin` does not walk it.
With debug assertions every taken box is compared with one generated again (boxes, styles and
counter state) and every taken hash with one made again. `lode-fuzz relayout` found two faults
before this was merged: a change of a child of a shadow root did not stamp the host, and a moved
element did not stamp the shadow trees in it.
Tests: `lode_dom::stamps`, `tests/box_reuse.rs` in `lode-layout` and
`kept_boxes_follow_what_they_are_made_of_elsewhere` in `incremental_layout.rs`. Layout's share of
the processor time of six sites (loaded for 10 s, `perf` at 120 Hz) went from 11.6 to 5.2 percent;
18 sites took 430 s of processor time before and 406 s after (two rounds, over the network).

**Canvas background in paint-only updates (2026-12-25).** `lode-fuzz relayout` seed 16913
iteration 9709 found that a paint-only restyle left the root or `<body>` background image sized
to the old document after an animated transform grew the scrollable overflow. The canvas
background is painted over `document_height` (CSS Backgrounds 3 §2.11.2), while the partial
repaint only repainted the boxes whose styles changed. A restyle whose isolated patch changes the
document size now marks the whole paint stale when the root box has background images, so the
canvas background is rebuilt. `a_transform_that_grows_the_document_paints_the_canvas_background_again`
in `crates/lodestone/src/repaint_tests.rs` fails without the check under debug assertions, and
the minimized seed input is in `crates/lode-fuzz/tests/regressions.rs`.

**`<canvas>` replaced sizing and fallback content (2026-12-28).** `crates/lode-dom/src/canvas.rs`
unit tests check the HTML non-negative integer parsing of the `width` / `height` attributes
(white space, optional `+`, trailing text, missing or invalid defaults of 300 x 150, saturation
and long hostile strings). `crates/lode-layout/src/tests/replaced.rs` checks the canvas natural
size with a default display, CSS width/height/min/max/aspect-ratio sizing, transparent (image-less)
replaced content, fallback children laid out without scripting (inline and block) and children
skipped while scripting. `crates/lodestone/tests/canvas_element.rs` renders transparent canvases
without a drawing context, a 2D bitmap scaled into its content box with `object-fit` `contain`
and `fill`, the attribute parsing end to end through script and layout, and fallback content
shown only without scripting.

**`<video>` replaced element layout (2026-12-28).** `crates/lode-css/tests/img_hints.rs` checks the
`width` / `height` presentational hints on `<video>`. `crates/lode-layout/src/tests/replaced.rs`
checks the intrinsic size from the attributes (default 300 x 150, HTML non-negative integer
parsing, hostile long values bounded), CSS width/height/min/max/aspect-ratio sizing, a decoded
poster keeping the attribute intrinsic size, and children / fallback not laid out (inline and
block). `crates/lodestone/tests/video_element.rs` renders transparent video boxes with fallback
content hidden, the attribute and CSS sizing paths, a poster fitted with `object-fit: contain`
and the default 300 x 150 size kept with a poster, an unloaded poster remaining transparent, and
`display: contents` generating no box.

**`EmbedderDelegate` permission decisions (2026-12-28).**
`crates/lodestone/tests/permission_delegate.rs` checks `Allow` and `Deny` answers before a script
sees a result, origin-specific answers in frames and in frames cloned with `cloneNode(true)`, the
event stream and delegate veto with a permission handler, opaque frames refused without asking,
the 128-request budget per document and `find_in_page`'s separate record bound (256 entries),
`find_in_page` routed through the hook, `AllowAll` staying navigation-only (headless permissions
denied), and `beforeunload` where a denied permission allows departure and only an allowed
`Cancel` keeps the document.

**Namespaced `attr()` names and `<url>` type (2026-12-28).** `crates/lode-css/src/attr.rs`
unit tests cover namespaced header grammar (declared, wildcard, null, undeclared and malformed
prefixes, case sensitivity), the `<url>` type with its forms, modifiers, length cap, `+`/`#`
lists and hostile inputs. `crates/lode-css/tests/attr.rs` checks namespace resolution through
`@namespace` for HTML and inert XML attributes, explicit script namespaces, XLink, null and
wildcard forms, undeclared prefixes falling back, `@supports`, and that `<url>` values are
tainted while fallback URLs and lengths are not. `crates/lodestone/tests/attr_pixels.rs`
checks a namespaced attribute reading a foreign HTML attribute and a tainted `<url>` value in
a rendered page.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check bans licenses sources
cargo run -p lode-shell -- <file.html> --png out.png
cargo run --release -p lode-shell -- --bench
cargo run --release -p lode-shell -- --timings 540000
```

Independence check (CI job, M1.11): `cargo tree` must not contain any browser engine or WebView
crate. The CI step fails if one is listed. `cargo-deny` bans enforce the same list (see
[DECISIONS.md](DECISIONS.md), D8).

## Reporting rules

- A test counts as passing only if it was run in the current state of the code.
- Record the command, date and result in the Status section of the relevant document.
- Failing or skipped tests are reported as such. Planned tests are not described as passing.
