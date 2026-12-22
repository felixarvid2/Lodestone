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

#[test]
fn setting_white_space_trim_relayouts_inline_and_inline_block_boxes() {
    // The WPT dynamic tests: a style change on an already laid-out inline box and inline-block
    // must rebuild the line and collapse the now discarded space.
    let html = page(
        "#b, #c{display:inline-block}",
        "<div>a <span id=b>b</span></div>\
         <div><span id=c>c</span> d</div>",
    );
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 140,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(&html, Url::parse("https://example.test/").unwrap());
    let before = view.render();
    for (id, trim) in [("b", "discard-before"), ("c", "discard-after")] {
        let el = view.mutate(|d| d.element_by_id(id)).flatten().unwrap();
        assert!(
            view.mutate(|d| d.set_attribute(el, "style", &format!("white-space-trim:{trim}")))
                == Some(true)
        );
    }
    let after = view.render();
    let reference = render(&page(
        "#b, #c{display:inline-block}",
        "<div>a <span id=b style='white-space-trim:discard-before'>b</span></div>\
         <div><span id=c style='white-space-trim:discard-after'>c</span> d</div>",
    ));
    assert_ne!(before.rgba, after.rgba);
    assert_eq!(after.rgba, reference.rgba);
}

#[test]
fn discard_inner_trims_an_inline_block_and_keeps_outside_spaces() {
    let style = ".ib{display:inline-block}.di{white-space-trim:discard-inner}\
                 div{white-space:pre}";
    same(
        style,
        "<div>[<span class='ib di'>\n  some text\n</span>]</div>",
        "<div>[<span class=ib>  some text</span>]</div>",
    );
    // A space between the inline-block and the outside is not inner white space.
    same(
        ".ib{display:inline-block}.di{white-space-trim:discard-inner}div{white-space:pre}",
        "<div>[<span class='ib di'>\n  x\n</span> ]</div>",
        "<div>[<span class=ib>  x</span> ]</div>",
    );
}

#[test]
fn discard_inner_combines_with_outer_discards_and_nested_inline_boxes() {
    let style = ".di{white-space-trim:discard-inner}\
                 .bi{white-space-trim:discard-before discard-inner}\
                 .ai{white-space-trim:discard-after discard-inner}";
    // `discard-before` + `discard-inner`: the inner edges and the space before are trimmed,
    // the space after survives -> "ab c".
    same(
        style,
        "<div>a <span class=bi> b </span> c</div>",
        "<div>ab c</div>",
    );
    // `discard-after` + `discard-inner`: the inner edges and the space after are trimmed,
    // the space before survives -> "d ef".
    same(
        style,
        "<div>d <span class=ai> e </span> f</div>",
        "<div>d ef</div>",
    );
    // A whitespace-only box keeps the space before it -> "g h".
    same(
        style,
        "<div>g <span class=di> </span>h</div>",
        "<div>g h</div>",
    );
    same(
        style,
        "<div>i<span class=di> </span> j</div>",
        "<div>i j</div>",
    );
    // After a whitespace-only nested box, the outer `discard-inner` still trims -> "[k]".
    same(
        style,
        "<div>[<span class=di><span class=di> </span> k </span>]</div>",
        "<div>[k]</div>",
    );
}

#[test]
fn block_discard_inner_trims_to_the_last_and_first_segment_breaks() {
    let style = ".pre{white-space:pre;white-space-trim:discard-inner}\
                 .pl{white-space:pre-line;white-space-trim:discard-inner}";
    same(
        style,
        "<div class=pre>\n\n  some\npreformatted\n\n  text\n\n</div>",
        "<div class=pre>  some\npreformatted\n\n  text</div>",
    );
    same(
        style,
        "<div class=pl>\n\n  some\n  text\n\n</div>",
        "<div class=pl>some\ntext</div>",
    );
    // Empty generated content before and after the leading break changes nothing.
    let empty = ".eg::before,.eg::after{content:''}";
    same(
        &format!("{style}{empty}"),
        "<div class='pre eg'>\n  some text\n</div>",
        "<div class=pre>  some text</div>",
    );
}
