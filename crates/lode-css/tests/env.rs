//! CSS Environment Variables (`env()`), through the public API: the user-agent variables, the
//! fallback, substitution inside `calc()` and `var()`, media query values, and the caps.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// `html > body > div`, the `div` carrying `style = decl`.
fn styled(decl: &str, css: &str, env: &Environment) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[("style", decl)]);
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles_with_environment(
        &d,
        &[&sheet],
        Viewport::default(),
        &ContainerSizes::new(),
        &NoFontMetrics,
        &Overrides::default(),
        env,
    );
    st.get(div).unwrap().clone()
}

fn env_all() -> Environment {
    Environment {
        safe_area_inset_top: 11.0,
        safe_area_inset_right: 12.0,
        safe_area_inset_bottom: 13.0,
        safe_area_inset_left: 14.0,
        safe_area_max_inset_top: 21.0,
        safe_area_max_inset_right: 22.0,
        safe_area_max_inset_bottom: 23.0,
        safe_area_max_inset_left: 24.0,
        scripting: false,
    }
}

fn width_px(decl: &str) -> f32 {
    match styled(decl, "", &Environment::default()).width {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("{decl}: expected px, got {other:?}"),
    }
}

fn width_px_with(decl: &str, env: &Environment) -> f32 {
    match styled(decl, "", env).width {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("{decl}: expected px, got {other:?}"),
    }
}

// ---------- the user-agent variables ----------

#[test]
fn each_safe_area_variable_substitutes_its_value() {
    let env = env_all();
    let cases = [
        ("safe-area-inset-top", 11.0),
        ("safe-area-inset-right", 12.0),
        ("safe-area-inset-bottom", 13.0),
        ("safe-area-inset-left", 14.0),
        ("safe-area-max-inset-top", 21.0),
        ("safe-area-max-inset-right", 22.0),
        ("safe-area-max-inset-bottom", 23.0),
        ("safe-area-max-inset-left", 24.0),
    ];
    for (name, expected) in cases {
        let decl = format!("width: env({name})");
        assert_eq!(width_px_with(&decl, &env), expected, "{name}");
        // The default environment is 0 for all of them.
        assert_eq!(width_px(&decl), 0.0, "{name} default");
    }
}

#[test]
fn names_are_case_insensitive_and_accept_whitespace() {
    let env = env_all();
    assert_eq!(
        width_px_with("width: env( SAFE-AREA-INSET-LEFT )", &env),
        14.0
    );
    assert_eq!(
        width_px_with("width: ENV(safe-area-max-inset-bottom)", &env),
        23.0
    );
}

#[test]
fn negative_and_non_finite_insets_count_as_zero() {
    let env = Environment {
        safe_area_inset_top: -5.0,
        safe_area_inset_right: f32::NAN,
        safe_area_inset_bottom: f32::INFINITY,
        safe_area_inset_left: 10.0,
        ..Environment::default()
    };
    assert_eq!(width_px_with("width: env(safe-area-inset-top)", &env), 0.0);
    assert_eq!(
        width_px_with("width: env(safe-area-inset-right)", &env),
        0.0
    );
    assert_eq!(
        width_px_with("width: env(safe-area-inset-bottom)", &env),
        0.0
    );
    assert_eq!(
        width_px_with("width: env(safe-area-inset-left)", &env),
        10.0
    );
}

// ---------- fallback ----------

#[test]
fn undefined_variables_use_the_fallback() {
    for name in [
        "titlebar-area-x",
        "titlebar-area-y",
        "titlebar-area-width",
        "titlebar-area-height",
        "keyboard-inset-top",
        "keyboard-inset-right",
        "keyboard-inset-bottom",
        "keyboard-inset-left",
        "keyboard-inset-width",
        "keyboard-inset-height",
        "no-such-variable",
    ] {
        let decl = format!("width: env({name}, 7px)");
        assert_eq!(width_px_with(&decl, &env_all()), 7.0, "{name}");
    }
}

#[test]
fn a_defined_variable_ignores_its_fallback() {
    let env = env_all();
    assert_eq!(
        width_px_with("width: env(safe-area-inset-left, 99px)", &env),
        14.0
    );
    // A malformed fallback does not matter while the variable is defined.
    assert_eq!(
        width_px_with("width: env(safe-area-inset-left, red)", &env),
        14.0
    );
}

#[test]
fn a_negative_fallback_is_invalid_for_a_length() {
    // `width` rejects negatives: the declaration is invalid at computed-value time (`auto`).
    assert!(matches!(
        styled(
            "width: env(titlebar-area-x, -5px)",
            "",
            &Environment::default()
        )
        .width,
        LengthPercentageAuto::Auto
    ));
    // Where a negative length is allowed it is kept.
    let s = styled(
        "margin-left: env(titlebar-area-x, -5px)",
        "",
        &Environment::default(),
    );
    assert_eq!(s.margin.left, LengthPercentageAuto::Px(-5.0));
}

#[test]
fn index_tokens_never_match_a_user_agent_variable() {
    let env = env_all();
    assert_eq!(
        width_px_with("width: env(safe-area-inset-top 1, 5px)", &env),
        5.0
    );
    assert_eq!(
        width_px_with("width: env(safe-area-inset-top 1 -2, 6px)", &env),
        6.0
    );
    // No fallback: invalid at computed-value time, so the initial value.
    assert!(matches!(
        styled("width: env(safe-area-inset-top 1)", "", &env).width,
        LengthPercentageAuto::Auto
    ));
}

#[test]
fn nesting_inside_fallbacks() {
    assert_eq!(
        width_px("width: env(titlebar-area-x, env(keyboard-inset-width, 9px))"),
        9.0
    );
    // The inner variable is defined: the outer fallback stops there.
    let env = env_all();
    assert_eq!(
        width_px_with(
            "width: env(titlebar-area-x, env(safe-area-inset-left, 9px))",
            &env
        ),
        14.0
    );
    // An empty or invalid fallback without a defined variable is invalid.
    assert!(matches!(
        styled("width: env(titlebar-area-x,)", "", &Environment::default()).width,
        LengthPercentageAuto::Auto
    ));
    assert!(matches!(
        styled(
            "width: env(titlebar-area-x, red)",
            "",
            &Environment::default()
        )
        .width,
        LengthPercentageAuto::Auto
    ));
}

#[test]
fn var_and_env_nest_in_each_other() {
    let env = env_all();
    // `var()` fallback holding `env()`.
    assert_eq!(
        width_px_with(
            "width: var(--unset, env(safe-area-inset-bottom, 1px))",
            &env
        ),
        13.0
    );
    // `env()` fallback holding `var()`.
    assert_eq!(
        width_px_with("--a: 8px; width: env(titlebar-area-x, var(--a))", &env),
        8.0
    );
    // A custom property whose value is `env()`.
    assert_eq!(
        width_px_with("--pad: env(safe-area-inset-right); width: var(--pad)", &env),
        12.0
    );
    // `env()` in a custom property used inside a shorthand.
    let s = styled(
        "--gap: env(safe-area-inset-left); margin: var(--gap) 1px",
        "",
        &env,
    );
    assert_eq!(s.margin.top, LengthPercentageAuto::Px(14.0));
    assert_eq!(s.margin.bottom, LengthPercentageAuto::Px(14.0));
    assert_eq!(s.margin.left, LengthPercentageAuto::Px(1.0));
    assert_eq!(s.margin.right, LengthPercentageAuto::Px(1.0));
}

#[test]
fn env_inside_calc() {
    let env = env_all();
    assert_eq!(
        width_px_with("width: calc(env(safe-area-inset-left) + 10px)", &env),
        24.0
    );
    assert_eq!(
        width_px_with(
            "width: calc(100px + env(safe-area-inset-top, 1px) + env(titlebar-area-x, 5px))",
            &env
        ),
        116.0
    );
    // Inside a custom property, then `calc()` over the variable.
    assert_eq!(
        width_px_with(
            "--w: calc(env(safe-area-inset-left) * 2); width: var(--w)",
            &env
        ),
        28.0
    );
    // In a shorthand: `margin: env(...) env(...)`.
    let s = styled(
        "margin: calc(env(safe-area-inset-top) + 1px) env(safe-area-inset-left, 2px)",
        "",
        &env,
    );
    assert_eq!(s.margin.top, LengthPercentageAuto::Px(12.0));
    assert_eq!(s.margin.right, LengthPercentageAuto::Px(14.0));
}

#[test]
fn env_works_for_non_length_properties_and_registered_properties() {
    let s = styled(
        "color: env(titlebar-area-x, red)",
        "",
        &Environment::default(),
    );
    assert_eq!(s.color, Color::rgb(255, 0, 0));
    // A registered `<length>` property: the substituted px value is its computed value.
    let css = "@property --pad { syntax: '<length>'; inherits: false; initial-value: 1px }";
    let env = env_all();
    assert_eq!(
        width_px_with("--pad: env(safe-area-inset-left); width: var(--pad)", &env),
        14.0
    );
    let s = styled("width: var(--pad)", css, &env);
    assert_eq!(s.width, LengthPercentageAuto::Px(1.0));
    // A registered property with `env()` that does not match its syntax is `unset`.
    let s = styled(
        "--pad: env(titlebar-area-x, red); width: var(--pad)",
        css,
        &env,
    );
    assert_eq!(s.width, LengthPercentageAuto::Px(1.0));
}

// ---------- media queries ----------

fn matches(query: &str, env: &Environment) -> bool {
    let vp = Viewport {
        width: 500.0,
        height: 400.0,
        device_pixel_ratio: 1.0,
    };
    MediaCondition::parse(query).matches_with_environment(vp, env)
}

#[test]
fn env_is_valid_in_media_query_values() {
    // The viewport is 500 x 400.
    let env = Environment {
        safe_area_inset_left: 600.0,
        safe_area_inset_top: 100.0,
        ..Environment::default()
    };
    let zero = Environment::default();
    // Defined variable: 600 in one environment, 0 in the other.
    assert!(!matches("(min-width: env(safe-area-inset-left))", &env));
    assert!(matches("(max-width: env(safe-area-inset-left))", &env));
    assert!(matches("(min-width: env(safe-area-inset-left))", &zero));
    assert!(!matches("(max-width: env(safe-area-inset-left))", &zero));
    // Range syntax.
    assert!(!matches("(width >= env(safe-area-inset-left))", &env));
    assert!(matches("(width <= env(safe-area-inset-left))", &env));
    assert!(matches("(300px < width < env(safe-area-inset-left))", &env));
    // A height feature.
    assert!(matches("(min-height: env(safe-area-inset-top))", &env));
    assert!(!matches("(max-height: env(safe-area-inset-top))", &env));
    // The default environment matches the default insets (0).
    assert!(matches("(min-width: env(safe-area-inset-top))", &zero));
}

#[test]
fn env_fallback_in_media_queries() {
    // Undefined variable: the fallback decides.
    let zero = Environment::default();
    assert!(matches("(min-width: env(titlebar-area-x, 100px))", &zero));
    assert!(!matches("(min-width: env(titlebar-area-x, 900px))", &zero));
    assert!(matches(
        "(min-width: env(titlebar-area-x, env(keyboard-inset-width, 100px)))",
        &zero
    ));
    // A defined variable ignores a fallback.
    let env = Environment {
        safe_area_inset_left: 900.0,
        ..Environment::default()
    };
    assert!(!matches(
        "(min-width: env(safe-area-inset-left, 100px))",
        &env
    ));
    // Undefined without a valid fallback, indices, empty fallback, negative fallback and
    // trailing tokens are invalid (the query does not match).
    assert!(!matches("(min-width: env(titlebar-area-x))", &zero));
    assert!(!matches("(min-width: env(safe-area-inset-left 1))", &zero));
    assert!(!matches("(min-width: env(titlebar-area-x,))", &zero));
    assert!(!matches("(min-width: env(titlebar-area-x, -5px))", &zero));
    assert!(!matches("(min-width: env(titlebar-area-x, red))", &zero));
    assert!(!matches(
        "(min-width: env(safe-area-inset-top, 100px) + 1px)",
        &zero
    ));
    assert!(matches(
        "(min-width: calc(env(safe-area-inset-top, 100px) + 10px))",
        &zero
    ));
    // Case-insensitive name and `media` type.
    assert!(matches(
        "screen and (min-width: ENV(safe-area-inset-left, 100px))",
        &zero
    ));
}

#[test]
fn env_in_at_media_blocks() {
    // The default viewport is 800 x 600.
    let css = "@media (min-width: env(safe-area-inset-left)) { div { height: 20px } }";
    let small = Environment {
        safe_area_inset_left: 600.0,
        ..Environment::default()
    };
    let s = styled("", css, &small);
    assert_eq!(s.height, LengthPercentageAuto::Px(20.0));
    let big = Environment {
        safe_area_inset_left: 900.0,
        ..Environment::default()
    };
    let s = styled("", css, &big);
    assert!(matches!(s.height, LengthPercentageAuto::Auto));
}

#[test]
fn env_in_a_media_gated_stylesheet() {
    let env = Environment {
        safe_area_inset_left: 900.0,
        ..Environment::default()
    };
    let gate = MediaCondition::parse("(max-width: env(safe-area-inset-left))");
    let sheet = parse_stylesheet_gated(
        "div { height: 20px }",
        Origin::Author,
        std::slice::from_ref(&gate),
    );
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[]);
    let st = compute_styles_with_environment(
        &d,
        &[&sheet],
        Viewport::default(),
        &ContainerSizes::new(),
        &NoFontMetrics,
        &Overrides::default(),
        &env,
    );
    assert_eq!(st.get(div).unwrap().height, LengthPercentageAuto::Px(20.0));
    assert!(gate.matches_with_environment(Viewport::default(), &env));
    assert!(!gate.matches(Viewport::default()));
}

// ---------- syntax, caps and robustness ----------

#[test]
fn malformed_env_is_invalid_at_parse_time() {
    for decl in [
        "width: env()",
        "width: env(1px)",
        "width: env(initial)",
        "width: env(inherit)",
        "width: env(default)",
        "width: env(revert-layer)",
        "width: env(safe-area-inset-top x)",
        "width: env(safe-area-inset-top 1.5)",
        "width: env(safe-area-inset-top 1px)",
        "width: env(safe-area-inset-top 1px, 2px)",
        "width: env(safe-area-inset-top) )",
        "width: env(safe-area-inset-top) ! x",
        "width: env(safe-area-inset-top; 2px)",
        "width: env(safe-area-inset-top \"x\")",
    ] {
        // The author declaration is dropped; the initial value (`auto`) stays.
        let s = styled(
            "width: 5px",
            &format!("div {{ {decl} }}"),
            &Environment::default(),
        );
        assert_eq!(s.width, LengthPercentageAuto::Px(5.0), "{decl}");
    }
}

#[test]
fn env_syntax_errors_in_style_attributes_and_unknown_properties() {
    // An unknown property with `env()` stays unsupported.
    let sheet = parse_stylesheet(
        "div { frobnicate: env(safe-area-inset-top) }",
        Origin::Author,
    );
    assert!(sheet.diagnostics().iter().any(|d| d.contains("frobnicate")));
    // The declaration is dropped, the next one still applies.
    let s = styled("width: env(); height: 3px", "", &Environment::default());
    assert!(matches!(s.width, LengthPercentageAuto::Auto));
    assert_eq!(s.height, LengthPercentageAuto::Px(3.0));
}

#[test]
fn nesting_depth_cap() {
    // `titlebar-area-x` is undefined, so every level uses its fallback.
    let ok = "env(titlebar-area-x, ".repeat(32) + "5px" + &")".repeat(32);
    assert_eq!(width_px(&format!("width: {ok}")), 5.0);
    let deep = "env(titlebar-area-x, ".repeat(33) + "5px" + &")".repeat(33);
    let s = styled(
        "width: 4px",
        &format!("div {{ width: {deep} }}"),
        &Environment::default(),
    );
    assert_eq!(s.width, LengthPercentageAuto::Px(4.0));
    // The cap is shared with `var()` fallbacks.
    let mixed = "var(--u, env(titlebar-area-x, ".repeat(17) + "5px" + &"))".repeat(17);
    let s = styled(
        "width: 4px",
        &format!("div {{ width: {mixed} }}"),
        &Environment::default(),
    );
    assert_eq!(s.width, LengthPercentageAuto::Px(4.0));
}

#[test]
fn adversarial_input_is_bounded() {
    // Unclosed and deeply nested blocks must not overflow the stack or hang.
    let deep = "width: env(safe-area-inset-top, ".to_string() + &"(".repeat(100_000);
    let s = styled(
        "width: 3px",
        &format!("div {{ {deep} }}"),
        &Environment::default(),
    );
    let _ = s.width;
    // Many `env()` calls in one value are capped by the substitution token cap or the budget:
    // the computed value stays finite and in range.
    let many = "width: calc(".to_string() + &"env(safe-area-inset-left) + ".repeat(2000) + "1px)";
    let s = styled(
        "width: 3px",
        &format!("div {{ {many} }}"),
        &Environment::default(),
    );
    match s.width {
        LengthPercentageAuto::Px(v) => assert!(v.is_finite()),
        LengthPercentageAuto::Auto => {}
        other => panic!("unexpected {other:?}"),
    }
    // Long fallbacks and many integer indices parse quickly.
    let long = "9".repeat(2000);
    let decl = format!("width: 3px; margin-left: env(safe-area-inset-top {long} 1, 2px)");
    let s = styled(&decl, "", &Environment::default());
    assert_eq!(s.margin.left, LengthPercentageAuto::Px(2.0));
}

#[test]
fn media_query_env_is_bounded() {
    // Deeply nested env() fallbacks in a media query are invalid, not a stack overflow.
    let deep = format!(
        "(min-width: {}5px{})",
        "env(titlebar-area-x, ".repeat(200),
        ")".repeat(200)
    );
    assert!(!matches(&deep, &Environment::default()));
    // A very long query is over the prelude token cap: never matches.
    let huge = format!("({}) and (min-width: 1px)", "a: b;".repeat(2000));
    assert!(!matches(&huge, &Environment::default()));
}

#[test]
fn media_math_reuses_the_query_when_insets_change() {
    let q =
        MediaCondition::parse("(width >= calc(env(missing, env(safe-area-inset-left)) + 20px))");
    let vp = Viewport {
        width: 500.0,
        height: 400.0,
        device_pixel_ratio: 1.0,
    };
    for (left, expected) in [(480.0, true), (481.0, false), (0.0, true)] {
        assert_eq!(
            q.matches_with_environment(
                vp,
                &Environment {
                    safe_area_inset_left: left,
                    ..Environment::default()
                }
            ),
            expected
        );
    }
    for bad in [
        "env(missing)",
        "env(missing, 1%)",
        "env(safe-area-inset-left 2)",
    ] {
        assert!(!matches(
            &format!("(min-width: calc({bad} + 1px))"),
            &Environment::default()
        ));
    }
}

#[test]
fn gated_page_and_font_rules_follow_the_same_insets() {
    let sheet = parse_stylesheet(
        "@media (min-width:env(safe-area-inset-left)){@page{margin:1cm}@font-face{font-family:Inset;src:url(face.woff2)}}",
        Origin::Author,
    );
    let vp = Viewport::default();
    let env = Environment {
        safe_area_inset_left: vp.width + 1.,
        ..Default::default()
    };
    assert_eq!(sheet.matching_page_rules(vp).len(), 1);
    assert_eq!(sheet.font_faces(vp).len(), 1);
    assert!(
        sheet
            .matching_page_rules_with_environment(vp, &env)
            .is_empty()
    );
    assert!(sheet.font_faces_with_environment(vp, &env).is_empty());
}
