//! Lodestone paint: display lists and CPU rasterization (tiny-skia).
//!
//! CONTRACT (shared with lodestone): the public types and the signatures of
//! `build_display_list`, `rasterize`, `rasterize_viewport` and `encode_png` must not change without
//! the architect's agreement.
//!
//! Clipping: `PushClip`/`PopClip` clip rects, borders, text, decorations and composited opacity
//! layers to a rectangle (nested clips intersect, at most [`MAX_CLIP_DEPTH`] stack entries per
//! layer). Clip edges snap to device pixels. Rects and borders are clipped geometrically; text
//! crossing a clip edge goes through a scratch pixmap the size of its visible extent. A layer
//! opened inside a clip is allocated and composited only within it; a clip opened inside a
//! layer applies to that layer's content. Display-list building also drops items wholly
//! outside the open clips.
//!
//! Transforms: a box with a 2D `transform` is wrapped in `PushTransform`/`PopTransform`; a
//! transform with a perspective row (or a direct child of a `perspective` element) is wrapped
//! in `PushTransform3d`/`PopTransform` with a homography. The rasterizer paints the group
//! untransformed into an offscreen surface (so text, clips and nested groups work unchanged)
//! and composites it with the matrix (or samples it per destination pixel bilinearly through
//! the inverse homography); clips of ancestors apply to the composited result. A box with a
//! corner on or behind the viewer plane paints nothing. The group counts as a stacking
//! context: it paints as one unit at the box's place in tree order. See [`transform`] for
//! the matrix maths and its limits.
//!
//! Filters: a box with a `filter` is wrapped in `PushFilter`/`PopFilter` (innermost of its opacity
//! layer and transform group, so the filter runs in the box's own coordinates). The rasterizer
//! paints the group into an offscreen surface, runs the chain (see [`filter_bounds`] for how far
//! it spreads the content) and composites the result; clips of ancestors apply to the result.
//! The group is a stacking context, like a transform group.
//!
//! Backdrop filters: a box with `backdrop-filter` other than `none` is wrapped in
//! `PushBackdropFilter`/`PopBackdropFilter` (outermost of its groups). The rasterizer paints
//! the group into an offscreen surface whose inside is first filled, in the box's border box
//! cut by an anti-aliased mask of `border-radius`, with the backdrop of the surface below
//! run through the filter functions (Filter Effects 2), spatial ones sampling with the mirror
//! edge mode at the border box; the box's background, border and content then paint over it.
//! The group's opacity fades the whole result and the surface is
//! a backdrop root for descendants' backdrop filters; clips outside the group apply to its
//! result. Hit testing is unaffected.
//!
//! Clip paths: a box with a `clip-path` other than `none` is wrapped in
//! `PushClipPath`/`PopClipPath` (inside its transform group, outside its filter group, so the
//! filtered result is what is clipped). The rasterizer paints the group into an offscreen
//! surface limited to the shape's bounding box and multiplies the surface by the shape's
//! anti-aliased coverage (see [`ClipShape`]) before compositing it. A group that does not fit the
//! layer caps paints nothing: the safe fallback is to lose the element, never to show it outside
//! its shape. Hit testing treats the shape as a clip. The group is a stacking context.
//!
//! Masks: a box with a `mask-image` is wrapped in `PushMask`/`PopMask` (inside its transform group,
//! outside its clip-path and filter groups). The rasterizer paints the group into an offscreen
//! surface limited to the union of the mask layers' painting areas, rasterizes each gradient layer,
//! turns it into coverage (alpha, or luminance times alpha), composes the layers bottom-up with
//! `mask-composite` and multiplies the surface by the result (see [`MaskLayer`]). A group over
//! [`MAX_MASK_PIXELS`], or past the frame's [`MAX_MASK_WORK`], paints nothing (never unmasked
//! content). The mask does not affect hit testing (CSS Masking 1 §6.1). The group is a stacking
//! context.
//!
//! Blending: a box with `mix-blend-mode` other than `normal`, or with `isolation: isolate`, is
//! wrapped in `PushBlend`/`PopBlend` (outermost: outside its opacity layer, transform and filter
//! groups, so the faded, moved and filtered result is what blends). The group is painted into
//! its own offscreen surface, which also isolates it: blended descendants blend only with what
//! is inside that surface, never with the page (Compositing and Blending 1 §3.2). The surface
//! is composited onto the surface below (the backdrop) with the mode. A group that does not fit
//! the layer caps is painted straight into the surface below with normal blending, so its
//! content shows, unblended and not isolated. `isolation: isolate` on a box that already has a
//! group (opacity < 1, transform, filter) adds no extra surface. Any other stacking context
//! is a group in the same way when a box that blends paints in it, except the root.
//!
//! Painting order: CSS 2.1 Appendix E. Positioned boxes and stacking contexts with the same
//! `z-index` paint in document tree order ([`lode_layout::LayoutBox::order`]), although layout puts
//! out-of-flow boxes after the in-flow children of their containing block. Within a stacking
//! context (or any box that paints atomically: a float, an `inline-block` or other atomic inline,
//! a positioned box) the in-flow block-level boxes paint their backgrounds
//! and borders first (step 4), then the floats of the context in tree order (step 5, each as if
//! it were a stacking context of its own), then the inline content (text, list markers, atomic
//! inline boxes, outlines; step 7). Hit testing follows the same order.
//!
//! Pixel snapping: the straight edges of every box that paints (a background rectangle, a
//! decoration line, a rounded rectangle's straight sides, a border ring's outer and inner edges,
//! a square list marker, the content of an `<img>`, and the painting area of a `background` layer and the area of each of
//! its tiles, which is the positioning area with `background-size: auto`) snap to the nearest
//! whole device pixel, as clip edges do. Every border width and `border-image` piece width snaps
//! as a line width (CSS Values 4 §"snap a length as a line width"): at least one device pixel
//! while it is above zero, so that a border that paints never disappears, and otherwise rounded
//! down to whole device pixels. The cascade already snaps a computed `border-width` and
//! `outline-width` with the same function ([`lode_css::snap_line_width`]), so layout
//! allocates the widths this paints.
//!
//! This is a deliberate deviation from an exact rendering, which anti-aliases each edge at its
//! fractional position: a border and the background under it there get different coverage, and
//! overlapping rectangles blend into each other along their edges. With snapping, boxes that
//! abut cover exactly the pixels between them, in any paint order. Each edge rounds on its own,
//! so an edge moves by less than half a device pixel and a box can be one device pixel bigger
//! or smaller than layout. Only the area a tile paints snaps: the tile's place, the distance
//! between repeated tiles and a gradient's shape stay as laid out, so the number of tiles (and a
//! `round` or `space` tiling's whole number of them) does not change. Curved edges (corners,
//! discs), text, shadows and mask layers are not snapped: they are
//! anti-aliased as drawn. Inside a transform, filter, mask or clip-path group the snapping is
//! to that group's surface, which has the same scale as the frame.

mod adopt;
mod background;
mod background_image;
mod border_image;
mod clip_path;
mod color_bitmap;
mod controls;
mod damage;
mod filter;
mod frame_fixed;
mod gradient;
mod image;
mod mask;
mod png_encode;
mod shade;
mod spots;
mod targets;
pub use lode_layout::transform;

pub use damage::{Damage, DamageRect, damage, paint_bounds, paint_rects_in};

pub use background::MAX_TILE_SIZE;
pub use border_image::MAX_BORDER_IMAGE_TILES;
pub use clip_path::{ClipShape, TextRun};
pub use filter::{
    MAX_FILTER_BLUR, MAX_FILTER_BLURS, MAX_FILTER_OFFSET, MAX_FILTER_PIXELS, MAX_FILTER_WORK,
    filter_bounds, filter_growth, filter_matrix,
};
pub use frame_fixed::follows_viewport;
pub use gradient::{ColorStop, GradientShape};
pub use mask::{
    MAX_MASK_PIXELS, MAX_MASK_TILES, MAX_MASK_WORK, MaskBorderLayer, MaskGradient, MaskImage,
    MaskLayer,
};
pub use spots::{PaintInputs, build_display_list_again, repaint_boxes, same_effects};
pub use targets::PaintedTarget;
pub use transform::Matrix;

use std::collections::HashMap;

use lode_css::{
    BorderRadius, BorderStyle, Color, CornerShape, CornerShapes, Edges, FilterFunction,
    LengthPercentage,
};
use lode_image::blur::{box_blur_h, box_blur_radii, box_blur_v};
use lode_layout::{BulletShape, DecorationKind, EdgeSizes, ListMarker, Point, Rect, Size};
use lode_text::{FontId, PathCmd, ShapedGlyph};
use tiny_skia::{FillRule, Mask, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

/// The two radii of one corner, in px (both non-negative and finite), and its shape
/// (CSS Borders 4 §3.7): `superellipse(K)` with `round` as `K = 1`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Radius {
    pub x: f32,
    pub y: f32,
    pub shape: CornerShape,
}

impl Default for Radius {
    fn default() -> Radius {
        Radius {
            x: 0.0,
            y: 0.0,
            shape: CornerShape::ROUND,
        }
    }
}

/// Resolved corner radii of a border box, in px, after the overlap scaling of
/// CSS Backgrounds 3 §5.5.
///
/// Rounded shapes affect the box's own background and border and, for `overflow` other than
/// `visible` on both axes, the clip of its descendants (the rounded padding edge, see
/// `overflow_clip`).
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct CornerRadii {
    pub top_left: Radius,
    pub top_right: Radius,
    pub bottom_right: Radius,
    pub bottom_left: Radius,
}

/// Whether every radius of `style` resolves to 0 against any border box: a length or
/// percentage that is not positive (NaN included). `calc()` radii are left to the full
/// resolution. Cheaper than comparing with [`BorderRadius::ZERO`], which also compares the
/// `calc()` payloads.
fn no_radius(style: &BorderRadius) -> bool {
    let zero = |v: &LengthPercentage| match *v {
        LengthPercentage::Px(p) | LengthPercentage::Percent(p) => p <= 0.0 || p.is_nan(),
        LengthPercentage::Calc(_) => false,
    };
    [
        &style.top_left,
        &style.top_right,
        &style.bottom_right,
        &style.bottom_left,
    ]
    .iter()
    .all(|c| zero(&c.horizontal) && zero(&c.vertical))
}

/// Radii are capped here so that sums of them stay finite for any input.
const MAX_RADIUS: f32 = 1e7;

/// Largest `box-shadow` blur radius painted, in CSS px; larger values are treated as this.
pub const MAX_SHADOW_BLUR: f32 = 100.0;

/// Most pixels of the working buffers (one byte each) of a single shadow; a shadow that would
/// need more is not painted. Visible frames of ordinary size are far below this.
pub const MAX_SHADOW_PIXELS: u64 = 1 << 26;

/// Distance, in CSS px, past the shadow shape that a blur of radius `blur` can reach.
fn shadow_reach(blur: f32) -> f32 {
    1.5 * blur.clamp(0.0, MAX_SHADOW_BLUR) + 4.0
}

/// The area a [`DisplayItem::TextShadow`] can paint, in document px: the generous extent of
/// the text (as culled by the rasterizer) and of its decoration `lines`, moved by `offset` and
/// grown by the blur reach (which uses the capped blur).
pub fn text_shadow_bounds(
    origin: Point,
    font_size: f32,
    glyphs: &[ShapedGlyph],
    lines: &[Rect],
    offset: Point,
    blur: f32,
    skew: f32,
) -> Rect {
    shadow_run_bounds(
        origin, font_size, glyphs, lines, offset, blur, skew, None, 0.,
    )
}

#[allow(clippy::too_many_arguments)]
fn shadow_run_bounds(
    origin: Point,
    font_size: f32,
    glyphs: &[ShapedGlyph],
    lines: &[Rect],
    offset: Point,
    blur: f32,
    skew: f32,
    vertical: Option<&lode_layout::VerticalText>,
    stroke_width: f32,
) -> Rect {
    let advance: f32 = glyphs.iter().map(|g| g.x_advance).sum();
    // A synthetic oblique leans the ink sideways by up to `skew_reach` (see `glyph_path`).
    let lean = skew_reach(skew, font_size);
    let mut e = Extent {
        x0: origin.x - 0.5 * font_size - lean,
        y0: origin.y - 2.0 * font_size,
        x1: origin.x + advance + 0.5 * font_size + lean,
        y1: origin.y + font_size,
    };
    if let Some(v) = vertical {
        e = Extent {
            x0: origin.x.min(v.center) - 2. * font_size - lean,
            x1: origin.x.max(v.center) + 2. * font_size + lean,
            y0: origin.y - 1.5 * font_size,
            y1: origin.y + advance + 1.5 * font_size,
        };
    }
    for l in lines {
        if let Some(r) = Extent::of_rect(*l) {
            e = e.union(r);
        }
    }
    let reach = shadow_reach(blur) + 2. * stroke_width.clamp(0., lode_css::MAX_TEXT_STROKE_WIDTH);
    Rect {
        x: e.x0 + offset.x - reach,
        y: e.y0 + offset.y - reach,
        width: e.x1 - e.x0 + 2.0 * reach,
        height: e.y1 - e.y0 + 2.0 * reach,
    }
}

/// The area a [`DisplayItem::BoxShadow`] can paint, in document px: for an outer shadow the
/// border box moved by the offset and grown by spread and blur reach, for an inset one the
/// border box. Used for culling, layer bounds and the [`DisplayIndex`]; NaN inputs give NaN.
pub fn shadow_bounds(rect: Rect, offset: Point, blur: f32, spread: f32, inset: bool) -> Rect {
    if inset {
        return rect;
    }
    let grow = spread.max(0.0) + shadow_reach(blur);
    Rect {
        x: rect.x + offset.x - grow,
        y: rect.y + offset.y - grow,
        width: rect.width + 2.0 * grow,
        height: rect.height + 2.0 * grow,
    }
}

impl CornerRadii {
    pub const ZERO: CornerRadii = CornerRadii {
        top_left: Radius {
            x: 0.0,
            y: 0.0,
            shape: CornerShape::ROUND,
        },
        top_right: Radius {
            x: 0.0,
            y: 0.0,
            shape: CornerShape::ROUND,
        },
        bottom_right: Radius {
            x: 0.0,
            y: 0.0,
            shape: CornerShape::ROUND,
        },
        bottom_left: Radius {
            x: 0.0,
            y: 0.0,
            shape: CornerShape::ROUND,
        },
    };

    /// Whether every corner is square: every radius is zero (a corner's shape only matters
    /// while both of its radii are positive).
    pub fn is_zero(&self) -> bool {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
        .iter()
        .all(|r| r.x == 0.0 && r.y == 0.0)
    }

    /// Resolves computed radii against a `width` x `height` border box with the initial
    /// `round` corner shape; [`CornerRadii::resolve_shaped`] applies `corner-shape`.
    pub fn resolve(style: &BorderRadius, width: f32, height: f32) -> CornerRadii {
        Self::resolve_shaped(style, &CornerShapes::ROUND, width, height)
    }

    /// [`CornerRadii::resolve`] with each corner's `corner-shape` (CSS Borders 4 §3.7: the
    /// superellipse parameter K, with `round` as 1, `bevel` 0, `scoop` -1, `squircle` 2,
    /// `square` +infinity and `notch` -infinity).
    pub fn resolve_shaped(
        style: &BorderRadius,
        shapes: &CornerShapes,
        width: f32,
        height: f32,
    ) -> CornerRadii {
        // Most boxes have no `border-radius`: every radius resolves to 0 whatever the size.
        if no_radius(style)
            || !(width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0)
        {
            return Self::ZERO;
        }
        let one = |v: &LengthPercentage, basis: f32| {
            let px = match *v {
                LengthPercentage::Px(p) => p,
                LengthPercentage::Percent(p) => p / 100.0 * basis,
                LengthPercentage::Calc(ref c) => c.resolve(basis),
            };
            if px.is_nan() {
                0.0
            } else {
                px.clamp(0.0, MAX_RADIUS)
            }
        };
        let corner = |c: &lode_css::CornerRadius, shape: CornerShape| Radius {
            x: one(&c.horizontal, width),
            y: one(&c.vertical, height),
            shape,
        };
        CornerRadii {
            top_left: corner(&style.top_left, shapes.top_left),
            top_right: corner(&style.top_right, shapes.top_right),
            bottom_right: corner(&style.bottom_right, shapes.bottom_right),
            bottom_left: corner(&style.bottom_left, shapes.bottom_left),
        }
        .scaled_to_fit(width, height)
    }

    /// §5.5: when the radii on any side sum to more than that side, every radius is multiplied
    /// by the smallest `side / sum` factor.
    pub fn scaled_to_fit(self, width: f32, height: f32) -> CornerRadii {
        // Zero radii (of either sign) stay zero: the cleaning below makes them +0.
        if self.is_zero() {
            return Self::ZERO;
        }
        // Hand-built radii may be NaN, infinite or negative: treat those as 0 and cap the rest.
        let clean = |r: Radius| {
            let c = |v: f32| {
                if v.is_finite() && v > 0.0 {
                    v.min(MAX_RADIUS)
                } else {
                    0.0
                }
            };
            Radius {
                x: c(r.x),
                y: c(r.y),
                shape: r.shape,
            }
        };
        let this = CornerRadii {
            top_left: clean(self.top_left),
            top_right: clean(self.top_right),
            bottom_right: clean(self.bottom_right),
            bottom_left: clean(self.bottom_left),
        };
        let mut f = 1.0f32;
        let mut limit = |side: f32, sum: f32| {
            if sum > side {
                f = f.min(side / sum);
            }
        };
        limit(width, this.top_left.x + this.top_right.x);
        limit(width, this.bottom_left.x + this.bottom_right.x);
        limit(height, this.top_left.y + this.bottom_left.y);
        limit(height, this.top_right.y + this.bottom_right.y);
        if !(f.is_finite() && f >= 0.0) {
            return Self::ZERO;
        }
        if f >= 1.0 {
            return this;
        }
        let s = |r: Radius| Radius {
            x: r.x * f,
            y: r.y * f,
            shape: r.shape,
        };
        CornerRadii {
            top_left: s(this.top_left),
            top_right: s(this.top_right),
            bottom_right: s(this.bottom_right),
            bottom_left: s(this.bottom_left),
        }
    }

    /// The radii of the inner (padding) edge: each outer radius minus the adjacent border
    /// widths, floored at 0, keeping the corner shape. CSS Borders 4 §3.9.4 offsets the curves
    /// from the outer contour (`Computing a contoured path`); here the inner curve keeps the
    /// same superellipse parameter at the reduced radii, which matches the spec for `round`,
    /// `square`, `squircle` at equal insets and is a deliberate approximation for `bevel`,
    /// `scoop` and asymmetric insets.
    fn inset(self, w: EdgeSizes) -> CornerRadii {
        let r = |r: Radius, dx: f32, dy: f32| Radius {
            x: (r.x - dx).max(0.0),
            y: (r.y - dy).max(0.0),
            shape: r.shape,
        };
        CornerRadii {
            top_left: r(self.top_left, w.left, w.top),
            top_right: r(self.top_right, w.right, w.top),
            bottom_right: r(self.bottom_right, w.right, w.bottom),
            bottom_left: r(self.bottom_left, w.left, w.bottom),
        }
    }
}

/// A scroll container whose content is painted unscrolled in a [`DisplayItem::PushScroll`]
/// group, for the rasterizer (or a compositor) to move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollLayer {
    /// The container's element, or for a container in a nested document an alias the embedder
    /// gave it ([`lode_dom::NodeId::alias`]).
    pub node: lode_dom::NodeId,
    /// The scroll offset the list shows, in CSS px (`x` to the right, `y` down).
    pub offset: Point,
    /// The container's overflow clip rectangle (its padding box), in document px.
    pub port: Rect,
    /// The greatest horizontal offset, in CSS px (0 when the user cannot scroll it sideways).
    pub max_x: f32,
    /// The greatest vertical offset, in CSS px (0 when the user cannot scroll it up and down).
    pub max_y: f32,
    /// A vertical wheel that cannot move the container further scrolls the page
    /// (`overscroll-behavior-y: auto`).
    pub chain: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DisplayItem {
    SolidRect {
        rect: Rect,
        color: Color,
    },
    /// Border of a box: `rect` is the border box, `widths` are inward.
    Border {
        rect: Rect,
        widths: EdgeSizes,
        colors: Edges<Color>,
        styles: Edges<BorderStyle>,
    },
    /// A [`DisplayItem::SolidRect`] with rounded corners (`radii` is never all zero in lists
    /// built by [`build_display_list`]).
    RoundedRect {
        rect: Rect,
        color: Color,
        radii: CornerRadii,
    },
    /// A [`DisplayItem::Border`] whose outer edge has rounded corners; the inner edge uses the
    /// outer radii minus the border widths.
    RoundedBorder {
        rect: Rect,
        widths: EdgeSizes,
        colors: Edges<Color>,
        styles: Edges<BorderStyle>,
        radii: CornerRadii,
    },
    /// One `box-shadow` layer of the box with border box `rect`, border `widths` and corner
    /// `radii` (CSS Backgrounds 3 §7.2). An outer shadow (`inset == false`) is the border box
    /// moved by `offset`, grown by `spread` and blurred, painted only outside the border box;
    /// an inset shadow is painted only inside the padding box, everywhere outside the padding
    /// box moved by `offset` and shrunk by `spread` (blurred). `blur` is the CSS blur radius
    /// (a Gaussian of standard deviation `blur / 2`, approximated by three box blurs) and is
    /// capped at [`MAX_SHADOW_BLUR`]; see [`shadow_bounds`] for the area an item can touch.
    BoxShadow {
        rect: Rect,
        widths: EdgeSizes,
        radii: CornerRadii,
        color: Color,
        offset: Point,
        blur: f32,
        spread: f32,
        inset: bool,
    },
    /// A gradient background layer (linear, radial or conic, repeating or not): `tile` is the
    /// gradient image (the background positioning area, the padding box), repeated in both
    /// directions and painted only inside `rect` (the border box, the painting area), with the
    /// rounded corners `radii` (zero for square corners). `shape` is the geometry of the tile at
    /// its place in `tile`; `stops` run `0.0..=1.0` (non-decreasing, at least one) and are
    /// interpolated linearly in straight sRGB (premultiplied interpolation is already baked
    /// in by subdividing the stops). With `repeat` the linear or radial shape repeats the
    /// stops outward instead of padding with the end colours (the stops are one period; a
    /// conic shape carries its period itself). At most [`MAX_GRADIENT_TILES`] tiles paint.
    /// With `fixed` (`background-attachment: fixed`) `tile` and `shape` are in viewport
    /// coordinates (the positioning area is the viewport) and the rasterizer moves them by the
    /// scroll offset, so the image stays put while the page scrolls; `rect` stays in document
    /// coordinates.
    Gradient {
        rect: Rect,
        tile: Rect,
        tiling: Tiling,
        radii: CornerRadii,
        shape: GradientShape,
        repeat: bool,
        stops: Vec<ColorStop>,
        fixed: bool,
    },
    /// A `background-image: url()` layer: the decoded `image` stretched to `tile` (the size and
    /// place from `background-size` and `-position` in the positioning area), repeated per
    /// `tiling` and painted only inside `rect` (the painting area) with the rounded corners
    /// `radii`. Bilinear filtering. At most [`MAX_BACKGROUND_IMAGE_TILES`] tiles paint when the
    /// tiles are not seamless (`space`); `repeat` and `round` are one shader pattern with no cap.
    BackgroundImage {
        rect: Rect,
        tile: Rect,
        tiling: Tiling,
        radii: CornerRadii,
        image: std::sync::Arc<lode_image::DecodedImage>,
        /// As for [`DisplayItem::Gradient`]: `tile` is in viewport coordinates.
        fixed: bool,
    },
    /// A `border-image` with a gradient source (CSS Backgrounds 3 §6). `rect` is the border
    /// image area (the border box grown by `border-image-outset`), the size of the gradient
    /// image. `slice` are the slice offsets into that image (px; top, right, bottom, left; each
    /// within the image) and `widths` the used border-image widths of the four sides (px, in
    /// the same order, already scaled to fit). The nine parts are drawn per §6.5: the corners
    /// stretched, the edges and (with `fill`) the middle per `repeat` (horizontal, vertical);
    /// a region that would need more than [`MAX_BORDER_IMAGE_TILES`] tiles is stretched.
    /// `shape`, `gradient_repeat` and `stops` describe the gradient as for
    /// [`DisplayItem::Gradient`], with the image at `rect`. Not clipped by `border-radius`.
    BorderImage {
        rect: Rect,
        slice: [f32; 4],
        widths: [f32; 4],
        fill: bool,
        repeat: [lode_css::BorderImageRepeat; 2],
        shape: GradientShape,
        gradient_repeat: bool,
        stops: Vec<ColorStop>,
    },
    /// A `border-image` with a `url()` image source (CSS Backgrounds 3 §6): `rect` is the
    /// border image area, `slice` the slice offsets in the image as it is `natural` px large and
    /// `widths` the used border-image widths (px, already scaled to fit). The nine parts are drawn as for
    /// [`DisplayItem::BorderImage`], with each slice of the image scaled onto its piece.
    /// Not clipped by `border-radius`.
    BorderImageUrl {
        rect: Rect,
        slice: [f32; 4],
        widths: [f32; 4],
        fill: bool,
        repeat: [lode_css::BorderImageRepeat; 2],
        image: std::sync::Arc<lode_image::DecodedImage>,
        natural: (f32, f32),
    },
    /// A replaced element's image (`<img>`), drawn at `dest` and clipped to `rect` (the
    /// element's content box, in document px); `dest` is the image's place inside the box from
    /// `object-fit` and `object-position` (equal to `rect` for `fill`). Drawn with `rendering`
    /// (bilinear with a box-filtered reduction for big shrinks, or nearest neighbour) and the
    /// box's opacity. `radii` round the corners the way the box's `border-radius` rounds its
    /// content edge (zero for square corners). See the `image` module.
    Image {
        rect: Rect,
        dest: Rect,
        rendering: lode_css::ImageRendering,
        image: std::sync::Arc<lode_image::DecodedImage>,
        radii: CornerRadii,
    },
    /// A replaced element's image with an `object-view-box` (CSS Images 5 §5.1): like
    /// [`DisplayItem::Image`], but only the part of the image inside `view` (a rectangle in
    /// image pixels, which may extend past the image; outside the image is transparent) is
    /// drawn. `dest` places the view box, whose size is the element's natural size for
    /// `object-fit` and `object-position`. See the `image` module.
    ImageView {
        rect: Rect,
        dest: Rect,
        view: Rect,
        rendering: lode_css::ImageRendering,
        image: std::sync::Arc<lode_image::DecodedImage>,
        radii: CornerRadii,
    },
    /// A list bullet inside `rect`: a filled circle, a hollow circle (stroked
    /// inside `rect`) or a filled square.
    Bullet {
        shape: BulletShape,
        rect: Rect,
        color: Color,
    },
    /// A shaped run; glyph positions accumulate from `origin` (baseline). `skew` is the
    /// horizontal shear of a synthetic oblique (0 = upright): outlines are sheared about the
    /// baseline while positions and advances stay those of the upright glyphs.
    Text {
        origin: Point,
        font: FontId,
        font_size: f32,
        color: Color,
        glyphs: std::sync::Arc<[ShapedGlyph]>,
        /// The font palette for COLR v0 colour glyphs: `font-palette` resolved against the
        /// matching `@font-palette-values` rule (CSS Fonts 4 §7.4); the default is `normal`.
        font_palette: lode_css::ResolvedFontPalette,
        skew: f32,
        /// How the glyphs are painted in a vertical writing mode (`None` for horizontal text):
        /// each glyph upright or rotated 90° clockwise (CSS Writing Modes 4 §5.1).
        vertical: Option<lode_layout::VerticalText>,
    },
    /// The outline of a text run stroked with `-webkit-text-stroke-width` and
    /// `-webkit-text-stroke-color`: every glyph outline is stroked `width` CSS px wide, centred
    /// on the outline, in `color`. `origin`, `skew` and `vertical` are the run's own (see
    /// [`DisplayItem::Text`]). Painted next to the run's [`DisplayItem::Text`]: after it (over
    /// the fill) unless `paint-order` puts `stroke` before `fill`. A width of 0 draws nothing.
    TextStroke {
        origin: Point,
        font_size: f32,
        color: Color,
        width: f32,
        glyphs: std::sync::Arc<[ShapedGlyph]>,
        skew: f32,
        vertical: Option<lode_layout::VerticalText>,
    },
    /// One `text-shadow` layer of a text fragment (CSS Text Decoration 3 §4.1): the glyphs of
    /// the run at `origin` plus its decoration lines `lines` (all of them, line-throughs
    /// too), moved by `offset`, blurred like a box shadow (`blur` is the CSS blur radius,
    /// capped at [`MAX_SHADOW_BLUR`]) and tinted with `color`. Emitted below the fragment's
    /// underlines, overlines and text, the last layer of the list first; see
    /// [`text_shadow_bounds`] for the area an item can touch.
    TextShadow {
        vertical: Option<lode_layout::VerticalText>,
        stroke_width: f32,
        origin: Point,
        font: FontId,
        font_size: f32,
        glyphs: std::sync::Arc<[ShapedGlyph]>,
        lines: Vec<Rect>,
        color: Color,
        offset: Point,
        blur: f32,
        /// The synthetic oblique of the text (see [`DisplayItem::Text`]), so the shadow leans
        /// with its glyphs.
        skew: f32,
    },
    /// One text decoration line (a solid rectangle spanning a text fragment). Underlines and
    /// overlines are emitted before the fragment's text, line-throughs after it.
    Decoration {
        kind: DecorationKind,
        rect: Rect,
        color: Color,
    },
    /// Starts a group painted into an offscreen layer and composited with `opacity`
    /// (`0.0..1.0`) at the matching [`DisplayItem::PopLayer`]. `bounds` covers everything the
    /// group paints; the rasterizer allocates no more than `bounds` intersected with the
    /// visible region. Groups nest. See [`MAX_LAYER_DEPTH`] for the nesting bound.
    PushLayer {
        bounds: Rect,
        opacity: f32,
    },
    /// Ends the innermost open [`DisplayItem::PushLayer`]. An unmatched pop is ignored and
    /// layers still open at the end of the list are closed there.
    PopLayer,
    /// Starts a 2D transform group: everything painted until the matching
    /// [`DisplayItem::PopTransform`] (its items are in the untransformed coordinates of the
    /// box, in document px) is painted into an offscreen surface and composited through
    /// `matrix` (`[a, b, c, d, e, f]` as in CSS `matrix()`, document px to document px, the
    /// `transform-origin` already folded in; always finite and invertible in lists built by
    /// [`build_display_list`]). `bounds` covers everything the group paints, untransformed.
    /// Clips opened before the group apply to the transformed result, not to the group's own
    /// items (which have clips of their own). Groups nest and compose; a group that would
    /// need more than [`MAX_TRANSFORM_PIXELS`] pixels, or nests deeper than
    /// [`MAX_LAYER_DEPTH`] with other offscreen groups, paints nothing.
    PushTransform {
        bounds: Rect,
        matrix: [f32; 6],
    },
    /// Starts a projective transform group: like [`DisplayItem::PushTransform`], but its
    /// matrix is a homography (`[a, b, c, d, e, f, g, h, i]`, row-major) mapping local
    /// document px to document px with `(x', y') = ((a x + b y + c) / w, (d x + e y + f) / w)`,
    /// `w = g x + h y + i`. Points with `w <= 0` are on or behind the viewer plane and paint
    /// nothing; a box with a corner on or behind it paints nothing. The rasterizer samples
    /// the offscreen surface per pixel (bilinearly, premultiplied) inside the visible region,
    /// bounded by [`MAX_TRANSFORM_PIXELS`] source pixels and the same number of destination
    /// pixels per group. Ends with [`DisplayItem::PopTransform`].
    PushTransform3d {
        bounds: Rect,
        matrix: [f32; 9],
    },
    /// Ends the innermost open [`DisplayItem::PushTransform`] or
    /// [`DisplayItem::PushTransform3d`] (or layer: groups share one stack, and lists built
    /// by [`build_display_list`] nest them properly).
    PopTransform,
    /// Starts a `position: fixed` group: everything painted until the matching
    /// [`DisplayItem::PopFixed`] is positioned relative to the viewport, not the page (CSS
    /// Positioned Layout 3 §3.4). Its items are in the viewport coordinates the layout used (the
    /// document at scroll (0, 0)); the rasterizer moves them by the scroll offset it paints
    /// with, so one list is right at any scroll offset (horizontal and vertical) and scale, the
    /// way `fixed` background layers are. Clips opened before the group do not apply to it (the
    /// containing block of a `fixed` box is the viewport, so no `overflow` ancestor clips it).
    /// Lists built by [`build_display_list`] never put one inside a transform or filter group (a
    /// box inside those is positioned relative to its ancestor and scrolls with it, CSS
    /// Transforms 1 §2) or inside another fixed group. A fixed group in a nested
    /// document is flattened into the nested document's page (it scrolls with the frame).
    PushFixed,
    /// Ends the innermost open [`DisplayItem::PushFixed`]. An unmatched pop is ignored.
    PopFixed,
    /// Starts a `position: sticky` group: everything painted until the matching
    /// [`DisplayItem::PopSticky`] is a sticky box (its stacking context) at its place in flow,
    /// which the rasterizer moves down by `shift` for the viewport's scroll offset (rounded to
    /// whole device pixels), so one list is right at any vertical scroll offset. Clips opened
    /// before the group still apply, where they are. Lists built by
    /// [`build_display_list_with_sticky`] put one only around a box whose shift the layout left
    /// to the painter ([`lode_layout::viewport_for_compositor`]): never inside a transform,
    /// filter, fixed or other sticky group.
    PushSticky {
        shift: lode_layout::StickyShift,
    },
    /// Ends the innermost open [`DisplayItem::PushSticky`]. An unmatched pop is ignored.
    PopSticky,
    /// Starts the content of a scroll container that a compositor may scroll by itself
    /// ([`ScrollLayer`]): everything painted until the matching [`DisplayItem::PopScroll`] is
    /// at its place for scroll offset zero, and the rasterizer moves it up and left by
    /// `scroll.offset` (rounded to whole device pixels), so a compositor can draw the same
    /// content at another offset. The group sits right inside the container's overflow clip
    /// (`PushClip` of [`ScrollLayer::port`]), once for each run of the container's content
    /// (its block backgrounds, its inline content, each positioned descendant). Lists built by
    /// [`build_display_list_with_layers`] put one only around the content of a container the
    /// caller named.
    PushScroll {
        scroll: ScrollLayer,
    },
    /// Ends the innermost open [`DisplayItem::PushScroll`]. An unmatched pop is ignored.
    PopScroll,
    /// Starts a filter group: everything painted until the matching
    /// [`DisplayItem::PopFilter`] (in the same coordinates as the items around it) is painted
    /// into an offscreen surface, run through `filters` in order (Filter Effects 1) and
    /// composited. `bounds` covers everything the group paints after filtering, that is the
    /// content grown by the blur and drop-shadow reach (see [`filter_bounds`]); the surface
    /// covers `bounds` limited to what can reach the visible region. Clips opened before the
    /// group apply to the filtered result, not to the group's own items. A group that would
    /// need more than [`MAX_FILTER_PIXELS`] pixels, nests deeper than [`MAX_LAYER_DEPTH`]
    /// with other offscreen groups, or would take the frame's filter work past
    /// [`MAX_FILTER_WORK`], paints nothing. A `drop-shadow()` without a colour is black.
    PushFilter {
        bounds: Rect,
        filters: Vec<FilterFunction>,
    },
    /// Ends the innermost open [`DisplayItem::PushFilter`] (groups share one stack, like
    /// [`DisplayItem::PopTransform`]).
    PopFilter,
    /// Starts a `backdrop-filter` group (Filter Effects 2 §3): an offscreen surface covering
    /// `bounds` (the content extent and `rect`). Before anything paints into it, the surface is
    /// filled inside `rect`, clipped to the rounded corners `radii`, with the parent surface
    /// behind it run through `filters` (the backdrop root image; spatial filters sample it
    /// with the mirror edge mode at `rect`); everything painted until the matching
    /// [`DisplayItem::PopBackdropFilter`] then
    /// paints over that result. `opacity` fades the whole group, filtered backdrop included.
    /// Clips opened before the group apply to its result (and the backdrop is read only within
    /// them). The surface is also a backdrop root: a descendant's `backdrop-filter` samples the
    /// content of this surface, not the page behind it. A group over [`MAX_LAYER_PIXELS`] or
    /// [`MAX_LAYER_DEPTH`] paints its content straight into the surface below, without the
    /// backdrop effect; a backdrop over [`MAX_FILTER_PIXELS`], or filter work past
    /// [`MAX_FILTER_WORK`], leaves the backdrop unfiltered.
    PushBackdropFilter {
        bounds: Rect,
        rect: Rect,
        radii: CornerRadii,
        filters: Vec<FilterFunction>,
        opacity: f32,
    },
    /// Ends the innermost open [`DisplayItem::PushBackdropFilter`] (groups share one stack).
    PopBackdropFilter,
    /// Starts a blend group: everything painted until the matching [`DisplayItem::PopBlend`] is
    /// painted into an offscreen surface (which isolates it, see the module docs) and composited
    /// onto what is behind it with `mode`; `Normal` is a plain isolated group
    /// (`isolation: isolate`). `bounds` covers everything the group paints; the surface covers
    /// `bounds` limited to the visible region. A group that would exceed [`MAX_LAYER_PIXELS`]
    /// or [`MAX_LAYER_DEPTH`] is painted with normal blending straight into the surface below.
    PushBlend {
        bounds: Rect,
        mode: lode_css::BlendMode,
    },
    /// Ends the innermost open [`DisplayItem::PushBlend`] (groups share one stack).
    PopBlend,
    /// Starts a background blend group (Compositing and Blending 1 §7.1): everything painted
    /// until the matching [`DisplayItem::PopBackgroundBlend`] is painted into an offscreen
    /// surface that isolates the box's background from the element's backdrop, so each image
    /// layer blends with the background colour and the layers below it. With `copy` (the
    /// root box's background propagated to the canvas), the surface starts with the pixels
    /// behind the group (the canvas colour) instead of transparent. `bounds` covers
    /// everything the group paints; the surface covers `bounds` limited to the visible
    /// region. A group that would exceed [`MAX_LAYER_PIXELS`] or [`MAX_LAYER_DEPTH`] paints
    /// its layers with normal blending straight into the surface below, and the blend groups
    /// of its layers are suppressed too. An empty group paints nothing.
    PushBackgroundBlend {
        bounds: Rect,
        copy: bool,
    },
    /// Ends the innermost open [`DisplayItem::PushBackgroundBlend`] (groups share one stack).
    PopBackgroundBlend,
    /// Starts a clip-path group: everything painted until the matching
    /// [`DisplayItem::PopClipPath`] is painted into an offscreen surface (covering `bounds`
    /// limited to the shape's bounding box and the visible region), multiplied by the coverage
    /// of `shape` (anti-aliased, in document px) and composited. A group that would exceed
    /// [`MAX_LAYER_PIXELS`] or [`MAX_LAYER_DEPTH`] paints nothing.
    PushClipPath {
        bounds: Rect,
        shape: Box<ClipShape>,
    },
    /// Ends the innermost open [`DisplayItem::PushClipPath`] (groups share one stack).
    PopClipPath,
    /// Starts a mask group: everything painted until the matching [`DisplayItem::PopMask`] is
    /// painted into an offscreen surface (covering `bounds` limited to `area`, the union of the
    /// layers' painting areas, and the visible region), multiplied by the composed `layers`
    /// (top-most first, CSS Masking 1 §6) and composited. A group that would exceed
    /// [`MAX_MASK_PIXELS`], [`MAX_LAYER_PIXELS`] or [`MAX_LAYER_DEPTH`], or take the frame's mask
    /// work past [`MAX_MASK_WORK`], paints nothing. `area` is `None` when a layer has `no-clip`.
    PushMask {
        bounds: Rect,
        area: Option<Rect>,
        layers: Vec<MaskLayer>,
    },
    /// Ends the innermost open [`DisplayItem::PushMask`] (groups share one stack).
    PopMask,
    /// Starts clipping everything painted until the matching [`DisplayItem::PopClip`] (rects,
    /// borders, text, decorations and composited layers) to `rect`, in document px. Nested clips
    /// intersect. The rasterizer snaps the rectangle to device pixels. An empty rectangle hides
    /// everything inside. See [`MAX_CLIP_DEPTH`] for the nesting bound.
    PushClip {
        rect: Rect,
    },
    /// Ends the innermost open [`DisplayItem::PushClip`] of the same layer; an unmatched pop is
    /// ignored. A clip must be closed inside the layer it was opened in.
    PopClip,
}

/// Paint commands in painting order, in document coordinates (px).
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayList {
    pub background: Color,
    pub items: Vec<DisplayItem>,
}

/// A rendered image: tightly packed, straight-alpha RGBA8, row-major.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

/// Bounding box accumulator for the items of one open layer.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Extent {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Extent {
    fn of(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Extent> {
        [x0, y0, x1, y1]
            .iter()
            .all(|v| v.is_finite())
            .then_some(Extent { x0, y0, x1, y1 })
    }
    fn of_rect(r: Rect) -> Option<Extent> {
        Extent::of(r.x, r.y, r.x + r.width, r.y + r.height)
    }
    /// The overlap, or `None` when it has no area.
    fn intersect(self, o: Extent) -> Option<Extent> {
        let r = Extent {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        };
        (r.x1 > r.x0 && r.y1 > r.y0).then_some(r)
    }
    fn union(self, o: Extent) -> Extent {
        Extent {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }
    fn rect(self) -> Rect {
        Rect {
            x: self.x0,
            y: self.y0,
            width: self.x1 - self.x0,
            height: self.y1 - self.y0,
        }
    }
}

/// An opacity made safe for painting: NaN is 1, the rest is clamped to `0..=1`.
fn sane_opacity(o: f32) -> f32 {
    if o.is_nan() { 1.0 } else { o.clamp(0.0, 1.0) }
}

/// `c` with its alpha multiplied by `f` (`0..=1`).
fn fade_edges(c: Edges<Color>, f: f32) -> Edges<Color> {
    Edges {
        top: fade(c.top, f),
        right: fade(c.right, f),
        bottom: fade(c.bottom, f),
        left: fade(c.left, f),
    }
}

fn fade(c: Color, f: f32) -> Color {
    if f >= 1.0 {
        return c;
    }
    Color {
        a: (f32::from(c.a) * f.max(0.0)).round().clamp(0.0, 255.0) as u8,
        ..c
    }
}

/// Collects display items and tracks the extent of every open layer, so layer bounds cost
/// O(1) per item however deeply layers nest.
struct ListBuilder {
    items: Vec<DisplayItem>,
    /// Open layers: index of the `PushLayer` item and the extent of what it contains so far.
    open: Vec<(usize, Option<Extent>)>,
    /// Open clips: index of the `PushClip` item and the intersection of all open clips so far
    /// (a zero-area extent when nothing can be visible).
    clips: Vec<(usize, Extent)>,
    /// Hit regions and clips for [`HitMap`], recorded only when `record_hits` is set.
    record_hits: bool,
    hits: Vec<DisplayItem>,
    hit_owners: Vec<Option<lode_dom::NodeId>>,
    /// The clips of the scope outside each open transform group (innermost last): items inside
    /// a group are in its own untransformed space, so they are not tested against them.
    saved_clips: Vec<Vec<(usize, Extent)>>,
    /// The open transform groups in the hit list (innermost last): the index of the group's
    /// `PushTransform` there and the extent of its hit targets so far, in its local space.
    hit_open: Vec<(usize, Option<Extent>)>,
    /// Outline rings emitted so far for inline fragments (see [`MAX_INLINE_OUTLINES`]).
    inline_outlines: usize,
    /// The outlines that waited for the end of a context when the last one began.
    waiting: usize,
    /// The viewport at the origin, the positioning area of `background-attachment: fixed`.
    viewport: Rect,
    /// The scroll offsets of the scrolled containers ([`lode_layout::LayoutTree::scroll_offsets`]).
    scrolled: lode_dom::NodeMap<(f32, f32)>,
    /// Open stacking contexts with a `transform` or `filter` (the box and its descendants are
    /// inside): a `fixed` background layer is a `scroll` one there.
    no_fixed: usize,
    /// Remaining resolved stops for gradient backgrounds repeated over inline fragments.
    inline_stops: usize,
    /// Open boxes that stop a `position: fixed` descendant from being fixed to the viewport:
    /// transformed and filtered contexts, and a fixed group itself. (Layout makes only those the
    /// containing block of a fixed box; a fixed box under any other ancestor is a child of the
    /// root box in the layout tree, so no `opacity`, `clip-path`, `mask` or `overflow` of an
    /// ancestor reaches it.)
    fixed_blocked: usize,
    /// The vertical shifts of the sticky boxes the rasterizer places, by node.
    sticky: lode_dom::NodeMap<lode_layout::StickyShift>,
    /// The scroll containers whose content the rasterizer moves, by node.
    scrollers: lode_dom::NodeMap<ScrollLayer>,
    /// Where the stacking contexts are that can be painted again alone (with `record_hits`).
    spots: Vec<spots::Spot>,
    /// The spot that each of `spots` is in, with the number of groups and of clips that were open
    /// when it began, and those that have not ended.
    spot_parents: Vec<(Option<usize>, (usize, usize))>,
    spots_open: Vec<usize>,
    motion: Vec<Candidate>,
    /// The boxes whose own items get a spot, too.
    wanted: Vec<spots::Of>,
    /// What the part that it paints is in, when it is not the whole page.
    outside: Option<spots::Around>,
}

/// Most outline rings painted for inline element fragments (one per line fragment of an inline
/// element with an `outline`) in one display list; later fragments get no outline.
pub const MAX_INLINE_OUTLINES: usize = 4096;

/// The matrix of a transform group for hit testing.
#[derive(Copy, Clone)]
enum HitTransform {
    Affine([f32; 6]),
    Projective([f32; 9]),
}

impl HitTransform {
    fn bounds_rect(self, rect: Rect) -> Option<Rect> {
        match self {
            HitTransform::Affine(m) => transform::Matrix::from_f32(m).bounds_rect(rect),
            HitTransform::Projective(m) => transform::Homography::from_f32(m).bounds_rect(rect),
        }
    }
}

impl ListBuilder {
    fn new(
        tree: &lode_layout::LayoutTree,
        record_hits: bool,
        sticky: &lode_dom::NodeMap<lode_layout::StickyShift>,
        scrollers: &lode_dom::NodeMap<ScrollLayer>,
    ) -> ListBuilder {
        ListBuilder {
            items: Vec::new(),
            open: Vec::new(),
            clips: Vec::new(),
            record_hits,
            hits: Vec::new(),
            hit_owners: Vec::new(),
            saved_clips: Vec::new(),
            hit_open: Vec::new(),
            inline_outlines: 0,
            waiting: 0,
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: tree.viewport.width,
                height: tree.viewport.height,
            },
            scrolled: tree.scroll_offsets.clone(),
            no_fixed: 0,
            inline_stops: MAX_INLINE_GRADIENT_STOPS,
            fixed_blocked: 0,
            sticky: sticky.clone(),
            scrollers: scrollers.clone(),
            spots: Vec::new(),
            spot_parents: Vec::new(),
            spots_open: Vec::new(),
            motion: Vec::new(),
            wanted: Vec::new(),
            outside: None,
        }
    }

    /// Whether a sticky group is open.
    fn in_sticky(&self) -> bool {
        let sticky = |i| matches!(self.items.get(i), Some(DisplayItem::PushSticky { .. }));
        self.outside.is_some_and(|o| o.sticky) || self.open.iter().any(|&(i, _)| sticky(i))
    }

    /// Takes the items from `start` on out again.
    fn drop_items(&mut self, start: usize) {
        self.items.truncate(start);
        self.drop_spots(|s| s.items.start >= start);
    }

    /// Records the area `rect` (rounded by `radii`) of `node` as a hit target at the current
    /// paint position. Empty and non-finite areas are skipped.
    fn hit_region(&mut self, rect: Rect, radii: CornerRadii, node: lode_dom::NodeId) {
        if !self.record_hits
            || !(rect.width > 0.0 && rect.height > 0.0)
            || Extent::of_rect(rect).is_none()
        {
            return;
        }
        let color = Color::TRANSPARENT;
        if let (Some(e), Some(top)) = (Extent::of_rect(rect), self.hit_open.last_mut()) {
            top.1 = Some(top.1.map_or(e, |t| t.union(e)));
        }
        self.hits.push(if radii.is_zero() {
            DisplayItem::SolidRect { rect, color }
        } else {
            DisplayItem::RoundedRect { rect, color, radii }
        });
        self.hit_owners.push(Some(node));
    }

    // Keep transparent targets in the pointer walk, but not the page reader's
    // painted targets. These markers live only in the hit list.
    fn begin_transparent_hits(&mut self) {
        self.hit_clip(DisplayItem::PushLayer {
            bounds: Rect::default(),
            opacity: 0.0,
        });
    }

    fn inline_hit(&mut self, rect: Rect, node: lode_dom::NodeId, opacity: f32) {
        if opacity <= 0.0 {
            self.begin_transparent_hits();
        }
        self.hit_region(rect, CornerRadii::ZERO, node);
        if opacity <= 0.0 {
            self.hit_clip(DisplayItem::PopLayer);
        }
    }

    fn hit_clip(&mut self, item: DisplayItem) {
        if self.record_hits {
            self.hits.push(item);
            self.hit_owners.push(None);
        }
    }

    /// Adds an item. Items wholly outside the open clips are dropped, and the extent that
    /// grows the open layers is limited to the clip.
    fn push(&mut self, item: DisplayItem, extent: Option<Extent>) {
        let extent = match (extent, self.clips.last()) {
            (Some(e), Some(&(_, clip))) => match e.intersect(clip) {
                Some(visible) => Some(visible),
                None => return,
            },
            (e, _) => e,
        };
        if let (Some(e), Some(top)) = (extent, self.open.last_mut()) {
            top.1 = Some(top.1.map_or(e, |t| t.union(e)));
        }
        self.items.push(item);
    }

    /// [`ListBuilder::push`] with the extent computed only when an open clip or layer needs it.
    fn push_lazy(&mut self, item: DisplayItem, extent: impl FnOnce() -> Option<Extent>) {
        if self.clips.is_empty() && self.open.is_empty() {
            // What `push` does without clips and layers.
            self.items.push(item);
        } else {
            self.push(item, extent());
        }
    }

    fn push_clip(&mut self, rect: Rect) {
        // An empty (or non-finite) clip is stored as a zero-area extent, which culls everything.
        let empty = Extent {
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: 0.0,
        };
        let eff = match (Extent::of_rect(rect), self.clips.last()) {
            (Some(own), Some(&(_, outer))) => outer.intersect(own),
            (Some(own), None) => Some(own),
            (None, _) => None,
        };
        self.clips.push((self.items.len(), eff.unwrap_or(empty)));
        self.items.push(DisplayItem::PushClip { rect });
        self.hit_clip(DisplayItem::PushClip { rect });
    }

    /// Closes the innermost clip; one that contains nothing is removed.
    fn pop_clip(&mut self) {
        let Some((idx, _)) = self.clips.pop() else {
            return;
        };
        self.hit_clip(DisplayItem::PopClip);
        if self.items.len() == idx + 1 {
            self.drop_items(idx);
        } else {
            self.items.push(DisplayItem::PopClip);
        }
    }

    /// Paints a nested document into `content` (see [`build_display_list_with_frames`]).
    /// Paints the nested document `frame` into the iframe content box `content`; with `layer`
    /// (the iframe is one of the builder's `scrollers`), unscrolled in a scroll group that
    /// moves it by the frame's scroll offset.
    fn push_frame(&mut self, content: Rect, frame: &FrameContent, layer: Option<ScrollLayer>) {
        let (Some(area), true) = (
            Extent::of_rect(content),
            content.width > 0.0
                && content.height > 0.0
                && frame.scroll_y.is_finite()
                && frame.scroll_x.is_finite(),
        ) else {
            return;
        };
        self.push_clip(content);
        self.push(
            DisplayItem::SolidRect {
                rect: content,
                color: frame.background,
            },
            Some(area),
        );
        // In a scroll group the document is at its unscrolled place, and the group covers all
        // of it (the scroll can show any part); otherwise it is moved by the scroll and the
        // group covers its visible region.
        let (shift, visible) = match layer {
            Some(layer) => {
                self.push_scroll(ScrollLayer {
                    offset: Point {
                        x: frame.scroll_x,
                        y: frame.scroll_y,
                    },
                    port: content,
                    ..layer
                });
                let whole = Rect {
                    x: 0.0,
                    y: 0.0,
                    width: content.width + layer.max_x.max(0.0),
                    height: content.height + layer.max_y.max(0.0),
                };
                ((content.x.round(), content.y.round()), whole)
            }
            None => (
                (
                    (content.x - frame.scroll_x).round(),
                    (content.y - frame.scroll_y).round(),
                ),
                Rect {
                    x: frame.scroll_x,
                    y: frame.scroll_y,
                    width: content.width,
                    height: content.height,
                },
            ),
        };
        let overlay = if layer.is_some() {
            frame.overlay.min(frame.items.len())
        } else {
            0
        };
        let (body, bars) = frame.items.split_at(frame.items.len() - overlay);
        // What is fixed to the frame's viewport stays at its place in the content box.
        let scroll = match &layer {
            Some(layer) => frame_fixed::Scroll::Layer(layer.max_y),
            None => {
                frame_fixed::Scroll::At(content.x.round() - shift.0, content.y.round() - shift.1)
            }
        };
        let view = Size {
            width: content.width,
            height: content.height,
        };
        let items = frame_fixed::place(body, &scroll, view);
        // A document with scroll groups of its own in a scroll layer is moved to its place
        // item by item, so that a compositor can scroll those groups inside it (it cannot in a
        // transform group); one it cannot move that way is painted in a transform group.
        let moved: Option<Vec<DisplayItem>> = (layer.is_some()
            && body
                .iter()
                .any(|i| matches!(i, DisplayItem::PushScroll { .. })))
        .then(|| {
            items
                .iter()
                .map(|item| translated_item(item, shift.0, shift.1))
                .collect()
        })
        .flatten();
        match moved {
            Some(moved) => {
                if let Some(top) = self.open.last_mut() {
                    top.1 = Extent::of_rect(Rect {
                        x: visible.x + shift.0,
                        y: visible.y + shift.1,
                        ..visible
                    });
                }
                self.items.extend(moved);
            }
            None => {
                self.push_transform([1.0, 0.0, 0.0, 1.0, shift.0, shift.1]);
                if let Some(top) = self.open.last_mut() {
                    top.1 = Extent::of_rect(visible);
                }
                self.items.extend(items);
                self.pop_group();
            }
        }
        if layer.is_some() {
            self.pop_group();
        }
        // The frame's bars, where its scroll offset puts them.
        if !bars.is_empty() {
            let shift = (
                (content.x - frame.scroll_x).round(),
                (content.y - frame.scroll_y).round(),
            );
            let moved: Option<Vec<DisplayItem>> = bars
                .iter()
                .map(|item| translated_item(item, shift.0, shift.1))
                .collect();
            match moved {
                Some(moved) => self.items.extend(moved),
                None => {
                    self.push_transform([1.0, 0.0, 0.0, 1.0, shift.0, shift.1]);
                    if let Some(top) = self.open.last_mut() {
                        top.1 = Extent::of_rect(Rect {
                            x: frame.scroll_x,
                            y: frame.scroll_y,
                            width: content.width,
                            height: content.height,
                        });
                    }
                    self.items.extend(bars.iter().cloned());
                    self.pop_group();
                }
            }
        }
        self.pop_clip();
    }

    fn push_layer(&mut self, opacity: f32) {
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushLayer {
            bounds: Rect::default(),
            opacity,
        });
    }

    fn push_blend(&mut self, mode: lode_css::BlendMode) {
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushBlend {
            bounds: Rect::default(),
            mode,
        });
    }

    fn push_background_blend(&mut self, copy: bool) {
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushBackgroundBlend {
            bounds: Rect::default(),
            copy,
        });
    }

    /// Opens a clip-path group. Hit testing sees the shape as a clip around the group.
    fn push_clip_path(&mut self, shape: ClipShape) {
        // A text clip (`background-clip: text`) only cuts a background; the box's hit area stays.
        if self.record_hits && !matches!(shape, ClipShape::Text { .. }) {
            self.hits.push(DisplayItem::PushClipPath {
                bounds: Rect::default(),
                shape: Box::new(shape.clone()),
            });
            self.hit_owners.push(None);
        }
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushClipPath {
            bounds: Rect::default(),
            shape: Box::new(shape),
        });
    }

    /// Opens a mask group. The mask does not affect hit testing (CSS Masking 1 §6.1), so nothing
    /// is recorded for it.
    fn push_mask(&mut self, area: Option<Rect>, layers: Vec<MaskLayer>) {
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushMask {
            bounds: Rect::default(),
            area,
            layers,
        });
    }

    fn push_transform(&mut self, matrix: [f32; 6]) {
        self.saved_clips.push(std::mem::take(&mut self.clips));
        if self.record_hits {
            self.hit_open.push((self.hits.len(), None));
            self.hits.push(DisplayItem::PushTransform {
                bounds: Rect::default(),
                matrix,
            });
            self.hit_owners.push(None);
        }
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushTransform {
            bounds: Rect::default(),
            matrix,
        });
    }

    /// Opens a projective transform group (see [`DisplayItem::PushTransform3d`]).
    fn push_transform3d(&mut self, matrix: [f32; 9]) {
        self.saved_clips.push(std::mem::take(&mut self.clips));
        if self.record_hits {
            self.hit_open.push((self.hits.len(), None));
            self.hits.push(DisplayItem::PushTransform3d {
                bounds: Rect::default(),
                matrix,
            });
            self.hit_owners.push(None);
        }
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushTransform3d {
            bounds: Rect::default(),
            matrix,
        });
    }

    /// Opens a transform group for a projected transform (affine or homographic).
    fn push_box_transform(&mut self, p: transform::BoxTransform) {
        match p {
            transform::BoxTransform::Affine(m) => self.push_transform(m.to_f32()),
            transform::BoxTransform::Projective(h) => self.push_transform3d(h.to_f32()),
        }
    }

    /// Opens a fixed group (see [`DisplayItem::PushFixed`]). The outer clips do not apply to
    /// it, in the hit list either.
    fn push_fixed(&mut self) {
        self.saved_clips.push(std::mem::take(&mut self.clips));
        if self.record_hits {
            self.hit_open.push((self.hits.len(), None));
            self.hits.push(DisplayItem::PushFixed);
            self.hit_owners.push(None);
        }
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushFixed);
    }

    /// Opens a sticky group (see [`DisplayItem::PushSticky`]). The outer clips still apply when
    /// it is rasterized, but no item inside is culled against them here: the shift can move it
    /// into them.
    fn push_sticky(&mut self, shift: lode_layout::StickyShift) {
        // Inside another sticky group the rasterizer has moved the boxes around this one
        // already: the group moves by its own step (`StickyShift::own`).
        let nested = self.in_sticky();
        let shift = if nested { shift.own() } else { shift };
        self.saved_clips.push(std::mem::take(&mut self.clips));
        if self.record_hits {
            self.hit_open.push((self.hits.len(), None));
            self.hits.push(DisplayItem::PushSticky { shift });
            self.hit_owners.push(None);
        }
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushSticky { shift });
    }

    /// Opens a scroll group (see [`DisplayItem::PushScroll`]). Like a sticky group, nothing
    /// inside is culled against the outer clips here: the compositor scrolls the content
    /// into them.
    fn push_scroll(&mut self, scroll: ScrollLayer) {
        self.saved_clips.push(std::mem::take(&mut self.clips));
        if self.record_hits {
            self.hit_open.push((self.hits.len(), None));
            self.hits.push(DisplayItem::PushScroll { scroll });
            self.hit_owners.push(None);
        }
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushScroll { scroll });
    }

    /// Opens a filter group. Like a transform group it hides the outer clips from the items
    /// inside (they may blur into the clip from outside it); the clip applies to the result.
    /// Hit testing is unaffected (filters do not move content), so nothing is recorded.
    fn push_filter(&mut self, filters: Vec<FilterFunction>) {
        self.saved_clips.push(std::mem::take(&mut self.clips));
        self.open.push((self.items.len(), None));
        self.items.push(DisplayItem::PushFilter {
            bounds: Rect::default(),
            filters,
        });
    }

    /// Opens a backdrop-filter group. Like a filter group it hides the outer clips from the
    /// items inside (the clip applies to the result); its extent starts with the border box
    /// `rect`, which the backdrop effect covers even when the box paints nothing.
    fn push_backdrop_filter(
        &mut self,
        rect: Rect,
        radii: CornerRadii,
        filters: Vec<FilterFunction>,
        opacity: f32,
    ) {
        self.saved_clips.push(std::mem::take(&mut self.clips));
        self.open.push((self.items.len(), Extent::of_rect(rect)));
        self.items.push(DisplayItem::PushBackdropFilter {
            bounds: Rect::default(),
            rect,
            radii,
            filters,
            opacity,
        });
    }

    /// Removes a transform group from the hit list.
    fn drop_hit_group(&mut self, group: Option<(usize, Option<Extent>)>) {
        if let Some((start, _)) = group {
            self.hits.truncate(start);
            self.hit_owners.truncate(start);
            self.drop_spots(|s| s.hits.start >= start);
        }
    }

    /// Closes a transform group in the hit list: its bounds are the extent of its targets (so
    /// `DisplayIndex` culls it like the display list's group), and it adds its transformed
    /// extent to the enclosing hit group. A group without targets, or whose bounds cannot be
    /// transformed, is removed.
    fn close_hit_group(&mut self, group: Option<(usize, Option<Extent>)>, kind: HitTransform) {
        let Some((start, extent)) = group else {
            return;
        };
        let moved = extent.and_then(|e| {
            let r = kind.bounds_rect(e.rect())?;
            Some((e.rect(), Extent::of_rect(r)?))
        });
        let Some((local, moved)) = moved else {
            self.drop_hit_group(group);
            return;
        };
        match (self.hits.get_mut(start), kind) {
            (Some(DisplayItem::PushTransform { bounds, .. }), HitTransform::Affine(_))
            | (Some(DisplayItem::PushTransform3d { bounds, .. }), HitTransform::Projective(_)) => {
                *bounds = local;
            }
            _ => {}
        }
        self.hits.push(DisplayItem::PopTransform);
        self.hit_owners.push(None);
        if let Some(parent) = self.hit_open.last_mut() {
            parent.1 = Some(parent.1.map_or(moved, |t| t.union(moved)));
        }
    }

    /// Closes the innermost layer or transform group; one that painted nothing (or, for a
    /// transform, whose transformed extent is wholly outside the open clips) is removed.
    fn pop_group(&mut self) {
        let Some((idx, extent)) = self.open.pop() else {
            return;
        };
        let sticky = matches!(self.items.get(idx), Some(DisplayItem::PushSticky { .. }));
        let scroll = matches!(self.items.get(idx), Some(DisplayItem::PushScroll { .. }));
        if sticky || scroll || matches!(self.items.get(idx), Some(DisplayItem::PushFixed)) {
            self.clips = self.saved_clips.pop().unwrap_or_default();
            let hit_group = if self.record_hits {
                self.hit_open.pop()
            } else {
                None
            };
            let pop = if sticky {
                DisplayItem::PopSticky
            } else if scroll {
                DisplayItem::PopScroll
            } else {
                DisplayItem::PopFixed
            };
            if extent.is_none() {
                self.drop_items(idx);
                // Boxes that paint nothing (a scroll container's empty wrapper, a box inside
                // it) can still be hit: the hit list keeps the group around them.
                match hit_group {
                    Some((start, _)) if self.hit_owners[start..].iter().any(Option::is_some) => {
                        self.hits.push(pop);
                        self.hit_owners.push(None);
                    }
                    _ => self.drop_hit_group(hit_group),
                }
                return;
            }
            self.items.push(pop.clone());
            if self.record_hits {
                self.hits.push(pop);
                self.hit_owners.push(None);
            }
            // The group paints anywhere the scroll can move it to, so the layers around it
            // (the only groups a fixed box can be inside) must not cut it off.
            if let Some(parent) = self.open.last_mut() {
                let any = Extent {
                    x0: -FIXED_REACH,
                    y0: -FIXED_REACH,
                    x1: FIXED_REACH,
                    y1: FIXED_REACH,
                };
                parent.1 = Some(parent.1.map_or(any, |t| t.union(any)));
            }
            return;
        }
        let transform = matches!(
            self.items.get(idx),
            Some(DisplayItem::PushTransform { .. } | DisplayItem::PushTransform3d { .. })
        );
        let filter = matches!(self.items.get(idx), Some(DisplayItem::PushFilter { .. }));
        let backdrop = matches!(
            self.items.get(idx),
            Some(DisplayItem::PushBackdropFilter { .. })
        );
        if matches!(self.items.get(idx), Some(DisplayItem::PushClipPath { .. })) {
            if !matches!(
                self.items.get(idx),
                Some(DisplayItem::PushClipPath { shape, .. }) if matches!(**shape, ClipShape::Text { .. })
            ) {
                self.hit_clip(DisplayItem::PopClipPath);
            }
            let bounds = match self.items.get(idx) {
                Some(DisplayItem::PushClipPath { shape, .. }) => shape.bounds(),
                _ => None,
            };
            // The group only paints inside the shape's bounding box.
            let visible = extent
                .zip(bounds.and_then(Extent::of_rect))
                .and_then(|(e, b)| e.intersect(b));
            let Some(visible) = visible else {
                self.drop_items(idx);
                return;
            };
            if let Some(DisplayItem::PushClipPath { bounds, .. }) = self.items.get_mut(idx) {
                *bounds = visible.rect();
            }
            self.items.push(DisplayItem::PopClipPath);
            if let Some(parent) = self.open.last_mut() {
                parent.1 = Some(parent.1.map_or(visible, |t| t.union(visible)));
            }
            return;
        }
        if matches!(self.items.get(idx), Some(DisplayItem::PushMask { .. })) {
            let area = match self.items.get(idx) {
                Some(DisplayItem::PushMask { area, .. }) => *area,
                _ => None,
            };
            // The group only paints inside the layers' painting areas.
            let visible = match (extent, area.and_then(Extent::of_rect)) {
                (Some(e), Some(a)) => e.intersect(a),
                (e, None) => e,
                (None, Some(_)) => None,
            };
            let Some(visible) = visible else {
                self.drop_items(idx);
                return;
            };
            if let Some(DisplayItem::PushMask { bounds, .. }) = self.items.get_mut(idx) {
                *bounds = visible.rect();
            }
            self.items.push(DisplayItem::PopMask);
            if let Some(parent) = self.open.last_mut() {
                parent.1 = Some(parent.1.map_or(visible, |t| t.union(visible)));
            }
            return;
        }
        // The hit group, if any: where it starts and the extent of its targets.
        let mut hit_group = None;
        if transform || filter || backdrop {
            self.clips = self.saved_clips.pop().unwrap_or_default();
        }
        if transform && self.record_hits {
            hit_group = self.hit_open.pop();
        }
        // The target may be larger than its ink or have no ink at all.
        // Determine hit bounds independently of the visible paint extent.
        if hit_group.is_some() {
            match self.items[idx] {
                DisplayItem::PushTransform { matrix, .. } => {
                    self.close_hit_group(hit_group, HitTransform::Affine(matrix))
                }
                DisplayItem::PushTransform3d { matrix, .. } => {
                    self.close_hit_group(hit_group, HitTransform::Projective(matrix))
                }
                _ => unreachable!(),
            }
        }
        let Some(e) = extent else {
            self.drop_items(idx);
            return;
        };
        if filter {
            // The content grown by the blur reach, limited to the clips outside the group.
            let grown = match self.items.get(idx) {
                Some(DisplayItem::PushFilter { filters, .. }) => {
                    Extent::of_rect(filter_bounds(e.rect(), filters))
                }
                _ => None,
            };
            let visible = match (grown, self.clips.last()) {
                (Some(g), Some(&(_, clip))) => g.intersect(clip),
                (g, _) => g,
            };
            let Some(visible) = visible else {
                self.drop_items(idx);
                return;
            };
            if let Some(DisplayItem::PushFilter { bounds, .. }) = self.items.get_mut(idx) {
                *bounds = grown.map_or(e.rect(), Extent::rect);
            }
            self.items.push(DisplayItem::PopFilter);
            if let Some(parent) = self.open.last_mut() {
                parent.1 = Some(parent.1.map_or(visible, |t| t.union(visible)));
            }
            return;
        }
        if backdrop {
            // The group covers its content and its border box; the clips outside limit what it
            // adds to the parent scope.
            let Some(e) = extent else {
                self.drop_items(idx);
                return;
            };
            let visible = match self.clips.last() {
                Some(&(_, clip)) => e.intersect(clip),
                None => Some(e),
            };
            let Some(visible) = visible else {
                self.drop_items(idx);
                return;
            };
            if let Some(DisplayItem::PushBackdropFilter { bounds, .. }) = self.items.get_mut(idx) {
                *bounds = e.rect();
            }
            self.items.push(DisplayItem::PopBackdropFilter);
            if let Some(parent) = self.open.last_mut() {
                parent.1 = Some(parent.1.map_or(visible, |t| t.union(visible)));
            }
            return;
        }
        // The extent the group adds to the parent scope.
        let matrix = match self.items.get_mut(idx) {
            Some(DisplayItem::PushLayer { bounds, .. }) => {
                *bounds = e.rect();
                None
            }
            Some(DisplayItem::PushTransform { bounds, matrix }) => {
                *bounds = e.rect();
                Some(HitTransform::Affine(*matrix))
            }
            Some(DisplayItem::PushTransform3d { bounds, matrix }) => {
                *bounds = e.rect();
                Some(HitTransform::Projective(*matrix))
            }
            Some(DisplayItem::PushBlend { bounds, .. }) => {
                *bounds = e.rect();
                self.items.push(DisplayItem::PopBlend);
                if let Some(parent) = self.open.last_mut() {
                    parent.1 = Some(parent.1.map_or(e, |t| t.union(e)));
                }
                return;
            }
            Some(DisplayItem::PushBackgroundBlend { bounds, .. }) => {
                *bounds = e.rect();
                self.items.push(DisplayItem::PopBackgroundBlend);
                if let Some(parent) = self.open.last_mut() {
                    parent.1 = Some(parent.1.map_or(e, |t| t.union(e)));
                }
                return;
            }
            _ => return,
        };
        let outer = match matrix {
            None => {
                self.items.push(DisplayItem::PopLayer);
                Some(e)
            }
            Some(kind) => {
                let moved = kind.bounds_rect(e.rect()).and_then(Extent::of_rect);
                let visible = match (moved, self.clips.last()) {
                    (Some(m), Some(&(_, clip))) => m.intersect(clip),
                    (m, _) => m,
                };
                if visible.is_some() {
                    self.items.push(DisplayItem::PopTransform);
                } else {
                    self.drop_items(idx);
                }
                visible
            }
        };
        if let (Some(e), Some(parent)) = (outer, self.open.last_mut()) {
            parent.1 = Some(parent.1.map_or(e, |t| t.union(e)));
        }
    }
}

/// How far (document px, both ways) a fixed group is taken to reach for the bounds of the
/// layers around it: the scroll offset can put it anywhere.
const FIXED_REACH: f32 = 1.0e7;

/// `r` (relative to the content-box origin `at` of the box that holds it) in document px.
fn moved(r: Rect, at: Point) -> Rect {
    Rect {
        x: at.x + r.x,
        y: at.y + r.y,
        ..r
    }
}

/// A positioned or opacity-composited box found while painting a stacking context, painted by
/// that context in z-order rather than where it sits in the tree.
struct Entry<'a> {
    b: &'a lode_layout::LayoutBox,
    /// The document position of the content-box origin of the parent of `b` (what `b`'s
    /// parent-relative offset is added to).
    frame: Point,
    /// The z layer: the `z-index` of a positioned box or flex / grid item, else 0.
    z: i32,
    /// Whether the box starts a stacking context (or is a flex / grid item with a `z-index`).
    stacking: bool,
    /// The padding-box clips of the `overflow` ancestors between the context's root and the box
    /// (outermost first); they still apply to it.
    clips: Vec<OverflowClip>,
    /// Whether this box is a direct child of the box whose context collected it.
    direct: bool,
    /// The transform space of this box from its parent (a flat perspective matrix or a
    /// 3D rendering context accumulator).
    incoming: Incoming,
    /// For an entry of a split 3D context that is flattened into the context root's plane:
    /// the root's projected transform to wrap this entry in.
    wrapper: Option<transform::BoxTransform>,
    /// Whether the plane this box paints in faces away from the viewer (for
    /// `backface-visibility: hidden` on a flattened entry or float of a 3D context).
    away: bool,
    /// The context this box is painted beside instead of in its own layer (see [`adopt`]).
    beside: Option<adopt::Layer>,
}

impl Entry<'_> {
    /// The order of the entries of a context: by layer, then by tree order
    /// (`LayoutBox::order`): layout puts out-of-flow boxes after the in-flow siblings, so the
    /// order of the tree is not the document order.
    fn key(&self) -> (i32, u32, i8, i32, u32) {
        let order = self.b.order.key;
        match self.beside {
            None => (self.z, order, 0, 0, 0),
            Some((z, at)) => (z, at, if self.z < 0 { -1 } else { 1 }, self.z, order),
        }
    }
}

/// The transform space a box is painted in, from its parent.
#[derive(Clone, Debug)]
enum Incoming {
    /// Flattened into the parent's plane: the parent's perspective matrix when this is a
    /// direct child of a box with `perspective` (CSS Transforms 2 §10).
    Flat(Option<Box<[f64; 16]>>),
    /// Participates in a 3D rendering context: the 4x4 matrix accumulated from the
    /// context's root through the box's ancestors before the box's own transform.
    Context3d(Box<[f64; 16]>),
}

/// The 3D rendering context state of a split box's children.
#[derive(Copy, Clone)]
struct RootCtx {
    /// The accumulated 4x4 matrix for a direct child (before its own transform).
    acc: transform::Matrix4,
    /// The root's projected transform, to wrap entries flattened into its plane.
    projection: Option<transform::BoxTransform>,
    /// Whether the root's plane faces away from the viewer.
    away: bool,
}

/// Whether a box with `transform-style: preserve-3d` still flattens its children into its
/// plane because a grouping property applies (CSS Transforms 2 §9.1): opacity, a filter, a
/// mask, a clip-path, blending or isolation, an overflow clip, or a `will-change` naming
/// such a property.
fn flattens_3d(style: &lode_css::ComputedStyle) -> bool {
    sane_opacity(style.opacity) < 1.0
        || !style.filter.is_empty()
        || !style.backdrop_filter.is_empty()
        || style.clip_path.is_some()
        || !style.mask.is_empty()
        || style.mix_blend_mode != lode_css::BlendMode::Normal
        || style.isolate
        || style.overflow_x.clips()
        || style.overflow_y.clips()
        || style.has_paint_containment()
        || matches!(
            style.position,
            lode_css::Position::Fixed | lode_css::Position::Sticky
        )
        || style.will_change_flattens_3d()
}

/// Painting work still to do, in reverse order on a stack.
enum Work<'a> {
    /// The end of the stacking context with this spot (see the `spots` module).
    EndSpot(usize),
    /// What the box paints before its contents and nothing else.
    Own(&'a lode_layout::LayoutBox, Point, Phase),
    // Roll back only paint (and layer candidates), preserving hit geometry.
    // The spots after that of the context stay, for the targets.
    DiscardTransparent(usize, Option<usize>),
    EndMotion(lode_dom::NodeId, usize, usize, Rect),
    /// A box that paints atomically without being a stacking context (a float, an atomic inline,
    /// a positioned box): its own items, then its block backgrounds, floats
    /// and inline content in that order. The point
    /// is the document position of its parent's content-box origin (its `frame`, see
    /// `lode_layout::coords`); every `Point` below is the position of the content-box origin of
    /// the box that holds the item, which the item's own relative coordinates are added to.
    /// The last value is the accumulated 3D matrix when it paints in a 3D rendering
    /// context; the bool is whether its plane faces away otherwise.
    Pseudo(
        &'a lode_layout::LayoutBox,
        Point,
        Option<Box<[f64; 16]>>,
        bool,
    ),
    /// An in-flow block-level descendant in the block background step (4) of the box that
    /// paints it: its own items and its in-flow block children, no content.
    Block(&'a lode_layout::LayoutBox, Point, bool),
    /// The same box in the inline content step (7): its list marker, lines and in-flow
    /// children's content, and its outline.
    Inline(&'a lode_layout::LayoutBox, Point, bool),
    /// A stacking context: its own items, negative layers, in-flow content, then layers 0 and up.
    Context(&'a lode_layout::LayoutBox, Point, Incoming),
    /// Opens a transform group for one plane segment of a split 3D context.
    PushPlane(transform::BoxTransform),
    /// A layered box of the context being painted: its ancestors' clips, then the box.
    Entry(Entry<'a>),
    /// A text fragment and the rectangle of the line it sits on (in document px).
    Text(&'a lode_layout::TextFragment, Rect, Point),
    InlineBox(
        &'a lode_layout::InlineBoxFragment,
        &'a lode_layout::LineBox,
        Point,
    ),
    /// The outline ring of an inline element's fragment, after the content of its line.
    InlineOutline(&'a lode_layout::InlineBoxFragment, Point),
    /// Appendix E step 10, immediately before this context's clip closes.
    FinishOutlines,
    FlowOutline(Box<DisplayItem>),
    /// A list marker (inside the box's clip, before its lines).
    Marker(&'a lode_layout::LayoutBox, Point),
    /// A box's outline, painted after its content (and outside its overflow clip). Boxed:
    /// outlines are rare and a whole item would make every `Work` several times larger.
    /// The optional transform group wraps the outline of a split 3D plane.
    Outline(Box<DisplayItem>, Option<transform::BoxTransform>),
    /// Ends a transformed or filtered context (see `ListBuilder::no_fixed`).
    EndNoFixed,
    /// Ends a fixed group.
    PopFixed,
    /// Ends a sticky group.
    PopSticky,
    /// Ends a scroll group.
    PopScroll,
    PopLayer,
    PopTransform,
    PopFilter,
    PopBackdropFilter,
    PopClipPath,
    PopMask,
    PopBlend,
    PopClip,
}

/// Whether `b` starts a stacking context: a positioned box with an integer `z-index`, a
/// `position: fixed` or `sticky` box (CSS Positioned Layout 3 §3.4, §4), or any box with `opacity < 1` or a
/// `transform` other than `none` (CSS Transforms 1 §3), or a `filter` other than `none`
/// (Filter Effects 1 §2) or a `backdrop-filter` other than `none` (Filter Effects 2 §3), or a
/// `clip-path` other than `none` (CSS Masking 1 §5), `perspective` other than `none`
/// (CSS Transforms 2 §10), or `mix-blend-mode` other than `normal` or `isolation: isolate`
/// (Compositing and Blending 1 §3), or a `will-change` naming a property whose non-initial
/// value would create one (CSS Will Change 1 §2.1). `clip-path`, `mask`, blending and
/// `isolation` are not containing blocks for positioned descendants (unlike `filter`,
/// `backdrop-filter`, `transform` and `perspective`), so layout is unaffected by them.
fn is_stacking_context(b: &lode_layout::LayoutBox) -> bool {
    style_makes_context(&b.style)
}

/// See [`is_stacking_context`].
fn style_makes_context(style: &lode_css::ComputedStyle) -> bool {
    style.animated_layer()
        || sane_opacity(style.opacity) < 1.0
        || style.has_transform()
        || style.perspective.is_some()
        || !style.filter.is_empty()
        || !style.backdrop_filter.is_empty()
        || style.clip_path.is_some()
        || !style.mask.is_empty()
        || style.mask_border.source.is_some()
        || style.mask_border.source_url.is_some()
        || style.mix_blend_mode != lode_css::BlendMode::Normal
        || style.isolate
        || style.has_layout_containment()
        || style.will_change_stacking_context()
        || matches!(
            style.position,
            lode_css::Position::Sticky | lode_css::Position::Fixed
        )
        || (style.position != lode_css::Position::Static && style.z_index.is_some())
}

/// Whether `c`, a child of `parent`, is a flex or grid item that `z-index` makes a stacking
/// context although it is not positioned (CSS Flexbox 1 §4.3, CSS Grid 1 §9.5). Out-of-flow
/// children are not items; a positioned item is covered by the ordinary rule.
fn is_item_context(parent: &lode_layout::LayoutBox, c: &lode_layout::LayoutBox) -> bool {
    use lode_css::Display;
    c.style.z_index.is_some()
        && c.style.position == lode_css::Position::Static
        && (parent.style.is_grid_layout()
            || matches!(parent.style.display, Display::Flex | Display::InlineFlex))
}

/// Whether `b` lays out its in-flow children as flex or grid items.
fn is_item_container(b: &lode_layout::LayoutBox) -> bool {
    use lode_css::Display;
    b.style.is_grid_layout() || matches!(b.style.display, Display::Flex | Display::InlineFlex)
}

/// A filter chain with `currentcolor` drop shadows resolved to the box's `color`.
fn resolved_filters(list: &[FilterFunction], own_color: Color) -> Vec<FilterFunction> {
    list.iter()
        .map(|f| match *f {
            FilterFunction::DropShadow {
                offset_x,
                offset_y,
                blur,
                color,
            } => FilterFunction::DropShadow {
                offset_x,
                offset_y,
                blur,
                color: Some(color.unwrap_or(own_color)),
            },
            other => other,
        })
        .collect()
}

/// Whether `b` paints in the z-order steps of its stacking context instead of in the flow:
/// positioned boxes and stacking contexts.
fn is_layered(b: &lode_layout::LayoutBox) -> bool {
    b.style.position != lode_css::Position::Static || is_stacking_context(b)
}

/// The z layer of a layered box: the `z-index` of a positioned box (`auto` is 0); a box that
/// is only a stacking context because of `opacity` is at 0 (`z-index` has no effect on it).
fn z_layer(b: &lode_layout::LayoutBox) -> i32 {
    if b.style.position != lode_css::Position::Static {
        b.style.z_index.unwrap_or(0)
    } else {
        0
    }
}

/// The boxes painted inside `b`, in painting order: the atomic inline boxes of its lines (true),
/// then its children (false).
fn content_boxes(
    b: &lode_layout::LayoutBox,
) -> impl Iterator<Item = (&lode_layout::LayoutBox, bool)> {
    b.lines
        .iter()
        .flat_map(|l| l.atomics.iter().map(|a| (&a.layout, true)))
        .chain(b.children.iter().map(|c| (c, false)))
}

/// How the box `c` inside `parent` is painted by the box that paints `parent`'s content.
#[derive(Copy, Clone, PartialEq, Eq)]
enum Placement {
    /// Positioned boxes, stacking contexts and flex / grid items with a `z-index`: the z-order
    /// steps of the stacking context.
    Layered,
    /// An atomic inline box: painted whole in the inline content step.
    Atomic,
    /// A flex or grid item that is not layered: painted whole in the inline content step, in
    /// tree (order-modified) order, like an `inline-block` (Flexbox 1 §4.2, Grid 1 §5.4).
    Item,
    /// A float: painted whole in the float step.
    Float,
    /// Anything else: its items in the block step, its content in the inline step.
    Flow,
}

/// `inline` is whether `c` is an atomic inline box of a line of `parent` rather than a child.
/// Flex and grid items (Flexbox 1 §4.2, Grid 1 §5.4) paint atomically in the inline step like
/// inline blocks; the layout tree already holds them in `order`-modified order.
fn placement(
    parent: &lode_layout::LayoutBox,
    c: &lode_layout::LayoutBox,
    inline: bool,
) -> Placement {
    placement_in(parent, is_item_container(parent), c, inline)
}

/// [`placement`] with `items` = [`is_item_container`]`(parent)`, computed once per parent.
fn placement_in(
    parent: &lode_layout::LayoutBox,
    items: bool,
    c: &lode_layout::LayoutBox,
    inline: bool,
) -> Placement {
    // Layered: [`is_layered`], or a flex or grid item of `parent` with a `z-index`
    // (`is_item_context`, which needs `items`).
    if is_layered(c) || (items && is_item_context(parent, c)) {
        Placement::Layered
    } else if inline {
        Placement::Atomic
    } else if items {
        Placement::Item
    } else if c.style.float != lode_css::Float::None {
        Placement::Float
    } else {
        Placement::Flow
    }
}

/// A box [`collect_entries`] still has to look at.
struct Visit<'a> {
    b: &'a lode_layout::LayoutBox,
    /// The overflow clips met on the way down (an index into the clip arena).
    chain: Option<usize>,
    parent: &'a lode_layout::LayoutBox,
    /// The document position of the parent's content-box origin.
    frame: Point,
    /// Whether `b` is an atomic inline box of a line of `parent`.
    inline: bool,
    /// Whether `b` is inside a box that paints its own floats.
    nested: bool,
    /// The accumulated 4x4 matrix when `b` paints in the context root's 3D space.
    acc: Option<transform::Matrix4>,
}

/// What [`collect_entries`] found: the layered boxes of a stacking context and the floats it
/// paints.
struct Collected<'a> {
    layered: Vec<Entry<'a>>,
    floats: Vec<Entry<'a>>,
}

/// Finds the layered descendants that `root`'s stacking context paints in z-order, in tree
/// order, and the floats that `root` paints in the float step (CSS 2.1 Appendix E, step 5). A
/// stacking context is one entry (its subtree is its own); a positioned box with
/// `z-index: auto` is an entry and its subtree is searched too, since its layered descendants
/// belong to this context (step 8). The floats of `root` are the ones that are not inside
/// another float, an atomic inline box or a layered box (those paint their
/// own floats). With `want_layered` false (for a box that paints atomically: its layered
/// descendants belong to an outer context) only the floats are collected and the search does not
/// enter the boxes that paint their own content. Iterative; each box is visited once.
fn collect_entries<'a>(
    root: &'a lode_layout::LayoutBox,
    root_frame: Point,
    want_layered: bool,
    doc: Option<&lode_dom::Document>,
    root_ctx: Option<RootCtx>,
    adopted: &adopt::Adopted<'a>,
) -> Collected<'a> {
    // The `overflow` clips met on the way down as a tree in an arena (no recursive drop):
    // (padding box, parent index).
    let mut arena: Vec<(OverflowClip, Option<usize>)> = Vec::new();
    let mut out = Collected {
        layered: Vec::new(),
        floats: Vec::new(),
    };
    let root_own = lode_layout::content_origin(root, root_frame);
    let mut stack: Vec<Visit> = content_boxes(root)
        .map(|(b, inline)| Visit {
            b,
            chain: None,
            parent: root,
            frame: root_own,
            inline,
            nested: false,
            acc: root_ctx.map(|c| c.acc),
        })
        .collect();
    stack.reverse();
    while let Some(Visit {
        b,
        chain,
        parent,
        frame,
        inline,
        nested,
        acc,
    }) = stack.pop()
    {
        let mut nested = nested;
        // The `clip` of a box that paints in several places of this context is one of the
        // clips on the way down; a stacking context opens its own.
        let mut chain = chain;
        if let Some(clip) = css_clip(b, frame)
            && !is_item_context(parent, b)
            && !is_stacking_context(b)
        {
            arena.push((clip, chain));
            chain = Some(arena.len() - 1);
        }
        // `b` has no transform or perspective of its own when it is not a stacking
        // context, so its children inherit the same accumulated matrix when it preserves 3D.
        let child_acc = match acc {
            Some(a)
                if b.style.transform_style == lode_css::TransformStyle::Preserve3d
                    && !flattens_3d(&b.style) =>
            {
                Some(a)
            }
            _ => None,
        };
        let flat_away = root_ctx.is_some_and(|c| c.away);
        let clips_of = |arena: &[(OverflowClip, Option<usize>)]| {
            let mut clips = Vec::new();
            let mut at = chain;
            while let Some(i) = at {
                clips.push(arena[i].0.clone());
                at = arena[i].1;
            }
            clips.reverse();
            clips
        };
        match placement(parent, b, inline) {
            Placement::Layered => {
                if !want_layered || adopted.moved.contains(&std::ptr::from_ref(b)) {
                    continue;
                }
                let item = is_item_context(parent, b);
                let stacking = item || is_stacking_context(b);
                let (incoming, wrapper, away) = match acc {
                    Some(a) => (Incoming::Context3d(Box::new(a.m)), None, false),
                    None => (
                        Incoming::Flat(None),
                        root_ctx.and_then(|c| c.projection),
                        flat_away,
                    ),
                };
                out.layered.push(Entry {
                    b,
                    frame,
                    z: if item {
                        b.style.z_index.unwrap_or(0)
                    } else {
                        z_layer(b)
                    },
                    stacking,
                    clips: clips_of(&arena),
                    direct: std::ptr::eq(parent, root)
                        && match (doc, root.node, b.node) {
                            (Some(doc), Some(pn), Some(bn)) => {
                                bn == pn || doc.flat_parent(bn) == Some(pn)
                            }
                            _ => true,
                        },
                    incoming,
                    wrapper,
                    away,
                    beside: adopted.beside.get(&std::ptr::from_ref(b)).copied(),
                });
                if stacking {
                    continue;
                }
                nested = true;
            }
            Placement::Float => {
                if !nested {
                    out.floats.push(Entry {
                        b,
                        frame,
                        z: 0,
                        stacking: false,
                        clips: clips_of(&arena),
                        direct: false,
                        incoming: Incoming::Flat(None),
                        wrapper: None,
                        away: flat_away,
                        beside: None,
                    });
                }
                if !want_layered {
                    continue;
                }
                nested = true;
            }
            Placement::Atomic | Placement::Item => {
                if !want_layered {
                    continue;
                }
                nested = true;
            }
            Placement::Flow => {}
        }
        let mut below = chain;
        if b.style.overflow_x.clips()
            || b.style.overflow_y.clips()
            || b.style.has_paint_containment()
        {
            arena.push((overflow_clip(b, &lode_layout::placed(b, frame)), chain));
            below = Some(arena.len() - 1);
        }
        // `content_boxes(b)` pushed in reverse, so that they pop in order.
        let own = lode_layout::content_origin(b, frame);
        let visit = |c, inline| Visit {
            b: c,
            chain: below,
            parent: b,
            frame: own,
            inline,
            nested,
            acc: child_acc,
        };
        for c in b.children.iter().rev() {
            stack.push(visit(c, false));
        }
        for line in b.lines.iter().rev() {
            for a in line.atomics.iter().rev() {
                stack.push(visit(&a.layout, true));
            }
        }
    }
    let more = want_layered
        .then(|| adopted.into.get(&std::ptr::from_ref(root)))
        .flatten();
    for m in more.into_iter().flatten() {
        out.layered.push(Entry {
            b: m.b,
            frame: m.frame,
            z: z_layer(m.b),
            stacking: is_stacking_context(m.b),
            clips: css_clip(m.b, m.frame)
                .filter(|_| !is_stacking_context(m.b))
                .into_iter()
                .collect(),
            direct: false,
            incoming: Incoming::Flat(None),
            wrapper: root_ctx.and_then(|c| c.projection),
            away: root_ctx.is_some_and(|c| c.away),
            beside: m.beside,
        });
    }
    out
}

/// Builds the display list from a layout tree in CSS 2.1 Appendix E order. Within a stacking
/// context (the root, a positioned box with an integer `z-index`, any box with `opacity < 1`):
/// its own background and border, then boxes with a negative `z-index` (lowest first), then the
/// in-flow content (for each block in tree order: background, border, then its lines, then its
/// children), then positioned boxes and `opacity < 1` boxes with `z-index` `auto` or 0 in tree
/// order, then those with a positive `z-index` (lowest first). Equal layers keep tree order
/// (stable sort). `z-index` has no effect on a box that is not positioned. A positioned box
/// with `z-index: auto` paints like a context in the layer 0 step, but its own layered
/// descendants belong to the enclosing context. Each context paints atomically, and the
/// clips of `overflow` ancestors still apply to layered descendants.
/// In-flow content paints in three steps (also inside each float, atomic inline box and
/// positioned box, which paint atomically): the backgrounds and borders of the
/// in-flow blocks in tree order (step 4), then the floats of the context in tree order (step 5,
/// each painted like a stacking context except that its positioned and layered descendants belong
/// to the enclosing context), then the list markers, lines and atomic inline boxes (step 7). A
/// float inside an `overflow` clip is still clipped by it.
/// On a line, text fragments and `inline-block` boxes paint in tree order, and each
/// `inline-block` paints atomically (background, border, then its own contents, inside its
/// own opacity layer) where it sits.
/// A box with `opacity < 1` is wrapped in `PushLayer`/`PopLayer` around everything its stacking
/// context paints (its own background, border and text and all descendants); `opacity: 0`
/// paints nothing.
/// `visibility: hidden` (or `collapse`) omits a box's own items (background, border, outline,
/// list marker, text and inline fragments) while its layers, clips and visible descendants
/// are unchanged.
/// A box with `overflow-x` and/or `overflow-y` other than `visible` clips (on each clipping axis,
/// the other one unbounded) everything its descendants paint (their
/// text, backgrounds, borders, decorations and layers) to its padding box with
/// `PushClip`/`PopClip`; the box's own background and border are outside its clip. Items wholly
/// outside the open clips are not emitted, and layer bounds are limited to the clip.
/// An inline element's fragment on a line (background, then border, rectangular: `border-radius`
/// is ignored there) paints before the text of the element and after that of its parent; where
/// it ties with an `inline-block`, it paints first. Its colours are faded by the element's
/// accumulated opacity like text.
/// Text decorations: underline and overline lines precede the fragment's text, line-through
/// follows it. Inline opacity (`TextFragment::opacity`) is applied to the fragment's own
/// colours rather than as a group.
/// A box whose `transform` is not `none` is wrapped in `PushTransform`/`PopTransform` around
/// everything it paints (inside its opacity layer); one whose matrix is not invertible, not
/// finite or absurdly large paints nothing. Items inside a transform group are in the box's
/// own coordinates and are tested only against clips opened inside the group; the group's
/// transformed bounds are tested against the outer clips. Inline (non-replaced) elements are
/// not transformable and ignore `transform`; `inline-block` boxes are.
/// A box whose `filter` is not `none` is wrapped in `PushFilter`/`PopFilter` around everything
/// its stacking context paints, inside the transform group and the opacity layer; its bounds are
/// the content's grown by the blur reach, and the group is dropped when that is wholly outside the
/// open clips.
/// Iterative, so arbitrarily deep trees cannot overflow the stack.
pub fn build_display_list(tree: &lode_layout::LayoutTree) -> DisplayList {
    let inputs = PaintInputs {
        doc: None,
        images: &BackgroundImages::new(),
        frames: &FrameMap::default(),
        sticky: &Default::default(),
        scrollers: &Default::default(),
    };
    build_lists(tree, &inputs, None).0
}

/// [`build_display_list`] together with the [`HitMap`] of the same paint order, for hit testing.
pub fn build_display_list_with_hits(tree: &lode_layout::LayoutTree) -> (DisplayList, HitMap) {
    build_display_list_with_images(tree, &BackgroundImages::new())
}

/// The decoded images of `url()` image references (`background-image`, `border-image` and
/// `mask-image`), keyed by the URL string as it is in [`lode_css::ComputedStyle::background_urls`]
/// and the other URL lists. A reference whose URL is not in the map (not loaded, broken)
/// paints nothing.
pub type BackgroundImages = HashMap<std::sync::Arc<str>, std::sync::Arc<lode_image::DecodedImage>>;

/// The key in [`BackgroundImages`] of the image of the inline `<svg>` element `node`. It is no
/// URL that a style can have: CSS has no NUL.
pub fn inline_svg_key(node: lode_dom::NodeId) -> std::sync::Arc<str> {
    format!("\0svg {} {}", node.index(), node.generation()).into()
}

/// The painted nested document of an `<iframe>` (a replaced box with
/// [`lode_layout::ControlMark::Frame`]), for [`build_display_list_with_frames`].
#[derive(Clone, Debug, PartialEq)]
pub struct FrameContent {
    /// The nested document's display list items, in its own document px (origin at the top-left
    /// of the nested document, not scrolled).
    pub items: Vec<DisplayItem>,
    /// The nested document's canvas colour, filled behind its items.
    pub background: Color,
    /// The nested document's vertical scroll offset: the frame shows the region of its document
    /// that starts this far down.
    pub scroll_y: f32,
    /// The nested document's horizontal scroll offset: the frame shows the region of its
    /// document that starts this far right.
    pub scroll_x: f32,
    /// How many of the last `items` are the frame's own scrollbars, which stay where the frame
    /// is: in a scroll layer (see [`ScrollLayer`]) they are painted after its scroll group, at
    /// the place `scroll_x` / `scroll_y` give them, so that a compositor scrolling the
    /// document leaves them in place.
    pub overlay: usize,
}

/// The nested documents to paint into `<iframe>` boxes, by the iframe element.
pub type FrameMap = lode_dom::NodeMap<FrameContent>;

/// [`build_display_list_with_hits`] with the images of `url()` background layers.
pub fn build_display_list_with_images(
    tree: &lode_layout::LayoutTree,
    images: &BackgroundImages,
) -> (DisplayList, HitMap) {
    build_display_list_with_frames(tree, None, images, &FrameMap::default())
}

/// [`build_display_list_with_images`] that also paints nested documents into the content boxes
/// of `<iframe>` elements: for a visible iframe box with an entry in `frames`, the content box
/// is clipped, filled with the frame's canvas colour and the frame's items are painted inside,
/// moved so that the frame's scroll position (`scroll_x`, `scroll_y`) is at the top-left of the
/// content box (the shift is rounded to whole px so that the frame's text stays sharp). The
/// frame is one offscreen group
/// (a translation, see [`DisplayItem::PushTransform`]). Hit targets of the frame's content are
/// not recorded: a hit inside the box is a hit on the iframe element. An iframe among the
/// `scrollers` of [`build_display_list_with_layers`] has its document painted unscrolled in a
/// [`DisplayItem::PushScroll`] group right inside the content box's clip, at the frame's scroll
/// offset, with the content box as its port.
pub fn build_display_list_with_frames(
    tree: &lode_layout::LayoutTree,
    doc: Option<&lode_dom::Document>,
    images: &BackgroundImages,
    frames: &FrameMap,
) -> (DisplayList, HitMap) {
    build_display_list_with_sticky(tree, doc, images, frames, &Default::default())
}

/// [`build_display_list_with_frames`] for a tree from [`lode_layout::viewport_for_compositor`]:
/// the boxes of `sticky`, at their place in flow, are each painted in a
/// [`DisplayItem::PushSticky`] group that the rasterizer (and the hit map) moves by its shift
/// for the scroll offset, so the list does not depend on the vertical scroll offset.
pub fn build_display_list_with_sticky(
    tree: &lode_layout::LayoutTree,
    doc: Option<&lode_dom::Document>,
    images: &BackgroundImages,
    frames: &FrameMap,
    sticky: &lode_dom::NodeMap<lode_layout::StickyShift>,
) -> (DisplayList, HitMap) {
    build_display_list_with_layers(
        tree,
        doc,
        images,
        frames,
        sticky,
        &lode_dom::NodeMap::default(),
    )
}

/// [`build_display_list_with_sticky`] that also paints the content of each container in
/// `scrollers` unscrolled, in [`DisplayItem::PushScroll`] groups that the rasterizer (and the
/// hit map) moves by the container's offset. The tree must leave those containers
/// unscrolled ([`lode_layout::apply_scroll`] without them).
pub fn build_display_list_with_layers(
    tree: &lode_layout::LayoutTree,
    doc: Option<&lode_dom::Document>,
    images: &BackgroundImages,
    frames: &FrameMap,
    sticky: &lode_dom::NodeMap<lode_layout::StickyShift>,
    scrollers: &lode_dom::NodeMap<ScrollLayer>,
) -> (DisplayList, HitMap) {
    let inputs = PaintInputs {
        doc,
        images,
        frames,
        sticky,
        scrollers,
    };
    build_display_list_again(tree, &inputs, &HitMap::default())
}

/// Builds the list, and with `before` (the hit map of the list before, or an empty one) the hit
/// map.
fn build_lists(
    tree: &lode_layout::LayoutTree,
    inputs: &PaintInputs<'_>,
    before: Option<&HitMap>,
) -> (DisplayList, Option<HitMap>) {
    let PaintInputs {
        doc,
        images,
        frames,
        sticky,
        scrollers,
    } = *inputs;
    let mut out = ListBuilder::new(tree, before.is_some(), sticky, scrollers);
    if let Some(before) = before {
        out.wanted.clone_from(&before.wanted);
    }
    let adopted = match (&tree.root, doc) {
        (Some(root), Some(doc)) => adopt::find(root, doc, scrollers),
        _ => Default::default(),
    };
    let stack: Vec<Work> = tree
        .root
        .iter()
        .map(|b| Work::Context(b, Point::default(), Incoming::Flat(None)))
        .collect();
    let inputs = (tree, doc, images, frames, &adopted);
    paint_works(&mut out, stack, inputs, None);
    loop {
        while !out.clips.is_empty() {
            out.pop_clip();
        }
        if out.open.is_empty() {
            break;
        }
        out.pop_group();
    }
    let list = DisplayList {
        background: tree.canvas_background,
        items: out.items,
    };
    let hits = before.is_some().then(|| {
        let mut map = HitMap::new(out.hits, out.hit_owners);
        map.motion = out.motion;
        map.wanted = out.wanted;
        map.spots = out.spots;
        map.adopts = !adopted.moved.is_empty() || !adopted.beside.is_empty();
        map
    });
    (list, hits)
}

/// What a tree is painted from besides its boxes.
type Inputs<'t, 'a> = (
    &'a lode_layout::LayoutTree,
    Option<&'t lode_dom::Document>,
    &'t BackgroundImages,
    &'t FrameMap,
    &'t adopt::Adopted<'a>,
);

/// Paints the works in `stack`, the last one first, inside the outline scope `scope` (the open
/// groups and clips of it, and how many outlines wait there). Returns how many outlines more wait
/// for the end of that.
fn paint_works<'a>(
    out: &mut ListBuilder,
    mut stack: Vec<Work<'a>>,
    (tree, doc, images, frames, adopted): Inputs<'_, 'a>,
    scope: Option<(usize, usize, usize)>,
) -> usize {
    let record_hits = out.record_hits;
    // The root box's background images are positioned in the root box and painted over the
    // whole canvas (CSS Backgrounds 3 §2.11.2), clipped per layer by [`canvas_clip`].
    let canvas = Rect {
        x: 0.0,
        y: 0.0,
        width: tree.viewport.width,
        height: tree.document_height,
    };
    let canvas_of = |b: &lode_layout::LayoutBox| {
        tree.root
            .as_ref()
            .is_some_and(|r| std::ptr::eq(r, b))
            .then_some(canvas)
    };
    let gutter = gutter_clip(tree);
    let page_clip = gutter.filter(|_| tree.document_width <= tree.viewport.width);
    // Delay ordinary flow outlines until after the positive layers of their
    // own stacking context. Never transport a ring out of an intervening
    // overflow clip, transform or effect group. A group's own outline already
    // follows the group's descendants and stays outside its overflow clip.
    enum Deferred<'a> {
        Block(Box<DisplayItem>),
        Inline(&'a lode_layout::InlineBoxFragment, Point),
    }
    let mut outline_scopes: Vec<(usize, usize, usize)> = scope
        .map(|(open, clips, _)| (open, clips, 0))
        .into_iter()
        .collect();
    let waiting = scope.map_or(0, |s| s.2);
    let mut outlines = Vec::new();
    while let Some(work) = stack.pop() {
        if matches!(work, Work::FlowOutline(_) | Work::InlineOutline(..))
            && waiting + outlines.len() < MAX_INLINE_OUTLINES
            && let Some(&(layers, clips, _)) = outline_scopes.last()
            && layers == out.open.len()
            && clips == out.clips.len()
        {
            match work {
                Work::FlowOutline(item) => outlines.push(Deferred::Block(item)),
                Work::InlineOutline(f, at) if f.outline.is_some() => {
                    outlines.push(Deferred::Inline(f, at))
                }
                _ => {}
            }
            continue;
        }
        match work {
            Work::FinishOutlines => {
                if let Some((_, _, start)) = outline_scopes.pop() {
                    for w in outlines.drain(start..) {
                        match w {
                            Deferred::Inline(f, at) => push_inline_outline(out, f, at),
                            Deferred::Block(item) => push_outline_item(out, *item),
                        }
                    }
                }
            }
            Work::FlowOutline(item) => push_outline_item(out, *item),
            Work::Pseudo(b, frame, ctx3d, away) => {
                let acc = ctx3d.filter(|m| m.iter().all(|v| v.is_finite()));
                let away = match &acc {
                    Some(m) => transform::matrix4_faces_away(&transform::Matrix4 { m: **m }),
                    None => away,
                };
                if b.style.backface_hidden && away {
                    continue;
                }
                let projection = match acc {
                    Some(m) => match transform::project_matrix(&transform::Matrix4 { m: *m }) {
                        Some(p) if !p.is_identity() => Some(p),
                        Some(_) => None,
                        None => continue,
                    },
                    None => None,
                };
                if let Some(p) = projection {
                    out.push_box_transform(p);
                    stack.push(Work::PopTransform);
                }
                // The group stays open through the box's content and outline (the outline
                // work pops before `PopTransform`): no second wrapper around the outline.
                paint_head(
                    out,
                    &mut stack,
                    b,
                    frame,
                    Phase::Full,
                    (images, frames),
                    canvas_of(b),
                    None,
                );
                let mut floats = collect_entries(b, frame, false, doc, None, adopted).floats;
                for f in &mut floats {
                    f.away = away;
                }
                push_flow(&mut stack, b, frame, floats, away);
            }
            Work::Block(b, frame, away) => {
                if b.style.backface_hidden && away {
                    continue;
                }
                paint_head(
                    out,
                    &mut stack,
                    b,
                    frame,
                    Phase::Block,
                    (images, frames),
                    canvas_of(b),
                    None,
                );
                push_content(&mut stack, b, frame, Phase::Block, away);
            }
            Work::Inline(b, frame, away) => {
                if b.style.backface_hidden && away {
                    continue;
                }
                paint_head(
                    out,
                    &mut stack,
                    b,
                    frame,
                    Phase::Inline,
                    (images, frames),
                    canvas_of(b),
                    None,
                );
                push_content(&mut stack, b, frame, Phase::Inline, away);
            }
            Work::PushPlane(p) => out.push_box_transform(p),
            Work::Outline(item, projection) => {
                if let Some(p) = projection {
                    out.push_box_transform(p);
                }
                push_outline_item(out, *item);
                if projection.is_some() {
                    out.pop_group();
                }
            }
            Work::Context(b, frame, incoming) => {
                let alone = canvas_of(b).is_none() && matches!(incoming, Incoming::Flat(None));
                out.waiting = waiting + outlines.len();
                let spot = out.begin_spot(b, frame, None, alone);
                stack.extend(spot.map(Work::EndSpot));
                let d = lode_layout::placed(b, frame);
                let border = d.border_box();
                let opacity = sane_opacity(b.style.opacity);
                if opacity <= 0.0 && !b.style.animated_layer() {
                    if !record_hits {
                        continue;
                    }
                    // CSS Color 4: opacity does not affect hit testing. Isolate
                    // extents too, so no transparent child expands a parent layer.
                    out.push_layer(0.0);
                    out.begin_transparent_hits();
                    stack.push(Work::DiscardTransparent(out.motion.len(), spot));
                }
                // A transform or parent perspective that is not invertible (or not finite)
                // paints the box and everything inside it as nothing; the identity needs no
                // group. A parent's perspective combines with the box's own transform in 4x4
                // before the plane is projected.
                let own = if !b.style.has_transform() {
                    transform::Matrix4::IDENTITY
                } else {
                    match transform::matrix4(
                        &b.style.transform_list(),
                        &b.style.transform_origin,
                        border,
                    ) {
                        Some(m) => m,
                        None => continue,
                    }
                };
                let (total, acc3d) = match &incoming {
                    Incoming::Context3d(a) => {
                        let a = transform::Matrix4 { m: **a };
                        (a.compose(own), Some(a))
                    }
                    Incoming::Flat(Some(p)) => (transform::Matrix4 { m: **p }.compose(own), None),
                    Incoming::Flat(None) => (own, None),
                };
                let projection = match transform::project_matrix(&total) {
                    Some(p) if !p.is_identity() => Some(p),
                    Some(_) => None,
                    None => continue,
                };
                // `backface-visibility: hidden`: a box turned away from the viewer (the z
                // component of the projected normal, with a perspective row in the inverse
                // transpose; in a 3D rendering context the accumulated transform counts,
                // otherwise ancestors are flattened and do not) paints nothing, nor does
                // anything inside it.
                let away = transform::matrix4_faces_away(&total);
                if b.style.backface_hidden && away {
                    continue;
                }
                let persp = transform::perspective_matrix4(&b.style, border);
                // A box keeps its children in its 3D space (`transform-style: preserve-3d`)
                // when it establishes a 3D rendering context (it is in one, has a transform
                // or has perspective) and no grouping property flattens it.
                let has_3d_space = b.style.transform_style == lode_css::TransformStyle::Preserve3d
                    && !flattens_3d(&b.style)
                    && (acc3d.is_some()
                        || b.style.has_transform()
                        || b.style.perspective.is_some());
                if has_3d_space {
                    // No group wraps the whole context: its own plane (head, flow content,
                    // outline and flattened entries) gets the box's projected transform, and
                    // each participating child gets the accumulated 4x4 projected on its own.
                    if b.style.has_transform() || b.style.perspective.is_some() {
                        out.no_fixed += 1;
                        out.fixed_blocked += 1;
                        stack.push(Work::EndNoFixed);
                    }
                    if let Some(p) = projection {
                        out.push_box_transform(p);
                    }
                    paint_head(
                        out,
                        &mut stack,
                        b,
                        frame,
                        Phase::Full,
                        (images, frames),
                        canvas_of(b),
                        projection,
                    );
                    if projection.is_some() {
                        out.pop_group();
                    }
                    if let Some(clip) = page_clip.filter(|_| canvas_of(b).is_some()) {
                        out.push_clip(clip);
                        stack.push(Work::PopClip);
                    }
                    let child_acc = total.compose(persp.unwrap_or(transform::Matrix4::IDENTITY));
                    let root_ctx = Some(RootCtx {
                        acc: child_acc,
                        projection,
                        away,
                    });
                    let Collected {
                        layered: mut entries,
                        floats,
                    } = collect_entries(b, frame, true, doc, root_ctx, adopted);
                    entries.sort_by_key(Entry::key);
                    let first_zero = entries.partition_point(|e| e.key().0 < 0);
                    let first_positive = entries.partition_point(|e| e.key().0 <= 0);
                    let mut above = entries.split_off(first_positive);
                    let mut zero = entries.split_off(first_zero);
                    let mut below = entries;
                    stack.extend(above.drain(..).rev().map(Work::Entry));
                    stack.extend(zero.drain(..).rev().map(Work::Entry));
                    if let Some(p) = projection {
                        stack.push(Work::PopTransform);
                        push_flow(&mut stack, b, frame, floats, away);
                        stack.push(Work::PushPlane(p));
                    } else {
                        push_flow(&mut stack, b, frame, floats, away);
                    }
                    stack.extend(below.drain(..).rev().map(Work::Entry));
                    continue;
                }
                // The blend group is outermost: the faded, transformed and filtered result is
                // what blends. An `isolate` box that already has a group of its own isolates
                // its content without another surface.
                // A clip that resolves to nothing hides the box and everything inside it.
                let clip_shape = b.style.clip_path.as_deref().map(|c| {
                    clip_path::resolve(c, &b.style.border_radius, &b.style.corner_shape, &d)
                });
                if clip_shape.as_ref().is_some_and(|s| s.bounds().is_none()) {
                    continue;
                }
                // A mask whose layers paint nowhere hides the box and everything inside it.
                let mask = if b.style.mask.is_empty()
                    && b.style.mask_border.source.is_none()
                    && b.style.mask_border.source_url.is_none()
                {
                    None
                } else {
                    match mask_layers(b, &d, images) {
                        Some(m) => Some(m),
                        None => continue,
                    }
                };
                let has_backdrop = !b.style.backdrop_filter.is_empty();
                let grouped = opacity < 1.0
                    || projection.is_some()
                    || !b.style.filter.is_empty()
                    || has_backdrop
                    || clip_shape.is_some()
                    || mask.is_some();
                let Collected {
                    layered: mut entries,
                    floats,
                } = collect_entries(b, frame, true, doc, None, adopted);
                // A stacking context is an isolated group (Compositing and Blending 1 §3.2): what
                // blends inside it never blends with what is behind it. The surface is only
                // needed when something does. The root's group holds the canvas.
                let isolated = b.style.isolate
                    || (canvas_of(b).is_none()
                        && entries
                            .iter()
                            .any(|e| e.b.style.mix_blend_mode != lode_css::BlendMode::Normal));
                // A fixed box is placed relative to the viewport: its whole subtree, outside every
                // other group, is moved by the scroll at raster time. Inside a transformed or
                // filtered ancestor (or another fixed box) it is placed relative to that
                // ancestor and scrolls with it.
                // A sticky box the layout left in flow is moved by the rasterizer: the group is
                // outermost, around everything the box paints.
                if b.style.position == lode_css::Position::Sticky
                    && let Some(shift) = b.node.and_then(|n| out.sticky.get(&n)).copied()
                {
                    out.push_sticky(shift);
                    stack.push(Work::PopSticky);
                }
                if b.style.position == lode_css::Position::Fixed
                    && out.fixed_blocked == 0
                    && canvas_of(b).is_none()
                {
                    out.push_fixed();
                    out.fixed_blocked += 1;
                    stack.push(Work::PopFixed);
                    // The clips outside do not apply in a fixed group.
                    if let Some(clip) = gutter {
                        out.push_clip(clip);
                        stack.push(Work::PopClip);
                    }
                }
                let outermost = out.no_fixed == 0 && out.fixed_blocked == 0;
                if b.style.has_transform()
                    || !b.style.filter.is_empty()
                    || has_backdrop
                    || b.style.perspective.is_some()
                    || b.style.has_layout_containment()
                    || b.style.will_change_containing_block()
                {
                    out.no_fixed += 1;
                    out.fixed_blocked += 1;
                    stack.push(Work::EndNoFixed);
                }
                // The backdrop group is outermost of the box's own groups: it reads the
                // backdrop behind the box (before anything of the box paints) and holds the
                // filtered result under the box's background, border and content. Its opacity
                // is applied when the group composites, so the filtered backdrop fades too.
                if has_backdrop {
                    let rect = d.border_box();
                    let radii = CornerRadii::resolve_shaped(
                        &b.style.border_radius,
                        &b.style.corner_shape,
                        rect.width,
                        rect.height,
                    );
                    let filters = resolved_filters(&b.style.backdrop_filter, b.style.color);
                    out.push_backdrop_filter(rect, radii, filters, opacity);
                    stack.push(Work::PopBackdropFilter);
                }
                // Only complete isolated, unclipped top-level contexts may be
                // peeled off. Ancestor effects and scroll spaces stay on the CPU.
                if record_hits
                    && mask.is_none()
                    && clip_shape.is_none()
                    && out.motion.len() < MAX_MOTION
                    && out.open.is_empty()
                    && out.clips.is_empty()
                    && outermost
                    && !has_backdrop
                    && b.style.mix_blend_mode == lode_css::BlendMode::Normal
                    && !isolated
                    && b.style.perspective.is_none()
                    && matches!(incoming, Incoming::Flat(None))
                    && !matches!(projection, Some(transform::BoxTransform::Projective(_)))
                    && (b.style.animated_layer() || b.style.transition.is_some())
                    && let Some(node) = b.node
                {
                    stack.push(Work::EndMotion(
                        node,
                        out.items.len(),
                        usize::from(opacity < 1.)
                            + usize::from(projection.is_some())
                            + usize::from(!b.style.filter.is_empty()),
                        border,
                    ));
                }
                let mode = b.style.mix_blend_mode;
                if mode != lode_css::BlendMode::Normal || (isolated && !grouped) {
                    out.push_blend(mode);
                    stack.push(Work::PopBlend);
                }
                if opacity < 1.0 && !has_backdrop {
                    out.push_layer(opacity);
                    stack.push(Work::PopLayer);
                }
                // The group wraps the whole stacking context: its own items, the negative and
                // positive z layers and the in-flow content.
                if let Some(p) = projection {
                    out.push_box_transform(p);
                    stack.push(Work::PopTransform);
                }
                // The mask applies to the clipped, filtered result (Masking 1 §6.1).
                if let Some((area, layers)) = mask {
                    out.push_mask(area, layers);
                    stack.push(Work::PopMask);
                }
                // The clip applies to the filtered result (Filter Effects 1 §2, Masking 1 §5).
                if let Some(shape) = clip_shape {
                    out.push_clip_path(shape);
                    stack.push(Work::PopClipPath);
                }
                if let Some(clip) = css_clip(b, frame) {
                    push_overflow_clip(out, &mut stack, &clip);
                }
                // The filter is innermost: it runs in the box's own coordinates, before the
                // transform moves the result and the opacity fades it (Filter Effects 1 §2).
                if !b.style.filter.is_empty() {
                    out.push_filter(resolved_filters(&b.style.filter, b.style.color));
                    stack.push(Work::PopFilter);
                }
                paint_head(
                    out,
                    &mut stack,
                    b,
                    frame,
                    Phase::Full,
                    (images, frames),
                    canvas_of(b),
                    None,
                );
                if let Some(clip) = page_clip.filter(|_| canvas_of(b).is_some()) {
                    out.push_clip(clip);
                    stack.push(Work::PopClip);
                }
                if let Some(p) = persp {
                    for e in &mut entries {
                        if e.direct && e.stacking && matches!(e.incoming, Incoming::Flat(_)) {
                            e.incoming = Incoming::Flat(Some(Box::new(p.m)));
                        }
                    }
                }
                // One sort per context; stable for boxes without a key.
                entries.sort_by_key(Entry::key);
                let first_zero = entries.partition_point(|e| e.key().0 < 0);
                let first_positive = entries.partition_point(|e| e.key().0 <= 0);
                let mut above = entries.split_off(first_positive);
                let mut zero = entries.split_off(first_zero);
                let mut below = entries;
                // Pushed in reverse of the painting order.
                outline_scopes.push((out.open.len(), out.clips.len(), outlines.len()));
                stack.push(Work::FinishOutlines);
                stack.extend(above.drain(..).rev().map(Work::Entry));
                stack.extend(zero.drain(..).rev().map(Work::Entry));
                push_flow(&mut stack, b, frame, floats, false);
                stack.extend(below.drain(..).rev().map(Work::Entry));
            }
            Work::Entry(e) => {
                if let Some(p) = e.wrapper {
                    out.push_box_transform(p);
                    stack.push(Work::PopTransform);
                }
                for c in &e.clips {
                    push_overflow_clip(out, &mut stack, c);
                }
                // The clips pop after the box: the box runs first (it is on top).
                stack.push(if e.stacking {
                    Work::Context(e.b, e.frame, e.incoming)
                } else {
                    let (ctx, away) = match e.incoming {
                        Incoming::Context3d(a) => (Some(a), false),
                        Incoming::Flat(_) => (None, e.away),
                    };
                    Work::Pseudo(e.b, e.frame, ctx, away)
                });
            }
            Work::Marker(b, at) => {
                match b
                    .marker
                    .as_ref()
                    .filter(|_| b.style.visibility == lode_css::Visibility::Visible)
                {
                    Some(ListMarker::Bullet {
                        shape,
                        rect,
                        color,
                        image,
                    }) => {
                        let rect = moved(*rect, at);
                        if let Some(place) = image
                            && let Some(url) = b.style.list_style_image.as_ref()
                            && let Some(img) = images.get(url)
                        {
                            let rect = marker_image(place, img, at);
                            out.push(
                                DisplayItem::Image {
                                    rect,
                                    dest: rect,
                                    rendering: b.style.image_rendering,
                                    image: img.clone(),
                                    radii: CornerRadii::default(),
                                },
                                Extent::of_rect(rect),
                            );
                            continue;
                        }
                        // On whole pixels; the line of a circle runs along the edge of its box.
                        let line = if *shape == BulletShape::Circle {
                            1.0
                        } else {
                            0.0
                        };
                        let rect = Rect {
                            x: rect.x.round() - line / 2.0,
                            y: rect.y.round() - line / 2.0,
                            width: rect.width + line,
                            height: rect.height + line,
                        };
                        out.push(
                            DisplayItem::Bullet {
                                shape: *shape,
                                rect,
                                color: *color,
                            },
                            Extent::of_rect(rect),
                        );
                    }
                    Some(ListMarker::Text(f)) => push_fragment(out, f, at),
                    None => {}
                }
            }
            Work::Text(f, line, at) => {
                if out.record_hits && f.visible && f.hittable && f.width > 0.0 {
                    let rect = Rect {
                        x: at.x + f.origin.x,
                        y: line.y,
                        width: f.width,
                        height: line.height,
                    };
                    out.inline_hit(rect, f.node, f.opacity);
                }
                if f.visible && f.option_hovered {
                    push_list_highlight(out, f, line, lode_layout::LIST_BOX_HOVER);
                }
                if f.visible && f.option_selected {
                    push_list_highlight(out, f, line, lode_layout::LIST_BOX_HIGHLIGHT);
                }
                if f.visible && !f.find.is_empty() {
                    push_find_highlights(out, f, line, at);
                }
                if f.visible
                    && let Some(marks) = &f.custom
                {
                    highlight::paint(out, f, marks, line, at);
                    continue;
                }
                match &f.selection {
                    Some(sel) if f.visible && !f.glyphs.is_empty() => {
                        push_selected_fragment(out, f, sel, line, at);
                    }
                    _ => push_fragment(out, f, at),
                }
            }
            Work::InlineBox(f, line, at) => push_inline_box(out, f, (line, at), images),
            Work::InlineOutline(f, at) => push_inline_outline(out, f, at),
            Work::EndNoFixed => {
                out.no_fixed -= 1;
                out.fixed_blocked -= 1;
            }
            Work::PopFixed => {
                out.pop_group();
                out.fixed_blocked -= 1;
            }
            Work::DiscardTransparent(keep, spot) => {
                if let Some((start, _)) = out.open.pop() {
                    out.items.truncate(start);
                }
                out.motion.truncate(keep);
                out.hide_spots(spot.map_or(usize::MAX, |s| s + 1));
                out.hit_clip(DisplayItem::PopLayer);
            }
            Work::EndMotion(node, start, skip, rect) => {
                let end = out.items.len();
                if end > start + skip * 2 && out.motion.len() < MAX_MOTION {
                    out.motion.push(Candidate {
                        node,
                        outer: start..end,
                        inner: start + skip..end - skip,
                        rect,
                    });
                }
            }
            Work::PopSticky | Work::PopScroll => out.pop_group(),
            Work::PopLayer
            | Work::PopTransform
            | Work::PopFilter
            | Work::PopBackdropFilter
            | Work::PopClipPath
            | Work::PopMask
            | Work::PopBlend => out.pop_group(),
            Work::PopClip => out.pop_clip(),
            Work::EndSpot(i) => out.end_spot(i),
            Work::Own(b, frame, phase) => {
                paint_own(out, b, frame, phase, (images, frames), None);
            }
        }
    }
    outlines.len()
}

/// Emits the box's own items (shadows, background, border), opens its overflow clip and queues
/// the work that closes the clip and paints the outline after its content. `canvas` is the
/// canvas rectangle for the root box: its background images are clipped by each layer's
/// `background-clip` relative to the canvas (see [`canvas_clip`]) instead of the box, and the
/// colour is the display list's background.
#[allow(clippy::too_many_arguments)]
fn paint_head<'a>(
    out: &mut ListBuilder,
    stack: &mut Vec<Work<'a>>,
    b: &'a lode_layout::LayoutBox,
    frame: Point,
    phase: Phase,
    (images, frames): (&BackgroundImages, &FrameMap),
    canvas: Option<Rect>,
    outline_projection: Option<transform::BoxTransform>,
) {
    // The inline content step paints only the outline and opens only the overflow clip: most
    // boxes have neither.
    if phase == Phase::Inline
        && b.style.outline_style == BorderStyle::None
        && !b.style.overflow_x.clips()
        && !b.style.overflow_y.clips()
        && !b.style.has_paint_containment()
    {
        return;
    }
    let (rect, clipped) = paint_own(out, b, frame, phase, (images, frames), canvas);
    let visible = b.style.visibility == lode_css::Visibility::Visible;
    let area = visible && rect.width > 0.0 && rect.height > 0.0;
    // The outline paints after everything else of the box (own content and descendants),
    // outside its overflow clip; it follows the rounded border edge.
    if area
        && phase != Phase::Block
        && let Some(item) = outline_item(&b.style, rect)
    {
        if phase == Phase::Inline {
            stack.push(Work::FlowOutline(Box::new(item)));
        } else {
            stack.push(Work::Outline(Box::new(item), outline_projection));
        }
    }
    if b.style.overflow_x.clips() || b.style.overflow_y.clips() || b.style.has_paint_containment() {
        push_overflow_clip(out, stack, &overflow_clip(b, &clipped));
    }
}

/// Paints what a box paints before its contents. Returns its border box and the box that its
/// `overflow` clips to.
fn paint_own(
    out: &mut ListBuilder,
    b: &lode_layout::LayoutBox,
    frame: Point,
    phase: Phase,
    (images, frames): (&BackgroundImages, &FrameMap),
    canvas: Option<Rect>,
) -> (Rect, lode_layout::Dimensions) {
    let spot = (phase != Phase::Inline && out.wants(b))
        .then(|| out.begin_spot(b, frame, Some(phase), canvas.is_none()))
        .flatten();
    // The box model in document px: the content rectangle at its position, the rest derived.
    let wrapper = lode_layout::placed(b, frame);
    let mut dims = b.table_grid_dimensions(wrapper);
    let mut clipped = dims;
    let legend = controls::legend(b, &dims);
    if let Some((down, _)) = legend {
        dims.content.y += down;
        dims.content.height -= down;
        // The legend is not in what `overflow` clips.
        clipped.padding.top += clipped.border.top;
        clipped.border.top = 0.0;
    }
    let rect = dims.border_box();
    // `visibility: hidden` skips the box's own items (background, border, outline, marker)
    // but keeps its layers and clips, so visible descendants still paint inside them.
    let visible = b.style.visibility == lode_css::Visibility::Visible;
    let area = visible && rect.width > 0.0 && rect.height > 0.0;
    // The inline content step paints no background, border or replaced content of the box.
    let paints = phase != Phase::Inline;
    let has_area = area && paints;
    let hittable = b.style.pointer_events.hits();
    let native = has_area.then(|| controls::native_look(&b.style)).flatten();
    let radii = if let Some(n) = &native {
        controls::round(n.radius)
    } else if has_area {
        CornerRadii::resolve_shaped(
            &b.style.border_radius,
            &b.style.corner_shape,
            rect.width,
            rect.height,
        )
    } else {
        CornerRadii::ZERO
    };
    if has_area
        && hittable
        && out.record_hits
        && let Some(node) = b.node.or(b.order.pseudo)
    {
        out.hit_region(rect, radii, node);
    }
    let shadows = has_area && !b.style.box_shadow.is_empty();
    if shadows {
        // Outer shadows paint below the background, the last one first.
        push_shadows(out, b, rect, radii, false);
    }
    if let Some(n) = &native {
        out.push(
            DisplayItem::RoundedRect {
                rect,
                color: n.face,
                radii,
            },
            Extent::of_rect(rect),
        );
    } else if has_area && !controls::covers_background(b) {
        paint_backgrounds(out, b, frame, canvas, images, (&dims, rect, radii));
    }
    if shadows {
        // Inset shadows paint above the background and below the border.
        push_shadows(out, b, rect, radii, true);
    }
    let w = b.style.border_width;
    let styles = b.style.border_style;
    let solid = |wd: f32, st: BorderStyle| wd > 0.0 && st.paints();
    // A `border-image` (gradient or loaded `url()` image) replaces the border styles' painting
    // (the widths still lay out).
    let border_image = if has_area {
        border_image_item(b, rect, images)
    } else {
        None
    };
    if let Some(item) = border_image {
        let extent = match &item {
            DisplayItem::BorderImage { rect, .. } | DisplayItem::BorderImageUrl { rect, .. } => {
                Extent::of_rect(*rect)
            }
            _ => None,
        };
        out.push(item, extent);
    } else if has_area
        && (solid(w.top, styles.top)
            || solid(w.right, styles.right)
            || solid(w.bottom, styles.bottom)
            || solid(w.left, styles.left))
    {
        let (widths, colors, styles) = match &native {
            Some(n) => (
                EdgeSizes {
                    top: n.width,
                    right: n.width,
                    bottom: n.width,
                    left: n.width,
                },
                Edges::all(n.border),
                Edges::all(BorderStyle::Solid),
            ),
            None => (dims.border, b.style.border_color, styles),
        };
        if let Some((_, gap)) = legend {
            out.push_clip_path(controls::all_but(rect, gap));
        }
        shade::push_border(out, rect, widths, colors, styles, radii);
        if legend.is_some() {
            out.pop_group();
        }
    }
    // A replaced element's gradient (`content: linear-gradient(...)`) fills the content box,
    // above the background and border, like an image with no intrinsic dimensions.
    if visible
        && paints
        && let Some(gradient) = b.replaced.as_ref().and_then(|r| r.gradient.as_ref())
    {
        let content = dims.content;
        if content.width > 0.0 && content.height > 0.0 {
            let radii = CornerRadii::resolve_shaped(
                &b.style.border_radius,
                &b.style.corner_shape,
                rect.width,
                rect.height,
            )
            .inset(dims.border)
            .inset(dims.padding)
            .scaled_to_fit(content.width, content.height);
            if let Some(item) = replaced_gradient_item(gradient, content, radii) {
                out.push(item, Extent::of_rect(content));
            }
        }
    }
    // A replaced element's image fills the content box, above the background and border.
    if visible
        && paints
        && let Some(image) = b.replaced.as_ref().and_then(|r| match r {
            r if r.svg.is_some() => images.get(&inline_svg_key(b.node?)),
            // The current frame of an animated image is in `images`.
            r => {
                let url = b.style.content_image();
                url.and_then(|u| images.get(u)).or(r.image.as_ref())
            }
        })
    {
        let content = dims.content;
        if content.width > 0.0 && content.height > 0.0 {
            // The border-radius clips the content at the padding edge minus the padding: the
            // rounded content edge.
            let radii = CornerRadii::resolve_shaped(
                &b.style.border_radius,
                &b.style.corner_shape,
                rect.width,
                rect.height,
            )
            .inset(dims.border)
            .inset(dims.padding)
            .scaled_to_fit(content.width, content.height);
            // The density of the image: the chosen `srcset` or `content: image-set()` source's
            // (the same clamp as layout).
            let d = match b.replaced.as_ref() {
                Some(r) if r.image.is_some() && r.density.is_finite() && r.density > 0.0 => r
                    .density
                    .clamp(lode_layout::MIN_DENSITY, lode_layout::MAX_DENSITY),
                _ => 1.0,
            };
            let d = if d.is_finite() && d > 0.0 { d } else { 1.0 };
            // The natural size is scaled by `zoom` (CSS Viewport 1 §4): lowering the density
            // by the effective zoom maps image pixels to the scaled layout px.
            let z = sane_zoom(b.style.effective_zoom);
            let d = if z > 0.0 { d / z } else { d };
            let natural = image.natural_size().scaled(1.0 / d);
            let (nw, nh) = if b.style.object_view_box.is_some() {
                (image.width() as f32 / d, image.height() as f32 / d)
            } else if natural.ratio.is_some() {
                natural.concrete(None, None, (content.width, content.height))
            } else {
                // An SVG image without proportions takes those of the box.
                (content.width, content.height)
            };
            // `object-view-box`: the view box in image pixels; it replaces the natural size
            // used for `object-fit` / `object-position`.
            let view = b.style.object_view_box.as_ref().map(|vb| {
                let (x, y, w, h) = vb.view_rect((nw, nh));
                Rect {
                    x: x * d,
                    y: y * d,
                    width: w * d,
                    height: h * d,
                }
            });
            let item = match view {
                Some(v) if v.width > 0.0 && v.height > 0.0 => Some(DisplayItem::ImageView {
                    rect: content,
                    dest: image::placement(
                        content,
                        (v.width / d, v.height / d),
                        b.style.object_fit,
                        b.style.object_position,
                    ),
                    view: v,
                    rendering: b.style.image_rendering,
                    image: std::sync::Arc::clone(image),
                    radii,
                }),
                // An empty view box shows nothing.
                Some(_) => None,
                None => Some(DisplayItem::Image {
                    rect: content,
                    dest: image::placement(
                        content,
                        (nw, nh),
                        b.style.object_fit,
                        b.style.object_position,
                    ),
                    rendering: b.style.image_rendering,
                    image: std::sync::Arc::clone(image),
                    radii,
                }),
            };
            if let Some(item) = item {
                out.push(item, Extent::of_rect(content));
            }
        }
    }
    // The nested document of an `<iframe>` fills its content box.
    if visible
        && paints
        && b.replaced.as_ref().and_then(|r| r.control) == Some(lode_layout::ControlMark::Frame)
        && let Some(content) = b.node.and_then(|n| frames.get(&n))
    {
        let layer = b.node.and_then(|n| out.scrollers.get(&n)).copied();
        out.push_frame(dims.content, content, layer);
    }
    // The mark of a checkbox, radio button, bar, slider or select arrow paints over the box;
    // `appearance: none` removes it (the colour swatch stays: it shows the value).
    if visible
        && paints
        && let Some(mark) = b.replaced.as_ref().and_then(|r| r.control)
        && (b.style.appearance.draws_native() || !controls::removed_by_appearance(mark))
    {
        for (item, area) in controls::items(mark, dims.content, &b.style) {
            out.push(item, Extent::of_rect(area));
        }
        if let Some((points, color)) = controls::shape(mark, (rect, dims.content), &b.style) {
            out.push_clip_path(ClipShape::Polygon {
                points,
                evenodd: false,
            });
            out.push(
                DisplayItem::SolidRect { rect, color },
                Extent::of_rect(rect),
            );
            out.pop_group();
        }
    }
    if let Some(spot) = spot {
        out.end_spot(spot);
    }
    (rect, clipped)
}

/// The `overflow` clip of a box: the padding-box rectangle and, when the box has rounded
/// corners and clips on both axes, the rounded padding edge.
#[derive(Clone)]
struct OverflowClip {
    /// The clipping box's element: a scroll group opens inside the clip when it is one of
    /// the builder's `scrollers`.
    node: Option<lode_dom::NodeId>,
    rect: Rect,
    /// The padding edge with the inner radii (CSS Backgrounds 3 §5.3: the outer radii minus the
    /// border widths, floored at 0); `None` for square corners.
    shape: Option<ClipShape>,
}

/// The clip that keeps the page's content, fixed boxes too, out of the gutter that
/// `scrollbar-gutter: stable` on the root reserves at the sides of the viewport; the canvas
/// covers the gutter. It is in document coordinates, so outside a fixed group it does not hold
/// for a document wider than the viewport, which may be scrolled sideways.
fn gutter_clip(tree: &lode_layout::LayoutTree) -> Option<Rect> {
    let [left, right, ..] = lode_layout::scrollbar_gutters(&tree.root.as_ref()?.style);
    (left > 0.0 || right > 0.0).then(|| Rect {
        x: left,
        y: -UNBOUNDED_CLIP,
        width: (tree.viewport.width - left - right).max(0.0),
        height: 2.0 * UNBOUNDED_CLIP,
    })
}

/// The rectangle of `clip: rect()` for an absolutely positioned box (Masking 1 §8.1): the sides
/// count from the top left corner of the border box, `auto` is the border edge.
fn css_clip(b: &lode_layout::LayoutBox, frame: Point) -> Option<OverflowClip> {
    let [top, right, bottom, left] = b.style.clip?;
    if !matches!(
        b.style.position,
        lode_css::Position::Absolute | lode_css::Position::Fixed
    ) {
        return None;
    }
    let r = lode_layout::placed(b, frame).border_box();
    let (x0, y0) = (left.unwrap_or(0.0), top.unwrap_or(0.0));
    Some(OverflowClip {
        node: None,
        rect: Rect {
            x: r.x + x0,
            y: r.y + y0,
            width: (right.unwrap_or(r.width) - x0).max(0.0),
            height: (bottom.unwrap_or(r.height) - y0).max(0.0),
        },
        shape: None,
    })
}

fn overflow_clip(b: &lode_layout::LayoutBox, d: &lode_layout::Dimensions) -> OverflowClip {
    let rect = overflow_clip_rect(b, d);
    let (clip_x, clip_y) = paint_clip_axes(&b.style);
    let both = clip_x && clip_y;
    let border = d.border_box();
    let shape = both
        .then(|| {
            let outer = CornerRadii::resolve_shaped(
                &b.style.border_radius,
                &b.style.corner_shape,
                border.width,
                border.height,
            );
            // The box edge the clip starts from (`overflow-clip-margin`'s visual box) with its
            // radii: the border edge, the padding edge (outer radii minus the border widths,
            // floored at 0) or the content edge (those minus the padding widths).
            let (base, radii) = match b.style.overflow_clip_box {
                lode_css::OverflowClipBox::BorderBox => (border, outer),
                lode_css::OverflowClipBox::PaddingBox | lode_css::OverflowClipBox::TextField => {
                    (d.padding_box(), outer.inset(d.border))
                }
                lode_css::OverflowClipBox::ContentBox => {
                    (d.content, outer.inset(d.border).inset(d.padding))
                }
            };
            // The margin grows the radius of every rounded corner with it (a square corner
            // stays square).
            let m = clip_margin(b);
            let grow = |r: Radius| {
                if r.x > 0.0 && r.y > 0.0 {
                    Radius {
                        x: r.x + m,
                        y: r.y + m,
                        shape: r.shape,
                    }
                } else {
                    Radius::default()
                }
            };
            let radii = CornerRadii {
                top_left: grow(radii.top_left),
                top_right: grow(radii.top_right),
                bottom_right: grow(radii.bottom_right),
                bottom_left: grow(radii.bottom_left),
            };
            let grown = Rect {
                x: base.x - m,
                y: base.y - m,
                width: base.width + 2.0 * m,
                height: base.height + 2.0 * m,
            };
            let inner = radii.scaled_to_fit(grown.width, grown.height);
            (!inner.is_zero()).then_some(ClipShape::Rect {
                rect: grown,
                radii: inner,
            })
        })
        .flatten();
    OverflowClip {
        node: b.node,
        rect,
        shape,
    }
}

/// Whether one axis of `b` clips and grows by `overflow-clip-margin`: `overflow` is `clip`,
/// or paint containment makes a `visible` axis behave as `clip` at used-value time (CSS
/// Containment 2 §3.5). `hidden`, `scroll` and `auto` keep their padding edge and ignore it.
fn clips_at_clip_edge(b: &lode_layout::LayoutBox, o: lode_css::Overflow) -> bool {
    o == lode_css::Overflow::Clip
        || (b.style.has_paint_containment() && o == lode_css::Overflow::Visible)
}

/// Which axes of `b` clip its contents: `(x, y)`. Paint containment clips both axes.
fn paint_clip_axes(style: &lode_css::ComputedStyle) -> (bool, bool) {
    let paint = style.has_paint_containment();
    (
        style.overflow_x.clips() || paint,
        style.overflow_y.clips() || paint,
    )
}

/// The `overflow-clip-margin` of `b` in px for the rounded shape: it only
/// applies to `overflow: clip` (`hidden`, `scroll` and `auto` ignore it), and
/// both axes must clip at the clip edge.
fn clip_margin(b: &lode_layout::LayoutBox) -> f32 {
    if clips_at_clip_edge(b, b.style.overflow_x) && clips_at_clip_edge(b, b.style.overflow_y) {
        b.style.overflow_clip_margin
    } else {
        0.0
    }
}

/// `item` moved by `(dx, dy)` document px, for a nested document painted in place (see
/// `ListBuilder::push_frame`); `None` for an item this does not move (clip paths, masks,
/// projective transforms, sticky and fixed groups), whose document is then painted in a
/// transform group instead.
fn translated_item(item: &DisplayItem, dx: f32, dy: f32) -> Option<DisplayItem> {
    use DisplayItem as D;
    let r = |r: Rect| Rect {
        x: r.x + dx,
        y: r.y + dy,
        ..r
    };
    let p = |p: Point| Point {
        x: p.x + dx,
        y: p.y + dy,
    };
    let mut out = item.clone();
    match &mut out {
        D::SolidRect { rect, .. }
        | D::Border { rect, .. }
        | D::RoundedRect { rect, .. }
        | D::RoundedBorder { rect, .. }
        | D::BoxShadow { rect, .. }
        | D::Bullet { rect, .. }
        | D::Decoration { rect, .. }
        | D::BorderImageUrl { rect, .. } => *rect = r(*rect),
        D::BorderImage { rect, shape, .. } => {
            *rect = r(*rect);
            *shape = (*shape).translated(dx, dy);
        }
        D::Gradient {
            rect,
            tile,
            shape,
            fixed: false,
            ..
        } => {
            *rect = r(*rect);
            *tile = r(*tile);
            *shape = (*shape).translated(dx, dy);
        }
        D::BackgroundImage {
            rect,
            tile,
            fixed: false,
            ..
        } => {
            *rect = r(*rect);
            *tile = r(*tile);
        }
        D::Image { rect, dest, .. } | D::ImageView { rect, dest, .. } => {
            *rect = r(*rect);
            *dest = r(*dest);
        }
        D::Text {
            origin, vertical, ..
        }
        | D::TextStroke {
            origin, vertical, ..
        } => {
            *origin = p(*origin);
            if let Some(v) = vertical {
                v.center += dx;
            }
        }
        D::TextShadow {
            origin,
            lines,
            vertical,
            ..
        } => {
            if let Some(v) = vertical {
                v.center += dx;
            }
            *origin = p(*origin);
            for l in lines.iter_mut() {
                *l = r(*l);
            }
        }
        D::PushLayer { bounds, .. }
        | D::PushFilter { bounds, .. }
        | D::PushBlend { bounds, .. }
        | D::PushBackgroundBlend { bounds, .. } => *bounds = r(*bounds),
        D::PushBackdropFilter { bounds, rect, .. } => {
            *bounds = r(*bounds);
            *rect = r(*rect);
        }
        D::PushTransform { bounds, matrix } => {
            // T(d) * M * T(-d): the same transform about the moved origin.
            let [a, b, c, d, e, f] = *matrix;
            *bounds = r(*bounds);
            *matrix = [
                a,
                b,
                c,
                d,
                e + dx - (a * dx + c * dy),
                f + dy - (b * dx + d * dy),
            ];
        }
        D::PushClip { rect } => *rect = r(*rect),
        D::PushScroll { scroll } => scroll.port = r(scroll.port),
        D::PopLayer
        | D::PopTransform
        | D::PopFilter
        | D::PopBackdropFilter
        | D::PopBlend
        | D::PopBackgroundBlend
        | D::PopScroll
        | D::PopClip => {}
        _ => return None,
    }
    Some(out)
}

/// Opens `c` (a rectangle clip and, for rounded corners, a clip-path group around it) and
/// queues the work that closes it, innermost first.
fn push_overflow_clip<'a>(out: &mut ListBuilder, stack: &mut Vec<Work<'a>>, c: &OverflowClip) {
    out.push_clip(c.rect);
    stack.push(Work::PopClip);
    if let Some(shape) = &c.shape {
        out.push_clip_path(shape.clone());
        stack.push(Work::PopClipPath);
    }
    if let Some(scroll) = c.node.and_then(|n| out.scrollers.get(&n)).copied() {
        out.push_scroll(ScrollLayer {
            port: c.rect,
            ..scroll
        });
        stack.push(Work::PopScroll);
    }
}

/// Half-width of the "unbounded" side of a one-axis overflow clip, in document px: far beyond any
/// laid-out content, yet small enough to stay exact and finite through f32 and device snapping.
const UNBOUNDED_CLIP: f32 = 1.0e7;

/// The overflow clip rectangle of `b` (CSS Overflow 3 §3.1): its padding box on each axis whose
/// `overflow-x` / `overflow-y` clips, effectively unbounded on the other. A non-finite padding
/// box stays non-finite, which culls everything as before.
fn overflow_clip_rect(b: &lode_layout::LayoutBox, d: &lode_layout::Dimensions) -> Rect {
    let base = match b.style.overflow_clip_box {
        lode_css::OverflowClipBox::BorderBox => d.border_box(),
        lode_css::OverflowClipBox::PaddingBox | lode_css::OverflowClipBox::TextField => {
            d.padding_box()
        }
        lode_css::OverflowClipBox::ContentBox => d.content,
    };
    let m = b.style.overflow_clip_margin;
    let x_clip = clips_at_clip_edge(b, b.style.overflow_x);
    let y_clip = clips_at_clip_edge(b, b.style.overflow_y);
    let mx = if x_clip { m } else { 0.0 };
    let my = if y_clip { m } else { 0.0 };
    // `overflow-clip-margin` only moves the edge of an axis that clips at the clip edge
    // (`overflow: clip`, or `visible` under paint containment); the other clipping axes keep
    // the padding edge.
    let pad = d.padding_box();
    let mut r = base;
    if !x_clip {
        r.x = pad.x;
        r.width = pad.width;
    } else {
        r.x -= mx;
        r.width += 2.0 * mx;
    }
    if !y_clip {
        r.y = pad.y;
        r.height = pad.height;
    } else {
        r.y -= my;
        r.height += 2.0 * my;
    }
    if b.style.overflow_clip_box == lode_css::OverflowClipBox::TextField {
        if b.style.writing_mode == lode_css::WritingMode::HorizontalTb {
            (r.x, r.width) = (d.content.x, d.content.width);
        } else {
            (r.y, r.height) = (d.content.y, d.content.height);
        }
    }
    let (clip_x, clip_y) = paint_clip_axes(&b.style);
    overflow_clip_rect_of(r, clip_x, clip_y)
}

fn overflow_clip_rect_of(padding_box: Rect, clip_x: bool, clip_y: bool) -> Rect {
    let mut r = padding_box;
    if !clip_x {
        r.x = -UNBOUNDED_CLIP;
        r.width = 2.0 * UNBOUNDED_CLIP;
    }
    if !clip_y {
        r.y = -UNBOUNDED_CLIP;
        r.height = 2.0 * UNBOUNDED_CLIP;
    }
    r
}

/// What [`paint_head`] paints of a box.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Phase {
    /// Everything: the box paints atomically.
    Full,
    /// The items of the box (shadows, background, border, replaced content), its overflow clip
    /// and no outline: the block background step.
    Block,
    /// Only its overflow clip and outline: the inline content step.
    Inline,
}

/// Queues the content that the box `b` paints atomically (see [`Work::Pseudo`]), in painting
/// order: the block backgrounds of its in-flow descendants, then `floats` (its own floats, found
/// by [`collect_entries`]), then its inline content.
fn push_flow<'a>(
    stack: &mut Vec<Work<'a>>,
    b: &'a lode_layout::LayoutBox,
    frame: Point,
    floats: Vec<Entry<'a>>,
    away: bool,
) {
    // Pushed in reverse of the painting order.
    push_content(stack, b, frame, Phase::Inline, away);
    stack.extend(floats.into_iter().rev().map(Work::Entry));
    push_content(stack, b, frame, Phase::Block, away);
}

/// Queues the content of `b` for one step of the order it paints in: for [`Phase::Block`] the
/// in-flow block-level children (their items, recursively); for [`Phase::Inline`] the list marker,
/// the lines (text, inline element fragments and atomic inline boxes) then the children's inline
/// content. Layered boxes and floats are left out: the stacking
/// context paints them in z-order or in the float step.
fn push_content<'a>(
    stack: &mut Vec<Work<'a>>,
    b: &'a lode_layout::LayoutBox,
    frame: Point,
    phase: Phase,
    away: bool,
) {
    // What `b` holds is relative to its own content-box origin.
    let own = lode_layout::content_origin(b, frame);
    // Pushed in reverse: children last, lines first (the block step has no lines).
    if !b.children.is_empty() {
        let items = is_item_container(b);
        stack.extend(b.children.iter().rev().filter_map(|c| {
            match (placement_in(b, items, c, false), phase) {
                (Placement::Flow, Phase::Block) => Some(Work::Block(c, own, away)),
                (Placement::Item, Phase::Inline) => Some(Work::Pseudo(c, own, None, away)),
                (Placement::Flow, _) => Some(Work::Inline(c, own, away)),
                _ => None,
            }
        }));
    }
    if phase == Phase::Block {
        return;
    }
    for line in b.lines.iter().rev() {
        // Outline rings of the line's inline elements paint after everything on the line.
        // (The empty checks here and below only save the calls for the common plain line.)
        if !line.inline_boxes.is_empty() {
            stack.extend(
                line.inline_boxes
                    .iter()
                    .rev()
                    .filter(|f| f.outline.is_some())
                    .map(|f| Work::InlineOutline(f, own)),
            );
        }
        let mut atomics = line.atomics.iter().rev().peekable();
        let shown = line.inline_boxes.iter().rev().filter(|b| !b.silent);
        let mut boxes = shown.peekable();
        let flow = |a: &'a lode_layout::AtomicInline| {
            (!is_layered(&a.layout)).then_some(Work::Pseudo(&a.layout, own, None, away))
        };
        for (i, f) in line.fragments.iter().enumerate().rev() {
            while let Some(a) = atomics.next_if(|a| a.before_fragment > i) {
                stack.extend(flow(a));
            }
            while let Some(b) = boxes.next_if(|b| b.before_fragment > i) {
                stack.push(Work::InlineBox(b, line, own));
            }
            stack.push(Work::Text(f, moved(line.rect, own), own));
        }
        for a in atomics {
            stack.extend(flow(a));
        }
        for b in boxes {
            stack.push(Work::InlineBox(b, line, own));
        }
    }
    if b.marker.is_some() {
        stack.push(Work::Marker(b, own));
    }
}

/// Emits the outer (`inset == false`) or inset `box-shadow` layers of `b`, last layer first
/// (the first layer is on top). Invisible, non-finite and empty layers are skipped.
fn push_shadows(
    out: &mut ListBuilder,
    b: &lode_layout::LayoutBox,
    rect: Rect,
    radii: CornerRadii,
    inset: bool,
) {
    let widths = b.dimensions.border;
    for sh in b.style.box_shadow.iter().rev().filter(|s| s.inset == inset) {
        let color = sh.color.unwrap_or(b.style.color);
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let offset = Point {
            x: finite(sh.offset_x),
            y: finite(sh.offset_y),
        };
        let blur = finite(sh.blur).clamp(0.0, MAX_SHADOW_BLUR);
        let spread = finite(sh.spread);
        if color.is_transparent() {
            continue;
        }
        out.push(
            DisplayItem::BoxShadow {
                rect,
                widths,
                radii,
                color,
                offset,
                blur,
                spread,
                inset,
            },
            Extent::of_rect(shadow_bounds(rect, offset, blur, spread, inset)),
        );
    }
}

/// The background colour and image layers of `b` (see [`paint_head`]). Kept out of
/// `paint_head` so its locals do not grow that frame.
#[inline(never)]
fn paint_backgrounds(
    out: &mut ListBuilder,
    b: &lode_layout::LayoutBox,
    frame: Point,
    canvas: Option<Rect>,
    images: &BackgroundImages,
    (dims, rect, radii): (&lode_layout::Dimensions, Rect, CornerRadii),
) {
    // Nothing to paint (the common case): a transparent colour, no gradient and no loaded
    // `url()` image. Every layer below would come out empty.
    if b.style.background_color.is_transparent()
        && b.style.background_image.is_empty()
        && !b
            .style
            .background_urls
            .iter()
            .flatten()
            .any(|url| images.contains_key(url))
    {
        return;
    }
    let boxes = BackgroundBoxes::of(dims, rect, radii);
    // A layer with `background-blend-mode` other than `normal` that paints an image blends
    // with the background colour and the layers below it inside an isolated group, so the
    // element's backdrop (the content behind it, or the canvas colour on the root box) never
    // takes part. `copy` starts that surface with the canvas colour behind the root box.
    let blended = b.style.background_layers.iter().enumerate().any(|(i, l)| {
        l.blend_mode != lode_css::BlendMode::Normal
            && (l.has_image
                || b.style
                    .background_urls
                    .get(i)
                    .and_then(Option::as_ref)
                    .is_some_and(|url| images.contains_key(url)))
    });
    if blended {
        // The root box's colour is painted behind its box by the canvas background (the
        // display list background): start the group with those pixels (the canvas colour)
        // when the root has one, and transparent when it has only image layers.
        let copy = canvas.is_some() && !b.style.background_color.is_transparent();
        out.push_background_blend(copy);
    }
    // A `local` layer of a scroll container is painted in the scrollable area, not under
    // the border (CSS Backgrounds 3 §3.10): its painting area is cut to the padding box.
    let scroller = lode_layout::is_container(b);
    let area_of = |layer_clip: lode_css::BackgroundBox, a: lode_css::BackgroundAttachment| {
        if scroller
            && a == lode_css::BackgroundAttachment::Local
            && layer_clip == lode_css::BackgroundBox::BorderBox
        {
            lode_css::BackgroundBox::PaddingBox
        } else {
            layer_clip
        }
    };
    // The colour is clipped to the last layer's `background-clip`, and follows its
    // attachment.
    let color_clip = b
        .style
        .background_layers
        .last()
        .map_or(b.style.background_color_clip, |l| {
            area_of(b.style.background_color_clip, l.attachment)
        });
    // `background-clip: text` of a layer: the glyphs of the box's text and its
    // descendants' (found only when a layer needs them). The root box's backgrounds are the
    // canvas', where `text` is the border box.
    let text_layers = canvas.is_none()
        && (color_clip == lode_css::BackgroundBox::Text
            || b.style
                .background_layers
                .iter()
                .any(|l| l.clip == lode_css::BackgroundBox::Text));
    let runs = if text_layers {
        text_runs(b, frame)
    } else {
        Vec::new()
    };
    // The painting area of a text clip is the text, wherever it overflows the box: the border
    // box grown to the text (square corners).
    let text_box = clip_path::runs_bounds(&runs);
    let area = |which: lode_css::BackgroundBox| {
        let (r, radii) = boxes.get(which);
        match (which, text_box) {
            (lode_css::BackgroundBox::Text, Some(t)) if canvas.is_none() => {
                let (x0, y0) = (r.x.min(t.x), r.y.min(t.y));
                let (x1, y1) = (
                    (r.x + r.width).max(t.x + t.width),
                    (r.y + r.height).max(t.y + t.height),
                );
                (
                    Rect {
                        x: x0,
                        y: y0,
                        width: x1 - x0,
                        height: y1 - y0,
                    },
                    CornerRadii::ZERO,
                )
            }
            _ => (r, radii),
        }
    };
    let (crect, cradii) = area(color_clip);
    // When the root box has image layers, its colour is the canvas background (already
    // painted behind its items); do not paint it again inside the root box.
    let root_image = canvas.is_some() && lode_css::paints_background_image(&b.style);
    if !root_image
        && !b.style.background_color.is_transparent()
        && crect.width > 0.0
        && crect.height > 0.0
    {
        let color = b.style.background_color;
        let text = color_clip == lode_css::BackgroundBox::Text && canvas.is_none();
        if !text || open_text_clip(out, &runs) {
            out.push(
                if cradii.is_zero() {
                    DisplayItem::SolidRect { rect: crect, color }
                } else {
                    DisplayItem::RoundedRect {
                        rect: crect,
                        color,
                        radii: cradii,
                    }
                },
                Extent::of_rect(crect),
            );
            if text {
                out.pop_group();
            }
        }
    }
    // Image layers (gradients and `url()` images) paint over the colour, the last layer
    // lowest. A `url()` whose image is not loaded paints nothing.
    let zoom = sane_zoom(b.style.effective_zoom);
    let mut gradients = b.style.background_image.iter();
    let mut layers = Vec::with_capacity(b.style.background_layers.len());
    for (i, layer) in b.style.background_layers.iter().enumerate() {
        if layer.has_image {
            layers.extend(gradients.next().map(|g| (layer, Some(g), None)));
        } else if let Some(url) = b.style.background_urls.get(i).and_then(Option::as_ref) {
            layers.push((layer, None, images.get(url)));
        }
    }
    // The canvas fills the viewport at every offset, so its fixed layers are fixed groups, which
    // a compositor scrolls the page over.
    let pins = canvas.is_some() && out.no_fixed == 0 && out.open.is_empty();
    let mut pinned = false;
    for (layer, gradient, image) in layers.into_iter().rev() {
        let pin = pins && layer.attachment == lode_css::BackgroundAttachment::Fixed;
        if pin != pinned {
            if pin {
                out.push_fixed();
            } else {
                out.pop_group();
            }
            pinned = pin;
        }
        let (clip, clip_radii) = match canvas {
            Some(c) => (canvas_clip(c, layer.clip, dims), CornerRadii::ZERO),
            None => area(area_of(layer.clip, layer.attachment)),
        };
        let (mut origin, _) = boxes.get(layer.origin);
        let mut fixed = false;
        match layer.attachment {
            lode_css::BackgroundAttachment::Scroll => {}
            // The positioning area is the viewport (the initial containing block), whatever
            // `background-origin` says; the rasterizer follows the page scroll. Inside a
            // transformed or filtered ancestor the layer behaves like `scroll`.
            lode_css::BackgroundAttachment::Fixed => {
                if out.no_fixed == 0 {
                    origin = out.viewport;
                    fixed = !pin;
                }
            }
            // The scrollable overflow area of a scroll container, which moved with the
            // content; any other box behaves like `scroll`.
            lode_css::BackgroundAttachment::Local => {
                let offset = b
                    .node
                    .and_then(|n| out.scrolled.get(&n))
                    .copied()
                    .unwrap_or((0.0, 0.0));
                if let Some(area) = lode_layout::scrollable_area(b, frame, offset) {
                    origin = local_origin(layer.origin, area, dims);
                }
            }
        }
        let item = match (gradient, image) {
            (Some(g), _) => gradient_layer_item(g, layer, origin, clip, clip_radii, fixed),
            (None, Some(img)) => {
                image_layer_item(img, layer, origin, clip, clip_radii, fixed, zoom)
            }
            (None, None) => None,
        };
        if let Some(item) = item {
            let blend = layer.blend_mode != lode_css::BlendMode::Normal;
            if blend {
                out.push_blend(layer.blend_mode);
            }
            let text = layer.clip == lode_css::BackgroundBox::Text && canvas.is_none();
            if !text || open_text_clip(out, &runs) {
                out.push(item, Extent::of_rect(clip));
                if text {
                    out.pop_group();
                }
            }
            if blend {
                out.pop_group();
            }
        }
    }
    if pinned {
        out.pop_group();
    }
    if blended {
        out.pop_group();
    }
}

/// Most glyphs one `background-clip: text` box collects; further text is not part of the clip.
const MAX_TEXT_CLIP_GLYPHS: usize = 1 << 16;
/// Most boxes one `background-clip: text` box visits when it looks for its text.
const MAX_TEXT_CLIP_BOXES: usize = 1 << 14;

/// The text of `b` and of all its descendants as glyph runs in document px (`frame` is the
/// content-box origin of `b`'s parent): the area `background-clip: text` paints in. Text of
/// `visibility: hidden` boxes and fully transparent (`opacity: 0`) inline text is left out; text
/// decorations, emphasis marks and shadows are not part of the area, and neither are the effects of
/// transforms of descendants (their text stays where it was laid out).
fn text_runs(b: &lode_layout::LayoutBox, frame: Point) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let (mut glyphs, mut boxes) = (0usize, 0usize);
    let mut stack = vec![(b, frame)];
    while let Some((b, frame)) = stack.pop() {
        boxes += 1;
        if boxes > MAX_TEXT_CLIP_BOXES {
            break;
        }
        let own = lode_layout::content_origin(b, frame);
        // Pushed in reverse so that the runs come out in tree order.
        stack.extend(b.children.iter().rev().map(|c| (c, own)));
        for line in b.lines.iter().rev() {
            stack.extend(line.atomics.iter().rev().map(|a| (&a.layout, own)));
        }
        for f in b.lines.iter().flat_map(|l| &l.fragments) {
            if !f.visible || f.glyphs.is_empty() || sane_opacity(f.opacity) <= 0.0 {
                continue;
            }
            if glyphs + f.glyphs.len() > MAX_TEXT_CLIP_GLYPHS {
                return runs;
            }
            glyphs += f.glyphs.len();
            runs.push(TextRun {
                origin: Point {
                    x: own.x + f.origin.x,
                    y: own.y + f.origin.y,
                },
                font_size: f.font_size,
                glyphs: f.glyphs.clone(),
                skew: f.skew,
            });
        }
    }
    runs
}

/// Opens a group that is cut to the glyphs `runs` (the caller closes it with `pop_group`).
/// `false` (nothing opened) when there is no text: the layer paints nowhere.
fn open_text_clip(out: &mut ListBuilder, runs: &[TextRun]) -> bool {
    if runs.is_empty() {
        return false;
    }
    out.push_clip_path(ClipShape::Text {
        runs: runs.to_vec(),
    });
    true
}

/// The border, padding and content boxes of a box with the rounded corners each has
/// (CSS Backgrounds 3 §5.2: the inner radii are the outer ones minus the border and padding).
struct BackgroundBoxes {
    border: (Rect, CornerRadii),
    padding: (Rect, CornerRadii),
    content: (Rect, CornerRadii),
}

impl BackgroundBoxes {
    fn of(d: &lode_layout::Dimensions, rect: Rect, radii: CornerRadii) -> BackgroundBoxes {
        let (padding, content) = (d.padding_box(), d.content);
        let inner = |r: Rect, widths: EdgeSizes| {
            if radii.is_zero() {
                CornerRadii::ZERO
            } else {
                radii.inset(widths).scaled_to_fit(r.width, r.height)
            }
        };
        let both = EdgeSizes {
            top: d.border.top + d.padding.top,
            right: d.border.right + d.padding.right,
            bottom: d.border.bottom + d.padding.bottom,
            left: d.border.left + d.padding.left,
        };
        BackgroundBoxes {
            border: (rect, radii),
            padding: (padding, inner(padding, d.border)),
            content: (content, inner(content, both)),
        }
    }

    fn get(&self, which: lode_css::BackgroundBox) -> (Rect, CornerRadii) {
        match which {
            lode_css::BackgroundBox::PaddingBox => self.padding,
            lode_css::BackgroundBox::ContentBox => self.content,
            // The text clip is cut out of the border box.
            lode_css::BackgroundBox::BorderBox | lode_css::BackgroundBox::Text => self.border,
        }
    }
}

/// The painting clip of a background image layer promoted to the canvas (CSS Backgrounds 3
/// §2.11.2): the root's border box extends over the whole canvas, so `border-box` (and `text`,
/// which the canvas treats as `border-box`) is the canvas and `padding-box` / `content-box`
/// are the canvas inset by the root's border, or border and padding. The canvas colour is not
/// clipped by this: it fills the whole frame as the display list's background.
fn canvas_clip(canvas: Rect, which: lode_css::BackgroundBox, d: &lode_layout::Dimensions) -> Rect {
    let inset = match which {
        lode_css::BackgroundBox::BorderBox | lode_css::BackgroundBox::Text => {
            return canvas;
        }
        lode_css::BackgroundBox::PaddingBox => d.border,
        lode_css::BackgroundBox::ContentBox => EdgeSizes {
            top: d.border.top + d.padding.top,
            right: d.border.right + d.padding.right,
            bottom: d.border.bottom + d.padding.bottom,
            left: d.border.left + d.padding.left,
        },
    };
    canvas.expanded_by(EdgeSizes {
        top: -inset.top,
        right: -inset.right,
        bottom: -inset.bottom,
        left: -inset.left,
    })
}

/// The positioning area of a `background-attachment: local` layer: the scrollable overflow
/// area `area` (which is the padding box extended to the content) for `background-origin:
/// padding-box`, grown by the border for `border-box` and shrunk by the padding for
/// `content-box`, so that the origin box keeps its relation to the padding box.
fn local_origin(origin: lode_css::BackgroundBox, area: Rect, d: &lode_layout::Dimensions) -> Rect {
    let neg = |e: EdgeSizes| EdgeSizes {
        top: -e.top,
        right: -e.right,
        bottom: -e.bottom,
        left: -e.left,
    };
    match origin {
        // `text` is not an origin; the parser never produces it there.
        lode_css::BackgroundBox::PaddingBox | lode_css::BackgroundBox::Text => area,
        lode_css::BackgroundBox::BorderBox => area.expanded_by(d.border),
        lode_css::BackgroundBox::ContentBox => area.expanded_by(neg(d.padding)),
    }
}

/// The [`DisplayItem::Gradient`] of a replaced box showing a gradient image (`content:
/// linear-gradient(...)`, CSS Generated Content 3 §2, CSS Images 3 §3): the gradient fills its
/// content box `rect` (rounded by `radii`). A gradient has no intrinsic dimensions or ratio, so
/// `object-fit` and `object-position` leave it filling the box. `None` when the box has no
/// area.
fn replaced_gradient_item(
    g: &lode_css::Gradient,
    rect: Rect,
    radii: CornerRadii,
) -> Option<DisplayItem> {
    if !(rect.width > 0.0 && rect.height > 0.0) {
        return None;
    }
    let r = gradient::resolve(g, rect.width, rect.height)?;
    Some(DisplayItem::Gradient {
        rect,
        tile: rect,
        tiling: Tiling {
            step_x: rect.width,
            step_y: rect.height,
            repeat_x: false,
            repeat_y: false,
        },
        radii,
        shape: r.shape.translated(rect.x, rect.y),
        repeat: r.repeat,
        stops: r.stops,
        fixed: false,
    })
}

/// A gradient layer painted in `clip` (rounded by `radii`), placed in the positioning area
/// `origin` per the layer's size, position and repeat. `None` when the image or an area has
/// no size.
fn gradient_layer_item(
    g: &lode_css::Gradient,
    layer: &lode_css::BackgroundLayerStyle,
    origin: Rect,
    clip: Rect,
    radii: CornerRadii,
    fixed: bool,
) -> Option<DisplayItem> {
    if !(clip.width > 0.0 && clip.height > 0.0) {
        return None;
    }
    let p = background::place(layer.size.clone(), layer.position, layer.repeat, origin)?;
    let r = gradient::resolve(g, p.tile.width, p.tile.height)?;
    Some(DisplayItem::Gradient {
        rect: clip,
        tile: p.tile,
        tiling: p.tiling,
        radii,
        shape: r.shape.translated(p.tile.x, p.tile.y),
        repeat: r.repeat,
        stops: r.stops,
        fixed,
    })
}

/// Where the image of a list marker is painted: its natural size, with the bottom edge and the edge
/// beside the content of its place, on whole pixels.
#[inline(never)]
fn marker_image(
    place: &lode_layout::MarkerImage,
    image: &lode_image::DecodedImage,
    at: Point,
) -> Rect {
    let r = moved(place.rect, at);
    let (width, height) =
        image
            .natural_size()
            .scaled(1.0 / place.density)
            .concrete(None, None, (r.width, r.height));
    let x = if place.rtl {
        r.x
    } else {
        r.x + r.width - width
    };
    Rect {
        x: x.round(),
        y: (r.y + r.height - height).round(),
        width,
        height,
    }
}

/// The effective zoom of a box for image intrinsic sizes: finite and in `0..=MAX_ZOOM`, else 1.
fn sane_zoom(z: f32) -> f32 {
    if z.is_finite() && z >= 0.0 {
        z.min(lode_css::MAX_ZOOM)
    } else {
        1.0
    }
}

/// A `url()` image layer painted in `clip` (rounded by `radii`), placed in the positioning area
/// `origin` per the layer's size (using the image's intrinsic size and ratio), position and
/// repeat. `None` when the image or an area has no size.
fn image_layer_item(
    image: &std::sync::Arc<lode_image::DecodedImage>,
    layer: &lode_css::BackgroundLayerStyle,
    origin: Rect,
    clip: Rect,
    radii: CornerRadii,
    fixed: bool,
    zoom: f32,
) -> Option<DisplayItem> {
    if !(clip.width > 0.0 && clip.height > 0.0) {
        return None;
    }
    let density = if layer.image_density.is_finite() && layer.image_density > 0.0 {
        layer.image_density
    } else {
        1.0
    };
    let intrinsic = image.natural_size().scaled(zoom / density);
    let p = background::place_image(
        layer.size.clone(),
        layer.position,
        layer.repeat,
        origin,
        intrinsic,
    )?;
    Some(DisplayItem::BackgroundImage {
        rect: clip,
        tile: p.tile,
        tiling: p.tiling,
        radii,
        image: std::sync::Arc::clone(image),
        fixed,
    })
}

/// The paint layers of `b`'s mask and the union of their painting areas (`None` when a layer
/// has `no-clip`, so the mask is not bounded by a box). The outer `None` is a mask that paints
/// nowhere: the box is not visible.
#[allow(clippy::type_complexity)]
fn mask_layers(
    b: &lode_layout::LayoutBox,
    d: &lode_layout::Dimensions,
    images: &BackgroundImages,
) -> Option<(Option<Rect>, Vec<MaskLayer>)> {
    let rect = d.border_box();
    let radii = CornerRadii::resolve_shaped(
        &b.style.border_radius,
        &b.style.corner_shape,
        rect.width,
        rect.height,
    );
    let boxes = BackgroundBoxes::of(d, rect, radii);
    let zoom = sane_zoom(b.style.effective_zoom);
    let mut area: Option<Extent> = None;
    let mut unbounded = false;
    let mut any = false;
    // Unions the painting area of one layer with the ones before it; `false` when the
    // clipping box has no area (the layer paints nowhere).
    let mut bound = |clip: Option<Rect>| -> bool {
        match clip.and_then(Extent::of_rect) {
            Some(e) => {
                area = Some(area.map_or(e, |a| a.union(e)));
                true
            }
            None if clip.is_none() => {
                unbounded = true;
                true
            }
            None => false,
        }
    };
    let mut layers: Vec<MaskLayer> = b
        .style
        .mask
        .iter()
        .map(|l| {
            let (origin, _) = boxes.get(l.origin);
            let (clip, clip_radii) = match l.clip {
                Some(c) => {
                    let (r, ra) = boxes.get(c);
                    (Some(r), ra)
                }
                None => (None, CornerRadii::ZERO),
            };
            let visible_box = !clip.is_some_and(|c| !(c.width > 0.0 && c.height > 0.0));
            let gradient = l.image.as_ref().and_then(|g| {
                if !visible_box {
                    return None;
                }
                let p = background::place(l.size.clone(), l.position, l.repeat, origin)?;
                let r = gradient::resolve(g, p.tile.width, p.tile.height)?;
                if !bound(clip) {
                    return None;
                }
                any = true;
                Some(MaskGradient {
                    rect: clip,
                    radii: clip_radii,
                    tile: p.tile,
                    tiling: p.tiling,
                    shape: r.shape.translated(p.tile.x, p.tile.y),
                    repeat: r.repeat,
                    stops: r.stops,
                })
            });
            // A `url()` layer exists even before its image has arrived (or when it failed): it
            // then paints as a transparent black layer, it does not leave the box unmasked.
            let image = if gradient.is_none() && visible_box {
                // An unsupported set is a failed mask, not a missing mask.
                if l.source_set.is_some() && l.url.is_none() && bound(clip) {
                    any = true;
                }
                l.url.as_ref().and_then(|url| {
                    if !bound(clip) {
                        return None;
                    }
                    any = true;
                    let img = images.get(url)?;
                    let intrinsic = img
                        .natural_size()
                        .scaled(zoom / l.source_set.as_ref().map_or(1., |s| s.density()));
                    let p = background::place_image(
                        l.size.clone(),
                        l.position,
                        l.repeat,
                        origin,
                        intrinsic,
                    )?;
                    Some(MaskImage {
                        rect: clip,
                        radii: clip_radii,
                        tile: p.tile,
                        tiling: p.tiling,
                        image: std::sync::Arc::clone(img),
                    })
                })
            } else {
                None
            };
            MaskLayer {
                luminance: l.mode == lode_css::MaskMode::Luminance,
                composite: l.composite,
                gradient,
                image,
                border: None,
            }
        })
        .collect();
    // `mask-border`: one layer at the bottom, drawn with the border-image nine-slice code.
    let mb = &b.style.mask_border;
    if mb.source.is_some() || mb.source_url.is_some() {
        let bi = lode_css::BorderImage {
            source_set: None,
            source: None,
            source_url: None,
            slice: mb.slice,
            fill: mb.fill,
            width: mb.width.clone(),
            outset: mb.outset,
            repeat: mb.repeat,
        };
        let mut layer: Option<MaskBorderLayer> = None;
        if let Some(g) = &mb.source {
            if let Some(geo) = border_image::geometry(&bi, rect, d.border)
                && let Some((shape, repeat, stops)) = border_image::resolve_source(g, &geo)
                && bound(Some(geo.area))
            {
                any = true;
                layer = Some(MaskBorderLayer {
                    rect: geo.area,
                    slice: geo.slice,
                    widths: geo.widths,
                    fill: geo.fill,
                    repeat: geo.repeat,
                    gradient: Some((shape, repeat, stops)),
                    image: None,
                });
            }
        } else if let Some(url) = &mb.source_url {
            let img = images.get(url);
            if let Some(img) = img {
                if let Some(geo) = border_image::geometry_with_image(
                    &bi,
                    rect,
                    d.border,
                    img.natural_size()
                        .scaled(zoom / mb.source_set.as_ref().map_or(1., |s| s.density())),
                ) && bound(Some(geo.area))
                {
                    any = true;
                    layer = Some(MaskBorderLayer {
                        rect: geo.area,
                        slice: geo.slice,
                        widths: geo.widths,
                        fill: geo.fill,
                        repeat: geo.repeat,
                        gradient: None,
                        image: Some((std::sync::Arc::clone(img), geo.image)),
                    });
                }
            } else if bound(Some(rect)) {
                // A missing or not-yet-loaded image is a transparent black layer.
                any = true;
                layer = Some(MaskBorderLayer {
                    rect,
                    slice: [0.0; 4],
                    widths: [0.0; 4],
                    fill: false,
                    repeat: [lode_css::BorderImageRepeat::Stretch; 2],
                    gradient: None,
                    image: None,
                });
            }
        }
        if let Some(border) = layer {
            layers.push(MaskLayer {
                luminance: mb.mode == lode_css::MaskBorderMode::Luminance,
                composite: lode_css::MaskComposite::Add,
                gradient: None,
                image: None,
                border: Some(border),
            });
        }
    }
    if !any {
        return None;
    }
    Some((
        if unbounded {
            None
        } else {
            area.map(Extent::rect)
        },
        layers,
    ))
}

/// The [`DisplayItem::BorderImage`] (gradient) or [`DisplayItem::BorderImageUrl`] (loaded
/// `url()` image) of a box with border box `rect`, when its `border-image-source` has a size.
/// A `url()` whose image has not loaded (or failed) gives `None`, so the border styles paint
/// as for `border-image-source: none`. It ignores `border-radius`.
fn border_image_item(
    b: &lode_layout::LayoutBox,
    rect: Rect,
    images: &BackgroundImages,
) -> Option<DisplayItem> {
    let style = &b.style.border_image;
    if let Some(url) = &style.source_url {
        let image = images.get(url)?;
        let z = sane_zoom(b.style.effective_zoom);
        let g = border_image::geometry_with_image(
            style,
            rect,
            b.dimensions.border,
            image
                .natural_size()
                .scaled(z / style.source_set.as_ref().map_or(1., |s| s.density())),
        )?;
        return Some(DisplayItem::BorderImageUrl {
            rect: g.area,
            slice: g.slice,
            widths: g.widths,
            fill: g.fill,
            repeat: g.repeat,
            image: std::sync::Arc::clone(image),
            natural: g.image,
        });
    }
    let source = style.source.as_ref()?;
    let g = border_image::geometry(style, rect, b.dimensions.border)?;
    let (shape, gradient_repeat, stops) = border_image::resolve_source(source, &g)?;
    Some(DisplayItem::BorderImage {
        rect: g.area,
        slice: g.slice,
        widths: g.widths,
        fill: g.fill,
        repeat: g.repeat,
        shape,
        gradient_repeat,
        stops,
    })
}

/// A default (`repeat`, `auto`, `0% 0%`) layer of `g`: `rect` is the painting area and `tile`
/// the positioning area.
#[cfg(test)]
fn gradient_item(
    g: &lode_css::Gradient,
    rect: Rect,
    tile: Rect,
    radii: CornerRadii,
) -> Option<DisplayItem> {
    gradient_layer_item(g, &default_layer(), tile, rect, radii, false)
}

#[cfg(test)]
fn default_layer() -> lode_css::BackgroundLayerStyle {
    use lode_css::{BackgroundRepeatStyle::Repeat, BackgroundSizeDim::Auto};
    lode_css::BackgroundLayerStyle {
        has_image: true,
        image_density: 1.0,
        size: lode_css::BackgroundSize::Dims(Auto, Auto),
        position: lode_css::GradientPoint {
            x_percent: 0.0,
            x_px: 0.0,
            y_percent: 0.0,
            y_px: 0.0,
        },
        repeat: lode_css::BackgroundRepeat {
            x: Repeat,
            y: Repeat,
        },
        origin: lode_css::BackgroundBox::PaddingBox,
        clip: lode_css::BackgroundBox::BorderBox,
        attachment: lode_css::BackgroundAttachment::Scroll,
        blend_mode: lode_css::BlendMode::Normal,
    }
}

/// The outline of a box with border box `rect`; see [`outline_ring`].
fn outline_item(style: &lode_css::ComputedStyle, rect: Rect) -> Option<DisplayItem> {
    let (w, s, c) = style.used_outline()?;
    outline_ring(
        w,
        style.outline_offset,
        s,
        c,
        &style.border_radius,
        &style.corner_shape,
        rect,
    )
}

/// The outline ring of a (fragment's) border box `rect`: a [`DisplayItem::Border`] on the
/// border box inflated by `outline-offset + outline-width`, so `outline-offset` is the gap
/// between the border edge and the outline's inner edge (negative values draw inside the border
/// box). With `border-radius` it is a [`DisplayItem::RoundedBorder`] whose curve is the border
/// edge's grown by the same amount (CSS UI 4 §4.1): a rounded corner's radii become
/// `radius + offset + width` (clamped at 0 for a negative offset), a square corner stays
/// square. `outline-style: auto` is the UA focus ring: `lode_css::FOCUS_RING_WIDTH` px wide in
/// `lode_css::FOCUS_RING_COLOR`, following the same rounded curve, whatever `w` and `color`
/// say (CSS UI 4 §4.5 leaves the `auto` style to the user agent). `None` when nothing is
/// visible.
fn outline_ring(
    w: f32,
    off: f32,
    style: BorderStyle,
    color: Color,
    border_radius: &BorderRadius,
    corner_shape: &CornerShapes,
    rect: Rect,
) -> Option<DisplayItem> {
    let (w, style, color) = if style == BorderStyle::Auto {
        (
            lode_css::FOCUS_RING_WIDTH,
            BorderStyle::Solid,
            lode_css::FOCUS_RING_COLOR,
        )
    } else {
        (w, style, color)
    };
    if style == BorderStyle::None
        || w.is_nan()
        || w <= 0.0
        || !w.is_finite()
        || !off.is_finite()
        || color.is_transparent()
    {
        return None;
    }
    let grow = off + w;
    let outer = Rect {
        x: rect.x - grow,
        y: rect.y - grow,
        width: rect.width + 2.0 * grow,
        height: rect.height + 2.0 * grow,
    };
    if !(outer.width > 0.0 && outer.height > 0.0) {
        return None;
    }
    let widths = EdgeSizes {
        top: w,
        right: w,
        bottom: w,
        left: w,
    };
    let base = CornerRadii::resolve_shaped(border_radius, corner_shape, rect.width, rect.height);
    let grown = |r: Radius| {
        if r.x > 0.0 && r.y > 0.0 {
            Radius {
                x: (r.x + grow).max(0.0),
                y: (r.y + grow).max(0.0),
                shape: r.shape,
            }
        } else {
            Radius::default()
        }
    };
    let radii = CornerRadii {
        top_left: grown(base.top_left),
        top_right: grown(base.top_right),
        bottom_right: grown(base.bottom_right),
        bottom_left: grown(base.bottom_left),
    }
    .scaled_to_fit(outer.width, outer.height);
    Some(if radii.is_zero() {
        DisplayItem::Border {
            rect: outer,
            widths,
            colors: Edges::all(color),
            styles: Edges::all(style),
        }
    } else {
        DisplayItem::RoundedBorder {
            rect: outer,
            widths,
            colors: Edges::all(color),
            styles: Edges::all(style),
            radii,
        }
    })
}

/// The outline ring around one line fragment of an inline element (at most
/// [`MAX_INLINE_OUTLINES`] per display list).
fn push_inline_outline(out: &mut ListBuilder, f: &lode_layout::InlineBoxFragment, at: Point) {
    let opacity = sane_opacity(f.opacity);
    let Some(o) = &f.outline else { return };
    let frect = moved(f.rect, at);
    if !f.visible
        || opacity <= 0.0
        || !(frect.width > 0.0 && frect.height > 0.0)
        || out.inline_outlines >= MAX_INLINE_OUTLINES
    {
        return;
    }
    let color = fade(o.color, opacity);
    if let Some(item) = outline_ring(
        o.width,
        o.offset,
        o.style,
        color,
        &o.radius,
        &o.corner_shape,
        frect,
    ) {
        out.inline_outlines += 1;
        push_outline_item(out, item);
    }
}

fn push_outline_item(out: &mut ListBuilder, item: DisplayItem) {
    let extent = match &item {
        DisplayItem::Border { rect, .. } | DisplayItem::RoundedBorder { rect, .. } => {
            Extent::of_rect(*rect)
        }
        _ => None,
    };
    out.push(item, extent);
}

/// Maximum resolved stops across inline gradient layers in a display list. A
/// single long inline can wrap onto thousands of lines sharing the same style.
pub const MAX_INLINE_GRADIENT_STOPS: usize = 65_536;

/// Paints a fragment of an inline element that has an [`lode_layout::InlineLook`] as a box of its
/// own. One of several fragments shows its part of the box that all of them make on one line.
#[inline(never)]
fn push_inline_look(
    out: &mut ListBuilder,
    f: &lode_layout::InlineBoxFragment,
    look: &lode_layout::InlineLook,
    (line, at): (&lode_layout::LineBox, Point),
    images: &BackgroundImages,
) {
    let style = &look.style;
    let part = moved(f.rect, at);
    let (rect, border) = match look.slice {
        Some((left, width)) => (
            Rect {
                x: part.x - left,
                width,
                ..part
            },
            EdgeSizes {
                top: style.border_width.top,
                right: style.border_width.right,
                bottom: style.border_width.bottom,
                left: style.border_width.left,
            },
        ),
        None => (part, f.border),
    };
    let p = look.padding;
    let content = Rect {
        x: rect.x + border.left + p.left,
        y: rect.y + border.top + p.top,
        width: (rect.width - border.left - border.right - p.left - p.right).max(0.0),
        height: (rect.height - border.top - border.bottom - p.top - p.bottom).max(0.0),
    };
    let dims = lode_layout::Dimensions {
        content,
        padding: p,
        border,
        ..Default::default()
    };
    let text = style.background_color_clip == lode_css::BackgroundBox::Text
        || style
            .background_layers
            .iter()
            .any(|l| l.clip == lode_css::BackgroundBox::Text);
    // The element's text on this line, for `background-clip: text`.
    let mut lines = Vec::new();
    if text {
        let within = |t: &&lode_layout::TextFragment| {
            let x = t.origin.x + t.width / 2.0;
            x >= f.rect.x && x <= f.rect.x + f.rect.width
        };
        lines.push(lode_layout::LineBox {
            fragments: line.fragments.iter().filter(within).cloned().collect(),
            atomics: Vec::new(),
            inline_boxes: Vec::new(),
            ..*line
        });
    }
    let b = lode_layout::LayoutBox {
        kind: lode_layout::BoxKind::InlineBlock,
        node: None,
        order: Default::default(),
        style: style.clone(),
        dimensions: dims,
        children: Default::default(),
        lines: lines.into(),
        marker: None,
        replaced: None,
        tracks: None,
    };
    // What places the text of `b` where the line has it.
    let frame = Point {
        x: at.x - content.x,
        y: at.y - content.y,
    };
    let clip = style
        .clip_path
        .as_deref()
        .map(|c| clip_path::resolve(c, &style.border_radius, &style.corner_shape, &dims));
    if clip.as_ref().is_some_and(|s| s.bounds().is_none()) {
        return;
    }
    let mask = if style.mask.is_empty() {
        None
    } else {
        match mask_layers(&b, &dims, images) {
            Some(m) => Some(m),
            None => return,
        }
    };
    let mut groups = 0;
    let opacity = sane_opacity(f.opacity);
    if opacity < 1.0 {
        out.push_layer(opacity);
        groups += 1;
    }
    if let Some(shape) = clip {
        out.push_clip_path(shape);
        groups += 1;
    }
    if let Some((area, layers)) = mask {
        out.push_mask(area, layers);
        groups += 1;
    }
    let shadows = !style.box_shadow.is_empty();
    if shadows {
        let radii = if look.slice.is_some() {
            CornerRadii::ZERO
        } else {
            CornerRadii::resolve_shaped(
                &style.border_radius,
                &style.corner_shape,
                part.width,
                part.height,
            )
        };
        push_shadows(out, &b, part, radii, false);
    }
    if look.slice.is_some() {
        out.push_clip(part);
    }
    let radii = CornerRadii::resolve_shaped(
        &style.border_radius,
        &style.corner_shape,
        rect.width,
        rect.height,
    );
    if style.background_image.is_empty() || out.inline_stops > 0 {
        let first = out.items.len();
        paint_backgrounds(out, &b, frame, None, images, (&dims, rect, radii));
        let stops = out.items[first..].iter().map(|i| match i {
            DisplayItem::Gradient { stops, .. } => stops.len(),
            _ => 0,
        });
        out.inline_stops = out.inline_stops.saturating_sub(stops.sum());
    }
    if shadows {
        push_shadows(out, &b, rect, radii, true);
    }
    // A `border-image` replaces the border styles' painting, as on a block box. Its gradient
    // stops share the inline stop budget so a long inline cannot multiply them without bound.
    let mut border_image_capped = false;
    let border_image = if style.border_image.source.is_some() && out.inline_stops == 0 {
        border_image_capped = true;
        None
    } else if rect.width > 0.0 && rect.height > 0.0 {
        let item = border_image_item(&b, rect, images);
        if let Some(DisplayItem::BorderImage { stops, .. }) = &item {
            out.inline_stops = out.inline_stops.saturating_sub(stops.len());
        }
        item
    } else {
        None
    };
    let edges = [border.top, border.right, border.bottom, border.left];
    let st = f.border_style;
    if border_image.is_none()
        && !border_image_capped
        && [st.top, st.right, st.bottom, st.left]
            .iter()
            .zip(edges)
            .any(|(s, w)| w > 0.0 && s.paints())
    {
        shade::push_border(out, rect, border, f.border_color, st, radii);
    }
    if look.slice.is_some() {
        out.pop_clip();
    }
    if let Some(item) = border_image {
        // With `box-decoration-break: slice` the pieces are cut at the fragment's break edges
        // only: the outer edges keep the outset, and the top and bottom are never cut.
        let clip = look.slice.and_then(|(left, all)| {
            let area = match &item {
                DisplayItem::BorderImage { rect, .. }
                | DisplayItem::BorderImageUrl { rect, .. } => *rect,
                _ => return None,
            };
            let eps = 0.01;
            let x0 = if left <= eps {
                area.x.min(part.x)
            } else {
                part.x
            };
            let right = part.x + part.width;
            let x1 = if left + part.width >= all - eps {
                (area.x + area.width).max(right)
            } else {
                right
            };
            let y0 = area.y.min(part.y);
            let y1 = (area.y + area.height).max(part.y + part.height);
            (x1 > x0 && y1 > y0).then_some(Rect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            })
        });
        if let Some(clip) = clip {
            out.push_clip(clip);
        }
        let extent = match &item {
            DisplayItem::BorderImage { rect, .. } | DisplayItem::BorderImageUrl { rect, .. } => {
                Extent::of_rect(*rect)
            }
            _ => None,
        };
        out.push(item, extent);
        if clip.is_some() {
            out.pop_clip();
        }
    }
    for _ in 0..groups {
        out.pop_group();
    }
}

fn push_inline_box(
    out: &mut ListBuilder,
    f: &lode_layout::InlineBoxFragment,
    (line, at): (&lode_layout::LineBox, Point),
    images: &BackgroundImages,
) {
    let opacity = sane_opacity(f.opacity);
    let rect = moved(f.rect, at);
    if !f.visible || !(rect.width > 0.0 && rect.height > 0.0) {
        return;
    }
    if f.hittable {
        out.inline_hit(rect, f.node, f.opacity);
    }
    if opacity <= 0.0 {
        return;
    }
    if let Some(look) = &f.look {
        push_inline_look(out, f, look, (line, at), images);
        return;
    }
    let background = fade(f.background_color, opacity);
    if !background.is_transparent() {
        out.push(
            DisplayItem::SolidRect {
                rect,
                color: background,
            },
            Extent::of_rect(rect),
        );
    }
    let w = f.border;
    let styles = f.border_style;
    let solid = |wd: f32, st: BorderStyle| wd > 0.0 && st.paints();
    if solid(w.top, styles.top)
        || solid(w.right, styles.right)
        || solid(w.bottom, styles.bottom)
        || solid(w.left, styles.left)
    {
        let c = f.border_color;
        let colors = fade_edges(c, opacity);
        shade::push_border(out, rect, w, colors, styles, CornerRadii::ZERO);
    }
}

/// At most this many rectangles are emitted for one dotted, dashed or wavy decoration line;
/// a longer line gets proportionally longer dots, dashes and wave steps instead.
pub const MAX_DECORATION_SEGMENTS: usize = 512;

/// The rectangles that draw one decoration line of stroke thickness `t` over `x..x + width`
/// with its top edge at `y`, for `style`. Solid is one rectangle; double two (`second` apart);
/// dotted square dots (period `2t`); dashed dashes of `3t` with `t` gaps; wavy one column per
/// step of `t`, moved up and down in a triangle wave of period four steps and peak `2 * h`
/// where `h` is `t / 2` (at least 1 px), so a wavy line covers rows `y ..= y + 2h + t`.
/// Never more than [`MAX_DECORATION_SEGMENTS`] rectangles.
fn decoration_strokes(
    x: f32,
    width: f32,
    y: f32,
    (t, second): (f32, f32),
    style: lode_css::TextDecorationStyle,
) -> Vec<Rect> {
    use lode_css::TextDecorationStyle as S;
    let rect = |x0: f32, w: f32, y0: f32| Rect {
        x: x0,
        y: y0,
        width: w,
        height: t,
    };
    let end = x + width;
    // Factor by which a repeating `period` is stretched so the line has at most
    // MAX_DECORATION_SEGMENTS of them.
    let scale = |period: f32| {
        let n = (width / period).ceil();
        if n > MAX_DECORATION_SEGMENTS as f32 {
            n / MAX_DECORATION_SEGMENTS as f32
        } else {
            1.0
        }
    };
    match style {
        S::Solid => vec![rect(x, width, y)],
        S::Double => vec![rect(x, width, y), rect(x, width, y + second)],
        S::Dotted | S::Dashed => {
            let (piece, period) = if style == S::Dotted {
                (t, 2.0 * t)
            } else {
                (3.0 * t, 4.0 * t)
            };
            let k = scale(period);
            let (piece, period) = (piece * k, period * k);
            let mut out = Vec::new();
            let mut sx = x;
            while sx < end && out.len() < MAX_DECORATION_SEGMENTS {
                out.push(rect(sx, piece.min(end - sx), y));
                sx += period;
            }
            out
        }
        S::Wavy => {
            let step = t * scale(t);
            let h = (t / 2.0).round().max(1.0);
            let mut out = Vec::new();
            let mut sx = x;
            let mut i = 0usize;
            while sx < end && out.len() < MAX_DECORATION_SEGMENTS {
                let phase = [0.0, 1.0, 2.0, 1.0][i % 4];
                out.push(rect(sx, step.min(end - sx), y + phase * h));
                sx += step;
                i += 1;
            }
            out
        }
    }
}

/// The rectangles that draw one vertical decoration line of width `t`, running from `y` to
/// `y + length` with its left edge at `x`, for `style`: the column-wise counterpart of
/// [`decoration_strokes`] (solid one rectangle, double two `second` apart, dotted/dashed/wavy along
/// the line, at most [`MAX_DECORATION_SEGMENTS`] rectangles).
fn decoration_strokes_vertical(
    x: f32,
    y: f32,
    length: f32,
    (t, second): (f32, f32),
    style: lode_css::TextDecorationStyle,
) -> Vec<Rect> {
    use lode_css::TextDecorationStyle as S;
    let rect = |y0: f32, h: f32, x0: f32| Rect {
        x: x0,
        y: y0,
        width: t,
        height: h,
    };
    let end = y + length;
    let scale = |period: f32| {
        let n = (length / period).ceil();
        if n > MAX_DECORATION_SEGMENTS as f32 {
            n / MAX_DECORATION_SEGMENTS as f32
        } else {
            1.0
        }
    };
    match style {
        S::Solid => vec![rect(y, length, x)],
        S::Double => vec![rect(y, length, x), rect(y, length, x + second)],
        S::Dotted | S::Dashed => {
            let (piece, period) = if style == S::Dotted {
                (t, 2.0 * t)
            } else {
                (3.0 * t, 4.0 * t)
            };
            let k = scale(period);
            let (piece, period) = (piece * k, period * k);
            let mut out = Vec::new();
            let mut sy = y;
            while sy < end && out.len() < MAX_DECORATION_SEGMENTS {
                out.push(rect(sy, piece.min(end - sy), x));
                sy += period;
            }
            out
        }
        S::Wavy => {
            let step = t * scale(t);
            let h = (t / 2.0).round().max(1.0);
            let mut out = Vec::new();
            let mut sy = y;
            let mut i = 0usize;
            while sy < end && out.len() < MAX_DECORATION_SEGMENTS {
                let phase = [0.0, 1.0, 2.0, 1.0][i % 4];
                out.push(rect(sy, step.min(end - sy), x + phase * h));
                sy += step;
                i += 1;
            }
            out
        }
    }
}

/// A fragment with a selected span (see [`lode_layout::TextSelection`]): the highlight fills the
/// span's interval over the line's height, behind everything the fragment paints; with a
/// highlight text colour, the glyphs inside the interval are painted with it and the rest of the
/// fragment keeps its own (each part is the whole fragment clipped to its side of the interval).
/// Draws the find-in-page highlights of `f` behind its glyphs (and behind the selection).
/// Draws the highlight of a selected (`LIST_BOX_HIGHLIGHT`) or hovered (`LIST_BOX_HOVER`)
/// option row of a list box behind the row (the full line box, faded by the fragment's
/// opacity).
fn push_list_highlight(
    out: &mut ListBuilder,
    f: &lode_layout::TextFragment,
    line: Rect,
    color: lode_css::Color,
) {
    let opacity = sane_opacity(f.opacity);
    if opacity <= 0.0 || line.width <= 0.0 || line.height <= 0.0 {
        return;
    }
    let background = fade(color, opacity);
    if background.is_transparent() {
        return;
    }
    let rect = Rect {
        x: line.x,
        y: line.y,
        width: line.width,
        height: line.height,
    };
    out.push(
        DisplayItem::SolidRect {
            rect,
            color: background,
        },
        Extent::of_rect(rect),
    );
}

fn push_find_highlights(
    out: &mut ListBuilder,
    f: &lode_layout::TextFragment,
    line: Rect,
    at: Point,
) {
    let opacity = sane_opacity(f.opacity);
    let width = if f.width.is_finite() {
        f.width.max(0.0)
    } else {
        0.0
    };
    if opacity <= 0.0 || line.height <= 0.0 {
        return;
    }
    for m in &f.find {
        let start = if m.start.is_finite() {
            m.start.clamp(0.0, width)
        } else {
            0.0
        };
        let end = if m.end.is_finite() {
            m.end.clamp(start, width)
        } else {
            start
        };
        let background = fade(m.background, opacity);
        if end > start && !background.is_transparent() {
            let rect = Rect {
                x: at.x + f.origin.x + start,
                y: line.y,
                width: end - start,
                height: line.height,
            };
            out.push(
                DisplayItem::SolidRect {
                    rect,
                    color: background,
                },
                Extent::of_rect(rect),
            );
        }
    }
}

mod highlight;

fn push_selected_fragment(
    out: &mut ListBuilder,
    f: &lode_layout::TextFragment,
    sel: &lode_layout::TextSelection,
    line: Rect,
    at: Point,
) {
    let opacity = sane_opacity(f.opacity);
    let width = if f.width.is_finite() {
        f.width.max(0.0)
    } else {
        0.0
    };
    let start = if sel.start.is_finite() {
        sel.start.clamp(0.0, width)
    } else {
        0.0
    };
    let end = if sel.end.is_finite() {
        sel.end.clamp(start, width)
    } else {
        start
    };
    if opacity <= 0.0 || end <= start {
        push_fragment(out, f, at);
        return;
    }
    let left = at.x + f.origin.x;
    let (x0, x1) = (left + start, left + end);
    let highlight = Rect {
        x: x0,
        y: line.y,
        width: x1 - x0,
        height: line.height,
    };
    let background = fade(sel.background, opacity);
    if !background.is_transparent() && highlight.height > 0.0 {
        out.push(
            DisplayItem::SolidRect {
                rect: highlight,
                color: background,
            },
            Extent::of_rect(highlight),
        );
    }
    if sel.color.is_none() && sel.shadows.is_none() {
        push_fragment(out, f, at);
        return;
    }
    let mut selected = f.clone();
    selected.color = sel.color.unwrap_or(f.color);
    if let Some(shadows) = &sel.shadows {
        selected.shadows = shadows.to_vec();
    }
    if start <= 0.0 && end >= width {
        push_fragment(out, &selected, at);
        return;
    }
    // Glyphs, shadows and marks can reach far from the line box; strips this tall do not cut them.
    const REACH: f32 = 100_000.0;
    let strip = |left: f32, right: f32| Rect {
        x: left,
        y: line.y - REACH,
        width: right - left,
        height: line.height + 2.0 * REACH,
    };
    let parts = [
        (strip(left - REACH, x0), f),
        (strip(x0, x1), &selected),
        (strip(x1, left + width + REACH), f),
    ];
    for (clip, frag) in parts {
        if clip.width > 0.0 {
            out.push_clip(clip);
            push_fragment(out, frag, at);
            out.pop_clip();
        }
    }
}

fn push_fragment(out: &mut ListBuilder, f: &lode_layout::TextFragment, at: Point) {
    let opacity = sane_opacity(f.opacity);
    if !f.visible || f.glyphs.is_empty() || opacity <= 0.0 {
        return;
    }
    // The pen start in document px (`f.origin` is relative to `at`).
    let origin = Point {
        x: at.x + f.origin.x,
        y: at.y + f.origin.y,
    };
    let vertical = f.vertical.is_some();
    let decoration = |out: &mut ListBuilder, d: &lode_layout::DecorationLine| {
        let color = fade(d.color, opacity);
        let positive = |v: f32| v.is_finite() && v > 0.0;
        if color.is_transparent() || !positive(f.width) || !positive(d.thickness) {
            return;
        }
        let rects = if vertical {
            // A vertical column: `d.y` is the physical x of the line's left edge (relative to
            // `at`), `d.x` the start along the line from the fragment's origin, `d.width` the
            // length and `d.thickness` the width.
            decoration_strokes_vertical(
                at.x + d.y,
                origin.y + d.x,
                d.width,
                (d.thickness, d.second),
                d.style,
            )
        } else {
            decoration_strokes(
                origin.x + d.x,
                d.width,
                at.y + d.y,
                (d.thickness, d.second),
                d.style,
            )
        };
        for rect in rects {
            out.push(
                DisplayItem::Decoration {
                    kind: d.kind,
                    rect,
                    color,
                },
                Extent::of_rect(rect),
            );
        }
    };
    let stroke_width = if f.stroke_width.is_finite() {
        f.stroke_width.clamp(0.0, lode_css::MAX_TEXT_STROKE_WIDTH)
    } else {
        0.0
    };
    let stroke_color = fade(f.stroke_color, opacity);
    if !f.shadows.is_empty() {
        let shadow_stroke = if stroke_color.is_transparent() {
            0.
        } else {
            stroke_width
        };
        let lines: Vec<Rect> = f
            .decorations
            .iter()
            .map(|d| {
                if vertical {
                    Rect {
                        x: at.x + d.y,
                        y: origin.y + d.x,
                        width: d.thickness,
                        height: d.width,
                    }
                } else {
                    Rect {
                        x: origin.x + d.x,
                        y: at.y + d.y,
                        width: d.width,
                        height: d.thickness,
                    }
                }
            })
            .filter(|r| r.width > 0.0 && r.height > 0.0)
            .collect();
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        // Share the mark glyphs across the shadow layers, like the text run.
        let marks = f
            .emphasis
            .as_ref()
            .filter(|m| !m.glyphs.is_empty())
            .map(|m| {
                (
                    Point {
                        x: at.x + m.origin.x,
                        y: at.y + m.origin.y,
                    },
                    m.font,
                    m.font_size,
                    std::sync::Arc::<[lode_text::ShapedGlyph]>::from(m.glyphs.as_slice()),
                )
            });
        // The first shadow is on top, so the last one is painted first.
        for sh in f.shadows.iter().rev() {
            let color = fade(sh.color.unwrap_or(f.color), opacity);
            if color.is_transparent() {
                continue;
            }
            let offset = Point {
                x: finite(sh.offset_x),
                y: finite(sh.offset_y),
            };
            let blur = finite(sh.blur).clamp(0.0, MAX_SHADOW_BLUR);
            if let Some((at, font, size, glyphs)) = &marks {
                let column = vertical.then(|| lode_layout::VerticalText {
                    upright: vec![true; glyphs.len()].into(),
                    center: at.x,
                    combined: None,
                    combined_cell: (0.0, 0.0),
                });
                let b = shadow_run_bounds(
                    *at,
                    *size,
                    glyphs,
                    &[],
                    offset,
                    blur,
                    0.0,
                    column.as_ref(),
                    0.,
                );
                out.push(
                    DisplayItem::TextShadow {
                        vertical: column,
                        stroke_width: 0.,
                        origin: *at,
                        font: *font,
                        font_size: *size,
                        glyphs: glyphs.clone(),
                        lines: Vec::new(),
                        color,
                        offset,
                        blur,
                        skew: 0.0,
                    },
                    Extent::of_rect(b),
                );
            }
            let b = shadow_run_bounds(
                origin,
                f.font_size,
                &f.glyphs,
                &lines,
                offset,
                blur,
                f.skew,
                f.vertical.as_ref(),
                shadow_stroke,
            );
            out.push(
                DisplayItem::TextShadow {
                    vertical: f.vertical.clone(),
                    stroke_width: shadow_stroke,
                    origin,
                    font: f.font,
                    font_size: f.font_size,
                    glyphs: f.glyphs.clone(),
                    lines: lines.clone(),
                    color,
                    offset,
                    blur,
                    skew: f.skew,
                },
                Extent::of_rect(b),
            );
        }
    }
    for d in f
        .decorations
        .iter()
        .filter(|d| d.kind != DecorationKind::LineThrough)
    {
        decoration(out, d);
    }
    // Generous: glyphs overshoot their advance box a little and rise up to about an em.
    let extent = || {
        let advance: f32 = f.glyphs.iter().map(|g| g.x_advance).sum();
        let size = f.font_size;
        let lean = skew_reach(f.skew, size);
        match &f.vertical {
            Some(v) => Extent::of(
                origin.x.min(v.center) - 2.0 * size - lean,
                origin.y - 1.5 * size,
                origin.x.max(v.center) + 2.0 * size + lean,
                origin.y + advance + 1.5 * size,
            ),
            None => Extent::of(
                origin.x - 0.5 * size - lean,
                origin.y - 1.5 * size,
                origin.x + advance + 0.5 * size + lean,
                origin.y + 0.75 * size,
            ),
        }
    };
    // `-webkit-text-stroke`: the glyph outlines stroked around the fill. `paint-order` puts the
    // stroke under the fill when `stroke` comes before `fill` (`paint-order: stroke`), over it
    // otherwise (the initial `normal`). Zero width or a transparent colour emits nothing.
    let stroke =
        (stroke_width > 0.0 && !stroke_color.is_transparent()).then(|| DisplayItem::TextStroke {
            origin,
            font_size: f.font_size,
            color: stroke_color,
            width: stroke_width,
            glyphs: f.glyphs.clone(),
            skew: f.skew,
            vertical: f.vertical.clone(),
        });
    let stroke_extent = || {
        let advance: f32 = f.glyphs.iter().map(|g| g.x_advance).sum();
        let size = f.font_size;
        let lean = skew_reach(f.skew, size);
        // A miter join can reach miter_limit (4) half-widths past a corner.
        let pad = 2.0 * stroke_width;
        match &f.vertical {
            Some(v) => Extent::of(
                origin.x.min(v.center) - 2.0 * size - lean - pad,
                origin.y - 1.5 * size - pad,
                origin.x.max(v.center) + 2.0 * size + lean + pad,
                origin.y + advance + 1.5 * size + pad,
            ),
            None => Extent::of(
                origin.x - 0.5 * size - lean - pad,
                origin.y - 1.5 * size - pad,
                origin.x + advance + 0.5 * size + lean + pad,
                origin.y + 0.75 * size + pad,
            ),
        }
    };
    let stroke_first = f.paint_order.stroke_before_fill();
    if stroke_first && let Some(item) = stroke.clone() {
        out.push_lazy(item, stroke_extent);
    }
    out.push_lazy(
        DisplayItem::Text {
            origin,
            font: f.font,
            font_size: f.font_size,
            color: fade(f.color, opacity),
            glyphs: f.glyphs.clone(),
            font_palette: f.font_palette.clone(),
            skew: f.skew,
            vertical: f.vertical.clone(),
        },
        extent,
    );
    if !stroke_first && let Some(item) = stroke {
        out.push_lazy(item, stroke_extent);
    }
    // `text-emphasis` marks: one more text item (no skew). In a vertical column the
    // marks are upright glyphs advancing down the column beside the characters.
    if let Some(m) = &f.emphasis {
        let color = fade(m.color, opacity);
        let m_origin = Point {
            x: at.x + m.origin.x,
            y: at.y + m.origin.y,
        };
        if !color.is_transparent() && !m.glyphs.is_empty() {
            let glyphs: std::sync::Arc<[lode_text::ShapedGlyph]> = m.glyphs.as_slice().into();
            let (vertical_text, extent) = if vertical {
                let advance: f32 = m.glyphs.iter().map(|g| g.x_advance).sum();
                (
                    Some(lode_layout::VerticalText {
                        upright: vec![true; m.glyphs.len()].into(),
                        center: m_origin.x,
                        combined: None,
                        combined_cell: (0.0, 0.0),
                    }),
                    Extent::of(
                        m_origin.x - 2.0 * m.font_size,
                        m_origin.y - 1.5 * m.font_size,
                        m_origin.x + 2.0 * m.font_size,
                        m_origin.y + advance + 1.5 * m.font_size,
                    ),
                )
            } else {
                let advance: f32 = m.glyphs.iter().map(|g| g.x_advance).sum();
                (
                    None,
                    Extent::of(
                        m_origin.x - 0.5 * m.font_size,
                        m_origin.y - 1.5 * m.font_size,
                        m_origin.x + advance + 0.5 * m.font_size,
                        m_origin.y + 0.75 * m.font_size,
                    ),
                )
            };
            out.push_lazy(
                DisplayItem::Text {
                    origin: m_origin,
                    font: m.font,
                    font_size: m.font_size,
                    color,
                    glyphs,
                    font_palette: f.font_palette.clone(),
                    skew: 0.0,
                    vertical: vertical_text,
                },
                || extent,
            );
        }
    }
    for d in f
        .decorations
        .iter()
        .filter(|d| d.kind == DecorationKind::LineThrough)
    {
        decoration(out, d);
    }
}

/// Largest image dimension (device px) `rasterize` will allocate.
const MAX_DIMENSION: u32 = 16384;

fn paint_for(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.r, c.g, c.b, c.a);
    p.anti_alias = true;
    p
}

fn polygon(pts: &[(f32, f32)]) -> Option<Path> {
    if pts.len() < 3 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for p in &pts[1..] {
        pb.line_to(p.0, p.1);
    }
    pb.close();
    pb.finish()
}

/// Quarter-ellipse control point distance (4/3 * (sqrt(2) - 1)).
const KAPPA: f32 = 0.552_284_8;

/// Most line segments used to approximate one shaped (non-round) corner.
const MAX_CORNER_SEGMENTS: usize = 64;

/// Distance (px) below which a subdivided corner chord is close enough to the curve.
const CORNER_TOLERANCE: f32 = 0.05;

/// The superellipse parameter K is clamped to this magnitude for geometry: `2^K` and
/// `2^(1 - K)` stay finite and the corner is indistinguishable from `square` / `notch` well
/// before ±30. `square` and `notch` are drawn directly.
const MAX_SUPERELLIPSE_K: f32 = 30.0;

/// A point on the superellipse corner of parameter `k` in normalized corner coordinates
/// `(a, b)`: `a` is the fraction of the horizontal radius from the corner's vertical edge and
/// `b` of the vertical radius from its horizontal edge. `t` in `0..=pi/2` runs from `(0, 1)`
/// on the vertical edge to `(1, 0)` on the horizontal edge. The curve is
/// `|1 - a|^n + |1 - b|^n = 1` with `n = 2^k` (CSS Borders 4 §3.7), so `1 - a = cos(t)^(2/n)`
/// and `1 - b = sin(t)^(2/n)`.
fn superellipse_point(k: f32, t: f32) -> (f32, f32) {
    let e = 2.0f32.powf(1.0 - k);
    let (sin, cos) = t.sin_cos();
    let p = cos.max(0.0).powf(e);
    let q = sin.max(0.0).powf(e);
    (1.0 - p, 1.0 - q)
}

/// Distance from `p` to the segment `a..b`.
fn point_segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return ((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).sqrt();
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - qx).powi(2) + (p.1 - qy).powi(2)).sqrt()
}

/// Subdivides the corner curve `pt` in `s` until the midpoint is within `tol` px of the chord,
/// emitting its polyline to `pb` (which must already be at `pt(0)`). At most
/// [`MAX_CORNER_SEGMENTS`] line segments are emitted and the stack holds at most that many
/// items, so any parameter or radius stays bounded; the recursion depth is capped at 12.
fn emit_corner_curve(pb: &mut PathBuilder, pt: &dyn Fn(f32) -> (f32, f32), tol: f32) {
    type Pending = (f32, (f32, f32), f32, (f32, f32), u32);
    let mut stack: Vec<Pending> = Vec::with_capacity(MAX_CORNER_SEGMENTS + 1);
    stack.push((0.0, pt(0.0), 1.0, pt(1.0), 12));
    let mut segments = 0usize;
    while let Some((s0, p0, s1, p1, depth)) = stack.pop() {
        let sm = 0.5 * (s0 + s1);
        let pm = pt(sm);
        let can_split = depth > 0
            && segments + stack.len() + 1 < MAX_CORNER_SEGMENTS
            && point_segment_distance(pm, p0, p1) > tol;
        if can_split {
            stack.push((sm, pm, s1, p1, depth - 1));
            stack.push((s0, p0, sm, pm, depth - 1));
        } else {
            segments += 1;
            pb.line_to(p1.0, p1.1);
        }
    }
}

/// Appends one corner of a rounded rectangle to `pb`, which must be at the corner's start
/// tangent. `(cx, cy)` is the outer corner vertex and `(sx, sy)` point from it into the box
/// (`sx = +1` for left corners, `-1` for right; `sy = +1` for top, `-1` for bottom).
/// `from_vertical` follows the clockwise path direction: from the tangent on the vertical edge
/// to the one on the horizontal edge (`top_left`, `bottom_right`) or the reverse.
#[allow(clippy::too_many_arguments)]
fn push_corner(
    pb: &mut PathBuilder,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    sx: f32,
    sy: f32,
    from_vertical: bool,
    shape: CornerShape,
) {
    let rx = if rx.is_finite() && rx > 0.0 { rx } else { 0.0 };
    let ry = if ry.is_finite() && ry > 0.0 { ry } else { 0.0 };
    let end = if from_vertical {
        (cx + sx * rx, cy)
    } else {
        (cx, cy + sy * ry)
    };
    if rx <= 0.0 || ry <= 0.0 {
        pb.line_to(end.0, end.1);
        return;
    }
    match shape {
        CornerShape::Square => {
            pb.line_to(cx, cy);
            pb.line_to(end.0, end.1);
        }
        CornerShape::Notch => {
            pb.line_to(cx + sx * rx, cy + sy * ry);
            pb.line_to(end.0, end.1);
        }
        CornerShape::Superellipse(k) => {
            if k == 1.0 {
                // The initial `round` shape stays the exact four-cubic ellipse.
                let kk = 1.0 - KAPPA;
                let c1 = if from_vertical {
                    (cx, cy + sy * ry * kk)
                } else {
                    (cx + sx * rx * kk, cy)
                };
                let c2 = if from_vertical {
                    (cx + sx * rx * kk, cy)
                } else {
                    (cx, cy + sy * ry * kk)
                };
                pb.cubic_to(c1.0, c1.1, c2.0, c2.1, end.0, end.1);
            } else if k == 0.0 {
                pb.line_to(end.0, end.1);
            } else {
                let k = if k.is_nan() {
                    0.0
                } else {
                    k.clamp(-MAX_SUPERELLIPSE_K, MAX_SUPERELLIPSE_K)
                };
                let map = |s: f32| {
                    let t = if from_vertical {
                        s * std::f32::consts::FRAC_PI_2
                    } else {
                        (1.0 - s) * std::f32::consts::FRAC_PI_2
                    };
                    let (a, b) = superellipse_point(k, t);
                    (cx + sx * a * rx, cy + sy * b * ry)
                };
                emit_corner_curve(pb, &map, CORNER_TOLERANCE);
            }
        }
    }
}

/// Appends a closed rounded-rectangle subpath with each corner's shape (CSS Borders 4 §3.7).
/// Radii must already fit the rectangle.
fn push_rounded_rect(pb: &mut PathBuilder, x0: f32, y0: f32, x1: f32, y1: f32, r: &CornerRadii) {
    let tl = r.top_left;
    let tr = r.top_right;
    let br = r.bottom_right;
    let bl = r.bottom_left;
    pb.move_to(x0 + tl.x, y0);
    pb.line_to(x1 - tr.x, y0);
    push_corner(pb, x1, y0, tr.x, tr.y, -1.0, 1.0, false, tr.shape);
    pb.line_to(x1, y1 - br.y);
    push_corner(pb, x1, y1, br.x, br.y, -1.0, -1.0, true, br.shape);
    pb.line_to(x0 + bl.x, y1);
    push_corner(pb, x0, y1, bl.x, bl.y, 1.0, -1.0, false, bl.shape);
    pb.line_to(x0, y0 + tl.y);
    push_corner(pb, x0, y0, tl.x, tl.y, 1.0, 1.0, true, tl.shape);
    pb.close();
}

fn rounded_rect_path(rect: Rect, r: &CornerRadii) -> Option<Path> {
    let mut pb = PathBuilder::new();
    push_rounded_rect(
        &mut pb,
        rect.x,
        rect.y,
        rect.x + rect.width,
        rect.y + rect.height,
        &r.scaled_to_fit(rect.width, rect.height),
    );
    pb.finish()
}

/// How far (px) a sheared glyph's ink can move sideways: glyphs rise up to the 1.5 em the
/// extents allow above the baseline. 0 for upright text and for a non-finite `skew`.
fn skew_reach(skew: f32, size: f32) -> f32 {
    if skew.is_finite() {
        (skew.abs() * 1.5 * size).min(1e9)
    } else {
        0.0
    }
}

fn glyph_path(
    fonts: &lode_text::FontContext,
    font: FontId,
    glyph: u16,
    size: f32,
    skew: f32,
) -> Option<Path> {
    let mut outline = fonts.glyph_outline(font, glyph, size)?;
    if skew != 0.0 && !fonts.is_slanted(font) {
        outline = outline.skewed(skew);
    }
    let mut pb = PathBuilder::new();
    for cmd in &outline.commands {
        match *cmd {
            PathCmd::MoveTo(x, y) => pb.move_to(x, y),
            PathCmd::LineTo(x, y) => pb.line_to(x, y),
            PathCmd::QuadTo(a, b, x, y) => pb.quad_to(a, b, x, y),
            PathCmd::CurveTo(a, b, c, d, x, y) => pb.cubic_to(a, b, c, d, x, y),
            PathCmd::Close => pb.close(),
        }
    }
    pb.finish()
}

/// Sutherland-Hodgman clipping of a polygon to the rectangle `[x0, y0, x1, y1]`.
fn clip_polygon(pts: &[(f32, f32)], c: [f32; 4]) -> Vec<(f32, f32)> {
    // One pass per side; the distance is >= 0 on the inside of that side.
    type Dist = fn(&(f32, f32), &[f32; 4]) -> f32;
    let sides: [Dist; 4] = [
        |p, c| p.0 - c[0],
        |p, c| c[2] - p.0,
        |p, c| p.1 - c[1],
        |p, c| c[3] - p.1,
    ];
    let mut cur = pts.to_vec();
    for dist in sides {
        let input = std::mem::take(&mut cur);
        for (i, a) in input.iter().enumerate() {
            let b = &input[(i + 1) % input.len()];
            let (da, db) = (dist(a, &c), dist(b, &c));
            if da >= 0.0 {
                cur.push(*a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                cur.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
            }
        }
        if cur.is_empty() {
            break;
        }
    }
    cur
}

/// The device rectangle `(x0, y0, x1, y1)` a border of `rect` can touch (its bounding box
/// grown by 2px for antialiasing and stroke overhang), cut to a `width` x `height` pixmap;
/// `None` when it misses the pixmap, is not axis-aligned or not finite.
fn border_work_rect(
    width: u32,
    height: u32,
    ts: Transform,
    rect: Rect,
) -> Option<(i32, i32, i32, i32)> {
    if ts.kx != 0.0 || ts.ky != 0.0 {
        return None;
    }
    let ax = rect.x * ts.sx + ts.tx;
    let bx = (rect.x + rect.width) * ts.sx + ts.tx;
    let ay = rect.y * ts.sy + ts.ty;
    let by = (rect.y + rect.height) * ts.sy + ts.ty;
    if ![ax, bx, ay, by].iter().all(|v| v.is_finite()) {
        return None;
    }
    let cut = |v: f32, max: u32| (v.clamp(0.0, max as f32)) as i32;
    let (x0, x1) = (
        cut(ax.min(bx).floor() - 2.0, width),
        cut(ax.max(bx).ceil() + 2.0, width),
    );
    let (y0, y1) = (
        cut(ay.min(by).floor() - 2.0, height),
        cut(ay.max(by).ceil() + 2.0, height),
    );
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

/// Draws a border; with `clip` (`[x0, y0, x1, y1]` in the target's device px) only the part
/// inside it is painted. Rounded borders ignore `clip` (the caller clips those through a
/// scratch pixmap). Dashed, dotted and double borders follow the rounded path (see
/// `rounded_side_pattern`).
#[allow(clippy::too_many_arguments)]
fn draw_border(
    pm: &mut Pixmap,
    ts: Transform,
    rect: Rect,
    w: EdgeSizes,
    colors: Edges<Color>,
    styles: Edges<BorderStyle>,
    radii: &CornerRadii,
    clip: Option<[f32; 4]>,
) {
    // NaN or infinite geometry would reach tiny-skia's scan converter, which can panic on it.
    if ![rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|v| v.is_finite())
    {
        return;
    }
    // A rounded border works on a copy of just the pixels it can touch, so the coverage masks
    // below cost the box's area, not the pixmap's.
    if !radii.is_zero()
        && let Some((x0, y0, x1, y1)) = border_work_rect(pm.width(), pm.height(), ts, rect)
        && (x1 - x0 < pm.width() as i32 || y1 - y0 < pm.height() as i32)
        && let Some(r) = tiny_skia::IntRect::from_ltrb(x0, y0, x1, y1)
        && let Some(mut part) = pm.clone_rect(r)
    {
        let shifted = ts.post_translate(-x0 as f32, -y0 as f32);
        draw_border(&mut part, shifted, rect, w, colors, styles, radii, None);
        pm.draw_pixmap(
            x0,
            y0,
            part.as_ref(),
            &tiny_skia::PixmapPaint {
                blend_mode: tiny_skia::BlendMode::Source,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
        return;
    }
    let (ox0, oy0, ox1, oy1) = (rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
    // Inner (padding) box; clamped so over-wide borders never invert it.
    let ix0 = (ox0 + w.left).min(ox1);
    let ix1 = (ox1 - w.right).max(ix0);
    let iy0 = (oy0 + w.top).min(oy1);
    let iy1 = (oy1 - w.bottom).max(iy0);
    let sides = [
        (
            w.top,
            colors.top,
            styles.top,
            [(ox0, oy0), (ox1, oy0), (ix1, iy0), (ix0, iy0)],
        ),
        (
            w.right,
            colors.right,
            styles.right,
            [(ox1, oy0), (ox1, oy1), (ix1, iy1), (ix1, iy0)],
        ),
        (
            w.bottom,
            colors.bottom,
            styles.bottom,
            [(ox1, oy1), (ox0, oy1), (ix0, iy1), (ix1, iy1)],
        ),
        (
            w.left,
            colors.left,
            styles.left,
            [(ox0, oy1), (ox0, oy0), (ix0, iy0), (ix0, iy1)],
        ),
    ];
    let drawn = |width: f32, color: Color, style: BorderStyle| {
        width > 0.0 && style.paints() && !color.is_transparent()
    };
    // The ring between the outer rounded edge and the inner one (outer radii minus the border
    // widths), filled even-odd.
    let ring = (!radii.is_zero())
        .then(|| {
            let outer = radii.scaled_to_fit(ox1 - ox0, oy1 - oy0);
            let inner = outer.inset(w).scaled_to_fit(ix1 - ix0, iy1 - iy0);
            let mut pb = PathBuilder::new();
            push_rounded_rect(&mut pb, ox0, oy0, ox1, oy1, &outer);
            push_rounded_rect(&mut pb, ix0, iy0, ix1, iy1, &inner);
            pb.finish()
        })
        .flatten();
    if let Some(ring) = ring {
        let patterned = |st: BorderStyle| {
            matches!(
                st,
                BorderStyle::Dashed | BorderStyle::Dotted | BorderStyle::Double
            )
        };
        let first = sides
            .iter()
            .find(|(wd, c, st, _)| drawn(*wd, *c, *st))
            .map(|s| s.1);
        let Some(first) = first else { return };
        let uniform = sides
            .iter()
            .all(|(wd, c, st, _)| !drawn(*wd, *c, *st) || (*c == first && !patterned(*st)));
        if uniform {
            pm.fill_path(&ring, &paint_for(first), FillRule::EvenOdd, ts, None);
            return;
        }
        let geom = RoundedGeometry {
            outer: (ox0, oy0, ox1, oy1),
            radii: radii.scaled_to_fit(ox1 - ox0, oy1 - oy0),
            widths: w,
        };
        // Four equal patterned sides: one pattern runs round the whole border, so dashes and
        // dots flow through the corners without a cut.
        let (w0, c0, s0, _) = sides[0];
        let all_same = patterned(s0)
            && sides
                .iter()
                .all(|(wd, c, st, _)| *wd == w0 && *c == c0 && *st == s0)
            && drawn(w0, c0, s0);
        if all_same {
            if let Some(pattern) = rounded_side_pattern(s0, w0, &geom) {
                if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
                    mask.fill_path(&ring, FillRule::EvenOdd, true, ts);
                    pattern.paint(pm, &paint_for(c0), ts, Some(&mask));
                    return;
                }
            } else {
                // Too many segments (or a double border under 3px): solid.
                pm.fill_path(&ring, &paint_for(c0), FillRule::EvenOdd, ts, None);
                return;
            }
        }
        // Mixed colours or styles: each side's mitred trapezoid, clipped to the ring through a
        // mask. A patterned side runs its pattern along the whole border and keeps only the
        // part inside its own trapezoid, so sides meet on the corner diagonal.
        if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
            mask.fill_path(&ring, FillRule::EvenOdd, true, ts);
            for (width, color, style, pts) in sides {
                if !drawn(width, color, style) {
                    continue;
                }
                let Some(path) = polygon(&pts) else { continue };
                let pattern = if patterned(style) {
                    rounded_side_pattern(style, width, &geom)
                } else {
                    None
                };
                match pattern {
                    None => {
                        pm.fill_path(&path, &paint_for(color), FillRule::Winding, ts, Some(&mask));
                    }
                    Some(pattern) => {
                        let Some(mut side) = Mask::new(pm.width(), pm.height()) else {
                            continue;
                        };
                        side.fill_path(&ring, FillRule::EvenOdd, true, ts);
                        side.intersect_path(&path, FillRule::Winding, true, ts);
                        pattern.paint(pm, &paint_for(color), ts, Some(&side));
                    }
                }
            }
            return;
        }
        // Allocation failure: fall through to the straight-sided drawing.
    }
    // Square corners, every side that has a width solid in one colour: one ring, so that the
    // mitres do not leave an antialiasing seam where the sides meet. Under a device clip the ring
    // is filled through a mask of the clip rectangle.
    if let Some(first) = sides
        .iter()
        .find(|(wd, c, st, _)| drawn(*wd, *c, *st))
        .map(|s| s.1)
        && sides.iter().all(|(wd, c, st, _)| {
            // Styles painted as plain fills (a `double` under 3px and the 3D styles are).
            let plain = !matches!(st, BorderStyle::Dashed | BorderStyle::Dotted)
                && !(*st == BorderStyle::Double && *wd >= 3.0);
            *wd <= 0.0 || (drawn(*wd, *c, *st) && *c == first && plain)
        })
    {
        let mut pb = PathBuilder::new();
        for (x0, y0, x1, y1) in [(ox0, oy0, ox1, oy1), (ix0, iy0, ix1, iy1)] {
            pb.move_to(x0, y0);
            pb.line_to(x1, y0);
            pb.line_to(x1, y1);
            pb.line_to(x0, y1);
            pb.close();
        }
        if let Some(ring) = pb.finish() {
            match clip {
                None => {
                    pm.fill_path(&ring, &paint_for(first), FillRule::EvenOdd, ts, None);
                    return;
                }
                Some(c) => {
                    if let (Some(rect), Some(mut mask)) = (
                        polygon(&[(c[0], c[1]), (c[2], c[1]), (c[2], c[3]), (c[0], c[3])]),
                        Mask::new(pm.width(), pm.height()),
                    ) {
                        mask.fill_path(&rect, FillRule::Winding, true, Transform::identity());
                        pm.fill_path(&ring, &paint_for(first), FillRule::EvenOdd, ts, Some(&mask));
                        return;
                    }
                }
            }
        }
    }
    let sides_info: Vec<(f32, Color, BorderStyle)> =
        sides.iter().map(|s| (s.0, s.1, s.2)).collect();
    for (idx, (width, color, style, pts)) in sides.into_iter().enumerate() {
        if drawn(width, color, style) {
            // Where both neighbours have the same style, colour and width, the patterns of the
            // adjoining sides line up on their own and are painted without a cut (a mitre cut
            // would leave an antialiasing seam through a corner dot). Otherwise the pattern is
            // cut to the side's mitred trapezoid so differing sides meet on the diagonal. The
            // device clip, if any, always applies through the mask.
            let same = |j: usize| {
                let (wj, cj, sj) = &sides_info[j];
                *wj == width && *cj == color && *sj == style
            };
            let mitre = !(same((idx + 1) % 4) && same((idx + 3) % 4));
            let pattern = match style {
                BorderStyle::Dashed | BorderStyle::Dotted | BorderStyle::Double => {
                    side_pattern(idx, style, width, (ox0, oy0, ox1, oy1), !mitre)
                }
                _ => None,
            };
            if let Some(shapes) = pattern {
                let cut = if mitre {
                    side_trapezoid(&pts, ts, clip)
                } else {
                    match clip {
                        None => {
                            pm.fill_path(&shapes, &paint_for(color), FillRule::Winding, ts, None);
                            continue;
                        }
                        Some(c) => (
                            polygon(&[(c[0], c[1]), (c[2], c[1]), (c[2], c[3]), (c[0], c[3])]),
                            Transform::identity(),
                        ),
                    }
                };
                if let (Some(path), Some(mut mask)) = (cut.0, Mask::new(pm.width(), pm.height())) {
                    mask.fill_path(&path, FillRule::Winding, true, cut.1);
                    pm.fill_path(
                        &shapes,
                        &paint_for(color),
                        FillRule::Winding,
                        ts,
                        Some(&mask),
                    );
                }
                continue;
            }
            let (path, fill_ts) = match clip {
                None => (polygon(&pts), ts),
                Some(c) => {
                    let dev: Vec<(f32, f32)> = pts
                        .iter()
                        .map(|p| (p.0 * ts.sx + ts.tx, p.1 * ts.sy + ts.ty))
                        .collect();
                    (polygon(&clip_polygon(&dev, c)), Transform::identity())
                }
            };
            if let Some(path) = path {
                pm.fill_path(&path, &paint_for(color), FillRule::Winding, fill_ts, None);
            }
        }
    }
}

/// The geometry shared by the patterned sides of a rounded border: the border box, its
/// outer radii (already fitted) and the four border widths.
struct RoundedGeometry {
    outer: (f32, f32, f32, f32),
    radii: CornerRadii,
    widths: EdgeSizes,
}

/// The dashes, dots or double lines of a rounded border, in document px.
enum RoundedPattern {
    /// Filled even-odd (double borders: nested contours).
    Fill(Path),
    /// Stroked with a dash pattern (dashed and dotted borders).
    Stroke(Path, Stroke),
}

impl RoundedPattern {
    fn paint(&self, pm: &mut Pixmap, paint: &Paint, ts: Transform, mask: Option<&Mask>) {
        match self {
            RoundedPattern::Fill(path) => pm.fill_path(path, paint, FillRule::EvenOdd, ts, mask),
            RoundedPattern::Stroke(path, stroke) => pm.stroke_path(path, paint, stroke, ts, mask),
        }
    }
}

/// A contour of the rounded border box inset by `by` on each side (radii reduced by the same
/// amount, floored at 0), appended to `pb`.
fn push_inset_contour(pb: &mut PathBuilder, g: &RoundedGeometry, by: EdgeSizes) {
    let (ox0, oy0, ox1, oy1) = g.outer;
    let x0 = (ox0 + by.left).min(ox1);
    let x1 = (ox1 - by.right).max(x0);
    let y0 = (oy0 + by.top).min(oy1);
    let y1 = (oy1 - by.bottom).max(y0);
    let radii = g.radii.inset(by).scaled_to_fit(x1 - x0, y1 - y0);
    push_rounded_rect(pb, x0, y0, x1, y1, &radii);
}

/// The length of one corner's curve (from one tangent point to the other), in px, for the
/// border's dash pattern: a Ramanujan estimate for `round`, the chord for `bevel`, the two
/// tangent-to-corner legs for `square` and `notch`, and a sampled superellipse otherwise.
fn corner_quarter_length(r: Radius) -> f64 {
    let (a, b) = (f64::from(r.x), f64::from(r.y));
    if !(a > 0.0 && b > 0.0) {
        return 0.0;
    }
    match r.shape {
        CornerShape::Square | CornerShape::Notch => a + b,
        CornerShape::Superellipse(k) => {
            if k == 1.0 {
                0.25 * std::f64::consts::PI
                    * (3.0 * (a + b) - ((3.0 * a + b) * (a + 3.0 * b)).sqrt())
            } else if k == 0.0 {
                (a * a + b * b).sqrt()
            } else {
                let k = if k.is_nan() {
                    0.0
                } else {
                    k.clamp(-MAX_SUPERELLIPSE_K, MAX_SUPERELLIPSE_K)
                };
                const STEPS: usize = 64;
                let mut len = 0.0;
                let mut prev = superellipse_point(k, 0.0);
                for i in 1..=STEPS {
                    let t = i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
                    let p = superellipse_point(k, t);
                    let dx = f64::from(p.0 - prev.0) * a;
                    let dy = f64::from(p.1 - prev.1) * b;
                    len += (dx * dx + dy * dy).sqrt();
                    prev = p;
                }
                len
            }
        }
    }
}

/// Perimeter of a rounded rectangle of this size and (fitted) radii, in px: the straight runs
/// plus the length of each corner curve.
fn rounded_perimeter(width: f32, height: f32, r: &CornerRadii) -> f64 {
    let quarter = corner_quarter_length;
    let (w, h) = (f64::from(width), f64::from(height));
    let straight = |full: f64, a: f32, b: f32| (full - f64::from(a) - f64::from(b)).max(0.0);
    straight(w, r.top_left.x, r.top_right.x)
        + straight(h, r.top_right.y, r.bottom_right.y)
        + straight(w, r.bottom_right.x, r.bottom_left.x)
        + straight(h, r.bottom_left.y, r.top_left.y)
        + quarter(r.top_left)
        + quarter(r.top_right)
        + quarter(r.bottom_right)
        + quarter(r.bottom_left)
}

/// The pattern of a dashed, dotted or double border side of `width` on a rounded border, as
/// shapes that cover the whole border (the caller keeps the part inside the side's mitred
/// trapezoid and the ring). `None` paints the side solid: a double border under 3px wide,
/// more than [`MAX_BORDER_SEGMENTS`] dashes or dots round the perimeter, degenerate geometry.
///
/// Dashed and dotted are strokes of `width` along the border's centre line (the border box
/// inset by half of each border width, radii reduced likewise), dashed with butt caps and
/// dotted with round caps (dots of diameter `width`). Like the straight sides: dashes of 3x
/// the width with equal gaps, dots at a pitch of twice the width, both stretched slightly so a
/// whole number of them fits the closed path. Double is the two outer thirds of the border,
/// as nested contours filled even-odd.
fn rounded_side_pattern(
    style: BorderStyle,
    width: f32,
    g: &RoundedGeometry,
) -> Option<RoundedPattern> {
    if !(width > 0.0 && width.is_finite()) {
        return None;
    }
    let (ox0, oy0, ox1, oy1) = g.outer;
    let third = |k: f32| EdgeSizes {
        top: g.widths.top * k,
        right: g.widths.right * k,
        bottom: g.widths.bottom * k,
        left: g.widths.left * k,
    };
    match style {
        BorderStyle::Double => {
            if width < 3.0 {
                return None;
            }
            let mut pb = PathBuilder::new();
            push_inset_contour(&mut pb, g, third(0.0));
            push_inset_contour(&mut pb, g, third(1.0 / 3.0));
            push_inset_contour(&mut pb, g, third(2.0 / 3.0));
            push_inset_contour(&mut pb, g, third(1.0));
            pb.finish().map(RoundedPattern::Fill)
        }
        BorderStyle::Dashed | BorderStyle::Dotted => {
            let half = third(0.5);
            let (cx0, cy0) = (ox0 + half.left, oy0 + half.top);
            let (cx1, cy1) = ((ox1 - half.right).max(cx0), (oy1 - half.bottom).max(cy0));
            let radii = g.radii.inset(half).scaled_to_fit(cx1 - cx0, cy1 - cy0);
            let perimeter = rounded_perimeter(cx1 - cx0, cy1 - cy0, &radii);
            let dotted = style == BorderStyle::Dotted;
            // One dash (or dot) and its gap, in multiples of the width.
            let period = f64::from(width) * if dotted { 2.0 } else { 6.0 };
            let n = (perimeter / period).round().max(1.0);
            if !(n.is_finite() && n <= MAX_BORDER_SEGMENTS as f64) {
                return None;
            }
            let period = (perimeter / n) as f32;
            let dash = if dotted {
                vec![0.0, period]
            } else {
                vec![period / 2.0, period / 2.0]
            };
            let mut pb = PathBuilder::new();
            push_rounded_rect(&mut pb, cx0, cy0, cx1, cy1, &radii);
            let stroke = Stroke {
                width,
                line_cap: if dotted {
                    tiny_skia::LineCap::Round
                } else {
                    tiny_skia::LineCap::Butt
                },
                dash: tiny_skia::StrokeDash::new(dash, 0.0),
                ..Stroke::default()
            };
            pb.finish().map(|path| RoundedPattern::Stroke(path, stroke))
        }
        _ => None,
    }
}

/// At most this many dashes or dots are painted along one border side, or round one rounded
/// border (a border that would need more is painted solid), bounding the path size for huge
/// boxes.
pub const MAX_BORDER_SEGMENTS: usize = 10_000;

/// The side's mitred trapezoid, in device px when `clip` cuts it (then with the identity
/// transform), else in document px with `ts`.
fn side_trapezoid(
    pts: &[(f32, f32); 4],
    ts: Transform,
    clip: Option<[f32; 4]>,
) -> (Option<Path>, Transform) {
    match clip {
        None => (polygon(pts), ts),
        Some(c) => {
            let dev: Vec<(f32, f32)> = pts
                .iter()
                .map(|p| (p.0 * ts.sx + ts.tx, p.1 * ts.sy + ts.ty))
                .collect();
            (polygon(&clip_polygon(&dev, c)), Transform::identity())
        }
    }
}

/// The dashes, dots or double lines of one border side as a path in document px, covering the
/// side's full outer length (corner overlap is cut by the caller). `side` is 0 top, 1 right,
/// 2 bottom, 3 left; `outer` is the border box `(x0, y0, x1, y1)`. `None` paints the side solid
/// (double under 3px wide, more than [`MAX_BORDER_SEGMENTS`] segments, degenerate geometry).
/// `trim_ends` is for a side painted without a mitre cut (see `draw_border`): the inner line of
/// a double border is shortened so it joins the neighbours' inner lines in a square corner.
///
/// Dotted: round dots of diameter = width, centres spread evenly with the first and last dot
/// whole at the ends, pitch about twice the width. Dashed: dashes 3x the width with equal gaps,
/// stretched so the side starts and ends with a dash. Double: two lines of a third of the
/// width each around a gap of a third.
fn side_pattern(
    side: usize,
    style: BorderStyle,
    width: f32,
    outer: (f32, f32, f32, f32),
    trim_ends: bool,
) -> Option<Path> {
    let (x0, y0, x1, y1) = outer;
    let horizontal = side == 0 || side == 2;
    let len = if horizontal { x1 - x0 } else { y1 - y0 };
    if !(len > 0.0 && len.is_finite() && width > 0.0 && width.is_finite()) {
        return None;
    }
    // (u along the side, v inward from the outer edge) to document px.
    let map = |u: f32, v: f32| match side {
        0 => (x0 + u, y0 + v),
        1 => (x1 - v, y0 + u),
        2 => (x0 + u, y1 - v),
        _ => (x0 + v, y0 + u),
    };
    let mut pb = PathBuilder::new();
    let rect = |pb: &mut PathBuilder, u0: f32, u1: f32, v0: f32, v1: f32| {
        let (ax, ay) = map(u0, v0);
        let (bx, by) = map(u1, v1);
        if let Some(r) = tiny_skia::Rect::from_ltrb(ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
        {
            pb.push_rect(r);
        }
    };
    match style {
        BorderStyle::Double => {
            if width < 3.0 {
                return None;
            }
            let t = width / 3.0;
            rect(&mut pb, 0.0, len, 0.0, t);
            // Uncut, the inner line stops where the neighbour's inner line begins.
            let end = if trim_ends { 2.0 * t } else { 0.0 };
            if len > 2.0 * end {
                rect(&mut pb, end, len - end, width - t, width);
            }
        }
        BorderStyle::Dotted => {
            let n = if len <= width {
                1
            } else {
                ((len - width) / (2.0 * width)).round() as usize + 1
            };
            if n > MAX_BORDER_SEGMENTS {
                return None;
            }
            let step = if n > 1 {
                (len - width) / (n - 1) as f32
            } else {
                0.0
            };
            for i in 0..n {
                let u = if n > 1 {
                    width / 2.0 + step * i as f32
                } else {
                    len / 2.0
                };
                let (cx, cy) = map(u, width / 2.0);
                pb.push_circle(cx, cy, width / 2.0);
            }
        }
        _ => {
            let dash = 3.0 * width;
            let n = ((len + dash) / (2.0 * dash)).round().max(1.0);
            if n > MAX_BORDER_SEGMENTS as f32 {
                return None;
            }
            let n = n as usize;
            // n dashes and n - 1 equal gaps fill the side exactly.
            let seg = len / (2 * n - 1) as f32;
            for i in 0..n {
                let u = 2.0 * seg * i as f32;
                rect(&mut pb, u, u + seg, 0.0, width);
            }
        }
    }
    pb.finish()
}

/// Offscreen layers nested deeper than this are flattened: the group is painted straight onto
/// the layer below with every colour's alpha multiplied by the group's opacity. That equals
/// group compositing wherever the group's own content does not overlap itself; overlapping
/// content (for example a child over its parent's background) shows through, which is the
/// documented deviation. Only the nesting depth of real offscreen surfaces is bounded, so
/// deeply nested opacity costs time linear in the list, not memory per level.
pub const MAX_LAYER_DEPTH: usize = 32;

/// Upper bound on the pixels of one offscreen surface of a transform group (about 128 MiB); a
/// group that needs more (a huge untransformed area that is still visible after the
/// transform, for example a page-sized box scaled down) paints nothing. The surface only
/// covers the part of the group that can reach the visible region, so ordinary content stays
/// far below it.
pub const MAX_TRANSFORM_PIXELS: u64 = 1 << 25;

/// Upper bound on the pixels of all live offscreen layers (about 512 MiB); a group that would
/// exceed it is flattened like one nested too deeply.
const MAX_LAYER_PIXELS: u64 = 1 << 27;

/// Clips nested deeper than this (per offscreen layer) get no stack entry of their own: they
/// narrow the innermost entry and stay narrowed until that entry is popped (so a very deep
/// pile of clips can hide slightly more than it should, never more memory).
pub const MAX_CLIP_DEPTH: usize = 256;

/// An integer device-pixel rectangle in main-frame coordinates; empty when `x1 <= x0` or
/// `y1 <= y0`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct IRect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl IRect {
    const EMPTY: IRect = IRect {
        x0: 0,
        y0: 0,
        x1: 0,
        y1: 0,
    };

    /// `rect` (document px) snapped to the nearest device pixels; empty if not finite.
    fn from_doc(rect: Rect, scale: f32, scroll: (f32, f32)) -> IRect {
        if ![rect.x, rect.y, rect.width, rect.height]
            .iter()
            .all(|v| v.is_finite())
        {
            return IRect::EMPTY;
        }
        let snap = |v: f32, s: f32| ((v - s) * scale).round().clamp(-1e9, 1e9) as i32;
        IRect {
            x0: snap(rect.x, scroll.0),
            y0: snap(rect.y, scroll.1),
            x1: snap(rect.x + rect.width, scroll.0),
            y1: snap(rect.y + rect.height, scroll.1),
        }
    }

    fn intersect(self, o: IRect) -> IRect {
        IRect {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }

    fn is_empty(self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
}

/// A float rectangle in main-frame device px.
#[derive(Copy, Clone)]
struct DRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl DRect {
    /// `[x0, x1] x [y0, y1]` document px to device px; coordinates are clamped finite.
    fn from_doc(x0: f32, y0: f32, x1: f32, y1: f32, scale: f32, scroll: (f32, f32)) -> DRect {
        let f = |v: f32, s: f32| {
            let d = (v - s) * scale;
            if d.is_nan() { 0.0 } else { d.clamp(-1e9, 1e9) }
        };
        DRect {
            x0: f(x0, scroll.0),
            y0: f(y0, scroll.1),
            x1: f(x1, scroll.0),
            y1: f(y1, scroll.1),
        }
    }

    /// The edges rounded to whole device pixels.
    fn rounded(self) -> DRect {
        DRect {
            x0: self.x0.round(),
            y0: self.y0.round(),
            x1: self.x1.round(),
            y1: self.y1.round(),
        }
    }

    fn within(self, c: IRect) -> bool {
        self.x0 >= c.x0 as f32
            && self.y0 >= c.y0 as f32
            && self.x1 <= c.x1 as f32
            && self.y1 <= c.y1 as f32
    }

    /// The part inside `c`, if it has any area.
    fn clipped(self, c: IRect) -> Option<DRect> {
        let r = DRect {
            x0: self.x0.max(c.x0 as f32),
            y0: self.y0.max(c.y0 as f32),
            x1: self.x1.min(c.x1 as f32),
            y1: self.y1.min(c.y1 as f32),
        };
        (r.x1 > r.x0 && r.y1 > r.y0).then_some(r)
    }
}

/// Snaps box edges to whole device pixels (see "Pixel snapping" in the module docs): `scale`
/// is device pixels per CSS px and `scroll` is the document scroll, as the rasterizer paints
/// with.
#[derive(Copy, Clone)]
pub(crate) struct Snap {
    scale: f32,
    scroll: (f32, f32),
}

/// `v` (document px, one axis) at the nearest whole device pixel: `d` device px per CSS px,
/// `s` the document scroll on that axis. Non-finite input and output are left alone.
fn snap_coord(v: f32, d: f32, s: f32) -> f32 {
    let at = (v - s) * d;
    if at.is_finite() {
        at.round() / d + s
    } else {
        v
    }
}

impl Snap {
    /// `rect` with each of its four edges on a whole device pixel, so that boxes that abut at
    /// a fractional position cover exactly the pixels between them: no gap and no blend. A box
    /// that is above zero but narrower (or shorter) than half a device pixel keeps one device
    /// pixel, so that it does not disappear.
    fn rect(self, rect: Rect) -> Rect {
        let (d, (sx, sy)) = (self.scale, self.scroll);
        // The length of one device pixel.
        let one = 1.0 / d;
        let x = snap_coord(rect.x, d, sx);
        let y = snap_coord(rect.y, d, sy);
        let width = (snap_coord(rect.x + rect.width, d, sx) - x).max(0.0);
        let height = (snap_coord(rect.y + rect.height, d, sy) - y).max(0.0);
        Rect {
            x,
            y,
            width: if rect.width > 0.0 && width <= 0.0 {
                one
            } else {
                width
            },
            height: if rect.height > 0.0 && height <= 0.0 {
                one
            } else {
                height
            },
        }
    }

    /// [`Snap::rect`] of `part`, what is inside the painting area of a tile the size of `tile`.
    /// `None` when the area cuts off all but less than half a device pixel of the tile: the area
    /// was snapped over the edge of the next tile, which covers that pixel.
    fn tile_part(self, part: Rect, tile: Rect) -> Option<Rect> {
        let (d, (sx, sy)) = (self.scale, self.scroll);
        let cut = |at: f32, len: f32, whole: f32, s: f32| {
            len < whole * 0.5 && snap_coord(at, d, s) == snap_coord(at + len, d, s)
        };
        let gone =
            cut(part.x, part.width, tile.width, sx) || cut(part.y, part.height, tile.height, sy);
        (!gone).then(|| self.rect(part))
    }

    /// A border `width` snapped as a line width (CSS Values 4 §"snap a length as a line
    /// width", which CSS Backgrounds 3 §3.3 applies to `border-width`): a width above zero but
    /// under one device pixel becomes one device pixel, so a border that paints never
    /// disappears, and a wider one rounds down to whole device pixels. The inner edge of the
    /// side, the snapped edge moved in by this width, is a whole device pixel too. The cascade
    /// snaps a computed `border-width` with the same function
    /// ([`lode_css::snap_line_width`]), so this is a no-op on a width that came from a
    /// computed style.
    fn width(self, width: f32) -> f32 {
        lode_css::snap_line_width(width, self.scale)
    }

    fn widths(self, widths: EdgeSizes) -> EdgeSizes {
        EdgeSizes {
            top: self.width(widths.top),
            right: self.width(widths.right),
            bottom: self.width(widths.bottom),
            left: self.width(widths.left),
        }
    }

    /// Four side widths (top, right, bottom, left) on whole device pixels, as for
    /// [`Snap::width`].
    fn sides(self, widths: [f32; 4]) -> [f32; 4] {
        widths.map(|w| self.width(w))
    }
}

struct ClipEntry {
    /// Intersection of this clip and the open clips below it in the same layer.
    rect: IRect,
    /// Number of offscreen surfaces open when it was pushed.
    depth: usize,
    /// Entries of the same depth up to and including this one.
    level: usize,
    /// Deeper clips folded into this entry (see [`MAX_CLIP_DEPTH`]).
    extra: usize,
}

/// The open clips. A clip applies to what is painted into the surface that was current when
/// it was pushed; a layer is clipped as a whole when composited (it is only allocated inside
/// the clip), so clips of outer surfaces are not applied again to a layer's own content.
#[derive(Default)]
struct ClipStack {
    entries: Vec<ClipEntry>,
}

impl ClipStack {
    fn push(&mut self, rect: IRect, depth: usize) {
        match self.entries.last_mut() {
            Some(top) if top.depth == depth && top.level >= MAX_CLIP_DEPTH => {
                top.rect = top.rect.intersect(rect);
                top.extra += 1;
            }
            Some(top) if top.depth == depth => {
                let entry = ClipEntry {
                    rect: top.rect.intersect(rect),
                    depth,
                    level: top.level + 1,
                    extra: 0,
                };
                self.entries.push(entry);
            }
            _ => self.entries.push(ClipEntry {
                rect,
                depth,
                level: 1,
                extra: 0,
            }),
        }
    }

    fn pop(&mut self, depth: usize) {
        if let Some(top) = self.entries.last_mut()
            && top.depth == depth
        {
            if top.extra > 0 {
                top.extra -= 1;
            } else {
                self.entries.pop();
            }
        }
    }

    /// The clip for painting into the surface at `depth`.
    fn current(&self, depth: usize) -> Option<IRect> {
        self.entries
            .last()
            .filter(|e| e.depth == depth)
            .map(|e| e.rect)
    }

    /// Drops clips left open inside layers deeper than `depth`.
    fn close_to(&mut self, depth: usize) {
        while self.entries.last().is_some_and(|e| e.depth > depth) {
            self.entries.pop();
        }
    }
}

/// A clip-path shape and, for a text shape, its glyph outlines in document px.
type ClipCut = (ClipShape, Vec<Path>);

/// An offscreen layer: `ox`, `oy` are its top-left in main-frame device px.
struct Surface {
    pm: Pixmap,
    ox: i32,
    oy: i32,
    opacity: f32,
    /// Set for the surface of a transform or filter group.
    composite: Option<Composite>,
    /// Set for the surface of a filter group: the chain to run before compositing, and the
    /// device px per CSS px it runs at.
    filter: Option<(Vec<FilterFunction>, f32)>,
    /// How the surface is composited onto the one below (`SourceOver` except for blend groups).
    blend: tiny_skia::BlendMode,
    /// Set for the surface of a clip-path group: the shape (document px) its content is cut to
    /// before compositing, and the device px per CSS px and scroll it is placed with.
    clip_path: Option<(ClipCut, f32, (f32, f32))>,
    /// Set for the surface of a mask group: the layers, the device px per CSS px and the scroll
    /// it is placed with.
    mask: Option<(Vec<MaskLayer>, f32, (f32, f32))>,
}

/// How the surface of a transform group is composited onto the one below.
struct Composite {
    kind: CompositeKind,
    /// The clip that was open outside the group, applied to the composited result.
    clip: Option<IRect>,
    /// The visible region (document px) to restore when the group closes.
    view: [f32; 4],
}

enum CompositeKind {
    /// Affine transform: surface device px (main-frame, untransformed) to main-frame
    /// device px, and whether it maps pixels onto pixels (no filtering needed).
    Affine {
        matrix: transform::Matrix,
        aligned: bool,
    },
    /// Projective transform: surface device px (main-frame, untransformed) to main-frame
    /// device px through a homography, sampled bilinearly per destination pixel.
    Projective { homography: transform::Homography },
}

enum Group {
    Layer,
    /// Painted straight into the layer below; restores `flat` on exit.
    Flat(f32),
    /// Paints nothing (opacity 0 or an empty clip).
    Skip,
    /// A background blend group that did not fit the layer limits: blends are suppressed.
    Muted,
}

struct LayerStack {
    surfaces: Vec<Surface>,
    groups: Vec<Group>,
    /// Product of the opacities of the flattened groups currently open.
    flat: f32,
    skipping: usize,
    live_pixels: u64,
    /// Filter work (pixel passes) spent in this frame, against [`MAX_FILTER_WORK`].
    filter_work: u64,
    /// Mask work (pixel passes) spent in this frame, against [`MAX_MASK_WORK`].
    mask_work: u64,
    /// Background blend groups that did not fit the layer limits: the blend groups of their
    /// layers paint with normal blending straight into the surface below.
    blend_suppressed: usize,
}

impl Default for LayerStack {
    fn default() -> Self {
        LayerStack {
            surfaces: Vec::new(),
            groups: Vec::new(),
            flat: 1.0,
            skipping: 0,
            live_pixels: 0,
            filter_work: 0,
            mask_work: 0,
            blend_suppressed: 0,
        }
    }
}

impl LayerStack {
    /// The surface to draw on and its origin in main-frame device px.
    fn target<'a>(&'a mut self, main: &'a mut Pixmap) -> (&'a mut Pixmap, i32, i32) {
        match self.surfaces.last_mut() {
            Some(s) => (&mut s.pm, s.ox, s.oy),
            None => (main, 0, 0),
        }
    }

    fn push(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        opacity: f32,
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
    ) {
        let opacity = sane_opacity(opacity);
        if self.skipping > 0 || opacity <= 0.0 {
            self.skipping += 1;
            self.groups.push(Group::Skip);
            return;
        }
        if opacity >= 1.0 {
            self.groups.push(Group::Flat(self.flat));
            return;
        }
        // Device rectangle of the layer, inside the surface it will be composited onto.
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        // A layer inside a clip is only allocated (and later composited) within it.
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        let finite = [bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite());
        let (x0, y0, x1, y1) = if finite {
            let dx = |v: f32| ((v - scroll.0) * scale).clamp(-1e9, 1e9);
            let dy = |v: f32| ((v - scroll.1) * scale).clamp(-1e9, 1e9);
            (
                (dx(bounds.x).floor() as i32).max(px0),
                (dy(bounds.y).floor() as i32).max(py0),
                (dx(bounds.x + bounds.width).ceil() as i32).min(px1),
                (dy(bounds.y + bounds.height).ceil() as i32).min(py1),
            )
        } else {
            (px0, py0, px1, py1)
        };
        if x1 <= x0 || y1 <= y0 {
            self.skipping += 1;
            self.groups.push(Group::Skip);
            return;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        if let Some(pm) = fits.then(|| Pixmap::new(w, h)).flatten() {
            self.live_pixels += pixels;
            self.surfaces.push(Surface {
                pm,
                ox: x0,
                oy: y0,
                opacity,
                composite: None,
                filter: None,
                blend: tiny_skia::BlendMode::SourceOver,
                clip_path: None,
                mask: None,
            });
            self.groups.push(Group::Layer);
        } else {
            self.groups.push(Group::Flat(self.flat));
            self.flat *= opacity;
        }
    }

    fn skip(&mut self) -> Option<IRect> {
        self.skipping += 1;
        self.groups.push(Group::Skip);
        None
    }

    /// Opens a blend group: a surface covering `bounds` inside the surface below and the clip,
    /// composited with `mode` when it closes. When it would not fit the caps the group is
    /// flattened into the surface below (normal blending, no isolation); one wholly outside the
    /// visible region paints nothing.
    fn push_blend(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        mode: lode_css::BlendMode,
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
    ) {
        if self.skipping > 0 {
            self.skip();
            return;
        }
        if self.blend_suppressed > 0 {
            // An enclosing background blend group did not fit: paint unblended.
            self.groups.push(Group::Flat(self.flat));
            return;
        }
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        let finite = [bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite());
        let (x0, y0, x1, y1) = if finite {
            let dx = |v: f32| ((v - scroll.0) * scale).clamp(-1e9, 1e9);
            let dy = |v: f32| ((v - scroll.1) * scale).clamp(-1e9, 1e9);
            (
                (dx(bounds.x).floor() as i32).max(px0),
                (dy(bounds.y).floor() as i32).max(py0),
                (dx(bounds.x + bounds.width).ceil() as i32).min(px1),
                (dy(bounds.y + bounds.height).ceil() as i32).min(py1),
            )
        } else {
            (px0, py0, px1, py1)
        };
        if x1 <= x0 || y1 <= y0 {
            self.skip();
            return;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        if let Some(pm) = fits.then(|| Pixmap::new(w, h)).flatten() {
            self.live_pixels += pixels;
            self.surfaces.push(Surface {
                pm,
                ox: x0,
                oy: y0,
                opacity: 1.0,
                composite: None,
                filter: None,
                blend: blend_mode(mode),
                clip_path: None,
                mask: None,
            });
            self.groups.push(Group::Layer);
        } else {
            self.groups.push(Group::Flat(self.flat));
        }
    }

    /// Opens a background blend group: an offscreen surface covering `bounds` inside the
    /// surface below and the clip, composited onto the surface below with normal blending.
    /// When `copy` is set the surface starts with the pixels behind it (the canvas colour of
    /// a root background); otherwise it starts transparent. A group that does not fit the
    /// layer caps is flattened and suppresses the blend groups of its layers (so they paint
    /// unblended, never with what is behind the element).
    fn push_background_blend(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        copy: bool,
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
    ) {
        if self.skipping > 0 {
            self.skip();
            return;
        }
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        let finite = [bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite());
        let (x0, y0, x1, y1) = if finite {
            let dx = |v: f32| ((v - scroll.0) * scale).clamp(-1e9, 1e9);
            let dy = |v: f32| ((v - scroll.1) * scale).clamp(-1e9, 1e9);
            (
                (dx(bounds.x).floor() as i32).max(px0),
                (dy(bounds.y).floor() as i32).max(py0),
                (dx(bounds.x + bounds.width).ceil() as i32).min(px1),
                (dy(bounds.y + bounds.height).ceil() as i32).min(py1),
            )
        } else {
            (px0, py0, px1, py1)
        };
        if x1 <= x0 || y1 <= y0 {
            self.skip();
            return;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        let Some(mut pm) = fits.then(|| Pixmap::new(w, h)).flatten() else {
            self.blend_suppressed += 1;
            self.groups.push(Group::Muted);
            return;
        };
        if copy {
            let (pox, poy, tw) = match self.surfaces.last() {
                Some(s) => (s.ox, s.oy, s.pm.width()),
                None => (0, 0, main.width()),
            };
            let parent = match self.surfaces.last() {
                Some(s) => s.pm.data(),
                None => main.data(),
            };
            let (prx, pry) = (x0 - pox, y0 - poy);
            let row_bytes = w as usize * 4;
            let ok = prx >= 0
                && pry >= 0
                && (prx as usize + w as usize) <= tw as usize
                && (pry as usize + h as usize) <= parent.len() / (tw as usize * 4);
            if ok {
                for row in 0..h as usize {
                    let src = ((pry as usize + row) * tw as usize + prx as usize) * 4;
                    let dst = row * row_bytes;
                    pm.data_mut()[dst..dst + row_bytes]
                        .copy_from_slice(&parent[src..src + row_bytes]);
                }
            }
        }
        self.live_pixels += pixels;
        self.surfaces.push(Surface {
            pm,
            ox: x0,
            oy: y0,
            opacity: 1.0,
            composite: None,
            filter: None,
            blend: tiny_skia::BlendMode::SourceOver,
            clip_path: None,
            mask: None,
        });
        self.groups.push(Group::Layer);
    }

    /// Opens a clip-path group: a surface covering `bounds` inside the surface below and the
    /// clip, cut to `shape` when it closes. A group that does not fit the layer caps (or lies
    /// wholly outside the visible region) paints nothing, never unclipped content.
    fn push_clip_path(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        (shape, outline): (&ClipShape, Vec<Path>),
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
    ) {
        if self.skipping > 0 {
            self.skip();
            return;
        }
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        let finite = [bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite());
        if !finite {
            self.skip();
            return;
        }
        let dx = |v: f32| ((v - scroll.0) * scale).clamp(-1e9, 1e9);
        let dy = |v: f32| ((v - scroll.1) * scale).clamp(-1e9, 1e9);
        let (x0, y0, x1, y1) = (
            (dx(bounds.x).floor() as i32).max(px0),
            (dy(bounds.y).floor() as i32).max(py0),
            (dx(bounds.x + bounds.width).ceil() as i32).min(px1),
            (dy(bounds.y + bounds.height).ceil() as i32).min(py1),
        );
        if x1 <= x0 || y1 <= y0 {
            self.skip();
            return;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        let Some(pm) = fits.then(|| Pixmap::new(w, h)).flatten() else {
            self.skip();
            return;
        };
        self.live_pixels += pixels;
        self.surfaces.push(Surface {
            pm,
            ox: x0,
            oy: y0,
            opacity: 1.0,
            composite: None,
            filter: None,
            blend: tiny_skia::BlendMode::SourceOver,
            clip_path: Some(((shape.clone(), outline), scale, scroll)),
            mask: None,
        });
        self.groups.push(Group::Layer);
    }

    /// Opens a mask group: a surface covering `bounds` inside the surface below and the clip,
    /// multiplied by the mask when it closes. A group that does not fit the layer or mask caps
    /// (or lies wholly outside the visible region) paints nothing, never unmasked content.
    fn push_mask(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        layers: &[MaskLayer],
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
    ) {
        if self.skipping > 0 {
            self.skip();
            return;
        }
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        let finite = [bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite());
        if !finite {
            self.skip();
            return;
        }
        let dx = |v: f32| ((v - scroll.0) * scale).clamp(-1e9, 1e9);
        let dy = |v: f32| ((v - scroll.1) * scale).clamp(-1e9, 1e9);
        let (x0, y0, x1, y1) = (
            (dx(bounds.x).floor() as i32).max(px0),
            (dy(bounds.y).floor() as i32).max(py0),
            (dx(bounds.x + bounds.width).ceil() as i32).min(px1),
            (dy(bounds.y + bounds.height).ceil() as i32).min(py1),
        );
        if x1 <= x0 || y1 <= y0 {
            self.skip();
            return;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let work = pixels.saturating_mul(
            1 + layers
                .iter()
                .filter(|l| l.gradient.is_some() || l.image.is_some() || l.border.is_some())
                .count() as u64,
        );
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && pixels <= MAX_MASK_PIXELS
            && self.mask_work.saturating_add(work) <= MAX_MASK_WORK
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        let Some(pm) = fits.then(|| Pixmap::new(w, h)).flatten() else {
            self.skip();
            return;
        };
        self.live_pixels += pixels;
        self.mask_work += work;
        self.surfaces.push(Surface {
            pm,
            ox: x0,
            oy: y0,
            opacity: 1.0,
            composite: None,
            filter: None,
            blend: tiny_skia::BlendMode::SourceOver,
            clip_path: None,
            mask: Some((layers.to_vec(), scale, scroll)),
        });
        self.groups.push(Group::Layer);
    }

    /// Opens a transform group: allocates its untransformed surface (the group's bounds
    /// limited to what can reach the visible region once transformed) and returns the
    /// surface's device rectangle, or `None` when the group paints nothing (and opens a
    /// skipping group). `view` is the visible region to restore on close.
    #[allow(clippy::too_many_arguments)]
    fn push_transform(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        matrix: [f32; 6],
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
        view: [f32; 4],
    ) -> Option<IRect> {
        if self.skipping > 0 {
            return self.skip();
        }
        let k = f64::from(scale);
        let (sx, sy) = (f64::from(scroll.0), f64::from(scroll.1));
        // Device px of the surface are `k * (doc - scroll)`, so the device matrix conjugates the
        // document matrix with that mapping.
        let device = transform::Matrix::scale(k, k)
            .compose(transform::Matrix::translate(-sx, -sy))
            .compose(transform::Matrix::from_f32(matrix))
            .compose(transform::Matrix::translate(sx, sy))
            .compose(transform::Matrix::scale(1.0 / k, 1.0 / k));
        let Some(inverse) = device.invert() else {
            return self.skip();
        };
        // What the group can paint onto: the surface below, inside the clip.
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        if px1 <= px0 || py1 <= py0 {
            return self.skip();
        }
        // The part of the untransformed plane that lands there (a pixel of slack for filtering).
        let (lx0, ly0, lx1, ly1) = inverse.bounds_of(
            f64::from(px0),
            f64::from(py0),
            f64::from(px1),
            f64::from(py1),
        );
        let finite = [bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite());
        if !finite || ![lx0, ly0, lx1, ly1].iter().all(|v| v.is_finite()) {
            return self.skip();
        }
        let snap = |v: f64| v.clamp(-1e9, 1e9) as i32;
        let dx = |v: f32| (f64::from(v) - sx) * k;
        let dy = |v: f32| (f64::from(v) - sy) * k;
        let rect = IRect {
            x0: snap(dx(bounds.x).floor()).max(snap(lx0.floor() - 1.0)),
            y0: snap(dy(bounds.y).floor()).max(snap(ly0.floor() - 1.0)),
            x1: snap(dx(bounds.x + bounds.width).ceil()).min(snap(lx1.ceil() + 1.0)),
            y1: snap(dy(bounds.y + bounds.height).ceil()).min(snap(ly1.ceil() + 1.0)),
        };
        if rect.is_empty() {
            return self.skip();
        }
        let (w, h) = ((rect.x1 - rect.x0) as u32, (rect.y1 - rect.y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && pixels <= MAX_TRANSFORM_PIXELS
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        let Some(pm) = fits.then(|| Pixmap::new(w, h)).flatten() else {
            return self.skip();
        };
        self.live_pixels += pixels;
        let near = |v: f64| (v - v.round()).abs() < 1e-3;
        let aligned = [device.a, device.b, device.c, device.d, device.e, device.f]
            .iter()
            .all(|v| near(*v));
        self.surfaces.push(Surface {
            pm,
            ox: rect.x0,
            oy: rect.y0,
            opacity: 1.0,
            composite: Some(Composite {
                kind: CompositeKind::Affine {
                    matrix: device,
                    aligned,
                },
                clip,
                view,
            }),
            filter: None,
            blend: tiny_skia::BlendMode::SourceOver,
            clip_path: None,
            mask: None,
        });
        self.groups.push(Group::Layer);
        Some(rect)
    }

    /// Opens a projective transform group: allocates its untransformed surface (the part of
    /// `bounds` whose image can reach the visible region with `w > 0`, grown by a pixel for
    /// bilinear sampling) and returns its device rectangle, or `None` when the group paints
    /// nothing (and opens a skipping group). The homography stored is conjugated to surface
    /// device px to main-frame device px. `view` is the visible region to restore on close.
    #[allow(clippy::too_many_arguments)]
    fn push_transform3d(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        matrix: [f32; 9],
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
        view: [f32; 4],
    ) -> Option<IRect> {
        if self.skipping > 0 {
            return self.skip();
        }
        if ![bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite())
        {
            return self.skip();
        }
        let k = f64::from(scale);
        if !k.is_finite() || k <= 0.0 {
            return self.skip();
        }
        let (sx, sy) = (f64::from(scroll.0), f64::from(scroll.1));
        let to_dev = transform::Homography {
            m: [k, 0.0, -k * sx, 0.0, k, -k * sy, 0.0, 0.0, 1.0],
        };
        let from_dev = transform::Homography {
            m: [1.0 / k, 0.0, sx, 0.0, 1.0 / k, sy, 0.0, 0.0, 1.0],
        };
        let h = transform::Homography::from_f32(matrix);
        let h = to_dev.compose(h).compose(from_dev);
        if h.m.iter().any(|v| !v.is_finite()) || h.invert().is_none() {
            return self.skip();
        }
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        if px1 <= px0 || py1 <= py0 {
            return self.skip();
        }
        let ux0 = k * (f64::from(bounds.x) - sx);
        let uy0 = k * (f64::from(bounds.y) - sy);
        let ux1 = k * (f64::from(bounds.x) + f64::from(bounds.width) - sx);
        let uy1 = k * (f64::from(bounds.y) + f64::from(bounds.height) - sy);
        if ![ux0, uy0, ux1, uy1].iter().all(|v| v.is_finite()) {
            return self.skip();
        }
        let Some((a, b, c, d)) = h.preimage_bounds_f64(
            ux0,
            uy0,
            ux1,
            uy1,
            (
                f64::from(px0),
                f64::from(py0),
                f64::from(px1),
                f64::from(py1),
            ),
        ) else {
            return self.skip();
        };
        let snap = |v: f64| v.clamp(-1e9, 1e9) as i32;
        let bx0 = snap(ux0.floor());
        let by0 = snap(uy0.floor());
        let bx1 = snap(ux1.ceil());
        let by1 = snap(uy1.ceil());
        if bx1 <= bx0 || by1 <= by0 {
            return self.skip();
        }
        let rect = IRect {
            x0: snap(a.floor() - 1.0).max(bx0).min(bx1),
            y0: snap(b.floor() - 1.0).max(by0).min(by1),
            x1: snap(c.ceil() + 1.0).max(bx0).min(bx1),
            y1: snap(d.ceil() + 1.0).max(by0).min(by1),
        };
        if rect.is_empty() {
            return self.skip();
        }
        let (w, hgt) = ((rect.x1 - rect.x0) as u32, (rect.y1 - rect.y0) as u32);
        let pixels = u64::from(w) * u64::from(hgt);
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && pixels <= MAX_TRANSFORM_PIXELS
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        let Some(pm) = fits.then(|| Pixmap::new(w, hgt)).flatten() else {
            return self.skip();
        };
        self.live_pixels += pixels;
        self.surfaces.push(Surface {
            pm,
            ox: rect.x0,
            oy: rect.y0,
            opacity: 1.0,
            composite: Some(Composite {
                kind: CompositeKind::Projective { homography: h },
                clip,
                view,
            }),
            filter: None,
            blend: tiny_skia::BlendMode::SourceOver,
            clip_path: None,
            mask: None,
        });
        self.groups.push(Group::Layer);
        Some(rect)
    }

    /// Opens a filter group: allocates its surface (the group's bounds limited to the part that
    /// can reach the visible region once the chain has spread it) and returns the surface's
    /// device rectangle, or `None` when the group paints nothing (and opens a skipping group).
    /// `view` is the visible region to restore on close.
    #[allow(clippy::too_many_arguments)]
    fn push_filter(
        &mut self,
        main: &Pixmap,
        bounds: Rect,
        filters: &[FilterFunction],
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
        view: [f32; 4],
    ) -> Option<IRect> {
        if self.skipping > 0 {
            return self.skip();
        }
        if ![bounds.x, bounds.y, bounds.width, bounds.height]
            .iter()
            .all(|v| v.is_finite())
        {
            return self.skip();
        }
        // What the group can paint onto: the surface below, inside the clip.
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        // To produce those pixels the chain reads the source this much beyond them (the
        // reverse of how far it spreads the source), plus a pixel for rounding.
        let [gl, gt, gr, gb] = filter_growth(filters).map(|g| (g * scale).ceil() as i32 + 1);
        let (need_x0, need_y0) = (px0.saturating_sub(gr), py0.saturating_sub(gb));
        let (need_x1, need_y1) = (px1.saturating_add(gl), py1.saturating_add(gt));
        let (sx, sy) = (f64::from(scroll.0), f64::from(scroll.1));
        let k = f64::from(scale);
        let snap = |v: f64| v.clamp(-1e9, 1e9) as i32;
        let dx = |v: f32| (f64::from(v) - sx) * k;
        let dy = |v: f32| (f64::from(v) - sy) * k;
        let rect = IRect {
            x0: snap(dx(bounds.x).floor()).max(need_x0),
            y0: snap(dy(bounds.y).floor()).max(need_y0),
            x1: snap(dx(bounds.x + bounds.width).ceil()).min(need_x1),
            y1: snap(dy(bounds.y + bounds.height).ceil()).min(need_y1),
        };
        if px1 <= px0 || py1 <= py0 || rect.is_empty() {
            return self.skip();
        }
        let (w, h) = ((rect.x1 - rect.x0) as u32, (rect.y1 - rect.y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let work = pixels.saturating_mul(filter::passes(filters));
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && pixels <= MAX_FILTER_PIXELS
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS
            && self.filter_work.saturating_add(work) <= MAX_FILTER_WORK;
        let Some(pm) = fits.then(|| Pixmap::new(w, h)).flatten() else {
            return self.skip();
        };
        self.live_pixels += pixels;
        self.filter_work += work;
        self.surfaces.push(Surface {
            pm,
            ox: rect.x0,
            oy: rect.y0,
            opacity: 1.0,
            composite: Some(Composite {
                kind: CompositeKind::Affine {
                    matrix: transform::Matrix::scale(1.0, 1.0),
                    aligned: true,
                },
                clip,
                view,
            }),
            filter: Some((filters.to_vec(), scale)),
            blend: tiny_skia::BlendMode::SourceOver,
            clip_path: None,
            mask: None,
        });
        self.groups.push(Group::Layer);
        Some(rect)
    }

    /// Opens a backdrop-filter group (see [`DisplayItem::PushBackdropFilter`]): allocates its
    /// surface covering `bounds` inside the surface below and the clip, fills it inside `rect`
    /// (clipped to `radii`) with the parent backdrop run through `filters`, and returns
    /// whether a surface was opened. When the surface does not fit the layer caps the content
    /// is painted straight into the surface below with `opacity` and no backdrop effect.
    #[allow(clippy::too_many_arguments)]
    fn push_backdrop_filter(
        &mut self,
        main: &mut Pixmap,
        bounds: Rect,
        rect: Rect,
        radii: &CornerRadii,
        filters: &[FilterFunction],
        opacity: f32,
        scale: f32,
        scroll: (f32, f32),
        clip: Option<IRect>,
    ) {
        if self.skipping > 0 {
            self.skip();
            return;
        }
        let finite = |r: Rect| [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite());
        if !finite(bounds) || !finite(rect) {
            self.skip();
            return;
        }
        let opacity = sane_opacity(opacity);
        let (px0, py0, px1, py1) = match self.surfaces.last() {
            Some(s) => (
                s.ox,
                s.oy,
                s.ox.saturating_add(s.pm.width() as i32),
                s.oy.saturating_add(s.pm.height() as i32),
            ),
            None => (0, 0, main.width() as i32, main.height() as i32),
        };
        let (px0, py0, px1, py1) = match clip {
            Some(c) => (px0.max(c.x0), py0.max(c.y0), px1.min(c.x1), py1.min(c.y1)),
            None => (px0, py0, px1, py1),
        };
        let dx = |v: f32| ((v - scroll.0) * scale).clamp(-1e9, 1e9);
        let dy = |v: f32| ((v - scroll.1) * scale).clamp(-1e9, 1e9);
        let (x0, y0, x1, y1) = (
            (dx(bounds.x).floor() as i32).max(px0),
            (dy(bounds.y).floor() as i32).max(py0),
            (dx(bounds.x + bounds.width).ceil() as i32).min(px1),
            (dy(bounds.y + bounds.height).ceil() as i32).min(py1),
        );
        if x1 <= x0 || y1 <= y0 {
            self.skip();
            return;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let pixels = u64::from(w) * u64::from(h);
        let fits = self.surfaces.len() < MAX_LAYER_DEPTH
            && self.live_pixels.saturating_add(pixels) <= MAX_LAYER_PIXELS;
        let Some(mut pm) = fits.then(|| Pixmap::new(w, h)).flatten() else {
            self.groups.push(Group::Flat(self.flat));
            self.flat *= opacity;
            return;
        };
        let snap = Snap { scale, scroll };
        let snapped = snap.rect(rect);
        let d = DRect::from_doc(
            snapped.x,
            snapped.y,
            snapped.x + snapped.width,
            snapped.y + snapped.height,
            scale,
            scroll,
        );
        let group = IRect { x0, y0, x1, y1 };
        if let Some(v) = d.clipped(group) {
            let region = IRect {
                x0: (v.x0.floor() as i32).clamp(x0, x1),
                y0: (v.y0.floor() as i32).clamp(y0, y1),
                x1: (v.x1.ceil() as i32).clamp(x0, x1),
                y1: (v.y1.ceil() as i32).clamp(y0, y1),
            };
            if !region.is_empty() {
                let (sw, sh) = (
                    (region.x1 - region.x0) as u32,
                    (region.y1 - region.y0) as u32,
                );
                let sample_pixels = u64::from(sw) * u64::from(sh);
                let work = sample_pixels.saturating_mul(filter::passes(filters));
                let budget = sample_pixels <= MAX_FILTER_PIXELS
                    && self.filter_work.saturating_add(work) <= MAX_FILTER_WORK;
                if budget
                    && let Some(mut temp) = Pixmap::new(sw, sh)
                    && let Some(path) = rounded_rect_path(snapped, radii)
                {
                    // Copy the parent backdrop into `temp`, row by row.
                    let copied = {
                        let (pox, poy) = match self.surfaces.last() {
                            Some(s) => (s.ox, s.oy),
                            None => (0, 0),
                        };
                        let (tw, parent) = match self.surfaces.last() {
                            Some(s) => (s.pm.width(), s.pm.data()),
                            None => (main.width(), main.data()),
                        };
                        let (prx, pry) = (region.x0 - pox, region.y0 - poy);
                        let row_bytes = sw as usize * 4;
                        let ok = prx >= 0
                            && pry >= 0
                            && (prx as usize + sw as usize) <= tw as usize
                            && (pry as usize + sh as usize) <= parent.len() / (tw as usize * 4);
                        if ok {
                            for row in 0..sh as usize {
                                let src = ((pry as usize + row) * tw as usize + prx as usize) * 4;
                                let dst = row * row_bytes;
                                temp.data_mut()[dst..dst + row_bytes]
                                    .copy_from_slice(&parent[src..src + row_bytes]);
                            }
                        }
                        ok
                    };
                    if copied {
                        // Filter Effects 2 §3: the backdrop image is the border box,
                        // sampled with the mirror edge mode. A tile clipped by an outer
                        // clip has the border box's missing pixels clamped to its edge.
                        let bb = d.rounded();
                        let mirror = [
                            (
                                (bb.x0 as i64 - i64::from(region.x0)).min(0),
                                (bb.x1 as i64 - i64::from(region.x0)).max(i64::from(sw)),
                            ),
                            (
                                (bb.y0 as i64 - i64::from(region.y0)).min(0),
                                (bb.y1 as i64 - i64::from(region.y0)).max(i64::from(sh)),
                            ),
                        ];
                        filter::apply_backdrop(&mut temp, filters, scale, mirror);
                        if let Some(mut mask) = Mask::new(sw, sh) {
                            let ts = Transform::from_scale(scale, scale)
                                .pre_translate(-scroll.0, -scroll.1)
                                .post_translate(-(region.x0 as f32), -(region.y0 as f32));
                            mask.fill_path(&path, FillRule::Winding, true, ts);
                            for (px, &m) in temp.data_mut().chunks_exact_mut(4).zip(mask.data()) {
                                match m {
                                    255 => {}
                                    0 => px.copy_from_slice(&[0; 4]),
                                    m => {
                                        for c in px.iter_mut() {
                                            *c = ((u32::from(*c) * u32::from(m) + 127) / 255) as u8;
                                        }
                                    }
                                }
                            }
                            pm.draw_pixmap(
                                region.x0 - x0,
                                region.y0 - y0,
                                temp.as_ref(),
                                &tiny_skia::PixmapPaint::default(),
                                Transform::identity(),
                                None,
                            );
                            self.filter_work += work;
                        }
                    }
                }
            }
        }
        self.live_pixels += pixels;
        self.surfaces.push(Surface {
            pm,
            ox: x0,
            oy: y0,
            opacity,
            composite: None,
            filter: None,
            blend: tiny_skia::BlendMode::SourceOver,
            clip_path: None,
            mask: None,
        });
        self.groups.push(Group::Layer);
    }

    /// The visible region to go back to when the innermost group closes, if it is a transform
    /// group that has a surface.
    fn view_to_restore(&self) -> Option<[f32; 4]> {
        match self.groups.last() {
            Some(Group::Layer) => self
                .surfaces
                .last()
                .and_then(|s| s.composite.as_ref().map(|c| c.view)),
            _ => None,
        }
    }

    /// Closes the innermost group, compositing it if it was an offscreen layer. Returns
    /// whether there was one.
    fn pop(&mut self, main: &mut Pixmap) -> bool {
        match self.groups.pop() {
            None => false,
            Some(Group::Skip) => {
                self.skipping = self.skipping.saturating_sub(1);
                true
            }
            Some(Group::Flat(prev)) => {
                self.flat = prev;
                true
            }
            Some(Group::Muted) => {
                self.blend_suppressed = self.blend_suppressed.saturating_sub(1);
                true
            }
            Some(Group::Layer) => {
                if let Some(mut layer) = self.surfaces.pop() {
                    if let Some((filters, scale)) = layer.filter.take() {
                        filter::apply(&mut layer.pm, &filters, scale);
                    }
                    if let Some(((shape, outline), scale, (sx, sy))) = layer.clip_path.take() {
                        // Document px to the surface's pixels.
                        let ts = Transform::from_scale(scale, scale)
                            .pre_translate(-sx, -sy)
                            .post_translate(-(layer.ox as f32), -(layer.oy as f32));
                        shape.apply(&mut layer.pm, ts, &outline);
                    }
                    if let Some((layers, scale, (sx, sy))) = layer.mask.take() {
                        let ts = Transform::from_scale(scale, scale)
                            .pre_translate(-sx, -sy)
                            .post_translate(-(layer.ox as f32), -(layer.oy as f32));
                        let view = Rect {
                            x: layer.ox as f32 / scale + sx,
                            y: layer.oy as f32 / scale + sy,
                            width: layer.pm.width() as f32 / scale,
                            height: layer.pm.height() as f32 / scale,
                        };
                        mask::apply(&mut layer.pm, &layers, ts, view);
                    }
                    self.live_pixels = self
                        .live_pixels
                        .saturating_sub(u64::from(layer.pm.width()) * u64::from(layer.pm.height()));
                    let (parent, pox, poy) = self.target(main);
                    if let Some(c) = &layer.composite {
                        composite_transformed(parent, (pox, poy), &layer, c);
                        return true;
                    }
                    let paint = tiny_skia::PixmapPaint {
                        opacity: layer.opacity,
                        blend_mode: layer.blend,
                        quality: tiny_skia::FilterQuality::Nearest,
                    };
                    parent.draw_pixmap(
                        layer.ox - pox,
                        layer.oy - poy,
                        layer.pm.as_ref(),
                        &paint,
                        Transform::identity(),
                        None,
                    );
                }
                true
            }
        }
    }
}

/// The tiny-skia blend mode for a CSS `mix-blend-mode`.
fn blend_mode(m: lode_css::BlendMode) -> tiny_skia::BlendMode {
    use lode_css::BlendMode as M;
    use tiny_skia::BlendMode as B;
    match m {
        M::Normal => B::SourceOver,
        M::Multiply => B::Multiply,
        M::Screen => B::Screen,
        M::Overlay => B::Overlay,
        M::Darken => B::Darken,
        M::Lighten => B::Lighten,
        M::ColorDodge => B::ColorDodge,
        M::ColorBurn => B::ColorBurn,
        M::HardLight => B::HardLight,
        M::SoftLight => B::SoftLight,
        M::Difference => B::Difference,
        M::Exclusion => B::Exclusion,
        M::Hue => B::Hue,
        M::Saturation => B::Saturation,
        M::Color => B::Color,
        M::Luminosity => B::Luminosity,
        M::PlusLighter => B::Plus,
    }
}

/// Draws the surface of a transform group onto `parent` (whose origin is `origin` in main-frame
/// device px) through the group's matrix, limited to the clip that was open outside the group.
fn composite_transformed(parent: &mut Pixmap, origin: (i32, i32), layer: &Surface, c: &Composite) {
    let (matrix, aligned) = match c.kind {
        CompositeKind::Affine { matrix, aligned } => (matrix, aligned),
        CompositeKind::Projective { homography } => {
            composite_homography(parent, origin, layer, homography, c.clip);
            return;
        }
    };
    let ts = Transform::from_row(
        matrix.a as f32,
        matrix.b as f32,
        matrix.c as f32,
        matrix.d as f32,
        matrix.e as f32,
        matrix.f as f32,
    )
    .post_translate(-(origin.0 as f32), -(origin.1 as f32));
    let mask = match c.clip {
        None => None,
        Some(clip) => {
            let Some(r) = tiny_skia::Rect::from_ltrb(
                (clip.x0 - origin.0) as f32,
                (clip.y0 - origin.1) as f32,
                (clip.x1 - origin.0) as f32,
                (clip.y1 - origin.1) as f32,
            ) else {
                return;
            };
            let Some(mut mask) = Mask::new(parent.width(), parent.height()) else {
                return;
            };
            mask.fill_path(
                &PathBuilder::from_rect(r),
                FillRule::Winding,
                false,
                Transform::identity(),
            );
            Some(mask)
        }
    };
    let paint = tiny_skia::PixmapPaint {
        opacity: 1.0,
        blend_mode: tiny_skia::BlendMode::SourceOver,
        quality: if aligned {
            tiny_skia::FilterQuality::Nearest
        } else {
            tiny_skia::FilterQuality::Bilinear
        },
    };
    parent.draw_pixmap(
        layer.ox,
        layer.oy,
        layer.pm.as_ref(),
        &paint,
        ts,
        mask.as_ref(),
    );
}

/// Draws a projective transform group onto `parent` by sampling its surface at each destination
/// pixel centre through the inverse homography (bilinear on premultiplied RGBA), limited to the
/// clip outside the group and to the image of its surface. A source point on or behind the
/// viewer plane (`w <= 0`) paints nothing. Work is bounded by [`MAX_TRANSFORM_PIXELS`]
/// destination pixels: a larger result paints nothing.
fn composite_homography(
    parent: &mut Pixmap,
    origin: (i32, i32),
    layer: &Surface,
    homography: transform::Homography,
    clip: Option<IRect>,
) {
    let (sw, sh) = (layer.pm.width(), layer.pm.height());
    if sw == 0 || sh == 0 {
        return;
    }
    // Surface local pixels -> source device px (untransformed main-frame) -> main-frame dest px.
    let at = transform::Homography {
        m: [
            1.0,
            0.0,
            f64::from(layer.ox),
            0.0,
            1.0,
            f64::from(layer.oy),
            0.0,
            0.0,
            1.0,
        ],
    };
    let h = homography.compose(at);
    let Some(inv) = h.invert() else {
        return;
    };
    let (pw, ph) = (parent.width() as i32, parent.height() as i32);
    let (mut x0, mut y0) = (origin.0, origin.1);
    let (mut x1, mut y1) = (origin.0.saturating_add(pw), origin.1.saturating_add(ph));
    if let Some(c) = clip {
        (x0, y0, x1, y1) = (x0.max(c.x0), y0.max(c.y0), x1.min(c.x1), y1.min(c.y1));
    }
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    if let Some((a, b, c, d)) = h.bounds_of(0.0, 0.0, f64::from(sw), f64::from(sh)) {
        let snap = |v: f64| v.clamp(-1e9, 1e9) as i32;
        x0 = x0.max(snap(a.floor() - 1.0));
        y0 = y0.max(snap(b.floor() - 1.0));
        x1 = x1.min(snap(c.ceil() + 1.0));
        y1 = y1.min(snap(d.ceil() + 1.0));
    }
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let pixels = i64::from(x1 - x0).saturating_mul(i64::from(y1 - y0));
    if pixels <= 0 || pixels as u64 > MAX_TRANSFORM_PIXELS {
        return;
    }
    let (swu, shu) = (sw as usize, sh as usize);
    let pwu = parent.width() as usize;
    let src = layer.pm.data();
    let dst = parent.data_mut();
    let inv = inv.m;
    let (fw, fh) = (f64::from(sw), f64::from(sh));
    for dy in y0..y1 {
        for dx in x0..x1 {
            // Destination pixel centre, back through the inverse homography.
            let cx = f64::from(dx) + 0.5;
            let cy = f64::from(dy) + 0.5;
            let w = inv[6] * cx + inv[7] * cy + inv[8];
            if w <= 0.0 || !w.is_finite() {
                continue;
            }
            let ux = (inv[0] * cx + inv[1] * cy + inv[2]) / w;
            let uy = (inv[3] * cx + inv[4] * cy + inv[5]) / w;
            if !(ux >= 0.0 && ux <= fw && uy >= 0.0 && uy <= fh) {
                continue;
            }
            // Bilinear filter between pixel centres (`+0.5`), clamped to the surface edge.
            let fx = ux - 0.5;
            let fy = uy - 0.5;
            let (ix0, iy0) = (fx.floor(), fy.floor());
            let (tx, ty) = (fx - ix0, fy - iy0);
            let xa = ix0.clamp(0.0, (swu - 1) as f64) as usize;
            let xb = (ix0 + 1.0).clamp(0.0, (swu - 1) as f64) as usize;
            let ya = iy0.clamp(0.0, (shu - 1) as f64) as usize;
            let yb = (iy0 + 1.0).clamp(0.0, (shu - 1) as f64) as usize;
            let mut c = [0.0f64; 4];
            let w00 = (1.0 - tx) * (1.0 - ty);
            let w10 = tx * (1.0 - ty);
            let w01 = (1.0 - tx) * ty;
            let w11 = tx * ty;
            for (ch, v) in c.iter_mut().enumerate() {
                let p = |x: usize, y: usize| f64::from(src[(y * swu + x) * 4 + ch]);
                *v = p(xa, ya) * w00 + p(xb, ya) * w10 + p(xa, yb) * w01 + p(xb, yb) * w11;
                *v = v.clamp(0.0, 255.0);
            }
            let alpha = (c[3] / 255.0).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let row = (dy - origin.1) as usize;
            let col = (dx - origin.0) as usize;
            let i = (row * pwu + col) * 4;
            for (ch, s) in c.iter().enumerate() {
                let s = s.min(c[3]);
                let d = f64::from(dst[i + ch]);
                dst[i + ch] = (s + d * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// How to paint an item with device bounds `d` under an optional clip.
enum Place {
    /// Wholly outside the clip (or the surface): nothing to paint.
    Skip,
    /// Wholly inside: paint straight onto the target.
    Direct,
    /// Straddles a clip edge: paint onto a scratch pixmap covering this device region (inside
    /// the clip and the surface) and composite it.
    Scratch(IRect),
}

fn place(clip: Option<IRect>, d: DRect, surface: IRect) -> Place {
    let Some(c) = clip else {
        return Place::Direct;
    };
    if d.within(c) {
        return Place::Direct;
    }
    let Some(v) = d.clipped(c) else {
        return Place::Skip;
    };
    let region = IRect {
        x0: v.x0.floor() as i32,
        y0: v.y0.floor() as i32,
        x1: v.x1.ceil() as i32,
        y1: v.y1.ceil() as i32,
    }
    .intersect(c)
    .intersect(surface);
    if region.is_empty() {
        Place::Skip
    } else {
        Place::Scratch(region)
    }
}

/// Paints with `draw` (given the document-to-scratch transform) onto a scratch pixmap covering
/// `region` (main-frame device px) and composites it onto `target`, whose origin is (`ox`,
/// `oy`). Skipped if the scratch cannot be allocated.
fn scratch(
    target: &mut Pixmap,
    ox: i32,
    oy: i32,
    region: IRect,
    base_ts: Transform,
    draw: impl FnOnce(&mut Pixmap, Transform),
) {
    let Some(mut pm) = Pixmap::new(
        (region.x1 - region.x0) as u32,
        (region.y1 - region.y0) as u32,
    ) else {
        return;
    };
    draw(
        &mut pm,
        base_ts.post_translate(-(region.x0 as f32), -(region.y0 as f32)),
    );
    target.draw_pixmap(
        region.x0 - ox,
        region.y0 - oy,
        pm.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

/// The geometry of one [`DisplayItem::BoxShadow`].
struct Shadow {
    rect: Rect,
    widths: EdgeSizes,
    radii: CornerRadii,
    offset: Point,
    blur: f32,
    spread: f32,
    inset: bool,
}

/// `r` with every curved corner grown by `d` (shrunk when negative, to at most 0); corners
/// that are square stay square (CSS Backgrounds 3 §7.2).
fn grow_radii(r: CornerRadii, d: f32) -> CornerRadii {
    let g = |c: Radius| {
        if c.x > 0.0 && c.y > 0.0 {
            Radius {
                x: (c.x + d).max(0.0),
                y: (c.y + d).max(0.0),
                shape: c.shape,
            }
        } else {
            Radius::default()
        }
    };
    CornerRadii {
        top_left: g(r.top_left),
        top_right: g(r.top_right),
        bottom_right: g(r.bottom_right),
        bottom_left: g(r.bottom_left),
    }
}

/// Paints one box shadow onto `target` (whose origin is `origin` in main-frame device px)
/// within `region` (main-frame device px, already inside the clip and the surface).
///
/// An alpha mask of the shadow shape is rendered into a buffer padded by the blur reach, blurred
/// by three box passes (Gaussian of standard deviation `blur / 2` CSS px) and multiplied by the
/// clip shape (outside the border box for outer shadows, inside the padding box for inset ones),
/// then tinted with `color`. A shadow whose buffers would exceed [`MAX_SHADOW_PIXELS`] is
/// skipped.
fn draw_box_shadow(
    target: &mut Pixmap,
    origin: (i32, i32),
    region: IRect,
    base_ts: Transform,
    scale: f32,
    sh: &Shadow,
    color: Color,
) {
    let rect = sh.rect;
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    let blur = clean(sh.blur).clamp(0.0, MAX_SHADOW_BLUR);
    let offset = Point {
        x: clean(sh.offset.x),
        y: clean(sh.offset.y),
    };
    let spread = clean(sh.spread);
    let radii = sh.radii.scaled_to_fit(rect.width, rect.height);
    // The shape that casts the shadow (as a path) and the shape that confines it.
    let (shape, confine, outer) = if sh.inset {
        let w = sh.widths;
        let pad = Rect {
            x: rect.x + w.left,
            y: rect.y + w.top,
            width: rect.width - w.left - w.right,
            height: rect.height - w.top - w.bottom,
        };
        if !(pad.width > 0.0 && pad.height > 0.0) {
            return;
        }
        let hole = Rect {
            x: pad.x + offset.x + spread,
            y: pad.y + offset.y + spread,
            width: pad.width - 2.0 * spread,
            height: pad.height - 2.0 * spread,
        };
        let pad_radii = radii.inset(w);
        let hole_path = (hole.width > 0.0 && hole.height > 0.0)
            .then(|| rounded_rect_path(hole, &grow_radii(pad_radii, -spread)))
            .flatten();
        (hole_path, rounded_rect_path(pad, &pad_radii), false)
    } else {
        let cast = Rect {
            x: rect.x + offset.x - spread,
            y: rect.y + offset.y - spread,
            width: rect.width + 2.0 * spread,
            height: rect.height + 2.0 * spread,
        };
        if !(cast.width > 0.0 && cast.height > 0.0) {
            return;
        }
        (
            rounded_rect_path(cast, &grow_radii(radii, spread)),
            rounded_rect_path(rect, &radii),
            true,
        )
    };
    let Some(confine) = confine else {
        return;
    };
    if outer && shape.is_none() {
        return;
    }
    let blur_radii = box_blur_radii(blur / 2.0 * scale);
    let pad = blur_radii.iter().sum::<usize>() as i64;
    let (rw, rh) = (
        i64::from(region.x1 - region.x0),
        i64::from(region.y1 - region.y0),
    );
    let (pw, ph) = (rw + 2 * pad, rh + 2 * pad);
    if rw <= 0 || rh <= 0 || (pw as u64).saturating_mul(ph as u64) > MAX_SHADOW_PIXELS {
        return;
    }
    let (rw, rh, pw, ph, pad) = (
        rw as usize,
        rh as usize,
        pw as usize,
        ph as usize,
        pad as usize,
    );
    // Alpha of the shadow shape over the padded region (inset: everything outside the hole).
    let Some(mut mask) = Mask::new(pw as u32, ph as u32) else {
        return;
    };
    let padded_ts = base_ts.post_translate(
        -(region.x0 as f32) + pad as f32,
        -(region.y0 as f32) + pad as f32,
    );
    if let Some(path) = &shape {
        mask.fill_path(path, FillRule::Winding, true, padded_ts);
    }
    if !outer {
        mask.invert();
    }
    if blur_radii.iter().any(|&r| r > 0) {
        let mut tmp = vec![0u8; pw * ph];
        for r in blur_radii.into_iter().filter(|&r| r > 0) {
            box_blur_h(mask.data(), &mut tmp, pw, ph, r);
            box_blur_v(&tmp, mask.data_mut(), pw, ph, r);
        }
    }
    let Some(mut confined) = Mask::new(rw as u32, rh as u32) else {
        return;
    };
    confined.fill_path(
        &confine,
        FillRule::Winding,
        true,
        base_ts.post_translate(-(region.x0 as f32), -(region.y0 as f32)),
    );
    let Some(mut out) = Pixmap::new(rw as u32, rh as u32) else {
        return;
    };
    let (m, c) = (mask.data(), confined.data());
    let ca = u32::from(color.a);
    for (y, row) in out.data_mut().chunks_exact_mut(rw * 4).enumerate() {
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let conf = u32::from(c[y * rw + x]);
            let conf = if outer { 255 - conf } else { conf };
            let a = u32::from(m[(y + pad) * pw + x + pad]) * conf / 255 * ca / 255;
            let ch = |v: u8| (u32::from(v) * a / 255) as u8;
            px.copy_from_slice(&[ch(color.r), ch(color.g), ch(color.b), a as u8]);
        }
    }
    target.draw_pixmap(
        region.x0 - origin.0,
        region.y0 - origin.1,
        out.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

/// A [`DisplayItem::TextShadow`] to draw.
struct TextShadowDraw<'a> {
    stroke_width: f32,
    run: &'a GlyphRun<'a>,
    lines: &'a [Rect],
    offset: Point,
    blur: f32,
}

/// Paints one text shadow onto `target` (whose origin is `origin` in main-frame device px)
/// within `region` (main-frame device px, already inside the clip and the surface).
///
/// The glyphs and decoration lines, moved by the offset, are rendered into an alpha mask
/// padded by the blur reach, blurred like a box shadow and tinted with `color`. The mask
/// covers only `region`, the visible part of the shadow's bounds; a shadow whose mask would
/// exceed [`MAX_SHADOW_PIXELS`] is skipped.
#[allow(clippy::too_many_arguments)]
fn draw_text_shadow(
    target: &mut Pixmap,
    origin: (i32, i32),
    region: IRect,
    base_ts: Transform,
    scale: f32,
    sh: &TextShadowDraw<'_>,
    color: Color,
    cache: &mut GlyphCache,
    fonts: &lode_text::FontContext,
) {
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    let blur = clean(sh.blur).clamp(0.0, MAX_SHADOW_BLUR);
    let (dx, dy) = (clean(sh.offset.x), clean(sh.offset.y));
    let blur_radii = box_blur_radii(blur / 2.0 * scale);
    let pad = blur_radii.iter().sum::<usize>() as i64;
    let (rw, rh) = (
        i64::from(region.x1 - region.x0),
        i64::from(region.y1 - region.y0),
    );
    let (pw, ph) = (rw + 2 * pad, rh + 2 * pad);
    if rw <= 0 || rh <= 0 || (pw as u64).saturating_mul(ph as u64) > MAX_SHADOW_PIXELS {
        return;
    }
    let (rw, rh, pw, ph, pad) = (
        rw as usize,
        rh as usize,
        pw as usize,
        ph as usize,
        pad as usize,
    );
    let Some(mut mask) = Mask::new(pw as u32, ph as u32) else {
        return;
    };
    let ts = base_ts
        .post_translate(
            -(region.x0 as f32) + pad as f32,
            -(region.y0 as f32) + pad as f32,
        )
        .pre_translate(dx, dy);
    let run = sh.run;
    let mut pen = 0.0f32;
    // Bitmap glyphs cast the shadow of their alpha, gathered here first.
    let mut bitmaps: Option<Pixmap> = None;
    for (index, g) in run.glyphs.iter().enumerate() {
        if fonts.has_glyph_bitmap(g.font, g.glyph_id) {
            if bitmaps.is_none() {
                bitmaps = Pixmap::new(pw as u32, ph as u32);
            }
            if let Some(surface) = bitmaps.as_mut() {
                let mut draw = run.bitmap(ts, g, pen, index, fonts);
                draw.opacity = 1.0;
                draw.draw(surface, fonts);
            }
            pen += g.x_advance;
            continue;
        }
        for glyph in outline_ids(fonts, g) {
            let Some(path) = cached_glyph_path(cache, fonts, g.font, glyph, run.size, run.skew)
            else {
                continue;
            };
            let transform = run.glyph_transform(ts, g, pen, index, fonts);
            mask.fill_path(&path, FillRule::Winding, true, transform);
            if sh.stroke_width > 0.
                && let Some(outline) = path.stroke(
                    &tiny_skia::Stroke {
                        width: sh.stroke_width.min(lode_css::MAX_TEXT_STROKE_WIDTH),
                        ..Default::default()
                    },
                    scale,
                )
            {
                mask.fill_path(&outline, FillRule::Winding, true, transform);
            }
        }
        pen += g.x_advance;
    }
    if let Some(surface) = &bitmaps {
        color_bitmap::add_alpha(mask.data_mut(), surface);
    }
    for l in sh.lines {
        if let Some(r) = tiny_skia::Rect::from_xywh(l.x, l.y, l.width, l.height) {
            mask.fill_path(&PathBuilder::from_rect(r), FillRule::Winding, true, ts);
        }
    }
    if blur_radii.iter().any(|&r| r > 0) {
        let mut tmp = vec![0u8; pw * ph];
        for r in blur_radii.into_iter().filter(|&r| r > 0) {
            box_blur_h(mask.data(), &mut tmp, pw, ph, r);
            box_blur_v(&tmp, mask.data_mut(), pw, ph, r);
        }
    }
    let Some(mut out) = Pixmap::new(rw as u32, rh as u32) else {
        return;
    };
    let m = mask.data();
    let ca = u32::from(color.a);
    for (y, row) in out.data_mut().chunks_exact_mut(rw * 4).enumerate() {
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let a = u32::from(m[(y + pad) * pw + x + pad]) * ca / 255;
            let ch = |v: u8| (u32::from(v) * a / 255) as u8;
            px.copy_from_slice(&[ch(color.r), ch(color.g), ch(color.b), a as u8]);
        }
    }
    target.draw_pixmap(
        region.x0 - origin.0,
        region.y0 - origin.1,
        out.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

/// At most this many repeats of a gradient image are painted for one
/// [`DisplayItem::Gradient`] (more are only needed for small `background-size`s or a border
/// far wider than the padding box); beyond it only the first tile (the one at the
/// `background-position`) paints.
pub const MAX_GRADIENT_TILES: usize = 64;

/// Most tiles of one `url()` background layer painted one by one (only `background-repeat:
/// space` needs that; `repeat` and `round` use one repeating shader). A layer that would need
/// more paints only its first tile.
pub const MAX_BACKGROUND_IMAGE_TILES: usize = 10_000;

/// How a [`DisplayItem::Gradient`]'s tile repeats: tile `(c, r)` is the first tile moved by
/// `(c * step_x, r * step_y)`; without `repeat_x` / `repeat_y` only column / row 0 exists.
/// `step` equals the tile size for `repeat` and `round`, and exceeds it for `space`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Tiling {
    pub step_x: f32,
    pub step_y: f32,
    pub repeat_x: bool,
    pub repeat_y: bool,
}

impl Tiling {
    /// Edge to edge in both directions.
    pub fn both(tile: Rect) -> Tiling {
        Tiling {
            step_x: tile.width,
            step_y: tile.height,
            repeat_x: true,
            repeat_y: true,
        }
    }
}

/// A [`DisplayItem::Gradient`] to draw; `flat` is the opacity of the flat layer it is in.
struct GradientDraw<'a> {
    rect: Rect,
    tile: Rect,
    tiling: Tiling,
    radii: &'a CornerRadii,
    shape: GradientShape,
    repeat: bool,
    stops: &'a [ColorStop],
    flat: f32,
    /// Most tiles painted; beyond it only the first tile paints.
    max_tiles: usize,
    /// Whole-device-pixel snapping of each tile's area (the rasterizer passes the frame's; a
    /// mask layer's gradient is not a box edge and passes `None`).
    snap: Option<Snap>,
}

impl GradientDraw<'_> {
    /// Fills the painting area `rect` with the tiled gradient image. Skips anything that is
    /// not finite (tiny-skia's rasterizer can panic on it).
    fn draw(&self, pm: &mut Pixmap, ts: Transform) {
        let (rect, tile, tg) = (self.rect, self.tile, self.tiling);
        let finite = [
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            tile.x,
            tile.y,
            tile.width,
            tile.height,
            tg.step_x,
            tg.step_y,
        ]
        .iter()
        .all(|v| v.is_finite())
            && self.shape.is_finite();
        if !finite
            || !(tile.width > 0.0 && tile.height > 0.0 && rect.width > 0.0 && rect.height > 0.0)
            || !(tg.step_x > 0.0 && tg.step_y > 0.0)
        {
            return;
        }
        // Tile indices (column, row) that overlap the painting area.
        let span = |origin: f32, size: f32, step: f32, repeat: bool, lo: f32, len: f32| {
            if !repeat {
                return (0.0, 1.0);
            }
            let a = ((lo - origin - size) / step).floor() + 1.0;
            let b = ((lo + len - origin) / step).ceil();
            (a, b.max(a + 1.0))
        };
        let (c0, c1) = span(
            tile.x,
            tile.width,
            tg.step_x,
            tg.repeat_x,
            rect.x,
            rect.width,
        );
        let (r0, r1) = span(
            tile.y,
            tile.height,
            tg.step_y,
            tg.repeat_y,
            rect.y,
            rect.height,
        );
        let count = (c1 - c0) * (r1 - r0);
        let (cols, rows) = if count <= self.max_tiles as f32 {
            ((c0, c1), (r0, r1))
        } else {
            ((0.0, 1.0), (0.0, 1.0))
        };
        let mask = if self.radii.is_zero() {
            None
        } else {
            let Some(path) = rounded_rect_path(rect, self.radii) else {
                return;
            };
            let Some(mut m) = Mask::new(pm.width(), pm.height()) else {
                return;
            };
            m.fill_path(&path, FillRule::Winding, true, ts);
            Some(m)
        };
        let stops: Vec<tiny_skia::GradientStop> = self
            .stops
            .iter()
            .map(|s| {
                let c = fade(s.color, self.flat);
                tiny_skia::GradientStop::new(
                    s.offset,
                    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a),
                )
            })
            .collect();
        let mode = if self.repeat {
            tiny_skia::SpreadMode::Repeat
        } else {
            tiny_skia::SpreadMode::Pad
        };
        let pt = |p: Point| tiny_skia::Point::from_xy(p.x, p.y);
        let mut c = cols.0;
        while c < cols.1 {
            let mut r = rows.0;
            while r < rows.1 {
                let (dx, dy) = (c * tg.step_x, r * tg.step_y);
                let (x0, y0) = ((tile.x + dx).max(rect.x), (tile.y + dy).max(rect.y));
                let x1 = (tile.x + dx + tile.width).min(rect.x + rect.width);
                let y1 = (tile.y + dy + tile.height).min(rect.y + rect.height);
                r += 1.0;
                let (x0, y0, x1, y1) = match self.snap {
                    Some(snap) => {
                        // A tile narrower than half a device pixel grows to one: it is kept
                        // inside the painting area.
                        let part = Rect {
                            x: x0,
                            y: y0,
                            width: x1 - x0,
                            height: y1 - y0,
                        };
                        let Some(a) = snap.tile_part(part, tile) else {
                            continue;
                        };
                        (
                            a.x.max(rect.x),
                            a.y.max(rect.y),
                            (a.x + a.width).min(rect.x + rect.width),
                            (a.y + a.height).min(rect.y + rect.height),
                        )
                    }
                    None => (x0, y0, x1, y1),
                };
                let Some(area) = tiny_skia::Rect::from_ltrb(x0, y0, x1, y1) else {
                    continue;
                };
                if let GradientShape::Conic {
                    center,
                    from,
                    period,
                } = self.shape.translated(dx, dy)
                {
                    let origin = Point {
                        x: tile.x + dx,
                        y: tile.y + dy,
                    };
                    self.draw_conic(pm, ts, mask.as_ref(), area, (center, from, period), origin);
                    continue;
                }
                let shader = match self.shape.translated(dx, dy) {
                    GradientShape::Linear { start, end } => tiny_skia::LinearGradient::new(
                        pt(start),
                        pt(end),
                        stops.clone(),
                        mode,
                        Transform::identity(),
                    ),
                    GradientShape::Radial { center, rx, ry } => {
                        // A circle of radius `rx`, squashed vertically about the centre.
                        let k = ry / rx;
                        tiny_skia::RadialGradient::new(
                            pt(center),
                            0.0,
                            pt(center),
                            rx,
                            stops.clone(),
                            mode,
                            Transform::from_row(1.0, 0.0, 0.0, k, 0.0, center.y * (1.0 - k)),
                        )
                    }
                    GradientShape::Conic { .. } => None,
                };
                let Some(shader) = shader else {
                    continue;
                };
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                };
                pm.fill_rect(area, &paint, ts, mask.as_ref());
            }
            c += 1.0;
        }
    }

    /// Paints a conic gradient over `area` (user space): tiny-skia has no sweep shader, so the
    /// colour of each device pixel in the area's bounding box (clipped to the surface, so the
    /// work is bounded by the surface size) is computed from its angle around the centre into
    /// a scratch pixmap, which then fills `area` as a pattern (anti-aliased edges, rounded
    /// corner `mask`). `origin` is the top-left corner of the tile being painted.
    fn draw_conic(
        &self,
        pm: &mut Pixmap,
        ts: Transform,
        mask: Option<&Mask>,
        area: tiny_skia::Rect,
        (center, from, period): (Point, f32, f32),
        origin: Point,
    ) {
        let Some(inv) = ts.invert() else { return };
        let mut corners = [
            tiny_skia::Point::from_xy(area.left(), area.top()),
            tiny_skia::Point::from_xy(area.right(), area.top()),
            tiny_skia::Point::from_xy(area.left(), area.bottom()),
            tiny_skia::Point::from_xy(area.right(), area.bottom()),
        ];
        ts.map_points(&mut corners);
        let lo = |f: fn(&tiny_skia::Point) -> f32| corners.iter().map(f).fold(f32::MAX, f32::min);
        let hi = |f: fn(&tiny_skia::Point) -> f32| corners.iter().map(f).fold(f32::MIN, f32::max);
        let x0 = lo(|p| p.x).floor().max(0.0);
        let y0 = lo(|p| p.y).floor().max(0.0);
        let x1 = hi(|p| p.x).ceil().min(pm.width() as f32);
        let y1 = hi(|p| p.y).ceil().min(pm.height() as f32);
        if !(x1 > x0 && y1 > y0) {
            return;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let Some(mut img) = Pixmap::new(w, h) else {
            return;
        };
        // Stops as straight RGBA floats, with the layer's opacity applied.
        let stops: Vec<(f32, [f32; 4])> = self
            .stops
            .iter()
            .map(|s| {
                let c = fade(s.color, self.flat);
                (
                    s.offset,
                    [
                        f32::from(c.r),
                        f32::from(c.g),
                        f32::from(c.b),
                        f32::from(c.a),
                    ],
                )
            })
            .collect();
        let (cx, cy) = (center.x - origin.x, center.y - origin.y);
        let from_turns = from / 360.0;
        let period = if period > 0.0 { period } else { 1.0 };
        let width = w as usize;
        for (row, line) in img.pixels_mut().chunks_mut(width).enumerate() {
            let dy = y0 + row as f32 + 0.5;
            for (col, px) in line.iter_mut().enumerate() {
                let dx = x0 + col as f32 + 0.5;
                let ux = inv.sx * dx + inv.kx * dy + inv.tx - origin.x;
                let uy = inv.ky * dx + inv.sy * dy + inv.ty - origin.y;
                let turns = (ux - cx).atan2(cy - uy) / std::f32::consts::TAU - from_turns;
                let u = (turns.rem_euclid(1.0) / period).rem_euclid(1.0);
                *px = gradient::conic_pixel(&stops, u);
            }
        }
        let shader = tiny_skia::Pattern::new(
            img.as_ref(),
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Nearest,
            1.0,
            Transform::from_translate(x0, y0).post_concat(inv),
        );
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        pm.fill_rect(area, &paint, ts, mask);
    }
}

/// Glyph paths by (font, glyph, size bits, skew bits): a sheared glyph is a different path.
type GlyphCache = HashMap<(FontId, u16, u32, u32), Option<Path>>;

/// A COLR base glyph may have no monochrome outline. Use the same
/// bounded layer list as fill, keeping one advance for the whole glyph.
fn outline_ids(
    fonts: &lode_text::FontContext,
    g: &ShapedGlyph,
) -> impl Iterator<Item = u16> + use<> {
    let layers = fonts.color_layers(g.font, g.glyph_id);
    let mono = layers.is_none().then_some(g.glyph_id);
    mono.into_iter()
        .chain(layers.into_iter().flatten().map(|layer| layer.glyph_id))
}

/// A shaped run to draw.
struct GlyphRun<'a> {
    origin: Point,
    size: f32,
    glyphs: &'a [ShapedGlyph],
    skew: f32,
    /// A vertical run: per-glyph orientation and the column centre.
    vertical: Option<&'a lode_layout::VerticalText>,
    /// The font palette for COLR v0 colour glyphs; `None` draws the monochrome outlines only
    /// (text shadows).
    palette: Option<&'a lode_css::ResolvedFontPalette>,
    /// The text colour after the element opacity and fade (`currentColor` layers use it, and a
    /// transparent tint skips the monochrome glyphs and fades every layer to nothing).
    tint: Color,
}

/// The outline of `glyph` at `size` px, sheared by `skew`, from the cache.
fn cached_glyph_path(
    cache: &mut GlyphCache,
    fonts: &lode_text::FontContext,
    font: FontId,
    glyph: u16,
    size: f32,
    skew: f32,
) -> Option<Path> {
    let key = (font, glyph, size.to_bits(), skew.to_bits());
    cache
        .entry(key)
        .or_insert_with(|| glyph_path(fonts, font, glyph, size, skew))
        .clone()
}

impl GlyphRun<'_> {
    fn draw(
        &self,
        target: &mut Pixmap,
        ts: Transform,
        paint: &Paint<'_>,
        cache: &mut GlyphCache,
        fonts: &lode_text::FontContext,
    ) {
        let mut pen = 0.0f32;
        // Resolved CPAL palettes by font id: a run can mix the requested face and fallback
        // faces, each with its own palette.
        let mut palettes: HashMap<FontId, Option<lode_text::ColorPalette>> = HashMap::new();
        for (i, g) in self.glyphs.iter().enumerate() {
            // A COLR v0 colour glyph: fill its layer outlines with the palette colours over
            // each other, in order. A glyph the face has no COLR layers for (or a face with no
            // CPAL table) is drawn with its monochrome outline below.
            if let Some(sel) = self.palette {
                let base = match sel.base {
                    lode_css::BasePalette::Light => lode_text::PaletteBase::Light,
                    lode_css::BasePalette::Dark => lode_text::PaletteBase::Dark,
                    lode_css::BasePalette::Index(0) => lode_text::PaletteBase::Default,
                    lode_css::BasePalette::Index(n) => lode_text::PaletteBase::Index(n),
                };
                let cpal = palettes.entry(g.font).or_insert_with(|| {
                    let overrides: Vec<(u32, [u8; 4])> = sel
                        .overrides
                        .iter()
                        .map(|&(i, c)| (i, [c.r, c.g, c.b, c.a]))
                        .collect();
                    fonts.color_palette(g.font, base, &overrides)
                });
                if let Some(cpal) = cpal.as_ref()
                    && let Some(layers) = fonts.color_layers(g.font, g.glyph_id)
                {
                    let tint = self.tint;
                    for layer in &layers {
                        let Some(path) = cached_glyph_path(
                            cache,
                            fonts,
                            g.font,
                            layer.glyph_id,
                            self.size,
                            self.skew,
                        ) else {
                            continue;
                        };
                        let rgba = if layer.palette_index == 0xFFFF {
                            // `currentColor`: the text colour, already faded.
                            tint
                        } else {
                            let Some([r, g, b, a]) = cpal.color(layer.palette_index) else {
                                continue;
                            };
                            // The element opacity (folded into the tint's alpha) scales the
                            // palette entry's own alpha.
                            let a = (u16::from(a) * u16::from(tint.a) + 127) / 255;
                            Color {
                                r,
                                g,
                                b,
                                a: a as u8,
                            }
                        };
                        if rgba.a == 0 {
                            continue;
                        }
                        self.fill(target, ts, &path, &paint_for(rgba), g, pen, i, fonts);
                    }
                    pen += g.x_advance;
                    continue;
                }
            }
            // A colour bitmap glyph: the image, faded by the text colour's alpha.
            let bitmap = self.bitmap(ts, g, pen, i, fonts);
            if bitmap.draw(target, fonts) {
                pen += g.x_advance;
                continue;
            }
            let path = cached_glyph_path(cache, fonts, g.font, g.glyph_id, self.size, self.skew);
            let Some(path) = path else {
                pen += g.x_advance;
                continue;
            };
            if self.tint.a != 0 {
                self.fill(target, ts, &path, paint, g, pen, i, fonts);
            }
            pen += g.x_advance;
        }
    }

    /// Strokes the glyph outlines of the run: every glyph outline is stroked `width` CSS px
    /// wide, centred on the outline, in `paint` (a zero or non-finite width draws nothing).
    /// The outlines come from the same cache as [`Self::draw`]; glyphs without an outline are
    /// skipped. Only monochrome outlines are stroked.
    fn stroke(
        &self,
        target: &mut Pixmap,
        ts: Transform,
        paint: &Paint<'_>,
        cache: &mut GlyphCache,
        fonts: &lode_text::FontContext,
        width: f32,
    ) {
        if !(width.is_finite() && width > 0.0) {
            return;
        }
        let stroke = tiny_skia::Stroke {
            width,
            ..tiny_skia::Stroke::default()
        };
        let mut pen = 0.0f32;
        for (i, g) in self.glyphs.iter().enumerate() {
            for glyph in outline_ids(fonts, g) {
                let Some(path) =
                    cached_glyph_path(cache, fonts, g.font, glyph, self.size, self.skew)
                else {
                    continue;
                };
                self.draw_path(
                    target,
                    ts,
                    &path,
                    g,
                    pen,
                    i,
                    fonts,
                    |target, path, transform| {
                        target.stroke_path(path, paint, &stroke, transform, None);
                    },
                );
            }
            pen += g.x_advance;
        }
    }

    /// Fills `path` at the pen position of glyph `g` (`index` in the run).
    #[allow(clippy::too_many_arguments)]
    fn fill(
        &self,
        target: &mut Pixmap,
        ts: Transform,
        path: &Path,
        paint: &Paint<'_>,
        g: &ShapedGlyph,
        pen: f32,
        index: usize,
        fonts: &lode_text::FontContext,
    ) {
        self.draw_path(
            target,
            ts,
            path,
            g,
            pen,
            index,
            fonts,
            |target, path, transform| {
                target.fill_path(path, paint, FillRule::Winding, transform, None);
            },
        );
    }

    /// Calls `draw` with the transform that places `path` at the pen position of glyph `g`
    /// (`index` in the run): a horizontal run, an upright glyph of a vertical column, or a
    /// sideways glyph rotated 90° clockwise.
    #[allow(clippy::too_many_arguments)]
    fn draw_path(
        &self,
        target: &mut Pixmap,
        ts: Transform,
        path: &Path,
        g: &ShapedGlyph,
        pen: f32,
        index: usize,
        fonts: &lode_text::FontContext,
        mut draw: impl FnMut(&mut Pixmap, &Path, Transform),
    ) {
        draw(target, path, self.glyph_transform(ts, g, pen, index, fonts));
    }

    /// The bitmap draw of glyph `g` (`index` in the run) at its pen position.
    fn bitmap(
        &self,
        ts: Transform,
        g: &ShapedGlyph,
        pen: f32,
        index: usize,
        fonts: &lode_text::FontContext,
    ) -> color_bitmap::BitmapDraw {
        color_bitmap::BitmapDraw {
            font: g.font,
            glyph: g.glyph_id,
            size: self.size,
            skew: self.skew,
            ts: self.glyph_transform(ts, g, pen, index, fonts),
            opacity: f32::from(self.tint.a) / 255.0,
        }
    }

    fn glyph_transform(
        &self,
        ts: Transform,
        g: &ShapedGlyph,
        pen: f32,
        index: usize,
        fonts: &lode_text::FontContext,
    ) -> Transform {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        match self.vertical {
            None => {
                let x = self.origin.x + pen + g.x_offset;
                let y = self.origin.y - g.y_offset;
                ts.pre_translate(x, y)
            }
            Some(v) if v.combined.is_some() => {
                // `text-combine-upright: all`: the run is drawn horizontally, scaled to fit one
                // em of the column, centred across the column and in the one-em cell.
                let s = v.combined.unwrap_or(1.0);
                let (before, cell) = v.combined_cell;
                let own: f32 = self.glyphs.iter().map(|g| g.x_advance).sum();
                let total = if cell > 0.0 { cell } else { own } * s;
                let left = v.center - 0.5 * total;
                let m = fonts.metrics(g.font, self.size);
                let baseline = self.origin.y + 0.5 * self.size + 0.5 * (m.ascent - m.descent) * s;
                let x = left + (before + pen + g.x_offset) * s;
                let y = baseline - g.y_offset * s;
                let transform = Transform::from_row(s, 0.0, 0.0, s, clean(x), clean(y));
                ts.pre_concat(transform)
            }
            Some(v) if v.upright.get(index).copied().unwrap_or(false) => {
                // Upright: centred in the column and in the glyph's advance slot.
                let m = fonts.metrics(g.font, self.size);
                let slot = g.x_advance;
                let total = m.ascent + m.descent;
                let baseline = self.origin.y + pen + 0.5 * (slot - total) + m.ascent;
                let x = v.center - 0.5 * g.x_advance + g.x_offset;
                let y = baseline - g.y_offset;
                ts.pre_translate(clean(x), clean(y))
            }
            Some(_) => {
                // Sideways: rotated 90° clockwise, advancing down the column.
                let bx = self.origin.x + g.y_offset;
                let by = self.origin.y + pen + g.x_offset;
                let m = Transform::from_row(0.0, 1.0, -1.0, 0.0, clean(bx), clean(by));
                ts.pre_concat(m)
            }
        }
    }
}

fn draw_bullet(pm: &mut Pixmap, ts: Transform, shape: BulletShape, rect: Rect, color: Color) {
    if !(rect.width > 0.0 && rect.height > 0.0) {
        return;
    }
    let paint = paint_for(color);
    let (cx, cy) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let r = rect.width.min(rect.height) / 2.0;
    match shape {
        BulletShape::Disc => {
            if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
                pm.fill_path(&p, &paint, FillRule::Winding, ts, None);
            }
        }
        BulletShape::Circle => {
            // A ring of one pixel inside the bounds.
            let line = r.min(1.0);
            if let Some(p) = PathBuilder::from_circle(cx, cy, r - line / 2.0) {
                let stroke = Stroke {
                    width: line,
                    ..Stroke::default()
                };
                pm.stroke_path(&p, &paint, &stroke, ts, None);
            }
        }
        BulletShape::Square => {
            if let Some(r) = tiny_skia::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) {
                pm.fill_rect(r, &paint, ts, None);
            }
        }
    }
}

/// Rasterizes the document region starting at the origin into a
/// `width` x `height` device-pixel image; `scale` = device pixels per CSS px.
/// Equivalent to [`rasterize_viewport`] with a scroll of (0, 0).
pub fn rasterize(
    list: &DisplayList,
    fonts: &lode_text::FontContext,
    width: u32,
    height: u32,
    scale: f32,
) -> Image {
    rasterize_viewport(list, fonts, width, height, scale, Point { x: 0.0, y: 0.0 })
}

/// Whether the span `[a0, a1]` can intersect `[v0, v1]`. NaN bounds are
/// treated as visible (never culled), matching the unculled behaviour.
fn overlaps(a0: f32, a1: f32, v0: f32, v1: f32) -> bool {
    !(a1 < v0 || a0 > v1)
}

/// The area of the topmost hit target at a point; see [`HitMap::hit`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct HitRegion {
    /// The element the area belongs to, or the text node of a text fragment (its parent element
    /// is the target).
    pub node: lode_dom::NodeId,
    /// The area: a box's border box, an inline element's fragment, or the line slice of a text
    /// fragment. In document px, except inside a transformed element, where it is in that
    /// element's local (untransformed) coordinates: the query point is mapped through the inverse
    /// of the transforms before it is compared with it, so `point - rect.origin` is the position
    /// within the box as the element itself sees it.
    pub rect: Rect,
    /// The queried point in the same space as `rect` (the document point outside transforms).
    pub point: Point,
}

/// Hit targets in paint order, for [`HitMap::hit`].
///
/// Built together with the display list by [`build_display_list_with_hits`]: every visible box
/// contributes its border box (rounded by `border-radius`), every inline element fragment and
/// every visible text fragment (the fragment's width by its line box's height) contributes its
/// area, in the order the display list paints them, between the same `PushClip`/`PopClip` pairs.
/// Box shadows, outlines, list markers and `visibility: hidden` content are not targets.
/// An `opacity: 0` subtree remains hittable even without painted pixels. A query uses a
/// [`DisplayIndex`] over the targets, so it costs `O(log n + k + c)` for `k` targets on the
/// point's horizontal line and `c` clips. The map holds one target per box or fragment, so it
/// is bounded by the layout tree.
///
/// Transforms: a `transform` group is recorded as `PushTransform`/`PopTransform` (bounds: the
/// extent of its targets in local space) even if there is no visible ink. A query
/// maps the point through the inverse matrix on entering a group, so its targets and the clips
/// inside it are tested in local coordinates, while clips opened outside it are tested against the
/// outer point. A group whose matrix is not invertible is not hittable.
#[derive(Clone, Debug)]
pub struct HitMap {
    motion: Vec<Candidate>,
    list: DisplayList,
    owners: Vec<Option<lode_dom::NodeId>>,
    index: DisplayIndex,
    /// Where the stacking contexts are in the display list and here (see [`repaint_boxes`]).
    spots: Vec<spots::Spot>,
    /// Whether a context paints boxes that are elsewhere in the tree.
    adopts: bool,
    /// The boxes that were painted again and have a spot for their own items since.
    wanted: Vec<spots::Of>,
}

impl Default for HitMap {
    fn default() -> HitMap {
        HitMap::new(Vec::new(), Vec::new())
    }
}

impl HitMap {
    fn new(items: Vec<DisplayItem>, owners: Vec<Option<lode_dom::NodeId>>) -> HitMap {
        let list = DisplayList {
            background: Color::TRANSPARENT,
            items,
        };
        let index = DisplayIndex::build(&list);
        HitMap {
            motion: Vec::new(),
            list,
            owners,
            index,
            spots: Vec::new(),
            adopts: false,
            wanted: Vec::new(),
        }
    }

    /// The topmost target at the document point `(x, y)` (the last one painted that contains it
    /// and lies inside every clip around it), if any. Edges are half-open: the top and left edge
    /// belong to a box, the bottom and right edge do not. A rounded corner excludes the points
    /// outside its ellipse. Clips are rectangular, as when painting.
    pub fn hit(&self, x: f32, y: f32) -> Option<HitRegion> {
        self.hit_scrolled(x, y, Point::default())
    }

    /// [`HitMap::hit`] for a page scrolled by `scroll` (CSS px): `(x, y)` is still the document
    /// point (the viewport point plus the scroll), and the targets of `position: fixed` boxes,
    /// which sit at their viewport positions, are tested at `(x, y)` minus the scroll. A
    /// non-finite scroll component counts as 0, as when rasterizing. The returned `rect` and
    /// `point` of such a target are in the box's own (unscrolled layout) coordinates.
    pub fn hit_scrolled(&self, x: f32, y: f32, scroll: Point) -> Option<HitRegion> {
        let mut top = None;
        self.visit_hits(x, y, scroll, |hit| top = hit);
        top
    }

    /// All hit owners in front-to-back paint order, including repeated fragments.
    pub fn hit_stack_scrolled(&self, x: f32, y: f32, scroll: Point) -> Vec<lode_dom::NodeId> {
        let mut hits = vec![];
        self.visit_hits(x, y, scroll, |hit| {
            if let Some(h) = hit {
                hits.push(h.node)
            }
        });
        hits.reverse();
        hits
    }

    fn visit_hits(&self, x: f32, y: f32, scroll: Point, mut visit: impl FnMut(Option<HitRegion>)) {
        if !(x.is_finite() && y.is_finite()) {
            return;
        }
        let sx = if scroll.x.is_finite() { scroll.x } else { 0.0 };
        let sy = if scroll.y.is_finite() { scroll.y } else { 0.0 };
        let q = self.index.query(y, y);
        // Query points, innermost last: the document point, then one per open transform group
        // (`None` for a group that cannot be hit).
        let mut points: Vec<Option<(f32, f32)>> = vec![Some((x, y))];
        // The scroll offset each open sticky or scroll group's sticky groups take their shift
        // at, innermost last: a scroll group's own offset (its scrollport moves with it), less
        // what the sticky groups inside it moved (a group inside another moves relative to it,
        // `StickyShift::own`); the page's outside every scroll group.
        let mut bases: Vec<f32> = Vec::new();
        // Clips we are inside of (`depth`) and clips whose rectangle misses the point (`out`).
        let (mut depth, mut out) = (0usize, 0usize);
        // The clip state outside each open fixed group, which the group does not see.
        let mut fixed: Vec<(usize, usize)> = Vec::new();
        for &i in &q.items {
            let i = i as usize;
            let point = points.last().copied().flatten();
            match &self.list.items[i] {
                DisplayItem::PushFixed => {
                    fixed.push((depth, out));
                    (depth, out) = (0, 0);
                    points.push(point.map(|(px, py)| (px - sx, py - sy)));
                }
                DisplayItem::PopFixed => {
                    if let Some(outer) = fixed.pop() {
                        (depth, out) = outer;
                        if points.len() > 1 {
                            points.pop();
                        }
                    }
                }
                DisplayItem::PushClip { rect } => {
                    if out > 0 || !point.is_some_and(|(px, py)| rect_contains(*rect, px, py)) {
                        out += 1;
                    } else {
                        depth += 1;
                    }
                }
                DisplayItem::PushClipPath { shape, .. } => {
                    if out > 0 || !point.is_some_and(|(px, py)| shape.contains(px, py)) {
                        out += 1;
                    } else {
                        depth += 1;
                    }
                }
                DisplayItem::PopClip | DisplayItem::PopClipPath => {
                    if out > 0 {
                        out -= 1;
                    } else {
                        depth = depth.saturating_sub(1);
                    }
                }
                DisplayItem::PushTransform { matrix, .. } => {
                    let local = point.filter(|_| out == 0).and_then(|(px, py)| {
                        let inv = Matrix::from_f32(*matrix).invert()?;
                        let (lx, ly) = inv.apply(f64::from(px), f64::from(py));
                        let (lx, ly) = (lx as f32, ly as f32);
                        (lx.is_finite() && ly.is_finite()).then_some((lx, ly))
                    });
                    points.push(local);
                }
                DisplayItem::PushTransform3d { matrix, .. } => {
                    let local = point.filter(|_| out == 0).and_then(|(px, py)| {
                        let (lx, ly) = transform::Homography::from_f32(*matrix)
                            .project_inverse(f64::from(px), f64::from(py))?;
                        let (lx, ly) = (lx as f32, ly as f32);
                        (lx.is_finite() && ly.is_finite()).then_some((lx, ly))
                    });
                    points.push(local);
                }
                DisplayItem::PushSticky { shift } => {
                    let at = bases.last().copied().unwrap_or(sy);
                    let dy = shift.at(at);
                    bases.push(at - dy);
                    points.push(point.map(|(px, py)| (px, py - dy)));
                }
                DisplayItem::PushScroll { scroll } => {
                    let (dx, dy) = scroll_offset(scroll);
                    bases.push(dy);
                    points.push(point.map(|(px, py)| (px + dx, py + dy)));
                }
                DisplayItem::PopTransform | DisplayItem::PopSticky | DisplayItem::PopScroll => {
                    if points.len() > 1 {
                        points.pop();
                        if !matches!(self.list.items[i], DisplayItem::PopTransform) {
                            bases.pop();
                        }
                    }
                }
                DisplayItem::SolidRect { rect, .. } => {
                    if let Some((px, py)) = point.filter(|_| out == 0)
                        && rect_contains(*rect, px, py)
                    {
                        visit(self.owners[i].map(|node| HitRegion {
                            node,
                            rect: *rect,
                            point: Point { x: px, y: py },
                        }));
                    }
                }
                DisplayItem::RoundedRect { rect, radii, .. } => {
                    if let Some((px, py)) = point.filter(|_| out == 0)
                        && rect_contains(*rect, px, py)
                        && in_rounded(*rect, radii, px, py)
                    {
                        visit(self.owners[i].map(|node| HitRegion {
                            node,
                            rect: *rect,
                            point: Point { x: px, y: py },
                        }));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Whether `(x, y)` is inside `r` (left and top edges inclusive, right and bottom exclusive).
fn rect_contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

/// Whether a point already inside the rectangle `r` is also inside its corners' shapes: the
/// ellipse of `round`, the superellipse of `superellipse(K)` (CSS Borders 4 §3.7), the
/// diagonal of `bevel`, the full square of `square` or the cut-out square of `notch`.
fn in_rounded(r: Rect, radii: &CornerRadii, x: f32, y: f32) -> bool {
    let (right, bottom) = (r.x + r.width, r.y + r.height);
    // Each corner: its radius and shape, the centre of its ellipse, and whether the point lies
    // in the corner square (the only place a corner can cut away).
    let corners = [
        (
            radii.top_left,
            r.x + radii.top_left.x,
            r.y + radii.top_left.y,
            false,
            false,
        ),
        (
            radii.top_right,
            right - radii.top_right.x,
            r.y + radii.top_right.y,
            true,
            false,
        ),
        (
            radii.bottom_right,
            right - radii.bottom_right.x,
            bottom - radii.bottom_right.y,
            true,
            true,
        ),
        (
            radii.bottom_left,
            r.x + radii.bottom_left.x,
            bottom - radii.bottom_left.y,
            false,
            true,
        ),
    ];
    corners.iter().all(|&(rad, cx, cy, east, south)| {
        let in_square =
            (if east { x > cx } else { x < cx }) && (if south { y > cy } else { y < cy });
        if !in_square || rad.x <= 0.0 || rad.y <= 0.0 {
            return true;
        }
        match rad.shape {
            CornerShape::Square => true,
            CornerShape::Notch => false,
            CornerShape::Superellipse(k) => {
                let k = if k.is_nan() {
                    0.0
                } else {
                    k.clamp(-MAX_SUPERELLIPSE_K, MAX_SUPERELLIPSE_K)
                };
                let n = 2.0f32.powf(k);
                let (dx, dy) = (((x - cx) / rad.x).abs(), ((y - cy) / rad.y).abs());
                dx.powf(n) + dy.powf(n) <= 1.0
            }
        }
    })
}

/// Vertical spatial index over a [`DisplayList`], built once per list with [`DisplayIndex::build`]
/// and used by [`rasterize_viewport_indexed`] so that a frame only visits the leaf items whose
/// vertical extent can reach the viewport.
///
/// Leaf items (everything except the layer and clip push/pop items) are stored in an implicit,
/// balanced interval tree over an array sorted by top edge, each node carrying the largest bottom
/// edge of its subtree. A query costs `O(log n + k)` for `k` hits and the index takes `O(n)`
/// memory (four words per bounded item, no per-pixel or per-bucket structures), whatever the
/// coordinates are. Items whose extent is NaN are kept in an always-visible list, and so are all
/// push/pop items (they are cheap and keep every subset of the list balanced and identically
/// nested). The vertical extents are exactly the ones the rasterizer culls against, so the
/// painted output is identical to the unindexed path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayIndex {
    item_count: usize,
    /// Push/pop items and unbounded leaves (always returned), ascending.
    always: Vec<u32>,
    /// Tree entries sorted by `top`.
    top: Vec<f32>,
    bottom: Vec<f32>,
    item: Vec<u32>,
    /// For the node at `i`, the largest `bottom` in its subtree.
    max_bottom: Vec<f32>,
}

/// Result of [`DisplayIndex::query`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexQuery {
    /// Indices into `DisplayList::items`, ascending (paint order): every push/pop item, every
    /// unbounded leaf and every leaf whose vertical extent can reach the queried span.
    pub items: Vec<u32>,
    /// Index nodes inspected by the query (a measure of its cost).
    pub visited: usize,
}

/// The vertical extent `[top, bottom]` the rasterizer culls `item` against; `None` for push/pop
/// items. A NaN bound means "unbounded".
fn vertical_extent(item: &DisplayItem) -> Option<(f32, f32)> {
    match item {
        DisplayItem::PushLayer { .. }
        | DisplayItem::PopLayer
        | DisplayItem::PushTransform { .. }
        | DisplayItem::PushTransform3d { .. }
        | DisplayItem::PopTransform
        | DisplayItem::PushFixed
        | DisplayItem::PopFixed
        | DisplayItem::PushSticky { .. }
        | DisplayItem::PopSticky
        | DisplayItem::PushScroll { .. }
        | DisplayItem::PopScroll
        | DisplayItem::PushFilter { .. }
        | DisplayItem::PopFilter
        | DisplayItem::PushBackdropFilter { .. }
        | DisplayItem::PopBackdropFilter
        | DisplayItem::PushBlend { .. }
        | DisplayItem::PopBlend
        | DisplayItem::PushBackgroundBlend { .. }
        | DisplayItem::PopBackgroundBlend
        | DisplayItem::PushClipPath { .. }
        | DisplayItem::PopClipPath
        | DisplayItem::PushMask { .. }
        | DisplayItem::PopMask
        | DisplayItem::PushClip { .. }
        | DisplayItem::PopClip => None,
        DisplayItem::SolidRect { rect, .. }
        | DisplayItem::Decoration { rect, .. }
        | DisplayItem::Border { rect, .. }
        | DisplayItem::RoundedRect { rect, .. }
        | DisplayItem::RoundedBorder { rect, .. }
        | DisplayItem::Gradient { rect, .. }
        | DisplayItem::BorderImage { rect, .. }
        | DisplayItem::BorderImageUrl { rect, .. }
        | DisplayItem::BackgroundImage { rect, .. }
        | DisplayItem::Image { rect, .. }
        | DisplayItem::ImageView { rect, .. }
        | DisplayItem::Bullet { rect, .. } => Some((rect.y, rect.y + rect.height)),
        DisplayItem::BoxShadow {
            rect,
            offset,
            blur,
            spread,
            inset,
            ..
        } => {
            let b = shadow_bounds(*rect, *offset, *blur, *spread, *inset);
            Some((b.y, b.y + b.height))
        }
        DisplayItem::Text {
            origin,
            font_size,
            glyphs,
            vertical,
            ..
        } => match vertical {
            Some(_) => {
                let advance: f32 = glyphs.iter().map(|g| g.x_advance).sum();
                Some((
                    origin.y - 1.5 * font_size,
                    origin.y + advance + 1.5 * font_size,
                ))
            }
            None => Some((origin.y - 2.0 * font_size, origin.y + font_size)),
        },
        DisplayItem::TextStroke {
            origin,
            font_size,
            width,
            glyphs,
            vertical,
            ..
        } => {
            let width = if width.is_finite() {
                width.clamp(0.0, lode_css::MAX_TEXT_STROKE_WIDTH)
            } else {
                0.0
            };
            let pad = 2.0 * width;
            match vertical {
                Some(_) => {
                    let advance: f32 = glyphs.iter().map(|g| g.x_advance).sum();
                    Some((
                        origin.y - 1.5 * font_size - pad,
                        origin.y + advance + 1.5 * font_size + pad,
                    ))
                }
                None => Some((origin.y - 2.0 * font_size - pad, origin.y + font_size + pad)),
            }
        }
        DisplayItem::TextShadow {
            vertical,
            stroke_width,
            origin,
            font_size,
            glyphs,
            lines,
            offset,
            blur,
            skew,
            ..
        } => {
            let b = shadow_run_bounds(
                *origin,
                *font_size,
                glyphs,
                lines,
                *offset,
                *blur,
                *skew,
                vertical.as_ref(),
                *stroke_width,
            );
            Some((b.y, b.y + b.height))
        }
    }
}

/// A horizontal extent `[left, right]` of `item` that holds every pixel it paints (with the
/// slack the [`damage`] module adds); `None` for push/pop items. The rasterizer does not cull
/// horizontally, so these are wider than the vertical extents: text gets a font size on either
/// side beyond the advance. A NaN bound means "unbounded".
fn horizontal_extent(item: &DisplayItem) -> Option<(f32, f32)> {
    let span = |r: Rect| Some((r.x, r.x + r.width));
    // Text: the advance, the oblique lean and a font size either side; vertical text a column
    // two font sizes either side of its origin.
    let text = |origin: Point,
                font_size: f32,
                glyphs: &[ShapedGlyph],
                skew: f32,
                vertical: bool,
                pad: f32| {
        let lean = skew_reach(skew, font_size);
        if vertical {
            return Some((
                origin.x - 2.0 * font_size - lean - pad,
                origin.x + 2.0 * font_size + lean + pad,
            ));
        }
        let advance: f32 = glyphs.iter().map(|g| g.x_advance).sum();
        let (lo, hi) = (advance.min(0.0), advance.max(0.0));
        Some((
            origin.x + lo - font_size - lean - pad,
            origin.x + hi + font_size + lean + pad,
        ))
    };
    match item {
        DisplayItem::SolidRect { rect, .. }
        | DisplayItem::Decoration { rect, .. }
        | DisplayItem::Border { rect, .. }
        | DisplayItem::RoundedRect { rect, .. }
        | DisplayItem::RoundedBorder { rect, .. }
        | DisplayItem::Gradient { rect, .. }
        | DisplayItem::BorderImage { rect, .. }
        | DisplayItem::BorderImageUrl { rect, .. }
        | DisplayItem::BackgroundImage { rect, .. }
        | DisplayItem::Image { rect, .. }
        | DisplayItem::ImageView { rect, .. }
        | DisplayItem::Bullet { rect, .. } => span(*rect),
        DisplayItem::BoxShadow {
            rect,
            offset,
            blur,
            spread,
            inset,
            ..
        } => span(shadow_bounds(*rect, *offset, *blur, *spread, *inset)),
        DisplayItem::Text {
            origin,
            font_size,
            glyphs,
            skew,
            vertical,
            ..
        } => text(*origin, *font_size, glyphs, *skew, vertical.is_some(), 0.0),
        DisplayItem::TextStroke {
            origin,
            font_size,
            width,
            glyphs,
            skew,
            vertical,
            ..
        } => {
            let width = if width.is_finite() {
                width.clamp(0.0, lode_css::MAX_TEXT_STROKE_WIDTH)
            } else {
                0.0
            };
            text(
                *origin,
                *font_size,
                glyphs,
                *skew,
                vertical.is_some(),
                2.0 * width,
            )
        }
        DisplayItem::TextShadow {
            vertical,
            stroke_width,
            origin,
            font_size,
            glyphs,
            lines,
            offset,
            blur,
            skew,
            ..
        } => {
            let b = shadow_run_bounds(
                *origin,
                *font_size,
                glyphs,
                lines,
                *offset,
                *blur,
                *skew,
                vertical.as_ref(),
                *stroke_width,
            );
            // As for text: a font size either side beyond what the bounds give.
            let pad = 0.5 * font_size;
            Some((b.x - pad, b.x + b.width + pad))
        }
        _ => {
            debug_assert!(vertical_extent(item).is_none());
            None
        }
    }
}

/// An outermost transform, filter or fixed group of a list: the items `start..=end` and the vertical extent of
/// the group's bounds after the transform (NaN when unknown, which makes its items always
/// visited).
struct TransformGroup {
    start: usize,
    end: usize,
    top: f32,
    bottom: f32,
    /// The horizontal extent of the same bounds (for [`damage`]).
    left: f32,
    right: f32,
}

fn transform_groups(items: &[DisplayItem]) -> Vec<TransformGroup> {
    let mut out = Vec::new();
    const UNKNOWN: (f32, f32, f32, f32) = (f32::NAN, f32::NAN, f32::NAN, f32::NAN);
    let (mut depth, mut start, mut extent) = (0usize, 0usize, UNKNOWN);
    let of = |r: Rect| (r.y, r.y + r.height, r.x, r.x + r.width);
    for (i, item) in items.iter().enumerate() {
        match item {
            DisplayItem::PushTransform { bounds, matrix } => {
                if depth == 0 {
                    start = i;
                    extent = match Matrix::from_f32(*matrix).bounds_rect(*bounds) {
                        Some(r) => of(r),
                        None => UNKNOWN,
                    };
                }
                depth += 1;
            }
            DisplayItem::PushTransform3d { bounds, matrix } => {
                if depth == 0 {
                    start = i;
                    extent = match transform::Homography::from_f32(*matrix).bounds_rect(*bounds) {
                        Some(r) => of(r),
                        None => UNKNOWN,
                    };
                }
                depth += 1;
            }
            DisplayItem::PushFilter { bounds, .. } => {
                if depth == 0 {
                    start = i;
                    extent = of(*bounds);
                }
                depth += 1;
            }
            DisplayItem::PushBackdropFilter { bounds, .. } => {
                if depth == 0 {
                    start = i;
                    extent = of(*bounds);
                }
                depth += 1;
            }
            // A fixed group sits at its place in the viewport, wherever the page is scrolled to:
            // its items are always visited (the rasterizer culls them against the viewport).
            // So does a sticky group, anywhere its shift can move it to.
            DisplayItem::PushFixed | DisplayItem::PushSticky { .. } => {
                if depth == 0 {
                    start = i;
                    extent = UNKNOWN;
                }
                depth += 1;
            }
            // A scroll group paints inside its container's scrollport, at any offset (the
            // damage); `DisplayIndex` visits its items always.
            DisplayItem::PushScroll { scroll } => {
                if depth == 0 {
                    start = i;
                    extent = of(scroll.port);
                }
                depth += 1;
            }
            DisplayItem::PopTransform
            | DisplayItem::PopFilter
            | DisplayItem::PopBackdropFilter
            | DisplayItem::PopFixed
            | DisplayItem::PopSticky
            | DisplayItem::PopScroll
                if depth > 0 =>
            {
                depth -= 1;
                if depth == 0 {
                    out.push(TransformGroup {
                        start,
                        end: i,
                        top: extent.0,
                        bottom: extent.1,
                        left: extent.2,
                        right: extent.3,
                    });
                }
            }
            _ => {}
        }
    }
    if depth > 0 {
        out.push(TransformGroup {
            start,
            end: items.len(),
            top: f32::NAN,
            bottom: f32::NAN,
            left: f32::NAN,
            right: f32::NAN,
        });
    }
    out
}

/// The positions of `entries` (top, bottom, item index; pushed in increasing item index) in the
/// order of [`DisplayIndex`]: by top as `f32::total_cmp` orders it, then by item index. Each entry
/// is sorted as one `u64`: the top's bits mapped so that unsigned order is `total_cmp` order,
/// then the position, which orders like the item index. Lists of more than `u32::MAX` entries
/// (never built: an index is `u32`) fall back to sorting the pairs.
fn index_order(entries: &[(f32, f32, u32)]) -> Vec<usize> {
    if u32::try_from(entries.len()).is_err() {
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_unstable_by(|&a, &b| {
            let (a, b) = (entries[a], entries[b]);
            a.0.total_cmp(&b.0).then(a.2.cmp(&b.2))
        });
        return order;
    }
    let mut keys: Vec<u64> = entries
        .iter()
        .enumerate()
        .map(|(k, e)| (u64::from(total_order_bits(e.0)) << 32) | k as u64)
        .collect();
    keys.sort_unstable();
    keys.iter()
        .map(|&key| (key & 0xFFFF_FFFF) as usize)
        .collect()
}

/// `x`'s bits mapped so that unsigned integer order is the order of `f32::total_cmp`: negative
/// values (sign bit set) have all bits flipped, others only the sign bit.
fn total_order_bits(x: f32) -> u32 {
    let bits = x.to_bits();
    if bits & 0x8000_0000 != 0 {
        !bits
    } else {
        bits | 0x8000_0000
    }
}

impl DisplayIndex {
    /// Builds the index in `O(n log n)` time and `O(n)` memory.
    pub fn build(list: &DisplayList) -> DisplayIndex {
        let mut always = Vec::new();
        let mut entries: Vec<(f32, f32, u32)> = Vec::new();
        let mut groups = transform_groups(&list.items);
        // A compositor paints a scroll group's content unscrolled, outside its scrollport (a
        // scroll layer's tiles): its items are always visited, like a sticky group's.
        for g in &mut groups {
            if matches!(
                list.items.get(g.start),
                Some(DisplayItem::PushScroll { .. })
            ) {
                (g.top, g.bottom) = (f32::NAN, f32::NAN);
            }
        }
        let mut group = 0;
        for (i, item) in list.items.iter().enumerate() {
            while groups.get(group).is_some_and(|g| g.end < i) {
                group += 1;
            }
            // Inside a transform group the items are in untransformed coordinates: they are
            // visited whenever the group's transformed extent reaches the viewport.
            let extent = match groups.get(group) {
                Some(g) if g.start <= i => vertical_extent(item).map(|_| (g.top, g.bottom)),
                _ => vertical_extent(item),
            };
            let i = i as u32;
            match extent {
                Some((t, b)) if !t.is_nan() && !b.is_nan() => entries.push((t, b, i)),
                _ => always.push(i),
            }
        }
        // Ordered by top (`f32::total_cmp`), then item index. The index is unique, so the order is
        // total and any sort gives the same result; it is sorted as one integer per entry (see
        // `index_order`), which compares much faster than the pair.
        let order = index_order(&entries);
        let n = entries.len();
        let mut index = DisplayIndex {
            item_count: list.items.len(),
            always,
            top: order.iter().map(|&k| entries[k].0).collect(),
            bottom: order.iter().map(|&k| entries[k].1).collect(),
            item: order.iter().map(|&k| entries[k].2).collect(),
            max_bottom: vec![f32::NEG_INFINITY; n],
        };
        index.fill_max(0, n);
        index
    }

    fn fill_max(&mut self, lo: usize, hi: usize) -> f32 {
        if lo >= hi {
            return f32::NEG_INFINITY;
        }
        let mid = lo + (hi - lo) / 2;
        let m = self.bottom[mid]
            .max(self.fill_max(lo, mid))
            .max(self.fill_max(mid + 1, hi));
        self.max_bottom[mid] = m;
        m
    }

    /// Number of display items the index was built for.
    pub fn item_count(&self) -> usize {
        self.item_count
    }

    /// The items to visit for a viewport spanning `[y0, y1]` in document px, in paint order.
    /// A NaN bound selects everything.
    pub fn query(&self, y0: f32, y1: f32) -> IndexQuery {
        let mut hits = Vec::new();
        let mut visited = 0;
        if y0.is_nan() || y1.is_nan() {
            hits.extend(self.item.iter().copied());
        } else {
            self.walk(0, self.top.len(), y0, y1, &mut hits, &mut visited);
        }
        hits.sort_unstable();
        let mut items = Vec::with_capacity(hits.len() + self.always.len());
        let (mut a, mut b) = (0, 0);
        while a < hits.len() || b < self.always.len() {
            if b >= self.always.len() || (a < hits.len() && hits[a] < self.always[b]) {
                items.push(hits[a]);
                a += 1;
            } else {
                items.push(self.always[b]);
                b += 1;
            }
        }
        IndexQuery { items, visited }
    }

    fn walk(
        &self,
        lo: usize,
        hi: usize,
        y0: f32,
        y1: f32,
        out: &mut Vec<u32>,
        visited: &mut usize,
    ) {
        if lo >= hi {
            return;
        }
        let mid = lo + (hi - lo) / 2;
        *visited += 1;
        if self.max_bottom[mid] < y0 {
            return;
        }
        self.walk(lo, mid, y0, y1, out, visited);
        if self.top[mid] > y1 {
            return;
        }
        if self.bottom[mid] >= y0 {
            out.push(self.item[mid]);
        }
        self.walk(mid + 1, hi, y0, y1, out, visited);
    }
}

/// Rasterizes the document region whose top-left is `scroll` (CSS px) into a
/// `width` x `height` device-pixel image; `scale` = device pixels per CSS px.
///
/// The scroll is applied as a translation in the transform, so the display
/// list is never copied, and items that cannot intersect the visible region
/// are skipped. This call visits every item (O(items)); for repeated frames of a long
/// document use [`rasterize_viewport_indexed`] with a [`DisplayIndex`].
///
/// The frame is always fully opaque: the canvas starts opaque white and
/// `list.background` is composited over it (source-over).
/// Each dimension is clamped to `1..=16384`; if the allocation still fails a
/// 1x1 image is returned. A non-finite or non-positive `scale` is treated as 1;
/// a non-finite `scroll` component as 0.
/// Output is deterministic (CPU only, no threading).
pub fn rasterize_viewport(
    list: &DisplayList,
    fonts: &lode_text::FontContext,
    width: u32,
    height: u32,
    scale: f32,
    scroll: Point,
) -> Image {
    rasterize_inner(
        list,
        None,
        fonts,
        width,
        height,
        scale,
        scroll,
        &RasterScope::FRAME,
        None,
    )
    .0
}

/// [`rasterize_viewport`] using a prebuilt [`DisplayIndex`] of `list`, so the cost scales with the
/// visible items. The image is byte-identical to the unindexed call. An index built for a list
/// with a different item count is ignored (the whole list is visited).
pub fn rasterize_viewport_indexed(
    list: &DisplayList,
    index: &DisplayIndex,
    fonts: &lode_text::FontContext,
    width: u32,
    height: u32,
    scale: f32,
    scroll: Point,
) -> Image {
    let index = (index.item_count() == list.items.len()).then_some(index);
    rasterize_inner(
        list,
        index,
        fonts,
        width,
        height,
        scale,
        scroll,
        &RasterScope::FRAME,
        None,
    )
    .0
}

/// Like [`rasterize_viewport_indexed`] (`index` is `Some`) or [`rasterize_viewport`] (`None`),
/// and also returns how many display items the rasterizer visited, to show what the index
/// saves. The image is the same in both modes.
pub fn rasterize_viewport_counted(
    list: &DisplayList,
    index: Option<&DisplayIndex>,
    fonts: &lode_text::FontContext,
    width: u32,
    height: u32,
    scale: f32,
    scroll: Point,
) -> (Image, usize) {
    let index = index.filter(|ix| ix.item_count() == list.items.len());
    rasterize_inner(
        list,
        index,
        fonts,
        width,
        height,
        scale,
        scroll,
        &RasterScope::FRAME,
        None,
    )
}

/// Which part of a display list a raster paints, and onto what: see [`rasterize_layer`].
#[derive(Clone, Debug, PartialEq)]
pub struct RasterScope {
    /// The items painted, as a range of indices into [`DisplayList::items`] (clamped to the
    /// list). Items outside it are skipped, so a range must start and end outside any group: a
    /// compositor layer, as `lode-gpu` plans them.
    pub items: std::ops::Range<usize>,
    /// Paint opaque white and [`DisplayList::background`] first, as a frame does. Without it
    /// the surface starts transparent.
    pub background: bool,
    /// Return premultiplied RGBA (what a compositor blends with `One, OneMinusSrcAlpha`) instead
    /// of straight RGBA. The bytes are the same for opaque pixels.
    pub premultiplied: bool,
    /// Where the surface's top-left is relative to the viewport's, in CSS px: `position: fixed`
    /// groups and `background-attachment: fixed` layers are placed in the viewport, which is
    /// the surface itself in a frame (`(0, 0)`). A compositor painting a margin around the
    /// viewport passes minus the margin. Non-finite components count as 0.
    pub canvas_offset: Point,
    /// Clips and translations the range starts inside: the indices of their `PushClip`,
    /// `PushClipPath` and translating `PushTransform` items (before the range, outermost first;
    /// other groups are skipped), applied before the range is painted. A compositor that cuts a
    /// layer out of such groups draws it in them this way; their pops may be in the range.
    pub opens: Vec<usize>,
}

impl RasterScope {
    /// A whole frame: every item, on the opaque background, straight RGBA.
    pub const FRAME: RasterScope = RasterScope {
        items: 0..usize::MAX,
        background: true,
        premultiplied: false,
        canvas_offset: Point { x: 0.0, y: 0.0 },
        opens: Vec::new(),
    };
}

/// Rasterizes part of `list` (`scope`) into a `width` x `height` device-pixel image whose
/// top-left is the document point `scroll` (CSS px), like [`rasterize_viewport_indexed`]. With
/// `scope` [`RasterScope::FRAME`] the image is byte-identical to that call; a compositor uses a
/// range of items and a transparent, premultiplied surface for each of its layers and tiles.
/// `index` is used when it was built for `list` and ignored otherwise.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_layer(
    list: &DisplayList,
    index: Option<&DisplayIndex>,
    fonts: &lode_text::FontContext,
    width: u32,
    height: u32,
    scale: f32,
    scroll: Point,
    scope: &RasterScope,
) -> Image {
    let index = index.filter(|ix| ix.item_count() == list.items.len());
    rasterize_inner(
        list, index, fonts, width, height, scale, scroll, scope, None,
    )
    .0
}

/// [`rasterize_layer`] painted over `under` instead of a transparent surface: premultiplied
/// RGBA of `width` x `height` pixels (else it is ignored), so the blend and backdrop-filter
/// groups of the range read it as what is behind them. A compositor that keeps the content
/// behind such a group in another layer paints that content here first.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_layer_over(
    list: &DisplayList,
    index: Option<&DisplayIndex>,
    fonts: &lode_text::FontContext,
    width: u32,
    height: u32,
    scale: f32,
    scroll: Point,
    scope: &RasterScope,
    under: &Image,
) -> Image {
    let index = index.filter(|ix| ix.item_count() == list.items.len());
    rasterize_inner(
        list,
        index,
        fonts,
        width,
        height,
        scale,
        scroll,
        scope,
        Some(under),
    )
    .0
}

/// What a fixed or sticky group of [`rasterize_inner`] hides while it is open (a sticky group
/// keeps the clips).
struct FixedOuter {
    scroll: (f32, f32),
    ts: Transform,
    view: [f32; 4],
    clips: Option<Vec<ClipEntry>>,
    /// The scroll offset sticky groups take their shift at outside the group (`None`: the
    /// page's).
    base: Option<f32>,
}

/// The offset a scroll group moves its content by (CSS px), 0 for a non-finite one.
pub fn scroll_offset(scroll: &ScrollLayer) -> (f32, f32) {
    let f = |v: f32| if v.is_finite() { v } else { 0.0 };
    (f(scroll.offset.x), f(scroll.offset.y))
}

/// How far down (CSS px, a whole number of device pixels at `scale`) a sticky group with
/// `shift` is drawn for the viewport scrolled to `scroll_y` CSS px: what the rasterizer moves a
/// [`DisplayItem::PushSticky`] group by, and what a compositor that draws the group's content
/// as a layer of its own must move it by.
pub fn sticky_shift_px(shift: &lode_layout::StickyShift, scroll_y: f32, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    // Each sticky box around this one is moved by whole device pixels first, as the
    // rasterizer moves their groups; this one moves relative to them.
    let mut total = 0.0f32;
    for step in shift.steps() {
        let px = (step.at(scroll_y - total) * scale).round() / scale;
        if px.is_finite() {
            total += px;
        }
    }
    if total.is_finite() { total } else { 0.0 }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_inner(
    list: &DisplayList,
    index: Option<&DisplayIndex>,
    fonts: &lode_text::FontContext,
    width: u32,
    height: u32,
    scale: f32,
    scroll: Point,
    scope: &RasterScope,
    under: Option<&Image>,
) -> (Image, usize) {
    let (w, h) = (
        width.clamp(1, MAX_DIMENSION),
        height.clamp(1, MAX_DIMENSION),
    );
    let mut pm = match Pixmap::new(w, h).or_else(|| Pixmap::new(1, 1)) {
        Some(p) => p,
        None => {
            let blank = Image {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            };
            return (blank, 0);
        }
    };
    // A surface to paint over (premultiplied, the size of the surface): what is behind the
    // items, for their blend and backdrop groups to read.
    if let Some(under) = under
        && (under.width, under.height) == (pm.width(), pm.height())
        && under.rgba.len() == pm.data().len()
    {
        pm.data_mut().copy_from_slice(&under.rgba);
    }
    if scope.background {
        pm.fill(tiny_skia::Color::WHITE);
    }
    let bg = list.background;
    if scope.background
        && !bg.is_transparent()
        && let Some(full) =
            tiny_skia::Rect::from_xywh(0.0, 0.0, pm.width() as f32, pm.height() as f32)
    {
        pm.fill_rect(full, &paint_for(bg), Transform::identity(), None);
    }
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let mut sx = if scroll.x.is_finite() { scroll.x } else { 0.0 };
    let mut sy = if scroll.y.is_finite() { scroll.y } else { 0.0 };
    let ts = Transform::from_scale(scale, scale).pre_translate(-sx, -sy);
    // The surface's origin relative to the viewport's (CSS px): the viewport is scrolled to
    // `(sx - ox, sy - oy)`. Fixed groups and fixed backgrounds are placed in the viewport.
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let (cox, coy) = (finite(scope.canvas_offset.x), finite(scope.canvas_offset.y));
    // Visible region in document CSS px.
    let (mut vx0, mut vy0) = (sx, sy);
    let (mut vx1, mut vy1) = (
        sx + pm.width() as f32 / scale,
        sy + pm.height() as f32 / scale,
    );
    // Visible region of the main frame, used to query the index (inside a transform group the
    // region is that of the group's own surface).
    let (qy0, qy1) = (vy0, vy1);
    let mut cache = GlyphCache::new();
    let mut base_ts = ts;
    let mut layers = LayerStack::default();
    let mut clips = ClipStack::default();
    // The scroll, transform, visible region and clips outside each open fixed group.
    let mut fixed: Vec<FixedOuter> = Vec::new();
    // The scroll offset (CSS px) a sticky group's shift is taken at: the innermost open scroll
    // group's (its scrollport moves with that box), less what the sticky groups inside it have
    // moved; `None` outside every scroll group, where it is the page's.
    let mut sticky_base: Option<f32> = None;

    let range = scope.items.start.min(list.items.len())..scope.items.end.min(list.items.len());
    let visible = index.map(|ix| ix.query(qy0, qy1).items);
    let opens = scope
        .opens
        .iter()
        .filter_map(|&i| list.items.get(i))
        .filter(|item| {
            matches!(
                item,
                DisplayItem::PushClip { .. } | DisplayItem::PushClipPath { .. }
            ) || matches!(item, DisplayItem::PushTransform { matrix: [a, b, c, d, ..], .. }
                if *a == 1.0 && *b == 0.0 && *c == 0.0 && *d == 1.0)
        });
    let items: Box<dyn Iterator<Item = &DisplayItem>> = match &visible {
        Some(v) => Box::new(
            opens.chain(
                v.iter()
                    .filter(|&&i| range.contains(&(i as usize)))
                    .map(|&i| &list.items[i as usize]),
            ),
        ),
        None => Box::new(opens.chain(list.items[range.clone()].iter())),
    };
    let mut items_visited = 0usize;
    for item in items {
        items_visited += 1;
        match item {
            DisplayItem::PushLayer { bounds, opacity } => {
                let clip = clips.current(layers.surfaces.len());
                layers.push(&pm, *bounds, *opacity, scale, (sx, sy), clip);
                continue;
            }
            DisplayItem::PushBlend { bounds, mode } => {
                let clip = clips.current(layers.surfaces.len());
                layers.push_blend(&pm, *bounds, *mode, scale, (sx, sy), clip);
                continue;
            }
            DisplayItem::PushBackgroundBlend { bounds, copy } => {
                let clip = clips.current(layers.surfaces.len());
                layers.push_background_blend(&pm, *bounds, *copy, scale, (sx, sy), clip);
                continue;
            }
            DisplayItem::PushClipPath { bounds, shape } => {
                let clip = clips.current(layers.surfaces.len());
                // The glyph outlines of a text clip need the fonts: built here.
                let outline = match &**shape {
                    ClipShape::Text { runs } => clip_path::outline(runs, |g, size, skew| {
                        cache
                            .entry((g.font, g.glyph_id, size.to_bits(), skew.to_bits()))
                            .or_insert_with(|| glyph_path(fonts, g.font, g.glyph_id, size, skew))
                            .clone()
                    }),
                    _ => Vec::new(),
                };
                layers.push_clip_path(&pm, *bounds, (shape, outline), scale, (sx, sy), clip);
                continue;
            }
            DisplayItem::PushMask {
                bounds,
                layers: mask,
                ..
            } => {
                let clip = clips.current(layers.surfaces.len());
                layers.push_mask(&pm, *bounds, mask, scale, (sx, sy), clip);
                continue;
            }
            DisplayItem::PushFixed => {
                // Inside the group the page is not scrolled: its items are at their viewport
                // positions, as `fixed` background layers are.
                fixed.push(FixedOuter {
                    scroll: (sx, sy),
                    ts: base_ts,
                    view: [vx0, vy0, vx1, vy1],
                    clips: Some(std::mem::take(&mut clips.entries)),
                    base: sticky_base.take(),
                });
                let (vsx, vsy) = (sx - cox, sy - coy);
                (vx0, vy0, vx1, vy1) = (vx0 - vsx, vy0 - vsy, vx1 - vsx, vy1 - vsy);
                (sx, sy) = (cox, coy);
                base_ts = Transform::from_scale(scale, scale).pre_translate(-cox, -coy);
                continue;
            }
            DisplayItem::PushSticky { shift } => {
                // The group's items are at the box's place in flow: drawn lower by the shift
                // for the scroll of its scrollport (the viewport's, or a scroll group's), the
                // page is scrolled that much less for them.
                let at = sticky_base.unwrap_or(sy - coy);
                let dy = sticky_shift_px(shift, at, scale);
                fixed.push(FixedOuter {
                    scroll: (sx, sy),
                    ts: base_ts,
                    view: [vx0, vy0, vx1, vy1],
                    clips: None,
                    base: sticky_base.replace(at - dy),
                });
                sy -= dy;
                (vy0, vy1) = (vy0 - dy, vy1 - dy);
                base_ts = base_ts.pre_translate(0.0, dy);
                continue;
            }
            DisplayItem::PushScroll { scroll } => {
                // The group's items are where the container is not scrolled: drawn up and left
                // by its offset (whole device pixels), the page is scrolled that much more.
                let snap = |v: f32| (v * scale).round() / scale;
                let (ox, oy) = scroll_offset(scroll);
                let (dx, dy) = (snap(ox), snap(oy));
                fixed.push(FixedOuter {
                    scroll: (sx, sy),
                    ts: base_ts,
                    view: [vx0, vy0, vx1, vy1],
                    clips: None,
                    base: sticky_base.replace(dy),
                });
                (sx, sy) = (sx + dx, sy + dy);
                (vx0, vy0, vx1, vy1) = (vx0 + dx, vy0 + dy, vx1 + dx, vy1 + dy);
                base_ts = base_ts.pre_translate(-dx, -dy);
                continue;
            }
            DisplayItem::PopFixed | DisplayItem::PopSticky | DisplayItem::PopScroll => {
                if let Some(outer) = fixed.pop() {
                    (sx, sy) = outer.scroll;
                    base_ts = outer.ts;
                    [vx0, vy0, vx1, vy1] = outer.view;
                    sticky_base = outer.base;
                    if let Some(c) = outer.clips {
                        clips.entries = c;
                    }
                }
                continue;
            }
            DisplayItem::PopLayer
            | DisplayItem::PopTransform
            | DisplayItem::PopFilter
            | DisplayItem::PopBackdropFilter
            | DisplayItem::PopClipPath
            | DisplayItem::PopMask
            | DisplayItem::PopBlend
            | DisplayItem::PopBackgroundBlend => {
                let restore = layers.view_to_restore();
                layers.pop(&mut pm);
                clips.close_to(layers.surfaces.len());
                if let Some([x0, y0, x1, y1]) = restore {
                    (vx0, vy0, vx1, vy1) = (x0, y0, x1, y1);
                }
                continue;
            }
            DisplayItem::PushTransform { bounds, matrix } => {
                let clip = clips.current(layers.surfaces.len());
                let view = [vx0, vy0, vx1, vy1];
                if let Some(r) =
                    layers.push_transform(&pm, *bounds, *matrix, scale, (sx, sy), clip, view)
                {
                    // Inside the group, document px map to the surface unchanged: only what
                    // lands on the surface can be seen.
                    vx0 = r.x0 as f32 / scale + sx;
                    vy0 = r.y0 as f32 / scale + sy;
                    vx1 = r.x1 as f32 / scale + sx;
                    vy1 = r.y1 as f32 / scale + sy;
                }
                continue;
            }
            DisplayItem::PushTransform3d { bounds, matrix } => {
                let clip = clips.current(layers.surfaces.len());
                let view = [vx0, vy0, vx1, vy1];
                if let Some(r) =
                    layers.push_transform3d(&pm, *bounds, *matrix, scale, (sx, sy), clip, view)
                {
                    vx0 = r.x0 as f32 / scale + sx;
                    vy0 = r.y0 as f32 / scale + sy;
                    vx1 = r.x1 as f32 / scale + sx;
                    vy1 = r.y1 as f32 / scale + sy;
                }
                continue;
            }
            DisplayItem::PushBackdropFilter {
                bounds,
                rect,
                radii,
                filters,
                opacity,
            } => {
                let clip = clips.current(layers.surfaces.len());
                layers.push_backdrop_filter(
                    &mut pm,
                    *bounds,
                    *rect,
                    radii,
                    filters,
                    *opacity,
                    scale,
                    (sx, sy),
                    clip,
                );
                continue;
            }
            DisplayItem::PushFilter { bounds, filters } => {
                let clip = clips.current(layers.surfaces.len());
                let view = [vx0, vy0, vx1, vy1];
                if let Some(r) =
                    layers.push_filter(&pm, *bounds, filters, scale, (sx, sy), clip, view)
                {
                    // Inside the group the visible region is the surface: content outside the
                    // viewport can still blur into it.
                    vx0 = r.x0 as f32 / scale + sx;
                    vy0 = r.y0 as f32 / scale + sy;
                    vx1 = r.x1 as f32 / scale + sx;
                    vy1 = r.y1 as f32 / scale + sy;
                }
                continue;
            }
            DisplayItem::PushClip { rect } => {
                if layers.skipping == 0 {
                    clips.push(
                        IRect::from_doc(*rect, scale, (sx, sy)),
                        layers.surfaces.len(),
                    );
                }
                continue;
            }
            DisplayItem::PopClip => {
                if layers.skipping == 0 {
                    clips.pop(layers.surfaces.len());
                }
                continue;
            }
            _ => {}
        }
        if layers.skipping > 0 {
            continue;
        }
        let flat = layers.flat;
        let clip = clips.current(layers.surfaces.len());
        if clip.is_some_and(IRect::is_empty) {
            continue;
        }
        let (target, ox, oy) = layers.target(&mut pm);
        let ts = base_ts.post_translate(-(ox as f32), -(oy as f32));
        let surface = IRect {
            x0: ox,
            y0: oy,
            x1: ox.saturating_add(target.width() as i32),
            y1: oy.saturating_add(target.height() as i32),
        };
        let to_dev =
            |x0: f32, y0: f32, x1: f32, y1: f32| DRect::from_doc(x0, y0, x1, y1, scale, (sx, sy));
        // Box edges land on whole device pixels (see [`Snap`]).
        let snap = Snap {
            scale,
            scroll: (sx, sy),
        };
        match item {
            DisplayItem::PushLayer { .. }
            | DisplayItem::PopLayer
            | DisplayItem::PushTransform { .. }
            | DisplayItem::PushTransform3d { .. }
            | DisplayItem::PopTransform
            | DisplayItem::PushFixed
            | DisplayItem::PopFixed
            | DisplayItem::PushSticky { .. }
            | DisplayItem::PopSticky
            | DisplayItem::PushScroll { .. }
            | DisplayItem::PopScroll
            | DisplayItem::PushFilter { .. }
            | DisplayItem::PopFilter
            | DisplayItem::PushBackdropFilter { .. }
            | DisplayItem::PopBackdropFilter
            | DisplayItem::PushBlend { .. }
            | DisplayItem::PopBlend
            | DisplayItem::PushBackgroundBlend { .. }
            | DisplayItem::PopBackgroundBlend
            | DisplayItem::PushClipPath { .. }
            | DisplayItem::PopClipPath
            | DisplayItem::PushMask { .. }
            | DisplayItem::PopMask
            | DisplayItem::PushClip { .. }
            | DisplayItem::PopClip => {}
            DisplayItem::SolidRect { rect, color }
            | DisplayItem::Decoration { rect, color, .. } => {
                let color = fade(*color, flat);
                // The rectangle is a box edge: it snaps, like the border box around it, so
                // that boxes that abut at a fractional edge cover exactly the pixels between
                // them, whatever order they paint in, and a border ring and the background
                // under it agree.
                let rect = snap.rect(*rect);
                if color.is_transparent()
                    || !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height).rounded();
                match clip {
                    None => {
                        if let Some(r) = tiny_skia::Rect::from_ltrb(
                            d.x0 - ox as f32,
                            d.y0 - oy as f32,
                            d.x1 - ox as f32,
                            d.y1 - oy as f32,
                        ) {
                            target.fill_rect(r, &paint_for(color), Transform::identity(), None);
                        }
                    }
                    Some(c) => {
                        // Rectangles are clipped exactly by intersecting them with the clip.
                        if let Some(d) = d.clipped(c)
                            && let Some(r) = tiny_skia::Rect::from_ltrb(
                                d.x0 - ox as f32,
                                d.y0 - oy as f32,
                                d.x1 - ox as f32,
                                d.y1 - oy as f32,
                            )
                        {
                            target.fill_rect(r, &paint_for(color), Transform::identity(), None);
                        }
                    }
                }
            }
            DisplayItem::BoxShadow {
                rect,
                widths,
                radii,
                color,
                offset,
                blur,
                spread,
                inset,
            } => {
                let color = fade(*color, flat);
                let b = shadow_bounds(*rect, *offset, *blur, *spread, *inset);
                if color.is_transparent()
                    || !overlaps(b.x, b.x + b.width, vx0, vx1)
                    || !overlaps(b.y, b.y + b.height, vy0, vy1)
                {
                    continue;
                }
                let d = to_dev(b.x, b.y, b.x + b.width, b.y + b.height);
                let mut region = IRect {
                    x0: d.x0.floor() as i32,
                    y0: d.y0.floor() as i32,
                    x1: d.x1.ceil() as i32,
                    y1: d.y1.ceil() as i32,
                }
                .intersect(surface);
                if let Some(c) = clip {
                    region = region.intersect(c);
                }
                if region.is_empty() {
                    continue;
                }
                let shadow = Shadow {
                    rect: *rect,
                    widths: *widths,
                    radii: *radii,
                    offset: *offset,
                    blur: *blur,
                    spread: *spread,
                    inset: *inset,
                };
                draw_box_shadow(target, (ox, oy), region, base_ts, scale, &shadow, color);
            }
            DisplayItem::TextShadow {
                vertical,
                stroke_width,
                origin,
                font: _,
                font_size,
                glyphs,
                lines,
                color,
                offset,
                blur,
                skew,
            } => {
                let color = fade(*color, flat);
                let b = shadow_run_bounds(
                    *origin,
                    *font_size,
                    glyphs,
                    lines,
                    *offset,
                    *blur,
                    *skew,
                    vertical.as_ref(),
                    *stroke_width,
                );
                if color.is_transparent()
                    || !overlaps(b.x, b.x + b.width, vx0, vx1)
                    || !overlaps(b.y, b.y + b.height, vy0, vy1)
                {
                    continue;
                }
                let d = to_dev(b.x, b.y, b.x + b.width, b.y + b.height);
                let mut region = IRect {
                    x0: d.x0.floor() as i32,
                    y0: d.y0.floor() as i32,
                    x1: d.x1.ceil() as i32,
                    y1: d.y1.ceil() as i32,
                }
                .intersect(surface);
                if let Some(c) = clip {
                    region = region.intersect(c);
                }
                if region.is_empty() {
                    continue;
                }
                let run = GlyphRun {
                    origin: *origin,
                    size: *font_size,
                    glyphs,
                    skew: *skew,
                    vertical: vertical.as_ref(),
                    palette: None,
                    tint: color,
                };
                let shadow = TextShadowDraw {
                    stroke_width: *stroke_width,
                    run: &run,
                    lines,
                    offset: *offset,
                    blur: *blur,
                };
                draw_text_shadow(
                    target,
                    (ox, oy),
                    region,
                    base_ts,
                    scale,
                    &shadow,
                    color,
                    &mut cache,
                    fonts,
                );
            }
            DisplayItem::BackgroundImage {
                rect,
                tile,
                tiling,
                radii,
                image: img,
                fixed,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                // The painting area and each tile (the positioning area, a box edge with
                // `background-size: auto`) snap (see [`Snap`]).
                let rect = snap.rect(*rect);
                // A fixed layer's tile is in viewport coordinates: the page scroll moves it back
                // to the viewport.
                let tile = if *fixed {
                    moved(
                        *tile,
                        Point {
                            x: sx - cox,
                            y: sy - coy,
                        },
                    )
                } else {
                    *tile
                };
                let draw = |pm: &mut Pixmap, ts: Transform| {
                    background_image::draw(
                        pm,
                        ts,
                        rect,
                        tile,
                        *tiling,
                        img,
                        radii,
                        flat,
                        Some(snap),
                        MAX_BACKGROUND_IMAGE_TILES,
                    );
                };
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => draw(target, ts),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        draw(pm, ts);
                    }),
                }
            }
            DisplayItem::Image {
                rect,
                dest,
                rendering,
                image,
                radii,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => {
                        image::draw(
                            target,
                            ts,
                            (*rect, *dest, None),
                            image,
                            radii,
                            *rendering,
                            flat,
                        );
                    }
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        image::draw(pm, ts, (*rect, *dest, None), image, radii, *rendering, flat);
                    }),
                }
            }
            DisplayItem::ImageView {
                rect,
                dest,
                view,
                rendering,
                image,
                radii,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => image::draw(
                        target,
                        ts,
                        (*rect, *dest, Some(*view)),
                        image,
                        radii,
                        *rendering,
                        flat,
                    ),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        image::draw(
                            pm,
                            ts,
                            (*rect, *dest, Some(*view)),
                            image,
                            radii,
                            *rendering,
                            flat,
                        );
                    }),
                }
            }
            DisplayItem::Bullet { shape, rect, color } => {
                let color = fade(*color, flat);
                if color.is_transparent()
                    || !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                // A square marker is a box; the disc and circle shapes keep their curves.
                let rect = snap.rect(*rect);
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => draw_bullet(target, ts, *shape, rect, color),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        draw_bullet(pm, ts, *shape, rect, color);
                    }),
                }
            }
            DisplayItem::Border {
                rect,
                widths,
                colors,
                styles,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                // The border box and the inner (padding) edges snap to whole device pixels,
                // and so does each width, so that the ring and the background it sits on
                // cover the same pixels as the boxes that abut them.
                let rect = snap.rect(*rect);
                let widths = snap.widths(*widths);
                let faded = fade_edges(*colors, flat);
                let mut local_clip = None;
                if let Some(c) = clip {
                    let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                    if d.clipped(c).is_none() {
                        continue;
                    }
                    if !d.within(c) {
                        local_clip = Some([
                            (c.x0 - ox) as f32,
                            (c.y0 - oy) as f32,
                            (c.x1 - ox) as f32,
                            (c.y1 - oy) as f32,
                        ]);
                    }
                }
                draw_border(
                    target,
                    ts,
                    rect,
                    widths,
                    faded,
                    *styles,
                    &CornerRadii::ZERO,
                    local_clip,
                );
            }
            DisplayItem::RoundedRect { rect, color, radii } => {
                let color = fade(*color, flat);
                if color.is_transparent()
                    || !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                // The straight edges snap; the corners stay curved (and anti-aliased).
                let rect = snap.rect(*rect);
                let Some(path) = rounded_rect_path(rect, radii) else {
                    continue;
                };
                let paint = paint_for(color);
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => {
                        target.fill_path(&path, &paint, FillRule::Winding, ts, None);
                    }
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        pm.fill_path(&path, &paint, FillRule::Winding, ts, None);
                    }),
                }
            }
            DisplayItem::Gradient {
                rect,
                tile,
                tiling,
                radii,
                shape,
                repeat,
                stops,
                fixed,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                let (tile, shape) = if *fixed {
                    (
                        moved(
                            *tile,
                            Point {
                                x: sx - cox,
                                y: sy - coy,
                            },
                        ),
                        shape.translated(sx - cox, sy - coy),
                    )
                } else {
                    (*tile, *shape)
                };
                let g = GradientDraw {
                    // The painting area and each tile (the positioning area, which with
                    // `background-size: auto` is a box edge too) snap, like the border ring
                    // over them, so that they do not leave a blend at the edge. The gradient's
                    // shape and the tiles' places keep their own coordinates, so the number
                    // of tiles does not change.
                    rect: snap.rect(*rect),
                    tile,
                    tiling: *tiling,
                    radii,
                    shape,
                    repeat: *repeat,
                    stops,
                    flat,
                    max_tiles: MAX_GRADIENT_TILES,
                    snap: Some(snap),
                };
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => g.draw(target, ts),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        g.draw(pm, ts);
                    }),
                }
            }
            DisplayItem::BorderImage {
                rect,
                slice,
                widths,
                fill,
                repeat,
                shape,
                gradient_repeat,
                stops,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                // The border image area is the border box grown by the outset: a box edge, so
                // it snaps like the border ring inside it, and so do the widths of its pieces
                // (they are the border widths). The slices keep their places in the image,
                // which for a gradient is sized to the area.
                let area = snap.rect(*rect);
                let g = border_image::BorderImageDraw {
                    geometry: border_image::Geometry {
                        area,
                        image: (area.width, area.height),
                        slice: *slice,
                        widths: snap.sides(*widths),
                        fill: *fill,
                        repeat: *repeat,
                    },
                    shape: *shape,
                    repeat: *gradient_repeat,
                    stops,
                    flat,
                };
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => g.draw(target, ts),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        g.draw(pm, ts);
                    }),
                }
            }
            DisplayItem::BorderImageUrl {
                rect,
                slice,
                widths,
                fill,
                repeat,
                image,
                natural,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                let g = border_image::BorderImageImageDraw {
                    geometry: border_image::Geometry {
                        // As for the gradient arm: the area and the piece widths snap.
                        area: snap.rect(*rect),
                        image: *natural,
                        slice: *slice,
                        widths: snap.sides(*widths),
                        fill: *fill,
                        repeat: *repeat,
                    },
                    image,
                    flat,
                };
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => g.draw(target, ts),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        g.draw(pm, ts);
                    }),
                }
            }
            DisplayItem::RoundedBorder {
                rect,
                widths,
                colors,
                styles,
                radii,
            } => {
                if !overlaps(rect.x, rect.x + rect.width, vx0, vx1)
                    || !overlaps(rect.y, rect.y + rect.height, vy0, vy1)
                {
                    continue;
                }
                // The box and the inner edges snap; the corners stay curved.
                let rect = snap.rect(*rect);
                let widths = snap.widths(*widths);
                let faded = fade_edges(*colors, flat);
                let d = to_dev(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => {
                        draw_border(target, ts, rect, widths, faded, *styles, radii, None);
                    }
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        draw_border(pm, ts, rect, widths, faded, *styles, radii, None);
                    }),
                }
            }
            DisplayItem::Text {
                origin,
                font: _,
                font_size,
                color,
                glyphs,
                font_palette,
                skew,
                vertical,
            } => {
                let color = fade(*color, flat);
                // A transparent text colour still paints the palette colours of COLR v0
                // colour glyphs: `GlyphRun::draw` skips the transparent parts.
                let advance: f32 = glyphs.iter().map(|g| g.x_advance).sum();
                let lean = skew_reach(*skew, *font_size);
                let bounds = match vertical {
                    Some(v) => (
                        origin.x.min(v.center) - 2.0 * font_size - lean,
                        origin.x.max(v.center) + 2.0 * font_size + lean,
                        origin.y - 1.5 * font_size,
                        origin.y + advance + 1.5 * font_size,
                    ),
                    None => (
                        origin.x - 0.5 * font_size - lean,
                        origin.x + advance + 0.5 * font_size + lean,
                        origin.y - 1.5 * font_size,
                        origin.y + 0.75 * font_size,
                    ),
                };
                if !overlaps(bounds.0, bounds.1, vx0, vx1)
                    || !overlaps(bounds.2, bounds.3, vy0, vy1)
                {
                    continue;
                }
                let paint = paint_for(color);
                let run = GlyphRun {
                    origin: *origin,
                    size: *font_size,
                    glyphs,
                    skew: *skew,
                    vertical: vertical.as_ref(),
                    palette: Some(font_palette),
                    tint: color,
                };
                // The same generous extent the display list uses.
                let d = to_dev(bounds.0, bounds.2, bounds.1, bounds.3);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => run.draw(target, ts, &paint, &mut cache, fonts),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        run.draw(pm, ts, &paint, &mut cache, fonts);
                    }),
                }
            }
            DisplayItem::TextStroke {
                origin,
                font_size,
                color,
                width,
                glyphs,
                skew,
                vertical,
            } => {
                let color = fade(*color, flat);
                let width = if width.is_finite() {
                    width.clamp(0.0, lode_css::MAX_TEXT_STROKE_WIDTH)
                } else {
                    0.0
                };
                if color.is_transparent() || width <= 0.0 {
                    continue;
                }
                let advance: f32 = glyphs.iter().map(|g| g.x_advance).sum();
                let lean = skew_reach(*skew, *font_size);
                // Matches the display list extent: miter joins may reach 2 half-widths out.
                let pad = 2.0 * width;
                let bounds = match vertical {
                    Some(v) => (
                        origin.x.min(v.center) - 2.0 * font_size - lean - pad,
                        origin.x.max(v.center) + 2.0 * font_size + lean + pad,
                        origin.y - 1.5 * font_size - pad,
                        origin.y + advance + 1.5 * font_size + pad,
                    ),
                    None => (
                        origin.x - 0.5 * font_size - lean - pad,
                        origin.x + advance + 0.5 * font_size + lean + pad,
                        origin.y - 1.5 * font_size - pad,
                        origin.y + 0.75 * font_size + pad,
                    ),
                };
                if !overlaps(bounds.0, bounds.1, vx0, vx1)
                    || !overlaps(bounds.2, bounds.3, vy0, vy1)
                {
                    continue;
                }
                let paint = paint_for(color);
                let run = GlyphRun {
                    origin: *origin,
                    size: *font_size,
                    glyphs,
                    skew: *skew,
                    vertical: vertical.as_ref(),
                    palette: None,
                    tint: color,
                };
                let d = to_dev(bounds.0, bounds.2, bounds.1, bounds.3);
                match place(clip, d, surface) {
                    Place::Skip => {}
                    Place::Direct => run.stroke(target, ts, &paint, &mut cache, fonts, width),
                    Place::Scratch(region) => scratch(target, ox, oy, region, base_ts, |pm, ts| {
                        run.stroke(pm, ts, &paint, &mut cache, fonts, width);
                    }),
                }
            }
        }
    }
    while layers.pop(&mut pm) {}

    // Demultiply in place: the old copy pushed every pixel into a second buffer, which held
    // two full frames at once and cost more than the painting in debug builds.
    let (width, height) = (pm.width(), pm.height());
    let rgba = if scope.premultiplied {
        pm.take()
    } else {
        pm.take_demultiplied()
    };
    let image = Image {
        width,
        height,
        rgba,
    };
    (image, items_visited)
}

/// Encodes an image as PNG (RGBA8). Writing to a `Vec` cannot fail for a
/// well-formed image; if the image is malformed (buffer length does not match
/// the dimensions, or a zero dimension) an empty `Vec` is returned.
pub fn encode_png(image: &Image) -> Vec<u8> {
    encode_png_rgba(image.width, image.height, &image.rgba)
}

/// [`encode_png`] for borrowed pixels: `rgba` is `width * height` straight-alpha RGBA8 pixels,
/// rows top to bottom. The bytes are those of the `png` crate's default settings (adaptive
/// filter, zlib level 6), written without its per-row overhead (see the `png_encode` module).
pub fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let expected = (width as usize) * (height as usize) * 4;
    if width == 0 || height == 0 || rgba.len() != expected {
        return Vec::new();
    }
    png_encode::encode(width, height, rgba).unwrap_or_default()
}

/// Decodes a PNG (any colour type / depth) into straight-alpha RGBA8.
/// Returns `None` for invalid data.
pub fn decode_png(bytes: &[u8]) -> Option<Image> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let n = (info.width as usize) * (info.height as usize);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Indexed => return None,
    };
    if rgba.len() != n * 4 {
        return None;
    }
    Some(Image {
        width: info.width,
        height: info.height,
        rgba,
    })
}

/// Result of [`image_diff`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ImageDiff {
    /// Pixels with any channel differing by more than the tolerance.
    pub differing_pixels: u64,
    /// Largest per-channel absolute difference over all compared pixels.
    pub max_channel_delta: u8,
    /// The images have different dimensions (nothing is compared then).
    pub size_mismatch: bool,
}

/// Compares two images pixel by pixel; a pixel differs when any channel
/// differs by more than `per_channel_tolerance`.
pub fn image_diff(a: &Image, b: &Image, per_channel_tolerance: u8) -> ImageDiff {
    if a.width != b.width || a.height != b.height || a.rgba.len() != b.rgba.len() {
        return ImageDiff {
            differing_pixels: 0,
            max_channel_delta: 0,
            size_mismatch: true,
        };
    }
    let mut differing = 0u64;
    let mut max_delta = 0u8;
    for (pa, pb) in a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)) {
        let d = pa
            .iter()
            .zip(pb)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        max_delta = max_delta.max(d);
        if d > per_channel_tolerance {
            differing += 1;
        }
    }
    ImageDiff {
        differing_pixels: differing,
        max_channel_delta: max_delta,
        size_mismatch: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_css::{ComputedStyle, Overflow};
    use lode_layout::{
        AtomicInline, BoxKind, Dimensions, LayoutBox, LayoutTree, LineBox, Size, TextFragment,
    };
    use lode_text::{Family, FontContext, FontQuery};

    const RED: Color = Color::rgb(255, 0, 0);
    const GREEN: Color = Color::rgb(0, 255, 0);
    const BLUE: Color = Color::rgb(0, 0, 255);

    fn lbox(rect: Rect, bg: Color) -> LayoutBox {
        let style = ComputedStyle {
            background_color: bg,
            ..Default::default()
        };
        LayoutBox {
            order: Default::default(),
            kind: BoxKind::Block,
            node: None,
            style: lode_css::SharedStyle::new(style),
            dimensions: Dimensions {
                content: rect,
                ..Default::default()
            },
            children: Default::default(),
            lines: Default::default(),
            marker: None,
            replaced: None,
            tracks: None,
        }
    }

    fn tree(root: LayoutBox) -> LayoutTree {
        LayoutTree {
            root: Some(root),
            viewport: Size {
                width: 100.0,
                height: 100.0,
            },
            document_height: 100.0,
            document_width: 100.0,
            canvas_background: Color::WHITE,
            scroll_offsets: Default::default(),
            tree_order: Default::default(),
        }
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn fragment(text: &str) -> TextFragment {
        TextFragment {
            node: lode_dom::Document::new().root(),
            text: text.into(),
            font: FontId(0),
            font_size: 16.0,
            color: Color::BLACK,
            stroke_width: 0.0,
            stroke_color: Color::BLACK,
            paint_order: lode_css::PaintOrder::default(),
            font_palette: Default::default(),
            origin: Point { x: 5.0, y: 20.0 },
            glyphs: std::sync::Arc::new([ShapedGlyph {
                font: FontId(0),
                glyph_id: 1,
                cluster: 0,
                x_advance: 8.0,
                x_offset: 0.0,
                y_offset: 0.0,
            }]),
            width: 8.0,
            shadows: vec![],
            decorations: vec![],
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
    fn display_list_order() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::rgb(1, 1, 1));
        root.style.border_width = Edges::all(2.0);
        root.style.border_style = Edges::all(BorderStyle::Solid);
        root.dimensions.border = EdgeSizes {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
        *root.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 10.0, 10.0),
            baseline: 20.0,
            fragments: vec![fragment("a")],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        let mut child = lbox(rect(10.0, 10.0, 20.0, 20.0), Color::rgb(2, 2, 2));
        child.children = vec![lbox(rect(12.0, 12.0, 5.0, 5.0), Color::rgb(3, 3, 3))].into();
        let sibling = lbox(rect(50.0, 50.0, 5.0, 5.0), Color::rgb(4, 4, 4));
        root.children = vec![child, sibling].into();
        let list = build_display_list(&tree(root));
        let kinds: Vec<String> = list
            .items
            .iter()
            .map(|i| match i {
                DisplayItem::SolidRect { color, .. } => format!("rect{}", color.r),
                DisplayItem::Border { .. } => "border".into(),
                DisplayItem::Text { .. } => "text".into(),
                DisplayItem::TextStroke { .. } => "textstroke".into(),
                DisplayItem::RoundedRect { .. } => "rrect".into(),
                DisplayItem::RoundedBorder { .. } => "rborder".into(),
                DisplayItem::Decoration { .. } => "decoration".into(),
                DisplayItem::PushLayer { .. } => "push".into(),
                DisplayItem::PopLayer => "pop".into(),
                DisplayItem::PushClip { .. } => "pushclip".into(),
                DisplayItem::TextShadow { .. } => "textshadow".into(),
                DisplayItem::PopClip => "popclip".into(),
                DisplayItem::Bullet { .. } => "bullet".into(),
                DisplayItem::BoxShadow { .. } => "shadow".into(),
                DisplayItem::Gradient { .. } => "gradient".into(),
                DisplayItem::BorderImage { .. } => "border-image".into(),
                DisplayItem::BorderImageUrl { .. } => "border-image-url".into(),
                DisplayItem::PushTransform { .. } => "pushtransform".into(),
                DisplayItem::PushTransform3d { .. } => "pushtransform3d".into(),
                DisplayItem::PopTransform => "poptransform".into(),
                DisplayItem::PushFixed => "pushfixed".into(),
                DisplayItem::PopFixed => "popfixed".into(),
                DisplayItem::PushSticky { .. } => "pushsticky".into(),
                DisplayItem::PopSticky => "popsticky".into(),
                DisplayItem::PushScroll { .. } => "pushscroll".into(),
                DisplayItem::PopScroll => "popscroll".into(),
                DisplayItem::PushFilter { .. } => "pushfilter".into(),
                DisplayItem::PopFilter => "popfilter".into(),
                DisplayItem::PushBackdropFilter { .. } => "pushbackdropfilter".into(),
                DisplayItem::PopBackdropFilter => "popbackdropfilter".into(),
                DisplayItem::PushBlend { .. } => "pushblend".into(),
                DisplayItem::PopBlend => "popblend".into(),
                DisplayItem::PushBackgroundBlend { .. } => "pushbgblend".into(),
                DisplayItem::PopBackgroundBlend => "popbgblend".into(),
                DisplayItem::PushClipPath { .. } => "pushclippath".into(),
                DisplayItem::PopClipPath => "popclippath".into(),
                DisplayItem::PushMask { .. } => "pushmask".into(),
                DisplayItem::PopMask => "popmask".into(),
                DisplayItem::Image { .. } => "image".into(),
                DisplayItem::ImageView { .. } => "image-view".into(),
                DisplayItem::BackgroundImage { .. } => "bgimage".into(),
            })
            .collect();
        assert_eq!(
            kinds,
            // Block backgrounds first (CSS 2.1 Appendix E step 4), then the inline content.
            ["rect1", "border", "rect2", "rect3", "rect4", "text"]
        );
        assert_eq!(list.background, Color::WHITE);
    }

    #[test]
    fn inline_blocks_paint_in_tree_order_on_their_line() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::rgb(1, 1, 1));
        let text = |c: u8| TextFragment {
            color: Color::rgb(c, 0, 0),
            ..fragment("t")
        };
        // An inline-block (with its own text and a block child) between fragments 10 and 11,
        // and a second one after the last fragment.
        let mut ib = lbox(rect(10.0, 0.0, 20.0, 20.0), Color::rgb(5, 5, 5));
        ib.kind = BoxKind::InlineBlock;
        *ib.lines = vec![LineBox {
            rect: rect(10.0, 0.0, 20.0, 10.0),
            baseline: 8.0,
            fragments: vec![text(12)],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        ib.children = vec![lbox(rect(10.0, 10.0, 5.0, 5.0), Color::rgb(6, 6, 6))].into();
        let mut last = lbox(rect(40.0, 0.0, 5.0, 5.0), Color::rgb(7, 7, 7));
        last.style.opacity = 0.5;
        *root.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 100.0, 20.0),
            baseline: 15.0,
            fragments: vec![text(10), text(11)],
            atomics: vec![
                AtomicInline {
                    before_fragment: 1,
                    layout: ib,
                },
                AtomicInline {
                    before_fragment: 2,
                    layout: last,
                },
            ],
            inline_boxes: vec![],
            vertical: false,
        }];
        root.children = vec![lbox(rect(0.0, 50.0, 5.0, 5.0), Color::rgb(8, 8, 8))].into();
        let list = build_display_list(&tree(root));
        let kinds: Vec<String> = list
            .items
            .iter()
            .map(|i| match i {
                DisplayItem::SolidRect { color, .. } => format!("rect{}", color.r),
                DisplayItem::Text { color, .. } => format!("text{}", color.r),
                DisplayItem::PushLayer { .. } => "push".into(),
                DisplayItem::PopLayer => "pop".into(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                // The block child rect8 paints before any text; inside the inline-block the child
                // block rect6 paints before its text12 (step 4 before step 7).
                "rect1", "rect8", "text10", "rect5", "rect6", "text12", "text11", "push", "rect7",
                "pop"
            ]
        );
    }

    /// Every position in the tree is relative to the content-box origin of the box that holds it:
    /// the painter adds the offsets of all ancestors (children, lines, fragments, inline element
    /// fragments, atomic inlines, list markers, find highlights, hit regions).
    #[test]
    fn offsets_accumulate_through_nested_boxes() {
        // outer at (10, 20); mid at (5, 5) in outer, so its content origin is (15, 25); the
        // leaf box, the line, the marker and the atomic inline are relative to that.
        let mut root = lbox(rect(0.0, 0.0, 200.0, 200.0), Color::TRANSPARENT);
        let mut outer = lbox(rect(10.0, 20.0, 150.0, 150.0), Color::TRANSPARENT);
        let mut mid = lbox(rect(5.0, 5.0, 100.0, 100.0), Color::TRANSPARENT);
        mid.children = vec![lbox(rect(2.0, 3.0, 10.0, 10.0), RED)].into();
        let mut f = fragment("a");
        f.origin = Point { x: 4.0, y: 12.0 };
        f.find = vec![lode_layout::TextSelection {
            shadows: None,
            start: 1.0,
            end: 5.0,
            background: GREEN,
            color: None,
        }];
        let mut inline = inline_box(0, rect(4.0, 1.0, 8.0, 12.0), BLUE, Default::default());
        inline.hittable = false;
        let mut atomic = lbox(rect(30.0, 2.0, 6.0, 6.0), Color::rgb(9, 9, 9));
        atomic.kind = BoxKind::InlineBlock;
        *mid.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 50.0, 14.0),
            baseline: 12.0,
            fragments: vec![f],
            atomics: vec![AtomicInline {
                before_fragment: 1,
                layout: atomic,
            }],
            inline_boxes: vec![inline],
            vertical: false,
        }];
        mid.marker = Some(ListMarker::Bullet {
            shape: BulletShape::Square,
            rect: rect(-8.0, 4.0, 4.0, 4.0),
            color: BLUE,
            image: None,
        });
        outer.children = vec![mid].into();
        root.children = vec![outer].into();
        let list = build_display_list(&tree(root));
        let rects: Vec<Rect> = list
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::SolidRect { rect, .. } | DisplayItem::Bullet { rect, .. } => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        // Content origin of mid: (10 + 5, 20 + 5) = (15, 25).
        assert!(
            rects.contains(&rect(15.0 + 2.0, 25.0 + 3.0, 10.0, 10.0)),
            "child box: {rects:?}"
        );
        assert!(
            rects.contains(&rect(15.0 - 8.0, 25.0 + 4.0, 4.0, 4.0)),
            "marker"
        );
        assert!(
            rects.contains(&rect(15.0 + 4.0, 25.0 + 1.0, 8.0, 12.0)),
            "inline element fragment"
        );
        assert!(
            rects.contains(&rect(15.0 + 30.0, 25.0 + 2.0, 6.0, 6.0)),
            "atomic inline"
        );
        // The find highlight: fragment origin x + start, over the line's height.
        assert!(
            rects.contains(&rect(15.0 + 4.0 + 1.0, 25.0, 4.0, 14.0)),
            "find highlight: {rects:?}"
        );
        let text_origin = list.items.iter().find_map(|i| match i {
            DisplayItem::Text { origin, .. } => Some(*origin),
            _ => None,
        });
        assert_eq!(
            text_origin,
            Some(Point {
                x: 15.0 + 4.0,
                y: 25.0 + 12.0
            })
        );
        // Hit regions are in document px too.
        let (_, hits) = build_display_list_with_hits(&tree({
            let mut r = lbox(rect(0.0, 0.0, 200.0, 200.0), Color::TRANSPARENT);
            let mut o = lbox(rect(10.0, 20.0, 150.0, 150.0), Color::TRANSPARENT);
            o.node = Some(lode_dom::Document::new().root());
            o.children = vec![{
                let mut c = lbox(rect(5.0, 5.0, 10.0, 10.0), Color::TRANSPARENT);
                c.node = Some(lode_dom::Document::new().root());
                c
            }]
            .into();
            r.children = vec![o].into();
            r
        }));
        assert!(
            hits.hit(16.0, 26.0).is_some(),
            "inside the child at (15, 25)"
        );
        assert!(
            hits.hit(6.0, 6.0).is_none(),
            "the child is not at its relative offset"
        );
    }

    #[test]
    fn transparent_and_empty_skipped() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        root.children = vec![lbox(rect(0.0, 0.0, 0.0, 10.0), RED)].into();
        let list = build_display_list(&tree(root));
        assert!(list.items.is_empty());
        let none = LayoutTree {
            root: None,
            ..tree(lbox(rect(0.0, 0.0, 1.0, 1.0), RED))
        };
        assert!(build_display_list(&none).items.is_empty());
    }

    #[test]
    fn deep_tree_does_not_overflow() {
        let mut b = lbox(rect(0.0, 0.0, 10.0, 10.0), RED);
        for _ in 0..50_000 {
            let mut p = lbox(rect(0.0, 0.0, 10.0, 10.0), RED);
            p.children = vec![b].into();
            b = p;
        }
        let t = tree(b);
        assert_eq!(build_display_list(&t).items.len(), 50_001);
        std::mem::forget(t); // avoid recursive drop overflow
    }

    fn fonts() -> FontContext {
        FontContext::with_bundled_fonts()
    }

    #[test]
    fn a_translated_document_paints_like_one_in_a_translate_group() {
        // What `push_frame` moves item by item when a frame's document has scroll groups.
        let rc = |x: f32, y: f32, w: f32, h: f32| Rect {
            x,
            y,
            width: w,
            height: h,
        };
        let radius = Radius {
            x: 6.0,
            y: 6.0,
            ..Radius::default()
        };
        let radii = CornerRadii {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        };
        let blue = Color {
            r: 40,
            g: 90,
            b: 200,
            a: 255,
        };
        let tile = rc(4.0, 40.0, 60.0, 30.0);
        let items = vec![
            DisplayItem::SolidRect {
                rect: rc(2.0, 2.0, 40.0, 20.0),
                color: blue,
            },
            DisplayItem::RoundedRect {
                rect: rc(50.0, 4.0, 30.0, 30.0),
                color: Color::BLACK,
                radii,
            },
            DisplayItem::Gradient {
                rect: tile,
                tile,
                tiling: Tiling::both(tile),
                radii: CornerRadii::default(),
                shape: GradientShape::Linear {
                    start: Point { x: 4.0, y: 40.0 },
                    end: Point { x: 64.0, y: 70.0 },
                },
                repeat: false,
                stops: vec![
                    ColorStop {
                        offset: 0.0,
                        color: blue,
                    },
                    ColorStop {
                        offset: 1.0,
                        color: Color::WHITE,
                    },
                ],
                fixed: false,
            },
            DisplayItem::PushLayer {
                bounds: rc(70.0, 40.0, 30.0, 30.0),
                opacity: 0.5,
            },
            DisplayItem::SolidRect {
                rect: rc(70.0, 40.0, 30.0, 30.0),
                color: Color::BLACK,
            },
            DisplayItem::PopLayer,
            // A rotation (about a point off the box).
            DisplayItem::PushTransform {
                bounds: rc(10.0, 80.0, 20.0, 20.0),
                matrix: [0.8, 0.6, -0.6, 0.8, 60.0, -10.0],
            },
            DisplayItem::SolidRect {
                rect: rc(10.0, 80.0, 20.0, 20.0),
                color: blue,
            },
            DisplayItem::PopTransform,
            DisplayItem::PushClip {
                rect: rc(40.0, 80.0, 40.0, 20.0),
            },
            DisplayItem::PushScroll {
                scroll: ScrollLayer {
                    node: lode_dom::NodeId::alias(1),
                    offset: Point { x: 0.0, y: 7.0 },
                    port: rc(40.0, 80.0, 40.0, 20.0),
                    max_x: 0.0,
                    max_y: 40.0,
                    chain: true,
                },
            },
            DisplayItem::SolidRect {
                rect: rc(40.0, 80.0, 40.0, 10.0),
                color: Color::BLACK,
            },
            DisplayItem::SolidRect {
                rect: rc(40.0, 90.0, 40.0, 30.0),
                color: blue,
            },
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
        ];
        let (dx, dy) = (13.0, 7.0);
        let mut grouped = vec![DisplayItem::PushTransform {
            bounds: rc(-50.0, -50.0, 250.0, 250.0),
            matrix: [1.0, 0.0, 0.0, 1.0, dx, dy],
        }];
        grouped.extend(items.iter().cloned());
        grouped.push(DisplayItem::PopTransform);
        let moved: Vec<DisplayItem> = items
            .iter()
            .map(|i| translated_item(i, dx, dy).expect("a movable item"))
            .collect();
        let f = fonts();
        let a = rasterize(&list(grouped), &f, 140, 130, 1.0);
        let b = rasterize(&list(moved), &f, 140, 130, 1.0);
        let off = a
            .rgba
            .iter()
            .zip(&b.rgba)
            .filter(|(x, y)| x.abs_diff(**y) > 2)
            .count();
        assert!(off <= 8, "{off} channels differ");
        // Clip paths and masks are not moved: the document is painted in a group then.
        let path = DisplayItem::PopClipPath;
        assert!(translated_item(&path, dx, dy).is_none());
    }

    fn list(items: Vec<DisplayItem>) -> DisplayList {
        DisplayList {
            background: Color::WHITE,
            items,
        }
    }

    #[test]
    fn background_and_rect() {
        let l = list(vec![DisplayItem::SolidRect {
            rect: rect(10.0, 10.0, 20.0, 20.0),
            color: RED,
        }]);
        let img = rasterize(&l, &fonts(), 50, 40, 1.0);
        assert_eq!((img.width, img.height), (50, 40));
        assert_eq!(img.pixel(0, 0), [255, 255, 255, 255]);
        assert_eq!(img.pixel(20, 20), [255, 0, 0, 255]);
        assert_eq!(img.pixel(40, 20), [255, 255, 255, 255]);
        assert_eq!(img.pixel(20, 35), [255, 255, 255, 255]);
        let l2 = DisplayList {
            background: Color::rgb(10, 20, 30),
            items: vec![],
        };
        assert_eq!(
            rasterize(&l2, &fonts(), 5, 5, 1.0).pixel(2, 2),
            [10, 20, 30, 255]
        );
    }

    #[test]
    fn scale_doubles_coordinates() {
        let l = list(vec![DisplayItem::SolidRect {
            rect: rect(10.0, 10.0, 10.0, 10.0),
            color: BLUE,
        }]);
        let img = rasterize(&l, &fonts(), 60, 60, 2.0);
        assert_eq!(img.pixel(30, 30), [0, 0, 255, 255]);
        assert_eq!(img.pixel(15, 15), [255, 255, 255, 255]);
        assert_eq!(img.pixel(45, 30), [255, 255, 255, 255]);
        assert_eq!(img.pixel(21, 21), [0, 0, 255, 255]);
    }

    #[test]
    fn border_sides_coloured() {
        let l = list(vec![DisplayItem::Border {
            rect: rect(10.0, 10.0, 60.0, 60.0),
            widths: EdgeSizes {
                top: 10.0,
                right: 10.0,
                bottom: 10.0,
                left: 10.0,
            },
            colors: Edges {
                top: RED,
                right: GREEN,
                bottom: BLUE,
                left: Color::rgb(0, 0, 0),
            },
            styles: Edges::all(BorderStyle::Solid),
        }]);
        let img = rasterize(&l, &fonts(), 80, 80, 1.0);
        assert_eq!(img.pixel(40, 14), [255, 0, 0, 255]);
        assert_eq!(img.pixel(65, 40), [0, 255, 0, 255]);
        assert_eq!(img.pixel(40, 65), [0, 0, 255, 255]);
        assert_eq!(img.pixel(14, 40), [0, 0, 0, 255]);
        // Interior untouched; corner mitre: just above diagonal is top, below is left.
        assert_eq!(img.pixel(40, 40), [255, 255, 255, 255]);
        assert_eq!(img.pixel(12, 17), [0, 0, 0, 255]);
        assert_eq!(img.pixel(17, 12), [255, 0, 0, 255]);
    }

    #[test]
    fn border_skips_non_solid_and_transparent() {
        let mut styles = Edges::all(BorderStyle::Solid);
        styles.top = BorderStyle::None;
        let mut colors = Edges::all(RED);
        colors.bottom = Color::TRANSPARENT;
        let l = list(vec![DisplayItem::Border {
            rect: rect(0.0, 0.0, 40.0, 40.0),
            widths: EdgeSizes {
                top: 5.0,
                right: 5.0,
                bottom: 5.0,
                left: 5.0,
            },
            colors,
            styles,
        }]);
        let img = rasterize(&l, &fonts(), 40, 40, 1.0);
        assert_eq!(img.pixel(20, 2), [255, 255, 255, 255]);
        assert_eq!(img.pixel(20, 37), [255, 255, 255, 255]);
        assert_eq!(img.pixel(2, 20), [255, 0, 0, 255]);
    }

    #[test]
    fn alpha_blend_over_white() {
        let l = list(vec![DisplayItem::SolidRect {
            rect: rect(0.0, 0.0, 10.0, 10.0),
            color: Color {
                r: 0,
                g: 0,
                b: 0,
                a: 128,
            },
        }]);
        let img = rasterize(&l, &fonts(), 10, 10, 1.0);
        let p = img.pixel(5, 5);
        assert!((126..=129).contains(&p[0]), "{p:?}");
        assert_eq!(p[3], 255);
    }

    #[test]
    fn viewport_scroll_moves_content() {
        let l = list(vec![DisplayItem::SolidRect {
            rect: rect(10.0, 100.0, 20.0, 20.0),
            color: RED,
        }]);
        let f = fonts();
        let img = rasterize_viewport(&l, &f, 50, 50, 1.0, Point { x: 0.0, y: 90.0 });
        assert_eq!(img.pixel(20, 20), [255, 0, 0, 255]);
        assert_eq!(img.pixel(20, 5), [255, 255, 255, 255]);
        let img = rasterize_viewport(&l, &f, 50, 50, 1.0, Point { x: 5.0, y: 90.0 });
        assert_eq!(img.pixel(7, 20), [255, 0, 0, 255]);
        assert_eq!(img.pixel(40, 20), [255, 255, 255, 255]);
        assert_eq!(
            rasterize(&l, &f, 50, 50, 1.0).pixel(20, 20),
            [255, 255, 255, 255]
        );
    }

    #[test]
    fn culled_items_do_not_affect_output() {
        let f = fonts();
        let visible = DisplayItem::SolidRect {
            rect: rect(5.0, 5.0, 10.0, 10.0),
            color: RED,
        };
        let mut items: Vec<DisplayItem> = (0..100_000)
            .map(|i| DisplayItem::SolidRect {
                rect: rect(0.0, 1000.0 + i as f32 * 3.0, 40.0, 2.0),
                color: BLUE,
            })
            .collect();
        items.push(visible.clone());
        let start = std::time::Instant::now();
        let big = rasterize(&list(items), &f, 40, 40, 1.0);
        let elapsed = start.elapsed();
        assert_eq!(big, rasterize(&list(vec![visible]), &f, 40, 40, 1.0));
        assert!(elapsed.as_secs() < 5, "{elapsed:?}");
    }

    #[test]
    fn translucent_background_is_opaque() {
        let l = DisplayList {
            background: Color {
                r: 255,
                g: 0,
                b: 0,
                a: 128,
            },
            items: vec![],
        };
        let p = rasterize(&l, &fonts(), 4, 4, 1.0).pixel(1, 1);
        assert_eq!(p[0], 255);
        assert!(
            (126..=129).contains(&p[1]) && (126..=129).contains(&p[2]),
            "{p:?}"
        );
        assert_eq!(p[3], 255);
        let clear = DisplayList {
            background: Color::TRANSPARENT,
            items: vec![],
        };
        assert_eq!(rasterize(&clear, &fonts(), 2, 2, 1.0).pixel(0, 0), [255; 4]);
    }

    #[test]
    fn png_round_trip() {
        let l = list(vec![
            DisplayItem::SolidRect {
                rect: rect(1.0, 1.0, 5.0, 5.0),
                color: RED,
            },
            DisplayItem::SolidRect {
                rect: rect(3.0, 3.0, 5.0, 5.0),
                color: Color {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 100,
                },
            },
        ]);
        let img = rasterize(&l, &fonts(), 12, 9, 1.0);
        let bytes = encode_png(&img);
        assert_eq!(&bytes[..4], &[0x89, b'P', b'N', b'G']);
        assert_eq!(decode_png(&bytes).unwrap(), img);
        assert!(decode_png(b"nope").is_none());
        assert!(
            encode_png(&Image {
                width: 2,
                height: 2,
                rgba: vec![]
            })
            .is_empty()
        );
    }

    #[test]
    fn image_diff_behaviour() {
        let a = Image {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 255, 10, 10, 10, 255],
        };
        let mut b = a.clone();
        assert_eq!(
            image_diff(&a, &b, 0),
            ImageDiff {
                differing_pixels: 0,
                max_channel_delta: 0,
                size_mismatch: false
            }
        );
        b.rgba[4] = 14;
        let d = image_diff(&a, &b, 0);
        assert_eq!((d.differing_pixels, d.max_channel_delta), (1, 4));
        assert_eq!(image_diff(&a, &b, 4).differing_pixels, 0);
        let c = Image {
            width: 1,
            height: 2,
            rgba: a.rgba.clone(),
        };
        assert!(image_diff(&a, &c, 0).size_mismatch);
    }

    #[test]
    fn odd_sizes_do_not_panic() {
        let l = list(vec![DisplayItem::SolidRect {
            rect: rect(0.0, 0.0, 5.0, 5.0),
            color: RED,
        }]);
        let f = fonts();
        let z = rasterize(&l, &f, 0, 0, 1.0);
        assert_eq!((z.width, z.height), (1, 1));
        let h = rasterize(&l, &f, u32::MAX, u32::MAX, 1.0);
        assert!(h.width >= 1 && h.width <= MAX_DIMENSION && h.height >= 1);
        let n = rasterize(&l, &f, 10, 10, f32::NAN);
        assert_eq!(n.pixel(1, 1), [255, 0, 0, 255]);
        let bad = list(vec![DisplayItem::SolidRect {
            rect: rect(f32::NAN, 0.0, f32::INFINITY, 1.0),
            color: RED,
        }]);
        let _ = rasterize(&bad, &f, 10, 10, 1.0);
    }

    #[test]
    fn text_paints_glyph_area_only() {
        let f = fonts();
        let font = f.select(&FontQuery {
            family: Family::SansSerif,
            weight: 400,
            italic: false,
        });
        let run = f.shape(font, 32.0, "Hi");
        let l = list(vec![DisplayItem::Text {
            origin: Point { x: 10.0, y: 50.0 },
            font,
            font_size: 32.0,
            color: Color::BLACK,
            glyphs: run.glyphs.into(),
            font_palette: Default::default(),
            skew: 0.0,
            vertical: None,
        }]);
        let img = rasterize(&l, &f, 200, 100, 1.0);
        let mut inside = 0;
        for y in 20..52 {
            for x in 10..(10 + run.width.ceil() as u32 + 2) {
                if img.pixel(x, y) != [255, 255, 255, 255] {
                    inside += 1;
                }
            }
        }
        assert!(inside > 50, "only {inside} inked pixels");
        for y in 0..100 {
            for x in 120..200 {
                assert_eq!(img.pixel(x, y), [255, 255, 255, 255]);
            }
        }
        assert_eq!(img, rasterize(&l, &f, 200, 100, 1.0));
    }

    // ---------- border-radius ----------

    use lode_css::{BorderRadius, CornerRadius, LengthPercentage};

    fn px_radius(h: f32, v: f32) -> CornerRadius {
        CornerRadius {
            horizontal: LengthPercentage::Px(h),
            vertical: LengthPercentage::Px(v),
        }
    }

    fn uniform_radius(r: f32) -> BorderRadius {
        BorderRadius {
            top_left: px_radius(r, r),
            top_right: px_radius(r, r),
            bottom_right: px_radius(r, r),
            bottom_left: px_radius(r, r),
        }
    }

    fn radii(r: f32) -> CornerRadii {
        let c = Radius {
            x: r,
            y: r,
            ..Radius::default()
        };
        CornerRadii {
            top_left: c,
            top_right: c,
            bottom_right: c,
            bottom_left: c,
        }
    }

    const WHITE_PX: [u8; 4] = [255, 255, 255, 255];
    const RED_PX: [u8; 4] = [255, 0, 0, 255];

    #[test]
    fn radii_resolve_percentages_of_each_axis() {
        let style = BorderRadius {
            top_left: CornerRadius {
                horizontal: LengthPercentage::Percent(10.0),
                vertical: LengthPercentage::Percent(50.0),
            },
            ..BorderRadius::ZERO
        };
        let r = CornerRadii::resolve(&style, 200.0, 40.0);
        assert_eq!(
            r.top_left,
            Radius {
                x: 20.0,
                y: 20.0,
                ..Radius::default()
            }
        );
        assert_eq!(r.top_right, Radius::default());
    }

    #[test]
    fn radii_overlap_scales_by_minimum_factor() {
        // Top side: 80 + 80 = 160 over a width of 100 gives 0.625; the left side
        // (30 + 10 over 200) does not constrain. All four radii scale together.
        let style = BorderRadius {
            top_left: px_radius(80.0, 30.0),
            top_right: px_radius(80.0, 30.0),
            bottom_right: px_radius(16.0, 16.0),
            bottom_left: px_radius(16.0, 16.0),
        };
        let r = CornerRadii::resolve(&style, 100.0, 200.0);
        assert_eq!(
            r.top_left,
            Radius {
                x: 50.0,
                y: 18.75,
                ..Radius::default()
            }
        );
        assert_eq!(
            r.top_right,
            Radius {
                x: 50.0,
                y: 18.75,
                ..Radius::default()
            }
        );
        assert_eq!(
            r.bottom_left,
            Radius {
                x: 10.0,
                y: 10.0,
                ..Radius::default()
            }
        );
        // The most constraining side wins: left side 100 + 100 over height 100 gives 0.5.
        let style = BorderRadius {
            top_left: px_radius(10.0, 100.0),
            bottom_left: px_radius(10.0, 100.0),
            ..BorderRadius::ZERO
        };
        let r = CornerRadii::resolve(&style, 1000.0, 100.0);
        assert_eq!(
            r.top_left,
            Radius {
                x: 5.0,
                y: 50.0,
                ..Radius::default()
            }
        );
        // Radii that fit are unchanged.
        let r = CornerRadii::resolve(&uniform_radius(10.0), 20.0, 20.0);
        assert_eq!(r, radii(10.0));
    }

    #[test]
    fn display_list_emits_rounded_items_only_when_rounded() {
        let mut plain = lbox(rect(0.0, 0.0, 40.0, 40.0), RED);
        plain.style.border_width = Edges::all(2.0);
        plain.style.border_style = Edges::all(BorderStyle::Solid);
        plain.dimensions.border = EdgeSizes {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
        let mut round = plain.clone();
        round.style.border_radius = uniform_radius(8.0);
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        root.children = vec![plain, round].into();
        let list = build_display_list(&tree(root));
        assert_eq!(list.items.len(), 4);
        assert!(matches!(list.items[0], DisplayItem::SolidRect { .. }));
        assert!(matches!(list.items[1], DisplayItem::Border { .. }));
        match &list.items[2] {
            DisplayItem::RoundedRect { radii: r, .. } => assert_eq!(*r, radii(8.0)),
            other => panic!("{other:?}"),
        }
        assert!(matches!(list.items[3], DisplayItem::RoundedBorder { .. }));
        // A zero-size box never gets a rounded item.
        let mut empty = lbox(rect(0.0, 0.0, 0.0, 0.0), RED);
        empty.style.border_radius = uniform_radius(8.0);
        assert!(build_display_list(&tree(empty)).items.is_empty());
    }

    fn rounded_rect_list(r: f32) -> DisplayList {
        list(vec![DisplayItem::RoundedRect {
            rect: rect(10.0, 10.0, 60.0, 60.0),
            color: RED,
            radii: radii(r),
        }])
    }

    #[test]
    fn rounded_background_clips_the_corner() {
        let img = rasterize(&rounded_rect_list(20.0), &fonts(), 80, 80, 1.0);
        // Outside the curve (the corner pixels) is the parent's white; inside is red.
        assert_eq!(img.pixel(10, 10), WHITE_PX);
        assert_eq!(img.pixel(11, 11), WHITE_PX);
        assert_eq!(img.pixel(69, 10), WHITE_PX);
        assert_eq!(img.pixel(10, 69), WHITE_PX);
        assert_eq!(img.pixel(69, 69), WHITE_PX);
        assert_eq!(img.pixel(40, 40), RED_PX);
        assert_eq!(img.pixel(40, 10), RED_PX);
        assert_eq!(img.pixel(10, 40), RED_PX);
        // The arc centre is (30, 30) with radius 20: (17, 17) is at distance ~18.4 (inside),
        // (14, 14) at ~22.6 (outside).
        assert_eq!(img.pixel(17, 17), RED_PX);
        assert_eq!(img.pixel(14, 14), WHITE_PX);
        // Anti-aliased: some edge pixel is a blend.
        let blended = (10..30).any(|y| {
            (10..30).any(|x| {
                let p = img.pixel(x, y);
                p != WHITE_PX && p != RED_PX
            })
        });
        assert!(blended, "expected anti-aliased edge pixels");
    }

    #[test]
    fn rounded_with_scale_and_scroll() {
        let img = rasterize_viewport(
            &rounded_rect_list(20.0),
            &fonts(),
            80,
            80,
            1.0,
            Point { x: 5.0, y: 5.0 },
        );
        // The corner moved to (5, 5).
        assert_eq!(img.pixel(5, 5), WHITE_PX);
        assert_eq!(img.pixel(35, 35), RED_PX);
        let img = rasterize(&rounded_rect_list(20.0), &fonts(), 160, 160, 2.0);
        assert_eq!(img.pixel(20, 20), WHITE_PX);
        assert_eq!(img.pixel(80, 80), RED_PX);
    }

    fn border_item(colors: Edges<Color>, r: f32) -> DisplayList {
        list(vec![DisplayItem::RoundedBorder {
            rect: rect(10.0, 10.0, 60.0, 60.0),
            widths: EdgeSizes {
                top: 6.0,
                right: 6.0,
                bottom: 6.0,
                left: 6.0,
            },
            colors,
            styles: Edges::all(BorderStyle::Solid),
            radii: radii(r),
        }])
    }

    #[test]
    fn rounded_border_ring_has_inner_corner() {
        let img = rasterize(&border_item(Edges::all(RED), 20.0), &fonts(), 80, 80, 1.0);
        // Outer corner is cut away.
        assert_eq!(img.pixel(10, 10), WHITE_PX);
        // Straight parts of the ring.
        assert_eq!(img.pixel(40, 12), RED_PX);
        assert_eq!(img.pixel(12, 40), RED_PX);
        // The interior is untouched.
        assert_eq!(img.pixel(40, 40), WHITE_PX);
        // The inner edge has radius 14 around (30, 30): (24, 24) is inside it (white), while
        // the square inner corner (16, 16) lies outside the curve, so it is ring-coloured.
        assert_eq!(img.pixel(24, 24), WHITE_PX);
        assert_eq!(img.pixel(16, 16), RED_PX);
        assert_eq!(img.pixel(18, 18), RED_PX);
    }

    #[test]
    fn rounded_border_floors_inner_radius_at_zero() {
        // Radius 4 with 6px borders: the inner corner is square.
        let img = rasterize(&border_item(Edges::all(RED), 4.0), &fonts(), 80, 80, 1.0);
        assert_eq!(img.pixel(16, 16), WHITE_PX);
        assert_eq!(img.pixel(15, 16), RED_PX);
        assert_eq!(img.pixel(10, 10), WHITE_PX);
    }

    fn gradient_item(rect_: Rect, tile: Rect, radii: CornerRadii) -> DisplayItem {
        let stop = |offset: f32, c: Color| ColorStop { offset, color: c };
        DisplayItem::Gradient {
            rect: rect_,
            tile,
            tiling: Tiling::both(tile),
            radii,
            shape: GradientShape::Linear {
                start: Point {
                    x: tile.x,
                    y: tile.y,
                },
                end: Point {
                    x: tile.x + tile.width,
                    y: tile.y,
                },
            },
            repeat: false,
            stops: vec![
                stop(0.0, Color::rgb(255, 0, 0)),
                stop(1.0, Color::rgb(0, 0, 255)),
            ],
            fixed: false,
        }
    }

    #[test]
    fn gradient_item_paints_clipped_to_its_rect() {
        let r = rect(10.0, 10.0, 40.0, 20.0);
        let img = rasterize(
            &list(vec![gradient_item(r, r, CornerRadii::ZERO)]),
            &fonts(),
            80,
            60,
            1.0,
        );
        assert!(img.pixel(11, 20)[0] > 240);
        assert!(img.pixel(48, 20)[2] > 240);
        assert_eq!(img.pixel(9, 20), WHITE_PX);
        assert_eq!(img.pixel(50, 20), WHITE_PX);
        assert_eq!(img.pixel(30, 31), WHITE_PX);
    }

    #[test]
    fn gradient_item_respects_rounded_corners_and_flat_opacity() {
        let r = rect(10.0, 10.0, 40.0, 40.0);
        let img = rasterize(
            &list(vec![gradient_item(r, r, radii(15.0))]),
            &fonts(),
            80,
            60,
            1.0,
        );
        assert_eq!(img.pixel(10, 10), WHITE_PX);
        assert_ne!(img.pixel(30, 30), WHITE_PX);
        // In a half-transparent layer the colours fade.
        let faded = rasterize(
            &list(vec![
                DisplayItem::PushLayer {
                    bounds: r,
                    opacity: 0.5,
                },
                gradient_item(r, r, CornerRadii::ZERO),
                DisplayItem::PopLayer,
            ]),
            &fonts(),
            80,
            60,
            1.0,
        );
        let p = faded.pixel(11, 30);
        assert!(p[0] > 240 && p[1] > 100 && p[1] < 150, "{p:?}");
    }

    #[test]
    fn gradient_item_follows_the_corner_shape() {
        let r = rect(10.0, 10.0, 60.0, 60.0);
        let shaped = |shape: CornerShape| {
            let rad = Radius {
                x: 20.0,
                y: 20.0,
                shape,
            };
            CornerRadii {
                top_left: rad,
                top_right: rad,
                bottom_right: rad,
                bottom_left: rad,
            }
        };
        // (14, 14) is at normalized (0.775, 0.775) of the top-left corner square.
        for (shape, painted) in [
            (CornerShape::Square, true),
            (CornerShape::Superellipse(2.0), true),
            (CornerShape::ROUND, false),
            (CornerShape::Superellipse(0.0), false),
            (CornerShape::Superellipse(-1.0), false),
            (CornerShape::Notch, false),
        ] {
            let img = rasterize(
                &list(vec![gradient_item(r, r, shaped(shape))]),
                &fonts(),
                80,
                80,
                1.0,
            );
            assert_eq!(img.pixel(14, 14) != WHITE_PX, painted, "{shape:?}");
            assert_ne!(img.pixel(40, 40), WHITE_PX, "{shape:?}");
        }
    }

    #[test]
    fn gradient_item_survives_hostile_geometry() {
        let r = rect(10.0, 10.0, 40.0, 40.0);
        let bad = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -5.0,
            1e-30,
            1e30,
        ];
        for v in bad {
            for item in [
                gradient_item(r, rect(v, 10.0, 40.0, 40.0), CornerRadii::ZERO),
                gradient_item(r, rect(10.0, 10.0, v, 40.0), radii(5.0)),
                gradient_item(rect(v, v, v, v), r, CornerRadii::ZERO),
                gradient_item(r, rect(10.0, 10.0, 40.0, v), CornerRadii::ZERO),
            ] {
                let _ = rasterize(&list(vec![item]), &fonts(), 80, 60, 1.0);
            }
        }
        // A tiny tile in a big rectangle needs more repeats than allowed: only one tile paints,
        // quickly.
        let tiny = rect(0.0, 0.0, 0.001, 0.001);
        let img = rasterize(
            &list(vec![gradient_item(
                rect(0.0, 0.0, 60.0, 60.0),
                tiny,
                CornerRadii::ZERO,
            )]),
            &fonts(),
            80,
            60,
            1.0,
        );
        assert_eq!(img.pixel(30, 30), WHITE_PX);
    }

    #[test]
    fn gradient_tiles_repeat_into_the_painting_area() {
        // A 20x20 tile at (20, 20) repeating into a 40x40 painting area at (10, 10): the strip
        // left of the tile shows the end (blue) of the previous tile.
        let img = rasterize(
            &list(vec![gradient_item(
                rect(10.0, 10.0, 40.0, 40.0),
                rect(20.0, 20.0, 20.0, 20.0),
                CornerRadii::ZERO,
            )]),
            &fonts(),
            80,
            60,
            1.0,
        );
        assert!(img.pixel(21, 30)[0] > 220, "tile start is red");
        assert!(img.pixel(19, 30)[2] > 220, "previous tile's end is blue");
        assert!(img.pixel(41, 30)[0] > 220, "next tile starts red again");
    }

    // ---- radial, repeating and conic gradients ----

    use lode_css::{
        Gradient, GradientItem, GradientKind, GradientPoint, GradientPosition, RadialExtent,
        RadialSize,
    };

    const LIME: Color = Color::rgb(0, 255, 0);
    const YELLOW: Color = Color::rgb(255, 255, 0);
    const BLUE_C: Color = Color::rgb(0, 0, 255);
    const RED_C: Color = Color::rgb(255, 0, 0);

    fn st(color: Color, pos: Option<GradientPosition>) -> GradientItem {
        GradientItem::Stop {
            color,
            position: pos,
        }
    }

    fn pct(v: f32) -> Option<GradientPosition> {
        Some(GradientPosition::Percent(v))
    }

    fn pxp(v: f32) -> Option<GradientPosition> {
        Some(GradientPosition::Px(v))
    }

    fn at(x_percent: f32, x_px: f32, y_percent: f32, y_px: f32) -> GradientPoint {
        GradientPoint {
            x_percent,
            x_px,
            y_percent,
            y_px,
        }
    }

    fn radial_g(
        size: RadialSize,
        center: GradientPoint,
        repeating: bool,
        items: Vec<GradientItem>,
    ) -> Gradient {
        Gradient {
            interpolation: None,
            kind: GradientKind::Radial { size, center },
            repeating,
            items,
        }
    }

    fn conic_g(
        from: f32,
        center: GradientPoint,
        repeating: bool,
        items: Vec<GradientItem>,
    ) -> Gradient {
        Gradient {
            interpolation: None,
            kind: GradientKind::Conic { from, center },
            repeating,
            items,
        }
    }

    fn linear_g(deg: f32, repeating: bool, items: Vec<GradientItem>) -> Gradient {
        Gradient {
            interpolation: None,
            kind: GradientKind::Linear(lode_css::GradientDirection::Angle(deg)),
            repeating,
            items,
        }
    }

    /// Paints `g` filling a `w` x `h` canvas (box = tile = canvas).
    fn paint_g(g: &Gradient, w: u32, h: u32, radii: CornerRadii, scale: f32) -> Image {
        let r = rect(0.0, 0.0, w as f32, h as f32);
        let item = super::gradient_item(g, r, r, radii).expect("a gradient");
        rasterize(
            &list(vec![item]),
            &fonts(),
            (w as f32 * scale) as u32,
            (h as f32 * scale) as u32,
            scale,
        )
    }

    fn near_px(img: &Image, x: u32, y: u32, want: [u8; 4], tol: i32) {
        let got = img.pixel(x, y);
        assert!(
            got.iter()
                .zip(want)
                .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= tol),
            "({x}, {y}) is {got:?}, want {want:?}"
        );
    }

    fn rb(t: f32) -> [u8; 4] {
        [
            (255.0 * (1.0 - t)).round() as u8,
            0,
            (255.0 * t).round() as u8,
            255,
        ]
    }

    const CIRCLE_CLOSEST: RadialSize = RadialSize::Extent {
        circle: true,
        extent: RadialExtent::ClosestSide,
    };
    const CENTER: GradientPoint = GradientPoint::CENTER;

    #[test]
    fn radial_circle_centre_and_edge_colours() {
        // red at the centre to blue at the closest side (50 px), then padded blue.
        let g = radial_g(
            CIRCLE_CLOSEST,
            CENTER,
            false,
            vec![st(RED_C, None), st(BLUE_C, None)],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        near_px(&img, 50, 50, [250, 0, 5, 255], 8);
        near_px(&img, 75, 50, rb(0.5), 8);
        near_px(&img, 50, 75, rb(0.5), 8);
        near_px(&img, 98, 50, [8, 0, 247, 255], 12);
        // Beyond the closest side the last colour is padded, also in the corners.
        near_px(&img, 1, 1, BLUE_C_PX, 2);
        near_px(&img, 98, 98, BLUE_C_PX, 2);
    }

    const BLUE_C_PX: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn radial_circle_versus_ellipse() {
        let items = || vec![st(RED_C, None), st(BLUE_C, None)];
        // A 100x50 box: the ellipse reaches the sides at 50 and 25, the circle only 25.
        let ellipse = radial_g(
            RadialSize::Extent {
                circle: false,
                extent: RadialExtent::ClosestSide,
            },
            CENTER,
            false,
            items(),
        );
        let circle = radial_g(CIRCLE_CLOSEST, CENTER, false, items());
        let e = paint_g(&ellipse, 100, 50, CornerRadii::ZERO, 1.0);
        let c = paint_g(&circle, 100, 50, CornerRadii::ZERO, 1.0);
        // 30 px right of the centre: ellipse t = 0.6, circle past its edge (blue).
        near_px(&e, 80, 25, rb(0.6), 8);
        near_px(&c, 80, 25, BLUE_C_PX, 4);
        // 20 px above the centre... both reach 0.8 vertically: the same colour.
        near_px(&e, 50, 5, rb(0.8), 8);
        near_px(&c, 50, 5, rb(0.8), 8);
        // The ellipse is symmetric in its own axes: 25 px right is as far as 12.5 px down.
        near_px(&e, 75, 25, rb(0.5), 8);
        near_px(&e, 50, 37, rb(0.5), 14);
    }

    #[test]
    fn radial_closest_and_farthest_side_with_an_offset_centre() {
        let items = || vec![st(RED_C, None), st(BLUE_C, None)];
        let centre = at(0.0, 20.0, 50.0, 0.0);
        let closest = radial_g(CIRCLE_CLOSEST, centre, false, items());
        let farthest = radial_g(
            RadialSize::Extent {
                circle: true,
                extent: RadialExtent::FarthestSide,
            },
            centre,
            false,
            items(),
        );
        let a = paint_g(&closest, 100, 100, CornerRadii::ZERO, 1.0);
        let b = paint_g(&farthest, 100, 100, CornerRadii::ZERO, 1.0);
        // Closest side is the left edge, 20 px away.
        near_px(&a, 30, 50, rb(0.5), 14);
        near_px(&a, 45, 50, BLUE_C_PX, 4);
        near_px(&a, 20, 50, [252, 0, 3, 255], 20);
        // Farthest side is the right edge, 80 px away.
        near_px(&b, 60, 50, rb(0.5), 8);
        near_px(&b, 40, 50, rb(0.25), 8);
        near_px(&b, 98, 50, [0, 0, 255, 255], 8);
    }

    #[test]
    fn radial_corner_sizes() {
        let items = || vec![st(RED_C, None), st(BLUE_C, None)];
        // Centred in a 100x100 box: farthest-corner circle radius 70.7, closest-corner too.
        let g = radial_g(
            RadialSize::Extent {
                circle: true,
                extent: RadialExtent::FarthestCorner,
            },
            CENTER,
            false,
            items(),
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        near_px(&img, 50, 50, [252, 0, 3, 255], 6);
        near_px(&img, 1, 1, [3, 0, 252, 255], 8);
        // The ellipse form reaches the corner too, so the corner is nearly the last colour.
        let e = radial_g(
            RadialSize::Extent {
                circle: false,
                extent: RadialExtent::FarthestCorner,
            },
            CENTER,
            false,
            items(),
        );
        let img = paint_g(&e, 100, 60, CornerRadii::ZERO, 1.0);
        near_px(&img, 1, 1, [4, 0, 251, 255], 12);
        near_px(&img, 98, 58, [4, 0, 251, 255], 12);
    }

    #[test]
    fn radial_explicit_sizes_and_stop_lengths() {
        // A circle of radius 40 with stops in px: red until 10px, blue from 30px.
        let g = radial_g(
            RadialSize::Circle(40.0),
            CENTER,
            false,
            vec![st(RED_C, pxp(10.0)), st(BLUE_C, pxp(30.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        near_px(&img, 55, 50, RED_PX_C, 3);
        near_px(&img, 70, 50, rb(0.5), 8);
        near_px(&img, 85, 50, BLUE_C_PX, 3);
        // A percentage ellipse: 20% x 40% of a 100x100 box is 20 by 40.
        let g = radial_g(
            RadialSize::Ellipse(
                GradientPosition::Percent(20.0),
                GradientPosition::Percent(40.0),
            ),
            CENTER,
            false,
            vec![st(RED_C, None), st(BLUE_C, None)],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        near_px(&img, 60, 50, rb(0.5), 8);
        near_px(&img, 50, 70, rb(0.5), 8);
        near_px(&img, 50, 95, BLUE_C_PX, 3);
    }

    const RED_PX_C: [u8; 4] = [255, 0, 0, 255];

    #[test]
    fn repeating_linear_gradient_repeats_its_pattern() {
        // Period 10 px along x: red at 0, blue at 10.
        let g = linear_g(90.0, true, vec![st(RED_C, pxp(0.0)), st(BLUE_C, pxp(10.0))]);
        let img = paint_g(&g, 100, 20, CornerRadii::ZERO, 1.0);
        for k in 0..9 {
            let x = k * 10;
            near_px(&img, x, 10, rb(0.05), 8);
            near_px(&img, x + 4, 10, rb(0.45), 8);
            near_px(&img, x + 9, 10, rb(0.95), 8);
        }
        // A pattern that does not start at 0 (5px red, 15px blue) repeats backwards too.
        let g = linear_g(90.0, true, vec![st(RED_C, pxp(5.0)), st(BLUE_C, pxp(15.0))]);
        let img = paint_g(&g, 100, 20, CornerRadii::ZERO, 1.0);
        near_px(&img, 5, 10, rb(0.05), 8);
        near_px(&img, 10, 10, rb(0.55), 8);
        near_px(&img, 14, 10, rb(0.95), 8);
        near_px(&img, 15, 10, rb(0.05), 8);
        // Before the first stop: 2.5 px is 7.5 px into the previous period.
        near_px(&img, 2, 10, rb(0.75), 12);
        near_px(&img, 44, 10, rb(0.95), 8);
        near_px(&img, 45, 10, rb(0.05), 8);
    }

    #[test]
    fn repeating_pattern_with_hard_stops_and_percentages() {
        // `repeating-linear-gradient(to right, red 0 10%, blue 10% 20%)` on 100 px: 20 px period.
        let g = linear_g(
            90.0,
            true,
            vec![
                st(RED_C, pct(0.0)),
                st(RED_C, pct(10.0)),
                st(BLUE_C, pct(10.0)),
                st(BLUE_C, pct(20.0)),
            ],
        );
        let img = paint_g(&g, 100, 20, CornerRadii::ZERO, 1.0);
        for k in 0..5 {
            near_px(&img, k * 20 + 5, 10, RED_PX_C, 2);
            near_px(&img, k * 20 + 15, 10, BLUE_C_PX, 2);
        }
    }

    #[test]
    fn repeating_radial_gradient_repeats_rings() {
        let g = radial_g(
            RadialSize::Circle(10.0),
            CENTER,
            true,
            vec![st(RED_C, pxp(0.0)), st(BLUE_C, pxp(10.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        for k in 0..4 {
            near_px(&img, 50 + k * 10 + 5, 50, rb(0.5), 14);
            near_px(&img, 50, 50 + k * 10 + 5, rb(0.5), 14);
            near_px(&img, 50 - k * 10 - 5, 50, rb(0.5), 14);
        }
        // Not padded: far from the centre there are still rings.
        near_px(&img, 50 + 44, 50, rb(0.4), 25);
    }

    #[test]
    fn repeating_with_a_zero_period_is_the_average_colour() {
        for g in [
            linear_g(
                90.0,
                true,
                vec![st(RED_C, pxp(10.0)), st(BLUE_C, pxp(10.0))],
            ),
            radial_g(
                CIRCLE_CLOSEST,
                CENTER,
                true,
                vec![st(RED_C, pxp(5.0)), st(BLUE_C, pxp(5.0))],
            ),
            conic_g(
                0.0,
                CENTER,
                true,
                vec![st(RED_C, pct(30.0)), st(BLUE_C, pct(30.0))],
            ),
        ] {
            let img = paint_g(&g, 60, 60, CornerRadii::ZERO, 1.0);
            for (x, y) in [(2, 2), (30, 30), (57, 40)] {
                near_px(&img, x, y, [128, 0, 128, 255], 2);
            }
        }
        // A non-repeating gradient with equal positions is a hard edge, not an average.
        let g = linear_g(
            90.0,
            false,
            vec![st(RED_C, pxp(30.0)), st(BLUE_C, pxp(30.0))],
        );
        let img = paint_g(&g, 60, 20, CornerRadii::ZERO, 1.0);
        near_px(&img, 10, 10, RED_PX_C, 2);
        near_px(&img, 50, 10, BLUE_C_PX, 2);
    }

    #[test]
    fn conic_colours_at_the_cardinal_angles() {
        // red at 0 degrees to blue at 180 degrees (50%), blue after.
        let g = conic_g(
            0.0,
            CENTER,
            false,
            vec![st(RED_C, pct(0.0)), st(BLUE_C, pct(50.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        // 0 degrees: straight up, just right of the vertical axis.
        near_px(&img, 51, 5, rb(0.0), 12);
        // 90 degrees: straight right, halfway.
        near_px(&img, 95, 51, rb(0.5), 8);
        // 180 degrees: straight down, the end colour.
        near_px(&img, 51, 95, rb(1.0), 12);
        // 270 degrees: padded with the last colour.
        near_px(&img, 5, 51, rb(1.0), 2);
        // Just left of the top axis (359 degrees) is blue: the gradient does not wrap.
        near_px(&img, 49, 5, rb(1.0), 2);
        // The same angle at another radius has the same colour.
        near_px(&img, 70, 51, img.pixel(95, 51), 6);
    }

    #[test]
    fn conic_from_angle_and_position() {
        // `from 90deg`: the colour at 0% starts pointing right.
        let g = conic_g(
            90.0,
            CENTER,
            false,
            vec![st(RED_C, pct(0.0)), st(BLUE_C, pct(100.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        near_px(&img, 95, 52, rb(0.0), 12);
        near_px(&img, 51, 95, rb(0.25), 8);
        near_px(&img, 5, 51, rb(0.5), 8);
        near_px(&img, 49, 5, rb(0.75), 8);
        // `at 25% 25%`: straight right of that point is 90 degrees.
        let g = conic_g(
            0.0,
            at(25.0, 0.0, 25.0, 0.0),
            false,
            vec![st(RED_C, pct(0.0)), st(BLUE_C, pct(100.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        near_px(&img, 90, 26, rb(0.25), 8);
        near_px(&img, 25, 90, rb(0.5), 8);
        near_px(&img, 5, 26, rb(0.75), 8);
        // A centre outside the box still works.
        let g = conic_g(
            0.0,
            at(0.0, -50.0, 0.0, -50.0),
            false,
            vec![st(RED_C, pct(0.0)), st(BLUE_C, pct(100.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        // Down-right of the centre (135 degrees): 0.375.
        near_px(&img, 50, 50, rb(0.375), 10);
    }

    #[test]
    fn conic_hard_stops_make_quadrants() {
        let g = conic_g(
            0.0,
            CENTER,
            false,
            vec![
                st(RED_C, pct(0.0)),
                st(RED_C, pct(25.0)),
                st(LIME, pct(25.0)),
                st(LIME, pct(50.0)),
                st(BLUE_C, pct(50.0)),
                st(BLUE_C, pct(75.0)),
                st(YELLOW, pct(75.0)),
            ],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        near_px(&img, 80, 20, RED_PX_C, 0);
        near_px(&img, 80, 80, [0, 255, 0, 255], 0);
        near_px(&img, 20, 80, BLUE_C_PX, 0);
        near_px(&img, 20, 20, [255, 255, 0, 255], 0);
    }

    #[test]
    fn repeating_conic_repeats_every_period() {
        // red at 0 to blue at 25% (90 degrees), repeated four times.
        let g = conic_g(
            0.0,
            CENTER,
            true,
            vec![st(RED_C, pct(0.0)), st(BLUE_C, pct(25.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        // 45 degrees into each quadrant: halfway.
        for (x, y) in [(80, 20), (80, 80), (20, 80), (20, 20)] {
            near_px(&img, x, y, rb(0.5), 8);
        }
        // Just after each quadrant boundary: red.
        near_px(&img, 51, 5, rb(0.0), 14);
        near_px(&img, 95, 51, rb(0.0), 14);
        near_px(&img, 49, 95, rb(0.0), 14);
        near_px(&img, 5, 49, rb(0.0), 14);
        // Phase: a pattern starting at 10% repeats backwards.
        let g = conic_g(
            0.0,
            CENTER,
            true,
            vec![st(RED_C, pct(10.0)), st(BLUE_C, pct(35.0))],
        );
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 1.0);
        // 5% (18 degrees) is 20% into the previous period.. i.e. 80% through: 0.8.
        let (x, y) = (
            50.0 + 40.0 * 18.0f32.to_radians().sin(),
            50.0 - 40.0 * 18.0f32.to_radians().cos(),
        );
        near_px(&img, x as u32, y as u32, rb(0.8), 16);
    }

    #[test]
    fn conic_is_clipped_by_rounded_corners_and_fades_with_opacity() {
        let g = conic_g(
            0.0,
            CENTER,
            false,
            vec![st(RED_C, pct(0.0)), st(BLUE_C, pct(100.0))],
        );
        let img = paint_g(&g, 80, 80, radii(30.0), 1.0);
        assert_eq!(img.pixel(0, 0), WHITE_PX);
        assert_eq!(img.pixel(79, 79), WHITE_PX);
        assert_ne!(img.pixel(40, 40), WHITE_PX);
        assert_ne!(img.pixel(40, 2), WHITE_PX);
        // In a half-transparent layer the colours fade towards white.
        let r = rect(0.0, 0.0, 80.0, 80.0);
        let item = super::gradient_item(&g, r, r, CornerRadii::ZERO).unwrap();
        let faded = rasterize(
            &list(vec![
                DisplayItem::PushLayer {
                    bounds: r,
                    opacity: 0.5,
                },
                item,
                DisplayItem::PopLayer,
            ]),
            &fonts(),
            80,
            80,
            1.0,
        );
        // Just right of the top axis the colour is red at 50%: pink.
        near_px(&faded, 41, 5, [255, 128, 128, 255], 14);
    }

    #[test]
    fn conic_tiles_repeat_and_scaled_output_keeps_the_angles() {
        let g = conic_g(
            0.0,
            CENTER,
            false,
            vec![st(RED_C, pct(0.0)), st(BLUE_C, pct(100.0))],
        );
        // A 20x20 tile at (20, 20) repeating into a 40x40 painting area at (10, 10).
        let outer = rect(10.0, 10.0, 40.0, 40.0);
        let tile = rect(20.0, 20.0, 20.0, 20.0);
        let item = super::gradient_item(&g, outer, tile, CornerRadii::ZERO).unwrap();
        let img = rasterize(&list(vec![item]), &fonts(), 80, 60, 1.0);
        // The pixel left of the tile is the same place of the previous tile as its mirror.
        assert_eq!(img.pixel(15, 25), img.pixel(35, 25));
        assert_eq!(img.pixel(25, 15), img.pixel(25, 35));
        assert_eq!(img.pixel(45, 45), img.pixel(25, 25));
        assert_eq!(img.pixel(9, 25), WHITE_PX);
        // Scale 2: the colour at 90 degrees is unchanged and the canvas is twice as big.
        let img = paint_g(&g, 100, 100, CornerRadii::ZERO, 2.0);
        near_px(&img, 190, 102, rb(0.25), 8);
        near_px(&img, 102, 190, rb(0.5), 8);
    }

    #[test]
    fn new_gradient_kinds_survive_hostile_input() {
        let weird = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -5.0,
            1e-30,
            1e30,
            f32::MAX,
        ];
        let items = || vec![st(RED_C, None), st(BLUE_C, None)];
        let r = rect(0.0, 0.0, 40.0, 40.0);
        for v in weird {
            let kinds = [
                radial_g(RadialSize::Circle(v), at(v, v, v, v), false, items()),
                radial_g(
                    RadialSize::Ellipse(GradientPosition::Px(v), GradientPosition::Percent(v)),
                    CENTER,
                    true,
                    items(),
                ),
                radial_g(
                    CIRCLE_CLOSEST,
                    at(50.0, 0.0, 0.0, v),
                    true,
                    vec![st(RED_C, pxp(v)), st(BLUE_C, pxp(-v))],
                ),
                conic_g(v, at(v, 0.0, 50.0, v), false, items()),
                conic_g(
                    v,
                    CENTER,
                    true,
                    vec![st(RED_C, pct(v)), st(BLUE_C, pct(0.5))],
                ),
                conic_g(
                    10.0,
                    CENTER,
                    true,
                    vec![st(RED_C, pct(-v)), st(BLUE_C, pct(v))],
                ),
                linear_g(v, true, vec![st(RED_C, pxp(v)), st(BLUE_C, pxp(1.0))]),
                linear_g(45.0, true, vec![st(RED_C, pct(v)), st(BLUE_C, pct(v))]),
            ];
            for g in &kinds {
                for (w, h) in [(40.0, 40.0), (v, 40.0), (40.0, v), (0.0, 0.0)] {
                    if let Some(item) = super::gradient_item(g, r, rect(0.0, 0.0, w, h), radii(5.0))
                    {
                        let _ = rasterize(&list(vec![item]), &fonts(), 40, 40, 1.0);
                    }
                }
                if let Some(item) = super::gradient_item(g, r, r, CornerRadii::ZERO) {
                    let _ = rasterize(&list(vec![item]), &fonts(), 40, 40, 1.0);
                }
            }
        }
        // A zero-size box has no gradient at all.
        let g = conic_g(0.0, CENTER, false, items());
        assert!(
            super::gradient_item(&g, r, rect(0.0, 0.0, 0.0, 10.0), CornerRadii::ZERO).is_none()
        );
    }

    #[test]
    fn rounded_border_mixed_colours_clipped_to_ring() {
        let colors = Edges {
            top: RED,
            right: GREEN,
            bottom: BLUE,
            left: Color::BLACK,
        };
        let img = rasterize(&border_item(colors, 20.0), &fonts(), 80, 80, 1.0);
        assert_eq!(img.pixel(40, 12), RED_PX);
        assert_eq!(img.pixel(67, 40), [0, 255, 0, 255]);
        assert_eq!(img.pixel(40, 67), [0, 0, 255, 255]);
        assert_eq!(img.pixel(12, 40), [0, 0, 0, 255]);
        // The outer corner and the interior stay clear although the side trapezoids reach
        // into them.
        assert_eq!(img.pixel(10, 10), WHITE_PX);
        assert_eq!(img.pixel(11, 11), WHITE_PX);
        assert_eq!(img.pixel(24, 24), WHITE_PX);
        assert_eq!(img.pixel(40, 40), WHITE_PX);
        // In the top-left curve the mitre still splits black (left) from red (top).
        assert_eq!(img.pixel(14, 20), [0, 0, 0, 255]);
        assert_eq!(img.pixel(20, 14), RED_PX);
    }

    #[test]
    fn rounded_items_are_culled() {
        let l = list(vec![DisplayItem::RoundedRect {
            rect: rect(1000.0, 1000.0, 50.0, 50.0),
            color: RED,
            radii: radii(10.0),
        }]);
        let img = rasterize(&l, &fonts(), 20, 20, 1.0);
        assert!(img.rgba.chunks_exact(4).all(|p| p == WHITE_PX));
    }

    #[test]
    fn huge_zero_and_non_finite_radii_do_not_panic() {
        let weird = [
            f32::MAX,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            -5.0,
            0.0,
            1e30,
            1e-30,
        ];
        let sizes = [
            (0.0, 0.0),
            (0.0, 10.0),
            (10.0, 0.0),
            (-4.0, 4.0),
            (f32::NAN, 10.0),
            (f32::INFINITY, 10.0),
            (1e30, 1e30),
            (30.0, 30.0),
        ];
        for &r in &weird {
            for lp in [LengthPercentage::Percent(r), LengthPercentage::Px(r)] {
                let c = CornerRadius {
                    horizontal: lp.clone(),
                    vertical: lp,
                };
                let style = BorderRadius {
                    top_left: c.clone(),
                    top_right: c.clone(),
                    bottom_right: c.clone(),
                    bottom_left: c,
                };
                for &(w, h) in &sizes {
                    let radii = CornerRadii::resolve(&style, w, h);
                    for r in [
                        radii.top_left,
                        radii.top_right,
                        radii.bottom_right,
                        radii.bottom_left,
                    ] {
                        assert!(r.x.is_finite() && r.x >= 0.0, "{r:?}");
                        assert!(r.y.is_finite() && r.y >= 0.0, "{r:?}");
                    }
                    let rc = rect(5.0, 5.0, w, h);
                    let l = list(vec![
                        DisplayItem::RoundedRect {
                            rect: rc,
                            color: RED,
                            radii,
                        },
                        DisplayItem::RoundedBorder {
                            rect: rc,
                            widths: EdgeSizes {
                                top: 3.0,
                                right: f32::NAN,
                                bottom: 1e30,
                                left: -2.0,
                            },
                            colors: Edges {
                                top: RED,
                                right: GREEN,
                                bottom: BLUE,
                                left: RED,
                            },
                            styles: Edges::all(BorderStyle::Solid),
                            radii,
                        },
                    ]);
                    let img = rasterize(&l, &fonts(), 40, 40, 1.0);
                    assert_eq!((img.width, img.height), (40, 40));
                }
            }
        }
        // Radii handed straight to the rasterizer (not through `resolve`) are tolerated too.
        let wild = CornerRadii {
            top_left: Radius {
                x: f32::NAN,
                y: f32::INFINITY,
                ..Radius::default()
            },
            top_right: Radius {
                x: 1e30,
                y: -1.0,
                ..Radius::default()
            },
            bottom_right: Radius {
                x: f32::MAX,
                y: f32::MAX,
                ..Radius::default()
            },
            bottom_left: Radius {
                x: 0.0,
                y: f32::NEG_INFINITY,
                ..Radius::default()
            },
        };
        let l = list(vec![
            DisplayItem::RoundedRect {
                rect: rect(0.0, 0.0, 30.0, 30.0),
                color: RED,
                radii: wild,
            },
            DisplayItem::RoundedBorder {
                rect: rect(0.0, 0.0, 30.0, 30.0),
                widths: EdgeSizes {
                    top: 2.0,
                    right: 2.0,
                    bottom: 2.0,
                    left: 2.0,
                },
                colors: Edges::all(GREEN),
                styles: Edges::all(BorderStyle::Solid),
                radii: wild,
            },
        ]);
        let _ = rasterize(&l, &fonts(), 40, 40, 1.0);
    }

    // ---------------------------------------- text decoration and opacity

    use lode_layout::DecorationLine;

    fn decorated_fragment(lines: Vec<DecorationLine>) -> TextFragment {
        TextFragment {
            decorations: lines,
            ..fragment("a")
        }
    }

    fn dline(kind: DecorationKind, y: f32, color: Color) -> DecorationLine {
        DecorationLine {
            kind,
            color,
            style: lode_css::TextDecorationStyle::Solid,
            x: 0.0,
            width: 8.0,
            y,
            thickness: 2.0,
            second: 3.0,
        }
    }

    #[test]
    fn decoration_strokes_per_style_and_the_segment_cap() {
        use lode_css::TextDecorationStyle as S;
        let strokes = |w: f32, t: f32, st| decoration_strokes(10.0, w, 20.0, (t, t + 1.0), st);
        assert_eq!(strokes(100.0, 2.0, S::Solid).len(), 1);
        let d = strokes(100.0, 2.0, S::Double);
        assert_eq!((d[0].y, d[1].y), (20.0, 23.0));
        // Dots: 2px every 4px; the last one is cut at the end of the line.
        let dots = strokes(30.0, 2.0, S::Dotted);
        assert_eq!(dots.len(), 8);
        assert_eq!(dots[7].x + dots[7].width, 40.0);
        let dashes = strokes(30.0, 2.0, S::Dashed);
        assert_eq!((dashes[0].width, dashes[1].x - dashes[0].x), (6.0, 8.0));
        // Wavy moves up and down in a four step period.
        let wave = strokes(40.0, 2.0, S::Wavy);
        let ys: Vec<f32> = wave.iter().take(5).map(|r| r.y).collect();
        assert_eq!(ys, vec![20.0, 21.0, 22.0, 21.0, 20.0]);
        // Hostile widths and thicknesses never exceed the cap and always cover the line.
        for st in [S::Dotted, S::Dashed, S::Wavy] {
            let r = strokes(1.0e6, 1.0, st);
            assert!(r.len() <= MAX_DECORATION_SEGMENTS, "{st:?} {}", r.len());
            assert!(r.len() > MAX_DECORATION_SEGMENTS / 2);
        }
        assert!(strokes(f32::MAX, 1.0, S::Wavy).len() <= MAX_DECORATION_SEGMENTS);
    }

    fn with_opacity(mut b: LayoutBox, o: f32) -> LayoutBox {
        b.style.opacity = o;
        b
    }

    #[test]
    fn decorations_surround_text_in_paint_order() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        *root.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 10.0, 10.0),
            baseline: 20.0,
            fragments: vec![decorated_fragment(vec![
                dline(DecorationKind::LineThrough, 15.0, GREEN),
                dline(DecorationKind::Underline, 22.0, RED),
                dline(DecorationKind::Overline, 8.0, BLUE),
            ])],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        let list = build_display_list(&tree(root));
        let kinds: Vec<String> = list
            .items
            .iter()
            .map(|i| match i {
                DisplayItem::Decoration { kind, rect, color } => {
                    format!(
                        "{kind:?}@{},{},{}x{}/{}",
                        rect.x, rect.y, rect.width, rect.height, color.r
                    )
                }
                DisplayItem::Text { .. } => "text".into(),
                other => format!("{other:?}"),
            })
            .collect();
        // One line per decoration, spanning the fragment (x 5, width 8); underline and overline
        // under the text, line-through over it.
        assert_eq!(
            kinds,
            [
                "Underline@5,22,8x2/255",
                "Overline@5,8,8x2/0",
                "text",
                "LineThrough@5,15,8x2/0",
            ]
        );
    }

    #[test]
    fn invisible_decorations_and_fragments_are_not_emitted() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut hidden = decorated_fragment(vec![dline(DecorationKind::Underline, 22.0, RED)]);
        hidden.opacity = 0.0;
        let transparent = decorated_fragment(vec![dline(
            DecorationKind::Underline,
            22.0,
            Color::TRANSPARENT,
        )]);
        let mut empty_width = decorated_fragment(vec![dline(DecorationKind::Underline, 1.0, RED)]);
        empty_width.width = 0.0;
        *root.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 10.0, 10.0),
            baseline: 20.0,
            fragments: vec![hidden, transparent, empty_width],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        let list = build_display_list(&tree(root));
        let kinds: Vec<&str> = list
            .items
            .iter()
            .map(|i| match i {
                DisplayItem::Decoration { .. } => "decoration",
                DisplayItem::Text { .. } => "text",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["text", "text"]);
    }

    #[test]
    fn inline_opacity_fades_text_and_decoration_colours() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut f = decorated_fragment(vec![dline(DecorationKind::Underline, 22.0, RED)]);
        f.opacity = 0.5;
        *root.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 10.0, 10.0),
            baseline: 20.0,
            fragments: vec![f],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        let list = build_display_list(&tree(root));
        match (&list.items[0], &list.items[1]) {
            (DisplayItem::Decoration { color: d, .. }, DisplayItem::Text { color: t, .. }) => {
                assert_eq!(d.a, 128);
                assert_eq!(t.a, 128);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn opacity_wraps_a_box_and_its_subtree_in_a_layer() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut group = with_opacity(lbox(rect(10.0, 10.0, 30.0, 20.0), RED), 0.5);
        // Children are relative to the parent's content-box origin (10, 10).
        group.children = vec![lbox(rect(10.0, 5.0, 40.0, 40.0), BLUE)].into();
        let after = lbox(rect(70.0, 70.0, 5.0, 5.0), GREEN);
        root.children = vec![group, after].into();
        let list = build_display_list(&tree(root));
        assert_eq!(list.items.len(), 5, "{:?}", list.items);
        // The group is a stacking context, painted after the in-flow `after`. Its bounds are the
        // union of everything painted inside it (not the siblings).
        assert!(matches!(list.items[0], DisplayItem::SolidRect { color, .. } if color == GREEN));
        assert_eq!(
            list.items[1],
            DisplayItem::PushLayer {
                bounds: rect(10.0, 10.0, 50.0, 45.0),
                opacity: 0.5
            }
        );
        assert!(matches!(list.items[2], DisplayItem::SolidRect { color, .. } if color == RED));
        assert!(matches!(list.items[3], DisplayItem::SolidRect { color, .. } if color == BLUE));
        assert_eq!(list.items[4], DisplayItem::PopLayer);
    }

    #[test]
    fn opacity_zero_paints_nothing_and_full_opacity_makes_no_layer() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut hidden = with_opacity(lbox(rect(0.0, 0.0, 10.0, 10.0), RED), 0.0);
        hidden.children = vec![lbox(rect(0.0, 0.0, 5.0, 5.0), BLUE)].into();
        let opaque = with_opacity(lbox(rect(20.0, 0.0, 10.0, 10.0), GREEN), 1.0);
        root.children = vec![hidden, opaque].into();
        let list = build_display_list(&tree(root));
        assert_eq!(list.items.len(), 1);
        assert!(matches!(list.items[0], DisplayItem::SolidRect { color, .. } if color == GREEN));
        // NaN opacity is treated as 1.
        let mut nan = lbox(rect(0.0, 0.0, 10.0, 10.0), RED);
        nan.style.opacity = f32::NAN;
        assert_eq!(build_display_list(&tree(nan)).items.len(), 1);
    }

    #[test]
    fn empty_layers_are_dropped_and_nested_bounds_propagate() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let empty = with_opacity(lbox(rect(0.0, 0.0, 10.0, 10.0), Color::TRANSPARENT), 0.5);
        let mut outer = with_opacity(lbox(rect(0.0, 0.0, 10.0, 10.0), Color::TRANSPARENT), 0.5);
        outer.children = vec![with_opacity(lbox(rect(30.0, 40.0, 10.0, 10.0), RED), 0.5)].into();
        root.children = vec![empty, outer].into();
        let list = build_display_list(&tree(root));
        let pushes: Vec<Rect> = list
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::PushLayer { bounds, .. } => Some(*bounds),
                _ => None,
            })
            .collect();
        assert_eq!(
            pushes,
            [rect(30.0, 40.0, 10.0, 10.0), rect(30.0, 40.0, 10.0, 10.0)]
        );
        let pops = list
            .items
            .iter()
            .filter(|i| **i == DisplayItem::PopLayer)
            .count();
        assert_eq!(pops, 2);
    }

    fn pixel_diff(a: [u8; 4], b: [u8; 4]) -> u8 {
        a.iter()
            .zip(&b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn underline_renders_as_a_crisp_line() {
        let l = list(vec![DisplayItem::Decoration {
            kind: DecorationKind::Underline,
            rect: rect(10.0, 20.0, 30.0, 2.0),
            color: Color::rgb(0, 0, 200),
        }]);
        let img = rasterize(&l, &fonts(), 60, 40, 1.0);
        for x in [10, 25, 39] {
            assert_eq!(img.pixel(x, 20), [0, 0, 200, 255], "x={x}");
            assert_eq!(img.pixel(x, 21), [0, 0, 200, 255], "x={x}");
            assert_eq!(img.pixel(x, 19), [255, 255, 255, 255], "above, x={x}");
            assert_eq!(img.pixel(x, 22), [255, 255, 255, 255], "below, x={x}");
        }
        assert_eq!(img.pixel(9, 20), [255, 255, 255, 255]);
        assert_eq!(img.pixel(40, 20), [255, 255, 255, 255]);
    }

    fn red_group(opacity: f32) -> Vec<DisplayItem> {
        vec![
            DisplayItem::PushLayer {
                bounds: rect(10.0, 10.0, 20.0, 20.0),
                opacity,
            },
            DisplayItem::SolidRect {
                rect: rect(10.0, 10.0, 20.0, 20.0),
                color: RED,
            },
            DisplayItem::PopLayer,
        ]
    }

    #[test]
    fn layer_blends_with_the_backdrop() {
        let img = rasterize(&list(red_group(0.5)), &fonts(), 40, 40, 1.0);
        let p = img.pixel(20, 20);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
        assert_eq!(img.pixel(5, 5), [255, 255, 255, 255]);
        let p = rasterize(&list(red_group(0.25)), &fonts(), 40, 40, 1.0).pixel(20, 20);
        assert!(pixel_diff(p, [255, 191, 191, 255]) <= 2, "{p:?}");
        // Over a coloured backdrop.
        let mut items = vec![DisplayItem::SolidRect {
            rect: rect(0.0, 0.0, 40.0, 40.0),
            color: BLUE,
        }];
        items.extend(red_group(0.5));
        let p = rasterize(&list(items), &fonts(), 40, 40, 1.0).pixel(20, 20);
        assert!(pixel_diff(p, [128, 0, 128, 255]) <= 2, "{p:?}");
    }

    #[test]
    fn opacity_one_and_zero_layers() {
        let p = rasterize(&list(red_group(1.0)), &fonts(), 40, 40, 1.0).pixel(20, 20);
        assert_eq!(p, [255, 0, 0, 255]);
        let p = rasterize(&list(red_group(0.0)), &fonts(), 40, 40, 1.0).pixel(20, 20);
        assert_eq!(p, [255, 255, 255, 255]);
        let p = rasterize(&list(red_group(f32::NAN)), &fonts(), 40, 40, 1.0).pixel(20, 20);
        assert_eq!(p, [255, 0, 0, 255]);
    }

    #[test]
    fn group_opacity_composites_the_group_once() {
        // Blue square fully covered by a red one inside a 50% group: the blue must not show
        // through (that would be per-item opacity).
        let items = vec![
            DisplayItem::PushLayer {
                bounds: rect(10.0, 10.0, 20.0, 20.0),
                opacity: 0.5,
            },
            DisplayItem::SolidRect {
                rect: rect(10.0, 10.0, 20.0, 20.0),
                color: BLUE,
            },
            DisplayItem::SolidRect {
                rect: rect(10.0, 10.0, 20.0, 20.0),
                color: RED,
            },
            DisplayItem::PopLayer,
        ];
        let p = rasterize(&list(items), &fonts(), 40, 40, 1.0).pixel(20, 20);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
    }

    #[test]
    fn nested_layers_multiply() {
        let items = vec![
            DisplayItem::PushLayer {
                bounds: rect(0.0, 0.0, 40.0, 40.0),
                opacity: 0.5,
            },
            DisplayItem::PushLayer {
                bounds: rect(10.0, 10.0, 20.0, 20.0),
                opacity: 0.5,
            },
            DisplayItem::SolidRect {
                rect: rect(10.0, 10.0, 20.0, 20.0),
                color: Color::BLACK,
            },
            DisplayItem::PopLayer,
            DisplayItem::PopLayer,
        ];
        let p = rasterize(&list(items), &fonts(), 40, 40, 1.0).pixel(20, 20);
        assert!(pixel_diff(p, [191, 191, 191, 255]) <= 2, "{p:?}");
    }

    #[test]
    fn layers_respect_scale_scroll_and_clip_to_bounds() {
        // Scroll moves the layer; a rect larger than the bounds is clipped to them.
        let items = vec![
            DisplayItem::PushLayer {
                bounds: rect(10.0, 110.0, 10.0, 10.0),
                opacity: 0.5,
            },
            DisplayItem::SolidRect {
                rect: rect(0.0, 100.0, 100.0, 100.0),
                color: RED,
            },
            DisplayItem::PopLayer,
        ];
        let img = rasterize_viewport(
            &list(items),
            &fonts(),
            40,
            40,
            2.0,
            Point { x: 0.0, y: 100.0 },
        );
        // Bounds at device (20..40, 20..40).
        assert!(pixel_diff(img.pixel(30, 30), [255, 128, 128, 255]) <= 2);
        assert_eq!(img.pixel(10, 10), [255, 255, 255, 255]);
        assert_eq!(img.pixel(10, 30), [255, 255, 255, 255]);
        assert_eq!(img.pixel(30, 10), [255, 255, 255, 255]);
    }

    #[test]
    fn layers_outside_the_viewport_and_odd_bounds_are_harmless() {
        let mut items = Vec::new();
        for bounds in [
            rect(1e6, 1e6, 10.0, 10.0),
            rect(-1e9, -1e9, 2e9, 2e9),
            rect(f32::NAN, 0.0, 10.0, 10.0),
            rect(0.0, 0.0, f32::INFINITY, 10.0),
            rect(5.0, 5.0, -10.0, -10.0),
        ] {
            items.push(DisplayItem::PushLayer {
                bounds,
                opacity: 0.5,
            });
            items.push(DisplayItem::SolidRect {
                rect: rect(0.0, 0.0, 5.0, 5.0),
                color: RED,
            });
            items.push(DisplayItem::PopLayer);
        }
        // Unmatched pop and unclosed push.
        items.insert(0, DisplayItem::PopLayer);
        items.push(DisplayItem::PushLayer {
            bounds: rect(0.0, 0.0, 10.0, 10.0),
            opacity: 0.5,
        });
        items.push(DisplayItem::SolidRect {
            rect: rect(30.0, 30.0, 5.0, 5.0),
            color: BLUE,
        });
        let img = rasterize(&list(items), &fonts(), 40, 40, 1.0);
        assert_eq!((img.width, img.height), (40, 40));
        // The unclosed layer was clipped to its bounds, so the blue square (outside) is gone.
        assert_eq!(img.pixel(32, 32), [255, 255, 255, 255]);
    }

    #[test]
    fn deeply_nested_layers_are_flattened_without_blowup() {
        // 100k nested 99% groups around one black rect: far beyond MAX_LAYER_DEPTH.
        let n = 100_000;
        let mut items = Vec::new();
        for _ in 0..n {
            items.push(DisplayItem::PushLayer {
                bounds: rect(0.0, 0.0, 200.0, 200.0),
                opacity: 0.99,
            });
        }
        items.push(DisplayItem::SolidRect {
            rect: rect(10.0, 10.0, 20.0, 20.0),
            color: Color::BLACK,
        });
        items.extend(std::iter::repeat_n(DisplayItem::PopLayer, n));
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        // 0.99^100000 is 0: the flattened levels fade the rect out completely, leaving the
        // white backdrop (no panic, no stack or memory blow-up).
        let p = img.pixel(20, 20);
        assert_eq!(p[3], 255);
        assert!(p[0] >= 200, "{p:?}");
        // Around the bound, real layers and flattened ones agree to within rounding.
        let mk = |depth: usize| {
            let mut items = Vec::new();
            for _ in 0..depth {
                items.push(DisplayItem::PushLayer {
                    bounds: rect(0.0, 0.0, 40.0, 40.0),
                    opacity: 0.9,
                });
            }
            items.push(DisplayItem::SolidRect {
                rect: rect(0.0, 0.0, 40.0, 40.0),
                color: Color::BLACK,
            });
            items.extend(std::iter::repeat_n(DisplayItem::PopLayer, depth));
            rasterize(&list(items), &fonts(), 40, 40, 1.0).pixel(20, 20)
        };
        let expected = |depth: i32| (255.0 * (1.0 - 0.9f32.powi(depth))).round() as i32;
        for depth in [1usize, 5, 32, 33, 40, 100] {
            let got = i32::from(mk(depth)[0]);
            // A stack of real layers rounds to 8 bits at every level; allow a few levels.
            assert!(
                (got - expected(depth as i32)).abs() <= depth.min(32) as i32 + 1,
                "depth {depth}: {got} vs {}",
                expected(depth as i32)
            );
        }
    }

    #[test]
    fn deeply_nested_opacity_boxes_build_and_render() {
        let mut b = lbox(rect(0.0, 0.0, 10.0, 10.0), RED);
        for _ in 0..30_000 {
            let mut p = with_opacity(lbox(rect(0.0, 0.0, 10.0, 10.0), RED), 0.999);
            p.children = vec![b].into();
            b = p;
        }
        let t = tree(b);
        let l = build_display_list(&t);
        assert_eq!(l.items.len(), 30_001 + 2 * 30_000);
        let img = rasterize(&l, &fonts(), 20, 20, 1.0);
        assert_eq!(img.pixel(5, 5)[3], 255);
        std::mem::forget(t);
    }

    #[test]
    fn huge_page_with_an_opacity_group_only_paints_the_viewport() {
        let mut root = lbox(rect(0.0, 0.0, 1000.0, 5_000_000.0), Color::TRANSPARENT);
        let mut group = with_opacity(lbox(rect(0.0, 0.0, 1000.0, 5_000_000.0), RED), 0.5);
        group.children = (0..20_000)
            .map(|i| lbox(rect(0.0, i as f32 * 250.0, 1000.0, 100.0), BLUE))
            .collect();
        root.children = vec![group].into();
        let l = build_display_list(&tree(root));
        // The layer is 5e6 px tall, but the rasterizer only allocates the visible part.
        let img = rasterize_viewport(
            &l,
            &fonts(),
            300,
            300,
            1.0,
            Point {
                x: 0.0,
                y: 2_500_000.0,
            },
        );
        assert_eq!((img.width, img.height), (300, 300));
        let p = img.pixel(10, 50);
        assert!(pixel_diff(p, [128, 128, 255, 255]) <= 2, "{p:?}");
        let p = img.pixel(10, 150);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
    }

    #[test]
    fn calc_radii_resolve_against_the_border_box() {
        let calc = lode_css::Calc {
            value: lode_css::Linear {
                px: 10.0,
                percent: 50.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let c = CornerRadius {
            horizontal: LengthPercentage::calc(calc),
            vertical: LengthPercentage::calc(lode_css::Calc {
                value: lode_css::Linear {
                    px: -500.0,
                    percent: 0.0,
                    ..Default::default()
                },
                ..Default::default()
            }),
        };
        let style = BorderRadius {
            top_left: c,
            ..BorderRadius::ZERO
        };
        let r = CornerRadii::resolve(&style, 40.0, 100.0);
        // 10px + 50% of 40 = 30, scaled by nothing (single corner fits); negative floors to 0.
        assert_eq!(
            r.top_left,
            Radius {
                x: 30.0,
                y: 0.0,
                ..Radius::default()
            }
        );
    }

    #[test]
    fn rounded_items_inside_opacity_layers() {
        let mut group = lbox(rect(10.0, 10.0, 60.0, 60.0), RED);
        group.style.opacity = 0.5;
        group.style.border_radius = uniform_radius(20.0);
        group.style.border_width = Edges::all(4.0);
        group.style.border_style = Edges::all(BorderStyle::Solid);
        group.style.border_color = Edges::all(BLUE);
        group.dimensions.border = EdgeSizes {
            top: 4.0,
            right: 4.0,
            bottom: 4.0,
            left: 4.0,
        };
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        root.children = vec![group].into();
        let l = build_display_list(&tree(root));
        let kinds: Vec<&str> = l
            .items
            .iter()
            .map(|i| match i {
                DisplayItem::PushLayer { .. } => "push",
                DisplayItem::RoundedRect { .. } => "rrect",
                DisplayItem::RoundedBorder { .. } => "rborder",
                DisplayItem::PopLayer => "pop",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["push", "rrect", "rborder", "pop"]);
        for scroll in [Point { x: 0.0, y: 0.0 }, Point { x: 3.0, y: 2.0 }] {
            let img = rasterize_viewport(&l, &fonts(), 100, 100, 1.0, scroll);
            let at = |x: f32, y: f32| img.pixel((x - scroll.x) as u32, (y - scroll.y) as u32);
            // The cut-away corner shows the white backdrop, not the fill.
            assert_eq!(at(8.0, 8.0), WHITE_PX);
            assert_eq!(at(6.0, 6.0), WHITE_PX);
            // Interior: red at half opacity over white; ring: blue at half opacity.
            let p = at(40.0, 40.0);
            assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
            let p = at(40.0, 8.0);
            assert!(pixel_diff(p, [128, 128, 255, 255]) <= 2, "{p:?}");
        }
        // Scaled output too.
        let img = rasterize(&l, &fonts(), 200, 200, 2.0);
        assert_eq!(img.pixel(16, 16), WHITE_PX);
        let p = img.pixel(80, 80);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
    }

    fn bullet_list(shape: BulletShape) -> DisplayList {
        list(vec![DisplayItem::Bullet {
            shape,
            rect: rect(10.0, 10.0, 12.0, 12.0),
            color: BLUE,
        }])
    }

    #[test]
    fn bullets_rasterize_by_shape() {
        let f = fonts();
        let disc = rasterize(&bullet_list(BulletShape::Disc), &f, 40, 40, 1.0);
        assert_eq!(disc.pixel(16, 16), [0, 0, 255, 255]);
        // Corners of the bounding box stay empty: it is round.
        assert_eq!(disc.pixel(10, 10), [255, 255, 255, 255]);
        assert_eq!(disc.pixel(30, 30), [255, 255, 255, 255]);

        let square = rasterize(&bullet_list(BulletShape::Square), &f, 40, 40, 1.0);
        assert_eq!(square.pixel(10, 10), [0, 0, 255, 255]);
        assert_eq!(square.pixel(21, 21), [0, 0, 255, 255]);
        assert_eq!(square.pixel(22, 22), [255, 255, 255, 255]);

        let circle = rasterize(&bullet_list(BulletShape::Circle), &f, 40, 40, 1.0);
        // Hollow: the centre is untouched, the ring (left edge) is painted.
        assert_eq!(circle.pixel(16, 16), [255, 255, 255, 255]);
        assert!(circle.pixel(10, 16)[0] < 100, "{:?}", circle.pixel(10, 16));
        assert_eq!(circle.pixel(10, 10), [255, 255, 255, 255]);
    }

    #[test]
    fn bullets_degenerate_input_does_not_panic() {
        let f = fonts();
        for r in [
            rect(0.0, 0.0, 0.0, 0.0),
            rect(f32::NAN, 0.0, 5.0, 5.0),
            rect(0.0, 0.0, f32::INFINITY, f32::INFINITY),
            rect(5.0, 5.0, -3.0, 4.0),
            rect(5.0, 5.0, 1e30, 1e30),
        ] {
            for shape in [BulletShape::Disc, BulletShape::Circle, BulletShape::Square] {
                let l = list(vec![DisplayItem::Bullet {
                    shape,
                    rect: r,
                    color: RED,
                }]);
                let _ = rasterize(&l, &f, 20, 20, 1.0);
            }
        }
    }

    #[test]
    fn markers_become_display_items_before_the_text() {
        let mut item = lbox(rect(0.0, 0.0, 100.0, 20.0), Color::TRANSPARENT);
        *item.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 100.0, 20.0),
            baseline: 16.0,
            fragments: vec![fragment("x")],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        item.marker = Some(ListMarker::Bullet {
            shape: BulletShape::Disc,
            rect: rect(-10.0, 6.0, 5.0, 5.0),
            color: GREEN,
            image: None,
        });
        let l = build_display_list(&tree(item.clone()));
        assert_eq!(
            l.items[0],
            DisplayItem::Bullet {
                shape: BulletShape::Disc,
                rect: rect(-10.0, 6.0, 5.0, 5.0),
                color: GREEN,
            }
        );
        assert!(matches!(l.items[1], DisplayItem::Text { .. }));
        assert_eq!(l.items.len(), 2);

        item.marker = Some(ListMarker::Text(Box::new(fragment("1. "))));
        let l = build_display_list(&tree(item));
        assert!(matches!(l.items[0], DisplayItem::Text { .. }));
        assert_eq!(l.items.len(), 2);
    }

    fn page(html_list: &str) -> (lode_dom::Document, lode_css::StyledDocument) {
        let mut d = lode_dom::Document::new();
        let root = d.root();
        let mk = |d: &mut lode_dom::Document, p, name: &str| {
            let n = d.create_element(name, vec![]);
            d.append_child(p, n).unwrap();
            n
        };
        let html = mk(&mut d, root, "html");
        let body = mk(&mut d, html, "body");
        let ul = mk(&mut d, body, html_list);
        for t in ["one", "two"] {
            let li = mk(&mut d, ul, "li");
            d.append_text(li, t);
        }
        let st = lode_css::compute_styles(&d, &[lode_css::user_agent_stylesheet()]);
        (d, st)
    }

    #[test]
    fn unordered_list_paints_a_dark_bullet_left_of_its_text() {
        let f = fonts();
        let (d, st) = page("ul");
        let tree = lode_layout::layout(
            &d,
            &st,
            &f,
            Size {
                width: 300.0,
                height: 200.0,
            },
        );
        let dl = build_display_list(&tree);
        let bullets: Vec<_> = dl
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Bullet { shape, rect, color } => Some((*shape, *rect, *color)),
                _ => None,
            })
            .collect();
        assert_eq!(bullets.len(), 2);
        let (shape, r, color) = bullets[0];
        assert_eq!((shape, color), (BulletShape::Disc, Color::BLACK));
        // Left of the list text (body margin 8 + ul padding 40).
        assert!(r.x + r.width < 48.0 && r.x > 8.0);
        assert!(r.y > 0.0 && r.height > 3.0);
        let img = rasterize(&dl, &f, 300, 200, 1.0);
        let (cx, cy) = (
            (r.x + r.width / 2.0).round() as u32,
            (r.y + r.height / 2.0).round() as u32,
        );
        let p = img.pixel(cx, cy);
        assert!(p[0] < 60 && p[1] < 60 && p[2] < 60, "bullet pixel {p:?}");
        // Nothing painted further left of the bullet in that row.
        assert_eq!(img.pixel(cx - 12, cy), [255, 255, 255, 255]);
    }

    #[test]
    fn ordered_list_paints_numbers_as_text() {
        let f = fonts();
        let (d, st) = page("ol");
        let tree = lode_layout::layout(
            &d,
            &st,
            &f,
            Size {
                width: 300.0,
                height: 200.0,
            },
        );
        let dl = build_display_list(&tree);
        assert!(
            !dl.items
                .iter()
                .any(|i| matches!(i, DisplayItem::Bullet { .. }))
        );
        // Per item: marker text, then the line's text.
        let texts = dl
            .items
            .iter()
            .filter(|i| matches!(i, DisplayItem::Text { .. }))
            .count();
        assert_eq!(texts, 4);
        let img = rasterize(&dl, &f, 300, 200, 1.0);
        let marker_ink = (8..48)
            .flat_map(|x| (0..60).map(move |y| (x, y)))
            .filter(|&(x, y)| img.pixel(x, y) != [255, 255, 255, 255])
            .count();
        assert!(marker_ink > 10, "marker ink {marker_ink}");
    }

    // ---------------------------------------------------------------- letter-spacing

    fn spaced_page(style: &str) -> (lode_dom::Document, lode_css::StyledDocument) {
        let mut d = lode_dom::Document::new();
        let root = d.root();
        let html = d.create_element("html", vec![]);
        d.append_child(root, html).unwrap();
        let body = d.create_element("body", vec![]);
        d.append_child(html, body).unwrap();
        let p = d.create_element("p", vec![lode_dom::Attribute::new("style", style)]);
        d.append_child(body, p).unwrap();
        d.append_text(p, "iiiiii");
        let st = lode_css::compute_styles(&d, &[lode_css::user_agent_stylesheet()]);
        (d, st)
    }

    /// (display list advance sum, layout fragment width, ink left, ink right) of the one text run.
    fn spaced_measure(style: &str) -> (f32, f32, u32, u32) {
        let f = fonts();
        let (d, st) = spaced_page(style);
        let tree = lode_layout::layout(
            &d,
            &st,
            &f,
            Size {
                width: 300.0,
                height: 100.0,
            },
        );
        let dl = build_display_list(&tree);
        let advance: f32 = dl
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Text { glyphs, .. } => {
                    Some(glyphs.iter().map(|g| g.x_advance).sum::<f32>())
                }
                _ => None,
            })
            .sum();
        let mut fragment_width = 0.0;
        fn walk(b: &LayoutBox, w: &mut f32) {
            for l in &b.lines {
                for fr in &l.fragments {
                    *w += fr.width;
                }
            }
            for c in &b.children {
                walk(c, w);
            }
        }
        walk(tree.root.as_ref().unwrap(), &mut fragment_width);
        let img = rasterize(&dl, &f, 300, 100, 1.0);
        let inked: Vec<u32> = (0..300)
            .filter(|&x| (0..100).any(|y| img.pixel(x, y) != [255, 255, 255, 255]))
            .collect();
        (
            advance,
            fragment_width,
            *inked.first().expect("ink"),
            *inked.last().expect("ink"),
        )
    }

    #[test]
    fn letter_spacing_painted_text_matches_layout() {
        let (adv0, w0, left0, right0) = spaced_measure("margin: 0");
        let (adv1, w1, left1, right1) = spaced_measure("margin: 0; letter-spacing: 10px");
        // Layout and the painted glyph advances agree, with and without spacing.
        assert!((adv0 - w0).abs() < 1e-3, "{adv0} vs {w0}");
        assert!((adv1 - w1).abs() < 1e-3, "{adv1} vs {w1}");
        // Six characters, 10px after each.
        assert!((w1 - w0 - 60.0).abs() < 1e-3, "{w0} -> {w1}");
        // The first glyph does not move; the last one moves by the five gaps before it.
        assert_eq!(left0, left1);
        let moved = (right1 - right0) as f32;
        assert!((moved - 50.0).abs() <= 1.0, "last glyph moved {moved}px");
        // Negative spacing pulls the glyphs together by the same rule.
        let (adv2, w2, _, right2) = spaced_measure("margin: 0; letter-spacing: -1px");
        assert!((adv2 - w2).abs() < 1e-3);
        assert!((w0 - w2 - 6.0).abs() < 1e-3);
        assert!((right0 as f32 - right2 as f32 - 5.0).abs() <= 1.0);
    }

    // ---------------------------------------------------------------- clipping

    fn clipping(mut b: LayoutBox) -> LayoutBox {
        b.style.overflow_x = Overflow::Hidden;
        b.style.overflow_y = Overflow::Hidden;
        b
    }

    fn push_clip(r: Rect) -> DisplayItem {
        DisplayItem::PushClip { rect: r }
    }

    fn solid(r: Rect, c: Color) -> DisplayItem {
        DisplayItem::SolidRect { rect: r, color: c }
    }

    fn white_at(img: &Image, x: u32, y: u32) -> bool {
        img.pixel(x, y) == [255, 255, 255, 255]
    }

    #[test]
    fn overflow_hidden_emits_a_padding_box_clip_around_descendants() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut b = clipping(lbox(rect(20.0, 20.0, 40.0, 40.0), Color::rgb(1, 1, 1)));
        b.dimensions.padding = EdgeSizes {
            top: 3.0,
            right: 3.0,
            bottom: 3.0,
            left: 3.0,
        };
        b.dimensions.border = EdgeSizes {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
        b.style.border_width = Edges::all(2.0);
        b.style.border_style = Edges::all(BorderStyle::Solid);
        *b.lines = vec![LineBox {
            rect: rect(20.0, 20.0, 10.0, 10.0),
            baseline: 30.0,
            fragments: vec![{
                let mut f = fragment("a");
                f.origin = Point { x: 22.0, y: 30.0 };
                f
            }],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        b.children = vec![lbox(rect(30.0, 30.0, 200.0, 5.0), Color::rgb(2, 2, 2))].into();
        root.children = vec![b].into();
        let l = build_display_list(&tree(root));
        let padding_box = rect(17.0, 17.0, 46.0, 46.0);
        assert_eq!(l.items.len(), 8, "{:?}", l.items);
        // Own background and border sit outside the clip; the child (block step) and the text
        // (inline step) are inside it, each step in its own clip group.
        assert!(matches!(l.items[0], DisplayItem::SolidRect { .. }));
        assert!(matches!(l.items[1], DisplayItem::Border { .. }));
        assert_eq!(l.items[2], push_clip(padding_box));
        assert!(matches!(l.items[3], DisplayItem::SolidRect { .. }));
        assert_eq!(l.items[4], DisplayItem::PopClip);
        assert_eq!(l.items[5], push_clip(padding_box));
        assert!(matches!(l.items[6], DisplayItem::Text { .. }));
        assert_eq!(l.items[7], DisplayItem::PopClip);
    }

    /// A clipping 60x60 box with `border` px borders and `radius` px corners at (10, 10), with a
    /// 80x80 red child covering it, under a root.
    fn rounded_clipper(radius: f32, border: f32, axes: (Overflow, Overflow)) -> LayoutTree {
        let mut b = lbox(
            rect(10.0, 10.0, 60.0 - 2.0 * border, 60.0 - 2.0 * border),
            BLUE,
        );
        b.dimensions.border = EdgeSizes {
            top: border,
            right: border,
            bottom: border,
            left: border,
        };
        b.style.border_radius = uniform_radius(radius);
        b.style.overflow_x = axes.0;
        b.style.overflow_y = axes.1;
        b.children = vec![lbox(rect(0.0, 0.0, 100.0, 100.0), RED)].into();
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        root.children = vec![b].into();
        tree(root)
    }

    #[test]
    fn rounded_border_work_area_is_bounded_by_the_box() {
        let ts = Transform::from_scale(1.0, 1.0).post_translate(0.0, 0.0);
        let r = rect(100.0, 200.0, 20.0, 20.0);
        let (x0, y0, x1, y1) = border_work_rect(800, 100_000, ts, r).unwrap();
        assert!(((x1 - x0) * (y1 - y0)) as f32 <= (20.0 + 4.0) * (20.0 + 4.0));
        // A box bigger than the pixmap is capped at the pixmap.
        let big = rect(-1e6, -1e6, 2e6, 2e6);
        assert_eq!(border_work_rect(50, 40, ts, big), Some((0, 0, 50, 40)));
        assert_eq!(
            border_work_rect(50, 40, ts, rect(500.0, 0.0, 5.0, 5.0)),
            None
        );
    }

    #[test]
    fn cropped_rounded_border_matches_the_full_pixmap_drawing() {
        let r = rect(30.5, 40.25, 20.0, 20.0);
        let w = EdgeSizes {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
        let colors = Edges {
            top: BLUE,
            right: RED,
            bottom: RED,
            left: RED,
        };
        let styles = Edges::all(BorderStyle::Dashed);
        let ts = Transform::from_scale(1.0, 1.0);
        let draw = |pm: &mut Pixmap| draw_border(pm, ts, r, w, colors, styles, &radii(6.0), None);
        let mut big = Pixmap::new(120, 120).unwrap();
        draw(&mut big);
        // Reference: a pixmap exactly the work rect, drawn with the shifted transform and copied.
        let (x0, y0, x1, y1) = border_work_rect(120, 120, ts, r).unwrap();
        let mut part = Pixmap::new((x1 - x0) as u32, (y1 - y0) as u32).unwrap();
        draw_border(
            &mut part,
            ts.post_translate(-x0 as f32, -y0 as f32),
            r,
            w,
            colors,
            styles,
            &radii(6.0),
            None,
        );
        for y in 0..120i32 {
            for x in 0..120i32 {
                let inside = x >= x0 && x < x1 && y >= y0 && y < y1;
                let got = big.pixel(x as u32, y as u32).unwrap();
                let want = if inside {
                    part.pixel((x - x0) as u32, (y - y0) as u32).unwrap()
                } else {
                    tiny_skia::PremultipliedColorU8::TRANSPARENT
                };
                assert_eq!(got, want, "({x}, {y})");
            }
        }
    }

    #[test]
    fn rounded_overflow_clip_is_a_rect_clip_plus_a_clip_path_group() {
        let both = (Overflow::Hidden, Overflow::Hidden);
        let l = build_display_list(&rounded_clipper(20.0, 0.0, both));
        let shape = l.items.iter().find_map(|i| match i {
            DisplayItem::PushClipPath { shape, .. } => Some((**shape).clone()),
            _ => None,
        });
        match shape {
            Some(ClipShape::Rect { radii: r, .. }) => assert_eq!(r, radii(20.0)),
            other => panic!("{other:?}"),
        }
        let pos = |f: fn(&DisplayItem) -> bool| l.items.iter().position(f).unwrap();
        let (push, group) = (
            pos(|i| matches!(i, DisplayItem::PushClip { .. })),
            pos(|i| matches!(i, DisplayItem::PushClipPath { .. })),
        );
        let (pop_group, pop) = (
            pos(|i| matches!(i, DisplayItem::PopClipPath)),
            pos(|i| matches!(i, DisplayItem::PopClip)),
        );
        assert!(push < group && group < pop_group && pop_group < pop);
        // Square corners, or a clip on one axis only, keep the plain rectangle.
        for tree in [
            rounded_clipper(0.0, 0.0, both),
            rounded_clipper(20.0, 0.0, (Overflow::Hidden, Overflow::Visible)),
        ] {
            let l = build_display_list(&tree);
            assert!(
                !l.items
                    .iter()
                    .any(|i| matches!(i, DisplayItem::PushClipPath { .. }))
            );
        }
    }

    #[test]
    fn rounded_overflow_clip_uses_outer_radius_minus_border_floored_at_zero() {
        let both = (Overflow::Hidden, Overflow::Hidden);
        let shape_of = |radius: f32, border: f32| {
            build_display_list(&rounded_clipper(radius, border, both))
                .items
                .iter()
                .find_map(|i| match i {
                    DisplayItem::PushClipPath { shape, .. } => Some((**shape).clone()),
                    _ => None,
                })
        };
        match shape_of(20.0, 5.0) {
            Some(ClipShape::Rect { rect: r, radii: rr }) => {
                assert_eq!((r.x, r.width), (10.0, 50.0));
                assert_eq!(rr, radii(15.0));
            }
            other => panic!("{other:?}"),
        }
        // Border at least as wide as the radius: the padding edge is square, no group.
        assert!(shape_of(5.0, 5.0).is_none());
        assert!(shape_of(5.0, 8.0).is_none());
    }

    #[test]
    fn rounded_overflow_clip_cuts_the_child_at_the_corner() {
        let both = (Overflow::Hidden, Overflow::Scroll);
        let l = build_display_list(&rounded_clipper(25.0, 0.0, both));
        let img = rasterize(&l, &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(40, 40), RED_PX);
        assert_eq!(img.pixel(40, 11), RED_PX, "straight edge intact");
        assert_eq!(img.pixel(11, 11), WHITE_PX, "corner cut");
        assert_eq!(img.pixel(68, 68), WHITE_PX, "opposite corner cut");
        assert_eq!(img.pixel(75, 40), WHITE_PX, "outside the box");
    }

    #[test]
    fn nested_rounded_clips_intersect_when_painted() {
        let both = (Overflow::Hidden, Overflow::Hidden);
        let mut outer = rounded_clipper(30.0, 0.0, both);
        // Inner clipper at the outer's top-left corner, also rounded.
        let root = outer.root.as_mut().unwrap();
        let o = &mut root.children[0];
        let mut inner = lbox(rect(10.0, 10.0, 40.0, 40.0), BLUE);
        inner.style.border_radius = uniform_radius(20.0);
        inner.style.overflow_x = Overflow::Hidden;
        inner.style.overflow_y = Overflow::Hidden;
        inner.children = vec![lbox(rect(0.0, 0.0, 100.0, 100.0), RED)].into();
        o.children = vec![inner].into();
        let img = rasterize(&build_display_list(&outer), &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(30, 30), RED_PX, "inside both");
        assert_eq!(img.pixel(11, 11), WHITE_PX, "outside the outer");
        assert_ne!(
            img.pixel(48, 12),
            RED_PX,
            "outside the inner (its corner is round)"
        );
        assert_ne!(
            img.pixel(13, 13),
            RED_PX,
            "outside the outer, inside the inner box"
        );
    }

    #[test]
    fn visible_overflow_and_clip_keyword_emit_the_right_items() {
        let build = |o: Overflow| {
            let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
            let mut b = lbox(rect(0.0, 0.0, 50.0, 50.0), RED);
            b.style.overflow_x = o;
            b.style.overflow_y = o;
            b.children = vec![lbox(rect(10.0, 10.0, 5.0, 5.0), BLUE)].into();
            root.children = vec![b].into();
            build_display_list(&tree(root)).items
        };
        assert_eq!(build(Overflow::Visible).len(), 2);
        assert_eq!(build(Overflow::Hidden).len(), 4);
        assert_eq!(build(Overflow::Clip), build(Overflow::Hidden));
    }

    #[test]
    fn one_axis_overflow_clip_is_unbounded_on_the_other_axis() {
        let clip_of = |x: Overflow, y: Overflow| {
            let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
            let mut b = lbox(rect(10.0, 20.0, 30.0, 40.0), RED);
            b.style.overflow_x = x;
            b.style.overflow_y = y;
            b.children = vec![lbox(rect(0.0, 0.0, 90.0, 90.0), BLUE)].into();
            root.children = vec![b].into();
            let l = build_display_list(&tree(root));
            l.items.iter().find_map(|i| match i {
                DisplayItem::PushClip { rect } => Some(*rect),
                _ => None,
            })
        };
        let x_only = clip_of(Overflow::Clip, Overflow::Visible).expect("clip");
        assert_eq!((x_only.x, x_only.width), (10.0, 30.0));
        assert!(x_only.y <= -1.0e6 && x_only.y + x_only.height >= 1.0e6);
        let y_only = clip_of(Overflow::Visible, Overflow::Clip).expect("clip");
        assert_eq!((y_only.y, y_only.height), (20.0, 40.0));
        assert!(y_only.x <= -1.0e6 && y_only.x + y_only.width >= 1.0e6);
        assert_eq!(
            clip_of(Overflow::Scroll, Overflow::Auto),
            Some(rect(10.0, 20.0, 30.0, 40.0))
        );
        assert_eq!(clip_of(Overflow::Visible, Overflow::Visible), None);
    }

    #[test]
    fn items_outside_clips_are_culled_and_empty_clips_removed() {
        let mut root = lbox(rect(0.0, 0.0, 200.0, 200.0), Color::TRANSPARENT);
        let mut b = clipping(lbox(rect(0.0, 0.0, 50.0, 50.0), Color::TRANSPARENT));
        b.children = vec![
            lbox(rect(100.0, 100.0, 10.0, 10.0), RED), // wholly outside
            lbox(rect(40.0, 40.0, 30.0, 30.0), GREEN), // straddles
        ]
        .into();
        // A clip with only invisible content disappears entirely.
        let mut empty = clipping(lbox(rect(100.0, 0.0, 50.0, 50.0), Color::TRANSPARENT));
        // (Child offsets are relative to the parent's content-box origin.)
        empty.children = vec![lbox(rect(-100.0, 0.0, 10.0, 10.0), BLUE)].into();
        // A zero-height clip hides its content.
        let mut zero = clipping(lbox(rect(0.0, 100.0, 50.0, 0.0), Color::TRANSPARENT));
        zero.children = vec![lbox(rect(0.0, 0.0, 50.0, 50.0), BLUE)].into();
        root.children = vec![b, empty, zero].into();
        let l = build_display_list(&tree(root));
        assert_eq!(
            l.items,
            vec![
                push_clip(rect(0.0, 0.0, 50.0, 50.0)),
                solid(rect(40.0, 40.0, 30.0, 30.0), GREEN),
                DisplayItem::PopClip,
            ]
        );
    }

    #[test]
    fn nested_clips_cull_against_their_intersection() {
        let mut root = lbox(rect(0.0, 0.0, 200.0, 200.0), Color::TRANSPARENT);
        let mut outer = clipping(lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT));
        let mut inner = clipping(lbox(rect(50.0, 50.0, 100.0, 100.0), Color::TRANSPARENT));
        inner.children = vec![
            // Relative to inner's content origin (50, 50).
            lbox(rect(-40.0, -40.0, 10.0, 10.0), RED), // inside inner only
            lbox(rect(70.0, 70.0, 10.0, 10.0), BLUE),  // inside inner only, outside outer
            lbox(rect(10.0, 10.0, 10.0, 10.0), GREEN), // inside both
        ]
        .into();
        outer.children = vec![inner].into();
        root.children = vec![outer].into();
        let l = build_display_list(&tree(root));
        assert_eq!(
            l.items,
            vec![
                push_clip(rect(0.0, 0.0, 100.0, 100.0)),
                push_clip(rect(50.0, 50.0, 100.0, 100.0)),
                solid(rect(60.0, 60.0, 10.0, 10.0), GREEN),
                DisplayItem::PopClip,
                DisplayItem::PopClip,
            ]
        );
    }

    #[test]
    fn layer_bounds_are_limited_to_the_clip() {
        let mut root = lbox(rect(0.0, 0.0, 400.0, 400.0), Color::TRANSPARENT);
        let mut b = clipping(lbox(rect(0.0, 0.0, 50.0, 50.0), Color::TRANSPARENT));
        b.children = vec![with_opacity(lbox(rect(10.0, 10.0, 300.0, 300.0), RED), 0.5)].into();
        root.children = vec![b].into();
        let l = build_display_list(&tree(root));
        match &l.items[1] {
            DisplayItem::PushLayer { bounds, .. } => {
                assert_eq!(*bounds, rect(10.0, 10.0, 40.0, 40.0));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn clipped_content_is_cut_at_the_padding_edge() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut b = clipping(lbox(rect(10.0, 10.0, 30.0, 30.0), Color::rgb(255, 255, 0)));
        b.dimensions.padding = EdgeSizes {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
        b.dimensions.border = EdgeSizes {
            top: 4.0,
            right: 4.0,
            bottom: 4.0,
            left: 4.0,
        };
        b.style.border_width = Edges::all(4.0);
        b.style.border_style = Edges::all(BorderStyle::Solid);
        b.style.border_color = Edges::all(Color::BLACK);
        // Border box: 4..=46 (x and y); padding box: 8..=42.
        // At document (20, 20): relative to the content origin (10, 10).
        b.children = vec![lbox(rect(10.0, 10.0, 100.0, 10.0), GREEN)].into();
        root.children = vec![b].into();
        let img = rasterize(&build_display_list(&tree(root)), &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(41, 25), [0, 255, 0, 255]);
        // The border (outside the padding box) is not painted over by the child.
        assert_eq!(img.pixel(42, 25), [0, 0, 0, 255]);
        assert_eq!(img.pixel(45, 25), [0, 0, 0, 255]);
        assert_eq!(img.pixel(30, 35), [255, 255, 0, 255]);
        assert!(white_at(&img, 60, 25));
        assert!(white_at(&img, 90, 25));
    }

    #[test]
    fn nested_clips_intersect_when_rasterized() {
        let items = vec![
            push_clip(rect(0.0, 0.0, 60.0, 60.0)),
            push_clip(rect(30.0, 30.0, 60.0, 60.0)),
            solid(rect(0.0, 0.0, 100.0, 100.0), RED),
            DisplayItem::PopClip,
            solid(rect(0.0, 0.0, 10.0, 10.0), BLUE),
            DisplayItem::PopClip,
            solid(rect(90.0, 90.0, 5.0, 5.0), GREEN),
        ];
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(45, 45), [255, 0, 0, 255]);
        assert_eq!(img.pixel(59, 59), [255, 0, 0, 255]);
        assert!(white_at(&img, 60, 59));
        assert!(white_at(&img, 59, 60));
        assert!(white_at(&img, 29, 29));
        assert!(white_at(&img, 70, 70));
        // After the inner pop the outer clip is still active, after both none is.
        assert_eq!(img.pixel(5, 5), [0, 0, 255, 255]);
        assert_eq!(img.pixel(92, 92), [0, 255, 0, 255]);
    }

    #[test]
    fn clip_respects_scale_and_scroll() {
        let items = vec![
            push_clip(rect(10.0, 110.0, 10.0, 10.0)),
            solid(rect(0.0, 100.0, 100.0, 100.0), RED),
            DisplayItem::PopClip,
        ];
        let img = rasterize_viewport(
            &list(items),
            &fonts(),
            50,
            50,
            2.0,
            Point { x: 5.0, y: 100.0 },
        );
        // Clip in device px: x 10..30, y 20..40.
        assert_eq!(img.pixel(10, 20), [255, 0, 0, 255]);
        assert_eq!(img.pixel(29, 39), [255, 0, 0, 255]);
        assert!(white_at(&img, 9, 30));
        assert!(white_at(&img, 30, 30));
        assert!(white_at(&img, 20, 19));
        assert!(white_at(&img, 20, 40));
    }

    #[test]
    fn text_is_cut_at_the_clip_edge() {
        let f = fonts();
        let font = f.select(&FontQuery {
            family: Family::SansSerif,
            weight: 400,
            italic: false,
        });
        let run = f.shape(font, 40.0, "HHHH");
        let text = DisplayItem::Text {
            origin: Point { x: 5.0, y: 50.0 },
            font,
            font_size: 40.0,
            color: Color::BLACK,
            glyphs: run.glyphs.into(),
            font_palette: Default::default(),
            skew: 0.0,
            vertical: None,
        };
        let plain = rasterize(&list(vec![text.clone()]), &f, 120, 80, 1.0);
        let clipped = rasterize(
            &list(vec![
                push_clip(rect(0.0, 0.0, 40.0, 80.0)),
                text,
                DisplayItem::PopClip,
            ]),
            &f,
            120,
            80,
            1.0,
        );
        let mut ink_inside = 0;
        for y in 0..80 {
            for x in 0..120 {
                if x < 40 {
                    assert!(
                        pixel_diff(clipped.pixel(x, y), plain.pixel(x, y)) <= 1,
                        "inside at {x},{y}"
                    );
                    ink_inside += u32::from(!white_at(&clipped, x, y));
                } else {
                    assert!(white_at(&clipped, x, y), "outside at {x},{y}");
                }
            }
        }
        assert!(ink_inside > 50);
        // The unclipped run really extends past the clip.
        assert!((40..120).any(|x| (0..80).any(|y| !white_at(&plain, x, y))));
    }

    #[test]
    fn borders_and_decorations_are_cut_at_the_clip_edge() {
        let items = vec![
            push_clip(rect(0.0, 0.0, 30.0, 100.0)),
            DisplayItem::Border {
                rect: rect(10.0, 10.0, 60.0, 40.0),
                widths: EdgeSizes {
                    top: 5.0,
                    right: 5.0,
                    bottom: 5.0,
                    left: 5.0,
                },
                colors: Edges::all(RED),
                styles: Edges::all(BorderStyle::Solid),
            },
            DisplayItem::Decoration {
                kind: DecorationKind::Underline,
                rect: rect(0.0, 70.0, 100.0, 3.0),
                color: BLUE,
            },
            DisplayItem::PopClip,
        ];
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(12, 30), [255, 0, 0, 255]); // left edge
        assert_eq!(img.pixel(25, 12), [255, 0, 0, 255]); // top edge, inside clip
        assert_eq!(img.pixel(25, 47), [255, 0, 0, 255]); // bottom edge, inside clip
        assert!(white_at(&img, 30, 12));
        assert!(white_at(&img, 40, 47));
        assert!(white_at(&img, 67, 30)); // right edge is outside the clip
        assert_eq!(img.pixel(29, 71), [0, 0, 255, 255]);
        assert!(white_at(&img, 30, 71));
    }

    #[test]
    fn a_layer_inside_a_clip_is_cut_when_composited() {
        let items = vec![
            push_clip(rect(0.0, 0.0, 30.0, 30.0)),
            DisplayItem::PushLayer {
                bounds: rect(10.0, 10.0, 60.0, 60.0),
                opacity: 0.5,
            },
            solid(rect(10.0, 10.0, 60.0, 60.0), RED),
            DisplayItem::PopLayer,
            DisplayItem::PopClip,
        ];
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        let p = img.pixel(20, 20);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
        let p = img.pixel(29, 29);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
        assert!(white_at(&img, 30, 20));
        assert!(white_at(&img, 20, 30));
        assert!(white_at(&img, 50, 50));
    }

    #[test]
    fn a_clip_inside_a_layer_applies_within_the_layer() {
        let items = vec![
            DisplayItem::PushLayer {
                bounds: rect(0.0, 0.0, 100.0, 100.0),
                opacity: 0.5,
            },
            solid(rect(0.0, 0.0, 100.0, 10.0), BLUE),
            push_clip(rect(20.0, 20.0, 30.0, 30.0)),
            solid(rect(0.0, 0.0, 100.0, 100.0), RED),
            DisplayItem::PopClip,
            DisplayItem::PopLayer,
            solid(rect(80.0, 80.0, 10.0, 10.0), GREEN),
        ];
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        let p = img.pixel(30, 30);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
        assert!(white_at(&img, 60, 30));
        assert!(white_at(&img, 10, 30));
        let p = img.pixel(60, 5);
        assert!(pixel_diff(p, [128, 128, 255, 255]) <= 2, "{p:?}");
        // The clip ended with the layer: later content is not clipped.
        assert_eq!(img.pixel(85, 85), [0, 255, 0, 255]);
    }

    #[test]
    fn clip_layer_clip_nesting_intersects_across_layers_correctly() {
        // Outer clip, a layer, an inner clip in the layer, then opacity group content.
        let items = vec![
            push_clip(rect(0.0, 0.0, 50.0, 100.0)),
            DisplayItem::PushLayer {
                bounds: rect(0.0, 0.0, 100.0, 100.0),
                opacity: 0.5,
            },
            push_clip(rect(0.0, 40.0, 100.0, 20.0)),
            solid(rect(0.0, 0.0, 100.0, 100.0), RED),
            DisplayItem::PopClip,
            DisplayItem::PopLayer,
            DisplayItem::PopClip,
        ];
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        let p = img.pixel(25, 50);
        assert!(pixel_diff(p, [255, 128, 128, 255]) <= 2, "{p:?}");
        assert!(white_at(&img, 25, 30));
        assert!(white_at(&img, 25, 61));
        assert!(white_at(&img, 60, 50));
    }

    #[test]
    fn an_empty_clip_hides_everything_including_layers() {
        let items = vec![
            push_clip(rect(10.0, 10.0, 0.0, 50.0)),
            solid(rect(0.0, 0.0, 100.0, 100.0), RED),
            DisplayItem::PushLayer {
                bounds: rect(0.0, 0.0, 100.0, 100.0),
                opacity: 0.5,
            },
            solid(rect(0.0, 0.0, 100.0, 100.0), RED),
            DisplayItem::PopLayer,
            DisplayItem::PopClip,
        ];
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        assert!(img.rgba.chunks_exact(4).all(|p| p == [255, 255, 255, 255]));
    }

    #[test]
    fn clips_inside_skipped_groups_do_not_leak() {
        let items = vec![
            DisplayItem::PushLayer {
                bounds: rect(0.0, 0.0, 10.0, 10.0),
                opacity: 0.0,
            },
            push_clip(rect(0.0, 0.0, 1.0, 1.0)),
            DisplayItem::PopLayer,
            solid(rect(0.0, 0.0, 20.0, 20.0), RED),
        ];
        let img = rasterize(&list(items), &fonts(), 30, 30, 1.0);
        assert_eq!(img.pixel(15, 15), [255, 0, 0, 255]);
    }

    #[test]
    fn unbalanced_and_non_finite_clips_do_not_panic() {
        let items = vec![
            DisplayItem::PopClip,
            push_clip(rect(f32::NAN, 0.0, 10.0, 10.0)),
            solid(rect(0.0, 0.0, 20.0, 20.0), RED),
            DisplayItem::PopClip,
            push_clip(rect(f32::NEG_INFINITY, f32::INFINITY, f32::MAX, f32::MAX)),
            solid(rect(0.0, 0.0, 20.0, 20.0), RED),
            push_clip(rect(-1e30, -1e30, 2e30, 2e30)),
            solid(rect(0.0, 0.0, 5.0, 5.0), BLUE),
            DisplayItem::PushLayer {
                bounds: rect(0.0, 0.0, 10.0, 10.0),
                opacity: 0.5,
            },
            push_clip(rect(0.0, 0.0, 4.0, 4.0)),
            DisplayItem::PopLayer,
            DisplayItem::PopClip,
            DisplayItem::PopClip,
            DisplayItem::PopClip,
            DisplayItem::PopClip,
        ];
        let img = rasterize(&list(items), &fonts(), 30, 30, 1.0);
        assert_eq!((img.width, img.height), (30, 30));
    }

    #[test]
    fn clip_nesting_is_bounded_but_still_clips() {
        // 10_000 nested clips, each covering the same area.
        let n = 10_000;
        let mut items = Vec::new();
        for _ in 0..n {
            items.push(push_clip(rect(10.0, 10.0, 30.0, 30.0)));
        }
        items.push(solid(rect(0.0, 0.0, 100.0, 100.0), RED));
        items.extend(std::iter::repeat_n(DisplayItem::PopClip, n));
        items.push(solid(rect(60.0, 60.0, 10.0, 10.0), BLUE));
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(20, 20), [255, 0, 0, 255]);
        assert!(white_at(&img, 9, 20));
        assert!(white_at(&img, 40, 20));
        // Every pop was matched, so the clip is gone afterwards.
        assert_eq!(img.pixel(65, 65), [0, 0, 255, 255]);
    }

    #[test]
    fn deeper_clips_than_the_bound_narrow_the_last_entry() {
        let mut items = Vec::new();
        for _ in 0..MAX_CLIP_DEPTH {
            items.push(push_clip(rect(0.0, 0.0, 100.0, 100.0)));
        }
        // Beyond the bound: still intersected.
        items.push(push_clip(rect(0.0, 0.0, 20.0, 20.0)));
        items.push(solid(rect(0.0, 0.0, 100.0, 100.0), RED));
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(10, 10), [255, 0, 0, 255]);
        assert!(white_at(&img, 30, 30));
    }

    #[test]
    fn deeply_nested_overflow_boxes_build_and_rasterize() {
        let mut b = lbox(rect(0.0, 0.0, 100.0, 100.0), RED);
        b.style.overflow_x = Overflow::Hidden;
        b.style.overflow_y = Overflow::Hidden;
        for _ in 0..20_000 {
            let mut p = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
            p.style.overflow_x = Overflow::Hidden;
            p.style.overflow_y = Overflow::Hidden;
            p.children = vec![b].into();
            b = p;
        }
        let t = tree(b);
        let l = build_display_list(&t);
        let img = rasterize(&l, &fonts(), 50, 50, 1.0);
        assert_eq!(img.pixel(10, 10), [255, 0, 0, 255]);
        std::mem::forget(t);
    }

    #[test]
    fn huge_clipped_content_stays_cheap_and_finite() {
        let mut root = lbox(rect(0.0, 0.0, 1000.0, 1e9), Color::TRANSPARENT);
        let mut b = clipping(lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT));
        b.children = (0..5_000)
            .map(|i| lbox(rect(0.0, i as f32 * 1e5, 1e9, 50.0), BLUE))
            .collect();
        b.children
            .push(lbox(rect(-1e9, -1e9, 2e9, 2e9), Color::rgb(0, 128, 0)));
        root.children = vec![b].into();
        let l = build_display_list(&tree(root));
        // Only the items that intersect the clip were kept.
        assert!(l.items.len() < 10, "{}", l.items.len());
        let img = rasterize(&l, &fonts(), 120, 120, 1.0);
        assert_eq!(img.pixel(50, 50), [0, 128, 0, 255]);
        assert!(white_at(&img, 110, 110));
    }

    #[test]
    fn clips_apply_to_rounded_items_and_bullets() {
        let radii = CornerRadii {
            top_left: Radius {
                x: 10.0,
                y: 10.0,
                ..Radius::default()
            },
            top_right: Radius {
                x: 10.0,
                y: 10.0,
                ..Radius::default()
            },
            bottom_right: Radius {
                x: 10.0,
                y: 10.0,
                ..Radius::default()
            },
            bottom_left: Radius {
                x: 10.0,
                y: 10.0,
                ..Radius::default()
            },
        };
        let items = vec![
            push_clip(rect(0.0, 0.0, 50.0, 100.0)),
            DisplayItem::RoundedRect {
                rect: rect(20.0, 10.0, 60.0, 30.0),
                color: RED,
                radii,
            },
            DisplayItem::RoundedBorder {
                rect: rect(20.0, 50.0, 60.0, 30.0),
                widths: EdgeSizes {
                    top: 4.0,
                    right: 4.0,
                    bottom: 4.0,
                    left: 4.0,
                },
                colors: Edges::all(BLUE),
                styles: Edges::all(BorderStyle::Solid),
                radii,
            },
            DisplayItem::Bullet {
                shape: BulletShape::Square,
                rect: rect(46.0, 90.0, 10.0, 8.0),
                color: GREEN,
            },
            DisplayItem::PopClip,
        ];
        let img = rasterize(&list(items), &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(30, 25), [255, 0, 0, 255]);
        assert!(white_at(&img, 50, 25));
        assert!(white_at(&img, 70, 25));
        assert_eq!(img.pixel(30, 52), [0, 0, 255, 255]);
        assert!(white_at(&img, 50, 52));
        assert!(white_at(&img, 70, 52));
        assert_eq!(img.pixel(48, 94), [0, 255, 0, 255]);
        assert!(white_at(&img, 50, 94));
    }

    #[test]
    fn box_clip_covers_list_markers() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut li = clipping(lbox(rect(40.0, 10.0, 50.0, 30.0), Color::TRANSPARENT));
        li.marker = Some(ListMarker::Bullet {
            shape: BulletShape::Square,
            // Document (30, 20), relative to the item's content origin (40, 10).
            rect: rect(-10.0, 10.0, 6.0, 6.0),
            color: BLUE,
            image: None,
        });
        root.children = vec![li].into();
        // The marker sits outside the item's padding box, so the clip hides it.
        let l = build_display_list(&tree(root));
        assert!(l.items.is_empty(), "{:?}", l.items);
    }

    // ---- inline element boxes ----

    fn inline_box(
        before_fragment: usize,
        r: Rect,
        bg: Color,
        border: lode_layout::EdgeSizes,
    ) -> lode_layout::InlineBoxFragment {
        lode_layout::InlineBoxFragment {
            node: lode_dom::Document::new().root(),
            before_fragment,
            rect: r,
            above: r.height,
            border,
            background_color: bg,
            look: None,
            border_color: Edges::all(BLUE),
            border_style: Edges::all(BorderStyle::Solid),
            opacity: 1.0,
            visible: true,
            hittable: true,
            silent: false,
            outline: None,
        }
    }

    fn widths(top: f32, right: f32, bottom: f32, left: f32) -> lode_layout::EdgeSizes {
        lode_layout::EdgeSizes {
            top,
            right,
            bottom,
            left,
        }
    }

    fn one_line(
        fragments: Vec<TextFragment>,
        inline_boxes: Vec<lode_layout::InlineBoxFragment>,
    ) -> LayoutBox {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        *root.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 100.0, 20.0),
            baseline: 15.0,
            fragments,
            atomics: vec![],
            inline_boxes,
            vertical: false,
        }];
        root
    }

    #[test]
    fn inline_boxes_paint_background_border_then_text_outer_first() {
        let t = |c: u8| TextFragment {
            color: Color::rgb(c, 0, 0),
            ..fragment("t")
        };
        let outer = inline_box(
            0,
            rect(0.0, 0.0, 60.0, 20.0),
            RED,
            widths(1.0, 1.0, 1.0, 1.0),
        );
        let inner = inline_box(
            1,
            rect(20.0, 2.0, 20.0, 16.0),
            GREEN,
            widths(0.0, 0.0, 0.0, 0.0),
        );
        let list = build_display_list(&tree(one_line(vec![t(1), t(2)], vec![outer, inner])));
        let kinds: Vec<String> = list
            .items
            .iter()
            .map(|i| match i {
                DisplayItem::SolidRect { color, .. } => format!("rect{}", color.r + color.g),
                DisplayItem::Border { widths, .. } => format!("border{}", widths.left),
                DisplayItem::Text { color, .. } => format!("text{}", color.r),
                other => format!("{other:?}"),
            })
            .collect();
        // Outer background and border, its first text, the inner background, the second text.
        assert_eq!(kinds, ["rect255", "border1", "text1", "rect255", "text2"]);
    }

    #[test]
    fn inline_box_without_border_widths_emits_only_the_background() {
        let b = inline_box(
            0,
            rect(0.0, 0.0, 10.0, 10.0),
            RED,
            widths(0.0, 0.0, 0.0, 0.0),
        );
        let list = build_display_list(&tree(one_line(vec![], vec![b])));
        assert!(matches!(
            list.items.as_slice(),
            [DisplayItem::SolidRect { .. }]
        ));
    }

    #[test]
    fn inline_box_edges_per_fragment_and_opacity() {
        let first = inline_box(
            0,
            rect(0.0, 0.0, 30.0, 10.0),
            RED,
            widths(1.0, 0.0, 1.0, 2.0),
        );
        let mut faded = inline_box(
            0,
            rect(0.0, 20.0, 30.0, 10.0),
            RED,
            widths(1.0, 3.0, 1.0, 0.0),
        );
        faded.opacity = 0.5;
        let mut root = one_line(vec![], vec![first]);
        let mut second = one_line(vec![], vec![faded]);
        root.lines.append(&mut second.lines);
        let list = build_display_list(&tree(root));
        let borders: Vec<_> = list
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Border { widths, colors, .. } => {
                    Some((widths.left, widths.right, colors.top.a))
                }
                _ => None,
            })
            .collect();
        assert_eq!(borders.len(), 2);
        assert_eq!((borders[0].0, borders[0].1), (2.0, 0.0), "start edge only");
        assert_eq!((borders[1].0, borders[1].1), (0.0, 3.0), "end edge only");
        assert_eq!(borders[0].2, 255);
        assert!(
            (i32::from(borders[1].2) - 128).abs() <= 1,
            "alpha follows opacity"
        );
        let rects: Vec<u8> = list
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::SolidRect { color, .. } => Some(color.a),
                _ => None,
            })
            .collect();
        assert_eq!(rects.len(), 2);
        assert!((i32::from(rects[1]) - 128).abs() <= 1);

        let mut gone = inline_box(
            0,
            rect(0.0, 0.0, 30.0, 10.0),
            RED,
            widths(1.0, 1.0, 1.0, 1.0),
        );
        gone.opacity = 0.0;
        assert!(
            build_display_list(&tree(one_line(vec![], vec![gone])))
                .items
                .is_empty()
        );
    }

    #[test]
    fn inline_box_pixels_background_and_first_fragment_border() {
        // 2 px blue left border only (a first fragment), red background, 20 x 10 px.
        let b = inline_box(
            0,
            rect(10.0, 10.0, 20.0, 10.0),
            RED,
            widths(0.0, 0.0, 0.0, 2.0),
        );
        let list = build_display_list(&tree(one_line(vec![], vec![b])));
        let img = rasterize(&list, &fonts(), 40, 40, 1.0);
        assert_eq!(img.pixel(10, 15), [0, 0, 255, 255], "left border");
        assert_eq!(img.pixel(11, 15), [0, 0, 255, 255]);
        assert_eq!(img.pixel(12, 15), RED_PX, "background");
        assert_eq!(
            img.pixel(29, 15),
            RED_PX,
            "no end edge: red up to the right side"
        );
        assert_eq!(img.pixel(30, 15), [255, 255, 255, 255]);
        assert_eq!(img.pixel(20, 9), [255, 255, 255, 255]);
    }

    // ---- visibility ----

    fn hide(b: &mut LayoutBox) {
        b.style.visibility = lode_css::Visibility::Hidden;
    }

    #[test]
    fn hidden_box_paints_no_own_items_but_visible_child_paints() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut parent = lbox(rect(10.0, 10.0, 40.0, 40.0), RED);
        parent.style.border_width = Edges::all(2.0);
        parent.style.border_style = Edges::all(BorderStyle::Solid);
        parent.style.outline_style = BorderStyle::Solid;
        parent.style.outline_width = 2.0;
        // Layout marks the text of a hidden element as not visible.
        let mut hidden_text = fragment("a");
        hidden_text.visible = false;
        *parent.lines = vec![LineBox {
            rect: rect(0.0, 0.0, 10.0, 10.0),
            baseline: 10.0,
            fragments: vec![hidden_text],
            atomics: vec![],
            inline_boxes: vec![],
            vertical: false,
        }];
        hide(&mut parent);
        // Relative to the parent's content origin (10, 10): document (60, 60) and (80, 10).
        let mut child = lbox(rect(50.0, 50.0, 10.0, 10.0), BLUE);
        child.style.visibility = lode_css::Visibility::Visible;
        let mut hidden_child = lbox(rect(70.0, 0.0, 10.0, 10.0), GREEN);
        hide(&mut hidden_child);
        parent.children = vec![child, hidden_child].into();
        root.children = vec![parent].into();
        let list = build_display_list(&tree(root));
        assert_eq!(list.items.len(), 1, "{:?}", list.items);
        assert!(matches!(list.items[0], DisplayItem::SolidRect { color, .. } if color == BLUE));
        let img = rasterize(&list, &fonts(), 100, 100, 1.0);
        assert_eq!(img.pixel(30, 30), [255, 255, 255, 255], "hidden background");
        assert_eq!(img.pixel(10, 30), [255, 255, 255, 255], "hidden border");
        assert_eq!(img.pixel(65, 65), [0, 0, 255, 255], "visible child");
    }

    #[test]
    fn hidden_text_and_inline_box_fragments_paint_nothing() {
        let mut f = fragment("a");
        f.visible = false;
        let mut b = inline_box(
            0,
            rect(10.0, 10.0, 20.0, 10.0),
            RED,
            widths(1.0, 1.0, 1.0, 1.0),
        );
        b.visible = false;
        let list = build_display_list(&tree(one_line(vec![f], vec![b])));
        assert!(list.items.is_empty(), "{:?}", list.items);
    }

    #[test]
    fn hidden_box_keeps_its_opacity_layer_and_clip_for_visible_children() {
        let mut root = lbox(rect(0.0, 0.0, 100.0, 100.0), Color::TRANSPARENT);
        let mut parent = with_opacity(lbox(rect(0.0, 0.0, 50.0, 50.0), RED), 0.5);
        parent.style.overflow_x = Overflow::Hidden;
        parent.style.overflow_y = Overflow::Hidden;
        hide(&mut parent);
        let mut child = lbox(rect(10.0, 10.0, 100.0, 10.0), BLUE);
        child.style.visibility = lode_css::Visibility::Visible;
        parent.children = vec![child].into();
        root.children = vec![parent].into();
        let list = build_display_list(&tree(root));
        assert!(
            matches!(list.items[0], DisplayItem::PushLayer { opacity, .. } if opacity == 0.5),
            "{:?}",
            list.items
        );
        assert!(
            list.items
                .iter()
                .any(|i| matches!(i, DisplayItem::PushClip { .. }))
        );
        let img = rasterize(&list, &fonts(), 100, 100, 1.0);
        // Faded blue over white inside the clip; nothing past the parent's padding box.
        let p = img.pixel(20, 15);
        assert!(p[0] > 100 && p[0] < 150 && p[2] == 255, "{p:?}");
        assert_eq!(img.pixel(70, 15), [255, 255, 255, 255], "clipped");
        assert_eq!(img.pixel(5, 40), [255, 255, 255, 255], "no background");
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;
    use lode_text::{Family, FontContext, FontQuery};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    fn solid(x: f32, y: f32, w: f32, h: f32, c: Color) -> DisplayItem {
        DisplayItem::SolidRect {
            rect: rect(x, y, w, h),
            color: c,
        }
    }

    fn list(items: Vec<DisplayItem>) -> DisplayList {
        DisplayList {
            background: Color::WHITE,
            items,
        }
    }

    fn text(f: &FontContext, x: f32, y: f32, size: f32, s: &str) -> DisplayItem {
        let font = f.select(&FontQuery {
            family: Family::SansSerif,
            weight: 400,
            italic: false,
        });
        DisplayItem::Text {
            origin: Point { x, y },
            font,
            font_size: size,
            color: Color::BLACK,
            glyphs: f.shape(font, size, s).glyphs.into(),
            font_palette: Default::default(),
            skew: 0.0,
            vertical: None,
        }
    }

    /// Renders with and without the index and requires identical images.
    fn assert_same(l: &DisplayList, f: &FontContext, w: u32, h: u32, scale: f32, y: f32) {
        let ix = DisplayIndex::build(l);
        let at = Point { x: 0.0, y };
        let a = rasterize_viewport(l, f, w, h, scale, at);
        let b = rasterize_viewport_indexed(l, &ix, f, w, h, scale, at);
        assert!(a == b, "indexed output differs at scroll {y} scale {scale}");
    }

    fn mixed_list(f: &FontContext) -> DisplayList {
        let mut items = Vec::new();
        for i in 0..60 {
            let y = i as f32 * 25.0;
            items.push(solid(
                (i % 7) as f32 * 9.0,
                y,
                40.0,
                18.0,
                Color::rgb(i as u8 * 4, 90, 200),
            ));
            items.push(text(f, 4.0, y + 14.0, 14.0 + (i % 3) as f32 * 10.0, "Hxg"));
        }
        // A clip and a layer that start above many viewports and end inside/below them.
        items.insert(
            10,
            DisplayItem::PushClip {
                rect: rect(10.0, 100.0, 80.0, 900.0),
            },
        );
        items.insert(
            11,
            DisplayItem::PushLayer {
                bounds: rect(0.0, 90.0, 200.0, 700.0),
                opacity: 0.5,
            },
        );
        items.insert(
            12,
            DisplayItem::PushClip {
                rect: rect(20.0, 200.0, 50.0, 300.0),
            },
        );
        items.insert(30, DisplayItem::PopClip);
        items.insert(40, DisplayItem::PopLayer);
        items.insert(50, DisplayItem::PopClip);
        // Items with unbounded extents.
        items.push(solid(0.0, f32::NAN, 10.0, 10.0, Color::rgb(255, 0, 0)));
        items.push(solid(0.0, 5.0, 10.0, f32::INFINITY, Color::rgb(0, 255, 0)));
        items.push(solid(0.0, 1.0e30, 10.0, 10.0, Color::rgb(0, 0, 255)));
        list(items)
    }

    #[test]
    fn indexed_output_is_pixel_identical_to_linear() {
        let f = FontContext::with_bundled_fonts();
        let l = mixed_list(&f);
        // Scrolls include item edges (25-px grid), negative and huge offsets, and fractions.
        for y in [
            -50.0, 0.0, 0.5, 17.0, 24.5, 25.0, 99.0, 100.0, 101.0, 333.3, 640.0, 1000.0, 1499.0,
            1600.0, 5000.0, 1.0e9,
        ] {
            assert_same(&l, &f, 120, 160, 1.0, y);
            assert_same(&l, &f, 90, 100, 2.0, y);
        }
        assert_same(&l, &f, 50, 50, f32::NAN, 120.0);
        let ix = DisplayIndex::build(&l);
        let _ = ix.query(f32::NAN, 1.0);
    }

    /// The packed-integer sort of `DisplayIndex::build` gives exactly the order of the pair
    /// comparator it replaced (top by `f32::total_cmp`, then item index), including signed
    /// zeros, infinities, subnormals, extremes and repeated tops.
    #[test]
    fn index_order_matches_the_pair_comparator() {
        let special = [
            0.0,
            -0.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MIN,
            f32::MAX,
            f32::MIN_POSITIVE,
            -f32::MIN_POSITIVE,
            f32::from_bits(1),
            -f32::from_bits(1),
            1.0,
            -1.0,
            25.0,
            25.5,
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for len in [0usize, 1, 2, 3, 17, 200, 2000] {
            let mut entries = Vec::new();
            let mut item = 0u32;
            for _ in 0..len {
                let r = next();
                let top = match r % 4 {
                    0 => special[(r >> 8) as usize % special.len()],
                    1 => f32::from_bits((r >> 16) as u32),
                    _ => ((r >> 16) % 64) as f32 * 12.5 - 200.0,
                };
                if top.is_nan() {
                    continue;
                }
                item += 1 + (r >> 60) as u32;
                entries.push((top, top + 1.0, item));
            }
            let mut expected = entries.clone();
            expected.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
            let got: Vec<(f32, f32, u32)> =
                index_order(&entries).iter().map(|&k| entries[k]).collect();
            assert_eq!(got.len(), expected.len());
            for (g, e) in got.iter().zip(&expected) {
                assert_eq!(g.0.to_bits(), e.0.to_bits(), "len {len}");
                assert_eq!(g.2, e.2, "len {len}");
            }
        }
    }

    #[test]
    fn glyph_overflow_beyond_the_box_is_kept() {
        let f = FontContext::with_bundled_fonts();
        // Large glyphs whose ink extends well beyond the baseline-based extent's centre.
        let l = list(vec![
            text(&f, 2.0, 120.0, 90.0, "Hg"),
            text(&f, 2.0, 300.0, 90.0, "Hg"),
        ]);
        for y in (0..320).step_by(7) {
            assert_same(&l, &f, 200, 60, 1.0, y as f32);
        }
    }

    #[test]
    fn query_keeps_stack_items_and_order() {
        let l = list(vec![
            DisplayItem::PushClip {
                rect: rect(0.0, 0.0, 10.0, 10_000.0),
            },
            solid(0.0, 0.0, 5.0, 5.0, Color::BLACK),
            solid(0.0, 5000.0, 5.0, 5.0, Color::BLACK),
            DisplayItem::PopClip,
            solid(0.0, f32::NAN, 5.0, 5.0, Color::BLACK),
            solid(0.0, 4990.0, 5.0, 30.0, Color::BLACK),
        ]);
        let ix = DisplayIndex::build(&l);
        assert_eq!(ix.query(4995.0, 5100.0).items, vec![0, 2, 3, 4, 5]);
        assert_eq!(ix.query(-10.0, 1.0).items, vec![0, 1, 3, 4]);
        assert_eq!(ix.query(f32::NAN, 0.0).items, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn mismatched_index_is_ignored() {
        let f = FontContext::with_bundled_fonts();
        let a = list(vec![solid(0.0, 0.0, 10.0, 10.0, Color::BLACK)]);
        let b = list(vec![
            solid(0.0, 0.0, 10.0, 10.0, Color::BLACK),
            solid(0.0, 20.0, 10.0, 10.0, Color::BLACK),
        ]);
        let ix = DisplayIndex::build(&a);
        let p = Point { x: 0.0, y: 0.0 };
        assert!(
            rasterize_viewport_indexed(&b, &ix, &f, 30, 40, 1.0, p)
                == rasterize_viewport(&b, &f, 30, 40, 1.0, p)
        );
    }

    #[test]
    fn viewport_query_visits_far_fewer_items_than_the_list_holds() {
        const N: usize = 200_000;
        let mut items = Vec::with_capacity(N);
        // A page-tall background is an outlier that always intersects.
        items.push(solid(0.0, 0.0, 800.0, N as f32 * 10.0, Color::WHITE));
        for i in 0..N - 1 {
            items.push(solid(0.0, i as f32 * 10.0, 100.0, 8.0, Color::BLACK));
        }
        let l = list(items);
        let ix = DisplayIndex::build(&l);
        assert_eq!(ix.item_count(), N);
        // Middle of a 2 000 000 px page; a 600 px viewport shows about 60 rows.
        let q = ix.query(1_000_000.0, 1_000_600.0);
        assert!(q.items.len() < 100, "{} hits", q.items.len());
        assert!(q.visited < 200, "{} nodes visited of {N}", q.visited);
        assert!(q.items.windows(2).all(|w| w[0] < w[1]));
        // Extreme coordinates neither panic nor grow the index.
        for (a, b) in [
            (f32::INFINITY, f32::INFINITY),
            (f32::NEG_INFINITY, f32::INFINITY),
            (-1.0e38, 1.0e38),
        ] {
            let _ = ix.query(a, b);
        }
        let f = FontContext::with_bundled_fonts();
        let at = Point {
            x: 0.0,
            y: 1_000_000.0,
        };
        assert!(
            rasterize_viewport_indexed(&l, &ix, &f, 200, 600, 1.0, at)
                == rasterize_viewport(&l, &f, 200, 600, 1.0, at)
        );
    }
}

#[cfg(test)]
mod border_image_tests;
#[cfg(test)]
mod border_tests;

#[cfg(test)]
mod stacking_tests;

#[cfg(test)]
mod filter_tests;

#[cfg(test)]
mod bitmap_glyph_tests;
#[cfg(test)]
mod blend_tests;
#[cfg(test)]
mod image_tests;

#[cfg(test)]
mod shadow_tests;

#[cfg(test)]
mod text_stroke_tests;

#[cfg(test)]
mod hit_map_tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    /// Builds a map from `(item, owner)` pairs; node ids are taken from a scratch document.
    fn map(entries: Vec<(DisplayItem, Option<usize>)>) -> (HitMap, Vec<lode_dom::NodeId>) {
        let mut doc = lode_dom::Document::new();
        let ids: Vec<_> = (0..4)
            .map(|_| doc.create_element("div", Vec::new()))
            .collect();
        let items = entries.iter().map(|e| e.0.clone()).collect();
        let owners = entries.iter().map(|e| e.1.map(|i| ids[i])).collect();
        (HitMap::new(items, owners), ids)
    }

    fn solid(r: Rect) -> DisplayItem {
        DisplayItem::SolidRect {
            rect: r,
            color: Color::TRANSPARENT,
        }
    }

    #[test]
    fn last_painted_wins_and_edges_are_half_open() {
        let (m, ids) = map(vec![
            (solid(rect(0.0, 0.0, 10.0, 10.0)), Some(0)),
            (solid(rect(5.0, 5.0, 10.0, 10.0)), Some(1)),
        ]);
        assert_eq!(m.hit(2.0, 2.0).unwrap().node, ids[0]);
        assert_eq!(m.hit(7.0, 7.0).unwrap().node, ids[1]);
        assert_eq!(m.hit(15.0, 7.0), None);
        assert_eq!(m.hit(f32::NAN, 7.0), None);
        assert_eq!(m.hit(10.0, 2.0), None);
    }

    #[test]
    fn rounded_overflow_clip_hides_hits_outside_the_corner() {
        let clip = |r| DisplayItem::PushClip { rect: r };
        let target = rect(10.0, 10.0, 60.0, 60.0);
        let (m, ids) = map(vec![
            (clip(target), None),
            (
                DisplayItem::PushClipPath {
                    bounds: target,
                    shape: Box::new(ClipShape::Rect {
                        rect: target,
                        radii: CornerRadii {
                            top_left: Radius {
                                x: 25.0,
                                y: 25.0,
                                ..Radius::default()
                            },
                            top_right: Radius {
                                x: 25.0,
                                y: 25.0,
                                ..Radius::default()
                            },
                            bottom_right: Radius {
                                x: 25.0,
                                y: 25.0,
                                ..Radius::default()
                            },
                            bottom_left: Radius {
                                x: 25.0,
                                y: 25.0,
                                ..Radius::default()
                            },
                        },
                    }),
                },
                None,
            ),
            (solid(rect(0.0, 0.0, 100.0, 100.0)), Some(0)),
            (DisplayItem::PopClipPath, None),
            (DisplayItem::PopClip, None),
        ]);
        assert_eq!(m.hit(40.0, 40.0).unwrap().node, ids[0]);
        assert_eq!(m.hit(40.0, 11.0).unwrap().node, ids[0]);
        assert!(
            m.hit(11.0, 11.0).is_none(),
            "the corner is outside the rounded clip"
        );
        assert!(m.hit(5.0, 5.0).is_none());
    }

    #[test]
    fn nested_clips_hide_content_outside_any_of_them() {
        let clip = |r| DisplayItem::PushClip { rect: r };
        let (m, ids) = map(vec![
            (clip(rect(0.0, 0.0, 10.0, 10.0)), None),
            (clip(rect(5.0, 0.0, 10.0, 10.0)), None),
            (solid(rect(0.0, 0.0, 100.0, 100.0)), Some(0)),
            (DisplayItem::PopClip, None),
            (DisplayItem::PopClip, None),
            (solid(rect(0.0, 20.0, 100.0, 10.0)), Some(1)),
        ]);
        // Inside both clips; inside only the outer one; inside only the inner one.
        assert_eq!(m.hit(7.0, 5.0).unwrap().node, ids[0]);
        assert_eq!(m.hit(2.0, 5.0), None);
        assert_eq!(m.hit(12.0, 5.0), None);
        // Clips are closed again for later items.
        assert_eq!(m.hit(2.0, 25.0).unwrap().node, ids[1]);
    }

    #[test]
    fn rounded_corners_are_cut_away() {
        let r = Radius {
            x: 10.0,
            y: 10.0,
            ..Radius::default()
        };
        let radii = CornerRadii {
            top_left: r,
            top_right: r,
            bottom_right: r,
            bottom_left: r,
        };
        let (m, ids) = map(vec![(
            DisplayItem::RoundedRect {
                rect: rect(0.0, 0.0, 40.0, 40.0),
                color: Color::TRANSPARENT,
                radii,
            },
            Some(2),
        )]);
        assert_eq!(m.hit(20.0, 20.0).unwrap().node, ids[2]);
        assert_eq!(m.hit(0.5, 0.5), None);
        assert_eq!(m.hit(39.5, 0.5), None);
        assert_eq!(m.hit(39.5, 39.5), None);
        assert_eq!(m.hit(0.5, 39.5), None);
        assert_eq!(m.hit(5.0, 5.0).unwrap().node, ids[2]);
        assert_eq!(m.hit(20.0, 0.5).unwrap().node, ids[2]);
    }

    #[test]
    fn corner_shapes_apply_to_hit_testing() {
        let radii = |shape: CornerShape| {
            let rad = Radius {
                x: 20.0,
                y: 20.0,
                shape,
            };
            CornerRadii {
                top_left: rad,
                top_right: rad,
                bottom_right: rad,
                bottom_left: rad,
            }
        };
        let hit = |shape: CornerShape, x: f32, y: f32| {
            let (m, ids) = map(vec![(
                DisplayItem::RoundedRect {
                    rect: rect(0.0, 0.0, 60.0, 60.0),
                    color: Color::TRANSPARENT,
                    radii: radii(shape),
                },
                Some(0),
            )]);
            m.hit(x, y).map(|h| h.node) == Some(ids[0])
        };
        // (4, 4): normalized p=q=0.8, inside only square and squircle.
        assert!(hit(CornerShape::Square, 4.0, 4.0));
        assert!(hit(CornerShape::Superellipse(2.0), 4.0, 4.0));
        assert!(!hit(CornerShape::ROUND, 4.0, 4.0));
        assert!(!hit(CornerShape::Superellipse(0.0), 4.0, 4.0));
        assert!(!hit(CornerShape::Superellipse(-1.0), 4.0, 4.0));
        assert!(!hit(CornerShape::Notch, 4.0, 4.0));
        // (7, 7): p=q=0.65, inside round and squircle but cut by bevel, scoop and notch.
        assert!(hit(CornerShape::ROUND, 7.0, 7.0));
        assert!(!hit(CornerShape::Superellipse(0.0), 7.0, 7.0));
        assert!(!hit(CornerShape::Superellipse(-1.0), 7.0, 7.0));
        assert!(!hit(CornerShape::Notch, 7.0, 7.0));
        // (12, 12): p=q=0.4, inside bevel but cut by scoop and notch.
        assert!(hit(CornerShape::Superellipse(0.0), 12.0, 12.0));
        assert!(!hit(CornerShape::Superellipse(-1.0), 12.0, 12.0));
        assert!(!hit(CornerShape::Notch, 12.0, 12.0));
        // (18, 18): p=q=0.1, inside scoop but still cut by notch.
        assert!(hit(CornerShape::Superellipse(-1.0), 18.0, 18.0));
        assert!(!hit(CornerShape::Notch, 18.0, 18.0));
        // A rounded clip follows the same shape.
        let clip = |shape: CornerShape| {
            let target = rect(0.0, 0.0, 60.0, 60.0);
            let (m, ids) = map(vec![
                (
                    DisplayItem::PushClipPath {
                        bounds: target,
                        shape: Box::new(ClipShape::Rect {
                            rect: target,
                            radii: radii(shape),
                        }),
                    },
                    None,
                ),
                (solid(target), Some(0)),
                (DisplayItem::PopClipPath, None),
            ]);
            (
                m.hit(7.0, 7.0).map(|h| h.node) == Some(ids[0]),
                m.hit(12.0, 12.0).is_some(),
            )
        };
        assert_eq!(clip(CornerShape::ROUND), (true, true));
        assert_eq!(clip(CornerShape::Superellipse(0.0)), (false, true));
        assert_eq!(clip(CornerShape::Notch), (false, false));
    }

    /// A transform group around `inner`, with bounds computed from `inner`'s extent (as the
    /// builder does for its targets).
    fn group(
        m: Matrix,
        bounds: Rect,
        mut inner: Vec<(DisplayItem, Option<usize>)>,
    ) -> Vec<(DisplayItem, Option<usize>)> {
        let mut v = vec![(
            DisplayItem::PushTransform {
                bounds,
                matrix: m.to_f32(),
            },
            None,
        )];
        v.append(&mut inner);
        v.push((DisplayItem::PopTransform, None));
        v
    }

    fn clip(r: Rect) -> (DisplayItem, Option<usize>) {
        (DisplayItem::PushClip { rect: r }, None)
    }

    fn pop_clip() -> (DisplayItem, Option<usize>) {
        (DisplayItem::PopClip, None)
    }

    #[test]
    fn translate_moves_the_target() {
        let b = rect(0.0, 0.0, 10.0, 10.0);
        let (m, ids) = map(group(
            Matrix::translate(100.0, 50.0),
            b,
            vec![(solid(b), Some(0))],
        ));
        assert_eq!(m.hit(2.0, 2.0), None);
        let h = m.hit(102.0, 52.0).unwrap();
        assert_eq!(h.node, ids[0]);
        // The rectangle is reported in local coordinates.
        assert_eq!(h.rect, b);
        assert_eq!(m.hit(110.0, 52.0), None);
        assert_eq!(m.hit(102.0, 60.0), None);
    }

    #[test]
    fn rotate_45_hits_the_rotated_area_only() {
        let b = rect(0.0, 0.0, 100.0, 100.0);
        let rot = Matrix::translate(50.0, 50.0)
            .compose(Matrix::rotate(45.0))
            .compose(Matrix::translate(-50.0, -50.0));
        let bounds = rot.bounds_rect(b).unwrap();
        let (m, ids) = map(group(rot, b, vec![(solid(b), Some(0))]));
        assert_eq!(bounds.y.round(), -21.0);
        // The corner of the untransformed box is outside the diamond ...
        assert_eq!(m.hit(2.0, 2.0), None);
        assert_eq!(m.hit(98.0, 98.0), None);
        // ... the centre and the tip, which the untransformed box does not contain, are inside.
        assert_eq!(m.hit(50.0, 50.0).unwrap().node, ids[0]);
        assert_eq!(m.hit(50.0, -15.0).unwrap().node, ids[0]);
        assert_eq!(m.hit(115.0, 50.0).unwrap().node, ids[0]);
        // The local rectangle is the untransformed one.
        assert_eq!(m.hit(50.0, -15.0).unwrap().rect, b);
    }

    #[test]
    fn scale_enlarges_the_target() {
        let b = rect(10.0, 10.0, 10.0, 10.0);
        let sc = Matrix::scale(3.0, 2.0);
        let (m, ids) = map(group(sc, b, vec![(solid(b), Some(1))]));
        // Local (10..20, 10..20) maps to (30..60, 20..40).
        assert_eq!(m.hit(15.0, 15.0), None);
        assert_eq!(m.hit(35.0, 25.0).unwrap().node, ids[1]);
        assert_eq!(m.hit(59.0, 39.0).unwrap().node, ids[1]);
        assert_eq!(m.hit(61.0, 39.0), None);
        assert_eq!(m.hit(59.0, 41.0), None);
    }

    #[test]
    fn nested_transforms_compose() {
        let b = rect(0.0, 0.0, 10.0, 10.0);
        let inner = group(Matrix::scale(2.0, 2.0), b, vec![(solid(b), Some(1))]);
        // The outer group holds a box of its own and the scaled inner group.
        let mut items = vec![(solid(b), Some(0))];
        items.extend(inner);
        let outer_bounds = rect(0.0, 0.0, 20.0, 20.0);
        let (m, ids) = map(group(Matrix::translate(100.0, 0.0), outer_bounds, items));
        assert_eq!(m.hit(105.0, 5.0).unwrap().node, ids[1]);
        assert_eq!(m.hit(115.0, 15.0).unwrap().node, ids[1]);
        assert_eq!(m.hit(121.0, 5.0), None);
        assert_eq!(m.hit(5.0, 5.0), None);
    }

    #[test]
    fn outer_clip_applies_in_outer_space_to_a_transformed_group() {
        let b = rect(0.0, 0.0, 10.0, 10.0);
        let mut items = vec![clip(rect(100.0, 0.0, 5.0, 10.0))];
        items.extend(group(
            Matrix::translate(100.0, 0.0),
            b,
            vec![(solid(b), Some(0))],
        ));
        items.push(pop_clip());
        items.push((solid(rect(0.0, 50.0, 10.0, 10.0)), Some(1)));
        let (m, ids) = map(items);
        assert_eq!(m.hit(102.0, 5.0).unwrap().node, ids[0]);
        // Inside the box but outside the clip (which is in outer coordinates).
        assert_eq!(m.hit(107.0, 5.0), None);
        // Local-space interpretation of the clip would hit here; it must not.
        assert_eq!(m.hit(2.0, 5.0), None);
        // The clip closes again after the group.
        assert_eq!(m.hit(2.0, 55.0).unwrap().node, ids[1]);
    }

    #[test]
    fn clip_inside_a_group_is_local() {
        let b = rect(0.0, 0.0, 20.0, 10.0);
        let items = group(
            Matrix::translate(100.0, 0.0),
            b,
            vec![
                clip(rect(0.0, 0.0, 5.0, 10.0)),
                (solid(b), Some(0)),
                pop_clip(),
                (solid(rect(10.0, 0.0, 5.0, 10.0)), Some(1)),
            ],
        );
        let (m, ids) = map(items);
        assert_eq!(m.hit(102.0, 5.0).unwrap().node, ids[0]);
        // Past the local clip: the first target is cut, the unclipped later one is hit.
        assert_eq!(m.hit(108.0, 5.0), None);
        assert_eq!(m.hit(112.0, 5.0).unwrap().node, ids[1]);
        assert_eq!(m.hit(2.0, 5.0), None);
    }

    #[test]
    fn non_invertible_groups_are_not_hittable() {
        let b = rect(0.0, 0.0, 10.0, 10.0);
        for mx in [
            Matrix::scale(0.0, 1.0),
            Matrix {
                a: f64::NAN,
                ..Matrix::IDENTITY
            },
            Matrix {
                a: 1.0,
                b: 2.0,
                c: 2.0,
                d: 4.0,
                e: 0.0,
                f: 0.0,
            },
        ] {
            let mut items = vec![clip(rect(0.0, 0.0, 50.0, 50.0))];
            items.extend(group(mx, b, vec![clip(b), (solid(b), Some(0)), pop_clip()]));
            items.push(pop_clip());
            items.push((solid(rect(20.0, 20.0, 5.0, 5.0)), Some(1)));
            let (m, ids) = map(items);
            assert_eq!(m.hit(5.0, 5.0), None);
            assert_eq!(m.hit(0.0, 0.0), None);
            // Balanced: the following sibling is still hit.
            assert_eq!(m.hit(21.0, 21.0).unwrap().node, ids[1]);
        }
    }

    #[test]
    fn group_is_culled_by_its_transformed_extent() {
        let b = rect(0.0, 0.0, 10.0, 10.0);
        let (m, _) = map(group(
            Matrix::translate(0.0, 1000.0),
            b,
            vec![(solid(b), Some(0))],
        ));
        assert_eq!(m.hit(5.0, 5.0), None);
        assert!(m.hit(5.0, 1005.0).is_some());
    }
}

#[cfg(test)]
mod index_property_tests;
#[cfg(test)]
mod transform_tests;

#[cfg(test)]
mod oblique_tests;

#[cfg(test)]
mod background_tests;

#[cfg(test)]
mod fixed_tests;

#[cfg(test)]
mod clip_path_tests;

#[cfg(test)]
mod mask_tests;

#[cfg(test)]
mod file_selector_button_tests;
#[cfg(test)]
mod layer_tests;
#[cfg(test)]
mod snap_tests;

/// Paint a single premultiplied Canvas layer within the regular filter budget.
pub fn filter_canvas(layer: &mut tiny_skia::Pixmap, filters: &[lode_css::FilterFunction]) -> bool {
    let pixels = u64::from(layer.width()) * u64::from(layer.height());
    if pixels > MAX_FILTER_PIXELS
        || pixels.saturating_mul(filter::passes(filters)) > MAX_FILTER_WORK
    {
        return false;
    }
    filter::apply(layer, filters, 1.);
    true
}
/// Sample a sorted Canvas conic gradient in the same colour space as a CSS gradient.
pub fn canvas_conic_pixel(
    stops: &[(f32, [f32; 4])],
    position: f32,
) -> tiny_skia::PremultipliedColorU8 {
    gradient::conic_pixel(stops, position)
}

/// Most layers of a page that are offered to a compositor to move by itself.
const MAX_MOTION: usize = 32;

#[derive(Clone, Debug, PartialEq)]
struct Candidate {
    node: lode_dom::NodeId,
    outer: std::ops::Range<usize>,
    inner: std::ops::Range<usize>,
    rect: Rect,
}

/// The full paint group and its contents without the opacity and transform
/// wrappers. The latter can be rasterized once, then placed at each frame.
#[derive(Clone, Debug)]
pub struct MotionLayer {
    pub outer: std::ops::Range<usize>,
    pub inner: std::ops::Range<usize>,
    pub rect: Rect,
    pub motion: lode_css::LayerMotion,
}
impl HitMap {
    pub fn motion_layers(
        &self,
        timeline: &lode_css::Transitions,
        styles: &lode_css::StyledDocument,
    ) -> Vec<MotionLayer> {
        self.motion
            .iter()
            .filter_map(|c| {
                Some(MotionLayer {
                    outer: c.outer.clone(),
                    inner: c.inner.clone(),
                    rect: c.rect,
                    motion: timeline.layer_motion(c.node, styles)?,
                })
            })
            .collect()
    }
}
