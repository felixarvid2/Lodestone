//! `mask-image` groups (CSS Masking 1 §6): the layers of a mask are rasterized one by one,
//! turned into coverage (the alpha, or the luminance times the alpha), combined with
//! `mask-composite` from the bottom layer up, and the result multiplies the masked group.
//!
//! A layer's source is a gradient or a `url()` image; a `none` layer (or one whose image is
//! missing) is a transparent black layer. Painting areas (`mask-clip`) and image placement
//! (`mask-origin`, `-size`, `-position`, `-repeat`) are resolved when the display list is built,
//! with the background code. Memory and time are bounded: a group over [`MAX_MASK_PIXELS`]
//! pixels, or one that would take the frame's mask work past [`MAX_MASK_WORK`], paints nothing
//! (never unmasked content), and a layer paints at most [`MAX_MASK_TILES`] tiles of its image.

use lode_css::MaskComposite;
use tiny_skia::{Pixmap, Transform};

use crate::{ColorStop, CornerRadii, GradientDraw, GradientShape, Rect, Tiling};

/// Largest masked group, in pixels (4096 x 4096): coverage needs 4 bytes per pixel and every
/// layer is rasterized into one scratch surface of the same size.
pub const MAX_MASK_PIXELS: u64 = 1 << 24;

/// Pixel passes (group pixels times mask layers with an image) one frame may spend on masks.
pub const MAX_MASK_WORK: u64 = 1 << 28;

/// Most tiles of one mask layer's image that are painted; beyond it only the first tile paints.
pub const MAX_MASK_TILES: usize = 4096;

/// The gradient image of one mask layer, placed like a background gradient layer.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskGradient {
    /// The painting area (`mask-clip`), rounded by `radii`; `None` is `no-clip`: the whole
    /// group.
    pub rect: Option<Rect>,
    pub radii: CornerRadii,
    /// The first tile and how it repeats.
    pub tile: Rect,
    pub tiling: Tiling,
    pub shape: GradientShape,
    pub repeat: bool,
    pub stops: Vec<ColorStop>,
}

/// The `url()` image of one mask layer, placed like a background image layer (its natural
/// size is the decoded pixel size).
#[derive(Clone, Debug, PartialEq)]
pub struct MaskImage {
    /// The painting area (`mask-clip`), rounded by `radii`; `None` is `no-clip`: the whole
    /// group.
    pub rect: Option<Rect>,
    pub radii: CornerRadii,
    /// The first tile and how it repeats.
    pub tile: Rect,
    pub tiling: Tiling,
    pub image: std::sync::Arc<lode_image::DecodedImage>,
}

/// A `mask-border` nine-slice source: the box's border image area, the slice and width
/// geometry and either a gradient shape or a decoded image.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskBorderLayer {
    pub rect: Rect,
    pub slice: [f32; 4],
    pub widths: [f32; 4],
    pub fill: bool,
    pub repeat: [lode_css::BorderImageRepeat; 2],
    /// `(shape, gradient_repeat, stops)` for a gradient source.
    pub gradient: Option<(GradientShape, bool, Vec<ColorStop>)>,
    /// The decoded image for a `url()` source, and its natural size as the slices count it.
    pub image: Option<(std::sync::Arc<lode_image::DecodedImage>, (f32, f32))>,
}

/// One mask layer, in a [`crate::DisplayItem::PushMask`] top-most first.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskLayer {
    /// `mask-mode: luminance` (else the alpha is used).
    pub luminance: bool,
    /// How the layer combines with the ones below it; ignored for the last layer.
    pub composite: MaskComposite,
    /// The gradient source, if any. A layer has a gradient or an image; neither (or both
    /// `None`) paints as a transparent black layer.
    pub gradient: Option<MaskGradient>,
    /// The `url()` image source, if any.
    pub image: Option<MaskImage>,
    /// A `mask-border` source, if any.
    pub border: Option<MaskBorderLayer>,
}

/// Luminance-to-alpha coefficients (`feColorMatrix` `luminanceToAlpha`).
const LUMA: [f32; 3] = [0.2125, 0.7154, 0.0721];

/// Fills `cov` with the coverage (0 to 1) of `layer`; `scratch` is a transparent pixmap the size
/// of the group that is used (and left dirty). `view` is the group's rectangle in document px.
fn layer_coverage(
    layer: &MaskLayer,
    scratch: &mut Pixmap,
    ts: Transform,
    view: Rect,
    cov: &mut [f32],
) {
    if let Some(b) = &layer.border {
        scratch.fill(tiny_skia::Color::TRANSPARENT);
        let (iw, ih) = match (&b.gradient, &b.image) {
            (Some(_), _) => (b.rect.width, b.rect.height),
            (None, Some((_, natural))) => *natural,
            (None, None) => (0.0, 0.0),
        };
        let geometry = crate::border_image::Geometry {
            area: b.rect,
            image: (iw, ih),
            slice: b.slice,
            widths: b.widths,
            fill: b.fill,
            repeat: b.repeat,
        };
        if let Some((shape, repeat, stops)) = &b.gradient {
            crate::border_image::BorderImageDraw {
                geometry,
                shape: *shape,
                repeat: *repeat,
                stops,
                flat: 1.0,
            }
            .draw(scratch, ts);
        } else if let Some((img, _)) = &b.image {
            crate::border_image::BorderImageImageDraw {
                geometry,
                image: img,
                flat: 1.0,
            }
            .draw(scratch, ts);
        }
    } else {
        match (&layer.gradient, &layer.image) {
            (Some(g), _) => {
                scratch.fill(tiny_skia::Color::TRANSPARENT);
                GradientDraw {
                    rect: g.rect.unwrap_or(view),
                    tile: g.tile,
                    tiling: g.tiling,
                    radii: &g.radii,
                    shape: g.shape,
                    repeat: g.repeat,
                    stops: &g.stops,
                    flat: 1.0,
                    max_tiles: MAX_MASK_TILES,
                    // A mask layer is not a box edge: its edges are anti-aliased as drawn.
                    snap: None,
                }
                .draw(scratch, ts);
            }
            (None, Some(img)) => {
                scratch.fill(tiny_skia::Color::TRANSPARENT);
                crate::background_image::draw(
                    scratch,
                    ts,
                    img.rect.unwrap_or(view),
                    img.tile,
                    img.tiling,
                    &img.image,
                    &img.radii,
                    1.0,
                    None,
                    MAX_MASK_TILES,
                );
            }
            (None, None) => {
                cov.fill(0.0);
                return;
            }
        }
    }
    for (c, px) in cov.iter_mut().zip(scratch.data().chunks_exact(4)) {
        // Premultiplied: the luminance of the premultiplied colour is luminance times alpha.
        *c = if layer.luminance {
            (LUMA[0] * f32::from(px[0]) + LUMA[1] * f32::from(px[1]) + LUMA[2] * f32::from(px[2]))
                / 255.0
        } else {
            f32::from(px[3]) / 255.0
        }
        .clamp(0.0, 1.0);
    }
}

/// `source` combined with the already composed layers `dest` (Compositing 1 §5.1 on the
/// coverage values).
fn combine(op: MaskComposite, source: f32, dest: f32) -> f32 {
    match op {
        MaskComposite::Add => source + dest - source * dest,
        MaskComposite::Subtract => source * (1.0 - dest),
        MaskComposite::Intersect => source * dest,
        MaskComposite::Exclude => source * (1.0 - dest) + dest * (1.0 - source),
    }
}

/// Multiplies every pixel of `pm` by the mask made of `layers`. `ts` maps document px to the
/// pixels of `pm`, `view` is the pixmap's rectangle in document px. A mask that cannot be
/// allocated clears the pixmap (nothing is painted unmasked).
pub(crate) fn apply(pm: &mut Pixmap, layers: &[MaskLayer], ts: Transform, view: Rect) {
    let n = pm.width() as usize * pm.height() as usize;
    let scratch = Pixmap::new(pm.width(), pm.height());
    let (Some(mut scratch), true) = (scratch, !layers.is_empty()) else {
        pm.fill(tiny_skia::Color::TRANSPARENT);
        return;
    };
    let mut acc = vec![0.0f32; n];
    let mut cov = vec![0.0f32; n];
    // The bottom layer first; each layer above combines with what is below it.
    for (i, layer) in layers.iter().enumerate().rev() {
        layer_coverage(layer, &mut scratch, ts, view, &mut cov);
        if i + 1 == layers.len() {
            acc.copy_from_slice(&cov);
        } else {
            for (a, &s) in acc.iter_mut().zip(&cov) {
                *a = combine(layer.composite, s, *a);
            }
        }
    }
    for (px, &m) in pm.data_mut().chunks_exact_mut(4).zip(&acc) {
        let m = (m.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        match m {
            255 => {}
            0 => px.copy_from_slice(&[0; 4]),
            m => {
                for c in px.iter_mut() {
                    *c = ((u32::from(*c) * m + 127) / 255) as u8;
                }
            }
        }
    }
}
