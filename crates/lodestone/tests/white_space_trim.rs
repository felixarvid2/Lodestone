//! End to end, on painted pixels: `white-space-trim` parsing, cascade and layout
//! (CSS Text 4 §4.2): `discard-before`, `discard-after`, `discard-inner`, preserved
//! white space, block containers, generated content, block-in-inline and the
//! `white-space` shorthand that resets it.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 140,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn page(style: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         div{{font:20px/20px monospace}}{style}</style>{body}"
    )
}

fn same(style: &str, a: &str, b: &str) {
    let ra = render(&page(style, a));
    let rb = render(&page(style, b));
    assert_eq!(ra.rgba, rb.rgba, "{a} vs {b}");
}

fn differs(style: &str, a: &str, b: &str) {
    let ra = render(&page(style, a));
    let rb = render(&page(style, b));
    assert_ne!(ra.rgba, rb.rgba, "{a} vs {b}");
}

#[test]
fn discard_before_and_after_remove_collapsible_spaces_at_the_element_edges() {
    let before = "<span style='white-space-trim:discard-before'>b</span>";
    same("", &format!("<div>a {before}</div>"), "<div>ab</div>");
    differs("", "<div>a <span>b</span></div>", "<div>ab</div>");
    // Multiple spaces and tabs are one collapsible run.
    same("", &format!("<div>a \t  {before}</div>"), "<div>ab</div>");
    // The space after the start tag is kept: only the one before is discarded.
    let before = "<span style='white-space-trim:discard-before'> b</span>";
    same("", &format!("<div>a {before}</div>"), "<div>a b</div>");
    let after = "<span style='white-space-trim:discard-after'>a</span>";
    same("", &format!("<div>{after}   b</div>"), "<div>ab</div>");
    differs("", "<div><span>a</span> b</div>", "<div>ab</div>");
    // Preserved spaces are not collapsible: `discard-before` and `discard-after` leave them.
    let style = "div{white-space:pre}";
    let before = "<span style='white-space-trim:discard-before'>b</span>";
    same(style, &format!("<div>a {before}</div>"), "<div>a b</div>");
    let after = "<span style='white-space-trim:discard-after'>a</span>";
    same(style, &format!("<div>{after} b</div>"), "<div>a b</div>");
    // A collapsible space before a box whose own `white-space` is `pre` is discarded.
    let pre = "<span style='white-space:pre;white-space-trim:discard-before'>b</span>";
    same("", &format!("<div>a {pre}c</div>"), "<div>abc</div>");
}

#[test]
fn discard_inner_trims_a_block_container_at_segment_breaks() {
    let style = "div{white-space:pre}";
    let trim = "<div style='white-space:pre;white-space-trim:discard-inner'>\n  some\ntext\n</div>";
    same(style, trim, "<div>  some\ntext</div>");
    // Without a segment break at the edges nothing is discarded.
    let trim = "<div style='white-space:pre;white-space-trim:discard-inner'>  some text  </div>";
    same(style, trim, "<div>  some text  </div>");
    // Trailing spaces before the first segment break stay.
    let trim =
        "<div style='white-space:pre;white-space-trim:discard-inner'>  text  \t\n  \t\n</div>";
    same(style, trim, "<div>  text  \t</div>");
    // An inline element discards all white space at its inner edges, segment breaks included.
    let trim = "<span style='white-space-trim:discard-inner'>\n\n  b\n  c\n\n</span>";
    same(
        style,
        &format!("<div>a[{trim}]d</div>"),
        "<div>a[b\n  c]d</div>",
    );
    // In collapsing text, a whitespace-only element keeps the space outside it.
    let trim = "<span style='white-space-trim:discard-inner'> </span>";
    same("", &format!("<div>g {trim}h</div>"), "<div>g h</div>");
}

#[test]
fn trim_crosses_empty_boxes_and_generated_content_and_block_in_inline() {
    // Across an intervening empty inline box.
    let trim = "<span style='white-space-trim:discard-before'>y</span>";
    same(
        "",
        &format!("<div>x <i></i>{trim}z</div>"),
        "<div>xyz</div>",
    );
    // Across the closing of an enclosing box: `discard-after` on an inner box.
    let inner = "<b style='white-space-trim:discard-after'>q</b>";
    same(
        "",
        &format!("<div>p<span>{inner}</span> r</div>"),
        "<div>p<span><b>q</b></span>r</div>",
    );
    // Generated content with `discard-before`.
    let generated = ".db::before{content:'X';white-space-trim:discard-before}";
    same(
        generated,
        "<div>a <span class=db>b</span></div>",
        "<div>aXb</div>",
    );
    // A block hoisted out of an inline box: only the space before the inline is discarded.
    let bi = ".db{white-space-trim:discard-before}";
    same(
        bi,
        "<div>a <span class=db>b<div>B</div>c</span></div>",
        "<div>ab<div>B</div>c</div>",
    );
}

#[test]
fn white_space_shorthand_resets_trim_and_discard_inner_affects_width() {
    // `white-space` is a shorthand for `white-space-trim`: a later longhand wins, an
    // earlier one is reset.
    let kept = "<div style='white-space-trim:discard-inner;white-space:pre'>\n  x\n</div>";
    let trimmed = "<div style='white-space:pre;white-space-trim:discard-inner'>\n  x\n</div>";
    same("", kept, "<div style='white-space:pre'>\n  x\n</div>");
    same("", trimmed, "<div style='white-space:pre'>  x</div>");
    differs("", kept, trimmed);
    // Discarding the space removes the wrap opportunity: shrink-to-fit width is narrower.
    let narrow = "<div style='float:left;background:#000'>X <span style='white-space-trim:discard-before'>YYYY</span></div>";
    let plain = "<div style='float:left;background:#000'>X <span>YYYY</span></div>";
    let trimmed = "<div style='float:left;background:#000'>X<span style='white-space-trim:discard-before'>YYYY</span></div>";
    let a = render(&page("", narrow));
    let b = render(&page("", trimmed));
    let c = render(&page("", plain));
    assert_eq!(a.rgba, b.rgba);
    assert_ne!(a.rgba, c.rgba);
}

#[test]
fn trim_applies_to_inline_blocks_and_right_to_left_text() {
    let style = ".ib{display:inline-block}.iflex{display:inline-flex}\
                 .db{white-space-trim:discard-before}\
                 .da{white-space-trim:discard-after}\
                 .dba{white-space-trim:discard-before discard-after}";
    same(
        style,
        "<div>a <span class='ib db'>b</span>c</div>",
        "<div>a<span class=ib>b</span>c</div>",
    );
    same(
        style,
        "<div>a<span class='ib da'>b</span> c</div>",
        "<div>a<span class=ib>b</span>c</div>",
    );
    same(
        style,
        "<div>x <span class='ib dba'>y</span> z</div>",
        "<div>x<span class=ib>y</span>z</div>",
    );
    // `inline-flex` is not a block container and the space is kept.
    same(
        style,
        "<div>a <span class='iflex db'>b</span>c</div>",
        "<div>a <span class=iflex>b</span>c</div>",
    );
    // Right-to-left text trims the same collapsible spaces.
    let rtl = "<div dir=rtl>\u{5D0} <span class=db>\u{5D1}</span>\u{5D2}</div>";
    let rtl_ref = "<div dir=rtl>\u{5D0}<span>\u{5D1}</span>\u{5D2}</div>";
    same(style, rtl, rtl_ref);
    let rtl = "<div dir=rtl>\u{5D0}<span class=da>\u{5D1}</span> \u{5D2}</div>";
    same(style, rtl, rtl_ref);
}
