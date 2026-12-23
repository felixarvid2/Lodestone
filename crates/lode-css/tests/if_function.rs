//! CSS Values 5 `if()`: `style()`, `media()` and `supports()` tests, the `else` branch, no
//! matching branch, nesting, custom properties and `@supports`.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn px(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Px(v)
}

/// html > body > div#x with the given style attribute and stylesheet, at 800 x 600.
fn styled(decl: &str, css: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[("id", "x"), ("style", decl)]);
    let sheet = parse_stylesheet(css, Origin::Author);
    compute_styles(&d, &[&sheet]).get(div).unwrap().clone()
}

#[test]
fn if_style_branches_pick_custom_property_values() {
    let s = styled(
        "--variant: danger",
        "#x { --variant: danger; --missing: ; \
         width: if(style(--variant: danger): 10px; style(--variant: calm): 20px; else: 30px); \
         height: if(style(--variant: calm): 1px; else: 2px); }",
    );
    assert_eq!(s.width, px(10.0));
    assert_eq!(s.height, px(2.0));
    // The first matching branch wins even when a later one also matches.
    let s = styled(
        "--mode: dark; --extra: on",
        "#x { width: if(style(--mode: dark) and style(--extra: on): 11px; \
         style(--mode: dark): 12px; else: 13px); \
         height: if(style((--mode: dark) and (--extra: on)): 21px; else: 22px); \
         margin-top: if(style((--mode: dark) and (--extra: on)): 31px; else: 32px); \
         padding-top: if(style((--mode: dark) or (--extra: off)): 41px; else: 42px); \
         padding-left: if(style(not (--mode: dark)): 51px; else: 52px); }",
    );
    assert_eq!(s.width, px(11.0));
    assert_eq!(s.height, px(21.0));
    assert_eq!(s.margin.top, px(31.0));
    assert_eq!(s.padding.top, LengthPercentage::Px(41.0));
    assert_eq!(s.padding.left, LengthPercentage::Px(52.0));
}

#[test]
fn if_style_boolean_and_inherited_custom_properties() {
    let sheet = parse_stylesheet(
        "#x { width: if(style(--present): 7px; else: 8px); \
              height: if(style(--absent): 1px; else: 2px); }",
        Origin::Author,
    );
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[("style", "--present: ;")]);
    let x = el(&mut d, body, "div", &[("id", "x")]);
    let st = compute_styles(&d, &[&sheet]);
    let s = st.get(x).unwrap();
    // An empty but valid custom property counts as present.
    assert_eq!(s.width, px(7.0));
    assert_eq!(s.height, px(2.0));
}

#[test]
fn if_media_branches_follow_the_viewport() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let x = el(&mut d, body, "div", &[("id", "x")]);
    let sheet = parse_stylesheet(
        "#x { width: if(media(width < 500px): 10px; else: 20px); \
              height: if(not media(width < 500px): 30px; else: 40px); \
              margin-top: if(media(print): 5px; else: 6px); }",
        Origin::Author,
    );
    let sheets = [&sheet];
    let wide = compute_styles_with_viewport(
        &d,
        &sheets,
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        },
    );
    let s = wide.get(x).unwrap();
    assert_eq!(s.width, px(20.0));
    assert_eq!(s.height, px(30.0));
    assert_eq!(s.margin.top, px(6.0));
    let narrow = compute_styles_with_viewport(
        &d,
        &sheets,
        Viewport {
            width: 400.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        },
    );
    let s = narrow.get(x).unwrap();
    assert_eq!(s.width, px(10.0));
    assert_eq!(s.height, px(40.0));
}

#[test]
fn if_supports_branches_use_real_support() {
    let s = styled(
        "",
        "#x { width: if(supports(display: grid): 10px; else: 20px); \
         height: if(supports(display: sparkle): 3px; else: 4px); \
         margin-top: if(supports((display: grid) and (display: flex)): 5px; else: 6px); \
         padding-top: if(supports(not (display: sparkle)): 7px; else: 8px); }",
    );
    assert_eq!(s.width, px(10.0));
    assert_eq!(s.height, px(4.0));
    assert_eq!(s.margin.top, px(5.0));
    assert_eq!(s.padding.top, LengthPercentage::Px(7.0));
}

#[test]
fn if_nested_and_no_matching_branch() {
    let s = styled(
        "--scheme: ice",
        "#x { color: red; \
         color: if(style(--scheme: fire): green; \
                  else: if(media(width > 700px): blue; else: red)); \
         width: if(style(--scheme: fire): 10px); \
         height: calc(if(style(--scheme: ice): 3px; else: 5px) * 2); }",
    );
    assert_eq!(s.color, BLUE);
    // No matching branch substitutes an empty token stream: the declaration is invalid at
    // computed-value time, so `width` keeps its initial value.
    assert_eq!(s.width, LengthPercentageAuto::Auto);
    assert_eq!(s.height, px(6.0));
}

#[test]
fn if_works_in_custom_properties_vars_and_supports() {
    let s = styled(
        "--variant: a",
        "#x { --variant: a; --w: if(style(--variant: a): 12px; else: 14px); \
         width: var(--w); \
         --order: if(style(--variant: a): 1; else: 0); \
         height: calc(var(--order) * 3px + var(--fallback, if(media(width < 10px): 0px; else: 4px))); }",
    );
    assert_eq!(s.width, px(12.0));
    assert_eq!(s.height, px(7.0));
    // A `style()` reference orders custom properties like a `var()` reference.
    let s = styled(
        "",
        "#x { --a: if(style(--b: red): 9px; else: 8px); --b: red; width: var(--a); }",
    );
    assert_eq!(s.width, px(9.0));
    // And `@supports` sees the declaration as supported.
    assert!(css_supports(
        "width",
        Some("if(media(width > 1px): 1px; else: 2px)")
    ));
    assert!(css_supports(
        "color",
        Some("if(supports(color: red): red; else: blue)")
    ));
    let sheet = parse_stylesheet(
        "@supports (width: if(media(width > 1px): 1px; else: 2px)) { #x { width: 3px } }",
        Origin::Author,
    );
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let x = el(&mut d, body, "div", &[("id", "x")]);
    let st = compute_styles(&d, &[&sheet]);
    assert_eq!(st.get(x).unwrap().width, px(3.0));
}

#[test]
fn if_rejects_malformed_conditions_and_keeps_previous_values() {
    let d_decl = "width: 7px; height: 6px; color: red;";
    let base = format!("#x {{ {d_decl} }}");
    let sheet = parse_stylesheet(&base, Origin::Author);
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let x = el(&mut d, body, "div", &[("id", "x")]);
    let base_styles = compute_styles(&d, &[&sheet]);
    let before = base_styles.get(x).unwrap().clone();
    assert_eq!(before.width, px(7.0));

    let bad = parse_stylesheet(
        "#x { \
          width: if(style(--x) 1px; else: 2px); \
          height: if(media(width > 1px) style(--x: a): 1px; else: 2px); \
          color: if(unknown(1): blue; else: green); \
          margin-top: if(supports(:): 1px; else: 2px); \
          padding-top: if(style(color: red): 1px; else: 2px); }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[&sheet, &bad]);
    let s = st.get(x).unwrap();
    assert_eq!(s.width, px(7.0));
    assert_eq!(s.height, px(6.0));
    assert_eq!(s.color, RED);
}

#[test]
fn if_caps_branch_count_and_nesting() {
    let many: String = (0..65)
        .map(|i| format!("style(--x: {i}): 1px;"))
        .collect::<Vec<_>>()
        .join(" ");
    let s = styled("", &format!("#x {{ width: if({many} else: 2px); }}"));
    assert_eq!(s.width, LengthPercentageAuto::Auto);

    let mut deep = String::from("3px");
    for _ in 0..40 {
        deep = format!("if(style(--x: a): {deep}; else: 4px)");
    }
    let s = styled("", &format!("#x {{ height: {deep}; }}"));
    assert_eq!(s.height, LengthPercentageAuto::Auto);
}

#[test]
fn if_media_branches_see_display_and_scripting_features() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let x = el(&mut d, body, "div", &[("id", "x")]);
    let sheet = parse_stylesheet(
        "#x { \
           width: if(media(scripting: enabled): 10px; else: 20px); \
           height: if(media(scripting: none): 30px; else: 40px); \
           margin-top: if(media(scripting: initial-only): 1px; else: 2px); \
           padding-top: if(media(update: fast) and media(display-mode: browser) \
                             and media(prefers-reduced-transparency: no-preference): 50px; \
                          else: 60px); \
           padding-left: if(media(update: slow): 3px; else: 4px); \
           padding-right: if(media(display-mode: standalone): 5px; else: 6px); \
           padding-bottom: if(media(prefers-reduced-transparency: reduce): 7px; else: 8px); }",
        Origin::Author,
    );
    let sheets = [&sheet];
    for (scripting, width, height) in [(false, 20.0, 30.0), (true, 10.0, 40.0)] {
        let env = Environment {
            scripting,
            ..Environment::default()
        };
        let styled = compute_styles_with_environment(
            &d,
            &sheets,
            Viewport {
                width: 800.0,
                height: 600.0,
                device_pixel_ratio: 1.0,
            },
            &ContainerSizes::new(),
            &NoFontMetrics,
            &Overrides::default(),
            &env,
        );
        let s = styled.get(x).unwrap();
        assert_eq!(s.width, px(width));
        assert_eq!(s.height, px(height));
        assert_eq!(s.margin.top, px(2.0));
        assert_eq!(s.padding.top, LengthPercentage::Px(50.0));
        assert_eq!(s.padding.left, LengthPercentage::Px(4.0));
        assert_eq!(s.padding.right, LengthPercentage::Px(6.0));
        assert_eq!(s.padding.bottom, LengthPercentage::Px(8.0));
    }
}

#[test]
fn numeric_style_ranges_compare_compatible_units_and_order_dependencies() {
    for (query, expected) in [
        ("1in <= --v < 100px", 1.),
        ("100px > --v >= 96px", 1.),
        ("--v = 1in", 1.),
        ("--v < 96px", 2.),
        ("--v > 0em", 2.),
        ("--missing > 1px", 2.),
    ] {
        let s = styled(
            &format!("--result:if(style({query}):1px;else:2px);--v:96px;width:var(--result)"),
            "",
        );
        assert_eq!(s.width, px(expected), "{query}");
    }
    assert_eq!(
        styled(
            "--v:1s;width:if(style((--v >= 500ms) and (--v < 2s)):3px;else:4px)",
            ""
        )
        .width,
        px(3.)
    );
}
