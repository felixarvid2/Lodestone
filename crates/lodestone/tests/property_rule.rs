//! End to end: `@property` registered custom properties through the HTML parser, the cascade,
//! layout and paint. A box's width comes from a registered property.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

/// Asserts the red box covers x in 0..w (probing just inside and outside) at y = 5.
fn assert_width(f: &Frame, w: u32) {
    assert_eq!(px(f, w - 2, 5), RED, "inside the right edge");
    assert_eq!(px(f, w + 2, 5), WHITE, "right of the box");
}

fn page(css: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;height:10px;width:var(--w)}}{css}</style>{body}"
    )
}

const RULE: &str = "@property --w { syntax: '<length>'; inherits: false; initial-value: 60px }";

#[test]
fn width_from_the_initial_value() {
    assert_width(&render(&page(RULE, "<div class=b></div>")), 60);
}

#[test]
fn inherits_false_resets_the_child_to_the_initial_value() {
    let css = format!("{RULE} .outer{{--w:120px}}");
    let f = render(&page(&css, "<div class=outer><div class=b></div></div>"));
    assert_width(&f, 60);
    // Without the registration the child inherits the 120px.
    let f = render(&page(
        ".outer{--w:120px}",
        "<div class=outer><div class=b></div></div>",
    ));
    assert_width(&f, 120);
}

#[test]
fn set_on_the_box_itself_and_invalid_values() {
    let css = format!("{RULE} .set{{--w:90px}} .bad{{--w:red}}");
    assert_width(&render(&page(&css, "<div class='b set'></div>")), 90);
    assert_width(&render(&page(&css, "<div class='b bad'></div>")), 60);
    let css = format!("{RULE} .set{{font-size:10px;--w:5em}}");
    assert_width(&render(&page(&css, "<div class='b set'></div>")), 50);
}

#[test]
fn an_invalid_rule_registers_nothing() {
    // Missing `initial-value`: the width is `auto`, so the box fills the viewport.
    let css = "@property --w { syntax: '<length>'; inherits: false }";
    let f = render(&page(css, "<div class=b></div>"));
    assert_eq!(px(&f, 150, 5), RED);
}

#[test]
fn keyword_syntax_components() {
    // Initial value is the keyword `auto`: the block box fills the viewport.
    let rule = "@property --w { syntax: 'auto | <length>'; inherits: false; initial-value: auto }";
    let f = render(&page(rule, "<div class=b></div>"));
    assert_eq!(px(&f, 150, 5), RED, "auto width fills the viewport");
    // A matching length alternative is used.
    let css = format!("{rule} .b{{--w:90px}}");
    assert_width(&render(&page(&css, "<div class=b></div>")), 90);
    // Keywords match ASCII case-insensitively.
    let css = format!("{rule} .b{{--w:AUTO}}");
    let f = render(&page(&css, "<div class=b></div>"));
    assert_eq!(px(&f, 150, 5), RED, "AUTO is the auto keyword");
    // A value that matches no alternative is invalid at computed-value time:
    // non-inheriting, so the initial keyword applies.
    let css = format!("{rule} .b{{--w:50%}}");
    let f = render(&page(&css, "<div class=b></div>"));
    assert_eq!(px(&f, 150, 5), RED);
    // A CSS-wide keyword or malformed keyword syntax registers nothing.
    for bad in [
        "@property --w { syntax: 'inherit | <length>'; inherits: false; initial-value: 60px }",
        "@property --w { syntax: 'auto auto'; inherits: false; initial-value: auto }",
    ] {
        // Not registered: `var(--w)` is invalid at computed-value time, so width is auto.
        let f = render(&page(bad, "<div class=b></div>"));
        assert_eq!(px(&f, 150, 5), RED, "{bad}");
    }
}

#[test]
fn calc_in_typed_registered_values() {
    // <percentage>: the initial value folds to 30% of the 200px viewport.
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        @property --w {syntax:'<percentage>';inherits:false;initial-value:calc(20% + 10%)}\
        .b{background:red;height:10px;width:var(--w)}</style><div class=b></div>";
    assert_width(&render(html), 60);
    // A declared percentage calc is computed before use; a mixed calc does not match.
    let css = "@property --w {syntax:'<percentage>';inherits:false;initial-value:25%}\
        .ok{--w:calc(15% * 2)} .bad{--w:calc(10% + 10px)}";
    assert_width(&render(&page(css, "<div class='b ok'></div>")), 60);
    assert_width(&render(&page(css, "<div class='b bad'></div>")), 50);

    // <length-percentage>: percentage and length combine, with relative units resolved
    // against the element.
    let rule = "@property --w {syntax:'<length-percentage>';inherits:false;\
        initial-value:calc(30% + 20px)}";
    assert_width(&render(&page(rule, "<div class=b></div>")), 80);
    let css = format!("{rule} .set{{font-size:10px;--w:calc(30% + 2em)}}");
    assert_width(&render(&page(&css, "<div class='b set'></div>")), 80);
    let css = format!("{rule} .set{{--w:calc(50% - 20px)}}");
    assert_width(&render(&page(&css, "<div class='b set'></div>")), 80);

    // <integer>: a rounded calc result is usable in another calc().
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        @property --n {syntax:'<integer>';inherits:false;initial-value:calc(2 * 3 + 1)}\
        .b{background:red;height:10px;width:calc(var(--n) * 10px)}</style><div class=b></div>";
    assert_width(&render(html), 70);
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        @property --n {syntax:'<integer>';inherits:false;initial-value:1}\
        .b{background:red;height:10px;width:calc(var(--n) * 10px);--n:calc(2.5)}</style>\
        <div class=b></div>";
    assert_width(&render(html), 30);

    // <angle>: an angle calc rotates a bar by 90 degrees.
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        @property --a {syntax:'<angle>';inherits:false;initial-value:calc(45deg * 2)}\
        #b{position:relative;left:50px;top:50px;width:40px;height:10px;background:red;\
        transform:rotate(var(--a))}</style><div id=b></div>";
    let f = render(html);
    // 40x10 at (50,50), centre (70,55): turned into 10x40, x 65..75, y 35..75.
    assert_eq!(px(&f, 70, 38), RED);
    assert_eq!(px(&f, 70, 72), RED);
    assert_eq!(px(&f, 52, 55), WHITE);
    assert_eq!(px(&f, 88, 55), WHITE);
}
