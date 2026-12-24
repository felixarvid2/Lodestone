# GPU compositor (`lode-gpu`)

Status: steps 1 to 3 implemented (December 2026); the M5 exit check is met on an integrated
Intel GPU (see "Scrolling at display rate"). Decision D13; phase E; milestone M5 ("GPU
compositing with off-thread scrolling").

## What step 1 does

Step 1 uses the CPU reference renderer in `lode-paint` (tiny-skia). The page is cut into 256 × 256 device-pixel tiles, each painted once and
uploaded as a texture. The GPU places the tiles. Scrolling moves the tiles already uploaded
instead of painting the page again, so a compositor thread can show a new scroll offset while
the main thread is busy.

```
View::paint_snapshot()  ->  Scene (plan + index)  ->  Scene::raster (CPU, main thread)
                                                         |  RasteredTile (premultiplied RGBA)
                                                         v
                     Compositor::upload / composite (GPU, any thread)  ->  frame
```

- **`View::paint_snapshot`** (lodestone) returns the display list behind an `Arc`, so taking a
  snapshot does not copy it. A change to a list the compositor still holds copies it first
  (`Arc::make_mut`). The snapshot also carries the page's fonts, the device scale, the scroll
  offset, and whether the list depends on the scroll offset. Sticky boxes are left to the
  rasterizer when they can be (see "Sticky boxes" below), else placed in the list for the current
  offset like the scrollbars. Lodestone itself does not depend on wgpu.
- **The plan** (`lode_gpu::plan`) splits the list into layers:
  - Document content is tiled in document space and moved by the scroll offset.
  - Each top-level `position: fixed` group becomes a viewport layer. The items before and after
    it become separate document layers, so paint order is kept.
  - Each top-level sticky group becomes a sticky layer the same way: tiled like document
    content, only where its items paint, and drawn lower by the box's shift.
  - Anything else that depends on the scroll offset is painted on the main thread for each
    offset, as one viewport layer. That covers a scroll-dependent list, a fixed group nested in
    another group, a `background-attachment: fixed` layer of a box (one of the canvas is a
    fixed group of its own), unbalanced groups, more than 32
    layers, and a `mix-blend-mode` or `backdrop-filter` group in a document layer above a
    fixed, sticky or scroll layer that can pass under it (see "Backdrops across layers").
- **Tiles** are painted with a 16 px margin that is then dropped (`RASTER_MARGIN`). tiny-skia
  covers a path a little differently in the rows next to the edge of the surface it is cut at.
  With the margin no shown pixel is next to a cut, so tiles meet without seams.
  `RasterScope::canvas_offset` keeps fixed content in the viewport when a surface has a margin.
- **Compositing** draws one instanced quad per tile with `textureLoad`, texel for texel, with
  premultiplied source-over blending. Whole-pixel scroll offsets therefore give the same bytes as
  painting the frame in one piece (`Scene::reference_frame`). Layers above the bottom one can
  differ by a unit of rounding.
- **Missing tiles** are not painted by `composite`. They show the page background and are listed
  in `Composited::missing`, for the main thread to rasterize (checkerboarding).
  `Compositor::render` runs the whole pipeline on one thread.
- **Memory**: at most 256 tiles (64 MiB) by default (`set_tile_budget`). The least recently used
  tiles are evicted, never those of the frame shown. A new scene keeps the tiles its display
  list does not change (see "Damage tracking").
- **Adapter**: low power by default, which is the integrated GPU on a machine with two.
  Compositing is light work and the discrete GPU would cost battery for nothing.
  `HighPerformance` is an option, and software adapters are accepted. Device limits are the WebGL
  2 defaults, so old integrated GPUs and GL drivers work; only the texture size is taken from the
  adapter. A lost device is reported as `GpuError::DeviceLost`. Validation errors are caught with
  error scopes and returned, not panicked on.

## What step 2 does

`lode-shell --window --gpu` presents through the compositor instead of softbuffer.

- **`GpuContext::for_window`** makes the window's surface and opens an adapter that can present
  to it (the same low-power preference and software fallback). `WindowSurface` configures the
  swap chain (FIFO, so no tearing; opaque alpha where offered) and `present` draws the viewport
  straight into the swap-chain texture with `Compositor::draw_to`. Nothing is read back.
- **Formats**: the tiles hold sRGB-encoded values. The surface takes a plain 8-bit RGBA or BGRA
  format when it offers one, and the bytes go to the screen as they are. With only sRGB formats
  the compositor uses a fragment shader that decodes the tiles first, so the stored bytes are the
  same up to rounding (translucent texels then blend in linear light). `composite_in` reads any
  of the four formats back for the tests.
- **Redraws**: each redraw takes `View::paint_snapshot`. While the display list is the same `Arc`
  (`Scene::shows`), the scene and its tiles are kept: a wheel scroll of a page without sticky
  boxes or scrollbars changes only the offset, so only the tiles that scroll into view are
  rasterized, plus one tile of margin around the viewport. A new list makes a new scene.
- **Fallback**: without an adapter, or when the device or surface is lost, the window carries on
  with `View::render` through softbuffer and says so on stderr. `--events` prints the adapter and,
  on exit, the compositor's counters.

It was checked under Xvfb on lavapipe with a screenshot of a page with a fixed header, a
gradient, text and a rotated box.

## What step 3 does

The compositor runs on a thread of its own and scrolls the page there: the off-thread scrolling
of M5.

- **`CompositorThread`** owns the `Compositor` and its output (the `WindowSurface`, or frames
  sent back for tests) and raster threads of its own (one per core but one, at most four). The window thread sends it commits
  (scene, fonts, the view's offset, a scroll limit), resizes and wheel deltas. Messages are taken
  in batches, so a burst of wheel events makes one frame. Missing tiles (plus a tile of margin)
  are queued once each, those in view first, and drawn as each comes back; until then they show
  the background. A scroll drops the queued tiles it left behind, so a fast scroll does not
  rasterize the pages it passed. Once the page has scrolled, the tiles of the next viewport in
  the direction it moved are queued after those, up to the scroll limit. After two steps in the
  same direction, the thread covers up to four times the smaller of the two steps,
  at most two viewports ahead in all. The extension takes at most 16 more tiles (4 MiB)
  within the tile budget, counting resident tiles too. This skips live layers, which keep
  one offset per place. The thread drops late results for a
  previous live offset or a previous viewport size before upload. Other tiles outside the frame
  are uploaded without redrawing the window or waiting another display frame.
- **When the compositor may scroll**: `PaintSnapshot::scroll_limit` is `Some(max)` when a wheel
  outside the page's scrollable boxes can only scroll the page. That means no script listener that
  may cancel `wheel` (see below), no box the user can scroll or `<iframe>` that the compositor
  cannot locate (see "Scrollable boxes"), no viewport scroll snapping, and nothing painted for the
  current offset except the page's own scrollbar thumb (its track and a horizontal bar are a
  fixed group). Otherwise the wheel goes to the view as
  before and the compositor shows the offset the view commits.
- **Scrollable boxes**: `PaintSnapshot::wheel_regions` lists the visible padding box (document
  CSS px, clipped by the ancestors) of each box the user can scroll (`overflow: auto` or
  `scroll`) where a vertical wheel can stop: the box, or a box around it, can scroll vertically
  or keeps the wheel with `overscroll-behavior-y`. Over any other box the view passes a vertical
  wheel on to the page, and the compositor only takes vertical wheels. The thread hit-tests
  each wheel (`CompositorThread::wheel_at`) against them at its own offset. Over a box it
  hands the wheel back (`CompositorEvent::Wheel` with `taken: false`)
  and the shell gives it to the view, after the offset, so the box scrolls or chains to the page
  as before. An `<iframe>`'s visible border box is a region too when its document, which takes the
  wheel first, has something to scroll or a listener that may cancel one. A box in a sticky box the rasterizer places is lower by that box's shift (see "Sticky
  boxes"). One in a `position: fixed` box is a viewport region
  (`PaintSnapshot::viewport_wheel_regions`), which stays where it is when the page scrolls, and
  one under a transform is given by the bounds of its transformed padding box (`paint_spaces`,
  without the clips around it, which can only give the view more wheels; a drawer moved out of
  view with `translateX(-100%)` then takes none, and a viewport region out of view is left
  out). Its bars, painted after the page, are drawn
  in a fixed group of their own. A transform that cannot be painted, or more than 256 regions,
  keep all wheels on the view. Keys go to the view while a frame's document has focus.
- **Latching**: a wheel within 500 ms and 10 px of one that scrolled the page scrolls the page
  too while it can move, whatever has come under the pointer (`WHEEL_LATCH`), as in Chromium. A
  code box that passes during a long scroll does not catch it.
- **Scripts**: a `wheel` or `mousewheel` listener on a node or `window` holds the wheel back unless
  it is passive. One on an element holds back only the wheels over that element: the place of its
  box and of the boxes in it is a wheel region (`crates/lodestone/src/wheel_blockers.rs`), and a
  scrollable box in or around it is no scroll layer. One on `window`, the document, its root
  element or its body keeps all wheels on the view, as does one added since the last paint; event handlers (`onwheel`, also as a content attribute whose handler was not
  created yet) are never passive. Listeners that leave `passive` out on `window`, the document,
  its root element or its body are passive, the DOM Standard's default passive value (also for
  `touchstart` and `touchmove`). `JsContext::has_blocking_wheel_listener` and
  `blocking_wheel_nodes` answer for the
  listener store, and the page checks the document for `onwheel` attributes. Passive listeners
  still see the wheel: the shell posts it to the view after the compositor scrolled
  (`View::wheel_scrolled_at`, coalesced while the worker is busy), then the offset, so `scroll`
  events follow as for a wheel the view handled.
- **The offset**: the thread scrolls within `0..=max`, reports `CompositorEvent::Scrolled`, and
  the view adopts it with `View::scroll_page_to` (as a wheel would, without the `wheel` event).
  The shell posts it without waiting: a view busy on its worker takes it before its next
  operation. Each `Scrolled` event has a sequence number, and a commit carries the last one the
  view had adopted when it painted (`Commit::seen`). A commit that has not seen the thread's last
  scroll does not move the page back; once it has, the view leads again, wherever a script or a
  key scrolled it since.
- **Smooth wheels**: a wheel that moves in lines (`CompositorThread::smooth_wheel_at`) glides to
  its offset over 150 ms, easing out, one `Scrolled` event per step (the thread wakes every 8 ms
  while it glides). Another wheel adds to where the glide is going, an instant scroll starts from
  there, and a commit that moved the page elsewhere stops it. A touchpad's pixel deltas scroll at
  once. The shell locks a nearly vertical wheel to its axis (a sideways part of at most a quarter
  of the vertical one is dropped, as browsers rail a gesture), so a touchpad's slightly crooked
  strokes still scroll on the compositor. A more sideways wheel goes to the thread too
  (`CompositorThread::wheel`, with `dx`): it scrolls a scroll layer under the pointer (see
  "Scrollable boxes") and hands every other one to the view, since the page does not scroll
  sideways on the compositor.
- **Scroll keys**: `PaintSnapshot::key_page` is `Some(page)` when the page scrolls on the
  compositor, the keys would scroll only the page (nothing has focus, or what has it is no
  `<summary>` or editable element and is in no box the user can scroll vertically, a link
  focused by a click, say: `Page::keys_reach`), the document is not in design mode and no
  script listener may
  cancel `keydown` or `keypress` (as for `wheel`, with the `onkeydown` and `onkeypress`
  attributes). The shell then sends ArrowUp and ArrowDown (40 px), PageUp, PageDown and Space
  (`page`, 90% of the viewport), Home and End to the thread as glides
  (`CompositorThread::smooth_scroll_by`), and the view never sees them. A view on its worker may
  not have painted the input the window posted last (a click that focused a field): the shell
  counts the inputs it posts, and the commit carries the count the view had taken, so keys go to
  the thread only when the two agree. With such an element focused in a box the user scrolls,
  `PaintSnapshot::key_box` names the innermost box's scroll layer and its `page` (90% of the
  box) when every box around the element that the keys would scroll is a scroll layer
  (`Page::compositor_key_box`; a focused link or `tabindex` element no longer keeps its box off
  the compositor, only a control or editable element does, for its caret). The shell sends the
  keys to `CompositorThread::key_scroll_box`: the first box from it outwards that can move
  glides (as a smooth wheel over it would; what it cannot take is dropped) and past their ends
  the page glides; Home and End move only that box. With a frame's document focused (an
  element of it or the document a press focused), the keys go to the innermost of its boxes
  around the element, else to the frame's own scroll layer, by the same rules in that document
  (`FrameDoc::compositor_key_box`; a listener of the frame's own context that may cancel
  `keydown` or `keypress` keeps them on the view, since the frame's context gets its keys).
  A focused form control lets through the keys it does not take: `PaintSnapshot::keys_taken`
  lists the rest (`forms::taken_keys`: a text field's arrows, Space, Home and End, a slider's
  arrows, PageUp, PageDown, Home and End, a drop-down's arrows, a check box's or button's
  Space; a read-only field counts as an editable one), the shell sends those to the view
  (`KeyScroll::taken_by`) and the others to the thread as above, so PageDown in a text field
  glides the page there; a control focused in a frame takes the same keys and lets the rest
  through to the frame's scroll layer (`Page::keys_taken`).
- **Script glides**: with `View::set_compositor_glides` on (the shell turns it on with the GPU
  compositor), a smooth scroll of the page that script asks for while the page may scroll on
  the compositor is not animated by the view: `PaintSnapshot::glide` carries a count and the
  target, the shell sends a new count to `CompositorThread::glide_to` (or
  `CompositorHandle::glide_to` from the view's worker), and the thread glides there as for a
  scroll key. The view keeps the motion as handed (`smooth::Motion::handed`): it adopts the
  thread's offsets through `View::scroll_page_to`, which no longer cancels it, and drops it
  once the offset is within a pixel of the target, so `scrollend` fires once, there; after a
  second without getting there (a wheel took the page elsewhere) it lets it go. A smooth
  scroll of a box that is a scroll layer of the last paint goes the same way, one box at a
  time: `PaintSnapshot::box_glide` carries a count, the layer's node and the target, the shell
  sends it to `CompositorThread::glide_box_to`, and the view adopts the offsets through
  `View::scroll_layer_to`. A box is not handed over when the glide moves it along an axis the
  user cannot scroll (the layer's range is 0 there). If the offsets have not moved half a
  second after the handover (the scene had no layer for the box), or the next paint no longer
  allows it, the view performs the glide itself. (A frame's scripts cannot scroll yet.)
- **The scrollbar thumb**: the shell's overlay scrollbars would make every long page depend on
  the offset. When the viewport's bar (the last one painted) is unclipped and has a transparent
  track, `PaintSnapshot::thumb` names its items and how far it moves per pixel of scroll. The
  bars of scrollable boxes do not depend on the page's offset and stay in the document layer.
  `Scene::with_thumb` makes it a `Thumb` layer, painted once at the scene's offset in the
  columns it covers, and drawn moved by `round(ratio * scroll)`. The view still patches its bar
  into a new list when it adopts an offset; `Scene::shows_page` keeps the scene (and its tiles)
  when only the thumb differs, at the cost of comparing the items.

- **The view's worker**: the shell runs the view on a worker thread. The window thread posts
  operations (input, resizes, history, the adopted offset) to an unbounded queue and never waits
  for them. The worker takes them in batches, then pumps the view, commits its paint snapshot to
  the compositor itself (through a `CompositorHandle` and the shell's `Committer`, which keeps
  the scene, the scroll limit and the scale behind a mutex) and reports the title, view events,
  the next wakeup and the scale to the window thread. Pointer moves that queue up while a script
  runs are coalesced to the last one. So a script that runs for most of a second blocks neither
  the window nor the wheels the compositor scrolls, and the frame it paints afterwards keeps the
  offset the thread scrolled to meanwhile (`Commit::seen`).

It was checked under Xvfb on lavapipe with wheel events sent through XTest: on a long page with
the overlay scrollbar, all the scrolling ran on the compositor thread, and on a page with a
passive `wheel` listener too, the listener logging each wheel with the offset it came at.

On a page whose `setTimeout` callback stays busy for 900 ms, wheels sent during it scrolled the
page on the compositor thread at once, and the background the callback set afterwards appeared
at the scrolled offset.

Limits: input that is not a compositor scroll (keys, wheels over scrollable boxes, clicks) waits
for the worker, as it must: it can change what the page shows. Keys with focus or key listeners, scrollbar
dragging, script-driven smooth scrolling (`scroll-behavior`) and horizontal scrolling go through
the view. Each view scroll that
patches the scrollbar copies the display list while the compositor holds it.

## Sticky boxes

A sticky box moves with the scroll offset, so a page with one used to be painted on the main
thread for every offset. Now the rasterizer places most of them, and the compositor draws them.

- **Layout** (`lode_layout::viewport_for_compositor`): a sticky box whose scrollport is the
  viewport and that has a `top` or `bottom` inset keeps its place in flow vertically. Its
  vertical offset is a function of the scroll offset, `StickyShift::at`: the scroll plus the
  `top` inset at least, the scroll plus the room left above the `bottom` inset at most, limited
  by the containing block. Horizontal offsets and sticky boxes in scroll containers (which do not
  follow the page) are applied as before. `compositor_sticky` says when the tree can be painted
  this way: not for a sticky box inside a transformed or filtered box (one in a box fixed to the
  viewport does not move at all), nested more than
  `MAX_STICKY_DEPTH` (4) deep, the root or an element with several boxes. A sticky box inside
  another moves with it: its shift holds the outer boxes' steps too (`StickyShift::outer`), and
  its offset is its own step at the scroll less what they moved, added to theirs. The layout also takes a test for boxes the
  embedder places by the tree apart from the box's paint; Lodestone names none. A scrollable
  box or an `<iframe>` inside one moves with it: its document is in the box's paint, its bars
  are painted in a sticky group of their own with the box's shift and hit lower by it, and its
  wheel region comes with the shift (`PaintSnapshot::sticky_wheel_regions`,
  `Commit::sticky_wheel_regions`), which the compositor thread applies at its own offset. The
  tree keeps the contents of every `content-visibility: auto` box (`viewport_for_paint` leaves
  out those far from the viewport): skipping them only saves paint, since they are laid out all
  the same, so the list holds at every offset.
- **Paint**: `lode_paint::build_display_list_with_sticky` wraps each such box in
  `PushSticky { shift }` / `PopSticky`. The rasterizer draws the group lower by the shift for the
  viewport's offset, rounded to whole device pixels per level (`sticky_shift_px`), and the hit map
  moves the point up by it. A group inside another applies only its own step there, since the
  outer group has moved it already. The list is then right at every vertical offset: the view does not paint again
  when it scrolls (`View::paint_snapshot` keeps the same `Arc`), and the CPU frame is unchanged.
  A text field's caret is placed by the tree after the list; in such a box it is painted in a
  sticky group with the box's shift (`Page::sticky_of`). The view paints the old way while an
  editing host has focus (its caret can be anywhere in it) and in design mode.
- **Compositing**: the plan makes a top-level sticky group a `Sticky` layer without its push and
  pop. Its tiles are painted at the box's place in flow, only within the rectangle its items paint
  in (`lode_paint::paint_bounds`), and drawn lower by `Scene::layer_shift`. A sticky group inside
  a sticky layer splits it into the outer box's items before it, the inner group and the outer
  box's items after it; each is a sticky layer, drawn lower by the shifts of every group it is in
  (`Layer::stickies`), so it matches the rasterizer's rounding per level. A frosted sticky layer
  with sticky groups inside paints on the main thread. A sticky group inside another kind of
  group falls back to the main thread (`MainThreadReason::NestedSticky`), except inside
  clips that span every row (`overflow-x: clip`, often used so that sticky boxes keep working):
  a layer cut out of clip groups is drawn in them again (`Layer::opens`,
  `RasterScope::opens`). Fixed groups inside clips are layers the same way.

On a corpus of 100 pages saved from popular sites, 66 scrolled on the compositor before this (all
34 others were held back by sticky boxes or `content-visibility: auto`), and 94 did at 1280 px
wide. The other 6 were one site whose buttons have a `backdrop-filter` in a document layer
above its sticky sidebar (`MainThreadReason::BlendAcrossLayers`); they scroll on the compositor
since the backdrops across layers below. Much of the gain after the first sticky layers came from
one change: a box that neither it nor a box around it can scroll vertically (a navigation bar
that fits, a strip that scrolls sideways) is
not a wheel region, since the view passes a vertical wheel over it on to the page, so it no
longer holds back a fixed header or a sticky box around it. Nor is a box nothing in which the
pointer can hit (`visibility: hidden` or `pointer-events: none` throughout, like a Bootstrap
off-canvas menu), or a fixed box's region outside the viewport (a menu slid off to the side):
on a phone-sized viewport that left no wheel region on the corpus pages that had one.

## Backdrops across layers

A `mix-blend-mode` (other than `normal`) or `backdrop-filter` group reads what is painted behind
it. In the bottom layer that is all in its own tiles; in a document layer above a fixed, sticky
or scroll layer, part of it is in the layers below. The planner records the bounds of each such
group of a document layer (`Layer::backdrop`; not the groups inside another offscreen group,
which read that group's surface) and checks that no layer below that moves on its own can paint
there at any offset: a fixed layer reaches every row and anything right of its place in the
viewport, a sticky layer its column as far as its shift goes, a scroll layer its scrollport. Then what is behind
the group is only the document layers below, which do not move relative to it. A tile of the
layer that meets one of the rectangles is painted over those layers (`Scene::raster`,
`lode_paint::rasterize_layer_over`): inside the rectangles it holds the whole page up to the
layer, opaque, as one frame would paint it, and elsewhere only the layer. Damage in a document
layer below reaches the tiles of the layer above where it meets the rectangles
(`Scene::damage_from`). A scrollable box with such a group in it is painted as content, and the
view scrolls it. A group inside a transform, or in a fixed or sticky layer,
and a page where a moving layer can pass under a group of a document layer, are still painted
on the main thread; so is a page with motion layers (`Scene::with_motion` leaves it alone). A
blurring backdrop is read within its tile's surface, margin included, as for one in the bottom
layer, so a blur can differ slightly where it crosses a tile edge.

**Live layers.** A frosted header is the common case the other way round: the backdrop group is
inside the fixed or sticky layer, and the page scrolls under it. Such a layer (not isolated by
another offscreen group, not in a scroll layer) is marked `Layer::live`. Its tiles are in
viewport space, as for a viewport layer, and keyed by the scroll offset they were painted at
(`TileKey::at`): each holds everything up to the end of the layer at that offset
(`Scene::raster_live`), opaque inside the layer's place (`Scene::live_rect`) and transparent
outside it, so the document layers below show through there. The thread paints a live layer as
one unit, like a viewport layer, so the frame for an offset is never half old and half new.
While the tiles for a new offset are painted, the newest tiles of the same place stand in, so
the header lags the scroll by a frame or two rather than leaving holes; `Compositor::upload`
drops the older offsets of a place when a new tile arrives. Any change to the display list
repaints a live layer whole.

## Scrollable boxes

A box the user scrolls (`overflow: auto` or `scroll`) used to hand every wheel over it to the
view: the view moved the box's content, painted the page again and committed a new list. Now
the compositor thread scrolls most of them itself.

- **Which boxes** (`Page::scroll_layers`): a box the user can scroll vertically or sideways (a
  carousel) that can move, without scroll snapping or a `background-attachment: local` layer, and
  with nothing inside that is placed by the tree apart from its paint: a box with a bar (with
  scrollbars on) in more than four scrollable boxes or in a box that clips between two of them,
  one that keeps a wheel it cannot use (`overscroll-behavior` with nothing to
  scroll), one the user can scroll that is not such a box itself (the view takes its wheels), an
  `<iframe>`, the focused element (its caret), a sticky box (placed for the box's offset) or,
  when the page is painted for its offset, a `content-visibility: auto` box. A box inside such a box is one too, and moves with it (see
  "Boxes inside boxes"); one with nothing to scroll, such as a code block that fits, is content
  like any other. Not while an editing host has focus or in design mode. Others are painted
  scrolled, as before. With scrollbars on, the bars of a box inside scroll layers are painted
  in their scroll groups after the page (`Bar::scrolls`, `Page::bar_scrolls`), cut to the
  clips between them, so the thread moves them with the content; the view moves the pointer
  into the same coordinates to hit them. A layer of the outer box's content above an inner
  box's (its runs, those bars) takes a wheel only where it paints.
- **Paint**: the tree leaves these boxes unscrolled (`lode_layout::apply_scroll` without them)
  and `lode_paint::build_display_list_with_layers` puts each run of their content (the block
  backgrounds, the inline content, each positioned descendant) in a `PushScroll` / `PopScroll`
  group right inside the box's overflow clip. The group carries a `ScrollLayer`: the element,
  its offset, its scrollport, its range on each axis the user can scroll (`max_x`, `max_y`) and
  whether a vertical wheel at its end chains to the page. The
  rasterizer moves the group up by the offset (whole device pixels) and the hit map moves the
  point down by it, so the CPU frame and hit testing are unchanged. Its damage is the
  scrollport; `DisplayIndex` visits its items always (a compositor paints them outside the
  scrollport).
- **Compositing**: the plan makes a scroll group with only rectangle clips around it a `Scroll`
  layer without its push and pop. Its tiles are of the unscrolled content (only where it
  paints), so they hold at every offset; it is drawn up by the box's offset and cut to the
  scrollport within the clips around it (`Scene::scroll_clip`, a scissor rectangle). A scroll
  group anywhere else (in an opacity group) is content like any other.
- **Rounded boxes**: a box with rounded corners clips its content with a clip path, so the plan
  also makes a scroll group inside clip paths a layer when its mask fits (`plan::plan_at`: the
  scrollport at most `MAX_MASK`, 2048 device px, on a side). `Scene::scroll_mask` paints the
  clips' coverage over the scissor rectangle with the CPU rasterizer (a white rectangle in the
  same groups), and `Compositor::prepare_masks` uploads it once per scene (a mask of the same
  clips at the same place is taken over). Every tile is drawn through a mask (bind group 1, a
  1 x 1 opaque one for the others): the shader multiplies the texel by the mask's alpha at the
  pixel. The clip path is an offscreen group on the CPU too (the content flattened, then
  multiplied by the coverage), so the frames agree within one level.
  A new list for another offset, on either axis, keeps the layer's tiles (`Scene::damage_from`
  compares the groups without their offsets). A page with more scroll groups than the 32 layers
  hold keeps the biggest containers (by scrollport area) that fit as layers, every group of
  each, and paints the others' groups as content at their offsets (`plan::plan_at`): the view
  scrolls those, as their wheel regions say. Three phone-sized corpus pages (15 groups of one
  sidebar, or over a hundred small code boxes) no longer go to the main thread for it.
- **Boxes inside boxes**: a scroll group inside a scroll layer's group is a layer too
  (`Layer::scrolls` lists the groups around it, its own last). The outer box's content around
  it becomes scroll layers before and after it (the one after starts inside the inner box's
  clip, which it pops; `Layer::opens` past its own group are painted with it). Its tiles are of
  the content with every box unscrolled; it is drawn up by the sum of the offsets, and each
  clip around it moves with the boxes it is inside (`Scene::scroll_clip_at`); a rounded inner
  box's mask moves with the outer box (`Scene::mask_shift`; the clip paths must all move with
  the same box). An inner group the compositor cannot cut out (in an opacity group, say) would
  take the outer box's wheels, so the plan paints the outer box as content then
  (`plan_prefix` returns the boxes to demote). A wheel goes to the topmost layer whose clip
  holds the point, but an outer box's layer above an inner box's takes it only where it paints
  (`Scene::paints`); a box at its end hands the wheel to the box around it, on the thread, and
  past the outermost one to the page or the view as before. An inner box's wheel region is the
  outermost layer's around it (it holds the inner box wherever it is scrolled). The hit list
  keeps a scroll group that paints nothing when a box inside can be hit (an empty wrapper used
  to drop the hits of everything in it).
- **Frames**: an `<iframe>` whose document can scroll is a scroll layer too
  (`FrameSet::scroll_layer`): a local document with no snapping, no listener that may cancel a
  wheel, no `fixed` background, fixed boxes only when it does not scroll sideways (they are painted
  in sticky groups that follow the scroll, `lode_paint::frame_fixed`), no
  `content-visibility: auto` box and only sticky boxes the compositor can move (below), whose boxes and frames that take wheels can each be a scroll
  layer inside it (`FrameDoc::inner_layers`: no box keeps a wheel it cannot use, has a `local`
  background, holds the focused element or scrolls around a frame, with scrollbars on every
  box's bars can follow its groups, `BarTree::bars_follow`, and every frame that may take a
  wheel, `FrameDoc::may_take_wheels`, is a scroll layer itself, by the same rule), in no box of the page that takes wheels (the thread
  passes what the frame does not take on to the page). With scrollbars on, the frame's own
  bars are the last items of its list (`FrameContent::overlay`): `push_frame` paints them
  after the frame's scroll group, where the frame's offset puts them, so they stay in place
  while the thread scrolls the document and the view paints them again when it adopts the
  offset; its boxes' bars are painted in the groups around them as the page's are
  (`BarTree::bar_scrolls` over the frame's tree), and the frame's bar hit test moves the
  point into their coordinates (`Bar::moved`). Those boxes are painted
  unscrolled in scroll groups of their own inside the frame's (`FrameSet::set_layers`, after
  the page chose its layers, down through the frames inside), named by aliases
  (`NodeId::alias`, from one counter for every document) that stay with them, and
  `View::scroll_layer_to` with an alias scrolls the box or the nested frame's document
  (`FrameSet::scroll_inner_to`, at any depth; the documents around it paint again). A
  document with such groups is moved to its place item by item (`translated_item`) rather than
  in a translate group, which a scroll layer cannot be inside; one with an item that cannot be
  moved (a clip path, a mask) keeps the group, and the compositor paints it as content.
- **Sticky boxes in scroll groups**: a frame's document with viewport-sticky boxes is painted
  as on the page (`viewport_for_compositor`: sticky groups at their place in flow) when it is a
  scroll layer (`FrameDoc::sticky_layers`: none around a nested frame, a scroll container or
  the focused element, none placed sideways while the document scrolls sideways). A sticky box
  whose scrollport is a scroll layer's container, on the page or in a frame, is painted the
  same way (`viewport_for_compositor_in`): its `StickyShift` is taken at the container's
  offset, from the container's unscrolled padding box. `Page::scroll_layers` and
  `FrameDoc::inner_layers` keep a container off the compositor only for the sticky boxes in it
  that cannot be moved so (`scroller_stickies`: in a transformed, filtered or fixed box below
  it, nested too deep, placed sideways in a box that scrolls sideways, or around a container,
  whose bars and wheel regions are placed for the page's offset). The rasterizer and the hit map place a sticky group inside
  a scroll group for that group's offset, less what the sticky groups around it inside it
  moved (`sticky_base`), not the page's. The plan cuts such a group out
  of its scroll layer as a scroll layer of its own whose `stickies` name it: the compositor
  moves it by the box's offset less the group's shift for that offset (`box_sticky_shift`).
  Only translations, clips that span every row and sticky groups may be open between the
  scroll group and the sticky group (the frame's document sits in a translation); a sticky
  group in a scroll group that is content stays content. Layer ranges may now start and end
  inside translations: `RasterScope::opens` applies a translating `PushTransform` as it does
  clips, and `Scene::whole_items` closes it.
  `push_frame` paints its document unscrolled in a `PushScroll` group right inside the content
  box's clip, with the content box as the port and the document's scroll offset and range, and
  `View::scroll_layer_to` with the iframe element scrolls the frame's document. The frame's
  wheel region stays, but the thread takes a wheel over a scroll layer first. Other frames go
  to the view as before.
- **The thread**: a wheel over a scroll layer's clip (`Scene::scroll_layer_at`: the topmost,
  unless a fixed or sticky layer above it paints there, or document content painted over the
  box does: `Scene::covers`, from `lode_paint::paint_rects_in` of the document layers above,
  such as a menu or the box's own bar) scrolls the box within its range on both axes at
  once and reports `CompositorEvent::BoxScrolled` with both offsets (same `seq` count as page
  scrolls). Tiles are fetched ahead sideways too for a box that scrolls sideways, and a box
  in the margin around the viewport gets its tiles like the document there
  (`Scene::tiles_for_boxes`), so a box the page scrolls into view is ready. The box
  keeps that offset (`Compositor::set_box_scroll`) until a commit says the view has seen it.
  A wheel that moves in lines glides the box as it glides the page (over `SMOOTH_SCROLL`, a
  `BoxScrolled` for each step; another wheel adds to where it is going, an instant one starts
  from there, a wheel over another box ends the glide at its goal, and a commit that shows the
  view moved the box elsewhere stops it). At its end a vertical wheel goes on as if there were no
  layer: the box is still a wheel region, so the view takes it and chains it on (or keeps it for
  `overscroll-behavior`); a sideways one goes to the view. The shell adopts the offset with
  `View::scroll_layer_to(node, x, y)`, which paints again: the box's bar moves, and the layer's
  tiles stay.
- **Checks**: lode-gpu tests scroll a box on the thread and compare the frame with the view's after
  it adopted the offset (exactly), scroll a rounded box through its mask (within one level), glide a
  box step by step, keep the layer's tiles through three offsets, scroll and glide a carousel
  sideways (and keep its tiles when the view moved it), and plan scroll groups. A lodestone test
  checks the frame and hits of a box painted this way (a solid colour and a gradient, which the
  rasterizer places in two ways) and the boxes that stay scrolled by the tree. Of the 100 corpus
  pages at 800 x 600, 18 have scroll layers (code blocks that scroll sideways), and none hands a
  wheel to the view but a sideways one over the page (the 5 Python pages keep a region for a
  sidebar off screen). Code blocks far down a page used to overflow by an `f32` rounding error
  (0.0001 px): the view scrolled such a box by that much and swallowed a wheel step, on the CPU
  path too, and under Xvfb 2 to 10 wheels per page went to the view. A scroll container now
  ignores overflow under 1/64 px (`lode_layout::MIN_OVERFLOW`, the fixed-point layout unit of
  other engines), and none does. Scrolling 8 of them under Xvfb (55 wheel steps each) made 15 frames with a
  hole in all, against 34 while a box below the fold got no tiles until it showed and the
  thumb vanished at each commit; all but one are the first frames, before any tile is painted.
  Tests check that such a box needs no new tile and that the old thumb stands in. Under Xvfb a box of a
  page in `lode-shell --window --gpu` scrolled on the thread with no wheel handed to the view, and
  its bar followed. A carousel scrolled sideways there with ten wheel steps, 1 of 59 frames with a
  hole (36 of 59 while a sideways offset still dropped the layer's tiles).

Limits: the thread does not snap a box. Of a diagonal wheel that moves a box on one axis only,
the vertical part goes on to the boxes around it and the page (a diagonal stroke over a carousel
scrolls both) but a sideways part is dropped; a sideways wheel at a box's end goes to the view.
A box inside a transform or another offscreen group in a scroll layer and a rounded one with a
scrollport over 2048 device px still hand their wheels to the view.

## Damage tracking

A new display list (a script changed the DOM, an image loaded, a `:hover` style) makes a new
scene. `Compositor::set_scene` keeps the old scene's tiles that the new list paints the same.

- **What changed**: `lode_paint::damage` compares the items of a layer in the old and the new
  list. Lists of the same length are compared item by item. Otherwise the items between the
  common prefix and suffix count as changed. The damage is a set of rectangles
  (`DamageRect`): vertically the extents the rasterizer culls against (`DisplayIndex`),
  horizontally conservative ones (the rasterizer does not cull on that axis, so text gets a font
  size on either side beyond its advance). An item paints nothing outside them, so a pixel
  outside every rectangle is painted the same in both lists. Rectangles that touch merge; past
  256 they widen to full rows, and past 256 rows everything is damaged.
- **Groups**: a change inside a transform, filter or fixed group counts as the whole group's
  bounds. A changed group push or pop (an opacity, a clip) counts as everything the group holds.
  A list with a backdrop filter, unbalanced groups or an unknown extent damages everything.
- **Which tiles**: `Scene::damage_from` maps the rectangles to device pixels, with two pixels of
  slack, for each document, sticky and scroll layer of two compositor-scrolled scenes. The
  scenes must have the same scale, page background and layer kinds. A layer is compared as
  whole groups: the clips it starts inside go before its items and a `PopClip` after them for
  each clip it leaves open (the layers next to a scroll or sticky layer start and end inside
  the clips around it; cut there, every change damaged the whole layer). Tiles that miss every
  rectangle are kept. A fixed layer or the thumb, painted whole for the viewport, keeps its
  tiles only when nothing about it changed; main-thread scenes are painted again.
  `CompositorStats::tiles_kept` counts the kept tiles.
- **Tiles under way**: a tile still being rasterized for an earlier scene when a new one came
  is uploaded if none of the changes since touched it (`Compositor::upload` keeps the damage of
  the last eight scenes; `CompositorStats::tiles_carried`).
- **Stand-ins**: a changed tile of a layer that is still there is kept aside and drawn where the
  new scene does not have its tile yet, until that arrives (`CompositorStats::tiles_stale`;
  `Drawn::holes` counts the tiles a frame left empty). A box's bar that moves with every step of
  a glide shows a frame late instead of disappearing. The thumb of a scene painted at another
  offset stands in too when it moves as far per pixel of scroll (the same thumb size): it is
  drawn where the old scene would draw it (`Scene::thumb_shift_from`), so the bar does not
  vanish for a frame each time the view commits while the thread scrolls. Under Xvfb, gliding a box in
  `lode-shell --window --gpu` left a hole in 1 of 121 frames (the first), where it had left
  one in 65 of 105.
- **Tests**: a property test in `lode-paint` makes random edits to random lists (the display
  index test's generator) and checks that no pixel outside the damage changes (narrowing the
  text extents makes it fail). The lode-gpu tests recolour one paragraph of a long page from a
  script (16 of 18 tiles kept) and a box at the right edge of a row (only its tile is painted
  again), and the frames match the new scene's reference frame exactly. They also upload tiles
  rasterized two lists back (those neither change touched are taken), draw the old tiles until
  the new ones arrive, and plan the damage of layers inside a scroll layer's clips and of fixed
  layers.

Limits: a list whose length changed and that differs near both ends damages everything between.
Text damages a font size beyond its advance on either side.

## Tests

`crates/lode-gpu/tests/compositor.rs` runs on whatever adapter the machine has. CI has no GPU and
installs Mesa's lavapipe (`mesa-vulkan-drivers`). Without an adapter the tests fail with a hint
rather than skip. Each frame is compared with the scene's reference frame, and with
`View::render` except within 3 px of the frame's edge (the CPU frame cuts glyphs there).

A few pixels may differ on the edges of transformed content. tiny-skia composites a transformed
surface without anti-aliasing. When that surface sticks out of the target, tiny-skia clips its
edges with rounding, so the CPU frame itself depends on the target size: the same pixel of a
rotated box differs between a 240 and a 250 pixel tall frame at the same scroll offset. A later
`lode-paint` fix should make transform groups independent of the target size.

## Scrolling at display rate (the M5 exit check)

COMPETITIVE_ENGINE_PLAN.md sets M5's exit test as scrolling at display rate on the corpus while
script runs. `scrolling_the_corpus_at_display_rate` in `crates/lode-gpu/tests/compositor.rs`
(ignored; it needs `LODE_SITES`, the unzipped `tests/sites/pages.zip`) measures it. It loads
each page with scripts on, commits it to a compositor thread once, and then never pumps the
view again, as if a script held the main thread throughout. Every 1/60 s it sends a wheel of
100 CSS px over the middle of the viewport, up to 40 wheels or the end of the page. It reports
whether the thread took every wheel, how long each frame took to come back, and how many frames
had tiles still missing. The current report counts a hole only when no earlier tile can
stand in. A separate TILE line records pending tiles, including those with a stand-in, and
how far behind schedule the wheel was sent. Timing and coverage are independent measures.
For a separate stress test, set `LODE_SCROLL_BURST=4` to combine four wheel deltas on every
eighth frame (allowed range 1–8, default 1). Keep stress results separate from the exit test.

**The size of the second row, found on December 24:** until then the test took `390x844@3` as
device px, so every row below for that size is a page 130 CSS px wide in a frame of 390 × 844
device px, not a phone's. A phone's frame is 1170 × 2532 device px, nine times as many. The test now
takes CSS px. The 1280 × 800 rows are right; the phone size has to be measured again on a GPU.

Results on December 21, 2026, from a 4-core cloud machine with no GPU: wgpu on Mesa's lavapipe,
which runs the GPU's work on the same cores as the raster threads, plus a read-back of every
frame. Release build.

| Viewport | Pages the thread scrolls | Frames within 1/60 s | p50 / p95 frame | Frames with holes | Composite and read-back alone |
|---|---|---|---|---|---|
| 1280 × 800 @1 | 91 of 91 (9 fit the viewport) | 1283 of 1993 (64%) | 13.4 / 33.5 ms | 7 | 11.1 ms median |
| 390 × 844 @3 | 100 of 100 | 2986 of 3621 (82%) | 7.0 / 42.9 ms | 157 | 5.1 ms median |

Every page that has somewhere to scroll scrolls on the compositor thread at both sizes, while
its main thread never runs: no page falls back to the main thread or hands a wheel in the
middle of the viewport back to the view. On this machine the frame time is bounded by
lavapipe. Compositing and reading back one 1280 × 800 frame alone takes about 11 ms of the
16.7 ms, and the raster threads compete with it for the same four cores. The frames over 1/60 s
are those. A hardware GPU composites the same frame in well under a millisecond without the
read-back, so this measurement does not show display rate on real hardware (see "On a
hardware GPU" below). Holes are the other limit: a wheel every frame at 3× is 18,000 device px a second,
more than four cores rasterize. Fetching a viewport ahead in the direction of the scroll and
not redrawing for tiles out of view cut the frames with holes at 3× from 672 to 157 and the
p95 frame from 48.5 to 42.9 ms (at 1× from 48.6 to 33.5 ms).

### On a hardware GPU

Results on December 21, 2026, from a laptop with an integrated GPU: Intel Core i5-1335U
(12 threads), Intel Graphics (RPL-U) through Vulkan on Mesa 26.2.4, on battery with the
balanced power profile. Release build of 158612f1, the same corpus and the same test.

| Viewport | Pages the thread scrolls | Pages at display rate | Frames within 1/60 s | p50 / p95 frame | Frames with holes | Composite and read-back alone |
|---|---|---|---|---|---|---|
| 1280 × 800 @1 | 98 of 98 (2 fit the viewport) | 62 of 98 | 2568 of 2604 (98.6%) | 4.8 / 6.6 ms | 0 | 4.0 ms median |
| 390 × 844 @3 | 100 of 100 | 12 of 100 | 3635 of 3734 (97.3%) | 3.0 / 5.3 ms | 0 | 1.9 ms median |

The frame time is not the limit: the p95 frame is a third of the 16.7 ms, and no frame has
holes at either size. But the exit check counts a page only when every one of its frames
arrives within 1/60 s, and most pages had exactly one late frame (36 pages at 1×; 77 pages
with one and 11 with two at 3×), at the same wheel on every page: the 3rd or 5th at 1×
(17 to 24 ms), the 9th or 31st at 3× (17 to 40 ms; the 31st on 86 of the 100 pages).

The cause was GPU memory. wgpu suballocates the tile textures from blocks of device memory,
and the device asked for `MemoryHints::MemoryUsage`, whose blocks start at 8 MiB and double
as they fill. Mesa's Intel driver binds and clears a new block at the first submit that uses
it, and that `queue.submit` took 12 to 30 ms instead of under 1 ms: the late frame. The tile
count at which a block fills is the same on every page (past 64 tiles at 1×, about 176 at 3×),
hence the same wheel. It was neither tile eviction (with a budget of 4096 tiles the 31st wheel
at 3× was just as late) nor the texture writes queued since the last frame (7 tiles, as in
frames on time). `MemoryHints::Performance` starts with a block of 128 MiB, which holds the
tile budget (256 tiles of 256 KiB) and the frame target at 3×, and is made before the first
frame. A first block of 64 MiB was not enough: at 3× it filled at the 36th wheel, and the next
one cost up to 60 ms.

With `Performance`, two runs on the same machine, still on battery:

| Viewport | Pages at display rate | Frames within 1/60 s | p50 / p95 frame | Slowest frame per page, p95 | Frames with holes |
|---|---|---|---|---|---|
| 1280 × 800 @1 | 98 of 98, both runs | 2604 of 2604 | 5.0 / 7.6 ms | 10.0 and 10.3 ms | 0 |
| 390 × 844 @3 | 100 of 100, both runs | 3734 of 3734 | 3.2 / 5.5 ms | 8.5 and 8.1 ms | 0 |

M5's exit check, scrolling at display rate on the corpus while script runs, is met on this
machine. The price is device memory: the first block is 128 MiB, which on an integrated GPU
comes out of system memory.

## Next steps

1. **More off-thread scrolling**: scroll snapping on the thread (the page, boxes and frames
   that snap still go to the view; the thread would need each layer's snap positions).
2. **The remaining sticky boxes** (in transformed boxes, which need layers with a transform,
   and nesting deeper than four) on the compositor, and horizontal scrolling there.
3. **Backdrops over moving layers**: frosted fixed and sticky layers are live layers (see
   "Backdrops across layers"). Still on the main thread: a backdrop group in a document layer
   that a fixed, sticky or scroll layer can pass under, and one inside a scroll layer or a
   transform. Blending on the GPU would cover both and drop the per-offset paints.
4. **General GPU rasterization** beyond solid rectangles in the display list (the Vello question in COMPETITIVE_ENGINE_PLAN.md),
   checked against tiny-skia with the same reference frames.

## Transform, opacity and filter animation

The paint snapshot marks complete, isolated groups. The shell passes these to
`Scene::with_motion`. Each accepted group splits its document layer at paint-order
boundaries. Rasterization draws the contents without the outer transform, filter and opacity.
The compositor thread wakes on frame ticks while the copied timeline advances. It
samples the same easing and property tracks as the view, then sends a matrix and
premultiplied opacity per tile to the GPU. The transform uses the CSS origin, device
scale and viewport offset. The thread needs no document access or new commit to move
or fade those tiles. The view still pumps events, style, layout and hit testing and
can replace the scene when content changes.

A scene considers up to 32 groups within the existing layer ceiling and spends at
most 64 tiles on them. Bounds beyond 16,777,216 device pixels, nested or clipped
groups, fixed or sticky descendants, backdrop effects, script-controlled transitions
and tracks that also change layout or paint stay on the regular path. The GPU
composites rasterized surfaces. A transformed surface can sample edges differently
from a fresh CPU raster. The GPU evaluates up to two pointwise filter primitives per promoted layer.
The shader uses the same RGB coefficients as the CPU renderer. Intercepts
multiply alpha and the intermediate RGB channels clamp to premultiplied
8-bit values before the second primitive. Filter opacity scales layer alpha.
Every endpoint, including implicit bases and future keyframes, must fit.
Spatial filters (blur and drop-shadow), longer lists, masks and clip paths
use the document renderer. Shorter lists interpolate against identity functions.
Mismatched functions require a discrete change. The instance buffer uses
160 bytes per tile, including six four-component filter rows.

## Solid rectangle rasterization

Both the threaded compositor and `Compositor::render` prepare eligible
document tiles as instance data. The GPU clears the target and draws the
rectangles in paint order with premultiplied source-over blending. The workers
intersect rectangular clips and emit tile-local bounds. The device writes the
same cached RGBA8 texture that a CPU tile would occupy. The scene generation,
damage, eviction and reuse rules apply to both. `tiles_rasterized_on_gpu`
counts direct writes within `tiles_uploaded`.

The direct path considers at most 1,024 display items per layer and accepts
32 nested clips and 128 visible fills per tile including the canvas. Each
instance uses 32 bytes. Device coordinates must be integral and within
±4,194,304 pixels, including the tile origin. Non-document layers, open
ancestor clips, live backdrops, fractional edges, unsupported primitives and
excess work fall back as a whole tile. `Scene::raster` and `reference_frame`
retain the independent tiny-skia path for comparison.
