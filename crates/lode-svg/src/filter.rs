//! `<filter>` (Filter Effects 1 §9): what is drawn goes through a chain of images. A filter with
//! a primitive that is missing here (`feTurbulence`, `feImage`, `feTile`, lighting,
//! `feDisplacementMap`, `feConvolveMatrix`) or that costs more than is left is not applied.
use crate::{N, Scene, Space, Style, fragment, length, path, shapes};
use lode_image::blur::{box_blur_h, box_blur_radii, box_blur_v};
use std::rc::Rc;
use tiny_skia::{self as sk, BlendMode, Pixmap, Transform};

const MAX_PRIMITIVES: usize = 32;
/// The largest standard deviation, in px of the image.
const MAX_SIGMA: f32 = 100.;
/// The largest radius of `feMorphology`, in px of the image.
const MAX_RADIUS: f32 = 64.;

#[derive(Clone, Copy, PartialEq)]
enum Input {
    Source,
    SourceAlpha,
    /// Nothing: `BackgroundImage` and the like, which browsers do not have.
    Nothing,
    /// What the primitive of that index gives.
    Result(usize),
}

enum Kind {
    Flood(sk::Color),
    Blur([f32; 2]),
    Offset([i32; 2]),
    Shadow([f32; 2], [i32; 2], sk::Color),
    /// `in` with `in2`.
    Blend(BlendMode),
    /// `k1` to `k4`.
    Arithmetic([f32; 4]),
    Merge,
    Matrix(Box<[f32; 20]>),
    Transfer(Box<[[u8; 256]; 4]>),
    /// The radii, and whether the shape grows.
    Morphology([usize; 2], bool),
}

struct Primitive {
    kind: Kind,
    inputs: Vec<Input>,
    /// Left, top, right and bottom of the only part that stays.
    part: Option<[i32; 4]>,
    linear: bool,
}

/// A filter for one element, in px of the image that is drawn on.
pub struct Filter {
    primitives: Vec<Primitive>,
    /// Where the picture that goes through it is.
    pub at: (i32, i32),
    pub size: (u32, u32),
}

/// A picture; `None` is transparent all over.
type Picture = Option<Rc<Pixmap>>;

fn word<'a>(n: N<'a>, key: &str) -> &'a str {
    n.attribute(key).unwrap_or("").trim()
}
fn number(n: N<'_>, key: &str, default: f32) -> f32 {
    let v = word(n, key).parse::<f32>().ok();
    v.filter(|v| v.is_finite()).unwrap_or(default)
}
/// One or two numbers.
fn pair(n: N<'_>, key: &str) -> [f32; 2] {
    match path::numbers(word(n, key), 2).as_deref() {
        Some(&[a]) => [a, a],
        Some(&[a, b]) => [a, b],
        _ => [0.; 2],
    }
}
/// The px box around `x`, `y`, `w`, `h` in the coordinates `t`.
fn covered(t: Transform, [x, y, w, h]: [f32; 4]) -> Option<[f32; 4]> {
    let r = sk::Rect::from_xywh(x, y, w, h)?.transform(t)?;
    Some([r.left(), r.top(), r.right(), r.bottom()])
}

impl<'a> Scene<'a> {
    /// The filter of the element `n` with the style `s`, whose content is drawn in `sp` on an
    /// image of `canvas` px. `None` is no filter, or one that cannot be applied.
    #[inline(never)]
    pub(crate) fn filter(
        &mut self,
        n: N<'a>,
        s: &Style<'a>,
        sp: Space,
        canvas: (u32, u32),
    ) -> Option<Filter> {
        let root = fragment(s.get("filter")).and_then(|id| self.ids.get(id))?;
        let root = Some(*root).filter(|n| n.has_tag_name("filter"))?;
        self.visit(root)?;
        let boxed = root.attribute("filterUnits") != Some("userSpaceOnUse");
        let scaled = root.attribute("primitiveUnits") == Some("objectBoundingBox");
        let bbox = if boxed || scaled {
            self.box_of(n, s, sp)?
        } else {
            [0.; 4]
        };
        // `x`, `y`, `width` and `height` of `n`, each `default` when it is missing.
        let place = |n: N<'_>, boxed: bool, default: [f32; 4]| {
            let mut out = default;
            let base = [sp.size.0, sp.size.1, sp.size.0, sp.size.1];
            for (i, key) in ["x", "y", "width", "height"].into_iter().enumerate() {
                let value = n.attribute(key);
                if let Some(v) = value.and_then(|v| length(v, if boxed { 1. } else { base[i] })) {
                    out[i] = match (boxed, i) {
                        (false, _) => v,
                        (true, 0 | 1) => bbox[i] + v * bbox[i + 2],
                        (true, _) => v * bbox[i],
                    };
                }
            }
            out
        };
        let usual = if boxed {
            let [x, y, w, h] = bbox;
            [x - w / 10., y - h / 10., w * 1.2, h * 1.2]
        } else {
            let (w, h) = sp.size;
            [-w / 10., -h / 10., w * 1.2, h * 1.2]
        };
        let region = place(root, boxed, usual);
        let area = covered(sp.t, region)?;

        let unit = if scaled { [bbox[2], bbox[3]] } else { [1.; 2] };
        let t = sp.t;
        let scale = [unit[0] * t.sx.hypot(t.ky), unit[1] * t.kx.hypot(t.sy)];
        let sigma = |v: [f32; 2]| [0, 1].map(|i| (v[i].max(0.) * scale[i]).min(MAX_SIGMA));
        let moved = |n| {
            let (x, y) = (number(n, "dx", 0.) * unit[0], number(n, "dy", 0.) * unit[1]);
            [x * t.sx + y * t.kx, x * t.ky + y * t.sy].map(|v| v.round().clamp(-1e6, 1e6) as i32)
        };
        let mut primitives: Vec<Primitive> = Vec::new();
        let mut names: Vec<(&str, usize)> = Vec::new();
        // How far away what shows on the image can come from.
        let mut reach = 2.;
        for e in root.children().filter(N::is_element) {
            let name = e.tag_name().name();
            if !name.starts_with("fe") {
                continue;
            }
            self.visit(e)?;
            let index = primitives.len();
            if index == MAX_PRIMITIVES {
                return None;
            }
            let input = |e: N<'_>, key| match word(e, key) {
                "SourceGraphic" => Input::Source,
                "SourceAlpha" => Input::SourceAlpha,
                "BackgroundImage" | "BackgroundAlpha" | "FillPaint" | "StrokePaint" => {
                    Input::Nothing
                }
                name => {
                    let named = names
                        .iter()
                        .rev()
                        .find(|(n, _)| !name.is_empty() && *n == name);
                    match named {
                        Some(&(_, i)) => Input::Result(i),
                        None if index == 0 => Input::Source,
                        None => Input::Result(index - 1),
                    }
                }
            };
            let mut inputs = vec![input(e, "in")];
            let style = Style::default().cascade(e, &self.rules, &mut self.bytes_left)?;
            let kind = match name {
                "feFlood" => {
                    inputs.clear();
                    Kind::Flood(style.flood()?)
                }
                "feGaussianBlur" => Kind::Blur(sigma(pair(e, "stdDeviation"))),
                "feOffset" => Kind::Offset(moved(e)),
                "feDropShadow" => {
                    let deviation = match e.attribute("stdDeviation") {
                        Some(_) => pair(e, "stdDeviation"),
                        None => [2.; 2],
                    };
                    let by = |key| number(e, key, 2.);
                    let (x, y) = (by("dx") * unit[0], by("dy") * unit[1]);
                    let by = [x * t.sx + y * t.kx, x * t.ky + y * t.sy];
                    let by = by.map(|v| v.round().clamp(-1e6, 1e6) as i32);
                    Kind::Shadow(sigma(deviation), by, style.flood()?)
                }
                "feBlend" => {
                    inputs.push(input(e, "in2"));
                    Kind::Blend(blend(word(e, "mode")))
                }
                "feComposite" => {
                    inputs.push(input(e, "in2"));
                    match word(e, "operator") {
                        "arithmetic" => {
                            Kind::Arithmetic(["k1", "k2", "k3", "k4"].map(|k| number(e, k, 0.)))
                        }
                        "in" => Kind::Blend(BlendMode::SourceIn),
                        "out" => Kind::Blend(BlendMode::SourceOut),
                        "atop" => Kind::Blend(BlendMode::SourceAtop),
                        "xor" => Kind::Blend(BlendMode::Xor),
                        "lighter" => Kind::Blend(BlendMode::Plus),
                        _ => Kind::Blend(BlendMode::SourceOver),
                    }
                }
                "feMerge" => {
                    inputs.clear();
                    for node in e.children().filter(|n| n.has_tag_name("feMergeNode")) {
                        if inputs.len() == MAX_PRIMITIVES {
                            return None;
                        }
                        inputs.push(input(node, "in"));
                    }
                    Kind::Merge
                }
                "feColorMatrix" => Kind::Matrix(Box::new(matrix(e))),
                "feComponentTransfer" => Kind::Transfer(Box::new(transfer(e))),
                "feMorphology" => {
                    let r = pair(e, "radius");
                    if r[0] < 0. || r[1] < 0. || r == [0.; 2] {
                        // No effect.
                        Kind::Offset([0; 2])
                    } else {
                        let r = [0, 1].map(|i| (r[i] * scale[i]).round().min(MAX_RADIUS) as usize);
                        Kind::Morphology(r, word(e, "operator") == "dilate")
                    }
                }
                _ => return None,
            };
            reach += match &kind {
                Kind::Blur(s) => 3. * s[0].max(s[1]) + 2.,
                Kind::Offset(by) => by[0].abs().max(by[1].abs()) as f32,
                Kind::Shadow(s, by, _) => {
                    3. * s[0].max(s[1]) + 2. + by[0].abs().max(by[1].abs()) as f32
                }
                Kind::Morphology(r, _) => r[0].max(r[1]) as f32,
                _ => 0.,
            };
            let own = ["x", "y", "width", "height"];
            let part = if own.iter().any(|k| e.has_attribute(*k)) {
                let part = covered(t, place(e, scaled, region))?;
                Some(part.map(|v| v.round() as i32))
            } else {
                None
            };
            let space = e
                .ancestors()
                .find_map(|n| n.attribute("color-interpolation-filters"));
            if let Some(name) = e.attribute("result") {
                names.push((name.trim(), index));
            }
            primitives.push(Primitive {
                kind,
                inputs,
                part,
                linear: space != Some("sRGB"),
            });
        }
        let (w, h) = (canvas.0 as f32, canvas.1 as f32);
        let left = area[0].max(-reach).floor();
        let top = area[1].max(-reach).floor();
        let right = area[2].min(w + reach).ceil();
        let bottom = area[3].min(h + reach).ceil();
        let at = (left as i32, top as i32);
        let size = ((right - left).max(0.) as u32, (bottom - top).max(0.) as u32);
        for p in &mut primitives {
            if let Some([l, t, r, b]) = &mut p.part {
                (*l, *r) = (l.saturating_sub(at.0), r.saturating_sub(at.0));
                (*t, *b) = (t.saturating_sub(at.1), b.saturating_sub(at.1));
            }
        }
        let filter = Filter {
            primitives,
            at,
            size,
        };
        let pixels = u64::from(size.0) * u64::from(size.1);
        let cost = pixels.checked_mul(filter.passes())?;
        // Half of what is left, so that the rest of the drawing can go on.
        if cost > self.work / 2 || pixels.checked_mul(3 * 4)? > self.layers {
            return None;
        }
        self.work -= cost;
        Some(filter)
    }

    /// `x`, `y`, width and height of the content of `n` in its own coordinates.
    fn box_of(&mut self, n: N<'a>, s: &Style<'a>, sp: Space) -> Option<[f32; 4]> {
        let b = if matches!(n.tag_name().name(), "g" | "svg" | "a" | "use" | "text") {
            self.content_box(n, s, sp)?
        } else {
            let p = shapes::shape(n, sp.size, &mut self.segments)?;
            let b = p.compute_tight_bounds()?;
            [b.left(), b.top(), b.right(), b.bottom()]
        };
        Some([b[0], b[1], b[2] - b[0], b[3] - b[1]])
    }
}

impl Filter {
    /// How many times it goes over the picture.
    fn passes(&self) -> u64 {
        let of = |p: &Primitive| {
            let n = match &p.kind {
                Kind::Flood(_) | Kind::Offset(_) => 1,
                Kind::Blur(_) => 6,
                Kind::Shadow(..) => 8,
                Kind::Merge => p.inputs.len() as u64,
                Kind::Morphology(r, _) => 2 * (r[0] + r[1] + 1) as u64,
                Kind::Blend(_) | Kind::Arithmetic(_) | Kind::Matrix(_) | Kind::Transfer(_) => 2,
            };
            n + if p.linear { 2 } else { 0 }
        };
        1 + self.primitives.iter().map(of).sum::<u64>()
    }

    /// What `source`, [`Self::size`] px large, becomes. `room` is how many bytes pictures may
    /// take at a time; the filter ends early when they would take more.
    #[inline(never)]
    pub fn apply(self, source: Pixmap, room: u64) -> Option<Pixmap> {
        let bytes = u64::from(source.width()) * u64::from(source.height()) * 4;
        let (w, h) = (source.width(), source.height());
        let mut source: Picture = Some(Rc::new(source));
        let mut results: Vec<Picture> = Vec::new();
        let count = self.primitives.len();
        // Who needs a picture after the primitive `i`.
        let later = |i: usize, what: &dyn Fn(Input) -> bool| {
            self.primitives[i + 1..]
                .iter()
                .any(|p| p.inputs.iter().any(|&n| what(n)))
        };
        for (i, p) in self.primitives.iter().enumerate() {
            let mut inputs: Vec<Picture> = Vec::new();
            for input in &p.inputs {
                inputs.push(match *input {
                    Input::Source => source.clone(),
                    Input::SourceAlpha => source.as_deref().map(|p| {
                        let mut p = p.clone();
                        for px in p.data_mut().chunks_exact_mut(4) {
                            px[..3].fill(0);
                        }
                        Rc::new(p)
                    }),
                    Input::Nothing => None,
                    Input::Result(k) => results.get(k).cloned().flatten(),
                });
            }
            if !later(i, &|n| matches!(n, Input::Source | Input::SourceAlpha)) {
                source = None;
            }
            for (k, r) in results.iter_mut().enumerate() {
                if r.is_some() && !later(i, &|n| n == Input::Result(k)) {
                    *r = None;
                }
            }
            let mut out = p.run(inputs, (w, h));
            if let (Some([l, t, r, b]), Some(pix)) = (p.part, &mut out) {
                let pix = Rc::make_mut(pix);
                let row = w as usize * 4;
                let clamp = |v: i32, most: u32| v.clamp(0, most as i32) as usize;
                let (l, r) = (clamp(l, w) * 4, clamp(r, w) * 4);
                let (t, b) = (clamp(t, h), clamp(b, h));
                for (y, line) in pix.data_mut().chunks_exact_mut(row).enumerate() {
                    if y < t || y >= b || l >= r {
                        line.fill(0);
                    } else {
                        line[..l].fill(0);
                        line[r..].fill(0);
                    }
                }
            }
            let kept = results.iter().filter(|r| r.is_some()).count();
            results.push(out);
            // The next one takes a picture for its result and may take one for `SourceAlpha`.
            let next = kept as u64 + 2 + u64::from(source.is_some()) + 1;
            if i + 1 < count && next * bytes > room.max(4 * bytes) {
                break;
            }
        }
        let out = results.pop().flatten()?;
        drop(results);
        Some(Rc::try_unwrap(out).unwrap_or_else(|p| (*p).clone()))
    }
}

impl Primitive {
    fn run(&self, mut inputs: Vec<Picture>, (w, h): (u32, u32)) -> Picture {
        let alone = match &self.kind {
            Kind::Offset([0, 0]) | Kind::Blur([0., 0.]) => true,
            // Nothing below or above it.
            Kind::Blend(BlendMode::SourceOver) | Kind::Merge => {
                inputs.retain(Option::is_some);
                inputs.len() <= 1
            }
            Kind::Blend(_) if inputs.iter().all(Option::is_none) => true,
            _ => false,
        };
        if alone {
            return inputs.pop().flatten();
        }
        if let Kind::Flood(color) = self.kind {
            if color.alpha() == 0. {
                return None;
            }
            let mut out = Pixmap::new(w, h)?;
            out.fill(color);
            return Some(Rc::new(out));
        }
        if self.linear && !matches!(self.kind, Kind::Offset(_) | Kind::Morphology(..)) {
            for p in inputs.iter_mut().flatten() {
                convert(Rc::make_mut(p), &to_linear());
            }
            let mut out = self.work(inputs, (w, h))?;
            convert(Rc::make_mut(&mut out), &from_linear());
            return Some(out);
        }
        self.work(inputs, (w, h))
    }

    fn work(&self, inputs: Vec<Picture>, (w, h): (u32, u32)) -> Picture {
        let mut inputs = inputs.into_iter();
        let mut next = || inputs.next().flatten();
        let draw = |on: &mut Pixmap, p: &Pixmap, (x, y), blend_mode| {
            let paint = sk::PixmapPaint {
                blend_mode,
                ..Default::default()
            };
            on.draw_pixmap(x, y, p.as_ref(), &paint, Transform::identity(), None);
        };
        match &self.kind {
            Kind::Flood(_) => None,
            Kind::Blur(sigma) => {
                let mut p = next()?;
                blur(Rc::make_mut(&mut p), *sigma);
                Some(p)
            }
            Kind::Offset([x, y]) => {
                let p = next()?;
                let mut out = Pixmap::new(w, h)?;
                draw(&mut out, &p, (*x, *y), BlendMode::Source);
                Some(Rc::new(out))
            }
            Kind::Shadow(sigma, [x, y], color) => {
                let p = next()?;
                let mut below = Pixmap::new(w, h)?;
                draw(&mut below, &p, (*x, *y), BlendMode::Source);
                blur(&mut below, *sigma);
                let mut color = *color;
                if self.linear {
                    let table = to_linear();
                    let c = color.to_color_u8();
                    let [r, g, b] = [c.red(), c.green(), c.blue()].map(|v| table[usize::from(v)]);
                    color = sk::Color::from_rgba8(r, g, b, c.alpha());
                }
                let c = [color.red(), color.green(), color.blue(), 1.];
                for px in below.data_mut().chunks_exact_mut(4) {
                    let a = f32::from(px[3]) * color.alpha();
                    for (v, c) in px.iter_mut().zip(c) {
                        *v = (a.round() * c).round() as u8;
                    }
                }
                draw(&mut below, &p, (0, 0), BlendMode::SourceOver);
                Some(Rc::new(below))
            }
            Kind::Merge => {
                let mut out = next()?;
                let on = Rc::make_mut(&mut out);
                while let Some(p) = next() {
                    draw(on, &p, (0, 0), BlendMode::SourceOver);
                }
                Some(out)
            }
            Kind::Blend(mode) => {
                let top = next();
                let mut below = match next() {
                    Some(p) => p,
                    None => Rc::new(Pixmap::new(w, h)?),
                };
                let top = match top {
                    Some(p) => p,
                    None => Rc::new(Pixmap::new(w, h)?),
                };
                draw(Rc::make_mut(&mut below), &top, (0, 0), *mode);
                Some(below)
            }
            Kind::Arithmetic([k1, k2, k3, k4]) => {
                let a = next();
                let mut below = match next() {
                    Some(p) => p,
                    None => Rc::new(Pixmap::new(w, h)?),
                };
                let on = Rc::make_mut(&mut below).data_mut();
                for (i, px) in on.chunks_exact_mut(4).enumerate() {
                    let mut out = [0.; 4];
                    for (c, o) in out.iter_mut().enumerate() {
                        let a = a.as_ref().map_or(0, |a| a.data()[i * 4 + c]);
                        let (a, b) = (f32::from(a) / 255., f32::from(px[c]) / 255.);
                        *o = (k1 * a * b + k2 * a + k3 * b + k4).clamp(0., 1.);
                    }
                    for (v, o) in px.iter_mut().zip(out) {
                        *v = (o.min(out[3]) * 255.).round() as u8;
                    }
                }
                Some(below)
            }
            Kind::Matrix(m) => {
                let mut p = match next() {
                    Some(p) => p,
                    None => Rc::new(Pixmap::new(w, h)?),
                };
                each(Rc::make_mut(&mut p), |c| {
                    std::array::from_fn(|i| {
                        let m = &m[i * 5..i * 5 + 5];
                        m[0] * c[0] + m[1] * c[1] + m[2] * c[2] + m[3] * c[3] + m[4]
                    })
                });
                Some(p)
            }
            Kind::Transfer(tables) => {
                let mut p = match next() {
                    Some(p) => p,
                    None => Rc::new(Pixmap::new(w, h)?),
                };
                each(Rc::make_mut(&mut p), |c| {
                    std::array::from_fn(|i| {
                        let at = (c[i] * 255.).round().clamp(0., 255.) as usize;
                        f32::from(tables[i][at]) / 255.
                    })
                });
                Some(p)
            }
            Kind::Morphology(radii, grows) => {
                let mut p = next()?;
                morphology(Rc::make_mut(&mut p), *radii, *grows);
                Some(p)
            }
        }
    }
}

/// Changes the colours, given without their alpha multiplied in, from 0 to 1.
fn each(p: &mut Pixmap, f: impl Fn([f32; 4]) -> [f32; 4]) {
    // Neighbours are often alike.
    let mut last: Option<([u8; 4], [u8; 4])> = None;
    for px in p.data_mut().chunks_exact_mut(4) {
        let own = [px[0], px[1], px[2], px[3]];
        if let Some((from, to)) = last
            && from == own
        {
            px.copy_from_slice(&to);
            continue;
        }
        let a = f32::from(own[3]);
        let c = if own[3] == 0 {
            [0.; 4]
        } else {
            [0, 1, 2, 3].map(|i| f32::from(own[i]) / if i == 3 { 255. } else { a })
        };
        let c = f(c).map(|v| v.clamp(0., 1.));
        let a = (c[3] * 255.).round();
        let to = [c[0] * a, c[1] * a, c[2] * a, a].map(|v| v.round() as u8);
        px.copy_from_slice(&to);
        last = Some((own, to));
    }
}

fn to_linear() -> [u8; 256] {
    std::array::from_fn(|i| {
        let c = i as f32 / 255.;
        let l = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
        (l * 255.).round() as u8
    })
}
fn from_linear() -> [u8; 256] {
    std::array::from_fn(|i| {
        let l = i as f32 / 255.;
        let c = if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1. / 2.4) - 0.055
        };
        (c * 255.).round() as u8
    })
}
fn convert(p: &mut Pixmap, table: &[u8; 256]) {
    for px in p.data_mut().chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a == 0 {
            continue;
        }
        for v in &mut px[..3] {
            let own = (u32::from(*v) * 255 + a / 2) / a;
            let to = u32::from(table[own.min(255) as usize]);
            *v = ((to * a + 127) / 255) as u8;
        }
    }
}

fn blur(p: &mut Pixmap, sigma: [f32; 2]) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let [across, down] = sigma.map(box_blur_radii);
    if (across, down) == ([0; 3], [0; 3]) {
        return;
    }
    let (mut plane, mut other) = (vec![0; w * h], vec![0; w * h]);
    for c in 0..4 {
        for (v, px) in plane.iter_mut().zip(p.data().chunks_exact(4)) {
            *v = px[c];
        }
        for r in across.into_iter().filter(|r| *r > 0) {
            box_blur_h(&plane, &mut other, w, h, r);
            std::mem::swap(&mut plane, &mut other);
        }
        for r in down.into_iter().filter(|r| *r > 0) {
            box_blur_v(&plane, &mut other, w, h, r);
            std::mem::swap(&mut plane, &mut other);
        }
        for (v, px) in plane.iter().zip(p.data_mut().chunks_exact_mut(4)) {
            px[c] = *v;
        }
    }
}

/// The most (or least) of every channel in the box of the radii around each px.
fn morphology(p: &mut Pixmap, [rx, ry]: [usize; 2], grows: bool) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let pick = |a: [u8; 4], b: [u8; 4]| -> [u8; 4] {
        std::array::from_fn(|i| {
            if grows {
                a[i].max(b[i])
            } else {
                a[i].min(b[i])
            }
        })
    };
    for (r, step, len) in [(rx, 1, w), (ry, w, h)] {
        if r == 0 {
            continue;
        }
        let from: Vec<[u8; 4]> = p
            .data()
            .chunks_exact(4)
            .map(|c| [c[0], c[1], c[2], c[3]])
            .collect();
        for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let at = if step == 1 { i % w } else { i / w };
            let (lo, hi) = (at.saturating_sub(r), (at + r).min(len - 1));
            // Beyond the edge it is transparent.
            let edge = !grows && (at < r || at + r >= len);
            let mut out = from[i];
            for k in lo..=hi {
                out = pick(out, from[i + k * step - at * step]);
            }
            px.copy_from_slice(&if edge { [0; 4] } else { out });
        }
    }
}

fn blend(mode: &str) -> BlendMode {
    match mode {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}

/// The matrix of `feColorMatrix` (Filter Effects 1 §9.6).
fn matrix(n: N<'_>) -> [f32; 20] {
    let own = n.attribute("values");
    let one = |default| {
        own.and_then(|v| v.trim().parse::<f32>().ok())
            .unwrap_or(default)
    };
    let rgb = |m: [f32; 9]| {
        let mut out = [0.; 20];
        for (i, v) in m.into_iter().enumerate() {
            out[i / 3 * 5 + i % 3] = v;
        }
        out[18] = 1.;
        out
    };
    let identity = rgb([1., 0., 0., 0., 1., 0., 0., 0., 1.]);
    const R: f32 = 0.213;
    const G: f32 = 0.715;
    const B: f32 = 0.072;
    match word(n, "type") {
        "saturate" => {
            let s = one(1.);
            let k = 1. - s;
            rgb([
                R * k + s,
                G * k,
                B * k,
                R * k,
                G * k + s,
                B * k,
                R * k,
                G * k,
                B * k + s,
            ])
        }
        "hueRotate" => {
            let (s, c) = one(0.).to_radians().sin_cos();
            rgb([
                R + c * (1. - R) - s * R,
                G - c * G - s * G,
                B - c * B + s * (1. - B),
                R - c * R + s * 0.143,
                G + c * (1. - G) + s * 0.140,
                B - c * B - s * 0.283,
                R - c * R - s * (1. - R),
                G - c * G + s * G,
                B + c * (1. - B) + s * B,
            ])
        }
        "luminanceToAlpha" => {
            let mut out = [0.; 20];
            out[15..18].copy_from_slice(&[0.2126, 0.7152, 0.0722]);
            out
        }
        _ => own
            .and_then(|v| path::numbers(v, 20))
            .and_then(|v| v.try_into().ok())
            .unwrap_or(identity),
    }
}

/// The tables of `feComponentTransfer` for red, green, blue and alpha.
fn transfer(n: N<'_>) -> [[u8; 256]; 4] {
    let function = |name: &str| {
        let f = n.children().rfind(|c| c.has_tag_name(name));
        let values = f.and_then(|f| path::numbers(word(f, "tableValues"), 256));
        let values = values.unwrap_or_default();
        std::array::from_fn(|i| {
            let c = i as f32 / 255.;
            let Some(f) = f else {
                return i as u8;
            };
            let steps = values.len();
            let out = match word(f, "type") {
                "table" if steps > 1 => {
                    let at = c * (steps - 1) as f32;
                    let k = (at as usize).min(steps - 2);
                    values[k] + (at - k as f32) * (values[k + 1] - values[k])
                }
                "table" | "discrete" if steps > 0 => {
                    values[((c * steps as f32) as usize).min(steps - 1)]
                }
                "linear" => number(f, "slope", 1.) * c + number(f, "intercept", 0.),
                "gamma" => {
                    let power = c.powf(number(f, "exponent", 1.));
                    number(f, "amplitude", 1.) * power + number(f, "offset", 0.)
                }
                _ => c,
            };
            (out.clamp(0., 1.) * 255.).round() as u8
        })
    };
    ["feFuncR", "feFuncG", "feFuncB", "feFuncA"].map(function)
}
