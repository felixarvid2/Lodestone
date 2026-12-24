//! Text selection and copy.
//!
//! The document has one selection, kept in the page (so a navigation that builds a new page
//! clears it; a fragment-only navigation keeps it). It is an `anchor` and a `focus`, each a
//! [`TextPos`]: a text node and an offset counted in **chars of the node's rendered text**.
//!
//! The rendered text of a text node is what layout made of it: its fragments' text, joined in
//! layout order. White space is collapsed as `white-space` says, `text-transform` is applied, and
//! the space at which a line was wrapped is gone. Offsets do not index the DOM node's data; they
//! are only valid for the layout they were made from (a relayout that changes how a node's text
//! collapses can move them; they are clamped, never trusted). A node without a box (`display:
//! none`) has no rendered text and cannot be selected.
//!
//! - **Pointer** (see the `pointer` module's hooks): a primary press on text puts a collapsed
//!   selection at the char boundary nearest the pointer, and so does one beside the text of a
//!   block (at the nearest line) that is on no link, control or image; moving with the button held moves the
//!   focus (over a gap, to the nearest line and fragment); a double click selects the word under
//!   the pointer (UAX #29 word boundaries), a triple click the text of the block. Clicks are
//!   counted by the engine (same place within 4 CSS px, 500 ms apart at most), because the
//!   embedder's event has no click count. A press on a link, a control or an image, or on `user-select: none` text,
//!   clears the selection. Shift-click extends it within one document.
//!   Double- and triple-press drags extend by complete words and blocks.
//!   Top-document text drags near a viewport edge can scroll the page.
//! - **Keyboard**: Ctrl or Meta + A selects all selectable text, Ctrl or Meta + C queues
//!   [`ViewEvent::CopyRequested`] with [`View::selected_text`] (nothing when the selection is
//!   empty). The engine never touches the OS clipboard.
//! - **Serialisation** ([`View::selected_text`]): the rendered text of the selected chars in
//!   document order. A break between two blocks, and a `<br>`, is one `\n`; a soft wrap inside
//!   a block is a space (unless the text already has white space there; for CJK and other text
//!   that wraps without a space this adds one that is not in the source); a forced break in
//!   `white-space: pre` / `pre-line` / `pre-wrap` text is `\n`. Paragraph spacing is not
//!   reproduced (one `\n`, not two); list markers, generated content, replaced elements and
//!   form-control text are not part of it.
//! - **`user-select`**: `none` text is not selectable, highlighted or copied (a range that
//!   spans it skips it). `all` selects an entire subtree.
//! - **Painting**: the selected chars of each fragment get a highlight behind the glyphs, drawn
//!   by the painter from [`lode_layout::TextSelection`] marks this module sets on the layout
//!   before every display-list build. Default colours: background `#3390FF` at alpha 0.4
//!   (translucent so that the text keeps its colour and stays readable on any page), text colour
//!   unchanged. `::selection { color; background-color }` overrides them per element and
//!   inherits from the parent element's highlight.
//!
//! Limits: bidirectional text highlights the chars' visual interval inside each fragment (a
//! fragment is one bidi level, so that is one rectangle), but a selection that runs through
//! several runs of a mixed line covers them in logical order, which can be visually discontiguous
//! (as in other browsers); a fragment of a single glyph is assumed left-to-right when its
//! direction is asked; ligature clusters split their chars evenly. The text of a `text-overflow:
//! ellipsis` line counts the ellipsis as part of its node. Form fields have their own
//! selection (see the `forms` module, exclusive with this one). Edge scrolling only moves the top page.
//! Work is bounded: at most [`MAX_RUNS`] text fragments take part per
//! document (later ones cannot be selected), and a pointer move while selecting walks the layout
//! once.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use lode_css::{Color, UserSelect, WhiteSpaceCollapse};
use lode_dom::{Document, NodeData, NodeId};
use lode_layout::{LayoutBox, LayoutTree, Rect, TextFragment, TextSelection};
use lode_paint::HitRegion;
use unicode_segmentation::UnicodeSegmentation;

use crate::keyboard::Key;
use crate::pointer::{Modifiers, PointerButton};
use crate::{Page, View, ViewEvent};

mod caret;
/// Most text fragments one document contributes to selection (the rest cannot be selected).
mod highlight;
pub(crate) use caret::Browsing;
mod dom_text;
pub(crate) use dom_text::{Map, maps, rendered, to_dom, to_rendered};

pub const MAX_RUNS: usize = 250_000;

/// Most `<br>` line breaks one gap of the copied text reports.
const MAX_BR: usize = 1_000;

/// Largest gap between two presses that make a double or triple click.
const MULTI_CLICK_TIME: Duration = Duration::from_millis(500);
/// Largest distance (CSS px, per axis) between the presses of a multi-click.
const MULTI_CLICK_SLOP: f32 = 4.0;

/// The default highlight: `#3390FF` at alpha 0.4.
pub(crate) const DEFAULT_BACKGROUND: Color = Color {
    r: 0x33,
    g: 0x90,
    b: 0xFF,
    a: 0x66,
};

/// A point in the document text: a text node and a char offset into its rendered text.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextPos {
    pub node: NodeId,
    pub offset: usize,
}

/// The document selection. Collapsed (`anchor == focus`) selects nothing.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub anchor: TextPos,
    pub focus: TextPos,
}

impl Selection {
    pub(crate) fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }
}

/// The view's selection input bookkeeping (not part of the page: reset with it).
#[derive(Default)]
pub(crate) struct InputState {
    /// The primary button is down after a press that started a selection.
    dragging: bool,
    /// Original unit at a double or triple press. Retain both ends when
    /// direction reverses, independent of the range currently on screen.
    unit: Option<(u32, Selection)>,
    edge: Option<EdgeScroll>,
    /// The last primary press: when, where and how many in a row.
    last_press: Option<(Instant, f32, f32, u32)>,
    /// The iframes down to the frame document whose text a drag selects.
    frame_drag: Option<Vec<NodeId>>,
}

struct EdgeScroll {
    x: f32,
    y: f32,
    due: Option<Instant>,
}

fn edge_step(y: f32, height: f32) -> Option<f32> {
    let band = (height / 4.).min(24.);
    let distance = y.min(height - y);
    if distance >= band {
        return None;
    }
    let speed = (16. * (1. - distance / band)).clamp(1., 16.);
    Some(if y < band { -speed } else { speed })
}

fn extend_drag(
    doc: &Document,
    current: Selection,
    unit: Option<(u32, Selection)>,
    to: Selection,
) -> Selection {
    if unit.is_none() && to.is_collapsed() {
        return Selection {
            anchor: current.anchor,
            focus: to.focus,
        };
    }
    let origin = unit.map_or(
        Selection {
            anchor: current.anchor,
            focus: current.anchor,
        },
        |(_, origin)| origin,
    );
    let ends = Selection {
        anchor: origin.anchor,
        focus: to.anchor,
    };
    let Some((start, _)) = DomOrder::build(doc).range(&ends) else {
        return to;
    };
    if start == to.anchor && start != origin.anchor {
        Selection {
            anchor: origin.focus,
            focus: to.anchor,
        }
    } else {
        Selection {
            anchor: origin.anchor,
            focus: to.focus,
        }
    }
}

impl InputState {
    pub(crate) fn pause_scroll(&mut self) {
        self.edge = None;
    }

    pub(crate) fn reset(&mut self) {
        *self = InputState::default();
    }
}

/// One text fragment of the layout with its place in the node's rendered text.
pub(crate) struct Run<'a> {
    pub frag: &'a TextFragment,
    /// The line box, in document px (layout coordinates are parent-relative: the walk adds the
    /// offsets of the boxes above, see `lode_layout::content_origin`).
    pub line: Rect,
    /// The x of the fragment's pen start, in document px.
    pub origin_x: f32,
    /// The y of the fragment's baseline, in document px.
    pub baseline: f32,
    /// The text node, when the fragment came from one.
    pub node: NodeId,
    /// Chars of the node's text before this fragment.
    pub start: usize,
    pub len: usize,
    /// The block (box with lines) the fragment is in, and its line number there.
    pub block: usize,
    pub line_no: usize,
    /// Visible text of a text node whose `user-select` is not `none`.
    pub selectable: bool,
}

struct Collector<'a> {
    doc: &'a Document,
    styles: &'a lode_css::StyledDocument,
    runs: Vec<Run<'a>>,
    // Count rendered characters and check inert ancestors once per text node.
    counts: HashMap<NodeId, (usize, bool)>,
    blocks: usize,
}

impl<'a> Collector<'a> {
    /// `frame` is the document position of the content-box origin of `b`'s parent.
    fn walk(&mut self, b: &'a LayoutBox, frame: lode_layout::Point) {
        let own = lode_layout::content_origin(b, frame);
        let block = if b.lines.is_empty() {
            0
        } else {
            self.blocks += 1;
            self.blocks
        };
        for (line_no, line) in b.lines.iter().enumerate() {
            for f in &line.fragments {
                if self.runs.len() >= MAX_RUNS {
                    return;
                }
                let is_text = matches!(self.doc.data(f.node), NodeData::Text(_));
                let len = f.text.chars().count();
                let (start, inert) = if is_text {
                    let (count, inert) = self
                        .counts
                        .entry(f.node)
                        .or_insert_with(|| (0, self.doc.inert(f.node)));
                    let start = *count;
                    *count += len;
                    (start, *inert)
                } else {
                    (0, false)
                };
                let allowed = self
                    .doc
                    .flat_parent(f.node)
                    .and_then(|p| self.styles.get(p))
                    .is_none_or(|s| s.user_select != UserSelect::None);
                self.runs.push(Run {
                    frag: f,
                    line: Rect {
                        x: own.x + line.rect.x,
                        y: own.y + line.rect.y,
                        ..line.rect
                    },
                    origin_x: own.x + f.origin.x,
                    baseline: own.y + f.origin.y,
                    node: f.node,
                    start,
                    len: if is_text { len } else { 0 },
                    block,
                    line_no,
                    selectable: is_text && f.visible && allowed && !inert,
                });
            }
            for a in &line.atomics {
                self.walk(&a.layout, own);
            }
        }
        for c in &b.children {
            self.walk(c, own);
        }
    }
}

/// Every text fragment of `tree` in layout order (the order marks are applied in).
pub(crate) fn collect_runs<'a>(
    doc: &'a Document,
    styles: &'a lode_css::StyledDocument,
    tree: &'a LayoutTree,
) -> Vec<Run<'a>> {
    let mut c = Collector {
        doc,
        styles,
        runs: Vec::new(),
        counts: HashMap::new(),
        blocks: 0,
    };
    if let Some(root) = &tree.root {
        c.walk(root, lode_layout::Point::default());
    }
    c.runs
}

/// Document order of the text nodes, and the `<br>` elements before each.
struct DomOrder {
    order: HashMap<NodeId, usize>,
    br_before: HashMap<NodeId, usize>,
}

impl DomOrder {
    fn build(doc: &Document) -> DomOrder {
        let mut order = HashMap::new();
        let mut br_before = HashMap::new();
        let mut pending = 0usize;
        for n in doc.flat_descendants(doc.root()) {
            match doc.data(n) {
                NodeData::Text(_) => {
                    if pending > 0 {
                        br_before.insert(n, pending.min(MAX_BR));
                        pending = 0;
                    }
                    let next = order.len();
                    order.insert(n, next);
                }
                NodeData::Element(e) if e.name == "br" => pending += 1,
                _ => {}
            }
        }
        DomOrder { order, br_before }
    }

    /// The ends of `sel` in document order; `None` if one is not in the document.
    fn range(&self, sel: &Selection) -> Option<(TextPos, TextPos)> {
        let a = *self.order.get(&sel.anchor.node)?;
        let f = *self.order.get(&sel.focus.node)?;
        Some(if (a, sel.anchor.offset) <= (f, sel.focus.offset) {
            (sel.anchor, sel.focus)
        } else {
            (sel.focus, sel.anchor)
        })
    }
}

/// The selected chars of one run: `a..b` in the fragment's text.
struct Span {
    run: usize,
    a: usize,
    b: usize,
}

fn spans(runs: &[Run<'_>], dom: &DomOrder, (start, end): (TextPos, TextPos)) -> Vec<Span> {
    let (Some(&os), Some(&oe)) = (dom.order.get(&start.node), dom.order.get(&end.node)) else {
        return Vec::new();
    };
    let mut out: Vec<(usize, Span)> = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        if !r.selectable || r.len == 0 {
            continue;
        }
        let Some(&o) = dom.order.get(&r.node) else {
            continue;
        };
        if o < os || o > oe {
            continue;
        }
        let lo = if r.node == start.node {
            start.offset
        } else {
            0
        };
        let hi = if r.node == end.node {
            end.offset
        } else {
            usize::MAX
        };
        let a = lo.saturating_sub(r.start);
        let b = hi.saturating_sub(r.start).min(r.len);
        if a < b {
            out.push((o, Span { run: i, a, b }));
        }
    }
    // Layout order puts the fragments of one node in text order; nodes sort by document order.
    out.sort_by_key(|(o, s)| (*o, runs[s.run].start));
    out.into_iter().map(|(_, s)| s).collect()
}

/// The x of every char boundary of the fragment's text (`n + 1` values, px from `origin.x`,
/// boundary `k` is before char `k`), from its glyphs' clusters. A cluster of several chars (a
/// ligature) splits its advance evenly. Right-to-left fragments (clusters falling along the
/// glyph order) have boundaries that fall from right to left.
pub(crate) fn boundaries(f: &TextFragment) -> Vec<f32> {
    let offs: Vec<usize> = f.text.char_indices().map(|(i, _)| i).collect();
    let n = offs.len();
    let width = if f.width.is_finite() {
        f.width.max(0.0)
    } else {
        0.0
    };
    if f.glyphs.is_empty() {
        return (0..=n)
            .map(|k| {
                if n == 0 {
                    0.0
                } else {
                    width * k as f32 / n as f32
                }
            })
            .collect();
    }
    let char_of = |byte: u32| offs.partition_point(|&o| o < byte as usize);
    let rtl = f.glyphs.len() > 1
        && f.glyphs.first().map(|g| g.cluster) > f.glyphs.last().map(|g| g.cluster);
    // Glyph groups sharing a cluster, in visual order: (first char, x0, x1).
    let mut groups: Vec<(usize, f32, f32)> = Vec::new();
    let mut x = 0.0f32;
    let mut last = None;
    for g in f.glyphs.iter() {
        let adv = if g.x_advance.is_finite() {
            g.x_advance
        } else {
            0.0
        };
        if last == Some(g.cluster) {
            if let Some(grp) = groups.last_mut() {
                grp.2 = x + adv;
            }
        } else {
            groups.push((char_of(g.cluster), x, x + adv));
            last = Some(g.cluster);
        }
        x += adv;
    }
    let mut starts: Vec<usize> = groups.iter().map(|g| g.0).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut bx = vec![f32::NAN; n + 1];
    for &(ci, x0, x1) in &groups {
        let next = starts.partition_point(|&s| s <= ci);
        let cj = starts.get(next).copied().unwrap_or(n).min(n);
        let ci = ci.min(n);
        let span = (cj.saturating_sub(ci)).max(1) as f32;
        for (k, v) in bx.iter_mut().enumerate().take(cj + 1).skip(ci) {
            let t = (k - ci) as f32 / span;
            *v = if rtl {
                x1 - t * (x1 - x0)
            } else {
                x0 + t * (x1 - x0)
            };
        }
    }
    let mut prev = if rtl { x } else { 0.0 };
    for v in &mut bx {
        if v.is_nan() {
            *v = prev;
        }
        prev = *v;
    }
    bx
}

/// The char boundary nearest to `x` (ties go to the lower index).
pub(crate) fn nearest_boundary(bx: &[f32], x: f32) -> usize {
    let mut best = 0;
    let mut best_d = f32::INFINITY;
    for (k, b) in bx.iter().enumerate() {
        let d = (b - x).abs();
        if d < best_d {
            best = k;
            best_d = d;
        }
    }
    best
}

/// The char whose cell contains `x` (the last or first char past the ends).
pub(crate) fn char_at(bx: &[f32], x: f32) -> usize {
    let n = bx.len().saturating_sub(1);
    if n == 0 {
        return 0;
    }
    let mut best = 0;
    let mut best_d = f32::INFINITY;
    for k in 0..n {
        let (lo, hi) = (bx[k].min(bx[k + 1]), bx[k].max(bx[k + 1]));
        if x >= lo && x < hi {
            return k;
        }
        let d = if x < lo { lo - x } else { x - hi };
        if d < best_d {
            best = k;
            best_d = d;
        }
    }
    best
}

/// The char range `[start, end)` of the word, space run or punctuation (a UAX #29 segment) that
/// contains char `at` (the last segment when `at` is past the end).
pub(crate) fn word_range(text: &str, at: usize) -> (usize, usize) {
    let mut pos = 0usize;
    let mut last = (0, 0);
    for seg in text.split_word_bounds() {
        let len = seg.chars().count();
        last = (pos, pos + len);
        if at < pos + len {
            return last;
        }
        pos += len;
    }
    last
}

fn is_white(c: char) -> bool {
    c.is_whitespace()
}

/// The highlight colours of `::selection` rules on `start` and its ancestors: the
/// background (the default when no rule sets one) and the text colour, if any.
pub(crate) fn highlight_style(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    start: Option<NodeId>,
) -> lode_css::SelectionStyle {
    let mut highlight = lode_css::SelectionStyle::default();
    let mut cur = start;
    while let Some(el) = cur {
        if let Some(s) = styles.selection_style(el) {
            highlight.background_color = highlight.background_color.or(s.background_color);
            highlight.color = highlight.color.or(s.color);
            highlight.shadows = highlight.shadows.or(s.shadows);
        }
        if highlight.background_color.is_some()
            && highlight.color.is_some()
            && highlight.shadows.is_some()
        {
            break;
        }
        cur = doc.flat_parent(el);
    }
    highlight.background_color.get_or_insert(DEFAULT_BACKGROUND);
    highlight
}

/// The mark of every fragment of `tree` (by order of [`collect_runs`]) for the selection.
pub(crate) fn compute_marks(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
    sel: Selection,
) -> Vec<Option<TextSelection>> {
    if sel.is_collapsed() {
        return Vec::new();
    }
    let runs = collect_runs(doc, styles, tree);
    let dom = DomOrder::build(doc);
    let Some(range) = dom.range(&sel) else {
        return Vec::new();
    };
    let mut marks = vec![None; runs.len()];
    let mut colors: HashMap<NodeId, lode_css::SelectionStyle> = HashMap::new();
    for s in spans(&runs, &dom, range) {
        let r = &runs[s.run];
        let (start, end) = if s.a == 0 && s.b == r.len {
            (0.0, r.frag.width)
        } else {
            let bx = boundaries(r.frag);
            let (p, q) = (bx[s.a.min(bx.len() - 1)], bx[s.b.min(bx.len() - 1)]);
            (p.min(q), p.max(q))
        };
        let highlight = colors
            .entry(r.node)
            .or_insert_with(|| highlight_style(doc, styles, doc.flat_parent(r.node)));
        marks[s.run] = Some(TextSelection {
            start,
            end,
            shadows: highlight.shadows.clone(),
            background: highlight.background_color.unwrap_or(DEFAULT_BACKGROUND),
            color: highlight.color,
        });
    }
    marks
}

/// Sets (or clears) the highlight marks of `tree` from `marks`.
pub(crate) fn apply_marks(tree: &mut LayoutTree, marks: &[Option<TextSelection>]) {
    fn apply(b: &mut LayoutBox, marks: &[Option<TextSelection>], next: &mut usize) {
        // Lines without a change are left alone: a write would copy lines shared with the
        // layout cache.
        let mut i = *next;
        let same = b.lines.iter().all(|l| {
            l.atomics.is_empty()
                && l.fragments.iter().all(|f| {
                    i += 1;
                    f.selection == marks.get(i - 1).cloned().flatten()
                })
        });
        if same {
            *next = i;
        } else {
            apply_lines(b, marks, next);
        }
        for c in &mut b.children {
            apply(c, marks, next);
        }
    }
    fn apply_lines(b: &mut LayoutBox, marks: &[Option<TextSelection>], next: &mut usize) {
        for line in &mut b.lines {
            for f in &mut line.fragments {
                f.selection = marks.get(*next).cloned().flatten();
                *next += 1;
            }
            for a in &mut line.atomics {
                apply(&mut a.layout, marks, next);
            }
        }
    }
    let mut next = 0;
    if let Some(root) = tree.root.as_mut() {
        apply(root, marks, &mut next);
    }
}

/// The text of `sel` in `tree` (see the module documentation).
pub(crate) fn selection_text(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
    sel: Selection,
) -> String {
    if sel.is_collapsed() {
        return String::new();
    }
    let runs = collect_runs(doc, styles, tree);
    let dom = DomOrder::build(doc);
    let Some(range) = dom.range(&sel) else {
        return String::new();
    };
    let mut out = String::new();
    let mut prev: Option<&Span> = None;
    let all = spans(&runs, &dom, range);
    for s in &all {
        let r = &runs[s.run];
        let text: String = r.frag.text.chars().skip(s.a).take(s.b - s.a).collect();
        if let Some(p) = prev {
            let pr = &runs[p.run];
            let br = if pr.node != r.node {
                dom.br_before.get(&r.node).copied().unwrap_or(0)
            } else {
                0
            };
            if br > 0 {
                out.extend(std::iter::repeat_n('\n', br));
            } else if pr.block != r.block {
                out.push('\n');
            } else if pr.line_no != r.line_no {
                let keeps_breaks = doc
                    .flat_parent(r.node)
                    .and_then(|p| styles.get(p))
                    .is_some_and(|s| {
                        matches!(
                            s.white_space_collapse,
                            WhiteSpaceCollapse::Preserve
                                | WhiteSpaceCollapse::PreserveBreaks
                                | WhiteSpaceCollapse::BreakSpaces
                        )
                    });
                if keeps_breaks {
                    out.push('\n');
                } else if !out.ends_with(is_white) && !text.starts_with(is_white) {
                    out.push(' ');
                }
            }
        }
        out.push_str(&text);
        prev = Some(s);
    }
    out
}

/// All selectable text of `tree`, document order first to last.
pub(crate) fn select_all_range(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
) -> Option<Selection> {
    let runs = collect_runs(doc, styles, tree);
    let dom = DomOrder::build(doc);
    block_range(&runs, &dom, |_| true)
}

/// Whether `sel` is not collapsed and the text position under the painted point
/// `(x, y)` lies within it, ends included.
pub(crate) fn selection_contains(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
    region: Option<HitRegion>,
    sel: Selection,
    x: f32,
    y: f32,
) -> bool {
    if sel.is_collapsed() {
        return false;
    }
    let Some(at) = pick_selection(doc, styles, tree, region, (x, y), Aim::Over, 1) else {
        return false;
    };
    let dom = DomOrder::build(doc);
    let Some((start, end)) = dom.range(&sel) else {
        return false;
    };
    let key = |p: TextPos| dom.order.get(&p.node).map(|&n| (n, p.offset));
    match (key(start), key(end), key(at.anchor)) {
        (Some(s), Some(e), Some(a)) => s <= a && a <= e,
        _ => false,
    }
}

/// Which text a pointer can select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aim {
    /// The text under it.
    Over,
    /// The text under it, or beside the text of a block the nearest of that block: a press.
    Press,
    /// The nearest text of the document: a drag.
    Nearest,
}

/// The text nearest to a press on `on`, which is no text: that of the element. `None` when a
/// press there starts no selection (on a link, which is dragged, a control or an image).
fn beside(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    runs: &[Run<'_>],
    on: Option<NodeId>,
    (x, y): (f32, f32),
) -> Option<usize> {
    let Some(on) = on else {
        return nearest_run(runs, x, y, |_| true);
    };
    let element = std::iter::once(on)
        .chain(doc.flat_ancestors(on))
        .find(|&n| doc.element(n).is_some())?;
    if styles
        .get(element)
        .is_some_and(|s| s.user_select == UserSelect::None)
    {
        return None;
    }
    for n in std::iter::once(element).chain(doc.flat_ancestors(element)) {
        let Some(e) = doc.element(n) else { continue };
        let taken = match e.name.as_str() {
            "a" | "area" => e.attr("href").is_some(),
            "button" | "select" | "input" | "textarea" | "img" | "svg" | "video" | "audio"
            | "canvas" | "iframe" | "object" | "embed" | "meter" | "progress" => true,
            _ => false,
        };
        if taken || e.attr("draggable") == Some("true") {
            return None;
        }
    }
    // On text that cannot be selected and lets the pointer through (`inert`).
    let on_text = |r: &Run<'_>| {
        (r.line.y..r.line.y + r.line.height).contains(&y)
            && (r.origin_x..r.origin_x + r.frag.width).contains(&x)
    };
    if runs.iter().any(|r| !r.selectable && on_text(r)) {
        return None;
    }
    // The runs of one text node, or of one parent, come in a row.
    let mut last = None;
    let inside = |r: &Run<'_>| {
        let parent = doc.flat_parent(r.node);
        match last {
            Some((p, inside)) if p == parent => inside,
            _ => {
                let inside = doc.flat_ancestors(r.node).any(|n| n == element);
                last = Some((parent, inside));
                inside
            }
        }
    };
    nearest_run(runs, x, y, inside).or_else(|| nearest_run(runs, x, y, |_| true))
}

/// What a pointer at the painted point `(x, y)` selects (see [`Aim`]). `clicks` is
/// 1 (a position), 2 (the word) or 3 (the block).
pub(crate) fn pick_selection(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
    region: Option<HitRegion>,
    point: (f32, f32),
    aim: Aim,
    clicks: u32,
) -> Option<Selection> {
    let (x, y) = point;
    let runs = collect_runs(doc, styles, tree);
    let over = || {
        let region = region?;
        runs.iter().position(|r| {
            r.selectable
                && r.len > 0
                && r.node == region.node
                && (r.origin_x - region.rect.x).abs() < 0.01
                && (r.line.y - region.rect.y).abs() < 0.01
        })
    };
    let hit = match aim {
        Aim::Over => over()?,
        Aim::Press => {
            let on = region.map(|r| r.node);
            over().or_else(|| beside(doc, styles, &runs, on, point))?
        }
        Aim::Nearest => nearest_run(&runs, x, y, |_| true)?,
    };
    let r = &runs[hit];
    if let Some(unit) = atomic_range(doc, styles, &runs, r.node) {
        return Some(unit);
    }
    let bx = boundaries(r.frag);
    let local = x - r.origin_x;
    let pos = TextPos {
        node: r.node,
        offset: r.start + nearest_boundary(&bx, local).min(r.len),
    };
    // After the end of a line there is no word.
    let past = !(0.0..=r.frag.width).contains(&local) && pos.offset == r.start + r.len;
    match clicks {
        2 if past && aim == Aim::Press => Some(Selection {
            anchor: pos,
            focus: pos,
        }),
        0 | 1 => Some(Selection {
            anchor: pos,
            focus: pos,
        }),
        2 => {
            // The node's text, with a space where a soft wrap dropped one (so that
            // words on different lines stay words); `map` gives each char's offset.
            let mut text = String::new();
            let mut map: Vec<Option<usize>> = Vec::new();
            let mut prev_line: Option<(usize, usize)> = None;
            for o in runs.iter().filter(|o| o.node == r.node) {
                let key = (o.block, o.line_no);
                if prev_line.is_some_and(|k| k != key)
                    && !text.ends_with(is_white)
                    && !o.frag.text.starts_with(is_white)
                {
                    text.push(' ');
                    map.push(None);
                }
                prev_line = Some(key);
                for (i, c) in o.frag.text.chars().enumerate() {
                    text.push(c);
                    map.push(Some(o.start + i));
                }
            }
            let want = r.start + char_at(&bx, local).min(r.len.saturating_sub(1));
            let at = map.iter().position(|m| *m == Some(want)).unwrap_or(0);
            let (s, e) = word_range(&text, at);
            let slice = map.get(s..e.min(map.len())).unwrap_or(&[]);
            let first = slice.iter().flatten().next().copied()?;
            let last = slice.iter().flatten().next_back().copied()?;
            Some(Selection {
                anchor: TextPos {
                    node: r.node,
                    offset: first,
                },
                focus: TextPos {
                    node: r.node,
                    offset: last + 1,
                },
            })
        }
        _ => {
            let dom = DomOrder::build(doc);
            let block = r.block;
            block_range(&runs, &dom, |o| o.block == block)
        }
    }
}

impl Page {
    /// Calls `f` with the layout the display list is built from (scrolled containers and sticky
    /// boxes applied), so positions match what was painted and hit tested.
    pub(crate) fn with_paint_tree<R>(&self, scroll_y: f32, f: impl FnOnce(&LayoutTree) -> R) -> R {
        let scrolled = (!self.offsets.is_empty())
            .then(|| lode_layout::apply_scroll(&self.layout, &self.offsets));
        let tree = scrolled.as_ref().unwrap_or(&self.layout);
        if self.has_viewport_effects {
            let at = lode_layout::Point {
                x: self.scroll_x,
                y: scroll_y,
            };
            f(&lode_layout::apply_sticky(tree, at))
        } else {
            f(tree)
        }
    }

    /// The mark of every fragment of the layout (by order of [`collect_runs`]) for the selection.
    fn compute_marks(&self) -> Vec<Option<TextSelection>> {
        let edited = crate::interaction::edit_selection(&self.document, &self.styles, &self.layout);
        if edited.is_none()
            && self.browsing.is_some()
            && let Some(s) = self.selection.filter(Selection::is_collapsed)
        {
            return self.caret_marks(s);
        }
        let Some(sel) = edited.or(self.selection) else {
            return Vec::new();
        };
        compute_marks(&self.document, &self.styles, &self.layout, sel)
    }

    /// Sets (or clears) the highlight marks of the layout from the selection; called before
    /// every display-list build.
    pub(crate) fn apply_selection_marks(&mut self) {
        if self.selection.is_none()
            && !self.selection_marked
            && self.document.edit_range().is_none()
        {
            return;
        }
        let marks = self.compute_marks();
        self.selection_marked = marks.iter().any(Option::is_some);
        apply_marks(&mut self.layout, &marks);
    }

    /// The text of the selection (see the module documentation).
    pub(crate) fn selection_text(&self) -> String {
        match self.selection {
            Some(sel) => selection_text(&self.document, &self.styles, &self.layout, sel),
            None => String::new(),
        }
    }

    /// All selectable text, document order first to last.
    fn select_all_range(&self) -> Option<Selection> {
        select_all_range(&self.document, &self.styles, &self.layout)
    }

    /// Whether the document selection is not collapsed and the text position under the viewport
    /// point (which must be over text) lies within it, ends included.
    pub(crate) fn selection_contains(&self, scroll_y: f32, x: f32, y: f32) -> bool {
        let Some(sel) = self.selection else {
            return false;
        };
        let (dx, dy) = (x + self.scroll_x, y + scroll_y);
        let region = self.hit_map.hit_scrolled(
            dx,
            dy,
            lode_layout::Point {
                x: self.scroll_x,
                y: scroll_y,
            },
        );
        self.with_paint_tree(scroll_y, |tree| {
            selection_contains(&self.document, &self.styles, tree, region, sel, dx, dy)
        })
    }

    /// What a pointer at the viewport point `(x, y)` (document y = `y + scroll_y`) selects.
    /// See [`Aim`] for which text counts. `clicks` is 1 (a position), 2 (the word) or 3 (the block).
    pub(crate) fn pick_selection(
        &self,
        scroll_y: f32,
        x: f32,
        y: f32,
        aim: Aim,
        clicks: u32,
    ) -> Option<Selection> {
        let (dx, dy) = (x + self.scroll_x, y + scroll_y);
        let region = if aim != Aim::Nearest {
            self.hit_map.hit_scrolled(
                dx,
                dy,
                lode_layout::Point {
                    x: self.scroll_x,
                    y: scroll_y,
                },
            )
        } else {
            None
        };
        self.with_paint_tree(scroll_y, |tree| {
            pick_selection(
                &self.document,
                &self.styles,
                tree,
                region,
                (dx, dy),
                aim,
                clicks,
            )
        })
    }
}

/// The outermost contiguous element with the used value 'all'. Text
/// nodes of a subtree form a contiguous interval in DomOrder, so we
/// need no ancestor walk for every fragment of a long selection.
fn atomic_range(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    runs: &[Run<'_>],
    node: NodeId,
) -> Option<Selection> {
    let root = doc
        .flat_ancestors(node)
        .take_while(|&n| {
            styles
                .get(n)
                .is_some_and(|s| s.user_select == UserSelect::All)
        })
        .last()?;
    if doc.edit_host(node).is_some() {
        return None;
    }
    let dom = DomOrder::build(doc);
    let mut ordinals = doc
        .flat_descendants(root)
        .filter_map(|n| dom.order.get(&n).copied());
    let first = ordinals.next()?;
    let last = ordinals.last().unwrap_or(first);
    block_range(runs, &dom, |r| {
        dom.order
            .get(&r.node)
            .is_some_and(|n| (first..=last).contains(n))
    })
}

/// The first and last selectable chars (document order) of the runs `keep` accepts.
fn block_range(
    runs: &[Run<'_>],
    dom: &DomOrder,
    keep: impl Fn(&Run<'_>) -> bool,
) -> Option<Selection> {
    let mut first: Option<((usize, usize), TextPos)> = None;
    let mut last: Option<((usize, usize), TextPos)> = None;
    for r in runs.iter().filter(|r| r.selectable && r.len > 0 && keep(r)) {
        let Some(&o) = dom.order.get(&r.node) else {
            continue;
        };
        let s = (
            (o, r.start),
            TextPos {
                node: r.node,
                offset: r.start,
            },
        );
        let e = (
            (o, r.start + r.len),
            TextPos {
                node: r.node,
                offset: r.start + r.len,
            },
        );
        if first.is_none_or(|f| s.0 < f.0) {
            first = Some(s);
        }
        if last.is_none_or(|l| e.0 > l.0) {
            last = Some(e);
        }
    }
    Some(Selection {
        anchor: first?.1,
        focus: last?.1,
    })
}

/// The selectable run that `counts` closest to the document point: by vertical distance to its line, then by
/// horizontal distance to the fragment.
pub(crate) fn nearest_run<'a>(
    runs: &[Run<'a>],
    x: f32,
    y: f32,
    mut counts: impl FnMut(&Run<'a>) -> bool,
) -> Option<usize> {
    let mut best: Option<(usize, f32, f32)> = None;
    for (i, r) in runs.iter().enumerate() {
        if !r.selectable || r.len == 0 {
            continue;
        }
        let (top, bottom) = (r.line.y, r.line.y + r.line.height);
        let dy = if y < top {
            top - y
        } else if y > bottom {
            y - bottom
        } else {
            0.0
        };
        let (left, right) = (r.origin_x, r.origin_x + r.frag.width);
        let dx = if x < left {
            left - x
        } else if x > right {
            x - right
        } else {
            0.0
        };
        if !(dy.is_finite() && dx.is_finite()) {
            continue;
        }
        if best.is_none_or(|(_, by, bx)| (dy, dx) < (by, bx)) && counts(r) {
            best = Some((i, dy, dx));
        }
    }
    best.map(|b| b.0)
}

impl View {
    /// The selected text, as the user would copy it (see the `selection` module documentation
    /// for how blocks, line breaks and white space are written); empty without a selection.
    pub fn selected_text(&self) -> String {
        if let Some(text) = self.field_selected_text() {
            return text;
        }
        let Some(page) = self.page.as_ref() else {
            return String::new();
        };
        if page.selection.is_some_and(|s| !s.is_collapsed()) {
            return page.selection_text();
        }
        let Some(path) = page.subframes.selection_path() else {
            return String::new();
        };
        page.subframes.selection_text_at(&path).unwrap_or_default()
    }

    /// Whether some text is selected (a collapsed selection is not).
    pub fn has_selection(&self) -> bool {
        if self.field_selected_text().is_some() {
            return true;
        }
        self.page.as_ref().is_some_and(|p| {
            p.selection.is_some_and(|s| !s.is_collapsed()) || p.subframes.has_selection()
        })
    }

    /// The iframes down to the document that has a selection or the focus (the page's when
    /// neither does; `None` is the page).
    fn selection_target(&self) -> Option<Vec<NodeId>> {
        let page = self.page.as_ref()?;
        if page.selection.is_some() {
            return None;
        }
        if let Some(path) = page.subframes.selection_target_path() {
            return Some(path);
        }
        if page.document.focus().is_some() {
            return None;
        }
        page.subframes.focused_position().map(|(path, _)| path)
    }

    /// Selects all selectable text of the document that has a selection or the focus (the
    /// page's when neither does).
    pub fn select_all(&mut self) {
        let target = self.selection_target();
        let sel = match (&target, self.page.as_ref()) {
            (None, Some(page)) => page.select_all_range(),
            (Some(path), Some(page)) => page.subframes.select_all_range(path),
            _ => None,
        };
        self.set_selection_target(target.as_deref(), sel);
    }

    /// Removes the selection of the page and of every frame's document.
    pub fn clear_selection(&mut self) {
        self.selection_release(PointerButton::Primary);
        self.set_selection_target(None, None);
    }

    /// Makes `new` the selection of the frame at `path` (the page's when `None`) and clears the
    /// selection of every other document; repaints if a highlight changed.
    fn set_selection_target(&mut self, frame: Option<&[NodeId]>, new: Option<Selection>) {
        let shown = |s: Option<Selection>| s.is_some_and(|s| !s.is_collapsed());
        let scroll_y = self.scroll_y;
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let old_page = shown(page.selection);
        let old_frames = page.subframes.has_selection();
        let mut changed = false;
        match frame {
            None => {
                if page.selection != new {
                    page.selection = new;
                    changed = true;
                }
                changed |= page.subframes.clear_selection();
            }
            Some(path) => {
                if page.selection.is_some() {
                    page.selection = None;
                    changed = true;
                }
                changed |= page.subframes.set_selection(path, new);
            }
        }
        if shown(new) {
            // One selection at a time: a document's replaces a form field's.
            page.document.clear_control_anchors();
        }
        let new_page = shown(page.selection);
        let new_frames = page.subframes.has_selection();
        if let Some(mode) = &mut page.browsing {
            *mode = Browsing::default();
        }
        // An existing highlight can grow, shrink or reverse without
        // ever passing through a collapsed range.
        let repaint = changed
            && (page.browsing.is_some() || old_page || new_page || old_frames || new_frames);
        if repaint {
            page.rebuild_paint(scroll_y);
            self.counters.display_list_builds += 1;
            self.invalidate_frame();
        }
    }

    /// A primary press: starts a selection in the page or in a frame's document (a word or block
    /// selection on a double or triple click); a press that starts none clears every document's.
    /// Called by the pointer module for every press.
    pub(crate) fn selection_press(
        &mut self,
        x: f32,
        y: f32,
        button: PointerButton,
        target: Option<&crate::pointer::Target>,
        extend: bool,
    ) {
        if button != PointerButton::Primary {
            return;
        }
        let scroll_y = self.scroll_y;
        let size = self.viewport.css_size();
        let inside = x.is_finite()
            && y.is_finite()
            && x >= 0.0
            && y >= 0.0
            && x < size.width
            && y < size.height;
        // A press in a text field belongs to the field (see the `forms` module).
        let in_field = self.press_in_text_field(x, y);
        let frame = target.and_then(|t| {
            t.frame
                .as_ref()
                .map(|f| (t.element, t.local, f.path.as_slice()))
        });
        // An explicitly cleared range breaks a multi-click selection.
        // Leave the physical click count intact for forms and DOM events.
        let previous = self.page.as_ref().and_then(|page| match frame {
            Some((_, _, path)) => page.subframes.selection_at_path(path),
            None => page.selection,
        });
        let clicks = if extend || previous.is_none() {
            1
        } else {
            self.click_count()
        };
        let mut picked: Option<(Option<Vec<NodeId>>, Selection)> = None;
        if inside
            && !in_field
            && let Some(page) = self.page.as_ref()
        {
            picked = match frame {
                Some((iframe, local, _)) => page
                    .subframes
                    .selection_pick(iframe, local, Aim::Press, clicks)
                    .map(|(path, sel)| (Some(path), sel)),
                None => page
                    .pick_selection(scroll_y, x, y, Aim::Press, clicks)
                    .map(|sel| (None, sel)),
            };
        }
        if extend
            && let Some((path, sel)) = &mut picked
            && let Some(old) = previous
            && let Some(page) = &self.page
        {
            let doc = path
                .as_deref()
                .and_then(|path| page.subframes.frame_at(path))
                .map_or(&page.document, |f| f.document());
            *sel = extend_drag(doc, old, None, *sel);
        }
        self.sel_input.dragging = picked.is_some();
        let (path, sel) = match &picked {
            Some((path, sel)) => (path.clone(), Some(*sel)),
            None => (None, None),
        };
        self.sel_input.unit = sel
            .filter(|s| !extend && !s.is_collapsed())
            .map(|s| (clicks, s));
        self.sel_input.frame_drag = path.clone();
        self.set_selection_target(path.as_deref(), sel);
    }

    /// The pointer moved: extends the selection while a press that started one is held. A drag that
    /// started in a frame's document stops extending when the pointer leaves that frame (a
    /// documented simplification).
    pub(crate) fn selection_drag(&mut self, x: f32, y: f32) {
        let previous = self.sel_input.edge.take();
        if !self.sel_input.dragging || !(x.is_finite() && y.is_finite()) {
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let unit = self.sel_input.unit;
        let clicks = unit.map_or(1, |(n, _)| n);
        if let Some(path) = self.sel_input.frame_drag.clone() {
            let Some(target) = self.pointer_target(x, y) else {
                return;
            };
            let Some(frame) = target.frame.as_ref() else {
                return;
            };
            if frame.path != path {
                return;
            }
            let Some((px, py)) = page.subframes.point_in_frame(&path, target.local) else {
                return;
            };
            let Some(current) = page.subframes.selection_at_path(&path) else {
                return;
            };
            let Some(to) = page
                .subframes
                .pick_selection_at(&path, (px, py), Aim::Nearest, clicks)
            else {
                return;
            };
            let Some(frame) = page.subframes.frame_at(&path) else {
                return;
            };
            let next = extend_drag(frame.document(), current, unit, to);
            self.set_selection_target(Some(&path), Some(next));
            return;
        }
        let Some(current) = page.selection else {
            return;
        };
        let Some(to) = page.pick_selection(self.scroll_y, x, y, Aim::Nearest, clicks) else {
            return;
        };
        let next = extend_drag(&page.document, current, unit, to);
        self.set_selection_target(None, Some(next));
        let size = self.viewport.css_size();
        if !self.hidden
            && (0.0..size.width).contains(&x)
            && (0.0..size.height).contains(&y)
            && edge_step(y, size.height).is_some()
        {
            if previous.is_none() {
                self.wake();
            }
            self.sel_input.edge = Some(EdgeScroll {
                x,
                y,
                due: previous.and_then(|s| s.due),
            });
        }
    }

    /// Auto-scroll only a top-document text drag inside the vertical
    /// edge bands. One step per pump, even after a delayed wakeup.
    pub(crate) fn selection_tick(&mut self, now: Instant) -> Option<Instant> {
        let edge = self.sel_input.edge.take()?;
        let size = self.viewport.css_size();
        if self.hidden
            || self.page.as_ref()?.selection.is_none()
            || edge.x >= size.width
            || edge.y >= size.height
        {
            return None;
        }
        let delta = edge_step(edge.y, size.height)?;
        let (x, y) = (edge.x, edge.y);
        let due = edge.due;
        self.sel_input.edge = Some(edge);
        if let Some(due) = due {
            if now < due {
                return Some(due);
            }
            let before = self.scroll_y;
            self.scroll_page_by(delta);
            if before == self.scroll_y {
                self.sel_input.pause_scroll();
                return None;
            }
            self.selection_drag(x, y);
        }
        let wake = now.checked_add(crate::script_loop::FRAME_INTERVAL)?;
        self.sel_input.edge.as_mut()?.due = Some(wake);
        Some(wake)
    }

    /// Count primary presses even when a listener cancels selection or focus.
    pub(crate) fn count_press(&mut self, x: f32, y: f32) {
        let now = Instant::now();
        let clicks = match self.sel_input.last_press {
            Some((t, px, py, n))
                if now.duration_since(t) <= MULTI_CLICK_TIME
                    && (x - px).abs() <= MULTI_CLICK_SLOP
                    && (y - py).abs() <= MULTI_CLICK_SLOP =>
            {
                n % 3 + 1
            }
            _ => 1,
        };
        self.sel_input.last_press = Some((now, x, y, clicks));
    }

    /// The number of presses in a row the last primary press made (1 when there was none).
    pub(crate) fn click_count(&self) -> u32 {
        self.sel_input.last_press.map_or(1, |p| p.3)
    }

    /// A button went up.
    pub(crate) fn selection_release(&mut self, button: PointerButton) {
        if button == PointerButton::Primary {
            self.sel_input.dragging = false;
            self.sel_input.unit = None;
            self.sel_input.pause_scroll();
            self.sel_input.frame_drag = None;
        }
    }

    /// Ctrl or Meta + A and + C. Returns whether the key was taken.
    pub(crate) fn selection_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        if self.caret_browsing()
            && self.frame_key_target().is_none()
            && self.caret_key(key, modifiers)
        {
            return true;
        }
        if !(modifiers.ctrl || modifiers.meta) || modifiers.alt || modifiers.shift {
            return false;
        }
        match key {
            Key::Char(c) if c.eq_ignore_ascii_case(&'a') => {
                self.select_all();
                true
            }
            Key::Char(c) if c.eq_ignore_ascii_case(&'c') => {
                let text = self.selected_text();
                if !text.is_empty() {
                    self.events.push_back(ViewEvent::CopyRequested { text });
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_layout::Point;
    use lode_text::ShapedGlyph;

    fn glyph(cluster: u32, adv: f32) -> ShapedGlyph {
        ShapedGlyph {
            font: lode_text::FontId(0),
            glyph_id: 1,
            cluster,
            x_advance: adv,
            x_offset: 0.0,
            y_offset: 0.0,
        }
    }

    fn fragment(text: &str, glyphs: Vec<ShapedGlyph>) -> TextFragment {
        let width = glyphs.iter().map(|g| g.x_advance).sum();
        TextFragment {
            node: Document::new().create_text("x"),
            text: text.into(),
            font: lode_text::FontId(0),
            font_size: 16.0,
            color: Color::BLACK,
            stroke_width: 0.0,
            stroke_color: Color::BLACK,
            paint_order: lode_css::PaintOrder::default(),
            font_palette: Default::default(),
            origin: Point { x: 0.0, y: 0.0 },
            glyphs: glyphs.into(),
            width,
            decorations: Vec::new(),
            shadows: Vec::new(),
            opacity: 1.0,
            visible: true,
            hittable: true,
            skew: 0.0,
            emphasis: None,
            selection: None,
            find: Vec::new(),
            custom: None,
            option_selected: false,
            option_hovered: false,
            vertical: None,
        }
    }

    #[test]
    fn boundaries_of_left_to_right_text() {
        let f = fragment("abc", vec![glyph(0, 10.0), glyph(1, 20.0), glyph(2, 10.0)]);
        assert_eq!(boundaries(&f), vec![0.0, 10.0, 30.0, 40.0]);
    }

    #[test]
    fn boundaries_of_right_to_left_text_fall() {
        // Visual order: the last char first.
        let f = fragment("abc", vec![glyph(2, 10.0), glyph(1, 20.0), glyph(0, 10.0)]);
        assert_eq!(boundaries(&f), vec![40.0, 30.0, 10.0, 0.0]);
    }

    #[test]
    fn boundaries_split_a_ligature_cluster_evenly() {
        // "fi" shaped as one glyph of 20 px, then "x".
        let f = fragment("fix", vec![glyph(0, 20.0), glyph(2, 10.0)]);
        assert_eq!(boundaries(&f), vec![0.0, 10.0, 20.0, 30.0]);
    }

    #[test]
    fn boundaries_use_char_not_byte_offsets() {
        // 'é' is two bytes: the second glyph's cluster is byte 2.
        let f = fragment("éa", vec![glyph(0, 10.0), glyph(2, 10.0)]);
        assert_eq!(boundaries(&f), vec![0.0, 10.0, 20.0]);
    }

    #[test]
    fn boundaries_without_glyphs_spread_the_width() {
        let mut f = fragment("ab", vec![]);
        f.width = 20.0;
        assert_eq!(boundaries(&f), vec![0.0, 10.0, 20.0]);
        assert_eq!(boundaries(&fragment("", vec![])), vec![0.0]);
    }

    #[test]
    fn hit_to_offset_picks_the_nearest_boundary() {
        let bx = [0.0, 10.0, 30.0, 40.0];
        assert_eq!(nearest_boundary(&bx, -5.0), 0);
        assert_eq!(nearest_boundary(&bx, 4.9), 0);
        assert_eq!(nearest_boundary(&bx, 5.1), 1);
        assert_eq!(nearest_boundary(&bx, 19.0), 1);
        assert_eq!(nearest_boundary(&bx, 21.0), 2);
        assert_eq!(nearest_boundary(&bx, 99.0), 3);
        // Falling boundaries (right to left).
        let rtl = [40.0, 30.0, 10.0, 0.0];
        assert_eq!(nearest_boundary(&rtl, 39.0), 0);
        assert_eq!(nearest_boundary(&rtl, 1.0), 3);
    }

    #[test]
    fn char_at_finds_the_cell_under_the_point() {
        let bx = [0.0, 10.0, 30.0, 40.0];
        assert_eq!(char_at(&bx, 0.0), 0);
        assert_eq!(char_at(&bx, 9.9), 0);
        assert_eq!(char_at(&bx, 10.0), 1);
        assert_eq!(char_at(&bx, 35.0), 2);
        assert_eq!(char_at(&bx, 400.0), 2);
        assert_eq!(char_at(&bx, -4.0), 0);
        let rtl = [40.0, 30.0, 10.0, 0.0];
        assert_eq!(char_at(&rtl, 35.0), 0);
        assert_eq!(char_at(&rtl, 5.0), 2);
        assert_eq!(char_at(&[0.0], 3.0), 0);
    }

    #[test]
    fn word_ranges_follow_uax29() {
        let t = "hello  big-world 42";
        assert_eq!(word_range(t, 0), (0, 5));
        assert_eq!(word_range(t, 4), (0, 5));
        assert_eq!(word_range(t, 5), (5, 7));
        assert_eq!(word_range(t, 7), (7, 10));
        assert_eq!(word_range(t, 10), (10, 11));
        assert_eq!(word_range(t, 12), (11, 16));
        assert_eq!(word_range(t, 99), (17, 19));
        assert_eq!(word_range("", 0), (0, 0));
        // Chars, not bytes.
        assert_eq!(word_range("é ab", 2), (2, 4));
    }
}
