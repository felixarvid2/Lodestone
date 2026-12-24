//! Putting a layer on the drawing: what `tiny_skia` does with the picture as a pattern, for the
//! one case where each pixel goes on one pixel. Most of a layer is clear, and that is skipped.

use tiny_skia::{Mask, Pixmap};

/// Puts `layer`, faded to `opacity`, on `pix` at `at`. `mask` has the size of `pix`. The pixels
/// are those of [`Pixmap::draw_pixmap`].
pub(crate) fn paste(
    pix: &mut Pixmap,
    layer: &Pixmap,
    at: (i32, i32),
    opacity: f32,
    mask: Option<&Mask>,
) {
    let (w, h) = (pix.width() as i64, pix.height() as i64);
    let (x, y) = (i64::from(at.0), i64::from(at.1));
    let (left, top) = (x.max(0), y.max(0));
    let right = (x + i64::from(layer.width())).min(w);
    let bottom = (y + i64::from(layer.height())).min(h);
    if left >= right || top >= bottom {
        return;
    }
    let opacity = opacity.clamp(0., 1.);
    let row = |from: i64, y: i64, width: i64| (y * width + from) as usize;
    let count = (right - left) as usize;
    let data = pix.data_mut();
    for line in top..bottom {
        let to = row(left, line, w);
        let from = row(left - x, line - y, i64::from(layer.width()));
        let to_row = &mut data[to * 4..(to + count) * 4];
        let from_row = &layer.data()[from * 4..(from + count) * 4];
        let cover = mask.map(|m| &m.data()[to..to + count]);
        for (i, (d, s)) in to_row
            .chunks_exact_mut(4)
            .zip(from_row.chunks_exact(4))
            .enumerate()
        {
            if s[3] == 0 {
                continue;
            }
            let c = cover.map_or(255, |c| c[i]);
            if c == 255 && opacity == 1. && s[3] == 255 {
                d.copy_from_slice(s);
                continue;
            }
            if c != 0 {
                over(d, s, opacity, f32::from(c) / 255.);
            }
        }
    }
}

#[inline]
fn over(d: &mut [u8], s: &[u8], opacity: f32, cover: f32) {
    const PART: f32 = 1. / 255.;
    let part = |v: u8| f32::from(v) * PART;
    let source = |v: u8| part(v) * opacity * cover;
    let rest = 1. - source(s[3]);
    for (d, &s) in d.iter_mut().zip(s) {
        let v = part(*d) * rest + source(s);
        *d = (v.clamp(0., 1.) * 255.).round_ties_even() as u8;
    }
}

/// Takes from `layer` what `mask`, of its size, leaves out, as [`Pixmap::apply_mask`] does.
pub(crate) fn cut(layer: &mut Pixmap, mask: &Mask) {
    for (p, &m) in layer.data_mut().chunks_exact_mut(4).zip(mask.data()) {
        if m == 255 || p[3] == 0 {
            continue;
        }
        for v in p {
            *v = ((u16::from(*v) * u16::from(m) + 255) >> 8) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{IntSize, PixmapPaint, Transform};

    /// Numbers that look random.
    struct Dice(u32);

    impl Dice {
        fn roll(&mut self) -> u8 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 >> 11) as u8
        }

        /// Clear and solid values are as common as the others together.
        fn part(&mut self) -> u8 {
            match self.roll() % 4 {
                0 => 0,
                1 => 255,
                _ => self.roll(),
            }
        }

        fn picture(&mut self, w: u32, h: u32) -> Pixmap {
            let mut data = Vec::new();
            for _ in 0..w * h {
                let a = self.part();
                let below = |v: u8| (u16::from(v) * u16::from(a) / 255) as u8;
                data.extend([
                    below(self.roll()),
                    below(self.roll()),
                    below(self.roll()),
                    a,
                ]);
            }
            Pixmap::from_vec(data, IntSize::from_wh(w, h).unwrap()).unwrap()
        }

        fn mask(&mut self, w: u32, h: u32) -> Mask {
            let data = (0..w * h).map(|_| self.part()).collect();
            Mask::from_vec(data, IntSize::from_wh(w, h).unwrap()).unwrap()
        }
    }

    #[test]
    fn a_layer_goes_on_as_with_the_library() {
        let mut dice = Dice(7);
        for opacity in [1., 0.5, 0.123, 0.9] {
            for at in [(0, 0), (5, 3), (-4, -6), (30, -2), (90, 0)] {
                for masked in [false, true] {
                    let mut ours = dice.picture(61, 40);
                    let mut theirs = ours.clone();
                    let layer = dice.picture(47, 33);
                    let mask = masked.then(|| dice.mask(61, 40));
                    paste(&mut ours, &layer, at, opacity, mask.as_ref());
                    let paint = PixmapPaint {
                        opacity,
                        ..Default::default()
                    };
                    let to = Transform::identity();
                    theirs.draw_pixmap(at.0, at.1, layer.as_ref(), &paint, to, mask.as_ref());
                    let far = ours.data().iter().zip(theirs.data());
                    let far = far.map(|(a, b)| a.abs_diff(*b)).max();
                    assert_eq!(far, Some(0), "{opacity} {at:?} {masked}");
                }
            }
        }
    }

    #[test]
    fn a_layer_is_cut_as_with_the_library() {
        let mut dice = Dice(9);
        let mut ours = dice.picture(61, 40);
        let mut theirs = ours.clone();
        let mask = dice.mask(61, 40);
        cut(&mut ours, &mask);
        theirs.apply_mask(&mask);
        assert!(ours.data() == theirs.data());
    }
}
