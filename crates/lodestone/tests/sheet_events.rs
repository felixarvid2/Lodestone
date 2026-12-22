//! `load` and `error` events of `<link rel=stylesheet>`, `<link rel=preload as=style>` and
//! `<style>` elements.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, Fetcher, LoadMode, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

const PAGE: &str = "https://a.test/page";
const HTML: (&str, &str) = ("Content-Type", "text/html");
const CSS: (&str, &str) = ("Content-Type", "text/css");

/// Logs the events of `link` as `<name>:<type>`.
const WATCH: &str = "function watch(e,name){e.onload=()=>console.log(name+':load');\
     e.onerror=()=>console.log(name+':error');return e}\
     function add(name,href,rel){const l=document.createElement('link');l.rel=rel||'stylesheet';\
     if(rel)l.as='style';l.href=href;watch(l,name);document.head.append(l);return l}";

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// A server with `a.css` and `b.css`, `imports.css` (imports `a.css`), `broken.css` (imports a
/// missing sheet) and the page `html`.
fn server(html: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    for (name, css) in [
        ("a", "p{color:red}"),
        ("b", "p{color:blue}"),
        ("imports", "@import 'a.css';"),
        ("broken", "@import 'missing.css'; p{color:red}"),
    ] {
        mock.respond(
            &format!("https://a.test/{name}.css"),
            200,
            &[CSS],
            css.as_bytes(),
        );
    }
    mock
}

fn view(fetcher: &Arc<MockFetcher>, mode: LoadMode) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher.clone() as Arc<dyn Fetcher>),
            policy: None,
        },
    );
    v.set_load_mode(mode);
    v.load_url(PAGE);
    v
}

/// Pumps until the page has loaded and nothing more came for 60 pumps (over 60 ms); the console lines.
fn run(v: &mut View) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let (mut lines, mut loaded, mut quiet) = (Vec::new(), false, 0);
    while quiet < 60 {
        assert!(Instant::now() < deadline, "still pending: {lines:?}");
        v.pump(Instant::now());
        let before = lines.len();
        for e in v.drain_events() {
            match e {
                ViewEvent::Console { message, .. } => lines.push(message),
                ViewEvent::ScriptError { message } => panic!("{message}"),
                ViewEvent::LoadFinished { .. } => loaded = true,
                _ => {}
            }
        }
        let idle = loaded && v.pending_subresources() == 0 && lines.len() == before;
        quiet = if idle { quiet + 1 } else { 0 };
        std::thread::sleep(Duration::from_millis(1));
    }
    lines
}

/// The console lines of `html` (with [`WATCH`] in its head), the same in both load modes once
/// sorted.
fn both_modes(html: &'static str) -> Vec<String> {
    let html = format!("<!doctype html><head><script>{WATCH}</script>{html}");
    let run_in = |mode| {
        let mock = server(&html);
        let mut lines = run(&mut view(&mock, mode));
        lines.sort();
        lines
    };
    let immediate = run_in(LoadMode::Immediate);
    assert_eq!(immediate, run_in(LoadMode::Deferred));
    immediate
}

#[test]
fn links_and_styles_report_load_or_error_once() {
    big_stack(|| {
        let lines = both_modes(
            "<link rel=stylesheet href=a.css onload=\"console.log('parsed:load')\">\
             <style onload=\"console.log('style:load')\">p{margin:0}</style>\
             <style onload=\"console.log('style-import:load')\">@import 'b.css';</style>\
             <style onerror=\"console.log('style-broken:error')\">@import 'missing.css';</style>\
             <body><p>x</p><script>add('inserted','b.css');add('missing','missing.css');\
             add('imports','imports.css');add('broken','broken.css');add('empty','');\
             add('data','data:text/css,p{padding:0}')</script>",
        );
        assert_eq!(
            lines,
            [
                "broken:error",
                "data:load",
                "imports:load",
                "inserted:load",
                "missing:error",
                "parsed:load",
                "style-broken:error",
                "style-import:load",
                "style:load",
            ]
        );
    });
}

#[test]
fn the_sheet_applies_at_its_load_event_and_the_window_loads_after_it() {
    big_stack(|| {
        for mode in [LoadMode::Immediate, LoadMode::Deferred] {
            let html = format!(
                "<!doctype html><script>{WATCH}</script><body><p>x</p><script>\
                 const l=document.createElement('link');l.rel='stylesheet';l.href='a.css';\
                 l.onload=()=>console.log(getComputedStyle(document.querySelector('p')).color+' '\
                 +document.styleSheets.length);document.head.append(l);\
                 onload=()=>console.log('window')</script>"
            );
            let mock = server(&html);
            assert_eq!(
                run(&mut view(&mock, mode)),
                ["rgb(255, 0, 0) 1", "window"],
                "{mode:?}"
            );
        }
    });
}

#[test]
fn another_sheet_and_a_new_insertion_report_again_and_nothing_else_does() {
    big_stack(|| {
        // Each step waits for the event of the one before it. `media` and an unrelated change
        // load nothing.
        let lines = both_modes(
            "<body><p>x</p><script>const steps=[l=>l.href='b.css',l=>l.href='missing.css',\
             l=>{l.media='print';l.href='a.css'},\
             l=>{l.media='all';l.remove();setTimeout(()=>document.head.append(l),10)},\
             l=>{l.media='print';document.head.append(document.createElement('style'))}];\
             const l=document.createElement('link');l.rel='stylesheet';l.href='a.css';let n=0;\
             l.onload=l.onerror=e=>{console.log(n+' '+e.type+' '+l.getAttribute('href'));\
             const s=steps[n++];if(s)setTimeout(()=>s(l),0)};document.head.append(l)</script>",
        );
        assert_eq!(
            lines,
            [
                "0 load a.css",
                "1 load b.css",
                "2 error missing.css",
                "3 load a.css",
                "4 load a.css",
            ]
        );
    });
}

#[test]
fn a_preloaded_sheet_reports_without_applying_and_is_not_fetched_twice() {
    big_stack(|| {
        for mode in [LoadMode::Immediate, LoadMode::Deferred] {
            let html = format!(
                "<!doctype html><script>{WATCH}</script>\
                 <link rel=preload as=style href=a.css onload=\"\
                 console.log('preload '+document.styleSheets.length);\
                 this.onload=()=>console.log('sheet '+document.styleSheets.length);\
                 this.rel='stylesheet'\">\
                 <link rel=preload as=script href=a.css onload=\"console.log('other')\">\
                 <body><p>x</p><script>add('missing','missing.css','preload')</script>"
            );
            let mock = server(&html);
            let mut lines = run(&mut view(&mock, mode));
            lines.sort();
            assert_eq!(lines, ["missing:error", "preload 0", "sheet 1"], "{mode:?}");
            let fetched = mock
                .calls()
                .iter()
                .filter(|r| r.url == Url::parse("https://a.test/a.css").unwrap())
                .count();
            assert_eq!(fetched, 1, "{mode:?}");
        }
    });
}

#[test]
fn frame_documents_report_their_sheets_before_their_load() {
    big_stack(|| {
        for mode in [LoadMode::Immediate, LoadMode::Deferred] {
            let mock = server("<!doctype html><iframe src=frame.html></iframe>");
            let frame = format!(
                "<!doctype html><script>{WATCH};onload=()=>{{console.log('window');\
                 add('late','b.css')}}</script><style onload=\"console.log('style:load')\"></style>\
                 <body><p>x</p><script>add('a','a.css');add('missing','missing.css')</script>"
            );
            mock.respond("https://a.test/frame.html", 200, &[HTML], frame.as_bytes());
            let mut lines = run(&mut view(&mock, mode));
            let window = lines
                .iter()
                .position(|l| l == "window")
                .expect("frame load");
            lines[..window].sort();
            assert_eq!(
                lines,
                [
                    "a:load",
                    "missing:error",
                    "style:load",
                    "window",
                    "late:load"
                ],
                "{mode:?}"
            );
        }
    });
}
