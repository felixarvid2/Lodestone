//! The HTTP memory cache (`lode_net::CachingFetcher`) under a `View`: a second visit is served
//! from the cache, a reload is not, and a cached document still passes the engine's policy.
//! A `MockFetcher` stands in for the network (no sockets).

use std::sync::Arc;

use lode_net::MockFetcher;
use lode_net::{CacheMode, CachingFetcher, CancelToken, FetchError, FetchRequest, FetchResponse};
use lodestone::{
    AllowAll, Engine, EngineConfig, Fetcher, ResourceDecision, ResourcePolicy, ResourceRequest,
    Url, View, ViewConfig, ViewEvent, ViewServices,
};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Lets the test keep a handle on the mock the cache wraps.
struct Shared(Arc<MockFetcher>);

impl Fetcher for Shared {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        self.0.fetch(req, cancel)
    }
}

/// A shared handle on a caching fetcher, so the test can read its counters.
struct Handle(Arc<CachingFetcher<Shared>>);

impl Fetcher for Handle {
    fn fetch(&self, r: &FetchRequest, c: &CancelToken) -> Result<FetchResponse, FetchError> {
        self.0.fetch(r, c)
    }
}

fn view(fetcher: Arc<dyn Fetcher>, policy: Option<Arc<dyn ResourcePolicy>>) -> View {
    Engine::new(EngineConfig::default()).create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy,
        },
    )
}

fn mock() -> Arc<MockFetcher> {
    let m = Arc::new(MockFetcher::new());
    m.respond(
        "http://a.test/",
        200,
        &[
            ("Content-Type", "text/html"),
            ("Cache-Control", "max-age=3600"),
            ("ETag", "\"v1\""),
        ],
        b"<p>cached page",
    );
    m
}

fn loaded(v: &mut View) -> bool {
    v.drain_events()
        .iter()
        .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
}

#[test]
fn revisit_uses_the_cache_and_reload_goes_to_the_network() {
    let m = mock();
    let cache = Arc::new(CachingFetcher::new(Shared(Arc::clone(&m))));
    let mut v = view(Arc::new(Handle(Arc::clone(&cache))), None);
    v.load_url("http://a.test/");
    assert!(loaded(&mut v));
    assert_eq!(m.calls().len(), 1);
    // Another navigation to the same URL: served from the cache, no request.
    v.load_url("http://a.test/");
    assert!(loaded(&mut v));
    assert_eq!(m.calls().len(), 1);
    assert_eq!(cache.cache().stats().hits, 1);
    // Reload validates: the request is sent, with `If-None-Match` and the `no-cache` mode.
    v.reload();
    assert!(loaded(&mut v));
    let calls = m.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].cache_mode, CacheMode::NoCache);
    assert!(
        calls[1]
            .headers
            .iter()
            .any(|(n, val)| n == "If-None-Match" && val == "\"v1\"")
    );
    // The embedder's own navigation keeps the default mode.
    assert_eq!(calls[0].cache_mode, CacheMode::Default);
}

/// Blocks every subresource and counts the questions.
struct Block(AtomicUsize);

impl ResourcePolicy for Block {
    fn resource_request(&self, _: &ResourceRequest) -> ResourceDecision {
        self.0.fetch_add(1, Ordering::SeqCst);
        ResourceDecision::Block
    }
}

/// Allows everything and counts the questions.
struct Count(AtomicUsize);

impl ResourcePolicy for Count {
    fn resource_request(&self, _: &ResourceRequest) -> ResourceDecision {
        self.0.fetch_add(1, Ordering::SeqCst);
        ResourceDecision::Allow
    }
}

fn green_at_origin(v: &mut View) -> bool {
    let f = v.render();
    f.rgba[..4] == [0, 128, 0, 255]
}

#[test]
fn a_cached_subresource_still_goes_through_resource_policy() {
    let m = Arc::new(MockFetcher::new());
    m.respond(
        "http://a.test/s.css",
        200,
        &[
            ("Content-Type", "text/css"),
            ("Cache-Control", "max-age=3600"),
        ],
        b".a{background:green}",
    );
    let shared = Arc::new(Handle(Arc::new(CachingFetcher::new(Shared(Arc::clone(
        &m,
    ))))));
    let html = "<style>body{margin:0}</style><link rel=stylesheet href=\"http://a.test/s.css\">\
                <div class=a style=\"width:10px;height:10px\"></div>";
    let load = |policy: Arc<dyn ResourcePolicy>| {
        let mut v = view(shared.clone(), Some(policy));
        v.load_html(html, Url::parse("http://a.test/page").unwrap());
        v.pump(std::time::Instant::now());
        green_at_origin(&mut v)
    };
    let allow = Arc::new(Count(AtomicUsize::new(0)));
    assert!(load(allow.clone()), "the sheet applies");
    assert_eq!(m.calls().len(), 1);
    // The sheet is in the cache now; a policy that blocks it still wins.
    let block = Arc::new(Block(AtomicUsize::new(0)));
    assert!(!load(block.clone()), "the blocked sheet does not apply");
    assert_eq!(block.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        m.calls().len(),
        1,
        "no request, and the cache was not asked"
    );
    // Allowed again: served from the cache, and the policy was asked again.
    assert!(load(allow.clone()));
    assert_eq!(allow.0.load(Ordering::SeqCst), 2);
    assert_eq!(m.calls().len(), 1);
}
