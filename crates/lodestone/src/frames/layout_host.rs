//! Geometry, computed style, hit testing and scrolling for the script of a frame document: what
//! the `cssom` module is for the page's script.
//!
//! # The frame lease
//!
//! For a run of a frame's script (`FrameDoc::lend`) the script is taken out of its
//! [`FrameDoc`], the document is lent to the script's context, and the rest of the `FrameDoc`
//! moves into a [`FrameHost`] that the context's layout slot reaches through a [`FrameLayout`].
//! A query swaps the document back in, brings styles, layout and the display list up to date
//! with what the script changed (`FrameDoc::update`, the frame's part of a synchronisation),
//! answers from them and swaps the document out again. When the run ends, also on a panic,
//! everything goes back.
//!
//! # What a frame's script sees
//!
//! Answers come from its own document, styles and layout only, for the viewport the last
//! synchronisation of the page gave the frame. Coordinates are relative to that viewport and
//! follow the frame's own scroll offsets, sideways too. The rules are those of the page (see the
//! `cssom` module). Limits:
//!
//! - `IntersectionObserver` with the implicit root, and everything else, stops at the frame's
//!   viewport: a frame scrolled out of the page, or clipped by the page, counts as visible.
//! - Scrolling a frame is instant (`scroll-behavior: smooth` is not animated) and fires no
//!   `scroll` event, like a wheel over a frame.
//! - A query does not build or update the documents of the frames inside: they follow at the
//!   next synchronisation, which alone counts them against the page's caps.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use lode_dom::{Document, MutationBatch, NodeId};
use lode_js::dom::cssom::CaretQuery;
use lode_js::{
    BoxKind, Geometry, LayoutError, LayoutHost, NodeTransform, Pseudo, PseudoKind, ScrollMargin,
    VisiblePart,
};
use lode_layout::{LayoutTree, Point};
use lode_text::FontContext;

use super::{FrameDoc, FrameEnv, SyncCx};
use crate::boxes::Boxes;
use crate::cssom::{Snapshot, zoom_factor};
use crate::frame_script::{FrameScript, FrameSheets};

/// What a frame's document is brought up to date with when its script asks for layout.
pub(crate) struct LayoutEnv {
    pub env: FrameEnv,
    pub fonts: Arc<FontContext>,
    /// When the transitions that a query's restyle starts begin (see [`SyncCx::now`]).
    pub now: Option<Instant>,
}

/// One frame document while its script runs.
struct FrameHost {
    /// Without its script, and with an empty document outside a query.
    frame: Box<FrameDoc>,
    env: Rc<LayoutEnv>,
    /// The changes of earlier runs that no refresh has taken yet.
    log: MutationBatch,
    /// A query restyled or scrolled the frame: the page must paint it again.
    changed: bool,
    /// An update is under way; it still is after a panic in it.
    updating: bool,
    /// The index of the layout's boxes and the scrolled tree (`None` inside: the layout itself),
    /// until the frame changes.
    boxes: Boxes,
    tree: Option<Option<LayoutTree>>,
}

/// The layout host in a frame context's slot: the handle on the frame's lease.
#[derive(Clone)]
pub(crate) struct FrameLayout {
    host: Rc<RefCell<Option<FrameHost>>>,
    sheets: Rc<RefCell<FrameSheets>>,
}

/// A frame document taken out of its place for a run of its script.
pub(super) struct Lent {
    pub layout: FrameLayout,
    pub script: Option<FrameScript>,
    pub document: Document,
}

impl Lent {
    /// Takes the frame document in `slot`. `None` without a document or a script.
    pub(super) fn take(slot: &mut Option<Box<FrameDoc>>, env: &Rc<LayoutEnv>) -> Option<Lent> {
        let mut frame = slot.take()?;
        let Some(mut script) = frame.script.take() else {
            *slot = Some(frame);
            return None;
        };
        // What a query's loads obey: the script's policies, taken while it is at hand.
        frame
            .in_force
            .update(Some(script.observed_csp()), &frame.document);
        let document = std::mem::replace(&mut frame.document, Document::new());
        let layout = FrameLayout {
            sheets: frame.sheets.clone(),
            host: Rc::new(RefCell::new(Some(FrameHost {
                env: env.clone(),
                log: script.take_log(),
                frame,
                changed: false,
                updating: false,
                boxes: Boxes::default(),
                tree: None,
            }))),
        };
        Some(Lent {
            layout,
            script: Some(script),
            document,
        })
    }

    /// Ends the lease; returns whether the document or what it shows changed.
    pub(super) fn give_back(&mut self, slot: &mut Option<Box<FrameDoc>>) -> bool {
        let Some(host) = self
            .layout
            .host
            .try_borrow_mut()
            .ok()
            .and_then(|mut h| h.take())
        else {
            return false;
        };
        let FrameHost {
            mut frame,
            log,
            mut changed,
            updating,
            ..
        } = host;
        frame.document = std::mem::replace(&mut self.document, Document::new());
        // A panic left the styles or the layout half made: make them again.
        frame.restyle |= updating;
        if let Some(mut script) = self.script.take() {
            changed |= script.settle(&mut frame.document, &mut frame.transitions, log);
            script.set_environment(frame.environment);
            frame.script = Some(script);
        }
        *slot = Some(frame);
        changed
    }
}

/// The state of one [`FrameDoc::lend`]; puts everything back when it drops.
struct Lease<'a>(&'a mut Option<Box<FrameDoc>>, Lent);

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.1.give_back(self.0);
    }
}

impl FrameDoc {
    /// Lends the frame document in `slot` to its script for `f`: the script, the real document
    /// and the layout host for the context's slot. Returns `f`'s result and whether the frame
    /// changed (the page must then paint it again); `None` without a document or a script. For a
    /// frame whose script reaches no other document (see the `shared` module).
    pub(super) fn lend<R>(
        slot: &mut Option<Box<FrameDoc>>,
        env: &Rc<LayoutEnv>,
        f: impl FnOnce(&mut FrameScript, &mut Document, &FrameLayout) -> R,
    ) -> Option<(R, bool)> {
        let lent = Lent::take(slot, env)?;
        let mut lease = Lease(slot, lent);
        let Lent {
            layout,
            script,
            document,
        } = &mut lease.1;
        let script = script.as_mut()?;
        script.host.wake();
        let result = f(script, document, layout);
        script.host.rest();
        let changed = lease.1.give_back(lease.0);
        Some((result, changed))
    }
}

/// The real document in the frame, for the time of a query.
struct Swap<'a>(&'a mut FrameHost, &'a mut Document);

impl<'a> Swap<'a> {
    fn new(host: &'a mut FrameHost, doc: &'a mut Document) -> Swap<'a> {
        std::mem::swap(&mut host.frame.document, doc);
        Swap(host, doc)
    }
}

impl Drop for Swap<'_> {
    fn drop(&mut self) {
        std::mem::swap(&mut self.0.frame.document, self.1);
    }
}

impl FrameHost {
    /// Brings the frame up to date, if anything waits: a query of an unchanged frame must cost
    /// no more than its answer.
    fn update(&mut self) {
        let d = &self.frame;
        let env = &self.env.env;
        let environment = lode_css::Environment {
            scripting: d.environment.scripting,
            ..env.environment
        };
        if !self.log.overflowed
            && self.log.records.is_empty()
            && !d.document.has_pending_mutations()
            && d.dirty.is_clean()
            && !d.restyle
            && !d.stale
            && d.dpr == env.dpr
            && d.environment == environment
            && d.sheets.try_borrow().is_ok_and(|s| !s.dirty)
        {
            return;
        }
        self.updating = true;
        let mut cx = SyncCx::new(&self.env.env, &self.env.fonts);
        cx.now = self.env.now;
        let d = &mut self.frame;
        // A `<meta>` policy the script just inserted applies to the loads this starts.
        d.in_force.update(None, &d.document);
        d.update(d.size, std::mem::take(&mut self.log), &mut cx);
        d.counted.full += cx.counts.full;
        d.counted.incremental += cx.counts.incremental;
        if d.stale {
            d.rebuild_paint();
        }
        self.updating = false;
        self.moved();
    }

    /// The frame was restyled or scrolled.
    fn moved(&mut self) {
        self.changed = true;
        self.boxes = Boxes::default();
        self.tree = None;
    }

    /// Makes the tree the answers come from: containers scrolled and sticky boxes placed for
    /// the frame's own scroll. A frame with neither is answered from its own layout.
    fn prepare(&mut self) {
        let d = &self.frame;
        self.tree.get_or_insert_with(|| {
            let scrolled =
                (!d.offsets.is_empty()).then(|| lode_layout::apply_scroll(&d.layout, &d.offsets));
            if !d.has_viewport_effects {
                return scrolled;
            }
            let at = Point {
                x: d.scroll_x,
                y: d.scroll_y,
            };
            let tree = scrolled.as_ref().unwrap_or(&d.layout);
            Some(lode_layout::apply_sticky(tree, at))
        });
    }

    /// As painted, once [`FrameHost::prepare`] has run.
    fn snapshot(&self) -> Snapshot<'_> {
        let d = &self.frame;
        Snapshot {
            doc: &d.document,
            styles: &d.styles,
            fonts: &d.fonts.ctx,
            layout: self.tree.iter().flatten().next().unwrap_or(&d.layout),
            boxes: &self.boxes,
            scroll_x: d.scroll_x,
            scroll_y: d.scroll_y,
        }
    }

    /// Scrolls the frame's document or a scroll container in it, clamped.
    fn scroll_to(&mut self, node: Option<NodeId>, x: f32, y: f32, relative: bool) {
        let d = &mut self.frame;
        let root = d.document.document_element();
        if let Some(id) = node.filter(|_| node != root) {
            // Script scroll offsets are unscaled CSS px; the layout stores them scaled.
            let z = d
                .styles
                .get(id)
                .map_or(1.0, |s| zoom_factor(s.effective_zoom));
            let old = d.offset(id);
            let now = if relative {
                d.set_offset_relative(id, (x * z, y * z))
            } else {
                d.set_offset(id, (x * z, y * z))
            };
            if now.is_none_or(|to| to == old) {
                return;
            }
        } else {
            let to = (x.clamp(0.0, d.max_scroll_x()), y.clamp(0.0, d.max_scroll()));
            if to == (d.scroll_x, d.scroll_y) {
                return;
            }
            let before = (d.scroll_x, d.scroll_y);
            (d.scroll_x, d.scroll_y) = to;
            if relative {
                d.note_viewport_scroll(before, to);
            }
        }
        if d.author.iter().any(|s| s.has_scroll_state_queries()) {
            d.dirty.restyle_all();
        }
        d.stale = true;
        d.rebuild_paint();
        self.moved();
    }
}

fn gone() -> LayoutError {
    LayoutError::Unavailable("the frame is no longer available".into())
}

impl FrameLayout {
    /// The observers are about to look at the layout (see `FrameSet::needs_script_turn`).
    pub(crate) fn sampled(&self) {
        if let Ok(mut host) = self.host.try_borrow_mut()
            && let Some(host) = host.as_mut()
        {
            host.frame.unsampled = false;
        }
    }

    /// Runs `f` on the frame with its real document in it.
    fn with_document<R>(
        &self,
        doc: &mut Document,
        f: impl FnOnce(&mut FrameHost) -> R,
    ) -> Result<R, LayoutError> {
        let mut slot = self.host.try_borrow_mut().map_err(|_| gone())?;
        let guard = Swap::new(slot.as_mut().ok_or_else(gone)?, doc);
        Ok(f(guard.0))
    }

    /// [`FrameLayout::with_document`] with the frame up to date.
    fn with_fresh<R>(
        &self,
        doc: &mut Document,
        f: impl FnOnce(&mut FrameHost) -> R,
    ) -> Result<R, LayoutError> {
        self.with_document(doc, |h| {
            h.update();
            h.prepare();
            f(h)
        })
    }
}

impl LayoutHost for FrameLayout {
    fn property_registration(
        &mut self,
        doc: &mut Document,
        name: &str,
    ) -> Result<lode_css::PropertyRegistrations, LayoutError> {
        self.with_fresh(doc, |h| {
            lode_css::property_registrations(h.frame.author.iter(), name)
        })
    }
    fn css_animations(
        &mut self,
        doc: &mut Document,
    ) -> Result<Vec<(NodeId, lode_dom::WebAnimation)>, LayoutError> {
        self.with_fresh(doc, |h| h.frame.transitions.css_animations())
    }
    fn font_rules(
        &mut self,
        doc: &mut Document,
    ) -> Result<Vec<lode_css::FontFaceRule>, LayoutError> {
        // The update declares them in the script's registry.
        self.with_fresh(doc, |_| Vec::new())
    }
    fn image_status(
        &mut self,
        doc: &mut Document,
        id: NodeId,
    ) -> Result<Option<(String, u32, u32, bool)>, LayoutError> {
        self.with_fresh(doc, |h| h.frame.images.script_status(id))
    }
    fn canvas_image(
        &mut self,
        doc: &mut Document,
        id: NodeId,
    ) -> Result<Option<(Arc<lode_image::DecodedImage>, bool)>, LayoutError> {
        self.with_fresh(doc, |h| h.frame.images.canvas_source(id, &h.frame.origin))
    }
    fn link_sheet_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<std::sync::Arc<str>>, LayoutError> {
        let mut sheets = self.sheets.try_borrow_mut().map_err(|_| gone())?;
        Ok(sheets.link_text(doc, node))
    }
    fn set_link_sheet_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        text: std::sync::Arc<str>,
    ) -> Result<bool, LayoutError> {
        let mut sheets = self.sheets.try_borrow_mut().map_err(|_| gone())?;
        Ok(sheets.set_link_text(doc, node, text))
    }
    fn hits(&mut self, doc: &mut Document, x: f32, y: f32) -> Result<Vec<NodeId>, LayoutError> {
        // The hit map is the frame's own, built with its display list.
        self.with_fresh(doc, |h| h.snapshot().hits(&h.frame.hits, x, y))
    }
    fn caret(
        &mut self,
        doc: &mut Document,
        request: CaretQuery,
    ) -> Result<Option<(NodeId, usize)>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().caret(request))
    }
    fn focus_shown(
        &mut self,
        doc: &mut Document,
        nodes: &[NodeId],
    ) -> Result<Vec<bool>, LayoutError> {
        self.with_fresh(doc, |h| {
            let s = h.snapshot();
            nodes.iter().map(|&n| s.focus_shown(n)).collect()
        })
    }
    fn rendered_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<String>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().rendered_text(node))
    }
    fn text_rects(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        range: [usize; 2],
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().text_rects(node, range))
    }
    fn client_rects(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().client_rects(node))
    }
    fn geometry_transform(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        kind: BoxKind,
    ) -> Result<NodeTransform, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().geometry_transform(node, kind))
    }
    fn box_quads(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        kind: BoxKind,
    ) -> Result<Vec<[[f64; 2]; 4]>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().box_quads(node, kind))
    }
    fn pseudo_geometry_transform(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: PseudoKind,
        kind: BoxKind,
    ) -> Result<NodeTransform, LayoutError> {
        self.with_fresh(doc, |h| {
            h.snapshot()
                .pseudo_geometry_transform(node, pseudo.element(), kind)
        })
    }
    fn pseudo_box_quads(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: PseudoKind,
        kind: BoxKind,
    ) -> Result<Vec<[[f64; 2]; 4]>, LayoutError> {
        self.with_fresh(doc, |h| {
            h.snapshot().pseudo_box_quads(node, pseudo.element(), kind)
        })
    }
    fn shape_box(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<[f32; 4]>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().shape_box(node))
    }
    fn shape_source(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<String>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().shape_source(node))
    }
    fn bounding_rect(&mut self, doc: &mut Document, node: NodeId) -> Result<[f64; 4], LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().bounding_rect(node))
    }
    fn geometry(
        &mut self,
        doc: &mut Document,
        node: Option<NodeId>,
        scrollable: bool,
    ) -> Result<Geometry, LayoutError> {
        self.with_fresh(doc, |h| {
            let d = &h.frame;
            // Offsets are measured in the original layout, auto uses the scrolled one.
            let snap = Snapshot {
                layout: &d.layout,
                ..h.snapshot()
            };
            let mut geometry = snap.geometry(
                node,
                node.and_then(|id| d.scrollers.get(&id)),
                node.map(|id| d.offset(id)).unwrap_or_default(),
                scrollable,
            );
            if let Some(id) = node
                && d.styles
                    .get(id)
                    .is_some_and(|s| s.content_visibility == lode_css::ContentVisibility::Auto)
            {
                geometry.auto_skipped = h.snapshot().auto_skipped(id);
            }
            geometry
        })
    }
    fn visible_part(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        root: Option<NodeId>,
    ) -> Result<VisiblePart, LayoutError> {
        self.with_fresh(doc, |h| {
            h.snapshot().visible_part(node, root, Default::default())
        })
    }

    fn visible_part_with_scroll_margin(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        root: Option<NodeId>,
        scroll_margin: [ScrollMargin; 4],
    ) -> Result<VisiblePart, LayoutError> {
        self.with_fresh(doc, |h| {
            h.snapshot().visible_part(node, root, scroll_margin)
        })
    }
    fn scroll_to(
        &mut self,
        doc: &mut Document,
        node: Option<NodeId>,
        [x, y]: [f32; 2],
        _: Option<bool>,
        relative: bool,
    ) -> Result<(), LayoutError> {
        self.with_fresh(doc, |h| h.scroll_to(node, x, y, relative))
    }
    fn computed_value(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Result<Option<String>, LayoutError> {
        self.with_fresh(doc, |h| h.snapshot().computed_value(node, pseudo, property))
    }
}

#[cfg(test)]
mod tests {
    use crate::{AllowAll, Engine, EngineConfig, ViewConfig};

    fn big_stack(body: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(body)
            .expect("spawn")
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e));
    }

    #[test]
    fn a_panic_inside_a_lease_leaves_the_frame_whole() {
        big_stack(|| {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
            let url = url::Url::parse("https://a.test/").unwrap();
            v.load_html("<iframe srcdoc='<p>x</p><script>1</script>'></iframe>", url);
            v.pump(std::time::Instant::now());
            let page = v.page.as_mut().expect("a page");
            let env = page.layout_env();
            let slot = page.subframes.slots.values_mut().next().expect("a frame");
            let nodes = slot.doc.as_ref().expect("a document").document.len();
            let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                super::FrameDoc::lend(&mut slot.doc, &env, |_, doc, layout| {
                    assert_eq!(doc.len(), nodes, "the real document is lent");
                    assert!(layout.host.borrow().is_some(), "the lease is open");
                    panic!("boom");
                })
            }));
            assert!(panicked.is_err());
            let d = slot.doc.as_ref().expect("the frame is back");
            assert!(d.script.is_some(), "with its script");
            assert_eq!(d.document.len(), nodes, "and its document");
        });
    }
}
