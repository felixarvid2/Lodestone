//! What a page holds goes away with it.
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use lode_js::{JsContext, Limits};

fn doc() -> Rc<RefCell<lode_dom::Document>> {
    Rc::new(RefCell::new(
        lode_html::parse_document("<!doctype html><body><p id=p>x</p>").document,
    ))
}

/// The document after a context of its own ran `script` and was dropped.
fn left(script: &str) -> Weak<RefCell<lode_dom::Document>> {
    let doc = doc();
    let weak = Rc::downgrade(&doc);
    let mut js = JsContext::new(Limits::default());
    js.attach_document(doc).unwrap();
    js.eval(script).unwrap();
    weak
}

#[test]
fn a_dropped_context_frees_its_document() {
    for script in [
        "0",
        "document.body",
        "globalThis.kept = document.getElementById('p'); kept.me = kept",
        "addEventListener('x', () => document)",
        "document.addEventListener('x', document)",
        "globalThis.a = document.getElementById('p').attributes[0]; a.me = a",
        "globalThis.a = document.createAttribute('x')",
        "globalThis.d = document.implementation.createHTMLDocument('x'); d.body.me = d",
        "globalThis.f = document.createDocumentFragment(); f.append('x'); f.firstChild.me = f",
        "globalThis.r = document.createRange(); r.me = r; globalThis.l = document.childNodes",
        "globalThis.c = new AbortController(); addEventListener('x', () => c, c)",
        "globalThis.o = new MutationObserver(() => o); o.observe(document, { childList: true })",
        "customElements.define('x-y', class extends HTMLElement {}); \
         document.body.append(globalThis.e = document.createElement('x-y'))",
        "document.addEventListener('x', e => { globalThis.e = e; throw e }); \
         try { document.dispatchEvent(new Event('x')) } catch {}",
    ] {
        assert_eq!(left(script).strong_count(), 0, "{script}");
    }
}
