//! `<iframe>`: nested documents in the same process (HTML §4.8.5, parts 1 to 3b).
//!
//! An `<iframe>` is a replaced box ([`lode_layout::ControlMark::Frame`], natural size 300 x 150
//! px, `width`/`height` attributes and CSS sizing as for `<img>`, UA border `2px inset`). Each
//! iframe that generated a box owns a *slot* holding its nested document, a [`FrameDoc`]: its own
//! DOM, author sheets, styles, layout and display list, a viewport equal to the iframe's content
//! box (so `@media` and viewport units use the frame size) and its own vertical scroll offset.
//! The page's display list paints the frame's items clipped to the content box
//! ([`lode_paint::build_display_list_with_frames`]); a frame may hold frames.
//!
//! Where the document comes from, in this order:
//! - `srcdoc` (wins over `src`): parsed as HTML. Its document URL is `about:srcdoc`; relative URLs
//!   resolve against the parent's base URL, and its URL policy, CSP and Referrer Policy are the
//!   parent's (the `<meta>` ones are added).
//! - no `src`, an empty or unparsable `src`, or `about:blank`: an empty document.
//! - `data:` URLs, decoded by `lode_net::data_url` (`text/html`, or `text/plain` as `<pre>`).
//! - `file:` URLs (only from a `file:` page, and only when [`crate::EngineConfig`] allows files).
//! - `http(s)` through the view's fetcher (redirects followed, the embedder's [`ResourcePolicy`]
//!   asked for every hop with [`lode_net::Destination::Frame`]).
//!
//! Every `src` goes through `lode_net::policy::check_request` (destination `Frame`: schemes, bad
//! ports, `file:` gating, mixed content), then the page's CSP `frame-src` (fallback `child-src`,
//! then `default-src`, evaluated by the page's wrapped resource policy together with the
//! embedder's policy). A blocked, failed (no fetcher, network error, a non-2xx status, a type
//! that is not HTML or plain text, too large) or forbidden (`X-Frame-Options: DENY`, or
//! `SAMEORIGIN` from another origin) load leaves the frame empty: nothing is painted
//! inside its border (the page shows through, unlike `about:blank`, whose document has a white
//! canvas) and it has no frame hits; no error page is invented. The outcome is remembered per
//! iframe and source, so a rebuild of the display list never fetches again.
//!
//! Blocked frames are reported: a frame the URL policy, the CSP, the embedder's policy (on the
//! first URL or a redirect hop), `X-Frame-Options`, the recursion guard or a cap kept from
//! loading queues `ViewEvent::ResourceBlocked` with [`Destination::Frame`] and the requested
//! URL, once per URL and page (`srcdoc` and `about:blank` frames have no URL to report). A
//! network error, a non-2xx status or a wrong type is a failure, not a block: no event.
//!
//! Limits ([`MAX_FRAME_DEPTH`], [`MAX_FRAMES_PER_PAGE`], [`FETCH_BUDGET`]): a frame nested deeper
//! than [`MAX_FRAME_DEPTH`], or past the page's frame count, stays empty; a frame whose URL (after
//! redirects) equals the URL of one of its ancestors (the page included) stays empty.
//!
//! Network frames: in [`crate::LoadMode::Immediate`] they are fetched on the embedder thread
//! while the page's layout is synchronised (inside `pump`, `render` or a load), with
//! [`FETCH_BUDGET`] as the time budget of all fetches of one synchronisation together (a frame
//! that finds the budget gone stays empty). In [`crate::LoadMode::Deferred`] (the mode is read
//! when the page is built) they are fetched on the worker pool: the checks that need no network
//! (URL policy, recursion guard, CSP and embedder policy for the first URL) run at once, the
//! fetch (redirect hops asked of the policy on the worker, `X-Frame-Options`, type and size)
//! runs on a worker, the answer is queued for `pump()`, which lays the page out again; that
//! synchronisation parses and lays out the frame. At most [`MAX_FRAME_FETCHES_IN_FLIGHT`] frame
//! fetches of a view run at once (the rest wait for a free slot and start when one finishes),
//! the fetch has the default 120 s limit and 20 hops, pending frames count in
//! [`crate::View::pending_subresources`] and `View::stop` gives them up (the frame keeps what it
//! shows). A page that goes away cancels its fetches. The frame's own `<link rel=stylesheet>`
//! sheets and `@import`s load on the embedder thread (`data:`, `file:` and, within the budget,
//! `http(s)`) in both modes.
//!
//! Navigation (part 2): a click on an `<a href>` inside a frame (see [`FrameLink`], and
//! `View::activate_frame_link` for the rules) navigates by its `target`: none, `_self` or an
//! unknown name the frame itself; `_parent` the frame that holds it, or the view when that is
//! the page; `_top` the view, through the same path as a click on the page's own link (delegate,
//! history, referrer); `_blank` (and Ctrl, Meta or a middle click) asks for a new view
//! (`OpenInNewViewRequested`); another name the first `<iframe name>` of the page in tree order,
//! frames inside a frame searched before its next sibling, and only frames of this page (an
//! unknown name is not a new window, as for links of the page). The same applies to a link of
//! the page itself whose `target` names an iframe. Navigating a frame sets its source to the
//! link's URL (fragment dropped) until the iframe's own `src`/`srcdoc` changes; the next
//! synchronisation loads it exactly like a first load (every check above, the caps, the
//! recursion guard; the referrer is the link's: its document's URL and `referrerpolicy`, none
//! for `rel=noreferrer`). The old document stays until the new one is ready; a blocked or
//! failed navigation leaves the frame empty (no error page). A link to the same URL reloads.
//! A link to a fragment of the document the frame shows (in `about:srcdoc` and `about:blank`
//! documents, any `#fragment` link) scrolls the frame, as the page does, without loading. Frame
//! navigations do not touch the view's history or URL and do not ask the delegate: frame
//! history is not supported (back and forward act on the page's entries only). `javascript:`,
//! `data:` (except as the frame's own source), `about:` and `mailto:` links are not followable,
//! as for the page: nothing happens.
//!
//! Scrolling (part 3a): the frame's document has its own scroll containers (`overflow` other
//! than `visible` and `clip`), with the offsets of the `scroll` module kept in the frame, and
//! its `position: sticky` boxes move for the frame's own scroll offset, so painting and hit
//! testing see the same geometry. The wheel ([`crate::InputEvent::WheelAt`]) at a point inside a
//! frame scrolls the innermost frame under it, then the scroll containers around the element
//! under the point (innermost first, on both axes), then that frame itself (vertically); the
//! part nobody takes continues with the page's containers and its scroll.
//!
//! Input (part 3b): [`crate::View::hit_test`] reports a point inside a frame's content box as
//! a hit on the `<iframe>` element, with the element inside the innermost frame in
//! [`crate::HitTestResult::frame`]. The pointer moved over a frame's document sets `:hover`
//! there (on the element under the point, and on the `<iframe>` element in each document on the
//! way, the page's own included), and a primary press sets `:active` the same way. A press
//! focuses the nearest focusable element of the innermost frame's document (see the `keyboard`
//! module) and clears the page's and every other frame's focus; only one document has focus, so
//! [`crate::View::focused_id`] and [`crate::View::has_focus`] report the frame's too. A frame
//! whose author sheets mention neither `:hover` nor `:active` stores no pointer position (as for
//! the page); a change restyles and lays out the frame's document at the next rendering update.
//!
//! Keyboard (part 3c): with a frame's document focused (part 3b) the scroll keys act on its
//! own user-scrollable containers and then its own vertical scroll, and what nobody there
//! takes chains to the page's containers around the `<iframe>` and the page; Home and End
//! jump the innermost frame container, or the frame itself, without chaining (page size 90% of
//! the container's height, else of the frame's viewport). Enter activates the focused
//! `a[href]` of a frame's document as a click there does (the same `target` rules). Tab and
//! Shift+Tab visit the page's and every frame's focusables in document tree order (a frame's
//! at its `<iframe>` element, its own frames before the next sibling), positive `tabindex`
//! values first (ascending across the page and its frames), then that order; the frame's own
//! containers and scroll bring the element (or the nested `<iframe>`) into the frame's
//! viewport, then the page scrolls the outermost `<iframe>`'s content box into view (a
//! documented simplification: the page does not align the exact element inside a frame).
//! Focusing a frame's element with Tab matches `:focus-visible`, and only one document has
//! focus, as for a press.
//!
//! Not supported (documented, not hidden): scripts and `sandbox` (the attribute is read by
//! nothing: no script runs anywhere, so there is nothing to restrict), `allow`, `loading`,
//! `<iframe>` content (fallback text) rendering, selection, find and typed text or form
//! controls inside a frame (keys scroll, activate links and move focus there, but typing does
//! not), frame history (back and forward), form submission inside a frame, `<area>` links,
//! downloads from a frame's link, a navigation to a URL's fragment after loading (the
//! fragment is dropped), scrollbars and web fonts of a frame's own `@font-face` (the page's
//! fonts are used), `http(s)` images in a frame (`data:` and `file:` images load), the
//! horizontal scroll offset of a frame (its own containers do scroll horizontally, the keys
//! do not move the frame sideways), `CSP frame-ancestors`, and a frame that is
//! `display: none` (no box, so no load).

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use lode_css::{LengthPercentageAuto, StyledDocument, Stylesheet};
use lode_dom::{Document, NodeId};
use lode_layout::{ControlMark, LayoutBox, LayoutTree, Point, Rect, ScrollContainer, Size};
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::sniff::{DocumentType, sniff_document};
use lode_net::{CancelToken, Csp, Destination, FetchRequest, Fetcher, ReferrerPolicy};
use lode_text::FontContext;
use url::Url;

use crate::net::{ResourceDecision, ResourcePolicy, ResourceRequest, WakeHub, WorkerPool};
use crate::referrer::NavReferrer;
use crate::{base_url, csp, details, images, referrer, scroll, stylesheets};

/// Deepest nesting of frames: the page's frames are level 1, their frames level 2, and so on.
/// A frame at a deeper level stays empty.
pub const MAX_FRAME_DEPTH: usize = 8;
/// Most `<iframe>` boxes of a page (nested ones included, in tree order) that get a document;
/// later ones stay empty.
pub const MAX_FRAMES_PER_PAGE: usize = 64;
/// The time all network fetches (frame documents, and the sheets of the frames built in the
/// same synchronisation) may take together.
pub const FETCH_BUDGET: Duration = Duration::from_secs(2);
/// Most frame document fetches of a view that run on the worker pool at the same time
/// ([`crate::LoadMode::Deferred`]); further frames wait for a slot.
pub const MAX_FRAME_FETCHES_IN_FLIGHT: usize = 4;

/// What the page's frames need from the view, fixed for a page.
#[derive(Clone)]
pub(crate) struct FrameEnv {
    pub fetcher: Option<Arc<dyn Fetcher>>,
    /// The embedder's resource policy, before any CSP.
    pub policy: Option<Arc<dyn ResourcePolicy>>,
    pub image_net: images::ImageNet,
    pub allow_file: bool,
    pub max_document_bytes: u64,
    /// Device pixels per CSS px, for the media queries of frames.
    pub dpr: f32,
    /// Where `http(s)` frames are fetched: the worker pool in `LoadMode::Deferred`, `None` for
    /// the embedder thread (`LoadMode::Immediate`, with the [`FETCH_BUDGET`]).
    pub net: Option<FrameNet>,
}

/// What a worker needs to fetch frame documents, cloned from the view's network state.
#[derive(Clone)]
pub(crate) struct FrameNet {
    pub pool: Arc<WorkerPool>,
    pub hub: Arc<WakeHub>,
    pub tx: Sender<FrameResult>,
    /// Fetches of this view that are queued or running on the pool.
    pub in_flight: Arc<AtomicUsize>,
}

/// A worker's answer for one frame fetch.
pub(crate) struct FrameResult {
    /// The iframes from the page down to the one that asked (see [`Owner::path`]).
    path: Vec<NodeId>,
    id: u64,
    outcome: Outcome,
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What the owner of a set of frames (the page or a frame) gives its iframes.
pub(crate) struct Owner<'a> {
    /// The URL that stands for the document in policy checks (the owner's URL, or the parent's
    /// for `about:blank` and `about:srcdoc`).
    pub origin_url: &'a Url,
    /// Relative `src` and `srcdoc` URLs resolve against this.
    pub base: &'a Url,
    pub csp: &'a Csp,
    /// The embedder's policy behind the owner's CSP.
    pub policy: Option<&'a Arc<dyn ResourcePolicy>>,
    pub referrer_policy: ReferrerPolicy,
    /// The URLs of the ancestors, the page first and the owner last (fragments removed).
    pub chain: &'a [Url],
    /// 0 for the page, 1 for a frame of the page, ...
    pub depth: usize,
    /// The iframe elements from the page down to the owner: empty for the page; each element is
    /// in the document of the one before it.
    pub path: &'a [NodeId],
}

/// What one synchronisation shares between all frames of a page.
pub(crate) struct SyncCx<'a> {
    pub env: &'a FrameEnv,
    pub fonts: &'a Arc<FontContext>,
    /// Frames considered so far (see [`MAX_FRAMES_PER_PAGE`]).
    pub count: usize,
    /// URLs of frames blocked during this synchronisation (policy, CSP, `X-Frame-Options`, the
    /// depth and count caps), for `ViewEvent::ResourceBlocked`.
    pub blocked: Vec<Url>,
    deadline: Instant,
}

impl<'a> SyncCx<'a> {
    pub(crate) fn new(env: &'a FrameEnv, fonts: &'a Arc<FontContext>) -> SyncCx<'a> {
        SyncCx {
            env,
            fonts,
            count: 0,
            blocked: Vec::new(),
            deadline: Instant::now() + FETCH_BUDGET,
        }
    }

    /// The time left for network fetches; `None` when it is gone.
    fn remaining(&self) -> Option<Duration> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some(left)
    }
}

/// Where the document of one iframe comes from; two equal sources are the same load.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// `about:blank` (also no `src`), or a source that cannot be loaded.
    Blank,
    Srcdoc {
        text: String,
        base: Url,
    },
    Url(Url),
}

/// A loaded document, before it is parsed.
struct Loaded {
    url: Url,
    html: String,
    /// The text is an XHTML document, parsed as XML (see `lode_html::parse_xhtml`).
    xml: bool,
    /// The `Content-Security-Policy` headers of the response.
    csp: Csp,
    referrer_policy: ReferrerPolicy,
}

/// The nested documents of the iframes of one document, by iframe element.
#[derive(Default)]
pub(crate) struct FrameSet {
    slots: HashMap<NodeId, Slot>,
}

struct Slot {
    /// What `doc` was loaded from and the serial of the navigation that asked for it (0: the
    /// attributes); `None` until the first load settles.
    loaded: Option<(Source, u64)>,
    /// `None`: the frame stays empty (blocked, failed, over a cap).
    doc: Option<Box<FrameDoc>>,
    /// The offset of the content box from the top-left of the border box (border + padding).
    inset: (f32, f32),
    /// A link click navigated this frame: the source replaces the attributes' until they change.
    nav: Option<Nav>,
    /// The `src`/`srcdoc` of the iframe as the last synchronisation saw them.
    attr_seen: Option<Source>,
    /// A load that has not settled yet (queued, or running on the worker pool). The document
    /// shown until it settles stays.
    pending: Option<Pending>,
    /// The worker's answer (fetch id and outcome), applied by the next synchronisation.
    arrived: Option<(u64, Outcome)>,
}

impl Slot {
    fn new(inset: (f32, f32)) -> Slot {
        Slot {
            loaded: None,
            doc: None,
            inset,
            nav: None,
            attr_seen: None,
            pending: None,
            arrived: None,
        }
    }
}

/// A navigation of an iframe by a link click ([`FrameSet::navigate`]).
struct Nav {
    url: Url,
    /// The link's referrer; `None` for `rel=noreferrer`.
    referrer: Option<NavReferrer>,
    /// Distinguishes two navigations to the same URL (the second reloads).
    serial: u64,
}

struct Pending {
    id: u64,
    source: Source,
    serial: u64,
    /// Set once submitted to the pool; `None` while waiting for a slot.
    running: Option<CancelToken>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(c) = &self.running {
            c.cancel();
        }
    }
}

/// What loading one frame document came to.
enum Outcome {
    Doc(Box<Loaded>),
    /// A network error, a non-2xx status, a type that is not a document, too large.
    Failed,
    /// The URL policy, the CSP, the embedder's policy or `X-Frame-Options` refused it.
    Blocked,
}

/// What a start of a load did.
enum Step {
    Done(Outcome),
    /// Running on the worker pool (its cancel token and fetch id).
    Running(CancelToken, u64),
    /// No fetch slot free: try again at the next synchronisation.
    Wait,
}

/// One nested document with everything its rendering needs.
struct FrameDoc {
    /// The document URL as reported (`about:blank`, `about:srcdoc`, or the response URL).
    url: Url,
    /// What stands for the document in policy checks and as the base fallback.
    origin_url: Url,
    base: Url,
    csp: Arc<Csp>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    referrer_policy: ReferrerPolicy,
    document: Document,
    author: Vec<Stylesheet>,
    images: images::PageImages,
    styles: lode_css::StyledDocument,
    layout: LayoutTree,
    layout_cache: lode_layout::LayoutCache,
    /// The viewport: the iframe's content box in CSS px, and the device pixel ratio.
    size: Size,
    dpr: f32,
    scroll_y: f32,
    /// The layout has `position: sticky` boxes: the display list and hit map are rebuilt from
    /// [`lode_layout::apply_sticky`] for the frame's own scroll offset.
    has_sticky: bool,
    /// The scroll containers of `layout` by element (see the `scroll` module).
    scrollers: HashMap<NodeId, ScrollContainer>,
    /// The scroll offset of each scrolled container, in the frame's document px (never zero,
    /// never past its maximum), kept across relayouts and dropped with the document.
    offsets: HashMap<NodeId, (f32, f32)>,
    list: lode_paint::DisplayList,
    hits: lode_paint::HitMap,
    frames: FrameSet,
    chain: Vec<Url>,
    depth: usize,
    /// The iframes from the page down to the one this document is in.
    path: Vec<NodeId>,
    /// The display list must be rebuilt (new size, scroll, pointer state or changed frames).
    stale: bool,
    /// An author sheet has a rule that mentions `:hover` or `:active`: only then is the
    /// pointer's position stored in the document (and restyles the frame).
    pointer_rules: bool,
    /// `:hover`, `:active` or focus changed: the next refresh styles and lays out the
    /// document again.
    restyle: bool,
}

/// The pointer state a frame's document keeps (see the module documentation).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PointerKind {
    Hover,
    Active,
}

/// A point inside a frame's document: the iframes from the page down to that frame, and the
/// element under the point there.
#[derive(Clone, Debug)]
pub(crate) struct FramePoint {
    pub path: Vec<NodeId>,
    pub node: NodeId,
}

/// A point inside a frame, see [`crate::HitTestResult::frame`]: the element under it in the
/// innermost frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameHit {
    /// The URL of that frame's document: `about:blank`, `about:srcdoc` or the response URL.
    pub url: Url,
    /// Nesting level: 1 for a frame of the page, 2 for a frame in a frame.
    pub depth: usize,
    /// The topmost element under the point in the frame's document: its lower-case tag name and
    /// `id`.
    pub tag: String,
    pub id: Option<String>,
    /// The point relative to the box area that was hit (as [`crate::HitTestResult::x`]).
    pub x: f32,
    pub y: f32,
    /// The point is over text (the element is then the text's parent).
    pub text: bool,
    /// The nearest `<a href>` of the element, resolved against the frame's base URL, if it is a
    /// link the engine follows (`http`, `https`, `file`). Clicking it navigates a frame or the
    /// view by its `target` (see the module documentation).
    pub link: Option<Url>,
    /// The frame's vertical scroll offset in CSS px.
    pub scroll_y: f32,
}

/// A link a click inside a frame follows, see [`FrameSet::link_at`].
#[derive(Clone, Debug)]
pub(crate) struct FrameLink {
    /// The iframes from the page down to the frame the link is in.
    pub path: Vec<NodeId>,
    /// The `<a>` element, in that frame's document.
    pub node: NodeId,
    pub url: Url,
    /// The `target` attribute, trimmed.
    pub target: Option<String>,
    /// The referrer the navigation sends; `None` for `rel=noreferrer`.
    pub referrer: Option<NavReferrer>,
    /// The `href` is only a fragment (`#x`).
    pub fragment_only: bool,
}

/// The parts of a frame's document that Tab navigation walks (see
/// [`crate::keyboard::TabStop`]).
pub(crate) struct TabFrame<'a> {
    pub document: &'a Document,
    pub styles: &'a StyledDocument,
    pub root: Option<&'a LayoutBox>,
    pub frames: &'a FrameSet,
    /// The content box offset from the `<iframe>`'s border box (border + padding).
    pub inset: (f32, f32),
}

/// What [`FrameSet::navigate`] did.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrameNavigation {
    /// The frame will load the URL at the next synchronisation.
    Started,
    /// A fragment of the frame's own document: it scrolled.
    Scrolled,
    /// There is no such frame (it went away).
    Missing,
}

pub(crate) fn without_fragment(url: &Url) -> Url {
    let mut u = url.clone();
    u.set_fragment(None);
    u
}

fn blank_url() -> Url {
    Url::parse("about:blank").expect("a constant, valid URL")
}

fn srcdoc_url() -> Url {
    Url::parse("about:srcdoc").expect("a constant, valid URL")
}

impl FrameSet {
    pub(crate) fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Brings the frames in line with `layout`: creates the documents of new iframes, drops those
    /// of iframes that are gone or changed their source, resizes frames whose content box
    /// changed and rebuilds their display lists where needed. Returns whether any frame's
    /// display list changed (the owner must repaint).
    pub(crate) fn sync(
        &mut self,
        layout: &LayoutTree,
        doc: &Document,
        owner: &Owner<'_>,
        cx: &mut SyncCx<'_>,
    ) -> bool {
        let mut wanted: Vec<(NodeId, Size, (f32, f32))> = Vec::new();
        layout.for_each_box(|b, frame| {
            if b.replaced.as_ref().and_then(|r| r.control) == Some(ControlMark::Frame)
                && let Some(node) = b.node
            {
                let d = lode_layout::placed(b, frame);
                let border = d.border_box();
                wanted.push((
                    node,
                    Size {
                        width: d.content.width.max(0.0),
                        height: d.content.height.max(0.0),
                    },
                    (d.content.x - border.x, d.content.y - border.y),
                ));
            }
        });
        let before = self.slots.len();
        let mut changed = false;
        if wanted.is_empty() {
            self.slots.clear();
            return before > 0;
        }
        let keep: std::collections::HashSet<NodeId> = wanted.iter().map(|w| w.0).collect();
        self.slots.retain(|n, _| keep.contains(n));
        changed |= self.slots.len() != before;
        for (node, size, inset) in wanted {
            let Some(el) = doc.element(node) else {
                self.slots.remove(&node);
                continue;
            };
            cx.count += 1;
            let over_cap = cx.count > MAX_FRAMES_PER_PAGE || owner.depth >= MAX_FRAME_DEPTH;
            let slot = self.slots.entry(node).or_insert_with(|| {
                changed = true;
                Slot::new(inset)
            });
            slot.inset = inset;
            if over_cap {
                // A frame past a cap stays empty; it is reported once.
                if slot.loaded.is_none() {
                    if let Source::Url(url) = source_of(el, owner, cx.env.max_document_bytes) {
                        cx.blocked.push(url);
                    }
                    slot.loaded = Some((Source::Blank, 0));
                    changed = true;
                }
                continue;
            }
            let attr = source_of(el, owner, cx.env.max_document_bytes);
            if slot.attr_seen.as_ref().is_some_and(|seen| *seen != attr) {
                // The iframe's own `src` or `srcdoc` changed: it wins over an earlier click.
                slot.nav = None;
            }
            slot.attr_seen = Some(attr.clone());
            let (desired, serial) = match &slot.nav {
                Some(n) => (Source::Url(n.url.clone()), n.serial),
                None => (attr, 0),
            };
            let mut path = owner.path.to_vec();
            path.push(node);
            // The worker's answer, if it is for what the frame wants now.
            let mut outcome = None;
            if let Some((id, o)) = slot.arrived.take()
                && slot.pending.as_ref().is_some_and(|p| p.id == id)
            {
                let p = slot.pending.take();
                if p.is_some_and(|p| p.source == desired && p.serial == serial) {
                    outcome = Some(o);
                }
            }
            let settled = slot
                .loaded
                .as_ref()
                .is_some_and(|(s, n)| *s == desired && *n == serial);
            if outcome.is_none() && !settled {
                let waiting = slot.pending.as_ref().is_some_and(|p| {
                    p.source == desired && p.serial == serial && p.running.is_some()
                });
                if !waiting {
                    let referrer = slot.nav.as_ref().map(|n| n.referrer.as_ref());
                    match load(el, &desired, referrer, owner, &path, cx) {
                        Step::Done(o) => {
                            slot.pending = None;
                            outcome = Some(o);
                        }
                        Step::Running(token, id) => {
                            slot.pending = Some(Pending {
                                id,
                                source: desired.clone(),
                                serial,
                                running: Some(token),
                            });
                        }
                        Step::Wait => {
                            // The old document, if any, stays until a slot frees.
                            slot.pending = Some(Pending {
                                id: 0,
                                source: desired.clone(),
                                serial,
                                running: None,
                            });
                        }
                    }
                }
            }
            if let Some(o) = outcome {
                slot.doc = match o {
                    Outcome::Doc(loaded) => Some(Box::new(FrameDoc::build(
                        &desired, *loaded, owner, path, size, cx,
                    ))),
                    Outcome::Blocked => {
                        if let Source::Url(url) = &desired {
                            cx.blocked.push(url.clone());
                        }
                        None
                    }
                    Outcome::Failed => None,
                };
                slot.loaded = Some((desired, serial));
                changed = true;
            }
            if let Some(frame) = slot.doc.as_mut() {
                changed |= frame.refresh(size, cx);
            }
        }
        changed
    }

    /// Queues the navigation of the iframe at `path` (the iframes from the page down, see
    /// [`Owner::path`]) to `url`: the next [`FrameSet::sync`] loads it through the same checks as
    /// the iframe's first load. A link to a fragment of the document the frame shows (or, with
    /// `in_document`, any fragment of an `about:` document) only scrolls it.
    pub(crate) fn navigate(
        &mut self,
        path: &[NodeId],
        url: Url,
        referrer: Option<NavReferrer>,
        in_document: bool,
    ) -> FrameNavigation {
        let Some(slot) = self.slot_mut(path) else {
            return FrameNavigation::Missing;
        };
        if let Some(frame) = slot.doc.as_mut()
            && let Some(fragment) = url.fragment()
            && (without_fragment(&frame.url) == without_fragment(&url)
                || (in_document && frame.url.scheme() == "about"))
        {
            frame.scroll_to_fragment(fragment);
            return FrameNavigation::Scrolled;
        }
        slot.nav = Some(Nav {
            url: without_fragment(&url),
            referrer,
            serial: next_id(),
        });
        FrameNavigation::Started
    }

    fn slot_mut(&mut self, path: &[NodeId]) -> Option<&mut Slot> {
        let (first, rest) = path.split_first()?;
        let slot = self.slots.get_mut(first)?;
        if rest.is_empty() {
            Some(slot)
        } else {
            slot.doc.as_mut()?.frames.slot_mut(rest)
        }
    }

    /// The frame document at `path` (the iframes from the page down, see [`Owner::path`]).
    fn frame(&self, path: &[NodeId]) -> Option<&FrameDoc> {
        let (first, rest) = path.split_first()?;
        let doc = self.slots.get(first)?.doc.as_ref()?;
        if rest.is_empty() {
            Some(doc)
        } else {
            doc.frames.frame(rest)
        }
    }

    fn frame_mut(&mut self, path: &[NodeId]) -> Option<&mut FrameDoc> {
        let (first, rest) = path.split_first()?;
        let doc = self.slots.get_mut(first)?.doc.as_mut()?;
        if rest.is_empty() {
            Some(doc)
        } else {
            doc.frames.frame_mut(rest)
        }
    }

    /// The parts of the frame of the iframe `node` that Tab navigation walks, when it has a
    /// document.
    pub(crate) fn tab_frame(&self, node: NodeId) -> Option<TabFrame<'_>> {
        let slot = self.slots.get(&node)?;
        let doc = slot.doc.as_ref()?;
        Some(TabFrame {
            document: &doc.document,
            styles: &doc.styles,
            root: doc.layout.root.as_ref(),
            frames: &doc.frames,
            inset: slot.inset,
        })
    }

    /// The focused element of the frames' documents, with the iframes down to it (only one
    /// document has focus).
    pub(crate) fn focused_node(&self) -> Option<(Vec<NodeId>, NodeId)> {
        let mut path = Vec::new();
        let node = self.focused_node_into(&mut path)?;
        Some((path, node))
    }

    fn focused_node_into(&self, path: &mut Vec<NodeId>) -> Option<NodeId> {
        for (node, slot) in &self.slots {
            let Some(doc) = slot.doc.as_ref() else {
                continue;
            };
            path.push(*node);
            if let Some(n) = doc.document.focus() {
                return Some(n);
            }
            if let Some(n) = doc.frames.focused_node_into(path) {
                return Some(n);
            }
            path.pop();
        }
        None
    }

    /// The followable link of the focused element `node` of the frame at `path`, for Enter
    /// (see [`FrameLink`]); `None` unless it is an `<a href>`.
    pub(crate) fn focused_link(&self, path: &[NodeId], node: NodeId) -> Option<FrameLink> {
        let frame = self.frame(path)?;
        let el = frame.document.element(node)?;
        if !(el.name == "a" && el.attr("href").is_some()) {
            return None;
        }
        let (a, url) = frame.link_node(node)?;
        frame.link_of(path, a, url)
    }

    /// The user-scrollable (vertically) containers around `node` in the frame at `path`,
    /// innermost first.
    pub(crate) fn key_chain(&self, path: &[NodeId], node: NodeId) -> Vec<NodeId> {
        let Some(frame) = self.frame(path) else {
            return Vec::new();
        };
        let mut chain = frame.container_chain(node, false);
        chain.retain(|n| frame.scrollers.get(n).is_some_and(|c| c.user_y));
        chain
    }

    /// The distance of a page-size key scroll for `chain` in the frame at `path` (90% of the
    /// innermost container's height, else of the frame's viewport).
    pub(crate) fn key_page_px(&self, path: &[NodeId], chain: &[NodeId]) -> f32 {
        let Some(frame) = self.frame(path) else {
            return 0.0;
        };
        let h = chain
            .first()
            .and_then(|n| frame.scrollers.get(n))
            .map_or(frame.size.height, |c| c.port.height);
        h * 0.9
    }

    /// A key scroll by `dy` in the frame at `path`: through `chain` (see
    /// [`crate::View::scroll_chain`]), then the frame itself (vertically). Returns the part
    /// of `dy` nobody took and whether a display list changed.
    pub(crate) fn key_scroll_by(
        &mut self,
        path: &[NodeId],
        chain: &[NodeId],
        dy: f32,
    ) -> (f32, bool) {
        let Some(frame) = self.frame_mut(path) else {
            return (dy, false);
        };
        let (_, rest) = frame.scroll_chain(chain, 0.0, dy);
        let mut changed = rest != dy;
        let mut rest = rest;
        if rest != 0.0 {
            let max = frame.max_scroll();
            let to = (frame.scroll_y + rest).clamp(0.0, max);
            if to != frame.scroll_y {
                frame.scroll_y = to;
                frame.stale = true;
                changed = true;
                rest = 0.0;
            }
        }
        (rest, changed)
    }

    /// Home / End in the frame at `path`: the innermost container of `chain` jumps to its
    /// start or end, or without one the frame itself scrolls there (no chaining). Returns
    /// whether a display list changed.
    pub(crate) fn key_scroll_edge(&mut self, path: &[NodeId], chain: &[NodeId], end: bool) -> bool {
        let Some(frame) = self.frame_mut(path) else {
            return false;
        };
        let Some(&n) = chain.first() else {
            let to = if end { frame.max_scroll() } else { 0.0 };
            if to == frame.scroll_y {
                return false;
            }
            frame.scroll_y = to;
            frame.stale = true;
            return true;
        };
        let Some(c) = frame.scrollers.get(&n).copied() else {
            return false;
        };
        let before = frame.offset(n);
        frame.set_offset(n, (before.0, if end { c.max_y() } else { 0.0 }));
        frame.offset(n) != before
    }

    /// Scrolls the element `node` of the frame at `path` into view (`rect` is its box in the
    /// innermost document's unscrolled layout coordinates): its scroll containers and the
    /// frame itself, and each frame on the way so that the nested `<iframe>` is visible.
    /// Returns whether a display list changed.
    pub(crate) fn reveal(&mut self, path: &[NodeId], node: NodeId, rect: Rect) -> bool {
        let Some((first, rest)) = path.split_first() else {
            return false;
        };
        let Some(slot) = self.slots.get_mut(first) else {
            return false;
        };
        let Some(frame) = slot.doc.as_mut() else {
            return false;
        };
        if rest.is_empty() {
            return frame.reveal_in_containers(node, rect);
        }
        let mut changed = frame.frames.reveal(rest, node, rect);
        if let Some(iframe) = frame.element_rect(rest[0]) {
            changed |= frame.reveal_in_containers(rest[0], iframe);
        }
        changed
    }

    /// Stores a worker's answer in the slot it was started for. Returns whether a slot was
    /// waiting for it.
    pub(crate) fn deliver(&mut self, result: FrameResult) -> bool {
        let FrameResult { path, id, outcome } = result;
        let Some(slot) = self.slot_mut(&path) else {
            return false;
        };
        if slot.pending.as_ref().is_some_and(|p| p.id == id) {
            slot.arrived = Some((id, outcome));
            return true;
        }
        false
    }

    /// Loads still waiting or running (frames whose document has not arrived).
    pub(crate) fn pending_count(&self) -> usize {
        self.slots
            .values()
            .map(|s| {
                usize::from(s.pending.is_some() || s.arrived.is_some())
                    + s.doc.as_ref().map_or(0, |d| d.frames.pending_count())
            })
            .sum()
    }

    /// Gives up every load that is not finished (`View::stop`): the frame keeps what it shows.
    /// Returns whether there were any.
    pub(crate) fn cancel_pending(&mut self) -> bool {
        let mut any = false;
        for slot in self.slots.values_mut() {
            if let Some(p) = slot.pending.take() {
                slot.loaded = Some((p.source.clone(), p.serial));
                any = true;
            }
            slot.arrived = None;
            if let Some(d) = slot.doc.as_mut() {
                any |= d.frames.cancel_pending();
            }
        }
        any
    }

    /// The iframe whose `name` is `name`, searching the frames of this document in tree order
    /// and the frames inside each before the next sibling (HTML "choose a navigable", restricted
    /// to the page's own frames). `path` receives the iframes down to it.
    pub(crate) fn find_named(&self, doc: &Document, name: &str, path: &mut Vec<NodeId>) -> bool {
        for node in doc.descendants(doc.root()) {
            let Some(slot) = self.slots.get(&node) else {
                continue;
            };
            path.push(node);
            if doc.element(node).and_then(|e| e.attr("name")) == Some(name) {
                return true;
            }
            if let Some(d) = &slot.doc
                && d.frames.find_named(&d.document, name, path)
            {
                return true;
            }
            path.pop();
        }
        false
    }

    /// Whether the point `local` (relative to the border box of the iframe `node`) is inside the
    /// content box of a frame that has a document.
    pub(crate) fn inside(&self, node: NodeId, local: (f32, f32)) -> bool {
        let Some(slot) = self.slots.get(&node) else {
            return false;
        };
        let Some(frame) = slot.doc.as_ref() else {
            return false;
        };
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        x >= 0.0 && y >= 0.0 && x < frame.size.width && y < frame.size.height
    }

    /// The element under `local` in the innermost frame under it (see [`FrameSet::inside`]);
    /// `path` collects the iframes down to that frame. `None` when the point is not inside a
    /// frame with a document.
    pub(crate) fn element_at(
        &self,
        node: NodeId,
        local: (f32, f32),
        path: &mut Vec<NodeId>,
    ) -> Option<NodeId> {
        if !self.inside(node, local) {
            return None;
        }
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        path.push(node);
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        frame.element_at(x, y + frame.scroll_y, path)
    }

    /// Sets `:hover` or `:active` on the element `node` of the frame at `path` and on the
    /// `<iframe>` element of each frame holding it, clearing the state in every other frame
    /// (`node` is `None` to clear it everywhere). Returns whether a frame's document changed.
    pub(crate) fn set_pointer(
        &mut self,
        state: PointerKind,
        path: &[NodeId],
        node: Option<NodeId>,
    ) -> bool {
        let mut changed = false;
        for (iframe, slot) in self.slots.iter_mut() {
            let Some(frame) = slot.doc.as_mut() else {
                continue;
            };
            let (want, rest) = match path.split_first() {
                Some((first, rest)) if first == iframe => {
                    if rest.is_empty() {
                        (node, &[][..])
                    } else {
                        (Some(rest[0]), rest)
                    }
                }
                _ => (None, &[][..]),
            };
            changed |= frame.set_pointer(state, want);
            changed |= frame.frames.set_pointer(state, rest, node);
        }
        changed
    }

    /// Clears the focus of every frame's document. Returns whether any had focus.
    pub(crate) fn clear_focus(&mut self) -> bool {
        let mut changed = false;
        for slot in self.slots.values_mut() {
            if let Some(frame) = slot.doc.as_mut() {
                changed |= frame.set_focus(None, false);
                changed |= frame.frames.clear_focus();
            }
        }
        changed
    }

    /// Focuses the nearest focusable element from `node` up in the frame at `path` (clearing
    /// its focus when there is none), after clearing the focus of every other frame. Returns
    /// whether a frame's document changed.
    pub(crate) fn focus_in(&mut self, path: &[NodeId], node: NodeId, visible: bool) -> bool {
        let mut changed = false;
        for (iframe, slot) in self.slots.iter_mut() {
            let Some(frame) = slot.doc.as_mut() else {
                continue;
            };
            match path.split_first() {
                Some((first, rest)) if first == iframe && rest.is_empty() => {
                    let target = crate::keyboard::focus_target(&frame.document, node);
                    changed |= frame.set_focus(target, visible);
                    changed |= frame.frames.clear_focus();
                }
                Some((first, rest)) if first == iframe => {
                    changed |= frame.set_focus(None, visible);
                    changed |= frame.frames.focus_in(rest, node, visible);
                }
                _ => {
                    changed |= frame.set_focus(None, false);
                    changed |= frame.frames.clear_focus();
                }
            }
        }
        changed
    }

    /// The `id` of the focused element of a frame's document, if any (`None` when the frame
    /// it is in comes first or the element has no `id`).
    pub(crate) fn focused_id(&self) -> Option<String> {
        for slot in self.slots.values() {
            let Some(frame) = slot.doc.as_ref() else {
                continue;
            };
            if let Some(n) = frame.document.focus() {
                return frame
                    .document
                    .element(n)
                    .and_then(|e| e.id())
                    .map(str::to_owned);
            }
            if let Some(id) = frame.frames.focused_id() {
                return Some(id);
            }
        }
        None
    }

    /// Whether an element of a frame's document has focus.
    pub(crate) fn has_focus(&self) -> bool {
        self.slots.values().any(|slot| {
            slot.doc
                .as_ref()
                .is_some_and(|f| f.document.focus().is_some() || f.frames.has_focus())
        })
    }

    /// The followable link under `local` (see [`FrameSet::inside`]) in the innermost frame, with
    /// what a click needs. `path` collects the iframes down to that frame.
    pub(crate) fn link_at(
        &self,
        node: NodeId,
        local: (f32, f32),
        path: &mut Vec<NodeId>,
    ) -> Option<FrameLink> {
        if !self.inside(node, local) {
            return None;
        }
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        path.push(node);
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        frame.link_at(x, y + frame.scroll_y, path)
    }

    /// The nested documents to paint, by iframe element.
    pub(crate) fn paint_map(&self) -> lode_paint::FrameMap {
        self.slots
            .iter()
            .filter_map(|(node, slot)| {
                let d = slot.doc.as_ref()?;
                Some((
                    *node,
                    lode_paint::FrameContent {
                        items: d.list.items.clone(),
                        background: d.list.background,
                        scroll_y: d.scroll_y,
                    },
                ))
            })
            .collect()
    }

    /// The element of the innermost frame under `local`, a point relative to the border box of
    /// the iframe `node`; `None` when the point is on the border or padding, or `node` has no
    /// frame document.
    pub(crate) fn hit(&self, node: NodeId, local: (f32, f32), depth: usize) -> Option<FrameHit> {
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        if x < 0.0 || y < 0.0 || x >= frame.size.width || y >= frame.size.height {
            return None;
        }
        frame.hit_at(x, y + frame.scroll_y, depth)
    }

    /// Scrolls, per axis, the innermost frame under `local` (see [`FrameSet::hit`]) that can
    /// move in the direction of `(dx, dy)`: its scroll containers first, then that frame
    /// itself. Returns the part of `(dx, dy)` nobody took.
    pub(crate) fn wheel(
        &mut self,
        node: NodeId,
        local: (f32, f32),
        dx: f32,
        dy: f32,
    ) -> (f32, f32) {
        let Some(slot) = self.slots.get_mut(&node) else {
            return (dx, dy);
        };
        let inset = slot.inset;
        let Some(frame) = slot.doc.as_mut() else {
            return (dx, dy);
        };
        let (x, y) = (local.0 - inset.0, local.1 - inset.1);
        if x < 0.0 || y < 0.0 || x >= frame.size.width || y >= frame.size.height {
            return (dx, dy);
        }
        frame.wheel_at(x, y + frame.scroll_y, dx, dy)
    }
}

/// The source `el` asks for.
fn source_of(el: &lode_dom::ElementData, owner: &Owner<'_>, limit: u64) -> Source {
    if let Some(text) = el.attr("srcdoc") {
        if text.len() as u64 > limit {
            return Source::Blank;
        }
        return Source::Srcdoc {
            text: text.to_owned(),
            base: owner.base.clone(),
        };
    }
    let Some(src) = el.attr("src") else {
        return Source::Blank;
    };
    let src = src.trim_matches(|c: char| c.is_ascii_whitespace());
    if src.is_empty() {
        return Source::Blank;
    }
    match lode_net::join_url(owner.base, src) {
        Some(url) if url.scheme() == "about" => Source::Blank,
        Some(url) => Source::Url(without_fragment(&url)),
        // An unparsable URL fails to load: an empty frame.
        None => Source::Blank,
    }
}

/// Starts loading the document of the iframe `el` for `source`. `referrer` is `Some` for a
/// frame a link click navigated (the link's referrer, `None` inside for `rel=noreferrer`);
/// `path` identifies the iframe for a worker's answer.
fn load(
    el: &lode_dom::ElementData,
    source: &Source,
    referrer: Option<Option<&NavReferrer>>,
    owner: &Owner<'_>,
    path: &[NodeId],
    cx: &SyncCx<'_>,
) -> Step {
    let loaded = |url: Url, html: String| {
        Step::Done(Outcome::Doc(Box::new(Loaded {
            url,
            html,
            xml: false,
            csp: Csp::default(),
            referrer_policy: owner.referrer_policy,
        })))
    };
    match source {
        Source::Blank => loaded(blank_url(), String::new()),
        Source::Srcdoc { text, .. } => loaded(srcdoc_url(), text.clone()),
        Source::Url(url) => load_url(el, url, referrer, owner, path, cx),
    }
}

/// Whether the page's policy lets a frame document load `url` (`redirected`: a redirect hop).
fn policy_allows(
    policy: Option<&Arc<dyn ResourcePolicy>>,
    owner_url: &Url,
    url: &Url,
    redirected: bool,
) -> bool {
    let Some(policy) = policy else {
        return true;
    };
    let request = ResourceRequest {
        url: url.clone(),
        destination: Destination::Frame,
        document_url: owner_url.clone(),
        initiator: lode_net::Origin::of(owner_url),
        redirected,
        mode: lode_net::RequestMode::NoCors,
    };
    policy.resource_request(&request) == ResourceDecision::Allow
}

fn load_url(
    el: &lode_dom::ElementData,
    url: &Url,
    referrer: Option<Option<&NavReferrer>>,
    owner: &Owner<'_>,
    path: &[NodeId],
    cx: &SyncCx<'_>,
) -> Step {
    let blocked = Step::Done(Outcome::Blocked);
    let failed = Step::Done(Outcome::Failed);
    let url = match policy::check_request(
        url,
        Destination::Frame,
        Initiator::Document(owner.origin_url),
    ) {
        Verdict::Allow => url.clone(),
        Verdict::Upgrade(upgraded) => upgraded,
        _ => return blocked,
    };
    if owner.chain.contains(&without_fragment(&url)) {
        return blocked;
    }
    // The page's CSP (`frame-src`) and the embedder's policy.
    if !policy_allows(owner.policy, owner.origin_url, &url, false) {
        return blocked;
    }
    let env = cx.env;
    let limit = env.max_document_bytes;
    let loaded = match url.scheme() {
        "data" => {
            let Ok(data) = lode_net::data_url::decode_data_url(&url, limit) else {
                return failed;
            };
            let kind = sniff_document(Some(&data.mime.essence()), false, &data.body);
            let Some((html, xml)) = document_text(&kind, &data.body) else {
                return failed;
            };
            Loaded {
                url: url.clone(),
                html,
                xml,
                csp: Csp::default(),
                referrer_policy: ReferrerPolicy::Default,
            }
        }
        "file" if env.allow_file => {
            let Ok(bytes) = lode_net::file::read_file(&url, limit) else {
                return failed;
            };
            let xml = crate::net::is_xhtml_path(&url);
            Loaded {
                url: url.clone(),
                html: if xml {
                    lode_html::decode_xml(&bytes).0
                } else {
                    lode_html::decode(&bytes).0
                },
                xml,
                csp: Csp::default(),
                referrer_policy: ReferrerPolicy::Default,
            }
        }
        "http" | "https" => {
            let Some(fetcher) = env.fetcher.as_ref() else {
                return failed;
            };
            let (referrer_source, referrer_policy) = match referrer {
                Some(Some(r)) => (r.source.clone(), r.policy),
                Some(None) => (owner.origin_url.clone(), ReferrerPolicy::NoReferrer),
                None => (
                    owner.origin_url.clone(),
                    referrer::element_policy(el, owner.referrer_policy),
                ),
            };
            let job = FetchJob {
                url,
                owner_url: owner.origin_url.clone(),
                policy: owner.policy.cloned(),
                top_url: owner.chain.first().cloned(),
                referrer_source,
                referrer_policy,
                max_bytes: limit,
            };
            if let Some(net) = &env.net {
                return spawn_fetch(net, fetcher, job, path, owner.chain);
            }
            // On the embedder thread, within the budget all frames of a synchronisation share.
            let Some(timeout) = cx.remaining() else {
                return failed;
            };
            return match run_fetch(&**fetcher, &job, &CancelToken::new(), Some(timeout)) {
                Outcome::Doc(loaded) => Step::Done(chain_checked(*loaded, owner.chain)),
                other => Step::Done(other),
            };
        }
        _ => return failed,
    };
    Step::Done(chain_checked(loaded, owner.chain))
}

/// A frame that the redirects led back to an ancestor stays empty too.
fn chain_checked(loaded: Loaded, chain: &[Url]) -> Outcome {
    if chain.contains(&without_fragment(&loaded.url)) {
        Outcome::Blocked
    } else {
        Outcome::Doc(Box::new(loaded))
    }
}

/// The text of a document body of kind `kind` and whether it is XML: HTML as is, plain text as a
/// `<pre>` document, XHTML decoded by its XML declaration.
fn document_text(kind: &DocumentType, body: &[u8]) -> Option<(String, bool)> {
    match kind {
        DocumentType::Html => Some((lode_html::decode(body).0, false)),
        DocumentType::PlainText => Some((
            crate::net::plain_text_document(&lode_html::decode(body).0),
            false,
        )),
        DocumentType::Other(mime) if crate::net::is_xml_mime(mime) => {
            (!crate::net::xml_is_not_xhtml(mime, body))
                .then(|| (lode_html::decode_xml(body).0, true))
        }
        _ => None,
    }
}

/// Everything a frame document fetch needs, owned so that it can run on a worker.
struct FetchJob {
    url: Url,
    /// The document that embeds the frame: initiator, policy context and `X-Frame-Options` origin.
    owner_url: Url,
    policy: Option<Arc<dyn ResourcePolicy>>,
    top_url: Option<Url>,
    referrer_source: Url,
    referrer_policy: ReferrerPolicy,
    max_bytes: u64,
}

/// Queues `job` on the worker pool; at most [`MAX_FRAME_FETCHES_IN_FLIGHT`] run at once.
fn spawn_fetch(
    net: &FrameNet,
    fetcher: &Arc<dyn Fetcher>,
    job: FetchJob,
    path: &[NodeId],
    chain: &[Url],
) -> Step {
    if net.in_flight.fetch_add(1, Ordering::AcqRel) >= MAX_FRAME_FETCHES_IN_FLIGHT {
        net.in_flight.fetch_sub(1, Ordering::AcqRel);
        return Step::Wait;
    }
    let cancel = CancelToken::new();
    let id = next_id();
    let (fetcher, token) = (Arc::clone(fetcher), cancel.clone());
    let (tx, hub, count) = (
        net.tx.clone(),
        Arc::clone(&net.hub),
        Arc::clone(&net.in_flight),
    );
    let (path, chain) = (path.to_vec(), chain.to_vec());
    let work: crate::net::Job = Box::new(move || {
        // A panicking fetcher must not kill the worker.
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            run_fetch(&*fetcher, &job, &token, None)
        }))
        .unwrap_or(Outcome::Failed);
        let outcome = match outcome {
            Outcome::Doc(loaded) => chain_checked(*loaded, &chain),
            other => other,
        };
        count.fetch_sub(1, Ordering::AcqRel);
        // The view may be gone; a failed send is fine. A cancelled fetch still answers, so that
        // frames waiting for a slot are tried again.
        let outcome = if token.is_cancelled() {
            Outcome::Failed
        } else {
            outcome
        };
        if tx.send(FrameResult { path, id, outcome }).is_ok() {
            hub.wake();
        }
    });
    match net.pool.submit(work) {
        Ok(()) => Step::Running(cancel, id),
        Err(_) => {
            net.in_flight.fetch_sub(1, Ordering::AcqRel);
            Step::Done(Outcome::Failed)
        }
    }
}

/// Fetches and reads the document of `job` through the redirect driver, with the policy asked
/// for every hop. `timeout` is the inline budget; workers use the fetch default.
fn run_fetch(
    fetcher: &dyn Fetcher,
    job: &FetchJob,
    cancel: &CancelToken,
    timeout: Option<Duration>,
) -> Outcome {
    let mut request = FetchRequest::new(job.url.clone(), Destination::Frame);
    request.referrer_policy = job.referrer_policy;
    request.initiator = Some(lode_net::Origin::of(&job.owner_url));
    request.top_level_url = job.top_url.clone();
    request.headers.push((
        "Accept".into(),
        "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8".into(),
    ));
    let mut limits = FetchLimits::new(job.max_bytes, cancel.clone());
    if let Some(t) = timeout {
        limits.timeout = t;
    }
    let mut ctx = PolicyContext::new(Initiator::Document(&job.owner_url));
    ctx.referrer_source = Some(&job.referrer_source);
    let denied = std::cell::Cell::new(false);
    let mut hook = |hop: &lode_net::redirect::RedirectHop<'_>| {
        if policy_allows(job.policy.as_ref(), &job.owner_url, hop.to, true) {
            HopDecision::Follow
        } else {
            denied.set(true);
            HopDecision::Deny
        }
    };
    let response = fetch_with_redirects(fetcher, request, ctx, &mut hook, &limits);
    let Ok(mut response) = response else {
        return if denied.get() {
            Outcome::Blocked
        } else {
            Outcome::Failed
        };
    };
    if !(200..300).contains(&response.response.status) {
        return Outcome::Failed;
    }
    // `X-Frame-Options`: DENY forbids framing, SAMEORIGIN allows the same origin only.
    if let Some(xfo) = response.response.header("x-frame-options") {
        let xfo = xfo.trim().to_ascii_lowercase();
        let same = lode_net::Origin::of(&response.url) == lode_net::Origin::of(&job.owner_url);
        if xfo == "deny" || (xfo == "sameorigin" && !same) {
            return Outcome::Blocked;
        }
    }
    let final_url = response.url.clone();
    let referrer_policy = response
        .response
        .header("referrer-policy")
        .map_or(ReferrerPolicy::Default, ReferrerPolicy::parse_header);
    let csp = Csp::parse_headers(
        response
            .response
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("content-security-policy"))
            .map(|(_, v)| v.as_str()),
    );
    let Ok(body) = response.read_body() else {
        return Outcome::Failed;
    };
    let kind = sniff_document(response.content_type(), response.nosniff(), &body);
    let Some((html, xml)) = document_text(&kind, &body) else {
        return Outcome::Failed;
    };
    Outcome::Doc(Box::new(Loaded {
        url: final_url,
        html,
        xml,
        csp,
        referrer_policy,
    }))
}

impl FrameDoc {
    /// Parses, styles and lays out `loaded` for a viewport of `size`; the display list is built
    /// by the first [`FrameDoc::refresh`].
    fn build(
        source: &Source,
        loaded: Loaded,
        owner: &Owner<'_>,
        path: Vec<NodeId>,
        size: Size,
        cx: &mut SyncCx<'_>,
    ) -> FrameDoc {
        let env = cx.env;
        let inherits = !matches!(source, Source::Url(_));
        let origin_url = if inherits {
            owner.origin_url.clone()
        } else {
            loaded.url.clone()
        };
        let fallback_base = if inherits {
            owner.base.clone()
        } else {
            loaded.url.clone()
        };
        let mut document = crate::net::parse_source(&loaded.html, loaded.xml, &loaded.url).document;
        details::ensure_exclusivity(&mut document);
        // `about:blank` and `about:srcdoc` documents keep the policies of their parent.
        let header_csp = if inherits {
            owner.csp.clone()
        } else {
            loaded.csp
        };
        let csp = Arc::new(csp::document_csp(&document, header_csp));
        csp::apply_to_document(&csp, &mut document);
        let policy = csp::wrap(&csp, env.policy.clone());
        let base = base_url::document_base(&document, &fallback_base);
        let referrer_policy = referrer::document_policy(&document, loaded.referrer_policy);
        let mode = stylesheets::FetchMode::Inline(cx.remaining().unwrap_or(Duration::ZERO));
        let author = stylesheets::author_sheets(
            &document,
            &stylesheets::SheetServices {
                document_url: &origin_url,
                base_url: &base,
                allow_file: env.allow_file,
                fetcher: env.fetcher.as_ref(),
                policy: policy.as_ref(),
                referrer_policy,
                csp: &csp,
            },
            &mut stylesheets::SheetCache::new(&origin_url, None),
            mode,
        )
        .sheets;
        let viewport = viewport_of(size, env.dpr);
        let mut image_net = env.image_net.clone();
        image_net.policy = policy.clone();
        let mut images = images::load_with_policy(
            &document,
            &origin_url,
            &base,
            env.allow_file,
            viewport,
            (Some(image_net), referrer_policy),
            None,
        );
        let layout_cache = lode_layout::LayoutCache::new();
        let mut sheets: Vec<&Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(author.iter());
        let (styles, layout, _, _) = crate::style_and_layout(
            &document,
            &sheets,
            cx.fonts,
            viewport,
            size,
            None,
            (&layout_cache, &images.by_node),
        );
        images::load_backgrounds(&mut images, &layout);
        let pointer_rules = author.iter().any(|s| s.uses_pointer_state());
        let mut chain = owner.chain.to_vec();
        chain.push(without_fragment(&loaded.url));
        let mut frame = FrameDoc {
            url: loaded.url,
            origin_url,
            base,
            csp,
            policy,
            referrer_policy,
            document,
            author,
            images,
            styles,
            layout,
            layout_cache,
            size,
            dpr: env.dpr,
            scroll_y: 0.0,
            has_sticky: false,
            scrollers: HashMap::new(),
            offsets: HashMap::new(),
            list: lode_paint::DisplayList {
                background: lode_css::Color::WHITE,
                items: Vec::new(),
            },
            hits: lode_paint::HitMap::default(),
            frames: FrameSet::default(),
            chain,
            depth: owner.depth + 1,
            path,
            stale: true,
            pointer_rules,
            restyle: false,
        };
        frame.refresh_scroll();
        frame
    }

    /// Sets `:hover` or `:active` to `node`, when an author sheet mentions it. Returns
    /// whether the document changed (it must then be restyled).
    fn set_pointer(&mut self, state: PointerKind, node: Option<NodeId>) -> bool {
        if !self.pointer_rules {
            return false;
        }
        let changed = match state {
            PointerKind::Hover => self.document.set_hover(node),
            PointerKind::Active => self.document.set_active(node),
        };
        if changed {
            self.restyle = true;
        }
        changed
    }

    /// Sets the focused element (see [`Document::set_focus`]). Returns whether the document
    /// changed (it must then be restyled).
    fn set_focus(&mut self, node: Option<NodeId>, visible: bool) -> bool {
        if self.document.set_focus(node, visible) {
            self.restyle = true;
            true
        } else {
            false
        }
    }

    /// Recomputes the scroll containers and the sticky flag from `layout` and re-clamps the
    /// offsets (unknown containers and zero offsets are dropped).
    fn refresh_scroll(&mut self) {
        self.has_sticky = lode_layout::has_sticky(&self.layout);
        self.scrollers = lode_layout::scroll_containers(&self.layout)
            .into_iter()
            .map(|c| (c.node, c))
            .collect();
        let scrollers = &self.scrollers;
        self.offsets.retain(|n, off| match scrollers.get(n) {
            Some(c) => {
                *off = c.clamp(*off);
                *off != (0.0, 0.0)
            }
            None => false,
        });
    }

    fn offset(&self, node: NodeId) -> (f32, f32) {
        self.offsets.get(&node).copied().unwrap_or((0.0, 0.0))
    }

    /// Sets the offset of `node` (clamped); returns the offset now in effect, `None` when
    /// `node` is not a scroll container. The caller rebuilds painting when it changed.
    fn set_offset(&mut self, node: NodeId, to: (f32, f32)) -> Option<(f32, f32)> {
        let c = self.scrollers.get(&node)?;
        let to = c.clamp(to);
        let before = self.offset(node);
        if to == (0.0, 0.0) {
            self.offsets.remove(&node);
        } else if to != before {
            self.offsets.insert(node, to);
        }
        self.stale |= to != before;
        Some(to)
    }

    /// The document-space union of the boxes, line fragments and text of the elements of
    /// `wanted` in this frame's document.
    fn element_rects(&self, wanted: &HashSet<NodeId>) -> HashMap<NodeId, Rect> {
        let mut out = HashMap::new();
        if let Some(root) = &self.layout.root {
            crate::keyboard::collect_rects(&self.document, wanted, &mut out, root);
        }
        out
    }

    fn element_rect(&self, node: NodeId) -> Option<Rect> {
        let wanted: HashSet<NodeId> = HashSet::from([node]);
        self.element_rects(&wanted).get(&node).copied()
    }

    /// Scrolls the ancestors of `node` (all scroll containers around it, inner to outer) so
    /// that `rect`, its box in unscrolled layout coordinates, becomes visible in each, then
    /// the frame itself (vertically), like [`crate::View::reveal_in_containers`] does for the
    /// page. Returns whether something moved.
    fn reveal_in_containers(&mut self, node: NodeId, rect: Rect) -> bool {
        let chain = self.container_chain(node, true);
        let offsets: Vec<(f32, f32)> = chain.iter().map(|&n| self.offset(n)).collect();
        let margin = self
            .styles
            .get(node)
            .map_or(lode_css::Edges::all(0.0), |s| s.scroll_margin);
        let mut cur = scroll::snap_area(margin, rect);
        for o in &offsets {
            cur.x -= o.0;
            cur.y -= o.1;
        }
        let mut changed = false;
        for (i, &n) in chain.iter().enumerate() {
            let Some(c) = self.scrollers.get(&n).copied() else {
                continue;
            };
            let padding = self
                .styles
                .get(n)
                .map_or(lode_css::Edges::all(LengthPercentageAuto::Auto), |s| {
                    s.scroll_padding
                });
            let region = scroll::viewing_region(padding, &c);
            let (mut px, mut py) = (region.x, region.y);
            for o in &offsets[i + 1..] {
                px -= o.0;
                py -= o.1;
            }
            let port = Rect {
                x: px,
                y: py,
                ..region
            };
            let ddx = if c.scrolls_x {
                scroll::delta(cur.x, cur.width, port.x, port.width, false)
            } else {
                0.0
            };
            let ddy = if c.scrolls_y {
                scroll::delta(cur.y, cur.height, port.y, port.height, false)
            } else {
                0.0
            };
            let old = self.offset(n);
            let new = self
                .set_offset(n, (old.0 + ddx, old.1 + ddy))
                .unwrap_or(old);
            cur.x -= new.0 - old.0;
            cur.y -= new.1 - old.1;
            changed |= new != old;
        }
        // The frame's own scroll brings the box into the frame's viewport (least movement);
        // `cur` is where it is relative to the frame's content box before that scroll.
        let d = scroll::delta(
            cur.y - self.scroll_y,
            cur.height,
            0.0,
            self.size.height,
            false,
        );
        let to = (self.scroll_y + d).clamp(0.0, self.max_scroll());
        if to != self.scroll_y {
            self.scroll_y = to;
            changed = true;
        }
        self.stale |= changed;
        changed
    }

    /// The scroll containers among the ancestors-or-self of `node` (`strict`: ancestors only),
    /// innermost first.
    fn container_chain(&self, node: NodeId, strict: bool) -> Vec<NodeId> {
        let doc = &self.document;
        let mut out = Vec::new();
        let mut cur = if strict {
            doc.node(node).parent()
        } else {
            Some(node)
        };
        while let Some(n) = cur {
            if self.scrollers.contains_key(&n) {
                out.push(n);
            }
            cur = doc.node(n).parent();
        }
        out
    }

    fn max_scroll(&self) -> f32 {
        (self.layout.document_height - self.size.height).max(0.0)
    }

    /// Resizes to `size` if it changed, synchronises the frames inside and rebuilds the display
    /// list when something changed. Returns whether the display list was rebuilt.
    fn refresh(&mut self, size: Size, cx: &mut SyncCx<'_>) -> bool {
        let resized = size != self.size || self.dpr != cx.env.dpr;
        if resized {
            self.size = size;
            self.dpr = cx.env.dpr;
        }
        if resized || std::mem::take(&mut self.restyle) {
            let viewport = viewport_of(self.size, self.dpr);
            let mut sheets: Vec<&Stylesheet> = vec![lode_css::user_agent_stylesheet()];
            sheets.extend(self.author.iter());
            (self.styles, self.layout, _, _) = crate::style_and_layout(
                &self.document,
                &sheets,
                cx.fonts,
                viewport,
                size,
                None,
                (&self.layout_cache, &self.images.by_node),
            );
            images::load_backgrounds(&mut self.images, &self.layout);
            self.refresh_scroll();
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
            self.stale = true;
        }
        let mut frames = std::mem::take(&mut self.frames);
        let owner = Owner {
            origin_url: &self.origin_url,
            base: &self.base,
            csp: &self.csp,
            policy: self.policy.as_ref(),
            referrer_policy: self.referrer_policy,
            chain: &self.chain,
            depth: self.depth,
            path: &self.path,
        };
        self.stale |= frames.sync(&self.layout, &self.document, &owner, cx);
        self.frames = frames;
        if !self.stale {
            return false;
        }
        self.rebuild_paint();
        true
    }

    fn rebuild_paint(&mut self) {
        // Scrolled containers first (their content moves), then the sticky boxes, whose
        // scrollport is the frame's viewport at its own scroll offset.
        let scrolled = (!self.offsets.is_empty())
            .then(|| lode_layout::apply_scroll(&self.layout, &self.offsets));
        let tree = scrolled.as_ref().unwrap_or(&self.layout);
        let sticky = self.has_sticky.then(|| {
            let at = Point {
                x: 0.0,
                y: self.scroll_y,
            };
            lode_layout::apply_sticky(tree, at)
        });
        let tree = sticky.as_ref().unwrap_or(tree);
        (self.list, self.hits) = lode_paint::build_display_list_with_frames(
            tree,
            &self.images.backgrounds,
            &self.frames.paint_map(),
        );
        self.stale = false;
    }

    /// The element under the document point `(x, y)` of this frame (a nested frame's element
    /// when the point is inside one).
    fn hit_at(&self, x: f32, y: f32, depth: usize) -> Option<FrameHit> {
        let doc = &self.document;
        let region = self.hits.hit(x, y);
        let (mut node, mut local) = match &region {
            Some(r) => (Some(r.node), (r.point.x - r.rect.x, r.point.y - r.rect.y)),
            None => (None, (0.0, 0.0)),
        };
        let mut text = false;
        while let Some(n) = node {
            if doc.element(n).is_some() {
                break;
            }
            text = true;
            node = doc.node(n).parent();
        }
        let node = match node {
            Some(n) => n,
            None => {
                local = (0.0, 0.0);
                doc.document_element()?
            }
        };
        if let Some(inner) = self.frames.hit(node, local, depth + 1) {
            return Some(inner);
        }
        let el = doc.element(node)?;
        Some(FrameHit {
            url: self.url.clone(),
            depth,
            tag: el.name.clone(),
            id: el.id().map(str::to_owned),
            x: local.0,
            y: local.1,
            text,
            link: self.link_node(node).map(|(_, url)| url),
            scroll_y: self.scroll_y,
        })
    }

    /// The nearest `<a href>` from `node` up and its followable URL.
    fn link_node(&self, node: NodeId) -> Option<(NodeId, Url)> {
        let doc = &self.document;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(el) = doc.element(n)
                && el.name == "a"
                && let Some(href) = el.attr("href")
            {
                return lode_net::join_url(&self.base, href.trim())
                    .filter(|u| matches!(u.scheme(), "http" | "https" | "file"))
                    .map(|u| (n, u));
            }
            cur = doc.node(n).parent();
        }
        None
    }

    /// The element under the document point `(x, y)` of this frame (one of a nested frame when
    /// the point is inside one, with the iframes down to it pushed onto `path`).
    fn element_at(&self, x: f32, y: f32, path: &mut Vec<NodeId>) -> Option<NodeId> {
        let (node, local) = self.hit_node(x, y)?;
        if self.frames.inside(node, local)
            && let Some(inner) = self.frames.element_at(node, local, path)
        {
            return Some(inner);
        }
        Some(node)
    }

    /// The link under the document point `(x, y)` of this frame: that of a nested frame when the
    /// point is inside one (`path` already ends with this frame's iframe).
    fn link_at(&self, x: f32, y: f32, path: &mut Vec<NodeId>) -> Option<FrameLink> {
        let (node, local) = self.hit_node(x, y)?;
        if self.frames.inside(node, local) {
            return self.frames.link_at(node, local, path);
        }
        let (a, url) = self.link_node(node)?;
        self.link_of(path, a, url)
    }

    /// The link of the `<a href>` element `a` of this frame's document (see
    /// [`FrameSet::link_at`]); `path` already ends with this frame's iframe.
    fn link_of(&self, path: &[NodeId], a: NodeId, url: Url) -> Option<FrameLink> {
        let el = self.document.element(a)?;
        let href = el.attr("href").unwrap_or("").trim();
        Some(FrameLink {
            path: path.to_vec(),
            node: a,
            target: el
                .attr("target")
                .map(|t| t.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned()),
            referrer: referrer::navigation_referrer(
                &self.document,
                a,
                &self.origin_url,
                self.referrer_policy,
            )
            .map(|b| *b),
            fragment_only: href.starts_with('#'),
            url,
        })
    }

    /// Scrolls to the element a fragment names (the top for an empty, `top` or unknown one, as
    /// for the page; see the `fragment` module).
    fn scroll_to_fragment(&mut self, fragment: &str) {
        let y = crate::fragment::fragment_target(&self.document, &self.layout, fragment)
            .map_or(0.0, |(_, y)| y);
        let to = if y.is_finite() {
            y.clamp(0.0, self.max_scroll())
        } else {
            0.0
        };
        if to != self.scroll_y {
            self.scroll_y = to;
            self.rebuild_paint();
        }
    }

    /// The wheel at the document point `(x, y)`: a frame under the point first, then the
    /// scroll containers around the element under it (innermost first), then this frame
    /// (vertically). Returns the part of `(dx, dy)` nobody took.
    fn wheel_at(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> (f32, f32) {
        if !(dx.is_finite() && dy.is_finite()) {
            return (dx, dy);
        }
        let hit = self.hit_node(x, y);
        let mut rest = (dx, dy);
        let mut moved = false;
        if let Some((node, local)) = &hit {
            rest = self.frames.wheel(*node, *local, dx, dy);
            moved = rest != (dx, dy);
        }
        if rest != (0.0, 0.0)
            && let Some((node, _)) = &hit
        {
            let chain = self.container_chain(*node, false);
            let (rx, ry) = self.scroll_chain(&chain, rest.0, rest.1);
            moved |= (rx, ry) != rest;
            rest = (rx, ry);
        }
        if rest.1 != 0.0 {
            let max = self.max_scroll();
            let to = (self.scroll_y + rest.1).clamp(0.0, max);
            if to != self.scroll_y {
                self.scroll_y = to;
                moved = true;
                rest.1 = 0.0;
            }
        }
        if moved {
            self.stale = true;
            self.rebuild_paint();
        }
        rest
    }

    /// Scrolls, per axis, the first container of `chain` (innermost first) that is user
    /// scrollable on that axis and can move in the direction of the delta. Returns the part of
    /// `(dx, dy)` nobody took (a taken axis is 0).
    fn scroll_chain(&mut self, chain: &[NodeId], dx: f32, dy: f32) -> (f32, f32) {
        let (mut rest_x, mut rest_y) = (dx, dy);
        for &n in chain {
            let Some(c) = self.scrollers.get(&n).copied() else {
                continue;
            };
            let (ox, oy) = self.offset(n);
            let mut to = (ox, oy);
            if rest_x != 0.0 && c.user_x && scroll::moves(ox, c.max_x(), rest_x) {
                to.0 = ox + rest_x;
                rest_x = 0.0;
            }
            if rest_y != 0.0 && c.user_y && scroll::moves(oy, c.max_y(), rest_y) {
                to.1 = oy + rest_y;
                rest_y = 0.0;
            }
            if to != (ox, oy) {
                let to = c.clamp(to);
                if to == (0.0, 0.0) {
                    self.offsets.remove(&n);
                } else {
                    self.offsets.insert(n, to);
                }
            }
            if rest_x == 0.0 && rest_y == 0.0 {
                break;
            }
        }
        if (rest_x, rest_y) != (dx, dy) {
            self.stale = true;
        }
        (rest_x, rest_y)
    }

    /// The element under the document point and the point in its box, for nested frames.
    fn hit_node(&self, x: f32, y: f32) -> Option<(NodeId, (f32, f32))> {
        let r = self.hits.hit(x, y)?;
        let doc = &self.document;
        let mut node = Some(r.node);
        while let Some(n) = node {
            if doc.element(n).is_some() {
                return Some((n, (r.point.x - r.rect.x, r.point.y - r.rect.y)));
            }
            node = doc.node(n).parent();
        }
        None
    }
}

fn viewport_of(size: Size, dpr: f32) -> lode_css::Viewport {
    lode_css::Viewport {
        width: size.width,
        height: size.height,
        device_pixel_ratio: dpr,
    }
}
