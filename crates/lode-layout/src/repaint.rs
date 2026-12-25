//! Updating a finished layout for a style change that cannot move anything.
//!
//! Boxes carry a copy of their element's computed style, and the painter reads the surface of the
//! box (background, border colours, corners, outline, shadows, filters), the opacity and the
//! transform from it, so a change of those on a box of its own only needs that copy replaced: a
//! fade, a slide or a shimmer costs a display list and no layout. Most other paint properties are copied into line fragments (text colour,
//! decorations, shadows, inline boxes) or resolved against neighbours (collapsed table borders),
//! so they are not patched: [`repaint_styles`] refuses and the caller lays out again.

use std::collections::HashMap;

use lode_css::{ComputedStyle, Display, PseudoElement, SharedStyle};
use lode_dom::{Document, NodeId, NodeMap, NodeSet};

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
}

/// Replaces the surface ([`lode_css::copy_surface`]), `opacity` and `transform` of the boxes of the elements in
/// `changed` (with their styles from before; the first counts for one listed twice) with the ones
/// in `styles`, so that the tree equals a fresh [`crate::layout`] of the restyled document,
/// without laying out.
///
/// Returns `false`, leaving the tree unchanged, when that cannot be guaranteed:
///
/// - anything else differs between an element's two styles;
/// - an element is transformed in only one of them;
/// - an image of the surface is another one, or the borders of a table or a part of one
///   get another colour;
/// - an element that displays has no box (an inline element, whose background and opacity live in
///   line fragments) or, for more than a background, several (or a generated box is one);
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
) -> bool {
    let root_el = doc.document_element();
    // The boxes of generated content have no node: they are known by their place in tree order.
    let orders = match changed.iter().any(|(_, which, _)| which.is_some()) {
        true => root_el.map_or(Vec::new(), |r| {
            crate::box_gen::tree_order_keys(doc, styles, r)
        }),
        false => Vec::new(),
    };
    let mut wanted: HashMap<BoxOf, Change<'_>> = HashMap::new();
    for &(n, which, ref old) in changed {
        let new = match which {
            None => styles.shared(n),
            Some(p) => styles.pseudo_shared(n, p),
        };
        let Some(new) = new else {
            return false;
        };
        let key = match (which, orders.get(n.index())) {
            (None, _) => BoxOf::Element(n),
            (Some(p), Some(k)) => BoxOf::Generated(k[1 + usize::from(p == PseudoElement::After)]),
            (Some(_), None) => return false,
        };
        if new.display == Display::None || **new == **old || wanted.contains_key(&key) {
            continue;
        }
        let is_body = doc
            .element(n)
            .is_some_and(|e| e.name == "body" && e.namespace == lode_dom::Namespace::Html);
        if which.is_none() && (Some(n) == root_el || is_body) {
            return false;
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
        };
        if !change.is_svg_content(doc) && (!change.is_all() || !change.applies(doc, styles)) {
            return false;
        }
        wanted.insert(key, change);
    }
    // First pass: check everything, change nothing.
    let mut ok = true;
    let mut pictures: Vec<NodeId> = Vec::new();
    visit(tree, &mut |b| {
        if b.replaced.as_ref().is_some_and(|r| r.svg.is_some()) {
            pictures.extend(b.node);
        }
        if ok && let Some(change) = wanted.get_mut(&BoxOf::of(b)) {
            ok = !change.is_svg_content(doc) && change.fits(b);
            change.seen = true;
        }
    });
    if !ok || (wanted.values()).any(|c| !c.seen && !(c.in_picture(doc, &pictures))) {
        return false;
    }
    visit(tree, &mut |b| {
        if let Some(change) = wanted.get(&BoxOf::of(b)) {
            change.apply(b);
        }
    });
    // What a transform moves is where it is shown for scrolling too.
    if (wanted.values()).any(|c| c.old.has_transform() || c.new.has_transform()) {
        (tree.document_width, tree.document_height) =
            crate::document_size(tree.root.as_ref(), tree.viewport);
    }
    true
}

/// Shows the images of the `<img>` elements `nodes`, which have changed in `images`, in a finished
/// layout, so that it equals a fresh [`crate::layout_with_images`] without laying out. Returns
/// whether a box shows another image, or `None` when the layout can depend on the image: only a
/// box whose `width` and `height` are lengths is known not to.
pub fn place_images(
    tree: &mut LayoutTree,
    doc: &Document,
    styles: &lode_css::StyledDocument,
    images: &crate::ImageMap,
    nodes: &[NodeId],
) -> Option<bool> {
    if nodes.is_empty() {
        return Some(false);
    }
    let nodes: NodeSet = nodes.iter().copied().collect();
    let mut ok = true;
    let mut any = false;
    // A tree with nothing to change is not touched: boxes that others share would be copied.
    let mut stack: Vec<&LayoutBox> = tree.root.iter().collect();
    while let Some(b) = stack.pop() {
        if let Some(n) = b.node.filter(|n| nodes.contains(n)) {
            any = true;
            ok &= has_own_size(doc, styles, b, n)
                && images.get(&n).is_some_and(|e| e.image.is_some());
        }
        stack.extend(b.children.iter());
        stack.extend(b.lines.iter().flat_map(|l| &l.atomics).map(|a| &a.layout));
    }
    if !ok {
        return None;
    }
    if any {
        visit(tree, &mut |b| {
            if let Some(n) = b.node.filter(|n| nodes.contains(n))
                && let (Some(entry), Some(r)) = (images.get(&n), &mut b.replaced)
            {
                r.image = entry.image_for(b.style.image_orientation);
                r.density = crate::replaced::sane_density(entry.density);
            }
        });
    }
    Some(any)
}

/// Shows what is drawn on the `<canvas>` elements `nodes` in a finished layout, so that it equals
/// a fresh [`crate::layout_with_images`] without laying out. Returns whether a box shows another
/// image, or `None` when one has another size than the canvas has now.
pub fn place_canvases(tree: &mut LayoutTree, doc: &Document, nodes: &NodeSet) -> Option<bool> {
    let mut any = false;
    // As above, only a tree with something to change is touched.
    let mut stack: Vec<&LayoutBox> = match nodes.is_empty() {
        true => Vec::new(),
        false => tree.root.iter().collect(),
    };
    while let Some(b) = stack.pop() {
        if let Some(n) = b.node.filter(|n| nodes.contains(n))
            && let Some(r) = &b.replaced
        {
            any = true;
            if r.canvas_size != Some(doc.canvas_size(n)) {
                return None;
            }
        }
        stack.extend(b.children.iter());
        stack.extend(b.lines.iter().flat_map(|l| &l.atomics).map(|a| &a.layout));
    }
    if any {
        let mut images: NodeMap<_> = NodeMap::default();
        visit(tree, &mut |b| {
            if let Some(n) = b.node.filter(|n| nodes.contains(n))
                && let Some(r) = &mut b.replaced
            {
                r.image = images
                    .entry(n)
                    .or_insert_with(|| doc.canvas(n).and_then(crate::box_gen::canvas_image))
                    .clone();
            }
        });
    }
    Some(any)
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
#[derive(PartialEq, Eq, Hash)]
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
                || (self.new.display == Display::Inline && b.replaced.is_none())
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

/// Calls `f` for every box of the tree, including the boxes of atomic inlines.
fn visit(tree: &mut LayoutTree, f: &mut dyn FnMut(&mut LayoutBox)) {
    let mut stack: Vec<&mut LayoutBox> = tree.root.iter_mut().collect();
    while let Some(b) = stack.pop() {
        f(b);
        let LayoutBox {
            children, lines, ..
        } = b;
        stack.extend(children.iter_mut());
        stack.extend(lines.atomics_mut().map(|a| &mut a.layout));
    }
}
