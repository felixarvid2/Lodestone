//! `:target` and `:target-within`: parsing, matching against the document's target and the
//! incremental restyle a target change causes.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// html > body > (div#wrap > (p#a, p#b), span#c).
struct Page {
    doc: Document,
    html: NodeId,
    body: NodeId,
    wrap: NodeId,
    a: NodeId,
    b: NodeId,
    c: NodeId,
}

fn page() -> Page {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let wrap = el(&mut doc, body, "div", &[("id", "wrap")]);
    let a = el(&mut doc, wrap, "p", &[("id", "a")]);
    let b = el(&mut doc, wrap, "p", &[("id", "b")]);
    let c = el(&mut doc, body, "span", &[("id", "c")]);
    Page {
        doc,
        html,
        body,
        wrap,
        a,
        b,
        c,
    }
}

fn styled(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[user_agent_stylesheet(), &s])
}

fn bg(st: &StyledDocument, n: NodeId) -> Color {
    st.get(n).unwrap().background_color
}

fn color(st: &StyledDocument, n: NodeId) -> Color {
    st.get(n).unwrap().color
}

const RED: Color = Color::rgb(255, 0, 0);
const GREEN: Color = Color::rgb(0, 255, 0);
const BLUE: Color = Color::rgb(0, 0, 255);
const YELLOW: Color = Color::rgb(255, 255, 0);
const GRAY: Color = Color::rgb(0x12, 0x34, 0x56);

const CSS: &str = ":target { color: red } :target-within { background-color: #0f0 }";

#[test]
fn target_matches_the_document_target_and_target_within_its_chain() {
    let mut p = page();
    let plain = styled(&p.doc, "");
    let none = color(&plain, p.a);

    // No target: nothing matches.
    let st = styled(&p.doc, CSS);
    for n in [p.html, p.body, p.wrap, p.a, p.b, p.c] {
        assert_eq!(bg(&st, n), bg(&plain, n));
        assert_eq!(color(&st, n), none);
    }

    // `#a` is the target: it matches `:target` and `:target-within`, and so do its ancestors.
    assert!(p.doc.set_target(Some(p.a)));
    let st = styled(&p.doc, CSS);
    assert_eq!(color(&st, p.a), RED);
    assert_eq!(bg(&st, p.a), GREEN);
    for n in [p.html, p.body, p.wrap] {
        assert_eq!(bg(&st, n), GREEN, "{n:?}");
    }
    assert_eq!(bg(&st, p.b), bg(&plain, p.b));
    assert_eq!(bg(&st, p.c), bg(&plain, p.c));
    assert_eq!(color(&st, p.b), none);
    assert_eq!(color(&st, p.c), none);

    // Moving the target to `#b`: `#a` loses both pseudo-classes, the shared ancestors keep
    // `:target-within`.
    assert!(p.doc.set_target(Some(p.b)));
    let st = styled(&p.doc, CSS);
    assert_eq!(bg(&st, p.wrap), GREEN);
    assert_eq!(bg(&st, p.a), bg(&plain, p.a));
    assert_eq!(color(&st, p.a), none);
    assert_eq!(bg(&st, p.b), GREEN);
    assert_eq!(color(&st, p.b), RED);

    // `#c` is outside `#wrap`: the wrapper is not an ancestor of the target.
    assert!(p.doc.set_target(Some(p.c)));
    let st = styled(&p.doc, CSS);
    assert_eq!(bg(&st, p.body), GREEN);
    assert_eq!(bg(&st, p.wrap), bg(&plain, p.wrap));
    assert_eq!(color(&st, p.c), RED);

    // No target again (the fragment names nothing): nothing matches.
    assert!(p.doc.set_target(None));
    let st = styled(&p.doc, CSS);
    for n in [p.html, p.body, p.wrap, p.a, p.b, p.c] {
        assert_eq!(bg(&st, n), bg(&plain, n));
        assert_eq!(color(&st, n), none);
    }
    assert_eq!(p.doc.target(), None);
    assert!(!p.doc.set_target(None), "unchanged");
}

#[test]
fn target_parses_in_arguments_and_bad_forms_are_rejected() {
    let mut d = page();
    let plain = styled(&d.doc, "");
    let none = color(&plain, d.a);
    assert!(d.doc.set_target(Some(d.a)));

    // Inside `:is()`, `:not()`, `:has()` and `:nth-child(.. of S)`.
    let st = styled(&d.doc, "p:is(:target) { color: red }");
    assert_eq!(color(&st, d.a), RED);
    assert_eq!(color(&st, d.b), none);

    let st = styled(&d.doc, "p:not(:target) { color: red }");
    assert_eq!(color(&st, d.a), none);
    assert_eq!(color(&st, d.b), RED);

    let st = styled(
        &d.doc,
        "body:has(> div > :target) { background-color: #0f0 }",
    );
    assert_eq!(bg(&st, d.body), GREEN);
    let st = styled(&d.doc, "body:has(> span:target) { background-color: #0f0 }");
    assert_eq!(bg(&st, d.body), bg(&plain, d.body));

    let st = styled(&d.doc, "p:nth-child(1 of :target) { color: red }");
    assert_eq!(color(&st, d.a), RED);
    assert_ne!(none, RED);

    // `:target-within` in the ancestor position reaches descendants of the chain: both `p`
    // children of the wrapper match, the `span` beside it does not.
    let st = styled(&d.doc, ":target-within > p { background-color: #0f0 }");
    assert_eq!(bg(&st, d.a), GREEN);
    assert_eq!(bg(&st, d.b), GREEN);
    assert_eq!(bg(&st, d.c), bg(&plain, d.c));

    // Functional forms are selector errors, so the rule is dropped.
    for css in [
        "p:target(x) { color: red }",
        "p:target-within(x) { color: red }",
    ] {
        let s = parse_stylesheet(css, Origin::Author);
        assert_eq!(s.diagnostics().len(), 1, "{css}");
        let st = compute_styles(&d.doc, &[user_agent_stylesheet(), &s]);
        assert_eq!(color(&st, d.a), none, "{css}");
    }
}

#[test]
fn uses_target_state_tells_which_sheets_need_a_restyle() {
    let uses = |css: &str| parse_stylesheet(css, Origin::Author).uses_target_state();
    assert!(uses("a:target { color: red }"));
    assert!(uses("div:target-within p { color: red }"));
    assert!(uses("p:is(:target) { color: red }"));
    assert!(uses("p:not(:target) { color: red }"));
    assert!(uses("div:has(> :target-within) { color: red }"));
    assert!(uses("li:nth-child(1 of :target) { color: red }"));
    assert!(uses("@scope (.a) { :target { color: red } }"));
    assert!(!uses("a:hover { color: red }"));
    assert!(!uses("a:focus-within { color: red }"));
    assert!(!uses("p { color: red }"));
    assert!(!uses(""));
}

const VP: Viewport = Viewport {
    width: 200.0,
    height: 100.0,
    device_pixel_ratio: 1.0,
};

#[test]
fn a_target_change_restyles_incrementally() {
    let mut p = page();
    p.doc.enable_mutation_log();
    let css = "p { color: #123456 } :target { color: red } \
               :target-within { background-color: #0f0 } \
               :target-within > p { color: #00f } :target + p { color: #ff0 } \
               #wrap:target-within + span { background-color: #abc }";
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&p.doc, &sheets, VP, &ContainerSizes::new());
    let nodes = [p.html, p.body, p.wrap, p.a, p.b, p.c];

    let step = |doc: &mut Document, styled: &mut StyledDocument, target: Option<NodeId>| {
        assert!(doc.set_target(target));
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).expect("roots");
        let outcome = restyle(doc, &sheets, VP, styled, &roots).expect("incremental");
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        for n in nodes {
            assert_eq!(
                styled.get(n).map(|s| (s.color, s.background_color)),
                full.get(n).map(|s| (s.color, s.background_color)),
                "{n:?}"
            );
        }
        outcome
    };

    // `#a` becomes the target: it matches `:target` and `:target-within > p` (the more specific
    // rule, blue), its next sibling `#b` turns yellow (`:target + p`), the wrapper turns green
    // and its next sibling `span#c` gets its background.
    let o = step(&mut p.doc, &mut styled, Some(p.a));
    assert_eq!(color(&styled, p.a), BLUE);
    assert_eq!(bg(&styled, p.a), GREEN);
    assert_eq!(color(&styled, p.b), YELLOW);
    assert_eq!(bg(&styled, p.wrap), GREEN);
    assert_eq!(bg(&styled, p.c), Color::rgb(0xaa, 0xbb, 0xcc));
    assert!(o.changes.iter().any(|(n, _)| *n == p.a));
    assert!(o.changes.iter().any(|(n, _)| *n == p.b));
    assert!(o.changes.iter().any(|(n, _)| *n == p.wrap));
    assert!(o.changes.iter().any(|(n, _)| *n == p.c));
    assert!(o.recomputed <= nodes.len());

    // Move the target to `#b`: `#a` loses `:target + p` (yellow) but is still a `p` child of
    // the `:target-within` wrapper (blue on green), `#b` turns blue, `#c` keeps its background.
    let o = step(&mut p.doc, &mut styled, Some(p.b));
    assert_eq!(color(&styled, p.a), BLUE);
    assert_eq!(
        bg(&styled, p.a),
        Color::TRANSPARENT,
        "#a is not target-within"
    );
    assert_eq!(color(&styled, p.b), BLUE);
    assert_eq!(bg(&styled, p.b), GREEN);
    assert_eq!(bg(&styled, p.c), Color::rgb(0xaa, 0xbb, 0xcc));
    assert!(o.changes.iter().any(|(n, _)| *n == p.a));

    // Remove the target: nothing matches again.
    let o = step(&mut p.doc, &mut styled, None);
    assert_eq!(color(&styled, p.a), GRAY);
    assert_eq!(bg(&styled, p.a), Color::TRANSPARENT);
    assert_eq!(color(&styled, p.b), GRAY);
    assert_eq!(bg(&styled, p.b), Color::TRANSPARENT);
    assert_eq!(bg(&styled, p.wrap), Color::TRANSPARENT);
    assert_eq!(bg(&styled, p.c), Color::TRANSPARENT);
    assert!(o.changes.iter().any(|(n, _)| *n == p.b));
    assert!(o.changes.iter().any(|(n, _)| *n == p.c));
}
