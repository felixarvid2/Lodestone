//! `<iframe>`: nested documents in the same process (HTML §4.8.5, parts 1 to 3h).
//!
//! An `<iframe>` is a replaced box ([`lode_layout::ControlMark::Frame`], natural size 300 x 150
//! px, `width`/`height` attributes and CSS sizing as for `<img>`, UA border `2px inset`). Each
//! iframe that generated a box owns a *slot* holding its nested document, a [`FrameDoc`]: its own
//! DOM, author sheets, styles, layout and display list, a viewport equal to the iframe's content
//! box (so `@media` and viewport units use the frame size) and its own scroll offset on both
//! axes (`scroll_x` and `scroll_y`; a document wider than the frame scrolls horizontally).
//! The page's display list paints the frame's items clipped to the content box
//! ([`lode_paint::build_display_list_with_frames`]); a frame may hold frames.
//!
//! Where the document comes from, in this order:
//! - `srcdoc` (wins over `src`): parsed as HTML. Its document URL is `about:srcdoc`; relative URLs
//!   resolve against the parent's base URL, and its URL policy, CSP and Referrer Policy are the
//!   parent's (the `<meta>` ones are added).
//! - no `src`, an empty or unparsable `src`, or `about:blank`: an empty document.
//! - `data:` URLs, decoded by `lode_net::data_url` (`text/html`, or `text/plain` as `<pre>`).
//!   The document keeps its source fragment for Location and selector matching.
//! - `file:` URLs (only from a `file:` page, and only when [`crate::EngineConfig`] allows files).
//! - `http(s)` through the view's fetcher (redirects followed, the embedder's [`ResourcePolicy`]
//!   asked for every hop with [`lode_net::Destination::Frame`]).
//! - `blob:` URLs (see `load_blob`): the iframe's own `src` resolves when the frame is
//!   synchronised, in the store of the document that holds the iframe and for its origin. A
//!   link or form that navigates the frame to a `blob:` URL resolves it when the navigation
//!   starts, in the store of the document that started it (the page or a frame document) and
//!   under that document's `frame-src` (see [`BlobNav`]); that document is then the creator.
//!   The view itself never goes to `blob:`. The document takes the creator's
//!   origin (unless the sandbox makes it opaque), CSP, Referrer Policy, policy URL and base URL,
//!   as `srcdoc` does; its reported URL ([`FrameHit::url`], also its scripts' `location`) and its referrer source are the `blob:` URL, so its requests and
//!   navigations send no `Referer` (its loaders use a `net::NoReferrer` transport).
//!
//! Every `src` other than `blob:` goes through `lode_net::policy::check_request` (destination
//! `Frame`: schemes, bad ports, `file:` gating, mixed content); every `src` then through the
//! page's CSP `frame-src` (fallback `child-src`, then `default-src`, evaluated by the page's
//! wrapped resource policy together with the embedder's policy; `blob:` matches only an
//! explicit `blob:` scheme source). A blocked, failed (no fetcher, network error, an error status without a
//! body, a type that is not HTML or plain text, too large) or forbidden (`X-Frame-Options: DENY`, or
//! `SAMEORIGIN` from another origin) load leaves the frame empty: nothing is painted
//! inside its border (the page shows through, unlike `about:blank`, whose document has a white
//! canvas) and it has no frame hits; no error page is invented (that of the server is shown). The outcome is remembered per
//! iframe and source, so a rebuild of the display list never fetches again.
//!
//! Blocked frames are reported: a frame the URL policy, the CSP, the embedder's policy (on the
//! first URL or a redirect hop), `X-Frame-Options`, the recursion guard or a cap kept from
//! loading queues `ViewEvent::ResourceBlocked` with [`Destination::Frame`] and the requested
//! URL, once per URL and page (`srcdoc` and `about:blank` frames have no URL to report). A
//! network error, an error status or a wrong type raises no `ResourceBlocked`. An HTTP(S) load
//! (the `src`, or a link or form that navigates the frame) still completes the element's `load`
//! when blocked or failed.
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
//! shows). A page that goes away cancels its fetches. At the build, the frame's own
//! `<link rel=stylesheet>` sheets and `@import`s load on the embedder thread (`data:`, `file:`
//! and, in `LoadMode::Immediate` within the budget, `http(s)`); in `LoadMode::Deferred`, and for
//! an `http(s)` sheet the budget does not reach, they are fetched on the worker pool. Pending
//! frame sheets count in [`crate::View::pending_subresources`]. After the build a `<style>`, `<link>` or
//! `<base>` inserted, removed or changed, or a CSSOM change, makes the frame collect its author
//! sheets again at its next refresh, as the page does (see `FrameDoc::collect_sheets`), and an
//! `http(s)` sheet it does not have yet is always fetched on the worker pool (with the frame's
//! fetcher, policy and top-level URL): the frame collects its sheets again when the result
//! arrives (`FrameSet::apply_sheet`), and `View::stop` or a frame that goes away cancels it. So
//! an embedder in `LoadMode::Immediate` also gets those sheets only through `pump()`. A
//! changed `<base>` also re-resolves the frame's links and images.
//!
//! Navigation (part 2): a click on an `<a href>` inside a frame (see [`FrameLink`], and
//! `View::activate_frame_link` for the rules) navigates by its `target`: none, `_self` or an
//! unknown name the frame itself; `_parent` the frame that holds it, or the view when that is
//! the page; `_top` the view, through the same path as a click on the page's own link (delegate,
//! history, referrer); `_blank` (and Ctrl, Meta or a middle click) asks for a new view
//! (`OpenInNewViewRequested`); another name the first `<iframe name>` of the page in tree order,
//! frames inside a frame searched before its next sibling, and only frames of this page (an
//! unknown name is not a new window, as for links of the page). The same applies to a link of
//! the page itself whose `target` (or `<base target>`) names an iframe, and to a form
//! submission of the page whose `formtarget`, `target` or `<base target>` names one (a `POST`
//! with its body and `Origin`; see the `submit` module). A frame's links without a `target` use
//! its document's `<base target>`, and its forms submit by the same rules as its links (see
//! `View::frame_destination` and the `submit` module), with `allow-forms` in a sandbox. A sandboxed frame (see
//! `Sandbox`) may only navigate itself and its descendants, the view only with
//! `allow-top-navigation` or `allow-top-navigation-by-user-activation`, and a new view only with
//! `allow-popups` and `allow-popups-to-escape-sandbox` (a new view carries no sandbox flags);
//! a link that asks for anything else does nothing. A named target of a frame link is found
//! only among frames the link's document may navigate (HTML "familiar with"): the frame itself,
//! its ancestors and descendants, and frames whose document is same-origin with the link's;
//! a name that finds another frame does nothing. An ancestor frame (by `_parent` or by name;
//! the view keeps its own rules) is navigated only from a document same-origin with it (stricter
//! than Chrome, which also allows it when an ancestor of that frame is same-origin with the
//! source), so a cross-origin frame cannot replace the frame that embeds it. Navigating a frame sets its
//! source to the link's URL (fragment dropped) until the iframe's own `src`/`srcdoc` changes; the next
//! synchronisation loads it exactly like a first load (every check above, the caps, the
//! recursion guard; the referrer is the link's: its document's URL and `referrerpolicy`, none
//! for `rel=noreferrer`). The old document stays until the new one is ready; a blocked or
//! failed navigation leaves the frame empty (no error page). A link to the same URL reloads.
//! A link to a fragment of the document the frame shows (in `about:srcdoc`, `about:blank` and
//! `blob:` documents, any `#fragment` link) scrolls the frame, as the page does, without
//! loading. Frame navigations do not touch the view's history or URL and do not ask the
//! delegate: frame history is not supported (back and forward act on the page's entries
//! only). `data:` (except as the frame's own source), `about:` and `mailto:` links are not
//! followable, as for the page: nothing happens. A `javascript:` link runs its script in the
//! frame's own context, if it has one. A `blob:` link follows only into
//! a frame (see `blob:` above); one that would reach the view or a new view does nothing.
//!
//! Scrolling (part 3a): the frame's document has its own scroll containers (`overflow` other
//! than `visible` and `clip`), with the offsets of the `scroll` module kept in the frame, and
//! its `position: sticky` boxes move for the frame's own scroll offset, so painting and hit
//! testing see the same geometry. The wheel ([`crate::InputEvent::WheelAt`]) at a point inside a
//! frame scrolls the innermost frame under it, then the scroll containers around the element
//! under the point (innermost first, on both axes), then that frame itself (on both axes); the
//! part nobody takes continues with the page's containers and its vertical scroll. The frame's
//! own horizontal scroll has no page counterpart: the page itself scrolls vertically only.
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
//! A frame document that runs scripts gets the DOM events of that input (mouse, key, focus) in
//! its own context with coordinates in its viewport, and the page gets none of them (see the
//! `dom_events` module).
//!
//! Keyboard input (part 3c), with a frame's document focused by the pointer or by Tab: the
//! scroll keys act on the frame's user-scrollable containers around the focused element and
//! then on the frame's own scroll, clamped (ArrowUp / ArrowDown and ArrowLeft / ArrowRight by
//! [`crate::keyboard::LINE_PX`]; PageUp / PageDown / Space by 90% of the innermost
//! container's height, else of the frame viewport); what the relative keys do not take chains
//! to the page's scroll containers around the `<iframe>` and then the page's vertical scroll,
//! while Home and End never chain. Enter on the focused element's nearest followable `a[href]`
//! goes through the same rules as a click inside the frame ([`FrameLink`]; see
//! `View::activate_frame_link`).
//! Tab and Shift+Tab visit the page's and every frame's focusables in one sequence in document
//! tree order (a frame's at its `<iframe>`, nested frames before the next sibling), positive
//! `tabindex` values first (ascending across the page and its frames), then `0` and links; the
//! focus scrolls the element into view through the frame's containers and scroll, then each
//! enclosing frame's, and the page scrolls the outermost `<iframe>` into view (a documented
//! simplification: the page does not align the exact element inside a frame). Tab focus matches
//! `:focus-visible` in the frame and clears the focus of every other document.
//!
//! Scrollbars (parts 3d-1, 3d-2 and 3i): with [`crate::EngineConfig::show_scrollbars`] on, a
//! frame's document paints its own overlay scrollbars (the page's overlay geometry and rules). It
//! paints a viewport bar at the right edge of the frame's content box when the document is
//! taller than the frame and one at its bottom edge when the document is wider, with the root
//! element's `scrollbar-width` and `scrollbar-color` (a corner is left between the two bars),
//! and a bar per axis for each of the frame's scroll containers whose `overflow` is `scroll` or
//! that overflows with `auto`, with that container's `scrollbar-width`, `scrollbar-color`,
//! corner gap and transformed-box rule. They are the last items of the frame's display list, so
//! they paint above the frame's content (nested frames included) and inside the clip the page
//! paints the frame with; the viewport bars follow the frame's own `scroll_x` and `scroll_y`, a
//! container's bar its offset. A
//! press on a bar pages that track or starts a thumb drag on the frame's viewport or container
//! and never focuses, selects, activates or hovers what is under it; a drag keeps acting on the
//! bar when the pointer leaves the frame (the bar is stationary in the frame's viewport and the
//! drag tracks the pointer's movement there). Hit testing asks the page's bars first (they paint
//! above every frame's), then each frame's own bars from the outermost inward.
//! [`crate::View::scrollbars`] still reports the page's bars only.
//!
//! Web fonts (part 3f): a frame has its own `@font-face` loader (`fonts::PageFonts`, the page's
//! machinery): its author sheets' rules are declared, a face whose family the frame's styles use
//! is loaded through the frame's policy (its CSP in front of the embedder's, with the frame's URL
//! as the document), `data:` and `file:` ones at once and `http(s)` ones on the worker pool, and
//! the frame is laid out again when one arrives. Faces are registered in a context linked to the
//! page's (`FontContext::fork_linked`): the page's faces never reach the frame and the frame's
//! never reach the page or another frame. Pending faces count in
//! [`crate::View::pending_subresources`] (so `LoadFinished` waits) and `stop` gives them up.
//!
//! Images (part 3g): a frame's `<img>`, `srcset` and `background-image` go through the page's
//! image loader (`images::PageImages`) with the frame's CSP and embedder policy, referrer
//! policy and URL; `http(s)` ones are fetched on the pool (the top-level URL of the request is
//! the page's) and the frame is laid out again on arrival; results are routed to the frame that
//! asked by loader generation. Blocked images, fonts and stylesheets of frames are reported
//! with `ViewEvent::ResourceBlocked` in the page's form (the page's navigation, the resource
//! URL and its destination; no frame is named): a sheet once per URL and frame document,
//! whether the build checked it on the embedder thread or a worker did (see
//! [`FrameSet::take_blocked`]).
//!
//! `frame-ancestors` (part 3h): the response's header policies are checked against the real
//! origin of every embedding document ([`Owner::origins`], the page first; an opaque one, such
//! as a sandboxed document's, matches no source) with
//! `lode_net::Csp::allows_ancestors`; a frame that fails stays empty and is reported like any
//! blocked frame. A header `frame-ancestors` supersedes `X-Frame-Options`. Otherwise
//! `SAMEORIGIN` requires every ancestor to share the final response origin. `data:`, `file:` and
//! `srcdoc` frames have no response headers, so nothing is checked for them.
//!
//! Find (part 3e-2): the page's find searches a frame's document too (see the `find`
//! module): the frame keeps its own share of the matches (`FrameDoc::find`, a
//! [`crate::find::LocalFind`]) and paints it in its own display list, the page orders the
//! matches of the page and of every frame in tree order and counts them together, and a frame
//! that is styled and laid out makes the page search again (`FrameSet::sync` reports it), so a
//! frame's new document or a restyle of it never leaves stale matches.
//!
//! Scripts and `sandbox`: a frame document runs its scripts in a context of its own (the
//! `frame_script` module) with the origin and sandbox flags of [`FrameDoc`]. `sandbox` without
//! `allow-scripts` runs no script (the document is parsed with the scripting flag off, so its
//! `noscript` content renders); without `allow-same-origin` the document has an opaque origin.
//! Nested frames inherit the flags. The CSP `sandbox` directive is not honoured. A frame
//! document keeps its own sheet cache, which its scripts' CSSOM reads and edits (see the
//! `frame_script` module), and its image loader resolves `blob:` URLs in the frame's own store
//! (that of its script Fetch host). A restyle loads the images of `<img>` elements a script
//! inserted or changed.
//!
//! Not supported (documented, not hidden): `allow`, `loading`,
//! `<iframe>` content (fallback text) rendering, drag selection in frame text controls,
//! frame history (back and forward), `<area>` links, downloads from a frame's link, a
//! navigation to a URL's fragment after loading (the fragment is dropped).
//!
//! An `<iframe>` without a box (`display: none`, or inside such an element) has a document too,
//! as in browsers: it loads, runs its scripts and answers messages in a viewport of 0 x 0, and it
//! keeps the document when the page hides or shows it. It takes no focus, no Tab stop and no
//! find match. Frames with a box come first for the caps, and one with `loading=lazy` waits for
//! its box. The same holds for a frame of another site that the embedder runs in a process of its
//! own ([`crate::View::remote_frames`]).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use lode_css::{Edges, OverscrollBehavior, Stylesheet};
use lode_dom::{Document, FocusBy, NodeId, NodeMap, NodeSet};
use lode_layout::{ControlMark, LayoutTree, Point, Rect, ScrollContainer, ScrollFrame, Size};
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::sniff::{DocumentType, sniff_document};
use lode_net::{CancelToken, Csp, Destination, FetchRequest, Fetcher, ReferrerPolicy};
use lode_text::FontContext;
use url::Url;

use crate::net::{Place, ResourceDecision, ResourcePolicy, ResourceRequest, WakeHub, WorkerPool};
use crate::referrer::NavReferrer;
use crate::scrollbar::BarHit;
use crate::selection::{self, Selection};
use crate::{
    Encoding, Page, base_url, csp, details, fonts, images, referrer, refresh, scroll, stylesheets,
};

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
    pub outer_origins: Option<Vec<lode_net::Origin>>,
    /// Who led to the frame in such a wrapper, when it may know.
    pub outer_referrer: Option<Url>,
    pub fetcher: Option<Arc<dyn Fetcher>>,
    /// The embedder's resource policy, before any CSP.
    pub policy: Option<Arc<dyn ResourcePolicy>>,
    /// What a frame's image loader fetches with (the frame sets its own policy).
    pub image_net: images::ImageNet,
    /// What a frame's font loader fetches with (the frame sets its own policy).
    pub font_net: fonts::FontNet,
    /// What a frame's sheet loader fetches with on the worker pool (the frame sets its own
    /// fetcher, policy and top-level URL).
    pub sheet_net: stylesheets::SheetNet,
    pub allow_file: bool,
    pub max_document_bytes: u64,
    /// Device pixels per CSS px, for the media queries of frames.
    pub dpr: f32,
    /// The view's CSS environment variables (`env()`), for values and media queries.
    pub environment: lode_css::Environment,
    /// Where `http(s)` frames are fetched: the worker pool in `LoadMode::Deferred`, `None` for
    /// the embedder thread (`LoadMode::Immediate`, with the [`FETCH_BUDGET`]).
    pub net: Option<FrameNet>,
    /// Whether a frame's document paints its own overlay scrollbars (see the `scrollbar`
    /// module): the frame's viewport bar and its scroll containers' bars, which the pointer
    /// can page and drag.
    pub show_scrollbars: bool,
    /// What frame scripts fetch with; `None` when the engine runs no scripts (see the
    /// `frame_script` module).
    pub script: Option<crate::net::ScriptNet>,
    /// The view's window tree, when the page runs scripts (see the `windows` module).
    pub windows: Option<crate::windows::Tree>,
    /// The page's storage and cookies, when it runs scripts; see
    /// [`crate::storage::PageStorage::frame`] for which frames share them.
    pub storage: Option<Rc<crate::storage::PageStorage>>,
}

/// The `sandbox` attribute of an iframe, as far as this engine honours it (HTML, "parse a
/// sandboxing directive"): a sandboxed frame runs no script unless `allow-scripts` is given,
/// and gets an opaque origin unless `allow-same-origin` is given. The flags are read when the
/// frame's document is built and a nested frame inherits its parent's. Link navigations of a
/// sandboxed frame (see `View::activate_frame_link`) reach only the frame itself and its
/// descendants (the sandboxed navigation flag), the view only with `allow-top-navigation` or
/// `allow-top-navigation-by-user-activation` (a click is a user activation), and a new view only
/// with `allow-popups` and `allow-popups-to-escape-sandbox` (the view the embedder opens carries
/// no sandbox flags, so it would escape the sandbox). A sandboxed frame submits forms only with
/// `allow-forms` (HTML "sandboxed forms browsing context flag"); its submissions follow the link
/// rules for their target (see the `submit` module).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sandbox {
    /// A `sandbox` attribute applies (this frame's or an ancestor's).
    pub active: bool,
    /// Scripts may run (every sandbox on the way allows them).
    pub scripts: bool,
    /// The document keeps its origin (every sandbox on the way allows it).
    pub same_origin: bool,
    pub modals: bool,
    pub fullscreen_blocked: bool,
    /// A user-activated navigation may reach the view (every sandbox on the way allows it).
    pub top_navigation: bool,
    /// A navigation without user activation (a script's) may reach the view: plain
    /// `allow-top-navigation` (every sandbox on the way gives it).
    pub top_navigation_scripted: bool,
    /// A navigation may open a new view (every sandbox on the way allows it).
    pub popups: bool,
    /// A new view may drop the sandbox (every sandbox on the way allows it).
    pub popups_escape: bool,
    /// Forms may be submitted (every sandbox on the way allows it).
    pub forms: bool,
}

impl Sandbox {
    /// The flags for a frame of `el` whose owner runs under `self`.
    pub(crate) fn for_frame(self, el: &lode_dom::ElementData) -> Sandbox {
        let fullscreen_blocked = self.fullscreen_blocked || el.attr("allowfullscreen").is_none();
        let Some(attr) = el.attr("sandbox") else {
            return Self {
                fullscreen_blocked,
                ..self
            };
        };
        let has = |token: &str| {
            attr.split_ascii_whitespace()
                .any(|t| t.eq_ignore_ascii_case(token))
        };
        let (scripts, same_origin) = (has("allow-scripts"), has("allow-same-origin"));
        let top_navigation =
            has("allow-top-navigation") || has("allow-top-navigation-by-user-activation");
        let popups = has("allow-popups");
        let popups_escape = has("allow-popups-to-escape-sandbox");
        let scripted = has("allow-top-navigation");
        if self.active {
            Sandbox {
                fullscreen_blocked,
                active: true,
                scripts: self.scripts && scripts,
                same_origin: self.same_origin && same_origin,
                modals: self.modals && has("allow-modals"),
                top_navigation: self.top_navigation && top_navigation,
                top_navigation_scripted: self.top_navigation_scripted && scripted,
                popups: self.popups && popups,
                popups_escape: self.popups_escape && popups_escape,
                forms: self.forms && has("allow-forms"),
            }
        } else {
            Sandbox {
                fullscreen_blocked,
                active: true,
                scripts,
                same_origin,
                modals: has("allow-modals"),
                top_navigation,
                top_navigation_scripted: scripted,
                popups,
                popups_escape,
                forms: has("allow-forms"),
            }
        }
    }

    /// Whether a navigation without user activation (by script) may navigate the view.
    pub(crate) fn allows_scripted_top_navigation(self) -> bool {
        !self.active || self.top_navigation_scripted
    }

    /// Whether this document may submit forms.
    pub(crate) fn allows_forms(self) -> bool {
        !self.active || self.forms
    }

    pub(crate) fn allows_scripts(self) -> bool {
        !self.active || self.scripts
    }

    /// Whether a user-activated navigation of this document may navigate the view.
    pub(crate) fn allows_top_navigation(self) -> bool {
        !self.active || self.top_navigation
    }

    /// Whether this document may open a new view. A new view is never sandboxed, so a
    /// sandboxed document also needs `allow-popups-to-escape-sandbox`.
    pub(crate) fn allows_popups(self) -> bool {
        !self.active || (self.popups && self.popups_escape)
    }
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
    /// The owner document's origin: a frame that inherits it (`srcdoc`, `about:blank`) gets this
    /// value, never one recomputed from a URL (an opaque origin is only equal to itself).
    pub origin: &'a lode_net::Origin,
    /// The sandboxing flags the owner document runs under; its frames inherit them.
    pub sandbox: Sandbox,
    /// The URL that stands for the document in policy checks (the owner's URL, or the parent's
    /// for `about:blank` and `about:srcdoc`).
    pub origin_url: &'a Url,
    /// The owner's referrer source: its URL for `http(s)` documents, the parent's for
    /// `about:blank` and `about:srcdoc`, and the `blob:` URL of a `blob:` document (and of a
    /// `srcdoc` inside one), which sends no referrer.
    pub referrer_url: &'a Url,
    /// Relative `src` and `srcdoc` URLs resolve against this.
    pub base: &'a Url,
    /// The owner's CSP in force now (`csp::InForce`), which `about:blank`, `srcdoc` and `blob:`
    /// documents inherit.
    pub csp: &'a Csp,
    /// The embedder's policy behind the owner's CSP in force (its `frame-src` check).
    pub policy: Option<&'a Arc<dyn ResourcePolicy>>,
    pub referrer_policy: ReferrerPolicy,
    /// The URLs of the ancestors, the page first and the owner last (fragments removed).
    pub chain: &'a [Url],
    /// The real origins of the same ancestors (opaque for a sandbox without
    /// `allow-same-origin`, `data:` or a `load_html` page), for CSP and X-Frame-Options.
    pub origins: &'a [lode_net::Origin],
    /// 0 for the page, 1 for a frame of the page, ...
    pub depth: usize,
    /// The iframe elements from the page down to the owner: empty for the page; each element is
    /// in the document of the one before it.
    pub path: &'a [NodeId],
    /// The owner's window, when it has one (see the `windows` module).
    pub window: Option<lode_js::dom::windows::WindowId>,
    /// The owner document's own `blob:` URL store (`None` without scripting): the only store
    /// an `<iframe src=blob:>` of the owner resolves in, for [`Owner::origin`].
    pub blobs: Option<&'a lode_net::blob::SharedBlobStore>,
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
    /// Frame documents with a script context so far (see
    /// [`crate::frame_script::MAX_SCRIPTED_FRAMES`]).
    pub scripted: usize,
    /// The time of the style changes this synchronisation sees (the pump's `now`; `None`
    /// outside a pump): the transitions they start start then (see the `transitions` module).
    pub now: Option<Instant>,
    /// The frame documents restyled by this synchronisation.
    pub counts: RestyleCounts,
}

/// How many times frame documents were restyled, in full or incrementally (see
/// `DebugCounters::frame_restyles`).
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct RestyleCounts {
    pub full: u64,
    pub incremental: u64,
}

impl<'a> SyncCx<'a> {
    pub(crate) fn new(env: &'a FrameEnv, fonts: &'a Arc<FontContext>) -> SyncCx<'a> {
        SyncCx {
            env,
            fonts,
            count: 0,
            blocked: Vec::new(),
            deadline: Instant::now() + FETCH_BUDGET,
            scripted: 0,
            now: None,
            counts: RestyleCounts::default(),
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
    /// `about:blank` as the scripts of the document around it filled it.
    Written(crate::windows::Written),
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
    /// The encoding the bytes were decoded with: the environment encoding of the document's
    /// `<link>` and `<style>` `@import` sheets when nothing above it applies.
    encoding: Encoding,
    /// The `Content-Security-Policy` headers of the response.
    csp: Csp,
    referrer_policy: ReferrerPolicy,
    /// The `Referer` of the request: `document.referrer`.
    referrer: Option<Url>,
    /// The `Refresh` header of the response (see the `refresh` module).
    refresh: Option<String>,
    /// `window.name`, set when the document takes the frame.
    name: String,
}

/// Subresource URLs the resource policy blocked in frame documents, by destination (see
/// [`FrameSet::take_blocked`]).
#[derive(Default)]
pub(crate) struct BlockedUrls {
    pub images: Vec<Url>,
    pub fonts: Vec<Url>,
    pub sheets: Vec<Url>,
}

/// The last [`NodeId::alias`] handed to a scroll container or a nested frame of a frame's
/// document that is a scroll layer of its own (see [`FrameSet::set_layers`]); one counter for
/// every document, so that no two layers of a page share one.
static LAST_ALIAS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The nested documents of the iframes of one document, by iframe element.
#[derive(Default)]
pub(crate) struct FrameSet {
    slots: NodeMap<Slot>,
    /// A frame's document was styled and laid out since the last synchronisation.
    laid_out: bool,
    /// A frame document (at any depth) has running transitions or queued transition events, as
    /// of the last synchronisation or tick: only then does a pump tick the frames' transitions.
    animating: bool,
}

pub(crate) mod early;
mod layout_host;
pub(crate) mod remote;
pub(crate) mod shared;

pub(crate) use layout_host::{FrameLayout, LayoutEnv};
struct Slot {
    remote: Option<remote::Proxy>,
    /// What `doc` was loaded from and the serial of the navigation that asked for it (0: the
    /// attributes); `None` until the first load settles.
    loaded: Option<(Source, u64)>,
    /// `None`: the frame stays empty (blocked, failed, over a cap).
    doc: Option<Box<FrameDoc>>,
    /// The offset of the content box from the top-left of the border box (border + padding).
    inset: (f32, f32),
    /// The iframe has a box in the owner's layout.
    rendered: bool,
    /// The iframe's used colour scheme is dark.
    dark: bool,
    /// A link click navigated this frame: the source replaces the attributes' until they change.
    nav: Option<Nav>,
    /// The `src`/`srcdoc` of the iframe as the last synchronisation saw them.
    attr_seen: Option<Source>,
    /// A hash of the iframe's raw `src` and `srcdoc` at the last synchronisation (see
    /// [`attrs_hash`]): a frame whose iframe changed them is not ticked before it syncs.
    attrs_hash: u64,
    /// A load that has not settled yet (queued, or running on the worker pool). The document
    /// shown until it settles stays.
    pending: Option<Pending>,
    /// The worker's answer (fetch id and outcome), applied by the next synchronisation.
    arrived: Option<(u64, Outcome)>,
    /// Refreshes without a delay that the frame has made in a row.
    instant_refreshes: u32,
}

/// What an iframe shows (see [`lode_paint::FrameContent`]).
struct Shown<'a> {
    items: &'a [lode_paint::DisplayItem],
    background: lode_css::Color,
    scroll: (f32, f32),
    overlay: usize,
}

impl Shown<'_> {
    fn content(&self) -> lode_paint::FrameContent {
        lode_paint::FrameContent {
            items: self.items.to_vec(),
            background: self.background,
            scroll_x: self.scroll.0,
            scroll_y: self.scroll.1,
            overlay: self.overlay,
        }
    }

    /// Whether it is `content`.
    fn is(&self, content: &lode_paint::FrameContent) -> bool {
        self.items == content.items
            && self.background == content.background
            && self.scroll == (content.scroll_x, content.scroll_y)
            && self.overlay == content.overlay
    }
}

impl Slot {
    /// What it shows, `None` without a box or a document.
    fn shown(&self) -> Option<Shown<'_>> {
        if !self.rendered {
            return None;
        }
        if let Some(proxy) = &self.remote {
            return Some(Shown {
                items: &[],
                background: match proxy.black {
                    true => lode_css::Color::BLACK,
                    false => lode_css::Color::WHITE,
                },
                scroll: (0., 0.),
                overlay: 0,
            });
        }
        let d = self.doc.as_ref()?;
        Some(Shown {
            items: &d.list.items,
            background: d.canvas(self.dark),
            scroll: (d.scroll_x, d.scroll_y),
            overlay: d.overlay,
        })
    }

    /// Before sync, the owner may have detached this slot or pointed it elsewhere.
    fn current(&self, owner: &Document, node: NodeId) -> bool {
        owner
            .element(node)
            .filter(|_| connected(owner, node))
            .map(attrs_hash)
            == Some(self.attrs_hash)
    }

    fn new(inset: (f32, f32)) -> Slot {
        Slot {
            remote: None,
            loaded: None,
            doc: None,
            inset,
            rendered: true,
            dark: false,
            nav: None,
            attr_seen: None,
            attrs_hash: 0,
            pending: None,
            arrived: None,
            instant_refreshes: 0,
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
    /// A form submission's request: the submitting document and, for a `POST`, the body
    /// (taken when the load starts, so a later load of the frame is a `GET`).
    form: Option<FrameForm>,
    /// A navigation to a `blob:` URL: what the initiator's store and policy said (`None` for
    /// every other URL; a `blob:` navigation without it fails).
    blob: Option<BlobNav>,
}

/// A form submission that navigates a frame (see the `submit` module): what the request sends
/// and what the redirect hops are checked against.
#[derive(Clone, Debug)]
pub(crate) struct FrameForm {
    /// The `POST` body; `None` for a `GET` (and once the `POST` was sent).
    pub body: Option<crate::submit::Submission>,
    /// The submitting document's origin: the `Origin` header of a `POST` (`null` when opaque).
    pub origin: lode_net::Origin,
    /// The submitting document's CSP and URL: `form-action` is checked on every redirect hop.
    pub csp: Arc<Csp>,
    pub url: Url,
}

/// A navigation of a frame to a `blob:` URL by a link or form, settled when it started (see
/// [`BlobNav::start`]): the URL was resolved in the store of the document that started it.
pub(crate) enum BlobNav {
    /// The initiator's policy (`frame-src` with its fallbacks, or the embedder's) refused it.
    Blocked,
    /// Not in the initiator's store for its origin: revoked, of another document, forged.
    Failed,
    /// The blob, and the document that made it, whose policies the frame document takes.
    Doc(lode_net::blob::BlobEntry, Box<BlobCreator>),
}

/// What a `blob:` document a link or form navigated a frame to inherits from the document that
/// started the navigation (and created the blob), as `<iframe src=blob:>` does from its owner.
pub(crate) struct BlobCreator {
    pub origin: lode_net::Origin,
    /// The URL that stands for the creator in policy checks (see [`Owner::origin_url`]).
    pub origin_url: Url,
    pub base: Url,
    /// The creator's CSP in force when the navigation started.
    pub csp: Arc<Csp>,
    pub referrer_policy: ReferrerPolicy,
}

impl BlobNav {
    /// Resolves `url` for a navigation `creator` starts: its `policy` (the wrapped resource
    /// policy: CSP `frame-src` -> `child-src` -> `default-src`, `blob:` only by an explicit
    /// scheme source, and the embedder's) must allow it, then `blobs` (the creator's own
    /// store) must hold it for the creator's origin. The entry is taken now, so a later
    /// revocation does not undo the navigation.
    pub(crate) fn start(
        url: &Url,
        creator: BlobCreator,
        policy: Option<&Arc<dyn ResourcePolicy>>,
        blobs: Option<&lode_net::blob::SharedBlobStore>,
    ) -> BlobNav {
        if !policy_allows(policy, (&creator.origin_url, &creator.origin), url, false) {
            return BlobNav::Blocked;
        }
        match blobs.and_then(|store| store.lock().ok()?.resolve(url, &creator.origin)) {
            Some(entry) => BlobNav::Doc(entry, Box::new(creator)),
            None => BlobNav::Failed,
        }
    }

    fn creator(&self) -> Option<&BlobCreator> {
        match self {
            BlobNav::Doc(_, creator) => Some(creator),
            _ => None,
        }
    }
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
    /// It is for a process of its own to ask for.
    Remote(Box<remote::Start>),
    Doc(Box<Loaded>),
    /// A network error, an error status without a body, a type that is not a document, too large.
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
pub(crate) struct FrameDoc {
    /// The document URL as reported (`about:blank`, `about:srcdoc`, a `blob:` URL, or the
    /// response URL).
    url: Url,
    /// What stands for the document in policy checks and as the base fallback.
    origin_url: Url,
    /// The document's referrer source (see [`Owner::referrer_url`]): a `blob:` URL means its
    /// requests and navigations carry no `Referer` (its loaders use a [`crate::net::NoReferrer`]
    /// transport).
    referrer_url: Url,
    /// The transport of the document's own loaders (sheets after a CSSOM edit): the view's, or
    /// a [`crate::net::NoReferrer`] around it.
    fetcher: Option<Arc<dyn Fetcher>>,
    /// The document's origin: the response URL's, the owner's for `srcdoc`, `about:blank` and
    /// `blob:` (the owner created the blob: its store's recorded origin), and a new opaque
    /// origin for `data:` and for a sandbox without `allow-same-origin`.
    origin: lode_net::Origin,
    /// The sandboxing flags of the document (inherited by its frames).
    sandbox: Sandbox,
    /// See [`scrolls`].
    scrolls: bool,
    /// The document's scripts (see the `frame_script` module); `None` without scripting.
    script: Option<crate::frame_script::FrameScript>,
    /// The frame has reached the ordinary load notification, including pending resources.
    notified: bool,
    /// The declarative refresh that waits (see the `refresh` module).
    refresh: Option<refresh::Scheduled>,
    /// There was none yet, so what a script inserts can be one.
    accepts_refresh: bool,
    /// The parser of the scripted document has not come to the end.
    parsing: bool,
    /// A frame without a script context still owes its parent one iframe load event.
    unscripted_load: bool,
    /// Its `load` is no event for the document around it.
    quiet: bool,
    /// The document's place in the view's window tree (see the `windows` module); `None` when
    /// the page runs no scripts.
    window: Option<crate::windows::WindowHandle>,
    /// The document's own `blob:` URL store (that of its script Fetch host, kept here so that
    /// a synchronisation while its script runs still has it): its own `<iframe src=blob:>`
    /// resolve there. `None` without scripting.
    blobs: Option<lode_net::blob::SharedBlobStore>,
    /// The document base URL now (`<base href>`, see `base_url`): kept up to date when a script
    /// changes a `<base>`, as for the page.
    base: Url,
    /// The base URL without a `<base>` (the document URL, or the creator's base for `srcdoc`,
    /// `about:blank` and `blob:` documents at the build).
    fallback_base: Url,
    /// The document's CSP at its build: its inline styles and `form-action` follow it.
    csp: Arc<Csp>,
    /// The policy in force now (see `csp::InForce`): what `policy` checks and the frames the
    /// document creates inherit.
    in_force: csp::InForce,
    /// The embedder's policy behind the CSP in force (subresource loads, `frame-src`).
    policy: Option<Arc<dyn ResourcePolicy>>,
    referrer_policy: ReferrerPolicy,
    document: Document,
    /// The encoding the document's bytes were decoded with: the environment encoding of its
    /// `<link>` and `<style>` `@import` sheets when nothing above it applies.
    encoding: Encoding,
    author: Vec<Stylesheet>,
    /// The document's sheet cache (kept from the build), the base its links resolved against
    /// and its origin: what the frame's scripts may read of its `<link>` sheets (see the
    /// `frame_script` module). Never shared with the page or another frame.
    sheets: std::rc::Rc<std::cell::RefCell<crate::frame_script::FrameSheets>>,
    /// The generation of the sheet cache in `sheets` (fixed for its life): finds the frame a
    /// worker's sheet result belongs to without borrowing the cache.
    sheet_generation: u64,
    /// Sheet URLs the resource policy blocked (its CSP included) that the owner has not
    /// reported yet (see [`FrameSet::take_blocked`]).
    blocked_sheets: Vec<Url>,
    images: images::PageImages,
    /// The frame's own `@font-face` faces; its layout uses `fonts.ctx`.
    fonts: fonts::PageFonts,
    styles: lode_css::StyledDocument,
    /// The document's own CSS transitions (see the `transitions` module): they run with the
    /// page's pump and go away with the document (a navigation of the frame, its removal).
    transitions: lode_css::Transitions,
    layout: LayoutTree,
    layout_cache: lode_layout::LayoutCache,
    /// The viewport: the iframe's content box in CSS px, and the device pixel ratio.
    size: Size,
    dpr: f32,
    /// The CSS environment variables (`env()`) the styles were computed with (a change
    /// restyles the frame in full, as a resize does).
    environment: lode_css::Environment,
    /// The frame's own scroll offset in the frame's document px; clamped to
    /// `0..=max_scroll_x` / `0..=max_scroll` after every layout.
    scroll_x: f32,
    scroll_y: f32,
    /// Sticky or auto-skipped boxes: the display list and hit map are rebuilt from
    /// [`lode_layout::viewport_for_paint`] for the frame's own scroll offset.
    has_viewport_effects: bool,
    /// The scroll containers of `layout` by element (see the `scroll` module).
    scrollers: NodeMap<ScrollContainer>,
    /// The snap positions of the scroll containers and the frame viewport.
    snaps: crate::scroll::SnapData,
    /// The scroll containers in tree order (outer before inner), for their bars.
    scroll_order: Vec<NodeId>,
    /// The scroll offset of each scrolled container, in the frame's document px (never zero,
    /// never past its maximum), kept across relayouts and dropped with the document.
    offsets: NodeMap<(f32, f32)>,
    list: lode_paint::DisplayList,
    hits: lode_paint::HitMap,
    frames: FrameSet,
    chain: Vec<Url>,
    origins: Vec<lode_net::Origin>,
    depth: usize,
    /// The iframes from the page down to the one this document is in.
    path: Vec<NodeId>,
    /// The display list must be rebuilt (new size, scroll, pointer state or changed frames).
    stale: bool,
    /// The scroll containers painted unscrolled in scroll groups for a compositor, while the
    /// frame's document is a scroll layer of the page ([`FrameSet::set_layers`]), with the
    /// alias that names each in the page's list.
    layered: NodeMap<NodeId>,
    /// The page or the frame around paints this document in a scroll group of its own
    /// ([`FrameSet::set_layers`]): its sticky boxes are painted in sticky groups that move
    /// with that group's offset ([`lode_layout::viewport_for_compositor`]).
    as_layer: bool,
    /// An author sheet has a rule that mentions `:hover` or `:active`: only then is the
    /// pointer's position stored in the document (and restyles the frame).
    pointer_rules: bool,
    /// Either script can query the target or a sheet uses target state.
    tracks_target: bool,
    /// `:hover`, `:active` or focus changed, or an image or a font arrived: the next refresh
    /// styles and lays out the whole document again.
    restyle: bool,
    /// What the next refresh may restyle incrementally (see `lode_css::restyle`): the elements
    /// whose animated values a transition tick changed, and what the document's scripts
    /// changed.
    dirty: crate::dirty::DirtySet,
    /// Whether this frame's document shows its own overlay scrollbars (the view's
    /// `EngineConfig::show_scrollbars` at the build).
    show_scrollbars: bool,
    /// The frame's bars, in the frame's document coordinates; their items are the last items
    /// of `list`, so they paint above the frame's content.
    bars: Vec<crate::scrollbar::Bar>,
    /// How many of the last items of `list` paint the frame's viewport bars
    /// ([`lode_paint::FrameContent::overlay`]).
    overlay: usize,
    /// The text selection of the frame's document (see the `selection` module); only one
    /// document of the page and its frames has one.
    selection: Option<Selection>,
    /// Some fragment of `layout` carries a selection mark that must be cleared.
    selection_marked: bool,
    field_marked: Option<NodeId>,
    /// The hovered option row of a list-box in the frame's document, and the row whose
    /// fragments carry its hover highlight.
    hover_option: Option<NodeId>,
    hover_option_marked: Option<NodeId>,
    reveal_field: bool,
    /// The preferred x of consecutive ArrowUp / ArrowDown moves in a `textarea` (see `forms`).
    vertical_goal: Option<crate::forms::VerticalGoal>,
    /// The frame's share of the page's find (see the `find` module): its matches and the
    /// active one.
    find: Option<crate::find::LocalFind>,
    /// Some fragment of `layout` carries a find mark that must be cleared.
    find_marked: bool,
    /// The document was styled and laid out since the last synchronisation, so the page must
    /// search its text again (see [`FrameSet::sync`]).
    laid_out: bool,
    /// The display list was built since the frame's observers last looked at the layout.
    unsampled: bool,
    /// Restyles that the script's layout queries asked for, not yet in `SyncCx::counts`.
    counted: RestyleCounts,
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
    /// The point in the innermost frame's viewport: CSS px from the top-left of its content
    /// box, the frame's own scroll not added (`clientX` / `clientY` of a mouse event there).
    pub client: (f32, f32),
}

/// A point inside a frame, see [`crate::HitTestResult::frame`]: the element under it in the
/// innermost frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameHit {
    /// The URL of that frame's document: `about:blank`, `about:srcdoc`, a `blob:` URL or the
    /// response URL.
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
    /// link the engine follows (`http`, `https`, `file`, and `blob:`, which only navigates a
    /// frame). Clicking it navigates a frame or the view by its `target` (see the module
    /// documentation).
    pub link: Option<Url>,
    /// The frame's vertical scroll offset in CSS px.
    pub scroll_y: f32,
    /// The frame's horizontal scroll offset in CSS px.
    pub scroll_x: f32,
}

/// One element Tab visits: the iframes from the page down to its document (empty for the
/// page itself), the element, and its rect in that document (unscrolled layout coordinates).
#[derive(Clone, Debug)]
pub(crate) struct TabStop {
    pub(crate) path: Vec<NodeId>,
    pub(crate) node: NodeId,
    pub(crate) rect: Rect,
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

    /// The `<iframe>` elements of the document that have a box.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.slots
            .iter()
            .filter(|(_, slot)| slot.rendered)
            .map(|(&node, _)| node)
    }

    /// Whether a wheel over the iframe `node` could stop in its document
    /// ([`FrameDoc::may_take_wheels`]); a frame in another process may.
    fn may_take_wheels(&self, node: NodeId) -> bool {
        self.slots.get(&node).is_some_and(|slot| {
            slot.remote.is_some() || slot.doc.as_ref().is_some_and(|d| d.may_take_wheels())
        })
    }

    /// Whether a wheel over the iframe `node` is for its document first: one
    /// [`may_take_wheels`](Self::may_take_wheels) is right about, or with a script listener
    /// that may cancel it.
    pub(crate) fn may_keep_wheels(&self, node: NodeId) -> bool {
        self.may_take_wheels(node)
            || self
                .slots
                .get(&node)
                .and_then(|slot| slot.doc.as_ref())
                .is_some_and(|d| {
                    d.script
                        .as_ref()
                        .is_some_and(|s| s.blocks_wheel(&d.document))
                        || d.frames.nodes().any(|f| d.frames.may_keep_wheels(f))
                })
    }

    /// Whether the element with the focus, in a frame's document, is one that cannot keep it
    /// (see [`crate::keyboard::keeps_focus`]).
    pub(crate) fn hides_focus(&self) -> bool {
        self.slots
            .values()
            .filter_map(|slot| slot.doc.as_ref())
            .any(|f| match f.document.focus() {
                Some(n) => {
                    !f.restyle
                        && f.dirty.is_clean()
                        && !crate::keyboard::keeps_focus(&f.document, &f.styles, n)
                }
                None => f.frames.hides_focus(),
            })
    }

    /// The focused element of a frame's document (the innermost has it) and the iframes from
    /// the page down to that document.
    pub(crate) fn focused_position(&self) -> Option<(Vec<NodeId>, NodeId)> {
        for slot in self.slots.values() {
            let Some(frame) = slot.doc.as_ref() else {
                continue;
            };
            if let Some(node) = frame.document.focus() {
                return Some((frame.path.clone(), node));
            }
            if let Some(found) = frame.frames.focused_position() {
                return Some(found);
            }
        }
        None
    }

    /// The link the focused element of a frame's document would follow on Enter (see
    /// [`FrameSet::link_at`]); `None` when the page has focus, a frame has none, or the
    /// focus is not in a followable link.
    pub(crate) fn focused_link(&self) -> Option<FrameLink> {
        for slot in self.slots.values() {
            let Some(frame) = slot.doc.as_ref() else {
                continue;
            };
            if frame.document.focus().is_some() {
                return frame.focused_link();
            }
            if let Some(link) = frame.frames.focused_link() {
                return Some(link);
            }
        }
        None
    }

    /// Route the default key action to the same viewport as keydown. A press on
    /// the background focuses the document without focusing an element.
    pub(crate) fn key_page_px(&self, path: &[NodeId]) -> Option<f32> {
        let frame = self.frame_at(path)?;
        Some(frame.key_page_px(&frame.key_scroll_chain()))
    }

    pub(crate) fn key_scroll_by(&mut self, path: &[NodeId], dy: f32) -> Option<(f32, bool)> {
        let frame = self.frame_mut(path)?;
        Some(frame.key_scroll_by(&frame.key_scroll_chain(), dy))
    }

    pub(crate) fn key_scroll_by_x(&mut self, path: &[NodeId], dx: f32) -> Option<(f32, bool)> {
        let frame = self.frame_mut(path)?;
        Some(frame.key_scroll_by_x(&frame.key_scroll_chain_x(), dx))
    }

    pub(crate) fn key_scroll_edge(&mut self, path: &[NodeId], end: bool) -> Option<bool> {
        let frame = self.frame_mut(path)?;
        Some(frame.key_scroll_edge(&frame.key_scroll_chain(), end))
    }

    /// Synchronous native control edit. Never hold the document over script dispatch.
    pub(crate) fn edit_control(
        &mut self,
        path: &[NodeId],
        edit: impl FnOnce(&mut Document) -> bool,
    ) -> bool {
        let Some(frame) = self.frame_mut(path) else {
            return false;
        };
        let changed = edit(&mut frame.document);
        // Scripted documents already feed their mutations into the incremental
        // restyle. Caret and selection changes alone only require paint.
        frame.restyle |= changed && frame.script.is_none();
        frame.stale |= changed;
        frame.reveal_field |= changed;
        changed
    }

    /// The frame document at `path` (the iframes from the page down).
    /// The scroll layer the scroll keys move on a compositor with the frame document at `path`
    /// focused (an element of it, or the document a press focused), and the CSS px of
    /// PageDown there ([`FrameDoc::compositor_key_box`]). `own` is the scroll layer node of the
    /// frame at `path[0]` (`None`: it is no scroll layer, and neither is anything in it).
    pub(crate) fn compositor_key_box(
        &self,
        path: &[NodeId],
        own: Option<NodeId>,
    ) -> Option<(NodeId, f32)> {
        let (first, rest) = path.split_first()?;
        let doc = self.slots.get(first)?.doc.as_deref()?;
        let own = own?;
        match rest.first() {
            None => doc.compositor_key_box(own),
            Some(inner) => doc
                .frames
                .compositor_key_box(rest, doc.layered.get(inner).copied()),
        }
    }

    pub(crate) fn frame_at(&self, path: &[NodeId]) -> Option<&FrameDoc> {
        let (first, rest) = path.split_first()?;
        let slot = self.slots.get(first)?;
        if rest.is_empty() {
            slot.doc.as_deref()
        } else {
            slot.doc.as_ref()?.frames.frame_at(rest)
        }
    }

    /// What the frame document at `path` says about a navigation it starts to the `blob:` URL
    /// `url` (see [`BlobNav::start`]); `None` when the frame went away.
    pub(crate) fn blob_navigation(&mut self, path: &[NodeId], url: &Url) -> Option<BlobNav> {
        Some(self.frame_mut(path)?.blob_navigation(url))
    }

    /// [`FrameSet::frame_at`], mutably.
    fn frame_mut(&mut self, path: &[NodeId]) -> Option<&mut FrameDoc> {
        let (first, rest) = path.split_first()?;
        let slot = self.slots.get_mut(first)?;
        if rest.is_empty() {
            slot.doc.as_deref_mut()
        } else {
            slot.doc.as_mut()?.frames.frame_mut(rest)
        }
    }

    /// Sets (or clears) the preferred x of consecutive vertical caret moves in a frame
    /// textarea.
    pub(crate) fn set_vertical_goal(
        &mut self,
        path: &[NodeId],
        goal: Option<crate::forms::VerticalGoal>,
    ) {
        if let Some(frame) = self.frame_mut(path) {
            frame.vertical_goal = goal;
        }
    }

    /// Makes `sel` the selection of the frame at `path` and clears the selection of every
    /// other document (a collapsed selection counts as none). Returns whether a frame changed.
    pub(crate) fn set_selection(&mut self, path: &[NodeId], sel: Option<Selection>) -> bool {
        let mut changed = false;
        for (iframe, slot) in self.slots.iter_mut() {
            let Some(frame) = slot.doc.as_mut() else {
                continue;
            };
            match path.split_first() {
                Some((first, rest)) if first == iframe && rest.is_empty() => {
                    changed |= frame.set_selection(sel);
                    changed |= frame.frames.clear_selection();
                }
                Some((first, rest)) if first == iframe => {
                    changed |= frame.set_selection(None);
                    changed |= frame.frames.set_selection(rest, sel);
                }
                _ => {
                    changed |= frame.set_selection(None);
                    changed |= frame.frames.clear_selection();
                }
            }
        }
        changed
    }

    /// Clears the selection of every frame's document. Returns whether any changed.
    pub(crate) fn clear_selection(&mut self) -> bool {
        self.set_selection(&[], None)
    }

    /// Makes each frame's share of the find the one in `found` (by the frame's path) and clears
    /// the find of every other frame's document. Returns whether a frame's find changed.
    pub(crate) fn set_finds(&mut self, found: &[(Vec<NodeId>, crate::find::LocalFind)]) -> bool {
        let mut changed = false;
        for slot in self.slots.values_mut() {
            let Some(frame) = slot.doc.as_mut() else {
                continue;
            };
            let local = found
                .iter()
                .find(|(path, _)| *path == frame.path)
                .map(|(_, local)| local.clone());
            changed |= frame.set_find(local);
            changed |= frame.frames.set_finds(found);
        }
        changed
    }

    /// Makes the match `(path, index)` the active one of its document's find and deactivates
    /// every other match. Returns whether a frame's find changed.
    pub(crate) fn set_find_active(&mut self, active: Option<&(Vec<NodeId>, usize)>) -> bool {
        let mut changed = false;
        for slot in self.slots.values_mut() {
            let Some(frame) = slot.doc.as_mut() else {
                continue;
            };
            let index = active
                .filter(|(path, _)| *path == frame.path)
                .map(|(_, index)| *index);
            changed |= frame.set_find_active(index);
            changed |= frame.frames.set_find_active(active);
        }
        changed
    }

    /// The iframes of `doc` with a box that show a document, in document order: the `<iframe>`'s place in
    /// the document, the element and its document.
    pub(crate) fn frame_docs<'a>(&'a self, doc: &Document) -> Vec<(usize, NodeId, &'a FrameDoc)> {
        let mut out = Vec::new();
        for (i, n) in doc.descendants(doc.root()).enumerate() {
            if let Some(slot) = self.slots.get(&n)
                && slot.rendered
                && let Some(frame) = slot.doc.as_deref()
            {
                out.push((i, n, frame));
            }
        }
        out
    }

    /// The y in the page's document px of `y`, a y in the unscrolled layout of the frame at
    /// `path`; `outer` is the border box of the outermost `<iframe>` in the page's document.
    /// Each frame's own scroll is taken into account, the page's own and its scroll containers'
    /// are not (see the `find` module). `None` when a frame is gone.
    pub(crate) fn page_y(&self, path: &[NodeId], outer: Rect, y: f32) -> Option<f32> {
        let mut origin = 0.0;
        let mut rect_y = outer.y;
        let mut rest = path;
        let mut frames = self;
        loop {
            let (first, tail) = rest.split_first()?;
            let slot = frames.slots.get(first)?;
            let frame = slot.doc.as_ref()?;
            let content_y = origin + rect_y + slot.inset.1;
            let doc_y = content_y - frame.scroll_y;
            if tail.is_empty() {
                return Some(doc_y + y);
            }
            let inner = frame.element_rect(tail[0])?;
            origin = doc_y;
            rect_y = inner.y;
            rest = tail;
            frames = &frame.frames;
        }
    }

    /// Whether some frame's document has a selection (not collapsed).
    pub(crate) fn has_selection(&self) -> bool {
        self.selection_path().is_some()
    }

    /// The iframes from the page down to a frame whose document has a selection or a
    /// collapsed selection (the one a press left there).
    pub(crate) fn selection_target_path(&self) -> Option<Vec<NodeId>> {
        for (iframe, slot) in &self.slots {
            let Some(frame) = slot.doc.as_ref() else {
                continue;
            };
            if frame.selection.is_some() {
                return Some(vec![*iframe]);
            }
            if let Some(mut path) = frame.frames.selection_target_path() {
                let mut full = vec![*iframe];
                full.append(&mut path);
                return Some(full);
            }
        }
        None
    }

    /// The iframes from the page down to the frame whose document has a selection.
    pub(crate) fn selection_path(&self) -> Option<Vec<NodeId>> {
        for (iframe, slot) in &self.slots {
            let Some(frame) = slot.doc.as_ref() else {
                continue;
            };
            if frame.selection.is_some_and(|s| !s.is_collapsed()) {
                return Some(vec![*iframe]);
            }
            if let Some(mut path) = frame.frames.selection_path() {
                let mut full = vec![*iframe];
                full.append(&mut path);
                return Some(full);
            }
        }
        None
    }

    /// The selection of the frame at `path` (not necessarily not collapsed).
    pub(crate) fn selection_at_path(&self, path: &[NodeId]) -> Option<Selection> {
        self.frame_at(path).and_then(|frame| frame.selection)
    }

    /// The selected text of the frame at `path` (see [`FrameDoc::selection_text`]).
    pub(crate) fn selection_text_at(&self, path: &[NodeId]) -> Option<String> {
        self.frame_at(path).map(FrameDoc::selection_text)
    }

    /// All selectable text of the frame at `path`, as a selection.
    pub(crate) fn select_all_range(&self, path: &[NodeId]) -> Option<Selection> {
        self.frame_at(path).and_then(FrameDoc::select_all_range)
    }

    /// What a pointer at `local` (relative to the border box of the outer iframe `node`)
    /// selects in the innermost frame under it: the iframes down to that frame and the
    /// selection (see [`selection::pick_selection`]).
    pub(crate) fn selection_pick(
        &self,
        node: NodeId,
        local: (f32, f32),
        aim: selection::Aim,
        clicks: u32,
    ) -> Option<(Vec<NodeId>, Selection)> {
        if !self.inside(node, local) {
            return None;
        }
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        let (px, py) = (x + frame.scroll_x, y + frame.scroll_y);
        if let Some((under, under_local)) = frame.hit_node(px, py)
            && frame.frames.inside(under, under_local)
            && let Some((path, sel)) = frame.frames.selection_pick(under, under_local, aim, clicks)
        {
            let mut full = vec![node];
            full.extend(path);
            return Some((full, sel));
        }
        frame
            .pick_selection(px, py, aim, clicks)
            .map(|sel| (vec![node], sel))
    }

    /// What a pointer at `local` of the frame at `path` (in that frame's document px, as
    /// [`FrameSet::point_in_frame`] gives it) selects in that frame alone.
    pub(crate) fn pick_selection_at(
        &self,
        path: &[NodeId],
        local: (f32, f32),
        aim: selection::Aim,
        clicks: u32,
    ) -> Option<Selection> {
        self.frame_at(path)
            .and_then(|frame| frame.pick_selection(local.0, local.1, aim, clicks))
    }

    /// The point `local` of the innermost frame at `path` (relative to the border box of the
    /// outer iframe), in that frame's document px (as [`FrameDoc::pick_selection`] takes it);
    /// `None` when the point leaves the frame.
    pub(crate) fn point_in_frame(&self, path: &[NodeId], local: (f32, f32)) -> Option<(f32, f32)> {
        let (first, rest) = path.split_first()?;
        let slot = self.slots.get(first)?;
        let frame = slot.doc.as_ref()?;
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        if x < 0.0 || y < 0.0 || x >= frame.size.width || y >= frame.size.height {
            return None;
        }
        let (px, py) = (x + frame.scroll_x, y + frame.scroll_y);
        if rest.is_empty() {
            return Some((px, py));
        }
        let (node, node_local) = frame.hit_node(px, py)?;
        if node != rest[0] {
            return None;
        }
        frame.frames.point_in_frame(rest, node_local)
    }

    /// The content box of the text control `node` of the frame at `path`, in that frame's
    /// viewport coordinates.
    pub(crate) fn field_content_rect(&self, path: &[NodeId], node: NodeId) -> Option<Rect> {
        self.frame_at(path)?.field_content_rect_vp(node)
    }

    /// The char offsets of the viewport point `(x, y)` of the frame at `path`, clamped to the
    /// content box of its text control `node`.
    pub(crate) fn field_point_clamped(
        &self,
        path: &[NodeId],
        node: NodeId,
        point: (f32, f32),
    ) -> Option<(usize, usize)> {
        self.frame_at(path)?.field_point_clamped(node, point)
    }

    /// Scrolls the text control `node` of the frame at `path` by `(dx, dy)`, clamped.
    pub(crate) fn scroll_field_by(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        dx: f32,
        dy: f32,
    ) -> bool {
        self.frame_mut(path)
            .is_some_and(|f| f.scroll_field_by(node, dx, dy))
    }

    /// Sets the caret of the text control `node` of the frame at `path` (see
    /// [`FrameDoc::set_field_caret`]).
    pub(crate) fn set_field_caret(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        caret: usize,
        reveal: bool,
    ) -> bool {
        self.frame_mut(path)
            .is_some_and(|f| f.set_field_caret(node, caret, reveal))
    }

    /// The selected text of the innermost frame under `local` when the point is on it.
    pub(crate) fn selection_text_under(&self, node: NodeId, local: (f32, f32)) -> Option<String> {
        if !self.inside(node, local) {
            return None;
        }
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        let (px, py) = (x + frame.scroll_x, y + frame.scroll_y);
        if let Some((under, under_local)) = frame.hit_node(px, py)
            && frame.frames.inside(under, under_local)
        {
            return frame.frames.selection_text_under(under, under_local);
        }
        frame
            .selection_contains(px, py)
            .then(|| frame.selection_text())
    }

    /// The content box of the iframe `node` within its border box `rect` (edges inset by the
    /// border and padding, the size of its frame document).
    pub(crate) fn content_rect(&self, node: NodeId, rect: Rect) -> Rect {
        let Some(slot) = self.slots.get(&node) else {
            return rect;
        };
        let Some(frame) = slot.doc.as_ref() else {
            return rect;
        };
        Rect {
            x: rect.x + slot.inset.0,
            y: rect.y + slot.inset.1,
            width: frame.size.width,
            height: frame.size.height,
        }
    }

    /// Brings the element `node` of the frame at `path` into view: first the frame's own
    /// containers and scroll, then each enclosing frame's (for its nested `<iframe>`). Returns
    /// whether the frame at `path` exists.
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
            frame.reveal_stop(node, rect);
            return true;
        }
        if !frame.frames.reveal(rest, node, rect) {
            return false;
        }
        // The nested `<iframe>` (inside this frame) moves with this frame's own scroll.
        let nested = rest[0];
        let Some(inner) = frame.element_rect(nested) else {
            return true;
        };
        let inner = frame.frames.content_rect(nested, inner);
        frame.reveal_stop(nested, inner);
        true
    }

    /// Brings the frames in line with `doc` and `layout`: creates the documents of new iframes
    /// (those without a box too, see [`unrendered`]), drops those of iframes that are gone or
    /// changed their source, resizes frames whose content box
    /// changed and rebuilds their display lists where needed. Returns whether any frame's
    /// display list changed (the owner must repaint).
    pub(crate) fn sync(
        &mut self,
        layout: &LayoutTree,
        doc: &Document,
        owner: &Owner<'_>,
        cx: &mut SyncCx<'_>,
    ) -> bool {
        if let (Some(tree), Some(window)) = (&cx.env.windows, owner.window) {
            crate::windows::WindowTree::keep_frames(tree, window, |n| {
                doc.contains(n) && connected(doc, n)
            });
            let name = |n| doc.element(n).and_then(|el| el.attr("name")).unwrap_or("");
            let named = iframes(doc).filter(|&n| !in_shadow_tree(doc, n));
            let named = named.map(|n| (n, name(n).into())).collect();
            crate::windows::WindowTree::note_frames(tree, window, named);
        }
        // The size of the content box and its offset in the border box (`None` without a box).
        type Wanted = (NodeId, Size, Option<(f32, f32)>, bool);
        let mut wanted: Vec<Wanted> = Vec::new();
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
                    Some((d.content.x - border.x, d.content.y - border.y)),
                    b.style.color_scheme.uses_dark(),
                ));
            }
        });
        let boxes: NodeSet = wanted.iter().map(|w| w.0).collect();
        for node in unrendered(doc, &boxes) {
            let lazy = |el: &lode_dom::ElementData| {
                el.attr("loading")
                    .is_some_and(|v| v.eq_ignore_ascii_case("lazy"))
            };
            if self.slots.contains_key(&node) || !doc.element(node).is_some_and(lazy) {
                wanted.push((node, Size::default(), None, false));
            }
        }
        let before = self.slots.len();
        let mut changed = false;
        self.laid_out = false;
        if wanted.is_empty() {
            self.slots.clear();
            self.animating = false;
            self.laid_out = before > 0;
            return before > 0;
        }
        let keep: NodeSet = wanted.iter().map(|w| w.0).collect();
        self.slots.retain(|n, _| keep.contains(n));
        // A frame that went away takes its matches with it (the page searches again).
        self.laid_out |= self.slots.len() != before;
        changed |= self.slots.len() != before;
        for (node, size, inset, dark) in wanted {
            let Some(el) = doc.element(node) else {
                self.slots.remove(&node);
                continue;
            };
            cx.count += 1;
            let over_cap = cx.count > MAX_FRAMES_PER_PAGE || owner.depth >= MAX_FRAME_DEPTH;
            let slot = self.slots.entry(node).or_insert_with(|| {
                changed = true;
                Slot::new((0.0, 0.0))
            });
            slot.inset = inset.unwrap_or_default();
            slot.dark = dark;
            if std::mem::replace(&mut slot.rendered, inset.is_some()) != inset.is_some() {
                changed = true;
                self.laid_out = true;
                if inset.is_none()
                    && let Some(frame) = slot.doc.as_mut()
                {
                    frame.leave();
                }
            }
            if over_cap {
                // A frame past a cap stays empty; it is reported once.
                if slot.remote.take().is_some() {
                    slot.loaded = None;
                }
                if slot.loaded.is_none() {
                    if let Source::Url(url) = source_of(el, owner, cx.env.max_document_bytes) {
                        cx.blocked.push(without_fragment(&url));
                    }
                    slot.loaded = Some((Source::Blank, 0));
                    changed = true;
                }
                continue;
            }
            let mut attr = source_of(el, owner, cx.env.max_document_bytes);
            if attr == Source::Blank
                && let (Some(tree), Some(window)) = (&cx.env.windows, owner.window)
                && let Some(written) = tree.borrow().written(window, node)
            {
                attr = Source::Written(written);
            }
            if slot.attr_seen.as_ref().is_some_and(|seen| *seen != attr) {
                // The iframe's own `src` or `srcdoc` changed: it wins over an earlier click.
                slot.nav = None;
            }
            slot.attr_seen = Some(attr.clone());
            slot.attrs_hash = attrs_hash(el);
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
            if slot
                .remote
                .as_ref()
                .is_some_and(|p| p.sandbox.as_deref() != el.attr("sandbox"))
            {
                slot.loaded = None;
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
                    let step = load(el, &desired, slot.nav.as_ref(), owner, &path, cx);
                    if !matches!(step, Step::Wait)
                        && let Some(form) = slot.nav.as_mut().and_then(|n| n.form.as_mut())
                    {
                        // The body is sent once: never stored for a reload.
                        form.body = None;
                    }
                    match step {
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
                // The iframe shows another document (or none): the page searches its text
                // again (see the `find` module).
                self.laid_out = true;
                slot.remote = None;
                slot.doc = match o {
                    Outcome::Remote(start) => {
                        slot.remote = Some(remote::Proxy::new(*start, owner, node, el, cx));
                        None
                    }
                    Outcome::Doc(mut loaded) => {
                        // `window.name` stays through navigations within one origin.
                        loaded.name = (slot.doc.as_ref())
                            .filter(|old| {
                                !old.origin.is_opaque()
                                    && old.origin.same_origin(&lode_net::Origin::of(&loaded.url))
                            })
                            .and_then(|old| Some(old.script.as_ref()?.window_name()))
                            .filter(|name| !name.is_empty())
                            .or_else(|| el.attr("name").map(str::to_owned))
                            .unwrap_or_default();
                        let sandbox = owner.sandbox.for_frame(el);
                        // A `blob:` document a link or form navigated to inherits from the
                        // document that started the navigation; the rest is the owner's.
                        let creator = slot
                            .nav
                            .as_ref()
                            .and_then(|n| n.blob.as_ref())
                            .and_then(BlobNav::creator)
                            .filter(|_| matches!(&desired, Source::Url(u) if u.scheme() == "blob"));
                        let inherited;
                        let from = match creator {
                            Some(c) => {
                                inherited = Owner {
                                    origin: &c.origin,
                                    origin_url: &c.origin_url,
                                    base: &c.base,
                                    csp: &c.csp,
                                    referrer_policy: c.referrer_policy,
                                    ..*owner
                                };
                                &inherited
                            }
                            None => owner,
                        };
                        // A script that writes into a blank frame that has had its `load`
                        // event makes no other, unless it opens the document.
                        let quiet = match (&slot.loaded, &desired) {
                            (Some((Source::Blank, _)), Source::Written(w)) => w.opened == 0,
                            (Some((Source::Written(a), _)), Source::Written(b)) => {
                                a.opened == b.opened
                            }
                            _ => false,
                        } && slot.doc.as_ref().is_none_or(|d| d.notified);
                        let mut frame =
                            FrameDoc::build(&desired, *loaded, from, (path, sandbox), size, cx);
                        frame.quiet = quiet;
                        Some(Box::new(frame))
                    }
                    Outcome::Blocked | Outcome::Failed => {
                        if matches!(o, Outcome::Blocked)
                            && let Source::Url(url) = &desired
                        {
                            cx.blocked.push(without_fragment(url));
                        }
                        // Complete an HTTP(S) load, of the `src` or of a link or form, without
                        // exposing an error reason, document or window. Local sources keep
                        // their own completion semantics.
                        if matches!(&desired, Source::Url(url) if matches!(url.scheme(), "http" | "https"))
                            && let Some((parent, tree)) = owner.window.zip(cx.env.windows.as_ref())
                        {
                            tree.borrow_mut().iframe_settled(parent, node);
                        }
                        None
                    }
                };
                slot.loaded = Some((desired, serial));
                changed = true;
            }
            if let Some(frame) = slot.doc.as_mut() {
                let scrolls = scrolls(el);
                frame.stale |= std::mem::replace(&mut frame.scrolls, scrolls) != scrolls;
                changed |= frame.refresh(size, cx);
                self.laid_out |= std::mem::take(&mut frame.laid_out);
            }
        }
        self.animating = self
            .slots
            .values()
            .filter_map(|s| s.doc.as_deref())
            .any(FrameDoc::animating);
        changed
    }

    /// The differential check of the frame documents (at any depth), for tests: each one's
    /// kept styles must equal a full cascade (skipped for a document with container queries)
    /// and its kept layout a layout from scratch (see `View::debug_check_frames`).
    pub(crate) fn debug_check(&self) -> Result<(), String> {
        for d in self.slots.values().filter_map(|s| s.doc.as_deref()) {
            d.debug_check()
                .map_err(|e| format!("frame {}: {e}", d.url))?;
            d.frames.debug_check()?;
        }
        Ok(())
    }

    /// Whether a frame's document was styled and laid out since the last [`FrameSet::sync`]
    /// (taking the flag with it).
    pub(crate) fn take_laid_out(&mut self) -> bool {
        std::mem::take(&mut self.laid_out)
    }

    /// Queues the navigation of the iframe at `path` (the iframes from the page down, see
    /// [`Owner::path`]) to `url`: the next [`FrameSet::sync`] loads it through the same checks as
    /// the iframe's first load. A link to a fragment of the document the frame shows (or, with
    /// `in_document`, any fragment of an `about:` or `blob:` document, whose links resolve
    /// against another document's base) only scrolls it. `blob` is what the initiator said
    /// about a `blob:` URL (see [`BlobNav::start`]).
    pub(crate) fn navigate(
        &mut self,
        path: &[NodeId],
        url: Url,
        referrer: Option<NavReferrer>,
        in_document: bool,
        (form, blob): (Option<FrameForm>, Option<BlobNav>),
    ) -> FrameNavigation {
        // A `POST` that waits for its frame holds its body: the frames of one document hold
        // no more than a document's script requests may.
        if let Some(body) = form.as_ref().and_then(|f| f.body.as_ref()) {
            let held: usize = (self.slots.values())
                .filter_map(|s| s.nav.as_ref()?.form.as_ref()?.body.as_ref())
                .map(|b| b.body.len())
                .sum();
            if held + body.body.len() > lode_net::limits::MAX_PENDING_BODY_BYTES {
                return FrameNavigation::Missing;
            }
        }
        let Some(slot) = self.slot_mut(path) else {
            return FrameNavigation::Missing;
        };
        // A `POST` is always a load, never a scroll.
        if let Some(frame) = slot.doc.as_mut()
            && form.as_ref().is_none_or(|f| f.body.is_none())
            && let Some(fragment) = url.fragment()
            && (without_fragment(&frame.url) == without_fragment(&url)
                || (in_document && matches!(frame.url.scheme(), "about" | "blob")))
        {
            frame.scroll_to_fragment(fragment);
            if let Some(window) = &frame.window {
                let mut shown = frame.url.clone();
                shown.set_fragment(Some(fragment));
                window.set_url(&shown);
            }
            return FrameNavigation::Scrolled;
        }
        slot.nav = Some(Nav {
            url: without_fragment(&url),
            referrer,
            serial: next_id(),
            form,
            blob,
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

    /// Scrolls the frame at `path` if its own script went to a fragment `url` of what its
    /// `location` says, `pushState()` included. Returns the old and the new location.
    pub(crate) fn scroll_frame(&mut self, path: &[NodeId], url: &Url) -> Option<(Url, Url)> {
        let frame = self.slot_mut(path)?.doc.as_mut()?;
        let script = frame.script.as_ref()?;
        let fragment = url.fragment()?;
        if without_fragment(&script.location()?) != without_fragment(url) {
            return None;
        }
        let old = script.moved(url)?;
        frame.scroll_to_fragment(fragment);
        if let Some(window) = &frame.window {
            let mut shown = frame.url.clone();
            shown.set_fragment(Some(fragment));
            window.set_url(&shown);
        }
        Some((old, url.clone()))
    }

    /// Takes the navigations the frames' scripts asked for (nested frames included): the
    /// iframes down to the frame, and what it asked.
    pub(crate) fn take_actions(
        &self,
        out: &mut Vec<(Vec<NodeId>, crate::script_navigation::FrameAction)>,
    ) {
        for slot in self.slots.values() {
            let Some(d) = slot.doc.as_deref() else {
                continue;
            };
            if let Some(action) = d.script.as_ref().and_then(|s| s.take_action()) {
                out.push((d.path.clone(), action));
            }
            d.frames.take_actions(out);
        }
    }

    /// Drops the waiting refresh of every frame document, for good.
    pub(crate) fn cancel_refreshes(&mut self) {
        for d in self.slots.values_mut().filter_map(|s| s.doc.as_mut()) {
            d.refresh = None;
            d.accepts_refresh = false;
            d.frames.cancel_refreshes();
        }
    }

    /// Starts the clocks of the declarative refreshes in frames that have loaded, and takes those
    /// that are due as navigations, like [`FrameSet::take_actions`]. Returns when the next is. A
    /// sandbox without `allow-scripts` forbids them, as it does all that happens by itself.
    pub(crate) fn take_refreshes(
        &mut self,
        now: Instant,
        out: &mut Vec<(Vec<NodeId>, crate::script_navigation::FrameAction)>,
    ) -> Option<Instant> {
        use crate::script_navigation::FrameAction;
        let mut next: Option<Instant> = None;
        for slot in self.slots.values_mut() {
            let going = slot.pending.is_some() || slot.arrived.is_some() || {
                let shown = slot.loaded.as_ref().map(|l| l.1);
                slot.nav.as_ref().is_some_and(|n| Some(n.serial) != shown)
            };
            let Some(d) = slot.doc.as_deref_mut() else {
                continue;
            };
            let inner = d.frames.take_refreshes(now, out);
            next = [next, inner].into_iter().flatten().min();
            // Without scripts in the page nothing keeps track of the frame's `load`.
            let loaded = d.notified || (d.script.is_none() && d.window.is_none());
            let Some(waiting) = d.refresh.as_mut().filter(|_| loaded) else {
                continue;
            };
            let deadline = *waiting.deadline.get_or_insert(now + waiting.delay);
            if now < deadline {
                next = Some(next.map_or(deadline, |n| n.min(deadline)));
                continue;
            }
            let Some(due) = d.refresh.take().filter(|_| !going) else {
                continue;
            };
            slot.instant_refreshes = if due.delay.is_zero() {
                slot.instant_refreshes + 1
            } else {
                0
            };
            if slot.instant_refreshes > refresh::MAX_INSTANT_REFRESHES
                || !d.sandbox.allows_scripts()
            {
                continue;
            }
            let action = match due.target {
                None => FrameAction::Reload,
                Some(url) => {
                    // A link's checks: no `javascript:`, and `file:` from `file:` alone.
                    let from = Initiator::Document(&d.origin_url);
                    let verdict = policy::check_request(&url, Destination::Document, from);
                    if !matches!(verdict, Verdict::Allow) {
                        continue;
                    }
                    FrameAction::Go {
                        url,
                        target: None,
                        referrer: Some(Box::new(NavReferrer {
                            source: d.referrer_url.clone(),
                            policy: referrer::document_policy(&d.document, d.referrer_policy),
                        })),
                        open: false,
                    }
                }
            };
            out.push((d.path.clone(), action));
            next = Some(now);
        }
        next
    }

    /// Loads still waiting or running (frames whose document has not arrived).
    pub(crate) fn pending_count(&self, kind: crate::script::Pending) -> usize {
        self.slots
            .values()
            .map(|s| {
                usize::from(s.pending.is_some() || s.arrived.is_some())
                    + s.doc.as_ref().map_or(0, |d| {
                        let images = match kind {
                            crate::script::Pending::Load => d.images.pending_load(),
                            crate::script::Pending::Pump => d.images.pending(),
                        };
                        d.frames.pending_count(kind)
                            + images
                            + d.fonts.pending()
                            + d.sheets.try_borrow().map_or(0, |s| s.cache.pending())
                    })
            })
            .sum()
    }

    /// Whether a frame document (at any depth) has running transitions or queued transition
    /// events: the pump then ticks them ([`FrameSet::tick_transitions`]) and wants the next
    /// frame.
    pub(crate) fn animating(&self) -> bool {
        self.animating
    }

    /// Advances the transitions of every frame document to `now` (see
    /// `View::tick_transitions`): a frame whose animated values changed is styled and laid
    /// out again at the next synchronisation, and the queued transition events are dispatched
    /// in the frame's context (what its scripts report goes to `out`). Returns whether a
    /// frame must be styled again. Does nothing when no frame animates.
    ///
    /// The events go out under `budget` (shared by all frames of the pump, see
    /// [`EventBudget`]); the rest stay queued for the next pump. A frame whose `<iframe>` left
    /// `owner` or changed its `src` / `srcdoc` since the last synchronisation is not ticked:
    /// the next synchronisation drops or replaces its document.
    pub(crate) fn tick_transitions(
        &mut self,
        now: Instant,
        owner: &Document,
        budget: &mut EventBudget,
        out: &mut Vec<(Url, crate::script::ScriptEvent)>,
        env: &std::rc::Rc<LayoutEnv>,
    ) -> bool {
        if !self.animating {
            return false;
        }
        let mut changed = false;
        let mut animating = false;
        // In iframe order, so that a budget that runs out is fair across pumps.
        let mut order: Vec<NodeId> = self.slots.keys().copied().collect();
        order.sort_by_key(|n| (n.index(), n.generation()));
        for node in order {
            let Some(slot) = self.slots.get_mut(&node) else {
                continue;
            };
            let current = slot.current(owner, node);
            let Some(d) = slot.doc.as_deref_mut() else {
                continue;
            };
            if !current {
                // Leaving: still wants a frame, for the synchronisation that drops it.
                animating |= d.animating();
                continue;
            }
            if d.transitions.running() > 0 || d.transitions.has_events() {
                // The elements whose animated values changed are restyled incrementally.
                for n in d.transitions.tick(now) {
                    d.dirty.animate_element(&d.document, n);
                    changed = true;
                }
                let mut events = d.transitions.take_events().into_iter();
                while let Some(e) = events.next() {
                    let Some(d) = slot.doc.as_deref_mut().filter(|d| d.script.is_some()) else {
                        break;
                    };
                    if !budget.take() {
                        d.transitions
                            .requeue_events(std::iter::once(e).chain(events).collect());
                        break;
                    }
                    let url = d.url.clone();
                    let mut event = lode_js::dom::HostEvent::new(e.kind.event_type(), true, false);
                    if let Some(name) = e.animation_name {
                        event.animation = Some((name.to_string(), f64::from(e.elapsed)));
                    } else {
                        event.transition = Some((
                            e.custom_property
                                .as_deref()
                                .unwrap_or(e.property)
                                .to_string(),
                            f64::from(e.elapsed),
                        ));
                    }
                    event.pseudo_element = crate::transitions::pseudo_name(e.pseudo).to_owned();
                    let target = lode_js::dom::HostTarget::Node(e.node);
                    if let Some(window) = d.window_id()
                        && budget.shared.contains(&window)
                    {
                        budget.later.push((window, target, event));
                        continue;
                    }
                    if let Some((crate::frame_script::Delivery::Done { events, .. }, mutated)) =
                        FrameDoc::lend(&mut slot.doc, env, |script, document, layout| {
                            script.deliver(document, layout, target, &event)
                        })
                    {
                        // The refresh restyles what the script changed (see `refresh`).
                        changed |= mutated;
                        out.extend(events.into_iter().map(|ev| (url.clone(), ev)));
                    }
                }
            }
            let Some(d) = slot.doc.as_deref_mut() else {
                continue;
            };
            changed |= d
                .frames
                .tick_transitions(now, &d.document, budget, out, env);
            animating |= d.animating();
        }
        self.animating = animating;
        changed
    }

    /// The oldest `last_turn` of the frames that run scripts, at any depth.
    pub(crate) fn oldest_script_turn(&self) -> Option<u64> {
        self.slots
            .values()
            .filter_map(|s| s.doc.as_deref())
            .flat_map(|d| {
                let own = d.script.as_ref().map(|s| s.last_turn);
                own.into_iter().chain(d.frames.oldest_script_turn())
            })
            .min()
    }

    /// Runs the scripts of every frame document (nested ones included) that has any, see the
    /// `frame_script` module. A frame whose document changed is styled and laid out again by the
    /// next synchronisation; `run.mutated` says whether there was one.
    /// This is one of the two passes that share `run`'s budget: with `oldest` the frames that last
    /// ran in `run.oldest`, then the others (see [`FrameSet::oldest_script_turn`]). `owner` is the
    /// document the set's `<iframe>`s are in.
    pub(crate) fn run_scripts_pass(
        &mut self,
        owner: &Document,
        now: Instant,
        run: &mut crate::frame_script::FrameRun,
        oldest: bool,
    ) {
        for (&node, slot) in &mut self.slots {
            // Skip the entire outgoing subtree, including visibility handlers and already
            // due timers, on both passes.
            if !slot.current(owner, node) {
                continue;
            }
            let Some(d) = slot.doc.as_deref_mut() else {
                continue;
            };
            let ready = d.load_ready();
            if ready && d.unscripted_load {
                d.notify_parent();
            }
            let window = d.window_id();
            if let Some(script) = d.script.as_mut()
                && (script.last_turn == run.oldest) == oldest
                && script.last_turn != run.turn
            {
                if let Some(window) = window
                    && run.shared.contains(&window)
                {
                    run.later.push(window);
                    d.frames.run_scripts_pass(&d.document, now, run, oldest);
                    continue;
                }
                if run.ran_one && Instant::now() >= run.deadline {
                    run.skipped = true;
                    d.frames.run_scripts_pass(&d.document, now, run, oldest);
                    continue;
                }
                run.ran_one = true;
                script.last_turn = run.turn;
                let env = run.layout.clone();
                Self::run_frame(&mut shared::Alone(&mut slot.doc, &env), ready, now, run);
            }
            if let Some(d) = slot.doc.as_deref_mut() {
                d.frames.run_scripts_pass(&d.document, now, run, oldest);
            }
        }
    }

    /// One frame's turn in [`FrameSet::run_scripts_pass`]; `ready`: its load event waited for
    /// nothing before the run.
    pub(crate) fn run_frame(
        site: &mut impl shared::Site,
        ready: bool,
        now: Instant,
        run: &mut crate::frame_script::FrameRun,
    ) {
        let Some(d) = site.doc() else {
            return;
        };
        let (url, viewport) = (d.url.clone(), viewport_of(d.size, d.dpr));
        // Once a refresh has settled all resources, deliver load before another mutating
        // timer can postpone it again. Resume timers on the next pump.
        let load_first = ready
            && !d.document.has_pending_mutations()
            && d.script.as_ref().is_some_and(|s| s.load_due());
        let ran = site.lend(|script, document, layout| {
            script.update_visibility(document, layout, run);
            if load_first {
                crate::frame_script::OneRun {
                    next_wakeup: Some(now),
                    ..Default::default()
                }
            } else {
                script.run(document, layout, now, viewport)
            }
        });
        let Some((mut one, mutated)) = ran else {
            return;
        };
        one.mutated |= mutated;
        if let Some(d) = site.doc() {
            d.read_parsed();
        }
        if !one.mutated && site.doc().is_some_and(|d| d.load_ready()) {
            let fired = site.lend(|script, document, layout| {
                script.fire_load(document, layout, viewport, &mut one);
            });
            one.mutated |= fired.is_some_and(|(_, mutated)| mutated);
            if let Some(d) = site.doc() {
                d.notify_parent();
            }
        }
        // The refresh restyles what the script changed (see `FrameDoc::refresh`).
        run.mutated |= one.mutated;
        if let Some(at) = one.next_wakeup {
            run.next_wakeup = Some(run.next_wakeup.map_or(at, |w: Instant| w.min(at)));
        }
        run.events
            .extend(one.events.into_iter().map(|e| (url.clone(), e)));
    }

    /// Hands `event` to the context of the frame document whose window is `window` (at any
    /// depth). The second value is the frame document's URL.
    pub(crate) fn deliver_to_window(
        &mut self,
        owner: &Document,
        window: lode_js::dom::windows::WindowId,
        target: lode_js::dom::HostTarget,
        event: &lode_js::dom::HostEvent,
        env: &std::rc::Rc<LayoutEnv>,
    ) -> Option<(crate::frame_script::Delivery, Url)> {
        // Locate by window ID first. Check connectivity and hash potentially large
        // srcdoc attributes only along the target's (depth-capped) ancestor chain.
        let path = self
            .find_doc(&|d| d.window.as_ref().map(crate::windows::WindowHandle::id) == Some(window))?
            .path
            .clone();
        let (mut frames, mut document) = (self, owner);
        for node in path {
            let slot = frames.slots.get_mut(&node)?;
            if !slot.current(document, node) {
                return None;
            }
            let d = slot.doc.as_deref()?;
            if d.window.as_ref().map(crate::windows::WindowHandle::id) == Some(window) {
                return FrameDoc::deliver(&mut shared::Alone(&mut slot.doc, env), target, event);
            }
            let d = slot.doc.as_deref_mut()?;
            (frames, document) = (&mut d.frames, &d.document);
        }
        None
    }

    /// Whether the document of `window` is still what its `iframe`, and those around, ask for.
    pub(crate) fn shows(
        &mut self,
        owner: &Document,
        window: lode_js::dom::windows::WindowId,
    ) -> bool {
        let Some(path) = self
            .find_doc(&|d| d.window_id() == Some(window))
            .map(|d| d.path.clone())
        else {
            return false;
        };
        let (mut frames, mut document) = (&*self, owner);
        for node in path {
            let Some(slot) = frames
                .slots
                .get(&node)
                .filter(|s| s.current(document, node))
            else {
                return false;
            };
            let Some(d) = slot.doc.as_deref() else {
                return false;
            };
            (frames, document) = (&d.frames, &d.document);
        }
        true
    }

    /// The rendering update may have built a new document or settled the last resource
    /// delaying load. Wake even when there is no timer or network result left.
    pub(crate) fn needs_script_turn(&self) -> bool {
        self.slots
            .values()
            .filter_map(|s| s.doc.as_deref())
            .any(|d| {
                d.script
                    .as_ref()
                    .is_some_and(|s| s.unstarted() || s.sheet_events_ready())
                    || d.load_ready()
                    || d.frames.needs_script_turn()
            })
    }

    /// Whether a frame (at any depth) shows something its observers have not looked at: a
    /// synchronisation after its script's run laid it out or scrolled it.
    pub(crate) fn observers_due(&self) -> bool {
        self.slots
            .values()
            .filter_map(|s| s.doc.as_deref())
            .any(|d| {
                (d.unsampled
                    && d.script
                        .as_ref()
                        .is_some_and(crate::frame_script::FrameScript::observes_layout))
                    || d.frames.observers_due()
            })
    }

    /// Carry the same distinction between load blockers and pump work through
    /// every level of the frame tree.
    pub(crate) fn pending_scripts(&self, kind: crate::script::Pending) -> usize {
        self.slots
            .values()
            .filter_map(|s| s.doc.as_deref())
            .map(|d| {
                d.script
                    .as_ref()
                    .map_or(usize::from(d.unscripted_load), |s| s.pending(kind))
                    + d.frames.pending_scripts(kind)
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
                // A submission given up is never sent later.
                if let Some(form) = slot.nav.as_mut().and_then(|n| n.form.as_mut()) {
                    form.body = None;
                }
                any = true;
            }
            slot.arrived = None;
            if let Some(d) = slot.doc.as_mut() {
                any |= d.frames.cancel_pending();
                if let Some(script) = d.script.as_mut() {
                    script.cancel(&mut d.document);
                }
                let sheets = d.sheets.try_borrow().map_or(0, |s| s.cache.pending());
                if d.images.pending() > 0 || d.fonts.pending() > 0 || sheets > 0 {
                    // The images stay broken, the faces unloaded and the sheets failed.
                    d.images.cancel_pending();
                    d.fonts.cancel_pending();
                    if let Ok(mut s) = d.sheets.try_borrow_mut() {
                        s.dirty |= s.cache.cancel_pending();
                    }
                    d.restyle = true;
                    any = true;
                }
            }
        }
        any
    }

    /// The document (of this set or of a frame inside) for which `pick` holds.
    fn find_doc(&mut self, pick: &dyn Fn(&FrameDoc) -> bool) -> Option<&mut FrameDoc> {
        for slot in self.slots.values_mut() {
            let Some(doc) = slot.doc.as_deref_mut() else {
                continue;
            };
            if pick(doc) {
                return Some(doc);
            }
            if let Some(found) = doc.frames.find_doc(pick) {
                return Some(found);
            }
        }
        None
    }

    /// Applies an `http(s)` image result of a frame document (the one whose loader started the
    /// fetch, found by its generation; a result of a document that is gone matches none and is
    /// dropped). Returns whether the frame must be laid out again (the owner invalidates).
    pub(crate) fn apply_image(&mut self, result: images::ImageResult) -> bool {
        let generation = result.generation();
        let Some(doc) = self.find_doc(&|d| d.images.generation() == generation) else {
            return false;
        };
        let changed = doc.images.apply(result).is_some();
        doc.restyle |= changed;
        changed
    }

    /// Applies a stylesheet result of a frame document, like [`FrameSet::apply_image`]: a sheet
    /// that arrived (or failed) makes the frame collect its author sheets again. `Err` gives the
    /// result back when the frame's cache is in use (the caller retries it at the next pump).
    pub(crate) fn apply_sheet(
        &mut self,
        result: stylesheets::SheetResult,
    ) -> Result<bool, Box<stylesheets::SheetResult>> {
        let generation = result.generation();
        let Some(doc) = self.find_doc(&|d| d.sheet_generation == generation) else {
            return Ok(false);
        };
        let Ok(mut sheets) = doc.sheets.try_borrow_mut() else {
            return Err(Box::new(result));
        };
        let changed = sheets.cache.apply(result);
        sheets.dirty |= changed;
        Ok(changed)
    }

    /// [`stylesheets::SheetCache::retry_refused`] for every frame document (nested frames
    /// included): returns whether a sheet settled (the frame collects its sheets again; the
    /// owner invalidates) and the earliest time to call again. A cache in use is tried again
    /// after `POOL_RETRY_DELAY`.
    pub(crate) fn retry_refused_sheets(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let (mut settled, mut next) = (false, None::<Instant>);
        for slot in self.slots.values_mut() {
            let Some(doc) = slot.doc.as_mut() else {
                continue;
            };
            let mut found = Vec::with_capacity(2);
            if let Ok(mut sheets) = doc.sheets.try_borrow_mut() {
                let (changed, at) = sheets.cache.retry_refused(now);
                sheets.dirty |= changed;
                found.push((changed, at));
            } else {
                // In use: tried again after the retry delay, so a waiting sheet is not lost.
                found.push((false, Some(now + crate::net::POOL_RETRY_DELAY)));
            }
            found.push(doc.frames.retry_refused_sheets(now));
            for (changed, at) in found {
                settled |= changed;
                if let Some(at) = at {
                    next = Some(next.map_or(at, |n| n.min(at)));
                }
            }
        }
        (settled, next)
    }

    /// [`images::PageImages::retry_refused`] for every frame document (nested frames included):
    /// returns whether an image failed (that frame is laid out again; the owner invalidates)
    /// and the earliest time to call again.
    pub(crate) fn retry_refused_images(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let (mut failed, mut next) = (false, None::<Instant>);
        for slot in self.slots.values_mut() {
            let Some(doc) = slot.doc.as_mut() else {
                continue;
            };
            let (changed, at) = doc.images.retry_refused(now);
            doc.restyle |= changed;
            let (nested, nested_at) = doc.frames.retry_refused_images(now);
            failed |= changed | nested;
            for at in [at, nested_at].into_iter().flatten() {
                next = Some(next.map_or(at, |n| n.min(at)));
            }
        }
        (failed, next)
    }

    /// [`fonts::PageFonts::retry_refused`] for every frame document (nested frames included):
    /// returns whether a face was registered (that frame restyles and is laid out again, as in
    /// [`FrameSet::apply_font`]; the owner invalidates) and the earliest time to call again.
    pub(crate) fn retry_refused_fonts(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let (mut changed, mut next) = (false, None::<Instant>);
        for slot in self.slots.values_mut() {
            let Some(doc) = slot.doc.as_mut() else {
                continue;
            };
            let (registered, at) = doc.fonts.retry_refused(now);
            if registered {
                doc.layout_cache = lode_layout::LayoutCache::new();
                doc.dirty.font_arrived(&doc.document, &doc.styles);
            }
            let (nested, nested_at) = doc.frames.retry_refused_fonts(now);
            changed |= registered | nested;
            for at in [at, nested_at].into_iter().flatten() {
                next = Some(next.map_or(at, |n| n.min(at)));
            }
        }
        (changed, next)
    }

    /// [`fonts::PageFonts::has_new_text`] of some frame document (nested frames included).
    pub(crate) fn has_new_text(&self) -> bool {
        (self.slots.values().filter_map(|s| s.doc.as_ref()))
            .any(|d| d.fonts.has_new_text() || d.frames.has_new_text())
    }

    /// Applies a font result of a frame document, like [`FrameSet::apply_image`]: a registered
    /// face makes the frame restyle and lay out again with it.
    pub(crate) fn apply_font(&mut self, result: fonts::FontResult) -> bool {
        let generation = result.generation();
        let Some(doc) = self.find_doc(&|d| d.fonts.generation() == generation) else {
            return false;
        };
        let changed = doc.fonts.apply(result);
        if changed {
            doc.layout_cache = lode_layout::LayoutCache::new();
            doc.dirty.font_arrived(&doc.document, &doc.styles);
        }
        changed
    }

    /// The image, font and stylesheet URLs the resource policy (a frame's CSP included)
    /// blocked in the frames' documents since the last call (nested frames included), each
    /// block once: a sheet blocked at a collection (inline, or a worker's result already
    /// applied) and one a worker reported that no collection has seen yet. A sheet cache in
    /// use is read at the next call.
    pub(crate) fn take_blocked(&mut self, blocked: &mut BlockedUrls) {
        for slot in self.slots.values_mut() {
            if let Some(doc) = slot.doc.as_mut() {
                blocked.images.extend(doc.images.take_blocked());
                blocked.fonts.extend(doc.fonts.take_blocked());
                blocked.sheets.append(&mut doc.blocked_sheets);
                if let Ok(mut sheets) = doc.sheets.try_borrow_mut() {
                    blocked.sheets.extend(sheets.cache.take_blocked());
                }
                doc.frames.take_blocked(blocked);
            }
        }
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
    /// `path` collects the iframes down to that frame and `client` gets the point in that
    /// frame's viewport. `None` when the point is not inside a frame with a document. The
    /// recursion follows the nesting of frame documents, which [`MAX_FRAME_DEPTH`] bounds.
    pub(crate) fn element_at(
        &self,
        node: NodeId,
        local: (f32, f32),
        path: &mut Vec<NodeId>,
        client: &mut (f32, f32),
    ) -> Option<NodeId> {
        if !self.inside(node, local) {
            return None;
        }
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        path.push(node);
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        *client = (x, y);
        frame.element_at(x + frame.scroll_x, y + frame.scroll_y, path, client)
    }

    /// Dispatches `event` at `target` in the script context of the frame document at `path`
    /// (see the `dom_events` module). The second value is that document's URL; `None` when
    /// there is no such document.
    pub(crate) fn dispatch(
        &mut self,
        path: &[NodeId],
        target: lode_js::dom::HostTarget,
        event: &lode_js::dom::HostEvent,
        env: &std::rc::Rc<LayoutEnv>,
    ) -> Option<(crate::frame_script::Delivery, Url)> {
        let doc = &mut self.slot_mut(path)?.doc;
        FrameDoc::deliver(&mut shared::Alone(doc, env), target, event)
    }

    /// Where key events go in the frame document at `path` when none of its elements has
    /// focus: its `<body>`, else its root element.
    pub(crate) fn key_root(&self, path: &[NodeId]) -> Option<NodeId> {
        let doc = &self.frame_at(path)?.document;
        doc.body().or_else(|| doc.document_element())
    }

    /// The closest common ancestor-or-self of `a` and `b` in the frame document at `path`
    /// (where the `click` of a press at `a` and a release at `b` goes); `None` when either is
    /// gone.
    pub(crate) fn common_ancestor(&self, path: &[NodeId], a: NodeId, b: NodeId) -> Option<NodeId> {
        let doc = &self.frame_at(path)?.document;
        doc.get(a)?;
        doc.get(b)?;
        let chain: Vec<NodeId> = std::iter::once(a).chain(doc.flat_ancestors(a)).collect();
        std::iter::once(b)
            .chain(doc.flat_ancestors(b))
            .find(|n| chain.contains(n))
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

    /// A key goes to the frame at `path` (see [`Document::focus_key`]). Returns whether its
    /// document changed.
    pub(crate) fn focus_key(&mut self, path: &[NodeId]) -> bool {
        let Some(frame) = self.frame_mut(path) else {
            return false;
        };
        let changed = frame.document.focus_key();
        frame.restyle |= changed;
        changed
    }

    /// Clears the focus of every frame's document. Returns whether any had focus.
    pub(crate) fn clear_focus(&mut self) -> bool {
        let mut changed = false;
        for slot in self.slots.values_mut() {
            if let Some(frame) = slot.doc.as_mut() {
                changed |= frame.set_focus(None, FocusBy::Script(None));
                changed |= frame.frames.clear_focus();
            }
        }
        changed
    }

    /// Focuses the nearest focusable element from `node` up in the frame at `path` (clearing
    /// its focus when there is none), after clearing the focus of every other frame. `visible`
    /// is what moves the focus (a pointer press or Tab). Returns whether a
    /// frame's document changed.
    pub(crate) fn focus_in(&mut self, path: &[NodeId], node: NodeId, by: FocusBy) -> bool {
        let mut changed = false;
        for (iframe, slot) in self.slots.iter_mut() {
            let Some(frame) = slot.doc.as_mut() else {
                continue;
            };
            match path.split_first() {
                Some((first, rest)) if first == iframe && rest.is_empty() => {
                    let target = if frame.frames.is_remote(node) {
                        crate::keyboard::focusable_in(&frame.document, node, true).then_some(node)
                    } else {
                        crate::keyboard::focus_target(&frame.document, node)
                    };
                    changed |= frame.set_focus(target, by);
                    changed |= frame.frames.clear_focus();
                }
                Some((first, rest)) if first == iframe => {
                    changed |= frame.set_focus(None, FocusBy::Script(None));
                    changed |= frame.frames.focus_in(rest, node, by);
                }
                _ => {
                    changed |= frame.set_focus(None, FocusBy::Script(None));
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
        frame.link_at(x + frame.scroll_x, y + frame.scroll_y, path)
    }

    /// The nested documents to paint, by iframe element.
    pub(crate) fn paint_map(&self) -> lode_paint::FrameMap {
        let slots = self.slots.iter();
        slots
            .filter_map(|(n, s)| Some((*n, s.shown()?.content())))
            .collect()
    }

    /// Brings `painted`, an earlier [`FrameSet::paint_map`], up to date. Returns the iframes whose
    /// documents differ, `None` when others are painted than then.
    pub(crate) fn repaint_map(&self, painted: &mut lode_paint::FrameMap) -> Option<NodeSet> {
        let mut changed = NodeSet::default();
        let mut count = 0;
        for (node, slot) in &self.slots {
            let Some(shown) = slot.shown() else {
                continue;
            };
            count += 1;
            let old = painted.get_mut(node)?;
            if !shown.is(old) {
                *old = shown.content();
                changed.insert(*node);
            }
        }
        (count == painted.len()).then_some(changed)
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
        frame.hit_at(x + frame.scroll_x, y + frame.scroll_y, depth)
    }

    /// The scrollbar under `local` (relative to the border box of the iframe `node`), with the
    /// pointer's position along the bar's axis in the bar's document coordinates. The page's
    /// bars are asked first by [`View::bar_at`](crate::View); within a frame its own bars come
    /// before those of the nested frames it holds (they paint above the frame's content).
    pub(crate) fn bar_at(&self, node: NodeId, local: (f32, f32)) -> Option<(BarHit, f32)> {
        let mut path = Vec::new();
        let (owner, vertical, pos) = self.bar_walk(node, local, &mut path)?;
        Some((
            BarHit {
                path,
                owner,
                vertical,
            },
            pos,
        ))
    }

    /// [`FrameSet::bar_at`] for one frame of this set: `path` collects the iframes down to where
    /// the bar was found.
    fn bar_walk(
        &self,
        node: NodeId,
        local: (f32, f32),
        path: &mut Vec<NodeId>,
    ) -> Option<(Option<NodeId>, bool, f32)> {
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        if x < 0.0 || y < 0.0 || x >= frame.size.width || y >= frame.size.height {
            return None;
        }
        path.push(node);
        let (px, py) = (x + frame.scroll_x, y + frame.scroll_y);
        if let Some(found) = frame.bar_at(px, py) {
            return Some(found);
        }
        let (inner, inner_local) = frame.hit_node(px, py)?;
        frame.frames.bar_walk(inner, inner_local, path)
    }

    /// The bar `hit` names, if it still exists.
    pub(crate) fn frame_bar(&self, hit: &BarHit) -> Option<crate::scrollbar::Bar> {
        self.frame_at(&hit.path)?
            .bars
            .iter()
            .find(|b| b.owner == hit.owner && b.vertical == hit.vertical)
            .copied()
    }

    /// Scrolls the bar's box to `offset` on its axis. Returns whether anything moved.
    pub(crate) fn scroll_bar_to(&mut self, hit: &BarHit, offset: f32) -> bool {
        if !offset.is_finite() {
            return false;
        }
        let Some(frame) = self.frame_mut(&hit.path) else {
            return false;
        };
        match hit.owner {
            None => {
                let (before, max) = if hit.vertical {
                    (frame.scroll_y, frame.max_scroll())
                } else {
                    (frame.scroll_x, frame.max_scroll_x())
                };
                let to = offset.clamp(0.0, max);
                if to == before {
                    return false;
                }
                if hit.vertical {
                    frame.scroll_y = to;
                } else {
                    frame.scroll_x = to;
                }
            }
            Some(owner) => {
                let Some(c) = frame.scrollers.get(&owner).copied() else {
                    return false;
                };
                let before = frame.offset(owner);
                let to = c.clamp(if hit.vertical {
                    (before.0, offset)
                } else {
                    (offset, before.1)
                });
                if to == before {
                    return false;
                }
                frame.set_offset(owner, to);
            }
        }
        frame.stale = true;
        true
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
        frame.wheel_at(x + frame.scroll_x, y + frame.scroll_y, dx, dy)
    }

    /// The document of the iframe `node` as a scroll layer for a compositor to scroll (the
    /// page paints it unscrolled in a [`lode_paint::DisplayItem::PushScroll`] group, see
    /// `Page::scroll_layers`): a local document that can scroll and in which a wheel scrolls
    /// what [`FrameSet::wheel`] would. That rules out a frame with scroll snapping, with
    /// sticky boxes a compositor cannot move ([`FrameDoc::sticky_layers`]) and with a
    /// container that takes wheels but cannot be a scroll layer inside it
    /// ([`FrameDoc::inner_layers`]). A `fixed` background, and fixed boxes in a document that
    /// scrolls sideways, are placed for the scroll offset too, and a script listener that may cancel a wheel sees it
    /// first. The frame's own bars are painted outside the scroll group
    /// ([`lode_paint::FrameContent::overlay`]), its containers' in the groups around them.
    /// The port is left for the paint to fill.
    pub(crate) fn scroll_layer(&self, node: NodeId) -> Option<lode_paint::ScrollLayer> {
        let slot = self.slots.get(&node)?;
        if slot.remote.is_some() {
            return None;
        }
        let d = slot.doc.as_ref()?;
        let (max_x, max_y) = (d.max_scroll_x(), d.max_scroll());
        let user = d.user_scrolls();
        let usable = (max_x > 0.0 || max_y > 0.0)
            && (user.0 || max_x == 0.0)
            && (user.1 || max_y == 0.0)
            && d.scroll_x.is_finite()
            && d.scroll_y.is_finite()
            && d.sticky_layers()
            && !d.snaps.snaps_viewport()
            && d.snaps.container_nodes().next().is_none()
            && d.inner_layers().is_some()
            && !(d.script.as_ref()).is_some_and(|s| s.blocks_wheel(&d.document))
            && match lode_paint::follows_viewport(&d.list.items) {
                (boxes, false) => !(boxes && max_x > 0.0),
                (_, true) => false,
            };
        usable.then_some(lode_paint::ScrollLayer {
            node,
            offset: Point {
                x: d.scroll_x,
                y: d.scroll_y,
            },
            port: Rect::default(),
            max_x,
            max_y,
            chain: true,
        })
    }

    /// The page made the documents of the iframes `layered` scroll layers ([`FrameSet::
    /// scroll_layer`]): their scroll containers that take wheels and the frames in them that
    /// can be scroll layers ([`FrameDoc::inner_layers`]) are painted in scroll groups of their
    /// own, named by aliases ([`NodeId::alias`]) that stay with them while they do, at every
    /// depth, and the other frames paint theirs scrolled again. The frames whose list changes
    /// paint again. Returns whether any did.
    pub(crate) fn set_layers(&mut self, layered: &NodeSet) -> bool {
        let mut changed = false;
        for (node, slot) in &mut self.slots {
            let Some(d) = slot.doc.as_mut() else {
                continue;
            };
            let inner = layered.contains(node).then(|| d.inner_layers()).flatten();
            let want: NodeMap<NodeId> = match &inner {
                Some(inner) => inner
                    .iter()
                    .map(|&n| {
                        let alias = d.layered.get(&n).copied().unwrap_or_else(|| {
                            NodeId::alias(
                                LAST_ALIAS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
                            )
                        });
                        (n, alias)
                    })
                    .collect(),
                None => Default::default(),
            };
            let frames: NodeSet = want
                .keys()
                .copied()
                .filter(|n| !d.scrollers.contains_key(n))
                .collect();
            let deeper = d.frames.set_layers(&frames);
            let as_layer = layered.contains(node);
            if want != d.layered || deeper || as_layer != d.as_layer {
                d.layered = want;
                d.as_layer = as_layer;
                d.stale = true;
                d.rebuild_paint();
                changed = true;
            }
        }
        changed
    }

    /// Scrolls what a frame's document paints in the scroll group named `alias`
    /// ([`FrameSet::set_layers`]), a scroll container or a nested frame's document at any
    /// depth, to `(x, y)` (clamped; a non-finite axis keeps its offset), as a compositor
    /// scrolled its scroll layer. Returns whether it moved.
    pub(crate) fn scroll_inner_to(&mut self, alias: NodeId, x: f32, y: f32) -> bool {
        for slot in self.slots.values_mut() {
            let Some(d) = slot.doc.as_mut() else {
                continue;
            };
            let moved = match d.layered.iter().find(|&(_, &a)| a == alias) {
                Some((&n, _)) if d.scrollers.contains_key(&n) => {
                    let before = d.offset(n);
                    let x = if x.is_finite() { x } else { before.0 };
                    let y = if y.is_finite() { y } else { before.1 };
                    d.set_offset(n, (x, y)).is_some_and(|now| now != before)
                }
                Some((&n, _)) => d.frames.scroll_layer_to(n, x, y),
                None => d.frames.scroll_inner_to(alias, x, y),
            };
            if moved {
                d.stale = true;
                d.rebuild_paint();
                return true;
            }
            if d.layered.values().any(|&a| a == alias) {
                return false;
            }
        }
        false
    }

    /// Scrolls the document of the iframe `node` to `(x, y)` (clamped; a non-finite axis keeps
    /// its offset), as a compositor scrolled its scroll layer. Returns whether it moved.
    pub(crate) fn scroll_layer_to(&mut self, node: NodeId, x: f32, y: f32) -> bool {
        let Some(frame) = self.slots.get_mut(&node).and_then(|s| s.doc.as_mut()) else {
            return false;
        };
        let x = if x.is_finite() { x } else { frame.scroll_x };
        let y = if y.is_finite() { y } else { frame.scroll_y };
        let to = (
            x.clamp(0.0, frame.max_scroll_x()),
            y.clamp(0.0, frame.max_scroll()),
        );
        if to == (frame.scroll_x, frame.scroll_y) {
            return false;
        }
        (frame.scroll_x, frame.scroll_y) = to;
        frame.stale = true;
        frame.rebuild_paint();
        true
    }
}

/// Whether the frame `el`, in a document whose base URL is `base`, asks for nothing to load. The
/// script of a `javascript:` URL does not run (D22), which leaves the blank document.
fn is_blank(el: &lode_dom::ElementData, base: &Url) -> bool {
    el.attr("srcdoc").is_none()
        && el.attr("src").is_none_or(|src| {
            let src = src.trim_matches(|c: char| c.is_ascii_whitespace());
            src.is_empty()
                || lode_net::join_url(base, src)
                    .is_none_or(|url| matches!(url.scheme(), "about" | "javascript"))
        })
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
    // An unparsable URL fails to load: an empty frame.
    if is_blank(el, owner.base) {
        return Source::Blank;
    }
    let src = el.attr("src").unwrap_or_default();
    let src = src.trim_matches(|c: char| c.is_ascii_whitespace());
    lode_net::join_url(owner.base, src).map_or(Source::Blank, |mut url| {
        if url.scheme() != "data" {
            url.set_fragment(None);
        }
        Source::Url(url)
    })
}

/// A hash of the raw `src` and `srcdoc` attributes of the iframe `el` (see `Slot::attrs_hash`).
fn attrs_hash(el: &lode_dom::ElementData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    el.attr("src").hash(&mut h);
    el.attr("srcdoc").hash(&mut h);
    h.finish()
}

/// The [`iframes`] of `doc` that are not in `boxes`.
fn unrendered<'a>(doc: &'a Document, boxes: &'a NodeSet) -> impl Iterator<Item = NodeId> + 'a {
    iframes(doc).filter(|n| !boxes.contains(n))
}

fn in_shadow_tree(doc: &Document, node: NodeId) -> bool {
    doc.ancestors(node)
        .any(|a| matches!(doc.data(a), lode_dom::NodeData::ShadowRoot(..)))
}

/// The `<iframe>` elements in `doc`'s tree (its shadow trees too) in tree order. Those in the
/// contents of a `<template>` belong to no page.
fn iframes(doc: &Document) -> impl Iterator<Item = NodeId> + '_ {
    doc.elements_by_tag_name(doc.root(), "iframe")
        .filter(|n| doc.is_html_element(*n))
        .filter(|&n| {
            !doc.ancestors(n)
                .any(|a| matches!(doc.data(a), lode_dom::NodeData::TemplateContents))
        })
}

/// Whether `node` is in `doc`'s tree.
fn connected(doc: &Document, node: NodeId) -> bool {
    let root = doc.root();
    let mut cur = Some(node);
    while let Some(n) = cur {
        if n == root {
            return true;
        }
        cur = doc.get(n).and_then(|x| x.parent());
    }
    false
}

/// What the frames' transition events may still take in one pump (see
/// [`FrameSet::tick_transitions`]): at most [`MAX_FRAME_TRANSITION_EVENTS`] events, and none
/// after the deadline once one went out, so a frame (of any origin) cannot stall the page's
/// pump with its listeners.
pub(crate) struct EventBudget {
    deadline: Instant,
    left: usize,
    sent: bool,
    /// The frames whose scripts reach other documents (see `shared`): their events are collected
    /// in `later` for the view to deliver.
    pub(crate) shared: Vec<lode_js::dom::windows::WindowId>,
    pub(crate) later: Vec<(
        lode_js::dom::windows::WindowId,
        lode_js::dom::HostTarget,
        lode_js::dom::HostEvent,
    )>,
}

/// Most transition events dispatched to the frames' scripts in one pump.
pub(crate) const MAX_FRAME_TRANSITION_EVENTS: usize = 256;

impl EventBudget {
    pub(crate) fn new(shared: Vec<lode_js::dom::windows::WindowId>) -> Self {
        EventBudget {
            shared,
            later: Vec::new(),
            deadline: Instant::now() + crate::frame_script::FRAME_PUMP_BUDGET,
            left: MAX_FRAME_TRANSITION_EVENTS,
            sent: false,
        }
    }

    /// Takes one event's share; `false` when the budget is spent.
    fn take(&mut self) -> bool {
        if self.left == 0 || (self.sent && Instant::now() >= self.deadline) {
            return false;
        }
        self.left -= 1;
        self.sent = true;
        true
    }
}

/// Starts loading the document of the iframe `el` for `source`. `referrer` is `Some` for a
/// frame a link click (or a form submission) navigated (the link's referrer, `None` inside for
/// `rel=noreferrer`); `None` for the iframe's own `src`. `path` identifies the iframe for a
/// worker's answer.
fn load(
    el: &lode_dom::ElementData,
    source: &Source,
    nav: Option<&Nav>,
    owner: &Owner<'_>,
    path: &[NodeId],
    cx: &SyncCx<'_>,
) -> Step {
    let loaded = |url: Url, html: String| {
        Step::Done(Outcome::Doc(Box::new(Loaded {
            url,
            html,
            xml: false,
            encoding: Encoding::Utf8,
            csp: Csp::default(),
            referrer_policy: owner.referrer_policy,
            referrer: None,
            refresh: None,
            name: String::new(),
        })))
    };
    match source {
        Source::Blank => loaded(blank_url(), String::new()),
        Source::Written(w) => loaded(blank_url(), w.text.to_string()),
        Source::Srcdoc { text, .. } => loaded(srcdoc_url(), text.clone()),
        Source::Url(url) if url.scheme() == "blob" => {
            // A `POST` goes to `http(s)` only (the `submit` module refuses others; defence in
            // depth).
            if nav
                .and_then(|n| n.form.as_ref())
                .is_some_and(|f| f.body.is_some())
            {
                return Step::Done(Outcome::Blocked);
            }
            Step::Done(load_blob(url, nav.map(|n| n.blob.as_ref()), owner, cx))
        }
        Source::Url(url) => {
            let referrer = nav.map(|n| n.referrer.as_ref());
            let form = nav.and_then(|n| n.form.as_ref());
            // Keep the request, policy checks and decoder fragment-free.
            // Only a successfully loaded data document gets its fragment back.
            if url.scheme() == "data" && url.fragment().is_some() {
                let mut step =
                    load_url(el, &without_fragment(url), referrer, form, owner, path, cx);
                if let Step::Done(Outcome::Doc(doc)) = &mut step {
                    doc.url.set_fragment(url.fragment());
                }
                return step;
            }
            load_url(el, url, referrer, form, owner, path, cx)
        }
    }
}

/// Whether the page's policy lets a frame document load `url` (`redirected`: a redirect hop).
/// `owner` is the embedding (or navigating) document's URL for policy checks and its real
/// origin.
fn policy_allows(
    policy: Option<&Arc<dyn ResourcePolicy>>,
    (owner_url, owner_origin): (&Url, &lode_net::Origin),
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
        initiator: owner_origin.clone(),
        redirected,
        mode: lode_net::RequestMode::NoCors,
    };
    policy.resource_request(&request) == ResourceDecision::Allow
}

fn load_url(
    el: &lode_dom::ElementData,
    url: &Url,
    referrer: Option<Option<&NavReferrer>>,
    form: Option<&FrameForm>,
    owner: &Owner<'_>,
    path: &[NodeId],
    cx: &SyncCx<'_>,
) -> Step {
    let blocked = Step::Done(Outcome::Blocked);
    // A `POST` goes to `http(s)` only (the `submit` module refuses others; defence in depth).
    let post = form.and_then(|f| f.body.as_ref());
    if post.is_some() && !matches!(url.scheme(), "http" | "https") {
        return blocked;
    }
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
    if !policy_allows(owner.policy, (owner.origin_url, owner.origin), &url, false) {
        return blocked;
    }
    let env = cx.env;
    let led = match referrer {
        Some(Some(r)) => (r.source.clone(), r.policy),
        Some(None) => (owner.origin_url.clone(), ReferrerPolicy::NoReferrer),
        None if owner.depth == 0 && env.outer_origins.is_some() => match &env.outer_referrer {
            Some(from) => (from.clone(), ReferrerPolicy::StrictOrigin),
            None => (owner.origin_url.clone(), ReferrerPolicy::NoReferrer),
        },
        None => (
            owner.referrer_url.clone(),
            referrer::element_policy(el, owner.referrer_policy),
        ),
    };
    // The host may want a frame of another origin in a process of its own.
    let isolate = (env.policy.as_ref()).filter(|_| {
        owner.depth == usize::from(env.outer_origins.is_some())
            && !owner.sandbox.active
            && !owner.origin.is_opaque()
    });
    if let Some(start) = remote::Start::new(isolate, owner.origin_url, &url, &led, form) {
        return Step::Done(Outcome::Remote(Box::new(start)));
    }
    let limit = env.max_document_bytes;
    let loaded = match url.scheme() {
        "data" => {
            let Ok(data) = lode_net::data_url::decode_data_url(&url, limit) else {
                return failed;
            };
            let kind = sniff_document(Some(&data.mime.essence()), false, &data.body);
            let hint = data
                .mime
                .parameter("charset")
                .and_then(crate::Encoding::from_label);
            let Some((html, xml, encoding)) = document_text(&kind, &data.body, hint) else {
                return failed;
            };
            Loaded {
                url: url.clone(),
                html,
                xml,
                encoding,
                csp: Csp::default(),
                referrer_policy: ReferrerPolicy::Default,
                referrer: None,
                refresh: None,
                name: String::new(),
            }
        }
        "file" if env.allow_file => {
            let Ok(bytes) = lode_net::file::read_file(&url, limit) else {
                return failed;
            };
            let xml = crate::net::is_xhtml_path(&url);
            let (html, encoding) = if xml {
                lode_html::decode_xml(&bytes)
            } else {
                lode_html::decode(&bytes)
            };
            Loaded {
                url: url.clone(),
                html,
                xml,
                encoding,
                csp: Csp::default(),
                referrer_policy: ReferrerPolicy::Default,
                referrer: None,
                refresh: None,
                name: String::new(),
            }
        }
        "http" | "https" => {
            let Some(fetcher) = env.fetcher.as_ref() else {
                return failed;
            };
            let job = FetchJob {
                url,
                owner_url: owner.origin_url.clone(),
                owner_origin: owner.origin.clone(),
                policy: owner.policy.cloned(),
                top_url: owner.chain.first().cloned(),
                led,
                isolate: isolate.cloned(),
                max_bytes: limit,
                // A broker-created wrapper represents only the immediate parent.
                // Keep all outer ancestors in both CSP and XFO decisions.
                origins: env
                    .outer_origins
                    .iter()
                    .flatten()
                    .chain(owner.origins)
                    .cloned()
                    .collect(),
                form: form.cloned(),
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

/// The document of a frame's `blob:` URL, resolved now on this thread (no fetch, no worker,
/// no fetch budget). `nav` is `None` for the iframe's own `src` (set by the owner's markup or
/// script): the URL resolves in the owner document's own store for the owner's origin. A
/// navigation by a link or a form (`Some`) carries what the document that started it said
/// when it started (see [`BlobNav::start`]: its own policy and its own store); one without
/// that fails. Either way the URL must also pass the owner's CSP (`frame-src`, then
/// `child-src`, then `default-src`; `blob:` matches only an explicit `blob:` scheme source,
/// never `*` or `'self'`) and the embedder's policy (a refusal is a block). A revoked, foreign
/// or forged URL, or a document without a store or with an opaque origin, fails like a
/// network error; so does a blob over the document byte cap. The blob is read as HTML, plain
/// text or XHTML (its type decides as a `Content-Type` would; an untyped blob is sniffed).
/// The document inherits the creator's origin, policies and URL for policy checks (see
/// [`FrameDoc::build`]).
fn load_blob(
    url: &Url,
    nav: Option<Option<&BlobNav>>,
    owner: &Owner<'_>,
    cx: &SyncCx<'_>,
) -> Outcome {
    if owner.chain.contains(url) {
        return Outcome::Blocked;
    }
    if !policy_allows(owner.policy, (owner.origin_url, owner.origin), url, false) {
        return Outcome::Blocked;
    }
    let (entry, referrer_policy) = match nav {
        None => {
            let Some(entry) = owner
                .blobs
                .and_then(|store| store.lock().ok()?.resolve(url, owner.origin))
            else {
                return Outcome::Failed;
            };
            (entry, owner.referrer_policy)
        }
        Some(Some(BlobNav::Doc(entry, creator))) => (entry.clone(), creator.referrer_policy),
        Some(Some(BlobNav::Blocked)) => return Outcome::Blocked,
        Some(Some(BlobNav::Failed) | None) => return Outcome::Failed,
    };
    if entry.bytes.len() as u64 > cx.env.max_document_bytes {
        return Outcome::Failed;
    }
    let content_type = (!entry.content_type.is_empty()).then_some(entry.content_type.as_str());
    let kind = sniff_document(content_type, false, &entry.bytes);
    let hint = content_type.and_then(crate::net::charset_from_content_type);
    let Some((html, xml, encoding)) = document_text(&kind, &entry.bytes, hint) else {
        return Outcome::Failed;
    };
    Outcome::Doc(Box::new(Loaded {
        url: url.clone(),
        html,
        xml,
        encoding,
        csp: Csp::default(),
        referrer_policy,
        referrer: None,
        refresh: None,
        name: String::new(),
    }))
}

/// A frame that the redirects led back to an ancestor stays empty too.
fn chain_checked(loaded: Loaded, chain: &[Url]) -> Outcome {
    if chain.contains(&without_fragment(&loaded.url)) {
        Outcome::Blocked
    } else {
        Outcome::Doc(Box::new(loaded))
    }
}

/// The text of a document body of kind `kind`, whether it is XML, and the encoding it was
/// decoded with: HTML as is, plain text as a `<pre>` document, XHTML decoded by its XML
/// declaration. `hint` is the encoding named by the transport (the `charset` parameter of a
/// `data:` or blob MIME type or an HTTP `Content-Type`).
fn document_text(
    kind: &DocumentType,
    body: &[u8],
    hint: Option<crate::Encoding>,
) -> Option<(String, bool, crate::Encoding)> {
    match kind {
        DocumentType::Html => {
            let (text, encoding) = lode_html::decode_with_encoding_hint(body, hint);
            Some((text, false, encoding))
        }
        DocumentType::PlainText => {
            let (text, encoding) = lode_html::decode_with_encoding_hint(body, hint);
            Some((crate::net::plain_text_document(&text), false, encoding))
        }
        DocumentType::Other(mime) if crate::net::is_xml_mime(mime) => {
            (!crate::net::xml_is_not_xhtml_with_hint(mime, body, hint)).then(|| {
                let (text, encoding) = lode_html::decode_xml_with_encoding_hint(body, hint);
                (text, true, encoding)
            })
        }
        _ => None,
    }
}

/// Everything a frame document fetch needs, owned so that it can run on a worker.
struct FetchJob {
    url: Url,
    /// The URL that stands for the document that embeds the frame: policy context and
    /// referrer.
    owner_url: Url,
    /// That document's real origin (opaque for a sandbox without `allow-same-origin`): the
    /// initiator of the request (a cross-site one for cookies when opaque).
    owner_origin: lode_net::Origin,
    policy: Option<Arc<dyn ResourcePolicy>>,
    top_url: Option<Url>,
    /// The document that leads there, and its Referrer Policy.
    led: (Url, ReferrerPolicy),
    /// Says whether a redirect leads to a frame for a process of its own.
    isolate: Option<Arc<dyn ResourcePolicy>>,
    max_bytes: u64,
    /// The embedding documents' real origins for `frame-ancestors` and XFO, the page first.
    origins: Vec<lode_net::Origin>,
    /// A form submission: its body (for a `POST`), `Origin` and `form-action` policy.
    form: Option<FrameForm>,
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
    match net.pool.submit(Place::default(), work) {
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
    let post = job.form.as_ref().and_then(|f| f.body.as_ref());
    let mut request = match post {
        Some(post) => FetchRequest::post(
            job.url.clone(),
            Destination::Frame,
            post.body.clone(),
            &post.content_type,
        ),
        None => FetchRequest::new(job.url.clone(), Destination::Frame),
    };
    request.referrer_policy = job.led.1;
    request.initiator = Some(match (post, &job.form) {
        // The `Origin` of a `POST` is the submitting document's, not the embedder's.
        (Some(_), Some(form)) => form.origin.clone(),
        _ => job.owner_origin.clone(),
    });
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
    ctx.referrer_source = Some(&job.led.0);
    let denied = std::cell::Cell::new(false);
    let mut away = None;
    let mut posts = post.is_some();
    let mut hook = |hop: &lode_net::redirect::RedirectHop<'_>| {
        posts &= matches!(hop.status, 307 | 308);
        // A submission's redirects stay under the submitting document's `form-action`.
        if let Some(form) = &job.form
            && !form.csp.allows_form_action(hop.to, &form.url, true)
        {
            denied.set(true);
            return HopDecision::Deny;
        }
        if policy_allows(
            job.policy.as_ref(),
            (&job.owner_url, &job.owner_origin),
            hop.to,
            true,
        ) {
            away = remote::Start::new(job.isolate.as_ref(), &job.owner_url, hop.to, &job.led, None);
            // A form's body does not go along to another origin.
            denied.set(away.is_some() && posts);
            if away.is_some() {
                HopDecision::Deny
            } else {
                HopDecision::Follow
            }
        } else {
            denied.set(true);
            HopDecision::Deny
        }
    };
    let response = fetch_with_redirects(fetcher, request, ctx, &mut hook, &limits);
    let Ok(mut response) = response else {
        return if denied.get() {
            Outcome::Blocked
        } else if let Some(start) = away {
            Outcome::Remote(Box::new(start))
        } else {
            Outcome::Failed
        };
    };
    // `X-Frame-Options`: DENY forbids framing, SAMEORIGIN allows the same origin only.
    // A header `frame-ancestors` supersedes it (CSP 3 §6.4.2), so it is read first.
    let final_url = response.url.clone();
    let mut csp = Csp::parse_headers(
        response
            .response
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("content-security-policy"))
            .map(|(_, v)| v.as_str()),
    );
    // Report-only policies observe violations without denying requests.
    csp.add_report_only_headers(
        response
            .response
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("content-security-policy-report-only"))
            .map(|(_, v)| v.as_str()),
    );
    if csp.has_frame_ancestors() {
        // Every ancestor, the page down to the embedding document, must be allowed; the
        // `<meta>` policy is ignored for this directive.
        if !csp.allows_ancestors(&final_url, &job.origins) {
            return Outcome::Blocked;
        }
    } else if let Some(xfo) = response.response.header("x-frame-options") {
        let xfo = xfo.trim().to_ascii_lowercase();
        // HTML's XFO check covers the entire embedding chain, using the
        // final response origin after redirects. A base URL cannot stand in
        // for an opaque origin. The immediate parent remains the initiator.
        let origin = lode_net::Origin::of(&final_url);
        if xfo == "deny"
            || (xfo == "sameorigin"
                && job
                    .origins
                    .iter()
                    .any(|ancestor| ancestor.is_opaque() || ancestor != &origin))
        {
            return Outcome::Blocked;
        }
    }
    let referrer_policy = response
        .response
        .header("referrer-policy")
        .map_or(ReferrerPolicy::Default, ReferrerPolicy::parse_header);
    let referrer = response.referrer.take();
    let refresh = response.response.header("refresh").map(str::to_string);
    let Ok(body) = response.read_body() else {
        return Outcome::Failed;
    };
    // What a server says of an error is a document as any other; without that there is none.
    if body.is_empty() && !(200..300).contains(&response.response.status) {
        return Outcome::Failed;
    }
    let kind = sniff_document(response.content_type(), response.nosniff(), &body);
    let hint = response
        .content_type()
        .and_then(crate::net::charset_from_content_type);
    let Some((html, xml, encoding)) = document_text(&kind, &body, hint) else {
        return Outcome::Failed;
    };
    Outcome::Doc(Box::new(Loaded {
        url: final_url,
        html,
        xml,
        encoding,
        csp,
        referrer_policy,
        referrer,
        refresh,
        name: String::new(),
    }))
}

/// Whether the frame element `el` lets the user scroll its document: its `scrolling` attribute
/// is not one of the values that mean no (HTML §15.3.10). Scripts scroll it all the same.
fn scrolls(el: &lode_dom::ElementData) -> bool {
    let value = el.attr("scrolling").unwrap_or_default();
    !["no", "off", "noscroll"]
        .iter()
        .any(|no| value.eq_ignore_ascii_case(no))
}

impl FrameDoc {
    /// The sandboxing flags the document runs under.
    pub(crate) fn sandbox(&self) -> Sandbox {
        self.sandbox
    }

    /// Its window, when the page runs scripts.
    pub(crate) fn window(&self) -> Option<lode_js::dom::windows::WindowId> {
        self.window.as_ref().map(crate::windows::WindowHandle::id)
    }

    /// The document's origin.
    pub(crate) fn origin(&self) -> &lode_net::Origin {
        &self.origin
    }

    /// The document (forms are read from it, see the `submit` module).
    pub(crate) fn document(&self) -> &Document {
        &self.document
    }

    /// The document's layout (unscrolled), for form caret movement.
    pub(crate) fn form_layout(&self) -> &LayoutTree {
        &self.layout
    }

    /// The preferred x of consecutive ArrowUp / ArrowDown moves in a frame textarea.
    pub(crate) fn vertical_goal(&self) -> Option<crate::forms::VerticalGoal> {
        self.vertical_goal
    }

    /// The plan for submitting `form` with `submitter` from this document: its base URL,
    /// Referrer Policy and URL (the URL policy checks use, `about:srcdoc` stands for the
    /// owner's).
    pub(crate) fn plan_submission(
        &self,
        form: NodeId,
        submitter: Option<NodeId>,
        edited: Option<Vec<(String, String)>>,
        files: crate::submit::Files,
    ) -> crate::submit::Plan {
        let direction = crate::submit::control_direction(&self.document, &self.styles);
        crate::submit::plan(
            &self.document,
            &self.url,
            &self.referrer_url,
            &self.base,
            form,
            submitter,
            edited,
            files,
            &direction,
            self.referrer_policy,
        )
    }

    /// Whether this document's CSP `form-action` allows submitting to `url`.
    pub(crate) fn allows_form_action(&self, url: &Url) -> bool {
        self.csp.allows_form_action(url, &self.origin_url, false)
    }

    /// What this document says about a navigation it starts to the `blob:` URL `url` (see
    /// [`BlobNav::start`]), under its policy in force now.
    fn blob_navigation(&mut self, url: &Url) -> BlobNav {
        let observed = self
            .script
            .as_ref()
            .map(crate::frame_script::FrameScript::observed_csp);
        let csp = Arc::clone(self.in_force.update(observed, &self.document));
        let creator = BlobCreator {
            origin: self.origin.clone(),
            origin_url: self.origin_url.clone(),
            base: self.base.clone(),
            csp,
            referrer_policy: self.referrer_policy,
        };
        BlobNav::start(url, creator, self.policy.as_ref(), self.blobs.as_ref())
    }

    /// The submitting side of a form navigation from this document (no body yet).
    pub(crate) fn form_source(&self) -> FrameForm {
        FrameForm {
            body: None,
            origin: self.origin.clone(),
            csp: Arc::clone(&self.csp),
            url: self.origin_url.clone(),
        }
    }

    pub(crate) fn boundary_generation(&self) -> u64 {
        self.images.generation()
    }
    /// The link the focused element would follow on Enter, with the iframes down to this frame
    /// (see [`FrameSet::focused_link`]).
    fn focused_link(&self) -> Option<FrameLink> {
        let node = self.document.focus()?;
        let (a, url) = self.link_node(node)?;
        let el = self.document.element(a)?;
        let href = el.attr("href").unwrap_or("").trim();
        Some(FrameLink {
            path: self.path.clone(),
            node: a,
            target: el
                .attr("target")
                .map(|t| t.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned())
                .or_else(|| crate::submit::base_target(&self.document)),
            referrer: referrer::navigation_referrer(
                &self.document,
                a,
                &self.referrer_url,
                self.referrer_policy,
            )
            .map(|b| *b),
            fragment_only: href.starts_with('#'),
            url,
        })
    }

    /// The scroll layer the scroll keys move on a compositor with this document focused, whose
    /// own scroll layer is `own`: that of the innermost box the user scrolls around its focused
    /// element, else its own, when the element lets the keys through (no form control,
    /// `<summary>` or editable element), every such box is a scroll layer in it, the document
    /// is not in design mode and no listener of its context may cancel `keydown` or
    /// `keypress`. With the CSS px of PageDown there.
    fn compositor_key_box(&self, own: NodeId) -> Option<(NodeId, f32)> {
        if self.document.design_mode()
            || self
                .script
                .as_ref()
                .is_some_and(|s| s.blocks_keys(&self.document))
        {
            return None;
        }
        // A form control lets through what it does not take (`Page::keys_taken`).
        if let Some(f) = self.document.focus()
            && (crate::details::disclosure_for_key(&self.document, f).is_some()
                || self.document.edit_host(f).is_some())
        {
            return None;
        }
        let chain = self.key_scroll_chain();
        let layer = match chain.first() {
            None => own,
            Some(first) => {
                if !chain.iter().all(|n| self.layered.contains_key(n)) {
                    return None;
                }
                *self.layered.get(first)?
            }
        };
        Some((layer, self.key_page_px(&chain)))
    }

    /// The user-scrollable (vertically) containers around the focused element, innermost first.
    fn key_scroll_chain(&self) -> Vec<NodeId> {
        let Some(focus) = self.document.focus() else {
            return Vec::new();
        };
        let mut chain = self.container_chain(focus, false);
        chain.retain(|n| self.scrollers.get(n).is_some_and(|c| c.user_y));
        chain
    }

    /// The distance of a page-size key scroll: 90% of the innermost container's height, else
    /// of the frame's viewport.
    fn key_page_px(&self, chain: &[NodeId]) -> f32 {
        let h = chain
            .first()
            .and_then(|n| self.scrollers.get(n))
            .map_or(self.size.height, |c| c.port.height);
        h * 0.9
    }

    /// Scrolls `chain` (innermost first) and then this frame by `dy`. Returns the part nobody
    /// took and whether anything moved.
    fn key_scroll_by(&mut self, chain: &[NodeId], dy: f32) -> (f32, bool) {
        let before = self.offsets.clone();
        let before_scroll = (self.scroll_x, self.scroll_y);
        let mut rest = dy;
        let mut changed = false;
        for &n in chain {
            let Some(c) = self.scrollers.get(&n).copied() else {
                continue;
            };
            let (ox, oy) = self.offset(n);
            if rest != 0.0 && c.user_y {
                if crate::scroll::moves(oy, c.max_y(), rest) {
                    let to = c.clamp((ox, oy + rest));
                    if to != (ox, oy) {
                        self.set_offset(n, to);
                        rest = 0.0;
                        changed = true;
                    }
                } else if crate::scroll::overscroll_of(&self.styles, n).1
                    != OverscrollBehavior::Auto
                {
                    rest = 0.0;
                }
            }
            if rest == 0.0 {
                break;
            }
        }
        if rest != 0.0 && self.user_scrolls().1 {
            let max = self.max_scroll();
            let to = (self.scroll_y + rest).clamp(0.0, max);
            if to != self.scroll_y {
                self.scroll_y = to;
                rest = 0.0;
                changed = true;
            }
        }
        if self.snap_after_scroll(&before, before_scroll) {
            changed = true;
        }
        if changed {
            self.stale = true;
        }
        (rest, changed)
    }

    /// The user-scrollable (horizontally) containers around the focused element, innermost
    /// first.
    fn key_scroll_chain_x(&self) -> Vec<NodeId> {
        let Some(focus) = self.document.focus() else {
            return Vec::new();
        };
        let mut chain = self.container_chain(focus, false);
        chain.retain(|n| self.scrollers.get(n).is_some_and(|c| c.user_x));
        chain
    }

    /// Scrolls `chain` (innermost first) and then this frame by `dx`. Returns the part nobody
    /// took and whether anything moved.
    fn key_scroll_by_x(&mut self, chain: &[NodeId], dx: f32) -> (f32, bool) {
        let before = self.offsets.clone();
        let before_scroll = (self.scroll_x, self.scroll_y);
        let mut rest = dx;
        let mut changed = false;
        for &n in chain {
            let Some(c) = self.scrollers.get(&n).copied() else {
                continue;
            };
            let (ox, oy) = self.offset(n);
            if rest != 0.0 && c.user_x {
                if crate::scroll::moves(ox, c.max_x(), rest) {
                    let to = c.clamp((ox + rest, oy));
                    if to != (ox, oy) {
                        self.set_offset(n, to);
                        rest = 0.0;
                        changed = true;
                    }
                } else if crate::scroll::overscroll_of(&self.styles, n).0
                    != OverscrollBehavior::Auto
                {
                    rest = 0.0;
                }
            }
            if rest == 0.0 {
                break;
            }
        }
        if rest != 0.0 && self.user_scrolls().0 {
            let to = (self.scroll_x + rest).clamp(0.0, self.max_scroll_x());
            if to != self.scroll_x {
                self.scroll_x = to;
                rest = 0.0;
                changed = true;
            }
        }
        if self.snap_after_scroll(&before, before_scroll) {
            changed = true;
        }
        if changed {
            self.stale = true;
        }
        (rest, changed)
    }

    /// Home / End: the innermost container of `chain` jumps to its start or end (no
    /// chaining); without one this frame does. Returns whether anything moved.
    fn key_scroll_edge(&mut self, chain: &[NodeId], end: bool) -> bool {
        let before_offsets = self.offsets.clone();
        let before_scroll = (self.scroll_x, self.scroll_y);
        let Some(&n) = chain.first() else {
            let to = if end { self.max_scroll() } else { 0.0 };
            if to == self.scroll_y || !self.user_scrolls().1 {
                return false;
            }
            self.scroll_y = to;
            let mut changed = true;
            if self.snap_after_scroll(&before_offsets, before_scroll) {
                changed = true;
            }
            self.stale |= changed;
            return changed;
        };
        let Some(c) = self.scrollers.get(&n).copied() else {
            return false;
        };
        let before = self.offset(n);
        let to = c.clamp((before.0, if end { c.max_y() } else { 0.0 }));
        if to == before {
            return false;
        }
        self.set_offset(n, to);
        let mut changed = true;
        if self.snap_after_scroll(&before_offsets, before_scroll) {
            changed = true;
        }
        self.stale |= changed;
        changed
    }

    /// Snaps the frame's containers whose offset changed since `before`; returns whether
    /// an offset changed.
    fn snap_containers(&mut self, before: &NodeMap<(f32, f32)>, directional: bool) -> bool {
        crate::scroll::snap_offsets(
            &self.snaps,
            &self.scrollers,
            &mut self.offsets,
            before,
            directional,
        )
    }

    /// Snaps the frame's containers and its own viewport whose scroll changed since `before`
    /// (the viewport from `before_scroll`), directional; returns whether anything changed.
    fn snap_after_scroll(
        &mut self,
        before: &NodeMap<(f32, f32)>,
        before_scroll: (f32, f32),
    ) -> bool {
        let mut changed = self.snap_containers(before, true);
        let after = (self.scroll_x, self.scroll_y);
        if before_scroll != after {
            let snapped = self.snaps.snap(None, before_scroll, after, true);
            let x = snapped.0.clamp(0.0, self.max_scroll_x());
            let y = snapped.1.clamp(0.0, self.max_scroll());
            if x != self.scroll_x || y != self.scroll_y {
                self.scroll_x = x;
                self.scroll_y = y;
                changed = true;
            }
        }
        changed
    }

    /// Sets the offset of `n` (clamped, zero dropped). The caller marks the frame stale.
    fn set_offset(&mut self, n: NodeId, to: (f32, f32)) -> Option<(f32, f32)> {
        let c = self.scrollers.get(&n)?;
        let to = c.clamp(to);
        if to == (0.0, 0.0) {
            self.offsets.remove(&n);
        } else {
            self.offsets.insert(n, to);
        }
        Some(to)
    }

    /// The colour under the document in an iframe whose used colour scheme is dark or not. A
    /// document that paints none lets the page show through (CSS Color Adjust 1 §2.2), unless
    /// its own scheme is the other one: its text would not stand out from the page.
    fn canvas(&self, dark: bool) -> lode_css::Color {
        let own = (self.document.document_element())
            .and_then(|root| self.styles.get(root))
            .map_or_else(Default::default, |s| s.color_scheme);
        match self.list.background {
            c if c.is_transparent() && own.uses_dark() != dark => own.canvas(),
            c => c,
        }
    }

    /// The px the frame viewport's optimal viewing region is inset by: the root element's
    /// `scroll-padding` (percentages of the frame viewport's width and height).
    fn viewport_padding(&self) -> Edges<f32> {
        self.document
            .document_element()
            .and_then(|root| self.styles.get(root))
            .map_or(Edges::all(0.0), |s| Edges {
                top: crate::scroll::padding_px(s.scroll_padding.top.clone(), self.size.height),
                right: crate::scroll::padding_px(s.scroll_padding.right.clone(), self.size.width),
                bottom: crate::scroll::padding_px(
                    s.scroll_padding.bottom.clone(),
                    self.size.height,
                ),
                left: crate::scroll::padding_px(s.scroll_padding.left.clone(), self.size.width),
            })
    }

    /// Scrolls the scroll containers around `node` so that `rect` (its box in unscrolled
    /// layout coordinates) becomes visible in each, with the least movement or aligned to the
    /// top (`top`). Returns the rect in the scrolled document space (before this frame's own
    /// scroll), like `View::reveal_in_containers` for the page.
    fn reveal_in_containers(&mut self, node: NodeId, rect: Rect, top: bool) -> Rect {
        let chain = self.container_chain(node, true);
        let offsets: Vec<(f32, f32)> = chain.iter().map(|&n| self.offset(n)).collect();
        let mut cur = crate::scroll::snap_area(&self.styles, node, rect);
        for o in &offsets {
            cur.x -= o.0;
            cur.y -= o.1;
        }
        let mut changed = false;
        for (i, &n) in chain.iter().enumerate() {
            let Some(c) = self.scrollers.get(&n).copied() else {
                continue;
            };
            let region = crate::scroll::viewing_region(&self.styles, &c);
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
                crate::scroll::delta(cur.x, cur.width, port.x, port.width, false)
            } else {
                0.0
            };
            let ddy = if c.scrolls_y {
                crate::scroll::delta(cur.y, cur.height, port.y, port.height, top)
            } else {
                0.0
            };
            let old = self.offset(n);
            let mut new = self
                .set_offset(n, (old.0 + ddx, old.1 + ddy))
                .unwrap_or(old);
            if new != old {
                let snapped = c.clamp(self.snaps.snap(Some(n), old, new, false));
                if snapped != new {
                    new = self.set_offset(n, snapped).unwrap_or(new);
                }
            }
            cur.x -= new.0 - old.0;
            cur.y -= new.1 - old.1;
            changed |= new != old;
        }
        if changed {
            self.stale = true;
        }
        cur
    }

    /// Scrolls this frame (with the least movement, on each axis) so that `rect` (see
    /// [`FrameDoc::reveal_in_containers`]) is in the viewport, inset by the root element's
    /// `scroll-padding`; a rect larger than that region is aligned to its start edge.
    fn scroll_into_view(&mut self, rect: Rect) {
        let pad = self.viewport_padding();
        let p_top = self.scroll_y + pad.top;
        let p_bottom = self.scroll_y + self.size.height - pad.bottom;
        let h = (p_bottom - p_top).max(0.0);
        let (top, bottom) = (rect.y, rect.y + rect.height);
        let dy = if top < p_top || rect.height > h {
            top - p_top
        } else if bottom > p_bottom {
            bottom - p_bottom
        } else {
            0.0
        };
        let p_left = self.scroll_x + pad.left;
        let p_right = self.scroll_x + self.size.width - pad.right;
        let w = (p_right - p_left).max(0.0);
        let (left, right) = (rect.x, rect.x + rect.width);
        let dx = if left < p_left || rect.width > w {
            left - p_left
        } else if right > p_right {
            right - p_right
        } else {
            0.0
        };
        if dy.is_finite() && dy != 0.0 {
            self.scroll_y = (self.scroll_y + dy).clamp(0.0, self.max_scroll());
            self.stale = true;
        }
        if dx.is_finite() && dx != 0.0 {
            self.scroll_x = (self.scroll_x + dx).clamp(0.0, self.max_scroll_x());
            self.stale = true;
        }
        let snapped = self
            .snaps
            .snap_nearest(None, (self.scroll_x, self.scroll_y));
        let x = snapped.0.clamp(0.0, self.max_scroll_x());
        let y = snapped.1.clamp(0.0, self.max_scroll());
        if x != self.scroll_x || y != self.scroll_y {
            self.scroll_x = x;
            self.scroll_y = y;
            self.stale = true;
        }
    }

    /// Scrolls the containers and the frame so that `node`'s box `rect` is in the viewport.
    fn reveal_stop(&mut self, node: NodeId, rect: Rect) {
        let cur = self.reveal_in_containers(node, rect, false);
        self.scroll_into_view(cur);
    }

    pub(crate) fn list_option(&self, node: NodeId, y: f32) -> Option<NodeId> {
        self.with_paint_tree(|tree| {
            crate::forms::list_option(&self.document, &self.styles, tree, node, y + self.scroll_y)
        })
    }

    pub(crate) fn range_style(&self, node: NodeId) -> Option<&lode_css::ComputedStyle> {
        self.styles.get(node)
    }

    pub(crate) fn range_at(&self, node: NodeId, (x, y): (f32, f32)) -> Option<f64> {
        self.with_paint_tree(|tree| {
            crate::forms::range_at(
                &self.document,
                tree,
                node,
                (x + self.scroll_x, y + self.scroll_y),
            )
        })
    }

    pub(crate) fn field_point(&self, node: NodeId, (x, y): (f32, f32)) -> Option<(usize, usize)> {
        self.with_paint_tree(|tree| {
            crate::forms::field_point(
                &self.document,
                tree,
                node,
                x + self.scroll_x,
                y + self.scroll_y,
            )
        })
    }

    /// The content box of the text control `node` in this frame's viewport coordinates (the
    /// scroll offsets of the field's own and ancestor containers applied, the frame's own
    /// scroll subtracted).
    pub(crate) fn field_content_rect_vp(&self, node: NodeId) -> Option<Rect> {
        self.with_paint_tree(|tree| crate::forms::field_content_rect(tree, node))
            .map(|r| Rect {
                x: r.x - self.scroll_x,
                y: r.y - self.scroll_y,
                ..r
            })
    }

    /// The char offsets of the point `(x, y)` (this frame's viewport coordinates) clamped to
    /// the content box of the text control `node`.
    pub(crate) fn field_point_clamped(
        &self,
        node: NodeId,
        (x, y): (f32, f32),
    ) -> Option<(usize, usize)> {
        self.with_paint_tree(|tree| {
            let content = crate::forms::field_content_rect(tree, node)?;
            let (px, py) =
                crate::forms::clamp_to_rect((x + self.scroll_x, y + self.scroll_y), content);
            crate::forms::field_point(&self.document, tree, node, px, py)
        })
    }

    /// Scrolls the text control `node` (its own scroll container) by `(dx, dy)`, clamped.
    /// Returns whether the offset changed; marks the frame stale.
    pub(crate) fn scroll_field_by(&mut self, node: NodeId, dx: f32, dy: f32) -> bool {
        if !(dx.is_finite() && dy.is_finite()) {
            return false;
        }
        let Some(c) = self.scrollers.get(&node).copied() else {
            return false;
        };
        let before = self.offset(node);
        let to = c.clamp((before.0 + dx, before.1 + dy));
        if to == before {
            return false;
        }
        self.set_offset(node, to);
        self.stale = true;
        true
    }

    /// Moves the caret of the text control `node` to `caret`, clearing the preferred column;
    /// stores whether the next paint must reveal it. Returns whether the caret changed.
    pub(crate) fn set_field_caret(&mut self, node: NodeId, caret: usize, reveal: bool) -> bool {
        if self.document.focus() != Some(node) {
            return false;
        }
        let changed = self.document.control_caret(node) != caret;
        if changed {
            self.document.set_control_caret(node, caret);
            self.vertical_goal = None;
        }
        if changed || self.reveal_field != reveal {
            self.reveal_field = reveal;
            self.stale = true;
        }
        changed
    }

    /// Calls `f` with this frame's layout as painted (its scroll containers and sticky boxes
    /// applied), so positions match what the frame painted and hit tested.
    fn with_paint_tree<R>(&self, f: impl FnOnce(&LayoutTree) -> R) -> R {
        let scrolled = (!self.offsets.is_empty())
            .then(|| lode_layout::apply_scroll(&self.layout, &self.offsets));
        let tree = scrolled.as_ref().unwrap_or(&self.layout);
        if self.has_viewport_effects {
            let at = Point {
                x: self.scroll_x,
                y: self.scroll_y,
            };
            f(&lode_layout::apply_sticky(tree, at))
        } else {
            f(tree)
        }
    }

    /// Sets (or clears) the selection and repaints the display list at the next refresh.
    /// Returns whether it changed.
    fn set_selection(&mut self, sel: Option<Selection>) -> bool {
        if self.selection == sel {
            return false;
        }
        self.selection = sel;
        self.stale = true;
        true
    }

    /// Sets (or clears) the highlight marks of the layout from the selection.
    fn apply_selection_marks(&mut self) {
        if self.selection.is_none() && !self.selection_marked {
            return;
        }
        let marks = self.selection.map_or_else(Vec::new, |sel| {
            selection::compute_marks(&self.document, &self.styles, &self.layout, sel)
        });
        self.selection_marked = marks.iter().any(Option::is_some);
        selection::apply_marks(&mut self.layout, &marks);
    }

    /// Sets (or clears) the frame's share of the page's find and repaints the display list at
    /// the next refresh. Returns whether it changed.
    fn set_find(&mut self, find: Option<crate::find::LocalFind>) -> bool {
        if self.find == find {
            return false;
        }
        self.find = find;
        self.stale = true;
        true
    }

    /// Makes `index` the active match of the frame's find. Returns whether it changed.
    fn set_find_active(&mut self, index: Option<usize>) -> bool {
        let Some(find) = self.find.as_mut() else {
            return false;
        };
        if find.active() == index {
            return false;
        }
        find.set_active(index);
        self.stale = true;
        true
    }

    /// Sets (or clears) the find marks of the layout from the frame's share of the find.
    fn apply_find_marks(&mut self) {
        if self.find.is_none() && !self.find_marked {
            return;
        }
        let marks = self.find.as_ref().map_or_else(Vec::new, |local| {
            crate::find::compute_marks(&self.document, &self.styles, &self.layout, local)
        });
        self.find_marked = marks.iter().any(|m| !m.is_empty());
        crate::find::apply_marks(&mut self.layout, &marks);
    }

    /// The text node and box (unscrolled layout coordinates) of the start of the frame's
    /// active match (see the `find` module).
    pub(crate) fn find_target(&self) -> Option<(NodeId, Rect)> {
        let find = self.find.as_ref()?;
        crate::find::target(&self.document, &self.styles, &self.layout, find)
    }

    /// The line y of the start of each `(key, node, start)` of `stops` in the frame's painted
    /// layout (see the `find` module).
    pub(crate) fn line_ys(&self, stops: &[(usize, NodeId, usize)]) -> Vec<Option<f32>> {
        self.with_paint_tree(|tree| crate::find::line_ys(&self.document, &self.styles, tree, stops))
    }

    /// The frame's document, styles, layout and nested frames.
    pub(crate) fn parts(&self) -> (&Document, &lode_css::StyledDocument, &LayoutTree, &FrameSet) {
        (&self.document, &self.styles, &self.layout, &self.frames)
    }

    /// The frame's hit targets and scroll offsets, for the `visible` module.
    pub(crate) fn hits_and_scroll(&self) -> (&lode_paint::HitMap, (f32, f32)) {
        (&self.hits, (self.scroll_x, self.scroll_y))
    }

    /// How far each box of the frame is scrolled.
    pub(crate) fn offsets(&self) -> &NodeMap<(f32, f32)> {
        &self.offsets
    }

    /// The document's URL as its scripts know it, `pushState()` included.
    pub(crate) fn location(&self) -> Option<Url> {
        self.script.as_ref()?.location()
    }

    /// The document's URL and its base URL.
    pub(crate) fn urls(&self) -> (&Url, &Url) {
        (&self.url, &self.base)
    }

    /// The text of the frame's selection (see the `selection` module).
    fn selection_text(&self) -> String {
        match self.selection {
            Some(sel) => selection::selection_text(&self.document, &self.styles, &self.layout, sel),
            None => String::new(),
        }
    }

    /// All selectable text of this frame, document order first to last.
    fn select_all_range(&self) -> Option<Selection> {
        selection::select_all_range(&self.document, &self.styles, &self.layout)
    }

    /// Whether the frame's selection is not collapsed and the text under the painted point
    /// `(x, y)` (in the frame's document px) lies within it, ends included.
    fn selection_contains(&self, x: f32, y: f32) -> bool {
        let Some(sel) = self.selection else {
            return false;
        };
        let region = self.hit_region(x, y);
        self.with_paint_tree(|tree| {
            selection::selection_contains(&self.document, &self.styles, tree, region, sel, x, y)
        })
    }

    /// What a pointer at the painted point `(x, y)` of this frame selects (see
    /// [`selection::pick_selection`]).
    fn pick_selection(
        &self,
        x: f32,
        y: f32,
        aim: selection::Aim,
        clicks: u32,
    ) -> Option<Selection> {
        let region = match aim {
            selection::Aim::Nearest => None,
            _ => self.hit_region(x, y),
        };
        self.with_paint_tree(|tree| {
            selection::pick_selection(
                &self.document,
                &self.styles,
                tree,
                region,
                (x, y),
                aim,
                clicks,
            )
        })
    }

    /// The union of the boxes, fragments and text of each element of `wanted`.
    pub(crate) fn element_rects(&self, wanted: &NodeSet) -> NodeMap<Rect> {
        match &self.layout.root {
            Some(root) => crate::keyboard::element_rects(&self.document, wanted, root),
            None => Default::default(),
        }
    }

    /// This frame's one element's rect (see [`FrameDoc::element_rects`]).
    fn element_rect(&self, node: NodeId) -> Option<Rect> {
        self.element_rects(&FromIterator::from_iter([node]))
            .get(&node)
            .copied()
    }

    /// Records this frame's Tab stops, at the position of the `<iframe>` that holds it.
    fn tab_candidates(&self, out: &mut Vec<(Vec<NodeId>, NodeId, i32)>, path: &mut Vec<NodeId>) {
        let doc = &self.document;
        for n in doc.flat_descendants(doc.root()) {
            crate::keyboard::tab_candidate(
                doc,
                &self.styles,
                n,
                path,
                out,
                self.frames.is_remote(n),
            );
            if let Some(slot) = self.frames.slots.get(&n)
                && slot.rendered
                && let Some(frame) = &slot.doc
            {
                path.push(n);
                frame.tab_candidates(out, path);
                path.pop();
            }
        }
    }

    /// Hands `event` to the context of the frame document at `site`, with that document's URL.
    pub(crate) fn deliver(
        site: &mut impl shared::Site,
        target: lode_js::dom::HostTarget,
        event: &lode_js::dom::HostEvent,
    ) -> Option<(crate::frame_script::Delivery, Url)> {
        use crate::frame_script::Delivery;
        let url = site.doc()?.url.clone();
        let delivery =
            site.lend(|script, document, layout| script.deliver(document, layout, target, event));
        let delivery = match delivery {
            Some((
                Delivery::Done {
                    allowed, events, ..
                },
                mutated,
            )) => Delivery::Done {
                allowed,
                mutated,
                events,
            },
            Some((other, _)) => other,
            None => Delivery::Gone,
        };
        Some((delivery, url))
    }

    /// Parses, styles and lays out `loaded` for a viewport of `size`; the display list is built
    /// by the first [`FrameDoc::refresh`].
    fn build(
        source: &Source,
        mut loaded: Loaded,
        owner: &Owner<'_>,
        (path, sandbox): (Vec<NodeId>, Sandbox),
        size: Size,
        cx: &mut SyncCx<'_>,
    ) -> FrameDoc {
        let env = cx.env;
        let inherits = !matches!(source, Source::Url(_));
        // A `blob:` document (only ever resolved in its creator's own store, see `load_blob`;
        // for a link or form navigation `owner` carries the creator's fields) takes its
        // creator's origin, CSP, Referrer Policy, policy URL and base URL fallback, as `srcdoc` does: never an origin parsed
        // from the URL string, and no CSP of its own to escape the creator's. Only its
        // reported URL (`FrameHit::url`) is the `blob:` URL.
        let blob = matches!(source, Source::Url(u) if u.scheme() == "blob");
        let inherits_policy = inherits || blob;
        let origin_url = if inherits_policy {
            owner.origin_url.clone()
        } else {
            loaded.url.clone()
        };
        let fallback_base = if inherits_policy {
            owner.base.clone()
        } else {
            loaded.url.clone()
        };
        // A `blob:` document has no referrer source (Fetch strips local schemes), and neither
        // has a `srcdoc` or `about:blank` document inside one: every request and navigation
        // it makes sends no `Referer`, whatever its Referrer Policy (`<meta>` or attribute).
        let referrer_url = if blob {
            loaded.url.clone()
        } else if inherits {
            owner.referrer_url.clone()
        } else {
            origin_url.clone()
        };
        let fetcher = early::transport(env.fetcher.as_ref(), &referrer_url);
        let origin = if sandbox.active && !sandbox.same_origin {
            lode_net::Origin::opaque()
        } else if inherits_policy {
            owner.origin.clone()
        } else {
            lode_net::Origin::of(&loaded.url)
        };
        // A frame runs scripts when the engine does, the sandbox allows it, the document is
        // HTML and the page's count of scripted frames is not reached.
        let script_net = env.script.as_ref().filter(|_| {
            !loaded.xml
                && sandbox.allows_scripts()
                && cx.scripted < crate::frame_script::MAX_SCRIPTED_FRAMES
        });
        // Reflect the existing frame policy in CSS without granting any permissions.
        let environment = lode_css::Environment {
            scripting: script_net.is_some(),
            ..env.environment
        };
        // What scripts made of the frame before the page took it in, if it is still what the
        // frame shows.
        let early = match (&env.windows, owner.window, path.last()) {
            (Some(tree), Some(parent), Some(&iframe)) => {
                crate::windows::WindowTree::take_early(tree, (parent, iframe))
            }
            _ => None,
        };
        let early = early.filter(|early| {
            matches!(source, Source::Blank) && script_net.is_some() && early.sandbox == sandbox
        });
        let mut paused = None;
        let options = lode_html::ParserOptions {
            scripting: script_net.is_some(),
            srcdoc: matches!(source, Source::Srcdoc { .. }),
            ..Default::default()
        };
        cx.scripted += usize::from(script_net.is_some());
        let mut document = match script_net {
            Some(_) if early.is_some() => early
                .as_ref()
                .map(early::Early::document)
                .unwrap_or_default(),
            Some(_) => {
                let (document, rest) = crate::script_parse::begin(&loaded.html, options);
                paused = rest;
                document
            }
            None if options.srcdoc => {
                lode_html::parse_document_with_options(&loaded.html, options).document
            }
            None => crate::net::parse_source(&loaded.html, loaded.xml, &loaded.url).document,
        };
        document.set_charset(loaded.encoding.name());
        details::ensure_exclusivity(&mut document);
        // `about:blank`, `about:srcdoc` and `blob:` documents keep the policies of their parent.
        let header_csp = if inherits_policy {
            owner.csp.clone()
        } else {
            loaded.csp
        };
        let (early_window, early_script, early_sheets) = match early {
            Some(early) => {
                let (window, script, sheets) = early.into_parts();
                (Some(window), Some(script), Some(sheets))
            }
            None => (None, None, None),
        };
        // The frame's window, when the page runs scripts (see the `windows` module).
        let window = match (&env.windows, owner.window, path.last()) {
            _ if early_window.is_some() => early_window,
            (Some(tree), Some(parent), Some(&iframe)) => {
                Some(crate::windows::WindowTree::register(
                    tree,
                    Some((parent, iframe)),
                    (origin.clone(), loaded.url.clone()),
                ))
            }
            _ => None,
        };
        // A frame's requests are third-party unless same-site with the top-level page.
        let top_level = owner.chain.first();
        let base = base_url::document_base(&document, &fallback_base);
        // The frame's own sheet cache, kept for its scripts' CSSOM (see `frame_script`). Its
        // requests (like those of the frame's images and fonts) carry the document's real
        // origin, not that of `origin_url`: a sandboxed frame without `allow-same-origin` sends
        // `Origin: null` and nothing it loads is same-origin with it.
        let sheet_state = early_sheets.unwrap_or_else(|| {
            let mut sheet_cache = stylesheets::SheetCache::new(&origin_url, None);
            sheet_cache.encoding = loaded.encoding;
            sheet_cache.set_origin(origin.clone());
            crate::frame_script::FrameSheets::shared(sheet_cache, base.clone(), origin.clone())
        });
        sheet_state.borrow_mut().base = base.clone();
        let services = script_net.and_then(|_| early::Services::of(env));
        let mut ahead = None;
        let mut script = early_script.or_else(|| {
            let side = early::Side {
                services: services.as_ref()?,
                window: window.as_ref(),
                fetcher: fetcher.clone(),
                above: owner.origins,
                top_level,
                origin: &origin,
                sandbox,
                urls: (origin_url.clone(), loaded.url.clone(), referrer_url.clone()),
                csp: header_csp.clone(),
                referrer_policy: loaded.referrer_policy,
                referrer: loaded.referrer.clone(),
                encoding: loaded.encoding,
                name: std::mem::take(&mut loaded.name),
            };
            let script = side.script(sheet_state.clone());
            let pooled = env.net.is_some();
            if pooled && paused.is_some() {
                ahead = crate::preload::Scan::new(&loaded.html, &header_csp, false);
            }
            Some(script.with_parser(paused.take(), &document, pooled))
        });
        if let Some(script) = script.as_mut() {
            script.set_environment(environment);
        }
        let blobs = script
            .as_ref()
            .and_then(crate::frame_script::FrameScript::blob_store);
        // `blob:` sheets resolve in the frame document's own store, like its images.
        sheet_state.borrow_mut().cache.blobs = blobs.clone().map(|store| (store, origin.clone()));
        let csp = Arc::new(csp::document_csp(&document, header_csp));
        csp::apply_to_document(&csp, &mut document);
        // With scripts a `<meta>` can come later: the CSP the policy checks is then swapped.
        let (policy, live_csp) = csp::wrap(&csp, env.policy.clone(), script.is_some());
        let in_force = csp::InForce::new(Arc::clone(&csp), live_csp);
        let referrer_policy = referrer::document_policy(&document, loaded.referrer_policy);
        // Sheets the build has no budget left for, and every sheet after the build, are
        // fetched on the worker pool with the frame's fetcher, policy (its CSP in force) and
        // top-level URL; `FrameSet::apply_sheet` takes the results.
        let mut sheet_net = env.sheet_net.clone();
        sheet_net.fetcher = fetcher.clone();
        sheet_net.policy = policy.clone();
        sheet_net.top_level = top_level.cloned();
        sheet_state.borrow_mut().cache.set_net(sheet_net);
        // In `LoadMode::Deferred` (frames fetched on the pool) every `http(s)` sheet goes to the
        // pool, so building a frame never waits for one (a script can insert a frame at any
        // time); in `LoadMode::Immediate` the build fetches them inline within the budget.
        let mode = if env.net.is_some() {
            stylesheets::FetchMode::Async
        } else {
            stylesheets::FetchMode::Inline(cx.remaining().unwrap_or(Duration::ZERO))
        };
        let sheet_services = &stylesheets::SheetServices {
            document_url: &origin_url,
            top_level_url: top_level,
            base_url: &base,
            allow_file: env.allow_file,
            fetcher: fetcher.as_ref(),
            policy: policy.as_ref(),
            referrer_policy,
            csp: &csp,
            document_encoding: loaded.encoding,
        };
        let mut state = sheet_state.borrow_mut();
        let cache = &mut state.cache;
        let collected = stylesheets::author_sheets(&document, sheet_services, cache, mode);
        // The files that the rest of the document names, unless its policy will be another.
        if let (Some(scan), Some(script)) = (ahead.filter(|s| *s.csp == *csp), &mut script) {
            stylesheets::preload_links(&scan.document, &scan.links, sheet_services, cache);
            script.preload(&scan, &origin_url);
        }
        drop(state);
        let (author, blocked_sheets) = (collected.sheets, collected.newly_blocked);
        let viewport = viewport_of(size, env.dpr);
        let top_url = owner.chain.first().cloned();
        let mut image_net = env.image_net.clone();
        image_net.fetcher = fetcher.clone();
        image_net.policy = policy.clone();
        image_net.top_url = top_url.clone();
        image_net.origin = Some(origin.clone());
        // `blob:` images resolve in the frame document's own store (that of its script Fetch
        // host), never the page's or another frame's; none without scripting.
        image_net.blobs = script
            .as_ref()
            .and_then(crate::frame_script::FrameScript::blob_store)
            .map(|store| (store, origin.clone()));
        let mut images = images::load_with_policy(
            &document,
            &origin_url,
            &base,
            env.allow_file,
            (viewport, environment),
            (Some(image_net), referrer_policy),
            None,
        );
        // The frame's own faces (a fork of the engine's: the page's web faces are not shared).
        let mut font_net = env.font_net.clone();
        font_net.fetcher = fetcher.clone();
        font_net.policy = policy.clone();
        font_net.top_url = top_url;
        font_net.origin = Some(origin.clone());
        // `blob:` fonts resolve in the frame document's own store, never the page's.
        font_net.blobs = script
            .as_ref()
            .and_then(crate::frame_script::FrameScript::blob_store)
            .map(|store| (store, origin.clone()));
        let mut fonts = fonts::PageFonts::for_frame(
            cx.fonts,
            &origin_url,
            env.allow_file,
            (Some(font_net), referrer_policy),
        );
        fonts.connect(script.as_ref().map(|s| s.font_registry()));
        let mut layout_cache = lode_layout::LayoutCache::new();
        let mut sheets: Vec<&Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(author.iter());
        let mut transitions = lode_css::Transitions::new();
        // Script can query :target even without any author styles.
        let tracks_target = script.is_some() || author.iter().any(|s| s.uses_target_state());
        if tracks_target {
            let target = loaded
                .url
                .fragment()
                .filter(|f| !f.is_empty())
                .and_then(|f| crate::fragment::indicated_element(&document, f));
            document.set_target(target);
        }
        let (styles, mut layout) = style_with_fonts(
            &document,
            &sheets,
            &mut fonts,
            (viewport, environment, size),
            (&mut layout_cache, &images.by_node),
            (&mut transitions, cx.now, lode_css::StyledDocument::new(0)),
        );
        cx.counts.full += 1;
        images.touch_inline();
        images::load_backgrounds(&mut images, &document, &layout);
        let shapes = images::load_shapes(&mut images, &layout);
        if shapes || images::take_content(&mut images, &layout) {
            layout = lode_layout::layout_with_images(
                &document,
                &styles,
                &fonts.ctx,
                size,
                Some(&layout_cache),
                &images.by_node,
            )
            .0;
        }
        for _ in 0..images::MAX_AUTO_SIZES_LAYOUTS {
            if !images.update_auto_sizes(&document, &layout) {
                break;
            }
            layout = lode_layout::layout_with_images(
                &document,
                &styles,
                &fonts.ctx,
                size,
                Some(&layout_cache),
                &images.by_node,
            )
            .0;
        }
        let pointer_rules = author.iter().any(|s| s.uses_pointer_state());
        let mut chain = owner.chain.to_vec();
        chain.push(without_fragment(&loaded.url));
        let mut origins = owner.origins.to_vec();
        origins.push(origin.clone());
        if let (Some(script), Some(window), Some(services)) = (&script, &window, services) {
            window.set_nursery(early::Nursery {
                services,
                sandbox,
                origin: origin.clone(),
                origin_url: origin_url.clone(),
                referrer_url: referrer_url.clone(),
                fallback_base: fallback_base.clone(),
                policy: script.host.policy_so_far(),
                referrer_policy: loaded.referrer_policy,
                chain: chain.clone(),
                origins: origins.clone(),
            });
        }
        if script.is_some() {
            // From here on a script's change is recorded, so the frame is laid out again.
            document.enable_mutation_log();
        }
        let sheet_generation = sheet_state.borrow().cache.generation();
        let header = loaded.refresh.as_deref();
        let refresh = refresh::discover(&document, &loaded.url, &base, header);
        let mut frame = FrameDoc {
            url: loaded.url,
            origin_url,
            referrer_url,
            fetcher,
            origin,
            sandbox,
            scrolls: true,
            notified: false,
            accepts_refresh: refresh.is_none(),
            refresh,
            parsing: script.as_ref().is_some_and(|s| s.parsing()),
            unscripted_load: script.is_none() && window.is_some(),
            quiet: false,
            script,
            window,
            blobs,
            base,
            fallback_base,
            csp,
            in_force,
            policy,
            referrer_policy,
            document,
            encoding: loaded.encoding,
            author,
            sheet_generation,
            blocked_sheets,
            sheets: sheet_state,
            images,
            fonts,
            styles,
            transitions,
            layout,
            layout_cache,
            size,
            dpr: env.dpr,
            environment,
            scroll_x: 0.0,
            scroll_y: 0.0,
            has_viewport_effects: false,
            scrollers: Default::default(),
            snaps: Default::default(),
            scroll_order: Vec::new(),
            offsets: Default::default(),
            list: lode_paint::DisplayList {
                background: lode_css::Color::TRANSPARENT,
                items: Vec::new(),
            },
            hits: lode_paint::HitMap::default(),
            frames: FrameSet::default(),
            chain,
            origins,
            depth: owner.depth + 1,
            path,
            stale: true,
            layered: Default::default(),
            as_layer: false,
            pointer_rules,
            tracks_target,
            restyle: false,
            dirty: crate::dirty::DirtySet::default(),
            show_scrollbars: env.show_scrollbars,
            bars: Vec::new(),
            overlay: 0,
            selection: None,
            selection_marked: false,
            field_marked: None,
            hover_option: None,
            hover_option_marked: None,
            reveal_field: false,
            vertical_goal: None,
            find: None,
            find_marked: false,
            laid_out: true,
            unsampled: true,
            counted: RestyleCounts::default(),
        };
        frame.refresh_scroll();
        if frame.unscripted_load && frame.load_ready() {
            frame.notify_parent();
        }
        frame
    }

    /// Takes in what a document has from the parse alone, if the parser went on.
    fn read_parsed(&mut self) {
        if !self.parsing {
            return;
        }
        let policy = referrer::document_policy(&self.document, self.referrer_policy);
        self.referrer_policy = policy;
        self.images.set_referrer_policy(policy);
        self.fonts.set_referrer_policy(policy);
        self.parsing = self.script.as_ref().is_some_and(|s| s.parsing());
        if !self.parsing && self.tracks_target {
            let fragment = self.url.fragment().map(str::to_owned);
            self.update_target(fragment.as_deref());
        }
    }

    /// Sets `:hover` or `:active` to `node`, when an author sheet mentions it. Returns
    /// whether the document changed (it must then be restyled).
    fn set_pointer(&mut self, state: PointerKind, node: Option<NodeId>) -> bool {
        let mut changed = false;
        if state == PointerKind::Hover {
            let row = node.filter(|&n| crate::forms::is_list_box_option(&self.document, n));
            if self.hover_option != row {
                self.hover_option = row;
                self.stale = true;
                changed = true;
            }
        }
        if self.pointer_rules {
            let restyled = match state {
                PointerKind::Hover => self.document.set_hover(node),
                PointerKind::Active => self.document.set_active(node),
            };
            if restyled {
                self.restyle = true;
                changed = true;
            }
        }
        changed
    }

    /// Updates the document's `:target` element to the one `fragment` names (`None` for no
    /// fragment, an empty one or one that names nothing) for script and style queries.
    /// Returns whether the target changed (the frame must then be restyled).
    fn update_target(&mut self, fragment: Option<&str>) -> bool {
        if !self.tracks_target {
            return false;
        }
        let wanted = fragment
            .filter(|f| !f.is_empty())
            .and_then(|f| crate::fragment::indicated_element(&self.document, f));
        if self.document.set_target(wanted) {
            self.restyle = true;
            true
        } else {
            false
        }
    }

    /// The iframe lost its box: nothing in the document has focus, a selection or a find match.
    fn leave(&mut self) {
        self.set_focus(None, FocusBy::Script(None));
        self.set_selection(None);
        self.set_find(None);
        self.frames.clear_focus();
        self.frames.clear_selection();
        self.frames.set_finds(&[]);
    }

    /// Sets the focused element (see [`Document::focus_by`]). Returns whether the document
    /// changed (it must then be restyled).
    fn set_focus(&mut self, node: Option<NodeId>, by: FocusBy) -> bool {
        if self.document.focus_by(node, by) {
            self.restyle = true;
            true
        } else {
            false
        }
    }

    /// Recomputes the scroll containers, the snap positions and the sticky flag from `layout`
    /// and re-clamps the offsets (unknown containers and zero offsets are dropped).
    fn refresh_scroll(&mut self) {
        self.has_viewport_effects = lode_layout::has_viewport_effects(&self.layout);
        let list = lode_layout::scroll_containers(&self.layout);
        self.scroll_order = list.iter().map(|c| c.node).collect();
        self.scrollers = list.into_iter().map(|c| (c.node, c)).collect();
        let scrollers = &self.scrollers;
        self.offsets.retain(|n, off| match scrollers.get(n) {
            Some(c) => {
                *off = c.clamp(*off);
                *off != (0.0, 0.0)
            }
            None => false,
        });
        self.snaps = crate::scroll::build_snaps(
            &self.styles,
            &self.document,
            &self.layout,
            scrollers,
            (self.size.width, self.size.height),
            true,
        );
        if self.author.iter().any(|s| s.has_scroll_state_queries()) {
            let view = crate::ScrollView {
                scroll_x: self.scroll_x,
                scroll_y: self.scroll_y,
                offsets: Some(&self.offsets),
                snaps: Some(&self.snaps),
            };
            let current = crate::container_sizes(&self.document, &self.styles, &self.layout, view);
            if self
                .styles
                .container_sizes()
                .is_none_or(|old| *old != current)
            {
                self.dirty.restyle_all();
            }
        }
    }

    fn offset(&self, node: NodeId) -> (f32, f32) {
        self.offsets.get(&node).copied().unwrap_or((0.0, 0.0))
    }

    /// The scroll containers among the ancestors-or-self of `node` (`strict`: ancestors only),
    /// innermost first.
    fn container_chain(&self, node: NodeId, strict: bool) -> Vec<NodeId> {
        let doc = &self.document;
        let mut out = Vec::new();
        let mut cur = if strict {
            doc.flat_parent(node)
        } else {
            Some(node)
        };
        while let Some(n) = cur {
            if self.scrollers.contains_key(&n) {
                out.push(n);
            }
            cur = doc.flat_parent(n);
        }
        out
    }

    fn max_scroll(&self) -> f32 {
        lode_layout::scroll_range(self.layout.document_height, self.size.height)
    }

    /// See [`lode_layout::viewport_user_scrolls`] and [`scrolls`].
    fn user_scrolls(&self) -> (bool, bool) {
        if !self.scrolls {
            return (false, false);
        }
        lode_layout::viewport_user_scrolls(&self.document, &self.styles)
    }

    fn max_scroll_x(&self) -> f32 {
        lode_layout::scroll_range(self.layout.document_width, self.size.width)
    }

    /// Whether this document or one of its frames has running transitions or queued
    /// transition events.
    fn animating(&self) -> bool {
        self.transitions.running() > 0 || self.transitions.has_events() || self.frames.animating
    }

    /// Resizes to `size` if it changed, synchronises the frames inside and rebuilds the display
    /// list when something changed. Returns whether the display list was rebuilt.
    fn refresh(&mut self, size: Size, cx: &mut SyncCx<'_>) -> bool {
        // A `<meta>` policy a script inserted applies to the loads below and is inherited by
        // the frames created below.
        let observed = self
            .script
            .as_ref()
            .map(crate::frame_script::FrameScript::observed_csp);
        let csp = Arc::clone(self.in_force.update(observed, &self.document));
        let log = self
            .script
            .as_mut()
            .map(crate::frame_script::FrameScript::take_log)
            .unwrap_or_default();
        cx.counts.full += std::mem::take(&mut self.counted.full);
        cx.counts.incremental += std::mem::take(&mut self.counted.incremental);
        if let (Some(script), Some(window), Some(tree)) =
            (&mut self.script, &self.window, &cx.env.windows)
        {
            script.write_frames(window.id(), tree);
        }
        if self.update(size, log, cx)
            && let Some(script) = self.script.as_mut()
        {
            script.set_environment(self.environment);
        }
        let mut frames = std::mem::take(&mut self.frames);
        let owner = Owner {
            origin: &self.origin,
            sandbox: self.sandbox,
            origin_url: &self.origin_url,
            referrer_url: &self.referrer_url,
            base: &self.base,
            csp: &csp,
            policy: self.policy.as_ref(),
            referrer_policy: self.referrer_policy,
            chain: &self.chain,
            origins: &self.origins,
            depth: self.depth,
            path: &self.path,
            window: self.window.as_ref().map(crate::windows::WindowHandle::id),
            blobs: self.blobs.as_ref(),
        };
        self.stale |= frames.sync(&self.layout, &self.document, &owner, cx);
        self.laid_out |= frames.take_laid_out();
        self.frames = frames;
        if !self.stale {
            return false;
        }
        self.rebuild_paint();
        true
    }

    /// Brings styles and layout up to date for a viewport of `size`, given what the document's
    /// scripts changed (`batch`). Returns whether the viewport or the environment changed.
    /// Also the part of [`FrameDoc::refresh`] that a layout query of the frame's script needs.
    fn update(
        &mut self,
        size: Size,
        mut batch: lode_dom::MutationBatch,
        cx: &mut SyncCx<'_>,
    ) -> bool {
        let environment = lode_css::Environment {
            scripting: self.environment.scripting,
            ..cx.env.environment
        };
        let resized =
            size != self.size || self.dpr != cx.env.dpr || self.environment != environment;
        if resized {
            self.size = size;
            self.dpr = cx.env.dpr;
            self.environment = environment;
            self.images.reselect(
                &self.document,
                viewport_of(size, self.dpr),
                self.environment,
            );
        }
        // A CSSOM mutation of a link sheet: the author sheets are collected again.
        let mut sheets_changed = std::mem::take(&mut self.sheets.borrow_mut().dirty);
        // Besides the scripts' changes, the pointer or focus state the log records.
        if self.document.has_pending_mutations() {
            let more = self.document.take_mutations();
            self.transitions.note_mutations(&more);
            batch.overflowed |= more.overflowed;
            batch.records.extend(more.records);
        }
        let mutated = batch.overflowed || !batch.records.is_empty();
        if mutated {
            self.dirty.absorb(&self.document, &self.styles, &batch);
            // A changed `<base>` re-resolves links, images and sheets (the `<base>` mutation
            // itself dirtied the sheets), as on the page.
            if base_url::affects(&batch) {
                let base = base_url::document_base(&self.document, &self.fallback_base);
                if base != self.base {
                    self.images.set_base(&base);
                    self.sheets.borrow_mut().base = base.clone();
                    self.base = base;
                }
            }
            if self.accepts_refresh && refresh::affects(&batch) {
                self.refresh = refresh::discover(&self.document, &self.url, &self.base, None);
                self.accepts_refresh = self.refresh.is_none();
            }
        }
        // A `<style>` or `<link>` inserted, removed or changed, or adopted sheets changed
        // (the dirty set's sheet bit, as for the page): the author sheets are collected again.
        sheets_changed |= self.dirty.sheets_dirty();
        if sheets_changed {
            self.collect_sheets(cx.env);
            // The sheets may have started (or stopped) styling `:target`: set the target from
            // the URL fragment (or forget it).
            let fragment = self.url.fragment().map(str::to_owned);
            if self.update_target(fragment.as_deref()) {
                let more = self.document.take_mutations();
                if !more.records.is_empty() || more.overflowed {
                    self.dirty.absorb(&self.document, &self.styles, &more);
                }
            }
        }
        let full = std::mem::take(&mut self.restyle) || resized || sheets_changed;
        // As on the page: a script may have inserted an `<img>`, changed a source (a `blob:`
        // URL can only exist once the frame's scripts ran) or set one on a detached image,
        // and a detached image may have been collected. A full restyle syncs anyway.
        if !full
            && ((mutated && images::affects(&self.document, &batch))
                || self.images.lost_detached_image(&self.document))
        {
            self.images.sync(&self.document);
        }
        if !full
            && mutated
            && let Some((_, svgs)) = images::affects_svg(&self.document, &batch)
        {
            self.images.touch_inline_in(svgs);
            self.dirty.relayout(&self.document);
        }
        if full {
            self.dirty.clear();
            self.restyle_all(cx);
        } else if !self.dirty.is_clean() {
            self.restyle_dirty(cx);
        }
        resized
    }

    /// Starts the lazy images that are near the frame's viewport.
    fn load_near_images(&mut self) {
        let scrolled = (!self.offsets.is_empty())
            .then(|| lode_layout::apply_scroll(&self.layout, &self.offsets));
        let layout = scrolled.as_ref().unwrap_or(&self.layout);
        let boxes = crate::boxes::Boxes::default();
        let nodes = (&self.document, &self.styles, &*self.fonts.ctx);
        let size = (self.size.width, self.size.height);
        if self.images.load_near(size, |n| {
            crate::cssom::viewport_box(nodes, (layout, &boxes), (self.scroll_x, self.scroll_y), n)
        }) {
            self.dirty.relayout(&self.document);
        }
    }

    /// Styles and lays out the whole document again (a load, a resize, a sheet change, or what
    /// an incremental restyle cannot handle), deciding its transitions with the replaced styles
    /// as the before-change styles.
    fn restyle_all(&mut self, cx: &mut SyncCx<'_>) {
        // The text the page searches may have moved: it searches it again (see the `find`
        // module).
        self.laid_out = true;
        // A script may have inserted an `<img>` or changed a source (a `blob:` URL can only
        // exist once the frame's scripts ran).
        self.images.sync(&self.document);
        let viewport = viewport_of(self.size, self.dpr);
        let mut sheets: Vec<&Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(self.author.iter());
        let old = std::mem::replace(&mut self.styles, lode_css::StyledDocument::new(0));
        (self.styles, self.layout) = style_with_fonts(
            &self.document,
            &sheets,
            &mut self.fonts,
            (viewport, self.environment, self.size),
            (&mut self.layout_cache, &self.images.by_node),
            (&mut self.transitions, cx.now, old),
        );
        cx.counts.full += 1;
        self.images.touch_inline();
        self.after_layout();
    }

    /// What follows every layout of the document: its background images, scroll containers
    /// and clamped scroll offsets, and a display list to rebuild.
    fn after_layout(&mut self) {
        self.images.place_inline();
        images::load_backgrounds(&mut self.images, &self.document, &self.layout);
        let shapes = images::load_shapes(&mut self.images, &self.layout);
        if shapes || images::take_content(&mut self.images, &self.layout) {
            self.layout = lode_layout::layout_with_images(
                &self.document,
                &self.styles,
                &self.fonts.ctx,
                self.size,
                Some(&self.layout_cache),
                &self.images.by_node,
            )
            .0;
        }
        for _ in 0..images::MAX_AUTO_SIZES_LAYOUTS {
            if !self.images.update_auto_sizes(&self.document, &self.layout) {
                break;
            }
            self.layout = lode_layout::layout_with_images(
                &self.document,
                &self.styles,
                &self.fonts.ctx,
                self.size,
                Some(&self.layout_cache),
                &self.images.by_node,
            )
            .0;
        }
        self.refresh_scroll();
        self.scroll_x = self.scroll_x.clamp(0.0, self.max_scroll_x());
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
        self.stale = true;
    }

    /// Restyles only what `dirty` records, as the page's rendering update does (see
    /// `flush_page`): the incremental restyle, then the transitions its style changes start or
    /// cancel (`transitions::settle`), then a layout, or only the display list for a paint-only
    /// change. Falls back to [`FrameDoc::restyle_all`] where the page restyles in full.
    fn restyle_dirty(&mut self, cx: &mut SyncCx<'_>) {
        self.layout_cache.forget_nodes(&self.dirty.take_text());
        let restyle = self.dirty.needs_restyle();
        let everything = self.dirty.restyle_everything();
        let layout_needed = self.dirty.needs_layout();
        let roots = self.dirty.take_roots();
        let redraw = self.dirty.needs_redraw();
        let drawn = self.dirty.take_canvases();
        self.dirty.clear();
        let viewport = viewport_of(self.size, self.dpr);
        let mut sheets: Vec<&Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(self.author.iter());
        let mut outcome = if everything {
            None
        } else if roots.is_empty() {
            (!restyle && (!layout_needed || self.styles.container_sizes().is_some()))
                .then(lode_css::RestyleOutcome::default)
        } else {
            lode_css::restyle_animated_with_environment(
                &self.document,
                &sheets,
                viewport,
                &mut self.styles,
                &roots,
                &fonts::FontUnits::new(&self.fonts.ctx),
                self.transitions.overrides(),
                &self.environment,
            )
        };
        // As on the page: the styles are final when the containers keep their sizes.
        let mut laid_out = false;
        if let Some(o) = &mut outcome
            && self.styles.container_sizes().is_some()
            && (layout_needed || o.kind >= lode_css::ChangeKind::Layout)
        {
            laid_out = true;
            let inputs = crate::transitions::RestyleInputs {
                doc: &self.document,
                sheets: &sheets,
                viewport,
                fonts: &fonts::FontUnits::new(&self.fonts.ctx),
                environment: self.environment,
            };
            let holds = crate::settle_container_sizes(
                &inputs,
                self.transitions.overrides(),
                crate::ScrollView {
                    scroll_x: self.scroll_x,
                    scroll_y: self.scroll_y,
                    offsets: Some(&self.offsets),
                    snaps: Some(&self.snaps),
                },
                (&mut self.styles, &mut self.layout, o),
                |styles| {
                    lode_layout::layout_with_images(
                        &self.document,
                        styles,
                        &self.fonts.ctx,
                        self.size,
                        Some(&self.layout_cache),
                        &self.images.by_node,
                    )
                    .0
                },
            );
            if !holds {
                outcome = None;
            }
            drop(sheets);
            self.laid_out = true;
            self.after_layout();
            sheets = vec![lode_css::user_agent_stylesheet()];
            sheets.extend(self.author.iter());
        }
        if let Some(o) = &mut outcome {
            let inputs = crate::transitions::RestyleInputs {
                doc: &self.document,
                sheets: &sheets,
                viewport,
                fonts: &fonts::FontUnits::new(&self.fonts.ctx),
                environment: self.environment,
            };
            match crate::transitions::settle(
                &inputs,
                &mut self.styles,
                &mut self.transitions,
                cx.now,
            ) {
                crate::transitions::Settled::Unchanged => {}
                crate::transitions::Settled::Restyled(t) => {
                    laid_out &= t.kind == lode_css::ChangeKind::None;
                    o.add(t);
                }
                crate::transitions::Settled::RestyleAll => outcome = None,
            }
        }
        let Some(o) = outcome else {
            // As on the page: a restyle that gave up (or text edits alone, which may change a
            // `dir=auto` direction) restyles everything; a document with container queries is
            // never only laid out again.
            if restyle
                || !roots.is_empty()
                || lode_css::needs_container_pass(&self.document, &sheets)
            {
                drop(sheets);
                self.restyle_all(cx);
            } else {
                drop(sheets);
                self.relayout();
            }
            return;
        };
        cx.counts.incremental += 1;
        let svgs = images::restyled_svgs(&self.document, &o.changes);
        self.images.touch_inline_in(svgs);
        if !layout_needed
            && o.kind < lode_css::ChangeKind::Layout
            && let Some(shown) =
                lode_layout::place_canvases(&mut self.layout, &self.document, &drawn)
        {
            if o.kind == lode_css::ChangeKind::None {
                self.stale |= !shown.is_empty() || redraw;
                return;
            }
            if let Some(boxes) = lode_layout::repaint_styles(
                &mut self.layout,
                &self.document,
                &self.styles,
                &o.painted,
            ) {
                if !crate::scroll::refresh_moved(
                    &self.layout,
                    &boxes,
                    &mut self.scrollers,
                    &mut self.offsets,
                    (&self.snaps, &self.author, false),
                ) {
                    self.refresh_scroll();
                }
                self.scroll_x = self.scroll_x.clamp(0.0, self.max_scroll_x());
                self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
                self.stale = true;
                return;
            }
        }
        // A restyle may start using a family that has a declared `@font-face`: then the whole
        // document is restyled and laid out with it.
        if o.kind >= lode_css::ChangeKind::Layout
            && self.fonts.update(&sheets, viewport, &self.environment)
        {
            drop(sheets);
            self.layout_cache = lode_layout::LayoutCache::new();
            self.restyle_all(cx);
            return;
        }
        drop(sheets);
        if !laid_out {
            self.relayout();
            if !crate::container_sizes_hold(
                &self.document,
                &self.styles,
                &self.layout,
                crate::ScrollView {
                    scroll_x: self.scroll_x,
                    scroll_y: self.scroll_y,
                    offsets: Some(&self.offsets),
                    snaps: Some(&self.snaps),
                },
            ) {
                self.restyle_all(cx);
            }
        }
    }

    /// See [`FrameSet::debug_check`].
    fn debug_check(&self) -> Result<(), String> {
        if !self.dirty.is_clean() {
            return Err("changes are waiting for a refresh".into());
        }
        let mut sheets: Vec<&Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(self.author.iter());
        {
            let none = lode_css::ContainerSizes::new();
            let full = lode_css::compute_styles_with_environment(
                &self.document,
                &sheets,
                viewport_of(self.size, self.dpr),
                self.styles.container_sizes().unwrap_or(&none),
                &fonts::FontUnits::new(&self.fonts.ctx),
                self.transitions.overrides(),
                &self.environment,
            );
            if let Some((node, what, _)) = self.styles.first_difference(&full, &self.document) {
                let name = self.document.element(node).map_or("?", |e| e.name.as_str());
                return Err(format!(
                    "the kept {what} of <{name}> (node {}) differ from a full cascade",
                    node.index()
                ));
            }
        }
        let mut expected = lode_layout::layout_with_images(
            &self.document,
            &self.styles,
            &self.fonts.ctx,
            self.size,
            None,
            &self.images.by_node,
        )
        .0;
        // The kept tree includes the painter's selection marks. Recreate
        // them on fresh fragments before comparing positions and text.
        if self.field_marked.is_some() {
            crate::forms::mark_field(&self.document, &self.styles, &mut expected, &mut None);
        }
        crate::forms::mark_option_hover(&mut expected, self.hover_option, &mut None);
        if self.layout != expected {
            return Err(format!(
                "the kept layout differs from a layout from scratch: {}",
                crate::first_debug_difference(&self.layout, &expected)
            ));
        }
        Ok(())
    }

    /// Lays the document out again with its current styles.
    fn relayout(&mut self) {
        self.laid_out = true;
        self.layout = lode_layout::layout_with_images(
            &self.document,
            &self.styles,
            &self.fonts.ctx,
            self.size,
            Some(&self.layout_cache),
            &self.images.by_node,
        )
        .0;
        self.after_layout();
    }

    /// Collects the author sheets again from the document and the frame's own sheet cache (the
    /// CSSOM's replacement text included; links no longer in the document lose theirs), under
    /// the same checks as at the build: the build-time CSP for `<style>` elements (as the page),
    /// the policy in force (its `<meta>` cell, updated by `refresh`) for links, the frame's
    /// origin, `blob:` store and caps. An `http(s)` sheet not in the cache is fetched on the
    /// worker pool, never on this thread: it applies when it arrives
    /// ([`FrameSet::apply_sheet`]).
    fn collect_sheets(&mut self, env: &FrameEnv) {
        let mut sheets = self.sheets.borrow_mut();
        let collected = stylesheets::author_sheets(
            &self.document,
            &self.sheet_services(&self.base, env.allow_file),
            &mut sheets.cache,
            stylesheets::FetchMode::Async,
        );
        self.author = collected.sheets;
        self.blocked_sheets.extend(collected.newly_blocked);
        self.pointer_rules = self.author.iter().any(|s| s.uses_pointer_state());
        self.tracks_target =
            self.script.is_some() || self.author.iter().any(|s| s.uses_target_state());
        self.layout_cache = lode_layout::LayoutCache::new();
    }

    /// What the document's sheets are loaded with, `base` the document base URL.
    fn sheet_services<'a>(
        &'a self,
        base: &'a Url,
        allow_file: bool,
    ) -> stylesheets::SheetServices<'a> {
        stylesheets::SheetServices {
            document_url: &self.origin_url,
            top_level_url: self.chain.first(),
            base_url: base,
            allow_file,
            fetcher: self.fetcher.as_ref(),
            policy: self.policy.as_ref(),
            referrer_policy: self.referrer_policy,
            csp: &self.csp,
            document_encoding: self.encoding,
        }
    }

    /// A refresh discovers images, imported sheets and fonts under the current base and
    /// policy. Wait for that pass as well as the loaders: an arrived sheet can start another
    /// fetch even when every queue is momentarily empty.
    /// Notes that the document's scripts run in `turn`, if they have not yet. Returns whether
    /// its load event waited for nothing before.
    pub(crate) fn take_turn(&mut self, turn: u64) -> Option<bool> {
        let ready = self.load_ready();
        let script = self.script.as_mut().filter(|s| s.last_turn != turn)?;
        script.last_turn = turn;
        Some(ready)
    }

    /// Whether nothing holds up the `load` event any more, which is still to come. The frames in the
    /// document do until each has had its own, and its element the event for that.
    fn load_ready(&self) -> bool {
        let load = crate::script::Pending::Load;
        (self.unscripted_load || self.script.as_ref().is_some_and(|s| s.load_due()))
            && !self.restyle
            && self.frames.pending_count(load) == 0
            && self.frames.pending_scripts(load) == 0
            && self.window.as_ref().is_none_or(|w| !w.awaits_iframe_load())
            && self.dirty.is_clean()
            && self.images.pending_load() == 0
            && self.fonts.pending() == 0
            && self
                .sheets
                .try_borrow()
                .is_ok_and(|s| !s.dirty && s.cache.pending() == 0)
    }

    fn notify_parent(&mut self) {
        self.notified = true;
        self.unscripted_load = false;
        if let Some(window) = &self.window
            && !self.quiet
        {
            window.iframe_loaded();
        }
    }

    fn rebuild_paint(&mut self) {
        if self.images.any_put_off() {
            self.load_near_images();
        }
        if std::mem::take(&mut self.reveal_field)
            && let Some(n) = self.document.focus()
            && crate::forms::is_text_control(&self.document, n)
            && let Some(to) =
                crate::forms::reveal_offset(&self.document, &self.layout, n, self.offset(n))
        {
            self.set_offset(n, to);
        }
        self.apply_selection_marks();
        crate::forms::mark_field(
            &self.document,
            &self.styles,
            &mut self.layout,
            &mut self.field_marked,
        );
        let mut hover_marked = self.hover_option_marked;
        crate::forms::mark_option_hover(&mut self.layout, self.hover_option, &mut hover_marked);
        self.hover_option_marked = hover_marked;
        self.apply_find_marks();
        // Scrolled containers first (their content moves), then the sticky boxes, whose
        // scrollport is the frame's viewport at its own scroll offset. The containers that are
        // scroll layers stay unscrolled: the paint moves them in their groups.
        let layers = self.layers();
        let offsets: NodeMap<(f32, f32)> = self
            .offsets
            .iter()
            .filter(|(n, _)| !layers.contains_key(n))
            .map(|(n, o)| (*n, *o))
            .collect();
        let scrolled =
            (!offsets.is_empty()).then(|| lode_layout::apply_scroll(&self.layout, &offsets));
        let tree = scrolled.as_ref().unwrap_or(&self.layout);
        let at = Point {
            x: self.scroll_x,
            y: self.scroll_y,
        };
        // In a scroll group of its own, the sticky boxes that follow the frame's scroll are
        // painted in sticky groups the compositor moves with it.
        let (sticky, shifts) = match (self.has_viewport_effects, self.as_layer) {
            (false, _) => (None, NodeMap::default()),
            (true, true) => {
                match lode_layout::viewport_for_compositor_in(tree, at, &|_| false, &|n| {
                    layers.contains_key(&n)
                }) {
                    Some((t, shifts)) => (Some(t), shifts),
                    None => (
                        Some(lode_layout::viewport_for_paint(tree, at)),
                        NodeMap::default(),
                    ),
                }
            }
            (true, false) => (
                Some(lode_layout::viewport_for_paint(tree, at)),
                NodeMap::default(),
            ),
        };
        let tree = sticky.as_ref().unwrap_or(tree);
        self.images
            .draw_inline(&self.document, &self.styles, &self.layout);
        (self.list, self.hits) = if layers.is_empty() && shifts.is_empty() {
            lode_paint::build_display_list_with_frames(
                tree,
                Some(&self.document),
                &self.images.backgrounds,
                &self.frames.paint_map(),
            )
        } else {
            lode_paint::build_display_list_with_layers(
                tree,
                Some(&self.document),
                &self.images.backgrounds,
                &self.frames.paint_map(),
                &shifts,
                &layers,
            )
        };
        if let Some(item) = crate::forms::caret_item(&self.document, &self.styles, tree) {
            let focus = self.document.focus();
            if focus.is_some_and(|f| scroll::pinned(&self.document, &self.styles, f)) {
                self.list.items.extend(scroll::pinned_item(item));
            } else {
                self.list.items.push(item);
            }
        }
        // The frame's bars are the last items, so they paint above everything in the frame
        // (nested frames included) and inside the clip the page paints the frame with. Their
        // geometry comes from the scrolled tree, so a container's port follows its ancestors'
        // scroll (and a sticky box's shift) as when it is painted.
        let scroll_frames = if self.show_scrollbars && !self.scroll_order.is_empty() {
            lode_layout::scroll_frames(tree)
        } else {
            Default::default()
        };
        let bars = self.compute_bars(&scroll_frames, &layers);
        let mut viewport_start = None;
        for b in &bars {
            if b.owner.is_none() && viewport_start.is_none() {
                viewport_start = Some(self.list.items.len());
            }
            b.items(&mut self.list.items);
        }
        self.overlay = viewport_start.map_or(0, |at| self.list.items.len() - at);
        self.bars = bars;
        self.stale = false;
        self.unsampled = true;
    }

    /// The scroll containers that take wheels, when each can be a scroll layer inside the
    /// document's own (see [`FrameSet::set_layers`]): `None` when one cannot, because it
    /// keeps a wheel it has no use for (`overscroll-behavior` with nothing to scroll), has a
    /// `background-attachment: local` layer, or holds the focused element (its caret is
    /// placed by the tree), or because a box inside it shows a bar its scroll groups cannot
    /// carry ([`crate::scroll::BarTree::bars_follow`]). A box inside a transform is a layer
    /// too: the compositor paints the frame's document as content then (`lode_gpu::plan`), and
    /// the view takes the wheels.
    fn inner_layers(&self) -> Option<Vec<NodeId>> {
        let mut out = Vec::new();
        let focus = self.document.focus();
        // The sticky boxes the rasterizer cannot place for their container's offset (see
        // `Page::scroll_layers`).
        let sticky: Vec<NodeId> = if self.has_viewport_effects {
            lode_layout::scroller_stickies(&self.layout)
                .into_iter()
                .filter(|st| {
                    !st.movable
                        || (st.sideways
                            && self
                                .scrollers
                                .get(&st.scroller)
                                .is_some_and(|c| c.max_x() > 0.0))
                        || self
                            .scrollers
                            .keys()
                            .any(|&c| self.document.flat_ancestors(c).any(|a| a == st.node))
                })
                .map(|st| st.node)
                .collect()
        } else {
            Vec::new()
        };
        if self.show_scrollbars {
            let none = NodeMap::default();
            let tree = crate::scroll::BarTree {
                document: &self.document,
                styles: &self.styles,
                scrollers: &self.scrollers,
                frames: &none,
                layers: &Default::default(),
            };
            let shows = |c: &ScrollContainer| {
                (c.user_x && (c.always_x || c.max_x() > 0.0))
                    || (c.user_y && (c.always_y || c.max_y() > 0.0))
            };
            if self
                .scrollers
                .values()
                .any(|c| shows(c) && !tree.bars_follow(c.node))
            {
                return None;
            }
        }
        for c in self.scrollers.values() {
            let scrolls = (c.user_x && c.max_x() > 0.0) || (c.user_y && c.max_y() > 0.0);
            let keeps = (c.user_x || c.user_y)
                && scroll::overscroll_of(&self.styles, c.node)
                    != (OverscrollBehavior::Auto, OverscrollBehavior::Auto);
            if !scrolls {
                if keeps {
                    return None;
                }
                continue;
            }
            let local = self.styles.get(c.node).is_none_or(|style| {
                style
                    .background_layers
                    .iter()
                    .any(|l| l.attachment == lode_css::BackgroundAttachment::Local)
            });
            let focused = focus.is_some_and(|f| {
                f == c.node || self.document.flat_ancestors(f).any(|a| a == c.node)
            });
            if local || focused || !c.max_x().is_finite() || !c.max_y().is_finite() {
                return None;
            }
            // A frame or a sticky box the rasterizer cannot move inside is placed by the tree.
            if self
                .frames
                .nodes()
                .chain(sticky.iter().copied())
                .any(|f| self.document.flat_ancestors(f).any(|a| a == c.node))
            {
                return None;
            }
            out.push(c.node);
        }
        // A frame inside that can be a scroll layer is one inside this document's; one that
        // cannot but may take a wheel needs the view.
        for f in self.frames.nodes() {
            if self.frames.scroll_layer(f).is_some() {
                out.push(f);
            } else if self.frames.may_take_wheels(f) {
                return None;
            }
        }
        Some(out)
    }

    /// The hit map's target at the document point `(x, y)`, its sticky and fixed groups moved
    /// for the frame's scroll.
    fn hit_region(&self, x: f32, y: f32) -> Option<lode_paint::HitRegion> {
        self.hits.hit_scrolled(
            x,
            y,
            Point {
                x: self.scroll_x,
                y: self.scroll_y,
            },
        )
    }

    /// Whether the document's sticky boxes, if any, let it be a scroll layer: those that follow
    /// its scroll can be moved by a compositor ([`lode_layout::compositor_sticky`]), with no
    /// frame, scroll container or focused element inside (placed by the tree), and none placed
    /// sideways while the document scrolls sideways. Those that follow a scroll container are
    /// placed for its offset, or keep it off the compositor ([`FrameDoc::inner_layers`]).
    /// `content-visibility: auto` boxes keep their contents in that paint.
    fn sticky_layers(&self) -> bool {
        if !self.has_viewport_effects {
            return true;
        }
        if self.max_scroll_x() > 0.0 && lode_layout::sideways_sticky(&self.layout) {
            return false;
        }
        let focus = self.document.focus();
        let placed = |n: NodeId| {
            self.frames.slots.contains_key(&n)
                || self.scrollers.contains_key(&n)
                || focus == Some(n)
        };
        lode_layout::compositor_sticky(&self.layout, &placed)
    }

    /// Whether a wheel over this document could scroll something in it (its own scroll, a
    /// container or a frame inside) or stop there.
    fn may_take_wheels(&self) -> bool {
        let user = self.user_scrolls();
        (user.1 && self.max_scroll() > 0.0)
            || (user.0 && self.max_scroll_x() > 0.0)
            || self.scrollers.values().any(|c| c.user_x || c.user_y)
            || self.frames.nodes().any(|f| self.frames.may_take_wheels(f))
    }

    /// The scroll groups of the containers and frames in [`FrameDoc::layered`] at their
    /// offsets, by container or iframe element, for the paint.
    fn layers(&self) -> NodeMap<lode_paint::ScrollLayer> {
        self.layered
            .iter()
            .filter_map(|(&n, &alias)| {
                let Some(c) = self.scrollers.get(&n) else {
                    let layer = self.frames.scroll_layer(n)?;
                    return Some((
                        n,
                        lode_paint::ScrollLayer {
                            node: alias,
                            ..layer
                        },
                    ));
                };
                let (x, y) = c.clamp(self.offset(n));
                Some((
                    n,
                    lode_paint::ScrollLayer {
                        node: alias,
                        offset: Point { x, y },
                        port: c.port,
                        max_x: if c.user_x { c.max_x() } else { 0.0 },
                        max_y: if c.user_y { c.max_y() } else { 0.0 },
                        chain: scroll::overscroll_of(&self.styles, n).1 == OverscrollBehavior::Auto,
                    },
                ))
            })
            .collect()
    }

    /// The frame's overlay scrollbars for the current layout, offsets and scroll offsets.
    ///
    /// A bar per axis for each of the frame's scroll containers whose `overflow` is `scroll` or
    /// that overflows with `auto`, with that container's `scrollbar-width` and
    /// `scrollbar-color`, then the frame's viewport bars: one at the right edge of the frame's
    /// content box when the frame's document is taller than the frame and one at its bottom edge
    /// when it is wider, with the root element's `scrollbar-width` and `scrollbar-color` (the
    /// page's rule and geometry throughout).
    fn compute_bars(
        &self,
        scroll_frames: &NodeMap<ScrollFrame>,
        layers: &NodeMap<lode_paint::ScrollLayer>,
    ) -> Vec<crate::scrollbar::Bar> {
        use crate::scrollbar::{Bar, MAX_SCROLLBAR_BOXES, Place, colors, make_bar, thickness_of};
        let mut bars: Vec<Bar> = Vec::new();
        if !self.show_scrollbars {
            return bars;
        }
        for node in self.scroll_order.iter().take(MAX_SCROLLBAR_BOXES) {
            let (Some(c), Some(f), Some(style)) = (
                self.scrollers.get(node),
                scroll_frames.get(node),
                self.styles.get(*node),
            ) else {
                continue;
            };
            let Some(thickness) = thickness_of(style.scrollbar_width) else {
                continue;
            };
            if f.transformed || crate::scrollbar::unseen(&self.document, &self.styles, *node) {
                continue;
            }
            let show_y = c.user_y && (c.always_y || c.max_y() > 0.0);
            let show_x = c.user_x && (c.always_x || c.max_x() > 0.0);
            let (ox, oy) = self.offset(*node);
            // In the scroll layers inside the frame's document, the bars are painted in their
            // groups, as the page's are.
            let (scrolls, clip) = if layers.is_empty() {
                (Default::default(), f.clip)
            } else {
                crate::scroll::BarTree {
                    document: &self.document,
                    styles: &self.styles,
                    scrollers: &self.scrollers,
                    frames: scroll_frames,
                    layers,
                }
                .bar_scrolls(*node)
                .unwrap_or((Default::default(), f.clip))
            };
            let at = Place {
                owner: Some(*node),
                port: f.port,
                clip,
                thickness,
                left: crate::scrollbar::left_gutter(style),
                top: crate::scrollbar::top_gutter(style),
                colors: colors(style.scrollbar_color),
            };
            let with = |b: Bar| Bar { scrolls, ..b };
            if show_y {
                bars.extend(make_bar(&at, true, show_x, oy, c.max_y()).map(with));
            }
            if show_x {
                bars.extend(make_bar(&at, false, show_y, ox, c.max_x()).map(with));
            }
        }
        // The viewport, on top of everything.
        let Some(style) = self
            .document
            .document_element()
            .and_then(|r| self.styles.get(r))
        else {
            return bars;
        };
        let Some(thickness) = thickness_of(style.scrollbar_width) else {
            return bars;
        };
        let (width, height) = (self.size.width, self.size.height);
        let (doc_w, doc_h) = (self.layout.document_width, self.layout.document_height);
        // The frame's viewport bars are stationary in the frame's viewport, which sits in the
        // document at its scroll offset: a bar is in document coordinates, so its port moves
        // with the frame's own scroll, like a container's port does with its ancestors'.
        let at = Place {
            owner: None,
            port: Rect {
                x: self.scroll_x,
                y: self.scroll_y,
                width,
                height,
            },
            clip: None,
            thickness,
            left: crate::scrollbar::left_gutter(style),
            top: crate::scrollbar::top_gutter(style),
            colors: colors(style.scrollbar_color),
        };
        let user = self.user_scrolls();
        let show_y = user.1 && doc_h > height && height > 0.0 && width > 0.0;
        let show_x = user.0 && doc_w > width && width > 0.0 && height > 0.0;
        if show_y {
            bars.extend(make_bar(&at, true, show_x, self.scroll_y, doc_h - height));
        }
        if show_x {
            bars.extend(make_bar(&at, false, show_y, self.scroll_x, doc_w - width));
        }
        bars
    }

    /// The frame's bar under the point `(x, y)` in the frame's document coordinates: its owner
    /// (`None`: the frame's viewport), its axis and the pointer's position along that axis.
    fn bar_at(&self, x: f32, y: f32) -> Option<(Option<NodeId>, bool, f32)> {
        if self.bars.is_empty() {
            return None;
        }
        // A container's bar is only hit where the container's content is what is visible under
        // the point (the page's rule): the bar of a container hidden behind a later sibling or
        // clipped away does not take a press.
        let under = self.hit_region(x, y).map(|r| {
            let mut node = Some(r.node);
            while let Some(n) = node {
                if self.document.element(n).is_some() {
                    return self.container_chain(n, false);
                }
                node = self.document.flat_parent(n);
            }
            Vec::new()
        });
        self.bars.iter().rev().find_map(|b| {
            // The point where the scroll layers the bar is in are not scrolled.
            let (x, y) = (x + b.moved().0, y + b.moved().1);
            if !crate::scrollbar::contains(b.track, x, y) {
                return None;
            }
            if let Some(owner) = b.owner {
                if !b.clip.is_none_or(|c| crate::scrollbar::contains(c, x, y)) {
                    return None;
                }
                if !under.as_ref().is_some_and(|chain| chain.contains(&owner)) {
                    return None;
                }
            }
            Some((b.owner, b.vertical, if b.vertical { y } else { x }))
        })
    }

    /// The element under the document point `(x, y)` of this frame (a nested frame's element
    /// when the point is inside one).
    fn hit_at(&self, x: f32, y: f32, depth: usize) -> Option<FrameHit> {
        let doc = &self.document;
        let region = self.hit_region(x, y);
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
            node = doc.flat_parent(n);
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
            scroll_x: self.scroll_x,
            scroll_y: self.scroll_y,
        })
    }

    /// See `ScriptNavigation::click_link_script`; nothing in a frame without scripts.
    pub(crate) fn click_link_script(&self, node: NodeId) -> bool {
        (self.script.as_ref()).is_some_and(|s| s.click_link_script(&self.document, node))
    }

    /// The nearest `<a href>` from `node` up and its followable URL (a `blob:` URL only
    /// navigates a frame, see `View::activate_frame_link`).
    fn link_node(&self, node: NodeId) -> Option<(NodeId, Url)> {
        let doc = &self.document;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(el) = doc.element(n)
                && (el.name == "a" || (el.name == "area" && doc.is_html_element(n)))
                && let Some(href) = el.attr("href")
            {
                return crate::charset::join(&self.base, href.trim(), doc)
                    .filter(|u| matches!(u.scheme(), "http" | "https" | "file" | "blob"))
                    .map(|u| (n, u));
            }
            if doc.is_element(n, "area") && doc.is_html_element(n) {
                return None;
            }
            cur = doc.flat_parent(n);
        }
        None
    }

    /// The element under the document point `(x, y)` of this frame (one of a nested frame when
    /// the point is inside one, with the iframes down to it pushed onto `path` and the point in
    /// its viewport in `client`). A point over no box is over the root element, as in
    /// [`FrameDoc::hit_at`].
    fn element_at(
        &self,
        x: f32,
        y: f32,
        path: &mut Vec<NodeId>,
        client: &mut (f32, f32),
    ) -> Option<NodeId> {
        let Some((node, local)) = self.hit_node(x, y) else {
            return self.document.document_element();
        };
        if self.frames.inside(node, local)
            && let Some(inner) = self.frames.element_at(node, local, path, client)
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
        let el = self.document.element(a)?;
        let href = el.attr("href").unwrap_or("").trim();
        Some(FrameLink {
            path: path.clone(),
            node: a,
            target: el
                .attr("target")
                .map(|t| t.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned())
                .or_else(|| crate::submit::base_target(&self.document)),
            referrer: referrer::navigation_referrer(
                &self.document,
                a,
                &self.referrer_url,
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
        self.update_target(Some(fragment));
        let y = crate::fragment::fragment_target(&self.document, &self.layout, fragment)
            .map_or(0.0, |(_, y)| y);
        let to = if y.is_finite() {
            y.clamp(0.0, self.max_scroll())
        } else {
            0.0
        };
        let snapped = self.snaps.snap_nearest(None, (self.scroll_x, to));
        let to = snapped.1.clamp(0.0, self.max_scroll());
        if to != self.scroll_y {
            self.scroll_y = to;
            self.rebuild_paint();
        }
    }

    /// The wheel at the document point `(x, y)`: a frame under the point first, then the
    /// scroll containers around the element under it (innermost first), then this frame
    /// (both axes). Returns the part of `(dx, dy)` nobody took.
    fn wheel_at(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> (f32, f32) {
        if !(dx.is_finite() && dy.is_finite()) {
            return (dx, dy);
        }
        let before = self.offsets.clone();
        let before_scroll = (self.scroll_x, self.scroll_y);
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
        let user = self.user_scrolls();
        if rest.0 != 0.0 && user.0 {
            let to = (self.scroll_x + rest.0).clamp(0.0, self.max_scroll_x());
            if to != self.scroll_x {
                self.scroll_x = to;
                moved = true;
                rest.0 = 0.0;
            }
        }
        if rest.1 != 0.0 && user.1 {
            let to = (self.scroll_y + rest.1).clamp(0.0, self.max_scroll());
            if to != self.scroll_y {
                self.scroll_y = to;
                moved = true;
                rest.1 = 0.0;
            }
        }
        if self.snap_after_scroll(&before, before_scroll) {
            moved = true;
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
            let (obs_x, obs_y) = scroll::overscroll_of(&self.styles, n);
            let mut to = (ox, oy);
            if rest_x != 0.0 && c.user_x {
                if scroll::moves(ox, c.max_x(), rest_x) {
                    to.0 = ox + rest_x;
                    rest_x = 0.0;
                } else if obs_x != OverscrollBehavior::Auto {
                    rest_x = 0.0;
                }
            }
            if rest_y != 0.0 && c.user_y {
                if scroll::moves(oy, c.max_y(), rest_y) {
                    to.1 = oy + rest_y;
                    rest_y = 0.0;
                } else if obs_y != OverscrollBehavior::Auto {
                    rest_y = 0.0;
                }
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
        (rest_x, rest_y)
    }

    pub(crate) fn event_position(
        &self,
        event: &mut lode_js::dom::HostEvent,
        target: NodeId,
        point: (f32, f32),
    ) {
        event.scroll = (self.scroll_x.into(), self.scroll_y.into());
        let look = (&self.document, &self.styles, &self.hits);
        event.offset =
            crate::dom_events::offset_in(look, target, point, (self.scroll_x, self.scroll_y));
    }

    /// The element under the document point and the point in its box, for nested frames.
    fn hit_node(&self, x: f32, y: f32) -> Option<(NodeId, (f32, f32))> {
        let r = self.hit_region(x, y)?;
        let doc = &self.document;
        let mut node = Some(r.node);
        while let Some(n) = node {
            if doc.element(n).is_some() {
                let local = (r.point.x - r.rect.x, r.point.y - r.rect.y);
                let area = crate::image_map::area_at(
                    doc,
                    &self.layout,
                    &crate::boxes::Boxes::default(),
                    n,
                    local,
                );
                return Some((area.unwrap_or(n), local));
            }
            node = doc.flat_parent(n);
        }
        None
    }
}

impl Page {
    /// The focusable elements Tab visits, in one sequence across the page and every frame's
    /// document: positive `tabindex` values first (ascending, ties in the document tree order
    /// across the page and its frames; a frame's focusables sit at its `<iframe>`), then `0`
    /// and links without `tabindex`, in that order. Elements whose style hides them or that
    /// have no box with an area are absent.
    pub(crate) fn tab_stops(&self) -> Vec<TabStop> {
        let mut raw: Vec<(Vec<NodeId>, NodeId, i32)> = Vec::new();
        self.tab_candidates(&mut raw);
        // A stable sort keeps tree order within one tabindex; zero goes last.
        raw.sort_by_key(|&(_, _, ti)| if ti == 0 { i64::MAX } else { i64::from(ti) });
        let mut wanted: HashMap<Vec<NodeId>, NodeSet> = HashMap::new();
        for (path, node, _) in &raw {
            wanted.entry(path.clone()).or_default().insert(*node);
        }
        let mut rects: HashMap<Vec<NodeId>, NodeMap<Rect>> = HashMap::new();
        for (path, nodes) in &wanted {
            let found = if path.is_empty() {
                self.element_rects(nodes)
            } else {
                match self.subframes.frame_at(path) {
                    Some(frame) => frame.element_rects(nodes),
                    None => Default::default(),
                }
            };
            rects.insert(path.clone(), found);
        }
        raw.into_iter()
            .filter_map(|(path, node, _)| {
                let rect = *rects.get(&path)?.get(&node)?;
                Some(TabStop { path, node, rect })
            })
            .collect()
    }

    /// Records the page's and every frame's Tab stops in document tree order (see
    /// [`Page::tab_stops`]).
    fn tab_candidates(&self, out: &mut Vec<(Vec<NodeId>, NodeId, i32)>) {
        let doc = &self.document;
        let mut path = Vec::new();
        for n in doc.flat_descendants(doc.root()) {
            crate::keyboard::tab_candidate(
                doc,
                &self.styles,
                n,
                &path,
                out,
                self.subframes.is_remote(n),
            );
            if let Some(slot) = self.subframes.slots.get(&n)
                && slot.rendered
                && let Some(frame) = &slot.doc
            {
                path.push(n);
                frame.tab_candidates(out, &mut path);
                path.pop();
            }
        }
    }
}

/// Styles and lays out `document` with the frame's faces, and again when the styles start using
/// a family with a declared `@font-face` whose face is there right away (`data:`, `file:`), as
/// the page does. `http(s)` faces arrive later ([`FrameSet::apply_font`]).
///
/// The frame's transitions are decided on the new styles, with `old` (the styles they replace)
/// as the before-change styles (see `crate::transitions`).
fn style_with_fonts(
    document: &Document,
    sheets: &[&Stylesheet],
    fonts: &mut fonts::PageFonts,
    (viewport, environment, size): (lode_css::Viewport, lode_css::Environment, Size),
    (cache, images): (&mut lode_layout::LayoutCache, &lode_layout::ImageMap),
    (transitions, now, mut old): (
        &mut lode_css::Transitions,
        Option<Instant>,
        lode_css::StyledDocument,
    ),
) -> (lode_css::StyledDocument, LayoutTree) {
    let run = |fonts: &fonts::PageFonts,
               cache: &lode_layout::LayoutCache,
               transitions: &mut lode_css::Transitions,
               old: &mut lode_css::StyledDocument| {
        let (styles, layout, _, _) = crate::style_and_layout_animated(
            document,
            sheets,
            &fonts.ctx,
            viewport,
            environment,
            size,
            None,
            (cache, images),
            crate::ScrollView::none(),
            crate::Anim::Live {
                transitions,
                now,
                old,
            },
        );
        (styles, layout)
    };
    let (styles, layout) = run(fonts, cache, transitions, &mut old);
    if fonts.update(sheets, viewport, &environment) {
        *cache = lode_layout::LayoutCache::new();
        let mut old = styles;
        return run(fonts, cache, transitions, &mut old);
    }
    (styles, layout)
}

fn viewport_of(size: Size, dpr: f32) -> lode_css::Viewport {
    lode_css::Viewport {
        width: size.width,
        height: size.height,
        device_pixel_ratio: dpr,
    }
}
