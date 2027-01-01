//! `anchor-name`, `position-anchor` and `anchor-scope` (CSS Anchor Positioning 1 §3).

use std::sync::Arc;

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn page() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, body)
}

fn one(css: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("style", css)]);
    let s = parse_stylesheet("", Origin::Author);
    compute_styles(&d, &[user_agent_stylesheet(), &s])
        .get(n)
        .unwrap()
        .clone()
}

fn pair(parent_css: &str, child_css: &str) -> (ComputedStyle, ComputedStyle) {
    let (mut d, body) = page();
    let p = el(&mut d, body, "div", &[("style", parent_css)]);
    let c = el(&mut d, p, "span", &[("style", child_css)]);
    let s = parse_stylesheet("", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &s]);
    (st.get(p).unwrap().clone(), st.get(c).unwrap().clone())
}

fn names(v: &[Arc<str>]) -> Vec<String> {
    v.iter().map(|n| n.to_string()).collect()
}

fn anchor_names(css: &str) -> Vec<String> {
    names(&one(&format!("anchor-name: {css}")).anchor_name)
}

fn scope_names(scope: &AnchorScope) -> Vec<String> {
    match scope {
        AnchorScope::None => Vec::new(),
        AnchorScope::All => vec!["all".into()],
        AnchorScope::Names(v) => names(v),
    }
}

#[test]
fn defaults_are_none_and_auto() {
    let s = one("");
    assert!(s.anchor_name.is_empty());
    assert_eq!(s.position_anchor, None);
    assert_eq!(s.anchor_scope, AnchorScope::None);
}

#[test]
fn anchor_name_values() {
    assert!(anchor_names("none").is_empty());
    assert!(anchor_names("NONE").is_empty());
    assert_eq!(anchor_names("--a"), ["--a"]);
    assert_eq!(anchor_names("--a, --b"), ["--a", "--b"]);
    assert_eq!(anchor_names("--a,--b,--c"), ["--a", "--b", "--c"]);
    // Dashed idents are case-sensitive; duplicates are kept as written.
    assert_eq!(anchor_names("--A, --a"), ["--A", "--a"]);
    assert_eq!(anchor_names("--a, --b, --a"), ["--a", "--b", "--a"]);
    // Escapes are decoded and serialized again as an identifier.
    let s = one("anchor-name: --a\\ b");
    assert_eq!(names(&s.anchor_name), ["--a b"]);
    assert_eq!(
        computed_property_value(&s, "anchor-name", None).as_deref(),
        Some("--a\\ b")
    );
}

#[test]
fn anchor_name_invalid_values_are_ignored() {
    for bad in [
        "",
        "--",
        "a",
        "a, b",
        "--a, b",
        "--a,,--b",
        "--a,",
        ",--a",
        "--a --b",
        "none, --a",
        "--a, none",
        "none --a",
        "1",
        "1px",
        "\"--a\"",
        "--a, --b,",
        "--a, ,--b",
        "url(--a)",
        "(--a)",
    ] {
        let s = one(&format!("anchor-name: --keep; anchor-name: {bad}"));
        assert_eq!(names(&s.anchor_name), ["--keep"], "{bad}");
    }
}

#[test]
fn anchor_name_caps_are_enforced() {
    let list = |n: usize| {
        (0..n)
            .map(|i| format!("--n{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    assert_eq!(
        one(&format!("anchor-name: {}", list(MAX_ANCHOR_NAMES)))
            .anchor_name
            .len(),
        MAX_ANCHOR_NAMES
    );
    let s = one(&format!(
        "anchor-name: --keep; anchor-name: {}",
        list(MAX_ANCHOR_NAMES + 1)
    ));
    assert_eq!(names(&s.anchor_name), ["--keep"]);

    let name = |len: usize| format!("--{}", "a".repeat(len - 2));
    assert_eq!(
        one(&format!("anchor-name: {}", name(MAX_ANCHOR_NAME_BYTES)))
            .anchor_name
            .len(),
        1
    );
    let s = one(&format!(
        "anchor-name: --keep; anchor-name: {}",
        name(MAX_ANCHOR_NAME_BYTES + 1)
    ));
    assert_eq!(names(&s.anchor_name), ["--keep"]);
}

#[test]
fn position_anchor_values() {
    let pa = |v: &str| {
        one(&format!("position-anchor: {v}"))
            .position_anchor
            .map(|n| n.to_string())
    };
    assert_eq!(pa("auto"), None);
    assert_eq!(pa("AUTO"), None);
    assert_eq!(pa("--a"), Some("--a".into()));
    assert_eq!(pa("--A"), Some("--A".into()));
    let s = one("position-anchor: --a\\ b");
    assert_eq!(s.position_anchor.as_deref(), Some("--a b"));
    assert_eq!(
        computed_property_value(&s, "position-anchor", None).as_deref(),
        Some("--a\\ b")
    );
    for bad in [
        "", "--", "none", "a", "--a, --b", "--a --b", "auto --a", "--a auto", "\"--a\"", "1",
    ] {
        let s = one(&format!("position-anchor: --keep; position-anchor: {bad}"));
        assert_eq!(s.position_anchor.as_deref(), Some("--keep"), "{bad}");
    }
    assert!(
        one(&format!(
            "position-anchor: --{}",
            "a".repeat(MAX_ANCHOR_NAME_BYTES - 2)
        ))
        .position_anchor
        .is_some()
    );
    let s = one(&format!(
        "position-anchor: --keep; position-anchor: --{}",
        "a".repeat(MAX_ANCHOR_NAME_BYTES - 1)
    ));
    assert_eq!(s.position_anchor.as_deref(), Some("--keep"));
}

#[test]
fn anchor_scope_values() {
    let sc = |v: &str| scope_names(&one(&format!("anchor-scope: {v}")).anchor_scope);
    assert!(sc("none").is_empty());
    assert!(sc("NONE").is_empty());
    assert_eq!(one("anchor-scope: all").anchor_scope, AnchorScope::All);
    assert_eq!(sc("ALL"), ["all"]);
    assert_eq!(sc("--a"), ["--a"]);
    assert_eq!(sc("--a, --b"), ["--a", "--b"]);
    assert_eq!(sc("--a,--b"), ["--a", "--b"]);
    for bad in [
        "",
        "--",
        "auto",
        "none, --a",
        "all, --a",
        "--a, all",
        "--a --b",
        "--a,,--b",
        "--a,",
        ",--a",
        "1",
        "\"--a\"",
    ] {
        let s = one(&format!("anchor-scope: --keep; anchor-scope: {bad}"));
        assert_eq!(scope_names(&s.anchor_scope), ["--keep"], "{bad}");
    }
}

#[test]
fn anchor_scope_caps_are_enforced() {
    let list = |n: usize| {
        (0..n)
            .map(|i| format!("--n{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let s = one(&format!("anchor-scope: {}", list(MAX_ANCHOR_NAMES)));
    assert_eq!(
        match s.anchor_scope {
            AnchorScope::Names(v) => v.len(),
            _ => 0,
        },
        MAX_ANCHOR_NAMES
    );
    let s = one(&format!(
        "anchor-scope: --keep; anchor-scope: {}",
        list(MAX_ANCHOR_NAMES + 1)
    ));
    assert_eq!(scope_names(&s.anchor_scope), ["--keep"]);
    let s = one(&format!(
        "anchor-scope: --{}",
        "a".repeat(MAX_ANCHOR_NAME_BYTES - 2)
    ));
    assert!(matches!(s.anchor_scope, AnchorScope::Names(ref v) if v.len() == 1));
    let s = one(&format!(
        "anchor-scope: --keep; anchor-scope: --{}",
        "a".repeat(MAX_ANCHOR_NAME_BYTES - 1)
    ));
    assert_eq!(scope_names(&s.anchor_scope), ["--keep"]);
}

#[test]
fn the_properties_are_not_inherited() {
    for (prop, value) in [
        ("anchor-name", "--a"),
        ("position-anchor", "--a"),
        ("anchor-scope", "all"),
    ] {
        let (_, c) = pair(&format!("{prop}: {value}"), "");
        match prop {
            "anchor-name" => assert!(c.anchor_name.is_empty(), "{prop}"),
            "position-anchor" => assert_eq!(c.position_anchor, None, "{prop}"),
            _ => assert_eq!(c.anchor_scope, AnchorScope::None, "{prop}"),
        }
        let (_, c) = pair(&format!("{prop}: {value}"), &format!("{prop}: inherit"));
        match prop {
            "anchor-name" => assert_eq!(names(&c.anchor_name), ["--a"]),
            "position-anchor" => assert_eq!(c.position_anchor.as_deref(), Some("--a")),
            _ => assert_eq!(c.anchor_scope, AnchorScope::All),
        }
        let (_, c) = pair(&format!("{prop}: {value}"), &format!("{prop}: initial"));
        match prop {
            "anchor-name" => assert!(c.anchor_name.is_empty()),
            "position-anchor" => assert_eq!(c.position_anchor, None),
            _ => assert_eq!(c.anchor_scope, AnchorScope::None),
        }
        let (_, c) = pair(&format!("{prop}: {value}"), &format!("{prop}: unset"));
        match prop {
            "anchor-name" => assert!(c.anchor_name.is_empty()),
            "position-anchor" => assert_eq!(c.position_anchor, None),
            _ => assert_eq!(c.anchor_scope, AnchorScope::None),
        }
    }
}

#[test]
fn computed_values_serialize() {
    let s = one("anchor-name: --a, --b; position-anchor: --target; anchor-scope: --a, --b");
    assert_eq!(
        computed_property_value(&s, "anchor-name", None).as_deref(),
        Some("--a, --b")
    );
    assert_eq!(
        computed_property_value(&s, "position-anchor", None).as_deref(),
        Some("--target")
    );
    assert_eq!(
        computed_property_value(&s, "anchor-scope", None).as_deref(),
        Some("--a, --b")
    );
    let s = one("");
    assert_eq!(
        computed_property_value(&s, "anchor-name", None).as_deref(),
        Some("none")
    );
    assert_eq!(
        computed_property_value(&s, "position-anchor", None).as_deref(),
        Some("auto")
    );
    assert_eq!(
        computed_property_value(&s, "anchor-scope", None).as_deref(),
        Some("none")
    );
    let s = one("anchor-scope: all");
    assert_eq!(
        computed_property_value(&s, "anchor-scope", None).as_deref(),
        Some("all")
    );
}

#[test]
fn var_substitution_parses_the_values() {
    let s =
        one("--n: --a; anchor-name: var(--n); position-anchor: var(--n); anchor-scope: var(--n)");
    assert_eq!(names(&s.anchor_name), ["--a"]);
    assert_eq!(s.position_anchor.as_deref(), Some("--a"));
    assert_eq!(scope_names(&s.anchor_scope), ["--a"]);
    let s = one(
        "--list: --a, --b; anchor-name: var(--list); anchor-scope: var(--list); \
         position-anchor: var(--list)",
    );
    assert_eq!(names(&s.anchor_name), ["--a", "--b"]);
    assert_eq!(scope_names(&s.anchor_scope), ["--a", "--b"]);
    assert_eq!(s.position_anchor, None);
    // A substitution that is invalid at computed-value time computes to the initial value,
    // overriding the earlier declaration (CSS Variables 1 §3).
    let s = one("--bad: a; anchor-name: --keep; anchor-name: var(--bad)");
    assert!(s.anchor_name.is_empty());
    let s = one("--bad: --a, --b; position-anchor: --keep; position-anchor: var(--bad)");
    assert_eq!(s.position_anchor, None);
    let s = one("--bad: auto; anchor-scope: --keep; anchor-scope: var(--bad)");
    assert_eq!(s.anchor_scope, AnchorScope::None);
}

#[test]
fn anchor_parsers_are_bounded() {
    let keep = "anchor-name: --keep; position-anchor: --keep; anchor-scope: --keep; ";
    let cases = [
        format!("{keep}anchor-name: {}", "--n, ".repeat(10_000)),
        format!("{keep}anchor-name: --{}", "a".repeat(100_000)),
        format!("{keep}anchor-name: {}", "(".repeat(100_000)),
        format!("{keep}anchor-name: --a,{}", "--b".repeat(10_000)),
        format!("{keep}anchor-scope: {}", "all, ".repeat(10_000)),
        format!("{keep}position-anchor: --{}", "a".repeat(100_000)),
        format!("{keep}position-anchor: \u{0}"),
    ];
    for css in cases {
        let s = one(&css);
        assert_eq!(names(&s.anchor_name), ["--keep"], "{:.60}", css);
        assert_eq!(s.position_anchor.as_deref(), Some("--keep"), "{:.60}", css);
        assert_eq!(scope_names(&s.anchor_scope), ["--keep"], "{:.60}", css);
    }
}

// ---------- anchor() in the inset properties (CSS Anchor Positioning 1 §3.1) ----------

fn anchor_of(
    v: &LengthPercentageAuto,
) -> (Option<String>, AnchorSide, Option<LengthPercentageAuto>) {
    match v {
        LengthPercentageAuto::Anchor(a) => (
            a.name.as_ref().map(|n| n.to_string()),
            a.side,
            a.fallback.clone(),
        ),
        other => panic!("expected an anchor(), got {other:?}"),
    }
}

fn name_of(v: &LengthPercentageAuto) -> Option<String> {
    anchor_of(v).0
}

#[test]
fn anchor_function_parses_the_sides_and_fallback() {
    let top = |css: &str| anchor_of(&one(&format!("top: {css}")).inset.top);
    let (name, side, fallback) = top("anchor(--a bottom)");
    assert_eq!(
        (name.as_deref(), side, fallback),
        (Some("--a"), AnchorSide::Bottom, None)
    );
    // Omitted name: the default anchor element (`position-anchor`) is used.
    let (name, side, _) = top("anchor(bottom)");
    assert_eq!((name, side), (None, AnchorSide::Bottom));
    let (name, side, _) = top("anchor(30%)");
    assert_eq!((name, side), (None, AnchorSide::Percent(30.0)));
    // The logical sides, `inside` and `outside`.
    for (kw, side) in [
        ("inside", AnchorSide::Inside),
        ("outside", AnchorSide::Outside),
        ("start", AnchorSide::Start),
        ("end", AnchorSide::End),
        ("self-start", AnchorSide::SelfStart),
        ("self-end", AnchorSide::SelfEnd),
    ] {
        assert_eq!(top(&format!("anchor(--a {kw})")).1, side);
        assert_eq!(top(&format!("anchor({kw} --a)")).1, side);
        assert_eq!(top(&format!("anchor({kw})")).1, side);
    }
    // Either order of the two components, and the physical sides.
    for (kw, side) in [
        ("top", AnchorSide::Top),
        ("right", AnchorSide::Right),
        ("bottom", AnchorSide::Bottom),
        ("left", AnchorSide::Left),
        ("center", AnchorSide::Center),
    ] {
        assert_eq!(top(&format!("anchor(--a {kw})")).1, side);
        assert_eq!(top(&format!("anchor({kw} --a)")).1, side);
    }
    // Case-insensitive function name and keywords; dashed idents stay case-sensitive.
    let (name, side, _) = top("ANCHOR(--A LEFT)");
    assert_eq!((name.as_deref(), side), (Some("--A"), AnchorSide::Left));
    // A percentage between the start and end sides.
    let (_, side, _) = top("anchor(--a 30%)");
    assert_eq!(side, AnchorSide::Percent(30.0));
    // Fallbacks: length, percentage and calc.
    let (_, _, fallback) = top("anchor(--a bottom, 10px)");
    assert_eq!(fallback, Some(LengthPercentageAuto::Px(10.0)));
    let (_, _, fallback) = top("anchor(--a bottom, 25%)");
    assert_eq!(fallback, Some(LengthPercentageAuto::Percent(25.0)));
    let (_, _, fallback) = top("anchor(--a bottom, calc(10px + 5%))");
    assert!(
        matches!(fallback, Some(LengthPercentageAuto::Calc(_))),
        "{fallback:?}"
    );
    let (_, _, fallback) = top("anchor(--a bottom, -10px)");
    assert_eq!(fallback, Some(LengthPercentageAuto::Px(-10.0)));
    // Escaped name.
    let (name, _, _) = top("anchor(--a\\ b top)");
    assert_eq!(name.as_deref(), Some("--a b"));
}

#[test]
fn anchor_function_works_in_all_inset_properties_and_inset() {
    let s = one("top: anchor(--a bottom); right: anchor(--a left); \
                 bottom: anchor(--a top); left: anchor(--a right)");
    assert_eq!(anchor_of(&s.inset.top).1, AnchorSide::Bottom);
    assert_eq!(anchor_of(&s.inset.right).1, AnchorSide::Left);
    assert_eq!(anchor_of(&s.inset.bottom).1, AnchorSide::Top);
    assert_eq!(anchor_of(&s.inset.left).1, AnchorSide::Right);
    // The `inset` shorthand expands to the four sides.
    let s = one("inset: anchor(--a top) 5px anchor(--b bottom)");
    assert_eq!(name_of(&s.inset.top).as_deref(), Some("--a"));
    assert_eq!(s.inset.right, LengthPercentageAuto::Px(5.0));
    assert_eq!(name_of(&s.inset.bottom).as_deref(), Some("--b"));
    assert_eq!(s.inset.left, LengthPercentageAuto::Px(5.0));
    let s = one("inset: anchor(--a 40%, 2px)");
    assert_eq!(anchor_of(&s.inset.top).1, AnchorSide::Percent(40.0));
    assert_eq!(anchor_of(&s.inset.left).1, AnchorSide::Percent(40.0));
}

#[test]
fn anchor_function_invalid_values_are_ignored() {
    for bad in [
        "",
        "anchor()",
        "anchor(--a)",
        "anchor(--a --b)",
        "anchor(--a top left)",
        "anchor(--a top, )",
        "anchor(, 10px)",
        "anchor(--a top, auto)",
        "anchor(--a top, --b)",
        "anchor(--a top, anchor(--b))",
        "anchor(--a top, anchor(foo top))",
        "anchor(--a top, 10px, 5px)",
        "anchor(auto)",
        "anchor(-- top)",
        "anchor(a top)",
        "anchor(1 top)",
        "anchor(\"--a\" top)",
        "anchor(--a top) extra",
        "anchor(--a top extra)",
        "anchor(--a 10% 20%)",
        "anchor(block-start)",
    ] {
        let s = one(&format!("top: 3px; top: {bad}"));
        assert_eq!(s.inset.top, LengthPercentageAuto::Px(3.0), "{bad}");
    }
    // `anchor()` is only valid in the inset properties.
    for decl in [
        "width: anchor(--a top)",
        "height: anchor(--a left)",
        "min-width: anchor(--a top)",
        "margin-top: anchor(--a top)",
        "padding-top: anchor(--a top)",
        "scroll-padding-top: anchor(--a top)",
        "flex-basis: anchor(--a top)",
    ] {
        let s = one(&format!("{decl}; top: anchor(--b bottom)"));
        // The inset declaration itself still parses (the invalid one is ignored, or
        // computes to its initial value).
        assert_eq!(name_of(&s.inset.top).as_deref(), Some("--b"), "{decl}");
    }
    assert_eq!(
        one("width: anchor(--a top)").width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        one("margin-top: anchor(--a top)").margin.top,
        LengthPercentageAuto::Px(0.0)
    );
    assert_eq!(
        one("scroll-padding-top: anchor(--a top)")
            .scroll_padding
            .top,
        LengthPercentageAuto::Auto
    );
}

#[test]
fn anchor_function_computes_and_serializes() {
    let s = one("top: anchor(--a bottom); left: anchor(--b 25%, 10%); \
                 right: anchor(--c right, 5%)");
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("anchor(--a bottom)")
    );
    assert_eq!(
        computed_property_value(&s, "left", None).as_deref(),
        Some("anchor(--b 25%, 10%)")
    );
    assert_eq!(
        computed_property_value(&s, "right", None).as_deref(),
        Some("anchor(--c right, 5%)")
    );
    // Escaped name serializes as an identifier.
    let s = one("top: anchor(--a\\ b center)");
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("anchor(--a\\ b center)")
    );
    // An omitted name and the logical sides serialize as written.
    let s = one("top: anchor(inside, 10px); left: anchor(start); bottom: anchor(20%)");
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("anchor(inside, 10px)")
    );
    assert_eq!(
        computed_property_value(&s, "left", None).as_deref(),
        Some("anchor(start)")
    );
    assert_eq!(
        computed_property_value(&s, "bottom", None).as_deref(),
        Some("anchor(20%)")
    );
    let s = one("");
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("auto")
    );
}

#[test]
fn anchor_function_is_kept_in_transitions_and_var_substitution() {
    let s = one("--t: anchor(--a bottom, 10px); top: var(--t)");
    let (name, side, fallback) = anchor_of(&s.inset.top);
    assert_eq!((name.as_deref(), side), (Some("--a"), AnchorSide::Bottom));
    assert_eq!(fallback, Some(LengthPercentageAuto::Px(10.0)));
    // Invalid after substitution is invalid at computed-value time: initial value.
    let s = one("--bad: anchor(--a); top: 3px; top: var(--bad)");
    assert_eq!(s.inset.top, LengthPercentageAuto::Auto);
    // A long hostile value is bounded by the tokenizer and rejected.
    let s = one(&format!(
        "top: 3px; top: anchor(--a top, {})",
        "1px ".repeat(10_000)
    ));
    assert_eq!(s.inset.top, LengthPercentageAuto::Px(3.0));
}

// ---------- anchor-size() in the sizing and margin properties (CSS Anchor Positioning 1 §5.1) ----------

fn anchor_size_of(
    v: &LengthPercentageAuto,
) -> (
    Option<String>,
    Option<AnchorSize>,
    Option<LengthPercentageAuto>,
) {
    match v {
        LengthPercentageAuto::AnchorSize(a) => (
            a.name.as_ref().map(|n| n.to_string()),
            a.size,
            a.fallback.clone(),
        ),
        other => panic!("expected an anchor-size(), got {other:?}"),
    }
}

#[test]
fn anchor_size_function_parses_the_sizes_and_fallback() {
    let width = |css: &str| anchor_size_of(&one(&format!("width: {css}")).width);
    let (name, size, fallback) = width("anchor-size(--a width)");
    assert_eq!(
        (name.as_deref(), size, fallback),
        (Some("--a"), Some(AnchorSize::Width), None)
    );
    // Every size keyword, in either order with the name.
    for (kw, size) in [
        ("width", AnchorSize::Width),
        ("height", AnchorSize::Height),
        ("block", AnchorSize::Block),
        ("inline", AnchorSize::Inline),
        ("self-block", AnchorSize::SelfBlock),
        ("self-inline", AnchorSize::SelfInline),
    ] {
        assert_eq!(
            width(&format!("anchor-size(--a {kw})")),
            (Some("--a".into()), Some(size), None)
        );
        assert_eq!(
            width(&format!("anchor-size({kw} --a)")),
            (Some("--a".into()), Some(size), None)
        );
        assert_eq!(
            width(&format!("anchor-size({kw})")),
            (None, Some(size), None)
        );
    }
    // Omitted name and omitted size keyword.
    assert_eq!(width("anchor-size(--a)"), (Some("--a".into()), None, None));
    assert_eq!(width("anchor-size()"), (None, None, None));
    // A lone <length-percentage> is the fallback.
    assert_eq!(
        width("anchor-size(10px)"),
        (None, None, Some(LengthPercentageAuto::Px(10.0)))
    );
    assert_eq!(
        width("anchor-size(25%)"),
        (None, None, Some(LengthPercentageAuto::Percent(25.0)))
    );
    assert_eq!(
        width("anchor-size(0)"),
        (None, None, Some(LengthPercentageAuto::Px(0.0)))
    );
    // Fallbacks with a name, a size or both.
    assert_eq!(
        width("anchor-size(--a width, 10px)"),
        (
            Some("--a".into()),
            Some(AnchorSize::Width),
            Some(LengthPercentageAuto::Px(10.0))
        )
    );
    assert_eq!(
        width("anchor-size(--a, 25%)"),
        (
            Some("--a".into()),
            None,
            Some(LengthPercentageAuto::Percent(25.0))
        )
    );
    assert_eq!(
        width("anchor-size(width, 0)"),
        (
            None,
            Some(AnchorSize::Width),
            Some(LengthPercentageAuto::Px(0.0))
        )
    );
    assert_eq!(
        width("anchor-size(--a width, calc(10px + 5%))")
            .2
            .map(|f| matches!(f, LengthPercentageAuto::Calc(_))),
        Some(true)
    );
    // Negative fallbacks are invalid in sizes, valid in margins.
    assert_eq!(
        one("width: 3px; width: anchor-size(--a width, -10px)").width,
        LengthPercentageAuto::Px(3.0)
    );
    assert_eq!(
        one("margin-left: anchor-size(--a width, -10px)")
            .margin
            .left,
        LengthPercentageAuto::AnchorSize(Arc::new(AnchorSizeFunction {
            name: Some(Arc::from("--a")),
            size: Some(AnchorSize::Width),
            fallback: Some(LengthPercentageAuto::Px(-10.0)),
        }))
    );
    // Case-insensitive function and keywords; dashed idents stay case-sensitive.
    assert_eq!(
        width("ANCHOR-SIZE(--A WIDTH)"),
        (Some("--A".into()), Some(AnchorSize::Width), None)
    );
    // Escaped name decodes to the ident's characters.
    assert_eq!(
        width("anchor-size(--a\\ b width)").0.as_deref(),
        Some("--a b")
    );
}

#[test]
fn anchor_size_function_works_in_all_sizing_and_margin_properties() {
    let s = one(
        "width: anchor-size(--a width); height: anchor-size(--a height); \
         min-width: anchor-size(--a width); max-width: anchor-size(--a width); \
         min-height: anchor-size(--a height); max-height: anchor-size(--a height); \
         margin-top: anchor-size(--a height); margin-right: anchor-size(--a width); \
         margin-bottom: anchor-size(--a height); margin-left: anchor-size(--a width)",
    );
    for (v, size) in [
        (&s.width, AnchorSize::Width),
        (&s.height, AnchorSize::Height),
        (&s.min_width, AnchorSize::Width),
        (&s.max_width, AnchorSize::Width),
        (&s.min_height, AnchorSize::Height),
        (&s.max_height, AnchorSize::Height),
    ] {
        assert_eq!(anchor_size_of(v).1, Some(size));
    }
    for (v, size) in [
        (&s.margin.top, AnchorSize::Height),
        (&s.margin.right, AnchorSize::Width),
        (&s.margin.bottom, AnchorSize::Height),
        (&s.margin.left, AnchorSize::Width),
    ] {
        assert_eq!(anchor_size_of(v).1, Some(size));
    }
    // The `margin` shorthand expands to the four sides.
    let s = one("margin: anchor-size(--a width) auto 5% 10px");
    assert_eq!(anchor_size_of(&s.margin.top).1, Some(AnchorSize::Width));
    assert_eq!(s.margin.right, LengthPercentageAuto::Auto);
    assert_eq!(s.margin.bottom, LengthPercentageAuto::Percent(5.0));
    assert_eq!(s.margin.left, LengthPercentageAuto::Px(10.0));
    // Logical properties map to the physical side before the value is parsed.
    let s = one("inline-size: anchor-size(--a width); block-size: anchor-size(--a height)");
    assert_eq!(anchor_size_of(&s.width).1, Some(AnchorSize::Width));
    assert_eq!(anchor_size_of(&s.height).1, Some(AnchorSize::Height));
    let s =
        one("margin-inline: anchor-size(--a width) 5px; margin-block: 7px anchor-size(--a height)");
    assert_eq!(anchor_size_of(&s.margin.left).1, Some(AnchorSize::Width));
    assert_eq!(s.margin.right, LengthPercentageAuto::Px(5.0));
    assert_eq!(s.margin.top, LengthPercentageAuto::Px(7.0));
    assert_eq!(anchor_size_of(&s.margin.bottom).1, Some(AnchorSize::Height));
}

#[test]
fn anchor_size_function_works_in_all_inset_properties() {
    let s = one(
        "top: anchor-size(--a height); right: anchor-size(--a width); \
         bottom: anchor-size(--a height); left: anchor-size(--a width)",
    );
    for (v, size) in [
        (&s.inset.top, AnchorSize::Height),
        (&s.inset.right, AnchorSize::Width),
        (&s.inset.bottom, AnchorSize::Height),
        (&s.inset.left, AnchorSize::Width),
    ] {
        assert_eq!(anchor_size_of(v).1, Some(size));
    }
    // The `inset` shorthand expands to the four sides.
    let s = one("inset: anchor-size(--a height) auto 5% 10px");
    assert_eq!(anchor_size_of(&s.inset.top).1, Some(AnchorSize::Height));
    assert_eq!(s.inset.right, LengthPercentageAuto::Auto);
    assert_eq!(s.inset.bottom, LengthPercentageAuto::Percent(5.0));
    assert_eq!(s.inset.left, LengthPercentageAuto::Px(10.0));
    // Logical inset properties map to the physical side before the value is parsed.
    let s = one("inset-inline-start: anchor-size(--a width); \
         inset-block-end: anchor-size(--a height)");
    assert_eq!(anchor_size_of(&s.inset.left).1, Some(AnchorSize::Width));
    assert_eq!(anchor_size_of(&s.inset.bottom).1, Some(AnchorSize::Height));
    let s = one("inset-block: anchor-size(--b width) 4px; \
         inset-inline: 6px anchor-size(--c height)");
    assert_eq!(anchor_size_of(&s.inset.top).1, Some(AnchorSize::Width));
    assert_eq!(s.inset.bottom, LengthPercentageAuto::Px(4.0));
    assert_eq!(s.inset.left, LengthPercentageAuto::Px(6.0));
    assert_eq!(anchor_size_of(&s.inset.right).1, Some(AnchorSize::Height));
    // Negative fallbacks are valid in insets; omitted keywords serialize as written.
    let s = one("top: anchor-size(--a height, -10px); left: anchor-size(--a)");
    assert_eq!(
        s.inset.top,
        LengthPercentageAuto::AnchorSize(Arc::new(AnchorSizeFunction {
            name: Some(Arc::from("--a")),
            size: Some(AnchorSize::Height),
            fallback: Some(LengthPercentageAuto::Px(-10.0)),
        }))
    );
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("anchor-size(--a height, -10px)")
    );
    assert_eq!(
        computed_property_value(&s, "left", None).as_deref(),
        Some("anchor-size(--a)")
    );
    // The name cap applies in insets too.
    let name = |len: usize| format!("--{}", "a".repeat(len - 2));
    let s = one(&format!(
        "top: 3px; top: anchor-size({} width)",
        name(MAX_ANCHOR_NAME_BYTES + 1)
    ));
    assert_eq!(s.inset.top, LengthPercentageAuto::Px(3.0));
}

#[test]
fn anchor_size_invalid_values_are_ignored() {
    for bad in [
        "",
        "anchor-size(--foo, width)",
        "anchor-size(--foo width,)",
        "anchor-size(--foo width height)",
        "anchor-size(--foo width, 10px 20%)",
        "anchor-size(--foo width, 10px, 20%)",
        "anchor-size(--foo,)",
        "anchor-size(, 10px)",
        "anchor-size(foo width)",
        "anchor-size(--foo top)",
        "anchor-size(--foo 10em)",
        "anchor-size(--foo 100s)",
        "anchor-size(--foo 50%)",
        "anchor-size(--foo --baz width)",
        "anchor-size(--foo width, 1)",
        "anchor-size(--foo width, 100s)",
        "anchor-size(--foo width, height)",
        "anchor-size(--foo width, anchor-size(bar width))",
        "anchor-size(--foo width, anchor(--bar top))",
        "anchor-size(--foo width) extra",
        "anchor-size(--foo width, auto)",
        "anchor-size(--, width)",
        "anchor-size(1 width)",
        "anchor-size(\"--a\" width)",
    ] {
        let s = one(&format!("width: 3px; width: {bad}"));
        assert_eq!(s.width, LengthPercentageAuto::Px(3.0), "{bad}");
    }
    for bad in [
        "anchor-size(--foo width,)",
        "anchor-size(--foo, width)",
        "anchor-size(--foo width, 1)",
        "anchor-size(--foo top)",
        "anchor-size() extra",
    ] {
        let s = one(&format!("margin-top: 3px; margin-top: {bad}"));
        assert_eq!(s.margin.top, LengthPercentageAuto::Px(3.0), "{bad}");
    }
    // `anchor-size()` is only valid in the sizing, margin and inset properties.
    for decl in [
        "padding-top: anchor-size(--a width)",
        "scroll-padding-top: anchor-size(--a width)",
        "flex-basis: anchor-size(--a width)",
        "font-size: anchor-size(--a width)",
        "gap: anchor-size(--a width)",
        "border-radius: anchor-size(--a width)",
    ] {
        let s = one(decl);
        assert_eq!(s.width, LengthPercentageAuto::Auto, "{decl}");
        assert_eq!(s.margin.top, LengthPercentageAuto::Px(0.0), "{decl}");
        assert_eq!(s.inset.top, LengthPercentageAuto::Auto, "{decl}");
        assert_eq!(s.padding.top, LengthPercentage::Px(0.0), "{decl}");
    }
    // Malformed `anchor-size()` in an inset property is ignored like in the others.
    for bad in [
        "anchor-size(--foo width,)",
        "anchor-size(--foo, width)",
        "anchor-size(--foo width, 1)",
        "anchor-size(--foo top)",
        "anchor-size() extra",
        "anchor-size(--foo width, anchor-size(bar width))",
    ] {
        for prop in ["top", "right", "bottom", "left"] {
            let s = one(&format!("{prop}: 3px; {prop}: {bad}"));
            let v = match prop {
                "top" => &s.inset.top,
                "right" => &s.inset.right,
                "bottom" => &s.inset.bottom,
                _ => &s.inset.left,
            };
            assert_eq!(*v, LengthPercentageAuto::Px(3.0), "{prop}: {bad}");
        }
        let s = one(&format!("inset: 3px; inset: {bad}"));
        assert_eq!(s.inset.top, LengthPercentageAuto::Px(3.0), "{bad}");
    }
    // `anchor()` is still invalid in the sizing and margin properties.
    let s = one("width: 3px; width: anchor(--a top)");
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    let s = one("margin-top: 3px; margin-top: anchor(--a top)");
    assert_eq!(s.margin.top, LengthPercentageAuto::Px(3.0));
}

#[test]
fn anchor_size_name_cap_is_enforced() {
    let name = |len: usize| format!("--{}", "a".repeat(len - 2));
    assert_eq!(
        anchor_size_of(
            &one(&format!(
                "width: anchor-size({} width)",
                name(MAX_ANCHOR_NAME_BYTES)
            ))
            .width
        )
        .1,
        Some(AnchorSize::Width)
    );
    let s = one(&format!(
        "width: 3px; width: anchor-size({} width)",
        name(MAX_ANCHOR_NAME_BYTES + 1)
    ));
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
}

#[test]
fn anchor_size_function_computes_and_serializes() {
    let s = one(
        "width: anchor-size(--a width); height: anchor-size(--b height, 10px); \
         margin-top: anchor-size(--c); min-width: anchor-size(); \
         margin-left: anchor-size(25%); max-width: anchor-size(width --a, 0)",
    );
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("anchor-size(--a width)")
    );
    assert_eq!(
        computed_property_value(&s, "height", None).as_deref(),
        Some("anchor-size(--b height, 10px)")
    );
    assert_eq!(
        computed_property_value(&s, "margin-top", None).as_deref(),
        Some("anchor-size(--c)")
    );
    assert_eq!(
        computed_property_value(&s, "min-width", None).as_deref(),
        Some("anchor-size()")
    );
    assert_eq!(
        computed_property_value(&s, "margin-left", None).as_deref(),
        Some("anchor-size(25%)")
    );
    assert_eq!(
        computed_property_value(&s, "max-width", None).as_deref(),
        Some("anchor-size(--a width, 0px)")
    );
    // Escaped name serializes as an identifier.
    let s = one("width: anchor-size(--a\\ b self-block, 25%)");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("anchor-size(--a\\ b self-block, 25%)")
    );
    let s = one("");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("auto")
    );
    assert_eq!(
        computed_property_value(&s, "margin-top", None).as_deref(),
        Some("0px")
    );
}

#[test]
fn anchor_size_function_works_with_var_substitution() {
    let s = one("--n: --a; --s: self-inline; --f: 10px; \
         width: anchor-size(var(--n) var(--s), var(--f))");
    let (name, size, fallback) = anchor_size_of(&s.width);
    assert_eq!(
        (name.as_deref(), size),
        (Some("--a"), Some(AnchorSize::SelfInline))
    );
    assert_eq!(fallback, Some(LengthPercentageAuto::Px(10.0)));
    // The whole function can come from a custom property.
    let s = one("--t: anchor-size(--a height, 5%); margin-top: var(--t)");
    assert_eq!(anchor_size_of(&s.margin.top).1, Some(AnchorSize::Height));
    assert_eq!(
        s.margin.top,
        LengthPercentageAuto::AnchorSize(Arc::new(AnchorSizeFunction {
            name: Some(Arc::from("--a")),
            size: Some(AnchorSize::Height),
            fallback: Some(LengthPercentageAuto::Percent(5.0)),
        }))
    );
    // Invalid after substitution is invalid at computed-value time: initial value.
    let s = one("--bad: anchor-size(--a, 5px) 10px; width: 3px; width: var(--bad)");
    assert_eq!(s.width, LengthPercentageAuto::Auto);
    let s = one("--bad: a; margin-top: 3px; margin-top: var(--bad)");
    assert_eq!(s.margin.top, LengthPercentageAuto::Px(0.0));
}

#[test]
fn anchor_size_parser_is_bounded() {
    let keep = "width: 3px; margin-top: 4px; top: 5px; ";
    let cases = [
        format!(
            "{keep}width: anchor-size(--n width, {})",
            "1px ".repeat(10_000)
        ),
        format!("{keep}width: anchor-size({}", "--n ".repeat(10_000)),
        format!("{keep}width: anchor-size(--{}, width)", "a".repeat(100_000)),
        format!("{keep}width: anchor-size({}", "(".repeat(100_000)),
        format!(
            "{keep}margin-top: anchor-size(--n width, {})",
            "1px ".repeat(10_000)
        ),
        format!("{keep}width: anchor-size(\u{0})"),
        format!(
            "{keep}top: anchor-size(--n width, {})",
            "1px ".repeat(10_000)
        ),
        format!("{keep}top: anchor-size({}", "--n ".repeat(10_000)),
        format!("{keep}top: anchor-size(--{}, width)", "a".repeat(100_000)),
        format!("{keep}top: anchor-size({}", "(".repeat(100_000)),
        format!("{keep}top: anchor-size(\u{0})"),
    ];
    for css in cases {
        let s = one(&css);
        assert_eq!(s.width, LengthPercentageAuto::Px(3.0), "{:.60}", css);
        assert_eq!(s.margin.top, LengthPercentageAuto::Px(4.0), "{:.60}", css);
        assert_eq!(s.inset.top, LengthPercentageAuto::Px(5.0), "{:.60}", css);
    }
}

// ---------- anchor-size() inside math functions (CSS Anchor Positioning 1 §5.1) ----------

fn calc_has_anchor(v: &LengthPercentageAuto) -> bool {
    matches!(v, LengthPercentageAuto::Calc(c) if c.has_anchors())
}

#[test]
fn anchor_size_in_calc_min_max_clamp_parses_and_serializes() {
    let s = one("width: calc(anchor-size(--a width) + 10px); \
         height: calc(anchor-size(--b) * 2); \
         min-width: min(anchor-size(--c), 100px); \
         max-width: max(50px, anchor-size(--d height)); \
         margin-left: clamp(10px, anchor-size(--e inline), 80px); \
         top: calc(5px + anchor-size(--f block, 25%))");
    for v in [
        &s.width,
        &s.height,
        &s.min_width,
        &s.max_width,
        &s.margin.left,
        &s.inset.top,
    ] {
        assert!(calc_has_anchor(v), "{v:?}");
    }
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("calc(10px + anchor-size(--a width))")
    );
    assert_eq!(
        computed_property_value(&s, "height", None).as_deref(),
        Some("calc(2 * anchor-size(--b))")
    );
    assert_eq!(
        computed_property_value(&s, "min-width", None).as_deref(),
        Some("min(anchor-size(--c), 100px)")
    );
    assert_eq!(
        computed_property_value(&s, "max-width", None).as_deref(),
        Some("max(50px, anchor-size(--d height))")
    );
    assert_eq!(
        computed_property_value(&s, "margin-left", None).as_deref(),
        Some("clamp(10px, anchor-size(--e inline), 80px)")
    );
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("calc(5px + anchor-size(--f block, 25%))")
    );
}

#[test]
fn anchor_size_in_math_functions_works_in_every_permitted_property() {
    let fields: [(&str, &str); 14] = [
        ("width", "width"),
        ("height", "height"),
        ("min-width", "min-width"),
        ("max-width", "max-width"),
        ("min-height", "min-height"),
        ("max-height", "max-height"),
        ("margin-top", "margin-top"),
        ("margin-right", "margin-right"),
        ("margin-bottom", "margin-bottom"),
        ("margin-left", "margin-left"),
        ("top", "top"),
        ("right", "right"),
        ("bottom", "bottom"),
        ("left", "left"),
    ];
    for (prop, _) in fields {
        let css = format!("{prop}: min(anchor-size(--a) + 1px, 20px)");
        let s = one(&format!("{prop}: 3px; {css}"));
        let v = computed_property_value(&s, prop, None).unwrap();
        assert!(v.contains("anchor-size(--a)"), "{prop}: {v}");
    }
    // Logical sizing, margin and inset properties accept it too.
    let s = one(
        "inline-size: calc(anchor-size(--a) + 1px); block-size: calc(anchor-size(--b) * 1); \
         margin-inline-start: calc(anchor-size(--c) + 2px); \
         inset-block-end: calc(anchor-size(--d) + 3px)",
    );
    assert!(matches!(s.width, LengthPercentageAuto::Calc(_)));
    assert!(matches!(s.height, LengthPercentageAuto::Calc(_)));
    assert!(matches!(s.margin.left, LengthPercentageAuto::Calc(_)));
    assert!(matches!(s.inset.bottom, LengthPercentageAuto::Calc(_)));
    // Other length properties do not accept anchor-size(), even inside calc().
    let s = one(
        "padding-left: calc(anchor-size(--a) + 1px); border-top-width: calc(anchor-size(--a) + 1px); \
         border-top-left-radius: calc(anchor-size(--a) + 1px); gap: calc(anchor-size(--a) + 1px)",
    );
    assert_eq!(s.padding.left, LengthPercentage::Px(0.0));
    assert_eq!(s.border_width.top, 0.0);
    assert_eq!(
        s.border_radius.top_left.horizontal,
        LengthPercentage::Px(0.0)
    );
    // `flex-basis` does not take anchor-size() either.
    let s = one("flex-basis: calc(anchor-size(--a) + 1px)");
    assert_eq!(s.flex_basis, FlexBasis::Auto);
}

#[test]
fn anchor_size_in_math_functions_invalid_values_are_ignored() {
    let keep = "width: 3px; margin-top: 4px; top: 5px; ";
    for bad in [
        "calc(anchor-size(--a) +)",
        "calc(anchor-size(--a) + 10)",
        "calc(anchor-size(--a) 10px)",
        "calc(anchor-size(--a, ) + 1px)",
        "clamp(anchor-size(--a), 2px)",
        "calc()",
    ] {
        let s = one(&format!(
            "{keep}width: {bad}; margin-top: {bad}; top: {bad}"
        ));
        assert_eq!(s.width, LengthPercentageAuto::Px(3.0), "{bad}");
        assert_eq!(s.margin.top, LengthPercentageAuto::Px(4.0), "{bad}");
        assert_eq!(s.inset.top, LengthPercentageAuto::Px(5.0), "{bad}");
    }
    // Division by zero is an infinity (CSS Values 4 §10.9), so this is a valid anchor calc.
    assert!(matches!(
        one("width: calc(anchor-size(--a) / 0)").width,
        LengthPercentageAuto::Calc(_)
    ));
    // A negative fallback is rejected in a sizing property and allowed in a margin/inset.
    let s = one("width: calc(anchor-size(--a, -5px) + 1px); \
         margin-left: calc(anchor-size(--a, -5px) + 1px); \
         top: calc(anchor-size(--a, -5px) + 1px)");
    assert_eq!(s.width, LengthPercentageAuto::Auto);
    assert!(matches!(s.margin.left, LengthPercentageAuto::Calc(_)));
    assert!(matches!(s.inset.top, LengthPercentageAuto::Calc(_)));
}

#[test]
fn anchor_size_in_math_functions_caps_are_enforced() {
    let many = |n: usize| {
        (0..n)
            .map(|i| format!("anchor-size(--n{i})"))
            .collect::<Vec<_>>()
            .join(" + ")
    };
    let s = one(&format!("width: calc({})", many(MAX_CALC_ANCHORS)));
    assert!(calc_has_anchor(&s.width));
    let s = one(&format!(
        "width: 3px; width: calc({})",
        many(MAX_CALC_ANCHORS + 1)
    ));
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    // Hostile inputs stay bounded.
    let keep = "width: 3px; margin-top: 4px; top: 5px; ";
    for css in [
        format!("{keep}width: calc({}", "anchor-size(".repeat(10_000)),
        format!("{keep}width: calc({})", "(".repeat(100_000)),
        format!(
            "{keep}margin-top: calc(anchor-size(--a, {}) + 1px)",
            "(".repeat(100_000)
        ),
        format!(
            "{keep}top: calc(anchor-size(--a) + {})",
            "1px + ".repeat(10_000)
        ),
        format!(
            "{keep}width: calc(anchor-size(--{}, width))",
            "a".repeat(100_000)
        ),
    ] {
        let s = one(&css);
        assert_eq!(s.width, LengthPercentageAuto::Px(3.0), "{:.80}", css);
        assert_eq!(s.margin.top, LengthPercentageAuto::Px(4.0), "{:.80}", css);
        assert_eq!(s.inset.top, LengthPercentageAuto::Px(5.0), "{:.80}", css);
    }
}

// ---------- nested anchor functions as fallbacks (CSS Anchor Positioning 1 §3.1, §5.1) ----------

#[test]
fn nested_anchor_functions_parse_and_serialize() {
    // anchor() in an anchor() fallback.
    let s = one("top: anchor(--a top, anchor(--b left))");
    let (_, side, fallback) = anchor_of(&s.inset.top);
    assert_eq!(side, AnchorSide::Top);
    let (name, fside, inner) = anchor_of(&fallback.unwrap());
    assert_eq!(
        (name.as_deref(), fside, inner),
        (Some("--b"), AnchorSide::Left, None)
    );
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("anchor(--a top, anchor(--b left))")
    );
    // anchor-size() in an anchor() fallback (insets permit anchor-size()).
    let s = one("top: anchor(--a top, anchor-size(--b width))");
    let fallback = anchor_of(&s.inset.top).2.unwrap();
    let (name, size, inner) = anchor_size_of(&fallback);
    assert_eq!(
        (name.as_deref(), size, inner),
        (Some("--b"), Some(AnchorSize::Width), None)
    );
    assert_eq!(
        computed_property_value(&s, "top", None).as_deref(),
        Some("anchor(--a top, anchor-size(--b width))")
    );
    // Nested anchor functions inside a math function in the fallback.
    let s = one("top: anchor(--a top, calc(0.5 * anchor(--b bottom) + anchor-size(--c height)))");
    let fallback = anchor_of(&s.inset.top).2.unwrap();
    match fallback {
        LengthPercentageAuto::Calc(c) => {
            assert_eq!(c.anchors.len(), 2);
            assert!(matches!(c.anchors[0], AnchorTerm::Anchor(_)));
            assert!(matches!(c.anchors[1], AnchorTerm::AnchorSize(_)));
        }
        other => panic!("expected calc fallback, got {other:?}"),
    }
    let v = computed_property_value(&s, "top", None).unwrap();
    assert!(v.contains("anchor(--b bottom)"), "{v}");
    assert!(v.contains("anchor-size(--c height)"), "{v}");
    // anchor-size() in an anchor-size() fallback (sizing property).
    let s = one("width: anchor-size(--a width, anchor-size(--b height))");
    let fallback = anchor_size_of(&s.width).2.unwrap();
    let (name, size, inner) = anchor_size_of(&fallback);
    assert_eq!(
        (name.as_deref(), size, inner),
        (Some("--b"), Some(AnchorSize::Height), None)
    );
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("anchor-size(--a width, anchor-size(--b height))")
    );
    let s = one("width: anchor-size(--a width, calc(0.5 * anchor-size(--b height)))");
    assert!(matches!(
        anchor_size_of(&s.width).2,
        Some(LengthPercentageAuto::Calc(ref c)) if c.anchors.len() == 1
    ));
    let s = one("width: 3px; width: calc(anchor-size(--a, calc(anchor-size(--b))) + 1px)");
    assert!(matches!(
        &s.width,
        LengthPercentageAuto::Calc(c) if c.anchors.len() == 1
    ));
    // anchor() in an anchor-size() fallback is valid in an inset property, and a direct
    // anchor-size() nested in an inset anchor() fallback resolves in the property's axis.
    let s = one("top: anchor-size(--a width, anchor(--b top))");
    let fallback = anchor_size_of(&s.inset.top).2.unwrap();
    let (name, side, _) = anchor_of(&fallback);
    assert_eq!((name.as_deref(), side), (Some("--b"), AnchorSide::Top));
    // anchor() as a term of a top-level math function is valid in inset properties.
    let s = one("top: calc(anchor(--a top) + 10px)");
    assert!(matches!(
        s.inset.top,
        LengthPercentageAuto::Calc(ref c) if c.anchors.len() == 1
    ));
}

#[test]
fn nested_anchor_functions_are_capped_and_bounded() {
    let chain = |depth: usize, f: &dyn Fn(usize, &str) -> String| {
        let mut v = String::from("1px");
        for i in (0..depth).rev() {
            v = f(i, &v);
        }
        v
    };
    let top_fn = |_: usize, inner: &str| format!("anchor(--a top, {inner})");
    let size_fn = |_: usize, inner: &str| format!("anchor-size(--a width, {inner})");
    // Eight nested anchor functions are accepted; a ninth is invalid.
    let ok = chain(8, &top_fn);
    let s = one(&format!("top: {ok}"));
    assert!(
        matches!(s.inset.top, LengthPercentageAuto::Anchor(_)),
        "{ok}"
    );
    let too_deep = chain(9, &top_fn);
    let s = one(&format!("top: 3px; top: {too_deep}"));
    assert_eq!(s.inset.top, LengthPercentageAuto::Px(3.0));
    let ok = chain(8, &size_fn);
    let s = one(&format!("width: {ok}"));
    assert!(matches!(s.width, LengthPercentageAuto::AnchorSize(_)));
    let too_deep = chain(9, &size_fn);
    let s = one(&format!("width: 3px; width: {too_deep}"));
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    // anchor() is not valid in a sizing property's math function or fallback.
    let s = one("width: 3px; width: calc(anchor(--a top) + 10px)");
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    let s = one("width: 3px; width: anchor-size(--a width, anchor(--b top))");
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    // A negative fallback stays invalid in a sizing property at every nesting level.
    let s = one("width: 3px; width: anchor-size(--a width, anchor-size(--b width, -5px))");
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    let s = one("width: 3px; width: calc(anchor-size(--a, calc(anchor-size(--b, -5px))) + 1px)");
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    // Hostile nesting is bounded without panicking.
    let keep = "width: 3px; margin-top: 4px; top: 5px; ";
    for css in [
        format!(
            "{keep}top: anchor(--a top, {}",
            "anchor(--a top, ".repeat(10_000)
        ),
        format!(
            "{keep}top: {}{}",
            "anchor(--a top, ".repeat(10_000),
            "1px".to_string() + &")".repeat(10_000)
        ),
        format!(
            "{keep}width: anchor-size(--a width, {}",
            "(".repeat(100_000)
        ),
        format!(
            "{keep}top: anchor(--a top, {})",
            "anchor-size(--a width, 1px) ".repeat(10_000)
        ),
        format!("{keep}top: anchor(--a top, \u{0})"),
    ] {
        let s = one(&css);
        assert_eq!(s.width, LengthPercentageAuto::Px(3.0), "{:.80}", css);
        assert_eq!(s.margin.top, LengthPercentageAuto::Px(4.0), "{:.80}", css);
        assert_eq!(s.inset.top, LengthPercentageAuto::Px(5.0), "{:.80}", css);
    }
}

// ---------- position-area (CSS Anchor Positioning 1 §3.1) ----------

/// The computed serialization of `position-area` for `css` (or `None` when invalid,
/// keeping `none`).
fn area_value(css: &str) -> String {
    let s = one(&format!("position-area: {css}"));
    computed_property_value(&s, "position-area", None).unwrap()
}

#[test]
fn position_area_defaults_to_none_and_is_not_inherited() {
    assert_eq!(one("").position_area, PositionArea::None);
    assert_eq!(area_value("none"), "none");
    let (p, c) = pair("position-area: top left", "");
    assert_eq!(
        p.position_area,
        PositionArea::Physical {
            horizontal: PositionAreaAxis::Left,
            vertical: PositionAreaAxis::Top,
        }
    );
    assert_eq!(c.position_area, PositionArea::None);
    let (_, c) = pair("position-area: span-all", "");
    assert_eq!(area_value("span-all"), "span-all");
    assert_eq!(c.position_area, PositionArea::None);
}

#[test]
fn position_area_serializes_each_keyword_family_as_computed() {
    // Single keywords: an unambiguous keyword spans the other axis; an ambiguous one
    // is repeated.
    for (spec, want) in [
        ("center", "center"),
        ("span-all", "span-all"),
        ("left", "left"),
        ("top", "top"),
        ("span-left", "span-left"),
        ("x-start", "x-start"),
        ("self-y-end", "self-y-end"),
        ("block-start", "block-start"),
        ("inline-end", "inline-end"),
        ("span-self-block-start", "span-self-block-start"),
        ("start", "start"),
        ("end", "end"),
        ("span-start", "span-start"),
        ("self-start", "self-start"),
        ("span-self-end", "span-self-end"),
    ] {
        assert_eq!(area_value(spec), want, "{spec}");
    }
    // Physical pairs serialize horizontal then vertical, with `span-all` omitted
    // whenever the other keyword is unambiguous.
    for (spec, want) in [
        ("top left", "left top"),
        ("left top", "left top"),
        ("bottom right", "right bottom"),
        ("center left", "left center"),
        ("left center", "left center"),
        ("top center", "center top"),
        ("center top", "center top"),
        ("x-start y-end", "x-start y-end"),
        ("y-end x-start", "x-start y-end"),
        ("left span-all", "left"),
        ("span-all top", "top"),
        ("span-x-end span-y-start", "span-x-end span-y-start"),
        ("self-x-start self-y-end", "self-x-start self-y-end"),
        ("center span-all", "center span-all"),
        ("span-all center", "span-all center"),
        ("span-all span-all", "span-all"),
        ("center center", "center"),
    ] {
        assert_eq!(area_value(spec), want, "{spec}");
    }
    // The long logical keywords compute to their short forms; a single long
    // keyword serializes in its long form.
    for (spec, want) in [
        ("block-start inline-start", "start"),
        ("block-start inline-end", "start end"),
        ("inline-start block-end", "end start"),
        ("block-start span-inline-start", "start span-start"),
        ("block-start center", "start center"),
        ("center block-start", "start center"),
        ("inline-start center", "center start"),
        ("center inline-start", "center start"),
        ("block-start span-all", "block-start"),
        ("span-all inline-start", "inline-start"),
        ("block-start span-all span-all", "block-start"),
        ("self-block-start self-inline-start", "self-start"),
        ("self-block-start self-inline-end", "self-start self-end"),
        ("self-block-start center", "self-start center"),
        ("center self-inline-start", "center self-start"),
        ("self-inline-start span-all", "self-inline-start"),
        ("start start", "start"),
        ("start end", "start end"),
        ("end start", "end start"),
        ("span-start span-end", "span-start span-end"),
        ("start span-all", "block-start"),
        ("span-all start", "inline-start"),
        ("center start", "center start"),
        ("start center", "start center"),
        ("self-start self-start", "self-start"),
        ("self-start self-end", "self-start self-end"),
        ("span-all self-start", "self-inline-start"),
        ("self-start span-all", "self-block-start"),
    ] {
        // Limited to two keywords: `block-start span-all span-all` is invalid.
        if spec.split_whitespace().count() > 2 {
            let s = one("position-area: top; position-area: block-start span-all span-all");
            assert_eq!(
                computed_property_value(&s, "position-area", None).as_deref(),
                Some("top"),
                "{spec}"
            );
        } else {
            assert_eq!(area_value(spec), want, "{spec}");
        }
    }
}

#[test]
fn position_area_invalid_values_are_ignored() {
    for bad in [
        "",
        "foobar",
        "left right",
        "top bottom",
        "inline-start inline-end",
        "block-start block-end",
        "self-inline-start self-inline-end",
        "left inline-start",
        "top block-start",
        "x-start y-start inline-start",
        "start end top",
        "none none",
        "none start",
        "top none",
        "block-start start",
        "start self-start",
        "inline-start self-block-start",
        "left self-x-start",
        "left left",
        "x-start span-left",
        "span-all span-left span-top",
        "center top left",
        "1px",
        "url(top)",
    ] {
        let s = one(&format!(
            "position-area: bottom right; position-area: {bad}"
        ));
        assert_eq!(
            computed_property_value(&s, "position-area", None).as_deref(),
            Some("right bottom"),
            "{bad}"
        );
    }
}

#[test]
fn position_area_parses_through_var_and_is_bounded() {
    let s = one("--a: top left; position-area: var(--a)");
    assert_eq!(
        computed_property_value(&s, "position-area", None).as_deref(),
        Some("left top")
    );
    // A list of many tokens (far more than two keywords) is rejected without
    // allocation proportional to the input.
    let long = std::iter::repeat_n("top", 20_000)
        .collect::<Vec<_>>()
        .join(" ");
    let s = one(&format!("position-area: span-all; position-area: {long}"));
    assert_eq!(
        computed_property_value(&s, "position-area", None).as_deref(),
        Some("span-all")
    );
}

fn fallbacks(s: &ComputedStyle) -> &[PositionTryFallback] {
    &s.position_try_fallbacks
}

fn try_fallbacks(css: &str) -> String {
    let s = one(css);
    computed_property_value(&s, "position-try-fallbacks", None).unwrap_or_default()
}

fn try_order(css: &str) -> String {
    let s = one(css);
    computed_property_value(&s, "position-try-order", None).unwrap_or_default()
}

fn tactics(t: &PositionTryTactic) -> [bool; 3] {
    [t.flip_block, t.flip_inline, t.flip_start]
}

#[test]
fn position_try_defaults_and_inheritance() {
    let s = one("");
    assert!(s.position_try_fallbacks.is_empty());
    assert_eq!(s.position_try_order, PositionTryOrder::Normal);
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("none")
    );
    assert_eq!(
        computed_property_value(&s, "position-try-order", None).as_deref(),
        Some("normal")
    );
    // None of the position try properties is inherited.
    let (p, c) = pair(
        "position-try-fallbacks: flip-block; position-try-order: most-width",
        "",
    );
    assert_eq!(fallbacks(&p).len(), 1);
    assert_eq!(p.position_try_order, PositionTryOrder::MostWidth);
    assert!(c.position_try_fallbacks.is_empty());
    assert_eq!(c.position_try_order, PositionTryOrder::Normal);
    // `inherit` takes the parent's value.
    let s = one("position-try-fallbacks: inherit; position-try-order: inherit");
    assert!(s.position_try_fallbacks.is_empty());
    assert_eq!(s.position_try_order, PositionTryOrder::Normal);
}

#[test]
fn position_try_fallbacks_values() {
    assert_eq!(try_fallbacks("position-try-fallbacks: none"), "none");
    assert_eq!(try_fallbacks("position-try-fallbacks: NONE"), "none");
    assert_eq!(
        try_fallbacks("position-try-fallbacks: flip-block"),
        "flip-block"
    );
    assert_eq!(
        try_fallbacks("position-try-fallbacks: flip-inline"),
        "flip-inline"
    );
    assert_eq!(
        try_fallbacks("position-try-fallbacks: flip-start"),
        "flip-start"
    );
    // A name and a tactic can be combined in either order, as can the tactics.
    assert_eq!(
        try_fallbacks("position-try-fallbacks: --a flip-block"),
        "--a flip-block"
    );
    assert_eq!(
        try_fallbacks("position-try-fallbacks: flip-block --a"),
        "--a flip-block"
    );
    assert_eq!(
        try_fallbacks("position-try-fallbacks: flip-inline flip-block"),
        "flip-block flip-inline"
    );
    assert_eq!(
        try_fallbacks("position-try-fallbacks: --a, flip-block, --b flip-start"),
        "--a, flip-block, --b flip-start"
    );
    let s = one("position-try-fallbacks: --a flip-inline flip-start");
    assert_eq!(fallbacks(&s).len(), 1);
    assert_eq!(fallbacks(&s)[0].name.as_deref(), Some("--a"));
    assert_eq!(tactics(&fallbacks(&s)[0].tactic), [false, true, true]);
    // Dashed idents are case-sensitive.
    assert_eq!(
        try_fallbacks("position-try-fallbacks: --A, --a"),
        "--A, --a"
    );
}

#[test]
fn position_try_fallbacks_invalid_values_are_ignored() {
    for bad in [
        "",
        "auto",
        "foo",
        "--a --b",
        "--a --a",
        "flip-block flip-block",
        "--a flip-block flip-block",
        "flip-x",
        "flip-block, ",
        ", flip-block",
        "--a,",
        "--a, , --b",
        "flip-block flip-inline flip-start flip-block",
        "1px",
        "url(a)",
    ] {
        let s = one(&format!(
            "position-try-fallbacks: flip-block; position-try-fallbacks: {bad}"
        ));
        assert_eq!(
            computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
            Some("flip-block"),
            "{bad}"
        );
    }
}

#[test]
fn position_try_order_values() {
    for (css, want) in [
        ("normal", "normal"),
        ("most-width", "most-width"),
        ("most-height", "most-height"),
        ("most-block-size", "most-block-size"),
        ("most-inline-size", "most-inline-size"),
        ("MOST-WIDTH", "most-width"),
    ] {
        assert_eq!(try_order(&format!("position-try-order: {css}")), want);
    }
    for bad in ["", "auto", "flip-block", "most", "most-width most-height"] {
        let s = one(&format!(
            "position-try-order: most-height; position-try-order: {bad}"
        ));
        assert_eq!(
            computed_property_value(&s, "position-try-order", None).as_deref(),
            Some("most-height"),
            "{bad}"
        );
    }
}

#[test]
fn position_try_shorthand_sets_both_longhands() {
    // `normal` resets both.
    let s = one(
        "position-try-fallbacks: flip-block; position-try-order: most-width; position-try: normal",
    );
    assert!(s.position_try_fallbacks.is_empty());
    assert_eq!(s.position_try_order, PositionTryOrder::Normal);
    // A fallback list alone sets the order to its initial value.
    let s = one("position-try: flip-block, --a");
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("flip-block, --a")
    );
    assert_eq!(s.position_try_order, PositionTryOrder::Normal);
    // An order keyword in either order with the fallbacks.
    for css in [
        "position-try: most-width flip-block",
        "position-try: flip-block most-width",
    ] {
        let s = one(&format!("position-try-order: most-height; {css}"));
        assert_eq!(
            computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
            Some("flip-block"),
            "{css}"
        );
        assert_eq!(s.position_try_order, PositionTryOrder::MostWidth, "{css}");
    }
    // An order keyword alone resets the fallbacks.
    let s = one("position-try-fallbacks: flip-block; position-try: most-height");
    assert!(s.position_try_fallbacks.is_empty());
    assert_eq!(s.position_try_order, PositionTryOrder::MostHeight);
    // Invalid shorthands leave both longhands.
    // `none` is a valid fallback value: it resets both longhands.
    let s = one(
        "position-try-fallbacks: flip-block; position-try-order: most-width; position-try: none",
    );
    assert!(s.position_try_fallbacks.is_empty());
    assert_eq!(s.position_try_order, PositionTryOrder::Normal);
    for bad in ["", "most-width most-height", "--a --b", "flip-block none"] {
        let s = one(&format!(
            "position-try-fallbacks: flip-start; position-try-order: most-inline-size; \
             position-try: {bad}"
        ));
        assert_eq!(
            computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
            Some("flip-start"),
            "{bad}"
        );
        assert_eq!(
            s.position_try_order,
            PositionTryOrder::MostInlineSize,
            "{bad}"
        );
    }
}

#[test]
fn position_try_parses_through_var() {
    let s = one("--t: flip-block; position-try-fallbacks: var(--t)");
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("flip-block")
    );
    let s = one("--o: most-width; position-try-order: var(--o)");
    assert_eq!(s.position_try_order, PositionTryOrder::MostWidth);
    let s = one("--f: --a flip-inline; position-try: var(--f)");
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("--a flip-inline")
    );
}

#[test]
fn position_try_fallbacks_caps_are_enforced() {
    // 16 items fit; 17 are invalid.
    let names = |n: usize| {
        (0..n)
            .map(|i| format!("--a{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let s = one("position-try-fallbacks: none");
    assert!(s.position_try_fallbacks.is_empty());
    let s = one(&format!("position-try-fallbacks: {}", names(16)));
    assert_eq!(fallbacks(&s).len(), 16);
    let s = one(&format!(
        "position-try-fallbacks: flip-block; position-try-fallbacks: {}",
        names(17)
    ));
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("flip-block")
    );
    // A name of 256 bytes fits; 257 bytes is invalid.
    let ok = format!("--{}", "a".repeat(254));
    let long = format!("--{}", "a".repeat(255));
    let s = one(&format!("position-try-fallbacks: {ok}"));
    assert_eq!(fallbacks(&s).len(), 1);
    let s = one(&format!(
        "position-try-fallbacks: flip-block; position-try-fallbacks: {long}"
    ));
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("flip-block")
    );
}

#[test]
fn position_try_parsers_are_bounded() {
    // A huge value is rejected without allocating proportional to it.
    let long = std::iter::repeat_n("--a", 20_000)
        .collect::<Vec<_>>()
        .join(" ");
    let s = one(&format!(
        "position-try-fallbacks: flip-block; position-try-fallbacks: {long}"
    ));
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("flip-block")
    );
    let long = std::iter::repeat_n("flip-block", 20_000)
        .collect::<Vec<_>>()
        .join(" ");
    let s = one(&format!(
        "position-try-fallbacks: flip-inline; position-try-fallbacks: {long}"
    ));
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("flip-inline")
    );
}

#[test]
fn position_try_rules_are_parsed_and_bounded() {
    let sheet = parse_stylesheet(
        "@position-try --a { top: auto; bottom: anchor(top); } \
         @position-try --b { width: 10px; } \
         @position-try { top: 0; } \
         @position-try foo { top: 0; } \
         @position-try --c --d { top: 0; } \
         @media print { @position-try --print { top: 0; } }",
        Origin::Author,
    );
    // `--a`, `--b` and the print-gated rule are kept; the invalid names are dropped.
    assert_eq!(sheet.position_try_rule_count(), 3);
    assert!(
        sheet
            .diagnostics()
            .iter()
            .any(|d| d.contains("@position-try"))
    );
    // A rule inside `@container` is dropped.
    let sheet = parse_stylesheet(
        "@container (min-width: 1px) { @position-try --a { top: 0; } }",
        Origin::Author,
    );
    assert_eq!(sheet.position_try_rule_count(), 0);
    // The cap keeps 1024 rules and drops the rest.
    let many = (0..1030)
        .map(|i| format!("@position-try --a{i} {{ top: 0; }}"))
        .collect::<Vec<_>>()
        .join("\n");
    let sheet = parse_stylesheet(&many, Origin::Author);
    assert_eq!(sheet.position_try_rule_count(), 1024);
}

#[test]
fn position_try_rule_computes_the_fallback_style() {
    let (mut d, body) = page();
    let n = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "position: absolute; top: anchor(bottom); position-try-fallbacks: --a",
        )],
    );
    let s = parse_stylesheet(
        "@position-try --a { top: auto; bottom: anchor(top); width: 30px; }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[user_agent_stylesheet(), &s]);
    let style = st.get(n).unwrap();
    assert_eq!(style.position_try_fallbacks.len(), 1);
    let fallbacks = st.position_try_styles(n).expect("fallback styles");
    assert_eq!(fallbacks.len(), 1);
    assert_eq!(fallbacks[0].inset.top, LengthPercentageAuto::Auto);
    assert_eq!(
        fallbacks[0].inset.bottom,
        LengthPercentageAuto::Anchor(Arc::new(AnchorFunction {
            name: None,
            side: AnchorSide::Top,
            fallback: None,
        }))
    );
    assert_eq!(fallbacks[0].width, LengthPercentageAuto::Px(30.0));
    assert_eq!(style.width, LengthPercentageAuto::Auto);
}

#[test]
fn position_try_rule_accepts_only_position_try_properties() {
    let (mut d, body) = page();
    let n = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "position: absolute; display: flex; top: 1px; color: red; font-size: 30px; \
             padding: 2px; align-items: center; position-try-fallbacks: --a",
        )],
    );
    let s = parse_stylesheet(
        "@position-try --a { \
           top: 5px; width: 20px; margin-inline-start: 3px; inset-block-start: 7px; \
           align-self: end; position-anchor: --b; position-area: top; \
           display: none; position: relative; writing-mode: vertical-rl; \
           overflow: hidden; font-size: 40px; padding: 9px; align-items: flex-end; \
           position-try-fallbacks: flip-block; top: 99px !important; \
           width: 98px !important; }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[user_agent_stylesheet(), &s]);
    let style = st.get(n).unwrap();
    let fallbacks = st.position_try_styles(n).expect("fallback styles");
    assert_eq!(fallbacks.len(), 1);
    let f = &fallbacks[0];
    // Accepted properties apply, with logical ones mapped to physical.
    assert_eq!(f.inset.top, LengthPercentageAuto::Px(7.0));
    assert_eq!(f.width, LengthPercentageAuto::Px(20.0));
    assert_eq!(f.margin.left, LengthPercentageAuto::Px(3.0));
    assert_eq!(f.align_self, Some(AlignItems::End));
    assert_eq!(f.position_anchor.as_deref(), Some("--b"));
    assert_eq!(
        computed_property_value(f, "position-area", None).as_deref(),
        Some("top")
    );
    // Other properties and `!important` declarations are ignored.
    assert_eq!(f.display, style.display);
    assert_eq!(f.display, Display::Flex);
    assert_eq!(f.position, Position::Absolute);
    assert_eq!(f.writing_mode, WritingMode::HorizontalTb);
    assert_eq!(f.font_size, 30.0);
    assert_eq!(f.color, style.color);
    assert_eq!(f.padding, style.padding);
    assert_eq!(f.align_items, style.align_items);
    assert_eq!(f.align_items, AlignItems::Center);
    assert_eq!(f.position_try_fallbacks, style.position_try_fallbacks);
    assert_eq!(f.position_try_fallbacks.len(), 1);
    assert_eq!(f.position_try_fallbacks[0].name.as_deref(), Some("--a"));
}

#[test]
fn try_tactics_mirror_anchor_sides_on_both_axes() {
    let (mut d, body) = page();
    let n = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "position: absolute; left: anchor(start); right: auto; \
             position-try-fallbacks: flip-inline, flip-block",
        )],
    );
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    let fb = st.position_try_styles(n).expect("fallback styles");
    assert_eq!(fb.len(), 2);
    let anchor = |side| {
        LengthPercentageAuto::Anchor(Arc::new(AnchorFunction {
            name: None,
            side,
            fallback: None,
        }))
    };
    // `flip-inline`: `left: anchor(start)` becomes `right: anchor(end)`.
    assert_eq!(fb[0].inset.left, LengthPercentageAuto::Auto);
    assert_eq!(fb[0].inset.right, anchor(AnchorSide::End));
    // `flip-block` does not swap the inline axis.
    assert_eq!(fb[1].inset.left, anchor(AnchorSide::Start));
    assert_eq!(fb[1].inset.right, LengthPercentageAuto::Auto);

    let n = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "position: absolute; left: anchor(end); right: auto; \
             position-try-fallbacks: flip-inline",
        )],
    );
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    let fb = st.position_try_styles(n).expect("fallback styles");
    assert_eq!(fb[0].inset.right, anchor(AnchorSide::Start));

    // In a vertical writing mode the inline axis is vertical.
    let n = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "position: absolute; writing-mode: vertical-rl; top: anchor(start); \
             bottom: auto; position-try-fallbacks: flip-inline",
        )],
    );
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    let fb = st.position_try_styles(n).expect("fallback styles");
    assert_eq!(fb[0].inset.top, LengthPercentageAuto::Auto);
    assert_eq!(fb[0].inset.bottom, anchor(AnchorSide::End));
}

#[test]
fn position_try_fallbacks_with_a_missing_rule_are_ignored() {
    let (mut d, body) = page();
    let n = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "position: absolute; position-try-fallbacks: --missing, flip-inline",
        )],
    );
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    let fb = st.position_try_styles(n).expect("fallback styles");
    // The unknown name adds no option; the tactic alone does.
    assert_eq!(fb.len(), 1);
}

#[test]
fn position_try_fallbacks_accepts_sixteen_full_items() {
    let item = |i: usize| format!("--a{i} flip-block flip-inline flip-start");
    let list = (0..16).map(item).collect::<Vec<_>>().join(", ");
    let s = one(&format!("position-try-fallbacks: {list}"));
    assert_eq!(fallbacks(&s).len(), 16);
    for f in fallbacks(&s) {
        assert_eq!(tactics(&f.tactic), [true, true, true]);
    }
    let list = (0..17).map(item).collect::<Vec<_>>().join(", ");
    let s = one(&format!(
        "position-try-fallbacks: flip-block; position-try-fallbacks: {list}"
    ));
    assert_eq!(
        computed_property_value(&s, "position-try-fallbacks", None).as_deref(),
        Some("flip-block")
    );
}

fn specified_value(property: &str, value: &str) -> Option<String> {
    let mut style = InlineStyle::default();
    style
        .set(property, value, "")
        .then(|| style.value(property).into_owned())
}

/// The `anchor()` and `anchor-size()` parse-valid cases of CSS Anchor Positioning 1 §3.1 and
/// §5.1 (the `anchor-parse-valid.html` and `anchor-size-parse-valid.html` WPT cases): the name
/// and the side (or size) may come in either order, both serialize with the name first, and
/// percentages, math functions and nested anchor functions stay in fallbacks.
#[test]
fn specified_anchor_values_parse_and_serialize_canonically() {
    let mut wrong = Vec::new();
    let mut check =
        |property: &str, value: &str, expected: &[String]| match specified_value(property, value) {
            Some(got) if expected.contains(&got) => {
                if specified_value(property, &got).as_deref() != Some(got.as_str()) {
                    wrong.push(format!("{property}: {got:?} does not round-trip"));
                }
            }
            Some(got) => wrong.push(format!(
                "{property}: {value:?} gave {got:?}, want {expected:?}"
            )),
            None => wrong.push(format!("{property}: {value:?} was rejected")),
        };
    let anchor_names = ["", "--foo"];
    let inset_properties = [
        "left",
        "right",
        "top",
        "bottom",
        "inset-block-start",
        "inset-block-end",
        "inset-inline-start",
        "inset-inline-end",
    ];
    let anchor_sides: &[(&str, &[&str])] = &[
        ("inside", &["inside"]),
        ("outside", &["outside"]),
        ("left", &["left"]),
        ("right", &["right"]),
        ("top", &["top"]),
        ("bottom", &["bottom"]),
        ("start", &["start"]),
        ("end", &["end"]),
        ("self-start", &["self-start"]),
        ("self-end", &["self-end"]),
        ("center", &["center"]),
        ("50%", &["50%"]),
        ("calc(50%)", &["calc(50%)"]),
        ("min(50%, 100%)", &["min(50%, 100%)", "calc(50%)"]),
    ];
    let anchor_fallbacks = [
        None,
        Some("1px"),
        Some("50%"),
        Some("calc(50% + 1px)"),
        Some("anchor(left)"),
        Some("anchor(--bar left)"),
        Some("anchor(--bar left, anchor(--baz right))"),
    ];
    for property in inset_properties {
        for name in anchor_names {
            let name_prefix = if name.is_empty() {
                String::new()
            } else {
                format!("{name} ")
            };
            for (side, serializations) in anchor_sides {
                for fallback in anchor_fallbacks {
                    let suffix = fallback.map(|f| format!(", {f}")).unwrap_or_default();
                    let value = format!("anchor({name_prefix}{side}{suffix})");
                    let expected: Vec<String> = serializations
                        .iter()
                        .map(|s| format!("anchor({name_prefix}{s}{suffix})"))
                        .collect();
                    check(property, &value, &expected);
                    if !name.is_empty() {
                        let flipped = format!("anchor({side} {name}{suffix})");
                        check(property, &flipped, &expected);
                    }
                }
            }
        }
    }
    for (property, value, expected) in [
        (
            "top",
            "calc((anchor(--foo top) + anchor(--bar bottom)) / 2)",
            "calc(0.5 * (anchor(--foo top) + anchor(--bar bottom)))",
        ),
        (
            "top",
            "calc(0.5 * (anchor(--foo top) + anchor(--bar bottom)))",
            "calc(0.5 * (anchor(--foo top) + anchor(--bar bottom)))",
        ),
        (
            "top",
            "anchor(--foo top, calc(0.5 * anchor(--bar bottom)))",
            "anchor(--foo top, calc(0.5 * anchor(--bar bottom)))",
        ),
        (
            "top",
            "min(100px, 10%, anchor(--foo top), anchor(--bar bottom))",
            "min(100px, 10%, anchor(--foo top), anchor(--bar bottom))",
        ),
        (
            "top",
            "calc(anchor(--foo left, 1px) + 10%)",
            "calc(10% + anchor(--foo left, 1px))",
        ),
        ("top", "anchor(--foo left, 0)", "anchor(--foo left, 0px)"),
        (
            "top",
            "calc(anchor(--foo left, 0))",
            "anchor(--foo left, 0px)",
        ),
    ] {
        check(property, value, &[expected.to_string()]);
    }

    let size_properties = [
        "width",
        "min-width",
        "max-width",
        "height",
        "min-height",
        "max-height",
        "block-size",
        "min-block-size",
        "max-block-size",
        "inline-size",
        "min-inline-size",
        "max-inline-size",
    ];
    let inset_properties = [
        "left",
        "right",
        "top",
        "bottom",
        "inset",
        "inset-block",
        "inset-block-start",
        "inset-block-end",
        "inset-inline",
        "inset-inline-start",
        "inset-inline-end",
    ];
    let margin_properties = [
        "margin",
        "margin-left",
        "margin-right",
        "margin-top",
        "margin-bottom",
        "margin-block",
        "margin-block-start",
        "margin-block-end",
        "margin-inline",
        "margin-inline-start",
        "margin-inline-end",
    ];
    let anchor_sizes = [
        "width",
        "height",
        "block",
        "inline",
        "self-block",
        "self-inline",
    ];
    let size_fallbacks = [
        None,
        Some("1px"),
        Some("50%"),
        Some("calc(50% + 1px)"),
        Some("anchor-size(block)"),
        Some("anchor-size(--bar block)"),
        Some("anchor-size(--bar block, anchor-size(--baz inline))"),
    ];
    for property in size_properties
        .into_iter()
        .chain(inset_properties)
        .chain(margin_properties)
    {
        for name in ["--foo", ""] {
            let name_prefix = if name.is_empty() {
                String::new()
            } else {
                format!("{name} ")
            };
            for size in anchor_sizes {
                for fallback in size_fallbacks {
                    let suffix = fallback.map(|f| format!(", {f}")).unwrap_or_default();
                    let canonical = format!("anchor-size({name_prefix}{size}{suffix})");
                    check(property, &canonical, std::slice::from_ref(&canonical));
                    if !name.is_empty() {
                        let flipped = format!("anchor-size({size} {name}{suffix})");
                        check(property, &flipped, &[canonical]);
                    }
                }
            }
        }
    }
    for (property, value, expected) in [
        ("width", "anchor-size()", "anchor-size()"),
        ("width", "anchor-size(--foo)", "anchor-size(--foo)"),
        (
            "width",
            "anchor-size(--foo, 10px)",
            "anchor-size(--foo, 10px)",
        ),
        ("width", "anchor-size(10px)", "anchor-size(10px)"),
        (
            "width",
            "anchor-size(--foo width, 0)",
            "anchor-size(--foo width, 0px)",
        ),
        (
            "width",
            "calc(anchor-size(--foo width, 0))",
            "anchor-size(--foo width, 0px)",
        ),
    ] {
        check(property, value, &[expected.to_string()]);
    }
    for property in ["width", "max-width", "margin-left"] {
        for (value, expected) in [
            (
                "calc((anchor-size(--foo width) + anchor-size(--bar height)) / 2)",
                "calc(0.5 * (anchor-size(--foo width) + anchor-size(--bar height)))",
            ),
            (
                "calc(0.5 * (anchor-size(--foo width) + anchor-size(--bar height)))",
                "calc(0.5 * (anchor-size(--foo width) + anchor-size(--bar height)))",
            ),
            (
                "anchor-size(--foo width, calc(0.5 * anchor-size(--bar height)))",
                "anchor-size(--foo width, calc(0.5 * anchor-size(--bar height)))",
            ),
            (
                "min(100px, 10%, anchor-size(--foo width), anchor-size(--bar height))",
                "min(100px, 10%, anchor-size(--foo width), anchor-size(--bar height))",
            ),
            (
                "calc(anchor-size(--foo width, 1px) + 10%)",
                "calc(10% + anchor-size(--foo width, 1px))",
            ),
        ] {
            check(property, value, &[expected.to_string()]);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Invalid anchor() and anchor-size() uses (the `anchor-parse-invalid.html` and
/// `anchor-size-parse-invalid.html` WPT cases) must not set the declaration.
#[test]
fn specified_anchor_values_reject_invalid_uses() {
    let cases: &[(&str, &str)] = &[
        // anchor() can only be used in inset properties.
        ("margin-top", "anchor(--foo top)"),
        ("height", "anchor(--foo top)"),
        ("font-size", "anchor(--foo top)"),
        // Invalid parameter format.
        ("top", "anchor(--foo, top)"),
        ("top", "anchor(--foo top,)"),
        ("top", "anchor(--foo top bottom)"),
        ("top", "anchor(--foo top, 10px 20%)"),
        ("top", "anchor(--foo top, 10px, 20%)"),
        ("top", "anchor(2 * 20%)"),
        ("top", "anchor((2 * 20%))"),
        // Anchors must be dashed idents.
        ("top", "anchor(foo top)"),
        ("top", "anchor(top foo)"),
        // Invalid sides and fallbacks.
        ("top", "anchor(--foo height)"),
        ("top", "anchor(--foo 10em)"),
        ("top", "anchor(--foo 100s)"),
        ("top", "anchor(--foo top, 1)"),
        ("top", "anchor(--foo top, 100s)"),
        ("top", "anchor(--foo top, bottom)"),
        ("top", "anchor(--foo top, anchor(bar top))"),
        ("top", "anchor(--foo top, anchor-size(bar height))"),
        ("top", "anchor(--foo top, auto"),
        ("top", "calc(anchor(foo top) + 10px + 10%)"),
        (
            "top",
            "calc(10px + 100 * anchor(--foo top, anchor(bar bottom)))",
        ),
        (
            "top",
            "min(anchor(--foo top), anchor(--bar bottom), anchor-size(baz height))",
        ),
        ("top", "calc(anchor(--foo top, 1) + 1px)"),
        // anchor-size() can only be used in sizing, margin and inset properties.
        ("font-size", "anchor-size(--foo width)"),
        ("padding-left", "anchor-size(--foo width)"),
        ("border-width", "anchor-size(--foo width)"),
        ("flex-basis", "anchor-size(--foo width)"),
        ("background-position", "anchor-size(--foo width)"),
        // Invalid parameter format.
        ("width", "anchor-size(--foo, width)"),
        ("width", "anchor-size(--foo width,)"),
        ("width", "anchor-size(--foo width height)"),
        ("width", "anchor-size(--foo width, 10px 20%)"),
        ("width", "anchor-size(--foo width, 10px, 20%)"),
        ("width", "anchor-size(--foo,)"),
        ("width", "anchor-size(, 10px)"),
        // Anchors must be dashed idents; sizes and fallbacks must be valid.
        ("width", "anchor-size(foo width)"),
        ("width", "anchor-size(--foo top)"),
        ("width", "anchor-size(--foo 10em)"),
        ("width", "anchor-size(--foo 100s)"),
        ("width", "anchor-size(--foo 50%)"),
        ("width", "anchor-size(--foo width, 1)"),
        ("width", "anchor-size(--foo width, 100s)"),
        ("width", "anchor-size(--foo width, height)"),
        ("width", "anchor-size(--foo width, anchor-size(bar width))"),
        ("width", "anchor-size(--foo width, anchor(--bar top))"),
        ("width", "calc(anchor-size(foo width) + 10px + 10%)"),
        (
            "width",
            "calc(10px + 100 * anchor-size(--foo width, anchor-size(bar bottom)))",
        ),
        (
            "width",
            "min(anchor-size(--foo width), anchor-size(--bar height), anchor(--baz top))",
        ),
        ("top", "calc(anchor-size(--foo width, 1) + 1px)"),
    ];
    for (property, value) in cases {
        assert_eq!(
            specified_value(property, value),
            None,
            "{property}: {value}"
        );
    }
}

#[test]
fn specified_anchor_serialization_round_trips_and_is_bounded() {
    for (property, value, expected) in [
        ("top", "anchor(left --foo)", "anchor(--foo left)"),
        ("top", "anchor(50% --foo, 0)", "anchor(--foo 50%, 0px)"),
        (
            "top",
            "anchor(--foo top, calc(anchor(--bar left) + 10%))",
            "anchor(--foo top, calc(10% + anchor(--bar left)))",
        ),
        (
            "width",
            "anchor-size(block --foo, calc(50% + 1px))",
            "anchor-size(--foo block, calc(50% + 1px))",
        ),
    ] {
        let first = specified_value(property, value).unwrap();
        assert_eq!(first, expected, "{property}: {value}");
        // The canonical text parses back to itself and is a fixed point.
        assert_eq!(specified_value(property, &first).as_deref(), Some(expected));
        let mut style = InlineStyle::default();
        assert!(style.set(property, value, ""));
        assert_eq!(style.value(property), expected);
        assert!(!style.set(property, expected, ""), "{property}: {expected}");
    }
    // Hostile nesting is capped by the parser and serialized without recursion overflow.
    let nested = format!(
        "anchor(--a top, {}anchor(--b top){} )",
        "anchor(--a top, ".repeat(10_000),
        ")".repeat(10_000)
    );
    let mut deep = InlineStyle::default();
    let _ = deep.set("top", &nested, "");
    let nested_size = format!(
        "anchor-size(--a width, {}anchor-size(--b width){} )",
        "anchor-size(--a width, ".repeat(10_000),
        ")".repeat(10_000)
    );
    let _ = deep.set("width", &nested_size, "");
    let long = format!("anchor(--a top, {})", "1px + ".repeat(10_000));
    let mut long_style = InlineStyle::default();
    let _ = long_style.set("top", &long, "");
}
