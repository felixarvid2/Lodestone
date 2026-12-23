//! Updating a finished layout for a style change that cannot move anything.
//!
//! Boxes carry a copy of their element's computed style, and the painter reads the colours, the
//! opacity and the transform from it, so a change of `background-color`, `opacity` or `transform`
//! on a box of its own only needs that copy replaced: a fade or a slide costs a display list and
//! no layout. Most other paint properties are copied into line fragments (text colour,
//! decorations, shadows, inline boxes) or resolved against neighbours (collapsed table borders),
//! so they are not patched: [`repaint_styles`] refuses and the caller lays out again.

use std::collections::HashMap;

use lode_css::{ComputedStyle, Display, PseudoElement, SharedStyle};
use lode_dom::{Document, NodeId};

use crate::{LayoutBox, LayoutTree};

/// What differs between two styles of an element, or of its `::before` or `::after`.
struct Change<'a> {
    node: NodeId,
    /// The box is the one that the element generates as `::before` or `::after`.
    pseudo: bool,
    old: &'a SharedStyle,
    new: &'a SharedStyle,
    background: bool,
    opacity: bool,
    transform: bool,
    /// The element has a box in the tree.
    seen: bool,
}

/// Replaces the `background-color`, `opacity` and `transform` of the boxes of the elements in
/// `changed` (with their styles from before; the first counts for one listed twice) with the ones
/// in `styles`, so that the tree equals a fresh [`crate::layout`] of the restyled document,
/// without laying out.
///
/// Returns `false`, leaving the tree unchanged, when that cannot be guaranteed:
///
/// - anything else differs between an element's two styles;
/// - an element is transformed in only one of them;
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
        true => root_el.map_or(Vec::new(), |r| crate::box_gen::tree_order_keys(doc, r)),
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
            background: !same_background(old, new),
            opacity: old.opacity.to_bits() != new.opacity.to_bits(),
            transform: old.transform != new.transform
                || old.individual_transforms != new.individual_transforms,
            seen: false,
        };
        if !change.is_all() || !change.applies(doc, styles) {
            return false;
        }
        wanted.insert(key, change);
    }
    // First pass: check everything, change nothing.
    let mut ok = true;
    visit(tree, &mut |b| {
        if ok && let Some(change) = wanted.get_mut(&BoxOf::of(b)) {
            ok = change.fits(b);
            change.seen = true;
        }
    });
    if !ok || wanted.values().any(|c| !c.seen) {
        return false;
    }
    visit(tree, &mut |b| {
        if let Some(change) = wanted.get(&BoxOf::of(b)) {
            change.apply(b);
        }
    });
    true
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
        b.node.map_or(BoxOf::Generated(b.order), BoxOf::Element)
    }
}

impl Change<'_> {
    /// Whether the fields this module replaces are all that differs.
    fn is_all(&self) -> bool {
        let mut t = (**self.old).clone();
        copy_background(&mut t, self.new);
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
        if self.background {
            // The layout may have hidden an empty cell's background.
            if self.new.display == Display::TableCell {
                return false;
            }
            let mut t = (*b.style).clone();
            self.write(&mut t);
            return t == **self.new
                && !lode_css::paints_background_image(&b.style)
                && !lode_css::paints_background_image(self.new)
                && ((b.lines.is_empty() && b.children.is_empty())
                    || crate::block_cache::same_in_place_lists(&b.style, self.new));
        }
        true
    }

    fn write(&self, to: &mut ComputedStyle) {
        if self.background {
            copy_background(to, self.new);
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

fn same_background(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    a.background_color == b.background_color
        && a.background_image == b.background_image
        && a.background_urls == b.background_urls
        && a.background_sets == b.background_sets
        && a.background_layers == b.background_layers
}

/// The background properties a paint-only background change may rewrite: the colour, and the
/// layer bookkeeping the `background` shorthand writes (checked to hold no image by the callers).
fn copy_background(to: &mut ComputedStyle, from: &ComputedStyle) {
    to.background_color = from.background_color;
    to.background_image.clone_from(&from.background_image);
    to.background_urls.clone_from(&from.background_urls);
    to.background_sets.clone_from(&from.background_sets);
    to.background_layers.clone_from(&from.background_layers);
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
