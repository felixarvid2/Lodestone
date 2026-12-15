//! End to end, on painted pixels: box generation stays linear on hostile documents (many SVG
//! `<use>` references, many `display: run-in` boxes), and gives the same boxes as before.

use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 100,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

/// How many pixels of `f` are exactly `rgba`.
fn count(f: &Frame, rgba: [u8; 4]) -> usize {
    f.rgba.chunks_exact(4).filter(|p| *p == rgba).count()
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

fn assert_fast(start: Instant, limit: Duration) {
    let e = start.elapsed();
    assert!(e < limit, "took {e:?}");
}

/// A page with two elements of id `t` (a green square, then a red one) and an SVG whose
/// `<use>` elements come after `dangling` references that resolve to nothing.
fn use_page(dangling: usize, uses: &str) -> String {
    let mut svg = String::from("<svg>");
    for _ in 0..dangling {
        svg.push_str("<use href=\"#nope\"></use>");
    }
    svg.push_str(uses);
    svg.push_str("</svg>");
    format!(
        "<!DOCTYPE html><style>body{{margin:0}} .t{{display:block;width:10px;height:10px}}</style>\
         <div id=t class=t style=background:green></div>{svg}\
         <div id=t class=t style=background:red></div>"
    )
}

#[test]
fn use_references_the_first_element_with_the_id() {
    // Both references render a copy of the green square (the first `t` in tree order); a
    // dangling, empty, self or ancestor reference renders nothing.
    let f = render(&use_page(
        3,
        "<use href=\"#t\"></use><use xlink:href=\"#t\"></use><use href=\"#\"></use>\
         <use id=me href=\"#me\"></use><g id=up><use href=\"#up\"></use></g>",
    ));
    assert_eq!(count(&f, GREEN), 300);
    assert_eq!(count(&f, RED), 100);
}

#[test]
fn many_dangling_use_references_are_not_quadratic() {
    // Every `<use>` used to walk the whole document to find its target, and a reference that
    // resolves to nothing never spent the expansion budget, so this took seconds. The ids are
    // now looked up in a map built once per box generation.
    let start = Instant::now();
    let n = 30_000;
    let hostile = render(&use_page(n, "<use href=\"#t\"></use>"));
    assert_fast(start, Duration::from_secs(20));
    // The reference after them still resolves, to the first `t`.
    assert_eq!(count(&hostile, GREEN), 200);
    assert_eq!(count(&hostile, RED), 100);
    assert_eq!(
        hostile.rgba,
        render(&use_page(0, "<use href=\"#t\"></use>")).rgba
    );
}

/// `n` paragraphs, each with an `<i>` before it: a run-in box when `run_in`, otherwise
/// written inline at the start of the paragraph (what the run-in becomes).
fn run_in_page(n: usize, run_in: bool) -> String {
    let mut body = String::new();
    for k in 0..n {
        let text = if k % 2 == 0 { "x" } else { "y" };
        if run_in {
            body.push_str(&format!("<i>{text}</i><p>a</p>"));
        } else {
            body.push_str(&format!("<p><i>{text}</i>a</p>"));
        }
    }
    format!(
        "<!DOCTYPE html><style>body{{margin:0;font-size:8px}} p{{margin:0}}\
         i{{display:{};background:red}}</style>{body}",
        if run_in { "run-in" } else { "inline" }
    )
}

#[test]
fn run_in_boxes_run_into_the_following_block() {
    let f = render(&run_in_page(4, true));
    assert!(count(&f, RED) > 0);
    assert_eq!(f.rgba, render(&run_in_page(4, false)).rgba);
}

#[test]
fn many_run_in_boxes_render_like_inline_content() {
    // The linear-time resolution of many run-ins (see the `box_gen` unit tests) gives the
    // same boxes as writing each run-in inline at the start of its block.
    let hostile = render(&run_in_page(2_000, true));
    assert!(count(&hostile, RED) > 0);
    assert_eq!(hostile.rgba, render(&run_in_page(2_000, false)).rgba);
}

#[test]
fn svg_shapes_stay_in_the_isolated_renderer_with_a_reference_to_html() {
    let frame = render(
        r##"<!doctype html><style>body{margin:0}</style>
        <div id="outside" style="width:10px;height:10px;background:green"></div>
        <svg width="20" height="20" style="display:block">
          <use href="#outside"/>
          <rect x="10" width="10" height="10" fill="red"/>
        </svg>"##,
    );
    assert_eq!(count(&frame, GREEN), 100);
    assert_eq!(count(&frame, RED), 100);
}

#[test]
fn deeply_nested_positioned_boxes_fit_on_a_normal_thread_stack() {
    // Exercise the whole HTML-to-paint call stack, including the optional
    // text marker carried by every positioned box in debug builds.
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let item = r#"<b style="display:table-row-group;overflow:hidden;position:absolute">"#;
            let nested = item.repeat(600);
            let frame = render(&format!(
                "<!doctype html><style>body{{margin:0}}</style>\
                 <div style='background:green;width:10px;height:10px'></div>{nested}leaf"
            ));
            assert_eq!(count(&frame, GREEN), 100);
        })
        .unwrap()
        .join()
        .unwrap();
}
