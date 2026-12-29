//! `text-box-trim`, `text-box-edge` and the `text-box` shorthand (CSS Inline Layout 3 §6).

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

fn edges(over: TextBoxOver, under: TextBoxUnder) -> TextBoxEdge {
    TextBoxEdge::Edges { over, under }
}

fn line_edges(over: TextBoxOver, under: TextBoxUnder) -> LineFitEdge {
    LineFitEdge::Edges { over, under }
}

#[test]
fn defaults_and_longhands() {
    let s = one("");
    assert_eq!(s.text_box_trim, TextBoxTrim::None);
    assert_eq!(s.text_box_edge, TextBoxEdge::Auto);
    for (v, want) in [
        ("none", TextBoxTrim::None),
        ("trim-start", TextBoxTrim::TrimStart),
        ("trim-end", TextBoxTrim::TrimEnd),
        ("trim-both", TextBoxTrim::TrimBoth),
    ] {
        assert_eq!(one(&format!("text-box-trim: {v}")).text_box_trim, want);
        assert_eq!(
            one(&format!("text-box-trim: {}", v.to_uppercase())).text_box_trim,
            want
        );
    }
    assert!(TextBoxTrim::TrimStart.trims_start() && !TextBoxTrim::TrimStart.trims_end());
    assert!(!TextBoxTrim::TrimEnd.trims_start() && TextBoxTrim::TrimEnd.trims_end());
    assert!(TextBoxTrim::TrimBoth.trims_start() && TextBoxTrim::TrimBoth.trims_end());
    assert!(!TextBoxTrim::None.trims_start() && !TextBoxTrim::None.trims_end());
}

#[test]
fn edge_keywords_and_pairs() {
    let edge = |v: &str| one(&format!("text-box-edge: {v}")).text_box_edge;
    use TextBoxOver::{Cap, Ex, Ideographic as OIdeo, IdeographicInk as OInk, Text as OText};
    use TextBoxUnder::{Alphabetic, Ideographic as UIdeo, IdeographicInk as UInk, Text as UText};
    assert_eq!(edge("auto"), TextBoxEdge::Auto);
    assert_eq!(edge("AUTO"), TextBoxEdge::Auto);
    assert_eq!(edge("text"), edges(OText, UText));
    // A single over-only keyword implies `text` for the under edge.
    assert_eq!(edge("cap"), edges(Cap, UText));
    assert_eq!(edge("ex"), edges(Ex, UText));
    // A single keyword valid as both edges sets both.
    assert_eq!(edge("ideographic"), edges(OIdeo, UIdeo));
    assert_eq!(edge("ideographic-ink"), edges(OInk, UInk));
    assert_eq!(edge("text text"), edges(OText, UText));
    assert_eq!(edge("cap text"), edges(Cap, UText));
    assert_eq!(edge("ex text"), edges(Ex, UText));
    assert_eq!(edge("text alphabetic"), edges(OText, Alphabetic));
    assert_eq!(edge("cap alphabetic"), edges(Cap, Alphabetic));
    assert_eq!(edge("ex alphabetic"), edges(Ex, Alphabetic));
    assert_eq!(edge("CAP ALPHABETIC"), edges(Cap, Alphabetic));
    assert_eq!(edge("text ideographic"), edges(OText, UIdeo));
    assert_eq!(edge("text ideographic-ink"), edges(OText, UInk));
    assert_eq!(edge("cap ideographic"), edges(Cap, UIdeo));
    assert_eq!(edge("ex ideographic-ink"), edges(Ex, UInk));
    assert_eq!(edge("ideographic text"), edges(OIdeo, UText));
    assert_eq!(edge("ideographic alphabetic"), edges(OIdeo, Alphabetic));
    assert_eq!(edge("ideographic ideographic-ink"), edges(OIdeo, UInk));
    assert_eq!(edge("ideographic-ink text"), edges(OInk, UText));
    assert_eq!(edge("ideographic-ink ideographic"), edges(OInk, UIdeo));
}

#[test]
fn invalid_values_are_ignored() {
    for bad in [
        "",
        "alphabetic",
        "text cap",
        "text ex",
        "alphabetic text",
        "cap cap",
        "cap ex",
        "auto cap",
        "auto auto",
        "auto text",
        "text auto",
        "text text text",
        "leading",
        "leading cap",
        "cap leading",
        "cap alphabetic extra",
        "1px",
    ] {
        let s = one(&format!(
            "text-box-edge: cap alphabetic; text-box-edge: {bad}"
        ));
        assert_eq!(
            s.text_box_edge,
            edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic),
            "{bad}"
        );
    }
    for bad in [
        "",
        "trim",
        "both",
        "trim-start trim-end",
        "none none",
        "trim-both trim-both",
        "trim-start text",
        "1px",
    ] {
        let s = one(&format!("text-box-trim: trim-start; text-box-trim: {bad}"));
        assert_eq!(s.text_box_trim, TextBoxTrim::TrimStart, "{bad}");
    }
}

#[test]
fn shorthand_sets_both_longhands() {
    let s = one("text-box: normal");
    assert_eq!(s.text_box_trim, TextBoxTrim::None);
    assert_eq!(s.text_box_edge, TextBoxEdge::Auto);
    // Omitted trim is `trim-both`; omitted edge is `auto`.
    let s = one("text-box: trim-end");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimEnd);
    assert_eq!(s.text_box_edge, TextBoxEdge::Auto);
    let s = one("text-box: cap alphabetic");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimBoth);
    assert_eq!(
        s.text_box_edge,
        edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic)
    );
    let s = one("text-box: text");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimBoth);
    assert_eq!(
        s.text_box_edge,
        edges(TextBoxOver::Text, TextBoxUnder::Text)
    );
    let s = one("text-box: cap");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimBoth);
    assert_eq!(s.text_box_edge, edges(TextBoxOver::Cap, TextBoxUnder::Text));
    let s = one("text-box: ex");
    assert_eq!(s.text_box_edge, edges(TextBoxOver::Ex, TextBoxUnder::Text));
    let s = one("text-box: trim-start cap alphabetic");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimStart);
    assert_eq!(
        s.text_box_edge,
        edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic)
    );
    let s = one("text-box: cap alphabetic trim-start");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimStart);
    assert_eq!(
        s.text_box_edge,
        edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic)
    );
    let s = one("text-box: TRIM-END EX");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimEnd);
    assert_eq!(s.text_box_edge, edges(TextBoxOver::Ex, TextBoxUnder::Text));
    // The shorthand resets an omitted part to its shorthand default.
    let s = one("text-box-edge: cap alphabetic; text-box-trim: trim-end; text-box: trim-start");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimStart);
    assert_eq!(s.text_box_edge, TextBoxEdge::Auto);
    let s = one("text-box-trim: trim-end; text-box: normal");
    assert_eq!(s.text_box_trim, TextBoxTrim::None);
    assert_eq!(s.text_box_edge, TextBoxEdge::Auto);
    // Declaration order: a later longhand wins over the shorthand.
    let s = one("text-box: trim-end cap alphabetic; text-box-trim: trim-start");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimStart);
    assert_eq!(
        s.text_box_edge,
        edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic)
    );
    let s = one("text-box: cap alphabetic; text-box-edge: auto");
    assert_eq!(s.text_box_trim, TextBoxTrim::TrimBoth);
    assert_eq!(s.text_box_edge, TextBoxEdge::Auto);
}

#[test]
fn invalid_shorthand_is_ignored() {
    for bad in [
        "text-box: ",
        "text-box: cap cap",
        "text-box: trim-start trim-end",
        "text-box: normal normal",
        "text-box: normal trim-start",
        "text-box: trim-start normal",
        "text-box: auto text",
        "text-box: alphabetic",
        "text-box: text cap",
        "text-box: trim-both cap alphabetic extra",
        "text-box: 1px",
    ] {
        let s = one(&format!("text-box: trim-end ex alphabetic; {bad}"));
        assert_eq!(s.text_box_trim, TextBoxTrim::TrimEnd, "{bad}");
        assert_eq!(
            s.text_box_edge,
            edges(TextBoxOver::Ex, TextBoxUnder::Alphabetic),
            "{bad}"
        );
    }
}

#[test]
fn edge_is_inherited_and_trim_is_not() {
    let (_, c) = pair("text-box-edge: cap alphabetic", "");
    assert_eq!(
        c.text_box_edge,
        edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic)
    );
    let (_, c) = pair("text-box-edge: cap alphabetic", "text-box-edge: auto");
    assert_eq!(c.text_box_edge, TextBoxEdge::Auto);
    let (_, c) = pair("text-box-edge: cap alphabetic", "text-box-edge: initial");
    assert_eq!(c.text_box_edge, TextBoxEdge::Auto);
    let (_, c) = pair("text-box-edge: cap alphabetic", "text-box-edge: inherit");
    assert_eq!(
        c.text_box_edge,
        edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic)
    );
    let (_, c) = pair("text-box-trim: trim-both", "");
    assert_eq!(c.text_box_trim, TextBoxTrim::None);
    let (_, c) = pair("text-box-trim: trim-both", "text-box-trim: inherit");
    assert_eq!(c.text_box_trim, TextBoxTrim::TrimBoth);
    let (_, c) = pair("text-box: trim-both cap alphabetic", "");
    assert_eq!(c.text_box_trim, TextBoxTrim::None);
    assert_eq!(
        c.text_box_edge,
        edges(TextBoxOver::Cap, TextBoxUnder::Alphabetic)
    );
    let (_, c) = pair("text-box-edge: cap alphabetic", "text-box: trim-start");
    assert_eq!(c.text_box_trim, TextBoxTrim::TrimStart);
    assert_eq!(c.text_box_edge, TextBoxEdge::Auto);
}

#[test]
fn computed_values_serialize() {
    let s = one("text-box-trim: trim-both; text-box-edge: cap alphabetic");
    assert_eq!(
        computed_property_value(&s, "text-box-trim", None).as_deref(),
        Some("trim-both")
    );
    assert_eq!(
        computed_property_value(&s, "text-box-edge", None).as_deref(),
        Some("cap alphabetic")
    );
    assert_eq!(
        computed_property_value(&s, "text-box", None).as_deref(),
        Some("cap alphabetic")
    );
    let s = one("text-box-trim: trim-start");
    assert_eq!(
        computed_property_value(&s, "text-box-edge", None).as_deref(),
        Some("auto")
    );
    assert_eq!(
        computed_property_value(&s, "text-box", None).as_deref(),
        Some("trim-start")
    );
    let s = one("text-box: none cap");
    assert_eq!(
        computed_property_value(&s, "text-box-edge", None).as_deref(),
        Some("cap")
    );
    assert_eq!(
        computed_property_value(&s, "text-box", None).as_deref(),
        Some("none cap")
    );
    for (declared, canonical) in [
        ("text-box-edge: text text", "text"),
        ("text-box-edge: ideographic", "ideographic"),
        ("text-box-edge: ideographic ideographic", "ideographic"),
        (
            "text-box-edge: ideographic-ink ideographic-ink",
            "ideographic-ink",
        ),
        ("text-box-edge: text alphabetic", "text alphabetic"),
        ("text-box-edge: cap text", "cap"),
        ("text-box-edge: ex text", "ex"),
        ("text-box-edge: text ideographic", "text ideographic"),
        ("text-box-edge: ideographic text", "ideographic text"),
        (
            "text-box: trim-start ideographic ideographic",
            "trim-start ideographic",
        ),
    ] {
        let s = one(declared);
        if declared.starts_with("text-box:") {
            assert_eq!(
                computed_property_value(&s, "text-box", None).as_deref(),
                Some(canonical),
                "{declared}"
            );
        } else {
            assert_eq!(
                computed_property_value(&s, "text-box-edge", None).as_deref(),
                Some(canonical),
                "{declared}"
            );
            assert_eq!(
                computed_property_value(&s, "text-box", None),
                Some(format!("none {canonical}")),
                "{declared}"
            );
        }
    }
    let s = one("");
    assert_eq!(
        computed_property_value(&s, "text-box", None).as_deref(),
        Some("normal")
    );
    assert_eq!(
        computed_property_value(&s, "text-box-edge", None).as_deref(),
        Some("auto")
    );
}

#[test]
fn line_fit_edge_keywords_inheritance_and_serialization() {
    use TextBoxOver::{Cap, Ex, Ideographic as OIdeo, IdeographicInk as OInk, Text as OText};
    use TextBoxUnder::{Alphabetic, Ideographic as UIdeo, IdeographicInk as UInk, Text as UText};
    assert_eq!(one("").line_fit_edge, LineFitEdge::Leading);
    let edge = |v: &str| one(&format!("line-fit-edge: {v}")).line_fit_edge;
    assert_eq!(edge("leading"), LineFitEdge::Leading);
    assert_eq!(edge("LEADING"), LineFitEdge::Leading);
    assert_eq!(edge("text"), line_edges(OText, UText));
    assert_eq!(edge("cap"), line_edges(Cap, UText));
    assert_eq!(edge("ex"), line_edges(Ex, UText));
    assert_eq!(edge("ideographic"), line_edges(OIdeo, UIdeo));
    assert_eq!(edge("ideographic-ink"), line_edges(OInk, UInk));
    assert_eq!(edge("cap alphabetic"), line_edges(Cap, Alphabetic));
    assert_eq!(edge("cap ideographic"), line_edges(Cap, UIdeo));
    assert_eq!(edge("ex ideographic-ink"), line_edges(Ex, UInk));
    assert_eq!(edge("ideographic text"), line_edges(OIdeo, UText));
    assert_eq!(
        edge("ideographic-ink alphabetic"),
        line_edges(OInk, Alphabetic)
    );
    assert_eq!(edge("CAP ALPHABETIC"), line_edges(Cap, Alphabetic));
    for bad in [
        "",
        "alphabetic",
        "auto",
        "none",
        "normal",
        "leading text",
        "text leading",
        "leading leading",
        "text cap",
        "text ex",
        "alphabetic text",
        "cap cap",
        "1px",
        "leading cap extra",
    ] {
        let s = one(&format!(
            "line-fit-edge: ideographic text; line-fit-edge: {bad}"
        ));
        assert_eq!(s.line_fit_edge, line_edges(OIdeo, UText), "{bad}");
    }
    // Inherited; `initial` resets to `leading`.
    let (_, c) = pair("line-fit-edge: cap alphabetic", "");
    assert_eq!(c.line_fit_edge, line_edges(Cap, Alphabetic));
    let (_, c) = pair("line-fit-edge: cap alphabetic", "line-fit-edge: initial");
    assert_eq!(c.line_fit_edge, LineFitEdge::Leading);
    let (_, c) = pair("line-fit-edge: cap alphabetic", "line-fit-edge: inherit");
    assert_eq!(c.line_fit_edge, line_edges(Cap, Alphabetic));
    let (_, c) = pair("line-fit-edge: leading", "line-fit-edge: ideographic");
    assert_eq!(c.line_fit_edge, line_edges(OIdeo, UIdeo));
    // text-box-edge is independent of line-fit-edge.
    let (_, c) = pair("line-fit-edge: cap alphabetic", "text-box: trim-start");
    assert_eq!(c.text_box_edge, TextBoxEdge::Auto);
    assert_eq!(c.line_fit_edge, line_edges(Cap, Alphabetic));
    for (declared, canonical) in [
        ("line-fit-edge: leading", "leading"),
        ("line-fit-edge: text text", "text"),
        ("line-fit-edge: ideographic", "ideographic"),
        (
            "line-fit-edge: ideographic-ink ideographic-ink",
            "ideographic-ink",
        ),
        ("line-fit-edge: text alphabetic", "text alphabetic"),
        ("line-fit-edge: cap text", "cap"),
        ("line-fit-edge: ex text", "ex"),
        ("line-fit-edge: text ideographic", "text ideographic"),
        ("line-fit-edge: ideographic text", "ideographic text"),
    ] {
        let s = one(declared);
        assert_eq!(
            computed_property_value(&s, "line-fit-edge", None).as_deref(),
            Some(canonical),
            "{declared}"
        );
    }
}
