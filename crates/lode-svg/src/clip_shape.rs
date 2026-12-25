//! The basic shapes of `clip-path` (CSS Masking 1 §5.1, CSS Shapes 1 §3.1) on elements of an SVG.
use crate::{length, path, rule};
use tiny_skia::{FillRule, Path, PathBuilder, Rect, Transform};

/// The box a shape is measured in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reference {
    Fill,
    Stroke,
    View,
}

/// A `clip-path` that is a shape, a box, or both.
pub struct Value<'a> {
    /// The name of the function in lower case, and its arguments.
    shape: Option<(String, &'a str)>,
    pub reference: Reference,
}

/// Reads a `clip-path` that is not a `url()`. `None` for `none` and what is no such value.
pub fn value(v: &str) -> Option<Value<'_>> {
    let v = v.trim();
    let (shape, boxed) = match v.split_once('(') {
        None => (None, v),
        Some((before, rest)) => {
            let (args, after) = rest.rsplit_once(')')?;
            let (before, name) = match before.trim().rsplit_once(|c: char| c.is_ascii_whitespace())
            {
                Some((before, name)) => (before, name),
                None => ("", before.trim()),
            };
            let name = name.to_ascii_lowercase();
            if !matches!(
                name.as_str(),
                "path" | "polygon" | "circle" | "ellipse" | "inset"
            ) {
                return None;
            }
            let boxed = match (before.trim(), after.trim()) {
                ("", b) | (b, "") => b,
                _ => return None,
            };
            (Some((name, args)), boxed)
        }
    };
    // Boxes of CSS stand for those an SVG element has.
    let reference = match boxed.to_ascii_lowercase().as_str() {
        "" if shape.is_some() => Reference::Stroke,
        "stroke-box" | "border-box" | "margin-box" => Reference::Stroke,
        "fill-box" | "padding-box" | "content-box" => Reference::Fill,
        "view-box" => Reference::View,
        _ => return None,
    };
    Some(Value { shape, reference })
}

/// The fill rule that `args` may begin with, and the rest.
fn fill_rule(args: &str) -> (FillRule, &str) {
    if let Some((first, rest)) = args.split_once(',') {
        let first = first.trim().to_ascii_lowercase();
        if matches!(first.as_str(), "nonzero" | "evenodd") {
            return (rule(&first), rest);
        }
    }
    (FillRule::Winding, args)
}

/// A `<position>` of one or two values in a box of `size`.
fn position(v: &str, size: (f32, f32)) -> Option<(f32, f32)> {
    let words: Vec<_> = v.split_ascii_whitespace().collect();
    let (x, y) = match *words.as_slice() {
        [] => ("center", "center"),
        [y @ ("top" | "bottom")] => ("center", y),
        [x] => (x, "center"),
        [y @ ("top" | "bottom"), x] | [y, x @ ("left" | "right")] => (x, y),
        [x, y] => (x, y),
        _ => return None,
    };
    let at = |v, base, start, end| match v {
        "center" => Some(base / 2.),
        v if v == start => Some(0.),
        v if v == end => Some(base),
        v => length(v, base),
    };
    Some((
        at(x, size.0, "left", "right")?,
        at(y, size.1, "top", "bottom")?,
    ))
}

/// A radius from `centre` in a side of `size`; `base` is what a percentage is of.
fn radius(v: &str, sides: &[(f32, f32)], base: f32) -> Option<f32> {
    let away = sides
        .iter()
        .flat_map(|&(centre, size)| [centre.abs(), (size - centre).abs()]);
    match v {
        "closest-side" => away.reduce(f32::min),
        "farthest-side" => away.reduce(f32::max),
        v => length(v, base).filter(|r| *r >= 0.),
    }
}

impl Value<'_> {
    /// The outline in a box at `at` of `size`, and its fill rule. `None` when the value is not
    /// valid, and without a path when there is no area in it. `left` is the number of segments
    /// the image may still have.
    pub fn outline(
        &self,
        at: (f32, f32),
        size: (f32, f32),
        left: &mut usize,
    ) -> Option<(Option<Path>, FillRule)> {
        let (w, h) = size;
        *left = left.checked_sub(1)?;
        let whole = |l: f32, t: f32, r: f32, b: f32| {
            Rect::from_ltrb(l, t, r, b)
                .filter(|r| r.width() > 0. && r.height() > 0.)
                .map(PathBuilder::from_rect)
        };
        let mut filled = FillRule::Winding;
        let path = match &self.shape {
            None => whole(0., 0., w, h),
            Some((name, args)) => match name.as_str() {
                "path" => {
                    let (rule, d) = fill_rule(args);
                    filled = rule;
                    let d = d.trim();
                    let quote = d.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
                    let d = d.strip_prefix(quote)?.strip_suffix(quote)?;
                    Some(path::parse(d, left)?)
                }
                "polygon" => {
                    let (rule, points) = fill_rule(args);
                    filled = rule;
                    let mut b = PathBuilder::new();
                    for (i, p) in points.split(',').enumerate() {
                        *left = left.checked_sub(1)?;
                        let (x, y) = p.trim().split_once(|c: char| c.is_ascii_whitespace())?;
                        let (x, y) = (length(x, w)?, length(y, h)?);
                        if i == 0 {
                            b.move_to(x, y)
                        } else {
                            b.line_to(x, y)
                        }
                    }
                    b.close();
                    b.finish()
                }
                "inset" => {
                    // Corners are not rounded.
                    let sides = args.split("round").next()?;
                    let v: Vec<_> = sides.split_ascii_whitespace().collect();
                    let (t, r, b, l) = match *v.as_slice() {
                        [a] => (a, a, a, a),
                        [y, x] => (y, x, y, x),
                        [t, x, b] => (t, x, b, x),
                        [t, r, b, l] => (t, r, b, l),
                        _ => return None,
                    };
                    let (t, b) = (length(t, h)?, length(b, h)?);
                    let (r, l) = (length(r, w)?, length(l, w)?);
                    whole(l, t, w - r, h - b)
                }
                _ => {
                    let args = args.to_ascii_lowercase();
                    let args = args.trim();
                    let (radii, centre) = match args.strip_prefix("at ") {
                        Some(centre) => ("", centre),
                        None => args.split_once(" at ").unwrap_or((args, "")),
                    };
                    let (x, y) = position(centre, size)?;
                    let v: Vec<_> = radii.split_ascii_whitespace().collect();
                    let side = "closest-side";
                    let (rx, ry) = match (name.as_str(), v.as_slice()) {
                        ("circle", &[] | &[_]) => {
                            let r = v.first().copied().unwrap_or(side);
                            let base = w.hypot(h) / std::f32::consts::SQRT_2;
                            let r = radius(r, &[(x, w), (y, h)], base)?;
                            (r, r)
                        }
                        ("ellipse", &[] | &[_, _]) => {
                            let of = |i: usize| v.get(i).copied().unwrap_or(side);
                            (radius(of(0), &[(x, w)], w)?, radius(of(1), &[(y, h)], h)?)
                        }
                        _ => return None,
                    };
                    Rect::from_ltrb(x - rx, y - ry, x + rx, y + ry)
                        .filter(|r| r.width() > 0. && r.height() > 0.)
                        .and_then(PathBuilder::from_oval)
                }
            },
        };
        let to = Transform::from_translate(at.0, at.1);
        Some((path.and_then(|p| p.transform(to)), filled))
    }
}
