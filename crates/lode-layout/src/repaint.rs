//! Updating a finished layout for a style change that cannot move anything.
//!
//! Boxes carry a copy of their element's computed style, and the painter reads the surface of the
//! box (background, border colours, corners, outline, shadows, filters), the opacity and the
//! transform from it, so a change of those on a box of its own only needs that copy replaced: a
//! fade, a slide or a shimmer costs a display list and no layout. Most other paint properties are copied into line fragments (text colour,
//! decorations, shadows, inline boxes) or resolved against neighbours (collapsed table borders),
//! so they are not patched: [`repaint_styles`] refuses and the caller lays out again.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use lode_css::{ComputedStyle, Display, PseudoElement, SharedStyle};
use lode_dom::{Document, NodeId, NodeMap, NodeSet};

use crate::edits::{BoxPath, Edits, Slot, edit_where, inside};
use crate::{LayoutBox, LayoutTree};

/// What differs between two styles of an element, or of its `::before` or `::after`.
struct Change<'a> {
    node: NodeId,
    /// The box is the one that the element generates as `::before` or `::after`.
    pseudo: bool,
    old: &'a SharedStyle,
    new: &'a SharedStyle,
    surface: bool,
    opacity: bool,
    transform: bool,
    /// The element has a box in the tree.
    seen: bool,
    /// Where the element is an inline one, all that differs is a colour that its fragments of
    /// lines have a copy of.
    inline: bool,
}

/// What to write of a change to a box.
enum Edit {
    /// The style of the box.
    Style(BoxOf),
    /// The colours of the inline boxes in its lines, and whether that shows.
    Inline { shown: bool },
}

/// Replaces the surface ([`lode_css::copy_surface`]), `opacity` and `transform` of the boxes of the elements in
/// `changed` (with their styles from before; the first counts for one listed twice) with the ones
/// in `styles`, so that the tree equals a fresh [`crate::layout`] of the restyled document,
/// without laying out.
///
/// Returns where the boxes that look different are, or `None`, leaving the tree unchanged, when that
/// cannot be guaranteed:
///
/// - anything else differs between an element's two styles;
/// - an element is transformed in only one of them;
/// - an image of the surface is another one, or the borders of a table or a part of one
///   get another colour;
/// - an element that displays has no box (an inline element, whose looks live in line fragments,
///   unless only the colour of its background or its borders changed) or, for more than a
///   background, several (or a generated box is one);
/// - its box has other values than the element (the layout adjusted them, or, for a background,
///   anything else in the style);
/// - the background lists written by the `background` shorthand change whether lines or child
///   blocks use a local origin (which can change rounding in the last bit, see
///   `block_cache::same_in_place_lists`);
/// - an element is the root element or `<body>` (their background may have been propagated to the
///   canvas).
///
/// Elements that have `display: none` have no boxes and are fine. A `::before` or `::after` is
/// treated as an element.
pub fn repaint_styles(
    tree: &mut LayoutTree,
    doc: &Document,
    styles: &lode_css::StyledDocument,
    changed: &[(NodeId, Option<PseudoElement>, SharedStyle)],
) -> Option<Vec<BoxPath>> {
    let root_el = doc.document_element();
    let orders = match changed.iter().any(|(_, which, _)| which.is_some()) {
        true => tree.tree_order.keys(doc, styles),
        false => Default::default(),
    };
    let mut wanted: HashMap<BoxOf, Change<'_>> = HashMap::new();
    for &(n, which, ref old) in changed {
        let new = match which {
            None => styles.shared(n),
            Some(p) => styles.pseudo_shared(n, p),
        };
        let new = new?;
        let key = match (which, orders.get(n.index())) {
            (None, _) => BoxOf::Element(n),
            (Some(p), Some(k)) => BoxOf::Generated(k[1 + usize::from(p == PseudoElement::After)]),
            (Some(_), None) => return None,
        };
        if new.display == Display::None || **new == **old || wanted.contains_key(&key) {
            continue;
        }
        let is_body = doc
            .element(n)
            .is_some_and(|e| e.name == "body" && e.namespace == lode_dom::Namespace::Html);
        if which.is_none() && (Some(n) == root_el || is_body) {
            return None;
        }
        let change = Change {
            node: n,
            pseudo: which.is_some(),
            old,
            new,
            surface: !same_surface(old, new),
            opacity: old.opacity.to_bits() != new.opacity.to_bits(),
            transform: old.transform != new.transform
                || old.individual_transforms != new.individual_transforms,
            seen: false,
            inline: which.is_none() && is_inline_color((n, old, new), doc, styles),
        };
        if !change.is_svg_content(doc) && (!change.is_all() || !change.applies(doc, styles)) {
            return None;
        }
        wanted.insert(key, change);
    }
    // The boxes that the last call found are where they were, as long as the layout is this one.
    let known = tree.tree_order.found.of(tree, &wanted);
    if cfg!(debug_assertions)
        && let Some(known) = &known
    {
        let mut all = crate::box_paths(tree, |b| wanted.contains_key(&BoxOf::of(b)));
        all.retain(|p| !known.iter().any(|(_, k)| k == p));
        assert!(all.is_empty(), "a box that was not there");
    }
    // First check everything, and change nothing.
    let mut pictures: Vec<NodeId> = Vec::new();
    let inline = wanted.values().any(|c| c.inline);
    let mut edits: Edits<Edit> = Edits::new();
    let mut stack: Vec<(&LayoutBox, u32)> = Vec::new();
    let walked = known.is_none();
    for (of, path) in known.into_iter().flatten() {
        let b = path.find(tree)?;
        let change = wanted.get_mut(&of)?;
        if !change.fits(b) {
            return None;
        }
        change.seen = true;
        let at = edits.enter_path(&path);
        edits.to(at, Edit::Style(of));
    }
    if let Some(root) = tree.root.as_ref().filter(|_| walked) {
        stack.push((root, edits.enter(0, Slot::Root)));
    }
    while let Some((b, at)) = stack.pop() {
        if b.replaced.as_ref().is_some_and(|r| r.svg.is_some()) {
            pictures.extend(b.node);
        }
        let of = BoxOf::of(b);
        if let Some(change) = wanted.get_mut(&of) {
            if change.is_svg_content(doc) || !change.fits(b) {
                return None;
            }
            change.seen = true;
            edits.to(at, Edit::Style(of));
        }
        if inline {
            let (mut found, mut shown) = (false, false);
            for ib in b.lines.iter().flat_map(|l| &l.inline_boxes) {
                if let Some(change) = wanted.get(&BoxOf::Element(ib.node))
                    && change.inline
                {
                    if !change.fits_inline(ib) {
                        return None;
                    }
                    found = true;
                    shown |= !change.is_unseen();
                }
            }
            if found {
                edits.to(at, Edit::Inline { shown });
            }
        }
        for (slot, c) in inside(b) {
            stack.push((c, edits.enter(at, slot)));
        }
    }
    if (wanted.values()).any(|c| !c.seen && !c.inline && !c.in_picture(doc, &pictures)) {
        return None;
    }
    let mut paths = Vec::new();
    let all = edits.paths();
    if walked {
        tree.tree_order.found = FoundBoxes::new(&wanted, all.iter().zip(edits.edits()));
    }
    for (mut path, edit) in all.into_iter().zip(edits.edits()) {
        path.own = match edit {
            Edit::Style(of) => {
                let change = wanted.get(of);
                if change.is_some_and(Change::is_unseen) {
                    continue;
                }
                change.is_some_and(Change::is_own)
            }
            Edit::Inline { shown: false } => continue,
            Edit::Inline { shown: true } => false,
        };
        paths.push(path);
    }
    if let Some(root) = &mut tree.root {
        edits.apply(root, |b, edit| match edit {
            Edit::Style(of) => {
                if let Some(change) = wanted.get(&of) {
                    change.apply(b);
                }
            }
            Edit::Inline { .. } => {
                for ib in b.lines.iter_mut().flat_map(|l| &mut l.inline_boxes) {
                    if let Some(change) = wanted.get(&BoxOf::Element(ib.node))
                        && change.inline
                    {
                        change.apply_inline(ib);
                    }
                }
            }
        });
    }
    // What a transform moves is where it is shown for scrolling too.
    let moves = |path: &BoxPath| {
        let last = path.boxes(tree).last();
        last.is_some_and(|b| b.style.has_transform()) && crate::scroll::reaches_document(tree, path)
    };
    if paths.iter().any(moves) {
        (tree.document_width, tree.document_height) =
            crate::document_size(tree.root.as_ref(), tree.viewport);
    }
    Some(paths)
}

/// Where the boxes are that the last [`repaint_styles`] of a layout looked for: an animation asks
/// for the same ones in every frame. They hold as long as the layout does; a copy of it, in which
/// boxes can be left out, has none.
#[derive(Default)]
struct FoundBoxes(Vec<(BoxOf, BoxPath)>);

impl FoundBoxes {
    /// More than that are looked for in one walk.
    const MOST: usize = 64;

    fn new<'a>(
        wanted: &HashMap<BoxOf, Change<'_>>,
        found: impl Iterator<Item = (&'a BoxPath, &'a Edit)>,
    ) -> FoundBoxes {
        if wanted.values().any(|c| c.inline || !c.seen) {
            return FoundBoxes::default();
        }
        let of = |(path, edit): (&BoxPath, &Edit)| match edit {
            Edit::Style(of) => Some((*of, path.clone())),
            Edit::Inline { .. } => None,
        };
        let found: Vec<_> = found.take(Self::MOST + 1).filter_map(of).collect();
        FoundBoxes(match found.len() > Self::MOST {
            true => Vec::new(),
            false => found,
        })
    }

    /// The boxes of `wanted` in `tree`; `None` if they have to be looked for.
    fn of(
        &self,
        tree: &LayoutTree,
        wanted: &HashMap<BoxOf, Change<'_>>,
    ) -> Option<Vec<(BoxOf, BoxPath)>> {
        let known = |of| self.0.iter().any(|(k, _)| k == of);
        if wanted.len() > Self::MOST || !wanted.iter().all(|(of, c)| !c.inline && known(of)) {
            return None;
        }
        let found = self.0.iter().filter(|(of, _)| wanted.contains_key(of));
        let there = |(of, path): &(BoxOf, BoxPath)| {
            path.find(tree).filter(|b| BoxOf::of(b) == *of)?;
            Some((*of, path.clone()))
        };
        found.map(there).collect()
    }
}

impl Clone for FoundBoxes {
    fn clone(&self) -> FoundBoxes {
        FoundBoxes::default()
    }
}

/// The tree-order keys of the elements of a layout, made when they are first asked for, and the
/// boxes that were looked for last. They hold as long as the layout does.
#[derive(Clone, Default)]
pub struct TreeOrder {
    keys: OnceLock<Arc<Vec<[u32; 3]>>>,
    found: FoundBoxes,
}

impl TreeOrder {
    fn keys(&self, doc: &Document, styles: &lode_css::StyledDocument) -> Arc<Vec<[u32; 3]>> {
        let make = || {
            let keys = |r| crate::box_gen::tree_order_keys(doc, styles, r);
            Arc::new(doc.document_element().map_or(Vec::new(), keys))
        };
        self.keys.get_or_init(make).clone()
    }
}

/// Whether they are there says nothing about the layout.
impl PartialEq for TreeOrder {
    fn eq(&self, _: &TreeOrder) -> bool {
        true
    }
}

impl std::fmt::Debug for TreeOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TreeOrder")
    }
}

/// Shows the images of the `<img>` elements `nodes`, which have changed in `images`, in a finished
/// layout, so that it equals a fresh [`crate::layout_with_images`] without laying out. Returns
/// where the boxes that show another image are, or `None` when the layout can depend on the image: only a
/// box whose `width` and `height` are lengths is known not to.
pub fn place_images(
    tree: &mut LayoutTree,
    doc: &Document,
    styles: &lode_css::StyledDocument,
    images: &crate::ImageMap,
    nodes: &[NodeId],
) -> Option<Vec<BoxPath>> {
    if nodes.is_empty() {
        return Some(Vec::new());
    }
    let nodes: NodeSet = nodes.iter().copied().collect();
    let ok = Cell::new(true);
    let changed = edit_where(
        tree,
        |b| {
            let Some(n) = b.node.filter(|n| nodes.contains(n)) else {
                return false;
            };
            let known = images.get(&n).is_some_and(|e| e.image.is_some());
            ok.set(ok.get() && known && has_own_size(doc, styles, b, n));
            ok.get()
        },
        |b| {
            if let (Some(n), Some(r)) = (b.node, &mut b.replaced)
                && let Some(entry) = images.get(&n).filter(|_| ok.get())
            {
                r.image = entry.image_for(b.style.image_orientation);
                r.density = crate::replaced::sane_density(entry.density);
            }
        },
    );
    ok.get().then_some(changed)
}

/// Shows what is drawn on the `<canvas>` elements `nodes` in a finished layout, so that it equals
/// a fresh [`crate::layout_with_images`] without laying out. Returns where the boxes that show
/// another image are, or `None` when one has another size than the canvas has now.
pub fn place_canvases(
    tree: &mut LayoutTree,
    doc: &Document,
    nodes: &NodeSet,
) -> Option<Vec<BoxPath>> {
    if nodes.is_empty() {
        return Some(Vec::new());
    }
    let ok = Cell::new(true);
    let mut drawn: NodeMap<_> = NodeMap::default();
    let changed = edit_where(
        tree,
        |b| {
            let Some(n) = b.node.filter(|n| nodes.contains(n)) else {
                return false;
            };
            let Some(r) = &b.replaced else { return false };
            ok.set(ok.get() && r.canvas_size == Some(doc.canvas_size(n)));
            ok.get()
        },
        |b| {
            if let (Some(n), Some(r)) = (b.node, &mut b.replaced)
                && ok.get()
            {
                r.image = drawn
                    .entry(n)
                    .or_insert_with(|| doc.canvas(n).and_then(crate::box_gen::canvas_image))
                    .clone();
            }
        },
    );
    ok.get().then_some(changed)
}

/// Whether the replaced box `b` of the element `node` has a size that its image has no part in,
/// and nothing around it asks for the size of the image.
fn has_own_size(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    b: &LayoutBox,
    node: NodeId,
) -> bool {
    use lode_css::LengthPercentageAuto::Px;
    let Some(s) = styles.get(node) else {
        return false;
    };
    // The automatic minimum size of a flex or grid item is that of its content.
    let mut above = doc.flat_parent(node);
    let item = loop {
        match above.and_then(|a| Some((a, styles.get(a)?.display))) {
            Some((a, Display::Contents)) => above = doc.flat_parent(a),
            Some((_, d)) => {
                break !matches!(
                    d,
                    Display::Block
                        | Display::FlowRoot
                        | Display::Inline
                        | Display::InlineBlock
                        | Display::ListItem
                        | Display::TableCell
                );
            }
            None => break true,
        }
    };
    !item
        && matches!((&s.width, &s.height), (Px(_), Px(_)))
        && !s.size_keywords.any()
        && b.replaced
            .as_ref()
            .is_some_and(|r| r.svg.is_none() && r.control.is_none() && r.canvas_size.is_none())
}

/// Whose box a [`LayoutBox`] is.
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
enum BoxOf {
    Element(NodeId),
    /// A box without a node, by its [`LayoutBox::order`].
    Generated(u32),
}

impl BoxOf {
    fn of(b: &LayoutBox) -> BoxOf {
        b.node.map_or(BoxOf::Generated(b.order.key), BoxOf::Element)
    }
}

impl Change<'_> {
    /// Whether the element is in an `<svg>`: that is drawn as one picture, from the styles, when
    /// it has a replaced box.
    fn is_svg_content(&self, doc: &Document) -> bool {
        !self.pseudo
            && is_svg(doc, self.node)
            && doc.flat_parent(self.node).is_some_and(|p| is_svg(doc, p))
    }

    /// Whether the element is in one of the `<svg>` elements `pictures`.
    fn in_picture(&self, doc: &Document, pictures: &[NodeId]) -> bool {
        self.is_svg_content(doc) && doc.flat_ancestors(self.node).any(|a| pictures.contains(&a))
    }

    /// Whether the fields this module replaces are all that differs.
    fn is_all(&self) -> bool {
        let mut t = (**self.old).clone();
        lode_css::copy_surface(&mut t, self.new);
        t.opacity = self.new.opacity;
        t.transform.clone_from(&self.new.transform);
        t.individual_transforms
            .clone_from(&self.new.individual_transforms);
        t.transition.clone_from(&self.new.transition);
        t == **self.new
    }

    /// Whether all that differs is the colour of borders that have no width, as after a change of
    /// `color`.
    fn is_unseen(&self) -> bool {
        let w = &self.new.border_width;
        if [w.top, w.right, w.bottom, w.left].iter().any(|w| *w != 0.0)
            || self.old.border_color == self.new.border_color
        {
            return false;
        }
        let mut t = (**self.old).clone();
        t.border_color = self.new.border_color;
        t.transition.clone_from(&self.new.transition);
        t == **self.new
    }

    /// See [`BoxPath::own`].
    fn is_own(&self) -> bool {
        if self.opacity || self.transform {
            return false;
        }
        let mut t = (**self.old).clone();
        t.background_color = self.new.background_color;
        t.background_color_clip = self.new.background_color_clip;
        t.background_image.clone_from(&self.new.background_image);
        t.background_urls.clone_from(&self.new.background_urls);
        t.background_sets.clone_from(&self.new.background_sets);
        t.background_layers.clone_from(&self.new.background_layers);
        t.border_color = self.new.border_color;
        t.box_shadow.clone_from(&self.new.box_shadow);
        t.transition.clone_from(&self.new.transition);
        t == **self.new
    }

    /// Whether the new opacity and transform belong to the box as they are.
    fn applies(&self, doc: &Document, styles: &lode_css::StyledDocument) -> bool {
        if self.transform && (!self.old.has_transform() || !self.new.has_transform()) {
            return false;
        }
        // The anonymous boxes in a ruby container have copies of its style.
        let ruby = matches!(
            self.new.display,
            Display::Ruby
                | Display::RubyBase
                | Display::RubyText
                | Display::RubyBaseContainer
                | Display::RubyTextContainer
        );
        if ruby {
            return false;
        }
        if !self.opacity {
            return true;
        }
        // A box in a translucent inline element has the product of the two.
        let mut above = match self.pseudo {
            true => Some(self.node),
            false => doc.flat_parent(self.node),
        };
        while let Some(a) = above {
            let Some(s) = styles.get(a) else { break };
            if !matches!(s.display, Display::Inline | Display::Contents) {
                break;
            }
            if s.opacity.to_bits() != 1.0_f32.to_bits() {
                return false;
            }
            above = doc.flat_parent(a);
        }
        (0.0..=1.0).contains(&self.new.opacity)
    }

    /// Whether the box `b` of the element can take the change.
    fn fits(&self, b: &LayoutBox) -> bool {
        if self.pseudo && (self.seen || self.new.display == Display::Inline) {
            return false;
        }
        if (self.opacity || self.transform)
            && (self.seen
                // The other boxes of a split inline element are fragments of lines.
                || (b.style.display == Display::Inline && b.replaced.is_none())
                || b.style.opacity.to_bits() != self.old.opacity.to_bits()
                || b.style.transform != self.old.transform
                || b.style.individual_transforms != self.old.individual_transforms)
        {
            return false;
        }
        if self.surface {
            // The layout may have hidden an empty cell's background, and collapsed borders are
            // chosen among all the parts of a table.
            let display = self.new.display;
            if display == Display::TableCell
                || ((display.is_table() || display.is_table_internal())
                    && self.old.border_color != self.new.border_color)
            {
                return false;
            }
            let mut t = (*b.style).clone();
            self.write(&mut t);
            return t == **self.new
                && same_surface(&b.style, self.old)
                && lode_css::surface_is_paint(self.old, self.new)
                && ((b.lines.is_empty() && b.children.is_empty())
                    || crate::block_cache::same_in_place_lists(&b.style, self.new));
        }
        true
    }

    /// Whether the fragment `ib` has the colours of the element, and no more than these to take
    /// from it.
    fn fits_inline(&self, ib: &crate::InlineBoxFragment) -> bool {
        ib.look.is_none()
            && ib.background_color == self.old.background_color
            && ib.border_color == self.old.border_color
    }

    fn apply_inline(&self, ib: &mut crate::InlineBoxFragment) {
        ib.background_color = self.new.background_color;
        ib.border_color = self.new.border_color;
    }

    fn write(&self, to: &mut ComputedStyle) {
        if self.surface {
            lode_css::copy_surface(to, self.new);
        }
        if self.opacity {
            to.opacity = self.new.opacity;
        }
        if self.transform {
            to.transform.clone_from(&self.new.transform);
            to.individual_transforms
                .clone_from(&self.new.individual_transforms);
        }
        to.transition.clone_from(&self.new.transition);
    }

    fn apply(&self, b: &mut LayoutBox) {
        if b.style.address() == self.old.address() {
            b.style = self.new.clone();
        } else {
            self.write(&mut b.style);
        }
    }
}

/// See [`Change::inline`].
fn is_inline_color(
    (node, old, new): (NodeId, &ComputedStyle, &ComputedStyle),
    doc: &Document,
    styles: &lode_css::StyledDocument,
) -> bool {
    // Whether it has a background decides whether there is a fragment.
    if new.display != Display::Inline
        || old.background_color.is_transparent() != new.background_color.is_transparent()
    {
        return false;
    }
    let mut t = old.clone();
    t.background_color = new.background_color;
    t.border_color = new.border_color;
    t.transition.clone_from(&new.transition);
    // The fragments of what it generates have its node, too, and those of a first line another
    // style.
    let generates = |n: NodeId, which| styles.pseudo_shared(n, which).is_some();
    t == *new
        && !generates(node, PseudoElement::Before)
        && !generates(node, PseudoElement::After)
        && !(doc.flat_ancestors(node)).any(|a| generates(a, PseudoElement::FirstLine))
}

fn is_svg(doc: &Document, node: NodeId) -> bool {
    doc.element(node)
        .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg)
}

/// Whether nothing that [`lode_css::copy_surface`] copies differs.
fn same_surface(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    a.background_color == b.background_color
        && a.background_color_clip == b.background_color_clip
        && a.background_image == b.background_image
        && a.background_urls == b.background_urls
        && a.background_sets == b.background_sets
        && a.background_layers == b.background_layers
        && a.border_color == b.border_color
        && a.border_radius == b.border_radius
        && a.outline_color == b.outline_color
        && a.outline_offset == b.outline_offset
        && a.outline_style == b.outline_style
        && a.outline_width == b.outline_width
        && a.box_shadow == b.box_shadow
        && a.filter == b.filter
        && a.backdrop_filter == b.backdrop_filter
        && a.mask == b.mask
        && a.clip_path == b.clip_path
        && a.transform_origin == b.transform_origin
}
