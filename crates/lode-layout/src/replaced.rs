//! Replaced elements: `<img>` (HTML §4.8.3), sized by CSS 2.2 §10.3.2 / §10.3.4 (width),
//! §10.6.2 (height) and §10.4 (the min/max constraint table), with CSS Box Sizing 4 §7
//! (`aspect-ratio`) for the ratio.
//!
//! An `<img>` generates a replaced box whatever its `display`: atomic inline for the default
//! `inline`/`inline-block` (laid out on the line by the atomic-inline path of [`crate::inline`],
//! baseline on the bottom margin edge, §10.8), a block-level box for `display: block` (auto
//! horizontal margins centre it, §10.3.4), a float, a flex or grid item or an out-of-flow box.
//! The box has no children; its content box shows the image (see [`ReplacedContent`]).
//!
//! The natural size is the decoded size divided by the image's density (HTML §4.8.4.3: an image
//! chosen from a `srcset` at `2x`, or by a width descriptor, has density 2 or width / source
//! size; a plain `src` has density 1), in CSS px. No `image-resolution`. The `width` and `height` attributes are presentational hints that
//! `lode-css` turns into `width`/`height` declarations below every author rule.
//!
//! Used content size ([`used_size`]), with W and H the CSS `width`/`height` (`auto` when a
//! percentage has no basis) and ratio the `aspect-ratio` property or else the natural ratio:
//! - W and H given: both as given.
//! - W given: H = W / ratio, else the natural height, else 0. H given: symmetrical.
//! - Neither: the natural size (with an explicit `aspect-ratio`, the natural width and the height
//!   from the ratio), constrained by `min-*`/`max-*` with the table of §10.4 that keeps the
//!   proportions. Without a natural size (a broken image, or one that failed to load) the box is
//!   0 x 0, and so it keeps no space for alt text.
//! - Each given or derived size is clamped by its own `min-*`/`max-*` (the maximum first, then
//!   the minimum); only the neither-given case uses the proportion-preserving table.
//!
//! A broken image (no entry in the [`ImageMap`]: no `src`, or the load failed or was blocked)
//! with a non-empty `alt` generates an icon and at most [`MAX_ALT_CHARS`] characters of
//! text. In standards mode an inline fallback sizes to its contents. Other display modes
//! and quirks mode retain specified dimensions. A broken image with an empty or missing `alt`
//! keeps the replaced-box sizing above and paints nothing; an image that is still loading
//! shows neither.
//!
//! A `<canvas>` (HTML §4.12.5) is a replaced box while scripting is enabled. Its natural size
//! is the `width` / `height` attribute pair parsed as non-negative integers (HTML §2.4.4.4;
//! default 300 x 150), with a natural ratio only when both are non-zero; CSS sizing, `min-*` /
//! `max-*`, `aspect-ratio` and `object-fit` / `object-position` work as for `<img>`. Until a
//! drawing context paints the bitmap the box has no image and paints transparently, while
//! keeping its size. Its children are not laid out. While scripting is disabled, the element
//! is not replaced and its children are the fallback content laid out in its place.
//!
//! A `<video>` (HTML §4.8.6) is always a replaced box. Its natural size is the `width` /
//! `height` attribute pair parsed like a `<canvas>` (non-negative integers, default 300 x 150;
//! these attributes are also presentational hints), with a natural ratio when both are non-zero.
//! A `poster` image that the page has already decoded shows in the content box using
//! `object-fit` / `object-position` (the UA sheet sets `object-fit: contain`); without one the
//! box paints transparently. Its `<source>` / `<track>` children and fallback content are not
//! laid out. There is no media playback, decoder, poster fetch or media controls.
//!
//! An out-of-flow image takes the same used width (CSS 2.2 §10.3.8: the width of an inline
//! replaced box, so an `auto` width is the natural width) and then the over-constrained offset
//! rules of that section: `right` is ignored in a left-to-right containing block. A form control
//! and a frame keep the §10.3.7 equation instead (see [`crate::block`]).
//!
//! `image-orientation` (inherited): `from-image` (the initial value) keeps the upright image,
//! with its size; `none` uses the pixels and the size as stored in the file, so the natural
//! size of a 90° or 270° oriented JPEG is the transposed one. The stored pixels are kept by the
//! decoded image (one buffer at most, made on the first use). Background images are not
//! affected (the property applies to content images only). `object-fit`,
//! `object-position` and `image-rendering` place and resample the image at paint time.
//!
//! `object-view-box` (CSS Images 5 §5.1) replaces the natural size of a loaded image with the
//! view box's width and height, and its natural ratio with the view box's ratio; the view box
//! is resolved against the upright (or stored, with `image-orientation: none`) natural size.
//! The coefficients of the sizing rules above then work from that new natural size.
//!
//! `stretch` and `stretch(<length-percentage>)` work on both axes for `width`, `height` and
//! their `min-*` / `max-*` forms (CSS Box Sizing 4 §4.2): the stretch-fit size is the argument
//! (or the containing block's size in the axis) minus the margins and box edges, a block-axis
//! `stretch` keeps the ratio in the other axis, and a definite `min-*` / `max-*` transfers
//! through the ratio or clamps the derived size (CSS 2.2 §10.4).
//!
//! Not supported: `loading`, `usemap`, and the intrinsic size keywords (`min-content`, ...) on a
//! replaced element, which act as `auto`.

use std::collections::HashMap;
use std::sync::Arc;

use lode_css::{BoxSizing, ComputedStyle, ImageOrientation, SizeKeyword};
use lode_image::DecodedImage;

use crate::block::{content_size, horizontal_edges, size_limits};
use crate::text_system::{MAX_COORD, finite, non_negative};

/// What the page knows about the image of one `<img>` element, for [`crate::layout_with_images`].
///
/// An element without an entry has no image and is broken (no `src`, a blocked or failed
/// load): with a non-empty `alt` it shows the alt text (see the module docs). An entry with no
/// `image` is an image that is still loading: it keeps its specified size and shows nothing.
#[derive(Clone, Debug)]
pub struct ImageEntry {
    /// The decoded image; `None` while it loads.
    pub image: Option<Arc<DecodedImage>>,
    /// The density of the chosen source (`srcset` `2x`, or width descriptor over source size;
    /// 1 for a plain `src`): the natural size is the pixel size divided by it. Used when it is
    /// finite and positive, clamped to [`MIN_DENSITY`, `MAX_DENSITY`]; otherwise it counts as 1.
    pub density: f32,
}

/// One shared fallback bitmap, independent of the failed request. The empty
/// frame and mountain silhouette occupy one 16 CSS pixel square at 1x.
pub(crate) fn missing_image_icon() -> Arc<DecodedImage> {
    static ICON: std::sync::OnceLock<Arc<DecodedImage>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let mut pixels = vec![0; 16 * 16 * 4];
        for y in 1..15 {
            for x in 1usize..15 {
                let color = if matches!(x, 1 | 14) || matches!(y, 1 | 14) {
                    [128, 138, 148, 255]
                } else if y >= 7 + x.abs_diff(5) || y >= 9 + x.abs_diff(11) {
                    [70, 145, 90, 255]
                } else if (9..12).contains(&x) && (4..7).contains(&y) {
                    [85, 153, 213, 255]
                } else {
                    [230, 239, 248, 255]
                };
                let start = (16 * y + x) * 4;
                pixels[start..start + 4].copy_from_slice(&color);
            }
        }
        Arc::new(DecodedImage::from_premultiplied(16, 16, pixels).expect("fixed 16x16 icon"))
    })
    .clone()
}

/// Longest alt text that is rendered, in characters; the rest is dropped.
pub const MAX_ALT_CHARS: usize = 1024;

/// Smallest and largest image density layout uses (a guard against absurd `srcset` values).
pub const MIN_DENSITY: f32 = 0.01;
pub const MAX_DENSITY: f32 = 100.0;

impl ImageEntry {
    /// A loaded image of density `density`.
    pub fn loaded(image: Arc<DecodedImage>, density: f32) -> ImageEntry {
        ImageEntry {
            image: Some(image),
            density,
        }
    }

    /// An image that is still loading.
    pub fn pending() -> ImageEntry {
        ImageEntry {
            image: None,
            density: 1.0,
        }
    }

    /// The image to show for a computed `image-orientation`: the decoded (upright) image for
    /// `from-image`, and the pixels as stored in the file for `none` (see
    /// [`DecodedImage::stored`]; the stored image is kept by the decoded image, so this makes
    /// no new copy after the first call). `None` while the image loads or when it is broken.
    pub fn image_for(&self, orientation: ImageOrientation) -> Option<Arc<DecodedImage>> {
        let image = self.image.as_ref()?;
        match orientation {
            ImageOrientation::FromImage => Some(Arc::clone(image)),
            // `stored` gives `None` when the decoded pixels already are the stored ones (no
            // EXIF orientation): they are shown as they are.
            ImageOrientation::None => image.stored().or_else(|| Some(Arc::clone(image))),
        }
    }
}

impl From<Arc<DecodedImage>> for ImageEntry {
    /// A loaded image of density 1.
    fn from(image: Arc<DecodedImage>) -> ImageEntry {
        ImageEntry::loaded(image, 1.0)
    }
}

/// The images a layout needs the sizes of, for [`crate::layout_with_images`]: the state of each
/// `<img>` element that has any (as the map this dereferences to), and `urls`.
#[derive(Clone, Debug, Default)]
pub struct ImageMap {
    nodes: lode_dom::NodeMap<ImageEntry>,
    /// The loaded images of `content`, by the URL in the style (see [`crate::content_urls`]).
    pub urls: HashMap<Arc<str>, Arc<DecodedImage>>,
    /// The loaded images of `shape-outside: url()` on floats, by the URL in the style (see
    /// [`crate::shape_outside_urls`]): loaded in CORS anonymous mode for shape use.
    pub shapes: HashMap<Arc<str>, Arc<DecodedImage>>,
}

impl ImageMap {
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::ops::Deref for ImageMap {
    type Target = lode_dom::NodeMap<ImageEntry>;
    fn deref(&self) -> &Self::Target {
        &self.nodes
    }
}

impl std::ops::DerefMut for ImageMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.nodes
    }
}

/// A usable density: finite and positive values clamped to the supported range, else 1.
pub(crate) fn sane_density(d: f32) -> f32 {
    if d.is_finite() && d > 0.0 {
        d.clamp(MIN_DENSITY, MAX_DENSITY)
    } else {
        1.0
    }
}

/// What a replaced box shows (see [`crate::LayoutBox::replaced`]).
#[derive(Clone, Debug)]
pub struct ReplacedContent {
    /// The intrinsic size of a `<canvas>`, or the attribute-derived placeholder size of a
    /// `<video>`.
    pub canvas_size: Option<(u32, u32)>,
    /// The image; `None` for a broken image (nothing paints) or a `<video>` without a decoded
    /// poster.
    pub image: Option<Arc<DecodedImage>>,
    /// A gradient image shown as generated content (`content: linear-gradient(...)`, CSS
    /// Generated Content 3 §2, CSS Images 3 §3); `None` for other replaced content. It has no
    /// intrinsic dimensions or ratio: its natural size is the default object size (300 x 150
    /// CSS px, [`GRADIENT_WIDTH`] x [`GRADIENT_HEIGHT`]).
    pub gradient: Option<Arc<lode_css::Gradient>>,
    /// The mark of a form control that paints itself (see [`ControlMark`]); `None` for an image.
    pub control: Option<ControlMark>,
    /// The density of the image (see [`ImageEntry::density`]); 1 without `srcset`.
    pub density: f32,
    /// Set for an `<svg>` element, which takes its size from this and never from the image: that
    /// may not be there yet.
    pub svg: Option<SvgSize>,
}

/// What an `<svg>` element says of its size. The style can still give it another one.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SvgSize {
    /// The `width` and `height` attributes, when they are lengths.
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// The size of the `viewBox`.
    pub view: Option<(f32, f32)>,
}

impl SvgSize {
    pub(crate) fn of(e: &lode_dom::ElementData, style: &ComputedStyle) -> Self {
        let length = |name| {
            let v = e.attr(name)?.trim();
            let (number, unit) = v.split_at(
                v.find(|c: char| c.is_ascii_alphabetic() || c == '%')
                    .unwrap_or(v.len()),
            );
            let n: f32 = number.trim_end().parse().ok()?;
            let px = match unit {
                "" => 1.0,
                u if u.eq_ignore_ascii_case("px") => 1.0,
                u if u.eq_ignore_ascii_case("em") => style.font_size,
                _ => return None,
            };
            (n.is_finite() && n >= 0.0).then(|| finite(n * px))
        };
        SvgSize {
            width: length("width"),
            height: length("height"),
            view: svg_view_box(e),
        }
    }

    /// The size of an SVG image of `density`.
    fn of_image(natural: lode_image::NaturalSize, density: f32) -> Self {
        let n = natural.scaled(1.0 / density);
        SvgSize {
            width: n.width,
            height: n.height,
            view: n.ratio.filter(|_| !n.stretches).map(|r| (r, 1.0)),
        }
    }

    fn ratio(&self) -> Option<f32> {
        let (w, h) = match (self.width, self.height) {
            (Some(w), Some(h)) => (w, h),
            _ => self.view?,
        };
        (w > 0.0 && h > 0.0).then(|| w / h)
    }

    /// The size, and whether it is only a ratio.
    fn natural(&self) -> ((f32, f32), bool) {
        let ratio = self.ratio();
        let size = match (self.width, self.height, ratio) {
            (Some(w), None, Some(r)) => (w, w / r),
            (None, Some(h), Some(r)) => (h * r, h),
            (None, None, Some(r)) => return ((FRAME_WIDTH, finite(FRAME_WIDTH / r)), true),
            (w, h, _) => (w.unwrap_or(FRAME_WIDTH), h.unwrap_or(FRAME_HEIGHT)),
        };
        (size, false)
    }
}

/// The size of the `viewBox` of an `<svg>` element, if it is valid and has an area.
fn svg_view_box(e: &lode_dom::ElementData) -> Option<(f32, f32)> {
    // The parser spells the attribute `viewBox`; `setAttribute` on an HTML-made element may not.
    let v = e.attr("viewBox").or_else(|| e.attr("viewbox"))?;
    let mut n = v
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<f32>().ok().filter(|v| v.is_finite()));
    let (_, _, w, h) = (n.next()??, n.next()??, n.next()??, n.next()??);
    (n.next().is_none() && w > 0.0 && h > 0.0).then_some((w, h))
}

/// What a form control paints that has no content to lay out: the box of a checkbox or radio
/// button (a replaced box sized by the UA stylesheet, 13 x 13 px) and the arrow of a `select`
/// (HTML §15.5). The state comes from the attributes; `disabled` greys the mark.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ControlMark {
    Checkbox {
        checked: bool,
        disabled: bool,
    },
    Radio {
        checked: bool,
        disabled: bool,
    },
    /// The drop-down arrow at the end side of a `select` box. `labels` stands for the texts of
    /// its options, which decide its width without being in the box tree.
    SelectArrow {
        disabled: bool,
        labels: u64,
    },
    /// A `fieldset` whose first child box is its rendered legend, over the top border.
    Fieldset,
    /// A `progress` bar: the fill in thousandths of the track, `None` when indeterminate (a
    /// static partial bar, no animation).
    Progress {
        permille: Option<u16>,
    },
    /// A `meter` gauge: the fill in thousandths and the region that picks its colour.
    Meter {
        permille: u16,
        region: lode_dom::forms::MeterRegion,
    },
    /// A `range` slider: the thumb position in thousandths of the track.
    Range {
        permille: u16,
        disabled: bool,
    },
    /// The sign at the end of a date or time input: a calendar or a clock.
    Picker {
        clock: bool,
    },
    /// The swatch of an `input type=color` (the sanitized value's red, green and blue).
    Color {
        rgb: [u8; 3],
        disabled: bool,
    },
    /// An `<iframe>` (HTML §4.8.5): a replaced box with the natural size 300 x 150 px and no
    /// natural ratio. It paints nothing itself: the embedder paints the nested document into
    /// its content box (see `lode_paint::FrameMap`).
    Frame,
}

/// The natural size of an `<iframe>` (HTML §15.4.1: 300 x 150 CSS px).
pub const FRAME_WIDTH: f32 = 300.0;
pub const FRAME_HEIGHT: f32 = 150.0;

/// The default object size of a gradient image with no intrinsic dimensions or ratio (CSS
/// Images 3 §4.3.2, CSS 2.2 §10.3.2 and §10.6.2): 300 x 150 CSS px.
pub const GRADIENT_WIDTH: f32 = 300.0;
pub const GRADIENT_HEIGHT: f32 = 150.0;

/// The natural size of a replaced box in CSS px, and whether it also gives a natural ratio (an
/// image does; an `<iframe>` has a natural size but no ratio, so a lone `width` does not change
/// its height).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Natural {
    pub size: (f32, f32),
    pub has_ratio: bool,
    /// There is a ratio but no natural size (an `<svg>` with only a `viewBox`): with an `auto`
    /// width and height the box is as wide as a block would be (CSS 2.2 §10.3.2).
    pub fills: bool,
}

impl PartialEq for ReplacedContent {
    /// Images compare by identity: they are immutable and shared. Gradients compare by
    /// identity or value.
    fn eq(&self, other: &Self) -> bool {
        self.canvas_size == other.canvas_size
            && self.control == other.control
            && self.density == other.density
            && self.svg == other.svg
            && match (&self.image, &other.image) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b) || (self.canvas_size.is_some() && a == b),
                (None, None) => true,
                _ => false,
            }
            && match (&self.gradient, &other.gradient) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
                (None, None) => true,
                _ => false,
            }
    }
}

impl ReplacedContent {
    /// The natural size in CSS px, if the image loaded: the pixel size divided by the density;
    /// 300 x 150 for a frame.
    ///
    /// With a computed `object-view-box` (CSS Images 5 §5.1) a loaded image's natural size is
    /// the view box's width and height instead (resolved against the natural size), and its
    /// natural ratio is the view box's ratio (none when the view box has no area). Canvas,
    /// frames, form controls and `<video>` (whose size and poster are independent) are not
    /// affected: the property applies to content images.
    ///
    /// With size containment it is the `contain-intrinsic-size`, or nothing (CSS Containment 2
    /// §3.3.1), and there is no natural ratio.
    pub(crate) fn natural(&self, style: &ComputedStyle) -> Option<Natural> {
        // Replaced elements are atomic: `display: inline` does not keep containment off.
        let (inline, both) = style.has_size_containment();
        let contained = (inline, both);
        let natural = self.own_natural(style);
        if !contained.0 || self.control.is_some_and(|c| c != ControlMark::Frame) {
            return natural;
        }
        let own = natural.map_or(0.0, |n| n.size.1);
        let set = |v: lode_css::ContainIntrinsic| non_negative(v.length.unwrap_or(0.0));
        let height = if contained.1 {
            set(style.contain_intrinsic_height)
        } else {
            own
        };
        Some(Natural {
            size: (set(style.contain_intrinsic_width), height),
            has_ratio: false,
            fills: false,
        })
    }

    fn own_natural(&self, style: &ComputedStyle) -> Option<Natural> {
        // `zoom` multiplies the natural size of replaced elements (CSS Viewport 1 §4).
        let z = if style.effective_zoom.is_finite() && style.effective_zoom >= 0.0 {
            style.effective_zoom
        } else {
            1.0
        };
        let scaled = |v: f32| non_negative(finite(v * z));
        let d = sane_density(self.density);
        if let Some((w, h)) = self.canvas_size {
            return Some(Natural {
                size: (scaled(w as f32), scaled(h as f32)),
                has_ratio: w > 0 && h > 0,
                fills: false,
            });
        }
        // An SVG image without a viewBox rectangle on it is sized like an `<svg>`.
        let drawing = self
            .image
            .as_ref()
            .filter(|i| i.is_drawing() && style.object_view_box.is_none())
            .map(|i| SvgSize::of_image(i.natural_size(), d));
        if let Some(svg) = self.svg.or(drawing) {
            let ((w, h), fills) = svg.natural();
            return Some(Natural {
                size: (scaled(w), scaled(h)),
                has_ratio: svg.ratio().is_some(),
                fills,
            });
        }
        if self.control == Some(ControlMark::Frame) {
            return Some(Natural {
                size: (scaled(FRAME_WIDTH), scaled(FRAME_HEIGHT)),
                has_ratio: false,
                fills: false,
            });
        }
        // A gradient has no intrinsic dimensions or ratio: its natural size is the default
        // object size (CSS Images 3 §4.3.2), scaled by `zoom` like any replaced natural size.
        if self.gradient.is_some() {
            return Some(Natural {
                size: (scaled(GRADIENT_WIDTH), scaled(GRADIENT_HEIGHT)),
                has_ratio: false,
                fills: false,
            });
        }
        self.image.as_ref().map(|i| {
            let (w, h) = (scaled(i.width() as f32 / d), scaled(i.height() as f32 / d));
            match &*style.object_view_box {
                Some(view) => {
                    let (_, _, vw, vh) = view.view_rect((w, h));
                    Natural {
                        size: (vw, vh),
                        has_ratio: vw > 0.0 && vh > 0.0,
                        fills: false,
                    }
                }
                None => Natural {
                    size: (w, h),
                    has_ratio: true,
                    fills: false,
                },
            }
        })
    }
}

/// The ratio (width / height) used for sizing: `aspect-ratio` if set, else the natural one. With
/// `auto` beside a ratio the natural one goes first.
pub(crate) fn ratio_of(style: &ComputedStyle, natural: Option<Natural>) -> Option<f32> {
    let ok = |r: &f32| r.is_finite() && *r > 0.0;
    let own = natural
        .filter(|n| n.has_ratio && n.size.1 > 0.0)
        .map(|n| n.size.0 / n.size.1)
        .filter(ok);
    let set = style.aspect_ratio.filter(ok);
    if style.aspect_ratio_auto {
        own.or(set)
    } else {
        set.or(own)
    }
}

/// The used content-box size `(width, height)` of a replaced element (see the module docs).
/// `cbw`/`cbh` are the containing block's width and height for percentages (`None`: unknown, the
/// percentage is `auto`).
pub(crate) fn used_size(
    style: &ComputedStyle,
    nat: Option<Natural>,
    cbw: Option<f32>,
    cbh: Option<f32>,
) -> (f32, f32) {
    used_size_with(style, nat, cbw, cbh, None, None, None)
}

/// [`used_size`] for an absolutely positioned box: `wbase` and `vbase` are the margin-box
/// areas a `stretch` keyword fills in each axis (the containing block's padding box minus the
/// insets or the distance from the static position, CSS Sizing 4 §4.2).
pub(crate) fn used_size_placed(
    style: &ComputedStyle,
    nat: Option<Natural>,
    cbw: Option<f32>,
    cbh: Option<f32>,
    room: Option<f32>,
    wbase: f32,
    vbase: f32,
) -> (f32, f32) {
    used_size_with(style, nat, cbw, cbh, room, Some(wbase), Some(vbase))
}

/// The vertical margins, with `auto` as 0; percentages resolve against the containing block's
/// inline size (CSS 2.1 §8.3).
fn vertical_margins(style: &ComputedStyle, cbw: f32) -> f32 {
    [&style.margin.top, &style.margin.bottom]
        .into_iter()
        .filter_map(|m| crate::block::resolve_margin(m, cbw))
        .sum()
}

fn used_size_with(
    style: &ComputedStyle,
    nat: Option<Natural>,
    cbw: Option<f32>,
    cbh: Option<f32>,
    room: Option<f32>,
    wbase: Option<f32>,
    vbase: Option<f32>,
) -> (f32, f32) {
    let natural = nat.map(|n| n.size);
    let pct_base = cbw.unwrap_or(0.0);
    let hedges = horizontal_edges(style, pct_base);
    let vedges = crate::aspect::vertical_edges(style, pct_base);
    let k = &style.size_keywords;
    let hm = margins(style, pct_base);
    let vm = vertical_margins(style, pct_base);
    // `stretch` / `stretch(L)`: the containing block's width (or the argument) minus the
    // margins and box edges (CSS Box Sizing 4 §4.2).
    let stretch = |kw: &SizeKeyword| {
        let base = match *kw {
            SizeKeyword::Stretch => wbase.or(cbw)?,
            SizeKeyword::StretchLp(ref l) => {
                content_size(&crate::block::lp_to_lpa(l), cbw, 0.0, BoxSizing::ContentBox)?
            }
            _ => return None,
        };
        Some(non_negative(finite(base - hm - hedges)))
    };
    // The same on the block axis: `stretch` fills the stretch-fit area and `stretch(L)` its
    // argument, both less the vertical margins and box edges.
    let stretch_h = |kw: &SizeKeyword| {
        let base = match *kw {
            SizeKeyword::Stretch => vbase.or(cbh)?,
            SizeKeyword::StretchLp(ref l) => {
                content_size(&crate::block::lp_to_lpa(l), cbh, 0.0, BoxSizing::ContentBox)?
            }
            _ => return None,
        };
        Some(non_negative(finite(base - vm - vedges)))
    };
    let w_spec =
        stretch(&k.width).or_else(|| content_size(&style.width, cbw, hedges, style.box_sizing));
    let h_spec =
        stretch_h(&k.height).or_else(|| content_size(&style.height, cbh, vedges, style.box_sizing));
    let wl = size_limits(
        style,
        style.min_width.clone(),
        style.max_width.clone(),
        cbw,
        hedges,
    );
    let wl = (
        stretch(&k.min_width).unwrap_or(wl.0),
        stretch(&k.max_width).unwrap_or(wl.1),
    );
    let hl = size_limits(
        style,
        style.min_height.clone(),
        style.max_height.clone(),
        cbh,
        vedges,
    );
    let hl = (
        stretch_h(&k.min_height).unwrap_or(hl.0),
        stretch_h(&k.max_height).unwrap_or(hl.1),
    );
    let clamp = |v: f32, (lo, hi): (f32, f32)| non_negative(finite(v.min(hi).max(lo)));
    let ratio = ratio_of(style, nat);
    let (w, h) = match (w_spec, h_spec) {
        (Some(w), Some(h)) => (clamp(w, wl), clamp(h, hl)),
        (Some(w), None) => {
            let w = clamp(w, wl);
            let h = match ratio {
                Some(r) => w / r,
                None => natural.map_or(0.0, |n| n.1),
            };
            (w, clamp(h, hl))
        }
        (None, Some(h)) => {
            let h = clamp(h, hl);
            let w = match ratio {
                Some(r) => h * r,
                None => natural.map_or(0.0, |n| n.0),
            };
            (clamp(w, wl), h)
        }
        (None, None) => match natural {
            Some((nw, nh)) if nat.is_some_and(|n| n.fills) => {
                let r = ratio.unwrap_or(nw / nh);
                let own = || cbw.map(|cbw| non_negative(cbw - hedges - margins(style, cbw)));
                let mut w = room.or_else(own).unwrap_or(nw);
                // Without room it is as wide as its least height makes it.
                if w <= 0.0 {
                    w = hl.0 * r;
                }
                constrain(w, finite(w / r), wl, hl)
            }
            Some((nw, nh)) => {
                // An explicit `aspect-ratio` replaces the natural proportions: the natural width
                // stays and the height follows from the ratio.
                let nh = match ratio {
                    Some(r) if style.aspect_ratio.is_some() => nw / r,
                    _ => nh,
                };
                if ratio.is_none() {
                    (clamp(nw, wl), clamp(nh, hl))
                } else {
                    constrain(nw, nh, wl, hl)
                }
            }
            None => (clamp(0.0, wl), clamp(0.0, hl)),
        },
    };
    (non_negative(finite(w)), non_negative(finite(h)))
}

/// The horizontal margins, with `auto` as 0.
fn margins(style: &ComputedStyle, cbw: f32) -> f32 {
    [&style.margin.left, &style.margin.right]
        .into_iter()
        .filter_map(|m| crate::block::resolve_margin(m, cbw))
        .sum()
}

/// CSS 2.2 §10.4: the constraint violation table for a replaced element whose width and height
/// are both `auto` with the proportions `w : h`. `wl`/`hl` are (min, max).
fn constrain(w: f32, h: f32, wl: (f32, f32), hl: (f32, f32)) -> (f32, f32) {
    let (min_w, max_w) = wl;
    let (min_h, max_h) = hl;
    // The maximum applies first and the minimum wins, as everywhere else: a conflicting pair
    // (min above max) is read as max = min.
    let max_w = max_w.max(min_w).min(MAX_COORD);
    let max_h = max_h.max(min_h).min(MAX_COORD);
    if w <= 0.0 || h <= 0.0 {
        let c = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
        return (c(w, min_w, max_w), c(h, min_h, max_h));
    }
    let (w, h) = (f64::from(w), f64::from(h));
    let (min_w, max_w, min_h, max_h) = (
        f64::from(min_w),
        f64::from(max_w),
        f64::from(min_h),
        f64::from(max_h),
    );
    let out = if w > max_w && h > max_h {
        if max_w / w <= max_h / h {
            (max_w, min_h.max(max_w * h / w))
        } else {
            (min_w.max(max_h * w / h), max_h)
        }
    } else if w < min_w && h < min_h {
        if min_w / w <= min_h / h {
            (min_w, max_h.min(min_w * h / w))
        } else {
            (max_w.min(min_h * w / h), min_h)
        }
    } else if w < min_w && h > max_h {
        (min_w, max_h)
    } else if w > max_w && h < min_h {
        (max_w, min_h)
    } else if w > max_w {
        (max_w, min_h.max(max_w * h / w))
    } else if w < min_w {
        (min_w, max_h.min(min_w * h / w))
    } else if h > max_h {
        (min_w.max(max_h * w / h), max_h)
    } else if h < min_h {
        (max_w.min(min_h * w / h), min_h)
    } else {
        (w, h)
    };
    (out.0 as f32, out.1 as f32)
}

/// The content height of a replaced element laid out at the content width `width` that something
/// else decided (a flex item, an absolutely positioned box): the ratio applied to `width`, or
/// the used height of [`used_size`] when there is no ratio or the height is specified.
pub(crate) fn height_for_width(
    style: &ComputedStyle,
    natural: Option<Natural>,
    width: f32,
    cbw: Option<f32>,
    cbh: Option<f32>,
) -> f32 {
    let (_, used_h) = used_size(style, natural, cbw, cbh);
    let k = &style.size_keywords;
    let pct_base = cbw.unwrap_or(0.0);
    let vedges = crate::aspect::vertical_edges(style, pct_base);
    let vm = vertical_margins(style, pct_base);
    let stretch_h = |kw: &SizeKeyword| {
        let base = match *kw {
            SizeKeyword::Stretch => cbh?,
            SizeKeyword::StretchLp(ref l) => {
                content_size(&crate::block::lp_to_lpa(l), cbh, 0.0, BoxSizing::ContentBox)?
            }
            _ => return None,
        };
        Some(non_negative(finite(base - vm - vedges)))
    };
    // A `stretch` height is a given height, as is the argument of `stretch()`.
    let h_given = stretch_h(&k.height).is_some()
        || (!matches!(style.height, lode_css::LengthPercentageAuto::Auto)
            && content_size(&style.height, cbh, 0.0, style.box_sizing).is_some());
    match ratio_of(style, natural) {
        Some(r) if !h_given => {
            let hl = size_limits(
                style,
                style.min_height.clone(),
                style.max_height.clone(),
                cbh,
                vedges,
            );
            let hl = (
                stretch_h(&k.min_height).unwrap_or(hl.0),
                stretch_h(&k.max_height).unwrap_or(hl.1),
            );
            non_negative(finite((width / r).min(hl.1).max(hl.0)))
        }
        _ => used_h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_leaves_a_satisfied_size_alone() {
        assert_eq!(
            constrain(100.0, 50.0, (0.0, 1e9), (0.0, 1e9)),
            (100.0, 50.0)
        );
    }

    #[test]
    fn table_scales_down_to_max_width_keeping_proportions() {
        let (w, h) = constrain(400.0, 200.0, (0.0, 100.0), (0.0, 1e9));
        assert_eq!((w, h), (100.0, 50.0));
    }

    #[test]
    fn table_both_over_picks_the_tighter_axis() {
        // 400x200 with max 200x50: height is the tighter limit.
        let (w, h) = constrain(400.0, 200.0, (0.0, 200.0), (0.0, 50.0));
        assert_eq!((w, h), (100.0, 50.0));
    }

    #[test]
    fn table_min_width_scales_up() {
        let (w, h) = constrain(10.0, 20.0, (40.0, 1e9), (0.0, 1e9));
        assert_eq!((w, h), (40.0, 80.0));
    }

    #[test]
    fn table_mixed_violation_uses_the_limits() {
        assert_eq!(
            constrain(400.0, 10.0, (0.0, 100.0), (50.0, 1e9)),
            (100.0, 50.0)
        );
        assert_eq!(
            constrain(10.0, 400.0, (50.0, 1e9), (0.0, 100.0)),
            (50.0, 100.0)
        );
    }

    #[test]
    fn table_never_panics_on_conflicting_limits() {
        for w in [0.0, 1.0, 1e6] {
            for h in [0.0, 1.0, 1e6] {
                let (a, b) = constrain(w, h, (50.0, 10.0), (50.0, 10.0));
                assert!(a.is_finite() && b.is_finite() && a >= 0.0 && b >= 0.0);
            }
        }
    }
}
