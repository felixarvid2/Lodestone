//! `<image>`: a picture in a drawing. Nothing is fetched here. An SVG file shows only the
//! pictures it carries in itself (`data:` URLs), as in browsers; those of an inline `<svg>` come
//! from the page's image loader.
use std::sync::Arc;

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use lode_image::{DecodedImage, ImageLimits};
use tiny_skia::{self as sk, Pixmap, Transform};

use crate::canvas::Canvas;
use crate::style::Style;
use crate::{DEFAULT_SIZE, MAX_SIDE, N, Scene, Space, attr, fit, length};

/// Gives the picture for the `href` of an `<image>` in an inline `<svg>` (the key of an
/// [`Outside::Picture`](crate::inline::Outside::Picture)).
pub type Pictures<'a> = &'a dyn Fn(&str) -> Option<Arc<DecodedImage>>;

/// The bytes that the pictures of one drawing may take together, once decoded.
pub(crate) const MAX_BYTES: u64 = 64 << 20;

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// The body of a `data:` URL.
fn body(url: &str) -> Option<Vec<u8>> {
    let (scheme, rest) = url.trim().split_at_checked(5)?;
    if !scheme.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (media, data) = rest.split_once(',')?;
    let data = data.split('#').next()?.as_bytes();
    let mut bytes = Vec::with_capacity(data.len());
    let mut i = 0;
    while let Some(&b) = data.get(i) {
        let hex = |k: usize| char::from(*data.get(i + k)?).to_digit(16);
        i += match (b, hex(1), hex(2)) {
            (b'%', Some(a), Some(b)) => {
                bytes.push((a * 16 + b) as u8);
                3
            }
            _ => {
                bytes.push(b);
                1
            }
        };
    }
    let marker = media.rsplit(';').next()?.trim();
    if media.contains(';') && marker.eq_ignore_ascii_case("base64") {
        bytes.retain(|b| !b.is_ascii_whitespace());
        return BASE64.decode(bytes).ok();
    }
    Some(bytes)
}

/// `image` with every `by` pixels made one, their average, so that a picture shown much smaller
/// keeps its thin lines.
fn reduced(image: &DecodedImage, by: (usize, usize)) -> Option<Pixmap> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let (nw, nh) = (w.div_ceil(by.0), h.div_ceil(by.1));
    let mut out = Pixmap::new(nw as u32, nh as u32)?;
    let source = image.rgba();
    for (y, row) in out.data_mut().chunks_exact_mut(nw * 4).enumerate() {
        let rows = y * by.1..((y + 1) * by.1).min(h);
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            let columns = x * by.0..((x + 1) * by.0).min(w);
            let mut sum = [0u64; 4];
            for sy in rows.clone() {
                let line = &source[(sy * w + columns.start) * 4..(sy * w + columns.end) * 4];
                for p in line.chunks_exact(4) {
                    for (sum, &v) in sum.iter_mut().zip(p) {
                        *sum += u64::from(v);
                    }
                }
            }
            let n = (rows.len() * columns.len()) as u64;
            for (v, sum) in pixel.iter_mut().zip(sum) {
                *v = ((sum + n / 2) / n) as u8;
            }
        }
    }
    Some(out)
}

impl<'a> Scene<'a> {
    fn picture(&mut self, link: &'a str) -> Option<Arc<DecodedImage>> {
        if let Some(known) = self.pictures.get(link) {
            return known.clone();
        }
        let given = self.given.and_then(|given| given(link));
        let picture = given.or_else(|| {
            let limits = ImageLimits {
                max_alloc: self.limits.max_alloc.min(self.picture_bytes),
                max_pixels: self.limits.max_pixels.min(self.picture_bytes / 4),
                ..self.limits
            };
            let image = lode_image::decode(&body(link)?, &limits).ok()?;
            self.picture_bytes = self.picture_bytes.checked_sub(image.byte_len())?;
            Some(Arc::new(image))
        });
        self.pictures.insert(link, picture.clone());
        picture
    }

    /// Draws the `<image>` element `n`. One without a picture shows nothing. `None` when the
    /// drawing has had its share of work. Out of line, as elements nest.
    #[inline(never)]
    pub(crate) fn image(
        &mut self,
        pix: &mut Canvas,
        n: N<'a>,
        s: &Style<'a>,
        sp: Space,
    ) -> Option<()> {
        let fade = std::mem::replace(&mut self.fade, 1.);
        let link = n
            .attribute("href")
            .or_else(|| n.attribute(("http://www.w3.org/1999/xlink", "href")));
        let Some(mut picture) = link.and_then(|link| self.picture(link)) else {
            return Some(());
        };
        let natural = picture.natural_size();
        let side = |k, base| n.attribute(k).and_then(|v| length(v, base));
        let (width, height) = (side("width", sp.size.0), side("height", sp.size.1));
        let (w, h) = natural.concrete(width, height, DEFAULT_SIZE);
        let own = natural.concrete(None, None, (w, h));
        if !(w > 0. && h > 0. && own.0 > 0. && own.1 > 0.) {
            return Some(());
        }
        let (x, y) = (attr(n, "x", sp.size.0), attr(n, "y", sp.size.1));
        let ((sx, sy), (dx, dy)) = fit(n, (w, h), own);
        let (dw, dh) = (own.0 * sx, own.1 * sy);
        // The pixels of the target that a unit is, in both directions of the picture.
        let device = (dw * sp.t.sx.hypot(sp.t.ky), dh * sp.t.sy.hypot(sp.t.kx));
        let shown = sk::Rect::from_ltrb(
            x + dx.max(0.),
            y + dy.max(0.),
            x + (dx + dw).min(w),
            y + (dy + dh).min(h),
        );
        let Some(shown) = shown else {
            return Some(());
        };
        let path = sk::PathBuilder::from_rect(shown);
        self.work(&path, sp, (pix.width(), pix.height()))?;
        let most = MAX_SIDE as f32;
        if let Some(drawn) = picture.drawn_at((dw, dh), (device.0.min(most), device.1.min(most))) {
            picture = drawn;
        }
        let (pw, ph) = (picture.width(), picture.height());
        let by = |pixels: u32, shown: f32| ((pixels as f32 / shown.max(1.)) as usize).max(1);
        let by = (by(pw, device.0), by(ph, device.1));
        let small = if by == (1, 1) {
            None
        } else {
            self.work = self.work.checked_sub(u64::from(pw) * u64::from(ph))?;
            reduced(&picture, by)
        };
        let source = match &small {
            Some(small) => small.as_ref(),
            None => sk::PixmapRef::from_bytes(picture.rgba(), pw, ph)?,
        };
        // A last row or column of a reduced picture stands for less than a whole one.
        let cell = (dw * by.0 as f32 / pw as f32, dh * by.1 as f32 / ph as f32);
        let quality = match s.get("image-rendering") {
            "pixelated" | "crisp-edges" | "optimizeSpeed" => sk::FilterQuality::Nearest,
            _ => sk::FilterQuality::Bilinear,
        };
        let t = Transform::from_translate(x + dx, y + dy).pre_scale(cell.0, cell.1);
        let paint = sk::Paint {
            shader: sk::Pattern::new(source, sk::SpreadMode::Pad, quality, fade, t),
            ..Default::default()
        };
        pix.fill_path(&path, &paint, sk::FillRule::Winding, sp.t);
        Some(())
    }
}
