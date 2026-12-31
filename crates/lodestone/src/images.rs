//! Page images: resolving, loading and decoding the `<img>` elements and `background-image`
//! layers of a document (HTML §4.8.3).
//!
//! The `src` of each `<img>` is resolved against the document base URL (`<base href>`, see
//! [`crate::base_url`]) by [`resolve`], the one place that turns a reference into a URL; the
//! document URL stays the initiator of the policy checks. Then, for destination `Image`:
//! - `lode_net::policy::check_request` decides (scheme allowlist, bad ports, `file:` only from a
//!   `file:` document, mixed content: an `http:` image on an `https:` page is upgraded to
//!   `https:`, decision 4 of the design);
//! - the embedder's [`ResourcePolicy`] decides next (every scheme; a block queues
//!   [`crate::ViewEvent::ResourceBlocked`], and for `http(s)` every redirect hop is asked too);
//! - `data:` URLs go through `lode_net::data_url`, synchronously;
//! - `blob:` URLs (refused by `check_request`) resolve synchronously in the document's own
//!   `blob:` URL store (`lode_net::blob`), for the document's origin and only while live: a new
//!   use of a revoked URL fails even when an earlier use decoded it. A frame document uses its
//!   own store (that of its script Fetch host), never the page's. Without a store (no scripting)
//!   they are broken images. A `blob:` image decoded from the document's own store is
//!   origin-clean for a canvas of the same document, also after the URL is revoked;
//! - `file:` URLs are read with `lode_net::file::read_file` when [`crate::EngineConfig`] allows
//!   `file:` URLs, synchronously, so a document the embedder gave a `file:` base URL cannot read
//!   files through its images when file access is off;
//! - `http:` and `https:` are fetched **asynchronously**: see below. Without a fetcher in the
//!   view's [`crate::ViewServices`] they stay broken images.
//!
//! `<img crossorigin>` fetches in CORS mode (see [`crate::crossorigin`]); resources are keyed by
//! URL and mode, so the same URL with and without the attribute is two loads. A background image
//! is always `no-cors`.
//!
//! # Asynchronous `http(s)` images
//! A URL that needs the network is *pending*: layout treats the image as broken (the specified
//! size only) until it arrives. The fetch runs on the engine's worker pool
//! (`lode_net::redirect::fetch_with_redirects`, destination `Image`, the body read under
//! `MAX_IMAGE_BYTES`) and the worker also decodes it ([`lode_image::decode`] is pure), so the
//! embedder thread only receives a finished [`DecodedImage`] or a failure. `View::pump` applies
//! results ([`PageImages::apply`]): the image goes into the resource map, every `<img>` that
//! waits on that URL gets it, the page is laid out again and a frame is invalidated. One fetch
//! per URL however many elements (or `background-image` layers) use it. At most
//! `MAX_CONCURRENT_FETCHES_PER_VIEW` image fetches are submitted at a time; the rest wait in
//! a queue owned by the page (a new navigation drops it). The engine's worker queue is shared
//! by every view: a job it refuses because it is full stays queued, in order, and pending (it
//! counts in `View::pending_subresources` and holds `LoadFinished`); the first refusal wakes the
//! view's hub and `View::pump` submits the queue again every `net::POOL_RETRY_DELAY` of its own
//! clock ([`PageImages::retry_refused`]), each time as a new job, so every check that runs for a
//! fetch (mixed content, the document's CSP and the embedder's policy for the URL and every hop,
//! the referrer) runs again for the same document. A document's queued images share one bound,
//! `net::MAX_POOL_WAIT` from the first pump after a refusal with none of its jobs accepted since:
//! then all of them fail at once (broken images, `error` events). Each page has a cancel token
//! and a generation: dropping the page (a new document committed) cancels its running fetches
//! and a late result is ignored by generation. `View::stop` cancels them too, drops the queued
//! ones (also those waiting for the pool) and leaves the images broken.
//!
//! The limits table of `docs/design/PHASE6_NETWORK_INPUT.md` section 4 bounds a page: at most
//! `MAX_SUBRESOURCE_REQUESTS` distinct URLs (pending ones count), `MAX_SUBRESOURCE_TOTAL_BYTES`
//! of encoded data (counted when a body arrives), `MAX_DECODED_IMAGES_TOTAL_BYTES` of decoded
//! pixels (a later image that would not fit fails), and per image the
//! side, pixel and encoded-size limits of [`lode_image::ImageLimits`] (`MAX_IMAGE_BYTES`
//! encoded). Once a page has used half of one of the first three, the images that nothing shows
//! are given up, the oldest first, and give back what they took ([`PageImages::make_room`]): a
//! feed that takes away what was scrolled past can go on. The results live in a per-page resource
//! map keyed by URL (fragment removed); a failure is remembered too. Every `<img>` with a `src` is loaded, also one that styles hide
//! (`display: none`), except those with `loading="lazy"`.
//!
//! # Lazy images
//! In a document with scripting, an `http(s)` image with `loading="lazy"` is *put off*: nothing
//! is requested until a box of it is within [`LAZY_MARGIN`] of the viewport
//! ([`PageImages::load_near`], asked after a layout or a scroll). Until then it is laid out as a
//! pending image, `complete` is false and it has no event. The box is taken where scroll
//! containers put it but is not clipped by them, so the next slides of a carousel load. An
//! image that is not in the document, or has no box, stays put off. Fetches that only lazy
//! images want never hold back `load` ([`PageImages::pending_load`]). Without scripting the
//! attribute does nothing, so that it cannot tell a site how far a reader scrolled.
//!
//! # Responsive images
//! Which URL an `<img>` loads is decided by [`crate::responsive::select_with_auto`] (`srcset`, `sizes`,
//! `<picture>`): only the chosen URL is looked up, with the density that sets the natural size.
//! [`PageImages::reselect`] chooses again after a viewport size or scale factor change; an image
//! whose choice changed keeps its old image until the new one arrives (a failure of the new one
//! leaves a broken image). A pending image is a replaced box with the specified size; an image
//! that failed has no entry in [`PageImages::by_node`], and layout renders its `alt` text.
//! `sizes="auto"` (HTML §4.8.4.2.2) uses the image's laid-out width: a new auto image waits for
//! the layout after it appears ([`PageImages::update_auto_sizes`]), which records the width and
//! selects again when a later layout changes it. An image without a box keeps its last width (or,
//! if it never had one, falls back to the rest of the `sizes` list / `100vw`). The width changes
//! are applied in a bounded number of layout passes, so a source cannot make the choice loop.
//!
//! After a DOM mutation ([`PageImages::sync`], called from the rendering update) the images of
//! inserted or changed `<img src>` are loaded the same way, with the same caps.
//!
//! `background-image: url()` layers, `border-image-source: url()` and `mask-image: url()` layers
//! are loaded by [`load_backgrounds`] after the cascade, from the `url()`s of the boxes of the
//! layout tree, through the same resource map (so the same limits, the same policy, one load
//! per URL even when an `<img>` uses it too). They are
//! absolute when they come from a style sheet (the sheet parser resolved them against the
//! sheet's URL, or the document base for `<style>`); only the relative ones of `style`
//! attributes are resolved here, against the document base URL.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::Instant;

use lode_dom::{Document, NodeId, NodeMap, NodeSet};
use lode_image::{DecodedImage, ImageLimits};
use lode_net::limits;
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::sniff::{ImageKind, sniff_image};
use lode_net::{CancelToken, Destination, FetchRequest, Fetcher, Origin, ReferrerPolicy};
use lode_svg::inline::Link;

use crate::crossorigin::CrossOrigin;
use url::Url;

use crate::net::{Job, Place, PoolPoll, PoolWait, SubmitError, WakeHub, WorkerPool};
use crate::responsive;
use crate::{ResourceDecision, ResourcePolicy, ResourceRequest};

/// What the page build did about images (see [`crate::View::image_stats`]).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageStats {
    /// `<img>` elements with a `src` attribute.
    pub elements: usize,
    /// Resource map entries, pending URLs and abandoned detached fetches charged to this page.
    pub urls: usize,
    /// Decodes that succeeded.
    pub decoded: usize,
    /// URLs that gave no image: blocked by policy, not loadable (`http:` without a fetcher),
    /// unreadable, not a decodable image, or over a cap.
    pub failed: usize,
    /// Bytes of decoded pixels held.
    pub decoded_bytes: u64,
    /// URLs whose fetch is queued or running (they are broken images until they arrive).
    pub pending: usize,
}

/// What a page's image loader needs from the view to fetch on the worker pool.
#[derive(Clone)]
pub(crate) struct ImageNet {
    pub(crate) pool: Arc<WorkerPool>,
    pub(crate) fetcher: Option<Arc<dyn Fetcher>>,
    pub(crate) policy: Option<Arc<dyn ResourcePolicy>>,
    pub(crate) hub: Arc<WakeHub>,
    pub(crate) tx: Sender<ImageResult>,
    /// The top-level document of the requests when it is not the loader's own (a frame's
    /// document loads for the page that holds it); `None`: the loader's document.
    pub(crate) top_url: Option<Url>,
    /// The document's `blob:` URL store (see `lode_net::blob`): `blob:` images and CSS images
    /// of the document resolve in it, synchronously. `None`: `blob:` images fail.
    /// The store comes with the document's real origin, the requester of every lookup.
    pub(crate) blobs: Option<(lode_net::blob::SharedBlobStore, Origin)>,
    /// The document's real origin, the initiator of its requests (`Origin: null` and CORS
    /// checks against an opaque origin for a sandboxed frame without `allow-same-origin`);
    /// `None`: the origin of the document URL.
    pub(crate) origin: Option<Origin>,
}

/// The `Accept` header of a request for an image.
pub(crate) const ACCEPT: &str = "image/png,image/jpeg,image/gif,image/webp,image/*;q=0.8,*/*;q=0.5";

/// How far from the viewport, in CSS px, a lazy image starts loading.
const LAZY_MARGIN: f64 = 1250.0;

/// A worker's answer for one image URL.
pub(crate) struct ImageResult {
    generation: u64,
    request: u64,
    /// The URL as the page looked it up (before a mixed-content upgrade).
    url: Url,
    cors: CrossOrigin,
    /// Bytes of the encoded body that were read (0 when the fetch failed first).
    encoded: u64,
    outcome: ImageOutcome,
}

impl ImageResult {
    /// The loader (page or frame document) that started the fetch.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

enum ImageOutcome {
    /// The image, whether it is CORS-same-origin, the Resource Timing of the fetch and the
    /// redirect hops it followed (the URLs after the first).
    Decoded(
        DecodedImage,
        bool,
        Box<lode_net::timing::ResourceTiming>,
        Vec<Url>,
    ),
    Failed,
    /// The resource policy blocked the request or a redirect hop.
    Blocked,
}

/// A fetch waiting for a free slot (or for room in the engine's full worker queue).
#[derive(Clone)]
struct QueuedFetch {
    url: Url,
    cors: CrossOrigin,
    fetch_url: Url,
    /// The Referrer Policy of the request.
    policy: ReferrerPolicy,
}

fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The source chosen for one `<img>`: its URL and density (see [`crate::responsive`]).
#[derive(Clone, Debug, PartialEq)]
struct Choice {
    url: Url,
    /// The fragment of the URL as written, which can choose a part of a drawing.
    fragment: String,
    density: f32,
    /// The `crossorigin` attribute of the `<img>`.
    cors: CrossOrigin,
}

/// What a load is keyed by: the same URL fetched with and without CORS are two loads (the
/// request mode is part of the request).
type Key = (Url, CrossOrigin);

/// Most inline `<svg>` elements of a document that are drawn, the most text their snapshots have
/// together, and the most pixels that are touched to draw them after one change.
const MAX_INLINE_SVGS: usize = 2048;
const MAX_INLINE_SVG_BYTES: usize = 4 << 20;
const MAX_INLINE_SVG_WORK: u64 = 256 << 20;

/// The inline `<svg>` elements of a document as they are drawn: each at the size of its box,
/// with the computed styles of what is in it.
#[derive(Default)]
struct InlineSvgs {
    /// See [`PageImages::svg_sheets`].
    css: String,
    /// The document, its styles or its layout may have changed since the last drawing.
    stale: bool,
    /// More than the layout may have: what is drawn is worked out again.
    changed: bool,
    /// The SVG elements where something changed, when nothing else did.
    touched: NodeSet,
    drawn: NodeMap<DrawnSvg>,
    sprites: Sprites,
}

/// What the `<use>` elements in the inline `<svg>` elements that have a box take from other
/// files, by their `href` as written. See [`PageImages::load_sprites`].
#[derive(Clone, Default)]
struct Sprites {
    by_link: HashMap<String, SpriteUse>,
    /// The number of the next file, which is in the ids of its parts.
    files: u64,
    /// What `<image>` elements show, by their `href` as written, with its key.
    pictures: HashMap<String, (String, Arc<DecodedImage>)>,
}

#[derive(Clone)]
enum SpriteUse {
    /// The document itself, and the id.
    Document(String),
    /// The part of another file, `None` when it has none with this id.
    Part(Option<Arc<lode_svg::sprite::Part>>),
}

impl Sprites {
    fn find(&self, link: Link<'_>) -> Option<lode_svg::inline::Outside> {
        use lode_svg::inline::Outside;
        let link = match link {
            Link::Use(link) => link,
            Link::Image(link) => return Some(Outside::Picture(self.pictures.get(link)?.0.clone())),
        };
        match self.by_link.get(link)? {
            SpriteUse::Document(id) => Some(Outside::Document(id.clone())),
            SpriteUse::Part(part) => part.clone().map(Outside::Part),
        }
    }
}

impl InlineSvgs {
    fn touch(&mut self) {
        self.stale = true;
        self.changed = true;
    }

    /// Puts the drawings for the boxes in `tree` in `images`. The page has `decoded_bytes` of
    /// other images. Returns the elements whose drawing is another one than before.
    fn draw(
        &mut self,
        (document, styles, tree): (
            &Document,
            &lode_css::StyledDocument,
            &lode_layout::LayoutTree,
        ),
        scale: f32,
        decoded_bytes: u64,
        images: &mut lode_paint::BackgroundImages,
    ) -> NodeSet {
        let mut redrawn = NodeSet::default();
        if !std::mem::take(&mut self.stale) {
            return redrawn;
        }
        let changed = std::mem::take(&mut self.changed);
        let touched = std::mem::take(&mut self.touched);
        let boxes = lode_layout::svg_boxes(tree, MAX_INLINE_SVGS);
        if boxes.is_empty() && self.drawn.is_empty() {
            return redrawn;
        }
        let ids: std::cell::OnceCell<HashMap<&str, NodeId>> = std::cell::OnceCell::new();
        // Whether what is drawn now asked for an element outside of it.
        let refers = std::cell::Cell::new(false);
        let by_id = |id: &str| {
            refers.set(true);
            let ids = ids.get_or_init(|| {
                let mut ids = HashMap::new();
                for n in document.descendants(document.root()) {
                    if let Some(id) = document.element(n).and_then(|e| e.attr("id")) {
                        ids.entry(id).or_insert(n);
                    }
                }
                ids
            });
            ids.get(id).copied()
        };
        let mut bytes = MAX_INLINE_SVG_BYTES;
        let mut work = MAX_INLINE_SVG_WORK;
        let mut old = std::mem::take(&mut self.drawn);
        // The same icon many times is one image. Made when the first drawing is not what its
        // element had: it reads all of them.
        let mut same: Option<HashMap<Arc<SvgSnapshot>, Option<Arc<DecodedImage>>>> = None;
        let mut kept = 0;
        let mut drawn = NodeMap::with_capacity_and_hasher(boxes.len(), Default::default());
        let sprites = &self.sprites;
        let outside = |link: Link<'_>| sprites.find(link);
        let keyed: HashMap<&str, &Arc<DecodedImage>> =
            sprites.pictures.values().map(|(k, i)| (&**k, i)).collect();
        let pictures = |key: &str| keyed.get(key).map(|&i| i.clone());
        for (node, (w, h)) in boxes {
            let size = [w, h, scale].map(f32::to_bits);
            let stays = |d: &DrawnSvg| {
                let same = touched.is_empty() || !(d.refers || touched.contains(&node));
                same && d.of.size == size
            };
            if !changed && old.get(&node).is_some_and(stays) {
                let kept = old.remove_entry(&node);
                bytes = bytes.saturating_sub(kept.as_ref().map_or(0, |(_, d)| d.of.xml.len()));
                drawn.extend(kept);
                continue;
            }
            refers.set(false);
            let Some(xml) = lode_svg::inline::painted_source(
                document, styles, node, &mut bytes, &self.css, by_id, &outside,
            ) else {
                redrawn.insert(node);
                continue;
            };
            let of = SvgSnapshot { xml, size };
            if old.get(&node).is_some_and(|d| *d.of == of)
                && let Some(mut same) = old.remove(&node)
            {
                same.refers = refers.get();
                // A new base URL empties `images`.
                if let Some(image) = &same.image {
                    images.insert(same.key.clone(), image.clone());
                }
                drawn.insert(node, same);
                continue;
            }
            redrawn.insert(node);
            let of = Arc::new(of);
            let known = |d: &DrawnSvg| (d.of.clone(), d.image.clone());
            let image = same
                .get_or_insert_with(|| old.values().chain(drawn.values()).map(known).collect())
                .entry(of.clone())
                .or_insert_with(|| {
                    let limits = decode_limits(decoded_bytes + kept);
                    let image =
                        lode_svg::draw(&of.xml, (w, h), scale, &limits, &mut work, &pictures)
                            .ok()?;
                    kept += image.byte_len();
                    Some(Arc::new(image))
                })
                .clone();
            let key = old
                .remove(&node)
                .map_or_else(|| lode_paint::inline_svg_key(node), |d| d.key);
            match &image {
                Some(image) => {
                    images.insert(key.clone(), image.clone());
                }
                None => {
                    images.remove(&key);
                }
            }
            let refers = refers.get();
            drawn.insert(
                node,
                DrawnSvg {
                    of,
                    key,
                    image,
                    refers,
                },
            );
        }
        for gone in old.values() {
            images.remove(&gone.key);
        }
        self.drawn = drawn;
        redrawn
    }
}

struct DrawnSvg {
    of: Arc<SvgSnapshot>,
    key: Arc<str>,
    /// `None` when it could not be drawn.
    image: Option<Arc<DecodedImage>>,
    /// It asked for an element that is not in it, which other changes can matter to.
    refers: bool,
}

#[derive(PartialEq, Eq, Hash)]
struct SvgSnapshot {
    xml: String,
    /// Width, height and pixels to the px, as bits.
    size: [u32; 3],
}

/// The images of one page.
pub(crate) struct PageImages {
    /// What the layout needs to know of each `<img>` element: its decoded image and density (an
    /// entry without an image is a load in flight). An element without an entry is broken.
    pub by_node: lode_layout::ImageMap,
    inline: InlineSvgs,
    pub stats: ImageStats,
    /// The images of `background-image: url()` layers, by the URL as written in the style (see
    /// [`lode_paint::BackgroundImages`]); a URL that gave no image is absent.
    pub backgrounds: lode_paint::BackgroundImages,
    /// The document's Referrer Policy (see the `referrer` module).
    referrer_policy: ReferrerPolicy,
    /// The document URL: what the policy checks (CSP, mixed content) and the referrer see.
    document_url: Url,
    /// The document's real origin ([`ImageNet::origin`], else the document URL's): the
    /// initiator of every request and of the embedder policy's [`ResourceRequest`]s.
    initiator: Origin,
    /// The document base URL `src` values resolve against.
    base: Url,
    allow_file: bool,
    /// The URLs looked up and their results: a decoded URL is reused, until its image is given
    /// up (see [`PageImages::make_room`]).
    resources: HashMap<Key, Option<Arc<DecodedImage>>>,
    /// The images of `resources` that can be given up, the oldest first, with their encoded size.
    kept: VecDeque<(Key, u64)>,
    /// The parts of drawings that the fragments of URLs choose, by drawing and fragment.
    fragments: Vec<(Arc<DecodedImage>, String, Arc<DecodedImage>)>,
    clean: HashSet<Key>,
    encoded_total: u64,
    /// The source each `<img>` node was last synced to (also for one that failed to load), to see
    /// which nodes changed. Node ids are never reused inside a document today; the sync
    /// compares against the live document anyway, so a stale entry cannot attach to a new node.
    node_choice: NodeMap<Choice>,
    reported: NodeSet,
    /// Non-owning ids. The wrapper, not the loader, keeps the node alive.
    detached: Vec<NodeId>,
    invalid: NodeSet,
    /// Lazy images that are not requested yet, with the Referrer Policy for when they are.
    put_off: NodeMap<ReferrerPolicy>,
    /// The resources only lazy images have asked for so far.
    lazy: HashSet<Key>,
    /// The last laid-out width (CSS px) of each `<img>` that allows `sizes="auto"` (HTML
    /// §4.8.4.2.2), from the last layout that rendered it. Kept when it stops being rendered
    /// (its "last auto-sizes width").
    auto_sizes: HashMap<NodeId, f32>,
    /// `<img>` elements that allow `sizes="auto"` in the current document, to read their widths
    /// from layout in one walk.
    auto_nodes: HashSet<NodeId>,
    /// New `sizes="auto"` images whose selection waits for the layout after they appear.
    auto_deferred: HashSet<NodeId>,
    /// What responsive source selection looks at: the viewport in CSS px and the device pixel
    /// ratio.
    viewport: lode_css::Viewport,
    environment: lode_css::Environment,
    net: Option<ImageNet>,
    /// Identifies this page's results among those of earlier pages of the view.
    generation: u64,
    /// Running jobs occupy a slot until the worker acknowledges cancellation.
    /// A replacement may select the same URL again before the old job returns.
    active: HashMap<u64, (Key, CancelToken)>,
    /// Shared by the jobs submitted so far; cancelled before their individual tokens when the
    /// loader gives up its pending fetches, so a job the pool starts meanwhile does not call the
    /// fetcher. A new token is taken for jobs submitted later (the page goes on).
    stopped: CancelToken,
    /// Only requests used exclusively by detached images may be retired early.
    exclusive: HashSet<Key>,
    abandoned: usize,
    /// URLs queued or running (not yet in `resources`).
    loading: HashSet<Key>,
    queue: VecDeque<QueuedFetch>,
    /// The wait of `queue` for the engine's full worker queue (see
    /// [`PageImages::retry_refused`]).
    wait: PoolWait,
    /// Resource Timing records of decoded images, until the page's timeline takes them.
    pub(crate) timings: Vec<lode_js::dom::ResourceTiming>,
    /// URLs the resource policy blocked since the last [`PageImages::take_blocked`].
    blocked: Vec<Url>,
    /// Cached images a later policy refused for a new use, reported once each.
    refused: HashSet<Key>,
    /// `<img>` elements that chose a URL while its fetch was in flight and that the policy in
    /// force then refused: the image that arrives is not theirs.
    refused_nodes: NodeSet,
    /// The redirect hops each decoded network image followed (the URLs after the first),
    /// checked again for a new use (see [`PageImages::reuse_allowed`]).
    hops: HashMap<Key, Vec<Url>>,
    /// The `<video poster>` images shown, by video: a poster keeps its image without a new
    /// check while its URL stays.
    posters: NodeMap<Key>,
    /// Whether the page was started with a seeded image (an image document).
    pub(crate) seeded: bool,
}

impl std::fmt::Debug for PageImages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageImages")
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl PageImages {
    /// The page is about to be replaced: stops its fetches.
    pub(crate) fn leave(&self) {
        // First: a job the pool starts from the queue after a running one returns must not call
        // the fetcher (see `PageImages::stopped`).
        self.stopped.cancel();
        for (_, cancel) in self.active.values() {
            cancel.cancel()
        }
    }
}

impl Drop for PageImages {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Loads the images of `document`, whose URL is `document_url` and whose base URL is `base`.
/// `viewport` (CSS px and device pixel ratio) selects the `srcset` candidates. `net` is `None`
/// for a page that cannot use the network pool (unit tests).
#[cfg(test)]
pub(crate) fn load(
    document: &Document,
    document_url: &Url,
    base: &Url,
    allow_file: bool,
    viewport: lode_css::Viewport,
    net: Option<ImageNet>,
    seed: Option<(Url, Option<Arc<DecodedImage>>)>,
) -> PageImages {
    load_with_policy(
        document,
        document_url,
        base,
        allow_file,
        (viewport, lode_css::Environment::default()),
        (net, ReferrerPolicy::Default),
        seed,
    )
}

/// [`load`] with the document's Referrer Policy: the default of every image request (an
/// `<img referrerpolicy>` overrides it). Images are keyed by URL, so the policy of the first
/// request for a URL is the one used.
pub(crate) fn load_with_policy(
    document: &Document,
    document_url: &Url,
    base: &Url,
    allow_file: bool,
    (viewport, environment): (lode_css::Viewport, lode_css::Environment),
    (net, referrer_policy): (Option<ImageNet>, ReferrerPolicy),
    seed: Option<(Url, Option<Arc<DecodedImage>>)>,
) -> PageImages {
    let mut out = PageImages {
        referrer_policy,
        by_node: lode_layout::ImageMap::new(),
        inline: InlineSvgs::default(),
        stats: ImageStats::default(),
        document_url: document_url.clone(),
        initiator: net
            .as_ref()
            .and_then(|n| n.origin.clone())
            .unwrap_or_else(|| Origin::of(document_url)),
        base: base.clone(),
        allow_file,
        resources: HashMap::new(),
        kept: VecDeque::new(),
        fragments: Vec::new(),
        clean: HashSet::new(),
        encoded_total: 0,
        node_choice: Default::default(),
        reported: Default::default(),
        detached: Vec::new(),
        invalid: Default::default(),
        put_off: Default::default(),
        lazy: HashSet::new(),
        auto_sizes: HashMap::new(),
        auto_nodes: HashSet::new(),
        auto_deferred: HashSet::new(),
        viewport,
        environment,
        backgrounds: lode_paint::BackgroundImages::default(),
        net,
        generation: next_generation(),
        active: HashMap::new(),
        stopped: CancelToken::new(),
        exclusive: HashSet::new(),
        abandoned: 0,
        loading: HashSet::new(),
        queue: VecDeque::new(),
        wait: PoolWait::default(),
        timings: Vec::new(),
        blocked: Vec::new(),
        refused: HashSet::new(),
        refused_nodes: Default::default(),
        hops: HashMap::new(),
        posters: Default::default(),
        seeded: false,
    };
    if let Some((url, image)) = seed {
        out.seed(url, image);
    }
    out.sync(document);
    out
}

impl PageImages {
    pub(crate) fn set_referrer_policy(&mut self, policy: ReferrerPolicy) {
        self.referrer_policy = policy;
    }

    /// Makes the images of a `preload::Scan` those of `document`, which was parsed since
    /// from the same source: what they fetched is there, or on its way.
    pub(crate) fn adopt(
        &mut self,
        document: &Document,
        base: &Url,
        net: ImageNet,
        referrer_policy: ReferrerPolicy,
    ) {
        self.net = Some(net);
        self.referrer_policy = referrer_policy;
        self.set_base(base);
        // The nodes were the other document's.
        self.by_node.clear();
        self.node_choice.clear();
        self.auto_sizes.clear();
        self.auto_nodes.clear();
        self.auto_deferred.clear();
        self.sync(document);
    }

    /// A pending source change can leave the old bitmap on screen. Require
    /// the selected resource and the displayed pixels to agree before readback.
    pub(crate) fn canvas_source(
        &self,
        id: NodeId,
        origin: &Origin,
    ) -> Option<(Arc<DecodedImage>, bool)> {
        let c = self.node_choice.get(&id)?;
        let key = (c.url.clone(), c.cors);
        let image = self.by_node.get(&id)?.image.as_ref()?;
        let same = self
            .resources
            .get(&key)
            .and_then(Option::as_ref)
            .is_some_and(|loaded| Arc::ptr_eq(loaded, image));
        let clean = same
            && match c.url.scheme() {
                "data" => true,
                // Only an image decoded from this document's own store (recorded in `clean`
                // by `load_local`, after a lookup with the store's recorded origin), drawn by
                // a document of that origin. A revocation after the decode does not change
                // where the pixels came from.
                "blob" => {
                    self.blob_origin()
                        .is_some_and(|o| !o.is_opaque() && origin.same_origin(o))
                        && self.clean.contains(&key)
                }
                _ => {
                    origin.same_origin(&Origin::of(&self.document_url)) && self.clean.contains(&key)
                }
            };
        Some((image.clone(), clean))
    }

    /// Records the result for `url` without any request: the response body of an image document
    /// (decoded by the caller under [`decode_limits`]; `None` when it did not decode, which is
    /// remembered like any failure). Counted in the page budgets.
    fn seed(&mut self, url: Url, image: Option<Arc<DecodedImage>>) {
        match &image {
            Some(i) => {
                self.stats.decoded += 1;
                self.stats.decoded_bytes += i.byte_len();
            }
            None => self.stats.failed += 1,
        }
        self.resources.insert((url, CrossOrigin::None), image);
        self.seeded = true;
        self.refresh_counts();
    }

    /// Changes the base URL `src` values resolve against (a `<base>` changed). The caller
    /// follows with [`PageImages::sync`]. Background images are keyed by the URL as written, so
    /// they are forgotten and looked up again after the next layout.
    pub(crate) fn set_base(&mut self, base: &Url) {
        if self.base != *base {
            self.base = base.clone();
            self.backgrounds.clear();
            self.by_node.urls.clear();
            self.by_node.shapes.clear();
            self.inline.sprites = Sprites::default();
            self.inline.touch();
        }
    }

    /// Selects the sources again for a new viewport size or device pixel ratio (see
    /// [`crate::responsive`]) and loads those that changed. An image whose choice changed and
    /// is not there yet keeps showing the old one until the new one arrives. Called by
    /// viewport or safe-area changes, so a choice is never revisited by layout or by an
    /// arriving image: there is no refetch loop.
    pub(crate) fn reselect(
        &mut self,
        document: &Document,
        viewport: lode_css::Viewport,
        environment: lode_css::Environment,
    ) {
        if self.viewport == viewport && self.environment == environment {
            return;
        }
        self.viewport = viewport;
        self.environment = environment;
        self.sync(document);
    }

    /// The small author sheets with rules for what an inline `<svg>` has as presentation
    /// attributes and is no computed value here (see [`lode_svg::inline::painted_source`]).
    pub(crate) fn svg_sheets(&mut self, author: &[lode_css::Stylesheet]) {
        let mut css = String::new();
        for src in author
            .iter()
            .filter_map(|s| s.svg_presentation(self.viewport))
        {
            let src = lode_svg::inline::uncovered_rules(src);
            if src.is_empty() {
                continue;
            }
            if css.len() + src.len() + 1 > 65536 {
                break;
            }
            css.push_str(&src);
            css.push('\n');
        }
        if css != self.inline.css {
            self.inline.css = css;
            self.inline.touch();
        }
    }

    /// Notes that inline `<svg>` elements or their styles may have changed, for
    /// [`PageImages::draw_inline`].
    pub(crate) fn touch_inline(&mut self) {
        self.inline.touch();
    }

    /// Notes that something in the SVG elements `svgs` changed, and in no other.
    pub(crate) fn touch_inline_in(&mut self, svgs: NodeSet) {
        self.inline.stale |= !svgs.is_empty();
        self.inline.touched.extend(svgs);
    }

    /// Notes that there is another layout, where the inline `<svg>` elements can have boxes of
    /// other sizes.
    pub(crate) fn place_inline(&mut self) {
        self.inline.stale = true;
    }

    /// Finds what the `<use>` and `<image>` elements of the inline `<svg>` elements with a box in `tree` take
    /// from other files, and starts loading those. As in browsers only `http(s)` files of the
    /// document's own origin are used by `<use>`, also after redirects. An `<image>` can show
    /// any image that an `<img>` can. The policies for images apply to both.
    /// Returns whether a file that arrived gave some.
    fn load_sprites(&mut self, document: &Document, tree: &lode_layout::LayoutTree) -> bool {
        let mut links = HashSet::new();
        let mut order = Vec::new();
        let mut shown = Vec::new();
        for (svg, _) in lode_layout::svg_boxes(tree, MAX_INLINE_SVGS) {
            for n in document.descendants(svg) {
                if let Some(link) = document.element(n).and_then(lode_svg::inline::outside_link)
                    && links.len() < MAX_INLINE_SVGS
                    && links.insert(link)
                {
                    match link {
                        Link::Use(link) => order.push(link),
                        Link::Image(link) => shown.push(link),
                    }
                }
            }
        }
        let mut any = self.load_pictures(shown);
        let mut old = std::mem::take(&mut self.inline.sprites.by_link);
        let mut left = MAX_INLINE_SVG_BYTES;
        // The links to files that are there, for every file that has to be read.
        let mut missing: Vec<(Url, Vec<(&str, String)>)> = Vec::new();
        for link in order {
            if let Some((key, found)) = old.remove_entry(link) {
                if let SpriteUse::Part(Some(part)) = &found {
                    left = left.saturating_sub(part.xml.len());
                }
                self.inline.sprites.by_link.insert(key, found);
                continue;
            }
            let Some(target) = lode_net::join_url(&self.base, link) else {
                continue;
            };
            let id = crate::fragment::percent_decode(target.fragment().unwrap_or(""));
            let mut url = target;
            url.set_fragment(None);
            let mut own = self.document_url.clone();
            own.set_fragment(None);
            if url == own {
                let found = SpriteUse::Document(id);
                self.inline.sprites.by_link.insert(link.to_owned(), found);
                continue;
            }
            if !matches!(url.scheme(), "http" | "https")
                || !self.initiator.same_origin(&Origin::of(&url))
            {
                continue;
            }
            match missing.iter_mut().find(|m| m.0 == url) {
                Some(m) => m.1.push((link, id)),
                None => missing.push((url, vec![(link, id)])),
            }
        }
        for (url, uses) in missing {
            let key = (url, CrossOrigin::None);
            self.exclusive.remove(&key);
            let Some(image) = self.image_of(&key.0, key.1, self.referrer_policy) else {
                continue;
            };
            let Some(file) = image.drawing_source().filter(|_| self.clean.contains(&key)) else {
                continue;
            };
            let sprites = &mut self.inline.sprites;
            // Not an id that the document has by accident.
            let prefix = format!("lode-file-{}-", sprites.files);
            sprites.files += 1;
            let ids: Vec<&str> = uses.iter().map(|u| u.1.as_str()).collect();
            let parts = lode_svg::sprite::parts(file, &prefix, &ids, &mut left);
            for ((link, _), part) in uses.iter().zip(parts) {
                let found = SpriteUse::Part(part.map(Arc::new));
                sprites.by_link.insert((*link).to_owned(), found);
            }
            any = true;
        }
        if any {
            self.inline.touch();
        }
        any
    }

    /// The pictures at `links`, for `<image>` elements. Returns whether there is a new one.
    fn load_pictures(&mut self, links: Vec<&str>) -> bool {
        let mut old = std::mem::take(&mut self.inline.sprites.pictures);
        let mut any = false;
        for link in links {
            if let Some((link, known)) = old.remove_entry(link) {
                self.inline.sprites.pictures.insert(link, known);
                continue;
            }
            let Some(url) = resolve(&self.base, link) else {
                continue;
            };
            let key = (url, CrossOrigin::None);
            self.exclusive.remove(&key);
            if let Some(image) = self.image_of(&key.0, key.1, self.referrer_policy) {
                let image = self.at_fragment(image, &fragment_of(link));
                let sprites = &mut self.inline.sprites;
                let name = format!("lode-picture-{}", sprites.files);
                sprites.files += 1;
                sprites.pictures.insert(link.to_owned(), (name, image));
                any = true;
            }
        }
        any
    }

    /// Draws the inline `<svg>` elements that have a box in `tree` for the next paint, those
    /// that changed since the last time. Returns those that look different now.
    pub(crate) fn draw_inline(
        &mut self,
        document: &Document,
        styles: &lode_css::StyledDocument,
        tree: &lode_layout::LayoutTree,
    ) -> NodeSet {
        self.inline.draw(
            (document, styles, tree),
            self.viewport.device_pixel_ratio,
            self.stats.decoded_bytes,
            &mut self.backgrounds,
        )
    }

    /// What [`PageImages::draw_inline`] gives when nothing is drawn yet, for the check of the
    /// incremental layout.
    pub(crate) fn inline_from_scratch(
        &self,
        document: &Document,
        styles: &lode_css::StyledDocument,
        tree: &lode_layout::LayoutTree,
    ) -> lode_paint::BackgroundImages {
        let mut out = lode_paint::BackgroundImages::default();
        let mut inline = InlineSvgs {
            css: self.inline.css.clone(),
            stale: true,
            changed: true,
            touched: NodeSet::default(),
            drawn: Default::default(),
            sprites: self.inline.sprites.clone(),
        };
        let scale = self.viewport.device_pixel_ratio;
        inline.draw(
            (document, styles, tree),
            scale,
            self.stats.decoded_bytes,
            &mut out,
        );
        out
    }

    /// A collected wrapper can disappear without any DOM mutation.
    pub(crate) fn lost_detached_image(&self, document: &Document) -> bool {
        self.detached.iter().any(|&n| !document.is_pinned(n))
    }

    /// Brings the images in line with the document after it changed: every connected `<img>`
    /// with a `src` or a usable `srcset` has the image of its current choice (see
    /// [`crate::responsive::select_with_auto`]; loaded under the same policy and the same page-wide caps
    /// as at page build, a known URL reused; a pending one keeps the image it had, or else is
    /// marked as loading), and nodes that are gone, are no longer an `<img>` or have nothing to
    /// load have no entry. Only the chosen URL of an element is looked up.
    /// A new `sizes="auto"` image is left for the layout after it appears, whose width its
    /// selection needs (HTML §4.8.4.3.11); [`PageImages::update_auto_sizes`] syncs it then.
    /// The walk is linear in the document; a flush restyles the whole document anyway.
    pub(crate) fn sync(&mut self, document: &Document) {
        self.inline.touch();
        let deferred_before = std::mem::take(&mut self.auto_deferred);
        let mut deferred = HashSet::new();
        let mut auto_nodes = HashSet::new();
        let mut invalid = NodeSet::default();
        let mut live: NodeMap<Choice> = Default::default();
        let mut elements = 0;
        let detached: Vec<_> = document.detached_image_candidates().collect();
        // Give connected images priority within the existing resource limits.
        for (id, is_detached) in document
            .descendants(document.root())
            .map(|id| (id, false))
            .chain(detached.iter().copied().map(|id| (id, true)))
        {
            let Some(el) = document.element(id) else {
                continue;
            };
            if !lode_dom::forms::is_image(el) {
                continue;
            }
            if responsive::allows_auto_sizes(document, id) {
                auto_nodes.insert(id);
            }
            let selected = responsive::select_with_auto(
                document,
                id,
                self.viewport,
                &self.environment,
                self.auto_sizes.get(&id).copied(),
            );
            if selected.pending_auto
                && !self.auto_sizes.contains_key(&id)
                && !deferred_before.contains(&id)
                && !self.node_choice.contains_key(&id)
            {
                // `sizes="auto"` needs the laid-out width: wait for the layout after this
                // appearance, then select (from the width, or the fallback if it has no box).
                if el.attr("src").is_some() || el.attr("srcset").is_some() {
                    elements += 1;
                }
                deferred.insert(id);
                continue;
            }
            let chosen = selected.chosen;
            if el.attr("src").is_some() || chosen.is_some() {
                elements += 1;
            }
            let Some(choice) = chosen.and_then(|c| self.choice(el, &c)) else {
                if el.attr("src").is_some() || el.attr("srcset").is_some() {
                    invalid.insert(id);
                }
                continue;
            };
            let network = matches!(choice.url.scheme(), "http" | "https");
            if !is_detached && network && !self.exclusive.is_empty() {
                self.exclusive.remove(&(choice.url.clone(), choice.cors));
            }
            let lazy = network
                && self.environment.scripting
                && el
                    .attr("loading")
                    .is_some_and(|v| v.eq_ignore_ascii_case("lazy"));
            let key = (choice.url.clone(), choice.cors);
            if !lazy {
                self.lazy.remove(&key);
            }
            if self.node_choice.get(&id) != Some(&choice)
                || (!lazy && self.put_off.contains_key(&id))
            {
                let private = (is_detached && network)
                    .then(|| key.clone())
                    .filter(|key| !self.loading.contains(key));
                self.refused_nodes.remove(&id);
                self.put_off.remove(&id);
                let policy = crate::referrer::element_policy(el, self.referrer_policy);
                if lazy && !self.loading.contains(&key) && !self.resources.contains_key(&key) {
                    self.put_off.insert(id, policy);
                    self.by_node
                        .entry(id)
                        .or_insert_with(lode_layout::ImageEntry::pending);
                    live.insert(id, choice);
                    continue;
                }
                // Joining a fetch already in flight is a new use too: the policy in force now
                // decides, not the one the fetch was started under.
                if self.loading.contains(&key) && !self.reuse_allowed(&key) {
                    self.refused_nodes.insert(id);
                    self.by_node.remove(&id);
                    live.insert(id, choice);
                    continue;
                }
                self.show(id, &choice, policy);
                if let Some(key) = private
                    && self.loading.contains(&key)
                {
                    self.exclusive.insert(key);
                }
            }
            live.insert(id, choice);
        }
        if !self.exclusive.is_empty() {
            let mut obsolete = std::mem::take(&mut self.exclusive);
            for id in &detached {
                if let Some(c) = live.get(id)
                    && matches!(c.url.scheme(), "http" | "https")
                    && let Some(key) = obsolete.take(&(c.url.clone(), c.cors))
                {
                    self.exclusive.insert(key);
                }
            }
            self.retire_detached(&obsolete);
        }
        self.detached = detached;
        self.stats.elements = elements;
        self.by_node.retain(|id, _| live.contains_key(id));
        self.reported.retain(|n| {
            (invalid.contains(n) && self.invalid.contains(n))
                || (live.contains_key(n) && self.node_choice.get(n) == live.get(n))
        });
        self.invalid = invalid;
        self.refused_nodes.retain(|n| live.contains_key(n));
        self.put_off.retain(|n, _| live.contains_key(n));
        // Posters never cause a request. Only reuse a decoded resource under the same
        // URL and CORS mode, without adding the video to script-visible image choices. A new
        // poster is a new use (see `reuse_allowed`); one already shown keeps its image.
        let mut posters = NodeMap::default();
        for n in document.descendants(document.root()) {
            let Some(e) = document
                .element(n)
                .filter(|e| e.name == "video" && document.is_html_element(n))
            else {
                continue;
            };
            if let Some(url) = e.attr("poster").and_then(|v| resolve(&self.base, v)) {
                let key = (url, CrossOrigin::from_attr(e.attr("crossorigin")));
                if let Some(Some(image)) = self.resources.get(&key).cloned()
                    && (self.posters.get(&n) == Some(&key) || self.reuse_allowed(&key))
                {
                    self.by_node
                        .insert(n, lode_layout::ImageEntry::loaded(image, 1.));
                    posters.insert(n, key);
                }
            }
        }
        self.posters = posters;
        self.node_choice = live;
        self.auto_deferred = deferred;
        self.auto_nodes = auto_nodes;
        // Keep the last auto-sizes width while the element exists (also when not rendered).
        self.auto_sizes
            .retain(|id, _| document.element(*id).is_some());
        self.refresh_counts();
    }

    fn choice(&self, el: &lode_dom::ElementData, chosen: &responsive::Chosen) -> Option<Choice> {
        Some(Choice {
            url: resolve(&self.base, &chosen.url)?,
            fragment: fragment_of(&chosen.url),
            density: chosen.density,
            cors: CrossOrigin::from_attr(el.attr("crossorigin")),
        })
    }

    /// After a layout, reads the laid-out widths of the `<img>` elements that allow
    /// `sizes="auto"` (HTML §4.8.4.2.2). A rendered image's width replaces its last one; an image
    /// without a box keeps its last width. Images whose width changed (or that waited for this
    /// layout) are selected again. Returns whether the layout must be redone because a choice
    /// that resolves synchronously changed the images shown. Bounded: the caller runs a fixed
    /// number of layout passes, so a selection that kept changing its own width cannot loop.
    pub(crate) fn update_auto_sizes(
        &mut self,
        document: &Document,
        layout: &lode_layout::LayoutTree,
    ) -> bool {
        let mut widths: HashMap<NodeId, f32> = HashMap::new();
        if !self.auto_nodes.is_empty() {
            let auto_nodes = &self.auto_nodes;
            layout.for_each_box(|b, _| {
                if let Some(n) = b.node
                    && auto_nodes.contains(&n)
                {
                    let w = b.dimensions.content.width;
                    if w.is_finite() && w >= 0.0 {
                        widths.entry(n).or_insert(w);
                    }
                }
            });
        }
        let mut changed = false;
        for (n, width) in widths {
            if self.auto_sizes.get(&n).copied() != Some(width) {
                self.auto_sizes.insert(n, width);
                changed = true;
            }
        }
        if !changed && self.auto_deferred.is_empty() {
            return false;
        }
        let before = image_snapshot(&self.by_node);
        self.sync(document);
        !images_match(&before, &self.by_node)
    }

    /// Gives an `<img>` the image of its choice: now, or once the fetch this starts is done.
    fn show(&mut self, id: NodeId, choice: &Choice, policy: ReferrerPolicy) {
        match self.image_of(&choice.url, choice.cors, policy) {
            Some(image) => {
                let image = self.at_fragment(image, &choice.fragment);
                self.by_node
                    .insert(id, lode_layout::ImageEntry::loaded(image, choice.density));
            }
            None if self.loading.contains(&(choice.url.clone(), choice.cors)) => {
                // Still the old image (if any) until the new one arrives.
                self.by_node
                    .entry(id)
                    .or_insert_with(lode_layout::ImageEntry::pending);
            }
            None => {
                self.by_node.remove(&id);
            }
        }
    }

    /// Whether lazy images wait to come near the viewport.
    pub(crate) fn any_put_off(&self) -> bool {
        !self.put_off.is_empty()
    }

    /// Starts the lazy images that are near the viewport. `rect` gives the border box
    /// `[x, y, width, height]` of an element in viewport px, `None` when it has no box. Returns
    /// whether an image is there or has failed already: the document must be laid out again.
    pub(crate) fn load_near(
        &mut self,
        (width, height): (f32, f32),
        rect: impl Fn(NodeId) -> Option<[f64; 4]>,
    ) -> bool {
        let reach = |start: f64, length: f64, side: f32| {
            start <= f64::from(side) + LAZY_MARGIN && start + length >= -LAZY_MARGIN
        };
        let mut near: Vec<NodeId> = self
            .put_off
            .keys()
            .copied()
            .filter(|&n| {
                rect(n).is_some_and(|[x, y, w, h]| reach(x, w, width) && reach(y, h, height))
            })
            .collect();
        near.sort_unstable();
        let mut settled = false;
        for id in near {
            let (Some(policy), Some(choice)) =
                (self.put_off.remove(&id), self.node_choice.get(&id).cloned())
            else {
                continue;
            };
            let key = (choice.url.clone(), choice.cors);
            if !self.loading.contains(&key) && !self.resources.contains_key(&key) {
                self.lazy.insert(key.clone());
            }
            self.show(id, &choice, policy);
            settled |= !self.loading.contains(&key);
        }
        settled
    }

    pub(crate) fn script_status(&self, id: NodeId) -> Option<(String, u32, u32, bool)> {
        if self.invalid.contains(&id) {
            return Some((String::new(), 0, 0, true));
        }
        let c = self.node_choice.get(&id)?;
        let key = (c.url.clone(), c.cors);
        let size = self
            .resources
            .get(&key)
            .and_then(Option::as_ref)
            .filter(|loaded| {
                self.by_node
                    .get(&id)
                    .and_then(|v| v.image.as_ref())
                    .is_some_and(|i| Arc::ptr_eq(i, loaded))
            })
            .map(|i| {
                if i.is_drawing() {
                    let n = i.natural_size().scaled(1.0 / c.density);
                    let (w, h) = n.concrete(None, None, (300.0, 150.0));
                    return (w.round() as u32, h.round() as u32);
                }
                let scale = |v: u32| (v as f32 / c.density) as u32;
                (scale(i.width()), scale(i.height()))
            })
            .unwrap_or_default();
        Some((
            c.url.to_string(),
            size.0,
            size.1,
            !self.loading.contains(&key) && !self.put_off.contains_key(&id),
        ))
    }

    /// Drain at most one batch, after a load or failure has reached the image map.
    pub(crate) fn take_events(&mut self, doc: &Document) -> Vec<(NodeId, bool)> {
        if self.reported.len() + self.put_off.len() == self.node_choice.len() + self.invalid.len() {
            return Vec::new();
        }
        // Whether the image arrived (or failed), if there is something to say about it.
        let news = |n: &NodeId| -> Option<bool> {
            if self.reported.contains(n) {
                return None;
            }
            if let Some(c) = self.node_choice.get(n) {
                let key = (c.url.clone(), c.cors);
                (!self.loading.contains(&key) && !self.put_off.contains_key(n))
                    .then(|| self.by_node.get(n).is_some_and(|e| e.image.is_some()))
            } else {
                self.invalid.contains(n).then_some(false)
            }
        };
        let mut images = self.node_choice.keys().chain(&self.invalid);
        if !images.any(|n| news(n).is_some()) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for n in doc
            .descendants(doc.root())
            .chain(self.detached.iter().copied().filter(|&n| doc.is_pinned(n)))
        {
            let Some(loaded) = news(&n) else { continue };
            out.push((n, loaded));
            if out.len() == 128 {
                break;
            }
        }
        self.reported.extend(out.iter().map(|(n, _)| *n));
        out
    }

    /// The URL the `<img>` node is currently synced to (after `srcset` selection), if any.
    pub(crate) fn chosen_url(&self, node: NodeId) -> Option<&Url> {
        self.node_choice.get(&node).map(|c| &c.url)
    }

    fn refresh_counts(&mut self) {
        self.stats.urls = self.resources.len() + self.loading.len() + self.abandoned;
        self.stats.pending = self.loading.len();
    }

    /// Identifies this loader's results ([`ImageResult::generation`]).
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// URLs whose fetch is queued or running.
    pub(crate) fn pending(&self) -> usize {
        self.loading.len()
    }

    /// Those of them that hold back the document's `load` event: not the ones only lazy images
    /// use.
    pub(crate) fn pending_load(&self) -> usize {
        if self.lazy.is_empty() {
            return self.loading.len();
        }
        self.loading.difference(&self.lazy).count()
    }

    /// The URLs the resource policy blocked since the last call.
    pub(crate) fn take_blocked(&mut self) -> Vec<Url> {
        std::mem::take(&mut self.blocked)
    }

    fn retire_detached(&mut self, obsolete: &HashSet<Key>) {
        if obsolete.is_empty() {
            return;
        }
        for (key, token) in self.active.values() {
            if obsolete.contains(key) {
                token.cancel()
            }
        }
        self.queue
            .retain(|q| !obsolete.contains(&(q.url.clone(), q.cors)));
        if self.queue.is_empty() {
            self.wait.clear();
        }
        for key in obsolete {
            if self.loading.remove(key) {
                self.abandoned += 1
            }
        }
    }

    /// Gives up every pending fetch (`View::stop`): running ones are cancelled, queued ones
    /// dropped, and all of them stay broken images.
    pub(crate) fn cancel_pending(&mut self) {
        let stopped = std::mem::replace(&mut self.stopped, CancelToken::new());
        stopped.cancel();
        for (_, (_, cancel)) in self.active.drain() {
            cancel.cancel()
        }
        self.exclusive.clear();
        self.queue.clear();
        self.wait.clear();
        for key in std::mem::take(&mut self.loading) {
            self.fail_pending(key);
        }
        self.refresh_counts();
    }

    /// Records the failure of a URL that was pending (no longer in `loading`): every `<img>`
    /// that chose it is a broken image.
    fn fail_pending(&mut self, key: Key) {
        for (node, choice) in &self.node_choice {
            if (&choice.url, choice.cors) == (&key.0, key.1) {
                self.by_node.remove(node);
            }
        }
        self.resources.insert(key, None);
        self.stats.failed += 1;
    }

    /// Submits again the fetches the engine's full worker queue refused, once
    /// [`crate::net::POOL_RETRY_DELAY`] has passed since the last spaced retry, each as a new
    /// job (every policy check runs again on the worker for this document), and fails every
    /// queued image at once when the queue has waited [`crate::net::MAX_POOL_WAIT`] since the
    /// first refusal with none of its jobs accepted since. `now` is the pump's: the wait is
    /// measured on the embedder's clock only (see [`PoolWait`]). Returns whether an image
    /// failed (the document must be laid out again: a broken image may show its alt text) and
    /// when to call again (`None`: nothing waits for the pool).
    pub(crate) fn retry_refused(&mut self, now: Instant) -> (bool, Option<Instant>) {
        match self.wait.poll(now) {
            PoolPoll::Idle => (false, None),
            PoolPoll::Expired => {
                // The pool stayed full too long for this document: its queued images fail
                // together (running ones still arrive).
                let mut failed = false;
                for q in std::mem::take(&mut self.queue) {
                    let key = (q.url, q.cors);
                    if self.loading.remove(&key) {
                        self.exclusive.remove(&key);
                        self.fail_pending(key);
                        failed = true;
                    }
                }
                self.refresh_counts();
                (failed, None)
            }
            PoolPoll::Retry => {
                self.dispatch();
                (false, self.wait.next(now))
            }
            PoolPoll::Wait => (false, self.wait.next(now)),
        }
    }

    /// Applies a worker's result. Returns the `<img>` elements it is for, none for an image that
    /// only the styles name, or `None` when nothing that is shown can change: a result of another
    /// page or of a URL no longer pending is ignored.
    pub(crate) fn apply(&mut self, result: ImageResult) -> Option<Vec<NodeId>> {
        let key = (result.url.clone(), result.cors);
        if result.generation != self.generation {
            return None;
        }
        let (_, token) = self.active.remove(&result.request)?;
        self.encoded_total = self.encoded_total.saturating_add(result.encoded);
        if token.is_cancelled() || !self.loading.remove(&key) {
            self.dispatch();
            self.refresh_counts();
            return None;
        }
        self.exclusive.remove(&key);
        let url = result.url;
        let mut image = None;
        match result.outcome {
            ImageOutcome::Decoded(decoded, clean, timing, hops) => {
                if self.timings.len() < 256 {
                    self.timings
                        .push(crate::net::timing_record(&url, "img", &timing))
                }
                // The workers ran in parallel, so the budgets are checked again here.
                if self.encoded_total <= limits::MAX_SUBRESOURCE_TOTAL_BYTES
                    && self.stats.decoded_bytes.saturating_add(decoded.byte_len())
                        <= limits::MAX_DECODED_IMAGES_TOTAL_BYTES
                {
                    self.stats.decoded += 1;
                    self.stats.decoded_bytes += decoded.byte_len();
                    if clean {
                        self.clean.insert(key.clone());
                    }
                    if !hops.is_empty() {
                        self.hops.insert(key.clone(), hops);
                    }
                    self.kept.push_back((key.clone(), result.encoded));
                    image = Some(Arc::new(decoded));
                }
            }
            ImageOutcome::Failed => {}
            ImageOutcome::Blocked => self.blocked.push(url.clone()),
        }
        if image.is_none() {
            self.stats.failed += 1;
        }
        self.resources.insert(key, image.clone());
        let same = |c: &Choice| c.url == url && c.cors == result.cors;
        let choices = &self.node_choice;
        self.put_off
            .retain(|n, _| !choices.get(n).is_some_and(same));
        let mut nodes = Vec::new();
        let shown: Vec<_> = self
            .node_choice
            .iter()
            .filter(|(node, choice)| same(choice) && !self.refused_nodes.contains(node))
            .map(|(node, choice)| (*node, choice.fragment.clone(), choice.density))
            .collect();
        for (node, fragment, density) in shown {
            nodes.push(node);
            match &image {
                Some(image) => {
                    let image = self.at_fragment(Arc::clone(image), &fragment);
                    self.by_node
                        .insert(node, lode_layout::ImageEntry::loaded(image, density));
                }
                // The chosen source failed: the image is broken, whatever it showed before.
                None => {
                    self.by_node.remove(&node);
                }
            }
        }
        self.dispatch();
        self.refresh_counts();
        // A failure changes the layout too: a broken image may show its alt text.
        (image.is_some() || !nodes.is_empty()).then_some(nodes)
    }

    /// What `image` shows when the fragment of its URL is `fragment`, kept for the next use.
    fn at_fragment(&mut self, image: Arc<DecodedImage>, fragment: &str) -> Arc<DecodedImage> {
        if fragment.is_empty() || !image.is_drawing() {
            return image;
        }
        let known = self
            .fragments
            .iter()
            .find(|(of, name, _)| name == fragment && Arc::ptr_eq(of, &image));
        if let Some((_, _, part)) = known {
            return Arc::clone(part);
        }
        if self.fragments.len() >= MAX_FRAGMENTS {
            return image;
        }
        let limits = decode_limits(self.stats.decoded_bytes);
        let Some(part) = lode_svg::decode_target(&image, fragment, &limits) else {
            return image;
        };
        self.stats.decoded_bytes += part.byte_len();
        let part = Arc::new(part);
        self.fragments
            .push((image, fragment.to_owned(), Arc::clone(&part)));
        part
    }

    /// The image of `url`: from the resource map, or loaded now if the request cap allows (an
    /// `http(s)` URL starts a fetch and has no image until [`PageImages::apply`]).
    fn image_of(
        &mut self,
        url: &Url,
        cors: CrossOrigin,
        policy: ReferrerPolicy,
    ) -> Option<Arc<DecodedImage>> {
        let key = (url.clone(), cors);
        if let Some(known) = self.resources.get(&key).cloned() {
            // A failure stays a failure; a decoded image is a new use (see `reuse_allowed`).
            return known.filter(|_| self.reuse_allowed(&key));
        }
        if self.loading.contains(&key) {
            return None;
        }
        self.make_room();
        let over_cap = self.resources.len() + self.loading.len() + self.abandoned
            >= limits::MAX_SUBRESOURCE_REQUESTS;
        let loaded = if over_cap {
            None
        } else if matches!(url.scheme(), "http" | "https") {
            if self.start_fetch(url, cors, policy) {
                // Pending: not in the resource map, not a failure.
                self.refresh_counts();
                return None;
            }
            None
        } else {
            self.load_local(url, cors)
        };
        self.resources.insert(key, loaded.clone());
        if loaded.is_none() {
            self.stats.failed += 1;
        }
        self.refresh_counts();
        loaded
    }

    /// Gives up decoded images that nothing holds but the resource map, the oldest first, while
    /// the page has used more than half of what it may of URLs, encoded bytes or decoded pixels.
    /// One that is asked for again is loaded again.
    fn make_room(&mut self) {
        let tight = |s: &Self| {
            s.resources.len() > limits::MAX_SUBRESOURCE_REQUESTS / 2
                || s.encoded_total > limits::MAX_SUBRESOURCE_TOTAL_BYTES / 2
                || s.stats.decoded_bytes > limits::MAX_DECODED_IMAGES_TOTAL_BYTES / 2
        };
        if !tight(self) {
            return;
        }
        for (key, encoded) in std::mem::take(&mut self.kept) {
            if tight(self)
                && let Some(Some(image)) = self.resources.get(&key)
                && Arc::strong_count(image) == 1
            {
                self.stats.decoded_bytes -= image.byte_len();
                self.encoded_total -= encoded;
                self.resources.remove(&key);
                self.clean.remove(&key);
                self.hops.remove(&key);
            } else {
                self.kept.push_back((key, encoded));
            }
        }
    }

    /// Whether a new use of the image of `key` (decoded, or being fetched) is allowed now. A
    /// `blob:` URL must still be live (images showing it already keep it). The policy in force
    /// must allow what the fetch was checked on: the URL after a mixed-content upgrade, then
    /// each redirect hop it followed, so a stricter late `<meta>` CSP blocks a new use even
    /// though an earlier use decoded the image. A policy refusal is reported once per URL.
    fn reuse_allowed(&mut self, key: &Key) -> bool {
        let (url, cors) = (&key.0, key.1);
        if url.scheme() == "blob" && self.blob_entry(url).is_none() {
            return false;
        }
        let Some(policy) = self.net.as_ref().and_then(|n| n.policy.clone()) else {
            return true;
        };
        let first = if matches!(url.scheme(), "http" | "https") {
            match policy::check_request(
                url,
                Destination::Image,
                Initiator::Document(&self.document_url),
            ) {
                Verdict::Allow => url.clone(),
                Verdict::Upgrade(upgraded) => upgraded,
                _ => return false,
            }
        } else {
            url.clone()
        };
        let doc = (&self.document_url, &self.initiator);
        let allowed = policy_allows(policy.as_ref(), doc, &first, false, cors)
            && self.hops.get(key).is_none_or(|hops| {
                hops.iter()
                    .all(|hop| policy_allows(policy.as_ref(), doc, hop, true, cors))
            });
        if !allowed && self.refused.insert(key.clone()) {
            self.blocked.push(url.clone());
        }
        allowed
    }

    /// The origin the document's `blob:` lookups are made with (its real origin).
    fn blob_origin(&self) -> Option<&Origin> {
        self.net.as_ref()?.blobs.as_ref().map(|(_, origin)| origin)
    }

    /// The live entry of a `blob:` URL in the document's store, for the document's origin.
    fn blob_entry(&self, url: &Url) -> Option<lode_net::blob::BlobEntry> {
        let (store, origin) = self.net.as_ref()?.blobs.as_ref()?;
        store.lock().ok()?.resolve(url, origin)
    }

    /// A `data:`, `file:` or `blob:` image, loaded and decoded now.
    fn load_local(&mut self, url: &Url, cors: CrossOrigin) -> Option<Arc<DecodedImage>> {
        // A `file:` response has no CORS headers: a CORS-enabled request for it fails.
        if cors.is_cors() && url.scheme() == "file" {
            return None;
        }
        // `blob:` is refused by the URL policy for every destination; the image loader admits
        // it here only for URLs of the document's own store (checked below).
        let blob = url.scheme() == "blob";
        if !blob {
            match policy::check_request(
                url,
                Destination::Image,
                Initiator::Document(&self.document_url),
            ) {
                Verdict::Allow => {}
                _ => return None,
            }
        }
        // The page's CSP (`img-src`, `blob:` only by an explicit scheme source) and the
        // embedder's policy.
        if let Some(policy) = self.net.as_ref().and_then(|n| n.policy.as_ref())
            && !policy_allows(
                policy.as_ref(),
                (&self.document_url, &self.initiator),
                url,
                false,
                cors,
            )
        {
            self.blocked.push(url.clone());
            return None;
        }
        let bytes = match url.scheme() {
            // The store answers only for the document URL's origin, and only for live URLs.
            "blob" => {
                let entry = self.blob_entry(url)?;
                if entry.bytes.len() as u64 > limits::MAX_IMAGE_BYTES {
                    return None;
                }
                entry.bytes.to_vec()
            }
            "data" => {
                lode_net::data_url::decode_data_url(url, limits::MAX_IMAGE_BYTES)
                    .ok()?
                    .body
            }
            "file" if self.allow_file => {
                lode_net::file::read_file(url, limits::MAX_IMAGE_BYTES).ok()?
            }
            _ => return None,
        };
        let encoded = bytes.len() as u64;
        self.encoded_total = self.encoded_total.saturating_add(encoded);
        if self.encoded_total > limits::MAX_SUBRESOURCE_TOTAL_BYTES {
            return None;
        }
        let limits = decode_limits(self.stats.decoded_bytes);
        let image = if bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(&bytes)
            .trim_ascii_start()
            .starts_with(b"<")
        {
            lode_svg::decode(&bytes, &limits)
        } else {
            lode_image::decode(&bytes, &limits)
        }
        .ok()?;
        self.stats.decoded += 1;
        self.stats.decoded_bytes += image.byte_len();
        self.kept.push_back(((url.clone(), cors), encoded));
        if blob {
            // Resolved in the document's own store for its origin: same-origin pixels for a
            // canvas of this document (see `canvas_source`).
            self.clean.insert((url.clone(), cors));
        }
        Some(Arc::new(image))
    }

    /// Queues the fetch of an `http(s)` URL. `false` when it cannot be loaded at all (URL
    /// policy, no fetcher), in which case the caller records a failure.
    fn start_fetch(&mut self, url: &Url, cors: CrossOrigin, policy: ReferrerPolicy) -> bool {
        let fetch_url = match policy::check_request(
            url,
            Destination::Image,
            Initiator::Document(&self.document_url),
        ) {
            Verdict::Allow => url.clone(),
            Verdict::Upgrade(upgraded) => upgraded,
            _ => return false,
        };
        if self.net.as_ref().is_none_or(|n| n.fetcher.is_none()) {
            return false;
        }
        // The resource policy runs on the worker, where it may be slow.
        self.loading.insert((url.clone(), cors));
        self.queue.push_back(QueuedFetch {
            url: url.clone(),
            cors,
            fetch_url,
            policy,
        });
        self.dispatch();
        true
    }

    /// Submits queued fetches while fewer than `MAX_CONCURRENT_FETCHES_PER_VIEW` run. A full
    /// worker queue leaves the rest queued (and pending) for [`PageImages::retry_refused`]:
    /// other documents' hanging fetches must not make this document's images fail for good.
    fn dispatch(&mut self) {
        let mut refused_last = None;
        while self.active.len() < limits::MAX_CONCURRENT_FETCHES_PER_VIEW {
            let Some(net) = &self.net else {
                break;
            };
            let Some(fetcher) = net.fetcher.clone() else {
                break;
            };
            let Some(next) = self.queue.pop_front() else {
                break;
            };
            let retry = next.clone();
            let request = next_generation();
            let token = CancelToken::new();
            // A new job for every submission: the policy checks (mixed content, the document's
            // CSP and the embedder's policy for the URL and every hop) run again on the worker,
            // and the decode limits are those left now.
            let job = fetch_job(
                fetcher,
                net.policy.clone(),
                (Arc::clone(&net.hub), net.tx.clone()),
                (self.stopped.clone(), token.clone()),
                (self.generation, request),
                (
                    (self.document_url.clone(), self.initiator.clone()),
                    net.top_url.clone(),
                    (next.url.clone(), next.cors),
                    next.fetch_url,
                    next.policy,
                ),
                decode_limits(self.stats.decoded_bytes),
            );
            match net.pool.try_submit(Place::later(&retry.fetch_url), job) {
                Ok(()) => {
                    self.active.insert(request, ((next.url, next.cors), token));
                    self.wait.accepted();
                    refused_last = Some(false);
                }
                Err(SubmitError::Busy) => {
                    // Every worker is busy and the queue is full: try again later, in order,
                    // within the document's one deadline.
                    self.queue.push_front(retry);
                    self.wait.refused(&net.hub);
                    refused_last = Some(true);
                    break;
                }
                Err(_) => {
                    // The pool is gone: the image stays broken.
                    self.loading.remove(&(next.url.clone(), next.cors));
                    self.exclusive.remove(&(next.url.clone(), next.cors));
                    self.resources.insert((next.url, next.cors), None);
                    self.stats.failed += 1;
                }
            }
        }
        self.wait.settle(refused_last, self.queue.is_empty());
        self.refresh_counts();
    }
}

/// The decode limits for an image started now: what is left of the decoded-pixel budget limits
/// its pixels.
pub(crate) fn decode_limits(decoded_bytes: u64) -> ImageLimits {
    let left = limits::MAX_DECODED_IMAGES_TOTAL_BYTES.saturating_sub(decoded_bytes);
    ImageLimits {
        max_encoded_bytes: limits::MAX_IMAGE_BYTES,
        max_side: limits::MAX_IMAGE_SIDE,
        max_pixels: limits::MAX_IMAGE_PIXELS.min(left / 4),
        ..ImageLimits::DEFAULT
    }
}

fn policy_allows(
    policy: &dyn ResourcePolicy,
    (document_url, initiator): (&Url, &Origin),
    url: &Url,
    redirected: bool,
    cors: CrossOrigin,
) -> bool {
    let request = ResourceRequest {
        url: url.clone(),
        destination: Destination::Image,
        document_url: document_url.clone(),
        initiator: initiator.clone(),
        redirected,
        mode: cors.request_mode(),
    };
    policy.resource_request(&request) == ResourceDecision::Allow
}

/// The job that fetches and decodes one image on a worker. `urls` is the document URL with the
/// document's real origin, the URL the page looked up and the URL to fetch (upgraded for mixed
/// content).
fn fetch_job(
    fetcher: Arc<dyn Fetcher>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    (hub, tx): (Arc<WakeHub>, Sender<ImageResult>),
    (stopped, cancel): (CancelToken, CancelToken),
    (generation, request): (u64, u64),
    ((document_url, initiator), top_url, (url, cors), fetch_url, referrer_policy): (
        (Url, Origin),
        Option<Url>,
        Key,
        Url,
        ReferrerPolicy,
    ),
    decode: ImageLimits,
) -> Job {
    Box::new(move || {
        // A panicking fetcher or decoder must not kill the worker or leave the image pending.
        // A job that waited in the pool behind another is given up without starting a request
        // when its loader has stopped all pending fetches.
        let (encoded, outcome) = if stopped.is_cancelled() {
            (0, ImageOutcome::Failed)
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                fetch_image(
                    &*fetcher,
                    policy.as_deref(),
                    (&document_url, &initiator, top_url.as_ref()),
                    (&fetch_url, cors),
                    referrer_policy,
                    &cancel,
                    &decode,
                )
            }))
            .unwrap_or((0, ImageOutcome::Failed))
        };
        // The page may be gone; a failed send is fine.
        // Return a completion even on cancellation, releasing this worker's slot.
        // Do not retain decoded pixels after cancellation.
        let outcome = if cancel.is_cancelled() {
            ImageOutcome::Failed
        } else {
            outcome
        };
        if tx
            .send(ImageResult {
                generation,
                request,
                url,
                cors,
                encoded,
                outcome,
            })
            .is_ok()
        {
            hub.wake();
        }
    })
}

/// Fetches `url` (redirects followed under the policy of every hop), reads the body under
/// `MAX_IMAGE_BYTES` and decodes it. A non-2xx status, a read error and an undecodable body
/// (a non-image, a corrupt or oversized image) are failures; the type is by signature, the
/// `Content-Type` is not trusted. `initiator` is the document's real origin (opaque for a
/// sandboxed frame: `Origin: null`, and no response is same-origin with it).
fn fetch_image(
    fetcher: &dyn Fetcher,
    policy: Option<&dyn ResourcePolicy>,
    (document_url, initiator, top_url): (&Url, &Origin, Option<&Url>),
    (url, cors): (&Url, CrossOrigin),
    referrer_policy: ReferrerPolicy,
    cancel: &CancelToken,
    decode: &ImageLimits,
) -> (u64, ImageOutcome) {
    if let Some(policy) = policy
        && !policy_allows(policy, (document_url, initiator), url, false, cors)
    {
        return (0, ImageOutcome::Blocked);
    }
    let mut request = FetchRequest::new(url.clone(), Destination::Image);
    request.referrer_policy = referrer_policy;
    request.initiator = Some(initiator.clone());
    // `<img crossorigin>`: `cors` mode (after the initiator is set).
    let mut request = cors.apply(request);
    request.top_level_url = Some(top_url.unwrap_or(document_url).clone());
    request.headers.push(("Accept".into(), ACCEPT.into()));
    let fetch_limits = FetchLimits::new(limits::MAX_IMAGE_BYTES, cancel.clone());
    let mut ctx = PolicyContext::new(Initiator::Document(document_url));
    ctx.referrer_source = Some(document_url);
    let mut hop_blocked = false;
    let mut hook = |hop: &lode_net::redirect::RedirectHop<'_>| match policy {
        Some(p) if !policy_allows(p, (document_url, initiator), hop.to, true, cors) => {
            hop_blocked = true;
            HopDecision::Deny
        }
        _ => HopDecision::Follow,
    };
    let mut response = match fetch_with_redirects(fetcher, request, ctx, &mut hook, &fetch_limits) {
        Ok(r) => r,
        Err(_) => {
            let outcome = if hop_blocked {
                ImageOutcome::Blocked
            } else {
                ImageOutcome::Failed
            };
            return (0, outcome);
        }
    };
    if !(200..300).contains(&response.response.status) {
        return (0, ImageOutcome::Failed);
    }
    let Ok(body) = response.read_body() else {
        return (0, ImageOutcome::Failed);
    };
    let encoded = body.len() as u64;
    // Under `nosniff` the declared type must be the image type the signature shows.
    let kind = sniff_image(response.content_type(), response.nosniff(), &body);
    let limits = *decode;
    let decoded = crate::net::compute(move || match kind? {
        ImageKind::Svg => Some(lode_svg::decode(&body, &limits)),
        _ => Some(lode_image::decode(&body, &limits)),
    });
    let Some(decoded) = decoded else {
        return (encoded, ImageOutcome::Failed);
    };
    match decoded {
        Ok(image) => {
            // A successful CORS request has already passed lode-net's checks.
            // For no-cors require the entire redirected chain to be same-origin.
            // An opaque initiator is same-origin with no URL.
            let clean = cors.is_cors()
                || response
                    .chain
                    .iter()
                    .chain([&response.url])
                    .all(|u| initiator.same_origin(&Origin::of(u)));
            let timing = Box::new(response.timing().clone());
            let hops = match response.chain.split_first() {
                Some((_, rest)) => rest.iter().chain([&response.url]).cloned().collect(),
                None => Vec::new(),
            };
            (encoded, ImageOutcome::Decoded(image, clean, timing, hops))
        }
        Err(_) => (encoded, ImageOutcome::Failed),
    }
}

/// Loads the images of the `background-image: url()` layers of `tree` (absolute, or resolved
/// against the document base URL) into [`PageImages::backgrounds`]. Safe to call again after a
/// restyle: URLs already looked up are not fetched again, and one that arrived since is picked up.
/// Returns whether one was. The same for the files that `<use>` elements refer to.
pub(crate) fn load_backgrounds(
    images: &mut PageImages,
    document: &Document,
    tree: &lode_layout::LayoutTree,
) -> bool {
    let mut any = images.load_sprites(document, tree);
    for style_url in lode_layout::background_urls(tree, limits::MAX_SUBRESOURCE_REQUESTS) {
        if images.backgrounds.contains_key(&style_url) {
            continue;
        }
        let Some(url) = resolve(&images.base, &style_url) else {
            continue;
        };
        if !images.exclusive.is_empty() {
            images.exclusive.remove(&(url.clone(), CrossOrigin::None));
        }
        if let Some(image) = images.image_of(&url, CrossOrigin::None, images.referrer_policy) {
            let image = images.at_fragment(image, &fragment_of(&style_url));
            images.backgrounds.insert(style_url, image);
            any = true;
        }
    }
    any
}

/// Loads the images of the `shape-outside: url()` values of `tree` (absolute, or resolved
/// against the document base URL) into [`ImageMap::shapes`] in CORS anonymous mode, as CSS
/// Shapes 1 §4 requires for shape images. Returns whether one was loaded (the layout then has to
/// run again). Safe to call again after a restyle: URLs already looked up are not fetched again.
pub(crate) fn load_shapes(images: &mut PageImages, tree: &lode_layout::LayoutTree) -> bool {
    let mut any = false;
    for style_url in lode_layout::shape_outside_urls(tree, limits::MAX_SUBRESOURCE_REQUESTS) {
        if images.by_node.shapes.contains_key(&style_url) {
            continue;
        }
        let Some(url) = resolve(&images.base, &style_url) else {
            continue;
        };
        if !images.exclusive.is_empty() {
            images
                .exclusive
                .remove(&(url.clone(), CrossOrigin::Anonymous));
        }
        if let Some(image) = images.image_of(&url, CrossOrigin::Anonymous, images.referrer_policy) {
            let image = images.at_fragment(image, &fragment_of(&style_url));
            images.by_node.shapes.insert(style_url, image);
            any = true;
        }
    }
    any
}

/// Gives the layout the images that `content` shows in `tree` and that [`load_backgrounds`] found.
/// Returns whether there is a new one: then `tree`, laid out without its size, is out of date.
pub(crate) fn take_content(images: &mut PageImages, tree: &lode_layout::LayoutTree) -> bool {
    let mut any = false;
    for url in lode_layout::content_urls(tree, limits::MAX_SUBRESOURCE_REQUESTS) {
        if !images.by_node.urls.contains_key(&url)
            && let Some(image) = images.backgrounds.get(&url)
        {
            images.by_node.urls.insert(url, image.clone());
            any = true;
        }
    }
    any
}

/// What an `<svg>` that is drawn again needs.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SvgChange {
    /// Only attributes for the styles changed, which tell themselves what else they change, and
    /// attributes that nothing but the drawing reads.
    Paint,
    Layout,
}

/// Adds the SVG elements to `svgs` that `node` is in, itself included: every `<svg>` that shows
/// it, and what another one can refer to. What is in a `<foreignObject>` is of another namespace,
/// and can be an `<svg>` with a drawing of its own.
fn svgs_around(document: &Document, node: NodeId, svgs: &mut NodeSet) {
    svgs.extend(
        std::iter::successors(Some(node), |&n| document.get(n)?.parent()).filter(|&n| {
            document
                .element(n)
                .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg)
        }),
    );
}

/// Whether the attribute `name` of `node` can only change the drawing that it is part of: the
/// element is inside of an `<svg>`, where nothing is laid out, and the attribute names no file.
pub(crate) fn only_drawn(document: &Document, node: NodeId, name: &str) -> bool {
    let svg = |n: NodeId| {
        document
            .element(n)
            .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg)
    };
    svg(node) && document.flat_parent(node).is_some_and(svg) && !name.ends_with("href")
}

/// Whether the mutations in `batch` changed something in an `<svg>`, which is then drawn again,
/// and in which.
pub(crate) fn affects_svg(
    document: &Document,
    batch: &lode_dom::MutationBatch,
) -> Option<(SvgChange, NodeSet)> {
    let mut svgs = NodeSet::default();
    let changes = batch.records.iter().filter_map(|m| {
        let mut change = SvgChange::Layout;
        let node = match m {
            lode_dom::Mutation::Attribute { node, name } => {
                if matches!(name.as_str(), "class" | "style") || only_drawn(document, *node, name) {
                    change = SvgChange::Paint;
                }
                Some(*node)
            }
            lode_dom::Mutation::Text { node } => document.get(*node).and_then(|n| n.parent()),
            lode_dom::Mutation::Children { parent, .. } => Some(*parent),
            _ => None,
        };
        let element = document.element(node?)?;
        if element.namespace != lode_dom::Namespace::Svg {
            return None;
        }
        svgs_around(document, node?, &mut svgs);
        Some(change)
    });
    let change = changes.max()?;
    Some((change, svgs))
}

/// The SVG elements in which the styles of something in `changes` changed.
pub(crate) fn restyled_svgs(
    document: &Document,
    changes: &[(NodeId, lode_css::ChangeKind)],
) -> NodeSet {
    let mut svgs = NodeSet::default();
    for &(n, _) in changes {
        svgs_around(document, n, &mut svgs);
    }
    svgs
}

/// Whether the mutations in `batch` can change the page's images: an overflowed log, a child
/// list change with an image in it or in an image, or an attribute change of `src`, `srcset`,
/// `sizes`, `loading` (an `<img>`) or `media` and `type` (a `<source>`); the element is checked by
/// the sync.
pub(crate) fn affects(doc: &Document, batch: &lode_dom::MutationBatch) -> bool {
    let of_image = |n: NodeId| doc.element(n).is_some_and(lode_dom::shows_images);
    // Each node is looked at once, however often a script moved it.
    let mut seen = NodeSet::default();
    let mut stack = Vec::new();
    let mut holds_image = |n: NodeId| {
        stack.push(n);
        while let Some(n) = stack.pop() {
            let Some(node) = doc.get(n).filter(|_| seen.insert(n)) else {
                continue;
            };
            if of_image(n) {
                return true;
            }
            if node.first_child().is_some() {
                stack.extend(doc.children(n));
            }
        }
        false
    };
    batch.overflowed
        || batch.records.iter().any(|m| match m {
            lode_dom::Mutation::Attribute { name, .. } => {
                matches!(
                    name.as_str(),
                    "src" | "srcset" | "sizes" | "media" | "type" | "crossorigin" | "loading"
                )
            }
            lode_dom::Mutation::Text { .. }
            | lode_dom::Mutation::State { .. }
            | lode_dom::Mutation::Canvas { .. }
            | lode_dom::Mutation::Editing { .. }
            | lode_dom::Mutation::Smil { .. } => false,
            lode_dom::Mutation::Children {
                parent,
                added,
                removed,
                ..
            } => {
                doc.may_have_images()
                    && (of_image(*parent) || added.iter().chain(removed).any(|&n| holds_image(n)))
            }
            // Any kind added later.
            _ => true,
        })
}

/// Most parts of drawings that a page chooses with the fragments of URLs; one more shows the
/// drawing as it is.
const MAX_FRAGMENTS: usize = 256;

/// The fragment of a URL as written in an attribute or a style, decoded; empty without one.
fn fragment_of(src: &str) -> String {
    src.trim_matches(|c: char| c.is_ascii_whitespace())
        .split_once('#')
        .map_or_else(String::new, |(_, f)| crate::fragment::percent_decode(f))
}

/// Resolves an `src` or `url()` value (leading and trailing ASCII white space removed) against
/// the document base URL, fragment removed. `None` for an empty or invalid reference. The one
/// place image references are resolved.
fn resolve(base: &Url, src: &str) -> Option<Url> {
    let src = src.trim_matches(|c: char| c.is_ascii_whitespace());
    if src.is_empty() {
        return None;
    }
    let mut url = lode_net::join_url(base, src)?;
    url.set_fragment(None);
    Some(url)
}

/// Most layouts one `sizes="auto"` selection may add to a single layout pass, so an image whose
/// own natural size changes its width cannot loop.
pub(crate) const MAX_AUTO_SIZES_LAYOUTS: usize = 4;

type ImageSnapshot = HashMap<NodeId, (u32, Option<Arc<DecodedImage>>)>;

/// The `<img>` entries of `map` (image and density), to compare before and after a selection.
fn image_snapshot(map: &lode_layout::ImageMap) -> ImageSnapshot {
    map.iter()
        .map(|(n, e)| (*n, (e.density.to_bits(), e.image.clone())))
        .collect()
}

/// Whether `map` still shows the images of `before` with the same densities.
fn images_match(before: &ImageSnapshot, map: &lode_layout::ImageMap) -> bool {
    before.len() == map.len()
        && before.iter().all(|(n, (density, image))| {
            map.get(n).is_some_and(|e| {
                *density == e.density.to_bits()
                    && match (image, &e.image) {
                        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                        (None, None) => true,
                        _ => false,
                    }
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn src_resolves_against_the_document() {
        let base = Url::parse("file:///a/b/page.html").unwrap();
        assert_eq!(
            resolve(&base, " img/x.png#frag ").unwrap().as_str(),
            "file:///a/b/img/x.png"
        );
        assert_eq!(
            resolve(&base, "/root.png").unwrap().as_str(),
            "file:///root.png"
        );
        assert!(resolve(&base, "   ").is_none());
        assert!(resolve(&base, "http://[bad").is_none());
    }

    /// A 1x1 PNG whose pixel is `(r, g, b)`, as a `data:` URL.
    fn tiny(r: u8, g: u8, b: u8) -> String {
        fn crc(bytes: &[u8]) -> u32 {
            let mut c = 0xFFFF_FFFFu32;
            for &x in bytes {
                c ^= u32::from(x);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xEDB8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut body = kind.to_vec();
            body.extend_from_slice(data);
            out.extend_from_slice(&body);
            out.extend_from_slice(&crc(&body).to_be_bytes());
        }
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        chunk(&mut png, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
        // zlib: stored block of the 4 bytes (filter 0, r, g, b).
        let raw = [0u8, r, g, b];
        let mut adler = (1u32, 0u32);
        for &x in &raw {
            adler.0 = (adler.0 + u32::from(x)) % 65521;
            adler.1 = (adler.1 + adler.0) % 65521;
        }
        let mut z = vec![0x78, 0x01, 0x01, 4, 0, !4, 0xFF];
        z.extend_from_slice(&raw);
        z.extend_from_slice(&((adler.1 << 16) | adler.0).to_be_bytes());
        chunk(&mut png, b"IDAT", &z);
        chunk(&mut png, b"IEND", &[]);
        let mut url = String::from("data:image/png;base64,");
        let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for c in png.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for k in 0..4 {
                url.push(if k <= c.len() {
                    t[(n >> (18 - 6 * k) & 63) as usize] as char
                } else {
                    '='
                });
            }
        }
        url
    }

    fn img_ids(doc: &Document) -> Vec<NodeId> {
        doc.descendants(doc.root())
            .filter(|&n| doc.is_element(n, "img"))
            .collect()
    }

    #[test]
    fn sync_follows_inserted_changed_and_removed_images() {
        let base = Url::parse("https://example.test/").unwrap();
        let a = tiny(255, 0, 0);
        let b = tiny(0, 0, 255);
        let mut doc = lode_html::parse(&format!("<body><img id=x src=\"{a}\">"));
        let mut imgs = load(
            &doc,
            &base,
            &base,
            false,
            lode_css::Viewport::default(),
            None,
            None,
        );
        let x = img_ids(&doc)[0];
        assert_eq!(imgs.by_node.len(), 1);
        let first = imgs.by_node[&x].image.clone().unwrap();

        // Changed src: the node gets the new image.
        doc.set_attribute(x, "src", b.clone());
        imgs.sync(&doc);
        assert_eq!(imgs.by_node.len(), 1);
        assert!(!Arc::ptr_eq(
            imgs.by_node[&x].image.as_ref().unwrap(),
            &first
        ));
        assert_eq!((imgs.stats.urls, imgs.stats.decoded), (2, 2));

        // Back to a known URL: reused, not decoded again.
        doc.set_attribute(x, "src", a.clone());
        imgs.sync(&doc);
        assert!(Arc::ptr_eq(
            imgs.by_node[&x].image.as_ref().unwrap(),
            &first
        ));
        assert_eq!((imgs.stats.urls, imgs.stats.decoded), (2, 2));

        // Inserted: a second image.
        let n = doc.create_element("img", Vec::new());
        doc.set_attribute(n, "src", b.clone());
        let body = doc
            .children(doc.root())
            .next()
            .and_then(|h| doc.children(h).nth(1));
        doc.append_child(body.unwrap_or(doc.root()), n).unwrap();
        imgs.sync(&doc);
        assert_eq!(imgs.by_node.len(), 2);
        assert_eq!(imgs.stats.elements, 2);

        // `src` removed: the entry goes. A broken `src` too.
        doc.remove_attribute(x, "src");
        imgs.sync(&doc);
        assert!(!imgs.by_node.contains_key(&x));
        assert_eq!(imgs.stats.elements, 1);
        doc.set_attribute(n, "src", "data:image/png;base64,AAAA");
        imgs.sync(&doc);
        assert!(imgs.by_node.is_empty());

        // Removed node: its entry is gone even though the node still exists detached.
        doc.set_attribute(n, "src", a);
        imgs.sync(&doc);
        assert!(imgs.by_node.contains_key(&n));
        doc.detach(n);
        imgs.sync(&doc);
        assert!(imgs.by_node.is_empty());
        assert_eq!(imgs.stats.elements, 0);
    }

    #[test]
    fn the_request_cap_holds_across_syncs() {
        let base = Url::parse("https://example.test/").unwrap();
        let mut doc = lode_html::parse("<body>");
        let mut imgs = load(
            &doc,
            &base,
            &base,
            false,
            lode_css::Viewport::default(),
            None,
            None,
        );
        let body = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "body"))
            .unwrap();
        let total = limits::MAX_SUBRESOURCE_REQUESTS + 5;
        for i in 0..total {
            let n = doc.create_element("img", Vec::new());
            doc.set_attribute(n, "src", tiny((i % 256) as u8, (i / 256) as u8, 7));
            doc.append_child(body, n).unwrap();
            if i % 300 == 0 {
                imgs.sync(&doc);
            }
        }
        imgs.sync(&doc);
        // Looked-up URLs include the 5 refused ones (remembered as failures).
        assert_eq!(imgs.stats.urls, total);
        assert_eq!(imgs.stats.decoded, limits::MAX_SUBRESOURCE_REQUESTS);
        assert_eq!(imgs.stats.failed, 5);
        assert_eq!(imgs.by_node.len(), limits::MAX_SUBRESOURCE_REQUESTS);
        assert_eq!(imgs.stats.elements, total);
    }

    /// A page that has used half of its budget gives up the images it no longer shows.
    #[test]
    fn images_that_nothing_shows_make_room_for_new_ones() {
        let base = Url::parse("https://a.test/").unwrap();
        let mut doc = lode_html::parse(&format!(
            "<img src='{}'><img src='{}'>",
            tiny(1, 0, 0),
            tiny(2, 0, 0)
        ));
        let mut imgs = load(
            &doc,
            &base,
            &base,
            false,
            lode_css::Viewport::default(),
            None,
            None,
        );
        let [gone, stays] = img_ids(&doc)[..] else {
            panic!("two images")
        };
        let used = (imgs.stats.decoded_bytes, imgs.encoded_total);
        let mut show = |imgs: &mut PageImages, red| {
            doc.set_attribute(gone, "src", tiny(red, 0, 0));
            imgs.sync(&doc);
        };
        show(&mut imgs, 3);
        assert_eq!(imgs.resources.len(), 3, "kept while there is room");
        for full in 0..3 {
            let before = (imgs.stats.decoded_bytes, imgs.encoded_total);
            match full {
                0 => imgs.stats.decoded_bytes += limits::MAX_DECODED_IMAGES_TOTAL_BYTES / 2,
                1 => imgs.encoded_total += limits::MAX_SUBRESOURCE_TOTAL_BYTES / 2,
                _ => {
                    for i in 0..limits::MAX_SUBRESOURCE_REQUESTS / 2 {
                        let url = Url::parse(&format!("https://a.test/{i}")).unwrap();
                        imgs.resources.insert((url, CrossOrigin::None), None);
                    }
                }
            }
            show(&mut imgs, 10 + full);
            show(&mut imgs, 20 + full);
            let decoded = |i: &PageImages| i.resources.values().flatten().count();
            assert_eq!(
                decoded(&imgs),
                3,
                "the one shown last goes with the next look-up"
            );
            match full {
                0 => imgs.stats.decoded_bytes -= limits::MAX_DECODED_IMAGES_TOTAL_BYTES / 2,
                1 => imgs.encoded_total -= limits::MAX_SUBRESOURCE_TOTAL_BYTES / 2,
                _ => {}
            }
            let after = (imgs.stats.decoded_bytes, imgs.encoded_total);
            assert!(after.0 <= before.0.max(used.0 * 2) && after.1 <= before.1.max(used.1 * 2));
        }
        assert!(imgs.by_node[&stays].image.is_some());
        assert_eq!(imgs.kept.len(), 3);
    }

    /// The PNG bytes of [`tiny`].
    fn tiny_png(r: u8, g: u8, b: u8) -> Vec<u8> {
        let url = Url::parse(&tiny(r, g, b)).unwrap();
        lode_net::data_url::decode_data_url(&url, limits::MAX_IMAGE_BYTES)
            .unwrap()
            .body
    }

    /// An embedder policy that blocks every request once `block` is set.
    struct Switch(Arc<std::sync::atomic::AtomicBool>);

    impl ResourcePolicy for Switch {
        fn resource_request(&self, _: &ResourceRequest) -> ResourceDecision {
            if self.0.load(Ordering::SeqCst) {
                ResourceDecision::Block
            } else {
                ResourceDecision::Allow
            }
        }
    }

    /// The images of a page whose `<img>` elements load the `https://a.test/` URLs `names`, in
    /// order, on `pool` (fetching through `mock`, under `policy`).
    fn images_on(
        pool: Arc<WorkerPool>,
        mock: Arc<lode_net::MockFetcher>,
        policy: Option<Arc<dyn ResourcePolicy>>,
        names: &[&str],
    ) -> (PageImages, Document, std::sync::mpsc::Receiver<ImageResult>) {
        let doc_url = Url::parse("https://a.test/").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let net = ImageNet {
            pool,
            fetcher: Some(mock as Arc<dyn Fetcher>),
            policy,
            hub: Arc::new(WakeHub::new()),
            tx,
            top_url: None,
            blobs: None,
            origin: None,
        };
        let html: String = names.iter().map(|n| format!("<img src=\"{n}\">")).collect();
        let doc = lode_html::parse(&format!("<body>{html}"));
        let imgs = load(
            &doc,
            &doc_url,
            &doc_url,
            false,
            lode_css::Viewport::default(),
            Some(net),
            None,
        );
        (imgs, doc, rx)
    }

    /// Applies results and retries every `POOL_RETRY_DELAY` of the pump clock from `start`
    /// until nothing is pending; returns the last pump time.
    fn pump_until_settled(
        imgs: &mut PageImages,
        rx: &std::sync::mpsc::Receiver<ImageResult>,
        start: Instant,
    ) -> Instant {
        let mut later = start;
        while imgs.pending() > 0 {
            while let Ok(r) = rx.try_recv() {
                imgs.apply(r);
            }
            assert!(later < start + Duration::from_secs(5), "never submitted");
            later += crate::net::POOL_RETRY_DELAY;
            imgs.retry_refused(later);
            std::thread::sleep(Duration::from_millis(5));
        }
        later
    }

    use crate::net::{MAX_POOL_WAIT, POOL_RETRY_DELAY, full_pool};
    use crate::{ResourceDecision, ResourcePolicy, ResourceRequest};
    use std::time::Duration;

    #[test]
    fn images_the_full_pool_refuses_are_retried_and_load() {
        let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mock = Arc::new(lode_net::MockFetcher::new());
        for (u, c) in [("https://a.test/a.png", 1), ("https://a.test/b.png", 2)] {
            mock.respond(u, 200, &[("Content-Type", "image/png")], &tiny_png(c, 0, 0));
        }
        let (mut imgs, doc, rx) = images_on(full_pool(&gate), mock, None, &["a.png", "b.png"]);
        // Refused, still pending (pending images, not broken ones), not retried before the
        // delay, and no failure.
        assert_eq!(imgs.pending(), 2);
        assert_eq!(imgs.stats.failed, 0);
        assert_eq!(imgs.by_node.len(), 2);
        assert!(imgs.take_events(&doc).is_empty());
        let now = Instant::now();
        let (failed, at) = imgs.retry_refused(now);
        assert!(!failed);
        assert_eq!(at, Some(now + POOL_RETRY_DELAY));
        assert_eq!(
            imgs.retry_refused(now + POOL_RETRY_DELAY / 2).1,
            Some(at.unwrap())
        );
        // The burst ends: the next retry submits them and the results apply.
        gate.store(true, Ordering::SeqCst);
        let later = pump_until_settled(&mut imgs, &rx, now);
        assert_eq!((imgs.stats.decoded, imgs.stats.failed), (2, 0));
        for n in img_ids(&doc) {
            assert!(imgs.by_node[&n].image.is_some());
        }
        let events = imgs.take_events(&doc);
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|(_, loaded)| *loaded));
        assert_eq!(imgs.retry_refused(later + MAX_POOL_WAIT), (false, None));
    }

    #[test]
    fn a_retried_image_is_checked_by_the_policy_in_force() {
        let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let block = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mock = Arc::new(lode_net::MockFetcher::new());
        mock.respond(
            "https://a.test/a.png",
            200,
            &[("Content-Type", "image/png")],
            &tiny_png(1, 2, 3),
        );
        let policy: Arc<dyn ResourcePolicy> = Arc::new(Switch(Arc::clone(&block)));
        let (mut imgs, _doc, rx) = images_on(full_pool(&gate), mock, Some(policy), &["a.png"]);
        assert_eq!(imgs.pending(), 1);
        // The policy changes while the image waits for the pool: the job submitted later is a
        // new one, checked by the policy in force then.
        block.store(true, Ordering::SeqCst);
        gate.store(true, Ordering::SeqCst);
        pump_until_settled(&mut imgs, &rx, Instant::now());
        assert_eq!((imgs.stats.decoded, imgs.stats.failed), (0, 1));
        assert_eq!(
            imgs.take_blocked(),
            vec![Url::parse("https://a.test/a.png").unwrap()]
        );
    }

    #[test]
    fn a_documents_queued_images_fail_together_when_the_pool_stays_full() {
        let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (mut imgs, doc, _rx) = images_on(
            full_pool(&gate),
            Arc::new(lode_net::MockFetcher::new()),
            None,
            &["a.png", "b.png", "c.png"],
        );
        assert_eq!(imgs.pending(), 3);
        // The pump clock is the embedder's: here an hour ahead of real time. The first pump
        // after the refusals stamps them, so the deadline is one `MAX_POOL_WAIT` from it.
        let begin = Instant::now() + Duration::from_secs(3600);
        assert_eq!(
            imgs.retry_refused(begin),
            (false, Some(begin + POOL_RETRY_DELAY))
        );
        let mut now = begin;
        while now + POOL_RETRY_DELAY < begin + MAX_POOL_WAIT - Duration::from_millis(50) {
            now += POOL_RETRY_DELAY;
            let (failed, at) = imgs.retry_refused(now);
            assert!(!failed);
            assert!(
                at.is_some_and(|at| at > now && at <= now + POOL_RETRY_DELAY),
                "{at:?}"
            );
            assert_eq!(imgs.pending(), 3);
            assert_eq!(imgs.stats.failed, 0);
        }
        // At the deadline all of them fail at once (broken images, error events), and nothing
        // waits any more.
        assert_eq!(imgs.retry_refused(begin + MAX_POOL_WAIT), (true, None));
        assert_eq!(imgs.pending(), 0);
        assert_eq!(imgs.stats.failed, 3);
        assert!(imgs.by_node.is_empty());
        let events = imgs.take_events(&doc);
        assert_eq!(events.len(), 3);
        assert!(events.iter().all(|(_, loaded)| !*loaded));
        assert_eq!(imgs.retry_refused(begin + MAX_POOL_WAIT * 2), (false, None));
        gate.store(true, Ordering::SeqCst);
    }

    /// A job whose loader gave up its pending fetches returns without calling the fetcher (a
    /// job the pool starts from the queue after `cancel_pending`).
    #[test]
    fn a_job_whose_loader_stopped_does_not_call_the_fetcher() {
        struct Count(Arc<std::sync::atomic::AtomicUsize>);

        impl Fetcher for Count {
            fn fetch(
                &self,
                _req: &FetchRequest,
                _cancel: &CancelToken,
            ) -> Result<lode_net::FetchResponse, lode_net::FetchError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Err(lode_net::FetchError::TimedOut)
            }
        }

        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (tx, _rx) = std::sync::mpsc::channel();
        let url = Url::parse("https://a.test/a.png").unwrap();
        let stopped = CancelToken::new();
        stopped.cancel();
        let job = fetch_job(
            Arc::new(Count(Arc::clone(&calls))),
            None,
            (Arc::new(WakeHub::new()), tx),
            (stopped, CancelToken::new()),
            (1, 1),
            (
                (url.clone(), Origin::of(&url)),
                None,
                (url.clone(), CrossOrigin::None),
                url,
                ReferrerPolicy::Default,
            ),
            decode_limits(0),
        );
        job();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}
