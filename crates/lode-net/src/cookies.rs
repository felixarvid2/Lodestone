//! An in-memory cookie jar following RFC 6265bis (opt-in, used by `HttpFetcher`).
//!
//! The jar lives in memory. The document accessors hide and protect HttpOnly cookies. An
//! embedder that keeps cookies across runs (opt-in) writes [`CookieJar::save`] and reads it back
//! with [`CookieJar::load`], which checks every line again.
//! HTTP and script access share the same parsing, expiry, matching and limits.
//!
//! What is implemented
//! - `Set-Cookie` parsing: name, value and the attributes `Expires` (the lenient cookie-date
//!   grammar of RFC 6265 section 5.1.1), `Max-Age` (wins over `Expires`; `<= 0` deletes),
//!   `Domain`, `Path`, `Secure`, `HttpOnly` and `SameSite=Strict|Lax|None`. Unknown attributes
//!   and invalid attribute values are ignored. A cookie without `=` or with an empty name is
//!   rejected (RFC 6265bis would accept nameless cookies; this jar is stricter). A missing or
//!   unknown `SameSite` means `Lax` (Lax by default). `SameSite=None` without `Secure` is rejected.
//! - Domain matching, default-path, path matching, the `__Secure-` and `__Host-` prefixes
//!   (case-insensitive), `Secure` cookies are neither set from nor sent over `http:`, and an
//!   `http:` response cannot overwrite a `Secure` cookie ("leave secure cookies alone").
//! - Expiry with an injectable clock ([`CookieJar::with_clock`]). Lifetimes are capped at 400
//!   days (RFC 6265bis recommendation).
//! - `Cookie` header serialisation: longer paths first, then earlier creation.
//!
//! Public suffixes: a `Domain` attribute is refused when it is not the request host and is an IP
//! address, has a single label, or is a public suffix (`co.uk`, `com.sg`, `github.io`, ...) in
//! the list of <https://publicsuffix.org>, both parts of it, as the `psl` crate has it built in.
//! A `Domain` equal to the request host is stored host-only, which is always safe. A `Domain`
//! that does not domain-match the host is rejected (the cookie is dropped, not stored host-only).
//!
//! Caps (see `docs/SECURITY_MODEL.md`): [`MAX_COOKIE_BYTES`], [`MAX_COOKIES_PER_DOMAIN`],
//! [`MAX_COOKIES_TOTAL`], [`MAX_SET_COOKIE_PER_RESPONSE`], [`MAX_COOKIE_HEADER_BYTES`].
//!
//! Third-party cookies are blocked ([`site_context`]): see [`SiteContext`].

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use url::{Host, Url};

use crate::request::{Destination, FetchRequest};

/// Longest accepted `Set-Cookie` field value (name, value and attributes), bytes.
pub const MAX_COOKIE_BYTES: usize = 4096;
/// Most cookies kept per cookie domain; the oldest are evicted.
pub const MAX_COOKIES_PER_DOMAIN: usize = 50;
/// Most cookies kept in total; the oldest are evicted.
pub const MAX_COOKIES_TOTAL: usize = 3000;
/// Most `Set-Cookie` headers looked at per response; the rest are ignored.
pub const MAX_SET_COOKIE_PER_RESPONSE: usize = 64;
/// Longest `Cookie` request header, bytes. Cookies that do not fit are left out.
pub const MAX_COOKIE_HEADER_BYTES: usize = 8 * 1024;
/// Longest cookie lifetime, seconds (400 days).
pub const MAX_LIFETIME_SECS: i64 = 400 * 24 * 3600;

/// The `SameSite` attribute. A missing or unknown value is stored as `Lax`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

/// A stored cookie.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// The host (host-only) or the `Domain` attribute without a leading dot, lower case.
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    /// Stored for completeness: the engine has no script, so it changes nothing.
    pub http_only: bool,
    pub same_site: SameSite,
    /// Expiry as Unix seconds; `None` for a session cookie (lives as long as the jar).
    pub expires: Option<i64>,
    /// Creation time as Unix seconds.
    pub created: i64,
    seq: u64,
}

/// How a request relates to the top-level site; decides which cookies may be sent and whether
/// response cookies are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteContext {
    /// Same site as the top-level document (or a top-level navigation with no cross-site
    /// initiator): all cookies, `SameSite` satisfied.
    SameSite,
    /// A top-level navigation started from another site: `Strict` cookies are withheld.
    CrossSiteNavigation,
    /// A top-level navigation with an unsafe method (a form `POST`) started from another site
    /// (or an opaque origin): `Strict` and `Lax` cookies (and those without `SameSite`, which
    /// count as `Lax`) are withheld; only `SameSite=None` ones are sent. Lax cookies go only
    /// with safe-method top-level navigations.
    CrossSiteUnsafeNavigation,
    /// A third-party request: no cookies are sent and none are stored ("third-party cookies
    /// blocked"). This includes `SameSite=None`.
    CrossSite,
}

/// The [`SiteContext`] of `req` (for the URL it currently has: call it per redirect hop).
///
/// - `Destination::Document` is a top-level navigation. With an `initiator` of another site (or
///   an opaque one) it is [`SiteContext::CrossSiteNavigation`], or for an unsafe method (`POST`)
///   [`SiteContext::CrossSiteUnsafeNavigation`]; otherwise [`SiteContext::SameSite`].
/// - A frame navigation (`Destination::Frame`) or an unsafe-method request whose `initiator`
///   (the document that started it: the embedder, or the frame that submitted a form) is of
///   another site than the URL, or opaque, is [`SiteContext::CrossSite`]: a cross-site
///   frame's form `POST` to the page's site carries no cookies.
/// - Other requests compare their site with `top_level_url`, or, without it, with the initiator.
///   Different sites (or an opaque one) are [`SiteContext::CrossSite`].
/// - With neither, there is no site context and the request counts as a top-level navigation.
///
/// Sites are `scheme + full host` ([`crate::Site`]; no public suffix list), so `a.example.com`
/// and `b.example.com` are different sites here: this blocks more, never less, than a browser.
pub fn site_context(req: &FetchRequest) -> SiteContext {
    let own = crate::Site::of(&req.url);
    let foreign = req.initiator.as_ref().is_some_and(|init| {
        let site = init.site();
        site.is_opaque() || site != own
    });
    let unsafe_method = !matches!(req.method, crate::Method::Get | crate::Method::Head);
    if req.destination == Destination::Document {
        return match (foreign, unsafe_method) {
            (true, true) => SiteContext::CrossSiteUnsafeNavigation,
            (true, false) => SiteContext::CrossSiteNavigation,
            (false, _) => SiteContext::SameSite,
        };
    }
    if foreign && (req.destination == Destination::Frame || unsafe_method) {
        return SiteContext::CrossSite;
    }
    let top = match (&req.top_level_url, &req.initiator) {
        (Some(top), _) => crate::Site::of(top),
        (None, Some(init)) => init.site(),
        (None, None) => return SiteContext::SameSite,
    };
    if !top.is_opaque() && top == own {
        SiteContext::SameSite
    } else {
        SiteContext::CrossSite
    }
}

/// The script-visible cookies of a document (`document.cookie`, `cookieStore`): a [`CookieJar`] in
/// this process, or a proxy for one that another process keeps. HttpOnly cookies are never part
/// of it, and the caller only asks for URLs of the active document's origin.
pub trait DocumentCookies: Send + Sync {
    /// The cookies `document.cookie` shows for `url`, in its order.
    fn list(&self, url: &Url) -> Vec<Cookie>;
    /// Assigns one cookie; an invalid one is ignored.
    fn set(&self, url: &Url, value: &str);
}

impl DocumentCookies for CookieJar {
    fn list(&self, url: &Url) -> Vec<Cookie> {
        self.document_cookies(url)
    }
    fn set(&self, url: &Url, value: &str) {
        self.set_document_cookie(url, value);
    }
}

impl Cookie {
    /// A script-visible cookie as another process describes it (see [`DocumentCookies`]). `domain`
    /// is `None` for a host-only cookie of `host`.
    pub fn visible(name: String, value: String, host: &str, domain: Option<String>) -> Cookie {
        Cookie {
            name,
            value,
            host_only: domain.is_none(),
            domain: domain.unwrap_or_else(|| host.to_owned()),
            path: "/".into(),
            secure: false,
            http_only: false,
            same_site: SameSite::Lax,
            expires: None,
            created: 0,
            seq: 0,
        }
    }
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

struct Inner {
    cookies: Vec<Cookie>,
    next_seq: u64,
}

/// A shared in-memory cookie jar. Cloning shares the same cookies.
#[derive(Clone)]
pub struct CookieJar {
    inner: Arc<Mutex<Inner>>,
    clock: Clock,
}

impl fmt::Debug for CookieJar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CookieJar")
            .field("cookies", &self.len())
            .finish_non_exhaustive()
    }
}

impl Default for CookieJar {
    fn default() -> Self {
        CookieJar::new()
    }
}

fn system_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl CookieJar {
    pub fn new() -> CookieJar {
        CookieJar::with_clock(system_now)
    }

    /// A jar whose notion of "now" (Unix seconds) comes from `clock`; for tests.
    pub fn with_clock(clock: impl Fn() -> i64 + Send + Sync + 'static) -> CookieJar {
        CookieJar {
            inner: Arc::new(Mutex::new(Inner {
                cookies: Vec::new(),
                next_seq: 0,
            })),
            clock: Arc::new(clock),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    /// Number of live (not expired) cookies.
    pub fn len(&self) -> usize {
        self.list().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Removes every cookie.
    pub fn clear(&self) {
        self.lock().cookies.clear();
    }

    /// The live cookies in storage (creation) order; for tests and debugging.
    pub fn list(&self) -> Vec<Cookie> {
        let now = self.now();
        let mut inner = self.lock();
        inner.cookies.retain(|c| !expired(c, now));
        let mut out = inner.cookies.clone();
        out.sort_by_key(|c| c.seq);
        out
    }

    /// Stores the `Set-Cookie` field values of a response from `url`. At most
    /// [`MAX_SET_COOKIE_PER_RESPONSE`] values are looked at. Rejected cookies are dropped
    /// silently. The caller applies the third-party rule ([`site_context`]).
    pub fn store_response<S: AsRef<str>>(&self, url: &Url, set_cookie: &[S]) {
        for line in set_cookie.iter().take(MAX_SET_COOKIE_PER_RESPONSE) {
            self.store_one(url, line.as_ref(), false);
        }
    }

    /// The `Cookie` header value for a request to `url`, or `None` if no cookie applies.
    /// [`SiteContext::CrossSite`] never gets cookies. The value is at most
    /// [`MAX_COOKIE_HEADER_BYTES`] long.
    pub fn cookie_header(&self, url: &Url, ctx: SiteContext) -> Option<String> {
        self.serialize(url, ctx, false)
    }

    /// The non-HTTP cookie string for an active first-party document.
    pub fn document_cookie(&self, url: &Url) -> String {
        self.serialize(url, SiteContext::SameSite, true)
            .unwrap_or_default()
    }

    /// Assign one cookie via document.cookie. Invalid assignments are ignored.
    pub fn set_document_cookie(&self, url: &Url, value: &str) {
        self.store_one(url, value, true)
    }

    /// Metadata for exactly the cookies exposed by document.cookie, after the
    /// same filtering, sorting and serialized header limit.
    pub fn document_cookies(&self, url: &Url) -> Vec<Cookie> {
        let mut items = Vec::new();
        self.serialize_with(url, SiteContext::SameSite, true, |c| items.push(c.clone()));
        items
    }

    fn serialize(&self, url: &Url, ctx: SiteContext, script: bool) -> Option<String> {
        self.serialize_with(url, ctx, script, |_| {})
    }

    fn serialize_with(
        &self,
        url: &Url,
        ctx: SiteContext,
        script: bool,
        mut visit: impl FnMut(&Cookie),
    ) -> Option<String> {
        if ctx == SiteContext::CrossSite || !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let (host, is_ip) = host_of(url)?;
        let secure_url = url.scheme() == "https";
        let now = self.now();
        let mut inner = self.lock();
        inner.cookies.retain(|c| !expired(c, now));
        let mut hits: Vec<&Cookie> = inner
            .cookies
            .iter()
            .filter(|c| {
                (if c.host_only {
                    c.domain == host
                } else {
                    !is_ip && domain_match(&host, &c.domain)
                }) && path_match(url.path(), &c.path)
                    && !(script && c.http_only)
                    && (!c.secure || secure_url)
                    && !(ctx == SiteContext::CrossSiteNavigation && c.same_site == SameSite::Strict)
                    && !(ctx == SiteContext::CrossSiteUnsafeNavigation
                        && c.same_site != SameSite::None)
            })
            .collect();
        hits.sort_by(|a, b| b.path.len().cmp(&a.path.len()).then(a.seq.cmp(&b.seq)));
        let mut out = String::new();
        for c in hits {
            let piece = format!("{}={}", c.name, c.value);
            let extra = if out.is_empty() { 0 } else { 2 };
            if out.len() + extra + piece.len() > MAX_COOKIE_HEADER_BYTES {
                break;
            }
            if extra > 0 {
                out.push_str("; ");
            }
            visit(c);
            out.push_str(&piece);
        }
        (!out.is_empty()).then_some(out)
    }

    fn store_one(&self, url: &Url, line: &str, script: bool) {
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        let Some((host, is_ip)) = host_of(url) else {
            return;
        };
        let Some(parsed) = parse_set_cookie(line) else {
            return;
        };
        let secure_origin = url.scheme() == "https";

        let (domain, host_only) = match parsed.domain.as_deref() {
            None => (host.clone(), true),
            Some(d) if d == host => (host.clone(), true),
            Some(d) => {
                if is_ip
                    || !d.is_ascii()
                    || !d.contains('.')
                    || !domain_match(&host, d)
                    || is_public_suffix(d)
                {
                    return;
                }
                (d.to_string(), false)
            }
        };
        if parsed.secure && !secure_origin {
            return;
        }
        if parsed.same_site == SameSite::None && !parsed.secure {
            return;
        }
        let lower = parsed.name.to_ascii_lowercase();
        if script
            && (parsed.http_only
                || lower.starts_with("__http-")
                || lower.starts_with("__host-http-"))
        {
            return;
        }
        if lower.starts_with("__secure-") && !(parsed.secure && secure_origin) {
            return;
        }
        if lower.starts_with("__host-")
            && !(parsed.secure
                && secure_origin
                && parsed.domain.is_none()
                && parsed.path.as_deref() == Some("/"))
        {
            return;
        }
        let path = parsed.path.clone().unwrap_or_else(|| default_path(url));

        let now = self.now();
        let expires = match (parsed.max_age, parsed.expires) {
            (Some(age), _) => Some(if age <= 0 {
                i64::MIN
            } else {
                now.saturating_add(age.min(MAX_LIFETIME_SECS))
            }),
            (None, Some(t)) => Some(t.min(now.saturating_add(MAX_LIFETIME_SECS))),
            (None, None) => None,
        };

        let mut inner = self.lock();
        inner.cookies.retain(|c| !expired(c, now));
        // Leave secure cookies alone: an insecure origin cannot touch a Secure cookie of the
        // same name whose domain and path overlap.
        if !secure_origin
            && inner.cookies.iter().any(|c| {
                c.secure
                    && c.name == parsed.name
                    && (domain_match(&domain, &c.domain) || domain_match(&c.domain, &domain))
                    && (path_match(&path, &c.path) || path_match(&c.path, &path))
            })
        {
            return;
        }
        let existing = inner
            .cookies
            .iter()
            .position(|c| c.name == parsed.name && c.domain == domain && c.path == path);
        if script && existing.is_some_and(|i| inner.cookies[i].http_only) {
            return;
        }
        if expires.is_some_and(|t| t <= now) {
            if let Some(i) = existing {
                inner.cookies.remove(i);
            }
            return;
        }
        // A script cannot use the eviction path to delete a protected cookie.
        // Keep the normal per-domain and global limits, dropping a new cookie
        // itself if it is the only candidate for eviction.
        let evictable = |c: &Cookie| !script || !c.http_only;
        let (created, seq) = match existing {
            Some(i) => {
                let old = inner.cookies.remove(i);
                (old.created, old.seq)
            }
            None => {
                let seq = inner.next_seq;
                inner.next_seq += 1;
                (now, seq)
            }
        };
        inner.cookies.push(Cookie {
            name: parsed.name,
            value: parsed.value,
            domain: domain.clone(),
            host_only,
            path,
            secure: parsed.secure,
            http_only: parsed.http_only,
            same_site: parsed.same_site,
            expires,
            created,
            seq,
        });
        evict(&mut inner, &domain, evictable);
    }

    /// The persistent cookies (those with an expiry) that have not expired, as text for
    /// [`CookieJar::load`]: a version line, then one cookie per line with its fields
    /// percent-encoded and separated by tabs. Session cookies are left out: they end with the
    /// jar. The text holds cookie values (often session tokens): store it like a password.
    pub fn save(&self) -> String {
        let mut out = String::from(SAVE_HEADER);
        out.push('\n');
        for c in self.list().iter().filter(|c| c.expires.is_some()) {
            let fields = [
                escape(&c.name),
                escape(&c.value),
                escape(&c.domain),
                u8::from(c.host_only).to_string(),
                escape(&c.path),
                u8::from(c.secure).to_string(),
                u8::from(c.http_only).to_string(),
                match c.same_site {
                    SameSite::Strict => "S",
                    SameSite::Lax => "L",
                    SameSite::None => "N",
                }
                .to_string(),
                c.expires.unwrap_or_default().to_string(),
                c.created.to_string(),
            ];
            out.push_str(&fields.join("\t"));
            out.push('\n');
        }
        out
    }

    /// Adds the cookies of a [`CookieJar::save`] text and returns how many valid ones it held. The
    /// text is checked as if it came from the network: a line that is malformed, expired, a
    /// session cookie, or that breaks a rule `Set-Cookie` enforces (the size cap, the
    /// `__Secure-` and `__Host-` prefixes, `SameSite=None` without `Secure`, a lifetime past
    /// [`MAX_LIFETIME_SECS`] from now, which is shortened) is skipped, a cookie with the same
    /// name, domain and path replaces the older one, and the per-domain and total caps apply.
    /// Text without the version line adds nothing.
    pub fn load(&self, text: &str) -> usize {
        let mut lines = text.lines();
        if lines.next() != Some(SAVE_HEADER) {
            return 0;
        }
        let now = self.now();
        let mut loaded: Vec<Cookie> = lines
            .take(MAX_COOKIES_TOTAL.saturating_mul(2))
            .filter_map(|line| parse_saved(line, now))
            .collect();
        loaded.sort_by_key(|c| c.created);
        let mut added = 0;
        let mut inner = self.lock();
        inner.cookies.retain(|c| !expired(c, now));
        for mut cookie in loaded {
            inner.cookies.retain(|c| {
                !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
            });
            cookie.seq = inner.next_seq;
            inner.next_seq += 1;
            let domain = cookie.domain.clone();
            inner.cookies.push(cookie);
            evict(&mut inner, &domain, |_| true);
            added += 1;
        }
        added
    }
}

/// The first line of a [`CookieJar::save`] text.
const SAVE_HEADER: &str = "lodestone-cookies 1";

/// Percent-encodes `%`, controls, spaces and everything outside ASCII, so a field holds no tab
/// or line break.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_graphic() && b != b'%' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The inverse of [`escape`]; `None` for a bad escape or bytes that are not UTF-8.
fn unescape(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// One cookie line of a [`CookieJar::save`] text, checked; `None` when it is malformed or
/// would not be stored from the network (see [`CookieJar::load`]).
fn parse_saved(line: &str, now: i64) -> Option<Cookie> {
    let f: Vec<&str> = line.split('\t').collect();
    let [
        name,
        value,
        domain,
        host_only,
        path,
        secure,
        http_only,
        same_site,
        expires,
        created,
    ] = f.as_slice()
    else {
        return None;
    };
    let flag = |s: &str| match s {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    };
    let (name, value, domain, path) = (
        unescape(name)?,
        unescape(value)?,
        unescape(domain)?,
        unescape(path)?,
    );
    let (host_only, secure, http_only) = (flag(host_only)?, flag(secure)?, flag(http_only)?);
    let same_site = match *same_site {
        "S" => SameSite::Strict,
        "L" => SameSite::Lax,
        "N" => SameSite::None,
        _ => return None,
    };
    let expires: i64 = expires.parse().ok()?;
    let created: i64 = created.parse().ok()?;
    let control = |s: &str| s.chars().any(|c| c.is_control() && c != '\t');
    let host = Url::parse(&format!("https://{domain}/")).ok()?;
    if name.is_empty()
        || name.len() + value.len() > MAX_COOKIE_BYTES
        || control(&name)
        || control(&value)
        || name.contains(['=', ';'])
        || value.contains(';')
        || domain.is_empty()
        || host.host_str() != Some(domain.as_str())
        || (!host_only && is_public_suffix(&domain))
        || !path.starts_with('/')
        || path.len() > MAX_COOKIE_BYTES
        || control(&path)
        || expires <= now
        || created > now
        || (same_site == SameSite::None && !secure)
    {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if (lower.starts_with("__secure-") && !secure)
        || (lower.starts_with("__host-") && !(secure && host_only && path == "/"))
    {
        return None;
    }
    Some(Cookie {
        name,
        value,
        domain,
        host_only,
        path,
        secure,
        http_only,
        same_site,
        expires: Some(expires.min(now.saturating_add(MAX_LIFETIME_SECS))),
        created,
        seq: 0,
    })
}

/// Enforces the caps after a cookie for `domain` was added: evicts the oldest (lowest
/// creation sequence) of `domain` while it has more than [`MAX_COOKIES_PER_DOMAIN`], then the
/// oldest overall while there are more than [`MAX_COOKIES_TOTAL`]. Only cookies `evictable`
/// accepts are evicted.
fn evict(inner: &mut Inner, domain: &str, evictable: impl Fn(&Cookie) -> bool) {
    while inner.cookies.iter().filter(|c| c.domain == domain).count() > MAX_COOKIES_PER_DOMAIN {
        let oldest = inner
            .cookies
            .iter()
            .enumerate()
            .filter(|(_, c)| c.domain == domain && evictable(c))
            .min_by_key(|(_, c)| c.seq)
            .map(|(i, _)| i);
        match oldest {
            Some(i) => inner.cookies.remove(i),
            None => break,
        };
    }
    while inner.cookies.len() > MAX_COOKIES_TOTAL {
        let oldest = inner
            .cookies
            .iter()
            .enumerate()
            .filter(|(_, c)| evictable(c))
            .min_by_key(|(_, c)| c.seq)
            .map(|(i, _)| i);
        match oldest {
            Some(i) => inner.cookies.remove(i),
            None => break,
        };
    }
}

fn expired(c: &Cookie, now: i64) -> bool {
    c.expires.is_some_and(|t| t <= now)
}

/// The lower-case host of `url` (IPv6 without brackets) and whether it is an IP address.
fn host_of(url: &Url) -> Option<(String, bool)> {
    match url.host()? {
        Host::Domain(d) => Some((d.to_ascii_lowercase(), false)),
        Host::Ipv4(a) => Some((a.to_string(), true)),
        Host::Ipv6(a) => Some((a.to_string(), true)),
    }
}

/// RFC 6265 5.1.3 (for non-IP hosts): equal, or `host` ends with `.domain`.
fn domain_match(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

/// Whether anyone can register names right under `domain` (lower case, in ASCII): then no site
/// may set a cookie for all of it.
fn is_public_suffix(domain: &str) -> bool {
    // A host can be written with a dot at the end; it means the same domain.
    let domain = domain.strip_suffix('.').unwrap_or(domain).as_bytes();
    psl::suffix(domain).is_some_and(|s| s.as_bytes().len() == domain.len())
}

/// RFC 6265 5.1.4.
fn path_match(request_path: &str, cookie_path: &str) -> bool {
    request_path == cookie_path
        || (request_path.starts_with(cookie_path)
            && (cookie_path.ends_with('/')
                || request_path.as_bytes().get(cookie_path.len()) == Some(&b'/')))
}

/// RFC 6265 5.1.4 default-path.
fn default_path(url: &Url) -> String {
    let path = url.path();
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => path[..i].to_string(),
    }
}

struct Parsed {
    name: String,
    value: String,
    domain: Option<String>,
    path: Option<String>,
    expires: Option<i64>,
    max_age: Option<i64>,
    secure: bool,
    http_only: bool,
    same_site: SameSite,
}

fn is_ws(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn has_ctl(s: &str) -> bool {
    s.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
}

fn parse_set_cookie(line: &str) -> Option<Parsed> {
    if line.len() > MAX_COOKIE_BYTES || has_ctl(line) {
        return None;
    }
    let mut parts = line.split(';');
    let pair = parts.next()?;
    let (name, value) = pair.split_once('=')?;
    let name = name.trim_matches(is_ws);
    let value = value.trim_matches(is_ws);
    if name.is_empty() {
        return None;
    }
    let mut p = Parsed {
        name: name.to_string(),
        value: value.to_string(),
        domain: None,
        path: None,
        expires: None,
        max_age: None,
        secure: false,
        http_only: false,
        same_site: SameSite::Lax,
    };
    for attr in parts {
        let (key, val) = match attr.split_once('=') {
            Some((k, v)) => (k.trim_matches(is_ws), v.trim_matches(is_ws)),
            None => (attr.trim_matches(is_ws), ""),
        };
        match key.to_ascii_lowercase().as_str() {
            "expires" => {
                if let Some(t) = parse_cookie_date(val) {
                    p.expires = Some(t);
                }
            }
            "max-age" => {
                let digits = val.strip_prefix('-').unwrap_or(val);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    p.max_age = Some(val.parse::<i64>().unwrap_or(if val.starts_with('-') {
                        i64::MIN
                    } else {
                        i64::MAX
                    }));
                }
            }
            "domain" => {
                let d = val.strip_prefix('.').unwrap_or(val).to_ascii_lowercase();
                if !d.is_empty() {
                    p.domain = Some(d);
                }
            }
            "path" => {
                p.path = val.starts_with('/').then(|| val.to_string());
            }
            "secure" => p.secure = true,
            "httponly" => p.http_only = true,
            "samesite" => {
                p.same_site = match val.to_ascii_lowercase().as_str() {
                    "strict" => SameSite::Strict,
                    "none" => SameSite::None,
                    _ => SameSite::Lax,
                }
            }
            _ => {}
        }
    }
    Some(p)
}

fn is_date_delimiter(c: char) -> bool {
    matches!(c, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~')
}

/// Up to `max` (at least `min`) leading digits of `s` as a number, and the rest.
fn leading_digits(s: &str, min: usize, max: usize) -> Option<(u32, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    if n < min || n > max {
        return None;
    }
    Some((s[..n].parse().ok()?, &s[n..]))
}

fn date_time_token(tok: &str) -> Option<(u32, u32, u32)> {
    let (h, r) = leading_digits(tok, 1, 2)?;
    let r = r.strip_prefix(':')?;
    let (m, r) = leading_digits(r, 1, 2)?;
    let r = r.strip_prefix(':')?;
    let (s, r) = leading_digits(r, 1, 2)?;
    (!r.starts_with(|c: char| c.is_ascii_digit())).then_some((h, m, s))
}

fn date_month_token(tok: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let head = tok.get(..3)?;
    MONTHS
        .iter()
        .position(|m| m.eq_ignore_ascii_case(head))
        .map(|i| i as u32 + 1)
}

/// RFC 6265 5.1.1 cookie-date, lenient. Unix seconds.
pub fn parse_cookie_date(s: &str) -> Option<i64> {
    let (mut time, mut dom, mut month, mut year) = (None, None, None, None);
    for tok in s.split(is_date_delimiter).filter(|t| !t.is_empty()) {
        if time.is_none()
            && let Some(t) = date_time_token(tok)
        {
            time = Some(t);
        } else if dom.is_none()
            && let Some((d, r)) = leading_digits(tok, 1, 2)
            && !r.starts_with(|c: char| c.is_ascii_digit())
        {
            dom = Some(d);
        } else if month.is_none()
            && let Some(m) = date_month_token(tok)
        {
            month = Some(m);
        } else if year.is_none()
            && let Some((y, r)) = leading_digits(tok, 2, 4)
            && !r.starts_with(|c: char| c.is_ascii_digit())
        {
            year = Some(y);
        }
    }
    let ((h, mi, sec), dom, month, mut year) = (time?, dom?, month?, year?);
    if (70..=99).contains(&year) {
        year += 1900;
    } else if year <= 69 {
        year += 2000;
    }
    if !(1..=31).contains(&dom) || year < 1601 || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    let days = days_from_civil(i64::from(year), i64::from(month), i64::from(dom));
    Some(days * 86400 + i64::from(h) * 3600 + i64::from(mi) * 60 + i64::from(sec))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering};

    const T0: i64 = 1_700_000_000;

    #[test]
    fn script_cannot_read_create_replace_expire_or_evict_httponly() {
        let jar = CookieJar::new();
        let url = u("https://a.test/p");
        jar.store_response(&url, &["session=secret; HttpOnly; Secure", "theme=dark"]);
        assert_eq!(jar.document_cookie(&url), "theme=dark");
        for bad in [
            "session=fake",
            "session=; Max-Age=0",
            "new=1; HttpOnly",
            "__Http-name=1; Secure",
            "__Host-Http-name=1; Secure; Path=/",
        ] {
            jar.set_document_cookie(&url, bad);
        }
        assert_eq!(jar.document_cookie(&url), "theme=dark");
        assert_eq!(
            jar.cookie_header(&url, SiteContext::SameSite).as_deref(),
            Some("session=secret; theme=dark")
        );
        for i in 0..MAX_COOKIES_PER_DOMAIN + 1 {
            jar.set_document_cookie(&url, &format!("c{i}=x"));
        }
        assert_eq!(jar.len(), MAX_COOKIES_PER_DOMAIN);
        assert!(
            jar.list()
                .iter()
                .any(|c| c.http_only && c.name == "session" && c.value == "secret")
        );
    }

    #[test]
    fn script_cookies_share_path_secure_expiry_and_domain_matching_with_http() {
        let (jar, now) = jar();
        let url = u("https://a.test/dir/p");
        jar.set_document_cookie(&url, "p=1; Secure; Max-Age=10");
        jar.set_document_cookie(&url, "other=1; Domain=b.test");
        jar.set_document_cookie(&url, "l=2; Path=/");
        assert_eq!(jar.document_cookie(&url), "p=1; l=2");
        assert_eq!(jar.document_cookie(&u("http://a.test/dir/p")), "l=2");
        assert_eq!(jar.document_cookie(&u("https://a.test/else")), "l=2");
        jar.set_document_cookie(&url, "l=; Path=/; Max-Age=0");
        assert_eq!(jar.document_cookie(&url), "p=1");
        now.fetch_add(10, Ordering::SeqCst);
        assert_eq!(jar.document_cookie(&url), "");
    }

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn jar() -> (CookieJar, Arc<AtomicI64>) {
        let now = Arc::new(AtomicI64::new(T0));
        let n = now.clone();
        (CookieJar::with_clock(move || n.load(Ordering::SeqCst)), now)
    }

    fn header(j: &CookieJar, url: &str) -> Option<String> {
        j.cookie_header(&u(url), SiteContext::SameSite)
    }

    #[test]
    fn saved_persistent_cookies_load_into_a_new_jar_and_session_cookies_do_not() {
        let (jar, now) = jar();
        let url = u("https://a.test/dir/p");
        jar.store_response(
            &url,
            &[
                "keep=1 2%\u{e9}; Max-Age=100; Path=/; Secure; HttpOnly; SameSite=Strict",
                "session=s",
                "__Host-id=7; Secure; Path=/; Max-Age=50",
            ],
        );
        jar.store_response(
            &u("https://www.a.test/"),
            &["dom=x; Max-Age=100; Domain=a.test; Path=/"],
        );
        let text = jar.save();
        assert!(text.starts_with("lodestone-cookies 1\n"));
        assert!(!text.contains("session"));
        now.fetch_add(10, Ordering::SeqCst);
        let (fresh, later) = jar_at(T0 + 10);
        assert_eq!(fresh.load(&text), 3);
        let mut a = jar.list();
        a.retain(|c| c.expires.is_some());
        let b = fresh.list();
        assert_eq!(b.len(), 3);
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(
                (&x.name, &x.value, &x.domain, x.host_only, &x.path),
                (&y.name, &y.value, &y.domain, y.host_only, &y.path)
            );
            assert_eq!(
                (x.secure, x.http_only, x.same_site, x.expires, x.created),
                (y.secure, y.http_only, y.same_site, y.expires, y.created)
            );
        }
        assert_eq!(
            header(&fresh, "https://sub.a.test/").as_deref(),
            Some("dom=x")
        );
        assert_eq!(
            header(&fresh, "https://a.test/").as_deref(),
            Some("keep=1 2%\u{e9}; __Host-id=7; dom=x")
        );
        // What expired in the meantime does not come back.
        later.store(T0 + 60, Ordering::SeqCst);
        let (third, _) = jar_at(T0 + 60);
        assert_eq!(third.load(&fresh.save()), 2);
    }

    #[test]
    fn a_saved_text_is_checked_like_set_cookie() {
        let (jar, _) = jar_at(T0);
        let line = |fields: [&str; 10]| fields.join("\t");
        let good = [
            "n",
            "v",
            "a.test",
            "1",
            "/",
            "1",
            "0",
            "L",
            "1700000100",
            "1699999000",
        ];
        let mut text = String::from("lodestone-cookies 1\n");
        text += &line(good);
        text.push('\n');
        for (i, bad) in [
            (0, ""),
            (0, "a=b"),
            (1, "x;y"),
            (1, "%0A"),
            (1, "%zz"),
            (2, ""),
            (2, "a.test/x"),
            (2, "A.TEST"),
            (3, "2"),
            (4, "p"),
            (7, "X"),
            (8, "1700000000"),
            (8, "soon"),
            (9, "1700000001"),
        ] {
            let mut f = good;
            f[i] = bad;
            text += &line(f);
            text.push('\n');
        }
        // SameSite=None needs Secure; the prefixes keep their rules.
        let mut f = good;
        f[5] = "0";
        f[7] = "N";
        text += &line(f);
        text.push('\n');
        let mut f = good;
        f[0] = "__Host-x";
        f[4] = "/p";
        text += &line(f);
        text.push('\n');
        text += "too\tfew\tfields\n";
        assert_eq!(jar.load(&text), 1);
        assert_eq!(header(&jar, "https://a.test/").as_deref(), Some("n=v"));
        // Without the version line nothing loads; a lifetime is cut to the cap.
        assert_eq!(jar.load(&line(good)), 0);
        let mut f = good;
        f[0] = "long";
        let far = (T0 + 10 * MAX_LIFETIME_SECS).to_string();
        f[8] = &far;
        assert_eq!(jar.load(&format!("lodestone-cookies 1\n{}", line(f))), 1);
        let long = jar.list().into_iter().find(|c| c.name == "long").unwrap();
        assert_eq!(long.expires, Some(T0 + MAX_LIFETIME_SECS));
    }

    #[test]
    fn loading_keeps_the_caps_and_the_newest_of_a_name() {
        let (jar, _) = jar_at(T0);
        let mut text = String::from("lodestone-cookies 1\n");
        for i in 0..MAX_COOKIES_PER_DOMAIN + 5 {
            let created = (T0 - 1000 + i as i64).to_string();
            text += &[
                &format!("c{i}"),
                "v",
                "a.test",
                "1",
                "/",
                "1",
                "0",
                "L",
                "1700000100",
                &created,
            ]
            .join("\t");
            text.push('\n');
        }
        for (value, created) in [("old", "1699990000"), ("new", "1699990001")] {
            text += &[
                "same",
                value,
                "b.test",
                "1",
                "/",
                "1",
                "0",
                "L",
                "1700000100",
                created,
            ]
            .join("\t");
            text.push('\n');
        }
        jar.load(&text);
        let list = jar.list();
        assert_eq!(
            list.iter().filter(|c| c.domain == "a.test").count(),
            MAX_COOKIES_PER_DOMAIN
        );
        assert!(!list.iter().any(|c| c.name == "c0"));
        assert_eq!(header(&jar, "https://b.test/").as_deref(), Some("same=new"));
    }

    fn jar_at(t: i64) -> (CookieJar, Arc<AtomicI64>) {
        let now = Arc::new(AtomicI64::new(t));
        let n = now.clone();
        (CookieJar::with_clock(move || n.load(Ordering::SeqCst)), now)
    }

    #[test]
    fn dates_in_lenient_formats() {
        let want = 784_111_777; // Sun, 06 Nov 1994 08:49:37 GMT
        for s in [
            "Sun, 06 Nov 1994 08:49:37 GMT",
            "Sunday, 06-Nov-94 08:49:37 GMT",
            "Sun Nov  6 08:49:37 1994",
            "6 nov 1994 8:49:37",
            "Sun, 06 Nov 94 08:49:37 +0000",
        ] {
            assert_eq!(parse_cookie_date(s), Some(want), "{s}");
        }
        assert_eq!(parse_cookie_date("1 Jan 70 00:00:00"), Some(0));
        assert_eq!(
            parse_cookie_date("1 Jan 69 00:00:00"),
            Some(days_from_civil(2069, 1, 1) * 86400)
        );
        for bad in [
            "",
            "garbage",
            "32 Nov 1994 08:49:37",
            "06 Nov 1600 08:49:37",
            "06 Nov 1994 24:00:00",
            "06 Nov 1994 08:60:37",
            "06 Nov 1994",
            "06 Nov 08:49:37",
            "06 Foo 1994 08:49:37",
        ] {
            assert_eq!(parse_cookie_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn basic_set_and_send() {
        let (j, _) = jar();
        j.store_response(&u("http://a.test/x/y"), &["a=1", "b=2; Path=/"]);
        assert_eq!(header(&j, "http://a.test/x/y").as_deref(), Some("a=1; b=2"));
        // `a` has the default path /x, `b` has /: longer path first.
        assert_eq!(header(&j, "http://a.test/x/z").as_deref(), Some("a=1; b=2"));
        assert_eq!(header(&j, "http://a.test/other").as_deref(), Some("b=2"));
        assert_eq!(header(&j, "http://b.test/"), None);
        assert_eq!(j.list().len(), 2);
        j.clear();
        assert!(j.is_empty());
    }

    #[test]
    fn longer_paths_first_then_earlier_creation() {
        let (j, _) = jar();
        j.store_response(
            &u("http://a.test/a/b/c"),
            &[
                "r=1; Path=/",
                "s=2; Path=/a",
                "t=3; Path=/",
                "u=4; Path=/a/b",
            ],
        );
        assert_eq!(
            header(&j, "http://a.test/a/b/c").as_deref(),
            Some("u=4; s=2; r=1; t=3")
        );
    }

    #[test]
    fn replacing_keeps_creation_order_and_updates_value() {
        let (j, _) = jar();
        j.store_response(&u("http://a.test/"), &["a=1", "b=2"]);
        j.store_response(&u("http://a.test/"), &["a=3"]);
        assert_eq!(header(&j, "http://a.test/").as_deref(), Some("a=3; b=2"));
    }

    #[test]
    fn invalid_cookies_are_rejected() {
        let (j, _) = jar();
        let url = u("http://a.test/");
        j.store_response(
            &url,
            &[
                "novalue",
                "=x",
                "",
                "  ; a=b",
                "a\u{1}b=c",
                &format!("big={}", "x".repeat(4096)),
            ],
        );
        assert!(j.is_empty());
        // Exactly at the cap is accepted (name + value + attributes = 4096 bytes).
        let line = format!("k={}", "x".repeat(MAX_COOKIE_BYTES - 2));
        assert_eq!(line.len(), MAX_COOKIE_BYTES);
        j.store_response(&url, &[line]);
        assert_eq!(j.len(), 1);
        // Non-http(s) URLs never store.
        j.clear();
        j.store_response(&u("file:///x"), &["a=1"]);
        j.store_response(&u("data:text/plain,x"), &["a=1"]);
        assert!(j.is_empty());
    }

    #[test]
    fn invalid_attributes_are_ignored() {
        let (j, _) = jar();
        j.store_response(
            &u("http://a.test/p/q"),
            &[
                "a=1; Expires=nonsense; Max-Age=abc; Path=relative; Bogus=1; Domain=; SameSite=weird",
            ],
        );
        let c = &j.list()[0];
        assert_eq!(c.path, "/p");
        assert_eq!(c.expires, None);
        assert_eq!(c.same_site, SameSite::Lax);
        assert!(c.host_only);
        assert_eq!(c.domain, "a.test");
    }

    #[test]
    fn default_path_rules() {
        let (j, _) = jar();
        j.store_response(&u("http://a.test/"), &["a=1"]);
        j.store_response(&u("http://a.test/file"), &["b=1"]);
        j.store_response(&u("http://a.test/d/e/f"), &["c=1"]);
        let paths: Vec<_> = j.list().iter().map(|c| c.path.clone()).collect();
        assert_eq!(paths, ["/", "/", "/d/e"]);
    }

    #[test]
    fn path_matching() {
        assert!(path_match("/a", "/a"));
        assert!(path_match("/a/b", "/a"));
        assert!(path_match("/a/b", "/a/"));
        assert!(!path_match("/ab", "/a"));
        assert!(!path_match("/", "/a"));
        assert!(path_match("/x", "/"));
    }

    #[test]
    fn domain_matching_and_attribute() {
        assert!(domain_match("a.example.com", "example.com"));
        assert!(domain_match("example.com", "example.com"));
        assert!(!domain_match("badexample.com", "example.com"));
        assert!(!domain_match("example.com", "a.example.com"));

        let (j, _) = jar();
        j.store_response(&u("http://www.example.com/"), &["d=1; Domain=.Example.COM"]);
        let c = &j.list()[0];
        assert_eq!((c.domain.as_str(), c.host_only), ("example.com", false));
        assert_eq!(
            header(&j, "http://api.example.com/").as_deref(),
            Some("d=1")
        );
        assert_eq!(header(&j, "http://example.com/").as_deref(), Some("d=1"));
        assert_eq!(header(&j, "http://badexample.com/"), None);
        // A domain that does not match the host is rejected, a sibling cannot be set.
        j.clear();
        j.store_response(&u("http://a.example.com/"), &["x=1; Domain=b.example.com"]);
        j.store_response(&u("http://example.com/"), &["x=1; Domain=a.example.com"]);
        assert!(j.is_empty());
    }

    #[test]
    fn host_only_cookies_do_not_go_to_subdomains() {
        let (j, _) = jar();
        j.store_response(
            &u("http://example.com/"),
            &["h=1", "g=2; Domain=example.com"],
        );
        // Domain equal to the host is stored host-only.
        assert!(j.list().iter().all(|c| c.host_only));
        assert_eq!(header(&j, "http://sub.example.com/"), None);
    }

    #[test]
    fn no_cookie_for_a_whole_public_suffix() {
        let (j, _) = jar();
        for (url, line) in [
            ("http://foo.co.uk/", "a=1; Domain=co.uk"),
            ("http://foo.com.au/", "a=1; Domain=.com.au"),
            ("http://me.github.io/", "a=1; Domain=github.io"),
            ("http://a.com.sg/", "a=1; Domain=com.sg"),
            ("http://a.com.sg./", "a=1; Domain=com.sg."),
            // `*.ck` with the exception `!www.ck`, and names in other scripts.
            ("http://a.b.ck/", "a=1; Domain=b.ck"),
            ("http://a.公司.cn/", "a=1; Domain=xn--55qx5d.cn"),
            ("http://a.s3.amazonaws.com/", "a=1; Domain=s3.amazonaws.com"),
            ("http://foo.com/", "a=1; Domain=com"),
            ("http://localhost/", "a=1; Domain=other"),
            ("http://127.0.0.1/", "a=1; Domain=0.0.1"),
        ] {
            j.store_response(&u(url), &[line]);
        }
        assert!(j.is_empty(), "{:?}", j.list());
        // A registrable domain below a listed suffix is fine; the host itself is host-only.
        j.store_response(&u("http://a.www.ck/"), &["b=1; Domain=www.ck"]);
        assert_eq!(header(&j, "http://www.ck/").as_deref(), Some("b=1"));
        j.store_response(&u("http://www.foo.co.uk/"), &["a=1; Domain=foo.co.uk"]);
        j.store_response(&u("http://localhost/"), &["b=1; Domain=localhost"]);
        j.store_response(&u("http://127.0.0.1/"), &["c=1; Domain=127.0.0.1"]);
        j.store_response(&u("http://[::1]/"), &["d=1"]);
        assert_eq!(j.len(), 5);
        // Nor is one read back that an earlier version took.
        let saved = "lodestone-cookies 1\na\t1\tcom.sg\t0\t/\t0\t0\tL\t99999999999\t1\n";
        assert_eq!(j.load(saved), 0);
        assert_eq!(j.load(&saved.replace("com.sg", "a.com.sg")), 1);
        assert_eq!(header(&j, "http://[::1]/").as_deref(), Some("d=1"));
        assert_eq!(header(&j, "http://x.foo.co.uk/").as_deref(), Some("a=1"));
    }

    #[test]
    fn secure_cookies_are_not_sent_over_http_nor_overwritten_by_it() {
        let (j, _) = jar();
        j.store_response(&u("http://a.test/"), &["a=1; Secure"]);
        assert!(j.is_empty());
        j.store_response(&u("https://a.test/"), &["a=1; Secure", "b=2"]);
        assert_eq!(header(&j, "https://a.test/").as_deref(), Some("a=1; b=2"));
        assert_eq!(header(&j, "http://a.test/").as_deref(), Some("b=2"));
        // An http origin cannot overwrite or delete a Secure cookie.
        j.store_response(&u("http://a.test/"), &["a=evil", "a=x; Max-Age=0"]);
        assert_eq!(header(&j, "https://a.test/").as_deref(), Some("a=1; b=2"));
        // ... but can overwrite a non-secure one.
        j.store_response(&u("http://a.test/"), &["b=3"]);
        assert_eq!(header(&j, "https://a.test/").as_deref(), Some("a=1; b=3"));
    }

    #[test]
    fn insecure_subdomain_cannot_shadow_a_secure_domain_cookie() {
        let (j, _) = jar();
        j.store_response(
            &u("https://example.com/"),
            &["s=1; Secure; Domain=example.com"],
        );
        j.store_response(&u("http://sub.example.com/"), &["s=evil"]);
        assert_eq!(j.len(), 1);
    }

    #[test]
    fn prefix_rules() {
        let (j, _) = jar();
        j.store_response(
            &u("https://a.test/"),
            &[
                "__Secure-a=1",
                "__Host-b=1; Secure",
                "__Host-c=1; Secure; Path=/; Domain=a.test",
                "__host-d=1; Secure; Path=/p",
                "__Secure-e=1; Secure",
                "__Host-f=1; Secure; Path=/",
            ],
        );
        let names: Vec<_> = j.list().iter().map(|c| c.name.clone()).collect();
        assert_eq!(names, ["__Secure-e", "__Host-f"]);
        j.clear();
        j.store_response(
            &u("http://a.test/"),
            &["__Secure-x=1; Secure", "__Host-y=1; Path=/"],
        );
        assert!(j.is_empty());
    }

    #[test]
    fn samesite_none_needs_secure_and_strict_is_withheld_on_cross_site_navigation() {
        let (j, _) = jar();
        j.store_response(&u("http://a.test/"), &["n=1; SameSite=None"]);
        assert!(j.is_empty());
        j.store_response(
            &u("https://a.test/"),
            &[
                "n=1; SameSite=None; Secure",
                "s=2; SameSite=Strict",
                "l=3; SameSite=Lax",
                "d=4",
            ],
        );
        let url = u("https://a.test/");
        assert_eq!(
            j.cookie_header(&url, SiteContext::SameSite).as_deref(),
            Some("n=1; s=2; l=3; d=4")
        );
        assert_eq!(
            j.cookie_header(&url, SiteContext::CrossSiteNavigation)
                .as_deref(),
            Some("n=1; l=3; d=4")
        );
        // A cross-site POST navigation: only SameSite=None.
        assert_eq!(
            j.cookie_header(&url, SiteContext::CrossSiteUnsafeNavigation)
                .as_deref(),
            Some("n=1")
        );
        // Third-party: nothing, not even SameSite=None.
        assert_eq!(j.cookie_header(&url, SiteContext::CrossSite), None);
    }

    #[test]
    fn expiry_max_age_and_precedence() {
        let (j, now) = jar();
        let url = u("http://a.test/");
        let date = "Tue, 14 Nov 2023 22:13:30 GMT"; // T0 + 10 s
        assert_eq!(parse_cookie_date(date), Some(T0 + 10));
        j.store_response(
            &url,
            &[
                &format!("e=1; Expires={date}"),
                "m=2; Max-Age=100",
                // Max-Age wins over a past Expires.
                "w=3; Max-Age=50; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
                // ... and over a nearer future one.
                &format!("v=4; Max-Age=5000; Expires={date}"),
                "s=5",
            ],
        );
        assert_eq!(j.len(), 5);
        now.store(T0 + 7, Ordering::SeqCst);
        assert_eq!(
            header(&j, "http://a.test/").as_deref(),
            Some("e=1; m=2; w=3; v=4; s=5")
        );
        now.store(T0 + 20, Ordering::SeqCst);
        assert_eq!(
            header(&j, "http://a.test/").as_deref(),
            Some("m=2; w=3; v=4; s=5")
        );
        now.store(T0 + 75, Ordering::SeqCst);
        assert_eq!(
            header(&j, "http://a.test/").as_deref(),
            Some("m=2; v=4; s=5")
        );
        now.store(T0 + 1000, Ordering::SeqCst);
        assert_eq!(header(&j, "http://a.test/").as_deref(), Some("v=4; s=5"));
        // Max-Age=0 and negative delete; a past Expires deletes too.
        j.store_response(&url, &["s=x; Max-Age=0", "v=x; Max-Age=-1"]);
        assert!(j.is_empty());
        j.store_response(
            &url,
            &[
                "a=1",
                "b=1",
                "a=; Max-Age=-5",
                "b=; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            ],
        );
        assert!(j.is_empty());
    }

    #[test]
    fn lifetime_is_capped() {
        let (j, _) = jar();
        j.store_response(
            &u("http://a.test/"),
            &[
                "a=1; Max-Age=99999999999999999999999",
                "b=1; Expires=Fri, 31 Dec 9999 23:59:59 GMT",
            ],
        );
        assert_eq!(j.len(), 2);
        for c in j.list() {
            assert_eq!(c.expires, Some(T0 + MAX_LIFETIME_SECS));
        }
    }

    #[test]
    fn per_domain_cap_evicts_the_oldest() {
        let (j, _) = jar();
        let url = u("http://a.test/");
        for i in 0..MAX_COOKIES_PER_DOMAIN + 5 {
            j.store_response(&url, &[format!("c{i}=1")]);
        }
        j.store_response(&u("http://other.test/"), &["o=1"]);
        let list = j.list();
        assert_eq!(list.iter().filter(|c| c.domain == "a.test").count(), 50);
        assert!(list.iter().all(|c| c.name != "c4"));
        assert!(list.iter().any(|c| c.name == "c5"));
        assert!(list.iter().any(|c| c.name == "o"));
    }

    #[test]
    fn total_cap_evicts_the_oldest() {
        let (j, _) = jar();
        let per = MAX_COOKIES_PER_DOMAIN;
        let hosts = MAX_COOKIES_TOTAL / per + 2;
        for h in 0..hosts {
            let url = u(&format!("http://h{h}.test/"));
            for i in 0..per {
                j.store_response(&url, &[format!("c{i}=1")]);
            }
        }
        assert_eq!(j.len(), MAX_COOKIES_TOTAL);
        let list = j.list();
        assert!(list.iter().all(|c| c.domain != "h0.test"));
        assert!(list.iter().all(|c| c.domain != "h1.test"));
        assert!(list.iter().any(|c| c.domain == "h2.test"));
        assert!(
            list.iter()
                .any(|c| c.domain == format!("h{}.test", hosts - 1))
        );
    }

    #[test]
    fn set_cookie_headers_per_response_are_capped() {
        let (j, _) = jar();
        let lines: Vec<String> = (0..100).map(|i| format!("c{i}=1")).collect();
        j.store_response(&u("http://a.test/"), &lines);
        // 64 are looked at; the per-domain cap then keeps the newest 50 of them (c14..c63).
        let names: Vec<_> = j.list().iter().map(|c| c.name.clone()).collect();
        assert_eq!(names.len(), MAX_COOKIES_PER_DOMAIN);
        assert_eq!(names.first().map(String::as_str), Some("c14"));
        assert_eq!(names.last().map(String::as_str), Some("c63"));
    }

    #[test]
    fn cookie_header_is_capped() {
        let (j, _) = jar();
        let url = u("http://a.test/");
        for i in 0..MAX_COOKIES_PER_DOMAIN {
            j.store_response(&url, &[format!("c{i:02}={}", "x".repeat(1000))]);
        }
        let h = header(&j, "http://a.test/").unwrap();
        assert!(h.len() <= MAX_COOKIE_HEADER_BYTES);
        assert!(h.starts_with("c00="));
        assert!(h.split("; ").count() < MAX_COOKIES_PER_DOMAIN);
    }

    #[test]
    fn clones_share_the_jar() {
        let (j, _) = jar();
        let k = j.clone();
        k.store_response(&u("http://a.test/"), &["a=1"]);
        assert_eq!(j.len(), 1);
        j.clear();
        assert!(k.is_empty());
    }

    #[test]
    fn site_context_rules() {
        use crate::Origin;
        let mut r = FetchRequest::new(u("http://a.test/i.png"), Destination::Image);
        // No context: treated as a top-level navigation.
        assert_eq!(site_context(&r), SiteContext::SameSite);
        r.top_level_url = Some(u("http://a.test/page"));
        assert_eq!(site_context(&r), SiteContext::SameSite);
        r.top_level_url = Some(u("http://b.test/page"));
        assert_eq!(site_context(&r), SiteContext::CrossSite);
        // Subdomains and schemes are different sites here (no public suffix list).
        r.top_level_url = Some(u("http://www.a.test/page"));
        assert_eq!(site_context(&r), SiteContext::CrossSite);
        r.top_level_url = Some(u("https://a.test/page"));
        assert_eq!(site_context(&r), SiteContext::CrossSite);
        // The initiator is the fallback.
        r.top_level_url = None;
        r.initiator = Some(Origin::of(&u("http://a.test/")));
        assert_eq!(site_context(&r), SiteContext::SameSite);
        r.initiator = Some(Origin::opaque());
        assert_eq!(site_context(&r), SiteContext::CrossSite);
        // Documents are top-level navigations.
        let mut d = FetchRequest::new(u("http://a.test/"), Destination::Document);
        d.top_level_url = Some(u("http://b.test/"));
        assert_eq!(site_context(&d), SiteContext::SameSite);
        d.initiator = Some(Origin::of(&u("http://b.test/")));
        assert_eq!(site_context(&d), SiteContext::CrossSiteNavigation);
        d.initiator = Some(Origin::of(&u("http://a.test/x")));
        assert_eq!(site_context(&d), SiteContext::SameSite);
        // A cross-site (or opaque) form POST navigation withholds Lax cookies too.
        let mut p = FetchRequest::post(u("http://a.test/"), Destination::Document, vec![], "x/y");
        p.initiator = Some(Origin::of(&u("http://b.test/")));
        assert_eq!(site_context(&p), SiteContext::CrossSiteUnsafeNavigation);
        p.initiator = Some(Origin::opaque());
        assert_eq!(site_context(&p), SiteContext::CrossSiteUnsafeNavigation);
        p.initiator = Some(Origin::of(&u("http://a.test/x")));
        assert_eq!(site_context(&p), SiteContext::SameSite);
        // A frame navigation or POST judged by its initiator as well as the top-level site.
        for post in [false, true] {
            let mut f = if post {
                FetchRequest::post(u("http://a.test/r"), Destination::Frame, vec![], "x/y")
            } else {
                FetchRequest::new(u("http://a.test/r"), Destination::Frame)
            };
            f.top_level_url = Some(u("http://a.test/page"));
            f.initiator = Some(Origin::of(&u("http://a.test/page")));
            assert_eq!(site_context(&f), SiteContext::SameSite);
            f.initiator = Some(Origin::of(&u("http://b.test/frame")));
            assert_eq!(site_context(&f), SiteContext::CrossSite);
            f.initiator = Some(Origin::opaque());
            assert_eq!(site_context(&f), SiteContext::CrossSite);
        }
        // A same-site fetch POST from a cross-site frame: no cookies either.
        let mut x = FetchRequest::post(u("http://a.test/api"), Destination::Connect, vec![], "x/y");
        x.top_level_url = Some(u("http://a.test/page"));
        x.initiator = Some(Origin::of(&u("http://b.test/")));
        assert_eq!(site_context(&x), SiteContext::CrossSite);
    }
}
