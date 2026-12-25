//! Content Security Policy Level 3, the subset that applies to what Lodestone loads: the
//! `Content-Security-Policy` header and `<meta http-equiv>` parsers and the source-list
//! matching for stylesheets, images, fonts and `<iframe>` documents, plus the inline-style checks.
//!
//! Classic elements use [`Csp::allows_script_url`] with nonce and integrity metadata or
//! [`Csp::allows_inline_script_with`] with a digest callback. The host checks SRI against
//! the response bytes. Handler attributes and dynamic compilation have separate checks.
//!
//! `frame-ancestors` is parsed for header policies only ([`Csp::allows_ancestors`]; a `<meta>`
//! policy never carries one, CSP 3 §3.3). It is kept apart from the load checks, so a policy that
//! only has it is [empty](Csp::is_empty) for them.
//!
//! Form submissions and redirects use `form-action` ([`Csp::allows_form_action`]).
//! Directives: `default-src`, `style-src`, `style-src-elem`, `style-src-attr`, `img-src`,
//! `font-src`, `connect-src`, `frame-src`, `child-src` with the fallback chains of the spec (`style-src-elem` ->
//! `style-src` -> `default-src`, and so on; `frame-src` -> `child-src` -> `default-src`); a directive missing from a chain allows. Source expressions:
//! `'none'` (an empty list), `'self'`, scheme sources (`https:`), host sources (optional scheme,
//! `*.` wildcard, `*` or numeric port, path) and `*`; `'unsafe-inline'` and `'nonce-...'` for
//! inline `<style>` elements and `style` attributes. Hash sources (`'sha256-...'`) match a
//! `<style>` element by the digests of its text ([`InlineStyle::Element`]), and with one present
//! `'unsafe-inline'` does not count for elements. `'unsafe-hashes'` for `style` attributes is not
//! supported: they stay refused. `upgrade-insecure-requests` is recognised ([`Csp::upgrade_insecure_requests`]); the
//! engine does not rewrite URLs for it.
//!
//! Policies come from any number of header values (a value may hold several comma-separated
//! policies); every policy must allow. All sizes are capped ([`MAX_HEADER_BYTES`] and the
//! other `MAX_*` constants); a value or policy over a cap is replaced by a policy that blocks
//! everything the parser knows about (`default-src 'none'`), never by a truncated, weaker one.

use url::Url;

use crate::origin::Origin;
use crate::request::Destination;

/// Longest header or `<meta content>` value that is parsed; a longer one is a block-all policy.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Policies kept per document (headers and meta together); the policy that exceeds it, and
/// every later one, becomes a single block-all policy.
pub const MAX_POLICIES: usize = 16;
/// Directives per policy; a policy with more is a block-all policy.
pub const MAX_DIRECTIVES: usize = 32;
/// Source expressions per directive; a directive with more is `'none'`. Real policies list
/// many hosts (Wikipedia's `script-src` has about 90), so the cap is well above that; a list
/// this long still fits in [`MAX_HEADER_BYTES`].
pub const MAX_SOURCES: usize = 1024;
/// Longest single token (source expression, nonce); a directive containing a longer one is
/// `'none'`.
pub const MAX_TOKEN_BYTES: usize = 1024;
/// Policy names (and keywords) in one `trusted-types` directive; a directive with more allows
/// no policy (`'none'`).
pub const MAX_TRUSTED_TYPES_NAMES: usize = 64;
/// Longest policy name in a `trusted-types` directive; a directive with a longer token allows no
/// policy (`'none'`).
pub const MAX_TRUSTED_TYPES_NAME_BYTES: usize = 256;

/// One source expression.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// `*`
    Star,
    /// `https:`
    Scheme(String),
    /// `'self'`
    SelfOrigin,
    Host(HostSource),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HostSource {
    scheme: Option<String>,
    host: HostPattern,
    port: PortPattern,
    /// Percent-decoded; empty for no path.
    path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HostPattern {
    /// `*`
    Any,
    /// `*.example.com`: the stored suffix is `.example.com`.
    Suffix(String),
    Exact(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PortPattern {
    /// No port: the default port of the URL's scheme.
    Default,
    Any,
    Port(u16),
}

/// Passive metadata for a refused load. An overflow sentinel carries no original
/// policy or sample opt-in. It must still be reported as a refusal.
#[derive(Clone, Default)]
pub struct Refusal {
    pub original_policy: std::sync::Arc<str>,
    pub report_sample: bool,
    /// Observation of a report-only policy, never grounds for blocking.
    pub report_only: bool,
}

impl std::fmt::Debug for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refusal")
            .field("policy_bytes", &self.original_policy.len())
            .field("report_sample", &self.report_sample)
            .finish_non_exhaustive()
    }
}

// Metadata is not a constraint. In particular, re-reading a meta element with
// different whitespace must not consume another slot in retain_constraints.
#[derive(Clone, Debug, Default)]
struct Observation(Refusal);
impl PartialEq for Observation {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl Eq for Observation {}

/// A parsed source list (the value of one directive).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SourceList {
    observation: Observation,
    sources: Vec<Source>,
    unsafe_inline: bool,
    unsafe_eval: bool,
    /// `'wasm-unsafe-eval'`: WebAssembly may be compiled, script text may not.
    wasm_unsafe_eval: bool,
    strict_dynamic: bool,
    nonces: Vec<String>,
    /// A `'sha256-...'`, `'sha384-...'` or `'sha512-...'` token was present.
    hashes: Vec<String>,
}

impl SourceList {
    fn none() -> SourceList {
        SourceList::default()
    }

    fn parse(tokens: &[&str], policy: &std::sync::Arc<str>) -> SourceList {
        if tokens.len() > MAX_SOURCES || tokens.iter().any(|t| t.len() > MAX_TOKEN_BYTES) {
            return SourceList::none();
        }
        let mut list = SourceList::default();
        list.observation.0.original_policy = policy.clone();
        for token in tokens {
            list.add(token);
        }
        list
    }

    fn add(&mut self, token: &str) {
        if token == "*" {
            self.sources.push(Source::Star);
            return;
        }
        if let Some(inner) = token.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
            let lower = inner.to_ascii_lowercase();
            match lower.as_str() {
                "none" => {}
                "report-sample" => self.observation.0.report_sample = true,
                "self" => self.sources.push(Source::SelfOrigin),
                "unsafe-inline" => self.unsafe_inline = true,
                // Script-only or unsupported keywords have no effect on style, image or font
                // loads.
                "unsafe-eval" => self.unsafe_eval = true,
                "wasm-unsafe-eval" => self.wasm_unsafe_eval = true,
                "strict-dynamic" => self.strict_dynamic = true,
                "unsafe-hashes" | "unsafe-allow-redirects" => {}
                _ => {
                    if lower.starts_with("nonce-") {
                        // Case-sensitive value; base64 / base64url characters only.
                        let value = &inner["nonce-".len()..];
                        if is_base64(value) {
                            self.nonces.push(value.to_string());
                        }
                    } else if ["sha256-", "sha384-", "sha512-"]
                        .iter()
                        .any(|p| lower.starts_with(p))
                        && is_base64(&inner[7..])
                    {
                        self.hashes.push(canonical_hash(inner));
                    }
                }
            }
            return;
        }
        if let Some(scheme) = token.strip_suffix(':')
            && is_scheme(scheme)
        {
            self.sources
                .push(Source::Scheme(scheme.to_ascii_lowercase()));
            return;
        }
        if let Some(host) = parse_host_source(token) {
            self.sources.push(Source::Host(host));
        }
        // Anything else is an invalid token and is ignored.
    }

    /// "Does url match source list in origin with redirect count".
    fn matches(&self, url: &Url, document: &Url, redirected: bool) -> bool {
        self.sources
            .iter()
            .any(|s| source_matches(s, url, document, redirected))
    }
}

/// Canonical digest token, without base64 padding. Only the algorithm
/// name is case-insensitive. CSP accepts the URL-safe alphabet as well.
fn canonical_hash(token: &str) -> String {
    let Some((algorithm, value)) = token.split_once('-') else {
        return String::new();
    };
    format!(
        "{}-{}",
        algorithm.to_ascii_lowercase(),
        value
            .trim_end_matches('=')
            .replace('-', "+")
            .replace('_', "/")
    )
}

fn is_base64(s: &str) -> bool {
    let body = s.trim_end_matches('=');
    !body.is_empty()
        && s.len() - body.len() <= 2
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_'))
}

fn is_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn parse_host_source(token: &str) -> Option<HostSource> {
    let (scheme, rest) = match token.split_once("://") {
        Some((s, rest)) => {
            if !is_scheme(s) {
                return None;
            }
            (Some(s.to_ascii_lowercase()), rest)
        }
        None => (None, token),
    };
    if rest.contains(['?', '#']) {
        return None;
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    let host = host.to_ascii_lowercase();
    let host = if host == "*" {
        HostPattern::Any
    } else if let Some(suffix) = host.strip_prefix("*.") {
        if !valid_host(suffix) {
            return None;
        }
        HostPattern::Suffix(format!(".{suffix}"))
    } else {
        if !valid_host(&host) {
            return None;
        }
        HostPattern::Exact(host)
    };
    let port = match port {
        None => PortPattern::Default,
        Some("*") => PortPattern::Any,
        Some(p) if !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) => {
            PortPattern::Port(p.parse().ok()?)
        }
        Some(_) => return None,
    };
    Some(HostSource {
        scheme,
        host,
        port,
        path: percent_decode(path),
    })
}

/// `1*host-char *( "." 1*host-char )`.
fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// The URL's origin as a URL (`https://a.test:8443/`) for `http(s)`; other schemes as they are.
fn origin_of_url(url: &Url) -> Url {
    if matches!(url.scheme(), "http" | "https") {
        let mut o = url.clone();
        let _ = o.set_username("");
        let _ = o.set_password(None);
        o.set_path("/");
        o.set_query(None);
        o.set_fragment(None);
        return o;
    }
    url.clone()
}

/// Scheme-part matching: equal, or an `http` source with an `https` URL (the upgrade).
/// CSP 3 `scheme-part` matching. A WebSocket connection is checked with the `http(s)` URL of its
/// handshake ([`crate::websocket::request_url`]), so `ws:` and `wss:` name those as well.
fn scheme_matches(source: &str, url_scheme: &str) -> bool {
    source == url_scheme
        || matches!(
            (source, url_scheme),
            ("http" | "ws" | "wss", "https") | ("ws", "http" | "wss")
        )
}

fn source_matches(source: &Source, url: &Url, document: &Url, redirected: bool) -> bool {
    match source {
        Source::Star => {
            matches!(url.scheme(), "http" | "https")
                || (url.scheme() == document.scheme() && url.scheme() != "data")
        }
        Source::Scheme(s) => scheme_matches(s, url.scheme()),
        Source::SelfOrigin => self_matches(url, document),
        Source::Host(h) => host_source_matches(h, url, document, redirected),
    }
}

/// `'self'`: the document's origin (an `http` document also admits the `https` URL of the same
/// host). A `file:` document matches `file:` URLs; the origin of `data:` and `about:` documents
/// is opaque and matches nothing.
fn self_matches(url: &Url, document: &Url) -> bool {
    match document.scheme() {
        "http" | "https" => {
            let (Some(a), Some(b)) = (document.host_str(), url.host_str()) else {
                return false;
            };
            if !a.eq_ignore_ascii_case(b) {
                return false;
            }
            let (ap, bp) = (
                document.port_or_known_default(),
                url.port_or_known_default(),
            );
            (document.scheme() == url.scheme() && ap == bp)
                || (document.scheme() == "http"
                    && url.scheme() == "https"
                    && (ap == bp || (ap == Some(80) && bp == Some(443))))
        }
        "file" => url.scheme() == "file",
        _ => false,
    }
}

fn host_source_matches(h: &HostSource, url: &Url, document: &Url, redirected: bool) -> bool {
    // Without a scheme the source takes the document's scheme (with the http -> https upgrade).
    let source_scheme = h.scheme.as_deref().unwrap_or(document.scheme());
    if !scheme_matches(source_scheme, url.scheme()) {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host_ok = match &h.host {
        HostPattern::Any => true,
        HostPattern::Suffix(s) => host.len() > s.len() && host.ends_with(s.as_str()),
        HostPattern::Exact(e) => host == *e,
    };
    if !host_ok {
        return false;
    }
    let url_port = url.port_or_known_default();
    let port_ok = match h.port {
        PortPattern::Any => true,
        PortPattern::Default => url.port().is_none(),
        PortPattern::Port(p) => {
            url_port == Some(p) || (p == 80 && url_port == Some(443) && url.scheme() == "https")
        }
    };
    if !port_ok {
        return false;
    }
    if h.path.is_empty() || redirected {
        return true;
    }
    let path = percent_decode(url.path());
    if h.path.ends_with('/') {
        path.starts_with(&h.path)
    } else {
        path == h.path
    }
}

/// The value of a `trusted-types` directive (Trusted Types §4.2.2): the policy names that may be
/// created. The default value (no tokens, or over a cap) allows none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PolicyNames {
    names: Vec<String>,
    wildcard: bool,
    allow_duplicates: bool,
    /// Some token other than `'none'` was present (`'none'` only counts alone).
    other: bool,
}

impl PolicyNames {
    fn parse(tokens: &[&str]) -> PolicyNames {
        let mut out = PolicyNames::default();
        if tokens.len() > MAX_TRUSTED_TYPES_NAMES
            || tokens
                .iter()
                .any(|t| t.len() > MAX_TRUSTED_TYPES_NAME_BYTES)
        {
            return out;
        }
        for &token in tokens {
            if token.eq_ignore_ascii_case("'none'") {
                continue;
            }
            out.other = true;
            if token == "*" {
                out.wildcard = true;
            } else if token.eq_ignore_ascii_case("'allow-duplicates'") {
                out.allow_duplicates = true;
            } else if token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-#=_/@.%".contains(&b))
            {
                out.names.push(token.to_owned());
            }
            // Anything else is not a tt-expression and allows nothing.
        }
        out
    }

    /// "Should Trusted Type policy creation be blocked by Content Security Policy?" steps 2.4-2.6
    /// for one directive.
    fn violated(&self, name: &str, created: bool) -> bool {
        !self.other
            || (created && !self.allow_duplicates)
            || (!self.wildcard && !self.names.iter().any(|n| n == name))
    }
}

/// The Trusted Types directives of one policy, kept apart from the load checks.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TrustedTypesRule {
    observation: Observation,
    names: Option<PolicyNames>,
    require_script: bool,
}

impl TrustedTypesRule {
    fn block_all() -> TrustedTypesRule {
        TrustedTypesRule {
            observation: Observation::default(),
            names: Some(PolicyNames::default()),
            require_script: true,
        }
    }

    /// The rule of `policy` (parsed from `text`), if it has a Trusted Types directive.
    fn of(policy: &Policy, text: &str) -> Option<TrustedTypesRule> {
        if policy.trusted_types.is_none() && policy.require_trusted_types != Some(true) {
            return None;
        }
        let mut observation = Observation::default();
        observation.0.original_policy = text.trim_matches(|c: char| c.is_ascii_whitespace()).into();
        observation.0.report_sample = policy
            .script_src
            .as_ref()
            .or_else(|| policy.list(&[Directive::Default]))
            .is_some_and(|l| l.observation.0.report_sample);
        Some(TrustedTypesRule {
            observation,
            names: policy.trusted_types.clone(),
            require_script: policy.require_trusted_types == Some(true),
        })
    }
}

/// One policy whose Trusted Types directive was violated: what to report, and whether it refuses.
#[derive(Clone, Debug)]
pub struct TrustedTypesViolation {
    /// The violated policy (its `report_sample` is that of its script source list).
    pub refusal: Refusal,
    /// A `Content-Security-Policy-Report-Only` policy: reported, never refuses.
    pub report_only: bool,
}

/// Which source list a request is checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Directive {
    Default,
    Style,
    StyleElem,
    StyleAttr,
    Img,
    Font,
    Frame,
    Child,
    Worker,
    FormAction,
    Connect,
}

/// An inline style the engine is about to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InlineStyle<'a> {
    /// A `<style>` element, with the value of its `nonce` attribute and, when the policy
    /// [uses hashes](Csp::has_style_hashes), the digests of its text as `sha256-…`, `sha384-…`
    /// and `sha512-…` in base64 without padding.
    Element {
        nonce: Option<&'a str>,
        hashes: &'a [String],
    },
    /// A `style` attribute.
    Attribute,
}

/// One policy: the directives this engine enforces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Policy {
    directives: Vec<(Directive, SourceList)>,
    upgrade_insecure_requests: bool,
    /// `frame-ancestors`: not a load check, so kept apart from `directives` ([`Csp`] moves it to
    /// its own list when the policy is added).
    frame_ancestors: Option<SourceList>,
    /// `script-src` and `script-src-elem`: kept apart like `frame-ancestors` (the first duplicate
    /// counts); [`Csp`] moves the effective list to its own list when the policy is added.
    script_src: Option<SourceList>,
    script_src_elem: Option<SourceList>,
    script_src_attr: Option<SourceList>,
    /// `trusted-types` (the first one counts).
    trusted_types: Option<PolicyNames>,
    /// `require-trusted-types-for` lists `'script'` (the first directive counts).
    require_trusted_types: Option<bool>,
}

impl Policy {
    fn block_all() -> Policy {
        Policy {
            directives: vec![
                (Directive::Default, SourceList::none()),
                (Directive::FormAction, SourceList::none()),
            ],
            upgrade_insecure_requests: false,
            // Fail closed: a policy that was too big to read forbids being framed too.
            frame_ancestors: Some(SourceList::none()),
            script_src: None,
            script_src_elem: None,
            script_src_attr: None,
            // Fail closed: plain strings are refused at the sinks and no policy can be made.
            trusted_types: Some(PolicyNames::default()),
            require_trusted_types: Some(true),
        }
    }

    fn parse(text: &str) -> Policy {
        let mut policy = Policy::default();
        let original: std::sync::Arc<str> =
            text.trim_matches(|c: char| c.is_ascii_whitespace()).into();
        let mut seen = 0usize;
        for part in text.split(';') {
            let mut tokens = part
                .split(|c: char| c.is_ascii_whitespace())
                .filter(|t| !t.is_empty());
            let Some(name) = tokens.next() else {
                continue;
            };
            seen += 1;
            if seen > MAX_DIRECTIVES {
                return Policy::block_all();
            }
            let name = name.to_ascii_lowercase();
            let directive = match name.as_str() {
                "default-src" => Directive::Default,
                "style-src" => Directive::Style,
                "style-src-elem" => Directive::StyleElem,
                "style-src-attr" => Directive::StyleAttr,
                "img-src" => Directive::Img,
                "font-src" => Directive::Font,
                "frame-src" => Directive::Frame,
                "child-src" => Directive::Child,
                "worker-src" => Directive::Worker,
                "form-action" => Directive::FormAction,
                "connect-src" => Directive::Connect,
                "upgrade-insecure-requests" => {
                    policy.upgrade_insecure_requests = true;
                    continue;
                }
                "script-src" | "script-src-elem" | "script-src-attr" => {
                    let slot = match name.as_str() {
                        "script-src" => &mut policy.script_src,
                        "script-src-attr" => &mut policy.script_src_attr,
                        _ => &mut policy.script_src_elem,
                    };
                    if slot.is_none() {
                        let tokens: Vec<&str> = tokens.collect();
                        *slot = Some(SourceList::parse(&tokens, &original));
                    }
                    continue;
                }
                "trusted-types" => {
                    if policy.trusted_types.is_none() {
                        let tokens: Vec<&str> = tokens.collect();
                        policy.trusted_types = Some(PolicyNames::parse(&tokens));
                    }
                    continue;
                }
                "require-trusted-types-for" => {
                    if policy.require_trusted_types.is_none() {
                        // ABNF string literals are case-insensitive; other sink groups are
                        // unknown and require nothing.
                        // Over a cap: fail closed (required).
                        let tokens: Vec<&str> = tokens.collect();
                        policy.require_trusted_types = Some(
                            tokens.len() > MAX_SOURCES
                                || tokens.iter().any(|t| {
                                    t.len() > MAX_TOKEN_BYTES || t.eq_ignore_ascii_case("'script'")
                                }),
                        );
                    }
                    continue;
                }
                "frame-ancestors" => {
                    // The first duplicate counts.
                    if policy.frame_ancestors.is_none() {
                        let tokens: Vec<&str> = tokens.collect();
                        policy.frame_ancestors = Some(SourceList::parse(&tokens, &original));
                    }
                    continue;
                }
                // Unknown directives (`sandbox`, `report-uri`, the other script ones) are
                // ignored.
                _ => continue,
            };
            // A duplicate directive is ignored: the first one counts.
            if policy.directives.iter().any(|(d, _)| *d == directive) {
                continue;
            }
            let tokens: Vec<&str> = tokens.collect();
            policy
                .directives
                .push((directive, SourceList::parse(&tokens, &original)));
        }
        policy
    }

    /// The source list that governs a `<script>` element: `script-src-elem`, else `script-src`,
    /// else `default-src` (CSP 3 §6.7.2.1); `None` when the policy has none of them.
    fn inline_script_list(&self) -> Option<SourceList> {
        self.script_src_elem
            .as_ref()
            .or(self.script_src.as_ref())
            .or_else(|| self.list(&[Directive::Default]))
            .cloned()
    }

    /// The list for worker scripts, and whether `'strict-dynamic'` allows them all: it does in
    /// the lists for scripts, since only a script that runs starts a worker.
    fn worker_list(&self) -> Option<(&SourceList, bool)> {
        if let Some(list) = self.list(&[Directive::Worker, Directive::Child]) {
            return Some((list, false));
        }
        let scripts = self.script_src.as_ref();
        let list = scripts.or_else(|| self.list(&[Directive::Default]))?;
        Some((list, list.strict_dynamic))
    }

    fn list(&self, chain: &[Directive]) -> Option<&SourceList> {
        chain
            .iter()
            .find_map(|d| self.directives.iter().find(|(n, _)| n == d).map(|(_, l)| l))
    }

    fn allows_url(
        &self,
        destination: Destination,
        url: &Url,
        document: &Url,
        redirected: bool,
    ) -> bool {
        self.url_list(destination)
            .is_none_or(|l| l.matches(url, document, redirected))
    }

    fn url_list(&self, destination: Destination) -> Option<&SourceList> {
        let chain: &[Directive] = match destination {
            Destination::Style => &[Directive::StyleElem, Directive::Style, Directive::Default],
            Destination::Image => &[Directive::Img, Directive::Default],
            Destination::Font => &[Directive::Font, Directive::Default],
            Destination::Connect => &[Directive::Connect, Directive::Default],
            // CSP 3 §6.7.1: `frame-src`, else `child-src`, else `default-src`.
            Destination::Frame => &[Directive::Frame, Directive::Child, Directive::Default],
            _ => return None,
        };
        self.list(chain)
    }

    fn style_chain(inline: InlineStyle<'_>) -> &'static [Directive] {
        match inline {
            InlineStyle::Element { .. } => {
                &[Directive::StyleElem, Directive::Style, Directive::Default]
            }
            InlineStyle::Attribute => &[Directive::StyleAttr, Directive::Style, Directive::Default],
        }
    }

    fn allows_inline(&self, inline: InlineStyle<'_>) -> bool {
        let chain = Self::style_chain(inline);
        let element = match inline {
            InlineStyle::Element { nonce, hashes } => Some((nonce, hashes)),
            InlineStyle::Attribute => None,
        };
        let Some(list) = self.list(chain) else {
            return true;
        };
        if let Some((nonce, hashes)) = element
            && (nonce.is_some_and(|nonce| list.nonces.iter().any(|n| n == nonce))
                || hashes.iter().any(|h| list.hashes.contains(h)))
        {
            return true;
        }
        // For elements a nonce or hash source makes `'unsafe-inline'` ineffective.
        let overridden = element.is_some() && (!list.nonces.is_empty() || !list.hashes.is_empty());
        list.unsafe_inline && !overridden
    }
}

/// The policies of one document: every one must allow.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Csp {
    policies: Vec<Policy>,
    /// Separate budget and storage. Never consulted by any enforcement path.
    monitors: Vec<Policy>,
    /// The `frame-ancestors` source list of each header policy that has the directive (see
    /// [`Csp::allows_ancestors`]); a `<meta>` policy never adds one.
    ancestors: Vec<SourceList>,
    /// For each policy that governs inline scripts (see [`Policy::inline_script_list`]), that
    /// source list. Never more than [`MAX_POLICIES`] + 1 entries.
    scripts: Vec<SourceList>,
    eval_blocked: bool,
    wasm_blocked: bool,
    handlers_blocked: bool,
    /// The Trusted Types directives of each enforced policy that has one. Never more than
    /// [`MAX_POLICIES`] + 1 entries (the last a fail-closed rule).
    trusted_types: Vec<TrustedTypesRule>,
    /// The same for report-only policies: reported, never consulted for a refusal. Past
    /// [`MAX_POLICIES`] the rest are dropped.
    trusted_types_report: Vec<TrustedTypesRule>,
}

impl Csp {
    /// The policies of the `Content-Security-Policy` header values of a response (one string per
    /// header field; each may hold several comma-separated policies). A policy without any
    /// directive is dropped. Pass report-only values to [`Self::add_report_only_headers`].
    pub fn parse_headers<'a>(values: impl IntoIterator<Item = &'a str>) -> Csp {
        let mut csp = Csp::default();
        for value in values {
            csp.add_value(value);
        }
        csp
    }

    /// The policies of a `<meta http-equiv="Content-Security-Policy" content>` value. Directives
    /// a meta policy must ignore (`frame-ancestors`, CSP 3 §3.3) are dropped; `report-uri` and
    /// `sandbox` are not enforced by this engine in any form.
    pub fn parse_meta(content: &str) -> Csp {
        let mut csp = Csp::parse_headers([content]);
        csp.ancestors.clear();
        csp
    }

    fn add_value(&mut self, value: &str) {
        if value.len() > MAX_HEADER_BYTES {
            self.push_ancestors(Some(SourceList::none()));
            self.push_script(Some(SourceList::none()));
            self.eval_blocked = true;
            self.wasm_blocked = true;
            self.handlers_blocked = true;
            self.push_trusted_types(Some(TrustedTypesRule::block_all()));
            self.push(Policy::block_all());
            return;
        }
        for text in value.split(',') {
            if text.trim().is_empty() {
                continue;
            }
            let mut policy = Policy::parse(text);
            self.push_trusted_types(TrustedTypesRule::of(&policy, text));
            self.push_ancestors(policy.frame_ancestors.take());
            let script = policy
                .script_src
                .as_ref()
                .or_else(|| policy.list(&[Directive::Default]));
            self.eval_blocked |= script.is_some_and(|s| !s.unsafe_eval);
            self.wasm_blocked |= script.is_some_and(|s| !s.unsafe_eval && !s.wasm_unsafe_eval);
            self.handlers_blocked |= policy.script_src_attr.as_ref().or(script).is_some_and(|s| {
                !s.unsafe_inline || s.strict_dynamic || !s.nonces.is_empty() || !s.hashes.is_empty()
            });
            self.push_script(policy.inline_script_list());
            if policy.directives.is_empty()
                && policy.script_src.is_none()
                && policy.script_src_elem.is_none()
                && policy.script_src_attr.is_none()
                && !policy.upgrade_insecure_requests
            {
                continue;
            }
            self.push(policy);
        }
    }

    /// Keeps a policy's `frame-ancestors` list; past [`MAX_POLICIES`] one `'none'` list stands
    /// for all the rest.
    fn push_ancestors(&mut self, list: Option<SourceList>) {
        let Some(list) = list else { return };
        match self.ancestors.len() {
            n if n < MAX_POLICIES => self.ancestors.push(list),
            MAX_POLICIES => self.ancestors.push(SourceList::none()),
            _ => {}
        }
    }

    /// Keeps the script element list of a policy; past [`MAX_POLICIES`] one `'none'` list stands
    /// for all the rest.
    fn push_script(&mut self, list: Option<SourceList>) {
        let Some(list) = list else { return };
        match self.scripts.len() {
            n if n < MAX_POLICIES => self.scripts.push(list),
            MAX_POLICIES => {
                self.scripts.push(SourceList::none());
                self.eval_blocked = true;
                self.wasm_blocked = true;
                self.handlers_blocked = true;
            }
            _ => {}
        }
    }

    fn push(&mut self, policy: Policy) {
        match self.policies.len() {
            n if n < MAX_POLICIES => self.policies.push(policy),
            MAX_POLICIES => {
                self.push_trusted_types(Some(TrustedTypesRule::block_all()));
                self.policies.push(Policy::block_all())
            }
            _ => {}
        }
    }

    /// Keeps a policy's Trusted Types rule; past [`MAX_POLICIES`] one fail-closed rule (strings
    /// refused, no policy may be created) stands for all the rest.
    fn push_trusted_types(&mut self, rule: Option<TrustedTypesRule>) {
        let Some(rule) = rule else { return };
        match self.trusted_types.len() {
            n if n < MAX_POLICIES => self.trusted_types.push(rule),
            MAX_POLICIES => self.trusted_types.push(TrustedTypesRule::block_all()),
            _ => {}
        }
    }

    /// Keep Trusted Types and subresource monitoring separate from enforcement.
    /// No reports are transmitted. Drop oversized policies and excess monitors.
    pub fn add_report_only_headers<'a>(&mut self, values: impl IntoIterator<Item = &'a str>) {
        for value in values {
            if value.len() > MAX_HEADER_BYTES {
                continue;
            }
            for text in value.split(',') {
                if text.trim().is_empty()
                    || (self.trusted_types_report.len() >= MAX_POLICIES
                        && self.monitors.len() >= MAX_POLICIES)
                {
                    continue;
                }
                let policy = Policy::parse(text);
                if policy == Policy::block_all() {
                    // Over the directive cap: nothing to report reliably.
                    continue;
                }
                if self.trusted_types_report.len() < MAX_POLICIES
                    && let Some(rule) = TrustedTypesRule::of(&policy, text)
                {
                    self.trusted_types_report.push(rule);
                }
                if !policy.directives.is_empty() && self.monitors.len() < MAX_POLICIES {
                    let mut monitor = policy;
                    for (_, list) in &mut monitor.directives {
                        list.observation.0.report_only = true;
                    }
                    self.monitors.push(monitor);
                }
            }
        }
    }

    /// Whether some policy (enforced or report-only) has a Trusted Types directive.
    pub fn has_trusted_types(&self) -> bool {
        !self.trusted_types.is_empty() || !self.trusted_types_report.is_empty()
    }

    /// "Does sink type require trusted types?" for `'script'` and enforced policies only: plain
    /// strings are refused at the HTML, script and script URL sinks unless the default policy
    /// converts them.
    pub fn requires_trusted_types(&self) -> bool {
        self.trusted_types.iter().any(|r| r.require_script)
    }

    /// One entry per policy (enforced first, then report-only) whose
    /// `require-trusted-types-for 'script'` a plain string at a sink violates. Some entry that is
    /// not `report_only` means the string is refused. Empty: no policy requires Trusted Types.
    pub fn trusted_types_sink_violations(&self) -> Vec<TrustedTypesViolation> {
        self.tt_rules()
            .filter(|(r, _)| r.require_script)
            .map(|(r, report_only)| TrustedTypesViolation {
                refusal: r.observation.0.clone(),
                report_only,
            })
            .collect()
    }

    /// "Should Trusted Type policy creation be blocked by Content Security Policy?": one entry
    /// per policy whose `trusted-types` directive forbids creating a policy called `name`
    /// (`created`: a policy of that name was already created in this global). Some entry that is
    /// not `report_only` means creation is refused. Every policy with the directive must allow.
    pub fn trusted_types_policy_violations(
        &self,
        name: &str,
        created: bool,
    ) -> Vec<TrustedTypesViolation> {
        self.tt_rules()
            .filter(|(r, _)| r.names.as_ref().is_some_and(|n| n.violated(name, created)))
            .map(|(r, report_only)| TrustedTypesViolation {
                refusal: r.observation.0.clone(),
                report_only,
            })
            .collect()
    }

    fn tt_rules(&self) -> impl Iterator<Item = (&TrustedTypesRule, bool)> {
        self.trusted_types
            .iter()
            .map(|r| (r, false))
            .chain(self.trusted_types_report.iter().map(|r| (r, true)))
    }

    /// Adds the policies of `other` (a meta policy after the header ones), within the cap. Its
    /// `frame-ancestors` lists are not taken: only a header can set them.
    pub fn extend(&mut self, other: Csp) {
        self.eval_blocked |= other.eval_blocked;
        self.wasm_blocked |= other.wasm_blocked;
        self.handlers_blocked |= other.handlers_blocked;
        for l in other.scripts {
            self.push_script(Some(l));
        }
        for r in other.trusted_types {
            self.push_trusted_types(Some(r));
        }
        for r in other.trusted_types_report {
            if self.trusted_types_report.len() < MAX_POLICIES {
                self.trusted_types_report.push(r);
            }
        }
        let room = MAX_POLICIES.saturating_sub(self.monitors.len());
        self.monitors.extend(other.monitors.into_iter().take(room));
        for p in other.policies {
            self.push(p);
        }
    }

    /// Keep constraints already observed while parsing, even if a script
    /// removes the corresponding meta element. Repeated snapshots do not
    /// consume the policy budget. Ancestor checks are header-only.
    pub fn retain_constraints(&mut self, earlier: &Csp) {
        self.eval_blocked |= earlier.eval_blocked;
        self.wasm_blocked |= earlier.wasm_blocked;
        self.handlers_blocked |= earlier.handlers_blocked;
        for p in &earlier.policies {
            if !self.policies.contains(p) {
                self.push(p.clone());
            }
        }
        for list in &earlier.scripts {
            if !self.scripts.contains(list) {
                self.push_script(Some(list.clone()));
            }
        }
        for rule in &earlier.trusted_types {
            if !self.trusted_types.contains(rule) {
                self.push_trusted_types(Some(rule.clone()));
            }
        }
    }

    /// Whether a header policy has a `frame-ancestors` directive. Then `X-Frame-Options` is
    /// ignored (CSP 3 §6.4.2).
    pub fn has_frame_ancestors(&self) -> bool {
        !self.ancestors.is_empty()
    }

    /// CSP 3 §6.4.2 "Does frame-ancestors allow navigation": whether every `frame-ancestors`
    /// list allows every origin of `ancestors` (the embedding documents' real origins, the
    /// parent first or last, the order does not matter) to embed `document`, the framed
    /// document's own URL (what `'self'` and scheme-less sources are relative to). The spec
    /// parses the ancestor origin's ASCII serialization as a URL and matches that: a tuple
    /// origin matches as its `scheme://host:port/` URL (so the path of a source expression never
    /// matches), and an opaque origin (a sandboxed document without `allow-same-origin`, `data:`,
    /// a `load_html` page) serializes as `null`, which is no URL and matches no source
    /// expression, `'self'` and `*` included. No list: always allowed. Bounded by the caps: at
    /// most [`MAX_POLICIES`] + 1 lists of [`MAX_SOURCES`] sources.
    pub fn allows_ancestors(&self, document: &Url, ancestors: &[Origin]) -> bool {
        let urls: Vec<Option<Url>> = ancestors
            .iter()
            .map(|o| {
                (!o.is_opaque())
                    .then(|| Url::parse(&o.ascii_serialization()).ok())
                    .flatten()
                    .map(|u| origin_of_url(&u))
            })
            .collect();
        self.ancestors.iter().all(|list| {
            urls.iter()
                .all(|a| a.as_ref().is_some_and(|a| list.matches(a, document, false)))
        })
    }

    /// No policy: nothing is restricted.
    pub fn is_empty(&self) -> bool {
        self.policies.is_empty()
    }

    /// Number of policies kept.
    pub fn len(&self) -> usize {
        self.policies.len()
    }

    /// Whether some policy has `upgrade-insecure-requests` (recognised, not enforced).
    pub fn upgrade_insecure_requests(&self) -> bool {
        self.policies.iter().any(|p| p.upgrade_insecure_requests)
    }

    /// Whether every policy allows a load of `url` for `destination` by `document`. `redirected`
    /// is true for a redirect hop: the path of a source expression is then ignored (CSP3).
    /// `Document` destinations are not restricted. A `Script` here is one that a running script
    /// asks for (`importScripts`); [`Self::allows_script_url`] is for elements and modules.
    pub fn allows_url(
        &self,
        destination: Destination,
        url: &Url,
        document: &Url,
        redirected: bool,
    ) -> bool {
        if destination == Destination::Script {
            return self.allows_script_url(url, document, redirected, None, &[], true);
        }
        self.policies
            .iter()
            .all(|p| p.allows_url(destination, url, document, redirected))
    }

    /// Whether a report-only subresource list needs observation.
    pub fn monitors_resources(&self) -> bool {
        !self.monitors.is_empty()
    }

    /// Passive observations only. Match the same effective lists, fallback
    /// order and redirect rules as enforcement without changing its decision.
    pub fn resource_reports<'a>(
        &'a self,
        destination: Destination,
        url: &'a Url,
        document: &'a Url,
        redirected: bool,
    ) -> impl Iterator<Item = &'a Refusal> {
        self.monitors
            .iter()
            .filter_map(move |p| p.url_list(destination))
            .filter(move |list| !list.matches(url, document, redirected))
            .map(|list| &list.observation.0)
    }

    /// Local reports for style attributes and elements, including nonces.
    pub fn style_reports<'a>(
        &'a self,
        inline: InlineStyle<'a>,
    ) -> impl Iterator<Item = &'a Refusal> {
        self.monitors
            .iter()
            .filter(move |p| !p.allows_inline(inline))
            .filter_map(move |p| p.list(Policy::style_chain(inline)))
            .map(|list| &list.observation.0)
    }

    /// Passive detail for a resource request. Script loaders with a nonce or
    /// integrity attribute use refused_script_url with those credentials.
    pub fn refused_url(
        &self,
        destination: Destination,
        url: &Url,
        document: &Url,
        redirected: bool,
    ) -> Option<&Refusal> {
        if destination == Destination::Script {
            return self.refused_script_url(url, document, redirected, None, &[], true);
        }
        self.policies
            .iter()
            .filter_map(|p| p.url_list(destination))
            .find(|list| !list.matches(url, document, redirected))
            .map(|list| &list.observation.0)
    }

    /// Disclosure is decided by the same effective style source list that refused the operation.
    pub fn refused_style(&self, inline: InlineStyle<'_>) -> Option<&Refusal> {
        self.policies
            .iter()
            .find(|p| !p.allows_inline(inline))
            .and_then(|p| p.list(Policy::style_chain(inline)))
            .map(|list| &list.observation.0)
    }

    /// Only used for reporting after a denied dynamic compilation or attribute.
    pub fn script_reporting(&self, handler: bool) -> Option<&Refusal> {
        self.policies.iter().find_map(|p| {
            let script = p
                .script_src
                .as_ref()
                .or_else(|| p.list(&[Directive::Default]));
            let list = if handler {
                p.script_src_attr.as_ref().or(script)
            } else {
                script
            }?;
            let blocked = if handler {
                !list.unsafe_inline
                    || list.strict_dynamic
                    || !list.nonces.is_empty()
                    || !list.hashes.is_empty()
            } else {
                !list.unsafe_eval
            };
            blocked.then_some(&list.observation.0)
        })
    }

    /// Form submission and its redirects are governed by form-action alone.
    /// This navigation directive has no default-src fallback (CSP 3 §6.4.1).
    pub fn allows_form_action(&self, url: &Url, document: &Url, redirected: bool) -> bool {
        self.policies.iter().all(|p| {
            p.list(&[Directive::FormAction])
                .is_none_or(|list| list.matches(url, document, redirected))
        })
    }

    /// An inline script without a matching nonce or hash.
    pub fn allows_inline_script(&self) -> bool {
        self.allows_inline_script_with(None, false, |_| false)
    }

    /// Whether a policy lets the scripts it allows bring in others (`'strict-dynamic'`), so that
    /// `inserted` below makes a difference.
    pub fn passes_trust_on(&self) -> bool {
        self.scripts.iter().any(|list| list.strict_dynamic)
    }

    /// `inserted`: a script made the element, not the parser. The caller computes digests only
    /// for algorithms the policy uses.
    pub fn allows_inline_script_with(
        &self,
        nonce: Option<&str>,
        inserted: bool,
        matches_hash: impl FnMut(&str) -> bool,
    ) -> bool {
        self.refused_inline_script_with(nonce, inserted, matches_hash)
            .is_none()
    }

    /// The first refusing effective source list, including an overflow sentinel.
    pub fn refused_inline_script_with(
        &self,
        nonce: Option<&str>,
        inserted: bool,
        mut matches_hash: impl FnMut(&str) -> bool,
    ) -> Option<&Refusal> {
        self.scripts.iter().find_map(|list| {
            let allowed = (list.unsafe_inline
                && !list.strict_dynamic
                && list.nonces.is_empty()
                && list.hashes.is_empty())
                || (list.strict_dynamic && inserted)
                || nonce.is_some_and(|n| list.nonces.iter().any(|v| v == n))
                || list.hashes.iter().any(|hash| matches_hash(hash));
            (!allowed).then_some(&list.observation.0)
        })
    }

    /// CSP script-src-elem with script-src and default-src fallback.
    /// An integrity grant requires every supported digest in the attribute.
    /// The caller must additionally check the bytes against those digests.
    /// `inserted`: a script that runs asks for it, not the parser. Under `'strict-dynamic'`
    /// that alone decides without a nonce or digest (CSP 3 §6.7.1.1).
    pub fn allows_script_url(
        &self,
        url: &Url,
        document: &Url,
        redirected: bool,
        nonce: Option<&str>,
        integrity: &[String],
        inserted: bool,
    ) -> bool {
        self.refused_script_url(url, document, redirected, nonce, integrity, inserted)
            .is_none()
    }

    /// The first refusing effective source list, including an overflow sentinel.
    pub fn refused_script_url(
        &self,
        url: &Url,
        document: &Url,
        redirected: bool,
        nonce: Option<&str>,
        integrity: &[String],
        inserted: bool,
    ) -> Option<&Refusal> {
        self.scripts.iter().find_map(|list| {
            let allowed = nonce.is_some_and(|n| list.nonces.iter().any(|v| v == n))
                || (!integrity.is_empty()
                    && integrity
                        .iter()
                        .all(|h| list.hashes.contains(&canonical_hash(h))))
                || match list.strict_dynamic {
                    true => inserted,
                    false => list.matches(url, document, redirected),
                };
            (!allowed).then_some(&list.observation.0)
        })
    }

    /// Inline event attribute checks have their own script-src-attr fallback.
    pub fn allows_inline_handler(&self) -> bool {
        !self.handlers_blocked
    }

    /// Classic blob workers require an explicit scheme in every effective
    /// list, or `'strict-dynamic'` where [`Policy::worker_list`] says. The first present
    /// directive wins, even with no source expressions.
    pub fn allows_blob_worker(&self) -> bool {
        self.policies.iter().all(|p| {
            p.worker_list().is_none_or(|(list, trusted)| {
                trusted
                    || (list.sources.iter())
                        .any(|s| matches!(s, Source::Scheme(scheme) if scheme == "blob"))
            })
        })
    }

    /// The first source list that refuses a worker script at `url`: `worker-src`, else
    /// `child-src`, `script-src` and `default-src` (CSP 3 §6.1.15).
    pub fn refused_worker_url(
        &self,
        url: &Url,
        document: &Url,
        redirected: bool,
    ) -> Option<&Refusal> {
        self.policies.iter().find_map(|p| {
            p.worker_list()
                .filter(|(list, trusted)| !trusted && !list.matches(url, document, redirected))
                .map(|(list, _)| &list.observation.0)
        })
    }

    /// eval and Function use script-src or default-src, independent of script-src-elem.
    pub fn allows_eval(&self) -> bool {
        !self.eval_blocked
    }

    /// Whether WebAssembly may be compiled: `'unsafe-eval'` or `'wasm-unsafe-eval'` in the list
    /// that governs eval.
    pub fn allows_wasm(&self) -> bool {
        !self.wasm_blocked
    }

    /// Whether a policy, enforced or only watched, names a hash that a `<style>` element can match.
    pub fn has_style_hashes(&self) -> bool {
        let chain = [Directive::StyleElem, Directive::Style, Directive::Default];
        (self.policies.iter().chain(&self.monitors))
            .any(|p| p.list(&chain).is_some_and(|list| !list.hashes.is_empty()))
    }

    /// Whether every policy allows `inline`.
    pub fn allows_inline(&self, inline: InlineStyle<'_>) -> bool {
        self.policies.iter().all(|p| p.allows_inline(inline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn csp(s: &str) -> Csp {
        Csp::parse_headers([s])
    }

    fn img(c: &Csp, url: &str) -> bool {
        c.allows_url(
            Destination::Image,
            &u(url),
            &u("https://a.test/page"),
            false,
        )
    }

    #[test]
    fn form_action_has_no_fallback_and_intersects_policies() {
        let d = u("https://a.test/p");
        let target = u("https://b.test/pay");
        assert!(csp("default-src 'none'").allows_form_action(&target, &d, false));
        assert!(!csp("form-action 'none'").allows_form_action(&d, &d, false));
        let p = Csp::parse_headers(["form-action https://b.test/pay", "form-action https:"]);
        assert!(p.allows_form_action(&target, &d, false));
        assert!(!p.allows_form_action(&u("https://b.test/done"), &d, false));
        assert!(p.allows_form_action(&u("https://b.test/done"), &d, true));
        assert!(!p.allows_form_action(&d, &d, true));
        assert!(!csp("form-action 'self'; form-action *").allows_form_action(&target, &d, false));
    }

    #[test]
    fn empty_and_unknown_directives_restrict_nothing() {
        assert!(Csp::parse_headers(["", "  ", ";;"]).is_empty());
        let c = csp("frame-ancestors 'none'; sandbox; report-uri /r");
        assert!(c.is_empty());
        assert!(img(&c, "https://evil.test/x.png"));
    }

    #[test]
    fn frame_src_falls_back_to_child_src_then_default_src() {
        let frame = |c: &Csp, url: &str| {
            c.allows_url(
                Destination::Frame,
                &u(url),
                &u("https://a.test/page"),
                false,
            )
        };
        assert!(frame(&csp("img-src 'none'"), "https://b.test/f"));
        assert!(!frame(&csp("default-src 'none'"), "https://a.test/f"));
        // child-src beats default-src; frame-src beats child-src.
        let c = csp("default-src 'none'; child-src https://b.test");
        assert!(frame(&c, "https://b.test/f"));
        assert!(!frame(&c, "https://c.test/f"));
        let c = csp("child-src https://b.test; frame-src https://c.test");
        assert!(frame(&c, "https://c.test/f"));
        assert!(!frame(&c, "https://b.test/f"));
        // `frame-src` does not restrict images, and `data:` frames need `data:`.
        assert!(img(&csp("frame-src 'none'"), "https://a.test/x.png"));
        assert!(!frame(&csp("frame-src 'self'"), "data:text/html,x"));
        assert!(frame(&csp("frame-src data:"), "data:text/html,x"));
    }

    #[test]
    fn none_blocks_and_fallback_chain() {
        let c = csp("default-src 'none'");
        assert!(!img(&c, "https://a.test/x.png"));
        assert!(!c.allows_url(
            Destination::Style,
            &u("https://a.test/s.css"),
            &u("https://a.test/"),
            false
        ));
        assert!(!c.allows_url(
            Destination::Font,
            &u("https://a.test/f.woff2"),
            &u("https://a.test/"),
            false
        ));
        // img-src overrides default-src for images only.
        let c = csp("default-src 'none'; img-src 'self'");
        assert!(img(&c, "https://a.test/x.png"));
        assert!(!c.allows_url(
            Destination::Font,
            &u("https://a.test/f"),
            &u("https://a.test/"),
            false
        ));
        // style-src-elem beats style-src beats default-src.
        let c = csp("default-src 'self'; style-src 'none'; style-src-elem https://b.test");
        let d = u("https://a.test/");
        assert!(c.allows_url(Destination::Style, &u("https://b.test/s.css"), &d, false));
        assert!(!c.allows_url(Destination::Style, &u("https://a.test/s.css"), &d, false));
        // 'none' alongside other tokens is ignored, an empty directive is 'none'.
        assert!(img(
            &csp("img-src 'none' https://a.test"),
            "https://a.test/x"
        ));
        assert!(!img(&csp("img-src"), "https://a.test/x"));
        assert!(!img(&csp("img-src 'none'"), "https://a.test/x"));
        // The first duplicate wins; names are case-insensitive.
        assert!(!img(&csp("IMG-SRC 'none'; img-src *"), "https://a.test/x"));
        // Documents are never restricted.
        assert!(csp("default-src 'none'").allows_url(
            Destination::Document,
            &u("https://x.test/"),
            &u("https://a.test/"),
            false
        ));
    }

    #[test]
    fn self_matching() {
        let c = csp("img-src 'self'");
        assert!(img(&c, "https://a.test/x.png"));
        assert!(!img(&c, "https://b.test/x.png"));
        assert!(!img(&c, "https://a.test:8443/x.png"));
        assert!(!img(&c, "http://a.test/x.png"));
        assert!(!img(&c, "data:image/png;base64,AAAA"));
        // An http document admits https of the same host.
        let c = csp("img-src 'self'");
        assert!(c.allows_url(
            Destination::Image,
            &u("https://a.test/x"),
            &u("http://a.test/"),
            false
        ));
        assert!(c.allows_url(
            Destination::Image,
            &u("http://127.0.0.1:81/x"),
            &u("http://127.0.0.1:81/p"),
            false
        ));
        assert!(!c.allows_url(
            Destination::Image,
            &u("http://127.0.0.1:82/x"),
            &u("http://127.0.0.1:81/p"),
            false
        ));
        // file: documents match file: URLs; opaque documents match nothing.
        assert!(c.allows_url(
            Destination::Image,
            &u("file:///a/b.png"),
            &u("file:///a/index.html"),
            false
        ));
        assert!(!c.allows_url(
            Destination::Image,
            &u("file:///a/b.png"),
            &u("data:text/html,x"),
            false
        ));
        assert!(!c.allows_url(
            Destination::Image,
            &u("https://a.test/x"),
            &u("about:blank"),
            false
        ));
    }

    #[test]
    fn scheme_and_star_sources() {
        let c = csp("img-src data: https:");
        assert!(img(&c, "data:image/png;base64,AAAA"));
        assert!(img(&c, "https://z.test/x"));
        assert!(!img(&c, "http://z.test/x"));
        let c = csp("img-src http:");
        assert!(img(&c, "http://z.test/x"));
        assert!(img(&c, "https://z.test/x"));
        let c = csp("img-src *");
        assert!(img(&c, "https://z.test/x"));
        assert!(img(&c, "http://z.test:81/x"));
        assert!(!img(&c, "data:image/png;base64,AAAA"));
        assert!(c.allows_url(
            Destination::Image,
            &u("file:///x.png"),
            &u("file:///i.html"),
            false
        ));
        assert!(!c.allows_url(
            Destination::Image,
            &u("file:///x.png"),
            &u("https://a.test/"),
            false
        ));
        // Scheme sources are case-insensitive.
        assert!(img(&csp("img-src HTTPS:"), "https://z.test/x"));
    }

    #[test]
    fn a_websocket_url_is_checked_as_the_url_of_its_handshake() {
        let check = |policy: &str, page: &str, url: &str| {
            let url = crate::websocket::request_url(&u(url)).unwrap();
            csp(policy).allows_url(Destination::Connect, &url, &u(page), false)
        };
        let page = "https://a.test/";
        for (policy, url, allowed) in [
            ("connect-src wss://b.test", "wss://b.test/x", true),
            ("connect-src wss://b.test", "ws://b.test/x", false),
            ("connect-src wss://b.test", "wss://c.test/x", false),
            ("connect-src ws://b.test", "wss://b.test/x", true),
            ("connect-src wss:", "wss://b.test/x", true),
            ("connect-src https://b.test", "wss://b.test/x", true),
            ("connect-src 'self'", "wss://a.test/x", true),
            ("connect-src 'self'", "wss://b.test/x", false),
            ("connect-src *", "wss://b.test/x", true),
            ("connect-src 'none'", "wss://a.test/x", false),
            ("default-src 'self'", "wss://b.test/x", false),
        ] {
            assert_eq!(check(policy, page, url), allowed, "{policy} {url}");
        }
        assert!(check(
            "connect-src 'self'",
            "http://a.test/",
            "ws://a.test/x"
        ));
    }

    #[test]
    fn host_sources() {
        let c = csp("img-src cdn.test");
        assert!(img(&c, "https://cdn.test/x"));
        assert!(img(&c, "https://CDN.test./x"));
        assert!(!img(&c, "https://sub.cdn.test/x"));
        assert!(!img(&c, "https://cdn.test:8443/x"));
        // No scheme: the document's scheme (and the upgrade), so http is not matched from https.
        assert!(!img(&c, "http://cdn.test/x"));
        let c = csp("img-src https://cdn.test:8443 http://old.test:*");
        assert!(img(&c, "https://cdn.test:8443/x"));
        assert!(!img(&c, "https://cdn.test/x"));
        assert!(img(&c, "http://old.test:1234/x"));
        assert!(img(&c, "http://old.test/x"));
        // Wildcard host: subdomains only, not the bare domain.
        let c = csp("img-src *.cdn.test");
        assert!(img(&c, "https://a.cdn.test/x"));
        assert!(img(&c, "https://a.b.cdn.test/x"));
        assert!(!img(&c, "https://cdn.test/x"));
        assert!(!img(&c, "https://evilcdn.test/x"));
        // Port wildcard and numeric port; default port matches the default only.
        assert!(img(&csp("img-src cdn.test:*"), "https://cdn.test:9/x"));
        assert!(img(&csp("img-src cdn.test:443"), "https://cdn.test/x"));
        assert!(!img(&csp("img-src cdn.test"), "https://cdn.test:444/x"));
        // `*` as a host with a scheme.
        assert!(img(&csp("img-src https://*"), "https://q.test/x"));
        assert!(!img(&csp("img-src https://*"), "http://q.test/x"));
    }

    #[test]
    fn path_matching_and_redirects() {
        let c = csp("img-src https://cdn.test/assets/ https://cdn.test/one.png");
        assert!(img(&c, "https://cdn.test/assets/a/b.png"));
        assert!(img(&c, "https://cdn.test/one.png"));
        assert!(!img(&c, "https://cdn.test/one.png2"));
        assert!(!img(&c, "https://cdn.test/other/x.png"));
        assert!(!img(&c, "https://cdn.test/assets"));
        // Percent-encoding is decoded on both sides.
        assert!(img(
            &csp("img-src https://cdn.test/a%20b.png"),
            "https://cdn.test/a b.png"
        ));
        assert!(img(
            &csp("img-src https://cdn.test/a%20b/"),
            "https://cdn.test/a b/x"
        ));
        // A redirect ignores the path but still checks scheme, host and port.
        let d = u("https://a.test/");
        assert!(c.allows_url(
            Destination::Image,
            &u("https://cdn.test/elsewhere"),
            &d,
            true
        ));
        assert!(!c.allows_url(
            Destination::Image,
            &u("https://evil.test/assets/x"),
            &d,
            true
        ));
    }

    #[test]
    fn invalid_tokens_are_ignored() {
        // Only `ok.test` is valid; every other token is dropped, not turned into a wildcard.
        let c = csp(
            "img-src https://a.test:x /path ://x https://b.test/p?q 'bogus' %%% *.*.x [::1] https://c.test#f ok.test",
        );
        assert!(img(&c, "https://ok.test/x"));
        for url in [
            "https://a.test/x",
            "https://b.test/p",
            "https://c.test/x",
            "https://q.test/x",
        ] {
            assert!(!img(&c, url), "{url}");
        }
        assert_eq!(c.policies[0].directives[0].1.sources.len(), 1);
        // An invalid-only list is an empty list: it blocks.
        assert!(!img(&csp("img-src 'bogus'"), "https://a.test/x"));
    }

    #[test]
    fn multiple_policies_must_all_allow() {
        let c = Csp::parse_headers([
            "img-src https://a.test, img-src https://b.test",
            "default-src *",
        ]);
        assert_eq!(c.len(), 3);
        assert!(!img(&c, "https://a.test/x"));
        assert!(!img(&c, "https://b.test/x"));
        let c = Csp::parse_headers(["img-src https://a.test", "img-src *"]);
        assert!(img(&c, "https://a.test/x"));
        assert!(!img(&c, "https://z.test/x"));
        let mut c = csp("img-src https://a.test");
        c.extend(Csp::parse_meta("img-src https://b.test"));
        assert!(!img(&c, "https://a.test/x"));
    }

    #[test]
    fn inline_styles() {
        let none = csp("style-src 'self'");
        assert!(!none.allows_inline(InlineStyle::Element {
            nonce: None,
            hashes: &[]
        }));
        assert!(!none.allows_inline(InlineStyle::Attribute));
        let inline = csp("style-src 'unsafe-inline'");
        assert!(inline.allows_inline(InlineStyle::Element {
            nonce: None,
            hashes: &[]
        }));
        assert!(inline.allows_inline(InlineStyle::Attribute));
        let nonce = csp("style-src 'nonce-abc123'");
        assert!(nonce.allows_inline(InlineStyle::Element {
            nonce: Some("abc123"),
            hashes: &[]
        }));
        assert!(!nonce.allows_inline(InlineStyle::Element {
            nonce: Some("ABC123"),
            hashes: &[]
        }));
        assert!(!nonce.allows_inline(InlineStyle::Element {
            nonce: None,
            hashes: &[]
        }));
        assert!(!nonce.allows_inline(InlineStyle::Attribute));
        // A nonce disables 'unsafe-inline' for elements, not for attributes.
        let both = csp("style-src 'unsafe-inline' 'nonce-abc'");
        assert!(!both.allows_inline(InlineStyle::Element {
            nonce: None,
            hashes: &[]
        }));
        assert!(both.allows_inline(InlineStyle::Element {
            nonce: Some("abc"),
            hashes: &[]
        }));
        assert!(both.allows_inline(InlineStyle::Attribute));
        // A hash source matches the element's text and disables 'unsafe-inline' for elements.
        let hash = csp("style-src 'unsafe-inline' 'SHA256-abc_efg='");
        assert!(hash.has_style_hashes() && !both.has_style_hashes());
        assert!(!hash.allows_inline(InlineStyle::Element {
            nonce: None,
            hashes: &[]
        }));
        for (text, allowed) in [("sha256-abc/efg", true), ("sha384-abc/efg", false)] {
            let hashes = &[text.to_owned()];
            let element = InlineStyle::Element {
                nonce: None,
                hashes,
            };
            assert_eq!(hash.allows_inline(element), allowed, "{text}");
        }
        assert!(!csp("style-src 'sha256-abc='").allows_inline(InlineStyle::Attribute));
        // Fallbacks: style-src-attr, style-src, default-src; absent = allowed.
        assert!(csp("img-src 'none'").allows_inline(InlineStyle::Attribute));
        assert!(!csp("default-src 'self'").allows_inline(InlineStyle::Attribute));
        let split =
            csp("style-src 'none'; style-src-attr 'unsafe-inline'; style-src-elem 'unsafe-inline'");
        assert!(split.allows_inline(InlineStyle::Attribute));
        assert!(split.allows_inline(InlineStyle::Element {
            nonce: None,
            hashes: &[]
        }));
        // Invalid nonce values are dropped.
        assert!(
            !csp("style-src 'nonce-a b'").allows_inline(InlineStyle::Element {
                nonce: Some("a"),
                hashes: &[]
            })
        );
        assert!(
            !csp("style-src 'nonce-'").allows_inline(InlineStyle::Element {
                nonce: Some(""),
                hashes: &[]
            })
        );
    }

    #[test]
    fn upgrade_insecure_requests_is_recognised() {
        assert!(csp("upgrade-insecure-requests").upgrade_insecure_requests());
        assert!(!csp("img-src *").upgrade_insecure_requests());
    }

    #[test]
    fn caps_fail_closed() {
        // Header too long.
        let long = format!("img-src {}", "a".repeat(MAX_HEADER_BYTES));
        assert!(!img(&csp(&long), "https://a.test/x"));
        // Too many policies: the 17th and later become one block-all policy.
        let many = vec!["img-src *"; MAX_POLICIES + 5].join(",");
        let c = csp(&many);
        assert_eq!(c.len(), MAX_POLICIES + 1);
        assert!(!img(&c, "https://a.test/x"));
        // Too many directives.
        let dirs: String = (0..=MAX_DIRECTIVES)
            .map(|i| format!("x{i} a;"))
            .collect::<String>()
            + "img-src *";
        assert!(!img(&csp(&dirs), "https://a.test/x"));
        // Too many sources, an over-long token.
        let srcs = format!(
            "img-src {}",
            vec!["https://a.test"; MAX_SOURCES + 1].join(" ")
        );
        assert!(!img(&csp(&srcs), "https://a.test/x"));
        let tok = format!(
            "img-src https://a.test https://{}.test",
            "b".repeat(MAX_TOKEN_BYTES)
        );
        assert!(!img(&csp(&tok), "https://a.test/x"));
        // At the caps it still works.
        let ok = format!("img-src {}", vec!["https://a.test"; MAX_SOURCES].join(" "));
        assert!(img(&csp(&ok), "https://a.test/x"));
        // A long list of hosts like a large site's (here 120) is a policy, not a block-all.
        let hosts: Vec<String> = (0..120).map(|i| format!("*.site{i}.test")).collect();
        let long = format!("img-src 'self' {}", hosts.join(" "));
        assert!(img(&csp(&long), "https://a.test/x"));
        assert!(img(&csp(&long), "https://cdn.site119.test/x"));
        assert!(!img(&csp(&long), "https://other.test/x"));
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for s in [
            "img-src %",
            "img-src %zz%",
            "img-src a:%:",
            "img-src ://",
            "img-src https://:",
            "img-src *:*",
            "img-src https://a.test:99999",
            "img-src 'nonce-",
            "img-src '",
            "img-src ''",
            ";;;",
            ",,,",
            "img-src \u{0}\u{ff}é",
            "img-src https://é.test",
            "img-src https://a.test/%",
            "img-src 'sha256-'",
        ] {
            let c = csp(s);
            let _ = img(&c, "https://a.test/x");
            let _ = c.allows_inline(InlineStyle::Attribute);
        }
    }

    fn ancestors(c: &Csp, doc: &str, chain: &[&str]) -> bool {
        let chain: Vec<Origin> = chain.iter().map(|s| Origin::of(&u(s))).collect();
        c.allows_ancestors(&u(doc), &chain)
    }

    #[test]
    fn frame_ancestors_match_every_ancestor_by_origin() {
        let doc = "https://b.test/f";
        let page = "https://a.test/dir/page?q#x";
        assert!(ancestors(&csp("img-src *"), doc, &[page]));
        assert!(!csp("img-src *").has_frame_ancestors());
        let c = csp("frame-ancestors 'none'");
        assert!(c.has_frame_ancestors());
        assert!(!ancestors(&c, doc, &[page]));
        // No ancestors (a top-level document): nothing to check.
        assert!(ancestors(&c, doc, &[]));
        // `'self'` is the framed document's origin.
        let c = csp("frame-ancestors 'self'");
        assert!(!ancestors(&c, doc, &[page]));
        assert!(ancestors(&c, "https://a.test/f", &[page]));
        // Hosts, wildcards and ports; the ancestor's path is not part of the match.
        let c = csp("frame-ancestors https://a.test");
        assert!(ancestors(&c, doc, &[page]));
        assert!(!ancestors(&c, doc, &["https://a.test:8443/"]));
        assert!(!ancestors(&c, doc, &["http://a.test/"]));
        assert!(ancestors(
            &csp("frame-ancestors *.a.test a.test"),
            doc,
            &["https://x.a.test/"]
        ));
        assert!(ancestors(&csp("frame-ancestors *"), doc, &[page]));
        assert!(ancestors(&csp("frame-ancestors https:"), doc, &[page]));
        // Every ancestor of the chain must match, not only the parent.
        let c = csp("frame-ancestors https://a.test");
        assert!(ancestors(&c, doc, &["https://a.test/", "https://a.test/x"]));
        assert!(!ancestors(
            &c,
            doc,
            &["https://evil.test/", "https://a.test/x"]
        ));
        assert!(!ancestors(
            &c,
            doc,
            &["https://a.test/", "https://evil.test/"]
        ));
        // A source with a path never matches an origin.
        assert!(!ancestors(
            &csp("frame-ancestors https://a.test/dir/"),
            doc,
            &[page]
        ));
        // An opaque ancestor (`data:`, a sandboxed document) serializes as `null`: it matches
        // no source, not even `*`, a scheme source or `'self'` of the framed document's origin.
        for list in ["*", "data:", "'self'", "https:", "https://a.test"] {
            let c = csp(&format!("frame-ancestors {list}"));
            assert!(!ancestors(&c, doc, &["data:text/html,x"]), "{list}");
            assert!(
                !c.allows_ancestors(&u("https://a.test/f"), &[Origin::opaque()]),
                "{list}"
            );
            assert!(
                !c.allows_ancestors(
                    &u("https://a.test/f"),
                    &[Origin::of(&u("https://a.test/")), Origin::opaque()]
                ),
                "{list}"
            );
        }
        assert!(csp("frame-ancestors 'self'").allows_ancestors(
            &u("https://a.test/f"),
            &[Origin::of(&u("https://a.test/p"))]
        ));
        // Every policy must allow; the first duplicate directive counts.
        let c = Csp::parse_headers([
            "frame-ancestors https://a.test",
            "frame-ancestors https://c.test",
        ]);
        assert!(!ancestors(&c, doc, &[page]));
        let c = csp("frame-ancestors 'none'; frame-ancestors *");
        assert!(!ancestors(&c, doc, &[page]));
        let c = csp("frame-ancestors https://a.test, frame-ancestors 'self'");
        assert!(!ancestors(&c, doc, &[page]));
    }

    #[test]
    fn frame_ancestors_is_ignored_in_meta_and_fails_closed_over_the_caps() {
        let m = Csp::parse_meta("frame-ancestors 'none'; img-src 'none'");
        assert!(!m.has_frame_ancestors());
        assert!(ancestors(&m, "https://b.test/", &["https://a.test/"]));
        let mut c = Csp::default();
        c.extend(m);
        assert!(!c.has_frame_ancestors());
        // Over a size or count cap the policy blocks framing.
        let huge = format!(
            "frame-ancestors *; img-src {}",
            "a".repeat(MAX_HEADER_BYTES)
        );
        assert!(!ancestors(
            &csp(&huge),
            "https://b.test/",
            &["https://a.test/"]
        ));
        let many: Vec<String> = (0..=MAX_SOURCES).map(|i| format!("h{i}.test")).collect();
        let c = csp(&format!("frame-ancestors {}", many.join(" ")));
        assert!(!ancestors(&c, "https://b.test/", &["https://h0.test/"]));
        let dirs: Vec<String> = (0..40).map(|i| format!("x{i} y")).collect();
        let c = csp(&format!("frame-ancestors *; {}", dirs.join("; ")));
        assert!(!ancestors(&c, "https://b.test/", &["https://a.test/"]));
        // Many policies: past the cap a `'none'` list stands for the rest.
        let all: Vec<&str> = std::iter::repeat_n("frame-ancestors *", 40).collect();
        let c = Csp::parse_headers([all.join(",").as_str()]);
        assert!(!ancestors(&c, "https://b.test/", &["https://a.test/"]));
        let sixteen: Vec<&str> = std::iter::repeat_n("frame-ancestors *", MAX_POLICIES).collect();
        let c = Csp::parse_headers([sixteen.join(",").as_str()]);
        assert!(ancestors(&c, "https://b.test/", &["https://a.test/"]));
    }

    #[test]
    fn inline_scripts() {
        // No policy, or no directive that governs scripts: allowed.
        assert!(Csp::default().allows_inline_script());
        assert!(csp("img-src 'none'").allows_inline_script());
        // The fallback chain script-src-elem -> script-src -> default-src.
        assert!(!csp("script-src 'self'").allows_inline_script());
        assert!(!csp("script-src 'none'").allows_inline_script());
        assert!(!csp("default-src 'self'").allows_inline_script());
        assert!(csp("default-src 'self'; script-src 'unsafe-inline'").allows_inline_script());
        assert!(csp("script-src 'unsafe-inline'").allows_inline_script());
        assert!(!csp("script-src 'unsafe-inline'; script-src-elem 'self'").allows_inline_script());
        assert!(csp("script-src 'self'; script-src-elem 'unsafe-inline'").allows_inline_script());
        // The first duplicate counts; directive names are case-insensitive.
        assert!(!csp("script-src 'self'; script-src 'unsafe-inline'").allows_inline_script());
        assert!(csp("SCRIPT-SRC 'unsafe-inline'").allows_inline_script());
        // A nonce or a hash disables the blanket 'unsafe-inline' grant.
        assert!(!csp("script-src 'unsafe-inline' 'nonce-abc'").allows_inline_script());
        assert!(!csp("script-src 'unsafe-inline' 'sha256-abcdefg='").allows_inline_script());
        // Every policy must allow, headers and meta alike.
        assert!(!csp("script-src 'unsafe-inline', script-src 'self'").allows_inline_script());
        let mut c = csp("script-src 'unsafe-inline'");
        c.extend(Csp::parse_meta("script-src 'self'"));
        assert!(!c.allows_inline_script());
        let only_scripts = csp("script-src 'none'");
        assert!(!only_scripts.is_empty());
        let target = u("https://a.test/code");
        assert!(!only_scripts.allows_url(Destination::Script, &target, &target, false));
        assert!(only_scripts.allows_url(Destination::Image, &target, &target, false));
        assert!(!csp("default-src 'self'; script-src 'unsafe-inline'").is_empty());
    }

    #[test]
    fn inline_script_caps_fail_closed() {
        let long = format!(
            "script-src 'unsafe-inline' {}",
            "a".repeat(MAX_HEADER_BYTES)
        );
        assert!(!csp(&long).allows_inline_script());
        let dirs: Vec<String> = (0..40).map(|i| format!("x{i} y")).collect();
        let c = csp(&format!("script-src 'unsafe-inline'; {}", dirs.join("; ")));
        assert!(!c.allows_inline_script());
        let many: Vec<&str> = std::iter::repeat_n("script-src 'unsafe-inline'", 40).collect();
        assert!(!Csp::parse_headers([many.join(",").as_str()]).allows_inline_script());
        let sixteen: Vec<&str> =
            std::iter::repeat_n("script-src 'unsafe-inline'", MAX_POLICIES).collect();
        assert!(Csp::parse_headers([sixteen.join(",").as_str()]).allows_inline_script());
    }
}

#[test]
fn reporting_preserves_constraints_and_observes_only_the_refusing_list() {
    let first = "script-src 'nonce-abcd' 'unsafe-eval'; style-src 'unsafe-inline'; connect-src *";
    let refusing = "default-src 'none'; script-src 'nonce-efgh' 'report-sample'; style-src-attr 'report-sample'";
    let mut csp = Csp::parse_headers([first, refusing]);
    let report = csp
        .refused_inline_script_with(Some("abcd"), false, |_| false)
        .unwrap();
    assert_eq!(&*report.original_policy, refusing);
    assert!(report.report_sample);
    let other = csp
        .refused_inline_script_with(None, false, |_| false)
        .unwrap();
    assert_eq!(&*other.original_policy, first);
    assert!(!other.report_sample);
    assert!(
        csp.refused_style(InlineStyle::Attribute)
            .unwrap()
            .report_sample
    );
    assert!(
        !csp.refused_style(InlineStyle::Element {
            nonce: None,
            hashes: &[]
        })
        .unwrap()
        .report_sample
    );
    assert!(!csp.allows_eval());
    assert!(csp.script_reporting(false).unwrap().report_sample);
    let doc = Url::parse("https://one.test/doc").unwrap();
    let blocked = csp
        .refused_url(Destination::Connect, &doc, &doc, false)
        .unwrap();
    assert_eq!(&*blocked.original_policy, refusing);
    assert!(!blocked.report_sample);
    // Neither report-only keywords nor formatting may exhaust the constraint cap.
    let original = csp.clone();
    for i in 1..=MAX_POLICIES + 2 {
        csp.retain_constraints(&Csp::parse_meta(&format!("script-src 'nonce-abcd' 'unsafe-eval'; style-src 'unsafe-inline'; connect-src *{} 'report-sample'"," ".repeat(i))));
    }
    assert_eq!(original, csp);
}

#[test]
fn reporting_obeys_first_directive_and_overflow_without_echoing_oversized_policies() {
    let policy = Csp::parse_meta(
        "script-src-elem 'none'; script-src-elem 'report-sample'; script-src 'unsafe-eval'",
    );
    let r = policy
        .refused_inline_script_with(None, false, |_| false)
        .unwrap();
    assert!(!r.report_sample);
    assert!(policy.allows_eval() && policy.script_reporting(false).is_none());
    let huge = Csp::parse_headers([&*"X".repeat(MAX_HEADER_BYTES + 1)]);
    let r = huge
        .refused_inline_script_with(None, false, |_| false)
        .unwrap();
    assert!(r.original_policy.is_empty() && !r.report_sample);
    assert!(!huge.allows_eval() && !huge.allows_inline_handler());
}

#[test]
fn trusted_types_directives_parse_from_headers_and_meta() {
    let none = Csp::parse_headers(["img-src *"]);
    assert!(!none.requires_trusted_types() && !none.has_trusted_types());
    assert!(none.trusted_types_policy_violations("x", false).is_empty());
    // A policy with only Trusted Types directives is kept for them (and empty for loads).
    let header = Csp::parse_headers(["require-trusted-types-for 'script'; trusted-types a b-c"]);
    assert!(header.requires_trusted_types() && header.is_empty());
    assert!(
        header
            .trusted_types_policy_violations("a", false)
            .is_empty()
    );
    assert!(
        header
            .trusted_types_policy_violations("b-c", false)
            .is_empty()
    );
    assert_eq!(header.trusted_types_policy_violations("c", false).len(), 1);
    assert_eq!(header.trusted_types_sink_violations().len(), 1);
    let meta = Csp::parse_meta("REQUIRE-TRUSTED-TYPES-FOR 'SCRIPT'");
    assert!(meta.requires_trusted_types());
    assert!(
        meta.trusted_types_policy_violations("anything", true)
            .is_empty()
    );
    // Other sink groups require nothing; the first directive counts.
    let other = Csp::parse_headers([
        "require-trusted-types-for 'style'; require-trusted-types-for 'script'",
    ]);
    assert!(!other.requires_trusted_types());
    // Meta after header: both apply.
    let mut both = Csp::parse_headers(["trusted-types a"]);
    assert!(!both.requires_trusted_types());
    both.extend(Csp::parse_meta(
        "require-trusted-types-for 'script'; trusted-types b",
    ));
    assert!(both.requires_trusted_types());
    // Every policy must allow the name.
    assert_eq!(both.trusted_types_policy_violations("a", false).len(), 1);
    assert_eq!(both.trusted_types_policy_violations("b", false).len(), 1);
    let mut kept = Csp::parse_headers(Vec::<&str>::new());
    kept.retain_constraints(&both);
    assert!(kept.requires_trusted_types());
    assert_eq!(kept.trusted_types_policy_violations("b", false).len(), 1);
}

#[test]
fn trusted_types_names_keywords_and_duplicates() {
    let v = |policy: &str, name: &str, created: bool| {
        !Csp::parse_headers([policy])
            .trusted_types_policy_violations(name, created)
            .is_empty()
    };
    // An empty value and 'none' alone allow nothing; 'none' with a name is ignored.
    assert!(v("trusted-types", "a", false));
    assert!(v("trusted-types 'none'", "a", false));
    assert!(v("trusted-types 'NONE'", "default", false));
    assert!(!v("trusted-types 'none' a", "a", false));
    assert!(v("trusted-types 'none' a", "b", false));
    // Wildcard, case-sensitive names, the name grammar.
    assert!(!v("trusted-types *", "any thing", false));
    assert!(v("trusted-types Abc", "abc", false));
    assert!(!v("trusted-types a#=_/@.%-1", "a#=_/@.%-1", false));
    assert!(v("trusted-types a'b", "a'b", false));
    assert!(v("trusted-types 'a'", "'a'", false));
    // Duplicates need 'allow-duplicates', the wildcard does not grant them.
    assert!(v("trusted-types a", "a", true));
    assert!(v("trusted-types *", "a", true));
    assert!(!v("trusted-types a 'allow-duplicates'", "a", true));
    assert!(!v("trusted-types * 'Allow-Duplicates'", "default", true));
    // 'allow-duplicates' alone allows no name.
    assert!(v("trusted-types 'allow-duplicates'", "a", false));
    // The first directive counts.
    assert!(!v("trusted-types a; trusted-types b", "a", false));
    assert!(v("trusted-types a; trusted-types b", "b", false));
}

#[test]
fn trusted_types_caps_fail_closed() {
    // Too many names or a name too long: no policy may be created.
    let many: String = (0..=MAX_TRUSTED_TYPES_NAMES)
        .map(|i| format!(" n{i}"))
        .collect();
    let c = Csp::parse_headers([&*format!("trusted-types{many}")]);
    assert_eq!(c.trusted_types_policy_violations("n0", false).len(), 1);
    let at: String = (0..MAX_TRUSTED_TYPES_NAMES)
        .map(|i| format!(" n{i}"))
        .collect();
    let c = Csp::parse_headers([&*format!("trusted-types{at}")]);
    assert!(c.trusted_types_policy_violations("n0", false).is_empty());
    let long = "a".repeat(MAX_TRUSTED_TYPES_NAME_BYTES + 1);
    let c = Csp::parse_headers([&*format!("trusted-types a {long}")]);
    assert_eq!(c.trusted_types_policy_violations("a", false).len(), 1);
    // A require directive over a cap requires.
    let c = Csp::parse_headers([&*format!(
        "require-trusted-types-for {}",
        "x".repeat(MAX_TOKEN_BYTES + 1)
    )]);
    assert!(c.requires_trusted_types());
    // Oversized values and too many policies or directives: required, nothing may be created.
    let huge = Csp::parse_headers([&*format!("img-src {}", "a".repeat(MAX_HEADER_BYTES))]);
    assert!(huge.requires_trusted_types());
    assert_eq!(huge.trusted_types_policy_violations("x", false).len(), 1);
    let policies = vec!["trusted-types *"; MAX_POLICIES + 3].join(",");
    let c = Csp::parse_headers([&*policies]);
    assert!(c.requires_trusted_types());
    assert!(!c.trusted_types_policy_violations("x", false).is_empty());
    let dirs: String = (0..=MAX_DIRECTIVES).map(|i| format!("x-{i} a;")).collect();
    let c = Csp::parse_headers([&*format!("trusted-types *; {dirs}")]);
    assert!(c.requires_trusted_types());
    assert!(!c.trusted_types_policy_violations("x", false).is_empty());
    // Sixteen ordinary policies without Trusted Types require nothing.
    let sixteen = vec!["img-src *"; MAX_POLICIES].join(",");
    assert!(!Csp::parse_headers([&*sixteen]).requires_trusted_types());
}

#[test]
fn trusted_types_report_only_never_refuses() {
    let mut c = Csp::parse_headers(["img-src *"]);
    c.add_report_only_headers([
        "require-trusted-types-for 'script'; trusted-types a; script-src 'report-sample'",
    ]);
    assert!(!c.requires_trusted_types());
    let sinks = c.trusted_types_sink_violations();
    assert_eq!(sinks.len(), 1);
    assert!(sinks[0].report_only && sinks[0].refusal.report_sample);
    let create = c.trusted_types_policy_violations("b", false);
    assert!(create.len() == 1 && create[0].report_only);
    // Report-only overflow is dropped, never enforced.
    let mut c = Csp::default();
    c.add_report_only_headers([&*vec!["trusted-types 'none'"; MAX_POLICIES + 4].join(",")]);
    c.add_report_only_headers([&*format!("trusted-types {}", "a".repeat(MAX_HEADER_BYTES))]);
    assert!(!c.requires_trusted_types());
    let v = c.trusted_types_policy_violations("a", false);
    assert!(v.len() == MAX_POLICIES && v.iter().all(|v| v.report_only));
    // Enforced and report-only together: enforced first.
    let mut c = Csp::parse_headers(["require-trusted-types-for 'script'"]);
    c.add_report_only_headers(["require-trusted-types-for 'script'"]);
    let v = c.trusted_types_sink_violations();
    assert!(v.len() == 2 && !v[0].report_only && v[1].report_only);
    assert_eq!(
        &*v[0].refusal.original_policy,
        "require-trusted-types-for 'script'"
    );
}

#[test]
fn blob_workers_require_an_explicit_scheme_in_each_effective_list() {
    for name in ["worker-src", "child-src", "script-src", "default-src"] {
        for value in ["", "*", "'self'", "'none'", "https:"] {
            let rule = format!("{name} {value}; default-src blob:");
            assert!(!Csp::parse_meta(&rule).allows_blob_worker(), "{rule}");
        }
        assert!(Csp::parse_meta(&format!("{name} BLOB:; default-src 'none'")).allows_blob_worker());
    }
    assert!(
        Csp::parse_meta("worker-src blob:; child-src 'none'; script-src 'none'")
            .allows_blob_worker()
    );
    assert!(Csp::parse_meta("child-src blob:; script-src 'none'").allows_blob_worker());
    assert!(!Csp::parse_meta("script-src-elem blob:; script-src 'none'").allows_blob_worker());
    let mut c = Csp::parse_meta("worker-src blob:, child-src *");
    assert!(!c.allows_blob_worker());
    c.retain_constraints(&Csp::parse_meta("worker-src blob:"));
    assert!(!c.allows_blob_worker());
    assert!(Csp::default().allows_blob_worker());
}

#[test]
fn strict_dynamic_decides_by_who_asks() {
    let page = Url::parse("https://a.test/").unwrap();
    let other = Url::parse("https://b.test/s.js").unwrap();
    let script =
        |c: &Csp, nonce, inserted| c.allows_script_url(&other, &page, false, nonce, &[], inserted);
    let c = Csp::parse_meta("script-src 'nonce-n' 'strict-dynamic' https: 'unsafe-inline'");
    assert!(c.passes_trust_on());
    assert!(script(&c, None, true) && !script(&c, None, false) && script(&c, Some("n"), false));
    assert!(c.allows_inline_script_with(None, true, |_| false));
    assert!(!c.allows_inline_script() && !c.allows_inline_handler());
    assert!(c.allows_blob_worker() && c.refused_worker_url(&other, &page, false).is_none());
    assert!(c.allows_url(Destination::Script, &other, &page, false));
    // Lists of other directives keep their sources, and `'none'` stays `'none'`.
    let c = Csp::parse_meta("script-src 'strict-dynamic'; worker-src 'self'; img-src 'self'");
    assert!(!c.allows_blob_worker() && c.refused_worker_url(&other, &page, false).is_some());
    assert!(!c.allows_url(Destination::Image, &other, &page, false));
    for rule in ["script-src 'none'", "script-src 'nonce-n' 'self'"] {
        let mut c = Csp::parse_meta(rule);
        assert!(!c.passes_trust_on() && !script(&c, None, true));
        assert!(!c.allows_inline_script_with(None, true, |_| false));
        c.extend(Csp::parse_meta("script-src 'strict-dynamic'"));
        assert!(c.passes_trust_on() && !script(&c, None, true), "{rule}");
        assert!(!c.allows_blob_worker());
    }
}

#[test]
fn report_only_subresources_are_bounded_and_do_not_change_enforcement() {
    let source = Url::parse("https://a.test/").unwrap();
    let target = Url::parse("https://b.test/i").unwrap();
    let mut monitors = Csp::default();
    let rule = "default-src 'none'; style-src-elem 'nonce-ok'";
    monitors.add_report_only_headers(std::iter::repeat_n(rule, MAX_POLICIES + 10));
    let mut c = Csp::default();
    c.extend(monitors);
    assert!(c.is_empty());
    assert!(c.allows_url(Destination::Image, &target, &source, false));
    let rows: Vec<_> = c
        .resource_reports(Destination::Image, &target, &source, false)
        .collect();
    assert_eq!(rows.len(), MAX_POLICIES);
    assert!(
        rows.iter()
            .all(|r| r.report_only && &*r.original_policy == rule)
    );
    assert_eq!(
        c.style_reports(InlineStyle::Element {
            nonce: Some("ok"),
            hashes: &[]
        })
        .count(),
        0
    );
    assert_eq!(
        c.style_reports(InlineStyle::Attribute).count(),
        MAX_POLICIES
    );
    c.extend(Csp::parse_headers(["img-src 'none'"]));
    assert!(!c.allows_url(Destination::Image, &target, &source, false));
    assert!(
        !c.refused_url(Destination::Image, &target, &source, false)
            .unwrap()
            .report_only
    );
}
