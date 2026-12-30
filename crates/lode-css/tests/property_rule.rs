//! `@property` (CSS Properties and Values API 1, §2 and §3): registration, initial values,
//! inheritance, typed computed values and robustness, through the public API.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// html > body > div > p; returns the styles of (div, p) for `css` (author sheet).
fn dp(css: &str) -> (ComputedStyle, ComputedStyle) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[]);
    let p = el(&mut d, div, "p", &[]);
    let s = parse_stylesheet(css, Origin::Author);
    let styled = compute_styles(&d, &[&s]);
    (
        styled.get(div).unwrap().clone(),
        styled.get(p).unwrap().clone(),
    )
}

fn w(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Px(v)
}

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn reg(name: &str, syntax: &str, inherits: bool, initial: &str) -> String {
    format!(
        "@property {name} {{ syntax: '{syntax}'; inherits: {inherits}; initial-value: {initial} }}"
    )
}

#[test]
fn unset_registered_property_takes_its_initial_value() {
    let css = format!(
        "{} div, p {{ width: var(--w) }}",
        reg("--w", "<length>", true, "30px")
    );
    let (d, p) = dp(&css);
    assert_eq!(d.width, w(30.0));
    assert_eq!(p.width, w(30.0));
    // The initial value is computed: 1in is 96px.
    let css = format!(
        "{} p {{ width: var(--w) }}",
        reg("--w", "<length>", true, "1in")
    );
    assert_eq!(dp(&css).1.width, w(96.0));
}

#[test]
fn unregistered_property_is_guaranteed_invalid_when_unset() {
    let (_, p) = dp("p { width: var(--w, 5px) }");
    assert_eq!(p.width, w(5.0));
}

#[test]
fn inherits_false_stops_inheritance() {
    let rule = |inherits| reg("--w", "<length>", inherits, "30px");
    let css = format!(
        "{} div {{ --w: 10px; width: var(--w) }} p {{ width: var(--w) }}",
        rule(false)
    );
    let (d, p) = dp(&css);
    assert_eq!(d.width, w(10.0));
    assert_eq!(p.width, w(30.0), "the child gets the initial value");
    let css = format!(
        "{} div {{ --w: 10px; width: var(--w) }} p {{ width: var(--w) }}",
        rule(true)
    );
    assert_eq!(dp(&css).1.width, w(10.0));
    // Unregistered: inherited.
    let (_, p) = dp("div { --w: 10px } p { width: var(--w) }");
    assert_eq!(p.width, w(10.0));
}

#[test]
fn non_inheriting_property_can_be_inherited_explicitly() {
    let css = format!(
        "{} div {{ --w: 10px }} p {{ --w: inherit; width: var(--w) }}",
        reg("--w", "<length>", false, "30px")
    );
    assert_eq!(dp(&css).1.width, w(10.0));
    let css = format!(
        "{} div {{ --w: 10px }} p {{ --w: initial; width: var(--w) }}",
        reg("--w", "<length>", true, "30px")
    );
    assert_eq!(dp(&css).1.width, w(30.0));
    let css = format!(
        "{} div {{ --w: 10px }} p {{ --w: unset; width: var(--w) }}",
        reg("--w", "<length>", false, "30px")
    );
    assert_eq!(dp(&css).1.width, w(30.0));
}

#[test]
fn invalid_value_becomes_initial_or_inherits() {
    // Non-inheriting: the initial value.
    let css = format!(
        "{} div {{ --w: 10px }} p {{ --w: red; width: var(--w) }}",
        reg("--w", "<length>", false, "30px")
    );
    assert_eq!(dp(&css).1.width, w(30.0));
    // Inheriting: the parent's value.
    let css = format!(
        "{} div {{ --w: 10px }} p {{ --w: red; width: var(--w) }}",
        reg("--w", "<length>", true, "30px")
    );
    assert_eq!(dp(&css).1.width, w(10.0));
    // Inheriting, nothing to inherit: the initial value.
    let css = format!(
        "{} p {{ --w: 50%; width: var(--w) }}",
        reg("--w", "<length>", true, "30px")
    );
    assert_eq!(dp(&css).1.width, w(30.0));
    // The invalid declaration wins the cascade: an earlier valid one does not come back.
    let css = format!(
        "{} p {{ --w: 5px; --w: 5; width: var(--w) }}",
        reg("--w", "<length>", false, "30px")
    );
    assert_eq!(dp(&css).1.width, w(30.0));
}

#[test]
fn lengths_are_absolutized_before_inheritance() {
    let css = "div { font-size: 20px; --w: 2em } p { font-size: 10px; width: var(--w) }";
    // Unregistered: the child substitutes 2em against its own font size.
    assert_eq!(dp(css).1.width, w(20.0));
    let css = format!("{} {css}", reg("--w", "<length>", true, "0px"));
    let (d, p) = dp(&css);
    assert_eq!(p.width, w(40.0), "inherits the parent's computed 40px");
    assert_eq!(d.font_size, 20.0);
}

#[test]
fn em_uses_the_font_size_declared_on_the_same_element() {
    let css = format!(
        "{} div {{ font-size: 20px; --w: 2em; width: var(--w) }}",
        reg("--w", "<length>", true, "0px")
    );
    assert_eq!(dp(&css).0.width, w(40.0));
    let css = format!(
        "{} :root {{ font-size: 10px }} div {{ --w: 3rem; width: var(--w) }}",
        reg("--w", "<length>", true, "0px")
    );
    assert_eq!(dp(&css).0.width, w(30.0));
    let css = format!(
        "{} div {{ font-size: 10px; --w: calc(1em + 4px); width: var(--w) }}",
        reg("--w", "<length>", true, "0px")
    );
    assert_eq!(dp(&css).0.width, w(14.0));
}

#[test]
fn values_substituted_from_other_variables_are_typed() {
    let css = format!(
        "{} {} div {{ font-size: 10px; --a: 2em; --b: var(--a); width: var(--b) }}",
        reg("--a", "<length>", true, "0px"),
        reg("--b", "<length>", true, "0px"),
    );
    assert_eq!(dp(&css).0.width, w(20.0));
    // A substituted value that does not match is invalid at computed-value time.
    let css = format!(
        "{} div {{ --a: 3; --b: var(--a); width: var(--b) }}",
        reg("--b", "<length>", true, "7px"),
    );
    assert_eq!(dp(&css).0.width, w(7.0));
    // A missing reference without a fallback is invalid too; a fallback is typed.
    let css = format!(
        "{} div {{ --b: var(--none, 1in); width: var(--b) }}",
        reg("--b", "<length>", true, "7px"),
    );
    assert_eq!(dp(&css).0.width, w(96.0));
    let css = format!(
        "{} div {{ --b: var(--none); width: var(--b) }}",
        reg("--b", "<length>", true, "7px"),
    );
    assert_eq!(dp(&css).0.width, w(7.0));
}

#[test]
fn cycles_make_a_registered_property_invalid() {
    let css = format!(
        "{} {} div {{ --a: var(--b); --b: var(--a); width: var(--a) }}",
        reg("--a", "<length>", false, "11px"),
        reg("--b", "<length>", false, "12px"),
    );
    assert_eq!(dp(&css).0.width, w(11.0));
}

#[test]
fn the_last_rule_wins_and_media_and_supports_count() {
    let css = format!(
        "{} {} p {{ width: var(--w) }}",
        reg("--w", "<length>", true, "1px"),
        reg("--w", "<length>", true, "2px")
    );
    assert_eq!(dp(&css).1.width, w(2.0));
    // Across sheets, in document order.
    let a = parse_stylesheet(&reg("--w", "<length>", true, "1px"), Origin::Author);
    let b = parse_stylesheet(
        &format!(
            "{} p {{ width: var(--w) }}",
            reg("--w", "<length>", true, "3px")
        ),
        Origin::Author,
    );
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    assert_eq!(compute_styles(&d, &[&a, &b]).get(p).unwrap().width, w(3.0));
    assert_eq!(compute_styles(&d, &[&b, &a]).get(p).unwrap().width, w(1.0));
    // `@media` (default viewport is 800 x 600) and `@supports`.
    let css = format!(
        "{} @media (min-width: 500px) {{ {} }} p {{ width: var(--w) }}",
        reg("--w", "<length>", true, "1px"),
        reg("--w", "<length>", true, "4px")
    );
    assert_eq!(dp(&css).1.width, w(4.0));
    let css = format!(
        "{} @media (min-width: 5000px) {{ {} }} p {{ width: var(--w) }}",
        reg("--w", "<length>", true, "1px"),
        reg("--w", "<length>", true, "4px")
    );
    assert_eq!(dp(&css).1.width, w(1.0));
    let css = format!(
        "@supports (display: block) {{ {} }} p {{ width: var(--w) }}",
        reg("--w", "<length>", true, "5px")
    );
    assert_eq!(dp(&css).1.width, w(5.0));
    let css = format!(
        "@supports (foo: bar) {{ {} }} p {{ width: var(--w, 9px) }}",
        reg("--w", "<length>", true, "5px")
    );
    assert_eq!(dp(&css).1.width, w(9.0));
}

#[test]
fn invalid_rules_register_nothing() {
    let bad = [
        // No syntax, no inherits, no initial-value for a typed syntax.
        "@property --w { inherits: true; initial-value: 5px }",
        "@property --w { syntax: '<length>'; initial-value: 5px }",
        "@property --w { syntax: '<length>'; inherits: true }",
        // Not a custom property name.
        "@property w { syntax: '<length>'; inherits: true; initial-value: 5px }",
        "@property --w, --v { syntax: '<length>'; inherits: true; initial-value: 5px }",
        // Not computationally independent.
        "@property --w { syntax: '<length>'; inherits: true; initial-value: 2em }",
        "@property --w { syntax: '<length>'; inherits: true; initial-value: var(--x) }",
        "@property --w { syntax: '<length>'; inherits: true; initial-value: 50% }",
        // Does not match the syntax.
        "@property --w { syntax: '<length>'; inherits: true; initial-value: red }",
        // Unsupported syntax strings are rejected, not ignored.
        "@property --w { syntax: '<foo>'; inherits: true; initial-value: 5px }",
        "@property --w { syntax: 'auto auto'; inherits: true; initial-value: auto }",
        "@property --w { syntax: 'inherit | auto'; inherits: true; initial-value: auto }",
        "@property --w { syntax: 'auto |'; inherits: true; initial-value: auto }",
        "@property --w { syntax: <length>; inherits: true; initial-value: 5px }",
        "@property --w { syntax: '<length>'; inherits: yes; initial-value: 5px }",
    ];
    for rule in bad {
        let s = parse_stylesheet(rule, Origin::Author);
        assert_eq!(s.property_rule_count(), 0, "{rule}");
        assert!(!s.diagnostics().is_empty(), "{rule}");
        let (_, p) = dp(&format!("{rule} p {{ --w: 8px; width: var(--w, 6px) }}"));
        // Unregistered behaviour: the untyped value is substituted.
        assert_eq!(p.width, w(8.0), "{rule}");
        let (_, p) = dp(&format!("{rule} p {{ width: var(--w, 6px) }}"));
        assert_eq!(p.width, w(6.0), "{rule}");
    }
}

#[test]
fn universal_syntax() {
    let css = "@property --u { syntax: '*'; inherits: false } \
               p { width: var(--u, 6px) }";
    let s = parse_stylesheet(css, Origin::Author);
    assert_eq!(s.property_rule_count(), 1);
    assert_eq!(
        dp(css).1.width,
        w(6.0),
        "no initial-value: guaranteed-invalid"
    );
    let css = "@property --u { syntax: '*'; inherits: false; initial-value: 9px } \
               div { --u: 3px } p { width: var(--u) }";
    assert_eq!(dp(css).1.width, w(9.0));
    // Universal values are not typed: em stays em.
    let css = "@property --u { syntax: '*'; inherits: true } \
               div { font-size: 20px; --u: 2em } p { font-size: 10px; width: var(--u) }";
    assert_eq!(dp(css).1.width, w(20.0));
}

#[test]
fn colour_number_and_other_types() {
    let css = format!(
        "{} p {{ color: var(--c) }}",
        reg("--c", "<color>", true, "red")
    );
    assert_eq!(dp(&css).1.color, RED);
    let css = format!(
        "{} div {{ --c: rgb(0 0 255) }} p {{ color: var(--c) }}",
        reg("--c", "<color>", true, "red")
    );
    assert_eq!(dp(&css).1.color, BLUE);
    // A length is not a colour.
    let css = format!(
        "{} p {{ --c: 5px; color: var(--c) }}",
        reg("--c", "<color>", true, "red")
    );
    assert_eq!(dp(&css).1.color, RED);
    // Alternatives and lists.
    let css = format!(
        "{} p {{ --x: 3px 4px; padding: var(--x) }}",
        reg("--x", "<length>+ | <color>", true, "0px")
    );
    let p = dp(&css).1;
    assert_eq!(p.padding.top, LengthPercentage::Px(3.0));
    assert_eq!(p.padding.right, LengthPercentage::Px(4.0));
    let css = format!(
        "{} p {{ --x: 3px 4px; padding: var(--x) }}",
        reg("--x", "<length>#", true, "1px")
    );
    assert_eq!(
        dp(&css).1.padding.top,
        LengthPercentage::Px(1.0),
        "space list is not a # list"
    );
    let css = format!(
        "{} p {{ --x: 25%; width: var(--x) }}",
        reg("--x", "<length-percentage>", true, "1px")
    );
    assert_eq!(dp(&css).1.width, LengthPercentageAuto::Percent(25.0));
    let css = format!(
        "{} p {{ --x: 0.5turn; --y: 2; --z: foo; width: calc(var(--y) * 1px) }}",
        reg("--y", "<integer>", true, "1")
    );
    assert_eq!(dp(&css).1.width, w(2.0));
    let css = format!(
        "{} p {{ --y: 2.5; width: calc(var(--y) * 1px) }}",
        reg("--y", "<integer>", true, "1")
    );
    assert_eq!(dp(&css).1.width, w(1.0));
}

#[test]
fn keyword_syntax_components() {
    // A keyword alternative validates the initial value and declared values.
    let css = format!(
        "{} div {{ width: var(--w) }} p {{ --w: 10px; width: var(--w) }}",
        reg("--w", "auto | <length>", false, "auto")
    );
    let (d, p) = dp(&css);
    assert_eq!(d.width, LengthPercentageAuto::Auto);
    assert_eq!(p.width, w(10.0));
    // Keywords are matched ASCII case-insensitively and compute to the lowercase keyword.
    let css = format!(
        "{} p {{ --w: AUTO; width: var(--w) }}",
        reg("--w", "auto | <length>", false, "10px")
    );
    assert_eq!(dp(&css).1.width, LengthPercentageAuto::Auto);
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let s = parse_stylesheet(&css, Origin::Author);
    assert_eq!(
        compute_styles(&d, &[&s])
            .custom_property(p, "--w")
            .as_deref(),
        Some("auto")
    );
    // The initial value's case does not matter either.
    let css = format!(
        "{} p {{ width: var(--w) }}",
        reg("--w", "none | auto", true, "AUTO")
    );
    assert_eq!(dp(&css).1.width, LengthPercentageAuto::Auto);
    // A value that matches no alternative is invalid at computed-value time.
    let css = format!(
        "{} div {{ --w: 12px }} p {{ --w: 10%; width: var(--w) }}",
        reg("--w", "auto | <length>", true, "5px")
    );
    assert_eq!(
        dp(&css).1.width,
        w(12.0),
        "inherits the parent's valid value"
    );
    let css = format!(
        "{} p {{ --w: red; width: var(--w) }}",
        reg("--w", "none | auto", true, "none")
    );
    assert_eq!(
        dp(&css).1.width,
        LengthPercentageAuto::Auto,
        "none means auto width"
    );
    // Alternative selection and var() substitution work through the keyword component.
    let css = format!(
        "{} {} div {{ --k: AUTO }} p {{ --w: var(--k); width: var(--w) }}",
        reg("--w", "auto | <length>", true, "5px"),
        reg("--k", "<custom-ident>", true, "x"),
    );
    assert_eq!(dp(&css).1.width, LengthPercentageAuto::Auto);
    let css = format!(
        "{} p {{ --w: 1in; width: var(--w) }}",
        reg("--w", "auto | <length>", true, "auto")
    );
    assert_eq!(dp(&css).1.width, w(96.0));
}

#[test]
fn keyword_list_syntax_components() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let value = |syntax: &str, initial: &str, declared: &str| {
        let css = format!(
            "{} p {{ --x: {declared} }}",
            reg("--x", syntax, true, initial)
        );
        let s = parse_stylesheet(&css, Origin::Author);
        compute_styles(&d, &[&s]).custom_property(p, "--x")
    };
    assert_eq!(value("foo+", "foo", "FOO foo").as_deref(), Some("foo foo"));
    assert_eq!(
        value("foo#", "foo", "FOO, foo").as_deref(),
        Some("foo, foo")
    );
    assert_eq!(
        value("foo+", "foo", "foo, foo").as_deref(),
        Some("foo"),
        "a comma list is not a space list; falls back to the initial value"
    );
    assert_eq!(value("foo#", "foo", "foo foo").as_deref(), Some("foo"));
    // A keyword can be one alternative among typed ones, with a list multiplier.
    assert_eq!(
        value("none | <length>#", "none", "1px, 2em").as_deref(),
        Some("1px, 32px")
    );
    assert_eq!(
        value("none | <length>#", "none", "none").as_deref(),
        Some("none")
    );
}

#[test]
fn string_time_and_resolution_syntax_components() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let run = |css: &str, name: &str| {
        let s = parse_stylesheet(css, Origin::Author);
        let styled = compute_styles(&d, &[&s]);
        styled.custom_property(p, name)
    };
    let s_rule = reg("--s", "<string>", true, "\"init\"");
    let t_rule = reg("--t", "<time>", true, "1s");
    let r_rule = reg("--r", "<resolution>", true, "2x");
    let css = format!(
        "{s_rule}{t_rule}{r_rule} p {{ --s: 'a b'; --t: 500ms; --r: 96dpi; \
         transition-duration: var(--t) }}"
    );
    assert_eq!(run(&css, "--s").as_deref(), Some("\"a b\""));
    assert_eq!(run(&css, "--t").as_deref(), Some("0.5s"));
    assert_eq!(run(&css, "--r").as_deref(), Some("1dppx"));
    let s = parse_stylesheet(&css, Origin::Author);
    let styled = compute_styles(&d, &[&s]);
    assert_eq!(
        computed_property_text(styled.get(p).unwrap(), "transition-duration").as_deref(),
        Some("0.5s")
    );
    // Values that do not match fall back to the initial value.
    let css = format!("{s_rule}{t_rule}{r_rule} p {{ --s: oops; --t: 1deg; --r: 2px }}");
    assert_eq!(run(&css, "--s").as_deref(), Some("\"init\""));
    assert_eq!(run(&css, "--t").as_deref(), Some("1s"));
    assert_eq!(run(&css, "--r").as_deref(), Some("2dppx"));
    // Math functions compute to canonical tokens.
    let css =
        format!("{s_rule}{t_rule}{r_rule} p {{ --t: calc(1s + 250ms); --r: min(2x, 96dpi) }}");
    assert_eq!(run(&css, "--t").as_deref(), Some("1.25s"));
    assert_eq!(run(&css, "--r").as_deref(), Some("1dppx"));
    // Lists of strings.
    let css = format!(
        "{} p {{ --l: 'a' 'b' }}",
        reg("--l", "<string>+", true, "\"x\"")
    );
    assert_eq!(run(&css, "--l").as_deref(), Some("\"a\" \"b\""));
    // Errors are rejected in rules and in script registrations.
    for src in [
        "@property --a { syntax: '<string>'; inherits: true; initial-value: x }",
        "@property --a { syntax: '<time>'; inherits: true; initial-value: 1em }",
        "@property --a { syntax: '<time>'; inherits: true; initial-value: calc(1s + 1em) }",
        "@property --a { syntax: '<resolution>'; inherits: true; initial-value: 0x }",
        "@property --a { syntax: '<resolution>'; inherits: true; initial-value: 2px }",
    ] {
        assert_eq!(
            parse_stylesheet(src, Origin::Author).property_rule_count(),
            0,
            "{src}"
        );
    }
    for (syntax, initial) in [
        ("<string>", Some("x")),
        ("<time>", Some("1em")),
        ("<time>", Some("calc(1s + 1em)")),
        ("<resolution>", Some("0x")),
        ("<resolution>", Some("2px")),
    ] {
        assert_eq!(
            register_property("--a", syntax, true, initial),
            Err(RegistrationError::InitialValue),
            "{syntax} {initial:?}"
        );
    }
    for (syntax, initial, computed) in [
        ("<string>", "\"hello\"", "\"hello\""),
        ("<time>", "500ms", "0.5s"),
        ("<resolution>", "96dpi", "1dppx"),
        ("<time>+", "1s 500ms", "1s 0.5s"),
        ("<resolution>#", "1x, 2x", "1dppx, 2dppx"),
    ] {
        let r = register_property("--a", syntax, true, Some(initial)).unwrap();
        assert_eq!(r.syntax, syntax);
        assert!(r.initial_value.is_some());
        let css = format!("{} p {{ --got: var(--a) }}", r.source);
        assert_eq!(
            run(&css, "--got").as_deref(),
            Some(computed),
            "{syntax} {initial}"
        );
    }
}

/// The widths and font sizes are Chromium's (archive.org sizes its menu this way).
#[test]
fn em_is_the_elements_own_font_size_when_that_uses_var() {
    let pre = format!(
        "{}{} body {{ font-size: 10px }} div {{ width: var(--u) }}",
        reg("--u", "<length>", true, "1px"),
        reg("--w", "<length>", true, "1px")
    );
    for (decls, size, width) in [
        ("font-size: var(--n, 20px); --u: 1em", 20., 20.),
        (
            "--k: 30px; font: var(--k)/1 serif; --u: calc(1em / 2)",
            30.,
            15.,
        ),
        ("--k: 2em; font-size: var(--k); --u: 1em", 20., 20.),
        ("font-size: var(--w); --w: 25px; --u: 2em", 25., 50.),
        ("font-size: var(--n); --u: 3em", 10., 30.),
    ] {
        let s = dp(&format!("{pre} div {{ {decls} }}")).0;
        assert_eq!((s.font_size, s.width), (size, w(width)), "{decls}");
    }
    // A font size that depends on its own `em` is invalid: the parent's.
    let s = dp(&format!("{pre} div {{ font-size: var(--w); --w: 2em }}")).0;
    assert_eq!(s.font_size, 10.);
}

#[test]
fn robustness() {
    // More rules than the cap: the surplus is dropped with a diagnostic.
    let mut css = String::new();
    for i in 0..MAX_PROPERTY_RULES + 50 {
        css.push_str(&reg(&format!("--p{i}"), "<length>", true, "1px"));
    }
    let s = parse_stylesheet(&css, Origin::Author);
    assert_eq!(s.property_rule_count(), MAX_PROPERTY_RULES);
    assert!(s.diagnostics().iter().any(|d| d.contains("@property")));
    // A syntax string over the cap.
    let long = "<length> | ".repeat(MAX_SYNTAX_BYTES);
    let s = parse_stylesheet(
        &format!(
            "@property --w {{ syntax: '{long}<length>'; inherits: true; initial-value: 1px }}"
        ),
        Origin::Author,
    );
    assert_eq!(s.property_rule_count(), 0);
    // Junk after the name, unterminated blocks and missing blocks do not panic.
    for src in [
        "@property",
        "@property --w",
        "@property --w;",
        "@property --w {",
        "@property --w { syntax: '<length>",
        "@property --w { syntax: ; inherits: ; initial-value: }",
        "@property --w { syntax: '<length>'; inherits: true; initial-value: calc( }",
        "@property --w { syntax: '*'; inherits: true; initial-value: { } }",
        "@property --w { syntax: 'auto |'; inherits: true; initial-value: auto }",
        "@property --w { syntax: 'auto auto'; inherits: true; initial-value: auto }",
        "@property --w { syntax: 'initial'; inherits: true; initial-value: initial }",
        "@property --w { syntax: 'auto+'; inherits: true; initial-value: }",
        "@property --w { syntax: '\\'; inherits: true; initial-value: auto }",
    ] {
        let s = parse_stylesheet(src, Origin::Author);
        let _ = dp(&format!("{src} p {{ width: var(--w, 1px) }}"));
        let _ = s.property_rule_count();
    }
    // Many keyword alternatives up to the byte cap are accepted and matched linearly.
    let many = format!("{}auto", "auto | ".repeat(30));
    assert!(many.len() <= MAX_SYNTAX_BYTES);
    let s = parse_stylesheet(
        &format!("@property --k {{ syntax: '{many}'; inherits: true; initial-value: auto }}"),
        Origin::Author,
    );
    assert_eq!(s.property_rule_count(), 1);
    let over = format!("{}auto", "auto | ".repeat(38));
    assert!(over.len() > MAX_SYNTAX_BYTES);
    let s = parse_stylesheet(
        &format!("@property --k {{ syntax: '{over}'; inherits: true; initial-value: auto }}"),
        Origin::Author,
    );
    assert_eq!(s.property_rule_count(), 0, "over the byte cap");
}

// ---- CSS.registerProperty() descriptor validation (CSS Properties and Values API 1 §4) ----

#[test]
fn register_property_validates_and_builds_an_at_property_rule() {
    let r = register_property("--w", "<length>", false, Some("5px")).unwrap();
    assert_eq!(r.name, "--w");
    assert_eq!(r.syntax, "<length>");
    assert!(!r.inherits);
    let css = format!("{} div, p {{ width: var(--w) }}", r.source);
    let (d, p) = dp(&css);
    assert_eq!(d.width, w(5.0));
    assert_eq!(p.width, w(5.0));
    // The initial value is computed like @property: 1in is 96px.
    let r = register_property("--w", "<length>", true, Some("1in")).unwrap();
    assert_eq!(
        dp(&format!("{} p {{ width: var(--w) }}", r.source)).1.width,
        w(96.0)
    );

    // Escaped names are custom properties, canonicalized.
    let r = register_property("--\\66 oo", "<color>", true, Some("red")).unwrap();
    assert_eq!(r.name, "--foo");
    assert_eq!(
        parse_stylesheet(&r.source, Origin::Author)
            .property_names()
            .collect::<Vec<_>>(),
        ["--foo"]
    );

    // Universal syntax needs no initial value and accepts arbitrary value tokens.
    let r = register_property("--any", "*", true, None).unwrap();
    assert_eq!(r.initial_value, None);
    let s = parse_stylesheet(&r.source, Origin::Author);
    assert_eq!(s.property_names().collect::<Vec<_>>(), ["--any"]);

    // A typed syntax may omit initialValue too: the initial value is the guaranteed-invalid
    // value (CSS Properties and Values API 1 §4, current draft), recorded by an internal
    // descriptor because an authored `@property` rule still requires `initial-value`.
    for (syn, bad) in [
        ("<length>", "red"),
        ("<color>", "5px"),
        ("<length-percentage>", "red"),
        ("auto | <length>", "red"),
        ("<length>+", "red"),
        ("<color>#", "5px"),
        ("<custom-ident>", "1px"),
    ] {
        let r = register_property("--typed", syn, false, None).unwrap();
        assert_eq!(r.initial_value, None, "{syn}");
        let s = parse_stylesheet(&r.source, Origin::Author);
        assert_eq!(s.property_names().collect::<Vec<_>>(), ["--typed"], "{syn}");
        // Unset or invalid values are guaranteed-invalid: var() uses its fallback.
        let (_, p) = dp(&format!("{} p {{ width: var(--typed, 6px) }}", r.source));
        assert_eq!(p.width, w(6.0), "{syn} unset");
        let (_, p) = dp(&format!(
            "{} p {{ --typed: {bad}; width: var(--typed, 6px) }}",
            r.source
        ));
        assert_eq!(p.width, w(6.0), "{syn} invalid {bad:?}");
    }
    let r = register_property("--typed", "<length>", false, None).unwrap();
    let (d, p) = dp(&format!(
        "{} div {{ --typed: 12px; width: var(--typed, 6px) }} p {{ width: var(--typed, 6px) }}",
        r.source
    ));
    assert_eq!(d.width, w(12.0));
    assert_eq!(
        p.width,
        w(6.0),
        "inherits: false resets to guaranteed-invalid"
    );
    let (_, p) = dp(&format!(
        "{} p {{ --typed: 12px; width: var(--typed, 6px) }}",
        r.source
    ));
    assert_eq!(p.width, w(12.0));
    // Strings (with a quote, a semicolon and a comment start), urls and escapes survive.
    for value in [
        "\"a;}\\/*\"",
        "url(a.png)",
        "red/*",
        "\\",
        "1e3px",
        "--a",
        "\\20 ",
        "a\\;b",
    ] {
        let r = register_property("--v", "*", true, Some(value)).unwrap();
        assert_eq!(
            parse_stylesheet(&r.source, Origin::Author).property_rule_count(),
            1,
            "{value:?}"
        );
    }

    // Keyword and list syntaxes round-trip through the canonical syntax string.
    for (syn, init) in [
        ("auto | <length>", "auto"),
        ("<length>+", "1px 2px"),
        ("<color>#", "red, blue"),
        (
            "<number> | <percentage> | <angle> | <integer> | <custom-ident>",
            "1",
        ),
    ] {
        let r = register_property("--k", syn, true, Some(init)).unwrap();
        assert_eq!(
            parse_stylesheet(&r.source, Origin::Author).property_rule_count(),
            1,
            "{syn}"
        );
    }
    let r = register_property("--k", "\\61 uto | none", true, Some("auto")).unwrap();
    assert_eq!(r.syntax, "auto | none");
    assert_eq!(
        parse_stylesheet(&r.source, Origin::Author).property_rule_count(),
        1
    );
}

#[test]
fn register_property_reports_each_invalid_descriptor() {
    for name in [
        "", "--", "w", "-w", " --w", "--w ", "--w x", "--w;", "--w{}", "--1",
    ] {
        let expected = if name == "--1" {
            Ok(())
        } else {
            Err(RegistrationError::Name)
        };
        assert_eq!(
            register_property(name, "<length>", true, Some("1px")).map(|_| ()),
            expected,
            "{name:?}"
        );
    }
    for syntax in ["", "<foo>", "<length", "<length> |", "auto auto", "\"x\""] {
        assert_eq!(
            register_property("--w", syntax, true, Some("1px")),
            Err(RegistrationError::Syntax),
            "{syntax:?}"
        );
    }
    // Syntax and name are still validated without an initial value.
    assert_eq!(
        register_property("--w", "<foo>", true, None),
        Err(RegistrationError::Syntax)
    );
    assert_eq!(
        register_property("w", "<length>", true, None),
        Err(RegistrationError::Name)
    );
    for initial in [
        "red",
        "1em",
        "var(--x)",
        "attr(data-w)",
        "1px !important",
        "1px;",
        "calc(1px + 1em)",
        "1px 2px",
        ")",
        "(",
        "1px !",
    ] {
        assert_eq!(
            register_property("--w", "<length>", true, Some(initial)),
            Err(RegistrationError::InitialValue),
            "{initial:?}"
        );
    }
    // Universal syntax still rejects substitution functions and malformed values.
    for initial in ["var(--x)", "1px !", "]", "url(a b)"] {
        assert_eq!(
            register_property("--u", "*", true, Some(initial)),
            Err(RegistrationError::InitialValue),
            "{initial:?}"
        );
    }
}

#[test]
fn register_property_caps_descriptor_sizes() {
    let long_name = format!("--{}", "a".repeat(MAX_PROPERTY_NAME_BYTES));
    assert!(long_name.len() > MAX_PROPERTY_NAME_BYTES);
    assert_eq!(
        register_property(&long_name, "<length>", true, Some("1px")),
        Err(RegistrationError::Name)
    );
    let long_syntax = format!("{}<length>", "<length> | ".repeat(30));
    assert!(long_syntax.len() > MAX_SYNTAX_BYTES);
    assert_eq!(
        register_property("--w", &long_syntax, true, Some("1px")),
        Err(RegistrationError::Syntax)
    );
    let many = vec!["a"; MAX_INITIAL_TOKENS + 1].join(" ");
    assert_eq!(
        register_property("--w", "*", true, Some(&many)),
        Err(RegistrationError::InitialValue)
    );
    let long = "a".repeat(MAX_INITIAL_BYTES + 1);
    assert_eq!(
        register_property("--w", "*", true, Some(&long)),
        Err(RegistrationError::InitialValue)
    );
}

#[test]
fn register_property_robustness() {
    let pieces = [
        "",
        "--",
        "a",
        " ",
        "\\",
        "\\0",
        "\\10ffff",
        "\\ffffff",
        "--x",
        "--\\7d",
        "\u{0}",
        "\u{1}",
        "\u{7f}",
        "\u{fffd}",
        "\u{10ffff}",
        "é",
        "😀",
        "\"",
        "'",
        "/*",
        "*/",
        ";",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        "!",
        ",",
        ":",
        "@",
        "#",
        "url(",
        "calc(",
        "\\a ",
        "1e309",
        "0.0",
        "-0",
        "+5",
        "a.png",
    ];
    for a in pieces {
        for b in pieces {
            let _ = register_property(a, b, a.len() % 2 == 0, Some(b));
            let _ = register_property(a, b, a.len() % 2 == 0, None);
            let _ = register_property(a, "*", true, Some(&format!("{a}{b}")));
            if let Ok(r) = register_property("--p", "*", false, Some(&format!("{a}{b}"))) {
                assert_eq!(
                    parse_stylesheet(&r.source, Origin::Author).property_rule_count(),
                    1,
                    "{a:?} {b:?}"
                );
            }
            if let Ok(r) = register_property("--p", b, false, None) {
                assert_eq!(
                    parse_stylesheet(&r.source, Origin::Author).property_rule_count(),
                    1,
                    "{b:?} without initialValue"
                );
            }
        }
    }
}

#[test]
fn property_registrations_summarizes_sheets_and_the_cap() {
    let sheet = parse_stylesheet(
        &format!(
            "{} {} {}",
            reg("--a", "<length>", true, "1px"),
            reg("--a", "<length>", true, "2px"),
            reg("--b", "<length>", true, "1px")
        ),
        Origin::Author,
    );
    let a = property_registrations([&sheet], "--a");
    assert!(a.registered);
    assert_eq!(a.count, 2);
    let c = property_registrations([&sheet], "--c");
    assert!(!c.registered);
    assert_eq!(c.count, 2);

    let mut css = String::new();
    for i in 0..MAX_PROPERTY_RULES {
        css.push_str(&reg(&format!("--p{i}"), "<length>", true, "1px"));
    }
    let full = parse_stylesheet(&css, Origin::Author);
    assert_eq!(full.property_rule_count(), MAX_PROPERTY_RULES);
    let over = parse_stylesheet(&reg("--z", "<length>", true, "1px"), Origin::Author);
    let s = property_registrations([&full, &over], "--z");
    assert!(!s.registered, "a rule past the registration cap is ignored");
    assert_eq!(s.count, lode_css::MAX_REGISTRATIONS);
    let s = property_registrations([&full, &over], "--p255");
    assert!(s.registered);
}

// ---- `calc()` in registered `<percentage>`, `<angle>`, `<integer>` and `<length-percentage>` ----

#[test]
fn calc_in_registered_types() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let computed = |css: String, name: &str| {
        let s = parse_stylesheet(&css, Origin::Author);
        let styled = compute_styles(&d, &[&s]);
        let style = styled.get(p).cloned().unwrap();
        (style, styled.custom_property(p, name))
    };

    // <percentage>: the initial value folds at registration, declared values at
    // computed-value time; a mixed length-percentage does not match.
    let rule = reg("--p", "<percentage>", true, "calc(40% + 10%)");
    let (style, value) = computed(format!("{rule} p {{ width: var(--p) }}"), "--p");
    assert_eq!(style.width, LengthPercentageAuto::Percent(50.0));
    assert_eq!(value.as_deref(), Some("50%"));
    let (style, value) = computed(
        format!("{rule} p {{ --p: calc(10% + 20%); width: var(--p) }}"),
        "--p",
    );
    assert_eq!(style.width, LengthPercentageAuto::Percent(30.0));
    assert_eq!(value.as_deref(), Some("30%"));
    let (style, value) = computed(
        format!("{rule} p {{ --p: calc(50% + 1px); width: var(--p) }}"),
        "--p",
    );
    assert_eq!(
        style.width,
        LengthPercentageAuto::Percent(50.0),
        "invalid for <percentage>: unset (the inherited initial value)"
    );
    assert_eq!(value.as_deref(), Some("50%"));
    // Mixed percentage math is valid for <length-percentage>.
    let (style, value) = computed(
        format!("{rule} p {{ --p: calc(10% + 1px); width: var(--p) }}"),
        "--p",
    );
    assert!(
        matches!(style.width, LengthPercentageAuto::Percent(50.0)),
        "still <percentage>"
    );
    assert_eq!(value.as_deref(), Some("50%"));

    // <angle>: canonical degrees, initial and declared.
    let rule = reg("--a", "<angle>", true, "calc(0.5turn)");
    let (_, value) = computed(format!("{rule} p {{ width: 1px }}"), "--a");
    assert_eq!(value.as_deref(), Some("180deg"));
    let (_, value) = computed(
        format!("{rule} p {{ --a: calc(30deg * 2 + 0.25turn) }}"),
        "--a",
    );
    assert_eq!(value.as_deref(), Some("150deg"));
    let (_, value) = computed(format!("{rule} p {{ --a: calc(30deg + 1px) }}"), "--a");
    assert_eq!(value.as_deref(), Some("180deg"), "invalid: unset");

    // <integer>: folded and rounded (ties toward +infinity).
    let rule = reg("--i", "<integer>", true, "calc(2 * 3 + 1)");
    let (_, value) = computed(format!("{rule} p {{ width: 1px }}"), "--i");
    assert_eq!(value.as_deref(), Some("7"));
    let (_, value) = computed(format!("{rule} p {{ --i: calc(2.5) }}"), "--i");
    assert_eq!(value.as_deref(), Some("3"));
    let (_, value) = computed(format!("{rule} p {{ --i: calc(-1.5) }}"), "--i");
    assert_eq!(value.as_deref(), Some("-1"));
    let (_, value) = computed(format!("{rule} p {{ --i: calc(1 + 2%) }}"), "--i");
    assert_eq!(value.as_deref(), Some("7"), "invalid: unset");
    // A canonical integer is usable in a calc().
    let rule = reg("--i", "<integer>", true, "3");
    let (style, _) = computed(
        format!("{rule} p {{ width: calc(var(--i) * 10px) }}"),
        "--i",
    );
    assert_eq!(style.width, w(30.0));

    // <length-percentage>: percentages and lengths combine in a canonical calc(), and
    // relative units resolve at computed-value time.
    let rule = reg("--lp", "<length-percentage>", false, "calc(1in + 50%)");
    let (_, value) = computed(format!("{rule} p {{ width: 1px }}"), "--lp");
    assert_eq!(value.as_deref(), Some("calc(50% + 96px)"));
    let (style, value) = computed(
        format!("{rule} p {{ font-size: 10px; --lp: calc(50% + 1em); width: var(--lp) }}"),
        "--lp",
    );
    assert_eq!(value.as_deref(), Some("calc(50% + 10px)"));
    match style.width {
        LengthPercentageAuto::Calc(c) => assert_eq!(c.resolve(100.0), 60.0),
        other => panic!("expected a calc, got {other:?}"),
    }
    // A relative initial value is not computationally independent; the rule is dropped.
    let bad = reg("--lp", "<length-percentage>", false, "calc(50% + 1em)");
    let s = parse_stylesheet(&bad, Origin::Author);
    assert_eq!(s.property_rule_count(), 0);
    assert!(!s.diagnostics().is_empty());
    // An absolute `<length-percentage>` initial value is accepted.
    let rule = reg("--lp", "<length-percentage>", true, "calc(40% + 20px)");
    let (style, value) = computed(format!("{rule} p {{ width: var(--lp) }}"), "--lp");
    assert_eq!(value.as_deref(), Some("calc(40% + 20px)"));
    match style.width {
        LengthPercentageAuto::Calc(c) => assert_eq!(c.resolve(100.0), 60.0),
        other => panic!("expected a calc, got {other:?}"),
    }
}

#[test]
fn calc_in_registered_values_robustness() {
    // Hostile and deeply nested math values in declared and initial positions.
    let deep = format!("{}1%{}", "calc(".repeat(100), ")".repeat(100));
    let long = format!("calc({})", vec!["1%"; 500].join(" + "));
    let mut css = String::new();
    for (i, v) in [
        "calc(",
        "calc(50% + )",
        "calc(10% / 0)",
        "calc(1e400% + 1%)",
        "min(50%, 100px)",
        "round(up, 50%, 1px)",
        deep.as_str(),
        long.as_str(),
    ]
    .iter()
    .enumerate()
    {
        for (j, (syn, init)) in [
            ("<percentage>", "0%"),
            ("<angle>", "0deg"),
            ("<integer>", "0"),
            ("<length-percentage>", "0%"),
        ]
        .iter()
        .enumerate()
        {
            css.push_str(&reg(&format!("--r{i}_{j}"), syn, false, init));
            css.push_str(&format!(
                " .x{i}_{j}{{--r{i}_{j}: {v}; width: var(--r{i}_{j}, 1px)}}"
            ));
        }
    }
    let _ = dp(&css);
}

#[test]
fn register_property_accepts_math_functions() {
    for (syn, init) in [
        ("<percentage>", "calc(10% + 5%)"),
        ("<angle>", "calc(0.5turn + 10deg)"),
        ("<integer>", "calc(2 * 3)"),
        ("<length-percentage>", "calc(50% + 10px)"),
        ("<length-percentage>", "min(50%, 100px)"),
        // Division by zero is an infinity, clamped to the percentage range.
        ("<length-percentage>", "calc(100% / 0)"),
    ] {
        let r = register_property("--x", syn, true, Some(init))
            .unwrap_or_else(|e| panic!("{syn} {init}: {e}"));
        assert_eq!(r.syntax, syn);
        assert_eq!(
            parse_stylesheet(&r.source, Origin::Author).property_rule_count(),
            1,
            "{syn} {init}"
        );
    }
    for (syn, init) in [
        ("<percentage>", "calc(10% + 1px)"),
        ("<percentage>", "calc(1 + 2)"),
        ("<angle>", "calc(10deg + 1px)"),
        ("<integer>", "calc(1em / 1px)"),
        ("<length-percentage>", "calc(50% + 1em)"),
    ] {
        assert_eq!(
            register_property("--x", syn, true, Some(init)),
            Err(RegistrationError::InitialValue),
            "{syn} {init}"
        );
    }
}

// ---- `@property` `<url>` syntax component ----

fn url_document() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    (d, p)
}

fn computed_url(
    doc: &Document,
    p: NodeId,
    css: &str,
    base: Option<&url::Url>,
    name: &str,
) -> Option<String> {
    let sheet = parse_stylesheet_with_base(css, Origin::Author, &[], base);
    compute_styles(doc, &[&sheet]).custom_property(p, name)
}

#[test]
fn url_syntax_component() {
    let (d, p) = url_document();
    let base = url::Url::parse("https://x.test/css/style.css").unwrap();
    let b = Some(&base);

    // The initial value is a computed absolute URL, serialized as a quoted url().
    let rule = reg("--u", "<url>", false, "url(pic.png)");
    let css = format!("{rule} p {{ width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/pic.png")"#)
    );
    // Without a base the URL stays as written, still canonicalized.
    assert_eq!(
        computed_url(&d, p, &css, None, "--u").as_deref(),
        Some(r#"url("pic.png")"#)
    );

    // A declared value resolves against the sheet's base too.
    let css = format!("{rule} p {{ --u: url(../img/a.png); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/img/a.png")"#)
    );
    let css = format!(r#"{rule} p {{ --u: url("https://cdn.test/x.png"); width: 1px }}"#);
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://cdn.test/x.png")"#)
    );
    // A quoted URL with a space is percent-encoded by resolution and serialized quoted.
    let css = format!(r#"{rule} p {{ --u: url("https://cdn.test/a b.png"); width: 1px }}"#);
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://cdn.test/a%20b.png")"#)
    );

    // var() substitution: an unregistered URL and another registered one are both typed.
    let css = format!("{rule} p {{ --a: url(../a.png); --u: var(--a); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/a.png")"#)
    );
    let reg_a = reg("--a", "<url>", true, "url(a.png)");
    let css = format!("{rule} {reg_a} p {{ --u: var(--a); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/a.png")"#)
    );
    // The computed canonical URL tokens substitute into another property's longhand.
    let css = format!("{rule} p {{ background-image: var(--u); width: 1px }}");
    let sheet = parse_stylesheet_with_base(&css, Origin::Author, &[], b);
    let styled = compute_styles(&d, &[&sheet]);
    assert_eq!(
        styled
            .get(p)
            .unwrap()
            .background_urls
            .iter()
            .map(|u| u.as_deref().map(str::to_string))
            .collect::<Vec<_>>(),
        vec![Some("https://x.test/css/pic.png".to_string())]
    );
    // A substituted value that is not a URL is invalid at computed-value time.
    let css = format!("{rule} p {{ --a: 10px; --u: var(--a); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/pic.png")"#)
    );

    // Invalid values (bad URL, modifiers, another type) are invalid at computed-value time and
    // behave as `unset`: the initial value for inherits:false, the parent's for inherits:true.
    for bad in [
        "red",
        "10px",
        "url(a b)",
        "url(\"a\" cross-origin)",
        "\"a.png\"",
        "linear-gradient(red, blue)",
    ] {
        let css = format!("{rule} p {{ --u: {bad}; width: 1px }}");
        assert_eq!(
            computed_url(&d, p, &css, b, "--u").as_deref(),
            Some(r#"url("https://x.test/css/pic.png")"#),
            "{bad}"
        );
    }
    let inheriting = reg("--u", "<url>", true, "url(init.png)");
    let css =
        format!("{inheriting} div {{ --u: url(parent.png) }} p {{ --u: url(a b); width: 1px }}");
    let (d2, p2) = {
        let mut d2 = Document::new();
        let root = d2.root();
        let html = el(&mut d2, root, "html", &[]);
        let body = el(&mut d2, html, "body", &[]);
        let div = el(&mut d2, body, "div", &[]);
        let p = el(&mut d2, div, "p", &[]);
        (d2, p)
    };
    assert_eq!(
        computed_url(&d2, p2, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/parent.png")"#)
    );

    // Alternatives and lists.
    let alt = reg("--u", "none | <url>", false, "none");
    let css = format!("{alt} p {{ --u: url(a.png); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/a.png")"#)
    );
    let css = format!("{alt} p {{ --u: NONE; width: 1px }}");
    assert_eq!(computed_url(&d, p, &css, b, "--u").as_deref(), Some("none"));
    let space = reg("--u", "<url>+", false, "url(a.png)");
    let css = format!("{space} p {{ --u: url(b.png) url(c.png); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/b.png") url("https://x.test/css/c.png")"#)
    );
    let comma = reg("--u", "<url>#", false, "url(a.png)");
    let css = format!("{comma} p {{ --u: url(b.png), url(c.png); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/b.png"), url("https://x.test/css/c.png")"#)
    );
    // A comma list with the wrong separator is invalid.
    let css = format!("{comma} p {{ --u: url(b.png) url(c.png); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/a.png")"#)
    );

    // The rule source of registerProperty() composes and round-trips with relative URLs,
    // resolved when the rule is parsed with the document base.
    let r = register_property("--u", "<url>", true, Some("url(a.png)")).unwrap();
    assert_eq!(r.syntax, "<url>");
    assert_eq!(
        computed_url(&d, p, &r.source, b, "--u").as_deref(),
        Some(r#"url("https://x.test/css/a.png")"#)
    );
    assert_eq!(
        register_property("--u", "<url>", true, Some("none")),
        Err(RegistrationError::InitialValue)
    );
    let r = register_property("--u", "<url>+", true, None).unwrap();
    assert_eq!(r.initial_value, None);
    assert_eq!(r.syntax, "<url>+");
}

#[test]
fn url_syntax_taint_is_invalid_at_computed_value_time() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[("data-u", "url(evil.png)")]);
    let base = url::Url::parse("https://x.test/").unwrap();
    let rule = reg("--u", "<url>", false, "url(init.png)");
    // A tainted attribute that produces a url token makes the declaration invalid at
    // computed-value time.
    let css = format!("{rule} p {{ --u: attr(data-u type(*)); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, Some(&base), "--u").as_deref(),
        Some(r#"url("https://x.test/init.png")"#)
    );
    // Taint follows through registered and unregistered custom properties.
    let css = format!("{rule} p {{ --s: attr(data-u type(*)); --u: var(--s); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, Some(&base), "--u").as_deref(),
        Some(r#"url("https://x.test/init.png")"#)
    );
}

#[test]
fn transform_syntax_components() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let run = |css: &str, name: &str| {
        let s = parse_stylesheet(css, Origin::Author);
        let styled = compute_styles(&d, &[&s]);
        styled.custom_property(p, name)
    };
    let t_rule = reg(
        "--t",
        "<transform-list>",
        true,
        "translate(1in, 10%) rotate(0.5turn)",
    );
    let f_rule = reg("--f", "<transform-function>", true, "scaleX(2)");
    // Initial values compute to canonical transform functions.
    assert_eq!(
        run(&t_rule, "--t").as_deref(),
        Some("translate(96px, 10%) rotate(180deg)")
    );
    assert_eq!(run(&f_rule, "--f").as_deref(), Some("scale(2, 1)"));
    // Declared relative lengths resolve against the element.
    let css = format!(
        "{t_rule}{f_rule} p {{ font-size: 10px; \
         --t: translate(1em, 2px) rotate(90deg); --f: scaleX(3) }}"
    );
    assert_eq!(
        run(&css, "--t").as_deref(),
        Some("translate(10px, 2px) rotate(90deg)")
    );
    assert_eq!(run(&css, "--f").as_deref(), Some("scale(3, 1)"));
    // A value that does not match falls back to the initial value.
    let css = format!("{t_rule}{f_rule} p {{ --t: none; --f: scaleX(2) scaleY(3) }}");
    assert_eq!(
        run(&css, "--t").as_deref(),
        Some("translate(96px, 10%) rotate(180deg)")
    );
    assert_eq!(run(&css, "--f").as_deref(), Some("scale(2, 1)"));
    // A registered transform list feeds the transform property through var().
    let css = format!(
        "{t_rule} p {{ font-size: 10px; --t: translate(1em, 2px) rotate(90deg); \
         transform: var(--t) }}"
    );
    let s = parse_stylesheet(&css, Origin::Author);
    let styled = compute_styles(&d, &[&s]);
    assert_eq!(
        styled.get(p).unwrap().transform,
        vec![
            TransformFunction::Translate(LengthPercentage::Px(10.0), LengthPercentage::Px(2.0)),
            TransformFunction::Rotate(90.0),
        ]
    );
    // `none` is a literal keyword alternative, not part of either component.
    let none_rule = reg("--n", "none | <transform-list>", true, "none");
    let css = format!("{none_rule} p {{ --n: none }}");
    assert_eq!(run(&css, "--n").as_deref(), Some("none"));
    let css = format!("{none_rule} p {{ --n: translateX(1px) }}");
    assert_eq!(run(&css, "--n").as_deref(), Some("translate(1px, 0px)"));
    // Multipliers.
    let plus = reg("--p", "<transform-function>+", true, "scale(2)");
    let css = format!("{plus} p {{ --p: scale(2) rotate(90deg) }}");
    assert_eq!(
        run(&css, "--p").as_deref(),
        Some("scale(2, 2) rotate(90deg)")
    );
    let hash = reg("--h", "<transform-function>#", true, "scale(2)");
    let css = format!("{hash} p {{ --h: scale(2), rotate(90deg) }}");
    assert_eq!(
        run(&css, "--h").as_deref(),
        Some("scale(2, 2), rotate(90deg)")
    );
    // Invalid rules: relative initial lengths, `none`, multiple functions in a single
    // function component, malformed functions.
    for src in [
        "@property --a { syntax: '<transform-function>'; inherits: true; initial-value: translate(1em) }",
        "@property --a { syntax: '<transform-list>'; inherits: true; initial-value: none }",
        "@property --a { syntax: '<transform-function>'; inherits: true; initial-value: scale(2) rotate(1deg) }",
        "@property --a { syntax: '<transform-list>'; inherits: true; initial-value: translate(1px, 2px, 3px) }",
        "@property --a { syntax: '<transform-list>'; inherits: true; initial-value: bogus(1) }",
    ] {
        assert_eq!(
            parse_stylesheet(src, Origin::Author).property_rule_count(),
            0,
            "{src}"
        );
    }
    // CSS.registerProperty() canonical syntax strings and source round-trip.
    for (syntax, initial, computed) in [
        (
            "<transform-function>",
            "translateX(10px)",
            "translate(10px, 0px)",
        ),
        (
            "<transform-list>",
            "translate(1in) rotate(0.25turn)",
            "translate(96px, 0px) rotate(90deg)",
        ),
    ] {
        let r = register_property("--a", syntax, true, Some(initial)).unwrap();
        assert_eq!(r.syntax, syntax);
        let css = format!("{} p {{ --got: var(--a) }}", r.source);
        assert_eq!(run(&css, "--got").as_deref(), Some(computed));
    }
    assert_eq!(
        register_property("--a", "<transform-function>", true, Some("translate(1em)")),
        Err(RegistrationError::InitialValue)
    );
    assert_eq!(
        register_property("--a", "<transform-list>", true, Some("none")),
        Err(RegistrationError::InitialValue)
    );
    assert_eq!(
        register_property(
            "--a",
            "<transform-list>",
            true,
            Some("scale(2) rotate(1deg)")
        )
        .unwrap()
        .syntax,
        "<transform-list>"
    );
}

#[test]
fn image_syntax_component() {
    let (d, p) = url_document();
    let base = url::Url::parse("https://x.test/css/style.css").unwrap();
    let b = Some(&base);
    let rule = reg(
        "--i",
        "<image>",
        false,
        "linear-gradient(to right, red, blue)",
    );
    // The initial gradient computes canonically.
    let css = format!("{rule} p {{ width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--i").as_deref(),
        Some("linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255))")
    );
    // ... and feeds another image property through var().
    let css = format!("{rule} p {{ background-image: var(--i); width: 1px }}");
    let sheet = parse_stylesheet_with_base(&css, Origin::Author, &[], b);
    let styled = compute_styles(&d, &[&sheet]);
    let style = styled.get(p).unwrap();
    assert_eq!(style.background_image.len(), 1);
    assert_eq!(
        computed_property_value(style, "background-image", None).as_deref(),
        Some("linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255))")
    );

    // Declared lengths resolve against the element; percentages and currentcolor stay.
    let css = format!(
        "{rule} p {{ font-size: 10px; \
         --i: radial-gradient(circle closest-side at 1em 20px, currentcolor, blue 50%) }}"
    );
    assert_eq!(
        computed_url(&d, p, &css, b, "--i").as_deref(),
        Some("radial-gradient(circle closest-side at 10px 20px, currentcolor, rgb(0, 0, 255) 50%)")
    );

    // A url() image resolves against the sheet base and keeps the quoted canonical form.
    let css = format!("{rule} p {{ --i: url(../img/a.png); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--i").as_deref(),
        Some(r#"url("https://x.test/img/a.png")"#)
    );
    let css =
        format!("{rule} p {{ --i: url(../img/a.png); background-image: var(--i); width: 1px }}");
    let sheet = parse_stylesheet_with_base(&css, Origin::Author, &[], b);
    let styled = compute_styles(&d, &[&sheet]);
    assert_eq!(
        styled
            .get(p)
            .unwrap()
            .background_urls
            .iter()
            .map(|u| u.as_deref().map(str::to_string))
            .collect::<Vec<_>>(),
        vec![Some("https://x.test/img/a.png".to_string())]
    );

    // image-set(): sheet-relative URLs (quoted and bare strings) resolve against the base,
    // resolutions are normalized to dppx and the value feeds an image property.
    let css =
        format!(r#"{rule} p {{ --i: image-set("pic.png" 2x, url(b.png) 96dpi); width: 1px }}"#);
    assert_eq!(
        computed_url(&d, p, &css, b, "--i").as_deref(),
        Some(
            r#"image-set(url("https://x.test/css/pic.png") 2x, url("https://x.test/css/b.png") 1x)"#
        )
    );
    let css = format!(
        "{rule} p {{ --i: image-set(\"pic.png\" 2x, url(b.png) 96dpi); \
         background-image: var(--i); width: 1px }}"
    );
    let sheet = parse_stylesheet_with_base(&css, Origin::Author, &[], b);
    let styled = compute_styles(&d, &[&sheet]);
    let style = styled.get(p).unwrap();
    assert_eq!(
        style.background_sets[0].as_ref().map(|s| s.options.len()),
        Some(2)
    );
    assert_eq!(
        style.background_urls[0].as_deref(),
        Some("https://x.test/css/b.png"),
        "the 1x candidate is chosen at device pixel ratio 1"
    );

    // `none` is a literal keyword alternative, not part of <image>; multipliers work.
    let none_rule = reg("--n", "none | <image>", false, "none");
    let css = format!("{none_rule} p {{ --n: none }}");
    assert_eq!(computed_url(&d, p, &css, b, "--n").as_deref(), Some("none"));
    let css = format!("{none_rule} p {{ --n: linear-gradient(red, blue) }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--n").as_deref(),
        Some("linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))")
    );
    let hash = reg("--h", "<image>#", false, "url(a.png)");
    let css = format!("{hash} p {{ --h: url(b.png), linear-gradient(red, blue) }}");
    assert_eq!(
        computed_url(&d, p, &css, None, "--h").as_deref(),
        Some(r#"url("b.png"), linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))"#)
    );
    // A value that does not match falls back to the initial value.
    let css = format!("{rule} p {{ --i: none }}");
    assert_eq!(
        computed_url(&d, p, &css, b, "--i").as_deref(),
        Some("linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255))")
    );

    // Invalid rules and values: relative initial lengths, none, unsupported image functions,
    // over the gradient-stop and image-set-option caps.
    let many_stops = format!("linear-gradient({})", vec!["red"; 257].join(", "));
    let many_options = format!(
        "image-set({})",
        (0..65)
            .map(|i| format!("url(a{i}.png) 1x"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for src in [
        "@property --a { syntax: '<image>'; inherits: true; initial-value: linear-gradient(red 1em, blue) }".to_string(),
        "@property --a { syntax: '<image>'; inherits: true; initial-value: none }".to_string(),
        "@property --a { syntax: '<image>'; inherits: true; initial-value: image(url(a.png)) }".to_string(),
        "@property --a { syntax: '<image>'; inherits: true; initial-value: cross-fade(url(a), url(b), 50%) }".to_string(),
        format!("@property --a {{ syntax: '<image>'; inherits: true; initial-value: {many_stops} }}"),
        format!("@property --a {{ syntax: '<image>'; inherits: true; initial-value: {many_options} }}"),
    ] {
        assert_eq!(
            parse_stylesheet(&src, Origin::Author).property_rule_count(),
            0,
            "{src}"
        );
    }

    // CSS.registerProperty() canonical syntax strings and source round-trip with a base.
    for (syntax, initial, computed) in [
        (
            "<image>",
            "linear-gradient(red, blue)",
            "linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))",
        ),
        (
            "<image>",
            "url(a.png)",
            r#"url("https://x.test/css/a.png")"#,
        ),
        (
            "<image>",
            r#"image-set("a.png" 2x)"#,
            r#"image-set(url("https://x.test/css/a.png") 2x)"#,
        ),
    ] {
        let r = register_property("--a", syntax, true, Some(initial)).unwrap();
        assert_eq!(r.syntax, syntax);
        let css = format!("{} p {{ --got: var(--a) }}", r.source);
        assert_eq!(
            computed_url(&d, p, &css, b, "--got").as_deref(),
            Some(computed)
        );
    }
    assert_eq!(
        register_property("--a", "<image>", true, Some("none")),
        Err(RegistrationError::InitialValue)
    );
    assert_eq!(
        register_property(
            "--a",
            "<image>",
            true,
            Some("linear-gradient(red 1em, blue)")
        ),
        Err(RegistrationError::InitialValue)
    );
    assert_eq!(
        register_property("--a", "<image>", true, Some("paint(x)")),
        Err(RegistrationError::InitialValue)
    );
}

#[test]
fn image_syntax_taint_is_invalid_at_computed_value_time() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(
        &mut d,
        body,
        "p",
        &[
            ("data-u", "url(evil.png)"),
            ("data-g", "linear-gradient(red, blue)"),
        ],
    );
    let base = url::Url::parse("https://x.test/").unwrap();
    let rule = reg("--i", "<image>", false, "url(init.png)");
    // A tainted attribute that produces a url token makes the declaration invalid at
    // computed-value time.
    let css = format!("{rule} p {{ --i: attr(data-u type(*)); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, Some(&base), "--i").as_deref(),
        Some(r#"url("https://x.test/init.png")"#)
    );
    // Taint follows through registered and unregistered custom properties.
    let css = format!("{rule} p {{ --s: attr(data-u type(*)); --i: var(--s); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, Some(&base), "--i").as_deref(),
        Some(r#"url("https://x.test/init.png")"#)
    );
    // A tainted URL inside image-set() is invalid too.
    let p_json = el(
        &mut d,
        body,
        "p",
        &[("data-s", "image-set(url(evil.png) 1x)")],
    );
    let css = format!("{rule} p[data-s] {{ --i: attr(data-s type(*)); width: 1px }}");
    assert_eq!(
        compute_styles(
            &d,
            &[&parse_stylesheet_with_base(
                &css,
                Origin::Author,
                &[],
                Some(&base)
            )]
        )
        .custom_property(p_json, "--i")
        .as_deref(),
        Some(r#"url("https://x.test/init.png")"#)
    );
    // A tainted gradient has no URL, so it stays valid.
    let css = format!("{rule} p {{ --i: attr(data-g type(*)); width: 1px }}");
    assert_eq!(
        computed_url(&d, p, &css, Some(&base), "--i").as_deref(),
        Some("linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))")
    );
}
