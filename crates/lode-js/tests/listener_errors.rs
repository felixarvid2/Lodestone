//! Exceptions thrown by DOM listeners and event handlers: the `ErrorEvent` at `window`, the
//! muted flag recorded when the listener was registered, error reporting mode and the listeners
//! after the one that threw.

use std::cell::RefCell;
use std::rc::Rc;

use lode_dom::{Attribute, Document};
use lode_js::dom::{HostEvent, HostTarget};
use lode_js::{EventLoop, Limits, LoopLimits, Value};

const PAGE: &str = "https://a.test/page";
const CDN: &str = "https://b.test/cdn.js";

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

fn log(l: &mut EventLoop) -> String {
    match l.js_mut().eval("log.join('|')") {
        Ok(Value::String(s)) => s,
        other => panic!("log: {other:?}"),
    }
}

/// The page logs every `ErrorEvent` and `window.onerror` call it sees.
const LOGGER: &str = "var log = []; var thrown = null;\
    addEventListener('error', function (e) {\
      log.push('event:' + e.message + ',' + e.filename + ',' + e.lineno + ',' + e.colno + ','\
        + (e.error === null ? 'null' : e.error === thrown ? 'same' : 'other'));\
    });\
    onerror = function (m, f, l, c, e) {\
      log.push('onerror:' + m + ',' + f + ',' + (e === null ? 'null' : e === thrown ? 'same' : 'other'));\
      return true;\
    };";

#[test]
fn a_muted_listener_reports_only_script_error_after_its_script_returned() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        script(
            &mut l,
            CDN,
            true,
            "addEventListener('later', function () { thrown = new Error('secret'); throw thrown; });",
        );
        // The host dispatches the event after the cross-origin script returned.
        let ok = l
            .js_mut()
            .dispatch_event(HostTarget::Window, &HostEvent::new("later", false, false))
            .unwrap();
        assert!(ok);
        assert_eq!(
            log(&mut l),
            "event:Script error.,,0,0,null|onerror:Script error.,,null"
        );
        // Canceled by `onerror` returning true: nothing for the host.
        assert!(l.js_mut().take_event_reports().errors.is_empty());
        // A same-origin script that dispatches the event does not unmute the listener.
        script(
            &mut l,
            PAGE,
            false,
            "log.length = 0; dispatchEvent(new Event('later'));",
        );
        assert_eq!(
            log(&mut l),
            "event:Script error.,,0,0,null|onerror:Script error.,,null"
        );
        // Not canceled: the host gets the muted message only.
        script(
            &mut l,
            PAGE,
            false,
            "log.length = 0; onerror = null; dispatchEvent(new Event('later'));",
        );
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors, ["Script error."], "{r:?}");
    });
}

#[test]
fn a_same_origin_listener_reports_the_details_and_the_thrown_value() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        script(
            &mut l,
            "https://a.test/code.js",
            false,
            "addEventListener('later', function () { thrown = new Error('detail'); throw thrown; });",
        );
        l.js_mut()
            .dispatch_event(HostTarget::Window, &HostEvent::new("later", false, false))
            .unwrap();
        // Boa appends where the error was created to the message; the position is the throw's.
        let got = log(&mut l);
        let (event, onerror) = got.split_once('|').expect("two entries");
        let fields: Vec<&str> = event.split(',').collect();
        assert!(fields[0].starts_with("event:Error: detail"), "{got}");
        assert_eq!(fields[1], "https://a.test/code.js", "{got}");
        assert_eq!(fields[2..], ["1", "50", "same"], "{got}");
        assert!(onerror.starts_with("onerror:Error: detail"), "{got}");
        assert!(onerror.ends_with(",https://a.test/code.js,same"), "{got}");
        // A muted dispatcher does not mute a same-origin listener either: the listener's own
        // origin decides.
        script(
            &mut l,
            CDN,
            true,
            "log.length = 0; dispatchEvent(new Event('later'));",
        );
        let got = log(&mut l);
        assert!(got.contains("|onerror:Error: detail"), "{got}");
        assert!(got.ends_with(",https://a.test/code.js,same"), "{got}");
    });
}

#[test]
fn an_unknown_origin_is_muted_for_the_page_but_not_for_the_host() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // Registered outside any script location (host setup code).
        l.js_mut()
            .eval("addEventListener('later', function () { throw new Error('setup'); });")
            .unwrap();
        script(
            &mut l,
            PAGE,
            false,
            "onerror = null; dispatchEvent(new Event('later'));",
        );
        assert_eq!(log(&mut l), "event:Script error.,,0,0,null");
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].contains("setup"), "{r:?}");
    });
}

#[test]
fn a_throwing_error_handler_does_not_recurse_and_later_listeners_run() {
    big_stack(|| {
        let (_d, mut l, btn) = page();
        script(
            &mut l,
            PAGE,
            false,
            "var log = [], calls = 0;\
             addEventListener('error', function (e) { calls++; log.push('err:' + e.message); throw new Error('again'); });\
             onerror = function () { calls++; throw new Error('handler'); };\
             var b = document.getElementById('btn');\
             b.addEventListener('click', function () { log.push(1); throw new Error('first'); });\
             b.addEventListener('click', function () { log.push(2); });\
             b.onclick = function () { log.push(3); throw new Error('third'); };\
             b.addEventListener('click', function () { log.push(4); });",
        );
        let ok = l
            .js_mut()
            .dispatch_event(HostTarget::Node(btn), &HostEvent::new("click", true, true))
            .unwrap();
        assert!(ok);
        let got = log(&mut l).replace(" (unknown at :1:19)", "");
        assert_eq!(got, "1|err:Error: first|2|3|err:Error: third|4");
        assert_eq!(l.js_mut().eval("calls").unwrap(), Value::Number(4.0));
        // Each listener error is reported once; the handlers' own errors only to the host.
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors.len(), 6, "{r:?}");
        assert!(r.errors.iter().any(|m| m.contains("first")), "{r:?}");
        assert!(r.errors.iter().any(|m| m.contains("again")), "{r:?}");
        assert!(r.errors.iter().any(|m| m.contains("handler")), "{r:?}");
    });
}

#[test]
fn muted_origins_follow_handlers_timers_and_content_attributes() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // The page sets a handler, then the cross-origin script replaces it: muted.
        script(
            &mut l,
            PAGE,
            false,
            "document.getElementById('btn').onclick = function () { throw new Error('page'); };",
        );
        script(
            &mut l,
            CDN,
            true,
            "document.getElementById('btn').onclick = function () { throw new Error('cdn'); };\
             addEventListener('tick', function () { setTimeout(function () { throw new Error('timer'); }, 0); });\
             document.getElementById('btn').setAttribute('onfocus', 'throw new Error(\"attr\")');",
        );
        script(
            &mut l,
            PAGE,
            false,
            "log.length = 0;\
             document.getElementById('btn').dispatchEvent(new Event('click'));\
             document.getElementById('btn').dispatchEvent(new Event('focus'));\
             dispatchEvent(new Event('tick'));",
        );
        let reports = l.run_until_idle();
        assert_eq!(reports.len(), 1);
        assert_eq!(
            log(&mut l),
            [
                "event:Script error.,,0,0,null|onerror:Script error.,,null",
                "event:Script error.,,0,0,null|onerror:Script error.,,null",
                "event:Script error.,,0,0,null|onerror:Script error.,,null",
            ]
            .join("|")
        );
        // A content attribute the page set has the document's (here unknown) URL, unmuted.
        script(
            &mut l,
            PAGE,
            false,
            "log.length = 0; document.getElementById('btn').setAttribute('onblur', 'throw thrown = new Error(\"own\")');\
             document.getElementById('btn').dispatchEvent(new Event('blur'));",
        );
        assert!(
            log(&mut l).contains("onerror:Error: own"),
            "{}",
            log(&mut l)
        );
    });
}

#[test]
fn error_listeners_of_a_listener_exception_run_under_the_deadline() {
    big_stack(|| {
        let mut d = Document::new();
        let root = d.root();
        let html = d.create_element("html", vec![]);
        d.append_child(root, html).unwrap();
        let doc = Rc::new(RefCell::new(d));
        let mut l = EventLoop::new(
            Limits {
                loop_iteration_limit: u64::MAX,
                deadline: Some(std::time::Duration::from_millis(100)),
                ..Limits::default()
            },
            LoopLimits::default(),
        );
        l.js_mut().attach_document(doc).unwrap();
        // Bounded, so a build that runs the error listener off the deadline path finishes
        // (and fails) instead of hanging.
        script(
            &mut l,
            PAGE,
            false,
            "addEventListener('error', function () {\
               var x = 0; for (var i = 0; i < 300; i++) for (var j = 0; j < 100000; j++) x++;\
             });\
             addEventListener('ping', function () { throw new Error('go'); });",
        );
        let start = std::time::Instant::now();
        let r = l.with_script_location(PAGE, false, |l| {
            l.run_script_now("dispatchEvent(new Event('ping'));")
        });
        assert_eq!(r.unwrap().result, Err(lode_js::JsError::DeadlineExceeded));
        assert!(l.is_poisoned());
        // Off the deadline path the nested loops alone take far longer (over a minute in a
        // debug build); under it the dispatch stops at about 100 ms.
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            start.elapsed()
        );
    });
}

#[test]
fn a_muted_reaction_drained_by_a_page_task_registers_a_muted_listener() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(
            &mut l,
            PAGE,
            false,
            &format!(
                "{LOGGER} var resolveIt; var p = new Promise(function (r) {{ resolveIt = r; }});"
            ),
        );
        // The cross-origin script attaches a reaction; a page task settles the promise, so the
        // reaction runs at the page task's microtask checkpoint.
        script(
            &mut l,
            CDN,
            true,
            "p.then(function () {\
               addEventListener('later', function () { thrown = new Error('secret'); throw thrown; });\
             });",
        );
        script(&mut l, PAGE, false, "resolveIt();");
        l.js_mut()
            .dispatch_event(HostTarget::Window, &HostEvent::new("later", false, false))
            .unwrap();
        assert_eq!(
            log(&mut l),
            "event:Script error.,,0,0,null|onerror:Script error.,,null"
        );
    });
}

#[test]
fn reactions_of_a_muted_task_stay_muted_and_page_reactions_report_in_full() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        // A muted script's own reaction: muted for the page and the host.
        script(
            &mut l,
            CDN,
            true,
            "Promise.resolve().then(function () {\
               addEventListener('a', function () { throw new Error('secret'); });\
             });",
        );
        // The page's own reaction runs under the page's origin: its listener is the page's.
        script(
            &mut l,
            PAGE,
            false,
            "Promise.resolve().then(function () {\
               addEventListener('b', function () { throw new Error('own'); });\
             });",
        );
        script(
            &mut l,
            PAGE,
            false,
            "onerror = null; dispatchEvent(new Event('a')); dispatchEvent(new Event('b'));",
        );
        assert_eq!(
            log(&mut l),
            "event:Script error.,,0,0,null|\
             event:Error: own (https://a.test/page:1:61),https://a.test/page,1,79,other"
        );
        let r = l.js_mut().take_event_reports();
        assert_eq!(r.errors.len(), 2, "{r:?}");
        assert_eq!(r.errors[0], "Script error.");
        assert!(r.errors[1].contains("own"), "{r:?}");
    });
}

#[test]
fn errors_from_the_microtask_checkpoint_of_a_page_task_are_muted_for_the_page() {
    big_stack(|| {
        let (_d, mut l, _btn) = page();
        script(&mut l, PAGE, false, LOGGER);
        script(
            &mut l,
            CDN,
            true,
            "new MutationObserver(function () { throw new Error('SECRET-MO'); })\
               .observe(document.body, { childList: true, subtree: true });\
             addEventListener('q', function () {\
               queueMicrotask(function () { throw new Error('SECRET-MT'); });\
             });",
        );
        // A page task drains the observer callback at its checkpoint.
        let r = l.with_script_location(PAGE, false, |l| {
            l.run_script_now("document.body.appendChild(document.createElement('p'));")
        });
        assert!(r.unwrap().result.is_ok());
        assert_eq!(
            log(&mut l),
            "event:Script error.,,0,0,null|onerror:Script error.,,null"
        );
        // A muted listener queues a microtask that a page task drains.
        let r = l.with_script_location(PAGE, false, |l| {
            l.run_script_now("log.length = 0; dispatchEvent(new Event('q'));")
        });
        assert!(r.unwrap().result.is_ok());
        assert_eq!(
            log(&mut l),
            "event:Script error.,,0,0,null|onerror:Script error.,,null"
        );
    });
}
