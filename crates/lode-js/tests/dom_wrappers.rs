//! The DOM wrapper layer: identity, pins, stale wrappers, bindings and the mutation log.

use std::cell::RefCell;
use std::rc::Rc;

use lode_dom::{Attribute, Document, Mutation, NodeId};
use lode_js::{EventLoop, JsContext, JsError, Limits, LoopLimits, Value};

struct Fixture {
    doc: Rc<RefCell<Document>>,
    html: NodeId,
    body: NodeId,
    a: NodeId,
    b: NodeId,
    text: NodeId,
}

/// `<!doctype html><html><body><p id=a class=x>hello <b id=b>bold</b></p><!--c--></body></html>`
/// built by hand, plus a detached element `d` that only a wrapper can keep alive.
fn fixture() -> Fixture {
    let mut d = Document::new();
    let root = d.root();
    let doctype = d.create_doctype("html", "", "");
    d.append_child(root, doctype).unwrap();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let a = d.create_element(
        "p",
        vec![Attribute::new("id", "a"), Attribute::new("class", "x")],
    );
    d.append_child(body, a).unwrap();
    let text = d.create_text("hello ");
    d.append_child(a, text).unwrap();
    let b = d.create_element("b", vec![Attribute::new("id", "b")]);
    d.append_child(a, b).unwrap();
    d.append_text(b, "bold");
    let c = d.create_comment("c");
    d.append_child(body, c).unwrap();
    Fixture {
        doc: Rc::new(RefCell::new(d)),
        html,
        body,
        a,
        b,
        text,
    }
}

fn ctx_with(f: &Fixture) -> JsContext {
    let mut c = JsContext::new(Limits::default());
    c.attach_document(f.doc.clone()).unwrap();
    c
}

fn s(v: &str) -> Result<Value, JsError> {
    Ok(Value::String(v.into()))
}

#[test]
fn bindings_read_the_tree() {
    let f = fixture();
    let mut c = ctx_with(&f);
    assert_eq!(c.eval("typeof document"), s("object"));
    assert_eq!(c.eval("document.nodeType"), Ok(Value::Number(9.0)));
    assert_eq!(c.eval("document.nodeName"), s("#document"));
    assert_eq!(c.eval("document.parentNode"), Ok(Value::Null));
    assert_eq!(c.eval("document.textContent"), Ok(Value::Null));
    assert_eq!(c.eval("document.documentElement.nodeName"), s("HTML"));
    assert_eq!(
        c.eval("document.documentElement.nodeType"),
        Ok(Value::Number(1.0))
    );
    assert_eq!(
        c.eval("document.firstChild.nodeType"),
        Ok(Value::Number(10.0))
    );
    assert_eq!(c.eval("document.firstChild.nodeName"), s("html"));
    assert_eq!(
        c.eval("document.firstChild.nextSibling === document.documentElement"),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        c.eval("document.documentElement.parentNode === document"),
        Ok(Value::Bool(true))
    );
    assert_eq!(c.eval("document.getElementById('a').nodeName"), s("P"));
    assert_eq!(
        c.eval("document.getElementById('a').textContent"),
        s("hello bold")
    );
    assert_eq!(c.eval("document.getElementById('b').parentNode.id"), s("a"));
    assert_eq!(
        c.eval("document.getElementById('b').parentNode === document.getElementById('a')"),
        Ok(Value::Bool(true))
    );
    // Text and comment nodes.
    assert_eq!(
        c.eval("document.getElementById('a').firstChild.nodeType"),
        Ok(Value::Number(3.0))
    );
    assert_eq!(
        c.eval("document.getElementById('a').firstChild.nodeName"),
        s("#text")
    );
    assert_eq!(
        c.eval("document.getElementById('a').firstChild.textContent"),
        s("hello ")
    );
    assert_eq!(
        c.eval(
            "document.getElementById('a').firstChild.nextSibling === document.getElementById('b')"
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        c.eval("document.getElementById('b').nextSibling"),
        Ok(Value::Null)
    );
    assert_eq!(
        c.eval("document.getElementById('b').firstChild.nextSibling"),
        Ok(Value::Null)
    );
    assert_eq!(
        c.eval("document.getElementById('a').parentNode.lastChild.nodeName"),
        s("#comment")
    );
    assert_eq!(
        c.eval("document.getElementById('a').nextSibling.nodeName"),
        s("#comment")
    );
    assert_eq!(
        c.eval("document.getElementById('a').nextSibling.textContent"),
        s("c")
    );
    // Lookups that miss.
    assert_eq!(c.eval("document.getElementById('nope')"), Ok(Value::Null));
    assert_eq!(c.eval("document.getElementById('')"), Ok(Value::Null));
    assert_eq!(c.eval("document.getElementById()"), Ok(Value::Null));
    // Elements have no document-only members and vice versa.
    assert_eq!(
        c.eval("typeof document.getElementById('a').getElementById"),
        s("undefined")
    );
    assert_eq!(c.eval("typeof document.getAttribute"), s("undefined"));
    assert_eq!(
        c.eval("typeof document.getElementById('a').firstChild.getAttribute"),
        s("undefined")
    );
    let _ = (f.html, f.body);
}

#[test]
fn attributes_read_and_write() {
    let f = fixture();
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("document.getElementById('a').getAttribute('class')"),
        s("x")
    );
    assert_eq!(
        c.eval("document.getElementById('a').getAttribute('CLASS')"),
        s("x")
    );
    assert_eq!(
        c.eval("document.getElementById('a').getAttribute('nope')"),
        Ok(Value::Null)
    );
    assert_eq!(
        c.eval("var a = document.getElementById('a'); a.setAttribute('Title', 't'); a.getAttribute('title')"),
        s("t")
    );
    assert_eq!(
        c.eval("a.setAttribute('class', 'y'); a.getAttribute('class')"),
        s("y")
    );
    assert_eq!(
        c.eval("a.setAttribute('n', 5); a.getAttribute('n')"),
        s("5")
    );
    assert_eq!(
        c.eval("a.removeAttribute('title'); a.getAttribute('title')"),
        Ok(Value::Null)
    );
    assert_eq!(
        c.eval("a.removeAttribute('never-set')"),
        Ok(Value::Undefined)
    );
    // The Rust side sees the same data, and the id lookup follows a changed id.
    assert_eq!(
        f.doc.borrow().element(f.a).unwrap().attr("class"),
        Some("y")
    );
    assert_eq!(
        c.eval("a.setAttribute('id', 'z'); document.getElementById('a')"),
        Ok(Value::Null)
    );
    assert_eq!(
        c.eval("document.getElementById('z') === a"),
        Ok(Value::Bool(true))
    );
}

#[test]
fn created_attributes_are_set_from_their_node() {
    // Google Tag Manager's OneTrust snippet: `j.setAttributeNode(d.createAttribute(..))`.
    let f = fixture();
    let mut c = ctx_with(&f);
    let checks = [
        "var n = document.createAttribute('Data-X'); \
         [n.name, n.value, n.ownerElement, n.ownerDocument === document, n instanceof Attr].join()",
        "n.value = 'v'; var a = document.getElementById('a'); \
         [a.setAttributeNode(n), a.getAttribute('data-x'), n.ownerElement === a, \
          a.getAttributeNode('data-x') === n, a.attributes['data-x'] === n].join()",
        "n.value = 'w'; a.getAttribute('data-x')",
        "var m = document.createAttribute('data-x'); m.value = 'm'; var old = a.setAttributeNode(m); \
         [old === n, n.ownerElement, n.value, a.getAttribute('data-x'), m.ownerElement === a].join()",
        "String(a.setAttributeNode(m) === m)",
        "try { document.getElementById('b').setAttributeNode(m) } catch (e) { e.name }",
        "try { document.createAttribute('a b') } catch (e) { e.name }",
        "var k = document.createAttribute('k'); k.value = 'q'; \
         [a.attributes.setNamedItem(k), a.getAttribute('k'), a.setAttributeNodeNS(n) === m, \
          a.getAttribute('data-x')].join()",
        "try { a.setAttributeNode({}) } catch (e) { e.name }",
    ];
    let want = [
        "data-x,,,true,true",
        ",v,true,true,true",
        "w",
        "true,,w,m,true",
        "true",
        "InUseAttributeError",
        "InvalidCharacterError",
        ",q,true,w",
        "TypeError",
    ];
    for (src, want) in checks.iter().zip(want) {
        assert_eq!(c.eval(src), s(want), "{src}");
    }
    assert_eq!(
        f.doc.borrow().element(f.a).unwrap().attr("data-x"),
        Some("w")
    );
}

#[test]
fn set_attribute_validates_and_is_capped() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var a = document.getElementById('a');").unwrap();
    // The DOM forbids only what would end a name in markup.
    c.eval("for (const n of ['1x', '-x', 'a\"', '@k', '(e)', '<a']) a.setAttribute(n, ''), a.removeAttribute(n)")
        .unwrap();
    for bad in ["''", "'a b'", "'a=b'", "'a>'", "'a/b'", "'a\\u0000'"] {
        let r = c.eval(&format!("a.setAttribute({bad}, 'v')"));
        assert!(
            matches!(&r, Err(JsError::Thrown(m)) if m.contains("InvalidCharacterError")),
            "{bad}: {r:?}"
        );
    }
    assert!(matches!(
        c.eval("a.setAttribute('x'.repeat(2000), 'v')"),
        Err(JsError::Thrown(m)) if m.contains("too long")
    ));
    let r = c.eval("var big = 'x'.repeat(1024).repeat(1024); a.setAttribute('v', big + 'y')");
    assert!(
        matches!(&r, Err(JsError::Thrown(m)) if m.contains("too long")),
        "{r:?}"
    );
    assert_eq!(
        c.eval("a.setAttribute('v', big); 1"),
        Ok(Value::Number(1.0))
    );
    // At most 1024 attributes (the fixture element has 2).
    let r = c.eval("for (var i = 0; i < 2000; i++) a.setAttribute('k' + i, '1');");
    assert!(
        matches!(&r, Err(JsError::Thrown(m)) if m.contains("too many attributes")),
        "{r:?}"
    );
    assert_eq!(f.doc.borrow().element(f.a).unwrap().attrs.len(), 1024);
    // Replacing an existing attribute is still fine at the cap.
    assert_eq!(
        c.eval("a.setAttribute('k0', '2'); a.getAttribute('k0')"),
        s("2")
    );
}

#[test]
fn wrong_receivers_throw_type_errors() {
    let f = fixture();
    let mut c = ctx_with(&f);
    let r = c.eval(
        "var p = Object.getPrototypeOf(document.getElementById('a')); p.getAttribute.call({}, 'x')",
    );
    assert!(
        matches!(&r, Err(JsError::Thrown(m)) if m.contains("Illegal invocation")),
        "{r:?}"
    );
    // An element method on a text node.
    let r = c.eval("p.getAttribute.call(document.getElementById('a').firstChild, 'x')");
    assert!(
        matches!(&r, Err(JsError::Thrown(m)) if m.contains("Illegal invocation")),
        "{r:?}"
    );
    let r =
        c.eval("Object.getOwnPropertyDescriptor(Object.getPrototypeOf(p), 'nodeType').get.call(5)");
    assert!(matches!(&r, Err(JsError::Thrown(_))), "{r:?}");
}

#[test]
fn wrappers_have_identity() {
    let f = fixture();
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("document.getElementById('a') === document.getElementById('a')"),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        c.eval("document === document.parentNode"),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        c.eval(
            "document.getElementById('a').firstChild.nextSibling === document.getElementById('b')"
        ),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        c.eval("document.getElementById('a') === document.getElementById('b')"),
        Ok(Value::Bool(false))
    );
    // Expando properties live on the one object.
    assert_eq!(
        c.eval("document.getElementById('a').mine = 7; document.getElementById('a').mine"),
        Ok(Value::Number(7.0))
    );
    // The global is read-only.
    assert_eq!(
        c.eval("document = 1; typeof document"),
        s("object"),
        "assignment to a read-only global is ignored in sloppy mode"
    );
    assert!(matches!(
        c.attach_document(f.doc.clone()),
        Err(JsError::Thrown(_))
    ));
}

#[test]
fn a_wrapper_pins_its_node_until_it_is_collected() {
    let f = fixture();
    let mut c = ctx_with(&f);
    // The document node's own wrapper is held by the global for the life of the context.
    let root = f.doc.borrow().root();
    assert!(f.doc.borrow().is_pinned(root));
    assert!(!f.doc.borrow().is_pinned(f.a));

    c.eval("var w = document.getElementById('a');").unwrap();
    assert!(
        f.doc.borrow().is_pinned(f.a),
        "pinned when the wrapper is created"
    );
    let tracked = c.tracked_wrappers();

    // A collection while the wrapper is reachable keeps the pin.
    c.collect_garbage();
    assert!(f.doc.borrow().is_pinned(f.a));
    assert_eq!(c.eval("w.nodeName"), s("P"));

    c.eval("w = null;").unwrap();
    c.collect_garbage();
    assert!(
        !f.doc.borrow().is_pinned(f.a),
        "unpinned after the wrapper was collected"
    );
    assert!(
        c.tracked_wrappers() < tracked,
        "the identity-map entry died with it"
    );
    assert!(f.doc.borrow().is_pinned(root));

    // A new wrapper for the same node pins again, once.
    c.eval("var w2 = document.getElementById('a');").unwrap();
    assert!(f.doc.borrow().is_pinned(f.a));
    c.eval("w2 = null;").unwrap();
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

#[test]
fn pins_are_counted_across_a_finalized_and_a_recreated_wrapper() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var w = document.getElementById('b'); w = null;")
        .unwrap();
    // No sweep yet: the dead wrapper's pin is still held; a new wrapper adds a second.
    c.eval("var w = document.getElementById('b');").unwrap();
    c.collect_garbage();
    assert!(
        f.doc.borrow().is_pinned(f.b),
        "the live wrapper's pin survives the sweep of the dead one"
    );
    c.eval("w = null;").unwrap();
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.b));
}

#[test]
fn collect_keeps_a_detached_node_while_its_wrapper_lives() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var w = document.getElementById('b');").unwrap();
    // Detach <b> (and the text under it) the way a script-side removeChild would.
    {
        let mut d = f.doc.borrow_mut();
        d.detach(f.b);
        d.take_mutations();
        assert_eq!(d.collect(), 0, "the pinned component survives collect()");
        assert!(d.get(f.b).is_some());
    }
    assert_eq!(c.eval("w.textContent"), s("bold"));
    assert_eq!(c.eval("w.parentNode"), Ok(Value::Null));

    c.eval("w = null;").unwrap();
    c.collect_garbage();
    let mut d = f.doc.borrow_mut();
    assert!(d.collect() >= 2, "after the unpin the component is freed");
    assert!(d.get(f.b).is_none());
}

#[test]
fn a_stale_wrapper_throws_and_never_panics() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var w = document.getElementById('b'); var t = w.firstChild;")
        .unwrap();
    // The host breaks the pin contract on purpose (for example a bug in an embedder): the nodes
    // are freed while wrappers exist. Wrappers must fail cleanly.
    {
        let mut d = f.doc.borrow_mut();
        d.detach(f.b);
        d.take_mutations();
        assert!(d.unpin(f.b));
        assert!(!d.unpin(f.b), "single pin");
        // `t`'s own pin (the text node) keeps the same detached component alive.
        let text = d.node(f.b).first_child().unwrap();
        assert!(d.unpin(text));
        assert!(d.collect() >= 2);
        assert!(d.get(f.b).is_none());
    }
    for src in [
        "w.nodeType",
        "w.nodeName",
        "w.isConnected",
        "w.isSameNode(w)",
        "w.isEqualNode(null)",
        "w.getRootNode()",
        "document.isEqualNode(w)",
        "document.compareDocumentPosition(w)",
        "w.parentNode",
        "w.firstChild",
        "w.nextSibling",
        "w.textContent",
        "w.getAttribute('id')",
        "w.setAttribute('a', 'b')",
        "w.removeAttribute('id')",
        "t.textContent",
        "t.nodeValue",
        "t.wholeText",
        "t.length",
        "t.substringData(0,1)",
        "t.deleteData(0,1)",
        "t.splitText(1)",
    ] {
        let r = c.eval(src);
        assert!(
            matches!(&r, Err(JsError::Thrown(m)) if m.contains("InvalidStateError")),
            "{src}: {r:?}"
        );
    }
    // The slot may be reused by a new node; the old wrapper still reads as stale.
    let reused = {
        let mut d = f.doc.borrow_mut();
        let n = d.create_element("i", vec![]);
        let body = f.body;
        d.append_child(body, n).unwrap();
        n
    };
    assert_ne!(reused, f.b);
    assert!(
        matches!(c.eval("w.nodeName"), Err(JsError::Thrown(m)) if m.contains("InvalidStateError"))
    );
    // The context and the document stay usable.
    assert_eq!(c.eval("document.getElementById('a').nodeName"), s("P"));
}

#[test]
fn script_errors_from_a_stale_wrapper_can_be_caught() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var w = document.getElementById('b');").unwrap();
    {
        let mut d = f.doc.borrow_mut();
        d.detach(f.b);
        d.take_mutations();
        d.unpin(f.b);
        d.collect();
    }
    assert_eq!(
        c.eval("var m; try { w.nodeName } catch (e) { m = e instanceof Error; } m"),
        Ok(Value::Bool(true))
    );
}

#[test]
fn set_attribute_shows_up_in_the_mutation_log() {
    let f = fixture();
    let mut c = ctx_with(&f);
    f.doc.borrow_mut().enable_mutation_log();
    c.eval("var a = document.getElementById('a'); a.setAttribute('Data-X', '1');")
        .unwrap();
    c.eval("a.setAttribute('data-x', '1');").unwrap();
    c.eval(
        "a.setAttribute('data-x', '2'); a.removeAttribute('class'); a.removeAttribute('missing');",
    )
    .unwrap();
    let batch = f.doc.borrow_mut().take_mutations();
    assert!(!batch.overflowed);
    assert_eq!(
        batch.records,
        vec![
            Mutation::Attribute {
                node: f.a,
                name: "data-x".into()
            },
            // The second call set the value it already had: nothing logged.
            Mutation::Attribute {
                node: f.a,
                name: "data-x".into()
            },
            Mutation::Attribute {
                node: f.a,
                name: "class".into()
            },
        ]
    );
    // Reads log nothing.
    c.eval("a.getAttribute('id'); a.textContent; a.firstChild;")
        .unwrap();
    assert!(!f.doc.borrow().has_pending_mutations());
}

#[test]
fn template_contents_are_not_exposed_as_a_child() {
    let f = fixture();
    {
        let mut d = f.doc.borrow_mut();
        let t = d.create_element("template", vec![Attribute::new("id", "t")]);
        let contents = d.create_template_contents();
        d.append_child(t, contents).unwrap();
        let inner = d.create_element("span", vec![Attribute::new("id", "inner")]);
        d.append_child(contents, inner).unwrap();
        d.append_child(f.body, t).unwrap();
    }
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("document.getElementById('t').firstChild"),
        Ok(Value::Null)
    );
    assert_eq!(c.eval("document.getElementById('inner')"), Ok(Value::Null));
}

#[test]
fn a_document_held_by_the_host_is_a_js_error_not_a_panic() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var t=document.createTextNode('test')").unwrap();
    let _guard = f.doc.borrow_mut();
    for src in [
        "t.splitText(2)",
        "t.appendData('x')",
        "t.nodeValue='y'",
        "t.wholeText",
        "document.getRootNode()",
        "document.isConnected",
        "document.isEqualNode(document)",
        "document.compareDocumentPosition(document)",
    ] {
        assert!(
            matches!(c.eval(src),Err(JsError::Thrown(m)) if m.contains("InvalidStateError")),
            "{src}"
        );
    }
    let r = c.eval("document.documentElement");
    assert!(
        matches!(&r, Err(JsError::Thrown(m)) if m.contains("InvalidStateError")),
        "{r:?}"
    );
    // The wrapper of the document node already exists, so only reads through the tree fail.
    assert!(matches!(
        c.eval("document.nodeType"),
        Err(JsError::Thrown(_))
    ));
}

#[test]
fn the_event_loop_sweeps_pins_after_each_task() {
    let f = fixture();
    let mut l = EventLoop::new(Limits::default(), LoopLimits::default());
    l.js_mut().attach_document(f.doc.clone()).unwrap();
    l.queue_script("var w = document.getElementById('a');")
        .unwrap();
    l.run_next_task().unwrap();
    assert!(f.doc.borrow().is_pinned(f.a));
    l.queue_script("w = null;").unwrap();
    l.run_next_task().unwrap();
    // Boa decides when to collect; force it, then the next task end sweeps the release list.
    boa_force_collect(&mut l);
    assert!(!f.doc.borrow().is_pinned(f.a));
}

fn boa_force_collect(l: &mut EventLoop) {
    l.js_mut().collect_garbage();
    l.queue_script("1").unwrap();
    l.run_next_task().unwrap();
}

#[test]
fn timers_can_use_the_document() {
    let f = fixture();
    let mut l = EventLoop::new(Limits::default(), LoopLimits::default());
    l.js_mut().attach_document(f.doc.clone()).unwrap();
    l.queue_script(
        "setTimeout(() => document.getElementById('a').setAttribute('data-t', 'fired'), 10);",
    )
    .unwrap();
    l.run_until(9);
    assert_eq!(f.doc.borrow().element(f.a).unwrap().attr("data-t"), None);
    l.run_until(10);
    assert_eq!(
        f.doc.borrow().element(f.a).unwrap().attr("data-t"),
        Some("fired")
    );
    let _ = f.text;
}

#[test]
fn many_wrappers_on_a_wide_tree() {
    let f = fixture();
    {
        let mut d = f.doc.borrow_mut();
        for i in 0..2000 {
            let li = d.create_element("li", vec![Attribute::new("id", format!("li{i}"))]);
            d.append_child(f.body, li).unwrap();
        }
    }
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval(
            "var n = 0; var x = document.getElementById('li0'); \
             while (x) { n++; x = x.nextSibling; } n"
        ),
        Ok(Value::Number(2000.0))
    );
    c.collect_garbage();
    let pinned = (0..f.doc.borrow().live_count())
        .filter_map(|i| f.doc.borrow().id_at(i))
        .filter(|&id| f.doc.borrow().is_pinned(id))
        .count();
    assert_eq!(
        pinned, 1,
        "only the document node: the walk's wrappers were all collected"
    );
}

#[test]
fn queued_details_can_create_their_first_wrapper_during_delivery() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(
        "globalThis.seen = []; document.addEventListener('toggle', e => {
            seen.push([e.target.id, e.oldState, e.newState, e.target === document.getElementById(e.target.id)].join());
        }, true);",
    ).unwrap();
    // No script has seen either element. The first dispatch has to pin both
    // nodes, which needs a mutable document borrow even to read a wrapper.
    {
        let mut d = f.doc.borrow_mut();
        for name in ["one", "two"] {
            let item = d.create_element("details", vec![Attribute::new("id", name)]);
            d.append_child(f.body, item).unwrap();
            d.set_attribute(item, "open", "");
            if name == "two" {
                d.remove_attribute(item, "open");
            }
        }
        assert!(d.has_detail_toggles());
    }
    c.eval("0").unwrap();
    assert_eq!(
        c.eval("seen.join('|')"),
        s("one,closed,open,true|two,closed,closed,true")
    );
    assert!(!f.doc.borrow().has_detail_toggles());
}

#[test]
fn rejected_text_edits_keep_the_old_value_ranges_and_observation_queue() {
    let f = fixture();
    {
        let mut d = f.doc.borrow_mut();
        d.set_text(f.text, "x".repeat(lode_js::dom::MAX_TEXT_BYTES));
        d.take_mutations();
    }
    let mut c = ctx_with(&f);
    c.eval("var t=document.getElementById('a').firstChild,r=document.createRange(),mo=new MutationObserver(()=>{});r.setStart(t,1);r.setEnd(t,2);mo.observe(t,{characterData:true});").unwrap();
    // The first exceeds the code unit budget. The second fits that
    // budget but replaces an ASCII byte with a multi-byte character.
    for src in ["t.appendData('x')", "t.replaceData(0,1,'ñ')"] {
        assert!(
            matches!(c.eval(src), Err(JsError::Thrown(m)) if m.contains("QuotaExceededError")),
            "{src}"
        );
        assert!(!f.doc.borrow().has_pending_mutations());
        assert_eq!(
            c.eval("r.startOffset===1 && r.endOffset===2 && t.length===16777216 && t.substringData(0,1)==='x' && mo.takeRecords().length===0"),
            Ok(Value::Bool(true))
        );
    }
}

#[test]
fn live_collections_retain_the_current_root_only() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(
        r#"
        var live, descendants;
        (function() {
            const parent=document.getElementById("a");
            live=parent.children;
            descendants=parent.getElementsByTagName("*");
            const dest=new DOMParser().parseFromString("<main/>","text/html");
            dest.adoptNode(parent);
        })();
    "#,
    )
    .unwrap();
    c.collect_garbage();
    {
        let mut d = f.doc.borrow_mut();
        d.take_mutations();
        assert!(!d.is_pinned(f.a));
        assert!(d.collect() >= 4);
        assert!(d.get(f.a).is_none());
    }
    assert_eq!(
        c.eval(
            r#"
        (function(){
            const child=live[0], parent=child.parentElement;
            if(child!==descendants.item(0)||parent.children!==live)return false;
            if(parent.ownerDocument===document)return false;
            document.body.appendChild(document.adoptNode(parent));
            return parent.children===live && live[0]===child && child.ownerDocument===document;
        })()
    "#
        ),
        Ok(Value::Bool(true))
    );
    c.collect_garbage();
    let id = f.doc.borrow().node(f.body).last_child().unwrap();
    assert!(f.doc.borrow().is_pinned(id));
    c.eval("document.getElementById('a').remove(); live=descendants=null; true")
        .unwrap();
    c.collect_garbage();
    let mut d = f.doc.borrow_mut();
    d.take_mutations();
    assert!(!d.is_pinned(id));
    assert!(d.collect() >= 4);
    assert!(d.get(id).is_none());
}

#[test]
fn shared_static_members_survive_nested_moves_and_release_their_pins() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(
        r#"
        var one=document.querySelectorAll("b"), two=document.querySelectorAll("p,b");
        (function() {
            const parent=document.getElementById("a");
            const dest=new DOMParser().parseFromString("<main/>","text/html");
            dest.adoptNode(parent);
        })()
    "#,
    )
    .unwrap();
    // The nested b had no wrapper during adoption. The original component
    // must be collectible even while the two result sets are reachable.
    c.collect_garbage();
    {
        let mut d = f.doc.borrow_mut();
        d.take_mutations();
        assert!(!d.is_pinned(f.a));
        assert!(!d.is_pinned(f.b));
        assert!(d.collect() >= 4);
    }
    assert_eq!(c.eval(r#"
        (function(){
            const b=one.item(0), parent=two[0];
            if(b!==two[1] || b.parentElement!==parent || parent.ownerDocument===document)return false;
            document.body.appendChild(document.adoptNode(parent));
            return b===one[0] && b.ownerDocument===document && two[1]===b;
        })()
    "#),Ok(Value::Bool(true)));
    c.eval("two=null; document.getElementById('a').remove(); true")
        .unwrap();
    c.collect_garbage();
    let id = {
        let mut d = f.doc.borrow_mut();
        d.take_mutations();
        d.collect();
        (0..d.len())
            .filter_map(|i| d.id_at(i))
            .find(|&n| d.is_element(n, "b"))
            .unwrap()
    };
    assert!(f.doc.borrow().is_pinned(id));
    assert_eq!(c.eval("one[0].textContent"), s("bold"));
    c.eval("one=null; true").unwrap();
    c.collect_garbage();
    let mut d = f.doc.borrow_mut();
    assert!(!d.is_pinned(id));
    d.collect();
    assert!(d.get(id).is_none());
}

#[test]
fn overlapping_snapshots_pin_matches_without_building_node_wrappers() {
    let f = fixture();
    let ids = {
        let mut d = f.doc.borrow_mut();
        (0..2048)
            .map(|_| {
                let n = d.create_element("span", vec![]);
                d.append_child(f.a, n).unwrap();
                n
            })
            .collect::<Vec<_>>()
    };
    let mut c = ctx_with(&f);
    let initial = c.tracked_wrappers();
    assert_eq!(c.eval("var a1=document.querySelectorAll('span'),a2=document.querySelectorAll('p span');a1.length+a2.length"),Ok(Value::Number(4096.)));
    assert_eq!(c.tracked_wrappers(), initial);
    c.eval("document.getElementById('a').remove();a1=null;true")
        .unwrap();
    c.collect_garbage();
    {
        let mut d = f.doc.borrow_mut();
        d.take_mutations();
        d.collect();
        assert!(ids.iter().all(|&id| d.is_pinned(id)));
    }
    assert_eq!(c.eval("a2[2047].tagName"), s("SPAN"));
    c.eval("a2=null;true").unwrap();
    c.collect_garbage();
    let mut d = f.doc.borrow_mut();
    d.collect();
    assert!(ids.iter().all(|&id| d.get(id).is_none()));
}

#[test]
fn failed_observation_cannot_register_a_hidden_target() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var root=document.body, a=root.firstChild, missed=0, mo=new MutationObserver(r=>missed+=r.length)").unwrap();
    {
        let _read = f.doc.borrow();
        assert!(c.eval("mo.observe(a,{attributes:true})").is_err());
    }
    c.eval(
        "var other=new MutationObserver(()=>{});other.observe(root,{childList:true});a.title='one'",
    )
    .unwrap();
    assert_eq!(c.eval("missed"), Ok(Value::Number(0.0)));
    c.eval("mo.observe(a,{attributes:true});a.title='two'")
        .unwrap();
    assert_eq!(c.eval("missed"), Ok(Value::Number(1.0)));
}

#[test]
fn observer_logging_stops_on_a_source_with_no_remaining_targets() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var root=document.body,a=root.firstChild,seen=0,mo=new MutationObserver(r=>seen+=r.length);mo.observe(a,{attributes:true})").unwrap();
    c.eval(
        "var inert=new DOMParser().parseFromString('<main></main>','text/html');inert.adoptNode(a)",
    )
    .unwrap();
    {
        let mut d = f.doc.borrow_mut();
        let n = d.create_text("unobserved");
        d.append_child(f.body, n).unwrap();
        assert!(!d.has_observations());
    }
    c.eval("document.adoptNode(a);root.appendChild(a)").unwrap();
    {
        let mut d = f.doc.borrow_mut();
        let moved = d.node(f.body).last_child().unwrap();
        assert_ne!(moved, f.a);
        d.set_attribute(moved, "title", "new");
        assert!(d.has_observations());
    }
    c.eval("0").unwrap();
    assert_eq!(c.eval("seen"), Ok(Value::Number(1.0)));
}

#[test]
fn live_indices_follow_host_edits_even_without_a_mutation_log() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var p=document.getElementById('a'), kids=p.children, all=p.childNodes, tags=p.getElementsByTagName('*'), classes=document.getElementsByClassName('x')").unwrap();
    assert_eq!(
        c.eval("kids.length===1 && kids[0]===tags[0] && all[1]===kids[0] && classes.length===1 && classes[0]===p"),
        Ok(Value::Bool(true))
    );
    {
        let mut d = f.doc.borrow_mut();
        let other = d.create_element("i", vec![Attribute::new("class", "x")]);
        d.insert_before(f.a, other, Some(f.text)).unwrap();
        d.remove_attribute(f.a, "class");
        assert!(!d.has_pending_mutations());
    }
    assert_eq!(
        c.eval("kids.length===2 && tags[0]===kids[0] && kids[0]===all[0] && kids[1]===all[2] && classes.length===1 && classes[0]===kids[0]"),
        Ok(Value::Bool(true))
    );
    {
        let mut d = f.doc.borrow_mut();
        d.enable_mutation_log();
        d.detach(f.b);
        d.take_mutations();
    }
    assert_eq!(
        c.eval("kids.length===1 && tags.item(1)===null && all.length===2 && !(2 in all)"),
        Ok(Value::Bool(true))
    );
}

#[test]
fn cached_lengths_and_indices_honor_exclusive_host_access() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var list=document.body.children; list.length; list[0]")
        .unwrap();
    let _hold = f.doc.borrow_mut();
    for expr in ["list.length", "list.item(0)", "list[0]", "0 in list"] {
        assert!(c.eval(expr).is_err(), "{expr}");
    }
}

#[test]
fn node_list_iterators_only_wrap_the_nodes_they_return() {
    let f = fixture();
    let first = {
        let mut d = f.doc.borrow_mut();
        let mut first = None;
        for _ in 0..2048 {
            let n = d.create_element("span", vec![]);
            first.get_or_insert(n);
            d.append_child(f.a, n).unwrap();
        }
        first.unwrap()
    };
    let mut c = ctx_with(&f);
    let initial = c.tracked_wrappers();
    assert_eq!(
        c.eval("var result=document.querySelectorAll('span'), entries=result.entries(), values=result.values();Array.from(result.keys()).length"),
        Ok(Value::Number(2048.0))
    );
    assert_eq!(c.tracked_wrappers(), initial);
    c.eval("result=null;true").unwrap();
    c.collect_garbage();
    assert!(f.doc.borrow().is_pinned(first));
    assert_eq!(
        c.eval("var pair=entries.next().value;pair[0]===0 && pair[1]===values.next().value"),
        Ok(Value::Bool(true))
    );
    assert_eq!(c.tracked_wrappers(), initial + 1);
    c.eval("entries=values=pair=null;true").unwrap();
    c.collect_garbage();
    assert_eq!(c.tracked_wrappers(), initial);
    assert!(!f.doc.borrow().is_pinned(first));
}

#[test]
fn enumerating_distinct_collection_names_obeys_the_text_limit() {
    let f = fixture();
    {
        let mut d = f.doc.borrow_mut();
        // 16 MiB of unique IDs, plus the single byte "a" of the
        // existing paragraph. Each individual ID is within its limit.
        for ch in b'A'..=b'P' {
            let value = char::from(ch).to_string().repeat(1 << 20);
            let e = d.create_element("i", vec![Attribute::new("id", value)]);
            d.append_child(f.body, e).unwrap();
        }
    }
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("var list=document.body.children;try{Reflect.ownKeys(list);false}catch(e){e.name}"),
        s("QuotaExceededError")
    );
    assert_eq!(
        c.eval("list.length===17 && list[0]===list.a && list[16].localName==='i'"),
        Ok(Value::Bool(true))
    );
}

#[test]
fn enumerated_names_survive_host_edits_and_released_slots() {
    let f = fixture();
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("var names=document.body.children;Object.getOwnPropertyNames(names).join()"),
        s("0,a")
    );
    c.collect_garbage();
    {
        let mut d = f.doc.borrow_mut();
        d.detach(f.a);
        d.take_mutations();
        d.collect();
        assert!(!d.contains(f.a));
        let e = d.create_element("i", vec![Attribute::new("id", "fresh")]);
        d.append_child(f.body, e).unwrap();
    }
    assert_eq!(c.eval("!('a' in names) && !Object.hasOwn(names,'a') && names.fresh===names[0] && Object.getOwnPropertyNames(names).join()==='0,fresh'"),Ok(Value::Bool(true)));
}

#[test]
fn live_form_lists_invalidate_on_host_association_without_a_tree_edit() {
    let f = fixture();
    let extra = {
        let mut d = f.doc.borrow_mut();
        let form = d.create_element("form", vec![]);
        let input = d.create_element("input", vec![Attribute::new("name", "g")]);
        let extra = d.create_element("x-input", vec![Attribute::new("name", "g")]);
        d.append_child(f.body, form).unwrap();
        d.append_child(form, input).unwrap();
        d.append_child(form, extra).unwrap();
        extra
    };
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("var list=document.forms[0].elements; list.length===1 && list.g===list[0]"),
        Ok(Value::Bool(true))
    );
    {
        let mut d = f.doc.borrow_mut();
        let revision = d.tree_revision();
        let before = d.form_association_revision();
        assert!(d.associate_control(extra));
        assert_eq!(d.tree_revision(), revision);
        let associated = d.form_association_revision();
        assert_ne!(before, associated);
        assert!(d.set_custom_entries(extra, vec![("g".into(), "value".into())]));
        assert!(d.associate_control(extra));
        assert_eq!(d.form_association_revision(), associated);
    }
    assert_eq!(
        c.eval("list.length===2 && list.g instanceof RadioNodeList && list.g[1]===list[1] && list.g[1].localName==='x-input'"),
        Ok(Value::Bool(true))
    );
    {
        let _hold = f.doc.borrow_mut();
        for src in [
            "list.length",
            "list.g",
            "list[1]",
            "Object.getOwnPropertyNames(list)",
        ] {
            assert!(c.eval(src).is_err(), "{src}");
        }
    }
    c.eval("list=null;document.forms[0].remove();true").unwrap();
    c.collect_garbage();
    let mut d = f.doc.borrow_mut();
    let before = d.form_association_revision();
    d.take_mutations();
    d.collect();
    assert!(!d.contains(extra));
    assert_ne!(before, d.form_association_revision());
}

#[test]
fn a_large_form_name_index_falls_back_to_the_same_controls() {
    let f = fixture();
    {
        let mut d = f.doc.borrow_mut();
        let form = d.create_element("form", vec![]);
        d.append_child(f.body, form).unwrap();
        for name in ["x".repeat(1 << 20), "group".to_owned(), "group".to_owned()] {
            let input = d.create_element("input", vec![Attribute::new("name", name)]);
            d.append_child(form, input).unwrap();
        }
    }
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("var list=document.forms[0].elements; list.length===3 && list.group.length===2 && list.group[0]===list[1] && list.group.item(1)===list[2] && list[0].name.length===1048576 && list.namedItem(list[0].name)===list[0]"),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        c.eval("list[0].name='group';list.group.length===3 && list.group[0]===list[0]"),
        Ok(Value::Bool(true))
    );
}

/// Pages read `prototype.__proto__[name]` before they wrap a method.
#[test]
fn only_a_form_or_a_select_has_named_properties() {
    let mut c = ctx_with(&fixture());
    let source = "[HTMLFormElement,HTMLSelectElement].every(C=>{const above=C.prototype.__proto__;\
        return above.submit===undefined&&above.nothing===undefined\
            &&Object.create(C.prototype).nothing===undefined\
            &&above.click===HTMLElement.prototype.click})";
    assert_eq!(c.eval(source), Ok(Value::Bool(true)));
}

#[test]
fn starting_a_table_iterator_does_not_wrap_or_keep_all_the_rows_alive() {
    let f = fixture();
    let table = {
        let mut d = f.doc.borrow_mut();
        let table = d.create_element("table", vec![]);
        d.append_child(f.a, table).unwrap();
        for _ in 0..2048 {
            let row = d.create_element("tr", vec![]);
            d.append_child(table, row).unwrap();
        }
        table
    };
    let mut c = ctx_with(&f);
    let initial = c.tracked_wrappers();
    assert_eq!(
        c.eval("var table=document.querySelector('table'), rows=table.rows, it=rows[Symbol.iterator]();rows.length"),
        Ok(Value::Number(2048.0))
    );
    assert_eq!(c.tracked_wrappers(), initial + 1);
    assert_eq!(
        c.eval("var first=it.next().value;first===rows[0]"),
        Ok(Value::Bool(true))
    );
    assert_eq!(c.tracked_wrappers(), initial + 2);
    {
        let mut d = f.doc.borrow_mut();
        let next = d
            .node(table)
            .first_child()
            .and_then(|n| d.node(n).next_sibling())
            .unwrap();
        d.detach(next);
        d.take_mutations();
    }
    assert_eq!(
        c.eval("rows.length===2047 && it.next().value===first.nextSibling"),
        Ok(Value::Bool(true))
    );
    c.eval("table.remove();table=rows=it=first=null;true")
        .unwrap();
    c.collect_garbage();
    let mut d = f.doc.borrow_mut();
    d.take_mutations();
    d.collect();
    assert!(!d.contains(table));
    assert_eq!(c.tracked_wrappers(), initial);
}

#[test]
fn retained_attribute_sees_host_removal_without_mutation_records() {
    let f = fixture();
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("const el=document.getElementById('a'), old=el.attributes.id; old.value"),
        s("a")
    );
    {
        let mut d = f.doc.borrow_mut();
        assert!(d.set_attribute(f.a, "id", "final"));
        assert!(d.remove_attribute(f.a, "ID"));
        assert!(d.set_attribute(f.a, "id", "fresh"));
    }
    assert_eq!(
        c.eval("[old.ownerElement===null,old.value,old!==el.attributes.id,el.attributes.id.value].join()"),
        s("true,final,true,fresh")
    );
}

#[test]
fn live_attr_keeps_its_identity_across_gc_and_releases_a_former_owner() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var saved=document.getElementById('a').attributes[0]")
        .unwrap();
    c.collect_garbage();
    assert!(f.doc.borrow().is_pinned(f.a));
    assert_eq!(
        c.eval("saved===saved.ownerElement.attributes.id && saved===saved.ownerElement.getAttributeNode('id')"),
        Ok(Value::Bool(true))
    );
    {
        let mut d = f.doc.borrow_mut();
        d.detach(f.a);
        d.remove_attribute(f.a, "id");
    }
    assert_eq!(c.eval("saved.ownerElement"), Ok(Value::Null));
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
    f.doc.borrow_mut().collect();
    assert!(f.doc.borrow().get(f.a).is_none());
    assert_eq!(c.eval("saved.value"), s("a"));
    assert_eq!(
        c.eval("saved.ownerDocument===document"),
        Ok(Value::Bool(true))
    );
}

#[test]
fn attribute_limit_reclaims_removed_and_collected_entries_before_refusing() {
    let f = fixture();
    let mut c = ctx_with(&f);
    {
        let mut d = f.doc.borrow_mut();
        for i in 0..1024 {
            d.set_attribute(f.a, &format!("data-k{i}"), "v");
        }
        d.set_attribute(f.a, "last-untracked", "v");
    }
    assert_eq!(
        c.eval(
            r#"
            const el=document.getElementById("a"), map=el.attributes, refs=[];
            for(let i=0;i<1024;i++)refs.push(map[i]);
            let error;
            try{map.item(1024)}catch(e){error=e.name}
            [error,el.getAttribute("data-k1023"),map[0]===refs[0]].join()
        "#
        ),
        s("QuotaExceededError,v,true")
    );
    // A map removal must return a wrapper. On exhaustion leave the
    // attribute intact. The string-only API needs no extra slot.
    assert_eq!(
        c.eval(
            r#"
            let removeError;
            try{map.removeNamedItem("last-untracked")}catch(e){removeError=e.name}
            const kept=el.hasAttribute("last-untracked");
            el.removeAttributeNS(null,"last-untracked");
            [removeError,kept,el.hasAttribute("last-untracked")].join()
        "#
        ),
        s("QuotaExceededError,true,false")
    );
    assert_eq!(
        c.eval("el.removeAttribute('id'); const next=map[1023]; [refs[0].value,next.name].join()"),
        s("a,data-k1022")
    );
    c.eval("refs.length=0").unwrap();
    c.collect_garbage();
    assert_eq!(
        c.eval("[map[1024].name,next===map[1023]].join()"),
        s("data-k1023,true")
    );
}

#[test]
fn token_cache_checks_for_host_edits_and_releases_the_element() {
    let f = fixture();
    let mut c = ctx_with(&f);
    f.doc.borrow_mut().set_attribute(f.a, "class", "x x y");
    assert_eq!(
        c.eval("var t=document.getElementById('a').classList, it=t.values(); [t.length,it.next().value].join()"),
        s("2,x")
    );
    {
        let mut d = f.doc.borrow_mut();
        d.set_attribute(f.a, "class", "one two three");
        assert!(!d.has_pending_mutations());
        for expr in [
            "t.length",
            "t[0]",
            "t.item(0)",
            "t.contains('x')",
            "Object.keys(t)",
        ] {
            // Catch inside the script so an uncaught call cannot leave
            // this test's receiver on Boa 0.22's stack (see JS_GATE).
            assert_eq!(
                c.eval(&format!("try{{{expr};'missed'}}catch(e){{e.name}}")),
                s("InvalidStateError"),
                "{expr}"
            );
        }
    }
    assert_eq!(
        c.eval("[t.length,t[0],it.next().value,t.contains('x'),Object.keys(t).join()].join()"),
        s("3,one,two,false,0,1,2")
    );
    {
        let mut d = f.doc.borrow_mut();
        d.enable_mutation_log();
        d.remove_attribute(f.a, "class");
        d.take_mutations();
    }
    assert_eq!(
        c.eval("t.length===0 && it.next().done && t.item(0)===null"),
        Ok(Value::Bool(true))
    );
    c.eval("it=null;t=null;true").unwrap();
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

#[test]
fn transferred_iterator_leaves_no_source_pins_and_releases_its_token_on_gc() {
    let f = fixture();
    let mut c = ctx_with(&f);
    assert_eq!(
        c.eval("var dst=document.implementation.createHTMLDocument(), root=document.getElementById('a'), \
                cursor=document.createNodeIterator(root); cursor.nextNode(); cursor.nextNode(); \
                dst.adoptNode(root); cursor.referenceNode===root.firstChild"),
        Ok(Value::Bool(true))
    );
    c.collect_garbage();
    {
        let mut d = f.doc.borrow_mut();
        d.take_mutations();
        d.collect();
        assert!(!d.contains(f.a));
        assert!(!d.contains(f.text));
    }
    assert_eq!(
        c.eval(
            "var held=[];for(let i=0;i<255;++i)held.push(dst.createNodeIterator(dst)); \
                cursor.referenceNode===root.firstChild && cursor.nextNode()===root.lastChild"
        ),
        Ok(Value::Bool(true))
    );
    c.eval("cursor=root=null;true").unwrap();
    c.collect_garbage();
    assert_eq!(
        c.eval("dst.createNodeIterator(dst).nextNode()===dst"),
        Ok(Value::Bool(true))
    );
}

// Boa 0.22 left a callee's frame on its VM stack when an uncaught exception unwound from it
// into the frame the host entered through; `lode-js` now runs every entry on a base frame that
// truncates the stack when it returns (see `base_frame.rs` and JS_GATE).
#[test]
fn a_wrapper_passed_to_a_function_that_throws_uncaught_is_released() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval("var el = document.getElementById('a');").unwrap();
    assert!(matches!(
        c.eval("(function (node) { throw Error('x'); })(el)"),
        Err(JsError::Thrown(m)) if m.starts_with("Error: x")
    ));
    c.eval("el = null;").unwrap();
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

#[test]
fn a_wrapper_is_released_after_an_uncaught_throw_in_a_promise_reaction() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(
        "var el = document.getElementById('a');\
         Promise.resolve(el).then(function (n) { (function (node) { throw Error('r'); })(n); });",
    )
    .unwrap();
    c.eval("el = null;").unwrap();
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

#[test]
fn a_wrapper_is_released_after_a_limit_stops_a_function() {
    let f = fixture();
    let mut c = JsContext::new(Limits {
        loop_iteration_limit: 1000,
        ..Limits::default()
    });
    c.attach_document(f.doc.clone()).unwrap();
    c.eval("var el = document.getElementById('a');").unwrap();
    assert!(matches!(
        c.eval("(function (node) { while (true) {} })(el)"),
        Err(JsError::LimitExceeded(lode_js::LimitKind::LoopIteration))
    ));
    assert!(!c.is_poisoned());
    c.eval("el = null;").unwrap();
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

#[test]
fn a_wrapper_is_released_after_an_uncaught_listener_helper_throw() {
    let f = fixture();
    let mut l = EventLoop::new(Limits::default(), LoopLimits::default());
    l.js_mut().attach_document(f.doc.clone()).unwrap();
    l.js_mut()
        .eval(
            "addEventListener('x', function () {\
               (function (node) { throw Error('l'); })(document.getElementById('a')); });\
             setTimeout(function () { var p = document.getElementById('a');\
               (function (node) { throw Error('t'); })(p); }, 0);",
        )
        .unwrap();
    l.js_mut()
        .dispatch_event(
            lode_js::dom::HostTarget::Window,
            &lode_js::dom::HostEvent::new("x", false, false),
        )
        .unwrap();
    let reports = l.run_until_idle();
    assert!(
        reports
            .iter()
            .any(|r| format!("{r:?}").contains("Error: t")),
        "{reports:?}"
    );
    assert!(
        l.js_mut()
            .take_event_reports()
            .errors
            .iter()
            .any(|m| m.starts_with("Error: l"))
    );
    l.js_mut().collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

// Interaction input runs its listeners through the `__lodeInput()` trampoline, a script on the
// base frame, so a limit error that escapes a listener and the input driver releases the frames
// it left behind like any script's. A regression test for that path.
#[test]
fn a_wrapper_is_released_after_a_limit_stops_an_input_listener() {
    let f = fixture();
    let mut c = JsContext::new(Limits {
        loop_iteration_limit: 100_000,
        ..Limits::default()
    });
    c.attach_document(f.doc.clone()).unwrap();
    c.eval(
        "var el = document.getElementById('a'); el.contentEditable = 'true';\
         el.addEventListener('beforeinput', function (e) {\
           (function (node) { while (true) {} })(e.target); });\
         el = null;",
    )
    .unwrap();
    let r = c.input_action(lode_js::dom::interaction::Action {
        kind: "insertText",
        target: Some(f.a),
        text: "x".into(),
        ..Default::default()
    });
    assert_eq!(
        r,
        Err(JsError::LimitExceeded(lode_js::LimitKind::LoopIteration))
    );
    assert!(!c.is_poisoned());
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

// A species getter on `Promise.prototype.constructor` that throws from a nested frame while a
// module is evaluated must not leave that frame on Boa's stack. The module's reactions look the
// species up on the base frame (their error is the one reported); after the module rejects, the
// host marks its evaluation promise handled without any lookup (it used `catch` before, which
// ran the getter outside any script, even on a poisoned context).
#[test]
fn a_wrapper_is_released_after_a_species_getter_throws_for_a_rejected_module() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(
        "var el = document.getElementById('a'), armed = false, looked = 0;\
         Object.defineProperty(Promise.prototype, 'constructor', { configurable: true,\
           get() { if (armed) { looked++;\
             (function (node) { throw Error('species'); })(el); } return Promise; } });",
    )
    .unwrap();
    c.add_module_source(
        "https://a.test/m.js",
        "globalThis.armed = true; throw new Error('m');",
    );
    let r = c.eval_module("https://a.test/m.js", "https://a.test/m.js");
    assert!(
        matches!(&r, Err(JsError::Thrown(m)) if m.starts_with("Error: species")),
        "{r:?}"
    );
    // Once, by the module's own reactions; the host marking the promise handled runs no
    // script (it looked the species up again before).
    assert_eq!(c.eval("armed = false; looked"), Ok(Value::Number(1.0)));
    c.eval("el = null;").unwrap();
    c.collect_garbage();
    assert!(!f.doc.borrow().is_pinned(f.a));
}

/// A long text is not copied again while the tree stands still, so every kind of change to it
/// must be seen by the next read.
#[test]
fn a_long_text_content_follows_every_change() {
    let f = fixture();
    let mut c = ctx_with(&f);
    let script = r#"
        const a=document.getElementById('a'),b=document.getElementById('b');
        const long='å–'+'x'.repeat(3000);
        b.textContent=long;
        const seen=[];
        const look=()=>{
            const all=[a,b,document.body,document.documentElement,a,b].map(n=>n.textContent);
            for(const [n,text] of [a,b,document.body,document.documentElement,a,b].entries()){
                const parts=[],walk=x=>{for(const k of x.childNodes)k.nodeType===3?parts.push(k.data):k.nodeType===1&&walk(k)};
                walk(text);
                if(parts.join('')!==all[n])throw Error(seen.length+' '+n);
            }
            seen.push(a.textContent.length);
        };
        look();look();
        b.firstChild.data+='!';look();
        b.firstChild.appendData('more');look();
        a.insertBefore(document.createTextNode('new'),b);look();
        const gone=b.firstChild;b.removeChild(gone);look();
        a.append(gone);look();
        b.innerHTML='<i>'+'y'.repeat(2000)+'</i>';look();
        b.normalize();gone.splitText(1500);look();
        const s=document.createElement('script');s.type='x';s.textContent=long;
        const first=s.text;s.append('z');
        seen.push(first.length,s.text.length,s.textContent===s.text);
        seen.join()
    "#;
    assert_eq!(
        c.eval(script),
        s("3008,3008,3009,3013,3016,9,3016,5016,5016,3002,3003,true")
    );
}

/// What a page leaves on an element is there again after a collection, however it left it.
#[test]
fn what_script_leaves_on_a_node_stays_with_its_tree() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(
        "const byKey = new WeakMap, seen = new WeakSet;
         const at = id => document.getElementById(id);
         class Bare { constructor(o) { return o } }
         class Secret extends Bare { #x = 7; static read(o) { return o.#x } }
         at('a').data = {deep: [1, 2]};
         byKey.set(at('b'), 'kept'); seen.add(document.body);
         new Secret(document.documentElement);
         at('a').firstChild.note = 'text';
         // A detached tree lives as long as anything in it.
         var top = document.createElement('div');
         top.innerHTML = '<p><i>x</i></p>';
         top.querySelector('i').data = {of: 'detached'};
         // So does one that only a list leads to.
         var list = (() => {
             const t = document.createElement('div');
             t.innerHTML = '<u></u><s></s>';
             t.querySelector('s').data = 's';
             return t.querySelectorAll('u');
         })();
         // A shadow tree and a template's contents go with their element.
         at('a').attachShadow({mode: 'open'}).appendChild(document.createElement('em')).data = 'em';
         const t = document.body.appendChild(document.createElement('template'));
         t.id = 't';
         t.content.appendChild(document.createElement('q')).data = 'q';
         undefined",
    )
    .unwrap();
    for _ in 0..3 {
        c.collect_garbage();
        f.doc.borrow_mut().collect();
    }
    assert_eq!(
        c.eval(
            "[JSON.stringify(at('a').data), byKey.get(at('b')), seen.has(document.body),
              Secret.read(document.documentElement), at('a').firstChild.note,
              JSON.stringify(top.querySelector('i').data), list[0].nextSibling.data,
              at('a').shadowRoot.firstChild.data].join('|')"
        ),
        s("{\"deep\":[1,2]}|kept|true|7|text|{\"of\":\"detached\"}|s|em"),
    );
    assert_eq!(c.eval("at('t').content.firstChild.data"), s("q"));
}

/// A changed wrapper does not keep itself, its tree or its document.
#[test]
fn a_changed_wrapper_goes_with_its_detached_tree() {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(
        "for (let i = 0; i < 50; i++) {
             const t = document.createElement('div');
             t.innerHTML = '<p><b></b></p>';
             t.data = t.querySelector('b').data = {t};
             document.body.appendChild(t);
             t.remove();
             new DOMParser().parseFromString('<p>', 'text/html').body.data = {t};
         }",
    )
    .unwrap();
    for _ in 0..3 {
        c.collect_garbage();
        f.doc.borrow_mut().collect();
    }
    assert!(c.tracked_wrappers() < 10, "{}", c.tracked_wrappers());
    assert!(
        f.doc.borrow().live_count() < 60,
        "{}",
        f.doc.borrow().live_count()
    );
}
