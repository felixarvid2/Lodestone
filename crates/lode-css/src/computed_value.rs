//! Serializing computed values: the *resolved value* of CSSOM §2.2 / §6.5 that
//! `getComputedStyle()` reports (`lodestone` hosts the binding, `lode-js` the script object).
//!
//! # What this is
//!
//! [`computed_property_value`] turns one property of a [`ComputedStyle`] into the text a script
//! reads (`"16px"`, `"rgb(255, 0, 0)"`, `"flex"`). The properties are the rows of [`PROPERTIES`];
//! add one row in alphabetical order (the name and a function), plus a line in the unit test
//! that checks the defaults. [`computed_property_names`] lists them in table order.
//!
//! # Used values
//!
//! CSSOM says a property that applies to a box with `display` other than `none` or `contents`
//! resolves to its *used* value: `width` and `height` (as the box-sizing says: a border-box
//! element reports its border box), the four margins and paddings, and the insets of a positioned
//! box. The caller passes those as [`UsedValues`] for an element that generated its own box;
//! without one (`display: none`, an inline element, a pseudo-element the page has no layout for)
//! the computed value is serialized: a percentage stays a percentage, `auto` stays `auto`.
//!
//! # Deliberate limits
//!
//! - Longhands are listed in [`PROPERTIES`]. The named shorthands in
//!   [`computed_shorthand_names`] return the empty string for incompatible components.
//! - A grid exposes computed tracks, including fractional units and auto repeats.
//!   The layout tree has no list of used pixel tracks for these queries.
//! - Background and mask lists use the layer counts retained by the cascade.
//! - `align-items` and `align-content` compute to `stretch` here whether the author wrote
//!   `stretch` or nothing, and are reported as `normal` (what a page that wrote nothing reads);
//!   `letter-spacing` reports `normal` for 0 (the keyword is not kept).
//! - A `calc()` that mixes units and percentages is serialized as `calc(<px> + <percent>%)`
//!   (with the functions around it); with a [`UsedValues`] the used px are shown instead.
//! - `font-family` is the named families then the generic keyword; a generic keyword the
//!   author did not write is shown too.
//!
//! Numbers print with at most six decimals and no trailing zeros; colours as `rgb()` or `rgba()`
//! with the alpha that round-trips to the stored byte in two or three decimals (what browsers
//! print).

use std::fmt::Write as _;

mod grid;
pub use grid::used as used_grid_tracks;
pub(crate) mod images;
mod shorthand;
#[cfg(test)]
mod specified;
mod text;

/// Quad-valued properties are reduced in clockwise order (CSS Values §7).
fn quad([t, r, b, l]: [String; 4]) -> String {
    if r != l {
        format!("{t} {r} {b} {l}")
    } else if t != b {
        format!("{t} {r} {b}")
    } else {
        pair(t, r)
    }
}
fn pair(a: String, b: String) -> String {
    if a == b { a } else { format!("{a} {b}") }
}
pub(crate) fn scalar(v: f32) -> String {
    number(f64::from(v))
}

/// Serialize a string or identifier according to CSSOM §2.1, including
/// controls, initial digits and a hyphen followed by a digit.
fn escape(s: &str, ident: bool) -> String {
    let mut out = String::new();
    if !ident {
        out.push('"')
    }
    for (i, c) in s.chars().enumerate() {
        if c == '\0' {
            out.push('\u{fffd}')
        } else if matches!(c, '\x01'..='\x1f' | '\x7f')
            || (ident && c.is_ascii_digit() && (i == 0 || i == 1 && s.starts_with('-')))
        {
            let _ = write!(out, "\\{:x} ", c as u32);
        } else {
            if if ident {
                s == "-" || c.is_ascii() && !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_')
            } else {
                matches!(c, '"' | '\\')
            } {
                out.push('\\')
            }
            out.push(c)
        }
    }
    if !ident {
        out.push('"')
    }
    out
}
pub(crate) fn string(s: &str) -> String {
    escape(s, false)
}
pub(crate) fn ident(s: &str) -> String {
    escape(s, true)
}
fn url(s: &str) -> String {
    format!("url({})", string(s))
}

use crate::properties::Prop;
use crate::{
    AlignContent, AlignItems, BlendMode, BorderStyle, Clear, Color, ComputedStyle, Cursor,
    Direction, Display, FlexBasis, FlexDirection, FlexWrap, Float, FontStyle, Gap, GenericFamily,
    Hyphens, JustifyContent, LengthPercentage, LengthPercentageAuto, LineHeight, ListStylePosition,
    ListStyleType, ObjectFit, Overflow, OverflowWrap, PointerEvents, Position, SizeKeyword,
    TabSize, TextAlign, TextAutospace, TextCombineUpright, TextDecorationSkipInk,
    TextDecorationStyle, TextJustify, TextOrientation, TextOverflow, TextOverflowSide,
    TextSpacingTrim, TextTransform, TransformFunction, TransformOrigin, UnicodeBidi, UserSelect,
    VerticalAlign, Visibility, WhiteSpaceCollapse, WhiteSpaceTrim, WordBreak, WritingMode,
};

/// The used values of a box (CSSOM §6.5: `width`, `height`, the margins, the paddings and the
/// insets resolve to these when the element has a box), in px, sides in the order top, right,
/// bottom, left.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct UsedValues {
    /// Used `width` and `height`: the content box for `box-sizing: content-box`, the border box
    /// for `border-box`.
    pub width: f32,
    pub height: f32,
    /// The border box's size, which `transform` and `transform-origin` resolve against.
    pub border_box: (f32, f32),
    pub margin: [f32; 4],
    pub padding: [f32; 4],
    /// Used `top`, `right`, `bottom`, `left` of a positioned box; `None` for `position: static`
    /// (the computed values are shown then).
    pub inset: Option<[f32; 4]>,
}

impl UsedValues {
    /// The margins and paddings that are lengths in `style` are those lengths. Layout gives the
    /// margin at the end of an over-constrained block what is left of the line, and a rendered
    /// legend's the way to the border.
    pub fn keep_lengths(&mut self, style: &ComputedStyle) {
        let (m, p) = (&style.margin, &style.padding);
        for (used, own) in (self.margin.iter_mut()).zip([&m.top, &m.right, &m.bottom, &m.left]) {
            if let LengthPercentageAuto::Px(own) = own {
                *used = *own;
            }
        }
        for (used, own) in (self.padding.iter_mut()).zip([&p.top, &p.right, &p.bottom, &p.left]) {
            if let LengthPercentage::Px(own) = own {
                *used = *own;
            }
        }
    }
}

type Serialize = fn(&ComputedStyle, Option<&UsedValues>) -> String;

/// `1.5` and `16` and `-0.333333`: at most six decimals, no trailing zeros, no `-0`.
pub fn number(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let mut s = format!("{v:.6}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_string() } else { s }
}

/// `none`, `<length>`, `auto none` or `auto <length>`.
fn contain_intrinsic_text(c: crate::ContainIntrinsic) -> String {
    let len = c.length.map_or_else(|| "none".to_string(), px);
    if c.auto { format!("auto {len}") } else { len }
}

/// Six significant digits, which is what an `f32` can carry: `19.2` and not `19.200001`.
fn significant(v: f32) -> String {
    let v = f64::from(v);
    if !v.is_finite() || v == 0.0 {
        return "0".into();
    }
    let before = v.abs().log10().floor() as i32 + 1;
    let scale = 10f64.powi((6 - before).clamp(0, 6));
    number((v * scale).round() / scale)
}

pub(crate) fn px(v: f32) -> String {
    format!("{}px", significant(v))
}

pub(crate) fn percent(v: f32) -> String {
    format!("{}%", significant(v))
}

/// `rgb(r, g, b)` or `rgba(r, g, b, a)`.
pub fn color(c: Color) -> String {
    if c.a == 255 {
        return format!("rgb({}, {}, {})", c.r, c.g, c.b);
    }
    // The shortest of two or three decimals that gives the stored byte back.
    let a = f64::from(c.a) / 255.0;
    let alpha = [100.0, 1000.0]
        .iter()
        .map(|k| (a * k).round() / k)
        .find(|v| (v * 255.0).round() as i64 == i64::from(c.a))
        .unwrap_or(a);
    format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, number(alpha))
}

/// `white-space-trim`: the keywords in canonical order (`discard-before`, `discard-after`,
/// `discard-inner`) or `none`.
pub(crate) fn white_space_trim_text(t: WhiteSpaceTrim) -> String {
    let mut parts = Vec::new();
    if t.discard_before {
        parts.push("discard-before");
    }
    if t.discard_after {
        parts.push("discard-after");
    }
    if t.discard_inner {
        parts.push("discard-inner");
    }
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(" ")
    }
}

/// A computed [`crate::Linear`] as a sum of a percentage and px (CSS Values 4 §10.13), plus
/// any anchor terms from `anchors`.
fn linear_text_with(l: crate::Linear, anchors: &[crate::AnchorTerm]) -> String {
    let mut out = String::new();
    let mut first = true;
    if l.percent != 0.0 {
        push_term(&mut out, first, l.percent < 0.0, &percent(l.percent.abs()));
        first = false;
    }
    if l.px != 0.0 {
        push_term(&mut out, first, l.px < 0.0, &px(l.px.abs()));
        first = false;
    }
    for (i, k) in l.anchor.iter().enumerate() {
        if *k == 0.0 {
            continue;
        }
        let Some(a) = anchors.get(i) else {
            continue;
        };
        let call = match a {
            crate::AnchorTerm::Anchor(a) => anchor_text(a),
            crate::AnchorTerm::AnchorSize(a) => anchor_size_text(a),
        };
        push_term(&mut out, first, *k < 0.0, &times_text(f64::from(*k), call));
        first = false;
    }
    if out.is_empty() { "0px".into() } else { out }
}

/// `k * call` without its sign.
fn times_text(k: f64, call: String) -> String {
    let mag = k.abs();
    if mag == 1.0 {
        call
    } else {
        format!("{} * {call}", number(mag))
    }
}

fn nl_text(op: crate::NlOp, a: &str, b: &str) -> String {
    match op {
        crate::NlOp::Abs => format!("abs({a})"),
        crate::NlOp::Mod => format!("mod({a}, {b})"),
        crate::NlOp::Rem => format!("rem({a}, {b})"),
        crate::NlOp::RoundNearest => format!("round({a}, {b})"),
        crate::NlOp::RoundUp => format!("round(up, {a}, {b})"),
        crate::NlOp::RoundDown => format!("round(down, {a}, {b})"),
        crate::NlOp::RoundToZero => format!("round(to-zero, {a}, {b})"),
    }
}

/// `min(...)`, `max(...)` or a sum in parentheses.
fn term_text(op: crate::TermOp, args: Vec<String>) -> String {
    match op {
        crate::TermOp::Min => format!("min({})", args.join(", ")),
        crate::TermOp::Max => format!("max({})", args.join(", ")),
        crate::TermOp::Sum => format!("({})", args.join(" + ")),
        crate::TermOp::Nl(op) => match &args[..] {
            [a] => nl_text(op, a, ""),
            [a, b, ..] => nl_text(op, a, b),
            [] => String::new(),
        },
        crate::TermOp::Math(op) => math_text(op, args),
    }
}

/// The numbers among the arguments are written as the lengths they are counted in.
fn math_text(op: crate::MathOp, args: Vec<String>) -> String {
    use crate::MathOp;
    let name = match op {
        MathOp::Mul => return format!("({})", args.join(" * ")),
        MathOp::Div => return format!("({})", args.join(" / ")),
        MathOp::Sign => "sign",
        MathOp::Progress => "progress",
        MathOp::Sin => "sin",
        MathOp::Cos => "cos",
        MathOp::Tan => "tan",
        MathOp::Asin => "asin",
        MathOp::Acos => "acos",
        MathOp::Atan => "atan",
        MathOp::Atan2 => "atan2",
        MathOp::Pow => "pow",
        MathOp::Sqrt => "sqrt",
        MathOp::Log => "log",
        MathOp::Exp => "exp",
    };
    format!("{name}({})", args.join(", "))
}

/// A computed `calc()` without a `calc()` around it, and whether it is one function call.
fn calc_inner(c: &crate::Calc) -> (String, bool) {
    let v = c.value;
    let anchors = &c.anchors[..];
    let mut terms: Vec<(f64, String)> = Vec::new();
    if let Some(n) = &c.nl {
        let call = nl_text(
            n.op,
            &linear_text_with(n.a, anchors),
            &linear_text_with(n.b, anchors),
        );
        terms.push((f64::from(n.k), call));
    }
    if let Some(h) = &c.hypot {
        let args: Vec<String> = h
            .args
            .iter()
            .map(|l| linear_text_with(*l, anchors))
            .collect();
        terms.push((f64::from(h.k), format!("hypot({})", args.join(", "))));
    }
    if let Some(t) = &c.term {
        let args = t.args.iter().map(|a| calc_inner(a).0).collect();
        terms.push((f64::from(t.k), term_text(t.op, args)));
    }
    terms.retain(|(k, _)| *k != 0.0);
    let has_anchor = v.anchor.iter().any(|k| *k != 0.0);
    let has_value = v.px != 0.0 || v.percent != 0.0 || has_anchor || terms.is_empty();
    let mut call = !has_value && matches!(&terms[..], [(k, t)] if *k == 1.0 && !t.starts_with('('));
    let mut out = if has_value {
        linear_text_with(v, anchors)
    } else {
        String::new()
    };
    for (i, (k, t)) in terms.into_iter().enumerate() {
        // `-(...)` is not a valid CSS calculation, so write the `-1 *` before a parenthesized
        // term.
        let negative = k < 0.0;
        let text = if k == -1.0 && t.starts_with('(') {
            format!("1 * {t}")
        } else {
            times_text(k, t)
        };
        push_term(&mut out, i == 0 && !has_value, negative, &text);
    }
    let bounds = |b: &[Option<crate::Linear>; 2]| -> Vec<String> {
        b.iter()
            .flatten()
            .map(|l| linear_text_with(*l, anchors))
            .collect()
    };
    let (lo, hi) = (bounds(&c.lo), bounds(&c.hi));
    if let ([lo], [hi]) = (&lo[..], &hi[..]) {
        return (format!("clamp({lo}, {out}, {hi})"), true);
    }
    for (name, side) in [("min", hi), ("max", lo)] {
        if !side.is_empty() {
            out = format!("{name}({out}, {})", side.join(", "));
            call = true;
        }
    }
    (out, call)
}

fn calc_text(c: &crate::Calc) -> String {
    match calc_inner(c) {
        (text, true) => text,
        (text, false) => format!("calc({text})"),
    }
}

pub(crate) fn lp(v: LengthPercentage) -> String {
    match v {
        LengthPercentage::Px(p) => px(p),
        LengthPercentage::Percent(p) => percent(p),
        LengthPercentage::Calc(c) => calc_text(&c),
    }
}

fn break_between(v: crate::BreakBetween) -> &'static str {
    use crate::BreakBetween as B;
    match v {
        B::Auto => "auto",
        B::Avoid => "avoid",
        B::Always => "always",
        B::All => "all",
        B::AvoidPage => "avoid-page",
        B::Page => "page",
        B::Left => "left",
        B::Right => "right",
        B::Recto => "recto",
        B::Verso => "verso",
        B::AvoidColumn => "avoid-column",
        B::Column => "column",
        B::AvoidRegion => "avoid-region",
        B::Region => "region",
    }
}

fn anchor_side(s: crate::AnchorSide) -> String {
    match s {
        crate::AnchorSide::Top => "top".into(),
        crate::AnchorSide::Right => "right".into(),
        crate::AnchorSide::Bottom => "bottom".into(),
        crate::AnchorSide::Left => "left".into(),
        crate::AnchorSide::Center => "center".into(),
        crate::AnchorSide::Percent(p) => percent(p),
        crate::AnchorSide::Inside => "inside".into(),
        crate::AnchorSide::Outside => "outside".into(),
        crate::AnchorSide::Start => "start".into(),
        crate::AnchorSide::End => "end".into(),
        crate::AnchorSide::SelfStart => "self-start".into(),
        crate::AnchorSide::SelfEnd => "self-end".into(),
    }
}

fn anchor_text(a: &crate::AnchorFunction) -> String {
    let mut out = match &a.name {
        Some(name) => format!("anchor({} {}", ident(name), anchor_side(a.side)),
        None => format!("anchor({}", anchor_side(a.side)),
    };
    if let Some(f) = &a.fallback {
        out.push_str(", ");
        out.push_str(&lpa(f.clone()));
    }
    out.push(')');
    out
}

fn anchor_size(k: crate::AnchorSize) -> &'static str {
    match k {
        crate::AnchorSize::Width => "width",
        crate::AnchorSize::Height => "height",
        crate::AnchorSize::Block => "block",
        crate::AnchorSize::Inline => "inline",
        crate::AnchorSize::SelfBlock => "self-block",
        crate::AnchorSize::SelfInline => "self-inline",
    }
}

fn anchor_size_text(a: &crate::AnchorSizeFunction) -> String {
    let mut out = String::from("anchor-size(");
    let mut first = true;
    if let Some(name) = &a.name {
        out.push_str(&ident(name));
        first = false;
    }
    if let Some(size) = a.size {
        if !first {
            out.push(' ');
        }
        out.push_str(anchor_size(size));
        first = false;
    }
    if let Some(f) = &a.fallback {
        if !first {
            out.push_str(", ");
        }
        out.push_str(&lpa(f.clone()));
    }
    out.push(')');
    out
}

/// `position-try-fallbacks`: the serialized list, or `none`.
fn position_try_fallbacks_text(list: &[crate::PositionTryFallback]) -> String {
    if list.is_empty() {
        return "none".into();
    }
    list.iter()
        .map(|f| {
            let mut parts: Vec<String> = Vec::new();
            if let Some(n) = &f.name {
                parts.push(ident(n));
            }
            if f.tactic.flip_block {
                parts.push("flip-block".into());
            }
            if f.tactic.flip_inline {
                parts.push("flip-inline".into());
            }
            if f.tactic.flip_start {
                parts.push("flip-start".into());
            }
            parts.join(" ")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `position-try-order`.
fn position_try_order_text(o: crate::PositionTryOrder) -> String {
    use crate::PositionTryOrder as O;
    match o {
        O::Normal => "normal",
        O::MostWidth => "most-width",
        O::MostHeight => "most-height",
        O::MostBlockSize => "most-block-size",
        O::MostInlineSize => "most-inline-size",
    }
    .into()
}

fn position_area_text(a: &crate::PositionArea) -> String {
    use crate::PositionArea as P;
    use crate::PositionAreaAxis as A;
    let short = |v: A, own: bool| match v {
        A::Start => {
            if own {
                "self-start"
            } else {
                "start"
            }
        }
        A::End => {
            if own {
                "self-end"
            } else {
                "end"
            }
        }
        A::SpanStart => {
            if own {
                "span-self-start"
            } else {
                "span-start"
            }
        }
        A::SpanEnd => {
            if own {
                "span-self-end"
            } else {
                "span-end"
            }
        }
        A::Center => "center",
        _ => "",
    };
    let long_block = |v: A, own: bool| match (v, own) {
        (A::Start, false) => "block-start",
        (A::End, false) => "block-end",
        (A::SpanStart, false) => "span-block-start",
        (A::SpanEnd, false) => "span-block-end",
        (A::Start, true) => "self-block-start",
        (A::End, true) => "self-block-end",
        (A::SpanStart, true) => "span-self-block-start",
        (A::SpanEnd, true) => "span-self-block-end",
        _ => "",
    };
    let long_inline = |v: A, own: bool| match (v, own) {
        (A::Start, false) => "inline-start",
        (A::End, false) => "inline-end",
        (A::SpanStart, false) => "span-inline-start",
        (A::SpanEnd, false) => "span-inline-end",
        (A::Start, true) => "self-inline-start",
        (A::End, true) => "self-inline-end",
        (A::SpanStart, true) => "span-self-inline-start",
        (A::SpanEnd, true) => "span-self-inline-end",
        _ => "",
    };
    let logical_text = |block: A, inline: A, own: bool| -> String {
        match (block, inline) {
            (A::SpanAll, A::SpanAll) => "span-all".into(),
            (A::SpanAll, A::Center) => "span-all center".into(),
            (A::Center, A::SpanAll) => "center span-all".into(),
            (A::SpanAll, _) => long_inline(inline, own).into(),
            (_, A::SpanAll) => long_block(block, own).into(),
            _ => {
                let b = short(block, own);
                let i = short(inline, own);
                if b == i { b.into() } else { format!("{b} {i}") }
            }
        }
    };
    let xy_name = |v: A| -> &'static str {
        match v {
            A::Center => "center",
            A::SpanAll => "span-all",
            A::Left => "left",
            A::Right => "right",
            A::SpanLeft => "span-left",
            A::SpanRight => "span-right",
            A::XStart => "x-start",
            A::XEnd => "x-end",
            A::SpanXStart => "span-x-start",
            A::SpanXEnd => "span-x-end",
            A::SelfXStart => "self-x-start",
            A::SelfXEnd => "self-x-end",
            A::SpanSelfXStart => "span-self-x-start",
            A::SpanSelfXEnd => "span-self-x-end",
            A::Top => "top",
            A::Bottom => "bottom",
            A::SpanTop => "span-top",
            A::SpanBottom => "span-bottom",
            A::YStart => "y-start",
            A::YEnd => "y-end",
            A::SpanYStart => "span-y-start",
            A::SpanYEnd => "span-y-end",
            A::SelfYStart => "self-y-start",
            A::SelfYEnd => "self-y-end",
            A::SpanSelfYStart => "span-self-y-start",
            A::SpanSelfYEnd => "span-self-y-end",
            _ => "",
        }
    };
    match a {
        P::None => "none".into(),
        P::Physical {
            horizontal,
            vertical,
        } => match (horizontal, vertical) {
            (A::SpanAll, A::SpanAll) => "span-all".into(),
            (A::SpanAll, A::Center) => "span-all center".into(),
            (A::Center, A::SpanAll) => "center span-all".into(),
            (A::SpanAll, _) => xy_name(*vertical).into(),
            (_, A::SpanAll) => xy_name(*horizontal).into(),
            (A::Center, A::Center) => "center".into(),
            _ => format!("{} {}", xy_name(*horizontal), xy_name(*vertical)),
        },
        P::Logical { block, inline } => logical_text(*block, *inline, false),
        P::SelfLogical { block, inline } => logical_text(*block, *inline, true),
    }
}

fn lpa(v: LengthPercentageAuto) -> String {
    match v {
        LengthPercentageAuto::Px(p) => px(p),
        LengthPercentageAuto::Percent(p) => percent(p),
        LengthPercentageAuto::Calc(c) => calc_text(&c),
        LengthPercentageAuto::Auto => "auto".into(),
        LengthPercentageAuto::Anchor(a) => anchor_text(&a),
        LengthPercentageAuto::AnchorSize(a) => anchor_size_text(&a),
    }
}

fn display(d: Display) -> &'static str {
    match d {
        Display::Block => "block",
        Display::FlowRoot => "flow-root",
        Display::Inline => "inline",
        Display::BlockMath => "block math",
        Display::InlineMath => "inline math",
        Display::InlineBlock => "inline-block",
        Display::Ruby => "ruby",
        Display::RubyBase => "ruby-base",
        Display::RubyText => "ruby-text",
        Display::RubyBaseContainer => "ruby-base-container",
        Display::RubyTextContainer => "ruby-text-container",
        Display::Table => "table",
        Display::InlineTable => "inline-table",
        Display::TableRowGroup => "table-row-group",
        Display::TableHeaderGroup => "table-header-group",
        Display::TableFooterGroup => "table-footer-group",
        Display::TableRow => "table-row",
        Display::TableColumnGroup => "table-column-group",
        Display::TableColumn => "table-column",
        Display::TableCell => "table-cell",
        Display::TableCaption => "table-caption",
        Display::Flex => "flex",
        Display::InlineFlex => "inline-flex",
        Display::Grid => "grid",
        Display::InlineGrid => "inline-grid",
        Display::GridLanes => "grid-lanes",
        Display::InlineGridLanes => "inline-grid-lanes",
        Display::ListItem => "list-item",
        Display::FlowRootListItem => "flow-root list-item",
        Display::Contents => "contents",
        Display::RunIn => "run-in",
        Display::None => "none",
    }
}

fn border_style(b: BorderStyle) -> &'static str {
    match b {
        BorderStyle::None => "none",
        BorderStyle::Hidden => "hidden",
        BorderStyle::Solid => "solid",
        BorderStyle::Dashed => "dashed",
        BorderStyle::Dotted => "dotted",
        BorderStyle::Double => "double",
        BorderStyle::Groove => "groove",
        BorderStyle::Ridge => "ridge",
        BorderStyle::Inset => "inset",
        BorderStyle::Outset => "outset",
        BorderStyle::Auto => "auto",
    }
}

fn overflow(o: Overflow) -> &'static str {
    match o {
        Overflow::Visible => "visible",
        Overflow::Hidden => "hidden",
        Overflow::Clip => "clip",
        Overflow::Scroll => "scroll",
        Overflow::Auto => "auto",
    }
}

fn align_items(a: AlignItems) -> &'static str {
    match a {
        AlignItems::Stretch => "stretch",
        AlignItems::FlexStart => "flex-start",
        AlignItems::FlexEnd => "flex-end",
        AlignItems::Center => "center",
        AlignItems::AnchorCenter => "anchor-center",
        AlignItems::Baseline => "baseline",
        AlignItems::LastBaseline => "last baseline",
        AlignItems::SafeCenter => "safe center",
        AlignItems::SafeEnd => "safe end",
        AlignItems::SafeFlexEnd => "safe flex-end",
        AlignItems::Start => "start",
        AlignItems::End => "end",
        AlignItems::SelfStart => "self-start",
        AlignItems::SelfEnd => "self-end",
        AlignItems::Left => "left",
        AlignItems::Right => "right",
        AlignItems::FlowStart => "flow-start",
        AlignItems::FlowEnd => "flow-end",
    }
}

fn cursor(c: Cursor) -> &'static str {
    match c {
        Cursor::Auto => "auto",
        Cursor::Default => "default",
        Cursor::None => "none",
        Cursor::ContextMenu => "context-menu",
        Cursor::Help => "help",
        Cursor::Pointer => "pointer",
        Cursor::Progress => "progress",
        Cursor::Wait => "wait",
        Cursor::Cell => "cell",
        Cursor::Crosshair => "crosshair",
        Cursor::Text => "text",
        Cursor::VerticalText => "vertical-text",
        Cursor::Alias => "alias",
        Cursor::Copy => "copy",
        Cursor::Move => "move",
        Cursor::NoDrop => "no-drop",
        Cursor::NotAllowed => "not-allowed",
        Cursor::Grab => "grab",
        Cursor::Grabbing => "grabbing",
        Cursor::AllScroll => "all-scroll",
        Cursor::ColResize => "col-resize",
        Cursor::RowResize => "row-resize",
        Cursor::EwResize => "ew-resize",
        Cursor::NsResize => "ns-resize",
        Cursor::EResize => "e-resize",
        Cursor::NResize => "n-resize",
        Cursor::NeResize => "ne-resize",
        Cursor::NwResize => "nw-resize",
        Cursor::SResize => "s-resize",
        Cursor::SeResize => "se-resize",
        Cursor::SwResize => "sw-resize",
        Cursor::WResize => "w-resize",
        Cursor::NeswResize => "nesw-resize",
        Cursor::NwseResize => "nwse-resize",
        Cursor::ZoomIn => "zoom-in",
        Cursor::ZoomOut => "zoom-out",
    }
}

fn blend(b: BlendMode) -> &'static str {
    match b {
        BlendMode::Normal => "normal",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
        BlendMode::PlusLighter => "plus-lighter",
    }
}

/// A CSS string or identifier list item: a name with anything but letters, digits, `-` and `_`
/// is quoted.
pub(crate) fn family_name(n: &str) -> String {
    if !n.is_empty()
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !n.starts_with(|c: char| c.is_ascii_digit())
    {
        n.to_string()
    } else {
        format!("\"{}\"", n.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

fn font_family(s: &ComputedStyle) -> String {
    if let Some(list) = &s.font_family_list {
        return list.to_string();
    }
    if s.font_family_names.is_empty() && s.font_family == GenericFamily::Serif {
        // The initial value, as in browsers.
        return "\"Times New Roman\"".into();
    }
    let mut out: Vec<String> = s.font_family_names.iter().map(|n| family_name(n)).collect();
    out.push(
        match s.font_family {
            GenericFamily::SansSerif => "sans-serif",
            GenericFamily::Serif => "serif",
            GenericFamily::Monospace => "monospace",
        }
        .into(),
    );
    out.join(", ")
}

/// The matrix of the transform list for a border box of `w` x `h` px, as `matrix(a, b, c, d, e, f)`
/// (CSS Transforms 1 §7.1 resolved value); `none` for an empty list.
fn transform(s: &ComputedStyle, used: Option<&UsedValues>) -> String {
    if s.transform.is_empty() {
        return "none".into();
    }
    let (w, h) = used.map_or((0.0, 0.0), |u| u.border_box);
    let resolve = |v: &LengthPercentage, base: f32| -> f64 {
        f64::from(match *v {
            LengthPercentage::Px(p) => p,
            LengthPercentage::Percent(p) => p / 100.0 * base,
            LengthPercentage::Calc(ref c) => c.resolve(base),
        })
    };
    // Column-major 4x4 (the `matrix3d()` order); a 2D function is lifted to it.
    let mul = |m: [f64; 16], o: [f64; 16]| -> [f64; 16] {
        let mut r = [0.0; 16];
        for col in 0..4 {
            for row in 0..4 {
                r[col * 4 + row] = (0..4).map(|k| m[k * 4 + row] * o[col * 4 + k]).sum();
            }
        }
        r
    };
    let lift = |g: [f64; 6]| -> [f64; 16] {
        [
            g[0], g[1], 0.0, 0.0, g[2], g[3], 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, g[4], g[5], 0.0, 1.0,
        ]
    };
    let mut m = lift([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    for f in &s.transform {
        let g = match *f {
            TransformFunction::Matrix3d(v) => v.map(f64::from),
            TransformFunction::Matrix(v) => lift(v.map(f64::from)),
            TransformFunction::Translate(ref x, ref y) => {
                lift([1.0, 0.0, 0.0, 1.0, resolve(x, w), resolve(y, h)])
            }
            TransformFunction::Scale(x, y) => {
                lift([f64::from(x), 0.0, 0.0, f64::from(y), 0.0, 0.0])
            }
            TransformFunction::Rotate(deg) => {
                let (sin, cos) = f64::from(deg).rem_euclid(360.0).to_radians().sin_cos();
                lift([cos, sin, -sin, cos, 0.0, 0.0])
            }
            TransformFunction::Skew(x, y) => lift([
                1.0,
                f64::from(y).rem_euclid(360.0).to_radians().tan(),
                f64::from(x).rem_euclid(360.0).to_radians().tan(),
                1.0,
                0.0,
                0.0,
            ]),
        };
        m = mul(m, g);
    }
    // 3D functions that end up in the plane, such as `translateZ(0)`, make a 2D matrix.
    let flat = lift([m[0], m[1], m[4], m[5], m[12], m[13]]);
    if m.iter().zip(flat).any(|(a, b)| (a - b).abs() > 1e-12) {
        let parts: Vec<String> = m.iter().map(|v| number(*v)).collect();
        return format!("matrix3d({})", parts.join(", "));
    }
    let m = [m[0], m[1], m[4], m[5], m[12], m[13]];
    let parts: Vec<String> = m.iter().map(|v| number(*v)).collect();
    format!("matrix({})", parts.join(", "))
}

fn translate(s: &ComputedStyle) -> String {
    let Some(t) = s.translate() else {
        return "none".into();
    };
    let mut out = lp(t.x.clone());
    if t.z != 0.0 || t.y != LengthPercentage::Px(0.0) {
        let _ = write!(out, " {}", lp(t.y.clone()));
    }
    if t.z != 0.0 {
        let _ = write!(out, " {}", px(t.z));
    }
    out
}

fn rotate(s: &ComputedStyle) -> String {
    let Some(r) = s.rotate() else {
        return "none".into();
    };
    let axis = match r.axis {
        [0.0, 0.0, 1.0] => String::new(),
        [1.0, 0.0, 0.0] => "x ".into(),
        [0.0, 1.0, 0.0] => "y ".into(),
        axis => axis.map(|v| number(f64::from(v)) + " ").concat(),
    };
    format!("{axis}{}deg", number(f64::from(r.angle)))
}

fn scale(s: &ComputedStyle) -> String {
    let Some([x, y, z]) = s.scale().map(|v| v.map(|v| number(f64::from(v)))) else {
        return "none".into();
    };
    match (y == x, z == "1") {
        (true, true) => x,
        (false, true) => format!("{x} {y}"),
        _ => format!("{x} {y} {z}"),
    }
}

fn origin_string(origin: &TransformOrigin, used: Option<&UsedValues>) -> String {
    let (w, h) = used.map_or((0.0, 0.0), |u| u.border_box);
    let one = |v: LengthPercentage, base: f32| match (used, v) {
        (Some(_), LengthPercentage::Percent(p)) => px(p / 100.0 * base),
        (Some(_), LengthPercentage::Calc(c)) => px(c.resolve(base)),
        (_, v) => lp(v),
    };
    format!("{} {}", one(origin.x.clone(), w), one(origin.y.clone(), h))
}

fn transform_origin(s: &ComputedStyle, used: Option<&UsedValues>) -> String {
    origin_string(&s.transform_origin, used)
}

fn perspective_origin(s: &ComputedStyle, used: Option<&UsedValues>) -> String {
    origin_string(&s.perspective_origin, used)
}

fn list_style_type(t: &ListStyleType) -> String {
    match t {
        ListStyleType::None => "none".into(),
        ListStyleType::Disc => "disc".into(),
        ListStyleType::Circle => "circle".into(),
        ListStyleType::Square => "square".into(),
        ListStyleType::Decimal => "decimal".into(),
        ListStyleType::DecimalLeadingZero => "decimal-leading-zero".into(),
        ListStyleType::LowerAlpha => "lower-alpha".into(),
        ListStyleType::UpperAlpha => "upper-alpha".into(),
        ListStyleType::LowerRoman => "lower-roman".into(),
        ListStyleType::UpperRoman => "upper-roman".into(),
        ListStyleType::Named(n) => family_name(n),
        ListStyleType::Str(s) => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")),
        ListStyleType::Symbols(s) => {
            let mut out = String::from("symbols(");
            if let Some(sy) = s.system {
                out.push_str(sy.keyword());
                out.push(' ');
            }
            for (i, sym) in s.symbols.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                out.push_str(&string(sym));
            }
            out.push(')');
            out
        }
    }
}

fn gap(g: Gap) -> String {
    match g {
        Gap::Normal => "normal".into(),
        Gap::Size(v) => lp(v),
    }
}

fn spacing(v: f32) -> String {
    if v == 0.0 { "normal".into() } else { px(v) }
}

/// `width` / `min-width` / `max-width`: the keyword, or the length-percentage.
fn size_keyword(k: SizeKeyword) -> Option<String> {
    match k {
        SizeKeyword::None => None,
        SizeKeyword::MinContent => Some("min-content".into()),
        SizeKeyword::MaxContent => Some("max-content".into()),
        SizeKeyword::FitContent => Some("fit-content".into()),
        SizeKeyword::FitContentLp(v) => Some(format!("fit-content({})", lp(v))),
        SizeKeyword::Stretch => Some("stretch".into()),
        SizeKeyword::StretchLp(v) => Some(format!("stretch({})", lp(v))),
        SizeKeyword::CalcSize(c) => Some(calc_size_text(&c)),
    }
}

/// Appends `text` to the sum `out` with its sign, or starts it.
fn push_term(out: &mut String, first: bool, negative: bool, text: &str) {
    if first {
        if negative {
            out.push('-');
        }
        out.push_str(text);
    } else if negative {
        out.push_str(" - ");
        out.push_str(text);
    } else {
        out.push_str(" + ");
        out.push_str(text);
    }
}

/// A linear combination of `px`, percent and `size` as a sum, with a leading `-` when
/// negative; `size` first, then `px`, then percent.
fn lin_size_text(l: &crate::calc::Lin) -> String {
    let mut out = String::new();
    let mut first = true;
    if l.sz != 0.0 {
        let t = if l.sz.abs() == 1.0 {
            "size".to_string()
        } else {
            format!("{} * size", number(l.sz.abs()))
        };
        push_term(&mut out, first, l.sz < 0.0, &t);
        first = false;
    }
    if l.px != 0.0 {
        let t = format!("{}px", number(l.px.abs()));
        push_term(&mut out, first, l.px < 0.0, &t);
        first = false;
    }
    if l.pct != 0.0 {
        let t = format!("{}%", number(l.pct.abs()));
        push_term(&mut out, first, l.pct < 0.0, &t);
    }
    if out.is_empty() { "0px".into() } else { out }
}

/// A `calc-size()` calculation as its `<calc-sum>`: the value and any `round()`-like term,
/// with `min()` / `max()` bounds wrapped around it.
fn calc_size_calc_text(c: &crate::calc::SCalc) -> String {
    let mut sum = lin_size_text(&c.value);
    let mut add = |k: f64, call: String| {
        if k != 0.0 {
            push_term(&mut sum, false, k < 0.0, &times_text(k, call));
        }
    };
    if let Some(n) = &c.nl {
        add(
            n.k,
            nl_text(n.op, &lin_size_text(&n.a), &lin_size_text(&n.b)),
        );
    }
    if let Some(h) = &c.hypot {
        let args: Vec<String> = h.args.iter().map(lin_size_text).collect();
        add(h.k, format!("hypot({})", args.join(", ")));
    }
    if let Some(t) = &c.term {
        add(
            t.k,
            term_text(t.op, t.args.iter().map(calc_size_calc_text).collect()),
        );
    }
    let mut out = sum;
    if !c.hi.is_empty() {
        let args: Vec<String> = std::iter::once(out)
            .chain(c.hi.iter().map(lin_size_text))
            .collect();
        out = format!("min({})", args.join(", "));
    }
    if !c.lo.is_empty() {
        let args: Vec<String> = std::iter::once(out)
            .chain(c.lo.iter().map(lin_size_text))
            .collect();
        out = format!("max({})", args.join(", "));
    }
    out
}

fn calc_size_basis_text(b: &crate::CalcSizeBasis) -> String {
    match b {
        crate::CalcSizeBasis::Auto => "auto".into(),
        crate::CalcSizeBasis::MinContent => "min-content".into(),
        crate::CalcSizeBasis::MaxContent => "max-content".into(),
        crate::CalcSizeBasis::FitContent => "fit-content".into(),
        crate::CalcSizeBasis::Stretch => "stretch".into(),
        crate::CalcSizeBasis::Any => "any".into(),
        crate::CalcSizeBasis::Length(v) => lp(v.clone()),
        crate::CalcSizeBasis::CalcSize(c) => calc_size_text(c),
    }
}

fn calc_size_text(c: &crate::CalcSize) -> String {
    format!(
        "calc-size({}, {})",
        calc_size_basis_text(&c.basis),
        calc_size_calc_text(&c.calc)
    )
}

fn side_index(side: usize) -> usize {
    side.min(3)
}

fn margin(s: &ComputedStyle, u: Option<&UsedValues>, side: usize) -> String {
    let side = side_index(side);
    match u {
        Some(u) => px(u.margin[side]),
        None => lpa(match side {
            0 => s.margin.top.clone(),
            1 => s.margin.right.clone(),
            2 => s.margin.bottom.clone(),
            _ => s.margin.left.clone(),
        }),
    }
}

fn padding(s: &ComputedStyle, u: Option<&UsedValues>, side: usize) -> String {
    let side = side_index(side);
    match u {
        Some(u) => px(u.padding[side]),
        None => lp(match side {
            0 => s.padding.top.clone(),
            1 => s.padding.right.clone(),
            2 => s.padding.bottom.clone(),
            _ => s.padding.left.clone(),
        }),
    }
}

fn inset(s: &ComputedStyle, u: Option<&UsedValues>, side: usize) -> String {
    let side = side_index(side);
    if let Some([t, r, b, l]) = u.and_then(|u| u.inset) {
        return px([t, r, b, l][side]);
    }
    lpa(match side {
        0 => s.inset.top.clone(),
        1 => s.inset.right.clone(),
        2 => s.inset.bottom.clone(),
        _ => s.inset.left.clone(),
    })
}

fn radius_axis(v: LengthPercentage, u: Option<&UsedValues>, base: f32) -> String {
    match (u, v) {
        (Some(_), LengthPercentage::Percent(p)) => px(p / 100.0 * base),
        (Some(_), LengthPercentage::Calc(c)) => px(c.resolve(base)),
        (_, v) => lp(v),
    }
}
fn radius(c: crate::CornerRadius, u: Option<&UsedValues>) -> String {
    let (w, h) = u.map_or((0.0, 0.0), |u| u.border_box);
    pair(
        radius_axis(c.horizontal, u, w),
        radius_axis(c.vertical, u, h),
    )
}

/// The computed value of a corner shape: always `superellipse(<parameter>)` (CSS Borders 4
/// §3.7), with `infinity` and `-infinity` for `square` and `notch`.
fn corner_shape_text(k: crate::CornerShape) -> String {
    match k {
        crate::CornerShape::Superellipse(v) => format!("superellipse({})", scalar(v)),
        crate::CornerShape::Square => "superellipse(infinity)".into(),
        crate::CornerShape::Notch => "superellipse(-infinity)".into(),
    }
}

fn corner_radius_is_zero(c: &crate::CornerRadius) -> bool {
    let zero = |v: &LengthPercentage| matches!(v, LengthPercentage::Px(p) if *p == 0.0);
    zero(&c.horizontal) && zero(&c.vertical)
}

/// The radius component of a two-corner computed shorthand (`h1 h2 / v1 v2`, collapsed).
fn two_corner_radii(a: &crate::CornerRadius, b: &crate::CornerRadius) -> String {
    let h = pair(lp(a.horizontal.clone()), lp(b.horizontal.clone()));
    let v = pair(lp(a.vertical.clone()), lp(b.vertical.clone()));
    if h == v { h } else { format!("{h} / {v}") }
}

/// The computed text of a `corner`, `corner-<side>` or `corner-<corner>` shorthand: the shape
/// component when any corner is not `round`, then the radius component when any corner radius
/// is not zero. Both omitted is `0px`. The radius keeps computed percentages.
fn corner_sizing_text(shapes: &[crate::CornerShape], radii: &[&crate::CornerRadius]) -> String {
    let shape = if shapes.iter().all(|&s| s == crate::CornerShape::ROUND) {
        None
    } else {
        Some(match shapes.len() {
            1 => corner_shape_text(shapes[0]),
            2 => pair(corner_shape_text(shapes[0]), corner_shape_text(shapes[1])),
            _ => quad([0, 1, 2, 3].map(|i| corner_shape_text(shapes[i]))),
        })
    };
    let radius = if radii.iter().all(|r| corner_radius_is_zero(r)) {
        None
    } else {
        Some(match radii.len() {
            1 => radius(radii[0].clone(), None),
            2 => two_corner_radii(radii[0], radii[1]),
            _ => images::radii(
                &crate::BorderRadius {
                    top_left: radii[0].clone(),
                    top_right: radii[1].clone(),
                    bottom_right: radii[2].clone(),
                    bottom_left: radii[3].clone(),
                },
                None,
            ),
        })
    };
    match (shape, radius) {
        (Some(s), Some(r)) => format!("{s} {r}"),
        (Some(s), None) => s,
        (None, Some(r)) => r,
        (None, None) => "0px".into(),
    }
}

/// The four corner shapes in `corner-shape` shorthand order.
fn corner_shapes_quad(s: &ComputedStyle) -> [crate::CornerShape; 4] {
    let c = s.corner_shape;
    [c.top_left, c.top_right, c.bottom_right, c.bottom_left]
}

fn corner_shape_shorthand(s: &ComputedStyle) -> String {
    quad(corner_shapes_quad(s).map(corner_shape_text))
}

fn corner_shape_side(s: &ComputedStyle, names: [&str; 2]) -> String {
    let pick = |name: &str| match name {
        "corner-top-left-shape" => s.corner_shape.top_left,
        "corner-top-right-shape" => s.corner_shape.top_right,
        "corner-bottom-right-shape" => s.corner_shape.bottom_right,
        _ => s.corner_shape.bottom_left,
    };
    pair(
        corner_shape_text(pick(names[0])),
        corner_shape_text(pick(names[1])),
    )
}

fn flex_basis(b: FlexBasis) -> String {
    match b {
        FlexBasis::Auto => "auto".into(),
        FlexBasis::Content => "content".into(),
        FlexBasis::Intrinsic(k) => size_keyword(k).unwrap_or_else(|| "content".into()),
        FlexBasis::Size(v) => lp(v),
    }
}

fn vertical_align(v: VerticalAlign) -> String {
    match v {
        VerticalAlign::Baseline => "baseline".into(),
        VerticalAlign::Sub => "sub".into(),
        VerticalAlign::Super => "super".into(),
        VerticalAlign::TextTop => "text-top".into(),
        VerticalAlign::TextBottom => "text-bottom".into(),
        VerticalAlign::Middle => "middle".into(),
        VerticalAlign::Top => "top".into(),
        VerticalAlign::Bottom => "bottom".into(),
        VerticalAlign::Length(l) => lp(l),
    }
}

fn svg(s: &ComputedStyle, p: Prop) -> String {
    let style = s.svg.as_deref().unwrap_or(crate::SvgStyle::initial());
    let own = s
        .svg_own
        .as_deref()
        .unwrap_or(crate::SvgOwnStyle::initial());
    crate::svg::value(p, style, own, Some(s.color)).unwrap_or_default()
}

/// Serializes a `<text-edge>` value canonically (CSS Inline Layout 3 §5.2): one keyword when
/// one suffices (`text`, `ideographic`, `ideographic-ink`, `cap`, `ex`), else the over and
/// under keywords (a lone `alphabetic` is not valid, so `text alphabetic` stays two words).
fn text_edge(over: crate::TextBoxOver, under: crate::TextBoxUnder) -> String {
    use crate::{TextBoxOver as O, TextBoxUnder as U};
    match (over, under) {
        (O::Text, U::Text) => "text".into(),
        (O::Ideographic, U::Ideographic) => "ideographic".into(),
        (O::IdeographicInk, U::IdeographicInk) => "ideographic-ink".into(),
        (O::Cap, U::Text) => "cap".into(),
        (O::Ex, U::Text) => "ex".into(),
        _ => {
            let over = match over {
                O::Text => "text",
                O::Cap => "cap",
                O::Ex => "ex",
                O::Ideographic => "ideographic",
                O::IdeographicInk => "ideographic-ink",
            };
            let under = match under {
                U::Text => "text",
                U::Alphabetic => "alphabetic",
                U::Ideographic => "ideographic",
                U::IdeographicInk => "ideographic-ink",
            };
            format!("{over} {under}")
        }
    }
}

/// The serialized properties. One row per property: the name (a longhand, lower case) and the
/// function that writes its resolved value. [`UsedValues`] is `Some` only for an element with a
/// box of its own.
pub static PROPERTIES: &[(&str, Serialize)] = &[
    ("-webkit-text-fill-color", |s, _| color(s.text_fill_color())),
    ("-webkit-text-stroke-color", |s, _| {
        color(s.webkit_text_stroke_color.unwrap_or(s.color))
    }),
    ("-webkit-text-stroke-width", |s, _| {
        px(s.webkit_text_stroke_width)
    }),
    ("accent-color", |s, _| {
        s.accent_color.map_or_else(|| "auto".into(), color)
    }),
    ("align-content", |s, _| {
        match s.align_content {
            AlignContent::Stretch => "normal",
            AlignContent::FlexStart => "flex-start",
            AlignContent::FlexEnd => "flex-end",
            AlignContent::Center => "center",
            AlignContent::SpaceBetween => "space-between",
            AlignContent::SpaceAround => "space-around",
            AlignContent::SpaceEvenly => "space-evenly",
            AlignContent::SafeCenter => "safe center",
            AlignContent::SafeEnd => "safe end",
            AlignContent::SafeFlexEnd => "safe flex-end",
            AlignContent::Start => "start",
            AlignContent::Baseline => "baseline",
            AlignContent::End => "end",
        }
        .into()
    }),
    ("align-items", |s, _| match s.align_items {
        AlignItems::Stretch => "normal".into(),
        a => align_items(a).into(),
    }),
    ("align-self", |s, _| {
        s.align_self.map_or("auto", align_items).into()
    }),
    ("alignment-baseline", |s, _| {
        s.alignment_baseline.to_css().into()
    }),
    ("anchor-name", |s, _| {
        if s.anchor_name.is_empty() {
            "none".into()
        } else {
            s.anchor_name
                .iter()
                .map(|n| ident(n))
                .collect::<Vec<_>>()
                .join(", ")
        }
    }),
    ("anchor-scope", |s, _| match &s.anchor_scope {
        crate::AnchorScope::None => "none".into(),
        crate::AnchorScope::All => "all".into(),
        crate::AnchorScope::Names(names) => {
            if names.is_empty() {
                "none".into()
            } else {
                names
                    .iter()
                    .map(|n| ident(n))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }),
    ("animation-composition", |s, _| {
        crate::animation::serialize_animation_composition(s)
    }),
    ("animation-delay", |s, _| crate::animation::serialize(s, 3)),
    ("animation-direction", |s, _| {
        crate::animation::serialize(s, 5)
    }),
    ("animation-duration", |s, _| {
        crate::animation::serialize(s, 1)
    }),
    ("animation-fill-mode", |s, _| {
        crate::animation::serialize(s, 6)
    }),
    ("animation-iteration-count", |s, _| {
        crate::animation::serialize(s, 4)
    }),
    ("animation-name", |s, _| crate::animation::serialize(s, 0)),
    ("animation-play-state", |s, _| {
        crate::animation::serialize(s, 7)
    }),
    ("animation-range-end", |s, _| {
        crate::animation::serialize_animation_range(s, 1)
    }),
    ("animation-range-start", |s, _| {
        crate::animation::serialize_animation_range(s, 0)
    }),
    ("animation-timeline", |s, _| {
        crate::animation::serialize_animation_timeline(s)
    }),
    ("animation-timing-function", |s, _| {
        crate::animation::serialize(s, 2)
    }),
    ("appearance", |s, _| {
        match s.appearance {
            crate::Appearance::None => "none",
            crate::Appearance::Auto => "auto",
            crate::Appearance::Compat(c) => match c {
                crate::CompatAppearance::Searchfield => "searchfield",
                crate::CompatAppearance::Textarea => "textarea",
                crate::CompatAppearance::PushButton => "push-button",
                crate::CompatAppearance::SquareButton => "square-button",
                crate::CompatAppearance::MenulistButton => "menulist-button",
                crate::CompatAppearance::Button => "button",
                crate::CompatAppearance::Textfield => "textfield",
                crate::CompatAppearance::Checkbox => "checkbox",
                crate::CompatAppearance::Radio => "radio",
                crate::CompatAppearance::Menulist => "menulist",
                crate::CompatAppearance::Listbox => "listbox",
                crate::CompatAppearance::Meter => "meter",
                crate::CompatAppearance::ProgressBar => "progress-bar",
                crate::CompatAppearance::SliderHorizontal => "slider-horizontal",
            },
        }
        .into()
    }),
    ("aspect-ratio", |s, _| text::ratio(s)),
    ("backdrop-filter", |s, _| images::backdrops(s)),
    ("backface-visibility", |s, _| {
        if s.backface_hidden {
            "hidden"
        } else {
            "visible"
        }
        .into()
    }),
    ("background-attachment", |s, _| {
        images::background(s, images::Layer::Attachment)
    }),
    ("background-blend-mode", |s, _| {
        images::background(s, images::Layer::BlendMode)
    }),
    ("background-clip", |s, _| {
        images::background(s, images::Layer::Clip)
    }),
    ("background-color", |s, _| color(s.background_color)),
    ("background-image", |s, _| {
        images::background(s, images::Layer::Image)
    }),
    ("background-origin", |s, _| {
        images::background(s, images::Layer::Origin)
    }),
    ("background-position", |s, _| {
        images::background(s, images::Layer::Position)
    }),
    ("background-position-x", |s, _| {
        images::background(s, images::Layer::PositionX)
    }),
    ("background-position-y", |s, _| {
        images::background(s, images::Layer::PositionY)
    }),
    ("background-repeat", |s, _| {
        images::background(s, images::Layer::Repeat)
    }),
    ("background-size", |s, _| {
        images::background(s, images::Layer::Size)
    }),
    ("baseline-source", |s, _| s.baseline_source.to_css().into()),
    ("border-bottom-color", |s, _| color(s.border_color.bottom)),
    ("border-bottom-left-radius", |s, u| {
        radius(s.border_radius.bottom_left.clone(), u)
    }),
    ("border-bottom-right-radius", |s, u| {
        radius(s.border_radius.bottom_right.clone(), u)
    }),
    ("border-bottom-style", |s, _| {
        border_style(s.border_style.bottom).into()
    }),
    ("border-bottom-width", |s, _| px(s.border_width.bottom)),
    ("border-collapse", |s, _| {
        match s.border_collapse {
            crate::BorderCollapse::Separate => "separate",
            crate::BorderCollapse::Collapse => "collapse",
        }
        .into()
    }),
    ("border-image-outset", |s, _| images::border_outset(s)),
    ("border-image-repeat", |s, _| images::border_repeat(s)),
    ("border-image-slice", |s, _| images::border_slice(s)),
    ("border-image-source", |s, _| images::border_source(s)),
    ("border-image-width", |s, _| images::border_width(s)),
    ("border-left-color", |s, _| color(s.border_color.left)),
    ("border-left-style", |s, _| {
        border_style(s.border_style.left).into()
    }),
    ("border-left-width", |s, _| px(s.border_width.left)),
    ("border-right-color", |s, _| color(s.border_color.right)),
    ("border-right-style", |s, _| {
        border_style(s.border_style.right).into()
    }),
    ("border-right-width", |s, _| px(s.border_width.right)),
    ("border-spacing", |s, _| {
        let (x, y) = (px(s.border_spacing.0), px(s.border_spacing.1));
        if x == y { x } else { format!("{x} {y}") }
    }),
    ("border-top-color", |s, _| color(s.border_color.top)),
    ("border-top-left-radius", |s, u| {
        radius(s.border_radius.top_left.clone(), u)
    }),
    ("border-top-right-radius", |s, u| {
        radius(s.border_radius.top_right.clone(), u)
    }),
    ("border-top-style", |s, _| {
        border_style(s.border_style.top).into()
    }),
    ("border-top-width", |s, _| px(s.border_width.top)),
    ("bottom", |s, u| inset(s, u, 2)),
    ("box-decoration-break", |s, _| {
        match s.box_decoration_break {
            crate::BoxDecorationBreak::Slice => "slice",
            crate::BoxDecorationBreak::Clone => "clone",
        }
        .into()
    }),
    ("box-shadow", |s, _| images::box_shadow(s)),
    ("box-sizing", |s, _| {
        match s.box_sizing {
            crate::BoxSizing::ContentBox => "content-box",
            crate::BoxSizing::BorderBox => "border-box",
        }
        .into()
    }),
    ("break-after", |s, _| break_between(s.break_after).into()),
    ("break-before", |s, _| break_between(s.break_before).into()),
    ("break-inside", |s, _| {
        match s.break_inside {
            crate::BreakInside::Auto => "auto",
            crate::BreakInside::Avoid => "avoid",
            crate::BreakInside::AvoidPage => "avoid-page",
            crate::BreakInside::AvoidColumn => "avoid-column",
            crate::BreakInside::AvoidRegion => "avoid-region",
        }
        .into()
    }),
    ("caption-side", |s, _| {
        match s.caption_side {
            crate::CaptionSide::Top => "top",
            crate::CaptionSide::Bottom => "bottom",
        }
        .into()
    }),
    ("caret-color", |s, _| {
        color(s.caret_color.unwrap_or(s.color))
    }),
    ("clear", |s, _| {
        match s.clear {
            Clear::None => "none",
            Clear::Left => "left",
            Clear::Right => "right",
            Clear::Both => "both",
            Clear::InlineStart => "inline-start",
            Clear::InlineEnd => "inline-end",
        }
        .into()
    }),
    ("clip", |s, _| match s.clip {
        None => "auto".into(),
        Some(sides) => {
            let side = |v: Option<f32>| v.map_or_else(|| "auto".into(), px);
            format!("rect({})", sides.map(side).join(", "))
        }
    }),
    ("clip-path", |s, _| images::clip(s)),
    ("clip-rule", |s, _| svg(s, Prop::ClipRule)),
    ("color", |s, _| color(s.color)),
    ("color-scheme", |s, _| {
        match s.color_scheme {
            crate::ColorScheme::Normal => "normal",
            crate::ColorScheme::Light => "light",
            crate::ColorScheme::Dark => "dark",
            crate::ColorScheme::LightDark => "light dark",
            crate::ColorScheme::DarkLight => "dark light",
            crate::ColorScheme::OnlyLight => "only light",
            crate::ColorScheme::OnlyDark => "only dark",
        }
        .into()
    }),
    ("column-count", |s, _| {
        s.column_count
            .map_or_else(|| "auto".into(), |v| v.to_string())
    }),
    ("column-fill", |s, _| {
        match s.column_fill {
            crate::ColumnFill::Balance => "balance",
            crate::ColumnFill::Auto => "auto",
        }
        .into()
    }),
    ("column-gap", |s, _| gap(s.column_gap.clone())),
    ("column-rule-color", |s, _| {
        s.column_rule_color.serialize_with(|c| color(*c))
    }),
    ("column-rule-style", |s, _| {
        s.column_rule_style
            .serialize_with(|b| border_style(*b).into())
    }),
    ("column-rule-width", |s, _| {
        s.column_rule_width.serialize_with(|w| px(*w))
    }),
    ("column-span", |s, _| {
        match s.column_span {
            crate::ColumnSpan::None => "none",
            crate::ColumnSpan::All => "all",
        }
        .into()
    }),
    ("column-width", |s, _| {
        s.column_width.map_or_else(|| "auto".into(), px)
    }),
    ("contain", |s, _| s.contain.text()),
    ("contain-intrinsic-height", |s, _| {
        contain_intrinsic_text(s.contain_intrinsic_height)
    }),
    ("contain-intrinsic-width", |s, _| {
        contain_intrinsic_text(s.contain_intrinsic_width)
    }),
    ("container-name", |s, _| {
        if s.container_name.is_empty() {
            "none".into()
        } else {
            s.container_name
                .iter()
                .map(|n| ident(n))
                .collect::<Vec<_>>()
                .join(" ")
        }
    }),
    ("container-type", |s, _| s.container_type.as_str().into()),
    ("content", |s, _| text::content(s)),
    ("content-visibility", |s, _| {
        match s.content_visibility {
            crate::ContentVisibility::Visible => "visible",
            crate::ContentVisibility::Hidden => "hidden",
            crate::ContentVisibility::Auto => "auto",
        }
        .into()
    }),
    ("corner-bottom-left-shape", |s, _| {
        corner_shape_text(s.corner_shape.bottom_left)
    }),
    ("corner-bottom-right-shape", |s, _| {
        corner_shape_text(s.corner_shape.bottom_right)
    }),
    ("corner-top-left-shape", |s, _| {
        corner_shape_text(s.corner_shape.top_left)
    }),
    ("corner-top-right-shape", |s, _| {
        corner_shape_text(s.corner_shape.top_right)
    }),
    ("counter-increment", |s, _| {
        text::counters(&s.counter_increment)
    }),
    ("counter-reset", |s, _| text::counters(&s.counter_reset)),
    ("counter-set", |s, _| text::counters(&s.counter_set)),
    ("cursor", |s, _| {
        let mut out = String::new();
        for c in s.cursor_images.iter() {
            out.push_str(&url(&c.url));
            if let Some((x, y)) = c.hotspot {
                out.push_str(&format!(" {} {}", scalar(x), scalar(y)));
            }
            out.push_str(", ");
        }
        out.push_str(cursor(s.cursor));
        out
    }),
    ("cx", |s, _| svg(s, Prop::Cx)),
    ("cy", |s, _| svg(s, Prop::Cy)),
    ("d", |s, _| svg(s, Prop::D)),
    ("direction", |s, _| {
        match s.direction {
            Direction::Ltr => "ltr",
            Direction::Rtl => "rtl",
        }
        .into()
    }),
    ("display", |s, _| {
        match s.display {
            Display::Flex if s.webkit_box => "-webkit-box",
            Display::InlineFlex if s.webkit_box => "-webkit-inline-box",
            Display::Block if s.webkit_box => "flow-root",
            d => display(d),
        }
        .into()
    }),
    ("dominant-baseline", |s, _| {
        s.dominant_baseline.to_css().into()
    }),
    ("empty-cells", |s, _| {
        match s.empty_cells {
            crate::EmptyCells::Show => "show",
            crate::EmptyCells::Hide => "hide",
        }
        .into()
    }),
    ("field-sizing", |s, _| {
        match s.field_sizing {
            crate::FieldSizing::Fixed => "fixed",
            crate::FieldSizing::Content => "content",
        }
        .into()
    }),
    ("fill", |s, _| svg(s, Prop::Fill)),
    ("fill-opacity", |s, _| svg(s, Prop::FillOpacity)),
    ("fill-rule", |s, _| svg(s, Prop::FillRule)),
    ("filter", |s, _| images::filters(s)),
    ("fit-tolerance", |s, _| grid::tolerance(s)),
    ("flex-basis", |s, _| flex_basis(s.flex_basis.clone())),
    ("flex-direction", |s, _| {
        match s.flex_direction {
            FlexDirection::Row => "row",
            FlexDirection::RowReverse => "row-reverse",
            FlexDirection::Column => "column",
            FlexDirection::ColumnReverse => "column-reverse",
        }
        .into()
    }),
    ("flex-grow", |s, _| number(f64::from(s.flex_grow))),
    ("flex-shrink", |s, _| number(f64::from(s.flex_shrink))),
    ("flex-wrap", |s, _| {
        match s.flex_wrap {
            FlexWrap::NoWrap => "nowrap",
            FlexWrap::Wrap => "wrap",
            FlexWrap::WrapReverse => "wrap-reverse",
        }
        .into()
    }),
    ("float", |s, _| {
        match s.float {
            Float::None => "none",
            Float::Left => "left",
            Float::Right => "right",
            Float::InlineStart => "inline-start",
            Float::InlineEnd => "inline-end",
        }
        .into()
    }),
    ("font-family", |s, _| font_family(s)),
    ("font-feature-settings", |s, _| text::features(s)),
    ("font-kerning", |s, _| {
        match s.font_kerning {
            crate::FontKerning::Auto => "auto",
            crate::FontKerning::Normal => "normal",
            crate::FontKerning::None => "none",
        }
        .into()
    }),
    ("font-optical-sizing", |s, _| {
        match s.font_optical_sizing {
            crate::FontOpticalSizing::Auto => "auto",
            crate::FontOpticalSizing::None => "none",
        }
        .into()
    }),
    ("font-palette", |s, _| s.font_palette.as_str().to_owned()),
    ("font-size", |s, _| px(s.font_size)),
    ("font-size-adjust", |s, _| match s.font_size_adjust {
        crate::FontSizeAdjust::None => "none".into(),
        crate::FontSizeAdjust::ExHeight(v) => scalar(v),
        crate::FontSizeAdjust::Metric(m, v) => format!("{}{}", m.prefix(), scalar(v)),
        crate::FontSizeAdjust::FromFont(m) => format!("{}from-font", m.prefix()),
    }),
    ("font-stretch", |s, _| percent(s.font_stretch)),
    ("font-style", |s, _| match s.font_style {
        FontStyle::Normal => "normal".into(),
        FontStyle::Italic => "italic".into(),
        FontStyle::Oblique(d) if (d - FontStyle::DEFAULT_OBLIQUE_DEG).abs() < f32::EPSILON => {
            "oblique".into()
        }
        FontStyle::Oblique(d) => format!("oblique {}deg", number(f64::from(d))),
    }),
    ("font-synthesis-position", |s, _| {
        if s.font_synthesis_position {
            "auto".into()
        } else {
            "none".into()
        }
    }),
    ("font-synthesis-small-caps", |s, _| {
        if s.font_synthesis_small_caps {
            "auto".into()
        } else {
            "none".into()
        }
    }),
    ("font-synthesis-style", |s, _| {
        if s.font_synthesis_style {
            "auto".into()
        } else {
            "none".into()
        }
    }),
    ("font-synthesis-weight", |s, _| {
        if s.font_synthesis_weight {
            "auto".into()
        } else {
            "none".into()
        }
    }),
    ("font-variant-alternates", |s, _| {
        text::alternates(&s.font_variant_alternates)
    }),
    ("font-variant-caps", |s, _| {
        match s.font_variant_caps {
            crate::FontVariantCaps::Normal => "normal",
            crate::FontVariantCaps::SmallCaps => "small-caps",
            crate::FontVariantCaps::AllSmallCaps => "all-small-caps",
            crate::FontVariantCaps::PetiteCaps => "petite-caps",
            crate::FontVariantCaps::AllPetiteCaps => "all-petite-caps",
            crate::FontVariantCaps::Unicase => "unicase",
            crate::FontVariantCaps::TitlingCaps => "titling-caps",
        }
        .into()
    }),
    ("font-variant-east-asian", |s, _| {
        text::east_asian(s.font_variant_east_asian)
    }),
    ("font-variant-emoji", |s, _| {
        match s.font_variant_emoji {
            crate::FontVariantEmoji::Normal => "normal",
            crate::FontVariantEmoji::Text => "text",
            crate::FontVariantEmoji::Emoji => "emoji",
            crate::FontVariantEmoji::Unicode => "unicode",
        }
        .into()
    }),
    ("font-variant-ligatures", |s, _| {
        text::ligatures(s.font_variant_ligatures)
    }),
    ("font-variant-numeric", |s, _| {
        text::numeric(s.font_variant_numeric)
    }),
    ("font-variant-position", |s, _| {
        text::position(s.font_variant_position)
    }),
    ("font-variation-settings", |s, _| text::variations(s)),
    ("font-weight", |s, _| s.font_weight.to_string()),
    ("grid-auto-columns", |s, _| {
        grid::automatic(&s.grid_auto_columns)
    }),
    ("grid-auto-flow", |s, _| grid::flow(s.grid_auto_flow).into()),
    ("grid-auto-rows", |s, _| grid::automatic(&s.grid_auto_rows)),
    ("grid-column-end", |s, _| grid::line(&s.grid_column.end)),
    ("grid-column-start", |s, _| grid::line(&s.grid_column.start)),
    ("grid-lanes-direction", |s, _| grid::lanes(s)),
    ("grid-row-end", |s, _| grid::line(&s.grid_row.end)),
    ("grid-row-start", |s, _| grid::line(&s.grid_row.start)),
    ("grid-template-areas", |s, _| grid::areas(s)),
    ("grid-template-columns", |s, _| grid::columns(s)),
    ("grid-template-rows", |s, _| grid::rows(s)),
    ("hanging-punctuation", |s, _| {
        let h = s.hanging_punctuation;
        let mut parts: Vec<&str> = Vec::new();
        if h.first {
            parts.push("first");
        }
        match h.end {
            crate::HangingEnd::Force => parts.push("force-end"),
            crate::HangingEnd::Allow => parts.push("allow-end"),
            crate::HangingEnd::None => {}
        }
        if h.last {
            parts.push("last");
        }
        if parts.is_empty() {
            "none".into()
        } else {
            parts.join(" ")
        }
    }),
    ("height", |s, u| match u {
        Some(u) => px(u.height),
        None => {
            size_keyword(s.size_keywords.height.clone()).unwrap_or_else(|| lpa(s.height.clone()))
        }
    }),
    ("hyphens", |s, _| {
        match s.hyphens {
            Hyphens::Auto => "auto",
            Hyphens::Manual => "manual",
            Hyphens::None => "none",
        }
        .into()
    }),
    ("image-orientation", |s, _| {
        match s.image_orientation {
            crate::ImageOrientation::FromImage => "from-image",
            crate::ImageOrientation::None => "none",
        }
        .into()
    }),
    ("image-rendering", |s, _| {
        match s.image_rendering {
            crate::ImageRendering::Auto => "auto",
            crate::ImageRendering::Pixelated => "pixelated",
            crate::ImageRendering::CrispEdges => "crisp-edges",
        }
        .into()
    }),
    ("initial-letter", |s, _| match s.initial_letter {
        crate::InitialLetter::Normal => "normal".into(),
        crate::InitialLetter::Drop { size, sink } => {
            let size = number(f64::from(size));
            match sink {
                crate::InitialLetterSink::Omitted => size,
                crate::InitialLetterSink::Drop => format!("{size} drop"),
                crate::InitialLetterSink::Raise => format!("{size} raise"),
                crate::InitialLetterSink::Lines(lines) => format!("{size} {lines}"),
            }
        }
    }),
    ("interpolate-size", |s, _| {
        match s.interpolate_size {
            crate::InterpolateSize::NumericOnly => "numeric-only",
            crate::InterpolateSize::AllowKeywords => "allow-keywords",
        }
        .into()
    }),
    ("isolation", |s, _| {
        if s.isolate { "isolate" } else { "auto" }.into()
    }),
    ("justify-content", |s, _| {
        match s.justify_content {
            JustifyContent::Normal => "normal",
            JustifyContent::Stretch => "stretch",
            JustifyContent::FlexStart => "flex-start",
            JustifyContent::FlexEnd => "flex-end",
            JustifyContent::Center => "center",
            JustifyContent::SpaceBetween => "space-between",
            JustifyContent::SpaceAround => "space-around",
            JustifyContent::SpaceEvenly => "space-evenly",
            JustifyContent::SafeCenter => "safe center",
            JustifyContent::SafeEnd => "safe end",
            JustifyContent::SafeFlexEnd => "safe flex-end",
            JustifyContent::Start => "start",
            JustifyContent::End => "end",
            JustifyContent::Left => "left",
            JustifyContent::Right => "right",
        }
        .into()
    }),
    ("justify-items", |s, _| match s.justify_items {
        AlignItems::Stretch => "normal".into(),
        a => align_items(a).into(),
    }),
    ("justify-self", |s, _| {
        s.justify_self.map_or("auto", align_items).into()
    }),
    ("left", |s, u| inset(s, u, 3)),
    ("letter-spacing", |s, _| spacing(s.letter_spacing)),
    ("line-break", |s, _| {
        match s.line_break {
            crate::LineBreak::Auto => "auto",
            crate::LineBreak::Loose => "loose",
            crate::LineBreak::Normal => "normal",
            crate::LineBreak::Strict => "strict",
            crate::LineBreak::Anywhere => "anywhere",
        }
        .into()
    }),
    ("line-clamp", |s, _| {
        let limit = if s.line_clamp_auto {
            s.line_clamp
                .map_or_else(|| "auto".into(), |n| format!("{n} auto"))
        } else {
            s.line_clamp
                .map_or_else(|| "none".into(), |v| v.to_string())
        };
        match &s.block_ellipsis {
            TextOverflowSide::Ellipsis => limit,
            TextOverflowSide::Clip => format!("{limit} no-ellipsis"),
            TextOverflowSide::String(s) => format!("{limit} {}", string(s)),
        }
    }),
    ("line-fit-edge", |s, _| match s.line_fit_edge {
        crate::LineFitEdge::Leading => "leading".into(),
        crate::LineFitEdge::Edges { over, under } => text_edge(over, under),
    }),
    ("line-height", |s, _| match s.line_height {
        LineHeight::Normal => "normal".into(),
        LineHeight::Px(v) => px(v),
    }),
    ("list-style-image", |s, _| {
        s.list_style_image_set
            .as_deref()
            .map(images::image_set)
            .or_else(|| s.list_style_image.as_ref().map(|u| url(u)))
            .unwrap_or_else(|| "none".into())
    }),
    ("list-style-position", |s, _| {
        match s.list_style_position {
            ListStylePosition::Outside => "outside",
            ListStylePosition::Inside => "inside",
        }
        .into()
    }),
    ("list-style-type", |s, _| {
        list_style_type(&s.list_style_type)
    }),
    ("margin-bottom", |s, u| margin(s, u, 2)),
    ("margin-left", |s, u| margin(s, u, 3)),
    ("margin-right", |s, u| margin(s, u, 1)),
    ("margin-top", |s, u| margin(s, u, 0)),
    ("mask-border-mode", |s, _| images::mask_border_mode(s)),
    ("mask-border-outset", |s, _| images::mask_border_outset(s)),
    ("mask-border-repeat", |s, _| images::mask_border_repeat(s)),
    ("mask-border-slice", |s, _| images::mask_border_slice(s)),
    ("mask-border-source", |s, _| images::mask_border_source(s)),
    ("mask-border-width", |s, _| images::mask_border_width(s)),
    ("mask-clip", |s, _| images::mask(s, images::Layer::Clip)),
    ("mask-composite", |s, _| {
        images::mask(s, images::Layer::Composite)
    }),
    ("mask-image", |s, _| images::mask(s, images::Layer::Image)),
    ("mask-mode", |s, _| images::mask(s, images::Layer::Mode)),
    ("mask-origin", |s, _| images::mask(s, images::Layer::Origin)),
    ("mask-position", |s, _| {
        images::mask(s, images::Layer::Position)
    }),
    ("mask-repeat", |s, _| images::mask(s, images::Layer::Repeat)),
    ("mask-size", |s, _| images::mask(s, images::Layer::Size)),
    ("math-depth", |s, _| s.math_depth.to_string()),
    ("math-style", |s, _| s.math_style.to_css().into()),
    ("max-height", |s, _| {
        size_keyword(s.size_keywords.max_height.clone()).unwrap_or_else(|| {
            match s.max_height.clone() {
                LengthPercentageAuto::Auto => "none".into(),
                v => lpa(v),
            }
        })
    }),
    ("max-width", |s, _| {
        size_keyword(s.size_keywords.max_width.clone()).unwrap_or_else(|| {
            match s.max_width.clone() {
                LengthPercentageAuto::Auto => "none".into(),
                v => lpa(v),
            }
        })
    }),
    ("min-height", |s, _| {
        size_keyword(s.size_keywords.min_height.clone())
            .unwrap_or_else(|| lpa(s.min_height.clone()))
    }),
    ("min-width", |s, _| {
        size_keyword(s.size_keywords.min_width.clone()).unwrap_or_else(|| lpa(s.min_width.clone()))
    }),
    ("mix-blend-mode", |s, _| blend(s.mix_blend_mode).into()),
    ("object-fit", |s, _| {
        match s.object_fit {
            ObjectFit::Fill => "fill",
            ObjectFit::Contain => "contain",
            ObjectFit::Cover => "cover",
            ObjectFit::None => "none",
            ObjectFit::ScaleDown => "scale-down",
        }
        .into()
    }),
    ("object-position", |s, _| images::point(s.object_position)),
    ("object-view-box", |s, _| images::view_box(s)),
    ("opacity", |s, _| number(f64::from(s.opacity))),
    ("order", |s, _| s.order.to_string()),
    ("orphans", |s, _| s.orphans.to_string()),
    ("outline-color", |s, _| color(s.outline_color)),
    ("outline-offset", |s, _| px(s.outline_offset)),
    ("outline-style", |s, _| border_style(s.outline_style).into()),
    ("outline-width", |s, _| px(s.outline_width)),
    ("overflow-anchor", |s, _| {
        if s.overflow_anchor { "auto" } else { "none" }.into()
    }),
    ("overflow-clip-margin", |s, _| {
        use crate::OverflowClipBox::*;
        let prefix = match s.overflow_clip_box {
            ContentBox => "content-box ",
            PaddingBox | TextField => "",
            BorderBox => "border-box ",
        };
        format!("{prefix}{}", px(s.overflow_clip_margin))
    }),
    ("overflow-wrap", |s, _| {
        match s.overflow_wrap {
            OverflowWrap::Normal => "normal",
            OverflowWrap::BreakWord => "break-word",
            OverflowWrap::Anywhere => "anywhere",
        }
        .into()
    }),
    ("overflow-x", |s, _| {
        overflow(s.specified_overflow().0).into()
    }),
    ("overflow-y", |s, _| {
        overflow(s.specified_overflow().1).into()
    }),
    ("overscroll-behavior-x", |s, _| {
        match s.overscroll_x {
            crate::OverscrollBehavior::Auto => "auto",
            crate::OverscrollBehavior::Contain => "contain",
            crate::OverscrollBehavior::None => "none",
        }
        .into()
    }),
    ("overscroll-behavior-y", |s, _| {
        match s.overscroll_y {
            crate::OverscrollBehavior::Auto => "auto",
            crate::OverscrollBehavior::Contain => "contain",
            crate::OverscrollBehavior::None => "none",
        }
        .into()
    }),
    ("padding-bottom", |s, u| padding(s, u, 2)),
    ("padding-left", |s, u| padding(s, u, 3)),
    ("padding-right", |s, u| padding(s, u, 1)),
    ("padding-top", |s, u| padding(s, u, 0)),
    ("paint-order", |s, _| s.paint_order.to_css()),
    ("perspective", |s, _| match s.perspective {
        Some(d) => px(d),
        None => "none".into(),
    }),
    ("perspective-origin", |s, u| perspective_origin(s, u)),
    ("pointer-events", |s, _| {
        match s.pointer_events {
            PointerEvents::Auto => "auto",
            PointerEvents::None => "none",
            PointerEvents::Svg(v) => v,
        }
        .into()
    }),
    ("position", |s, _| {
        match s.position {
            Position::Static => "static",
            Position::Relative => "relative",
            Position::Sticky => "sticky",
            Position::Absolute => "absolute",
            Position::Fixed => "fixed",
        }
        .into()
    }),
    ("position-anchor", |s, _| {
        s.position_anchor
            .as_ref()
            .map_or_else(|| "auto".into(), |n| ident(n))
    }),
    ("position-area", |s, _| position_area_text(&s.position_area)),
    ("position-try-fallbacks", |s, _| {
        position_try_fallbacks_text(&s.position_try_fallbacks)
    }),
    ("position-try-order", |s, _| {
        position_try_order_text(s.position_try_order)
    }),
    ("quotes", |s, _| text::quotes(s)),
    ("r", |s, _| svg(s, Prop::R)),
    ("right", |s, u| inset(s, u, 1)),
    ("rotate", |s, _| rotate(s)),
    ("row-gap", |s, _| gap(s.row_gap.clone())),
    ("row-rule-color", |s, _| {
        s.row_rule_color.serialize_with(|c| color(*c))
    }),
    ("row-rule-style", |s, _| {
        s.row_rule_style.serialize_with(|b| border_style(*b).into())
    }),
    ("row-rule-width", |s, _| {
        s.row_rule_width.serialize_with(|w| px(*w))
    }),
    ("ruby-align", |s, _| {
        match s.ruby_align {
            crate::RubyAlign::Start => "start",
            crate::RubyAlign::Center => "center",
            crate::RubyAlign::SpaceBetween => "space-between",
            crate::RubyAlign::SpaceAround => "space-around",
        }
        .into()
    }),
    ("ruby-position", |s, _| {
        match s.ruby_position {
            crate::RubyPosition::Over => "over",
            crate::RubyPosition::Under => "under",
            crate::RubyPosition::Alternate => "alternate",
            crate::RubyPosition::InterCharacter => "inter-character",
        }
        .into()
    }),
    ("rx", |s, _| svg(s, Prop::Rx)),
    ("ry", |s, _| svg(s, Prop::Ry)),
    ("scale", |s, _| scale(s)),
    ("scroll-behavior", |s, _| {
        if s.smooth_scroll { "smooth" } else { "auto" }.into()
    }),
    ("scroll-margin-bottom", |s, _| px(s.scroll_margin.bottom)),
    ("scroll-margin-left", |s, _| px(s.scroll_margin.left)),
    ("scroll-margin-right", |s, _| px(s.scroll_margin.right)),
    ("scroll-margin-top", |s, _| px(s.scroll_margin.top)),
    ("scroll-padding-bottom", |s, _| {
        lpa(s.scroll_padding.bottom.clone())
    }),
    ("scroll-padding-left", |s, _| {
        lpa(s.scroll_padding.left.clone())
    }),
    ("scroll-padding-right", |s, _| {
        lpa(s.scroll_padding.right.clone())
    }),
    ("scroll-padding-top", |s, _| {
        lpa(s.scroll_padding.top.clone())
    }),
    ("scroll-snap-align", |s, _| {
        let a = s.scroll_snap_align;
        let name = |v| match v {
            crate::SnapAlign::None => "none",
            crate::SnapAlign::Start => "start",
            crate::SnapAlign::End => "end",
            crate::SnapAlign::Center => "center",
        };
        if a.block == a.inline {
            return name(a.block).into();
        }
        format!("{} {}", name(a.block), name(a.inline))
    }),
    ("scroll-snap-stop", |s, _| {
        match s.scroll_snap_stop {
            crate::ScrollSnapStop::Normal => "normal",
            crate::ScrollSnapStop::Always => "always",
        }
        .into()
    }),
    ("scroll-snap-type", |s, _| {
        let strict = |v| match v {
            crate::ScrollSnapStrictness::Proximity => "proximity",
            crate::ScrollSnapStrictness::Mandatory => "mandatory",
        };
        match s.scroll_snap_type {
            crate::ScrollSnapType::None => "none".into(),
            crate::ScrollSnapType::X(v) => format!("x {}", strict(v)),
            crate::ScrollSnapType::Y(v) => format!("y {}", strict(v)),
            crate::ScrollSnapType::Both(v) => format!("both {}", strict(v)),
        }
    }),
    ("scroll-timeline-axis", |s, _| {
        crate::animation::serialize_scroll_timeline(s, 1)
    }),
    ("scroll-timeline-name", |s, _| {
        crate::animation::serialize_scroll_timeline(s, 0)
    }),
    ("scrollbar-color", |s, _| match s.scrollbar_color {
        crate::ScrollbarColor::Auto => "auto".into(),
        crate::ScrollbarColor::Colors { thumb, track } => {
            format!("{} {}", color(thumb), color(track))
        }
    }),
    ("scrollbar-gutter", |s, _| {
        match s.scrollbar_gutter {
            crate::ScrollbarGutter::Auto => "auto",
            crate::ScrollbarGutter::Stable { both_edges: false } => "stable",
            crate::ScrollbarGutter::Stable { both_edges: true } => "stable both-edges",
        }
        .into()
    }),
    ("scrollbar-width", |s, _| {
        match s.scrollbar_width {
            crate::ScrollbarWidth::Auto => "auto",
            crate::ScrollbarWidth::Thin => "thin",
            crate::ScrollbarWidth::None => "none",
        }
        .into()
    }),
    ("shape-image-threshold", |s, _| {
        scalar(s.shape_image_threshold)
    }),
    ("shape-margin", |s, _| lp(s.shape_margin.clone())),
    ("shape-outside", |s, _| images::shape_outside(s)),
    ("stop-color", |s, _| svg(s, Prop::StopColor)),
    ("stop-opacity", |s, _| svg(s, Prop::StopOpacity)),
    ("stroke", |s, _| svg(s, Prop::Stroke)),
    ("stroke-dasharray", |s, _| svg(s, Prop::StrokeDasharray)),
    ("stroke-dashoffset", |s, _| svg(s, Prop::StrokeDashoffset)),
    ("stroke-linecap", |s, _| svg(s, Prop::StrokeLinecap)),
    ("stroke-linejoin", |s, _| svg(s, Prop::StrokeLinejoin)),
    ("stroke-miterlimit", |s, _| svg(s, Prop::StrokeMiterlimit)),
    ("stroke-opacity", |s, _| svg(s, Prop::StrokeOpacity)),
    ("stroke-width", |s, _| svg(s, Prop::StrokeWidth)),
    ("tab-size", |s, _| match s.tab_size {
        TabSize::Count(n) => number(f64::from(n)),
        TabSize::Length(l) => px(l),
    }),
    ("table-layout", |s, _| {
        match s.table_layout {
            crate::TableLayout::Auto => "auto",
            crate::TableLayout::Fixed => "fixed",
        }
        .into()
    }),
    ("text-align", |s, _| {
        let keyword = match s.text_align {
            TextAlign::Left => "left",
            TextAlign::Right => "right",
            TextAlign::Start => "start",
            TextAlign::End => "end",
            TextAlign::Center => "center",
            TextAlign::Justify => "justify",
            TextAlign::WebkitLeft => "-webkit-left",
            TextAlign::WebkitRight => "-webkit-right",
            TextAlign::WebkitCenter => "-webkit-center",
        };
        match s.text_align_char {
            None => keyword.into(),
            Some(c) if s.text_align == TextAlign::Start => string(&c.to_string()),
            Some(c) => format!("{} {keyword}", string(&c.to_string())),
        }
    }),
    ("text-align-last", |s, _| {
        match s.text_align_last {
            crate::TextAlignLast::Auto => "auto",
            crate::TextAlignLast::Left => "left",
            crate::TextAlignLast::Right => "right",
            crate::TextAlignLast::Start => "start",
            crate::TextAlignLast::End => "end",
            crate::TextAlignLast::Center => "center",
            crate::TextAlignLast::Justify => "justify",
        }
        .into()
    }),
    ("text-anchor", |s, _| svg(s, Prop::TextAnchor)),
    ("text-autospace", |s, _| {
        match s.text_autospace {
            TextAutospace::Normal => "normal",
            TextAutospace::Auto => "auto",
            TextAutospace::Alpha => "ideograph-alpha",
            TextAutospace::Numeric => "ideograph-numeric",
            TextAutospace::AlphaNumeric => "ideograph-alpha ideograph-numeric",
            TextAutospace::NoAutospace => "no-autospace",
        }
        .into()
    }),
    ("text-box-edge", |s, _| match s.text_box_edge {
        crate::TextBoxEdge::Auto => "auto".into(),
        crate::TextBoxEdge::Edges { over, under } => text_edge(over, under),
    }),
    ("text-box-trim", |s, _| {
        match s.text_box_trim {
            crate::TextBoxTrim::None => "none",
            crate::TextBoxTrim::TrimStart => "trim-start",
            crate::TextBoxTrim::TrimEnd => "trim-end",
            crate::TextBoxTrim::TrimBoth => "trim-both",
        }
        .into()
    }),
    ("text-combine-upright", |s, _| {
        match s.text_combine_upright {
            TextCombineUpright::None => "none",
            TextCombineUpright::All => "all",
            TextCombineUpright::Digits => "digits",
            TextCombineUpright::Digits3 => "digits 3",
            TextCombineUpright::Digits4 => "digits 4",
        }
        .into()
    }),
    ("text-decoration-color", |s, _| {
        color(s.text_decoration_color)
    }),
    ("text-decoration-line", |s, _| {
        let l = s.text_decoration_line;
        let mut v = Vec::new();
        if l.underline {
            v.push("underline");
        }
        if l.overline {
            v.push("overline");
        }
        if l.line_through {
            v.push("line-through");
        }
        if v.is_empty() {
            "none".into()
        } else {
            v.join(" ")
        }
    }),
    ("text-decoration-skip-ink", |s, _| {
        match s.text_decoration_skip_ink {
            TextDecorationSkipInk::Auto => "auto",
            TextDecorationSkipInk::None => "none",
            TextDecorationSkipInk::All => "all",
        }
        .into()
    }),
    ("text-decoration-style", |s, _| {
        match s.text_decoration_style {
            TextDecorationStyle::Solid => "solid",
            TextDecorationStyle::Double => "double",
            TextDecorationStyle::Dotted => "dotted",
            TextDecorationStyle::Dashed => "dashed",
            TextDecorationStyle::Wavy => "wavy",
        }
        .into()
    }),
    ("text-decoration-thickness", |s, _| {
        use crate::TextDecorationThickness::*;
        match s.text_decoration_thickness {
            Auto => "auto".into(),
            FromFont => "from-font".into(),
            Px(v) => px(v),
            Em(v) => percent(v * 100.0),
        }
    }),
    ("text-emphasis-color", |s, _| {
        color(s.text_emphasis_color.unwrap_or(s.color))
    }),
    ("text-emphasis-position", |s, _| {
        let p = s.text_emphasis_position;
        format!(
            "{} {}",
            if p.under { "under" } else { "over" },
            if p.left { "left" } else { "right" }
        )
    }),
    ("text-emphasis-style", |s, _| text::emphasis(s)),
    ("text-indent", |s, _| {
        let mut out = lp(s.text_indent.clone());
        if s.text_indent_hanging {
            out.push_str(" hanging");
        }
        if s.text_indent_each_line {
            out.push_str(" each-line");
        }
        out
    }),
    ("text-justify", |s, _| {
        match s.text_justify {
            TextJustify::Auto => "auto",
            TextJustify::None => "none",
            TextJustify::InterWord => "inter-word",
            TextJustify::InterCharacter => "inter-character",
        }
        .into()
    }),
    ("text-orientation", |s, _| {
        match s.text_orientation {
            TextOrientation::Mixed => "mixed",
            TextOrientation::Upright => "upright",
            TextOrientation::Sideways => "sideways",
        }
        .into()
    }),
    ("text-overflow", |s, _| {
        fn side(v: &TextOverflowSide) -> String {
            match v {
                TextOverflowSide::Clip => "clip".into(),
                TextOverflowSide::Ellipsis => "ellipsis".into(),
                TextOverflowSide::String(s) => string(s),
            }
        }
        match &*s.text_overflow {
            TextOverflow::Clip => "clip".into(),
            TextOverflow::Ellipsis => "ellipsis".into(),
            TextOverflow::String(s) => string(s),
            TextOverflow::Pair { left, right } => format!("{} {}", side(left), side(right)),
        }
    }),
    ("text-shadow", |s, _| images::text_shadow(s)),
    ("text-spacing-trim", |s, _| {
        match s.text_spacing_trim {
            TextSpacingTrim::Normal => "normal",
            TextSpacingTrim::SpaceAll => "space-all",
            TextSpacingTrim::SpaceFirst => "space-first",
            TextSpacingTrim::TrimStart => "trim-start",
            TextSpacingTrim::TrimBoth => "trim-both",
            TextSpacingTrim::TrimAll => "trim-all",
            TextSpacingTrim::Punctuation => "punctuation",
        }
        .into()
    }),
    ("text-transform", |s, _| {
        match s.text_transform {
            TextTransform::None => "none",
            TextTransform::Uppercase => "uppercase",
            TextTransform::Lowercase => "lowercase",
            TextTransform::Capitalize => "capitalize",
        }
        .into()
    }),
    ("text-underline-offset", |s, _| {
        use crate::TextUnderlineOffset::*;
        match s.text_underline_offset {
            Auto => "auto".into(),
            Px(v) => px(v),
            Em(v) => percent(v * 100.0),
        }
    }),
    ("text-underline-position", |s, _| {
        match s.text_underline_position {
            crate::TextUnderlinePosition::Auto => "auto",
            crate::TextUnderlinePosition::Under => "under",
            crate::TextUnderlinePosition::Left => "left",
            crate::TextUnderlinePosition::Right => "right",
            crate::TextUnderlinePosition::UnderLeft => "under left",
            crate::TextUnderlinePosition::UnderRight => "under right",
            crate::TextUnderlinePosition::FromFont => "from-font",
            crate::TextUnderlinePosition::FromFontLeft => "from-font left",
            crate::TextUnderlinePosition::FromFontRight => "from-font right",
        }
        .into()
    }),
    ("text-wrap-mode", |s, _| {
        if s.wraps() { "wrap" } else { "nowrap" }.into()
    }),
    ("text-wrap-style", |s, _| {
        match s.text_wrap_style {
            crate::TextWrapStyle::Auto => "auto",
            crate::TextWrapStyle::Balance => "balance",
            crate::TextWrapStyle::Pretty => "pretty",
            crate::TextWrapStyle::Stable => "stable",
        }
        .into()
    }),
    ("timeline-scope", |s, _| {
        crate::animation::serialize_timeline_scope(s)
    }),
    ("top", |s, u| inset(s, u, 0)),
    ("touch-action", |s, _| s.touch_action.to_css()),
    ("transform", |s, u| transform(s, u)),
    ("transform-origin", |s, u| transform_origin(s, u)),
    ("transform-style", |s, _| s.transform_style.to_css().into()),
    ("transition-behavior", |s, _| {
        crate::transition::serialize(s, 4)
    }),
    ("transition-delay", |s, _| {
        crate::transition::serialize(s, 3)
    }),
    ("transition-duration", |s, _| {
        crate::transition::serialize(s, 1)
    }),
    ("transition-property", |s, _| {
        crate::transition::serialize(s, 0)
    }),
    ("transition-timing-function", |s, _| {
        crate::transition::serialize(s, 2)
    }),
    ("translate", |s, _| translate(s)),
    ("unicode-bidi", |s, _| {
        match s.unicode_bidi {
            UnicodeBidi::Normal => "normal",
            UnicodeBidi::Embed => "embed",
            UnicodeBidi::Isolate => "isolate",
            UnicodeBidi::BidiOverride => "bidi-override",
            UnicodeBidi::IsolateOverride => "isolate-override",
            UnicodeBidi::Plaintext => "plaintext",
        }
        .into()
    }),
    ("user-select", |s, _| {
        match s.user_select {
            UserSelect::Auto => "auto",
            UserSelect::None => "none",
            UserSelect::Text => "text",
            UserSelect::All => "all",
        }
        .into()
    }),
    ("vector-effect", |s, _| svg(s, Prop::VectorEffect)),
    ("vertical-align", |s, _| {
        vertical_align(s.vertical_align.clone())
    }),
    ("view-timeline-axis", |s, _| {
        crate::animation::serialize_view_timeline(s, 1)
    }),
    ("view-timeline-inset", |s, _| {
        crate::animation::serialize_view_timeline(s, 2)
    }),
    ("view-timeline-name", |s, _| {
        crate::animation::serialize_view_timeline(s, 0)
    }),
    ("visibility", |s, _| {
        match s.visibility {
            Visibility::Visible => "visible",
            Visibility::Hidden => "hidden",
            Visibility::Collapse => "collapse",
        }
        .into()
    }),
    ("white-space-collapse", |s, _| {
        match s.white_space_collapse {
            WhiteSpaceCollapse::Collapse => "collapse",
            WhiteSpaceCollapse::Preserve => "preserve",
            WhiteSpaceCollapse::PreserveBreaks => "preserve-breaks",
            WhiteSpaceCollapse::PreserveSpaces => "preserve-spaces",
            WhiteSpaceCollapse::BreakSpaces => "break-spaces",
        }
        .into()
    }),
    ("white-space-trim", |s, _| {
        white_space_trim_text(s.white_space_trim)
    }),
    ("widows", |s, _| s.widows.to_string()),
    ("width", |s, u| match u {
        Some(u) => px(u.width),
        None => size_keyword(s.size_keywords.width.clone()).unwrap_or_else(|| lpa(s.width.clone())),
    }),
    ("will-change", |s, _| {
        if s.will_change.is_empty() {
            "auto".into()
        } else {
            s.will_change
                .iter()
                .map(|n| ident(n))
                .collect::<Vec<_>>()
                .join(", ")
        }
    }),
    ("word-break", |s, _| {
        match s.word_break {
            WordBreak::Normal => "normal",
            WordBreak::BreakAll => "break-all",
            WordBreak::KeepAll => "keep-all",
            WordBreak::BreakWord => "break-word",
        }
        .into()
    }),
    ("word-spacing", |s, _| px(s.word_spacing)),
    ("writing-mode", |s, _| {
        match s.writing_mode {
            WritingMode::HorizontalTb => "horizontal-tb",
            WritingMode::VerticalRl => "vertical-rl",
            WritingMode::VerticalLr => "vertical-lr",
        }
        .into()
    }),
    ("x", |s, _| svg(s, Prop::X)),
    ("y", |s, _| svg(s, Prop::Y)),
    ("z-index", |s, _| {
        s.z_index.map_or("auto".into(), |z| z.to_string())
    }),
    ("zoom", |s, _| match s.zoom {
        crate::Zoom::Factor(v) => scalar(v),
        crate::Zoom::Reset => "reset".into(),
    }),
];

/// The names [`computed_property_value`] serializes (longhands; custom properties are looked up
/// by name and not listed), in table order.
pub fn computed_property_names() -> impl Iterator<Item = &'static str> {
    PROPERTIES.iter().map(|(n, _)| *n)
}

/// Named shorthand accessors. CSSOM indexes only longhands in the declaration.
pub fn computed_shorthand_names() -> impl Iterator<Item = &'static str> {
    let own = shorthand::SHORTHANDS.iter().map(|(name, _)| *name);
    let renamed = RENAMED.iter().map(|(name, _)| *name);
    own.chain(renamed)
        .chain(crate::logical::NAMES.iter().copied())
}

/// Older names of properties, with the ones they have now.
const RENAMED: &[(&str, &str)] = &[
    ("grid-column-gap", "column-gap"),
    ("grid-gap", "gap"),
    ("grid-row-gap", "row-gap"),
    ("page-break-after", "break-after"),
    ("page-break-before", "break-before"),
    ("page-break-inside", "break-inside"),
    ("word-wrap", "overflow-wrap"),
    ("-webkit-box-align", ""),
    ("-webkit-box-direction", ""),
    ("-webkit-box-flex", ""),
    ("-webkit-box-orient", ""),
    ("-webkit-box-pack", ""),
    ("-webkit-line-clamp", "line-clamp"),
    ("-webkit-mask-box-image-outset", "mask-border-outset"),
    ("-webkit-mask-box-image-repeat", "mask-border-repeat"),
    ("-webkit-mask-box-image-slice", "mask-border-slice"),
    ("-webkit-mask-box-image-source", "mask-border-source"),
    ("-webkit-mask-box-image-width", "mask-border-width"),
];

/// The resolved value of a supported longhand or shorthand. An unrepresentable
/// shorthand is the empty string. An unknown property returns `None`.
pub fn computed_property_value(
    style: &ComputedStyle,
    name: &str,
    used: Option<&UsedValues>,
) -> Option<String> {
    longhand(style, name, used).or_else(|| {
        shorthand::SHORTHANDS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, f)| f(style, used))
            .or_else(|| match RENAMED.iter().find(|(old, _)| *old == name) {
                Some((_, "")) => webkit_box_value(style, name),
                Some((_, new)) => computed_property_value(style, new, used),
                None => logical(style, name, used),
            })
    })
}

/// The computed value of `name` for Typed OM: the resolved one of an element without a box, but the
/// functions of a transform one by one.
pub fn computed_property_text(style: &ComputedStyle, name: &str) -> Option<String> {
    if name == "transform" && !style.transform.is_empty() {
        return Some(transform_functions(&style.transform));
    }
    computed_property_value(style, name, None)
}

pub(crate) fn transform_functions(functions: &[TransformFunction]) -> String {
    let list = |name: &str, values: &[f32]| {
        let values: Vec<_> = values.iter().map(|v| scalar(*v)).collect();
        format!("{name}({})", values.join(", "))
    };
    let parts: Vec<_> = functions
        .iter()
        .map(|function| match function {
            TransformFunction::Matrix(v) => list("matrix", v),
            TransformFunction::Matrix3d(v) => list("matrix3d", v),
            TransformFunction::Translate(x, y) => {
                format!("translate({}, {})", lp(x.clone()), lp(y.clone()))
            }
            TransformFunction::Scale(x, y) => list("scale", &[*x, *y]),
            TransformFunction::Rotate(a) => format!("rotate({}deg)", scalar(*a)),
            TransformFunction::Skew(x, y) => format!("skew({}deg, {}deg)", scalar(*x), scalar(*y)),
        })
        .collect();
    parts.join(" ")
}

/// Whether the resolved value of `name` can be a used one, which takes a layout to know. True for
/// some whose computed value is all there is, and never false for one that reads [`UsedValues`].
pub fn resolves_with_layout(name: &str) -> bool {
    const PARTS: [&str; 16] = [
        "width",
        "height",
        "block",
        "inline",
        "margin",
        "padding",
        "inset",
        "top",
        "right",
        "bottom",
        "left",
        "radius",
        "transform",
        "origin",
        "template-columns",
        "template-rows",
    ];
    PARTS.iter().any(|part| name.contains(part))
}

/// Whether the resolved value of `name` for an element with `style` and a box takes a layout to
/// know: it is not the same whatever the box is.
pub fn needs_layout(style: &ComputedStyle, name: &str) -> bool {
    if !resolves_with_layout(name) {
        return false;
    }
    if name.starts_with("grid-template") {
        return matches!(style.display, Display::Grid | Display::InlineGrid);
    }
    let value = |used: Option<&UsedValues>| computed_property_value(style, name, used);
    let computed = value(None);
    // Two boxes that have no number in common.
    [1.0, 100.0].into_iter().any(|scale| {
        let of = |n: f32| n * scale;
        let mut used = UsedValues {
            width: of(41.0),
            height: of(43.0),
            border_box: (of(47.0), of(53.0)),
            margin: [2.0, 3.0, 5.0, 7.0].map(of),
            padding: [11.0, 13.0, 17.0, 19.0].map(of),
            inset: (style.position != Position::Static).then(|| [23.0, 29.0, 31.0, 37.0].map(of)),
        };
        used.keep_lengths(style);
        value(Some(&used)) != computed
    })
}

/// A property of the first flexbox draft.
fn webkit_box_value(style: &ComputedStyle, name: &str) -> Option<String> {
    let own = style.webkit_flex;
    Some(
        match name {
            "-webkit-box-orient" if style.webkit_box_vertical => "vertical",
            "-webkit-box-orient" => "horizontal",
            "-webkit-box-direction" if own.reverse => "reverse",
            "-webkit-box-direction" => "normal",
            "-webkit-box-flex" => return Some(number(f64::from(own.flex))),
            "-webkit-box-align" => match own.align {
                crate::AlignItems::FlexStart => "start",
                crate::AlignItems::FlexEnd => "end",
                crate::AlignItems::Center => "center",
                crate::AlignItems::Baseline => "baseline",
                _ => "stretch",
            },
            "-webkit-box-pack" => match own.pack {
                crate::JustifyContent::FlexEnd => "end",
                crate::JustifyContent::Center => "center",
                crate::JustifyContent::SpaceBetween => "justify",
                _ => "start",
            },
            _ => return None,
        }
        .into(),
    )
}

fn corner_shape_named(s: &ComputedStyle, name: &str) -> crate::CornerShape {
    match name {
        "corner-top-left-shape" => s.corner_shape.top_left,
        "corner-top-right-shape" => s.corner_shape.top_right,
        "corner-bottom-right-shape" => s.corner_shape.bottom_right,
        _ => s.corner_shape.bottom_left,
    }
}

fn corner_radius_named<'a>(s: &'a ComputedStyle, name: &str) -> &'a crate::CornerRadius {
    match name {
        "border-top-left-radius" => &s.border_radius.top_left,
        "border-top-right-radius" => &s.border_radius.top_right,
        "border-bottom-right-radius" => &s.border_radius.bottom_right,
        _ => &s.border_radius.bottom_left,
    }
}

/// A logical property: the value of the physical one, or of both of them.
fn logical(style: &ComputedStyle, name: &str, used: Option<&UsedValues>) -> Option<String> {
    let names = crate::logical::physical_names(name, style.writing_mode, style.direction)?;
    if matches!(
        name,
        "corner-block-start" | "corner-block-end" | "corner-inline-start" | "corner-inline-end"
    ) && names.len() == 4
    {
        let shapes = [
            corner_shape_named(style, &names[0]),
            corner_shape_named(style, &names[1]),
        ];
        let radii = [
            corner_radius_named(style, &names[2]),
            corner_radius_named(style, &names[3]),
        ];
        return Some(corner_sizing_text(&shapes, &[radii[0], radii[1]]));
    }
    let mut values = names
        .iter()
        .map(|n| computed_property_value(style, n, used).unwrap_or_default());
    let start = values.next()?;
    Some(match values.next() {
        Some(end) if end != start => match name {
            // The two sides of `border-inline` cannot be told apart.
            "border-block" | "border-inline" => String::new(),
            _ => format!("{start} {end}"),
        },
        _ => start,
    })
}
fn longhand(style: &ComputedStyle, name: &str, used: Option<&UsedValues>) -> Option<String> {
    let index = PROPERTIES
        .binary_search_by(|(key, _)| (*key).cmp(name))
        .ok()?;
    Some((PROPERTIES[index].1)(style, used))
}

/// Whether the display of `style` generates no box (`none` or `contents`): its values are the
/// computed ones.
pub fn has_no_box(style: &ComputedStyle) -> bool {
    matches!(style.display, Display::None | Display::Contents)
}

/// `margin-top` to `marginTop`, `float` to `cssFloat`: how script spells `name`.
pub fn camel_case(name: &str) -> String {
    if name == "float" {
        return "cssFloat".into();
    }
    let mut out = String::with_capacity(name.len());
    let mut up = false;
    for c in name.chars() {
        if c == '-' {
            up = true;
        } else if up {
            out.push(c.to_ascii_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// A custom property's token sequence as CSS text (CSSOM: `getPropertyValue("--x")`): tokens
/// joined as written, whitespace runs one space, trimmed.
pub(crate) fn tokens_text(tokens: &[crate::tokenizer::Token]) -> String {
    use crate::tokenizer::Token;
    let mut s = String::new();
    for t in tokens {
        match t {
            Token::Ident(v) => s.push_str(v),
            Token::Function(v) => {
                s.push_str(v);
                s.push('(');
            }
            Token::AtKeyword(v) => {
                s.push('@');
                s.push_str(v);
            }
            Token::Hash { value, .. } => {
                s.push('#');
                s.push_str(value);
            }
            Token::String(v) => {
                s.push('"');
                s.push_str(&v.replace('\\', "\\\\").replace('"', "\\\""));
                s.push('"');
            }
            Token::Url(v) => {
                s.push_str("url(");
                s.push_str(v);
                s.push(')');
            }
            Token::BadString | Token::BadUrl => {}
            Token::Delim(c) => s.push(*c),
            Token::Number { value, .. } => s.push_str(&number(*value)),
            Token::Percentage(v) => {
                s.push_str(&number(*v));
                s.push('%');
            }
            Token::Dimension { value, unit, .. } => {
                s.push_str(&number(*value));
                s.push_str(unit);
            }
            Token::Whitespace => {
                if !s.ends_with(' ') {
                    s.push(' ');
                }
            }
            Token::Cdo => s.push_str("<!--"),
            Token::Cdc => s.push_str("-->"),
            Token::Colon => s.push(':'),
            Token::Semicolon => s.push(';'),
            Token::Comma => s.push(','),
            Token::LBracket => s.push('['),
            Token::RBracket => s.push(']'),
            Token::LParen => s.push('('),
            Token::RParen => s.push(')'),
            Token::LBrace => s.push('{'),
            Token::RBrace => s.push('}'),
        }
    }
    s.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Edges;

    fn get(s: &ComputedStyle, name: &str) -> String {
        computed_property_value(s, name, None).unwrap_or_else(|| panic!("{name} is not serialized"))
    }

    #[test]
    fn numbers_and_colours() {
        assert_eq!(number(16.0), "16");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(1.0 / 3.0), "0.333333");
        assert_eq!(number(f64::NAN), "0");
        assert_eq!(number(1e12), "1000000000000");
        assert_eq!(color(Color::rgb(1, 2, 3)), "rgb(1, 2, 3)");
        assert_eq!(color(Color::TRANSPARENT), "rgba(0, 0, 0, 0)");
        let half = Color {
            r: 10,
            g: 20,
            b: 30,
            a: 128,
        };
        assert_eq!(color(half), "rgba(10, 20, 30, 0.5)");
        let third = Color {
            r: 0,
            g: 0,
            b: 0,
            a: 85,
        };
        assert_eq!(color(third), "rgba(0, 0, 0, 0.333)");
        let odd = Color {
            r: 0,
            g: 0,
            b: 0,
            a: 1,
        };
        assert_eq!(color(odd), "rgba(0, 0, 0, 0.004)");
    }

    #[test]
    fn every_listed_property_serializes_and_names_are_unique_and_lower_case() {
        let s = ComputedStyle::default();
        let mut seen = std::collections::HashSet::new();
        for name in computed_property_names() {
            assert!(seen.insert(name), "{name} is listed twice");
            assert_eq!(name, name.to_ascii_lowercase());
            assert!(computed_property_value(&s, name, None).is_some(), "{name}");
        }
        assert!(computed_property_names().is_sorted());
        assert!(computed_property_names().count() > 200);
        for name in computed_shorthand_names() {
            assert!(seen.insert(name), "duplicate {name}");
            assert_eq!(name, name.to_ascii_lowercase());
            assert!(!get(&s, name).is_empty(), "{name}");
        }
        assert!(computed_property_value(&s, "nonsense", None).is_none());
    }

    #[test]
    fn defaults() {
        let s = ComputedStyle::default();
        for (name, want) in [
            ("-webkit-text-fill-color", "rgb(0, 0, 0)"),
            ("-webkit-text-stroke-color", "rgb(0, 0, 0)"),
            ("-webkit-text-stroke-width", "0px"),
            ("paint-order", "normal"),
            ("accent-color", "auto"),
            ("animation-composition", "replace"),
            ("animation-delay", "0s"),
            ("animation-direction", "normal"),
            ("animation-duration", "0s"),
            ("animation-fill-mode", "none"),
            ("animation-iteration-count", "1"),
            ("animation-name", "none"),
            ("animation-play-state", "running"),
            ("animation-range-end", "normal"),
            ("animation-range-start", "normal"),
            ("animation-timeline", "auto"),
            ("animation-timing-function", "ease"),
            ("anchor-name", "none"),
            ("anchor-scope", "none"),
            ("appearance", "none"),
            ("aspect-ratio", "auto"),
            ("background-attachment", "scroll"),
            ("background-blend-mode", "normal"),
            ("background-clip", "border-box"),
            ("background-image", "none"),
            ("background-origin", "padding-box"),
            ("background-position", "0% 0%"),
            ("background-position-x", "0%"),
            ("background-position-y", "0%"),
            ("background-repeat", "repeat"),
            ("background-size", "auto"),
            ("baseline-source", "auto"),
            ("border-image-outset", "0"),
            ("border-image-repeat", "stretch"),
            ("border-image-slice", "100%"),
            ("border-image-source", "none"),
            ("border-image-width", "1"),
            ("box-decoration-break", "slice"),
            ("box-shadow", "none"),
            ("break-after", "auto"),
            ("break-before", "auto"),
            ("break-inside", "auto"),
            ("caret-color", "rgb(0, 0, 0)"),
            ("clip", "auto"),
            ("clip-path", "none"),
            ("color-scheme", "normal"),
            ("column-count", "auto"),
            ("column-fill", "balance"),
            ("column-rule-color", "rgb(0, 0, 0)"),
            ("column-rule-style", "none"),
            ("column-rule-width", "3px"),
            ("column-span", "none"),
            ("column-width", "auto"),
            ("container-name", "none"),
            ("container-type", "normal"),
            ("content", "normal"),
            ("counter-increment", "none"),
            ("counter-reset", "none"),
            ("counter-set", "none"),
            ("backdrop-filter", "none"),
            ("filter", "none"),
            ("fit-tolerance", "normal"),
            ("font-feature-settings", "normal"),
            ("font-kerning", "auto"),
            ("font-size-adjust", "none"),
            ("font-synthesis-position", "auto"),
            ("font-synthesis-small-caps", "auto"),
            ("font-synthesis-style", "auto"),
            ("font-synthesis-weight", "auto"),
            ("font-variant-alternates", "normal"),
            ("font-variant-caps", "normal"),
            ("font-variant-east-asian", "normal"),
            ("font-variant-emoji", "normal"),
            ("font-variant-ligatures", "normal"),
            ("font-variant-numeric", "normal"),
            ("font-variant-position", "normal"),
            ("grid-auto-columns", "auto"),
            ("grid-auto-flow", "row"),
            ("grid-auto-rows", "auto"),
            ("grid-column-end", "auto"),
            ("grid-column-start", "auto"),
            ("grid-lanes-direction", "normal"),
            ("grid-row-end", "auto"),
            ("grid-row-start", "auto"),
            ("grid-template-areas", "none"),
            ("grid-template-columns", "none"),
            ("grid-template-rows", "none"),
            ("image-orientation", "from-image"),
            ("image-rendering", "auto"),
            ("interpolate-size", "numeric-only"),
            ("justify-items", "normal"),
            ("justify-self", "auto"),
            ("line-break", "auto"),
            ("line-clamp", "none"),
            ("line-fit-edge", "leading"),
            ("mask-border-mode", "alpha"),
            ("mask-border-outset", "0"),
            ("mask-border-repeat", "stretch"),
            ("mask-border-slice", "0"),
            ("mask-border-source", "none"),
            ("mask-border-width", "auto"),
            ("mask-clip", "border-box"),
            ("mask-composite", "add"),
            ("mask-image", "none"),
            ("mask-mode", "match-source"),
            ("mask-origin", "border-box"),
            ("mask-position", "0% 0%"),
            ("mask-repeat", "repeat"),
            ("mask-size", "auto"),
            ("scroll-timeline-axis", "block"),
            ("scroll-timeline-name", "none"),
            ("view-timeline-axis", "block"),
            ("view-timeline-inset", "auto"),
            ("view-timeline-name", "none"),
            ("object-position", "50% 50%"),
            ("object-view-box", "none"),
            ("overflow-clip-margin", "0px"),
            ("position-area", "none"),
            ("position-anchor", "auto"),
            ("position-try-fallbacks", "none"),
            ("position-try-order", "normal"),
            ("quotes", "auto"),
            ("scroll-margin-bottom", "0px"),
            ("scroll-margin-left", "0px"),
            ("scroll-margin-right", "0px"),
            ("scroll-margin-top", "0px"),
            ("scroll-padding-bottom", "auto"),
            ("scroll-padding-left", "auto"),
            ("scroll-padding-right", "auto"),
            ("scroll-padding-top", "auto"),
            ("scroll-snap-align", "none"),
            ("scroll-snap-stop", "normal"),
            ("scroll-snap-type", "none"),
            ("scrollbar-color", "auto"),
            ("scrollbar-gutter", "auto"),
            ("scrollbar-width", "auto"),
            ("shape-margin", "0px"),
            ("shape-outside", "none"),
            ("text-align-last", "auto"),
            ("text-autospace", "no-autospace"),
            ("text-combine-upright", "none"),
            ("text-spacing-trim", "normal"),
            ("text-decoration-thickness", "auto"),
            ("text-justify", "auto"),
            ("text-emphasis-color", "rgb(0, 0, 0)"),
            ("text-emphasis-position", "over right"),
            ("text-emphasis-style", "none"),
            ("text-shadow", "none"),
            ("text-underline-offset", "auto"),
            ("text-underline-position", "auto"),
            ("text-box-edge", "auto"),
            ("text-box-trim", "none"),
            ("text-wrap-style", "auto"),
            ("white-space-trim", "none"),
            ("display", "inline"),
            ("position", "static"),
            ("visibility", "visible"),
            ("color", "rgb(0, 0, 0)"),
            ("background-color", "rgba(0, 0, 0, 0)"),
            ("opacity", "1"),
            ("width", "auto"),
            ("will-change", "auto"),
            ("height", "auto"),
            ("min-width", "auto"),
            ("max-width", "none"),
            ("margin-top", "0px"),
            ("math-depth", "0"),
            ("math-style", "normal"),
            ("padding-left", "0px"),
            ("border-top-width", "0px"),
            ("border-top-style", "none"),
            ("border-top-color", "rgb(0, 0, 0)"),
            ("box-sizing", "content-box"),
            ("field-sizing", "fixed"),
            ("timeline-scope", "none"),
            ("top", "auto"),
            ("z-index", "auto"),
            ("zoom", "1"),
            ("overflow-x", "visible"),
            ("overflow-y", "visible"),
            ("overscroll-behavior-x", "auto"),
            ("overscroll-behavior-y", "auto"),
            ("font-size", "16px"),
            ("font-weight", "400"),
            ("font-style", "normal"),
            ("line-height", "normal"),
            ("text-align", "start"),
            ("transform", "none"),
            ("perspective", "none"),
            ("transition-property", "all"),
            ("transition-duration", "0s"),
            ("transition-timing-function", "ease"),
            ("transition-delay", "0s"),
            ("transition-behavior", "normal"),
            ("flex-direction", "row"),
            ("flex-grow", "0"),
            ("flex-shrink", "1"),
            ("justify-content", "normal"),
            ("align-items", "normal"),
            ("pointer-events", "auto"),
            ("cursor", "auto"),
            ("letter-spacing", "normal"),
            ("text-decoration-line", "none"),
            ("float", "none"),
            ("row-gap", "normal"),
            ("row-rule-color", "rgb(0, 0, 0)"),
            ("row-rule-style", "none"),
            ("row-rule-width", "3px"),
            ("ruby-align", "space-around"),
            ("ruby-position", "over"),
        ] {
            assert_eq!(get(&s, name), want, "{name}");
        }
    }

    #[test]
    fn values_of_each_kind() {
        let s = ComputedStyle {
            display: Display::Flex,
            position: Position::Absolute,
            visibility: Visibility::Hidden,
            color: Color::rgb(255, 0, 0),
            opacity: 0.25,
            width: LengthPercentageAuto::Percent(50.0),
            height: LengthPercentageAuto::Px(10.5),
            margin: Edges {
                top: LengthPercentageAuto::Px(1.0),
                right: LengthPercentageAuto::Auto,
                bottom: LengthPercentageAuto::Percent(10.0),
                left: LengthPercentageAuto::Px(-4.0),
            },
            inset: Edges::all(LengthPercentageAuto::Px(2.0)),
            z_index: Some(-3),
            overflow_x: Overflow::Hidden,
            font_size: 24.0,
            font_weight: 700,
            font_style: FontStyle::Italic,
            line_height: LineHeight::Px(30.0),
            text_align: TextAlign::Center,
            flex_direction: FlexDirection::ColumnReverse,
            flex_grow: 1.5,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            pointer_events: PointerEvents::None,
            cursor: Cursor::NotAllowed,
            box_sizing: crate::BoxSizing::BorderBox,
            field_sizing: crate::FieldSizing::Content,
            text_indent: LengthPercentage::Px(10.0),
            text_indent_hanging: true,
            text_indent_each_line: true,
            ..ComputedStyle::default()
        };
        for (name, want) in [
            ("display", "flex"),
            ("position", "absolute"),
            ("visibility", "hidden"),
            ("color", "rgb(255, 0, 0)"),
            ("opacity", "0.25"),
            ("width", "50%"),
            ("height", "10.5px"),
            ("margin-top", "1px"),
            ("margin-right", "auto"),
            ("margin-bottom", "10%"),
            ("margin-left", "-4px"),
            ("top", "2px"),
            ("left", "2px"),
            ("z-index", "-3"),
            ("overflow-x", "hidden"),
            ("font-size", "24px"),
            ("font-weight", "700"),
            ("font-style", "italic"),
            ("line-height", "30px"),
            ("text-align", "center"),
            ("flex-direction", "column-reverse"),
            ("flex-grow", "1.5"),
            ("justify-content", "space-between"),
            ("align-items", "center"),
            ("pointer-events", "none"),
            ("cursor", "not-allowed"),
            ("box-sizing", "border-box"),
            ("field-sizing", "content"),
            ("text-indent", "10px hanging each-line"),
        ] {
            assert_eq!(get(&s, name), want, "{name}");
        }
    }

    #[test]
    fn used_values_win_when_given() {
        let s = ComputedStyle {
            width: LengthPercentageAuto::Percent(50.0),
            margin: Edges::all(LengthPercentageAuto::Auto),
            position: Position::Absolute,
            ..ComputedStyle::default()
        };
        let u = UsedValues {
            width: 400.0,
            height: 20.0,
            border_box: (400.0, 20.0),
            margin: [1.0, 2.0, 3.0, 4.0],
            padding: [5.0, 6.0, 7.0, 8.0],
            inset: Some([10.0, 20.0, 30.0, 40.0]),
        };
        let g = |n: &str| computed_property_value(&s, n, Some(&u)).unwrap();
        assert_eq!(g("width"), "400px");
        assert_eq!(g("height"), "20px");
        assert_eq!(g("margin-top"), "1px");
        assert_eq!(g("margin-left"), "4px");
        assert_eq!(g("padding-bottom"), "7px");
        assert_eq!(g("top"), "10px");
        assert_eq!(g("right"), "20px");
        assert_eq!(g("bottom"), "30px");
        assert_eq!(g("left"), "40px");
        // Without the used values the computed ones show.
        assert_eq!(get(&s, "width"), "50%");
        assert_eq!(get(&s, "margin-top"), "auto");
    }

    #[test]
    fn what_reads_used_values_is_known() {
        let half = || LengthPercentage::Percent(50.0);
        let corner = || crate::CornerRadius {
            horizontal: half(),
            vertical: half(),
        };
        let s = ComputedStyle {
            position: Position::Absolute,
            transform: vec![TransformFunction::Translate(half(), half())],
            transform_origin: TransformOrigin {
                x: half(),
                y: half(),
            },
            perspective_origin: TransformOrigin {
                x: half(),
                y: half(),
            },
            border_radius: crate::BorderRadius {
                top_left: corner(),
                top_right: corner(),
                bottom_right: corner(),
                bottom_left: corner(),
            },
            ..ComputedStyle::default()
        };
        let used = UsedValues {
            width: 401.0,
            height: 23.0,
            border_box: (411.0, 37.0),
            margin: [1.0, 2.0, 3.0, 4.0],
            padding: [5.0, 6.0, 7.0, 8.0],
            inset: Some([10.0, 20.0, 30.0, 40.0]),
        };
        let mut read = 0;
        let names = PROPERTIES.iter().map(|(n, _)| *n);
        let names = names.chain(shorthand::SHORTHANDS.iter().map(|(n, _)| *n));
        for name in names.chain(RENAMED.iter().map(|(n, _)| *n)) {
            let differs = computed_property_value(&s, name, None)
                != computed_property_value(&s, name, Some(&used));
            assert!(!differs || resolves_with_layout(name), "{name}");
            read += usize::from(differs);
        }
        assert_eq!(read, 25);
        for name in [
            "display",
            "visibility",
            "opacity",
            "position",
            "color",
            "font-size",
        ] {
            assert!(!resolves_with_layout(name), "{name}");
        }
    }

    #[test]
    fn a_layout_is_needed_for_what_it_can_change_only() {
        let mut s = ComputedStyle::default();
        for (name, needed) in [
            ("width", true),
            ("height", true),
            ("max-width", false),
            ("border-left-width", false),
            ("padding-left", false),
            ("padding", false),
            ("margin-top", false),
            ("left", false),
            ("transform", false),
            ("color", false),
            ("grid-template-columns", false),
        ] {
            assert_eq!(needs_layout(&s, name), needed, "{name}");
        }
        // Also of a length that is the number tried for it.
        s.width = LengthPercentageAuto::Px(41.0);
        s.padding.left = LengthPercentage::Percent(10.0);
        s.margin.top = LengthPercentageAuto::Auto;
        s.margin.left = LengthPercentageAuto::Px(7.0);
        s.position = Position::Relative;
        s.transform = vec![TransformFunction::Scale(2.0, 3.0)];
        s.display = Display::Grid;
        for (name, needed) in [
            ("width", true),
            ("padding-left", true),
            ("padding-right", false),
            ("padding", true),
            ("margin-top", true),
            ("margin-left", false),
            ("left", true),
            ("transform", false),
            ("grid-template-columns", true),
        ] {
            assert_eq!(needs_layout(&s, name), needed, "{name}");
        }
    }

    #[test]
    fn transforms_resolve_against_the_box() {
        let s = ComputedStyle {
            transform: vec![
                TransformFunction::Translate(
                    LengthPercentage::Percent(50.0),
                    LengthPercentage::Px(5.0),
                ),
                TransformFunction::Scale(2.0, 3.0),
            ],
            ..ComputedStyle::default()
        };
        let u = UsedValues {
            border_box: (100.0, 40.0),
            ..UsedValues::default()
        };
        assert_eq!(
            computed_property_value(&s, "transform", Some(&u)).unwrap(),
            "matrix(2, 0, 0, 3, 50, 5)"
        );
        assert_eq!(
            computed_property_value(&s, "transform-origin", Some(&u)).unwrap(),
            "50px 20px"
        );
        let r = ComputedStyle {
            transform: vec![TransformFunction::Rotate(90.0)],
            ..ComputedStyle::default()
        };
        assert_eq!(get(&r, "transform"), "matrix(0, 1, -1, 0, 0, 0)");
        // A 3D function makes the resolved value a matrix3d (column-major, composed).
        let d = ComputedStyle {
            transform: vec![
                TransformFunction::Matrix3d([
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 7.0, 1.0,
                ]),
                TransformFunction::Scale(2.0, 3.0),
            ],
            ..ComputedStyle::default()
        };
        assert_eq!(
            get(&d, "transform"),
            "matrix3d(2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 1, 0, 0, 0, 7, 1)"
        );
        let b = ComputedStyle {
            backface_hidden: true,
            ..ComputedStyle::default()
        };
        assert_eq!(get(&b, "backface-visibility"), "hidden");
        assert_eq!(
            get(&ComputedStyle::default(), "backface-visibility"),
            "visible"
        );
    }

    #[test]
    fn font_family_and_lists() {
        let s = ComputedStyle {
            font_family_names: std::sync::Arc::from(vec![
                "Arial".to_string(),
                "Times New Roman".to_string(),
            ]),
            font_family: GenericFamily::Serif,
            list_style_type: ListStyleType::UpperRoman,
            text_decoration_line: crate::TextDecorationLine {
                underline: true,
                overline: false,
                line_through: true,
            },
            ..ComputedStyle::default()
        };
        assert_eq!(get(&s, "font-family"), "Arial, \"Times New Roman\", serif");
        assert_eq!(get(&s, "list-style-type"), "upper-roman");
        assert_eq!(get(&s, "text-decoration-line"), "underline line-through");
    }

    #[test]
    fn camel_case_names() {
        assert_eq!(camel_case("margin-top"), "marginTop");
        assert_eq!(camel_case("border-top-left-radius"), "borderTopLeftRadius");
        assert_eq!(camel_case("float"), "cssFloat");
        assert_eq!(camel_case("color"), "color");
    }

    #[test]
    fn custom_property_text() {
        let toks = crate::tokenizer::tokenize(" 10px  solid red ");
        assert_eq!(tokens_text(&toks), "10px solid red");
    }
}
