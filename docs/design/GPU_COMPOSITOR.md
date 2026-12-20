# GPU compositor (`lode-gpu`)

Status: step 1 implemented (December 2026). Decision D13; phase E; milestone M5 ("GPU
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
  across display lists needs damage tracking (step 3).
- **Adapter**: low power by default, which is the integrated GPU on a machine with two.
  Compositing is light work and the discrete GPU would cost battery for nothing.
  `HighPerformance` is an option, and software adapters are accepted. Device limits are the WebGL
  2 defaults, so old integrated GPUs and GL drivers work; only the texture size is taken from the
  adapter. A lost device is reported as `GpuError::DeviceLost`. Validation errors are caught with
  error scopes and returned, not panicked on.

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

1. **Shell**: present through a wgpu surface instead of softbuffer, and run the compositor on its
   own thread with input-driven scrolling. Remove the readback from the present path.
2. **Compositor-side scrollbars and sticky boxes**, so those pages scroll off the main thread.
3. **Damage tracking**: keep the tiles a new display list does not change (the invalidation
   design's dirty regions), and raster tiles on the worker pool.
4. **Layers for transforms and opacity**: transitions of `transform` and `opacity` animate on the
   compositor without painting (with CSS animations, phase E).
5. **GPU rasterization** of the display list (the Vello question in COMPETITIVE_ENGINE_PLAN.md),
   checked against tiny-skia with the same reference frames.
