//! Putting a layer on the drawing: what `tiny_skia` does with the picture as a pattern, for the
//! one case where each pixel goes on one pixel. Most of a layer is clear, and that is skipped.

use tiny_skia::{Mask, Pixmap};

use crate::canvas::{Cover, Part};

/// Puts what `layer` has in the part `to` of `pix`, faded to `opacity`, there when it is at `at`.
/// `to` is in all of them. The pixels are those of [`Pixmap::draw_pixmap`].
pub(crate) fn paste(
    pix: &mut Pixmap,
    to: Part,
    layer: &Pixmap,
    at: (i32, i32),
    opacity: f32,
    cover: Option<&Cover>,
) {
    let opacity = opacity.clamp(0., 1.);
    // The index of the first pixel of `line` in a picture that is `width` px wide and at `at`.
    let row = |line: i32, width: u32, at: (i32, i32)| {
        (line - at.1) as usize * width as usize + (to.left - at.0) as usize
    };
    let (w, count) = (pix.width(), (to.right - to.left) as usize);
    let data = pix.data_mut();
    for line in to.top..to.bottom {
        let start = row(line, w, (0, 0));
        let from = row(line, layer.width(), at);
        let to_row = &mut data[start * 4..(start + count) * 4];
        let from_row = &layer.data()[from * 4..(from + count) * 4];
        let cover = cover.map(|c| {
            let from = row(line, c.mask.width(), c.at);
            &c.mask.data()[from..from + count]
        });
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

/// Takes from the part `of` of `layer` what `mask`, of the size of the layer, leaves out, as
/// [`Pixmap::apply_mask`] does.
pub(crate) fn cut(layer: &mut Pixmap, of: Part, mask: &Mask) {
    let w = layer.width() as usize;
    for y in of.top..of.bottom {
        let (from, to) = (
            y as usize * w + of.left as usize,
            y as usize * w + of.right as usize,
        );
        let row = layer.data_mut()[from * 4..to * 4].chunks_exact_mut(4);
        for (p, &m) in row.zip(&mask.data()[from..to]) {
            if m == 255 || p[3] == 0 {
                continue;
            }
            for v in p {
                *v = ((u16::from(*v) * u16::from(m) + 255) >> 8) as u8;
            }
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
                    let all = Part::of(61, 40);
                    let to = all.and(Part::of(47, 33).moved(at));
                    let cover = mask.clone().map(|mask| Cover { mask, at: (0, 0) });
                    if !to.is_empty() {
                        paste(&mut ours, to, &layer, at, opacity, cover.as_ref());
                    }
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
        cut(&mut ours, Part::of(61, 40), &mask);
        theirs.apply_mask(&mask);
        assert!(ours.data() == theirs.data());
    }
}
