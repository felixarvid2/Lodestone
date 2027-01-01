//! The CSSOM bindings (`getBoundingClientRect`, `DOMRect`, `getComputedStyle`,
//! `CSSStyleDeclaration`) over a fake [`LayoutHost`]: the page lease, the error cases and the
//! shape of the objects. The real host (styles and layout of a page) is tested in
//! `crates/lodestone/tests/cssom.rs`.

use std::cell::RefCell;
use std::rc::Rc;

use lode_dom::{Attribute, Document, NodeId};
use lode_js::{
    BoxKind, JsContext, JsError, LayoutError, LayoutHost, LayoutSlot, Limits, NodeTransform,
    Pseudo, Value,
};

fn big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

/// Answers from fixed data and counts its calls.
struct Fake {
    calls: Rc<RefCell<Vec<String>>>,
    fail: Rc<RefCell<Option<LayoutError>>>,
}

impl LayoutHost for Fake {
    fn bounding_rect(&mut self, doc: &mut Document, node: NodeId) -> Result<[f64; 4], LayoutError> {
        self.calls.borrow_mut().push("rect".into());
        if let Some(e) = self.fail.borrow().clone() {
            return Err(e);
        }
        // The real document is handed over: read an attribute from it.
        let w: f64 = doc
            .element(node)
            .and_then(|e| e.attr("data-w"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        Ok([1.5, 2.0, w, 4.0])
    }

    fn computed_value(
        &mut self,
        _: &mut Document,
        _: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Result<Option<String>, LayoutError> {
        self.calls
            .borrow_mut()
            .push(format!("{pseudo:?}:{property}"));
        if let Some(e) = self.fail.borrow().clone() {
            return Err(e);
        }
        if matches!(
            pseudo,
            Pseudo::After | Pseudo::FirstLine | Pseudo::FirstLetter
        ) {
            return Ok(None);
        }
        Ok(Some(match property {
            "display" => "block".into(),
            "color" => "rgb(1, 2, 3)".into(),
            "margin-top" => "7px".into(),
            "margin" => "7px 0px 0px".into(),
            "float" => "left".into(),
            "--x" => "10px".into(),
            _ => String::new(),
        }))
    }

    /// A node has a border box at the origin in CSS pixels; pseudo-elements below generate no
    /// box (their `pseudo_*` answers keep the trait's defaults).
    fn geometry_transform(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: BoxKind,
    ) -> Result<NodeTransform, LayoutError> {
        Ok(NodeTransform {
            matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            origin: [0.0, 0.0],
            has_box: true,
        })
    }
}

struct Rig {
    doc: Rc<RefCell<Document>>,
    slot: LayoutSlot,
    calls: Rc<RefCell<Vec<String>>>,
    fail: Rc<RefCell<Option<LayoutError>>>,
    ctx: JsContext,
}

fn rig() -> Rig {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let p = d.create_element(
        "p",
        vec![Attribute::new("id", "p"), Attribute::new("data-w", "30")],
    );
    d.append_child(body, p).unwrap();
    let doc = Rc::new(RefCell::new(d));
    let mut ctx = JsContext::new(Limits::default());
    ctx.attach_document(doc.clone()).unwrap();
    let slot: LayoutSlot = Rc::new(RefCell::new(None));
    ctx.attach_layout_slot(slot.clone()).unwrap();
    Rig {
        doc,
        slot,
        calls: Rc::default(),
        fail: Rc::default(),
        ctx,
    }
}

impl Rig {
    /// Fills the slot, as the host does for a run.
    fn lease(&self) {
        *self.slot.borrow_mut() = Some(Box::new(Fake {
            calls: self.calls.clone(),
            fail: self.fail.clone(),
        }));
    }

    fn unlease(&self) {
        *self.slot.borrow_mut() = None;
    }
}

fn yes(c: &mut JsContext, src: &str) {
    assert_eq!(c.eval(src), Ok(Value::Bool(true)), "{src}");
}

fn is(c: &mut JsContext, src: &str, want: &str) {
    assert_eq!(c.eval(src), Ok(Value::String(want.into())), "{src}");
}

/// Asserts that `src` throws a `DOMException` called `name`.
fn dom_error(c: &mut JsContext, src: &str, name: &str) {
    let probe = format!(
        "(function () {{ try {{ {src}; }} catch (e) {{ \
         return (e instanceof DOMException) + ':' + e.name; }} return 'no error'; }})()"
    );
    is(c, &probe, &format!("true:{name}"));
}

#[test]
fn queries_throw_outside_a_run_and_work_inside() {
    big_stack(|| {
        let mut r = rig();
        r.ctx.eval("var p = document.getElementById('p');").unwrap();
        // The slot is empty: every query is an InvalidStateError.
        dom_error(&mut r.ctx, "p.getBoundingClientRect()", "InvalidStateError");
        dom_error(
            &mut r.ctx,
            "getComputedStyle(p).getPropertyValue('color')",
            "InvalidStateError",
        );
        // getComputedStyle itself works (no layout needed); reading does not.
        yes(
            &mut r.ctx,
            "getComputedStyle(p) instanceof CSSStyleDeclaration",
        );
        assert!(r.calls.borrow().is_empty());
        r.lease();
        yes(&mut r.ctx, "p.getBoundingClientRect().width === 30");
        is(
            &mut r.ctx,
            "getComputedStyle(p).getPropertyValue('color')",
            "rgb(1, 2, 3)",
        );
        assert_eq!(r.calls.borrow().len(), 2);
        // After the run the slot is empty again and a declaration made inside throws.
        r.ctx.eval("var cs = getComputedStyle(p);").unwrap();
        r.unlease();
        dom_error(&mut r.ctx, "cs.color", "InvalidStateError");
        dom_error(&mut r.ctx, "cs.length", "InvalidStateError");
    });
}

#[test]
fn the_host_holding_the_slot_or_the_document_is_a_busy_error() {
    big_stack(|| {
        let mut r = rig();
        r.lease();
        r.ctx.eval("var p = document.getElementById('p');").unwrap();
        {
            let _held = r.slot.borrow_mut();
            dom_error(&mut r.ctx, "p.getBoundingClientRect()", "InvalidStateError");
        }
        {
            let _held = r.doc.borrow_mut();
            // The wrapper cannot even be used: the document is borrowed.
            dom_error(&mut r.ctx, "p.getBoundingClientRect()", "InvalidStateError");
        }
        yes(&mut r.ctx, "p.getBoundingClientRect().x === 1.5");
    });
}

#[test]
fn host_errors_become_dom_exceptions() {
    big_stack(|| {
        let mut r = rig();
        r.lease();
        r.ctx.eval("var p = document.getElementById('p');").unwrap();
        *r.fail.borrow_mut() = Some(LayoutError::Quota("too many layouts".into()));
        dom_error(
            &mut r.ctx,
            "p.getBoundingClientRect()",
            "QuotaExceededError",
        );
        dom_error(
            &mut r.ctx,
            "getComputedStyle(p).getPropertyValue('color')",
            "QuotaExceededError",
        );
        *r.fail.borrow_mut() = Some(LayoutError::Unavailable("no layout".into()));
        dom_error(&mut r.ctx, "p.getBoundingClientRect()", "InvalidStateError");
    });
}

#[test]
fn a_second_slot_or_no_document_is_refused() {
    big_stack(|| {
        let mut r = rig();
        let again: LayoutSlot = Rc::new(RefCell::new(None));
        assert!(matches!(
            r.ctx.attach_layout_slot(again.clone()),
            Err(JsError::Thrown(_))
        ));
        let mut bare = JsContext::new(Limits::default());
        assert!(matches!(
            bare.attach_layout_slot(again),
            Err(JsError::Thrown(_))
        ));
    });
}

#[test]
fn dom_rect_shape() {
    big_stack(|| {
        let mut r = rig();
        r.lease();
        let c = &mut r.ctx;
        c.eval("var p = document.getElementById('p'); var rc = p.getBoundingClientRect();")
            .unwrap();
        for s in [
            "rc instanceof DOMRect && rc instanceof DOMRectReadOnly",
            "Object.getPrototypeOf(DOMRect.prototype) === DOMRectReadOnly.prototype",
            "rc.x === 1.5 && rc.y === 2 && rc.width === 30 && rc.height === 4",
            "rc.left === 1.5 && rc.top === 2 && rc.right === 31.5 && rc.bottom === 6",
            "rc !== p.getBoundingClientRect()",
            "JSON.stringify(rc.toJSON()) === '{\"x\":1.5,\"y\":2,\"width\":30,\"height\":4,\"top\":2,\"right\":31.5,\"bottom\":6,\"left\":1.5}'",
            "JSON.stringify(rc) === JSON.stringify(rc.toJSON())",
            "typeof Element.prototype.getBoundingClientRect === 'function'",
            "Element.prototype.getBoundingClientRect.length === 0",
            "!document.hasOwnProperty('getBoundingClientRect') && typeof document.getBoundingClientRect === 'undefined'",
        ] {
            yes(c, s);
        }
        // Construction, defaults, fromRect, setters, negative sizes.
        for s in [
            "var q = new DOMRect(1, 2, 3, 4); q.x === 1 && q.bottom === 6 && q.right === 4",
            "var z = new DOMRect(); z.x === 0 && z.y === 0 && z.width === 0 && z.height === 0",
            "var n = new DOMRect(10, 10, -4, -6); n.left === 6 && n.right === 10 && n.top === 4 && n.bottom === 10",
            "var f = DOMRect.fromRect({x: 5, width: 7}); f instanceof DOMRect && f.x === 5 && f.y === 0 && f.width === 7",
            "DOMRect.fromRect() instanceof DOMRect && DOMRect.fromRect(null).width === 0",
            "var s = new DOMRect(1, 2, 3, 4); s.width = 10; s.x = '2'; s.right === 12",
            "var ro = new DOMRectReadOnly(1, 2, 3, 4); ro.width = 99; ro.width === 3",
            "var nan = new DOMRect(NaN, 0, 1, 1); isNaN(nan.x) && isNaN(nan.left)",
        ] {
            yes(c, s);
        }
        // Wrong receivers and the interface object.
        for s in [
            "Object.getOwnPropertyDescriptor(DOMRectReadOnly.prototype, 'x').get.call({})",
            "DOMRect.prototype.toJSON.call(1)",
            "Element.prototype.getBoundingClientRect.call({})",
            "Element.prototype.getBoundingClientRect.call(document)",
            "Element.prototype.getBoundingClientRect.call(document.createTextNode('t'))",
        ] {
            let probe = format!(
                "(function () {{ try {{ {s}; return 'no error'; }} catch (e) {{ return e.name; }} }})()"
            );
            is(c, &probe, "TypeError");
        }
    });
}

#[test]
fn computed_style_declaration_is_read_only_and_live() {
    big_stack(|| {
        let mut r = rig();
        r.lease();
        let c = &mut r.ctx;
        c.eval("var p = document.getElementById('p'); var cs = getComputedStyle(p);")
            .unwrap();
        for s in [
            "cs instanceof CSSStyleDeclaration",
            "cs.getPropertyValue('color') === 'rgb(1, 2, 3)'",
            "cs.getPropertyValue('COLOR') === 'rgb(1, 2, 3)'",
            "cs.getPropertyValue('margin-top') === '7px'",
            "cs.marginTop === '7px' && cs['margin-top'] === '7px'",
            "cs.cssFloat === 'left' && cs.float === 'left'",
            "cs.color === 'rgb(1, 2, 3)' && cs.display === 'block'",
            "cs.getPropertyValue('--x') === '10px'",
            // Case matters for custom properties.
            "cs.getPropertyValue('--X') === ''",
            // Supported names have getters even if this host supplies an empty value.
            "cs.getPropertyValue('box-shadow') === '' && cs.getPropertyValue('nonsense') === ''",
            "cs.boxShadow === '' && cs.nonsense === undefined",
            "cs.getPropertyValue('margin') === '7px 0px 0px' && cs.margin === '7px 0px 0px'",
            "cs.getPropertyPriority('color') === '' && cs.cssText === '' && cs.parentRule === null",
            "cs.length > 90 && typeof cs.item(0) === 'string' && cs.item(0) !== ''",
            "cs.item(100000) === '' && cs.item(-1) === ''",
            "cs.item(0) === 'accent-color' && cs.item(1) === 'align-content'",
            r#"(() => {
                const props = Array.from({length: cs.length}, (_, i) => cs.item(i));
                const first = props.findIndex(name => name.startsWith('-'));
                return first > 0 && props[first - 1] === 'zoom'
                    && props.slice(first).every(name => name.startsWith('-'))
                    && props.includes('-webkit-text-fill-color')
                    && new Set(props).size === props.length;
            })()"#,
            "getComputedStyle(p, null) instanceof CSSStyleDeclaration",
            "getComputedStyle(p, undefined).color === 'rgb(1, 2, 3)'",
            "getComputedStyle(p, '').color === 'rgb(1, 2, 3)'",
            "cs !== getComputedStyle(p)",
            "Object.keys(CSSStyleDeclaration.prototype).includes('marginTop')",
        ] {
            yes(c, s);
        }
        // Writes.
        for s in [
            "cs.setProperty('color', 'red')",
            "cs.removeProperty('color')",
            "cs.color = 'red'",
            "cs.marginTop = '1px'",
            "cs.margin = '1px'",
            "cs.boxShadow = 'none'",
            "cs['margin-top'] = '1px'",
            "cs.cssText = 'color: red'",
        ] {
            dom_error(c, s, "NoModificationAllowedError");
        }
        yes(c, "cs.color === 'rgb(1, 2, 3)'");
        // Arguments and receivers.
        for s in [
            "cs.getPropertyValue()",
            "cs.item()",
            "getComputedStyle()",
            "getComputedStyle({})",
            "getComputedStyle(document)",
            "getComputedStyle(document.createTextNode('t'))",
            "getComputedStyle('p')",
            "CSSStyleDeclaration.prototype.getPropertyValue.call({}, 'a')",
            "new CSSStyleDeclaration()",
        ] {
            let probe = format!(
                "(function () {{ try {{ {s}; return 'no error'; }} catch (e) {{ return e.name; }} }})()"
            );
            is(c, &probe, "TypeError");
        }
    });
}

#[test]
fn pseudo_elements() {
    big_stack(|| {
        let mut r = rig();
        r.lease();
        let c = &mut r.ctx;
        c.eval("var p = document.getElementById('p');").unwrap();
        for s in [
            "getComputedStyle(p, '::before').color === 'rgb(1, 2, 3)'",
            "getComputedStyle(p, ':before').color === 'rgb(1, 2, 3)'",
            "getComputedStyle(p, '::BEFORE').length > 90",
            "getComputedStyle(p, '::marker').display === 'block'",
            // The fake has no ::after, ::first-line or ::first-letter box.
            "getComputedStyle(p, '::after').color === '' && getComputedStyle(p, '::after').length === 0",
            "getComputedStyle(p, '::first-line').length === 0",
            "getComputedStyle(p, ':first-letter').item(0) === ''",
            // Anything else is not a pseudo-element: an empty declaration, not an error.
            "getComputedStyle(p, 'hover').color === '' && getComputedStyle(p, 'hover').length === 0",
            "getComputedStyle(p, '::nonsense').getPropertyValue('--x') === ''",
            "getComputedStyle(p, 42).length === 0",
        ] {
            yes(c, s);
        }
        // `Invalid` never reaches the host.
        r.calls.borrow_mut().clear();
        r.ctx
            .eval("getComputedStyle(p, 'hover').color; getComputedStyle(p, 'x').length;")
            .unwrap();
        assert!(r.calls.borrow().is_empty());
    });
}

#[test]
fn a_declaration_pins_its_node_and_a_freed_node_is_stale() {
    big_stack(|| {
        let mut r = rig();
        r.lease();
        r.ctx
            .eval("var p = document.getElementById('p'); var cs = getComputedStyle(p); p = null;")
            .unwrap();
        let id = {
            let d = r.doc.borrow();
            d.descendants(d.root())
                .find(|&n| d.is_element(n, "p"))
                .unwrap()
        };
        assert!(r.doc.borrow().is_pinned(id));
        // Detach: the declaration keeps the node alive, so a read still works on the host.
        r.ctx
            .eval("var q = document.getElementById('p'); q.remove(); q = null;")
            .unwrap();
        r.ctx.collect_garbage();
        let freed = r.doc.borrow_mut().collect();
        assert_eq!(freed, 0, "the declaration's pin keeps the detached node");
        yes(&mut r.ctx, "cs.color === 'rgb(1, 2, 3)'");
        // Once the declaration is gone and swept, the node is released.
        r.ctx.eval("cs = null;").unwrap();
        r.ctx.collect_garbage();
        assert!(!r.doc.borrow().is_pinned(id));
        assert!(r.doc.borrow_mut().collect() > 0);
    });
}

#[test]
fn pseudo_element_interface_and_selector_parsing() {
    big_stack(|| {
        let mut r = rig();
        r.lease();
        let c = &mut r.ctx;
        c.eval("var p = document.getElementById('p');").unwrap();
        for s in [
            "typeof Element.prototype.pseudo === 'function' && Element.prototype.pseudo.length === 1",
            "typeof CSSPseudoElement === 'function' && CSSPseudoElement.prototype.pseudo.length === 1",
            "CSSPseudoElement.prototype.pseudo.length === 1",
            "Object.getOwnPropertyDescriptor(CSSPseudoElement.prototype, 'type').get.length === 0",
            "Object.getOwnPropertyDescriptor(CSSPseudoElement.prototype, 'type').enumerable === true",
            "Object.prototype.toString.call(CSSPseudoElement.prototype) === '[object CSSPseudoElement]'",
            "var b = p.pseudo('::before'); b instanceof CSSPseudoElement",
            "b.element === p && b.parent === p && b.type === '::before' && b.selectorText === '::before'",
            "p.pseudo('::before') === b && p.pseudo(':before') === b && p.pseudo('::BEFORE') === b",
            "p.pseudo('  ::before  ') === b && p.pseudo('::after') !== b",
            "p.pseudo('::after').type === '::after' && p.pseudo('::after').selectorText === '::after'",
            "document.body.pseudo('::before') !== b",
            "b.pseudo('::before') === null && p.pseudo('::marker') === null",
            "p.pseudo('hover') === null && p.pseudo('') === null && p.pseudo('null') === null",
            "p.pseudo('\\u0000::before') === null && p.pseudo('::before::before') === null",
            "b.getBoxQuads().length === 0 && b.getBoxQuads({relativeTo: p}).length === 0",
            "(function(){try{new CSSPseudoElement();return false}catch(e){return e.name==='TypeError'}})()",
            "(function(){try{p.pseudo();return false}catch(e){return e.name==='TypeError'}})()",
            "(function(){try{b.pseudo();return false}catch(e){return e.name==='TypeError'}})()",
        ] {
            yes(c, s);
        }
        let long = format!(
            "p.pseudo('{}') === null && p.pseudo('{}::before') === null",
            "x".repeat(20000),
            "\\u0000".repeat(1000)
        );
        yes(c, &long);
        dom_error(
            c,
            "document.body.convertPointFromNode({x:0,y:0}, b)",
            "NotFoundError",
        );
        dom_error(c, "b.convertPointFromNode({x:0,y:0}, p)", "NotFoundError");
    });
}
