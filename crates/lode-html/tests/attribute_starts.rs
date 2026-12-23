//! Where the values of event handler content attributes (`on*`) start in a parsed document's
//! source (`Document::attribute_start`): kept only for elements the document parser creates
//! from a start tag's own attributes, and only while the value is the one the parser saw.

use lode_dom::{Document, NodeId};
use lode_html::{ParserOptions, Tokenizer, parse_fragment};

/// A document parsed the way the host parses one it displays (with a script hook).
fn parse_document(html: &str) -> lode_html::ParseOutput {
    lode_html::parse_document_with_script_hook(html, ParserOptions::default(), &mut |_, _| {})
}

fn by_id(doc: &Document, id: &str) -> NodeId {
    doc.descendants(doc.root())
        .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(id))
        .unwrap_or_else(|| panic!("no #{id}"))
}

#[test]
fn values_of_on_attributes_start_where_the_source_has_them() {
    let doc = parse_document(concat!(
        "<!doctype html>\r\n",
        "<p>\u{e9}</p><button id=a onclick=\"x()\" title=t onKeyUp=z onmouseover='y'>\n",
        "<div id=b\n",
        "  onclick=\"\n  q()\"></div><img id=c onerror=e><a id=d onclick=1 onclick=2>",
        "</p onclick=no>",
    ))
    .document;
    let a = by_id(&doc, "a");
    assert_eq!(doc.attribute_start(a, "onclick"), Some((2, 31)));
    assert_eq!(doc.attribute_start(a, "onkeyup"), Some((2, 52)));
    assert_eq!(doc.attribute_start(a, "onmouseover"), Some((2, 67)));
    // Only `on*` attributes are recorded.
    assert_eq!(doc.attribute_start(a, "title"), None);
    assert_eq!(doc.attribute_start(a, "id"), None);
    assert_eq!(
        doc.attribute_start(by_id(&doc, "b"), "onclick"),
        Some((4, 12))
    );
    assert_eq!(
        doc.attribute_start(by_id(&doc, "c"), "onerror"),
        Some((5, 32))
    );
    // The first of two duplicates is kept.
    let d = by_id(&doc, "d");
    assert_eq!(doc.element(d).unwrap().attr("onclick"), Some("1"));
    assert_eq!(doc.attribute_start(d, "onclick"), Some((5, 50)));
}

#[test]
fn documents_parsed_without_a_hook_record_nothing() {
    let doc = lode_html::parse_document("<a id=a onclick=x>").document;
    assert_eq!(doc.attribute_start(by_id(&doc, "a"), "onclick"), None);
    let out = lode_html::parse_document_with_script_and_preload_hook(
        "<a id=a onclick=x>",
        ParserOptions::default(),
        &mut |_, _, _| None,
    );
    let doc = out.document;
    assert_eq!(
        doc.attribute_start(by_id(&doc, "a"), "onclick"),
        Some((1, 17))
    );
}

#[test]
fn the_tokenizer_records_nothing_unless_asked() {
    let mut t = Tokenizer::new("<a onclick=x>");
    let _ = t.next_token();
    assert!(t.take_attribute_starts().is_empty());
    let mut t = Tokenizer::new("<a onclick=x></a><b onfocus='y' id=z>");
    t.record_attribute_starts(true);
    let _ = t.next_token();
    let _ = t.next_token();
    let _ = t.next_token();
    assert_eq!(t.take_attribute_starts(), [("onclick".to_owned(), 1, 12)]);
    assert_eq!(t.take_attribute_starts(), [("onfocus".to_owned(), 1, 30)]);
    assert!(t.take_attribute_starts().is_empty());
}

#[test]
fn copies_merges_and_fragments_have_no_position() {
    // The adoption agency clones `b` into the `p`; reconstruction clones `i` after `</p>`.
    let doc = parse_document(
        "<b id=b onclick=\"x\">1<p>2</b>3</p><p><i onclick=y>4</p>5<p onclick=z><body onclick=w>",
    )
    .document;
    let bs: Vec<NodeId> = doc
        .descendants(doc.root())
        .filter(|&n| doc.is_element(n, "b"))
        .collect();
    assert_eq!(bs.len(), 2);
    assert_eq!(doc.attribute_start(bs[0], "onclick"), Some((1, 18)));
    assert_eq!(doc.attribute_start(bs[1], "onclick"), None);
    let is: Vec<NodeId> = doc
        .descendants(doc.root())
        .filter(|&n| doc.is_element(n, "i"))
        .collect();
    assert_eq!(is.len(), 2);
    assert!(doc.attribute_start(is[0], "onclick").is_some());
    assert_eq!(doc.attribute_start(is[1], "onclick"), None);
    // `onclick` merged into the implied `body` from a later `<body>` tag.
    let body = doc.body().unwrap();
    assert_eq!(doc.element(body).unwrap().attr("onclick"), Some("w"));
    assert_eq!(doc.attribute_start(body, "onclick"), None);

    let frag = parse_fragment("body", "<button id=f onclick=x>").document;
    assert_eq!(frag.attribute_start(by_id(&frag, "f"), "onclick"), None);
    let options = ParserOptions {
        scripting: true,
        ..Default::default()
    };
    let out = lode_html::parse_fragment_in(&doc, body, "<button id=g onclick=x>", options);
    let frag = out.unwrap().document;
    assert_eq!(frag.attribute_start(by_id(&frag, "g"), "onclick"), None);
}

#[test]
fn a_written_changed_or_freed_attribute_loses_its_position() {
    let mut doc = parse_document("<a id=a onclick=x onfocus=y onblur=z>").document;
    let a = by_id(&doc, "a");
    assert_eq!(doc.attribute_start(a, "onclick"), Some((1, 17)));
    // A write forgets it, even one of the same value.
    assert!(doc.set_attribute(a, "onclick", "x"));
    assert_eq!(doc.attribute_start(a, "onclick"), None);
    assert!(doc.remove_attribute(a, "onfocus"));
    assert!(doc.set_attribute(a, "onfocus", "y"));
    assert_eq!(doc.attribute_start(a, "onfocus"), None);
    // A position is only used with the value it was noted for.
    let b = doc.create_element("b", vec![lode_dom::Attribute::new("onclick", "now")]);
    doc.note_attribute_start(b, "onclick", "then", 3, 4);
    assert_eq!(doc.attribute_start(b, "onclick"), None);
    assert_eq!(doc.attribute_start(a, "onblur"), Some((1, 36)));
    // A freed element's entries go; its slot is reused under a new generation.
    doc.detach(a);
    doc.collect();
    let reused = (0..4)
        .map(|_| doc.create_element("a", vec![lode_dom::Attribute::new("onblur", "z")]))
        .find(|n| n.index() == a.index())
        .expect("the slot is reused");
    assert_eq!(doc.attribute_start(reused, "onblur"), None);
    assert_eq!(doc.attribute_start(a, "onblur"), None);
}

#[test]
fn adjusted_foreign_elements_keep_the_source_of_unprefixed_handlers() {
    let doc=parse_document("<svg><linearGradient id=a onclick='x()'/></svg>\n<math><mi id=b onfocus='y()'>x</mi></math>").document;
    assert_eq!(
        doc.attribute_start(by_id(&doc, "a"), "onclick"),
        Some((1, 36))
    );
    assert_eq!(
        doc.attribute_start(by_id(&doc, "b"), "onfocus"),
        Some((2, 25))
    );
}
