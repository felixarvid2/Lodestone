//! Reuse of the layout of whole subtrees, whatever formatting contexts are in them.
//!
//! [`crate::block_cache`] keeps plain blocks. Pages of today are flex and grid containers inside
//! each other: there a change anywhere lays every item of every ancestor out again, several times
//! each (to measure it, then at its final size). Here the result of laying one box out is kept
//! under everything it depends on: what the subtree holds, as a [`Mark`], and the arguments.
//!
//! **The mark** of a box is a 128-bit keyed hash of its whole subtree: kinds, nodes, styles,
//! texts, images, markers, out-of-flow boxes and the attributes table layout and `details` read.
//! All marks of a box tree are made in one walk before layout ([`Store::begin`]), but for those in
//! the boxes that box generation took from the last pass ([`crate::box_reuse`]). A style counts by a
//! number that is given to one style value of a place and never again ([`Styles`]), so styles
//! need no hashing and an address used again cannot be mistaken for the old one. What layout
//! reads that is not in the mark makes the box, and all around it, unmarked: vertical writing
//! modes, `::first-line`, collapsed table borders and anchor positioning.
//!
//! **What layout does besides its result** is take from the budgets of the pass
//! ([`Spent`]). A hit takes the same, and is refused when that much is not left. Tree-order keys
//! of a subtree move together when something before it is added or removed: a hit moves them.
//!
//! **Which boxes are kept**: one whose subtree is at least twice the largest already kept inside
//! it, so a document costs its size times the logarithm of its depth at most, and every small
//! one. The rest is made from kept parts. But a page that reads its layout after each small change
//! asks for the same large parts every time, often one box in another: what an earlier pass made
//! and did not keep only for that is kept when it is made again, the outermost of such boxes.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use lode_css::{PositionArea, SharedStyle};
use lode_dom::{Document, NodeId};

use crate::{
    LayoutBox, Lines,
    block::{Adjoin, BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Flow},
    box_gen::{BoxContent, BoxExtra, BoxNode, InlineItem},
    intrinsic::Intrinsic,
    list::MarkerSpec,
    text_system::TextSystem,
};

/// The fewest boxes and inline items a kept subtree has.
const MIN_WEIGHT: u32 = 4;
/// A subtree up to this weight is kept whatever is kept inside it.
const SMALL: u32 = 16;
/// Most kept subtrees, and most memory they may use (estimated).
const MAX_KEPT: usize = 16_384;
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// What one box or inline item of a kept layout is charged, with its style, lines and glyphs.
const ITEM_BYTES: usize = size_of::<LayoutBox>() + 512;

/// A keyed 128-bit hash made of words. The keys are random per cache, so a page cannot look for
/// two inputs with one result.
#[derive(Clone, Copy)]
struct Hash {
    a: u64,
    b: u64,
}

fn fold(x: u64, y: u64) -> u64 {
    let p = u128::from(x) * u128::from(y);
    (p as u64) ^ ((p >> 64) as u64)
}

/// The hasher of maps by an address or a [`Hash`]: neither is a page's choice.
#[derive(Clone, Copy, Default)]
struct Fold(u64);
type Folded = std::hash::BuildHasherDefault<Fold>;

impl std::hash::Hasher for Fold {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }
    fn write_u64(&mut self, w: u64) {
        self.0 = fold(self.0 ^ w ^ 0x9e37_79b9_7f4a_7c15, 0xd6e8_feb8_6659_fd93);
    }
    fn write_usize(&mut self, w: usize) {
        self.write_u64(w as u64);
    }
    fn write_u128(&mut self, w: u128) {
        self.write_u64(w as u64);
    }
}

impl Hash {
    fn word(&mut self, w: u64) {
        self.a = fold(self.a ^ w, 0x9e37_79b9_7f4a_7c15);
        self.b = fold(self.b ^ w.rotate_left(32), 0xd6e8_feb8_6659_fd93);
    }
    fn float(&mut self, f: f32) {
        self.word(u64::from(f.to_bits()));
    }
    fn option(&mut self, f: Option<f32>) {
        self.word(f.map_or(1 << 32, |f| u64::from(f.to_bits())));
    }
    fn node(&mut self, n: Option<NodeId>) {
        match n {
            Some(n) => self.word(((n.index() as u64) << 32) | u64::from(n.generation())),
            None => self.word(u64::MAX),
        }
    }
    fn text(&mut self, s: &str) {
        self.word(s.len() as u64);
        let (words, rest) = s.as_bytes().as_chunks::<8>();
        for w in words {
            self.word(u64::from_le_bytes(*w));
        }
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        self.word(u64::from_le_bytes(last));
    }
    fn end(self) -> [u64; 2] {
        [
            fold(self.a ^ self.b.rotate_left(32), 0x9e37_79b9_7f4a_7c15),
            fold(self.b, 0xd6e8_feb8_6659_fd93),
        ]
    }
}

/// What is known of the subtree of a box before it is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark {
    /// The halves of the hash. Both 0: the layout depends on something else too.
    key: [u64; 2],
    /// 0: nothing is known.
    weight: u32,
    /// The first tree-order key in the subtree (0: there is none).
    order: u32,
}

impl Mark {
    /// Of a box that comes from the last pass: it is to be marked again, as what is around it can
    /// have written to it, but what is in it has the marks of then and is as it was.
    pub(crate) const KEPT: Mark = Mark {
        key: [0; 2],
        weight: u32::MAX,
        order: 0,
    };

    fn key(&self) -> Option<u128> {
        let [a, b] = self.key;
        (self.key != [0; 2]).then_some((u128::from(a) << 64) | u128::from(b))
    }

    /// See [`BoxNode::move_keys`].
    pub(crate) fn move_keys(&mut self, by: u32) {
        if self.order != 0 {
            self.order = self.order.wrapping_add(by);
        }
    }
}

/// The numbers of the styles of the last box trees.
#[derive(Default)]
struct Styles {
    by_address: HashMap<usize, Known, Folded>,
    /// The last style of each place: its element, and which style there it was.
    by_place: HashMap<(NodeId, u32), usize, lode_dom::NodeHashing>,
    next: u64,
}

struct Known {
    /// Holds the allocation, so no other style takes the address.
    style: SharedStyle,
    number: u64,
    pass: u64,
}

impl Styles {
    /// The number of `style`, the `seq`-th style that needed one for `node`.
    fn number(&mut self, style: &SharedStyle, node: NodeId, seq: &mut u32, pass: u64) -> u64 {
        *seq += 1;
        let place = (node, *seq);
        let address = style.address();
        if let Some(k) = self.by_address.get_mut(&address) {
            k.pass = pass;
            return k.number;
        }
        let number = if let Some((parent, key)) = style.derivation() {
            let n = self.number(parent, node, seq, pass);
            fold(n ^ 0xa076_1d64_78bd_642f, (key << 1) | 1)
        } else {
            // A new allocation: often of a style equal to the one that was here before.
            let before = self
                .by_place
                .insert(place, address)
                .and_then(|a| self.by_address.get(&a))
                .filter(|k| k.style == *style)
                .map(|k| k.number);
            before.unwrap_or_else(|| {
                self.next += 1;
                self.next
            })
        };
        // Held here, a derived style is also there for the next box tree.
        self.by_address.insert(
            address,
            Known {
                style: style.clone(),
                number,
                pass,
            },
        );
        number
    }
}

/// The budgets of a pass, and what one layout took from them.
#[derive(Clone, Copy, Debug)]
struct Spent([usize; 9]);

impl Spent {
    fn cells<'e, T>(engine: &'e BlockLayout<'_, T>) -> [&'e Cell<usize>; 9] {
        [
            &engine.flex_budget,
            &engine.flex_relayout_work,
            &engine.grid_relayout_work,
            &engine.grid_track_budget,
            &engine.inline_box_budget,
            &engine.position_try_layouts,
            &engine.float_relayouts,
            &engine.block_layouts,
            &engine.abs_count,
        ]
    }
    /// The first seven count down to 0.
    const DOWN: usize = 7;

    fn now<T>(engine: &BlockLayout<'_, T>) -> Self {
        Spent(Self::cells(engine).map(Cell::get))
    }
    /// What was taken since `before`; `None` when a budget ran out.
    fn since<T>(before: Spent, engine: &BlockLayout<'_, T>) -> Option<Spent> {
        let now = Self::now(engine).0;
        if now[..Self::DOWN].contains(&0) {
            return None;
        }
        let mut out = [0; 9];
        for (i, o) in out.iter_mut().enumerate() {
            *o = now[i].abs_diff(before.0[i]);
        }
        Some(Spent(out))
    }
    /// Takes it again, when more than that is left.
    fn again<T>(&self, engine: &BlockLayout<'_, T>) -> bool {
        let cells = Self::cells(engine);
        let left = |i: usize| cells[i].get() > self.0[i];
        if !(0..Self::DOWN).all(left) || cells[8].get() + self.0[8] >= crate::block::MAX_ABS_BOXES {
            return false;
        }
        for (i, c) in cells.iter().enumerate() {
            c.set(if i < Self::DOWN {
                c.get() - self.0[i]
            } else {
                c.get().saturating_add(self.0[i])
            });
        }
        true
    }
}

struct Kept {
    layout: LayoutBox,
    baseline: Option<f32>,
    first_baseline: Option<f32>,
    last_baseline: Option<f32>,
    margin_out: CollapsedMargin,
    collapsed_through: bool,
    spent: Spent,
    order: u32,
    weight: u32,
    /// The subtrees kept inside this one: they stay as long as it does, for the pass where
    /// something in it changes.
    inside: Vec<u128>,
    pass: u64,
}

/// A layout being made, to be kept.
struct Open {
    key: u128,
    mark: Mark,
    before: Spent,
    anchors: usize,
    /// The pass before made it too, and no layout around it that is being made is such.
    again: bool,
    /// [`Store::largest`] before it, and the length of [`Store::log`].
    largest: u32,
    log: usize,
}

/// What [`BlockLayout::begin_subtree`] found.
pub(crate) enum Begun<'b> {
    /// It cannot be kept.
    No,
    Hit(Box<BlockResult<'b>>),
    Open,
}

/// What [`BlockLayout::kept_intrinsic`] found.
pub(crate) enum KeptWidths {
    No,
    Open,
    Found(Intrinsic),
}

/// The content widths of a box, and what measuring them took.
struct Widths {
    widths: Intrinsic,
    spent: Spent,
    pass: u64,
}

/// The kept subtrees, between passes, and the state of the running pass.
#[derive(Default)]
pub(crate) struct Store {
    kept: HashMap<u128, Kept, Folded>,
    weight: usize,
    /// The content widths of boxes. They are small, so they stay until there are many: a
    /// kept subtree is not measured, and what is in it is needed again when it changes.
    intrinsics: HashMap<u128, Widths, Folded>,
    /// The boxes being measured, to be kept.
    measuring: Vec<(u128, Spent)>,
    styles: Styles,
    seed: (u64, u64),
    pass: u64,
    /// The viewport the marks are for.
    viewport: (f32, f32),
    /// How many styles and layouts there were when those that are not used were dropped last.
    styles_left: usize,
    kept_left: usize,
    open: Vec<Open>,
    /// The subtrees kept or hit since the innermost layout being made began.
    log: Vec<u128>,
    /// The largest weight kept or hit since then.
    largest: u32,
    /// What this pass and the one before made and did not keep, only for what was kept inside.
    left: HashSet<u128, Folded>,
    left_before: HashSet<u128, Folded>,
    /// Whether a layout being made is one that the pass before made too.
    in_again: bool,
    pub(crate) hits: u64,
}

impl Store {
    /// Starts a pass over the box tree `roots`: marks every box.
    pub(crate) fn begin(
        &mut self,
        doc: &Document,
        styles: &lode_css::StyledDocument,
        roots: &[&BoxNode],
        viewport: (f32, f32),
        images: &crate::ImageMap,
    ) {
        if self.seed == (0, 0) {
            use std::hash::BuildHasher;
            let random = std::hash::RandomState::new();
            self.seed = (random.hash_one(1u8), random.hash_one(2u8));
        }
        self.pass += 1;
        self.log.clear();
        self.open.clear();
        self.measuring.clear();
        self.largest = 0;
        self.in_again = false;
        self.left_before = std::mem::take(&mut self.left);
        let trust = self.viewport == viewport;
        self.viewport = viewport;
        for root in roots {
            self.mark(doc, styles, images, root, trust);
            // The marks that were taken over are what they would be.
            #[cfg(debug_assertions)]
            {
                let was = marks_in(root);
                self.mark(doc, styles, images, root, false);
                let now = marks_in(root);
                assert!(was == now, "a kept box has the mark of another");
            }
        }
    }

    /// Ends the pass. When there are many new ones, what neither this pass nor the one before used
    /// is dropped.
    pub(crate) fn finish(&mut self) {
        self.log.clear();
        if self.kept.len() > self.kept_left + (self.kept_left / 4).max(64)
            || self.kept.len() >= MAX_KEPT
            || self.weight > MAX_BYTES / ITEM_BYTES / 2
        {
            self.drop_kept();
        }
        let pass = self.pass;
        if self.intrinsics.len() > MAX_KEPT {
            self.intrinsics.retain(|_, k| k.pass + 1 >= pass);
        }
        let styles = &mut self.styles;
        if styles.by_address.len() > self.styles_left + (self.styles_left / 4).max(256) {
            // The boxes of a kept box are not marked again, but hold their styles.
            (styles.by_address).retain(|_, k| k.pass + 1 >= pass || !k.style.is_only_one());
            let known = &styles.by_address;
            styles.by_place.retain(|_, a| known.contains_key(a));
            self.styles_left = known.len();
        }
    }

    fn drop_kept(&mut self) {
        let pass = self.pass;
        let recent = |k: &Kept| k.pass + 1 >= pass;
        let mut work: Vec<u128> = Vec::new();
        for k in self.kept.values().filter(|k| recent(k)) {
            work.extend(&k.inside);
        }
        while let Some(key) = work.pop() {
            if let Some(k) = self.kept.get_mut(&key)
                && !recent(k)
            {
                k.pass = pass;
                work.extend(&k.inside);
            }
        }
        let mut weight = 0;
        self.kept.retain(|_, k| {
            weight += if recent(k) { k.weight as usize } else { 0 };
            recent(k)
        });
        self.weight = weight;
        self.kept_left = self.kept.len();
    }

    /// Marks `root` and what is in it. `trust`: the marks in a box that is [`Mark::KEPT`] hold.
    fn mark(
        &mut self,
        doc: &Document,
        styles: &lode_css::StyledDocument,
        images: &crate::ImageMap,
        root: &BoxNode,
        trust: bool,
    ) {
        /// How a box is in its parent.
        #[derive(Clone, Copy)]
        enum Place {
            Child,
            Atomic(usize, bool),
            Abs(usize),
        }
        struct Visit<'b> {
            /// The parent's index.
            parent: usize,
            place: Place,
            /// The index of the nearest box of an element.
            around: usize,
            b: &'b BoxNode,
            /// Whether it has its mark.
            marked: bool,
        }
        let mut boxes: Vec<Visit> = Vec::new(); // Pre-order.
        let mut stack = vec![Visit {
            parent: usize::MAX,
            place: Place::Child,
            around: 0,
            b: root,
            marked: false,
        }];
        while let Some(mut v) = stack.pop() {
            let b = v.b;
            let at = boxes.len();
            if b.node.is_some() {
                v.around = at;
            }
            let around = v.around;
            let marked = v.marked;
            boxes.push(v);
            if marked {
                continue;
            }
            let marked = trust && b.mark.get() == Mark::KEPT;
            let below = |place, b| Visit {
                parent: at,
                place,
                around,
                b,
                marked,
            };
            match &b.content {
                BoxContent::Blocks(kids) => {
                    stack.extend(kids.iter().map(|k| below(Place::Child, k)));
                }
                BoxContent::Inline(items) => {
                    for (i, item) in items.iter().enumerate() {
                        if let InlineItem::Atomic(a) = item {
                            stack.push(below(Place::Atomic(i, a.wrap), &a.node));
                        }
                    }
                }
            }
            stack.extend((b.abs.iter()).map(|a| below(Place::Abs(a.anchor), &a.node)));
        }
        struct Making {
            hash: Hash,
            known: bool,
            weight: u32,
            order: u32,
        }
        let empty = Hash {
            a: self.seed.0,
            b: self.seed.1,
        };
        let mut open: Vec<Making> = Vec::with_capacity(boxes.len());
        // How many styles of each element needed a number so far, so that a place is found again.
        let mut seqs = vec![0; boxes.len()];
        for v in &boxes {
            let (around, b) = (v.around, v.b);
            let node = boxes[around].b.node.unwrap_or(doc.root());
            let mut o = Making {
                hash: empty,
                known: true,
                weight: 1,
                order: 0,
            };
            if v.marked {
                open.push(o);
                continue;
            }
            o.hash.float(self.viewport.0);
            o.hash.float(self.viewport.1);
            self.own(
                doc,
                styles,
                images,
                node,
                &mut seqs[around],
                b,
                &mut o.hash,
                &mut o.known,
            );
            if let BoxContent::Inline(items) = &b.content {
                o.weight += items.len() as u32;
            }
            open.push(o);
        }
        // Children end before their parent does.
        for (at, v) in boxes.iter().enumerate().rev() {
            if !v.marked {
                let first = open[at].order;
                let own = v.b.order.key;
                let order = if own != 0 { own } else { first };
                let o = &mut open[at];
                // Tree-order keys count by their distances, from one box to the next.
                o.hash.word(apart(first, order));
                o.hash
                    .word(u64::from(first == 0) | (u64::from(own == 0) << 1));
                let key = if o.known { o.hash.end() } else { [0; 2] };
                v.b.mark.set(Mark {
                    key,
                    // Not that of `KEPT`.
                    weight: o.weight.min(u32::MAX - 1),
                    order,
                });
            }
            let mark = v.b.mark.get();
            let Mark { weight, order, .. } = mark;
            let place = v.place;
            if let Some(p) = open.get_mut(v.parent) {
                match mark.key {
                    [0, 0] => p.known = false,
                    [a, b] => {
                        p.hash.word(b);
                        p.hash.word(a);
                    }
                }
                match place {
                    Place::Child => p.hash.word(1),
                    Place::Atomic(i, wrap) => {
                        p.hash.word(2 | u64::from(wrap) << 8 | (i as u64) << 16);
                    }
                    Place::Abs(anchor) => p.hash.word(3 | (anchor as u64) << 16),
                }
                p.hash.word(apart(p.order, order));
                p.hash
                    .word(u64::from(p.order == 0) | (u64::from(order == 0) << 1));
                p.weight = p.weight.saturating_add(weight);
                if order != 0 {
                    p.order = order;
                }
            }
        }
    }

    /// Hashes what `b` has itself.
    #[allow(clippy::too_many_arguments)]
    fn own(
        &mut self,
        doc: &Document,
        styles: &lode_css::StyledDocument,
        images: &crate::ImageMap,
        node: NodeId,
        seq: &mut u32,
        b: &BoxNode,
        h: &mut Hash,
        known: &mut bool,
    ) {
        let s = &b.style;
        let pass = self.pass;
        *known = b.first_line.is_none()
            && !s.writing_mode.is_vertical()
            && s.position_area == PositionArea::None
            && !crate::block::has_anchor_inset(s)
            && !crate::block::has_anchor_size(s)
            && !(crate::box_gen::is_out_of_flow(s)
                && b.node
                    .is_some_and(|n| styles.position_try_styles(n).is_some()));
        // The box around it moves it by these insets.
        if let Some(insets) = &b.inline_relative {
            h.word(0x51a9_e002);
            h.text(&format!("{insets:?}"));
        }
        h.word(b.kind as u64);
        h.node(b.node);
        h.word(self.styles.number(s, node, seq, pass));
        // A `shape-outside: url()` float's wrap depends on the loaded image, which is not part
        // of the style: hash the image with its address so a new image invalidates the mark.
        if let Some(lode_css::ShapeOutsideImage::Url(url)) =
            s.shape_outside.as_deref().and_then(|o| o.image.as_ref())
        {
            h.word(0x51a9_e001);
            h.word(
                images
                    .shapes
                    .get(url)
                    .map_or(0, |i| Arc::as_ptr(i).addr() as u64),
            );
        }
        match b.extra.as_deref() {
            None => h.word(0),
            Some(BoxExtra::Marker(spec, style)) => {
                match spec {
                    MarkerSpec::Bullet(shape) => h.word(1 | (*shape as u64) << 8),
                    MarkerSpec::Text(t) => {
                        h.word(2);
                        h.text(t);
                    }
                }
                h.word(
                    style
                        .as_ref()
                        .map_or(0, |s| self.styles.number(s, node, seq, pass)),
                );
            }
            Some(BoxExtra::Replaced(r)) => {
                h.word(3);
                let (w, ht) = r.canvas_size.unwrap_or((u32::MAX, u32::MAX));
                h.word(u64::from(w) << 32 | u64::from(ht));
                // The kept layout holds the image: no other one takes its address.
                h.word(r.image.as_ref().map_or(0, |i| Arc::as_ptr(i).addr() as u64));
                h.word(u64::from(r.gradient.is_some()));
                h.float(r.density);
                h.word(r.control.map_or(0, control));
                h.word(u64::from(r.svg.is_some()));
                if let Some(svg) = r.svg {
                    let view = svg.view.map(|(w, h)| [w, h]).unwrap_or([-1.0; 2]);
                    h.float(svg.width.unwrap_or(-1.0));
                    h.float(svg.height.unwrap_or(-1.0));
                    h.float(view[0]);
                    h.float(view[1]);
                }
            }
            Some(BoxExtra::Decor(m)) => {
                h.word(4);
                h.word(control(*m));
            }
            Some(
                BoxExtra::Collapsed(_)
                | BoxExtra::Orthogonal
                | BoxExtra::Ruby { .. }
                | BoxExtra::Math(_),
            ) => {
                *known = false;
            }
        }
        if let Some(n) = b.node {
            if doc.is_details(n) {
                h.word(u64::from(
                    doc.element(n).is_some_and(|e| e.attr("open").is_some()),
                ));
            }
            if s.display.is_table_internal()
                && let Some(e) = doc.element(n)
            {
                h.text(&e.name);
                for name in ["colspan", "rowspan", "span"] {
                    h.text(e.attr(name).unwrap_or_default());
                }
            }
        }
        let BoxContent::Inline(items) = &b.content else {
            h.word(5);
            return;
        };
        h.word(6);
        for item in items {
            match item {
                InlineItem::Text {
                    node: n,
                    style,
                    generated,
                    first_line,
                    option_selected,
                    marker: _,
                } => {
                    *known &= first_line.is_none();
                    h.word(7 | u64::from(*option_selected) << 8);
                    h.node(Some(*n));
                    h.word(self.styles.number(style, node, seq, pass));
                    match generated {
                        Some(t) => {
                            h.word(8);
                            h.text(t);
                        }
                        None => match doc.data(*n) {
                            lode_dom::NodeData::Text(t) => h.text(t),
                            _ => *known = false,
                        },
                    }
                    h.word(u64::from(crate::block_cache::greek_uppercase(
                        doc, *n, style,
                    )));
                }
                InlineItem::Open(o) => {
                    *known &= o.first_line.is_none();
                    h.word(9);
                    h.node(Some(o.node));
                    h.word(self.styles.number(&o.style, node, seq, pass));
                    h.float(o.alpha);
                    h.word(o.abs.map_or(u64::MAX, |i| i as u64));
                }
                InlineItem::Close => h.word(10),
                InlineItem::LineBreak(c) => {
                    h.word(11);
                    h.word(*c as u64);
                }
                InlineItem::Atomic(_) => h.word(12),
            }
        }
    }
}

fn control(m: crate::replaced::ControlMark) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&m, &mut h);
    h.finish()
}

/// Moves the tree-order keys of `b` and all boxes in it.
fn move_orders(b: &mut LayoutBox, by: u32) {
    let mut stack = vec![b];
    while let Some(b) = stack.pop() {
        if b.order.key != 0 {
            b.order.key = b.order.key.wrapping_add(by);
        }
        let LayoutBox {
            children, lines, ..
        } = b;
        stack.extend(lines.atomics_mut().map(|a| &mut a.layout));
        stack.extend(children);
    }
}

/// The distance of two tree-order keys, 0 when one is missing.
fn apart(a: u32, b: u32) -> u64 {
    match (a, b) {
        (0, _) | (_, 0) => 0,
        _ => u64::from(a.wrapping_sub(b)),
    }
}

/// The marks of `root` and all in it.
#[cfg(debug_assertions)]
fn marks_in(root: &BoxNode) -> Vec<Mark> {
    let (mut stack, mut out) = (vec![root], Vec::new());
    while let Some(b) = stack.pop() {
        out.push(b.mark.get());
        match &b.content {
            BoxContent::Blocks(kids) => stack.extend(kids),
            BoxContent::Inline(items) => stack.extend(items.iter().filter_map(|i| match i {
                InlineItem::Atomic(a) => Some(&a.node),
                _ => None,
            })),
        }
        stack.extend(b.abs.iter().map(|a| &a.node));
    }
    out
}

/// Makes the lines in `b` shared, so that copies of the box do not copy them.
fn share_lines(b: &mut LayoutBox) {
    let mut stack = vec![b];
    while let Some(b) = stack.pop() {
        if !b.lines.is_empty() && b.lines.as_shared().is_none() {
            for a in b.lines.atomics_mut() {
                share_lines(&mut a.layout);
            }
            let lines = std::mem::take(&mut b.lines).into_vec();
            b.lines = Lines::shared(Arc::new(lines));
        }
        stack.extend(&mut b.children);
    }
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Asks for the kept layout of `b` with these arguments (see
    /// [`BlockLayout::layout_block_adjoining`]). Without a [`Begun::Hit`] the caller lays `b` out
    /// and gives the result to [`Self::end_subtree`]. It does so itself, as a function around that
    /// call would be on the stack at every level.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub(crate) fn begin_subtree<'b>(
        &self,
        b: &BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        flow: Flow,
        adjoin: Adjoin,
    ) -> Begun<'b> {
        let Some(store) = self.cache.and_then(|c| c.subtrees.as_ref()) else {
            return Begun::No;
        };
        let Some((key, mark)) = self.subtree_key(b, cb, y, incoming, flow, adjoin) else {
            return Begun::No;
        };
        if let Some(hit) = self.kept_subtree(store, key, mark) {
            return Begun::Hit(hit);
        }
        let s = &mut *store.borrow_mut();
        let again = !s.in_again && s.left_before.contains(&key);
        s.in_again |= again;
        s.open.push(Open {
            key,
            mark,
            again,
            before: Spent::now(self),
            anchors: self.anchor_work.get(),
            largest: std::mem::take(&mut s.largest),
            log: s.log.len(),
        });
        Begun::Open
    }

    /// Keeps the layout begun last, when it can be.
    #[inline(never)]
    pub(crate) fn end_subtree<'b>(
        &self,
        mut result: Box<BlockResult<'b>>,
        begun: Begun<'_>,
    ) -> Box<BlockResult<'b>> {
        if !matches!(begun, Begun::Open) {
            return result;
        }
        let Some(store) = self.cache.and_then(|c| c.subtrees.as_ref()) else {
            return result;
        };
        let s = &mut *store.borrow_mut();
        let Some(open) = s.open.pop() else {
            return result;
        };
        let mark = open.mark;
        s.in_again &= !open.again;
        if result.abs.is_empty()
            && open.anchors == self.anchor_work.get()
            && self.floats.borrow().is_empty()
            && s.kept.len() < MAX_KEPT
            && (s.weight + mark.weight as usize) * ITEM_BYTES <= MAX_BYTES
            && let Some(spent) = Spent::since(open.before, self)
            && (open.again
                || mark.weight <= SMALL
                || s.largest.saturating_mul(2) <= mark.weight
                || !s.left.insert(open.key))
        {
            share_lines(&mut result.layout);
            s.weight += mark.weight as usize;
            let inside = s.log.split_off(open.log);
            s.log.push(open.key);
            s.largest = mark.weight;
            let kept = Kept {
                layout: result.layout.clone(),
                baseline: result.baseline,
                first_baseline: result.first_baseline,
                last_baseline: result.last_baseline,
                margin_out: result.margin_out,
                collapsed_through: result.collapsed_through,
                spent,
                order: mark.order,
                weight: mark.weight,
                inside,
                pass: s.pass,
            };
            if let Some(old) = s.kept.insert(open.key, kept) {
                s.weight -= old.weight as usize;
            }
        }
        s.largest = s.largest.max(open.largest);
        result
    }

    /// The block cache keeps the layout begun last.
    pub(crate) fn leave_subtree(&self, begun: Begun<'_>) {
        if let (Begun::Open, Some(store)) = (begun, self.cache.and_then(|c| c.subtrees.as_ref()))
            && let s = &mut *store.borrow_mut()
            && let Some(open) = s.open.pop()
        {
            s.in_again &= !open.again;
            s.largest = s.largest.max(open.largest);
        }
    }

    /// Whether the layout of `b` can be kept.
    pub(crate) fn marked(&self, b: &BoxNode) -> bool {
        let store = self.cache.and_then(|c| c.subtrees.as_ref());
        store.is_some() && self.mark_of(b).is_some()
    }

    /// The content widths of `b` an earlier pass kept. [`KeptWidths::Open`] asks for
    /// [`Self::keep_intrinsic`] after they are measured.
    #[inline(never)]
    pub(crate) fn kept_intrinsic(&self, b: &BoxNode) -> KeptWidths {
        let Some(store) = self.cache.and_then(|c| c.subtrees.as_ref()) else {
            return KeptWidths::No;
        };
        let s = &mut *store.borrow_mut();
        let Some((_, key)) = self.mark_beside_floats(b) else {
            return KeptWidths::No;
        };
        let pass = s.pass;
        match s.intrinsics.get_mut(&key) {
            Some(k) if k.spent.again(self) => {
                k.pass = pass;
                KeptWidths::Found(k.widths)
            }
            _ => {
                s.measuring.push((key, Spent::now(self)));
                KeptWidths::Open
            }
        }
    }

    /// Keeps the widths of the box whose measuring began last.
    #[inline(never)]
    pub(crate) fn keep_intrinsic(&self, widths: Intrinsic) {
        let Some(store) = self.cache.and_then(|c| c.subtrees.as_ref()) else {
            return;
        };
        let s = &mut *store.borrow_mut();
        if let Some((key, before)) = s.measuring.pop()
            && let Some(spent) = Spent::since(before, self)
        {
            let pass = s.pass;
            s.intrinsics.insert(
                key,
                Widths {
                    widths,
                    spent,
                    pass,
                },
            );
        }
    }

    /// Forgets the box whose measuring began last: its widths depend on what is around it.
    #[inline(never)]
    pub(crate) fn skip_intrinsic(&self) {
        if let Some(store) = self.cache.and_then(|c| c.subtrees.as_ref()) {
            store.borrow_mut().measuring.pop();
        }
    }

    /// The mark of `b` and its key, when nothing around it is in the way.
    fn mark_of(&self, b: &BoxNode) -> Option<(Mark, u128)> {
        self.mark_beside_floats(b)
            .filter(|_| self.floats.borrow().is_empty())
    }

    /// [`Self::mark_of`] for what floats do not change.
    fn mark_beside_floats(&self, b: &BoxNode) -> Option<(Mark, u128)> {
        let mark = b.mark.get();
        (mark.weight >= MIN_WEIGHT
            && self.vertical_depth.get() == 0
            && self.subgrid.borrow().is_empty()
            && self.style_overrides.borrow().is_empty())
        .then_some((mark, mark.key()?))
    }

    #[allow(clippy::too_many_arguments)]
    fn subtree_key(
        &self,
        b: &BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        flow: Flow,
        adjoin: Adjoin,
    ) -> Option<(u128, Mark)> {
        let (mark, key) = self.mark_of(b)?;
        let mut h = Hash {
            a: key as u64,
            b: (key >> 64) as u64,
        };
        h.float(cb.x);
        h.float(cb.width);
        h.option(cb.height);
        h.word(
            u64::from(cb.rtl)
                | u64::from(cb.trim_start) << 1
                | u64::from(cb.trim_end) << 2
                | u64::from(adjoin.top) << 3
                | u64::from(adjoin.bottom) << 4,
        );
        h.float(y);
        let (positive, negative, quirky, quirky_start) = incoming.parts();
        h.float(positive);
        h.float(negative);
        h.float(quirky);
        h.word(u64::from(quirky_start));
        match flow {
            Flow::Normal => h.word(1),
            Flow::Root => h.word(2),
            Flow::Atomic { width, claims } => {
                h.word(if claims { 9 } else { 3 });
                h.float(width);
            }
            Flow::Flex {
                width,
                height,
                content,
            } => {
                h.word(if content { 10 } else { 4 });
                h.float(width);
                h.option(height);
            }
            Flow::Abs(a) => {
                h.word(5);
                for f in a.floats() {
                    h.float(f);
                }
                h.option(a.height());
            }
            Flow::Float { width } => {
                h.word(6);
                h.float(width);
            }
            Flow::Table { width } => {
                h.word(7);
                h.float(width);
            }
            Flow::Cell { width, base } => {
                h.word(8);
                h.float(width);
                h.option(base);
            }
        }
        let [a, b] = h.end();
        Some(((u128::from(a) << 64) | u128::from(b), mark))
    }

    fn kept_subtree<'b>(
        &self,
        store: &RefCell<Store>,
        key: u128,
        mark: Mark,
    ) -> Option<Box<BlockResult<'b>>> {
        let s = &mut *store.borrow_mut();
        let k = s.kept.get_mut(&key)?;
        if !k.spent.again(self) {
            return None;
        }
        k.pass = s.pass;
        s.log.push(key);
        s.largest = s.largest.max(mark.weight);
        s.hits += 1;
        let mut layout = k.layout.clone();
        let by = mark.order.wrapping_sub(k.order);
        if by != 0 {
            move_orders(&mut layout, by);
        }
        if let Some(blocks) = self.cache.and_then(|c| c.blocks.as_ref()) {
            blocks.borrow_mut().keep_blocks_of(&layout);
        }
        Some(Box::new(BlockResult {
            layout,
            baseline: k.baseline,
            first_baseline: k.first_baseline,
            last_baseline: k.last_baseline,
            margin_out: k.margin_out,
            collapsed_through: k.collapsed_through,
            abs: Vec::new(),
        }))
    }
}
