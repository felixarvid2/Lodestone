//! `color-scheme` and `light-dark(<color>, <color>)` (CSS Color Adjust 1 §2): parsing, the
//! computed value (inherited) and `light-dark()` resolution against the used colour scheme.
//! The environment is light (there is no platform theme), so `light-dark()` picks its first
//! colour unless the element's used scheme is dark (`color-scheme: dark`, `dark light` or
//! `only dark`).

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// Computes `css` (author) for `html > body > p.x` (with a `span` inside) and returns the
/// styles of the `p` and the `span` and the sheet's diagnostics.
fn compute(css: &str) -> (ComputedStyle, ComputedStyle, usize) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[("class", "x")]);
    let span = el(&mut d, p, "span", &[]);
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(&d, &[&sheet]);
    (
        st.get(p).unwrap().clone(),
        st.get(span).unwrap().clone(),
        sheet.diagnostics().len(),
    )
}

fn p_style(decl: &str) -> ComputedStyle {
    compute(&format!("p {{ {decl} }}")).0
}

const RED: Color = Color::rgb(255, 0, 0);
const GREEN: Color = Color::rgb(0, 128, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

#[test]
fn normal_is_the_initial_value_and_every_list_parses() {
    assert_eq!(p_style("color: red").color_scheme, ColorScheme::Normal);
    for (decl, expected) in [
        ("color-scheme: normal", ColorScheme::Normal),
        ("color-scheme: light", ColorScheme::Light),
        ("color-scheme: dark", ColorScheme::Dark),
        ("color-scheme: light dark", ColorScheme::LightDark),
        ("color-scheme: dark light", ColorScheme::DarkLight),
        ("color-scheme: only light", ColorScheme::OnlyLight),
        ("color-scheme: only dark", ColorScheme::OnlyDark),
        // `only` may come anywhere in the list; the first scheme is what it uses.
        ("color-scheme: light dark only", ColorScheme::OnlyLight),
        ("color-scheme: dark light only", ColorScheme::OnlyDark),
        ("color-scheme: only light dark", ColorScheme::OnlyLight),
        ("color-scheme: only dark light", ColorScheme::OnlyDark),
        // Keywords are ASCII case-insensitive.
        ("color-scheme: NORMAL", ColorScheme::Normal),
        ("color-scheme: DARK Light", ColorScheme::DarkLight),
        ("color-scheme: Only Dark", ColorScheme::OnlyDark),
        // Repeated schemes do not change the first one.
        ("color-scheme: light light", ColorScheme::Light),
        ("color-scheme: dark dark only", ColorScheme::OnlyDark),
    ] {
        assert_eq!(p_style(decl).color_scheme, expected, "{decl}");
    }
}

#[test]
fn other_values_are_invalid() {
    for decl in [
        "color-scheme: only",
        "color-scheme: auto",
        "color-scheme: none",
        "color-scheme: normal dark",
        "color-scheme: dark normal",
        "color-scheme: normal only",
        "color-scheme: only only dark",
        "color-scheme: light only only",
        "color-scheme: dark-light",
        "color-scheme: light, dark",
        "color-scheme: ",
    ] {
        let (p, _, diagnostics) = compute(&format!("p {{ color-scheme: dark; {decl} }}"));
        assert_eq!(p.color_scheme, ColorScheme::Dark, "{decl} is invalid");
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
    // An invalid declaration in an otherwise valid rule keeps the other declarations.
    let (p, _, diagnostics) = compute("p { color: red; color-scheme: auto }");
    assert_eq!(p.color, RED);
    assert_eq!(p.color_scheme, ColorScheme::Normal);
    assert_eq!(diagnostics, 1);
    // A very long keyword list is still just a list (no allocation per keyword, no panic).
    let long = "light dark ".repeat(10_000);
    let p = p_style(&format!("color-scheme: {long}"));
    assert_eq!(p.color_scheme, ColorScheme::LightDark);
}

#[test]
fn the_value_is_inherited_and_reset_by_the_wide_keywords() {
    let (p, span, _) = compute("p { color-scheme: dark }");
    assert_eq!(p.color_scheme, ColorScheme::Dark);
    assert_eq!(span.color_scheme, ColorScheme::Dark);
    let (_, span, _) = compute("p { color-scheme: dark } span { color-scheme: inherit }");
    assert_eq!(span.color_scheme, ColorScheme::Dark);
    let (_, span, _) = compute("p { color-scheme: dark } span { color-scheme: initial }");
    assert_eq!(span.color_scheme, ColorScheme::Normal);
    let (_, span, _) = compute("p { color-scheme: dark } span { color-scheme: unset }");
    assert_eq!(span.color_scheme, ColorScheme::Dark);
    let (_, span, _) = compute("p { color-scheme: dark } span { color: red }");
    assert_eq!(span.color_scheme, ColorScheme::Dark);
    // `all` resets it too (it is inherited, so `all: initial` is `normal`).
    let (_, span, _) = compute("p { color-scheme: only dark } span { all: initial }");
    assert_eq!(span.color_scheme, ColorScheme::Normal);
}

#[test]
fn light_dark_picks_the_light_colour_by_default() {
    for decl in [
        "color: light-dark(red, blue)",
        "color: light-dark(#ff0000, #0000ff)",
        "color: light-dark(rgb(255 0 0), rgb(0 0 255))",
        "color-scheme: normal; color: light-dark(red, blue)",
        "color-scheme: light; color: light-dark(red, blue)",
        "color-scheme: light dark; color: light-dark(red, blue)",
        // The environment prefers light, which is in the list.
        "color-scheme: dark light; color: light-dark(red, blue)",
        "color-scheme: only light; color: light-dark(red, blue)",
        "color-scheme: only light dark; color: light-dark(red, blue)",
    ] {
        assert_eq!(p_style(decl).color, RED, "{decl}");
    }
}

#[test]
fn light_dark_picks_the_dark_colour_for_a_dark_used_scheme() {
    for decl in [
        "color-scheme: dark; color: light-dark(red, blue)",
        "color-scheme: only dark; color: light-dark(red, blue)",
        "color-scheme: only dark light; color: light-dark(red, blue)",
        "color-scheme: dark light only; color: light-dark(red, blue)",
    ] {
        assert_eq!(p_style(decl).color, BLUE, "{decl}");
    }
    // `light-dark()` is nested: the inner one sees the same used scheme.
    assert_eq!(
        p_style("color: light-dark(light-dark(red, blue), green)").color,
        RED
    );
    assert_eq!(
        p_style("color-scheme: dark; color: light-dark(red, light-dark(blue, green))").color,
        GREEN
    );
    // The arm may be `currentcolor`: for `color` that is the inherited colour.
    let (_, span, _) = compute("p { color: green } span { color: light-dark(currentcolor, blue) }");
    assert_eq!(span.color, GREEN);
    let (_, span, _) = compute(
        "p { color: green } span { color-scheme: dark; color: light-dark(red, currentcolor) }",
    );
    assert_eq!(span.color, GREEN);
}

#[test]
fn light_dark_works_inside_color_mix() {
    // A deferred colour may be mixed once the scheme is known.
    assert_eq!(
        p_style("color: color-mix(in srgb, light-dark(red, blue), green)").color,
        Color::rgb(128, 64, 0)
    );
    assert_eq!(
        p_style("color-scheme: dark; color: color-mix(in srgb, light-dark(red, blue), green)")
            .color,
        Color::rgb(0, 64, 128)
    );
    // `light-dark()` around a `color-mix()`.
    assert_eq!(
        p_style("color: light-dark(color-mix(in srgb, red, blue), green)").color,
        Color::rgb(128, 0, 128)
    );
    assert_eq!(
        p_style("color-scheme: dark; color: light-dark(color-mix(in srgb, red, blue), green)")
            .color,
        GREEN
    );
    // `currentcolor` is allowed as a `light-dark()` arm inside `color-mix()`; it is the
    // element's own `color` (for `color` itself, the inherited one).
    assert_eq!(
        p_style(
            "color: red; background-color: color-mix(in srgb, light-dark(currentcolor, blue), green)"
        )
        .background_color,
        Color::rgb(128, 64, 0)
    );
    assert_eq!(
        p_style(
            "color-scheme: dark; color: red;\
             background-color: color-mix(in srgb, light-dark(currentcolor, blue), green)"
        )
        .background_color,
        Color::rgb(0, 64, 128)
    );
}

#[test]
fn light_dark_works_in_every_colour_property() {
    assert_eq!(
        p_style("background-color: light-dark(red, blue)").background_color,
        RED
    );
    assert_eq!(
        p_style("color-scheme: dark; background-color: light-dark(red, blue)").background_color,
        BLUE
    );
    assert_eq!(
        p_style("border-color: light-dark(red, blue)")
            .border_color
            .top,
        RED
    );
    assert_eq!(
        p_style("color-scheme: dark; outline-color: light-dark(red, blue)").outline_color,
        BLUE
    );
    assert_eq!(
        p_style("box-shadow: 0 0 0 0 light-dark(red, blue)").box_shadow[0].color,
        Some(RED)
    );
    assert_eq!(
        p_style("color-scheme: dark; box-shadow: 0 0 0 0 light-dark(red, blue)").box_shadow[0]
            .color,
        Some(BLUE)
    );
    let stops = |decl: &str| {
        let g = p_style(decl).background_image;
        g[0].items
            .iter()
            .filter_map(|i| match i {
                GradientItem::Stop { color, .. } => Some(*color),
                GradientItem::Hint(_) => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        stops("background-image: linear-gradient(light-dark(red, blue), green)"),
        vec![RED, GREEN]
    );
    assert_eq!(
        stops(
            "color-scheme: dark; background-image: linear-gradient(light-dark(red, blue), green)"
        ),
        vec![BLUE, GREEN]
    );
}

#[test]
fn an_inherited_background_colour_is_resolved_for_the_inheriting_element() {
    // `background-color` is not inherited, but `inherit` resolves a deferred value against the
    // element that inherits it: the parent's scheme is dark and the child's light.
    let (p, span, _) = compute(
        "p { color-scheme: dark; background-color: light-dark(red, blue) }\
         span { color-scheme: light; background-color: inherit }",
    );
    assert_eq!(p.background_color, BLUE);
    assert_eq!(span.background_color, RED);
    // The value also works through an unregistered custom property.
    assert_eq!(
        p_style("--s: dark; color-scheme: var(--s)").color_scheme,
        ColorScheme::Dark
    );
    // The same for a border colour, short hand included.
    let (p, span, _) = compute(
        "p { color-scheme: dark; border-color: light-dark(red, blue) }\
         span { color-scheme: light; border-color: inherit }",
    );
    assert_eq!(p.border_color.top, BLUE);
    assert_eq!(span.border_color.top, RED);
    assert_eq!(
        p_style("color-scheme: dark; border: 1px solid light-dark(red, blue)")
            .border_color
            .top,
        BLUE
    );
}

#[test]
fn custom_properties_carry_light_dark() {
    // The substituted value is resolved on the element that uses it.
    assert_eq!(
        p_style("--c: light-dark(red, blue); color: var(--c)").color,
        RED
    );
    assert_eq!(
        p_style("color-scheme: dark; --c: light-dark(red, blue); color: var(--c)").color,
        BLUE
    );
    let (_, span, _) = compute(
        "p { color-scheme: dark; --c: light-dark(red, blue) }\
         span { color-scheme: light; color: var(--c) }",
    );
    assert_eq!(span.color, RED);
    // A registered `<color>` property computes the colour to its tokens, so the user resolves
    // it too.
    let registered = "p { color-scheme: dark; --c: light-dark(red, blue); color: var(--c) }\
                      @property --c { syntax: \"<color>\"; inherits: false; initial-value: green }";
    assert_eq!(compute(registered).0.color, BLUE);
}

#[test]
fn invalid_light_dark_forms_are_invalid() {
    for decl in [
        "color: light-dark(red)",
        "color: light-dark(red, blue, green)",
        "color: light-dark(red, nope)",
        "color: light-dark(red,)",
        "color: light-dark(, blue)",
        "color: light-dark()",
        "color: light-dark(red, blue) red",
        "color: light-dark(currentcolor, blue) currentcolor",
        "background-color: light-dark(red)",
        "box-shadow: 0 0 0 0 light-dark(red)",
        "background-image: linear-gradient(light-dark(red), green)",
    ] {
        let (p, _, diagnostics) = compute(&format!("p {{ color: green; {decl} }}"));
        assert_eq!(p.color, GREEN, "{decl} is invalid");
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
    // A `light-dark()` with more tokens than the deferred-colour cap is invalid.
    let long = format!("color: light-dark({}, blue)", "red ".repeat(300));
    let (p, _, diagnostics) = compute(&format!("p {{ color: green; {long} }}"));
    assert_eq!(p.color, GREEN);
    assert_eq!(diagnostics, 1);
    // Nesting deeper than the cap (here 100 levels) is invalid without a stack overflow.
    for inner in ["red", "blue"] {
        let nested = format!(
            "color: {}red{}",
            "light-dark(".repeat(100),
            format!(", {inner})").repeat(100)
        );
        let (p, _, diagnostics) = compute(&format!("p {{ color: green; {nested} }}"));
        assert_eq!(p.color, GREEN, "{inner} deep nesting is invalid");
        assert_eq!(diagnostics, 1);
    }
    // The same inside `color-mix()` and as a gradient stop.
    let nested = format!(
        "color: color-mix(in srgb, {}red{}, blue)",
        "light-dark(".repeat(100),
        ", blue)".repeat(100)
    );
    let (p, _, diagnostics) = compute(&format!("p {{ color: green; {nested} }}"));
    assert_eq!(p.color, GREEN);
    assert_eq!(diagnostics, 1);
    // A valid colour with more tokens than the cap cannot be kept for the element, so the
    // whole `light-dark()` is invalid (never resolved for the light scheme alone). A full
    // `color-mix()` tree of depth 6 is valid but has 379 tokens.
    fn tree(depth: usize) -> String {
        if depth == 0 {
            "red".into()
        } else {
            let inner = tree(depth - 1);
            format!("color-mix(in srgb, {inner}, {inner})")
        }
    }
    let big = tree(6);
    for (light_arm, dark_arm) in [(big.as_str(), "blue"), ("blue", big.as_str())] {
        let decl = format!("color: light-dark({light_arm}, {dark_arm})");
        let (p, _, diagnostics) = compute(&format!("p {{ color: green; {decl} }}"));
        assert_eq!(p.color, GREEN);
        assert_eq!(diagnostics, 1);
    }
}

#[test]
fn supports_reports_both() {
    let width = |q: &str| {
        compute(&format!(
            "p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"
        ))
        .0
        .width
    };
    for q in [
        "(color-scheme: normal)",
        "(color-scheme: dark)",
        "(color-scheme: only light dark)",
        "(color-scheme: dark light only)",
        "(color: light-dark(red, blue))",
        "(color: color-mix(in srgb, light-dark(red, blue), green))",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q} is supported");
    }
    for q in [
        "(color-scheme: only)",
        "(color-scheme: auto)",
        "(color-scheme: dark normal)",
        "(color: light-dark(red))",
        "(color: light-dark(red, nope))",
        "(colour-scheme: dark)",
    ] {
        assert_eq!(
            width(q),
            LengthPercentageAuto::Px(1.0),
            "{q} is not supported"
        );
    }
}

#[test]
fn scheme_and_currentcolor_are_local_to_each_mixing_element() {
    let (parent, child, errors) = compute(
        "p {color: red; background-color:color-mix(in srgb, currentcolor, canvas)} span {color:blue; color-scheme: dark; background-color:inherit}",
    );
    assert_eq!(errors, 0);
    assert_eq!(parent.background_color, Color::rgb(255, 128, 128));
    assert_eq!(child.background_color, Color::rgb(9, 9, 137));
    let dark = p_style("color-scheme:dark; color:WindowText; background: Window");
    assert_eq!(dark.color, Color::rgb(255, 255, 255));
    assert_eq!(dark.background_color, Color::rgb(18, 18, 18));
    let nested = p_style("color:red; background:rgb(from rgb(from currentcolor b g r) r g b)");
    assert_eq!(nested.background_color, Color::rgb(0, 0, 255));
    assert_eq!(
        p_style("background:red; background:color-mix(in srgb,currentcolor,light-dark(red,bogus))")
            .background_color,
        Color::rgb(255, 0, 0)
    );
}

#[test]
fn mix_in_predefined_spaces_converts_both_operands() {
    for space in [
        "xyz",
        "xyz-d65",
        "xyz-d50",
        "display-p3",
        "display-p3-linear",
        "prophoto-rgb",
        "rec2020",
        "a98-rgb",
    ] {
        let c = p_style(&format!(
            "color: #246; background-color: color-mix(in {space}, CurrentColor 30%, #246)"
        ));
        assert_eq!(c.background_color, Color::rgb(34, 68, 102), "{space}");
    }
    let c = p_style("color:color-mix(in xyz, black, white)").color;
    assert_eq!(c, Color::rgb(188, 188, 188));
}
