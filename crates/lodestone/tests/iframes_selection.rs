//! `<iframe>` end to end (part 3e): text selection (drag and Ctrl+A / Ctrl+C) inside a
//! frame's document, and find searching the page and the frames in tree order.

use lodestone::{
    AllowAll, Engine, EngineConfig, FindOptions, Frame, InputEvent, Key, Modifiers, PointerButton,
    Url, View, ViewConfig, ViewEvent,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];

fn config(w: u32, h: u32) -> ViewConfig {
    ViewConfig {
        width: w,
        height: h,
        scale_factor: 1.0,
    }
}

fn page(html: &str, w: u32, h: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(w, h), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.drain_events();
    v
}

/// A page whose only content is a borderless 120 x 100 iframe at the top left showing `doc`
/// as `srcdoc`.
fn framed(doc: &str) -> View {
    let doc = doc.replace('&', "&amp;").replace('"', "&quot;");
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:120px;height:100px;display:block' srcdoc=\"{doc}\"></iframe>"
    );
    page(&html, 200, 200)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn press(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn release(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn mv(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerMove { x, y });
}

fn drag(v: &mut View, from: (f32, f32), to: (f32, f32)) {
    press(v, from.0, from.1);
    mv(v, to.0, to.1);
    release(v, to.0, to.1);
}

fn key(v: &mut View, c: char) {
    v.send_input(InputEvent::Key {
        key: Key::Char(c),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        pressed: true,
    });
}

/// Pixels of the rendered frame in the iframe's area matching `f`.
fn count_frame(v: &mut View, f: impl Fn(u8, u8, u8) -> bool) -> usize {
    let frame = v.render();
    let mut n = 0;
    for y in 0..100 {
        for x in 0..120 {
            let p = px(&frame, x, y);
            if f(p[0], p[1], p[2]) {
                n += 1;
            }
        }
    }
    n
}

fn bluish(r: u8, g: u8, b: u8) -> bool {
    b > 200 && r < 220 && g < 235 && b > r.saturating_add(40)
}

fn is_yellow(r: u8, g: u8, b: u8) -> bool {
    r > 240 && g > 240 && (80..130).contains(&b)
}

fn is_orange(r: u8, g: u8, b: u8) -> bool {
    r > 240 && (150..190).contains(&g) && (70..115).contains(&b)
}

const TEXT: &str = "<!DOCTYPE html><style>body{margin:0}p,div{margin:0;font-size:16px;\
                    line-height:20px}</style><p>hi there</p>";

#[test]
fn a_drag_inside_a_frame_selects_its_text() {
    let mut v = framed(TEXT);
    assert_eq!(v.selected_text(), "");
    drag(&mut v, (1.0, 10.0), (110.0, 10.0));
    assert_eq!(v.selected_text(), "hi there");
    assert!(v.has_selection());
    // The selection highlight paints inside the frame's content box.
    assert!(count_frame(&mut v, bluish) > 0);
}

#[test]
fn a_press_inside_a_frame_clears_the_page_selection() {
    let mut v = page(
        "<!DOCTYPE html><style>body{margin:0}p{margin:0;font-size:16px;line-height:20px}\
         iframe{position:absolute;left:130px;top:0;border:0;width:120px;height:100px}</style>\
         <p>page text</p><iframe srcdoc=\"&lt;style&gt;body,p{margin:0}&lt;/style&gt;&lt;p&gt;frame&lt;/p&gt;\"></iframe>",
        400,
        200,
    );
    drag(&mut v, (1.0, 10.0), (100.0, 10.0));
    assert_eq!(v.selected_text(), "page text");
    // A press in the frame selects there; the page's selection goes away.
    drag(&mut v, (131.0, 10.0), (200.0, 10.0));
    assert_eq!(v.selected_text(), "frame");
    assert!(v.has_selection());
}

#[test]
fn ctrl_a_in_a_frame_selects_all_its_text_and_ctrl_c_copies_it() {
    let mut v = framed(TEXT);
    // A press in the frame selects there (a collapsed selection).
    press(&mut v, 5.0, 10.0);
    release(&mut v, 5.0, 10.0);
    assert_eq!(v.selected_text(), "");
    key(&mut v, 'a');
    assert_eq!(v.selected_text(), "hi there");
    v.drain_events();
    key(&mut v, 'c');
    let copied: Vec<String> = v
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::CopyRequested { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(copied, vec!["hi there".to_owned()]);
}

#[test]
fn find_counts_matches_in_the_page_and_the_frame() {
    let html = "<!DOCTYPE html><style>body{margin:0}p{margin:0;font-size:16px;\
                line-height:20px}</style><p>cat page</p>\
                <iframe style='border:0;width:120px;height:100px' srcdoc=\"&lt;p&gt;cat frame&lt;/p&gt;\"></iframe>";
    let mut v = page(html, 400, 200);
    let r = v.find("cat", FindOptions::default());
    assert_eq!((r.matches, r.active.is_some()), (2, true));
    // Every match is highlighted; the frame paints its own.
    assert!(count_frame(&mut v, is_yellow) > 0);
    let r = v.find_next();
    assert_eq!(r.matches, 2);
    assert_eq!(r.active, Some(1));
    let r = v.find_next();
    assert_eq!(r.active, Some(0));
}

#[test]
fn find_reveals_a_match_below_the_frame_fold() {
    let lines: String = (0..20)
        .map(|i| format!("<p>line {i}</p>"))
        .collect::<String>();
    let doc = format!(
        "<!DOCTYPE html><style>body{{margin:0}}p{{margin:0;font-size:16px;\
         line-height:20px}}</style>{lines}<p>needle</p>"
    );
    let mut v = framed(&doc);
    let r = v.find("needle", FindOptions::default());
    assert_eq!((r.matches, r.active), (1, Some(0)));
    // The frame scrolled to the active match: its highlight is visible.
    assert!(count_frame(&mut v, is_orange) > 0);
}

#[test]
fn find_next_reveals_the_other_frame() {
    let html = "<!DOCTYPE html><style>body{margin:0}p{margin:0;font-size:16px;\
                line-height:20px}</style><p>needle page</p>\
                <iframe style='border:0;width:120px;height:100px' srcdoc=\"&lt;p&gt;needle frame&lt;/p&gt;\"></iframe>";
    let mut v = page(html, 400, 200);
    let r = v.find("needle", FindOptions::default());
    assert_eq!(r.matches, 2);
    assert_eq!(r.active, Some(0));
    let r = v.find_next();
    assert_eq!(r.active, Some(1));
    // The frame's match is the active (orange) one now.
    assert!(count_frame(&mut v, is_orange) > 0);
}

#[test]
fn a_blank_frame_has_no_selectable_text_and_no_match() {
    let html = "<!DOCTYPE html><style>body{margin:0}</style><p>cat</p>\
                <iframe style='border:0;width:120px;height:100px'></iframe>";
    let mut v = page(html, 400, 200);
    let r = v.find("cat", FindOptions::default());
    assert_eq!((r.matches, r.active), (1, Some(0)));
    assert_eq!(px(&v.render(), 150, 10), WHITE);
    drag(&mut v, (60.0, 30.0), (100.0, 30.0));
    // The empty frame document has no text: the page's selection is cleared instead.
    assert_eq!(v.selected_text(), "");
}
