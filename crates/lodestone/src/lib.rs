//! Lodestone's public embedding API.
//!
//! This is the only crate an embedder (a test host, or later Ferrite) should
//! depend on. It does not expose DOM, style or layout types.
//!
//! # Threading and ownership
//!
//! [`Engine`] and [`View`] are deliberately `!Send`: the embedding model is
//! single-threaded, so create and use them on one thread (the embedder's UI
//! thread). The shared font context is an `Arc` and is itself thread-safe, so
//! this restriction can be lifted later without changing its ownership. The view never calls
//! back into the embedder except through [`EmbedderDelegate`] decision methods (and the optional
//! waker, see below), and those must not call back into the view. Everything else is reported
//! as [`ViewEvent`]s that the embedder drains with [`View::drain_events`] when it is ready, the
//! same "defer, then handle" model Ferrite uses for CEF callbacks.
//!
//! # Event loop: `pump`, `render` and the waker
//!
//! [`View::pump`] is the engine's turn: it performs queued navigations and runs the one
//! coalesced rendering update for everything that changed since the last turn (document
//! mutations, see [`View::mutate`]). It never blocks and returns a [`PumpStatus`]. An embedder
//! that wants to be told when to call it sets a waker with [`View::set_waker`]. [`View::render`]
//! runs the same rendering update first, so a frame always shows the latest document even if
//! the embedder never pumped.
//!
//! `load_url`, `load_html`, `reload`, `go_back` and `go_forward` queue a navigation and
//! return its [`NavigationId`], every navigation event carries that id, and a navigation that
//! was superseded is dropped (its only event is `LoadFailed` with [`LoadError::Aborted`]).
//! [`LoadMode`] decides when a queued navigation runs: by default ([`LoadMode::Immediate`]) the
//! load request itself runs it before returning, which is what simple embedders and the tests
//! want (an `http(s)` load then blocks until the response was read); with
//! [`LoadMode::Deferred`] only `pump()` runs it, and an `http(s)` document is fetched on a
//! worker thread of the engine's fixed pool and committed by the `pump()` that finds its
//! result (the waker is called when it is ready). `file:` and `about:blank` loads and
//! `load_html` stay synchronous inside `pump()`.
//! Everything that reads the document ([`View::title`], [`View::hit_test`],
//! [`View::document_height`], ...) shows the state of the last navigation or rendering update,
//! so in deferred mode call `pump()` (or `render()`) first.
//!
//! Networking is transport-free: an embedder passes an `Arc<dyn Fetcher>` in [`ViewServices`]
//! ([`Engine::create_view_with`]); without one `http(s)` fails with
//! [`LoadError::UnsupportedScheme`]. A new navigation, [`View::stop`] and dropping the view set
//! the cancel token of the load in flight. Document redirects are followed by the redirect
//! driver of `lode-net` (20 hops, URL policy per hop, a redirect to `file:` or a blocked scheme
//! fails with [`LoadError::Blocked`]); the final URL becomes the page URL and the history entry.
//! The response type is sniffed: `text/html` renders, `text/plain` renders as a `<pre>`
//! document, a PNG, JPEG, GIF or WebP response is an image document (see `image_document`).
//! Anything else, and every response with `Content-Disposition: attachment`, is a download
//! ([`ViewEvent::DownloadRequested`]; see the `download` module): the page stays and the engine
//! never writes a file.
//!
//! # Status
//!
//! Implemented: loading HTML strings, `file:` URLs (when allowed) and
//! `about:blank`; session history (back/forward/reload); resizing; vertical
//! scrolling; rendering to an RGBA frame; hit testing ([`View::hit_test`]); `http(s)` documents through
//! an embedder [`Fetcher`] (with redirects and MIME sniffing), an optional built-in error page
//! ([`EngineConfig::error_pages`]), pointer input (hover, cursor, link clicks; see
//! [`InputEvent`]). keyboard input (scroll keys, focus, Tab, Enter on links), form control editing and toggling (see the `forms` module), form submission, reset and `<label>` activation (see the `submit` module). Events reach scripts (see the `dom_events` module). JavaScript only behind the opt-in [`EngineConfig::scripting`] (classic scripts, see the `script` module). Subresources: `<img>` (`data:`, `file:`) and external stylesheets
//! (`<link rel=stylesheet>`, `@import`; `data:`, `file:` and the fetcher; `http(s)` sheets load on the worker pool in deferred mode,
//! see `docs/design/PHASE6_NETWORK_INPUT.md` M3.6).

mod animations;
mod base_url;
mod boundary;
mod boxes;
mod charset;
mod context;
mod crossorigin;
mod csp;
mod cssom;
mod details;
mod dom_events;
mod download;
mod favicon;
mod find;
mod fonts;
mod forms;
mod fragment;
mod frame_script;
mod frames;
pub use frames::remote::RemoteFrame;
mod image_document;
mod image_map;
mod images;
mod inner_text;
mod interaction;
mod keyboard;
mod pointer;
mod preload;
mod smooth;
mod touch;
pub use script::ScriptLimits;
pub use touch::TouchPhase;
mod link_preload;
mod reading;
mod referrer;
mod refresh;
mod repaint;
mod responsive;
mod script;
mod script_fetch;
mod script_integrity;
mod script_loader;
mod script_loop;
mod script_modules;
mod script_navigation;
mod script_parse;
mod scroll;
mod scroll_anchor;
mod scrollbar;
mod selection;
mod sheet_events;
mod storage;
mod stylesheets;
mod submit;
mod text_fragment;
mod theme_color;
mod transitions;
mod visible;
mod wheel_blockers;
mod windows;
pub use lode_js::dom::permissions::{
    Decision as WebDecision, GamepadSnapshot, PickedFile, Request as WebRequest, SpeechVoice,
};
#[doc(hidden)]
pub use windows::exercise_mail;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod dirty;
#[cfg(test)]
mod incremental_layout;
mod net;
use dirty::DirtySet;
pub use lode_js::dom::storage::{StorageChange, StorageError};
pub use lode_net::{
    CancelToken, CredentialsMode, Destination, FetchError, FetchRequest, FetchResponse, Fetcher,
    Origin, RequestMode,
};
pub use lode_text::MAX_FONT_DATA_BYTES;
use net::{NetState, WorkerPool};
pub use net::{ResourceDecision, ResourcePolicy, ResourceRequest, ViewServices};
pub use storage::{StorageBackend, StorageConfig, StorageEntry};

use lode_layout::Size;
use lode_text::FontContext;

pub use context::{ContextImage, ContextInfo, ContextLink};
pub use find::{FindOptions, FindResult};
pub use fonts::FontStats;
pub use frame_script::MAX_SCRIPTED_FRAMES;
pub use frames::FrameHit;
pub use images::ImageStats;
pub use keyboard::{Key, LINE_PX as KEY_LINE_PX, ScrollKeys};
pub use lode_css::Color;
pub use lode_html::Encoding;
pub use lode_js::ConsoleLevel;
pub use lode_layout::LayoutTimings;
pub use lode_layout::Rect;
pub use lode_layout::StickyShift;
pub use pointer::{Cursor, CursorBitmap, Modifiers, OpenDisposition, PointerButton};
pub use scroll::MAX_WHEEL_REGIONS;
pub use scrollbar::{MAX_SCROLLBAR_BOXES, MIN_THUMB, ScrollbarInfo, THICKNESS, THIN_THICKNESS};
pub use stylesheets::StylesheetStats;
pub use submit::SubmissionBlocked;
pub use url::Url;
pub use visible::{MAX_READ_CONTROLS, MAX_READ_TEXT, PageContent, PageControl};
pub use windows::{MAX_PERMISSION_DECISION_BYTES, MAX_PERMISSION_DECISIONS};

/// Engine-wide configuration.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Whether `file:` URLs may be loaded at all. Off by default: an embedder
    /// must opt in. Even when on, every navigation still goes through
    /// [`EmbedderDelegate::navigation_request`].
    pub allow_file_urls: bool,
    /// Largest document (in bytes) that will be loaded from a file.
    pub max_document_bytes: u64,
    /// Whether `font-family` names are matched against the operating system's fonts, loaded
    /// lazily (at most `lode_text::MAX_SYSTEM_FACES` faces, none from a file over
    /// `lode_text::MAX_FONT_FILE_BYTES`). Off by default: text then uses only the bundled
    /// faces and renders the same on every machine. The generic families keep their bundled
    /// faces; system fonts are tried for named families and for characters no loaded face has.
    pub system_fonts: bool,
    /// Whether a failed top-level navigation shows the built-in error page (a document that
    /// names the failed URL and the reason, no subresources, no script) in place of the current
    /// page. `LoadFailed` is queued either way. Off by default: the current document then stays,
    /// as before. Not shown for `Aborted` (superseded or stopped), `Denied` (the embedder's own
    /// decision) or an unparsable URL. The page takes the failed URL and a history entry whose
    /// reload retries the real URL; no `LoadFinished` is queued for it.
    pub error_pages: bool,
    /// Whether views paint overlay scrollbars for the viewport and for scroll containers and let
    /// the pointer drag and click them (see the `scrollbar` module: [`View::scrollbars`]). Off by
    /// default, so a page renders exactly as its layout says and full-page comparisons do not
    /// get a scrollbar; an embedder with a window turns it on.
    pub show_scrollbars: bool,
    /// Whether [`View::pump`] paces the rendering updates of a page: at most one per frame
    /// (1/60 s), and after a slow one (for example a big page whose resources arrive one by one)
    /// it leaves other work as much time as the update took, at most 50 ms. What waits is part
    /// of the next update; input, [`View::render`] and scripts that read geometry never wait. Off
    /// by default, so that one pump shows everything done before it; an embedder with a window
    /// turns it on.
    pub frame_pacing: bool,
    /// Whether HTML pages run classic scripts. External scripts require an HTTP(S) document
    /// and fetcher (see the `script` module and decision D16). Off by default: no
    /// script context is created, `<noscript>` renders, and nothing about a page changes. With it
    /// on, documents are parsed with the scripting flag (`<noscript>` content is not rendered),
    /// `console.log` and friends become [`ViewEvent::Console`] and uncaught errors
    /// [`ViewEvent::ScriptError`].
    ///
    /// **Stack:** the JavaScript parser and VM recurse on the native stack, so an embedder that
    /// turns this on must create and drive its [`View`]s on a thread with a large stack, **64 MiB
    /// or more** (the tests use 256 MiB; the memory is reserved, not committed). A default 2 or
    /// 8 MiB stack can overflow, and a stack overflow aborts the process.
    ///
    /// Not a security boundary: script runs in the embedder's process (see `SECURITY_MODEL.md`);
    /// do not enable it for untrusted pages before the sandbox of phase 12. Modules, scripts in
    /// `<iframe>` documents and scripts in XHTML documents remain inert.
    ///
    /// Timers (`setTimeout`, `setInterval`), `queueMicrotask`, `requestAnimationFrame`,
    /// `performance.now()` and unhandled promise rejections run from [`View::pump`] on the clock
    /// of the `now` passed to it: an embedder that wants timers must keep pumping (the waker
    /// and `PumpStatus::next_wakeup` say when).
    pub scripting: bool,
    /// Bounds on each page's scripts, frames included (see [`ScriptLimits`]).
    pub script_limits: ScriptLimits,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            allow_file_urls: false,
            max_document_bytes: 16 * 1024 * 1024,
            system_fonts: false,
            error_pages: false,
            show_scrollbars: false,
            frame_pacing: false,
            scripting: false,
            script_limits: ScriptLimits::default(),
        }
    }
}

/// One engine instance: shared resources (fonts) for its views.
#[derive(Debug)]
pub struct Engine {
    config: EngineConfig,
    storage: Rc<storage::Partition>,
    fonts: Arc<FontContext>,
    /// The worker pool shared by this engine's views (threads start on the first network load).
    pool: Arc<WorkerPool>,
    /// Keeps the engine `!Send` on purpose (single-threaded embedding model).
    _not_send: PhantomData<Rc<()>>,
}

impl Engine {
    pub fn new(config: EngineConfig) -> Engine {
        let fonts = if config.system_fonts {
            FontContext::with_system_fonts()
        } else {
            FontContext::with_bundled_fonts()
        };
        Self::with_fonts(config, fonts)
    }

    /// Use a host-supplied snapshot instead of platform discovery. A
    /// sandboxed host can transfer public font bytes without exposing paths.
    /// The normal system font opt-in still applies.
    pub fn with_font_data(config: EngineConfig, files: Vec<Vec<u8>>) -> Engine {
        let fonts = if config.system_fonts && !files.is_empty() {
            FontContext::with_font_data(files)
        } else {
            FontContext::with_bundled_fonts()
        };
        Self::with_fonts(config, fonts)
    }

    fn with_fonts(config: EngineConfig, fonts: FontContext) -> Engine {
        Engine {
            config,
            fonts: Arc::new(fonts),
            pool: Arc::new(WorkerPool::new()),
            storage: Rc::new(storage::Partition::new(StorageConfig::default())),
            _not_send: PhantomData,
        }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Creates a view (one browsing context with its own session history).
    pub fn create_view(&self, config: ViewConfig, delegate: Box<dyn EmbedderDelegate>) -> View {
        self.create_view_with(config, ViewServices::new(delegate))
    }

    /// Creates a view with the given [`ViewServices`] (delegate, fetcher, resource policy).
    pub fn create_view_with(&self, config: ViewConfig, services: ViewServices) -> View {
        let ViewServices {
            delegate,
            fetcher,
            policy,
        } = services;
        let delegate: Rc<dyn EmbedderDelegate> = Rc::from(delegate);
        View {
            engine_config: self.config.clone(),
            anim_now: None,
            updating: None,
            last_update: None,
            windows: windows::WindowTree::new_tree(Rc::clone(&delegate)),
            frame_turn: 0,
            outer_origins: None,
            outer_referrer: None,
            controls_read: Vec::new(),
            focus_exit: false,
            hidden: false,
            compositor_glides: false,
            max_touch: 0,
            online: true,
            touches: Default::default(),
            touch_mouse: false,
            local_storage: self.storage.clone(),
            session_storage: self.storage.session(),
            fonts: Arc::clone(&self.fonts),
            delegate,
            viewport: config.sanitized(),
            embedder_viewport: config.sanitized(),
            zoom: 1.0,
            environment: lode_css::Environment::default(),
            history: Vec::new(),
            history_index: None,
            next_script_position: None,
            next_document: 1,
            page: None,
            scroll_y: 0.0,
            events: VecDeque::new(),
            load_mode: LoadMode::default(),
            subresource_mode: LoadMode::default(),
            pending: Vec::new(),
            next_navigation: 1,
            net: NetState::new(Arc::clone(&self.pool), fetcher, policy),
            inflight: None,
            ahead: None,
            frame_wanted: false,
            load_finished_waiting: None,
            counters: DebugCounters::default(),
            header_refresh: None,
            text_directive: None,
            header_modified: None,
            document_referrer: None,
            header_referrer_policy: lode_net::ReferrerPolicy::Default,
            header_csp: lode_net::Csp::default(),
            document_status: 0,
            document_timing: None,
            next_is_xml: false,
            may_pause: false,
            image_seed: None,
            refresh_streak: 0,
            shown_favicon: None,
            shown_theme_color: None,
            pointer: pointer::PointerState::default(),
            sel_input: selection::InputState::default(),
            _not_send: PhantomData,
        }
    }
}

/// Wall-clock time of each pipeline stage for one run, and the sizes it produced.
/// See [`Engine::time_pipeline`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PipelineTimings {
    pub parse: std::time::Duration,
    pub style: std::time::Duration,
    pub layout: std::time::Duration,
    /// Display-list construction plus the culling index.
    pub paint: std::time::Duration,
    /// Rasterizing the viewport at scroll position 0.
    pub raster: std::time::Duration,
    /// Nodes in the DOM (elements, text, comments and the document).
    pub dom_nodes: usize,
    pub display_items: usize,
}

impl Engine {
    /// Runs the same pipeline as a load plus one [`View::render`] (parse, style,
    /// layout, display list, raster) on `html` and times each stage with
    /// [`std::time::Instant`]. The result is discarded; no view state changes.
    /// For benchmarking tools such as `lode-shell --bench`.
    pub fn time_pipeline(&self, html: &str, viewport: ViewConfig) -> PipelineTimings {
        use std::time::Instant;
        let viewport = viewport.sanitized();
        let t = Instant::now();
        let parsed = lode_html::parse_document(html);
        let parse = t.elapsed();
        let document = parsed.document;

        let author = lode_css::author_stylesheets(&document);
        let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(author.iter());
        let (_styles, layout, style, layout_time) = style_and_layout(
            &document,
            &sheets,
            &self.fonts,
            viewport.style_viewport(),
            lode_css::Environment::default(),
            viewport.css_size(),
            None,
            (
                &lode_layout::LayoutCache::new(),
                &lode_layout::ImageMap::new(),
            ),
            ScrollView::none(),
        );

        let t = Instant::now();
        // Sticky boxes are placed for the top of the page.
        let display_list = if lode_layout::has_viewport_effects(&layout) {
            let top = lode_layout::Point { x: 0.0, y: 0.0 };
            lode_paint::build_display_list(&lode_layout::viewport_for_paint(&layout, top))
        } else {
            lode_paint::build_display_list(&layout)
        };
        let display_index = lode_paint::DisplayIndex::build(&display_list);
        let paint = t.elapsed();

        let t = Instant::now();
        let image = lode_paint::rasterize_viewport_indexed(
            &display_list,
            &display_index,
            &self.fonts,
            viewport.width,
            viewport.height,
            viewport.scale_factor,
            lode_layout::Point { x: 0.0, y: 0.0 },
        );
        let raster = t.elapsed();
        std::hint::black_box(&image);

        PipelineTimings {
            parse,
            style,
            layout: layout_time,
            paint,
            raster,
            dom_nodes: document.len(),
            display_items: display_list.items.len(),
        }
    }
}

/// Timings of one style + layout + display-list pass, see [`Engine::time_resize`].
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct PassTimings {
    pub style: std::time::Duration,
    /// Layout by stage (see [`lode_layout::LayoutTimings`]); sums every container-query pass.
    pub layout: lode_layout::LayoutTimings,
    /// Display list plus hit map plus culling index, as a view rebuilds them after layout.
    pub paint: std::time::Duration,
}

impl PassTimings {
    /// Style + layout + paint.
    pub fn total(&self) -> std::time::Duration {
        self.style + self.layout.total + self.paint
    }
}

/// Timings of a full load and of a resize, see [`Engine::time_resize`].
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ResizeTimings {
    pub parse: std::time::Duration,
    /// The first style + layout + paint at the initial width.
    pub full: PassTimings,
    /// The same pass after a width change, as [`View::resize`] runs it.
    pub resize: PassTimings,
    pub dom_nodes: usize,
    pub display_items: usize,
    /// Entries and estimated bytes of the layout cache after both passes, and whether it
    /// reached its cap ([`lode_layout::MAX_CACHE_BYTES`]) and stopped storing.
    pub cache_entries: usize,
    pub cache_bytes: usize,
    pub cache_full: bool,
}

impl Engine {
    /// Times a full pipeline run at `viewport` and then a resize to `resized_width` (device
    /// pixels, same height), each by stage, mirroring what [`View::load_html`] and
    /// [`View::resize`] do (a resize recomputes styles, lays out again and rebuilds the display
    /// list). The result is discarded. For `lode-shell --timings`.
    pub fn time_resize(
        &self,
        html: &str,
        viewport: ViewConfig,
        resized_width: u32,
    ) -> ResizeTimings {
        use std::time::Instant;
        let viewport = viewport.sanitized();
        let t = Instant::now();
        let parsed = lode_html::parse_document(html);
        let parse = t.elapsed();
        let document = parsed.document;
        let author = lode_css::author_stylesheets(&document);
        let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(author.iter());
        // One cache for both passes, as a view keeps one for the life of its document.
        let cache = lode_layout::LayoutCache::new();
        let pass = |config: ViewConfig| {
            let mut stages = lode_layout::LayoutTimings::default();
            let (_styles, layout, style, _) = style_and_layout(
                &document,
                &sheets,
                &self.fonts,
                config.style_viewport(),
                lode_css::Environment::default(),
                config.css_size(),
                Some(&mut stages),
                (&cache, &lode_layout::ImageMap::new()),
                ScrollView::none(),
            );
            let t = Instant::now();
            let (list, _hits) = lode_paint::build_display_list_with_hits(&layout);
            let index = lode_paint::DisplayIndex::build(&list);
            let paint = t.elapsed();
            std::hint::black_box(&index);
            let timings = PassTimings {
                style,
                layout: stages,
                paint,
            };
            (timings, list.items.len())
        };
        let (full, _) = pass(viewport);
        let (resize, display_items) = pass(
            ViewConfig {
                width: resized_width,
                ..viewport
            }
            .sanitized(),
        );
        ResizeTimings {
            parse,
            full,
            resize,
            dom_nodes: document.len(),
            display_items,
            cache_entries: cache.len(),
            cache_bytes: cache.bytes(),
            cache_full: cache.is_full(),
        }
    }
}

/// Page zoom limits (see [`View::set_zoom`]).
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;

/// Safe-area insets of the display in CSS px, for the CSS environment variables
/// `safe-area-inset-top`, `-right`, `-bottom` and `-left` (or the `safe-area-max-inset-*`
/// set); see [`View::set_safe_area_insets`] and [`View::set_safe_area_max_insets`]. Negative
/// or non-finite values count as 0, and the default is 0 on every side.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SafeAreaInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Viewport of a view, in device pixels, plus the device scale factor
/// (device pixels per CSS pixel).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ViewConfig {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

impl Default for ViewConfig {
    fn default() -> Self {
        ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        }
    }
}

impl ViewConfig {
    fn sanitized(self) -> ViewConfig {
        let scale = if self.scale_factor.is_finite() && self.scale_factor > 0.0 {
            self.scale_factor.clamp(0.25, 8.0)
        } else {
            1.0
        };
        ViewConfig {
            width: self.width.clamp(1, 16384),
            height: self.height.clamp(1, 16384),
            scale_factor: scale,
        }
    }

    fn style_viewport(&self) -> lode_css::Viewport {
        let size = self.css_size();
        lode_css::Viewport {
            width: size.width,
            height: size.height,
            device_pixel_ratio: self.scale_factor,
        }
    }

    fn css_size(&self) -> Size {
        Size {
            width: self.width as f32 / self.scale_factor,
            height: self.height as f32 / self.scale_factor,
        }
    }
}

/// Why a navigation is happening.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NavigationCause {
    /// [`View::load_url`] or [`View::load_html`] from the embedder.
    Embedder,
    BackForward,
    Reload,
    /// A click on a link in the document (see [`InputEvent::PointerUp`]).
    LinkClick,
    /// A page script changed location or called assign/replace.
    Script,
    /// A form submission (a submit button, or Enter in a field); see the `submit` module. The
    /// delegate is asked like for a link, with the action URL (after the query of a `GET`
    /// submission was set) and what a `POST` sends.
    FormSubmit,
    /// A declarative refresh fired (`<meta http-equiv=refresh>` or the `Refresh` header; see the
    /// `refresh` module). The delegate is asked with the target URL like for a link; a reload of
    /// the same document asks with its URL.
    Refresh,
}

#[derive(Clone, Debug)]
pub struct NavigationRequest {
    pub url: Url,
    pub cause: NavigationCause,
    /// The `Referer` that goes with it, as the page's Referrer Policy says. `None` as well for a
    /// question about where a redirect led.
    pub referrer: Option<Url>,
    /// It takes the place of the current history entry.
    pub replaces: bool,
    /// What a form sends with `POST`. `None` for a `GET` and for every other cause.
    pub post: Option<PostData>,
}

/// The body of a form's `POST`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostData {
    pub body: Vec<u8>,
    pub content_type: String,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NavigationDecision {
    Allow,
    Deny,
}

/// How [`EmbedderDelegate::permission_request`] answers a permission request.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Deny,
}

/// One permission decision the view's delegate made, kept in a bounded record (see
/// [`View::permission_decisions`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionDecisionRecord {
    /// The requesting origin, ASCII serialization (never `"null"`: opaque origins are refused
    /// without asking).
    pub origin: String,
    /// What the document asked for.
    pub request: WebRequest,
    /// What the delegate answered.
    pub decision: PermissionDecision,
}

/// Decisions the engine asks the embedder for. Implementations must not call
/// back into the [`View`].
pub trait EmbedderDelegate {
    fn navigation_request(&self, _request: &NavigationRequest) -> NavigationDecision {
        NavigationDecision::Allow
    }

    /// Answers a permission request ([`WebRequest`]) from a document of `origin` (its ASCII
    /// serialization, never `"null"`) before the page's script sees a result. `Allow` lets the
    /// request reach the permission handler installed with [`View::set_permission_handler`]
    /// (whose detailed answer is used) or, without one, grants it; `Deny` refuses it without
    /// using the handler's answer. A denied [`WebRequest::BeforeUnload`] means no prompt, so
    /// the document may still leave. Every non-opaque request is answered here and recorded in
    /// a bounded list ([`View::permission_decisions`]). Denies by default, so a delegate that
    /// only allows navigations ([`AllowAll`]) denies every permission request.
    ///
    /// `document.fullscreenEnabled` and the fullscreen request need a handler installed with
    /// [`View::set_permission_handler`]; without one they stay disabled even if this allows
    /// [`WebRequest::Fullscreen`].
    fn permission_request(&self, _origin: &str, _request: &WebRequest) -> PermissionDecision {
        PermissionDecision::Deny
    }
}

/// A delegate that allows every navigation the engine configuration permits.
///
/// It keeps the trait's default permission answer (deny), so headless embedders using it deny
/// every permission request unless they wrap it in a delegate that overrides
/// [`EmbedderDelegate::permission_request`].
#[derive(Debug, Default)]
pub struct AllowAll;

impl EmbedderDelegate for AllowAll {}

/// Why a load failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadError {
    InvalidUrl(String),
    /// The scheme is not supported, e.g. `ftp`, `data`, or `http(s)` without a fetcher.
    UnsupportedScheme(String),
    /// `file:` URLs are disabled in [`EngineConfig`].
    FileAccessDisabled,
    /// The embedder's delegate denied the navigation.
    Denied,
    /// The document is larger than [`EngineConfig::max_document_bytes`].
    TooLarge {
        limit: u64,
    },
    /// An I/O failure. Non-regular `file:` targets (directories, devices,
    /// FIFOs) fail with the message `not a regular file` without being opened.
    Io(String),
    /// The navigation was cancelled: a newer navigation was requested (before this one ran or
    /// while it was loading), or [`View::stop`] was called.
    Aborted,
    /// URL policy refused the request (bad port, ...); the text says why.
    Blocked(String),
    /// A transport failure (DNS, connection, TLS, protocol), or the network queue was full.
    Network(String),
    /// The load did not finish within the total time limit (120 s).
    TimedOut,
    /// The response is not a document the engine renders (`mime` is the `Content-Type` essence).
    NotRenderable {
        mime: String,
    },
    /// More than 20 redirects (a loop, or a very long chain).
    TooManyRedirects,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::InvalidUrl(e) => write!(f, "invalid URL: {e}"),
            LoadError::UnsupportedScheme(s) => write!(f, "unsupported URL scheme: {s}"),
            LoadError::FileAccessDisabled => f.write_str("file: URLs are disabled"),
            LoadError::Denied => f.write_str("navigation denied by the embedder"),
            LoadError::TooLarge { limit } => write!(f, "document larger than {limit} bytes"),
            LoadError::Io(e) => write!(f, "I/O error: {e}"),
            LoadError::Aborted => f.write_str("cancelled"),
            LoadError::Blocked(why) => write!(f, "blocked: {why}"),
            LoadError::Network(e) => write!(f, "network error: {e}"),
            LoadError::TimedOut => f.write_str("timed out"),
            LoadError::NotRenderable { mime } => write!(f, "cannot render content of type {mime}"),
            LoadError::TooManyRedirects => f.write_str("too many redirects (limit 20)"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Identifies one navigation request (a `load_*`, `reload`, `go_back` or `go_forward` call). Ids
/// are unique within a view and increase in request order. Every navigation event carries the id
/// of the request that caused it, so an embedder can tell the events of a superseded or older
/// navigation from the current one.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NavigationId(u64);

impl NavigationId {
    /// The numeric value, for logging.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Things that happened in a view, in order. A successful load emits
/// `NavigationStarted`, `UrlChanged`, `TitleChanged` (only if the title
/// changed), `Diagnostics` (only if there were problems), `FrameInvalidated`
/// and `LoadFinished`, in that order; the navigation events carry the
/// [`NavigationId`] of the request. A later change of the title by a document
/// mutation emits `TitleChanged` too, and a rendering update that changed the
/// output emits `FrameInvalidated`.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewEvent {
    /// Answered first by the delegate's `permission_request`; with a permission handler
    /// installed, synchronously presented to the handler and then queued for the embedder.
    WebPermission {
        origin: String,
        request: WebRequest,
    },
    /// The first invalid control whose invalid event was not canceled.
    ValidationMessage {
        node: NodeHandle,
        message: String,
    },
    /// A page requested a simple dialog. The headless answer has already been supplied.
    SimpleDialog {
        kind: &'static str,
        message: String,
        default_value: Option<String>,
    },
    NavigationStarted {
        nav: NavigationId,
        url: Url,
    },
    UrlChanged {
        nav: NavigationId,
        url: Url,
    },
    TitleChanged {
        title: Option<String>,
    },
    LoadFinished {
        nav: NavigationId,
        url: Url,
    },
    LoadFailed {
        nav: NavigationId,
        url: String,
        error: LoadError,
    },
    /// A navigation turned out to be a download, not a page: the response had
    /// `Content-Disposition: attachment`, its type cannot be rendered, or the user activated an
    /// `<a download>` link to a same-origin or `data:` URL (a cross-origin `download` link is a
    /// normal navigation). The page stays as it is: no commit, no `UrlChanged`, no history entry,
    /// and no `LoadFailed`; the navigation ends with `LoadFinished` (its `url` is `url` below),
    /// right after this event. The response body was not read and the engine never writes a
    /// file: the embedder decides whether and where to save, and fetches `url` itself (a
    /// `data:` URL is carried whole). `suggested_filename` is a sanitised suggestion from an
    /// untrusted source (never empty, no path separators, at most 200 bytes), see the
    /// `download` module and `SECURITY_MODEL.md`; the embedder must still confirm it. `mime` is
    /// the `Content-Type` essence (the media type of a `data:` URL), if there is one. For a
    /// link, `NavigationStarted` is sent for `nav` only when the URL is `http(s)` (it is
    /// fetched for its headers).
    DownloadRequested {
        nav: NavigationId,
        url: Url,
        suggested_filename: String,
        mime: Option<String>,
    },
    /// The embedder's [`ResourcePolicy`] blocked a subresource of the page (an external
    /// stylesheet or a sheet it imports), once per URL and page. Subresources of the page's
    /// frame documents (frames, images, fonts, sheets) are reported the same way, with the
    /// page's `nav` and no frame named (a frame's sheet once per URL and frame document). The page's Content Security
    /// Policy blocking its inline scripts is reported the same way, once per page: `url` is the
    /// page's URL and `destination` is [`Destination::Script`]. `nav` is the navigation that
    /// created the page. Sent after `TitleChanged` and before `Diagnostics`, or, for a sheet
    /// first requested by a later DOM change, when that change is rendered.
    ResourceBlocked {
        nav: NavigationId,
        url: Url,
        destination: Destination,
    },
    /// The page's icon changed: the URL of the `<link rel=icon>` (or `shortcut icon`,
    /// `apple-touch-icon`) the engine picked, or `None` when the page has no usable icon link
    /// (then the embedder may try `/favicon.ico`; the engine fetches nothing). Sent at a commit,
    /// after `TitleChanged`, when the pick differs from the one last reported (so a view that
    /// never had an icon gets no event for a page without one, and `None` follows a page that
    /// had one), and again when a document mutation changes the pick. `nav` is the navigation
    /// that created the page. See the `favicon` module for the rule.
    FaviconChanged {
        nav: NavigationId,
        url: Option<Url>,
    },
    /// The page's theme colour changed: the colour of the first valid `<meta
    /// name="theme-color">` in the page document (see the `theme_color` module), or `None` when
    /// there is none. Sent at a commit, after `FaviconChanged`, when the pick differs from the
    /// one last reported (so a view that never had a theme colour gets no event for a page
    /// without one, and `None` follows a page that had one); again when a document mutation
    /// changes the pick; and when a viewport, zoom or safe-area change makes a `media` query
    /// match or stop matching. `nav` is the navigation that created the page. Read the current
    /// colour with [`View::theme_color`].
    ThemeColorChanged {
        nav: NavigationId,
        color: Option<Color>,
    },
    /// The rendered output changed; call [`View::render`].
    FrameInvalidated,
    /// The cursor changed. Use [`View::cursor_image`] when available, otherwise the keyword.
    CursorChanged {
        cursor: Cursor,
    },
    /// The link under the pointer changed: its URL (resolved against the document URL), or
    /// `None` when the pointer left the link. Only followable links are reported.
    HoveredLinkChanged {
        url: Option<Url>,
    },
    /// A click asked for a new view instead of navigating this one (Ctrl, Meta or middle click,
    /// or `target="_blank"`). The embedder decides what to do; nothing happens in this view.
    OpenInNewViewRequested {
        url: Url,
        disposition: OpenDisposition,
    },
    /// The secondary button went down at the viewport point `(x, y)` (CSS px, like pointer
    /// input): the embedder may show a context menu, using [`View::context_info`] for what is
    /// there. Nothing else happens in the view; see the `pointer` module.
    ContextMenuRequested {
        x: f32,
        y: f32,
    },
    /// The user changed a form control (typed in a text field or `textarea`, toggled a checkbox
    /// or radio, moved a `select`'s selection with the keys); see the `forms` module. Not sent
    /// for [`View::set_form_value`] and [`View::set_checked`], nor for a caret move. Read the new
    /// state with [`View::form_value`] and [`View::is_checked`].
    FormControlChanged {
        node: NodeHandle,
    },
    /// A form submission was refused before any navigation started, for the reason given (an
    /// unsupported `enctype`, a `POST` to a scheme other than `http(s)`, a body over the limit,
    /// ...). The page stays as it is. Accepted submissions are visible as the usual
    /// `NavigationStarted` (cause [`NavigationCause::FormSubmit`]) and need no event of their own.
    /// For a form inside a frame document `form` is the page's `<iframe>` that holds it (the
    /// outermost one); a submission into a frame starts no navigation of the view.
    FormSubmissionBlocked {
        form: NodeHandle,
        reason: SubmissionBlocked,
    },
    /// The user asked to copy the selection (Ctrl or Meta + C): `text` is
    /// [`View::selected_text`]. Never sent for an empty selection. The embedder puts it on the
    /// clipboard; the engine does not touch it.
    CopyRequested {
        text: String,
    },
    /// A script called `console.log`, `info`, `warn`, `error` or `debug` (see
    /// [`EngineConfig::scripting`]). The message is the arguments converted as `String(x)` and
    /// joined by spaces (no format specifiers), cut at 4 KiB. A page sends at most 1000; after
    /// the last one a single `Warn` says that further messages are dropped. Sent while the page
    /// is committed, right after `UrlChanged`, in the order the scripts ran (later ones, from
    /// timers and frames, come out of [`View::pump`]). One more message is the `Warn` "external
    /// scripts are not supported yet" for a `<script src>`.
    Console {
        level: ConsoleLevel,
        message: String,
    },
    /// A script failed: an uncaught exception, a syntax error, or a script that a limit stopped
    /// (then the message says so; a loop or deadline runaway also ends scripting for the page
    /// with "...; scripting is disabled for this page"), or a promise rejection that had no
    /// handler at the end of its task ("Uncaught (in promise) ..."). The message is cut at 4 KiB.
    /// Sent where `Console` events are, in order with them; the next script still runs unless
    /// scripting was disabled. Errors of timers, animation frames and rejections come out of
    /// [`View::pump`]; a page reports at most 1000 of them, then one "further script errors are
    /// dropped".
    ScriptError {
        message: String,
    },
    /// Non-fatal problems found while loading (HTML parse errors, CSS errors).
    Diagnostics {
        html_errors: usize,
        css_errors: usize,
    },
}

/// Input events. Pointer positions are CSS pixels relative to the top-left of the viewport (the
/// space of [`View::hit_test`]; the scroll offset is added by the view). See the `pointer`
/// module documentation for what they cause; keyboard input is described in the `keyboard` module.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum InputEvent {
    /// Typed text for the focused text field or `textarea` (inserted at the caret, see the
    /// `forms` module); ignored when no editable text control has focus. A space is sent as
    /// [`Key::Space`], and Backspace, Delete, Enter and the arrows as keys, not as text.
    Text { text: String },
    /// A user paste supplied explicitly by the embedder.
    Paste { text: String },
    /// Scroll the page (the viewport) by this many CSS pixels (positive = down), whatever is
    /// under the pointer; scroll containers are not involved (see [`InputEvent::WheelAt`]).
    Wheel { delta_y: f32 },
    /// A wheel or touchpad scroll at the viewport point `(x, y)` (CSS px, like pointer events)
    /// by `delta_x` and `delta_y` CSS px (positive = right and down). Each axis scrolls the
    /// innermost scroll container under the point whose `overflow` lets the user scroll it
    /// (`auto` or `scroll`, not `hidden`) and that can still move in that direction, then its
    /// ancestors (scroll chaining), and finally the page, on either axis. A
    /// point outside the viewport, or not finite, scrolls the page by `delta_y`; a non-finite
    /// delta is ignored. See the `scroll` module documentation.
    WheelAt {
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    },
    /// The pointer moved: updates `:hover`, the cursor and the hovered link. A position outside
    /// the viewport, or not finite, counts as [`InputEvent::PointerLeave`].
    PointerMove { x: f32, y: f32 },
    /// The pointer left the view.
    PointerLeave,
    /// A button went down: starts a click and (primary) sets `:active`.
    PointerDown {
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: Modifiers,
    },
    /// A button went up: completes a click when it is over the link the press started on.
    PointerUp {
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: Modifiers,
    },
    /// A key went down (`pressed`) or up: scrolling keys, Tab focus navigation and Enter on a
    /// focused link; see the `keyboard` module documentation. Releases are ignored.
    Key {
        key: Key,
        modifiers: Modifiers,
        pressed: bool,
    },
}

/// A rendered frame: straight-alpha RGBA8, row-major, device pixels.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Frame({}x{})", self.width, self.height)
    }
}

impl Frame {
    /// Encodes the frame as PNG.
    pub fn to_png(&self) -> Vec<u8> {
        lode_paint::encode_png_rgba(self.width, self.height, &self.rgba)
    }
}

/// The display list of the visible document and how it is shown: see
/// [`View::paint_snapshot`]. Positions are CSS px; multiply by `scale` for device pixels.
#[derive(Clone)]
pub struct PaintSnapshot {
    /// Isolated animation groups in the display list.
    pub motion: Vec<lode_paint::MotionLayer>,
    /// The display list (shared with the view until the page changes).
    pub list: Arc<lode_paint::DisplayList>,
    /// The fonts the list's text runs refer to.
    pub fonts: Arc<FontContext>,
    /// The viewport width in device pixels.
    pub width: u32,
    /// The viewport height in device pixels.
    pub height: u32,
    /// Device pixels per CSS px (with the page zoom).
    pub scale: f32,
    /// The horizontal scroll offset of the document in CSS px.
    pub scroll_x: f32,
    /// The vertical scroll offset of the document in CSS px.
    pub scroll_y: f32,
    /// The list was built for this scroll offset (sticky boxes, scrollbars): scrolling needs a
    /// new snapshot instead of moving the old one.
    pub scroll_dependent: bool,
    /// The page's scrollbar thumb, when a compositor can move it by itself: the list was then
    /// built for `scroll_y` only in its last [`ScrollThumb::items`] items, and
    /// `scroll_dependent` is `false`.
    pub thumb: Option<ScrollThumb>,
    /// `Some(max)` when a compositor may scroll the page vertically by itself, within
    /// `0..=max` CSS px, and tell the view afterwards with [`View::scroll_page_to`] (and
    /// [`View::wheel_scrolled_at`]): the list does not depend on the offset (but for the
    /// [`thumb`](Self::thumb), which the compositor moves), and a wheel outside the
    /// [`wheel_regions`](Self::wheel_regions) would scroll only the page (no script listener
    /// that may cancel `wheel`, no `<iframe>` documents, no viewport scroll snapping). `None`
    /// when wheel input must go to the view.
    pub scroll_limit: Option<f32>,
    /// With a [`scroll_limit`](Self::scroll_limit): the visible padding boxes of the scroll
    /// containers the user can scroll, in document CSS px (they move with the page). A wheel
    /// over one goes to the view, which scrolls the box (or chains to the page).
    pub wheel_regions: Vec<Rect>,
    /// Like [`wheel_regions`](Self::wheel_regions), for boxes inside a sticky box the
    /// rasterizer places: each is lower by the shift for the offset the page is at
    /// ([`StickyShift::at`]).
    pub sticky_wheel_regions: Vec<(Rect, StickyShift)>,
    /// Like [`wheel_regions`](Self::wheel_regions), for boxes in a `position: fixed` box, in
    /// viewport CSS px (they stay where they are when the page scrolls). A box under a transform
    /// is given by the bounds of its transformed padding box. None is outside the viewport.
    pub viewport_wheel_regions: Vec<Rect>,
    /// With a [`scroll_limit`](Self::scroll_limit): `Some(page)` when the scroll keys may
    /// scroll the page on the compositor too, `page` being the CSS px of PageDown and Space
    /// (ArrowDown is [`KEY_LINE_PX`], Home and End go to the ends). The keys would scroll only
    /// the page (nothing has focus, or what has it lets them through: a link, say), the
    /// document is not in design mode, and no script listener may cancel `keydown` or
    /// `keypress`; the view need not see such a key.
    pub key_page: Option<f32>,
    /// With a [`scroll_limit`](Self::scroll_limit): `Some((layer, page))` when the scroll keys
    /// may scroll a box on the compositor instead: the focused element (a link, say) is in a
    /// box the user scrolls, every such box around it is a scroll layer, and `layer` is the
    /// innermost one's [`lode_paint::ScrollLayer::node`], `page` the CSS px of PageDown there.
    /// The keys scroll that box and what it does not take goes to the boxes around it and the
    /// page, as for a wheel over it; Home and End move only that box. The other conditions of
    /// [`key_page`](Self::key_page) hold.
    pub key_box: Option<(lode_dom::NodeId, f32)>,
    /// The scroll keys the focused form control takes itself (a text field's arrows, Space,
    /// Home and End, say): with [`key_page`](Self::key_page) or [`key_box`](Self::key_box)
    /// set, those go to the view and the others may scroll on the compositor (PageDown in a
    /// text field). Empty without a focused control.
    pub keys_taken: ScrollKeys,
    /// The last smooth scroll of the page a script asked for (`scrollTo` with `behavior:
    /// 'smooth'`, `scroll-behavior: smooth`) that the view left to the compositor
    /// ([`View::set_compositor_glides`]): a count from 1 (a new count is a new glide) and the
    /// target offset in CSS px. The compositor glides there; the view adopts the offsets
    /// (`View::scroll_page_to`) and fires `scrollend` once it has reached the target.
    pub glide: Option<(u64, f32)>,
    /// The last smooth scroll of a scrollable box a script asked for (`element.scrollTo` with
    /// `behavior: 'smooth'`, say) that the view left to the compositor: a count from 1 (a new
    /// count is a new glide), the box's [`lode_paint::ScrollLayer::node`] and the target
    /// offset `(x, y)` in CSS px. The compositor glides the layer there; the view adopts its
    /// offsets ([`View::scroll_layer_to`]) and fires `scrollend` at the box once there. The
    /// view hands over only boxes that are scroll layers of this list, one at a time.
    pub box_glide: Option<(u64, lode_dom::NodeId, (f32, f32))>,
}

impl fmt::Debug for PaintSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PaintSnapshot")
            .field("items", &self.list.items.len())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("scale", &self.scale)
            .field("scroll_y", &self.scroll_y)
            .field("scroll_dependent", &self.scroll_dependent)
            .field("thumb", &self.thumb)
            .field("scroll_limit", &self.scroll_limit)
            .field("wheel_regions", &self.wheel_regions.len())
            .field("sticky_wheel_regions", &self.sticky_wheel_regions.len())
            .field("viewport_wheel_regions", &self.viewport_wheel_regions.len())
            .field("key_page", &self.key_page)
            .field("key_box", &self.key_box)
            .field("glide", &self.glide)
            .field("box_glide", &self.box_glide)
            .field("keys_taken", &self.keys_taken)
            .finish()
    }
}

/// The page's overlay scrollbar thumb in a [`PaintSnapshot`]: the last `items` items of the
/// list, painted for the snapshot's `scroll_y`. Scrolling the page by `d` px moves them by
/// `d * ratio` px (vertically, in the viewport).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollThumb {
    /// How many items, at the end of the list.
    pub items: usize,
    /// Px the thumb moves per px of page scroll.
    pub ratio: f32,
}

/// See `Page::near_seen`.
type NearSeen = ((u64, [u32; 2]), lode_dom::NodeMap<(f32, f32)>);

/// A loaded page: the full pipeline output.
struct Page {
    /// Nodes the [`DomEditor`] created or detached last, kept alive for the embedder's handles
    /// (see [`EDITOR_KEEP`]).
    editor_keep: std::collections::VecDeque<lode_dom::NodeId>,
    /// The `<img>` of an image document (see the `image_document` module).
    image_doc: Option<lode_dom::NodeId>,
    url: Url,
    /// The document's Referrer Policy: the `Referrer-Policy` header, then `<meta name=referrer>`
    /// (see the `referrer` module); read when the page is built, and again while its parser
    /// goes on.
    referrer_policy: lode_net::ReferrerPolicy,
    /// The parser stopped before the end, and `late_parse` was not called yet.
    parsing: bool,
    /// The document base URL (see [`base_url`]): what relative links, images and sheets resolve
    /// against.
    base: Url,
    html: Rc<str>,
    /// The encoding the source was decoded with.
    encoding: Encoding,
    document: lode_dom::Document,
    /// The document's `<style>` and `<link>` sheets (and their imports) in cascade order, kept to recompute styles when the viewport changes
    /// (viewport units depend on its size).
    author: Vec<lode_css::Stylesheet>,
    styles: lode_css::StyledDocument,
    layout: lode_layout::LayoutTree,
    /// Where the boxes of a node are in `layout`; emptied with every update of it.
    boxes: boxes::Boxes,
    /// The display list, viewport scroll and container scrolls the lazy images were last
    /// looked at with (see [`View::load_near_images`]).
    near_seen: Option<NearSeen>,
    /// The decoded images of the page's `<img>` elements (see [`images`]).
    images: images::PageImages,
    /// The page's web fonts and the font context they live in (see [`fonts`]); every layout
    /// and paint of the page uses `fonts.ctx`.
    fonts: fonts::PageFonts,
    /// Fetched external stylesheets by URL, kept so that rebuilding `author` does not fetch
    /// again (see [`stylesheets`]).
    sheet_cache: stylesheets::SheetCache,
    sheet_stats: StylesheetStats,
    /// The first paint waits for the sheets that were pending at the build until this time (see
    /// [`View::pump`]); `None` once released or if nothing was pending.
    render_block: Option<Instant>,
    /// The parser of the shown page made a `<link>` and waits for its sheet.
    new_links: bool,
    /// The deferred scripts wait for the first frame, which a pump has offered since.
    presented: bool,
    /// `author` is not what the styles were computed with.
    new_sheets: bool,
    /// The styles are up to date and the layout they ask for is not made ([`FlushEnv::styles_only`]).
    layout_waits: bool,
    /// The navigation that created the page, for `ResourceBlocked` events of later rebuilds.
    nav: Option<NavigationId>,
    /// Sheets the resource policy blocked while the page was built, reported by the commit.
    blocked_at_build: Vec<Url>,
    /// The first styles started transitions (`@starting-style`): the view runs a rendering
    /// update right after installing the page, so that it is laid out with their start values.
    started_at_build: bool,
    /// Shaped text and reusable normal-flow blocks. Dropped on rebuild or font changes.
    layout_cache: lode_layout::LayoutCache,
    /// Running CSS transitions and their animated values (see the `transitions` module).
    transitions: lode_css::Transitions,
    /// Which animated elements nobody sees (see the `transitions` module).
    unseen: transitions::Unseen,
    /// Counts the paint-only updates that moved something (a transform), see
    /// [`transitions::Place`].
    moves: u64,
    /// The clocks of the animated images painted now (see the `animations` module).
    animations: animations::ImageAnimations,
    /// [`View::anim_now`] for the page's frame documents, whose transitions start at the time
    /// of the pump that restyles them (see the `frames` module).
    anim_now: Option<Instant>,
    /// Shared with the embedder's compositor ([`View::paint_snapshot`]): a change to a list it
    /// still holds copies the list first.
    display_list: Arc<lode_paint::DisplayList>,
    /// Spatial index of `display_list`, rebuilt with it.
    display_index: lode_paint::DisplayIndex,
    /// Hit targets in paint order, rebuilt with `display_list`.
    hit_map: lode_paint::HitMap,
    /// `position: sticky` or `content-visibility: auto` boxes: `layout` holds them in flow and the display
    /// list, index and hit map are rebuilt from [`lode_layout::viewport_for_paint`] when the scroll
    /// position changes, so painting and hit testing see the same geometry.
    has_viewport_effects: bool,
    /// The last paint left the sticky boxes to the rasterizer
    /// ([`lode_layout::viewport_for_compositor`]): the display list, its index and the hit map
    /// are right at any vertical scroll offset, and a scroll does not paint again.
    sticky_on_raster: bool,
    /// The horizontal scroll offset of the last paint: the `left` and `right` insets of the sticky
    /// boxes are applied for it, also of those the rasterizer places.
    painted_x: f32,
    /// The shifts of the sticky boxes the rasterizer places (empty unless
    /// `sticky_on_raster`), by element.
    sticky_shifts: lode_dom::NodeMap<lode_layout::StickyShift>,
    /// For the scroll containers and `<iframe>` boxes under a transform or in a fixed box:
    /// where they are painted ([`scroll::paint_spaces`]).
    region_spaces: lode_dom::NodeMap<Option<scroll::PaintSpace>>,
    /// Where script listeners may cancel a wheel.
    wheel_blockers: wheel_blockers::WheelBlockers,
    /// The scroll containers the last paint left unscrolled for the rasterizer to move
    /// (`Page::scroll_layers`), by element.
    scroll_layers: lode_dom::NodeMap<lode_paint::ScrollLayer>,
    /// The scroll containers of `layout` by element, see [`scroll`].
    smooth: smooth::Scrolls,
    scrollers: lode_dom::NodeMap<lode_layout::ScrollContainer>,
    /// The snap positions of the scroll containers and the viewport, see [`scroll`].
    snaps: scroll::SnapData,
    /// The scroll offset of each scrolled container (never zero, never past its maximum), kept
    /// across restyles and relayouts and dropped with the page on navigation.
    offsets: lode_dom::NodeMap<(f32, f32)>,
    /// The physical direction bits (`lode_css::ScrollState` edge bits) of the most recent
    /// relative scroll per scroll container, and the viewport's under the root element, for
    /// `scroll-state(scrolled)` queries.
    scroll_dirs: lode_dom::NodeMap<u8>,
    /// An author sheet has a rule that mentions `:hover` or `:active`: only then is the pointer's
    /// position stored in the document (and restyles the page).
    pointer_rules: bool,
    /// An author sheet has a rule that mentions `:target` or `:target-within`: only then is the
    /// document's target stored (and a fragment change restyles the page).
    target_rules: bool,
    /// The display list and the hit map are to be made again by the next rendering update: the
    /// styles or the layout changed, or a frame's document did, which that brings up to date (see
    /// the `frames` module).
    paint_stale: bool,
    /// The boxes that look different since the last paint, when those and the drawings of inline
    /// `<svg>` elements are all that changed, and what is kept of that paint (see the [`repaint`]
    /// module).
    repainted: Option<Vec<lode_layout::BoxPath>>,
    /// The documents of the frames may look different: [`Page::refresh_paint`] sees which.
    frames_changed: bool,
    painted: Option<repaint::Painted>,
    /// Frames are lent to a script (see `frames::shared`): they are not synchronised, which
    /// `frames_missed` notes, for the paint after the run.
    frames_lent: bool,
    frames_missed: bool,
    /// Sheet results of a frame whose sheet cache was in use when they arrived: applied at the
    /// next pump (`View::apply_sheet_results`).
    held_sheets: Vec<stylesheets::SheetResult>,
    /// Changes since the last rendering update, from the document's mutation log.
    dirty: DirtySet,
    /// The title last reported (or loaded), to emit `TitleChanged` when a mutation changes it.
    title: Option<String>,
    /// The document's origin: that of its URL, but opaque for HTML given to
    /// [`View::load_html`] and for error pages (see [`View::document_origin`]).
    origin: Origin,
    /// The text selection (see the `selection` module); a new page starts without one.
    selection: Option<selection::Selection>,
    browsing: Option<selection::Browsing>,
    /// Some fragment of `layout` carries a selection mark that must be cleared.
    selection_marked: bool,
    custom_marked: bool,
    /// The find in page in progress over the page's and every frame's text (see the `find`
    /// module), and the page's own share of it.
    find: Option<find::FindState>,
    find_local: Option<find::LocalFind>,
    /// The text the URL's fragment directive names (see the `text_fragment` module).
    text_fragments: text_fragment::TextFragments,
    /// Whether some fragment of `layout` carries a find mark that must be cleared.
    find_marked: bool,
    /// The form control whose fragments carry a selection highlight (see the `forms` module).
    field_marked: Option<lode_dom::NodeId>,
    /// The hovered option row of a list box and the row whose fragments carry its highlight.
    hover_option: Option<lode_dom::NodeId>,
    hover_option_marked: Option<lode_dom::NodeId>,
    /// A control whose caret must be scrolled into view at the next layout (see `forms`).
    reveal: Option<lode_dom::NodeId>,
    /// The preferred x of consecutive ArrowUp / ArrowDown moves in a `textarea` (see `forms`).
    vertical_goal: Option<forms::VerticalGoal>,
    /// Whether scrollbars are on and the viewport's size (see [`scrollbar`]).
    bar_env: scrollbar::BarEnv,
    /// Horizontal viewport offset in document CSS pixels, reset on navigation.
    scroll_x: f32,
    /// The scrollbars painted now, document coordinates; their items are the last `bar_items`
    /// items of `display_list`.
    bars: Vec<scrollbar::Bar>,
    bar_items: usize,
    /// Where the scroll containers are in the painted (scrolled) tree, for their scrollbars.
    frames: lode_dom::NodeMap<lode_layout::ScrollFrame>,
    /// Where each `<iframe>` with a box is (border box), for a compositor's wheel regions.
    frame_boxes: lode_dom::NodeMap<lode_layout::ScrollFrame>,
    /// The scroll containers in tree order.
    scroll_order: Vec<lode_dom::NodeId>,
    /// Only the first valid directive of a committed document can schedule a refresh.
    accepts_refresh: bool,
    /// The scheduled refresh, until it fires or is cancelled.
    refresh: Option<refresh::Scheduled>,
    /// The icon last reported (see the `favicon` module).
    favicon: Option<Url>,
    /// The page's `<meta name=theme-color>` pick (see the `theme_color` module).
    theme_color: Option<Color>,
    /// The page's Content Security Policy at its build (see the `csp` module): its inline
    /// styles and `form-action` follow it.
    csp: Arc<lode_net::Csp>,
    /// The policy in force now (a `<meta>` a script inserted made it stricter): what `policy`
    /// checks and the frames the page creates inherit.
    in_force: csp::InForce,
    style_reports: Option<csp::Reports>,
    /// The nested documents of the page's `<iframe>`s (see the `frames` module).
    subframes: frames::FrameSet,
    /// The restyles of the frame documents so far (see `DebugCounters::frame_restyles`).
    frame_counts: frames::RestyleCounts,
    /// The page's own `blob:` URL store (that of its script Fetch host), kept here from the
    /// build so that a frame synchronisation inside a script (when `script` is out on loan)
    /// still resolves the page's `<iframe src=blob:>`; `None` without scripting.
    blobs: Option<lode_net::blob::SharedBlobStore>,
    /// The frame document a pointer press inside it focused without focusing an element of it
    /// (the iframes from the page down): key events go to its `<body>` (see the `dom_events`
    /// module). Cleared when the page's or another document's element gets the focus.
    focused_frame: Option<Vec<lode_dom::NodeId>>,
    /// The element of a frame's document that the user focused (a pointer press or Tab), with
    /// the iframes down to it. A key on a frame's form counts as a user activation only while
    /// this is still the focused element (a frame script's `focus()` is not the user's).
    user_frame_focus: Option<(Vec<lode_dom::NodeId>, lode_dom::NodeId)>,
    activated: bool,
    held_keys: Vec<Key>,
    /// A canceled keydown suppresses text even if only the child runs scripts.
    text_suppressed: bool,
    composition: Option<lode_dom::NodeId>,
    autofocused: bool,
    /// The page's place in the view's window tree; `None` without scripts.
    window: Option<windows::WindowHandle>,
    frame_env: frames::FrameEnv,
    /// Frame URLs reported through `ResourceBlocked` (once per URL and page), and those not yet
    /// sent.
    frames_reported: std::collections::HashSet<Url>,
    frames_blocked: Vec<Url>,
    /// The embedder's resource policy behind the page's CSP in force: what this page's
    /// subresource loads and `frame-src` checks ask.
    policy: Option<Arc<dyn ResourcePolicy>>,
    /// The page's script state (`None` unless [`EngineConfig::scripting`] was on at the build),
    /// kept for the life of the page: its context holds the timers, animation frame callbacks and
    /// promise jobs of the page, and `View::pump` runs them (see the `script_loop` module).
    script: Option<script::ScriptHost>,
    /// Console and error events of the scripts that ran while the page was built, reported by
    /// the commit.
    script_events: Vec<script::ScriptEvent>,
}

impl Page {
    /// The first paint waits for style sheets.
    fn unpainted(&self) -> bool {
        self.render_block.is_some() && !self.presented
    }
}

/// The favicon of `page` (see the `favicon` module), under the embedder's resource policy.
fn pick_favicon(page: &Page) -> Option<Url> {
    let policy = page.policy.as_ref();
    let allow = |url: &Url| {
        policy.is_none_or(|p| {
            p.resource_request(&ResourceRequest {
                url: url.clone(),
                destination: Destination::Image,
                document_url: page.url.clone(),
                initiator: Origin::of(&page.url),
                redirected: false,
                mode: lode_net::RequestMode::NoCors,
            }) == ResourceDecision::Allow
        })
    };
    favicon::pick(&page.document, &page.url, &page.base, &allow)
}

impl Page {
    /// The CSP in force now (see `csp::InForce`), which the page's later loads are checked
    /// against and its new frames inherit.
    fn csp_in_force(&mut self) -> Arc<lode_net::Csp> {
        let observed = self
            .script
            .as_ref()
            .map(|h| (&h.observed_csp, h.observed_version));
        Arc::clone(self.in_force.update(observed, &self.document))
    }

    /// Brings the nested documents of the `<iframe>`s in line with the layout (see the `frames`
    /// module). Returns whether a frame's document was laid out (its find matches must then be
    /// searched again).
    fn sync_frames(&mut self) -> bool {
        if self.frames_lent {
            self.frames_missed = true;
            return false;
        }
        let mut set = std::mem::take(&mut self.subframes);
        let mut laid_out = false;
        if !set.is_empty() || self.layout.root.is_some() {
            let chain = [frames::without_fragment(&self.url)];
            // A `<meta>` policy a script added after the build is inherited too.
            let csp = self.csp_in_force();
            let owner = frames::Owner {
                origin: &self.origin,
                sandbox: frames::Sandbox::default(),
                origin_url: &self.url,
                referrer_url: &self.url,
                base: &self.base,
                csp: &csp,
                policy: self.policy.as_ref(),
                referrer_policy: self.referrer_policy,
                chain: &chain,
                origins: std::slice::from_ref(&self.origin),
                depth: 0,
                path: &[],
                window: self.window.as_ref().map(windows::WindowHandle::id),
                blobs: self.blobs.as_ref(),
            };
            let mut cx = frames::SyncCx::new(&self.frame_env, &self.fonts.ctx);
            cx.now = self.anim_now;
            set.sync(&self.layout, &self.document, &owner, &mut cx);
            laid_out = set.take_laid_out();
            self.frame_counts.full += cx.counts.full;
            self.frame_counts.incremental += cx.counts.incremental;
            for url in cx.blocked {
                if self.frames_reported.insert(url.clone()) {
                    self.frames_blocked.push(url);
                }
            }
        }
        self.subframes = set;
        laid_out
    }

    /// The frames whose scripts reach another document (see the `frames::shared` module).
    fn shared_frames(&self) -> Vec<lode_js::dom::windows::WindowId> {
        if self.subframes.is_empty() {
            return Vec::new();
        }
        let page = self.script.as_ref().filter(|s| !s.disabled);
        self.subframes.shared(page.and_then(|s| s.agent.as_ref()))
    }

    /// What a frame's document is brought up to date with when its script asks for layout.
    fn layout_env(&self) -> std::rc::Rc<frames::LayoutEnv> {
        std::rc::Rc::new(frames::LayoutEnv {
            env: self.frame_env.clone(),
            fonts: self.fonts.ctx.clone(),
            now: self.anim_now,
        })
    }

    /// Rebuilds the display list, its index and the hit map for the viewport scrolled to
    /// `scroll_y`.
    fn rebuild_paint(&mut self, scroll_y: f32) {
        self.paint_stale = false;
        self.painted_x = self.scroll_x;
        let laid_out = self.sync_frames();
        // A frame whose text may have moved was laid out: the find searches the page and every
        // frame again (see the `find` module), and the frames that hold a match paint it again.
        if laid_out && self.find.is_some() {
            self.refresh_find();
            self.sync_frames();
        }
        self.apply_custom_marks();
        self.apply_selection_marks();
        self.apply_find_marks();
        self.apply_field_marks();
        let mut hover_marked = self.hover_option_marked;
        crate::forms::mark_option_hover(&mut self.layout, self.hover_option, &mut hover_marked);
        self.hover_option_marked = hover_marked;
        // Sticky boxes and scroll containers are left to the rasterizer when the layout allows
        // it and no caret (which is placed by the tree, outside their paint) can be inside one
        // unseen: a text field's caret in a sticky box moves with it (see below), the focused
        // element must be outside the scroll containers (`Page::scroll_layers`), and an editing
        // host, whose caret can be anywhere in it, keeps them on the paint.
        let deferrable = !self.document.design_mode()
            && !self
                .document
                .focus()
                .is_some_and(|f| self.document.edit_host(f).is_some());
        let frames: lode_dom::NodeSet = self.subframes.nodes().collect();
        let listened = self.note_wheel_listeners();
        self.scroll_layers = if deferrable {
            self.scroll_layers(&frames)
        } else {
            Default::default()
        };
        // The documents that are scroll layers paint their own scroll containers in scroll
        // groups inside theirs; the others paint them scrolled.
        if !frames.is_empty() {
            let layered = frames
                .iter()
                .filter(|n| self.scroll_layers.contains_key(n))
                .copied()
                .collect();
            self.subframes.set_layers(&layered);
        }
        // Scrolled containers first (their content moves), then the sticky boxes, whose
        // scrollports are the (stationary) padding boxes. The content of a scroll layer stays
        // where it is unscrolled.
        let offsets: lode_dom::NodeMap<(f32, f32)> = if self.scroll_layers.is_empty() {
            self.offsets.clone()
        } else {
            self.offsets
                .iter()
                .filter(|(n, _)| !self.scroll_layers.contains_key(n))
                .map(|(n, o)| (*n, *o))
                .collect()
        };
        let scrolled =
            (!offsets.is_empty()).then(|| lode_layout::apply_scroll(&self.layout, &offsets));
        let tree = scrolled.as_ref().unwrap_or(&self.layout);
        let mut shifts = None;
        let sticky = self.has_viewport_effects.then(|| {
            let at = lode_layout::Point {
                x: self.scroll_x,
                y: scroll_y,
            };
            // Nothing inside a sticky box is placed apart from its paint: a caret moves with
            // it (see below), and its scroll containers' and iframes' bars and wheel regions
            // with it too (`Page::sticky_of`).
            // The sticky boxes of the scroll layers are placed for their containers' offsets.
            let layered = |n: lode_dom::NodeId| self.scroll_layers.contains_key(&n);
            match deferrable
                .then(|| lode_layout::viewport_for_compositor_in(tree, at, &|_| false, &layered))
                .flatten()
            {
                Some((tree, s)) => {
                    shifts = Some(s);
                    tree
                }
                None => lode_layout::viewport_for_paint(tree, at),
            }
        });
        self.sticky_on_raster = shifts.is_some();
        self.sticky_shifts = shifts.unwrap_or_default();
        let tree = sticky.as_ref().unwrap_or(tree);
        // For the bars, and for a compositor's wheel regions (`Page::wheel_regions`).
        if !self.scroll_order.is_empty()
            && (self.bar_env.on || self.scrollers.values().any(|c| c.user_x || c.user_y))
        {
            self.frames = lode_layout::scroll_frames(tree);
        } else {
            self.frames.clear();
        }
        self.frame_boxes = if self.subframes.is_empty() {
            Default::default()
        } else {
            lode_layout::box_frames(tree, &self.subframes.nodes().collect())
        };
        if !listened.is_empty() {
            self.wheel_blockers
                .place(lode_layout::box_frames(tree, &listened));
        }
        // Where the transformed and fixed boxes among them are painted.
        let moved: lode_dom::NodeSet = self
            .frames
            .iter()
            .chain(&self.frame_boxes)
            .chain(self.wheel_blockers.boxes())
            .filter(|&(n, f)| f.transformed || self.in_fixed(*n))
            .map(|(n, _)| *n)
            .collect();
        self.region_spaces = if moved.is_empty() {
            Default::default()
        } else {
            scroll::paint_spaces(tree, &moved)
        };
        self.images
            .draw_inline(&self.document, &self.styles, &self.layout);
        let frames = self.subframes.paint_map();
        let inputs = lode_paint::PaintInputs {
            doc: Some(&self.document),
            images: &self.images.backgrounds,
            frames: &frames,
            sticky: &self.sticky_shifts,
            scrollers: &self.scroll_layers,
        };
        let (mut list, hits) = lode_paint::build_display_list_again(tree, &inputs, &self.hit_map);
        let caret = forms::caret_item(&self.document, &self.styles, tree)
            .or_else(|| interaction::edit_caret(&self.document, &self.styles, tree));
        let has_caret = caret.is_some();
        if let Some(item) = caret {
            // In a fixed box the caret stays with the box, and in a sticky box the rasterizer
            // places, it moves with the box.
            let focus = self.document.focus();
            match focus.and_then(|f| self.sticky_of(f)) {
                _ if focus.is_some_and(|f| scroll::pinned(&self.document, &self.styles, f)) => {
                    list.items.extend(scroll::pinned_item(item));
                }
                Some(shift) => list.items.extend([
                    lode_paint::DisplayItem::PushSticky { shift },
                    item,
                    lode_paint::DisplayItem::PopSticky,
                ]),
                None => list.items.push(item),
            }
        }
        let scheme = (self.document.document_element())
            .and_then(|root| self.styles.get(root))
            .map_or_else(Default::default, |s| s.color_scheme);
        if scheme.uses_dark() {
            list.background = over(list.background, scheme.canvas());
        }
        self.display_list = Arc::new(list);
        self.hit_map = hits;
        // The old bars went with the old list.
        self.bar_items = 0;
        self.set_bars(scroll_y);
        self.display_index = lode_paint::DisplayIndex::build(&self.display_list);
        self.keep_painted((sticky.or(scrolled), frames), scroll_y, has_caret);
    }
}

/// An opaque handle to a DOM node of the current document, as returned by
/// [`View::hit_test`]. It is only meaningful for the document it came from: loading another
/// document invalidates it (compare handles only within one load). It carries the node's
/// generation: once the node is freed (see [`DomEditor::detach`]) the handle names no node, and
/// every method taking it fails cleanly, even if another node reuses the slot.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NodeHandle(lode_dom::NodeId);

impl NodeHandle {
    /// Position of the node's slot in the document's node arena (a slot is reused after its
    /// node is freed, so equal indices of handles from different times do not mean the same
    /// node; compare the handles for that).
    pub fn index(self) -> usize {
        self.0.index()
    }
}

impl NodeHandle {
    fn of(id: lode_dom::NodeId) -> NodeHandle {
        NodeHandle(id)
    }

    /// The node id if the node is still alive in `doc`.
    pub(crate) fn resolve(self, doc: &lode_dom::Document) -> Option<lode_dom::NodeId> {
        doc.contains(self.0).then_some(self.0)
    }
}

/// Edits the document of a view, see [`View::mutate`]. Every successful change is recorded in
/// the document's mutation log and applied by the next rendering update.
///
/// Handles are generation-checked: a handle whose node was freed, or that belongs to another
/// document, names no node and no method panics on one. Methods taking a handle fail (`false`,
/// `None`, empty) when it does not name a node.
///
/// A node that is not in the document tree is freed by the engine's next collection unless the
/// document or the engine keeps it: so that a handle stays usable after `detach` or
/// `create_element`, the editor keeps the last [`EDITOR_KEEP`] nodes it created or detached
/// alive (oldest first out); a handle older than that may name a freed node.
pub struct DomEditor<'a> {
    doc: &'a mut lode_dom::Document,
    keep: &'a mut std::collections::VecDeque<lode_dom::NodeId>,
}

/// How many created or detached nodes a [`DomEditor`] keeps alive for the embedder's handles.
pub const EDITOR_KEEP: usize = 4096;

impl fmt::Debug for DomEditor<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DomEditor").finish_non_exhaustive()
    }
}

impl DomEditor<'_> {
    fn id(&self, h: NodeHandle) -> Option<lode_dom::NodeId> {
        h.resolve(self.doc)
    }

    fn keep(&mut self, id: lode_dom::NodeId) -> NodeHandle {
        if self.keep.len() >= EDITOR_KEEP {
            self.keep.pop_front();
        }
        self.keep.push_back(id);
        NodeHandle::of(id)
    }

    /// The first element with this `id` attribute in tree order.
    pub fn element_by_id(&self, id: &str) -> Option<NodeHandle> {
        let root = self.doc.root();
        self.doc
            .tree_descendants(root)
            .find(|&n| self.doc.element(n).and_then(|e| e.id()) == Some(id))
            .map(NodeHandle::of)
    }

    /// Every element named `tag` (ASCII case-insensitive) in tree order.
    pub fn elements_by_tag(&self, tag: &str) -> Vec<NodeHandle> {
        let root = self.doc.root();
        self.doc
            .elements_by_tag_name(root, tag)
            .map(NodeHandle::of)
            .collect()
    }

    /// The children of `node` in order (empty for a bad handle), without its shadow root.
    pub fn children(&self, node: NodeHandle) -> Vec<NodeHandle> {
        match self.id(node) {
            Some(n) => self
                .doc
                .children(n)
                .filter(|&c| self.doc.shadow_init(c).is_none())
                .map(NodeHandle::of)
                .collect(),
            None => Vec::new(),
        }
    }

    /// The concatenated text of `node`'s descendants (empty for a bad handle).
    pub fn text_content(&self, node: NodeHandle) -> String {
        self.id(node)
            .map(|n| self.doc.text_content(n))
            .unwrap_or_default()
    }

    /// A new, detached HTML element.
    pub fn create_element(&mut self, tag: &str) -> NodeHandle {
        let id = self.doc.create_element(tag, Vec::new());
        self.keep(id)
    }

    /// A new, detached text node.
    pub fn create_text(&mut self, text: &str) -> NodeHandle {
        let id = self.doc.create_text(text);
        self.keep(id)
    }

    /// Sets an attribute (name lower-cased). False if `node` is not an element.
    pub fn set_attribute(&mut self, node: NodeHandle, name: &str, value: &str) -> bool {
        self.id(node)
            .is_some_and(|n| self.doc.set_attribute(n, name, value))
    }

    /// Removes an attribute. False if there was none or `node` is not an element.
    pub fn remove_attribute(&mut self, node: NodeHandle, name: &str) -> bool {
        self.id(node)
            .is_some_and(|n| self.doc.remove_attribute(n, name))
    }

    /// Replaces the data of a text or comment node. False for any other node.
    pub fn set_text(&mut self, node: NodeHandle, text: &str) -> bool {
        self.id(node).is_some_and(|n| self.doc.set_text(n, text))
    }

    /// Appends `child` to `parent` (moving it if it is attached). False if a handle is bad, the
    /// child is the document node or the move would make a node its own ancestor.
    pub fn append_child(&mut self, parent: NodeHandle, child: NodeHandle) -> bool {
        self.insert_before(parent, child, None)
    }

    /// Inserts `child` before `reference` (at the end for `None`). False under the conditions of
    /// [`DomEditor::append_child`], or when `reference` is not a child of `parent`.
    pub fn insert_before(
        &mut self,
        parent: NodeHandle,
        child: NodeHandle,
        reference: Option<NodeHandle>,
    ) -> bool {
        let (Some(p), Some(c)) = (self.id(parent), self.id(child)) else {
            return false;
        };
        let r = match reference {
            Some(h) => match self.id(h) {
                Some(r) => Some(r),
                None => return false,
            },
            None => None,
        };
        self.doc.insert_before(p, c, r).is_ok()
    }

    /// Removes `node` from its parent. It stays valid and can be inserted again (the editor
    /// keeps the last [`EDITOR_KEEP`] detached nodes; an older one is freed by a collection).
    pub fn detach(&mut self, node: NodeHandle) {
        if let Some(n) = self.id(node) {
            self.doc.detach(n);
            self.keep(n);
        }
    }
}

/// Where the pretty `Debug` forms of `kept` and `expected` first differ: the line, the path of
/// enclosing lines that open a block, and both versions of the line.
fn first_debug_difference(kept: &impl fmt::Debug, expected: &impl fmt::Debug) -> String {
    first_line_difference(&format!("{kept:#?}"), &format!("{expected:#?}"))
}

/// [`first_debug_difference`] of two values that are written out already.
fn first_line_difference(a: &str, b: &str) -> String {
    let mut path: Vec<&str> = Vec::new();
    let mut lines = b.lines();
    for (i, la) in a.lines().enumerate() {
        let lb = lines.next().unwrap_or("<end>");
        if la != lb {
            // The innermost blocks are enough to place it.
            let skip = path.len().saturating_sub(6);
            let path: Vec<&str> = path[skip..].iter().map(|l| l.trim()).collect();
            return format!(
                "at line {i} (in {}): kept `{}`, expected `{}`",
                path.join(" > "),
                la.trim(),
                lb.trim()
            );
        }
        // Keep the chain of open blocks: a line's parent is the last line less indented.
        let indent = la.len() - la.trim_start().len();
        while path
            .last()
            .is_some_and(|l| l.len() - l.trim_start().len() >= indent)
        {
            path.pop();
        }
        if la.ends_with('{') || la.ends_with('[') || la.ends_with('(') {
            path.push(la);
        }
    }
    "the kept version is a prefix of the expected one".into()
}

/// The element found by [`View::hit_test`].
#[derive(Clone, Debug, PartialEq)]
pub struct HitTestResult {
    /// The topmost element under the point.
    pub node: NodeHandle,
    /// Its lower-case tag name, e.g. `"div"`.
    pub tag: String,
    /// Its `id` attribute, if any.
    pub id: Option<String>,
    /// The point relative to the top-left of the box area that was hit, in CSS px: the border box
    /// of a block-level box, the fragment of an inline element, or the slice of its line for a
    /// text hit. Inside a transformed element this is in the element's own untransformed
    /// coordinates (the point is mapped through the inverse transform). `(0, 0)` for the
    /// root-element fallback (no box was hit).
    pub x: f32,
    pub y: f32,
    /// The point is over text (`node` is then the text's parent element).
    pub text: bool,
    /// The nearest `<a href>` ancestor-or-self of `node`, resolved against the document URL, if
    /// it is a link the engine follows (`http`, `https`, `file`; see [`InputEvent`]).
    pub link: Option<Url>,
    /// Set when the point is inside the content box of an `<iframe>` that shows a document: the
    /// element under the point in the innermost frame. The fields above then describe the
    /// outermost `<iframe>` element in this document (`node` is a handle of this document; a
    /// frame's elements have none).
    pub frame: Option<FrameHit>,
}

/// Where a history entry's content comes from.
#[derive(Clone, Debug)]
enum Source {
    Url,
    /// HTML supplied by the embedder (kept so back/forward/reload work).
    Html(Rc<str>),
}

#[derive(Clone, Debug)]
struct HistoryEntry {
    url: Url,
    source: Source,
    /// The `POST` body of a form submission that has not committed yet. Never kept in the
    /// history: a committed entry has `None`, so reload and back and forward re-request the
    /// entry's URL with `GET` (see the `submit` module).
    submission: Option<submit::Submission>,
    /// The frame document whose form submission this is (its `Origin` for the `POST`, its CSP
    /// `form-action` for the redirects); `None` for the page's own. Dropped on commit like
    /// `submission`.
    form_source: Option<Box<frames::FrameForm>>,
    /// The referrer source and policy of a navigation the page caused (link, form, refresh);
    /// dropped when the entry commits (see the `referrer` module).
    referrer: Option<Box<referrer::NavReferrer>>,
    /// The document this entry shows: entries that only differ in their fragment share it, and
    /// traversing between them does not rebuild the page (see the `fragment` module).
    doc: u64,
    /// Serialized script state for this entry and its scroll restoration mode.
    state: Option<lode_js::dom::navigation::HistoryState>,
    manual: bool,
    /// The scroll position when the entry was left, restored by back and forward.
    scroll: f32,
    /// `Some` for the request of an `<a download>` link (the value is the attribute, the
    /// file-name hint): it never commits and never enters the history, it ends in
    /// [`ViewEvent::DownloadRequested`] (see the `download` module).
    download: Option<String>,
}

impl HistoryEntry {
    /// A not yet committed entry; `record_history` assigns its document.
    fn new(url: Url, source: Source) -> HistoryEntry {
        HistoryEntry {
            url,
            source,
            submission: None,
            form_source: None,
            referrer: None,
            doc: 0,
            state: None,
            manual: false,
            scroll: 0.0,
            download: None,
        }
    }
}

/// When a queued navigation runs, see [`View::set_load_mode`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum LoadMode {
    /// `load_url`, `load_html`, `reload`, `go_back` and `go_forward` run the navigation before they
    /// return (as if `pump()` had been called right after), so the events, the title and the
    /// frame are there at once. The default: this is how loading worked before `pump()`
    /// existed, and what a test host or a simple tool wants.
    #[default]
    Immediate,
    /// A navigation only runs inside [`View::pump`]. Navigations requested before the next
    /// pump supersede each other: only the last one runs, the others end with
    /// `LoadFailed { error: LoadError::Aborted }`. This is the contract for an embedder with an
    /// event loop, and the only mode that will exist once loading is asynchronous.
    Deferred,
}

/// What [`View::pump`] reports.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PumpStatus {
    /// When the engine wants to be pumped again even if nothing else happens (a timer), or
    /// `None`: the end of the first-paint wait for pending stylesheets, the deadline of a
    /// declarative refresh, the next script timer (`setTimeout`, `setInterval`), the next
    /// animation frame while `requestAnimationFrame` callbacks wait, and `now` itself while the
    /// per-pump script budget left tasks over (see [`View::pump`]), one frame (1/60 s) after
    /// `now` while CSS transitions run or their events wait, and the next frame change of a
    /// painted animated image. A top-document selection drag at a vertical
    /// edge also asks for a frame every 1/60 s until scrolling stops.
    pub next_wakeup: Option<Instant>,
    /// A frame is wanted: the output changed since the last [`View::render`].
    pub wants_frame: bool,
}

/// Called when the engine has work for [`View::pump`] (a navigation was queued in
/// [`LoadMode::Deferred`], or the document was mutated). It may be called from inside any `View`
/// method that queues work, with the view borrowed, so it must only schedule a pump (post a
/// task, signal an event loop) and must not call back into the view. Calls are coalesced: after
/// one call there is no other until the next `pump()`.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// How often the rendering pipeline ran for a view, for tests and tools: proof that several
/// changes were coalesced into one update, and that a no-op update did nothing. They only
/// count work the view itself did for a document (a load, a resize, a rendering update).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DebugCounters {
    /// Full cascades (style computation over the whole document).
    pub restyles: u64,
    /// Layout runs (after a restyle, or alone when only text changed).
    pub relayouts: u64,
    /// Unchanged plain text blocks reused during mutation-triggered layouts.
    pub reused_text_blocks: u64,
    /// Block containers reused as a whole (with their text blocks, which `reused_text_blocks`
    /// counts too) during mutation-triggered layouts.
    pub reused_containers: u64,
    /// Block boxes the most recent mutation-triggered layout laid out itself (reused blocks and
    /// their contents are not counted): what incremental layout keeps small.
    pub last_laid_out_blocks: u64,
    /// Incremental restyles (see `lode_css::restyle`): only what the mutations can have changed
    /// was recomputed. A flush that falls back to a full restyle counts in `restyles` instead.
    pub incremental_restyles: u64,
    /// Full restyles of frame documents (`<iframe>` documents at any depth) of the current
    /// page: a load, a resize, a sheet change, or an incremental restyle that gave up.
    pub frame_restyles: u64,
    /// Incremental restyles of frame documents of the current page (a running transition's
    /// tick, a script's mutation): only what changed was recomputed.
    pub frame_incremental_restyles: u64,
    /// Updates that only rebuilt the display list from the existing layout: the restyle found
    /// nothing but a paint-only change (a block's `background-color`).
    pub paint_only_updates: u64,
    /// Display list builds.
    pub display_list_builds: u64,
    /// Viewport rasterizations ([`View::render`] with a painted page).
    pub rasters: u64,
    /// Display items the rasterizer visited, summed over all rasterizations (the index skips
    /// the items that cannot reach the viewport).
    pub raster_items_visited: u64,
    /// Items visited by the most recent rasterization.
    pub last_raster_items_visited: u64,
}

/// A navigation request waiting for [`View::pump`] (or, in [`LoadMode::Immediate`], for the end of
/// the request call).
struct PendingNavigation {
    id: NavigationId,
    cause: NavigationCause,
    target: NavTarget,
}

/// A navigation committed by `pump()` when its worker result arrives.
struct InFlight {
    id: NavigationId,
    cause: NavigationCause,
    target: NavTarget,
    cancel: CancelToken,
    beginning: Beginning,
}

/// What the beginning of a document that is being fetched has led to.
#[derive(Default)]
struct Beginning {
    /// Its requests, once some of the document has arrived.
    ahead: Option<Box<preload::Ahead>>,
    /// What the delegate said about the URL that redirects led to, when it was asked early.
    redirect: Option<NavigationDecision>,
}

/// What `load_entry` did.
enum LoadOutcome {
    /// A page was committed; this is its URL (the final URL after redirects), which becomes the
    /// history entry's URL.
    Committed(Url),
    /// The load failed; the caller reports it ([`View::fail_navigation`]).
    Failed(LoadError),
    /// The document is being fetched on a worker.
    InFlight(CancelToken),
    /// The response (or the link) became a download: `DownloadRequested` and `LoadFinished` are
    /// queued, nothing was committed and there is no history entry.
    Download,
}

enum NavTarget {
    /// A new history entry.
    Push(HistoryEntry),
    /// An existing entry (back, forward, reload).
    Traverse { index: usize, entry: HistoryEntry },
    /// Replaces the current entry (a declarative refresh with delay 0 or to the same URL).
    Replace(HistoryEntry),
    /// The request itself was invalid (`load_url` with an unparsable string).
    Invalid { url: String, error: LoadError },
}

/// Whether the page itself goes somewhere, not the embedder or the history.
fn by_page(cause: NavigationCause) -> bool {
    use NavigationCause::{FormSubmit, LinkClick, Refresh, Script};
    matches!(cause, LinkClick | Refresh | Script | FormSubmit)
}

impl NavTarget {
    fn url(&self) -> String {
        match self {
            NavTarget::Push(e) | NavTarget::Replace(e) | NavTarget::Traverse { entry: e, .. } => {
                e.url.to_string()
            }
            NavTarget::Invalid { url, .. } => url.clone(),
        }
    }
}

impl PendingNavigation {
    fn url(&self) -> String {
        self.target.url()
    }
}

/// One browsing context: a document, its session history and its viewport.
pub struct View {
    // Only set by the isolated host, before loading an inert embedding page.
    outer_origins: Option<Vec<lode_net::Origin>>,
    outer_referrer: Option<Url>,
    /// The controls of the last [`View::read_page`]: the iframes down to each one's document,
    /// and its element there.
    controls_read: Vec<(Vec<lode_dom::NodeId>, lode_dom::NodeId)>,
    focus_exit: bool,
    engine_config: EngineConfig,
    /// The `now` of the running [`View::pump`], `None` outside one: the start time of the
    /// transitions a rendering update starts (see the `transitions` module).
    anim_now: Option<Instant>,
    /// The rendering update of the pump that runs.
    updating: Option<Update>,
    /// When the last rendering update began and ended, on the clock of [`View::pump`].
    last_update: Option<(Instant, Instant)>,
    /// Counts the pumps that ran frame scripts (see `frame_script::FrameRun::turn`).
    frame_turn: u64,
    hidden: bool,
    /// Whether smooth scrolls of the page are left to a compositor (see
    /// [`View::set_compositor_glides`]).
    compositor_glides: bool,
    max_touch: u8,
    online: bool,
    touches: touch::Contacts,
    touch_mouse: bool,
    /// The page's and its frames' windows as script sees them (see the `windows` module).
    windows: windows::Tree,
    local_storage: Rc<storage::Partition>,
    session_storage: Rc<storage::Partition>,
    fonts: Arc<FontContext>,
    /// Shared with the window tree, which asks it for permission decisions.
    delegate: Rc<dyn EmbedderDelegate>,
    /// The viewport as layout sees it: `scale_factor` is the effective scale (the embedder's
    /// scale factor times `zoom`), so every CSS-px computation uses it unchanged.
    viewport: ViewConfig,
    /// The viewport as the embedder set it (what [`View::viewport`] returns).
    embedder_viewport: ViewConfig,
    /// Page zoom, see [`View::set_zoom`].
    zoom: f32,
    /// The CSS environment variables (`env()`): the safe-area insets set by the embedder
    /// (see [`View::set_safe_area_insets`]), applied to the page and its frame documents.
    environment: lode_css::Environment,
    history: Vec<HistoryEntry>,
    history_index: Option<usize>,
    next_script_position: Option<(Url, lode_js::dom::navigation::Position)>,
    /// Source of `HistoryEntry::doc` numbers.
    next_document: u64,
    page: Option<Box<Page>>,
    scroll_y: f32,
    events: VecDeque<ViewEvent>,
    load_mode: LoadMode,
    subresource_mode: LoadMode,
    /// Navigations requested and not run yet, oldest first.
    pending: Vec<PendingNavigation>,
    next_navigation: u64,
    /// Fetcher, resource policy, worker pool handle, result channel and the shared waker.
    net: NetState,
    /// The navigation whose document is being fetched on a worker (at most one per view).
    inflight: Option<InFlight>,
    /// What the beginning of the document that is being committed requested, for `build_page`.
    ahead: Option<Box<preload::Ahead>>,
    /// The output changed since the last `render()`.
    frame_wanted: bool,
    /// `LoadFinished` of the committed page, held back while its `http(s)` images are pending
    /// (see [`View::pending_subresources`]).
    load_finished_waiting: Option<(NavigationId, Url)>,
    counters: DebugCounters,
    /// The `Refresh` header of the document being committed, taken by `commit_page`.
    header_refresh: Option<String>,
    /// The fragment directive of the document being committed (see `text_fragment`).
    text_directive: Option<String>,
    header_modified: Option<i64>,
    document_referrer: Option<Url>,
    /// The `Referrer-Policy` header of the document being committed, taken by `build_page`.
    header_referrer_policy: lode_net::ReferrerPolicy,
    /// The `Content-Security-Policy` headers of the document being committed, taken by
    /// `build_page` (see the `csp` module).
    header_csp: lode_net::Csp,
    document_status: u16,
    document_timing: Option<lode_js::dom::ResourceTiming>,
    /// The document being committed can be shown before all of it is parsed (see the
    /// `script_parse` module), taken by `build_page`.
    may_pause: bool,
    /// The document being committed is XHTML, parsed as XML, taken by `build_page`.
    next_is_xml: bool,
    /// The image of the image document being committed, taken by `build_page` (see the
    /// `image_document` module).
    image_seed: Option<(Url, Option<Arc<lode_image::DecodedImage>>)>,
    /// Delay-0 refreshes fired in a row (see the `refresh` module).
    refresh_streak: u32,
    /// The icon the embedder was last told about (none at the start).
    shown_favicon: Option<Url>,
    /// The theme colour the embedder was last told about (none at the start).
    shown_theme_color: Option<Color>,
    /// Hover, press, cursor and hovered link (see the `pointer` module).
    pointer: pointer::PointerState,
    /// Selection drag and click counting (see the `selection` module).
    sel_input: selection::InputState,
    /// Keeps the view `!Send` on purpose (single-threaded embedding model).
    _not_send: PhantomData<Rc<()>>,
}

impl Drop for View {
    /// Cancels the navigation being fetched. Workers hold no reference to the view; a worker
    /// stuck in a transport read finishes (or times out) by itself and its result is discarded.
    fn drop(&mut self) {
        if let Some(f) = self.inflight.take() {
            f.cancel.cancel();
        }
    }
}

impl fmt::Debug for View {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("View")
            .field("viewport", &self.viewport)
            .field("url", &self.url().map(Url::as_str))
            .field("history_len", &self.history.len())
            .finish_non_exhaustive()
    }
}

impl View {
    /// Navigates to `url`. Supported: `about:blank`, and `file:` when enabled. Returns the
    /// request's id; see [`LoadMode`] for when the navigation runs. An unparsable `url` is
    /// reported as `LoadFailed` with [`LoadError::InvalidUrl`] when the request runs.
    pub fn load_url(&mut self, url: &str) -> NavigationId {
        let target = match Url::parse(url) {
            Ok(u) => NavTarget::Push(HistoryEntry::new(u, Source::Url)),
            Err(e) => NavTarget::Invalid {
                url: url.to_string(),
                error: LoadError::InvalidUrl(e.to_string()),
            },
        };
        self.request(NavigationCause::Embedder, target)
    }

    /// [`Self::load_url`] for a page that a document of `referrer`'s origin led to, in another
    /// view: the request and `document.referrer` name that origin, and nothing more of the URL.
    pub fn load_url_from(&mut self, url: Url, referrer: Url) -> NavigationId {
        let mut entry = HistoryEntry::new(url, Source::Url);
        entry.referrer = Some(Box::new(referrer::NavReferrer {
            source: referrer,
            policy: lode_net::ReferrerPolicy::StrictOrigin,
        }));
        self.request(NavigationCause::Embedder, NavTarget::Push(entry))
    }

    /// Loads `html` as a document whose URL is `base_url`. Returns the request's id; see
    /// [`LoadMode`].
    pub fn load_html(&mut self, html: &str, base_url: Url) -> NavigationId {
        let entry = HistoryEntry::new(base_url, Source::Html(Rc::from(html)));
        self.request(NavigationCause::Embedder, NavTarget::Push(entry))
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index.is_some_and(|i| i > 0)
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index
            .is_some_and(|i| i + 1 < self.history.len())
    }

    /// Goes back one entry; `None` if there is none. The entry's page is fetched and rebuilt
    /// again (an HTTP cache in the fetcher may answer), unless it only differs from the current
    /// one in its fragment (then nothing is rebuilt and only the scroll changes); the scroll
    /// position the entry had when it was left is restored. The target is chosen when this is called, from the entries committed
    /// so far.
    pub fn go_back(&mut self) -> Option<NavigationId> {
        let i = self.history_index.filter(|&i| i > 0)?;
        Some(self.request_traverse(i - 1, NavigationCause::BackForward))
    }

    /// Goes forward one entry; `None` if there is none. Like [`View::go_back`] it restores the
    /// entry's scroll position.
    pub fn go_forward(&mut self) -> Option<NavigationId> {
        let i = self.history_index.filter(|&i| i + 1 < self.history.len())?;
        Some(self.request_traverse(i + 1, NavigationCause::BackForward))
    }

    /// Reloads the current entry (`None` without one); the page is rebuilt and the scroll position
    /// is the top, or the URL's fragment target (not the position before the reload).
    pub fn reload(&mut self) -> Option<NavigationId> {
        let i = self.history_index?;
        Some(self.request_traverse(i, NavigationCause::Reload))
    }

    /// Stops loading: cancels the navigation being fetched (its cancel token is set, so the
    /// worker stops at its next check) and drops the queued ones. Each ends with `LoadFailed {
    /// error: LoadError::Aborted }` once; the current page, the history and the scroll position
    /// do not change, and a result that arrives late is dropped. Nothing happens when no
    /// navigation is waiting. (Subresources do not exist yet.) Script timers and animation
    /// frames of the current page are **not** stopped, as in browsers: stopping cancels loading,
    /// not the page's script.
    pub fn stop(&mut self) {
        self.cancel_script_request();
        if let Some(fetch) = self
            .page
            .as_ref()
            .and_then(|p| p.script.as_ref())
            .and_then(|s| s.fetch.as_ref())
        {
            fetch.cancel();
        }
        self.abort_inflight();
        self.cancel_refresh();
        let mut released = false;
        // The document's pending images are given up and stay broken; the load counts as
        // finished (`LoadFinished` is queued if it was waiting for them).
        if let Some(page) = &mut self.page {
            if let Some(script) = page.script.as_mut() {
                script.cancel_loads(&mut page.document);
            }
            page.images.cancel_pending();
            page.fonts.cancel_pending();
            if page.subframes.cancel_pending() {
                // Frames' images and faces that were pending stay broken: restyle them.
                page.paint_stale = true;
                released = true;
            }
            // Pending stylesheets are given up too: they count as failed and the page paints
            // with the sheets that arrived.
            if page.sheet_cache.cancel_pending() {
                page.dirty.sheets_changed();
                released = true;
            }
            released |= page.render_block.take().is_some();
        }
        if released {
            self.invalidate_frame();
        }
        if (self.page.as_ref())
            .and_then(|p| p.script.as_ref())
            .is_some_and(|s| s.finishing())
        {
            self.run_in_page(|host, doc| host.finish_stopped(doc));
        }
        self.release_load_finished();
        for stale in std::mem::take(&mut self.pending) {
            self.events.push_back(ViewEvent::LoadFailed {
                nav: stale.id,
                url: stale.url(),
                error: LoadError::Aborted,
            });
        }
    }

    /// Sets when queued navigations run (default [`LoadMode::Immediate`]), and the mode of
    /// [`View::set_subresource_mode`] with it.
    pub fn set_load_mode(&mut self, mode: LoadMode) {
        self.load_mode = mode;
        self.subresource_mode = mode;
    }

    /// Sets how the style sheets and frames of a document are fetched, apart from when the
    /// document itself is: one after the other before the load returns
    /// ([`LoadMode::Immediate`]), or together on the worker pool, for [`View::pump`] to apply
    /// ([`LoadMode::Deferred`]). In the second mode the page can also be shown before its deferred
    /// scripts: they and `DOMContentLoaded` run in the pumps after the first that wants a frame,
    /// while in the first they run before the load returns.
    pub fn set_subresource_mode(&mut self, mode: LoadMode) {
        self.subresource_mode = mode;
    }

    pub fn load_mode(&self) -> LoadMode {
        self.load_mode
    }

    /// Sets the waker (see [`Waker`]). Replaces a previous one. It is also called, from a worker
    /// thread, when the result of a network load is ready for `pump()`.
    pub fn set_waker(&mut self, waker: Waker) {
        self.net.set_waker(waker);
    }

    /// Whether the waker may still be called, or was since the last [`View::pump`]: something is
    /// being fetched or decoded, a WebSocket is open or a worker lives. For an embedder that
    /// cannot be woken and has to look from time to time. While this is false, only `next_wakeup`
    /// counts. Needs a waker, even one that does nothing.
    pub fn awaits_wake(&self) -> bool {
        self.net.awaits_wake()
    }

    /// One turn of the engine, never blocking: runs the queued navigation (only the newest;
    /// older ones are dropped with `LoadFailed { error: LoadError::Aborted }` first), then the
    /// one coalesced rendering update for all document mutations since the last turn
    /// (restyle and relayout at most once, nothing at all if nothing changed). `now` is the
    /// embedder's clock reading (the same clock as `Instant::now()`): it ends the first-paint wait
    /// for external stylesheets (see below). Events are queued for [`View::drain_events`].
    ///
    /// Stylesheets (`LoadMode::Deferred`): results of `http(s)` `<link rel=stylesheet>` fetches
    /// that arrived are applied (the page is restyled and laid out again, and `FrameInvalidated`
    /// queued). A page whose build left sheets pending is not painted until they have arrived,
    /// or 2 s (`stylesheets::BLOCKING_TIMEOUT`) from the start of the build has passed: until
    /// then there is no rendering update either, [`View::render`] returns a blank (white) frame, no `FrameInvalidated` is queued and
    /// `next_wakeup` is that deadline. Sheets that arrive after the deadline restyle the page
    /// then.
    ///
    /// Declarative refresh (`<meta http-equiv=refresh>`, the `Refresh` header; see the `refresh`
    /// module): the clock of a page's refresh starts at the first pump after the page was
    /// committed, `next_wakeup` is its deadline, and a pump at or after the deadline starts the
    /// navigation (cause [`NavigationCause::Refresh`]).
    ///
    /// Scripts ([`EngineConfig::scripting`]): the page's timers, queued tasks and promise jobs
    /// that are due run before the rendering update, then one `requestAnimationFrame` frame if
    /// callbacks wait and 1/60 s passed since the last one, so what a timer or a frame changes
    /// is restyled, laid out and painted by the same `pump`. Their clock is `now` minus the
    /// `now` of the first pump after the page was committed. A pump starts script tasks for at
    /// most about 16 ms (and 100 tasks); the rest waits for the next pump and `next_wakeup` is
    /// `now`. [`View::render`] never runs script. [`View::stop`] does not stop timers. Errors
    /// become `ScriptError` events. See the `script_loop` module for the details.
    ///
    /// CSS transitions (see the `transitions` module) are timed by `now` alone: each pump
    /// advances them to `now`, dispatches their events and restyles the animated elements in the
    /// rendering update; a style change starts its transitions at the `now` of the pump that
    /// sees it. While any run, `next_wakeup` is at most one frame (1/60 s) after `now`.
    ///
    /// Animated GIF images (see the `animations` module) are timed by `now` alone too: a painted
    /// animated image starts its clock at the first pump that finds it painted (frame 0) and
    /// shows the frame of the time elapsed since then. A changed frame only changes the image's
    /// pixels (no restyle, no layout, display list kept) and queues `FrameInvalidated`. An image
    /// that is not painted (`display: none`, the `hidden` attribute, `visibility: hidden`, a
    /// removed element) schedules nothing and starts again from its first frame when painted
    /// again. While a painted image has a next frame, `next_wakeup` is at most that frame change.
    pub fn pump(&mut self, now: Instant) -> PumpStatus {
        self.anim_now = Some(now);
        if let Some(page) = self.page.as_mut() {
            page.anim_now = Some(now);
        }
        let idle_end = Instant::now() + script_loop::FRAME_INTERVAL;
        self.net.hub.rearm();
        self.run_script_request();
        self.apply_net_results();
        self.apply_image_results();
        let image_retry = self.retry_refused_images(now);
        self.apply_sheet_results();
        let sheet_retry = self.retry_refused_sheets(now);
        let font_retry = self.retry_refused_fonts(now);
        self.apply_font_results();
        self.apply_frame_results();
        self.run_pending_navigations();
        let mut next_wakeup = self.refresh_tick(now);
        for wake in [sheet_retry, image_retry, font_retry].into_iter().flatten() {
            next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
        }
        self.animate_scroll(now);
        // The pump that can show the page for the first time runs no script before it.
        if !self.first_frame_due(now) {
            if let Some(wake) = self.script_tick(now) {
                next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
            }
            if let Some(wake) = self.frame_scripts(now) {
                next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
            }
        }
        if self.deliver_windows() {
            next_wakeup = Some(now);
        }
        // Transitions: advance to `now`, dispatch their events, then the rendering update
        // restyles what changed (and starts the transitions of style changes made so far).
        self.tick_transitions(now);
        let waits = self.update_waits(now);
        self.updating = Some(match waits {
            Some(_) => Update::Collect,
            None => Update::Now,
        });
        let began = Instant::now();
        let layouts = self.counters.display_list_builds;
        self.flush_rendering(true);
        let deferred = self.updating.take() == Some(Update::Deferred);
        if self.counters.display_list_builds != layouts {
            self.retry_text_fragment();
            self.last_update = Some((now, now + began.elapsed()));
        }
        if let (true, Some(wake)) = (deferred, waits) {
            next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
        }
        // The next pump asks for the faces of text that a layout without a restyle brought.
        if (self.page.as_ref())
            .is_some_and(|p| p.fonts.has_new_text() || p.subframes.has_new_text())
        {
            next_wakeup = Some(now);
        }
        if let Some(wake) = self.selection_tick(now) {
            next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
        }
        if let Some(wake) = self.field_drag_tick(now) {
            next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
        }
        if let Some(wake) = self.transitions_wakeup(now) {
            next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
        }
        // Animated images: the display list built above says which ones are painted now; a
        // changed frame keeps the layout and the display list and only invalidates the frame.
        if let Some(wake) = self.tick_image_animations(now) {
            next_wakeup = Some(next_wakeup.map_or(wake, |w: Instant| w.min(wake)));
        }
        // What reads the layout (scroll-driven work, the observers) belongs to the update.
        let crossed = !deferred && self.refresh_boundaries();
        let loads_fired = self.fire_image_events() | self.fire_sheet_events();
        let blurred = !deferred && self.fix_focus();
        if (!deferred && self.post_layout_scripts()) || crossed || loads_fired || blurred {
            // Callbacks can write styles, scroll, or schedule a task. Paint their
            // writes now and sample again on the next pump, never recursively.
            if !deferred && self.update_waits(now).is_none() {
                self.flush_rendering(true);
            }
            next_wakeup = Some(now);
        }
        if self.idle_scripts(idle_end) {
            next_wakeup = Some(now);
        }
        // Frames built by this rendering update run their scripts at the next pump, and the
        // `load` events of their iframes are delivered then.
        if self
            .page
            .as_ref()
            .is_some_and(|p| p.subframes.needs_script_turn())
            || self.windows.borrow().has_work()
        {
            next_wakeup = Some(now);
        }
        // A frame's observers look at it in its next run: at the next frame, not at once, or a
        // running animation in the frame would keep the pump from ever resting.
        if self
            .page
            .as_ref()
            .is_some_and(|p| p.subframes.observers_due())
        {
            let wake = now + script_loop::FRAME_INTERVAL;
            next_wakeup = Some(next_wakeup.map_or(wake, |w| w.min(wake)));
        }
        self.collect_garbage();
        if !self.hidden && self.page.as_ref().is_some_and(|p| p.smooth.active()) {
            let wake = now + script_loop::FRAME_INTERVAL;
            next_wakeup = Some(next_wakeup.map_or(wake, |w| w.min(wake)));
        }
        // What the parser adds to a page that is shown waits for the sheets before it.
        if let Some(page) = &mut self.page
            && std::mem::take(&mut page.new_links)
            && page.sheet_cache.pending_applied() > 0
        {
            page.render_block
                .get_or_insert(now + stylesheets::BLOCKING_TIMEOUT);
        }
        // The first paint of a page waits for its pending sheets, but not past the deadline.
        if let Some(page) = &mut self.page
            && let Some(deadline) = page.render_block
        {
            if page.sheet_cache.pending_applied() == 0 || now >= deadline {
                page.render_block = None;
                if page.presented {
                    // The parser goes on.
                    next_wakeup = Some(now);
                }
                self.invalidate_frame();
            } else {
                next_wakeup = Some(next_wakeup.map_or(deadline, |w: Instant| w.min(deadline)));
            }
        }
        if !deferred && self.load_near_images() {
            next_wakeup = Some(now);
        }
        // The page can be shown now: its deferred scripts are next.
        if let Some(page) = &mut self.page
            && page.render_block.is_none()
            && !std::mem::replace(&mut page.presented, true)
            && page.script.as_ref().is_some_and(|s| s.finishing())
        {
            next_wakeup = Some(now);
        }
        // `LoadFinished` follows the rendering update of the last arrival.
        if !deferred
            && self.load_finished_waiting.is_some()
            && self.pending_resources(script::Pending::Load) == 0
        {
            self.release_load_finished();
            // The late load handlers ran after script_tick. A worker they
            // created still needs a first turn before it can wake the host.
            if self
                .page
                .as_ref()
                .and_then(|p| p.script.as_ref())
                .is_some_and(|s| s.worker_delay().is_some())
            {
                next_wakeup = Some(now);
            }
        }
        if self.has_script_request() {
            next_wakeup = Some(now);
        }
        self.anim_now = None;
        if let Some(page) = self.page.as_mut() {
            page.anim_now = None;
            // Rendering can discover a new directive after refresh_tick.
            // Arm it now without re-entering navigation in the same pump.
            if let Some(r) = page.refresh.as_mut()
                && r.deadline.is_none()
            {
                let deadline = now + r.delay;
                r.deadline = Some(deadline);
                next_wakeup = Some(next_wakeup.map_or(deadline, |w| w.min(deadline)));
            }
        }
        PumpStatus {
            next_wakeup,
            wants_frame: self.frame_wanted,
        }
    }

    /// Starts the page's lazy images that a layout or a scroll brought near the viewport (see
    /// the `images` module), once the sheets the first paint waits for are there: without them
    /// the images are elsewhere. Returns whether the page must be laid out again.
    fn load_near_images(&mut self) -> bool {
        let Some(page) = &mut self.page else {
            return false;
        };
        if !page.images.any_put_off() || page.render_block.is_some() {
            return false;
        }
        let seen = (
            self.counters.display_list_builds,
            [page.scroll_x.to_bits(), self.scroll_y.to_bits()],
        );
        if page.near_seen.as_ref() == Some(&(seen, page.offsets.clone())) {
            return false;
        }
        page.near_seen = Some((seen, page.offsets.clone()));
        let scrolled = (!page.offsets.is_empty())
            .then(|| lode_layout::apply_scroll(&page.layout, &page.offsets));
        let layout = scrolled.as_ref().unwrap_or(&page.layout);
        let nodes = (&page.document, &page.styles, &*page.fonts.ctx);
        let size = self.viewport.css_size();
        let settled = page.images.load_near((size.width, size.height), |n| {
            cssom::viewport_box(
                nodes,
                (layout, &page.boxes),
                (page.scroll_x, self.scroll_y),
                n,
            )
        });
        if settled {
            page.dirty.relayout(&page.document);
        }
        settled
    }

    /// Runs the scripts of the page's frame documents (see the `frame_script` module), queues
    /// their events and returns when they want a pump again. Never inside a page script.
    fn frame_scripts(&mut self, now: Instant) -> Option<Instant> {
        self.frame_turn += 1;
        let page = self.page.as_mut()?;
        if page.subframes.is_empty() {
            return None;
        }
        let oldest = page.subframes.oldest_script_turn().unwrap_or(0);
        let env = page.layout_env();
        let mut run = frame_script::FrameRun::new(self.frame_turn, oldest, env);
        run.hidden = self.hidden;
        run.max_touch = self.max_touch;
        run.online = self.online;
        run.shared = page.shared_frames();
        for longest_waiting in [true, false] {
            let Some(page) = self.page.as_mut() else {
                break;
            };
            page.subframes
                .run_scripts_pass(&page.document, now, &mut run, longest_waiting);
            for window in std::mem::take(&mut run.later) {
                self.run_shared_frame(window, now, &mut run);
            }
        }
        let page = self.page.as_mut()?;
        if run.skipped {
            run.next_wakeup = Some(now);
        }
        page.paint_stale |= run.mutated;
        self.frame_events(run.events);
        // Navigations the frames' scripts asked for (never inside a script).
        let mut actions = Vec::new();
        if let Some(page) = &self.page {
            page.subframes.take_actions(&mut actions);
        }
        for (path, action) in actions {
            self.apply_frame_action(&path, action);
        }
        run.next_wakeup
    }

    /// The turn of a frame whose script reaches other documents.
    fn run_shared_frame(
        &mut self,
        window: lode_js::dom::windows::WindowId,
        now: Instant,
        run: &mut frame_script::FrameRun,
    ) {
        use frames::shared::Site;
        if run.ran_one && Instant::now() >= run.deadline {
            run.skipped = true;
            return;
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        // One that ran before it may have removed its iframe.
        if !page.subframes.shows(&page.document, window) {
            return;
        }
        let mut site = frames::shared::Among(self, window);
        let Some(ready) = site.doc().and_then(|d| d.take_turn(run.turn)) else {
            return;
        };
        run.ran_one = true;
        frames::FrameSet::run_frame(&mut site, ready, now, run);
    }

    /// Hands `event` to the document of the frame whose window is `window`, with that document's
    /// URL. `None` if it is gone, or about to go.
    fn deliver_to_frame(
        &mut self,
        window: lode_js::dom::windows::WindowId,
        target: lode_js::dom::HostTarget,
        event: &lode_js::dom::HostEvent,
    ) -> Option<(frame_script::Delivery, Url)> {
        let page = self.page.as_mut()?;
        if page.shared_frames().contains(&window) {
            return (page.subframes.shows(&page.document, window)).then(|| {
                let mut site = frames::shared::Among(self, window);
                frames::FrameDoc::deliver(&mut site, target, event)
            })?;
        }
        let env = page.layout_env();
        page.subframes
            .deliver_to_window(&page.document, window, target, event, &env)
    }

    /// Queues what frame scripts reported: view events, and blocked scripts as
    /// `ResourceBlocked` (an inline one with the frame document's URL).
    fn frame_events(&mut self, events: Vec<(Url, script::ScriptEvent)>) {
        let nav = self.page.as_ref().and_then(|p| p.nav);
        for (url, event) in events {
            match event {
                script::ScriptEvent::View(event) => self.events.push_back(event),
                script::ScriptEvent::InlineBlocked | script::ScriptEvent::ExternalBlocked(_) => {
                    let url = match event {
                        script::ScriptEvent::ExternalBlocked(u) => u,
                        _ => url,
                    };
                    if let Some(nav) = nav {
                        self.events.push_back(ViewEvent::ResourceBlocked {
                            nav,
                            url,
                            destination: Destination::Script,
                        });
                    }
                }
            }
        }
    }

    /// Delivers queued messages and iframe `load` events to their windows' contexts (see the
    /// `windows` module), at most [`windows::MAX_DELIVERED_PER_PUMP`] and for at most the frame
    /// script budget per pump (at least one). A message that a listener sends is delivered in the
    /// same pump: a page that divides its work with them runs one after the other. Returns whether
    /// work is left.
    fn deliver_windows(&mut self) -> bool {
        use lode_js::dom::{HostEvent, HostTarget};
        let Some((page, window)) = self
            .page
            .as_ref()
            .and_then(|p| Some((p, p.window.as_ref()?)))
        else {
            return false;
        };
        window.set_url(&page.url);
        let own = window.id();
        let mut room = windows::MAX_DELIVERED_PER_PUMP;
        let mut work: VecDeque<_> = self.windows.borrow_mut().take_work(room).into();
        // Counted from here: the page's and the frames' scripts ran before in this pump.
        let deadline = Instant::now() + frame_script::FRAME_PUMP_BUDGET;
        let mut held = Vec::new();
        let mut delivered = false;
        loop {
            if work.is_empty() {
                work = self.windows.borrow_mut().take_work(room).into();
            }
            let Some(item) = work.pop_front() else {
                break;
            };
            room = room.saturating_sub(1);
            if delivered && Instant::now() >= deadline {
                held.push(item);
                break;
            }
            if !self.windows.borrow().ready(&item) {
                held.push(item);
                continue;
            }
            let (window, target, event) = match &item {
                windows::Work::Message { .. } => {
                    let Some((window, init)) = self.windows.borrow().message_for(&item) else {
                        continue;
                    };
                    if self.windows.borrow_mut().forward_remote(window, &init) {
                        continue;
                    }
                    let mut event = HostEvent::new("message", false, false);
                    event.message = Some(init);
                    (window, HostTarget::Window, event)
                }
                windows::Work::IframeLoad { parent, iframe } => (
                    *parent,
                    HostTarget::Node(*iframe),
                    HostEvent::new("load", false, false),
                ),
                windows::Work::Storage { target, news } => {
                    let mut event = HostEvent::new("storage", false, false);
                    event.storage = Some(news.clone());
                    (*target, HostTarget::Window, event)
                }
            };
            if window == own {
                delivered = true;
                self.run_in_page(|host, doc| {
                    let live = match target {
                        HostTarget::Node(id) => doc.get(id).is_some(),
                        HostTarget::Window | HostTarget::VisualViewport => true,
                    };
                    if live {
                        host.dispatch(doc, target, &event);
                    }
                });
                continue;
            }
            match self.deliver_to_frame(window, target, &event) {
                Some((
                    frame_script::Delivery::Done {
                        mutated, events, ..
                    },
                    url,
                )) => {
                    delivered = true;
                    if let Some(page) = self.page.as_mut() {
                        page.paint_stale |= mutated;
                    }
                    self.frame_events(events.into_iter().map(|e| (url.clone(), e)).collect());
                }
                Some((frame_script::Delivery::NotReady, _)) => held.push(item),
                Some((frame_script::Delivery::Gone, _)) | None => {}
            }
        }
        held.extend(work);
        let mut tree = self.windows.borrow_mut();
        tree.hold(held);
        tree.has_work()
    }

    /// Runs the current page's due timers and animation frame (see the `script_loop` module),
    /// queues the events they reported, and returns when the loop wants a pump again.
    fn script_tick(&mut self, now: Instant) -> Option<Instant> {
        // Hand the network loaders' Resource Timing records to the script host: the tick records
        // them once the page clock has started, before it flushes the timeline to observers.
        if let Some(p) = self.page.as_mut()
            && let Some(host) = p.script.as_mut()
            && host.el.is_some()
        {
            let opaque = p.origin.is_opaque();
            for list in [
                &mut p.images.timings,
                &mut p.sheet_cache.timings,
                &mut p.fonts.timings,
            ] {
                for record in list.drain(..) {
                    if host.pending_timings.len() >= 1024 {
                        break;
                    }
                    host.pending_timings.push(if opaque {
                        crate::net::opaque_page_record(record)
                    } else {
                        record
                    });
                }
            }
        }
        // Through the page lease (see `cssom`), so that timer and frame callbacks can read
        // geometry and computed style; the lease delivers the script's events when it ends.
        let shown = (self.page.as_ref()).is_some_and(|p| p.presented && p.render_block.is_none());
        let tick = self.run_in_page(|host, doc| {
            let turn = match shown {
                true => host.finish_ready(doc, script_loop::FINISH_BUDGET),
                false => script_parse::Turn::Rest,
            };
            let mut tick = host.tick(doc, now);
            if turn != script_parse::Turn::Rest {
                tick.next_wakeup = Some(now);
            }
            (tick, turn, host.late_errors.take())
        });
        let (tick, turn, late_errors) = tick?;
        if let Some(errors) = late_errors {
            self.late_parse(errors);
        }
        if let Some(page) = &mut self.page {
            page.new_links = turn == script_parse::Turn::Links;
        }
        tick.next_wakeup
    }

    /// The parse of a page that was shown before its end is over: what the page takes from its
    /// whole document and does not follow, with the number of the parse errors since.
    fn late_parse(&mut self, html_errors: usize) {
        let Some(page) = &mut self.page else { return };
        page.read_referrer_policy();
        page.parsing = false;
        if page.accepts_refresh {
            page.refresh = refresh::discover(&page.document, &page.url, &page.base, None);
            page.accepts_refresh = page.refresh.is_none();
        }
        if html_errors > 0 {
            self.events.push_back(ViewEvent::Diagnostics {
                html_errors,
                css_errors: 0,
            });
        }
    }

    /// Whether a pump at `now` can show the page for the first time, and the page has deferred
    /// scripts or `DOMContentLoaded` to run after that.
    fn first_frame_due(&self, now: Instant) -> bool {
        self.page.as_ref().is_some_and(|p| {
            !p.presented
                && p.script.as_ref().is_some_and(|s| s.finishing())
                && (p.render_block)
                    .is_none_or(|deadline| p.sheet_cache.pending_applied() == 0 || now >= deadline)
        })
    }

    /// Starts the waiting refresh's clock, fires it when due (at most one per call) and returns
    /// when the engine wants to be pumped for it. See the `refresh` module.
    fn refresh_tick(&mut self, now: Instant) -> Option<Instant> {
        let arm = |view: &mut View| {
            view.page
                .as_mut()
                .and_then(|p| p.refresh.as_mut())
                .map(|r| *r.deadline.get_or_insert(now + r.delay))
        };
        let deadline = arm(self)?;
        if now < deadline {
            return Some(deadline);
        }
        self.fire_refresh();
        self.run_pending_navigations();
        arm(self)
    }

    /// Drops the waiting refresh, if any.
    fn cancel_refresh(&mut self) {
        if let Some(page) = &mut self.page {
            page.accepts_refresh = false;
            page.refresh = None;
        }
    }

    /// Navigates for a due refresh: the target is checked like a link click's and a blocked
    /// one does nothing; delay 0 or the page's own URL replaces the entry, anything else adds
    /// one; no target rebuilds the current entry.
    fn fire_refresh(&mut self) {
        let Some(page) = &mut self.page else { return };
        let Some(r) = page.refresh.take() else { return };
        if r.delay.is_zero() {
            if self.refresh_streak >= refresh::MAX_INSTANT_REFRESHES {
                return;
            }
            self.refresh_streak += 1;
        } else {
            self.refresh_streak = 0;
        }
        let Some(url) = r.target else {
            if let Some(i) = self.history_index {
                self.request_traverse(i, NavigationCause::Refresh);
            }
            return;
        };
        if !matches!(
            lode_net::policy::check_request(
                &url,
                Destination::Document,
                lode_net::Initiator::Document(&page.url),
            ),
            lode_net::Verdict::Allow
        ) {
            return;
        }
        let replace = r.delay.is_zero() || url == page.url;
        // A `Refresh` navigation carries the page as referrer, under the document policy.
        let mut entry = HistoryEntry::new(url, Source::Url);
        entry.referrer = Some(Box::new(referrer::NavReferrer {
            source: page.url.clone(),
            policy: page.referrer_policy,
        }));
        let target = if replace {
            NavTarget::Replace(entry)
        } else {
            NavTarget::Push(entry)
        };
        self.request(NavigationCause::Refresh, target);
    }

    /// How often the pipeline ran so far, see [`DebugCounters`].
    pub fn debug_counters(&self) -> DebugCounters {
        let mut c = self.counters;
        if let Some(page) = &self.page {
            c.frame_restyles = page.frame_counts.full;
            c.frame_incremental_restyles = page.frame_counts.incremental;
        }
        c
    }

    /// The differential check of the frame documents' incremental updates, for tests: the
    /// kept styles of every frame document (at any depth) must equal a full cascade (with the
    /// same sizes of the query containers) and its kept layout a layout from scratch. Call
    /// it after a `pump()` or `render()`.
    #[doc(hidden)]
    pub fn debug_check_frames(&self) -> Result<(), String> {
        self.page
            .as_ref()
            .map_or(Ok(()), |page| page.subframes.debug_check())
    }

    /// The kept styles against a full cascade.
    fn debug_check_styles(&self, page: &Page) -> Result<(), String> {
        let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(page.author.iter());
        let none = lode_css::ContainerSizes::new();
        let full = lode_css::compute_styles_with_environment(
            &page.document,
            &sheets,
            self.viewport.style_viewport(),
            page.styles.container_sizes().unwrap_or(&none),
            &fonts::FontUnits::new(&page.fonts.ctx),
            page.transitions.overrides(),
            &self.environment,
        );
        let Some((node, what, [kept, expected])) =
            page.styles.first_difference(&full, &page.document)
        else {
            return Ok(());
        };
        let name = page.document.element(node).map_or("?", |e| e.name.as_str());
        Err(format!(
            "the kept {what} of <{name}> (node {}) differ from a full cascade {}",
            node.index(),
            first_line_difference(&kept, &expected)
        ))
    }

    /// Brings the styles up to date as a script that reads one does, which leaves the layout to
    /// the next update, and checks them. For tests and fuzzing; returns whether a layout waits.
    /// `of_body`: only the styles of the body are asked for.
    #[doc(hidden)]
    pub fn debug_read_styles(&mut self, of_body: bool) -> Result<bool, String> {
        let Some(mut page) = self.page.take() else {
            return Ok(false);
        };
        let mut env = self.take_flush_env();
        (env.for_script, env.styles_only) = (true, true);
        env.styles_of = page.document.body().filter(|_| of_body);
        flush_page(&mut page, &mut env, false);
        self.put_flush_env(env);
        let checked = self.debug_check_styles(&page);
        let waits = page.layout_waits;
        self.page = Some(page);
        checked.map(|()| waits)
    }

    /// The differential check of incremental updates, for tests and fuzzing: the kept styles
    /// must equal a full cascade (with the same sizes of the query containers), and the kept layout and display list must equal those
    /// of a layout from scratch of the same document and styles, bit for bit. Call it after a
    /// `pump()`, `render()` or `resize()`; edits that were not flushed yet are an error.
    ///
    /// The display list is compared with a plain [`lode_paint::build_display_list`] of the
    /// layout from scratch with its sticky boxes moved for the view's scroll position, as the
    /// page paints them: a page with scrolled containers, scrollbars, a caret, a selection, find
    /// marks, frames or background images paints more than that and reports a difference.
    #[doc(hidden)]
    pub fn debug_check_incremental_layout(&self) -> Result<(), String> {
        let Some(page) = self.page.as_ref() else {
            return Ok(());
        };
        if page.document.has_pending_mutations() || !page.dirty.is_clean() || page.new_sheets {
            return Err("edits are waiting for a rendering update".into());
        }
        self.debug_check_styles(page)?;
        let mut expected = lode_layout::layout_with_images(
            &page.document,
            &page.styles,
            &page.fonts.ctx,
            self.viewport.css_size(),
            None,
            &page.images.by_node,
        )
        .0;
        crate::forms::mark_option_hover(&mut expected, page.hover_option, &mut None);
        if page.layout != expected {
            return Err(format!(
                "the kept layout differs from a layout from scratch: {}",
                first_debug_difference(&page.layout, &expected)
            ));
        }
        // The scroll offsets of scroll containers (set by script or the user) are kept by
        // element and clamped to the containers of the laid-out tree: they must be offsets a
        // layout from scratch allows, and the page paints its tree scrolled by them, then its
        // sticky boxes moved for the scroll position (see `Page::rebuild_paint`).
        if !page.offsets.is_empty() {
            let containers = lode_layout::scroll_containers(&expected);
            for (n, off) in &page.offsets {
                if !containers
                    .iter()
                    .any(|c| c.node == *n && c.clamp(*off) == *off)
                {
                    return Err(format!(
                        "the scroll offset {off:?} of node {} is not one a layout from scratch \
                         allows",
                        n.index()
                    ));
                }
            }
        }
        // The content of the scroll layers is painted unscrolled.
        let offsets: lode_dom::NodeMap<(f32, f32)> = page
            .offsets
            .iter()
            .filter(|(n, _)| !page.scroll_layers.contains_key(n))
            .map(|(n, o)| (*n, *o))
            .collect();
        let scrolled = if offsets.is_empty() {
            expected
        } else {
            lode_layout::apply_scroll(&expected, &offsets)
        };
        let images = page
            .images
            .inline_from_scratch(&page.document, &page.styles, &page.layout);
        let layers = &page.scroll_layers;
        let paint = |tree: &lode_layout::LayoutTree, shifts| {
            lode_paint::build_display_list_with_layers(
                tree,
                Some(&page.document),
                &images,
                &Default::default(),
                shifts,
                layers,
            )
            .0
        };
        let none = lode_dom::NodeMap::default();
        let at = lode_layout::Point {
            x: page.scroll_x,
            y: self.scroll_y,
        };
        let deferred = page
            .sticky_on_raster
            .then(|| {
                lode_layout::viewport_for_compositor_in(&scrolled, at, &|_| false, &|n| {
                    layers.contains_key(&n)
                })
            })
            .flatten();
        let from_scratch = match deferred {
            Some((painted, shifts)) => paint(&painted, &shifts),
            None if lode_layout::has_viewport_effects(&scrolled) => {
                paint(&lode_layout::viewport_for_paint(&scrolled, at), &none)
            }
            None => paint(&scrolled, &none),
        };
        if *page.display_list != from_scratch {
            return Err(format!(
                "the kept display list differs from one built from scratch: {}",
                first_debug_difference(&page.display_list, &from_scratch)
            ));
        }
        Ok(())
    }

    /// Edits the current document with `f` (`None` if there is no document). The changes are
    /// recorded in the document's mutation log, the view is marked dirty and the waker is
    /// called; nothing is restyled or laid out until the next `pump()` or `render()`, which
    /// apply all edits made in between in one rendering update.
    ///
    /// This is the embedder-and-test interface for what scripts will do in phase 7. The
    /// [`NodeHandle`]s the editor takes are checked against the node's generation
    /// (`docs/design/INVALIDATION_AND_NODE_IDS.md`, step 4): a handle whose node was freed fails
    /// the call and never panics.
    pub fn mutate<R>(&mut self, f: impl FnOnce(&mut DomEditor<'_>) -> R) -> Option<R> {
        let page = self.page.as_mut()?;
        let r = f(&mut DomEditor {
            doc: &mut page.document,
            keep: &mut page.editor_keep,
        });
        if page.document.has_pending_mutations()
            || page.document.has_observations()
            || page.document.has_detail_toggles()
        {
            self.wake();
        }
        Some(r)
    }

    /// Changes the viewport (device pixels and scale factor) and re-lays out. The page zoom
    /// ([`View::set_zoom`]) is kept. Repeating the current size still brings
    /// pending edits up to date as for a frame, without sending a resize event.
    pub fn resize(&mut self, config: ViewConfig) {
        let config = config.sanitized();
        if config == self.embedder_viewport {
            // A style read can consume the mutations while leaving layout pending, or lay out
            // and leave the paint. Respect the same parser stylesheet barrier as render().
            if self.page.as_ref().is_some_and(|p| {
                p.document.has_pending_mutations()
                    || !p.dirty.is_clean()
                    || p.new_sheets
                    || p.paint_stale
            }) {
                self.flush_for_frame();
            }
            return;
        }
        self.embedder_viewport = config;
        self.apply_viewport(false);
    }

    /// Sets the page zoom (like Ctrl+Plus / Ctrl+Minus in a browser). The effective device
    /// pixels per CSS pixel become the scale factor times `zoom`, so the CSS viewport shrinks
    /// when zooming in and the page reflows; `@media`, `vw`/`vh`, `resolution` and `srcset`
    /// density selection see the zoomed values. Clamped to `0.25..=5.0`; a non-finite value is
    /// ignored. Default 1.0.
    ///
    /// Coordinates and sizes in the API (pointer and wheel positions, [`View::scroll_y`],
    /// [`View::document_height`], scrollbar rectangles) are in CSS px of the zoomed layout,
    /// that is device px divided by [`View::effective_scale`]. The reading position is kept:
    /// the page scroll stays at the same fraction of the document height (the content at the
    /// top of the viewport stays roughly the same even though text reflows); a scroll
    /// container's offset is in CSS px, which a zoom does not change, so it is kept and only
    /// clamped to the reflowed content. Both are then clamped.
    pub fn set_zoom(&mut self, zoom: f32) {
        if !zoom.is_finite() {
            return;
        }
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if zoom == self.zoom {
            return;
        }
        self.zoom = zoom;
        self.apply_viewport(true);
    }

    /// The page zoom, see [`View::set_zoom`].
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Sets the display's safe-area insets, in CSS px: the values of the CSS environment
    /// variables `safe-area-inset-top`, `-right`, `-bottom` and `-left` (CSS Environment
    /// Variables; `env()` in values and in media queries). Negative or non-finite values
    /// count as 0; the default is 0 on every side. A change restyles and lays out the page
    /// and its frame documents again.
    pub fn set_safe_area_insets(&mut self, insets: SafeAreaInsets) {
        let mut next = self.environment;
        next.safe_area_inset_top = insets.top;
        next.safe_area_inset_right = insets.right;
        next.safe_area_inset_bottom = insets.bottom;
        next.safe_area_inset_left = insets.left;
        self.set_environment(next);
    }

    /// The safe-area insets set by [`View::set_safe_area_insets`].
    pub fn safe_area_insets(&self) -> SafeAreaInsets {
        let e = self.environment;
        SafeAreaInsets {
            top: e.safe_area_inset_top,
            right: e.safe_area_inset_right,
            bottom: e.safe_area_inset_bottom,
            left: e.safe_area_inset_left,
        }
    }

    /// Sets the display's maximum safe-area insets, in CSS px: the values of the CSS
    /// environment variables `safe-area-max-inset-top`, `-right`, `-bottom` and `-left`
    /// (used by pages as the largest inset the display can reach). Negative or non-finite
    /// values count as 0; the default is 0 on every side. A change restyles and lays out the
    /// page and its frame documents again.
    pub fn set_safe_area_max_insets(&mut self, insets: SafeAreaInsets) {
        let mut next = self.environment;
        next.safe_area_max_inset_top = insets.top;
        next.safe_area_max_inset_right = insets.right;
        next.safe_area_max_inset_bottom = insets.bottom;
        next.safe_area_max_inset_left = insets.left;
        self.set_environment(next);
    }

    /// The maximum safe-area insets set by [`View::set_safe_area_max_insets`].
    pub fn safe_area_max_insets(&self) -> SafeAreaInsets {
        let e = self.environment;
        SafeAreaInsets {
            top: e.safe_area_max_inset_top,
            right: e.safe_area_max_inset_right,
            bottom: e.safe_area_max_inset_bottom,
            left: e.safe_area_max_inset_left,
        }
    }

    /// Stores the environment variables `next` (sanitized) and, when they changed, restyles
    /// the page and its frames again.
    fn set_environment(&mut self, next: lode_css::Environment) {
        let sane = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        let next = lode_css::Environment {
            scripting: self.environment.scripting,
            safe_area_inset_top: sane(next.safe_area_inset_top),
            safe_area_inset_right: sane(next.safe_area_inset_right),
            safe_area_inset_bottom: sane(next.safe_area_inset_bottom),
            safe_area_inset_left: sane(next.safe_area_inset_left),
            safe_area_max_inset_top: sane(next.safe_area_max_inset_top),
            safe_area_max_inset_right: sane(next.safe_area_max_inset_right),
            safe_area_max_inset_bottom: sane(next.safe_area_max_inset_bottom),
            safe_area_max_inset_left: sane(next.safe_area_max_inset_left),
        };
        if next == self.environment {
            return;
        }
        self.environment = next;
        self.apply_environment();
    }

    /// Recomputes the styles and the layout after the environment variables changed (`env()`
    /// in values and media queries), for the page and its frame documents (which see the new
    /// `FrameEnv::environment` at the next frame synchronisation).
    fn apply_environment(&mut self) {
        if self.page.is_none() {
            return;
        }
        // Edits that are still waiting apply with the old environment first.
        self.flush_rendering(false);
        let (viewport, environment, anim_now) = (self.viewport, self.environment, self.anim_now);
        let Some(page) = self.page.as_mut() else {
            return;
        };
        page.frame_env.environment = environment;
        page.images
            .reselect(&page.document, viewport.style_viewport(), environment);
        if let Some(host) = page.script.as_mut() {
            host.environment = environment;
        }
        let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(page.author.iter());
        // A newly matching font rule can synchronously register a local face.
        // Repeat layout only in that case, as on a viewport change.
        for pass in 0..2 {
            let mut old = std::mem::replace(&mut page.styles, lode_css::StyledDocument::new(0));
            page.boxes = boxes::Boxes::default();
            (page.styles, page.layout, _, _) = style_and_layout_animated(
                &page.document,
                &sheets,
                &page.fonts.ctx,
                viewport.style_viewport(),
                environment,
                viewport.css_size(),
                None,
                (&page.layout_cache, &page.images.by_node),
                ScrollView {
                    scroll_x: page.scroll_x,
                    scroll_y: self.scroll_y,
                    offsets: Some(&page.offsets),
                    snaps: Some(&page.snaps),
                    dirs: Some(&page.scroll_dirs),
                },
                Anim::Live {
                    transitions: &mut page.transitions,
                    now: anim_now,
                    old: &mut old,
                },
            );
            if pass != 0
                || !page
                    .fonts
                    .update(&sheets, viewport.style_viewport(), &environment)
            {
                break;
            }
            page.layout_cache = lode_layout::LayoutCache::with_block_reuse();
        }
        page.images_of_layout(viewport.css_size());
        for _ in 0..images::MAX_AUTO_SIZES_LAYOUTS {
            if !page.images.update_auto_sizes(&page.document, &page.layout) {
                break;
            }
            page.layout = lode_layout::layout_with_images(
                &page.document,
                &page.styles,
                &page.fonts.ctx,
                viewport.css_size(),
                Some(&page.layout_cache),
                &page.images.by_node,
            )
            .0;
        }
        self.scroll_y = page.refresh_scroll(self.scroll_y).scroll_y;
        self.counters.restyles += 1;
        self.counters.relayouts += 1;
        self.clamp_scroll();
        let scroll_y = self.scroll_y;
        if let Some(page) = &mut self.page {
            page.rebuild_paint(scroll_y);
            self.counters.display_list_builds += 1;
        }
        self.refresh_theme_color();
        self.invalidate_frame();
    }

    /// Recomputes the page's `<meta name=theme-color>` pick for the current viewport, zoom and
    /// environment, and reports a change (see the `theme_color` module).
    fn refresh_theme_color(&mut self) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let color = theme_color::pick(
            &page.document,
            self.viewport.style_viewport(),
            &self.environment,
        );
        let nav = page.nav;
        if let Some(page) = self.page.as_mut() {
            page.theme_color = color;
        }
        if color != self.shown_theme_color {
            self.shown_theme_color = color;
            if let Some(nav) = nav {
                self.events
                    .push_back(ViewEvent::ThemeColorChanged { nav, color });
            }
        }
    }

    /// Device pixels per CSS pixel now: the scale factor times the zoom.
    pub fn effective_scale(&self) -> f32 {
        self.viewport.scale_factor
    }

    /// Recomputes the effective viewport from the embedder's viewport and the zoom, and
    /// lays the page out again. `keep_reading_position` converts the scroll positions.
    fn apply_viewport(&mut self, keep_reading_position: bool) {
        let new = ViewConfig {
            scale_factor: self.embedder_viewport.scale_factor * self.zoom,
            ..self.embedder_viewport
        };
        if new == self.viewport {
            return;
        }
        // Edits that are still waiting apply at the old size first, so the pass below starts
        // from a document whose sheets, styles and dirty bits are current.
        self.flush_rendering(false);
        let old_height = self.document_height();
        let scroll_fraction = if old_height > 0.0 {
            self.scroll_y / old_height
        } else {
            0.0
        };
        self.viewport = new;
        if let Some(page) = &mut self.page {
            let size = self.viewport.css_size();
            page.bar_env.viewport = (size.width, size.height);
            page.frame_env.dpr = self.viewport.scale_factor;
            if let Some(host) = page.script.as_mut() {
                host.set_viewport(self.viewport.style_viewport());
            }
            // `srcset` and `sizes` depend on the size and the pixel ratio: choose again (the
            // layout below uses what the choice gives; a new candidate shows when it arrives).
            page.images.reselect(
                &page.document,
                self.viewport.style_viewport(),
                self.environment,
            );
            page.images.svg_sheets(&page.author);
            // Viewport units resolve against the new size, so styles are recomputed first.
            // Values that depend on the viewport may have changed under a transition style:
            // those transitions start in this update, with their start values shown.
            let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
            sheets.extend(page.author.iter());
            let mut old = std::mem::replace(&mut page.styles, lode_css::StyledDocument::new(0));
            page.boxes = boxes::Boxes::default();
            (page.styles, page.layout, _, _) = style_and_layout_animated(
                &page.document,
                &sheets,
                &page.fonts.ctx,
                self.viewport.style_viewport(),
                self.environment,
                self.viewport.css_size(),
                None,
                (&page.layout_cache, &page.images.by_node),
                ScrollView {
                    scroll_x: page.scroll_x,
                    scroll_y: self.scroll_y,
                    offsets: Some(&page.offsets),
                    snaps: Some(&page.snaps),
                    dirs: Some(&page.scroll_dirs),
                },
                Anim::Live {
                    transitions: &mut page.transitions,
                    now: self.anim_now,
                    old: &mut old,
                },
            );
            // A `@media`-gated `@font-face` may apply at the new size.
            if page
                .fonts
                .update(&sheets, self.viewport.style_viewport(), &self.environment)
            {
                page.layout_cache = lode_layout::LayoutCache::with_block_reuse();
                let mut old = std::mem::replace(&mut page.styles, lode_css::StyledDocument::new(0));
                (page.styles, page.layout, _, _) = style_and_layout_animated(
                    &page.document,
                    &sheets,
                    &page.fonts.ctx,
                    self.viewport.style_viewport(),
                    self.environment,
                    self.viewport.css_size(),
                    None,
                    (&page.layout_cache, &page.images.by_node),
                    ScrollView {
                        scroll_x: page.scroll_x,
                        scroll_y: self.scroll_y,
                        offsets: Some(&page.offsets),
                        snaps: Some(&page.snaps),
                        dirs: Some(&page.scroll_dirs),
                    },
                    Anim::Live {
                        transitions: &mut page.transitions,
                        now: self.anim_now,
                        old: &mut old,
                    },
                );
            }
            page.images_of_layout(size);
            for _ in 0..images::MAX_AUTO_SIZES_LAYOUTS {
                if !page.images.update_auto_sizes(&page.document, &page.layout) {
                    break;
                }
                page.layout = lode_layout::layout_with_images(
                    &page.document,
                    &page.styles,
                    &page.fonts.ctx,
                    size,
                    Some(&page.layout_cache),
                    &page.images.by_node,
                )
                .0;
            }
            self.scroll_y = page.refresh_scroll(self.scroll_y).scroll_y;
            self.counters.restyles += 1;
            self.counters.relayouts += 1;
        }
        if keep_reading_position {
            self.scroll_y = scroll_fraction * self.document_height();
        }
        self.clamp_scroll();
        let scroll_y = self.scroll_y;
        if let Some(page) = &mut self.page {
            page.rebuild_paint(scroll_y);
            self.counters.display_list_builds += 1;
        }
        self.refresh_theme_color();
        self.queue_blocked_images();
        self.invalidate_frame();
    }

    /// Connectivity is an embedder hint. It does not change Fetch policy.
    pub fn set_online(&mut self, online: bool) {
        if self.online != online {
            self.online = online;
            self.run_in_page(|host, doc| host.update_online(doc, online));
            self.wake();
        }
    }

    /// Notify the page of a host-side input or voice availability change.
    /// Only the permission handler can supply the actual data.
    pub fn gamepads_changed(&mut self) {
        self.run_in_page(|host, doc| host.run_page_script(doc, "__lodeDeviceChange(false)"));
        self.wake();
    }
    pub fn speech_voices_changed(&mut self) {
        self.run_in_page(|host, doc| host.run_page_script(doc, "__lodeDeviceChange(true)"));
        self.wake();
    }

    /// Change visibility without starting a navigation or changing focus.
    pub fn set_visible(&mut self, visible: bool) {
        if self.hidden == visible {
            self.hidden = !visible;
            if self.hidden {
                self.sel_input.pause_scroll();
                self.pointer.pause_field_scroll();
            }
            let max = self.max_touch;
            self.run_in_page(|host, doc| {
                host.update_visibility(doc, !visible, max);
            });
            self.wake();
        }
    }

    pub fn send_input(&mut self, event: InputEvent) {
        // The answer to it does not wait.
        self.last_update = None;
        if matches!(event, InputEvent::Wheel { .. } | InputEvent::WheelAt { .. })
            && let Some(p) = self.page.as_mut()
        {
            p.smooth.cancel();
        }
        match event {
            InputEvent::Text { text } => {
                // A canceled `keydown` swallows the text of its key.
                let paste = std::mem::take(&mut self.pointer.pending_paste);
                self.insert_input(&text, paste);
            }
            InputEvent::Paste { text } => {
                self.pointer.pending_paste = false;
                self.insert_input(&text, true);
            }
            InputEvent::Wheel { delta_y } => {
                if delta_y.is_finite() && self.dom_wheel(None, 0.0, delta_y) {
                    let before = self
                        .page
                        .as_ref()
                        .map(|p| p.offsets.clone())
                        .unwrap_or_default();
                    let before_y = self.scroll_y;
                    self.scroll_viewport_step(0., delta_y);
                    self.snap_after_scroll(&before, before_y);
                }
            }
            InputEvent::WheelAt {
                x,
                y,
                delta_x,
                delta_y,
            } => {
                if delta_x.is_finite()
                    && delta_y.is_finite()
                    && self.dom_wheel(Some((x, y)), delta_x, delta_y)
                {
                    self.wheel_at(x, y, delta_x, delta_y);
                }
            }
            InputEvent::Key {
                key,
                modifiers,
                pressed,
            } => self.send_key_at(key, modifiers, pressed, 0),
            other => self.pointer_input(other),
        }
    }

    /// Scrolls the page by `delta_y` (ignored unless finite), clamped to the document. An
    /// absolute scroll (a focus reveal, a fragment or `scrollIntoView`).
    pub(crate) fn scroll_page_by(&mut self, delta_y: f32) {
        self.scroll_viewport_by_kind(0., delta_y, false);
    }

    /// Scrolls the page by `delta_y` as a relative scroll (a wheel, key or scrollbar move), so
    /// `scroll-state(scrolled)` records its direction.
    pub(crate) fn scroll_page_by_relative(&mut self, delta_y: f32) {
        self.scroll_viewport_by_kind(0., delta_y, true);
    }

    /// The horizontal page offset, in CSS pixels.
    pub fn scroll_x(&self) -> f32 {
        self.page.as_ref().map_or(0., |p| p.scroll_x)
    }

    /// Scrolls the page by `(delta_x, delta_y)`. `relative` marks it as a relative scroll for
    /// `scroll-state(scrolled)` queries.
    pub(crate) fn scroll_viewport_by_kind(&mut self, delta_x: f32, delta_y: f32, relative: bool) {
        if !delta_x.is_finite() || !delta_y.is_finite() {
            return;
        }
        let before = (self.scroll_x(), self.scroll_y);
        if let Some(page) = self.page.as_mut() {
            page.scroll_x = (before.0 + delta_x).clamp(0., page.max_scroll_x());
        }
        self.scroll_y += delta_y;
        self.clamp_scroll();
        let after = (self.scroll_x(), self.scroll_y);
        if after != before {
            if relative {
                self.note_viewport_scroll(before, after);
            }
            let scroll_y = self.scroll_y;
            let size = self.viewport.css_size();
            let mut anim_changed = false;
            let mut state_changed = false;
            if let Some(page) = self.page.as_mut() {
                anim_changed = page.refresh_scroll_animations(scroll_y, size);
                if page.author.iter().any(|s| s.has_scroll_state_queries()) {
                    page.dirty.restyle_all();
                    state_changed = true;
                }
                if anim_changed || state_changed || page.paint_follows_scroll() {
                    page.rebuild_paint(scroll_y);
                    self.counters.display_list_builds += 1;
                } else {
                    page.scrolled_bars(scroll_y);
                }
            }
            if anim_changed || state_changed {
                self.flush_rendering(false);
            }
            self.invalidate_frame();
        }
    }

    /// Kept for the internal callers of [`View::scroll_viewport_by_kind`] that are absolute.
    pub(crate) fn scroll_viewport_by(&mut self, delta_x: f32, delta_y: f32) {
        self.scroll_viewport_by_kind(delta_x, delta_y, false);
    }

    /// Dispatches the `wheel` event of a wheel at `(x, y)` (viewport CSS px) that a compositor
    /// already scrolled the page for ([`PaintSnapshot::scroll_limit`]), without scrolling: only
    /// passive listeners were registered when it did, so the event cannot hold the scroll back.
    /// The offset follows with [`View::scroll_page_to`]. Nothing happens on a page without
    /// scripts.
    pub fn wheel_scrolled_at(&mut self, x: f32, y: f32, delta_x: f32, delta_y: f32) {
        let listening = self.dom_listening()
            || self
                .page
                .as_ref()
                .is_some_and(|p| !p.frame_boxes.is_empty());
        if [x, y, delta_x, delta_y].iter().all(|v| v.is_finite()) && listening {
            self.dom_wheel(Some((x, y)), delta_x, delta_y);
        }
    }

    /// Scrolls the page to `scroll_y` CSS px (clamped to the document; ignored unless finite)
    /// as a wheel over the page would, without dispatching `wheel`: for a compositor that
    /// scrolled a page by itself ([`PaintSnapshot::scroll_limit`]). Viewport snapping applies.
    /// This is a relative scroll for `scroll-state(scrolled)` queries.
    pub fn scroll_page_to(&mut self, scroll_y: f32) {
        self.scroll_page_to_kind(scroll_y, true);
    }

    /// [`View::scroll_page_to`], an absolute scroll when `relative` is false.
    pub(crate) fn scroll_page_to_kind(&mut self, scroll_y: f32, relative: bool) {
        if !scroll_y.is_finite() {
            return;
        }
        if let Some(p) = self.page.as_mut() {
            p.smooth.cancel_own();
        }
        let before = self
            .page
            .as_ref()
            .map(|p| p.offsets.clone())
            .unwrap_or_default();
        let before_y = self.scroll_y;
        if relative {
            self.scroll_page_by_relative(scroll_y - self.scroll_y);
        } else {
            self.scroll_page_by(scroll_y - self.scroll_y);
        }
        self.snap_after_scroll(&before, before_y);
    }

    /// For an embedder whose compositor glides the page by itself
    /// ([`PaintSnapshot::scroll_limit`]): a smooth scroll of the page that script asks for after
    /// the next [`View::paint_snapshot`] is not animated by the view but announced in
    /// [`PaintSnapshot::glide`] (while the page may scroll on the compositor); the embedder
    /// glides there and reports the offsets through [`View::scroll_page_to`] as for a wheel.
    pub fn set_compositor_glides(&mut self, on: bool) {
        self.compositor_glides = on;
    }

    /// Current vertical scroll offset in CSS pixels.
    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    /// The topmost element under the viewport point `(x, y)` (CSS px, origin at the top-left of
    /// the viewport, the same unit as [`View::scroll_y`]); `None` when no document is loaded, the
    /// point is outside the viewport or not finite.
    ///
    /// The document point is `(x + scroll_x, y + scroll_y)`. Topmost means last painted, so the display
    /// list's order decides (z-index, positioned boxes, later siblings, inline-blocks); a point
    /// outside an `overflow` clip does not hit the clipped content, and a point in a rounded
    /// corner that `border-radius` cuts off does not hit the box (descendants are still clipped
    /// to the padding-box rectangle only, as when painting). `visibility: hidden` boxes and text
    /// are skipped but their visible descendants are hit. Text resolves to its parent element,
    /// and an inline element is hit through the text and the background or border fragments it
    /// has on its lines. A point that hits nothing (the canvas, or margins around the root box)
    /// returns the root element (`<html>`).
    ///
    /// `pointer-events: none` removes an element's own boxes and fragments from the targets (the
    /// point falls through to what is painted below; a descendant with `pointer-events: auto`
    /// is still hit). Not supported: hits on box shadows, outlines and list markers (not
    /// targets), elements with `opacity: 0` and their subtrees (not painted, so not hit;
    /// browsers still hit them). No event is dispatched; see [`InputEvent`] for pointer input.
    ///
    /// Transforms: a transformed element and its descendants are hit where they are painted (2D
    /// transforms, nested ones included; a clip outside the element applies in the outer space,
    /// a clip inside it in the element's own space). A box whose transform is not invertible
    /// paints nothing and is not hit.
    ///
    /// `position: fixed` boxes are hit where they are painted, at their viewport position at the
    /// current scroll (not at `y + scroll_y` of the document); the returned point is in the box.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitTestResult> {
        let (node, local, text) = self.locate(x, y)?;
        let page = self.page.as_ref()?;
        let node = page.map_area(node, local).unwrap_or(node);
        let el = page.document.element(node)?;
        Some(HitTestResult {
            link: page.link_of(node).map(|(_, url)| url),
            text,
            node: NodeHandle::of(node),
            tag: el.name.clone(),
            id: el.id().map(str::to_owned),
            x: local.0,
            y: local.1,
            frame: page.subframes.hit(node, local, 1),
        })
    }

    /// The element under the viewport point and the point in its box; the flag says the point
    /// is over text (the element is then the text's parent).
    fn locate(&self, x: f32, y: f32) -> Option<(lode_dom::NodeId, (f32, f32), bool)> {
        let page = self.page.as_ref()?;
        let size = self.viewport.css_size();
        if !(x.is_finite() && y.is_finite())
            || x < 0.0
            || y < 0.0
            || x >= size.width
            || y >= size.height
        {
            return None;
        }
        let (dx, dy) = (x + page.scroll_x, y + self.scroll_y);
        let doc = &page.document;
        let (mut node, mut local) = match page.hit_map.hit_scrolled(
            dx,
            dy,
            lode_layout::Point {
                x: page.scroll_x,
                y: self.scroll_y,
            },
        ) {
            Some(r) => (Some(r.node), (r.point.x - r.rect.x, r.point.y - r.rect.y)),
            None => (None, (0.0, 0.0)),
        };
        // A text node hits as its parent element.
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
        if doc.inert(node) {
            return Some((doc.modal()?, (0., 0.), false));
        }
        Some((node, local, text))
    }

    /// Height of the laid-out document in CSS pixels (0 with no document).
    pub fn document_height(&self) -> f32 {
        self.page.as_ref().map_or(0.0, |p| p.layout.document_height)
    }

    pub fn url(&self) -> Option<&Url> {
        self.page.as_ref().map(|p| &p.url)
    }

    pub fn title(&self) -> Option<String> {
        self.page.as_ref().and_then(|p| p.document.title())
    }

    /// The page document's theme colour: the colour of the first valid `<meta
    /// name="theme-color">` for the current viewport and environment (see the `theme_color`
    /// module), or `None` when there is none or no document is loaded. Shows the state of the
    /// last navigation or rendering update; a change is reported by
    /// [`ViewEvent::ThemeColorChanged`].
    pub fn theme_color(&self) -> Option<Color> {
        self.page.as_ref().and_then(|p| p.theme_color)
    }

    /// The encoding the current document was decoded with. `file:` documents are sniffed (BOM,
    /// then `<meta>` prescan of the first 1024 bytes, default UTF-8; see
    /// [`lode_html::encoding`] for the supported encodings and limits); documents loaded from a
    /// string (`load_html`, `about:blank`) are already text and report UTF-8.
    pub fn document_encoding(&self) -> Option<Encoding> {
        self.page.as_ref().map(|p| p.encoding)
    }

    /// The viewport as the embedder set it (device pixels and scale factor, without the zoom).
    // The field `viewport` is the effective one (with the zoom), by design.
    #[allow(clippy::misnamed_getters)]
    pub fn viewport(&self) -> ViewConfig {
        self.embedder_viewport
    }

    /// Takes all pending events.
    pub fn drain_events(&mut self) -> Vec<ViewEvent> {
        self.events.drain(..).collect()
    }

    /// Renders the visible part of the document (or a white frame when no
    /// document is loaded). Applies pending document edits first (the same rendering update
    /// as [`View::pump`], without its event), so the frame shows the latest state even when
    /// the embedder did not pump; it does not run queued navigations.
    pub fn render(&mut self) -> Frame {
        self.flush_for_frame();
        self.collect_garbage();
        self.frame_wanted = false;
        let (w, h, scale) = (
            self.viewport.width,
            self.viewport.height,
            self.viewport.scale_factor,
        );
        let image = match &self.page {
            Some(page) if !page.unpainted() => {
                let (image, visited) = lode_paint::rasterize_viewport_counted(
                    &page.display_list,
                    Some(&page.display_index),
                    &page.fonts.ctx,
                    w,
                    h,
                    scale,
                    lode_layout::Point {
                        x: page.scroll_x,
                        y: self.scroll_y,
                    },
                );
                self.counters.rasters += 1;
                self.counters.raster_items_visited += visited as u64;
                self.counters.last_raster_items_visited = visited as u64;
                image
            }
            // No document, or its first paint is waiting for stylesheets: a blank page.
            _ => {
                let list = lode_paint::DisplayList {
                    background: lode_css::Color::WHITE,
                    items: Vec::new(),
                };
                lode_paint::rasterize(&list, &self.fonts, w, h, scale)
            }
        };
        self.record_paint_timings();
        Frame {
            width: image.width,
            height: image.height,
            rgba: image.rgba,
        }
    }

    /// Whether the current display list meets the engine's Paint Timing
    /// content criterion. Query immediately after rendering a frame. Works
    /// even for documents that never needed a script host. This does not
    /// check for occlusion or presentation on screen.
    pub fn frame_has_content(&self) -> bool {
        self.page
            .as_ref()
            .is_some_and(|p| !p.unpainted() && Self::contentful(&p.display_list))
    }

    /// Paint Timing's contentful: text, an image, or a background or border image that is a file
    /// (a gradient is none).
    fn contentful(list: &lode_paint::DisplayList) -> bool {
        list.items.iter().any(|d| {
            matches!(
                d,
                lode_paint::DisplayItem::Image { .. }
                    | lode_paint::DisplayItem::ImageView { .. }
                    | lode_paint::DisplayItem::BackgroundImage { .. }
                    | lode_paint::DisplayItem::BorderImageUrl { .. }
                    | lode_paint::DisplayItem::Text { .. }
            )
        })
    }

    /// The first paint and first contentful paint timings of the page's script host, noted
    /// by each frame the embedder takes ([`View::render`] or [`View::paint_snapshot`]).
    fn record_paint_timings(&mut self) {
        if let Some(p) = self.page.as_mut().filter(|p| !p.unpainted())
            && let Some(h) = p.script.as_mut()
            && let Some(el) = h.el.as_mut()
        {
            if !h.painted[0] {
                h.painted[0] = true;
                el.js_mut().record_timing("first-paint", "paint");
            }
            if !h.painted[1] && Self::contentful(&p.display_list) {
                h.painted[1] = true;
                el.js_mut().record_timing("first-contentful-paint", "paint");
            }
        }
    }

    /// What a compositor needs to paint the visible part of the document itself (`lode-gpu`):
    /// the display list, shared and not copied, with the scale and scroll offset it is shown
    /// at. Runs the same rendering update as [`View::render`] and counts as a frame. `None`
    /// without a document or while its first paint waits for stylesheets: show a white frame.
    pub fn paint_snapshot(&mut self) -> Option<PaintSnapshot> {
        self.flush_for_frame();
        self.collect_garbage();
        self.frame_wanted = false;
        // Smooth scrolls of the page script asks for from now on go to the compositor, while
        // the page may scroll there.
        if let Some(p) = self.page.as_mut() {
            p.smooth.handoff = self.compositor_glides && p.compositor_scrollable();
            p.smooth.handoff_boxes = if p.smooth.handoff {
                p.scroll_layers
                    .iter()
                    .filter(|(id, _)| p.scrollers.contains_key(id))
                    .map(|(&id, l)| (id, (l.node, l.max_x, l.max_y)))
                    .collect()
            } else {
                Default::default()
            };
        }
        let scale = self.viewport.scale_factor;
        let (width, height) = (self.viewport.width, self.viewport.height);
        let scroll_y = self.scroll_y;
        let max_scroll = (self.document_height() - self.viewport.css_size().height).max(0.0);
        let view = self.viewport.css_size();
        let snapshot = self
            .page
            .as_ref()
            .filter(|p| !p.unpainted())
            .map(|page| (page, page.wheel_regions().unwrap_or_default()))
            .map(|(page, regions)| PaintSnapshot {
                motion: page.hit_map.motion_layers(&page.transitions, &page.styles),
                list: page.display_list.clone(),
                fonts: page.fonts.ctx.clone(),
                width,
                height,
                scale,
                scroll_x: page.scroll_x,
                scroll_y,
                // Sticky boxes and scrollbars are placed in the list for this scroll offset,
                // except a thumb the compositor can move.
                scroll_dependent: page.paint_follows_scroll() || page.viewport_bar_moves(),
                thumb: page.viewport_thumb(),
                scroll_limit: page.compositor_scrollable().then_some(max_scroll),
                wheel_regions: regions
                    .iter()
                    .filter(|(_, s)| *s == scroll::RegionSpace::Document)
                    .map(|&(r, _)| r)
                    .collect(),
                sticky_wheel_regions: regions
                    .iter()
                    .filter_map(|&(r, s)| match s {
                        scroll::RegionSpace::Sticky(shift) => Some((r, shift)),
                        _ => None,
                    })
                    .collect(),
                // A fixed box's region stays where it is in the viewport: one outside it (a
                // menu slid off to the side) never meets a wheel.
                viewport_wheel_regions: regions
                    .iter()
                    .filter(|(_, s)| *s == scroll::RegionSpace::Viewport)
                    .map(|&(r, _)| r)
                    .filter(|r| {
                        r.x < view.width
                            && r.y < view.height
                            && r.x + r.width > 0.0
                            && r.y + r.height > 0.0
                    })
                    .collect(),
                key_page: (page.compositor_scrollable() && page.compositor_keys())
                    .then(|| self.key_page_px(&[])),
                key_box: page
                    .compositor_scrollable()
                    .then(|| page.compositor_key_box())
                    .flatten(),
                keys_taken: page.keys_taken(),
                glide: page.smooth.glide,
                box_glide: page.smooth.box_glide,
            });
        self.record_paint_timings();
        snapshot
    }

    /// What loading the current page's `<img>` images did (all zero without a page): how many
    /// elements, distinct URLs, successful decodes and failures, and the decoded bytes held. A
    /// URL shared by several `<img>` elements counts once. Replacing an exclusively detached
    /// request does not refund the abandoned attempt.
    pub fn image_stats(&self) -> ImageStats {
        self.page
            .as_ref()
            .map(|p| p.images.stats)
            .unwrap_or_default()
    }

    /// The page has not finished loading: something is on its way, or its `LoadFinished` is still
    /// to come. That waits for a rendering update, when nothing is on its way any more.
    pub fn loading(&self) -> bool {
        self.load_finished_waiting.is_some() || self.pending_subresources() != 0
    }

    /// How many classic scripts, images and stylesheets of the current page are still being fetched
    /// or wait for a free fetch slot, plus the `<iframe>` documents still loading in
    /// [`LoadMode::Deferred`] (0 without a page). Those images are broken, and those
    /// sheets not applied, until `pump()` applies them. Also counts one active worker
    /// queue per document for embedders that pump until work settles. Workers never
    /// delay `load` or `LoadFinished`, so a page exchanging messages continuously can
    /// finish loading while this count remains positive.
    pub fn pending_subresources(&self) -> usize {
        self.pending_resources(script::Pending::Pump)
    }

    fn pending_resources(&self, kind: script::Pending) -> usize {
        self.page.as_ref().map_or(0, |p| {
            let images = match kind {
                script::Pending::Load => p.images.pending_load(),
                script::Pending::Pump => p.images.pending(),
            };
            images
                + p.sheet_cache.pending()
                + usize::from(p.sheet_cache.uncollected)
                + p.fonts.pending()
                + p.subframes.pending_count(kind)
                + p.script.as_ref().map_or(0, |s| s.pending_tasks(kind))
                + p.subframes.pending_scripts(kind)
        })
    }

    /// What loading the current page's `@font-face` fonts did (all zero without a page): rules
    /// declared, faces loaded, failed and still pending, and the encoded bytes read. Pending
    /// fonts count in [`View::pending_subresources`] too.
    pub fn font_stats(&self) -> FontStats {
        self.page
            .as_ref()
            .map(|p| p.fonts.stats)
            .unwrap_or_default()
    }

    /// What loading the current page's external stylesheets (`<link rel=stylesheet>` and
    /// `@import`) did (all zero without a page).
    pub fn stylesheet_stats(&self) -> StylesheetStats {
        self.page
            .as_ref()
            .map(|p| p.sheet_stats)
            .unwrap_or_default()
    }

    /// The source of the current document, if any (for view-source style tooling).
    pub fn html_source(&self) -> Option<&str> {
        self.page.as_ref().map(|p| &*p.html)
    }

    // ---- internals ----

    fn clamp_scroll(&mut self) {
        let max = (self.document_height() - self.viewport.css_size().height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }

    /// Advances the frames of the animated images painted now to the pump's `now` (see the
    /// `animations` module). A changed frame invalidates the frame; returns when the next frame
    /// change is due.
    fn tick_image_animations(&mut self, now: Instant) -> Option<Instant> {
        let page = self.page.as_mut()?;
        // While the first paint waits for stylesheets, nothing is painted yet.
        if page.unpainted() {
            return None;
        }
        let (changed, wake) = page.animations.tick(&page.display_list.items, now);
        if changed {
            self.invalidate_frame();
        }
        wake
    }

    fn invalidate_frame(&mut self) {
        // The first paint waits for the stylesheets pending at the build: nothing to show yet.
        if self.page.as_ref().is_some_and(|p| p.unpainted()) {
            return;
        }
        self.frame_wanted = true;
        self.events.push_back(ViewEvent::FrameInvalidated);
    }

    /// Calls the waker unless it was called since the last `pump()`.
    fn wake(&self) {
        self.net.hub.wake();
    }

    /// Cancels the navigation being fetched, if any, and reports `Aborted` for it once.
    fn abort_inflight(&mut self) {
        if let Some(f) = self.inflight.take() {
            f.cancel.cancel();
            self.events.push_back(ViewEvent::LoadFailed {
                nav: f.id,
                url: f.target.url(),
                error: LoadError::Aborted,
            });
        }
    }

    /// Applies the results workers queued: the one for the in-flight navigation commits (or
    /// fails) it; any other is for a cancelled navigation, which was already reported, and is
    /// dropped.
    fn apply_net_results(&mut self) {
        let mut begun = None;
        while let Some(result) = self.net.try_recv() {
            if self.inflight.as_ref().is_none_or(|f| f.id != result.nav) {
                continue;
            }
            if result.more {
                // The last one has all that those before it have.
                begun = result.outcome.ok();
                continue;
            }
            begun = None;
            let Some(InFlight {
                id,
                cause,
                target,
                beginning,
                ..
            }) = self.inflight.take()
            else {
                continue;
            };
            let Beginning { ahead, redirect } = beginning;
            self.ahead = ahead;
            self.prepare_script_position(&target);
            let outcome = match &target {
                NavTarget::Push(e)
                | NavTarget::Replace(e)
                | NavTarget::Traverse { entry: e, .. } => {
                    let hint = e.download.clone();
                    let url = e.url.clone();
                    self.finish_fetched(id, &url, cause, hint.as_deref(), redirect, result.outcome)
                }
                NavTarget::Invalid { .. } => continue,
            };
            self.ahead = None;
            match outcome {
                LoadOutcome::Committed(url) => self.record_history(target, Some(url), Some(cause)),
                LoadOutcome::Failed(error) => self.fail_navigation(id, target, cause, error),
                LoadOutcome::InFlight(_) | LoadOutcome::Download => {}
            }
        }
        if let Some(mut inflight) = self.inflight.take() {
            if let Some(doc) = begun {
                let requested = inflight.target.url();
                self.look_ahead(&mut inflight.beginning, &requested, inflight.cause, &doc);
            }
            if let Some(ahead) = &mut inflight.beginning.ahead {
                ahead.pump();
            }
            self.inflight = Some(inflight);
        }
    }

    /// Requests what `doc`, the beginning of the document that was `requested`, asks for (see
    /// [`preload::Ahead`]).
    fn look_ahead(
        &self,
        beginning: &mut Beginning,
        requested: &str,
        cause: NavigationCause,
        doc: &net::FetchedDocument,
    ) {
        // A document that redirects led to is the delegate's to allow, as at its end.
        if doc.url.as_str() != requested {
            let decision = *beginning.redirect.get_or_insert_with(|| {
                self.delegate.navigation_request(&NavigationRequest {
                    url: doc.url.clone(),
                    cause,
                    referrer: None,
                    replaces: false,
                    post: None,
                })
            });
            if decision == NavigationDecision::Deny {
                return;
            }
        }
        let Ok((html, encoding)) = net::decode_document(doc) else {
            return;
        };
        let Some(scan) = preload::Scan::new(&html, &doc.csp, true) else {
            return;
        };
        let origin = Origin::of(&doc.url);
        let mut ahead = beginning
            .ahead
            .take()
            .filter(|a| a.is_for(&doc.url, encoding, &doc.csp, doc.referrer_policy))
            .unwrap_or_else(|| {
                let mut host = script::ScriptHost::new(doc.csp.clone());
                self.set_loaders(&mut host, &origin, encoding, doc.referrer_policy);
                Box::new(preload::Ahead {
                    url: doc.url.clone(),
                    encoding,
                    csp: doc.csp.clone(),
                    referrer: doc.referrer_policy,
                    host,
                    sheets: None,
                })
            });
        let sheets = ahead.sheets.take();
        ahead.sheets = Some(self.parse_sheets(
            &mut ahead.host,
            &doc.url,
            encoding,
            doc.referrer_policy,
            &scan,
            sheets,
        ));
        beginning.ahead = Some(ahead);
    }

    /// Gives `host` what loads the scripts of a document.
    fn set_loaders(
        &self,
        host: &mut script::ScriptHost,
        origin: &Origin,
        encoding: Encoding,
        referrer: lode_net::ReferrerPolicy,
    ) {
        let mut net = self.net.script_net();
        net.reports = host.reports.clone();
        net.limits = self.engine_config.script_limits;
        host.loader = script_loader::Loader::new(&net, origin.clone(), referrer);
        if let Some(loader) = &mut host.loader {
            loader.set_encoding(encoding);
        }
        host.modules = Some(script_modules::Modules::new(&net, origin.clone(), referrer));
    }

    /// Applies the image results workers queued: a new image is shown, with a layout if that can
    /// change it (the next `flush_rendering` does it and invalidates the frame); results of an earlier page are
    /// ignored. Queues `ResourceBlocked` for blocked images and the held `LoadFinished` once
    /// nothing is pending.
    fn apply_image_results(&mut self) {
        while let Some(result) = self.net.try_recv_image() {
            if let Some(page) = &mut self.page {
                if result.generation() == page.images.generation() {
                    if let Some(nodes) = page.images.apply(result) {
                        page.dirty.images_arrived(nodes);
                    }
                } else {
                    // An image of a frame's document, or of a page that is gone.
                    page.paint_stale |= page.subframes.apply_image(result);
                }
            }
        }
        self.queue_blocked_images();
    }

    /// Applies the stylesheet results workers queued: an arrived (or failed) sheet makes the
    /// next `flush_rendering` collect the author sheets again, which puts it at its document
    /// position. Results of an earlier page are ignored.
    fn apply_sheet_results(&mut self) {
        let Some(page) = &mut self.page else {
            while self.net.try_recv_sheet().is_some() {}
            return;
        };
        if page.sheet_cache.receive_early() {
            page.dirty.sheets_changed();
        }
        let mut results = std::mem::take(&mut page.held_sheets);
        while let Some(result) = self.net.try_recv_sheet() {
            results.push(result);
        }
        for result in results {
            if result.generation() == page.sheet_cache.generation() {
                if page.sheet_cache.apply(result) {
                    page.dirty.sheets_changed();
                }
            } else {
                // A sheet of a frame's document, or of a page that is gone.
                match page.subframes.apply_sheet(result) {
                    Ok(changed) => page.paint_stale |= changed,
                    Err(held) => page.held_sheets.push(*held),
                }
            }
        }
        if !page.held_sheets.is_empty() {
            // Retried at the next pump, which the wake asks for.
            self.net.hub.wake();
        }
    }

    /// Submits again the sheet fetches (the page's and its frames') that the engine's full
    /// worker queue refused, so a burst of hanging fetches delays sheets instead of failing them
    /// for good (see `SheetCache::retry_refused`). Returns when to pump again while some wait.
    fn retry_refused_sheets(&mut self, now: Instant) -> Option<Instant> {
        let page = self.page.as_mut()?;
        let (settled, page_at) = page.sheet_cache.retry_refused(now);
        if settled {
            page.dirty.sheets_changed();
        }
        let (settled, frames_at) = page.subframes.retry_refused_sheets(now);
        page.paint_stale |= settled;
        match (page_at, frames_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Submits again the image fetches (the page's and its frames') that the engine's full
    /// worker queue refused, so a burst of hanging fetches delays images instead of failing them
    /// for good (see `PageImages::retry_refused`): images that waited too long fail, and the
    /// documents are laid out again. Returns when to pump again while some wait.
    fn retry_refused_images(&mut self, now: Instant) -> Option<Instant> {
        let page = self.page.as_mut()?;
        let (failed, page_at) = page.images.retry_refused(now);
        if failed {
            page.dirty.relayout(&page.document);
        }
        let (failed, frames_at) = page.subframes.retry_refused_images(now);
        page.paint_stale |= failed;
        match (page_at, frames_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Submits again the font fetches (the page's and its frames') that the engine's full
    /// worker queue refused, so a burst of hanging fetches delays web fonts instead of failing
    /// them for good (see `PageFonts::retry_refused`): sources that waited too long count as
    /// failed loads and their rules move on to their next `src` entry. A face registered by
    /// that (a `data:` or `file:` entry) lays the document out again, as an arriving face
    /// does. Returns when to pump again while some wait.
    fn retry_refused_fonts(&mut self, now: Instant) -> Option<Instant> {
        let page = self.page.as_mut()?;
        let (changed, page_at) = page.fonts.retry_refused(now);
        if changed {
            page.layout_cache = lode_layout::LayoutCache::with_block_reuse();
            page.dirty.font_arrived(&page.document, &page.styles);
        }
        let (changed, frames_at) = page.subframes.retry_refused_fonts(now);
        page.paint_stale |= changed;
        match (page_at, frames_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Applies the frame document results workers queued: the page is laid out again, which
    /// builds the frames that arrived (results of an earlier page match no frame and are
    /// dropped).
    fn apply_frame_results(&mut self) {
        let mut any = false;
        while let Some(result) = self.net.try_recv_frame() {
            any = true;
            if let Some(page) = &mut self.page {
                page.subframes.deliver(result);
            }
        }
        if any && let Some(page) = &mut self.page {
            page.dirty.relayout(&page.document);
        }
    }

    /// Applies the font results workers queued: a face that arrived is registered, and the page
    /// is laid out again with it (shaped text is dropped; the next `flush_rendering` lays out
    /// and invalidates the frame). Results of an earlier page are ignored. `pump` releases the held
    /// `LoadFinished` after the rendering update.
    fn apply_font_results(&mut self) {
        let mut arrived = false;
        while let Some(result) = self.net.try_recv_font() {
            if let Some(page) = &mut self.page {
                if result.generation() == page.fonts.generation() {
                    arrived |= page.fonts.apply(result);
                } else {
                    // A face of a frame's document, or of a page that is gone.
                    page.paint_stale |= page.subframes.apply_font(result);
                }
            }
        }
        if arrived && let Some(page) = &mut self.page {
            page.layout_cache = lode_layout::LayoutCache::with_block_reuse();
            page.dirty.font_arrived(&page.document, &page.styles);
        }
        self.queue_blocked_images();
    }

    /// Queues `LoadFinished` if it was held back for images.
    fn release_load_finished(&mut self) {
        if let Some((nav, url)) = self.load_finished_waiting.take() {
            self.dom_fire_load();
            self.events.push_back(ViewEvent::LoadFinished { nav, url });
        }
    }

    /// Queues `ResourceBlocked` for each frame, image and font the resource policy blocked since
    /// the last call, and for each stylesheet of a frame document (the page's own sheets are
    /// reported by [`View::queue_blocked`]).
    fn queue_blocked_images(&mut self) {
        let Some(page) = &mut self.page else {
            return;
        };
        let mut frames = frames::BlockedUrls::default();
        page.subframes.take_blocked(&mut frames);
        let (nav, mut blocked) = (page.nav, page.images.take_blocked());
        blocked.append(&mut frames.images);
        let mut blocked_fonts = page.fonts.take_blocked();
        blocked_fonts.append(&mut frames.fonts);
        let Some(nav) = nav else {
            return;
        };
        for url in std::mem::take(&mut page.frames_blocked) {
            self.events.push_back(ViewEvent::ResourceBlocked {
                nav,
                url,
                destination: Destination::Frame,
            });
        }
        for url in blocked {
            self.events.push_back(ViewEvent::ResourceBlocked {
                nav,
                url,
                destination: Destination::Image,
            });
        }
        for url in blocked_fonts {
            self.events.push_back(ViewEvent::ResourceBlocked {
                nav,
                url,
                destination: Destination::Font,
            });
        }
        // A frame document's sheets; the page's own are queued where they are collected.
        for url in frames.sheets {
            self.events.push_back(ViewEvent::ResourceBlocked {
                nav,
                url,
                destination: Destination::Style,
            });
        }
    }

    /// Queues `LoadFailed`; always returns false (not committed).
    fn fail_load(&mut self, nav: NavigationId, url: String, error: LoadError) -> bool {
        self.events
            .push_back(ViewEvent::LoadFailed { nav, url, error });
        false
    }

    /// Adds the committed navigation to the session history. `final_url` is the URL the page was
    /// committed under when redirects changed it: the entry stores that, not the requested URL.
    ///
    /// Also sets the scroll position of the committed page: back and forward restore the entry's
    /// saved one. A fragment targets its element. Otherwise retain the position
    /// already established by the parser and the page's load handlers.
    fn record_history(
        &mut self,
        target: NavTarget,
        final_url: Option<Url>,
        cause: Option<NavigationCause>,
    ) {
        let doc = self.next_document;
        self.next_document += 1;
        let final_url = final_url.map(|mut url| {
            text_fragment::take_directive(&mut url);
            url
        });
        let restore = match target {
            NavTarget::Push(mut entry) => {
                if let Some(url) = final_url {
                    entry.url = url;
                }
                entry.submission = None;
                entry.form_source = None;
                entry.referrer = None;
                entry.doc = doc;
                let next = self.history_index.map_or(0, |i| i + 1);
                self.history.truncate(next);
                self.history.push(entry);
                self.history_index = Some(next);
                None
            }
            NavTarget::Traverse { index, .. } => {
                let index = index.min(self.history.len().saturating_sub(1));
                if let Some(entry) = self.history.get_mut(index) {
                    // Redirects across origins and error pages must not inherit
                    // state or let a traversal restore the old URL on the new page.
                    let share = final_url
                        .as_ref()
                        .is_some_and(|url| script_navigation::can_rewrite(&entry.url, url));
                    if let Some(url) = final_url {
                        entry.url = url;
                    }
                    if share {
                        let old = entry.doc;
                        for e in self.history.iter_mut().filter(|e| e.doc == old) {
                            e.doc = doc;
                        }
                    } else {
                        entry.doc = doc;
                        entry.state = None;
                        entry.manual = false;
                    }
                }
                self.history_index = Some(index);
                (cause == Some(NavigationCause::BackForward)).then(|| {
                    self.history
                        .get(index)
                        .filter(|e| !e.manual)
                        .map_or(0.0, |e| e.scroll)
                })
            }
            NavTarget::Replace(mut entry) => {
                if let Some(url) = final_url {
                    entry.url = url;
                }
                entry.submission = None;
                entry.form_source = None;
                entry.referrer = None;
                entry.doc = doc;
                match self.history_index.filter(|&i| i < self.history.len()) {
                    Some(i) => self.history[i] = entry,
                    None => {
                        self.history.push(entry);
                        self.history_index = Some(self.history.len() - 1);
                    }
                }
                None
            }
            NavTarget::Invalid { .. } => return,
        };
        let text = self.text_directive.take();
        let shown = self.show_text_fragment(text.as_deref());
        if let Some(y) = restore.or(shown) {
            self.set_scroll(y);
        } else if self
            .page
            .as_ref()
            .is_some_and(|p| p.url.fragment().is_some())
        {
            let y = self.fragment_scroll_y();
            self.set_scroll(y);
        }
        if restore.is_none() {
            self.await_text_fragment();
        }
        self.activate_script_history();
    }

    fn request_traverse(&mut self, index: usize, cause: NavigationCause) -> NavigationId {
        let entry = self.history[index].clone();
        self.request(cause, NavTarget::Traverse { index, entry })
    }

    /// Queues a navigation; in [`LoadMode::Immediate`] runs it right away.
    fn request(&mut self, cause: NavigationCause, mut target: NavTarget) -> NavigationId {
        if let NavTarget::Push(e) | NavTarget::Replace(e) = &mut target
            && !text_fragment::by_user(cause)
            && (self.page.as_ref()).is_none_or(|p| p.origin != Origin::of(&e.url))
        {
            text_fragment::take_directive(&mut e.url);
        }
        let id = NavigationId(self.next_navigation);
        self.next_navigation += 1;
        self.cancel_script_request();
        // A new navigation cancels the one being fetched.
        self.abort_inflight();
        // ... and a waiting declarative refresh; only a refresh keeps the streak of instant ones.
        self.cancel_refresh();
        if cause != NavigationCause::Refresh {
            self.refresh_streak = 0;
        }
        self.pending.push(PendingNavigation { id, cause, target });
        match self.load_mode {
            LoadMode::Immediate => self.run_pending_navigations(),
            LoadMode::Deferred => self.wake(),
        }
        id
    }

    /// Runs the newest queued navigation and drops the older ones.
    fn run_pending_navigations(&mut self) {
        let mut pending = std::mem::take(&mut self.pending);
        let Some(newest) = pending.pop() else { return };
        // Stale: superseded before it ran. Nothing of it is performed (no delegate call, no
        // history entry, no page); the embedder is told once.
        for stale in pending {
            self.events.push_back(ViewEvent::LoadFailed {
                nav: stale.id,
                url: stale.url(),
                error: LoadError::Aborted,
            });
        }
        let PendingNavigation { id, cause, target } = newest;
        match target {
            NavTarget::Invalid { url, error } => {
                self.events.push_back(ViewEvent::LoadFailed {
                    nav: id,
                    url,
                    error,
                });
            }
            target @ (NavTarget::Push(_) | NavTarget::Replace(_) | NavTarget::Traverse { .. }) => {
                let (NavTarget::Push(entry)
                | NavTarget::Replace(entry)
                | NavTarget::Traverse { entry, .. }) = &target
                else {
                    return;
                };
                // A download link to the page's own URL plus a fragment is still a download.
                if entry.download.is_none() && self.try_same_document(id, cause, &target) {
                    return;
                }
                self.prepare_script_position(&target);
                let replaces = matches!(target, NavTarget::Replace(_));
                match self.load_entry(id, entry, cause, replaces) {
                    LoadOutcome::Committed(url) => {
                        self.record_history(target, Some(url), Some(cause));
                    }
                    LoadOutcome::Failed(error) => self.fail_navigation(id, target, cause, error),
                    LoadOutcome::Download => {}
                    LoadOutcome::InFlight(cancel) => {
                        self.inflight = Some(InFlight {
                            id,
                            cause,
                            target,
                            cancel,
                            beginning: Beginning::default(),
                        });
                    }
                }
            }
        }
    }

    /// For a page-initiated navigation the same URL policy as for a page's subresources applies,
    /// so a web page cannot send the view to a `file:` URL (the delegate and `allow_file_urls`
    /// come on top of this, not instead).
    fn page_refuses(&self, url: &Url, cause: NavigationCause) -> Option<String> {
        let page = self.page.as_ref().filter(|_| by_page(cause))?;
        match lode_net::policy::check_request(
            url,
            Destination::Document,
            lode_net::Initiator::Document(&page.url),
        ) {
            lode_net::Verdict::Block(reason) => Some(reason.to_string()),
            _ => None,
        }
    }

    /// Starts the load of one navigation. `file:`, `about:blank` and `load_html` documents are
    /// read and committed right here (synchronously, also inside `pump()`; they are local and
    /// bounded by `max_document_bytes`). An `http(s)` document is fetched through the
    /// [`Fetcher`]: on a pool worker in [`LoadMode::Deferred`] (the result is committed by a
    /// later `pump()`), inline in [`LoadMode::Immediate`] (the call blocks until the response is
    /// read or fails, which is what synchronous callers expect).
    fn load_entry(
        &mut self,
        nav: NavigationId,
        entry: &HistoryEntry,
        cause: NavigationCause,
        replaces: bool,
    ) -> LoadOutcome {
        let url = entry.url.clone();
        if let (Some(hint), "data") = (&entry.download, url.scheme()) {
            return self.download_data_url(nav, cause, url, hint);
        }
        if let Some(reason) = self.page_refuses(&url, cause) {
            return LoadOutcome::Failed(LoadError::Blocked(reason));
        }
        // Strings are already text: UTF-8. Files are decoded below.
        let mut encoding = Encoding::Utf8;
        let mut network: Option<Arc<dyn Fetcher>> = None;
        let html: Rc<str> = match &entry.source {
            Source::Html(h) => Rc::clone(h),
            Source::Url
                if entry.submission.is_some() && !matches!(url.scheme(), "http" | "https") =>
            {
                // Defence in depth: `submit` already refuses these.
                return LoadOutcome::Failed(LoadError::Blocked(
                    "a POST navigation is only allowed to http(s)".into(),
                ));
            }
            Source::Url => match url.scheme() {
                "about" if url.path() == "blank" => Rc::from(""),
                "file" if !self.engine_config.allow_file_urls => {
                    return LoadOutcome::Failed(LoadError::FileAccessDisabled);
                }
                "file" => Rc::from(String::new()), // read below, after the delegate allowed it
                scheme @ ("http" | "https") => {
                    let Some(fetcher) = self.net.fetcher.clone() else {
                        return LoadOutcome::Failed(LoadError::UnsupportedScheme(
                            scheme.to_string(),
                        ));
                    };
                    // Pure and instant, so it runs here and a refused request never reaches the
                    // pool or the fetcher.
                    match lode_net::policy::check_request(
                        &url,
                        Destination::Document,
                        lode_net::Initiator::Embedder,
                    ) {
                        lode_net::Verdict::Allow => {}
                        lode_net::Verdict::Block(reason) => {
                            return LoadOutcome::Failed(LoadError::Blocked(reason.to_string()));
                        }
                        other => {
                            return LoadOutcome::Failed(LoadError::Blocked(format!("{other:?}")));
                        }
                    }
                    network = Some(fetcher);
                    Rc::from(String::new()) // fetched below, after the delegate allowed it
                }
                other => {
                    return LoadOutcome::Failed(LoadError::UnsupportedScheme(other.to_string()));
                }
            },
        };
        let request = NavigationRequest {
            url: url.clone(),
            cause,
            referrer: (entry.referrer.as_ref())
                .and_then(|r| lode_net::referrer::referrer_for_policy(&r.source, &url, r.policy)),
            replaces,
            post: entry.submission.as_ref().map(|s| PostData {
                body: s.body.clone(),
                content_type: s.content_type.clone(),
            }),
        };
        if self.delegate.navigation_request(&request) == NavigationDecision::Deny {
            return LoadOutcome::Failed(LoadError::Denied);
        }
        if entry.download.is_none() && !self.allow_unload() {
            return LoadOutcome::Failed(LoadError::Aborted);
        }
        self.events.push_back(ViewEvent::NavigationStarted {
            nav,
            url: url.clone(),
        });
        if let Some(fetcher) = network {
            let mut fetch = match &entry.submission {
                Some(post) => FetchRequest::post(
                    url.clone(),
                    Destination::Document,
                    post.body.clone(),
                    &post.content_type,
                ),
                None => FetchRequest::new(url.clone(), Destination::Document),
            };
            if entry.submission.is_some() {
                // The `Origin` header of the POST: the submitting document's.
                fetch.initiator = match &entry.form_source {
                    Some(form) => Some(form.origin.clone()),
                    None => self.page.as_ref().map(|p| p.origin.clone()),
                };
            }
            fetch.top_level_url = Some(url.clone());
            if cause == NavigationCause::Reload {
                // A reload validates a cached document (a fetcher with an HTTP cache); back and
                // forward may use it.
                fetch.cache_mode = lode_net::CacheMode::NoCache;
            }
            fetch.headers.push((
                "Accept".into(),
                "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8".into(),
            ));
            let limit = self.engine_config.max_document_bytes;
            let cancel = CancelToken::new();
            let options = net::DocumentOptions {
                referrer: entry.referrer.as_deref().cloned(),
                force_download: entry.download.is_some(),
                form_policy: match &entry.form_source {
                    Some(form) => Some((form.csp.clone(), form.url.clone())),
                    None => self
                        .page
                        .as_ref()
                        .filter(|_| cause == NavigationCause::FormSubmit)
                        .map(|p| (p.csp.clone(), p.url.clone())),
                },
                ahead: self.engine_config.scripting && self.subresource_mode == LoadMode::Deferred,
            };
            return match self.load_mode {
                LoadMode::Immediate => {
                    let mut beginning = Beginning::default();
                    let mut begun = |doc| {
                        self.look_ahead(&mut beginning, url.as_str(), cause, &doc);
                    };
                    let begun = options.ahead.then_some(&mut begun as &mut dyn FnMut(_));
                    let outcome =
                        net::fetch_document(&*fetcher, &fetch, options, limit, &cancel, begun);
                    let Beginning { ahead, redirect } = beginning;
                    self.ahead = ahead;
                    let hint = entry.download.as_deref();
                    let done = self.finish_fetched(nav, &url, cause, hint, redirect, outcome);
                    self.ahead = None;
                    done
                }
                LoadMode::Deferred => {
                    match self.net.spawn_document_fetch(
                        nav,
                        fetcher,
                        fetch,
                        options,
                        limit,
                        cancel.clone(),
                    ) {
                        Ok(()) => LoadOutcome::InFlight(cancel),
                        Err(e) => LoadOutcome::Failed(e),
                    }
                }
            };
        }
        let html = if matches!(entry.source, Source::Url) && url.scheme() == "file" {
            match read_file(&url, self.engine_config.max_document_bytes) {
                Ok((text, enc)) => {
                    encoding = enc;
                    self.next_is_xml = net::is_xhtml_path(&url);
                    Rc::from(text)
                }
                Err(e) => return LoadOutcome::Failed(e),
            }
        } else {
            html
        };
        // A supplied HTML string does not own its base URL's origin.
        // Establish that before the first parser-blocking script can run.
        if matches!(entry.source, Source::Html(_)) {
            self.commit_page(nav, url.clone(), html, encoding, Origin::opaque(), true);
        } else {
            self.commit_load(nav, url.clone(), html, encoding);
        }
        LoadOutcome::Committed(url)
    }

    /// The end of a network load: asks the delegate about the final URL if redirects led
    /// elsewhere (the delegate cannot be asked per hop: the fetch ran on a worker; `redirect` is
    /// its answer if it was asked before the end), decodes the
    /// body (HTML, plain text as a `<pre>` document, an image as an image document, else
    /// `NotRenderable`) and commits the page
    /// under the final URL.
    fn finish_fetched(
        &mut self,
        nav: NavigationId,
        requested: &Url,
        cause: NavigationCause,
        download_hint: Option<&str>,
        redirect: Option<NavigationDecision>,
        outcome: Result<net::FetchedDocument, LoadError>,
    ) -> LoadOutcome {
        let mut doc = match outcome {
            Ok(doc) => doc,
            Err(e) => return LoadOutcome::Failed(e),
        };
        if doc.url != *requested {
            let decision = redirect.unwrap_or_else(|| {
                self.delegate.navigation_request(&NavigationRequest {
                    url: doc.url.clone(),
                    cause,
                    referrer: None,
                    replaces: false,
                    post: None,
                })
            });
            if decision == NavigationDecision::Deny {
                return LoadOutcome::Failed(LoadError::Denied);
            }
        }
        if let Some(meta) = &doc.download {
            let suggested_filename =
                download::suggest_filename(meta.disposition.as_deref(), download_hint, &doc.url);
            self.finish_download(nav, doc.url.clone(), suggested_filename, meta.mime.clone());
            return LoadOutcome::Download;
        }
        // Who may learn from the scroll position whether a page has some text: see the module.
        if !text_fragment::by_user(cause)
            && (self.page.as_ref()).is_none_or(|p| p.origin != Origin::of(&doc.url))
        {
            text_fragment::take_directive(&mut doc.url);
        }
        // An image response is an image document: the body is the image, not fetched again.
        if let Some(image_doc) = image_document::build(&doc) {
            self.image_seed = Some((image_doc.url, image_doc.image));
            self.commit_load(
                nav,
                doc.url.clone(),
                Rc::from(image_doc.html),
                Encoding::Utf8,
            );
            return LoadOutcome::Committed(doc.url);
        }
        match net::decode_document(&doc) {
            Ok((text, encoding)) => {
                self.header_refresh = doc.refresh.clone();
                self.header_modified = doc.modified;
                self.document_referrer = doc.document_referrer;
                self.header_referrer_policy = doc.referrer_policy;
                self.header_csp = doc.csp.clone();
                self.document_status = doc.status;
                self.document_timing = doc.timing.clone();
                self.next_is_xml = net::is_xml_kind(&doc.kind);
                // A place to scroll to can be past what is there first.
                self.may_pause = self.subresource_mode == LoadMode::Deferred
                    && cause != NavigationCause::BackForward
                    && doc.url.fragment().is_none();
                self.commit_load(nav, doc.url.clone(), Rc::from(text), encoding);
                LoadOutcome::Committed(doc.url)
            }
            Err(e) => LoadOutcome::Failed(e),
        }
    }

    /// Ends a navigation as a download: `DownloadRequested`, then `LoadFinished`. The page,
    /// the history and the scroll position are untouched.
    fn finish_download(
        &mut self,
        nav: NavigationId,
        url: Url,
        suggested_filename: String,
        mime: Option<String>,
    ) {
        self.events.push_back(ViewEvent::DownloadRequested {
            nav,
            url: url.clone(),
            suggested_filename,
            mime,
        });
        self.events.push_back(ViewEvent::LoadFinished { nav, url });
    }

    /// An `<a download href="data:...">` link: no fetch, the delegate is asked as for any
    /// navigation, then the download is announced at once.
    fn download_data_url(
        &mut self,
        nav: NavigationId,
        cause: NavigationCause,
        url: Url,
        hint: &str,
    ) -> LoadOutcome {
        let request = NavigationRequest {
            url: url.clone(),
            cause,
            referrer: None,
            replaces: false,
            post: None,
        };
        if self.delegate.navigation_request(&request) == NavigationDecision::Deny {
            return LoadOutcome::Failed(LoadError::Denied);
        }
        self.events.push_back(ViewEvent::NavigationStarted {
            nav,
            url: url.clone(),
        });
        let hint = Some(hint).filter(|h| !h.is_empty());
        let name = download::suggest_filename(None, hint, &url);
        let mime = download::data_url_mime(&url);
        self.finish_download(nav, url, name, mime);
        LoadOutcome::Download
    }

    /// Reports a failed navigation: queues `LoadFailed`, and with
    /// [`EngineConfig::error_pages`] commits the built-in error page for the failed URL (the
    /// history entry keeps the real URL, so reload retries it).
    fn fail_navigation(
        &mut self,
        nav: NavigationId,
        target: NavTarget,
        cause: NavigationCause,
        error: LoadError,
    ) {
        self.navigation_signal("denied");
        let url = target.url();
        self.fail_load(nav, url.clone(), error.clone());
        // A page that may not go to an address, such as a web page to a `file:` URL, or that names
        // a scheme of another program, stays.
        let entry = match &target {
            NavTarget::Push(e) | NavTarget::Replace(e) | NavTarget::Traverse { entry: e, .. } => {
                Some(&e.url)
            }
            NavTarget::Invalid { .. } => None,
        };
        let kept = entry.is_some_and(|url| {
            self.page_refuses(url, cause).is_some()
                || (by_page(cause)
                    && self.page.is_some()
                    && matches!(error, LoadError::UnsupportedScheme(_)))
        });
        let shown = self.engine_config.error_pages
            && !kept
            && !matches!(
                error,
                LoadError::Aborted | LoadError::Denied | LoadError::InvalidUrl(_)
            );
        if let (
            true,
            NavTarget::Push(e) | NavTarget::Replace(e) | NavTarget::Traverse { entry: e, .. },
        ) = (shown, &target)
        {
            let page_url = e.url.clone();
            let html = net::error_page_html(&url, &error);
            self.next_script_position = None;
            self.commit_page(
                nav,
                page_url,
                Rc::from(html),
                Encoding::Utf8,
                Origin::opaque(),
                false,
            );
            self.record_history(target, None, None);
        }
    }

    /// Builds and installs the page for `nav` and queues the commit events, ending with
    /// `LoadFinished`.
    fn commit_load(&mut self, nav: NavigationId, mut url: Url, html: Rc<str>, encoding: Encoding) {
        self.text_directive = text_fragment::take_directive(&mut url);
        let origin = Origin::of(&url);
        self.commit_page(nav, url, html, encoding, origin, true);
    }

    /// [`View::commit_load`]; `finished` is false for an error page, which is not a finished
    /// load.
    fn commit_page(
        &mut self,
        nav: NavigationId,
        url: Url,
        html: Rc<str>,
        encoding: Encoding,
        origin: Origin,
        finished: bool,
    ) {
        if self.dom_listening() {
            self.dom_dispatch(
                lode_js::dom::HostTarget::Window,
                &lode_js::dom::HostEvent::new("pagehide", false, false),
            );
            self.dom_dispatch(
                lode_js::dom::HostTarget::Window,
                &lode_js::dom::HostEvent::new("unload", false, false),
            );
        }
        let old_title = self.title();
        self.save_scroll();
        if let Some(old) = &self.page {
            old.images.leave();
            old.fonts.leave();
            if let Some(fetch) = old.script.as_ref().and_then(|s| s.fetch.as_ref()) {
                fetch.leave();
            }
        }
        let (mut page, mut html_errors, css_errors) =
            self.build_page(url.clone(), html, encoding, origin);
        page.nav = Some(nav);
        page.refresh = refresh::discover(
            &page.document,
            &url,
            &page.base,
            self.header_refresh.take().as_deref(),
        );
        page.accepts_refresh = page.refresh.is_none();
        let icon = pick_favicon(&page);
        page.favicon = icon.clone();
        let color = theme_color::pick(
            &page.document,
            self.viewport.style_viewport(),
            &self.environment,
        );
        page.theme_color = color;
        let blocked = std::mem::take(&mut page.blocked_at_build);
        let script_events = std::mem::take(&mut page.script_events);
        // Browsers create about:blank without running the HTML parser, so the
        // parser's missing-doctype error for the empty source is not reported.
        if url.scheme() == "about" && url.path() == "blank" {
            html_errors = 0;
        }
        let started = std::mem::take(&mut page.started_at_build);
        self.page = Some(Box::new(page));
        self.pointer.reset();
        self.touches = Default::default();
        self.sel_input.reset();
        // An immediate load handler can both read the parser's scroll and
        // change it before record_history runs. Consume the initial offset once.
        let initial = self
            .page
            .as_ref()
            .and_then(|p| p.script.as_ref())
            .map_or(0., |host| host.initial_scroll.take().y);
        self.set_scroll(if url.fragment().is_none() {
            initial
        } else {
            0.
        });
        self.events.push_back(ViewEvent::UrlChanged {
            nav,
            url: url.clone(),
        });
        for event in script_events {
            self.events.push_back(match event {
                script::ScriptEvent::View(event) => event,
                script::ScriptEvent::ExternalBlocked(url) => ViewEvent::ResourceBlocked {
                    nav,
                    url,
                    destination: Destination::Script,
                },
                script::ScriptEvent::InlineBlocked => ViewEvent::ResourceBlocked {
                    nav,
                    url: url.clone(),
                    destination: Destination::Script,
                },
            });
        }
        let title = self.title();
        if title != old_title {
            self.events.push_back(ViewEvent::TitleChanged { title });
        }
        if icon != self.shown_favicon {
            self.shown_favicon = icon.clone();
            self.events
                .push_back(ViewEvent::FaviconChanged { nav, url: icon });
        }
        if color != self.shown_theme_color {
            self.shown_theme_color = color;
            self.events
                .push_back(ViewEvent::ThemeColorChanged { nav, color });
        }
        self.queue_blocked(nav, blocked);
        self.queue_blocked_images();
        if html_errors > 0 || css_errors > 0 {
            self.events.push_back(ViewEvent::Diagnostics {
                html_errors,
                css_errors,
            });
        }
        // Transitions started by the first styles (`@starting-style`): the page is laid out
        // with their start values before anything reads it.
        if started {
            self.flush_rendering(false);
        }
        self.invalidate_frame();
        // A load held back for the previous page's images never finishes.
        self.load_finished_waiting = None;
        if finished {
            // `LoadFinished` waits for the page's pending `http(s)` images, as the design says:
            // `apply_image_results` queues it once they arrived, failed or were blocked.
            if self.pending_resources(script::Pending::Load) > 0 {
                self.load_finished_waiting = Some((nav, url));
            } else {
                self.dom_fire_load();
                self.events.push_back(ViewEvent::LoadFinished { nav, url });
            }
        }
    }

    /// The favicon of `page` (see the `favicon` module), under the embedder's resource policy.
    /// How `http(s)` sheets are fetched: inline in `LoadMode::Immediate`, on the pool otherwise.
    fn sheet_fetch_mode(&self) -> stylesheets::FetchMode {
        match self.subresource_mode {
            LoadMode::Immediate => stylesheets::FetchMode::Inline(stylesheets::BLOCKING_TIMEOUT),
            LoadMode::Deferred => stylesheets::FetchMode::Async,
        }
    }

    /// Queues a `ResourceBlocked` event for each stylesheet the resource policy blocked.
    fn queue_blocked(&mut self, nav: NavigationId, urls: Vec<Url>) {
        for url in urls {
            self.events.push_back(ViewEvent::ResourceBlocked {
                nav,
                url,
                destination: Destination::Style,
            });
        }
    }

    /// The sheets of the page at `url` while it parses. Starts the requests for
    /// the page's classic scripts, and for the rest when the view fetches sheets on the pool.
    /// `old` are those of the beginning of the page, and stay if they are fetched under the same
    /// policy.
    fn parse_sheets(
        &self,
        host: &mut script::ScriptHost,
        url: &Url,
        encoding: Encoding,
        header_referrer: lode_net::ReferrerPolicy,
        scan: &preload::Scan,
        old: Option<preload::ParseSheets>,
    ) -> preload::ParseSheets {
        let mut sheets = old
            .filter(|s| s.csp == scan.csp)
            .unwrap_or_else(|| self.new_parse_sheets(host, url, encoding, header_referrer, scan));
        if matches!(sheets.mode, stylesheets::FetchMode::Async) {
            sheets.preload(scan);
            host.preload_modules(&scan.document, url, &scan.modules);
        }
        // Scripts are fetched on the pool in every mode.
        if let Some(loader) = &mut host.loader {
            loader.preload(&scan.document, url, &scan.scripts);
        }
        if matches!(sheets.mode, stylesheets::FetchMode::Async) {
            sheets.preload_fonts(scan, self.net.font_net());
        }
        sheets
    }

    fn new_parse_sheets(
        &self,
        host: &script::ScriptHost,
        url: &Url,
        encoding: Encoding,
        header_referrer: lode_net::ReferrerPolicy,
        scan: &preload::Scan,
    ) -> preload::ParseSheets {
        let (policy, live_csp) = csp::wrap_reporting(
            &scan.csp,
            self.net.policy.clone(),
            host.reports.clone(),
            true,
        );
        let mut net = self.net.sheet_net();
        net.policy = policy.clone();
        let mode = self.sheet_fetch_mode();
        let pooled = matches!(mode, stylesheets::FetchMode::Async);
        let mut cache = stylesheets::SheetCache::new(url, None);
        cache.encoding = encoding;
        cache.events.enable();
        if pooled {
            cache.set_early_net(net);
        } else {
            cache.set_net(net);
        }
        preload::ParseSheets {
            cache,
            images: None,
            fonts: Default::default(),
            url: url.clone(),
            allow_file: self.engine_config.allow_file_urls,
            fetcher: self.net.fetcher.clone(),
            policy,
            live_csp,
            csp: Arc::clone(&scan.csp),
            header_referrer,
            encoding,
            mode,
            left: stylesheets::BLOCKING_TIMEOUT,
            last: None,
        }
    }

    /// Requests the images that the scan of a page found, which are not needed before the page is
    /// there.
    fn preload_images(
        &self,
        url: &Url,
        scan: &preload::Scan,
        sheets: &preload::ParseSheets,
    ) -> images::PageImages {
        let mut net = self.net.image_net();
        net.policy = sheets.policy.clone();
        images::load_with_policy(
            &scan.document,
            url,
            &base_url::document_base(&scan.document, url),
            self.engine_config.allow_file_urls,
            (self.viewport.style_viewport(), self.environment),
            (
                Some(net),
                referrer::document_policy(&scan.document, sheets.header_referrer),
            ),
            None,
        )
    }

    /// Builds the page; also returns the (HTML, CSS) diagnostic counts.
    fn build_page(
        &mut self,
        url: Url,
        html: Rc<str>,
        encoding: Encoding,
        origin: Origin,
    ) -> (Page, usize, usize) {
        let xml = std::mem::take(&mut self.next_is_xml);
        let may_pause = std::mem::take(&mut self.may_pause);
        let referrer = self.document_referrer.take();
        let header_csp = std::mem::take(&mut self.header_csp);
        let status = std::mem::take(&mut self.document_status);
        let timing = self.document_timing.take();
        // Scripts run while the page is parsed (HTML only; an XHTML document runs none).
        let (ahead, mut early_sheets) = (self.ahead.take())
            .filter(|a| a.is_for(&url, encoding, &header_csp, self.header_referrer_policy))
            .map(|a| (a.host, a.sheets))
            .unzip();
        let mut script = (self.engine_config.scripting && !xml)
            .then(|| ahead.unwrap_or_else(|| script::ScriptHost::new(header_csp.clone())));
        if let Some(host) = &script {
            // For the text of a canvas until the page has fonts of its own.
            host.fonts.set_context(self.fonts.clone());
        }
        self.environment.scripting = script.is_some();
        let window = script.is_some().then(|| {
            windows::WindowTree::register(
                &self.windows,
                None,
                lode_net::ReferrerPolicy::Default,
                (origin.clone(), url.clone()),
            )
        });
        let mut parse_sheets = None;
        let parse_styles = Rc::new(RefCell::new(None));
        let parsed = match script.as_mut() {
            Some(host) => {
                host.document_status = status;
                host.document_timing = timing;
                host.environment = self.environment;
                host.set_viewport(self.viewport.style_viewport());
                host.configure_view(self.hidden, self.max_touch);
                host.online = self.online;
                host.modified = self.header_modified.take();
                host.document_referrer = referrer;
                if let Some(old) = self
                    .page
                    .as_ref()
                    .filter(|p| !origin.is_opaque() && origin.same_origin(&p.origin))
                    && let Some(s) = old.script.as_ref()
                {
                    host.window_name =
                        s.el.as_ref()
                            .map_or_else(|| s.window_name.clone(), |el| el.js().window_name());
                }
                host.charset = encoding.name();
                host.windows = window.as_ref().map(windows::WindowHandle::context);
                host.agent = window.as_ref().map(windows::WindowHandle::agent);
                host.limits = self.engine_config.script_limits;
                let mut script_net = self.net.script_net();
                script_net.reports = host.reports.clone();
                script_net.limits = self.engine_config.script_limits;
                if host.modules.is_none() {
                    self.set_loaders(host, &origin, encoding, self.header_referrer_policy);
                }
                let storage = Rc::new(storage::PageStorage::new(self, origin.clone()));
                if let Some(window) = &window {
                    windows::WindowTree::set_storage(&self.windows, window.id(), &storage);
                }
                host.storage = Some(storage);
                let fetch = Rc::new(script_fetch::ScriptFetch::new(
                    &script_net,
                    origin.clone(),
                    self.header_referrer_policy,
                ));
                // `blob:` scripts resolve in the document's own store.
                if let Some(loader) = host.loader.as_mut() {
                    loader.set_blobs(fetch.blob_store());
                }
                if let Some(modules) = host.modules.as_mut() {
                    modules.set_blobs(fetch.blob_store());
                }
                host.fetch = Some(fetch);
                host.navigation = Some(script_navigation::ScriptNavigation::new(
                    url.clone(),
                    self.next_script_position.take(),
                    self.header_referrer_policy,
                ));
                if let Some(window) = &window {
                    window.set_nursery(frames::early::Nursery {
                        services: frames::early::Services {
                            fetcher: self.net.fetcher.clone(),
                            net: crate::net::ScriptNet {
                                limits: self.engine_config.script_limits,
                                ..self.net.script_net()
                            },
                            storage: host.storage.clone(),
                            outer_origins: self.outer_origins.clone(),
                            environment: self.environment,
                        },
                        sandbox: frames::Sandbox::default(),
                        origin: origin.clone(),
                        origin_url: url.clone(),
                        referrer_url: url.clone(),
                        fallback_base: url.clone(),
                        policy: host.policy_so_far(),
                        referrer_policy: self.header_referrer_policy,
                        chain: vec![frames::without_fragment(&url)],
                        origins: vec![origin.clone()],
                    });
                }
                // The scripts and sheets that the source names are requested before the parser
                // gets to them.
                let early_sheets = early_sheets.take().flatten();
                if let Some(scan) = preload::Scan::new(&html, &header_csp, early_sheets.is_some()) {
                    let mut sheets = self.parse_sheets(
                        host,
                        &url,
                        encoding,
                        self.header_referrer_policy,
                        &scan,
                        early_sheets,
                    );
                    let blobs = host.fetch.as_ref().map(|f| f.blob_store());
                    sheets.cache.blobs = blobs.map(|b| (b, origin.clone()));
                    if matches!(sheets.mode, stylesheets::FetchMode::Async) {
                        let images = self.preload_images(&url, &scan, &sheets);
                        sheets.images = Some((images, self.net.image_rx.clone()));
                    }
                    let sheets = Rc::new(RefCell::new(sheets));
                    host.parse_sheets = Some(sheets.clone());
                    parse_sheets = Some(sheets);
                }
                // Scripts that read geometry while parsing get the partial document's layout.
                host.set_parse_layout(Box::new(cssom::ParseHost::new(
                    self.fonts.clone(),
                    self.viewport,
                    self.environment,
                    header_csp.clone(),
                    host.initial_scroll.clone(),
                    parse_sheets.clone(),
                    parse_styles.clone(),
                )));
                if may_pause {
                    host.pausing = script_parse::Pausing::Content;
                    if let Some(loader) = &mut host.loader {
                        loader.wakes = true;
                    }
                }
                let mut parsed = host.parse(&html);
                let later = self.subresource_mode == LoadMode::Deferred;
                let paused = host.parse_paused();
                host.guarded(&mut parsed.document, |host, doc| match later {
                    true if paused => host.end_parse_layout(),
                    true => host.finish_later(doc),
                    false => host.finish(doc),
                });
                host.parse_sheets = None;
                parsed
            }
            None => net::parse_source(&html, xml, &url),
        };
        let script_events = script.as_ref().map(|h| h.take_events()).unwrap_or_default();
        let mut document = parsed.document;
        document.set_charset(encoding.name());
        details::ensure_exclusivity(&mut document);
        let mut csp = csp::document_csp(&document, header_csp);
        if let Some(host) = &script {
            csp.retain_constraints(&host.observed_csp);
        }
        let csp = Arc::new(csp);
        csp::apply_to_document(&csp, &mut document);
        let reports = script
            .as_ref()
            .map(|s| s.reports.clone())
            .unwrap_or_default();
        if script.is_some() && (!csp.is_empty() || csp.monitors_resources()) {
            for n in document.descendants(document.root()) {
                reports.style(&csp, &document, n, false);
                reports.style(&csp, &document, n, true);
            }
        }
        let style_reports = (script.is_some()
            && (csp.monitors_resources()
                || !csp.allows_inline(lode_net::InlineStyle::Attribute)
                || !csp.allows_inline(lode_net::InlineStyle::Element {
                    nonce: None,
                    hashes: &[],
                })))
        .then(|| reports.clone());
        // With scripts a `<meta>` can come later: the CSP the policy checks is then swapped.
        // The sheets requested while parsing serve the page when it is under the policy that
        // they were requested under.
        let early = parse_sheets
            .and_then(|s| Rc::try_unwrap(s).ok())
            .map(RefCell::into_inner)
            .filter(|s| *s.csp == *csp);
        let (early, (policy, live_csp)) = match early {
            Some(s) => (Some((s.cache, (s.images, s.fonts))), (s.policy, s.live_csp)),
            None => (
                None,
                csp::wrap_reporting(&csp, self.net.policy.clone(), reports, script.is_some()),
            ),
        };
        let (early, ahead) = early.unzip();
        let (early_images, early_fonts) = ahead.unzip();
        // The parser built the tree without a log; from here on every change is recorded.
        document.enable_mutation_log();
        // A script that read layout while parsing turned the log on early: its styles are brought
        // up to date below, and without them all are computed.
        let batch = document.take_mutations();
        let mut parse_styles: Option<cssom::ParseStyles> = parse_styles.take();
        if let Some(early) = &mut parse_styles {
            early.changed(&document, &batch);
        }
        let base = base_url::document_base(&document, &url);
        let referrer_policy =
            referrer::document_policy(&document, std::mem::take(&mut self.header_referrer_policy));
        let started = Instant::now();
        let mut sheet_net = self.net.sheet_net();
        sheet_net.policy = policy.clone();
        let mut sheet_cache = match early {
            Some(mut cache) => {
                cache.set_net(sheet_net);
                cache.receive_early();
                cache
            }
            None => stylesheets::SheetCache::new(&url, Some(sheet_net)),
        };
        sheet_cache.encoding = encoding;
        // `blob:` sheets resolve in the store of the document's script context, like images.
        sheet_cache.blobs = script
            .as_ref()
            .and_then(|h| h.fetch.as_ref())
            .map(|f| (f.blob_store(), origin.clone()));
        if script.is_some() {
            sheet_cache.events.enable();
        }
        let sheet_mode = self.sheet_fetch_mode();
        let loaded = stylesheets::author_sheets(
            &document,
            &stylesheets::SheetServices {
                document_url: &url,
                top_level_url: None,
                base_url: &base,
                allow_file: self.engine_config.allow_file_urls,
                fetcher: self.net.fetcher.as_ref(),
                policy: policy.as_ref(),
                referrer_policy,
                csp: &csp,
                document_encoding: encoding,
            },
            &mut sheet_cache,
            sheet_mode,
        );
        let author = loaded.sheets;
        // The document's `:target` is the element the URL fragment names, set before the first
        // styles are computed (and only when a sheet styles `:target` or `:target-within`).
        let target_rules = author.iter().any(|s| s.uses_target_state());
        if target_rules {
            let target = url
                .fragment()
                .filter(|f| !f.is_empty())
                .and_then(|f| crate::fragment::indicated_element(&document, f));
            if document.set_target(target) {
                // The first styles include the target: the state change needs no restyle.
                let batch = document.take_mutations();
                if let Some(early) = &mut parse_styles {
                    early.changed(&document, &batch);
                }
            }
        }
        let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(author.iter());
        let mut image_net = self.net.image_net();
        image_net.policy = policy.clone();
        // `blob:` images resolve in the store of the document's script context (none without
        // scripting: nothing can create a `blob:` URL then).
        image_net.blobs = script
            .as_ref()
            .and_then(|h| h.fetch.as_ref())
            .map(|f| (f.blob_store(), origin.clone()));
        let seed = self.image_seed.take();
        let mut images = match early_images.flatten() {
            Some((mut images, _)) if seed.is_none() => {
                while let Some(image) = self.net.try_recv_image() {
                    images.apply(image);
                }
                images.adopt(&document, &base, image_net, referrer_policy);
                images
            }
            _ => images::load_with_policy(
                &document,
                &url,
                &base,
                self.engine_config.allow_file_urls,
                (self.viewport.style_viewport(), self.environment),
                (Some(image_net), referrer_policy),
                seed,
            ),
        };
        images.svg_sheets(&author);
        let image_doc = images.seeded.then(|| {
            document
                .descendants(document.root())
                .find(|&n| document.element(n).is_some_and(|e| e.name == "img"))
        });
        let mut font_net = self.net.font_net();
        font_net.policy = policy.clone();
        // `blob:` fonts resolve in the document's own store, like its images.
        font_net.blobs = script
            .as_ref()
            .and_then(|h| h.fetch.as_ref())
            .map(|f| (f.blob_store(), origin.clone()));
        let mut fonts = fonts::PageFonts::new(
            &self.fonts,
            &url,
            self.engine_config.allow_file_urls,
            (Some(font_net), referrer_policy),
        );
        fonts.connect(script.as_ref().map(|h| h.fonts.clone()));
        fonts.preloads = early_fonts.unwrap_or_default();
        // A new document starts with an empty cache: nothing is kept across a rebuild.
        let mut layout_cache = lode_layout::LayoutCache::with_block_reuse();
        let mut parse_transitions = lode_css::Transitions::new();
        let mut reused_styles = false;
        let early = parse_styles.and_then(|early| {
            let inline_styles = csp.allows_inline(lode_net::InlineStyle::Attribute);
            let (styles, transitions) = early.update(
                &document,
                &sheets,
                self.viewport,
                &fonts.ctx,
                &self.environment,
                inline_styles,
            );
            parse_transitions = transitions;
            let styles = styles?;
            reused_styles = true;
            let (layout, _) = lode_layout::layout_with_images(
                &document,
                &styles,
                &fonts.ctx,
                self.viewport.css_size(),
                Some(&layout_cache),
                &images.by_node,
            );
            container_sizes_hold(&document, &styles, &layout, ScrollView::none())
                .then_some((styles, layout))
        });
        let (mut styles, mut layout) = early.unwrap_or_else(|| {
            let (styles, layout, _, _) = style_and_layout_animated(
                &document,
                &sheets,
                &fonts.ctx,
                self.viewport.style_viewport(),
                self.environment,
                self.viewport.css_size(),
                None,
                (&layout_cache, &images.by_node),
                ScrollView::none(),
                Anim::Fixed(parse_transitions.overrides()),
            );
            (styles, layout)
        });
        // Web fonts of the families the text uses: `data:` and `file:` faces are there for the
        // first layout, `http(s)` ones arrive later (see [`fonts`]).
        if fonts.update(&sheets, self.viewport.style_viewport(), &self.environment) {
            layout_cache = lode_layout::LayoutCache::with_block_reuse();
            let (s, l, _, _) = style_and_layout_animated(
                &document,
                &sheets,
                &fonts.ctx,
                self.viewport.style_viewport(),
                self.environment,
                self.viewport.css_size(),
                None,
                (&layout_cache, &images.by_node),
                ScrollView::none(),
                Anim::Fixed(parse_transitions.overrides()),
            );
            (styles, layout) = (s, l);
        }
        images.touch_inline();
        images::load_backgrounds(&mut images, &document, &layout);
        let shapes = images::load_shapes(&mut images, &layout);
        if shapes || images::take_content(&mut images, &layout) {
            layout = lode_layout::layout_with_images(
                &document,
                &styles,
                &fonts.ctx,
                self.viewport.css_size(),
                Some(&layout_cache),
                &images.by_node,
            )
            .0;
        }
        // `sizes="auto"` images take their source size from the laid-out width (HTML §4.8.4.3.11).
        for _ in 0..images::MAX_AUTO_SIZES_LAYOUTS {
            if !images.update_auto_sizes(&document, &layout) {
                break;
            }
            layout = lode_layout::layout_with_images(
                &document,
                &styles,
                &fonts.ctx,
                self.viewport.css_size(),
                Some(&layout_cache),
                &images.by_node,
            )
            .0;
        }
        let css_errors = author.iter().map(|s| s.diagnostics().len()).sum();
        let has_viewport_effects = lode_layout::has_viewport_effects(&layout);
        let pointer_rules = author.iter().any(|s| s.uses_pointer_state());
        let html_errors = parsed.errors.len();
        let title = document.title();
        let frame_env = frames::FrameEnv {
            outer_origins: self.outer_origins.clone(),
            outer_referrer: self.outer_referrer.clone(),
            fetcher: self.net.fetcher.clone(),
            policy: self.net.policy.clone(),
            image_net: self.net.image_net(),
            font_net: self.net.font_net(),
            sheet_net: self.net.sheet_net(),
            allow_file: self.engine_config.allow_file_urls,
            max_document_bytes: self.engine_config.max_document_bytes,
            dpr: self.viewport.scale_factor,
            environment: self.environment,
            // `http(s)` frames are fetched on the pool when the embedder pumps; see `frames`.
            net: (self.subresource_mode == LoadMode::Deferred && self.net.fetcher.is_some())
                .then(|| self.net.frame_net()),
            show_scrollbars: self.engine_config.show_scrollbars,
            script: (self.engine_config.scripting && !xml).then(|| crate::net::ScriptNet {
                limits: self.engine_config.script_limits,
                ..self.net.script_net()
            }),
            windows: window.as_ref().map(|_| self.windows.clone()),
            storage: (script.as_ref()).and_then(|host| host.storage.clone()),
        };
        let mut page = Page {
            url,
            referrer_policy,
            parsing: script.as_ref().is_some_and(|s| s.parse_paused()),
            base,
            html,
            encoding,
            document,
            author,
            styles,
            layout,
            boxes: boxes::Boxes::default(),
            near_seen: None,
            images,
            fonts,
            sheet_cache,
            sheet_stats: loaded.stats,
            render_block: None,
            presented: false,
            new_links: false,
            new_sheets: false,
            layout_waits: false,
            nav: None,
            blocked_at_build: Vec::new(),
            started_at_build: false,
            layout_cache,
            transitions: parse_transitions,
            animations: animations::ImageAnimations::default(),
            anim_now: None,
            display_list: Arc::new(lode_paint::DisplayList {
                background: lode_css::Color::WHITE,
                items: Vec::new(),
            }),
            display_index: lode_paint::DisplayIndex::default(),
            hit_map: lode_paint::HitMap::default(),
            has_viewport_effects,
            sticky_on_raster: false,
            painted_x: 0.0,
            sticky_shifts: Default::default(),
            region_spaces: Default::default(),
            wheel_blockers: Default::default(),
            scroll_layers: Default::default(),
            scrollers: Default::default(),
            snaps: Default::default(),
            smooth: Default::default(),
            offsets: Default::default(),
            scroll_dirs: Default::default(),
            pointer_rules,
            target_rules,
            paint_stale: false,
            repainted: None,
            frames_changed: false,
            painted: None,
            frames_lent: false,
            frames_missed: false,
            unseen: Default::default(),
            moves: 0,
            held_sheets: Vec::new(),
            dirty: DirtySet::default(),
            title,
            origin,
            selection: None,
            browsing: None,
            selection_marked: false,
            custom_marked: false,
            find: None,
            find_local: None,
            text_fragments: Default::default(),
            find_marked: false,
            field_marked: None,
            hover_option: None,
            hover_option_marked: None,
            reveal: None,
            vertical_goal: None,
            scroll_x: 0.,
            bar_env: scrollbar::BarEnv {
                on: self.engine_config.show_scrollbars,
                viewport: {
                    let s = self.viewport.css_size();
                    (s.width, s.height)
                },
            },
            bars: Vec::new(),
            bar_items: 0,
            frames: Default::default(),
            frame_boxes: Default::default(),
            scroll_order: Vec::new(),
            accepts_refresh: false,
            refresh: None,
            favicon: None,
            theme_color: None,
            in_force: csp::InForce::new(Arc::clone(&csp), live_csp),
            csp,
            style_reports,
            policy,
            subframes: frames::FrameSet::default(),
            frame_counts: frames::RestyleCounts::default(),
            blobs: script
                .as_ref()
                .and_then(|h| h.fetch.as_ref())
                .map(|f| f.blob_store()),
            focused_frame: None,
            user_frame_focus: None,
            activated: false,
            held_keys: Vec::new(),
            text_suppressed: false,
            composition: None,
            autofocused: false,
            window,
            frames_reported: Default::default(),
            frames_blocked: Vec::new(),
            frame_env,
            editor_keep: std::collections::VecDeque::new(),
            image_doc: image_doc.flatten(),
            script,
            script_events,
        };
        if let Some(host) = &page.script {
            page.scroll_x = host.initial_scroll.borrow().x;
            page.smooth = std::mem::take(&mut host.initial_scroll.borrow_mut().smooth);
            page.offsets = std::mem::take(&mut host.initial_scroll.borrow_mut().offsets);
        }
        page.blocked_at_build = loaded.newly_blocked;
        // The styles from the partial document have been looked at only for what the script
        // asked; every element with motion is examined once more for the page.
        if reused_styles {
            page.styles.note_all_restyled();
        }
        // The first styles: what later style changes transition from, and the transitions of
        // the elements with a starting style.
        page.started_at_build = transitions::first_styles(&mut page);
        let _ = page.refresh_scroll(0.0);
        let size = self.viewport.css_size();
        page.refresh_scroll_animations(0.0, size);
        if page.sheet_cache.pending_applied() > 0 {
            page.render_block = Some(started + stylesheets::BLOCKING_TIMEOUT);
        }
        page.rebuild_paint(0.0);
        self.counters.restyles += 1;
        self.counters.relayouts += 1;
        self.counters.display_list_builds += 1;
        (page, html_errors, css_errors)
    }

    /// The one coalesced rendering update: turns the document's mutation log into dirty bits and,
    /// if anything that renders changed, restyles (only if a style bit is set), lays out and
    /// rebuilds the display list, once however many mutations arrived. Does nothing at all when
    /// nothing changed. `notify` queues `FrameInvalidated` (not wanted when the caller renders
    /// right after).
    ///
    /// A flush can restyle incrementally, patch paint or reuse exact text blocks.
    /// The layout cache verifies inputs independently of the mutation log (see
    /// [`lode_layout::LayoutCache`]).
    /// Frees the detached nodes nothing keeps (`Document::collect_keeping`), at the end of a
    /// rendering update: the dirty set is empty, the layout matches the tree and no pass runs.
    /// The engine keeps what it holds an id of across updates: the pointer's targets, the
    /// selection and find matches, the image document's `<img>`, the form field marked for its
    /// selection highlight and the control to reveal, and the nodes the `DomEditor` created or
    /// detached last. The document itself keeps the hover, active and focused elements. State
    /// that is only advisory (scroll offsets, styles) is dropped for freed nodes.
    fn collect_garbage(&mut self) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut keep: Vec<lode_dom::NodeId> = page.editor_keep.iter().copied().collect();
        let p = &self.pointer;
        keep.extend(
            [
                p.hover,
                p.active,
                p.press.and_then(|(_, n)| n),
                p.control_press,
                p.details_press,
                p.image_press,
                p.range_drag,
                p.field_drag
                    .as_ref()
                    .filter(|d| d.path.is_empty())
                    .map(|d| d.node),
                p.bar_drag.as_ref().and_then(|d| d.owner()),
                page.image_doc,
                page.field_marked,
                page.reveal,
            ]
            .into_iter()
            .flatten(),
        );
        // A frame bar drag names its outermost `<iframe>` of the page's document; the frames
        // below it are held by the frames themselves. A frame field drag holds its iframes too.
        if let Some(d) = &p.bar_drag {
            keep.extend(d.path().first().copied());
        }
        if let Some(d) = &p.field_drag {
            keep.extend(d.path.first().copied());
        }
        if let Some(s) = &page.selection {
            keep.extend([s.anchor.node, s.focus.node]);
        }
        keep.extend(text_fragment::nodes(&page.text_fragments));
        if let Some(f) = &page.find_local {
            keep.extend(f.nodes());
        }
        let freed = page.document.collect_keeping(&keep);
        if freed > 0 {
            let doc = &page.document;
            page.styles.forget_dead(doc);
            page.transitions.forget_dead(doc);
            page.offsets.retain(|id, _| doc.contains(*id));
        }
    }

    fn flush_rendering(&mut self, notify: bool) {
        if let Some(page) = self.page.as_mut()
            && let Some(n) = page.document.take_invalid()
            && page.document.contains(n)
        {
            self.events.push_back(ViewEvent::ValidationMessage {
                node: NodeHandle::of(n),
                message: page.document.validation_message(n),
            });
        }
        self.flush_rendering_inner(notify);
        // Images the update looked up may have been blocked by the resource policy.
        self.queue_blocked_images();
    }

    /// The rendering update before a frame is taken. Style sheets that the parser of a shown page
    /// waits for hold back what came with them.
    fn flush_for_frame(&mut self) {
        if !(self.page.as_ref()).is_some_and(|p| p.presented && p.render_block.is_some()) {
            self.flush_rendering(false);
        }
    }

    fn flush_rendering_inner(&mut self, notify: bool) {
        if self.page.is_none() {
            return;
        }
        let mut env = self.take_flush_env();
        if let Some(page) = self.page.as_mut() {
            flush_page(page, &mut env, notify);
        }
        self.put_flush_env(env);
    }

    /// Until when the rendering update of a pump at `now` waits, if it does: a page that is not
    /// painted yet waits for its stylesheets, and a painted one for its next frame (see
    /// [`EngineConfig::frame_pacing`]).
    fn update_waits(&self, now: Instant) -> Option<Instant> {
        let page = self.page.as_ref()?;
        if page.new_links {
            // Their sheets are requested first.
            return Some(now);
        }
        if let Some(deadline) = page.render_block {
            return (page.sheet_cache.pending_applied() > 0 && now < deadline).then_some(deadline);
        }
        if !self.engine_config.frame_pacing {
            return None;
        }
        let (start, end) = self.last_update?;
        let frame = start + script_loop::FRAME_INTERVAL;
        // An animation that runs keeps its frames as close as they can be.
        let rest = match self.transitions_run(now) {
            true => Duration::ZERO,
            false => {
                // While the page loads, what comes in would keep it updating half of the time,
                // and the scripts that make the content wait for that.
                let loads = self.load_finished_waiting.is_some();
                ((end - start) * if loads { 3 } else { 1 }).min(MAX_UPDATE_REST)
            }
        };
        Some(frame.max(end + rest)).filter(|&due| now < due)
    }

    /// The part of the view a rendering update needs besides the page (see [`FlushEnv`]); the
    /// view's queued events move into it and come back with [`View::put_flush_env`].
    fn take_flush_env(&mut self) -> FlushEnv {
        FlushEnv {
            viewport: self.viewport,
            environment: self.environment,
            scroll_y: self.scroll_y,
            subresource_mode: self.subresource_mode,
            allow_file: self.engine_config.allow_file_urls,
            fetcher: self.net.fetcher.clone(),
            hover: self.pointer.hover,
            active: self.pointer.active,
            counters: self.counters,
            events: std::mem::take(&mut self.events),
            shown_favicon: self.shown_favicon.clone(),
            shown_theme_color: self.shown_theme_color,
            frame_wanted: false,
            anim_now: self.anim_now,
            updating: self.updating,
            for_script: false,
            styles_only: false,
            styles_of: None,
        }
    }

    /// Takes back what a rendering update changed besides the page (see [`FlushEnv`]).
    fn put_flush_env(&mut self, env: FlushEnv) {
        self.scroll_y = env.scroll_y;
        self.counters = env.counters;
        self.shown_favicon = env.shown_favicon;
        self.shown_theme_color = env.shown_theme_color;
        self.frame_wanted |= env.frame_wanted;
        self.updating = env.updating;
        // The events the view had (they went into the environment) come first.
        self.events.extend(env.events);
    }
}

/// What a rendering update reads and writes besides the [`Page`]: the part of the [`View`] the
/// flush needs (`flush_page`), so that the view's own update and a script's forced flush (see the
/// `cssom` module) run the same code. Owned, so that a script run can hold it for its duration.
/// Events and the frame request the update produces are collected here and handed back with
/// [`View::put_flush_env`] (or, for a script run, after the run).
pub(crate) struct FlushEnv {
    pub(crate) viewport: ViewConfig,
    /// The CSS environment variables (`env()`) of the view.
    pub(crate) environment: lode_css::Environment,
    pub(crate) scroll_y: f32,
    subresource_mode: LoadMode,
    allow_file: bool,
    fetcher: Option<Arc<dyn Fetcher>>,
    hover: Option<lode_dom::NodeId>,
    active: Option<lode_dom::NodeId>,
    pub(crate) counters: DebugCounters,
    pub(crate) events: VecDeque<ViewEvent>,
    shown_favicon: Option<Url>,
    shown_theme_color: Option<Color>,
    pub(crate) frame_wanted: bool,
    /// See [`View::anim_now`].
    anim_now: Option<Instant>,
    updating: Option<Update>,
    /// A script that asks for layout: it needs no display list, which is made when the page is
    /// painted, once for all that the scripts asked.
    pub(crate) for_script: bool,
    /// Only the styles have to be up to date: a layout that they ask for waits, as a dirty bit,
    /// for what needs it.
    pub(crate) styles_only: bool,
    /// With `styles_only`: the element whose styles are asked for, if only one is.
    pub(crate) styles_of: Option<lode_dom::NodeId>,
}

/// The rendering update of a [`View::pump`], while it runs.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Update {
    Now,
    /// Only take in what changed and start the loads it asks for: the update waits.
    Collect,
    /// There was something to update, and it waits.
    Deferred,
}

/// Most time that is left to other work after a slow rendering update.
const MAX_UPDATE_REST: Duration = Duration::from_millis(50);

impl FlushEnv {
    /// [`View::invalidate_frame`] for the page being updated.
    pub(crate) fn invalidate_frame(&mut self, page: &Page) {
        // The first paint waits for the stylesheets pending at the build: nothing to show yet.
        if page.unpainted() {
            return;
        }
        self.frame_wanted = true;
        self.events.push_back(ViewEvent::FrameInvalidated);
    }

    /// [`View::queue_blocked`].
    fn queue_blocked(&mut self, nav: NavigationId, urls: Vec<Url>) {
        for url in urls {
            self.events.push_back(ViewEvent::ResourceBlocked {
                nav,
                url,
                destination: Destination::Style,
            });
        }
    }

    /// [`View::clamp_scroll`].
    fn clamp_scroll(&mut self, page: &Page) {
        let max =
            lode_layout::scroll_range(page.layout.document_height, self.viewport.css_size().height);
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }
}

/// The one coalesced rendering update on `page` (see [`View::flush_rendering`] for the contract):
/// run by the view and, through the page lease, by a script that reads geometry.
///
/// The transitions that the update's style changes start or cancel are decided after the restyle
/// and before the layout (see [`transitions::settle`]): one restyle pass for their elements, one
/// layout, one `FrameInvalidated`.
fn flush_page(page: &mut Page, env: &mut FlushEnv, notify: bool) {
    if !env.for_script
        && let (Some(script), Some(window), Some(tree)) =
            (&mut page.script, &page.window, &page.frame_env.windows)
    {
        page.paint_stale |= script.write_frames(window.id(), tree);
    }
    // A script read sees the animations' effect values at the document timeline's current time
    // (the frame's time within a task), before any styles are computed from them.
    if env.for_script {
        transitions::sample_at(page, env.anim_now);
    }
    // Scroll-driven animations can change the styles, which can change layout and with it the
    // scroll ranges: run a few style/layout passes until the animated values settle.
    for _ in 0..4 {
        flush_page_once(page, env);
        if (page.dirty.is_clean() && !page.new_sheets)
            || env.updating == Some(Update::Deferred)
            || (env.styles_only && page.styles_hold(env.styles_of))
        {
            break;
        }
    }
    if !page.needs_paint() || env.for_script {
        return;
    }
    if env.updating.is_some_and(|u| u != Update::Now) {
        env.updating = Some(Update::Deferred);
        return;
    }
    page.refresh_paint(env.scroll_y);
    env.counters.display_list_builds += 1;
    if notify {
        env.invalidate_frame(page);
    }
}

/// Takes the document's mutations into the page without restyling or laying out: the dirty bits
/// of the next rendering update, the base URL, the images the page shows, its title and icon.
/// All that a script reads about an image's loading, whatever the styles are.
fn take_in_changes(page: &mut Page, env: &mut FlushEnv) {
    // A `<meta>` policy a script inserted applies to the loads this update starts (cached: a
    // compare when the tree did not change).
    page.csp_in_force();
    if !page.document.has_pending_mutations() && page.images.lost_detached_image(&page.document) {
        page.images.sync(&page.document);
    }
    if page.document.has_pending_mutations() {
        let batch = page.document.take_mutations();
        page.read_referrer_policy();
        if let Some(reports) = &page.style_reports {
            reports.changed_styles(&page.csp, &page.document, &batch);
        }
        page.dirty.absorb(&page.document, &page.styles, &batch);
        transitions::note_inserted(page, &batch);
        // A `<base>` that changed re-resolves images, sheets (dirtied with the `<base>`
        // mutation itself) and links.
        let mut base_changed = false;
        if base_url::affects(&batch) {
            let base = base_url::document_base(&page.document, &page.url);
            if base != page.base {
                page.images.set_base(&base);
                page.base = base;
                base_changed = true;
            }
        }
        // An inserted or removed subtree or a changed `src` may change which images the
        // page shows; the layout that follows is already requested by the dirty bits.
        if base_changed
            || images::affects(&page.document, &batch)
            || page.images.lost_detached_image(&page.document)
        {
            page.images.sync(&page.document);
        }
        if let Some((change, svgs)) = images::affects_svg(&page.document, &batch) {
            page.images.touch_inline_in(svgs);
            match change {
                images::SvgChange::Paint => page.dirty.redraw(),
                images::SvgChange::Layout => page.dirty.relayout(&page.document),
            }
        }
        let title = page.document.title();
        if title != page.title {
            page.title = title.clone();
            env.events.push_back(ViewEvent::TitleChanged { title });
        }
        if page.accepts_refresh && refresh::affects(&batch) {
            page.refresh = refresh::discover(&page.document, &page.url, &page.base, None);
            page.accepts_refresh = page.refresh.is_none();
        }
        if favicon::affects(&batch) {
            let icon = pick_favicon(page);
            if icon != page.favicon {
                page.favicon = icon.clone();
                env.shown_favicon = icon.clone();
                if let Some(nav) = page.nav {
                    env.events
                        .push_back(ViewEvent::FaviconChanged { nav, url: icon });
                }
            }
        }
        if theme_color::affects(&batch) {
            let color = theme_color::pick(
                &page.document,
                env.viewport.style_viewport(),
                &env.environment,
            );
            if color != page.theme_color {
                page.theme_color = color;
                env.shown_theme_color = color;
                if let Some(nav) = page.nav {
                    env.events
                        .push_back(ViewEvent::ThemeColorChanged { nav, color });
                }
            }
        }
    }
}

/// So many changed elements are looked at to tell whether one is in a query container.
const MAX_CHANGES_APART: usize = 4096;

/// One pass of [`flush_page`]: brings styles and layout up to date and marks the paint stale if
/// that changed what is shown.
fn flush_page_once(page: &mut Page, env: &mut FlushEnv) {
    let waits = matches!(env.updating, Some(Update::Collect | Update::Deferred));
    take_in_changes(page, env);
    if page.dirty.is_clean() && !page.new_sheets {
        return;
    }
    if env.styles_only && page.styles_hold(env.styles_of) {
        return;
    }
    page.layout_waits = false;
    let boxes_before = std::mem::take(&mut page.boxes);
    page.layout_cache.forget_nodes(&page.dirty.take_text());
    let mut blocked = Vec::new();
    let sheets_dirty = page.dirty.sheets_dirty();
    if sheets_dirty {
        let sheet_mode = match env.subresource_mode {
            LoadMode::Immediate => stylesheets::FetchMode::Inline(stylesheets::BLOCKING_TIMEOUT),
            LoadMode::Deferred => stylesheets::FetchMode::Async,
        };
        let loaded = stylesheets::author_sheets(
            &page.document,
            &stylesheets::SheetServices {
                document_url: &page.url,
                top_level_url: None,
                base_url: &page.base,
                allow_file: env.allow_file,
                fetcher: env.fetcher.as_ref(),
                policy: page.policy.as_ref(),
                referrer_policy: page.referrer_policy,
                csp: &page.csp,
                document_encoding: page.encoding,
            },
            &mut page.sheet_cache,
            sheet_mode,
        );
        // The same after a `<link rel=preload>`, or with a sheet that has not arrived.
        page.new_sheets |= page.author.len() != loaded.sheets.len()
            || !page.author.iter().zip(&loaded.sheets).all(|(a, b)| a.is(b));
        page.dirty.sheets_collected();
        page.author = loaded.sheets;
        page.images.svg_sheets(&page.author);
        page.sheet_stats = loaded.stats;
        blocked = loaded.newly_blocked;
        let rules = page.author.iter().any(|s| s.uses_pointer_state());
        if rules != page.pointer_rules {
            // The sheets started (or stopped) using `:hover` / `:active`: store the
            // pointer's position in the document (or forget it) and take that change in too.
            page.pointer_rules = rules;
            let (hover, active) = if rules {
                (env.hover, env.active)
            } else {
                (None, None)
            };
            page.document.set_hover(hover);
            page.document.set_active(active);
            let batch = page.document.take_mutations();
            page.dirty.absorb(&page.document, &page.styles, &batch);
            transitions::note_inserted(page, &batch);
        }
        let target_rules = page.author.iter().any(|s| s.uses_target_state());
        if target_rules != page.target_rules {
            // The sheets started (or stopped) styling `:target`: set the document's target from
            // the URL fragment (or forget it) and take that change in too.
            page.target_rules = target_rules;
            let target = if target_rules {
                page.url
                    .fragment()
                    .filter(|f| !f.is_empty())
                    .and_then(|f| crate::fragment::indicated_element(&page.document, f))
            } else {
                None
            };
            if page.document.set_target(target) {
                let batch = page.document.take_mutations();
                page.dirty.absorb(&page.document, &page.styles, &batch);
                transitions::note_inserted(page, &batch);
            }
        }
    }
    if let (Some(nav), false) = (page.nav, blocked.is_empty()) {
        env.queue_blocked(nav, blocked);
    }
    if page.dirty.is_clean() && !page.new_sheets {
        return;
    }
    if waits {
        env.updating = Some(Update::Deferred);
        return;
    }
    let new_sheets = std::mem::take(&mut page.new_sheets);
    // A sheet that arrives while the first paint still waits for the sheets pending at the
    // build is part of the document's first styles (CSS Transitions 2 §3.3): no element has
    // a before-change style, so the transition records of the build are dropped and its
    // styles are not kept as the before-change styles of the new ones.
    let first_style = new_sheets && page.unpainted();
    let restyle = page.dirty.needs_restyle() || new_sheets;
    // The styles that are there can be kept where the sheet changes nothing: they only have to
    // count as the first, without what was animated. Starting styles are worked out for elements
    // that have no style yet.
    let kept_first = first_style && !page.author.iter().any(|s| s.has_starting_styles());
    if kept_first {
        let animated: Vec<_> = page.transitions.overrides().elements().collect();
        page.transitions.clear_for_first_style();
        for n in animated {
            page.dirty.restyle_element(&page.document, n);
        }
    }
    let everything = page.dirty.restyle_everything() || (first_style && !kept_first);
    // New sheets can bring faces and keyframes besides the styles.
    let layout_needed = page.dirty.needs_layout() || new_sheets;
    let roots = page.dirty.take_roots();
    let arrived = page.dirty.take_images();
    let drawn = page.dirty.take_canvases();
    let redraw = page.dirty.needs_redraw();
    page.paint_stale |= page.dirty.needs_new_paint();
    page.dirty.clear();
    let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(page.author.iter());
    // Restyle only what the mutations can have changed, when the styles allow it (see
    // `lode_css::restyle`); `None` means the whole document is restyled below.
    let mut outcome = if everything {
        None
    } else if roots.is_empty() && !new_sheets {
        // Only a layout, for example for an image that arrived: with container queries it must
        // leave the containers their sizes, which is checked below.
        (!restyle && (!layout_needed || page.styles.container_sizes().is_some()))
            .then(lode_css::RestyleOutcome::default)
    } else {
        lode_css::restyle_animated_with_environment(
            &page.document,
            &sheets,
            env.viewport.style_viewport(),
            &mut page.styles,
            &roots,
            &fonts::FontUnits::new(&page.fonts.ctx),
            page.transitions.overrides(),
            &env.environment,
        )
    };
    // With container queries the styles are only final when their layout gives the containers
    // the sizes they were computed with. If not, what reads the sizes is restyled, and everything
    // is below when they do not come to rest. The transitions are decided on the final styles.
    let anchors = scroll_anchor::capture(page, env.scroll_y);
    let mut laid_out = false;
    // Not for the styles of an element that no container is around, while nothing changed in one:
    // what the layout then finds is a change of its own.
    let apart = env.styles_only
        && outcome.as_ref().is_some_and(|o| {
            o.changes.len() <= MAX_CHANGES_APART
                && env.styles_of.is_some_and(|n| page.outside_containers(n))
                && o.changes.iter().all(|c| page.boxes_outside_containers(c.0))
        });
    if let Some(o) = &mut outcome
        && !apart
        && page.styles.container_sizes().is_some()
        && (layout_needed || o.kind >= lode_css::ChangeKind::Layout)
    {
        laid_out = true;
        let inputs = transitions::RestyleInputs {
            doc: &page.document,
            sheets: &sheets,
            viewport: env.viewport.style_viewport(),
            fonts: &fonts::FontUnits::new(&page.fonts.ctx),
            environment: env.environment,
        };
        let holds = settle_container_sizes(
            &inputs,
            page.transitions.overrides(),
            ScrollView {
                scroll_x: page.scroll_x,
                scroll_y: env.scroll_y,
                offsets: Some(&page.offsets),
                snaps: Some(&page.snaps),
                dirs: Some(&page.scroll_dirs),
            },
            (&mut page.styles, &mut page.layout, o),
            |styles| {
                layout_kept_styles(
                    (&page.document, styles, &page.fonts.ctx),
                    (&page.layout_cache, &page.images.by_node),
                    env,
                )
            },
        );
        if !holds {
            outcome = None;
        }
    }
    if first_style && outcome.is_some() {
        page.styles.count_as_first();
    }
    // The transitions of the style changes are decided before the layout, and the elements
    // whose animated values changed are restyled now: the update lays out once.
    if let Some(o) = &mut outcome {
        let inputs = transitions::RestyleInputs {
            doc: &page.document,
            sheets: &sheets,
            viewport: env.viewport.style_viewport(),
            fonts: &fonts::FontUnits::new(&page.fonts.ctx),
            environment: env.environment,
        };
        match transitions::settle(
            &inputs,
            &mut page.styles,
            &mut page.transitions,
            env.anim_now,
        ) {
            transitions::Settled::Unchanged => {}
            transitions::Settled::Restyled(t) => {
                laid_out &= t.kind == lode_css::ChangeKind::None;
                o.add(t);
            }
            // The full restyle below applies the new animated values.
            transitions::Settled::RestyleAll => outcome = None,
        }
    }
    // Whether the whole document is restyled (and laid out) or only laid out again.
    let mut full = match &outcome {
        // An incremental restyle that gave up asks for a full one, also for text edits alone
        // (the text below `dir=auto` sets its direction). A document that starts using container
        // queries is never only laid out.
        None => {
            restyle || !roots.is_empty() || lode_css::needs_container_pass(&page.document, &sheets)
        }
        Some(_) => false,
    };
    if let Some(o) = &outcome {
        env.counters.incremental_restyles += 1;
        let svgs = images::restyled_svgs(&page.document, &o.changes);
        page.images.touch_inline_in(svgs);
        // The images that arrived, where the layout does not depend on them.
        let shown = (!layout_needed && o.kind < lode_css::ChangeKind::Layout)
            .then(|| match &arrived {
                Some(nodes) => lode_layout::place_images(
                    &mut page.layout,
                    &page.document,
                    &page.styles,
                    &page.images.by_node,
                    nodes,
                )
                .and_then(|shown| {
                    page.paint_stale |=
                        images::load_backgrounds(&mut page.images, &page.document, &page.layout);
                    if images::load_shapes(&mut page.images, &page.layout)
                        || images::take_content(&mut page.images, &page.layout)
                    {
                        return None;
                    }
                    Some(shown)
                }),
                None => Some(Vec::new()),
            })
            .flatten()
            .and_then(|mut shown| {
                let drawn = lode_layout::place_canvases(&mut page.layout, &page.document, &drawn)?;
                shown.extend(drawn);
                Some(shown)
            });
        if let Some(mut boxes) = shown {
            let shown = !boxes.is_empty() || page.paint_stale;
            let repaint = o.kind != lode_css::ChangeKind::None;
            if !repaint && !shown && !redraw {
                // The styles came out as they were: nothing to lay out or paint.
                page.boxes = boxes_before.repainted();
                page.place_new_scroll_animations(env);
                return;
            }
            let size_before = (page.layout.document_width, page.layout.document_height);
            let restyled = if repaint {
                lode_layout::repaint_styles(
                    &mut page.layout,
                    &page.document,
                    &page.styles,
                    &o.painted,
                )
            } else {
                Some(Vec::new())
            };
            if let Some(restyled) = restyled {
                // The canvas background images of the root box are sized to the document
                // (CSS Backgrounds 3 §2.11.2), and painting only the boxes whose styles
                // changed would leave them at the old size.
                if size_before != (page.layout.document_width, page.layout.document_height)
                    && page
                        .layout
                        .root
                        .as_ref()
                        .is_some_and(|b| lode_css::paints_background_image(&b.style))
                {
                    page.paint_stale = true;
                }
                page.boxes = boxes_before.repainted();
                env.counters.paint_only_updates += 1;
                // A field that is to be revealed, and what is found, are looked for again.
                let more = page.reveal.is_some() || page.find.is_some();
                if !scroll::refresh_moved(
                    &page.layout,
                    &restyled,
                    &mut page.scrollers,
                    &mut page.offsets,
                    (&page.snaps, &page.author, more),
                ) {
                    let refreshed = page.refresh_scroll(env.scroll_y);
                    env.scroll_y = refreshed.scroll_y;
                    if refreshed.moved {
                        page.paint_stale = true;
                    }
                }
                boxes.extend(restyled);
                page.boxes_changed(boxes);
                let mut moved = false;
                for (node, which, old) in &o.painted {
                    let new = match which {
                        None => page.styles.get(*node),
                        Some(which) => page.styles.pseudo(*node, *which),
                    };
                    moved |= new.is_none_or(|new| transitions::moves(old, new));
                    page.paint_stale |= !new.is_some_and(|new| lode_paint::same_effects(old, new));
                }
                page.moves += u64::from(shown || redraw || moved);
                if moved {
                    page.scroll_x = page.scroll_x.clamp(0.0, page.max_scroll_x());
                    env.clamp_scroll(page);
                }
                page.place_new_scroll_animations(env);
                return;
            }
        }
        // A restyle may start using a family that has a declared `@font-face`: then the
        // whole document is restyled and laid out with it.
        if (o.kind >= lode_css::ChangeKind::Layout || new_sheets)
            && page
                .fonts
                .update(&sheets, env.viewport.style_viewport(), &env.environment)
        {
            page.layout_cache = lode_layout::LayoutCache::with_block_reuse();
            full = true;
        }
    }
    let waits = !page.transitions.has_scroll_timelines()
        && (apart || page.styles.container_sizes().is_none());
    if env.styles_only && !full && !laid_out && waits {
        page.dirty.relayout(&page.document);
        page.layout_waits = true;
        return;
    }
    if !full && !laid_out {
        page.layout = layout_kept_styles(
            (&page.document, &page.styles, &page.fonts.ctx),
            (&page.layout_cache, &page.images.by_node),
            env,
        );
        full = !container_sizes_hold(
            &page.document,
            &page.styles,
            &page.layout,
            ScrollView {
                scroll_x: page.scroll_x,
                scroll_y: env.scroll_y,
                offsets: Some(&page.offsets),
                snaps: Some(&page.snaps),
                dirs: Some(&page.scroll_dirs),
            },
        );
    }
    if full {
        if first_style {
            page.transitions.clear_for_first_style();
        }
        let mut old = std::mem::replace(&mut page.styles, lode_css::StyledDocument::new(0));
        if first_style {
            old = lode_css::StyledDocument::new(0);
        }
        (page.styles, page.layout, _, _) = style_and_layout_animated(
            &page.document,
            &sheets,
            &page.fonts.ctx,
            env.viewport.style_viewport(),
            env.environment,
            env.viewport.css_size(),
            None,
            (&page.layout_cache, &page.images.by_node),
            ScrollView {
                scroll_x: page.scroll_x,
                scroll_y: env.scroll_y,
                offsets: Some(&page.offsets),
                snaps: Some(&page.snaps),
                dirs: Some(&page.scroll_dirs),
            },
            Anim::Live {
                transitions: &mut page.transitions,
                now: env.anim_now,
                old: &mut old,
            },
        );
        // A restyle may start using a family that has a declared `@font-face`.
        if page
            .fonts
            .update(&sheets, env.viewport.style_viewport(), &env.environment)
        {
            page.layout_cache = lode_layout::LayoutCache::with_block_reuse();
            if first_style {
                page.transitions.clear_for_first_style();
            }
            let mut old = std::mem::replace(&mut page.styles, lode_css::StyledDocument::new(0));
            if first_style {
                old = lode_css::StyledDocument::new(0);
            }
            (page.styles, page.layout, _, _) = style_and_layout_animated(
                &page.document,
                &sheets,
                &page.fonts.ctx,
                env.viewport.style_viewport(),
                env.environment,
                env.viewport.css_size(),
                None,
                (&page.layout_cache, &page.images.by_node),
                ScrollView {
                    scroll_x: page.scroll_x,
                    scroll_y: env.scroll_y,
                    offsets: Some(&page.offsets),
                    snaps: Some(&page.snaps),
                    dirs: Some(&page.scroll_dirs),
                },
                Anim::Live {
                    transitions: &mut page.transitions,
                    now: env.anim_now,
                    old: &mut old,
                },
            );
        }
        env.counters.restyles += 1;
    }
    env.counters.relayouts += 1;
    if full {
        page.images.touch_inline();
    } else {
        page.images.place_inline();
    }
    images::load_backgrounds(&mut page.images, &page.document, &page.layout);
    let shapes = images::load_shapes(&mut page.images, &page.layout);
    if shapes || images::take_content(&mut page.images, &page.layout) {
        page.layout = layout_kept_styles(
            (&page.document, &page.styles, &page.fonts.ctx),
            (&page.layout_cache, &page.images.by_node),
            env,
        );
    }
    // `sizes="auto"` images are selected again when a layout gives them another width; the
    // loop is bounded so a source that changes its own width cannot cycle.
    for _ in 0..images::MAX_AUTO_SIZES_LAYOUTS {
        if !page.images.update_auto_sizes(&page.document, &page.layout) {
            break;
        }
        page.layout = layout_kept_styles(
            (&page.document, &page.styles, &page.fonts.ctx),
            (&page.layout_cache, &page.images.by_node),
            env,
        );
        page.images.place_inline();
    }
    scroll_anchor::restore(page, &mut env.scroll_y, anchors);
    env.scroll_y = page.refresh_scroll(env.scroll_y).scroll_y;
    env.clamp_scroll(page);
    let size = env.viewport.css_size();
    // What this changes is restyled by the next pass, which need not come to paint anything.
    page.refresh_scroll_animations(env.scroll_y, size);
    page.paint_stale = true;
}

impl Page {
    /// Reads the document's Referrer Policy again, for a `<meta>` that the parser came to after
    /// the page was built.
    fn read_referrer_policy(&mut self) {
        if !self.parsing {
            return;
        }
        let policy = referrer::document_policy(&self.document, self.referrer_policy);
        self.referrer_policy = policy;
        self.images.set_referrer_policy(policy);
        self.fonts.set_referrer_policy(policy);
    }

    /// Whether the styles (of the element `of`, or all) are those of the document as it is, and
    /// at most a layout is missing.
    fn styles_hold(&self, of: Option<lode_dom::NodeId>) -> bool {
        self.layout_waits
            && self.dirty.styles_hold()
            && !self.new_sheets
            && (self.styles.container_sizes().is_none()
                || of.is_some_and(|n| self.outside_containers(n)))
    }

    /// [`Page::outside_containers`] for `n` and the boxes generated in it.
    fn boxes_outside_containers(&self, n: lode_dom::NodeId) -> bool {
        use lode_css::PseudoElement::{After, Before, DetailsContent, FileSelectorButton, Marker};
        let holds_none = || {
            let generated = [Before, After, Marker, DetailsContent, FileSelectorButton];
            let mut styles = generated.iter().map(|&p| self.styles.pseudo(n, p));
            styles.all(|s| s.is_none())
        };
        let own = self.styles.get(n);
        self.outside_containers(n)
            && (own.is_none_or(|s| s.container_type.is_normal()) || holds_none())
    }

    /// Whether nothing around `n` is a query container: no layout changes its styles then, but for
    /// scroll-driven animations. (The size of a container is for what is in it, which its
    /// generated boxes are.)
    fn outside_containers(&self, n: lode_dom::NodeId) -> bool {
        self.document.flat_ancestors(n).all(|a| {
            let style = self.styles.get(a);
            style.is_none_or(|s| s.container_type.is_normal())
        })
    }

    /// A scroll-driven animation that started in an update without a new layout: nothing else
    /// would place it on its timeline.
    fn place_new_scroll_animations(&mut self, env: &FlushEnv) {
        if self.transitions.scroll_timelines_stale() {
            self.refresh_scroll_animations(env.scroll_y, env.viewport.css_size());
        }
    }
}

/// `top` over an opaque colour.
fn over(top: lode_css::Color, under: lode_css::Color) -> lode_css::Color {
    let a = u32::from(top.a);
    let mix = |t: u8, u: u8| ((u32::from(t) * a + u32::from(u) * (255 - a) + 127) / 255) as u8;
    lode_css::Color {
        r: mix(top.r, under.r),
        g: mix(top.g, under.g),
        b: mix(top.b, under.b),
        a: 255,
    }
}

impl Page {
    /// After every element was styled and laid out: loads the pictures that the styles name now,
    /// and lays out again with those that `content` shows.
    fn images_of_layout(&mut self, size: lode_layout::Size) {
        self.images.touch_inline();
        images::load_backgrounds(&mut self.images, &self.document, &self.layout);
        if images::take_content(&mut self.images, &self.layout) {
            (self.layout, _) = lode_layout::layout_with_images(
                &self.document,
                &self.styles,
                &self.fonts.ctx,
                size,
                Some(&self.layout_cache),
                &self.images.by_node,
            );
        }
    }
}

/// Lays a page out with the styles it has.
fn layout_kept_styles(
    (document, styles, fonts): (&lode_dom::Document, &lode_css::StyledDocument, &FontContext),
    (cache, images): (&lode_layout::LayoutCache, &lode_layout::ImageMap),
    env: &mut FlushEnv,
) -> lode_layout::LayoutTree {
    let blocks = cache.reused_blocks();
    let containers = cache.reused_containers();
    let size = env.viewport.css_size();
    let (layout, _) =
        lode_layout::layout_with_images(document, styles, fonts, size, Some(cache), images);
    env.counters.reused_text_blocks += cache.reused_blocks() - blocks;
    env.counters.reused_containers += cache.reused_containers() - containers;
    env.counters.last_laid_out_blocks = cache.laid_out_blocks() as u64;
    layout
}

/// The scroll offsets and snap positions a layout pass sees, for scroll-state container
/// queries (CSS Conditional Rules 5 §6.3.1).
#[derive(Clone, Copy)]
pub(crate) struct ScrollView<'a> {
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) offsets: Option<&'a lode_dom::NodeMap<(f32, f32)>>,
    pub(crate) snaps: Option<&'a crate::scroll::SnapData>,
    /// The physical direction of the most recent relative scroll per container (and of the
    /// viewport under the root element).
    pub(crate) dirs: Option<&'a lode_dom::NodeMap<u8>>,
}

impl ScrollView<'static> {
    pub(crate) fn none() -> ScrollView<'static> {
        ScrollView {
            scroll_x: 0.0,
            scroll_y: 0.0,
            offsets: None,
            snaps: None,
            dirs: None,
        }
    }
}

/// The content-box sizes and scroll states of the query containers in `layout`.
fn container_sizes(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    layout: &lode_layout::LayoutTree,
    view: ScrollView<'_>,
) -> lode_css::ContainerSizes {
    use lode_css::{Overflow, ScrollState};
    let mut sizes = lode_css::ContainerSizes::new();
    for (node, w, h) in lode_layout::container_sizes(layout) {
        sizes.insert(node, w, h);
    }
    let has_scroll_state = doc.descendants(doc.root()).any(|n| {
        doc.element(n).is_some()
            && styles
                .get(n)
                .is_some_and(|s| s.container_type.is_scroll_state())
    });
    if !has_scroll_state {
        return sizes;
    }
    let empty = lode_dom::NodeMap::default();
    let offsets = view.offsets.unwrap_or(&empty);
    let scrollers: std::collections::HashMap<lode_dom::NodeId, lode_layout::ScrollContainer> =
        lode_layout::scroll_containers(layout)
            .into_iter()
            .map(|c| (c.node, c))
            .collect();
    let at = lode_layout::Point {
        x: view.scroll_x,
        y: view.scroll_y,
    };
    let stuck = lode_layout::stuck_states(layout, at, offsets);
    let snapped = view.snaps.map_or_else(Default::default, |s| {
        s.snapped_states((view.scroll_x, view.scroll_y), offsets)
    });
    let root_el = doc.document_element();
    let max_x = lode_layout::scroll_range(layout.document_width, layout.viewport.width);
    let max_y = lode_layout::scroll_range(layout.document_height, layout.viewport.height);
    for n in doc.descendants(doc.root()) {
        let Some(st) = styles.get(n) else {
            continue;
        };
        if !st.container_type.is_scroll_state() {
            continue;
        }
        let (ox, oy, user_x, user_y, mx, my) = if Some(n) == root_el {
            let user = |o: Overflow| !matches!(o, Overflow::Hidden | Overflow::Clip);
            (
                view.scroll_x,
                view.scroll_y,
                user(st.overflow_x),
                user(st.overflow_y),
                max_x,
                max_y,
            )
        } else if let Some(c) = scrollers.get(&n) {
            let (ox, oy) = offsets.get(&n).copied().unwrap_or((0.0, 0.0));
            let (ox, oy) = c.clamp((ox, oy));
            (ox, oy, c.user_x, c.user_y, c.max_x(), c.max_y())
        } else {
            (0.0, 0.0, false, false, 0.0, 0.0)
        };
        let mut state = ScrollState::default();
        if user_x {
            state.scroll_axes |= ScrollState::AXIS_X;
        }
        if user_y {
            state.scroll_axes |= ScrollState::AXIS_Y;
        }
        if user_x && ox > 0.0 {
            state.scrollable |= ScrollState::EDGE_LEFT;
        }
        if user_x && ox < mx {
            state.scrollable |= ScrollState::EDGE_RIGHT;
        }
        if user_y && oy > 0.0 {
            state.scrollable |= ScrollState::EDGE_TOP;
        }
        if user_y && oy < my {
            state.scrollable |= ScrollState::EDGE_BOTTOM;
        }
        state.stuck = stuck.get(&n).copied().unwrap_or(0);
        state.snapped = snapped.get(&n).copied().unwrap_or(0);
        let is_scroll_container = Some(n) == root_el || scrollers.contains_key(&n);
        if is_scroll_container {
            state.scrolled = view
                .dirs
                .and_then(|d| d.get(&n).copied())
                .filter(|&d| d != 0)
                .unwrap_or(ScrollState::SCROLLED_NONE);
        }
        sizes.insert_scroll(n, state);
    }
    sizes
}

/// Lays out `styles`, which an incremental restyle made (`outcome`), and restyles what the sizes
/// of the query containers in that layout change, until they are those that the styles were
/// computed with. `false` when that takes too long or the restyle gives up.
fn settle_container_sizes(
    inputs: &transitions::RestyleInputs<'_>,
    overrides: &lode_css::Overrides,
    view: ScrollView<'_>,
    (styles, layout, outcome): (
        &mut lode_css::StyledDocument,
        &mut lode_layout::LayoutTree,
        &mut lode_css::RestyleOutcome,
    ),
    mut lay_out: impl FnMut(&lode_css::StyledDocument) -> lode_layout::LayoutTree,
) -> bool {
    for _ in 0..MAX_STYLE_LAYOUT_PASSES {
        *layout = lay_out(styles);
        let sizes = container_sizes(inputs.doc, styles, layout, view);
        if styles.container_sizes().is_none_or(|old| *old == sizes) {
            return true;
        }
        let Some(more) = lode_css::restyle_for_container_sizes(
            inputs.doc,
            inputs.sheets,
            inputs.viewport,
            styles,
            sizes,
            inputs.fonts,
            overrides,
            &inputs.environment,
        ) else {
            return false;
        };
        // A layout of the same styles is the same.
        let settled = more.kind == lode_css::ChangeKind::None;
        outcome.add(more);
        if settled {
            return true;
        }
    }
    false
}

/// Whether the containers have the sizes in `layout`, a layout of `styles`, that the styles were
/// computed with (true for styles that do not depend on them).
fn container_sizes_hold(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    layout: &lode_layout::LayoutTree,
    view: ScrollView<'_>,
) -> bool {
    styles
        .container_sizes()
        .is_none_or(|sizes| *sizes == container_sizes(doc, styles, layout, view))
}

/// Most style + layout passes for one document with `@container` rules or container query
/// length units (`cqw` ...). Both need
/// the container sizes, which only exist after layout, so the first pass runs with the sizes of
/// the styles it replaces, or with none (every `@container` rule is false, the units fall back to the viewport), and each further pass restyles with the container
/// sizes of the pass before and lays out again. The loop stops as soon as the sizes stop
/// changing; when they still change after the last pass (queries that resize their own
/// containers' ancestors can oscillate) the final pass wins: its styles and layout are used as
/// they are. A further pass restyles only what the new sizes change, if the styles allow it. A document without `@container` rules or `cq` units (see
/// [`lode_css::needs_container_pass`]) always takes exactly one pass.
pub const MAX_STYLE_LAYOUT_PASSES: usize = 4;

/// Computes styles and layout, repeating for container queries (see
/// [`MAX_STYLE_LAYOUT_PASSES`]). Also returns the total style and layout times.
#[allow(clippy::too_many_arguments)]
fn style_and_layout(
    document: &lode_dom::Document,
    sheets: &[&lode_css::Stylesheet],
    fonts: &FontContext,
    viewport: lode_css::Viewport,
    environment: lode_css::Environment,
    size: Size,
    stages: Option<&mut lode_layout::LayoutTimings>,
    cache: (&lode_layout::LayoutCache, &lode_layout::ImageMap),
    view: ScrollView<'_>,
) -> (
    lode_css::StyledDocument,
    lode_layout::LayoutTree,
    std::time::Duration,
    std::time::Duration,
) {
    style_and_layout_animated(
        document,
        sheets,
        fonts,
        viewport,
        environment,
        size,
        stages,
        cache,
        view,
        Anim::Fixed(&lode_css::Overrides::default()),
    )
}

/// The animated values a full restyle applies: fixed ones, or the page's transitions, which a
/// rendering update also starts or cancels before its layout (see [`transitions::settle`]).
enum Anim<'a> {
    Fixed(&'a lode_css::Overrides),
    Live {
        transitions: &'a mut lode_css::Transitions,
        /// The time of the style change (see [`View::anim_now`]).
        now: Option<Instant>,
        /// The styles the restyle replaces: the before-change styles of transitions (see
        /// [`lode_css::StyledDocument::keep_before_change`]).
        old: &'a mut lode_css::StyledDocument,
    },
}

/// [`style_and_layout`] with animated values. With [`Anim::Live`] the transitions are decided
/// once the styles are final, before their layout: the elements whose animated values changed
/// are restyled and the one layout shows them. A document with container queries decides them
/// after the passes converged (its styles are only final then), and lays out once more if an
/// animated value changed.
#[allow(clippy::too_many_arguments)]
fn style_and_layout_animated(
    document: &lode_dom::Document,
    sheets: &[&lode_css::Stylesheet],
    fonts: &FontContext,
    viewport: lode_css::Viewport,
    environment: lode_css::Environment,
    size: Size,
    mut stages: Option<&mut lode_layout::LayoutTimings>,
    (cache, images): (&lode_layout::LayoutCache, &lode_layout::ImageMap),
    view: ScrollView<'_>,
    mut anim: Anim<'_>,
) -> (
    lode_css::StyledDocument,
    lode_layout::LayoutTree,
    std::time::Duration,
    std::time::Duration,
) {
    use std::time::Instant;
    let (mut style_time, mut layout_time) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    let queries = lode_css::needs_container_pass(document, sheets);
    let units = crate::fonts::FontUnits::new(fonts);
    // The sizes from before are a good first guess: often one pass is enough then.
    let mut sizes = match &anim {
        Anim::Live { old, .. } => old.container_sizes().cloned().unwrap_or_default(),
        Anim::Fixed(_) => lode_css::ContainerSizes::new(),
    };
    let mut pass = 0;
    let mut previous = lode_css::StyledDocument::new(0);
    // The styles for `sizes`, when they came from those of the pass before.
    let mut kept = None;
    // Decides the transitions of `styles` (see `transitions::settle`); whether any animated
    // value changed.
    let settle = |anim: &mut Anim<'_>,
                  styles: &mut lode_css::StyledDocument,
                  sizes: &lode_css::ContainerSizes|
     -> bool {
        let Anim::Live {
            transitions,
            now,
            old,
        } = anim
        else {
            return false;
        };
        styles.keep_before_change(old);
        let inputs = transitions::RestyleInputs {
            doc: document,
            sheets,
            viewport,
            fonts: &units,
            environment,
        };
        match transitions::settle(&inputs, styles, transitions, *now) {
            transitions::Settled::Unchanged => false,
            transitions::Settled::Restyled(_) => true,
            transitions::Settled::RestyleAll => {
                *styles = lode_css::compute_styles_again(
                    document,
                    sheets,
                    viewport,
                    sizes,
                    &units,
                    transitions.overrides(),
                    &environment,
                    styles,
                );
                true
            }
        }
    };
    loop {
        pass += 1;
        let t = Instant::now();
        let overrides = match &anim {
            Anim::Fixed(o) => *o,
            Anim::Live { transitions, .. } => transitions.overrides(),
        };
        let before = match &anim {
            Anim::Live { old, .. } if pass == 1 => &**old,
            _ => &previous,
        };
        let mut styles = kept.take().unwrap_or_else(|| {
            lode_css::compute_styles_again(
                document,
                sheets,
                viewport,
                &sizes,
                &units,
                overrides,
                &environment,
                before,
            )
        });
        if let Anim::Live { old, .. } = &anim {
            styles.share_equal(old, document);
        }
        let last = !queries || pass >= MAX_STYLE_LAYOUT_PASSES;
        if last {
            settle(&mut anim, &mut styles, &sizes);
        }
        style_time += t.elapsed();
        let t = Instant::now();
        let (mut layout, timings) =
            lode_layout::layout_with_images(document, &styles, fonts, size, Some(cache), images);
        if let Some(acc) = stages.as_deref_mut() {
            acc.accumulate(&timings);
        }
        layout_time += t.elapsed();
        if last {
            return (styles, layout, style_time, layout_time);
        }
        let mut next = container_sizes(document, &styles, &layout, view);
        let mut holds = next == sizes;
        if !holds {
            // Only what asks for the sizes that changed.
            let t = Instant::now();
            let overrides = match &anim {
                Anim::Fixed(o) => *o,
                Anim::Live { transitions, .. } => transitions.overrides(),
            };
            let changed = lode_css::restyle_for_container_sizes(
                document,
                sheets,
                viewport,
                &mut styles,
                next.clone(),
                &units,
                overrides,
                &environment,
            );
            style_time += t.elapsed();
            if let Some(outcome) = changed {
                styles.forget_changes();
                sizes = next.clone();
                // A layout of the same styles is the same.
                holds = outcome.kind == lode_css::ChangeKind::None;
                if !holds {
                    kept = Some(styles);
                    continue;
                }
            }
        }
        if holds {
            if !settle(&mut anim, &mut styles, &sizes) {
                return (styles, layout, style_time, layout_time);
            }
            // Animated values changed: lay out again (one more pass), and restyle again if the
            // container sizes moved.
            pass += 1;
            let t = Instant::now();
            (layout, _) = lode_layout::layout_with_images(
                document,
                &styles,
                fonts,
                size,
                Some(cache),
                images,
            );
            layout_time += t.elapsed();
            if pass >= MAX_STYLE_LAYOUT_PASSES {
                return (styles, layout, style_time, layout_time);
            }
            next = container_sizes(document, &styles, &layout, view);
            if next == sizes {
                return (styles, layout, style_time, layout_time);
            }
        }
        sizes = next;
        previous = styles;
    }
}

/// Reads a `file:` URL with a size limit ([`lode_net::file::read_file`]) and decodes it with
/// [`lode_html::decode`] (BOM, then the `<meta>` prescan, then UTF-8; invalid sequences become
/// U+FFFD), or, for a `.xht`/`.xhtml` file, [`lode_html::decode_xml`] (BOM, then the XML
/// declaration).
fn read_file(url: &Url, limit: u64) -> Result<(String, Encoding), LoadError> {
    use lode_net::file::{FileError, read_file};
    let bytes = read_file(url, limit).map_err(|e| match e {
        FileError::InvalidUrl => LoadError::InvalidUrl(url.to_string()),
        FileError::NotRegularFile => LoadError::Io("not a regular file".into()),
        FileError::TooLarge { limit } => LoadError::TooLarge { limit },
        FileError::Io(e) => LoadError::Io(e),
        // `FileError` is non_exhaustive.
        other => LoadError::Io(other.to_string()),
    })?;
    Ok(if net::is_xhtml_path(url) {
        lode_html::decode_xml(&bytes)
    } else {
        lode_html::decode(&bytes)
    })
}
