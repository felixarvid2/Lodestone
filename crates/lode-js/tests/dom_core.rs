//! The core DOM bindings: interfaces and prototype chains, globals, lookup (collections and
//! selectors), tree mutation with its error cases, `DOMException`, the mutation log, pins and the
//! caps. Script in, DOM state or value out. Every test runs under the default `Limits` on a
//! thread with a large stack, like a page script would.

use std::cell::RefCell;
use std::rc::Rc;

use lode_dom::{Attribute, Document, Mutation, NodeId};
use lode_js::{EventLoop, JsContext, JsError, Limits, LoopLimits, Value};

/// Runs `f` on a thread with a 64 MiB stack (the scripts' native recursion budget).
fn big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

struct Fixture {
    doc: Rc<RefCell<Document>>,
    body: NodeId,
    app: NodeId,
    a: NodeId,
    b: NodeId,
    c: NodeId,
    l1: NodeId,
}

/// ```html
/// <!doctype html><html><body>
///   <div id=app class="box wide">
///     <p id=a class=x>hello <b id=b>bold</b></p>
///     <p id=c class="x y"></p>
///     <ul id=list><li id=l1></li><li id=l2 class=x></li><li id=l3></li></ul>
///   </div>
///   <!--c-->
/// </body></html>
/// ```
fn fixture() -> Fixture {
    let mut d = Document::new();
    let root = d.root();
    let doctype = d.create_doctype("html", "", "");
    d.append_child(root, doctype).unwrap();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let app = d.create_element(
        "div",
        vec![
            Attribute::new("id", "app"),
            Attribute::new("class", "box wide"),
        ],
    );
    d.append_child(body, app).unwrap();
    let a = d.create_element(
        "p",
        vec![Attribute::new("id", "a"), Attribute::new("class", "x")],
    );
    d.append_child(app, a).unwrap();
    d.append_text(a, "hello ");
    let b = d.create_element("b", vec![Attribute::new("id", "b")]);
    d.append_child(a, b).unwrap();
    d.append_text(b, "bold");
    let c = d.create_element(
        "p",
        vec![Attribute::new("id", "c"), Attribute::new("class", "x y")],
    );
    d.append_child(app, c).unwrap();
    let ul = d.create_element("ul", vec![Attribute::new("id", "list")]);
    d.append_child(app, ul).unwrap();
    let mut l1 = None;
    for (id, class) in [("l1", None), ("l2", Some("x")), ("l3", None)] {
        let mut attrs = vec![Attribute::new("id", id)];
        if let Some(cl) = class {
            attrs.push(Attribute::new("class", cl));
        }
        let li = d.create_element("li", attrs);
        d.append_child(ul, li).unwrap();
        l1.get_or_insert(li);
    }
    let comment = d.create_comment("c");
    d.append_child(body, comment).unwrap();
    Fixture {
        doc: Rc::new(RefCell::new(d)),
        body,
        app,
        a,
        b,
        c,
        l1: l1.unwrap(),
    }
}

fn ctx_with(f: &Fixture) -> JsContext {
    let mut c = JsContext::new(Limits::default());
    c.attach_document(f.doc.clone()).unwrap();
    c
}

/// Like [`ctx_with`], without the 1 s wall-clock deadline of an `eval` (the loop-iteration and
/// other limits stay). For tests whose scripts do a lot of DOM work: they take far less than the
/// deadline on an idle machine, but not always when it is heavily loaded (the debug build then
/// fails with `DeadlineExceeded`), and the deadline is not what they test.
fn ctx_without_deadline(f: &Fixture) -> JsContext {
    let mut c = JsContext::new(Limits {
        deadline: None,
        ..Limits::default()
    });
    c.attach_document(f.doc.clone()).unwrap();
    c
}

/// Asserts that `src` evaluates to `true`.
fn yes(c: &mut JsContext, src: &str) {
    assert_eq!(c.eval(src), Ok(Value::Bool(true)), "{src}");
}

/// Asserts that `src` evaluates to the string `want`.
fn is(c: &mut JsContext, src: &str, want: &str) {
    assert_eq!(c.eval(src), Ok(Value::String(want.into())), "{src}");
}

fn num(c: &mut JsContext, src: &str, want: f64) {
    assert_eq!(c.eval(src), Ok(Value::Number(want)), "{src}");
}

/// The error of `src` as `JsError::Thrown`'s text.
fn thrown(c: &mut JsContext, src: &str) -> String {
    match c.eval(src) {
        Err(JsError::Thrown(m)) => m,
        other => panic!("{src}: expected a thrown error, got {other:?}"),
    }
}

/// Asserts that `src` throws a `DOMException` called `name` (checked from inside script, so the
/// class, the name and the legacy code are all seen).
fn dom_error(c: &mut JsContext, src: &str, name: &str, code: u32) {
    let probe = format!(
        "(function () {{ try {{ {src}; }} catch (e) {{ \
         return (e instanceof DOMException) + ':' + (e instanceof Error) + ':' + e.name + ':' + e.code; }} \
         return 'no error'; }})()"
    );
    is(c, &probe, &format!("true:true:{name}:{code}"));
}

#[test]
fn input_and_textarea_values_are_independent_of_defaults_after_an_edit() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        is(
            &mut c,
            r#"var root = document.getElementById('app');
          root.innerHTML = '<input value=start><textarea>old</textarea>';
          var input = root.firstChild, area = input.nextSibling;
          input.value + '/' + area.value"#,
            "start/old",
        );
        yes(
            &mut c,
            "input instanceof HTMLInputElement && area instanceof HTMLTextAreaElement &&
          input instanceof HTMLElement && area instanceof Element && !('value' in root)",
        );
        is(
            &mut c,
            r#"input.defaultValue = 'updated'; area.defaultValue = 'initial';
          input.value + '/' + area.value"#,
            "updated/initial",
        );
        is(
            &mut c,
            r#"input.value = 'a\r\nb'; area.value = 'x\r\ny';
          input.defaultValue = 'default'; area.defaultValue = 'changed';
          [input.value, area.value, input.defaultValue, area.defaultValue].join('/')"#,
            "ab/x\ny/default/changed",
        );
        is(
            &mut c,
            "input.value = null; area.value = null; input.value + area.value",
            "",
        );
        yes(
            &mut c,
            "input.value = 'a'.repeat(600000); input.value.length === 524288",
        );
        assert!(thrown(&mut c, "Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').get.call(area)").contains("TypeError"));
        dom_error(
            &mut c,
            "area.value = 'x'.repeat(1024).repeat(1024) + 'x'",
            "QuotaExceededError",
            22,
        );
        is(&mut c, "area.value", "");
    });
}

#[test]
fn script_form_state_updates_radio_groups_and_reset_restores_defaults() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        yes(
            &mut c,
            r#"var root = document.getElementById('app');
            root.innerHTML = '<input name=x type=radio checked><input name=x type=radio><input type=checkbox>';
            var first = root.firstChild, second = first.nextSibling, box = second.nextSibling;
            second.checked = true; box.defaultChecked = true;
            !first.checked && first.defaultChecked && second.checked && !second.defaultChecked &&
            box.value === 'on' && box.checked && box.defaultChecked"#,
        );
        yes(
            &mut c,
            "box.checked = false; box.value = 'yes'; !box.checked && box.defaultChecked && box.defaultValue === 'yes'",
        );
        {
            let mut d = f.doc.borrow_mut();
            let controls = d.children(f.app).collect::<Vec<_>>();
            for id in controls {
                d.reset_control(id);
            }
        }
        yes(&mut c, "first.checked && !second.checked && box.checked");
    });
}

#[test]
fn script_form_value_modes_and_conversion_order() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        is(
            &mut c,
            r#"var root = document.getElementById('app');
            root.innerHTML = '<input type=range min=1 max=9><input type=color value=#112233><input type=file value=hidden>';
            var slider = root.firstChild, color = slider.nextSibling, file = color.nextSibling;
            slider.value = 25; color.value = '#AaBbCc';
            [slider.value, color.value, color.defaultValue, file.value].join('/')"#,
            "9/#aabbcc/#112233/",
        );
        dom_error(&mut c, "file.value = 'a.txt'", "InvalidStateError", 11);
        is(&mut c, "file.value = ''; file.value", "");
        is(
            &mut c,
            r#"var n = document.createElement('input');
            n.value = {toString() {n.setAttribute('type','number'); return 'invalid'}};
            n.value"#,
            "",
        );
        is(
            &mut c,
            "n.setAttribute('type','email'); n.value = '  x@y  '; n.value",
            "x@y",
        );
    });
}

#[test]
fn prototype_chains_and_instanceof() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var el = document.getElementById('a'); var txt = el.firstChild; \
             var com = document.getElementById('app').nextSibling; \
             var dt = document.firstChild; var svg = null;",
        )
        .unwrap();
        for s in [
            "el instanceof HTMLElement",
            "el instanceof Element",
            "el instanceof Node",
            "el instanceof Object",
            "!(el instanceof Text)",
            "!(el instanceof Document)",
            "Object.getPrototypeOf(el) === HTMLParagraphElement.prototype",
            "Object.getPrototypeOf(HTMLParagraphElement.prototype) === HTMLElement.prototype",
            "Object.getPrototypeOf(HTMLElement.prototype) === Element.prototype",
            "Object.getPrototypeOf(Element.prototype) === Node.prototype",
            "Object.getPrototypeOf(Node.prototype) === EventTarget.prototype",
            "Object.getPrototypeOf(HTMLElement) === Element",
            "Object.getPrototypeOf(Element) === Node",
            "Object.getPrototypeOf(Node) === EventTarget",
            "Object.getPrototypeOf(Text.prototype) === CharacterData.prototype",
            "Object.getPrototypeOf(Comment.prototype) === CharacterData.prototype",
            "Object.getPrototypeOf(CharacterData.prototype) === Node.prototype",
            "Object.getPrototypeOf(Text) === CharacterData",
            "Object.getPrototypeOf(Document.prototype) === Node.prototype",
            "Object.getPrototypeOf(DocumentType.prototype) === Node.prototype",
            "el.constructor === HTMLParagraphElement && HTMLElement.prototype.constructor === HTMLElement",
            "HTMLElement.name === 'HTMLElement' && typeof Node === 'function'",
            "txt.nodeType === 3 && txt instanceof Text && txt instanceof CharacterData && txt instanceof Node",
            "!(txt instanceof Comment) && !(txt instanceof Element)",
            "com.nodeType === 8 && com instanceof Comment && com instanceof CharacterData",
            "!(com instanceof Text)",
            "document instanceof Document && document instanceof Node && !(document instanceof Element)",
            "dt instanceof DocumentType && dt instanceof Node && dt.nodeType === 10",
            "Object.getPrototypeOf(document) === HTMLDocument.prototype && Object.getPrototypeOf(HTMLDocument.prototype) === Document.prototype",
            // Members sit on the right prototype and nowhere else.
            "Node.prototype.hasOwnProperty('nodeType') && !Element.prototype.hasOwnProperty('nodeType')",
            "Element.prototype.hasOwnProperty('getAttribute') && !HTMLElement.prototype.hasOwnProperty('getAttribute')",
            "Document.prototype.hasOwnProperty('getElementById') && !Element.prototype.hasOwnProperty('getElementById')",
            "Document.prototype.hasOwnProperty('createElement') && !Node.prototype.hasOwnProperty('createElement')",
            "Node.prototype.hasOwnProperty('appendChild') && !Document.prototype.hasOwnProperty('appendChild')",
            "typeof txt.getAttribute === 'undefined' && typeof document.getAttribute === 'undefined'",
            "typeof txt.querySelector === 'undefined' && typeof dt.querySelector === 'undefined'",
            "typeof el.createElement === 'undefined' && typeof el.getElementById === 'undefined'",
            "typeof txt.remove === 'function' && typeof el.remove === 'function' && typeof dt.remove === 'function'",
            "typeof document.remove === 'undefined'",
        ] {
            yes(&mut c, s);
        }
        // An element outside the HTML namespace is an Element, not an HTMLElement.
        {
            let mut d = f.doc.borrow_mut();
            let svg = d.create_element_in("svg", lode_dom::Namespace::Svg, vec![]);
            d.append_child(f.body, svg).unwrap();
        }
        c.eval("var svg = document.getElementById('app').nextSibling.nextSibling;")
            .unwrap();
        yes(
            &mut c,
            "svg.nodeName === 'svg' && svg instanceof Element && !(svg instanceof HTMLElement)",
        );
    });
}

#[test]
fn document_requires_new_and_abstract_constructors_are_illegal() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        for name in [
            "Node",
            "CharacterData",
            "Element",
            "HTMLElement",
            "DocumentType",
            "HTMLCollection",
            "NodeList",
        ] {
            for call in [format!("new {name}()"), format!("{name}()")] {
                let probe = format!(
                    "(function () {{ try {{ {call}; }} catch (e) {{ \
                     return (e instanceof TypeError) + ':' + e.message; }} return 'no error'; }})()"
                );
                is(&mut c, &probe, "true:Illegal constructor");
            }
        }
        yes(
            &mut c,
            "new Document() instanceof Document && new Document().documentElement === null",
        );
        yes(
            &mut c,
            "(() => { try { Document(); } catch(e) { return e instanceof TypeError; } return false; })()",
        );
        // The thrown error reads naturally at the top level too.
        let m = thrown(&mut c, "new Node()");
        assert!(m.contains("Illegal constructor"), "{m}");
        // Interface objects are properties of the global object, writable and not enumerable.
        yes(
            &mut c,
            "Object.getOwnPropertyDescriptor(globalThis, 'Node').writable === true",
        );
        yes(
            &mut c,
            "Object.getOwnPropertyDescriptor(globalThis, 'Node').enumerable === false",
        );
    });
}

#[test]
fn node_constants() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        for (name, v) in [
            ("ELEMENT_NODE", 1.0),
            ("ATTRIBUTE_NODE", 2.0),
            ("TEXT_NODE", 3.0),
            ("CDATA_SECTION_NODE", 4.0),
            ("PROCESSING_INSTRUCTION_NODE", 7.0),
            ("COMMENT_NODE", 8.0),
            ("DOCUMENT_NODE", 9.0),
            ("DOCUMENT_TYPE_NODE", 10.0),
            ("DOCUMENT_FRAGMENT_NODE", 11.0),
            ("NOTATION_NODE", 12.0),
        ] {
            num(&mut c, &format!("Node.{name}"), v);
            num(&mut c, &format!("Node.prototype.{name}"), v);
            num(&mut c, &format!("document.getElementById('a').{name}"), v);
        }
        // Read-only: sloppy-mode assignment is ignored.
        num(&mut c, "Node.ELEMENT_NODE = 5; Node.ELEMENT_NODE", 1.0);
        yes(
            &mut c,
            "document.getElementById('a').nodeType === Node.ELEMENT_NODE \
             && document.nodeType === Node.DOCUMENT_NODE",
        );
    });
}

#[test]
fn window_self_and_global_this_are_one_object() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        for s in [
            "window === globalThis",
            "self === window",
            "window.window === window && window.self === self",
            "window.document === document",
            "window.Node === Node && window.DOMException === DOMException",
            "typeof window.eval === 'function'",
            "(function () { return this; })() === window",
        ] {
            yes(&mut c, s);
        }
        // `window` is read-only, `self` is replaceable (WebIDL [Replaceable]).
        yes(&mut c, "window = 1; window === globalThis");
        yes(
            &mut c,
            "var keep = self; self = 5; var ok = self === 5; self = keep; ok",
        );
        // Variables are visible on `window`.
        num(&mut c, "var marker = 7; window.marker", 7.0);
    });
}

#[test]
fn window_works_with_the_event_loop() {
    big_stack(|| {
        let f = fixture();
        let mut l = EventLoop::new(Limits::default(), LoopLimits::default());
        l.js_mut().attach_document(f.doc.clone()).unwrap();
        l.queue_script(
            "window.setTimeout(function () { \
               var p = document.createElement('p'); p.textContent = 'late'; \
               document.getElementById('app').appendChild(p); }, 5);",
        )
        .unwrap();
        l.run_until(4);
        assert_eq!(f.doc.borrow().children(f.app).count(), 3);
        l.run_until(5);
        let d = f.doc.borrow();
        assert_eq!(d.children(f.app).count(), 4);
        let last = d.node(f.app).last_child().unwrap();
        assert_eq!(d.text_content(last), "late");
    });
}

#[test]
fn dom_exception() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        for s in [
            "var e = new DOMException('boom', 'NotFoundError'); e.name === 'NotFoundError'",
            "e.message === 'boom' && e.code === 8",
            "e instanceof DOMException && e instanceof Error && e instanceof Object",
            "Object.getPrototypeOf(DOMException.prototype) === Error.prototype",
            "Object.getPrototypeOf(DOMException) === Error",
            "String(e) === 'NotFoundError: boom'",
            "DOMException.NOT_FOUND_ERR === 8 && e.NOT_FOUND_ERR === 8",
            "DOMException.HIERARCHY_REQUEST_ERR === 3 && DOMException.INVALID_STATE_ERR === 11",
            "DOMException.SYNTAX_ERR === 12 && DOMException.INVALID_CHARACTER_ERR === 5",
            "DOMException.QUOTA_EXCEEDED_ERR === 22",
            // Defaults and names without a legacy code.
            "var d = new DOMException(); d.name === 'Error' && d.message === '' && d.code === 0",
            "new DOMException('m', 'SomethingElse').code === 0",
            "new DOMException(undefined, 'AbortError').code === 20",
            "new DOMException(5).message === '5'",
            // Subclassing works (the receiver is the new target).
            "class MyErr extends DOMException {}; var m = new MyErr('x', 'SyntaxError'); \
             m instanceof MyErr && m instanceof DOMException && m.code === 12",
            "typeof DOMException.prototype.constructor === 'function'",
        ] {
            yes(&mut c, s);
        }
        // Without `new`, and on the wrong receiver, it is a TypeError.
        for src in [
            "DOMException('x')",
            "Object.getOwnPropertyDescriptor(DOMException.prototype, 'name').get.call({})",
            "Object.getOwnPropertyDescriptor(DOMException.prototype, 'code').get.call(5)",
        ] {
            let probe = format!(
                "(function () {{ try {{ {src}; }} catch (e) {{ return e instanceof TypeError; }} return false; }})()"
            );
            yes(&mut c, &probe);
        }
        // The text of an uncaught DOMException names it.
        let m = thrown(&mut c, "throw new DOMException('boom', 'NotFoundError')");
        assert_eq!(m, "NotFoundError: boom");
        let m = thrown(&mut c, "document.getElementById('a').appendChild(document)");
        assert!(m.starts_with("HierarchyRequestError: "), "{m}");
    });
}

#[test]
fn lookup_returns_the_same_objects() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        for s in [
            "document.getElementById('a') === document.querySelector('#a')",
            "document.querySelector('#a') === document.querySelector('p')",
            "document.querySelectorAll('.x')[0] === document.getElementById('a')",
            "document.querySelectorAll('.x').item(1) === document.getElementById('c')",
            "document.getElementsByTagName('p')[0] === document.getElementById('a')",
            "document.getElementsByTagName('p').item(1) === document.getElementById('c')",
            "document.getElementsByClassName('y')[0] === document.getElementById('c')",
            "document.getElementById('app').querySelector('#b') === document.getElementById('b')",
            "document.getElementById('b').parentNode === document.querySelector('p')",
            "document.querySelector('html') === document.documentElement",
            "document.querySelector('nothing') === null",
            "document.getElementById('app').querySelector('#app') === null",
            "document.getElementById('a').getElementsByTagName('b')[0] === document.getElementById('b')",
        ] {
            yes(&mut c, s);
        }
    });
}

#[test]
fn a_live_list_is_read_backwards_and_in_any_order() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var all = document.getElementsByTagName('*'); var want = [...all]; var n = all.length;
             function same() { return all.length === want.length && want.every((e, i) => all[i] === e); }",
        )
        .unwrap();
        for s in [
            "(() => { for (let i = n; i--;) if (all[i] !== want[i]) return false; return same(); })()",
            "[9, 2, 7, 1, 8, 0, 5, 3, 3, 9, 10, 0].every(i => all[i] === want[i])",
            // The tree changes after steps back.
            "(() => { const e = document.createElement('hr'); want[4].before(e); want.splice(4, 0, e);
                for (let i = want.length; i--;) if (all[i] !== want[i]) return false; return same(); })()",
            "(() => { for (let i = want.length; i-- > 5;) { if (all[i] !== want[i]) return false;
                want[i].remove(); want = want.filter(e => e.isConnected); i = want.length; if (i < 6) break; }
                return same(); })()",
        ] {
            yes(&mut c, s);
        }
    });
}

#[test]
fn live_html_collection() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var app = document.getElementById('app'); var ps = document.getElementsByTagName('p'); \
             var xs = document.getElementsByClassName('x');",
        )
        .unwrap();
        for s in [
            "ps instanceof HTMLCollection && typeof ps === 'object'",
            "Object.getPrototypeOf(ps) === HTMLCollection.prototype",
            "ps.length === 2 && xs.length === 3",
            "ps[0] === document.getElementById('a') && ps[1] === document.getElementById('c')",
            "ps[0] === ps[0] && ps.item(0) === ps[0]",
            "ps[2] === undefined && ps.item(2) === null && ps[99] === undefined",
            "ps.item(-1) === null && ps.item('1') === ps[1] && ps.item(1.9) === ps[1]",
            "0 in ps && 1 in ps && !(2 in ps) && 'length' in ps && 'item' in ps",
            "ps['x'] === undefined && ps[-1] === undefined && ps['1.5'] === undefined",
            "typeof ps.item === 'function' && HTMLCollection.prototype.hasOwnProperty('item')",
            "Object.getOwnPropertyDescriptor(HTMLCollection.prototype, 'length').get !== undefined",
            "Array.from(ps).length === 2 && [...ps][1] === ps[1]",
            "(function () { var n = 0; for (var e of ps) { n += e.nodeType; } return n; })() === 2",
            "Array.prototype.map.call(xs, function (e) { return e.getAttribute('id'); }).join() === 'a,c,l2'",
            "document.getElementsByTagName('*').length === 10",
            "document.getElementsByTagName('P').length === 2",
            "app.getElementsByTagName('li').length === 3",
            "document.getElementById('a').getElementsByTagName('p').length === 0",
            "document.getElementsByClassName('x y').length === 1",
            "document.getElementsByClassName('  y   x ').length === 1",
            "document.getElementsByClassName('').length === 0",
            "document.getElementsByClassName(' \\t').length === 0",
            "document.getElementsByClassName('nope').length === 0",
            "document.getElementsByClassName('x') !== document.getElementsByClassName('x')",
        ] {
            yes(&mut c, s);
        }
        // It follows the document: appending, class changes, removing.
        c.eval("var np = document.createElement('p'); app.appendChild(np);")
            .unwrap();
        for s in [
            "ps.length === 3 && ps[2] === np",
            "xs.length === 3",
            "np.setAttribute('class', 'x'); xs.length === 4 && xs[3] === np",
            "np.removeAttribute('class'); xs.length === 3",
            "np.remove(); ps.length === 2 && ps[2] === undefined",
            // A collection of a detached subtree.
            "var d = document.createElement('div'); var ds = d.getElementsByTagName('i'); \
             ds.length === 0 && d.appendChild(document.createElement('i')) && ds.length === 1",
            // Scoped to its root, and not including it.
            "var bs = document.getElementById('a').getElementsByTagName('*'); bs.length === 1 \
             && bs[0] === document.getElementById('b')",
            "document.getElementById('b').remove(); bs.length === 0",
        ] {
            yes(&mut c, s);
        }
        // Wrong receivers.
        for src in [
            "HTMLCollection.prototype.item.call({}, 0)",
            "HTMLCollection.prototype.item.call(document, 0)",
            "Object.getOwnPropertyDescriptor(HTMLCollection.prototype, 'length').get.call(undefined)",
            "HTMLCollection.prototype.length",
            "ps.item()",
            "document.getElementsByTagName()",
        ] {
            let probe = format!(
                "(function () {{ try {{ {src}; }} catch (e) {{ return e instanceof TypeError; }} return false; }})()"
            );
            yes(&mut c, &probe);
        }
    });
}

#[test]
fn html_collection_in_non_html_namespaces_is_case_sensitive() {
    big_stack(|| {
        let f = fixture();
        {
            let mut d = f.doc.borrow_mut();
            let svg = d.create_element_in("clipPath", lode_dom::Namespace::Svg, vec![]);
            d.append_child(f.body, svg).unwrap();
        }
        let mut c = ctx_with(&f);
        num(
            &mut c,
            "document.getElementsByTagName('clipPath').length",
            1.0,
        );
        num(
            &mut c,
            "document.getElementsByTagName('clippath').length",
            0.0,
        );
        num(&mut c, "document.getElementsByTagName('DIV').length", 1.0);
    });
}

#[test]
fn static_node_list() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var app = document.getElementById('app'); var all = document.querySelectorAll('p'); \
             var lis = document.querySelectorAll('li');",
        )
        .unwrap();
        for s in [
            "all instanceof NodeList && Object.getPrototypeOf(all) === NodeList.prototype",
            "all.length === 2 && lis.length === 3",
            "all[0] === document.getElementById('a') && all.item(1) === all[1]",
            "all[2] === undefined && all.item(2) === null && !(5 in all) && 0 in all",
            "typeof all.forEach === 'function' && all.forEach.length === 1",
            "Array.from(lis).length === 3 && [...lis].map(function (e) { return e.getAttribute('id'); }).join() === 'l1,l2,l3'",
            "(function () { var ids = []; for (var e of lis) ids.push(e.getAttribute('id')); return ids.join(); })() === 'l1,l2,l3'",
            "(function () { var ids = []; for (var e of lis.values()) ids.push(e.getAttribute('id')); return ids.join(); })() === 'l1,l2,l3'",
            "(function () { var out = []; lis.forEach(function (e, i, list) { out.push(i + ':' + (list === lis) + ':' + e.getAttribute('id')); }); return out.join(); })() === '0:true:l1,1:true:l2,2:true:l3'",
            "(function () { var t = { n: 0 }; lis.forEach(function () { this.n++; }, t); return t.n; })() === 3",
            "document.querySelectorAll('nothing').length === 0",
            "document.querySelectorAll('nothing') !== document.querySelectorAll('nothing')",
            "app.querySelectorAll('p, li').length === 5",
            // Results are in document order, each node once even when several selectors match.
            "app.querySelectorAll('li, .x, li.x').length === 5",
            "[].map.call(app.querySelectorAll('li, .x'), function (e) { return e.getAttribute('id'); }).join() === 'a,c,l1,l2,l3'",
        ] {
            yes(&mut c, s);
        }
        // Static: later changes do not show.
        c.eval("var np = document.createElement('p'); app.appendChild(np);")
            .unwrap();
        for s in [
            "all.length === 2 && document.querySelectorAll('p').length === 3",
            "all[2] === undefined",
            "np.remove(); all[0].remove(); all.length === 2 && all[0].parentNode === null",
            // The removed element is still reachable through the list, and is the same object.
            "all[0] === all[0] && all[0].nodeName === 'P' && all[0].getAttribute('id') === 'a'",
        ] {
            yes(&mut c, s);
        }
        for src in [
            "all.forEach()",
            "all.forEach(5)",
            "NodeList.prototype.forEach.call({}, function () {})",
            "NodeList.prototype.item.call(5, 0)",
        ] {
            let probe = format!(
                "(function () {{ try {{ {src}; }} catch (e) {{ return e instanceof TypeError; }} return false; }})()"
            );
            yes(&mut c, &probe);
        }
        // A callback that throws stops the iteration and the error reaches the caller.
        let m = thrown(
            &mut c,
            "lis.forEach(function () { throw new RangeError('stop'); })",
        );
        assert!(m.contains("stop"), "{m}");
    });
}

#[test]
fn selectors() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        let ids = |c: &mut JsContext, sel: &str| -> String {
            let src = format!(
                "[].map.call(document.querySelectorAll({sel:?}), function (e) {{ return e.getAttribute('id') || e.nodeName; }}).join()"
            );
            match c.eval(&src) {
                Ok(Value::String(s)) => s,
                other => panic!("{sel}: {other:?}"),
            }
        };
        for (sel, want) in [
            ("p", "a,c"),
            ("#app > p", "a,c"),
            ("#app > p.x + p", "c"),
            ("#app > p ~ ul", "list"),
            ("#app li", "l1,l2,l3"),
            ("ul > li:nth-child(2)", "l2"),
            ("li:nth-child(odd)", "l1,l3"),
            ("li:nth-child(2n+1)", "l1,l3"),
            ("li:nth-last-child(1)", "l3"),
            ("li:first-child, li:last-child", "l1,l3"),
            ("li:not(.x)", "l1,l3"),
            ("li:not(.x):not(:first-child)", "l3"),
            ("p:not(.y)", "a"),
            (":not(p, li, ul, b)", "HTML,BODY,app"),
            ("[id^=l]", "list,l1,l2,l3"),
            ("[id$='3']", "l3"),
            ("[id*=i]", "list"),
            ("[class]", "app,a,c,l2"),
            ("[class~=wide]", "app"),
            ("[class='x y']", "c"),
            ("[ID=A i]", "a"),
            ("[id=a]", "a"),
            ("p.x.y", "c"),
            ("div#app.box.wide", "app"),
            ("body > *", "app"),
            (":root", "HTML"),
            ("html body div > p b", "b"),
            (":is(p, ul) > :is(b, li)", "b,l1,l2,l3"),
            (":where(#a, #c)", "a,c"),
            ("div:has(> ul)", "app"),
            ("p:has(b)", "a"),
            ("li:nth-of-type(3)", "l3"),
            ("li:only-child", ""),
        ] {
            assert_eq!(ids(&mut c, sel), want, "{sel}");
        }
        // querySelector takes the first match in document order.
        is(
            &mut c,
            "document.querySelector('li').getAttribute('id')",
            "l1",
        );
        is(
            &mut c,
            "document.querySelector('p, li').getAttribute('id')",
            "a",
        );
        is(
            &mut c,
            "document.querySelector('.x:not(p)').getAttribute('id')",
            "l2",
        );
        // A pseudo-element selects nothing, and does not make the rest invalid.
        num(&mut c, "document.querySelectorAll('p::before').length", 0.0);
        num(
            &mut c,
            "document.querySelectorAll('p::before, li').length",
            3.0,
        );
    });
}

#[test]
fn selectors_on_elements_use_the_whole_tree() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var ul = document.getElementById('list'); var app = document.getElementById('app');",
        )
        .unwrap();
        for s in [
            "ul.querySelectorAll('li').length === 3",
            "ul.querySelectorAll('#app li').length === 3",
            "ul.querySelectorAll('body li').length === 3",
            "ul.querySelectorAll('p li').length === 0",
            "ul.querySelector('ul') === null",
            "ul.querySelector('#list') === null",
            "ul.querySelector(':scope > li') === document.getElementById('l1')",
            "ul.querySelectorAll(':scope > li').length === 3",
            "app.querySelectorAll(':scope > li').length === 0",
            "app.querySelectorAll(':scope > p').length === 2",
            "app.querySelectorAll(':scope li').length === 3",
            "app.querySelectorAll(':scope').length === 0",
            "document.querySelectorAll(':scope').length === 1 && document.querySelector(':scope') === document.documentElement",
            "ul.querySelector('li:nth-child(2)') === document.getElementById('l2')",
            "ul.querySelector('div > ul > li') === document.getElementById('l1')",
            "document.getElementById('a').querySelector('b') === document.getElementById('b')",
            "document.getElementById('b').querySelector('*') === null",
            "document.getElementById('b').querySelectorAll('*').length === 0",
        ] {
            yes(&mut c, s);
        }
        // A detached tree: positions are among its own siblings; `:root` needs the document.
        for s in [
            "var d = document.createElement('div'); var i1 = document.createElement('i'); \
             var i2 = document.createElement('i'); d.appendChild(i1); d.appendChild(i2); \
             d.querySelectorAll('i').length === 2",
            "d.querySelector('i:first-child') === i1 && d.querySelector('i:last-child') === i2",
            "d.querySelector('i:nth-child(2)') === i2 && d.querySelector('div > i + i') === i2",
            "d.querySelector(':root i') === null",
            "d.querySelector(':scope > i') === i1",
            "d.querySelectorAll('i:empty').length === 2 && !d.matches(':empty')",
            "i1.textContent = ' '; d.querySelector('i:empty') === i2",
            "i1.textContent = ''; i1.matches(':empty')",
            // Moving it into the document changes the answer to the live one.
            "app.appendChild(d); document.querySelectorAll('#app > div > i').length === 2",
            "document.querySelector('div i:first-child') === i1",
        ] {
            yes(&mut c, s);
        }
        // Interaction state comes from the document.
        num(&mut c, "document.querySelectorAll('p:hover').length", 0.0);
        f.doc.borrow_mut().set_hover(Some(f.a));
        num(&mut c, "document.querySelectorAll('p:hover').length", 1.0);
        yes(
            &mut c,
            "document.querySelector(':hover') === document.documentElement",
        );
        f.doc.borrow_mut().set_hover(None);
    });
}

#[test]
fn invalid_selectors_are_syntax_errors() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        for sel in [
            "''",
            "'  '",
            "'p >'",
            "'> p'",
            "'p,'",
            "',p'",
            "'!!'",
            "'p:nope'",
            "':hover-ish'",
            "'a|b'",
            "'[a|b]'",
            "'['",
            "'[a=]'",
            "'p::nope'",
            "'#'",
            "'.'",
            "'1p'",
            "'p q:'",
            "'p:nth-child('",
            "'p:nth-child(x)'",
            "'li:nth-child(2n+)'",
            "':not()'",
            "':not(p,)'",
            "':empty()'",
            "'@media'",
            "'{}'",
            "'p { }'",
        ] {
            for call in ["querySelector", "querySelectorAll"] {
                dom_error(
                    &mut c,
                    &format!("document.{call}({sel})"),
                    "SyntaxError",
                    12,
                );
                dom_error(
                    &mut c,
                    &format!("document.getElementById('a').{call}({sel})"),
                    "SyntaxError",
                    12,
                );
            }
        }
        // The message names the selector.
        let m = thrown(&mut c, "document.querySelector('p >')");
        assert!(m.starts_with("SyntaxError: "), "{m}");
        assert!(
            m.contains("'p >'") && m.contains("not a valid selector"),
            "{m}"
        );
        // Limits of the selector parser and ours: too many compounds, too long, too deep.
        dom_error(
            &mut c,
            "document.querySelector('a '.repeat(300) + 'b')",
            "SyntaxError",
            12,
        );
        dom_error(
            &mut c,
            "document.querySelector('a,'.repeat(40000) + 'b')",
            "SyntaxError",
            12,
        );
        dom_error(
            &mut c,
            "document.querySelector(':not('.repeat(20) + 'a' + ')'.repeat(20))",
            "SyntaxError",
            12,
        );
        // A missing argument is a TypeError, not a DOMException.
        let probe = "(function () { try { document.querySelector(); } catch (e) { \
                     return (e instanceof TypeError) + ':' + (e instanceof DOMException); } })()";
        is(&mut c, probe, "true:false");
        // Namespace wildcards parse; namespace prefixes on attributes stay unsupported.
        yes(
            &mut c,
            "document.querySelector('*|*') === document.documentElement",
        );
        yes(&mut c, "document.querySelectorAll('*|*').length > 1");
        // A selector that parses is not affected by the errors before it.
        num(&mut c, "document.querySelectorAll('p').length", 2.0);
        // Arguments are converted like WebIDL strings.
        yes(
            &mut c,
            "document.querySelector({ toString: function () { return '#a'; } }) === document.getElementById('a')",
        );
        num(&mut c, "document.querySelectorAll(undefined).length", 0.0);
    });
}

#[test]
fn template_contents_are_not_searched() {
    big_stack(|| {
        let f = fixture();
        {
            let mut d = f.doc.borrow_mut();
            let t = d.create_element("template", vec![Attribute::new("id", "t")]);
            let contents = d.create_template_contents();
            d.append_child(t, contents).unwrap();
            let inner = d.create_element("span", vec![Attribute::new("class", "in")]);
            d.append_child(contents, inner).unwrap();
            d.append_child(f.body, t).unwrap();
        }
        let mut c = ctx_with(&f);
        num(&mut c, "document.querySelectorAll('span').length", 0.0);
        num(&mut c, "document.getElementsByTagName('span').length", 0.0);
        num(&mut c, "document.getElementsByClassName('in').length", 0.0);
        num(&mut c, "document.getElementsByTagName('*').length", 11.0);
        yes(
            &mut c,
            "document.getElementById('t').querySelector('*') === null",
        );
    });
}

#[test]
fn creation() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        for s in [
            "var p = document.createElement('p'); p instanceof HTMLElement && p.nodeName === 'P'",
            "p.nodeType === 1 && p.parentNode === null && p.firstChild === null && p.nextSibling === null",
            "document.createElement('DiV').nodeName === 'DIV'",
            "document.createElement('MyElement').nodeName === 'MYELEMENT'",
            "document.createElement('a:b').nodeName === 'A:B'",
            "document.createElement('h1').nodeName === 'H1' && document.createElement('x-y.z_1').nodeName === 'X-Y.Z_1'",
            "document.createElement('\\u00e9l').nodeName.length === 2",
            "var t = document.createTextNode('hi'); t instanceof Text && t.nodeType === 3 && t.textContent === 'hi' && t.nodeName === '#text'",
            "document.createTextNode(5).textContent === '5' && document.createTextNode(null).textContent === 'null'",
            "document.createTextNode('').textContent === ''",
            // The DOM forbids only what would end a name in markup.
            r#"['a"b', 'a=', 'a<b', '\u0301a', '_a', ':a'].every(n => document.createElement(n).localName === n)"#,
            "var cm = document.createComment('note'); cm instanceof Comment && cm.nodeType === 8 && cm.textContent === 'note'",
            // Two calls, two nodes; a node is its own wrapper.
            "document.createElement('p') !== document.createElement('p') && p === p",
            "document.getElementById('x') === null && (p.setAttribute('id', 'x'), document.getElementById('x') === null)",
        ] {
            yes(&mut c, s);
        }
        for bad in [
            "''",
            "' '",
            "'a b'",
            "'1a'",
            "'-a'",
            "'.a'",
            "'a>'",
            "'<a>'",
            "'a/b'",
            "'a\\u0000'",
            "'a\\n'",
        ] {
            dom_error(
                &mut c,
                &format!("document.createElement({bad})"),
                "InvalidCharacterError",
                5,
            );
        }
        dom_error(
            &mut c,
            "document.createElement('a'.repeat(5000))",
            "InvalidCharacterError",
            5,
        );
        // Missing argument, wrong receiver.
        for src in [
            "document.createElement()",
            "document.createTextNode()",
            "document.createComment()",
            "Document.prototype.createElement.call({}, 'p')",
            "Document.prototype.createElement.call(document.getElementById('a'), 'p')",
        ] {
            let probe = format!(
                "(function () {{ try {{ {src}; }} catch (e) {{ return e instanceof TypeError; }} return false; }})()"
            );
            yes(&mut c, &probe);
        }
        // Creating logs nothing: the nodes are detached.
        f.doc.borrow_mut().enable_mutation_log();
        c.eval("document.createElement('p'); document.createTextNode('x'); document.createComment('y');")
            .unwrap();
        assert!(!f.doc.borrow().has_pending_mutations());
    });
}

#[test]
fn append_child_and_friends() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var body = document.getElementById('app').parentNode; var app = document.getElementById('app'); \
             var a = document.getElementById('a'); var b = document.getElementById('b'); \
             var cc = document.getElementById('c'); var ul = document.getElementById('list'); \
             var l1 = document.getElementById('l1'); var l2 = document.getElementById('l2'); \
             var l3 = document.getElementById('l3');",
        )
        .unwrap();
        let order = |c: &mut JsContext, parent: &str| -> String {
            let mut src = String::from("(function(){ var out = []; var n = ");
            src.push_str(parent);
            src.push_str(".firstChild; while (n) { out.push(n.nodeType === 1 ? n.getAttribute('id') || n.nodeName : n.nodeName); n = n.nextSibling; } return out.join(); })()");
            match c.eval(&src) {
                Ok(Value::String(s)) => s,
                other => panic!("{parent}: {other:?}"),
            }
        };
        // appendChild: returns the argument, appends, moves.
        yes(
            &mut c,
            "var n = document.createElement('i'); ul.appendChild(n) === n",
        );
        assert_eq!(order(&mut c, "ul"), "l1,l2,l3,I");
        yes(&mut c, "n.parentNode === ul");
        yes(&mut c, "ul.appendChild(l1) === l1");
        assert_eq!(order(&mut c, "ul"), "l2,l3,I,l1", "moving detaches first");
        yes(&mut c, "ul.appendChild(l1) === l1");
        assert_eq!(
            order(&mut c, "ul"),
            "l2,l3,I,l1",
            "appending the last child again"
        );
        yes(&mut c, "ul.insertBefore(l1, l2) === l1");
        assert_eq!(order(&mut c, "ul"), "l1,l2,l3,I");
        // insertBefore: a reference, null, the node itself, a moved node from elsewhere.
        yes(&mut c, "ul.insertBefore(n, null) === n");
        assert_eq!(order(&mut c, "ul"), "l1,l2,l3,I");
        yes(&mut c, "ul.insertBefore(n, n) === n");
        assert_eq!(
            order(&mut c, "ul"),
            "l1,l2,l3,I",
            "before itself changes nothing"
        );
        yes(&mut c, "ul.insertBefore(n, l2) === n");
        assert_eq!(order(&mut c, "ul"), "l1,I,l2,l3");
        yes(
            &mut c,
            "ul.insertBefore(b, undefined) === b && b.parentNode === ul",
        );
        assert_eq!(order(&mut c, "ul"), "l1,I,l2,l3,b");
        assert_eq!(order(&mut c, "a"), "#text", "the old parent lost it");
        // Text, comment and doctype-free children.
        yes(
            &mut c,
            "var tx = document.createTextNode('t'); a.appendChild(tx) === tx && a.firstChild.nextSibling === tx",
        );
        yes(
            &mut c,
            "var cm = document.createComment('c'); a.insertBefore(cm, a.firstChild) === cm && a.firstChild === cm",
        );
        assert_eq!(order(&mut c, "a"), "#comment,#text,#text");
        // removeChild.
        yes(
            &mut c,
            "ul.removeChild(b) === b && b.parentNode === null && b.nextSibling === null",
        );
        assert_eq!(order(&mut c, "ul"), "l1,I,l2,l3");
        yes(&mut c, "a.removeChild(tx) === tx && tx.parentNode === null");
        // A removed node can be inserted again and keeps its own subtree.
        yes(
            &mut c,
            "a.appendChild(b) === b && b.textContent === 'bold' && b.parentNode === a",
        );
        // replaceChild: returns the old child, which is detached; the new one takes its place.
        yes(
            &mut c,
            "var r = document.createElement('r'); ul.replaceChild(r, n) === n",
        );
        assert_eq!(order(&mut c, "ul"), "l1,R,l2,l3");
        yes(&mut c, "n.parentNode === null && r.parentNode === ul");
        yes(&mut c, "ul.replaceChild(l3, l1) === l1");
        assert_eq!(order(&mut c, "ul"), "l3,R,l2");
        yes(&mut c, "ul.replaceChild(l2, l2) === l2");
        assert_eq!(order(&mut c, "ul"), "l3,R,l2", "a node replaces itself");
        // The node replaced by its own next sibling.
        c.eval("ul.appendChild(l1); ul.appendChild(r);").unwrap();
        let before = order(&mut c, "ul");
        yes(
            &mut c,
            "var first = ul.firstChild; var second = first.nextSibling; ul.replaceChild(second, first) === first",
        );
        let after = order(&mut c, "ul");
        let mut want: Vec<&str> = before.split(',').collect();
        want.remove(0);
        assert_eq!(after, want.join(","), "{before} -> {after}");
        // remove(): on an element, a text node, a comment; without a parent it does nothing.
        yes(
            &mut c,
            "var rm = document.createElement('p'); rm.remove() === undefined && rm.parentNode === null",
        );
        yes(
            &mut c,
            "ul.appendChild(rm); rm.remove(); rm.parentNode === null && rm.nextSibling === null",
        );
        yes(&mut c, "cm.remove(); cm.parentNode === null");
        yes(
            &mut c,
            "var t2 = document.createTextNode('z'); a.appendChild(t2); t2.remove(); t2.parentNode === null",
        );
        yes(
            &mut c,
            "document.firstChild.remove(); document.firstChild === document.documentElement",
        );
    });
}

#[test]
fn mutation_errors() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var body = document.getElementById('app').parentNode; var app = document.getElementById('app'); \
             var a = document.getElementById('a'); var b = document.getElementById('b'); \
             var cc = document.getElementById('c'); var ul = document.getElementById('list'); \
             var html = document.documentElement; var dt = document.firstChild; \
             var tx = a.firstChild; var com = app.nextSibling;",
        )
        .unwrap();
        let hr = |c: &mut JsContext, src: &str| dom_error(c, src, "HierarchyRequestError", 3);
        let nf = |c: &mut JsContext, src: &str| dom_error(c, src, "NotFoundError", 8);
        let tree_before = f.doc.borrow().clone().text_content(f.body);
        // Cycles: an ancestor, the parent itself, a deep ancestor.
        hr(&mut c, "b.appendChild(a)");
        hr(&mut c, "a.appendChild(a)");
        hr(&mut c, "b.appendChild(app)");
        hr(&mut c, "b.insertBefore(app, null)");
        hr(&mut c, "a.replaceChild(app, b)");
        hr(&mut c, "a.replaceChild(a, b)");
        hr(&mut c, "body.appendChild(html)");
        // Inserting a document.
        hr(&mut c, "body.appendChild(document)");
        hr(&mut c, "document.appendChild(document)");
        hr(&mut c, "a.replaceChild(document, b)");
        // Parents that cannot have children.
        hr(&mut c, "tx.appendChild(document.createElement('i'))");
        hr(&mut c, "com.appendChild(document.createElement('i'))");
        hr(&mut c, "dt.appendChild(document.createElement('i'))");
        hr(&mut c, "tx.insertBefore(document.createElement('i'), null)");
        hr(&mut c, "tx.replaceChild(document.createElement('i'), b)");
        // The document: a second element, text, a doctype out of place.
        hr(
            &mut c,
            "document.appendChild(document.createElement('html'))",
        );
        hr(
            &mut c,
            "document.insertBefore(document.createElement('html'), html)",
        );
        hr(
            &mut c,
            "document.insertBefore(document.createElement('html'), dt)",
        );
        hr(&mut c, "document.appendChild(document.createTextNode('x'))");
        hr(
            &mut c,
            "document.insertBefore(document.createTextNode('x'), html)",
        );
        hr(
            &mut c,
            "document.replaceChild(document.createTextNode('x'), html)",
        );
        hr(&mut c, "body.appendChild(dt)");
        hr(&mut c, "a.insertBefore(dt, b)");
        hr(&mut c, "document.appendChild(dt)");
        hr(
            &mut c,
            "document.replaceChild(document.createElement('div'), dt)",
        );
        // A comment under the document is fine; `body` still holds one element.
        yes(
            &mut c,
            "document.appendChild(document.createComment('x')) !== null",
        );
        // Wrong reference or old child.
        nf(&mut c, "a.insertBefore(document.createElement('i'), cc)");
        nf(
            &mut c,
            "a.insertBefore(document.createElement('i'), document.createElement('q'))",
        );
        nf(&mut c, "a.insertBefore(document.createElement('i'), a)");
        nf(&mut c, "a.removeChild(cc)");
        nf(&mut c, "a.removeChild(app)");
        nf(&mut c, "a.removeChild(document.createElement('q'))");
        nf(&mut c, "a.replaceChild(document.createElement('i'), cc)");
        nf(
            &mut c,
            "a.replaceChild(document.createElement('i'), document.createElement('q'))",
        );
        nf(&mut c, "document.removeChild(a)");
        // Argument types are TypeErrors.
        for src in [
            "a.appendChild()",
            "a.appendChild(null)",
            "a.appendChild('text')",
            "a.appendChild({})",
            "a.appendChild(a.getElementsByTagName('b'))",
            "a.insertBefore(b)",
            "a.insertBefore('x', null)",
            "a.insertBefore(document.createElement('i'), 'x')",
            "a.removeChild()",
            "a.removeChild(null)",
            "a.replaceChild(b)",
            "a.replaceChild(b, null)",
            "a.replaceChild(null, b)",
            "Node.prototype.appendChild.call({}, b)",
            "Node.prototype.removeChild.call(5, b)",
        ] {
            let probe = format!(
                "(function () {{ try {{ {src}; }} catch (e) {{ return (e instanceof TypeError) + ':' + (e instanceof DOMException); }} return 'no error'; }})()"
            );
            is(&mut c, &probe, "true:false");
        }
        // Nothing above changed the tree.
        assert_eq!(f.doc.borrow().text_content(f.body), tree_before);
        yes(
            &mut c,
            "b.parentNode === a && a.parentNode === app && app.parentNode === body",
        );
        yes(
            &mut c,
            "document.documentElement === html && html.parentNode === document",
        );
        // The document's own rules still allow legal edits: swap the document element.
        yes(
            &mut c,
            "var h2 = document.createElement('html'); document.replaceChild(h2, html) === html && document.documentElement === h2",
        );
        yes(&mut c, "html.parentNode === null");
        hr(&mut c, "document.appendChild(html)");
        yes(
            &mut c,
            "document.removeChild(h2) === h2 && document.documentElement === null",
        );
        yes(
            &mut c,
            "document.appendChild(html) === html && document.documentElement === html",
        );
        // An element before the doctype is refused, a doctype before the element is allowed.
        yes(
            &mut c,
            "document.removeChild(dt) === dt && document.insertBefore(dt, document.firstChild) === dt",
        );
        hr(&mut c, "document.insertBefore(dt, null)");
        yes(&mut c, "document.firstChild === dt");
        // Errors come from the DOM, not from Rust panics: a stale node is an InvalidStateError.
        let _ = (f.app, f.a, f.b, f.c);
    });
}

#[test]
fn text_content_setter() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var a = document.getElementById('a'); var b = document.getElementById('b'); \
             var tx = a.firstChild; var com = document.getElementById('app').nextSibling;",
        )
        .unwrap();
        for s in [
            "a.textContent = 'new'; a.textContent === 'new'",
            "a.firstChild.nodeType === 3 && a.firstChild.nextSibling === null && a.firstChild !== tx",
            // The old children are detached, not destroyed.
            "tx.parentNode === null && b.parentNode === null && b.textContent === 'bold'",
            "a.textContent = ''; a.firstChild === null && a.textContent === ''",
            "a.textContent = 'x'; a.textContent = null; a.firstChild === null",
            "a.textContent = 'x'; a.textContent = undefined; a.firstChild === null",
            "a.textContent = 5; a.textContent === '5'",
            "a.textContent = { toString: function () { return 'obj'; } }; a.textContent === 'obj'",
            "a.textContent = '<b>not markup</b>'; a.firstChild.textContent === '<b>not markup</b>' && a.getElementsByTagName('b').length === 0",
            // A text node and a comment set their data; the node is the same object.
            "var t = document.createTextNode('old'); var tw = t; t.textContent = 'newer'; t === tw && t.textContent === 'newer'",
            "t.textContent = null; t.textContent === ''",
            "com.textContent = 'changed'; com.textContent === 'changed' && com.nodeType === 8",
            // The document and the doctype ignore it.
            "document.textContent = 'x'; document.textContent === null && document.firstChild.nodeType === 10",
            "document.firstChild.textContent = 'x'; document.firstChild.textContent === null",
            // Setting it on a detached element works too, and on an element that is the root.
            "var d = document.createElement('div'); d.textContent = 'hi'; d.firstChild.textContent === 'hi'",
        ] {
            yes(&mut c, s);
        }
        // The `template` keeps its contents fragment.
        {
            let mut d = f.doc.borrow_mut();
            let t = d.create_element("template", vec![Attribute::new("id", "t")]);
            let contents = d.create_template_contents();
            d.append_child(t, contents).unwrap();
            let inner = d.create_element("span", vec![]);
            d.append_child(contents, inner).unwrap();
            d.append_child(f.body, t).unwrap();
        }
        c.eval("var tpl = document.getElementById('t'); tpl.textContent = 'x';")
            .unwrap();
        let d = f.doc.borrow();
        let tpl = d
            .children(f.body)
            .find(|&n| d.is_element(n, "template"))
            .unwrap();
        assert!(
            d.template_contents(tpl).is_some(),
            "the contents fragment survived"
        );
        assert_eq!(d.children(tpl).count(), 2);
    });
}

#[test]
fn mutations_are_logged() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        f.doc.borrow_mut().enable_mutation_log();
        c.eval(
            "var body = document.getElementById('app').parentNode; var app = document.getElementById('app'); \
             var a = document.getElementById('a'); var b = document.getElementById('b'); \
             var n = document.createElement('p'); var t = document.createTextNode('x');",
        )
        .unwrap();
        assert!(!f.doc.borrow().has_pending_mutations());
        let last = |d: &Document, parent: NodeId| d.node(parent).last_child().unwrap();

        // appendChild of a new node: one record.
        c.eval("body.appendChild(n);").unwrap();
        let n = last(&f.doc.borrow(), f.body);
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![Mutation::Children {
                parent: f.body,
                added: vec![n],
                removed: vec![],
                gaps: vec![],
            }]
        );
        // Moving: one record for the old parent, one for the new.
        c.eval("app.appendChild(b);").unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![
                Mutation::Children {
                    parent: f.a,
                    added: vec![],
                    removed: vec![f.b],
                    gaps: vec![None],
                },
                Mutation::Children {
                    parent: f.app,
                    added: vec![f.b],
                    removed: vec![],
                    gaps: vec![],
                },
            ]
        );
        // insertBefore.
        c.eval("app.insertBefore(t, a);").unwrap();
        let t = f.doc.borrow().node(f.app).first_child().unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![Mutation::Children {
                parent: f.app,
                added: vec![t],
                removed: vec![],
                gaps: vec![],
            }]
        );
        // removeChild and remove().
        c.eval("app.removeChild(t); n.remove();").unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![
                Mutation::Children {
                    parent: f.app,
                    added: vec![],
                    removed: vec![t],
                    gaps: vec![],
                },
                Mutation::Children {
                    parent: f.body,
                    added: vec![],
                    removed: vec![n],
                    gaps: vec![None],
                },
            ]
        );
        // replaceChild: the removal, then the insertion.
        c.eval("app.replaceChild(n, b);").unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![
                Mutation::Children {
                    parent: f.app,
                    added: vec![],
                    removed: vec![f.b],
                    gaps: vec![None],
                },
                Mutation::Children {
                    parent: f.app,
                    added: vec![n],
                    removed: vec![],
                    gaps: vec![],
                },
            ]
        );
        // textContent: the removed children one by one, then the new text node.
        let kids: Vec<NodeId> = f.doc.borrow().children(f.c).collect();
        assert!(kids.is_empty());
        c.eval("document.getElementById('c').textContent = 'one';")
            .unwrap();
        let t1 = f.doc.borrow().node(f.c).first_child().unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![Mutation::Children {
                parent: f.c,
                added: vec![t1],
                removed: vec![],
                gaps: vec![],
            }]
        );
        c.eval("document.getElementById('c').textContent = 'two';")
            .unwrap();
        let t2 = f.doc.borrow().node(f.c).first_child().unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![
                Mutation::Children {
                    parent: f.c,
                    added: vec![],
                    removed: vec![t1],
                    gaps: vec![],
                },
                Mutation::Children {
                    parent: f.c,
                    added: vec![t2],
                    removed: vec![],
                    gaps: vec![],
                },
            ]
        );
        // textContent on a text node is a Text record, and nothing if the text is the same.
        c.eval("var tn = document.getElementById('c').firstChild; tn.textContent = 'two'; tn.textContent = 'three';")
            .unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![Mutation::Text { node: t2 }]
        );
        c.eval("document.getElementById('c').textContent = '';")
            .unwrap();
        assert_eq!(
            f.doc.borrow_mut().take_mutations().records,
            vec![Mutation::Children {
                parent: f.c,
                added: vec![],
                removed: vec![t2],
                gaps: vec![],
            }]
        );
        // Failed calls log nothing.
        let _ = c.eval("a.appendChild(app)");
        let _ = c.eval("a.removeChild(app)");
        let _ = c.eval("document.querySelector('!!')");
        assert!(!f.doc.borrow().has_pending_mutations());
    });
}

#[test]
fn pins_and_sweeps_balance_after_many_nodes() {
    big_stack(|| {
        let f = fixture();
        // Creating 8000 nodes is about pins and sweeps, not the deadline.
        let mut c = ctx_without_deadline(&f);
        let baseline = f.doc.borrow().live_count();
        let root = f.doc.borrow().root();
        c.eval(
            "var body = document.getElementById('app').parentNode; \
             var holder = document.createElement('section'); body.appendChild(holder); \
             for (var i = 0; i < 4000; i++) { \
               var e = document.createElement('i'); e.setAttribute('data-n', i); \
               e.appendChild(document.createTextNode('t' + i)); holder.appendChild(e); } \
             e = null; 1",
        )
        .unwrap();
        assert_eq!(f.doc.borrow().live_count(), baseline + 1 + 8000);
        // Drop them: the elements leave the tree, the wrappers die, the pins are released.
        c.eval("holder.textContent = ''; holder.remove(); holder = null; body = null; 1")
            .unwrap();
        c.collect_garbage();
        let freed = f.doc.borrow_mut().collect();
        assert!(freed >= 8001, "freed {freed}");
        assert_eq!(f.doc.borrow().live_count(), baseline);
        let pinned = (0..f.doc.borrow().len())
            .filter_map(|i| f.doc.borrow().id_at(i))
            .filter(|&id| f.doc.borrow().is_pinned(id))
            .count();
        assert_eq!(pinned, 1, "only the document node stays pinned");
        assert!(f.doc.borrow().is_pinned(root));
        assert!(c.tracked_wrappers() < 50, "{}", c.tracked_wrappers());
        // And again: the context and the document are still fine.
        num(&mut c, "document.querySelectorAll('i').length", 0.0);
        yes(
            &mut c,
            "document.getElementById('a').getElementsByTagName('b').length === 1",
        );
    });
}

#[test]
fn a_created_node_is_pinned_until_its_wrapper_is_collected() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval("var n = document.createElement('i'); var id = 1;")
            .unwrap();
        // The only reference is the wrapper: a host collection keeps the detached node.
        assert_eq!(f.doc.borrow_mut().collect(), 0);
        let live = f.doc.borrow().live_count();
        c.eval("n = null;").unwrap();
        c.collect_garbage();
        assert_eq!(f.doc.borrow_mut().collect(), 1);
        assert_eq!(f.doc.borrow().live_count(), live - 1);
    });
}

#[test]
fn collections_pin_their_nodes() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        let app = f.app;
        c.eval("var lis = document.querySelectorAll('li'); var live = document.getElementById('a').getElementsByTagName('*');")
            .unwrap();
        // Every node of a static list is pinned even though no wrapper exists yet.
        assert!(f.doc.borrow().is_pinned(f.l1));
        // A live collection pins its root.
        assert!(f.doc.borrow().is_pinned(f.a));
        // Remove the whole list from the document: the pinned nodes survive a host collection.
        c.eval("var ul = document.getElementById('list'); ul.remove(); ul = null; 1")
            .unwrap();
        c.collect_garbage();
        assert_eq!(f.doc.borrow_mut().collect(), 0);
        is(
            &mut c,
            "lis[0].getAttribute('id') + lis[2].getAttribute('id')",
            "l1l3",
        );
        // Dropping the lists releases the pins; the next collection frees the subtree.
        c.eval("lis = null; live = null; 1").unwrap();
        c.collect_garbage();
        assert!(!f.doc.borrow().is_pinned(f.l1));
        assert!(f.doc.borrow_mut().collect() >= 4);
        assert!(f.doc.borrow().get(f.l1).is_none());
        let _ = app;
        num(&mut c, "document.querySelectorAll('li').length", 0.0);
    });
}

#[test]
fn stale_wrappers_throw_from_the_new_members_too() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval(
            "var w = document.getElementById('b'); var t = w.firstChild; var fresh = document.createElement('i');",
        )
        .unwrap();
        {
            let mut d = f.doc.borrow_mut();
            d.detach(f.b);
            d.unpin(f.b);
            let text = d.node(f.b).first_child().unwrap();
            d.unpin(text);
            assert!(d.collect() >= 2);
            assert!(d.get(f.b).is_none());
        }
        for src in [
            "w.appendChild(fresh)",
            "fresh.appendChild(w)",
            "fresh.insertBefore(w, null)",
            "fresh.insertBefore(fresh, w)",
            "fresh.removeChild(w)",
            "fresh.replaceChild(w, fresh)",
            "w.remove()",
            "w.textContent = 'x'",
            "t.textContent = 'x'",
            "w.querySelector('*')",
            "w.querySelectorAll('*')",
            "w.getElementsByTagName('*')",
            "w.getElementsByClassName('x')",
            "w.getAttribute('id')",
        ] {
            dom_error(&mut c, src, "InvalidStateError", 11);
        }
        // The rest of the document still works.
        num(&mut c, "document.querySelectorAll('p').length", 2.0);
        yes(
            &mut c,
            "document.getElementById('a').appendChild(fresh) === fresh",
        );
    });
}

#[test]
fn the_host_holding_the_document_is_an_invalid_state_error() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval("var a = document.getElementById('a'); var ps = document.getElementsByTagName('p'); var all = document.querySelectorAll('p');")
            .unwrap();
        let _guard = f.doc.borrow_mut();
        for src in [
            "document.querySelector('p')",
            "document.querySelectorAll('p')",
            "a.appendChild(document.createElement('i'))",
            "document.createElement('i')",
            "document.getElementsByTagName('p')",
            "ps.length",
            "ps[0]",
            "all.length",
            "all[0]",
            "a.textContent = 'x'",
            "a.remove()",
        ] {
            dom_error(&mut c, src, "InvalidStateError", 11);
        }
    });
}

#[test]
fn caps() {
    big_stack(|| {
        // Node cap: a document that is almost full.
        let f = fixture();
        {
            let mut d = f.doc.borrow_mut();
            let have = d.live_count();
            for _ in 0..(lode_js::dom::MAX_DOC_NODES - have - 3) {
                d.create_comment("");
            }
            assert_eq!(d.live_count(), lode_js::dom::MAX_DOC_NODES - 3);
        }
        let mut c = ctx_with(&f);
        // The document node is wrapped (pinned) but creates nothing: three more nodes fit.
        c.eval("document.createElement('i'); document.createTextNode('t'); document.createComment('c');")
            .unwrap();
        dom_error(
            &mut c,
            "document.createElement('i')",
            "QuotaExceededError",
            22,
        );
        dom_error(
            &mut c,
            "document.createTextNode('t')",
            "QuotaExceededError",
            22,
        );
        dom_error(
            &mut c,
            "document.createComment('c')",
            "QuotaExceededError",
            22,
        );
        dom_error(
            &mut c,
            "document.getElementById('c').textContent = 'x'",
            "QuotaExceededError",
            22,
        );
        // Emptying an element creates nothing, so it still works; and freeing room helps.
        c.eval("document.getElementById('c').textContent = ''; 1")
            .unwrap();
        c.collect_garbage();
        assert!(f.doc.borrow_mut().collect() >= 3);
        c.eval("document.createElement('i'); 1").unwrap();
    });
}

#[test]
fn tree_depth_is_capped() {
    big_stack(|| {
        let f = fixture();
        // 600 appends with a depth check each: about the cap, not the deadline.
        let mut c = ctx_without_deadline(&f);
        // A detached chain: the top has no ancestors, and one level is allowed per node below it
        // up to MAX_TREE_DEPTH (512), so 513 nodes in all.
        c.eval(
            "var top = document.createElement('div'); var cur = top; var made = 1; var err = null; \
             for (var i = 0; i < 600; i++) { var n = document.createElement('div'); \
               try { cur.appendChild(n); cur = n; made++; } catch (e) { err = e; break; } } 1",
        )
        .unwrap();
        num(&mut c, "made", 513.0);
        yes(
            &mut c,
            "err instanceof DOMException && err.name === 'HierarchyRequestError'",
        );
        yes(&mut c, "cur.parentNode !== null && n.parentNode === null");
        // The text node `textContent` would add is one level too deep; emptying still works.
        dom_error(&mut c, "cur.textContent = 'x'", "HierarchyRequestError", 3);
        yes(&mut c, "cur.firstChild === null");
        yes(&mut c, "cur.textContent = ''; cur.firstChild === null");
        // Attaching the whole chain below `b` would end up deeper than the cap: refused whole.
        dom_error(
            &mut c,
            "document.getElementById('b').appendChild(top)",
            "HierarchyRequestError",
            3,
        );
        dom_error(
            &mut c,
            "document.getElementById('b').insertBefore(top, document.getElementById('b').firstChild)",
            "HierarchyRequestError",
            3,
        );
        dom_error(
            &mut c,
            "document.getElementById('a').replaceChild(top, document.getElementById('b'))",
            "HierarchyRequestError",
            3,
        );
        yes(
            &mut c,
            "top.parentNode === null && document.getElementById('b').parentNode === document.getElementById('a')",
        );
        // A leaf of it moves fine.
        yes(
            &mut c,
            "var leaf = cur; document.getElementById('b').appendChild(leaf) === leaf && leaf.parentNode === document.getElementById('b')",
        );
    });
}

#[test]
fn text_size_is_capped() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.eval("var big = 'x'; for (var i = 0; i < 24; i++) big += big; var bigger = big + 'y';")
            .unwrap();
        c.eval("document.createTextNode(big); document.createComment(big); 1")
            .unwrap();
        dom_error(
            &mut c,
            "document.createTextNode(bigger)",
            "QuotaExceededError",
            22,
        );
        dom_error(
            &mut c,
            "document.createComment(bigger)",
            "QuotaExceededError",
            22,
        );
        dom_error(
            &mut c,
            "document.getElementById('a').textContent = bigger",
            "QuotaExceededError",
            22,
        );
        dom_error(
            &mut c,
            "document.getElementById('a').firstChild.textContent = bigger",
            "QuotaExceededError",
            22,
        );
        // Nothing was changed by the refused calls.
        is(
            &mut c,
            "document.getElementById('a').firstChild.textContent",
            "hello ",
        );
    });
}

#[test]
fn repeated_queries_stay_correct_and_a_runaway_loop_is_stopped() {
    big_stack(|| {
        let f = fixture();
        // 600 queries: about their results, not the deadline.
        let mut c = ctx_without_deadline(&f);
        num(
            &mut c,
            "var n = 0; for (var i = 0; i < 200; i++) { \
               n += document.querySelectorAll('li:nth-child(2n)').length \
                  + document.getElementsByTagName('li').length \
                  + (document.querySelector('#b') === document.getElementById('b') ? 1 : 0); } n",
            200.0 * 5.0,
        );
        // A runaway script of DOM calls is stopped by the loop limit or the deadline (a context
        // with the default limits, as before).
        drop(c);
        let mut c = ctx_with(&f);
        let r = c.eval("while (true) { document.querySelector('p'); }");
        assert!(
            matches!(
                r,
                Err(JsError::LimitExceeded(_)) | Err(JsError::DeadlineExceeded)
            ),
            "{r:?}"
        );
    });
}

#[test]
fn the_page_document_has_the_window_as_its_default_view() {
    let f = fixture();
    let mut c = ctx_with(&f);
    yes(&mut c, "document.defaultView === window");
    yes(
        &mut c,
        "document.body.ownerDocument.defaultView === globalThis",
    );
    // jQuery's offset() reads the scroll offsets through it.
    yes(&mut c, "'pageYOffset' in document.defaultView");
    // An inert document has no browsing context.
    yes(
        &mut c,
        "new DOMParser().parseFromString('<p>x</p>', 'text/html').defaultView === null",
    );
    yes(&mut c, "'defaultView' in Document.prototype");
}
