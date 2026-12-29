//! `<meta name="theme-color">`: parsing, media queries, mutations and page documents,
//! through the public `View` API.

use std::time::Instant;

use lodestone::{AllowAll, Color, Engine, EngineConfig, Url, View, ViewConfig, ViewEvent};

const RED: Color = Color::rgb(255, 0, 0);
/// CSS named `green` is `#008000`.
const GREEN: Color = Color::rgb(0, 128, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn view_with(width: u32, height: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view(
        ViewConfig {
            width,
            height,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    )
}

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn colors(events: &[ViewEvent]) -> Vec<Option<Color>> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ThemeColorChanged { color, .. } => Some(*color),
            _ => None,
        })
        .collect()
}

fn load(html: &str) -> (View, Vec<ViewEvent>) {
    let mut view = view_with(200, 100);
    view.load_html(html, u("http://a.test/"));
    let events = view.drain_events();
    (view, events)
}

#[test]
fn first_valid_colour_wins_and_invalid_metas_are_skipped() {
    let (view, events) = load(
        "<meta name=theme-color content='not a colour'>\
         <meta name=theme-color content=''>\
         <meta name=theme-color>\
         <meta name=theme-color content='  #ff0000  '>\
         <meta name=theme-color content=blue>",
    );
    assert_eq!(colors(&events), vec![Some(RED)]);
    assert_eq!(view.theme_color(), Some(RED));

    // A name with surrounding white space and another case matches; named and modern colour
    // forms parse.
    let (view, events) = load("<meta name=' Theme-Color ' content='rgb(0 0 255)'>");
    assert_eq!(colors(&events), vec![Some(BLUE)]);
    assert_eq!(view.theme_color(), Some(BLUE));

    let (view, events) = load("<meta name=theme-color content=rebeccapurple>");
    assert_eq!(colors(&events), vec![Some(Color::rgb(102, 51, 153))]);
    assert_eq!(view.theme_color(), Some(Color::rgb(102, 51, 153)));

    // `transparent` is a valid CSS colour with zero alpha.
    let (view, events) = load("<meta name=theme-color content=transparent>");
    assert_eq!(colors(&events), vec![Some(Color::TRANSPARENT)]);
    assert_eq!(view.theme_color(), Some(Color::TRANSPARENT));

    // A meta inside `<template>` contents is not part of the document.
    let (view, events) = load(
        "<template><meta name=theme-color content=blue></template>\
         <meta name=theme-color content=green>",
    );
    assert_eq!(colors(&events), vec![Some(GREEN)]);
    assert_eq!(view.theme_color(), Some(GREEN));
    let (view, events) = load("<template><meta name=theme-color content=blue></template>");
    assert!(colors(&events).is_empty());
    assert_eq!(view.theme_color(), None);
}

#[test]
fn content_is_bounded_at_1024_bytes() {
    // 1021 spaces and "red" is 1024 bytes; one more space pushes it over the cap.
    let ok = format!("<meta name=theme-color content='{}red'>", " ".repeat(1021));
    let (view, events) = load(&ok);
    assert_eq!(colors(&events), vec![Some(RED)]);
    assert_eq!(view.theme_color(), Some(RED));

    let too_long = format!("<meta name=theme-color content='{}red'>", " ".repeat(1022));
    let (view, events) = load(&too_long);
    assert!(colors(&events).is_empty());
    assert_eq!(view.theme_color(), None);

    let huge = format!("<meta name=theme-color content='{}'>", "a".repeat(100_000));
    let (view, events) = load(&huge);
    assert!(colors(&events).is_empty());
    assert_eq!(view.theme_color(), None);
}

#[test]
fn media_query_must_match_the_current_media() {
    // At 200 CSS px wide: the first meta's query is false, the second matches.
    let (view, events) = load(
        "<meta name=theme-color content=red media='(max-width: 100px)'>\
         <meta name=theme-color content=green media='screen and (min-width: 150px)'>",
    );
    assert_eq!(colors(&events), vec![Some(GREEN)]);
    assert_eq!(view.theme_color(), Some(GREEN));

    // `print` does not match; an invalid list matches nothing; an empty list matches all.
    let (view, _) = load(
        "<meta name=theme-color content=red media=print>\
         <meta name=theme-color content=blue media='(min-width: )'>\
         <meta name=theme-color content=green media=''>",
    );
    assert_eq!(view.theme_color(), Some(GREEN));

    let (view, events) = load("<meta name=theme-color content=red media='(min-width: )'>");
    assert!(colors(&events).is_empty());
    assert_eq!(view.theme_color(), None);

    // The media can stop matching when the viewport changes.
    let (mut view, events) = load("<meta name=theme-color content=red media='(max-width: 150px)'>");
    assert!(colors(&events).is_empty());
    assert_eq!(view.theme_color(), None);
    view.resize(ViewConfig {
        width: 100,
        height: 100,
        scale_factor: 1.0,
    });
    assert_eq!(colors(&view.drain_events()), vec![Some(RED)]);
    assert_eq!(view.theme_color(), Some(RED));
    view.resize(ViewConfig {
        width: 200,
        height: 100,
        scale_factor: 1.0,
    });
    assert_eq!(colors(&view.drain_events()), vec![None]);
    assert_eq!(view.theme_color(), None);

    // Zooming changes the CSS viewport size the query sees (200 / 2 = 100 px wide).
    view.set_zoom(2.0);
    assert_eq!(colors(&view.drain_events()), vec![Some(RED)]);
    assert_eq!(view.theme_color(), Some(RED));
    view.set_zoom(1.0);
    assert_eq!(colors(&view.drain_events()), vec![None]);
    assert_eq!(view.theme_color(), None);
}

#[test]
fn mutations_change_the_theme_colour_and_ignore_unrelated_edits() {
    let (mut view, events) = load(
        "<meta id=a name=theme-color content=red>\
         <meta name=theme-color content=blue>",
    );
    assert_eq!(colors(&events), vec![Some(RED)]);

    // Changing the first meta to a colour reports it.
    view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "content", "green");
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![Some(GREEN)]);
    assert_eq!(view.theme_color(), Some(GREEN));

    // Making the first meta invalid falls through to the second.
    view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "content", "nope");
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![Some(BLUE)]);
    assert_eq!(view.theme_color(), Some(BLUE));

    // A media change on the first meta that keeps it from matching leaves the pick unchanged.
    view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "content", "red");
        d.set_attribute(m, "media", "print");
    });
    view.pump(Instant::now());
    assert!(colors(&view.drain_events()).is_empty());
    assert_eq!(view.theme_color(), Some(BLUE));
    view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "media", "screen");
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![Some(RED)]);
    assert_eq!(view.theme_color(), Some(RED));
    view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "media", "print");
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![Some(BLUE)]);
    assert_eq!(view.theme_color(), Some(BLUE));

    // An unrelated attribute change reports nothing.
    view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "id", "other");
    });
    view.pump(Instant::now());
    assert!(colors(&view.drain_events()).is_empty());
    assert_eq!(view.theme_color(), Some(BLUE));

    // Removing a meta and inserting a new one both update the pick.
    view.mutate(|d| {
        for m in d.elements_by_tag("meta") {
            d.detach(m);
        }
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![None]);
    assert_eq!(view.theme_color(), None);

    view.mutate(|d| {
        let m = d.create_element("meta");
        d.set_attribute(m, "name", "theme-color");
        d.set_attribute(m, "content", "green");
        let head = d.elements_by_tag("head")[0];
        d.append_child(head, m);
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![Some(GREEN)]);
    assert_eq!(view.theme_color(), Some(GREEN));

    // Changing a `name` attribute into `theme-color` makes an earlier element the first pick.
    let (mut view, events) = load(
        "<meta name=other content=blue>\
         <meta name=theme-color content=red>",
    );
    assert_eq!(colors(&events), vec![Some(RED)]);
    view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "name", "theme-color");
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![Some(BLUE)]);
    assert_eq!(view.theme_color(), Some(BLUE));
}

#[test]
fn page_navigation_reports_changes_and_clears_a_colour() {
    let mut view = view_with(200, 100);
    view.load_html(
        "<link rel=icon href=i.png><meta name=theme-color content=red>",
        u("http://a.test/one"),
    );
    let events = view.drain_events();
    assert_eq!(colors(&events), vec![Some(RED)]);
    assert_eq!(view.theme_color(), Some(RED));

    // The commit event order: title, icon, theme colour, then the frame.
    let pos = |want: fn(&ViewEvent) -> bool| events.iter().position(want).unwrap();
    let icon = pos(|e| matches!(e, ViewEvent::FaviconChanged { .. }));
    let color = pos(|e| matches!(e, ViewEvent::ThemeColorChanged { .. }));
    let frame = pos(|e| matches!(e, ViewEvent::FrameInvalidated));
    assert!(icon < color && color < frame);

    // The same colour on the next page is not reported again.
    view.load_html(
        "<meta name=theme-color content=#ff0000>",
        u("http://a.test/two"),
    );
    let events = view.drain_events();
    assert!(colors(&events).is_empty());
    assert_eq!(view.theme_color(), Some(RED));

    // A different colour is.
    view.load_html(
        "<meta name=theme-color content=blue>",
        u("http://a.test/three"),
    );
    assert_eq!(colors(&view.drain_events()), vec![Some(BLUE)]);
    assert_eq!(view.theme_color(), Some(BLUE));

    // A page without one clears it; another page without one reports nothing.
    view.load_html("<p>plain", u("http://a.test/four"));
    assert_eq!(colors(&view.drain_events()), vec![None]);
    assert_eq!(view.theme_color(), None);
    view.load_html("<p>plain again", u("http://a.test/five"));
    assert!(colors(&view.drain_events()).is_empty());
    assert_eq!(view.theme_color(), None);
}

#[test]
fn frame_documents_do_not_change_the_page_theme_colour() {
    let (mut view, events) = load("<iframe srcdoc='<meta name=theme-color content=red>'></iframe>");
    assert!(colors(&events).is_empty());
    assert_eq!(view.theme_color(), None);

    // The page's own meta is reported, not the frame document's.
    view.mutate(|d| {
        let m = d.create_element("meta");
        d.set_attribute(m, "name", "theme-color");
        d.set_attribute(m, "content", "green");
        let head = d.elements_by_tag("head")[0];
        d.append_child(head, m);
    });
    view.pump(Instant::now());
    assert_eq!(colors(&view.drain_events()), vec![Some(GREEN)]);
    assert_eq!(view.theme_color(), Some(GREEN));

    // Changing the frame document's markup does not change the page's colour.
    view.mutate(|d| {
        let frame = d.elements_by_tag("iframe")[0];
        d.set_attribute(
            frame,
            "srcdoc",
            "<meta name=theme-color content=yellow><p>changed",
        );
    });
    view.pump(Instant::now());
    assert!(colors(&view.drain_events()).is_empty());
    assert_eq!(view.theme_color(), Some(GREEN));
}
