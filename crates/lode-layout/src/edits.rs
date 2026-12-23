//! Changing a few boxes in a copy of a layout tree.
//!
//! A copy shares its boxes with the tree it was made from until it is written to (see
//! [`crate::Children`]), and a walk that borrows every box for writing would copy them all. So
//! the walks that place sticky boxes and scroll containers read the original and note what is to
//! change ([`Edits::to`]); [`Edits::apply`] then copies the way to those boxes only.

use crate::LayoutBox;

/// Which box of its parent a box is.
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    Root,
    Child(u32),
    /// An atomic inline box: the line, and which one of it.
    Atomic(u32, u32),
}

/// The boxes walked so far (a box comes after its parent) and what to do to some of them.
pub(crate) struct Edits<E> {
    places: Vec<(u32, Slot)>,
    edits: Vec<(u32, E)>,
}

impl<E> Edits<E> {
    pub fn new() -> Edits<E> {
        Edits {
            places: Vec::new(),
            edits: Vec::new(),
        }
    }

    /// The number of the box in `slot` of box `parent`.
    pub fn enter(&mut self, parent: u32, slot: Slot) -> u32 {
        self.places.push((parent, slot));
        (self.places.len() - 1) as u32
    }

    /// Notes `edit` for box `at`. A box edited twice gets the edits in this order.
    pub fn to(&mut self, at: u32, edit: E) {
        self.edits.push((at, edit));
    }

    /// Does the edits to the boxes in `root`, which must have the shape of the walked tree.
    /// Boxes are edited from the last one walked, so an edit may remove what is in its box.
    pub fn apply(mut self, root: &mut LayoutBox, mut edit: impl FnMut(&mut LayoutBox, E)) {
        // Stable: two edits to one box stay in order.
        self.edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut path = Vec::new();
        for (at, e) in self.edits {
            path.clear();
            let mut next = at;
            loop {
                let (parent, slot) = self.places[next as usize];
                match slot {
                    Slot::Root => break,
                    slot => path.push(slot),
                }
                next = parent;
            }
            let mut b = &mut *root;
            for slot in path.iter().rev() {
                b = match *slot {
                    Slot::Root => b,
                    Slot::Child(i) => &mut b.children[i as usize],
                    Slot::Atomic(line, i) => &mut b.lines[line as usize].atomics[i as usize].layout,
                };
            }
            edit(b, e);
        }
    }
}

/// The boxes directly in `b` with their slots: the children, then the atomic inline boxes.
pub(crate) fn inside(b: &LayoutBox) -> impl Iterator<Item = (Slot, &LayoutBox)> {
    let children = b.children.iter().enumerate();
    let atomics = b.lines.iter().enumerate().flat_map(|(line, l)| {
        let atomics = l.atomics.iter().enumerate();
        atomics.map(move |(i, a)| (Slot::Atomic(line as u32, i as u32), &a.layout))
    });
    children
        .map(|(i, c)| (Slot::Child(i as u32), c))
        .chain(atomics)
}
