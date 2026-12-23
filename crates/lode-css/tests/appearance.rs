//! `accent-color`, `caret-color` (CSS Basic User Interface 4 §7.1 and §5.2.1) and `appearance`
//! (§7.2): parsing, the computed values (both colours inherited, `appearance` not), the UA
//! sheet's `appearance: auto` on form controls and `@supports`. `appearance: none` removes the
//! marks of the form controls in paint (see the `lodestone` pixel tests); `accent-color` and
//! `caret-color` are still not read: the accent stays blue and the caret uses the text colour.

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

#[test]
fn colors_parse_auto_and_every_colour() {
    // The initial value is `auto` (`None`).
    assert_eq!(p_style("color: red").accent_color, None);
    assert_eq!(p_style("color: red").caret_color, None);
    for (decl, expected) in [
        ("accent-color: auto", None),
        ("accent-color: red", Some(Color::rgb(255, 0, 0))),
        ("accent-color: #00ff00", Some(Color::rgb(0, 255, 0))),
        (
            "accent-color: rgb(0 0 255 / 50%)",
            Some(Color {
                r: 0,
                g: 0,
                b: 255,
                a: 128,
            }),
        ),
        (
            "accent-color: hsl(120 100% 50%)",
            Some(Color::rgb(0, 255, 0)),
        ),
    ] {
        assert_eq!(p_style(decl).accent_color, expected, "{decl}");
    }
    for (decl, expected) in [
        ("caret-color: auto", None),
        ("caret-color: red", Some(Color::rgb(255, 0, 0))),
        (
            "caret-color: color-mix(in srgb, red, blue)",
            Some(Color::rgb(128, 0, 128)),
        ),
    ] {
        assert_eq!(p_style(decl).caret_color, expected, "{decl}");
    }
    // Case-insensitive keyword.
    assert_eq!(p_style("accent-color: AUTO").accent_color, None);
}

#[test]
fn colors_reject_other_values() {
    for decl in [
        "accent-color: none",
        "accent-color: currentcolor red",
        "accent-color: red blue",
        "accent-color: 1px",
        "accent-color: ",
    ] {
        let (p, _, diagnostics) = compute(&format!("p {{ accent-color: red; {decl} }}"));
        assert_eq!(
            p.accent_color,
            Some(Color::rgb(255, 0, 0)),
            "{decl} is invalid"
        );
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
    for decl in [
        "caret-color: none",
        "caret-color: auto auto",
        "caret-color: red blue",
        "caret-color: 1px",
    ] {
        let (p, _, diagnostics) = compute(&format!("p {{ caret-color: red; {decl} }}"));
        assert_eq!(
            p.caret_color,
            Some(Color::rgb(255, 0, 0)),
            "{decl} is invalid"
        );
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
}

#[test]
fn colors_are_inherited() {
    let (p, span, _) = compute("p { accent-color: red; caret-color: green }");
    assert_eq!(p.accent_color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(p.caret_color, Some(Color::rgb(0, 128, 0)));
    assert_eq!(span.accent_color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(span.caret_color, Some(Color::rgb(0, 128, 0)));
    // `inherit` takes the parent's value and `initial` goes back to `auto`.
    let (_, span, _) = compute(
        "p { accent-color: red; caret-color: green } \
         span { accent-color: inherit; caret-color: initial }",
    );
    assert_eq!(span.accent_color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(span.caret_color, None);
    // An unspecified child keeps the parent's value, `auto` sets `auto` again.
    let (_, span, _) = compute(
        "p { accent-color: red; caret-color: green } \
         span { accent-color: auto; caret-color: auto }",
    );
    assert_eq!(span.accent_color, None);
    assert_eq!(span.caret_color, None);
}

#[test]
fn colors_resolve_against_the_own_colour() {
    // `currentcolor` is the element's own `color`, not its parent's.
    let (p, span, _) =
        compute("p { color: blue } span { color: green; accent-color: currentcolor }");
    assert_eq!(p.accent_color, None);
    assert_eq!(span.accent_color, Some(Color::rgb(0, 128, 0)));
    // A relative colour takes the same origin.
    let (_, span, _) = compute(
        "p { color: blue } span { color: rgb(10, 20, 30); caret-color: rgb(from currentcolor r g b) }",
    );
    assert_eq!(span.caret_color, Some(Color::rgb(10, 20, 30)));
    // `color: currentcolor` is the parent's `color` and the accent takes that.
    let (_, span, _) =
        compute("p { color: blue } span { color: currentcolor; accent-color: currentcolor }");
    assert_eq!(span.accent_color, Some(Color::rgb(0, 0, 255)));
    // Without a `color` of its own, the inherited `color` is the origin.
    let (_, span, _) = compute("p { color: red } span { caret-color: currentcolor }");
    assert_eq!(span.caret_color, Some(Color::rgb(255, 0, 0)));
}

#[test]
fn appearance_parses_none_auto_and_the_legacy_keywords() {
    assert_eq!(p_style("color: red").appearance, Appearance::None);
    assert_eq!(p_style("appearance: none").appearance, Appearance::None);
    assert_eq!(p_style("appearance: auto").appearance, Appearance::Auto);
    for (kw, expected) in [
        ("searchfield", CompatAppearance::Searchfield),
        ("textarea", CompatAppearance::Textarea),
        ("push-button", CompatAppearance::PushButton),
        ("square-button", CompatAppearance::SquareButton),
        ("menulist-button", CompatAppearance::MenulistButton),
        ("button", CompatAppearance::Button),
        ("textfield", CompatAppearance::Textfield),
        ("checkbox", CompatAppearance::Checkbox),
        ("radio", CompatAppearance::Radio),
        ("menulist", CompatAppearance::Menulist),
        ("listbox", CompatAppearance::Listbox),
        ("meter", CompatAppearance::Meter),
        ("progress-bar", CompatAppearance::ProgressBar),
        ("slider-horizontal", CompatAppearance::SliderHorizontal),
    ] {
        let a = p_style(&format!("appearance: {kw}")).appearance;
        assert_eq!(a, Appearance::Compat(expected), "appearance: {kw}");
        // Every legacy keyword keeps the user agent's appearance, like `auto`.
        assert!(a.draws_native(), "appearance: {kw}");
    }
    assert!(!Appearance::None.draws_native());
    assert!(Appearance::Auto.draws_native());
    // Case-insensitive keyword.
    assert_eq!(
        p_style("appearance: BUTTON").appearance,
        Appearance::Compat(CompatAppearance::Button)
    );
}

#[test]
fn appearance_rejects_other_values() {
    for decl in [
        "appearance: base",
        "appearance: base-select",
        "appearance: none none",
        "appearance: auto button",
        "appearance: button textfield",
        "appearance: 1px",
        "appearance: ",
    ] {
        let (p, _, diagnostics) = compute(&format!("p {{ appearance: button; {decl} }}"));
        assert_eq!(
            p.appearance,
            Appearance::Compat(CompatAppearance::Button),
            "{decl} is invalid"
        );
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
}

#[test]
fn appearance_is_not_inherited() {
    let (p, span, _) = compute("p { appearance: auto }");
    assert_eq!(p.appearance, Appearance::Auto);
    assert_eq!(span.appearance, Appearance::None);
    // `inherit` takes the parent's value.
    let (_, span, _) = compute("p { appearance: button } span { appearance: inherit }");
    assert_eq!(
        span.appearance,
        Appearance::Compat(CompatAppearance::Button)
    );
    // `initial` does not.
    let (_, span, _) = compute("p { appearance: auto } span { appearance: initial }");
    assert_eq!(span.appearance, Appearance::None);
}

#[test]
fn supports_reports_the_properties() {
    let width = |q: &str| {
        compute(&format!(
            "p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"
        ))
        .0
        .width
    };
    for q in [
        "(accent-color: auto)",
        "(accent-color: red)",
        "(caret-color: auto)",
        "(caret-color: #0f0)",
        "(appearance: none)",
        "(appearance: auto)",
        "(appearance: button)",
        "(appearance: menulist-button)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q} is supported");
    }
    // An unsupported value makes the condition false.
    for q in [
        "(accent-color: none)",
        "(accent-color: 1px)",
        "(caret-color: red blue)",
        "(appearance: base)",
        "(appearance: base-select)",
        "(appearance: auto none)",
        "(appearance: nope)",
    ] {
        assert_eq!(
            width(q),
            LengthPercentageAuto::Px(1.0),
            "{q} is not supported"
        );
    }
}

#[test]
fn appearance_parsers_are_bounded() {
    // Long, nested and odd values are rejected without panicking, one diagnostic each.
    let cases = [
        format!("p {{ appearance: {} }}", "button ".repeat(1000)),
        format!("p {{ accent-color: {} }}", "red ".repeat(1000)),
        format!("p {{ caret-color: {} }}", "rgb(".repeat(2000)),
        format!("p {{ appearance: {} }}", "calc(1px + 1px)".repeat(1000)),
        "p { appearance: \u{0} }".to_string(),
        "p { accent-color: \u{0} }".to_string(),
        // Huge and repeated values are not one colour or keyword.
        format!("p {{ caret-color: {} }}", "9".repeat(10_000)),
        format!("p {{ accent-color: {} }}", "rgb(1 2 3)".repeat(10_000)),
        format!("p {{ appearance: {}", "a".repeat(100_000)),
    ];
    for css in cases {
        let (p, _, diagnostics) = compute(&css);
        assert_eq!(p.appearance, Appearance::None, "{css:.60}");
        assert_eq!(p.accent_color, None, "{css:.60}");
        assert_eq!(p.caret_color, None, "{css:.60}");
        assert_eq!(diagnostics, 1, "{css:.60}");
    }
}

#[test]
fn var_substitutes_the_properties() {
    let (p, _, diagnostics) = compute("p { --a: button; appearance: var(--a) }");
    assert_eq!(p.appearance, Appearance::Compat(CompatAppearance::Button));
    assert_eq!(diagnostics, 0);
    let (p, _, diagnostics) = compute("p { --c: red; accent-color: var(--c) }");
    assert_eq!(p.accent_color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(diagnostics, 0);
    // An invalid substitution falls back to the initial value.
    let (p, _, _) = compute("p { --c: nope; caret-color: var(--c, auto) }");
    assert_eq!(p.caret_color, None);
}

#[test]
fn ua_sheet_sets_appearance_auto_on_controls() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let controls: &[(&str, &[(&str, &str)])] = &[
        ("input", &[]),
        ("input", &[("type", "checkbox")]),
        ("input", &[("type", "range")]),
        ("textarea", &[]),
        ("select", &[]),
        ("button", &[]),
        ("progress", &[]),
        ("meter", &[]),
    ];
    let nodes: Vec<_> = controls
        .iter()
        .map(|(name, attrs)| el(&mut d, body, name, attrs))
        .collect();
    let ua = user_agent_stylesheet();
    let st = compute_styles(&d, &[ua]);
    for (&n, (name, _)) in nodes.iter().zip(controls) {
        assert_eq!(
            st.get(n).unwrap().appearance,
            Appearance::Auto,
            "the UA sheet gives {name} its own appearance"
        );
    }
    let author = parse_stylesheet(
        "input, select, progress { appearance: none } \
         textarea { appearance: auto } button { appearance: button }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[ua, &author]);
    for (&n, (name, _)) in nodes.iter().zip(controls) {
        let want = match *name {
            "input" | "select" | "progress" => Appearance::None,
            "textarea" => Appearance::Auto,
            "button" => Appearance::Compat(CompatAppearance::Button),
            // An author rule that does not touch `meter` leaves the UA's `auto`.
            _ => Appearance::Auto,
        };
        assert_eq!(st.get(n).unwrap().appearance, want, "{name}");
    }
}

/// The corners of the user agent sheet go with the native look, as in Chromium.
#[test]
fn a_control_that_the_page_paints_has_no_round_corners() {
    let radius = |css: &str| {
        let mut d = Document::new();
        let root = d.root();
        let color = el(&mut d, root, "input", &[("type", "color")]);
        let sheet = parse_stylesheet(css, Origin::Author);
        let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
        computed_property_value(st.get(color).unwrap(), "border-radius", None).unwrap()
    };
    for native in ["", "color: red; padding: 5px", "appearance: button"] {
        assert_ne!(radius(&format!("input {{ {native} }}")), "0px", "{native}");
    }
    for painted in [
        "border: 0",
        "background: red",
        "background-image: none",
        "border-inline-color: red",
        "appearance: none",
    ] {
        assert_eq!(
            radius(&format!("input {{ {painted} }}")),
            "0px",
            "{painted}"
        );
    }
    let own = "input { border: 0; border-radius: 9px }";
    assert_eq!(radius(own), "9px");
}

/// A button takes `white-space` from what is around it, unlike the other text controls.
#[test]
fn a_button_inherits_white_space() {
    let mut d = Document::new();
    let root = d.root();
    let div = el(&mut d, root, "div", &[]);
    let button = el(&mut d, div, "button", &[]);
    let input = el(&mut d, div, "input", &[("type", "submit")]);
    let sheet = parse_stylesheet("div { white-space: nowrap }", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    let of = |n| computed_property_value(st.get(n).unwrap(), "white-space", None).unwrap();
    assert_eq!((of(button), of(input)), ("nowrap".into(), "pre".into()));
}
