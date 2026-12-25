//! `<optgroup>` label rows in list-box selects (through `View` and pixels): the label paints
//! above its options with the group's computed style, greyed when the group is disabled, and
//! pointer or keyboard interaction never treats it as a selectable row.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, Modifiers, NodeHandle, PointerButton,
    Url, View, ViewConfig, ViewEvent,
};

fn view(body: &str, w: u32, h: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    v.drain_events();
    v
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn count_rect(f: &Frame, x0: u32, y0: u32, x1: u32, y1: u32, p: impl Fn([u8; 4]) -> bool) -> usize {
    (y0..y1.min(f.height))
        .flat_map(|y| (x0..x1.min(f.width)).map(move |x| (x, y)))
        .filter(|&(x, y)| p(px(f, x, y)))
        .count()
}

const LIST: &str = "select{display:block;margin:0;font-size:10px;line-height:20px;width:120px;\
 height:80px;border:0;padding:0;appearance:none;background:#fff}";

fn red(p: [u8; 4]) -> bool {
    p[0] > 150 && p[1] < 100 && p[2] < 100
}

fn blue(p: [u8; 4]) -> bool {
    p[2] > 150 && p[0] < 100 && p[1] < 100
}

#[test]
fn group_label_rows_paint_above_options_with_the_group_style() {
    let css = "optgroup{color:rgb(255,0,0);background:rgb(0,255,0)}\
               optgroup option{color:rgb(0,0,255)}";
    let mut v = view(
        &format!(
            "<style>{LIST}{css}</style><select size=3><optgroup label=Group>\
             <option>A</option><option>B</option></optgroup></select>"
        ),
        200,
        100,
    );
    let f = v.render();
    // The label row is the first row (20px high): its glyphs take the group's red colour.
    assert!(
        count_rect(&f, 0, 0, 120, 20, red) > 0,
        "the group label paints red"
    );
    // The group's background and padding wrap the label and both options.
    let green = |p: [u8; 4]| p[1] > 200 && p[0] < 50 && p[2] < 50;
    assert!(
        count_rect(&f, 0, 0, 120, 60, green) > 200,
        "group background"
    );
    // The options are below the label row and take their own blue colour.
    assert_eq!(count_rect(&f, 0, 0, 120, 20, blue), 0);
    assert!(
        count_rect(&f, 0, 20, 120, 40, blue) > 0,
        "first option blue"
    );
    assert!(
        count_rect(&f, 0, 40, 120, 60, blue) > 0,
        "second option blue"
    );
    // A hidden optgroup hides its label as well as its options.
    let mut v = view(
        &format!(
            "<style>{LIST}optgroup{{display:none}}</style>\
             <select size=3><option>A</option>\
             <optgroup label=Hidden><option>B</option></optgroup></select>"
        ),
        200,
        100,
    );
    let f = v.render();
    let is_dark = |p: [u8; 4]| p[0] < 100 && p[1] < 100 && p[2] < 100;
    assert!(
        count_rect(&f, 0, 0, 120, 20, is_dark) > 0,
        "direct option shows"
    );
    assert_eq!(count_rect(&f, 0, 20, 120, 60, is_dark), 0);
}

#[test]
fn disabled_group_labels_are_greyed_and_author_rules_override_it() {
    let mut v = view(
        &format!(
            "<style>{LIST}</style><select size=3><optgroup label=Group disabled>\
             <option>A</option></optgroup></select>"
        ),
        200,
        80,
    );
    let f = v.render();
    assert_eq!(
        count_rect(&f, 0, 0, 120, 20, |p| p[0] < 100
            && p[1] < 100
            && p[2] < 100),
        0
    );
    let grey = |p: [u8; 4]| {
        p[0].abs_diff(p[1]) < 12 && p[1].abs_diff(p[2]) < 12 && (90..=150).contains(&p[0])
    };
    assert!(
        count_rect(&f, 0, 0, 120, 20, grey) > 0,
        "disabled label grey"
    );
    let mut v = view(
        &format!(
            "<style>{LIST}optgroup:disabled{{color:rgb(200,0,0)}}</style>\
             <select size=3><optgroup label=Group disabled>\
             <option>A</option></optgroup></select>"
        ),
        200,
        80,
    );
    let f = v.render();
    assert!(
        count_rect(&f, 0, 0, 120, 20, red) > 0,
        "author colour on the disabled group"
    );
}

fn click(v: &mut View, x: f32, y: f32) {
    for down in [true, false] {
        let button = PointerButton::Primary;
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers: Modifiers::default(),
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers: Modifiers::default(),
            }
        });
    }
}

fn key(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

fn node(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).unwrap().unwrap()
}

#[test]
fn label_rows_are_not_selected_by_pointer_or_keyboard() {
    let mut v = view(
        &format!(
            "<style>{LIST}</style><select id=s size=3><optgroup label=Group>\
             <option id=a value=1>A</option><option id=b value=2>B</option>\
             </optgroup></select>"
        ),
        200,
        100,
    );
    let s = node(&mut v, "s");
    let a = node(&mut v, "a");
    let b = node(&mut v, "b");
    // Rows are 20px high: label 0..20, A 20..40, B 40..60.
    v.drain_events();
    click(&mut v, 20.0, 10.0);
    assert_eq!(v.focused_id().as_deref(), Some("s"));
    assert_eq!(v.is_checked(a), Some(false));
    assert_eq!(v.is_checked(b), Some(false));
    assert_eq!(v.form_value(s).as_deref(), Some(""));
    assert!(
        !v.drain_events()
            .contains(&ViewEvent::FormControlChanged { node: s })
    );
    // ArrowDown selects the first option, not the label; the next press moves to the second.
    key(&mut v, Key::ArrowDown);
    assert_eq!(v.is_checked(a), Some(true));
    assert_eq!(v.is_checked(b), Some(false));
    key(&mut v, Key::ArrowDown);
    assert_eq!(v.is_checked(a), Some(false));
    assert_eq!(v.is_checked(b), Some(true));
    key(&mut v, Key::ArrowUp);
    assert_eq!(v.is_checked(a), Some(true));
    // A click on the label row keeps the selection where it was.
    click(&mut v, 20.0, 10.0);
    assert_eq!(v.is_checked(a), Some(true));
    assert_eq!(v.is_checked(b), Some(false));
    // Clicking the options still selects them.
    click(&mut v, 20.0, 50.0);
    assert_eq!(v.is_checked(b), Some(true));
    assert_eq!(v.is_checked(a), Some(false));
    click(&mut v, 20.0, 10.0);
    assert_eq!(v.is_checked(b), Some(true));
    assert_eq!(v.form_value(s).as_deref(), Some("2"));
}

#[test]
fn hostile_group_labels_stay_bounded() {
    let mut body = String::from("<select multiple size=3>");
    let long = "g".repeat(2500);
    for i in 0..400 {
        body.push_str(&format!("<optgroup label='{long}{i}'>"));
        body.push_str("<option>x</option></optgroup>");
    }
    body.push_str("</select>");
    let mut v = view(&body, 300, 200);
    let f = v.render();
    assert_eq!(f.width, 300);
    assert_eq!(f.height, 200);
}
