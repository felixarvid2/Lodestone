//! End to end: text processing fixes found by the css-text / CSS2 text web-platform-tests:
//! hanging preserved spaces and tabs, other space separators at the end of a line, white space
//! between table boxes, no soft wrap opportunity between an atomic inline and no-break glue, and
//! the `full-width`, `full-size-kana`, Greek and titlecase parts of `text-transform`.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn page(style: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=en><meta charset=utf-8>\
         <style>body{{margin:0;background:#fff}}div{{font:20px/20px monospace}}{style}</style>\
         {body}"
    )
}

/// The first row with a red pixel at column 0 (a red bar after the content).
fn red_y(f: &Frame) -> Option<u32> {
    (0..f.height).find(|&y| {
        let i = ((y * f.width) * 4) as usize;
        let p = &f.rgba[i..i + 4];
        p[0] > 200 && p[1] < 60 && p[2] < 60
    })
}

const BAR: &str = "<div style='height:5px;background:#f00'></div>";

#[test]
fn preserved_tabs_and_spaces_hang_instead_of_wrapping_to_a_line_of_their_own() {
    // "XX" fills the 2ch line; the tab and spaces after it hang; "XX" is on the second line.
    let body = format!("<div style='white-space:pre-wrap;width:2ch'>X<wbr>X\t  \t\t XX</div>{BAR}");
    assert_eq!(red_y(&render(&page("", &body))), Some(40));
    // The same without the wrap opportunity inside the first word.
    let body = format!("<div style='white-space:pre-wrap;width:2ch'>XX\t \t XX</div>{BAR}");
    assert_eq!(red_y(&render(&page("", &body))), Some(40));
}

#[test]
fn hanging_spaces_of_a_right_to_left_line_do_not_move_the_text() {
    let style = "div{width:300px;white-space:pre-wrap;text-align:center;border:1px solid}";
    let hung = render(&page(style, "<div dir=rtl>ab cd  \nef</div>"));
    let plain = render(&page(style, "<div dir=rtl>ab cd\nef</div>"));
    assert_eq!(hung.rgba, plain.rgba);
}

#[test]
fn other_space_separators_hang_at_the_end_of_a_line() {
    // The ideographic space and the en quad at the end of the first line do not widen the
    // shrink-to-fit box.
    let style = "div{float:left;background:#0f0}";
    let with = render(&page(style, "<div>ab&#x3000;&#x2000;<br>ab</div>"));
    let without = render(&page(style, "<div>ab<br>ab</div>"));
    assert_eq!(with.rgba, without.rgba);
    // In `white-space: pre` nothing hangs: the separators count.
    let pre = render(&page(
        "div{float:left;background:#0f0;white-space:pre}",
        "<div>ab&#x3000;<br>ab</div>",
    ));
    assert_ne!(pre.rgba, without.rgba);
}

#[test]
fn white_space_between_table_boxes_is_dropped_whatever_white_space_says() {
    let pretty = "<div style='display:table;white-space:break-spaces'>\n  \
                  <div style='display:table-row'>\n    \
                  <div style='display:table-cell'>x</div>\n  </div>\n</div>";
    let tight = "<div style='display:table;white-space:break-spaces'>\
                 <div style='display:table-row'>\
                 <div style='display:table-cell'>x</div></div></div>";
    assert_eq!(
        render(&page("", pretty)).rgba,
        render(&page("", tight)).rgba
    );
}

#[test]
fn no_wrap_between_an_atomic_inline_and_no_break_glue() {
    // U+0F12 is glue: it stays with the inline-block, overflowing the 100px line.
    let atom = "<span style='display:inline-block;width:100px;height:10px'></span>";
    let body = |text: &str| format!("<div style='width:100px'>{atom}{text}</div>{BAR}");
    let alone = red_y(&render(&page("", &body("")))).unwrap();
    let glued = red_y(&render(&page("", &body("&#xF12;b")))).unwrap();
    assert_eq!(glued, alone);
    // An ordinary letter after it may wrap.
    let wrapped = red_y(&render(&page("", &body("b")))).unwrap();
    assert!(wrapped > alone);
}

#[test]
fn text_transform_full_width_and_full_size_kana() {
    let same = |style: &str, text: &str, expected: &str| {
        let a = render(&page(
            "",
            &format!("<div style='text-transform:{style}'>{text}</div>"),
        ));
        let b = render(&page("", &format!("<div>{expected}</div>")));
        assert_eq!(a.rgba, b.rgba, "{style}: {text}");
    };
    same(
        "full-width",
        "Hi 1!",
        "\u{FF28}\u{FF49}\u{3000}\u{FF11}\u{FF01}",
    );
    same("uppercase full-width", "Hi", "\u{FF28}\u{FF29}");
    same(
        "full-size-kana",
        "\u{30A1}\u{3063}\u{30F5}",
        "\u{30A2}\u{3064}\u{30AB}",
    );
    // Half-width katakana become wide; small half-width kana become full-size first.
    same("full-width", "\u{FF71}\u{FF67}", "\u{30A2}\u{30A1}");
    same("full-size-kana full-width", "\u{FF67}", "\u{30A2}");
    // `capitalize` titlecases the ligature, `uppercase` expands it.
    same("capitalize", "\u{FB01}sh \u{DF}", "Fish Ss");
    same("uppercase", "\u{FB03}x", "FFIX");
}

#[test]
fn text_transform_uppercase_drops_greek_tonos_only_in_greek_text() {
    let upper = |lang: &str, text: &str| {
        render(&page(
            "div{text-transform:uppercase}",
            &format!("<div lang={lang}>{text}</div>"),
        ))
    };
    let expect = |text: &str| render(&page("", &format!("<div>{text}</div>")));
    // In Greek (also through an ancestor's `lang`) the tonos goes; the dialytika stays.
    assert_eq!(
        upper("el", "\u{3B1}\u{3CD}\u{3C1}\u{3B9}\u{3BF}").rgba,
        expect("\u{391}\u{3A5}\u{3A1}\u{399}\u{39F}").rgba
    );
    assert_eq!(upper("el-GR", "\u{390}").rgba, expect("\u{3AA}").rgba);
    let inherited = render(&page(
        "div{text-transform:uppercase}",
        "<section lang=el><div>\u{3AC}</div></section>",
    ));
    assert_eq!(inherited.rgba, expect("\u{391}").rgba);
    // In other languages Unicode's own mapping keeps it.
    assert_eq!(upper("en", "\u{3AC}").rgba, expect("\u{386}").rgba);
    // `elx` is not Greek.
    assert_eq!(upper("elx", "\u{3AC}").rgba, expect("\u{386}").rgba);
}
