//! Changing a few boxes in a copy of a layout tree.
//!
//! A copy shares its boxes with the tree it was made from until it is written to (see
//! [`crate::Children`]), and a walk that borrows every box for writing would copy them all. So
//! the walks that place sticky boxes and scroll containers read the original and note what is to
//! change ([`Edits::to`]); [`Edits::apply`] then copies the way to those boxes only.

use crate::{LayoutBox, LayoutTree, Point, content_origin, marks};

/// Which box of its parent a box is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Root,
    Child(u32),
    /// An atomic inline box: the line, and which one of it.
    Atomic(u32, u32),
}

/// Where a box is in a layout tree and in the copies made of it: the way from the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoxPath {
    slots: Vec<Slot>,
    /// Where it tells of a change: that is only in what the box paints before its contents, its
    /// background, borders, shadows and picture.
    pub own: bool,
}

impl BoxPath {
    /// The boxes on the way in `tree`, the root first and the box itself last. Ends early where the
    /// tree has no such box.
    pub fn boxes<'t>(&self, tree: &'t LayoutTree) -> impl Iterator<Item = &'t LayoutBox> {
        let mut last = tree.root.as_ref();
        let below = self.slots.iter().map_while(move |slot| {
            last = match *slot {
                Slot::Root => last,
                Slot::Child(i) => last?.children.get(i as usize),
                Slot::Atomic(line, i) => {
                    let line = last?.lines.get(line as usize)?;
                    line.atomics.get(i as usize).map(|a| &a.layout)
                }
            };
            last
        });
        tree.root.iter().chain(below)
    }

    /// [`BoxPath::boxes`], each with where the origin of the content box of its parent is in the
    /// document.
    pub(crate) fn framed<'t>(
        &self,
        tree: &'t LayoutTree,
    ) -> impl Iterator<Item = (&'t LayoutBox, Point)> {
        self.boxes(tree).scan(Point::default(), |own, b| {
            let frame = *own;
            *own = content_origin(b, frame);
            Some((b, frame))
        })
    }

    /// The box in `tree`, if it has it.
    pub(crate) fn find<'t>(&self, tree: &'t LayoutTree) -> Option<&'t LayoutBox> {
        let mut boxes = self.boxes(tree);
        (boxes.by_ref().count() == self.slots.len() + 1).then(|| self.boxes(tree).last())?
    }
}

/// Where the boxes that `pick` picks are.
pub fn box_paths(tree: &LayoutTree, mut pick: impl FnMut(&LayoutBox) -> bool) -> Vec<BoxPath> {
    let mut edits = Edits::new();
    edits.walk(tree, |b| pick(b).then_some(()));
    edits.paths()
}

/// Gives the boxes at `paths` in `to`, a copy of `from` with boxes moved or left out, the styles
/// and the replaced content that they have in `from`.
pub fn copy_boxes(from: &LayoutTree, to: &mut LayoutTree, paths: &[BoxPath]) {
    for path in paths {
        if let Some(b) = path.find(from)
            && path.find(to).is_some()
            && let Some(root) = &mut to.root
        {
            let copy = at_path(root, path.slots.iter().copied());
            copy.style = b.style.clone();
            // What is in a box that was emptied stays out.
            if copy.replaced.is_some() {
                copy.replaced.clone_from(&b.replaced);
            }
            let looks = |b: &LayoutBox| -> Vec<usize> {
                b.lines.iter().map(|l| l.inline_boxes.len()).collect()
            };
            if b.lines.iter().any(|l| !l.inline_boxes.is_empty()) && looks(copy) == looks(b) {
                for (l, from) in copy.lines.iter_mut().zip(b.lines.iter()) {
                    for (ib, from) in l.inline_boxes.iter_mut().zip(&from.inline_boxes) {
                        ib.background_color = from.background_color;
                        ib.border_color = from.border_color;
                    }
                }
            }
        }
    }
}

/// Calls `edit` for the boxes of `tree` that `pick` picks, and tells where they are.
pub(crate) fn edit_where(
    tree: &mut LayoutTree,
    mut pick: impl FnMut(&LayoutBox) -> bool,
    mut edit: impl FnMut(&mut LayoutBox),
) -> Vec<BoxPath> {
    let mut edits = Edits::new();
    edits.walk(tree, |b| pick(b).then_some(()));
    let paths = edits.paths();
    if let Some(root) = &mut tree.root {
        edits.apply(root, |b, ()| edit(b));
    }
    paths
}

/// The box `slots` lead to, from the root; the boxes on the way are no longer shared.
fn at_path(root: &mut LayoutBox, slots: impl Iterator<Item = Slot>) -> &mut LayoutBox {
    let mut b = root;
    for slot in slots {
        b = match slot {
            Slot::Root => b,
            Slot::Child(i) => &mut b.children[i as usize],
            Slot::Atomic(line, i) => &mut b.lines[line as usize].atomics[i as usize].layout,
        };
    }
    b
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

    /// Walks all of `tree` and notes the edits that `pick` gives.
    fn walk(&mut self, tree: &LayoutTree, mut pick: impl FnMut(&LayoutBox) -> Option<E>) {
        let mut stack: Vec<(&LayoutBox, u32)> = Vec::new();
        if let Some(root) = &tree.root {
            stack.push((root, self.enter(0, Slot::Root)));
        }
        while let Some((b, at)) = stack.pop() {
            if let Some(edit) = pick(b) {
                self.to(at, edit);
            }
            for (slot, c) in inside(b) {
                stack.push((c, self.enter(at, slot)));
            }
        }
    }

    /// The number of the box at `path`, as if that way had been walked.
    pub fn enter_path(&mut self, path: &BoxPath) -> u32 {
        let root = self.enter(0, Slot::Root);
        path.slots
            .iter()
            .fold(root, |at, slot| self.enter(at, *slot))
    }

    /// Notes `edit` for box `at`. A box edited twice gets the edits in this order.
    pub fn to(&mut self, at: u32, edit: E) {
        self.edits.push((at, edit));
    }

    pub fn edits(&self) -> impl Iterator<Item = &E> {
        self.edits.iter().map(|(_, e)| e)
    }

    /// Does the edits to the boxes in `root`, which must have the shape of the walked tree.
    /// Boxes are edited from the last one walked, so an edit may remove what is in its box.
    pub fn apply(mut self, root: &mut LayoutBox, mut edit: impl FnMut(&mut LayoutBox, E)) {
        // Stable: two edits to one box stay in order.
        self.edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut path = Vec::new();
        for (at, e) in self.edits {
            path.clear();
            Self::way(&self.places, at, &mut path);
            edit(at_path(root, path.iter().rev().copied()), e);
        }
    }

    /// The way from box `at` up to the root.
    fn way(places: &[(u32, Slot)], at: u32, path: &mut Vec<Slot>) {
        let mut next = at;
        loop {
            let (parent, slot) = places[next as usize];
            match slot {
                Slot::Root => break,
                slot => path.push(slot),
            }
            next = parent;
        }
    }

    /// Where the boxes with edits are, in the order of the edits.
    pub fn paths(&self) -> Vec<BoxPath> {
        let path = |&(at, _): &(u32, E)| {
            let mut path = Vec::new();
            Self::way(&self.places, at, &mut path);
            path.reverse();
            BoxPath {
                slots: path,
                own: true,
            }
        };
        self.edits.iter().map(path).collect()
    }
}

/// Those of [`inside`] that have one of `marks`, on them or in them.
pub(crate) fn inside_with(b: &LayoutBox, marks: u8) -> impl Iterator<Item = (Slot, &LayoutBox)> {
    let skip = match b.children.marks() & marks {
        0 => b.children.len(),
        _ => 0,
    };
    (inside(b).skip(skip)).filter(move |(_, c)| marks::of(c) & marks != 0)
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
