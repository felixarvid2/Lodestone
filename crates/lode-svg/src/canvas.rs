//! A picture that knows on what part of it something was drawn. Groups with a clip, a mask or an
//! opacity are drawn on layers as large as the drawing, and most have a small thing somewhere on
//! them: only that part is pasted, and cleared for the next one to use the same bytes.

use tiny_skia::{
    FillRule, IntSize, LineCap, LineJoin, Mask, MaskType, Paint, Path, Pixmap, PixmapRef, Rect,
    Stroke, Transform,
};

use crate::paste;

/// How far from its outline a shape can reach by antialiasing and rounding, and more.
const AROUND: f32 = 2.;

/// A rectangle in px, with nothing in it when a side is not after the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Part {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Part {
    const NOTHING: Part = Part {
        left: i32::MAX,
        top: i32::MAX,
        right: i32::MIN,
        bottom: i32::MIN,
    };

    pub fn of(w: u32, h: u32) -> Part {
        Part {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        }
    }

    pub fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// What is in both.
    pub fn and(self, other: Part) -> Part {
        Part {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    /// What has both in it.
    fn or(self, other: Part) -> Part {
        if other.is_empty() {
            return self;
        }
        Part {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn moved(self, (x, y): (i32, i32)) -> Part {
        if self.is_empty() {
            return Part::NOTHING;
        }
        Part {
            left: self.left.saturating_add(x),
            top: self.top.saturating_add(y),
            right: self.right.saturating_add(x),
            bottom: self.bottom.saturating_add(y),
        }
    }
}

/// How much of what is pasted shows, by pixel; nothing does outside of the mask.
pub(crate) struct Cover {
    pub mask: Mask,
    /// Where the mask is on what is pasted on.
    pub at: (i32, i32),
}

impl Cover {
    pub fn part(&self) -> Part {
        Part::of(self.mask.width(), self.mask.height()).moved(self.at)
    }

    /// Lets through what `other`, which has all of this in it, lets through too.
    pub fn and(&mut self, other: &Mask) {
        let (w, from) = (self.mask.width() as usize, other.width() as usize);
        let (x, y) = (self.at.0 as usize, self.at.1 as usize);
        for (i, line) in self.mask.data_mut().chunks_exact_mut(w).enumerate() {
            let at = (y + i) * from + x;
            for (a, b) in line.iter_mut().zip(&other.data()[at..at + w]) {
                *a = (u16::from(*a) * u16::from(*b) / 255) as u8;
            }
        }
    }
}

pub(crate) struct Canvas {
    pix: Pixmap,
    /// Outside of this it is clear.
    used: Part,
}

impl Canvas {
    /// A clear one of `w` × `h` px. `spare` are the bytes of others, all zero.
    pub fn new(w: u32, h: u32, spare: Option<Vec<u8>>) -> Option<Canvas> {
        let pix = match spare {
            Some(mut bytes) => {
                bytes.resize((w as usize).checked_mul(h as usize)?.checked_mul(4)?, 0);
                Pixmap::from_vec(bytes, IntSize::from_wh(w, h)?)?
            }
            None => Pixmap::new(w, h)?,
        };
        Some(Canvas {
            pix,
            used: Part::NOTHING,
        })
    }

    /// Of a picture that can have something everywhere.
    pub fn of(pix: Pixmap) -> Canvas {
        let used = Part::of(pix.width(), pix.height());
        Canvas { pix, used }
    }

    pub fn width(&self) -> u32 {
        self.pix.width()
    }

    pub fn height(&self) -> u32 {
        self.pix.height()
    }

    pub fn used(&self) -> Part {
        self.used
    }

    pub fn as_ref(&self) -> PixmapRef<'_> {
        self.pix.as_ref()
    }

    pub fn into_pixmap(self) -> Pixmap {
        self.pix
    }

    /// Its bytes, all zero again.
    pub fn into_clear(mut self) -> Vec<u8> {
        let row = self.width() as usize * 4;
        let p = self.used;
        if !p.is_empty() {
            let lines = self.pix.data_mut().chunks_exact_mut(row);
            for line in lines.take(p.bottom as usize).skip(p.top as usize) {
                line[p.left as usize * 4..p.right as usize * 4].fill(0);
            }
        }
        debug_assert!(self.pix.data().iter().all(|&b| b == 0), "{p:?}");
        self.pix.take()
    }

    /// Notes that something is drawn in `bounds`; `None`: anywhere.
    fn use_part(&mut self, bounds: Option<Rect>) {
        let all = Part::of(self.width(), self.height());
        // A cast saturates.
        let part = bounds.map_or(all, |b| Part {
            left: (b.left() - AROUND).floor() as i32,
            top: (b.top() - AROUND).floor() as i32,
            right: (b.right() + AROUND).ceil() as i32,
            bottom: (b.bottom() + AROUND).ceil() as i32,
        });
        self.used = self.used.or(part.and(all));
    }

    pub fn fill_path(&mut self, path: &Path, paint: &Paint<'_>, rule: FillRule, t: Transform) {
        self.use_part(path.bounds().transform(t));
        self.pix.fill_path(path, paint, rule, t, None);
    }

    pub fn stroke_path(&mut self, path: &Path, paint: &Paint<'_>, stroke: &Stroke, t: Transform) {
        let mut out = 1f32;
        if stroke.line_join != LineJoin::Round && stroke.line_join != LineJoin::Bevel {
            out = out.max(stroke.miter_limit);
        }
        if stroke.line_cap == LineCap::Square {
            out = out.max(std::f32::consts::SQRT_2);
        }
        let out = out * stroke.width / 2.;
        let b = path.bounds();
        let (left, top) = (b.left() - out, b.top() - out);
        let grown = Rect::from_ltrb(left, top, b.right() + out, b.bottom() + out);
        self.use_part(grown.and_then(|b| b.transform(t)));
        self.pix.stroke_path(path, paint, stroke, t, None);
    }

    /// Takes away what `mask`, of its size, leaves out.
    pub fn cut(&mut self, mask: &Mask) {
        paste::cut(&mut self.pix, self.used, mask);
    }

    /// Puts `layer`, faded to `opacity`, on this at `at`.
    pub fn paste(&mut self, layer: &Canvas, at: (i32, i32), opacity: f32, cover: Option<&Cover>) {
        let to = layer.used.moved(at);
        let to = to.and(Part::of(self.width(), self.height()));
        let to = cover.map_or(to, |c| to.and(c.part()));
        if !to.is_empty() {
            self.used = self.used.or(to);
            paste::paste(&mut self.pix, to, &layer.pix, at, opacity, cover);
        }
    }

    /// What this lets through of `within` as a mask.
    pub fn cover(&self, within: Part, kind: MaskType) -> Option<Cover> {
        let part = self.used.and(within);
        if part.is_empty() {
            return None;
        }
        let (w, h) = (part.right - part.left, part.bottom - part.top);
        let (row, w) = (self.width() as usize * 4, w as usize);
        let mut bytes = Vec::with_capacity(w * h as usize * 4);
        for y in part.top..part.bottom {
            let at = y as usize * row + part.left as usize * 4;
            bytes.extend_from_slice(&self.pix.data()[at..at + w * 4]);
        }
        let part_of = PixmapRef::from_bytes(&bytes, w as u32, h as u32)?;
        Some(Cover {
            mask: Mask::from_pixmap(part_of, kind),
            at: (part.left, part.top),
        })
    }
}

/// Whether all of the `size` px at `at` is inside of `path`, a rectangle that `t` does not turn.
pub(crate) fn covers(path: &Path, t: Transform, at: (i32, i32), size: (u32, u32)) -> bool {
    let p = path.points();
    let closed = p.len() == 5 && p[0] == p[4];
    let straight = path.segments().all(|s| {
        use tiny_skia::PathSegment as S;
        matches!(s, S::MoveTo(_) | S::LineTo(_) | S::Close)
    });
    let moves = path.segments().skip(1);
    let one = !moves
        .into_iter()
        .any(|s| matches!(s, tiny_skia::PathSegment::MoveTo(_)));
    if !(p.len() == 4 || closed) || !straight || !one || t.kx != 0. || t.ky != 0. {
        return false;
    }
    let across = |a: usize, b: usize| p[a].y == p[b].y;
    let down = |a: usize, b: usize| p[a].x == p[b].x;
    let turned = across(0, 1) && down(1, 2) && across(2, 3) && down(3, 0);
    let other = down(0, 1) && across(1, 2) && down(2, 3) && across(3, 0);
    // So much less than all of a pixel is all of it.
    const LITTLE: f32 = 0.01;
    (turned || other)
        && path.bounds().transform(t).is_some_and(|b| {
            b.left() <= at.0 as f32 + LITTLE
                && b.top() <= at.1 as f32 + LITTLE
                && b.right() >= at.0 as f32 + size.0 as f32 - LITTLE
                && b.bottom() >= at.1 as f32 + size.1 as f32 - LITTLE
        })
}
