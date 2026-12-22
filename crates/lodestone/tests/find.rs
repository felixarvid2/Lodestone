//! Find in page: counting, case and whole-word options, matches across inline elements, the
//! highlight of all matches and of the active one, next/previous with wrap-around, scrolling to
//! an off-screen match (page and nested scroll container), hidden text, `stop_finding`, and
//! matches staying right after a resize and a DOM mutation.

use std::time::Instant;

use lodestone::{
    AllowAll, Engine, EngineConfig, FindOptions, FindResult, InputEvent, Key, Modifiers, Url, View,
    ViewConfig,
};

const W: u32 = 200;
const H: u32 = 200;

fn view_sized(html: &str, width: u32, height: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let config = ViewConfig {
        width,
        height,
        scale_factor: 1.0,
    };
    let mut v = engine.create_view(config, Box::new(AllowAll));
    v.load_html(html, Url::parse("https://example.test/page").unwrap());
    v.drain_events();
    v
}

fn view(html: &str) -> View {
    view_sized(html, W, H)
}

/// Fixed 20 px lines, no margins: line `n` (from 0) spans y = 20n .. 20n + 20.
const BASE: &str = "<!DOCTYPE html><style>body{margin:0}p,div,pre{margin:0;font-size:16px;\
                    line-height:20px}</style>";

fn page(body: &str) -> String {
    format!("{BASE}{body}")
}

fn opts() -> FindOptions {
    FindOptions::default()
}

fn with(f: impl FnOnce(&mut FindOptions)) -> FindOptions {
    let mut o = FindOptions::default();
    f(&mut o);
    o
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

fn result(matches: usize, active: Option<usize>) -> FindResult {
    FindResult { matches, active }
}

#[test]
fn counts_matches_and_honours_case() {
    let mut v = view(&page("<p>Foo foo FOO bar</p>"));
    assert_eq!(v.find("foo", opts()), result(3, Some(0)));
    let cs = with(|o| o.case_sensitive = true);
    assert_eq!(v.find("foo", cs), result(1, Some(0)));
    assert_eq!(v.find("FOO", cs), result(1, Some(0)));
    assert_eq!(v.find("fOo", cs), result(0, None));
}

#[test]
fn whole_word_option() {
    let mut v = view(&page("<p>cat concat cat. cats</p>"));
    assert_eq!(v.find("cat", opts()).matches, 4);
    let ww = with(|o| o.whole_word = true);
    assert_eq!(v.find("cat", ww).matches, 2);
}

#[test]
fn matches_span_inline_elements_but_not_blocks() {
    let mut v = view(&page("<p><b>foo</b>bar</p><p>baz</p><p>qux</p>"));
    assert_eq!(v.find("foobar", opts()).matches, 1);
    assert_eq!(v.find("oba", opts()).matches, 1);
    assert_eq!(v.find("barbaz", opts()).matches, 0, "not across blocks");
    assert_eq!(v.find("bazqux", opts()).matches, 0);
}

#[test]
fn spaces_and_soft_wraps_match_a_space() {
    // A 60 px wide column wraps "alpha beta gamma" onto several lines.
    let mut v = view(&page("<div style='width:60px'>alpha beta   gamma</div>"));
    assert_eq!(v.find("alpha beta", opts()).matches, 1);
    assert_eq!(v.find("beta gamma", opts()).matches, 1);
    assert_eq!(
        v.find("beta  gamma", opts()).matches,
        1,
        "query spaces collapse"
    );
    assert_eq!(v.find("alphabeta", opts()).matches, 0);
}

#[test]
fn text_transform_is_part_of_the_rendered_text() {
    let mut v = view(&page("<p style='text-transform:uppercase'>hello</p>"));
    let cs = with(|o| o.case_sensitive = true);
    assert_eq!(v.find("HELLO", cs).matches, 1);
    assert_eq!(v.find("hello", cs).matches, 0);
    assert_eq!(v.find("hello", opts()).matches, 1);
}

#[test]
fn user_select_none_text_is_found() {
    let mut v = view(&page("<p style='user-select:none'>needle</p>"));
    assert_eq!(v.find("needle", opts()).matches, 1);
}

#[test]
fn hidden_text_is_not_matched() {
    let html = page(
        "<p>seen</p><p style='display:none'>seen</p><p style='visibility:hidden'>seen</p>\
         <details><summary>head</summary><div>seen</div></details>\
         <p>se<span style='visibility:hidden'>x</span>en</p>",
    );
    let mut v = view(&html);
    assert_eq!(v.find("seen", opts()).matches, 1);
    assert_eq!(v.find("head", opts()).matches, 1);
}

#[test]
fn empty_overlong_and_missing_queries_find_nothing() {
    let mut v = view(&page("<p>aaaa</p>"));
    assert_eq!(v.find("", opts()), result(0, None));
    assert_eq!(v.find("zzz", opts()), result(0, None));
    assert_eq!(count(&mut v, is_yellow) + count(&mut v, is_orange), 0);
    let long = "a".repeat(300);
    assert_eq!(v.find(&long, opts()), result(0, None));
    assert_eq!(v.find_next(), result(0, None));
    assert_eq!(v.find_previous(), result(0, None));
}

#[test]
fn matches_are_capped() {
    let body = format!("<p>{}</p>", "x ".repeat(3000));
    let mut v = view(&page(&body));
    assert_eq!(v.find("x", opts()).matches, 1000);
}

#[test]
fn commands_without_a_find_do_nothing() {
    let mut v = view(&page("<p>abc</p>"));
    assert_eq!(v.find_next(), FindResult::default());
    assert_eq!(v.find_previous(), FindResult::default());
    v.stop_finding();
}

#[test]
fn all_matches_and_the_active_one_are_highlighted() {
    let mut v = view(&page("<p>ab</p><p>ab</p><p>ab</p>"));
    assert_eq!(count(&mut v, is_yellow) + count(&mut v, is_orange), 0);
    assert_eq!(v.find("ab", opts()), result(3, Some(0)));
    // The first line is active (orange), the others yellow.
    assert!(count_rows(&mut v, 0, 20, is_orange) > 20);
    assert_eq!(count_rows(&mut v, 0, 20, is_yellow), 0);
    assert!(count_rows(&mut v, 20, 60, is_yellow) > 40);
    assert_eq!(count_rows(&mut v, 20, 60, is_orange), 0);
    // Moving the active match moves the orange.
    assert_eq!(v.find_next(), result(3, Some(1)));
    assert_eq!(count_rows(&mut v, 0, 20, is_orange), 0);
    assert!(count_rows(&mut v, 0, 20, is_yellow) > 20);
    assert!(count_rows(&mut v, 20, 40, is_orange) > 20);
}

#[test]
fn highlight_covers_only_the_matched_chars() {
    let mut v = view(&page("<p>xxxxxxxx ab xxxxxxxx</p>"));
    v.find("ab", opts());
    let frame = v.render();
    let width = frame.width as usize;
    let xs: Vec<usize> = frame
        .rgba
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, p)| is_orange(p[0], p[1], p[2]))
        .map(|(i, _)| i % width)
        .collect();
    let (lo, hi) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
    assert!(hi - lo < 30, "two chars wide, got {lo}..{hi}");
    assert!(lo > 40, "starts after the first word");
}

#[test]
fn find_and_selection_highlights_coexist() {
    let mut v = view(&page("<p>one two</p><p>other</p>"));
    v.find("two", opts());
    v.send_input(InputEvent::Key {
        key: Key::Char('a'),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        pressed: true,
    });
    assert!(v.has_selection());
    // The selection is blue-ish translucent over the find highlight; both leave their traces.
    assert!(count(&mut v, |r, g, b| b > r && b > 200 && g > 150) > 20);
    assert_eq!(v.find_next(), result(1, Some(0)));
    assert!(v.has_selection(), "finding keeps the selection");
}

#[test]
fn next_and_previous_cycle_and_wrap() {
    let mut v = view(&page("<p>ab</p><p>ab</p><p>ab</p>"));
    assert_eq!(v.find("ab", opts()), result(3, Some(0)));
    assert_eq!(v.find_next(), result(3, Some(1)));
    assert_eq!(v.find_next(), result(3, Some(2)));
    assert_eq!(v.find_next(), result(3, Some(0)), "wraps forward");
    assert_eq!(v.find_previous(), result(3, Some(2)), "wraps backward");
    assert_eq!(v.find_previous(), result(3, Some(1)));
}

#[test]
fn several_matches_in_one_line_are_all_painted() {
    let mut v = view(&page("<p>ab ab ab</p>"));
    assert_eq!(v.find("ab", opts()).matches, 3);
    let orange = count(&mut v, is_orange);
    let yellow = count(&mut v, is_yellow);
    assert!(orange > 20 && yellow > 2 * 20, "{orange} {yellow}");
}

#[test]
fn scrolls_an_offscreen_match_into_view() {
    // The match is on line 100: y = 2000, far below the 200 px viewport.
    let body = format!(
        "{}<p>needle</p>{}",
        "<p>x</p>".repeat(100),
        "<p>y</p>".repeat(100)
    );
    let mut v = view(&page(&body));
    assert_eq!(v.scroll_y(), 0.0);
    assert_eq!(v.find("needle", opts()), result(1, Some(0)));
    let y = v.scroll_y();
    assert!(y > 1800.0 && y < 2020.0, "scrolled to the match: {y}");
    assert!(count(&mut v, is_orange) > 40, "active match is on screen");
    // Finding something already on screen does not scroll.
    v.find("needle", opts());
    assert_eq!(v.scroll_y(), y);
}

#[test]
fn navigation_scrolls_back_and_forth() {
    let body = format!(
        "<p>hit</p>{}<p>hit</p>{}",
        "<p>x</p>".repeat(100),
        "<p>y</p>".repeat(50)
    );
    let mut v = view(&page(&body));
    v.find("hit", opts());
    assert_eq!(v.scroll_y(), 0.0);
    v.find_next();
    assert!(v.scroll_y() > 1800.0);
    v.find_next();
    assert_eq!(v.scroll_y(), 0.0, "wrapped to the first match");
    v.find_previous();
    assert!(v.scroll_y() > 1800.0, "back to the last one");
}

#[test]
fn first_match_is_at_or_after_the_scroll_position() {
    let body = format!(
        "<p>hit</p>{}<p>hit</p>{}",
        "<p>x</p>".repeat(100),
        "<p>y</p>".repeat(50)
    );
    let mut v = view(&page(&body));
    v.render();
    // Scroll to just above the second match.
    let target = v.scroll_y() + 20.0 * 101.0 - 40.0;
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: target,
    });
    assert!(v.scroll_y() > 1900.0);
    assert_eq!(v.find("hit", opts()), result(2, Some(1)));
}

#[test]
fn scrolls_nested_scroll_containers() {
    let body = format!(
        "<div id=box style='height:100px;overflow:auto'>{}<p>needle</p>{}</div>",
        "<p>x</p>".repeat(50),
        "<p>y</p>".repeat(10)
    );
    let mut v = view(&page(&body));
    let b = v.mutate(|d| d.element_by_id("box")).flatten().unwrap();
    assert_eq!(v.scroll_offset_of(b), Some((0.0, 0.0)));
    assert_eq!(v.find("needle", opts()), result(1, Some(0)));
    let (_, oy) = v.scroll_offset_of(b).unwrap();
    assert!(oy > 800.0, "the container scrolled: {oy}");
    assert!(
        count(&mut v, is_orange) > 40,
        "visible inside the container"
    );
}

#[test]
fn stop_finding_clears_the_highlights() {
    let mut v = view(&page("<p>ab ab</p>"));
    v.find("ab", opts());
    assert!(count(&mut v, is_orange) > 0);
    v.stop_finding();
    assert_eq!(count(&mut v, is_orange) + count(&mut v, is_yellow), 0);
    assert_eq!(v.find_next(), FindResult::default());
}

#[test]
fn a_new_find_replaces_the_old_highlights() {
    let mut v = view(&page("<p>ab</p><p>cd</p>"));
    v.find("ab", opts());
    v.find("cd", opts());
    assert_eq!(count_rows(&mut v, 0, 20, is_orange), 0);
    assert_eq!(count_rows(&mut v, 0, 20, is_yellow), 0);
    assert!(count_rows(&mut v, 20, 40, is_orange) > 20);
}

#[test]
fn matches_stay_right_after_a_resize() {
    let mut v = view_sized(&page("<div>alpha beta gamma delta alpha</div>"), 400, 200);
    assert_eq!(v.find("alpha beta", opts()), result(1, Some(0)));
    assert_eq!(v.find("alpha", opts()).matches, 2);
    // Narrow: the text wraps onto several lines and "alpha beta" now spans a line break.
    v.resize(ViewConfig {
        width: 70,
        height: 200,
        scale_factor: 1.0,
    });
    assert_eq!(v.find("alpha", opts()).matches, 2);
    v.find_next();
    v.resize(ViewConfig {
        width: 60,
        height: 200,
        scale_factor: 1.0,
    });
    let r = v.find_next();
    assert_eq!(r.matches, 2, "recomputed after the relayout");
    assert!(r.active.is_some());
    assert_eq!(v.find("beta gamma", opts()).matches, 1);
    assert!(
        count(&mut v, is_orange) > 20,
        "a match across a wrap is painted"
    );
    assert_eq!(v.find("alpha", opts()).matches, 2);
    // Highlights follow the new layout: the matched words are painted wherever they wrapped.
    assert!(count(&mut v, is_orange) > 20);
    assert!(count(&mut v, is_yellow) > 20);
}

#[test]
fn matches_follow_dom_changes() {
    let mut v = view(&page("<p id=p>one</p><p>one</p>"));
    assert_eq!(v.find("one", opts()).matches, 2);
    v.mutate(|d| {
        let p = d.element_by_id("p").unwrap();
        let t = d.children(p)[0];
        assert!(d.set_text(t, "one one one"));
    });
    v.pump(Instant::now());
    let r = v.find_next();
    assert_eq!(r.matches, 4);
    assert!(r.active.is_some());
    assert!(count(&mut v, is_yellow) > 0);
}

#[test]
fn a_navigation_drops_the_find() {
    let mut v = view(&page("<p>ab</p>"));
    v.find("ab", opts());
    v.load_html(
        &page("<p>ab</p>"),
        Url::parse("https://example.test/b").unwrap(),
    );
    v.drain_events();
    assert_eq!(v.find_next(), FindResult::default());
    assert_eq!(count(&mut v, is_orange) + count(&mut v, is_yellow), 0);
}

#[test]
fn current_result_distinguishes_an_empty_search_from_a_closed_one() {
    let mut v = view(&page("<p>fish fish</p>"));
    assert_eq!(v.current_find(), None);
    v.find("missing", opts());
    assert_eq!(v.current_find(), Some(result(0, None)));
    v.find("fish", opts());
    v.find_next();
    assert_eq!(v.current_find(), Some(result(2, Some(1))));
    v.stop_finding();
    assert_eq!(v.current_find(), None);
    v.find("fish", opts());
    v.load_html(
        &page("<p>fish</p>"),
        Url::parse("https://elsewhere.test/").unwrap(),
    );
    assert_eq!(v.current_find(), None);
}

#[test]
fn accent_option_and_direct_selection_survive_relayout() {
    let mut v = view(&page(
        "<p>Café</p><div style='height:700px'></div><p>caf<b>é</b> cafeteria</p>",
    ));
    assert_eq!(v.find("cafe", opts()).matches, 1);
    let options = with(|o| {
        o.ignore_accents = true;
        o.whole_word = true;
    });
    // The initial search scrolled down to "cafeteria". Replacing the
    // search starts there. Indexed selection always uses document order.
    assert!(v.scroll_y() > 0.);
    assert_eq!(v.find("cafe", options), result(2, Some(1)));
    assert_eq!(v.find_at(0), Some(result(2, Some(0))));
    assert_eq!(v.scroll_y(), 0.);
    assert_eq!(v.find_at(1), Some(result(2, Some(1))));
    let y = v.scroll_y();
    assert!(y > 0.);
    for index in [2, usize::MAX] {
        assert_eq!(v.find_at(index), None);
        assert_eq!(v.current_find(), Some(result(2, Some(1))));
        assert_eq!(v.scroll_y(), y);
    }
    v.set_zoom(1.1);
    assert_eq!(v.current_find(), Some(result(2, Some(1))));
    assert_eq!(v.find_at(0), Some(result(2, Some(0))));
    assert_eq!(v.scroll_y(), 0.);
    v.stop_finding();
    assert!(v.find_at(0).is_none());
}

#[test]
fn find_rendered_controls_excludes_passwords_hidden_values_and_placeholders() {
    let mut v = view(&page(
        "<input value=needle><textarea>needle</textarea><input type=password value=needle><input type=hidden value=needle><input placeholder=needle><input style='display:none' value=needle>",
    ));
    assert_eq!(v.find("needle", opts()).matches, 2);
    assert!(count(&mut v, is_orange) > 0);
    assert_eq!(v.find_next().active, Some(1));
    assert_eq!(v.find("••", opts()).matches, 0);
}

#[test]
fn regex_find_preserves_offsets_and_bounds_empty_and_invalid_patterns() {
    let mut v = view(&page(
        "<p>Ö <b>Cat</b>42 CAT73 cat4 concatenate42</p><p>Café23</p>",
    ));
    let mut o = with(|o| o.regex = true);
    assert_eq!(v.find(r"cat\d{2}", o).matches, 2);
    assert!(count(&mut v, is_orange) > 0);
    assert_eq!(v.find(r"cat\d*", o).matches, 4);
    o.whole_word = true;
    assert_eq!(v.find(r"cat\d*", o).matches, 3);
    o.case_sensitive = true;
    assert_eq!(v.find(r"cat\d*", o).matches, 1);
    o.ignore_accents = true;
    assert_eq!(v.find(r"Cafe\d+", o).matches, 1);
    for bad in ["(", "^", "a{99999999}", "[", r"\b"] {
        assert_eq!(v.find(bad, o).matches, 0);
    }
}
