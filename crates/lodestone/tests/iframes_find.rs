//! `<iframe>` part 3e-2: find across the page's and every frame's rendered text. The matches
//! of a frame's document sit at its `<iframe>` in the document tree order and count together
//! with the page's; each document highlights its own share in its own display list; Next and
//! Previous wrap across the page and all frames; the active match is revealed through the
//! frame's scroll containers and its own scroll, then the page's around the outermost
//! `<iframe>`. `stop_finding` and a navigation drop the frame's share too.

use lodestone::{
    AllowAll, Engine, EngineConfig, FindOptions, FindResult, InputEvent, Url, View, ViewConfig,
};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://example.test/page").unwrap());
    v.pump(std::time::Instant::now());
    v.render();
    v.pump(std::time::Instant::now());
    v.render();
    v.drain_events();
    v
}

/// Fixed 20 px lines on both the page and the frame's document.
const STYLE: &str = "<style>body{margin:0}p,div{margin:0;font-size:16px;line-height:20px}</style>";

/// A 200 x 100 borderless iframe whose document is `body`.
fn frame(body: &str) -> String {
    format!(
        "<!DOCTYPE html>{STYLE}\
         <iframe style='border:0;width:200px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        doc(body)
    )
}

/// The frame's own document: a white canvas with 20 px lines.
fn doc(body: &str) -> String {
    format!("<body style='margin:0;background:#ffffff'>{body}")
}

/// A 20 px line of text in the frame's document.
fn line(text: &str) -> String {
    format!("<div style='margin:0;font-size:16px;line-height:20px;height:20px'>{text}</div>")
}

/// A page with a line of text, then a 200 x 100 iframe, then another line.
fn page_around(frame_body: &str) -> String {
    format!(
        "<!DOCTYPE html>{STYLE}\
         <div style='font-size:16px;line-height:20px;height:20px'>page one</div>{}\
         <div style='font-size:16px;line-height:20px;height:20px'>page two</div>",
        frame_doc_at(frame_body)
    )
}

fn frame_doc_at(body: &str) -> String {
    format!(
        "<iframe style='border:0;width:200px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        doc(body)
    )
}

fn opts() -> FindOptions {
    FindOptions::default()
}

fn result(matches: usize, active: Option<usize>) -> FindResult {
    FindResult { matches, active }
}

/// `#FFFF00` at alpha 0.6 over white.
fn is_yellow(r: u8, g: u8, b: u8) -> bool {
    r > 240 && g > 240 && (80..130).contains(&b)
}

/// `#FF9632` at alpha 0.8 over white.
fn is_orange(r: u8, g: u8, b: u8) -> bool {
    r > 240 && (150..190).contains(&g) && (70..115).contains(&b)
}

/// Pixels of the rendered frame in rows `y0..y1` matching `f`.
fn count_rows(v: &mut View, y0: u32, y1: u32, f: impl Fn(u8, u8, u8) -> bool) -> usize {
    let frame = v.render();
    frame
        .rgba
        .chunks_exact(4)
        .enumerate()
        .filter(|(i, p)| {
            let y = *i as u32 / frame.width;
            y >= y0 && y < y1 && f(p[0], p[1], p[2])
        })
        .count()
}

fn count(v: &mut View, f: impl Fn(u8, u8, u8) -> bool) -> usize {
    count_rows(v, 0, u32::MAX, f)
}

#[test]
fn a_frames_text_is_found_and_counted_with_the_pages() {
    let mut v = view(&page_around(&line("frame needle")));
    let r = v.find("needle", opts());
    assert_eq!(r, result(1, Some(0)));
    // The page alone has nothing; the frame's match is the whole find.
    assert_eq!(v.find("page", opts()), result(2, Some(0)));
    assert_eq!(v.find("needle", opts()), result(1, Some(0)));
}

#[test]
fn a_frames_matches_sit_at_its_iframe_in_tree_order() {
    let html = format!(
        "<!DOCTYPE html>{STYLE}\
         <div style='height:20px'>same before</div>{}\
         <div style='height:20px'>same after</div>",
        frame_doc_at(&line("same inside"))
    );
    let mut v = view(&html);
    // The page's line before the iframe, the frame's line, then the page's line after it.
    assert_eq!(v.find("same", opts()), result(3, Some(0)));
    assert_eq!(v.find_next(), result(3, Some(1)), "the frame's one");
    assert_eq!(v.find_next(), result(3, Some(2)), "the page's after it");
    assert_eq!(v.find_previous(), result(3, Some(1)));
    assert_eq!(v.find_previous(), result(3, Some(0)));
}

#[test]
fn next_cycles_across_the_page_and_the_frame() {
    let html = format!(
        "<!DOCTYPE html>{STYLE}\
         <div style='height:20px'>hit</div>{}\
         <div style='height:20px'>hit</div>",
        frame_doc_at(&line("hit"))
    );
    let mut v = view(&html);
    assert_eq!(v.find("hit", opts()), result(3, Some(0)));
    assert_eq!(v.find_next(), result(3, Some(1)), "the frame's one");
    assert_eq!(v.find_next(), result(3, Some(2)), "the page's after it");
    assert_eq!(v.find_next(), result(3, Some(0)), "wraps forward");
    assert_eq!(v.find_previous(), result(3, Some(2)), "wraps backward");
}

#[test]
fn the_frame_highlights_its_own_share() {
    let mut v = view(&frame(&format!("{}{}", line("needle"), line("needle"))));
    assert_eq!(count(&mut v, is_yellow) + count(&mut v, is_orange), 0);
    // The first line of the frame is active (orange), the second yellow.
    assert_eq!(v.find("needle", opts()), result(2, Some(0)));
    assert!(count_rows(&mut v, 0, 20, is_orange) > 20);
    assert_eq!(count_rows(&mut v, 0, 20, is_yellow), 0);
    assert!(count_rows(&mut v, 20, 40, is_yellow) > 20);
    // Moving on makes the second line orange and the first yellow.
    assert_eq!(v.find_next(), result(2, Some(1)));
    assert_eq!(count_rows(&mut v, 0, 20, is_orange), 0);
    assert!(count_rows(&mut v, 0, 20, is_yellow) > 20);
    assert!(count_rows(&mut v, 20, 40, is_orange) > 20);
}

#[test]
fn each_document_paints_its_own_matches() {
    let html = format!(
        "<!DOCTYPE html>{STYLE}\
         <div style='height:20px'>one ab</div>{}\
         <div style='height:20px'>two ab</div>",
        frame_doc_at(&line("three ab ab"))
    );
    let mut v = view(&html);
    assert_eq!(v.find("ab", opts()), result(4, Some(0)));
    // The page's first line is orange; the frame's two matches are yellow.
    assert!(count_rows(&mut v, 0, 20, is_orange) > 20);
    assert!(count_rows(&mut v, 20, 40, is_yellow) > 40);
    assert_eq!(count_rows(&mut v, 20, 40, is_orange), 0);
}

#[test]
fn a_match_below_the_frames_viewport_scrolls_the_frame() {
    let body = format!(
        "{}<div style='height:20px'>needle</div>{}",
        line("x").repeat(20),
        line("y").repeat(20)
    );
    let mut v = view(&frame(&body));
    // A point inside the frame reports the frame's own scroll offset.
    let before = v.hit_test(10.0, 10.0).unwrap().frame.unwrap().scroll_y;
    assert_eq!(before, 0.0);
    assert_eq!(v.find("needle", opts()), result(1, Some(0)));
    let after = v.hit_test(10.0, 10.0).unwrap().frame.unwrap().scroll_y;
    assert!(after > 300.0, "the frame scrolled: {after}");
    // The page did not need to move: the iframe is at the top.
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn a_match_in_a_frame_below_the_fold_scrolls_the_page() {
    let body = format!(
        "{}<div style='height:20px'>needle</div>",
        line("x").repeat(20)
    );
    let page = format!(
        "<!DOCTYPE html>{STYLE}<div style='height:180px'>top</div>{}",
        frame_doc_at(&body)
    );
    let mut v = view(&page);
    assert_eq!(v.scroll_y(), 0.0);
    assert_eq!(v.find("needle", opts()).matches, 1);
    let y = v.scroll_y();
    assert!(y > 0.0, "the page scrolled to the iframe: {y}");
    assert!(count(&mut v, is_orange) > 20, "the active match is visible");
    // Finding it again does not scroll.
    v.find("needle", opts());
    assert_eq!(v.scroll_y(), y);
}

#[test]
fn a_frames_matches_reach_the_page_through_its_scroll_containers() {
    let body = format!(
        "<div id=box style='height:60px;overflow:auto'>\
         {}<div style='height:20px'>needle</div></div>",
        line("x").repeat(10)
    );
    let mut v = view(&frame(&body));
    assert_eq!(v.find("needle", opts()).matches, 1);
    // The container scrolled inside the frame; the frame itself did not need to.
    assert!(count(&mut v, is_orange) > 20, "the match is painted");
}

#[test]
fn matching_is_case_insensitive_in_a_frame_too() {
    let mut v = view(&frame(&line("Foo FOO")));
    assert_eq!(v.find("foo", opts()).matches, 2);
    let mut cs = FindOptions::default();
    cs.case_sensitive = true;
    assert_eq!(v.find("Foo", cs).matches, 1);
}

#[test]
fn nested_frames_are_searched_in_tree_order() {
    let inner = format!(
        "<iframe style='border:0;width:200px;height:20px;display:block' srcdoc=\"{}\"></iframe>",
        doc(&line("same"))
    )
    .replace('"', "&quot;");
    let mut v = view(&frame(&format!("{}{}", line("same"), inner)));
    // The outer frame's line, then the frame inside it.
    assert_eq!(v.find("same", opts()), result(2, Some(0)));
    assert_eq!(v.find_next(), result(2, Some(1)));
}

#[test]
fn hidden_and_empty_frames_contribute_nothing() {
    let html = format!(
        "<!DOCTYPE html>{STYLE}<div style='display:none'>\
         <iframe srcdoc=\"{}\"></iframe></div>\
         <iframe style='border:0;width:200px;height:100px' srcdoc=\"{}\"></iframe>",
        doc(&line("needle")),
        doc(&line("needle"))
    );
    let mut v = view(&html);
    // Only the frame that has a box is searched.
    assert_eq!(v.find("needle", opts()), result(1, Some(0)));
}

#[test]
fn stop_finding_clears_the_frames_highlight() {
    let mut v = view(&frame(&line("needle")));
    v.find("needle", opts());
    assert!(count(&mut v, is_orange) > 0);
    v.stop_finding();
    assert_eq!(count(&mut v, is_orange) + count(&mut v, is_yellow), 0);
    assert_eq!(v.find_next(), FindResult::default());
}

#[test]
fn a_navigation_drops_the_frames_find() {
    let mut v = view(&frame(&line("needle")));
    v.find("needle", opts());
    v.load_html(
        &frame(&line("needle")),
        Url::parse("https://example.test/next").unwrap(),
    );
    v.pump(std::time::Instant::now());
    v.render();
    assert_eq!(v.find_next(), FindResult::default());
    assert_eq!(count(&mut v, is_orange) + count(&mut v, is_yellow), 0);
}

#[test]
fn a_frames_new_document_is_searched_again() {
    let mut v = view(&frame(&line("needle")));
    assert_eq!(v.find("needle", opts()), result(1, Some(0)));
    // The iframe's `srcdoc` changes: it shows another document, which the find searches.
    let next = doc(&line("needle needle")).replace('"', "&quot;");
    v.mutate(|d| {
        let el = d.elements_by_tag("iframe")[0];
        d.set_attribute(el, "srcdoc", &next);
    });
    v.pump(std::time::Instant::now());
    v.render();
    v.pump(std::time::Instant::now());
    v.render();
    let r = v.find_next();
    assert_eq!(r.matches, 2, "the new document's two matches");
    assert!(r.active.is_some());
}

#[test]
fn a_frame_with_a_query_that_finds_nothing_leaves_the_page_alone() {
    let mut v = view(&page_around(&line("frame text")));
    assert_eq!(v.find("page", opts()), result(2, Some(0)));
    assert_eq!(
        count(&mut v, is_orange),
        count_rows(&mut v, 0, 20, is_orange)
    );
}

#[test]
fn hostile_queries_and_points_inside_frames_do_not_panic() {
    let mut v = view(&page_around(&line("needle")));
    let long = "a".repeat(400);
    assert_eq!(v.find(&long, opts()), result(0, None));
    assert_eq!(v.find("zzz", opts()), result(0, None));
    for (x, y) in [(f32::NAN, 10.0), (1.0, f32::INFINITY), (-1.0, -1.0)] {
        let _ = v.hit_test(x, y);
        let _ = v.context_info(x, y);
    }
    v.send_input(InputEvent::PointerMove { x: 10.0, y: 30.0 });
    let _ = v.find("needle", opts());
    let state = v.find_next();
    assert_eq!(state.matches, 1);
}

#[test]
fn the_first_match_at_or_below_the_viewport_top_can_be_a_frames() {
    let body = format!("<div style='height:20px'>hit</div>{}", line("x").repeat(4));
    let page = format!(
        "<!DOCTYPE html>{STYLE}{}{}<div style='height:20px'>hit</div>{}",
        "<div style='height:20px'>x</div>".repeat(10),
        frame_doc_at(&body),
        "<div style='height:20px'>x</div>".repeat(20)
    );
    let mut v = view(&page);
    // The frame's line is at page y = 200, the page's one at y = 300.
    assert_eq!(v.find("hit", opts()), result(2, Some(0)));
    let scroll = |v: &mut View, to: f32| {
        v.send_input(InputEvent::WheelAt {
            x: 10.0,
            y: 10.0,
            delta_x: 0.0,
            delta_y: to,
        });
    };
    // Scrolling past the frame's match makes the page's one below it the first one visible.
    scroll(&mut v, -400.0);
    assert_eq!(v.scroll_y(), 0.0);
    scroll(&mut v, 250.0);
    assert!(
        v.scroll_y() > 230.0 && v.scroll_y() < 280.0,
        "{}",
        v.scroll_y()
    );
    assert_eq!(v.find("hit", opts()), result(2, Some(1)));
    // Scrolling back above it activates the frame's again.
    scroll(&mut v, -150.0);
    assert!(v.scroll_y() < 150.0);
    assert_eq!(v.find("hit", opts()), result(2, Some(0)));
}

#[test]
fn a_frames_own_relayout_searches_its_text_again() {
    let body = "<style>body{margin:0}p{margin:0;font-size:16px;line-height:20px;                height:20px}body:hover p{visibility:hidden}</style>\
                <p>needle</p>";
    let mut v = view(&frame(body));
    assert_eq!(v.find("needle", opts()), result(1, Some(0)));
    // The pointer over the frame hides the line: the frame restyles and lays out, and the find
    // no longer matches its (now hidden) text.
    v.send_input(InputEvent::PointerMove { x: 10.0, y: 10.0 });
    v.pump(std::time::Instant::now());
    v.render();
    assert_eq!(v.find_next(), result(0, None));
    // Leaving the frame brings it back.
    v.send_input(InputEvent::PointerMove { x: 199.0, y: 199.0 });
    v.pump(std::time::Instant::now());
    v.render();
    assert_eq!(v.find_next(), result(1, Some(0)));
}

#[test]
fn the_caps_count_every_documents_matches_together() {
    let body = format!("<div>{}</div>", "x ".repeat(700));
    let page = format!(
        "<!DOCTYPE html>{STYLE}<div>{}</div>{}",
        "x ".repeat(700),
        frame_doc_at(&body)
    );
    let mut v = view(&page);
    assert_eq!(v.find("x", opts()).matches, 1000);
}
