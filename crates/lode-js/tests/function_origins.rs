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
            let got = log(&mut l);
            let (event, onerror) = got.split_once('|').expect("two entries");
            let fields: Vec<&str> = event.split(',').collect();
            assert!(fields[0].starts_with("event:Error: own"), "{ty}: {got}");
            assert_eq!(fields[1], LIB, "{ty}: {got}");
            assert_eq!(fields[2..], ["1", "37", "same"], "{ty}: {got}");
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
        let got = log(&mut l);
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
        let got = log(&mut l);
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
        let got = log(&mut l);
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

/// The `lodestone:script:<n>` index in a stack the script's function `f` makes.
fn stack_index(l: &mut EventLoop, f: &str) -> String {
    let stack = match l.js_mut().eval(&format!("{f}()")) {
        Ok(Value::String(s)) => s,
        other => panic!("{f}: {other:?}"),
    };
    let at = stack.find("lodestone:script:").expect(&stack);
    stack[at..].split(':').nth(2).expect(&stack).to_owned()
}

#[test]
fn script_indices_in_stacks_do_not_tell_muted_urls_apart() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        let src =
            |name: &str| format!("window.{name} = function () {{ return new Error('x').stack; }};");
        // Two cross-origin loads that may have ended at different URLs, and the page loading
        // the first one's URL itself: the muted ones are indistinguishable from each other,
        // and neither matches the page's own load of the URL.
        script(&mut l, CDN, true, &src("a"));
        script(&mut l, "https://b.test/other.js", true, &src("b"));
        script(&mut l, CDN, false, &src("c"));
        let (a, b, c) = (
            stack_index(&mut l, "a"),
            stack_index(&mut l, "b"),
            stack_index(&mut l, "c"),
        );
        assert_eq!(a, b);
        assert_ne!(a, c);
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
