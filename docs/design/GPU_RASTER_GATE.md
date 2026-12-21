# GPU rasterization after M5

**Proposed on 2026-12-21. The evaluation has not run.** M5 keeps tiny-skia for tile
rasterization and wgpu for compositing. No Vello dependency or feature flag is added.

The question in [section 5.4](../COMPETITIVE_ENGINE_PLAN.md#54-rendering-backend-d4-d13)
is whether drawing changed tiles directly into GPU textures saves enough time to justify a
second rasterizer. Try `vello_gpu` first. It preprocesses paths on the CPU and uses the GPU
without requiring compute shaders. Linebender describes the original `vello` compute renderer
as [experimental](https://github.com/linebender/vello#choose-a-renderer).

## When to start

Wait until M5 is complete and a published release can use the compositor's wgpu version.
At the time of this proposal [`vello_gpu` 0.5.0](https://crates.io/crates/vello_gpu/0.5.0/dependencies)
requires wgpu 30. [`lode-gpu`](../../crates/lode-gpu/Cargo.toml) uses wgpu 31 (31.0.1 in
the lockfile). Two versions have distinct `Device`, `Queue` and `Texture` types. Defer the
trial while they differ. Avoid a downgrade, a second device or a private fork.

Recheck the release's maintenance, licence, Rust version, supported adapters and
[known limitations](https://github.com/linebender/vello/blob/628e75b681b5b5710432fe6b474c252807ec7c19/vello_gpu/README.md#current-state).
Version 0.5.0 offers MIT or Apache-2.0, both allowed by [D9](../DECISIONS.md#d9-dependency-policy).
In an isolated prototype, record the enabled features, added crates and clean build time.
Check the full graph with `cargo tree -d` and `cargo deny check bans licenses sources advisories`.

## Compare the same work

Keep the display list, shaped glyphs, damage tracking, 256 × 256 tiles, cache budget, prefetch
and compositor identical. Compare tiny-skia rasterization plus upload with `vello_gpu` writing
premultiplied RGBA directly into tile textures on the same device. Preserve paint order and
fall back for an entire affected group or layer when an effect needs its backdrop. Count how
often the CPU takes over and include that work in the timings.

Use release builds on a physical GPU, starting with an integrated adapter. Record the commit,
GPU, driver, backend and power profile. Alternate the two paths over repeated runs. Report
medians and variation, separating cold first paint from warm repaints. Use lavapipe for
correctness checks only.

1. **Raster throughput.** Replay a fixed sequence of MotionMark-style scenes with changing
   paths, gradients, clips, images and text. Force the same tiles dirty on every replay.
   Measure completed tiles per second from dispatch through GPU completion, including CPU
   preprocessing and uploads. Exclude test readback. Scrolling cached tiles alone would
   measure the compositor.
2. **Scrolling.** Run the [existing corpus test](../../crates/lode-gpu/tests/compositor.rs)
   on both paths at 1280 × 800 @1 and 390 × 844 @3. It reads frames back on both paths.
   Extract [pages.zip](../../tests/sites/pages.zip) and export `LODE_SITES` as the directory
   containing `001.html` through `100.html`. Run this from the workspace root for each build.

   ```sh
   LODE_SIZES=1280x800@1,390x844@3 cargo test --locked --release -p lode-gpu \
     --test compositor scrolling_the_corpus_at_display_rate -- --ignored --nocapture
   ```

   Report p95 frame time, pages meeting every 60 Hz deadline and frames with missing tiles.
   The [Intel baseline](GPU_COMPOSITOR.md#on-a-hardware-gpu) already met every deadline with
   zero holes at both sizes. Rerun the baseline on each test machine.
3. **Memory.** Measure peak memory per tab across the same runs, including CPU allocations,
   tile textures, glyph atlases and temporary surfaces. Count shared memory once on integrated
   GPUs. Report device reservations separately from the 64 MiB tile budget. With glyph caching
   enabled, a single [4096 × 4096 atlas](https://github.com/linebender/vello/blob/628e75b681b5b5710432fe6b474c252807ec7c19/vello_common/src/multi_atlas.rs#L788-L798)
   in RGBA8 takes another 64 MiB once allocated. The size is configurable in 0.5.0.

## Proposed pass criteria

| Check | Required result |
|---|---|
| Throughput | At least 1.5× the baseline's median completed tiles per second over the fixed repaint sequence. |
| Scrolling | Reduce p95 and missing tiles where rasterization causes delays. Preserve zero holes where already achieved. Neither p95 nor the number of pages meeting every deadline may regress. |
| Memory | Peak total per tab increases by at most 25% at each viewport. |
| Text | No visible regression in side-by-side reviews at 1× and 3×. Include small type, fractional positions, fallback fonts, colour glyphs and runs crossing tile edges. |
| Reftests | Repeated renders of a fixed scene with bundled fonts on the same device and driver give identical pixels. Compare every backend with `Scene::reference_frame` using the existing per-test tolerances. Keep the CPU reference images unchanged. |
| Stability | No content-triggered panics. Exercise mask layers, complex filters and non-isolated blends, which can panic in 0.5.0. Route unsupported operations to tiny-skia before calling the renderer. Verify CPU fallback without a GPU and after device loss. |
| Dependencies | Share one wgpu version and pass the D9 review and `cargo deny` checks. |

## Decision

Publish the setup, raw measurements, image differences and verdict here, following the
[D11 evaluation](JS_GATE.md). If all checks pass, propose an opt-in backend in
[DECISIONS.md](../DECISIONS.md) before integration. Keep tiny-skia as the fallback and
reftest reference under [D13](../DECISIONS.md#d13-gpu-rendering-with-wgpu).

If evidence is incomplete, defer and record what would resolve it. If the candidate fails,
keep the current pipeline. Only consider a Lodestone tile rasterizer on wgpu for a measured
problem that `vello_gpu` cannot solve, and apply the same checks to it.
