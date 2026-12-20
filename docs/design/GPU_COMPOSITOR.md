# GPU compositor (`lode-gpu`)

Status: steps 1 and 2 implemented (December 2026). Decision D13; phase E; milestone M5 ("GPU
compositing with off-thread scrolling").

## What step 1 does

Painting stays on the CPU. `lode-paint` (tiny-skia) remains the only rasterizer, as D13 keeps
it as the reference. The page is cut into 256 × 256 device-pixel tiles, each painted once and
uploaded as a texture. The GPU only places the tiles. Scrolling moves the tiles already uploaded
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
  offset, and whether the list depends on the scroll offset. Sticky boxes and scrollbars are
  placed in the list for the current offset. Lodestone itself does not depend on wgpu.
- **The plan** (`lode_gpu::plan`) splits the list into layers:
  - Document content is tiled in document space and moved by the scroll offset.
  - Each top-level `position: fixed` group becomes a viewport layer. The items before and after
    it become separate document layers, so paint order is kept.
  - Anything else that depends on the scroll offset is painted on the main thread for each
    offset, as one viewport layer. That covers a scroll-dependent list, a fixed group nested in
    another group, a `background-attachment: fixed` layer, unbalanced groups, more than 32
    layers, and a `mix-blend-mode` or `backdrop-filter` group above a fixed layer (it would
    blend across layers).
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
  tiles are evicted, never those of the frame shown. A new scene drops all tiles; keeping tiles
  across display lists needs damage tracking (next steps, item 3).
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

Tiles are still rasterized on the window's thread before the frame is drawn, and a wheel event
still goes through the view first: the compositor does not yet scroll on its own (item 1 below).
It was checked under Xvfb on lavapipe with a screenshot of a page with a fixed header, a
gradient, text and a rotated box.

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

## Next steps

1. **Compositor thread**: run the compositor and the surface on their own thread, scroll threaded
   scenes there as wheel input arrives (the view hears of the offset afterwards), and raster
   missing tiles on a worker instead of before the frame. Inner scroll containers need a hit test
   on the compositor side, or stay on the main thread.
2. **Compositor-side scrollbars and sticky boxes**, so those pages scroll off the main thread.
3. **Damage tracking**: keep the tiles a new display list does not change (the invalidation
   design's dirty regions), and raster tiles on the worker pool.
4. **Layers for transforms and opacity**: transitions of `transform` and `opacity` animate on the
   compositor without painting (with CSS animations, phase E).
5. **GPU rasterization** of the display list (the Vello question in COMPETITIVE_ENGINE_PLAN.md),
   checked against tiny-skia with the same reference frames.
