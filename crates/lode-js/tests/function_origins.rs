//! Errors follow the origin of the function's code, not of its registration: a function a muted
//! (cross-origin, no CORS) script created stays muted when page script registers it, and a page
//! function stays the page's when the muted script registers it. Bound functions, `handleEvent`
//! objects, event handler properties, timers, animation frames, promise reactions,
//! `queueMicrotask` and `MutationObserver` callbacks, code from `eval` or `Function`, proxies, and
//! the compile errors of `on*` content attributes.

use std::cell::RefCell;
use std::rc::Rc;

use lode_dom::{Attribute, Document};
use lode_js::dom::{HostEvent, HostTarget};
use lode_js::{EventLoop, Limits, LoopLimits, Value};

const PAGE: &str = "https://a.test/page";
const LIB: &str = "https://a.test/lib.js";
const CDN: &str = "https://b.test/cdn.js";
const MUTED: &str = "event:Script error.,,0,0,null|onerror:Script error.,,null";
const SCRIPT_ERROR: &str = "Script error.";

fn big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

fn page() -> (Rc<RefCell<Document>>, EventLoop, lode_dom::NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let btn = d.create_element("button", vec![Attribute::new("id", "btn")]);
    d.append_child(body, btn).unwrap();
    let doc = Rc::new(RefCell::new(d));
    let mut l = EventLoop::new(Limits::default(), LoopLimits::default());
    l.js_mut().attach_document(doc.clone()).unwrap();
    (doc, l, btn)
}

/// Runs `src` as a script from `file`, muted or not, and expects it not to throw.
fn script(l: &mut EventLoop, file: &str, muted: bool, src: &str) {
    let r = l.with_script_location(file, muted, |l| l.run_script_now(src));
    assert!(r.as_ref().is_ok_and(|r| r.result.is_ok()), "{src}: {r:?}");
}

/// Runs `src` as a script from `file` and returns what the task reported to the host.
fn task(l: &mut EventLoop, file: &str, muted: bool, src: &str) -> Result<Value, lode_js::JsError> {
    l.with_script_location(file, muted, |l| l.run_script_now(src))
        .unwrap()
        .result
}

fn log(l: &mut EventLoop) -> String {
    match l.js_mut().eval("log.join('|')") {
        Ok(Value::String(s)) => s,
        other => panic!("log: {other:?}"),
    }
}

fn clear(l: &mut EventLoop) {
    l.js_mut().eval("log.length = 0").unwrap();
    l.js_mut().take_event_reports();
}

/// The page logs every `ErrorEvent` and `window.onerror` call it sees.
const LOGGER: &str = "var log = []; var thrown = null;\
    addEventListener('error', function (e) {\
      log.push('event:' + e.message + ',' + e.filename + ',' + e.lineno + ',' + e.colno + ','\
        + (e.error === null ? 'null' : e.error === thrown ? 'same' : 'other'));\
    });\
    onerror = function (m, f, l, c, e) {\
      log.push('onerror:' + m + ',' + f + ',' + (e === null ? 'null' : e === thrown ? 'same' : 'other'));\
    };";

/// The cross-origin script's functions, each throwing a secret.
const CDN_FUNCTIONS: &str = "window.secret = function () { thrown = new Error('SECRET'); throw thrown; };\
    window.boundSecret = secret.bind(null);\
    window.secretObject = { handleEvent: secret };\
    window.evalSecret = eval('(function () { throw new Error(\"SECRET-EVAL\"); })');\
    window.fnSecret = new Function('throw new Error(\"SECRET-FN\")');\
    window.proxySecret = new Proxy(function () {}, { apply: function () { throw new Error('SECRET-PROXY'); } });";

/// Asserts that the page saw only muted reports, and the host only `Script error.` (from
/// listeners: `listener` reports; a task's own error is its result).
fn assert_muted(l: &mut EventLoop, what: &str, listener: usize) {
    let got = log(l);
    assert_eq!(got, MUTED, "{what}: {got}");
    let r = l.js_mut().take_event_reports();
    assert_eq!(r.errors, vec![SCRIPT_ERROR; listener], "{what}: {r:?}");
    clear(l);
}

fn muted_result() -> Result<Value, lode_js::JsError> {
    Err(lode_js::JsError::Thrown(SCRIPT_ERROR.into()))
}

#[test]
fn a_muted_scripts_functions_stay_muted_when_the_page_registers_them() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        script(&mut l, CDN, true, CDN_FUNCTIONS);
        for (name, setup) in [
            ("plain", "addEventListener('x', secret);"),
            (
                "bound by the muted script",
                "addEventListener('x', boundSecret);",
            ),
            (
                "bound by the page",
                "addEventListener('x', secret.bind(null));",
            ),
            (
                "bound twice",
                "addEventListener('x', secret.bind(null).bind(null));",
            ),
            (
                "bound native",
                "addEventListener('x', Function.prototype.call.bind(secret));",
            ),
            (
                "handleEvent object of the page",
                "addEventListener('x', { handleEvent: secret });",
            ),
            (
                "handleEvent object of the muted script",
                "addEventListener('x', secretObject);",
            ),
            ("event handler property", "document.body.onclick = secret;"),
            ("eval code", "addEventListener('x', evalSecret);"),
            ("Function code", "addEventListener('x', fnSecret);"),
            ("proxy", "addEventListener('x', proxySecret);"),
        ] {
            let mut l2 = {
                let (_d, mut l2, _b) = page();
                script(&mut l2, PAGE, false, LOGGER);
                script(&mut l2, CDN, true, CDN_FUNCTIONS);
                l2
            };
            script(&mut l2, PAGE, false, setup);
            script(
                &mut l2,
                PAGE,
                false,
                "dispatchEvent(new Event('x')); document.body.dispatchEvent(new Event('click'));",
            );
            assert_muted(&mut l2, name, 1);
        }
        // Timers, animation frames and `queueMicrotask` the page sets with the function.
        script(&mut l, PAGE, false, "setTimeout(secret, 0);");
        let reports = l.run_until_idle();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].result, muted_result());
        assert_muted(&mut l, "timer", 0);
        script(&mut l, PAGE, false, "requestAnimationFrame(boundSecret);");
        let reports = l.run_animation_frame();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].result, muted_result());
        assert_muted(&mut l, "animation frame", 0);
        let r = task(&mut l, PAGE, false, "queueMicrotask(secret);");
        assert_eq!(r, muted_result());
        assert_muted(&mut l, "queueMicrotask", 0);
        let r = task(
            &mut l,
            PAGE,
            false,
            "new MutationObserver(secret).observe(document.body, { childList: true });\
             document.body.appendChild(document.createElement('p'));",
        );
        assert_eq!(r, muted_result());
        assert_muted(&mut l, "MutationObserver", 0);
    });
}

#[test]
fn page_functions_stay_the_pages_when_a_muted_script_registers_them() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        script(
            &mut l,
            LIB,
            false,
            "window.own = function () { thrown = new Error('own'); throw thrown; };",
        );
        script(
            &mut l,
            CDN,
            true,
            "addEventListener('x', own); addEventListener('y', own.bind(null));\
             addEventListener('z', { handleEvent: own });\
             document.body.onclick = own;",
        );
        for ty in ["x", "y", "z"] {
            script(
                &mut l,
                PAGE,
                false,
                &format!("dispatchEvent(new Event('{ty}'));"),
            );
            let got = frames(log(&mut l));
            let (event, onerror) = got.split_once('|').expect("two entries");
            let fields: Vec<&str> = event.split(',').collect();
            assert!(fields[0].starts_with("event:Error: own"), "{ty}: {got}");
            assert_eq!(fields[1], LIB, "{ty}: {got}");
            assert_eq!(fields[2..], ["1", "46", "same"], "{ty}: {got}");
            assert!(onerror.ends_with(&format!(",{LIB},same")), "{ty}: {got}");
            let r = l.js_mut().take_event_reports();
            assert!(r.errors.iter().all(|m| m.contains("own")), "{ty}: {r:?}");
            clear(&mut l);
        }
        script(
            &mut l,
            PAGE,
            false,
            "document.body.dispatchEvent(new Event('click'));",
        );
        assert!(
            log(&mut l).contains(&format!("{LIB},same")),
            "{}",
            log(&mut l)
        );
        clear(&mut l);
        // A timer the muted script sets with the page's function.
        script(&mut l, CDN, true, "setTimeout(own, 0);");
        let reports = l.run_until_idle();
        assert_eq!(reports.len(), 1);
        assert!(
            log(&mut l).contains(&format!("{LIB},same")),
            "{}",
            log(&mut l)
        );
    });
}

#[test]
fn eval_function_and_proxies_keep_the_registration_until_a_muted_script_may_have_made_them() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // No muted script has run: the page's own dynamic code and proxies report in full.
        script(
            &mut l,
            PAGE,
            false,
            "addEventListener('x', new Function('thrown = new Error(\"fn\"); throw thrown;'));\
             addEventListener('y', new Proxy(function () { thrown = new Error('px'); throw thrown; }, {}));",
        );
        script(&mut l, PAGE, false, "dispatchEvent(new Event('x'));");
        assert!(
            log(&mut l).starts_with("event:Error: fn"),
            "{}",
            log(&mut l)
        );
        assert!(
            log(&mut l).contains(&format!(",{PAGE},")),
            "{}",
            log(&mut l)
        );
        clear(&mut l);
        script(&mut l, PAGE, false, "dispatchEvent(new Event('y'));");
        assert!(
            log(&mut l).starts_with("event:Error: px"),
            "{}",
            log(&mut l)
        );
        clear(&mut l);
        // A muted script that never compiles a string leaves dynamic code alone, but its
        // proxies can no longer be told apart.
        script(&mut l, CDN, true, "window.cdnRan = true;");
        script(&mut l, PAGE, false, "dispatchEvent(new Event('x'));");
        assert!(
            log(&mut l).starts_with("event:Error: fn"),
            "{}",
            log(&mut l)
        );
        clear(&mut l);
        script(&mut l, PAGE, false, "dispatchEvent(new Event('y'));");
        assert_muted(&mut l, "proxy after a muted script ran", 1);
        // Once a muted script compiled a string, dynamic code is muted too.
        script(&mut l, CDN, true, "Function('return 1')();");
        script(&mut l, PAGE, false, "dispatchEvent(new Event('x'));");
        assert_muted(
            &mut l,
            "dynamic code after a muted script compiled a string",
            1,
        );
    });
}

#[test]
fn the_pages_own_microtask_errors_are_reported_in_full_and_muted_ones_stay_muted() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // `queueMicrotask` of the page's own function, in a page task.
        let r = task(
            &mut l,
            PAGE,
            false,
            "queueMicrotask(function () { thrown = new Error('mt'); throw thrown; });",
        );
        assert!(
            matches!(&r, Err(lode_js::JsError::Thrown(m)) if m.contains("mt")),
            "{r:?}"
        );
        let got = frames(log(&mut l));
        assert!(got.starts_with("event:Error: mt"), "{got}");
        assert!(got.contains(&format!(",{PAGE},1,")), "{got}");
        assert!(got.ends_with(",same"), "{got}");
        clear(&mut l);
        // The page's observer, drained by a muted task: still the page's.
        script(
            &mut l,
            LIB,
            false,
            "new MutationObserver(function () { thrown = new Error('mo'); throw thrown; })\
               .observe(document.body, { childList: true });",
        );
        let r = task(
            &mut l,
            CDN,
            true,
            "document.body.appendChild(document.createElement('p'));",
        );
        assert!(
            matches!(&r, Err(lode_js::JsError::Thrown(m)) if m.contains("mo")),
            "{r:?}"
        );
        let got = frames(log(&mut l));
        assert!(got.starts_with("event:Error: mo"), "{got}");
        assert!(got.contains(&format!(",{LIB},1,")), "{got}");
        assert!(got.ends_with(",same"), "{got}");
        clear(&mut l);
        // A muted script's microtask, drained by a page task: muted for the page and the host.
        script(
            &mut l,
            CDN,
            true,
            "window.later = function () { queueMicrotask(function () { throw new Error('SECRET'); }); };",
        );
        let r = task(&mut l, PAGE, false, "later();");
        assert_eq!(r, muted_result());
        assert_muted(&mut l, "muted microtask", 0);
        // The host's own JS delivers a muted script's callback from a microtask it queued
        // during a page task: the job's origin is unknown, never the page's.
        script(
            &mut l,
            CDN,
            true,
            "window.blob = function () {\
               document.createElement('canvas').toBlob(function () { throw new Error('SECRET-BLOB'); });\
             };",
        );
        let r = task(&mut l, PAGE, false, "blob();");
        assert!(
            matches!(&r, Err(lode_js::JsError::Thrown(m)) if m.contains("SECRET-BLOB")),
            "{r:?}"
        );
        assert_eq!(log(&mut l), MUTED);
        clear(&mut l);
        // Listeners the page's own reactions register are the page's again.
        script(
            &mut l,
            PAGE,
            false,
            "Promise.resolve().then(function () {\
               addEventListener('r', function () { thrown = new Error('reaction'); throw thrown; });\
             });",
        );
        script(&mut l, PAGE, false, "dispatchEvent(new Event('r'));");
        assert!(
            log(&mut l).starts_with("event:Error: reaction"),
            "{}",
            log(&mut l)
        );
    });
}

#[test]
fn reactions_of_many_scripts_keep_their_own_scripts() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(
            &mut l,
            PAGE,
            false,
            "var seen = [], makers = [];\
             addEventListener('unhandledrejection', function (e) { seen.push(String(e.reason && e.reason.message)); });",
        );
        // More scripts than the table of recent ones holds, every other one muted.
        for i in 0..9 {
            let muted = i % 2 == 1;
            script(
                &mut l,
                &format!("https://s{i}.test/a.js"),
                muted,
                &format!(
                    "makers.push(function (n) {{ return function () {{ throw new Error('{i}.' + n); }}; }});"
                ),
            );
        }
        // Whoever registers them, in turns and in a row, called and bound.
        let register = "makers.forEach(function (make, i) {\
             for (var n = 0; n < 2; n++) Promise.resolve().then(make(n));\
             Promise.resolve().then(make('bound').bind(null));\
             makers.forEach(function (other) { Promise.resolve().then(other('after' + i)); });\
           });";
        for (file, muted) in [(PAGE, false), (CDN, true)] {
            script(&mut l, PAGE, false, "seen.length = 0");
            script(&mut l, file, muted, register);
            l.run_until_idle();
            let seen = l.js_mut().eval("seen.sort().join(' ')").unwrap();
            let mut expected = Vec::new();
            for i in (0..9).step_by(2) {
                expected.extend([format!("{i}.0"), format!("{i}.1"), format!("{i}.bound")]);
                expected.extend((0..9).map(|after| format!("{i}.after{after}")));
            }
            expected.sort();
            assert_eq!(seen, Value::String(expected.join(" ").into()), "{file}");
        }
    });
}

#[test]
fn unhandled_rejections_follow_the_reactions_code() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(
            &mut l,
            PAGE,
            false,
            "var seen = [];\
             addEventListener('unhandledrejection', function (e) { seen.push(String(e.reason && e.reason.message)); });",
        );
        // The page's reaction throws: the derived promise's rejection is the page's.
        script(
            &mut l,
            PAGE,
            false,
            "Promise.resolve().then(function () { throw new Error('own'); });",
        );
        // A muted script's reaction, and the rest of a muted async function after `await`,
        // both drained by a page task.
        script(
            &mut l,
            CDN,
            true,
            "window.go = function () {\
               Promise.resolve().then(function () { throw new Error('SECRET-1'); });\
               (async function () { await 0; throw new Error('SECRET-2'); })();\
             };",
        );
        script(&mut l, PAGE, false, "go();");
        l.run_until_idle();
        let seen = l.js_mut().eval("seen.join('|')").unwrap();
        assert_eq!(seen, Value::String("own".into()));
    });
}

#[test]
fn content_attribute_compile_errors_are_reported_at_window_under_the_attributes_origin() {
    big_stack(|| {
        let (_d, mut l, btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // The page's own attribute: a SyntaxError at `window` with the details.
        script(
            &mut l,
            PAGE,
            false,
            "document.getElementById('btn').setAttribute('onclick', 'if (');",
        );
        l.js_mut()
            .dispatch_event(HostTarget::Node(btn), &HostEvent::new("click", true, true))
            .unwrap();
        let got = frames(log(&mut l));
        assert!(got.starts_with("event:SyntaxError"), "{got}");
        assert!(got.contains("|onerror:SyntaxError"), "{got}");
        assert!(got.ends_with(",other"), "{got}");
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors.len(), 1, "{r:?}");
        assert!(r.errors[0].starts_with("SyntaxError"), "{r:?}");
        clear(&mut l);
        // An attribute a muted script set: muted for the page and the host.
        script(
            &mut l,
            CDN,
            true,
            "document.getElementById('btn').setAttribute('onfocus', 'if (');",
        );
        script(
            &mut l,
            PAGE,
            false,
            "onerror = null; document.getElementById('btn').dispatchEvent(new Event('focus'));",
        );
        assert_eq!(log(&mut l), "event:Script error.,,0,0,null");
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors, ["Script error."], "{r:?}");
        clear(&mut l);
        // Reading the IDL attribute compiles it outside a dispatch: the host learns of a muted
        // attribute's error only as `Script error.`.
        script(
            &mut l,
            CDN,
            true,
            "document.getElementById('btn').setAttribute('onblur', 'if (');",
        );
        script(
            &mut l,
            PAGE,
            false,
            "log.push(String(document.getElementById('btn').onblur));",
        );
        assert_eq!(log(&mut l), "null");
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors, ["Script error."], "{r:?}");
    });
}

/// A `stack`'s frames: what follows its first line, which is the error as a string.
fn frames(stack: String) -> String {
    match stack.split_once('\n') {
        Some((first, frames)) if first.starts_with("Error") => frames.into(),
        _ => stack,
    }
}

/// The frames of the `stack` the page sees from `expr`, evaluated by the host (no location in
/// effect).
fn stack_of(l: &mut EventLoop, expr: &str) -> String {
    match l.js_mut().eval(expr) {
        Ok(Value::String(s)) => frames(s),
        other => panic!("{expr}: {other:?}"),
    }
}

#[test]
fn stacks_show_page_urls_and_tell_muted_scripts_nothing() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        // The same code from each load (function names are shown, as in browsers).
        let src = |name: &str| {
            format!(
                "window.{name} = function () {{ return new Error('x').stack; }};\n\
                 window.{name}Call = function call(cb) {{ return [1].map(function () {{ return cb(); }})[0]; }};"
            )
        };
        // Two cross-origin loads that may have ended at different URLs, and the page loading
        // the first one's URL itself (with CORS).
        script(&mut l, CDN, true, &src("a"));
        script(&mut l, "https://b.test/other.js", true, &src("b"));
        script(&mut l, CDN, false, &src("c"));
        script(
            &mut l,
            LIB,
            false,
            "window.own = function own() { return new Error('y').stack; };",
        );
        let (a, b, c) = (
            stack_of(&mut l, "a()"),
            stack_of(&mut l, "b()"),
            stack_of(&mut l, "c()"),
        );
        // The muted ones are indistinguishable from each other: no URL, no position.
        assert_eq!(a, b);
        assert_eq!(
            a,
            "    at <anonymous> (cross-origin script)\n    at <eval> (unknown at :1:2)\n"
        );
        // The page's own load of the URL shows it, with line and column.
        assert_eq!(
            c,
            format!("    at <anonymous> ({CDN}:1:42)\n    at <eval> (unknown at :1:2)\n")
        );
        // A page function called back by a muted one: the page's frame keeps its URL and
        // position, the muted frames show only their names.
        let through = stack_of(&mut l, "aCall(own)");
        assert_eq!(
            through,
            format!(
                "    at own ({LIB}:1:47)\n    at <anonymous> (cross-origin script)\n    \
                 at map (native)\n    at call (cross-origin script)\n    \
                 at <eval> (unknown at :1:6)\n"
            )
        );
        assert_eq!(through, stack_of(&mut l, "bCall(own)"));
        // The names are no more than the page reads anyway: the source of a muted function it
        // holds.
        assert!(
            stack_of(&mut l, "String(aCall)").starts_with("function call(cb) { return [1].map("),
            "{}",
            stack_of(&mut l, "String(aCall)")
        );
        for s in [&a, &c, &through] {
            assert!(!s.contains("other.js") && !s.contains("lodestone:"), "{s}");
        }
    });
}

#[test]
fn names_and_source_url_comments_cannot_make_a_frame_show_another_url() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(
            &mut l,
            CDN,
            true,
            "window.m = function m(cb) { return cb(); };",
        );
        script(&mut l, LIB, false, "window.lib = function lib() {};");
        // Names that look like the host's paths, a muted frame and another script's URL; a
        // `sourceURL` comment naming the library, and one naming the opaque path.
        script(
            &mut l,
            PAGE,
            false,
            "window.forged = ({\n\
               'a (lodestone:script:0:1:1)': function () { return new Error().stack; },\n\
               'b (lodestone:muted:1:1)\\n    at m (https://b.test/cdn.js:9:9)': function () { return m(function inner() { return new Error().stack; }); },\n\
             });\n\
             window.viaEval = function () { return eval('new Error().stack\\n//# sourceURL=https://a.test/lib.js'); };\n\
             window.viaFunction = new Function('return new Error().stack\\n//# sourceURL=lodestone:script:0');",
        );
        let a = stack_of(&mut l, "forged['a (lodestone:script:0:1:1)']()");
        // The page's own name stays its own text: nothing maps it to a URL.
        assert_eq!(
            a,
            format!(
                "    at a (lodestone:script:0:1:1) ({PAGE}:2:61)\n    at <eval> (unknown at :1:37)\n"
            )
        );
        let b = stack_of(
            &mut l,
            "forged['b (lodestone:muted:1:1)\\n    at m (https://b.test/cdn.js:9:9)']()",
        );
        // The forged line stays the page's own text; the real muted frame still shows nothing.
        assert_eq!(
            b,
            format!(
                "    at inner ({PAGE}:3:124)\n    at m (cross-origin script)\n    \
                 at b (lodestone:muted:1:1)\n    at m (https://b.test/cdn.js:9:9) ({PAGE}:3:88)\n    \
                 at <eval> (unknown at :1:72)\n"
            )
        );
        let e = stack_of(&mut l, "viaEval()");
        assert!(e.starts_with("    at <eval> (unknown at :1:10)\n"), "{e}");
        assert!(!e.contains(LIB), "{e}");
        let f = stack_of(&mut l, "viaFunction()");
        assert!(
            f.starts_with("    at anonymous (unknown at :3:17)\n"),
            "{f}"
        );
        assert!(!f.contains(LIB) && !f.contains("lodestone:"), "{f}");
    });
}

#[test]
fn error_events_show_the_page_url_and_no_muted_position() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // The throw is on line 3 of the muted script: a position only the muted frame has.
        script(
            &mut l,
            CDN,
            true,
            "\n\n                                       window.fail = function () { null.x; };",
        );
        let r = task(&mut l, LIB, false, "\nfail();");
        let Err(lode_js::JsError::Thrown(host)) = r else {
            panic!("{r:?}")
        };
        assert_eq!(
            host,
            "TypeError: Cannot read properties of null (reading 'x')\n    \
             at <anonymous> (cross-origin script)\n    at <eval> (https://a.test/lib.js:2:5)"
        );
        assert_eq!(
            log(&mut l),
            "event:TypeError: Cannot read properties of null (reading 'x'),https://a.test/lib.js,2,5,other|\
             onerror:TypeError: Cannot read properties of null (reading 'x'),https://a.test/lib.js,other"
        );
        clear(&mut l);
        // The page's own error: its URL and position everywhere.
        let r = task(&mut l, LIB, false, "\n  null.y;");
        assert!(
            matches!(&r, Err(lode_js::JsError::Thrown(m)) if m.ends_with("at <eval> (https://a.test/lib.js:2:7)")),
            "{r:?}"
        );
        assert_eq!(
            log(&mut l),
            "event:TypeError: Cannot read properties of null (reading 'y'),https://a.test/lib.js,2,7,other|\
             onerror:TypeError: Cannot read properties of null (reading 'y'),https://a.test/lib.js,other"
        );
    });
}

#[test]
fn a_module_s_frames_show_its_own_url() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        l.js_mut().set_module_resolver(
            PAGE,
            Rc::new(|base: &str, specifier: &str| {
                url::Url::parse(base)
                    .and_then(|b| b.join(specifier))
                    .map(|u| u.to_string())
                    .map_err(|e| e.to_string())
            }),
        );
        // The dependency was redirected: its frames show its response URL, which is its
        // `import.meta.url` (it passed CORS, so the page may know it).
        l.js_mut().add_module_source_at(
            "https://a.test/dep.js",
            "https://c.test/final/dep.js",
            "export function f() { return new Error().stack; }",
        );
        l.js_mut().add_module_source(
            "https://a.test/main.js",
            "import { f } from './dep.js';\nwindow.s = f();",
        );
        let r = l.with_script_location(PAGE, false, |l| {
            l.run_module_now("https://a.test/main.js", "https://a.test/main.js")
        });
        assert!(r.as_ref().is_ok_and(|r| r.result.is_ok()), "{r:?}");
        assert_eq!(
            stack_of(&mut l, "s"),
            "    at f (https://c.test/final/dep.js:1:39)\n    \
             at <anonymous> (https://a.test/main.js:2:13)\n"
        );
        // Under a muted location (a muted script's dynamic `import()`), a module stays muted.
        l.js_mut()
            .add_module_source("https://a.test/other.js", "window.t = new Error().stack;");
        let r = l.with_script_location(CDN, true, |l| {
            l.run_module_now("https://a.test/other.js", "https://a.test/other.js")
        });
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(
            stack_of(&mut l, "t"),
            "    at <anonymous> (cross-origin script)\n"
        );
    });
}

#[test]
fn rejections_from_a_muted_scripts_dynamic_code_stay_hidden() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(
            &mut l,
            PAGE,
            false,
            "var seen = [];\
             addEventListener('unhandledrejection', function (e) { seen.push(String(e.reason && e.reason.message)); });",
        );
        script(
            &mut l,
            CDN,
            true,
            "window.go = new Function(\"Promise.reject(new Error('SECRET-DYN'));\");",
        );
        script(
            &mut l,
            PAGE,
            false,
            "go(); Promise.reject(new Error('own'));",
        );
        l.run_until_idle();
        let seen = l.js_mut().eval("seen.join('|')").unwrap();
        assert_eq!(seen, Value::String("own".into()));
    });
}

#[test]
fn a_native_timer_callback_a_muted_function_sets_during_a_page_task_is_muted() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        script(
            &mut l,
            CDN,
            true,
            "window.arm = function () {\
               setTimeout(Reflect.apply, 0, function () { throw new Error('SECRET-T'); }, null, []);\
             };",
        );
        script(&mut l, PAGE, false, "arm();");
        let reports = l.run_until_idle();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].result, muted_result());
        assert_muted(&mut l, "timer", 0);
    });
}

#[test]
fn post_task_callbacks_of_a_muted_library_stay_muted() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(
            &mut l,
            PAGE,
            false,
            "var seen = [];\
             addEventListener('unhandledrejection', function (e) { seen.push(String(e.reason && e.reason.message)); });",
        );
        script(
            &mut l,
            CDN,
            true,
            "window.lib = function () {\
               scheduler.postTask(function () { throw new Error('SECRET-POST'); });\
             };",
        );
        script(
            &mut l,
            PAGE,
            false,
            "lib(); scheduler.postTask(function () { throw new Error('own'); });",
        );
        l.run_until_idle();
        let seen = l.js_mut().eval("seen.join('|')").unwrap();
        assert_eq!(seen, Value::String("own".into()));
    });
}

#[test]
fn an_event_handler_property_a_muted_function_sets_follows_the_callers_code() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // Page code from `Function` (no muted script compiled a string, so it is the
        // registration's): assigned by a muted function during a page task, it is muted.
        script(
            &mut l,
            PAGE,
            false,
            "window.pageFn = new Function('thrown = new Error(\"via\"); throw thrown;');",
        );
        script(
            &mut l,
            CDN,
            true,
            "window.assign = function () { document.body.onclick = pageFn; };",
        );
        script(&mut l, PAGE, false, "assign();");
        script(
            &mut l,
            PAGE,
            false,
            "document.body.dispatchEvent(new Event('click'));",
        );
        assert_muted(&mut l, "on* set by a muted function", 1);
        // The page assigning it itself reports in full.
        script(&mut l, PAGE, false, "document.body.onclick = pageFn;");
        script(
            &mut l,
            PAGE,
            false,
            "document.body.dispatchEvent(new Event('click'));",
        );
        assert!(
            log(&mut l).starts_with("event:Error: via"),
            "{}",
            log(&mut l)
        );
    });
}

#[test]
fn a_parsed_inline_script_counts_positions_from_its_place_in_the_document() {
    big_stack(|| {
        let (_d, mut l, btn) = page();
        let at = |l: &mut EventLoop, muted: bool, src: &str, line: u32, column: u32| {
            let r = l.with_script_location(PAGE, muted, |l| {
                l.run_script_element_at(src, btn, line, column)
            });
            assert!(r.as_ref().is_ok_and(|r| r.result.is_ok()), "{src}: {r:?}");
        };
        // Line 7, column 12 of the document: the first line is moved right, later lines not.
        at(
            &mut l,
            false,
            "window.first = function () { return new Error('x').stack; };\n\
             window.second = function () { return new Error('y').stack; };",
            7,
            12,
        );
        assert_eq!(
            stack_of(&mut l, "first()"),
            format!("    at <anonymous> ({PAGE}:7:57)\n    at <eval> (unknown at :1:6)\n")
        );
        assert_eq!(
            stack_of(&mut l, "second()"),
            format!("    at <anonymous> ({PAGE}:8:47)\n    at <eval> (unknown at :1:7)\n")
        );
        // Nothing else sees the padding.
        assert_eq!(
            stack_of(&mut l, "String(first)"),
            "function () { return new Error('x').stack; }"
        );
        // A hashbang comment must stay first: such a script counts from its own start.
        at(
            &mut l,
            false,
            "#!/bin/x\nwindow.bang = function () { return new Error().stack; };",
            3,
            4,
        );
        assert_eq!(
            stack_of(&mut l, "bang()"),
            format!("    at <anonymous> ({PAGE}:2:45)\n    at <eval> (unknown at :1:5)\n")
        );
        // A muted script shows no position whatever its place.
        at(
            &mut l,
            true,
            "window.hidden = function () { return new Error().stack; };",
            9,
            9,
        );
        assert_eq!(
            stack_of(&mut l, "hidden()"),
            "    at <anonymous> (cross-origin script)\n    at <eval> (unknown at :1:7)\n"
        );
        // Past the context's padding budget, positions count from the script's start.
        at(
            &mut l,
            false,
            "window.far = function () { return new Error().stack; };",
            u32::MAX,
            1,
        );
        assert_eq!(
            stack_of(&mut l, "far()"),
            format!("    at <anonymous> ({PAGE}:1:44)\n    at <eval> (unknown at :1:4)\n")
        );
    });
}

#[test]
fn a_parsed_inline_module_counts_positions_from_its_place_in_the_document() {
    big_stack(|| {
        let (_d, mut l, btn) = page();
        let mut n = 0;
        let mut at = |l: &mut EventLoop, muted: bool, src: &str, line: u32, column: u32| {
            n += 1;
            let key = format!("inline:{n}");
            l.js_mut().add_module_source_at(&key, PAGE, src);
            let r =
                l.with_script_location(PAGE, muted, |l| l.run_module_at(&key, PAGE, line, column));
            assert!(r.as_ref().is_ok_and(|r| r.result.is_ok()), "{src}: {r:?}");
        };
        // Line 7, column 12 of the document: the first line is moved right, later lines not.
        at(
            &mut l,
            false,
            "window.first = function () { return new Error('x').stack; };\n\
             window.second = function () { return new Error('y').stack; };",
            7,
            12,
        );
        assert_eq!(
            stack_of(&mut l, "first()"),
            format!("    at <anonymous> ({PAGE}:7:57)\n    at <eval> (unknown at :1:6)\n")
        );
        assert_eq!(
            stack_of(&mut l, "second()"),
            format!("    at <anonymous> ({PAGE}:8:47)\n    at <eval> (unknown at :1:7)\n")
        );
        // Nothing else sees the padding.
        assert_eq!(
            stack_of(&mut l, "String(first)"),
            "function () { return new Error('x').stack; }"
        );
        // A hashbang comment must stay first: such a module counts from its own start.
        at(
            &mut l,
            false,
            "#!/bin/x\nwindow.bang = function () { return new Error().stack; };",
            3,
            4,
        );
        assert_eq!(
            stack_of(&mut l, "bang()"),
            format!("    at <anonymous> ({PAGE}:2:45)\n    at <eval> (unknown at :1:5)\n")
        );
        // A muted module shows no position whatever its place.
        at(
            &mut l,
            true,
            "window.hidden = function () { return new Error().stack; };",
            9,
            9,
        );
        assert_eq!(
            stack_of(&mut l, "hidden()"),
            "    at <anonymous> (cross-origin script)\n    at <eval> (unknown at :1:7)\n"
        );
        // Past the context's padding budget, positions count from the module's start.
        at(
            &mut l,
            false,
            "window.far = function () { return new Error().stack; };",
            u32::MAX,
            1,
        );
        assert_eq!(
            stack_of(&mut l, "far()"),
            format!("    at <anonymous> ({PAGE}:1:44)\n    at <eval> (unknown at :1:4)\n")
        );
        // The budget is shared with classic scripts. 17 characters went to the first module;
        // this one takes all but 5 of what is left, so a later script 9 lines down counts
        // from its own start.
        let line = u32::try_from(lode_js::MAX_START_PADDING - 17 - 5 + 1).unwrap();
        at(
            &mut l,
            false,
            "window.deep = function () { return new Error().stack; };",
            line,
            1,
        );
        assert_eq!(
            stack_of(&mut l, "deep()"),
            format!("    at <anonymous> ({PAGE}:{line}:45)\n    at <eval> (unknown at :1:5)\n")
        );
        let r = l.with_script_location(PAGE, false, |l| {
            l.run_script_element_at(
                "window.after = function () { return new Error().stack; };",
                btn,
                10,
                1,
            )
        });
        assert!(r.as_ref().is_ok_and(|r| r.result.is_ok()), "{r:?}");
        assert_eq!(
            stack_of(&mut l, "after()"),
            format!("    at <anonymous> ({PAGE}:1:46)\n    at <eval> (unknown at :1:6)\n")
        );
    });
}

#[test]
fn a_syntax_error_in_a_parsed_inline_module_has_the_document_position() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        l.js_mut()
            .add_module_source_at("inline:1", PAGE, "let a = 1;\n  a = * 2;");
        let r = l
            .with_script_location(PAGE, false, |l| l.run_module_at("inline:1", PAGE, 5, 9))
            .unwrap();
        let message = r.result.unwrap_err().to_string();
        // `*` is on the second line, column 7 of the document (the first line is moved right).
        assert!(message.contains(":6:7)"), "{message}");
    });
}

/// A page parsed from `html` by the document parser as the host parses one (with a script hook,
/// so its `on*` attributes have positions),
/// at the URL [`PAGE`].
fn parsed_page(html: &str) -> (Rc<RefCell<Document>>, EventLoop) {
    let options = lode_html::ParserOptions {
        scripting: true,
        ..Default::default()
    };
    let parsed = lode_html::parse_document_with_script_hook(html, options, &mut |_, _| {});
    let doc = Rc::new(RefCell::new(parsed.document));
    let mut l = EventLoop::new(Limits::default(), LoopLimits::default());
    let c = l.js_mut();
    c.attach_document(doc.clone()).unwrap();
    let position = lode_js::dom::navigation::Position {
        index: 0,
        length: 1,
        state: None,
        manual: false,
    };
    let nav = lode_js::dom::navigation::Navigation::new(
        url::Url::parse(PAGE).unwrap(),
        position,
        |_, u| u.clone(),
        |_, _| true,
        |_, _, _| {},
    );
    c.attach_navigation(Rc::new(RefCell::new(nav))).unwrap();
    (doc, l)
}

fn node(doc: &Rc<RefCell<Document>>, id: &str) -> lode_dom::NodeId {
    let d = doc.borrow();
    d.descendants(d.root())
        .find(|&n| d.element(n).and_then(|e| e.attr("id")) == Some(id))
        .unwrap_or_else(|| panic!("no #{id}"))
}

fn click(l: &mut EventLoop, target: lode_dom::NodeId) {
    l.js_mut()
        .dispatch_event(
            HostTarget::Node(target),
            &HostEvent::new("click", true, true),
        )
        .unwrap();
}

fn handler_text(ty: &str, body: &str) -> String {
    format!("function on{ty}(event) {{\n{body}\n}}")
}

#[test]
fn handler_source_follows_the_function_and_keeps_only_the_attribute_text() {
    big_stack(|| {
        let (doc, mut l) = parsed_page(concat!(
            "<!doctype html>\n\n<body onfocus=\"return 'w'\">",
            "<button id=b onclick=\"\n   return 3 &lt; 4 // 📐\"></button>",
        ));
        script(
            &mut l,
            PAGE,
            false,
            r#"
          const stringify = Function.prototype.toString;
          const b = document.getElementById('b');
          WeakMap.prototype.get = WeakMap.prototype.set = () => { throw 1 };
        "#,
        );
        // Dispatch compiles the content attribute before the getter sees it.
        click(&mut l, node(&doc, "b"));
        script(
            &mut l,
            PAGE,
            false,
            r#"
          const saved = b.onclick;
          b.setAttribute('onclick', 'return 42');
          const other = b.onclick;
          b.removeAttribute('onclick');
          function ordinary(x) { return x; }
          b.onclick = ordinary;
        "#,
        );
        let expected = handler_text("click", "\n   return 3 < 4 // 📐");
        for expr in ["String(saved)", "saved.toString()", "stringify.call(saved)"] {
            assert_eq!(stack_of(&mut l, expr), expected);
        }
        assert_eq!(
            stack_of(&mut l, "String(other)"),
            handler_text("click", "return 42")
        );
        assert_eq!(
            stack_of(&mut l, "String(onfocus)"),
            handler_text("focus", "return 'w'")
        );
        assert_eq!(
            stack_of(&mut l, "String(b.onclick)"),
            "function ordinary(x) { return x; }"
        );
        assert_eq!(
            stack_of(&mut l, "String(saved.hasOwnProperty('toString'))"),
            "false"
        );
        assert_eq!(
            stack_of(&mut l, "try { stringify.call({}) } catch(e) { e.name }"),
            "TypeError"
        );
    })
}

#[test]
fn a_parsed_event_handler_counts_positions_from_its_attribute_value() {
    big_stack(|| {
        let (doc, mut l) = parsed_page(concat!(
            "<!doctype html>\n",
            "<body>\n",
            "<button id=a onclick=\"\n",
            "  thrown = new Error('x'); throw thrown\">a</button>\n",
            "<p>\u{e9}</p> <button id=b onclick=\"log.push(new Error().stack)\">b</button>\n",
        ));
        script(&mut l, PAGE, false, LOGGER);
        click(&mut l, node(&doc, "a"));
        assert_eq!(
            log(&mut l),
            format!("event:Error: x,{PAGE},4,21,same|onerror:Error: x,{PAGE},same")
        );
        clear(&mut l);
        click(&mut l, node(&doc, "b"));
        let got = frames(log(&mut l));
        assert!(
            got.starts_with(&format!("    at anonymous ({PAGE}:5:50)\n")),
            "{got}"
        );
        clear(&mut l);
        // The host's report has the position too.
        script(&mut l, PAGE, false, "onerror = null;");
        click(&mut l, node(&doc, "a"));
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors.len(), 1, "{r:?}");
        assert!(
            r.errors[0].contains(&format!("at anonymous ({PAGE}:4:21)")),
            "{r:?}"
        );
    });
}

#[test]
fn a_located_handler_behaves_like_the_function_constructor_one() {
    big_stack(|| {
        // The same bodies, parsed (`p`, located) and set by script (`s`, `new Function`).
        let bodies = [
            "return [this === event.currentTarget, event.type, arguments.length, typeof anonymous,              typeof event, (function () { return this; })() === window].join()",
            "'use strict'; return [this === event.currentTarget,              (function () { return this; })() === undefined].join()",
            "var local = 1; return typeof local + typeof onclick + typeof id",
            "return new.target === undefined",
        ];
        let mut html = String::from("<!doctype html>\n<body>\n");
        for (i, body) in bodies.iter().enumerate() {
            html.push_str(&format!("<button id=p{i} onclick=\"{body}\"></button>\n"));
        }
        let (_doc, mut l) = parsed_page(&html);
        script(&mut l, PAGE, false, LOGGER);
        for (i, body) in bodies.iter().enumerate() {
            let set = format!(
                "var s = document.createElement('button'); s.id = 's{i}'; \
                 document.body.appendChild(s); s.setAttribute('onclick', {body:?});"
            );
            script(&mut l, PAGE, false, &set);
            let check = format!(
                "var p = document.getElementById('p{i}'), s = document.getElementById('s{i}');\
                 function run(b) {{ var r; b.addEventListener('click', function f(e) {{\
                   r = b.onclick.call(b, e); b.removeEventListener('click', f); }});\
                   b.dispatchEvent(new Event('click')); return r; }}\
                 log.push(run(p), run(s), String(p.onclick),\
                   String(s.onclick), p.onclick.name, s.onclick.name, p.onclick.length,\
                   s.onclick.length, Object.getOwnPropertyNames(p.onclick).join(),\
                   Object.getOwnPropertyNames(s.onclick).join(),\
                   Object.getPrototypeOf(p.onclick) === Function.prototype,\
                   typeof p.onclick.prototype, typeof s.onclick.prototype);"
            );
            script(&mut l, PAGE, false, &check);
            let got = frames(log(&mut l));
            let parts: Vec<&str> = got.split('|').collect();
            assert_eq!(parts.len(), 13, "{got}");
            assert_eq!(parts[0], parts[1], "{i}: {got}");
            assert_eq!(parts[2], handler_text("click", body), "{i}: {got}");
            assert_eq!(parts[3], parts[2], "{i}: {got}");
            assert_eq!(
                parts[4..],
                [
                    "anonymous",
                    "anonymous",
                    "1",
                    "1",
                    "length,name,prototype",
                    "length,name,prototype",
                    "true",
                    "object",
                    "object"
                ]
            );
            clear(&mut l);
        }
        // The scope chain: the global scope in both (no element, form or document scope).
        let got = stack_of(
            &mut l,
            "[document.getElementById('p0').onclick.call(document.body, new Event('click'))].join()",
        );
        assert_eq!(got, "false,click,1,undefined,object,true");
        let got = stack_of(&mut l, "document.getElementById('p2').onclick.call(null)");
        // `onclick` is `window.onclick` (null), `id` no element's.
        assert_eq!(got, "numberobjectundefined");
    });
}

#[test]
fn a_handler_body_cannot_end_the_located_wrapper_early() {
    big_stack(|| {
        // Boa's `Function` stops a body at an unmatched `}` (and drops the rest), so these must
        // not reach the located copy either: no extra code runs at compile or click time and
        // each handler does what the same text set by script does.
        let bodies = [
            "}}); evil(1); ({a:function(){",
            "}}).anonymous, evil(2), ({anonymous:function(event){",
            "}, anonymous: function(event){ evil(3)",
            "} + function(){ evil(4)",
            "return 5 } evil(5); {",
            "}}).anonymous; evil(6); //",
            "log.push('comment') //",
            "log.push('open') /*",
            "`${",
            "-->evil(10)",
            "<!--evil(11)",
        ];
        let mut html = String::from("<!doctype html>\n<body>\n");
        for (i, body) in bodies.iter().enumerate() {
            html.push_str(&format!("<button id=p{i} onclick=\"{body}\"></button>\n"));
        }
        let (doc, mut l) = parsed_page(&html);
        script(&mut l, PAGE, false, LOGGER);
        script(
            &mut l,
            PAGE,
            false,
            "var evils = []; function evil(n) { evils.push(n); }",
        );
        for (i, body) in bodies.iter().enumerate() {
            assert_eq!(
                doc.borrow()
                    .element(node(&doc, &format!("p{i}")))
                    .unwrap()
                    .attr("onclick"),
                Some(*body)
            );
            let set = format!(
                "var s = document.createElement('button'); s.id = 's{i}'; \
                 document.body.appendChild(s); s.setAttribute('onclick', {body:?});"
            );
            script(&mut l, PAGE, false, &set);
            let check = format!(
                "var p = document.getElementById('p{i}'), s = document.getElementById('s{i}');\
                 function show(f) {{ return f === null ? 'null' : String(f); }}\
                 function call(f) {{ try {{ return String(f && f()); }}\
                   catch (e) {{ return e.name; }} }}\
                 log.push(show(p.onclick), show(s.onclick), call(p.onclick), call(s.onclick),\
                   evils.join());"
            );
            script(&mut l, PAGE, false, &check);
            let got = frames(log(&mut l));
            let parts: Vec<&str> = got.split('|').collect();
            // Script errors (SyntaxError at window) may come first.
            let parts = &parts[parts.len() - 5..];
            assert_eq!(parts[0], parts[1], "{i}: {got}");
            if i < 6 {
                assert_eq!(&parts[..4], ["null"; 4], "{i}: {got}");
            }
            assert_eq!(parts[2], parts[3], "{i}: {got}");
            assert_eq!(parts[4], "", "{i}: {got}");
            clear(&mut l);
            click(&mut l, node(&doc, &format!("p{i}")));
            let got = stack_of(&mut l, "evils.join()");
            assert_eq!(got, "", "{i}");
            clear(&mut l);
        }
        assert_eq!(
            stack_of(&mut l, "String(document.getElementById('p6').onclick)"),
            handler_text("click", bodies[6])
        );
    });
}

#[test]
fn only_unchanged_values_from_the_document_parser_with_a_page_origin_are_located() {
    big_stack(|| {
        let located = |l: &mut EventLoop, expr: &str| {
            stack_of(l, &format!("{expr}()")).starts_with(&format!("    at anonymous ({PAGE}:"))
        };
        let (doc, mut l) = parsed_page(concat!(
            "<a id=l1 onclick=\"return new Error().stack\"></a>",
            "<p>.....</p><button id=l2 onclick=\"log.push(new Error().stack)\"></button>\n",
            "<button id=same onclick=\"return new Error().stack\"></button>\n",
            "<button id=changed onclick=\"return new Error().stack\"></button>\n",
            "<button id=clone onclick=\"return new Error().stack\"></button>\n",
            "<button id=m onclick=\"return new Error().stack\"></button>\n",
            "<button id=k onfocus=\"0\" onclick=\"thrown = new Error('k'); throw thrown\"></button>\n",
            "<button id=far onclick=\"return new Error().stack\"></button>\n",
        ));
        script(&mut l, PAGE, false, LOGGER);
        // `<body>`'s `onfocus` is `window`'s.
        let (_doc, mut w) =
            parsed_page("<!doctype html>\n<body onfocus=\"return new Error().stack\">");
        assert!(located(&mut w, "onfocus"));
        // On the first line the body must start right of where the wrapper ends.
        assert!(!located(&mut l, "document.getElementById('l1').onclick"));
        click(&mut l, node(&doc, "l2"));
        let got = frames(log(&mut l));
        assert!(
            got.starts_with(&format!("    at anonymous ({PAGE}:1:102)\n")),
            "{got}"
        );
        clear(&mut l);
        // Script that sets the attribute, even to the same value, takes the position away, and
        // copies and markup inserted by script never had one.
        script(
            &mut l,
            PAGE,
            false,
            "document.getElementById('same').setAttribute('onclick', 'return new Error().stack');\
             document.getElementById('changed').setAttribute('onclick', 'return (new Error()).stack');\
             var c = document.getElementById('clone').cloneNode(); c.id = 'copy';\
             document.body.appendChild(c);\
             document.body.insertAdjacentHTML('beforeend', '<button id=html onclick=\"return new Error().stack\"></button>');",
        );
        for id in ["same", "changed", "copy", "html"] {
            let expr = format!("document.getElementById('{id}').onclick");
            assert!(!located(&mut l, &expr), "{id}");
        }
        assert!(located(&mut l, "document.getElementById('clone').onclick"));
        // An attribute first seen while a muted script runs has a muted origin: no position.
        script(
            &mut l,
            CDN,
            true,
            "document.getElementById('m').dispatchEvent(new Event('click'));",
        );
        assert!(!located(&mut l, "document.getElementById('m').onclick"));
        // An attribute the page saw first keeps its origin and position when a muted script's
        // `click()` is what compiles it.
        script(
            &mut l,
            PAGE,
            false,
            "document.getElementById('k').dispatchEvent(new Event('focus'));",
        );
        clear(&mut l);
        let _ = task(&mut l, CDN, true, "document.getElementById('k').click();");
        let got = frames(log(&mut l));
        assert!(got.starts_with("event:Error: k,"), "{got}");
        assert!(got.contains(&format!(",{PAGE},6,53,same|")), "{got}");
        clear(&mut l);
        // Its code is the page's own markup: like any page function, it stays the page's when a
        // muted script registers it (a `new Function` handler took the registration's origin).
        script(
            &mut l,
            CDN,
            true,
            "addEventListener('x', document.getElementById('k').onclick);",
        );
        script(&mut l, PAGE, false, "dispatchEvent(new Event('x'));");
        let got = frames(log(&mut l));
        assert!(got.contains(&format!(",{PAGE},6,53,same|")), "{got}");
        clear(&mut l);
    });
}

#[test]
fn located_handlers_and_scripts_share_the_padding_budget() {
    big_stack(|| {
        let (doc, mut l) = parsed_page(concat!(
            "<!doctype html>\n<button id=h0 onclick=\"return 0 } x(); {\"></button>\n",
            "<button id=h1 onclick=\"return new Error().stack\"></button><button id=h2 onclick=\"return new Error().stack\"></button>",
        ));
        // A body the wrapper does not accept takes nothing of the budget.
        assert_eq!(
            stack_of(&mut l, "String(document.getElementById('h0').onclick)"),
            "null"
        );
        // `h1` takes 2 line feeds and 23 spaces.
        let first = stack_of(&mut l, "document.getElementById('h1').onclick()");
        assert!(
            first.starts_with(&format!("    at anonymous ({PAGE}:3:")),
            "{first}"
        );
        // A script takes all but one of the rest, so `h2` counts from its own start.
        let line = u32::try_from(lode_js::MAX_START_PADDING - 25).unwrap();
        let btn = node(&doc, "h1");
        let r = l.with_script_location(PAGE, false, |l| {
            l.run_script_element_at(
                "window.deep = function () { return new Error().stack; };",
                btn,
                line,
                1,
            )
        });
        assert!(r.as_ref().is_ok_and(|r| r.result.is_ok()), "{r:?}");
        let deep = stack_of(&mut l, "deep()");
        assert!(
            deep.starts_with(&format!("    at <anonymous> ({PAGE}:{line}:45)")),
            "{deep}"
        );
        let second = stack_of(&mut l, "document.getElementById('h2').onclick()");
        assert!(
            second.starts_with("    at anonymous (unknown at :"),
            "{second}"
        );
    });
}

#[test]
fn a_handler_compiled_from_a_closure_with_block_or_eval_sees_only_the_global_scope() {
    big_stack(|| {
        // Compiling is lazy, so the first read or dispatch may come from inside any scope; the
        // handler still closes over the global scope only, located (`p*`) or not (`s*`).
        let body = "return [typeof closureLocal, typeof withVar, typeof evalLocal, \
                    typeof clickLocal, typeof event].join()";
        let mut html = String::from("<!doctype html>\n<body>\n");
        for i in 0..4 {
            html.push_str(&format!("<button id=p{i} onclick=\"{body}\"></button>\n"));
        }
        html.push_str(
            "<button id=p4 onclick=\"log.push(typeof clickLocal + typeof event)\"></button>\n",
        );
        let (_doc, mut l) = parsed_page(&html);
        script(&mut l, PAGE, false, LOGGER);
        let set = format!(
            "for (var i = 0; i < 5; i++) {{ var s = document.createElement('button');\
               s.id = 's' + i; document.body.appendChild(s);\
               s.setAttribute('onclick', i < 4 ? {body:?} :\
                 'log.push(typeof clickLocal + typeof event)'); }}"
        );
        script(&mut l, PAGE, false, &set);
        for k in ["p", "s"] {
            let run = format!(
                "function el(n) {{ return document.getElementById('{k}' + n); }}\
                 (function () {{ var closureLocal = 1; log.push(el(0).onclick()); }})();\
                 with ({{ withVar: 2 }}) {{ log.push(el(1).onclick()); }}\
                 (function () {{ var evalLocal = 3; eval('log.push(el(2).onclick())'); }})();\
                 (function () {{ var clickLocal = 4;\
                   el(3).addEventListener('click', function f(e) {{\
                     log.push(this.onclick(e)); this.removeEventListener('click', f); }});\
                   el(3).dispatchEvent(new Event('click')); el(4).click(); }})();"
            );
            script(&mut l, PAGE, false, &run);
            let expected = "undefined,undefined,undefined,undefined,undefined|".repeat(3)
                + "undefined,undefined,undefined,undefined,object|undefinedobject";
            assert_eq!(log(&mut l), expected, "{k}");
            clear(&mut l);
        }
        for i in 0..5 {
            let located = stack_of(
                &mut l,
                &format!("String(document.getElementById('p{i}').onclick)"),
            );
            assert_eq!(
                located,
                handler_text(
                    "click",
                    if i == 4 {
                        "log.push(typeof clickLocal + typeof event)"
                    } else {
                        body
                    }
                )
            );
        }
    });
}
