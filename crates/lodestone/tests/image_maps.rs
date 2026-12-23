//! Client-side image maps (`<map>` / `<area>`): `usemap` lookup, shape hit testing in the
//! image's content box, `:hover` / cursor / activation (pointer and Enter), and the lookup caps.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Cursor, EmbedderDelegate, Engine, EngineConfig, InputEvent, Key, Modifiers,
    NavigationCause, NavigationDecision, NavigationRequest, OpenDisposition, PointerButton, Url,
    View, ViewConfig, ViewEvent, ViewServices,
};

fn config() -> ViewConfig {
    ViewConfig {
        width: 240,
        height: 700,
        scale_factor: 1.0,
    }
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://example.test/dir/page").unwrap());
    v.drain_events();
    v
}

type Log = Rc<RefCell<Vec<(String, NavigationCause)>>>;

struct Recorder(Log, Rc<std::cell::Cell<NavigationDecision>>);

impl EmbedderDelegate for Recorder {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        self.0.borrow_mut().push((r.url.to_string(), r.cause));
        self.1.get()
    }
}

fn nav_view(html: &str, decision: NavigationDecision) -> (View, Log) {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let verdict = Rc::new(std::cell::Cell::new(NavigationDecision::Allow));
    let mock = MockFetcher::new();
    for (path, body) in [
        (
            "https://example.test/next",
            "<title>Next</title><p>next</p>",
        ),
        (
            "https://example.test/other",
            "<title>Other</title><p>other</p>",
        ),
    ] {
        mock.respond(path, 200, &[("Content-Type", "text/html")], body.as_bytes());
    }
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(Recorder(Rc::clone(&log), Rc::clone(&verdict))),
            fetcher: Some(Arc::new(mock)),
            policy: None,
        },
    );
    v.load_html(html, Url::parse("https://example.test/dir/page").unwrap());
    verdict.set(decision);
    log.borrow_mut().clear();
    v.drain_events();
    (v, log)
}

fn hit_id(v: &View, x: f32, y: f32) -> String {
    let r = v.hit_test(x, y).expect("a hit");
    r.id.unwrap_or(r.tag)
}

fn mv(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerMove { x, y });
}

fn press(v: &mut View, x: f32, y: f32, modifiers: Modifiers) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers,
    });
}

fn release(v: &mut View, x: f32, y: f32, modifiers: Modifiers) {
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers,
    });
}

fn click(v: &mut View, x: f32, y: f32) {
    press(v, x, y, Modifiers::default());
    release(v, x, y, Modifiers::default());
}

fn key(v: &mut View, k: Key, m: Modifiers) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: m,
            pressed,
        });
    }
}

fn cursors(events: &[ViewEvent]) -> Vec<Cursor> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::CursorChanged { cursor } => Some(*cursor),
            _ => None,
        })
        .collect()
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 3] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

const BASE: &str = "<!DOCTYPE html><style>body{margin:0}img{display:block;width:100px;\
    height:100px}map{display:none}</style>";

#[test]
fn every_shape_hits_in_the_image_content_box() {
    let v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         img{display:block;width:100px;height:100px;border:4px solid;padding:6px}map{display:none}\
         </style>\
         <img id=pic usemap='#shapes'>\
         <map name=shapes>\
         <area id=rect shape=rect coords='0,0,40,40' href='/rect'>\
         <area id=circle shape=circle coords='70,20,15' href='/circle'>\
         <area id=poly shape=polygon coords='20,60 60,60 40,90' href='/poly'>\
         <area id=fallback shape=default href='/default'>\
         </map>",
    );
    // The content box starts at (10, 10): 4 px border and 6 px padding.
    for (lx, ly, id, link) in [
        (20.0, 20.0, "rect", "/rect"),
        (0.0, 0.0, "rect", "/rect"),
        (40.0, 40.0, "rect", "/rect"),
        (70.0, 20.0, "circle", "/circle"),
        (85.0, 20.0, "circle", "/circle"),
        (40.0, 75.0, "poly", "/poly"),
        (50.0, 60.0, "poly", "/poly"),
        (95.0, 95.0, "fallback", "/default"),
        (85.5, 20.0, "fallback", "/default"),
        (41.0, 41.0, "fallback", "/default"),
        (85.0, 85.0, "fallback", "/default"),
    ] {
        let (x, y) = (lx + 10.0, ly + 10.0);
        let hit = v.hit_test(x, y).unwrap();
        assert_eq!(hit.tag, "area", "at ({x}, {y})");
        assert_eq!(hit.id.as_deref(), Some(id), "at ({x}, {y})");
        assert_eq!(
            hit.link.unwrap().as_str(),
            format!("https://example.test{link}"),
            "at ({x}, {y})"
        );
    }
    // Border and padding are outside the coordinate space of the image map.
    for (x, y) in [
        (5.0, 50.0),
        (7.0, 50.0),
        (115.0, 50.0),
        (50.0, 5.0),
        (50.0, 115.0),
    ] {
        let hit = v.hit_test(x, y).unwrap();
        assert_eq!(hit.id.as_deref(), Some("pic"));
        assert_eq!(hit.link, None);
    }
    // A coordinate delimiter can be a comma or white space; extra coordinates are ignored.
    let v = view(&format!(
        "{BASE}<img id=pic usemap='#m'><map name=m>\
             <area id=one shape='CiRc' coords='20 20 10, 99' href='/one'>\
             <area id=two shape=poly coords='50,0, 80,0 80,30 7' href='/two'>\
             <area id=three shape=missing coords='0,50, 20,70' href='/three'>\
             </map>"
    ));
    assert_eq!(hit_id(&v, 25.0, 25.0), "one");
    assert_eq!(hit_id(&v, 70.0, 10.0), "two");
    assert_eq!(hit_id(&v, 10.0, 60.0), "three");
}

#[test]
fn map_names_match_inside_the_document_and_only_the_first_map_counts() {
    let v = view(&format!(
        "{BASE}\
         <img id=bare usemap='nav'>\
         <img id=external usemap='other#nav'>\
         <img id=upper usemap='#NAV'>\
         <img id=empty usemap='#'>\
         <img id=first usemap='#nav'>\
         <template><map name=nav><area shape=default href='/hidden'></map></template>\
         <map name=nav><area shape=default href='/one'></map>\
         <map name=nav><area shape=default href='/two'></map>\
         <img id=after usemap='#other'>\
         <map name=other><area id=tail shape=default href='/three'></map>",
    ));
    // The images are 100 px high each in flow.
    for (i, id) in ["bare", "external", "upper", "empty"].iter().enumerate() {
        let r = v.hit_test(50.0, 50.0 + 100.0 * i as f32).unwrap();
        assert_eq!(r.id.as_deref(), Some(*id));
        assert_eq!(r.link, None);
    }
    let r = v.hit_test(50.0, 450.0).unwrap();
    assert_eq!(r.tag, "area");
    assert_eq!(r.link.unwrap().as_str(), "https://example.test/one");
    let r = v.hit_test(50.0, 550.0).unwrap();
    assert_eq!(r.id.as_deref(), Some("tail"));
    assert_eq!(r.link.unwrap().as_str(), "https://example.test/three");
    // A name over 1,024 bytes is never resolved.
    let long = "a".repeat(1025);
    let v = view(&format!(
        "{BASE}<img id=pic usemap='#{long}'><map name='{long}'>\
         <area shape=default href='/no'></map>"
    ));
    let r = v.hit_test(50.0, 50.0).unwrap();
    assert_eq!(r.id.as_deref(), Some("pic"));
    assert_eq!(r.link, None);
}

#[test]
fn the_first_matching_area_wins_and_an_area_without_href_is_a_dead_zone() {
    let html = format!(
        "{BASE}<img id=pic usemap='#m'>\
         <map name=m>\
         <area id=dead shape=rect coords='10,10,20,20'>\
         <area id=small shape=rect coords='0,0,60,60' href='/small'>\
         <area id=large shape=rect coords='0,0,80,80' href='/large'>\
         <area id=rest shape=default href='/rest'>\
         </map>"
    );
    let (mut v, log) = nav_view(&html, NavigationDecision::Allow);
    // A matching area without an href masks the later areas, and activates nothing.
    let hit = v.hit_test(15.0, 15.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("dead"));
    assert_eq!(hit.link, None);
    click(&mut v, 15.0, 15.0);
    assert!(log.borrow().is_empty());
    // Overlapping areas: the first in tree order wins.
    let hit = v.hit_test(50.0, 50.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("small"));
    assert_eq!(hit.link.unwrap().as_str(), "https://example.test/small");
    let hit = v.hit_test(80.0, 80.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("large"));
    assert_eq!(hit.link.unwrap().as_str(), "https://example.test/large");
    // The default area covers the rest of the content box.
    let hit = v.hit_test(90.0, 99.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("rest"));
}

#[test]
fn coordinate_and_size_caps_bound_an_area_lookup() {
    // An area with more numbers than the per-area cap is ignored; later areas still match.
    let too_many = format!("0,0,10,10{}", ",1".repeat(2045));
    let v = view(&format!(
        "{BASE}<img id=pic usemap='#m'><map name=m>\
         <area id=bad shape=rect coords='{too_many}' href='/bad'>\
         <area id=ok shape=default href='/ok'></map>"
    ));
    let hit = v.hit_test(5.0, 5.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("ok"));
    assert_eq!(hit.link.unwrap().as_str(), "https://example.test/ok");
    // Shape and coordinate data past the per-lookup byte cap stops the lookup safely.
    let huge = "9".repeat(70_000);
    let v = view(&format!(
        "{BASE}<img id=pic usemap='#m'><map name=m>\
         <area shape=rect coords='{huge}' href='/bad'>\
         <area shape=default href='/ok'></map>"
    ));
    let hit = v.hit_test(5.0, 5.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("pic"));
    assert_eq!(hit.link, None);
}

#[test]
fn hover_cursor_and_pointer_activation_follow_the_area() {
    let html = format!(
        "{BASE}<style>\
         #flag{{width:20px;height:20px;background:#ff0000}}\
         map:hover + #flag{{background:#00ff00}}\
         map:active + #flag{{background:#0000ff}}\
         </style>\
         <img id=pic usemap='#m'>\
         <map name=m><area id=hot shape=rect coords='0,0,50,50' href='/next'></map>\
         <div id=flag></div>"
    );
    let (mut v, log) = nav_view(&html, NavigationDecision::Allow);
    assert_eq!(pixel(&mut v, 5, 105), [255, 0, 0]);
    // Inside the area: pointer cursor, resolved link and `:hover` on the area and its map.
    mv(&mut v, 25.0, 25.0);
    let events = v.drain_events();
    assert_eq!(cursors(&events), vec![Cursor::Pointer]);
    assert!(events.contains(&ViewEvent::HoveredLinkChanged {
        url: Some(Url::parse("https://example.test/next").unwrap())
    }));
    assert_eq!(pixel(&mut v, 5, 105), [0, 255, 0]);
    // Moving off the area but onto the image leaves the map and drops the link.
    mv(&mut v, 75.0, 75.0);
    let events = v.drain_events();
    assert_eq!(cursors(&events), vec![Cursor::Default]);
    assert!(events.contains(&ViewEvent::HoveredLinkChanged { url: None }));
    assert_eq!(pixel(&mut v, 5, 105), [255, 0, 0]);
    // Pressing the area makes it `:active`; releasing over it follows the link.
    mv(&mut v, 25.0, 25.0);
    v.drain_events();
    press(&mut v, 25.0, 25.0, Modifiers::default());
    assert_eq!(pixel(&mut v, 5, 105), [0, 0, 255]);
    release(&mut v, 25.0, 25.0, Modifiers::default());
    assert_eq!(
        *log.borrow(),
        vec![(
            "https://example.test/next".to_string(),
            NavigationCause::LinkClick
        )]
    );
}

#[test]
fn area_cursor_honours_author_style_and_hrefless_areas_are_not_links() {
    let html = format!(
        "{BASE}<style>\
         #styled{{cursor:crosshair}}\
         img{{width:150px}}\
         </style>\
         <img id=pic usemap='#m'>\
         <map name=m>\
         <area id=styled shape=rect coords='0,0,50,100' href='/a'>\
         <area id=link shape=rect coords='50,0,100,100' href='/b'>\
         <area id=dead shape=rect coords='100,0,150,100'>\
         </map>"
    );
    let (mut v, _log) = nav_view(&html, NavigationDecision::Allow);
    mv(&mut v, 25.0, 25.0);
    let events = v.drain_events();
    assert_eq!(cursors(&events), vec![Cursor::Crosshair]);
    assert!(events.contains(&ViewEvent::HoveredLinkChanged {
        url: Some(Url::parse("https://example.test/a").unwrap())
    }));
    mv(&mut v, 75.0, 25.0);
    let events = v.drain_events();
    assert_eq!(cursors(&events), vec![Cursor::Pointer]);
    assert!(events.contains(&ViewEvent::HoveredLinkChanged {
        url: Some(Url::parse("https://example.test/b").unwrap())
    }));
    mv(&mut v, 125.0, 25.0);
    let events = v.drain_events();
    assert_eq!(cursors(&events), vec![Cursor::Default]);
    assert!(events.contains(&ViewEvent::HoveredLinkChanged { url: None }));
}

#[test]
fn a_pointer_press_focuses_the_area_and_enter_activates_it() {
    let html = format!(
        "{BASE}<img id=pic usemap='#m'>\
         <map name=m>\
         <area id=hot shape=rect coords='0,0,50,50' href='/next'>\
         <area id=dead shape=rect coords='50,0,100,50'>\
         </map>"
    );
    let (mut v, log) = nav_view(&html, NavigationDecision::Allow);
    // An area without href is not focusable.
    press(&mut v, 75.0, 25.0, Modifiers::default());
    assert_eq!(v.focused_id(), None);
    release(&mut v, 75.0, 25.0, Modifiers::default());
    // A primary press on a link area focuses it; releasing elsewhere does not activate it.
    press(&mut v, 25.0, 25.0, Modifiers::default());
    assert_eq!(v.focused_id().as_deref(), Some("hot"));
    assert!(v.has_focus());
    release(&mut v, 75.0, 75.0, Modifiers::default());
    assert!(log.borrow().is_empty());
    assert_eq!(v.focused_id().as_deref(), Some("hot"));
    // Enter is a click on the focused area and follows its link.
    key(&mut v, Key::Enter, Modifiers::default());
    assert_eq!(
        *log.borrow(),
        vec![(
            "https://example.test/next".to_string(),
            NavigationCause::LinkClick
        )]
    );
    assert_eq!(v.url().unwrap().as_str(), "https://example.test/next");
    assert_eq!(v.title().as_deref(), Some("Next"));
}

#[test]
fn enter_and_modified_enter_on_a_focused_area_follow_the_link_rules() {
    let html = format!(
        "{BASE}<img id=pic usemap='#m'>\
         <map name=m>\
         <area id=hot shape=default href='/next'>\
         </map>"
    );
    let (mut v, log) = nav_view(&html, NavigationDecision::Allow);
    press(&mut v, 50.0, 50.0, Modifiers::default());
    release(&mut v, 150.0, 150.0, Modifiers::default());
    assert_eq!(v.focused_id().as_deref(), Some("hot"));
    key(
        &mut v,
        Key::Enter,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    assert!(log.borrow().is_empty(), "Ctrl+Enter opens a new view");
    let opened: Vec<_> = v
        .drain_events()
        .into_iter()
        .filter(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }))
        .collect();
    assert_eq!(
        opened,
        vec![ViewEvent::OpenInNewViewRequested {
            url: Url::parse("https://example.test/next").unwrap(),
            disposition: OpenDisposition::NewBackgroundView,
        }]
    );
    // The delegate can deny a pointer click on an area exactly like a link.
    let (mut v, log) = nav_view(&html, NavigationDecision::Deny);
    click(&mut v, 50.0, 50.0);
    assert_eq!(
        *log.borrow(),
        vec![(
            "https://example.test/next".to_string(),
            NavigationCause::LinkClick
        )]
    );
    assert_eq!(v.url().unwrap().as_str(), "https://example.test/dir/page");
}
