//! `font-variant-alternates` and `@font-feature-values`: parsing, computed values and
//! serialization, resolution to OpenType features per font family, caps and robustness.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn skeleton(style: &str) -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", style)]);
    (d, n)
}

fn one(decl: &str) -> ComputedStyle {
    let (d, n) = skeleton(decl);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

fn features(decl: &str) -> Vec<(String, u32)> {
    one(decl)
        .font_features()
        .into_iter()
        .map(|f| (String::from_utf8(f.tag.to_vec()).unwrap(), f.value))
        .collect()
}

fn f(list: &[(&str, u32)]) -> Vec<(String, u32)> {
    list.iter().map(|&(t, v)| (t.to_string(), v)).collect()
}

fn value(style: &ComputedStyle, name: &str) -> String {
    computed_property_value(style, name, None).unwrap_or_else(|| panic!("missing {name}"))
}

#[test]
fn rule_parses_families_and_all_six_blocks() {
    let s = parse_stylesheet(
        r#"
        @font-feature-values "Demo Font", Demo, "Two Words" {
            font-display: swap;
            @stylistic { fancy: 2; alt-a: 1; bad: x; }
            @styleset { set-a: 1 2 3; }
            @character-variant { a-one: 1; a-two: 5 3; }
            @swash { swish: 2; multi: 2 4; }
            @ornaments { fleur: 3; }
            @annotation { circle: 4; }
        }
        "#,
        Origin::Author,
    );
    assert_eq!(s.font_feature_values_count(), 1);
    let rules = s.font_feature_values(Viewport::default());
    assert_eq!(rules.len(), 1);
    let r = rules[0];
    assert_eq!(r.families, ["Demo Font", "Demo", "Two Words"]);
    assert_eq!(r.stylistic.get("fancy"), Some(&[2][..]));
    assert_eq!(r.stylistic.get("alt-a"), Some(&[1][..]));
    // @stylistic takes one integer: a list is invalid and dropped.
    assert_eq!(r.stylistic.get("bad"), None);
    assert_eq!(r.styleset.get("set-a"), Some(&[1, 2, 3][..]));
    assert_eq!(r.character_variant.get("a-one"), Some(&[1][..]));
    assert_eq!(r.character_variant.get("a-two"), Some(&[5, 3][..]));
    assert_eq!(r.swash.get("swish"), Some(&[2][..]));
    assert_eq!(r.swash.get("multi"), None);
    assert_eq!(r.ornaments.get("fleur"), Some(&[3][..]));
    assert_eq!(r.annotation.get("circle"), Some(&[4][..]));
    // Names across all blocks: fancy, alt-a, set-a, a-one, a-two, swish, fleur, circle.
    assert_eq!(r.name_count(), 8);
    assert_eq!(
        r.block(FeatureValueType::Styleset).get("set-a"),
        Some(&[1, 2, 3][..])
    );
    assert!(r.stylistic.iter().all(|(n, _)| n != "bad"));
    assert_eq!(
        s.diagnostics()
            .iter()
            .filter(|d| d.contains("invalid value"))
            .count(),
        2,
        "{:?}",
        s.diagnostics()
    );
}

#[test]
fn names_are_case_sensitive_and_repeats_replace_in_place() {
    let s = parse_stylesheet(
        r#"
        @font-feature-values Foo {
            @swash { pretty: 0; cool: 2; Fancy: 1; fancy: 3; }
            @swash { pretty: 1; }
            @styleset { mixed: 1; }
        }
        "#,
        Origin::Author,
    );
    assert_eq!(s.font_feature_values_count(), 1, "{:?}", s.diagnostics());
    let r = s.font_feature_values(Viewport::default())[0];
    // Repeated blocks merge; a repeated name keeps its first position with the last indexes.
    let sw: Vec<(&str, &[u32])> = r.swash.iter().collect();
    assert_eq!(
        sw,
        [
            ("pretty", &[1][..]),
            ("cool", &[2][..]),
            ("Fancy", &[1][..]),
            ("fancy", &[3][..])
        ]
    );
    // A name is unique within a block only: the same name may be in another block.
    assert_eq!(r.styleset.get("mixed"), Some(&[1][..]));
    assert_eq!(r.swash.get("mixed"), None);
}

#[test]
fn repeated_rules_merge_and_later_rules_win() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(
        &mut d,
        body,
        "p",
        &[(
            "style",
            "font-family: Demo; font-variant-alternates: swash(fancy)",
        )],
    );
    let s = parse_stylesheet(
        r#"
        @font-feature-values Demo { @swash { fancy: 1; other: 2; } }
        @font-feature-values Demo { @swash { fancy: 3; } }
        "#,
        Origin::Author,
    );
    assert_eq!(s.font_feature_values_count(), 2, "{:?}", s.diagnostics());
    let st = compute_styles(&d, &[&s]);
    // The last rule that defines the tuple wins.
    assert_eq!(
        st.get(p)
            .unwrap()
            .font_features()
            .iter()
            .map(|f| (f.tag, f.value))
            .collect::<Vec<_>>(),
        [(*b"swsh", 3), (*b"cswh", 3)]
    );
    // The other name of the first rule is still defined (the rules are a union).
    let q = el(
        &mut d,
        body,
        "p",
        &[(
            "style",
            "font-family: Demo; font-variant-alternates: swash(other)",
        )],
    );
    let st = compute_styles(&d, &[&s]);
    assert_eq!(
        st.get(q)
            .unwrap()
            .font_features()
            .iter()
            .map(|f| (f.tag, f.value))
            .collect::<Vec<_>>(),
        [(*b"swsh", 2), (*b"cswh", 2)]
    );
}

#[test]
fn invalid_rules_blocks_and_declarations_are_dropped() {
    let s = parse_stylesheet(
        r#"
        @font-feature-values serif { @swash { a: 1 } }
        @font-feature-values "Sans-Serif" { @swash { a: 1 } }
        @font-feature-values inherit { @swash { a: 1 } }
        @font-feature-values , Demo { @swash { a: 1 } }
        @font-feature-values { @swash { a: 1 } }
        @font-feature-values Demo;
        @font-feature-values Demo {
            font-weight: bold;
            font-display: sideways;
            font-display: auto;
            @historical-forms { a: 1 }
            @swash { good: 1; neg: -1; frac: 1.5; unit: 1px; empty:; str: "x"; }
            @character-variant { two: 3 4; three: 1 2 3; zero:; }
            @ornaments { one: 2; two: 2 3; }
            stray garbage;
            123;
            @styleset { okay: 1; }
        }
        "#,
        Origin::Author,
    );
    // Only the last rule is valid.
    assert_eq!(s.font_feature_values_count(), 1, "{:?}", s.diagnostics());
    let r = s.font_feature_values(Viewport::default())[0];
    assert_eq!(r.families, ["Demo"]);
    for bad in ["neg", "frac", "unit", "empty", "str"] {
        assert_eq!(r.swash.get(bad), None, "{bad}");
    }
    assert_eq!(r.swash.get("good"), Some(&[1][..]));
    assert_eq!(r.character_variant.get("two"), Some(&[3, 4][..]));
    for bad in ["three", "zero"] {
        assert_eq!(r.character_variant.get(bad), None, "{bad}");
    }
    assert_eq!(r.ornaments.get("one"), Some(&[2][..]));
    assert_eq!(r.ornaments.get("two"), None);
    assert_eq!(r.styleset.get("okay"), Some(&[1][..]));
    let diags = s.diagnostics();
    for needle in [
        "is not a named family",
        "invalid family name",
        "without a family",
        "without a block",
        "unsupported @font-feature-values descriptor `font-weight`",
        "invalid value for @font-feature-values descriptor `font-display`",
        "unsupported @font-feature-values block `@historical-forms`",
        "invalid content in @font-feature-values dropped",
    ] {
        assert!(
            diags.iter().any(|d| d.contains(needle)),
            "missing `{needle}` in {diags:?}"
        );
    }
}

#[test]
fn rules_follow_media_and_drop_in_container() {
    let s = parse_stylesheet(
        r#"
        @font-feature-values Demo { @swash { small: 1 } }
        @media (min-width: 1000px) {
            @font-feature-values Demo { @swash { wide: 2 } }
        }
        @container (min-width: 100px) {
            @font-feature-values Demo { @swash { boxed: 3 } }
        }
        "#,
        Origin::Author,
    );
    assert_eq!(s.font_feature_values_count(), 2, "{:?}", s.diagnostics());
    let small = Viewport {
        width: 400.0,
        ..Viewport::default()
    };
    let wide = Viewport {
        width: 1200.0,
        ..small
    };
    let n = |vp: Viewport| {
        s.font_feature_values(vp)
            .iter()
            .flat_map(|r| r.swash.iter().map(|(n, _)| n.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(n(small), ["small"]);
    assert_eq!(n(wide), ["small", "wide"]);
    assert!(
        s.diagnostics()
            .iter()
            .any(|d| d.contains("@font-feature-values inside @container dropped"))
    );
}

#[test]
fn caps_bound_rules_families_names_and_indexes() {
    assert_eq!(MAX_FONT_FEATURE_VALUES_RULES, 256);
    assert_eq!(MAX_FEATURE_FAMILIES, 64);
    assert_eq!(MAX_FEATURE_NAMES, 256);
    assert_eq!(MAX_FEATURE_INDEXES, 16);
    assert_eq!(MAX_FEATURE_NAME_BYTES, 256);
    assert_eq!(MAX_ALTERNATE_REFS, 16);
    assert_eq!(MAX_ALTERNATE_FEATURES, 16);

    // More rules than the cap: later ones are dropped with one diagnostic.
    let mut css = String::new();
    for i in 0..MAX_FONT_FEATURE_VALUES_RULES + 2 {
        css.push_str(&format!(
            "@font-feature-values F{i} {{ @swash {{ a: 1 }} }}\n"
        ));
    }
    let s = parse_stylesheet(&css, Origin::Author);
    assert_eq!(s.font_feature_values_count(), MAX_FONT_FEATURE_VALUES_RULES);
    assert!(
        s.diagnostics()
            .iter()
            .any(|d| d.contains("@font-feature-values rule(s) dropped")),
        "{:?}",
        s.diagnostics()
    );

    // Families in the prelude: 64 is valid, 65 makes the rule invalid.
    let fams = |n: usize| {
        (0..n)
            .map(|i| format!("F{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let s = parse_stylesheet(
        &format!("@font-feature-values {} {{ @swash {{ a: 1 }} }}", fams(64)),
        Origin::Author,
    );
    assert_eq!(s.font_feature_values_count(), 1, "{:?}", s.diagnostics());
    assert_eq!(
        s.font_feature_values(Viewport::default())[0].families.len(),
        64
    );
    let s = parse_stylesheet(
        &format!("@font-feature-values {} {{ @swash {{ a: 1 }} }}", fams(65)),
        Origin::Author,
    );
    assert_eq!(s.font_feature_values_count(), 0);

    // Names per rule: the first 256 are kept, later ones are dropped.
    let mut body = String::from("@styleset {");
    for i in 0..MAX_FEATURE_NAMES + 4 {
        body.push_str(&format!("n{i}: 1;"));
    }
    body.push('}');
    let s = parse_stylesheet(
        &format!("@font-feature-values Demo {{ {body} }}"),
        Origin::Author,
    );
    assert_eq!(s.font_feature_values_count(), 1);
    let r = s.font_feature_values(Viewport::default())[0];
    assert_eq!(r.name_count(), MAX_FEATURE_NAMES);
    assert_eq!(r.styleset.get("n0"), Some(&[1][..]));
    assert_eq!(r.styleset.get("n255"), Some(&[1][..]));
    assert_eq!(r.styleset.get("n256"), None);

    // Indexes per declaration: 16 is valid, 17 is invalid (the name stays undefined).
    let list = |n: usize| (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join(" ");
    let s = parse_stylesheet(
        &format!(
            "@font-feature-values Demo {{ @styleset {{ ok: {}; bad: {}; }} }}",
            list(16),
            list(17)
        ),
        Origin::Author,
    );
    let r = s.font_feature_values(Viewport::default())[0];
    assert_eq!(r.styleset.get("ok").map(<[u32]>::len), Some(16));
    assert_eq!(r.styleset.get("bad"), None);

    // A name longer than 256 bytes is invalid.
    let long = "a".repeat(MAX_FEATURE_NAME_BYTES + 1);
    let ok = "a".repeat(MAX_FEATURE_NAME_BYTES);
    let s = parse_stylesheet(
        &format!("@font-feature-values Demo {{ @swash {{ {long}: 1; {ok}: 2; }} }}"),
        Origin::Author,
    );
    let r = s.font_feature_values(Viewport::default())[0];
    assert_eq!(r.swash.get(&long), None);
    assert_eq!(r.swash.get(&ok), Some(&[2][..]));
    assert_eq!(r.swash.len(), 1);
}

#[test]
fn font_variant_alternates_parses_and_serializes() {
    let s = one("");
    assert!(s.font_variant_alternates.is_normal());
    assert_eq!(value(&s, "font-variant-alternates"), "normal");
    assert!(s.font_variant_alternates_resolved.is_empty());
    assert!(features("font-variant-alternates: normal").is_empty());

    for (decl, want) in [
        (
            "font-variant-alternates: historical-forms",
            "historical-forms",
        ),
        (
            "font-variant-alternates: stylistic(tails)",
            "stylistic(tails)",
        ),
        (
            "font-variant-alternates: styleset(one, Two)",
            "styleset(one, Two)",
        ),
        (
            "font-variant-alternates: character-variant(g-foot)",
            "character-variant(g-foot)",
        ),
        ("font-variant-alternates: swash(fancy)", "swash(fancy)"),
        (
            "font-variant-alternates: ornaments(a-fleuron)",
            "ornaments(a-fleuron)",
        ),
        (
            "font-variant-alternates: annotation(circled)",
            "annotation(circled)",
        ),
    ] {
        let s = one(decl);
        assert_eq!(value(&s, "font-variant-alternates"), want, "{decl}");
        // The computed value is "as specified": the names stay, no rule is needed.
        assert!(!s.font_variant_alternates.is_normal(), "{decl}");
        assert!(s.font_variant_alternates_resolved.is_empty(), "{decl}");
    }

    // Canonical order and keyword case: keywords parse case-insensitively, names keep their case.
    let s = one(
        "font-variant-alternates: annotation(a) SWASH(b) character-variant(c) \
         styleset(d, e) HISTORICAL-FORMS stylistic(F)",
    );
    assert_eq!(
        value(&s, "font-variant-alternates"),
        "stylistic(F) historical-forms styleset(d, e) character-variant(c) swash(b) annotation(a)"
    );

    // `normal` after another value resets.
    let s = one("font-variant-alternates: swash(x); font-variant-alternates: normal");
    assert_eq!(value(&s, "font-variant-alternates"), "normal");
}

#[test]
fn font_variant_alternates_invalid_values_are_dropped() {
    for bad in [
        "none",
        "historical-forms historical-forms",
        "stylistic()",
        "stylistic(a, b)",
        "stylistic(a b)",
        "stylistic(a) stylistic(b)",
        "styleset()",
        "styleset(a,)",
        "styleset(a b)",
        "character-variant(a b)",
        "swash()",
        "swash(a, b)",
        "swash(a) swash(b)",
        "ornaments(a) ornaments(b)",
        "annotation(\"a\")",
        "annotation(1)",
        "unknown(a)",
        "normal swash(a)",
        "swash(a) normal",
        "10px",
        "swash(a",
        "styleset(a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q)",
        "",
    ] {
        let s = one(&format!(
            "font-variant-alternates: swash(keep); font-variant-alternates: {bad}"
        ));
        assert_eq!(value(&s, "font-variant-alternates"), "swash(keep)", "{bad}");
    }
    // Long names are invalid.
    let long = format!("stylistic({})", "a".repeat(MAX_FEATURE_NAME_BYTES + 1));
    let s = one(&format!(
        "font-variant-alternates: swash(keep); font-variant-alternates: {long}"
    ));
    assert_eq!(value(&s, "font-variant-alternates"), "swash(keep)");
}

#[test]
fn font_variant_shorthand_and_inheritance() {
    // The shorthand takes caps keywords and alternates components, any order, each once.
    let s = one("font-variant: small-caps swash(fancy)");
    assert_eq!(s.font_variant_caps, FontVariantCaps::SmallCaps);
    assert_eq!(value(&s, "font-variant-alternates"), "swash(fancy)");
    let s = one("font-variant: swash(fancy) all-small-caps");
    assert_eq!(s.font_variant_caps, FontVariantCaps::AllSmallCaps);
    assert_eq!(value(&s, "font-variant-alternates"), "swash(fancy)");
    assert_eq!(value(&s, "font-variant"), "all-small-caps swash(fancy)");
    // Shorthand resets the other longhand to its initial value.
    let s = one("font-variant-alternates: swash(x); font-variant: small-caps");
    assert_eq!(value(&s, "font-variant-alternates"), "normal");
    let s = one("font-variant-caps: small-caps; font-variant: swash(x)");
    assert_eq!(s.font_variant_caps, FontVariantCaps::Normal);
    let s = one("font-variant-alternates: swash(x); font-variant: normal");
    assert_eq!(value(&s, "font-variant-alternates"), "normal");
    // Invalid shorthand values are dropped.
    for bad in [
        "small-caps small-caps",
        "swash(a) swash(b)",
        "small-caps normal",
        "swash(a) historical-forms historical-forms",
    ] {
        let s = one(&format!("font-variant: swash(keep); font-variant: {bad}"));
        assert_eq!(value(&s, "font-variant-alternates"), "swash(keep)", "{bad}");
    }
    // `none` is valid alone and resets the alternates.
    let s = one("font-variant-alternates: swash(keep); font-variant: none");
    assert_eq!(value(&s, "font-variant-alternates"), "normal");

    // Inherited, reset by `initial` and by the `font` shorthand; the font shorthand's computed
    // value is empty while an alternate is set.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[("style", "font-variant-alternates: annotation(circled)")],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let reset = el(
        &mut d,
        outer,
        "p",
        &[("style", "font-variant-alternates: initial")],
    );
    let short = el(&mut d, outer, "p", &[("style", "font: 16px serif")]);
    let own = el(
        &mut d,
        outer,
        "p",
        &[("style", "font-variant-alternates: inherit")],
    );
    let st = compute_styles(&d, &[]);
    for n in [inner, own] {
        assert_eq!(
            value(st.get(n).unwrap(), "font-variant-alternates"),
            "annotation(circled)"
        );
    }
    for n in [reset, short] {
        assert_eq!(
            value(st.get(n).unwrap(), "font-variant-alternates"),
            "normal"
        );
    }
    let s = one("font-variant-alternates: swash(x)");
    assert_eq!(value(&s, "font"), "");
    // `var()` substitution works too.
    let s = one("--alt: ornaments(f); font-variant-alternates: var(--alt)");
    assert_eq!(value(&s, "font-variant-alternates"), "ornaments(f)");
}

#[test]
fn rules_resolve_to_feature_tags_per_family() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let a = el(&mut d, body, "p", &[("class", "a")]);
    let child_same = el(&mut d, a, "span", &[]);
    let child_other = el(
        &mut d,
        a,
        "span",
        &[("style", "font-family: \"Other Font\"")],
    );
    let b = el(&mut d, body, "p", &[("class", "b")]);
    let lower = el(&mut d, body, "p", &[("class", "lower")]);
    let missing_first = el(&mut d, body, "p", &[("class", "missing")]);
    let settings = el(&mut d, body, "p", &[("class", "settings")]);
    let chained = el(&mut d, body, "p", &[("class", "chained")]);
    let generic = el(&mut d, body, "p", &[("class", "generic")]);
    let s = parse_stylesheet(
        r#"
        @font-feature-values Demo {
            @stylistic { fancy: 2; }
            @styleset { sets: 1 20 100 0; }
            @character-variant { cv-a: 5; cv-b: 12 3; cv-zero: 0 1; cv-big: 100; }
            @swash { swish: 2; }
            @ornaments { fleur: 3; }
            @annotation { circle: 4; }
        }
        @font-feature-values "Other Font" {
            @styleset { sets: 2; }
            @swash { swish: 4; }
        }
        @font-feature-values "Chain Font" { @stylistic { fancy: 7; } }
        @font-feature-values "Chain Font" { @stylistic { fancy: 9; } }
        .a {
            font-family: Demo, serif;
            font-variant-alternates: stylistic(fancy) styleset(sets)
                character-variant(cv-a, cv-b, cv-zero, cv-big) swash(swish)
                ornaments(fleur) annotation(circle) historical-forms;
        }
        .b { font-family: "Other Font", serif; font-variant-alternates: stylistic(fancy) styleset(sets) swash(swish) ornaments(fleur); }
        .lower { font-family: demo, serif; font-variant-alternates: swash(swish); }
        .missing { font-family: Nowhere, Demo; font-variant-alternates: swash(swish); }
        .settings { font-family: Demo; font-variant-alternates: stylistic(fancy); font-feature-settings: 'salt' 9; }
        .chained { font-family: "Chain Font"; font-variant-alternates: stylistic(fancy); }
        .generic { font-family: serif; font-variant-alternates: stylistic(fancy); }
        "#,
        Origin::Author,
    );
    let st = compute_styles(&d, &[&s]);
    let tags = |n: NodeId| -> Vec<(String, u32)> {
        st.get(n)
            .unwrap()
            .font_features()
            .into_iter()
            .map(|f| (String::from_utf8(f.tag.to_vec()).unwrap(), f.value))
            .collect()
    };
    // Canonical resolution order: stylistic, historical-forms, styleset, character-variant,
    // swash (swsh and cswh), ornaments, annotation. Out-of-range styleset/character-variant
    // indexes (0 and 100) enable no feature.
    let demo = f(&[
        ("salt", 2),
        ("hist", 1),
        ("ss01", 1),
        ("ss20", 1),
        ("cv05", 1),
        ("cv12", 3),
        ("swsh", 2),
        ("cswh", 2),
        ("ornm", 3),
        ("nalt", 4),
    ]);
    assert_eq!(tags(a), demo);
    // The inherited style resolves against the element's own family.
    assert_eq!(tags(child_same), demo);
    let other = f(&[("hist", 1), ("ss02", 1), ("swsh", 4), ("cswh", 4)]);
    assert_eq!(tags(child_other), other);
    // Names defined only for the other family add nothing.
    assert_eq!(tags(b), f(&[("ss02", 1), ("swsh", 4), ("cswh", 4)]));
    // Family matching ignores ASCII case; a family without the rule is skipped.
    assert_eq!(tags(lower), f(&[("swsh", 2), ("cswh", 2)]));
    assert_eq!(tags(missing_first), f(&[("swsh", 2), ("cswh", 2)]));
    // font-feature-settings comes last and wins for the same tag.
    assert_eq!(tags(settings), f(&[("salt", 2), ("salt", 9)]));
    // Later rules win for the same family and name.
    assert_eq!(tags(chained), f(&[("salt", 9)]));
    // Generic families never match a named rule.
    assert!(tags(generic).is_empty());
}

#[test]
fn resolution_features_come_after_numerics_and_before_feature_settings() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let p = el(&mut d, html, "p", &[]);
    let s = parse_stylesheet(
        "@font-feature-values Demo { @swash { x: 2; } }\n\
         p { font-family: Demo; font-variant-alternates: swash(x); \
             font-variant-numeric: tabular-nums; font-feature-settings: 'swsh' 0; }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[&s]);
    let feat: Vec<(String, u32)> = st
        .get(p)
        .unwrap()
        .font_features()
        .into_iter()
        .map(|f| (String::from_utf8(f.tag.to_vec()).unwrap(), f.value))
        .collect();
    assert_eq!(
        feat,
        f(&[("tnum", 1), ("swsh", 2), ("cswh", 2), ("swsh", 0)])
    );
}

#[test]
fn resolution_stops_at_the_feature_cap_and_skips_bad_indexes() {
    let mut names = Vec::new();
    for i in 0..MAX_ALTERNATE_REFS {
        names.push(format!("n{i}"));
    }
    let mut blocks = String::new();
    for n in &names {
        // 16 indexes per name, all valid style sets.
        let list = (1..=16)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        blocks.push_str(&format!("{n}: {list};"));
    }
    let css = format!(
        "@font-feature-values Demo {{ @styleset {{ {blocks} }} }}\n\
         p {{ font-family: Demo; font-variant-alternates: styleset({}); }}",
        names.join(", ")
    );
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let p = el(&mut d, html, "p", &[]);
    let s = parse_stylesheet(&css, Origin::Author);
    let st = compute_styles(&d, &[&s]);
    let feat = st.get(p).unwrap().font_features();
    assert_eq!(feat.len(), MAX_ALTERNATE_FEATURES);
    assert!(
        feat.iter()
            .all(|f| &f.tag[..2] == b"ss" && f.value == 1 && f.range.is_none())
    );
    // A huge index is kept in the parsed rule but enables no feature.
    // A huge index is kept in the parsed rule but enables no feature.
    let s = parse_stylesheet(
        "@font-feature-values Demo { @styleset { big: 99999999999999999999; } @character-variant { big: 99999999999999999999; } }",
        Origin::Author,
    );
    let r = s.font_feature_values(Viewport::default())[0];
    assert_eq!(r.styleset.get("big"), Some(&[u32::MAX][..]));
    assert_eq!(r.character_variant.get("big"), Some(&[u32::MAX][..]));
}

#[test]
fn robustness_handles_malformed_and_huge_input() {
    // Unclosed and truncated rules never panic and stay bounded.
    for bad in [
        "@font-feature-values",
        "@font-feature-values Demo",
        "@font-feature-values Demo {",
        "@font-feature-values Demo { @swash {",
        "@font-feature-values Demo { @swash { a: 1",
        "@font-feature-values Demo { @swash a: 1 }",
        "@font-feature-values \"Demo { @swash { a: 1 } }",
        "@font-feature-values Demo { @swash { a: 1 } } @font-feature-values Demo { @swash {",
        "@font-feature-values Demo { @swash { a: (1) } }",
        "@font-feature-values Demo { @swash { a: 1 } } } } }",
        "@font-feature-values ((((( Demo { @swash { a: 1 } }",
        "@font-feature-values Demo { @swash { } }",
    ] {
        let s = parse_stylesheet(bad, Origin::Author);
        assert!(s.font_feature_values_count() <= 2, "{bad}");
        let _ = s.diagnostics();
    }
    let deep = "@font-feature-values Demo ".to_string() + &"{".repeat(2000);
    let s = parse_stylesheet(&deep, Origin::Author);
    assert!(s.font_feature_values_count() <= 1);
    if let Some(r) = s.font_feature_values(Viewport::default()).first() {
        assert_eq!(r.name_count(), 0);
    }

    // Many rules with many families and names parse in linear time and stay at the caps.
    let families = (0..MAX_FEATURE_FAMILIES)
        .map(|i| format!("F{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let names = (0..MAX_FEATURE_NAMES + 1)
        .map(|i| format!("n{i}: 1;"))
        .collect::<Vec<_>>()
        .join(" ");
    let rule = format!(
        "@font-feature-values {families} {{ @styleset {{ {names} }} @swash {{ x: 1 2 3; }} }}\n"
    );
    let css = rule.repeat(MAX_FONT_FEATURE_VALUES_RULES + 20);
    let s = parse_stylesheet(&css, Origin::Author);
    assert_eq!(s.font_feature_values_count(), MAX_FONT_FEATURE_VALUES_RULES);
    let r = s.font_feature_values(Viewport::default())[0];
    assert_eq!(r.name_count(), MAX_FEATURE_NAMES);
    assert_eq!(r.swash.get("x"), None);

    // A declaration with many tokens is not accepted.
    let many = format!(
        "@font-feature-values Demo {{ @styleset {{ a: {}; }} }}",
        (0..10_000).map(|_| "1").collect::<Vec<_>>().join(" ")
    );
    let s = parse_stylesheet(&many, Origin::Author);
    assert_eq!(
        s.font_feature_values(Viewport::default())[0]
            .styleset
            .get("a"),
        None
    );
    // A value with too many name references is invalid.
    let refs = (0..MAX_ALTERNATE_REFS + 1)
        .map(|i| format!("n{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let s = one(&format!(
        "font-variant-alternates: swash(ok); font-variant-alternates: styleset({refs})"
    ));
    assert_eq!(value(&s, "font-variant-alternates"), "swash(ok)");
}

#[test]
fn layer_order_is_shared_across_sheets_and_compares_each_name() {
    let (d, n) =
        skeleton("font-family: Demo; font-variant-alternates: stylistic(fancy) styleset(extra)");
    let a = parse_stylesheet(
        "@layer low, high; @layer high { @font-feature-values Demo { @stylistic {fancy:4} } }",
        Origin::Author,
    );
    let b = parse_stylesheet(
        "@layer low { @font-feature-values Demo { @stylistic {fancy:2} @styleset {extra:7} } }",
        Origin::Author,
    );
    let c = parse_stylesheet(
        "@font-feature-values Demo { @stylistic {fancy:6} }",
        Origin::Author,
    );
    for (sheets, expected) in [(vec![&a, &b], 4), (vec![&c, &a, &b], 6)] {
        let styles = compute_styles(&d, &sheets);
        let tags = styles.get(n).unwrap().font_features();
        assert!(
            tags.iter()
                .any(|f| f.tag == *b"salt" && f.value == expected),
            "{tags:?}"
        );
        assert!(
            tags.iter().any(|f| f.tag == *b"ss07" && f.value == 1),
            "{tags:?}"
        );
    }
}
