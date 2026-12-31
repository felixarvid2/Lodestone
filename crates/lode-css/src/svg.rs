//! The properties that paint SVG (SVG 2 §13 "Painting", §14.2.4 gradient stops, CSS Masking 1
//! `clip-rule`): `fill`, `stroke` and their longhands, `text-anchor`, `stop-color`,
//! `stop-opacity` and `vector-effect`, and the geometry of its shapes (SVG 2 §7): `cx`, `cy`,
//! `r`, `rx`, `ry`, `x`, `y` and `d`. In an SVG element they are also attributes, author
//! declarations below every rule (see [`hints`]). The attribute `d` is none of the
//! declarations: it is long and nearly every path has one, so the drawing reads it when no
//! rule has another path.
//!
//! The boxes of HTML do not use them. The snapshot of an inline `<svg>` (lode-svg) is drawn with
//! them. A style holds them behind two pointers, which are `None` while everything has its
//! initial value: that is so for nearly every element.
//!
//! Not supported: `context-fill` / `context-stroke` and `marker-*`.

use std::cell::Cell;
use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lode_dom::ElementData;

use crate::computed_value::{color, number};
use crate::properties::Prop;
use crate::tokenizer::Token;
use crate::values::{ColorValue, Lp, parse_lp, parse_single_color};
use crate::{Color, LengthPercentage};

/// Longest `stroke-dasharray` and longest `url()` that is kept.
const MAX_DASHES: usize = 64;
const MAX_URL: usize = 1024;
/// Longest attribute that is read.
const MAX_ATTR: usize = 2048;
/// Longest path in a declaration of `d` that is kept.
const MAX_PATH: usize = 1 << 16;

/// A colour of these properties. `currentcolor` inherits as the keyword.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum SvgColor {
    Current,
    Color(Color),
}

impl SvgColor {
    /// The colour in an element whose `color` is `current`.
    pub fn resolve(self, current: Color) -> Color {
        match self {
            SvgColor::Current => current,
            SvgColor::Color(c) => c,
        }
    }
}

/// `fill` or `stroke`.
#[derive(Clone, Debug, PartialEq)]
pub enum SvgPaint {
    None,
    Color(SvgColor),
    /// A paint server, and what is painted when there is none.
    Url(Arc<str>, Option<SvgColor>),
}

/// The inherited ones.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgStyle {
    pub fill: SvgPaint,
    pub stroke: SvgPaint,
    pub fill_opacity: f32,
    pub stroke_opacity: f32,
    pub fill_rule: &'static str,
    pub clip_rule: &'static str,
    pub stroke_width: LengthPercentage,
    pub stroke_linecap: &'static str,
    pub stroke_linejoin: &'static str,
    pub stroke_miterlimit: f32,
    /// Empty for `none`.
    pub stroke_dasharray: Arc<[LengthPercentage]>,
    pub stroke_dashoffset: LengthPercentage,
    pub text_anchor: &'static str,
}

/// The ones that are not inherited.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgOwnStyle {
    pub stop_color: SvgColor,
    pub stop_opacity: f32,
    pub vector_effect: &'static str,
    pub geometry: SvgGeometry,
}

/// The geometry of a shape. `None` is what nothing in the cascade gives.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SvgGeometry {
    pub cx: Option<LengthPercentage>,
    pub cy: Option<LengthPercentage>,
    pub r: Option<LengthPercentage>,
    /// Also `None` for `auto`.
    pub rx: Option<LengthPercentage>,
    pub ry: Option<LengthPercentage>,
    pub x: Option<LengthPercentage>,
    pub y: Option<LengthPercentage>,
    /// The path data; empty for `none`.
    pub d: Option<Arc<str>>,
}

impl SvgGeometry {
    /// The length `p`, when it is one of these.
    pub(crate) fn length(&self, p: Prop) -> Option<&Option<LengthPercentage>> {
        Some(match p {
            Prop::Cx => &self.cx,
            Prop::Cy => &self.cy,
            Prop::R => &self.r,
            Prop::Rx => &self.rx,
            Prop::Ry => &self.ry,
            Prop::X => &self.x,
            Prop::Y => &self.y,
            _ => return None,
        })
    }

    pub(crate) fn length_mut(&mut self, p: Prop) -> Option<&mut Option<LengthPercentage>> {
        Some(match p {
            Prop::Cx => &mut self.cx,
            Prop::Cy => &mut self.cy,
            Prop::R => &mut self.r,
            Prop::Rx => &mut self.rx,
            Prop::Ry => &mut self.ry,
            Prop::X => &mut self.x,
            Prop::Y => &mut self.y,
            _ => return None,
        })
    }
}

impl SvgStyle {
    /// The initial values.
    pub fn initial() -> &'static SvgStyle {
        static INITIAL: std::sync::LazyLock<SvgStyle> = std::sync::LazyLock::new(|| SvgStyle {
            fill: SvgPaint::Color(SvgColor::Color(Color::BLACK)),
            stroke: SvgPaint::None,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            fill_rule: "nonzero",
            clip_rule: "nonzero",
            stroke_width: LengthPercentage::Px(1.0),
            stroke_linecap: "butt",
            stroke_linejoin: "miter",
            stroke_miterlimit: 4.0,
            stroke_dasharray: Arc::new([]),
            stroke_dashoffset: LengthPercentage::Px(0.0),
            text_anchor: "start",
        });
        &INITIAL
    }
}

impl SvgOwnStyle {
    /// The initial values.
    pub fn initial() -> &'static SvgOwnStyle {
        const NONE: Option<LengthPercentage> = None;
        &SvgOwnStyle {
            stop_color: SvgColor::Color(Color::BLACK),
            stop_opacity: 1.0,
            vector_effect: "none",
            geometry: SvgGeometry {
                cx: NONE,
                cy: NONE,
                r: NONE,
                rx: NONE,
                ry: NONE,
                x: NONE,
                y: NONE,
                d: None,
            },
        }
    }
}

/// A specified value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SvgValue {
    None,
    Url(Arc<str>, Option<ColorValue>),
    Color(ColorValue),
    Number(f32),
    Keyword(&'static str),
    Length(Lp),
    Dashes(Arc<[Lp]>),
    Path(Arc<str>),
}

/// The property called `name`, if it is one of these.
pub(crate) fn prop(name: &str) -> Option<Prop> {
    Some(match name {
        "fill" => Prop::Fill,
        "stroke" => Prop::Stroke,
        "fill-opacity" => Prop::FillOpacity,
        "stroke-opacity" => Prop::StrokeOpacity,
        "fill-rule" => Prop::FillRule,
        "clip-rule" => Prop::ClipRule,
        "stroke-width" => Prop::StrokeWidth,
        "stroke-linecap" => Prop::StrokeLinecap,
        "stroke-linejoin" => Prop::StrokeLinejoin,
        "stroke-miterlimit" => Prop::StrokeMiterlimit,
        "stroke-dasharray" => Prop::StrokeDasharray,
        "stroke-dashoffset" => Prop::StrokeDashoffset,
        "text-anchor" => Prop::TextAnchor,
        "stop-color" => Prop::StopColor,
        "stop-opacity" => Prop::StopOpacity,
        "vector-effect" => Prop::VectorEffect,
        "cx" => Prop::Cx,
        "cy" => Prop::Cy,
        "r" => Prop::R,
        "rx" => Prop::Rx,
        "ry" => Prop::Ry,
        "x" => Prop::X,
        "y" => Prop::Y,
        "d" => Prop::D,
        _ => return None,
    })
}

fn keyword(tok: &Token, of: &[&'static str]) -> Option<&'static str> {
    let Token::Ident(i) = tok else { return None };
    of.iter().copied().find(|k| k.eq_ignore_ascii_case(i))
}

/// A length, percentage or plain number (which is in user units, so px).
fn length(toks: &[Token], negative: bool) -> Option<Lp> {
    if let [Token::Number { value, .. }] = toks {
        let v = *value as f32;
        return (v.is_finite() && (negative || v >= 0.0))
            .then_some(Lp::Len(crate::values::Length::Px(v)));
    }
    parse_lp(toks, negative)
}

/// Whether a rule or a `style` with one of the geometry properties has been read.
static GEOMETRY_RULES: AtomicBool = AtomicBool::new(false);

/// Whether the geometry of a shape can be another than its attributes say. While no sheet has
/// had such a rule, a shape can be measured without its style.
pub fn has_geometry_rules() -> bool {
    GEOMETRY_RULES.load(Ordering::Relaxed)
}

/// Runs `parse` on declarations that are the attributes themselves.
pub(crate) fn parsing_attributes<T>(parse: impl FnOnce() -> T) -> T {
    IN_ATTRIBUTES.with(|on| {
        let before = on.replace(true);
        let out = parse();
        on.set(before);
        out
    })
}

thread_local! {
    static IN_ATTRIBUTES: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn parse(p: Prop, toks: &[Token]) -> Option<SvgValue> {
    let geometry = p == Prop::D || SvgOwnStyle::initial().geometry.length(p).is_some();
    if geometry && !IN_ATTRIBUTES.with(Cell::get) {
        GEOMETRY_RULES.store(true, Ordering::Relaxed);
    }
    let toks = match toks {
        [Token::Whitespace, rest @ ..] => rest,
        t => t,
    };
    let one = || match toks {
        [t] => Some(t),
        _ => None,
    };
    Some(match p {
        Prop::Fill | Prop::Stroke => {
            if let [t] = toks
                && keyword(t, &["none"]).is_some()
            {
                return Some(SvgValue::None);
            }
            if let [Token::Url(u), rest @ ..] = toks {
                return url(u, rest);
            }
            if let [
                Token::Function(f),
                Token::String(u),
                Token::RParen,
                rest @ ..,
            ] = toks
                && f.eq_ignore_ascii_case("url")
            {
                return url(u, rest);
            }
            SvgValue::Color(parse_single_color(toks)?)
        }
        Prop::StopColor => SvgValue::Color(parse_single_color(toks)?),
        Prop::FillOpacity | Prop::StrokeOpacity | Prop::StopOpacity => {
            SvgValue::Number(crate::properties::parse_opacity(one()?)?)
        }
        Prop::StrokeMiterlimit => match one()? {
            Token::Number { value, .. } if *value >= 0.0 && value.is_finite() => {
                SvgValue::Number(*value as f32)
            }
            _ => return None,
        },
        Prop::FillRule | Prop::ClipRule => {
            SvgValue::Keyword(keyword(one()?, &["nonzero", "evenodd"])?)
        }
        Prop::StrokeLinecap => SvgValue::Keyword(keyword(one()?, &["butt", "round", "square"])?),
        Prop::StrokeLinejoin => SvgValue::Keyword(keyword(
            one()?,
            &["miter", "round", "bevel", "miter-clip", "arcs"],
        )?),
        Prop::TextAnchor => SvgValue::Keyword(keyword(one()?, &["start", "middle", "end"])?),
        Prop::VectorEffect => SvgValue::Keyword(keyword(one()?, &["none", "non-scaling-stroke"])?),
        Prop::Cx | Prop::Cy | Prop::X | Prop::Y => SvgValue::Length(length(toks, true)?),
        Prop::R => SvgValue::Length(length(toks, false)?),
        Prop::Rx | Prop::Ry => match one().and_then(|t| keyword(t, &["auto"])) {
            Some(_) => SvgValue::None,
            None => SvgValue::Length(length(toks, false)?),
        },
        Prop::D => match toks {
            [t] if keyword(t, &["none"]).is_some() => SvgValue::None,
            [Token::Function(f), Token::String(d), Token::RParen]
                if f.eq_ignore_ascii_case("path") && d.len() <= MAX_PATH =>
            {
                crate::clip_path::is_path(d).then(|| SvgValue::Path(d.as_str().into()))?
            }
            _ => return None,
        },
        Prop::StrokeWidth => SvgValue::Length(length(toks, false)?),
        Prop::StrokeDashoffset => SvgValue::Length(length(toks, true)?),
        Prop::StrokeDasharray => {
            if let [t] = toks
                && keyword(t, &["none"]).is_some()
            {
                return Some(SvgValue::Dashes(Arc::new([])));
            }
            let mut dashes = Vec::new();
            for group in toks.split(|t| matches!(t, Token::Comma)) {
                let before = dashes.len();
                for t in group.iter().filter(|t| !matches!(t, Token::Whitespace)) {
                    if dashes.len() == MAX_DASHES {
                        return None;
                    }
                    dashes.push(length(std::slice::from_ref(t), false)?);
                }
                if dashes.len() == before {
                    return None;
                }
            }
            SvgValue::Dashes(dashes.into())
        }
        _ => return None,
    })
}

fn url(u: &str, rest: &[Token]) -> Option<SvgValue> {
    if u.len() > MAX_URL {
        return None;
    }
    let rest = match rest {
        [Token::Whitespace, rest @ ..] => rest,
        r => r,
    };
    let fallback = match rest {
        [] => None,
        [t] if keyword(t, &["none"]).is_some() => None,
        toks => Some(parse_single_color(toks)?),
    };
    Some(SvgValue::Url(u.into(), fallback))
}

/// What the cascade gives for one property.
pub(crate) enum Given<'v> {
    Inherit,
    Initial,
    Value(&'v SvgValue),
}

/// The computed values of an element. `given` is what the cascade has for a property, `lp`
/// resolves a length, and a colour that is computed from others takes `current` and the used
/// colour scheme `dark`.
pub(crate) fn compute<'v>(
    parent: (&Option<Arc<SvgStyle>>, &Option<Arc<SvgOwnStyle>>),
    given: impl Fn(Prop) -> Given<'v>,
    lp: impl Fn(&Lp) -> LengthPercentage,
    (current, dark): (Color, bool),
) -> (Option<Arc<SvgStyle>>, Option<Arc<SvgOwnStyle>>) {
    const INHERITED: [Prop; 13] = [
        Prop::Fill,
        Prop::Stroke,
        Prop::FillOpacity,
        Prop::StrokeOpacity,
        Prop::FillRule,
        Prop::ClipRule,
        Prop::StrokeWidth,
        Prop::StrokeLinecap,
        Prop::StrokeLinejoin,
        Prop::StrokeMiterlimit,
        Prop::StrokeDasharray,
        Prop::StrokeDashoffset,
        Prop::TextAnchor,
    ];
    const OWN: [Prop; 11] = [
        Prop::StopColor,
        Prop::StopOpacity,
        Prop::VectorEffect,
        Prop::Cx,
        Prop::Cy,
        Prop::R,
        Prop::Rx,
        Prop::Ry,
        Prop::X,
        Prop::Y,
        Prop::D,
    ];
    let paint_color = |c: &ColorValue| match c {
        ColorValue::CurrentColor => SvgColor::Current,
        c => SvgColor::Color(c.resolve(current, dark)),
    };
    let paint = |v: &SvgValue| match v {
        SvgValue::Url(u, f) => SvgPaint::Url(u.clone(), f.as_ref().map(&paint_color)),
        SvgValue::Color(c) => SvgPaint::Color(paint_color(c)),
        _ => SvgPaint::None,
    };
    let initial = SvgStyle::initial();
    let mut inherited = parent.0.clone();
    for p in INHERITED {
        let v = match given(p) {
            Given::Inherit => continue,
            Given::Initial if inherited.is_none() => continue,
            Given::Initial => None,
            Given::Value(v) => Some(v),
        };
        let s = Arc::make_mut(inherited.get_or_insert_with(|| Arc::new(initial.clone())));
        match (p, v) {
            (Prop::Fill, v) => s.fill = v.map_or_else(|| initial.fill.clone(), paint),
            (Prop::Stroke, v) => s.stroke = v.map_or(SvgPaint::None, paint),
            (Prop::FillOpacity, Some(SvgValue::Number(n))) => s.fill_opacity = *n,
            (Prop::FillOpacity, _) => s.fill_opacity = 1.0,
            (Prop::StrokeOpacity, Some(SvgValue::Number(n))) => s.stroke_opacity = *n,
            (Prop::StrokeOpacity, _) => s.stroke_opacity = 1.0,
            (Prop::StrokeMiterlimit, Some(SvgValue::Number(n))) => s.stroke_miterlimit = *n,
            (Prop::StrokeMiterlimit, _) => s.stroke_miterlimit = initial.stroke_miterlimit,
            (Prop::StrokeWidth, Some(SvgValue::Length(l))) => s.stroke_width = lp(l),
            (Prop::StrokeWidth, _) => s.stroke_width = initial.stroke_width.clone(),
            (Prop::StrokeDashoffset, Some(SvgValue::Length(l))) => s.stroke_dashoffset = lp(l),
            (Prop::StrokeDashoffset, _) => {
                s.stroke_dashoffset = initial.stroke_dashoffset.clone();
            }
            (Prop::StrokeDasharray, Some(SvgValue::Dashes(d))) => {
                s.stroke_dasharray = d.iter().map(&lp).collect();
            }
            (Prop::StrokeDasharray, _) => s.stroke_dasharray = Arc::new([]),
            (p, v) => {
                let (at, default) = match p {
                    Prop::FillRule => (&mut s.fill_rule, initial.fill_rule),
                    Prop::ClipRule => (&mut s.clip_rule, initial.clip_rule),
                    Prop::StrokeLinecap => (&mut s.stroke_linecap, initial.stroke_linecap),
                    Prop::StrokeLinejoin => (&mut s.stroke_linejoin, initial.stroke_linejoin),
                    _ => (&mut s.text_anchor, initial.text_anchor),
                };
                *at = match v {
                    Some(SvgValue::Keyword(k)) => k,
                    _ => default,
                };
            }
        }
    }
    let mut own: Option<Arc<SvgOwnStyle>> = None;
    for p in OWN {
        let from = parent.1.as_deref().unwrap_or(SvgOwnStyle::initial());
        let v = match given(p) {
            Given::Initial => continue,
            Given::Inherit if parent.1.is_none() => continue,
            Given::Inherit => None,
            Given::Value(v) => Some(v),
        };
        let s = Arc::make_mut(own.get_or_insert_with(|| Arc::new(SvgOwnStyle::initial().clone())));
        match (p, v) {
            (Prop::StopColor, None) => s.stop_color = from.stop_color,
            (Prop::StopColor, Some(SvgValue::Color(c))) => s.stop_color = paint_color(c),
            (Prop::StopOpacity, None) => s.stop_opacity = from.stop_opacity,
            (Prop::StopOpacity, Some(SvgValue::Number(n))) => s.stop_opacity = *n,
            (Prop::VectorEffect, None) => s.vector_effect = from.vector_effect,
            (Prop::VectorEffect, Some(SvgValue::Keyword(k))) => s.vector_effect = k,
            (Prop::D, None) => s.geometry.d.clone_from(&from.geometry.d),
            (Prop::D, Some(SvgValue::Path(d))) => s.geometry.d = Some(d.clone()),
            (Prop::D, Some(_)) => s.geometry.d = Some("".into()),
            (p, v) => {
                let inherited = from.geometry.length(p).cloned().flatten();
                if let Some(at) = s.geometry.length_mut(p) {
                    *at = match v {
                        None => inherited,
                        Some(SvgValue::Length(l)) => Some(lp(l)),
                        Some(_) => None,
                    };
                }
            }
        }
    }
    // Equal styles share, and compare fast.
    if inherited.as_deref() == Some(initial) {
        inherited = None;
    }
    if let (Some(a), Some(b)) = (&inherited, parent.0)
        && a == b
    {
        inherited = parent.0.clone();
    }
    (inherited, own)
}

fn length_css(v: &LengthPercentage) -> String {
    match v {
        LengthPercentage::Px(v) => format!("{}px", number(f64::from(*v))),
        LengthPercentage::Percent(v) => format!("{}%", number(f64::from(*v))),
        // Percentages are of the viewport, which is not known here.
        LengthPercentage::Calc(c) => format!("{}px", number(f64::from(c.resolve(0.0)))),
    }
}

/// The value of `p` as CSS text. `current` replaces `currentcolor`.
pub(crate) fn value(
    p: Prop,
    s: &SvgStyle,
    own: &SvgOwnStyle,
    current: Option<Color>,
) -> Option<String> {
    let paint_color = |c: SvgColor| match (c, current) {
        (SvgColor::Current, None) => "currentcolor".into(),
        (SvgColor::Current, Some(c)) | (SvgColor::Color(c), _) => color(c),
    };
    let paint = |v: &SvgPaint| match v {
        SvgPaint::None => "none".into(),
        SvgPaint::Color(c) => paint_color(*c),
        SvgPaint::Url(u, fallback) => {
            let mut out = String::from("url(\"");
            for c in u.chars() {
                match c {
                    '"' | '\\' => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if c.is_control() => {
                        let _ = write!(out, "\\{:x} ", c as u32);
                    }
                    c => out.push(c),
                }
            }
            out.push_str("\")");
            if let Some(c) = fallback {
                out.push(' ');
                out.push_str(&paint_color(*c));
            }
            out
        }
    };
    let num = |v: f32| number(f64::from(v));
    Some(match p {
        Prop::Fill => paint(&s.fill),
        Prop::Stroke => paint(&s.stroke),
        Prop::FillOpacity => num(s.fill_opacity),
        Prop::StrokeOpacity => num(s.stroke_opacity),
        Prop::FillRule => s.fill_rule.into(),
        Prop::ClipRule => s.clip_rule.into(),
        Prop::StrokeWidth => length_css(&s.stroke_width),
        Prop::StrokeLinecap => s.stroke_linecap.into(),
        Prop::StrokeLinejoin => s.stroke_linejoin.into(),
        Prop::StrokeMiterlimit => num(s.stroke_miterlimit),
        Prop::StrokeDasharray if s.stroke_dasharray.is_empty() => "none".into(),
        Prop::StrokeDasharray => s
            .stroke_dasharray
            .iter()
            .map(length_css)
            .collect::<Vec<_>>()
            .join(", "),
        Prop::StrokeDashoffset => length_css(&s.stroke_dashoffset),
        Prop::TextAnchor => s.text_anchor.into(),
        Prop::StopColor => paint_color(own.stop_color),
        Prop::StopOpacity => num(own.stop_opacity),
        Prop::VectorEffect => own.vector_effect.into(),
        Prop::D => match own.geometry.d.as_deref() {
            None | Some("") => "none".into(),
            // A path has no character that ends a string.
            Some(d) => format!("path(\"{d}\")"),
        },
        p => match (own.geometry.length(p)?, p) {
            (Some(v), _) => length_css(v),
            (None, Prop::Rx | Prop::Ry) => "auto".into(),
            (None, _) => "0px".into(),
        },
    })
}

/// Adds the declarations of the presentation attributes of an SVG element to `css`. An
/// attribute that is not one plain value is left out: it must not be more than its own
/// declaration. `animated` holds the attribute values that SMIL animations give the element at
/// the current clock time (see [`crate::animated_attributes`]); they replace the attributes and
/// can add declarations for attributes the element does not have.
pub(crate) fn hints(
    data: &ElementData,
    inner: bool,
    animated: &[(String, String)],
    css: &mut String,
) {
    // The user agent sheet of SVG 2, for all but an outer `<svg>`.
    if inner {
        css.push_str("transform-origin:0 0;");
    }
    // `svg:not(:root)` there. In an SVG document the root is no box of ours.
    if data.name == "svg" {
        css.push_str("overflow:hidden;");
    }
    let animated_value = |name: &str| {
        animated
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    for a in &data.attrs {
        if a.namespace.is_some() {
            continue;
        }
        let value = animated_value(&a.name).unwrap_or(&a.value);
        hint(data, inner, &a.name, value, css);
    }
    for (name, value) in animated {
        if data
            .attrs
            .iter()
            .any(|a| a.namespace.is_none() && a.name == *name)
        {
            continue;
        }
        hint(data, inner, name, value, css);
    }
}

/// Adds one presentation attribute of an SVG element, if it is one plain value the cascade reads.
fn hint(data: &ElementData, inner: bool, name: &str, value: &str, css: &mut String) {
    if value.len() > MAX_ATTR {
        return;
    }
    // On other elements, a gradient or a text, these are plain attributes.
    let geometry = match data.name.as_str() {
        "circle" => matches!(name, "cx" | "cy" | "r"),
        "ellipse" => matches!(name, "cx" | "cy" | "rx" | "ry"),
        "rect" => matches!(name, "x" | "y" | "rx" | "ry" | "width" | "height"),
        "image" | "foreignObject" => matches!(name, "x" | "y" | "width" | "height"),
        "use" => matches!(name, "x" | "y"),
        "svg" => inner && matches!(name, "x" | "y"),
        _ => false,
    };
    let known = geometry
        || prop(name)
            .is_some_and(|p| p != Prop::D && SvgOwnStyle::initial().geometry.length(p).is_none())
        || matches!(
            name,
            "color"
                | "opacity"
                | "overflow"
                | "display"
                | "visibility"
                | "font-size"
                | "font-weight"
                | "letter-spacing"
                | "alignment-baseline"
                | "dominant-baseline"
                | "font-style"
                | "font-family"
                | "paint-order"
                | "pointer-events"
        )
        || (inner && name == "transform-origin");
    if !known || !plain(value) {
        return;
    }
    if name == "transform-origin" {
        // Its lengths can be plain numbers, in user units.
        let _ = write!(css, "{name}:");
        for v in value.split_ascii_whitespace() {
            let unit = if v.parse::<f32>().is_ok() { "px" } else { "" };
            let _ = write!(css, "{v}{unit} ");
        }
        css.push(';');
        return;
    }
    // The legacy SVG 1.1 baseline names are parsed by the CSS properties themselves.
    let value = value.trim();
    let _ = write!(css, "{name}:{value}");
    if (geometry || matches!(name, "font-size" | "letter-spacing")) && value.parse::<f32>().is_ok()
    {
        css.push_str("px");
    }
    css.push(';');
}

/// Whether `v` ends where it is written to: no `;`, no braces, no comment or escape, and quotes
/// and parentheses in pairs.
fn plain(v: &str) -> bool {
    let mut depth = 0i32;
    let mut quote = None;
    for c in v.chars() {
        match (quote, c) {
            (_, ';' | '{' | '}' | '\\' | '!' | '@' | '\n' | '\r' | '\u{c}') => return false,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    quote.is_none() && depth == 0 && !v.contains("/*") && !v.trim().is_empty()
}
