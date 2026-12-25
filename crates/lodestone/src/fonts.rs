//! Web fonts: loading the faces of a page's `@font-face` rules (CSS Fonts 4 §4).
//!
//! The rules of the author sheets ([`lode_css::Stylesheet::font_faces`], so `@media`-gated ones
//! only while their query matches) are *declared* in cascade order, at most
//! [`MAX_DECLARED_FACES`] per page; later ones are ignored. A face is only fetched when the
//! layout has text it is to draw: the family is named in `font-family`, no other face of it
//! matches the weight, style and width better, and a character is inside its `unicode-range`
//! ([`FontContext::needed_faces`]). Every style pass, arriving face and pump checks again.
//! Declared faces that nothing uses cost nothing.
//!
//! The `src` list of a rule is tried in order. An entry is skipped when its `format()` / `tech()`
//! is not one the engine supports (everything but `truetype`, `opentype`, `woff` and `woff2`,
//! also with `-variations`)
//! and `local()` entries are skipped (installed fonts are matched through `font-family` names
//! with [`crate::EngineConfig::system_fonts`], not through `src: local()`). The first entry
//! that loads and parses as a font ([`lode_text::WebFont::parse`]) wins; an entry that is
//! blocked, cannot be read, is over a cap or is not a valid font moves on to the next one, and a
//! rule with no entry left has failed (the text stays on the fallback faces).
//!
//! Each URL is looked at like an image's, with destination `Font`. A font is fetched in `cors`
//! mode with credentials `same-origin` (CSS Fonts 4 section 4.9, see [`lode_net::cors`]): a
//! cross-origin `http(s)` font needs `Access-Control-Allow-Origin` (`*` or the page's origin)
//! or the entry fails and the next `src` entry is tried, so a page without it keeps the
//! fallback faces. Same-origin fonts and `data:` fonts need nothing, and no cookies go to a
//! cross-origin font host.
//! - `lode_net::policy::check_request` (scheme allowlist, bad ports, `file:` only from a `file:`
//!   document, and mixed content: an `http:` font on an `https:` page is blocked, unlike an image
//!   which is upgraded);
//! - the embedder's [`ResourcePolicy`] (a block queues [`crate::ViewEvent::ResourceBlocked`] with
//!   destination `Font`; on `http(s)` every redirect hop is asked too);
//! - `data:` URLs through `lode_net::data_url`, and `file:` URLs with `lode_net::file` when
//!   [`crate::EngineConfig::allow_file_urls`] is on, both synchronously during the style pass;
//! - `http(s)` asynchronously on the worker pool, the body read under
//!   [`limits::MAX_FONT_BYTES`] and parsed on the worker, so the embedder thread only receives a
//!   validated font.
//!
//! **A full worker queue.** The engine's worker queue is shared by every view. A source whose
//! job it refuses because it is full is not a failed load: the rule stays on that entry, queued
//! in order and loading (it counts in `View::pending_subresources` and holds `LoadFinished`).
//! The first refusal wakes the view's hub and `View::pump` submits the queue again every
//! `net::POOL_RETRY_DELAY` of its own clock ([`PageFonts::retry_refused`]), each time as a new
//! job, so every check of a font fetch (mixed content, CSP `font-src` and the embedder's policy
//! for the URL and every redirect hop, CORS, the referrer) runs again for the same document. A
//! document's queued sources share one bound, `net::MAX_POOL_WAIT` from the first pump after a
//! refusal with none of its jobs accepted since: then all of them count as failed loads at
//! once, and each rule moves on to its next `src` entry (whose fetch may wait for the pool in
//! turn) or fails. `View::stop` drops the queue (those faces stay unloaded).
//!
//! **Font display.** There is no invisible text period: until a face arrives text uses the
//! fallback faces (the behaviour of `font-display: swap`, whatever the descriptor says; the
//! descriptor is parsed and has no other effect). When a face arrives the view lays the page out
//! again with the new face and invalidates a frame; `LoadFinished` waits for pending fonts as
//! it does for images. A face that is registered changes what `font-family` selects, so the
//! page's shaped-text cache is dropped then.
//!
//! **Scope.** Every page has its own [`FontContext`] fork: faces of one page never reach another
//! page or view. A frame's document has its
//! own loader too ([`PageFonts::for_frame`], a context linked to the page's so that the page can paint
//! it, see `FontContext::fork_linked`): its faces are matched by its own text only, and its
//! requests use its CSP, base URL and referrer. Limits: [`MAX_DECLARED_FACES`] rules,
//! [`limits::MAX_FONT_BYTES`] per font,
//! [`limits::MAX_FONTS_TOTAL_BYTES`] of encoded font data per page, at most
//! [`limits::MAX_SUBRESOURCE_REQUESTS`] source attempts per page and
//! `MAX_CONCURRENT_FETCHES_PER_VIEW` fetches in flight (font fetches have their own slots).
//! `size-adjust` scales the face's outlines, advances and metrics, and the metric overrides
//! replace its vertical metrics (see `lode_text::FontContext`). The `font-feature-settings` and
//! `font-variation-settings` descriptors give defaults for the face, overridden by the element's
//! properties (CSS Fonts 4 §7.2). Not supported: font collections, `local()` and `font-display`
//! timing.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lode_css::{FontFaceRule, FontFaceStyle, FontSource, Stylesheet, Viewport};
use lode_net::limits;
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::{
    CancelToken, CredentialsMode, Destination, FetchRequest, Fetcher, Origin, ReferrerPolicy,
};
use lode_text::{FaceRule, Family, FontContext, FontQuery, WebFaceDesc, WebFont, WebStyle};
use url::Url;

/// The `ch` and `ex` of named faces for the cascade (CSS Values 4 §6.1.1): the
/// x-height and the advance of "0" of the first available face of an element's `font-family`,
/// as parts of the font size. A generic family answers `None`, so the
/// constants of [`lode_css::font_unit_ratios`] stay in force; a face without a usable `x` or
/// `0` glyph gives 0.5 em. Answers are cached per families and [`Key`] for the
/// life of one style pass, so resolving many lengths measures a face once.
pub(crate) struct FontUnits<'a> {
    ctx: &'a FontContext,
    cache: std::cell::RefCell<UnitCache>,
}

/// By [`Key`], then by families: the cascade asks twice per element, so a
/// hit must not copy the family list to make a key.
#[derive(Default)]
struct UnitCache {
    answers: std::collections::HashMap<Key, FamilyAnswers>,
    len: usize,
}

/// Generic family, weight, italic, and the bits of the optical size (0 for faces without one).
type Key = (u8, u16, bool, u32);
type FamilyAnswers = std::collections::HashMap<Vec<String>, Answer>;

#[derive(Copy, Clone)]
enum Answer {
    Ratios(Option<lode_css::FontUnitRatios>),
    /// The face has another shape at every size: the answers are kept by size.
    Optical,
}

/// The `Accept` header of a request for a font.
pub(crate) const ACCEPT: &str = "font/woff2,font/woff,font/ttf,font/otf,*/*;q=0.5";

/// The size the faces are measured at: large, so the rounding of glyph metrics is negligible.
const MEASURE_PX: f32 = 1000.0;

impl<'a> FontUnits<'a> {
    pub(crate) fn new(ctx: &'a FontContext) -> Self {
        FontUnits {
            ctx,
            cache: Default::default(),
        }
    }
}

impl FontUnits<'_> {
    fn query(style: &lode_css::ComputedStyle) -> FontQuery {
        let family = match style.font_family {
            lode_css::GenericFamily::SansSerif => Family::SansSerif,
            lode_css::GenericFamily::Serif => Family::Serif,
            lode_css::GenericFamily::Monospace => Family::Monospace,
        };
        FontQuery {
            family,
            weight: style.font_weight.clamp(100, 900),
            italic: style.font_style != lode_css::FontStyle::Normal,
        }
    }

    /// Bounded by the distinct `font-family` lists of the document; a hostile page cannot grow it
    /// past the cap (past it nothing more is cached).
    fn keep(&self, key: Key, names: &[String], answer: Answer) {
        let mut cache = self.cache.borrow_mut();
        if cache.len < 4096 {
            cache.len += 1;
            let families = cache.answers.entry(key).or_default();
            families.insert(names.to_vec(), answer);
        }
    }

    fn primary_face(&self, style: &lode_css::ComputedStyle) -> lode_text::FontId {
        let font = self.ctx.select_styled(
            &Self::query(style),
            &style.font_family_names,
            &lode_text::FaceStyle {
                weight: style.font_weight,
                width: style.font_stretch,
                slant: style.font_style.slant(),
                synthesize_bold: style.font_synthesis_weight,
            },
        );
        self.ctx.vary_font(font, &[(*b"opsz", optical_size(style))])
    }
}
impl lode_css::FontMetricsSource for FontUnits<'_> {
    fn math_script_percentages(&self, parent: &lode_css::ComputedStyle) -> Option<(u8, u8)> {
        self.ctx.math_script_percentages(self.primary_face(parent))
    }
    fn has_substitution(&self, style: &lode_css::ComputedStyle, tag: [u8; 4]) -> bool {
        self.ctx.has_substitution(self.primary_face(style), tag)
    }
    fn normal_line_height(&self, style: &lode_css::ComputedStyle) -> f32 {
        let m = (self.ctx).metrics(self.primary_face(style), style.font_size);
        // In whole pixels, as the lines of the layout are.
        m.ascent.round() + m.descent.round() + m.line_gap.round()
    }
    fn aspect_ratio(&self, style: &lode_css::ComputedStyle, metric: lode_css::FontAspect) -> f32 {
        use lode_css::FontAspect::*;
        let font = self.primary_face(style);
        let value = match metric {
            ExHeight => self.ctx.x_height(font, MEASURE_PX),
            CapHeight => self.ctx.cap_height(font, MEASURE_PX),
            ChWidth => self.ctx.zero_advance(font, MEASURE_PX),
            IcWidth | IcHeight => {
                self.ctx
                    .ideographic_advance(font, MEASURE_PX, metric == IcHeight)
            }
        };
        value / MEASURE_PX
    }
    fn unit_ratios(&self, style: &lode_css::ComputedStyle) -> Option<lode_css::FontUnitRatios> {
        let names = &style.font_family_names[..];
        // A named face can be bundled even with system and web fonts disabled.
        if names.is_empty() {
            return None;
        }
        let query = Self::query(style);
        let mut key = (query.family as u8, style.font_weight, query.italic, 0);
        let answer = |key| {
            let cache = self.cache.borrow();
            let families: &FamilyAnswers = cache.answers.get(&key)?;
            families.get(names).copied()
        };
        let optical = match answer(key) {
            Some(Answer::Ratios(hit)) => return hit,
            Some(Answer::Optical) => true,
            None => {
                let face = self.ctx.first_available_face(&query, names);
                let optical = face.is_some_and(|font| self.ctx.has_axis(font, *b"opsz"));
                if optical {
                    self.keep(key, names, Answer::Optical);
                }
                optical
            }
        };
        if optical {
            key.3 = optical_size(style).to_bits();
            if let Some(Answer::Ratios(hit)) = answer(key) {
                return hit;
            }
        }
        let ratios = self.ctx.first_available_face(&query, names).map(|font| {
            // A variable web face is measured at the weight and the size it is used with.
            let font = if self.ctx.is_web(font) {
                let at = lode_text::FaceStyle {
                    weight: style.font_weight,
                    width: 100.0,
                    slant: 0.0,
                    synthesize_bold: false,
                };
                let font = self.ctx.select_styled(&query, names, &at);
                if optical {
                    (self.ctx).vary_font(font, &[(*b"opsz", optical_size(style))])
                } else {
                    font
                }
            } else {
                font
            };
            let ratio = |v: f32| {
                let r = v / MEASURE_PX;
                if r.is_finite() && r >= 0.0 { r } else { 0.5 }
            };
            lode_css::FontUnitRatios {
                ch: ratio(self.ctx.zero_advance(font, MEASURE_PX)),
                ex: ratio(self.ctx.x_height(font, MEASURE_PX)),
            }
        });
        self.keep(key, names, Answer::Ratios(ratios));
        ratios
    }
}

/// The `opsz` that the text of `style` is drawn with.
fn optical_size(style: &lode_css::ComputedStyle) -> f32 {
    let own = style.font_variation_settings.iter();
    match own.rev().find(|v| v.tag == *b"opsz") {
        Some(v) => v.value,
        None if style.font_optical_sizing == lode_css::FontOpticalSizing::Auto => style.font_size,
        None => f32::NAN,
    }
}

use crate::net::{Job, Place, PoolPoll, PoolWait, SubmitError, WakeHub, WorkerPool};
use crate::{ResourceDecision, ResourcePolicy, ResourceRequest};

/// `@font-face` rules a page declares (the rest are ignored).
pub const MAX_DECLARED_FACES: usize = 2048;

/// The index of an item that `is` holds for, looking at `near` first: lists of faces are read in
/// their own order again and again.
fn position_near<T>(items: &[T], near: usize, is: impl Fn(&T) -> bool) -> Option<usize> {
    if items.get(near).is_some_and(&is) {
        return Some(near);
    }
    items.iter().position(is)
}

/// What loading the current page's web fonts did (see [`crate::View::font_stats`]).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct FontStats {
    /// `@font-face` rules declared (valid, in matching `@media` blocks, up to the cap).
    pub declared: usize,
    /// Faces registered (a rule whose `src` entry loaded and parsed).
    pub loaded: usize,
    /// Rules that failed: every usable `src` entry was blocked, unreadable, over a cap or not a
    /// valid font, or there was none.
    pub failed: usize,
    /// Rules with a fetch queued or running.
    pub pending: usize,
    /// Encoded font bytes read.
    pub bytes: u64,
}

/// What a page's font loader needs from the view to fetch on the worker pool.
#[derive(Clone)]
pub(crate) struct FontNet {
    pub(crate) pool: Arc<WorkerPool>,
    pub(crate) fetcher: Option<Arc<dyn Fetcher>>,
    pub(crate) policy: Option<Arc<dyn ResourcePolicy>>,
    pub(crate) hub: Arc<WakeHub>,
    pub(crate) tx: Sender<FontResult>,
    /// The top-level document of the requests when it is not the loader's own (a frame's
    /// document loads for the page that holds it); `None`: the loader's document.
    pub(crate) top_url: Option<Url>,
    /// The document's `blob:` URL store and its real origin, the requester of every lookup
    /// (see `lode_net::blob`); `None`: `blob:` fonts fail.
    pub(crate) blobs: Option<(lode_net::blob::SharedBlobStore, Origin)>,
    /// The document's real origin, the initiator of its requests (`Origin: null` and CORS
    /// checks against an opaque origin for a sandboxed frame without `allow-same-origin`);
    /// `None`: the origin of the document URL.
    pub(crate) origin: Option<Origin>,
}

/// A worker's answer for one `src` entry of one rule.
pub(crate) struct FontResult {
    generation: u64,
    rule: usize,
    source: usize,
    encoded: u64,
    outcome: FontOutcome,
}

impl FontResult {
    /// The loader (page or frame document) that started the fetch.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

enum FontOutcome {
    /// The font and the Resource Timing of its fetch.
    Parsed(WebFont, Box<lode_net::timing::ResourceTiming>),
    Failed,
    /// The resource policy blocked the request or a redirect hop.
    Blocked,
}

use lode_js::dom::fonts::{Registry, Status};

struct Declared {
    rule: FontFaceRule,
    // A JS-created face has identity even for identical descriptors.
    constructed: bool,
    id: Option<usize>,
    enabled: bool,
    requested: bool,
    bytes: Option<Vec<u8>>,
    status: Status,
    /// The next `src` entry to try.
    next_source: usize,
}

impl Declared {
    fn new(rule: FontFaceRule) -> Self {
        Self {
            rule,
            constructed: false,
            id: None,
            enabled: true,
            requested: false,
            bytes: None,
            status: Status::Idle,
            next_source: 0,
        }
    }
}

fn web_style(style: FontFaceStyle) -> WebStyle {
    match style {
        FontFaceStyle::Normal => WebStyle::Normal,
        FontFaceStyle::Italic => WebStyle::Italic,
        FontFaceStyle::Oblique(..) => WebStyle::Oblique,
    }
}

/// Most fonts that are fetched before a page's sheets ask for them.
const MAX_FONT_PRELOADS: usize = 8;

/// The fonts that the source of a page names in `<link rel=preload as=font>`, requested before
/// the sheets that use them are there. A face whose `src` is one of them takes over its fetch.
/// Dropping this gives them up.
#[derive(Default)]
pub(crate) struct FontPreloads {
    fetches: Vec<(Url, Arc<Mutex<Early>>)>,
    asked: usize,
    cancel: CancelToken,
}

type Deliver = Box<dyn FnOnce(u64, FontOutcome) + Send>;

/// The fetch of a preload.
enum Early {
    Running,
    Done(u64, FontOutcome),
    /// Where the answer goes that is still to come.
    Wanted(Deliver),
    Taken,
}

impl Early {
    /// Gives the answer of the fetch to `deliver`, now or when it comes.
    fn hand_over(slot: &Mutex<Early>, deliver: Deliver) {
        let mut state = slot.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *state, Early::Taken) {
            Early::Done(encoded, outcome) => {
                drop(state);
                deliver(encoded, outcome);
            }
            _ => *state = Early::Wanted(deliver),
        }
    }

    fn finish(slot: &Mutex<Early>, encoded: u64, outcome: FontOutcome) {
        let mut state = slot.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *state, Early::Taken) {
            Early::Wanted(deliver) => {
                drop(state);
                deliver(encoded, outcome);
            }
            _ => *state = Early::Done(encoded, outcome),
        }
    }
}

impl FontPreloads {
    /// Requests the fonts that `links` of `document` name, on the worker pool, as a face of the
    /// document at `document_url` does.
    pub(crate) fn request(
        &mut self,
        (document, links, base): (&lode_dom::Document, &[lode_dom::NodeId], &Url),
        net: &FontNet,
        document_url: &Url,
        referrer_policy: ReferrerPolicy,
    ) {
        let Some(fetcher) = &net.fetcher else {
            return;
        };
        for el in links.iter().filter_map(|&n| document.element(n)) {
            let Some(url) = preload_url(el, base) else {
                continue;
            };
            let url = match policy::check_request(
                &url,
                Destination::Font,
                Initiator::Document(document_url),
            ) {
                Verdict::Allow => url,
                Verdict::Upgrade(upgraded) => upgraded,
                _ => continue,
            };
            if self.asked >= MAX_FONT_PRELOADS || self.fetches.iter().any(|(u, _)| *u == url) {
                continue;
            }
            let slot = Arc::new(Mutex::new(Early::Running));
            let initiator = (net.origin.clone()).unwrap_or_else(|| Origin::of(document_url));
            let job: Job = {
                let (slot, cancel) = (Arc::clone(&slot), self.cancel.clone());
                let (fetcher, policy) = (Arc::clone(fetcher), net.policy.clone());
                let (page, top, url) = (document_url.clone(), net.top_url.clone(), url.clone());
                Box::new(move || {
                    let (encoded, outcome) = catch_unwind(AssertUnwindSafe(|| {
                        fetch_font(
                            &*fetcher,
                            policy.as_deref(),
                            (&page, &initiator, top.as_ref()),
                            &url,
                            referrer_policy,
                            &cancel,
                        )
                    }))
                    .unwrap_or((0, FontOutcome::Failed));
                    Early::finish(&slot, encoded, outcome);
                })
            };
            if net.pool.try_submit(Place::at(&url), job).is_ok() {
                self.asked += 1;
                self.fetches.push((url, slot));
            }
        }
    }

    fn take(&mut self, url: &Url) -> Option<Arc<Mutex<Early>>> {
        let at = self.fetches.iter().position(|(u, _)| u == url)?;
        Some(self.fetches.swap_remove(at).1)
    }
}

impl Drop for FontPreloads {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The font that a `<link>` preloads. Faces are fetched with CORS and without credentials for
/// another origin, so a link that asks in another way is of no use to them.
fn preload_url(el: &lode_dom::ElementData, base: &Url) -> Option<Url> {
    let is = |name: &str, value: &str| {
        (el.attr(name)).is_some_and(|v| v.trim().eq_ignore_ascii_case(value))
    };
    let any = |name: &str| el.attr(name).is_none_or(|v| v.trim().is_empty());
    let known = ["font/woff2", "font/woff", "font/ttf", "font/otf"];
    let usable = el
        .attr("rel")?
        .split_ascii_whitespace()
        .any(|t| t.eq_ignore_ascii_case("preload"))
        && is("as", "font")
        && el.attr("crossorigin").is_some()
        && !is("crossorigin", "use-credentials")
        && (any("media") || is("media", "all"))
        && (any("type") || known.iter().any(|t| is("type", t)));
    let mut url = lode_net::join_url(base, el.attr("href").filter(|_| usable)?)?;
    url.set_fragment(None);
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// A source waiting for a free slot (or for room in the engine's full worker queue).
#[derive(Clone)]
struct QueuedFetch {
    rule: usize,
    source: usize,
    fetch_url: Url,
}

fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The web fonts of one page and the [`FontContext`] they are registered in.
pub(crate) struct PageFonts {
    /// The page's fonts: the engine's faces plus this page's web faces.
    pub ctx: Arc<FontContext>,
    pub stats: FontStats,
    document_url: Url,
    /// The document's real origin ([`FontNet::origin`], else the document URL's): the
    /// initiator of every font request and of the embedder policy's [`ResourceRequest`]s.
    initiator: Origin,
    /// The document's Referrer Policy; the referrer source of a font request is the document
    /// (not the stylesheet that declares the face).
    referrer_policy: ReferrerPolicy,
    allow_file: bool,
    net: Option<FontNet>,
    generation: u64,
    cancel: CancelToken,
    declared: Vec<Declared>,
    pub(crate) script: Option<Registry>,
    queue: VecDeque<QueuedFetch>,
    /// The sources that are queued or being fetched, by URL: rules that declare the same file
    /// load it once. The first of each is the one in `queue` or with a worker.
    shared: Vec<(Url, Vec<(usize, usize)>)>,
    /// The wait of `queue` for the engine's full worker queue (see
    /// [`PageFonts::retry_refused`]).
    wait: PoolWait,
    in_flight: usize,
    attempts: usize,
    /// The [`FontContext::asked_revision`] that the declared faces were last checked with.
    asked: Option<u64>,
    /// Resource Timing records of loaded fonts, until the page's timeline takes them.
    pub(crate) timings: Vec<lode_js::dom::ResourceTiming>,
    blocked: Vec<Url>,
    /// Fetches that began before the page was there.
    pub(crate) preloads: FontPreloads,
}

impl std::fmt::Debug for PageFonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageFonts")
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl PageFonts {
    pub(crate) fn set_referrer_policy(&mut self, policy: ReferrerPolicy) {
        self.referrer_policy = policy;
    }

    /// The page is about to be replaced: stops its fetches.
    pub(crate) fn leave(&self) {
        self.cancel.cancel();
    }
}

impl Drop for PageFonts {
    fn drop(&mut self) {
        self.leave();
    }
}

impl PageFonts {
    /// Connects the script's `document.fonts`, and the text of its canvases, to these fonts.
    pub(crate) fn connect(&mut self, script: Option<Registry>) {
        if let Some(registry) = &script {
            registry.set_context(self.ctx.clone());
        }
        self.script = script;
    }

    /// An empty loader for a page of `document_url`, with a fork of the engine's `fonts`.
    pub(crate) fn new(
        fonts: &FontContext,
        document_url: &Url,
        allow_file: bool,
        net: (Option<FontNet>, ReferrerPolicy),
    ) -> PageFonts {
        PageFonts::with_context(Arc::new(fonts.fork()), document_url, allow_file, net)
    }

    /// A loader for the document of a frame: its faces live in a context linked to the page's
    /// (`page_fonts`), which paints the frame's text ([`FontContext::fork_linked`]).
    pub(crate) fn for_frame(
        page_fonts: &FontContext,
        document_url: &Url,
        allow_file: bool,
        net: (Option<FontNet>, ReferrerPolicy),
    ) -> PageFonts {
        PageFonts::with_context(page_fonts.fork_linked(), document_url, allow_file, net)
    }

    fn with_context(
        ctx: Arc<FontContext>,
        document_url: &Url,
        allow_file: bool,
        (net, referrer_policy): (Option<FontNet>, ReferrerPolicy),
    ) -> PageFonts {
        PageFonts {
            ctx,
            stats: FontStats::default(),
            document_url: document_url.clone(),
            initiator: net
                .as_ref()
                .and_then(|n| n.origin.clone())
                .unwrap_or_else(|| Origin::of(document_url)),
            referrer_policy,
            allow_file,
            net,
            generation: next_generation(),
            cancel: CancelToken::new(),
            declared: Vec::new(),
            script: None,
            queue: VecDeque::new(),
            shared: Vec::new(),
            wait: PoolWait::default(),
            in_flight: 0,
            attempts: 0,
            asked: None,
            timings: Vec::new(),
            blocked: Vec::new(),
            preloads: FontPreloads::default(),
        }
    }

    /// Declares the `@font-face` rules of `sheets` that apply at `viewport` and starts the
    /// faces that the text laid out so far needs. Returns whether a face was registered right
    /// away (`data:` or `file:`): the caller lays the page out again.
    pub(crate) fn update(
        &mut self,
        sheets: &[&Stylesheet],
        viewport: Viewport,
        environment: &lode_css::Environment,
    ) -> bool {
        let rules: Vec<_> = sheets
            .iter()
            .flat_map(|s| s.font_faces_with_environment(viewport, environment))
            .take(MAX_DECLARED_FACES)
            .collect();
        let mut next = 0;
        for rule in &rules {
            if self.declared.len() >= MAX_DECLARED_FACES {
                break;
            }
            let known = |d: &Declared| !d.constructed && d.rule == **rule;
            next = 1 + position_near(&self.declared, next, known).unwrap_or_else(|| {
                self.declared.push(Declared::new((*rule).clone()));
                self.declared.len() - 1
            });
        }
        let mut changed = false;
        if let Some(bridge) = &self.script {
            let mut set = bridge.0.borrow_mut();
            set.update_css(rules.into_iter(), true);
            let mut rejected = vec![];
            let mut next = 0;
            for (id, f) in set.faces.iter_mut().enumerate() {
                if !f.css
                    && !f.member
                    && !f.requested
                    && !self.declared.iter().any(|d| d.id == Some(id))
                {
                    continue;
                }
                let slot = position_near(&self.declared, next, |d| {
                    if f.css {
                        !d.constructed && d.rule == f.rule
                    } else {
                        d.constructed && d.id == Some(id)
                    }
                });
                let i = if let Some(i) = slot {
                    i
                } else {
                    if f.css || self.declared.len() >= MAX_DECLARED_FACES {
                        if f.requested {
                            rejected.push(id)
                        }
                        continue;
                    }
                    let mut d = Declared::new(f.rule.clone());
                    d.constructed = true;
                    d.bytes = f.bytes.take();
                    self.declared.push(d);
                    self.declared.len() - 1
                };
                next = i + 1;
                let d = &mut self.declared[i];
                d.id = Some(id);
                d.requested = f.requested;
                if d.enabled != f.member {
                    d.enabled = f.member;
                    if d.status == Status::Loaded {
                        self.ctx.enable_web_face(i as u32, d.enabled);
                        changed = true;
                    }
                }
            }
            for id in rejected {
                set.publish(id, Status::Failed)
            }
        }
        self.stats.declared = self.declared.len();
        for idx in 0..self.declared.len() {
            let d = &self.declared[idx];
            if d.status == Status::Idle && d.requested {
                changed |= self.advance(idx);
            }
        }
        changed |= self.start_needed();
        self.refresh();
        changed
    }

    /// Whether text was laid out since [`PageFonts::start_needed`] that may need another face.
    pub(crate) fn has_new_text(&self) -> bool {
        self.asked != Some(self.ctx.asked_revision())
            && self.declared.iter().any(|d| d.status == Status::Idle)
    }

    /// Starts the idle faces that the page's text is to be drawn with. Returns whether one was
    /// registered right away.
    fn start_needed(&mut self) -> bool {
        let mut changed = false;
        loop {
            self.asked = Some(self.ctx.asked_revision());
            if !(self.declared.iter()).any(|d| d.enabled && d.status == Status::Idle) {
                return changed;
            }
            let (at, rules): (Vec<usize>, Vec<FaceRule>) = (self.declared.iter().enumerate())
                .filter(|(_, d)| d.enabled && d.status != Status::Failed)
                .map(|(i, d)| {
                    let r = &d.rule;
                    let rule = FaceRule {
                        family: &r.family,
                        weight: r.weight,
                        style: web_style(r.style),
                        width: (!r.auto.stretch).then_some(r.stretch),
                        unicode_ranges: &r.unicode_range,
                        loaded: (d.status == Status::Loaded)
                            .then(|| u32::try_from(i).unwrap_or(u32::MAX)),
                    };
                    (i, rule)
                })
                .unzip();
            let needed = self.ctx.needed_faces(&rules);
            let mut again = false;
            for (idx, needed) in at.into_iter().zip(needed) {
                if needed && self.declared[idx].status == Status::Idle {
                    changed |= self.advance(idx);
                    // Another face may answer for one that is there now or has failed.
                    again |= self.declared[idx].status != Status::Loading;
                }
            }
            if !again {
                return changed;
            }
        }
    }

    fn refresh(&mut self) {
        if let Some(bridge) = &self.script {
            let mut set = bridge.0.borrow_mut();
            for d in &self.declared {
                if let Some(id) = d.id {
                    set.publish(id, d.status)
                }
            }
        }
        self.stats.pending = self
            .declared
            .iter()
            .filter(|d| d.status == Status::Loading)
            .count();
    }

    /// Identifies this loader's results ([`FontResult::generation`]).
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Rules with a fetch queued or running.
    pub(crate) fn pending(&self) -> usize {
        self.stats.pending
    }

    /// The URLs the resource policy blocked since the last call.
    pub(crate) fn take_blocked(&mut self) -> Vec<Url> {
        std::mem::take(&mut self.blocked)
    }

    /// Gives up every pending fetch (`View::stop`); those faces stay unloaded.
    pub(crate) fn cancel_pending(&mut self) {
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        self.queue.clear();
        self.shared.clear();
        self.wait.clear();
        self.in_flight = 0;
        for d in &mut self.declared {
            if d.status == Status::Loading {
                d.status = Status::Failed;
                self.stats.failed += 1;
            }
        }
        self.refresh();
    }

    /// Applies a worker's result. Returns whether a face was registered (the page must be laid
    /// out again). A result of another page or of a rule no longer waiting is ignored.
    pub(crate) fn apply(&mut self, result: FontResult) -> bool {
        if result.generation != self.generation {
            return false;
        }
        let sharing = self.take_shared(result.rule, result.source);
        if sharing.is_empty() {
            return false;
        }
        self.in_flight = self.in_flight.saturating_sub(1);
        self.stats.bytes = self.stats.bytes.saturating_add(result.encoded);
        let mut changed = false;
        let mut loaded = None;
        match result.outcome {
            // The workers ran in parallel, so the budget is checked again here.
            FontOutcome::Parsed(font, timing)
                if self.stats.bytes <= limits::MAX_FONTS_TOTAL_BYTES =>
            {
                if self.timings.len() < 256
                    && let Some(url) = self.source_url(result.rule, result.source)
                {
                    self.timings
                        .push(crate::net::timing_record(&url, "css", &timing))
                }
                loaded = Some(font);
            }
            FontOutcome::Blocked => {
                if let Some(url) = self.source_url(result.rule, result.source) {
                    self.blocked.push(url);
                }
            }
            _ => {}
        }
        for rule in sharing {
            if loaded.as_ref().is_some_and(|f| self.register(rule, f)) {
                changed = true;
            } else {
                // Try the next `src` entry.
                self.declared[rule].status = Status::Idle;
                changed |= self.advance(rule);
            }
        }
        self.dispatch();
        // What the new face lacks may be in one that is not there yet.
        changed |= self.start_needed();
        self.refresh();
        changed
    }

    /// Ends the fetch that was queued for `source` of `rule`: the rules that wait for it.
    fn take_shared(&mut self, rule: usize, source: usize) -> Vec<usize> {
        let first = |(_, of): &(Url, Vec<(usize, usize)>)| of.first() == Some(&(rule, source));
        let Some(at) = self.shared.iter().position(first) else {
            return Vec::new();
        };
        let (_, of) = self.shared.swap_remove(at);
        of.into_iter()
            .filter(|&(rule, source)| {
                self.declared
                    .get(rule)
                    .is_some_and(|d| d.status == Status::Loading && d.next_source == source + 1)
            })
            .map(|(rule, _)| rule)
            .collect()
    }

    fn source_url(&self, rule: usize, source: usize) -> Option<Url> {
        let FontSource::Url { url, .. } = self.declared.get(rule)?.rule.sources.get(source)? else {
            return None;
        };
        self.resolve(url)
    }

    /// The URL of a `src` entry: absolute already when the sheet was parsed with a base, else
    /// resolved against the document URL. Fragment removed.
    fn resolve(&self, url: &str) -> Option<Url> {
        let mut url = Url::parse(url)
            .ok()
            .or_else(|| lode_net::join_url(&self.document_url, url))?;
        url.set_fragment(None);
        Some(url)
    }

    fn register(&mut self, rule: usize, font: &WebFont) -> bool {
        let r = &self.declared[rule].rule;
        let desc = WebFaceDesc {
            family: r.family.to_string(),
            weight: r.weight,
            style: web_style(r.style),
            auto_weight: r.auto.weight,
            width: (!r.auto.stretch).then_some(r.stretch),
            slant: match r.style {
                _ if r.auto.style => None,
                FontFaceStyle::Normal => Some((0.0, 0.0)),
                FontFaceStyle::Italic => Some((14.0, 14.0)),
                FontFaceStyle::Oblique(from, to) => Some((from, to)),
            },
            features: r.features.iter().map(|f| (f.tag, f.value)).collect(),
            variations: r.variations.iter().map(|v| (v.tag, v.value)).collect(),
            unicode_ranges: r.unicode_range.clone(),
            order: u32::try_from(rule).unwrap_or(u32::MAX),
            ascent_override: r.ascent_override,
            descent_override: r.descent_override,
            line_gap_override: r.line_gap_override,
            size_adjust: r.size_adjust,
        };
        if self.ctx.add_web_face(desc, font).is_ok() {
            self.declared[rule].status = Status::Loaded;
            if !self.declared[rule].enabled {
                self.ctx.enable_web_face(rule as u32, false)
            }
            self.stats.loaded += 1;
            true
        } else {
            false
        }
    }

    /// Tries the next usable `src` entry of rule `idx` (status `Idle`): a `data:` or `file:` one
    /// is loaded now (the return value says a face was registered), an `http(s)` one is queued
    /// (status `Loading`); with none left the rule has failed.
    fn advance(&mut self, idx: usize) -> bool {
        // Binary FontFace data uses the same parser, registration, per-face
        // cap and shared encoded-byte budget as received font bodies.
        if let Some(bytes) = self.declared[idx].bytes.take() {
            let size = bytes.len() as u64;
            self.stats.bytes = self.stats.bytes.saturating_add(size);
            if size <= limits::MAX_FONT_BYTES
                && self.stats.bytes <= limits::MAX_FONTS_TOTAL_BYTES
                && let Ok(font) = WebFont::parse(bytes)
                && self.register(idx, &font)
            {
                return true;
            }
            self.declared[idx].status = Status::Failed;
            self.stats.failed += 1;
            return false;
        }
        loop {
            let d = &mut self.declared[idx];
            let Some(src) = d.rule.sources.get(d.next_source).cloned() else {
                d.status = Status::Failed;
                self.stats.failed += 1;
                return false;
            };
            let source = d.next_source;
            d.next_source += 1;
            let FontSource::Url { url, .. } = &src else {
                continue;
            };
            if !src.is_supported() {
                continue;
            }
            let Some(url) = self.resolve(url) else {
                continue;
            };
            if self.attempts >= limits::MAX_SUBRESOURCE_REQUESTS
                || self.stats.bytes >= limits::MAX_FONTS_TOTAL_BYTES
            {
                self.declared[idx].next_source = usize::MAX;
                continue;
            }
            self.attempts += 1;
            if matches!(url.scheme(), "http" | "https") {
                if self.start_fetch(idx, source, &url) {
                    self.declared[idx].status = Status::Loading;
                    return false;
                }
            } else if let Some(font) = self.load_local(&url)
                && self.register(idx, &font)
            {
                return true;
            }
        }
    }

    /// A `data:`, `file:` or `blob:` font, read and parsed now. `blob:` (refused by the URL
    /// policy for every destination) resolves only in the document's own store, for its
    /// origin, while live, after CSP `font-src` (`blob:` only by an explicit scheme source)
    /// and the embedder's policy.
    fn load_local(&mut self, url: &Url) -> Option<WebFont> {
        if url.scheme() != "blob" {
            match policy::check_request(
                url,
                Destination::Font,
                Initiator::Document(&self.document_url),
            ) {
                Verdict::Allow => {}
                _ => return None,
            }
        }
        if let Some(policy) = self.net.as_ref().and_then(|n| n.policy.as_ref())
            && !policy_allows(
                policy.as_ref(),
                (&self.document_url, &self.initiator),
                url,
                false,
            )
        {
            self.blocked.push(url.clone());
            return None;
        }
        let bytes = match url.scheme() {
            "blob" => {
                let (store, origin) = self.net.as_ref()?.blobs.as_ref()?;
                let entry = store.lock().ok()?.resolve(url, origin)?;
                if entry.bytes.len() as u64 > limits::MAX_FONT_BYTES {
                    return None;
                }
                entry.bytes.to_vec()
            }
            "data" => {
                lode_net::data_url::decode_data_url(url, limits::MAX_FONT_BYTES)
                    .ok()?
                    .body
            }
            "file" if self.allow_file => {
                lode_net::file::read_file(url, limits::MAX_FONT_BYTES).ok()?
            }
            _ => return None,
        };
        self.stats.bytes = self.stats.bytes.saturating_add(bytes.len() as u64);
        if self.stats.bytes > limits::MAX_FONTS_TOTAL_BYTES {
            return None;
        }
        WebFont::parse(bytes).ok()
    }

    /// Queues the fetch of an `http(s)` URL. `false` when it cannot be loaded at all (URL
    /// policy, no fetcher).
    fn start_fetch(&mut self, rule: usize, source: usize, url: &Url) -> bool {
        let fetch_url = match policy::check_request(
            url,
            Destination::Font,
            Initiator::Document(&self.document_url),
        ) {
            Verdict::Allow => url.clone(),
            Verdict::Upgrade(upgraded) => upgraded,
            _ => return false,
        };
        if self.net.as_ref().is_none_or(|n| n.fetcher.is_none()) {
            return false;
        }
        self.declared[rule].status = Status::Loading;
        if let Some((_, of)) = self.shared.iter_mut().find(|(url, _)| *url == fetch_url) {
            of.push((rule, source));
            return true;
        }
        self.shared.push((fetch_url.clone(), vec![(rule, source)]));
        // The resource policy runs on the worker, where it may be slow.
        self.queue.push_back(QueuedFetch {
            rule,
            source,
            fetch_url,
        });
        self.dispatch();
        // `dispatch` gives up a rule it could not submit to a gone pool; report whether it is
        // still loading (or queued, also when the full worker queue refused it).
        self.declared[rule].status == Status::Loading
    }

    /// Submits again the sources the engine's full worker queue refused, once
    /// [`crate::net::POOL_RETRY_DELAY`] has passed since the last spaced retry, each as a new
    /// job (every check of a font fetch runs again on the worker for this document: mixed
    /// content, CSP `font-src` and the embedder's policy for the URL and every hop, CORS, the
    /// referrer), and gives up every queued source at once when the queue has waited
    /// [`crate::net::MAX_POOL_WAIT`] since the first refusal with none of its jobs accepted
    /// since: each counts as a failed load, so its rule tries its next `src` entry (which may
    /// wait for the pool in turn) or fails. `now` is the pump's (see [`PoolWait`]). Returns
    /// whether a face was registered (a `data:` or `file:` next entry: the document must be
    /// laid out again) and when to call again (`None`: nothing waits for the pool).
    pub(crate) fn retry_refused(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let mut changed = self.has_new_text() && self.start_needed();
        match self.wait.poll(now) {
            PoolPoll::Idle => {
                self.refresh();
                return (changed, None);
            }
            PoolPoll::Expired => {
                // The pool stayed full too long for this document: its queued sources fail
                // together (running ones still arrive). Taken first, so the next entries the
                // rules queue are not failed with them.
                for q in std::mem::take(&mut self.queue) {
                    for rule in self.take_shared(q.rule, q.source) {
                        self.declared[rule].status = Status::Idle;
                        changed |= self.advance(rule);
                    }
                }
                self.dispatch();
            }
            PoolPoll::Retry => self.dispatch(),
            PoolPoll::Wait => {}
        }
        self.refresh();
        (changed, self.wait.next(now))
    }

    /// Submits queued fetches while fewer than `MAX_CONCURRENT_FETCHES_PER_VIEW` run. A full
    /// worker queue leaves the rest queued (their rules still loading, pending) for
    /// [`PageFonts::retry_refused`]: other documents' hanging fetches must not make this
    /// document's faces fail, and a refusal does not move a rule to its next `src` entry.
    fn dispatch(&mut self) {
        let mut refused_last = None;
        while self.in_flight < limits::MAX_CONCURRENT_FETCHES_PER_VIEW {
            let Some(net) = &self.net else { break };
            let Some(fetcher) = net.fetcher.clone() else {
                break;
            };
            let Some(next) = self.queue.pop_front() else {
                break;
            };
            let retry = next.clone();
            let early = self.preloads.take(&next.fetch_url);
            // A new job for every submission: every check runs again on the worker.
            let job = fetch_job(
                (fetcher, early.clone()),
                net.policy.clone(),
                (Arc::clone(&net.hub), net.tx.clone()),
                self.cancel.clone(),
                self.generation,
                (
                    (self.document_url.clone(), self.initiator.clone()),
                    net.top_url.clone(),
                    next.fetch_url,
                    self.referrer_policy,
                ),
                (next.rule, next.source),
            );
            match net.pool.try_submit(Place::at(&retry.fetch_url), job) {
                Ok(()) => {
                    self.in_flight += 1;
                    self.wait.accepted();
                    refused_last = Some(false);
                }
                Err(SubmitError::Busy) => {
                    // Every worker is busy and the queue is full: try again later, in order,
                    // within the document's one deadline; the rule stays on this entry.
                    if let Some(early) = early {
                        self.preloads.fetches.push((retry.fetch_url.clone(), early));
                    }
                    self.queue.push_front(retry);
                    self.wait.refused(&net.hub);
                    refused_last = Some(true);
                    break;
                }
                Err(_) => {
                    // The pool is gone: this entry is given up, the rule tries its next one
                    // (or is retried by the next `update`).
                    for rule in self.take_shared(next.rule, next.source) {
                        self.declared[rule].status = Status::Idle;
                    }
                }
            }
        }
        self.wait.settle(refused_last, self.queue.is_empty());
        self.refresh();
    }
}

fn policy_allows(
    policy: &dyn ResourcePolicy,
    (document_url, initiator): (&Url, &Origin),
    url: &Url,
    redirected: bool,
) -> bool {
    let request = ResourceRequest {
        url: url.clone(),
        destination: Destination::Font,
        document_url: document_url.clone(),
        initiator: initiator.clone(),
        redirected,
        mode: lode_net::RequestMode::Cors,
    };
    policy.resource_request(&request) == ResourceDecision::Allow
}

/// The job that fetches and parses one font on a worker.
fn fetch_job(
    (fetcher, early): (Arc<dyn Fetcher>, Option<Arc<Mutex<Early>>>),
    policy: Option<Arc<dyn ResourcePolicy>>,
    (hub, tx): (Arc<WakeHub>, Sender<FontResult>),
    cancel: CancelToken,
    generation: u64,
    ((document_url, initiator), top_url, fetch_url, referrer_policy): (
        (Url, Origin),
        Option<Url>,
        Url,
        ReferrerPolicy,
    ),
    (rule, source): (usize, usize),
) -> Job {
    let done = cancel.clone();
    let deliver = move |encoded, outcome| {
        // The page may be gone; a failed send is fine.
        if !done.is_cancelled()
            && tx
                .send(FontResult {
                    generation,
                    rule,
                    source,
                    encoded,
                    outcome,
                })
                .is_ok()
        {
            hub.wake();
        }
    };
    Box::new(move || {
        // The policy can have become stricter since the preload was requested.
        if let Some(early) = early
            && policy.as_deref().is_none_or(|p| {
                catch_unwind(AssertUnwindSafe(|| {
                    policy_allows(p, (&document_url, &initiator), &fetch_url, false)
                }))
                .unwrap_or(false)
            })
        {
            Early::hand_over(&early, Box::new(deliver));
            return;
        }
        // A panicking fetcher or parser must not kill the worker or leave the face pending.
        let (encoded, outcome) = catch_unwind(AssertUnwindSafe(|| {
            fetch_font(
                &*fetcher,
                policy.as_deref(),
                (&document_url, &initiator, top_url.as_ref()),
                &fetch_url,
                referrer_policy,
                &cancel,
            )
        }))
        .unwrap_or((0, FontOutcome::Failed));
        deliver(encoded, outcome);
    })
}

/// Fetches `url` (redirects followed under the policy of every hop), reads the body under
/// `MAX_FONT_BYTES` and parses it as a font. A non-2xx status, a read error and data that is
/// not a valid font are failures; the format is by signature, the `Content-Type` is not trusted.
/// `initiator` is the document's real origin: an opaque one (a sandboxed frame) sends
/// `Origin: null` and is same-origin with no font URL, so every font needs a passing CORS check.
fn fetch_font(
    fetcher: &dyn Fetcher,
    policy: Option<&dyn ResourcePolicy>,
    (document_url, initiator, top_url): (&Url, &Origin, Option<&Url>),
    url: &Url,
    referrer_policy: ReferrerPolicy,
    cancel: &CancelToken,
) -> (u64, FontOutcome) {
    if let Some(policy) = policy
        && !policy_allows(policy, (document_url, initiator), url, false)
    {
        return (0, FontOutcome::Blocked);
    }
    let mut request = FetchRequest::new(url.clone(), Destination::Font);
    request.referrer_policy = referrer_policy;
    request.initiator = Some(initiator.clone());
    // CSS Fonts 4 section 4.9: font loads are CORS-enabled, credentials `same-origin`. A
    // cross-origin font without a passing CORS check fails like any failed load (the next
    // `src` entry, else the fallback faces). `data:` and `file:` fonts never get here.
    let mut request = request.with_cors(CredentialsMode::SameOrigin);
    request.top_level_url = Some(top_url.unwrap_or(document_url).clone());
    request.headers.push(("Accept".into(), ACCEPT.into()));
    let fetch_limits = FetchLimits::new(limits::MAX_FONT_BYTES, cancel.clone());
    let mut ctx = PolicyContext::new(Initiator::Document(document_url));
    ctx.referrer_source = Some(document_url);
    let mut hop_blocked = false;
    let mut hook = |hop: &lode_net::redirect::RedirectHop<'_>| match policy {
        Some(p) if !policy_allows(p, (document_url, initiator), hop.to, true) => {
            hop_blocked = true;
            HopDecision::Deny
        }
        _ => HopDecision::Follow,
    };
    let mut response = match fetch_with_redirects(fetcher, request, ctx, &mut hook, &fetch_limits) {
        Ok(r) => r,
        Err(_) => {
            let outcome = if hop_blocked {
                FontOutcome::Blocked
            } else {
                FontOutcome::Failed
            };
            return (0, outcome);
        }
    };
    if !(200..300).contains(&response.response.status) {
        return (0, FontOutcome::Failed);
    }
    let Ok(body) = response.read_body() else {
        return (0, FontOutcome::Failed);
    };
    let encoded = body.len() as u64;
    match WebFont::parse(body) {
        Ok(font) => (
            encoded,
            FontOutcome::Parsed(font, Box::new(response.timing().clone())),
        ),
        Err(_) => (encoded, FontOutcome::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{MAX_POOL_WAIT, POOL_RETRY_DELAY, full_pool};
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");

    /// An embedder policy that blocks every request once `block` is set.
    struct Switch(Arc<AtomicBool>);

    impl ResourcePolicy for Switch {
        fn resource_request(&self, _: &ResourceRequest) -> ResourceDecision {
            if self.0.load(Ordering::SeqCst) {
                ResourceDecision::Block
            } else {
                ResourceDecision::Allow
            }
        }
    }

    /// A mock answering the `https://a.test/` font `names` with a valid font.
    fn serving(names: &[&str]) -> Arc<lode_net::MockFetcher> {
        let mock = Arc::new(lode_net::MockFetcher::new());
        for n in names {
            mock.respond(&format!("https://a.test/{n}"), 200, &[], SERIF);
        }
        mock
    }

    /// The requests `mock` got for the `https://a.test/` font `name`.
    fn requests(mock: &lode_net::MockFetcher, name: &str) -> usize {
        let url = format!("https://a.test/{name}");
        mock.calls()
            .iter()
            .filter(|r| r.url.as_str() == url)
            .count()
    }

    /// The fonts of a page of `https://a.test/` whose sheet is `css` and whose text uses the
    /// families `used`, started on `pool` (fetching through `mock`, under `policy`).
    fn fonts_on(
        pool: Arc<WorkerPool>,
        mock: Arc<lode_net::MockFetcher>,
        policy: Option<Arc<dyn ResourcePolicy>>,
        css: &str,
        used: &[&str],
    ) -> (PageFonts, std::sync::mpsc::Receiver<FontResult>) {
        let doc_url = Url::parse("https://a.test/").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let net = FontNet {
            pool,
            fetcher: Some(mock as Arc<dyn Fetcher>),
            policy,
            hub: Arc::new(WakeHub::new()),
            tx,
            top_url: None,
            blobs: None,
            origin: None,
        };
        let mut fonts = PageFonts::new(
            &FontContext::with_bundled_fonts(),
            &doc_url,
            false,
            (Some(net), ReferrerPolicy::default()),
        );
        let sheet = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
        for (name, weight) in used.iter().flat_map(|n| [(n, 400), (n, 700)]) {
            let query = FontQuery {
                family: Family::SansSerif,
                weight,
                italic: false,
            };
            fonts.ctx.select_named(&query, &[name]);
        }
        assert!(!fonts.update(
            &[&sheet],
            Viewport::default(),
            &lode_css::Environment::default(),
        ));
        (fonts, rx)
    }

    /// Applies results and retries every `POOL_RETRY_DELAY` of the pump clock from `start`
    /// until nothing is pending; returns the last pump time.
    fn pump_until_settled(
        fonts: &mut PageFonts,
        rx: &std::sync::mpsc::Receiver<FontResult>,
        start: Instant,
    ) -> Instant {
        let mut later = start;
        while fonts.pending() > 0 {
            while let Ok(r) = rx.try_recv() {
                fonts.apply(r);
            }
            assert!(later < start + Duration::from_secs(5), "never submitted");
            later += POOL_RETRY_DELAY;
            fonts.retry_refused(later);
            std::thread::sleep(Duration::from_millis(5));
        }
        later
    }

    #[test]
    fn font_sources_the_full_pool_refuses_are_retried_and_load() {
        let gate = Arc::new(AtomicBool::new(false));
        let mock = serving(&["a1.ttf", "a2.ttf", "b.ttf"]);
        let css = "@font-face{font-family:A;src:url(a1.ttf),url(a2.ttf)}\
                   @font-face{font-family:B;src:url(b.ttf)}";
        let (mut fonts, rx) = fonts_on(full_pool(&gate), mock.clone(), None, css, &["a", "b"]);
        // Refused when the rules start: both stay on their first entry, loading (pending), and
        // nothing failed; no retry before the delay.
        assert_eq!(fonts.pending(), 2);
        assert_eq!((fonts.stats.failed, fonts.stats.loaded), (0, 0));
        assert_eq!(fonts.declared[0].next_source, 1);
        assert_eq!(fonts.declared[1].next_source, 1);
        let now = Instant::now();
        let (changed, at) = fonts.retry_refused(now);
        assert!(!changed);
        assert_eq!(at, Some(now + POOL_RETRY_DELAY));
        assert_eq!(
            fonts.retry_refused(now + POOL_RETRY_DELAY / 2).1,
            Some(at.unwrap())
        );
        // The burst ends: the next retry submits them and the faces register.
        gate.store(true, Ordering::SeqCst);
        let later = pump_until_settled(&mut fonts, &rx, now);
        assert_eq!((fonts.stats.loaded, fonts.stats.failed), (2, 0));
        assert_eq!(fonts.ctx.web_faces_loaded(), 2);
        // The refusal did not move the two-source rule to its second entry.
        assert_eq!(requests(&mock, "a1.ttf"), 1);
        assert_eq!(requests(&mock, "a2.ttf"), 0);
        assert_eq!(requests(&mock, "b.ttf"), 1);
        assert_eq!(fonts.retry_refused(later + MAX_POOL_WAIT), (false, None));
    }

    #[test]
    fn rules_with_the_same_file_load_it_once() {
        let gate = Arc::new(AtomicBool::new(false));
        let mock = serving(&["a.ttf", "c.ttf"]);
        // The second `src` of the last one is a file that the third is loading by then, or has.
        let css = "@font-face{font-family:A;font-weight:400;src:url(a.ttf)}\
                   @font-face{font-family:A;font-weight:700;src:url(a.ttf#bold)}\
                   @font-face{font-family:B;src:url(c.ttf)}\
                   @font-face{font-family:C;src:url(none.ttf),url(c.ttf)}\
                   @font-face{font-family:D;src:url(none.ttf)}";
        let used = ["a", "b", "c", "d"];
        let (mut fonts, rx) = fonts_on(full_pool(&gate), mock.clone(), None, css, &used);
        assert_eq!((fonts.pending(), fonts.shared.len()), (5, 3));
        gate.store(true, Ordering::SeqCst);
        pump_until_settled(&mut fonts, &rx, Instant::now());
        assert_eq!((fonts.stats.loaded, fonts.stats.failed), (4, 1));
        assert_eq!(fonts.ctx.web_faces_loaded(), 4);
        assert_eq!(requests(&mock, "a.ttf"), 1);
        assert_eq!(requests(&mock, "none.ttf"), 1);
        assert!(requests(&mock, "c.ttf") <= 2);
        assert!(fonts.shared.is_empty());
        // Given up, they all are.
        let gate = Arc::new(AtomicBool::new(false));
        let (mut fonts, _rx) = fonts_on(full_pool(&gate), mock.clone(), None, css, &used);
        fonts.cancel_pending();
        assert_eq!((fonts.pending(), fonts.stats.failed), (0, 5));
        assert!(fonts.shared.is_empty());
        gate.store(true, Ordering::SeqCst);
    }

    #[test]
    fn a_retried_font_source_is_checked_by_the_policy_in_force() {
        let gate = Arc::new(AtomicBool::new(false));
        let block = Arc::new(AtomicBool::new(false));
        let mock = serving(&["a.ttf"]);
        let policy: Arc<dyn ResourcePolicy> = Arc::new(Switch(Arc::clone(&block)));
        let css = "@font-face{font-family:A;src:url(a.ttf)}";
        let (mut fonts, rx) = fonts_on(full_pool(&gate), mock.clone(), Some(policy), css, &["a"]);
        assert_eq!(fonts.pending(), 1);
        // The policy changes while the source waits for the pool: the job submitted later is a
        // new one, checked by the policy in force then.
        block.store(true, Ordering::SeqCst);
        gate.store(true, Ordering::SeqCst);
        pump_until_settled(&mut fonts, &rx, Instant::now());
        assert_eq!((fonts.stats.loaded, fonts.stats.failed), (0, 1));
        assert_eq!(fonts.declared[0].status, Status::Failed);
        assert_eq!(
            fonts.take_blocked(),
            vec![Url::parse("https://a.test/a.ttf").unwrap()]
        );
        assert_eq!(requests(&mock, "a.ttf"), 0);
    }

    #[test]
    fn a_documents_queued_font_sources_fail_together_when_the_pool_stays_full() {
        let gate = Arc::new(AtomicBool::new(false));
        let mock = Arc::new(lode_net::MockFetcher::new());
        let serif = format!("data:font/ttf;base64,{}", base64(SERIF));
        let css = format!(
            "@font-face{{font-family:A;src:url(a.ttf)}}\
             @font-face{{font-family:B;src:url(b.ttf)}}\
             @font-face{{font-family:C;src:url(c1.ttf),url(c2.ttf)}}\
             @font-face{{font-family:D;src:url(d1.ttf),url({serif})}}"
        );
        let (mut fonts, _rx) = fonts_on(
            full_pool(&gate),
            mock.clone(),
            None,
            &css,
            &["a", "b", "c", "d"],
        );
        assert_eq!(fonts.pending(), 4);
        // The pump clock is the embedder's: here an hour ahead of real time. The first pump
        // after the refusals stamps them, so the deadline is one `MAX_POOL_WAIT` from it.
        let begin = Instant::now() + Duration::from_secs(3600);
        assert_eq!(
            fonts.retry_refused(begin),
            (false, Some(begin + POOL_RETRY_DELAY))
        );
        let mut now = begin;
        while now + POOL_RETRY_DELAY < begin + MAX_POOL_WAIT - Duration::from_millis(50) {
            now += POOL_RETRY_DELAY;
            let (changed, at) = fonts.retry_refused(now);
            assert!(!changed);
            assert!(
                at.is_some_and(|at| at > now && at <= now + POOL_RETRY_DELAY),
                "{at:?}"
            );
            assert_eq!(fonts.pending(), 4);
            assert_eq!(fonts.stats.failed, 0);
        }
        // At the deadline every queued source counts as a failed load at once: the one-source
        // rules fail, D registers its `data:` entry (the page is laid out again) and C moves to
        // its second entry, which the full pool refuses in turn: a new wait.
        let end = begin + MAX_POOL_WAIT;
        assert_eq!(
            fonts.retry_refused(end),
            (true, Some(end + POOL_RETRY_DELAY))
        );
        assert_eq!((fonts.stats.failed, fonts.stats.loaded), (2, 1));
        assert_eq!(fonts.pending(), 1);
        assert_eq!(fonts.declared[2].status, Status::Loading);
        assert_eq!(fonts.declared[2].next_source, 2);
        assert_eq!(fonts.declared[3].status, Status::Loaded);
        // That wait has its own deadline; then C has no entry left and fails.
        let just_before = end + MAX_POOL_WAIT - Duration::from_millis(1);
        assert!(!fonts.retry_refused(just_before).0);
        assert_eq!(fonts.pending(), 1);
        assert_eq!(fonts.retry_refused(end + MAX_POOL_WAIT), (false, None));
        assert_eq!((fonts.stats.failed, fonts.stats.loaded), (3, 1));
        assert_eq!(fonts.pending(), 0);
        assert_eq!(fonts.retry_refused(end + MAX_POOL_WAIT * 2), (false, None));
        assert!(mock.calls().is_empty());
        gate.store(true, Ordering::SeqCst);
    }

    #[test]
    fn cancel_pending_drops_font_sources_waiting_for_the_full_pool() {
        let gate = Arc::new(AtomicBool::new(false));
        let mock = serving(&["a.ttf"]);
        let css = "@font-face{font-family:A;src:url(a.ttf)}";
        let (mut fonts, _rx) = fonts_on(full_pool(&gate), mock.clone(), None, css, &["a"]);
        assert_eq!(fonts.pending(), 1);
        fonts.cancel_pending();
        assert_eq!((fonts.pending(), fonts.stats.failed), (0, 1));
        gate.store(true, Ordering::SeqCst);
        let now = Instant::now();
        assert_eq!(fonts.retry_refused(now + POOL_RETRY_DELAY), (false, None));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(requests(&mock, "a.ttf"), 0);
    }

    fn base64(data: &[u8]) -> String {
        let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in data.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for k in 0..4 {
                out.push(if k <= c.len() {
                    t[(n >> (18 - 6 * k) & 63) as usize] as char
                } else {
                    '='
                });
            }
        }
        out
    }
}
