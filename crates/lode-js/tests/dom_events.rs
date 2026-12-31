//! Events: `EventTarget`, listeners, dispatch phases and order, the event interfaces, event
//! handler attributes and properties, the host entry for trusted events, listener storage and its
//! caps. Script in, value out. Every test runs under the default `Limits` on a big stack.

use std::cell::RefCell;
use std::rc::Rc;

use lode_dom::{Attribute, Document, NodeId};
use lode_js::dom::storage::{StorageError, StorageHost};
use lode_js::dom::windows::{Message, TargetOrigin, WindowId, WindowsHost};
use lode_js::dom::{HostEvent, HostEventKind, HostTarget};
use lode_js::{JsContext, JsError, LimitKind, Limits, Value};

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
    outer: NodeId,
    mid: NodeId,
    btn: NodeId,
    other: NodeId,
}

/// ```html
/// <!doctype html><html><body id=body>
///   <div id=outer><div id=mid><button id=btn></button></div></div>
///   <p id=other></p>
/// </body></html>
/// ```
fn fixture() -> Fixture {
    let mut d = Document::new();
    let root = d.root();
    let doctype = d.create_doctype("html", "", "");
    d.append_child(root, doctype).unwrap();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![Attribute::new("id", "body")]);
    d.append_child(html, body).unwrap();
    let outer = d.create_element("div", vec![Attribute::new("id", "outer")]);
    d.append_child(body, outer).unwrap();
    let mid = d.create_element("div", vec![Attribute::new("id", "mid")]);
    d.append_child(outer, mid).unwrap();
    let btn = d.create_element("button", vec![Attribute::new("id", "btn")]);
    d.append_child(mid, btn).unwrap();
    let other = d.create_element("p", vec![Attribute::new("id", "other")]);
    d.append_child(body, other).unwrap();
    Fixture {
        doc: Rc::new(RefCell::new(d)),
        body,
        outer,
        mid,
        btn,
        other,
    }
}

fn ctx_with(f: &Fixture) -> JsContext {
    let mut c = JsContext::new(Limits::default());
    c.attach_document(f.doc.clone()).unwrap();
    c
}

/// Like [`ready`], with a loop limit of 10,000 iterations: a runaway loop reaches it in well under
/// a millisecond, so the 1 s deadline cannot win the race on a slow machine (under the default
/// 1,000,000 iterations a debug build on a CI runner can take longer than the deadline).
fn ready_loop_limited() -> (Fixture, JsContext) {
    let f = fixture();
    let mut c = JsContext::new(Limits {
        loop_iteration_limit: 10_000,
        ..Limits::default()
    });
    c.attach_document(f.doc.clone()).unwrap();
    c.eval(PRELUDE).unwrap();
    (f, c)
}

fn yes(c: &mut lode_js::JsCtx<'_>, src: &str) {
    assert_eq!(c.eval(src), Ok(Value::Bool(true)), "{src}");
}

fn is(c: &mut lode_js::JsCtx<'_>, src: &str, want: &str) {
    assert_eq!(c.eval(src), Ok(Value::String(want.into())), "{src}");
}

fn num(c: &mut lode_js::JsCtx<'_>, src: &str, want: f64) {
    assert_eq!(c.eval(src), Ok(Value::Number(want)), "{src}");
}

fn thrown(c: &mut lode_js::JsCtx<'_>, src: &str) -> String {
    match c.eval(src) {
        Err(JsError::Thrown(m)) => m,
        other => panic!("{src}: expected a thrown error, got {other:?}"),
    }
}

/// Defines `byId` and the log helpers the tests share.
const PRELUDE: &str = "var log = []; function byId(i) { return document.getElementById(i); }";

fn ready() -> (Fixture, JsContext) {
    let f = fixture();
    let mut c = ctx_with(&f);
    c.eval(PRELUDE).unwrap();
    (f, c)
}

// ---- EventTarget ----

#[test]
fn event_target_is_constructible_and_subclassable() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var t = new EventTarget(); t instanceof EventTarget",
        );
        c.eval(
            "t.addEventListener('ping', function (e) { log.push(this === t, e.target === t, e.type); });",
        )
        .unwrap();
        yes(&mut c, "t.dispatchEvent(new Event('ping')) === true");
        is(&mut c, "log.join()", "true,true,ping");
        // Subclass through `class ... extends`.
        c.eval("class Bus extends EventTarget { emit(n) { return this.dispatchEvent(new Event(n)); } }")
            .unwrap();
        yes(
            &mut c,
            "var b = new Bus(); b instanceof EventTarget && b instanceof Bus",
        );
        c.eval("b.addEventListener('go', function () { log.push('go'); }); b.emit('go');")
            .unwrap();
        is(&mut c, "log.join()", "true,true,ping,go");
        // Calling it without `new`, or on something else, is an error.
        assert!(thrown(&mut c, "EventTarget()").contains("new"));
        assert!(
            thrown(
                &mut c,
                "EventTarget.prototype.addEventListener.call({}, 'a', function () {})"
            )
            .contains("Illegal invocation")
        );
        assert!(
            thrown(
                &mut c,
                "EventTarget.prototype.dispatchEvent.call({}, new Event('a'))"
            )
            .contains("Illegal invocation")
        );
        assert!(
            thrown(
                &mut c,
                "EventTarget.prototype.addEventListener.call(5, 'a', function () {})"
            )
            .contains("Illegal invocation")
        );
        // The chain: Node and window inherit from EventTarget.
        // Named access on the window lives in an object between the two (Web IDL §3.7.4).
        yes(
            &mut c,
            "Object.getPrototypeOf(Node.prototype) === EventTarget.prototype \
             && Object.getPrototypeOf(Node) === EventTarget \
             && document instanceof EventTarget && byId('btn') instanceof EventTarget \
             && window instanceof EventTarget && Object.getPrototypeOf(window) === Window.prototype && Object.getPrototypeOf(Object.getPrototypeOf(Window.prototype)) === EventTarget.prototype",
        );
        // The standard's arity.
        num(&mut c, "EventTarget.prototype.addEventListener.length", 2.0);
        num(
            &mut c,
            "EventTarget.prototype.removeEventListener.length",
            2.0,
        );
        num(&mut c, "EventTarget.prototype.dispatchEvent.length", 1.0);
    });
}

#[test]
fn window_and_document_are_event_targets() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "window.addEventListener('x', function (e) { log.push('win:' + (e.target === window) + (this === window)); });\
             addEventListener('x', function () { log.push('bare'); });\
             document.addEventListener('x', function (e) { log.push('doc:' + (e.currentTarget === document)); });\
             window.dispatchEvent(new Event('x'));\
             document.dispatchEvent(new Event('x', { bubbles: true }));",
        )
        .unwrap();
        // Only `window` for the first dispatch; document then window for the second (bubbles).
        is(
            &mut c,
            "log.join()",
            "win:truetrue,bare,doc:true,win:falsetrue,bare",
        );
        // `dispatchEvent` and friends work as bare calls (`this` is `window`).
        yes(&mut c, "dispatchEvent(new Event('nobody')) === true");
    });
}

#[test]
fn phases_and_order() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var chain = ['window', 'document', 'body', 'outer', 'mid', 'btn'];\
             var nodes = [window, document, byId('body'), byId('outer'), byId('mid'), byId('btn')];\
             nodes.forEach(function (n, i) {\
               n.addEventListener('e', function (e) {\
                 log.push(chain[i] + ':cap:' + e.eventPhase + ':' + (e.currentTarget === n));\
               }, true);\
               n.addEventListener('e', function (e) {\
                 log.push(chain[i] + ':bub:' + e.eventPhase);\
               });\
             });\
             byId('btn').dispatchEvent(new Event('e', { bubbles: true }));",
        )
        .unwrap();
        is(
            &mut c,
            "log.join(' ')",
            "window:cap:1:true document:cap:1:true body:cap:1:true outer:cap:1:true mid:cap:1:true \
             btn:cap:2:true btn:bub:2 mid:bub:3 outer:bub:3 body:bub:3 document:bub:3 window:bub:3",
        );
        // Without `bubbles` only the capture phase and the target see it.
        c.eval("log.length = 0; byId('btn').dispatchEvent(new Event('e'));")
            .unwrap();
        is(
            &mut c,
            "log.join(' ')",
            "window:cap:1:true document:cap:1:true body:cap:1:true outer:cap:1:true mid:cap:1:true \
             btn:cap:2:true btn:bub:2",
        );
        // After dispatch the phase and currentTarget are reset, target stays.
        c.eval("var ev = new Event('e', { bubbles: true }); byId('mid').dispatchEvent(ev);")
            .unwrap();
        yes(
            &mut c,
            "ev.eventPhase === 0 && ev.currentTarget === null && ev.target === byId('mid') \
             && ev.composedPath().length === 0",
        );
        // The phase constants.
        yes(
            &mut c,
            "Event.NONE === 0 && Event.CAPTURING_PHASE === 1 && Event.AT_TARGET === 2 \
             && Event.BUBBLING_PHASE === 3 && ev.AT_TARGET === 2",
        );
    });
}

#[test]
fn load_does_not_reach_window_from_the_document() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "window.addEventListener('load', function () { log.push('window'); }, true);\
             document.addEventListener('load', function () { log.push('document'); }, true);\
             document.dispatchEvent(new Event('load'));\
             byId('btn').dispatchEvent(new Event('load', { bubbles: true }));\
             window.dispatchEvent(new Event('load'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "document,document,window");
    });
}

#[test]
fn detached_trees_have_no_document_or_window_in_the_path() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var a = document.createElement('div'), b = document.createElement('span');\
             a.appendChild(b);\
             window.addEventListener('e', function () { log.push('window'); });\
             document.addEventListener('e', function () { log.push('document'); });\
             a.addEventListener('e', function () { log.push('a'); });\
             b.dispatchEvent(new Event('e', { bubbles: true }));",
        )
        .unwrap();
        is(&mut c, "log.join()", "a");
        // A text node can be a target too.
        c.eval(
            "log.length = 0; var t = document.createTextNode('x'); a.appendChild(t);\
             t.addEventListener('e', function () { log.push('text'); });\
             t.dispatchEvent(new Event('e', { bubbles: true }));",
        )
        .unwrap();
        is(&mut c, "log.join()", "text,a");
    });
}

#[test]
fn duplicate_listeners_are_ignored_but_capture_is_part_of_the_key() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var f = function () { log.push('f'); }; var t = byId('btn');\
             t.addEventListener('e', f); t.addEventListener('e', f); t.addEventListener('e', f, false);\
             t.addEventListener('e', f, { once: false, passive: true });\
             t.dispatchEvent(new Event('e'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "f");
        // The same function as a capturing listener is another listener, and runs first.
        c.eval("log.length = 0; t.addEventListener('e', f, true); t.addEventListener('e', f, { capture: true }); t.dispatchEvent(new Event('e'));")
            .unwrap();
        is(&mut c, "log.join()", "f,f");
        // Another type is another listener.
        c.eval(
            "log.length = 0; t.addEventListener('other', f); t.dispatchEvent(new Event('other'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "f");
    });
}

#[test]
fn once_runs_one_time_and_is_removed_before_it_runs() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var t = byId('btn');\
             t.addEventListener('e', function () { log.push('once'); t.dispatchEvent(new Event('e')); }, { once: true });\
             t.addEventListener('e', function () { log.push('always'); });\
             t.dispatchEvent(new Event('e'));\
             t.dispatchEvent(new Event('e'));",
        )
        .unwrap();
        // The re-entrant dispatch inside the `once` listener does not run it again.
        is(&mut c, "log.join()", "once,always,always,always");
    });
}

#[test]
fn removal_during_dispatch_and_additions_during_dispatch() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var t = byId('btn'); var b, late;\
             t.addEventListener('e', function () {\
               log.push('a'); t.removeEventListener('e', b);\
               t.addEventListener('e', late = function () { log.push('late'); });\
             });\
             t.addEventListener('e', b = function () { log.push('b'); });\
             t.addEventListener('e', function () { log.push('c'); });\
             t.dispatchEvent(new Event('e'));",
        )
        .unwrap();
        // `b` was removed before its turn; `late` was added after the list was cloned.
        is(&mut c, "log.join()", "a,c");
        c.eval("log.length = 0; t.dispatchEvent(new Event('e'));")
            .unwrap();
        // `a` runs again (`b` is gone; `late` exists now and runs last: it is the same function
        // object added a second time, so it is a duplicate and the list does not grow).
        is(&mut c, "log.join()", "a,c,late");
    });
}

#[test]
fn remove_event_listener_matches_type_callback_and_capture() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var t = byId('btn'); var f = function () { log.push('f'); };\
             t.addEventListener('e', f, true);\
             t.removeEventListener('e', f);\
             t.removeEventListener('other', f, true);\
             t.removeEventListener('e', function () {}, true);\
             t.dispatchEvent(new Event('e'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "f");
        c.eval(
            "log.length = 0; t.removeEventListener('e', f, true); t.dispatchEvent(new Event('e'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "");
        // Removing something that is not there, or with a null callback, is fine.
        c.eval("t.removeEventListener('e', null); t.removeEventListener('e', undefined, true); t.removeEventListener('e', f, { capture: true });")
            .unwrap();
        // Dictionary form for capture.
        c.eval("t.addEventListener('e', f, { capture: true }); t.removeEventListener('e', f, { capture: true }); t.dispatchEvent(new Event('e'));")
            .unwrap();
        is(&mut c, "log.join()", "");
    });
}

#[test]
fn argument_validation() {
    big_stack(|| {
        let (_f, mut c) = ready();
        assert!(
            thrown(&mut c, "byId('btn').addEventListener('e')").contains("2 arguments required")
        );
        assert!(thrown(&mut c, "byId('btn').addEventListener()").contains("2 arguments required"));
        assert!(
            thrown(&mut c, "byId('btn').removeEventListener('e')").contains("2 arguments required")
        );
        assert!(
            thrown(&mut c, "byId('btn').addEventListener('e', 5)").contains("not of type 'Object'")
        );
        assert!(
            thrown(&mut c, "byId('btn').addEventListener('e', 'str')")
                .contains("not of type 'Object'")
        );
        // null and undefined callbacks are ignored.
        c.eval("byId('btn').addEventListener('e', null); byId('btn').addEventListener('e', undefined);")
            .unwrap();
        assert_eq!(c.tracked_listeners(), 0);
        // The type is converted with ToString.
        c.eval("byId('btn').addEventListener(12, function () { log.push('n'); }); byId('btn').dispatchEvent(new Event(12));")
            .unwrap();
        is(&mut c, "log.join()", "n");
        // dispatchEvent wants an Event.
        assert!(thrown(&mut c, "byId('btn').dispatchEvent()").contains("not of type 'Event'"));
        assert!(
            thrown(&mut c, "byId('btn').dispatchEvent({ type: 'e' })")
                .contains("not of type 'Event'")
        );
        assert!(thrown(&mut c, "byId('btn').dispatchEvent(null)").contains("not of type 'Event'"));
        assert!(
            thrown(
                &mut c,
                "byId('btn').addEventListener('sig', () => {}, {signal:{}})"
            )
            .contains("TypeError")
        );
        is(&mut c, "log.join()", "n");
    });
}

#[test]
fn listener_signal_matches_chromium() {
    big_stack(|| {
        let (_f, mut c) = ready();
        is(
            &mut c,
            include_str!("../../../tests/compat/event-signals.js"),
            "root,dependent,source,dependent,any,object,during,TypeError,TypeError,TypeError,TypeError,capture,once,passive,signal",
        );
    });
}

#[test]
fn listener_signal_removal_tracks_the_registration_and_capture() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            r#"
            const c = new AbortController(), d = new AbortController();
            const btn = byId("btn"), f = e => log.push(e.currentTarget === window ? 'w':'b');
            const old = {signal:c.signal}, live = {signal:d.signal};
            btn.addEventListener("x", f, old);
            btn.removeEventListener("x", f);
            btn.addEventListener("x", f, live);
            btn.addEventListener("x", f, {capture:true,signal:c.signal});
            window.addEventListener("x", f, live);
            c.abort();
        "#,
        )
        .unwrap();
        c.collect_garbage();
        assert_eq!(c.tracked_listeners(), 2);
        c.eval(
            r#"
            btn.dispatchEvent(new Event('x',{bubbles:true}));
            d.abort();
            btn.dispatchEvent(new Event('x',{bubbles:true}));
        "#,
        )
        .unwrap();
        is(&mut c, "log.join()", "b,w");
        assert_eq!(c.tracked_listeners(), 0);
    });
}

#[test]
fn listener_signal_does_not_pin_a_collected_target() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            r#"
            const ctrl = new AbortController();
            (() => {
                const t = new EventTarget();
                t.addEventListener('x', () => log.push(t), {signal:ctrl.signal});
            })();
        "#,
        )
        .unwrap();
        c.collect_garbage();
        c.collect_garbage();
        assert_eq!(c.tracked_listeners(), 0);
        c.eval("ctrl.abort()").unwrap();
    });
}

#[test]
fn listener_signal_private_steps_ignore_replaced_methods_and_getters() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            r#"
            const ctrl = new AbortController(), signal = ctrl.signal;
            const trap = () => { throw Error("unexpected access") };
            Object.defineProperties(signal, {
                aborted:{get:trap}, reason:{get:trap}, addEventListener:{get:trap}
            });
            const b = byId("btn");
            b.addEventListener("x", () => log.push(1), {signal});
            b.addEventListener("x", () => log.push(2), {
                get signal() {ctrl.abort(); return signal}
            });
            b.dispatchEvent(new Event("x"));
        "#,
        )
        .unwrap();
        is(&mut c, "log.join()", "");
        assert_eq!(c.tracked_listeners(), 0);
    });
}

#[test]
fn listener_signal_cap_reuses_once_and_removed_slots() {
    big_stack(|| {
        let (_f, mut c) = ready();
        let n = lode_js::dom::MAX_LISTENERS_PER_TARGET;
        c.eval(
            r#"
            const a = new EventTarget(), b = new EventTarget();
            const c = new AbortController(), o = {signal:c.signal}, f = () => {};
            a.addEventListener("once", f, {once:true,signal:c.signal});
            b.addEventListener("two", f, o);
        "#,
        )
        .unwrap();
        c.eval(&format!(
            "for(let i=2;i<{n};i++)a.addEventListener('x',()=>{{}},o)"
        ))
        .unwrap();
        c.eval("b.addEventListener('two', f, o)").unwrap();
        assert!(thrown(&mut c, "b.addEventListener('more', f, o)").contains("QuotaExceededError"));
        assert_eq!(c.tracked_listeners(), n);
        c.eval(
            r#"
            a.dispatchEvent(new Event("once"));
            b.addEventListener("more", f, o);
            b.removeEventListener("two", f);
            b.addEventListener("other", f, o);
        "#,
        )
        .unwrap();
        assert_eq!(c.tracked_listeners(), n);
        c.eval("c.abort()").unwrap();
        assert_eq!(c.tracked_listeners(), 0);
    });
}

#[test]
fn stop_propagation_and_stop_immediate_propagation() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var mid = byId('mid');\
             byId('outer').addEventListener('e', function () { log.push('outer'); });\
             mid.addEventListener('e', function (e) { log.push('mid1'); e.stopPropagation(); });\
             mid.addEventListener('e', function () { log.push('mid2'); });\
             byId('btn').dispatchEvent(new Event('e', { bubbles: true }));",
        )
        .unwrap();
        // The rest of the target's listeners still run; the ancestors do not.
        is(&mut c, "log.join()", "mid1,mid2");
        c.eval(
            "log.length = 0; mid.addEventListener('f', function (e) { log.push('m1'); e.stopImmediatePropagation(); });\
             mid.addEventListener('f', function () { log.push('m2'); });\
             byId('outer').addEventListener('f', function () { log.push('o'); });\
             byId('btn').dispatchEvent(new Event('f', { bubbles: true }));",
        )
        .unwrap();
        is(&mut c, "log.join()", "m1");
        // Stopping in the capture phase keeps the target from seeing the event.
        c.eval(
            "log.length = 0; byId('outer').addEventListener('g', function (e) { log.push('cap'); e.stopPropagation(); }, true);\
             byId('btn').addEventListener('g', function () { log.push('target'); });\
             byId('btn').dispatchEvent(new Event('g', { bubbles: true }));",
        )
        .unwrap();
        is(&mut c, "log.join()", "cap");
        // cancelBubble reads and (set to true) stops propagation; the flag is reset after dispatch.
        c.eval(
            "log.length = 0; var seen;\
             mid.addEventListener('h', function (e) { seen = e.cancelBubble; e.cancelBubble = true; log.push(e.cancelBubble); });\
             byId('outer').addEventListener('h', function () { log.push('outer'); });\
             var ev = new Event('h', { bubbles: true }); byId('btn').dispatchEvent(ev);",
        )
        .unwrap();
        is(&mut c, "log.join()", "true");
        yes(&mut c, "seen === false && ev.cancelBubble === false");
        // After dispatch the same event can be dispatched again, and propagates fully.
        c.eval("log.length = 0; byId('btn').dispatchEvent(ev);")
            .unwrap();
        is(&mut c, "log.join()", "true");
    });
}

#[test]
fn wheel_and_touch_listeners_on_the_window_document_and_body_default_to_passive() {
    big_stack(|| {
        let (_f, mut c) = ready();
        assert!(!c.has_blocking_wheel_listener());
        c.eval(
            "var cancel = function (e) { e.preventDefault(); log.push(e.type + ':' + e.defaultPrevented); };\
             window.addEventListener('wheel', cancel);\
             document.addEventListener('touchmove', cancel, {});\
             document.documentElement.addEventListener('mousewheel', cancel, true);",
        )
        .unwrap();
        assert!(!c.has_blocking_wheel_listener());
        yes(
            &mut c,
            "window.dispatchEvent(new Event('wheel', { cancelable: true }))\
             && document.dispatchEvent(new Event('touchmove', { cancelable: true }))",
        );
        is(&mut c, "log.join()", "wheel:false,touchmove:false");
        // Other targets and an explicit `passive: false` may cancel.
        c.eval("log.length = 0; byId('btn').addEventListener('wheel', cancel);")
            .unwrap();
        assert!(c.has_blocking_wheel_listener());
        yes(
            &mut c,
            "!byId('btn').dispatchEvent(new Event('wheel', { cancelable: true }))",
        );
        c.eval("byId('btn').removeEventListener('wheel', cancel);")
            .unwrap();
        assert!(!c.has_blocking_wheel_listener());
        c.eval("window.addEventListener('wheel', cancel, { passive: false, capture: true });")
            .unwrap();
        assert!(c.has_blocking_wheel_listener());
        c.eval(
            "window.removeEventListener('wheel', cancel, true); window.onwheel = function () {};",
        )
        .unwrap();
        // Event handlers are never passive.
        assert!(c.has_blocking_wheel_listener());
        c.eval("window.onwheel = null;").unwrap();
        assert!(!c.has_blocking_wheel_listener());
    });
}

#[test]
fn prevent_default_cancelable_and_passive() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval("var t = byId('btn');").unwrap();
        // Cancelable event: preventDefault sets the flag and dispatchEvent returns false.
        c.eval("t.addEventListener('e', function (e) { e.preventDefault(); log.push(e.defaultPrevented, e.returnValue); });")
            .unwrap();
        yes(
            &mut c,
            "t.dispatchEvent(new Event('e', { cancelable: true })) === false",
        );
        is(&mut c, "log.join()", "true,false");
        // Not cancelable: ignored.
        c.eval("log.length = 0;").unwrap();
        yes(&mut c, "t.dispatchEvent(new Event('e')) === true");
        is(&mut c, "log.join()", "false,true");
        // Passive listeners cannot cancel; later non-passive ones still can.
        c.eval(
            "var p = byId('mid'); log.length = 0;\
             p.addEventListener('p', function (e) { e.preventDefault(); log.push('passive:' + e.defaultPrevented); }, { passive: true });\
             p.addEventListener('p', function (e) { log.push('active:' + e.defaultPrevented); });",
        )
        .unwrap();
        yes(
            &mut c,
            "p.dispatchEvent(new Event('p', { cancelable: true })) === true",
        );
        is(&mut c, "log.join()", "passive:false,active:false");
        c.eval("log.length = 0; var q = byId('other'); q.addEventListener('q', function (e) { e.preventDefault(); log.push(e.defaultPrevented); }, { passive: false });")
            .unwrap();
        yes(
            &mut c,
            "q.dispatchEvent(new Event('q', { cancelable: true })) === false",
        );
        // returnValue = false is preventDefault; true does nothing.
        c.eval("var r = byId('other'); r.addEventListener('r', function (e) { e.returnValue = true; log.push(e.defaultPrevented); e.returnValue = false; log.push(e.defaultPrevented); });")
            .unwrap();
        c.eval("log.length = 0;").unwrap();
        yes(
            &mut c,
            "r.dispatchEvent(new Event('r', { cancelable: true })) === false",
        );
        is(&mut c, "log.join()", "false,true");
        // The canceled flag survives the dispatch.
        c.eval("var ev = new Event('z', { cancelable: true }); ev.preventDefault();")
            .unwrap();
        yes(
            &mut c,
            "ev.defaultPrevented === true && ev.returnValue === false",
        );
    });
}

#[test]
fn listener_objects_with_handle_event() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var obj = { handleEvent: function (e) { log.push(this === obj, e.type); } };\
             byId('btn').addEventListener('e', obj);\
             byId('btn').dispatchEvent(new Event('e'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "true,e");
        // `handleEvent` is looked up when the event arrives, not when the listener is added.
        c.eval("log.length = 0; obj.handleEvent = function () { log.push('replaced'); }; byId('btn').dispatchEvent(new Event('e'));")
            .unwrap();
        is(&mut c, "log.join()", "replaced");
        // No callable `handleEvent`: reported as an error, dispatch goes on.
        c.eval(
            "log.length = 0; var bad = {}; byId('btn').addEventListener('e', bad);\
             byId('btn').addEventListener('e', function () { log.push('after'); });\
             byId('btn').dispatchEvent(new Event('e'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "replaced,after");
        let r = c.take_event_reports();
        assert_eq!(r.errors.len(), 1, "{r:?}");
        assert!(r.errors[0].contains("handleEvent"), "{r:?}");
        // A callable object (a function with properties) is called as a function, `this` is the
        // current target.
        c.eval("log.length = 0; var fn = function () { log.push(this === byId('mid')); }; fn.handleEvent = function () { log.push('wrong'); }; byId('mid').addEventListener('m', fn); byId('mid').dispatchEvent(new Event('m'));")
            .unwrap();
        is(&mut c, "log.join()", "true");
        // `this` of an arrow function is lexical.
        c.eval("log.length = 0; var th = this; byId('mid').addEventListener('arrow', () => { log.push(this === th); }); byId('mid').dispatchEvent(new Event('arrow'));")
            .unwrap();
        is(&mut c, "log.join()", "true");
    });
}

#[test]
fn a_throwing_listener_is_reported_and_dispatch_continues() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var t = byId('btn');\
             t.addEventListener('e', function () { log.push(1); throw new Error('boom'); });\
             t.addEventListener('e', function () { log.push(2); null.x; });\
             t.addEventListener('e', function () { log.push(3); throw 7; });\
             byId('outer').addEventListener('e', function () { log.push(4); });\
             var r = t.dispatchEvent(new Event('e', { bubbles: true, cancelable: true }));",
        )
        .unwrap();
        is(&mut c, "log.join()", "1,2,3,4");
        yes(&mut c, "r === true");
        let r = c.take_event_reports();
        assert_eq!(r.errors.len(), 3, "{r:?}");
        assert!(r.errors[0].contains("boom"), "{r:?}");
        assert!(!r.handler_blocked);
        // Taking clears.
        assert_eq!(c.take_event_reports(), Default::default());
        // The context is fine.
        num(&mut c, "1 + 1", 2.0);
    });
}

#[test]
fn reports_are_capped() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var t = byId('btn'); t.addEventListener('e', function () { throw new Error('x'); });\
             for (var i = 0; i < 100; i++) t.dispatchEvent(new Event('e'));",
        )
        .unwrap();
        let r = c.take_event_reports();
        assert_eq!(r.errors.len(), lode_js::dom::MAX_PENDING_REPORTS);
        assert_eq!(r.dropped, 100 - lode_js::dom::MAX_PENDING_REPORTS);
    });
}

#[test]
fn dispatch_preconditions() {
    big_stack(|| {
        let (_f, mut c) = ready();
        // Dispatching an event that is being dispatched.
        c.eval(
            "var t = byId('btn'); var err;\
             t.addEventListener('e', function (e) { try { t.dispatchEvent(e); } catch (x) { err = x; } });\
             t.dispatchEvent(new Event('e'));",
        )
        .unwrap();
        yes(
            &mut c,
            "err instanceof DOMException && err.name === 'InvalidStateError' && err.code === 11",
        );
        // Once finished it can be dispatched again, also at another target.
        c.eval("var ev = new Event('again'); t.addEventListener('again', function () { log.push('t'); }); byId('mid').addEventListener('again', function () { log.push('mid'); }); t.dispatchEvent(ev); byId('mid').dispatchEvent(ev);")
            .unwrap();
        is(&mut c, "log.join()", "t,mid");
        yes(&mut c, "ev.target === byId('mid')");
    });
}

#[test]
fn nested_dispatch_works_and_is_capped() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var t = byId('btn'); var depth = 0, max = 0;\
             t.addEventListener('n', function () {\
               depth++; max = Math.max(max, depth);\
               if (depth < 4) t.dispatchEvent(new Event('n'));\
               depth--;\
             });\
             t.dispatchEvent(new Event('n'));",
        )
        .unwrap();
        num(&mut c, "max", 4.0);
        // Unbounded nesting hits the cap with a QuotaExceededError (caught here), well before the
        // recursion limit of the context.
        c.eval(
            "var deepest = 0, qe = null; var u = byId('mid');\
             u.addEventListener('d', function () {\
               deepest++;\
               try { u.dispatchEvent(new Event('d')); } catch (e) { qe = e; }\
             });\
             u.dispatchEvent(new Event('d'));",
        )
        .unwrap();
        num(&mut c, "deepest", lode_js::dom::MAX_DISPATCH_DEPTH as f64);
        yes(
            &mut c,
            "qe instanceof DOMException && qe.name === 'QuotaExceededError'",
        );
        // After the unwinding the machinery is in a clean state.
        c.eval("log.length = 0; u.addEventListener('ok', function () { log.push('ok'); }); u.dispatchEvent(new Event('ok'));")
            .unwrap();
        is(&mut c, "log.join()", "ok");
    });
}

#[test]
fn composed_path_lists_the_path_during_dispatch() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var path; byId('mid').addEventListener('p', function (e) { path = e.composedPath(); });\
             byId('btn').dispatchEvent(new Event('p', { bubbles: true }));",
        )
        .unwrap();
        yes(
            &mut c,
            "path.length === 7 && path[0] === byId('btn') && path[1] === byId('mid') \
             && path[2] === byId('outer') && path[3] === byId('body') \
             && path[4].nodeName === 'HTML' && path[5] === document && path[6] === window",
        );
        // Outside a dispatch it is empty.
        yes(&mut c, "new Event('x').composedPath().length === 0");
    });
}

// ---- the event interfaces ----

#[test]
fn event_constructor_and_members() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var e = new Event('foo'); e.type === 'foo' && e.bubbles === false && e.cancelable === false \
             && e.composed === false && e.defaultPrevented === false && e.isTrusted === false \
             && e.target === null && e.currentTarget === null && e.srcElement === null \
             && e.eventPhase === 0 && typeof e.timeStamp === 'number' && e.timeStamp >= 0 \
             && e.returnValue === true && e.cancelBubble === false",
        );
        yes(
            &mut c,
            "var f = new Event('x', { bubbles: 1, cancelable: 'yes', composed: true }); \
             f.bubbles === true && f.cancelable === true && f.composed === true",
        );
        assert!(thrown(&mut c, "new Event()").contains("1 argument required"));
        assert!(thrown(&mut c, "Event('a')").contains("new"));
        assert!(thrown(&mut c, "new Event('a', 5)").contains("dictionary"));
        yes(
            &mut c,
            "new Event(undefined).type === 'undefined' && new Event(null, null).type === 'null'",
        );
        // initEvent (legacy) works on an event that is not being dispatched.
        yes(
            &mut c,
            "var g = new Event('a'); g.initEvent('b', true, true); g.type === 'b' && g.bubbles && g.cancelable",
        );
        // Wrong receivers.
        assert!(
            thrown(
                &mut c,
                "Object.getOwnPropertyDescriptor(Event.prototype, 'type').get.call({})"
            )
            .contains("Illegal invocation")
        );
        assert!(
            thrown(&mut c, "Event.prototype.preventDefault.call({})")
                .contains("Illegal invocation")
        );
        assert!(
            thrown(&mut c, "Event.prototype.composedPath.call(null)")
                .contains("Illegal invocation")
        );
        // Subclassing through `extends`.
        c.eval("class MyEvent extends Event { constructor(t) { super(t, { bubbles: true }); this.extra = 5; } }")
            .unwrap();
        yes(
            &mut c,
            "var me = new MyEvent('m'); me instanceof Event && me instanceof MyEvent && me.bubbles && me.extra === 5",
        );
        // Timestamps do not go backwards.
        yes(
            &mut c,
            "var t1 = new Event('a').timeStamp; var t2 = new Event('a').timeStamp; t2 >= t1",
        );
    });
}

#[test]
fn custom_event_carries_detail() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var d = { a: 1 }; var e = new CustomEvent('c', { detail: d, bubbles: true }); \
             e instanceof Event && e instanceof CustomEvent && e.detail === d && e.bubbles && e.type === 'c'",
        );
        yes(&mut c, "new CustomEvent('c').detail === null");
        c.eval("byId('outer').addEventListener('c', function (e) { log.push(e.detail.n); }); byId('btn').dispatchEvent(new CustomEvent('c', { detail: { n: 42 }, bubbles: true }));")
            .unwrap();
        is(&mut c, "log.join()", "42");
        // The detail getter is not on plain events.
        assert!(thrown(&mut c, "Object.getOwnPropertyDescriptor(CustomEvent.prototype, 'detail').get.call(new Event('x'))").contains("Illegal invocation"));
        // It survives collections.
        c.eval("var kept = new CustomEvent('k', { detail: { s: 'live' } });")
            .unwrap();
        c.collect_garbage();
        is(&mut c, "kept.detail.s", "live");
    });
}

#[test]
fn ui_mouse_keyboard_focus_input_events() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var u = new UIEvent('u', { detail: 3, view: window }); \
             u instanceof Event && u instanceof UIEvent && u.detail === 3 && u.view === window",
        );
        yes(
            &mut c,
            "new UIEvent('u').view === null && new UIEvent('u').detail === 0",
        );
        assert!(thrown(&mut c, "new UIEvent('u', { view: {} })").contains("Window"));
        yes(
            &mut c,
            "var m = new MouseEvent('click', { clientX: 10.5, clientY: 20, screenX: 1, screenY: 2, \
               button: 2, buttons: 4, ctrlKey: true, altKey: true, bubbles: true, detail: 2, \
               relatedTarget: byId('btn') }); \
             m instanceof UIEvent && m instanceof MouseEvent && m.clientX === 10.5 && m.clientY === 20 \
             && m.screenX === 1 && m.screenY === 2 && m.button === 2 && m.buttons === 4 \
             && m.ctrlKey && m.altKey && !m.shiftKey && !m.metaKey && m.detail === 2 \
             && m.relatedTarget === byId('btn') && m.bubbles",
        );
        yes(
            &mut c,
            "new MouseEvent('x').relatedTarget === null && new MouseEvent('x').button === 0",
        );
        assert!(
            thrown(&mut c, "new MouseEvent('x', { relatedTarget: {} })").contains("EventTarget")
        );
        yes(
            &mut c,
            "var k = new KeyboardEvent('keydown', { key: 'a', code: 'KeyA', location: 1, repeat: true, \
               isComposing: true, shiftKey: true, metaKey: true }); \
             k instanceof UIEvent && k.key === 'a' && k.code === 'KeyA' && k.location === 1 && k.repeat \
             && k.isComposing && k.shiftKey && k.metaKey && !k.ctrlKey && !k.altKey \
             && KeyboardEvent.DOM_KEY_LOCATION_NUMPAD === 3",
        );
        yes(
            &mut c,
            "var k0 = new KeyboardEvent('keyup'); k0.key === '' && k0.code === '' && k0.location === 0 && !k0.repeat",
        );
        yes(
            &mut c,
            "var fe = new FocusEvent('focus', { relatedTarget: byId('mid') }); \
             fe instanceof UIEvent && fe.relatedTarget === byId('mid') && fe.bubbles === false",
        );
        yes(&mut c, "new FocusEvent('blur').relatedTarget === null");
        yes(
            &mut c,
            "var ie = new InputEvent('input', { data: 'x', inputType: 'insertText', isComposing: true }); \
             ie instanceof UIEvent && ie.data === 'x' && ie.inputType === 'insertText' && ie.isComposing",
        );
        yes(
            &mut c,
            "var i0 = new InputEvent('input'); i0.data === null && i0.inputType === '' && !i0.isComposing",
        );
        // Members of one interface are not on another.
        assert!(thrown(&mut c, "Object.getOwnPropertyDescriptor(MouseEvent.prototype, 'clientX').get.call(new KeyboardEvent('x'))").contains("Illegal invocation"));
        assert!(thrown(&mut c, "Object.getOwnPropertyDescriptor(UIEvent.prototype, 'detail').get.call(new Event('x'))").contains("Illegal invocation"));
        assert!(thrown(&mut c, "Object.getOwnPropertyDescriptor(KeyboardEvent.prototype, 'key').get.call(new MouseEvent('x'))").contains("Illegal invocation"));
        // A dictionary member that throws propagates.
        assert!(
            thrown(
                &mut c,
                "new MouseEvent('x', { get clientX() { throw new RangeError('bad'); } })"
            )
            .contains("bad")
        );
        // Prototype chains.
        yes(
            &mut c,
            "Object.getPrototypeOf(MouseEvent.prototype) === UIEvent.prototype \
             && Object.getPrototypeOf(UIEvent.prototype) === Event.prototype \
             && Object.getPrototypeOf(CustomEvent.prototype) === Event.prototype \
             && Object.getPrototypeOf(KeyboardEvent) === UIEvent",
        );
    });
}

// ---- storage and the garbage collector ----

#[test]
fn listeners_survive_the_wrapper_being_collected() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "byId('btn').addEventListener('e', function (e) { log.push('btn:' + e.target.getAttribute('id')); });\
             byId('outer').addEventListener('e', function () { log.push('outer'); });",
        )
        .unwrap();
        // No reference to any wrapper is left: they are collected and swept.
        c.collect_garbage();
        c.collect_garbage();
        assert_eq!(c.listener_store_counts(), (2, 2));
        // New wrappers see the same listeners.
        c.eval("byId('btn').dispatchEvent(new Event('e', { bubbles: true }));")
            .unwrap();
        is(&mut c, "log.join()", "btn:btn,outer");
    });
}

#[test]
fn listeners_of_freed_nodes_are_dropped() {
    big_stack(|| {
        let (f, mut c) = ready();
        // A detached element with a listener that does not capture it.
        c.eval(
            "var el = document.createElement('div'); var n = 0;\
             el.addEventListener('e', function () { n++; });\
             el.addEventListener('e2', function () { n++; });\
             var keep = byId('btn'); keep.addEventListener('e', function () {});",
        )
        .unwrap();
        assert_eq!(c.tracked_listeners(), 3);
        assert_eq!(c.listener_store_counts(), (2, 3));
        // While the wrapper lives, the node and its listeners stay.
        c.collect_garbage();
        f.doc.borrow_mut().collect();
        assert_eq!(c.listener_store_counts(), (2, 3));
        // Drop the only reference: the wrapper dies, the pin goes at the sweep, the host frees the
        // node, and the next sweep drops its listeners.
        c.eval("el = null;").unwrap();
        c.collect_garbage();
        assert!(
            f.doc.borrow_mut().collect() >= 1,
            "the detached element is freed"
        );
        c.collect_garbage();
        assert_eq!(c.listener_store_counts(), (1, 1));
        assert_eq!(c.tracked_listeners(), 1);
        // The attached node was never freed and kept its listener.
        c.eval("keep.dispatchEvent(new Event('e'));").unwrap();
    });
}

#[test]
fn a_node_a_script_reaches_keeps_its_listeners_through_collections() {
    big_stack(|| {
        let (f, mut c) = ready();
        c.eval(
            "var kept = document.createElement('div'); kept.addEventListener('e', function () { log.push('kept'); });",
        )
        .unwrap();
        for _ in 0..3 {
            c.collect_garbage();
            f.doc.borrow_mut().collect();
        }
        c.eval("kept.dispatchEvent(new Event('e'));").unwrap();
        is(&mut c, "log.join()", "kept");
    });
}

#[test]
fn standalone_targets_give_their_listeners_back() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var t = new EventTarget(); t.addEventListener('a', function () {}); t.addEventListener('b', function () {});",
        )
        .unwrap();
        assert_eq!(c.tracked_listeners(), 2);
        // They are not in the node store.
        assert_eq!(c.listener_store_counts(), (0, 0));
        c.eval("t = null;").unwrap();
        c.collect_garbage();
        assert_eq!(c.tracked_listeners(), 0);
    });
}

#[test]
fn removing_listeners_gives_the_budget_back() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval("var f = function () {}; byId('btn').addEventListener('e', f);")
            .unwrap();
        assert_eq!(c.tracked_listeners(), 1);
        c.eval("byId('btn').removeEventListener('e', f);").unwrap();
        assert_eq!(c.tracked_listeners(), 0);
        // `once` listeners count down when they run.
        c.eval("byId('btn').addEventListener('e', function () {}, { once: true }); byId('btn').dispatchEvent(new Event('e'));")
            .unwrap();
        assert_eq!(c.tracked_listeners(), 0);
    });
}

#[test]
fn listener_caps() {
    big_stack(|| {
        let (_f, mut c) = ready();
        // Per target.
        let per = lode_js::dom::MAX_LISTENERS_PER_TARGET;
        c.eval(&format!(
            "var t = byId('btn'); var err = null; for (var i = 0; i < {}; i++) {{ \
               try {{ t.addEventListener('e', function () {{}}); }} catch (e) {{ err = e; break; }} }}",
            per + 5
        ))
        .unwrap();
        yes(
            &mut c,
            "err instanceof DOMException && err.name === 'QuotaExceededError'",
        );
        assert_eq!(c.tracked_listeners(), per);
        // Other targets are unaffected.
        c.eval("byId('mid').addEventListener('e', function () {});")
            .unwrap();
        // Type length.
        let long = "x".repeat(lode_js::dom::MAX_EVENT_TYPE_BYTES + 1);
        assert!(
            thrown(
                &mut c,
                &format!("byId('mid').addEventListener('{long}', function () {{}})")
            )
            .contains("QuotaExceededError")
        );
        let ok = "x".repeat(lode_js::dom::MAX_EVENT_TYPE_BYTES);
        c.eval(&format!(
            "byId('mid').addEventListener('{ok}', function () {{}})"
        ))
        .unwrap();
    });
}

#[test]
fn total_listener_cap() {
    big_stack(|| {
        let (_f, mut c) = ready();
        // Spread over standalone targets so that no per-target cap interferes. The loop-iteration
        // limit is per call frame, so one script per target.
        let total = lode_js::dom::MAX_LISTENERS_TOTAL;
        let per = lode_js::dom::MAX_LISTENERS_PER_TARGET;
        let targets = total / per + 2;
        let mut added = 0usize;
        let mut hit = false;
        c.eval("var keepers = [];").unwrap();
        for _ in 0..targets {
            let r = c.eval(&format!(
                "var tt = new EventTarget(); keepers.push(tt); var made = 0; \
                 try {{ for (var i = 0; i < {per}; i++) {{ tt.addEventListener('e', function () {{}}); made++; }} }} \
                 catch (e) {{ made = -made - 1; }} made"
            ));
            match r {
                Ok(Value::Number(n)) if n >= 0.0 => added += n as usize,
                Ok(Value::Number(n)) => {
                    added += (-n - 1.0) as usize;
                    hit = true;
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(hit, "the total cap was never hit ({added} listeners)");
        assert_eq!(added, total);
        assert_eq!(c.tracked_listeners(), total);
    });
}

// ---- runaways ----

#[test]
fn a_runaway_listener_hits_the_limit_and_leaves_a_clean_state() {
    big_stack(|| {
        let (_f, mut c) = ready_loop_limited();
        c.eval(
            "var t = byId('btn'); t.addEventListener('spin', function () { while (true) {} });\
             var ev = new Event('spin');",
        )
        .unwrap();
        assert_eq!(
            c.eval("t.dispatchEvent(ev)"),
            Err(JsError::LimitExceeded(LimitKind::LoopIteration))
        );
        assert!(!c.is_poisoned());
        // The aborted dispatch was cleaned up: the same event can be dispatched again, and the
        // depth counter is back to zero.
        yes(&mut c, "ev.eventPhase === 0 && ev.currentTarget === null");
        c.eval("t.addEventListener('ok', function () { log.push('ok'); }); t.dispatchEvent(new Event('ok'));")
            .unwrap();
        is(&mut c, "log.join()", "ok");
        assert_eq!(
            c.eval("t.dispatchEvent(ev)"),
            Err(JsError::LimitExceeded(LimitKind::LoopIteration))
        );
    });
}

#[test]
fn a_listener_runs_under_the_deadline() {
    big_stack(|| {
        let f = fixture();
        let mut c = JsContext::new(Limits {
            loop_iteration_limit: u64::MAX,
            deadline: Some(std::time::Duration::from_millis(100)),
            ..Limits::default()
        });
        c.attach_document(f.doc.clone()).unwrap();
        c.eval(
            "document.getElementById('btn').addEventListener('spin', function () { while (true) {} });",
        )
        .unwrap();
        // The listener is called from bytecode of the driver, so the budgeted evaluation can stop
        // it (a native `call` would not be interruptible).
        assert_eq!(
            c.eval("document.getElementById('btn').dispatchEvent(new Event('spin'))"),
            Err(JsError::DeadlineExceeded)
        );
        assert!(c.is_poisoned());
        // The host entry also refuses afterwards.
        let r = c.dispatch_event(HostTarget::Node(f.btn), &HostEvent::new("spin", true, true));
        assert_eq!(r, Err(JsError::Poisoned));
    });
}

#[test]
fn recursion_through_listeners_is_stopped_by_the_dispatch_depth() {
    big_stack(|| {
        let f = fixture();
        let mut c = JsContext::new(Limits::default());
        c.attach_document(f.doc.clone()).unwrap();
        // Every listener dispatches another event; the dispatch depth is capped.
        c.eval(
            "var n = 0, t = document.getElementById('btn'); t.addEventListener('d', function () { n++; t.dispatchEvent(new Event('d')); });",
        )
        .unwrap();
        assert_eq!(
            c.eval("t.dispatchEvent(new Event('d'))"),
            Ok(Value::Bool(true))
        );
        assert_eq!(c.eval("n"), Ok(Value::Number(100.0)));
    });
}

// ---- event handlers ----

#[test]
fn handler_properties() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var b = byId('btn'); b.onclick === null && document.onclick === null && window.onclick === null",
        );
        c.eval("b.onclick = function (e) { log.push('prop', this === b, e.type); }; b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "prop,true,click");
        // Reading returns the function; assigning a non-callable clears it.
        yes(&mut c, "typeof b.onclick === 'function'");
        c.eval("log.length = 0; var keep = b.onclick; b.onclick = 5; b.dispatchEvent(new Event('click'));")
            .unwrap();
        yes(&mut c, "b.onclick === null && log.length === 0");
        c.eval("b.onclick = {}; ").unwrap();
        yes(&mut c, "b.onclick === null");
        c.eval("b.onclick = keep; b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "prop,true,click");
        // Document and window.
        c.eval("log.length = 0; document.onkeydown = function () { log.push('doc'); }; window.onkeydown = function () { log.push('win'); }; byId('btn').dispatchEvent(new Event('keydown', { bubbles: true }));")
            .unwrap();
        is(&mut c, "log.join()", "doc,win");
        // A bare assignment reaches window's accessor.
        c.eval("log.length = 0; onmouseup = function () { log.push('bare'); }; window.dispatchEvent(new Event('mouseup'));")
            .unwrap();
        is(&mut c, "log.join()", "bare");
        yes(
            &mut c,
            "typeof window.onmouseup === 'function' && onmouseup === window.onmouseup",
        );
        // They are accessors on the prototypes, enumerable and configurable like WebIDL ones.
        yes(
            &mut c,
            "var d = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'onclick'); \
             typeof d.get === 'function' && typeof d.set === 'function' && d.enumerable && d.configurable",
        );
        // Not on plain Elements or other nodes.
        yes(
            &mut c,
            "!('onclick' in Text.prototype) && !('onclick' in Element.prototype)",
        );
        assert!(thrown(&mut c, "Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'onclick').get.call(document.createTextNode('x'))").contains("Illegal invocation"));
        assert!(
            thrown(
                &mut c,
                "Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'onclick').get.call({})"
            )
            .contains("Illegal invocation")
        );
    });
}

#[test]
fn handler_return_false_cancels() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval("var b = byId('btn'); b.onclick = function () { return false; };")
            .unwrap();
        yes(
            &mut c,
            "b.dispatchEvent(new Event('click', { cancelable: true })) === false",
        );
        // Not for other return values, nor a non-cancelable event.
        c.eval("b.onclick = function () { return 0; };").unwrap();
        yes(
            &mut c,
            "b.dispatchEvent(new Event('click', { cancelable: true })) === true",
        );
        c.eval("b.onclick = function () { return false; };")
            .unwrap();
        yes(&mut c, "b.dispatchEvent(new Event('click')) === true");
        // A listener added with addEventListener that returns false does not cancel.
        c.eval("b.onclick = null; b.addEventListener('click', function () { return false; });")
            .unwrap();
        yes(
            &mut c,
            "b.dispatchEvent(new Event('click', { cancelable: true })) === true",
        );
    });
}

#[test]
fn handler_keeps_its_place_among_listeners() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval(
            "var b = byId('btn');\
             b.addEventListener('click', function () { log.push('first'); });\
             b.onclick = function () { log.push('handler'); };\
             b.addEventListener('click', function () { log.push('last'); });\
             b.dispatchEvent(new Event('click'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "first,handler,last");
        // Replacing the function keeps the place; clearing and setting again as well.
        c.eval("log.length = 0; b.onclick = function () { log.push('handler2'); }; b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "first,handler2,last");
        c.eval("log.length = 0; b.onclick = null; b.onclick = function () { log.push('handler3'); }; b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "first,handler3,last");
    });
}

fn with_handlers() -> (Fixture, JsContext) {
    let f = fixture();
    {
        let mut d = f.doc.borrow_mut();
        d.set_attribute(
            f.btn,
            "onclick",
            "log.push('attr:' + event.type + ':' + (this === document.getElementById('btn')))",
        );
        d.set_attribute(f.mid, "onkeydown", "return false");
        d.set_attribute(f.other, "onclick", "this is not ( javascript");
        d.set_attribute(f.body, "onload", "log.push('body-load')");
    }
    let mut c = ctx_with(&f);
    c.eval(PRELUDE).unwrap();
    (f, c)
}

#[test]
fn content_attribute_handlers_compile_lazily_with_event_in_scope() {
    big_stack(|| {
        let (_f, mut c) = with_handlers();
        c.eval("byId('btn').dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "attr:click:true");
        // `onclick` reads back as the compiled function.
        yes(&mut c, "typeof byId('btn').onclick === 'function'");
        yes(
            &mut c,
            "byId('mid').dispatchEvent(new Event('keydown', { cancelable: true })) === false",
        );
        // A handler that does not compile is reported, stays null, and does not stop anything.
        c.eval("log.length = 0; byId('other').dispatchEvent(new Event('click'));")
            .unwrap();
        let r = c.take_event_reports();
        assert_eq!(r.errors.len(), 1, "{r:?}");
        assert!(r.errors[0].contains("SyntaxError"), "{r:?}");
        yes(&mut c, "byId('other').onclick === null");
        // Reported once: it is not compiled again.
        c.eval("byId('other').dispatchEvent(new Event('click'));")
            .unwrap();
        assert!(c.take_event_reports().errors.is_empty());
    });
}

#[test]
fn content_attribute_handlers_keep_their_place_before_later_listeners() {
    big_stack(|| {
        let (_f, mut c) = with_handlers();
        // The listener is added by script after the page parsed the attribute: the attribute
        // came first.
        c.eval("var b = byId('btn'); b.addEventListener('click', function () { log.push('listener'); }); b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "attr:click:true,listener");
    });
}

#[test]
fn set_attribute_and_remove_attribute_replace_the_handler() {
    big_stack(|| {
        let (_f, mut c) = ready();
        c.eval("var b = byId('btn'); b.dispatchEvent(new Event('click'));")
            .unwrap();
        c.eval(
            "b.setAttribute('onclick', \"log.push('one')\"); b.dispatchEvent(new Event('click'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "one");
        c.eval("log.length = 0; b.setAttribute('onclick', \"log.push('two')\"); b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "two");
        // An attribute set after the IDL property replaces it.
        c.eval("log.length = 0; b.onclick = function () { log.push('prop'); }; b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "prop");
        c.eval("log.length = 0; b.setAttribute('onclick', \"log.push('three')\"); b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "three");
        c.eval(
            "log.length = 0; b.removeAttribute('onclick'); b.dispatchEvent(new Event('click'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "");
        yes(&mut c, "b.onclick === null");
        // Attributes that are not handlers (or handlers of events nobody dispatches) do nothing.
        c.eval("b.setAttribute('onunknown', 'x'); b.setAttribute('ONCLICK', \"log.push('upper')\"); b.dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "upper");
    });
}

#[test]
fn a_blocked_handler_is_reported_and_not_compiled() {
    big_stack(|| {
        let (_f, mut c) = with_handlers();
        c.set_inline_handlers_allowed(false);
        c.eval("byId('btn').dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "");
        let r = c.take_event_reports();
        assert!(r.handler_blocked, "{r:?}");
        assert!(r.errors.is_empty(), "{r:?}");
        yes(&mut c, "byId('btn').onclick === null");
        // A handler set from script is not inline script: it still works.
        c.eval("byId('btn').onclick = function () { log.push('prop'); }; byId('btn').dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "prop");
        // Allowed again: later attributes compile (the blocked one stays null).
        c.set_inline_handlers_allowed(true);
        c.eval("log.length = 0; byId('btn').setAttribute('onclick', \"log.push('ok')\"); byId('btn').dispatchEvent(new Event('click'));")
            .unwrap();
        is(&mut c, "log.join()", "ok");
    });
}

#[test]
fn handler_source_limits() {
    big_stack(|| {
        let (f, mut c) = ready();
        let n = Limits::default().max_nesting + 1;
        let deep = format!("{}1{}", "(".repeat(n), ")".repeat(n));
        f.doc.borrow_mut().set_attribute(f.btn, "onclick", deep);
        c.eval("byId('btn').dispatchEvent(new Event('click'));")
            .unwrap();
        let r = c.take_event_reports();
        assert_eq!(r.errors.len(), 1, "{r:?}");
        assert!(r.errors[0].contains("nests too deeply"), "{r:?}");
        let big = "a".repeat(Limits::default().max_source_bytes + 1);
        f.doc.borrow_mut().set_attribute(f.mid, "onclick", big);
        c.eval("byId('mid').dispatchEvent(new Event('click'));")
            .unwrap();
        assert_eq!(c.take_event_reports().errors.len(), 1);
    });
}

#[test]
fn body_load_reflects_to_window() {
    big_stack(|| {
        let (_f, mut c) = with_handlers();
        // The body's `onload` is window's.
        yes(&mut c, "typeof window.onload === 'function'");
        c.eval("window.dispatchEvent(new Event('load'));").unwrap();
        is(&mut c, "log.join()", "body-load");
        yes(&mut c, "byId('body').onload === window.onload");
        c.eval("log.length = 0; byId('body').onload = function () { log.push('assigned'); }; window.dispatchEvent(new Event('load'));")
            .unwrap();
        is(&mut c, "log.join()", "assigned");
        // Other events stay on the body.
        c.eval("log.length = 0; byId('body').setAttribute('onclick', \"log.push('body-click')\"); byId('btn').dispatchEvent(new Event('click', { bubbles: true }));")
            .unwrap();
        is(&mut c, "log.join()", "attr:click:true,body-click");
    });
}

// ---- the host entry ----

fn host_event(ty: &str, bubbles: bool, cancelable: bool) -> HostEvent {
    HostEvent::new(ty, bubbles, cancelable)
}

#[test]
fn the_host_dispatches_trusted_events() {
    big_stack(|| {
        let (f, mut c) = ready();
        c.eval(
            "byId('outer').addEventListener('click', function (e) { \
               log.push(e.type, e.isTrusted, e.target === byId('btn'), e.currentTarget === byId('outer'), \
                        e.eventPhase, e instanceof MouseEvent, e.clientX, e.button, e.ctrlKey, e.detail); });",
        )
        .unwrap();
        let ev = HostEvent {
            kind: HostEventKind::Mouse,
            client_x: 12.0,
            client_y: 7.0,
            button: 0,
            ctrl: true,
            detail: 1,
            ..host_event("click", true, true)
        };
        assert_eq!(c.dispatch_event(HostTarget::Node(f.btn), &ev), Ok(true));
        is(
            &mut c,
            "log.join()",
            "click,true,true,true,3,true,12,0,true,1",
        );
        // preventDefault makes the host see `false`.
        c.eval("byId('btn').addEventListener('click', function (e) { e.preventDefault(); });")
            .unwrap();
        assert_eq!(c.dispatch_event(HostTarget::Node(f.btn), &ev), Ok(false));
        // At the target itself the phase is AT_TARGET, and a bubbling event does not go down.
        c.eval("log.length = 0;").unwrap();
        assert_eq!(c.dispatch_event(HostTarget::Node(f.outer), &ev), Ok(true));
        is(
            &mut c,
            "log.join()",
            "click,true,false,true,2,true,12,0,true,1",
        );
        // A listener that cancels a non-cancelable event changes nothing.
        let nc = host_event("click", true, false);
        assert_eq!(c.dispatch_event(HostTarget::Node(f.btn), &nc), Ok(true));
        // Window as a target.
        c.eval("window.addEventListener('load', function (e) { log.push('load:' + (e.target === window)); });")
            .unwrap();
        c.eval("log.length = 0;").unwrap();
        assert_eq!(
            c.dispatch_event(HostTarget::Window, &host_event("load", false, false)),
            Ok(true)
        );
        is(&mut c, "log.join()", "load:true");
    });
}

#[test]
fn keyboard_and_focus_events_from_the_host() {
    big_stack(|| {
        let (f, mut c) = ready();
        c.eval(
            "byId('btn').addEventListener('keydown', function (e) { \
               log.push(e instanceof KeyboardEvent, e.key, e.code, e.repeat, e.shiftKey, e.location); });\
             byId('btn').addEventListener('focus', function (e) { \
               log.push(e instanceof FocusEvent, e.relatedTarget === byId('other'), e.bubbles); });",
        )
        .unwrap();
        let k = HostEvent {
            kind: HostEventKind::Keyboard,
            key: "Enter".into(),
            code: "Enter".into(),
            shift: true,
            repeat: true,
            ..host_event("keydown", true, true)
        };
        assert_eq!(c.dispatch_event(HostTarget::Node(f.btn), &k), Ok(true));
        let fe = HostEvent {
            kind: HostEventKind::Focus,
            related: Some(f.other),
            ..host_event("focus", false, false)
        };
        assert_eq!(c.dispatch_event(HostTarget::Node(f.btn), &fe), Ok(true));
        is(
            &mut c,
            "log.join()",
            "true,Enter,Enter,true,true,0,true,true,false",
        );
    });
}

#[test]
fn the_host_entry_skips_script_when_nobody_listens() {
    big_stack(|| {
        let (f, mut c) = ready();
        // No listeners: nothing runs, so not even a wrapper is made for the target.
        let before = c.tracked_wrappers();
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.btn), &host_event("click", true, true)),
            Ok(true)
        );
        assert_eq!(c.tracked_wrappers(), before);
        // A listener for another type does not make it run either.
        c.eval("byId('outer').addEventListener('other', function () { log.push('other'); });")
            .unwrap();
        let wrappers = c.tracked_wrappers();
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.btn), &host_event("click", true, true)),
            Ok(true)
        );
        assert_eq!(c.tracked_wrappers(), wrappers);
        is(&mut c, "log.join()", "");
        // A listener above that a non-bubbling event does not reach: the script runs (somebody on
        // the path listens) and the listener is not called.
        c.eval("byId('outer').addEventListener('click', function () { log.push('outer'); });")
            .unwrap();
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.btn), &host_event("click", false, true)),
            Ok(true)
        );
        is(&mut c, "log.join()", "");
        // A handler content attribute counts.
        f.doc
            .borrow_mut()
            .set_attribute(f.other, "onclick", "log.push('attr')");
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.other), &host_event("click", true, true)),
            Ok(true)
        );
        is(&mut c, "log.join()", "attr");
    });
}

#[test]
fn the_host_entry_errors_for_a_freed_target_and_works_without_a_document() {
    big_stack(|| {
        let (f, mut c) = ready();
        let gone = {
            let mut d = f.doc.borrow_mut();
            let n = d.create_element("i", vec![]);
            assert_eq!(d.collect(), 1);
            n
        };
        assert!(matches!(
            c.dispatch_event(HostTarget::Node(gone), &host_event("click", true, true)),
            Err(JsError::Thrown(m)) if m.contains("InvalidStateError")
        ));
        // A context without a document has nothing to dispatch at.
        let mut bare = JsContext::new(Limits::default());
        assert_eq!(
            bare.dispatch_event(HostTarget::Window, &host_event("load", false, false)),
            Ok(true)
        );
        assert_eq!(bare.take_event_reports(), Default::default());
        assert_eq!(bare.tracked_listeners(), 0);
    });
}

#[test]
fn host_dispatch_reports_listener_errors_and_continues() {
    big_stack(|| {
        let (f, mut c) = ready();
        c.eval(
            "byId('btn').addEventListener('click', function () { throw new TypeError('bad'); });\
             byId('btn').addEventListener('click', function () { log.push('next'); });",
        )
        .unwrap();
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.btn), &host_event("click", true, true)),
            Ok(true)
        );
        is(&mut c, "log.join()", "next");
        let r = c.take_event_reports();
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].contains("bad"));
    });
}

#[test]
fn host_dispatch_runs_under_the_limits() {
    big_stack(|| {
        let (f, mut c) = ready_loop_limited();
        c.eval("byId('btn').addEventListener('click', function () { while (true) {} });")
            .unwrap();
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.btn), &host_event("click", true, true)),
            Err(JsError::LimitExceeded(LimitKind::LoopIteration))
        );
        // The context is usable and the machinery clean.
        assert!(!c.is_poisoned());
        c.eval("byId('mid').addEventListener('ok', function () { log.push('ok'); });")
            .unwrap();
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.mid), &host_event("ok", true, true)),
            Ok(true)
        );
        is(&mut c, "log.join()", "ok");
    });
}

#[test]
fn listeners_see_dom_changes_the_script_makes() {
    big_stack(|| {
        let (f, mut c) = ready();
        f.doc.borrow_mut().enable_mutation_log();
        c.eval(
            "byId('btn').addEventListener('click', function () { \
               var p = document.createElement('i'); byId('other').appendChild(p); byId('other').setAttribute('class', 'hit'); });",
        )
        .unwrap();
        assert_eq!(
            c.dispatch_event(HostTarget::Node(f.btn), &host_event("click", true, true)),
            Ok(true)
        );
        assert!(f.doc.borrow().has_pending_mutations());
        assert_eq!(
            f.doc.borrow().element(f.other).unwrap().attr("class"),
            Some("hit")
        );
    });
}

#[test]
fn the_page_cannot_forge_a_host_dispatch_or_break_the_driver() {
    big_stack(|| {
        let (_f, mut c) = ready();
        // The entry exists as a global but does nothing without a prepared event.
        yes(
            &mut c,
            "typeof __lodeDispatchHost === 'function' && __lodeDispatchHost() === undefined",
        );
        // Replacing built-ins the driver uses does not affect dispatch.
        c.eval(
            "Function.prototype.bind = function () { throw new Error('tampered'); };\
             Function.prototype.call = function () { throw new Error('tampered'); };\
             byId('btn').addEventListener('e', function () { log.push('works'); });\
             byId('btn').dispatchEvent(new Event('e'));",
        )
        .unwrap();
        is(&mut c, "log.join()", "works");
    });
}

#[test]
fn pointer_and_wheel_inherit_mouse_fields_and_dispatch_path() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            r#"
            class Pen extends PointerEvent {}
            const pen=new Pen('pointerdown',{bubbles:true,clientX:7,clientY:9,ctrlKey:true,
                pointerId:41,pointerType:'pen',pressure:0.25,tiltX:-4,width:2,isPrimary:true});
            const btn=byId('btn');
            byId('outer').onpointerdown=e=>log.push(e.composedPath()[0]===btn);
            btn.dispatchEvent(pen);
            log[0] && pen.composedPath().length===0 && pen instanceof Pen &&
            pen instanceof MouseEvent && pen instanceof UIEvent && pen.pointerId===41 &&
            pen.pointerType==='pen' && pen.isPrimary && pen.pressure===0.25 && pen.tiltX===-4 &&
            pen.width===2 && pen.height===1 && pen.x===7 && pen.pageY===9 &&
            pen.getModifierState('Control') && !pen.getModifierState('Alt') && !pen.isTrusted
        "#,
        );
        yes(
            &mut c,
            r#"
            const wheel=new WheelEvent('wheel',{deltaX:-2.5,deltaY:3,deltaMode:WheelEvent.DOM_DELTA_LINE});
            wheel instanceof MouseEvent && wheel.deltaX===-2.5 && wheel.deltaY===3 &&
            wheel.deltaZ===0 && wheel.deltaMode===1 && wheel.DOM_DELTA_PAGE===2 &&
            new KeyboardEvent('keydown',{metaKey:true}).getModifierState('Meta')
        "#,
        );
        thrown(&mut c, "new WheelEvent('wheel',{deltaX:Infinity})");
        thrown(
            &mut c,
            "Object.getOwnPropertyDescriptor(PointerEvent.prototype,'pressure').get.call(wheel)",
        );
    });
}

#[test]
fn transition_events() {
    big_stack(|| {
        let (f, mut c) = ready();
        // The constructor reads `TransitionEventInit` (defaults 0 and empty strings).
        yes(
            &mut c,
            "var t = new TransitionEvent('transitionend', { propertyName: 'width', \
               elapsedTime: 0.5, pseudoElement: '::after', bubbles: true }); \
             t instanceof Event && t instanceof TransitionEvent && !(t instanceof UIEvent) \
             && t.propertyName === 'width' && t.elapsedTime === 0.5 \
             && t.pseudoElement === '::after' && t.bubbles && t.type === 'transitionend'",
        );
        yes(
            &mut c,
            "var t0 = new TransitionEvent('transitionrun'); t0.propertyName === '' \
             && t0.elapsedTime === 0 && t0.pseudoElement === '' && !t0.bubbles \
             && TransitionEvent.length === 1 \
             && Object.getPrototypeOf(TransitionEvent.prototype) === Event.prototype",
        );
        assert!(
            thrown(&mut c, "new TransitionEvent('x', { elapsedTime: NaN })").contains("finite")
        );
        assert!(thrown(&mut c, "new TransitionEvent()").contains("TypeError"));
        assert!(
            thrown(
                &mut c,
                "Object.getOwnPropertyDescriptor(TransitionEvent.prototype, 'propertyName')\
                 .get.call(new Event('x'))"
            )
            .contains("Illegal invocation")
        );
        // `class X extends TransitionEvent` works.
        yes(
            &mut c,
            "class T extends TransitionEvent {}; var x = new T('a', { propertyName: 'color' }); \
             x instanceof T && x.propertyName === 'color'",
        );
        // The host's transition events are `TransitionEvent` objects: the members are getters
        // on the prototype, not own properties.
        c.eval(
            "log.length = 0; byId('btn').addEventListener('transitionend', function (e) { \
               log.push(e instanceof TransitionEvent, e.propertyName, e.elapsedTime, \
                 JSON.stringify(e.pseudoElement), e.hasOwnProperty('propertyName'), e.isTrusted); });",
        )
        .unwrap();
        let te = HostEvent {
            transition: Some(("opacity".into(), 0.25)),
            ..host_event("transitionend", true, false)
        };
        assert_eq!(c.dispatch_event(HostTarget::Node(f.btn), &te), Ok(true));
        is(&mut c, "log.join()", "true,opacity,0.25,\"\",false,true");
        // A generated box's transition is dispatched at its element, with `pseudoElement`.
        c.eval("log.length = 0").unwrap();
        let te = HostEvent {
            transition: Some(("color".into(), 1.0)),
            pseudo_element: "::before".into(),
            ..host_event("transitionend", true, false)
        };
        assert_eq!(c.dispatch_event(HostTarget::Node(f.btn), &te), Ok(true));
        is(&mut c, "log.join()", "true,color,1,\"::before\",false,true");
    });
}

/// `AnimationEvent.animation` and `TransitionEvent.animation`: the init dictionaries accept an
/// `Animation` or null, default null, and reject anything else with a `TypeError`.
#[test]
fn transition_and_animation_events_carry_an_animation_member() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var a = new Animation(); \
             var t = new TransitionEvent('transitionend', {animation: a}); \
             var n = new AnimationEvent('animationend', {animation: a}); \
             t.animation === a && n.animation === a \
             && new TransitionEvent('x').animation === null \
             && new AnimationEvent('x').animation === null \
             && new TransitionEvent('x', {animation: null}).animation === null \
             && new AnimationEvent('x', {animation: null}).animation === null",
        );
        yes(
            &mut c,
            "class A extends Animation {}; var s = new A(); \
             new AnimationEvent('x', {animation: s}).animation === s",
        );
        for src in [
            "new TransitionEvent('x', {animation: {}})",
            "new TransitionEvent('x', {animation: 1})",
            "new AnimationEvent('x', {animation: 'a'})",
            "new AnimationEvent('x', {animation: Object.create(Animation.prototype)})",
            "new TransitionEvent('x', {animation: new KeyframeEffect(null, null)})",
        ] {
            assert!(
                thrown(&mut c, src).contains("TypeError"),
                "{src}: {}",
                thrown(&mut c, src)
            );
        }
        assert!(
            thrown(
                &mut c,
                "Object.getOwnPropertyDescriptor(AnimationEvent.prototype, 'animation')\
                 .get.call(new TransitionEvent('x'))"
            )
            .contains("Illegal invocation")
        );
        assert!(
            thrown(
                &mut c,
                "Object.getOwnPropertyDescriptor(TransitionEvent.prototype, 'animation')\
                 .get.call(new AnimationEvent('x'))"
            )
            .contains("Illegal invocation")
        );
    });
}

/// UI Events legacy `initCompositionEvent()` and `TextEvent` with `initTextEvent()`.
#[test]
fn composition_and_text_events_have_legacy_initialisers() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var ce = document.createEvent('CompositionEvent'); \
             ce.initCompositionEvent('compositionend', true, true, window, 'ab', 'en'); \
             var te = document.createEvent('TextEvent'); \
             te.initTextEvent('textInput', true, true, window, 'xy', 1); \
             var t2 = new TextEvent('textInput'); \
             [ce.type, ce.bubbles, ce.cancelable, ce.view === window, ce.data, \
              Object.getPrototypeOf(te) === TextEvent.prototype, te instanceof UIEvent, \
              te.type, te.view === window, te.data, t2.data === ''].join() \
             === 'compositionend,true,true,true,ab,true,true,textInput,true,xy,true'",
        );
        yes(
            &mut c,
            "var d = new CompositionEvent('a', {data: 'k'}); d.initCompositionEvent('b'); \
             d.type === 'b' && d.data === ''",
        );
        yes(
            &mut c,
            "var l = new CompositionEvent('late', {data: 'k'}); \
             document.body.addEventListener('late', e => e.initCompositionEvent('other', false, false, null, 'z')); \
             document.body.dispatchEvent(l); l.type === 'late' && l.data === 'k'",
        );
        assert!(thrown(&mut c, "ce.initCompositionEvent()").contains("1 argument required"));
        assert!(thrown(&mut c, "te.initTextEvent()").contains("1 argument required"));
        assert!(
            thrown(&mut c, "TextEvent.prototype.initTextEvent.call(ce, 'x')")
                .contains("Illegal invocation")
        );
        assert!(
            thrown(
                &mut c,
                "CompositionEvent.prototype.initCompositionEvent.call(te, 'x')"
            )
            .contains("Illegal invocation")
        );
    });
}

/// A storage host with one empty area, enough for `localStorage` brand checks.
struct TestStorage;

impl StorageHost for TestStorage {
    fn allowed(&self) -> bool {
        true
    }
    fn len(&self, _: lode_js::dom::storage::Area) -> Result<usize, StorageError> {
        Ok(0)
    }
    fn key(
        &self,
        _: lode_js::dom::storage::Area,
        _: usize,
    ) -> Result<Option<Vec<u16>>, StorageError> {
        Ok(None)
    }
    fn get(
        &self,
        _: lode_js::dom::storage::Area,
        _: &[u16],
    ) -> Result<Option<Vec<u16>>, StorageError> {
        Ok(None)
    }
    fn change(
        &self,
        _: lode_js::dom::storage::Area,
        _: lode_js::dom::storage::StorageChange<'_>,
    ) -> Result<(), StorageError> {
        Ok(())
    }
    fn cookie(&self, _: &url::Url) -> String {
        String::new()
    }
    fn set_cookie(&self, _: &url::Url, _: &str) {}
}

/// A fetch host that refuses every request; attaching it installs the fetch bindings.
struct NoNetwork;

impl lode_js::dom::fetch::FetchHost for NoNetwork {
    fn normalize(
        &self,
        _: &mut lode_js::dom::fetch::Request,
    ) -> Result<(), lode_js::dom::fetch::Failure> {
        Ok(())
    }
    fn start(
        &self,
        _: &Document,
        _: &url::Url,
        _: lode_js::dom::fetch::Request,
    ) -> Result<u64, lode_js::dom::fetch::Failure> {
        Err(lode_js::dom::fetch::Failure::Network)
    }
    fn abort(&self, _: u64) {}
}

/// A window host with a port id counter, enough for `MessageChannel`.
struct TestWindows {
    next: std::cell::Cell<u64>,
}

impl WindowsHost for TestWindows {
    fn own(&self) -> WindowId {
        1
    }
    fn open_ports(&self, _: Option<String>) -> Option<(u64, u64)> {
        let a = self.next.get() + 1;
        let b = a + 1;
        self.next.set(b);
        Some((a, b))
    }
    fn parent_of(&self, _: WindowId) -> Option<WindowId> {
        None
    }
    fn top(&self) -> WindowId {
        1
    }
    fn length_of(&self, _: WindowId) -> usize {
        0
    }
    fn closed(&self, _: WindowId) -> bool {
        false
    }
    fn content_window(&self, _: NodeId) -> Option<WindowId> {
        None
    }
    fn post(&self, _: WindowId, _: TargetOrigin, _: Message) {}
}

/// HTML §9.2.1 legacy `StorageEvent.prototype.initStorageEvent()`.
#[test]
fn storage_event_has_a_legacy_initialiser() {
    big_stack(|| {
        let f = fixture();
        let mut c = ctx_with(&f);
        c.attach_storage(Rc::new(TestStorage)).unwrap();
        c.eval(PRELUDE).unwrap();
        yes(
            &mut c,
            "var s = new StorageEvent('old'); \
             s.initStorageEvent('storage', true, true, 'k', 'old', 'new', \
               'https://example.test/\\ud800', localStorage); \
             [s.type, s.bubbles, s.cancelable, s.key, s.oldValue, s.newValue, \
               s.url === 'https://example.test/�', s.storageArea === localStorage].join() \
             === 'storage,true,true,k,old,new,true,true'",
        );
        yes(
            &mut c,
            "var d = document.createEvent('StorageEvent'); \
             d.initStorageEvent('storage'); \
             [d.key, d.oldValue, d.newValue, d.url, d.storageArea, d.bubbles].join() \
             === ',,,,,false'",
        );
        yes(
            &mut c,
            "var n = new StorageEvent('a'); \
             n.initStorageEvent('b', 1, 0, null, undefined, 5, null, null); \
             [n.key, n.oldValue, n.newValue, n.url, n.storageArea, n.bubbles, n.cancelable].join() \
             === ',,5,null,,true,false'",
        );
        // Values are kept while the event is being dispatched, but arguments are still converted.
        yes(
            &mut c,
            "var late = new StorageEvent('late', {key: 'k', newValue: 'v'}); \
             var log = []; \
             document.body.addEventListener('late', e => { \
               try { e.initStorageEvent('after', true, true, 'x', 'y', 'z', 'http://x/', {}); } \
               catch (x) { log.push(x.name); } \
               e.initStorageEvent('after', true, true, 'x', 'y', 'z', 'http://x/', null); \
             }); \
             document.body.dispatchEvent(late); \
             [log.join(), late.type, late.bubbles, late.key, late.newValue].join() \
             === 'TypeError,late,false,k,v'",
        );
        assert!(
            thrown(
                &mut c,
                "new StorageEvent('a').initStorageEvent('b', false, false, 'k', 'o', 'n', '', {})"
            )
            .contains("Storage")
        );
        assert!(
            thrown(
                &mut c,
                "new StorageEvent('a').initStorageEvent('b', false, false, 'k', 'o', 'n', '', \
                 Object.create(Storage.prototype))"
            )
            .contains("Storage")
        );
        assert!(thrown(&mut c, "new StorageEvent('a').initStorageEvent()").contains("1 argument"));
        assert!(
            thrown(
                &mut c,
                "StorageEvent.prototype.initStorageEvent.call(new Event('x'), 'a')"
            )
            .contains("Illegal invocation")
        );
        assert!(
            thrown(
                &mut c,
                "new StorageEvent('a').initStorageEvent('b', false, false, Symbol())"
            )
            .contains("TypeError")
        );
    });
}

/// HTML §9.4.5 legacy `MessageEvent.prototype.initMessageEvent()`.
#[test]
fn message_event_has_a_legacy_initialiser() {
    big_stack(|| {
        let f = fixture();
        let mut el = lode_js::EventLoop::new(Limits::default(), lode_js::LoopLimits::default());
        let c = el.js_mut();
        c.attach_document(f.doc.clone()).unwrap();
        c.attach_fetch(Rc::new(NoNetwork)).unwrap();
        c.attach_windows(Rc::new(TestWindows {
            next: std::cell::Cell::new(8),
        }))
        .unwrap();
        yes(
            c,
            "var ch = new MessageChannel(), p = ch.port1; \
             var m = new MessageEvent('old'); \
             m.initMessageEvent('message', true, true, {a: 1}, 'https://example.test/\\ud800', \
               'id\\ud800', p, [p]); \
             [m.type, m.bubbles, m.cancelable, m.data.a, m.origin === 'https://example.test/�', \
               m.lastEventId === 'id\\ud800', m.source === p, m.ports.length, m.ports[0] === p, \
               Object.isFrozen(m.ports)].join() \
             === 'message,true,true,1,true,true,true,1,true,true'",
        );
        yes(
            c,
            "var m = new MessageEvent('a'); m.initMessageEvent('b'); \
             [m.type, m.data, m.origin, m.lastEventId, m.source, m.ports.length, \
               Object.isFrozen(m.ports)].join() === 'b,,,,,0,true'",
        );
        yes(
            c,
            "var m = new MessageEvent('a'); m.initMessageEvent('b', 0, 1, undefined, null, 5, \
               window, undefined); \
             [m.type, m.bubbles, m.cancelable, m.data, m.origin, m.lastEventId, m.source === window].join() \
             === 'b,false,true,,null,5,true'",
        );
        yes(
            c,
            "var m = document.createEvent('MessageEvent'); m.initMessageEvent('from-create'); \
             m.type === 'from-create' && m instanceof MessageEvent",
        );
        yes(
            c,
            "var ch = new MessageChannel(); \
             function* many() { for (let i = 0; i < 65536; i++) yield ch.port1; } \
             var m = new MessageEvent('a'); m.initMessageEvent('b', false, false, null, '', '', null, many()); \
             m.ports.length === 65536 && m.ports[65535] === ch.port1",
        );
        assert!(
            thrown(
                c,
                "var ch = new MessageChannel(); function* many() { for (let i = 0; i <= 65536; i++) yield ch.port1; } \
                 new MessageEvent('a').initMessageEvent('b', false, false, null, '', '', null, many())"
            )
            .contains("MessagePort sequence")
        );
        yes(
            c,
            "var ch = new MessageChannel(), m = new MessageEvent('a'); \
             m.initMessageEvent('b', false, false, null, '', '', null, \
               {[Symbol.iterator]() { let done = false; return {next() { \
                 if (done) return {done: true}; done = true; return {done: false, value: ch.port2}; } }; }}); \
             m.ports.length === 1 && m.ports[0] === ch.port2",
        );
        // Arguments are converted even while dispatching; the values stay.
        yes(
            c,
            "var late = new MessageEvent('late', {data: 1}); var log = []; \
             document.body.addEventListener('late', e => { \
               try { e.initMessageEvent('after', true, true, 2, '', '', {}, []); } \
               catch (x) { log.push(x.name); } \
               e.initMessageEvent('after', true, true, 2, '', '', null, []); \
             }); \
             document.body.dispatchEvent(late); \
             [log.join(), late.type, late.bubbles, late.data].join() === 'TypeError,late,false,1'",
        );
        for bad in [
            "new MessageEvent('a').initMessageEvent('b', false, false, 0, '', '', {}, [])",
            "new MessageEvent('a').initMessageEvent('b', false, false, 0, '', '', 5, [])",
            "new MessageEvent('a').initMessageEvent('b', false, false, 0, '', '', null, [{}])",
            "new MessageEvent('a').initMessageEvent('b', false, false, 0, '', '', null, null)",
            "new MessageEvent('a').initMessageEvent('b', false, false, 0, '', '', null, 5)",
            "new MessageEvent('a').initMessageEvent(Symbol())",
            "new MessageEvent('a').initMessageEvent('b', false, false, 0, Symbol())",
            "MessageEvent.prototype.initMessageEvent.call(new Event('x'), 'a')",
        ] {
            assert!(
                thrown(c, bad).contains("TypeError") || thrown(c, bad).contains("Illegal"),
                "{bad}"
            );
        }
        assert!(thrown(c, "new MessageEvent('a').initMessageEvent()").contains("1 argument"));
    });
}

/// `document.createEvent` and the `init…Event` methods, which older libraries (lazysizes) use.
#[test]
fn legacy_events_are_created_uninitialized_and_dispatched_after_their_init() {
    big_stack(|| {
        let (_f, mut c) = ready();
        yes(
            &mut c,
            "var made = [['Event', Event], ['hTmLeVeNtS', Event], ['events', Event], ['CustomEvent', CustomEvent], \
              ['UIEvents', UIEvent], ['MouseEvents', MouseEvent], ['KeyboardEvent', KeyboardEvent], \
              ['FocusEvent', FocusEvent], ['HashChangeEvent', HashChangeEvent]]; \
             made.every(([name, C]) => { \
                 const e = document.createEvent(name); \
                 return Object.getPrototypeOf(e) === C.prototype && e.type === '' && !e.bubbles && !e.isTrusted; \
             })",
        );
        assert!(thrown(&mut c, "document.createEvent()").contains("1 argument required"));
        assert!(
            thrown(&mut c, "document.createEvent('PointerEvent')").contains("NotSupportedError")
        );
        assert!(
            thrown(&mut c, "Document.prototype.createEvent.call({}, 'Event')")
                .contains("Illegal invocation")
        );
        yes(
            &mut c,
            "var btn = document.getElementById('btn'), seen = []; \
             document.body.addEventListener('go', e => seen.push(e.type, e.detail, e.eventPhase)); \
             var e = document.createEvent('CustomEvent'), early = ''; \
             try { btn.dispatchEvent(e) } catch (x) { early = x.name } \
             e.initCustomEvent('go', true, true, 7); \
             early === 'InvalidStateError' && btn.dispatchEvent(e) && seen.join() === 'go,7,3'",
        );
        yes(
            &mut c,
            "var m = document.createEvent('MouseEvent'); \
             m.initMouseEvent('click', true, false, window, 2, 10, 20, 30, 40, true, false, true, false, 1, btn); \
             [m.type, m.bubbles, m.cancelable, m.view === window, m.detail, m.screenX, m.screenY, m.clientX, \
              m.clientY, m.pageX, m.ctrlKey, m.altKey, m.shiftKey, m.metaKey, m.button, m.relatedTarget === btn].join() \
             === 'click,true,false,true,2,10,20,30,40,30,true,false,true,false,1,true'",
        );
        yes(
            &mut c,
            "var k = document.createEvent('KeyboardEvent'); \
             k.initKeyboardEvent('keydown', true, true, null, 'a', 1, false, true); \
             var u = new UIEvent('x'); u.initUIEvent('y', false, true, null, 5); \
             [k.type, k.key, k.location, k.ctrlKey, k.altKey, k.view, u.type, u.detail, u.cancelable].join() \
             === 'keydown,a,1,false,true,,y,5,true'",
        );
        // Nothing changes while it is dispatched.
        yes(
            &mut c,
            "var late = document.createEvent('CustomEvent'); late.initCustomEvent('late', false, false, 1); \
             btn.addEventListener('late', e => e.initCustomEvent('other', true, true, 2)); \
             btn.dispatchEvent(late); late.type === 'late' && late.detail === 1",
        );
        assert!(thrown(&mut c, "k.initMouseEvent('x')").contains("not a function"));
        assert!(
            thrown(&mut c, "MouseEvent.prototype.initMouseEvent.call(k, 'x')")
                .contains("Illegal invocation")
        );
    });
}
