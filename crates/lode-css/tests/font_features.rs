//! `font-feature-settings`, `font-variant-ligatures`, `font-variant-numeric`,
//! `font-variant-east-asian`, `font-variant-position` and the `font-variant` shorthand: parsing,
//! inheritance, the `font` shorthand reset and the OpenType feature list of a computed style.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn one(decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", decl)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

fn features(decl: &str) -> Vec<(String, u32)> {
    one(decl)
        .font_features()
        .into_iter()
        .map(|f| (String::from_utf8(f.tag.to_vec()).unwrap(), f.value))
        .collect()
}

fn flat(s: &ComputedStyle) -> Vec<([u8; 4], u32)> {
    s.font_features().iter().map(|f| (f.tag, f.value)).collect()
}

fn f(list: &[(&str, u32)]) -> Vec<(String, u32)> {
    list.iter().map(|&(t, v)| (t.to_string(), v)).collect()
}

#[test]
fn initial_values_make_no_features() {
    let s = one("");
    assert_eq!(s.font_variant_ligatures, FontVariantLigatures::default());
    assert_eq!(s.font_variant_numeric, FontVariantNumeric::default());
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Normal);
    assert!(s.font_feature_settings.is_empty());
    assert!(s.font_features().is_empty());
    for d in [
        "font-feature-settings: normal",
        "font-variant-ligatures: normal",
        "font-variant-numeric: NORMAL",
    ] {
        assert!(features(d).is_empty(), "{d}");
    }
}

#[test]
fn feature_settings_values() {
    assert_eq!(
        features("font-feature-settings: 'liga' 0"),
        f(&[("liga", 0)])
    );
    assert_eq!(
        features("font-feature-settings: \"liga\""),
        f(&[("liga", 1)])
    );
    assert_eq!(
        features("font-feature-settings: \"liga\" on, \"dlig\" OFF, \"ss01\" 3"),
        f(&[("liga", 1), ("dlig", 0), ("ss01", 3)])
    );
    // Tags are case-sensitive, may contain spaces and punctuation.
    assert_eq!(
        features("font-feature-settings: 'AbC ', '~~~~'"),
        f(&[("AbC ", 1), ("~~~~", 1)])
    );
    // Huge values saturate; later duplicates stay in order.
    assert_eq!(
        features("font-feature-settings: 'ss01' 99999999999, 'ss01' 0"),
        f(&[("ss01", u32::MAX), ("ss01", 0)])
    );
    // `normal` after another declaration resets.
    assert!(features("font-feature-settings: 'liga' 0; font-feature-settings: normal").is_empty());
}

#[test]
fn feature_settings_invalid_values_are_dropped() {
    for bad in [
        "none",
        "liga",
        "'lig'",
        "'ligas'",
        "''",
        "'li\u{e9}a'",
        "'li\u{7f}a'",
        "'liga' -1",
        "'liga' 1.5",
        "'liga' yes",
        "'liga' on off",
        "'liga',",
        ",'liga'",
        "'liga',,'dlig'",
        "'liga' 1 'dlig' 0",
        "normal, 'liga'",
        "10px",
        "",
    ] {
        assert_eq!(
            features(&format!(
                "font-feature-settings: 'kern' 0; font-feature-settings: {bad}"
            )),
            f(&[("kern", 0)]),
            "{bad}"
        );
    }
}

#[test]
fn feature_settings_cap_is_32() {
    let list = |n: usize| {
        (0..n)
            .map(|i| format!("'f{:03}'", i))
            .collect::<Vec<_>>()
            .join(",")
    };
    assert_eq!(MAX_FONT_FEATURES, 32);
    let s = one(&format!("font-feature-settings: {}", list(32)));
    assert_eq!(s.font_feature_settings.len(), 32);
    // 33 makes the whole declaration invalid, so the earlier value stays.
    let s = one(&format!(
        "font-feature-settings: 'kern' 0; font-feature-settings: {}",
        list(33)
    ));
    assert_eq!(s.font_feature_settings.len(), 1);
    assert_eq!(s.font_feature_settings[0].tag, *b"kern");
    let s = one(&format!("font-feature-settings: {}", list(5000)));
    assert!(s.font_feature_settings.is_empty());
}

#[test]
fn feature_settings_ranges_parse_and_serialize() {
    let s = one("font-feature-settings: 'liga' 65 90");
    assert_eq!(
        s.font_feature_settings,
        [FontFeatureSetting {
            tag: *b"liga",
            value: 1,
            range: Some((65, 90))
        }]
    );
    assert_eq!(
        computed_property_value(&s, "font-feature-settings", None).unwrap(),
        "\"liga\" 65 90"
    );
    assert_eq!(
        features("font-feature-settings: 'dlig' off 48 57, 'smcp' 2 65 122"),
        f(&[("dlig", 0), ("smcp", 2)])
    );
    let s = one("font-feature-settings: 'smcp' 2 65 122");
    assert_eq!(s.font_feature_settings[0].range, Some((65, 122)));
    assert_eq!(
        computed_property_value(&s, "font-feature-settings", None).unwrap(),
        "\"smcp\" 2 65 122"
    );
    // Boundaries of Unicode.
    let s = one("font-feature-settings: 'liga' 0 1114111");
    assert_eq!(
        s.font_feature_settings[0].range,
        Some((0, MAX_UNICODE_CODE_POINT))
    );
    // Ranges are inherited like any other setting.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[("style", "font-feature-settings: 'tnum' 49 57")],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let st = compute_styles(&d, &[]);
    assert_eq!(
        st.get(inner).unwrap().font_features(),
        st.get(outer).unwrap().font_features()
    );
    assert_eq!(
        st.get(inner).unwrap().font_features()[0].range,
        Some((49, 57))
    );
}

#[test]
fn feature_settings_ranges_invalid_values_are_dropped() {
    for bad in [
        "'liga' 90 65",
        "'liga' 0 65 64",
        "'liga' 0 1114112",
        "'liga' 1114112 1114112",
        "'liga' -1 5",
        "'liga' 1.5 5",
        "'liga' 1 2.5",
        "'liga' on 65",
        "'liga' 65 on",
        "'liga' 1 2 3 4",
        "'liga' 65 90 'dlig'",
    ] {
        let s = one(&format!(
            "font-feature-settings: 'kern' 0; font-feature-settings: {bad}"
        ));
        assert_eq!(flat(&s), vec![(*b"kern", 0)], "{bad}");
    }
    // The 32-entry cap counts ranged entries too.
    let list = (0..33)
        .map(|i| format!("'f{:03}' 0 100", i))
        .collect::<Vec<_>>()
        .join(",");
    let s = one(&format!(
        "font-feature-settings: 'kern' 0; font-feature-settings: {list}"
    ));
    assert_eq!(s.font_feature_settings.len(), 1);
}

#[test]
fn ligature_keywords_make_features() {
    assert_eq!(
        features("font-variant-ligatures: no-common-ligatures"),
        f(&[("liga", 0), ("clig", 0)])
    );
    assert_eq!(
        features("font-variant-ligatures: common-ligatures"),
        f(&[("liga", 1), ("clig", 1)])
    );
    assert_eq!(
        features("font-variant-ligatures: discretionary-ligatures"),
        f(&[("dlig", 1)])
    );
    assert_eq!(
        features("font-variant-ligatures: no-discretionary-ligatures"),
        f(&[("dlig", 0)])
    );
    assert_eq!(
        features("font-variant-ligatures: historical-ligatures"),
        f(&[("hlig", 1)])
    );
    assert_eq!(
        features("font-variant-ligatures: no-historical-ligatures"),
        f(&[("hlig", 0)])
    );
    assert_eq!(
        features("font-variant-ligatures: contextual"),
        f(&[("calt", 1)])
    );
    assert_eq!(
        features("font-variant-ligatures: no-contextual"),
        f(&[("calt", 0)])
    );
    // Any order, any combination of groups.
    assert_eq!(
        features("font-variant-ligatures: NO-CONTEXTUAL historical-ligatures no-common-ligatures"),
        f(&[("liga", 0), ("clig", 0), ("hlig", 1), ("calt", 0)])
    );
    // `none` turns every kind off.
    assert_eq!(
        features("font-variant-ligatures: none"),
        f(&[
            ("liga", 0),
            ("clig", 0),
            ("dlig", 0),
            ("hlig", 0),
            ("calt", 0)
        ])
    );
}

#[test]
fn ligature_invalid_values_are_dropped() {
    for bad in [
        "none common-ligatures",
        "normal contextual",
        "common-ligatures no-common-ligatures",
        "contextual contextual",
        "no-contextual contextual",
        "ligatures",
        "common",
        "10px",
        "'liga'",
        "common-ligatures, contextual",
        "",
    ] {
        assert_eq!(
            features(&format!(
                "font-variant-ligatures: no-contextual; font-variant-ligatures: {bad}"
            )),
            f(&[("calt", 0)]),
            "{bad}"
        );
    }
}

#[test]
fn numeric_keywords_make_features() {
    for (kw, tag) in [
        ("lining-nums", "lnum"),
        ("oldstyle-nums", "onum"),
        ("proportional-nums", "pnum"),
        ("tabular-nums", "tnum"),
        ("diagonal-fractions", "frac"),
        ("stacked-fractions", "afrc"),
        ("ordinal", "ordn"),
        ("slashed-zero", "zero"),
    ] {
        assert_eq!(
            features(&format!("font-variant-numeric: {kw}")),
            f(&[(tag, 1)]),
            "{kw}"
        );
    }
    // One of each group, in any order; features come in a fixed order.
    assert_eq!(
        features(
            "font-variant-numeric: slashed-zero Stacked-Fractions tabular-nums oldstyle-nums ordinal"
        ),
        f(&[
            ("onum", 1),
            ("tnum", 1),
            ("afrc", 1),
            ("ordn", 1),
            ("zero", 1)
        ])
    );
}

#[test]
fn numeric_invalid_values_are_dropped() {
    for bad in [
        "none",
        "lining-nums oldstyle-nums",
        "tabular-nums proportional-nums",
        "diagonal-fractions stacked-fractions",
        "ordinal ordinal",
        "slashed-zero slashed-zero",
        "normal ordinal",
        "tabular",
        "10px",
        "",
    ] {
        assert_eq!(
            features(&format!(
                "font-variant-numeric: ordinal; font-variant-numeric: {bad}"
            )),
            f(&[("ordn", 1)]),
            "{bad}"
        );
    }
}

#[test]
fn settings_come_last_so_they_win() {
    assert_eq!(
        features(
            "font-variant-ligatures: no-common-ligatures; font-variant-numeric: tabular-nums; \
             font-feature-settings: 'liga' 1, 'zero'"
        ),
        f(&[
            ("liga", 0),
            ("clig", 0),
            ("tnum", 1),
            ("liga", 1),
            ("zero", 1)
        ])
    );
}

#[test]
fn all_three_are_inherited_and_reset_by_initial() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "font-variant-ligatures: none; font-variant-numeric: tabular-nums; \
             font-feature-settings: 'ss01'",
        )],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let reset = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "font-variant-ligatures: initial; font-variant-numeric: initial; \
             font-feature-settings: initial",
        )],
    );
    let own = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "font-variant-ligatures: inherit; font-feature-settings: normal",
        )],
    );
    let st = compute_styles(&d, &[]);
    let inner = st.get(inner).unwrap();
    assert_eq!(
        inner.font_features(),
        st.get(outer).unwrap().font_features()
    );
    assert_eq!(inner.font_feature_settings.len(), 1);
    assert!(st.get(reset).unwrap().font_features().is_empty());
    let own = st.get(own).unwrap();
    assert_eq!(own.font_variant_ligatures.common, Some(false));
    assert!(own.font_feature_settings.is_empty());
    assert_eq!(
        own.font_variant_numeric.spacing,
        Some(NumericSpacing::Tabular)
    );
}

#[test]
fn font_shorthand_resets_them() {
    let s = one(
        "font-variant-ligatures: none; font-variant-numeric: ordinal; \
         font-feature-settings: 'liga' 0; font: 16px serif",
    );
    assert!(s.font_features().is_empty());
}

#[test]
fn author_stylesheet_rules_apply() {
    let sheet = parse_stylesheet(
        "p { font-feature-settings: 'liga' 0, 'bad' 'x' }
         p { font-variant-ligatures: no-common-ligatures }",
        Origin::Author,
    );
    assert_eq!(sheet.rule_count(), 2);
    assert_eq!(sheet.diagnostics().len(), 1, "{:?}", sheet.diagnostics());
}

#[test]
fn kerning_keywords_make_the_kern_feature() {
    assert_eq!(features("font-kerning: normal"), f(&[("kern", 1)]));
    assert_eq!(features("font-kerning: NONE"), f(&[("kern", 0)]));
    // `auto` (the initial value) leaves the font's own kerning alone.
    assert!(features("font-kerning: auto").is_empty());
}

#[test]
fn kerning_invalid_values_are_dropped() {
    for bad in ["business", "1", "auto normal", "none auto", ""] {
        let s = one(&format!("font-kerning: none; font-kerning: {bad}"));
        assert_eq!(s.font_kerning, FontKerning::None, "{bad}");
    }
}

#[test]
fn kerning_comes_first_so_settings_win() {
    assert_eq!(
        features("font-kerning: none; font-feature-settings: 'kern' 1"),
        f(&[("kern", 0), ("kern", 1)])
    );
    assert_eq!(
        features("font-feature-settings: 'kern' 0; font-kerning: normal"),
        f(&[("kern", 1), ("kern", 0)])
    );
}

#[test]
fn kerning_is_inherited_and_reset_by_initial_and_the_font_shorthand() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(&mut d, body, "div", &[("style", "font-kerning: none")]);
    let inner = el(&mut d, outer, "p", &[]);
    let reset = el(&mut d, outer, "p", &[("style", "font-kerning: initial")]);
    let short = el(&mut d, outer, "p", &[("style", "font: 16px serif")]);
    let st = compute_styles(&d, &[]);
    assert_eq!(st.get(inner).unwrap().font_kerning, FontKerning::None);
    assert_eq!(st.get(reset).unwrap().font_kerning, FontKerning::Auto);
    assert_eq!(st.get(short).unwrap().font_kerning, FontKerning::Auto);
    assert!(st.get(short).unwrap().font_features().is_empty());
}

#[test]
fn east_asian_keywords_make_features() {
    for (kw, tag) in [
        ("jis78", "jp78"),
        ("jis83", "jp83"),
        ("jis90", "jp90"),
        ("jis04", "jp04"),
        ("simplified", "smpl"),
        ("traditional", "trad"),
        ("full-width", "fwid"),
        ("proportional-width", "pwid"),
        ("ruby", "ruby"),
    ] {
        assert_eq!(
            features(&format!("font-variant-east-asian: {kw}")),
            f(&[(tag, 1)]),
            "{kw}"
        );
    }
    // One of each group plus `ruby`, in any order; features come in a fixed order.
    assert_eq!(
        features("font-variant-east-asian: RUBY Proportional-Width traditional"),
        f(&[("trad", 1), ("pwid", 1), ("ruby", 1)])
    );
    assert!(features("font-variant-east-asian: normal").is_empty());
    assert!(features("font-variant-east-asian: NORMAL").is_empty());
}

#[test]
fn east_asian_invalid_values_are_dropped() {
    for bad in [
        "none",
        "jis78 jis83",
        "jis04 simplified traditional",
        "full-width proportional-width",
        "ruby ruby",
        "normal ruby",
        "jis78 normal",
        "full width",
        "proportional",
        "10px",
        "jis78, ruby",
        "",
    ] {
        assert_eq!(
            features(&format!(
                "font-variant-east-asian: ruby; font-variant-east-asian: {bad}"
            )),
            f(&[("ruby", 1)]),
            "{bad}"
        );
    }
}

#[test]
fn position_keywords_make_features() {
    assert_eq!(features("font-variant-position: sub"), f(&[("subs", 1)]));
    assert_eq!(features("font-variant-position: SUPER"), f(&[("sups", 1)]));
    assert!(features("font-variant-position: normal").is_empty());
    assert!(features("font-variant-position: Normal").is_empty());
}

#[test]
fn position_invalid_values_are_dropped() {
    for bad in [
        "sup",
        "bottom",
        "sub super",
        "super sub",
        "normal sub",
        "sub normal",
        "subs",
        "10px",
        "",
    ] {
        assert_eq!(
            features(&format!(
                "font-variant-position: sub; font-variant-position: {bad}"
            )),
            f(&[("subs", 1)]),
            "{bad}"
        );
    }
}

#[test]
fn east_asian_and_position_come_before_settings() {
    assert_eq!(
        features(
            "font-variant-east-asian: jis78 ruby; font-variant-position: super; \
             font-feature-settings: 'jp78' 0, 'sups' 0"
        ),
        f(&[
            ("jp78", 1),
            ("ruby", 1),
            ("sups", 1),
            ("jp78", 0),
            ("sups", 0)
        ])
    );
}

#[test]
fn font_variant_shorthand_sets_east_asian_and_position() {
    assert_eq!(
        features("font-variant: jis78 super"),
        f(&[("jp78", 1), ("sups", 1)])
    );
    assert_eq!(
        features("font-variant: super small-caps full-width ruby traditional"),
        f(&[("trad", 1), ("fwid", 1), ("ruby", 1), ("sups", 1)])
    );
    let s = one("font-variant: jis78 sub");
    assert_eq!(s.font_variant_caps, FontVariantCaps::Normal);
    assert_eq!(s.font_variant_position, FontVariantPosition::Sub);
    assert_eq!(
        s.font_variant_east_asian,
        FontVariantEastAsian {
            variant: Some(EastAsianVariant::Jis78),
            width: None,
            ruby: false
        }
    );
    // `font-variant` resets the sub-properties it does not set.
    let s = one(
        "font-variant-east-asian: traditional ruby; font-variant-position: super; \
         font-variant: all-small-caps",
    );
    assert_eq!(s.font_variant_caps, FontVariantCaps::AllSmallCaps);
    assert_eq!(s.font_variant_east_asian, FontVariantEastAsian::default());
    assert_eq!(s.font_variant_position, FontVariantPosition::Normal);
    assert!(s.font_features().is_empty());
    // `normal` resets all three; invalid values leave the earlier style.
    let s = one("font-variant: small-caps jis78 sub; font-variant: normal");
    assert_eq!(s.font_variant_caps, FontVariantCaps::Normal);
    assert_eq!(s.font_variant_east_asian, FontVariantEastAsian::default());
    assert_eq!(s.font_variant_position, FontVariantPosition::Normal);
    assert!(s.font_features().is_empty());
    for bad in [
        "jis78 jis83",
        "sub super",
        "small-caps all-small-caps",
        "normal jis78",
        "jis78 none",
        "ligatures",
        "petite-caps unicase",
        "ruby ruby",
        "",
    ] {
        let s = one(&format!("font-variant: jis78 sub; font-variant: {bad}"));
        assert_eq!(
            s.font_variant_east_asian,
            FontVariantEastAsian {
                variant: Some(EastAsianVariant::Jis78),
                width: None,
                ruby: false
            },
            "{bad}"
        );
        assert_eq!(s.font_variant_position, FontVariantPosition::Sub, "{bad}");
    }
}

#[test]
fn font_variant_shorthand_sets_ligatures_and_numeric() {
    assert_eq!(
        features("font-variant: no-common-ligatures"),
        f(&[("liga", 0), ("clig", 0)])
    );
    assert_eq!(
        features("font-variant: common-ligatures tabular-nums"),
        f(&[("liga", 1), ("clig", 1), ("tnum", 1)])
    );
    // Any order, any combination of groups; the feature list keeps its canonical order.
    assert_eq!(
        features("font-variant: ordinal contextual historical-ligatures"),
        f(&[("hlig", 1), ("calt", 1), ("ordn", 1)])
    );
    assert_eq!(
        features("font-variant: NO-CONTEXTUAL oldstyle-nums diagonal-fractions slashed-zero"),
        f(&[("calt", 0), ("onum", 1), ("frac", 1), ("zero", 1)])
    );
    // `none` turns every ligature off and must stand alone (CSS Fonts 4 §6.1).
    assert_eq!(
        features("font-variant: none"),
        f(&[
            ("liga", 0),
            ("clig", 0),
            ("dlig", 0),
            ("hlig", 0),
            ("calt", 0)
        ])
    );
    let s = one("font-variant: NONE");
    assert_eq!(s.font_variant_caps, FontVariantCaps::Normal);
    assert_eq!(s.font_variant_numeric, FontVariantNumeric::default());
    // Computed values and serialization.
    let s = one("font-variant: common-ligatures ordinal");
    assert_eq!(
        computed_property_value(&s, "font-variant", None).unwrap(),
        "common-ligatures ordinal"
    );
    let s = one("font-variant: no-common-ligatures no-discretionary-ligatures small-caps");
    assert_eq!(
        computed_property_value(&s, "font-variant", None).unwrap(),
        "no-common-ligatures no-discretionary-ligatures small-caps"
    );
    let s = one("font-variant: none");
    assert_eq!(
        computed_property_value(&s, "font-variant", None).unwrap(),
        "none"
    );
    let s = one("font-variant: lining-nums tabular-nums");
    assert_eq!(
        computed_property_value(&s, "font-variant", None).unwrap(),
        "lining-nums tabular-nums"
    );
    // A serialized value parses back to the same longhands.
    for v in [
        "none",
        "common-ligatures ordinal",
        "contextual historical-ligatures",
        "lining-nums tabular-nums diagonal-fractions slashed-zero",
    ] {
        let a = one(&format!("font-variant: {v}"));
        let text = computed_property_value(&a, "font-variant", None).unwrap();
        let b = one(&format!("font-variant: {text}"));
        assert_eq!(a.font_variant_ligatures, b.font_variant_ligatures, "{v}");
        assert_eq!(a.font_variant_numeric, b.font_variant_numeric, "{v}");
        assert_eq!(a.font_variant_caps, b.font_variant_caps, "{v}");
    }
    // Omitted groups reset; `normal` resets everything.
    let s = one(
        "font-variant-ligatures: none; font-variant-numeric: ordinal; \
         font-variant-east-asian: jis78; font-variant: small-caps",
    );
    assert_eq!(s.font_variant_ligatures, FontVariantLigatures::default());
    assert_eq!(s.font_variant_numeric, FontVariantNumeric::default());
    assert!(s.font_feature_settings.is_empty());
    let s =
        one("font-variant-ligatures: none; font-variant-numeric: ordinal; font-variant: normal");
    assert_eq!(s.font_variant_ligatures, FontVariantLigatures::default());
    assert_eq!(s.font_variant_numeric, FontVariantNumeric::default());
}

#[test]
fn font_variant_shorthand_ligature_and_numeric_invalid_values_are_dropped() {
    for bad in [
        "common-ligatures no-common-ligatures",
        "common-ligatures common-ligatures",
        "none common-ligatures",
        "common-ligatures none",
        "none none",
        "none small-caps",
        "none proportional-nums",
        "NONE small-caps",
        "no-contextual contextual",
        "ordinal ordinal",
        "slashed-zero slashed-zero",
        "lining-nums oldstyle-nums",
        "proportional-nums tabular-nums",
        "diagonal-fractions stacked-fractions",
        "normal small-caps",
        "small-caps normal",
        "none normal",
        "common-ligatures, ordinal",
        "'liga'",
        "10px",
        "ligatures",
        "numerics",
    ] {
        let s = one(&format!(
            "font-variant: contextual ordinal; font-variant: {bad}"
        ));
        assert_eq!(flat(&s), vec![(*b"calt", 1), (*b"ordn", 1)], "{bad}");
    }
    // A huge keyword list is rejected in linear time and leaves the earlier value alone.
    let long = "common-ligatures ".repeat(5000);
    let start = std::time::Instant::now();
    let s = one(&format!("font-variant: ordinal; font-variant: {long}"));
    assert_eq!(flat(&s), vec![(*b"ordn", 1)]);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn font_variant_shorthand_ligatures_and_numeric_are_inherited_and_reset() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "font-variant: no-discretionary-ligatures oldstyle-nums",
        )],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let shorten = el(&mut d, outer, "p", &[("style", "font: 16px serif")]);
    let reset = el(&mut d, outer, "p", &[("style", "font-variant: initial")]);
    let inherits = el(&mut d, outer, "p", &[("style", "font-variant: inherit")]);
    let st = compute_styles(&d, &[]);
    let outer = st.get(outer).unwrap();
    assert_eq!(
        outer.font_variant_ligatures,
        FontVariantLigatures {
            common: None,
            discretionary: Some(false),
            historical: None,
            contextual: None,
        }
    );
    assert_eq!(
        outer.font_variant_numeric,
        FontVariantNumeric {
            figure: Some(NumericFigure::Oldstyle),
            spacing: None,
            fraction: None,
            ordinal: false,
            slashed_zero: false,
        }
    );
    let inner = st.get(inner).unwrap();
    assert_eq!(inner.font_variant_ligatures, outer.font_variant_ligatures);
    assert_eq!(inner.font_variant_numeric, outer.font_variant_numeric);
    let inherits = st.get(inherits).unwrap();
    assert_eq!(
        inherits.font_variant_ligatures,
        outer.font_variant_ligatures
    );
    assert_eq!(inherits.font_variant_numeric, outer.font_variant_numeric);
    for id in [shorten, reset] {
        let s = st.get(id).unwrap();
        assert_eq!(s.font_variant_ligatures, FontVariantLigatures::default());
        assert_eq!(s.font_variant_numeric, FontVariantNumeric::default());
    }
}

#[test]
fn east_asian_and_position_are_inherited_and_reset_by_initial_and_the_font_shorthand() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "font-variant-east-asian: traditional full-width ruby; \
             font-variant-position: super",
        )],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let reset = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "font-variant-east-asian: initial; font-variant-position: initial",
        )],
    );
    let short = el(&mut d, outer, "p", &[("style", "font: 16px serif")]);
    let inherit = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "font-variant-east-asian: inherit; font-variant-position: inherit",
        )],
    );
    let shorthand = el(&mut d, outer, "p", &[("style", "font-variant: initial")]);
    let st = compute_styles(&d, &[]);
    let outer = st.get(outer).unwrap();
    assert_eq!(
        outer.font_variant_east_asian,
        FontVariantEastAsian {
            variant: Some(EastAsianVariant::Traditional),
            width: Some(EastAsianWidth::FullWidth),
            ruby: true
        }
    );
    assert_eq!(outer.font_variant_position, FontVariantPosition::Super);
    let inner = st.get(inner).unwrap();
    assert_eq!(inner.font_features(), outer.font_features());
    assert_eq!(
        st.get(inherit).unwrap().font_variant_position,
        FontVariantPosition::Super
    );
    for id in [reset, short, shorthand] {
        let s = st.get(id).unwrap();
        assert_eq!(s.font_variant_east_asian, FontVariantEastAsian::default());
        assert_eq!(s.font_variant_position, FontVariantPosition::Normal);
    }
    assert!(st.get(short).unwrap().font_features().is_empty());
}

#[test]
fn huge_east_asian_and_position_values_are_dropped() {
    // A huge keyword list is invalid: the declaration is dropped and the earlier value stays.
    let words = "jis78 ".repeat(10_000);
    let s = one(&format!(
        "font-variant-east-asian: ruby; font-variant-east-asian: {words}"
    ));
    assert_eq!(flat(&s), vec![(*b"ruby", 1)]);
    let s = one(&format!(
        "font-variant-position: sub; font-variant-position: sub {words}"
    ));
    assert_eq!(flat(&s), vec![(*b"subs", 1)]);
    let s = one(&format!("font-variant: jis78 sub; font-variant: {words}"));
    assert_eq!(flat(&s), vec![(*b"jp78", 1), (*b"subs", 1)]);
    // A very long single identifier and control characters are dropped without a panic.
    let long = "x".repeat(100_000);
    let s = one(&format!(
        "font-variant-east-asian: ruby; font-variant-east-asian: {long}"
    ));
    assert_eq!(flat(&s), vec![(*b"ruby", 1)]);
    let s = one(&format!(
        "font-variant-position: sub; font-variant-position: {long}"
    ));
    assert_eq!(flat(&s), vec![(*b"subs", 1)]);
}

#[test]
fn supports_reports_east_asian_and_position() {
    let width = |q: &str| {
        let mut d = Document::new();
        let root = d.root();
        let html = el(&mut d, root, "html", &[]);
        let body = el(&mut d, html, "body", &[]);
        let p = el(&mut d, body, "p", &[]);
        let sheet = parse_stylesheet(
            &format!("p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"),
            Origin::Author,
        );
        let st = compute_styles(&d, &[&sheet]);
        st.get(p).unwrap().width.clone()
    };
    for q in [
        "(font-variant-east-asian: jis78)",
        "(font-variant-east-asian: normal)",
        "(font-variant-east-asian: traditional full-width ruby)",
        "(font-variant-position: sub)",
        "(font-variant-position: super)",
        "(font-variant-ligatures: none)",
        "(font-variant-ligatures: normal)",
        "(font-variant-ligatures: common-ligatures no-contextual)",
        "(font-variant-numeric: ordinal slashed-zero)",
        "(font-variant-numeric: oldstyle-nums proportional-nums diagonal-fractions)",
        "(font-variant: none)",
        "(font-variant: small-caps jis78 super)",
        "(font-variant: common-ligatures ordinal ruby sub)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q}");
    }
    for q in [
        "(font-variant-east-asian: jis78 jis83)",
        "(font-variant-east-asian: jis80)",
        "(font-variant-position: baseline)",
        "(font-variant-ligatures: common-ligatures no-common-ligatures)",
        "(font-variant-ligatures: none common-ligatures)",
        "(font-variant-numeric: ordinal ordinal)",
        "(font-variant-numeric: lining-nums lining-nums)",
        "(font-variant-numeric: none)",
        "(font-variant: none common-ligatures)",
        "(font-variant: none small-caps)",
        "(font-variant: ordinal ordinal)",
        "(font-variant: petite-caps unicase)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(1.0), "{q}");
    }
}

#[test]
fn font_variant_emoji_values_parse_and_serialize() {
    let s = one("");
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Normal);
    assert_eq!(
        computed_property_value(&s, "font-variant-emoji", None).unwrap(),
        "normal"
    );
    for (v, want) in [
        ("normal", FontVariantEmoji::Normal),
        ("text", FontVariantEmoji::Text),
        ("emoji", FontVariantEmoji::Emoji),
        ("unicode", FontVariantEmoji::Unicode),
        ("TEXT", FontVariantEmoji::Text),
    ] {
        let s = one(&format!("font-variant-emoji: {v}"));
        assert_eq!(s.font_variant_emoji, want, "{v}");
        assert_eq!(
            computed_property_value(&s, "font-variant-emoji", None).unwrap(),
            want_as_css(want),
            "{v}"
        );
        // It is a presentation choice, not an OpenType feature.
        assert!(s.font_features().is_empty(), "{v}");
    }
}

fn want_as_css(v: FontVariantEmoji) -> &'static str {
    match v {
        FontVariantEmoji::Normal => "normal",
        FontVariantEmoji::Text => "text",
        FontVariantEmoji::Emoji => "emoji",
        FontVariantEmoji::Unicode => "unicode",
    }
}

#[test]
fn font_variant_emoji_shorthand_inheritance_and_reset() {
    let s = one("font-variant: emoji");
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Emoji);
    assert_eq!(s.font_variant_caps, FontVariantCaps::Normal);
    let s = one("font-variant: text small-caps");
    assert_eq!(s.font_variant_caps, FontVariantCaps::SmallCaps);
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Text);
    // A later shorthand resets the longhand it does not name.
    let s = one("font-variant: text; font-variant: all-small-caps");
    assert_eq!(s.font_variant_caps, FontVariantCaps::AllSmallCaps);
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Normal);
    let s = one("font-variant: emoji; font-variant: small-caps");
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Normal);
    // The `font` shorthand resets it to `normal`.
    let s = one("font-variant-emoji: emoji; font: 16px serif");
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Normal);
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[("style", "font-variant-emoji: emoji")],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let reset = el(
        &mut d,
        outer,
        "p",
        &[("style", "font-variant-emoji: initial")],
    );
    let inherited = el(
        &mut d,
        outer,
        "p",
        &[("style", "font-variant-emoji: inherit")],
    );
    let st = compute_styles(&d, &[]);
    assert_eq!(
        st.get(inner).unwrap().font_variant_emoji,
        FontVariantEmoji::Emoji
    );
    assert_eq!(
        st.get(reset).unwrap().font_variant_emoji,
        FontVariantEmoji::Normal
    );
    assert_eq!(
        st.get(inherited).unwrap().font_variant_emoji,
        FontVariantEmoji::Emoji
    );
}

#[test]
fn font_variant_emoji_invalid_values_are_dropped() {
    for bad in [
        "none",
        "auto",
        "text emoji",
        "normal text",
        "10px",
        "emoji, text",
        "\"text\"",
        "",
    ] {
        let s = one(&format!(
            "font-variant-emoji: emoji; font-variant-emoji: {bad}"
        ));
        assert_eq!(s.font_variant_emoji, FontVariantEmoji::Emoji, "{bad}");
    }
    for bad in [
        "text emoji",
        "normal text",
        "small-caps small-caps",
        "small-caps normal",
        "petite-caps unicase",
        "ligatures",
        "",
    ] {
        let s = one(&format!("font-variant-emoji: unicode; font-variant: {bad}"));
        assert_eq!(s.font_variant_emoji, FontVariantEmoji::Unicode, "{bad}");
    }
    // A very long token list is rejected in linear time and leaves the value alone.
    let long = "emoji ".repeat(5000);
    let start = std::time::Instant::now();
    let s = one(&format!(
        "font-variant-emoji: text; font-variant-emoji: {long}"
    ));
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Text);
    let s = one(&format!("font-variant-emoji: text; font-variant: {long}"));
    assert_eq!(s.font_variant_emoji, FontVariantEmoji::Text);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn additional_caps_reach_shaping_and_reset() {
    for (k, tags) in [
        ("petite-caps", vec!["pcap"]),
        ("all-petite-caps", vec!["pcap", "c2pc"]),
        ("unicase", vec!["unic"]),
        ("titling-caps", vec!["titl"]),
    ] {
        for prop in ["font-variant", "font-variant-caps"] {
            let css = format!("{prop}:{k}");
            assert_eq!(
                features(&css),
                tags.iter().map(|t| (t.to_string(), 1)).collect::<Vec<_>>()
            );
            assert!(features(&format!("{css};font-variant:normal")).is_empty());
        }
    }
    assert_eq!(
        features("font-variant:unicase; font-feature-settings:'unic' off").last(),
        Some(&("unic".to_owned(), 0))
    );
}
