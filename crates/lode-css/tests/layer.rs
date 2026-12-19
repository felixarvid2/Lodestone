//! `@layer` parsing and the cascade-layer order (CSS Cascade 5 §6).

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn doc_with(attrs: &[(&str, &str)]) -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", Vec::new());
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", Vec::new());
    d.append_child(html, body).unwrap();
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let p = d.create_element("p", a);
    d.append_child(body, p).unwrap();
    (d, p)
}

/// Width (px) of `<p>` after applying the author sheets in order.
fn width_of(sheets: &[&str], attrs: &[(&str, &str)]) -> f32 {
    let (d, p) = doc_with(attrs);
    let parsed: Vec<Stylesheet> = sheets
        .iter()
        .map(|s| parse_stylesheet(s, Origin::Author))
        .collect();
    let refs: Vec<&Stylesheet> = parsed.iter().collect();
    let st = compute_styles_with_viewport(
        &d,
        &refs,
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        },
    );
    match st.get(p).unwrap().width.clone() {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("unexpected width {other:?}"),
    }
}

fn w(css: &str) -> f32 {
    width_of(&[css], &[])
}

fn diags(css: &str) -> Vec<String> {
    parse_stylesheet(css, Origin::Author).diagnostics().to_vec()
}

#[test]
fn unlayered_beats_layers_regardless_of_order_and_specificity() {
    assert_eq!(
        w("p { width: 1px } @layer a { #x, p.y, p { width: 2px } }"),
        1.0
    );
    assert_eq!(w("@layer a { p { width: 2px } } p { width: 1px }"), 1.0);
}

#[test]
fn later_layer_wins_and_specificity_only_matters_within_a_layer() {
    assert_eq!(
        w("@layer a { p { width: 1px } } @layer b { * { width: 2px } }"),
        2.0
    );
    assert_eq!(
        w("@layer a { p { width: 1px } p { width: 3px } * { width: 9px } }"),
        3.0
    );
}

#[test]
fn layer_statement_establishes_order() {
    let css =
        "@layer base, theme; @layer theme { p { width: 2px } } @layer base { p { width: 1px } }";
    assert_eq!(w(css), 2.0);
    // Without the statement, blocks order the layers as written.
    assert_eq!(
        w("@layer theme { p { width: 2px } } @layer base { p { width: 1px } }"),
        1.0
    );
    // A later statement does not reorder layers that already exist.
    assert_eq!(
        w("@layer theme { p { width: 2px } } @layer base { p { width: 1px } } @layer base, theme;"),
        1.0
    );
}

#[test]
fn a_layer_reopened_keeps_its_first_position() {
    let css =
        "@layer a { p { width: 1px } } @layer b { p { width: 2px } } @layer a { p { width: 3px } }";
    assert_eq!(w(css), 2.0);
}

#[test]
fn anonymous_layers_are_unique_and_ordered() {
    assert_eq!(
        w("@layer { p { width: 1px } } @layer { p { width: 2px } }"),
        2.0
    );
    assert_eq!(
        w("@layer a { p { width: 5px } } @layer { p { width: 1px } }"),
        1.0
    );
    assert_eq!(
        w("@layer { p { width: 1px } } @layer a { p { width: 5px } }"),
        5.0
    );
}

#[test]
fn nested_layers_sort_within_their_parent() {
    // Rules directly in `a` beat its sublayers.
    assert_eq!(
        w("@layer a { @layer x { p { width: 1px } } p { width: 2px } }"),
        2.0
    );
    // `b` (later) beats everything in `a`.
    assert_eq!(
        w("@layer a { @layer x { p { width: 1px } } } @layer b { p { width: 3px } }"),
        3.0
    );
    // Dotted names address the sublayer; later sublayers win.
    assert_eq!(
        w(
            "@layer a.x { p { width: 1px } } @layer a.y { p { width: 4px } } @layer b { p { width: 3px } }"
        ),
        3.0
    );
    assert_eq!(
        w("@layer a.x { p { width: 1px } } @layer a.y { p { width: 4px } }"),
        4.0
    );
    // `b` declared first: a.x sorts after b even if b's block is written later.
    assert_eq!(
        w("@layer b, a; @layer a.x { p { width: 1px } } @layer b { p { width: 3px } }"),
        1.0
    );
    // Inner names are qualified by the outer layer: the two `x` are different layers.
    let css = "@layer a { @layer x { p { width: 1px } } } @layer b { @layer x { p { width: 7px } } } @layer a.x { p { width: 9px } }";
    assert_eq!(w(css), 7.0);
}

#[test]
fn important_reverses_layer_order() {
    assert_eq!(
        w("@layer a { p { width: 1px !important } } @layer b { p { width: 2px !important } }"),
        1.0
    );
    // A normal declaration in a later layer does not beat an important one in an earlier layer.
    assert_eq!(
        w("@layer a { p { width: 1px !important } } @layer b { p { width: 2px } }"),
        1.0
    );
    // Layered important beats unlayered important.
    assert_eq!(
        w("@layer a { p { width: 1px !important } } p { width: 2px !important }"),
        1.0
    );
    // Unlayered normal is still below any important.
    assert_eq!(
        w("@layer a { p { width: 1px !important } } p { width: 2px }"),
        1.0
    );
    // Sublayers beat the parent's own important rules, earlier sublayer first.
    assert_eq!(
        w("@layer a { @layer x { p { width: 1px !important } } p { width: 2px !important } }"),
        1.0
    );
    assert_eq!(
        w(
            "@layer a { @layer x { p { width: 1px !important } } @layer y { p { width: 3px !important } } }"
        ),
        1.0
    );
}

#[test]
fn style_attribute_beats_layers() {
    assert_eq!(
        width_of(
            &["@layer a { p { width: 1px } }"],
            &[("style", "width: 5px")]
        ),
        5.0
    );
    assert_eq!(
        width_of(
            &["@layer a { p { width: 1px !important } }"],
            &[("style", "width: 5px")]
        ),
        1.0,
        "important author declarations beat normal element-attached ones"
    );
    assert_eq!(
        width_of(
            &["@layer a { p { width: 1px !important } }"],
            &[("style", "width: 5px !important")]
        ),
        5.0
    );
}

#[test]
fn layers_across_style_elements_share_one_order() {
    assert_eq!(
        width_of(
            &[
                "@layer a { p { width: 1px } }",
                "@layer b { p { width: 2px } } @layer a { p { width: 9px } }"
            ],
            &[]
        ),
        2.0
    );
    // The first sheet's statement fixes the order for the second sheet's blocks.
    assert_eq!(
        width_of(
            &[
                "@layer b, a;",
                "@layer a { p { width: 1px } } @layer b { p { width: 2px } }"
            ],
            &[]
        ),
        1.0
    );
    // Anonymous layers of different sheets are different layers.
    assert_eq!(
        width_of(
            &["@layer { p { width: 1px } }", "@layer { p { width: 2px } }"],
            &[]
        ),
        2.0
    );
    // Unlayered rule in an earlier sheet still beats a layer in a later one.
    assert_eq!(
        width_of(&["p { width: 1px }", "@layer a { p { width: 2px } }"], &[]),
        1.0
    );
}

#[test]
fn layers_inside_media_and_supports() {
    assert_eq!(
        w(
            "@media (min-width: 100px) { @layer a { p { width: 1px } } } @layer b { p { width: 2px } }"
        ),
        2.0
    );
    assert_eq!(
        w(
            "@layer a { p { width: 1px } } @media (min-width: 100px) { @layer b { p { width: 2px } } }"
        ),
        2.0
    );
    // Rules in an inactive @media inside a layer do not apply.
    assert_eq!(
        w("@layer a { @media (min-width: 5000px) { p { width: 9px } } p { width: 1px } }"),
        1.0
    );
    // A layer statement in a non-matching @media establishes no order.
    assert_eq!(
        w(
            "@media (min-width: 5000px) { @layer b, a; } @layer a { p { width: 1px } } @layer b { p { width: 2px } }"
        ),
        2.0
    );
    assert_eq!(
        w(
            "@supports (display: block) { @layer a { p { width: 1px } } } @layer b { p { width: 2px } }"
        ),
        2.0
    );
    assert_eq!(
        w("@layer a { @supports (display: block) { p { width: 1px } } } p { width: 5px }"),
        5.0
    );
    assert_eq!(
        w(
            "@layer b, a; @supports (display: nope) { @layer a { p { width: 9px } } } @layer a { p { width: 1px } } @layer b { p { width: 2px } }"
        ),
        1.0
    );
}

#[test]
fn invalid_layer_rules_are_dropped() {
    for css in [
        "@layer 1a { p { width: 9px } }",
        "@layer a b { p { width: 9px } }",
        "@layer a, b { p { width: 9px } }",
        "@layer a. b { p { width: 9px } }",
        "@layer a .b { p { width: 9px } }",
        "@layer .a { p { width: 9px } }",
        "@layer a..b { p { width: 9px } }",
        "@layer a, { p { width: 9px } }",
        "@layer \"a\" { p { width: 9px } }",
    ] {
        assert!(!diags(css).is_empty(), "{css}");
        assert_eq!(
            parse_stylesheet(css, Origin::Author).rule_count(),
            0,
            "{css}"
        );
    }
    for css in [
        "@layer;",
        "@layer a, ;",
        "@layer a.;",
        "@layer a b;",
        "@layer a",
    ] {
        assert!(!diags(css).is_empty(), "{css}");
    }
    // Invalid statements do not break later rules or establish layers.
    assert_eq!(
        w("@layer b, 1;  @layer a { p { width: 1px } } @layer b { p { width: 2px } }"),
        2.0
    );
    assert_eq!(w("@layer a, b; p { width: 3px }"), 3.0);
    // Valid statements and blocks produce no diagnostics.
    assert!(diags("@layer a, b.c; @layer { } @layer x.y { p { width: 1px } }").is_empty());
}

#[test]
fn revert_layer_rolls_back_to_the_previous_layer() {
    // Explicit layer to explicit layer.
    assert_eq!(
        w("@layer a { p { width: 1px } } @layer b { p { width: 2px; width: revert-layer } }"),
        1.0
    );
    // Unlayered to layered.
    assert_eq!(
        w("@layer a { p { width: 1px } } p { width: 2px; width: revert-layer }"),
        1.0
    );
    // Rolling back onto another revert-layer keeps rolling back.
    assert_eq!(
        w(
            "@layer a { p { width: 1px } } @layer b { p { width: revert-layer } } \
           @layer c { p { width: revert-layer } }"
        ),
        1.0
    );
    // Within the same layer only the layer of the declaration is skipped.
    assert_eq!(
        w("@layer a { p { width: 1px } } @layer b { p { width: 2px } p { width: revert-layer } }"),
        1.0
    );
    // Important: the current and later layers' declarations are ignored, whatever their
    // importance; the earlier layer's normal value is used.
    assert_eq!(
        w(
            "@layer a { p { width: 1px } } @layer b { p { width: 2px !important; \
           width: revert-layer !important } } @layer c { p { width: 3px !important } }"
        ),
        1.0
    );
    // The style attribute is above the unlayered rules.
    assert_eq!(
        width_of(
            &["p { width: 1px }"],
            &[("style", "width: 2px; width: revert-layer")]
        ),
        1.0
    );
}

fn style_of(sheets: &[(&str, Origin)]) -> ComputedStyle {
    let (d, p) = doc_with(&[]);
    let parsed: Vec<Stylesheet> = sheets
        .iter()
        .map(|(s, o)| parse_stylesheet(s, *o))
        .collect();
    let refs: Vec<&Stylesheet> = parsed.iter().collect();
    let st = compute_styles_with_viewport(
        &d,
        &refs,
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        },
    );
    st.get(p).unwrap().clone()
}

#[test]
fn revert_layer_with_nothing_below_is_unset() {
    let c = style_of(&[(
        "@layer a { p { width: revert-layer; color: revert-layer } }",
        Origin::Author,
    )]);
    assert_eq!(c.width, LengthPercentageAuto::Auto);
    assert_eq!(c.color, Color::BLACK);
}

#[test]
fn revert_rolls_back_to_the_user_agent_sheet() {
    let c = style_of(&[
        ("p { display: inline-block }", Origin::UserAgent),
        (
            "p { display: flex; display: revert } @layer a { p { display: block } }",
            Origin::Author,
        ),
    ]);
    assert_eq!(c.display, Display::InlineBlock);
    // Without a user agent declaration it is unset.
    let c = style_of(&[("p { width: 5px; width: revert }", Origin::Author)]);
    assert_eq!(c.width, LengthPercentageAuto::Auto);
}

#[test]
fn all_shorthand_takes_only_css_wide_keywords() {
    assert_eq!(w("p { all: initial; width: 5px }"), 5.0);
    assert_eq!(
        style_of(&[("p { width: 5px; all: initial }", Origin::Author)]).width,
        LengthPercentageAuto::Auto
    );
    // Anything else is invalid, and so is a `var()` value.
    for bad in [
        "p { width: 5px; all: 1px }",
        "p { width: 5px; all: none }",
        "p { width: 5px; all: initial initial }",
        "p { width: 5px; all: var(--x) }",
        "p { width: 5px; all: }",
    ] {
        assert_eq!(w(bad), 5.0, "{bad}");
    }
}

#[test]
fn all_keeps_direction_and_unicode_bidi() {
    let c = style_of(&[(
        "p { direction: rtl; unicode-bidi: bidi-override; color: red; all: initial }",
        Origin::Author,
    )]);
    assert_eq!(c.direction, Direction::Rtl);
    assert_eq!(c.unicode_bidi, UnicodeBidi::BidiOverride);
    assert_eq!(c.color, Color::BLACK);
}

#[test]
fn all_revert_layer_rolls_every_property_back() {
    assert_eq!(
        w("@layer a { p { width: 1px } } @layer b { p { width: 2px } p { all: revert-layer } }"),
        1.0
    );
}

#[test]
fn rollback_work_is_bounded() {
    // Many rolled-back declarations resolve without panicking (past the step cap they are
    // unset).
    let mut css = String::from("@layer a { p { width: 1px } } @layer b {");
    for _ in 0..20_000 {
        css.push_str("p { width: 2px; width: revert-layer }");
    }
    css.push('}');
    let _ = style_of(&[(&css, Origin::Author)]);
}

#[test]
fn layer_nesting_depth_and_counts_are_capped() {
    let mut css = String::new();
    for _ in 0..40 {
        css.push_str("@layer a {");
    }
    css.push_str("p { width: 9px }");
    for _ in 0..40 {
        css.push('}');
    }
    css.push_str("p { width: 1px }");
    let s = parse_stylesheet(&css, Origin::Author);
    assert!(s.diagnostics().iter().any(|d| d.contains("nested deeper")));
    assert_eq!(w(&css), 1.0);

    // Beyond 1024 layers, rules of further layers are dropped; earlier ones keep working.
    let mut css = String::new();
    for i in 0..1100 {
        css.push_str(&format!("@layer l{i} {{ p {{ width: {i}px }} }}"));
    }
    let s = parse_stylesheet(&css, Origin::Author);
    assert_eq!(s.rule_count(), 1024);
    assert!(s.diagnostics().iter().any(|d| d.contains("1024")));
    assert_eq!(w(&css), 1023.0);

    // Long names are rejected.
    let long = "n".repeat(300);
    assert!(!diags(&format!("@layer {long} {{ p {{ width: 1px }} }}")).is_empty());
    assert_eq!(
        w(&format!(
            "@layer {long} {{ p {{ width: 1px }} }} p {{ width: 2px }}"
        )),
        2.0
    );

    // Across sheets the merged tree is capped too (rules of layers past the cap are dropped).
    let sheets: Vec<String> = (0..3)
        .map(|s| {
            (0..600)
                .map(|i| format!("@layer s{s}n{i};"))
                .collect::<String>()
        })
        .collect();
    let mut all: Vec<&str> = sheets.iter().map(String::as_str).collect();
    all.push("@layer s2n599 { p { width: 4px } } p { width: 7px }");
    assert_eq!(width_of(&all, &[]), 7.0);
    all.pop();
    all.push("@layer s0n1 { p { width: 4px } }");
    assert_eq!(width_of(&all, &[]), 4.0);
    all.pop();
    all.push("@layer s2n599 { p { width: 4px } }");
    let (d, p) = doc_with(&[]);
    let parsed: Vec<Stylesheet> = all
        .iter()
        .map(|s| parse_stylesheet(s, Origin::Author))
        .collect();
    let refs: Vec<&Stylesheet> = parsed.iter().collect();
    let st = compute_styles(&d, &refs);
    assert_eq!(
        st.get(p).unwrap().width,
        LengthPercentageAuto::Auto,
        "layer past the cap: rules dropped"
    );
}

// ---- `@import` into a layer (Cascade 5 §2.3) ----

/// The width of `<p>` with `imported` parsed in the layer of the first `@import` of `importer`,
/// then the importer sheet: the import comes first in cascade order.
fn imported_width(importer: &str, imported: &str) -> f32 {
    let sheet = parse_stylesheet(importer, Origin::Author);
    let import = sheet.imports().first().expect("an @import rule");
    let child = parse_stylesheet_with_base_and_layer(
        imported,
        Origin::Author,
        &[],
        None,
        import.layer.as_ref(),
    );
    let (d, p) = doc_with(&[]);
    let sheets: Vec<&Stylesheet> = vec![&child, &sheet];
    let st = compute_styles_with_viewport(
        &d,
        &sheets,
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        },
    );
    match st.get(p).unwrap().width.clone() {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("unexpected width {other:?}"),
    }
}

#[test]
fn import_layer_puts_the_imported_rules_in_a_layer() {
    // The import creates layer b; `@layer a` comes after it and wins. Unlayered, the imported
    // 1px rule would win instead.
    assert_eq!(
        imported_width(
            "@import 'x.css' layer(b); @layer a { p { width: 2px } }",
            "p { width: 1px }"
        ),
        2.0
    );
    // Unlayered rules beat any imported layer.
    assert_eq!(
        imported_width(
            "@import 'x.css' layer(b); p { width: 3px }",
            "p { width: 1px }"
        ),
        3.0
    );
    // Same named layer: the `@layer x` block of the importing sheet comes after the import and
    // wins within the layer.
    assert_eq!(
        imported_width(
            "@import 'x.css' layer(x); @layer x { p { width: 2px } }",
            "p { width: 1px }"
        ),
        2.0
    );
    // A dotted name joins the tree: a rule directly in `x` beats its sublayer `x.y`, wherever
    // each one was written.
    assert_eq!(
        imported_width(
            "@import 'x.css' layer(x.y); @layer x { p { width: 2px } }",
            "p { width: 1px }"
        ),
        2.0
    );
    assert_eq!(
        imported_width(
            "@import 'x.css' layer(x); @layer x.y { p { width: 2px } }",
            "p { width: 1px }"
        ),
        1.0
    );
    // The imported sheet's own `@layer` blocks are children of the import's layer: its
    // top-level rules (in `x`) beat `x.inner`, and the importing sheet's later `@layer x` rule
    // beats both.
    assert_eq!(
        imported_width(
            "@import 'x.css' layer(x); @layer x { p { width: 2px } }",
            "@layer inner { p { width: 1px } } p { width: 3px }"
        ),
        2.0
    );
}

#[test]
fn import_layer_anonymous_is_a_new_layer_in_order() {
    // The anonymous layer comes first, then `@layer x`: x wins.
    assert_eq!(
        imported_width(
            "@import 'x.css' layer; @layer x { p { width: 2px } }",
            "p { width: 1px }"
        ),
        2.0
    );
    // Unlayered beats it.
    assert_eq!(
        imported_width(
            "@import 'x.css' layer; p { width: 3px }",
            "p { width: 1px }"
        ),
        3.0
    );
    // Two anonymous imports are two layers in order: the second wins.
    let sheet = parse_stylesheet(
        "@import 'a.css' layer; @import 'b.css' layer;",
        Origin::Author,
    );
    assert_eq!(sheet.imports().len(), 2);
    let a = parse_stylesheet_with_base_and_layer(
        "p { width: 1px }",
        Origin::Author,
        &[],
        None,
        sheet.imports()[0].layer.as_ref(),
    );
    let b = parse_stylesheet_with_base_and_layer(
        "p { width: 2px }",
        Origin::Author,
        &[],
        None,
        sheet.imports()[1].layer.as_ref(),
    );
    let (d, p) = doc_with(&[]);
    let sheets: Vec<&Stylesheet> = vec![&a, &b, &sheet];
    let st = compute_styles_with_viewport(
        &d,
        &sheets,
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        },
    );
    assert_eq!(st.get(p).unwrap().width, LengthPercentageAuto::Px(2.0));
}

#[test]
fn import_base_layer_past_the_cap_drops_the_sheet() {
    // A base layer path past the per-sheet layer cap: all the sheet's rules are dropped, never
    // applied unlayered.
    let deep = ImportLayer::Named(vec!["a".into(); 1100]);
    let sheet = parse_stylesheet_with_base_and_layer(
        "p { width: 5px }",
        Origin::Author,
        &[],
        None,
        Some(&deep),
    );
    assert_eq!(sheet.rule_count(), 0);
    assert!(
        sheet.diagnostics().iter().any(|d| d.contains("1024")),
        "{:?}",
        sheet.diagnostics()
    );
}
