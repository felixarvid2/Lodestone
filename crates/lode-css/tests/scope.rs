//! `@scope` (CSS Cascade 6 §2.5): parsing, scoped matching (`:scope`, donut scopes, implicit
//! relative selectors), scope proximity in the cascade, nesting, and the resource caps.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(d: &mut Document, parent: NodeId, tag: &str, class: &str) -> NodeId {
    let attrs = if class.is_empty() {
        Vec::new()
    } else {
        vec![Attribute::new("class", class)]
    };
    let n = d.create_element(tag, attrs);
    d.append_child(parent, n).unwrap();
    n
}

/// `html > body`; returns the document and the body.
fn skeleton() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", "");
    let body = el(&mut d, html, "body", "");
    (d, body)
}

/// The `width` in px that the author sheet gives `n` (`auto` is reported as -1).
fn widths(d: &Document, css: &str, nodes: &[NodeId]) -> Vec<f32> {
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(d, &[&sheet]);
    nodes
        .iter()
        .map(|&n| match st.get(n).unwrap().width {
            LengthPercentageAuto::Px(v) => v,
            _ => -1.0,
        })
        .collect()
}

fn w(d: &Document, css: &str, n: NodeId) -> f32 {
    widths(d, css, &[n])[0]
}

fn diags(css: &str) -> Vec<String> {
    parse_stylesheet(css, Origin::Author).diagnostics().to_vec()
}

fn rules(css: &str) -> usize {
    parse_stylesheet(css, Origin::Author).rule_count()
}

#[test]
fn prelude_forms_parse() {
    for css in [
        "@scope (.a) { p { width: 1px } }",
        "@scope (.a, #b > c) { p { width: 1px } }",
        "@scope (.a) to (.b) { p { width: 1px } }",
        "@scope (.a) to(.b) { p { width: 1px } }",
        "@scope(.a) to (.b, .c p) { p { width: 1px } }",
        "@scope (.a) TO (:scope > .b) { p { width: 1px } }",
        "@scope { p { width: 1px } }",
    ] {
        assert_eq!(rules(css), 1, "{css}");
        assert!(diags(css).is_empty(), "{css}: {:?}", diags(css));
    }
}

#[test]
fn invalid_preludes_drop_the_whole_block() {
    for css in [
        "@scope () { p { width: 1px } }",
        "@scope (.a) to { p { width: 1px } }",
        "@scope (.a) to () { p { width: 1px } }",
        "@scope (.a) (.b) { p { width: 1px } }",
        "@scope (.a) to (.b) x { p { width: 1px } }",
        "@scope (.a::before) { p { width: 1px } }",
        "@scope (.a) to (.b::after) { p { width: 1px } }",
        "@scope (.a:unknown-link-state) { p { width: 1px } }",
        "@scope .a { p { width: 1px } }",
        "@scope (.a;",
        "@scope (.a);",
    ] {
        assert_eq!(rules(css), 0, "{css}");
        assert!(!diags(css).is_empty(), "{css}");
    }
    // The sheet recovers after a bad block.
    assert_eq!(rules("@scope () { p { width: 1px } } p { width: 2px }"), 1);
}

#[test]
fn cssom_parts_split_and_validate_the_prelude() {
    let pair =
        |a: Option<&str>, b: Option<&str>| Some((a.map(str::to_owned), b.map(str::to_owned)));
    assert_eq!(scope_parts("", false), pair(None, None));
    assert_eq!(
        scope_parts(" (.a, #b > .c) to (.slot) ", false),
        pair(Some(".a, #b > .c"), Some(".slot"))
    );
    assert_eq!(
        scope_parts("(.a) to(.b)", false),
        pair(Some(".a"), Some(".b"))
    );
    assert_eq!(
        scope_parts("(.a) TO (:scope > .b)", false),
        pair(Some(".a"), Some(":scope > .b"))
    );
    assert_eq!(scope_parts("to (> .b)", false), pair(None, Some("> .b")));
    assert_eq!(scope_parts("(> .a)", true), pair(Some("> .a"), None));
    assert_eq!(scope_parts("(> .a)", false), None);
    for bad in [
        "()",
        "(.a) to",
        "(.a) to ()",
        "(.a) (.b)",
        "(.a) to (.b) x",
        "(.a::before)",
        "(.a:unknown-link-state)",
        ".a",
        "(.a;",
    ] {
        assert_eq!(scope_parts(bad, false), None, "{bad}");
    }
}

#[test]
fn the_end_of_the_text_closes_the_prelude() {
    assert_eq!(scope_parts("(.a", false), Some((Some(".a".into()), None)));
}

#[test]
fn invalid_inner_selector_drops_only_that_rule() {
    let css = "@scope (.a) { p:bogus { width: 1px } q { width: 2px } }";
    assert_eq!(rules(css), 1);
    assert_eq!(diags(css).len(), 1);
}

#[test]
fn rules_match_descendants_of_the_root_only() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let p_in = el(&mut d, a, "p", "");
    let deep = el(&mut d, a, "section", "");
    let p_deep = el(&mut d, deep, "p", "");
    let p_out = el(&mut d, body, "p", "");
    let css = "@scope (.a) { p { width: 5px } }";
    assert_eq!(widths(&d, css, &[p_in, p_deep, p_out]), [5.0, 5.0, -1.0]);
}

#[test]
fn the_root_itself_needs_scope_to_match() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "p", "a");
    let child = el(&mut d, a, "p", "");
    // `p` is `:scope p`: it does not match the root, only its descendants.
    let css = "@scope (.a) { p { width: 5px } }";
    assert_eq!(widths(&d, css, &[a, child]), [-1.0, 5.0]);
    // `:scope` alone matches the root; `& `-less `:scope > p` the children.
    let css = "@scope (.a) { :scope { width: 7px } :scope > p { width: 5px } }";
    assert_eq!(widths(&d, css, &[a, child]), [7.0, 5.0]);
    // A leading combinator is relative to the root.
    let css = "@scope (.a) { > p { width: 3px } }";
    assert_eq!(widths(&d, css, &[a, child]), [-1.0, 3.0]);
}

#[test]
fn scope_in_the_middle_of_a_selector() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let p = el(&mut d, a, "p", "");
    let q = el(&mut d, p, "q", "");
    // `:scope` present: no implicit prefix (`p :scope` is the root inside a p: never).
    let css = "@scope (.a) { p :scope { width: 1px } :scope q { width: 2px } \
               p q { width: 3px } }";
    // `:scope q` has specificity (0,1,1) and beats `p q` (0,0,2).
    assert_eq!(widths(&d, css, &[a, q]), [-1.0, 2.0]);
}

#[test]
fn scope_outside_scope_is_the_document_element() {
    let (d, body) = skeleton();
    let css = ":scope { width: 9px }";
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(&d, &[&sheet]);
    let root = d.document_element().unwrap();
    assert!(matches!(
        st.get(root).unwrap().width,
        LengthPercentageAuto::Px(v) if v == 9.0
    ));
    assert!(!matches!(
        st.get(body).unwrap().width,
        LengthPercentageAuto::Px(_)
    ));
}

#[test]
fn donut_scope_excludes_the_limit_and_its_subtree() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let before = el(&mut d, a, "p", "");
    let lim = el(&mut d, a, "div", "lim");
    let p_lim = el(&mut d, lim, "p", "");
    let deep = el(&mut d, p_lim, "span", "");
    let after = el(&mut d, a, "p", "");
    let css = "@scope (.a) to (.lim) { * { width: 4px } }";
    // The limit element itself is excluded, and so is everything below it.
    assert_eq!(
        widths(&d, css, &[a, before, lim, p_lim, deep, after]),
        [-1.0, 4.0, -1.0, -1.0, -1.0, 4.0]
    );
    // The limit selector is relative to the root: `.x` means `:scope .x`.
    let css = "@scope (.a) to (.a) { p { width: 4px } }";
    assert_eq!(widths(&d, css, &[before, p_lim, after]), [4.0, 4.0, 4.0]);
    let css = "@scope (.a) to (:scope > .lim) { p { width: 4px } }";
    assert_eq!(widths(&d, css, &[before, p_lim, after]), [4.0, -1.0, 4.0]);
    let css = "@scope (.a) to (.lim > p) { p { width: 4px } }";
    assert_eq!(widths(&d, css, &[before, p_lim, after]), [4.0, -1.0, 4.0]);
}

#[test]
fn a_root_inside_a_limit_starts_a_new_scope() {
    // .a > .lim > .a > p: the inner .a is a root again although it sits below a limit.
    let (mut d, body) = skeleton();
    let a1 = el(&mut d, body, "div", "a");
    let lim = el(&mut d, a1, "div", "lim");
    let a2 = el(&mut d, lim, "div", "a");
    let p = el(&mut d, a2, "p", "");
    let css = "@scope (.a) to (.lim) { p { width: 4px } }";
    assert_eq!(w(&d, css, p), 4.0);
    // Without the inner root the paragraph would be cut off.
    let css = "@scope (.a#none, #x) to (.lim) { p { width: 4px } }";
    assert_eq!(w(&d, css, p), -1.0);
}

#[test]
fn scope_start_lists_make_several_roots() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b = el(&mut d, body, "div", "b");
    let c = el(&mut d, body, "div", "c");
    let pa = el(&mut d, a, "p", "");
    let pb = el(&mut d, b, "p", "");
    let pc = el(&mut d, c, "p", "");
    let css = "@scope (.a, .b) { p { width: 2px } }";
    assert_eq!(widths(&d, css, &[pa, pb, pc]), [2.0, 2.0, -1.0]);
}

#[test]
fn nearer_root_wins_regardless_of_order() {
    // .outer > .inner > p, both scopes match the paragraph with equal specificity. The inner
    // scope is nearer, so it wins although the outer one comes later in the source.
    let (mut d, body) = skeleton();
    let outer = el(&mut d, body, "div", "outer");
    let inner = el(&mut d, outer, "div", "inner");
    let p = el(&mut d, inner, "p", "");
    let css = "@scope (.inner) { p { width: 1px } } @scope (.outer) { p { width: 2px } }";
    assert_eq!(w(&d, css, p), 1.0);
    let css = "@scope (.outer) { p { width: 2px } } @scope (.inner) { p { width: 1px } }";
    assert_eq!(w(&d, css, p), 1.0);
    // The distance counts generations: a paragraph one level deeper still prefers .inner.
    let deeper = el(&mut d, p, "span", "");
    let css = "@scope (.outer) { span { width: 2px } } @scope (.inner) { span { width: 1px } }";
    assert_eq!(w(&d, css, deeper), 1.0);
}

#[test]
fn one_rule_matches_through_its_nearest_root() {
    // .a > .a > p: both divs are roots of `@scope (.a)`; the paragraph is at distance 1 from
    // the nearer one, and that is what competes with the other scope (distance 2 from .outer).
    let (mut d, body) = skeleton();
    let outer = el(&mut d, body, "div", "outer");
    let a1 = el(&mut d, outer, "div", "a");
    let a2 = el(&mut d, a1, "div", "a");
    let p = el(&mut d, a2, "p", "");
    let css = "@scope (.a) { p { width: 1px } } @scope (.outer) { p { width: 2px } }";
    assert_eq!(w(&d, css, p), 1.0);
    let css = "@scope (.outer) { p { width: 2px } } @scope (.a) { p { width: 1px } }";
    assert_eq!(w(&d, css, p), 1.0);
}

#[test]
fn specificity_beats_proximity() {
    let (mut d, body) = skeleton();
    let outer = el(&mut d, body, "div", "outer");
    let inner = el(&mut d, outer, "div", "inner");
    let p = el(&mut d, inner, "p", "k");
    // The farther scope's rule is more specific (class), so it wins.
    let css = "@scope (.inner) { p { width: 1px } } @scope (.outer) { p.k { width: 2px } }";
    assert_eq!(w(&d, css, p), 2.0);
    // The specificity of the scope-start selector is not added: `#nope`-like selectors in the
    // prelude do not help the rule.
    let css = "@scope (div#none, div.inner) { p { width: 1px } } p { width: 3px } \
               @scope (.outer) { p { width: 2px } }";
    // Equal specificity (0,0,1) for all three: scoped beats unscoped, nearer beats farther.
    assert_eq!(w(&d, css, p), 1.0);
}

#[test]
fn scoped_beats_unscoped_at_equal_specificity_but_not_when_less_specific() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let p = el(&mut d, a, "p", "");
    // Unscoped rule first or last: the scoped one wins at equal specificity.
    let css = "@scope (.a) { p { width: 1px } } p { width: 2px }";
    assert_eq!(w(&d, css, p), 1.0);
    let css = "p { width: 2px } @scope (.a) { p { width: 1px } }";
    assert_eq!(w(&d, css, p), 1.0);
    // A more specific unscoped rule wins: the scope-start `#a`-like specificity is not added.
    let css = "@scope (div.a) { p { width: 1px } } div p { width: 2px }";
    assert_eq!(w(&d, css, p), 2.0);
    // `:scope` counts as a pseudo-class (0,1,0): `:scope p` (0,1,1) beats `div p` (0,0,2).
    let css = "@scope (.a) { :scope p { width: 1px } } div p { width: 2px }";
    assert_eq!(w(&d, css, p), 1.0);
    // The implicit `:scope` counts nothing: `p` (0,0,1) loses to `div p`.
    let css = "@scope (.a) { p { width: 1px } } div p { width: 2px }";
    assert_eq!(w(&d, css, p), 2.0);
}

#[test]
fn important_and_order_still_apply() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let p = el(&mut d, a, "p", "");
    let css = "@scope (.a) { p { width: 1px } } p { width: 2px !important }";
    assert_eq!(w(&d, css, p), 2.0);
    // Same rule position: later declaration wins within one rule.
    let css = "@scope (.a) { p { width: 1px; width: 6px } }";
    assert_eq!(w(&d, css, p), 6.0);
    // Two scoped rules of one scope at the same proximity: the later one wins.
    let css = "@scope (.a) { p { width: 1px } p { width: 8px } }";
    assert_eq!(w(&d, css, p), 8.0);
}

#[test]
fn layers_come_before_specificity_and_proximity() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let p = el(&mut d, a, "p", "");
    // An unlayered rule beats a layered scoped one.
    let css = "@layer l { @scope (.a) { p { width: 1px } } } p { width: 2px }";
    assert_eq!(w(&d, css, p), 2.0);
    // Between layers, the later layer wins whatever the proximity.
    let outer = el(&mut d, body, "div", "outer");
    let inner = el(&mut d, outer, "div", "inner");
    let q = el(&mut d, inner, "p", "");
    let css = "@layer a, b; @layer a { @scope (.inner) { p { width: 1px } } } \
               @layer b { @scope (.outer) { p { width: 2px } } }";
    assert_eq!(w(&d, css, q), 2.0);
    // Inside one layer proximity decides.
    let css =
        "@layer a { @scope (.outer) { p { width: 2px } } @scope (.inner) { p { width: 1px } } }";
    assert_eq!(w(&d, css, q), 1.0);
    // @layer inside @scope keeps the scope.
    let css = "@scope (.inner) { @layer x { p { width: 5px } } }";
    assert_eq!(widths(&d, css, &[q, p]), [5.0, -1.0]);
}

#[test]
fn scope_inside_media_and_supports() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let p = el(&mut d, a, "p", "");
    let css = "@media (min-width: 1px) { @scope (.a) { p { width: 1px } } }";
    assert_eq!(w(&d, css, p), 1.0);
    let css = "@media (min-width: 99999px) { @scope (.a) { p { width: 1px } } }";
    assert_eq!(w(&d, css, p), -1.0);
    let css = "@supports (display: grid) { @scope (.a) { p { width: 1px } } }";
    assert_eq!(w(&d, css, p), 1.0);
    let css = "@supports (not-a-property: x) { @scope (.a) { p { width: 1px } } }";
    assert_eq!(w(&d, css, p), -1.0);
    // @media inside @scope.
    let css = "@scope (.a) { @media (min-width: 1px) { p { width: 3px } } }";
    assert_eq!(w(&d, css, p), 3.0);
    let css = "@scope (.a) { @media (min-width: 99999px) { p { width: 3px } } }";
    assert_eq!(w(&d, css, p), -1.0);
}

#[test]
fn nested_scopes_are_relative_to_the_outer_root() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b_in = el(&mut d, a, "div", "b");
    let p_in = el(&mut d, b_in, "p", "");
    let b_out = el(&mut d, body, "div", "b");
    let p_out = el(&mut d, b_out, "p", "");
    // `.b` inside `@scope (.a)` means `:scope .b`: the .b outside .a is not a root.
    let css = "@scope (.a) { @scope (.b) { p { width: 2px } } }";
    assert_eq!(widths(&d, css, &[p_in, p_out]), [2.0, -1.0]);
    // The outer scope's own rules still apply, with their own proximity.
    let css = "@scope (.a) { p { width: 1px } @scope (.b) { p { width: 2px } } }";
    assert_eq!(widths(&d, css, &[p_in, p_out]), [2.0, -1.0]);
    // `:scope` in the nested start is the outer root: `:scope > .b`.
    let css = "@scope (.a) { @scope (:scope > .b) { p { width: 2px } } }";
    assert_eq!(widths(&d, css, &[p_in, p_out]), [2.0, -1.0]);
    // The outer limit does not cut the inner scope's own descendants out of the inner scope,
    // but roots must be in the outer scope.
    let css = "@scope (.a) to (.b) { @scope (.b) { p { width: 2px } } }";
    assert_eq!(widths(&d, css, &[p_in, p_out]), [-1.0, -1.0]);
}

#[test]
fn scope_nested_inside_a_style_rule_is_relative_to_the_parent_rule() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b_in = el(&mut d, a, "div", "b");
    let p_in = el(&mut d, b_in, "p", "");
    let p_a = el(&mut d, a, "p", "");
    let b_out = el(&mut d, body, "div", "b");
    let p_out = el(&mut d, b_out, "p", "");
    // `.b` inside `.a` is `& .b` (a root inside `.a`), and `.p` is scoped to it.
    let css = ".a { @scope (.b) { p { width: 5px } } }";
    assert_eq!(widths(&d, css, &[p_in, p_a, p_out]), [5.0, -1.0, -1.0]);
    // `&` in the scope-start refers to the parent style rule's elements.
    let b_only = el(&mut d, body, "div", "b");
    let ab = el(&mut d, a, "div", "a b");
    let css = ".a { @scope (&.b) { :scope { width: 7px } } }";
    assert_eq!(
        widths(&d, css, &[b_only, ab, a, b_in]),
        [-1.0, 7.0, -1.0, -1.0]
    );
    // A nested @scope through a conditional group rule keeps the parent-relative start.
    let css = ".a { @media (min-width: 1px) { @scope (.b) { p { width: 6px } } } }";
    assert_eq!(widths(&d, css, &[p_in, p_out]), [6.0, -1.0]);
    let css = ".a { @media (min-width: 99999px) { @scope (.b) { p { width: 6px } } } }";
    assert_eq!(widths(&d, css, &[p_in, p_out]), [-1.0, -1.0]);
}

#[test]
fn scope_nested_in_a_style_rule_ampersand_is_where_scope() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b = el(&mut d, a, "div", "b");
    let c = el(&mut d, b, "div", "c");
    let ac = el(&mut d, b, "div", "a c");
    let abc = el(&mut d, b, "div", "a b c");
    // `&` in a scoped rule is `:where(:scope)`: it matches the scoping root, not the parent
    // style rule's elements.
    let css = ".a { @scope (.b) { &.c { width: 2px } } }";
    assert_eq!(widths(&d, css, &[b, c, ac, abc]), [-1.0, -1.0, -1.0, 2.0]);
    // `&` in the scope-end is relative to the root: `& > .lim` is a child limit of each root.
    let keep = el(&mut d, b, "p", "");
    let lim = el(&mut d, b, "div", "lim");
    let plim = el(&mut d, lim, "p", "");
    let css = ".a { @scope (.b) to (& > .lim) { p { width: 4px } } }";
    assert_eq!(widths(&d, css, &[keep, plim]), [4.0, -1.0]);
    // Direct declarations match the scoping root with zero specificity.
    let css = ".a { @scope (.b) { width: 1px } } .b { width: 2px }";
    assert_eq!(widths(&d, css, &[b, c]), [2.0, -1.0]);
    // The implicit rule has zero specificity, so a type selector written later still wins.
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b = el(&mut d, a, "div", "b");
    let css = ".a { @scope (.b) { width: 1px } } div { width: 3px }";
    assert_eq!(widths(&d, css, &[b]), [3.0]);
    // The zero-specificity scoped declaration still wins at zero proximity against an
    // unscoped `:where()` rule of the same specificity, regardless of source order.
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b = el(&mut d, a, "div", "b");
    let c = el(&mut d, b, "div", "c");
    let css = ".a { @scope (:where(& .b)) { width: 1px } } :where(.b) { width: 2px }";
    assert_eq!(widths(&d, css, &[b, c]), [1.0, -1.0]);
}

#[test]
fn scope_nested_in_a_style_rule_keeps_order_and_drops_bad_preludes_alone() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b = el(&mut d, a, "div", "b");
    let p = el(&mut d, a, "p", "");
    let q = el(&mut d, a, "q", "");
    // Declarations and sibling rules around a nested @scope keep their order and targets.
    let css =
        ".a { width: 6px; @scope (.b) { p { width: 1px } } p { width: 2px } q { width: 3px } }";
    assert_eq!(widths(&d, css, &[a, b, p, q]), [6.0, -1.0, 2.0, 3.0]);
    // An invalid nested prelude drops only the block, not sibling rules or declarations.
    let css =
        ".a { width: 6px; p { width: 2px } @scope (.b) to { p { width: 9px } } q { width: 3px } }";
    let sheet = parse_stylesheet(css, Origin::Author);
    assert_eq!(sheet.rule_count(), 3);
    assert!(
        sheet
            .diagnostics()
            .iter()
            .any(|m| m.contains("@scope rule dropped")),
        "{:?}",
        sheet.diagnostics()
    );
    let st = compute_styles(&d, &[&sheet]);
    for (n, want) in [(a, 6.0), (p, 2.0), (q, 3.0)] {
        assert!(
            matches!(
                st.get(n).unwrap().width,
                LengthPercentageAuto::Px(v) if v == want
            ),
            "{n:?}"
        );
    }
}

#[test]
fn nested_scopes_in_style_rules_proximity_and_outer_scope() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let b = el(&mut d, a, "div", "b");
    let p_b = el(&mut d, b, "p", "");
    let c = el(&mut d, b, "div", "c");
    let p_c = el(&mut d, c, "p", "");
    let css = ".a { @scope (.b) { p { width: 1px } @scope (.c) { p { width: 2px } } } }";
    assert_eq!(widths(&d, css, &[p_b, p_c]), [1.0, 2.0]);
    // Inside an outer @scope, the nested style rule's elements and the nested @scope start
    // stay within the outer scope.
    let (mut d, body) = skeleton();
    let outer = el(&mut d, body, "div", "outer");
    let card = el(&mut d, outer, "div", "card");
    let b = el(&mut d, card, "div", "b");
    let p_in = el(&mut d, b, "p", "");
    let b_outside = el(&mut d, outer, "div", "b");
    let p_out = el(&mut d, b_outside, "p", "");
    let far = el(&mut d, body, "div", "card");
    let b_far = el(&mut d, far, "div", "b");
    let p_far = el(&mut d, b_far, "p", "");
    let css = "@scope (.outer) { .card { @scope (.b) { p { width: 4px } } } }";
    assert_eq!(widths(&d, css, &[p_in, p_out, p_far]), [4.0, -1.0, -1.0]);
}

#[test]
fn cssom_parts_accept_style_rule_nested_prefixes() {
    let pair =
        |a: Option<&str>, b: Option<&str>| Some((a.map(str::to_owned), b.map(str::to_owned)));
    assert_eq!(scope_parts_in_style("(&.b)"), pair(Some("&.b"), None));
    assert_eq!(scope_parts_in_style("(> .b)"), pair(Some("> .b"), None));
    assert_eq!(
        scope_parts_in_style("(.b) to (& .lim)"),
        pair(Some(".b"), Some("& .lim"))
    );
    assert_eq!(scope_parts_in_style("()"), None);
    assert_eq!(scope_parts_in_style("(.b::before)"), None);
    // Top-level scope-start still rejects a leading combinator.
    assert_eq!(scope_parts("(> .a)", false), None);
}

#[test]
fn scope_nesting_is_capped() {
    let mut css = String::new();
    for _ in 0..12 {
        css.push_str("@scope (div) {");
    }
    css.push_str("p { width: 1px }");
    for _ in 0..12 {
        css.push('}');
    }
    let sheet = parse_stylesheet(&css, Origin::Author);
    assert_eq!(sheet.rule_count(), 0);
    assert!(
        sheet
            .diagnostics()
            .iter()
            .any(|m| m.contains("@scope nested deeper"))
    );
    // Within the cap it works.
    let mut css = String::new();
    for _ in 0..4 {
        css.push_str("@scope (div) {");
    }
    css.push_str("p { width: 1px }");
    for _ in 0..4 {
        css.push('}');
    }
    assert_eq!(rules(&css), 1);
}

#[test]
fn hostile_nested_scopes_in_style_rules_are_bounded() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let mut css = String::from(".a { ");
    for _ in 0..40 {
        css.push_str("@scope (div) {");
    }
    css.push_str("p { width: 1px }");
    css.push_str(&"}".repeat(40));
    css.push('}');
    let sheet = parse_stylesheet(&css, Origin::Author);
    assert!(
        sheet
            .diagnostics()
            .iter()
            .any(|m| m.contains("@scope nested deeper")),
        "{:?}",
        sheet.diagnostics()
    );
    let st = compute_styles(&d, &[&sheet]);
    assert!(st.get(a).is_some());
    // A wide parent selector list in a nested scope start is bounded by the selector caps.
    let parents = vec![".a"; 20].join(",");
    let css = format!("{parents} {{ @scope (& & & p) {{ p {{ width: 1px }} }} }}");
    let sheet = parse_stylesheet(&css, Origin::Author);
    assert!(sheet.rule_count() <= 2);
}

#[test]
fn scope_block_count_is_capped() {
    let mut css = String::new();
    for i in 0..100 {
        css.push_str(&format!("@scope (.a{i}) {{ p {{ width: 1px }} }}"));
    }
    let sheet = parse_stylesheet(&css, Origin::Author);
    assert_eq!(sheet.rule_count(), 64);
    assert!(sheet.diagnostics().iter().any(|m| m.contains("36 @scope")));
}

fn doc_with_style(style_in_div: bool, css: &str) -> (Document, NodeId, NodeId, NodeId) {
    let (mut d, body) = skeleton();
    let holder = el(&mut d, body, "div", "holder");
    let p_in = el(&mut d, holder, "p", "");
    let p_out = el(&mut d, body, "p", "");
    let style = d.create_element("style", Vec::new());
    let t = d.create_text(css);
    d.append_child(style, t).unwrap();
    let parent = if style_in_div { holder } else { body };
    d.append_child(parent, style).unwrap();
    (d, holder, p_in, p_out)
}

fn styled_width(d: &Document, n: NodeId) -> f32 {
    let sheets = author_stylesheets(d);
    let refs: Vec<&Stylesheet> = sheets.iter().collect();
    match compute_styles(d, &refs).get(n).unwrap().width {
        LengthPercentageAuto::Px(v) => v,
        _ => -1.0,
    }
}

#[test]
fn prelude_less_scope_is_rooted_at_the_style_elements_parent() {
    let css = "@scope { p { width: 3px } :scope { width: 9px } }";
    let (d, holder, p_in, p_out) = doc_with_style(true, css);
    assert_eq!(styled_width(&d, p_in), 3.0);
    assert_eq!(styled_width(&d, p_out), -1.0);
    assert_eq!(styled_width(&d, holder), 9.0);
    // A style in the body scopes the whole body.
    let (d, holder, p_in, p_out) = doc_with_style(false, css);
    assert_eq!(styled_width(&d, p_in), 3.0);
    assert_eq!(styled_width(&d, p_out), 3.0);
    assert_eq!(styled_width(&d, holder), -1.0);
    // With a limit.
    let css = "@scope to (.holder) { p { width: 3px } }";
    let (d, _, p_in, p_out) = doc_with_style(false, css);
    assert_eq!(styled_width(&d, p_in), -1.0);
    assert_eq!(styled_width(&d, p_out), 3.0);
}

#[test]
fn prelude_less_scope_without_an_owner_is_rooted_at_the_document_element() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", "");
    let css = "@scope { p { width: 3px } :scope { width: 9px } }";
    assert_eq!(w(&d, css, p), 3.0);
    let root = d.document_element().unwrap();
    assert_eq!(w(&d, css, root), 9.0);
}

#[test]
fn pseudo_elements_work_in_scoped_rules() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let p = el(&mut d, a, "p", "");
    let sheet = parse_stylesheet(
        "@scope (.a) { p::before { content: 'x'; width: 4px } }",
        Origin::Author,
    );
    assert_eq!(sheet.rule_count(), 1);
    let st = compute_styles(&d, &[&sheet]);
    assert!(st.pseudo(p, PseudoElement::Before).is_some());
}

#[test]
fn hostile_scopes_stay_fast() {
    use std::time::{Duration, Instant};
    // 4000 nested divs, 60 scopes with limits and nested scopes, all matching everywhere.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", "");
    let mut cur = el(&mut d, html, "body", "");
    for i in 0..4000 {
        cur = el(&mut d, cur, "div", if i % 2 == 0 { "a" } else { "b" });
    }
    let mut css = String::new();
    for i in 0..60 {
        css.push_str(&format!(
            "@scope (div, .a{i}) to (div div, .b > .a) {{ div div div {{ width: {}px }} \
             :scope :scope {{ color: red }} @scope (div) to (div div) {{ div {{ width: 1px }} }} }}",
            i + 1
        ));
    }
    let sheet = parse_stylesheet(&css, Origin::Author);
    let start = Instant::now();
    let st = compute_styles(&d, &[&sheet]);
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(60),
        "hostile @scope took {elapsed:?}"
    );
    assert!(st.get(cur).is_some());
}

#[test]
fn incremental_scope_rebuilds_boundary_paths_and_skips_unrelated_siblings() {
    let (mut d, body) = skeleton();
    d.enable_mutation_log();
    let outer = el(&mut d, body, "section", "card");
    let inner = el(&mut d, outer, "article", "entry");
    let limit = el(&mut d, inner, "section", "");
    let p = el(&mut d, limit, "p", "");
    let other = el(&mut d, body, "p", "");
    for _ in 0..50 {
        el(&mut d, body, "p", "");
    }
    let sheet = parse_stylesheet(
        "@scope (.card) to ([data-stop]) { p { width:20px } @scope (.entry) { p {width:40px} } }",
        Origin::Author,
    );
    let sheets = [&sheet];
    let mut st = compute_styles(&d, &sheets);
    assert_eq!(st.get(p).unwrap().width, LengthPercentageAuto::Px(40.));
    d.take_mutations();
    for (node, name, value) in [
        (p, "class", Some("new")),
        (limit, "data-stop", Some("1")),
        (limit, "data-stop", None),
        (inner, "class", Some("")),
        (outer, "class", Some("other")),
        (outer, "class", Some("card")),
        (inner, "class", Some("entry")),
    ] {
        if let Some(value) = value {
            d.set_attribute(node, name, value);
        } else {
            d.remove_attribute(node, name);
        }
        let batch = d.take_mutations();
        let roots = roots_from_mutations(&d, &batch).unwrap();
        let outcome =
            restyle(&d, &sheets, Viewport::default(), &mut st, &roots).expect("bounded scope");
        assert!((1..=4).contains(&outcome.recomputed), "{outcome:?}");
        let fresh = compute_styles(&d, &sheets);
        for id in [p, outer, inner, limit, other] {
            assert_eq!(st.get(id), fresh.get(id), "{name} = {value:?}");
        }
    }
}

#[test]
fn incremental_scope_keeps_full_fallback_for_complex_or_excessive_boundaries() {
    // Each `p.a` spends one test for each of the starts, and there are too many for all.
    let excessive = vec![".a:not(.a)"; 500].join(",");
    let (mut d, body) = skeleton();
    d.enable_mutation_log();
    let p = el(&mut d, body, "p", "");
    for _ in 0..200 {
        el(&mut d, body, "p", "a");
    }
    for css in [
        "@scope (.a + .b) { p { color:red } }".to_owned(),
        "@scope (.a) { + .b { color:red } }".to_owned(),
        "@scope (:nth-child(2 of .a)) { p { color:red } }".to_owned(),
        format!("@scope ({excessive}) {{ p {{color:red}} }}").repeat(2),
    ] {
        let sheet = parse_stylesheet(&css, Origin::Author);
        let mut st = compute_styles(&d, &[&sheet]);
        d.take_mutations();
        d.set_attribute(p, "class", "a");
        let batch = d.take_mutations();
        let roots = roots_from_mutations(&d, &batch).unwrap();
        assert!(restyle(&d, &[&sheet], Viewport::default(), &mut st, &roots).is_none());
        d.remove_attribute(p, "class");
    }
}

#[test]
fn sibling_combinators_reach_following_siblings() {
    let (mut d, body) = skeleton();
    let holder = el(&mut d, body, "div", "holder");
    let a = el(&mut d, holder, "div", "a");
    let pa = el(&mut d, a, "p", "");
    let s1 = el(&mut d, holder, "div", "sib");
    let p1 = el(&mut d, s1, "p", "");
    let s2 = el(&mut d, holder, "div", "sib");
    let p2 = el(&mut d, s2, "p", "");
    let s3 = el(&mut d, holder, "div", "sib");
    let p3 = el(&mut d, s3, "p", "");
    // `~ .sib` reaches every following sibling with the class, not the root or earlier nodes.
    let css = "@scope (.a) { ~ .sib { width: 3px } ~ .sib p { width: 5px } > p { width: 6px } }";
    assert_eq!(
        widths(&d, css, &[a, pa, s1, p1, s2, p2, s3, p3]),
        [-1.0, 6.0, 3.0, 5.0, 3.0, 5.0, 3.0, 5.0]
    );
    // `+` matches only the next sibling.
    let css = "@scope (.a) { + .sib { width: 4px } :scope + .sib { width: 7px } }";
    assert_eq!(widths(&d, css, &[s1, s2, s3]), [7.0, -1.0, -1.0]);
    // A sibling limit excludes the limit and cuts off the following siblings' horizontal scope.
    let css = "@scope (.a) to (+ .sib) { ~ .sib { width: 8px } }";
    assert_eq!(widths(&d, css, &[s1, s2, s3]), [-1.0, -1.0, -1.0]);
    // The root itself stays in scope, and its descendants are unaffected by a sibling limit.
    let css = "@scope (.a) to (+ .sib) { :scope { width: 9px } > p { width: 2px } }";
    assert_eq!(widths(&d, css, &[a, pa]), [9.0, 2.0]);
}

#[test]
fn nested_scope_start_and_end_accept_relative_combinators() {
    let (mut d, body) = skeleton();
    let holder = el(&mut d, body, "div", "holder");
    let a = el(&mut d, holder, "div", "a");
    let pa = el(&mut d, a, "p", "");
    let s1 = el(&mut d, holder, "div", "b");
    let p1 = el(&mut d, s1, "p", "");
    let s2 = el(&mut d, holder, "div", "b");
    let p2 = el(&mut d, s2, "p", "");
    let out = el(&mut d, holder, "div", "out");
    let pout = el(&mut d, out, "p", "");
    // `+ .b` roots the inner scope at the root's next sibling; `~ .b` at all later .b siblings.
    let css = "@scope (.a) { @scope (+ .b) { p { width: 3px } } }";
    assert_eq!(
        widths(&d, css, &[pa, p1, p2, pout]),
        [-1.0, 3.0, -1.0, -1.0]
    );
    let css = "@scope (.a) { @scope (~ .b) { p { width: 4px } } }";
    assert_eq!(widths(&d, css, &[pa, p1, p2, pout]), [-1.0, 4.0, 4.0, -1.0]);
    // Without a leading combinator the inner start is still a descendant of the outer root.
    let css = "@scope (.a) { @scope (.b) { p { width: 5px } } }";
    assert_eq!(
        widths(&d, css, &[pa, p1, p2, pout]),
        [-1.0, -1.0, -1.0, -1.0]
    );
    // A non-relative scope-start may itself use sibling combinators.
    let css = "@scope (.a + .b) { p { width: 6px } }";
    assert_eq!(widths(&d, css, &[p1, p2, pout]), [6.0, -1.0, -1.0]);
    let css = "@scope (.a ~ .b) { p { width: 7px } }";
    assert_eq!(widths(&d, css, &[p1, p2, pout]), [7.0, 7.0, -1.0]);
}

#[test]
fn scope_end_tilde_limiter_cuts_off_later_siblings() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let keep = el(&mut d, a, "p", "");
    let x = el(&mut d, body, "div", "sib");
    let stop = el(&mut d, body, "div", "stop");
    let pstop = el(&mut d, stop, "p", "");
    let z = el(&mut d, body, "div", "sib");
    let css = "@scope (.a) to (~ .stop) { ~ .sib { width: 1px } }";
    // `.x` is before the first `.stop` limit and stays; `.stop` and the `.sib` after it are cut.
    assert_eq!(
        widths(&d, css, &[keep, x, stop, pstop, z]),
        [-1.0, 1.0, -1.0, -1.0, -1.0]
    );
}

#[test]
fn scope_end_child_combinator_is_relative_to_the_root() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", "a");
    let lim = el(&mut d, a, "div", "lim");
    let plim = el(&mut d, lim, "p", "");
    let deep = el(&mut d, plim, "span", "");
    let keep = el(&mut d, a, "div", "keep");
    let pkeep = el(&mut d, keep, "p", "");
    let css = "@scope (.a) to (> .lim) { p { width: 4px } }";
    assert_eq!(widths(&d, css, &[pkeep, plim, deep]), [4.0, -1.0, -1.0]);
}

#[test]
fn sibling_hops_count_toward_proximity() {
    let (mut d, body) = skeleton();
    let holder = el(&mut d, body, "div", "holder");
    let r1 = el(&mut d, holder, "div", "r1");
    let r2 = el(&mut d, holder, "div", "r2");
    let mid = el(&mut d, holder, "div", "");
    let t = el(&mut d, holder, "div", "t");
    // Both roots reach `.t` via `~ .t`; `.r2` is fewer sibling hops away, so it wins in either
    // source order (proximity sorts before order of appearance).
    let css = "@scope (.r1) { ~ .t { width: 1px } } @scope (.r2) { ~ .t { width: 2px } }";
    assert_eq!(w(&d, css, t), 2.0);
    let css = "@scope (.r2) { ~ .t { width: 2px } } @scope (.r1) { ~ .t { width: 1px } }";
    assert_eq!(w(&d, css, t), 2.0);
    // A generation from an ancestor root is one hop, fewer than three sibling hops.
    let css = "@scope (.holder) { .t { width: 5px } } @scope (.r1) { ~ .t { width: 1px } }";
    assert_eq!(w(&d, css, t), 5.0);
    // The root itself has proximity 0 and beats any sibling hop.
    let css = "@scope (.r1) { ~ .t { width: 1px } } @scope (.t) { :scope { width: 3px } }";
    assert_eq!(w(&d, css, t), 3.0);
    let _ = (r1, r2, mid);
}

#[test]
fn hostile_sibling_scopes_stay_fast() {
    use std::time::{Duration, Instant};
    let (mut d, body) = skeleton();
    let holder = el(&mut d, body, "div", "holder");
    let mut cur = holder;
    for i in 0..600 {
        cur = el(&mut d, cur, "div", if i % 2 == 0 { "a" } else { "b" });
    }
    let mut css = String::new();
    for i in 0..16 {
        css.push_str(&format!(
            "@scope (.a, .b{i}) to (+ .b) {{ ~ .b div, + .b div {{ width: {}px }} @scope (~ .a) to (> .b) {{ div {{ width: 2px }} }} }}",
            i + 1
        ));
    }
    let sheet = parse_stylesheet(&css, Origin::Author);
    let start = Instant::now();
    let st = compute_styles(&d, &[&sheet]);
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(60),
        "hostile sibling @scope took {elapsed:?}"
    );
    assert!(st.get(cur).is_some());
}
