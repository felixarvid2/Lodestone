//! `clip-path` (CSS Masking 1 §5, CSS Shapes 1 §3): parsing of the specified value. The
//! computed form ([`crate::ClipPath`]) lives in the crate root; the geometry is in `lode-paint`.
//!
//! Shared with `shape-outside` (CSS Shapes 1 §3): `none` and `<basic-shape> || <shape-box>`
//! with `inset()` (with an optional `round <border-radius>`), `circle()`, `ellipse()` and
//! `polygon()`, `shape()`, and a box (`border-box`, `padding-box`, `content-box`, `margin-box`) before
//! or after the shape. `clip-path` defaults to `border-box`, `shape-outside` to `margin-box`.
//! Positions accept edge offsets. Rectangles lower to insets. `path()` takes SVG path data
//! (absolute and relative `M`/`L`/`H`/`V`/`C`/`S`/`Q`/`T`/`A`/`Z`, implicit repeats, exponents;
//! `S`/`T` reflect only a matching cubic/quadratic predecessor) and becomes the commands of
//! `shape()` in px with the same fill rule, so it computes and serializes as `shape()`, and the
//! SVG boxes the CSS boxes that stand for them. Deliberate limits: `url()` is invalid on CSS
//! boxes, a polygon with more than [`MAX_CLIP_PATH_POINTS`] vertices is invalid, and a `shape()`
//! or `path()` with more than [`MAX_SHAPE_COMMANDS`] commands is invalid.

use crate::GeometryBox;
use crate::gradient::{parse_angle, split_commas};
use crate::properties::border_radius_values;
use crate::tokenizer::Token;
use crate::transform::parse_position;
use crate::values::{Lp, components, parse_lp};

/// A `polygon()` with more vertices than this is invalid (the declaration is dropped).
pub const MAX_CLIP_PATH_POINTS: usize = 1024;
/// A `shape()` with more commands than this is invalid (the declaration is dropped).
pub const MAX_SHAPE_COMMANDS: usize = 1024;

/// How a `shape()` control point is measured (specified values; see
/// [`crate::ShapeControlFrom`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpecControlFrom {
    Absolute,
    FromStart,
    FromOrigin,
    FromEnd,
}

/// One specified `<shape-command>` of `shape()`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecShapeCommand {
    Move {
        to: bool,
        x: Lp,
        y: Lp,
    },
    Line {
        to: bool,
        x: Lp,
        y: Lp,
    },
    HLine {
        to: bool,
        x: Lp,
    },
    VLine {
        to: bool,
        y: Lp,
    },
    Curve {
        to: bool,
        x: Lp,
        y: Lp,
        controls: Vec<(Lp, Lp, SpecControlFrom)>,
    },
    Smooth {
        to: bool,
        x: Lp,
        y: Lp,
        control: Option<(Lp, Lp, SpecControlFrom)>,
    },
    Arc {
        to: bool,
        x: Lp,
        y: Lp,
        rx: Lp,
        ry: Lp,
        clockwise: bool,
        large: bool,
        rotate: f32,
    },
    Close,
}

/// A specified `<shape-radius>`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecRadius {
    Len(Lp),
    ClosestSide,
    FarthestSide,
}

/// A specified `<basic-shape>`; lengths are not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecShape {
    Inset {
        /// Top, right, bottom, left.
        offsets: [Lp; 4],
        /// Corner radii in top-left, top-right, bottom-right, bottom-left order.
        radius: Option<[(Lp, Lp); 4]>,
    },
    Circle {
        radius: SpecRadius,
        at: (Lp, Lp),
    },
    Ellipse {
        radii: (SpecRadius, SpecRadius),
        at: (Lp, Lp),
    },
    Polygon {
        evenodd: bool,
        points: Vec<(Lp, Lp)>,
    },
    Shape {
        evenodd: bool,
        from: (Lp, Lp),
        commands: Vec<SpecShapeCommand>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecClipPath {
    pub(crate) shape: Option<SpecShape>,
    pub(crate) geometry_box: GeometryBox,
}

/// A specified `shape-outside`; `reference_box` defaults to `margin-box`. Exactly one of
/// `shape` and `image` is set when the value is not `none`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecShapeOutside {
    pub(crate) shape: Option<SpecShape>,
    pub(crate) reference_box: GeometryBox,
    pub(crate) image: Option<SpecShapeImage>,
}

/// A specified `shape-outside` `<image>`: a gradient or a `url()`. `image-set()` and other
/// image functions are not supported and make the value invalid.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecShapeImage {
    Gradient(crate::gradient::SpecGradient),
    /// The URL as written (resolves against the sheet's base URL at parse time).
    Url(String),
}

/// A `<shape-box>`: the boxes that `shape-outside` takes.
fn shape_box(part: &[Token]) -> Option<GeometryBox> {
    let [Token::Ident(i)] = part else {
        return None;
    };
    Some(match i.to_ascii_lowercase().as_str() {
        "border-box" => GeometryBox::BorderBox,
        "padding-box" => GeometryBox::PaddingBox,
        "content-box" => GeometryBox::ContentBox,
        "margin-box" => GeometryBox::MarginBox,
        _ => return None,
    })
}

/// A `<geometry-box>` of `clip-path`.
fn geometry_box(part: &[Token]) -> Option<GeometryBox> {
    let [Token::Ident(i)] = part else {
        return None;
    };
    Some(match i.to_ascii_lowercase().as_str() {
        // An element with a CSS box has no SVG boxes (CSS Masking 1 §5.1).
        "fill-box" => GeometryBox::ContentBox,
        "stroke-box" | "view-box" => GeometryBox::BorderBox,
        _ => return shape_box(part),
    })
}

fn is_ident(part: &[Token], name: &str) -> bool {
    matches!(part, [Token::Ident(i)] if i.eq_ignore_ascii_case(name))
}

fn center() -> (Lp, Lp) {
    (Lp::Percent(50.0), Lp::Percent(50.0))
}

fn radius(part: &[Token]) -> Option<SpecRadius> {
    if is_ident(part, "closest-side") {
        return Some(SpecRadius::ClosestSide);
    }
    if is_ident(part, "farthest-side") {
        return Some(SpecRadius::FarthestSide);
    }
    parse_lp(part, false).map(SpecRadius::Len)
}

/// `[<radius>{n}]? [at <position>]?` for `circle()` (`n` = 1) and `ellipse()` (`n` = 2): the
/// radii (none given: empty) and the centre.
fn radii_and_position(parts: &[&[Token]], n: usize) -> Option<(Vec<SpecRadius>, (Lp, Lp))> {
    let at = parts.iter().position(|p| is_ident(p, "at"));
    let (before, after) = match at {
        Some(i) => (&parts[..i], Some(&parts[i + 1..])),
        None => (parts, None),
    };
    if !before.is_empty() && before.len() != n {
        return None;
    }
    let radii = before
        .iter()
        .map(|p| radius(p))
        .collect::<Option<Vec<_>>>()?;
    let pos = match after {
        None => center(),
        Some(p) => position_parts(p)?,
    };
    Some((radii, pos))
}

fn parse_inset(inner: &[Token]) -> Option<SpecShape> {
    let parts = components(inner)?;
    let round = parts.iter().position(|p| is_ident(p, "round"));
    let (offs, radius) = match round {
        Some(i) => {
            // The tokens after `round`: the parts before it and `round` itself are skipped.
            let skip: usize = parts[..=i].iter().map(|p| p.len()).sum();
            (&parts[..i], Some(border_radius_values(&inner[skip..])?))
        }
        None => (&parts[..], None),
    };
    if offs.is_empty() || offs.len() > 4 {
        return None;
    }
    let v = offs
        .iter()
        .map(|p| parse_lp(p, true))
        .collect::<Option<Vec<_>>>()?;
    let offsets = match v.as_slice() {
        [a] => [a.clone(), a.clone(), a.clone(), a.clone()],
        [a, b] => [a.clone(), b.clone(), a.clone(), b.clone()],
        [a, b, c] => [a.clone(), b.clone(), c.clone(), b.clone()],
        [a, b, c, d] => [a.clone(), b.clone(), c.clone(), d.clone()],
        _ => return None,
    };
    Some(SpecShape::Inset { offsets, radius })
}

/// Convert coordinates measured from the start to insets measured from
/// the end. Keep percentages in CSS math until the shape box is known.
fn end_inset(terms: &[&[Token]]) -> Option<Lp> {
    let mut expr = vec![Token::Function("calc".into()), Token::Percentage(100.0)];
    for &part in terms {
        if is_ident(part, "auto") || matches!(part, [Token::Number { value: 0.0, .. }]) {
            if is_ident(part, "auto") {
                return Some(Lp::Percent(0.0));
            }
            continue;
        }
        expr.push(Token::Delim('-'));
        expr.extend_from_slice(part);
    }
    expr.push(Token::RParen);
    parse_lp(&expr, true)
}

fn rectangle(inner: &[Token], xywh: bool) -> Option<SpecShape> {
    let parts = components(inner)?;
    let [a, b, c, d, rest @ ..] = parts.as_slice() else {
        return None;
    };
    let radius = if rest.is_empty() {
        None
    } else {
        if !is_ident(rest[0], "round") {
            return None;
        }
        let skip: usize = parts[..5].iter().map(|p| p.len()).sum();
        Some(border_radius_values(&inner[skip..])?)
    };
    let offsets = if xywh {
        parse_lp(c, false)?;
        parse_lp(d, false)?;
        [
            parse_lp(b, true)?,
            end_inset(&[a, c])?,
            end_inset(&[b, d])?,
            parse_lp(a, true)?,
        ]
    } else {
        let start = |part: &[Token]| {
            if is_ident(part, "auto") {
                Some(Lp::Percent(0.))
            } else {
                parse_lp(part, true)
            }
        };
        for part in [b, c] {
            if !is_ident(part, "auto") {
                parse_lp(part, true)?;
            }
        }
        [start(a)?, end_inset(&[b])?, end_inset(&[c])?, start(d)?]
    };
    Some(SpecShape::Inset { offsets, radius })
}

fn parse_polygon(inner: &[Token]) -> Option<SpecShape> {
    let groups = split_commas(inner);
    let (evenodd, rest) = match groups.first().map(|g| components(g)) {
        Some(Some(g)) if g.len() == 1 && is_ident(g[0], "nonzero") => (false, &groups[1..]),
        Some(Some(g)) if g.len() == 1 && is_ident(g[0], "evenodd") => (true, &groups[1..]),
        _ => (false, &groups[..]),
    };
    if rest.is_empty() || rest.len() > MAX_CLIP_PATH_POINTS {
        return None;
    }
    let points = rest
        .iter()
        .map(|g| match components(g)?.as_slice() {
            [x, y] => Some((parse_lp(x, true)?, parse_lp(y, true)?)),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(SpecShape::Polygon { evenodd, points })
}

fn is_word(part: &[Token], name: &str) -> bool {
    matches!(part, [Token::Ident(i)] if i.eq_ignore_ascii_case(name))
}

/// `[to | by]` at the start of `parts`, then the rest.
fn direction<'a>(parts: &'a [&'a [Token]]) -> Option<(bool, &'a [&'a [Token]])> {
    let first = parts.first()?;
    if is_word(first, "to") {
        Some((true, &parts[1..]))
    } else if is_word(first, "by") {
        Some((false, &parts[1..]))
    } else {
        None
    }
}

/// A `<position>` given as components (`to` end points and `from` points).
fn position_parts(parts: &[&[Token]]) -> Option<(Lp, Lp)> {
    use crate::gradient::{Side, position_keyword};
    if parts.len() <= 2 {
        return parse_position(parts);
    }
    if parts.len() > 4 {
        return None;
    }
    // An offset is attached to the preceding edge. Keep end-edge lengths
    // relative to the reference box until layout (100% minus the offset).
    let mut rest = parts;
    let mut axis = || {
        let [key] = *rest.first()? else { return None };
        let (side, percent) = position_keyword(key)?;
        rest = &rest[1..];
        let value = match rest.first().and_then(|v| parse_lp(v, true)) {
            None => Lp::Percent(percent),
            Some(offset) => {
                let part = rest[0];
                rest = &rest[1..];
                if side == Side::Either {
                    return None;
                }
                if percent == 0.0 {
                    offset
                } else if let Lp::Percent(p) = offset {
                    Lp::Percent(100.0 - p)
                } else if matches!(part, [Token::Number { value: 0.0, .. }]) {
                    Lp::Percent(100.0)
                } else {
                    let mut expr = vec![
                        Token::Function("calc".into()),
                        Token::Percentage(100.0),
                        Token::Delim('-'),
                    ];
                    expr.extend_from_slice(part);
                    expr.push(Token::RParen);
                    parse_lp(&expr, true)?
                }
            }
        };
        Some((side, value))
    };
    let (a, x) = axis()?;
    let (b, y) = axis()?;
    if !rest.is_empty() {
        return None;
    }
    if a != Side::Y && b != Side::X {
        Some((x, y))
    } else if a != Side::X && b != Side::Y {
        Some((y, x))
    } else {
        None
    }
}

/// A `<coordinate-pair>`: exactly two `<length-percentage>` values (no keywords).
fn coordinate_pair(parts: &[&[Token]]) -> Option<(Lp, Lp)> {
    let [x, y] = parts else { return None };
    Some((parse_lp(x, true)?, parse_lp(y, true)?))
}

/// An axis value for `hline`/`vline`: a `<length-percentage>` or an axis keyword.
fn axis_value(part: &[Token], vertical: bool) -> Option<Lp> {
    if let [Token::Ident(i)] = part {
        let pct = match (i.to_ascii_lowercase().as_str(), vertical) {
            ("left", false) | ("top", true) => Some(0.0),
            ("center", _) => Some(50.0),
            ("right", false) | ("bottom", true) => Some(100.0),
            _ => None,
        };
        if let Some(p) = pct {
            return Some(Lp::Percent(p));
        }
    }
    parse_lp(part, true)
}

/// `<control-point>`: a `<coordinate-pair>` with an optional `from start | origin | end`.
/// Without `from`, the point is absolute in the reference box.
fn control_point(parts: &[&[Token]]) -> Option<(Lp, Lp, SpecControlFrom)> {
    let (pair, rest) = match parts.iter().position(|p| is_word(p, "from")) {
        Some(i) => (&parts[..i], &parts[i + 1..]),
        None => (parts, &[][..]),
    };
    let (x, y) = coordinate_pair(pair)?;
    let from = match rest {
        [] => SpecControlFrom::Absolute,
        [r] if is_word(r, "start") => SpecControlFrom::FromStart,
        [r] if is_word(r, "origin") => SpecControlFrom::FromOrigin,
        [r] if is_word(r, "end") => SpecControlFrom::FromEnd,
        _ => return None,
    };
    Some((x, y, from))
}

fn parse_shape_arc(parts: &[&[Token]]) -> Option<SpecShapeCommand> {
    let (to, rest) = direction(parts)?;
    // `of <rx> [<ry>]` then optional flags and `rotate <angle>` in any order.
    let of = rest.iter().position(|p| is_word(p, "of"))?;
    let (end, radii) = (&rest[..of], &rest[of + 1..]);
    let (x, y) = if to {
        position_parts(end)?
    } else {
        coordinate_pair(end)?
    };
    let rad_count = if radii.len() >= 2 && parse_lp(radii[1], true).is_some() {
        2
    } else {
        1
    };
    let rx = parse_lp(radii.first()?, true)?;
    let ry = if rad_count == 2 {
        parse_lp(radii[1], true)?
    } else {
        rx.clone()
    };
    let (mut clockwise, mut large, mut rotate) = (None, None, None);
    let mut i = rad_count;
    while i < radii.len() {
        let p = radii[i];
        if is_word(p, "cw") && clockwise.is_none() {
            clockwise = Some(true);
            i += 1;
        } else if is_word(p, "ccw") && clockwise.is_none() {
            clockwise = Some(false);
            i += 1;
        } else if is_word(p, "large") && large.is_none() {
            large = Some(true);
            i += 1;
        } else if is_word(p, "small") && large.is_none() {
            large = Some(false);
            i += 1;
        } else if is_word(p, "rotate") && rotate.is_none() {
            let [tok] = radii.get(i + 1)? else {
                return None;
            };
            rotate = Some(parse_angle(tok)?);
            i += 2;
        } else {
            return None;
        }
    }
    Some(SpecShapeCommand::Arc {
        to,
        x,
        y,
        rx,
        ry,
        clockwise: clockwise.unwrap_or(false),
        large: large.unwrap_or(false),
        rotate: rotate.unwrap_or(0.0),
    })
}

fn parse_shape_curve(parts: &[&[Token]], smooth: bool) -> Option<SpecShapeCommand> {
    let (to, rest) = direction(parts)?;
    let with = rest.iter().position(|p| is_word(p, "with"));
    let (end, controls) = match with {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, &[][..]),
    };
    let (x, y) = if to {
        position_parts(end)?
    } else {
        coordinate_pair(end)?
    };
    let mut out = Vec::new();
    if !controls.is_empty() {
        // One or two control points separated by `/` (a single component token).
        let mut current: Vec<&[Token]> = Vec::new();
        for p in controls {
            if matches!(p, [Token::Delim('/')]) {
                if current.is_empty() || out.len() == 2 {
                    return None;
                }
                out.push(control_point(&current)?);
                current.clear();
            } else {
                current.push(p);
            }
        }
        if current.is_empty() || out.len() == 2 {
            return None;
        }
        out.push(control_point(&current)?);
    }
    if smooth {
        if out.len() > 1 {
            return None;
        }
        return Some(SpecShapeCommand::Smooth {
            to,
            x,
            y,
            control: out.pop(),
        });
    }
    if out.is_empty() || out.len() > 2 {
        return None;
    }
    Some(SpecShapeCommand::Curve {
        to,
        x,
        y,
        controls: out,
    })
}

fn parse_shape_command(group: &[Token]) -> Option<SpecShapeCommand> {
    let parts = components(group)?;
    if parts.is_empty() {
        return None;
    }
    if is_word(parts[0], "close") {
        return (parts.len() == 1).then_some(SpecShapeCommand::Close);
    }
    let name = match parts[0] {
        [Token::Ident(i)] => i.to_ascii_lowercase(),
        _ => return None,
    };
    let rest = &parts[1..];
    match name.as_str() {
        "move" | "line" => {
            let (to, args) = direction(rest)?;
            let (x, y) = if to {
                position_parts(args)?
            } else {
                coordinate_pair(args)?
            };
            Some(if name == "move" {
                SpecShapeCommand::Move { to, x, y }
            } else {
                SpecShapeCommand::Line { to, x, y }
            })
        }
        "hline" | "vline" => {
            let (to, args) = direction(rest)?;
            let [arg] = args else {
                return None;
            };
            let vertical = name == "vline";
            let v = if to {
                axis_value(arg, vertical)?
            } else {
                parse_lp(arg, true)?
            };
            Some(if vertical {
                SpecShapeCommand::VLine { to, y: v }
            } else {
                SpecShapeCommand::HLine { to, x: v }
            })
        }
        "curve" => parse_shape_curve(rest, false),
        "smooth" => parse_shape_curve(rest, true),
        "arc" => parse_shape_arc(rest),
        _ => None,
    }
}

fn parse_shape_function(inner: &[Token]) -> Option<SpecShape> {
    let groups = split_commas(inner);
    if groups.len() < 2 || groups.len() - 1 > MAX_SHAPE_COMMANDS {
        return None;
    }
    let mut head = components(groups[0])?;
    let evenodd = match head.first() {
        Some(p) if is_word(p, "evenodd") => {
            head.remove(0);
            true
        }
        Some(p) if is_word(p, "nonzero") => {
            head.remove(0);
            false
        }
        _ => false,
    };
    if !is_word(head.first().copied()?, "from") {
        return None;
    }
    let from = position_parts(&head[1..])?;
    let commands = groups[1..]
        .iter()
        .map(|g| parse_shape_command(g))
        .collect::<Option<Vec<_>>>()?;
    Some(SpecShape::Shape {
        evenodd,
        from,
        commands,
    })
}

/// The numbers and flags of SVG path data.
struct PathData<'a>(&'a [u8]);

impl PathData<'_> {
    /// Skips white space and, when `comma`, one comma.
    fn separator(&mut self, comma: bool) {
        let mut comma = comma;
        while let Some(&b) = self.0.first() {
            if !(matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c) || (b == b',' && comma)) {
                break;
            }
            comma &= b != b',';
            self.0 = &self.0[1..];
        }
    }

    /// The next number, `None` (and nothing consumed) when there is none.
    fn number(&mut self) -> Option<f32> {
        let b = self.0;
        let digits = |mut i: usize| {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            i
        };
        let start = usize::from(matches!(b.first(), Some(b'+' | b'-')));
        let mut end = digits(start);
        let mut any = end > start;
        if b.get(end) == Some(&b'.') {
            let fraction = digits(end + 1);
            if fraction > end + 1 {
                any = true;
                end = fraction;
            } else if any {
                // "1." is a number with an empty fraction (SVG path grammar).
                end += 1;
            }
        }
        if !any {
            return None;
        }
        if matches!(b.get(end), Some(b'e' | b'E')) {
            let sign = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
            let exponent = digits(sign);
            if exponent > sign {
                end = exponent;
            }
        }
        let v: f32 = std::str::from_utf8(&b[..end]).ok()?.parse().ok()?;
        self.0 = &b[end..];
        self.separator(true);
        v.is_finite().then_some(v)
    }

    fn length(&mut self) -> Option<Lp> {
        self.number().map(|v| Lp::Len(crate::values::Length::Px(v)))
    }

    fn point(&mut self) -> Option<(Lp, Lp)> {
        Some((self.length()?, self.length()?))
    }

    fn flag(&mut self) -> Option<bool> {
        let v = match self.0.first()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.0 = &self.0[1..];
        self.separator(true);
        Some(v)
    }
}

/// `path()`: SVG path data as the commands of a `shape()`, in px. Data with an error is
/// invalid (CSS Shapes 1 §3.1).
/// Whether `d` is path data without an error.
pub(crate) fn is_path(d: &str) -> bool {
    path_shape(d, false).is_some()
}

fn path_shape(d: &str, evenodd: bool) -> Option<SpecShape> {
    use SpecShapeCommand as C;
    /// What the previous SVG command drew: `S`/`s` reflects only a cubic predecessor and
    /// `T`/`t` only a quadratic one (SVG 2 §9.3.3, §9.3.4).
    #[derive(Clone, Copy, PartialEq)]
    enum Previous {
        Other,
        Cubic,
        Quadratic,
    }
    let zero = Lp::Len(crate::values::Length::Px(0.0));
    let mut data = PathData(d.as_bytes());
    data.separator(false);
    let mut from = None;
    let mut commands = Vec::new();
    let mut previous = Previous::Other;
    while let Some((&letter, rest)) = data.0.split_first() {
        data.0 = rest;
        data.separator(false);
        let to = letter.is_ascii_uppercase();
        let anchor = if to {
            SpecControlFrom::Absolute
        } else {
            SpecControlFrom::FromStart
        };
        let lower = letter.to_ascii_lowercase();
        let mut first = true;
        loop {
            let before = data.0.len();
            let control = |(x, y): (Lp, Lp)| (x, y, anchor);
            let command = match lower {
                b'm' => {
                    previous = Previous::Other;
                    let (x, y) = data.point()?;
                    if from.is_none() {
                        from = Some((x, y));
                        None
                    } else if first {
                        Some(C::Move { to, x, y })
                    } else {
                        Some(C::Line { to, x, y })
                    }
                }
                _ if from.is_none() => return None,
                b'z' => {
                    previous = Previous::Other;
                    Some(C::Close)
                }
                b'l' => {
                    previous = Previous::Other;
                    let (x, y) = data.point()?;
                    Some(C::Line { to, x, y })
                }
                b'h' => {
                    previous = Previous::Other;
                    Some(C::HLine {
                        to,
                        x: data.length()?,
                    })
                }
                b'v' => {
                    previous = Previous::Other;
                    Some(C::VLine {
                        to,
                        y: data.length()?,
                    })
                }
                b'c' | b'q' => {
                    let cubic = lower == b'c';
                    let mut controls = vec![control(data.point()?)];
                    if cubic {
                        controls.push(control(data.point()?));
                    }
                    let (x, y) = data.point()?;
                    previous = if cubic {
                        Previous::Cubic
                    } else {
                        Previous::Quadratic
                    };
                    Some(C::Curve { to, x, y, controls })
                }
                b's' => {
                    let c = control(data.point()?);
                    let (x, y) = data.point()?;
                    let command = if previous == Previous::Cubic {
                        C::Smooth {
                            to,
                            x,
                            y,
                            control: Some(c),
                        }
                    } else {
                        // SVG `S` without a cubic predecessor uses the current point as its
                        // first control point; `0px 0px from start` is that point.
                        C::Curve {
                            to,
                            x,
                            y,
                            controls: vec![
                                (zero.clone(), zero.clone(), SpecControlFrom::FromStart),
                                c,
                            ],
                        }
                    };
                    previous = Previous::Cubic;
                    Some(command)
                }
                b't' => {
                    let (x, y) = data.point()?;
                    let command = if previous == Previous::Quadratic {
                        C::Smooth {
                            to,
                            x,
                            y,
                            control: None,
                        }
                    } else {
                        // SVG `T` without a quadratic predecessor uses the current point as
                        // its control point, which is a straight line.
                        C::Curve {
                            to,
                            x,
                            y,
                            controls: vec![(
                                zero.clone(),
                                zero.clone(),
                                SpecControlFrom::FromStart,
                            )],
                        }
                    };
                    previous = Previous::Quadratic;
                    Some(command)
                }
                b'a' => {
                    previous = Previous::Other;
                    let (rx, ry) = (data.number()?.abs(), data.number()?.abs());
                    let rotate = data.number()?;
                    let (large, clockwise) = (data.flag()?, data.flag()?);
                    let (x, y) = data.point()?;
                    let px = |v| Lp::Len(crate::values::Length::Px(v));
                    Some(C::Arc {
                        to,
                        x,
                        y,
                        rx: px(rx),
                        ry: px(ry),
                        clockwise,
                        large,
                        rotate,
                    })
                }
                _ => return None,
            };
            commands.extend(command);
            if commands.len() > MAX_SHAPE_COMMANDS {
                return None;
            }
            first = false;
            let more = matches!(data.0.first(), Some(b'0'..=b'9' | b'.' | b'+' | b'-'));
            // `z` takes no numbers, and every other command consumed some.
            if !more || data.0.len() == before {
                break;
            }
        }
    }
    Some(SpecShape::Shape {
        evenodd,
        from: from?,
        commands,
    })
}

fn parse_shape(name: &str, inner: &[Token]) -> Option<SpecShape> {
    match name {
        "rect" => rectangle(inner, false),
        "xywh" => rectangle(inner, true),
        "inset" => parse_inset(inner),
        "polygon" => parse_polygon(inner),
        "circle" => {
            let (mut r, at) = radii_and_position(&components(inner)?, 1)?;
            Some(SpecShape::Circle {
                radius: r.pop().unwrap_or(SpecRadius::ClosestSide),
                at,
            })
        }
        "ellipse" => {
            let (r, at) = radii_and_position(&components(inner)?, 2)?;
            let radii = match r.as_slice() {
                [] => (SpecRadius::ClosestSide, SpecRadius::ClosestSide),
                [a, b] => (a.clone(), b.clone()),
                _ => return None,
            };
            Some(SpecShape::Ellipse { radii, at })
        }
        "shape" => parse_shape_function(inner),
        "path" => match inner {
            [Token::String(d)] => path_shape(d, false),
            [Token::Ident(rule), Token::Comma, Token::String(d)] => {
                let evenodd = rule.eq_ignore_ascii_case("evenodd");
                (evenodd || rule.eq_ignore_ascii_case("nonzero")).then(|| path_shape(d, evenodd))?
            }
            _ => None,
        },
        _ => None,
    }
}

/// `clip-path: none | [<basic-shape> || <geometry-box>]`. The outer `None` is invalid, the
/// inner one is `none`.
pub(crate) fn parse_clip_path(toks: &[Token]) -> Option<Option<SpecClipPath>> {
    if let [Token::Ident(i)] = toks
        && i.eq_ignore_ascii_case("none")
    {
        return Some(None);
    }
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    let (mut shape, mut gbox) = (None, None);
    for part in parts {
        if let [Token::Function(name), inner @ .., Token::RParen] = part {
            if shape.is_some() {
                return None;
            }
            shape = Some(parse_shape(&name.to_ascii_lowercase(), inner)?);
        } else {
            if gbox.is_some() {
                return None;
            }
            gbox = Some(geometry_box(part)?);
        }
    }
    Some(Some(SpecClipPath {
        shape,
        geometry_box: gbox.unwrap_or(GeometryBox::BorderBox),
    }))
}

/// `shape-outside: none | [<basic-shape> || <shape-box>] | <image>`. The reference box defaults
/// to `margin-box`. `polygon()` is capped at [`MAX_CLIP_PATH_POINTS`] vertices. An `<image>` is a
/// gradient or a `url()` (`image-set()` and other image functions are invalid).
pub(crate) fn parse_shape_outside(toks: &[Token]) -> Option<Option<SpecShapeOutside>> {
    if let [Token::Ident(i)] = toks
        && i.eq_ignore_ascii_case("none")
    {
        return Some(None);
    }
    // `<image>`: a `url()` or a gradient spanning the whole declaration.
    if let Some((u, end)) = crate::background::url_at(toks, 0)
        && end == toks.len()
    {
        return Some(Some(SpecShapeOutside {
            shape: None,
            reference_box: GeometryBox::MarginBox,
            image: Some(SpecShapeImage::Url(u)),
        }));
    }
    if let Some((g, end)) = crate::gradient::parse_gradient_call(toks, 0)
        && end == toks.len()
    {
        return Some(Some(SpecShapeOutside {
            shape: None,
            reference_box: GeometryBox::MarginBox,
            image: Some(SpecShapeImage::Gradient(g)),
        }));
    }
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    let (mut shape, mut gbox) = (None, None);
    for part in parts {
        if let [Token::Function(name), inner @ .., Token::RParen] = part {
            if shape.is_some() {
                return None;
            }
            shape = Some(parse_shape(&name.to_ascii_lowercase(), inner)?);
        } else {
            if gbox.is_some() {
                return None;
            }
            gbox = Some(shape_box(part)?);
        }
    }
    Some(Some(SpecShapeOutside {
        shape,
        reference_box: gbox.unwrap_or(GeometryBox::MarginBox),
        image: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;
    use crate::values::Length;

    fn toks(s: &str) -> Vec<Token> {
        tokenize(s)
            .into_iter()
            .filter(|t| *t != Token::Whitespace)
            .collect()
    }

    fn parse(s: &str) -> Option<Option<SpecClipPath>> {
        parse_clip_path(&toks(s))
    }

    fn px(v: f32) -> Lp {
        Lp::Len(Length::Px(v))
    }

    fn gbox_of(s: &str) -> GeometryBox {
        parse(s).unwrap().unwrap().geometry_box
    }

    #[test]
    fn none_and_boxes() {
        assert_eq!(parse("none"), Some(None));
        assert_eq!(parse("NONE"), Some(None));
        let b = parse("content-box").unwrap().unwrap();
        assert_eq!((b.shape, b.geometry_box), (None, GeometryBox::ContentBox));
        assert_eq!(gbox_of("margin-box"), GeometryBox::MarginBox);
        assert_eq!(gbox_of("padding-box"), GeometryBox::PaddingBox);
        // The box may come before or after the shape.
        for v in ["circle(5px) padding-box", "padding-box circle(5px)"] {
            let c = parse(v).unwrap().unwrap();
            assert_eq!(c.geometry_box, GeometryBox::PaddingBox, "{v}");
            assert!(c.shape.is_some(), "{v}");
        }
        assert_eq!(gbox_of("circle(5px)"), GeometryBox::BorderBox);
    }

    #[test]
    fn svg_path_data_is_a_shape() {
        let path = parse("path('M1 2 3 4h5v-6.5.5zm1-1Q1 2 3 4t5 6A7 8 9 01 10 11')");
        let shape = parse(
            "shape(from 1px 2px, line to 3px 4px, hline by 5px, vline by -6.5px, vline by 0.5px, \
             close, move by 1px -1px, curve to 3px 4px with 1px 2px, smooth by 5px 6px, \
             arc to 10px 11px of 7px 8px cw small rotate 9deg)",
        );
        assert!(shape.is_some());
        assert_eq!(path, shape);
        assert_eq!(
            parse("path(evenodd, 'M0 0h1')"),
            parse("shape(evenodd from 0px 0px, hline by 1px)")
        );
        assert_eq!(
            parse("circle(5px) fill-box"),
            parse("circle(5px) content-box")
        );
        assert_eq!(parse("view-box"), parse("border-box"));
    }

    #[test]
    fn rejected_values() {
        for v in [
            "url(#a)",
            "url(x.svg) border-box",
            "path()",
            "path('')",
            "path('L10 10')",
            "path('M0 0 L10')",
            "path('M0 0 X1')",
            "path('M0 0 A5 5 0 2 1 9 9')",
            "path(odd, 'M0 0')",
            "border-box content-box",
            "circle(5px) circle(6px)",
            "none border-box",
            "border-box none",
            "auto",
            "rect(0 0 auto)",
            "xywh(0 0 -5px 5px)",
            "inset()",
            "inset(1px 2px 3px 4px 5px)",
            "inset(1px round)",
            "inset(1px round -1px)",
            "inset(red)",
            "inset(1px,2px)",
            "circle(-1px)",
            "circle(5px 6px)",
            "circle(at)",
            "circle(at 1px 2px 3px)",
            "circle(at left 5px right 5px)",
            "circle(closest-side farthest-side)",
            "ellipse(5px)",
            "ellipse(5px 6px 7px)",
            "ellipse(-5px 6px)",
            "polygon()",
            "polygon(0 0,)",
            "polygon(,0 0)",
            "polygon(nonzero)",
            "polygon(nonzero,)",
            "polygon(0 0 1px)",
            "polygon(0)",
            "polygon(evenodd 0 0)",
            "polygon(0 0, 1px)",
        ] {
            assert_eq!(parse(v), None, "{v}");
        }
    }

    #[test]
    fn inset() {
        let c = parse("inset(10px 20% 30px)").unwrap().unwrap();
        assert_eq!(
            c.shape,
            Some(SpecShape::Inset {
                offsets: [px(10.0), Lp::Percent(20.0), px(30.0), Lp::Percent(20.0)],
                radius: None,
            })
        );
        // Negative offsets are valid.
        assert!(parse("inset(-5px)").is_some());
        let r = parse("inset(1px round 2px 3px / 4px)").unwrap().unwrap();
        let Some(SpecShape::Inset {
            radius: Some(r), ..
        }) = r.shape
        else {
            panic!("no radius");
        };
        assert_eq!(r[0], (px(2.0), px(4.0)));
        assert_eq!(r[1], (px(3.0), px(4.0)));
        assert!(parse("inset(calc(1px + 50%) round 5%)").is_some());
    }

    #[test]
    fn circle_and_ellipse() {
        let c = parse("circle()").unwrap().unwrap();
        assert_eq!(
            c.shape,
            Some(SpecShape::Circle {
                radius: SpecRadius::ClosestSide,
                at: center()
            })
        );
        let c = parse("circle(farthest-side at left 10px)")
            .unwrap()
            .unwrap();
        assert_eq!(
            c.shape,
            Some(SpecShape::Circle {
                radius: SpecRadius::FarthestSide,
                at: (Lp::Percent(0.0), px(10.0))
            })
        );
        assert!(parse("circle(at top)").is_some());
        assert!(parse("circle(50% at 20px 30%)").is_some());
        let e = parse("ellipse(10px closest-side at center bottom)")
            .unwrap()
            .unwrap();
        assert_eq!(
            e.shape,
            Some(SpecShape::Ellipse {
                radii: (SpecRadius::Len(px(10.0)), SpecRadius::ClosestSide),
                at: (Lp::Percent(50.0), Lp::Percent(100.0))
            })
        );
        assert!(parse("ellipse()").is_some());
        assert!(parse("ellipse(at 1px 2px)").is_some());
    }

    #[test]
    fn polygon() {
        let c = parse("polygon(evenodd, 0 0, 100% 0, 50% 100%)")
            .unwrap()
            .unwrap();
        let Some(SpecShape::Polygon { evenodd, points }) = c.shape else {
            panic!("no polygon");
        };
        assert!(evenodd);
        assert_eq!(points.len(), 3);
        let c = parse("polygon(nonzero, 0 0)").unwrap().unwrap();
        assert!(matches!(
            c.shape,
            Some(SpecShape::Polygon { evenodd: false, .. })
        ));
        assert!(parse("polygon(0 0, -5px calc(1px + 2%))").is_some());
    }

    #[test]
    fn polygon_point_cap() {
        let pts = |n: usize| vec!["1px 1px"; n].join(",");
        assert!(parse(&format!("polygon({})", pts(MAX_CLIP_PATH_POINTS))).is_some());
        assert_eq!(
            parse(&format!("polygon({})", pts(MAX_CLIP_PATH_POINTS + 1))),
            None
        );
        assert!(parse(&format!("polygon(evenodd,{})", pts(MAX_CLIP_PATH_POINTS))).is_some());
        assert_eq!(
            parse(&format!(
                "polygon(evenodd,{})",
                pts(MAX_CLIP_PATH_POINTS + 1)
            )),
            None
        );
    }

    #[test]
    fn hostile_numbers() {
        for v in [
            "circle(1e999px)",
            "circle(1e999px at 1e999px -1e999px)",
            "inset(1e999px round 1e999px)",
            "inset(-1e999% 1e999%)",
            "polygon(1e999px -1e999px, 1e-999px 0)",
            "ellipse(1e999% 1e-999px)",
            "polygon(calc(1e999px * 1e999) 0, 0 0)",
        ] {
            // Valid or invalid, never a panic.
            let _ = parse(v);
        }
        assert!(parse("circle(1e999px)").is_some());
    }

    #[test]
    fn shape_outside_polygon_fill_rules_and_cap() {
        let pts = |n: usize| vec!["1px 1px"; n].join(",");
        let parse = |s: &str| parse_shape_outside(&toks(s));
        let p = parse(&format!("polygon(evenodd, {})", pts(MAX_CLIP_PATH_POINTS)))
            .unwrap()
            .unwrap();
        assert_eq!(p.reference_box, GeometryBox::MarginBox);
        let Some(SpecShape::Polygon { evenodd, points }) = p.shape else {
            panic!("no polygon");
        };
        assert!(evenodd);
        assert_eq!(points.len(), MAX_CLIP_PATH_POINTS);
        assert_eq!(
            parse(&format!("polygon({})", pts(MAX_CLIP_PATH_POINTS + 1))),
            None
        );
        let p = parse("polygon(nonzero, 0 0, 10px 0, 5px 10px) content-box")
            .unwrap()
            .unwrap();
        assert_eq!(p.reference_box, GeometryBox::ContentBox);
        let Some(SpecShape::Polygon { evenodd, points }) = p.shape else {
            panic!("no polygon");
        };
        assert!(!evenodd);
        assert_eq!(points.len(), 3);
        assert_eq!(points[1], (px(10.0), px(0.0)));
        assert!(parse("polygon(200% -10%, 0 0, 50% 100%)").is_some());
        // Malformed polygons and malformed or combined image shapes are invalid.
        for v in [
            "polygon()",
            "polygon(0 0, 1px)",
            "url(#a) content-box",
            "url(#a) url(#b)",
        ] {
            assert_eq!(parse(v), None, "{v}");
        }
        // An empty URL is valid and never loads (CSS Values 4 §4.5.1).
        let p = parse("url()").unwrap().unwrap();
        assert_eq!(p.image, Some(SpecShapeImage::Url("".into())));
        let p = parse("url(#a)").unwrap().unwrap();
        assert_eq!(p.image, Some(SpecShapeImage::Url("#a".into())));
    }

    #[test]
    fn shape_function_parses_commands() {
        let v = "shape(from 10% 20%, move by 5px 6px, line to right bottom, \
                 hline to 50%, vline by 10px, curve to 80% 90% with 20% 20% / 30% 30% from start, \
                 smooth by 10px 10px with 5px 5px from end, \
                 arc to 100% 100% of 50% 25% cw large rotate 30deg, close)";
        let c = parse(v).unwrap().unwrap();
        assert_eq!(c.geometry_box, GeometryBox::BorderBox);
        let Some(SpecShape::Shape {
            evenodd,
            from,
            commands,
        }) = c.shape
        else {
            panic!("not a shape");
        };
        assert!(!evenodd);
        assert_eq!(from, (Lp::Percent(10.0), Lp::Percent(20.0)));
        assert_eq!(commands.len(), 8);
        assert_eq!(
            commands[0],
            SpecShapeCommand::Move {
                to: false,
                x: px(5.0),
                y: px(6.0)
            }
        );
        assert!(matches!(
            commands[1],
            SpecShapeCommand::Line { to: true, .. }
        ));
        assert_eq!(
            commands[2],
            SpecShapeCommand::HLine {
                to: true,
                x: Lp::Percent(50.0)
            }
        );
        assert_eq!(
            commands[3],
            SpecShapeCommand::VLine {
                to: false,
                y: px(10.0)
            }
        );
        let SpecShapeCommand::Curve { controls, .. } = &commands[4] else {
            panic!("not a curve");
        };
        assert_eq!(controls.len(), 2);
        assert_eq!(controls[0].2, SpecControlFrom::Absolute);
        assert_eq!(controls[1].2, SpecControlFrom::FromStart);
        let SpecShapeCommand::Smooth { control, .. } = &commands[5] else {
            panic!("not a smooth");
        };
        assert_eq!(control.as_ref().unwrap().2, SpecControlFrom::FromEnd);
        assert_eq!(
            commands[6],
            SpecShapeCommand::Arc {
                to: true,
                x: Lp::Percent(100.0),
                y: Lp::Percent(100.0),
                rx: Lp::Percent(50.0),
                ry: Lp::Percent(25.0),
                clockwise: true,
                large: true,
                rotate: 30.0,
            }
        );
        assert_eq!(commands[7], SpecShapeCommand::Close);
        // Fill rules and a reference box are accepted.
        let c = parse("shape(evenodd from center, line by 1px 1px, close) content-box")
            .unwrap()
            .unwrap();
        assert_eq!(c.geometry_box, GeometryBox::ContentBox);
        assert!(matches!(
            c.shape,
            Some(SpecShape::Shape { evenodd: true, .. })
        ));
        let c = parse("shape(nonzero from 0 0, move by 1px 0, close)")
            .unwrap()
            .unwrap();
        assert!(matches!(
            c.shape,
            Some(SpecShape::Shape { evenodd: false, .. })
        ));
    }

    #[test]
    fn shape_function_invalid_values() {
        for v in [
            "shape()",
            "shape(from 0 0)",
            "shape(from 0 0,)",
            "shape(0 0, line by 1px 1px)",
            "shape(from)",
            "shape(from 0 0 1px)",
            "shape(from 0 0, lines by 1px 1px)",
            "shape(from 0 0, line by 1px)",
            "shape(from 0 0, line 1px 1px)",
            "shape(from 0 0, line by left top)",
            "shape(from 0 0, move to 10px 10px 1px)",
            "shape(from 0 0, hline by 2px 3px)",
            "shape(from 0 0, vline to)",
            "shape(from 0 0, hline to 10px 20px)",
            "shape(from 0 0, close now)",
            "shape(from 0 0, curve by 1px 1px)",
            "shape(from 0 0, curve to 1px 1px with)",
            "shape(from 0 0, curve by 1px 1px with 0 0 / 0 0 / 0 0)",
            "shape(from 0 0, curve by 1px 1px with 0 0 /)",
            "shape(from 0 0, smooth by 1px 1px with 0 0 / 1px 1px)",
            "shape(from 0 0, arc to 1px 1px)",
            "shape(from 0 0, arc to 1px 1px of)",
            "shape(from 0 0, arc to 1px 1px of 1px cw cw)",
            "shape(from 0 0, arc to 1px 1px of 1px rotate)",
            "shape(from 0 0, arc to 1px 1px of 1px bogus)",
            "shape(from 0 0, curve by 1px 1px with 0 0 from middle)",
            "shape(from 0 0, line by 1px 1px) shape(from 0 0, line by 1px 1px)",
            "shape(from 0 0, line by 1px 1px) circle(5px)",
        ] {
            assert_eq!(parse(v), None, "{v}");
        }
        let toks = toks("shape(from 0 0, line by 1px 1px, close)");
        assert!(matches!(parse_shape_outside(&toks), Some(Some(_))));
    }

    #[test]
    fn shape_command_cap() {
        let cmds = |n: usize| vec!["line by 1px 1px"; n].join(", ");
        assert!(
            parse(&format!(
                "shape(from 0 0, {}, close)",
                cmds(MAX_SHAPE_COMMANDS - 1)
            ))
            .is_some()
        );
        assert_eq!(
            parse(&format!(
                "shape(from 0 0, {}, close)",
                cmds(MAX_SHAPE_COMMANDS)
            )),
            None
        );
    }

    #[test]
    fn hostile_shape_values_do_not_panic() {
        for v in [
            "shape(from 1e999px -1e999%, line by 1e999px 1e999px)",
            "shape(from 0 0, arc to 10px 10px of 1e999px -1e999px rotate 1e999deg)",
            "shape(from 0 0, curve by 10px 10px with 0 0 from start / 0 0 from end)",
        ] {
            let _ = parse(v);
        }
    }

    #[test]
    fn path_svg_commands_compute_to_shape_commands() {
        for (path, shape) in [
            (
                "path('M1e1 2e1 3e1 4e1 L10 20')",
                "shape(from 10px 20px, line to 30px 40px, line to 10px 20px)",
            ),
            (
                "path('M0,0 l1. 2e0 3 4')",
                "shape(from 0px 0px, line by 1px 2px, line by 3px 4px)",
            ),
            (
                "path('M0 0 H10 20 V5 6 h1 v2')",
                "shape(from 0px 0px, hline to 10px, hline to 20px, vline to 5px, \
                 vline to 6px, hline by 1px, vline by 2px)",
            ),
            (
                "path('M0 0 C1 2 3 4 5 6 7 8 9 10 11 12')",
                "shape(from 0px 0px, curve to 5px 6px with 1px 2px / 3px 4px, \
                 curve to 11px 12px with 7px 8px / 9px 10px)",
            ),
            (
                "path('M0 0 c1 2 3 4 5 6 s7 8 9 10')",
                "shape(from 0px 0px, curve by 5px 6px with 1px 2px from start / 3px 4px from start, \
                 smooth by 9px 10px with 7px 8px from start)",
            ),
            (
                "path('M0 0 Q1 2 3 4 T5 6')",
                "shape(from 0px 0px, curve to 3px 4px with 1px 2px, smooth to 5px 6px)",
            ),
            (
                "path('m0 0 q1 2 3 4 t5 6')",
                "shape(from 0px 0px, curve by 3px 4px with 1px 2px from start, \
                 smooth by 5px 6px)",
            ),
            (
                "path('M0 0 A10 20 30 011e0 0')",
                "shape(from 0px 0px, arc to 1px 0px of 10px 20px cw small rotate 30deg)",
            ),
            (
                "path('M0 0 A-10 -20 30 0 1 2 3')",
                "shape(from 0px 0px, arc to 2px 3px of 10px 20px cw small rotate 30deg)",
            ),
            (
                "path('M0 0 h10 v10 z m5 5 h5')",
                "shape(from 0px 0px, hline by 10px, vline by 10px, close, \
                 move by 5px 5px, hline by 5px)",
            ),
            (
                "path(evenodd, 'M0 0 L10 10')",
                "shape(evenodd from 0 0, line to 10px 10px)",
            ),
        ] {
            assert_eq!(parse(path), parse(shape), "path: {path}");
        }
        // A moveto alone is valid path data with no commands.
        assert!(matches!(
            parse("path('M0 0')").unwrap().unwrap().shape,
            Some(SpecShape::Shape { from, ref commands, .. })
                if from == (px(0.0), px(0.0)) && commands.is_empty()
        ));
    }

    #[test]
    fn path_smooth_reflection_follows_the_matching_predecessor() {
        // `S` after a quadratic uses the current point as its first control point.
        assert_eq!(
            parse("path('M0 0 Q1 2 3 4 S5 6 7 8')"),
            parse(
                "shape(from 0px 0px, curve to 3px 4px with 1px 2px, \
                 curve to 7px 8px with 0px 0px from start / 5px 6px)"
            )
        );
        // `T` after a cubic uses the current point as its control point (a straight line).
        assert_eq!(
            parse("path('M0 0 C1 2 3 4 5 6 T7 8')"),
            parse(
                "shape(from 0px 0px, curve to 5px 6px with 1px 2px / 3px 4px, \
                 curve to 7px 8px with 0px 0px from start)"
            )
        );
        // Relative variants use the same rules.
        assert_eq!(
            parse("path('m0 0 q1 2 3 4 s5 6 7 8')"),
            parse(
                "shape(from 0px 0px, curve by 3px 4px with 1px 2px from start, \
                 curve by 7px 8px with 0px 0px from start / 5px 6px from start)"
            )
        );
        // A smooth command keeps reflecting after another smooth command.
        assert_eq!(
            parse("path('M0 0 C1 2 3 4 5 6 S7 8 9 10 S11 12 13 14')"),
            parse(
                "shape(from 0px 0px, curve to 5px 6px with 1px 2px / 3px 4px, \
                 smooth to 9px 10px with 7px 8px, smooth to 13px 14px with 11px 12px)"
            )
        );
        assert_eq!(
            parse("path('M0 0 Q1 2 3 4 T5 6 T7 8')"),
            parse(
                "shape(from 0px 0px, curve to 3px 4px with 1px 2px, \
                 smooth to 5px 6px, smooth to 7px 8px)"
            )
        );
    }

    #[test]
    fn path_rejects_invalid_data_and_caps_commands() {
        for v in [
            "path()",
            "path('')",
            "path('M')",
            "path('M0')",
            "path('M0 0 L')",
            "path('M0 0 L10')",
            "path('M0 0 1 2 3')",
            "path('L0 0')",
            "path('Z')",
            "path('M0 0 X1 1')",
            "path('M0 0 A5 5 0 2 1 9 9')",
            "path('M0 0 A5 5 0 1 9 9')",
            "path('M0 0 A5 5 0 1 1')",
            "path('M0 0 h')",
            "path('M0 0 c1 2 3 4 5')",
            "path('M0 0 1e999 0')",
            "path(evenodd)",
            "path(odd, 'M0 0')",
        ] {
            assert_eq!(parse(v), None, "{v}");
        }
        // `z` takes no coordinate pairs; a number after it must have a command.
        assert_eq!(parse("path('M0 0 z 1 2')"), None);
        let lines = |n: usize| format!("path('M0 0{}')", " L1 1".repeat(n));
        assert!(parse(&lines(MAX_SHAPE_COMMANDS)).is_some());
        assert_eq!(parse(&lines(MAX_SHAPE_COMMANDS + 1)), None);
        // The same cap applies to `shape-outside`.
        let outside = |s: &str| parse_shape_outside(&toks(s));
        assert!(outside(&lines(MAX_SHAPE_COMMANDS)).is_some());
        assert_eq!(outside(&lines(MAX_SHAPE_COMMANDS + 1)), None);
    }

    #[test]
    fn path_is_validated_for_svg_d_and_shape_outside() {
        assert!(is_path("M0 0L1 1"));
        assert!(is_path("M0 0 L1. 2."));
        assert!(!is_path("L0 0"));
        assert!(!is_path(""));
        let outside = |s: &str| parse_shape_outside(&toks(s));
        assert_eq!(
            outside("path('M0 0 L10 10')"),
            outside("shape(from 0 0, line to 10px 10px)")
        );
        let p = outside("path(evenodd, 'M0 0h10v10h-10z') content-box")
            .unwrap()
            .unwrap();
        assert_eq!(p.reference_box, GeometryBox::ContentBox);
        assert!(matches!(
            p.shape,
            Some(SpecShape::Shape { evenodd: true, .. })
        ));
        assert!(outside("path('L0 0')").is_none());
    }

    #[test]
    fn hostile_path_data_does_not_panic() {
        let cases = [
            "path('M0 0 L1e999999 0')".to_string(),
            "path('M0 0 L1e-999999 0')".to_string(),
            format!("path('M0 0{}')", " 1 2".repeat(10_000)),
            format!("path('M{} 0')", "9".repeat(10_000)),
            format!("path('M0 0{}{}')", ",".repeat(5_000), " ".repeat(5_000)),
            format!("path('M0 0{}')", "z".repeat(5_000)),
            format!("path('M0 0{}')", " h1".repeat(5_000)),
            "path('M0 0 L1 1\0')".to_string(),
            "path('M0 0 L1 1 é')".to_string(),
            "path('M0 0 A0 0 0 0 0 1 1')".to_string(),
            "path('M0 0 A1e30 1e30 1e30 1 1 -1e30 -1e30')".to_string(),
            "path('M0 0 C1 2 3 4 5 6 7 8 9 10')".to_string(),
            "path('M0 0 Q1 2 3 4 T5 6 S7 8 9 10')".to_string(),
        ];
        for v in &cases {
            let _ = parse(v);
        }
    }
}
