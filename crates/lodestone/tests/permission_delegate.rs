//! Permission decisions answered by `EmbedderDelegate::permission_request` (Allow / Deny per
//! origin) before a page's script sees a result: the bounded record of decisions, the event
//! stream with a permission handler, origin-specific answers, cloned frames, opaque frames and
//! the request caps.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    EmbedderDelegate, Engine, EngineConfig, InputEvent, LoadMode, MAX_PERMISSION_DECISIONS,
    Modifiers, PermissionDecision, PointerButton, Url, View, ViewConfig, ViewEvent, ViewServices,
    WebDecision, WebRequest,
};

const PAGE: &str = "https://a.test/page";
const FRAME: &str = "https://b.test/frame";
const HTML: (&str, &str) = ("Content-Type", "text/html");

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// The delegate's answer to one `(origin, request)`.
type Answer = Box<dyn Fn(&str, &WebRequest) -> PermissionDecision>;

/// A delegate whose permission answer is `answer(origin, request)`; it logs every call so a
/// test can check that the hook answered each request once.
struct Rules {
    answer: Answer,
    log: Arc<Mutex<Vec<(String, WebRequest)>>>,
}

impl Rules {
    fn new(
        log: &Arc<Mutex<Vec<(String, WebRequest)>>>,
        answer: impl Fn(&str, &WebRequest) -> PermissionDecision + 'static,
    ) -> Self {
        Rules {
            answer: Box::new(answer),
            log: Arc::clone(log),
        }
    }
}

impl EmbedderDelegate for Rules {
    fn permission_request(&self, origin: &str, request: &WebRequest) -> PermissionDecision {
        self.log
            .lock()
            .unwrap()
            .push((origin.to_owned(), request.clone()));
        (self.answer)(origin, request)
    }
}

fn view(delegate: Box<dyn EmbedderDelegate>, mock: Arc<MockFetcher>) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate,
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    v
}

fn console(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn pump_until(v: &mut View, events: &mut Vec<ViewEvent>, done: impl Fn(&[ViewEvent]) -> bool) {
    let start = Instant::now();
    loop {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        if done(events) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "timed out: {events:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..5 {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn settle(v: &mut View) -> Vec<ViewEvent> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut events = Vec::new();
    loop {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        if v.pending_subresources() == 0
            && events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        {
            for _ in 0..5 {
                v.pump(Instant::now());
                events.extend(v.drain_events());
                std::thread::sleep(Duration::from_millis(1));
            }
            return events;
        }
        assert!(Instant::now() < deadline, "still pending: {events:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn query_page() -> &'static [u8] {
    br#"<!doctype html><script>
        navigator.permissions.query({name:'notifications'}).then(s=>console.log(s.state));
    </script>"#
}

#[test]
fn delegate_answers_allow_and_deny_before_script_sees_a_result() {
    big_stack(|| {
        for (answer, expected) in [
            (PermissionDecision::Allow, "granted"),
            (PermissionDecision::Deny, "denied"),
        ] {
            let mock = Arc::new(MockFetcher::new());
            mock.respond(PAGE, 200, &[HTML], query_page());
            let log = Arc::new(Mutex::new(Vec::new()));
            let delegate = Rules {
                answer: Box::new(move |_, _| answer),
                log: Arc::clone(&log),
            };
            let mut v = view(Box::new(delegate), mock);
            let events = settle(&mut v);
            assert_eq!(console(&events), [expected], "{events:?}");
            let decisions = v.permission_decisions();
            assert_eq!(decisions.len(), 1);
            assert_eq!(decisions[0].origin, "https://a.test");
            assert!(matches!(decisions[0].request, WebRequest::Query(_)));
            assert_eq!(decisions[0].decision, answer);
            let asked = log.lock().unwrap();
            assert_eq!(asked.len(), 1);
            assert_eq!(asked[0].0, "https://a.test");
        }
    });
}

#[test]
fn origin_specific_answers_reach_frames_and_cloned_frames() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            br#"<!doctype html><style>iframe{display:block;width:200px;height:100px;border:0}</style>
            <script>navigator.permissions.query({name:'clipboard-write'})
                .then(s=>console.log('page '+s.state));</script>
            <iframe src="https://b.test/frame"></iframe>"#,
        )
        .respond(
            FRAME,
            200,
            &[HTML],
            br#"<!doctype html><script>
                navigator.permissions.query({name:'clipboard-write'})
                    .then(s=>console.log('frame '+s.state));
            </script>"#,
        );
        let log = Arc::new(Mutex::new(Vec::new()));
        let delegate = Rules::new(&log, |origin, _| {
            if origin == "https://a.test" {
                PermissionDecision::Allow
            } else {
                PermissionDecision::Deny
            }
        });
        let mut v = view(Box::new(delegate), mock);
        let mut events = Vec::new();
        pump_until(&mut v, &mut events, |events| {
            let lines = console(events);
            lines.iter().any(|l| l == "page granted") && lines.iter().any(|l| l == "frame denied")
        });
        assert!(
            v.evaluate_script(
                "document.body.append(document.querySelector('iframe').cloneNode(true))"
            ),
            "{events:?}"
        );
        // The cloned frame is a window of its own and asks with its own origin.
        pump_until(&mut v, &mut events, |events| {
            console(events)
                .iter()
                .filter(|l| l.as_str() == "frame denied")
                .count()
                >= 2
        });
        let lines = console(&events);
        assert_eq!(lines.iter().filter(|l| *l == "page granted").count(), 1);
        assert_eq!(lines.iter().filter(|l| *l == "frame denied").count(), 2);
        let decisions = v.permission_decisions();
        let b_denied = decisions
            .iter()
            .filter(|r| r.origin == "https://b.test" && r.decision == PermissionDecision::Deny)
            .count();
        assert_eq!(b_denied, 2, "{decisions:?}");
        let a_allowed = decisions
            .iter()
            .filter(|r| r.origin == "https://a.test" && r.decision == PermissionDecision::Allow)
            .count();
        assert_eq!(a_allowed, 1, "{decisions:?}");
        for (origin, _) in log.lock().unwrap().iter() {
            assert!(origin == "https://a.test" || origin == "https://b.test");
        }
    });
}

#[test]
fn delegate_vetoes_the_handler_but_the_event_stream_stays() {
    big_stack(|| {
        for (delegate_answer, handler_answer, expected) in [
            (PermissionDecision::Allow, WebDecision::Deny, "denied"),
            (PermissionDecision::Deny, WebDecision::Grant, "denied"),
            (PermissionDecision::Allow, WebDecision::Grant, "granted"),
        ] {
            let mock = Arc::new(MockFetcher::new());
            mock.respond(PAGE, 200, &[HTML], query_page());
            let log = Arc::new(Mutex::new(Vec::new()));
            let delegate = Rules {
                answer: Box::new(move |_, _| delegate_answer),
                log: Arc::clone(&log),
            };
            let mut v = view(Box::new(delegate), mock);
            v.set_permission_handler(move |_| handler_answer.clone());
            let events = settle(&mut v);
            assert_eq!(console(&events), [expected], "{events:?}");
            assert!(
                events.iter().any(|e| matches!(
                    e,
                    ViewEvent::WebPermission { origin, .. } if origin == "https://a.test"
                )),
                "the WebPermission event stream must stay: {events:?}"
            );
            let decisions = v.permission_decisions();
            assert_eq!(decisions.len(), 1);
            assert_eq!(decisions[0].decision, delegate_answer);
        }
    });
}

#[test]
fn delegates_deny_opaque_frames_without_asking() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            br#"<!doctype html><iframe sandbox="allow-scripts" srcdoc="
                <script>navigator.permissions.query({name:'clipboard-read'})
                    .then(s=>console.log('opaque '+s.state));</script>
            "></iframe>"#,
        );
        let log = Arc::new(Mutex::new(Vec::new()));
        let delegate = Rules::new(&log, |_, _| PermissionDecision::Allow);
        let mut v = view(Box::new(delegate), mock);
        let mut events = Vec::new();
        pump_until(&mut v, &mut events, |events| {
            console(events).iter().any(|l| l == "opaque denied")
        });
        assert!(log.lock().unwrap().is_empty(), "{events:?}");
        assert!(v.permission_decisions().is_empty());
    });
}

#[test]
fn permission_requests_are_capped_per_document_and_the_record_is_bounded() {
    big_stack(|| {
        // Each document has 128 requests. The 200 queries reach the delegate only 128 times.
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            br#"<!doctype html><script>
                for (let i = 0; i < 200; i++) {
                    navigator.permissions.query({name:'notifications'})
                        .then(s=>console.log(s.state));
                }
            </script>"#,
        );
        let log = Arc::new(Mutex::new(Vec::new()));
        let delegate = Rules::new(&log, |_, _| PermissionDecision::Allow);
        let mut v = view(Box::new(delegate), mock);
        let events = settle(&mut v);
        let lines = console(&events);
        assert_eq!(lines.iter().filter(|l| *l == "granted").count(), 128);
        assert_eq!(lines.iter().filter(|l| *l == "denied").count(), 72);
        assert_eq!(log.lock().unwrap().len(), 128);
        assert_eq!(v.permission_decisions().len(), 128);
    });
    big_stack(|| {
        // `find_in_page` is not part of the document budget; the view's decision record is
        // bounded to the newest MAX_PERMISSION_DECISIONS decisions.
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            b"<!doctype html><p>needle</p><script>0</script>",
        );
        let log = Arc::new(Mutex::new(Vec::new()));
        let delegate = Rules::new(&log, |_, _| PermissionDecision::Allow);
        let mut v = view(Box::new(delegate), mock);
        settle(&mut v);
        let calls = MAX_PERMISSION_DECISIONS + 44;
        for _ in 0..calls {
            let _ = v.find_in_page("needle");
        }
        assert_eq!(log.lock().unwrap().len(), calls);
        let decisions = v.permission_decisions();
        assert_eq!(decisions.len(), MAX_PERMISSION_DECISIONS);
        assert!(
            decisions
                .iter()
                .all(|r| matches!(r.request, WebRequest::FindInPage)),
            "{decisions:?}"
        );
    });
}

#[test]
fn delegate_answers_find_in_page_and_before_unload() {
    big_stack(|| {
        // `find_in_page` is allowed by the delegate without a handler, and refused on Deny.
        for (answer, expected) in [
            (PermissionDecision::Allow, true),
            (PermissionDecision::Deny, false),
        ] {
            let mock = Arc::new(MockFetcher::new());
            mock.respond(
                PAGE,
                200,
                &[HTML],
                b"<!doctype html><p>needle</p><script>0</script>",
            );
            let log = Arc::new(Mutex::new(Vec::new()));
            let delegate = Rules::new(&log, move |_, _| answer);
            let mut v = view(Box::new(delegate), mock);
            settle(&mut v);
            assert_eq!(v.find_in_page("needle"), expected);
            let decisions = v.permission_decisions();
            assert_eq!(decisions.len(), 1);
            assert!(matches!(decisions[0].request, WebRequest::FindInPage));
            assert_eq!(decisions[0].decision, answer);
        }
    });
    big_stack(|| {
        // A denied beforeunload permission means no prompt, so the document may leave; only an
        // allowing delegate with a handler that returns `Cancel` keeps it.
        let body = br#"<!doctype html><style>button{display:block;height:50px;width:150px}</style>
            <button>ok</button><script>window.onbeforeunload=e=>{e.returnValue="stay"};</script>"#;
        for (answer, handler, stays) in [
            (PermissionDecision::Deny, None, false),
            (PermissionDecision::Allow, None, false),
            (PermissionDecision::Allow, Some(WebDecision::Cancel), true),
            (PermissionDecision::Deny, Some(WebDecision::Cancel), false),
        ] {
            let mock = Arc::new(MockFetcher::new());
            mock.respond(PAGE, 200, &[HTML], body);
            let log = Arc::new(Mutex::new(Vec::new()));
            let delegate = Rules::new(&log, move |_, r| match r {
                WebRequest::BeforeUnload => answer,
                _ => PermissionDecision::Allow,
            });
            let mut v = view(Box::new(delegate), mock);
            v.set_load_mode(LoadMode::Immediate);
            if let Some(answer) = handler.clone() {
                v.set_permission_handler(move |_| answer.clone());
            }
            settle(&mut v);
            let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
            for down in [true, false] {
                v.send_input(if down {
                    InputEvent::PointerDown {
                        x: 10.0,
                        y: 25.0,
                        button,
                        modifiers,
                    }
                } else {
                    InputEvent::PointerUp {
                        x: 10.0,
                        y: 25.0,
                        button,
                        modifiers,
                    }
                });
            }
            for _ in 0..5 {
                v.pump(Instant::now());
                let _ = v.drain_events();
            }
            v.load_html("<p>other", Url::parse("https://a.test/other").unwrap());
            // A refused navigation emits no `LoadFinished`, so pump a bounded number of turns
            // instead of waiting for one.
            let mut seen_file = false;
            for _ in 0..30 {
                v.pump(Instant::now());
                seen_file |= v.drain_events().iter().any(|e| {
                    matches!(
                        e,
                        ViewEvent::WebPermission {
                            request: WebRequest::BeforeUnload,
                            ..
                        }
                    )
                });
                std::thread::sleep(Duration::from_millis(1));
            }
            let other = v.url().is_some_and(|u| u.as_str().ends_with("/other"));
            assert_eq!(other, !stays, "{answer:?} {handler:?}");
            assert_eq!(seen_file, handler.is_some(), "{answer:?} {handler:?}");
            assert!(v.permission_decisions().iter().any(|r| {
                matches!(r.request, WebRequest::BeforeUnload) && r.decision == answer
            }));
        }
    });
    big_stack(|| {
        // `AllowAll` stays navigation-only: headless permissions are denied and recorded.
        let mock = Arc::new(MockFetcher::new());
        mock.respond(PAGE, 200, &[HTML], query_page());
        let mut v = view(Box::new(lodestone::AllowAll), mock);
        let events = settle(&mut v);
        assert_eq!(console(&events), ["denied"], "{events:?}");
        let decisions = v.permission_decisions();
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0].decision, PermissionDecision::Deny);
        assert!(!v.find_in_page("anything"));
    });
}
