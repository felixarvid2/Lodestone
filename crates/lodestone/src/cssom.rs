//! Geometry and resolved style for script: the page lease and the two layout hosts behind
//! `Element.getBoundingClientRect()` and `window.getComputedStyle()` (the bindings are in
//! `lode_js::dom::cssom`; decision D16 and `docs/design/JS_GATE.md` describe the leases).
//!
//! # The page lease
//!
//! Script reads geometry and computed style synchronously, so a native call must be able to
//! restyle and lay out the page in the middle of a script. During a run the document is leased
//! into the context's cell (the document lease of [`crate::script`]); a second lease, the **page
//! lease**, moves the [`Page`] (without its document, which is in the cell) and a [`FlushEnv`]
//! into a [`PageHost`] that sits in the context's [`LayoutSlot`] for the run only. A query then
//! swaps the document back into the page, runs the same rendering update the view runs in `pump`
//! ([`crate::flush_page`]: mutation log, sheets, incremental restyle, layout, display list),
//! answers from the fresh styles and layout, and swaps the document out again. Outside a run
//! the slot is empty and a query throws `InvalidStateError`. Events the update would emit (title
//! changes, frame invalidation, blocked resources) are collected in the [`FlushEnv`] and
//! delivered to the view when the run ends; so are the console and error events of the script.
//!
//! [`View::run_in_page`] is the single entry that every run after the parse goes through (it
//! takes the script host and the document out of the page, fills the slot, runs the closure, and
//! puts everything back through a guard whose `Drop` also covers a panic); the parse itself uses
//! a [`ParseHost`] instead (there is no page yet), installed by `build_page`.
//!
//! # `getBoundingClientRect` rules
//!
//! CSS px relative to the viewport at the view's zoom and scroll position (the layout is in CSS px
//! already; the viewport scroll is subtracted, `position: fixed` boxes are not moved by it,
//! scrolled containers and sticky boxes are where they are painted).
//!
//! - An element with a box of its own (block, inline-block, flex, table, replaced ...): its border
//!   box.
//! - An inline element (no box of its own): the union of the line fragments of its text, of its
//!   inline background/border fragments and of the boxes of atomic inlines below it. A text
//!   fragment's height is its **line box's** height (browsers use the inline content area, so
//!   `line-height` larger than the font makes this taller than in them).
//! - `display: none`, `display: contents`, an element outside the document, or one without any
//!   fragment: all zeros.
//! - Transforms: the rectangle is the bounding box of the transformed border box (the transforms
//!   of the element and its ancestors, nested ones composed). A transform that is not invertible
//!   (`scale(0)`) is ignored: the untransformed box is reported.
//! - Not supported: elements of an `<iframe>`'s document (no script runs there), per-fragment
//!   rects (`getClientRects`), multicolumn fragmentation (the box is reported where it is
//!   laid out), `transform-box` other than the border box.
//!
//! # `getComputedStyle` rules
//!
//! The values are those of [`lode_css::computed_property_value`]: used values for `width`,
//! `height`, margins, paddings and the insets of positioned boxes when the element has its own
//! box, computed values otherwise; `::before`, `::after` and `::marker` read the generated box's
//! computed style (no used values); custom properties come from the cascade's maps.
//!
//! # While the page parses
//!
//! A script that runs during parsing has no page yet. [`ParseHost`] answers from a styled and
//! laid-out copy of the **partial document**: the user-agent sheet plus the inline `<style>`
//! elements seen so far (not external stylesheets, not images: an `<img>` has no size, and a
//! `<link>`ed sheet does not apply) at the view's viewport, with the page's fonts but no web
//! fonts. The result is cached until the tree changes. Each recomputation lays out the whole
//! partial document, so they are capped: [`MAX_PARSE_LAYOUTS`] per page and
//! [`MAX_PARSE_LAYOUT_NODES`] nodes laid out in all; one more throws `QuotaExceededError`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lode_css::{ComputedStyle, Position, StyledDocument, UsedValues};
use lode_dom::{Document, NodeId};
use lode_js::{LayoutError, LayoutHost, LayoutSlot, Pseudo};
use lode_layout::{LayoutBox, LayoutTree, Point, Rect};
use lode_net::Csp;
use lode_paint::Matrix;
use lode_text::FontContext;

use crate::script::ScriptHost;
use crate::{FlushEnv, Page, View, ViewConfig, ViewEvent};

/// Most times a script that runs while the page parses may make the engine style and lay out the
/// partial document (cached between changes); the next query throws `QuotaExceededError`.
pub(crate) const MAX_PARSE_LAYOUTS: usize = 64;
/// Most nodes, summed over those layouts, a page may have laid out while it parses.
pub(crate) const MAX_PARSE_LAYOUT_NODES: usize = 4_000_000;

// ---- Answers from styles and layout ----

/// Up-to-date styles and layout of a document, and how the viewport is scrolled.
struct Snapshot<'a> {
    doc: &'a Document,
    styles: &'a StyledDocument,
    /// The layout as painted: scroll containers scrolled, sticky boxes placed.
    layout: &'a LayoutTree,
    scroll_y: f32,
}

/// Where a box is, as the walks below see it.
struct Found<'a> {
    b: &'a LayoutBox,
    /// The document position of the content-box origin of the box's parent.
    frame: Point,
    /// The padding box of the box's containing block for out-of-flow boxes, and the content box
    /// of its parent, both in document px.
    cb: Rect,
    parent_content: Rect,
}

impl Snapshot<'_> {
    /// The first box generated by `node`, with what its used values need.
    fn find_box(&self, node: NodeId) -> Option<Found<'_>> {
        let root = self.layout.root.as_ref()?;
        let icb = Rect {
            x: 0.0,
            y: 0.0,
            width: self.layout.viewport.width,
            height: self.layout.viewport.height,
        };
        let mut stack = vec![(root, Point::default(), icb, icb)];
        while let Some((b, frame, cb, parent_content)) = stack.pop() {
            if b.node == Some(node) {
                return Some(Found {
                    b,
                    frame,
                    cb,
                    parent_content,
                });
            }
            let placed = lode_layout::placed(b, frame);
            let own = lode_layout::content_origin(b, frame);
            // The containing block of a child: this box's padding box if it is positioned.
            let child_cb = if b.style.position == Position::Static {
                cb
            } else {
                placed.padding_box()
            };
            let for_child = |c: &LayoutBox| {
                if c.style.position == Position::Fixed {
                    icb
                } else {
                    child_cb
                }
            };
            for line in b.lines.iter().rev() {
                for a in line.atomics.iter().rev() {
                    stack.push((&a.layout, own, for_child(&a.layout), placed.content));
                }
            }
            for c in b.children.iter().rev() {
                stack.push((c, own, for_child(c), placed.content));
            }
        }
        None
    }

    /// The used values of `node`'s own box, if it has one.
    fn used_values(&self, node: NodeId, style: &ComputedStyle) -> Option<UsedValues> {
        let f = self.find_box(node)?;
        let d = lode_layout::placed(f.b, f.frame);
        let bb = d.border_box();
        let (width, height) = if style.box_sizing == lode_css::BoxSizing::BorderBox {
            (bb.width, bb.height)
        } else {
            (d.content.width, d.content.height)
        };
        let edges = |e: lode_layout::EdgeSizes| [e.top, e.right, e.bottom, e.left];
        let inset = match style.position {
            Position::Static => None,
            Position::Absolute | Position::Fixed => {
                let mb = d.margin_box();
                Some([
                    mb.y - f.cb.y,
                    (f.cb.x + f.cb.width) - (mb.x + mb.width),
                    (f.cb.y + f.cb.height) - (mb.y + mb.height),
                    mb.x - f.cb.x,
                ])
            }
            Position::Relative | Position::Sticky => Some(relative_inset(
                style,
                f.parent_content.width,
                f.parent_content.height,
            )),
        };
        Some(UsedValues {
            width,
            height,
            border_box: (bb.width, bb.height),
            margin: edges(d.margin),
            padding: edges(d.padding),
            inset,
        })
    }

    /// The resolved value of `property` for `node` (or its pseudo-element); `None` when there is
    /// no style (an element outside the tree, a pseudo-element that generates no box, one the
    /// page does not expose).
    fn computed_value(&self, node: NodeId, pseudo: Pseudo, property: &str) -> Option<String> {
        let style = match pseudo {
            Pseudo::None => self.styles.get(node)?,
            Pseudo::Before => self.styles.pseudo(node, lode_css::PseudoElement::Before)?,
            Pseudo::After => self.styles.pseudo(node, lode_css::PseudoElement::After)?,
            Pseudo::Marker => self.styles.pseudo(node, lode_css::PseudoElement::Marker)?,
            Pseudo::FirstLine | Pseudo::FirstLetter | Pseudo::Invalid => return None,
        };
        if property.starts_with("--") {
            // A pseudo-element has no custom property maps of its own here.
            return Some(if pseudo == Pseudo::None {
                self.styles
                    .custom_property(node, property)
                    .unwrap_or_default()
            } else {
                String::new()
            });
        }
        let used = (pseudo == Pseudo::None && !lode_css::has_no_box(style))
            .then(|| self.used_values(node, style))
            .flatten();
        Some(lode_css::computed_property_value(style, property, used.as_ref()).unwrap_or_default())
    }

    /// `[x, y, width, height]` of the border box of `node` in viewport CSS px (see the module
    /// documentation); zeros when it has no box.
    fn bounding_rect(&self, node: NodeId) -> [f64; 4] {
        let none = [0.0; 4];
        let Some(root) = self.layout.root.as_ref() else {
            return none;
        };
        if self.styles.get(node).is_none_or(lode_css::has_no_box) {
            return none;
        }
        let doc = self.doc;
        let to_viewport = Matrix::translate(0.0, -f64::from(self.scroll_y));
        let own_only = self.layout_contains_box(node);
        let mut union: Option<[f64; 4]> = None;
        let mut add = |r: Option<Rect>| {
            let Some(r) = r else { return };
            let (x0, y0) = (f64::from(r.x), f64::from(r.y));
            let (x1, y1) = (x0 + f64::from(r.width), y0 + f64::from(r.height));
            union = Some(match union {
                None => [x0, y0, x1, y1],
                Some(u) => [u[0].min(x0), u[1].min(y0), u[2].max(x1), u[3].max(y1)],
            });
        };
        // (box, parent content origin, matrix of the parent: document px to viewport px)
        let mut stack = vec![(root, Point::default(), to_viewport)];
        while let Some((b, frame, parent_m)) = stack.pop() {
            let placed = lode_layout::placed(b, frame);
            let bb = placed.border_box();
            // A fixed box is placed against the viewport and ignores the scroll.
            let base = if b.style.position == Position::Fixed {
                Matrix::IDENTITY
            } else {
                parent_m
            };
            let m = if b.style.transform.is_empty() {
                base
            } else {
                match lode_paint::transform::box_matrix(&b.style, bb) {
                    Some(t) => base.compose(t),
                    None => base,
                }
            };
            let own = lode_layout::content_origin(b, frame);
            let mine = b.node == Some(node);
            let inside = !own_only && b.node.is_some_and(|n| doc.is_inclusive_ancestor(node, n));
            if mine || inside {
                add(m.bounds_rect(bb));
            }
            if mine && own_only {
                // The box is the answer: nothing below it counts.
                continue;
            }
            if !own_only {
                for line in &b.lines {
                    for f in &line.fragments {
                        if doc.is_inclusive_ancestor(node, f.node) {
                            add(m.bounds_rect(Rect {
                                x: own.x + f.origin.x,
                                y: own.y + line.rect.y,
                                width: f.width,
                                height: line.rect.height,
                            }));
                        }
                    }
                    for ib in &line.inline_boxes {
                        if doc.is_inclusive_ancestor(node, ib.node) {
                            add(m.bounds_rect(Rect {
                                x: own.x + ib.rect.x,
                                y: own.y + ib.rect.y,
                                ..ib.rect
                            }));
                        }
                    }
                }
            }
            for line in b.lines.iter().rev() {
                for a in line.atomics.iter().rev() {
                    stack.push((&a.layout, own, m));
                }
            }
            for c in b.children.iter().rev() {
                stack.push((c, own, m));
            }
        }
        match union {
            Some([x0, y0, x1, y1]) => [x0, y0, x1 - x0, y1 - y0],
            None => none,
        }
    }

    /// Whether some box is generated by `node` itself.
    fn layout_contains_box(&self, node: NodeId) -> bool {
        let mut found = false;
        self.layout
            .for_each_box(|b, _| found |= b.node == Some(node));
        found
    }
}

/// The used `top`, `right`, `bottom`, `left` of a relatively positioned (or sticky) box: the
/// computed offsets against the containing block's size, an `auto` side the negative of the
/// opposite one, and the second of two opposite offsets overruled (CSS Position 3 §3.4: the
/// start side wins, the end side is its negation).
fn relative_inset(style: &ComputedStyle, width: f32, height: f32) -> [f32; 4] {
    use lode_css::LengthPercentageAuto as L;
    let resolve = |v: L, base: f32| match v {
        L::Auto => None,
        L::Px(p) => Some(p),
        L::Percent(p) => Some(p / 100.0 * base),
        L::Calc(c) => Some(c.resolve(base)),
    };
    let pair = |start: L, end: L, base: f32| match (resolve(start, base), resolve(end, base)) {
        (Some(s), _) => (s, -s),
        (None, Some(e)) => (-e, e),
        (None, None) => (0.0, 0.0),
    };
    let (top, bottom) = pair(style.inset.top.clone(), style.inset.bottom.clone(), height);
    let (left, right) = pair(style.inset.left.clone(), style.inset.right.clone(), width);
    [top, right, bottom, left]
}

// ---- The page lease ----

/// The page and the rendering environment of a script run, in the layout slot of the context.
pub(crate) struct PageHost {
    page: Page,
    env: FlushEnv,
    /// The scrolled and sticky tree, with the counters it was made at.
    tree: Option<((u64, u64, u64, u32), LayoutTree)>,
}

/// The host in the slot is this handle, so that the run's guard can take the [`PageHost`] back
/// out when the run ends (a `Box<dyn LayoutHost>` cannot be downcast).
struct PageLease(Rc<RefCell<Option<PageHost>>>);

impl PageHost {
    /// Swaps the real document into the page, brings the page up to date (the rendering update
    /// of `pump`), runs `f` on it, and swaps the document out again, also when `f` panics.
    fn with_fresh_page<R>(&mut self, doc: &mut Document, f: impl FnOnce(&PageHost) -> R) -> R {
        struct Swap<'a>(&'a mut PageHost, &'a mut Document);
        impl Drop for Swap<'_> {
            fn drop(&mut self) {
                std::mem::swap(&mut self.0.page.document, self.1);
            }
        }
        std::mem::swap(&mut self.page.document, doc);
        let guard = Swap(self, doc);
        crate::flush_page(&mut guard.0.page, &mut guard.0.env, true);
        guard.0.refresh_tree();
        f(guard.0)
    }

    /// Rebuilds the cached scrolled/sticky tree when the layout or the scroll changed; a page
    /// with neither is answered from its own layout.
    fn refresh_tree(&mut self) {
        let p = &self.page;
        if p.offsets.is_empty() && !p.has_sticky {
            self.tree = None;
            return;
        }
        let c = &self.env.counters;
        let key = (
            c.relayouts,
            c.display_list_builds,
            c.restyles,
            self.env.scroll_y.to_bits(),
        );
        if self.tree.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let scrolled =
            (!p.offsets.is_empty()).then(|| lode_layout::apply_scroll(&p.layout, &p.offsets));
        let tree = scrolled.as_ref().unwrap_or(&p.layout);
        let tree = if p.has_sticky {
            lode_layout::apply_sticky(
                tree,
                Point {
                    x: 0.0,
                    y: self.env.scroll_y,
                },
            )
        } else {
            tree.clone()
        };
        self.tree = Some((key, tree));
    }

    fn snapshot(&self) -> Snapshot<'_> {
        Snapshot {
            doc: &self.page.document,
            styles: &self.page.styles,
            layout: self.tree.as_ref().map_or(&self.page.layout, |(_, t)| t),
            scroll_y: self.env.scroll_y,
        }
    }
}

impl LayoutHost for PageLease {
    fn bounding_rect(&mut self, doc: &mut Document, node: NodeId) -> Result<[f64; 4], LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        let host = slot.as_mut().ok_or_else(gone)?;
        Ok(host.with_fresh_page(doc, |h| h.snapshot().bounding_rect(node)))
    }

    fn computed_value(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Result<Option<String>, LayoutError> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| busy())?;
        let host = slot.as_mut().ok_or_else(gone)?;
        Ok(host.with_fresh_page(doc, |h| h.snapshot().computed_value(node, pseudo, property)))
    }
}

fn busy() -> LayoutError {
    LayoutError::Unavailable("the page is being updated by the host".into())
}

fn gone() -> LayoutError {
    LayoutError::Unavailable("the page is no longer available".into())
}

impl View {
    /// Runs `f` with the page's script host and its (real) document, with the page lease in the
    /// host's layout slot, so that script in `f` can read geometry and computed style. Returns
    /// `None` when there is no page or the page has no scripting. Afterwards the page is whole
    /// again whatever `f` did (also when it panics), the view's events include those of the
    /// rendering updates and of the script (console, errors), and `f`'s result is returned.
    ///
    /// This is the one entry for running script on a loaded page: everything that runs script
    /// after the parse (an evaluation, an event dispatch, a timer) goes through it.
    pub(crate) fn run_in_page<R>(
        &mut self,
        f: impl FnOnce(&mut ScriptHost, &mut Document) -> R,
    ) -> Option<R> {
        let mut page = self.page.take()?;
        let Some(host) = page.script.take() else {
            self.page = Some(page);
            return None;
        };
        let slot = host.layout_slot();
        let doc = std::mem::replace(&mut page.document, Document::new());
        let env = self.take_flush_env();
        let lease = Rc::new(RefCell::new(Some(PageHost {
            page,
            env,
            tree: None,
        })));
        *slot.borrow_mut() = Some(Box::new(PageLease(lease.clone())));
        let mut run = Run {
            view: self,
            slot,
            lease,
            host: Some(host),
            doc: Some(doc),
        };
        let (Some(host), Some(doc)) = (run.host.as_mut(), run.doc.as_mut()) else {
            return None;
        };
        let result = f(host, doc);
        host.schedule_inserted(doc);
        drop(run);
        self.apply_script_history();
        Some(result)
    }
}

/// The state of one [`View::run_in_page`]; puts everything back when it drops.
struct Run<'v> {
    view: &'v mut View,
    slot: LayoutSlot,
    lease: Rc<RefCell<Option<PageHost>>>,
    host: Option<ScriptHost>,
    doc: Option<Document>,
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        // Close the lease first: nothing can reach the page through the context any more.
        *self.slot.borrow_mut() = None;
        let Some(PageHost { mut page, env, .. }) = self.lease.borrow_mut().take() else {
            return;
        };
        if let Some(doc) = self.doc.take() {
            page.document = doc;
        }
        let host = self.host.take();
        let events = host.as_ref().map(|h| h.take_events()).unwrap_or_default();
        page.script = host;
        let (nav, url) = (page.nav, page.url.clone());
        self.view.put_flush_env(env);
        self.view.page = Some(page);
        for event in events {
            match event {
                crate::script::ScriptEvent::View(event) => self.view.events.push_back(event),
                blocked => {
                    if let Some(nav) = nav {
                        let url = if let crate::script::ScriptEvent::ExternalBlocked(u) = blocked {
                            u
                        } else {
                            url.clone()
                        };
                        self.view.events.push_back(ViewEvent::ResourceBlocked {
                            nav,
                            url,
                            destination: crate::Destination::Script,
                        });
                    }
                }
            }
        }
    }
}

impl View {
    /// Evaluates `source` as a classic script in the loaded page, like a console or an
    /// automation hook would (the page needs [`EngineConfig::scripting`](crate::EngineConfig)).
    /// The script's `console` output and errors arrive as events; the page is updated at the
    /// next [`View::pump`] or render, and geometry reads inside the script see the changes made
    /// before them (the forced flush). Returns whether a script ran: false when there is no
    /// page, scripting is off or ended for the page. Not part of the stable API: the embedding
    /// API for script (events, timers) is built on the same entry.
    #[doc(hidden)]
    pub fn evaluate_script(&mut self, source: &str) -> bool {
        self.run_in_page(|host, doc| host.run_page_script(doc, source))
            .unwrap_or(false)
    }
}

// ---- While the page parses ----

/// The layout host of scripts that run while the page parses: styles and layout of the partial
/// document, computed on demand and cached until it changes (see the module documentation).
pub(crate) struct ParseHost {
    fonts: Arc<FontContext>,
    viewport: ViewConfig,
    header_csp: Csp,
    layouts: usize,
    nodes: usize,
    cache: Option<(StyledDocument, LayoutTree)>,
}

impl ParseHost {
    pub(crate) fn new(fonts: Arc<FontContext>, viewport: ViewConfig, header_csp: Csp) -> Self {
        ParseHost {
            fonts,
            viewport,
            header_csp,
            layouts: 0,
            nodes: 0,
            cache: None,
        }
    }

    /// Brings the cached styles and layout up to date with `doc`.
    fn refresh(&mut self, doc: &mut Document) -> Result<(), LayoutError> {
        // The parser builds the tree without a mutation log; turning it on here lets the next
        // query know whether anything changed since (a changed tree is logged, the log is
        // capped). The log is emptied again when the page is built.
        doc.enable_mutation_log();
        if self.cache.is_some() && !doc.has_pending_mutations() {
            return Ok(());
        }
        let _ = doc.take_mutations();
        let live = doc.live_count();
        if self.layouts >= MAX_PARSE_LAYOUTS
            || self.nodes.saturating_add(live) > MAX_PARSE_LAYOUT_NODES
        {
            return Err(LayoutError::Quota(format!(
                "a page may make the engine lay out the document while it parses at most \
                 {MAX_PARSE_LAYOUTS} times"
            )));
        }
        self.layouts += 1;
        self.nodes += live;
        // The inline `<style>` elements so far, as the page's CSP so far allows them.
        let csp = crate::csp::csp_so_far(doc, &self.header_csp);
        crate::csp::apply_to_document(&csp, doc);
        let author = lode_css::author_stylesheets_gated(
            doc,
            None,
            |_| Vec::new(),
            |_| Vec::new(),
            |n| crate::csp::style_element_allowed(&csp, doc, n),
        );
        let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
        sheets.extend(author.iter());
        let (styles, layout, _, _) = crate::style_and_layout(
            doc,
            &sheets,
            &self.fonts,
            self.viewport.style_viewport(),
            self.viewport.css_size(),
            None,
            (
                &lode_layout::LayoutCache::new(),
                &lode_layout::ImageMap::new(),
            ),
        );
        self.cache = Some((styles, layout));
        Ok(())
    }

    fn with_snapshot<R>(
        &mut self,
        doc: &mut Document,
        f: impl FnOnce(&Snapshot<'_>) -> R,
    ) -> Result<R, LayoutError> {
        self.refresh(doc)?;
        let (styles, layout) = self.cache.as_ref().ok_or_else(gone)?;
        let snap = Snapshot {
            doc,
            styles,
            layout,
            scroll_y: 0.0,
        };
        Ok(f(&snap))
    }
}

impl LayoutHost for ParseHost {
    fn bounding_rect(&mut self, doc: &mut Document, node: NodeId) -> Result<[f64; 4], LayoutError> {
        self.with_snapshot(doc, |s| s.bounding_rect(node))
    }

    fn computed_value(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        pseudo: Pseudo,
        property: &str,
    ) -> Result<Option<String>, LayoutError> {
        self.with_snapshot(doc, |s| s.computed_value(node, pseudo, property))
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
    fn a_panic_inside_a_run_leaves_the_page_whole() {
        big_stack(|| {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
            let url = url::Url::parse("https://a.test/").unwrap();
            v.load_html(
                "<title>t</title><p id=a>x</p><script>var n = 1;</script>",
                url,
            );
            v.drain_events();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                v.run_in_page(|_, doc| {
                    assert!(doc.len() > 3, "the real document is lent");
                    panic!("boom");
                })
            }));
            assert!(r.is_err());
            // The page, its document, its script host and the lease are all back.
            assert_eq!(v.title().as_deref(), Some("t"));
            let page = v.page.as_ref().expect("page restored");
            assert!(page.script.is_some(), "script host restored");
            assert!(page.document.len() > 3, "document restored");
            let slot = page.script.as_ref().unwrap().layout_slot();
            assert!(slot.borrow().is_none(), "the lease is closed");
            // Script still runs and sees the document.
            assert!(v.evaluate_script("console.log(document.getElementById('a').textContent)"));
            let logs: Vec<_> = v
                .drain_events()
                .into_iter()
                .filter_map(|e| match e {
                    crate::ViewEvent::Console { message, .. } => Some(message),
                    _ => None,
                })
                .collect();
            assert_eq!(logs, ["x"]);
        });
    }
}
