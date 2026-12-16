//! Writing modes in layout: the coordinate orientation of the layout pass, the
//! transposed style of a box in vertical writing modes, and the conversion of a
//! vertical subtree into its parent's coordinates.
//!
//! A vertical block formatting context is laid out by the horizontal block and
//! inline algorithms in transposed coordinates: the inline axis runs down
//! (`x'` is physical y) and the block axis runs along physical x (`y'`). The
//! physical sides of a box's computed style are mapped onto those axes by
//! [`transpose_computed`]: `left` / `right` become the physical top / bottom
//! sides and `width` / `height` swap; for `vertical-rl` `top` / `bottom` are
//! the physical right / left sides and for `vertical-lr` the physical left /
//! right sides. `writing-mode` and `text-orientation` are kept so inline
//! layout and painting still know the text is vertical.
//!
//! Boxes inside one orientation share a layout pass through
//! [`BoxStyle`], which hands out the transposed style for the current
//! [`Orientation`]. An orthogonal box (a vertical box in a horizontal parent or
//! the reverse) is laid out in its own orientation for its sizing phase and in
//! its parent's orientation for its positioning phase (CSS Writing Modes 3
//! §7.3): the child is laid out transposed, its used size gives the outer box
//! its width and height, and the box is placed by the parent's horizontal
//! block layout. Its size along the axis orthogonal to the parent's inline
//! axis uses the parent's block size when that is definite, else the fallback
//! available size: the initial containing block's size along the box's inline
//! axis (the viewport height for a vertical box). The ancestor scrollport and
//! max/min constraints are not added to the fallback (documented deviation).
//!
//! Not supported in vertical writing modes: floats, tables, flex and grid
//! containers, out-of-flow boxes, parallel `vertical-rl` / `vertical-lr`
//! changes inside one flow, and parallel mixed modes are laid out in their
//! parent's orientation. Text selection and find highlights keep their
//! horizontal offsets. Multicolumn auto-sizing of orthogonal block containers
//! is not applied: the auto inline size is the available inline size.

use std::cell::{Cell, OnceCell};
use std::ops::{Deref, DerefMut};

use lode_css::{BorderRadius, ComputedStyle, CornerRadius, Edges, SharedStyle, WritingMode};

/// The coordinate orientation of a layout pass.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum Orientation {
    #[default]
    Horizontal,
    VerticalRl,
    VerticalLr,
}

impl Orientation {
    pub(crate) fn from_writing_mode(w: WritingMode) -> Orientation {
        match w {
            WritingMode::HorizontalTb => Orientation::Horizontal,
            WritingMode::VerticalRl => Orientation::VerticalRl,
            WritingMode::VerticalLr => Orientation::VerticalLr,
        }
    }

    pub(crate) fn writing_mode(self) -> WritingMode {
        match self {
            Orientation::Horizontal => WritingMode::HorizontalTb,
            Orientation::VerticalRl => WritingMode::VerticalRl,
            Orientation::VerticalLr => WritingMode::VerticalLr,
        }
    }

    pub(crate) fn is_vertical(self) -> bool {
        !matches!(self, Orientation::Horizontal)
    }

    /// The physical direction of the inline axis: `+x` right for horizontal,
    /// `+y` down for vertical (layout coordinates always grow down along the
    /// transposed inline axis; `direction: rtl` reorders runs, not coordinates).
    fn inline_axis(self) -> (i8, i8) {
        match self {
            Orientation::Horizontal => (1, 0),
            Orientation::VerticalRl | Orientation::VerticalLr => (0, 1),
        }
    }

    /// The physical direction of the block axis.
    fn block_axis(self) -> (i8, i8) {
        match self {
            Orientation::Horizontal => (0, 1),
            Orientation::VerticalRl => (-1, 0),
            Orientation::VerticalLr => (1, 0),
        }
    }
}

thread_local! {
    static CURRENT: Cell<Orientation> = const { Cell::new(Orientation::Horizontal) };
}

pub(crate) fn current() -> Orientation {
    CURRENT.with(|c| c.get())
}

/// Restores the previous orientation when dropped.
pub(crate) struct OrientationGuard(Orientation);

pub(crate) fn enter(o: Orientation) -> OrientationGuard {
    let prev = CURRENT.with(|c| c.replace(o));
    OrientationGuard(prev)
}

impl Drop for OrientationGuard {
    fn drop(&mut self) {
        CURRENT.with(|c| c.set(self.0));
    }
}

pub(crate) fn is_vertical_layout() -> bool {
    current().is_vertical()
}

/// Whether a box with writing mode `w` must enter an orthogonal pass in the
/// current orientation. Parallel vertical modes (`vertical-rl` and `vertical-lr`)
/// stay in the parent's orientation (documented).
pub(crate) fn is_orthogonal(w: WritingMode) -> bool {
    Orientation::from_writing_mode(w).is_vertical() != current().is_vertical()
}

fn map_edges<T: Clone>(e: &Edges<T>, o: Orientation) -> Edges<T> {
    match o {
        Orientation::Horizontal => e.clone(),
        Orientation::VerticalRl => Edges {
            top: e.right.clone(),
            right: e.bottom.clone(),
            bottom: e.left.clone(),
            left: e.top.clone(),
        },
        Orientation::VerticalLr => Edges {
            top: e.left.clone(),
            right: e.bottom.clone(),
            bottom: e.right.clone(),
            left: e.top.clone(),
        },
    }
}

fn unmap_edges<T: Clone>(e: &Edges<T>, o: Orientation) -> Edges<T> {
    match o {
        Orientation::Horizontal => e.clone(),
        Orientation::VerticalRl => Edges {
            top: e.left.clone(),
            right: e.top.clone(),
            bottom: e.right.clone(),
            left: e.bottom.clone(),
        },
        Orientation::VerticalLr => Edges {
            top: e.left.clone(),
            right: e.bottom.clone(),
            bottom: e.right.clone(),
            left: e.top.clone(),
        },
    }
}

fn swap_radius(r: &CornerRadius) -> CornerRadius {
    CornerRadius {
        horizontal: r.vertical.clone(),
        vertical: r.horizontal.clone(),
    }
}

fn map_radius(b: &BorderRadius, o: Orientation) -> BorderRadius {
    match o {
        Orientation::Horizontal => b.clone(),
        Orientation::VerticalRl => BorderRadius {
            top_left: swap_radius(&b.top_right),
            top_right: swap_radius(&b.bottom_right),
            bottom_right: swap_radius(&b.bottom_left),
            bottom_left: swap_radius(&b.top_left),
        },
        Orientation::VerticalLr => BorderRadius {
            top_left: swap_radius(&b.top_left),
            top_right: swap_radius(&b.bottom_left),
            bottom_right: swap_radius(&b.bottom_right),
            bottom_left: swap_radius(&b.top_right),
        },
    }
}

fn unmap_radius(b: &BorderRadius, o: Orientation) -> BorderRadius {
    match o {
        Orientation::Horizontal => b.clone(),
        Orientation::VerticalRl => BorderRadius {
            top_right: swap_radius(&b.top_left),
            bottom_right: swap_radius(&b.top_right),
            bottom_left: swap_radius(&b.bottom_right),
            top_left: swap_radius(&b.bottom_left),
        },
        Orientation::VerticalLr => BorderRadius {
            top_left: swap_radius(&b.top_left),
            bottom_left: swap_radius(&b.top_right),
            bottom_right: swap_radius(&b.bottom_right),
            top_right: swap_radius(&b.bottom_left),
        },
    }
}

/// `s` with its physical sizing properties mapped to the layout axes of `o`.
pub(crate) fn transpose_computed(s: &ComputedStyle, o: Orientation) -> ComputedStyle {
    if o == Orientation::Horizontal {
        return s.clone();
    }
    let mut t = s.clone();
    t.width = s.height.clone();
    t.height = s.width.clone();
    t.min_width = s.min_height.clone();
    t.max_width = s.max_height.clone();
    t.min_height = s.min_width.clone();
    t.max_height = s.max_width.clone();
    t.size_keywords = lode_css::SizeKeywords {
        width: s.size_keywords.height.clone(),
        min_width: s.size_keywords.min_height.clone(),
        max_width: s.size_keywords.max_height.clone(),
        height: s.size_keywords.width.clone(),
        min_height: s.size_keywords.min_width.clone(),
        max_height: s.size_keywords.max_width.clone(),
    };
    t.margin = map_edges(&s.margin, o);
    t.padding = map_edges(&s.padding, o);
    t.inset = map_edges(&s.inset, o);
    t.scroll_margin = map_edges(&s.scroll_margin, o);
    t.scroll_padding = map_edges(&s.scroll_padding, o);
    t.border_width = map_edges(&s.border_width, o);
    t.border_style = map_edges(&s.border_style, o);
    t.border_color = map_edges(&s.border_color, o);
    t.border_radius = map_radius(&s.border_radius, o);
    t.contain_intrinsic_width = s.contain_intrinsic_height;
    t.contain_intrinsic_height = s.contain_intrinsic_width;
    t.border_spacing = (s.border_spacing.1, s.border_spacing.0);
    t
}

/// `s` (in the layout axes of `o`) converted back to physical properties.
pub(crate) fn untranspose_computed(s: &ComputedStyle, o: Orientation) -> ComputedStyle {
    if o == Orientation::Horizontal {
        return s.clone();
    }
    let mut t = s.clone();
    t.width = s.height.clone();
    t.height = s.width.clone();
    t.min_width = s.min_height.clone();
    t.max_width = s.max_height.clone();
    t.min_height = s.min_width.clone();
    t.max_height = s.max_width.clone();
    t.size_keywords = lode_css::SizeKeywords {
        width: s.size_keywords.height.clone(),
        min_width: s.size_keywords.min_height.clone(),
        max_width: s.size_keywords.max_height.clone(),
        height: s.size_keywords.width.clone(),
        min_height: s.size_keywords.min_width.clone(),
        max_height: s.size_keywords.max_width.clone(),
    };
    t.margin = unmap_edges(&s.margin, o);
    t.padding = unmap_edges(&s.padding, o);
    t.inset = unmap_edges(&s.inset, o);
    t.scroll_margin = unmap_edges(&s.scroll_margin, o);
    t.scroll_padding = unmap_edges(&s.scroll_padding, o);
    t.border_width = unmap_edges(&s.border_width, o);
    t.border_style = unmap_edges(&s.border_style, o);
    t.border_color = unmap_edges(&s.border_color, o);
    t.border_radius = unmap_radius(&s.border_radius, o);
    t.contain_intrinsic_width = s.contain_intrinsic_height;
    t.contain_intrinsic_height = s.contain_intrinsic_width;
    t.border_spacing = (s.border_spacing.1, s.border_spacing.0);
    t
}

/// A box's physical style plus its transposed copies for the two vertical
/// orientations, made on first use. Everything outside a layout pass reads the
/// physical style (the current orientation is horizontal).
#[derive(Clone)]
pub(crate) struct BoxStyle {
    inner: SharedStyle,
    rl: OnceCell<SharedStyle>,
    lr: OnceCell<SharedStyle>,
}

impl BoxStyle {
    pub(crate) fn new(inner: SharedStyle) -> BoxStyle {
        BoxStyle {
            inner,
            rl: OnceCell::new(),
            lr: OnceCell::new(),
        }
    }

    pub(crate) fn physical(&self) -> &SharedStyle {
        &self.inner
    }

    pub(crate) fn physical_mut(&mut self) -> &mut SharedStyle {
        &mut self.inner
    }

    fn oriented_shared(&self) -> &SharedStyle {
        match current() {
            Orientation::Horizontal => &self.inner,
            Orientation::VerticalRl => self.rl.get_or_init(|| {
                SharedStyle::new(transpose_computed(&self.inner, Orientation::VerticalRl))
            }),
            Orientation::VerticalLr => self.lr.get_or_init(|| {
                SharedStyle::new(transpose_computed(&self.inner, Orientation::VerticalLr))
            }),
        }
    }
}

impl From<ComputedStyle> for BoxStyle {
    fn from(s: ComputedStyle) -> BoxStyle {
        BoxStyle::new(SharedStyle::new(s))
    }
}

impl From<SharedStyle> for BoxStyle {
    fn from(s: SharedStyle) -> BoxStyle {
        BoxStyle::new(s)
    }
}

impl From<&SharedStyle> for BoxStyle {
    fn from(s: &SharedStyle) -> BoxStyle {
        BoxStyle::new(s.clone())
    }
}

impl Deref for BoxStyle {
    type Target = SharedStyle;
    fn deref(&self) -> &SharedStyle {
        self.oriented_shared()
    }
}

impl DerefMut for BoxStyle {
    fn deref_mut(&mut self) -> &mut SharedStyle {
        // Mutations happen in box generation, before any layout pass (horizontal).
        &mut self.inner
    }
}

impl PartialEq for BoxStyle {
    fn eq(&self, other: &BoxStyle) -> bool {
        **self == **other
    }
}

impl std::fmt::Debug for BoxStyle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.fmt(f)
    }
}

/// Maps a rect in child layout coordinates (content-box origin `c` of the child,
/// size `c.width` x `c.height`) into the parent's layout coordinates (content
/// box `p`), when the child's orientation `child` is orthogonal to `parent`.
/// `p.width` equals `c.height` and `p.height` equals `c.width` (the axes swap).
pub(crate) fn map_rect(
    r: crate::Rect,
    c: (crate::Point, f32, f32),
    p: (crate::Point, f32, f32),
    child: Orientation,
    parent: Orientation,
) -> crate::Rect {
    let flip_block = dot(child.block_axis(), parent.inline_axis()) < 0;
    let flip_inline = dot(child.inline_axis(), parent.block_axis()) < 0;
    let (cx, cy, cw, ch) = (c.0.x, c.0.y, c.1, c.2);
    let (px, py, pw, ph) = (p.0.x, p.0.y, p.1, p.2);
    let lx = r.x - cx;
    let ly = r.y - cy;
    let x = if flip_block {
        px + pw - (ly + r.height)
    } else {
        px + ly
    };
    let y = if flip_inline {
        py + ph - (lx + r.width)
    } else {
        py + lx
    };
    let _ = (ch, cw);
    crate::Rect {
        x,
        y,
        width: r.height,
        height: r.width,
    }
}

fn dot(a: (i8, i8), b: (i8, i8)) -> i32 {
    i32::from(a.0) * i32::from(b.0) + i32::from(a.1) * i32::from(b.1)
}

/// Maps a point in child layout coordinates into the parent's layout
/// coordinates (a point has no size, so a block-axis flip does not subtract
/// the item's extent).
pub(crate) fn map_point(
    q: crate::Point,
    c: (crate::Point, f32, f32),
    p: (crate::Point, f32, f32),
    child: Orientation,
    parent: Orientation,
) -> crate::Point {
    let flip_block = dot(child.block_axis(), parent.inline_axis()) < 0;
    let flip_inline = dot(child.inline_axis(), parent.block_axis()) < 0;
    let lx = q.x - c.0.x;
    let ly = q.y - c.0.y;
    let x = if flip_block {
        p.0.x + p.1 - ly
    } else {
        p.0.x + ly
    };
    let y = if flip_inline {
        p.0.y + p.2 - lx
    } else {
        p.0.y + lx
    };
    crate::Point { x, y }
}

fn map_edge_sizes(e: &crate::EdgeSizes, o: Orientation) -> crate::EdgeSizes {
    match o {
        Orientation::Horizontal => *e,
        Orientation::VerticalRl => crate::EdgeSizes {
            top: e.right,
            right: e.bottom,
            bottom: e.left,
            left: e.top,
        },
        Orientation::VerticalLr => crate::EdgeSizes {
            top: e.left,
            right: e.bottom,
            bottom: e.right,
            left: e.top,
        },
    }
}

fn unmap_edge_sizes(e: &crate::EdgeSizes, o: Orientation) -> crate::EdgeSizes {
    match o {
        Orientation::Horizontal => *e,
        Orientation::VerticalRl => crate::EdgeSizes {
            top: e.left,
            right: e.top,
            bottom: e.right,
            left: e.bottom,
        },
        Orientation::VerticalLr => crate::EdgeSizes {
            top: e.left,
            right: e.bottom,
            bottom: e.right,
            left: e.top,
        },
    }
}

pub(crate) fn convert_edge_sizes(
    e: &crate::EdgeSizes,
    from: Orientation,
    to: Orientation,
) -> crate::EdgeSizes {
    if from == to {
        return *e;
    }
    map_edge_sizes(&unmap_edge_sizes(e, from), to)
}

type Frame = (crate::Point, f32, f32);

fn convert_rect(
    r: crate::Rect,
    c: Frame,
    p: Frame,
    child: Orientation,
    parent: Orientation,
) -> crate::Rect {
    map_rect(r, c, p, child, parent)
}

fn convert_point(
    q: crate::Point,
    c: Frame,
    p: Frame,
    child: Orientation,
    parent: Orientation,
) -> crate::Point {
    map_point(q, c, p, child, parent)
}

/// The parent's inline coordinate of a child block-axis coordinate `at` (absolute in the
/// child's document coordinates), which is the baseline's position across a vertical line.
fn map_block_scalar(at: f32, c: Frame, p: Frame, child: Orientation, parent: Orientation) -> f32 {
    convert_point(crate::Point { x: c.0.x, y: at }, c, p, child, parent).x
}

fn convert_fragment(
    f: &mut crate::TextFragment,
    c: Frame,
    p: Frame,
    child: Orientation,
    parent: Orientation,
) {
    f.origin = convert_point(f.origin, c, p, child, parent);
    for d in &mut f.decorations {
        d.y = map_block_scalar(d.y, c, p, child, parent);
    }
    if let Some(m) = f.emphasis.as_mut() {
        m.origin = convert_point(m.origin, c, p, child, parent);
    }
}

fn convert_lines(
    lines: &mut crate::Lines,
    c: Frame,
    p: Frame,
    child: Orientation,
    parent: Orientation,
) {
    for line in lines.iter_mut() {
        let vertical = line.fragments.iter().any(|f| f.orientation.is_vertical())
            || line
                .atomics
                .iter()
                .any(|a| a.layout.style.writing_mode.is_vertical());
        line.rect = convert_rect(line.rect, c, p, child, parent);
        if vertical {
            line.baseline = map_block_scalar(line.baseline, c, p, child, parent);
        } else {
            line.baseline = convert_point(
                crate::Point {
                    x: line.baseline,
                    y: c.0.y,
                },
                c,
                p,
                child,
                parent,
            )
            .y;
        }
        for f in &mut line.fragments {
            convert_fragment(f, c, p, child, parent);
        }
        for ib in &mut line.inline_boxes {
            ib.rect = convert_rect(ib.rect, c, p, child, parent);
            ib.border = convert_edge_sizes(&ib.border, child, parent);
            if let Some(o) = ib.outline.as_mut() {
                let _ = o;
            }
        }
        for a in &mut line.atomics {
            convert_box_recursive(&mut a.layout, c, p, child, parent);
        }
    }
}

/// Converts `b`'s dimensions (in the child's layout coordinates) into the parent's
/// coordinates, with its content-box origin and size coming from the mapping of `c` to `p`.
fn convert_box_recursive(
    b: &mut crate::LayoutBox,
    c: Frame,
    p: Frame,
    child: Orientation,
    parent: Orientation,
) {
    let content = b.dimensions.content;
    let mapped = convert_rect(content, c, p, child, parent);
    b.dimensions.content = mapped;
    b.dimensions.padding = convert_edge_sizes(&b.dimensions.padding, child, parent);
    b.dimensions.border = convert_edge_sizes(&b.dimensions.border, child, parent);
    b.dimensions.margin = convert_edge_sizes(&b.dimensions.margin, child, parent);
    let c2 = (
        crate::Point {
            x: content.x,
            y: content.y,
        },
        content.width,
        content.height,
    );
    let p2 = (
        crate::Point {
            x: mapped.x,
            y: mapped.y,
        },
        mapped.width,
        mapped.height,
    );
    convert_lines(&mut b.lines, c2, p2, child, parent);
    if let Some(marker) = b.marker.as_mut() {
        match marker {
            crate::ListMarker::Bullet { rect, .. } => {
                *rect = convert_rect(*rect, c2, p2, child, parent);
            }
            crate::ListMarker::Text(f) => convert_fragment(f, c2, p2, child, parent),
        }
    }
    for child_box in &mut b.children {
        convert_box_recursive(child_box, c2, p2, child, parent);
    }
}

/// Converts the children, lines and marker of `root` (in `child`'s layout coordinates) so
/// they sit in `parent`'s coordinates, with `root`'s content box mapped from `c` to `p`.
pub(crate) fn convert_descendants(
    root: &mut crate::LayoutBox,
    c: Frame,
    p: Frame,
    child: Orientation,
    parent: Orientation,
) {
    convert_lines(&mut root.lines, c, p, child, parent);
    if let Some(marker) = root.marker.as_mut() {
        match marker {
            crate::ListMarker::Bullet { rect, .. } => {
                *rect = convert_rect(*rect, c, p, child, parent);
            }
            crate::ListMarker::Text(f) => convert_fragment(f, c, p, child, parent),
        }
    }
    for child_box in &mut root.children {
        convert_box_recursive(child_box, c, p, child, parent);
    }
}

/// Converts a whole vertical root box laid out in `child` orientation into physical
/// document coordinates. Its content box keeps its physical origin from the physical
/// margins, borders and padding, with width and height swapped.
pub(crate) fn convert_root_box(
    root: &mut crate::LayoutBox,
    child: Orientation,
    parent: Orientation,
) {
    let content = root.dimensions.content;
    let c = (
        crate::Point {
            x: content.x,
            y: content.y,
        },
        content.width,
        content.height,
    );
    let margin = unmap_edge_sizes(&root.dimensions.margin, child);
    let border = unmap_edge_sizes(&root.dimensions.border, child);
    let padding = unmap_edge_sizes(&root.dimensions.padding, child);
    let x = margin.left + border.left + padding.left;
    let y = margin.top + border.top + padding.top;
    let width = content.height;
    let height = content.width;
    root.dimensions.content = crate::Rect {
        x,
        y,
        width,
        height,
    };
    root.dimensions.margin = convert_edge_sizes(&root.dimensions.margin, child, parent);
    root.dimensions.border = convert_edge_sizes(&root.dimensions.border, child, parent);
    root.dimensions.padding = convert_edge_sizes(&root.dimensions.padding, child, parent);
    // The root's own lines and children used its old content box as their frame.
    let p = (crate::Point { x, y }, width, height);
    convert_descendants(root, c, p, child, parent);
}
