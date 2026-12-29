//! End to end: `::before` / `::after` with `content` through parse, style, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str, w: u32, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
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
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Number of pixels in `x0..x1`, `y0..y1` that are not white.
fn ink(f: &Frame, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| px(f, x, y) != WHITE)
        .count()
}

fn page(css: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>html,body{{margin:0;background:#fff}}{css}</style><body>{body}</body>"
    )
}

#[test]
fn generated_text_renders_and_takes_space() {
    // Plain: no generated content, and the text of the paragraph is black.
    let plain = render(&page("p{margin:0;font-size:32px}", "<p>M</p>"), 200, 80);
    // Generated red text before, green after, around the black "M".
    let f = render(
        &page(
            "p{margin:0;font-size:32px}\
             p::before{content:'M';color:#f00}p::after{content:'M';color:#008000}",
            "<p>M</p>",
        ),
        200,
        80,
    );
    let has = |c: [u8; 4], x0: u32, x1: u32| (0..60).any(|y| (x0..x1).any(|x| px(&f, x, y) == c));
    assert!(has(RED, 0, 30), "red generated text on the left");
    assert!(has(GREEN, 50, 120), "green generated text on the right");
    assert!(
        has([0, 0, 0, 255], 20, 70),
        "the element's own text in the middle"
    );
    // The first glyph column is red, so the black "M" moved to the right of where it is without.
    assert!(ink(&plain, 0, 0, 25, 60) > 0);
    let black_left = |fr: &Frame| {
        (0..fr.width)
            .find(|&x| (0..60).any(|y| px(fr, x, y) == [0, 0, 0, 255]))
            .unwrap()
    };
    assert!(black_left(&f) > black_left(&plain) + 10);
}

#[test]
fn escapes_and_string_concatenation_render() {
    let one = render(
        &page(
            "p{margin:0;font-size:32px}p::before{content:'AB'}",
            "<p></p>",
        ),
        200,
        80,
    );
    let two = render(
        &page(
            "p{margin:0;font-size:32px}p::before{content:'\\41' \"\\42\"}",
            "<p></p>",
        ),
        200,
        80,
    );
    assert!(ink(&one, 0, 0, 100, 60) > 100);
    assert_eq!(one.rgba, two.rgba);
}

#[test]
fn colored_generated_block_paints_its_box() {
    let f = render(
        &page(
            "div::before{content:'';display:block;width:60px;height:20px;background:#f00;margin:10px}\
             div::after{content:'';display:block;width:40px;height:10px;background:#008000}",
            "<div></div>",
        ),
        200,
        100,
    );
    // The red block: 60x20 at (10, 10); the green one follows at y 40 (10 + 20 + 10 margin).
    assert_eq!(px(&f, 12, 12), RED);
    assert_eq!(px(&f, 69, 29), RED);
    assert_eq!(px(&f, 71, 20), WHITE);
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 5, 35), WHITE);
    assert_eq!(px(&f, 1, 41), GREEN);
    assert_eq!(px(&f, 39, 49), GREEN);
    assert_eq!(px(&f, 41, 45), WHITE);
}

#[test]
fn inline_generated_box_paints_background_and_border() {
    let f = render(
        &page(
            "p{margin:0;font-size:20px}\
             p::before{content:'';display:inline-block;width:30px;height:12px;background:#f00}\
             p::after{content:'  ';padding:0 10px;background:#008000}",
            "<p></p>",
        ),
        200,
        60,
    );
    assert_eq!(px(&f, 5, 8), RED);
    // Whitespace-only inline content collapses to nothing but its padding paints a box.
    assert!(
        (30..60).any(|x| (0..24).any(|y| px(&f, x, y) == GREEN)),
        "green padding box after the red box"
    );
}

#[test]
fn unsupported_content_values_generate_nothing() {
    for content in [
        "counter(a, inherit)",
        "attr(id string)",
        "url(x.png)",
        "none",
        "normal",
        "'x' attr(id string)",
    ] {
        let f = render(
            &page(
                &format!("p{{margin:0;font-size:32px}}p::before{{content:{content};color:#f00}}"),
                "<p id=a></p>",
            ),
            120,
            60,
        );
        assert_eq!(ink(&f, 0, 0, 120, 60), 0, "{content}");
    }
}

#[test]
fn display_none_pseudo_and_content_on_elements_have_no_effect() {
    let f = render(
        &page(
            "p{margin:0;font-size:32px;content:'X'}p::before{content:'X';display:none}",
            "<p></p>",
        ),
        120,
        60,
    );
    assert_eq!(ink(&f, 0, 0, 120, 60), 0);
}

#[test]
fn supports_selector_before_is_true() {
    let f = render(
        &page(
            "div{width:20px;height:20px;background:#f00}\
             @supports selector(::before){div{background:#008000}}\
             @supports selector(::placeholder){div{background:#00f}}",
            "<div></div>",
        ),
        60,
        40,
    );
    // `::placeholder` is supported now, so the second `@supports` applies too.
    assert_eq!(px(&f, 5, 5), BLUE);
}

#[test]
fn attribute_and_fallback_paint_like_their_literal_values() {
    let frame = |value: &str| {
        render(
            &page(
                &format!("p{{margin:0;font-size:32px}}p::before{{content:{value};color:#f00}}"),
                "<p id=a></p>",
            ),
            120,
            60,
        )
    };
    let literal = frame("'a'");
    assert!(ink(&literal, 0, 0, 120, 60) > 0);
    for value in ["attr(id, 'x')", "attr(missing, 'a')"] {
        assert_eq!(frame(value).rgba, literal.rgba, "{value}");
    }
}

#[test]
fn if_in_generated_content_renders_the_selected_branch() {
    // `style()` on the element's custom property selects the text, and the chosen text paints
    // like the same literal content.
    let selected = |variant: &str| {
        render(
            &page(
                &format!(
                    "p{{margin:0;font-size:32px;--variant:{variant}}}p::before{{color:#f00;\
                     content:if(style(--variant: one): 'M'; style(--variant: two): 'N'; else: 'W')}}"
                ),
                "<p></p>",
            ),
            200,
            80,
        )
    };
    let literal = |text: &str| {
        render(
            &page(
                &format!("p{{margin:0;font-size:32px}}p::before{{color:#f00;content:'{text}'}}"),
                "<p></p>",
            ),
            200,
            80,
        )
    };
    assert!(ink(&selected("one"), 0, 0, 200, 80) > 100);
    assert_eq!(selected("one").rgba, literal("M").rgba);
    assert_eq!(selected("two").rgba, literal("N").rgba);
    assert_eq!(selected("other").rgba, literal("W").rgba);
    assert_ne!(
        selected("one").rgba,
        selected("two").rgba,
        "different branches paint different glyphs"
    );
}

#[test]
fn if_in_generated_content_follows_the_viewport_and_supports() {
    let got = |width: u32, branch: &str| {
        render(
            &page(
                &format!(
                    "p{{margin:0;font-size:32px}}p::before{{color:#f00;content:\
                     if(media(width < 100px): 'N'; supports(selector(::before)): '{branch}'; else: 'W')}}"
                ),
                "<p></p>",
            ),
            width,
            80,
        )
    };
    let literal = |width: u32, text: &str| {
        render(
            &page(
                &format!("p{{margin:0;font-size:32px}}p::before{{color:#f00;content:'{text}'}}"),
                "<p></p>",
            ),
            width,
            80,
        )
    };
    assert_eq!(got(60, "X").rgba, literal(60, "N").rgba);
    assert_eq!(got(200, "X").rgba, literal(200, "X").rgba);
}

#[test]
fn if_content_attr_branch_reads_the_attribute() {
    let got = render(
        &page(
            "p{margin:0;font-size:32px}p::before{color:#f00;\
             content:if(supports(display: grid): attr(title); else: 'W')}",
            "<p title=M></p>",
        ),
        200,
        80,
    );
    let literal = render(
        &page(
            "p{margin:0;font-size:32px}p::before{color:#f00;content:'M'}",
            "<p></p>",
        ),
        200,
        80,
    );
    assert_eq!(got.rgba, literal.rgba);
}

/// Bounding box of the non-white pixels: `(x, y, width, height)`.
fn bbox(f: &Frame) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..f.height {
        for x in 0..f.width {
            if px(f, x, y) != WHITE {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    assert!(x1 >= x0 && y1 >= y0, "no ink");
    (x0, y0, x1 - x0 + 1, y1 - y0 + 1)
}

#[test]
fn a_gradient_in_generated_content_uses_the_default_object_size() {
    let f = render(
        &page(
            "p{margin:0}p::before{content:linear-gradient(to right,red,blue)}",
            "<p></p>",
        ),
        420,
        220,
    );
    let (x, y, w, h) = bbox(&f);
    assert_eq!((w, h), (300, 150));
    let left = px(&f, x + 1, y + h / 2);
    let right = px(&f, x + w - 2, y + h / 2);
    assert!(left[0] > 245 && left[2] < 10, "{left:?}");
    assert!(right[2] > 245 && right[0] < 10, "{right:?}");
}

#[test]
fn an_element_with_a_gradient_as_content_is_replaced_with_its_given_size() {
    let f = render(
        &page(
            "#a{content:linear-gradient(to right,red,blue);width:60px;height:30px;margin:10px}",
            "<div id=a><span>text</span></div>",
        ),
        100,
        60,
    );
    assert_eq!(bbox(&f), (10, 10, 60, 30));
    let left = px(&f, 11, 25);
    let right = px(&f, 68, 25);
    assert!(left[0] > 245 && left[2] < 10, "{left:?}");
    assert!(right[2] > 245 && right[0] < 10, "{right:?}");
    assert_eq!(px(&f, 5, 5), WHITE);
}

#[test]
fn an_inline_element_with_a_gradient_as_content_is_replaced() {
    let f = render(
        &page(
            "p{margin:0;font-size:0}span{content:linear-gradient(to right,red,blue);\
             width:40px;height:20px}",
            "<p><span></span></p>",
        ),
        60,
        30,
    );
    assert_eq!(bbox(&f), (0, 0, 40, 20));
    let left = px(&f, 1, 10);
    let right = px(&f, 38, 10);
    assert!(left[0] > 235 && left[2] < 25, "{left:?}");
    assert!(right[2] > 235 && right[0] < 25, "{right:?}");
}

#[test]
fn radial_and_conic_gradients_paint_as_generated_content() {
    let f = render(
        &page(
            "#r{content:radial-gradient(circle,red,blue);width:60px;height:60px}",
            "<div id=r></div>",
        ),
        80,
        80,
    );
    let center = px(&f, 30, 30);
    let corner = px(&f, 1, 1);
    assert!(center[0] > 200 && center[2] < 55, "{center:?}");
    assert!(corner[2] > 200 && corner[0] < 55, "{corner:?}");
    let f = render(
        &page(
            "#c{content:conic-gradient(red 0deg,blue 180deg);width:60px;height:60px}",
            "<div id=c></div>",
        ),
        80,
        80,
    );
    let top = px(&f, 30, 3);
    let bottom = px(&f, 30, 56);
    assert!(top[0] > 200 && top[2] < 55, "{top:?}");
    assert!(bottom[2] > 200 && bottom[0] < 55, "{bottom:?}");
}

#[test]
fn generated_content_gradients_resolve_currentcolor() {
    let f = render(
        &page(
            "#a{color:#ff0000;content:linear-gradient(to right,currentcolor,currentcolor);\
             width:20px;height:10px}",
            "<div id=a></div>",
        ),
        40,
        20,
    );
    assert_eq!(px(&f, 10, 5), RED);
}

#[test]
fn a_replaced_gradient_updates_when_its_style_changes() {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 60,
            height: 40,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &page(
            "#a{content:linear-gradient(to right,red,blue);width:40px;height:20px}\
             #a.b{content:linear-gradient(to right,blue,red)}",
            "<div id=a></div>",
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    let before = view.render();
    assert!(px(&before, 2, 10)[0] > 230, "{:?}", px(&before, 2, 10));
    view.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        d.set_attribute(a, "class", "b");
    });
    let after = view.render();
    assert!(px(&after, 2, 10)[2] > 230, "{:?}", px(&after, 2, 10));
    assert!(px(&after, 37, 10)[0] > 230, "{:?}", px(&after, 37, 10));
}

#[test]
fn hostile_gradient_content_values_do_not_panic() {
    for value in [
        "linear-gradient(",
        "linear-gradient(red, blue",
        "linear-gradient(red)",
        "linear-gradient(red, blue, )",
        "radial-gradient(circle at 1e999px 1e999px, red, blue)",
        "conic-gradient(from 1e999deg, red, blue)",
        "repeating-linear-gradient(red 1e38px, blue -1e38px)",
        "linear-gradient(calc(1e99 * 1e99), blue)",
        "conic-gradient(red 0, blue 0)",
    ] {
        let html = page(&format!("p::before{{content:{value}}}"), "<p></p>");
        let _ = render(&html, 60, 40);
    }
}
