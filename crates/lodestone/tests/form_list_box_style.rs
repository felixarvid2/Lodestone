//! Author styles, disabled and hover painting of list-box option and optgroup rows (through
//! `View` and pixels).

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig, ViewEvent,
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

const LIST: &str = "select{display:block;margin:0;font-size:10px;width:100px;height:39px;\
 border:0;padding:0;appearance:none;background:#fff}";

fn dark(p: [u8; 4]) -> bool {
    p[0] < 100 && p[1] < 100 && p[2] < 100
}

#[test]
fn author_styles_paint_option_and_optgroup_rows() {
    let css = "select{display:block;margin:0;font-size:10px;width:100px;height:100px;\
        border:0;padding:0;appearance:none;background:#fff}\
        #a{background:rgb(255,0,0);color:rgb(0,0,255);padding:4px 8px}\
        optgroup{background:rgb(0,255,0);padding:2px 4px}\
        optgroup option{background:rgb(0,0,255);color:rgb(255,0,0)}";
    let mut v = view(
        &format!(
            "<style>{css}</style><select size=3><option id=a>A</option>\
             <optgroup><option id=b>B</option></optgroup></select>"
        ),
        200,
        160,
    );
    let f = v.render();
    // The first option's own background and padding (line 13px + 4px padding above and below).
    let red = count_rect(&f, 0, 0, 100, 23, |p| p[0] > 200 && p[1] < 50 && p[2] < 50);
    assert!(red > 1000, "red option row: {red}");
    let red_ys: Vec<u32> = (0..40)
        .filter(|&y| {
            (0..100)
                .filter(|&x| px(&f, x, y)[0] > 200 && px(&f, x, y)[1] < 50 && px(&f, x, y)[2] < 50)
                .count()
                > 50
        })
        .collect();
    let height = red_ys.last().unwrap() - red_ys[0] + 1;
    assert!((20..=22).contains(&height), "row height {height}");
    // The option's text is blue on its red background.
    let blue_text = count_rect(&f, 0, 0, 100, 21, |p| {
        p[2] > 150 && p[0] < 100 && p[1] < 100
    });
    assert!(blue_text > 0, "blue text on the red row");
    // The optgroup's green padding is visible around its option; the option's blue background
    // starts after the group's 4px left padding.
    let green = count_rect(&f, 0, 20, 100, 45, |p| p[1] > 200 && p[0] < 50 && p[2] < 50);
    assert!(green > 100, "green optgroup: {green}");
    let (mut min_x, mut max_x) = (u32::MAX, 0);
    for y in 0..45 {
        for x in 0..100 {
            let p = px(&f, x, y);
            if p[2] > 200 && p[0] < 50 && p[1] < 50 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
        }
    }
    assert_eq!(min_x, 4, "the optgroup's left padding");
    assert_eq!(max_x, 95, "the optgroup's right padding");
    // The inner option's text is red on its blue background.
    let red_text = count_rect(&f, 4, 23, 96, 36, |p| {
        p[0] > 150 && p[1] < 100 && p[2] < 100
    });
    assert!(red_text > 0, "red text on the blue row");
}

#[test]
fn disabled_options_are_greyed_and_author_rules_override_it() {
    let mut v = view(
        &format!(
            "<style>{LIST}</style><select size=3><option>A</option>\
                  <option disabled>B</option><option>C</option></select>"
        ),
        200,
        80,
    );
    let f = v.render();
    let normal = count_rect(&f, 0, 0, 100, 13, dark);
    let disabled = count_rect(&f, 0, 13, 100, 26, dark);
    assert!(normal > 0, "the normal option has dark text");
    assert_eq!(disabled, 0, "the disabled option is grey, not black");
    let grey = count_rect(&f, 0, 13, 100, 26, |p| {
        p[0].abs_diff(p[1]) < 12 && p[1].abs_diff(p[2]) < 12 && (90..=150).contains(&p[0])
    });
    assert!(grey > 0, "the disabled option paints grey glyphs");
    // An author colour wins over the UA grey.
    let mut v = view(
        &format!(
            "<style>{LIST} option:disabled{{color:rgb(200,0,0)}}</style>\
                  <select size=3><option>A</option><option disabled>B</option>\
                  <option>C</option></select>"
        ),
        200,
        80,
    );
    let f = v.render();
    let red = count_rect(&f, 0, 13, 100, 26, |p| {
        p[0] > 150 && p[1] < 100 && p[2] < 100
    });
    assert!(red > 0, "author colour on the disabled option");
}

fn is_hover_blue(p: [u8; 4]) -> bool {
    let (r, g, b) = (u16::from(p[0]), u16::from(p[1]), u16::from(p[2]));
    b > 240 && b > r + 20 && b > g + 10
}

#[test]
fn a_hovered_row_gets_a_highlight_without_changing_the_selection() {
    let mut v = view(
        &format!(
            "<style>{LIST}</style><select id=s size=3><option id=a>A</option>\
                  <option id=b>B</option><option id=c>C</option></select>"
        ),
        200,
        80,
    );
    let _ = v.render();
    let a = v.mutate(|e| e.element_by_id("a")).unwrap().unwrap();
    let b = v.mutate(|e| e.element_by_id("b")).unwrap().unwrap();
    let c = v.mutate(|e| e.element_by_id("c")).unwrap().unwrap();
    v.send_input(InputEvent::PointerMove { x: 20.0, y: 19.0 });
    let f = v.render();
    assert!(v.drain_events().contains(&ViewEvent::FrameInvalidated));
    assert_eq!(count_rect(&f, 0, 0, 100, 13, is_hover_blue), 0);
    assert!(count_rect(&f, 0, 13, 100, 26, is_hover_blue) > 100);
    assert_eq!(count_rect(&f, 0, 26, 100, 39, is_hover_blue), 0);
    assert_eq!(v.is_checked(a), Some(false));
    assert_eq!(v.is_checked(b), Some(false));
    assert_eq!(v.is_checked(c), Some(false));
    // Moving within the same row does not repaint.
    v.send_input(InputEvent::PointerMove { x: 40.0, y: 19.0 });
    let _ = v.render();
    assert!(!v.drain_events().contains(&ViewEvent::FrameInvalidated));
    // Moving to another row moves the highlight there; the selection is still untouched.
    v.send_input(InputEvent::PointerMove { x: 20.0, y: 32.0 });
    let f = v.render();
    assert!(v.drain_events().contains(&ViewEvent::FrameInvalidated));
    assert_eq!(count_rect(&f, 0, 13, 100, 26, is_hover_blue), 0);
    assert!(count_rect(&f, 0, 26, 100, 39, is_hover_blue) > 100);
    // Leaving the rows clears it.
    v.send_input(InputEvent::PointerMove { x: 20.0, y: 60.0 });
    let f = v.render();
    assert_eq!(count_rect(&f, 0, 0, 100, 39, is_hover_blue), 0);
    assert_eq!(v.is_checked(a), Some(false));
}

#[test]
fn author_hover_rules_apply_to_list_box_rows() {
    let mut v = view(
        "<style>select{display:block;margin:0;font:20px monospace;width:100px;\
         height:78px;border:0;padding:0;appearance:none;background:#fff}\
         option:hover{color:rgb(0,255,0)}</style>\
         <select id=s size=3><option id=a>A</option><option id=b>B</option>\
         <option id=c>C</option></select>",
        200,
        100,
    );
    let f = v.render();
    let green = |p: [u8; 4]| p[1] > 150 && p[0] < 100 && p[2] < 100;
    assert_eq!(count_rect(&f, 0, 26, 100, 52, green), 0);
    // Row heights are 1.2 * 20 + 1 = 25px.
    v.send_input(InputEvent::PointerMove { x: 20.0, y: 37.0 });
    let f = v.render();
    assert!(
        count_rect(&f, 0, 25, 100, 50, green) > 0,
        "hovered row text is green"
    );
    assert_eq!(count_rect(&f, 0, 0, 100, 25, green), 0);
    let b = v.mutate(|e| e.element_by_id("b")).unwrap().unwrap();
    assert_eq!(v.is_checked(b), Some(false));
    // A click still selects the hovered row.
    v.send_input(InputEvent::PointerDown {
        x: 20.0,
        y: 37.0,
        button: lodestone::PointerButton::Primary,
        modifiers: lodestone::Modifiers::default(),
    });
    v.send_input(InputEvent::PointerUp {
        x: 20.0,
        y: 37.0,
        button: lodestone::PointerButton::Primary,
        modifiers: lodestone::Modifiers::default(),
    });
    let _ = v.render();
    assert_eq!(v.is_checked(b), Some(true));
    let s = v.mutate(|e| e.element_by_id("s")).unwrap().unwrap();
    assert_eq!(v.form_value(s).as_deref(), Some("B"));
}
