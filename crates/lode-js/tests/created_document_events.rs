//! Event listeners in documents that script made (`createHTMLDocument`, `DOMParser`, a template's
//! contents): they work as elsewhere, and go with a node to another document.

use std::{cell::RefCell, rc::Rc};

use lode_js::{JsContext, Limits, Value};

fn page(run: impl FnOnce(&mut JsContext) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let doc = Rc::new(RefCell::new(lode_html::parse("<main id=m></main>")));
            let mut c = JsContext::new(Limits::default());
            c.attach_document(doc).unwrap();
            c.eval(
                "var m = document.getElementById('m'), log = [], \
                 made = document.implementation.createHTMLDocument(''), \
                 parsed = new DOMParser().parseFromString('<p>x', 'text/html'), \
                 held = document.createElement('template').content.ownerDocument; \
                 function fire(n, type, bubbles = true) { \
                     return n.dispatchEvent(new Event(type, { bubbles, cancelable: true })); } \
                 function logged() { return log.splice(0).join(); }",
            )
            .unwrap();
            run(&mut c);
        })
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn is(c: &mut JsContext, src: &str, want: &str) {
    assert_eq!(c.eval(src), Ok(Value::String(want.to_string())), "{src}");
}

#[test]
fn listeners_hear_events_in_every_kind_of_created_document() {
    page(|c| {
        for doc in ["made", "parsed", "held"] {
            is(
                c,
                &format!(
                    "(() => {{ const d = {doc}, e = d.createElement('div'), t = d.createTextNode('t'), \
                     n = name => ev => log.push(name + ev.eventPhase + (ev.currentTarget === ev.target)); \
                     e.append(t); (d.body || d).append(e); \
                     d.addEventListener('x', n('doc')); e.addEventListener('x', n('capture'), true); \
                     t.addEventListener('x', n('text')); t.addEventListener('x', n('once'), {{ once: true }}); \
                     window.onx = () => log.push('window'); addEventListener('x', window.onx); \
                     fire(t, 'x'); fire(t, 'x', false); e.remove(); return logged(); }})()"
                ),
                "capture1false,text2true,once2true,doc3false,capture1false,text2true",
            );
        }
    });
}

#[test]
fn listeners_can_be_removed_by_hand_and_by_a_signal_also_after_a_move() {
    page(|c| {
        is(
            c,
            "(() => { const e = made.createElement('div'), f = () => log.push('f'), a = new AbortController; \
             e.addEventListener('x', f); e.addEventListener('x', f); fire(e, 'x'); \
             e.removeEventListener('x', f); fire(e, 'x'); \
             e.addEventListener('y', () => log.push('y'), { signal: a.signal }); fire(e, 'y'); \
             m.append(e); fire(e, 'y'); a.abort(); fire(e, 'y'); return logged(); })()",
            "f,y,y",
        );
    });
}

#[test]
fn listeners_follow_a_node_from_document_to_document() {
    page(|c| {
        is(
            c,
            "(() => { const e = made.createElement('div'); e.innerHTML = '<b><i>x</i></b>'; \
             const i = e.querySelector('i'); \
             e.addEventListener('x', () => log.push('outer'), true); \
             i.addEventListener('x', () => log.push('inner')); i.onclick = () => log.push('click'); \
             const all = at => { fire(i, 'x'); i.click(); log.push(at); }; \
             all('made'); m.append(e); all('page'); parsed.body.append(e); all('parsed'); \
             document.createElement('template').content.append(e); all('template'); \
             document.adoptNode(e); all('back'); e.remove(); return logged(); })()",
            "outer,inner,click,made,outer,inner,click,page,outer,inner,click,parsed,\
             outer,inner,click,template,outer,inner,click,back",
        );
    });
}

#[test]
fn listeners_outlive_the_wrappers_of_their_nodes() {
    page(|c| {
        // Nothing refers to the element but its document.
        c.eval(
            "(() => { const e = made.createElement('div'); e.id = 'kept'; made.body.append(e); \
             e.addEventListener('x', () => log.push('kept')); })()",
        )
        .unwrap();
        c.collect_garbage();
        c.collect_garbage();
        is(
            c,
            "fire(made.getElementById('kept'), 'x'); logged()",
            "kept",
        );
        // The same for a move from the page, where the store has them.
        c.eval(
            "(() => { const e = document.createElement('p'), i = document.createElement('i'); \
             e.append(i); m.append(e); i.addEventListener('x', () => log.push('moved')); })()",
        )
        .unwrap();
        c.collect_garbage();
        c.eval("made.body.append(m.firstChild)").unwrap();
        c.collect_garbage();
        is(c, "fire(made.querySelector('i'), 'x'); logged()", "moved");
        assert_eq!(c.listener_store_counts(), (0, 0));
    });
}

#[test]
fn created_documents_go_with_the_last_reference() {
    // Each has many more documents than may live at once.
    for body in [
        "document.implementation.createHTMLDocument('title')",
        "parse().title = 'title'",
        "parse().addEventListener('x', () => 1)",
        "const d = parse(); d.addEventListener('x', () => d)",
        "const d = parse(), e = d.createElement('b'); d.body.append(e); \
         e.addEventListener('x', () => d.title + e.id)",
        // The document's wrapper may be gone when a node of another one comes in.
        "const b = parse().body, f = document.createDocumentFragment(); \
         f.append(document.createElement('i'), 'text'); b.append(f); \
         b.firstChild.onclick = () => b",
        "const e = document.createElement('i'); e.onclick = () => e; parse().body.append(e)",
    ] {
        page(move |c| {
            c.eval(&format!(
                "const parse = () => new DOMParser().parseFromString('<p>x', 'text/html'); \
                 for (let i = 0; i < 600; i++) {{ {body}; }}"
            ))
            .unwrap_or_else(|e| panic!("{body}: {e:?}"));
        });
    }
}

#[test]
fn markup_handlers_run_only_in_the_page() {
    page(|c| {
        is(
            c,
            "(() => { made.body.innerHTML = '<div onclick=\"log.push(1)\"></div>'; \
             const e = made.body.firstChild; e.click(); fire(e, 'click'); \
             log.push(e.onclick === null); m.append(e); e.click(); \
             made.body.append(e); log.push(typeof e.onclick); e.remove(); return logged(); })()",
            "true,1,function",
        );
        // A handler from script takes the place of the attribute, `null` as well, and the
        // attribute that of a handler set before it.
        is(
            c,
            "(() => { const make = () => { made.body.innerHTML = '<div onclick=\"log.push(1)\"></div>'; \
             return made.body.firstChild; }; \
             let e = make(); e.onclick = () => log.push(2); m.append(e); e.click(); \
             e = make(); e.onclick = null; m.append(e); e.click(); log.push(e.onclick); \
             e = make(); e.onclick = () => log.push(3); e.setAttribute('onclick', 'log.push(4)'); \
             e.click(); m.append(e); e.click(); \
             e = make(); e.onclick = () => log.push(5); e.removeAttribute('onclick'); m.append(e); \
             e.click(); m.textContent = ''; return logged(); })()",
            "2,,4",
        );
        // An attribute that was never read in the page does not start to run outside it.
        is(
            c,
            "(() => { m.innerHTML = '<div onclick=\"log.push(6)\"></div>'; const e = m.firstChild; \
             e.addEventListener('click', () => log.push(7)); made.body.append(e); e.click(); \
             m.append(e); e.click(); m.textContent = ''; return logged(); })()",
            "7,6,7",
        );
        // The window's handlers on a `body` need a window.
        is(
            c,
            "made.body.onload = () => {}; String(made.body.onload) + String(window.onload)",
            "nullnull",
        );
    });
}

#[test]
fn the_path_of_an_event_ends_at_the_created_document() {
    page(|c| {
        is(
            c,
            "(() => { const e = made.createElement('div'); made.body.append(e); let path; \
             e.addEventListener('x', ev => { path = ev.composedPath(); log.push(event === ev); \
                 m.addEventListener('x', () => log.push('nested')); fire(m, 'x'); \
                 ev.preventDefault(); }); \
             log.push(fire(e, 'x')); log.push(path.length, path.at(-1) === made); \
             e.remove(); return logged(); })()",
            "true,nested,false,4,true",
        );
    });
}
