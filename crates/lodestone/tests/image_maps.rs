//! Image maps through `View`: the pointer cursor, click and keyboard activation of `<area>`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lode_net::MockFetcher;

use lodestone::{
    Cursor, EmbedderDelegate, Engine, EngineConfig, InputEvent, Key, Modifiers, NavigationDecision,
    NavigationRequest, PointerButton, Url, View, ViewConfig, ViewEvent, ViewServices,
};

/// Records the path of every navigation the page asks for (and allows it).
#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<String>>>);

impl EmbedderDelegate for Recorder {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        self.0.borrow_mut().push(r.url.path().to_owned());
        NavigationDecision::Allow
    }
}

const PAGE: &str = "<!DOCTYPE html><style>body{margin:0}img{display:block;width:100px;height:100px}\
    </style><img src=x.png usemap='#m'>\
    <map name=m><area shape=rect coords='0,0,49,49' href='/rect'>\
    <area shape=circle coords='75,75,10' href='/circle'>\
    <area shape=poly coords='60,0 99,0 99,40' href='/poly'>\
    <area shape=rect coords='0,60,30,99' alt=dead></map>";

fn view() -> (View, Recorder) {
    let rec = Recorder::default();
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(rec.clone()),
            fetcher: Some(Arc::new(MockFetcher::new())),
            policy: None,
        },
    );
    v.load_html(PAGE, Url::parse("https://example.test/dir/page").unwrap());
    rec.0.borrow_mut().clear();
    v.drain_events();
    (v, rec)
}

fn click(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerMove { x, y });
    for down in [true, false] {
        let modifiers = Modifiers::default();
        let button = PointerButton::Primary;
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            }
        });
    }
}

fn navigations(rec: &Recorder) -> Vec<String> {
    std::mem::take(&mut rec.0.borrow_mut())
}

fn cursor(v: &mut View, x: f32, y: f32) -> Option<Cursor> {
    v.send_input(InputEvent::PointerMove { x, y });
    v.drain_events().into_iter().rev().find_map(|e| match e {
        ViewEvent::CursorChanged { cursor } => Some(cursor),
        _ => None,
    })
}

#[test]
fn each_shape_navigates_and_the_cursor_is_a_pointer_over_links_only() {
    let (mut v, rec) = view();
    assert_eq!(cursor(&mut v, 10., 10.), Some(Cursor::Pointer));
    for (x, y, path) in [
        (10., 10., "/rect"),
        (75., 75., "/circle"),
        (90., 10., "/poly"),
    ] {
        click(&mut v, x, y);
        assert_eq!(navigations(&rec), [path], "at {x},{y}");
    }
    // Outside every area, and on an area without `href`: no link, no navigation.
    for (x, y) in [(60., 30.), (10., 80.)] {
        click(&mut v, x, y);
        assert!(navigations(&rec).is_empty(), "at {x},{y}");
    }
    assert_eq!(cursor(&mut v, 10., 80.), Some(Cursor::Default));
}

#[test]
fn enter_activates_a_focused_area() {
    let (mut v, rec) = view();
    click(&mut v, 10., 10.);
    navigations(&rec);
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: Key::Enter,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
    assert_eq!(navigations(&rec), ["/rect"]);
}
