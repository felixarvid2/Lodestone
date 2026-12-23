//! End to end: the `contain` property (CSS Containment 2 §2): `paint` clipping, stacking and
//! containing block, `size` and `inline-size` containment, and `style` containment of counters
//! and quotes, checked on layout text and painted pixels.

use lode_layout::{LayoutBox, ListMarker, Size};
use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

/// Marker and line texts of the page, in tree order (one entry per line or marker).
fn texts(css: &str, body: &str) -> Vec<String> {
    let doc = lode_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let author = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
    let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &author]);
    let fonts = lode_text::FontContext::with_bundled_fonts();
    let tree = lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 800.0,
            height: 600.0,
        },
    );
    let mut out = Vec::new();
    if let Some(root) = &tree.root {
        collect(root, &mut out);
    }
    out
}

fn collect(b: &LayoutBox, out: &mut Vec<String>) {
    if let Some(ListMarker::Text(f)) = &b.marker {
        out.push(f.text.trim().to_string());
    }
    for l in &b.lines {
        let s: String = l.fragments.iter().map(|f| f.text.as_ref()).collect();
        out.push(s.trim().to_string());
    }
    for c in &b.children {
        collect(c, out);
    }
}

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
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
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn page(css: &str, body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}{css}</style>{body}")
}

// ---------- style containment ----------

#[test]
fn counter_increment_and_set_create_a_fresh_counter_in_the_subtree() {
    // CSS Containment 2 §3.4: the style-contained element itself is outside its subtree.
    let t = texts(
        "div{display:block}.c{contain:style;counter-increment:n}\
         .c::before,.c::after{content:counters(n,'.') ' '}\
         .c::after{counter-increment:n 2}",
        "<div class=c></div>",
    );
    assert_eq!(t.join("|"), "1 1.2");
    let t = texts(
        "div{display:block}.c{contain:style;counter-set:n 1}\
         .c::before,.c::after{content:counters(n,'.') ' '}\
         .c::after{counter-set:n 2}",
        "<div class=c></div>",
    );
    assert_eq!(t.join("|"), "1 1.2");
}

#[test]
fn a_subtree_counter_starts_at_zero_and_continues_among_siblings() {
    let t = texts(
        "div{display:block}span{display:block}.c{contain:style;counter-increment:c 123}\
         span{counter-increment:c 1}span::before{content:counter(c) ' '}",
        "<div class=c><span>a</span><span>b</span></div>",
    );
    assert_eq!(t, ["1 a", "2 b"]);
}

#[test]
fn the_counter_of_a_scoping_element_is_unaffected_and_descendants_see_outer_counters() {
    // Counter-scoping-004: the fresh counter lives in the frame of the spans' parent `<p>`, so
    // it goes out of scope before the following `div`.
    let t = texts(
        "body{display:block;counter-reset:c 13;contain:style}\
         p{display:block;margin:0}span{display:block;counter-increment:c 5}\
         span::before{content:counter(c) ' '}\
         div{display:block}div::before{content:counter(c) ' '}",
        "<p><span>a</span></p><div>b</div>",
    );
    assert_eq!(t, ["5 a", "13 b"]);
    // The element itself is outside its subtree: its own increment changes the outer counter.
    let t = texts(
        "body{display:block;counter-reset:foo}div{display:block}\
         div{counter-increment:foo;contain:style;margin:0}\
         div span{display:block;counter-increment:foo}\
         div::before{content:counters(foo,'.') ' '}span::before{content:counters(foo,'.') ' '}",
        "<div class=c><span>x</span></div>",
    );
    assert_eq!(t.join("|"), "1|1.1 x");
}

#[test]
fn list_item_ordinals_restart_inside_style_containment() {
    let css = "ol{list-style:none;margin:0;padding:0}li{margin:0}\
               li::before{content:counter(list-item) ' '}";
    let t = texts(
        &format!("{css}div{{display:block;contain:style}}"),
        "<ol><li>A</li><li>B</li><div><li>X</li><li>Y</li></div><li>C</li><li>D</li></ol>",
    );
    assert_eq!(t, ["1 A", "2 B", "1 X", "2 Y", "3 C", "4 D"]);
    let t = texts(
        &format!("{css}div{{display:block;contain:style}}"),
        "<ol reversed><li>A</li><li>B</li><div><li>X</li><li>Y</li></div><li>C</li><li>D</li></ol>",
    );
    assert_eq!(t, ["4 A", "3 B", "1 X", "2 Y", "2 C", "1 D"]);
    // Containment on a list item itself is outside its own subtree: its ordinal comes from the
    // outer list.
    let t = texts(
        css,
        "<ol><li>A</li><li>B</li><li style='contain:style'>X</li><li style='contain:style'>Y</li><li>C</li></ol>",
    );
    assert_eq!(t, ["1 A", "2 B", "3 X", "4 Y", "5 C"]);
}

#[test]
fn style_containment_scopes_counters_in_a_flex_item() {
    // A flex item's own `counter-increment` is outside its style scope, so it changes its
    // parent's counter; its subtree creates a fresh one.
    let t = texts(
        "body{display:block;counter-reset:c 3}\
         .f{display:flex;contain:style;counter-increment:c 5}\
         .f span{display:block;counter-increment:c 2}\
         .f span::before{content:counters(c,'.') ' '}\
         .after{display:block}.after::before{content:counters(c,'.') ' '}",
        "<div class=f><span>x</span></div><div class=after>y</div>",
    );
    assert_eq!(t.join("|"), "8.2 x|8 y");
}

#[test]
fn style_containment_has_no_effect_without_a_principal_box() {
    let t = texts(
        "div{display:block}.r{counter-reset:c 9}div span{counter-increment:c 5}\
         span{display:block}span::before{content:counter(c) ' '}",
        "<div class=r></div><div style='contain:style;display:contents'><span>a</span></div>",
    );
    assert_eq!(t, ["14 a"]);
}

#[test]
fn quotes_open_and_close_are_scoped_to_the_subtree() {
    let open = "div{display:block;quotes:'A' 'Z' '1' '9'}\
                div::before,span::before{content:open-quote}\
                div::after{content:close-quote}span{contain:style}";
    let t = texts(open, "<div><span></span></div>");
    assert_eq!(t.join(""), "A1Z");
    let close = "div{display:block;quotes:'A' 'Z' '1' '9'}div::before{content:open-quote}\
                 div::after,span::after{content:close-quote}span{contain:style}";
    let t = texts(close, "<div><span></span></div>");
    assert_eq!(t.join(""), "AZZ");
    let no_open = "div{display:block;quotes:'A' 'Z' '1' '9'}div::before{content:open-quote}\
                   span::before{content:no-open-quote}div::after{content:close-quote}\
                   span{contain:style}";
    let t = texts(no_open, "<div><span></span></div>");
    assert_eq!(t.join(""), "AZ");
    let no_close = "div{display:block;quotes:'A' 'Z' '1' '9'}div::before{content:open-quote}\
                    span::after{content:no-close-quote}div::after{content:close-quote}\
                    span{contain:style}";
    let t = texts(no_close, "<div><span></span></div>");
    assert_eq!(t.join(""), "AZ");
}

// ---------- paint containment ----------

#[test]
fn paint_containment_clips_to_the_padding_box() {
    let f = render(&page(
        ".c{contain:paint;width:50px;height:50px;padding:10px;background:red}\
         .i{width:200px;height:200px;background:blue}",
        "<div class=c><div class=i></div></div>",
    ));
    assert_eq!(px(&f, 5, 5), RED, "padding area keeps the background");
    assert_eq!(px(&f, 35, 35), BLUE, "content shows");
    assert_eq!(px(&f, 75, 10), WHITE, "clipped at the padding box right");
    assert_eq!(px(&f, 10, 75), WHITE, "clipped at the padding box bottom");
    // Without containment the child paints past the box.
    let f = render(&page(
        ".c{width:50px;height:50px;padding:10px;background:red}\
         .i{width:200px;height:200px;background:blue}",
        "<div class=c><div class=i></div></div>",
    ));
    assert_eq!(px(&f, 75, 10), BLUE);
    assert_eq!(px(&f, 10, 75), BLUE);
}

#[test]
fn paint_containment_clips_with_rounded_corners() {
    let f = render(&page(
        ".c{contain:paint;width:50px;height:50px;border-radius:25px;background:red}\
         .i{width:50px;height:50px;background:blue}",
        "<div class=c><div class=i></div></div>",
    ));
    assert_eq!(px(&f, 25, 25), BLUE, "inside the rounded clip");
    assert_eq!(px(&f, 1, 1), WHITE, "the corner is clipped");
    assert_eq!(px(&f, 49, 49), WHITE, "the other corner is clipped");
}

#[test]
fn paint_containment_respects_overflow_clip_margin() {
    let f = render(&page(
        ".c{contain:paint;margin-left:20px;width:50px;height:50px;\
            overflow-clip-margin:10px;background:red}\
         .i{position:absolute;left:-15px;top:0;width:100px;height:20px;background:blue}",
        "<div class=c><div class=i></div></div>",
    ));
    // The padding box is x 20..70; grown by 10px the clip edge is x 10..80.
    assert_eq!(
        px(&f, 15, 10),
        BLUE,
        "outside the padding box but inside the grown clip"
    );
    assert_eq!(px(&f, 9, 10), WHITE, "outside the grown clip");
    assert_eq!(px(&f, 79, 10), BLUE, "inside the grown clip");
    assert_eq!(px(&f, 80, 10), WHITE);
}

#[test]
fn paint_containment_is_a_stacking_context() {
    let f = render(&page(
        ".c{contain:paint;width:50px;height:50px;background:blue}\
         .a{position:absolute;left:0;top:0;width:50px;height:50px;background:red;z-index:-1}",
        "<div class=c><div class=a></div></div>",
    ));
    assert_eq!(
        px(&f, 25, 25),
        RED,
        "negative child paints over its context background"
    );
    // Without containment the negative child paints behind the container's background.
    let f = render(&page(
        ".c{width:50px;height:50px;background:blue}\
         .a{position:absolute;left:0;top:0;width:50px;height:50px;background:red;z-index:-1}",
        "<div class=c><div class=a></div></div>",
    ));
    assert_eq!(px(&f, 25, 25), BLUE);
}

#[test]
fn paint_and_layout_containment_are_containing_blocks_for_positioned_children() {
    for value in ["paint", "layout"] {
        let f = render(&page(
            &format!(
                ".c{{contain:{value};margin-left:100px;margin-top:100px;width:50px;height:50px;background:#fff}}\
                 .f{{position:fixed;left:0;top:0;width:20px;height:20px;background:red}}\
                 .a{{position:absolute;left:0;top:0;width:20px;height:20px;background:lime}}"
            ),
            "<div class=c><div class=f></div></div>\
             <div class=c style='margin-top:0'><div class=a></div></div>",
        ));
        assert_eq!(
            px(&f, 105, 105),
            RED,
            "fixed relative to {value} containment"
        );
        assert_eq!(px(&f, 5, 5), WHITE, "not at the viewport corner");
        assert_eq!(
            px(&f, 105, 105 + 50),
            LIME,
            "absolute relative to {value} containment"
        );
    }
}

#[test]
fn paint_containment_is_a_formatting_context() {
    let f = render(&page(
        ".c{contain:paint;background:#fff}\
         .fl{float:left;width:50px;height:40px;background:red}\
         .n{height:10px;background:lime}",
        "<div class=c><div class=fl></div></div><div class=n></div>",
    ));
    assert_eq!(px(&f, 25, 20), RED);
    assert_eq!(
        px(&f, 60, 45),
        LIME,
        "the next block starts below the contained float"
    );
    assert_eq!(px(&f, 60, 5), WHITE);
    // Without containment the float escapes and the next block starts at the top (and the
    // float paints over it).
    let f = render(&page(
        ".c{background:#fff}.fl{float:left;width:50px;height:40px;background:red}\
         .n{height:10px;background:lime}",
        "<div class=c><div class=fl></div></div><div class=n></div>",
    ));
    assert_eq!(px(&f, 60, 5), LIME);
    assert_eq!(px(&f, 60, 45), WHITE);
}

// ---------- size containment ----------

#[test]
fn contain_size_contains_both_axes_and_inline_size_only_the_inline_axis() {
    let page = |value: &str| {
        render(&page(
            &format!(
                ".c{{contain:{value};width:100px;background:red}}\
                 .i{{height:80px;background:blue}} .n{{height:10px;background:lime}}"
            ),
            "<div class=c><div class=i></div></div><div class=n></div>",
        ))
    };
    let inline = page("inline-size");
    assert_eq!(px(&inline, 50, 40), BLUE);
    assert_eq!(
        px(&inline, 20, 85),
        LIME,
        "the auto height includes the contents"
    );
    let size = page("size");
    assert_eq!(px(&size, 20, 5), LIME, "the auto height is 0");
    assert_eq!(
        px(&size, 50, 40),
        BLUE,
        "the contents still paint, overflowing"
    );
}

#[test]
fn contain_size_reuses_contain_intrinsic_size() {
    let f = render(&page(
        ".c{display:inline-block;contain:inline-size;contain-intrinsic-width:40px;\
            background:lime;vertical-align:top}\
         .i{display:inline-block;width:100px;height:20px;background:red}\
         .n{display:inline-block;width:10px;height:20px;background:#0f0;vertical-align:top}",
        "<span class=c><span class=i></span></span><span class=n></span>",
    ));
    // The contained inline-block is 40px wide: the next inline-block starts at x = 40 (painted
    // after it, over the overflowing red content).
    assert_eq!(px(&f, 45, 10), LIME);
    assert_eq!(px(&f, 60, 10), RED, "the inline content overflows");
}

#[test]
fn contain_content_and_strict_include_layout_paint_and_style() {
    // `content` = layout paint style: clips, is a formatting context, and scopes counters,
    // but keeps the auto height of its contents.
    let f = render(&page(
        ".c{contain:content;width:50px;background:blue}\
         .fl{float:left;width:80px;height:40px;background:red}\
         .n{height:10px;background:lime}",
        "<div class=c><div class=fl></div></div><div class=n></div>",
    ));
    assert_eq!(px(&f, 25, 20), RED);
    assert_eq!(px(&f, 60, 20), WHITE, "clipped by paint");
    assert_eq!(px(&f, 25, 45), LIME, "auto height contains the float");
    // `strict` also has size containment: the auto height is 0.
    let f = render(&page(
        ".c{contain:strict;width:50px;background:blue}\
         .fl{float:left;width:80px;height:40px;background:red}\
         .n{height:10px;background:lime}",
        "<div class=c><div class=fl></div></div><div class=n></div>",
    ));
    assert_eq!(px(&f, 25, 5), LIME, "the auto height is 0");
    assert_eq!(px(&f, 60, 20), WHITE, "clipped by paint");
    // `content` includes style containment.
    let t = texts(
        "div{display:block}.c{contain:content;counter-increment:n}\
         .c span{counter-increment:n}.c span::before{content:counters(n,'.') ' '}",
        "<div class=c><span>a</span></div>",
    );
    assert_eq!(t, ["1.1 a"]);
}
