//! Images that are drawings (SVG): they have a natural size that can lack a side or both, and are
//! rasterized again for each size they are shown at.

use std::sync::{Arc, Mutex, PoisonError};

use crate::DecodedImage;

/// What draws the image at any size.
pub trait Drawing: Send + Sync {
    /// The image in a viewport of `size` CSS px, as `pixels`. `None` when it cannot be drawn in
    /// the `work` that is left, which what it took is subtracted from.
    fn draw(&self, size: (f32, f32), pixels: (u32, u32), work: &mut u64) -> Option<DecodedImage>;

    /// The file it is drawn from.
    fn source(&self) -> Option<&Arc<[u8]>> {
        None
    }
}

/// The natural size of an image in CSS px (CSS Images 3 §4.1). A raster image has all three.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct NaturalSize {
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// Width over height, positive and finite.
    pub ratio: Option<f32>,
    /// The content fills any box (`preserveAspectRatio="none"`): as in browsers the box of an
    /// `<img>` does not keep the ratio then, a background does.
    pub stretches: bool,
}

impl NaturalSize {
    /// The size and proportions of a `width` x `height` image.
    pub fn of(width: f32, height: f32) -> Self {
        NaturalSize {
            width: Some(width),
            height: Some(height),
            ratio: Some(width / height).filter(|r| r.is_finite() && *r > 0.0),
            stretches: false,
        }
    }

    /// The natural size with its lengths multiplied by `k`.
    pub fn scaled(self, k: f32) -> Self {
        NaturalSize {
            width: self.width.map(|w| w * k),
            height: self.height.map(|h| h * k),
            ratio: self.ratio,
            stretches: self.stretches,
        }
    }

    /// The largest size with the ratio that fits in `area`; `area` without one.
    pub fn contain(&self, area: (f32, f32)) -> (f32, f32) {
        match self.ratio {
            Some(r) if area.0 > area.1 * r => (area.1 * r, area.1),
            Some(r) => (area.0, area.0 / r),
            None => area,
        }
    }

    /// The smallest size with the ratio that covers `area`; `area` without one.
    pub fn cover(&self, area: (f32, f32)) -> (f32, f32) {
        match self.ratio {
            Some(r) if area.0 > area.1 * r => (area.0, area.0 / r),
            Some(r) => (area.1 * r, area.1),
            None => area,
        }
    }

    /// The concrete size for a specified width and height that can be missing, in an area of
    /// `default` (the default sizing algorithm, CSS Images 3 §4.3).
    pub fn concrete(
        &self,
        width: Option<f32>,
        height: Option<f32>,
        default: (f32, f32),
    ) -> (f32, f32) {
        match (width, height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => {
                let h = self.ratio.map(|r| w / r).or(self.height);
                (w, h.unwrap_or(default.1))
            }
            (None, Some(h)) => {
                let w = self.ratio.map(|r| h * r).or(self.width);
                (w.unwrap_or(default.0), h)
            }
            (None, None) => match (self.width, self.height) {
                (None, None) => self.contain(default),
                (w, h) => self.concrete(w, h, default),
            },
        }
    }
}

/// Most pixels and the longest side of one raster.
const MAX_PIXELS: f32 = (4 * 1024 * 1024) as f32;
const MAX_SIDE: f32 = 4096.0;
/// Rasters of one image that are kept, and the bytes they may take together (one is always kept).
const MAX_KEPT: usize = 8;
const MAX_KEPT_BYTES: usize = 16 << 20;
/// A raster of more pixels than this is also used for a somewhat smaller size: an animated
/// transform does not draw a large image again in every frame.
const LARGE: u64 = 512 * 512;
/// What drawing one image can take: at a time, and in all the time it is there. After that the
/// rasters there are get scaled.
const WORK_PER_DRAW: u64 = 64 << 20;
const WORK: u64 = 1 << 31;

struct Kept {
    size: (f32, f32),
    image: Arc<DecodedImage>,
}

struct Rasters {
    /// The one used last is at the end.
    kept: Vec<Kept>,
    work: u64,
}

/// A drawing, its natural size and its rasters.
pub(crate) struct Vector {
    pub(crate) natural: NaturalSize,
    drawing: Arc<dyn Drawing>,
    rasters: Mutex<Rasters>,
}

impl Vector {
    pub(crate) fn new(drawing: Arc<dyn Drawing>, natural: NaturalSize) -> Self {
        Vector {
            natural,
            drawing,
            rasters: Mutex::new(Rasters {
                kept: Vec::new(),
                work: WORK,
            }),
        }
    }

    pub(crate) fn source(&self) -> Option<&Arc<[u8]>> {
        self.drawing.source()
    }

    /// See [`DecodedImage::drawn_at`].
    pub(crate) fn at(&self, size: (f32, f32), pixels: (f32, f32)) -> Option<Arc<DecodedImage>> {
        let ok = |(w, h): (f32, f32)| w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite();
        if !ok(size) || !ok(pixels) {
            return None;
        }
        let k = (MAX_SIDE / pixels.0.max(pixels.1))
            .min((MAX_PIXELS / pixels.0 / pixels.1).sqrt())
            .min(1.0);
        // A whole number of pixels up to float noise stays that number.
        let px = |v: f32| ((v * k - 0.01).ceil()).clamp(1.0, MAX_SIDE) as u32;
        let (w, h) = (px(pixels.0), px(pixels.1));
        let same = |a: f32, b: f32| (a - b).abs() <= 1e-3 * a.max(b);
        let mut r = self.rasters.lock().unwrap_or_else(PoisonError::into_inner);
        let fits = |e: &Kept| {
            let (ew, eh) = (e.image.width(), e.image.height());
            same(e.size.0, size.0)
                && same(e.size.1, size.1)
                && ((ew, eh) == (w, h)
                    || (u64::from(ew) * u64::from(eh) > LARGE
                        && (w..=w + w / 2).contains(&ew)
                        && (h..=h + h / 2).contains(&eh)))
        };
        if let Some(i) = r.kept.iter().rposition(fits) {
            let e = r.kept.remove(i);
            let image = Arc::clone(&e.image);
            r.kept.push(e);
            return Some(image);
        }
        let mut work = r.work.min(WORK_PER_DRAW);
        let before = work;
        let drawn = self.drawing.draw(size, (w, h), &mut work);
        r.work -= before - work;
        let Some(image) = drawn else {
            return r.kept.last().map(|e| Arc::clone(&e.image));
        };
        let image = Arc::new(image);
        r.kept.push(Kept {
            size,
            image: Arc::clone(&image),
        });
        let bytes = |r: &Rasters| r.kept.iter().map(|e| e.image.rgba().len()).sum::<usize>();
        while r.kept.len() > MAX_KEPT || (r.kept.len() > 1 && bytes(&r) > MAX_KEPT_BYTES) {
            r.kept.remove(0);
        }
        Some(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Counts its rasters, which take one unit of work per pixel.
    struct Counting(AtomicU32);
    impl Drawing for Counting {
        fn draw(&self, _: (f32, f32), (w, h): (u32, u32), work: &mut u64) -> Option<DecodedImage> {
            self.0.fetch_add(1, Ordering::Relaxed);
            *work = work.checked_sub(u64::from(w) * u64::from(h))?;
            DecodedImage::from_premultiplied(w, h, vec![0; (w * h * 4) as usize])
        }
    }

    fn vector() -> (Arc<Counting>, Vector) {
        let d = Arc::new(Counting(AtomicU32::new(0)));
        let v = Vector::new(d.clone(), NaturalSize::of(10.0, 10.0));
        (d, v)
    }

    #[test]
    fn a_raster_is_kept_for_its_size() {
        let (d, v) = vector();
        let size = |i: Option<Arc<DecodedImage>>| i.map(|i| (i.width(), i.height()));
        assert_eq!(size(v.at((10.0, 10.0), (10.0, 10.0))), Some((10, 10)));
        assert_eq!(size(v.at((10.0, 10.0), (10.001, 9.2))), Some((10, 10)));
        assert_eq!(d.0.load(Ordering::Relaxed), 1);
        assert_eq!(size(v.at((10.0, 10.0), (20.0, 20.0))), Some((20, 20)));
        // The same pixels of a viewport of another size are another picture.
        assert_eq!(size(v.at((20.0, 20.0), (20.0, 20.0))), Some((20, 20)));
        assert_eq!(d.0.load(Ordering::Relaxed), 3);
        for bad in [
            (0.0, 1.0),
            (f32::NAN, 1.0),
            (1.0, f32::INFINITY),
            (-1.0, 1.0),
        ] {
            assert_eq!(size(v.at(bad, (1.0, 1.0))), None);
            assert_eq!(size(v.at((1.0, 1.0), bad)), None);
        }
    }

    #[test]
    fn the_rasters_are_bounded() {
        let (d, v) = vector();
        let one = (1.0, 1.0);
        let big = v.at((4.0, 1.0), (40000.0, 10000.0)).unwrap();
        assert_eq!((big.width(), big.height()), (4096, 1024));
        // A large one serves the sizes just below it, and goes when there is no room for it.
        assert!(Arc::ptr_eq(
            &big,
            &v.at((4.0, 1.0), (3000.0, 750.0)).unwrap()
        ));
        v.at(one, (1024.0, 1024.0)).unwrap();
        assert_eq!(v.rasters.lock().unwrap().kept.len(), 1);
        for i in 1..=20 {
            v.at(one, (i as f32, 1.0)).unwrap();
        }
        assert_eq!(v.rasters.lock().unwrap().kept.len(), MAX_KEPT);
        // Work that is used up leaves what there is.
        v.rasters.lock().unwrap().work = 100;
        let before = d.0.load(Ordering::Relaxed);
        let last = v.at(one, (50.0, 50.0)).unwrap();
        assert_eq!((last.width(), last.height()), (20, 1));
        assert_eq!(d.0.load(Ordering::Relaxed), before + 1);
    }

    #[test]
    fn a_missing_side_comes_from_the_ratio_or_the_area() {
        let n = |width, height, ratio| NaturalSize {
            width,
            height,
            ratio,
            stretches: false,
        };
        let area = (100.0, 40.0);
        let ratio = n(None, None, Some(1.0));
        assert_eq!(ratio.concrete(None, None, area), (40.0, 40.0));
        assert_eq!(ratio.concrete(Some(60.0), None, area), (60.0, 60.0));
        assert_eq!(ratio.cover(area), (100.0, 100.0));
        let wide = n(Some(20.0), None, None);
        assert_eq!(wide.concrete(None, None, area), (20.0, 40.0));
        assert_eq!(wide.concrete(None, Some(9.0), area), (20.0, 9.0));
        assert_eq!((wide.contain(area), wide.cover(area)), (area, area));
        assert_eq!(n(None, None, None).concrete(None, None, area), area);
        assert_eq!(
            NaturalSize::of(8.0, 4.0).concrete(None, None, area),
            (8.0, 4.0)
        );
        assert_eq!(NaturalSize::of(8.0, 0.0).ratio, None);
    }
}
