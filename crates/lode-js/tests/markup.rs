//! Dynamic markup insertion through the same bindings as a page script.

use std::{cell::RefCell, rc::Rc};

use lode_dom::{Document, Mutation, NodeId};
use lode_js::{
    JsContext, Limits, Value,
    dom::{MAX_MARKUP_BYTES, MAX_SERIALIZED_BYTES},
};

fn page(run: impl FnOnce(&mut JsContext, Rc<RefCell<Document>>, NodeId) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let doc = lode_html::parse("<main id=m><b>old</b></main><footer>end</footer>");
            let main = doc.child_element(doc.body().unwrap(), "main").unwrap();
            let doc = Rc::new(RefCell::new(doc));
            let mut c = JsContext::new(Limits::default());
            c.attach_document(doc.clone()).unwrap();
            c.eval("var m = document.getElementById('m'), old = m.firstChild;")
                .unwrap();
            doc.borrow_mut().enable_mutation_log();
            run(&mut c, doc, main);
        })
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn is(c: &mut JsContext, src: &str, want: &str) {
    assert_eq!(c.eval(src), Ok(Value::String(want.to_string())), "{src}");
}

fn exception(c: &mut JsContext, src: &str, name: &str) {
    is(
        c,
        &format!("(() => {{ try {{ {src}; }} catch (e) {{ return e.name; }} return 'none'; }})()"),
        name,
    );
}

#[test]
fn inner_replaces_children_and_detaches_old_wrappers() {
    page(|c, doc, id| {
        is(
            c,
            "m.innerHTML = '<i id=x>new</i> text<!--ok-->'; m.outerHTML",
            r#"<main id="m"><i id="x">new</i> text<!--ok--></main>"#,
        );
        is(
            c,
            "String(m.firstChild === document.querySelector('#x') && old.parentNode === null) + old.textContent",
            "trueold",
        );
        let records = doc.borrow_mut().take_mutations().records;
        assert!(records.iter().any(|r| matches!(r, Mutation::Children {parent,removed,..} if *parent == id && removed.len() == 1)));
        assert!(records.iter().any(|r| matches!(r, Mutation::Children {parent,added,..} if *parent == id && added.len() == 1)));
        is(c, "m.innerHTML = null; m.innerHTML", "");
        is(c, "m.innerHTML = undefined; m.innerHTML", "undefined");
    });
}

#[test]
fn round_trip_escapes_attributes_and_text_but_keeps_raw_text_and_void_elements() {
    page(|c, _, _| {
        let expected = r#"<input disabled="" value="&lt;&amp;&quot;&nbsp;&gt;"><br>&lt;"&amp;&nbsp;&gt;<style>a > b {}</style><noscript><i>x</i></noscript>"#;
        is(
            c,
            r#"m.innerHTML = '<input disabled value="&lt;&amp;&quot;&nbsp;&gt;"><br>&lt;"&amp;&nbsp;&gt;<style>a > b {}</style><noscript><i>x</i></noscript>'; m.innerHTML"#,
            expected,
        );
        is(c, "m.innerHTML = m.innerHTML; m.innerHTML", expected);
        is(
            c,
            "var ta = document.createElement('textarea'); ta.innerHTML = '<b>x</b>'; ta.innerHTML",
            "&lt;b&gt;x&lt;/b&gt;",
        );
    });
}

#[test]
fn form_table_foreign_and_template_contexts() {
    page(|c, _, _| {
        is(
            c,
            r#"m.innerHTML = '<table></table><form><div></div></form>';
            m.firstChild.innerHTML = '<tr><td>12';
            m.querySelector('div').innerHTML = '<form><input>';
            m.innerHTML"#,
            "<table><tbody><tr><td>12</td></tr></tbody></table><form><div><input></div></form>",
        );
        is(
            c,
            r##"m.innerHTML = '<svg></svg>'; m.firstChild.innerHTML = '<linearGradient xlink:href="#x"/>'; m.innerHTML"##,
            r##"<svg><linearGradient xlink:href="#x"></linearGradient></svg>"##,
        );
        is(
            c,
            "m.innerHTML = '<template><b id=x>one</b></template>'; m.firstChild.innerHTML",
            r#"<b id="x">one</b>"#,
        );
        is(
            c,
            "m.firstChild.innerHTML = '<i id=y>two</i>'; String(document.getElementById('y')) + m.innerHTML",
            r#"null<template><i id="y">two</i></template>"#,
        );
        is(
            c,
            "var t = document.createElement('template'); t.innerHTML = '<p>new'; String(t.firstChild) + t.outerHTML",
            "null<template><p>new</p></template>",
        );
    });
}

#[test]
fn outer_replaces_in_place_or_preserves_a_detached_node() {
    page(|c, _, _| {
        is(
            c,
            "var body = m.parentNode; m.outerHTML = '<p>1</p>2'; body.innerHTML",
            "<p>1</p>2<footer>end</footer>",
        );
        is(
            c,
            "m.outerHTML = null; m.outerHTML",
            r#"<main id="m"><b>old</b></main>"#,
        );
        is(
            c,
            "body.firstChild.outerHTML = null; body.innerHTML",
            "2<footer>end</footer>",
        );
        exception(
            c,
            "document.documentElement.outerHTML = ''",
            "NoModificationAllowedError",
        );
    });
}

#[test]
fn adjacent_html_positions_and_context() {
    page(|c, _, _| {
        is(
            c,
            r#"m.insertAdjacentHTML('beforebegin', '1');
            m.insertAdjacentHTML('AFTERBEGIN', '<i>2</i>');
            m.insertAdjacentHTML('beforeend', '3');
            m.insertAdjacentHTML('afterend', '<table></table>4');
            m.nextSibling.insertAdjacentHTML('beforeend', '<tr><td>a');
            m.parentNode.innerHTML"#,
            r#"1<main id="m"><i>2</i><b>old</b>3</main><table><tbody><tr><td>a</td></tr></tbody></table>4<footer>end</footer>"#,
        );
        exception(c, "m.insertAdjacentHTML('inside', 'x')", "SyntaxError");
        exception(
            c,
            "document.documentElement.insertAdjacentHTML('afterend', 'x')",
            "NoModificationAllowedError",
        );
        exception(
            c,
            "document.createElement('b').insertAdjacentHTML('beforebegin', '')",
            "NoModificationAllowedError",
        );
        is(
            c,
            "m.insertAdjacentHTML('beforeend', null); m.textContent",
            "2old3null",
        );
    });
}

#[test]
fn adjacent_text_is_literal_and_adjacent_element_moves_the_same_node() {
    page(|c, _, _| {
        is(
            c,
            r#"m.insertAdjacentText('afterbegin', '<br>');
            var result = m.insertAdjacentElement('beforebegin', old);
            String(result === old) + m.parentNode.innerHTML"#,
            r#"true<b>old</b><main id="m">&lt;br&gt;</main><footer>end</footer>"#,
        );
        exception(
            c,
            "m.insertAdjacentElement('beforeend', m)",
            "HierarchyRequestError",
        );
        exception(
            c,
            "m.insertAdjacentElement('beforeend', m.firstChild)",
            "TypeError",
        );
        exception(c, "m.insertAdjacentText('inside', 'x')", "SyntaxError");
        is(
            c,
            "m.remove(); m.insertAdjacentText('afterend', 'x'); String(m.insertAdjacentElement('afterend', old))",
            "null",
        );
    });
}

#[test]
fn conversions_can_run_script_before_the_mutation() {
    page(|c, _, _| {
        is(
            c,
            "m.innerHTML = {toString() { m.setAttribute('a','1'); return '<i>ok'; }}; m.outerHTML",
            r#"<main id="m" a="1"><i>ok</i></main>"#,
        );
        is(
            c,
            "m.outerHTML = {toString() { m.remove(); return 'ignored'; }}; m.innerHTML",
            "<i>ok</i>",
        );
        exception(
            c,
            "Object.getOwnPropertyDescriptor(Element.prototype, 'innerHTML').get.call(document)",
            "TypeError",
        );
        exception(c, "m.insertAdjacentHTML('beforeend')", "TypeError");
    });
}

/// A JS expression for `unit` repeated `n` times, built in two steps so that no single
/// `repeat` call runs into the loop-iteration limit.
fn over(unit: &str, n: usize) -> String {
    format!(
        "'{unit}'.repeat(1024).repeat({}) + '{unit}'.repeat({})",
        n / 1024,
        n % 1024
    )
}

#[test]
fn excessive_input_and_depth_leave_the_original_children_and_log_untouched() {
    page(|c, doc, _| {
        for src in [
            format!("m.innerHTML = {}", over("x", MAX_MARKUP_BYTES + 1)),
            format!("m.outerHTML = {}", over("å", MAX_MARKUP_BYTES)),
            format!(
                "m.insertAdjacentHTML('beforeend', {})",
                over("x", MAX_MARKUP_BYTES + 1)
            ),
            "m.innerHTML = '<p ' + 'x'.repeat(1025) + '=v>'".to_string(),
        ] {
            exception(c, &src, "QuotaExceededError");
        }
        exception(
            c,
            "m.innerHTML = '<div>'.repeat(512)",
            "HierarchyRequestError",
        );
        assert!(!doc.borrow().has_pending_mutations());
        is(
            c,
            "String(m.firstChild === old) + m.innerHTML",
            "true<b>old</b>",
        );
        is(
            c,
            &format!(
                "m.innerHTML = {}; String(m.innerHTML.length)",
                over("x", MAX_MARKUP_BYTES)
            ),
            &MAX_MARKUP_BYTES.to_string(),
        );
    });
}

#[test]
fn dom_parser_preserves_identity_with_separate_inert_documents() {
    page(|c, _, _| {
        is(
            c,
            r#"var parser = new DOMParser();
            var other = parser.parseFromString('<!doctype html><title>T</title><body><noscript><b>on</b></noscript><main id=m>elsewhere</main>', 'text/html');
            var el = other.getElementById('m');
            String(other instanceof Document && el instanceof HTMLElement &&
                other.ownerDocument === null && el.ownerDocument === other &&
                el === other.querySelector('main') && el !== m && m.ownerDocument === document) +
                other.head.textContent + other.body.firstChild.firstChild.nodeName"#,
            "trueTB",
        );
        exception(
            c,
            "document.createTextNode('').appendChild(el)",
            "HierarchyRequestError",
        );
        exception(c, "m.insertBefore(el, document.body)", "NotFoundError");
        is(
            c,
            "String(el.ownerDocument === other && el.parentNode === other.body)",
            "true",
        );
        is(
            c,
            "other.body.innerHTML = '<noscript><i>ok</i></noscript>'; other.body.firstChild.firstChild.nodeName",
            "I",
        );
        is(c, "m.innerHTML", "<b>old</b>");
        c.collect_garbage();
        is(
            c,
            "el.ownerDocument === other ? el.textContent : 'wrong document'",
            "elsewhere",
        );
    });
}

#[test]
fn dom_parser_rejects_bad_receivers_types_and_oversized_input() {
    page(|c, _, _| {
        for src in [
            "DOMParser()",
            "DOMParser.prototype.parseFromString.call({}, '', 'text/html')",
            "new DOMParser().parseFromString('')",
            "new DOMParser().parseFromString('<x/>', 'application/unsupported')",
        ] {
            exception(c, src, "TypeError");
        }
        exception(
            c,
            &format!(
                "new DOMParser().parseFromString({}, 'text/html')",
                over("x", MAX_MARKUP_BYTES + 1)
            ),
            "QuotaExceededError",
        );
    });
}

#[test]
fn parsed_document_quota_is_released_when_wrappers_die() {
    page(|c, _, _| {
        let count = lode_js::dom::MAX_PARSED_DOCUMENTS;
        c.eval(&format!("var p = new DOMParser(); var held = Array.from({{length:{count}}}, () => p.parseFromString('x','text/html').body);")).unwrap();
        exception(
            c,
            "p.parseFromString('', 'text/html')",
            "QuotaExceededError",
        );
        c.eval("held = null").unwrap();
        c.collect_garbage();
        is(
            c,
            "p.parseFromString('ok','text/html').body.textContent",
            "ok",
        );
    });
}

/// More documents than [`lode_js::dom::MAX_LARGE_PARSED_DOCUMENTS`] share one budget of nodes.
#[test]
fn many_parsed_documents_share_a_budget_of_nodes() {
    page(|c, _, _| {
        let many = lode_js::dom::MAX_LARGE_PARSED_DOCUMENTS;
        c.eval(&format!(
            "var p = new DOMParser(), big = '<i></i>'.repeat(100000);
             var held = Array.from({{length: {many}}}, (_, i) => p.parseFromString(i < 10 ? big : 'x', 'text/html'));"
        ))
        .unwrap();
        exception(
            c,
            "p.parseFromString('x', 'text/html')",
            "QuotaExceededError",
        );
        c.eval("held.length = 9").unwrap();
        is(
            c,
            "for (let i = 0; i < 20; i++) held.push(p.parseFromString('x', 'text/html')); String(held.length)",
            "29",
        );
    });
}

#[test]
fn document_body_replacement_checks_the_element_before_detaching() {
    page(|c, _, _| {
        exception(c, "document.body = m", "HierarchyRequestError");
        is(
            c,
            "var body = document.body; document.body = body; body.firstChild.nodeName",
            "MAIN",
        );
        is(
            c,
            "var fresh = document.createElement('body'); document.body = fresh; String(document.body === fresh && body.parentNode === null)",
            "true",
        );
        is(
            c,
            "fresh.remove(); document.body = body; document.body.firstChild.nodeName",
            "MAIN",
        );
    });
}

#[test]
fn escaping_counts_towards_the_serialization_cap() {
    page(|c, doc, id| {
        doc.borrow_mut()
            .append_text(id, &"&".repeat(MAX_SERIALIZED_BYTES / 5 + 1));
        exception(c, "m.innerHTML", "QuotaExceededError");
        exception(c, "m.outerHTML", "QuotaExceededError");
    });
}

#[test]
fn contextual_fragments_parse_in_the_range_start() {
    page(|c, _, _| {
        c.eval("var r = document.createRange();").unwrap();
        // The document itself has no element context: parsed as in body.
        is(
            c,
            "var f = r.createContextualFragment('<i>a</i>b<td>c'); m.replaceChildren(f); \
             f.nodeType + m.innerHTML",
            "11<i>a</i>bc",
        );
        is(
            c,
            "m.innerHTML = '<table><tbody></tbody></table>'; \
             r.selectNodeContents(m.querySelector('tbody')); \
             m.querySelector('tbody').append(r.createContextualFragment('<tr><td>x')); m.innerHTML",
            "<table><tbody><tr><td>x</td></tr></tbody></table>",
        );
        // Text uses its parent.
        is(
            c,
            "var s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); \
             s.append('t'); r.setStart(s.firstChild, 0); \
             r.createContextualFragment('<rect/>').firstChild.namespaceURI",
            "http://www.w3.org/2000/svg",
        );
        exception(c, "r.createContextualFragment()", "TypeError");
        exception(
            c,
            "Range.prototype.createContextualFragment.call({}, '')",
            "TypeError",
        );
        exception(
            c,
            "var big = 'x'; for (let i = 0; i < 26; i++) big += big; r.createContextualFragment(big)",
            "QuotaExceededError",
        );
    });
}

#[test]
fn attributes_are_set_in_a_namespace() {
    page(|c, doc, _| {
        c.eval(
            "var X = 'http://www.w3.org/1999/xlink', S = 'http://www.w3.org/2000/svg', \
                 N = 'http://www.w3.org/2000/xmlns/', \
                 e = document.createElementNS(S, 'use');",
        )
        .unwrap();
        is(
            c,
            "e.setAttributeNS(null, 'viewBox', 1); e.setAttributeNS('', 'viewBox', 2); \
             e.setAttributeNS(X, 'xlink:href', '#a'); e.setAttributeNS(X, 'href', '#b'); \
             e.setAttributeNS('http://www.w3.org/XML/1998/namespace', 'xml:lang', 'sv'); \
             e.setAttributeNS(N, 'xmlns:q', 'urn:q'); e.setAttributeNS('urn:q', 'q:z', 'zz'); \
             [e.getAttribute('viewBox'), e.getAttributeNS(X, 'href'), \
              e.getAttribute('xlink:href'), e.getAttribute('xml:lang'), \
              e.getAttributeNS('urn:q', 'z'), e.attributes.length].join()",
            "2,#b,#b,sv,zz,5",
        );
        // A namespace never makes the engine take the attribute for the plain one.
        is(
            c,
            "m.setAttributeNS('urn:x', 'class', 'n'); m.setAttributeNS('urn:x', 'onclick', 'hit()'); \
             [m.className, m.onclick, m.getAttribute('class'), m.getAttributeNS('urn:x', 'class'), \
              m.getAttributeNS(null, 'class'), m.hasAttributeNS('urn:x', 'class'), \
              m.getAttributeNode('class').namespaceURI].join()",
            ",,n,n,,true,urn:x",
        );
        is(
            c,
            "m.setAttributeNS(null, 'class', 'real'); m.className + m.attributes.length + \
             m.getAttributeNS('urn:x', 'class')",
            "real4n",
        );
        exception(c, "e.setAttributeNS(null, 'a:b', '')", "NamespaceError");
        exception(
            c,
            "e.setAttributeNS('urn:x', 'xml:b', '')",
            "NamespaceError",
        );
        exception(
            c,
            "e.setAttributeNS('urn:x', 'xmlns', '')",
            "NamespaceError",
        );
        exception(c, "e.setAttributeNS(N, 'a', '')", "NamespaceError");
        exception(
            c,
            "e.setAttributeNS('urn:x', 'a:b:c', '')",
            "InvalidCharacterError",
        );
        exception(
            c,
            "e.setAttributeNS('urn:x', '', '')",
            "InvalidCharacterError",
        );
        exception(c, "e.setAttributeNS('urn:x', 'a')", "TypeError");
        assert!(doc.borrow().live_count() > 0);
    });
}

#[test]
fn an_insertion_adopts_nodes_of_other_documents() {
    page(|c, _, _| {
        c.eval(
            "const parse = s => new DOMParser().parseFromString(s, 'text/html'); \
             let doc = parse('<p id=a>1</p><p id=b>2</p><i>3</i><template>x<b>y</b></template>');",
        )
        .unwrap();
        // Every way to insert; the node keeps its identity.
        is(
            c,
            "m.textContent = ''; const [a, b, i] = doc.body.children; const own = [a, b, i].map(n => { n.mark = 1; return n }); \
             m.appendChild(a); m.insertBefore(b, a); m.replaceChild(i, a); m.append(a, 'z'); \
             m.innerHTML + [a, b, i].every((n, k) => n === own[k] && n.mark === 1 && n.ownerDocument === document) \
             + doc.body.children.length",
            "<p id=\"b\">2</p><i>3</i><p id=\"a\">1</p>ztrue1",
        );
        // A fragment empties and stays; a template's content too.
        is(
            c,
            "m.textContent = ''; const t = doc.querySelector('template'), f = doc.createDocumentFragment(); \
             f.append('q', doc.createElement('u')); m.appendChild(f); m.insertBefore(t.content, m.firstChild); \
             [m.innerHTML, f.childNodes.length, f.ownerDocument === doc, t.innerHTML === '', t.parentNode === doc.body, \
              [...m.childNodes].every(n => n.ownerDocument === document)].join()",
            "x<b>y</b>q<u></u>,0,true,true,true,true",
        );
        is(
            c,
            "const g = doc.createDocumentFragment(); g.append('1', '2'); m.replaceChild(g, m.lastChild); \
             m.appendChild(doc.createDocumentFragment()); m.textContent",
            "xyq12",
        );
        exception(c, "m.appendChild(doc)", "HierarchyRequestError");
        exception(c, "m.append(1, doc)", "HierarchyRequestError");
        exception(c, "m.moveBefore(doc.body, null)", "WrongDocumentError");
    });
}

#[test]
fn dropped_parsed_documents_do_not_count() {
    page(|c, _, _| {
        is(
            c,
            "let n = 0; for (let i = 0; i < 100; i++) \
             n += new DOMParser().parseFromString('<p>' + i, 'text/html').body.children.length; String(n)",
            "100",
        );
    });
}

#[test]
fn an_element_created_in_the_html_namespace_is_an_html_element() {
    page(|c, _, _| {
        c.eval(
            "const X = 'http://www.w3.org/1999/xhtml', S = 'http://www.w3.org/2000/svg'; \
             customElements.define('x-y', class extends HTMLElement { get made() { return 'yes' } }); \
             const e = document.createElementNS(X, 'div');",
        )
        .unwrap();
        is(
            c,
            "e.dataset.a = 1; e.style.color = 'red'; m.replaceChildren(e); \
             [e.tagName, e.prefix, e.namespaceURI === X, e instanceof HTMLDivElement, m.innerHTML].join()",
            "DIV,,true,true,<div data-a=\"1\" style=\"color: red;\"></div>",
        );
        is(c, "document.createElementNS(X, 'x-y').made", "yes");
        is(
            c,
            "document.createElementNS('http://www.w3.org/1998/Math/MathML', 'mi').cloneNode().namespaceURI",
            "http://www.w3.org/1998/Math/MathML",
        );
        is(
            c,
            "document.createElementNS(X, 'h:div').prefix + document.createElementNS(X, 'DIV').localName",
            "hDIV",
        );
        exception(
            c,
            "document.createElementNS(X, 'a b')",
            "InvalidCharacterError",
        );
        exception(c, "document.createElementNS(X, 'xmlns')", "NamespaceError");
        is(
            c,
            "const v = document.createElementNS(S, 'svg'); m.append(v); let log = v.tabIndex + ' '; \
             v.onfocus = v.onblur = e => log += e.type + ' '; v.focus(); v.tabIndex = 0; v.focus({ preventScroll: true }); \
             log += (document.activeElement === v) + ' '; v.blur(); v.nonce = 'n'; \
             log + v.outerHTML",
            "-1 focus true blur <svg tabindex=\"0\" nonce=\"n\"></svg>",
        );
    });
}
