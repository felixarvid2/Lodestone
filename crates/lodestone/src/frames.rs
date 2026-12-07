//! `<iframe>`: nested documents in the same process (HTML §4.8.5, part 1).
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
//! canvas) and it has no frame hits; no error page is invented. The outcome is remembered per iframe and source, so a
//! rebuild of the display list never fetches again.
//!
//! Limits ([`MAX_FRAME_DEPTH`], [`MAX_FRAMES_PER_PAGE`], [`FETCH_BUDGET`]): a frame nested deeper
//! than [`MAX_FRAME_DEPTH`], or past the page's frame count, stays empty; a frame whose URL (after
//! redirects) equals the URL of one of its ancestors (the page included) stays empty.
//!
//! Network frames are fetched on the embedder thread while the page's layout is synchronised
//! (inside `pump`, `render` or a load), whatever the [`crate::LoadMode`], with [`FETCH_BUDGET`]
//! as the time budget of all fetches of one synchronisation together (a frame that finds the
//! budget gone stays empty). The frame's own `<link rel=stylesheet>` sheets and `@import`s load
//! the same way (`data:`, `file:` and, within the budget, `http(s)`).
//!
//! Input: [`crate::View::hit_test`] reports a point inside a frame's content box as a hit on the
//! `<iframe>` element, with the element inside the innermost frame in
//! [`crate::HitTestResult::frame`]; the wheel ([`crate::InputEvent::WheelAt`]) scrolls the
//! innermost frame under the pointer that can move in the wheel's direction, before the page.
//!
//! Link activation ([`crate::InputEvent::PointerDown`] and
//! [`crate::InputEvent::PointerUp`] on the same followable `a[href]` of a frame's document)
//! navigates the frame the link is in, with the same URL policy, page CSP and embedder policy
//! as its `src` (and the frame's own Referrer Policy), and the loaded document replaces the
//! frame's from the top; its scroll offset restarts at 0. `target="_self"` and no target
//! navigate the frame of the link, `target="_parent"` the frame that holds it (the page for a
//! frame of the page) and `target="_top"` the page; another `target` navigates the first
//! frame of the document tree whose `name` attribute is that name (also nested), and a name
//! that matches no frame asks the embedder for a new view, like `target="_blank"` (and Ctrl,
//! Meta or a middle click). A frame navigation with no fetcher, a blocked or a failed one
//! leaves the frame's document as it was. Frame documents have no session history: back and
//! forward never touch a frame, and the page's URL does not change when a frame navigates.
//! A `javascript:` or other unfollowable link does nothing, and so does a link with a
//! `download` attribute (a frame has no downloads; the page's origin decides them); clicking
//! the same URL again reloads the frame (there is no scroll to a fragment).
//!
//! Not supported (documented, not hidden): scripts and `sandbox` (the attribute is read by
//! nothing: no script runs anywhere, so there is nothing to restrict), `allow`,
//! `loading`, `<iframe>` content (fallback text) rendering, hover, focus, selection,
//! find and keyboard input inside a frame, scroll containers, sticky boxes, scrollbars and web
//! fonts of a frame's own `@font-face` (the page's fonts are used), `http(s)` images in a frame
//! (`data:` and `file:` images load), the horizontal scroll offset, `CSP frame-ancestors`, a
//! frame that is `display: none` (no box, so no load), and `ViewEvent::ResourceBlocked` for
//! frames.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_css::Stylesheet;
use lode_dom::{Document, NodeId};
use lode_layout::{ControlMark, LayoutTree, Size};
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::sniff::{DocumentType, sniff_document};
use lode_net::{CancelToken, Csp, Destination, FetchRequest, Fetcher, ReferrerPolicy};
use lode_text::FontContext;
use url::Url;

use crate::net::{ResourceDecision, ResourcePolicy, ResourceRequest};
use crate::{base_url, csp, details, images, referrer, stylesheets};

/// Deepest nesting of frames: the page's frames are level 1, their frames level 2, and so on.
/// A frame at a deeper level stays empty.
pub const MAX_FRAME_DEPTH: usize = 8;
/// Most `<iframe>` boxes of a page (nested ones included, in tree order) that get a document;
/// later ones stay empty.
pub const MAX_FRAMES_PER_PAGE: usize = 64;
/// The time all network fetches (frame documents, and the sheets of the frames built in the
/// same synchronisation) may take together.
pub const FETCH_BUDGET: Duration = Duration::from_secs(2);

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
}

/// What one synchronisation shares between all frames of a page.
pub(crate) struct SyncCx<'a> {
    pub env: &'a FrameEnv,
    pub fonts: &'a Arc<FontContext>,
    /// Frames considered so far (see [`MAX_FRAMES_PER_PAGE`]).
    pub count: usize,
    deadline: Instant,
}

impl<'a> SyncCx<'a> {
    pub(crate) fn new(env: &'a FrameEnv, fonts: &'a Arc<FontContext>) -> SyncCx<'a> {
        SyncCx {
            env,
            fonts,
            count: 0,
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
    source: Source,
    /// `None`: the frame stays empty (blocked, failed, over a cap).
    doc: Option<Box<FrameDoc>>,
    /// The offset of the content box from the top-left of the border box (border + padding).
    inset: (f32, f32),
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
    list: lode_paint::DisplayList,
    hits: lode_paint::HitMap,
    frames: FrameSet,
    chain: Vec<Url>,
    depth: usize,
    /// The display list must be rebuilt (new size, scroll or changed frames).
    stale: bool,
}

/// A followable `a[href]` inside a frame, found by the pointer.
#[derive(Clone)]
pub(crate) struct FrameLink {
    /// The `<iframe>` elements from the page to the frame holding the link.
    pub path: Vec<NodeId>,
    /// The link's URL, resolved against the frame's base URL.
    pub url: Url,
    /// The link's `target` attribute, untrimmed.
    pub target: Option<String>,
    /// The link has a `download` attribute.
    pub download: bool,
    /// The frame's Referrer Policy, for the navigation the link starts.
    pub referrer_policy: ReferrerPolicy,
    /// The referrer the navigation sends (see the `referrer` module).
    pub referrer: Option<Box<crate::referrer::NavReferrer>>,
}

impl FrameLink {
    /// Whether two hits are the same link (a press and a release on it).
    pub(crate) fn same(&self, other: &FrameLink) -> bool {
        self.path == other.path && self.url == other.url
    }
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
    /// link the engine follows (`http`, `https`, `file`). Clicking it does nothing (see the
    /// module documentation).
    pub link: Option<Url>,
    /// The frame's vertical scroll offset in CSS px.
    pub scroll_y: f32,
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
            let source = if over_cap {
                Source::Blank
            } else {
                source_of(el, owner, cx.env.max_document_bytes)
            };
            let fresh = match self.slots.get(&node) {
                Some(s) => s.source != source,
                None => true,
            };
            if fresh {
                let built = if over_cap {
                    None
                } else {
                    load(el, &source, owner, cx)
                        .map(|loaded| Box::new(FrameDoc::build(&source, loaded, owner, size, cx)))
                };
                self.slots.insert(
                    node,
                    Slot {
                        source,
                        doc: built,
                        inset,
                    },
                );
                changed = true;
            }
            if let Some(slot) = self.slots.get_mut(&node) {
                slot.inset = inset;
                if let Some(frame) = slot.doc.as_mut() {
                    changed |= frame.refresh(size, cx);
                }
            }
        }
        changed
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

    /// The followable link under `local`, a point relative to the border box of the iframe
    /// `node` (see [`FrameSet::hit`]), with the path of frames it is in.
    pub(crate) fn link_at(&self, node: NodeId, local: (f32, f32)) -> Option<FrameLink> {
        let slot = self.slots.get(&node)?;
        let frame = slot.doc.as_ref()?;
        let (x, y) = (local.0 - slot.inset.0, local.1 - slot.inset.1);
        if x < 0.0 || y < 0.0 || x >= frame.size.width || y >= frame.size.height {
            return None;
        }
        frame.link_at(x, y + frame.scroll_y, &mut vec![node])
    }

    /// Navigates the frame at `path` (the `<iframe>` elements from the page down, see
    /// [`FrameLink::path`]) to `url`; `owner` is the context of the document holding
    /// `path[0]`. Returns whether the frame's document changed; `false` when the load failed
    /// or was blocked, and the frame keeps its document.
    pub(crate) fn navigate(
        &mut self,
        path: &[NodeId],
        url: &Url,
        referrer_policy: ReferrerPolicy,
        owner: &Owner<'_>,
        cx: &mut SyncCx<'_>,
    ) -> bool {
        let Some((&node, rest)) = path.split_first() else {
            return false;
        };
        let Some(slot) = self.slots.get_mut(&node) else {
            return false;
        };
        let Some(mut doc) = slot.doc.take() else {
            return false;
        };
        let fresh = if rest.is_empty() {
            doc.navigated(url, referrer_policy, owner, cx).map(Box::new)
        } else {
            doc.navigate_rest(rest, url, referrer_policy, cx)
                .then_some(doc)
        };
        let changed = fresh.is_some();
        slot.doc = fresh;
        changed
    }

    /// The path of the frame named `name` anywhere under the document `doc` (see
    /// [`FrameLink::path`]): the first `<iframe name=name>` in tree order that has a
    /// document.
    pub(crate) fn find_named(&self, doc: &Document, name: &str) -> Option<Vec<NodeId>> {
        for node in doc.descendants(doc.root()) {
            let Some(slot) = self.slots.get(&node) else {
                continue;
            };
            if doc
                .element(node)
                .and_then(|el| el.attr("name"))
                .is_some_and(|n| n == name)
            {
                return Some(vec![node]);
            }
            if let Some(frame) = &slot.doc
                && let Some(mut path) = frame.frames.find_named(&frame.document, name)
            {
                path.insert(0, node);
                return Some(path);
            }
        }
        None
    }

    /// Scrolls the innermost frame under `local` (see [`FrameSet::hit`]) that can move in the
    /// direction of `delta_y`, nested frames first. Returns whether a frame moved.
    pub(crate) fn wheel(&mut self, node: NodeId, local: (f32, f32), delta_y: f32) -> bool {
        let Some(slot) = self.slots.get_mut(&node) else {
            return false;
        };
        let inset = slot.inset;
        let Some(frame) = slot.doc.as_mut() else {
            return false;
        };
        let (x, y) = (local.0 - inset.0, local.1 - inset.1);
        if x < 0.0 || y < 0.0 || x >= frame.size.width || y >= frame.size.height {
            return false;
        }
        frame.wheel_at(x, y + frame.scroll_y, delta_y)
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

/// The document of the iframe `el` for `source`; `None` when it stays empty.
fn load(
    el: &lode_dom::ElementData,
    source: &Source,
    owner: &Owner<'_>,
    cx: &SyncCx<'_>,
) -> Option<Loaded> {
    match source {
        Source::Blank => Some(Loaded {
            url: blank_url(),
            html: String::new(),
            xml: false,
            csp: Csp::default(),
            referrer_policy: owner.referrer_policy,
        }),
        Source::Srcdoc { text, .. } => Some(Loaded {
            url: srcdoc_url(),
            html: text.clone(),
            xml: false,
            csp: Csp::default(),
            referrer_policy: owner.referrer_policy,
        }),
        Source::Url(url) => load_url(
            url,
            crate::referrer::element_policy(el, owner.referrer_policy),
            owner,
            cx,
        ),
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
    url: &Url,
    referrer_policy: ReferrerPolicy,
    owner: &Owner<'_>,
    cx: &SyncCx<'_>,
) -> Option<Loaded> {
    let url = match policy::check_request(
        url,
        Destination::Frame,
        Initiator::Document(owner.origin_url),
    ) {
        Verdict::Allow => url.clone(),
        Verdict::Upgrade(upgraded) => upgraded,
        _ => return None,
    };
    if owner.chain.contains(&without_fragment(&url)) {
        return None;
    }
    // The page's CSP (`frame-src`) and the embedder's policy.
    if !policy_allows(owner.policy, owner.origin_url, &url, false) {
        return None;
    }
    let env = cx.env;
    let limit = env.max_document_bytes;
    let loaded = match url.scheme() {
        "data" => {
            let data = lode_net::data_url::decode_data_url(&url, limit).ok()?;
            let kind = sniff_document(Some(&data.mime.essence()), false, &data.body);
            let (html, xml) = document_text(&kind, &data.body)?;
            Loaded {
                url: url.clone(),
                html,
                xml,
                csp: Csp::default(),
                referrer_policy: ReferrerPolicy::Default,
            }
        }
        "file" if env.allow_file => {
            let bytes = lode_net::file::read_file(&url, limit).ok()?;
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
        "http" | "https" => fetch_network(&url, referrer_policy, owner, cx)?,
        _ => return None,
    };
    // A frame that the redirects led back to an ancestor stays empty too.
    (!owner.chain.contains(&without_fragment(&loaded.url))).then_some(loaded)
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

fn fetch_network(
    url: &Url,
    referrer_policy: ReferrerPolicy,
    owner: &Owner<'_>,
    cx: &SyncCx<'_>,
) -> Option<Loaded> {
    let fetcher = cx.env.fetcher.as_ref()?;
    let remaining = cx.remaining()?;
    let mut request = FetchRequest::new(url.clone(), Destination::Frame);
    request.referrer_policy = referrer_policy;
    request.initiator = Some(lode_net::Origin::of(owner.origin_url));
    request.top_level_url = owner.chain.first().cloned();
    request.headers.push((
        "Accept".into(),
        "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8".into(),
    ));
    let mut limits = FetchLimits::new(cx.env.max_document_bytes, CancelToken::new());
    limits.timeout = remaining;
    let mut ctx = PolicyContext::new(Initiator::Document(owner.origin_url));
    ctx.referrer_source = Some(owner.origin_url);
    let mut hook = |hop: &lode_net::redirect::RedirectHop<'_>| {
        if policy_allows(owner.policy, owner.origin_url, hop.to, true) {
            HopDecision::Follow
        } else {
            HopDecision::Deny
        }
    };
    let mut response = fetch_with_redirects(&**fetcher, request, ctx, &mut hook, &limits).ok()?;
    if !(200..300).contains(&response.response.status) {
        return None;
    }
    // `X-Frame-Options`: DENY forbids framing, SAMEORIGIN allows the same origin only.
    if let Some(xfo) = response.response.header("x-frame-options") {
        let xfo = xfo.trim().to_ascii_lowercase();
        let same = lode_net::Origin::of(&response.url) == lode_net::Origin::of(owner.origin_url);
        if xfo == "deny" || (xfo == "sameorigin" && !same) {
            return None;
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
    let body = response.read_body().ok()?;
    let kind = sniff_document(response.content_type(), response.nosniff(), &body);
    let (html, xml) = document_text(&kind, &body)?;
    Some(Loaded {
        url: final_url,
        html,
        xml,
        csp,
        referrer_policy,
    })
}

impl FrameDoc {
    /// Parses, styles and lays out `loaded` for a viewport of `size`; the display list is built
    /// by the first [`FrameDoc::refresh`].
    fn build(
        source: &Source,
        loaded: Loaded,
        owner: &Owner<'_>,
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
        let mut chain = owner.chain.to_vec();
        chain.push(without_fragment(&loaded.url));
        FrameDoc {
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
            list: lode_paint::DisplayList {
                background: lode_css::Color::WHITE,
                items: Vec::new(),
            },
            hits: lode_paint::HitMap::default(),
            frames: FrameSet::default(),
            chain,
            depth: owner.depth + 1,
            stale: true,
        }
    }

    /// The followable link under the document point `(x, y)`; `path` is the chain of frames
    /// from the page down to this one.
    fn link_at(&self, x: f32, y: f32, path: &mut Vec<NodeId>) -> Option<FrameLink> {
        let (node, local) = self.hit_node(x, y)?;
        if let Some(mut inner) = self.frames.link_at(node, local) {
            // The inner path starts at `node`; prepend the frames above it.
            path.append(&mut inner.path);
            inner.path.clone_from(path);
            return Some(inner);
        }
        let doc = &self.document;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(el) = doc.element(n)
                && el.name == "a"
                && let Some(href) = el.attr("href")
            {
                // The nearest anchor decides, even when its URL cannot be followed.
                let url = self.base.join(href.trim()).ok()?;
                if !matches!(url.scheme(), "http" | "https" | "file") {
                    return None;
                }
                let referrer_policy = referrer::element_policy(el, self.referrer_policy);
                return Some(FrameLink {
                    path: path.clone(),
                    url,
                    target: el.attr("target").map(str::to_owned),
                    download: el.attr("download").is_some(),
                    referrer_policy,
                    referrer: referrer::navigation_referrer(
                        doc,
                        n,
                        &self.url,
                        self.referrer_policy,
                    ),
                });
            }
            cur = doc.node(n).parent();
        }
        None
    }

    /// A new document of this frame for `url`: the same checks as its `src` load, then the
    /// parse, style and layout for a viewport of the same size. `None` when the load is
    /// blocked or fails.
    fn navigated(
        &self,
        url: &Url,
        referrer_policy: ReferrerPolicy,
        owner: &Owner<'_>,
        cx: &mut SyncCx<'_>,
    ) -> Option<FrameDoc> {
        let source = Source::Url(without_fragment(url));
        let loaded = load_url(url, referrer_policy, owner, cx)?;
        Some(FrameDoc::build(&source, loaded, owner, self.size, cx))
    }

    /// Navigates a frame at `path` below this one (see [`FrameSet::navigate`]), with this
    /// frame as its owner.
    fn navigate_rest(
        &mut self,
        path: &[NodeId],
        url: &Url,
        referrer_policy: ReferrerPolicy,
        cx: &mut SyncCx<'_>,
    ) -> bool {
        let owner = Owner {
            origin_url: &self.origin_url,
            base: &self.base,
            csp: &self.csp,
            policy: self.policy.as_ref(),
            referrer_policy: self.referrer_policy,
            chain: &self.chain,
            depth: self.depth,
        };
        let mut frames = std::mem::take(&mut self.frames);
        let changed = frames.navigate(path, url, referrer_policy, &owner, cx);
        self.frames = frames;
        changed
    }

    fn max_scroll(&self) -> f32 {
        (self.layout.document_height - self.size.height).max(0.0)
    }

    /// Resizes to `size` if it changed, synchronises the frames inside and rebuilds the display
    /// list when something changed. Returns whether the display list was rebuilt.
    fn refresh(&mut self, size: Size, cx: &mut SyncCx<'_>) -> bool {
        if size != self.size || self.dpr != cx.env.dpr {
            self.size = size;
            self.dpr = cx.env.dpr;
            let viewport = viewport_of(size, self.dpr);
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
        (self.list, self.hits) = lode_paint::build_display_list_with_frames(
            &self.layout,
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
            link: self.link_of(node),
            scroll_y: self.scroll_y,
        })
    }

    /// The followable URL of the nearest `<a href>` from `node` up.
    fn link_of(&self, node: NodeId) -> Option<Url> {
        let doc = &self.document;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(el) = doc.element(n)
                && el.name == "a"
                && let Some(href) = el.attr("href")
            {
                return lode_net::join_url(&self.base, href.trim())
                    .filter(|u| matches!(u.scheme(), "http" | "https" | "file"));
            }
            cur = doc.node(n).parent();
        }
        None
    }

    /// The wheel at the document point `(x, y)`: a frame under the point first, then this one.
    fn wheel_at(&mut self, x: f32, y: f32, delta_y: f32) -> bool {
        let moved = self
            .hit_node(x, y)
            .is_some_and(|(node, local)| self.frames.wheel(node, local, delta_y));
        if moved {
            self.stale = true;
            self.rebuild_paint();
            return true;
        }
        let max = self.max_scroll();
        let to = (self.scroll_y + delta_y).clamp(0.0, max);
        if !delta_y.is_finite() || to == self.scroll_y {
            return false;
        }
        self.scroll_y = to;
        self.rebuild_paint();
        true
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
