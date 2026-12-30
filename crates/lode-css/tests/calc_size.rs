//! `calc-size()` and `interpolate-size` (CSS Values 5 §10.4, §10.5): computed values,
//! simplification, serialization, inheritance and robustness.

use lode_css::*;
use lode_dom::{Attribute, Document};

fn at(decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let add = |d: &mut Document, parent, name: &str, attrs: Vec<Attribute>| {
        let n = d.create_element(name, attrs);
        d.append_child(parent, n).unwrap();
        n
    };
    let html = add(&mut d, root, "html", vec![]);
    let body = add(&mut d, html, "body", vec![]);
    let div = add(&mut d, body, "div", vec![Attribute::new("style", decl)]);
    let st = compute_styles(&d, &[]);
    st.get(div).unwrap().clone()
}

fn one(decl: &str) -> ComputedStyle {
    at(decl)
}

fn auto() -> LengthPercentageAuto {
    LengthPercentageAuto::Auto
}

fn px(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Px(v)
}

fn calc_size(k: &SizeKeyword) -> std::sync::Arc<CalcSize> {
    match k {
        SizeKeyword::CalcSize(c) => c.clone(),
        other => panic!("expected calc-size, got {other:?}"),
    }
}

fn calc_of(v: LengthPercentageAuto) -> Calc {
    match v {
        LengthPercentageAuto::Calc(c) => (*c).clone(),
        other => panic!("expected calc, got {other:?}"),
    }
}

// ---------- simplification ----------

#[test]
fn length_basis_substitutes_into_the_calculation() {
    // A plain `<length-percentage>` basis is equivalent to a calc() with `size` replaced.
    assert_eq!(one("width: calc-size(10px, size + 5px)").width, px(15.0));
    assert_eq!(
        one("width: calc-size(50%, size * 2)").width,
        LengthPercentageAuto::Percent(100.0)
    );
    assert_eq!(
        one("width: calc-size(calc(10px + 10px), size / 2)").width,
        px(10.0)
    );
    // A calc() basis keeps both its units and its percentage.
    let c = calc_of(one("width: calc-size(calc(25% + 10px), size * 2)").width);
    assert_eq!(c.resolve(100.0), 70.0);
    let s = one("font-size: 20px; width: calc-size(2em, size - 5px)");
    assert_eq!(s.width, px(35.0));
    // A basis with bounds is not substituted at computed-value time: it stays a calc-size().
    let s = one("width: calc-size(min(10%, 20px), size + 5px)");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.resolve(Some(200.0), 25.0), Some(30.0));
    match &c.basis {
        CalcSizeBasis::Length(LengthPercentage::Calc(v)) => {
            assert_eq!(v.resolve(200.0), 20.0);
        }
        other => panic!("expected a bounded length basis, got {other:?}"),
    }
}

#[test]
fn no_size_term_and_bare_size_simplify() {
    // A calculation without `size` ignores the basis and computes as calc().
    assert_eq!(one("width: calc-size(auto, 10px + 5px)").width, px(15.0));
    assert_eq!(
        one("width: calc-size(min-content, 50%)").width,
        LengthPercentageAuto::Percent(50.0)
    );
    // `calc-size(basis, size)` is the basis itself.
    let s = one("width: calc-size(auto, size)");
    assert_eq!(
        (s.width, s.size_keywords.width.clone()),
        (auto(), SizeKeyword::None)
    );
    let s = one("width: calc-size(min-content, size)");
    assert_eq!(s.size_keywords.width, SizeKeyword::MinContent);
    let s = one("width: calc-size(max-content, 1 * size)");
    assert_eq!(s.size_keywords.width, SizeKeyword::MaxContent);
    let s = one("width: calc-size(fit-content, size + 0px)");
    assert_eq!(s.size_keywords.width, SizeKeyword::FitContent);
    let s = one("height: calc-size(stretch, size)");
    assert_eq!(s.size_keywords.height, SizeKeyword::Stretch);
    // A nested calc-size() that simplified to a length substitutes into the outer one.
    assert_eq!(
        one("width: calc-size(calc-size(10px, size + 5px), size * 2)").width,
        px(30.0)
    );
    let s = one("width: calc-size(calc-size(auto, size), size)");
    assert_eq!(
        (s.width, s.size_keywords.width.clone()),
        (auto(), SizeKeyword::None)
    );
}

#[test]
fn keyword_basis_keeps_calc_size_and_resolves_it() {
    let s = one("width: calc-size(auto, size + 10px)");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.basis, CalcSizeBasis::Auto);
    assert_eq!(c.resolve(Some(300.0), 100.0), Some(110.0));
    assert_eq!(s.width, auto());

    let s = one("width: calc-size(min-content, size * 2)");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.basis, CalcSizeBasis::MinContent);
    assert_eq!(c.resolve(Some(0.0), 40.0), Some(80.0));

    let s = one("height: calc-size(max-content, size - 5px)");
    let c = calc_size(&s.size_keywords.height);
    assert_eq!(c.basis, CalcSizeBasis::MaxContent);
    assert_eq!(c.resolve(None, 60.0), Some(55.0));

    let s = one("width: calc-size(fit-content, size / 2)");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.basis, CalcSizeBasis::FitContent);
    assert_eq!(c.resolve(Some(0.0), 90.0), Some(45.0));

    let s = one("height: calc-size(stretch, size * 0.5)");
    let c = calc_size(&s.size_keywords.height);
    assert_eq!(c.basis, CalcSizeBasis::Stretch);
    assert_eq!(c.resolve(None, 200.0), Some(100.0));

    // Percentages in the calculation resolve against the property's percentage basis.
    let s = one("width: calc-size(min-content, size + 50%)");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.resolve(Some(200.0), 30.0), Some(130.0));
    assert_eq!(c.resolve(None, 30.0), None);

    // Units in the calculation resolve at computed-value time.
    let s = one("font-size: 20px; width: calc-size(auto, size + 1em)");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.resolve(Some(100.0), 50.0), Some(70.0));

    // min/max/clamp bounds involving `size`.
    let s = one("height: calc-size(auto, min(size, 100px))");
    let c = calc_size(&s.size_keywords.height);
    assert_eq!(c.resolve(None, 150.0), Some(100.0));
    assert_eq!(c.resolve(None, 80.0), Some(80.0));
    let s = one("width: calc-size(auto, max(size, 50px))");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.resolve(Some(0.0), 10.0), Some(50.0));
    let s = one("width: calc-size(auto, clamp(10px, size, 60px))");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.resolve(Some(0.0), 5.0), Some(10.0));
    assert_eq!(c.resolve(Some(0.0), 30.0), Some(30.0));
    assert_eq!(c.resolve(Some(0.0), 90.0), Some(60.0));

    // round() over `size` stays for layout.
    let s = one("width: calc-size(auto, round(up, size, 10px))");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.resolve(Some(0.0), 12.0), Some(20.0));
}

#[test]
fn nested_calc_size_basis() {
    let s = one("width: calc-size(calc-size(auto, size + 10px), size * 2)");
    let c = calc_size(&s.size_keywords.width);
    match &c.basis {
        CalcSizeBasis::CalcSize(inner) => {
            assert_eq!(inner.resolve(Some(100.0), 100.0), Some(110.0));
        }
        other => panic!("expected a nested calc-size, got {other:?}"),
    }
    assert_eq!(c.resolve(Some(100.0), 110.0), Some(220.0));
    // The inner keyword basis wins when the outer is just `size`.
    let s = one("width: calc-size(calc-size(max-content, size + 10px), size)");
    let c = calc_size(&s.size_keywords.width);
    assert_eq!(c.basis, CalcSizeBasis::MaxContent);
    // A nested keyword that simplified to `auto` stays unresolved for layout.
    let s = one("height: calc-size(calc-size(auto, size), size + 5px)");
    let c = calc_size(&s.size_keywords.height);
    assert_eq!(c.basis, CalcSizeBasis::Auto);
    assert_eq!(c.resolve(None, 50.0), Some(55.0));
}

#[test]
fn calc_size_is_only_accepted_in_width_and_height_properties() {
    // Logical sizes map to `width` / `height` and accept it too.
    let s = one("inline-size: calc-size(auto, size + 10px)");
    assert!(matches!(s.size_keywords.width, SizeKeyword::CalcSize(_)));
    let s = one("block-size: calc-size(auto, size + 10px)");
    assert!(matches!(s.size_keywords.height, SizeKeyword::CalcSize(_)));
    // Other length properties do not accept calc-size().
    let s = one(
        "margin-left: calc-size(auto, size + 1px); padding-left: calc-size(auto, size + 1px); \
         font-size: calc-size(auto, size + 1px); top: calc-size(auto, size + 1px)",
    );
    assert_eq!(s.margin.left, px(0.0));
    assert_eq!(s.padding.left, LengthPercentage::Px(0.0));
    assert_eq!(s.font_size, 16.0);
    assert_eq!(s.inset.left, auto());
    // `size` is not a keyword outside calc-size().
    assert_eq!(one("width: calc(size + 1px)").width, auto());
    assert_eq!(one("width: min(size, 10px)").width, auto());
}

#[test]
fn invalid_calc_size_values_drop_the_declaration() {
    for bad in [
        "calc-size()",
        "calc-size(auto)",
        "calc-size(auto, size, 10px)",
        "calc-size(auto, 10px +)",
        "calc-size(auto, 2)",
        "calc-size(auto,)",
        "calc-size(, size)",
        "calc-size(none, size)",
        "calc-size(-10px, size)",
        "calc-size(auto, size + 2)",
        "calc-size(auto, size * 2px)",
        "calc-size(auto, calc-size(auto, size))",
        "calc-size(auto, size))",
        "calc-size(auto, size) 10px",
        "calc-size(auto, unknown(size))",
        "calc-size(auto, size + [1px])",
    ] {
        let s = one(&format!("width: 10px; width: {bad}"));
        assert_eq!(s.width, px(10.0), "{bad}");
    }
    assert_eq!(
        one("width: 10px; width: calc-size(stretch, size)")
            .size_keywords
            .width,
        SizeKeyword::Stretch
    );
    assert_eq!(
        one("width: 10px; width: calc-size(auto, size)")
            .size_keywords
            .width,
        SizeKeyword::None
    );
    // Division by zero is an infinity, so this is a valid `calc-size()` calculation.
    assert!(matches!(
        one("width: 10px; width: calc-size(auto, size / 0)")
            .size_keywords
            .width,
        SizeKeyword::CalcSize(_)
    ));
}

// ---------- serialization ----------

#[test]
fn calc_size_serializes_as_calc_size() {
    let s = one("width: calc-size(auto, size + 10px)");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("calc-size(auto, size + 10px)")
    );
    let s = one("width: calc-size(min-content, size * 2)");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("calc-size(min-content, 2 * size)")
    );
    let s = one("height: calc-size(auto, min(size, 100px))");
    assert_eq!(
        computed_property_value(&s, "height", None).as_deref(),
        Some("calc-size(auto, min(size, 100px))")
    );
    let s = one("width: calc-size(stretch, size)");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("stretch")
    );
    let s = one("height: calc-size(stretch, size / 2)");
    assert_eq!(
        computed_property_value(&s, "height", None).as_deref(),
        Some("calc-size(stretch, 0.5 * size)")
    );
    // A simplified value serializes as the keyword or length it became.
    let s = one("width: calc-size(auto, size)");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("auto")
    );
    let s = one("width: calc-size(10px, size + 5px)");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("15px")
    );
    let s = one("width: calc-size(auto, size + 10%)");
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("calc-size(auto, size + 10%)")
    );
    // `any` is a definite basis that cannot use `size` in its calculation; a calculation
    // without `size` simplifies like any calc-size() without it.
    let s = one("width: calc-size(any, 100px + 10%)");
    assert_eq!(calc_of(s.width.clone()).resolve(200.0), 120.0);
    assert_eq!(
        computed_property_value(&s, "width", None).as_deref(),
        Some("calc(10% + 100px)")
    );
    let s = one("width: 10px; width: calc-size(any, size)");
    assert_eq!(s.width, px(10.0));
    let s = one("height: 10px; height: calc-size(any, size + 1px)");
    assert_eq!(s.height, px(10.0));
}

// ---------- interpolate-size ----------

fn inherits(decl: &str, child_decl: &str) -> ComponentValues {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let parent = d.create_element("div", vec![Attribute::new("style", decl)]);
    d.append_child(body, parent).unwrap();
    let child = d.create_element("div", vec![Attribute::new("style", child_decl)]);
    d.append_child(parent, child).unwrap();
    let st = compute_styles(&d, &[]);
    ComponentValues {
        parent: st.get(parent).unwrap().interpolate_size,
        child: st.get(child).unwrap().interpolate_size,
    }
}

struct ComponentValues {
    parent: InterpolateSize,
    child: InterpolateSize,
}

#[test]
fn interpolate_size_defaults_and_parses() {
    let s = ComputedStyle::default();
    assert_eq!(s.interpolate_size, InterpolateSize::NumericOnly);
    assert_eq!(
        computed_property_value(&s, "interpolate-size", None).as_deref(),
        Some("numeric-only")
    );
    assert_eq!(
        one("interpolate-size: numeric-only").interpolate_size,
        InterpolateSize::NumericOnly
    );
    let s = one("interpolate-size: allow-keywords");
    assert_eq!(s.interpolate_size, InterpolateSize::AllowKeywords);
    assert_eq!(
        computed_property_value(&s, "interpolate-size", None).as_deref(),
        Some("allow-keywords")
    );
    assert_eq!(
        one("interpolate-size: ALLOW-KEYWORDS").interpolate_size,
        InterpolateSize::AllowKeywords
    );
    // Invalid values drop the declaration, keeping an earlier one.
    for bad in ["auto", "allow", "numeric-only allow-keywords", "", "1"] {
        let s = one(&format!(
            "interpolate-size: allow-keywords; interpolate-size: {bad}"
        ));
        assert_eq!(s.interpolate_size, InterpolateSize::AllowKeywords, "{bad}");
    }
    assert_eq!(
        one("interpolate-size: auto").interpolate_size,
        InterpolateSize::NumericOnly
    );
}

#[test]
fn interpolate_size_is_inherited_and_handles_wide_keywords() {
    let v = inherits("interpolate-size: allow-keywords", "");
    assert_eq!(
        (v.parent, v.child),
        (
            InterpolateSize::AllowKeywords,
            InterpolateSize::AllowKeywords
        )
    );
    // `initial` and the initial `unset` reset it on the child.
    let v = inherits(
        "interpolate-size: allow-keywords",
        "interpolate-size: initial",
    );
    assert_eq!(
        (v.parent, v.child),
        (InterpolateSize::AllowKeywords, InterpolateSize::NumericOnly)
    );
    let v = inherits(
        "interpolate-size: allow-keywords",
        "interpolate-size: unset",
    );
    assert_eq!(
        (v.parent, v.child),
        (
            InterpolateSize::AllowKeywords,
            InterpolateSize::AllowKeywords
        )
    );
    // `inherit` forces it from the parent.
    let v = inherits(
        "interpolate-size: numeric-only",
        "interpolate-size: inherit",
    );
    assert_eq!(
        (v.parent, v.child),
        (InterpolateSize::NumericOnly, InterpolateSize::NumericOnly)
    );
    // `var()` resolves to a keyword.
    let s = one("--v: allow-keywords; interpolate-size: var(--v)");
    assert_eq!(s.interpolate_size, InterpolateSize::AllowKeywords);
    // An invalid var() is invalid at computed-value time: unset, so the initial (inherited)
    // value applies rather than the earlier declaration.
    let s = one("--v: bogus; interpolate-size: allow-keywords; interpolate-size: var(--v)");
    assert_eq!(s.interpolate_size, InterpolateSize::NumericOnly);
}

// ---------- grid tracks ----------

fn track_breadth(cs: &CalcSize) -> &CalcSizeBasis {
    &cs.basis
}

#[test]
fn grid_track_breadths_accept_calc_size() {
    // A length basis simplifies at computed-value time, also inside minmax() and repeat().
    let s = one("grid-template-columns: calc-size(10px, size + 20px) \
         minmax(calc-size(20px, size * 2), calc-size(min-content, size + 10px)) \
         repeat(2, calc-size(max-content, size / 2))");
    let cols = &s.grid_template_columns;
    assert_eq!(cols.len(), 4);
    assert_eq!(
        cols[0],
        TrackSize {
            min: TrackBreadth::Length(LengthPercentage::Px(30.0)),
            max: TrackBreadth::Length(LengthPercentage::Px(30.0)),
        }
    );
    assert_eq!(
        cols[1].min,
        TrackBreadth::Length(LengthPercentage::Px(40.0))
    );
    match (&cols[1].max, &cols[2].min, &cols[3].min) {
        (TrackBreadth::CalcSize(a), TrackBreadth::CalcSize(b), TrackBreadth::CalcSize(c)) => {
            assert_eq!(track_breadth(a), &CalcSizeBasis::MinContent);
            assert_eq!(track_breadth(b), &CalcSizeBasis::MaxContent);
            assert_eq!(track_breadth(c), &CalcSizeBasis::MaxContent);
        }
        other => panic!("expected keyword calc-size breadths, got {other:?}"),
    }
    // The calculation survives in the computed value and serialization.
    let s = one("grid-template-columns: calc-size(min-content, size + 10px)");
    match &s.grid_template_columns[0].min {
        TrackBreadth::CalcSize(c) => {
            assert_eq!(track_breadth(c), &CalcSizeBasis::MinContent);
            assert_eq!(c.resolve(Some(200.0), 30.0), Some(40.0));
        }
        other => panic!("expected calc-size, got {other:?}"),
    }
    assert_eq!(
        computed_property_value(&s, "grid-template-columns", None).as_deref(),
        Some("calc-size(min-content, size + 10px)")
    );

    // A percentage length basis substitutes into the calculation.
    let s = one("grid-template-columns: calc-size(50%, size * 2)");
    assert_eq!(
        s.grid_template_columns[0],
        TrackSize {
            min: TrackBreadth::Length(LengthPercentage::Percent(100.0)),
            max: TrackBreadth::Length(LengthPercentage::Percent(100.0)),
        }
    );
    // A bounded basis is not substituted: it stays for layout, once.
    let s = one("grid-template-columns: calc-size(min(10%, 20px), size + 5px)");
    match &s.grid_template_columns[0].min {
        TrackBreadth::CalcSize(c) => {
            assert!(matches!(
                c.basis,
                CalcSizeBasis::Length(LengthPercentage::Calc(_))
            ));
        }
        other => panic!("expected a bounded length basis, got {other:?}"),
    }

    // Size-only calculations simplify to the grid track keywords they stand for.
    let s = one("grid-template-columns: calc-size(auto, size)");
    assert_eq!(s.grid_template_columns[0], TrackSize::AUTO);
    let s = one("grid-template-columns: calc-size(min-content, size)");
    assert_eq!(
        s.grid_template_columns[0],
        TrackSize {
            min: TrackBreadth::MinContent,
            max: TrackBreadth::MinContent,
        }
    );
    let s = one("grid-template-columns: calc-size(fit-content, size)");
    assert_eq!(
        s.grid_template_columns[0],
        TrackSize {
            min: TrackBreadth::Auto,
            max: TrackBreadth::FitContent(LengthPercentage::Percent(100.0)),
        }
    );
    let s = one("grid-template-columns: calc-size(stretch, size)");
    assert_eq!(s.grid_template_columns[0], TrackSize::AUTO);

    // grid-auto-columns / -rows and the grid-template rows shorthand too.
    let s = one("grid-auto-columns: calc-size(min-content, size + 1px); \
         grid-auto-rows: calc-size(max-content, size * 2); \
         grid-template: calc-size(min-content, size + 2px) / calc-size(max-content, size - 2px)");
    assert!(matches!(
        s.grid_auto_columns[0].min,
        TrackBreadth::CalcSize(_)
    ));
    assert!(matches!(s.grid_auto_rows[0].max, TrackBreadth::CalcSize(_)));
    assert!(matches!(
        s.grid_template_rows[0].min,
        TrackBreadth::CalcSize(_)
    ));
    assert!(matches!(
        s.grid_template_columns[0].max,
        TrackBreadth::CalcSize(_)
    ));
}

#[test]
fn grid_tracks_reject_invalid_calc_size() {
    for bad in [
        "grid-template-columns: calc-size(auto)",
        "grid-template-columns: calc-size(any, size)",
        "grid-template-columns: calc-size(min-content)",
        "grid-template-columns: minmax(10px, calc-size(foo, size))",
        "grid-template-columns: repeat(2, calc-size(auto, size +))",
        "grid-auto-columns: calc-size(auto, size",
    ] {
        let s = one(&format!(
            "grid-template-columns: 10px; grid-auto-columns: 10px; {bad}"
        ));
        assert_eq!(s.grid_template_columns.len(), 1, "{bad}");
        assert_eq!(s.grid_auto_columns.len(), 1, "{bad}");
    }
    // Deep nesting is bounded and does not panic.
    let deep = format!(
        "{}min-content, size{}",
        "calc-size(".repeat(200),
        ", size)".repeat(200)
    );
    let s = one(&format!(
        "grid-template-columns: 10px; grid-template-columns: {deep}"
    ));
    assert_eq!(s.grid_template_columns.len(), 1);
    assert_eq!(
        s.grid_template_columns[0].min,
        TrackBreadth::Length(LengthPercentage::Px(10.0))
    );
}

// ---------- robustness ----------

#[test]
fn deep_and_long_calc_size_inputs_do_not_panic() {
    // Nesting is capped; deeper input is invalid without recursion overflow.
    let nested = |depth: usize| {
        let mut v = String::from("auto");
        for _ in 0..depth {
            v = format!("calc-size({v}, size + 1px)");
        }
        format!("width: 10px; width: calc-size({}, size)", v)
    };
    for depth in [1_000, 100_000] {
        assert_eq!(one(&nested(depth)).width, px(10.0));
    }
    // Long calculations are capped by term count and never overflow the stack.
    let sum = format!("calc-size(auto, {})", vec!["size"; 5000].join(" + "));
    assert_eq!(one(&format!("width: 10px; width: {sum}")).width, px(10.0));
    // Huge coefficients saturate, and a huge basis sum stays finite.
    let s = one("width: calc-size(auto, 1e308 * size)");
    let c = calc_size(&s.size_keywords.width);
    assert!(c.resolve(Some(0.0), 1e7).unwrap().is_finite());
    let s = one("width: calc-size(auto, size * 1e308)");
    let c = calc_size(&s.size_keywords.width);
    assert!(c.resolve(Some(0.0), 1e7).unwrap().is_finite());
    // Unclosed or garbage tokens.
    assert_eq!(one("width: calc-size(auto, size").width, auto());
    assert_eq!(one(&format!("width: {}", "(".repeat(10_000))).width, auto());
    assert_eq!(
        one(&format!("width: calc-size({})", "auto,".repeat(10_000))).width,
        auto()
    );
}

// ---------- flex-basis ----------

#[test]
fn flex_basis_accepts_calc_size() {
    // A keyword basis stays a `calc-size()` for layout to resolve on the main axis.
    let s = one("flex-basis: calc-size(min-content, size + 10px)");
    match &s.flex_basis {
        FlexBasis::Intrinsic(k) => {
            assert_eq!(calc_size(k).basis, CalcSizeBasis::MinContent);
        }
        other => panic!("expected an intrinsic basis, got {other:?}"),
    }
    assert_eq!(
        computed_property_value(&s, "flex-basis", None).as_deref(),
        Some("calc-size(min-content, size + 10px)")
    );
    // A calc-size() that simplifies is a plain length-percentage or keyword.
    let s = one("flex-basis: calc-size(10px, size * 2)");
    assert_eq!(s.flex_basis, FlexBasis::Size(LengthPercentage::Px(20.0)));
    let s = one("flex-basis: calc-size(auto, size)");
    assert_eq!(s.flex_basis, FlexBasis::Auto);
    // It works in the `flex` shorthand too.
    let s = one("flex: 1 1 calc-size(max-content, size / 2)");
    assert_eq!(s.flex_grow, 1.0);
    assert!(matches!(
        s.flex_basis,
        FlexBasis::Intrinsic(SizeKeyword::CalcSize(_))
    ));
}

#[test]
fn flex_basis_rejects_invalid_calc_size() {
    for bad in [
        "flex-basis: calc-size(min-content)",
        "flex-basis: calc-size(foo, size)",
        "flex-basis: calc-size(any, size)",
        "flex-basis: calc-size(auto, size +)",
    ] {
        assert_eq!(one(bad).flex_basis, FlexBasis::Auto, "{bad}");
    }
    // Deep nesting stays bounded and does not panic.
    let deep = format!(
        "{}auto, size{}",
        "calc-size(".repeat(200),
        ", size)".repeat(200)
    );
    assert_eq!(
        one(&format!("flex-basis: {deep}")).flex_basis,
        FlexBasis::Auto
    );
}
