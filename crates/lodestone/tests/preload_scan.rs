//! The scripts and style sheets that a page's source names are requested together, before the
//! parser gets to them, and a script waits for the style sheets before it.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "http://example.test/";

/// Answers from a table. A file whose name is in `after` is answered only when the other one has
/// been requested, or with an error when that does not happen.
#[derive(Default)]
struct Site {
    files: HashMap<&'static str, (&'static str, String)>,
    after: Vec<(&'static str, &'static str)>,
    slow: Option<&'static str>,
    asked: Mutex<Vec<String>>,
    changed: Condvar,
}

impl Site {
    fn new(html: &str) -> Site {
        let mut site = Site::default();
        site.files.insert("", ("text/html", html.into()));
        site
    }

    fn js(mut self, name: &'static str, body: &str) -> Site {
        self.files.insert(name, ("text/javascript", body.into()));
        self
    }

    fn css(mut self, name: &'static str, body: &str) -> Site {
        self.files.insert(name, ("text/css", body.into()));
        self
    }

    fn after(mut self, name: &'static str, other: &'static str) -> Site {
        self.after.push((name, other));
        self
    }

    fn slow(mut self, name: &'static str) -> Site {
        self.slow = Some(name);
        self
    }
}

impl Fetcher for Site {
    fn fetch(
        &self,
        req: &FetchRequest,
        _cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let name = req.url.path().trim_start_matches('/').to_string();
        let mut asked = self.asked.lock().unwrap();
        asked.push(name.clone());
        self.changed.notify_all();
        for (_, other) in self.after.iter().filter(|(n, _)| *n == name) {
            let (guard, timeout) = self
                .changed
                .wait_timeout_while(asked, Duration::from_secs(10), |a| {
                    !a.iter().any(|n| n == other)
                })
                .unwrap();
            asked = guard;
            if timeout.timed_out() {
                return Err(FetchError::TimedOut);
            }
        }
        drop(asked);
        if self.slow == Some(&name) {
            std::thread::sleep(Duration::from_millis(80));
        }
        let (mime, body) = self.files.get(name.as_str()).ok_or(FetchError::TimedOut)?;
        Ok(FetchResponse::new(
            200,
            vec![("Content-Type".into(), (*mime).into())],
            Box::new(std::io::Cursor::new(body.clone().into_bytes())),
        ))
    }
}

/// Loads the page and returns its console messages and the files requested after it, sorted.
fn load(site: Site, mode: LoadMode) -> (Vec<String>, Vec<String>, View) {
    let site = Arc::new(site);
    let mut services = ViewServices::new(Box::new(AllowAll));
    services.fetcher = Some(site.clone());
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view_with(ViewConfig::default(), services);
    view.set_subresource_mode(mode);
    view.load_url(PAGE);
    let mut log = Vec::new();
    let end = Instant::now() + Duration::from_secs(20);
    let mut finished = false;
    while !finished && Instant::now() < end {
        view.pump(Instant::now());
        for event in view.drain_events() {
            match event {
                ViewEvent::Console { message, .. } | ViewEvent::ScriptError { message } => {
                    log.push(message);
                }
                ViewEvent::LoadFinished { .. } => finished = true,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(finished, "the load never finished: {log:?}");
    let mut asked = site.asked.lock().unwrap().split_off(1);
    asked.sort();
    (log, asked, view)
}

#[test]
fn scripts_and_sheets_are_requested_together() {
    let site = Site::new(
        "<!DOCTYPE html><script src=a.js></script><script src=b.js></script>\
         <link rel=stylesheet href=s.css><p>x</p><script src=c.js></script>",
    )
    .js("a.js", "console.log('a')")
    .js("b.js", "console.log('b')")
    .js("c.js", "console.log('c')")
    .css("s.css", "p{height:30px}")
    // The first script arrives last, and all of them after the sheet was asked for.
    .after("a.js", "s.css")
    .after("a.js", "c.js");
    let (log, asked, _) = load(site, LoadMode::Deferred);
    assert_eq!(log, ["a", "b", "c"], "they run in order");
    assert_eq!(asked, ["a.js", "b.js", "c.js", "s.css"], "each one once");
}

#[test]
fn a_script_sees_the_sheets_before_it() {
    for mode in [LoadMode::Deferred, LoadMode::Immediate] {
        let site = Site::new(
            "<!DOCTYPE html><body style=margin:0><link rel=stylesheet href=s.css>\
             <div></div><input>\
             <script>const d = document.querySelector('div'), i = document.querySelector('input');\
             console.log(d.offsetHeight, getComputedStyle(d).color)</script>\
             <link rel=stylesheet href=t.css>\
             <script>console.log(d.offsetHeight); i.focus(); console.log(scrollY)</script>",
        )
        .css("s.css", "div{height:30px;color:red}")
        .css("t.css", "div{height:5000px}input{position:fixed;top:0}")
        .slow("s.css");
        let (log, asked, _) = load(site, mode);
        assert_eq!(log, ["30 rgb(255, 0, 0)", "5000", "0"], "{mode:?}");
        assert_eq!(asked, ["s.css", "t.css"], "{mode:?}");
    }
}

#[test]
fn a_script_does_not_wait_for_a_sheet_after_it() {
    let site = Site::new(
        "<!DOCTYPE html><div></div><script>\
         console.log(document.querySelector('div').offsetHeight)</script>\
         <script src=a.js></script><link rel=stylesheet href=s.css>",
    )
    .js("a.js", "console.log(document.styleSheets.length)")
    .css("s.css", "div{height:30px}")
    .slow("s.css");
    let (log, ..) = load(site, LoadMode::Deferred);
    assert_eq!(log, ["0", "0"]);
}

#[test]
fn a_request_that_a_script_changed_is_made_anew() {
    let site = Site::new(
        "<!DOCTYPE html><script>document.head.innerHTML = '<base href=/new/>'</script>\
         <script src=a.js></script>",
    )
    .js("a.js", "console.log('old')")
    .js("new/a.js", "console.log('new')");
    let (log, asked, _) = load(site, LoadMode::Deferred);
    assert_eq!(log, ["new"]);
    assert_eq!(asked, ["a.js", "new/a.js"]);
}

#[test]
fn the_policy_of_the_page_covers_what_is_read_ahead() {
    // The refused script is reported once, and never requested; the one before the policy runs.
    let site = Site::new(
        "<!DOCTYPE html><script src=a.js></script>\
         <meta http-equiv=Content-Security-Policy content=\"script-src 'nonce-x'\">\
         <script src=b.js></script><script nonce=x src=c.js></script>",
    )
    .js(
        "a.js",
        "document.addEventListener('securitypolicyviolation', e => \
         console.log(e.effectiveDirective, e.blockedURI))",
    )
    .js("b.js", "console.log('b')")
    .js("c.js", "console.log('c')");
    let (log, asked, _) = load(site, LoadMode::Deferred);
    let own: Vec<_> = log.iter().filter(|m| !m.contains("refused")).collect();
    assert!(own.contains(&&"c".to_string()), "{log:?}");
    let reports = own.iter().filter(|m| m.starts_with("script-src")).count();
    assert_eq!(reports, 1, "{log:?}");
    assert_eq!(asked, ["a.js", "c.js"]);
}

#[test]
fn only_what_the_parser_would_ask_for_is_read_ahead() {
    let site = Site::new(
        "<!DOCTYPE html><!-- <script src=no1.js></script> -->\
         <template><script src=no2.js></script><link rel=stylesheet href=no.css></template>\
         <script nomodule src=no3.js></script><script type=text/plain src=no4.js></script>\
         <noscript><link rel=stylesheet href=no2.css></noscript>\
         <link rel=stylesheet media=print href=p.css>\
         <script>document.write('<script src=w.js><\\/script>')</script>\
         <script src=a.js></script>",
    )
    .js("w.js", "console.log('written')")
    .js("a.js", "console.log('a')")
    .css("p.css", "");
    let (log, asked, _) = load(site, LoadMode::Deferred);
    assert_eq!(log, ["written", "a"]);
    assert!(asked.iter().all(|n| !n.starts_with("no")), "{asked:?}");
}

#[test]
fn integrity_is_checked_for_what_is_read_ahead() {
    let site = Site::new(
        "<!DOCTYPE html><script src=a.js \
         integrity=sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=></script>\
         <script>console.log('after')</script>",
    )
    .js("a.js", "console.log('tampered')");
    let (log, asked, _) = load(site, LoadMode::Deferred);
    assert!(log.contains(&"after".to_string()), "{log:?}");
    assert!(!log.contains(&"tampered".to_string()), "{log:?}");
    assert_eq!(asked, ["a.js"]);
}

#[test]
fn a_sheet_that_never_comes_holds_scripts_for_two_seconds_at_most() {
    let site = Site::new(
        "<!DOCTYPE html><link rel=stylesheet href=s.css>\
         <script>console.log('one')</script><script>console.log('two')</script>",
    )
    .css("s.css", "")
    .after("s.css", "never");
    let start = Instant::now();
    let site = Arc::new(site);
    let mut services = ViewServices::new(Box::new(AllowAll));
    services.fetcher = Some(site);
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view_with(ViewConfig::default(), services);
    view.set_subresource_mode(LoadMode::Deferred);
    view.load_url(PAGE);
    let took = start.elapsed();
    let log: Vec<_> = view
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(log, ["one", "two"]);
    assert!(took >= Duration::from_millis(1900), "{took:?}");
    assert!(took < Duration::from_secs(8), "{took:?}");
}
