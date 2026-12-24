//! `@container` evaluation during the cascade (CSS Containment 3 §5).
//!
//! A rule inside `@container` applies to an element when each enclosing `@container` condition
//! is true against that element's query container: the nearest ancestor (for a pseudo-element,
//! its originating element too) that carries the block's name when it has one and that can answer
//! the condition's features. A condition with a size feature selects only a container whose
//! `container-type` is not `normal` and answers every queried axis; a condition of `style()`
//! queries alone selects the nearest ancestor element, even one with `container-type: normal`
//! (CSS Containment 3 §5). The condition sees the container's computed custom properties for
//! `style()` and its content-box size from the previous layout pass ([`ContainerSizes`]) for size
//! features; it is false when there is no such container, an unmeasured size feature is unknown,
//! or the condition is unknown (see the `media` module).
//!
//! Work is bounded: at most [`MAX_CONTAINER_SCAN`] eligible container ancestors (those whose
//! `container-type` can answer the condition; any element for a `style()`-only one) are searched for a
//! match, a block is evaluated at most once per element, and a document-wide evaluation budget
//! ([`EVAL_BUDGET_BASE`] plus [`EVAL_BUDGET_PER_NODE`] per node) turns every further
//! evaluation into "false".

use std::collections::HashMap;
use std::hash::RandomState;
use std::sync::Arc;

use lode_dom::NodeId;

use crate::cascade::Hit;
use crate::media::ContainerEnv;
use crate::parser::BlockCond;
use crate::registered::Registry;
use crate::varmap::VarMap;
use crate::{
    ComputedStyle, ContainerSizes, ContainerType, Direction, ScrollState, Stylesheet, Viewport,
    WritingMode,
};

/// Query container ancestors searched for one query; a farther match is not found (the query
/// is then false). Bounds the cost of a deep stack of differently named containers.
pub(crate) const MAX_CONTAINER_SCAN: usize = 256;
const EVAL_BUDGET_BASE: u64 = 4096;
const EVAL_BUDGET_PER_NODE: u64 = 16;

struct Container {
    /// Index of the element in the cascade's ancestor path.
    depth: usize,
    node: NodeId,
    ty: ContainerType,
    vertical: bool,
    wm: WritingMode,
    rtl: bool,
    names: Vec<Arc<str>>,
    font_size: f32,
    /// Its computed custom properties, for `style()` queries.
    vars: VarMap,
    /// Its snapshotted scroll state, for `scroll-state()` queries.
    scroll: ScrollState,
}

/// Whether the queries below an element see another container in it than before.
pub(crate) fn changed(old: Option<&ComputedStyle>, new: &ComputedStyle) -> bool {
    let is = |s: &ComputedStyle| !s.container_type.is_normal();
    // Any element is a query container for `style()` queries, so a `container-name` change on a
    // `normal` element changes which ancestor a named style query selects.
    let named = |s: &ComputedStyle| !s.container_name.is_empty();
    match old {
        Some(old) if is(old) && is(new) => {
            old.container_type != new.container_type
                || old.writing_mode != new.writing_mode
                || old.direction != new.direction
                || old.container_name != new.container_name
                || old.font_size != new.font_size
        }
        Some(old) => {
            is(old)
                || is(new)
                || old.container_name != new.container_name
                || named(old) != named(new)
        }
        None => is(new) || named(new),
    }
}

/// What the container query length units of one element resolve against: the full width and
/// height in px of its nearest eligible query containers, or of the viewport.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct CqUnits {
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) i: f32,
    pub(crate) b: f32,
}

pub(crate) struct CqState<'a> {
    environment: crate::Environment,
    sizes: &'a ContainerSizes,
    /// Whether any sheet has an `@container` rule; if not, nothing here does any work.
    pub(crate) enabled: bool,
    /// Whether any of those rules has a `style()` query. It can be of any ancestor, whose custom
    /// properties those in between need not inherit.
    pub(crate) styles: bool,
    stack: Vec<Container>,
    /// `(sheet, block)` -> result for the current element.
    cache: HashMap<(usize, usize), bool>,
    budget: u64,
}

impl<'a> CqState<'a> {
    pub(crate) fn new(
        sizes: &'a ContainerSizes,
        sheets: &[&Stylesheet],
        doc: &lode_dom::Document,
        environment: crate::Environment,
    ) -> Self {
        let nodes = doc.len();
        CqState {
            environment,
            sizes,
            enabled: crate::needs_container_pass(doc, sheets),
            styles: sheets.iter().any(|s| s.has_style_queries()),
            stack: Vec::new(),
            cache: HashMap::new(),
            budget: EVAL_BUDGET_BASE.saturating_add(EVAL_BUDGET_PER_NODE * nodes as u64),
        }
    }

    /// Whether conditions were not evaluated for want of budget.
    pub(crate) fn exhausted(&self) -> bool {
        self.budget == 0
    }

    /// Called when the walk reaches an element whose ancestors number `ancestors`: drops the
    /// containers of finished subtrees and forgets the previous element's results.
    pub(crate) fn enter(&mut self, ancestors: usize) {
        if !self.enabled {
            return;
        }
        while self.stack.last().is_some_and(|c| c.depth >= ancestors) {
            self.stack.pop();
        }
        self.cache.clear();
    }

    /// Registers the element at `depth` (its style just computed) as a container for what is
    /// matched next: its pseudo-elements and descendants. Every element is kept, as any element
    /// is a query container for `style()` queries.
    pub(crate) fn push(
        &mut self,
        depth: usize,
        node: NodeId,
        style: &ComputedStyle,
        vars: &VarMap,
    ) {
        if !self.enabled {
            return;
        }
        self.stack.push(Container {
            depth,
            node,
            ty: style.container_type,
            vertical: style.writing_mode.is_vertical(),
            wm: style.writing_mode,
            rtl: style.direction == Direction::Rtl,
            names: style.container_name.to_vec(),
            font_size: style.font_size,
            vars: vars.clone(),
            scroll: self.sizes.scroll_state(node).unwrap_or_default(),
        });
        self.cache.clear();
    }

    /// The nearest eligible container per physical and logical axis. An eligible
    /// but unmeasured box falls back to the viewport until the next layout pass.
    pub(crate) fn units(&self, vp: Viewport) -> CqUnits {
        // Only size containers count towards the cap (`normal` elements are style-only).
        let scan = || {
            self.stack
                .iter()
                .rev()
                .filter(|c| c.ty.has_size_query())
                .take(MAX_CONTAINER_SCAN)
        };
        let dim = |c: &Container, height: bool| {
            self.sizes
                .get(c.node)
                .map(|(w, h)| if height { h } else { w })
        };
        let physical = |height| {
            scan()
                .find(|c| c.ty.has_full_size() || c.vertical == height)
                .and_then(|c| dim(c, height))
        };
        CqUnits {
            w: physical(false).unwrap_or(vp.width),
            h: physical(true).unwrap_or(vp.height),
            i: scan()
                .find(|c| c.ty.has_size_query())
                .and_then(|c| dim(c, c.vertical))
                .unwrap_or(vp.width),
            b: scan()
                .find(|c| c.ty.has_full_size())
                .and_then(|c| dim(c, !c.vertical))
                .unwrap_or(vp.height),
        }
    }

    /// Removes the rules from `matched` whose enclosing `@container` conditions are false for
    /// the current element.
    pub(crate) fn filter(
        &mut self,
        sheets: &[&Stylesheet],
        matched: &mut Vec<Hit>,
        vp: Viewport,
        root_font_size: f32,
        reg: &Registry,
        hasher: &RandomState,
    ) {
        if !self.enabled {
            return;
        }
        matched.retain(|&(si, ri, ..)| {
            let sheet = sheets[si];
            let mut block = sheet.rules[ri].media;
            while let Some(b) = block {
                let Some(mb) = sheet.media.get(b) else {
                    return false;
                };
                if matches!(mb.cond, BlockCond::Container(_))
                    && !self.block_holds(sheets, si, b, vp, root_font_size, reg, hasher)
                {
                    return false;
                }
                block = mb.parent;
            }
            true
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn block_holds(
        &mut self,
        sheets: &[&Stylesheet],
        si: usize,
        bi: usize,
        vp: Viewport,
        root_font_size: f32,
        reg: &Registry,
        hasher: &RandomState,
    ) -> bool {
        if let Some(&r) = self.cache.get(&(si, bi)) {
            return r;
        }
        let r = self.evaluate(sheets, si, bi, vp, root_font_size, reg, hasher);
        self.cache.insert((si, bi), r);
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate(
        &mut self,
        sheets: &[&Stylesheet],
        si: usize,
        bi: usize,
        vp: Viewport,
        root_font_size: f32,
        reg: &Registry,
        hasher: &RandomState,
    ) -> bool {
        let BlockCond::Container(q) = &sheets[si].media[bi].cond else {
            return false;
        };
        if self.budget == 0 {
            return false;
        }
        self.budget -= 1;
        // The cap counts only containers able to answer the condition, not every ancestor.
        let found = self
            .stack
            .iter()
            .rev()
            .filter(|c| {
                let size_ok = !q.has_size
                    || c.ty.has_full_size()
                    || (c.ty.has_inline_size() && q.inline_only[usize::from(c.vertical)]);
                let scroll_ok = if !q.has_scroll {
                    true
                } else {
                    c.ty.is_scroll_state() && q.scroll_axes_ok(c.wm, c.scroll.scroll_axes)
                };
                if c.ty.is_normal() {
                    q.style_only
                } else {
                    size_ok && scroll_ok
                }
            })
            .take(MAX_CONTAINER_SCAN)
            .find(|c| q.name.as_ref().is_none_or(|n| c.names.contains(n)));
        let Some(c) = found else {
            return false;
        };
        let size = self.sizes.get(c.node);
        let width = if c.ty.has_full_size() || !c.vertical {
            size.map(|(w, _)| w)
        } else {
            None
        };
        let height = if c.ty.has_full_size() || c.vertical {
            size.map(|(_, h)| h)
        } else {
            None
        };
        q.matches(ContainerEnv {
            environment: self.environment,
            vertical: c.vertical,
            wm: c.wm,
            rtl: c.rtl,
            width,
            height,
            font_size: c.font_size,
            root_font_size,
            viewport: vp,
            vars: &c.vars,
            reg,
            hasher,
            scroll: c.scroll,
        })
    }
}
