//! Declarative refresh (`<meta http-equiv=refresh>`, the `Refresh` header) and favicon discovery,
//! through `View` with a `MockFetcher` and explicit `pump(now)` times.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    EmbedderDelegate, Engine, EngineConfig, NavigationCause, NavigationDecision, NavigationRequest,
    ResourceDecision, ResourcePolicy, ResourceRequest, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<(String, NavigationCause)>>>);

impl EmbedderDelegate for Log {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        self.0.lock().unwrap().push((r.url.to_string(), r.cause));
        NavigationDecision::Allow
    }
}

struct Setup {
    view: View,
    log: Log,
    mock: Arc<MockFetcher>,
}

fn setup_with(policy: Option<Arc<dyn ResourcePolicy>>) -> Setup {
    let engine = Engine::new(EngineConfig::default());
    let log = Log::default();
    let mock = Arc::new(MockFetcher::new());
    let view = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(log.clone()),
            fetcher: Some(mock.clone()),
            policy,
        },
    );
    Setup { view, log, mock }
}

fn setup() -> Setup {
    setup_with(None)
}

fn page(mock: &MockFetcher, url: &str, headers: &[(&str, &str)], body: &str) {
    let mut h = vec![("Content-Type", "text/html; charset=utf-8")];
    h.extend_from_slice(headers);
    mock.respond(url, 200, &h, body.as_bytes());
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn causes(log: &Log) -> Vec<(String, NavigationCause)> {
    log.0.lock().unwrap().clone()
}

fn meta(content: &str) -> String {
    format!("<meta http-equiv=\"refresh\" content=\"{content}\"><p>hi")
}

#[test]
fn refresh_fires_after_the_delay_and_not_before() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], &meta("5; url=/next"));
    page(&s.mock, "http://a.test/next", &[], "<p>next");
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    let st = s.view.pump(t0);
    assert_eq!(st.next_wakeup, Some(t0 + secs(5)));
    // The deadline is fixed by the first pump; later pumps report the same one.
    let st = s.view.pump(t0 + secs(2));
    assert_eq!(st.next_wakeup, Some(t0 + secs(5)));
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/");
    s.view.drain_events();
    let st = s.view.pump(t0 + secs(5) - Duration::from_millis(1));
    assert_eq!(st.next_wakeup, Some(t0 + secs(5)));
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/");
    s.view.pump(t0 + secs(5));
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/next");
    let ev = s.view.drain_events();
    assert!(
        ev.iter().any(
            |e| matches!(e, ViewEvent::NavigationStarted { url, .. } if url.path() == "/next")
        )
    );
    assert_eq!(
        causes(&s.log).last().unwrap(),
        &("http://a.test/next".to_string(), NavigationCause::Refresh)
    );
    // A delay over zero adds a history entry.
    assert!(s.view.can_go_back());
    // The new page has no refresh: nothing more to wait for.
    assert_eq!(s.view.pump(t0 + secs(6)).next_wakeup, None);
}

#[test]
fn delay_zero_fires_at_once_and_replaces_the_entry() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], &meta("0;url=next"));
    page(&s.mock, "http://a.test/next", &[], "<p>next");
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    s.view.pump(t0);
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/next");
    assert!(!s.view.can_go_back(), "delay 0 replaces the entry");
}

#[test]
fn refresh_without_target_reloads_the_same_url() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], &meta("3"));
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    s.view.pump(t0);
    s.view.pump(t0 + secs(3));
    let calls = s.mock.calls();
    assert_eq!(calls.len(), 2, "fetched again");
    assert_eq!(causes(&s.log).last().unwrap().1, NavigationCause::Refresh);
    assert!(!s.view.can_go_back());
    // The rebuilt page refreshes again, three seconds after the pump that committed it.
    let st = s.view.pump(t0 + secs(4));
    assert_eq!(st.next_wakeup, Some(t0 + secs(6)));
}

#[test]
fn explicit_same_url_replaces_the_entry() {
    let mut s = setup();
    page(&s.mock, "http://a.test/p", &[], &meta("1;url=/p"));
    s.view.load_url("http://a.test/p");
    let t0 = Instant::now();
    s.view.pump(t0);
    s.view.pump(t0 + secs(1));
    assert_eq!(s.mock.calls().len(), 2);
    assert!(!s.view.can_go_back());
}

#[test]
fn stop_cancels() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], &meta("5;url=/next"));
    page(&s.mock, "http://a.test/next", &[], "<p>next");
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    s.view.pump(t0);
    s.view.stop();
    let st = s.view.pump(t0 + secs(10));
    assert_eq!(st.next_wakeup, None);
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/");
}

#[test]
fn a_user_navigation_cancels() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], &meta("5;url=/next"));
    page(&s.mock, "http://a.test/other", &[], "<p>other");
    page(&s.mock, "http://a.test/next", &[], "<p>next");
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    s.view.pump(t0);
    s.view.load_url("http://a.test/other");
    s.view.pump(t0 + secs(1));
    let st = s.view.pump(t0 + secs(10));
    assert_eq!(st.next_wakeup, None);
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/other");
}

#[test]
fn blocked_targets_do_nothing() {
    for target in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "ftp://a.test/x",
    ] {
        let mut s = setup();
        page(
            &s.mock,
            "http://a.test/",
            &[],
            &meta(&format!("0;url={target}")),
        );
        s.view.load_url("http://a.test/");
        let t0 = Instant::now();
        s.view.pump(t0);
        s.view.pump(t0 + secs(1));
        assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/", "{target}");
        assert_eq!(causes(&s.log).len(), 1, "{target}: no navigation was asked");
        let ev = s.view.drain_events();
        assert!(
            !ev.iter().any(|e| matches!(e, ViewEvent::LoadFailed { .. })),
            "{target}: {ev:?}"
        );
    }
}

#[test]
fn invalid_content_schedules_nothing() {
    for content in ["-1", "abc", "", "86401", "5; url=http://[bad"] {
        let mut s = setup();
        page(&s.mock, "http://a.test/", &[], &meta(content));
        s.view.load_url("http://a.test/");
        assert_eq!(
            s.view.pump(Instant::now()).next_wakeup,
            None,
            "content {content:?}"
        );
    }
}

#[test]
fn the_first_valid_meta_wins_and_mutations_are_ignored() {
    let mut s = setup();
    let body = "<meta http-equiv=refresh content=bad><meta http-equiv=REFRESH content='2;url=/one'>\
                <meta http-equiv=refresh content='1;url=/two'>";
    page(&s.mock, "http://a.test/", &[], body);
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    assert_eq!(s.view.pump(t0).next_wakeup, Some(t0 + secs(2)));
    // Removing every meta after the build does not cancel it.
    s.view.mutate(|d| {
        for m in d.elements_by_tag("meta") {
            d.detach(m);
        }
    });
    assert_eq!(s.view.pump(t0 + secs(1)).next_wakeup, Some(t0 + secs(2)));
}

#[test]
fn a_meta_added_later_arms_once_and_stop_cannot_be_undone_by_mutation() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], "<p>plain");
    s.view.load_url("http://a.test/");
    s.view.mutate(|d| {
        let m = d.create_element("meta");
        d.set_attribute(m, "http-equiv", "refresh");
        d.set_attribute(m, "content", "1");
        let head = d.elements_by_tag("head")[0];
        d.append_child(head, m);
    });
    let now = Instant::now();
    assert_eq!(s.view.pump(now).next_wakeup, Some(now + secs(1)));
    s.view.stop();
    s.view.mutate(|d| {
        let m = d.elements_by_tag("meta")[0];
        d.set_attribute(m, "content", "0;url=/replaced");
    });
    assert_eq!(s.view.pump(now + secs(2)).next_wakeup, None);
    assert_eq!(causes(&s.log).len(), 1);
}

#[test]
fn changed_meta_must_pass_the_same_navigation_checks() {
    for (url, allowed) in [
        ("/ok", true),
        ("javascript:alert(1)", false),
        ("file:///private", false),
    ] {
        let mut s = setup();
        page(
            &s.mock,
            "http://a.test/",
            &[],
            "<meta http-equiv=refresh content=invalid>",
        );
        page(&s.mock, "http://a.test/ok", &[], "ok");
        s.view.load_url("http://a.test/");
        s.view.mutate(|d| {
            let m = d.elements_by_tag("meta")[0];
            d.set_attribute(m, "content", &format!("1;url={url}"));
        });
        let now = Instant::now();
        s.view.pump(now);
        s.view.pump(now + secs(2));
        let nav = causes(&s.log);
        assert_eq!(nav.len(), if allowed { 2 } else { 1 }, "{url}");
        if allowed {
            assert_eq!(
                nav[1],
                ("http://a.test/ok".into(), NavigationCause::Refresh)
            );
        }
    }
}

#[test]
fn target_resolves_against_the_base() {
    let mut s = setup();
    page(
        &s.mock,
        "http://a.test/dir/",
        &[],
        "<base href=http://b.test/x/><meta http-equiv=refresh content='0;url=y'>",
    );
    page(&s.mock, "http://b.test/x/y", &[], "<p>y");
    s.view.load_url("http://a.test/dir/");
    s.view.pump(Instant::now());
    assert_eq!(s.view.url().unwrap().as_str(), "http://b.test/x/y");
}

#[test]
fn refresh_header_works_and_wins_over_the_meta() {
    let mut s = setup();
    page(
        &s.mock,
        "http://a.test/",
        &[("Refresh", "4; url=/h")],
        &meta("1;url=/m"),
    );
    page(&s.mock, "http://a.test/h", &[], "<p>h");
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    assert_eq!(s.view.pump(t0).next_wakeup, Some(t0 + secs(4)));
    s.view.pump(t0 + secs(4));
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/h");
}

#[test]
fn invalid_refresh_header_falls_back_to_the_meta() {
    let mut s = setup();
    page(
        &s.mock,
        "http://a.test/",
        &[("Refresh", "soon")],
        &meta("2"),
    );
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    assert_eq!(s.view.pump(t0).next_wakeup, Some(t0 + secs(2)));
}

#[test]
fn refresh_header_alone_and_relative_to_the_document_url() {
    let mut s = setup();
    page(
        &s.mock,
        "http://a.test/d/p",
        &[("refresh", "0;url=q")],
        "<p>p",
    );
    page(&s.mock, "http://a.test/d/q", &[], "<p>q");
    s.view.load_url("http://a.test/d/p");
    s.view.pump(Instant::now());
    assert_eq!(s.view.url().unwrap().as_str(), "http://a.test/d/q");
}

#[test]
fn instant_refresh_loop_stops_at_the_cap() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], &meta("0"));
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    for _ in 0..100 {
        s.view.pump(t0);
    }
    // The load plus 20 refreshes.
    assert_eq!(s.mock.calls().len(), 21);
    assert_eq!(s.view.pump(t0).next_wakeup, None);
}

#[test]
fn a_user_navigation_resets_the_loop_count() {
    let mut s = setup();
    page(&s.mock, "http://a.test/", &[], &meta("0"));
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    for _ in 0..100 {
        s.view.pump(t0);
    }
    s.view.reload();
    for _ in 0..100 {
        s.view.pump(t0);
    }
    assert_eq!(s.mock.calls().len(), 21 + 21);
}

#[test]
fn deferred_mode_refresh_commits_by_pump() {
    let mut s = setup();
    s.view.set_load_mode(lodestone::LoadMode::Deferred);
    page(&s.mock, "http://a.test/", &[], &meta("0;url=/n"));
    page(&s.mock, "http://a.test/n", &[], "<p>n");
    s.view.load_url("http://a.test/");
    let t0 = Instant::now();
    let end = t0 + secs(10);
    while s.view.url().is_none_or(|x| x.path() != "/n") {
        s.view.pump(Instant::now());
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn icon_of(events: &[ViewEvent]) -> Vec<Option<Url>> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::FaviconChanged { url, .. } => Some(url.clone()),
            _ => None,
        })
        .collect()
}

fn load(body: &str) -> (Setup, Vec<ViewEvent>) {
    let mut s = setup();
    page(&s.mock, "http://a.test/dir/page", &[], body);
    s.view.load_url("http://a.test/dir/page");
    let ev = s.view.drain_events();
    (s, ev)
}

#[test]
fn favicon_prefers_32x32_or_any_then_the_first() {
    let (_s, ev) = load(
        "<link rel=icon href=a.png sizes=16x16><link rel=icon href=b.png sizes='16x16 32x32'>\
         <link rel=icon href=c.svg sizes=any>",
    );
    assert_eq!(icon_of(&ev), vec![Some(u("http://a.test/dir/b.png"))]);
    let (_s, ev) =
        load("<link rel=icon href=a.png sizes=16x16><link rel=icon href=c.svg sizes=ANY>");
    assert_eq!(icon_of(&ev), vec![Some(u("http://a.test/dir/c.svg"))]);
    let (_s, ev) = load("<link rel=icon href=a.png sizes=16x16><link rel=icon href=b.png>");
    assert_eq!(icon_of(&ev), vec![Some(u("http://a.test/dir/a.png"))]);
}

#[test]
fn favicon_rel_variants_and_resolution() {
    let (_s, ev) = load("<link rel='shortcut icon' href='/fav.ico'>");
    assert_eq!(icon_of(&ev), vec![Some(u("http://a.test/fav.ico"))]);
    let (_s, ev) = load("<link rel=apple-touch-icon href=//cdn.test/t.png>");
    assert_eq!(icon_of(&ev), vec![Some(u("http://cdn.test/t.png"))]);
    let (_s, ev) = load("<base href=http://b.test/x/><link rel=ICON href=i.png>");
    assert_eq!(icon_of(&ev), vec![Some(u("http://b.test/x/i.png"))]);
    // Not icons: other rels, a missing href.
    let (_s, ev) = load("<link rel=stylesheet href=s.css><link rel=icon><link rel=iconic href=x>");
    assert!(icon_of(&ev).is_empty());
}

#[test]
fn favicon_event_comes_after_the_title_and_none_clears_an_icon() {
    let (mut s, ev) = load("<title>T</title><link rel=icon href=i.png>");
    assert_eq!(icon_of(&ev), vec![Some(u("http://a.test/dir/i.png"))]);
    // The same icon on the next page is not reported again; no link clears it with `None`.
    page(
        &s.mock,
        "http://a.test/two",
        &[],
        "<link rel=icon href=/dir/i.png>",
    );
    page(&s.mock, "http://a.test/three", &[], "<p>no icon");
    s.view.load_url("http://a.test/two");
    assert!(icon_of(&s.view.drain_events()).is_empty());
    s.view.load_url("http://a.test/three");
    assert_eq!(icon_of(&s.view.drain_events()), vec![None]);
    let t = ev
        .iter()
        .position(|e| matches!(e, ViewEvent::TitleChanged { .. }))
        .unwrap();
    let f = ev
        .iter()
        .position(|e| matches!(e, ViewEvent::FaviconChanged { .. }))
        .unwrap();
    assert!(t < f);
}

#[test]
fn blocked_icon_urls_are_not_reported() {
    // Scheme not allowed, `file:` from an http page, and a bad port.
    let (_s, ev) = load(
        "<link rel=icon href='javascript:x'><link rel=icon href='file:///etc/f.ico'>\
         <link rel=icon href='http://a.test:25/f.ico'>",
    );
    assert!(icon_of(&ev).is_empty());
    // A blocked candidate is skipped, the next one is used.
    let (_s, ev) =
        load("<link rel=icon href='file:///f.ico' sizes=32x32><link rel=icon href=ok.ico>");
    assert_eq!(icon_of(&ev), vec![Some(u("http://a.test/dir/ok.ico"))]);
}

struct DenyHost;

impl ResourcePolicy for DenyHost {
    fn resource_request(&self, r: &ResourceRequest) -> ResourceDecision {
        if r.url.host_str() == Some("evil.test") {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_embedder_policy_can_block_the_icon() {
    let mut s = setup_with(Some(Arc::new(DenyHost)));
    page(
        &s.mock,
        "http://a.test/",
        &[],
        "<link rel=icon href=http://evil.test/i.png>",
    );
    s.view.load_url("http://a.test/");
    assert!(icon_of(&s.view.drain_events()).is_empty());
}

#[test]
fn favicon_is_reported_again_when_the_links_change() {
    let (mut s, ev) = load("<link rel=icon href=a.png>");
    assert_eq!(icon_of(&ev).len(), 1);
    s.view.mutate(|d| {
        let link = d.elements_by_tag("link")[0];
        d.set_attribute(link, "href", "b.png");
    });
    s.view.pump(Instant::now());
    assert_eq!(
        icon_of(&s.view.drain_events()),
        vec![Some(u("http://a.test/dir/b.png"))]
    );
    // An unrelated change reports nothing.
    s.view.mutate(|d| {
        let link = d.elements_by_tag("link")[0];
        d.set_attribute(link, "media", "print");
    });
    s.view.pump(Instant::now());
    assert!(icon_of(&s.view.drain_events()).is_empty());
}

#[test]
fn favicon_prefers_the_closest_suitable_square_and_skips_empty_links() {
    let (_, events) = load(
        "<link rel=icon href='' sizes=any><link rel=icon href=a sizes=16x16><link rel=icon href=b sizes=128x128><link rel=icon href=c sizes='32x24 48X48'><link rel=icon href=d sizes=064x064>",
    );
    assert_eq!(icon_of(&events), vec![Some(u("http://a.test/dir/c"))]);
}
