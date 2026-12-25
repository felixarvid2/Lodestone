//! `<link rel=preload>` for fonts, scripts and images (HTML §4.6.7.20, Preload §2).
//!
//! The response goes into the HTTP cache of the engine's fetcher and nowhere else: what uses the
//! resource later asks for it as it always does, and finds it there or waits for the request that
//! is on its way. A fetcher that keeps nothing ([`Fetcher::keeps_responses`]) would fetch each
//! file twice, so with one nothing is preloaded. The bytes are not decoded, compiled or shown to
//! the page, and pass the same policies as the later request.
//!
//! Nothing is fetched, and no event fires, for a link with another `as`, a `type` the engine
//! does not use, a `media` other than `all`, `imagesrcset`, a font without `crossorigin` (fonts
//! load in `cors` mode), or a script that the page's CSP allows only for its nonce. The view and
//! the window's `load` event do not wait for a preload.

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use lode_dom::ElementData;
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::{CancelToken, Destination, FetchRequest, Fetcher, Origin, limits};
use url::Url;

use crate::crossorigin::CrossOrigin;
use crate::net::Place;
use crate::referrer::NavReferrer;
use crate::{ResourceDecision, ResourcePolicy, ResourceRequest};

/// Most files that one document preloads in its life.
pub(crate) const MAX_PRELOADS: usize = 64;
/// Most of them on their way at a time.
const MAX_IN_FLIGHT: usize = 8;

/// What a preloaded file is for (the `as` attribute).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum As {
    Font,
    Script,
    Image,
}

impl As {
    fn of(el: &ElementData) -> Option<As> {
        let name = el.attr("as")?;
        let is = |kind: &str| name.eq_ignore_ascii_case(kind);
        let kind = match () {
            _ if is("font") => As::Font,
            _ if is("script") => As::Script,
            _ if is("image") => As::Image,
            _ => return None,
        };
        let ty = el.attr("type").unwrap_or("").trim();
        (ty.is_empty() || kind.uses(ty)).then_some(kind)
    }

    fn uses(self, ty: &str) -> bool {
        let ty = ty.to_ascii_lowercase();
        match self {
            As::Font => {
                let name = ty.strip_prefix("font/");
                name.or_else(|| ty.strip_prefix("application/"))
                    .and_then(|n| n.rsplit('-').next())
                    .is_some_and(|n| {
                        matches!(
                            n,
                            "woff2" | "woff" | "ttf" | "otf" | "truetype" | "opentype"
                        )
                    })
            }
            As::Script => crate::script::is_javascript_type(&ty),
            As::Image => matches!(
                &*ty,
                "image/png"
                    | "image/jpeg"
                    | "image/gif"
                    | "image/webp"
                    | "image/bmp"
                    | "image/svg+xml"
            ),
        }
    }

    pub(crate) fn destination(self) -> Destination {
        match self {
            As::Font => Destination::Font,
            As::Script => Destination::Script,
            As::Image => Destination::Image,
        }
    }

    /// The `Accept` header of the request that will use the file: the cache tells apart requests
    /// that differ in it.
    fn accept(self) -> Option<&'static str> {
        match self {
            As::Font => Some(crate::fonts::ACCEPT),
            As::Script => None,
            As::Image => Some(crate::images::ACCEPT),
        }
    }

    fn max_bytes(self) -> u64 {
        match self {
            As::Font => limits::MAX_FONT_BYTES,
            As::Script | As::Image => limits::MAX_IMAGE_BYTES,
        }
    }
}

/// What makes two preloads the same.
pub(crate) type PreloadKey = (Url, CrossOrigin, As);

/// What the preload link `el` names, `None` when it loads nothing here.
pub(crate) fn key(
    el: &ElementData,
    (document, base): (&Url, &Url),
    csp: &lode_net::Csp,
) -> Option<PreloadKey> {
    let rel = el.attr("rel")?;
    if !(rel.split_ascii_whitespace()).any(|t| t.eq_ignore_ascii_case("preload"))
        || el.attr("imagesrcset").is_some()
        || !matches!(el.attr("media").unwrap_or("").trim(), "" | "all")
    {
        return None;
    }
    let kind = As::of(el)?;
    let href = el.attr("href")?.trim();
    if href.is_empty() || href.len() > lode_js::dom::navigation::MAX_URL_BYTES {
        return None;
    }
    let mut url = base.join(href).ok()?;
    url.set_fragment(None);
    let cors = CrossOrigin::from_attr(el.attr("crossorigin"));
    let usable = matches!(url.scheme(), "http" | "https")
        && match kind {
            As::Font => cors == CrossOrigin::Anonymous,
            As::Script => {
                csp.is_empty() || csp.allows_script_url(&url, document, false, None, &[], false)
            }
            As::Image => true,
        };
    usable.then_some((url, cors, kind))
}

/// One preload that has not begun.
#[derive(Clone)]
pub(crate) struct Preload {
    pub(crate) key: PreloadKey,
    /// `key`'s URL, upgraded for mixed content.
    url: Url,
    referrer: NavReferrer,
}

/// The preloads of one document, kept in its `SheetCache`.
#[derive(Default)]
pub(crate) struct Preloads {
    /// How each ended (`None`: not yet).
    known: HashMap<PreloadKey, Option<bool>>,
    queue: VecDeque<Preload>,
    in_flight: usize,
}

impl Preloads {
    /// How the preload of `key` ended (`None`: not yet), which this begins when it is new.
    /// `Err` when the document has had too many.
    pub(crate) fn ask(
        &mut self,
        key: &PreloadKey,
        document: &Url,
        referrer: NavReferrer,
    ) -> Result<Option<bool>, ()> {
        if let Some(known) = self.known.get(key) {
            return Ok(*known);
        }
        if self.known.len() >= MAX_PRELOADS {
            return Err(());
        }
        let destination = key.2.destination();
        let url = match policy::check_request(&key.0, destination, Initiator::Document(document)) {
            Verdict::Allow => Some(key.0.clone()),
            Verdict::Upgrade(upgraded) => Some(upgraded),
            _ => None,
        };
        let outcome = match url {
            Some(url) => {
                self.queue.push_back(Preload {
                    key: key.clone(),
                    url,
                    referrer,
                });
                None
            }
            None => Some(false),
        };
        self.known.insert(key.clone(), outcome);
        Ok(outcome)
    }

    /// The next one to begin.
    pub(crate) fn next(&mut self) -> Option<Preload> {
        if self.in_flight >= MAX_IN_FLIGHT {
            return None;
        }
        self.queue.pop_front()
    }

    pub(crate) fn began(&mut self) {
        self.in_flight += 1;
    }

    /// The pool had no room for `preload`.
    pub(crate) fn put_back(&mut self, preload: Preload) {
        self.queue.push_front(preload);
    }

    pub(crate) fn queue_is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// One that began has ended.
    pub(crate) fn ended(&mut self, key: &PreloadKey, ok: bool) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.known.insert(key.clone(), Some(ok));
    }

    /// Gives up those that have not begun, which are returned.
    pub(crate) fn give_up(&mut self) -> Vec<PreloadKey> {
        let keys: Vec<_> = self.queue.drain(..).map(|p| p.key).collect();
        for key in &keys {
            self.known.insert(key.clone(), Some(false));
        }
        keys
    }

    /// Gives up all of them; the running ones are cancelled by the caller.
    pub(crate) fn cancel(&mut self) {
        self.queue.clear();
        self.in_flight = 0;
        for outcome in self.known.values_mut() {
            outcome.get_or_insert(false);
        }
    }
}

/// For whom a preload is made: the document's URL and real origin, and the page's URL.
pub(crate) type For = (Url, Origin, Url);

impl Preload {
    pub(crate) fn place(&self) -> Place {
        match self.key.2 {
            As::Font | As::Script => Place::soon(&self.url),
            As::Image => Place::later(&self.url),
        }
    }

    /// Reads the file into the fetcher's cache, on a worker. Returns whether it is there.
    pub(crate) fn run(
        self,
        fetcher: &dyn Fetcher,
        policy: Option<&Arc<dyn ResourcePolicy>>,
        whom: &For,
        cancel: &CancelToken,
    ) -> bool {
        // A panicking fetcher or policy must not kill the worker.
        catch_unwind(AssertUnwindSafe(|| {
            self.fetch(fetcher, policy, whom, cancel)
        }))
        .unwrap_or(false)
    }

    fn fetch(
        self,
        fetcher: &dyn Fetcher,
        policy: Option<&Arc<dyn ResourcePolicy>>,
        (document, origin, top_level): &For,
        cancel: &CancelToken,
    ) -> bool {
        let (_, cors, kind) = self.key;
        let allowed = |url: &Url, redirected: bool| {
            policy.is_none_or(|p| {
                p.resource_request(&ResourceRequest {
                    url: url.clone(),
                    destination: kind.destination(),
                    document_url: document.clone(),
                    initiator: origin.clone(),
                    redirected,
                    mode: cors.request_mode(),
                }) == ResourceDecision::Allow
            })
        };
        if !allowed(&self.url, false) {
            return false;
        }
        let mut request = FetchRequest::new(self.url, kind.destination());
        request.referrer_policy = self.referrer.policy;
        request.initiator = Some(origin.clone());
        request.top_level_url = Some(top_level.clone());
        let mut request = cors.apply(request);
        if let Some(accept) = kind.accept() {
            request.headers.push(("Accept".into(), accept.into()));
        }
        let mut context = PolicyContext::new(Initiator::Document(document));
        context.referrer_source = Some(&self.referrer.source);
        let mut hook = |hop: &lode_net::redirect::RedirectHop<'_>| match allowed(hop.to, true) {
            true => HopDecision::Follow,
            false => HopDecision::Deny,
        };
        let limits = FetchLimits::new(kind.max_bytes(), cancel.clone());
        fetch_with_redirects(fetcher, request, context, &mut hook, &limits)
            .is_ok_and(|mut r| (200..300).contains(&r.response.status) && r.read_body().is_ok())
    }
}
