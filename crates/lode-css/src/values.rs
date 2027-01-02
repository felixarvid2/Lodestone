//! Specified-value types and value parsers (lengths, colours).
//!
//! All parsers work on whitespace-free token slices. Lengths accept `px em rem vw vh vmin vmax
//! cqw cqh cqi cqb cqmin cqmax ch ex lh rlh pt pc in cm mm q` and the math functions of
//! [`crate::calc`].

use std::sync::Arc;

use crate::calc::{CalcValue, Lin, SCalc, parse_math};
use crate::color4::{Raw, parse_raw};
use crate::parser::skip_block;
use crate::tokenizer::Token;
use crate::{Color, GenericFamily, font_unit_ratios};

/// What lengths resolve against: the font sizes, the font's `ch` and `ex` and the viewport
/// (in px).
#[derive(Copy, Clone, Debug)]
pub(crate) struct Ctx {
    pub font_size: f32,
    /// Advance of "0" and x-height of the element's first available face, in px.
    pub ch: f32,
    pub ex: f32,
    /// The element's line height in px (its parent's in `font-size` and `line-height`), once
    /// something uses the unit (see [`line_units`]).
    pub lh: f32,
    /// The root element's line height in px (the initial `line-height` line metrics on the root
    /// in its `font-size` and `line-height`, CSS Values 4 §6.1.2), once something uses `rlh`.
    pub rlh: f32,
    pub rem: f32,
    pub vw: f32,
    pub vh: f32,
    /// 1% of the width / height of the nearest eligible query container, in px (the viewport
    /// width / height without one; see [`crate::container`]). Horizontal writing mode only, so
    /// Physical and logical axes can use different ancestors.
    pub cqw: f32,
    pub cqh: f32,
    pub cqi: f32,
    pub cqb: f32,
    /// Device pixels per CSS px, which a computed line width snaps at (a non-finite or
    /// non-positive ratio counts as 1; see [`crate::snap_line_width`]).
    pub dpr: f32,
}

impl Ctx {
    pub(crate) fn new(font_size: f32, rem: f32, vp: crate::Viewport) -> Ctx {
        Ctx::with_font(font_size, rem, vp, GenericFamily::Serif, 400)
    }
    /// A context whose `ch` and `ex` come from the face that `family` and `weight` select.
    pub(crate) fn with_font(
        font_size: f32,
        rem: f32,
        vp: crate::Viewport,
        family: GenericFamily,
        weight: u16,
    ) -> Ctx {
        Ctx::with_ratios(font_size, rem, vp, font_unit_ratios(family, weight))
    }
    /// A context with the given `ch` and `ex` ratios of the element's first available face.
    pub(crate) fn with_ratios(
        font_size: f32,
        rem: f32,
        vp: crate::Viewport,
        r: crate::FontUnitRatios,
    ) -> Ctx {
        Ctx {
            font_size,
            ch: font_size * r.ch,
            ex: font_size * r.ex,
            lh: 0.0,
            rlh: 0.0,
            rem,
            vw: vp.width,
            vh: vp.height,
            cqw: vp.width / 100.0,
            cqh: vp.height / 100.0,
            cqi: vp.width / 100.0,
            cqb: vp.height / 100.0,
            dpr: if vp.device_pixel_ratio.is_finite() && vp.device_pixel_ratio > 0.0 {
                vp.device_pixel_ratio
            } else {
                1.0
            },
        }
    }
    pub(crate) fn with_lh(mut self, lh: f32) -> Ctx {
        self.lh = lh;
        self
    }
    pub(crate) fn with_rlh(mut self, rlh: f32) -> Ctx {
        self.rlh = rlh;
        self
    }
    /// This context with `cq` units resolving against `cq` instead of the viewport.
    pub(crate) fn with_cq(mut self, cq: crate::container::CqUnits) -> Ctx {
        self.cqw = cq.w / 100.0;
        self.cqh = cq.h / 100.0;
        self.cqi = cq.i / 100.0;
        self.cqb = cq.b / 100.0;
        self
    }
}

thread_local! {
    /// Whether a `ch` or `ex` was converted since [`take_font_units`].
    static FONT_UNITS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Records that a `ch` or `ex` was converted: the result depends on the font's metrics.
pub(crate) fn note_font_unit() {
    FONT_UNITS.set(true);
}

/// Whether [`note_font_unit`] was called on this thread since the last call.
pub(crate) fn take_font_units() -> bool {
    FONT_UNITS.replace(false)
}

/// Whether a style sheet or an attribute has used `lh`: the line height that `normal` gives needs
/// the face of the element, which costs a lookup for every element.
static LINE_UNITS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn note_line_unit() {
    LINE_UNITS.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn line_units() -> bool {
    LINE_UNITS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A length whose conversion to px may depend on font sizes and the viewport.
///
/// `ch` and `ex` scale with the metrics of the element's first available face; the ratios are
/// the constants of [`font_unit_ratios`] (this crate must not depend on `lode-text`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Length {
    Px(f32),
    Em(f32),
    Rem(f32),
    Ch(f32),
    Ex(f32),
    /// The line height of the element.
    Lh(f32),
    /// The line height of the root element (the initial `line-height` on the root itself).
    Rlh(f32),
    /// 1% of the viewport width / height / smaller side / larger side. The small, large and
    /// dynamic viewports (`svh`, `lvh`, `dvh`, ...) are the same viewport here: no browser
    /// interface grows or shrinks over the page. `vi`/`vb` parse as `vw`/`vh` (horizontal
    /// writing mode only).
    Vw(f32),
    Vh(f32),
    Vmin(f32),
    Vmax(f32),
    /// 1% of the query container's width / height / smaller side / larger side and logical axes.
    Cqw(f32),
    Cqh(f32),
    Cqi(f32),
    Cqb(f32),
    Cqmin(f32),
    Cqmax(f32),
}

impl Length {
    pub(crate) fn resolve(self, ctx: &Ctx) -> f32 {
        match self {
            Length::Px(v) => v,
            Length::Em(v) => v * ctx.font_size,
            Length::Rem(v) => v * ctx.rem,
            Length::Ch(v) => {
                note_font_unit();
                v * ctx.ch
            }
            Length::Ex(v) => {
                note_font_unit();
                v * ctx.ex
            }
            Length::Lh(v) => {
                note_font_unit();
                v * ctx.lh
            }
            Length::Rlh(v) => {
                note_font_unit();
                v * ctx.rlh
            }
            Length::Vw(v) => v * ctx.vw / 100.0,
            Length::Vh(v) => v * ctx.vh / 100.0,
            Length::Vmin(v) => v * ctx.vw.min(ctx.vh) / 100.0,
            Length::Vmax(v) => v * ctx.vw.max(ctx.vh) / 100.0,
            Length::Cqw(v) => v * ctx.cqw,
            Length::Cqh(v) => v * ctx.cqh,
            Length::Cqi(v) => v * ctx.cqi,
            Length::Cqb(v) => v * ctx.cqb,
            Length::Cqmin(v) => v * ctx.cqi.min(ctx.cqb),
            Length::Cqmax(v) => v * ctx.cqi.max(ctx.cqb),
        }
    }
    pub(crate) fn is_zero(self) -> bool {
        match self {
            Length::Px(v)
            | Length::Em(v)
            | Length::Rem(v)
            | Length::Ch(v)
            | Length::Ex(v)
            | Length::Lh(v)
            | Length::Rlh(v)
            | Length::Vw(v)
            | Length::Vh(v)
            | Length::Vmin(v)
            | Length::Vmax(v)
            | Length::Cqw(v)
            | Length::Cqh(v)
            | Length::Cqi(v)
            | Length::Cqb(v)
            | Length::Cqmin(v)
            | Length::Cqmax(v) => v == 0.0,
        }
    }
    pub(crate) fn is_negative(self) -> bool {
        match self {
            Length::Px(v)
            | Length::Em(v)
            | Length::Rem(v)
            | Length::Ch(v)
            | Length::Ex(v)
            | Length::Lh(v)
            | Length::Rlh(v)
            | Length::Vw(v)
            | Length::Vh(v)
            | Length::Vmin(v)
            | Length::Vmax(v)
            | Length::Cqw(v)
            | Length::Cqh(v)
            | Length::Cqi(v)
            | Length::Cqb(v)
            | Length::Cqmin(v)
            | Length::Cqmax(v) => v < 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lp {
    Len(Length),
    Percent(f32),
    /// A `calc()` that is not a single unit (see [`crate::calc`]).
    Calc(Arc<SCalc>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lpa {
    Len(Length),
    Percent(f32),
    Calc(Arc<SCalc>),
    Auto,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ColorValue {
    Color(Color),
    CurrentColor,
    /// A colour whose value depends on the element: a relative colour whose origin is
    /// `currentcolor` (`rgb(from currentcolor r g b)`), or a colour that contains
    /// `light-dark()`. The tokens of the function, resolved at computed-value time against
    /// the element's `color` (`current`) and used colour scheme (`dark`).
    Deferred(Arc<Vec<Token>>),
}

impl ColorValue {
    /// The colour for an element whose own `color` is `current` and whose used colour scheme is
    /// dark iff `dark` (see [`crate::ColorScheme::uses_dark`]).
    pub(crate) fn resolve(&self, current: Color, dark: bool) -> Color {
        match self {
            ColorValue::Color(c) => *c,
            ColorValue::CurrentColor => current,
            ColorValue::Deferred(toks) => {
                match crate::color4::resolve_deferred(
                    toks,
                    [current.r, current.g, current.b, current.a],
                    dark,
                ) {
                    Some([r, g, b, a]) => Color { r, g, b, a },
                    None => Color::TRANSPARENT,
                }
            }
        }
    }
}

/// `v` made finite: NaN becomes 0 and infinities the largest finite `f32`. Specified values
/// stay finite even when unit conversion overflows (`3e38in`); the cascade clamps computed
/// values to their real ranges.
pub(crate) fn finite(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-f32::MAX, f32::MAX)
    }
}

/// `value` of `unit` as a linear combination, for `calc()`.
pub(crate) fn unit_lin(v: f64, unit: &str) -> Option<Lin> {
    let px = |k: f64| Lin {
        px: v * k,
        ..Lin::default()
    };
    Some(match unit {
        "px" => px(1.0),
        "pt" => px(4.0 / 3.0),
        "pc" => px(16.0),
        "in" => px(96.0),
        "cm" => px(96.0 / 2.54),
        "mm" => px(96.0 / 25.4),
        "q" => px(96.0 / 101.6),
        "em" => Lin {
            em: v,
            ..Lin::default()
        },
        "ch" => Lin {
            ch: v,
            ..Lin::default()
        },
        "ex" => Lin {
            ex: v,
            ..Lin::default()
        },
        "lh" => {
            note_line_unit();
            Lin {
                lh: v,
                ..Lin::default()
            }
        }
        "rlh" => {
            note_line_unit();
            Lin {
                rlh: v,
                ..Lin::default()
            }
        }
        "rem" => Lin {
            rem: v,
            ..Lin::default()
        },
        "vw" | "svw" | "lvw" | "dvw" | "vi" | "svi" | "lvi" | "dvi" => Lin {
            vw: v,
            ..Lin::default()
        },
        "vh" | "svh" | "lvh" | "dvh" | "vb" | "svb" | "lvb" | "dvb" => Lin {
            vh: v,
            ..Lin::default()
        },
        "vmin" | "svmin" | "lvmin" | "dvmin" => Lin {
            vmin: v,
            ..Lin::default()
        },
        "vmax" | "svmax" | "lvmax" | "dvmax" => Lin {
            vmax: v,
            ..Lin::default()
        },
        "cqw" => Lin {
            cqw: v,
            ..Lin::default()
        },
        "cqi" => Lin {
            cqi: v,
            ..Lin::default()
        },
        "cqb" => Lin {
            cqb: v,
            ..Lin::default()
        },
        "cqh" => Lin {
            cqh: v,
            ..Lin::default()
        },
        "cqmin" => Lin {
            cqmin: v,
            ..Lin::default()
        },
        "cqmax" => Lin {
            cqmax: v,
            ..Lin::default()
        },
        _ => return None,
    })
}

/// Parses one token as a length. Unitless `0` is accepted; other unitless numbers are not.
pub(crate) fn parse_length(tok: &Token) -> Option<Length> {
    match tok {
        Token::Number { value, .. } if *value == 0.0 => Some(Length::Px(0.0)),
        Token::Dimension { value, unit, .. } => {
            let v = finite(*value as f32);
            Some(match unit.to_ascii_lowercase().as_str() {
                "px" => Length::Px(v),
                "em" => Length::Em(v),
                "rem" => Length::Rem(v),
                "vw" | "svw" | "lvw" | "dvw" | "vi" | "svi" | "lvi" | "dvi" => Length::Vw(v),
                "vh" | "svh" | "lvh" | "dvh" | "vb" | "svb" | "lvb" | "dvb" => Length::Vh(v),
                "vmin" | "svmin" | "lvmin" | "dvmin" => Length::Vmin(v),
                "vmax" | "svmax" | "lvmax" | "dvmax" => Length::Vmax(v),
                "cqw" => Length::Cqw(v),
                "cqi" => Length::Cqi(v),
                "cqb" => Length::Cqb(v),
                "cqh" => Length::Cqh(v),
                "cqmin" => Length::Cqmin(v),
                "cqmax" => Length::Cqmax(v),
                "ch" => Length::Ch(v),
                "ex" => Length::Ex(v),
                "lh" => {
                    note_line_unit();
                    Length::Lh(v)
                }
                "rlh" => {
                    note_line_unit();
                    Length::Rlh(v)
                }
                "pt" => Length::Px(finite(v * 4.0 / 3.0)),
                "pc" => Length::Px(finite(v * 16.0)),
                "in" => Length::Px(finite(v * 96.0)),
                "cm" => Length::Px(finite(v * 96.0 / 2.54)),
                "mm" => Length::Px(finite(v * 96.0 / 25.4)),
                "q" => Length::Px(finite(v * 96.0 / 101.6)),
                _ => return None,
            })
        }
        _ => None,
    }
}

/// A reduced `calc()` as a plain length, percentage or (when it is more) [`Lp::Calc`].
fn lp_from_calc(c: SCalc) -> Lp {
    let f = |v: f64| finite(v as f32);
    match c.single_unit() {
        Some((0, v)) => Lp::Len(Length::Px(f(v))),
        Some((1, v)) => Lp::Len(Length::Em(f(v))),
        Some((2, v)) => Lp::Len(Length::Rem(f(v))),
        Some((3, v)) => Lp::Len(Length::Vw(f(v))),
        Some((4, v)) => Lp::Len(Length::Vh(f(v))),
        Some((5, v)) => Lp::Len(Length::Vmin(f(v))),
        Some((6, v)) => Lp::Len(Length::Vmax(f(v))),
        Some((14, v)) => Lp::Len(Length::Cqi(f(v))),
        Some((15, v)) => Lp::Len(Length::Cqb(f(v))),
        Some((10, v)) => Lp::Len(Length::Cqw(f(v))),
        Some((11, v)) => Lp::Len(Length::Cqh(f(v))),
        Some((12, v)) => Lp::Len(Length::Cqmin(f(v))),
        Some((13, v)) => Lp::Len(Length::Cqmax(f(v))),
        Some((8, v)) => Lp::Len(Length::Ch(f(v))),
        Some((9, v)) => Lp::Len(Length::Ex(f(v))),
        Some((16, v)) => Lp::Len(Length::Lh(f(v))),
        Some((17, v)) => Lp::Len(Length::Rlh(f(v))),
        Some((_, v)) => Lp::Percent(f(v)),
        None => Lp::Calc(Arc::new(c)),
    }
}

/// Parses a `calc()`-family call spanning all of `toks` as a length-percentage. A bare number
/// is not a length. Percentages are rejected unless `allow_percent`.
pub(crate) fn parse_calc_lp(toks: &[Token], allow_percent: bool) -> Option<Lp> {
    match parse_math(toks)? {
        CalcValue::Dim(c) if allow_percent || !c.has_percent() => Some(lp_from_calc(c)),
        _ => None,
    }
}

/// [`parse_calc_lp`] in a sizing, margin or inset property or an anchor fallback, where
/// anchor terms (`anchor-size()`, and `anchor()` in inset properties) are allowed
/// (CSS Anchor Positioning 1 §3.1, §5.1). `anchor_depth` is the number of enclosing anchor
/// functions.
pub(crate) fn parse_calc_lp_anchored(
    toks: &[Token],
    allow_percent: bool,
    allow_anchor: bool,
    allow_negative: bool,
    anchor_depth: usize,
) -> Option<Lp> {
    match crate::calc::parse_math_with_anchors(toks, allow_anchor, allow_negative, anchor_depth)? {
        CalcValue::Dim(c) if allow_percent || !c.has_percent() => Some(lp_from_calc(c)),
        _ => None,
    }
}

/// [`parse_lp`] with anchor terms allowed inside math functions.
pub(crate) fn parse_lp_anchored(
    toks: &[Token],
    allow_anchor: bool,
    allow_negative: bool,
) -> Option<Lp> {
    parse_lp_anchored_ctx(toks, allow_anchor, allow_negative, 0)
}

/// [`parse_lp_anchored`] at anchor-function nesting depth `anchor_depth`.
pub(crate) fn parse_lp_anchored_ctx(
    toks: &[Token],
    allow_anchor: bool,
    allow_negative: bool,
    anchor_depth: usize,
) -> Option<Lp> {
    if toks.len() == 1 {
        return parse_lp(toks, allow_negative);
    }
    parse_calc_lp_anchored(toks, true, allow_anchor, allow_negative, anchor_depth)
}

/// [`parse_lpa`] with anchor terms allowed inside math functions.
pub(crate) fn parse_lpa_anchored(
    toks: &[Token],
    allow_anchor: bool,
    allow_negative: bool,
) -> Option<Lpa> {
    if let [Token::Ident(i)] = toks {
        return i.eq_ignore_ascii_case("auto").then_some(Lpa::Auto);
    }
    Some(
        match parse_lp_anchored(toks, allow_anchor, allow_negative)? {
            Lp::Len(l) => Lpa::Len(l),
            Lp::Percent(p) => Lpa::Percent(p),
            Lp::Calc(c) => Lpa::Calc(c),
        },
    )
}

/// Parses a `calc()`-family call spanning all of `toks` as a number.
pub(crate) fn parse_calc_number(toks: &[Token]) -> Option<f32> {
    match parse_math(toks)? {
        CalcValue::Number(n) => Some(finite(n as f32)),
        _ => None,
    }
}

/// A specified `<number>`: a value known at parse time, or a calculation over relative units
/// whose value is resolved at computed-value time with the element's [`Ctx`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecNumber {
    Known(f64),
    Deferred(std::sync::Arc<SCalc>),
    /// A deferred expression whose percentages are a factor (0.5 for `50%`), such as the value
    /// of `scale()`.
    DeferredPercent(std::sync::Arc<SCalc>),
}

impl SpecNumber {
    pub(crate) fn known(v: f32) -> Self {
        SpecNumber::Known(f64::from(v))
    }

    /// A math function that evaluates to a `<number>`: its value when known, otherwise the
    /// expression kept for computed-value time.
    pub(crate) fn from_math(toks: &[Token]) -> Option<Self> {
        match parse_math(toks)? {
            CalcValue::Number(n) => Some(SpecNumber::Known(n)),
            CalcValue::Later(c, crate::calc::Kind::Length(0)) => {
                Some(SpecNumber::Deferred(std::sync::Arc::new(c)))
            }
            _ => None,
        }
    }

    /// The number in f64 (`None` when it cannot be evaluated). Percentages resolve against 0:
    /// properties that take a number have no percentage basis.
    pub(crate) fn resolve_f64(&self, ctx: &Ctx) -> Option<f64> {
        match self {
            SpecNumber::Known(v) => Some(*v),
            SpecNumber::Deferred(c) => crate::cascade::scalc_f64(c, ctx, Some(0.0)),
            SpecNumber::DeferredPercent(c) => {
                crate::cascade::scalc_f64(c, ctx, Some(100.0)).map(|v| v / 100.0)
            }
        }
    }

    /// The number, with NaN becoming 0 and infinities clamping to the largest `f32`.
    pub(crate) fn resolve(&self, ctx: &Ctx) -> f32 {
        finite(self.resolve_f64(ctx).unwrap_or(0.0) as f32)
    }
}

/// A `<number>` or `<percentage>`: a single token or a math function; a percentage is divided
/// by 100.
pub(crate) fn parse_number_percent_spec(toks: &[Token]) -> Option<SpecNumber> {
    match toks {
        [Token::Number { value, .. }] => Some(SpecNumber::Known(*value)),
        [Token::Percentage(p)] => Some(SpecNumber::Known(*p / 100.0)),
        _ => match parse_math(toks)? {
            CalcValue::Number(n) => Some(SpecNumber::Known(n)),
            CalcValue::Later(c, crate::calc::Kind::Length(0)) => {
                Some(SpecNumber::Deferred(std::sync::Arc::new(c)))
            }
            CalcValue::Dim(c) if c.is_plain() => {
                c.percentage().map(|p| SpecNumber::Known(p / 100.0))
            }
            // Only a pure percentage expression: a length term such as `calc(50% + 1em)`
            // is a `<length-percentage>`, not a `<number> | <percentage>`.
            CalcValue::Dim(c) if c.pct_only => {
                Some(SpecNumber::DeferredPercent(std::sync::Arc::new(c)))
            }
            _ => None,
        },
    }
}

/// A `<time>` in seconds: a dimension token, or a math function over times. Times in a math
/// function count in degrees before units resolve, as in [`crate::fold::seconds`].
pub(crate) fn parse_time_spec(toks: &[Token]) -> Option<SpecNumber> {
    if let [Token::Dimension { value, unit, .. }] = toks {
        return match unit.to_ascii_lowercase().as_str() {
            "s" => Some(SpecNumber::Known(*value)),
            "ms" => Some(SpecNumber::Known(*value / 1000.0)),
            _ => None,
        };
    }
    if !matches!(toks.first(), Some(Token::Function(_))) {
        return None;
    }
    let mut any = false;
    let mut mapped = Vec::with_capacity(toks.len());
    for t in toks {
        match t {
            Token::Dimension { value, unit, .. } => {
                match unit.to_ascii_lowercase().as_str() {
                    "s" => {
                        any = true;
                        mapped.push(Token::Dimension {
                            value: *value,
                            is_int: false,
                            unit: "deg".into(),
                        });
                    }
                    "ms" => {
                        any = true;
                        mapped.push(Token::Dimension {
                            value: *value / 1000.0,
                            is_int: false,
                            unit: "deg".into(),
                        });
                    }
                    // Other dimensions may appear inside `sign()` and similar functions.
                    _ => mapped.push(t.clone()),
                }
            }
            t => mapped.push(t.clone()),
        }
    }
    if !any {
        return None;
    }
    match parse_math(&mapped)? {
        CalcValue::Angle(v) => Some(SpecNumber::Known(v)),
        CalcValue::Later(c, crate::calc::Kind::Angle) => {
            Some(SpecNumber::Deferred(std::sync::Arc::new(c)))
        }
        _ => None,
    }
}

/// Parses a length-percentage that spans all of `toks`.
pub(crate) fn parse_lp(toks: &[Token], allow_negative: bool) -> Option<Lp> {
    let [tok] = toks else {
        return parse_calc_lp(toks, true);
    };
    let v = match tok {
        Token::Percentage(p) => Lp::Percent(finite(*p as f32)),
        t => Lp::Len(parse_length(t)?),
    };
    let neg = match v {
        Lp::Percent(p) => p < 0.0,
        Lp::Len(l) => l.is_negative(),
        Lp::Calc(_) => false,
    };
    if neg && !allow_negative {
        None
    } else {
        Some(v)
    }
}

/// Parses a `<length>` (no percentages) that spans all of `toks`; negative values are allowed
/// when `allow_negative`. A `calc()` that mixes in a percentage is rejected.
pub(crate) fn parse_length_only(toks: &[Token], allow_negative: bool) -> Option<Lp> {
    let [tok] = toks else {
        return parse_calc_lp(toks, false);
    };
    let l = parse_length(tok)?;
    if l.is_negative() && !allow_negative {
        None
    } else {
        Some(Lp::Len(l))
    }
}

pub(crate) fn parse_lpa(toks: &[Token], allow_negative: bool) -> Option<Lpa> {
    if let [Token::Ident(i)] = toks {
        return i.eq_ignore_ascii_case("auto").then_some(Lpa::Auto);
    }
    Some(match parse_lp(toks, allow_negative)? {
        Lp::Len(l) => Lpa::Len(l),
        Lp::Percent(p) => Lpa::Percent(p),
        Lp::Calc(c) => Lpa::Calc(c),
    })
}

/// Splits a value into its space-separated components: single tokens or whole `(...)` /
/// `function(...)` groups. `None` when a group is not closed.
pub(crate) fn components(toks: &[Token]) -> Option<Vec<&[Token]>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let end = if matches!(toks[i], Token::Function(_) | Token::LParen) {
            let (end, closed) = skip_block(toks, i);
            if !closed {
                return None;
            }
            end
        } else {
            i + 1
        };
        out.push(&toks[i..end]);
        i = end;
    }
    Some(out)
}

const NAMED_COLORS: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("grey", 0x808080),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
pub(crate) fn named_color_count() -> usize {
    NAMED_COLORS.len()
}

/// CSS Color 4 §6.2–3. Each entry has fixed light and dark values, independent of OS settings.
const SYSTEM_COLORS: &[(&str, u32, u32)] = &[
    ("accentcolor", 0x3584e4, 0x8ab4f8),
    ("accentcolortext", 0xffffff, 0x101010),
    ("activetext", 0xff0000, 0xff8080),
    ("buttonborder", 0x767676, 0xaaaaaa),
    ("buttonface", 0xefefef, 0x555555),
    ("buttontext", 0x000000, 0xffffff),
    ("canvas", 0xffffff, 0x121212),
    ("canvastext", 0x000000, 0xffffff),
    ("field", 0xffffff, 0x3b3b3b),
    ("fieldtext", 0x000000, 0xffffff),
    ("graytext", 0x808080, 0xaaaaaa),
    ("highlight", 0xb5d5ff, 0x264f78),
    ("highlighttext", 0x000000, 0xffffff),
    ("linktext", 0x0000ee, 0x9e9eff),
    ("mark", 0xffff00, 0xffff00),
    ("marktext", 0x000000, 0x000000),
    ("selecteditem", 0xb5d5ff, 0x264f78),
    ("selecteditemtext", 0x000000, 0xffffff),
    ("visitedtext", 0x551a8b, 0xd0adf0),
    // `outline: auto 5px -webkit-focus-ring-color`, in style sheets that keep the default ring.
    ("-webkit-focus-ring-color", 0x101010, 0xffffff),
    ("-webkit-link", 0x0000ee, 0x9e9eff),
    // Deprecated: same as the system colour named in the comment.
    ("activeborder", 0x767676, 0xaaaaaa),        // ButtonBorder
    ("activecaption", 0xffffff, 0x121212),       // Canvas
    ("appworkspace", 0xffffff, 0x121212),        // Canvas
    ("background", 0xffffff, 0x121212),          // Canvas
    ("buttonhighlight", 0xefefef, 0x555555),     // ButtonFace
    ("buttonshadow", 0xefefef, 0x555555),        // ButtonFace
    ("captiontext", 0x000000, 0xffffff),         // CanvasText
    ("inactiveborder", 0x767676, 0xaaaaaa),      // ButtonBorder
    ("inactivecaption", 0xffffff, 0x121212),     // Canvas
    ("inactivecaptiontext", 0x808080, 0xaaaaaa), // GrayText
    ("infobackground", 0xffffff, 0x121212),      // Canvas
    ("infotext", 0x000000, 0xffffff),            // CanvasText
    ("menu", 0xffffff, 0x121212),                // Canvas
    ("menutext", 0x000000, 0xffffff),            // CanvasText
    ("scrollbar", 0xffffff, 0x121212),           // Canvas
    ("threeddarkshadow", 0x767676, 0xaaaaaa),    // ButtonBorder
    ("threedface", 0xefefef, 0x555555),          // ButtonFace
    ("threedhighlight", 0x767676, 0xaaaaaa),     // ButtonBorder
    ("threedlightshadow", 0x767676, 0xaaaaaa),   // ButtonBorder
    ("threedshadow", 0x767676, 0xaaaaaa),        // ButtonBorder
    ("window", 0xffffff, 0x121212),              // Canvas
    ("windowframe", 0x767676, 0xaaaaaa),         // ButtonBorder
    ("windowtext", 0x000000, 0xffffff),          // CanvasText
];

pub(crate) fn system_color(name: &str, dark: bool) -> Option<Color> {
    let &(_, light, night) = SYSTEM_COLORS
        .iter()
        .find(|(n, _, _)| n.eq_ignore_ascii_case(name))?;
    let [_, r, g, b] = if dark { night } else { light }.to_be_bytes();
    Some(Color::rgb(r, g, b))
}

pub(crate) fn named_color(name: &str) -> Option<Color> {
    if let Some(c) = system_color(name, false) {
        return Some(c);
    }
    let lower = name.to_ascii_lowercase();
    NAMED_COLORS
        .iter()
        .find(|(n, _)| *n == lower)
        .map(|&(_, v)| {
            Color::rgb(
                ((v >> 16) & 0xff) as u8,
                ((v >> 8) & 0xff) as u8,
                (v & 0xff) as u8,
            )
        })
}

fn parse_hex(s: &str) -> Option<Color> {
    if !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let d: Vec<u8> = s
        .chars()
        .filter_map(|c| c.to_digit(16))
        .map(|d| d as u8)
        .collect();
    let (r, g, b, a) = match d.len() {
        3 => (d[0] * 17, d[1] * 17, d[2] * 17, 255),
        4 => (d[0] * 17, d[1] * 17, d[2] * 17, d[3] * 17),
        6 => (d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], 255),
        8 => (
            d[0] * 16 + d[1],
            d[2] * 16 + d[3],
            d[4] * 16 + d[5],
            d[6] * 16 + d[7],
        ),
        _ => return None,
    };
    Some(Color { r, g, b, a })
}

fn clamp_u8(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

fn parse_alpha(tok: &Token) -> Option<u8> {
    match tok {
        Token::Number { value, .. } => Some(clamp_u8(value.clamp(0.0, 1.0) * 255.0)),
        Token::Percentage(p) => Some(clamp_u8(p.clamp(0.0, 100.0) / 100.0 * 255.0)),
        _ => None,
    }
}

fn hue_to_rgb(t1: f64, t2: f64, mut h: f64) -> f64 {
    if h < 0.0 {
        h += 1.0;
    }
    if h > 1.0 {
        h -= 1.0;
    }
    if h * 6.0 < 1.0 {
        t1 + (t2 - t1) * h * 6.0
    } else if h * 2.0 < 1.0 {
        t2
    } else if h * 3.0 < 2.0 {
        t1 + (t2 - t1) * (2.0 / 3.0 - h) * 6.0
    } else {
        t1
    }
}

pub(crate) fn parse_hue(tok: &Token) -> Option<f64> {
    match tok {
        Token::Number { value, .. } => Some(*value),
        Token::Dimension { value, unit, .. } => match unit.to_ascii_lowercase().as_str() {
            "deg" => Some(*value),
            "grad" => Some(*value * 0.9),
            "rad" => Some(value.to_degrees()),
            "turn" => Some(*value * 360.0),
            _ => None,
        },
        _ => None,
    }
}

/// Splits colour-function arguments into channel tokens and an optional alpha token.
fn split_args(inner: &[Token]) -> Option<(Vec<&Token>, Option<&Token>)> {
    if inner.iter().any(|t| matches!(t, Token::Comma)) {
        let mut groups: Vec<&Token> = Vec::new();
        let mut expect_value = true;
        for t in inner {
            match (expect_value, t) {
                (true, Token::Comma) => return None,
                (true, t) => {
                    groups.push(t);
                    expect_value = false;
                }
                (false, Token::Comma) => expect_value = true,
                (false, _) => return None,
            }
        }
        if expect_value {
            return None;
        }
        match groups.len() {
            3 => Some((groups, None)),
            4 => {
                let a = groups.pop();
                Some((groups, a))
            }
            _ => None,
        }
    } else if let Some(slash) = inner.iter().position(|t| matches!(t, Token::Delim('/'))) {
        let (head, tail) = (&inner[..slash], &inner[slash + 1..]);
        (head.len() == 3 && tail.len() == 1).then(|| (head.iter().collect(), tail.first()))
    } else {
        (inner.len() == 3).then(|| (inner.iter().collect(), None))
    }
}

fn parse_color_function(name: &str, inner: &[Token]) -> Option<Color> {
    let legacy = inner.iter().any(|t| matches!(t, Token::Comma));
    let (ch, alpha) = split_args(inner)?;
    let a = match alpha {
        Some(t) => parse_alpha(t)?,
        None => 255,
    };
    match name {
        "rgb" | "rgba" => {
            let all_pct = ch.iter().all(|t| matches!(t, Token::Percentage(_)));
            let all_num = ch.iter().all(|t| matches!(t, Token::Number { .. }));
            if legacy && !(all_pct || all_num) {
                return None;
            }
            let mut v = [0u8; 3];
            for (o, t) in v.iter_mut().zip(&ch) {
                *o = match t {
                    Token::Number { value, .. } => clamp_u8(*value),
                    Token::Percentage(p) => clamp_u8(*p / 100.0 * 255.0),
                    _ => return None,
                };
            }
            Some(Color {
                r: v[0],
                g: v[1],
                b: v[2],
                a,
            })
        }
        "hsl" | "hsla" => {
            let h = parse_hue(ch[0])?;
            let pct = |t: &Token| match t {
                Token::Percentage(p) => Some(p.clamp(0.0, 100.0) / 100.0),
                _ => None,
            };
            let (s, l) = (pct(ch[1])?, pct(ch[2])?);
            let h = h.rem_euclid(360.0) / 360.0;
            let t2 = if l <= 0.5 {
                l * (s + 1.0)
            } else {
                l + s - l * s
            };
            let t1 = l * 2.0 - t2;
            Some(Color {
                r: clamp_u8(hue_to_rgb(t1, t2, h + 1.0 / 3.0) * 255.0),
                g: clamp_u8(hue_to_rgb(t1, t2, h) * 255.0),
                b: clamp_u8(hue_to_rgb(t1, t2, h - 1.0 / 3.0) * 255.0),
                a,
            })
        }
        _ => None,
    }
}

/// Parses the arguments of `rgb()` or `hsl()` (`name` in lower case, math functions folded).
pub(crate) fn parse_legacy_function(name: &str, inner: &[Token]) -> Option<Raw> {
    if inner.iter().any(|t| {
        matches!(
            t,
            Token::Function(_) | Token::LParen | Token::LBracket | Token::LBrace
        )
    }) {
        return None;
    }
    parse_color_function(name, inner).map(|c| Raw::srgb8(c.r, c.g, c.b, c.a))
}

/// Parses a named, hex or legacy-function (`rgb()`, `hsl()`) colour, `transparent` included.
pub(crate) fn parse_legacy_or_named(toks: &[Token]) -> Option<(Raw, usize)> {
    let raw = |c: Color| Raw::srgb8(c.r, c.g, c.b, c.a);
    match toks.first()? {
        Token::Ident(i) => {
            if i.eq_ignore_ascii_case("transparent") {
                Some((raw(Color::TRANSPARENT), 1))
            } else {
                named_color(i).map(|c| (raw(c), 1))
            }
        }
        Token::Hash { value, .. } => parse_hex(value).map(|c| (raw(c), 1)),
        Token::Function(name) => {
            let end = toks.iter().position(|t| matches!(t, Token::RParen))?;
            let raw = parse_legacy_function(&name.to_ascii_lowercase(), &toks[1..end])?;
            Some((raw, end + 1))
        }
        _ => None,
    }
}

/// Parses a colour at the start of `toks`; returns it and the number of tokens consumed.
pub(crate) fn parse_color(toks: &[Token]) -> Option<(ColorValue, usize)> {
    if matches!(toks.first()?, Token::Ident(i) if i.eq_ignore_ascii_case("currentcolor")) {
        return Some((ColorValue::CurrentColor, 1));
    }
    if let Some(n) = crate::color4::contextual_len(toks) {
        let all = crate::color4::deferred_colour(&toks[..n])?;
        return Some((ColorValue::Deferred(Arc::new(all)), n));
    }
    let (raw, n) = parse_raw(toks, 0)?;
    let [r, g, b, a] = raw.to_rgba8();
    Some((ColorValue::Color(Color { r, g, b, a }), n))
}

/// Parses a value that must be exactly one colour.
pub(crate) fn parse_single_color(toks: &[Token]) -> Option<ColorValue> {
    match parse_color(toks) {
        Some((c, n)) if n == toks.len() => Some(c),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_colours_parse_case_insensitively() {
        let c = |s: &str| named_color(s).map(|c| (c.r, c.g, c.b));
        assert_eq!(c("Canvas"), Some((255, 255, 255)));
        assert_eq!(c("CANVASTEXT"), Some((0, 0, 0)));
        assert_eq!(c("ThreeDShadow"), c("ButtonBorder"));
        assert_eq!(c("ActiveBorder"), c("ButtonBorder"));
        assert_eq!(c("Window"), c("Canvas"));
        assert_eq!(c("InactiveCaptionText"), c("GrayText"));
        assert_eq!(c("notacolour"), None);
        let mut names: Vec<_> = SYSTEM_COLORS.iter().map(|c| c.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), SYSTEM_COLORS.len());
        assert!(
            SYSTEM_COLORS
                .iter()
                .all(|(n, ..)| NAMED_COLORS.iter().all(|(m, _)| m != n))
        );
    }

    #[test]
    fn there_are_148_named_colours() {
        assert_eq!(named_color_count(), 148);
        let mut names: Vec<_> = NAMED_COLORS.iter().map(|c| c.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 148);
    }
}
