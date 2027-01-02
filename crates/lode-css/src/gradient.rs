//! Gradient function parsing (CSS Images 3 §3, Images 4 §3.3) and `background-image` list
//! parsing: `linear-`, `radial-` and `conic-gradient()` and their `repeating-` forms.
//!
//! Tokens are whitespace-free (see [`crate::properties`]). A calculated stop keeps
//! its percentage until the gradient line or radius is known.

use std::sync::Arc;

use crate::calc::{CalcValue, Lin, SCalc, parse_math};
use crate::parser::skip_block;
use crate::tokenizer::{Token, tokenize};
use crate::values::{ColorValue, Ctx, Length, finite, parse_color, parse_length};
use crate::{
    Gradient, GradientDirection, GradientItem, GradientKind, GradientPoint, GradientPosition,
    MAX_BACKGROUND_LAYERS, MAX_GRADIENT_STOPS, RadialExtent, RadialSize,
};

/// A stop or hint position as specified: a length or a percentage.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum SpecPos {
    Len(Length),
    Percent(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecItem {
    Stop {
        color: ColorValue,
        position: Option<StopPosition>,
    },
    Hint(StopPosition),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StopPosition {
    Single(SpecPos),
    Math(SpecAxis),
}

/// One axis of a specified `<position>`: `percent% + len` (`len` negated when the flag is set,
/// for `right 10px` and `bottom 10px`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecAxis {
    pub(crate) percent: f32,
    pub(crate) len: Option<(Length, bool)>,
    /// A second length of a `calc()` position (its percentage is in `percent`), added to `len`.
    pub(crate) lin: Option<Length>,
    /// A math function over lengths that is no sum of two, such as `min(10vw, 40px)`; it takes
    /// the place of `len` and `lin`.
    pub(crate) math: Option<Arc<SCalc>>,
}

impl SpecAxis {
    /// `(percent, px)` with the length resolved.
    pub(crate) fn compute(&self, ctx: &Ctx) -> (f32, f32) {
        if let Some(c) = &self.math {
            return match crate::cascade::resolve_calc(c, ctx) {
                crate::cascade::Resolved::Px(px) => (self.percent, px),
                _ => (self.percent, 0.0),
            };
        }
        let calc = self.lin.map_or(0.0, |l| finite(l.resolve(ctx)));
        let px = self.len.map_or(0.0, |(l, neg)| {
            let v = finite(l.resolve(ctx) + calc);
            if neg { -v } else { v }
        });
        (self.percent, px)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecPoint {
    pub(crate) x: SpecAxis,
    pub(crate) y: SpecAxis,
}

#[derive(Clone, Debug, PartialEq)]
enum SpecSize {
    Extent { circle: bool, extent: RadialExtent },
    Circle(SpecAxis),
    Ellipse(SpecAxis, SpecAxis),
}

#[derive(Clone, Debug, PartialEq)]
enum SpecKind {
    Linear(GradientDirection),
    Radial { size: SpecSize, center: SpecPoint },
    Conic { from: f32, center: SpecPoint },
}

/// A specified gradient function.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecGradient {
    interpolation: Option<crate::GradientInterpolation>,
    kind: SpecKind,
    repeating: bool,
    items: Vec<SpecItem>,
}

impl SpecGradient {
    /// Resolves lengths and `currentcolor` (`color` is the element's computed colour and `dark`
    /// its used colour scheme, for `light-dark()`).
    pub(crate) fn compute(&self, ctx: &Ctx, color: crate::Color, dark: bool) -> Gradient {
        let pos = |p: SpecPos| match p {
            SpecPos::Len(l) => GradientPosition::Px(finite(l.resolve(ctx))),
            SpecPos::Percent(v) => GradientPosition::Percent(v),
        };
        let stop = |p: &StopPosition| match p {
            StopPosition::Single(v) => pos(*v),
            StopPosition::Math(a) => {
                let (pc, px) = a.compute(ctx);
                GradientPosition::Calc(pc, px)
            }
        };
        let radius = |a: &SpecAxis| match a.compute(ctx) {
            (0.0, px) => GradientPosition::Px(px.max(0.0)),
            (percent, 0.0) => GradientPosition::Percent(percent),
            (percent, px) => GradientPosition::Calc(percent, px),
        };
        let point = |p: &SpecPoint| {
            let (x_percent, x_px) = p.x.compute(ctx);
            let (y_percent, y_px) = p.y.compute(ctx);
            GradientPoint {
                x_percent,
                x_px,
                y_percent,
                y_px,
            }
        };
        let kind = match &self.kind {
            SpecKind::Linear(d) => GradientKind::Linear(*d),
            SpecKind::Radial { size, center } => GradientKind::Radial {
                size: match size {
                    SpecSize::Extent { circle, extent } => RadialSize::Extent {
                        circle: *circle,
                        extent: *extent,
                    },
                    SpecSize::Circle(r) => RadialSize::Circle(r.compute(ctx).1.max(0.0)),
                    SpecSize::Ellipse(a, b) => RadialSize::Ellipse(radius(a), radius(b)),
                },
                center: point(center),
            },
            SpecKind::Conic { from, center } => GradientKind::Conic {
                from: *from,
                center: point(center),
            },
        };
        Gradient {
            interpolation: self.interpolation,
            kind,
            repeating: self.repeating,
            items: self
                .items
                .iter()
                .map(|i| match i {
                    SpecItem::Stop { color: c, position } => GradientItem::Stop {
                        color: c.resolve(color, dark),
                        position: position.as_ref().map(stop),
                    },
                    SpecItem::Hint(p) => GradientItem::Hint(stop(p)),
                })
                .collect(),
        }
    }

    /// Whether every length in the gradient is computationally independent (CSS Properties
    /// and Values API 1 §2.1): absolute units or percentages only.
    pub(crate) fn is_absolute(&self) -> bool {
        fn axis_abs(a: &SpecAxis) -> bool {
            a.len.is_none_or(|(l, _)| matches!(l, Length::Px(_)))
                && a.lin.is_none_or(|l| matches!(l, Length::Px(_)))
                && a.math
                    .as_ref()
                    .is_none_or(|c| crate::registered::is_absolute(c))
        }
        fn point_abs(p: &SpecPoint) -> bool {
            axis_abs(&p.x) && axis_abs(&p.y)
        }
        fn pos_abs(p: &StopPosition) -> bool {
            match p {
                StopPosition::Single(SpecPos::Len(l)) => matches!(l, Length::Px(_)),
                StopPosition::Single(SpecPos::Percent(_)) => true,
                StopPosition::Math(a) => axis_abs(a),
            }
        }
        let kind_abs = match &self.kind {
            SpecKind::Linear(_) => true,
            SpecKind::Radial { size, center } => {
                let size_abs = match size {
                    SpecSize::Extent { .. } => true,
                    SpecSize::Circle(a) => axis_abs(a),
                    SpecSize::Ellipse(a, b) => axis_abs(a) && axis_abs(b),
                };
                size_abs && point_abs(center)
            }
            SpecKind::Conic { center, .. } => point_abs(center),
        };
        kind_abs
            && self.items.iter().all(|i| match i {
                SpecItem::Stop { position, .. } => position.as_ref().is_none_or(pos_abs),
                SpecItem::Hint(p) => pos_abs(p),
            })
    }

    /// Canonical computed tokens of the gradient: lengths resolve against `ctx` (with `None`
    /// only absolute lengths and percentages are accepted), colours serialize canonically with
    /// `currentcolor` and deferred colours kept, and the text is the same canonical gradient
    /// the computed-value serializer writes. `None` when a relative length has no context.
    pub(crate) fn canonical_tokens(&self, ctx: Option<&Ctx>) -> Option<Vec<Token>> {
        let zero = Ctx::new(0.0, 0.0, crate::Viewport::default());
        let ctx = match ctx {
            Some(ctx) => ctx,
            None => {
                if !self.is_absolute() {
                    return None;
                }
                &zero
            }
        };
        Some(tokenize(&self.canonical_text(ctx)))
    }

    /// The canonical computed CSS text of the gradient for `ctx`, with `currentcolor` and
    /// deferred colours preserved as canonical tokens.
    fn canonical_text(&self, ctx: &Ctx) -> String {
        let pos = |p: SpecPos| match p {
            SpecPos::Len(l) => GradientPosition::Px(finite(l.resolve(ctx))),
            SpecPos::Percent(v) => GradientPosition::Percent(v),
        };
        let stop = |p: &StopPosition| match p {
            StopPosition::Single(v) => pos(*v),
            StopPosition::Math(a) => {
                let (pc, px) = a.compute(ctx);
                GradientPosition::Calc(pc, px)
            }
        };
        let radius = |a: &SpecAxis| match a.compute(ctx) {
            (0.0, px) => GradientPosition::Px(px.max(0.0)),
            (percent, 0.0) => GradientPosition::Percent(percent),
            (percent, px) => GradientPosition::Calc(percent, px),
        };
        let point = |p: &SpecPoint| {
            let (x_percent, x_px) = p.x.compute(ctx);
            let (y_percent, y_px) = p.y.compute(ctx);
            GradientPoint {
                x_percent,
                x_px,
                y_percent,
                y_px,
            }
        };
        let (kind_name, mut prelude) = match &self.kind {
            SpecKind::Linear(dir) => (
                "linear",
                match *dir {
                    GradientDirection::Angle(180.0) => String::new(),
                    GradientDirection::Angle(a) => {
                        format!("{}deg", crate::computed_value::scalar(a))
                    }
                    GradientDirection::Corner { right, bottom }
                    | GradientDirection::Diagonal { right, bottom } => format!(
                        "to {} {}",
                        if right { "right" } else { "left" },
                        if bottom { "bottom" } else { "top" }
                    ),
                },
            ),
            SpecKind::Radial { size, .. } => (
                "radial",
                crate::computed_value::images::radial(match size {
                    SpecSize::Extent { circle, extent } => RadialSize::Extent {
                        circle: *circle,
                        extent: *extent,
                    },
                    SpecSize::Circle(r) => RadialSize::Circle(r.compute(ctx).1.max(0.0)),
                    SpecSize::Ellipse(a, b) => RadialSize::Ellipse(radius(a), radius(b)),
                }),
            ),
            SpecKind::Conic { from, .. } => (
                "conic",
                if *from == 0.0 {
                    String::new()
                } else {
                    format!("from {}deg", crate::computed_value::scalar(*from))
                },
            ),
        };
        if let SpecKind::Conic { center, .. } | SpecKind::Radial { center, .. } = &self.kind {
            let center = point(center);
            if center != GradientPoint::CENTER {
                if !prelude.is_empty() {
                    prelude.push(' ');
                }
                prelude.push_str(&format!(
                    "at {}",
                    crate::computed_value::images::point(center)
                ));
            }
        }
        if let Some(method) = self.interpolation {
            if !prelude.is_empty() {
                prelude.push(' ');
            }
            prelude.push_str(&method.css());
        }
        let mut args = Vec::new();
        if !prelude.is_empty() {
            args.push(prelude);
        }
        for item in &self.items {
            args.push(match item {
                SpecItem::Hint(p) => crate::computed_value::images::stop(stop(p)),
                SpecItem::Stop { color, position } => {
                    let color_text = match color {
                        ColorValue::Color(c) => crate::computed_value::color(*c),
                        ColorValue::CurrentColor => "currentcolor".to_string(),
                        ColorValue::Deferred(toks) => crate::computed_value::tokens_text(toks),
                    };
                    match position {
                        Some(p) => format!(
                            "{color_text} {}",
                            crate::computed_value::images::stop(stop(p))
                        ),
                        None => color_text,
                    }
                }
            });
        }
        let prefix = if self.repeating { "repeating-" } else { "" };
        format!("{prefix}{kind_name}-gradient({})", args.join(", "))
    }
}

/// Splits `toks` at top-level commas.
pub(crate) fn split_commas(toks: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let (mut start, mut depth) = (0, 0usize);
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::Function(_) | Token::LParen | Token::LBracket | Token::LBrace => depth += 1,
            Token::RParen | Token::RBracket | Token::RBrace => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                out.push(&toks[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&toks[start..]);
    out
}

/// `<angle>` in degrees; unitless `0` is allowed in gradients.
pub(crate) fn parse_angle(tok: &Token) -> Option<f32> {
    match tok {
        Token::Number { value, .. } if *value == 0.0 => Some(0.0),
        Token::Dimension { value, unit, .. } => {
            let per_turn = match unit.to_ascii_lowercase().as_str() {
                "deg" => 360.0,
                "grad" => 400.0,
                "rad" => std::f64::consts::TAU,
                "turn" => 1.0,
                _ => return None,
            };
            Some(finite((value / per_turn * 360.0) as f32))
        }
        _ => None,
    }
}

/// `<angle> | <zero> | to <side-or-corner>` (one comma-separated argument).
fn parse_direction(arg: &[Token]) -> Option<GradientDirection> {
    if let [t] = arg {
        return parse_angle(t).map(GradientDirection::Angle);
    }
    let [Token::Ident(to), rest @ ..] = arg else {
        return None;
    };
    if !to.eq_ignore_ascii_case("to") {
        return None;
    }
    let word = |t: &Token| match t {
        Token::Ident(s) => Some(s.to_ascii_lowercase()),
        _ => None,
    };
    let words: Vec<String> = rest.iter().map(word).collect::<Option<_>>()?;
    let names: Vec<&str> = words.iter().map(String::as_str).collect();
    Some(match names.as_slice() {
        ["top"] => GradientDirection::Angle(0.0),
        ["right"] => GradientDirection::Angle(90.0),
        ["bottom"] => GradientDirection::Angle(180.0),
        ["left"] => GradientDirection::Angle(270.0),
        [a, b] => {
            // One horizontal and one vertical keyword, in either order.
            let (h, v) = match (*a, *b) {
                ("left" | "right", "top" | "bottom") => (*a, *b),
                ("top" | "bottom", "left" | "right") => (*b, *a),
                _ => return None,
            };
            GradientDirection::Corner {
                right: h == "right",
                bottom: v == "bottom",
            }
        }
        _ => return None,
    })
}

pub(crate) fn parse_pos(tok: &Token) -> Option<SpecPos> {
    match tok {
        Token::Percentage(p) => Some(SpecPos::Percent(finite(*p as f32))),
        t => parse_length(t).map(SpecPos::Len),
    }
}

/// A conic stop position: an angle or a percentage, both as a percentage of a full turn.
fn parse_conic_pos(tok: &Token) -> Option<SpecPos> {
    match tok {
        Token::Percentage(p) => Some(SpecPos::Percent(finite(*p as f32))),
        t => parse_angle(t).map(|deg| SpecPos::Percent(finite(deg / 3.6))),
    }
}

fn math_axis(g: &[Token]) -> Option<SpecAxis> {
    let CalcValue::Dim(c) = parse_math(g)? else {
        return None;
    };
    let percent = finite(c.value.pct as f32);
    let math = |c: SCalc| {
        (!c.has_percent() && !c.has_size()).then(|| SpecAxis {
            percent,
            len: None,
            lin: None,
            math: Some(Arc::new(c)),
        })
    };
    if !c.is_plain() {
        return math(c);
    }
    let lens = lin_lengths(&c.value);
    let (len, lin) = match lens.as_slice() {
        [] => (None, None),
        [a] => (Some((*a, false)), None),
        [a, b] => (Some((*a, false)), Some(*b)),
        _ => {
            return math(SCalc::plain(Lin {
                pct: 0.0,
                pct_seen: 0.0,
                ..c.value
            }));
        }
    };
    Some(SpecAxis {
        percent,
        len,
        lin,
        math: None,
    })
}

type PosParser = fn(&[Token]) -> Option<StopPosition>;
fn linear_stop(g: &[Token]) -> Option<StopPosition> {
    match g {
        [t] => parse_pos(t).map(StopPosition::Single),
        _ => math_axis(g).map(StopPosition::Math),
    }
}
fn conic_stop(g: &[Token]) -> Option<StopPosition> {
    if let [t] = g {
        return parse_conic_pos(t).map(StopPosition::Single);
    }
    let pct = match parse_math(g)? {
        CalcValue::Angle(deg) => deg / 3.6,
        CalcValue::Dim(c) => c.percentage()?,
        _ => return None,
    };
    Some(StopPosition::Single(SpecPos::Percent(finite(pct as f32))))
}

/// `<color> <position>{0,2}`, appended to `items` (two positions make two stops).
fn parse_stop(arg: &[Token], items: &mut Vec<SpecItem>, parse_pos: PosParser) -> Option<()> {
    let (color, n) = parse_color(arg)?;
    let positions: Vec<StopPosition> = crate::values::components(&arg[n..])?
        .into_iter()
        .map(parse_pos)
        .collect::<Option<_>>()?;
    match positions.as_slice() {
        [] => items.push(SpecItem::Stop {
            color,
            position: None,
        }),
        [p] => items.push(SpecItem::Stop {
            color,
            position: Some(p.clone()),
        }),
        [a, b] => {
            for p in [a, b] {
                items.push(SpecItem::Stop {
                    color: color.clone(),
                    position: Some(p.clone()),
                });
            }
        }
        _ => return None,
    }
    Some(())
}

/// The colour-stop list: stops and transition hints, at least two stops, no leading, trailing
/// or adjacent hint.
fn parse_stop_list(rest: &[&[Token]], parse_pos: PosParser) -> Option<Vec<SpecItem>> {
    let mut items: Vec<SpecItem> = Vec::new();
    for arg in rest {
        // A lone position is a transition hint (a colour is never one token of those);
        // everything else must be a colour stop.
        if let Some(p) = parse_pos(arg) {
            if !matches!(items.last(), Some(SpecItem::Stop { .. })) {
                return None; // first, or after another hint
            }
            items.push(SpecItem::Hint(p));
        } else {
            parse_stop(arg, &mut items, parse_pos)?;
        }
        if items.len() > 2 * MAX_GRADIENT_STOPS {
            return None;
        }
    }
    let stops = items
        .iter()
        .filter(|i| matches!(i, SpecItem::Stop { .. }))
        .count();
    if !(2..=MAX_GRADIENT_STOPS).contains(&stops) || matches!(items.last(), Some(SpecItem::Hint(_)))
    {
        return None;
    }
    Some(items)
}

/// `linear-gradient(<direction>?, <stops>)`.
fn parse_linear_args(inner: &[Token], repeating: bool) -> Option<SpecGradient> {
    let args = split_commas(inner);
    let first = args.first()?;
    // An argument that starts like a direction is one (and must be valid); otherwise the
    // default `to bottom` applies and every argument is a stop or hint.
    let is_dir = matches!(first.first(), Some(Token::Ident(i)) if i.eq_ignore_ascii_case("to"))
        || matches!(first, [t] if parse_angle(t).is_some());
    let (direction, rest) = if is_dir {
        (parse_direction(first)?, &args[1..])
    } else {
        (GradientDirection::Angle(180.0), &args[..])
    };
    Some(SpecGradient {
        interpolation: None,
        kind: SpecKind::Linear(direction),
        repeating,
        items: parse_stop_list(rest, linear_stop)?,
    })
}

#[derive(Copy, Clone, PartialEq)]
pub(crate) enum Side {
    X,
    Y,
    Either,
}

/// A position keyword: its axis and percentage.
pub(crate) fn position_keyword(t: &Token) -> Option<(Side, f32)> {
    let Token::Ident(i) = t else { return None };
    Some(match i.to_ascii_lowercase().as_str() {
        "left" => (Side::X, 0.0),
        "right" => (Side::X, 100.0),
        "top" => (Side::Y, 0.0),
        "bottom" => (Side::Y, 100.0),
        "center" => (Side::Either, 50.0),
        _ => return None,
    })
}

fn axis_from(p: SpecPos) -> SpecAxis {
    match p {
        SpecPos::Percent(percent) => SpecAxis {
            percent,
            len: None,
            lin: None,
            math: None,
        },
        SpecPos::Len(l) => SpecAxis {
            percent: 0.0,
            len: Some((l, false)),
            lin: None,
            math: None,
        },
    }
}

const CENTER_AXIS: SpecAxis = SpecAxis {
    percent: 50.0,
    len: None,
    lin: None,
    math: None,
};

type AxisItem = (Side, SpecAxis);

/// Puts `x` on the horizontal and `y` on the vertical axis if their keywords allow it.
fn fit(x: &AxisItem, y: &AxisItem) -> Option<SpecPoint> {
    (x.0 != Side::Y && y.0 != Side::X).then(|| SpecPoint {
        x: x.1.clone(),
        y: y.1.clone(),
    })
}

/// The non-percentage terms of `l` as lengths, one per unit.
#[inline(never)]
fn lin_lengths(l: &Lin) -> Vec<Length> {
    let f = |v: f64| finite(v as f32);
    [
        (l.px, Length::Px(f(l.px))),
        (l.em, Length::Em(f(l.em))),
        (l.rem, Length::Rem(f(l.rem))),
        (l.vw, Length::Vw(f(l.vw))),
        (l.vh, Length::Vh(f(l.vh))),
        (l.vmin, Length::Vmin(f(l.vmin))),
        (l.vmax, Length::Vmax(f(l.vmax))),
        (l.ch, Length::Ch(f(l.ch))),
        (l.ex, Length::Ex(f(l.ex))),
        (l.lh, Length::Lh(f(l.lh))),
        (l.rlh, Length::Rlh(f(l.rlh))),
        (l.cqw, Length::Cqw(f(l.cqw))),
        (l.cqh, Length::Cqh(f(l.cqh))),
        (l.cqi, Length::Cqi(f(l.cqi))),
        (l.cqb, Length::Cqb(f(l.cqb))),
        (l.cqmin, Length::Cqmin(f(l.cqmin))),
        (l.cqmax, Length::Cqmax(f(l.cqmax))),
    ]
    .into_iter()
    .filter(|(v, _)| *v != 0.0)
    .map(|(_, l)| l)
    .collect()
}

/// Group by component, keeping math with its edge in the three- and four-value forms.
#[inline(never)]
pub(crate) fn parse_position(toks: &[Token]) -> Option<SpecPoint> {
    let groups = crate::values::components(toks)?;
    let item = |g: &[Token]| -> Option<AxisItem> {
        match g {
            [t] => match position_keyword(t) {
                Some((side, percent)) => Some((
                    side,
                    SpecAxis {
                        percent,
                        len: None,
                        lin: None,
                        math: None,
                    },
                )),
                None => parse_pos(t).map(|p| (Side::Either, axis_from(p))),
            },
            [Token::Function(_), ..] => Some((Side::Either, math_axis(g)?)),
            _ => None,
        }
    };
    match groups.as_slice() {
        [a] => {
            let first = item(a)?;
            let c = (Side::Either, CENTER_AXIS);
            fit(&first, &c).or_else(|| fit(&c, &first))
        }
        [a, b] => {
            let (first, second) = (item(a)?, item(b)?);
            let both_keywords = matches!(a, [t] if position_keyword(t).is_some())
                && matches!(b, [t] if position_keyword(t).is_some());
            fit(&first, &second).or_else(|| {
                if both_keywords {
                    fit(&second, &first)
                } else {
                    None
                }
            })
        }
        [_, _, _] | [_, _, _, _] => {
            let mut parts = groups.iter().copied().peekable();
            let mut edge = || -> Option<AxisItem> {
                let [keyword] = parts.next()? else {
                    return None;
                };
                let (side, base) = position_keyword(keyword)?;
                let mut axis = SpecAxis {
                    percent: base,
                    len: None,
                    lin: None,
                    math: None,
                };
                if let Some(&next) = parts.peek()
                    && !matches!(next,[t] if position_keyword(t).is_some())
                {
                    if side == Side::Either {
                        return None;
                    }
                    axis = item(parts.next()?)?.1;
                    if base != 0.0 {
                        axis.percent = finite(100. - axis.percent);
                        axis.len = axis.len.map(|(l, _)| (l, true));
                        axis.math = axis.math.map(|c| Arc::new(c.neg()));
                    }
                }
                Some((side, axis))
            };
            let (a, b) = (edge()?, edge()?);
            if parts.next().is_some() {
                return None;
            }
            fit(&a, &b).or_else(|| fit(&b, &a))
        }
        _ => None,
    }
}

fn extent_keyword(i: &str) -> Option<RadialExtent> {
    Some(match i {
        "closest-side" => RadialExtent::ClosestSide,
        "farthest-side" => RadialExtent::FarthestSide,
        "closest-corner" => RadialExtent::ClosestCorner,
        "farthest-corner" => RadialExtent::FarthestCorner,
        _ => return None,
    })
}

/// One radius: a length or percentage that is not negative, or a math function (whose negative
/// result counts as zero).
fn radius(part: &[Token]) -> Option<SpecAxis> {
    let [t] = part else {
        return math_axis(part);
    };
    let p = parse_pos(t)?;
    let negative = match p {
        SpecPos::Len(l) => l.is_negative(),
        SpecPos::Percent(v) => v < 0.0,
    };
    (!negative).then(|| axis_from(p))
}

/// `[<ending-shape> || <size>]` of a `radial-gradient()` (CSS Images 3 §3.2).
fn parse_radial_size(toks: &[Token]) -> Option<SpecSize> {
    let mut shape: Option<bool> = None; // Some(true) = circle
    let mut extent = None;
    let mut lens: Vec<SpecAxis> = Vec::new();
    let parts = crate::values::components(toks)?;
    for (n, part) in parts.iter().enumerate() {
        if let [Token::Ident(i)] = part {
            let i = i.to_ascii_lowercase();
            if i == "circle" || i == "ellipse" {
                // The shape is first or last, not between two lengths.
                if shape.replace(i == "circle").is_some() || (n != 0 && n != parts.len() - 1) {
                    return None;
                }
            } else if extent.replace(extent_keyword(&i)?).is_some() {
                return None;
            }
        } else {
            lens.push(radius(part)?);
        }
    }
    if let Some(extent) = extent {
        return lens.is_empty().then_some(SpecSize::Extent {
            circle: shape.unwrap_or(false),
            extent,
        });
    }
    match lens.as_slice() {
        [] => Some(SpecSize::Extent {
            circle: shape.unwrap_or(false),
            extent: RadialExtent::FarthestCorner,
        }),
        [r] if shape != Some(false) => (r.percent == 0.0).then(|| SpecSize::Circle(r.clone())),
        [a, b] if shape != Some(true) => Some(SpecSize::Ellipse(a.clone(), b.clone())),
        _ => None,
    }
}

/// Splits `toks` at the `at` keyword: `(before, Some(position tokens))`.
fn split_at_keyword(toks: &[Token]) -> (&[Token], Option<&[Token]>) {
    match toks
        .iter()
        .position(|t| matches!(t, Token::Ident(i) if i.eq_ignore_ascii_case("at")))
    {
        Some(k) => (&toks[..k], Some(&toks[k + 1..])),
        None => (toks, None),
    }
}

const CENTER_POINT: SpecPoint = SpecPoint {
    x: CENTER_AXIS,
    y: CENTER_AXIS,
};

const DEFAULT_SIZE: SpecSize = SpecSize::Extent {
    circle: false,
    extent: RadialExtent::FarthestCorner,
};

/// `radial-gradient([<shape> || <size>]? [at <position>]?, <stops>)`.
fn parse_radial_args(inner: &[Token], repeating: bool) -> Option<SpecGradient> {
    let args = split_commas(inner);
    let first = args.first()?;
    // The configuration starts with a shape, size or `at`; a colour stop starts with a colour.
    let is_config = matches!(first.first(), Some(Token::Ident(i)) if {
        let i = i.to_ascii_lowercase();
        i == "circle" || i == "ellipse" || i == "at" || extent_keyword(&i).is_some()
    }) || crate::values::components(first)
        .is_some_and(|parts| parts.first().is_some_and(|p| radius(p).is_some()));
    let (size, center, rest) = if is_config {
        let (before, at) = split_at_keyword(first);
        let size = if before.is_empty() {
            DEFAULT_SIZE
        } else {
            parse_radial_size(before)?
        };
        let center = match at {
            Some(p) => parse_position(p)?,
            None => CENTER_POINT,
        };
        (size, center, &args[1..])
    } else {
        (DEFAULT_SIZE, CENTER_POINT, &args[..])
    };
    Some(SpecGradient {
        interpolation: None,
        kind: SpecKind::Radial { size, center },
        repeating,
        items: parse_stop_list(rest, linear_stop)?,
    })
}

/// `conic-gradient([from <angle>]? [at <position>]?, <stops>)`.
fn parse_conic_args(inner: &[Token], repeating: bool) -> Option<SpecGradient> {
    let args = split_commas(inner);
    let first = args.first()?;
    let is_config = matches!(first.first(), Some(Token::Ident(i))
        if i.eq_ignore_ascii_case("from") || i.eq_ignore_ascii_case("at"));
    let (from, center, rest) = if is_config {
        let (before, at) = split_at_keyword(first);
        let from = match before {
            [] => 0.0,
            [Token::Ident(f), angle] if f.eq_ignore_ascii_case("from") => parse_angle(angle)?,
            _ => return None,
        };
        let center = match at {
            Some(p) => parse_position(p)?,
            None => CENTER_POINT,
        };
        (from, center, &args[1..])
    } else {
        (0.0, CENTER_POINT, &args[..])
    };
    Some(SpecGradient {
        interpolation: None,
        kind: SpecKind::Conic { from, center },
        repeating,
        items: parse_stop_list(rest, conic_stop)?,
    })
}

/// `-webkit-linear-gradient([<angle> | <side-or-corner>]?, <stops>)`: the side is where the
/// gradient starts, and the angles go counterclockwise from the right.
fn parse_prefixed_linear(inner: &[Token], repeating: bool) -> Option<SpecGradient> {
    let args = split_commas(inner);
    let first = *args.first()?;
    let to = [&[Token::Ident("to".into())], first].concat();
    let direction = match first {
        [t] if parse_angle(t).is_some() => parse_angle(t).map(|a| 90.0 - a),
        _ => None,
    }
    .map(GradientDirection::Angle)
    .or_else(|| {
        Some(match parse_direction(&to)? {
            GradientDirection::Angle(a) => GradientDirection::Angle((a + 180.0) % 360.0),
            GradientDirection::Corner { right, bottom } => GradientDirection::Corner {
                right: !right,
                bottom: !bottom,
            },
            other => other,
        })
    });
    let stops = if direction.is_some() {
        &args[1..]
    } else {
        &args[..]
    };
    Some(SpecGradient {
        interpolation: None,
        kind: SpecKind::Linear(direction.unwrap_or(GradientDirection::Angle(180.0))),
        repeating,
        items: parse_stop_list(stops, linear_stop)?,
    })
}

/// `-webkit-radial-gradient([<position>,]? [[<shape> || <size>],]? <stops>)`, with `contain`
/// and `cover` as further sizes.
fn parse_prefixed_radial(inner: &[Token], repeating: bool) -> Option<SpecGradient> {
    let args = split_commas(inner);
    let mut rest = &args[..];
    let mut center = CENTER_POINT;
    if let Some(p) = rest.first().and_then(|a| parse_position(a)) {
        center = p;
        rest = &rest[1..];
    }
    let config: Vec<Token> = (rest.first()?.iter())
        .map(|t| match t {
            Token::Ident(i) if i.eq_ignore_ascii_case("contain") => {
                Token::Ident("closest-side".into())
            }
            Token::Ident(i) if i.eq_ignore_ascii_case("cover") => {
                Token::Ident("farthest-corner".into())
            }
            t => t.clone(),
        })
        .collect();
    let mut size = DEFAULT_SIZE;
    if let Some(s) = parse_radial_size(&config) {
        size = s;
        rest = &rest[1..];
    }
    Some(SpecGradient {
        interpolation: None,
        kind: SpecKind::Radial { size, center },
        repeating,
        items: parse_stop_list(rest, linear_stop)?,
    })
}

/// One axis of a point of `-webkit-gradient()`: `(percent, px)`. A number is in px.
fn legacy_axis(t: &Token, low: &str, high: &str) -> Option<(f32, f32)> {
    match t {
        Token::Number { value, .. } => Some((0.0, finite(*value as f32))),
        Token::Percentage(p) => Some((finite(*p as f32), 0.0)),
        Token::Ident(i) if i.eq_ignore_ascii_case(low) => Some((0.0, 0.0)),
        Token::Ident(i) if i.eq_ignore_ascii_case(high) => Some((100.0, 0.0)),
        Token::Ident(i) if i.eq_ignore_ascii_case("center") => Some((50.0, 0.0)),
        _ => None,
    }
}

fn legacy_point(arg: &[Token]) -> Option<[(f32, f32); 2]> {
    let [x, y] = arg else {
        return None;
    };
    Some([
        legacy_axis(x, "left", "right")?,
        legacy_axis(y, "top", "bottom")?,
    ])
}

fn legacy_radius(arg: &[Token]) -> Option<f32> {
    match arg {
        [Token::Number { value, .. }] if *value >= 0.0 => Some(finite(*value as f32)),
        _ => None,
    }
}

/// `from(<color>)`, `to(<color>)` and `color-stop(<number> | <percentage>, <color>)`: the
/// stops as `(offset, color)`, in the order of their offsets.
fn legacy_stops(args: &[&[Token]]) -> Option<Vec<(f32, ColorValue)>> {
    let mut stops = Vec::new();
    for arg in args {
        let [Token::Function(name), inner @ .., Token::RParen] = arg else {
            return None;
        };
        let (offset, color) = match name.to_ascii_lowercase().as_str() {
            "from" => (0.0, inner),
            "to" => (1.0, inner),
            "color-stop" => {
                let offset = match inner.first()? {
                    Token::Number { value, .. } => finite(*value as f32),
                    Token::Percentage(p) => finite(*p as f32 / 100.0),
                    _ => return None,
                };
                if inner.get(1) != Some(&Token::Comma) {
                    return None;
                }
                (offset, &inner[2..])
            }
            _ => return None,
        };
        let (value, used) = parse_color(color)?;
        if used != color.len() {
            return None;
        }
        stops.push((offset, value));
        if stops.len() > MAX_GRADIENT_STOPS {
            return None;
        }
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(stops)
}

/// `-webkit-gradient(linear, <point>, <point>, <stop>#)` and
/// `-webkit-gradient(radial, <point>, <radius>, <point>, <radius>, <stop>#)`, as the standard
/// gradient that paints the same. That takes a horizontal or vertical line or one between two
/// corners, and circles around one centre; anything else is invalid.
#[inline(never)]
fn parse_legacy(inner: &[Token]) -> Option<SpecGradient> {
    let args = split_commas(inner);
    let kind = match args.first()? {
        [Token::Ident(i)] => i.to_ascii_lowercase(),
        _ => return None,
    };
    let calc = |percent: f32, px: f32| {
        StopPosition::Math(SpecAxis {
            percent,
            len: Some((Length::Px(px), false)),
            lin: None,
            math: None,
        })
    };
    let build = |kind: SpecKind,
                 stops: &[&[Token]],
                 at: &dyn Fn(f32) -> StopPosition|
     -> Option<SpecGradient> {
        let mut stops = legacy_stops(stops)?;
        // A lone stop fills the whole box.
        if let [only] = stops.as_slice() {
            let only = only.clone();
            stops.push(only);
        }
        (!stops.is_empty()).then(|| SpecGradient {
            interpolation: None,
            kind,
            repeating: false,
            items: stops
                .into_iter()
                .map(|(t, color)| SpecItem::Stop {
                    color,
                    position: Some(at(t)),
                })
                .collect(),
        })
    };
    match kind.as_str() {
        "linear" => {
            let ([x0, y0], [x1, y1]) = (legacy_point(args.get(1)?)?, legacy_point(args.get(2)?)?);
            let stops = &args[3..];
            let corner = |p: (f32, f32)| p == (0.0, 0.0) || p == (100.0, 0.0);
            // The place of `t` on the line from `a` to `b`, from the far side when `flip`.
            let along = |a: (f32, f32), b: (f32, f32), flip: bool, t: f32| {
                let (p, px) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                if flip {
                    calc(100.0 - p, -px)
                } else {
                    calc(p, px)
                }
            };
            let backwards = |a: (f32, f32), b: (f32, f32)| (b.0, b.1) < (a.0, a.1);
            if x0 == x1 {
                let flip = backwards(y0, y1);
                let kind =
                    SpecKind::Linear(GradientDirection::Angle(if flip { 0.0 } else { 180.0 }));
                build(kind, stops, &|t| along(y0, y1, flip, t))
            } else if y0 == y1 {
                let flip = backwards(x0, x1);
                let angle = if flip { 270.0 } else { 90.0 };
                let kind = SpecKind::Linear(GradientDirection::Angle(angle));
                build(kind, stops, &|t| along(x0, x1, flip, t))
            } else if [x0, x1, y0, y1].into_iter().all(corner) {
                let kind = SpecKind::Linear(GradientDirection::Diagonal {
                    right: x1.0 > x0.0,
                    bottom: y1.0 > y0.0,
                });
                build(kind, stops, &|t| calc(t * 100.0, 0.0))
            } else {
                None
            }
        }
        "radial" => {
            let (c0, r0) = (legacy_point(args.get(1)?)?, legacy_radius(args.get(2)?)?);
            let (c1, r1) = (legacy_point(args.get(3)?)?, legacy_radius(args.get(4)?)?);
            if c0 != c1 {
                return None;
            }
            let axis = |(percent, px): (f32, f32)| SpecAxis {
                percent,
                len: Some((Length::Px(px), false)),
                lin: None,
                math: None,
            };
            let kind = SpecKind::Radial {
                size: SpecSize::Circle(axis((0.0, r1))),
                center: SpecPoint {
                    x: axis(c1[0]),
                    y: axis(c1[1]),
                },
            };
            build(kind, &args[5..], &|t| calc(0.0, r0 + (r1 - r0) * t))
        }
        _ => None,
    }
}

/// Whether `name` is a gradient function this engine implements.
pub(crate) fn is_gradient_function(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "linear-gradient"
            | "radial-gradient"
            | "conic-gradient"
            | "repeating-linear-gradient"
            | "repeating-radial-gradient"
            | "repeating-conic-gradient"
            | "-webkit-gradient"
            | "-webkit-linear-gradient"
            | "-webkit-radial-gradient"
            | "-webkit-repeating-linear-gradient"
            | "-webkit-repeating-radial-gradient"
    )
}

/// Parses the gradient call starting at `toks[i]` (a function token). Returns the gradient and
/// the index after the call; `None` for any other function or an invalid call.
pub(crate) fn parse_gradient_call(toks: &[Token], i: usize) -> Option<(SpecGradient, usize)> {
    let Token::Function(name) = toks.get(i)? else {
        return None;
    };
    let name = name.to_ascii_lowercase();
    let (standard, prefixed) = match name.strip_prefix("-webkit-") {
        Some(k) => (k, true),
        None => (name.as_str(), false),
    };
    let (kind, repeating) = match standard.strip_prefix("repeating-") {
        Some(k) => (k, true),
        None => (standard, false),
    };
    let (end, closed) = skip_block(toks, i);
    let inner = &toks[i + 1..if closed { end - 1 } else { end }];
    // A standalone interpolation clause consumes the prelude comma.
    // Alongside geometry the clause must precede or follow all of it.
    if prefixed {
        let g = match kind {
            "linear-gradient" => parse_prefixed_linear(inner, repeating)?,
            "radial-gradient" => parse_prefixed_radial(inner, repeating)?,
            "gradient" if !repeating => parse_legacy(inner)?,
            _ => return None,
        };
        return Some((g, end));
    }
    let first = split_commas(inner).into_iter().next()?;
    let is_in = |t: &Token| matches!(t,Token::Ident(word) if word.eq_ignore_ascii_case("in"));
    let mut interpolation = None;
    let stripped;
    let mut depth = 0usize;
    let clause = first.iter().position(|t| match t {
        Token::Function(_) | Token::LParen => {
            depth += 1;
            false
        }
        Token::RParen => {
            depth = depth.saturating_sub(1);
            false
        }
        _ => depth == 0 && is_in(t),
    });
    let inner = if let Some(start) = clause {
        let len = if matches!(first.get(start+3),Some(Token::Ident(hue)) if hue.eq_ignore_ascii_case("hue"))
        {
            4
        } else {
            2
        };
        let end = start + len;
        if start != 0 && end != first.len() {
            return None;
        }
        interpolation = Some(crate::GradientInterpolation::parse(first.get(start..end)?)?);
        if start == 0 && end == first.len() {
            inner.get(end + 1..)?
        } else {
            stripped = inner[..start]
                .iter()
                .chain(&inner[end..])
                .cloned()
                .collect::<Vec<_>>();
            &stripped
        }
    } else {
        inner
    };
    let mut g = match kind {
        "linear-gradient" => parse_linear_args(inner, repeating)?,
        "radial-gradient" => parse_radial_args(inner, repeating)?,
        "conic-gradient" => parse_conic_args(inner, repeating)?,
        _ => return None,
    };
    g.interpolation = interpolation;
    Some((g, end))
}

/// `background-image`: `[none | <gradient>]#`. `none` layers are dropped.
pub(crate) fn parse_background_image(toks: &[Token]) -> Option<Vec<Option<SpecGradient>>> {
    let layers = split_commas(toks);
    if layers.len() > MAX_BACKGROUND_LAYERS {
        return None;
    }
    let mut out = Vec::new();
    for layer in layers {
        match layer {
            [Token::Ident(i)] if i.eq_ignore_ascii_case("none") => out.push(None),
            _ => {
                let (g, end) = parse_gradient_call(layer, 0)?;
                if end != layer.len() {
                    return None;
                }
                out.push(Some(g));
            }
        }
    }
    Some(out)
}
