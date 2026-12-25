//! What kinds of boxes are somewhere in a list of boxes, kept with the list. Most walks look for
//! a few boxes in the whole page (the sticky ones, the scroll containers, the drawings); with
//! this they go only where one is. A list that a new layout takes over from the old one still
//! knows, and a write through a list forgets what it knew (see [`crate::Children`]).

use std::sync::atomic::{AtomicU8, Ordering};

use lode_css::{ComputedStyle, ContentVisibility, Position, ShapeOutsideImage};

use crate::{LayoutBox, LayoutTree};

/// `position: sticky`.
pub(crate) const STICKY: u8 = 1;
/// `content-visibility: auto`.
pub(crate) const AUTO: u8 = 2;
/// A scroll container (`overflow` of `hidden`, `scroll` or `auto`).
pub(crate) const SCROLLS: u8 = 4;
/// An inline `<svg>`.
pub(crate) const SVG: u8 = 8;
/// A container for size queries.
pub(crate) const SIZES: u8 = 16;
/// A style with the URL of an image, of the box or of an inline box in its lines.
pub(crate) const IMAGES: u8 = 32;
/// The marks are known: every box has it.
pub(crate) const KNOWN: u8 = 128;

/// The marks of a list, once something has asked.
#[derive(Default)]
pub(crate) struct Known(AtomicU8);

impl Known {
    pub fn get(&self, list: &[LayoutBox]) -> u8 {
        // The answer is the same for all that ask: no order between threads matters.
        let known = self.0.load(Ordering::Relaxed);
        if known != 0 {
            return known;
        }
        let marks = list.iter().fold(KNOWN, |m, b| m | of(b));
        self.0.store(marks, Ordering::Relaxed);
        marks
    }

    pub fn forget(&mut self) {
        *self.0.get_mut() = 0;
    }
}

impl Clone for Known {
    fn clone(&self) -> Known {
        Known(AtomicU8::new(self.0.load(Ordering::Relaxed)))
    }
}

/// The marks of `b` and of all in it.
pub(crate) fn of(b: &LayoutBox) -> u8 {
    let s = &b.style;
    let mut marks = KNOWN | b.children.marks();
    let mut add = |mark: u8, on: bool| marks |= if on { mark } else { 0 };
    add(STICKY, s.position == Position::Sticky);
    add(AUTO, s.content_visibility == ContentVisibility::Auto);
    add(
        SCROLLS,
        s.overflow_x.is_scrollable() || s.overflow_y.is_scrollable(),
    );
    add(SVG, b.replaced.as_ref().is_some_and(|r| r.svg.is_some()));
    add(SIZES, s.container_type.has_size_query());
    add(IMAGES, has_image(s));
    for line in &b.lines {
        let looks = line.inline_boxes.iter().filter_map(|i| i.look.as_ref());
        for look in looks {
            add(IMAGES, has_image(&look.style));
        }
        for a in &line.atomics {
            add(of(&a.layout), true);
        }
    }
    marks
}

/// Whether the style names an image that is loaded for it.
fn has_image(s: &ComputedStyle) -> bool {
    let shape = s.shape_outside.as_deref().and_then(|s| s.image.as_ref());
    s.background_urls.iter().any(Option::is_some)
        || s.list_style_image.is_some()
        || !s.cursor_images.is_empty()
        || s.content_image().is_some()
        || s.border_image.source_url.is_some()
        || s.mask_border.source_url.is_some()
        || s.mask.iter().any(|l| l.url.is_some())
        || matches!(shape, Some(ShapeOutsideImage::Url(_)))
}

/// The root of `tree`, if a box with one of `marks` is in the tree.
pub(crate) fn root(tree: &LayoutTree, marks: u8) -> Option<&LayoutBox> {
    tree.root.as_ref().filter(|b| of(b) & marks != 0)
}

/// Those of `list` with one of `marks`, on them or in them.
pub(crate) fn children(b: &LayoutBox, marks: u8) -> impl DoubleEndedIterator<Item = &LayoutBox> {
    let list: &[LayoutBox] = match b.children.marks() & marks {
        0 => &[],
        _ => &b.children,
    };
    list.iter().filter(move |c| of(c) & marks != 0)
}

/// The atomic inline boxes of `b` with one of `marks`, on them or in them.
pub(crate) fn atomics(b: &LayoutBox, marks: u8) -> impl DoubleEndedIterator<Item = &LayoutBox> {
    let atomics = b.lines.iter().flat_map(|l| &l.atomics);
    let atomics = atomics.map(|a| &a.layout);
    atomics.filter(move |c| of(c) & marks != 0)
}
