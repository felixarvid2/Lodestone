//! End to end: responsive images (`srcset`, `sizes`, `<picture>`), the density-corrected natural
//! size, re-selection on resize and the alt text of broken images. Images are solid PNGs of known
//! sizes whose colour says which candidate was chosen; the layout size is measured on the frame:
//! each page is a block image at the top left of a white page followed by a blue marker bar, so
//! the image's width is where its colour ends on the first rows and its height is where the bar
//! starts (all in device pixels).

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Destination, Engine, EngineConfig, Fetcher, Frame, ResourceDecision, ResourcePolicy,
    ResourceRequest, Url, View, ViewConfig, ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn png(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..w * h).flat_map(|_| c).collect();
        writer.write_image_data(&data).unwrap();
    }
    out
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// A `data:` URL of a solid PNG (no comma or white space, so it is a valid srcset URL).
fn img(w: u32, h: u32, c: [u8; 4]) -> String {
    format!("data:image/png;base64,{}", base64(&png(w, h, c)))
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (i32::from(*x) - i32::from(y)).abs() <= 2)
}

/// The colour at the image's top left, its width and its height in device pixels.
fn measure(f: &Frame) -> ([u8; 4], u32, u32) {
    let colour = px(f, 0, 0);
    let mut w = 0;
    while w < f.width && near(px(f, w, 1), colour) {
        w += 1;
    }
    let mut h = 0;
    while h < f.height && !near(px(f, 1, h), BLUE) {
        h += 1;
    }
    (colour, w, h)
}

fn page(body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}img{{display:block}}\
         .bar{{height:4px;background:#00f}}</style>{body}<div class=bar></div>"
    )
}

fn view_at(css_width: f32, dpr: f32) -> (Engine, View) {
    let engine = Engine::new(EngineConfig::default());
    let view = engine.create_view(config(css_width, dpr), Box::new(AllowAll));
    (engine, view)
}

fn config(css_width: f32, dpr: f32) -> ViewConfig {
    ViewConfig {
        width: (css_width * dpr).round() as u32,
        height: (300.0 * dpr) as u32,
        scale_factor: dpr,
    }
}

fn load(v: &mut View, html: &str) {
    v.load_html(html, Url::parse("https://example.test/").unwrap());
}

/// Renders `body` at the given viewport and measures the image.
fn shot(body: &str, css_width: f32, dpr: f32) -> ([u8; 4], u32, u32) {
    let (_e, mut v) = view_at(css_width, dpr);
    load(&mut v, &page(body));
    measure(&v.render())
}

fn is(got: ([u8; 4], u32, u32), colour: [u8; 4], w: u32, h: u32) {
    assert!(
        near(got.0, colour) && got.1 == w && got.2 == h,
        "got colour {:?} size {}x{}, want {colour:?} {w}x{h}",
        got.0,
        got.1,
        got.2
    );
}

#[test]
fn x_descriptors_pick_by_the_device_pixel_ratio_and_size_by_density() {
    let body = format!(
        "<img srcset=\"{} 1x, {} 2x\">",
        img(10, 10, RED),
        img(40, 40, GREEN)
    );
    // 1x: the red 10x10 image at its size.
    is(shot(&body, 100.0, 1.0), RED, 10, 10);
    // 1.5: the smallest density that covers it is 2x: 40 px / 2 = 20 CSS px = 30 device px.
    is(shot(&body, 100.0, 1.5), GREEN, 30, 30);
    // 2: the 2x image, 20 CSS px = 40 device px.
    is(shot(&body, 100.0, 2.0), GREEN, 40, 40);
    // 3: nothing covers it: the largest, still 2x.
    is(shot(&body, 100.0, 3.0), GREEN, 60, 60);
}

#[test]
fn src_is_the_implicit_1x_candidate() {
    let body = format!(
        "<img src=\"{}\" srcset=\"{} 2x\">",
        img(10, 10, RED),
        img(40, 40, GREEN)
    );
    is(shot(&body, 100.0, 1.0), RED, 10, 10);
    is(shot(&body, 100.0, 2.0), GREEN, 40, 40);
    // An explicit 1x candidate beats `src`.
    let body = format!(
        "<img src=\"{}\" srcset=\"{} 1x\">",
        img(10, 10, RED),
        img(20, 20, YELLOW)
    );
    is(shot(&body, 100.0, 1.0), YELLOW, 20, 20);
}

#[test]
fn w_descriptors_use_sizes() {
    let body = format!(
        "<img srcset=\"{} 100w, {} 200w, {} 400w\" sizes=\"(min-width: 600px) 200px, 100px\">",
        img(10, 10, RED),
        img(40, 40, GREEN),
        img(80, 80, YELLOW)
    );
    // Narrow viewport: the slot is 100px, densities 1, 2, 4.
    is(shot(&body, 300.0, 1.0), RED, 10, 10);
    is(shot(&body, 300.0, 2.0), GREEN, 40, 40);
    is(shot(&body, 300.0, 3.0), YELLOW, 60, 60);
    // Wide viewport: the slot is 200px, densities 0.5, 1, 2: the 200w image has density 1 and
    // 40 px pixels, so it is 40 CSS px wide.
    is(shot(&body, 700.0, 1.0), GREEN, 40, 40);
    is(shot(&body, 700.0, 2.0), YELLOW, 80, 80);
}

#[test]
fn w_descriptors_default_to_100vw() {
    let body = format!(
        "<img srcset=\"{} 100w, {} 400w\">",
        img(10, 10, RED),
        img(80, 80, GREEN)
    );
    // 100vw = 100px: densities 1 and 4.
    is(shot(&body, 100.0, 1.0), RED, 10, 10);
    // 400vw: densities 0.25 and 1: the 400w image at density 1.
    is(shot(&body, 400.0, 1.0), GREEN, 80, 80);
}

#[test]
fn density_corrected_size_holds_with_only_width_or_height_set() {
    // 2x image of 60x30 pixels: natural 30x15. A width alone keeps its 2:1 ratio.
    let u = img(60, 30, GREEN);
    is(
        shot(&format!("<img srcset=\"{u} 2x\" width=50>"), 200.0, 2.0),
        GREEN,
        100,
        50,
    );
    is(
        shot(&format!("<img srcset=\"{u} 2x\" height=10>"), 200.0, 2.0),
        GREEN,
        40,
        20,
    );
    // `max-width` bites on the corrected natural width (30), not the pixel width (60).
    is(
        shot(
            &format!("<img srcset=\"{u} 2x\" style=\"max-width:20px\">"),
            200.0,
            1.0,
        ),
        GREEN,
        20,
        10,
    );
    is(
        shot(&format!("<img srcset=\"{u} 2x\">"), 200.0, 1.0),
        GREEN,
        30,
        15,
    );
}

#[test]
fn a_srcset_with_only_invalid_candidates_falls_back_to_src() {
    let body = format!(
        "<img src=\"{}\" srcset=\"nope.png 3 big, other.png 0x\">",
        img(10, 10, RED)
    );
    // The 10px image at density 1, on a 2x view: 20 device px.
    is(shot(&body, 100.0, 2.0), RED, 20, 20);
}

#[test]
fn picture_picks_the_first_source_whose_media_and_type_fit() {
    let body = format!(
        "<picture>\
         <source media=\"(min-width: 500px)\" srcset=\"{wide}\">\
         <source type=\"image/avif\" srcset=\"{avif}\">\
         <source type=\"image/png\" srcset=\"{png}\">\
         <img src=\"{fallback}\"></picture>",
        wide = img(10, 10, RED),
        avif = img(20, 20, GREEN),
        png = img(30, 30, YELLOW),
        fallback = img(40, 40, GREEN)
    );
    is(shot(&body, 600.0, 1.0), RED, 10, 10);
    // Narrow: the media does not match, the avif type is not supported, the png one is.
    is(shot(&body, 300.0, 1.0), YELLOW, 30, 30);

    // Nothing fits: the img itself, `<source src>` is ignored.
    let body = format!(
        "<picture><source media=\"(min-width: 5000px)\" srcset=\"{}\">\
         <source src=\"{}\" type=\"image/png\"><img src=\"{}\"></picture>",
        img(10, 10, RED),
        img(20, 20, YELLOW),
        img(40, 40, GREEN)
    );
    is(shot(&body, 300.0, 1.0), GREEN, 40, 40);
}

#[test]
fn picture_sources_have_their_own_srcset_and_sizes() {
    let body = format!(
        "<picture><source srcset=\"{} 100w, {} 400w\" sizes=\"200px\">\
         <img src=\"{}\" sizes=\"1px\"></picture>",
        img(10, 10, RED),
        img(100, 100, GREEN),
        img(5, 5, YELLOW)
    );
    // Slot 200px: densities 0.5 and 2. At 1x the 2x one is the smallest covering it: 50 CSS px.
    is(shot(&body, 300.0, 1.0), GREEN, 50, 50);
    is(shot(&body, 300.0, 2.0), GREEN, 100, 100);
}

#[test]
fn a_resize_selects_again() {
    let body = format!(
        "<img srcset=\"{} 100w, {} 400w\">",
        img(10, 10, RED),
        img(80, 80, GREEN)
    );
    let (_e, mut v) = view_at(100.0, 1.0);
    load(&mut v, &page(&body));
    is(measure(&v.render()), RED, 10, 10);
    v.resize(config(400.0, 1.0));
    is(measure(&v.render()), GREEN, 80, 80);
    v.resize(config(100.0, 1.0));
    is(measure(&v.render()), RED, 10, 10);
    assert_eq!(v.image_stats().decoded, 2);

    // A scale factor change selects again too.
    let body = format!(
        "<img srcset=\"{} 1x, {} 2x\">",
        img(10, 10, RED),
        img(40, 40, GREEN)
    );
    load(&mut v, &page(&body));
    is(measure(&v.render()), RED, 10, 10);
    v.resize(config(100.0, 2.0));
    is(measure(&v.render()), GREEN, 40, 40);
    v.resize(config(100.0, 1.0));
    is(measure(&v.render()), RED, 10, 10);
}

#[test]
fn changing_srcset_or_sizes_selects_again() {
    let a = img(10, 10, RED);
    let b = img(30, 30, GREEN);
    let (_e, mut v) = view_at(100.0, 1.0);
    load(&mut v, &page(&format!("<img id=i src=\"{a}\">")));
    is(measure(&v.render()), RED, 10, 10);
    v.mutate(|d| {
        let i = d.element_by_id("i").unwrap();
        d.set_attribute(i, "srcset", &format!("{b} 1x"));
    });
    is(measure(&v.render()), GREEN, 30, 30);
    v.mutate(|d| {
        let i = d.element_by_id("i").unwrap();
        d.set_attribute(i, "srcset", &format!("{a} 50w, {b} 100w"));
        d.set_attribute(i, "sizes", "50px");
    });
    // Slot 50px: densities 1 and 2: the red one at 1x.
    is(measure(&v.render()), RED, 10, 10);
    v.mutate(|d| {
        let i = d.element_by_id("i").unwrap();
        d.set_attribute(i, "sizes", "25px");
    });
    // Slot 25px: densities 2 and 4: the red one at density 2 (10 px / 2).
    is(measure(&v.render()), RED, 5, 5);
}

#[test]
fn sizes_auto_uses_the_laid_out_width() {
    // Viewport 300px: `auto` is the 100px CSS box, not 100vw = 300px. Densities 1 and 4 at
    // 100px pick the 100w red image; at 300px densities 1/3 and 4/3 would pick green.
    let body = format!(
        "<img loading=lazy sizes=auto style='width:100px;height:100px' \
         srcset='{} 100w, {} 400w'>",
        img(100, 100, RED),
        img(400, 400, GREEN)
    );
    let (_e, mut v) = view_at(300.0, 1.0);
    load(&mut v, &page(&body));
    is(measure(&v.render()), RED, 100, 100);

    // Without `loading=lazy`, `auto` is invalid: 100vw = 300px picks the 400w green image.
    let body = format!(
        "<img sizes=auto style='width:100px;height:100px' \
         srcset='{} 100w, {} 400w'>",
        img(100, 100, RED),
        img(400, 400, GREEN)
    );
    let (_e, mut v) = view_at(300.0, 1.0);
    load(&mut v, &page(&body));
    is(measure(&v.render()), GREEN, 100, 100);
}

// Asynchronous images: only the chosen candidate is fetched, and a changed choice keeps the old
// image until the new one arrives.

fn http_view(fetcher: Arc<dyn Fetcher>, policy: Option<Arc<dyn ResourcePolicy>>) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view_with(
        config(100.0, 1.0),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy,
        },
    )
}

fn http_view_at(fetcher: Arc<dyn Fetcher>, css_width: f32) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view_with(
        config(css_width, 1.0),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy: None,
        },
    )
}

fn settle(v: &mut View) {
    let end = Instant::now() + Duration::from_secs(5);
    while v.pending_subresources() > 0 {
        assert!(Instant::now() < end, "timed out");
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
    v.pump(Instant::now());
}

fn count(fetcher: &MockFetcher, url: &str) -> usize {
    fetcher
        .calls()
        .iter()
        .filter(|c| c.url.as_str() == url)
        .count()
}

#[test]
fn only_the_chosen_candidate_is_fetched_and_a_resize_keeps_the_old_image_meanwhile() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/s.png", 200, &[], &png(10, 10, RED));
    fetcher.respond("http://example.test/l.png", 200, &[], &png(80, 80, GREEN));
    let mut v = http_view(fetcher.clone(), None);
    v.load_html(
        &page("<img srcset=\"s.png 100w, l.png 400w\">"),
        Url::parse("http://example.test/").unwrap(),
    );
    settle(&mut v);
    is(measure(&v.render()), RED, 10, 10);
    assert_eq!(fetcher.calls().len(), 1);
    assert_eq!(count(&fetcher, "http://example.test/s.png"), 1);

    // The viewport grows: l.png is chosen. Until it arrives, the red image stays.
    v.resize(config(400.0, 1.0));
    assert_eq!(v.pending_subresources(), 1);
    is(measure(&v.render()), RED, 10, 10);
    settle(&mut v);
    is(measure(&v.render()), GREEN, 80, 80);
    assert_eq!(fetcher.calls().len(), 2);

    // The same choice again, and back to the first: no more requests (and no loop).
    v.resize(ViewConfig {
        height: 250,
        ..config(400.0, 1.0)
    });
    assert_eq!(v.pending_subresources(), 0);
    v.resize(config(100.0, 1.0));
    assert_eq!(v.pending_subresources(), 0);
    is(measure(&v.render()), RED, 10, 10);
    for _ in 0..5 {
        v.pump(Instant::now());
    }
    assert_eq!(fetcher.calls().len(), 2);
    assert_eq!(v.image_stats().decoded, 2);
}

struct BlockContaining(&'static str);

impl ResourcePolicy for BlockContaining {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        assert_eq!(request.destination, Destination::Image);
        if request.url.as_str().contains(self.0) {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_policy_applies_to_the_chosen_url_only() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/a.png", 200, &[], &png(10, 10, RED));
    fetcher.respond("http://example.test/ads.png", 200, &[], &png(10, 10, GREEN));
    let mut v = http_view(fetcher.clone(), Some(Arc::new(BlockContaining("ads"))));
    v.load_html(
        &page("<img srcset=\"a.png 1x, ads.png 2x\">"),
        Url::parse("http://example.test/").unwrap(),
    );
    settle(&mut v);
    is(measure(&v.render()), RED, 10, 10);
    // The blocked candidate was never asked for (the policy runs on the chosen URL only).
    assert_eq!(fetcher.calls().len(), 1);

    // On a 2x view the blocked one is chosen: the image is broken.
    v.resize(config(100.0, 2.0));
    settle(&mut v);
    assert_eq!(fetcher.calls().len(), 1);
    // Broken and without size: the marker bar is at the top.
    let f = v.render();
    assert!(near(px(&f, 5, 1), BLUE));
}

// Alt text.

/// Look for the dark label itself. The icon has low red values in its
/// mountain silhouette, but none of its pixels are dark on all channels.
fn has_ink(f: &Frame, rows: u32) -> bool {
    (0..rows.min(f.height))
        .any(|y| (0..f.width).any(|x| px(f, x, y)[..3].iter().all(|&channel| channel < 100)))
}

fn alt_page(img: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff;color:#000;font-size:24px}}</style>{img}"
    )
}

#[test]
fn a_broken_image_with_alt_shows_the_text() {
    let (_e, mut v) = view_at(300.0, 1.0);
    load(&mut v, &alt_page("<img src=\"nope.png\" alt=\"WWWW\">"));
    assert!(has_ink(&v.render(), 40));
    // Garbage data, a missing src, a blocked scheme: all broken.
    for tag in [
        "<img src=\"data:image/png;base64,AAAA\" alt=\"WWWW\">",
        "<img alt=\"WWWW\">",
        "<img src=\"javascript:alert(1)\" alt=\"WWWW\">",
    ] {
        load(&mut v, &alt_page(tag));
        assert!(has_ink(&v.render(), 40), "{tag}");
    }
}

#[test]
fn an_empty_or_missing_alt_renders_nothing() {
    let (_e, mut v) = view_at(300.0, 1.0);
    for tag in [
        "<img src=\"nope.png\" alt=\"\">",
        "<img src=\"nope.png\" alt=\"   \">",
        "<img src=\"nope.png\">",
    ] {
        load(&mut v, &alt_page(tag));
        assert!(!has_ink(&v.render(), 40), "{tag}");
    }
}

#[test]
fn a_loaded_image_does_not_show_its_alt() {
    let u = img(100, 20, WHITE);
    let (_e, mut v) = view_at(300.0, 1.0);
    load(
        &mut v,
        &alt_page(&format!("<img src=\"{u}\" alt=\"WWWW\">")),
    );
    assert!(!has_ink(&v.render(), 40));
}

#[test]
fn alt_text_takes_room_and_wraps_in_the_specified_box() {
    let (_e, mut v) = view_at(300.0, 1.0);
    load(
        &mut v,
        &alt_page(
            "<img src=\"nope.png\" alt=\"WWWW WWWW\" style=\"display:block\">\
             <div style=\"height:5px;background:#f00\"></div>",
        ),
    );
    let f = v.render();
    // The text is a line or more tall; the red bar is below it, not at the top.
    assert!(near(px(&f, 1, 0), WHITE) || has_ink(&f, 30));
    let bar = (0..f.height).find(|&y| near(px(&f, 290, y), RED)).unwrap();
    assert!(bar >= 20, "the alt text pushes the bar down: {bar}");
    // With `width`/`height` the box keeps the specified size.
    load(
        &mut v,
        &alt_page(
            "<img src=\"nope.png\" alt=\"W\" width=100 height=50 style=\"display:block\">\
             <div style=\"height:5px;background:#f00\"></div>",
        ),
    );
    let f = v.render();
    let bar = (0..f.height).find(|&y| near(px(&f, 290, y), RED)).unwrap();
    assert_eq!(bar, 50);
}

#[test]
fn a_pending_http_image_shows_no_alt_until_it_fails() {
    let fetcher = Arc::new(MockFetcher::new());
    // No answer registered: the fetch fails.
    let mut v = http_view(fetcher.clone(), None);
    v.load_html(
        &alt_page("<img src=\"missing.png\" alt=\"WWWW\">"),
        Url::parse("http://example.test/").unwrap(),
    );
    assert_eq!(v.pending_subresources(), 1);
    let pending = v.render();
    assert!(!has_ink(&pending, 40), "loading is not broken");
    assert!(near(px(&pending, 5, 5), WHITE));
    settle(&mut v);
    let failed = v.render();
    assert!(has_ink(&failed, 40), "failed: the alt text shows");
    assert!(near(px(&failed, 5, 5), [230, 239, 248, 255]));
}

#[test]
fn sizes_auto_with_a_mocked_loader_uses_the_laid_out_width_once() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond(
        "http://example.test/s.png",
        200,
        &[("Content-Type", "image/png")],
        &png(100, 100, RED),
    );
    fetcher.respond(
        "http://example.test/l.png",
        200,
        &[("Content-Type", "image/png")],
        &png(400, 400, GREEN),
    );
    let mut v = http_view_at(fetcher.clone(), 300.0);
    v.load_html(
        &page(
            "<img loading=lazy sizes=auto width=100 height=100 \
             srcset='s.png 100w, l.png 400w'>",
        ),
        Url::parse("http://example.test/").unwrap(),
    );
    settle(&mut v);
    // 100px box: densities 1 and 4 -> s.png alone is requested.
    is(measure(&v.render()), RED, 100, 100);
    assert_eq!(count(&fetcher, "http://example.test/s.png"), 1);
    assert_eq!(count(&fetcher, "http://example.test/l.png"), 0);
    assert_eq!(fetcher.calls().len(), 1);
    // Later pumps and renders do not select again.
    for _ in 0..5 {
        v.pump(Instant::now());
        let _ = v.render();
    }
    assert_eq!(fetcher.calls().len(), 1);
}

#[test]
fn sizes_auto_selects_again_when_a_relayout_changes_the_width() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond(
        "http://example.test/s.png",
        200,
        &[("Content-Type", "image/png")],
        &png(100, 100, RED),
    );
    fetcher.respond(
        "http://example.test/l.png",
        200,
        &[("Content-Type", "image/png")],
        &png(400, 400, GREEN),
    );
    let mut v = http_view_at(fetcher.clone(), 200.0);
    v.load_html(
        &page(
            "<img loading=lazy sizes=auto style='width:50%' \
             srcset='s.png 100w, l.png 400w'>",
        ),
        Url::parse("http://example.test/").unwrap(),
    );
    settle(&mut v);
    // 50% of 200px = 100px: s.png at density 1. The height is the 150px that `sizes=auto` gives
    // an image without one (HTML §15.4.3), also in Chromium.
    is(measure(&v.render()), RED, 100, 150);
    assert_eq!(count(&fetcher, "http://example.test/s.png"), 1);
    assert_eq!(count(&fetcher, "http://example.test/l.png"), 0);
    // 50% of 600px = 300px: l.png at density 400/300, drawn 300x150.
    v.resize(config(600.0, 1.0));
    settle(&mut v);
    is(measure(&v.render()), GREEN, 300, 150);
    assert_eq!(count(&fetcher, "http://example.test/s.png"), 1);
    assert_eq!(count(&fetcher, "http://example.test/l.png"), 1);
    for _ in 0..5 {
        v.pump(Instant::now());
        let _ = v.render();
    }
    assert_eq!(fetcher.calls().len(), 2);
}

#[test]
fn sizes_auto_falls_back_to_100vw_without_a_box() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond(
        "http://example.test/s.png",
        200,
        &[("Content-Type", "image/png")],
        &png(100, 100, RED),
    );
    fetcher.respond(
        "http://example.test/l.png",
        200,
        &[("Content-Type", "image/png")],
        &png(400, 400, GREEN),
    );
    let mut v = http_view_at(fetcher.clone(), 600.0);
    v.load_html(
        &page(
            "<img loading=lazy sizes=auto style='display:none' \
             srcset='s.png 100w, l.png 400w'>",
        ),
        Url::parse("http://example.test/").unwrap(),
    );
    settle(&mut v);
    // No box: `auto` is ignored and 100vw = 600px gives densities 1/6 and 2/3, so the largest
    // (l.png) is chosen.
    assert_eq!(count(&fetcher, "http://example.test/s.png"), 0);
    assert_eq!(count(&fetcher, "http://example.test/l.png"), 1);
}

#[test]
fn hostile_srcset_and_sizes_do_not_hurt() {
    let long_sizes = "(min-width: 1px) 1px,".repeat(5000);
    let long_set = "x.png 2x,".repeat(5000);
    let body = format!(
        "<img src=\"{}\" srcset=\"{long_set}\" sizes=\"{long_sizes}\" alt=\"a\">",
        img(10, 10, RED)
    );
    is(shot(&body, 100.0, 1.0), RED, 10, 10);
}
