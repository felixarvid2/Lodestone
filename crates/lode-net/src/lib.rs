//! `lode-net`: the network *policy* layer of Lodestone (phase 6, milestone M3.1).
//!
//! This crate decides what may be requested, by whom and under which limits. It does not move
//! bytes: transport (DNS, TLS, connections, cache) belongs to an embedder-supplied
//! [`Fetcher`]. It contains no HTTP client, no TLS and no socket code. Cookies are the one
//! exception to "the embedder owns transport": [`CookieJar`] is an opt-in in-memory jar that the
//! built-in `HttpFetcher` can use (an embedder with its own cookie store supplies its own fetcher).
//!
//! Contents:
//! - [`Origin`] and [`Site`] (URL Standard origins; a documented site simplification).
//! - URL policy ([`policy`]): scheme allowlist per [`Destination`], the Fetch "bad ports" list,
//!   mixed content (upgrade or block), `file:` gating and top-level `data:` gating.
//! - [`CookieJar`] (`cookies`): RFC 6265bis cookies, in memory, third-party cookies blocked.
//! - The request types and the [`Fetcher`] trait, [`CancelToken`] and a [`MockFetcher`].
//! - Fetch request modes and the CORS check ([`cors`], [`RequestMode`], [`CredentialsMode`]).
//! - Bounded body reading ([`body`]) with a size limit, a deadline and cancellation.
//! - `data:` URL decoding ([`data_url`]) and the `file:` loader ([`file`]).
//! - Content Security Policy ([`csp`], [`Csp`]): the header and `<meta>` parsers and the matching for stylesheets, images and fonts.
//! - Referrer Policy ([`referrer`], [`ReferrerPolicy`]): the eight policies, parsers and the referrer computation.
//! - The limits table of `docs/design/PHASE6_NETWORK_INPUT.md` as constants ([`limits`]).
//!
//! - [`CachingFetcher`] (`cache`): an opt-in RFC 9111 private memory cache around any
//!   [`Fetcher`] ([`HttpCache`], [`CacheMode`]).
//! - The redirect driver ([`redirect::fetch_with_redirects`], M3.3) and the MIME sniffing
//!   subset ([`sniff`]).
//! - WebSocket ([`websocket`]): the transport interface and the frame codec.
//! - Resource Timing ([`timing`]): the `Timing-Allow-Origin` check over every redirect hop and
//!   the phase times and byte counts the driver measures.
//! - With the cargo feature `http-client` (not a default feature): `HttpFetcher` (M3.4), a
//!   [`Fetcher`] on ureq 3 and rustls (ring provider, platform certificate verifier) with
//!   gzip/deflate/br decoding. Certificate verification cannot be disabled.
//!
//! The engine (`lodestone::View`) calls the redirect driver and the sniffer for every `http(s)`
//! document navigation when the embedder supplies a [`Fetcher`]; `lode-shell --allow-network`
//! supplies an `HttpFetcher`. Images and stylesheets over the network are not loaded yet.

pub mod blob;
pub mod body;
mod cache;
/// The network default, also exposed by the page's Navigator. It has the form that servers expect
/// of a browser and names this one, not another: many sites refuse what does not begin with
/// `Mozilla/5.0`. It tells the kind of system, and nothing more exact than other browsers do.
pub const DEFAULT_USER_AGENT: &str = concat!(
    "Mozilla/5.0 (",
    system!(),
    ") AppleWebKit/537.36 (KHTML, like Gecko) Lodestone/",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);

#[cfg(windows)]
macro_rules! system {
    () => {
        "Windows NT 10.0; Win64; x64"
    };
}
#[cfg(target_os = "macos")]
macro_rules! system {
    () => {
        "Macintosh; Intel Mac OS X 10_15_7"
    };
}
#[cfg(not(any(windows, target_os = "macos")))]
macro_rules! system {
    () => {
        "X11; Linux x86_64"
    };
}
use system;

pub mod cookies;
pub mod cors;
pub mod csp;
pub mod data_url;
pub mod file;
pub mod form;
#[cfg(feature = "http-client")]
mod http;
mod join;
pub mod limits;
mod mock;
#[cfg(feature = "http-client")]
mod names;
mod origin;
pub mod policy;
pub mod preflight;
#[cfg(feature = "http-client")]
mod reach;
pub mod redirect;
pub mod referrer;
mod request;
pub mod sniff;
#[cfg(feature = "http-client")]
mod socket;
mod space;
pub mod timing;
pub mod websocket;

pub use cache::{CacheLimits, CacheStats, CachingFetcher, HttpCache};
pub use cookies::{Cookie, CookieJar, SameSite, SiteContext};
pub use csp::{Csp, InlineStyle, TrustedTypesViolation};
#[cfg(feature = "http-client")]
pub use http::HttpFetcher;
pub use join::{join_url, join_url_in};
pub use mock::MockFetcher;
pub use origin::{Origin, Site};
pub use policy::{BlockReason, Initiator, Verdict};
pub use referrer::ReferrerPolicy;
pub use request::{
    CacheMode, CacheState, CancelToken, CredentialsMode, Destination, FetchError, FetchRequest,
    FetchResponse, Fetcher, Method, RequestMode, Transfer,
};
pub use space::AddressSpace;
pub use url::Url;
