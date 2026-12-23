//! Context menu information and the secondary button, end to end through `View`:
//! `context_info` over links, images, selections, text fields and empty space, and a
//! secondary-button press that asks for a menu and changes nothing else.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, EmbedderDelegate, Engine, EngineConfig, InputEvent, Modifiers, NavigationDecision,
    NavigationRequest, PointerButton, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const STYLE: &str = "<!DOCTYPE html><style>body{margin:0;font:16px/20px sans-serif}\
    p,a,img,input,form{display:block;margin:0}a{height:20px}img{width:40px;height:20px}\
    input{font:16px monospace;height:30px;box-sizing:border-box}</style>";

const PAGE: &str = "<a id=link href='/dir/x?q=1'>  Click \n   <b>here</b>  now </a>\
    <img id=pic src='pic.png' alt='A picture'>\
    <a id=wrap href='/w'><img id=wimg src='w.png' alt='wrapped'></a>\
    <p id=sel>Selected words here</p><p id=other>Other paragraph</p>\
    <input id=ed value='editable text'><input id=ro readonly value='read only'>\
    <a id=js href='javascript:alert(1)'>script link</a>";

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 240,
        scale_factor: 1.0,
    }
}

fn view(body: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(
        &format!("{STYLE}{body}"),
        Url::parse("https://example.test/dir/page").unwrap(),
    );
    v.drain_events();
    v
}

fn press(v: &mut View, x: f32, y: f32, button: PointerButton) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers: Modifiers::default(),
    });
}

fn release(v: &mut View, x: f32, y: f32, button: PointerButton) {
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button,
        modifiers: Modifiers::default(),
    });
}

fn click(v: &mut View, x: f32, y: f32, button: PointerButton) {
    press(v, x, y, button);
    release(v, x, y, button);
}

/// A point whose hit has this id.
fn point_of(v: &View, id: &str) -> (f32, f32) {
    for y in 0..240 {
        for x in (0..200).step_by(2) {
            if v.hit_test(x as f32, y as f32).and_then(|r| r.id).as_deref() == Some(id) {
                return (x as f32, y as f32);
            }
        }
    }
    panic!("no point on #{id}");
}

fn menu_requests(events: &[ViewEvent]) -> Vec<(f32, f32)> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ContextMenuRequested { x, y } => Some((*x, *y)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_link_gives_its_url_and_collapsed_text() {
    let v = view(PAGE);
    let info = v.context_info(5.0, 10.0);
    let link = info.link.expect("a link");
    assert_eq!(link.url.as_str(), "https://example.test/dir/x?q=1");
    assert_eq!(&*link.text, "Click here now");
    assert!(info.image.is_none() && info.selection.is_none() && !info.editable);
    assert_eq!(
        info.page_url.unwrap().as_str(),
        "https://example.test/dir/page"
    );
}

#[test]
fn an_image_gives_its_source_and_alt() {
    let v = view(PAGE);
    let info = v.context_info(10.0, 30.0);
    let img = info.image.expect("an image");
    assert_eq!(img.url.as_str(), "https://example.test/dir/pic.png");
    assert_eq!(img.alt, "A picture");
    assert!(info.link.is_none());
}

#[test]
fn an_image_without_alt_has_an_empty_one_and_srcset_decides_the_source() {
    let html = format!("{STYLE}<img src=a.png srcset='a.png 1x, b.png 2x' width=40 height=20>");
    let base = Url::parse("https://example.test/dir/page").unwrap();
    for (scale, want) in [(1.0, "a.png"), (2.0, "b.png")] {
        let engine = Engine::new(EngineConfig::default());
        let mut v = engine.create_view(
            ViewConfig {
                width: 200,
                height: 100,
                scale_factor: scale,
            },
            Box::new(AllowAll),
        );
        v.load_html(&html, base.clone());
        let img = v.context_info(5.0, 5.0).image.expect("an image");
        assert_eq!(img.url.as_str(), format!("https://example.test/dir/{want}"));
        assert_eq!(img.alt, "");
    }
}

#[test]
fn a_link_around_an_image_gives_both() {
    let v = view(PAGE);
    let info = v.context_info(10.0, 50.0);
    let link = info.link.expect("a link");
    assert_eq!(link.url.as_str(), "https://example.test/w");
    assert_eq!(&*link.text, "");
    let img = info.image.expect("an image");
    assert_eq!(img.url.as_str(), "https://example.test/dir/w.png");
    assert_eq!(img.alt, "wrapped");
}

#[test]
fn a_selection_is_reported_only_under_the_point() {
    let mut v = view(PAGE);
    // Triple click selects the paragraph.
    for _ in 0..3 {
        click(&mut v, 10.0, 70.0, PointerButton::Primary);
    }
    assert_eq!(v.selected_text(), "Selected words here");
    let inside = v.context_info(30.0, 70.0);
    assert_eq!(inside.selection.as_deref(), Some("Selected words here"));
    assert!(inside.link.is_none() && !inside.editable);
    // Over other text, or empty space, the selection is not the point's.
    assert_eq!(v.context_info(30.0, 90.0).selection, None);
    assert_eq!(v.context_info(190.0, 235.0).selection, None);
    // It still exists.
    assert!(v.has_selection());
}

#[test]
fn a_field_is_editable_unless_readonly_and_reports_its_own_selection() {
    let mut v = view(PAGE);
    let (ex, ey) = point_of(&v, "ed");
    let (rx, ry) = point_of(&v, "ro");
    assert!(v.context_info(ex, ey).editable);
    let ro = v.context_info(rx, ry);
    assert!(!ro.editable);
    assert!(ro.link.is_none() && ro.image.is_none());
    // Select all inside the editable field with Ctrl+A.
    click(&mut v, ex, ey, PointerButton::Primary);
    v.send_input(InputEvent::Key {
        key: lodestone::Key::Char('a'),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        pressed: true,
    });
    let info = v.context_info(ex, ey);
    assert!(info.editable);
    assert_eq!(info.selection.as_deref(), Some("editable text"));
    // Not in the other field.
    assert_eq!(v.context_info(rx, ry).selection, None);
}

#[test]
fn empty_space_and_a_javascript_link_give_nothing() {
    let v = view(PAGE);
    let blank = v.context_info(190.0, 235.0);
    assert!(blank.link.is_none() && blank.image.is_none() && blank.selection.is_none());
    assert!(!blank.editable);
    assert!(blank.page_url.is_some());
    let (jx, jy) = point_of(&v, "js");
    assert!(v.context_info(jx, jy).link.is_none());
    // Outside the viewport, or not finite: only the page URL.
    for (x, y) in [(-1.0, 5.0), (5.0, 500.0), (f32::NAN, 5.0)] {
        let out = v.context_info(x, y);
        assert!(out.link.is_none() && !out.editable);
        assert!(out.page_url.is_some());
    }
}

#[test]
fn without_a_document_the_info_is_empty() {
    let engine = Engine::new(EngineConfig::default());
    let v = engine.create_view(config(), Box::new(AllowAll));
    assert_eq!(v.context_info(1.0, 1.0), lodestone::ContextInfo::default());
}

#[test]
fn a_long_link_text_is_capped() {
    let long = "word ".repeat(1000);
    let v = view(&format!("<a href='/x' style='height:auto'>{long}</a>"));
    let text = v.context_info(5.0, 5.0).link.expect("a link").text;
    assert_eq!(text.chars().count(), 1000);
}

type Log = Rc<RefCell<Vec<String>>>;

struct Recorder(Log);
impl EmbedderDelegate for Recorder {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        self.0.borrow_mut().push(r.url.to_string());
        NavigationDecision::Allow
    }
}

fn nav_view(body: &str) -> (View, Log) {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let mock = MockFetcher::new();
    mock.respond(
        "https://example.test/dir/x",
        200,
        &[("Content-Type", "text/html")],
        b"<p>next</p>",
    );
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(Recorder(Rc::clone(&log))),
            fetcher: Some(Arc::new(mock)),
            policy: None,
        },
    );
    v.load_html(
        &format!("{STYLE}{body}"),
        Url::parse("https://example.test/dir/page").unwrap(),
    );
    log.borrow_mut().clear();
    v.drain_events();
    (v, log)
}

#[test]
fn a_secondary_click_on_a_link_asks_for_a_menu_once_and_does_not_navigate() {
    let (mut v, log) = nav_view("<a id=l href='/dir/x' target=_blank>link</a>");
    press(&mut v, 5.0, 10.0, PointerButton::Secondary);
    let after_press = v.drain_events();
    assert_eq!(menu_requests(&after_press), vec![(5.0, 10.0)]);
    release(&mut v, 5.0, 10.0, PointerButton::Secondary);
    let after_release = v.drain_events();
    assert!(menu_requests(&after_release).is_empty());
    for e in after_press.iter().chain(&after_release) {
        assert!(
            !matches!(
                e,
                ViewEvent::OpenInNewViewRequested { .. } | ViewEvent::NavigationStarted { .. }
            ),
            "{e:?}"
        );
    }
    assert!(log.borrow().is_empty());
    assert!(!v.has_focus());
}

#[test]
fn a_secondary_click_does_not_toggle_submit_focus_or_touch_the_selection() {
    let (mut v, log) = nav_view(
        "<form action='/dir/x'><input id=cb type=checkbox>\
         <input id=t value='abc'><button id=go type=submit>Go</button></form>\
         <p id=p>some text here</p>",
    );
    let cb = v.mutate(|e| e.element_by_id("cb")).unwrap().unwrap();
    for id in ["cb", "go", "t"] {
        let (x, y) = point_of(&v, id);
        click(&mut v, x, y, PointerButton::Secondary);
        assert_eq!(v.is_checked(cb), Some(false), "{id}");
        assert!(!v.has_focus(), "{id}");
    }
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
    // A selection stays through a right click elsewhere, and a right click does not start one.
    v.select_all();
    click(&mut v, 190.0, 235.0, PointerButton::Secondary);
    assert!(v.has_selection());
    v.clear_selection();
    let (px, py) = point_of(&v, "p");
    click(&mut v, px, py, PointerButton::Secondary);
    assert!(!v.has_selection());
}

#[test]
fn every_secondary_press_asks_once_and_the_middle_click_still_opens_a_view() {
    let (mut v, _log) = nav_view("<a href='/dir/x'>link</a>");
    for _ in 0..3 {
        click(&mut v, 5.0, 10.0, PointerButton::Secondary);
    }
    assert_eq!(menu_requests(&v.drain_events()).len(), 3);
    click(&mut v, 5.0, 10.0, PointerButton::Middle);
    let events = v.drain_events();
    assert!(menu_requests(&events).is_empty());
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }))
    );
    // Outside the viewport: no request.
    press(&mut v, -5.0, 10.0, PointerButton::Secondary);
    assert!(menu_requests(&v.drain_events()).is_empty());
}

#[test]
fn image_maps_use_content_coordinates_and_keep_the_image_in_the_menu() {
    let mut v = view(
        "<img id=pic style='width:100px;height:60px;border:2px solid;padding:4px' src=pic.png alt=photo usemap='#hot'>\
        <map name=hot><area id=mask coords='0,0,9,9'>\
        <area id=round shape=circle coords='20,20,10' href='/go' alt='Go here'>\
        <area id=triangle shape=poly coords='50,0 100,0 100,50' href='javascript:alert(1)'>\
        <area id=save shape=default href='data:text/plain,ok' download=map.txt></map>",
    );
    for (x, y, id) in [
        (4., 4., "pic"),
        (10., 10., "mask"),
        (26., 26., "round"),
        (86., 16., "triangle"),
        (16., 56., "save"),
    ] {
        assert_eq!(v.hit_test(x, y).unwrap().id.as_deref(), Some(id));
    }
    assert!(v.context_info(10., 10.).link.is_none());
    assert!(v.context_info(86., 16.).link.is_none());
    let info = v.context_info(26., 26.);
    assert!(info.image.is_some());
    let link = info.link.unwrap();
    assert_eq!(link.text, "Go here");
    assert_eq!(link.url.as_str(), "https://example.test/go");
    click(&mut v, 16., 56., PointerButton::Primary);
    assert!(v.drain_events().iter().any(|e|matches!(e,ViewEvent::DownloadRequested{suggested_filename,..} if suggested_filename=="map.txt")));
}

#[test]
fn image_map_rejects_external_names_and_skips_templates() {
    let v = view(
        "<img id=first usemap='x#nav'><img id=second usemap='#nav'>\
        <template><map name=nav><area shape=default href='/hidden'></map></template>\
        <map name=nav><area shape=default href='/visible'></map>",
    );
    assert!(v.context_info(10., 10.).link.is_none());
    assert_eq!(
        v.context_info(10., 30.).link.unwrap().url.path(),
        "/visible"
    );
}
