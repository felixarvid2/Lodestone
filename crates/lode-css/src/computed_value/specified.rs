//! Exercise the parser, cascade and serializer together for non-initial values.
use super::{ComputedStyle, computed_property_value};
use lode_dom::{Attribute, Document};

fn style(css: &str) -> ComputedStyle {
    let mut doc = Document::new();
    let html = doc.create_element("html", Vec::new());
    doc.append_child(doc.root(), html).unwrap();
    let el = doc.create_element("div", vec![Attribute::new("style", css)]);
    doc.append_child(html, el).unwrap();
    crate::compute_styles(&doc, &[]).get(el).unwrap().clone()
}
fn check(css: &str, expected: &[(&str, &str)]) {
    let s = style(css);
    let errors = expected
        .iter()
        .filter_map(|(name, want)| {
            let got =
                computed_property_value(&s, name, None).unwrap_or_else(|| panic!("missing {name}"));
            (got != *want).then(|| format!("{name}: expected {want:?}, got {got:?}"))
        })
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "{css}\n{}", errors.join("\n"));
}

#[test]
fn backgrounds_keep_layer_order_and_url_quoting() {
    check(
        r#"background-color: red;
    background-image: url('pic.png'),linear-gradient(to right,red,blue 75%),none;
    background-size:20px auto,contain; background-position:10% 12px, right 20px bottom 5px;
    background-repeat:repeat-x,space round; background-origin:content-box;
    background-clip:padding-box,border-box; background-attachment:fixed,scroll,local;
    background-blend-mode:multiply,screen,difference;"#,
        &[
            (
                "background-image",
                r#"url("pic.png"), linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255) 75%), none"#,
            ),
            ("background-size", "20px auto, contain, 20px auto"),
            (
                "background-position",
                "10% 12px, calc(100% - 20px) calc(100% - 5px), 10% 12px",
            ),
            ("background-position-x", "10%, calc(100% - 20px), 10%"),
            ("background-position-y", "12px, calc(100% - 5px), 12px"),
            ("background-repeat", "repeat-x, space round, repeat-x"),
            ("background-origin", "content-box, content-box, content-box"),
            ("background-clip", "padding-box, border-box, padding-box"),
            ("background-attachment", "fixed, scroll, local"),
            ("background-blend-mode", "multiply, screen, difference"),
        ],
    );
    check(
        "background-image: linear-gradient(red,red), linear-gradient(blue,blue);
        background-blend-mode: hue, luminosity, multiply",
        &[("background-blend-mode", "hue, luminosity")],
    );
    check(
        "background-blend-mode: difference; background: red",
        &[("background-blend-mode", "normal")],
    );
    check(
        "background: linear-gradient(red,blue) 20% 30% / cover no-repeat red",
        &[(
            "background",
            "rgb(255, 0, 0) linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255)) no-repeat scroll 20% 30% / cover padding-box border-box",
        )],
    );
}
#[test]
fn url_image_sources_serialize_as_urls() {
    check(
        r#"border-image-source: url('pic.png');
        mask-image: url("m.png"), none, linear-gradient(#000,#fff);
        mask-size: contain"#,
        &[
            ("border-image-source", r#"url("pic.png")"#),
            (
                "mask-image",
                r#"url("m.png"), none, linear-gradient(rgb(0, 0, 0), rgb(255, 255, 255))"#,
            ),
            ("mask-size", "contain, contain, contain"),
        ],
    );
}
#[test]
fn shadows_and_filter_lists_keep_current_color() {
    check("color:blue;box-shadow:inset 1px 2px 3px -4px, red 5px 6px;text-shadow:1px -2px;
        filter:blur(3px) contrast(75%) brightness(1.5) hue-rotate(.5turn) grayscale(10%) invert(.25) opacity(.5) saturate(2) sepia(1) drop-shadow(4px 5px);
        backdrop-filter:blur(3px) contrast(75%) brightness(1.5) hue-rotate(.5turn) grayscale(10%) invert(.25) opacity(.5) saturate(2) sepia(1) drop-shadow(4px 5px);",&[
        ("box-shadow","rgb(0, 0, 255) 1px 2px 3px -4px inset, rgb(255, 0, 0) 5px 6px 0px 0px"),
        ("text-shadow","rgb(0, 0, 255) 1px -2px 0px"),
        ("filter","blur(3px) contrast(0.75) brightness(1.5) hue-rotate(180deg) grayscale(0.1) invert(0.25) opacity(0.5) saturate(2) sepia(1) drop-shadow(rgb(0, 0, 255) 4px 5px 0px)"),
        ("backdrop-filter","blur(3px) contrast(0.75) brightness(1.5) hue-rotate(180deg) grayscale(0.1) invert(0.25) opacity(0.5) saturate(2) sepia(1) drop-shadow(rgb(0, 0, 255) 4px 5px 0px)"),
    ]);
}
#[test]
fn object_view_box_shapes_serialize() {
    check("object-view-box: none", &[("object-view-box", "none")]);
    check(
        "object-view-box: inset(10%)",
        &[("object-view-box", "inset(10%)")],
    );
    check(
        "object-view-box: inset(10px 20px 30px 40px)",
        &[("object-view-box", "inset(10px 20px 30px 40px)")],
    );
    check(
        "object-view-box: inset(5px round 3px)",
        &[("object-view-box", "inset(5px)")],
    );
    check(
        "object-view-box: rect(1px 10% 100px 50%)",
        &[("object-view-box", "rect(1px 10% 100px 50%)")],
    );
    // `auto` computes to 0% (top, left) or 100% (right, bottom).
    check(
        "object-view-box: rect(auto 5px auto 10%)",
        &[("object-view-box", "rect(0% 5px 100% 10%)")],
    );
    check(
        "object-view-box: xywh(1px 10% 100px 50%)",
        &[("object-view-box", "xywh(1px 10% 100px 50%)")],
    );
    // Pure length calc() serializes as px; mixed calc() stays a calc, and equal sides
    // collapse like a margin.
    check(
        "object-view-box: inset(calc(1px + 2px) calc(50% - 10px))",
        &[("object-view-box", "inset(3px calc(50% - 10px))")],
    );
}

#[test]
fn clipping_and_mask_geometry() {
    check("clip-path:inset(5px 12% round 3px / 4px) content-box;object-position:25% 80%;
        mask-image:radial-gradient(circle at 30% 40%,red,blue), conic-gradient(from 20deg, black, white);
        mask-mode:luminance; mask-repeat: no-repeat; mask-size: cover; mask-position:10% 20%;
        mask-composite:exclude; mask-origin:padding-box; mask-clip:no-clip",&[
        ("object-position","25% 80%"),
        ("clip-path","inset(5px 12% round 3px / 4px) content-box"),
        ("mask-image","radial-gradient(circle at 30% 40%, rgb(255, 0, 0), rgb(0, 0, 255)), conic-gradient(from 20deg, rgb(0, 0, 0), rgb(255, 255, 255))"),
        ("mask-mode","luminance, luminance"),("mask-repeat","no-repeat, no-repeat"),
        ("mask-size","cover, cover"),("mask-position","10% 20%, 10% 20%"),
        ("mask-origin","padding-box, padding-box"),("mask-clip","no-clip, no-clip"),
        ("mask-composite","exclude, exclude"),
    ]);
    check(
        "clip-path:circle(40% at 10% 20%)",
        &[("clip-path", "circle(40% at 10% 20%)")],
    );
    check(
        "clip-path:ellipse(closest-side 10% at 20% 40%)",
        &[("clip-path", "ellipse(closest-side 10% at 20% 40%)")],
    );
    check(
        "clip-path:polygon(evenodd, 0 0, 50% 20%, 0 40%)",
        &[("clip-path", "polygon(evenodd, 0px 0px, 50% 20%, 0px 40%)")],
    );
    check(
        "shape-outside:inset(5px 12% round 3px / 4px) content-box;shape-margin:2em",
        &[
            (
                "shape-outside",
                "inset(5px 12% round 3px / 4px) content-box",
            ),
            ("shape-margin", "32px"),
        ],
    );
    check(
        "shape-outside:circle(40% at 10% 20%)",
        &[("shape-outside", "circle(40% at 10% 20%)")],
    );
    check(
        "shape-outside:ellipse(closest-side 10% at 20% 40%) border-box",
        &[(
            "shape-outside",
            "ellipse(closest-side 10% at 20% 40%) border-box",
        )],
    );
    check(
        "shape-outside:polygon(nonzero, 0 0, 50% 20%, 0 40%) border-box",
        &[(
            "shape-outside",
            "polygon(0px 0px, 50% 20%, 0px 40%) border-box",
        )],
    );
    check(
        "shape-outside:polygon(evenodd, 0 0, 50% 20%, 0 40%)",
        &[(
            "shape-outside",
            "polygon(evenodd, 0px 0px, 50% 20%, 0px 40%)",
        )],
    );
    check(
        "shape-outside:margin-box",
        &[("shape-outside", "margin-box")],
    );
    check(
        "shape-outside:none;shape-margin:10%",
        &[("shape-outside", "none"), ("shape-margin", "10%")],
    );
    check(
        "shape-outside:url(\"shape.png\")",
        &[("shape-outside", "url(\"shape.png\")")],
    );
    check(
        "shape-outside:linear-gradient(to right, red 50%, transparent 50%)",
        &[(
            "shape-outside",
            "linear-gradient(90deg, rgb(255, 0, 0) 50%, rgba(0, 0, 0, 0) 50%)",
        )],
    );
    check(
        "shape-image-threshold:0.25",
        &[("shape-image-threshold", "0.25")],
    );
    check(
        "shape-image-threshold:1.5",
        &[("shape-image-threshold", "1")],
    );
}
#[test]
fn edges_and_borders_use_css_quad_reduction() {
    check(
        "margin:1px 2px 1px 2px;padding:2px 4px 6px;inset:auto 2px 3px 4px;
        border:3px solid red; border-radius:4px 5px / 2px; outline:1px dashed blue",
        &[
            ("margin", "1px 2px"),
            ("padding", "2px 4px 6px"),
            ("inset", "auto 2px 3px 4px"),
            ("border-width", "3px"),
            ("border-style", "solid"),
            ("border-color", "rgb(255, 0, 0)"),
            ("border", "3px solid rgb(255, 0, 0)"),
            ("border-left", "3px solid rgb(255, 0, 0)"),
            ("border-radius", "4px 5px / 2px"),
            ("outline", "rgb(0, 0, 255) dashed 1px"),
        ],
    );
    check(
        "border:1px solid red;border-left-color:blue",
        &[("border", "")],
    );
    check(
        "border-image:linear-gradient(red,blue) 25% 10 fill / 2 auto / 1px 3 repeat round",
        &[
            (
                "border-image-source",
                "linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))",
            ),
            ("border-image-slice", "25% 10 fill"),
            ("border-image-width", "2 auto"),
            ("border-image-outset", "1px 3"),
            ("border-image-repeat", "repeat round"),
            (
                "border-image",
                "linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255)) 25% 10 fill / 2 auto / 1px 3 repeat round",
            ),
            ("border", ""),
        ],
    );
}
#[test]
fn grid_tracks_names_areas_and_auto_placement() {
    check(
        r#"grid-template-columns:[a] 30% [b b2] minmax(10px, 1fr) [e];
        grid-template-rows:20px auto;grid-template-areas:'menu main' 'menu .';
        grid-column:2 / span 3;grid-row:menu / -1;"#,
        &[
            (
                "grid-template-columns",
                "[a] 30% [b b2] minmax(10px, 1fr) [e]",
            ),
            ("grid-template-rows", "20px auto"),
            ("grid-template-areas", r#""menu main" "menu .""#),
            (
                "grid",
                r#""menu main" 20px "menu ." auto / [a] 30% [b b2] minmax(10px, 1fr) [e]"#,
            ),
            ("grid-column-start", "2"),
            ("grid-column-end", "span 3"),
            ("grid-column", "2 / span 3"),
            ("grid-row-start", "menu"),
            ("grid-row-end", "-1"),
            ("grid-row", "menu / -1"),
            ("grid-area", "menu / 2 / -1 / span 3"),
        ],
    );
    check(
        "grid-template-columns:[start] repeat(auto-fit,[a] 10px [b]) [end];grid-template-rows:subgrid [r] repeat(auto-fill,[s]) [t]",
        &[
            (
                "grid-template-columns",
                "[start] repeat(auto-fit, [a] 10px [b]) [end]",
            ),
            (
                "grid-template-rows",
                "subgrid [r] repeat(auto-fill, [s]) [t]",
            ),
        ],
    );
    check(
        "grid-auto-columns:30px 2fr;grid-auto-rows:min-content auto;grid-auto-flow:column dense;grid-lanes-direction:row track-reverse;fit-tolerance:15%;",
        &[
            ("grid-auto-columns", "30px 2fr"),
            ("grid-auto-rows", "min-content auto"),
            ("grid-auto-flow", "column dense"),
            ("grid-lanes-direction", "row track-reverse"),
            ("fit-tolerance", "15%"),
            ("grid", ""),
        ],
    );
}

#[test]
fn underline_position_side_keywords_serialize() {
    check(
        "text-underline-position: left",
        &[("text-underline-position", "left")],
    );
    check(
        "text-underline-position: under; text-underline-position: right",
        &[("text-underline-position", "right")],
    );
}

#[test]
fn fonts_emphasis_and_decorations() {
    check(
        r#"font-style:italic; font-weight:700; font-size:12px;line-height:1.5; font-family:serif;
        text-emphasis: open triangle red; text-emphasis-position:under left;
        text-decoration-thickness:20%; text-underline-offset:-2px; text-underline-position:under;
        text-align-last:center; text-wrap:balance;line-break:strict;"#,
        &[
            ("font", "italic 700 12px / 18px serif"),
            ("text-emphasis-style", "open triangle"),
            ("text-emphasis-color", "rgb(255, 0, 0)"),
            ("text-emphasis-position", "under left"),
            ("text-emphasis", "open triangle rgb(255, 0, 0)"),
            ("text-decoration-thickness", "20%"),
            ("text-underline-offset", "-2px"),
            ("text-underline-position", "under"),
            ("text-align-last", "center"),
            ("text-wrap", "balance"),
            ("text-wrap-style", "balance"),
            ("line-break", "strict"),
        ],
    );
    check(
        r#"font-variant-numeric:ordinal lining-nums slashed-zero tabular-nums diagonal-fractions;
        font-variant-ligatures:no-common-ligatures discretionary-ligatures no-contextual;
        font-variant-caps:all-small-caps; font-synthesis:style; font-kerning:none;
        font-feature-settings:"liga" off, "kern" on, "cv01" 3; font-size-adjust:.5;"#,
        &[
            (
                "font-variant-numeric",
                "lining-nums tabular-nums diagonal-fractions ordinal slashed-zero",
            ),
            (
                "font-variant-ligatures",
                "no-common-ligatures discretionary-ligatures no-contextual",
            ),
            ("font-variant-caps", "all-small-caps"),
            ("font-synthesis", "style"),
            ("font-synthesis-weight", "none"),
            ("font-synthesis-small-caps", "none"),
            ("font-synthesis-style", "auto"),
            ("font-kerning", "none"),
            ("font-size-adjust", "0.5"),
            ("font-feature-settings", r#""liga" 0, "kern", "cv01" 3"#),
            ("font", ""),
        ],
    );
    check(
        r#"font-variant-east-asian: ruby traditional proportional-width;
        font-variant-position: super;"#,
        &[
            (
                "font-variant-east-asian",
                "traditional proportional-width ruby",
            ),
            ("font-variant-position", "super"),
            ("font-variant", "traditional proportional-width ruby super"),
            ("font", ""),
        ],
    );
    check(
        "font-variant: super small-caps full-width jis04",
        &[
            ("font-variant-caps", "small-caps"),
            ("font-variant-east-asian", "jis04 full-width"),
            ("font-variant-position", "super"),
            ("font-variant", "small-caps jis04 full-width super"),
            ("font", ""),
        ],
    );
    // The shorthand resets the sub-properties it does not set; later longhands win.
    check(
        "font-variant-east-asian: jis78 ruby; font-variant-position: sub; \
         font-variant: all-small-caps; font-variant-position: inherit",
        &[
            ("font-variant-caps", "all-small-caps"),
            ("font-variant-east-asian", "normal"),
            ("font-variant-position", "normal"),
            ("font-variant", "all-small-caps"),
        ],
    );
}
#[test]
fn text_stroke_and_fill_serialize() {
    check(
        r#"color: blue; -webkit-text-fill-color: transparent; -webkit-text-stroke: 2px red"#,
        &[
            ("-webkit-text-fill-color", "rgba(0, 0, 0, 0)"),
            ("-webkit-text-stroke-width", "2px"),
            ("-webkit-text-stroke-color", "rgb(255, 0, 0)"),
            ("-webkit-text-stroke", "2px rgb(255, 0, 0)"),
        ],
    );
    check(
        r#"color: #0f0; -webkit-text-stroke: thick; -webkit-text-fill-color: currentcolor"#,
        &[
            ("-webkit-text-fill-color", "rgb(0, 255, 0)"),
            ("-webkit-text-stroke-width", "5px"),
            ("-webkit-text-stroke-color", "rgb(0, 255, 0)"),
            ("-webkit-text-stroke", "5px rgb(0, 255, 0)"),
        ],
    );
    check(
        "-webkit-text-stroke-width: 5000px",
        &[("-webkit-text-stroke-width", "1000px")],
    );
}
#[test]
fn paint_order_serializes_the_shortest_form() {
    let order = |decl: &str| {
        let s = style(decl);
        computed_property_value(&s, "paint-order", None).unwrap()
    };
    assert_eq!(order("paint-order: normal"), "normal");
    assert_eq!(order("paint-order: fill stroke markers"), "normal");
    assert_eq!(order("paint-order: stroke fill markers"), "stroke");
    assert_eq!(order("paint-order: markers fill stroke"), "markers");
    assert_eq!(order("paint-order: fill markers stroke"), "fill markers");
    assert_eq!(order("paint-order: markers stroke fill"), "markers stroke");
    assert_eq!(order("paint-order: stroke markers"), "stroke markers");
}
#[test]
fn font_variant_emoji_values() {
    check(
        "font-variant-emoji:emoji",
        &[
            ("font-variant-emoji", "emoji"),
            ("font-variant", "emoji"),
            ("font", ""),
        ],
    );
    check(
        "font-variant: text",
        &[("font-variant-emoji", "text"), ("font-variant", "text")],
    );
    check(
        "font-variant: all-small-caps unicode",
        &[
            ("font-variant-caps", "all-small-caps"),
            ("font-variant-emoji", "unicode"),
            ("font-variant", "all-small-caps unicode"),
        ],
    );
    check(
        "font-variant-emoji: text; font-variant: normal",
        &[("font-variant-emoji", "normal"), ("font-variant", "normal")],
    );
    check(
        "font-variant: emoji; font: 12px serif",
        &[("font-variant-emoji", "normal"), ("font-variant", "normal")],
    );
}
#[test]
fn system_font_keywords_serialize() {
    for (keyword, size) in [
        ("caption", "13px"),
        ("icon", "12px"),
        ("menu", "13px"),
        ("message-box", "13px"),
        ("small-caption", "10px"),
        ("status-bar", "12px"),
    ] {
        let shorthand = format!("{size} sans-serif");
        check(
            &format!("font: {keyword}"),
            &[
                ("font", &shorthand),
                ("font-family", "sans-serif"),
                ("font-style", "normal"),
                ("font-variant", "normal"),
                ("font-weight", "400"),
                ("font-size", size),
                ("line-height", "normal"),
            ],
        );
    }
    check(
        "font: menu; font-weight: 700",
        &[("font", "700 13px sans-serif"), ("font-weight", "700")],
    );
}

#[test]
fn generated_content_counters_and_escapes() {
    check(
        r#"content:'a"b' attr(title) open-quote counter(step) counters(section, '.', upper-roman) close-quote;
        quotes:'[' ']' '{' '}';counter-reset:step 5 section;counter-increment:step 2 section -3;counter-set:z;"#,
        &[
            (
                "content",
                r#""a\"b" attr(title) open-quote counter(step) counters(section, ".", upper-roman) close-quote"#,
            ),
            ("counter-reset", "step 5 section 0"),
            ("counter-increment", "step 2 section -3"),
            ("counter-set", "z 0"),
            ("quotes", r#""[" "]" "{" "}""#),
        ],
    );
    check(
        "content:none;quotes:none",
        &[("content", "none"), ("quotes", "none")],
    );
    check(
        "content: linear-gradient(to right, red, blue 50%)",
        &[(
            "content",
            "linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255) 50%)",
        )],
    );
    check(
        "content: radial-gradient(circle at 30% 40%, red, blue)",
        &[(
            "content",
            "radial-gradient(circle at 30% 40%, rgb(255, 0, 0), rgb(0, 0, 255))",
        )],
    );
    check(
        "content: conic-gradient(from 20deg, black, white)",
        &[(
            "content",
            "conic-gradient(from 20deg, rgb(0, 0, 0), rgb(255, 255, 255))",
        )],
    );
    check(
        "content: repeating-linear-gradient(red, blue 10px)",
        &[(
            "content",
            "repeating-linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255) 10px)",
        )],
    );
    assert_eq!(super::ident("23a b"), r#"\32 3a\ b"#);
    assert_eq!(super::ident("-2"), r#"-\32 "#);
    assert_eq!(super::string("\n\r\t\"\\Ø"), r#""\a \d \9 \"\\Ø""#);
}

#[test]
fn scrolling_columns_and_sizing() {
    check(
        "scroll-margin:1px -2px 3px 4px;scroll-padding:auto 20% 5px 7px;
        scrollbar-color: red blue;scrollbar-width:thin; column-width:12em; column-count:3;
        column-fill:auto;column-span:all;column-rule:2px solid red;aspect-ratio:auto 16/9;
        color-scheme:light dark;image-orientation:none;image-rendering:pixelated;
        box-decoration-break:clone;overflow-clip-margin:content-box 2px;line-clamp:3",
        &[
            ("scroll-margin-top", "1px"),
            ("scroll-margin-right", "-2px"),
            ("scroll-margin-bottom", "3px"),
            ("scroll-margin-left", "4px"),
            ("scroll-padding-top", "auto"),
            ("scroll-padding-right", "20%"),
            ("scroll-padding-bottom", "5px"),
            ("scroll-padding-left", "7px"),
            ("scroll-padding", "auto 20% 5px 7px"),
            ("scroll-margin", "1px -2px 3px 4px"),
            ("scrollbar-color", "rgb(255, 0, 0) rgb(0, 0, 255)"),
            ("scrollbar-width", "thin"),
            ("column-width", "192px"),
            ("column-count", "3"),
            ("columns", "192px 3"),
            ("column-fill", "auto"),
            ("column-span", "all"),
            ("column-rule-color", "rgb(255, 0, 0)"),
            ("column-rule-width", "2px"),
            ("column-rule-style", "solid"),
            ("column-rule", "2px solid rgb(255, 0, 0)"),
            ("aspect-ratio", "auto 16 / 9"),
            ("color-scheme", "light dark"),
            ("image-orientation", "none"),
            ("image-rendering", "pixelated"),
            ("box-decoration-break", "clone"),
            ("overflow-clip-margin", "content-box 2px"),
            ("line-clamp", "3"),
        ],
    );
    check(
        "scrollbar-gutter:both-edges stable",
        &[("scrollbar-gutter", "stable both-edges")],
    );
    check("scrollbar-gutter:stable", &[("scrollbar-gutter", "stable")]);
    check("scrollbar-gutter:auto", &[("scrollbar-gutter", "auto")]);
    check(
        "overscroll-behavior:contain none",
        &[
            ("overscroll-behavior-x", "contain"),
            ("overscroll-behavior-y", "none"),
            ("overscroll-behavior", "contain none"),
        ],
    );
    check(
        "overscroll-behavior:contain",
        &[
            ("overscroll-behavior-x", "contain"),
            ("overscroll-behavior-y", "contain"),
            ("overscroll-behavior", "contain"),
        ],
    );
    check("line-clamp:auto", &[("line-clamp", "auto")]);
    check("line-clamp: 3; line-clamp: auto", &[("line-clamp", "auto")]);
    check("line-clamp: auto; line-clamp: 2", &[("line-clamp", "2")]);
    check("aspect-ratio:1.5", &[("aspect-ratio", "1.5 / 1")]);
    check(
        "aspect-ratio:1e30 / 1e-30",
        &[("aspect-ratio", "1000000 / 1")],
    );
}
#[test]
fn layout_and_transition_shorthands() {
    check(
        "flex:2 3 20%; flex-flow:column wrap;gap:3px 8px;place-items:start end;place-self:center;
        container:menu / inline-size;appearance:auto; accent-color:blue;caret-color:red;
        white-space:pre-wrap;transition:opacity 1s linear 200ms, color .5s ease-in",
        &[
            ("flex", "2 3 20%"),
            ("flex-flow", "column wrap"),
            ("gap", "3px 8px"),
            ("place-items", "start end"),
            ("place-self", "center"),
            ("justify-self", "center"),
            ("justify-items", "end"),
            ("container-name", "menu"),
            ("container-type", "inline-size"),
            ("container", "menu / inline-size"),
            ("appearance", "auto"),
            ("accent-color", "rgb(0, 0, 255)"),
            ("caret-color", "rgb(255, 0, 0)"),
            ("white-space", "pre-wrap"),
            ("transition", "opacity 1s linear 0.2s, color 0.5s ease-in"),
        ],
    );
    check(
        "transition-property:color,opacity;transition-duration:2s",
        &[("transition", "")],
    );
}
#[test]
fn a_large_area_matrix_cannot_expand_past_the_serialization_bound() {
    use crate::{GridTemplateAreas, NamedArea};
    let s = ComputedStyle {
        grid_template_areas: Some(
            GridTemplateAreas {
                rows: 1000,
                cols: 1000,
                areas: vec![NamedArea {
                    name: "long-area-name".into(),
                    row_start: 0,
                    row_end: 1000,
                    col_start: 0,
                    col_end: 1000,
                }],
            }
            .into(),
        ),
        ..ComputedStyle::default()
    };
    for key in ["grid-template-areas", "grid-template", "grid"] {
        assert_eq!(computed_property_value(&s, key, None).as_deref(), Some(""));
    }
}

#[test]
fn shared_grid_names_are_charged_for_each_repetition() {
    use crate::{TemplateExtra, TrackSize};
    use std::sync::Arc;
    let n: Arc<str> = "n".repeat(8192).into();
    let s = ComputedStyle {
        grid_columns_extra: Some(
            TemplateExtra {
                names: (0..200).map(|i| (i, n.clone(), false)).collect(),
                ..TemplateExtra::default()
            }
            .into(),
        ),
        grid_template_columns: vec![TrackSize::AUTO; 200],
        ..ComputedStyle::default()
    };
    for key in ["grid-template-columns", "grid-template", "grid"] {
        assert_eq!(computed_property_value(&s, key, None).as_deref(), Some(""));
    }
}

#[test]
fn baseline_alignments_serialize() {
    // `first baseline` computes to `baseline` (CSS Box Alignment 3: the shorter form);
    // `last baseline` stays itself and the `place-*` shorthands take it as one value.
    check(
        "place-items:last baseline center",
        &[
            ("place-items", "last baseline center"),
            ("align-items", "last baseline"),
            ("justify-items", "center"),
        ],
    );
    check(
        "place-items:last baseline center;align-items:first baseline;\
         align-self:last baseline",
        &[
            ("place-items", "baseline center"),
            ("align-items", "baseline"),
            ("align-self", "last baseline"),
            ("justify-items", "center"),
        ],
    );
    check("align-items:baseline", &[("align-items", "baseline")]);
    // `justify-items` / `justify-self` serialize baseline values like the block axis.
    check(
        "justify-items:last baseline;justify-self:first baseline",
        &[
            ("justify-items", "last baseline"),
            ("justify-self", "baseline"),
        ],
    );
}

#[test]
fn logical_floats_serialize() {
    // CSS Logical Properties 1 §2.2: the computed value is the specified keyword.
    check("float:inline-start", &[("float", "inline-start")]);
    check("float:inline-end", &[("float", "inline-end")]);
    check("float:left", &[("float", "left")]);
    check("float:none", &[("float", "none")]);
}
