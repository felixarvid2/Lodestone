//! [`CachingFetcher`]: an opt-in HTTP memory cache (RFC 9111, a private single-user cache) that
//! wraps any [`Fetcher`] and is itself a [`Fetcher`], so the engine stays unaware of caching.
//!
//! # What is stored
//! - Only `GET` responses with status 200, 203, 204, 300, 301, 308, 404, 405, 410, 414 or 501
//!   (the heuristically cacheable statuses of RFC 9110) that are fresh or can be validated
//!   (they carry `ETag` or `Last-Modified`). `no-store` in the request or the response means
//!   not stored. `private` and requests carrying `Cookie` or `Authorization` are fine for a
//!   private cache. The cookie jar of `HttpFetcher` attaches cookies *below* this wrapper, so
//!   the cache cannot see them; that is acceptable for one user's browser (the cache is never
//!   shared between users). For the same reason a response with `Vary: Cookie` is not stored
//!   (the cache could not tell two cookie states apart). `Set-Cookie` and hop-by-hop headers are
//!   not kept in an entry.
//! - `Vary`: the request header values named by `Vary` are stored and must match for a hit
//!   (`Referer` is the request's referrer). `Vary: *` is never stored, so never served.
//! - Requests with `Range` or a conditional header (`If-*`) of their own, and non-`http(s)`
//!   URLs, pass through unchanged and unstored. Range requests are not supported.
//! - A body is buffered only up to `CacheLimits::max_entry_bytes` (default 8 MiB). A bigger
//!   response passes through unstored: only the prefix read so far is replayed, the rest streams
//!   from the transport. The whole cache holds at most `max_total_bytes` (64 MiB), `max_entries`
//!   (4096) and 8 variants per URL; least recently used entries are evicted.
//!
//! # Freshness
//! `max-age`, else `Expires` relative to `Date`, else (only without either) a heuristic of 10
//! percent of `Date` minus `Last-Modified`, at most one day. `s-maxage` is ignored (private
//! cache). `Age` is accounted (RFC 9111 4.2.3). `no-cache` in the response means always
//! validate. A stale entry is never served, with or without `must-revalidate` (also not when
//! validation fails): `stale-while-revalidate`, `stale-if-error` and request `max-stale` are not
//! supported. Request `no-cache`, `no-store`, `max-age` and `min-fresh` are honoured.
//! With `only-if-cached` a miss, bypass or required revalidation gives a local 504.
//!
//! # Requests at the same time
//! A request for what another one with the same key and headers is already fetching waits for it
//! (at most [`CACHE_JOIN_TIMEOUT`]) and is then served from the cache. When the answer could not
//! be stored, or matches another request only, it goes to the network after all.
//!
//! # Validation, invalidation, redirects
//! A stale entry with a validator is revalidated with `If-None-Match` / `If-Modified-Since`: a
//! 304 refreshes the stored headers and serves the stored body; any other response replaces (or
//! removes) the entry. A non-error response (status below 400) to an unsafe method (`POST`)
//! invalidates the URL and its same-origin `Location` and `Content-Location` (RFC 9111 4.4).
//! Stored 301 and 308 responses are served to the redirect driver like any other.
//!
//! # Security
//! The key is the top-level site of the request (`FetchRequest::top_level_url`, see
//! [`Site`](crate::origin::Site)) and the URL without its fragment: the cache is partitioned
//! like browsers' HTTP caches, so a page cannot learn whether another site's page loaded a
//! resource (from Resource Timing's `transferSize` or from how fast a load finishes). Requests
//! without a top-level URL share one partition. The cache lives in the [`HttpCache`] of one
//! wrapper; it is shared between views only if the embedder shares the `Arc<HttpCache>`. URL
//! policy, mixed-content upgrade and redirect hop checks run in the engine *before*
//! `Fetcher::fetch` is called, and MIME sniffing, status checks and body limits run *after* it
//! on whatever response comes back, so a cached response passes exactly the checks a network
//! response does; the cache only replaces the transport.

use std::collections::HashMap;
use std::io::{self, Cursor, ErrorKind, Read};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use url::Url;

use crate::cookies::parse_cookie_date;
use crate::limits::{
    BODY_CHUNK_BYTES, CACHE_JOIN_TIMEOUT, CACHE_MAX_ENTRIES, CACHE_MAX_ENTRY_BYTES,
    CACHE_MAX_HEADER_BYTES, CACHE_MAX_TOTAL_BYTES, CACHE_MAX_VARIANTS, TOTAL_TIMEOUT,
};
use crate::request::{
    CacheMode, CancelToken, FetchError, FetchRequest, FetchResponse, Fetcher, Method,
};

/// Statuses a response may be stored with (heuristically cacheable, RFC 9110 15.1).
const STORABLE_STATUSES: &[u16] = &[200, 203, 204, 300, 301, 308, 404, 405, 410, 414, 501];
/// Upper bound of a freshness lifetime or `Age`, seconds (2^31, RFC 9111 1.2.2).
const MAX_DELTA_SECONDS: u64 = 2_147_483_648;
/// The longest heuristic freshness lifetime, seconds (one day).
const MAX_HEURISTIC_SECONDS: i64 = 86_400;
/// Per-entry bookkeeping added to its size, bytes.
const ENTRY_OVERHEAD: usize = 128;
/// How often a request that waits for another one looks whether it was cancelled.
const JOIN_POLL: Duration = Duration::from_millis(50);
/// Headers never kept in an entry nor copied from a 304.
const NOT_STORED: &[&str] = &[
    "set-cookie",
    "set-cookie2",
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];
/// Headers a 304 never updates in the stored response (RFC 9111 3.2).
const NOT_UPDATED_BY_304: &[&str] = &["content-length", "content-encoding", "content-range"];

/// Size limits of an [`HttpCache`]; the defaults are the constants in [`crate::limits`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheLimits {
    /// Largest body stored (default 8 MiB); bigger responses pass through unstored.
    pub max_entry_bytes: usize,
    /// All entries together (default 64 MiB).
    pub max_total_bytes: usize,
    /// Entry count (default 4096).
    pub max_entries: usize,
}

impl Default for CacheLimits {
    fn default() -> Self {
        CacheLimits {
            max_entry_bytes: CACHE_MAX_ENTRY_BYTES,
            max_total_bytes: CACHE_MAX_TOTAL_BYTES,
            max_entries: CACHE_MAX_ENTRIES,
        }
    }
}

/// Counters for tests and debugging; see [`HttpCache::stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CacheStats {
    /// Responses served from a fresh entry without any request.
    pub hits: u64,
    /// Lookups that found no usable entry (a request went to the transport).
    pub misses: u64,
    /// Conditional requests sent for a stale entry.
    pub revalidations: u64,
    /// Of those, answered `304` (the stored body was served).
    pub revalidated: u64,
    /// Requests that skipped the cache (reload, request `no-store`, `Range`, conditional).
    pub bypasses: u64,
    /// Requests that waited for another one of the same resource.
    pub joins: u64,
    /// Responses stored.
    pub stores: u64,
    /// Entries removed by an unsafe method's response.
    pub invalidations: u64,
    /// Entries removed to stay within the limits.
    pub evictions: u64,
}

/// One stored response.
#[derive(Clone, Debug)]
struct Entry {
    status: u16,
    headers: Vec<(String, String)>,
    body: Arc<Vec<u8>>,
    /// `Vary` header names (lower case) and the request value each had.
    vary: Vec<(String, Option<String>)>,
    /// When the response was received, Unix seconds.
    response_time: i64,
    /// Corrected initial age at `response_time` (RFC 9111 4.2.3).
    initial_age: u64,
    lifetime: u64,
    no_cache: bool,
    etag: Option<String>,
    last_modified: Option<String>,
    last_used: u64,
    size: usize,
}

#[derive(Default, Debug)]
struct State {
    map: HashMap<String, Vec<Entry>>,
    total: usize,
    count: usize,
    tick: u64,
    stats: CacheStats,
}

/// The shared store of a [`CachingFetcher`]. Thread-safe; share it with an `Arc`.
pub struct HttpCache {
    limits: CacheLimits,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
    state: Mutex<State>,
    /// The requests that are being fetched to be stored.
    flights: Mutex<Vec<Arc<Flight>>>,
}

/// A request on its way, which others for the same wait for.
struct Flight {
    key: String,
    headers: Vec<(String, String)>,
    landed: Mutex<bool>,
    changed: Condvar,
}

/// Ends its flight when it is dropped, whatever became of the request.
struct Landing<'a> {
    cache: &'a HttpCache,
    flight: Arc<Flight>,
}

impl Drop for Landing<'_> {
    fn drop(&mut self) {
        self.cache
            .flights()
            .retain(|f| !Arc::ptr_eq(f, &self.flight));
        *self.flight.landed.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.flight.changed.notify_all();
    }
}

impl std::fmt::Debug for HttpCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpCache")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Default for HttpCache {
    fn default() -> Self {
        HttpCache::new()
    }
}

fn system_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl HttpCache {
    pub fn new() -> HttpCache {
        HttpCache::with_limits_and_clock(CacheLimits::default(), system_now)
    }

    /// A cache with other limits (a zero limit stores nothing).
    pub fn with_limits(limits: CacheLimits) -> HttpCache {
        HttpCache::with_limits_and_clock(limits, system_now)
    }

    /// A cache whose notion of "now" (Unix seconds) comes from `clock`; for tests.
    pub fn with_limits_and_clock(
        limits: CacheLimits,
        clock: impl Fn() -> i64 + Send + Sync + 'static,
    ) -> HttpCache {
        HttpCache {
            limits,
            clock: Box::new(clock),
            state: Mutex::new(State::default()),
            flights: Mutex::default(),
        }
    }

    fn flights(&self) -> MutexGuard<'_, Vec<Arc<Flight>>> {
        self.flights.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Announces the request `req`, or when the same one is on its way, waits until that has its
    /// answer and returns `None`.
    fn depart(
        &self,
        key: &str,
        req: &FetchRequest,
        cancel: &CancelToken,
    ) -> Result<Option<Landing<'_>>, FetchError> {
        let ahead = {
            let mut flights = self.flights();
            let same = flights
                .iter()
                .find(|f| f.key == key && f.headers == req.headers);
            match same {
                Some(ahead) => Arc::clone(ahead),
                None => {
                    let flight = Arc::new(Flight {
                        key: key.to_owned(),
                        headers: req.headers.clone(),
                        landed: Mutex::new(false),
                        changed: Condvar::new(),
                    });
                    flights.push(Arc::clone(&flight));
                    return Ok(Some(Landing {
                        cache: self,
                        flight,
                    }));
                }
            }
        };
        self.count(|s| s.joins += 1);
        let start = Instant::now();
        let mut landed = ahead.landed.lock().unwrap_or_else(|e| e.into_inner());
        while !*landed && start.elapsed() < CACHE_JOIN_TIMEOUT {
            if cancel.is_cancelled() {
                return Err(FetchError::Cancelled);
            }
            // A cancelled token wakes nobody.
            landed = ahead
                .changed
                .wait_timeout(landed, JOIN_POLL)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        Ok(None)
    }

    /// The counters so far.
    pub fn stats(&self) -> CacheStats {
        self.lock().stats
    }

    /// Entries stored (a URL with two `Vary` variants counts twice).
    pub fn len(&self) -> usize {
        self.lock().count
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bytes accounted to the stored entries.
    pub fn total_bytes(&self) -> usize {
        self.lock().total
    }

    /// Removes every entry (the counters stay).
    pub fn clear(&self) {
        let mut s = self.lock();
        s.map.clear();
        s.total = 0;
        s.count = 0;
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // The state is plain data; a panic elsewhere cannot leave it half-updated in a way that
        // matters more than losing cache hits.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn count(&self, f: impl FnOnce(&mut CacheStats)) {
        f(&mut self.lock().stats);
    }

    /// The entry for `key` whose `Vary` snapshot matches `req`; marks it recently used.
    fn lookup(&self, key: &str, req: &FetchRequest) -> Option<Entry> {
        let mut s = self.lock();
        s.tick += 1;
        let tick = s.tick;
        let e = s
            .map
            .get_mut(key)?
            .iter_mut()
            .find(|e| vary_matches(&e.vary, req))?;
        e.last_used = tick;
        Some(e.clone())
    }

    /// Stores `entry` (replacing the variant with the same `Vary` snapshot), then evicts.
    /// `refresh` marks an update of an existing entry, which is not counted as a new store.
    fn insert(&self, key: &str, mut entry: Entry, refresh: bool) {
        entry.size = entry_size(key, &entry);
        if entry.size > self.limits.max_total_bytes || self.limits.max_entries == 0 {
            return;
        }
        let mut s = self.lock();
        s.tick += 1;
        entry.last_used = s.tick;
        remove_where(&mut s, key, |e| e.vary == entry.vary);
        let variants = s.map.get(key).map_or(0, Vec::len);
        if variants >= CACHE_MAX_VARIANTS
            && let Some(oldest) = s
                .map
                .get(key)
                .and_then(|v| v.iter().map(|e| e.last_used).min())
        {
            remove_where(&mut s, key, |e| e.last_used == oldest);
            s.stats.evictions += 1;
        }
        s.total += entry.size;
        s.count += 1;
        if !refresh {
            s.stats.stores += 1;
        }
        s.map.entry(key.to_owned()).or_default().push(entry);
        while s.total > self.limits.max_total_bytes || s.count > self.limits.max_entries {
            let victim = s
                .map
                .iter()
                .flat_map(|(k, v)| v.iter().map(move |e| (e.last_used, k.clone())))
                .min();
            let Some((used, k)) = victim else { break };
            remove_where(&mut s, &k, |e| e.last_used == used);
            s.stats.evictions += 1;
        }
    }

    /// Removes the variants of `key` that `req` would have matched.
    fn remove_matching(&self, key: &str, req: &FetchRequest) {
        let mut s = self.lock();
        remove_where(&mut s, key, |e| vary_matches(&e.vary, req));
    }

    /// Removes every variant of `key` (RFC 9111 4.4).
    fn invalidate(&self, key: &str) {
        // What is on its way was asked for before the change: nothing joins it from here on.
        self.flights().retain(|f| f.key != key);
        let mut s = self.lock();
        let before = s.count;
        remove_where(&mut s, key, |_| true);
        let removed = before - s.count;
        s.stats.invalidations += removed as u64;
    }
}

fn remove_where(s: &mut State, key: &str, pred: impl Fn(&Entry) -> bool) {
    let Some(list) = s.map.get_mut(key) else {
        return;
    };
    let mut freed = 0;
    let mut removed = 0;
    list.retain(|e| {
        if pred(e) {
            freed += e.size;
            removed += 1;
            false
        } else {
            true
        }
    });
    if list.is_empty() {
        s.map.remove(key);
    }
    s.total -= freed;
    s.count -= removed;
}

fn entry_size(key: &str, e: &Entry) -> usize {
    let headers: usize = e.headers.iter().map(|(n, v)| n.len() + v.len()).sum();
    e.body.len() + headers + key.len() + ENTRY_OVERHEAD
}

/// The cache key: the request's top-level site, then the URL without its fragment.
fn cache_key(req: &FetchRequest, url: &Url) -> String {
    let partition = match req.top_level_url.as_ref().map(crate::origin::Site::of) {
        Some(crate::origin::Site::Tuple { scheme, host }) => format!("{scheme}://{host}"),
        Some(crate::origin::Site::Opaque(_)) => "null".to_owned(),
        None => "-".to_owned(),
    };
    let mut u = url.clone();
    u.set_fragment(None);
    format!("{partition} {u}")
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    header(headers, name).is_some()
}

/// All values of `name`, comma joined (how repeated list headers combine).
fn joined(headers: &[(String, String)], name: &str) -> Option<String> {
    let vals: Vec<&str> = headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
        .collect();
    (!vals.is_empty()).then(|| vals.join(", "))
}

/// The `Cache-Control` directives this cache acts on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CacheControl {
    no_store: bool,
    no_cache: bool,
    max_age: Option<u64>,
    min_fresh: u64,
    only_if_cached: bool,
}

/// Parses the `Cache-Control` header(s) of `headers`. Unknown directives are ignored; an
/// invalid `max-age` counts as 0 (stale), the safe reading of RFC 9111 4.2.1; of repeated
/// `max-age` the smallest wins. Quoted strings may hold commas.
fn parse_cache_control(headers: &[(String, String)]) -> CacheControl {
    let mut cc = CacheControl::default();
    let Some(value) = joined(headers, "cache-control") else {
        return cc;
    };
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in value.chars() {
        if quoted {
            cur.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
        } else if c == ',' {
            parts.push(std::mem::take(&mut cur));
        } else {
            if c == '"' {
                quoted = true;
            }
            cur.push(c);
        }
    }
    parts.push(cur);
    for part in parts {
        let part = part.trim();
        let (name, val) = match part.split_once('=') {
            Some((n, v)) => (n.trim(), Some(v.trim().trim_matches('"'))),
            None => (part, None),
        };
        match name.to_ascii_lowercase().as_str() {
            "no-store" => cc.no_store = true,
            "no-cache" => cc.no_cache = true,
            "only-if-cached" => cc.only_if_cached = true,
            "min-fresh" => {
                // Use the strictest repeated requirement. Malformed seconds
                // request validation rather than extending freshness.
                cc.min_fresh = cc
                    .min_fresh
                    .max(val.and_then(parse_seconds).unwrap_or(u64::MAX));
            }
            "max-age" => {
                let secs = val.and_then(parse_seconds).unwrap_or(0);
                cc.max_age = Some(cc.max_age.map_or(secs, |m| m.min(secs)));
            }
            _ => {}
        }
    }
    cc
}

/// The value of request header `name` as `Vary` compares it: `Referer` is the request's
/// referrer; `None` if the request has no such header.
fn request_value(req: &FetchRequest, name: &str) -> Option<String> {
    if name == "referer" {
        return req.referrer.as_ref().map(|u| u.as_str().to_owned());
    }
    if name == "origin" {
        return req.origin_header();
    }
    if name == "sec-fetch-dest" {
        return crate::request::fetch_dest(req).map(str::to_owned);
    }
    joined(&req.headers, name)
}

/// Whether an answer stored with `vary` is for `req`. One to a request with `Authorization` is only
/// for requests with the same, whether or not the server says so.
fn vary_matches(vary: &[(String, Option<String>)], req: &FetchRequest) -> bool {
    (vary.iter().any(|(n, _)| n == "authorization")
        || request_value(req, "authorization").is_none())
        && vary.iter().all(|(n, v)| request_value(req, n) == *v)
}

/// The `Vary` snapshot of a response to `req`; `None` if it must not be stored (`Vary: *`, or
/// `Vary: Cookie`, which this cache cannot observe).
fn vary_snapshot(
    req: &FetchRequest,
    headers: &[(String, String)],
) -> Option<Vec<(String, Option<String>)>> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    if let Some(value) = request_value(req, "authorization") {
        out.push(("authorization".into(), Some(value)));
    }
    for (n, v) in headers {
        if !n.eq_ignore_ascii_case("vary") {
            continue;
        }
        for token in v.split(',').map(|t| t.trim().to_ascii_lowercase()) {
            if token.is_empty() {
                continue;
            }
            if token == "*" || token == "cookie" {
                return None;
            }
            if !out.iter().any(|(n, _)| *n == token) {
                let value = request_value(req, &token);
                out.push((token, value));
            }
        }
    }
    out.sort();
    Some(out)
}

fn parse_date(headers: &[(String, String)], name: &str) -> Option<i64> {
    header(headers, name).and_then(parse_cookie_date)
}

/// A delta-seconds value: digits only, saturating at 2^31.
fn parse_seconds(v: &str) -> Option<u64> {
    let v = v.trim();
    (!v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .then(|| v.parse::<u64>().unwrap_or(u64::MAX).min(MAX_DELTA_SECONDS))
}

/// Freshness lifetime in seconds (RFC 9111 4.2.1), `date` being the response's `Date`.
fn freshness_lifetime(headers: &[(String, String)], cc: &CacheControl, date: i64) -> u64 {
    if let Some(m) = cc.max_age {
        return m;
    }
    if let Some(expires) = header(headers, "expires") {
        // An invalid `Expires` (such as `0`) means already expired.
        return parse_cookie_date(expires)
            .map_or(0, |e| (e - date).clamp(0, MAX_DELTA_SECONDS as i64) as u64);
    }
    // Heuristic: the status is one of `STORABLE_STATUSES` by the time this is called.
    match parse_date(headers, "last-modified") {
        Some(lm) if date > lm => ((date - lm) / 10).min(MAX_HEURISTIC_SECONDS) as u64,
        _ => 0,
    }
}

impl Entry {
    /// An entry for a response received at `response_time` for a request sent at
    /// `request_time`; `None` if it is not storable: status, `no-store`, header size, or neither
    /// fresh nor validatable.
    fn build(
        status: u16,
        headers: &[(String, String)],
        body: Arc<Vec<u8>>,
        vary: Vec<(String, Option<String>)>,
        request_time: i64,
        response_time: i64,
    ) -> Option<Entry> {
        if !STORABLE_STATUSES.contains(&status) {
            return None;
        }
        let cc = parse_cache_control(headers);
        if cc.no_store {
            return None;
        }
        let stored: Vec<(String, String)> = headers
            .iter()
            .filter(|(n, _)| !NOT_STORED.iter().any(|h| n.eq_ignore_ascii_case(h)))
            .cloned()
            .collect();
        let header_bytes: usize = stored.iter().map(|(n, v)| n.len() + v.len()).sum();
        if header_bytes > CACHE_MAX_HEADER_BYTES {
            return None;
        }
        let date = parse_date(&stored, "date").unwrap_or(response_time);
        let apparent_age = (response_time - date).max(0) as u64;
        let age_value = header(&stored, "age").and_then(parse_seconds).unwrap_or(0);
        let delay = (response_time - request_time).max(0) as u64;
        let initial_age = apparent_age.max(age_value.saturating_add(delay));
        let lifetime = freshness_lifetime(&stored, &cc, date);
        let etag = header(&stored, "etag").map(str::to_owned);
        let last_modified = header(&stored, "last-modified").map(str::to_owned);
        let validatable = etag.is_some() || last_modified.is_some();
        // Neither fresh for a moment nor validatable, or always validating without a
        // validator: no use in keeping it.
        if (lifetime == 0 || cc.no_cache) && !validatable {
            return None;
        }
        Some(Entry {
            status,
            headers: stored,
            body,
            vary,
            response_time,
            initial_age,
            lifetime,
            no_cache: cc.no_cache,
            etag,
            last_modified,
            last_used: 0,
            size: 0,
        })
    }

    fn current_age(&self, now: i64) -> u64 {
        self.initial_age
            .saturating_add((now - self.response_time).max(0) as u64)
    }

    /// RFC 9111 §5.2.1.3. Apply the remaining lifetime requirement independently
    /// of max-age and never let it turn a stale entry into a fresh one.
    fn is_fresh(&self, now: i64, req_max_age: Option<u64>, min_fresh: u64) -> bool {
        let age = self.current_age(now);
        !self.no_cache
            && self.lifetime > age
            && self.lifetime - age >= min_fresh
            && req_max_age.is_none_or(|m| age <= m)
    }

    fn validatable(&self) -> bool {
        self.etag.is_some() || self.last_modified.is_some()
    }

    /// The response a hit hands out: the stored head with a current `Age`, a shared body.
    fn to_response(&self, now: i64) -> FetchResponse {
        let mut headers: Vec<(String, String)> = self
            .headers
            .iter()
            .filter(|(n, _)| !n.eq_ignore_ascii_case("age"))
            .cloned()
            .collect();
        headers.push(("Age".to_owned(), self.current_age(now).to_string()));
        shared_response(self.status, headers, Arc::clone(&self.body))
    }
}

fn shared_response(
    status: u16,
    headers: Vec<(String, String)>,
    data: Arc<Vec<u8>>,
) -> FetchResponse {
    FetchResponse::new(status, headers, Box::new(SharedBody { data, pos: 0 }))
}

/// A stored response the server confirmed with a `304` (Resource Timing cache mode).
fn validated(resp: FetchResponse) -> FetchResponse {
    resp.with_transfer(crate::Transfer {
        cache: crate::CacheState::Validated,
        ..Default::default()
    })
}

/// A cached body read without copying it.
struct SharedBody {
    data: Arc<Vec<u8>>,
    pos: usize,
}

impl Read for SharedBody {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let rest = &self.data[self.pos.min(self.data.len())..];
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        self.pos += n;
        Ok(n)
    }
}

/// What follows the replayed prefix of an unstored body.
enum Tail {
    Rest(Box<dyn Read + Send>),
    Failed(ErrorKind, String),
}

/// The bytes already read, then the rest of the transport's body (or its read error).
struct Replay {
    prefix: Cursor<Vec<u8>>,
    tail: Tail,
}

impl Read for Replay {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.prefix.read(buf)?;
        if n > 0 || buf.is_empty() {
            return Ok(n);
        }
        match &mut self.tail {
            Tail::Rest(r) => r.read(buf),
            Tail::Failed(kind, msg) => Err(io::Error::new(*kind, msg.clone())),
        }
    }
}

/// A body that is stored once it has been read to its end.
struct Storing {
    body: Box<dyn Read + Send>,
    read: Vec<u8>,
    /// `None` once it is stored, or cannot be.
    to: Option<Box<Store>>,
}

struct Store {
    cache: Arc<HttpCache>,
    key: String,
    req: FetchRequest,
    entry: Entry,
    declared: Option<usize>,
}

impl Read for Storing {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let result = self.body.read(buf);
        let Some(to) = &self.to else {
            return result;
        };
        match &result {
            Ok(0) if !buf.is_empty() => {
                if let Some(mut to) = self.to.take() {
                    to.entry.body = Arc::new(std::mem::take(&mut self.read));
                    // Shorter than its `Content-Length`: a truncated transfer.
                    if to.declared.is_none_or(|n| n == to.entry.body.len()) {
                        to.cache.insert(&to.key, to.entry, false);
                    }
                }
            }
            Ok(n) if self.read.len() + n <= to.cache.limits.max_entry_bytes => {
                // A reader that claims more than the buffer holds is its caller's to refuse.
                self.read.extend_from_slice(buf.get(..*n).unwrap_or(&[]));
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            _ => {
                to.cache.remove_matching(&to.key, &to.req);
                self.to = None;
                self.read = Vec::new();
            }
        }
        result
    }
}

enum Buffered {
    Complete(Vec<u8>),
    Unstored(Replay),
}

/// Reads `body` into memory up to `cap` bytes. Past the cap (or on a read error) what was read
/// is kept as a replay prefix and the rest is left unread.
fn buffer_body(
    mut body: Box<dyn Read + Send>,
    cap: usize,
    cancel: &CancelToken,
) -> Result<Buffered, FetchError> {
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    let mut out: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; BODY_CHUNK_BYTES];
    loop {
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(FetchError::TimedOut);
        }
        match body.read(&mut chunk) {
            Ok(0) => return Ok(Buffered::Complete(out)),
            Ok(n) => {
                out.extend_from_slice(&chunk[..n]);
                if out.len() > cap {
                    return Ok(Buffered::Unstored(Replay {
                        prefix: Cursor::new(out),
                        tail: Tail::Rest(body),
                    }));
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => {
                return Ok(Buffered::Unstored(Replay {
                    prefix: Cursor::new(out),
                    tail: Tail::Failed(e.kind(), e.to_string()),
                }));
            }
        }
    }
}

/// `scheme://host:port` equality, for the same-origin test of invalidation.
fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// Request headers that make a request something this cache does not answer or store.
const BYPASS_HEADERS: &[&str] = &[
    "range",
    "if-match",
    "if-none-match",
    "if-modified-since",
    "if-unmodified-since",
    "if-range",
];

/// Wraps a [`Fetcher`] with an [`HttpCache`]; see the module docs. It is a [`Fetcher`] itself.
pub struct CachingFetcher<F: Fetcher> {
    inner: F,
    cache: Arc<HttpCache>,
}

impl<F: Fetcher> std::fmt::Debug for CachingFetcher<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachingFetcher")
            .field("cache", &self.cache)
            .finish_non_exhaustive()
    }
}

impl<F: Fetcher> CachingFetcher<F> {
    /// Wraps `inner` with a new cache of default limits.
    pub fn new(inner: F) -> CachingFetcher<F> {
        CachingFetcher::with_cache(inner, Arc::new(HttpCache::new()))
    }

    /// Wraps `inner` with `cache`, which may be shared with other wrappers.
    pub fn with_cache(inner: F, cache: Arc<HttpCache>) -> CachingFetcher<F> {
        CachingFetcher { inner, cache }
    }

    /// The cache (for counters and sharing).
    pub fn cache(&self) -> &Arc<HttpCache> {
        &self.cache
    }

    /// The wrapped fetcher.
    pub fn inner(&self) -> &F {
        &self.inner
    }

    /// An unsafe method: pass through, then invalidate on a non-error status (RFC 9111 4.4).
    fn fetch_unsafe(
        &self,
        req: &FetchRequest,
        cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let resp = self.inner.fetch(req, cancel)?;
        if resp.status < 400 {
            self.cache.invalidate(&cache_key(req, &req.url));
            for name in ["location", "content-location"] {
                if let Some(target) = resp
                    .header(name)
                    .and_then(|v| crate::join_url(&req.url, v.trim()))
                    .filter(|t| same_origin(t, &req.url))
                {
                    self.cache.invalidate(&cache_key(req, &target));
                }
            }
        }
        Ok(resp)
    }

    /// Stores `resp` if storable (buffering its body under the entry cap, or as it is read for a
    /// [progressive](FetchRequest::progressive) request) and returns the response to hand out. A response that replaces a stored one but is not storable removes
    /// the old entry.
    fn store(
        &self,
        key: &str,
        req: &FetchRequest,
        request_time: i64,
        resp: FetchResponse,
        cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let max = self.cache.limits.max_entry_bytes;
        let declared = resp
            .header("content-length")
            .and_then(|v| v.trim().parse::<usize>().ok());
        let entry = vary_snapshot(req, &resp.headers)
            .and_then(|vary| {
                Entry::build(
                    resp.status,
                    &resp.headers,
                    Arc::default(),
                    vary,
                    request_time,
                    self.cache.now(),
                )
            })
            .filter(|_| declared.is_none_or(|n| n <= max));
        let Some(mut entry) = entry else {
            if resp.status < 500 {
                self.cache.remove_matching(key, req);
            }
            return Ok(resp);
        };
        let FetchResponse {
            status,
            headers,
            body,
            transfer,
            ..
        } = resp;
        if req.progressive {
            let body = Storing {
                body,
                read: Vec::new(),
                to: Some(Box::new(Store {
                    cache: Arc::clone(&self.cache),
                    key: key.to_owned(),
                    req: req.clone(),
                    entry,
                    declared,
                })),
            };
            return Ok(FetchResponse::new(status, headers, Box::new(body)).with_transfer(transfer));
        }
        match buffer_body(body, max, cancel)? {
            Buffered::Complete(bytes) => {
                let body = Arc::new(bytes);
                // A body shorter than its `Content-Length` is a truncated transfer: not stored.
                if declared.is_none_or(|n| n == body.len()) {
                    entry.body = Arc::clone(&body);
                    self.cache.insert(key, entry, false);
                }
                Ok(shared_response(status, headers, body).with_transfer(transfer))
            }
            Buffered::Unstored(replay) => {
                self.cache.remove_matching(key, req);
                Ok(FetchResponse::new(status, headers, Box::new(replay)).with_transfer(transfer))
            }
        }
    }

    /// Sends a conditional request for stale `entry` and applies the answer.
    fn revalidate(
        &self,
        key: &str,
        req: &FetchRequest,
        entry: Entry,
        cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let mut creq = req.clone();
        creq.headers.retain(|(n, _)| {
            !n.eq_ignore_ascii_case("if-none-match") && !n.eq_ignore_ascii_case("if-modified-since")
        });
        if let Some(etag) = &entry.etag {
            creq.headers.push(("If-None-Match".into(), etag.clone()));
        }
        if let Some(lm) = &entry.last_modified {
            creq.headers.push(("If-Modified-Since".into(), lm.clone()));
        }
        self.cache.count(|s| s.revalidations += 1);
        let request_time = self.cache.now();
        let resp = self.inner.fetch(&creq, cancel)?;
        if resp.status != 304 {
            return self.store(key, req, request_time, resp, cancel);
        }
        // A 304 that names another representation than the one stored is not an answer for it.
        if let (Some(a), Some(b)) = (&entry.etag, resp.header("etag"))
            && a != b
        {
            drop(resp);
            self.cache.remove_matching(key, req);
            let resp = self.inner.fetch(req, cancel)?;
            return self.store(key, req, request_time, resp, cancel);
        }
        // RFC 9111 3.2: the 304's headers replace the stored ones (not the body framing ones).
        // The stored `Date` and `Age` describe the old response, so they never survive.
        let fresh: Vec<&(String, String)> = resp
            .headers
            .iter()
            .filter(|(n, _)| {
                !NOT_STORED.iter().any(|h| n.eq_ignore_ascii_case(h))
                    && !NOT_UPDATED_BY_304.iter().any(|h| n.eq_ignore_ascii_case(h))
            })
            .collect();
        let mut merged: Vec<(String, String)> = entry
            .headers
            .iter()
            .filter(|(n, _)| {
                !n.eq_ignore_ascii_case("date")
                    && !n.eq_ignore_ascii_case("age")
                    && !fresh.iter().any(|(f, _)| f.eq_ignore_ascii_case(n))
            })
            .cloned()
            .collect();
        merged.extend(fresh.into_iter().cloned());
        self.cache.count(|s| s.revalidated += 1);
        let now = self.cache.now();
        match Entry::build(
            entry.status,
            &merged,
            Arc::clone(&entry.body),
            entry.vary.clone(),
            request_time,
            now,
        ) {
            Some(updated) => {
                let out = updated.to_response(now);
                self.cache.insert(key, updated, true);
                Ok(validated(out))
            }
            None => {
                // The refreshed headers made it unstorable (`no-store`): serve it once.
                self.cache.remove_matching(key, req);
                Ok(validated(shared_response(entry.status, merged, entry.body)))
            }
        }
    }
}

impl<F: Fetcher> Fetcher for CachingFetcher<F> {
    fn cookie_jar(&self) -> Option<&crate::CookieJar> {
        self.inner.cookie_jar()
    }

    fn document_cookies(&self) -> Option<std::sync::Arc<dyn crate::cookies::DocumentCookies>> {
        self.inner.document_cookies()
    }

    fn asks_first(&self) -> bool {
        self.inner.asks_first()
    }

    fn keeps_responses(&self) -> bool {
        true
    }

    fn open_socket(
        &self,
        req: &FetchRequest,
        protocols: &[String],
        sink: crate::websocket::SocketSink,
    ) -> Option<Box<dyn crate::websocket::Socket>> {
        self.inner.open_socket(req, protocols, sink)
    }

    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        let req_cc = parse_cache_control(&req.headers);
        let unavailable = || Ok(FetchResponse::new(504, vec![], Box::new(std::io::empty())));
        if req_cc.only_if_cached && req.method != Method::Get {
            return unavailable();
        }
        // Safe methods without a cached representation must not invalidate a GET.
        if matches!(req.method, Method::Options | Method::Head) {
            return self.inner.fetch(req, cancel);
        }
        if req.method != Method::Get {
            return self.fetch_unsafe(req, cancel);
        }
        let pragma_no_cache = !has_header(&req.headers, "cache-control")
            && header(&req.headers, "pragma")
                .is_some_and(|v| v.to_ascii_lowercase().contains("no-cache"));
        if !matches!(req.url.scheme(), "http" | "https")
            || req.cache_mode == CacheMode::NoStore
            || req_cc.no_store
            || BYPASS_HEADERS.iter().any(|h| has_header(&req.headers, h))
        {
            self.cache.count(|s| s.bypasses += 1);
            if req_cc.only_if_cached {
                return unavailable();
            }
            return self.inner.fetch(req, cancel);
        }
        let key = cache_key(req, &req.url);
        if req.cache_mode == CacheMode::Reload {
            if req_cc.only_if_cached {
                return unavailable();
            }
            // No lookup and no validators, but the new response replaces the stored one.
            self.cache.count(|s| s.bypasses += 1);
            let t = self.cache.now();
            let resp = self.inner.fetch(req, cancel)?;
            return self.store(&key, req, t, resp, cancel);
        }
        let validate_always =
            req.cache_mode == CacheMode::NoCache || req_cc.no_cache || pragma_no_cache;
        let mut entry = self.cache.lookup(&key, req);
        let served = |entry: &Entry| {
            let now = self.cache.now();
            if validate_always || !entry.is_fresh(now, req_cc.max_age, req_cc.min_fresh) {
                return None;
            }
            self.cache.count(|s| s.hits += 1);
            Some(entry.to_response(now).with_transfer(crate::Transfer {
                cache: crate::CacheState::Local,
                ..Default::default()
            }))
        };
        if let Some(response) = entry.as_ref().and_then(served) {
            return Ok(response);
        }
        let mut _landing = None;
        if !validate_always && !req_cc.only_if_cached {
            _landing = self.cache.depart(&key, req, cancel)?;
            // Another request may have stored it since.
            entry = self.cache.lookup(&key, req);
            if let Some(response) = entry.as_ref().and_then(served) {
                return Ok(response);
            }
        }
        if !req_cc.only_if_cached
            && let Some(entry) = entry.filter(Entry::validatable)
        {
            return self.revalidate(&key, req, entry, cancel);
        }
        self.cache.count(|s| s.misses += 1);
        if req_cc.only_if_cached {
            return unavailable();
        }
        let t = self.cache.now();
        let resp = self.inner.fetch(req, cancel)?;
        self.store(&key, req, t, resp, cancel)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;
    use crate::request::Destination;

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn get(s: &str) -> FetchRequest {
        FetchRequest::new(url(s), Destination::Document)
    }

    // 2015-10-21 07:28:00 UTC.
    const T0: i64 = 1_445_412_480;
    const DATE0: &str = "Wed, 21 Oct 2015 07:28:00 GMT";

    type Reply = (u16, Vec<(String, String)>, Vec<u8>);

    /// Answers from a queue and records every request.
    #[derive(Default)]
    struct Script {
        replies: Mutex<VecDeque<Reply>>,
        calls: Mutex<Vec<FetchRequest>>,
    }

    impl Script {
        fn push(&self, status: u16, headers: &[(&str, &str)], body: &[u8]) {
            self.replies
                .lock()
                .unwrap()
                .push_back((status, h(headers), body.to_vec()));
        }
        fn calls(&self) -> Vec<FetchRequest> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Fetcher for Arc<Script> {
        fn fetch(&self, req: &FetchRequest, _: &CancelToken) -> Result<FetchResponse, FetchError> {
            self.calls.lock().unwrap().push(req.clone());
            let (status, headers, body) = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| FetchError::Network("script empty".into()))?;
            Ok(FetchResponse::new(
                status,
                headers,
                Box::new(Cursor::new(body)),
            ))
        }
    }

    struct Rig {
        script: Arc<Script>,
        clock: Arc<AtomicI64>,
        fetcher: CachingFetcher<Arc<Script>>,
    }

    fn rig_with(limits: CacheLimits) -> Rig {
        let script = Arc::new(Script::default());
        let clock = Arc::new(AtomicI64::new(T0));
        let c = Arc::clone(&clock);
        let cache = HttpCache::with_limits_and_clock(limits, move || c.load(Ordering::SeqCst));
        Rig {
            fetcher: CachingFetcher::with_cache(Arc::clone(&script), Arc::new(cache)),
            script,
            clock,
        }
    }

    fn rig() -> Rig {
        rig_with(CacheLimits::default())
    }

    impl Rig {
        fn advance(&self, secs: i64) {
            self.clock.fetch_add(secs, Ordering::SeqCst);
        }
        fn fetch(&self, req: &FetchRequest) -> FetchResponse {
            self.fetcher.fetch(req, &CancelToken::new()).unwrap()
        }
        fn body(&self, req: &FetchRequest) -> (u16, String) {
            let mut r = self.fetch(req);
            let mut s = String::new();
            r.body.read_to_string(&mut s).unwrap();
            (r.status, s)
        }
    }

    #[test]
    fn parses_cache_control() {
        let cc = parse_cache_control(&h(&[("Cache-Control", "No-Cache, max-age=60, private")]));
        assert!(cc.no_cache && !cc.no_store);
        assert_eq!(cc.max_age, Some(60));
        let cc = parse_cache_control(&h(&[
            ("cache-control", "no-store"),
            ("Cache-Control", "max-age=\"30\""),
        ]));
        assert!(cc.no_store);
        assert_eq!(cc.max_age, Some(30));
        // Invalid, empty and negative max-age are stale; the smallest repeated one wins.
        for bad in ["max-age=abc", "max-age=", "max-age=-5", "max-age"] {
            assert_eq!(
                parse_cache_control(&h(&[("Cache-Control", bad)])).max_age,
                Some(0),
                "{bad}"
            );
        }
        let cc = parse_cache_control(&h(&[("Cache-Control", "max-age=10, max-age=5")]));
        assert_eq!(cc.max_age, Some(5));
        // Commas inside quotes do not split; unknown directives are ignored.
        let cc = parse_cache_control(&h(&[(
            "Cache-Control",
            "foo=\"a, no-store\", community=x, max-age=7",
        )]));
        assert!(!cc.no_store);
        assert_eq!(cc.max_age, Some(7));
        // Huge values saturate at 2^31.
        let cc = parse_cache_control(&h(&[("Cache-Control", "max-age=99999999999999999999999")]));
        assert_eq!(cc.max_age, Some(MAX_DELTA_SECONDS));
        assert_eq!(parse_cache_control(&[]), CacheControl::default());
    }

    #[test]
    fn freshness_sources_and_precedence() {
        let date = T0;
        let cc = |v: &str| parse_cache_control(&h(&[("Cache-Control", v)]));
        // max-age beats Expires.
        let hd = h(&[("Expires", "Wed, 21 Oct 2015 08:28:00 GMT")]);
        assert_eq!(freshness_lifetime(&hd, &cc("max-age=5"), date), 5);
        // Expires relative to Date; past or invalid means 0.
        assert_eq!(freshness_lifetime(&hd, &cc(""), date), 3600);
        let past = h(&[("Expires", "Wed, 21 Oct 2015 06:28:00 GMT")]);
        assert_eq!(freshness_lifetime(&past, &cc(""), date), 0);
        assert_eq!(
            freshness_lifetime(&h(&[("Expires", "0")]), &cc(""), date),
            0
        );
        // s-maxage is ignored in a private cache.
        assert_eq!(freshness_lifetime(&[], &cc("s-maxage=100"), date), 0);
        // Heuristic: 10 percent of Date - Last-Modified (1000 s -> 100 s), capped at a day.
        let lm = h(&[("Last-Modified", "Wed, 21 Oct 2015 07:11:20 GMT")]);
        assert_eq!(freshness_lifetime(&lm, &cc(""), date), 100);
        let old = h(&[("Last-Modified", "Mon, 01 Jan 2001 00:00:00 GMT")]);
        assert_eq!(freshness_lifetime(&old, &cc(""), date), 86_400);
        // Last-Modified after Date: no heuristic.
        let future = h(&[("Last-Modified", "Thu, 22 Oct 2015 07:28:00 GMT")]);
        assert_eq!(freshness_lifetime(&future, &cc(""), date), 0);
        // An explicit Expires disables the heuristic.
        let both = h(&[
            ("Expires", "garbage"),
            ("Last-Modified", "Mon, 01 Jan 2001 00:00:00 GMT"),
        ]);
        assert_eq!(freshness_lifetime(&both, &cc(""), date), 0);
    }

    #[test]
    fn age_is_accounted() {
        let hd = h(&[
            ("Cache-Control", "max-age=100"),
            ("Age", "30"),
            ("Date", DATE0),
        ]);
        // Request sent 2 s before the response arrived: initial age 32.
        let e = Entry::build(200, &hd, Arc::default(), vec![], T0 - 2, T0).unwrap();
        assert_eq!(e.initial_age, 32);
        assert_eq!(e.current_age(T0 + 10), 42);
        assert!(e.is_fresh(T0 + 67, None, 0));
        assert!(!e.is_fresh(T0 + 68, None, 0));
        // A Date in the past (clock skew or an old copy) counts as apparent age.
        let hd = h(&[
            ("Cache-Control", "max-age=100"),
            ("Date", "Wed, 21 Oct 2015 07:27:00 GMT"),
        ]);
        let e = Entry::build(200, &hd, Arc::default(), vec![], T0, T0).unwrap();
        assert_eq!(e.initial_age, 60);
        assert!(e.is_fresh(T0, Some(60), 40));
        assert!(!e.is_fresh(T0, Some(60), 41));
        assert!(!e.is_fresh(T0, None, u64::MAX));
        // Request max-age limits the accepted age.
        assert!(e.is_fresh(T0, Some(60), 0));
        assert!(!e.is_fresh(T0 + 1, Some(60), 0));
        assert!(!e.is_fresh(T0, Some(59), 0));
    }

    #[test]
    fn storable_statuses_and_directives() {
        let fresh = h(&[("Cache-Control", "max-age=60")]);
        for s in [200, 203, 204, 300, 301, 308, 404, 405, 410, 414, 501] {
            assert!(
                Entry::build(s, &fresh, Arc::default(), vec![], T0, T0).is_some(),
                "{s}"
            );
        }
        for s in [201, 202, 206, 302, 303, 304, 307, 400, 403, 500, 503] {
            assert!(
                Entry::build(s, &fresh, Arc::default(), vec![], T0, T0).is_none(),
                "{s}"
            );
        }
        let build = |v: &[(&str, &str)]| Entry::build(200, &h(v), Arc::default(), vec![], T0, T0);
        assert!(build(&[("Cache-Control", "max-age=60, no-store")]).is_none());
        assert!(build(&[("Cache-Control", "max-age=60, private")]).is_some());
        assert!(build(&[]).is_none(), "neither fresh nor validatable");
        assert!(build(&[("Cache-Control", "max-age=0")]).is_none());
        assert!(build(&[("Cache-Control", "max-age=0"), ("ETag", "\"a\"")]).is_some());
        assert!(build(&[("Cache-Control", "no-cache")]).is_none());
        let e = build(&[("Cache-Control", "no-cache"), ("ETag", "\"a\"")]).unwrap();
        assert!(!e.is_fresh(T0, None, 0), "no-cache always validates");
        let big = "x".repeat(CACHE_MAX_HEADER_BYTES + 1);
        assert!(build(&[("Cache-Control", "max-age=60"), ("X", &big)]).is_none());
        let e = build(&[
            ("Cache-Control", "max-age=60"),
            ("Set-Cookie", "a=b"),
            ("Connection", "close"),
        ])
        .unwrap();
        assert!(!has_header(&e.headers, "set-cookie") && !has_header(&e.headers, "connection"));
    }

    #[test]
    fn vary_snapshots_and_matching() {
        let mut req = get("http://a.test/");
        req.headers.push(("Accept-Language".into(), "de".into()));
        let vary = vary_snapshot(&req, &h(&[("Vary", "Accept-Language, Accept")])).unwrap();
        assert_eq!(
            vary,
            vec![
                ("accept".to_owned(), None),
                ("accept-language".to_owned(), Some("de".to_owned()))
            ]
        );
        assert!(vary_matches(&vary, &req));
        let mut other = req.clone();
        other.headers[0].1 = "fr".into();
        assert!(!vary_matches(&vary, &other));
        let mut with_accept = req.clone();
        with_accept
            .headers
            .push(("accept".into(), "text/html".into()));
        assert!(
            !vary_matches(&vary, &with_accept),
            "absent vs present differ"
        );
        assert!(vary_snapshot(&req, &h(&[("Vary", "*")])).is_none());
        assert!(vary_snapshot(&req, &h(&[("Vary", "Accept, Cookie")])).is_none());
        assert_eq!(vary_snapshot(&req, &[]).unwrap(), vec![]);
        // What a frame got is not for the page itself, if the server says so. A server that is not
        // told of the difference has none.
        for (page, differ) in [("https://a.test/", true), ("http://a.test/", false)] {
            let page = get(page);
            let frame = FetchRequest::new(page.url.clone(), Destination::Frame);
            let vary = vary_snapshot(&frame, &h(&[("Vary", "Sec-Fetch-Dest")])).unwrap();
            assert!(vary_matches(&vary, &frame));
            assert_eq!(!vary_matches(&vary, &page), differ);
        }
        // What a request with `Authorization` got is for the same `Authorization` only.
        let mut signed = get("http://a.test/");
        signed
            .headers
            .push(("Authorization".into(), "Bearer 1".into()));
        let mut second = signed.clone();
        second.headers[0].1 = "Bearer 2".into();
        let plain = get("http://a.test/");
        for told in [&[][..], &[("Vary", "Accept, Authorization")]] {
            let v = vary_snapshot(&signed, &h(told)).unwrap();
            assert!(vary_matches(&v, &signed));
            assert!(!vary_matches(&v, &second) && !vary_matches(&v, &plain));
            let v = vary_snapshot(&plain, &h(told)).unwrap();
            assert!(vary_matches(&v, &plain) && !vary_matches(&v, &signed));
        }
        // Referer varies on the request's referrer.
        let mut r1 = get("http://a.test/");
        r1.referrer = Some(url("http://b.test/"));
        let v = vary_snapshot(&r1, &h(&[("Vary", "Referer")])).unwrap();
        assert!(vary_matches(&v, &r1) && !vary_matches(&v, &get("http://a.test/")));
    }

    #[test]
    fn second_fetch_of_a_fresh_response_hits() {
        let r = rig();
        r.script.push(
            200,
            &[("Cache-Control", "max-age=60"), ("Date", DATE0)],
            b"hello",
        );
        let req = get("http://a.test/x#frag");
        assert_eq!(r.body(&req), (200, "hello".into()));
        r.advance(30);
        // Another fragment is the same entry.
        assert_eq!(r.body(&get("http://a.test/x#other")), (200, "hello".into()));
        assert_eq!(r.script.calls().len(), 1);
        let s = r.fetcher.cache().stats();
        assert_eq!((s.hits, s.misses, s.stores), (1, 1, 1));
        // Expired: the script is empty, so the network error shows the request was made.
        r.advance(31);
        assert!(r.fetcher.fetch(&req, &CancelToken::new()).is_err());
        assert_eq!(r.script.calls().len(), 2);
        // A hit reports the Age.
        let r = rig();
        r.script.push(200, &[("Cache-Control", "max-age=60")], b"a");
        r.body(&req);
        r.advance(7);
        assert_eq!(r.fetch(&req).header("age"), Some("7"));
    }

    #[test]
    fn stale_entry_is_revalidated_and_a_304_serves_the_stored_body() {
        let r = rig();
        r.script.push(
            200,
            &[
                ("Cache-Control", "max-age=10"),
                ("ETag", "\"v1\""),
                ("Date", DATE0),
                ("X-Old", "1"),
            ],
            b"body",
        );
        let req = get("http://a.test/");
        r.body(&req);
        r.advance(20);
        r.script.push(
            304,
            &[
                ("Cache-Control", "max-age=100"),
                ("ETag", "\"v1\""),
                ("X-New", "2"),
            ],
            b"",
        );
        let mut resp = r.fetch(&req);
        assert_eq!(resp.status, 200);
        assert_eq!(resp.header("x-old"), Some("1"));
        assert_eq!(resp.header("x-new"), Some("2"));
        let sent = &r.script.calls()[1];
        let inm = sent.headers.iter().find(|(n, _)| n == "If-None-Match");
        assert_eq!(inm.unwrap().1, "\"v1\"");
        let mut s = String::new();
        resp.body.read_to_string(&mut s).unwrap();
        assert_eq!(s, "body");
        // The refreshed lifetime (100 s) applies now: a hit without a request.
        r.advance(50);
        assert_eq!(r.body(&req), (200, "body".into()));
        assert_eq!(r.script.calls().len(), 2);
        let st = r.fetcher.cache().stats();
        assert_eq!(
            (st.revalidations, st.revalidated, st.hits, st.stores),
            (1, 1, 1, 1)
        );
    }

    #[test]
    fn last_modified_validation_and_replacement_by_a_200() {
        let r = rig();
        r.script.push(
            200,
            &[
                ("Cache-Control", "max-age=1"),
                ("Last-Modified", "Mon, 01 Jan 2001 00:00:00 GMT"),
            ],
            b"one",
        );
        let req = get("http://a.test/");
        r.body(&req);
        r.advance(5);
        r.script
            .push(200, &[("Cache-Control", "max-age=60")], b"two");
        assert_eq!(r.body(&req), (200, "two".into()));
        let c = r.script.calls();
        let ims = c[1].headers.iter().find(|(n, _)| n == "If-Modified-Since");
        assert_eq!(ims.unwrap().1, "Mon, 01 Jan 2001 00:00:00 GMT");
        // The new response replaced the entry.
        assert_eq!(r.body(&req), (200, "two".into()));
        assert_eq!(r.script.calls().len(), 2);
        assert_eq!(r.fetcher.cache().len(), 1);
    }

    #[test]
    fn must_revalidate_and_failed_validation_never_serve_stale() {
        let r = rig();
        r.script.push(
            200,
            &[
                ("Cache-Control", "max-age=1, must-revalidate"),
                ("ETag", "\"a\""),
            ],
            b"x",
        );
        let req = get("http://a.test/");
        r.body(&req);
        r.advance(10);
        // The script is empty: validation fails, and the stale body is not served.
        assert!(r.fetcher.fetch(&req, &CancelToken::new()).is_err());
    }

    #[test]
    fn no_cache_response_always_validates_and_no_store_is_never_stored() {
        let r = rig();
        r.script.push(
            200,
            &[
                ("Cache-Control", "no-cache, max-age=100"),
                ("ETag", "\"a\""),
            ],
            b"x",
        );
        let req = get("http://a.test/");
        r.body(&req);
        r.script.push(304, &[], b"");
        assert_eq!(r.body(&req), (200, "x".into()));
        assert_eq!(r.script.calls().len(), 2);
        let r = rig();
        r.script
            .push(200, &[("Cache-Control", "no-store, max-age=100")], b"x");
        r.script
            .push(200, &[("Cache-Control", "no-store, max-age=100")], b"y");
        r.body(&req);
        assert_eq!(r.body(&req), (200, "y".into()));
        assert!(r.fetcher.cache().is_empty());
    }

    #[test]
    fn request_directives_and_modes() {
        let r = rig();
        r.script.push(
            200,
            &[("Cache-Control", "max-age=100"), ("ETag", "\"a\"")],
            b"x",
        );
        let req = get("http://a.test/");
        r.body(&req);
        // Request no-cache validates (and a 304 serves the stored body).
        let mut nc = req.clone();
        nc.headers.push(("Cache-Control".into(), "no-cache".into()));
        r.script.push(304, &[], b"");
        assert_eq!(r.body(&nc), (200, "x".into()));
        assert_eq!(r.script.calls().len(), 2);
        // Mode NoCache is the same.
        let mut m = req.clone();
        m.cache_mode = CacheMode::NoCache;
        r.script.push(304, &[], b"");
        assert_eq!(r.body(&m), (200, "x".into()));
        assert_eq!(r.script.calls().len(), 3);
        // Pragma: no-cache without Cache-Control.
        let mut p = req.clone();
        p.headers.push(("Pragma".into(), "no-cache".into()));
        r.script.push(304, &[], b"");
        r.body(&p);
        assert_eq!(r.script.calls().len(), 4);
        // Reload ignores the entry, sends no validators and replaces it.
        let mut rl = req.clone();
        rl.cache_mode = CacheMode::Reload;
        r.script
            .push(200, &[("Cache-Control", "max-age=100")], b"new");
        assert_eq!(r.body(&rl), (200, "new".into()));
        assert!(
            !r.script.calls()[4]
                .headers
                .iter()
                .any(|(n, _)| n.starts_with("If-"))
        );
        assert_eq!(r.body(&req), (200, "new".into()));
        assert_eq!(r.script.calls().len(), 5);
        // Request no-store neither reads nor writes.
        let mut ns = req.clone();
        ns.headers.push(("Cache-Control".into(), "no-store".into()));
        r.script
            .push(200, &[("Cache-Control", "max-age=100")], b"fresh");
        assert_eq!(r.body(&ns), (200, "fresh".into()));
        assert_eq!(r.body(&req), (200, "new".into()), "stored entry untouched");
        // A live request can also select no-store without a script-supplied header.
        let mut live = req.clone();
        live.cache_mode = CacheMode::NoStore;
        r.script
            .push(200, &[("Cache-Control", "max-age=100")], b"stream");
        assert_eq!(r.body(&live), (200, "stream".into()));
        assert_eq!(r.body(&req), (200, "new".into()));
        // Request max-age=0 accepts no stored age: the entry (no validator) is refetched.
        r.advance(1);
        let mut ma = req.clone();
        ma.headers
            .push(("Cache-Control".into(), "max-age=0".into()));
        r.script
            .push(200, &[("Cache-Control", "max-age=100")], b"newer");
        assert_eq!(r.body(&ma), (200, "newer".into()));
    }

    #[test]
    fn range_and_conditional_requests_pass_through() {
        let r = rig();
        r.script
            .push(200, &[("Cache-Control", "max-age=100")], b"x");
        let req = get("http://a.test/");
        r.body(&req);
        for hdr in ["Range", "If-None-Match", "If-Modified-Since"] {
            let mut q = req.clone();
            q.headers.push((hdr.into(), "x".into()));
            r.script
                .push(206, &[("Cache-Control", "max-age=100")], b"part");
            assert_eq!(r.body(&q), (206, "part".into()), "{hdr}");
        }
        assert_eq!(r.fetcher.cache().stats().bypasses, 3);
        assert_eq!(r.body(&req), (200, "x".into()));
    }

    #[test]
    fn vary_variants_are_kept_apart() {
        let r = rig();
        let mut de = get("http://a.test/");
        de.headers.push(("Accept-Language".into(), "de".into()));
        let mut en = get("http://a.test/");
        en.headers.push(("Accept-Language".into(), "en".into()));
        let v = [
            ("Cache-Control", "max-age=100"),
            ("Vary", "Accept-Language"),
        ];
        r.script.push(200, &v, b"hallo");
        r.script.push(200, &v, b"hello");
        assert_eq!(r.body(&de).1, "hallo");
        assert_eq!(r.body(&en).1, "hello");
        assert_eq!(r.body(&de).1, "hallo");
        assert_eq!(r.body(&en).1, "hello");
        assert_eq!(r.script.calls().len(), 2);
        assert_eq!(r.fetcher.cache().len(), 2);
        // Vary: * is never stored.
        let r = rig();
        let star = [("Cache-Control", "max-age=100"), ("Vary", "*")];
        r.script.push(200, &star, b"1");
        r.script.push(200, &star, b"2");
        r.body(&de);
        assert_eq!(r.body(&de).1, "2");
        assert!(r.fetcher.cache().is_empty());
        // Vary: Cookie cannot be observed here, so it is not stored either.
        let r = rig();
        r.script.push(
            200,
            &[("Cache-Control", "max-age=100"), ("Vary", "Cookie")],
            b"1",
        );
        r.body(&de);
        assert!(r.fetcher.cache().is_empty());
    }

    #[test]
    fn post_invalidates_url_location_and_content_location() {
        let r = rig();
        let fresh = [("Cache-Control", "max-age=1000")];
        for p in ["a", "b", "c", "other"] {
            r.script.push(200, &fresh, p.as_bytes());
            r.body(&get(&format!("http://a.test/{p}")));
        }
        r.script.push(200, &fresh, b"x");
        r.body(&get("http://x.test/a"));
        assert_eq!(r.fetcher.cache().len(), 5);
        // A different-origin Content-Location is not invalidated.
        r.script.push(
            303,
            &[("Location", "/b"), ("Content-Location", "http://x.test/a")],
            b"",
        );
        let post = FetchRequest::post(
            url("http://a.test/a"),
            Destination::Document,
            b"k=v".to_vec(),
            "text/plain",
        );
        r.fetch(&post);
        let st = r.fetcher.cache().stats();
        assert_eq!(st.invalidations, 2, "/a and /b");
        assert_eq!(r.fetcher.cache().len(), 3);
        r.script.push(200, &[("Content-Location", "c")], b"");
        r.fetch(&post);
        assert_eq!(
            r.fetcher.cache().len(),
            2,
            "/c removed; /a was already gone"
        );
        // An error response invalidates nothing.
        r.script.push(500, &[("Location", "/other")], b"");
        r.fetch(&post);
        assert_eq!(r.fetcher.cache().len(), 2);
    }

    #[test]
    fn cached_redirects_are_served() {
        let r = rig();
        r.script.push(
            301,
            &[("Location", "/new"), ("Cache-Control", "max-age=100")],
            b"",
        );
        let req = get("http://a.test/old");
        r.body(&req);
        let resp = r.fetch(&req);
        assert_eq!((resp.status, resp.header("location")), (301, Some("/new")));
        assert_eq!(r.script.calls().len(), 1);
        // 302 is not stored.
        let r = rig();
        r.script.push(
            302,
            &[("Location", "/n"), ("Cache-Control", "max-age=100")],
            b"",
        );
        r.body(&req);
        assert!(r.fetcher.cache().is_empty());
    }

    #[test]
    fn a_progressive_body_is_stored_once_it_was_read() {
        /// Two parts, then the end or an error.
        struct Parts(Vec<&'static [u8]>, bool);
        impl Read for Parts {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                match self.0.pop() {
                    Some(part) => {
                        buf[..part.len()].copy_from_slice(part);
                        Ok(part.len())
                    }
                    None if self.1 => Err(io::Error::other("cut")),
                    None => Ok(0),
                }
            }
        }
        struct Server(Mutex<Vec<bool>>);
        impl Fetcher for Server {
            fn fetch(
                &self,
                _: &FetchRequest,
                _: &CancelToken,
            ) -> Result<FetchResponse, FetchError> {
                let cut = self.0.lock().unwrap().remove(0);
                Ok(FetchResponse::new(
                    200,
                    h(&[("Cache-Control", "max-age=60")]),
                    Box::new(Parts(vec![b"end", b"begin"], cut)),
                ))
            }
        }
        // The first answer is cut off, so there is a second.
        let fetcher = CachingFetcher::new(Server(Mutex::new(vec![true, false])));
        let mut req = get("https://a.test/");
        req.progressive = true;
        let read = || {
            let mut out = fetcher.fetch(&req, &CancelToken::new()).unwrap();
            let mut buf = [0; 16];
            assert!(out.body.read(&mut buf).unwrap() >= 5, "before the end");
            assert_eq!(&buf[..5], b"begin");
            out.body.read_to_end(&mut Vec::new())
        };
        assert!(read().is_err());
        assert_eq!(fetcher.cache().len(), 0);
        assert_eq!(read().unwrap(), 3);
        assert_eq!(fetcher.cache().len(), 1);
        let mut stored = fetcher.fetch(&req, &CancelToken::new()).unwrap();
        let mut body = Vec::new();
        stored.body.read_to_end(&mut body).unwrap();
        assert_eq!(body, b"beginend");
    }

    #[test]
    fn oversize_bodies_pass_through_unstored_and_unbuffered() {
        let limits = CacheLimits {
            max_entry_bytes: 100,
            ..CacheLimits::default()
        };
        let r = rig_with(limits);
        let fresh = [("Cache-Control", "max-age=100")];
        let big = vec![b'z'; 100_000];
        r.script.push(200, &fresh, &big);
        let req = get("http://a.test/big");
        let mut resp = r.fetch(&req);
        let mut got = Vec::new();
        resp.body.read_to_end(&mut got).unwrap();
        assert_eq!(got, big);
        assert!(r.fetcher.cache().is_empty());
        // Exactly at the cap is stored.
        r.script.push(200, &fresh, &[b'y'; 100]);
        r.body(&get("http://a.test/exact"));
        assert_eq!(r.fetcher.cache().len(), 1);
        // A declared Content-Length over the cap is not even read for storing.
        struct Never;
        impl Read for Never {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                panic!("body must not be buffered");
            }
        }
        let decl = h(&[
            ("Cache-Control", "max-age=100"),
            ("Content-Length", "1000000"),
        ]);
        let resp = FetchResponse::new(200, decl, Box::new(Never));
        let out = r
            .fetcher
            .store("k", &req, T0, resp, &CancelToken::new())
            .unwrap();
        assert_eq!(out.status, 200);
    }

    #[test]
    fn a_failing_body_is_replayed_with_its_error_and_not_stored() {
        struct Flaky(u8);
        impl Read for Flaky {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                if self.0 == 0 {
                    self.0 = 1;
                    b[..3].copy_from_slice(b"abc");
                    Ok(3)
                } else {
                    Err(io::Error::new(ErrorKind::ConnectionReset, "boom"))
                }
            }
        }
        let r = rig();
        let resp = FetchResponse::new(
            200,
            h(&[("Cache-Control", "max-age=9")]),
            Box::new(Flaky(0)),
        );
        let req = get("http://a.test/");
        let mut out = r
            .fetcher
            .store("k", &req, T0, resp, &CancelToken::new())
            .unwrap();
        let mut buf = [0u8; 8];
        assert_eq!(out.body.read(&mut buf).unwrap(), 3);
        assert_eq!(
            out.body.read(&mut buf).unwrap_err().kind(),
            ErrorKind::ConnectionReset
        );
        assert!(r.fetcher.cache().is_empty());
    }

    #[test]
    fn lru_eviction_by_total_bytes_and_entry_count() {
        let fresh = [("Cache-Control", "max-age=1000")];
        let one = |i: usize| {
            100 + 128 + format!("http://a.test/{i}").len() + fresh[0].0.len() + fresh[0].1.len()
        };
        let limit = one(0) + one(1) + 10;
        let r = rig_with(CacheLimits {
            max_total_bytes: limit,
            ..CacheLimits::default()
        });
        r.script.push(200, &fresh, &[b'a'; 100]);
        r.body(&get("http://a.test/0"));
        r.script.push(200, &fresh, &[b'a'; 100]);
        r.body(&get("http://a.test/1"));
        // Touch 0, so that 1 is the least recently used when 2 arrives.
        r.body(&get("http://a.test/0"));
        r.script.push(200, &fresh, &[b'a'; 100]);
        r.body(&get("http://a.test/2"));
        let c = r.fetcher.cache();
        assert_eq!(c.len(), 2);
        assert!(c.total_bytes() <= limit);
        assert_eq!(c.stats().evictions, 1);
        let before = r.script.calls().len();
        r.body(&get("http://a.test/0"));
        r.body(&get("http://a.test/2"));
        assert_eq!(r.script.calls().len(), before, "0 and 2 survived");
        assert!(
            r.fetcher
                .fetch(&get("http://a.test/1"), &CancelToken::new())
                .is_err(),
            "1 was evicted"
        );

        let r = rig_with(CacheLimits {
            max_entries: 2,
            ..CacheLimits::default()
        });
        for i in 0..5 {
            r.script.push(200, &fresh, b"x");
            r.body(&get(&format!("http://a.test/{i}")));
        }
        assert_eq!(r.fetcher.cache().len(), 2);
        assert_eq!(r.fetcher.cache().stats().evictions, 3);
        // Zero limits store nothing.
        let r = rig_with(CacheLimits {
            max_entries: 0,
            ..CacheLimits::default()
        });
        r.script.push(200, &fresh, b"x");
        r.body(&get("http://a.test/"));
        assert!(r.fetcher.cache().is_empty());
        assert_eq!(r.fetcher.cache().total_bytes(), 0);
    }

    #[test]
    fn variants_per_url_are_capped() {
        let r = rig();
        let v = [
            ("Cache-Control", "max-age=1000"),
            ("Vary", "Accept-Language"),
        ];
        for i in 0..CACHE_MAX_VARIANTS + 3 {
            let mut q = get("http://a.test/");
            q.headers.push(("Accept-Language".into(), format!("l{i}")));
            r.script.push(200, &v, b"x");
            r.body(&q);
        }
        assert_eq!(r.fetcher.cache().len(), CACHE_MAX_VARIANTS);
    }

    #[test]
    fn cancelled_requests_fail_before_any_lookup() {
        let r = rig();
        let c = CancelToken::new();
        c.cancel();
        assert_eq!(
            r.fetcher.fetch(&get("http://a.test/"), &c).unwrap_err(),
            FetchError::Cancelled
        );
        assert!(r.script.calls().is_empty());
    }

    #[test]
    fn non_http_urls_are_not_cached() {
        let r = rig();
        r.script
            .push(200, &[("Cache-Control", "max-age=100")], b"x");
        r.body(&get("file:///etc/x"));
        assert!(r.fetcher.cache().is_empty());
    }

    #[test]
    fn a_304_with_another_etag_refetches() {
        let r = rig();
        r.script.push(
            200,
            &[("Cache-Control", "max-age=1"), ("ETag", "\"a\"")],
            b"old",
        );
        let req = get("http://a.test/");
        r.body(&req);
        r.advance(5);
        r.script.push(304, &[("ETag", "\"b\"")], b"");
        r.script.push(
            200,
            &[("Cache-Control", "max-age=100"), ("ETag", "\"b\"")],
            b"fresh",
        );
        assert_eq!(r.body(&req), (200, "fresh".into()));
        assert_eq!(r.script.calls().len(), 3);
    }

    /// Holds every request until `open`, then answers it with `headers` and its number.
    #[derive(Default)]
    struct Gated {
        open: Mutex<bool>,
        opened: Condvar,
        calls: AtomicI64,
        headers: Vec<(String, String)>,
    }

    impl Fetcher for Arc<Gated> {
        fn fetch(&self, _: &FetchRequest, _: &CancelToken) -> Result<FetchResponse, FetchError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let open = self.open.lock().unwrap();
            drop(self.opened.wait_while(open, |open| !*open).unwrap());
            let body = Box::new(Cursor::new(n.to_string().into_bytes()));
            Ok(FetchResponse::new(200, self.headers.clone(), body))
        }
    }

    impl Gated {
        /// Waits until `requests` have reached the transport or wait for one that has.
        fn wait_for(&self, cache: &HttpCache, requests: u64) {
            while cache.stats().joins + (self.calls.load(Ordering::SeqCst) as u64) < requests {
                std::thread::yield_now();
            }
        }

        fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.opened.notify_all();
        }
    }

    fn text(response: Result<FetchResponse, FetchError>) -> String {
        let mut body = String::new();
        response.unwrap().body.read_to_string(&mut body).unwrap();
        body
    }

    /// The bodies of `requests`, each made while those before it are on their way, how many
    /// reached the transport, and how many waited for another one.
    fn together(
        headers: &[(&str, &str)],
        requests: &[FetchRequest],
    ) -> (Vec<String>, i64, CacheStats) {
        let gated = Arc::new(Gated {
            headers: h(headers),
            ..Gated::default()
        });
        let fetcher = &CachingFetcher::new(Arc::clone(&gated));
        let bodies = std::thread::scope(|scope| {
            let threads: Vec<_> = (1..)
                .zip(requests)
                .map(|(n, req)| {
                    let thread = scope.spawn(|| text(fetcher.fetch(req, &CancelToken::new())));
                    gated.wait_for(fetcher.cache(), n);
                    thread
                })
                .collect();
            gated.open();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(fetcher.cache().flights().is_empty());
        let calls = gated.calls.load(Ordering::SeqCst);
        (bodies, calls, fetcher.cache().stats())
    }

    #[test]
    fn what_was_asked_before_a_change_does_not_answer_what_is_asked_after() {
        let cache = HttpCache::new();
        let (x, never) = (get("https://a.test/x"), CancelToken::new());
        let key = cache_key(&x, &x.url);
        let before = cache.depart(&key, &x, &never).unwrap();
        assert!(before.is_some());
        cache.invalidate(&key);
        let after = cache.depart(&key, &x, &never).unwrap();
        assert!(after.is_some());
        drop(before);
        assert_eq!(cache.flights().len(), 1);
        drop(after);
        assert!(cache.flights().is_empty());
        assert_eq!(cache.stats().joins, 0);
    }

    #[test]
    fn the_same_request_at_the_same_time_is_sent_once() {
        let (x, y) = (get("https://a.test/x"), get("https://a.test/y"));
        let fresh = [("Cache-Control", "max-age=60")];
        let (bodies, calls, stats) = together(&fresh, &[x.clone(), x.clone(), y, x.clone()]);
        assert_eq!(bodies, ["0", "0", "1", "0"]);
        assert_eq!((calls, stats.joins, stats.hits), (2, 2, 2));
        // What is not stored is of use to nobody else.
        let (bodies, calls, stats) =
            together(&[("Cache-Control", "no-store")], &[x.clone(), x.clone()]);
        assert_eq!(bodies, ["0", "1"]);
        assert_eq!((calls, stats.joins), (2, 1));
        // Neither is it for another top-level site or with other headers.
        let mut site = x.clone();
        site.top_level_url = Some(url("https://b.test/"));
        let mut accept = x.clone();
        accept.headers.push(("Accept".into(), "image/png".into()));
        let mut reload = x.clone();
        reload.cache_mode = CacheMode::Reload;
        let (_, calls, stats) = together(&fresh, &[x, site, accept, reload]);
        assert_eq!((calls, stats.joins), (4, 0));
    }

    #[test]
    fn a_request_that_waits_for_another_can_be_cancelled() {
        let gated = Arc::new(Gated::default());
        let fetcher = &CachingFetcher::new(Arc::clone(&gated));
        let x = &get("https://a.test/x");
        std::thread::scope(|scope| {
            scope.spawn(|| text(fetcher.fetch(x, &CancelToken::new())));
            gated.wait_for(fetcher.cache(), 1);
            let cancel = CancelToken::new();
            let waits = scope.spawn({
                let cancel = cancel.clone();
                move || fetcher.fetch(x, &cancel)
            });
            gated.wait_for(fetcher.cache(), 2);
            cancel.cancel();
            assert!(matches!(waits.join().unwrap(), Err(FetchError::Cancelled)));
            gated.open();
        });
    }
}
