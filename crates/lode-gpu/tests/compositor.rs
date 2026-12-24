//! The compositor against the CPU rasterizer, on whatever adapter the machine has (in CI,
//! Mesa's lavapipe). Every frame is compared with `View::render` or
//! `lode_paint::rasterize_viewport` at the same scroll offset.

use lode_gpu::{
    AdapterKind, Commit, Compositor, CompositorEvent, CompositorThread, GpuContext, GpuOptions,
    LayerKind, MainThreadReason, Mode, Output, PowerPreference, Scene, TILE_SIZE, Viewport,
};
use lode_paint::{DisplayItem, DisplayList, Image};
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Url, View, ViewConfig, ViewEvent, ViewServices,
};
use std::sync::{Arc, OnceLock};

/// A high-performance context, opened by [`gpu`] before any test draws and never dropped:
/// lavapipe has crashed the test binary when a second device was made and dropped while other
/// tests drew on the first.
static HIGH: OnceLock<Result<Arc<GpuContext>, String>> = OnceLock::new();

/// One device for all tests (they run on several threads; the device is `Sync`).
fn gpu() -> Arc<GpuContext> {
    static GPU: OnceLock<Arc<GpuContext>> = OnceLock::new();
    GPU.get_or_init(|| {
        let gpu = GpuContext::new(GpuOptions::default()).unwrap_or_else(|e| {
            panic!(
                "{e}. The lode-gpu tests need a GPU or a software Vulkan driver \
                 (on Debian and Ubuntu: apt install mesa-vulkan-drivers)"
            )
        });
        eprintln!("lode-gpu tests on {:?}", gpu.adapter());
        HIGH.get_or_init(|| {
            GpuContext::new(GpuOptions {
                power: PowerPreference::HighPerformance,
                allow_software: true,
            })
            .map(Arc::new)
            .map_err(|e| format!("{e:?}"))
        });
        Arc::new(gpu)
    })
    .clone()
}

fn compositor() -> Compositor {
    Compositor::new(gpu()).expect("the compositor pipeline builds")
}

fn view(width: u32, height: u32, scale: f32, html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width,
            height,
            scale_factor: scale,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://gpu.test/").unwrap());
    v.drain_events();
    v
}

fn cpu(v: &mut View) -> Image {
    let f = v.render();
    Image {
        width: f.width,
        height: f.height,
        rgba: f.rgba,
    }
}

/// The scene and viewport a view shows now.
fn scene_of(v: &mut View) -> (Arc<Scene>, Viewport, Arc<lode_text::FontContext>) {
    let s = v.paint_snapshot().expect("a page is loaded");
    let scroll = (
        (s.scroll_x * s.scale).round() as i32,
        (s.scroll_y * s.scale).round() as i32,
    );
    let scene = Arc::new(Scene::new(s.list, s.scale, s.scroll_dependent, scroll));
    let vp = Viewport {
        width: s.width,
        height: s.height,
        scroll_x: scroll.0,
        scroll_y: scroll.1,
    };
    (scene, vp, s.fonts)
}

/// Pixels this close to the frame's edge are not compared with `View::render`: the CPU frame
/// cuts glyphs at its own edge, where tiny-skia's anti-aliasing covers the rows next to the cut
/// a little differently. The compositor paints a margin around every tile and layer
/// (`RASTER_MARGIN`), so its frame has no cut there; `assert_exact` checks it against
/// `Scene::reference_frame`, which is painted the same way, everywhere.
const EDGE: u32 = 3;

/// Pixels that may differ anyway, on the edges of transformed content: tiny-skia composites a
/// transformed surface without anti-aliasing, and when the surface sticks out of the target it
/// clips the edges with rounding, so a pixel centre on a slanted edge can fall on either side
/// depending on the target's size. The CPU frame has the same dependency (a pixel of the rotated
/// box in `PAGE` flips between a 240 and a 250 pixel tall frame at the same scroll offset).
const OUTLIERS: usize = 8;

fn differences(
    gpu: &Image,
    cpu: &Image,
    tolerance: u8,
    edge: u32,
) -> Vec<(u32, u32, [u8; 4], [u8; 4])> {
    let mut out = Vec::new();
    for (i, (a, b)) in gpu.rgba.chunks(4).zip(cpu.rgba.chunks(4)).enumerate() {
        let (x, y) = (i as u32 % gpu.width, i as u32 / gpu.width);
        if x < edge || y < edge || x + edge >= gpu.width || y + edge >= gpu.height {
            continue;
        }
        if a.iter().zip(b).any(|(p, q)| p.abs_diff(*q) > tolerance) {
            out.push((x, y, [a[0], a[1], a[2], a[3]], [b[0], b[1], b[2], b[3]]));
        }
    }
    out
}

#[track_caller]
fn compare(gpu: &Image, cpu: &Image, tolerance: u8, edge: u32, what: &str) {
    assert_eq!(
        (gpu.width, gpu.height),
        (cpu.width, cpu.height),
        "{what}: frame sizes"
    );
    let d = differences(gpu, cpu, tolerance, edge);
    assert!(
        d.len() <= OUTLIERS,
        "{what}: {} pixels differ by more than {tolerance}, first {:?}",
        d.len(),
        &d[..d.len().min(8)]
    );
}

/// The GPU frame against `View::render` at the same offset, but for the frame's edge.
#[track_caller]
fn assert_same(gpu: &Image, cpu: &Image, tolerance: u8, what: &str) {
    compare(gpu, cpu, tolerance, EDGE, what);
}

/// The GPU frame against the scene's reference frame, every pixel.
#[track_caller]
fn assert_exact(
    gpu: &Image,
    scene: &Scene,
    fonts: &lode_text::FontContext,
    vp: Viewport,
    tolerance: u8,
    what: &str,
) {
    compare(gpu, &scene.reference_frame(fonts, vp), tolerance, 0, what);
}

const PAGE: &str = r#"<!doctype html>
<style>
  body { margin: 0; font: 16px sans-serif; background: #f4f1ea }
  .band { height: 180px; margin: 12px; border-radius: 14px;
          background: linear-gradient(90deg, #2a6, #26a); box-shadow: 0 4px 10px #0006 }
  .soft { opacity: .6 }
  .turn { transform: rotate(-4deg); background: #c33; height: 60px; margin: 30px }
  p { margin: 12px; color: #222 }
</style>
<div class=band></div>
<p>Lodestone composites tiles on the GPU. This paragraph has enough text to wrap over several
lines at this width, with <b>bold</b> and <i>italic</i> runs.</p>
<div class="band soft"></div>
<div class=turn></div>
<p>More text further down, past the first tile row.</p>
<div class=band></div>
<div class=band></div>
<div class=band></div>
<p>The end.</p>
"#;

#[test]
fn isolated_bitmaps_replace_edge_tiles_and_reject_bad_lengths() {
    let mut c = compositor();
    let w = TILE_SIZE + 3;
    let h = TILE_SIZE + 1;
    assert!(c.upload_bitmap(w, h, &[]).is_err());
    assert!(c.upload_bitmap(u32::MAX, 2, &[]).is_err());
    for color in [0x34, 0xee] {
        let mut bytes = [color, 0x68, 0x22, 255].repeat((w * h) as usize);
        bytes[((w * h - 1) * 4) as usize] = 0;
        let vp = c.upload_bitmap(w, h, &bytes).unwrap();
        let image = c.composite(vp).unwrap();
        assert!(image.missing.is_empty());
        assert!(image.frame.rgba == bytes);
    }
}

#[test]
fn the_adapter_opens_and_reports_itself() {
    let g = gpu();
    let a = g.adapter();
    assert!(!a.name.is_empty());
    assert!(g.max_texture_size() >= 2048);
    // CI has no GPU: lavapipe is a software adapter. Either is fine here.
    assert!(matches!(
        a.kind,
        AdapterKind::Integrated
            | AdapterKind::Discrete
            | AdapterKind::Virtual
            | AdapterKind::Software
            | AdapterKind::Other
    ));
    // Opened with the first device (see `HIGH`).
    let high = HIGH.get().expect("opened by gpu()");
    assert!(high.is_ok(), "{high:?}");
}

#[test]
fn a_page_composites_like_the_cpu_frame() {
    let mut v = view(320, 240, 1.0, PAGE);
    let reference = cpu(&mut v);
    let (scene, vp, fonts) = scene_of(&mut v);
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let mut c = compositor();
    c.set_scene(scene);
    let out = c.render(&fonts, vp, 0).unwrap();
    assert!(out.missing.is_empty());
    assert!(!out.stale);
    // One opaque document layer: the tiles are the frame cut up, byte for byte.
    assert_same(&out.frame, &reference, 0, "scroll 0");
    assert_exact(
        &out.frame,
        &c.scene().unwrap().clone(),
        &fonts,
        vp,
        0,
        "scroll 0",
    );
}

#[test]
fn scrolling_moves_tiles_without_painting() {
    let mut v = view(320, 240, 1.0, PAGE);
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene.clone());
    // Paint a margin of two tile rows around the viewport, then scroll inside it.
    c.render(&fonts, vp, 2 * TILE_SIZE).unwrap();
    let uploaded = c.stats().tiles_uploaded;
    for (i, dy) in [37, 150, 301, 480].into_iter().enumerate() {
        v.send_input(InputEvent::Wheel {
            delta_y: dy as f32 - v.scroll_y(),
        });
        assert_eq!(v.scroll_y(), dy as f32, "the page scrolls to {dy}");
        let reference = cpu(&mut v);
        let out = c.composite(Viewport { scroll_y: dy, ..vp }).unwrap();
        assert!(out.missing.is_empty(), "scroll {dy}: {:?}", out.missing);
        assert_same(&out.frame, &reference, 0, &format!("scroll {i}: {dy}"));
        let at = Viewport { scroll_y: dy, ..vp };
        assert_exact(
            &out.frame,
            &scene,
            &fonts,
            at,
            0,
            &format!("exact, scroll {dy}"),
        );
    }
    assert_eq!(
        c.stats().tiles_uploaded,
        uploaded,
        "no tile was painted again"
    );
}

#[test]
fn missing_tiles_show_the_background_and_are_listed() {
    let mut v = view(320, 240, 1.0, PAGE);
    let (scene, vp, _) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene.clone());
    let out = c.composite(vp).unwrap();
    assert_eq!(out.missing, c.needed_tiles(vp, 0));
    assert!(!out.missing.is_empty());
    assert_eq!(out.holes, out.missing.len());
    let bg = scene.checkerboard();
    assert_eq!(bg, [0xf4, 0xf1, 0xea, 255]);
    assert!(out.frame.rgba.chunks(4).all(|p| p == bg));
}

#[test]
fn a_fixed_header_stays_put_while_the_page_scrolls() {
    let html = r#"<!doctype html>
<style>
  body { margin: 0; background: #fff }
  header { position: fixed; top: 0; left: 0; right: 0; height: 40px; background: #234a;
           color: white; font: 14px sans-serif }
  .row { height: 90px; margin: 8px; background: linear-gradient(#fc3, #f63) }
  .over { position: relative; height: 30px; background: #0a0 }
</style>
<header>Header</header>
<div class=row></div><div class=row></div><div class=row></div>
<div class=over></div>
<div class=row></div><div class=row></div><div class=row></div><div class=row></div>
"#;
    let mut v = view(300, 200, 1.0, html);
    let (scene, vp, fonts) = scene_of(&mut v);
    let kinds: Vec<_> = scene.plan().layers.iter().map(|l| l.kind).collect();
    assert_eq!(scene.plan().mode, Mode::Threaded, "{kinds:?}");
    assert!(kinds.contains(&LayerKind::Viewport), "{kinds:?}");
    let mut c = compositor();
    c.set_scene(scene);
    c.render(&fonts, vp, 3 * TILE_SIZE).unwrap();
    let uploaded = c.stats().tiles_uploaded;
    for dy in [0, 55, 200, 333] {
        v.send_input(InputEvent::Wheel {
            delta_y: dy as f32 - v.scroll_y(),
        });
        let reference = cpu(&mut v);
        let out = c.composite(Viewport { scroll_y: dy, ..vp }).unwrap();
        assert!(out.missing.is_empty());
        // The translucent header blends over the document layer on the GPU instead of in
        // tiny-skia: premultiplied rounding may differ by a unit or two.
        assert_same(&out.frame, &reference, 2, &format!("scroll {dy}"));
        let at = Viewport { scroll_y: dy, ..vp };
        let scene = c.scene().unwrap().clone();
        assert_exact(
            &out.frame,
            &scene,
            &fonts,
            at,
            2,
            &format!("exact, scroll {dy}"),
        );
    }
    assert_eq!(c.stats().tiles_uploaded, uploaded);
}

#[test]
fn a_sticky_header_and_footer_stick_on_the_compositor() {
    // A header that sticks to the top until its section ends, a footer that sticks to the
    // bottom until its place in flow comes into view, and content painted above the header
    // after it (a positioned box), so the layers keep the paint order.
    let html = r#"<!doctype html>
<style>
  body { margin: 0; font: 14px sans-serif; background: #fff }
  section { margin: 6px }
  h2 { position: sticky; top: 4px; height: 30px; margin: 0; background: #36c; color: #fff }
  .row { height: 70px; margin: 6px 0; background: linear-gradient(#fc3, #f63) }
  .over { position: relative; z-index: 1; height: 20px; background: #0a0 }
  footer { position: sticky; bottom: 0; height: 24px; background: #a3c8 }
</style>
<section><h2>First</h2><div class=row></div><div class=over></div><div class=row></div>
<div class=row></div><div class=row></div></section>
<section><h2>Second</h2><div class=row></div><div class=row></div><div class=row></div></section>
<footer>Footer</footer><div class=row></div>
"#;
    sticky_page_scrolls_on_the_compositor(view(300, 200, 1.0, html), 3);
    // In a box that clips only horizontally (`overflow-x: clip`, which keeps sticky boxes
    // sticking to the viewport), with a fixed box too: the layers are drawn in the clip again.
    let clipped = format!(
        "<div style='overflow-x:clip'>{html}<div style='position:fixed;bottom:30px;left:20px;\
         width:40px;height:20px;background:#0c0'></div></div>"
    );
    sticky_page_scrolls_on_the_compositor(view(300, 200, 1.0, &clipped), 3);
}

#[test]
fn content_visibility_auto_sections_scroll_on_the_compositor() {
    // Sections far below the viewport skip their contents on the main thread's paint; the
    // compositor's paint keeps them, so every offset shows them without painting again.
    let html = r#"<!doctype html>
<style>
  body { margin: 0; font: 14px sans-serif }
  h1 { position: sticky; top: 0; height: 24px; margin: 0; background: #36c; color: #fff }
  section { content-visibility: auto; contain-intrinsic-size: auto 150px }
  .row { height: 140px; margin: 5px; background: linear-gradient(#fc3, #f63) }
</style>
<h1>Head</h1>
<section><div class=row>one</div></section><section><div class=row>two</div></section>
<section><div class=row>three</div></section><section><div class=row>four</div></section>
<section><div class=row>five</div></section><section><div class=row>six</div></section>
"#;
    let mut v = view(300, 150, 1.0, html);
    assert!(v.paint_snapshot().expect("a page").scroll_limit.is_some());
    sticky_page_scrolls_on_the_compositor(v, 1);
}

#[test]
fn a_caret_in_a_sticky_header_moves_with_it_on_the_compositor() {
    let html = "<!doctype html><body style='margin:0'>\
        <div style='position:sticky;top:0;background:#36c;padding:6px'>\
        <input id=f autofocus style='width:150px;font:14px sans-serif'></div>\
        <div style='height:900px;background:linear-gradient(#cfc,#99f)'></div>\
        <script>1</script></body>";
    let mut v = scripted_view(html);
    assert_eq!(v.focused_id().as_deref(), Some("f"));
    v.send_input(InputEvent::Text { text: "ab".into() });
    // The stuck header (34 px tall) shows its field with the caret at every offset.
    let header = |f: &Image| f.rgba[..(f.width * 34 * 4) as usize].to_vec();
    let top = header(&cpu(&mut v));
    v.send_input(InputEvent::Wheel { delta_y: 300.0 });
    assert_eq!(v.scroll_y(), 300.0);
    assert!(header(&cpu(&mut v)) == top, "the header at 300 differs");
    v.send_input(InputEvent::Wheel { delta_y: -300.0 });
    // The header and the caret, each a sticky layer with the header's shift.
    sticky_page_scrolls_on_the_compositor(v, 2);
}

#[test]
fn nested_sticky_boxes_stick_on_the_compositor() {
    // A sticky box that scrolls up 150 px before it sticks, a sticky heading in it that
    // sticks within its parent as the outer box moves, and a sticky mark in the heading: each
    // moves by the outer boxes' offset and then by its own step.
    let html = r#"<!doctype html>
<style>
  body { margin: 0; font: 14px sans-serif }
  section { height: 700px; background: linear-gradient(#eef, #99c) }
  .o { position: sticky; top: -150px; height: 300px; background: #fc3 }
  .b { height: 220px; padding-top: 20px; background: #cfc }
  .h { position: sticky; top: 10px; height: 100px; background: #36c; color: #fff }
  .hb { height: 80px; padding-top: 10px }
  i { position: sticky; top: 40px; display: block; height: 8px; width: 60px; background: #000 }
  .after { height: 60px; background: #c63 }
</style>
<section><div class=o><div class=b><div class=h>Head<div class=hb><i></i></div></div>
</div><div class=after></div></div></section><div style="height:150px"></div>
"#;
    let mut v = view(300, 200, 1.0, html);
    // The pointer finds the mark where the screen shows it.
    v.send_input(InputEvent::Wheel { delta_y: 300.0 });
    let frame = cpu(&mut v);
    let y = (0..frame.height)
        .find(|&y| frame.rgba[(y * frame.width * 4 + 4 * 10) as usize..][..3] == [0, 0, 0])
        .expect("the mark is on screen") as f32;
    let hit = v.hit_test(10.0, y + 2.0).expect("a hit");
    assert_eq!(hit.tag, "i", "at {y}: {hit:?}");
    v.send_input(InputEvent::Wheel { delta_y: -300.0 });
    // The outer box before the heading, the heading before the mark, the mark, and the
    // outer box after the heading: four sticky layers.
    sticky_page_scrolls_on_the_compositor(v, 4);
}

#[test]
fn an_iframe_in_a_sticky_header_moves_with_it_on_the_compositor() {
    let html = "<!doctype html><body style='margin:0'>\
        <div style='position:sticky;top:0;background:#36c;padding:6px'>\
        <iframe style='display:block;width:200px;height:40px;border:1px solid #000' \
        srcdoc=\"<body style='margin:0;background:#fc3'><p style='margin:4px'>frame</p>\
        <div style='height:200px'></div>\"></iframe></div>\
        <div style='height:900px;background:linear-gradient(#cfc,#99f)'></div></body>";
    let mut v = view(300, 200, 1.0, html);
    let s = v.paint_snapshot().expect("a page");
    assert!(s.wheel_regions.is_empty(), "{s:?}");
    assert_eq!(s.sticky_wheel_regions.len(), 1, "{s:?}");
    // The frame stays in the header, for the eye and for the pointer.
    v.send_input(InputEvent::Wheel { delta_y: 300.0 });
    let hit = v.hit_test(20.0, 20.0).expect("a hit");
    assert_eq!(hit.tag, "iframe");
    assert!(hit.frame.is_some(), "{hit:?}");
    v.send_input(InputEvent::Wheel { delta_y: -300.0 });
    sticky_page_scrolls_on_the_compositor(v, 1);
}

#[test]
fn a_scrollable_box_in_a_sticky_header_moves_with_it_on_the_compositor() {
    // The box's bar is painted in a sticky group of its own, with the header's shift (the page
    // has no bar of its own, which the view would paint for each offset).
    let html = "<!doctype html><html style='scrollbar-width:none'><body style='margin:0'>\
        <div style='position:sticky;top:0;background:#36c;padding:4px'>\
        <div style='overflow:auto;height:60px;width:150px;background:#fff'>\
        <div style='height:300px;background:linear-gradient(#fc3,#f63)'>menu</div></div></div>\
        <div style='height:900px;background:linear-gradient(#cfc,#99f)'></div></body></html>";
    let engine = Engine::new(EngineConfig {
        show_scrollbars: true,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://gpu.test/").unwrap());
    v.drain_events();
    let s = v.paint_snapshot().expect("a page");
    assert!(s.wheel_regions.is_empty(), "{s:?}");
    assert_eq!(s.sticky_wheel_regions.len(), 1, "{s:?}");
    let (r, _) = s.sticky_wheel_regions[0];
    assert_eq!((r.x, r.y, r.width, r.height), (4.0, 4.0, 150.0, 60.0));
    sticky_page_scrolls_on_the_compositor(v, 2);
    // In a fixed box, the bar is in a fixed group of its own, a viewport layer.
    let html = html.replace("position:sticky", "position:fixed;width:200px");
    let mut v = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(&html, Url::parse("https://gpu.test/").unwrap());
    v.drain_events();
    let s = v.paint_snapshot().expect("a page");
    assert_eq!(s.viewport_wheel_regions.len(), 1, "{s:?}");
    sticky_page_scrolls_on_the_compositor(v, 0);
}

/// Scrolls a page with `sticky` sticky layers through its offsets on the compositor, checking
/// each frame against the view's and against the scene's reference frame, and that neither the
/// view nor the compositor paints again.
fn sticky_page_scrolls_on_the_compositor(mut v: View, sticky: usize) {
    let (scene, vp, fonts) = scene_of(&mut v);
    let kinds: Vec<_> = scene.plan().layers.iter().map(|l| l.kind).collect();
    assert_eq!(scene.plan().mode, Mode::Threaded, "{kinds:?}");
    assert_eq!(
        kinds.iter().filter(|k| **k == LayerKind::Sticky).count(),
        sticky,
        "{kinds:?}"
    );
    let first = v.paint_snapshot().expect("a page");
    let (list, max) = (
        first.list,
        first.scroll_limit.expect("a compositor page") as i32,
    );
    let mut c = compositor();
    // Every layer's tiles for every offset, so that nothing is painted again.
    c.set_tile_budget(1024);
    c.set_scene(scene);
    c.render(&fonts, vp, 4 * TILE_SIZE).unwrap();
    let uploaded = c.stats().tiles_uploaded;
    // The last offset is the bottom, where the footer is at its place in flow.
    for dy in [0, 37, 120, 333, 410, 520, max] {
        v.send_input(InputEvent::Wheel {
            delta_y: dy as f32 - v.scroll_y(),
        });
        let reference = cpu(&mut v);
        // The view scrolled without painting again: the list holds at every offset.
        let now = v.paint_snapshot().expect("a page");
        assert!(Arc::ptr_eq(&now.list, &list), "scroll {dy}");
        assert!(!now.scroll_dependent && now.scroll_limit.is_some());
        let at = Viewport { scroll_y: dy, ..vp };
        let out = c.composite(at).unwrap();
        assert!(out.missing.is_empty(), "scroll {dy}: {:?}", out.missing);
        // The translucent footer blends on the GPU: rounding may differ by a unit or two.
        assert_same(&out.frame, &reference, 2, &format!("scroll {dy}"));
        let scene = c.scene().unwrap().clone();
        assert_exact(
            &out.frame,
            &scene,
            &fonts,
            at,
            2,
            &format!("exact, scroll {dy}"),
        );
    }
    assert_eq!(c.stats().tiles_uploaded, uploaded);
}

#[test]
fn sticky_boxes_the_rasterizer_cannot_place_make_the_page_paint_on_the_main_thread() {
    // A sticky box in a transformed box: its layer would need the transform.
    let html = r#"<!doctype html>
<style>body { margin: 0 } .s { position: sticky; top: 0; height: 30px; background: #36c }
.t { transform: translateX(3px) }
.tall { height: 2000px; background: linear-gradient(#eee, #999) }</style>
<div class=t><div class=s></div><div class=tall></div></div>"#;
    let mut v = view(200, 150, 1.0, html);
    let (scene, vp, fonts) = scene_of(&mut v);
    assert_eq!(
        scene.plan().mode,
        Mode::MainThread(MainThreadReason::ScrollDependentList)
    );
    let mut c = compositor();
    c.set_scene(scene.clone());
    let reference = cpu(&mut v);
    let out = c.render(&fonts, vp, 0).unwrap();
    assert!(!out.stale);
    assert_same(
        &out.frame,
        &reference,
        0,
        "main-thread scene at its own offset",
    );
    // Scrolling without a new scene shows the old offset and says so.
    let moved = c
        .composite(Viewport {
            scroll_y: 100,
            ..vp
        })
        .unwrap();
    assert!(moved.stale);
    assert_same(
        &moved.frame,
        &reference,
        0,
        "a stale frame shows the painted offset",
    );
    // A new snapshot at the new offset is right again.
    v.send_input(InputEvent::Wheel { delta_y: 100.0 });
    let reference = cpu(&mut v);
    let (scene, vp, fonts) = scene_of(&mut v);
    c.set_scene(scene);
    let out = c.render(&fonts, vp, 0).unwrap();
    assert!(!out.stale);
    assert_same(
        &out.frame,
        &reference,
        0,
        "main-thread scene after scrolling",
    );
}

#[test]
fn a_hidpi_page_composites_like_the_cpu_frame() {
    let mut v = view(400, 300, 2.0, PAGE);
    let reference = cpu(&mut v);
    let (scene, vp, fonts) = scene_of(&mut v);
    assert_eq!(scene.scale(), 2.0);
    let mut c = compositor();
    c.set_scene(scene);
    let out = c.render(&fonts, vp, 0).unwrap();
    assert_same(&out.frame, &reference, 0, "scale 2");
    v.send_input(InputEvent::Wheel { delta_y: 75.0 });
    let reference = cpu(&mut v);
    let out = c
        .render(
            &fonts,
            Viewport {
                scroll_y: 150,
                ..vp
            },
            0,
        )
        .unwrap();
    assert_same(&out.frame, &reference, 0, "scale 2, scrolled 75 CSS px");
}

#[test]
fn the_tile_budget_evicts_old_tiles_but_never_visible_ones() {
    let mut v = view(300, 200, 1.0, PAGE);
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_tile_budget(2);
    c.set_scene(scene);
    let first = c.render(&fonts, vp, 0).unwrap();
    // The frame needs 2 × 1 tiles of 256: all kept.
    assert!(first.missing.is_empty());
    let far = Viewport {
        scroll_y: 600,
        ..vp
    };
    c.render(&fonts, far, 0).unwrap();
    assert!(c.tile_count() <= 4);
    assert!(c.stats().tiles_evicted > 0);
    // The tiles of the frame just shown are still there.
    assert!(c.needed_tiles(far, 0).is_empty());
}

#[test]
fn another_page_drops_the_old_tiles() {
    let mut v = view(300, 200, 1.0, PAGE);
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene.clone());
    c.render(&fonts, vp, 0).unwrap();
    assert!(c.tile_count() > 0);
    // The same scene again keeps them.
    c.set_scene(scene.clone());
    assert!(c.needed_tiles(vp, 0).is_empty());
    // Another page drops them.
    v.load_html(
        "<p>Another page</p>",
        Url::parse("https://gpu.test/b").unwrap(),
    );
    v.drain_events();
    let (other, _, _) = scene_of(&mut v);
    c.set_scene(other.clone());
    assert_eq!(c.tile_count(), 0);
    // Tiles painted for the old scene are not taken.
    let stale = scene.raster(&fonts, &scene.tiles_for(vp, 0), vp);
    c.upload(stale).unwrap();
    assert_eq!(c.tile_count(), 0);
}

#[test]
fn a_new_display_list_keeps_the_tiles_it_does_not_change() {
    let body: String = (0..60)
        .map(|i| format!("<p id=p{i}>Paragraph {i} of a long page.</p>"))
        .collect();
    let mut v = scripted_view(&format!("<body style='margin:0'>{body}</body>"));
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene);
    // Every tile of the page: a viewport as tall as the page.
    let page = Viewport { height: 2200, ..vp };
    c.render(&fonts, page, 0).unwrap();
    let painted = c.tile_count();
    assert!(painted >= 6, "{painted} tiles");
    // A script recolours one paragraph far down the page.
    v.evaluate_script("document.getElementById('p40').style.color = 'red'");
    v.drain_events();
    let (changed, _, _) = scene_of(&mut v);
    c.set_scene(changed.clone());
    let kept = c.stats().tiles_kept;
    let needed = c.needed_tiles(page, 0);
    assert_eq!(kept as usize, c.tile_count());
    assert!(
        kept > 0 && !needed.is_empty() && needed.len() < painted,
        "kept {kept}, needed {needed:?} of {painted}"
    );
    // The kept and the new tiles make the new page.
    let y = (40.0 * 34.0) as i32;
    let at = Viewport { scroll_y: y, ..vp };
    let out = c.render(&fonts, at, 0).unwrap();
    assert!(out.missing.is_empty());
    assert_exact(&out.frame, &changed, &fonts, at, 0, "after the script");
    let top = c.render(&fonts, vp, 0).unwrap();
    assert_exact(&top.frame, &changed, &fonts, vp, 0, "the top, kept");
    // An unchanged list keeps every tile.
    let (same, _, _) = scene_of(&mut v);
    let before = c.tile_count();
    c.set_scene(same);
    assert_eq!(c.tile_count(), before);
}

#[test]
fn tiles_rasterized_for_an_earlier_list_are_taken_where_it_did_not_change() {
    let body: String = (0..60)
        .map(|i| format!("<p id=p{i}>Paragraph {i} of a long page.</p>"))
        .collect();
    let mut v = scripted_view(&format!("<body style='margin:0'>{body}</body>"));
    let (first, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(first.clone());
    let page = Viewport { height: 2200, ..vp };
    // The tiles are still being rasterized for the first list when two more arrive.
    let in_flight = first.raster(&fonts, &first.tiles_for(page, 0), page);
    v.evaluate_script("document.getElementById('p40').style.color = 'red'");
    v.drain_events();
    let (second, _, _) = scene_of(&mut v);
    c.set_scene(second);
    v.evaluate_script("document.getElementById('p2').style.color = 'blue'");
    v.drain_events();
    let (third, _, _) = scene_of(&mut v);
    c.set_scene(third.clone());
    let count = in_flight.len();
    c.upload(in_flight).unwrap();
    // Those neither change touched are taken; the two changed rows are painted again.
    let carried = c.stats().tiles_carried as usize;
    let needed = c.needed_tiles(page, 0);
    assert_eq!(carried, c.tile_count());
    assert!(
        carried > 0 && needed.len() >= 2 && carried + needed.len() == count,
        "carried {carried}, needed {needed:?} of {count}"
    );
    for at in [
        vp,
        Viewport {
            scroll_y: 1360,
            ..vp
        },
    ] {
        let out = c.render(&fonts, at, 0).unwrap();
        assert!(out.missing.is_empty());
        assert_exact(&out.frame, &third, &fonts, at, 0, "carried and new tiles");
    }
    // Another page takes only what it paints the same.
    let stale = third.raster(&fonts, &third.tiles_for(page, 0), page);
    v.load_html(
        "<p>Another page</p>",
        Url::parse("https://gpu.test/b").unwrap(),
    );
    v.drain_events();
    let (other, vp, _) = scene_of(&mut v);
    c.set_scene(other.clone());
    c.upload(stale).unwrap();
    let out = c.render(&fonts, vp, 0).unwrap();
    assert_exact(&out.frame, &other, &fonts, vp, 0, "another page");
}

#[test]
fn a_changed_tile_shows_until_its_successor_arrives() {
    let body: String = (0..60)
        .map(|i| format!("<p id=p{i}>Paragraph {i} of a long page.</p>"))
        .collect();
    let mut v = scripted_view(&format!("<body style='margin:0'>{body}</body>"));
    let (first, vp, fonts) = scene_of(&mut v);
    let at = Viewport {
        scroll_y: 1360,
        ..vp
    };
    let mut c = compositor();
    c.set_scene(first.clone());
    c.render(&fonts, at, 0).unwrap();
    v.evaluate_script("document.getElementById('p40').style.color = 'red'");
    v.drain_events();
    let (changed, _, _) = scene_of(&mut v);
    c.set_scene(changed.clone());
    // The new tiles are not there yet: the old ones stand in, not the background.
    let out = c.composite(at).unwrap();
    assert!(!out.missing.is_empty());
    assert_eq!(out.holes, 0);
    assert!(c.stats().tiles_stale > 0);
    assert_exact(&out.frame, &first, &fonts, at, 0, "the old tiles");
    // Then the new tiles replace them.
    let out = c.render(&fonts, at, 0).unwrap();
    assert!(out.missing.is_empty());
    assert_exact(&out.frame, &changed, &fonts, at, 0, "the new tiles");
    // Another page has none of them.
    let stale = c.stats().tiles_stale;
    v.load_html(
        "<body style='background:#cfc'><p>Another page</p></body>",
        Url::parse("https://gpu.test/b").unwrap(),
    );
    v.drain_events();
    let (other, _, _) = scene_of(&mut v);
    c.set_scene(other);
    c.composite(at).unwrap();
    assert_eq!(c.stats().tiles_stale, stale);
}

#[test]
fn a_change_drops_only_the_tiles_it_touches_in_a_row() {
    // Two tile columns (300 px); a box at the right edge of the first tile row.
    let mut v = scripted_view(
        "<body style='margin:0'><div id=r style='position:absolute;left:270px;top:20px;\
         width:20px;height:20px;background:blue'></div><p>Text in the first column.</p>\
         <div style='height:2000px'></div></body>",
    );
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene);
    let page = Viewport { height: 600, ..vp };
    c.render(&fonts, page, 0).unwrap();
    v.evaluate_script("document.getElementById('r').style.background = 'red'");
    v.drain_events();
    let (changed, _, _) = scene_of(&mut v);
    c.set_scene(changed.clone());
    // Only the tile under the box is painted again.
    let needed: Vec<_> = c
        .needed_tiles(page, 0)
        .iter()
        .map(|k| (k.col, k.row))
        .collect();
    assert_eq!(needed, [(1, 0)]);
    let out = c.render(&fonts, page, 0).unwrap();
    assert!(out.missing.is_empty());
    assert_exact(&out.frame, &changed, &fonts, page, 0, "the box recoloured");
}

#[test]
fn a_resized_viewport_repaints_viewport_layers_only() {
    let html = r#"<!doctype html><style>body{margin:0}
      nav{position:fixed;bottom:0;left:0;width:100%;height:20px;background:#a33}
      .t{height:1500px;background:linear-gradient(#fff,#69c)}</style>
      <nav></nav><div class=t></div>"#;
    let mut v = view(300, 200, 1.0, html);
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene);
    c.render(&fonts, vp, 0).unwrap();
    let bigger = Viewport { height: 260, ..vp };
    let needed = c.needed_tiles(bigger, 0);
    assert!(!needed.is_empty());
    let layers = &c.scene().unwrap().plan().layers;
    // The fixed layer is painted again for the new size; document tiles already held stay.
    assert!(
        needed
            .iter()
            .any(|k| layers[k.layer as usize].kind == LayerKind::Viewport)
    );
    assert!(
        !needed
            .iter()
            .any(|k| layers[k.layer as usize].kind == LayerKind::Document && k.row == 0)
    );
}

#[test]
fn the_compositor_runs_on_its_own_thread() {
    let mut v = view(320, 240, 1.0, PAGE);
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene.clone());
    // The main thread paints tiles; the compositor thread uploads and composites them.
    let tiles = scene.raster(&fonts, &scene.tiles_for(vp, 512), vp);
    let handle = std::thread::spawn(move || {
        c.upload(tiles).unwrap();
        let mut frames = Vec::new();
        for dy in [0, 100, 200] {
            let out = c.composite(Viewport { scroll_y: dy, ..vp }).unwrap();
            assert!(out.missing.is_empty());
            frames.push(out.frame);
        }
        frames
    });
    let frames = handle.join().unwrap();
    for (dy, frame) in [0, 100, 200].into_iter().zip(frames) {
        v.send_input(InputEvent::Wheel {
            delta_y: dy as f32 - v.scroll_y(),
        });
        assert_same(&frame, &cpu(&mut v), 0, &format!("threaded, scroll {dy}"));
    }
}

#[test]
fn no_scene_is_a_white_frame_and_huge_viewports_are_clamped() {
    let mut c = compositor();
    let out = c
        .composite(Viewport {
            width: 64,
            height: 32,
            scroll_x: 0,
            scroll_y: 0,
        })
        .unwrap();
    assert_eq!((out.frame.width, out.frame.height), (64, 32));
    assert!(out.frame.rgba.chunks(4).all(|p| p == [255, 255, 255, 255]));
    let max = c.gpu().max_texture_size();
    let list = Arc::new(DisplayList {
        background: lode_css::Color::WHITE,
        items: vec![DisplayItem::SolidRect {
            rect: lode_layout::Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            color: lode_css::Color::BLACK,
        }],
    });
    c.set_scene(Arc::new(Scene::new(list, 1.0, false, (0, 0))));
    let needed = c.needed_tiles(
        Viewport {
            width: u32::MAX,
            height: 1,
            scroll_x: 0,
            scroll_y: 0,
        },
        0,
    );
    assert_eq!(needed.len() as u32, max.div_ceil(TILE_SIZE));
}

#[test]
fn window_formats_show_the_same_frame() {
    use lode_gpu::wgpu::TextureFormat as F;
    let mut v = view(
        300,
        260,
        1.0,
        "<body style='margin:0;background:#fafafa'>\
         <h1 style='color:#235'>Formats</h1>\
         <div style='width:120px;height:80px;background:rgb(200,40,90)'></div>\
         <p style='color:#444'>Text in every target format.</p></body>",
    );
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene);
    let rgba = c.render(&fonts, vp, 0).expect("composites").frame;
    assert!(lode_gpu::supports_format(F::Bgra8Unorm));
    assert!(!lode_gpu::supports_format(F::Rgba16Float));
    // BGRA stores the same bytes in another order.
    let bgra = c.composite_in(vp, F::Bgra8Unorm).expect("composites").frame;
    compare(&bgra, &rgba, 0, 0, "Bgra8Unorm");
    // sRGB targets decode the tiles and encode them again: the same up to rounding on an opaque
    // page (anti-aliased glyph edges are blended in linear light, so a few levels apart).
    for format in [F::Rgba8UnormSrgb, F::Bgra8UnormSrgb] {
        let frame = c.composite_in(vp, format).expect("composites").frame;
        compare(&frame, &rgba, 1, 0, &format!("{format:?}"));
    }
    assert!(c.composite_in(vp, F::Rgba16Float).is_err());
}

#[test]
fn draw_to_fills_a_texture_without_reading_it_back() {
    use lode_gpu::wgpu;
    let mut v = view(
        200,
        150,
        1.0,
        "<body style='margin:0;background:rgb(10,120,200)'></body>",
    );
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene.clone());
    let keys = c.needed_tiles(vp, 0);
    c.upload(scene.raster(&fonts, &keys, vp)).expect("uploads");
    // The embedder's own texture, as a window surface would give it.
    let texture = gpu_device_texture(&c, vp.width, vp.height);
    let view = texture.create_view(&Default::default());
    let drawn = c
        .draw_to(&view, wgpu::TextureFormat::Bgra8Unorm, vp)
        .expect("draws");
    assert!(drawn.missing.is_empty() && !drawn.stale, "{drawn:?}");
    assert_eq!(c.stats().frames, 1);
}

fn gpu_device_texture(c: &Compositor, width: u32, height: u32) -> lode_gpu::wgpu::Texture {
    use lode_gpu::wgpu;
    c.gpu().device().create_texture(&wgpu::TextureDescriptor {
        label: Some("test target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

#[test]
fn scrolling_a_view_keeps_its_display_list() {
    let body: String = (0..60)
        .map(|i| format!("<p>Paragraph {i} of a long page.</p>"))
        .collect();
    let mut v = view(300, 200, 1.0, &format!("<body>{body}</body>"));
    let first = v.paint_snapshot().expect("a page");
    let scene = Scene::new(
        first.list.clone(),
        first.scale,
        first.scroll_dependent,
        (0, 0),
    );
    assert!(scene.threaded());
    v.send_input(InputEvent::Wheel { delta_y: 120.0 });
    let second = v.paint_snapshot().expect("a page");
    assert!(second.scroll_y > 0.0, "the wheel scrolled");
    // The shell keeps the scene, and its tiles, across the scroll.
    assert!(scene.shows(&second.list, second.scale, (0, 120)));
    assert!(!scene.shows(&second.list, 2.0, (0, 120)));
    v.load_html(
        "<p>Another page</p>",
        Url::parse("https://gpu.test/b").unwrap(),
    );
    let third = v.paint_snapshot().expect("a page");
    assert!(!scene.shows(&third.list, third.scale, (0, 0)));
}

/// A compositor thread drawing offscreen, with the commit for the view as it is now.
fn thread_for(v: &mut View) -> (CompositorThread, Commit, Viewport) {
    let s = v.paint_snapshot().expect("a page");
    let scroll = (
        (s.scroll_x * s.scale).round() as i32,
        (s.scroll_y * s.scale).round() as i32,
    );
    let commit = Commit {
        scene: Arc::new(Scene::new(s.list, s.scale, s.scroll_dependent, scroll)),
        fonts: Some(s.fonts),
        scroll,
        scroll_limit: s.scroll_limit.map(|m| (m * s.scale).floor() as i32),
        seen: 0,
        wheel_regions: Vec::new(),
        sticky_wheel_regions: Vec::new(),
        viewport_wheel_regions: Vec::new(),
    };
    let vp = Viewport {
        width: s.width,
        height: s.height,
        scroll_x: scroll.0,
        scroll_y: scroll.1,
    };
    let t = CompositorThread::spawn(
        compositor(),
        Output::Offscreen,
        (s.width, s.height),
        Arc::new(|| {}),
    )
    .expect("the threads start");
    (t, commit, vp)
}

fn next_event(t: &CompositorThread) -> CompositorEvent {
    t.events()
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the compositor thread answers")
}

/// Waits for a complete frame (no tile missing) scrolled to `scroll_y`, noting `Scrolled`
/// events in `scrolled`.
fn complete_frame(t: &CompositorThread, scroll_y: i32, scrolled: &mut Vec<i32>) -> Image {
    loop {
        match next_event(t) {
            CompositorEvent::Frame {
                composited,
                viewport,
            } if composited.missing.is_empty() && viewport.scroll_y == scroll_y => {
                return composited.frame;
            }
            CompositorEvent::Frame { .. }
            | CompositorEvent::Presented(_)
            | CompositorEvent::Wheel { .. }
            | CompositorEvent::BoxScrolled { .. } => {}
            CompositorEvent::Scrolled { scroll_y, .. } => scrolled.push(scroll_y),
            CompositorEvent::Failed(e) => panic!("{e}"),
        }
    }
}

/// A box with content that scrolls in it (a red band at its top, then a gradient and text)
/// between two long blocks.
const BOX_PAGE: &str = "<!doctype html><body style='margin:0'><div style='height:40px'></div>\
    <div id=b style='overflow:auto;height:120px;width:200px;margin-left:30px;background:#eee'>\
    <div style='height:60px;background:#c33'></div>\
    <div style='height:900px;background:linear-gradient(#fc3,#36c)'>\
    <p>one</p><p>two</p><p>three</p><p>four</p><p>five</p></div></div>\
    <div style='height:2000px;background:linear-gradient(#cfc,#99f)'></div></body>";

/// The next event that is a box scroll: the container and its offset; other events are
/// skipped (a `Wheel` is checked to be taken).
fn box_scrolled(t: &CompositorThread) -> (lode_gpu::NodeId, i32, u64) {
    loop {
        match next_event(t) {
            CompositorEvent::BoxScrolled {
                node,
                scroll_y,
                seq,
                ..
            } => return (node, scroll_y, seq),
            CompositorEvent::Wheel { taken, .. } => assert!(taken),
            CompositorEvent::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
}

#[test]
fn a_scrollable_box_is_a_layer_the_compositor_scrolls() {
    let mut v = view(320, 240, 1.0, BOX_PAGE);
    let s = v.paint_snapshot().expect("a page");
    let (t, commit, vp) = thread_for(&mut v);
    let kinds: Vec<_> = commit.scene.plan().layers.iter().map(|l| l.kind).collect();
    assert_eq!(commit.scene.plan().mode, Mode::Threaded, "{kinds:?}");
    assert!(kinds.contains(&LayerKind::Scroll), "{kinds:?}");
    // The box is still a wheel region: the view takes the wheels the layer does not.
    let r = s.wheel_regions[0];
    let commit = Commit {
        wheel_regions: vec![(
            r.x as i32,
            r.y as i32,
            (r.x + r.width) as i32,
            (r.y + r.height) as i32,
        )],
        ..commit
    };
    t.commit(commit.clone());
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    // Over the box: the thread scrolls the box, not the page.
    t.wheel_at(100, 100, 90);
    let (node, y, seq) = box_scrolled(&t);
    assert_eq!((y, seq), (90, 1));
    t.redraw();
    let frame = complete_frame(&t, 0, &mut scrolled);
    assert!(scrolled.is_empty(), "{scrolled:?}");
    // What the view shows once it has adopted the offset.
    v.scroll_layer_to(node, 0.0, 90.0);
    let reference = cpu(&mut v);
    assert_same(&frame, &reference, 0, "the box scrolled by the thread");
    // A commit painted before the view adopted it keeps the thread's offset.
    t.commit(commit);
    t.redraw();
    assert_same(
        &complete_frame(&t, 0, &mut scrolled),
        &reference,
        0,
        "a stale commit",
    );
    // At its end the box hands the wheel on: its region sends it to the view.
    t.wheel_at(100, 100, 5000);
    let (_, y, _) = box_scrolled(&t);
    let max = y;
    assert!(max > 90 && max < 2000, "{max}");
    t.wheel_at(100, 100, 40);
    loop {
        if let CompositorEvent::Wheel { taken, .. } = next_event(&t) {
            assert!(!taken, "the box is at its end");
            break;
        }
    }
    // Beside the box, the page scrolls.
    t.wheel_at(300, 100, 50);
    complete_frame(&t, 50, &mut scrolled);
    assert_eq!(scrolled, [50]);
    let _ = vp;
}

/// A carousel: a box that scrolls only sideways (red, a gradient with text, blue) above a long
/// block.
const CAROUSEL_PAGE: &str = "<!doctype html><body style='margin:0'>\
    <div style='overflow-x:auto;overflow-y:hidden;width:240px;height:100px;margin:20px;\
    white-space:nowrap;font-size:0'>\
    <div style='display:inline-block;vertical-align:top;width:150px;height:100px;\
    background:#c33'></div>\
    <div style='display:inline-block;vertical-align:top;width:600px;height:100px;\
    font-size:16px;background:linear-gradient(90deg,#fc3,#36c)'>one two three four five</div>\
    <div style='display:inline-block;vertical-align:top;width:150px;height:100px;\
    background:#33c'></div></div>\
    <div style='height:2000px;background:linear-gradient(#cfc,#99f)'></div></body>";

/// The next box scroll's container and offset `(x, y)`; a `Wheel` is checked to be taken.
fn box_scrolled_to(t: &CompositorThread) -> (lode_gpu::NodeId, (i32, i32)) {
    loop {
        match next_event(t) {
            CompositorEvent::BoxScrolled {
                node,
                scroll_x,
                scroll_y,
                ..
            } => return (node, (scroll_x, scroll_y)),
            CompositorEvent::Wheel { taken, .. } => assert!(taken),
            CompositorEvent::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
}

/// The next wheel event's `(dx, dy)` and whether the thread took it.
fn next_wheel(t: &CompositorThread) -> ((i32, i32), bool) {
    loop {
        match next_event(t) {
            CompositorEvent::Wheel { dx, dy, taken, .. } => return ((dx, dy), taken),
            CompositorEvent::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
}

#[test]
fn a_sideways_wheel_scrolls_a_carousel_on_the_compositor() {
    let mut v = view(320, 240, 1.0, CAROUSEL_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let kinds: Vec<_> = commit.scene.plan().layers.iter().map(|l| l.kind).collect();
    assert_eq!(commit.scene.plan().mode, Mode::Threaded, "{kinds:?}");
    assert!(kinds.contains(&LayerKind::Scroll), "{kinds:?}");
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    // Over the box, a sideways wheel scrolls it on the thread.
    t.wheel(100, 60, 130, 0, false);
    let (node, at) = box_scrolled_to(&t);
    assert_eq!(at, (130, 0));
    t.redraw();
    let frame = complete_frame(&t, 0, &mut scrolled);
    v.scroll_layer_to(node, 130.0, 0.0);
    assert_same(
        &frame,
        &cpu(&mut v),
        1,
        "the carousel scrolled by the thread",
    );
    // A smooth one glides there, past the tiles the first frame needed.
    t.wheel(100, 60, 400, 0, true);
    let end = loop {
        let (_, at) = box_scrolled_to(&t);
        assert!((130..=660).contains(&at.0) && at.1 == 0, "{at:?}");
        if at.0 == 530 {
            break at;
        }
    };
    t.redraw();
    let frame = complete_frame(&t, 0, &mut scrolled);
    v.scroll_layer_to(node, end.0 as f32, 0.0);
    assert_same(&frame, &cpu(&mut v), 1, "the carousel glided by the thread");
    // A diagonal wheel: the box takes the sideways part, the page the vertical one.
    t.wheel(100, 60, 20, 40, false);
    assert_eq!(box_scrolled_to(&t).1, (550, 0));
    complete_frame(&t, 40, &mut scrolled);
    assert_eq!(scrolled, [40]);
    // At its end the box hands a sideways wheel to the view, which may scroll the page.
    t.wheel(100, 60, 5000, 0, false);
    assert_eq!(box_scrolled_to(&t).1, (660, 0));
    t.wheel(100, 60, 10, 0, false);
    assert_eq!(next_wheel(&t), ((10, 0), false));
    // A vertical wheel over it goes on to the page, which the thread scrolls.
    t.wheel(100, 60, 0, 50, false);
    assert_eq!(next_wheel(&t), ((0, 50), true));
    complete_frame(&t, 90, &mut scrolled);
    assert_eq!(scrolled, [40, 90]);
    // Beside it, a sideways wheel goes to the view: the page does not scroll sideways here.
    t.wheel(300, 200, 30, 0, false);
    assert_eq!(next_wheel(&t), ((30, 0), false));
}

#[test]
fn a_box_below_the_fold_is_ready_when_the_page_scrolls_to_it() {
    // The box starts 60 px below the viewport.
    let page = BOX_PAGE.replace("height:40px", "height:300px");
    let mut v = view(320, 240, 1.0, &page);
    let (scene, vp, fonts) = scene_of(&mut v);
    let layer = (0..scene.plan().layers.len())
        .find(|&i| scene.plan().layers[i].kind == LayerKind::Scroll)
        .expect("a scroll layer");
    let of_box =
        |keys: Vec<lode_gpu::TileKey>| keys.iter().filter(|k| k.layer as usize == layer).count();
    assert_eq!(of_box(scene.tiles_for(vp, 0)), 0, "the box is not in view");
    assert!(
        of_box(scene.tiles_for(vp, 128)) > 0,
        "the box is in the margin"
    );
    let mut c = compositor();
    c.set_scene(scene.clone());
    assert!(c.render(&fonts, vp, 128).unwrap().missing.is_empty());
    // Scrolled by less than the margin, the frame needs no new tile.
    let moved = Viewport {
        scroll_y: 120,
        ..vp
    };
    let out = c.render(&fonts, moved, 0).unwrap();
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert_exact(
        &out.frame,
        &scene,
        &fonts,
        moved,
        1,
        "the box scrolled into view",
    );
}

#[test]
fn a_carousel_the_view_scrolled_keeps_its_tiles() {
    let mut v = view(320, 240, 1.0, CAROUSEL_PAGE);
    let (scene, vp, fonts) = scene_of(&mut v);
    let layer = (0..scene.plan().layers.len())
        .find(|&i| scene.plan().layers[i].kind == LayerKind::Scroll)
        .expect("a scroll layer");
    let node = scene.scroll_layer(layer).expect("its container").node;
    let mut c = compositor();
    c.set_scene(scene);
    assert!(c.render(&fonts, vp, 0).unwrap().missing.is_empty());
    let painted = c.tile_count();
    // The view scrolls the box sideways and paints again: the box's tiles (of its unscrolled
    // content) stay, and so do those of the page around it.
    v.scroll_layer_to(node, 130.0, 0.0);
    let (moved, _, _) = scene_of(&mut v);
    c.set_scene(moved.clone());
    let kept = c.stats().tiles_kept;
    assert!(kept as usize * 2 > painted, "kept {kept} of {painted}");
    assert!(
        c.tile_count() > 0 && c.tile_count() == kept as usize,
        "{} tiles",
        c.tile_count()
    );
    let out = c.render(&fonts, vp, 0).unwrap();
    assert_exact(&out.frame, &moved, &fonts, vp, 1, "the carousel at 130");
}

#[test]
fn content_painted_over_a_scroll_layer_takes_the_wheel() {
    // A menu over part of the box.
    let page = BOX_PAGE.replace(
        "</body>",
        "<div style='position:absolute;left:40px;top:60px;width:60px;height:40px;\
         background:#0a0'></div></body>",
    );
    let mut v = view(320, 240, 1.0, &page);
    let s = v.paint_snapshot().expect("a page");
    let (t, commit, _) = thread_for(&mut v);
    let kinds: Vec<_> = commit.scene.plan().layers.iter().map(|l| l.kind).collect();
    assert!(kinds.contains(&LayerKind::Scroll), "{kinds:?}");
    let regions = s
        .wheel_regions
        .iter()
        .map(|r| {
            (
                r.x as i32,
                r.y as i32,
                (r.x + r.width) as i32,
                (r.y + r.height) as i32,
            )
        })
        .collect();
    t.commit(Commit {
        wheel_regions: regions,
        ..commit
    });
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    // Over the menu: the view takes the wheel (its hit test finds the menu).
    t.wheel_at(60, 80, 30);
    loop {
        match next_event(&t) {
            CompositorEvent::Wheel { taken, .. } => {
                assert!(!taken, "the menu is over the box");
                break;
            }
            CompositorEvent::BoxScrolled { .. } => panic!("the box scrolled under the menu"),
            _ => {}
        }
    }
    // Beside it, over the box: the box scrolls on the thread.
    t.wheel_at(180, 140, 30);
    assert_eq!(box_scrolled(&t).1, 30);
}

#[test]
fn a_rounded_box_is_a_scroll_layer_drawn_through_its_mask() {
    let page = BOX_PAGE.replace("background:#eee'", "background:#eee;border-radius:24px'");
    let mut v = view(320, 240, 1.0, &page);
    let (scene, vp, fonts) = scene_of(&mut v);
    let layer = (0..scene.plan().layers.len())
        .find(|&i| scene.scroll_layer(i).is_some())
        .expect("a scroll layer in the rounded box");
    assert!(scene.needs_mask(layer));
    let node = scene.scroll_layer(layer).unwrap().node;
    let mut c = compositor();
    c.set_scene(scene.clone());
    let out = c.render(&fonts, vp, TILE_SIZE).unwrap();
    assert!(out.missing.is_empty());
    assert_same(&out.frame, &cpu(&mut v), 1, "the rounded box");
    // On the thread: the box scrolls, its corners stay cut.
    let (t, commit, _) = thread_for(&mut v);
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    t.wheel_at(100, 100, 90);
    assert_eq!(box_scrolled(&t).1, 90);
    t.redraw();
    let frame = complete_frame(&t, 0, &mut scrolled);
    v.scroll_layer_to(node, 0.0, 90.0);
    assert_same(&frame, &cpu(&mut v), 1, "the rounded box scrolled");
    // The same mask serves the next list.
    let (next, _, _) = scene_of(&mut v);
    c.set_scene(next.clone());
    let out = c.render(&fonts, vp, TILE_SIZE).unwrap();
    assert_exact(&out.frame, &next, &fonts, vp, 1, "the next list");
}

/// A scrollable pane (x 20..300, y 20..220) holding a red band, a scrollable box (x 40..240,
/// y 80..180 while the pane is not scrolled) with a gradient and text, and a long block; `inner`
/// is added to the inner box's style.
fn nested_page(inner: &str) -> String {
    format!(
        "<!doctype html><body style='margin:0'>\
        <div style='overflow:auto;height:200px;width:280px;margin:20px 0 0 20px;\
        background:#eee'>\
        <div style='height:60px;background:#c33'></div>\
        <div style='overflow:auto;height:100px;width:200px;margin-left:20px;\
        background:#ddf;{inner}'>\
        <div style='height:500px;background:linear-gradient(#fc3,#36c)'>\
        <p>one</p><p>two</p><p>three</p><p>four</p></div></div>\
        <div style='height:600px;background:linear-gradient(#cfc,#99f)'>\
        <p>five</p><p>six</p></div></div>\
        <div style='height:2000px;background:linear-gradient(#fcf,#9f9)'></div></body>"
    )
}

#[test]
fn a_box_in_a_scrollable_box_scrolls_with_it_on_the_compositor() {
    // Text over a gradient in another layer rounds a unit differently.
    for (inner, tolerance) in [("", 1), ("border-radius:16px", 1)] {
        let mut v = view(320, 260, 1.0, &nested_page(inner));
        let (t, commit, _) = thread_for(&mut v);
        let scene = commit.scene.clone();
        assert_eq!(scene.plan().mode, Mode::Threaded);
        // The pane's content around the inner box's groups (its backgrounds, its text) is
        // split into layers moved by the pane; the inner box's are moved by both.
        let chains: Vec<Vec<lode_gpu::NodeId>> = (0..scene.plan().layers.len())
            .map(|i| scene.scroll_chain(i).iter().map(|s| s.node).collect())
            .filter(|c: &Vec<_>| !c.is_empty())
            .collect();
        let deep = chains
            .iter()
            .find(|c| c.len() == 2)
            .unwrap_or_else(|| panic!("{inner}: {chains:?}"))
            .clone();
        let (pane, boxed) = (deep[0], deep[1]);
        t.commit(commit);
        let mut scrolled = Vec::new();
        complete_frame(&t, 0, &mut scrolled);
        let check = |t: &CompositorThread, v: &mut View, what: &str| {
            t.redraw();
            let frame = complete_frame(t, 0, &mut Vec::new());
            assert_same(&frame, &cpu(v), tolerance, &format!("{inner}: {what}"));
        };
        // Over the inner box, it scrolls; beside it, the pane does, and takes the box along.
        t.wheel_at(100, 120, 50);
        assert_eq!(box_scrolled_to(&t), (boxed, (0, 50)));
        v.scroll_layer_to(boxed, 0.0, 50.0);
        check(&t, &mut v, "the inner box scrolled");
        t.wheel_at(270, 120, 40);
        assert_eq!(box_scrolled_to(&t), (pane, (0, 40)));
        v.scroll_layer_to(pane, 0.0, 40.0);
        check(&t, &mut v, "the pane scrolled");
        // The inner box is now at y 40..140: a wheel goes to what is under the pointer.
        t.wheel_at(100, 60, 10);
        assert_eq!(box_scrolled_to(&t), (boxed, (0, 60)));
        t.wheel_at(100, 160, 10);
        assert_eq!(box_scrolled_to(&t), (pane, (0, 50)));
        v.scroll_layer_to(boxed, 0.0, 60.0);
        v.scroll_layer_to(pane, 0.0, 50.0);
        check(&t, &mut v, "both scrolled");
        // At its end the inner box hands the wheel to the pane, on the thread.
        t.wheel_at(100, 60, 5000);
        let (node, (_, max)) = box_scrolled_to(&t);
        assert_eq!(node, boxed);
        t.wheel_at(100, 60, 30);
        assert_eq!(box_scrolled_to(&t), (pane, (0, 80)));
        v.scroll_layer_to(boxed, 0.0, max as f32);
        v.scroll_layer_to(pane, 0.0, 80.0);
        check(&t, &mut v, "chained to the pane");
        assert!(scrolled.is_empty(), "{scrolled:?}");
    }
}

#[test]
fn a_box_with_a_bar_in_a_scrollable_box_scrolls_with_it_on_the_compositor() {
    // With the window's bars on, the inner box's bar is painted in the pane's scroll group, so
    // the pane is still a layer, and the thread moves the bar with its content.
    let mut v = view_with_bars(320, 260, &nested_page(""));
    let bars = v.scrollbars();
    assert_eq!(
        bars.len(),
        3,
        "the inner box's, the pane's and the page's: {bars:?}"
    );
    let (commit, vp) = commit_with_thumb(&mut v);
    let scene = commit.scene.clone();
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let chains: Vec<Vec<lode_gpu::NodeId>> = (0..scene.plan().layers.len())
        .map(|i| scene.scroll_chain(i).iter().map(|s| s.node).collect())
        .filter(|c: &Vec<_>| !c.is_empty())
        .collect();
    let deep = chains
        .iter()
        .find(|c| c.len() == 2)
        .unwrap_or_else(|| panic!("{chains:?}"))
        .clone();
    let (pane, boxed) = (deep[0], deep[1]);
    // The inner box's bar is in a layer the pane moves.
    assert!(
        chains.iter().filter(|c| c.as_slice() == [pane]).count() >= 2,
        "{chains:?}"
    );
    let t = CompositorThread::spawn(
        compositor(),
        Output::Offscreen,
        (vp.width, vp.height),
        Arc::new(|| {}),
    )
    .expect("the threads start");
    t.commit(commit);
    let mut scrolled = Vec::new();
    let first = complete_frame(&t, 0, &mut scrolled);
    assert_same(&first, &cpu(&mut v), 1, "first frame");
    // The pane's own bar (x 288..300) is outside its group: the view paints its thumb again
    // where the compositor's frame still has the old one.
    let check = |t: &CompositorThread, v: &mut View, what: &str| {
        t.redraw();
        let frame = complete_frame(t, 0, &mut Vec::new());
        let want = cpu(v);
        let (bar, rest): (Vec<_>, Vec<_>) = differences(&frame, &want, 1, EDGE)
            .into_iter()
            .partition(|(x, ..)| (286..302).contains(x));
        assert!(rest.len() <= OUTLIERS, "{what}: {rest:?}");
        assert!(
            bar.len() <= 400,
            "{what}: the pane's bar differs: {}",
            bar.len()
        );
    };
    // Over the inner box, its bar's layer above takes the wheel only where it paints.
    let boxes: std::collections::HashMap<_, _> = [(pane, (0, 40))].into_iter().collect();
    let at = scene.scroll_layer_at(100, 60, (0, 0), &boxes);
    let at = at.map(|i| {
        scene
            .scroll_chain(i)
            .iter()
            .map(|s| s.node)
            .collect::<Vec<_>>()
    });
    assert_eq!(at, Some(vec![pane, boxed]));
    t.wheel_at(270, 120, 40);
    assert_eq!(box_scrolled_to(&t), (pane, (0, 40)));
    v.scroll_layer_to(pane, 0.0, 40.0);
    check(&t, &mut v, "the pane scrolled");
    // The inner box's own bar is outside its group, which the view paints again too.
    t.wheel_at(100, 60, 30);
    assert_eq!(box_scrolled_to(&t), (boxed, (0, 30)));
    v.scroll_layer_to(boxed, 0.0, 30.0);
    // A press on the moved bar finds it where the screen shows it.
    let inner = v
        .scrollbars()
        .into_iter()
        .find(|b| b.owner.is_some() && b.track.width < 20.0 && b.track.x < 250.0)
        .expect("the inner box's bar");
    assert!(inner.track.y >= 39.0 && inner.track.y <= 41.0, "{inner:?}");
    assert!(scrolled.is_empty(), "{scrolled:?}");
}

/// An iframe at (20, 20) whose document (a band, a gradient with text, wider than the frame)
/// scrolls both ways, above a long page.
const FRAME_PAGE: &str = "<!doctype html><body style='margin:0'>\
    <iframe style='display:block;margin:20px;width:240px;height:160px;border:2px solid #333' \
    srcdoc=\"<body style='margin:0;background:#eef'><div style='height:40px;background:#c33'>\
    </div><div style='height:700px;width:400px;background:linear-gradient(#fc3,#36c)'>\
    <p>one</p><p>two</p><p>three</p></div></body>\"></iframe>\
    <div style='height:2000px;background:linear-gradient(#fcf,#9f9)'></div></body>";

/// An iframe at (20, 20) whose document holds a scrollable box (frame x 0..160, y 40..120: the
/// page's x 22..182, y 62..142 while the frame is not scrolled) above a long block.
const FRAME_BOX_PAGE: &str = "<!doctype html><body style='margin:0'>\
    <iframe style='display:block;margin:20px;width:240px;height:160px;border:2px solid #333' \
    srcdoc=\"<body style='margin:0;background:#eef'><div style='height:40px;background:#c33'>\
    </div><div style='overflow:auto;width:160px;height:80px;background:#ddf'>\
    <div style='height:300px;background:linear-gradient(#fc3,#36c)'><p>one</p><p>two</p>\
    </div></div><div style='height:600px;background:linear-gradient(#cfc,#99f)'>\
    <p>three</p></div></body>\"></iframe>\
    <div style='height:2000px;background:linear-gradient(#fcf,#9f9)'></div></body>";

#[test]
fn a_box_in_an_iframe_document_scrolls_on_the_compositor() {
    let mut v = view(320, 260, 1.0, FRAME_BOX_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let chains: Vec<Vec<lode_gpu::NodeId>> = (0..scene.plan().layers.len())
        .map(|i| scene.scroll_chain(i).iter().map(|s| s.node).collect())
        .filter(|c: &Vec<_>| !c.is_empty())
        .collect();
    let deep = chains
        .iter()
        .find(|c| c.len() == 2)
        .unwrap_or_else(|| panic!("{chains:?}"))
        .clone();
    let (frame, boxed) = (deep[0], deep[1]);
    assert!(boxed.is_alias(), "{boxed:?}");
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    let check = |t: &CompositorThread, v: &mut View, what: &str| {
        t.redraw();
        let shown = complete_frame(t, 0, &mut Vec::new());
        assert_same(&shown, &cpu(v), 1, what);
    };
    // Over the box in the frame, the box scrolls on the thread.
    t.wheel_at(100, 100, 50);
    assert_eq!(box_scrolled_to(&t), (boxed, (0, 50)));
    v.scroll_layer_to(boxed, 0.0, 50.0);
    check(&t, &mut v, "the box in the frame scrolled");
    // Beside it, the frame's document does, and takes the box along.
    t.wheel_at(220, 100, 30);
    assert_eq!(box_scrolled_to(&t), (frame, (0, 30)));
    v.scroll_layer_to(frame, 0.0, 30.0);
    check(&t, &mut v, "the frame scrolled");
    // At its end the box hands the wheel to the frame's document, then to the page.
    t.wheel_at(100, 60, 5000);
    let (node, (_, max)) = box_scrolled_to(&t);
    assert_eq!(node, boxed);
    t.wheel_at(100, 60, 20);
    assert_eq!(box_scrolled_to(&t), (frame, (0, 50)));
    v.scroll_layer_to(boxed, 0.0, max as f32);
    v.scroll_layer_to(frame, 0.0, 50.0);
    check(&t, &mut v, "chained to the frame");
    assert!(scrolled.is_empty(), "{scrolled:?}");
    // The view hit-tests what the compositor shows.
    let hit = v.hit_test(100.0, 60.0).expect("a hit");
    assert!(hit.frame.is_some(), "{hit:?}");
}

#[test]
fn an_iframe_with_scrollbars_scrolls_on_the_compositor() {
    // With scrollbars on, the frame and the box in it show bars: the frame's stay outside its
    // scroll group and the box's are in the frame's, so both are still scroll layers.
    let mut v = view_with_bars(320, 260, FRAME_BOX_PAGE);
    let (commit, vp) = commit_with_thumb(&mut v);
    let scene = commit.scene.clone();
    let deep = (0..scene.plan().layers.len())
        .map(|i| {
            scene
                .scroll_chain(i)
                .iter()
                .map(|s| s.node)
                .collect::<Vec<_>>()
        })
        .find(|c| c.len() == 2)
        .expect("the box in the frame is a scroll layer in the frame's");
    let (frame, boxed) = (deep[0], deep[1]);
    let t = CompositorThread::spawn(
        compositor(),
        Output::Offscreen,
        (vp.width, vp.height),
        Arc::new(|| {}),
    )
    .expect("the threads start");
    t.commit(commit);
    let mut scrolled = Vec::new();
    let first = complete_frame(&t, 0, &mut scrolled);
    assert_same(&first, &cpu(&mut v), 1, "first frame");
    // The view adopts the thread's offset and commits what it paints then (the bars' thumbs
    // where the offset puts them), as the shell does.
    let check = |t: &CompositorThread, v: &mut View, what: &str| {
        t.commit(commit_with_thumb(v).0);
        let shown = complete_frame(t, 0, &mut Vec::new());
        assert_same(&shown, &cpu(v), 1, what);
    };
    t.wheel_at(100, 100, 50);
    assert_eq!(box_scrolled_to(&t), (boxed, (0, 50)));
    // The frame the wheel drew, with the old scene.
    complete_frame(&t, 0, &mut scrolled);
    v.scroll_layer_to(boxed, 0.0, 50.0);
    check(&t, &mut v, "the box in the frame scrolled");
    t.wheel_at(220, 100, 30);
    assert_eq!(box_scrolled_to(&t), (frame, (0, 30)));
    complete_frame(&t, 0, &mut scrolled);
    v.scroll_layer_to(frame, 0.0, 30.0);
    check(&t, &mut v, "the frame scrolled, the box's bar with it");
    // Scrolled on the thread alone, the frame's bar stays where the frame is: only the
    // thumbs' places differ from the main thread's paint for the new offset.
    t.wheel_at(220, 100, 20);
    assert_eq!(box_scrolled_to(&t), (frame, (0, 50)));
    t.redraw();
    let shown = complete_frame(&t, 0, &mut Vec::new());
    v.scroll_layer_to(frame, 0.0, 50.0);
    let want = cpu(&mut v);
    let (bars, rest): (Vec<_>, Vec<_>) = differences(&shown, &want, 1, EDGE)
        .into_iter()
        .partition(|(x, ..)| (174..184).contains(x) || (254..264).contains(x));
    assert!(rest.len() <= OUTLIERS, "{rest:?}");
    assert!(bars.len() <= 600, "{}", bars.len());
    assert!(scrolled.is_empty(), "{scrolled:?}");
}

/// An iframe at (20, 20) whose document holds another iframe (frame x 0..160, y 40..120: the
/// page's x 22..182, y 62..142 while the outer frame is not scrolled) above a long block.
const NESTED_FRAME_PAGE: &str = "<!doctype html><body style='margin:0'>\
    <iframe style='display:block;margin:20px;width:240px;height:160px;border:2px solid #333' \
    srcdoc=\"<body style='margin:0;background:#eef'><div style='height:40px;background:#c33'>\
    </div><iframe style='display:block;border:0;width:160px;height:80px' srcdoc='&lt;body \
    style=margin:0&gt;&lt;div style=height:300px;background:linear-gradient(#fc3,#36c)&gt;\
    &lt;p&gt;one&lt;p&gt;two&lt;/div&gt;'></iframe>\
    <div style='height:600px;background:linear-gradient(#cfc,#99f)'><p>three</p></div></body>\">\
    </iframe><div style='height:2000px;background:linear-gradient(#fcf,#9f9)'></div></body>";

#[test]
fn an_iframe_in_an_iframe_scrolls_on_the_compositor() {
    let mut v = view(320, 260, 1.0, NESTED_FRAME_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let deep = (0..scene.plan().layers.len())
        .map(|i| {
            scene
                .scroll_chain(i)
                .iter()
                .map(|s| s.node)
                .collect::<Vec<_>>()
        })
        .find(|c| c.len() == 2)
        .expect("the nested frame is a scroll layer in the outer one's");
    let (frame, nested) = (deep[0], deep[1]);
    assert!(nested.is_alias(), "{nested:?}");
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    let check = |t: &CompositorThread, v: &mut View, what: &str| {
        t.redraw();
        let shown = complete_frame(t, 0, &mut Vec::new());
        assert_same(&shown, &cpu(v), 1, what);
    };
    // Over the nested frame, its document scrolls on the thread.
    t.wheel_at(100, 100, 50);
    assert_eq!(box_scrolled_to(&t), (nested, (0, 50)));
    v.scroll_layer_to(nested, 0.0, 50.0);
    check(&t, &mut v, "the nested frame scrolled");
    // Beside it, the outer frame's document does, and takes the nested one along.
    t.wheel_at(220, 100, 30);
    assert_eq!(box_scrolled_to(&t), (frame, (0, 30)));
    v.scroll_layer_to(frame, 0.0, 30.0);
    check(&t, &mut v, "the outer frame scrolled");
    // At its end the nested frame hands the wheel to the outer one.
    t.wheel_at(100, 60, 5000);
    let (node, (_, max)) = box_scrolled_to(&t);
    assert_eq!(node, nested);
    t.wheel_at(100, 60, 20);
    assert_eq!(box_scrolled_to(&t), (frame, (0, 50)));
    v.scroll_layer_to(nested, 0.0, max as f32);
    v.scroll_layer_to(frame, 0.0, 50.0);
    check(&t, &mut v, "chained to the outer frame");
    assert!(scrolled.is_empty(), "{scrolled:?}");
    let hit = v.hit_test(100.0, 60.0).expect("a hit");
    assert_eq!(
        hit.frame.map(|f| f.depth),
        Some(2),
        "the nested frame's document"
    );
}

#[test]
fn an_iframe_document_scrolls_on_the_compositor() {
    let mut v = view(320, 260, 1.0, FRAME_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let frame = (0..scene.plan().layers.len())
        .map(|i| {
            scene
                .scroll_chain(i)
                .iter()
                .map(|s| s.node)
                .collect::<Vec<_>>()
        })
        .find(|c| !c.is_empty())
        .expect("the frame's document is a scroll layer");
    assert_eq!(frame.len(), 1);
    let frame = frame[0];
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    let check = |t: &CompositorThread, v: &mut View, scroll_y: i32, what: &str| {
        t.redraw();
        let shown = complete_frame(t, scroll_y, &mut Vec::new());
        assert_same(&shown, &cpu(v), 1, what);
    };
    // Over the frame its document scrolls, both ways, on the thread.
    t.wheel_at(100, 100, 50);
    assert_eq!(box_scrolled_to(&t), (frame, (0, 50)));
    v.scroll_layer_to(frame, 0.0, 50.0);
    check(&t, &mut v, 0, "the frame scrolled down");
    t.wheel(100, 100, 30, 0, false);
    assert_eq!(box_scrolled_to(&t), (frame, (30, 50)));
    v.scroll_layer_to(frame, 30.0, 50.0);
    check(&t, &mut v, 0, "the frame scrolled sideways");
    // Beside it, the page scrolls.
    t.wheel_at(300, 240, 20);
    assert_eq!(next_wheel(&t), ((0, 20), true));
    complete_frame(&t, 20, &mut scrolled);
    assert_eq!(scrolled, [20]);
    // At its end the frame hands the wheel on to the page.
    t.wheel_at(100, 100, 5000);
    let (node, (_, max)) = box_scrolled_to(&t);
    assert_eq!(node, frame);
    t.wheel_at(100, 100, 30);
    assert_eq!(next_wheel(&t), ((0, 30), true));
    complete_frame(&t, 50, &mut scrolled);
    assert_eq!(scrolled, [20, 50]);
    v.scroll_layer_to(frame, 30.0, max as f32);
    v.scroll_page_to(50.0);
    check(&t, &mut v, 50, "the frame at its end, the page scrolled");
}

/// An iframe at (20, 20) whose document has a sticky header above a long gradient with text.
const FRAME_STICKY_PAGE: &str = "<!doctype html><body style='margin:0'>\
    <iframe style='display:block;margin:20px;width:240px;height:160px;border:2px solid #333' \
    srcdoc=\"<body style='margin:0;background:#eef'><p>above</p><div style='position:sticky;\
    top:0;height:30px;background:#c33'>head</div><div style='height:700px;\
    background:linear-gradient(#fc3,#36c)'><p>one</p><p>two</p><p>three</p></div></body>\">\
    </iframe><div style='height:2000px;background:linear-gradient(#fcf,#9f9)'></div></body>";

#[test]
fn an_iframe_with_a_sticky_header_scrolls_on_the_compositor() {
    // The header is a layer inside the frame's scroll layer: scrolled on the thread alone, it
    // first moves with the document and then stays at the top of the frame.
    let mut v = view(320, 260, 1.0, FRAME_STICKY_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let frames: Vec<_> = (0..scene.plan().layers.len())
        .filter(|&i| !scene.scroll_chain(i).is_empty())
        .collect();
    assert!(frames.len() >= 2, "the header is a layer of its own");
    assert!(
        frames
            .iter()
            .any(|&i| !scene.plan().layers[i].stickies.is_empty()),
        "{:?}",
        scene.plan().layers
    );
    let frame = scene.scroll_chain(frames[0])[0].node;
    t.commit(commit);
    let mut scrolled = Vec::new();
    let first = complete_frame(&t, 0, &mut scrolled);
    assert_same(&first, &cpu(&mut v), 1, "first frame");
    let mut at = 0;
    for dy in [10, 30, 100] {
        at += dy;
        t.wheel_at(100, 100, dy);
        assert_eq!(box_scrolled_to(&t), (frame, (0, at)));
        t.redraw();
        let shown = complete_frame(&t, 0, &mut Vec::new());
        v.scroll_layer_to(frame, 0.0, at as f32);
        assert_same(&shown, &cpu(&mut v), 1, &format!("the frame at {at}"));
    }
    assert!(scrolled.is_empty(), "{scrolled:?}");
}

#[test]
fn an_iframe_with_a_fixed_header_scrolls_on_the_compositor() {
    // The header and the corner box stay in the frame while the thread scrolls it.
    let page = "<!doctype html><body style='margin:0'>\
        <iframe style='display:block;margin:20px;width:240px;height:160px;border:2px solid #333' \
        srcdoc=\"<body style='margin:0;background:#eef'><div style='overflow:hidden;height:9px'>\
        <div style='position:fixed;top:0;left:0;right:0;height:30px;background:#c33'>head</div>\
        </div><div style='height:700px;background:linear-gradient(#fc3,#36c)'><p>one</p></div>\
        <div style='position:fixed;bottom:4px;right:4px;width:20px;height:20px;\
        background:#3c3'></div></body>\">\
        </iframe><div style='height:2000px;background:linear-gradient(#fcf,#9f9)'></div></body>";
    let mut v = view(320, 260, 1.0, page);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let frame = (0..scene.plan().layers.len())
        .find_map(|i| scene.scroll_chain(i).first().map(|b| b.node))
        .expect("the frame is a scroll layer");
    t.commit(commit);
    let first = complete_frame(&t, 0, &mut Vec::new());
    assert_same(&first, &cpu(&mut v), 1, "first frame");
    let mut at = 0;
    for dy in [10, 30, 400] {
        at += dy;
        t.wheel_at(100, 100, dy);
        assert_eq!(box_scrolled_to(&t), (frame, (0, at)));
        t.redraw();
        let shown = complete_frame(&t, 0, &mut Vec::new());
        v.scroll_layer_to(frame, 0.0, at as f32);
        assert_same(&shown, &cpu(&mut v), 1, &format!("the frame at {at}"));
        // The header (at 22, 22 in the window) is where it was.
        let i = ((40 * shown.width + 200) * 4) as usize;
        assert_eq!(shown.rgba[i..i + 3], [0xcc, 0x33, 0x33], "at {at}");
    }
}

/// A scrollable box (x 20..220, y 20..170) with a sticky header between a band and a long
/// gradient with text, above a long page.
const BOX_STICKY_PAGE: &str = "<!doctype html><body style='margin:0'>\
    <div style='overflow:auto;margin:20px;width:200px;height:150px;background:#eef'>\
    <p>above</p><div style='position:sticky;top:0;height:30px;background:#c33'>head</div>\
    <div style='height:700px;background:linear-gradient(#fc3,#36c)'><p>one</p><p>two</p>\
    </div></div><div style='height:2000px;background:linear-gradient(#fcf,#9f9)'></div></body>";

#[test]
fn a_box_with_a_sticky_header_scrolls_on_the_compositor() {
    let mut v = view(320, 260, 1.0, BOX_STICKY_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    assert_eq!(scene.plan().mode, Mode::Threaded);
    let layers: Vec<_> = (0..scene.plan().layers.len())
        .filter(|&i| !scene.scroll_chain(i).is_empty())
        .collect();
    assert!(
        layers
            .iter()
            .any(|&i| !scene.plan().layers[i].stickies.is_empty()),
        "the header is a layer in the box's"
    );
    let node = scene.scroll_chain(layers[0])[0].node;
    t.commit(commit);
    let mut scrolled = Vec::new();
    let first = complete_frame(&t, 0, &mut scrolled);
    assert_same(&first, &cpu(&mut v), 1, "first frame");
    let mut at = 0;
    for dy in [10, 30, 100] {
        at += dy;
        t.wheel_at(100, 100, dy);
        assert_eq!(box_scrolled_to(&t), (node, (0, at)));
        t.redraw();
        let shown = complete_frame(&t, 0, &mut Vec::new());
        v.scroll_layer_to(node, 0.0, at as f32);
        assert_same(&shown, &cpu(&mut v), 1, &format!("the box at {at}"));
    }
    assert!(scrolled.is_empty(), "{scrolled:?}");
}

#[test]
fn a_smooth_wheel_over_a_scroll_layer_glides_the_box() {
    let mut v = view(320, 240, 1.0, BOX_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    t.smooth_wheel_at(100, 100, 60);
    t.smooth_wheel_at(100, 100, 30);
    // Every step goes down, one sequence number after another, to where both wheels lead.
    let mut steps = Vec::new();
    let node = loop {
        let (node, y, seq) = box_scrolled(&t);
        steps.push((y, seq));
        if y == 90 {
            break node;
        }
    };
    assert!(steps.len() > 1, "{steps:?}");
    assert!(
        steps.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1),
        "{steps:?}"
    );
    t.redraw();
    let frame = complete_frame(&t, 0, &mut scrolled);
    assert!(scrolled.is_empty(), "the page stays: {scrolled:?}");
    v.scroll_layer_to(node, 0.0, 90.0);
    assert_same(&frame, &cpu(&mut v), 0, "after the box's glide");
    // An instant wheel during a glide starts from where the glide was going.
    t.smooth_wheel_at(100, 100, 100);
    t.wheel_at(100, 100, -50);
    let mut last = 0;
    while last != 140 {
        last = box_scrolled(&t).1;
        assert!(last <= 190, "{last}");
    }
}

#[test]
fn scroll_keys_for_a_focused_element_in_a_box_glide_the_box_then_the_page() {
    let mut v = view(320, 240, 1.0, BOX_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    let layer = (0..scene.plan().layers.len())
        .find_map(|i| scene.scroll_layer(i))
        .expect("a scroll layer");
    let (node, max) = (layer.node, scene.scroll_box_max(layer).1);
    t.commit(commit);
    complete_frame(&t, 0, &mut Vec::new());
    // The box glides by a line, step by step.
    t.key_scroll_box(node, 40, true);
    let mut steps = Vec::new();
    while steps.last() != Some(&40) {
        let (n, y, _) = box_scrolled(&t);
        assert_eq!(n, node);
        steps.push(y);
    }
    assert!(steps.windows(2).all(|w| w[0] < w[1]), "{steps:?}");
    // End goes to the box's end and no further.
    t.key_scroll_box(node, 1_000_000, false);
    while box_scrolled(&t).1 != max {}
    t.key_scroll_box(node, 1_000_000, false);
    // At its end a line goes on to the page, which glides there.
    t.key_scroll_box(node, 40, true);
    let to = loop {
        match next_event(&t) {
            CompositorEvent::Scrolled { scroll_y, .. } if scroll_y == 40 => break scroll_y,
            CompositorEvent::BoxScrolled { scroll_y, .. } => assert_eq!(scroll_y, max),
            CompositorEvent::Failed(e) => panic!("{e}"),
            _ => {}
        }
    };
    assert_eq!(to, 40);
    // A box the scene does not have moves nothing.
    t.key_scroll_box(lode_gpu::NodeId::alias(9_999), 40, true);
    t.redraw();
    complete_frame(&t, 40, &mut Vec::new());
}

#[test]
fn a_box_glides_to_the_offset_script_asked_for() {
    let mut v = view(320, 240, 1.0, BOX_PAGE);
    let (t, commit, _) = thread_for(&mut v);
    let scene = commit.scene.clone();
    let layer = (0..scene.plan().layers.len())
        .find_map(|i| scene.scroll_layer(i))
        .expect("a scroll layer");
    let (node, max) = (layer.node, scene.scroll_box_max(layer).1);
    t.commit(commit);
    complete_frame(&t, 0, &mut Vec::new());
    // The box glides to the offset, step by step, and the page stays.
    t.glide_box_to(node, 0, 90);
    let mut steps = Vec::new();
    while steps.last() != Some(&90) {
        let (n, y, _) = box_scrolled(&t);
        assert_eq!(n, node);
        steps.push(y);
    }
    assert!(
        steps.len() > 1 && steps.windows(2).all(|w| w[0] < w[1]),
        "{steps:?}"
    );
    // Back up, and past its end only as far as the end.
    t.glide_box_to(node, 0, 30);
    while box_scrolled(&t).1 != 30 {}
    t.glide_box_to(node, 0, 1_000_000);
    while box_scrolled(&t).1 != max {}
    // A box the scene does not have moves nothing.
    t.glide_box_to(lode_gpu::NodeId::alias(9_999), 0, 40);
    t.redraw();
    complete_frame(&t, 0, &mut Vec::new());
}

#[test]
fn a_scroll_layer_keeps_its_tiles_when_the_view_scrolls_the_box() {
    let mut v = view(320, 240, 1.0, BOX_PAGE);
    let (scene, vp, fonts) = scene_of(&mut v);
    let node = (0..scene.plan().layers.len())
        .find_map(|i| scene.scroll_layer(i).map(|s| s.node))
        .expect("a scroll layer");
    let mut c = compositor();
    c.set_scene(scene);
    c.render(&fonts, vp, TILE_SIZE).unwrap();
    let uploaded = c.stats().tiles_uploaded;
    for y in [30.0, 75.0, 140.0] {
        v.scroll_layer_to(node, 0.0, y);
        let reference = cpu(&mut v);
        let (scene, _, _) = scene_of(&mut v);
        c.set_scene(scene);
        let out = c.composite(vp).unwrap();
        assert!(out.missing.is_empty(), "offset {y}: {:?}", out.missing);
        // The gradient of the box rounds a few pixels differently at another offset.
        assert_same(&out.frame, &reference, 1, &format!("offset {y}"));
    }
    // The box's content was rasterized once, unscrolled: no tile was painted again.
    assert_eq!(c.stats().tiles_uploaded, uploaded);
}

#[test]
fn the_compositor_thread_scrolls_without_the_view() {
    let mut v = view(320, 240, 1.0, PAGE);
    let (t, commit, vp) = thread_for(&mut v);
    let limit = commit
        .scroll_limit
        .expect("a plain page scrolls on the compositor");
    let (scene, fonts) = (commit.scene.clone(), commit.fonts.clone().unwrap());
    t.commit(commit);
    let mut scrolled = Vec::new();
    let first = complete_frame(&t, 0, &mut scrolled);
    assert_exact(&first, &scene, &fonts, vp, 0, "first frame");
    // The view is not asked for anything: the thread scrolls, rasterizes and draws by itself.
    t.scroll_by(150);
    let frame = complete_frame(&t, 150, &mut scrolled);
    assert_eq!(scrolled, [150]);
    let at = Viewport {
        scroll_y: 150,
        ..vp
    };
    assert_exact(&frame, &scene, &fonts, at, 0, "scrolled by the thread");
    // Past the end it stops at the limit; the view then adopts the offset.
    t.scroll_by(1 << 20);
    let _ = complete_frame(&t, limit, &mut scrolled);
    assert_eq!(scrolled, [150, limit]);
    v.scroll_page_to(limit as f32);
    assert_eq!(v.scroll_y(), limit as f32);
}

#[test]
fn a_wheel_over_a_scrollable_box_goes_back_to_the_view() {
    let long = "<div style='height:2000px'></div>";
    let mut v = view(
        320,
        240,
        1.0,
        &format!(
            "<body style='margin:0'><div style='overflow:auto;height:100px;margin-top:200px'>\
             {long}</div>{long}</body>"
        ),
    );
    let s = v.paint_snapshot().expect("a page");
    let (t, commit, _) = thread_for(&mut v);
    let r = s.wheel_regions[0];
    let commit = Commit {
        wheel_regions: vec![(
            r.x as i32,
            r.y as i32,
            (r.x + r.width) as i32,
            (r.y + r.height) as i32,
        )],
        ..commit
    };
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    let wheel = |t: &CompositorThread| loop {
        if let CompositorEvent::Wheel { taken, .. } = next_event(t) {
            return taken;
        }
    };
    // Above the box: the thread scrolls the page. The box moves up with it and is then under
    // the pointer, but the wheel goes on scrolling the page.
    t.wheel_at(10, 100, 110);
    t.wheel_at(12, 97, 10);
    assert!(wheel(&t));
    assert!(wheel(&t), "the page keeps the wheel");
    complete_frame(&t, 120, &mut scrolled);
    // With the pointer moved it is a new scroll, which the box takes.
    t.wheel_at(10, 115, 40);
    assert!(!wheel(&t), "the box takes the wheel");
    // Below it again, the page.
    t.wheel_at(10, 230, 40);
    assert!(wheel(&t));
    complete_frame(&t, 160, &mut scrolled);
    // The two quick ones may be reported as one.
    scrolled.retain(|&y| y != 110);
    assert_eq!(scrolled, [120, 160]);
    // A pause ends it too.
    std::thread::sleep(std::time::Duration::from_millis(600));
    t.wheel_at(10, 100, 40);
    assert!(!wheel(&t), "a new scroll");
}

#[test]
fn a_wheel_over_a_scrollable_box_in_a_sticky_header_goes_back_to_the_view() {
    let long = "<div style='height:2000px'></div>";
    let mut v = view(
        320,
        240,
        1.0,
        &format!(
            "<body style='margin:0'><div style='height:100px'></div>\
             <div style='position:sticky;top:0'>\
             <div style='overflow:auto;height:50px'>{long}</div></div>{long}</body>"
        ),
    );
    let s = v.paint_snapshot().expect("a page");
    let (t, commit, _) = thread_for(&mut v);
    let (r, shift) = s.sticky_wheel_regions[0];
    let commit = Commit {
        sticky_wheel_regions: vec![(
            (
                r.x as i32,
                r.y as i32,
                (r.x + r.width) as i32,
                (r.y + r.height) as i32,
            ),
            shift,
        )],
        ..commit
    };
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    let wheel = |t: &CompositorThread| loop {
        if let CompositorEvent::Wheel { taken, .. } = next_event(t) {
            return taken;
        }
    };
    // Over the box at its place in flow (100..150): the view takes it.
    t.wheel_at(10, 120, 40);
    assert!(!wheel(&t), "the box takes the wheel");
    // Above it, the page.
    t.wheel_at(10, 50, 300);
    assert!(wheel(&t));
    complete_frame(&t, 300, &mut scrolled);
    // The header sticks at the top: the box is at 0..50 of the viewport, not where the page
    // took its place in flow.
    t.wheel_at(10, 20, 40);
    assert!(!wheel(&t), "the stuck box takes the wheel");
    t.wheel_at(10, 120, 40);
    assert!(wheel(&t));
    complete_frame(&t, 340, &mut scrolled);
    assert_eq!(scrolled, [300, 340]);
}

#[test]
fn a_wheel_over_a_scrollable_box_in_a_fixed_box_goes_back_to_the_view() {
    let long = "<div style='height:2000px'></div>";
    let mut v = view(
        320,
        240,
        1.0,
        &format!(
            "<body style='margin:0'><div style='position:fixed;top:100px;left:0;width:200px'>\
             <div style='overflow:auto;height:50px'>{long}</div></div>{long}</body>"
        ),
    );
    let s = v.paint_snapshot().expect("a page");
    let (t, commit, _) = thread_for(&mut v);
    let r = s.viewport_wheel_regions[0];
    let commit = Commit {
        viewport_wheel_regions: vec![(
            r.x as i32,
            r.y as i32,
            (r.x + r.width) as i32,
            (r.y + r.height) as i32,
        )],
        ..commit
    };
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    let wheel = |t: &CompositorThread| loop {
        if let CompositorEvent::Wheel { taken, .. } = next_event(t) {
            return taken;
        }
    };
    t.wheel_at(10, 120, 40);
    assert!(!wheel(&t), "the box takes the wheel");
    t.wheel_at(10, 50, 300);
    assert!(wheel(&t));
    complete_frame(&t, 300, &mut scrolled);
    // The box stayed in the viewport while the page moved.
    t.wheel_at(10, 120, 40);
    assert!(!wheel(&t), "the box still takes the wheel");
    t.wheel_at(250, 120, 40);
    assert!(wheel(&t));
    complete_frame(&t, 340, &mut scrolled);
    assert_eq!(scrolled, [300, 340]);
}

#[test]
fn a_smooth_wheel_glides_to_its_offset_and_a_second_one_adds_to_it() {
    let mut v = view(320, 240, 1.0, PAGE);
    let (t, commit, vp) = thread_for(&mut v);
    let (scene, fonts) = (commit.scene.clone(), commit.fonts.clone().unwrap());
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    t.smooth_wheel_at(10, 100, 120);
    t.smooth_wheel_at(10, 100, 80);
    let frame = complete_frame(&t, 200, &mut scrolled);
    // Every step went down, and the glide ended where both wheels together lead.
    assert!(scrolled.windows(2).all(|w| w[0] < w[1]), "{scrolled:?}");
    assert_eq!(scrolled.last(), Some(&200));
    let at = Viewport {
        scroll_y: 200,
        ..vp
    };
    assert_exact(&frame, &scene, &fonts, at, 0, "after the glide");
    // An instant scroll during a glide starts from where the glide was going.
    t.smooth_wheel_at(10, 100, 100);
    t.scroll_by(-50);
    complete_frame(&t, 250, &mut scrolled);
    assert_eq!(scrolled.last(), Some(&250));
    // A scroll key (Home) glides too, and stops at the start.
    t.smooth_scroll_by(-10_000);
    complete_frame(&t, 0, &mut scrolled);
    assert_eq!(scrolled.last(), Some(&0));
    // So does a smooth scroll script asked for, to its target, step by step.
    scrolled.clear();
    t.glide_to(180);
    complete_frame(&t, 180, &mut scrolled);
    assert_eq!(scrolled.last(), Some(&180));
    assert!(scrolled.len() > 1, "{scrolled:?}");
    assert!(scrolled.windows(2).all(|w| w[0] < w[1]), "{scrolled:?}");
}

#[test]
fn a_stale_commit_does_not_undo_the_threads_scrolling() {
    let mut v = view(320, 240, 1.0, PAGE);
    let (t, commit, vp) = thread_for(&mut v);
    let (scene, fonts) = (commit.scene.clone(), commit.fonts.clone().unwrap());
    t.commit(commit.clone());
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    t.scroll_by(200);
    complete_frame(&t, 200, &mut scrolled);
    // The main thread commits again before it has heard of the scroll: the offset stays.
    t.commit(commit.clone());
    t.redraw();
    let frame = complete_frame(&t, 200, &mut scrolled);
    let at = Viewport {
        scroll_y: 200,
        ..vp
    };
    assert_exact(&frame, &scene, &fonts, at, 0, "kept the thread's offset");
    // Once the view has seen the scroll, it leads again, even to another offset (a script
    // or a key scrolled it after it adopted the thread's).
    t.commit(Commit {
        scroll: (0, 40),
        seen: 1,
        ..commit
    });
    let frame = complete_frame(&t, 40, &mut scrolled);
    let at = Viewport { scroll_y: 40, ..vp };
    assert_exact(&frame, &scene, &fonts, at, 0, "the view scrolled itself");
    assert_eq!(scrolled, [200]);
}

#[test]
fn pages_the_view_must_scroll_give_no_scroll_limit() {
    let long = "<div style='height:2000px'>long</div>";
    let cases = [
        ("a plain page", format!("<body>{long}</body>"), true),
        (
            "a scrollable box (a wheel region)",
            format!("<div style='overflow:auto;height:50px'>{long}</div>{long}"),
            true,
        ),
        (
            "a scrollable box under a transform (its bounds are the region)",
            format!(
                "<div style='transform:rotate(3deg)'>\
                 <div style='overflow:auto;height:50px'>{long}</div></div>{long}"
            ),
            true,
        ),
        (
            "a scrollable box in a fixed box (a viewport region)",
            format!(
                "<div style='position:fixed;top:0'>\
                 <div style='overflow:auto;height:50px'>{long}</div></div>{long}"
            ),
            true,
        ),
        (
            "a scrollable box under a transform that cannot be painted",
            format!(
                "<div style='transform:scale(0)'>\
                 <div style='overflow:auto;height:50px'>{long}</div></div>{long}"
            ),
            false,
        ),
        (
            "a box in a fixed box that fits (the wheel goes on to the page)",
            "<div style='position:fixed;top:0'>\
             <div style='overflow:auto;height:50px'>short</div></div>\
             <div style='height:2000px'></div>"
                .to_string(),
            true,
        ),
        (
            "a box in a fixed box that scrolls only sideways",
            format!(
                "<div style='position:fixed;top:0'>\
                 <div style='overflow-x:auto;overflow-y:hidden;width:100px'>\
                 <div style='width:400px'>wide</div></div></div>{long}"
            ),
            true,
        ),
        (
            "a box in a fixed box that fits but keeps the wheel (a viewport region)",
            "<div style='position:fixed;top:0'>\
             <div style='overflow:auto;overscroll-behavior:contain;height:50px'>short</div></div>\
             <div style='height:2000px'></div>"
                .to_string(),
            true,
        ),
        (
            "a hidden overflow box (not user-scrollable)",
            format!("<div style='overflow:hidden;height:50px'>{long}</div>{long}"),
            true,
        ),
        (
            "a sticky box (a layer of its own)",
            format!("<div style='position:sticky;top:0'>head</div>{long}"),
            true,
        ),
        (
            "content-visibility: auto (the compositor's paint keeps every box's contents)",
            format!(
                "<div style='position:sticky;top:0'>head</div>\
                 <section style='content-visibility:auto'>{long}</section>\
                 <section style='content-visibility:auto'>{long}</section>"
            ),
            true,
        ),
        (
            "a sticky box in a sticky box (layers of their own)",
            format!(
                "<div style='position:sticky;top:0'>                 <div style='position:sticky;top:5px'>head</div></div>{long}"
            ),
            true,
        ),
        (
            "sticky boxes nested deeper than the compositor composes",
            format!(
                "{}head{}{long}",
                "<div style='position:sticky;top:0'>".repeat(5),
                "</div>".repeat(5)
            ),
            false,
        ),
        (
            "a scrollable box in a sticky box (its region moves with it)",
            format!(
                "<div style='position:sticky;top:0'>                 <div style='overflow:auto;height:50px'>{long}</div></div>{long}"
            ),
            true,
        ),
        (
            "an iframe in a sticky box (its document and wheel region move with it)",
            format!(
                "<div style='position:sticky;top:0'><iframe srcdoc='<p>x'></iframe></div>{long}"
            ),
            true,
        ),
        (
            "a scrollable box that fits in a sticky box",
            "<div style='position:sticky;top:0'>\
             <div style='overflow:auto;height:50px'>short</div></div>\
             <div style='height:2000px'></div>"
                .to_string(),
            true,
        ),
        (
            "a sticky box in a transformed box",
            format!(
                "<div style='transform:translateX(1px)'>                 <div style='position:sticky;top:0'>head</div></div>{long}"
            ),
            false,
        ),
        (
            "a sticky box in a scrollable box (it does not follow the page)",
            format!(
                "<div style='overflow:hidden;height:50px'>                 <div style='position:sticky;top:0'>head</div>{long}</div>{long}"
            ),
            true,
        ),
        (
            "viewport snapping",
            format!("<html style='scroll-snap-type:y mandatory'><body>{long}</body></html>"),
            false,
        ),
        (
            "an iframe (a wheel region)",
            format!("<iframe srcdoc='<p>x'></iframe>{long}"),
            true,
        ),
        (
            "an iframe under a transform (its bounds are the region)",
            format!(
                "<div style='transform:scale(0.5)'><iframe srcdoc='<p>x'></iframe></div>{long}"
            ),
            true,
        ),
    ];
    for (what, html, compositor) in cases {
        let mut v = view(300, 200, 1.0, &html);
        let s = v.paint_snapshot().expect("a page");
        assert_eq!(s.scroll_limit.is_some(), compositor, "{what}: {s:?}");
        if let Some(max) = s.scroll_limit {
            assert!(max > 1000.0, "{what}: {max}");
        }
    }
    // The box's visible padding box is where a wheel goes to the view.
    let mut v = view(
        300,
        200,
        1.0,
        &format!(
            "<body style='margin:0'><div style='overflow:auto;height:50px;margin-top:30px'>\
             {long}</div>{long}</body>"
        ),
    );
    let s = v.paint_snapshot().expect("a page");
    assert_eq!(s.wheel_regions.len(), 1, "{s:?}");
    let r = s.wheel_regions[0];
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 30.0, 300.0, 50.0));
    // A box in a fixed box is a viewport region; under a transform, its transformed bounds,
    // and none when those are out of view (a drawer moved out to the left).
    let mut v = view(
        300,
        200,
        1.0,
        &format!(
            "<body style='margin:0'><div style='position:fixed;top:30px;left:0;width:120px'>\
             <div style='overflow:auto;height:50px'>{long}</div></div>\
             <div style='position:fixed;top:0;left:0;width:100px;height:200px;\
             transform:translateX(-100%);overflow:auto'>{long}</div>{long}</body>"
        ),
    );
    v.send_input(InputEvent::Wheel { delta_y: 500.0 });
    let s = v.paint_snapshot().expect("a page");
    assert!(s.scroll_limit.is_some(), "{s:?}");
    assert!(s.wheel_regions.is_empty(), "{s:?}");
    let mut r: Vec<_> = s
        .viewport_wheel_regions
        .iter()
        .map(|r| (r.x, r.y, r.width, r.height))
        .collect();
    r.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(r, [(0.0, 30.0, 120.0, 50.0)]);
    // So is an iframe's border box (its document takes the wheel first), clipped by the box
    // around it.
    let mut v = view(
        300,
        200,
        1.0,
        &format!(
            "<body style='margin:0'><div style='margin-top:40px;height:60px;overflow:hidden'>             <iframe srcdoc='<p style=height:300px>x' style='display:block;width:100px;height:100px;border:2px solid'>             </iframe></div>{long}</body>"
        ),
    );
    let s = v.paint_snapshot().expect("a page");
    assert!(s.scroll_limit.is_some(), "{s:?}");
    assert_eq!(s.wheel_regions.len(), 1, "{s:?}");
    let r = s.wheel_regions[0];
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 40.0, 104.0, 60.0));
    // A script listener that may cancel `wheel` keeps the scrolling on the view; passive ones
    // see the wheel afterwards.
    let scripted = [
        (
            "no wheel listener",
            "addEventListener('scroll', () => {})",
            true,
        ),
        (
            "a passive listener",
            "document.getElementById('d').addEventListener('wheel', () => {}, {passive: true})",
            true,
        ),
        (
            "window's default passive value",
            "addEventListener('wheel', e => e.preventDefault())",
            true,
        ),
        (
            "the body's default passive value",
            "document.body.addEventListener('mousewheel', () => {}, {})",
            true,
        ),
        (
            "an explicitly blocking window listener",
            "addEventListener('wheel', e => e.preventDefault(), {passive: false})",
            false,
        ),
        (
            "a listener on an element (a wheel region)",
            "document.getElementById('d').addEventListener('wheel', () => {})",
            true,
        ),
        (
            "a blocking listener on the document element",
            "document.documentElement.addEventListener('wheel', () => {}, {passive: false})",
            false,
        ),
        (
            "a removed listener",
            "const f = () => {}; const d = document.getElementById('d');\
             d.addEventListener('wheel', f); d.removeEventListener('wheel', f)",
            true,
        ),
        (
            "an onwheel property",
            "document.body.onwheel = () => {}",
            false,
        ),
        (
            "a cleared onwheel property",
            "document.body.onwheel = () => {}; document.body.onwheel = null",
            true,
        ),
    ];
    for (what, script, compositor) in scripted {
        let mut v = scripted_view(&format!(
            "<body><div id=d style='height:2000px'></div><script>{script}</script></body>"
        ));
        let s = v.paint_snapshot().expect("a page");
        assert_eq!(s.scroll_limit.is_some(), compositor, "{what}: {s:?}");
    }
    // A caret is placed by the tree, after the list: sticky boxes stay on the compositor with
    // the focused field outside them or inside one (its caret is in a sticky group with the
    // box's shift), but not with an editing host focused (its caret can be anywhere in it).
    let long = "<div style='height:2000px'>long</div>";
    let focused = [
        (
            "a focused field outside a sticky box",
            format!("<input id=f autofocus><div style='position:sticky;top:0'>head</div>{long}"),
            true,
        ),
        (
            "a focused field in a sticky box",
            format!("<div style='position:sticky;top:0'><input id=f autofocus></div>{long}"),
            true,
        ),
        (
            "a focused editing host",
            format!(
                "<div id=f contenteditable autofocus>\
                 <div style='position:sticky;top:0'>head</div>{long}</div>"
            ),
            false,
        ),
    ];
    for (what, html, compositor) in focused {
        let mut v = scripted_view(&format!("{html}<script>1</script>"));
        assert_eq!(v.focused_id().as_deref(), Some("f"), "{what}");
        // Typing paints again, with the caret.
        v.send_input(InputEvent::Text { text: "a".into() });
        let s = v.paint_snapshot().expect("a page");
        assert_eq!(s.scroll_limit.is_some(), compositor, "{what}: {s:?}");
    }
    // A handler content attribute counts before its handler exists.
    let mut v =
        scripted_view("<div onwheel='return false' style='height:2000px'></div><script>1</script>");
    assert_eq!(v.paint_snapshot().expect("a page").wheel_regions.len(), 1);
    let mut v = scripted_view(
        "<body onwheel='return false'><div style='height:2000px'></div><script>1</script>",
    );
    assert_eq!(v.paint_snapshot().expect("a page").scroll_limit, None);
}

fn scripted_view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://gpu.test/").unwrap());
    v.drain_events();
    v
}

#[test]
fn a_main_thread_scene_ignores_scroll_deltas() {
    let mut v = view(
        300,
        200,
        1.0,
        "<div style='transform:translateX(1px)'><div style='position:sticky;top:4px'>head</div></div>\
         <div style='height:2000px'></div>",
    );
    let (t, commit, _) = thread_for(&mut v);
    assert_eq!(commit.scroll_limit, None);
    t.commit(commit);
    let mut scrolled = Vec::new();
    complete_frame(&t, 0, &mut scrolled);
    t.scroll_by(100);
    t.redraw();
    complete_frame(&t, 0, &mut scrolled);
    assert!(scrolled.is_empty(), "{scrolled:?}");
}

/// A view with the overlay scrollbars the shell's window shows.
fn view_with_bars(width: u32, height: u32, html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        show_scrollbars: true,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width,
            height,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://gpu.test/").unwrap());
    v.drain_events();
    v
}

/// The commit for the view as it is now, with its scrollbar thumb as a layer of its own.
fn commit_with_thumb(v: &mut View) -> (Commit, Viewport) {
    let s = v.paint_snapshot().expect("a page");
    let thumb = s.thumb.expect("the page's bar is a movable thumb");
    assert!(!s.scroll_dependent, "{s:?}");
    let scroll = (0, (s.scroll_y * s.scale).round() as i32);
    let scene = Scene::new(s.list, s.scale, s.scroll_dependent, scroll)
        .with_thumb(thumb.items, thumb.ratio);
    assert!(scene.threaded());
    assert_eq!(
        scene.plan().layers.last().map(|l| l.kind),
        Some(LayerKind::Thumb)
    );
    let commit = Commit {
        scene: Arc::new(scene),
        fonts: Some(s.fonts),
        scroll,
        scroll_limit: s.scroll_limit.map(|m| (m * s.scale).floor() as i32),
        seen: 0,
        wheel_regions: Vec::new(),
        sticky_wheel_regions: Vec::new(),
        viewport_wheel_regions: Vec::new(),
    };
    let vp = Viewport {
        width: s.width,
        height: s.height,
        scroll_x: 0,
        scroll_y: scroll.1,
    };
    (commit, vp)
}

#[test]
fn the_compositor_thread_moves_the_scrollbar_thumb_too() {
    thumb_moves_on_the_thread(PAGE);
}

#[test]
fn a_track_and_a_sideways_bar_stay_while_the_thread_moves_the_thumb() {
    let track = "<style>html{scrollbar-color:#b02 #cde}</style>";
    thumb_moves_on_the_thread(&format!("{PAGE}{track}"));
    thumb_moves_on_the_thread(&format!("{PAGE}<style>body{{min-width:700px}}</style>"));
    thumb_moves_on_the_thread(&format!(
        "{PAGE}{track}<style>body{{min-width:700px}}</style>"
    ));
}

#[test]
fn the_page_scrolls_over_a_fixed_canvas_background() {
    for (what, css) in [
        ("a gradient", "background:linear-gradient(#fc3,#36c) fixed"),
        (
            "between layers that scroll",
            "background:linear-gradient(90deg,#fff8 50%,#0000 0) 0 0/40px 300px,\
             linear-gradient(45deg,#c33a,#3c30) fixed,linear-gradient(#ff8,#8ff)",
        ),
        (
            "with a blend",
            "background:linear-gradient(#fc3,#36c) fixed,linear-gradient(90deg,#8c8,#c8c);\
             background-blend-mode:multiply",
        ),
    ] {
        let page = format!("{PAGE}<style>body{{{css}}}</style>");
        let mut v = view(400, 260, 1.0, &page);
        let (scene, vp, fonts) = scene_of(&mut v);
        if what != "with a blend" {
            assert_eq!(scene.plan().mode, Mode::Threaded, "{what}");
        }
        let mut c = compositor();
        c.set_scene(scene.clone());
        for y in [0, 90, 517] {
            // Painted for the view's own offset, too.
            v.scroll_page_to(y as f32);
            if !scene.threaded() {
                let (scene, ..) = scene_of(&mut v);
                c.set_scene(scene);
            }
            let at = Viewport { scroll_y: y, ..vp };
            let out = c.render(&fonts, at, 0).unwrap();
            assert!(out.missing.is_empty());
            assert_same(&out.frame, &cpu(&mut v), 2, &format!("{what}, at {y}"));
        }
    }
}

fn thumb_moves_on_the_thread(page: &str) {
    let mut v = view_with_bars(320, 240, page);
    let (commit, vp) = commit_with_thumb(&mut v);
    assert!(
        commit.scroll_limit.is_some(),
        "a page with only its own bar"
    );
    let t = CompositorThread::spawn(
        compositor(),
        Output::Offscreen,
        (vp.width, vp.height),
        Arc::new(|| {}),
    )
    .expect("the threads start");
    t.commit(commit);
    let mut scrolled = Vec::new();
    let first = complete_frame(&t, 0, &mut scrolled);
    assert_same(&first, &cpu(&mut v), 2, "first frame, thumb at the top");
    for y in [300, 517] {
        t.scroll_by(y - scrolled.last().copied().unwrap_or(0));
        let frame = complete_frame(&t, y, &mut scrolled);
        // The view, told afterwards, paints the same page with its thumb where the compositor
        // moved it (up to the thumb's anti-aliased ends: the CPU places it at a fraction).
        v.scroll_page_to(y as f32);
        let want = cpu(&mut v);
        let (bar, page): (Vec<_>, Vec<_>) = differences(&frame, &want, 2, EDGE)
            .into_iter()
            .partition(|(x, ..)| *x + 16 >= vp.width);
        assert!(bar.len() <= 24, "at {y}: the thumb differs: {bar:?}");
        // Elsewhere as in every comparison with the CPU frame (see `OUTLIERS`).
        assert!(page.len() <= OUTLIERS, "at {y}: the page differs: {page:?}");
    }
}

#[test]
fn a_scrollable_box_keeps_its_bar_while_the_thread_moves_the_thumb() {
    let rows: String = (0..30).map(|i| format!("<p>Row {i}</p>")).collect();
    let html = format!(
        "<body style='margin:0;font:14px sans-serif'><p>Above the box</p>\
         <div style='overflow:auto;height:120px;margin:0 20px;background:#eef'>{rows}</div>\
         <div style='height:1500px'>The rest of the page</div></body>"
    );
    let mut v = view_with_bars(320, 240, &html);
    let bars = v.scrollbars();
    assert_eq!(bars.len(), 2, "the box's bar and the page's: {bars:?}");
    let (commit, vp) = commit_with_thumb(&mut v);
    let s = v.paint_snapshot().expect("a page");
    assert_eq!(s.wheel_regions.len(), 1);
    let thumb = s.thumb.expect("a thumb");
    let all_bar_items = commit.scene.plan().layers.last().map(|l| l.items.len());
    assert_eq!(
        all_bar_items,
        Some(thumb.items),
        "only the page's bar moves"
    );
    assert!(commit.scroll_limit.is_some());
    let t = CompositorThread::spawn(
        compositor(),
        Output::Offscreen,
        (vp.width, vp.height),
        Arc::new(|| {}),
    )
    .expect("the threads start");
    t.commit(commit);
    let mut scrolled = Vec::new();
    let first = complete_frame(&t, 0, &mut scrolled);
    assert_same(&first, &cpu(&mut v), 2, "first frame");
    for y in [40, 333] {
        t.scroll_by(y - scrolled.last().copied().unwrap_or(0));
        let frame = complete_frame(&t, y, &mut scrolled);
        v.scroll_page_to(y as f32);
        let want = cpu(&mut v);
        let (bar, page): (Vec<_>, Vec<_>) = differences(&frame, &want, 2, EDGE)
            .into_iter()
            .partition(|(x, ..)| *x + 16 >= vp.width);
        assert!(bar.len() <= 24, "at {y}: the thumb differs: {bar:?}");
        assert!(page.len() <= OUTLIERS, "at {y}: the page differs: {page:?}");
    }
}

#[test]
fn the_old_thumb_stands_in_while_a_new_scene_paints_its_own() {
    let mut v = view_with_bars(320, 240, PAGE);
    let (commit, vp) = commit_with_thumb(&mut v);
    let fonts = commit.fonts.clone().expect("fonts");
    let mut c = compositor();
    c.set_scene(commit.scene.clone());
    // The page's tiles down to 200 px further are held.
    assert!(c.render(&fonts, vp, 256).unwrap().missing.is_empty());
    // The view paints the page again at another offset: its thumb is painted there.
    v.scroll_page_to(200.0);
    let s = v.paint_snapshot().expect("a page");
    let thumb = s.thumb.expect("the bar is a movable thumb");
    let scene = Arc::new(
        Scene::new(s.list, s.scale, s.scroll_dependent, (0, 200))
            .with_thumb(thumb.items, thumb.ratio),
    );
    c.set_scene(scene.clone());
    let at = Viewport {
        scroll_y: 200,
        ..vp
    };
    let thumb_layer = scene
        .plan()
        .layers
        .iter()
        .position(|l| l.kind == LayerKind::Thumb)
        .expect("a thumb layer");
    let f = c
        .composite_at(
            at,
            lode_gpu::wgpu::TextureFormat::Rgba8Unorm,
            std::time::Instant::now(),
        )
        .unwrap();
    // The thumb's tiles are painted again, and until they are the old ones show it where the
    // new scene would (up to its anti-aliased ends: the CPU places it at a fraction).
    assert!(
        !f.missing.is_empty() && f.missing.iter().all(|k| k.layer as usize == thumb_layer),
        "{:?}",
        f.missing
    );
    let want = scene.reference_frame(&fonts, at);
    let (bar, page): (Vec<_>, Vec<_>) = differences(&f.frame, &want, 2, EDGE)
        .into_iter()
        .partition(|(x, ..)| *x + 16 >= at.width);
    assert!(bar.len() <= 24, "the thumb differs: {bar:?}");
    assert!(page.is_empty(), "the page differs: {page:?}");
}

#[test]
fn a_scene_survives_the_view_moving_its_thumb() {
    let mut v = view_with_bars(320, 240, PAGE);
    let (commit, _) = commit_with_thumb(&mut v);
    let scene = commit.scene.clone();
    v.scroll_page_to(200.0);
    let s = v.paint_snapshot().expect("a page");
    let thumb = s.thumb.map(|t| (t.items, t.ratio));
    // The view patched its scrollbar into another list; everything else is the same.
    assert!(!scene.shows(&s.list, s.scale, (0, 200)));
    assert!(scene.shows_page(&s.list, s.scale, (0, 200), thumb));
    assert!(!scene.shows_page(&s.list, 2.0, (0, 200), thumb));
    v.load_html(
        &PAGE.replace("The end.", "Another end."),
        Url::parse("https://gpu.test/b").unwrap(),
    );
    let s = v.paint_snapshot().expect("a page");
    let thumb = s.thumb.map(|t| (t.items, t.ratio));
    assert!(!scene.shows_page(&s.list, s.scale, (0, 0), thumb));
}

#[test]
fn compositor_advances_keyframes_without_another_view_commit_or_tile_upload() {
    use std::time::{Duration, Instant};
    let mut v=view(160,80,1.,"<style>body{margin:0}div{width:24px;height:24px;background:red;animation:move 1s linear both}
 @keyframes move{from{transform:translateX(0px);opacity:1}to{transform:translateX(100px);opacity:0}}</style><div></div>");
    let t = Instant::now();
    v.pump(t);
    let s = v.paint_snapshot().unwrap();
    let vp = Viewport {
        width: s.width,
        height: s.height,
        scroll_x: 0,
        scroll_y: 0,
    };
    let scene =
        Arc::new(Scene::new(s.list, s.scale, s.scroll_dependent, (0, 0)).with_motion(s.motion));
    assert_eq!(scene.motion_layers(), 1);
    assert!(scene.animating(t));
    let mut c = compositor();
    c.set_scene(scene.clone());
    let tiles = scene.raster(&s.fonts, &scene.tiles_for(vp, 0), vp);
    c.upload(tiles).unwrap();
    let uploads = c.stats().tiles_uploaded;
    for dt in [0, 250, 500, 750, 1000] {
        let at = t + Duration::from_millis(dt);
        let f = c
            .composite_at(vp, lode_gpu::wgpu::TextureFormat::Rgba8Unorm, at)
            .unwrap();
        assert!(f.missing.is_empty());
        assert_eq!(c.stats().tiles_uploaded, uploads);
        v.pump(at);
        assert_same(&f.frame, &cpu(&mut v), 1, "sample without a new scene");
    }
    assert!(!scene.animating(t + Duration::from_secs(1)));
}

#[test]
fn compositor_does_not_promote_a_layout_animation_or_a_clipped_child() {
    let mut v=view(200,100,1.,"<style>@keyframes wide{to{width:90px;opacity:0}}@keyframes fade{to{opacity:0}}
 body{margin:0}section{overflow:hidden;width:40px;height:30px}
 div{background:red;width:80px;height:20px;animation:wide 1s linear}section div{animation-name:fade}</style>
 <div></div><section><div></div></section>");
    v.pump(std::time::Instant::now());
    let s = v.paint_snapshot().unwrap();
    let scene = Scene::new(s.list, s.scale, s.scroll_dependent, (0, 0)).with_motion(s.motion);
    assert_eq!(scene.motion_layers(), 0);
}

#[test]
fn compositor_samples_a_transition_at_device_scale_in_paint_order() {
    use std::time::{Duration, Instant};
    let mut v = view(
        320,
        160,
        2.,
        r#"<style>body{margin:0}
        div{position:absolute;width:24px;height:24px;top:8px;left:8px;background:red}
        #a{transform:translateX(0px);transition:transform 1s linear}
        #cover{left:60px;background:blue}</style><div id=a></div><div id=cover></div>"#,
    );
    let t = Instant::now();
    v.pump(t);
    v.mutate(|d| {
        let node = d.element_by_id("a").unwrap();
        assert!(d.set_attribute(node, "style", "transform:translateX(80px)"));
    });
    v.pump(t);
    let s = v.paint_snapshot().unwrap();
    let vp = Viewport {
        width: s.width,
        height: s.height,
        scroll_x: 0,
        scroll_y: 0,
    };
    let scene =
        Arc::new(Scene::new(s.list, s.scale, s.scroll_dependent, (0, 0)).with_motion(s.motion));
    assert_eq!(scene.motion_layers(), 1);
    let mut c = compositor();
    c.set_scene(scene.clone());
    c.upload(scene.raster(&s.fonts, &scene.tiles_for(vp, 0), vp))
        .unwrap();
    for dt in [0, 500, 1000] {
        let at = t + Duration::from_millis(dt);
        let f = c
            .composite_at(vp, lode_gpu::wgpu::TextureFormat::Rgba8Unorm, at)
            .unwrap();
        v.pump(at);
        assert_same(
            &f.frame,
            &cpu(&mut v),
            1,
            "scaled transition below a sibling",
        );
    }
}

/// A banner across the page, a sticky sidebar, and blend and backdrop-filter boxes over the
/// banner beside the sidebar (after it in paint order, so in a document layer above it).
fn backdrop_page(banner: &str, left: u32) -> String {
    format!(
        r#"<!doctype html>
<style>
  body {{ margin: 0; font: 14px sans-serif; background: #f4f1ea }}
  .banner {{ height: 140px; background: linear-gradient(90deg, {banner}, #26a) }}
  .wrap {{ display: flex; align-items: flex-start }}
  aside {{ position: sticky; top: 0; width: 90px; height: 120px; background: #c33 }}
  main {{ flex: 1 }}
  .row {{ height: 110px; margin: 8px; background: linear-gradient(#fc3, #f63) }}
  .mul {{ position: absolute; top: 30px; left: {left}px; width: 120px; height: 160px;
          background: #8c8; mix-blend-mode: multiply }}
  .frost {{ position: absolute; top: 60px; left: 280px; width: 90px; height: 50px;
            backdrop-filter: grayscale(1) brightness(1.3); border-radius: 8px }}
</style>
<div class=banner></div>
<div class=wrap><aside>Side</aside><main>
<div class=row></div><div class=row></div><div class=row></div><div class=row></div>
<div class=row></div><div class=row></div></main></div>
<div class=mul>Multiply</div><div class=frost></div>
"#
    )
}

#[test]
fn a_blend_beside_a_sticky_sidebar_reads_the_layers_below_on_the_compositor() {
    let mut v = view(400, 260, 1.0, &backdrop_page("#2a6", 150));
    let (scene, vp, fonts) = scene_of(&mut v);
    let kinds: Vec<_> = scene.plan().layers.iter().map(|l| l.kind).collect();
    assert_eq!(scene.plan().mode, Mode::Threaded, "{kinds:?}");
    assert!(kinds.contains(&LayerKind::Sticky), "{kinds:?}");
    let backdrops: Vec<_> = scene
        .plan()
        .layers
        .iter()
        .map(|l| l.backdrop.len())
        .collect();
    assert!(backdrops.iter().sum::<usize>() >= 2, "{backdrops:?}");
    let mut c = compositor();
    c.set_tile_budget(1024);
    c.set_scene(scene);
    c.render(&fonts, vp, 4 * TILE_SIZE).unwrap();
    let uploaded = c.stats().tiles_uploaded;
    for dy in [0, 45, 130, 300] {
        v.send_input(InputEvent::Wheel {
            delta_y: dy as f32 - v.scroll_y(),
        });
        let reference = cpu(&mut v);
        let at = Viewport { scroll_y: dy, ..vp };
        let out = c.composite(at).unwrap();
        assert!(out.missing.is_empty(), "scroll {dy}: {:?}", out.missing);
        assert_same(&out.frame, &reference, 2, &format!("scroll {dy}"));
        let scene = c.scene().unwrap().clone();
        assert_exact(
            &out.frame,
            &scene,
            &fonts,
            at,
            2,
            &format!("exact, scroll {dy}"),
        );
    }
    assert_eq!(c.stats().tiles_uploaded, uploaded);
    // The banner changes colour: the blend's tiles over it are painted again even though the
    // blend's own items did not change.
    let mut w = view(400, 260, 1.0, &backdrop_page("#a26", 150));
    let (changed, _, _) = scene_of(&mut w);
    c.set_scene(changed.clone());
    let out = c.render(&fonts, vp, 0).unwrap();
    assert!(out.missing.is_empty());
    assert_exact(&out.frame, &changed, &fonts, vp, 2, "a new banner");
    // Over the sidebar's column the blend would read a layer that moves: the main thread
    // paints the page.
    let mut over = view(400, 260, 1.0, &backdrop_page("#2a6", 40));
    let (scene, _, _) = scene_of(&mut over);
    assert_eq!(
        scene.plan().mode,
        Mode::MainThread(MainThreadReason::BlendAcrossLayers)
    );
}

#[test]
fn blends_in_a_carousel_and_clear_of_a_sticky_box_scroll_on_the_compositor() {
    // As on a news site: a row that scrolls sideways has a frosted badge and a multiplied
    // image, and a sticky ad further down cannot come up to the blend at the top.
    let page = "<!doctype html><body style='margin:0;background:#eef'>\
         <aside style='position:absolute;top:500px;left:20px;width:80px;height:300px'>\
         <div style='position:sticky;top:10px;height:60px;background:#36c'></div></aside>\
         <div style='position:relative;height:40px;background:linear-gradient(90deg,#fc3,#c3f)'>\
         <div style='position:absolute;inset:5px;background:#8c8;mix-blend-mode:multiply'></div>\
         </div><div id=row style='position:relative;overflow:auto hidden;width:300px;height:90px;\
         white-space:nowrap;font-size:0;scrollbar-width:none'>\
         <div style='display:inline-block;width:200px;height:90px;\
         background:linear-gradient(#fc3,#36c)'></div>\
         <div style='display:inline-block;width:400px;height:60px;background:#8c8;\
         mix-blend-mode:multiply'></div>\
         <div style='position:absolute;left:150px;top:30px;width:90px;height:30px;\
         backdrop-filter:blur(3px) grayscale(1);border-radius:9px'></div></div>\
         <div style='height:1500px'></div></body>";
    let mut v = view(400, 260, 1.0, page);
    v.pump(std::time::Instant::now());
    for x in [0.0, 70.0] {
        v.send_input(InputEvent::WheelAt {
            x: 100.0,
            y: 80.0,
            delta_x: x,
            delta_y: 0.0,
        });
        let (scene, vp, fonts) = scene_of(&mut v);
        assert_eq!(scene.plan().mode, Mode::Threaded);
        let mut c = compositor();
        c.set_scene(scene.clone());
        for dy in [0, 30, 480, 700] {
            let at = Viewport { scroll_y: dy, ..vp };
            let out = c.render(&fonts, at, 0).unwrap();
            assert!(out.missing.is_empty());
            assert_exact(
                &out.frame,
                &scene,
                &fonts,
                at,
                2,
                &format!("{x}, scroll {dy}"),
            );
        }
    }
}

/// A frosted header (`backdrop-filter` over the page) that is `position` `pos`, over stripes
/// and text that scroll under it.
fn frosted_page(pos: &str) -> String {
    format!(
        "<!doctype html><body style='margin:0;font:14px sans-serif'>\
         <div style='height:30px;background:#36c'></div>\
         <header style='position:{pos};top:0;height:48px;margin:0 10px;border-radius:10px;\
         backdrop-filter:blur(6px) saturate(160%);background:#fff6'>Frosted</header>\
         <div style='height:1600px;background:repeating-linear-gradient(#c33 0 20px,#3c3 20px \
         40px,#33c 40px 60px)'><p>one</p><p>two</p><p>three</p></div></body>"
    )
}

#[test]
fn a_frosted_header_is_painted_for_each_offset_on_the_compositor() {
    for pos in ["fixed", "sticky"] {
        let mut v = view(300, 200, 1.0, &frosted_page(pos));
        let (scene, vp, fonts) = scene_of(&mut v);
        let live: Vec<_> = scene
            .plan()
            .layers
            .iter()
            .map(|l| (l.kind, l.live))
            .collect();
        assert_eq!(scene.plan().mode, Mode::Threaded, "{pos}: {live:?}");
        assert_eq!(live.iter().filter(|l| l.1).count(), 1, "{pos}: {live:?}");
        let first = v.paint_snapshot().expect("a page");
        assert!(first.scroll_limit.is_some(), "{pos}");
        let list = first.list;
        let mut c = compositor();
        c.set_scene(scene);
        for dy in [0, 13, 40, 157, 600] {
            v.send_input(InputEvent::Wheel {
                delta_y: dy as f32 - v.scroll_y(),
            });
            let reference = cpu(&mut v);
            // The view does not paint again: the header is painted for the offset by the
            // compositor.
            let now = v.paint_snapshot().expect("a page");
            assert!(Arc::ptr_eq(&now.list, &list), "{pos}: scroll {dy}");
            let at = Viewport { scroll_y: dy, ..vp };
            let out = c.render(&fonts, at, 0).unwrap();
            assert!(
                out.missing.is_empty(),
                "{pos}: scroll {dy}: {:?}",
                out.missing
            );
            assert_same(&out.frame, &reference, 1, &format!("{pos}: scroll {dy}"));
            // Scrolled on without its tiles for the new offset, the header shows the last
            // ones and asks for new ones.
            let next = Viewport {
                scroll_y: dy + 7,
                ..vp
            };
            let stale = c.composite(next).unwrap();
            assert!(!stale.missing.is_empty(), "{pos}: scroll {dy}");
        }
        // The compositor thread paints the header for each offset it scrolls to.
        v.scroll_page_to(0.0);
        let (t, commit, _) = thread_for(&mut v);
        t.commit(commit);
        let mut scrolled = Vec::new();
        complete_frame(&t, 0, &mut scrolled);
        for dy in [40, 95] {
            t.wheel_at(150, 150, dy - scrolled.last().copied().unwrap_or(0));
            let frame = complete_frame(&t, dy, &mut scrolled);
            v.scroll_page_to(dy as f32);
            assert_same(&frame, &cpu(&mut v), 1, &format!("{pos}: thread at {dy}"));
        }
    }
}

#[test]
fn a_page_with_more_carousels_than_layers_keeps_the_biggest_on_the_compositor() {
    // Twenty carousels, each a scroll layer and the document layer after it: more than the
    // plan's 32 layers. The widest ones are layers, the others content at their offsets.
    let row = |w: u32| {
        format!(
            "<div style='overflow-x:auto;overflow-y:hidden;width:{w}px;height:30px;margin:4px;\
             white-space:nowrap;font-size:0'><div style='display:inline-block;width:900px;\
             height:30px;background:linear-gradient(90deg,#fc3,#36c)'></div></div>"
        )
    };
    let rows: String = (0..20).map(|i| row(100 + 7 * i)).collect();
    let mut v = view(
        320,
        240,
        1.0,
        &format!("<!doctype html><body style='margin:0'>{rows}</body>"),
    );
    let (scene, vp, fonts) = scene_of(&mut v);
    let kinds: Vec<_> = scene.plan().layers.iter().map(|l| l.kind).collect();
    assert_eq!(scene.plan().mode, Mode::Threaded, "{kinds:?}");
    let layers = kinds.iter().filter(|k| **k == LayerKind::Scroll).count();
    assert!((8..20).contains(&layers), "{kinds:?}");
    let mut c = compositor();
    c.set_scene(scene.clone());
    for dy in [0, 150] {
        let at = Viewport { scroll_y: dy, ..vp };
        let out = c.render(&fonts, at, 0).unwrap();
        assert!(out.missing.is_empty());
        assert_exact(&out.frame, &scene, &fonts, at, 0, &format!("scroll {dy}"));
    }
}

/// The M5 exit check, "scrolling at display rate on the corpus while script runs", measured:
/// run with `LODE_SITES` set to the pages of `tests/sites/pages.zip` unzipped (and optionally
/// `LODE_SIZES`, in CSS px and the device scale, e.g. `1280x800@1,390x844@3`, and `LODE_PAGES`, e.g. `1-10,75`):
///
/// ```sh
/// LODE_SITES=/tmp/sites cargo test --release -p lode-gpu --test compositor \
///     scrolling_the_corpus -- --ignored --nocapture
/// ```
///
/// With `LODE_LIVE` set to `tests/sites-live/sites.txt` instead, the pages are those of the live
/// corpus (M6 gate 5), loaded over the network and left to run for up to 15 s:
///
/// ```sh
/// LODE_LIVE=$PWD/tests/sites-live/sites.txt LODE_SIZES=1280x800@1 LODE_PAGES=1-50 \
///     cargo test --release -p lode-gpu --test compositor scrolling_the_corpus \
///     -- --ignored --nocapture
/// ```
///
/// Each page is loaded with scripts on and committed to a compositor thread once; the view is
/// then never pumped again, as if a script held the main thread for the whole scroll. A wheel
/// of 100 CSS px is sent every 1/60 s over the middle of the viewport, down to the end of the
/// page or 40 wheels. A page scrolls at display rate when the thread takes every wheel and each
/// frame arrives within the 1/60 s. Count holes (tiles with no stand-in) separately from
/// frames still waiting for a fresh tile. For a separate stress run, set LODE_SCROLL_BURST
/// to 2 through 8 to coalesce that many deltas every eighth frame.
#[test]
#[ignore = "a measurement over the site corpus; needs LODE_SITES"]
fn scrolling_the_corpus_at_display_rate() {
    use std::time::{Duration, Instant};
    // The live pages by number, when they are asked for.
    let live: Option<Vec<(u32, String)>> = std::env::var("LODE_LIVE").ok().map(|path| {
        let list = std::fs::read_to_string(path).expect("the list of live sites");
        list.lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut fields = l.split(" | ");
                let n = fields.next()?.trim().parse().ok()?;
                Some((n, fields.nth(1)?.trim().to_owned()))
            })
            .collect()
    });
    let dir = std::env::var("LODE_SITES").unwrap_or_default();
    assert!(
        live.is_some() || !dir.is_empty(),
        "set LODE_SITES to the unzipped tests/sites/pages.zip, or LODE_LIVE"
    );
    let sizes: Vec<(u32, u32, f32)> = std::env::var("LODE_SIZES")
        .unwrap_or_else(|_| "1280x800@1,390x844@3".into())
        .split(',')
        .map(|s| {
            let (wh, scale) = s.split_once('@').unwrap_or((s, "1"));
            let (w, h) = wh.split_once('x').expect("WIDTHxHEIGHT@SCALE");
            // CSS px and the device scale, as phones are named; the view takes device px.
            let scale: f32 = scale.parse().unwrap();
            let device = |v: &str| (v.parse::<f32>().unwrap() * scale).round() as u32;
            (device(w), device(h), scale)
        })
        .collect();
    let pages: Vec<u32> = std::env::var("LODE_PAGES")
        .unwrap_or_else(|_| "1-100".into())
        .split(',')
        .flat_map(|r| match r.split_once('-') {
            Some((a, b)) => (a.parse::<u32>().unwrap()..=b.parse().unwrap()).collect::<Vec<_>>(),
            None => vec![r.parse().unwrap()],
        })
        .collect();
    let burst = std::env::var("LODE_SCROLL_BURST")
        .map_or(1, |v| v.parse::<i32>().expect("wheel burst size"));
    assert!((1..=8).contains(&burst));
    if burst != 1 {
        println!("Stress only: {burst} coalesced deltas on every eighth frame");
    }
    let tick = Duration::from_micros(16_667);
    for &(width, height, scale) in &sizes {
        let css = |v: u32| (v as f32 / scale).round() as u32;
        let size = format!("{}x{}@{scale}", css(width), css(height));
        let (mut fluid, mut measured, mut holes, mut frames, mut fits) = (0, 0, 0, 0, 0);
        let (mut slow, mut floors): (Vec<Duration>, Vec<Duration>) = (Vec::new(), Vec::new());
        let mut times: Vec<Duration> = Vec::new();
        for &i in &pages {
            let engine = Engine::new(EngineConfig {
                allow_file_urls: true,
                scripting: true,
                show_scrollbars: true,
                ..EngineConfig::default()
            });
            let mut services = ViewServices::new(Box::new(AllowAll));
            if live.is_some() {
                let fetcher =
                    lode_net::HttpFetcher::new().with_cookie_jar(lode_net::CookieJar::new());
                services.fetcher = Some(Arc::new(lode_net::CachingFetcher::new(fetcher)));
            }
            let mut v = engine.create_view_with(
                ViewConfig {
                    width,
                    height,
                    scale_factor: scale,
                },
                services,
            );
            if let Some(live) = &live {
                let Some((_, url)) = live.iter().find(|(n, _)| *n == i) else {
                    continue;
                };
                v.load_url(url);
                // Until 3 s after the load, at most 15 s.
                let mut until = Instant::now() + Duration::from_secs(15);
                while Instant::now() < until {
                    v.pump(Instant::now());
                    let loaded = |e: &ViewEvent| matches!(e, ViewEvent::LoadFinished { .. });
                    if v.drain_events().iter().any(loaded) {
                        until = until.min(Instant::now() + Duration::from_secs(3));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            } else {
                v.set_load_mode(lodestone::LoadMode::Immediate);
                v.load_url(&format!("file://{dir}/{i:03}.html"));
                for _ in 0..5 {
                    v.pump(Instant::now());
                }
                v.drain_events();
            }
            let Some(s) = v.paint_snapshot() else {
                println!("{size} {i:03} no page");
                continue;
            };
            measured += 1;
            let device = |r: lodestone::Rect| {
                (
                    (r.x * s.scale).floor() as i32,
                    (r.y * s.scale).floor() as i32,
                    ((r.x + r.width) * s.scale).ceil() as i32,
                    ((r.y + r.height) * s.scale).ceil() as i32,
                )
            };
            let scene = Scene::new(s.list.clone(), s.scale, s.scroll_dependent, (0, 0));
            let scene = match s.thumb {
                Some(t) => scene.with_thumb(t.items, t.ratio),
                None => scene,
            }
            .with_motion(s.motion.clone());
            let mode = scene.plan().mode;
            let limit = s.scroll_limit.map(|m| (m * s.scale).floor() as i32);
            let scene = Arc::new(scene);
            // What compositing and reading back one frame costs on this adapter, all tiles
            // ready: the floor under the thread's frame times.
            let floor = {
                let mut c = compositor();
                c.set_tile_budget(4096);
                c.set_scene(scene.clone());
                let vp = Viewport {
                    width: s.width,
                    height: s.height,
                    scroll_x: 0,
                    scroll_y: 0,
                };
                c.render(&s.fonts, vp, 0).expect("a frame");
                let t0 = Instant::now();
                for _ in 0..5 {
                    c.composite(vp).expect("a frame");
                }
                t0.elapsed() / 5
            };
            let commit = Commit {
                scene: scene.clone(),
                fonts: Some(s.fonts.clone()),
                scroll: (0, 0),
                scroll_limit: limit,
                seen: 0,
                wheel_regions: s.wheel_regions.iter().map(|&r| device(r)).collect(),
                sticky_wheel_regions: Vec::new(),
                viewport_wheel_regions: s
                    .viewport_wheel_regions
                    .iter()
                    .map(|&r| device(r))
                    .collect(),
            };
            let t = CompositorThread::spawn(
                compositor(),
                Output::Offscreen,
                (s.width, s.height),
                Arc::new(|| {}),
            )
            .expect("the threads start");
            t.commit(commit);
            let mut scrolled = Vec::new();
            complete_frame(&t, 0, &mut scrolled);
            let (x, y) = (s.width as i32 / 2, s.height as i32 / 2);
            let step = (100.0 * s.scale).round() as i32;
            let (mut at, mut taken_all) = (0, limit.is_some_and(|m| m > 0));
            let (mut page_holes, mut page_frames, mut worst) = (0, 0, Duration::ZERO);
            let mut late = 0;
            let mut samples = Vec::with_capacity(40);
            let start = Instant::now();
            for n in 0..40u32 {
                let Some(max) = limit else { break };
                if at >= max {
                    break;
                }
                // One wheel per display frame.
                let due = start + tick * n;
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                let sent = Instant::now();
                let delta = if n % 8 == 7 {
                    step.saturating_mul(burst)
                } else {
                    step
                };
                let target = at.saturating_add(delta).min(max);
                t.wheel_at(x, y, delta);
                t.redraw();
                let mut done = false;
                while !done {
                    match next_event(&t) {
                        CompositorEvent::Wheel { taken: false, .. } => {
                            taken_all = false;
                            done = true;
                        }
                        CompositorEvent::Frame {
                            composited,
                            viewport,
                        } if viewport.scroll_y == target => {
                            page_frames += 1;
                            let elapsed = sent.elapsed();
                            page_holes += usize::from(composited.holes != 0);
                            worst = worst.max(elapsed);
                            late += usize::from(elapsed > tick);
                            times.push(elapsed);
                            if !composited.missing.is_empty() {
                                samples.push((
                                    n,
                                    target,
                                    sent.duration_since(due),
                                    elapsed,
                                    composited.holes,
                                    composited.missing.len(),
                                    composited.missing[0],
                                ));
                            }
                            done = true;
                        }
                        CompositorEvent::Failed(e) => panic!("{e}"),
                        _ => {}
                    }
                }
                if !taken_all {
                    break;
                }
                at = target;
            }
            if limit == Some(0) {
                fits += 1;
                println!("{size} {i:03} fits the viewport");
                continue;
            }
            for (n, y, delay, elapsed, holes, missing, first) in samples {
                println!(
                    "TILE {size} {i:03} wheel={} y={y} delay={delay:?} \
                          elapsed={elapsed:?} holes={holes} missing={missing} first={first:?}",
                    n + 1
                );
            }
            let ok = taken_all && worst <= tick;
            fluid += usize::from(ok);
            floors.push(floor);
            holes += page_holes;
            frames += page_frames;
            slow.push(worst);
            println!(
                "{size} {i:03} {mode:?} limit={limit:?} regions={} \
                 thread={taken_all} frames={page_frames} late={late} holes={page_holes} slowest={:.1}ms \
                 composite={:.1}ms{}",
                s.wheel_regions.len() + s.viewport_wheel_regions.len(),
                worst.as_secs_f64() * 1000.0,
                floor.as_secs_f64() * 1000.0,
                if ok { "" } else { " NOT AT DISPLAY RATE" }
            );
        }
        slow.sort();
        let p95 = slow
            .get((slow.len() * 95 / 100).min(slow.len().saturating_sub(1)))
            .copied()
            .unwrap_or_default();
        floors.sort();
        times.sort();
        let at = |q: usize| {
            times
                .get((times.len() * q / 100).min(times.len().saturating_sub(1)))
                .copied()
                .unwrap_or_default()
                .as_secs_f64()
                * 1000.0
        };
        let on_time = times.iter().filter(|t| **t <= tick).count();
        println!(
            "FRAMES {size}: {on_time} of {} within 1/60 s, p50 {:.1}ms, \
             p95 {:.1}ms",
            times.len(),
            at(50),
            at(95)
        );
        let median = floors.get(floors.len() / 2).copied().unwrap_or_default();
        println!(
            "TOTAL {size}: {fluid}/{} scrolling pages at display rate ({fits} \
             fit the viewport), {holes} of {frames} frames with holes, slowest frame per page \
             p95 {:.1}ms, composite and read back median {:.1}ms",
            measured - fits,
            p95.as_secs_f64() * 1000.0,
            median.as_secs_f64() * 1000.0
        );
    }
}

/// The isolated presenter receives straight-alpha bitmaps. Time the CPU side of
/// preparing and queuing one, and separately the cost including a synchronous
/// draw and readback. A real window does not wait for that readback.
#[test]
#[ignore = "a measurement of the isolated bitmap path"]
fn isolated_bitmap_frame_times() {
    use std::time::Instant;

    for (width, height) in [(1280, 800), (1170, 2532)] {
        let mut c = compositor();
        let mut rgba = [0x12, 0x78, 0x90, 255].repeat((width * height) as usize);
        let mut uploads = Vec::new();
        let mut frames = Vec::new();
        for n in 0..110 {
            // Every frame differs, including the last partial row of tiles.
            for row in rgba.chunks_exact_mut(4 * width as usize) {
                row[0] = n;
            }
            let start = Instant::now();
            let vp = c.upload_bitmap(width, height, &rgba).unwrap();
            let queued = start.elapsed();
            let result = c.composite(vp).unwrap();
            let elapsed = start.elapsed();
            assert!(result.missing.is_empty());
            assert!(result.frame.rgba == rgba);
            if n >= 10 {
                uploads.push(queued.as_micros());
                frames.push(elapsed.as_micros());
            }
        }
        uploads.sort_unstable();
        frames.sort_unstable();
        println!(
            "{width}x{height} us p50/p95 upload {}/{} with readback {}/{}",
            uploads[49], uploads[94], frames[49], frames[94]
        );
    }
}

#[test]
fn isolated_bitmaps_overwrite_all_texels_through_resizes_and_alpha_changes() {
    let mut c = compositor();
    let t = TILE_SIZE;
    let mut uploaded = 0;
    for (n, (w, h)) in [
        (2 * t + 3, t + 7),
        (2 * t + 3, t + 7),
        (t + 1, t),
        (t + 1, 2 * t + 1),
        (1, 1),
        (2 * t + 3, t + 7),
    ]
    .into_iter()
    .enumerate()
    {
        let mut src = Vec::new();
        let mut expected = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let rgb = [(x + y) as u8, (x ^ y) as u8, (n * 43) as u8];
                let alpha = if n % 2 == 1 && x / t != 1 {
                    (y + x) as u8
                } else {
                    255
                };
                src.extend(rgb);
                src.push(alpha);
                for channel in rgb {
                    let premul = (channel as u16 * alpha as u16 + 127) / 255;
                    expected.push((premul + 255 - alpha as u16) as u8);
                }
                expected.push(255);
            }
        }
        let vp = c.upload_bitmap(w, h, &src).unwrap();
        let count = w.div_ceil(t) * h.div_ceil(t);
        uploaded += u64::from(count);
        assert_eq!(c.tile_count(), count as usize);
        assert_eq!(c.stats().tiles_uploaded, uploaded);
        assert_eq!(c.stats().tiles_kept, 0);
        // Rejected input must not disturb the last good presentation.
        assert!(c.upload_bitmap(w, h, &src[1..]).is_err());
        let result = c.composite(vp).unwrap();
        assert!(result.missing.is_empty());
        assert_eq!(result.frame.rgba.len(), expected.len());
        for (i, (got, want)) in result.frame.rgba.iter().zip(expected).enumerate() {
            assert!(
                got.abs_diff(want) <= 1,
                "frame {n}, byte {i}: {got} vs {want}"
            );
        }
    }
}

#[test]
fn an_isolated_bitmap_cannot_supply_a_later_scene() {
    let mut c = compositor();
    let vp = c
        .upload_bitmap(256, 256, &[220, 35, 90, 255].repeat(256 * 256))
        .unwrap();
    let old = c.scene().unwrap().generation();
    let next = Arc::new(Scene::new(
        Arc::new(DisplayList {
            background: lode_css::Color::WHITE,
            items: vec![],
        }),
        1.,
        true,
        (0, 0),
    ));
    c.set_scene(next.clone());
    c.upload(vec![lode_gpu::RasteredTile {
        generation: old,
        key: next.tiles_for(vp, 0)[0],
        viewport: Some((256, 256)),
        image: Image {
            width: 256,
            height: 256,
            rgba: [0, 0, 0, 255].repeat(256 * 256),
        },
    }])
    .unwrap();
    let shown = c.composite(vp).unwrap();
    assert_eq!(shown.missing.len(), 1);
    assert!(shown.frame.rgba.iter().all(|&b| b == 255));
}

#[test]
fn prefetched_tiles_cannot_replace_the_backdrop_at_the_current_scroll_offset() {
    // At most one offset per live tile is resident. Once the header has
    // caught up, a redraw without scrolling must never need it again.
    for pos in ["fixed", "sticky"] {
        let mut v = view(300, 200, 1.0, &frosted_page(pos));
        let (t, commit, _) = thread_for(&mut v);
        t.commit(commit);
        let mut scrolled = Vec::new();
        complete_frame(&t, 0, &mut scrolled);
        for at in [95, 40] {
            t.scroll_by(at - scrolled.last().copied().unwrap_or(0));
            let complete = complete_frame(&t, at, &mut scrolled);
            for _ in 0..4 {
                t.redraw();
                loop {
                    match next_event(&t) {
                        CompositorEvent::Frame {
                            composited,
                            viewport,
                        } => {
                            assert_eq!(viewport.scroll_y, at);
                            assert!(
                                composited.missing.is_empty(),
                                "{pos} at {at}: {:?}",
                                composited.missing
                            );
                            assert!(composited.frame.rgba == complete.rgba, "{pos} at {at}");
                            break;
                        }
                        CompositorEvent::Failed(e) => panic!("{e}"),
                        _ => {}
                    }
                }
            }
        }
    }
}

#[test]
fn filter_keyframes_preserve_intermediate_clipping_and_reuse_tiles() {
    use std::time::{Duration, Instant};
    let mut v = view(
        96,
        64,
        1.,
        r#"<style>body{margin:0}div{width:60px;height:40px;background:rgb(200,40,0);animation:shade 1s linear both}
    @keyframes shade{from{filter:none}to{filter:brightness(2) invert(100%)}}</style><div></div>"#,
    );
    let t = Instant::now();
    v.pump(t);
    let s = v.paint_snapshot().unwrap();
    let vp = Viewport {
        width: s.width,
        height: s.height,
        scroll_x: 0,
        scroll_y: 0,
    };
    let scene =
        Arc::new(Scene::new(s.list, s.scale, s.scroll_dependent, (0, 0)).with_motion(s.motion));
    assert_eq!(scene.motion_layers(), 1);
    let mut c = compositor();
    c.set_scene(scene.clone());
    c.upload(scene.raster(&s.fonts, &scene.tiles_for(vp, 0), vp))
        .unwrap();
    let uploads = c.stats().tiles_uploaded;
    for ms in [0, 250, 500, 750, 1000] {
        let at = t + Duration::from_millis(ms);
        let f = c
            .composite_at(vp, lode_gpu::wgpu::TextureFormat::Rgba8Unorm, at)
            .unwrap();
        assert!(f.missing.is_empty());
        assert_eq!(c.stats().tiles_uploaded, uploads);
        v.pump(at);
        assert_same(&f.frame, &cpu(&mut v), 1, "filter samples");
        if ms == 1000 {
            assert_eq!(&f.frame.rgba[..4], &[0, 175, 255, 255]);
        }
    }
}

#[test]
fn spatial_filters_and_longer_lists_never_leave_the_document_renderer() {
    for filter in [
        "blur(2px)",
        "drop-shadow(1px 2px red)",
        "invert(1) sepia(1) contrast(2)",
    ] {
        let html = format!(
            "<style>@keyframes fx{{to{{filter:{filter};opacity:0.5}}}} div{{background:red;width:80px;height:20px;animation:fx 1s linear}}</style><div></div>"
        );
        let mut v = view(160, 80, 1., &html);
        v.pump(std::time::Instant::now());
        let s = v.paint_snapshot().unwrap();
        let scene = Scene::new(s.list, s.scale, s.scroll_dependent, (0, 0)).with_motion(s.motion);
        assert_eq!(scene.motion_layers(), 0, "{filter}");
    }
}

#[test]
fn filter_transition_keeps_static_transform_and_opacity() {
    use std::time::{Duration, Instant};
    let mut v = view(
        96,
        64,
        1.,
        "<style>body{margin:0}div{width:24px;height:24px;background:red;transform:translateX(10px);opacity:0.5;transition:filter 1s linear;filter:invert(0)}</style><div id=a></div>",
    );
    let t = Instant::now();
    v.pump(t);
    v.mutate(|d| {
        let node = d.element_by_id("a").unwrap();
        assert!(d.set_attribute(node, "style", "filter:invert(100%)"));
    });
    v.pump(t);
    let s = v.paint_snapshot().unwrap();
    let vp = Viewport {
        width: s.width,
        height: s.height,
        scroll_x: 0,
        scroll_y: 0,
    };
    let scene =
        Arc::new(Scene::new(s.list, s.scale, s.scroll_dependent, (0, 0)).with_motion(s.motion));
    assert_eq!(scene.motion_layers(), 1);
    let mut c = compositor();
    c.set_scene(scene.clone());
    c.upload(scene.raster(&s.fonts, &scene.tiles_for(vp, 0), vp))
        .unwrap();
    for dt in [0, 500, 1000] {
        let at = t + Duration::from_millis(dt);
        let f = c
            .composite_at(vp, lode_gpu::wgpu::TextureFormat::Rgba8Unorm, at)
            .unwrap();
        v.pump(at);
        assert_same(
            &f.frame,
            &cpu(&mut v),
            1,
            "filtered transition with opacity and transform",
        );
    }
}

#[test]
fn gpu_solid_tiles_preserve_clips_alpha_order_and_cross_tile_edges() {
    use lode_css::Color;
    use lode_layout::Rect;
    let mut v = view(520, 300, 1., "<body>");
    let (_, mut vp, fonts) = scene_of(&mut v);
    let rect = |x, y, width, height| Rect {
        x,
        y,
        width,
        height,
    };
    let red = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    let blue = Color {
        r: 0,
        g: 0,
        b: 255,
        a: 128,
    };
    let list = Arc::new(DisplayList {
        background: Color::WHITE,
        items: vec![
            DisplayItem::SolidRect {
                rect: rect(-5., 12., 450., 400.),
                color: red,
            },
            DisplayItem::PushClip {
                rect: rect(50., 13., 320., 280.),
            },
            DisplayItem::PushClip {
                rect: rect(100., 40., 500., 400.),
            },
            DisplayItem::SolidRect {
                rect: rect(10., 0., 500., 400.),
                color: blue,
            },
            DisplayItem::PopClip,
            DisplayItem::PopClip,
            DisplayItem::SolidRect {
                rect: rect(255., 255., 2., 2.),
                color: Color::BLACK,
            },
        ],
    });
    let scene = Arc::new(Scene::new(list, 1., false, (0, 0)));
    let mut c = compositor();
    c.set_scene(scene.clone());
    for y in [0, 97, 240] {
        vp.scroll_y = y;
        let f = c.render(&fonts, vp, 0).unwrap();
        assert!(f.missing.is_empty());
        assert_same(
            &f.frame,
            &scene.reference_frame(&fonts, vp),
            0,
            "device tile edges",
        );
        assert!(c.stats().tiles_rasterized_on_gpu > 0);
        assert_eq!(c.stats().tiles_rasterized_on_gpu, c.stats().tiles_uploaded);
    }
}

#[test]
fn gpu_raster_rejects_fractional_edges_deep_clips_and_excess_commands() {
    use lode_css::Color;
    use lode_layout::Rect;
    let mut v = view(100, 100, 1., "<body>");
    let (_, vp, fonts) = scene_of(&mut v);
    let r = Rect {
        x: 0.,
        y: 0.,
        width: 40.,
        height: 40.,
    };
    let solid = DisplayItem::SolidRect {
        rect: r,
        color: Color::BLACK,
    };
    let mut deep = vec![DisplayItem::PushClip { rect: r }; 33];
    deep.push(solid.clone());
    deep.extend(vec![DisplayItem::PopClip; 33]);
    for items in [
        vec![DisplayItem::SolidRect {
            rect: Rect { x: 0.25, ..r },
            color: Color::BLACK,
        }],
        deep,
        vec![solid.clone(); 129],
        vec![solid; 1025],
    ] {
        let scene = Arc::new(Scene::new(
            Arc::new(DisplayList {
                background: Color::WHITE,
                items,
            }),
            1.,
            false,
            (0, 0),
        ));
        let mut c = compositor();
        c.set_scene(scene.clone());
        let f = c.render(&fonts, vp, 0).unwrap();
        assert_same(
            &f.frame,
            &scene.reference_frame(&fonts, vp),
            0,
            "whole-tile fallback",
        );
        assert_eq!(c.stats().tiles_rasterized_on_gpu, 0);
    }
}

#[test]
fn gpu_raster_paints_page_backgrounds_at_device_scale_and_reuses_them() {
    let mut v = view(
        320,
        180,
        2.,
        "<!doctype html><style>body{margin:0;background:#456}div{width:148px;height:340px;background:#d40}</style><div></div>",
    );
    let (scene, vp, fonts) = scene_of(&mut v);
    let mut c = compositor();
    c.set_scene(scene);
    let frame = c.render(&fonts, vp, TILE_SIZE).unwrap();
    assert_same(&frame.frame, &cpu(&mut v), 0, "GPU rectangles at 2x");
    let draws = c.stats().tiles_rasterized_on_gpu;
    assert!(draws > 0);
    v.send_input(InputEvent::Wheel { delta_y: 34. });
    let next = c
        .render(&fonts, Viewport { scroll_y: 68, ..vp }, 0)
        .unwrap();
    assert_same(&next.frame, &cpu(&mut v), 0, "reused after scroll");
    assert_eq!(draws, c.stats().tiles_rasterized_on_gpu);
}
