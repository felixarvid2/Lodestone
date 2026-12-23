//! `text-wrap` (CSS Text 4 §5), its longhands and the `white-space` shorthand's `text-wrap-mode`,
//! `line-clamp` / `-webkit-line-clamp` with `display: -webkit-box` (CSS Overflow 4 §3).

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

/// Computed style of a `div` with the given `style` attribute.
fn one(css: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("style", css)]);
    let s = parse_stylesheet("", Origin::Author);
    compute_styles(&d, &[user_agent_stylesheet(), &s])
        .get(n)
        .unwrap()
        .clone()
}

/// Computed styles of a parent with `parent_css` and its child `span` (with `child_css`).
fn pair(parent_css: &str, child_css: &str) -> (ComputedStyle, ComputedStyle) {
    let (mut d, body) = page();
    let p = el(&mut d, body, "div", &[("style", parent_css)]);
    let c = el(&mut d, p, "span", &[("style", child_css)]);
    let s = parse_stylesheet("", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &s]);
    (st.get(p).unwrap().clone(), st.get(c).unwrap().clone())
}

#[test]
fn text_wrap_defaults_and_keywords() {
    let s = one("");
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
    assert_eq!(s.text_wrap_style, TextWrapStyle::Auto);
    let s = one("text-wrap: nowrap");
    assert_eq!(s.text_wrap_mode, TextWrapMode::Nowrap);
    assert_eq!(s.text_wrap_style, TextWrapStyle::Auto);
    let s = one("text-wrap: balance");
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
    assert_eq!(s.text_wrap_style, TextWrapStyle::Balance);
    let s = one("text-wrap: nowrap balance");
    assert_eq!(s.text_wrap_mode, TextWrapMode::Nowrap);
    assert_eq!(s.text_wrap_style, TextWrapStyle::Balance);
    let s = one("text-wrap: BALANCE WRAP");
    assert_eq!(s.text_wrap_style, TextWrapStyle::Balance);
    // The shorthand resets the omitted part.
    let s = one("text-wrap-style: balance; text-wrap: nowrap");
    assert_eq!(s.text_wrap_style, TextWrapStyle::Auto);
    let s = one("text-wrap-mode: nowrap; text-wrap: balance");
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
}

#[test]
fn text_wrap_longhands() {
    assert_eq!(
        one("text-wrap-mode: nowrap").text_wrap_mode,
        TextWrapMode::Nowrap
    );
    assert_eq!(
        one("text-wrap-style: balance").text_wrap_style,
        TextWrapStyle::Balance
    );
    let s = one("text-wrap-style: balance; text-wrap-mode: nowrap");
    assert_eq!(s.text_wrap_style, TextWrapStyle::Balance);
    assert_eq!(s.text_wrap_mode, TextWrapMode::Nowrap);
    // `pretty` and `stable` (which lays out as `auto`) are keywords of the longhand and the
    // shorthand.
    assert_eq!(
        one("text-wrap-style: pretty").text_wrap_style,
        TextWrapStyle::Pretty
    );
    assert_eq!(
        one("text-wrap-style: stable").text_wrap_style,
        TextWrapStyle::Stable
    );
    let s = one("text-wrap: PRETTY");
    assert_eq!(s.text_wrap_style, TextWrapStyle::Pretty);
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
    let s = one("text-wrap: nowrap stable");
    assert_eq!(s.text_wrap_style, TextWrapStyle::Stable);
    assert_eq!(s.text_wrap_mode, TextWrapMode::Nowrap);
    let s = one("text-wrap: stable nowrap");
    assert_eq!(s.text_wrap_style, TextWrapStyle::Stable);
    assert_eq!(s.text_wrap_mode, TextWrapMode::Nowrap);
}

#[test]
fn text_wrap_invalid_values_are_ignored() {
    for bad in [
        "text-wrap: balance balance",
        "text-wrap: wrap nowrap",
        "text-wrap: balance, nowrap",
        "text-wrap: pretty pretty",
        "text-wrap: stable pretty",
        "text-wrap: 1",
        "text-wrap: ",
        "text-wrap-mode: balance",
        "text-wrap-mode: wrap nowrap",
        "text-wrap-mode: pretty",
        "text-wrap-style: nowrap",
        "text-wrap-style: pretty pretty",
        "text-wrap-style: stable pretty",
    ] {
        // A later invalid declaration leaves the earlier valid one alone.
        let s = one(&format!("text-wrap: nowrap balance; {bad}"));
        assert_eq!(s.text_wrap_mode, TextWrapMode::Nowrap, "{bad}");
        assert_eq!(s.text_wrap_style, TextWrapStyle::Balance, "{bad}");
    }
}

#[test]
fn text_wrap_is_inherited_and_css_wide_keywords_work() {
    let (_, c) = pair("text-wrap: nowrap balance", "");
    assert_eq!(c.text_wrap_mode, TextWrapMode::Nowrap);
    assert_eq!(c.text_wrap_style, TextWrapStyle::Balance);
    let (_, c) = pair("text-wrap: nowrap balance", "text-wrap: initial");
    assert_eq!(c.text_wrap_mode, TextWrapMode::Wrap);
    assert_eq!(c.text_wrap_style, TextWrapStyle::Auto);
    let (_, c) = pair(
        "text-wrap: nowrap balance",
        "text-wrap: wrap; text-wrap: inherit",
    );
    assert_eq!(c.text_wrap_mode, TextWrapMode::Nowrap);
    assert_eq!(c.text_wrap_style, TextWrapStyle::Balance);
    let (_, c) = pair("text-wrap: pretty", "");
    assert_eq!(c.text_wrap_style, TextWrapStyle::Pretty);
    let (_, c) = pair("text-wrap-style: stable", "");
    assert_eq!(c.text_wrap_style, TextWrapStyle::Stable);
    let (_, c) = pair("text-wrap-style: stable", "text-wrap: initial");
    assert_eq!(c.text_wrap_style, TextWrapStyle::Auto);
}

#[test]
fn white_space_shorthand_sets_text_wrap_mode() {
    use WhiteSpace::*;
    for (v, ws, mode) in [
        ("normal", Normal, TextWrapMode::Wrap),
        ("nowrap", Nowrap, TextWrapMode::Nowrap),
        ("pre", Pre, TextWrapMode::Nowrap),
        ("pre-wrap", PreWrap, TextWrapMode::Wrap),
        ("pre-line", PreLine, TextWrapMode::Wrap),
        ("break-spaces", BreakSpaces, TextWrapMode::Wrap),
    ] {
        let s = one(&format!("white-space: {v}"));
        assert_eq!(
            (s.white_space_collapse, s.text_wrap_mode),
            (ws.collapse(), mode),
            "{v}"
        );
    }
    // Declaration order decides between the shorthand and the longhand.
    let s = one("white-space: nowrap; text-wrap-mode: wrap");
    assert_eq!(s.white_space_collapse, Nowrap.collapse());
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
    let s = one("text-wrap-mode: nowrap; white-space: pre-wrap");
    assert_eq!(s.white_space_collapse, PreWrap.collapse());
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
    let s = one("text-wrap: nowrap; white-space: normal");
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
    // The `text-wrap` shorthand leaves `white-space` alone.
    let s = one("white-space: pre-line; text-wrap: nowrap");
    assert_eq!(s.white_space_collapse, PreLine.collapse());
    assert_eq!(s.text_wrap_mode, TextWrapMode::Nowrap);
    // Inherited together; `inherit` takes both.
    let (_, c) = pair("white-space: pre", "");
    assert_eq!(
        (c.white_space_collapse, c.text_wrap_mode),
        (Pre.collapse(), TextWrapMode::Nowrap)
    );
    let (_, c) = pair(
        "white-space: pre",
        "white-space: normal; white-space: inherit",
    );
    assert_eq!(
        (c.white_space_collapse, c.text_wrap_mode),
        (Pre.collapse(), TextWrapMode::Nowrap)
    );
    // The UA stylesheet's `pre` does not wrap.
    let (mut d, body) = page();
    let n = el(&mut d, body, "pre", &[]);
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    assert_eq!(st.get(n).unwrap().text_wrap_mode, TextWrapMode::Nowrap);
}

#[test]
fn line_clamp_parses_integers_and_none() {
    assert_eq!(one("").line_clamp, None);
    assert_eq!(one("line-clamp: 3").line_clamp, Some(3));
    assert_eq!(one("line-clamp: 1").line_clamp, Some(1));
    assert_eq!(one("line-clamp: 3; line-clamp: none").line_clamp, None);
    assert_eq!(
        one("line-clamp: 99999999999").line_clamp,
        Some(MAX_LINE_CLAMP)
    );
    assert_eq!(one("-webkit-line-clamp: 2").line_clamp, Some(2));
    assert!(one("-webkit-line-clamp: 2").line_clamp_legacy);
    assert!(!one("line-clamp: 2").line_clamp_legacy);
    let auto = one("line-clamp: auto");
    assert!(auto.line_clamp_auto);
    assert_eq!(auto.line_clamp, None);
    assert!(!auto.line_clamp_legacy);
    assert!(one("LINE-CLAMP: AUTO").line_clamp_auto);
    for v in ["3 auto", "auto 3"] {
        let s = one(&format!("line-clamp:{v}"));
        assert_eq!(s.line_clamp, Some(3));
        assert!(s.line_clamp_auto);
    }
    assert!(!one("").line_clamp_auto);
    // A later declaration replaces an earlier one in both directions.
    let s = one("line-clamp: 3; line-clamp: auto");
    assert!(s.line_clamp_auto && s.line_clamp.is_none());
    let s = one("line-clamp: auto; line-clamp: 2");
    assert!(!s.line_clamp_auto && s.line_clamp == Some(2));
    let s = one("line-clamp: auto; line-clamp: none");
    assert!(!s.line_clamp_auto && s.line_clamp.is_none());
    for bad in [
        "line-clamp: 0",
        "line-clamp: -1",
        "line-clamp: 1.5",
        "-webkit-line-clamp: 3 auto",
        "line-clamp: auto none",
        "line-clamp: auto auto",
        "line-clamp: none \"...\"",
        "line-clamp: 50%",
        "-webkit-line-clamp: 2 \"...\"",
        "line-clamp: 2px",
        "-webkit-line-clamp: 0",
        "-webkit-line-clamp: auto",
        "-webkit-line-clamp: abc",
    ] {
        assert_eq!(
            one(&format!("line-clamp: 4; {bad}")).line_clamp,
            Some(4),
            "{bad}"
        );
    }
    // The prefixed property has no `auto`: an invalid value keeps the earlier integer.
    assert!(!one("-webkit-line-clamp: auto").line_clamp_auto);
    // Not inherited.
    let (_, c) = pair("line-clamp: 2", "");
    assert_eq!(c.line_clamp, None);
    let (_, c) = pair("line-clamp: 2", "line-clamp: inherit");
    assert_eq!(c.line_clamp, Some(2));
    let (_, c) = pair("line-clamp: auto", "");
    assert!(!c.line_clamp_auto);
    let (_, c) = pair("line-clamp: auto", "line-clamp: inherit");
    assert!(c.line_clamp_auto && c.line_clamp.is_none());
}

#[test]
fn webkit_box_and_orient() {
    let s = one("display: -webkit-box");
    assert_eq!(s.display, Display::Flex);
    assert!(s.webkit_box);
    assert!(!s.webkit_box_vertical);
    let s = one("display: -webkit-box; -webkit-box-orient: vertical");
    assert!(s.webkit_box && s.webkit_box_vertical);
    assert!(one("-webkit-box-orient: block-axis").webkit_box_vertical);
    assert!(
        !one("-webkit-box-orient: vertical; -webkit-box-orient: horizontal").webkit_box_vertical
    );
    assert!(
        !one("-webkit-box-orient: vertical; -webkit-box-orient: inline-axis").webkit_box_vertical
    );
    // A later `display` clears it.
    let s = one("display: -webkit-box; display: block");
    assert!(!s.webkit_box);
    assert_eq!(
        one("display: -webkit-inline-box").display,
        Display::InlineFlex
    );
    // One that clamps its lines is a block container.
    let clamp = "display: -webkit-box; -webkit-line-clamp: 2;";
    assert_eq!(
        one(&format!("{clamp} -webkit-box-orient: vertical")).display,
        Display::Block
    );
    assert_eq!(one(clamp).display, Display::Flex);
    let s = one(
        "display: -webkit-box; -webkit-box-orient: vertical; -webkit-box-direction: reverse; \
         -webkit-box-align: center; -webkit-box-pack: justify; -webkit-box-flex: 2; \
         align-items: end; justify-content: end; flex-flow: row wrap",
    );
    assert_eq!(s.flex_direction, FlexDirection::ColumnReverse);
    assert_eq!(s.flex_wrap, FlexWrap::NoWrap);
    assert_eq!(s.align_items, AlignItems::Center);
    assert_eq!(s.justify_content, JustifyContent::SpaceBetween);
    assert_eq!(s.webkit_flex.flex, 2.0);
    assert!(one("-webkit-box-orient: vertical; -webkit-box-orient: diagonal").webkit_box_vertical);
}

#[test]
fn effective_line_clamp_rules() {
    // The standard property works on any block container.
    assert_eq!(one("line-clamp: 2").effective_line_clamp(), Some(2));
    assert_eq!(
        one("display: inline-block; line-clamp: 2").effective_line_clamp(),
        Some(2)
    );
    assert_eq!(
        one("display: flex; line-clamp: 2").effective_line_clamp(),
        None
    );
    assert_eq!(
        one("display: inline; line-clamp: 2").effective_line_clamp(),
        None
    );
    // `auto` has the same block-container rule.
    assert!(one("line-clamp: auto").effective_line_clamp_auto());
    assert_eq!(one("line-clamp: auto").effective_line_clamp(), None);
    assert!(one("display: inline-block; line-clamp: auto").effective_line_clamp_auto());
    assert!(!one("display: flex; line-clamp: auto").effective_line_clamp_auto());
    assert!(!one("display: inline; line-clamp: auto").effective_line_clamp_auto());
    assert!(!one("line-clamp: 2").effective_line_clamp_auto());
    assert!(!one("-webkit-line-clamp: 2").effective_line_clamp_auto());
    // The prefixed one needs `-webkit-box` and a vertical orientation.
    assert_eq!(one("-webkit-line-clamp: 2").effective_line_clamp(), None);
    assert_eq!(
        one("display: -webkit-box; -webkit-line-clamp: 2").effective_line_clamp(),
        None
    );
    assert_eq!(
        one("display: -webkit-box; -webkit-box-orient: horizontal; -webkit-line-clamp: 2")
            .effective_line_clamp(),
        None
    );
    assert_eq!(
        one("display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2")
            .effective_line_clamp(),
        Some(2)
    );
    // The last of the two names wins; the standard name is not restricted.
    assert_eq!(
        one("-webkit-line-clamp: 2; line-clamp: 3").effective_line_clamp(),
        Some(3)
    );
}

#[test]
fn white_space_collapse_keywords_inherit_and_reject_invalid() {
    use WhiteSpaceCollapse::*;
    for (v, want) in [
        ("collapse", Collapse),
        ("preserve", Preserve),
        ("preserve-breaks", PreserveBreaks),
        ("preserve-spaces", PreserveSpaces),
        ("break-spaces", BreakSpaces),
        ("PRESERVE", Preserve),
    ] {
        let (p, c) = pair(&format!("white-space-collapse: {v}"), "");
        assert_eq!(p.white_space_collapse, want, "{v}");
        assert_eq!(c.white_space_collapse, want, "{v} inherits");
        // The longhand leaves text-wrap-mode alone.
        assert_eq!(p.text_wrap_mode, TextWrapMode::Wrap, "{v}");
    }
    assert_eq!(one("").white_space_collapse, Collapse);
    // Invalid values are dropped; the previous declaration stays.
    for bad in [
        "pre",
        "normal",
        "nowrap",
        "preserve preserve",
        "preserve collapse",
        "1",
        "\"preserve\"",
        "",
    ] {
        let s = one(&format!(
            "white-space-collapse: preserve; white-space-collapse: {bad}"
        ));
        assert_eq!(s.white_space_collapse, Preserve, "{bad:?}");
    }
    let (_, c) = pair(
        "white-space-collapse: preserve-spaces",
        "white-space-collapse: initial",
    );
    assert_eq!(c.white_space_collapse, Collapse);
    let (_, c) = pair(
        "white-space-collapse: preserve-spaces",
        "white-space-collapse: collapse; white-space-collapse: inherit",
    );
    assert_eq!(c.white_space_collapse, PreserveSpaces);
}

#[test]
fn white_space_shorthand_takes_the_longhand_combinations() {
    use TextWrapMode::*;
    use WhiteSpaceCollapse::*;
    for (v, want) in [
        ("normal", (Collapse, Wrap)),
        ("pre", (Preserve, Nowrap)),
        ("pre-wrap", (Preserve, Wrap)),
        ("pre-line", (PreserveBreaks, Wrap)),
        ("nowrap", (Collapse, Nowrap)),
        ("wrap", (Collapse, Wrap)),
        ("collapse", (Collapse, Wrap)),
        ("preserve", (Preserve, Wrap)),
        ("preserve-breaks", (PreserveBreaks, Wrap)),
        ("preserve-spaces", (PreserveSpaces, Wrap)),
        ("break-spaces", (BreakSpaces, Wrap)),
        ("nowrap preserve", (Preserve, Nowrap)),
        ("preserve nowrap", (Preserve, Nowrap)),
        ("preserve wrap", (Preserve, Wrap)),
        ("wrap preserve-spaces", (PreserveSpaces, Wrap)),
        ("preserve-spaces nowrap", (PreserveSpaces, Nowrap)),
        ("nowrap break-spaces", (BreakSpaces, Nowrap)),
        ("collapse nowrap", (Collapse, Nowrap)),
        ("PRESERVE-BREAKS NoWrap", (PreserveBreaks, Nowrap)),
    ] {
        let s = one(&format!("white-space: {v}"));
        assert_eq!((s.white_space_collapse, s.text_wrap_mode), want, "{v}");
    }
    // Invalid: legacy keywords cannot be combined, nothing is repeated, no extras.
    for bad in [
        "pre nowrap",
        "normal nowrap",
        "pre-wrap wrap",
        "pre-line preserve",
        "nowrap nowrap",
        "wrap nowrap",
        "preserve break-spaces",
        "preserve preserve-spaces",
        "preserve nowrap wrap",
        "preserve, nowrap",
        "auto",
        "1",
        "",
    ] {
        let s = one(&format!("white-space: pre; white-space: {bad}"));
        assert_eq!(
            (s.white_space_collapse, s.text_wrap_mode),
            (Preserve, Nowrap),
            "{bad:?} is invalid"
        );
    }
    // The shorthand resets both longhands; a later longhand overrides one of them and an
    // earlier longhand is overridden by the shorthand.
    let s = one("white-space: preserve nowrap; white-space-collapse: collapse");
    assert_eq!(
        (s.white_space_collapse, s.text_wrap_mode),
        (Collapse, Nowrap)
    );
    let s = one("white-space: preserve nowrap; text-wrap-mode: wrap");
    assert_eq!((s.white_space_collapse, s.text_wrap_mode), (Preserve, Wrap));
    let s =
        one("white-space-collapse: preserve-spaces; text-wrap-mode: nowrap; white-space: pre-line");
    assert_eq!(
        (s.white_space_collapse, s.text_wrap_mode),
        (PreserveBreaks, Wrap)
    );
    // `inherit` / `initial` apply to both longhands.
    let (_, c) = pair(
        "white-space: preserve-spaces nowrap",
        "white-space: inherit",
    );
    assert_eq!(
        (c.white_space_collapse, c.text_wrap_mode),
        (PreserveSpaces, Nowrap)
    );
    let (_, c) = pair("white-space: pre", "white-space: initial");
    assert_eq!((c.white_space_collapse, c.text_wrap_mode), (Collapse, Wrap));
}

#[test]
fn white_space_trim_parses_inherits_and_serializes() {
    use WhiteSpaceTrim as T;
    let trim = |before: bool, after: bool, inner: bool| WhiteSpaceTrim {
        discard_before: before,
        discard_after: after,
        discard_inner: inner,
    };
    assert_eq!(one("").white_space_trim, T::NONE);
    for (v, want) in [
        ("none", T::NONE),
        ("discard-before", trim(true, false, false)),
        ("discard-after", trim(false, true, false)),
        ("discard-inner", trim(false, false, true)),
        ("discard-before discard-after", trim(true, true, false)),
        ("discard-before discard-inner", trim(true, false, true)),
        ("discard-after discard-inner", trim(false, true, true)),
        (
            "discard-before discard-after discard-inner",
            trim(true, true, true),
        ),
        // Order is normalised to the canonical grammar order.
        ("discard-after discard-before", trim(true, true, false)),
        ("discard-inner discard-before", trim(true, false, true)),
        (
            "discard-inner discard-after discard-before",
            trim(true, true, true),
        ),
        ("DISCARD-INNER DISCARD-AFTER", trim(false, true, true)),
    ] {
        let s = one(&format!("white-space-trim: {v}"));
        assert_eq!(s.white_space_trim, want, "{v}");
        assert_eq!(
            computed_property_value(&s, "white-space-trim", None).as_deref(),
            Some(if want == T::NONE {
                "none"
            } else if want == trim(true, false, false) {
                "discard-before"
            } else if want == trim(false, true, false) {
                "discard-after"
            } else if want == trim(false, false, true) {
                "discard-inner"
            } else if want == trim(true, true, false) {
                "discard-before discard-after"
            } else if want == trim(true, false, true) {
                "discard-before discard-inner"
            } else if want == trim(false, true, true) {
                "discard-after discard-inner"
            } else {
                "discard-before discard-after discard-inner"
            }),
            "{v}"
        );
    }
    // Invalid values are dropped; the previous declaration stays.
    for bad in [
        "",
        "auto",
        "discard",
        "discard-foo",
        "discard-before discard-before",
        "discard-after discard-after",
        "discard-inner discard-inner",
        "none discard-before",
        "discard-before none",
        "discard-before, discard-after",
        "discard-before 1",
    ] {
        let s = one(&format!(
            "white-space-trim: discard-after; white-space-trim: {bad}"
        ));
        assert_eq!(s.white_space_trim, trim(false, true, false), "{bad:?}");
    }
    // Not inherited, but `inherit` takes the parent's value and `initial` resets it.
    let (p, c) = pair("white-space-trim: discard-before discard-inner", "");
    assert_eq!(p.white_space_trim, trim(true, false, true));
    assert_eq!(c.white_space_trim, T::NONE);
    let (_, c) = pair(
        "white-space-trim: discard-before discard-inner",
        "white-space-trim: inherit",
    );
    assert_eq!(c.white_space_trim, trim(true, false, true));
    let (_, c) = pair(
        "white-space-trim: discard-before discard-inner",
        "white-space-trim: initial",
    );
    assert_eq!(c.white_space_trim, T::NONE);
}

#[test]
fn white_space_shorthand_sets_and_resets_white_space_trim() {
    use TextWrapMode::*;
    use WhiteSpaceCollapse::*;
    use WhiteSpaceTrim as T;
    let trim = |before: bool, after: bool, inner: bool| WhiteSpaceTrim {
        discard_before: before,
        discard_after: after,
        discard_inner: inner,
    };
    for (v, want_collapse, want_mode, want_trim) in [
        ("normal", Collapse, Wrap, T::NONE),
        ("pre", Preserve, Nowrap, T::NONE),
        ("discard-before", Collapse, Wrap, trim(true, false, false)),
        ("discard-after", Collapse, Wrap, trim(false, true, false)),
        ("discard-inner", Collapse, Wrap, trim(false, false, true)),
        (
            "collapse wrap discard-before",
            Collapse,
            Wrap,
            trim(true, false, false),
        ),
        (
            "wrap collapse discard-before",
            Collapse,
            Wrap,
            trim(true, false, false),
        ),
        (
            "discard-before collapse wrap",
            Collapse,
            Wrap,
            trim(true, false, false),
        ),
        (
            "preserve discard-before",
            Preserve,
            Wrap,
            trim(true, false, false),
        ),
        (
            "discard-before preserve",
            Preserve,
            Wrap,
            trim(true, false, false),
        ),
        (
            "nowrap discard-after",
            Collapse,
            Nowrap,
            trim(false, true, false),
        ),
        (
            "discard-after nowrap",
            Collapse,
            Nowrap,
            trim(false, true, false),
        ),
        (
            "preserve nowrap discard-inner",
            Preserve,
            Nowrap,
            trim(false, false, true),
        ),
        (
            "discard-inner nowrap preserve",
            Preserve,
            Nowrap,
            trim(false, false, true),
        ),
        (
            "discard-inner preserve nowrap",
            Preserve,
            Nowrap,
            trim(false, false, true),
        ),
        (
            "discard-after discard-before",
            Collapse,
            Wrap,
            trim(true, true, false),
        ),
        (
            "collapse wrap discard-after discard-before",
            Collapse,
            Wrap,
            trim(true, true, false),
        ),
        (
            "discard-before discard-after discard-inner",
            Collapse,
            Wrap,
            trim(true, true, true),
        ),
        (
            "discard-inner discard-after discard-before",
            Collapse,
            Wrap,
            trim(true, true, true),
        ),
        (
            "discard-after discard-inner discard-before",
            Collapse,
            Wrap,
            trim(true, true, true),
        ),
        (
            "collapse wrap discard-before discard-after discard-inner",
            Collapse,
            Wrap,
            trim(true, true, true),
        ),
        (
            "discard-inner discard-before discard-after collapse wrap",
            Collapse,
            Wrap,
            trim(true, true, true),
        ),
        (
            "preserve nowrap discard-inner discard-before discard-after",
            Preserve,
            Nowrap,
            trim(true, true, true),
        ),
        (
            "discard-after discard-inner discard-before preserve nowrap",
            Preserve,
            Nowrap,
            trim(true, true, true),
        ),
    ] {
        let s = one(&format!("white-space: {v}"));
        assert_eq!(
            (s.white_space_collapse, s.text_wrap_mode, s.white_space_trim),
            (want_collapse, want_mode, want_trim),
            "{v}"
        );
    }
    // The pre-defined single keywords and duplicates are invalid.
    for bad in [
        "normal discard-before",
        "discard-before normal",
        "pre discard-before",
        "pre-wrap discard-before",
        "pre-line discard-before",
        "discard-before discard-before",
        "discard-before discard-after discard-inner discard-before",
        "collapse none discard-before",
        "none none",
    ] {
        let s = one(&format!(
            "white-space: pre; white-space-trim: discard-after; white-space: {bad}"
        ));
        assert_eq!(
            (s.white_space_collapse, s.text_wrap_mode, s.white_space_trim),
            (Preserve, Nowrap, trim(false, true, false)),
            "{bad:?} is invalid"
        );
    }
    // `white-space` resets `white-space-trim`; a following longhand wins.
    let s = one("white-space-trim: discard-before; white-space: pre");
    assert_eq!(s.white_space_trim, T::NONE);
    let s = one("white-space: pre; white-space-trim: discard-inner");
    assert_eq!(s.white_space_trim, trim(false, false, true));
    // Computed serialization of the shorthand.
    for (css, want) in [
        ("white-space: discard-before", "discard-before"),
        (
            "white-space: collapse wrap discard-before",
            "discard-before",
        ),
        (
            "white-space: preserve discard-before",
            "preserve discard-before",
        ),
        ("white-space: nowrap discard-after", "nowrap discard-after"),
        (
            "white-space: preserve nowrap discard-inner",
            "preserve nowrap discard-inner",
        ),
        (
            "white-space: discard-after discard-before",
            "discard-before discard-after",
        ),
        (
            "white-space: collapse wrap discard-after discard-before",
            "discard-before discard-after",
        ),
        (
            "white-space: discard-inner discard-after discard-before",
            "discard-before discard-after discard-inner",
        ),
        (
            "white-space: preserve nowrap discard-inner discard-before discard-after",
            "preserve nowrap discard-before discard-after discard-inner",
        ),
        ("white-space: pre", "pre"),
        ("white-space: preserve-spaces", "preserve-spaces"),
        ("white-space: break-spaces nowrap", "break-spaces nowrap"),
    ] {
        let s = one(css);
        assert_eq!(
            computed_property_value(&s, "white-space", None).as_deref(),
            Some(want),
            "{css}"
        );
    }
    // `inherit` / `initial` apply to the trim longhand too.
    let (_, c) = pair("white-space: discard-inner", "white-space: inherit");
    assert_eq!(c.white_space_trim, trim(false, false, true));
    let (_, c) = pair("white-space: discard-inner", "white-space: initial");
    assert_eq!(c.white_space_trim, T::NONE);
}

#[test]
fn white_space_trim_robustness() {
    // Malformed and hostile values never panic and always fall back to a valid style.
    let cases = [
        "white-space-trim:",
        "white-space-trim: ;",
        "white-space-trim: discard-before discard-after discard-inner discard-before",
        "white-space-trim: discard-before discard-after discard-inner extra",
        "white-space-trim: none none",
        "white-space-trim: calc(1px)",
        "white-space-trim: discard-before/*x*/discard-after",
        "white-space-trim: discard-before\\",
        "white-space-trim: \0",
        "white-space-trim: (discard-before)",
        "white-space-trim: discard-before,",
        "white-space: discard-before discard-after discard-inner preserve",
        "white-space: preserve nowrap discard-before discard-inner discard-after none",
        "white-space: normal none discard-before",
        "white-space: preserve none",
    ];
    for css in cases {
        // Neither the property nor the shorthand panics on a malformed value.
        let s = one(css);
        let _ = s.white_space_trim;
    }
    let s = one("white-space-trim: discard-inner; white-space-trim: none none");
    assert_eq!(
        s.white_space_trim,
        WhiteSpaceTrim {
            discard_inner: true,
            ..WhiteSpaceTrim::NONE
        }
    );
    // Very long values are rejected in linear time.
    let long = format!("white-space-trim: {}", "discard-before ".repeat(1000));
    let s = one(&format!("white-space-trim: discard-after; {long}"));
    assert_eq!(
        s.white_space_trim,
        WhiteSpaceTrim {
            discard_after: true,
            ..WhiteSpaceTrim::NONE
        }
    );
}
