//! Generation-tagged styles (`docs/design/INVALIDATION_AND_NODE_IDS.md`, step 4): a node freed by
//! `Document::collect` leaves no style behind, and a node that reuses its slot never shows it.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

const VP: Viewport = Viewport {
    width: 200.0,
    height: 100.0,
    device_pixel_ratio: 1.0,
};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

const CSS: &str = ".red { color: #f00; background-color: #f00 } .red::before { content: 'x' }
    p::first-letter { color: #00f } ::selection { color: #123456 }";

fn setup() -> (Document, Stylesheet, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    d.enable_mutation_log();
    (d, parse_stylesheet(CSS, Origin::Author), html, body)
}

#[test]
fn a_reused_slot_never_shows_the_old_style() {
    let (mut d, sheet, _, body) = setup();
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let red = el(&mut d, body, "p", &[("class", "red")]);
    let mut styled = compute_styles_with_containers(&d, &sheets, VP, &ContainerSizes::new());
    let old_color = styled.get(red).unwrap().color;
    assert!(styled.pseudo(red, PseudoElement::Before).is_some());
    assert!(styled.has_first_letter(red));
    d.take_mutations();

    d.detach(red);
    let batch = d.take_mutations();
    let roots = roots_from_mutations(&d, &batch).unwrap();
    restyle(&d, &sheets, VP, &mut styled, &roots).unwrap();
    assert!(d.get(red).is_some(), "detached, not freed yet");
    assert_eq!(d.collect(), 1);
    styled.forget_dead(&d);
    assert!(styled.get(red).is_none(), "a stale id has no style");
    assert!(styled.pseudo(red, PseudoElement::Before).is_none());
    assert!(!styled.has_first_letter(red));
    assert!(styled.selection_style(red).is_none());

    // The new node takes the slot; until it is styled it has no style at all.
    let fresh = d.create_element("div", Vec::new());
    assert_eq!(fresh.index(), red.index());
    d.append_child(body, fresh).unwrap();
    assert!(
        styled.get(fresh).is_none(),
        "the old owner's style is not shown"
    );
    assert!(styled.get(red).is_none());
    assert!(styled.pseudo(fresh, PseudoElement::Before).is_none());
    assert!(!styled.has_first_letter(fresh));

    // The incremental restyle computes the new style (the plain one) and not the old.
    let batch = d.take_mutations();
    let roots = roots_from_mutations(&d, &batch).unwrap();
    restyle(&d, &sheets, VP, &mut styled, &roots).unwrap();
    let s = styled.get(fresh).unwrap();
    assert_ne!(s.color, old_color);
    assert!(styled.pseudo(fresh, PseudoElement::Before).is_none());
    assert!(styled.get(red).is_none());
    assert!(styled.same_styles(
        &compute_styles_with_containers(&d, &sheets, VP, &ContainerSizes::new()),
        &d
    ));
}

#[test]
fn styles_survive_a_collection_of_other_nodes() {
    let (mut d, sheet, _, body) = setup();
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let keep = el(&mut d, body, "div", &[("class", "red")]);
    let gone = el(&mut d, body, "div", &[("class", "red")]);
    let styled = compute_styles_with_containers(&d, &sheets, VP, &ContainerSizes::new());
    let mut styled2 = styled.clone();
    d.detach(gone);
    d.take_mutations();
    assert_eq!(d.collect_keeping(&[]), 1);
    styled2.forget_dead(&d);
    assert_eq!(styled2.get(keep), styled.get(keep));
    assert!(styled2.get(gone).is_none());
    assert!(styled2.pseudo(keep, PseudoElement::Before).is_some());
}

#[test]
fn a_full_restyle_after_reuse_has_only_live_styles() {
    let (mut d, sheet, _, body) = setup();
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    for round in 0..50 {
        let n = el(
            &mut d,
            body,
            "span",
            &[("class", if round % 2 == 0 { "red" } else { "" })],
        );
        let s = compute_styles_with_containers(&d, &sheets, VP, &ContainerSizes::new());
        assert_eq!(
            s.get(n).unwrap().color == s.get(body).unwrap().color,
            round % 2 == 1
        );
        d.detach(n);
        d.take_mutations();
        d.collect();
    }
    assert!(d.len() < 10, "slots are reused: {}", d.len());
}
