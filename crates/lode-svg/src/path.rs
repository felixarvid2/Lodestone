//! SVG path and numeric list grammar. Each iteration consumes at least
//! one number, a command letter or a close. Curves stay in user space.
use tiny_skia::{Path, PathBuilder, Transform};

struct Scan<'a>(&'a str);
impl Scan<'_> {
    fn skip(&mut self) {
        self.0 = self
            .0
            .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    }
    fn byte(&self) -> Option<u8> {
        self.0.as_bytes().first().copied()
    }
    fn eat(&mut self, bytes: &[u8]) -> bool {
        if self.byte().is_some_and(|b| bytes.contains(&b)) {
            self.0 = &self.0[1..];
            true
        } else {
            false
        }
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.0;
        self.eat(b"+-");
        while self.eat(b"0123456789") {}
        if self.eat(b".") {
            while self.eat(b"0123456789") {}
        }
        if self.eat(b"eE") {
            self.eat(b"+-");
            while self.eat(b"0123456789") {}
        }
        let n = start.len() - self.0.len();
        if n == 0 || n > 40 {
            return None;
        }
        let v = start[..n].parse::<f32>().ok()?;
        (v.abs() <= 100000.).then_some(v)
    }
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        if self.eat(b"0") {
            Some(false)
        } else if self.eat(b"1") {
            Some(true)
        } else {
            None
        }
    }
    fn pair(&mut self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        Some((x + self.number()?, y + self.number()?))
    }
}
pub fn numbers(s: &str, limit: usize) -> Option<Vec<f32>> {
    let mut scan = Scan(s);
    let mut out = vec![];
    loop {
        scan.skip();
        if scan.0.is_empty() {
            return Some(out);
        }
        if out.len() >= limit {
            return None;
        }
        out.push(scan.number()?);
    }
}
pub fn transform(s: &str) -> Option<Transform> {
    sized_transform(s, (1., 1.))
}
pub fn sized_transform(mut s: &str, size: (f32, f32)) -> Option<Transform> {
    let mut t = Transform::identity();
    for _ in 0..32 {
        s = s.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
        if s.is_empty() {
            return Some(t);
        }
        let (op, rest) = s.split_once('(')?;
        let (args, tail) = rest.split_once(')')?;
        let a = match op.trim() {
            "translateX" => vec![crate::length(args, size.0)?],
            "translateY" => vec![crate::length(args, size.1)?],
            "rotate" => numbers(args.trim_end_matches("deg"), 6)?,
            _ => numbers(args, 6)?,
        };
        let part = match (op.trim(), a.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => Transform::from_row(a, b, c, d, e, f),
            ("translate", &[x, y]) => Transform::from_translate(x, y),
            ("translateY", &[y]) => Transform::from_translate(0., y),
            ("translate" | "translateX", &[x]) => Transform::from_translate(x, 0.),
            ("scale", &[x, y]) => Transform::from_scale(x, y),
            ("scale", &[x]) => Transform::from_scale(x, x),
            ("rotate", &[a]) => Transform::from_rotate(a),
            ("rotate", &[a, x, y]) => Transform::from_rotate_at(a, x, y),
            ("skewX", &[a]) => Transform::from_skew(a.to_radians().tan(), 0.),
            ("skewY", &[a]) => Transform::from_skew(0., a.to_radians().tan()),
            _ => return None,
        };
        t = t.pre_concat(part);
        s = tail;
    }
    None
}

pub fn parse(d: &str, remaining: &mut usize) -> Option<Path> {
    let mut s = Scan(d);
    let mut b = PathBuilder::new();
    let mut p = (0., 0.);
    let mut start = p;
    let mut q = None;
    let mut c = None;
    let mut cmd = 0;
    let mut initial = true;
    loop {
        s.skip();
        let Some(ch) = s.byte() else { break };
        *remaining = remaining.checked_sub(1)?;
        if ch.is_ascii_alphabetic() {
            cmd = ch;
            s.0 = &s.0[1..];
        }
        let offset = if cmd.is_ascii_lowercase() {
            p
        } else {
            (0., 0.)
        };
        let reflect = |(x, y): (f32, f32)| (p.0 * 2. - x, p.1 * 2. - y);
        let last_q = q.take().map(reflect).unwrap_or(p);
        let last_c = c.take().map(reflect).unwrap_or(p);
        if initial && !cmd.eq_ignore_ascii_case(&b'M') {
            return None;
        }
        initial = false;
        match cmd.to_ascii_uppercase() {
            b'M' => {
                p = s.pair(offset)?;
                start = p;
                b.move_to(p.0, p.1);
                cmd = if cmd == b'M' { b'L' } else { b'l' };
            }
            b'L' => {
                p = s.pair(offset)?;
                b.line_to(p.0, p.1)
            }
            b'H' => {
                p.0 = offset.0 + s.number()?;
                b.line_to(p.0, p.1)
            }
            b'V' => {
                p.1 = offset.1 + s.number()?;
                b.line_to(p.0, p.1)
            }
            b'Q' | b'T' => {
                let a = if cmd.eq_ignore_ascii_case(&b'Q') {
                    s.pair(offset)?
                } else {
                    last_q
                };
                p = s.pair(offset)?;
                q = Some(a);
                b.quad_to(a.0, a.1, p.0, p.1);
            }
            b'C' | b'S' => {
                let a = if cmd.eq_ignore_ascii_case(&b'C') {
                    s.pair(offset)?
                } else {
                    last_c
                };
                let z = s.pair(offset)?;
                p = s.pair(offset)?;
                c = Some(z);
                b.cubic_to(a.0, a.1, z.0, z.1, p.0, p.1);
            }
            b'A' => {
                let radii = s.pair((0., 0.))?;
                let angle = s.number()?;
                let flags = (s.flag()?, s.flag()?);
                let end = s.pair(offset)?;
                arc(&mut b, p, end, radii, angle, flags, remaining)?;
                p = end;
            }
            b'Z' => {
                b.close();
                p = start;
                cmd = 0
            }
            _ => return None,
        }
        if p.0.abs() > 1e6 || p.1.abs() > 1e6 {
            return None;
        }
    }
    b.finish()
}

// SVG implementation notes F.6. Convert endpoint form into an ellipse
// centre, then use a cubic for each sweep of at most ninety degrees.
fn arc(
    b: &mut PathBuilder,
    p: (f32, f32),
    end: (f32, f32),
    r: (f32, f32),
    angle: f32,
    (large, sweep): (bool, bool),
    remaining: &mut usize,
) -> Option<()> {
    use std::f64::consts::{FRAC_PI_2, TAU};
    if p == end {
        return Some(());
    }
    let (mut rx, mut ry) = (f64::from(r.0.abs()), f64::from(r.1.abs()));
    if rx < 1e-6 || ry < 1e-6 {
        b.line_to(end.0, end.1);
        return Some(());
    }
    let (sin, cos) = f64::from(angle).to_radians().sin_cos();
    let (dx, dy) = (f64::from(p.0 - end.0) * 0.5, f64::from(p.1 - end.1) * 0.5);
    let (mut x, mut y) = ((cos * dx + sin * dy) / rx, (cos * dy - sin * dx) / ry);
    let scale = x.hypot(y).max(1.);
    x /= scale;
    y /= scale;
    rx *= scale;
    ry *= scale;
    let k = (1. / (x * x + y * y) - 1.).max(0.).sqrt() * if large == sweep { -1. } else { 1. };
    let (u, v) = (k * y, -k * x);
    let cx = cos * rx * u - sin * ry * v + f64::from(p.0 + end.0) * 0.5;
    let cy = sin * rx * u + cos * ry * v + f64::from(p.1 + end.1) * 0.5;
    let begin = (y - v).atan2(x - u);
    let mut delta = (-y - v).atan2(-x - u) - begin;
    if sweep && delta < 0. {
        delta += TAU
    }
    if !sweep && delta > 0. {
        delta -= TAU
    }
    let count = (delta.abs() / FRAC_PI_2).ceil().clamp(1., 4.) as usize;
    *remaining = remaining.checked_sub(count)?;
    let step = delta / count as f64;
    let h = 4. / 3. * (step / 4.).tan();
    let at = |t: f64, k: f64| {
        let (s, c) = t.sin_cos();
        let (a, b) = (rx * (c - k * s), ry * (s + k * c));
        (
            (cx + cos * a - sin * b) as f32,
            (cy + sin * a + cos * b) as f32,
        )
    };
    for i in 0..count {
        let t = begin + step * i as f64;
        let (a, b1) = at(t, h);
        let (c, d) = at(t + step, -h);
        let (x, y) = if i + 1 == count {
            end
        } else {
            at(t + step, 0.)
        };
        b.cubic_to(a, b1, c, d, x, y);
    }
    Some(())
}
