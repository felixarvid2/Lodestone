//! Math functions where a property takes a plain number, time, angle, length or percentage
//! (`opacity: calc(1 / 2)`, `flex: calc(1 + 1)`, `transition: top calc(.5s * 2)`).
//!
//! The property parsers know math functions for `<length-percentage>`. When one of them refuses
//! a value, its math functions that are a single number or dimension are replaced with that, and
//! the value is parsed again.

use crate::calc::{CalcValue, parse_math};
use crate::parser::skip_block;
use crate::tokenizer::Token;

/// How the numbers that math functions give are changed (CSS Values 4 §10.12: they are clamped
/// to the range of the property and rounded where it takes an integer).
#[derive(Clone, Copy)]
struct Fit {
    clamp: bool,
    round: bool,
    /// Zero as one: a number never stands for a length, and `0` is one.
    no_zero: bool,
}

pub(crate) fn is_math(name: &str) -> bool {
    const NAMES: [&str; 23] = [
        "calc",
        "-webkit-calc",
        "min",
        "max",
        "clamp",
        "round",
        "mod",
        "rem",
        "abs",
        "sign",
        "pow",
        "sqrt",
        "log",
        "exp",
        "hypot",
        "progress",
        "sin",
        "cos",
        "tan",
        "asin",
        "acos",
        "atan",
        "atan2",
    ];
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

fn number(v: f64, fit: Fit) -> Token {
    let v = if fit.clamp { v.max(0.0) } else { v };
    let v = if fit.round { (v + 0.5).floor() } else { v };
    let v = if fit.no_zero && v == 0.0 { 1.0 } else { v };
    Token::Number {
        value: v,
        is_int: !v.is_finite() || v.fract() == 0.0,
    }
}

fn dimension(value: f64, unit: &str, fit: Fit) -> Token {
    Token::Dimension {
        value: if fit.clamp { value.max(0.0) } else { value },
        is_int: false,
        unit: unit.into(),
    }
}

/// The value of a math function over times, in seconds. The sums and products of times and
/// numbers are those of angles and numbers.
pub(crate) fn seconds(toks: &[Token]) -> Option<f64> {
    let mut any = false;
    let toks: Vec<Token> = toks
        .iter()
        .map(|t| match t {
            Token::Dimension { value, unit, .. } => match unit.to_ascii_lowercase().as_str() {
                "s" => {
                    any = true;
                    Some(Token::Dimension {
                        value: *value,
                        is_int: false,
                        unit: "deg".into(),
                    })
                }
                "ms" => {
                    any = true;
                    Some(Token::Dimension {
                        value: *value / 1000.0,
                        is_int: false,
                        unit: "deg".into(),
                    })
                }
                _ => Some(t.clone()),
            },
            t => Some(t.clone()),
        })
        .collect::<Option<_>>()?;
    match parse_math(&toks)? {
        CalcValue::Angle(v) if any => Some(v),
        _ => None,
    }
}

/// The value of a math function over resolutions, in `dppx` (CSS Values 4 §10; a `<resolution>`
/// is a dimension or a math function). `None` when the result is not a positive finite
/// resolution (NaN, zero, negative or infinite are invalid, not a default).
pub(crate) fn resolution(toks: &[Token]) -> Option<f32> {
    if toks.iter().any(|t| match t {
        Token::Dimension { unit, .. } => matches!(
            unit.to_ascii_lowercase().as_str(),
            "deg" | "grad" | "rad" | "turn"
        ),
        _ => false,
    }) {
        // A genuine angle cannot mix with a resolution; mapping resolution units to `deg` below
        // would otherwise let `calc(1dppx + 1deg)` type-check as one.
        return None;
    }
    let mut any = false;
    let toks: Vec<Token> = toks
        .iter()
        .map(|t| match t {
            Token::Dimension { value, unit, .. } => {
                let k = match unit.to_ascii_lowercase().as_str() {
                    "dppx" | "x" => 1.0,
                    "dpi" => 1.0 / 96.0,
                    "dpcm" => 2.54 / 96.0,
                    _ => return Some(t.clone()),
                };
                any = true;
                Some(Token::Dimension {
                    value: value * k,
                    is_int: false,
                    unit: "deg".into(),
                })
            }
            t => Some(t.clone()),
        })
        .collect::<Option<_>>()?;
    match parse_math(&toks)? {
        CalcValue::Angle(v) if any && v.is_finite() && v > 0.0 => Some(v as f32),
        _ => None,
    }
}

/// The one token that the math function `toks` stands for.
fn single(toks: &[Token], fit: Fit) -> Option<Token> {
    if let Some(s) = seconds(toks) {
        return Some(dimension(s, "s", fit));
    }
    let c = match parse_math(toks)? {
        CalcValue::Number(v) => return Some(number(v, fit)),
        CalcValue::Angle(v) => {
            return Some(dimension(
                v,
                "deg",
                Fit {
                    clamp: false,
                    ..fit
                },
            ));
        }
        CalcValue::Dim(c) => c,
        CalcValue::Later(..) => return None,
    };
    if !c.is_plain() {
        return None;
    }
    // Comparisons with `==` fail for NaN coefficients, so classify by the single unit present.
    if let Some(pct) = c.percentage() {
        return Some(Token::Percentage(if fit.clamp {
            pct.max(0.0)
        } else {
            pct
        }));
    }
    match c.single_unit() {
        Some((0, v)) => Some(dimension(v, "px", fit)),
        _ => None,
    }
}

fn fold(toks: &[Token], fit: Fit) -> Vec<Token> {
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        // One that is no single value is copied whole: looking into it would take quadratic time
        // for functions nested in each other.
        let end = match &toks[i] {
            Token::Function(name) if is_math(name) => {
                let (end, closed) = skip_block(toks, i);
                if closed && let Some(t) = single(&toks[i..end], fit) {
                    out.push(t);
                    i = end;
                    continue;
                }
                end
            }
            _ => i + 1,
        };
        out.extend_from_slice(&toks[i..end]);
        i = end;
    }
    out
}

/// Tries `parse` with the math functions of `toks` as plain values. Values in range come first,
/// then those rounded or clamped.
pub(crate) fn parse_folded<T>(
    toks: &[Token],
    mut parse: impl FnMut(&[Token]) -> Option<T>,
) -> Option<T> {
    if !(toks.iter()).any(|t| matches!(t, Token::Function(n) if is_math(n))) {
        return None;
    }
    let mut last: Option<Vec<Token>> = None;
    for (clamp, round) in [(false, false), (false, true), (true, false), (true, true)] {
        let fit = Fit {
            clamp,
            round,
            no_zero: false,
        };
        let folded = fold(toks, fit);
        if last.as_deref().unwrap_or(toks) == folded {
            last.as_ref()?;
            continue;
        }
        if let Some(v) = parse(&folded) {
            // `width: calc(0)` is no length.
            let ones = fold(
                toks,
                Fit {
                    no_zero: true,
                    ..fit
                },
            );
            return (ones == folded || parse(&ones).is_some()).then_some(v);
        }
        last = Some(folded);
    }
    None
}

// ---------- Canonical specified serialization of math functions (CSS Values 4 §10.13) ----------

#[derive(Clone, Debug, PartialEq)]
enum Unit {
    Number,
    Percent,
    Length(String),
    Angle,
    Time,
    Freq,
    Res,
}

#[derive(Clone, Debug, PartialEq)]
struct Val {
    value: f64,
    unit: Unit,
}

#[derive(Clone, Debug)]
enum Node {
    Value(Val),
    Sum(Vec<Node>),
    Product(Vec<Node>),
    Negate(Box<Node>),
    Invert(Box<Node>),
    /// A canonical `anchor()` or `anchor-size()` function kept as a term of a calculation.
    Anchor(String),
    Func {
        name: String,
        args: Vec<Node>,
        strategy: Option<String>,
    },
}

fn relative_length_unit(u: &str) -> bool {
    matches!(
        u,
        "em" | "rem"
            | "ch"
            | "ex"
            | "lh"
            | "rlh"
            | "vw"
            | "vh"
            | "vmin"
            | "vmax"
            | "svw"
            | "lvw"
            | "dvw"
            | "vi"
            | "svi"
            | "lvi"
            | "dvi"
            | "svh"
            | "lvh"
            | "dvh"
            | "vb"
            | "svb"
            | "lvb"
            | "dvb"
            | "svmin"
            | "lvmin"
            | "dvmin"
            | "svmax"
            | "lvmax"
            | "dvmax"
            | "cqw"
            | "cqh"
            | "cqmin"
            | "cqmax"
            | "cqi"
            | "cqb"
    )
}

/// A dimension token as a canonical leaf: absolute lengths become px, angles deg, times s,
/// frequencies hz and resolutions dppx. Relative lengths keep their lower-case unit.
fn dimension_value(value: f64, unit: &str) -> Option<Val> {
    if !value.is_finite() {
        return None;
    }
    let u = unit.to_ascii_lowercase();
    let px = Unit::Length("px".into());
    let (value, unit) = match u.as_str() {
        "px" => (value, px),
        "pt" => (value * (4.0 / 3.0), px),
        "pc" => (value * 16.0, px),
        "in" => (value * 96.0, px),
        "cm" => (value * (96.0 / 2.54), px),
        "mm" => (value * (96.0 / 25.4), px),
        "q" => (value * (96.0 / 101.6), px),
        "deg" => (value, Unit::Angle),
        "grad" => (value * 0.9, Unit::Angle),
        "turn" => (value * 360.0, Unit::Angle),
        "rad" => (value.to_degrees(), Unit::Angle),
        "s" => (value, Unit::Time),
        "ms" => (value / 1000.0, Unit::Time),
        "hz" => (value, Unit::Freq),
        "khz" => (value * 1000.0, Unit::Freq),
        "dppx" | "x" => (value, Unit::Res),
        "dpi" => (value / 96.0, Unit::Res),
        "dpcm" => (value * 2.54 / 96.0, Unit::Res),
        _ if relative_length_unit(&u) => (value, Unit::Length(u)),
        _ => return None,
    };
    value.is_finite().then_some(Val { value, unit })
}

struct CanonParser<'a> {
    toks: &'a [Token],
    pos: usize,
    terms: usize,
    limit: usize,
    /// Number of enclosing anchor functions outside this calculation.
    anchor_depth: usize,
}

impl CanonParser<'_> {
    fn skip_ws(&mut self) {
        while matches!(self.toks.get(self.pos), Some(Token::Whitespace)) {
            self.pos += 1;
        }
    }

    fn parse_function(&mut self, depth: usize) -> Option<Node> {
        if depth > crate::calc::MAX_DEPTH {
            return None;
        }
        let name = match self.toks.get(self.pos)? {
            Token::Function(n) => n.to_ascii_lowercase(),
            _ => return None,
        };
        if !is_math(&name) {
            return None;
        }
        self.pos += 1;
        let mut strategy = None;
        if name == "round" {
            self.skip_ws();
            if let Some(Token::Ident(id)) = self.toks.get(self.pos) {
                let low = id.to_ascii_lowercase();
                if matches!(low.as_str(), "nearest" | "up" | "down" | "to-zero") {
                    strategy = Some(low);
                    self.pos += 1;
                    self.skip_ws();
                    if !matches!(self.toks.get(self.pos), Some(Token::Comma)) {
                        return None;
                    }
                    self.pos += 1;
                }
            }
        }
        let mut args: Vec<Option<Node>> = Vec::new();
        loop {
            let index = args.len();
            self.skip_ws();
            // `none` is a whole argument of `clamp()` in the first or third position.
            let none = name == "clamp"
                && (index == 0 || index == 2)
                && matches!(
                    self.toks.get(self.pos),
                    Some(Token::Ident(id)) if id.eq_ignore_ascii_case("none")
                );
            let arg = if none {
                self.pos += 1;
                None
            } else {
                Some(self.parse_sum(depth + 1)?)
            };
            args.push(arg);
            self.skip_ws();
            match self.toks.get(self.pos) {
                Some(Token::Comma) => self.pos += 1,
                Some(Token::RParen) => {
                    self.pos += 1;
                    break;
                }
                _ => return None,
            }
        }
        let ok = match name.as_str() {
            "calc" | "-webkit-calc" => args.len() == 1,
            "min" | "max" | "hypot" => !args.is_empty(),
            "clamp" | "progress" => args.len() == 3,
            "round" | "log" => (1..=2).contains(&args.len()),
            "mod" | "rem" | "pow" | "atan2" => args.len() == 2,
            "abs" | "sign" | "sqrt" | "exp" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" => {
                args.len() == 1
            }
            _ => false,
        };
        if !ok {
            return None;
        }
        if name == "calc" || name == "-webkit-calc" {
            return args.into_iter().next()?;
        }
        if name == "clamp" {
            let mut it = args.into_iter();
            let lo = it.next()?;
            let v = it.next()??;
            let hi = it.next()?;
            return Some(match (lo, hi) {
                (Some(lo), Some(hi)) => Node::Func {
                    name: "clamp".into(),
                    args: vec![lo, v, hi],
                    strategy: None,
                },
                // Tentatively partially serialize `clamp(none, VAL, MAX)` as `min(VAL, MAX)`.
                (None, Some(hi)) => Node::Func {
                    name: "min".into(),
                    args: vec![v, hi],
                    strategy: None,
                },
                // And `clamp(MIN, VAL, none)` as `max(MIN, VAL)`.
                (Some(lo), None) => Node::Func {
                    name: "max".into(),
                    args: vec![lo, v],
                    strategy: None,
                },
                (None, None) => v,
            });
        }
        let mut nodes = Vec::with_capacity(args.len());
        for arg in args {
            nodes.push(arg?);
        }
        Some(Node::Func {
            name,
            args: nodes,
            strategy,
        })
    }

    fn parse_sum(&mut self, depth: usize) -> Option<Node> {
        if depth > crate::calc::MAX_DEPTH {
            return None;
        }
        let first = self.parse_product(depth)?;
        let mut terms = vec![first];
        loop {
            self.skip_ws();
            let negate = match self.toks.get(self.pos) {
                Some(Token::Delim('+')) => false,
                Some(Token::Delim('-')) => true,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_product(depth)?;
            terms.push(if negate {
                Node::Negate(Box::new(rhs))
            } else {
                rhs
            });
        }
        if terms.len() == 1 {
            terms.pop()
        } else {
            Some(Node::Sum(terms))
        }
    }

    fn parse_product(&mut self, depth: usize) -> Option<Node> {
        let first = self.parse_value(depth)?;
        let mut factors = vec![first];
        loop {
            self.skip_ws();
            let divide = match self.toks.get(self.pos) {
                Some(Token::Delim('*')) => false,
                Some(Token::Delim('/')) => true,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_value(depth)?;
            factors.push(if divide {
                Node::Invert(Box::new(rhs))
            } else {
                rhs
            });
        }
        if factors.len() == 1 {
            factors.pop()
        } else {
            Some(Node::Product(factors))
        }
    }

    fn parse_value(&mut self, depth: usize) -> Option<Node> {
        if depth > crate::calc::MAX_DEPTH {
            return None;
        }
        self.skip_ws();
        self.terms += 1;
        if self.terms > crate::calc::MAX_TERMS {
            return None;
        }
        let tok = self.toks.get(self.pos)?.clone();
        self.pos += 1;
        match tok {
            Token::Number { value, .. } => {
                if !value.is_finite() {
                    return None;
                }
                Some(Node::Value(Val {
                    value,
                    unit: Unit::Number,
                }))
            }
            Token::Percentage(value) => {
                if !value.is_finite() {
                    return None;
                }
                Some(Node::Value(Val {
                    value,
                    unit: Unit::Percent,
                }))
            }
            Token::Dimension { value, unit, .. } => {
                Some(Node::Value(dimension_value(value, &unit)?))
            }
            Token::LParen => {
                let v = self.parse_sum(depth + 1)?;
                self.skip_ws();
                if !matches!(self.toks.get(self.pos), Some(Token::RParen)) {
                    return None;
                }
                self.pos += 1;
                Some(v)
            }
            Token::Function(name) => {
                if name.eq_ignore_ascii_case("anchor") || name.eq_ignore_ascii_case("anchor-size") {
                    let start = self.pos - 1;
                    let (end, closed) = skip_block(self.toks, start);
                    if !closed || end > self.toks.len() {
                        return None;
                    }
                    let (text, used) = crate::inline_style::specified::anchor_function_text(
                        &self.toks[start..end],
                        self.limit,
                        self.anchor_depth + 1,
                    )?;
                    if used != end - start {
                        return None;
                    }
                    self.pos = end;
                    return Some(Node::Anchor(text));
                }
                self.pos -= 1;
                self.parse_function(depth)
            }
            Token::Ident(id) => match id.to_ascii_lowercase().as_str() {
                "e" => Some(Node::Value(Val {
                    value: std::f64::consts::E,
                    unit: Unit::Number,
                })),
                "pi" => Some(Node::Value(Val {
                    value: std::f64::consts::PI,
                    unit: Unit::Number,
                })),
                "nan" => Some(Node::Value(Val {
                    value: f64::NAN,
                    unit: Unit::Number,
                })),
                "infinity" => Some(Node::Value(Val {
                    value: f64::INFINITY,
                    unit: Unit::Number,
                })),
                "-infinity" => Some(Node::Value(Val {
                    value: f64::NEG_INFINITY,
                    unit: Unit::Number,
                })),
                _ => None,
            },
            _ => None,
        }
    }
}

fn combine_sum(children: Vec<Node>) -> Option<Node> {
    let mut out: Vec<Node> = Vec::with_capacity(children.len());
    let mut units: Vec<Unit> = Vec::new();
    let mut at: Vec<usize> = Vec::new();
    for child in children {
        if let Node::Value(v) = child {
            if let Some(k) = units.iter().position(|u| *u == v.unit) {
                if let Node::Value(slot) = &mut out[at[k]] {
                    slot.value += v.value;
                }
            } else {
                let index = out.len();
                units.push(v.unit.clone());
                at.push(index);
                out.push(Node::Value(v));
            }
        } else {
            out.push(child);
        }
    }
    match out.len() {
        0 => None,
        1 => out.pop(),
        _ => Some(Node::Sum(out)),
    }
}

fn negate(node: Node) -> Option<Node> {
    match node {
        Node::Value(mut v) => {
            v.value = -v.value;
            Some(Node::Value(v))
        }
        Node::Negate(inner) => Some(*inner),
        Node::Sum(children) => {
            let mut out = Vec::with_capacity(children.len());
            for child in children {
                match child {
                    Node::Value(mut v) => {
                        v.value = -v.value;
                        out.push(Node::Value(v));
                    }
                    Node::Negate(inner) => out.push(*inner),
                    other => out.push(Node::Negate(Box::new(other))),
                }
            }
            combine_sum(out)
        }
        other => Some(Node::Negate(Box::new(other))),
    }
}

fn invert(node: Node) -> Option<Node> {
    match node {
        Node::Value(v) if v.unit == Unit::Number => {
            // Division by zero is an infinity (CSS Values 4 §10.9).
            Some(Node::Value(Val {
                value: 1.0 / v.value,
                unit: Unit::Number,
            }))
        }
        Node::Value(v) => Some(Node::Invert(Box::new(Node::Value(v)))),
        Node::Invert(inner) => Some(*inner),
        other => Some(Node::Invert(Box::new(other))),
    }
}

fn is_number(node: &Node) -> bool {
    matches!(
        node,
        Node::Value(Val {
            unit: Unit::Number,
            ..
        })
    )
}

fn is_numeric_sum(node: &Node) -> bool {
    matches!(node, Node::Sum(terms) if terms.iter().all(|t| matches!(t, Node::Value(_))))
}

enum ProductFold {
    NotNumeric,
    Value(Val),
}

fn product_value(children: &[Node]) -> ProductFold {
    let mut scalar = 1.0f64;
    let mut family: Option<(Unit, i32, f64)> = None;
    for child in children {
        let (val, exp) = match child {
            Node::Value(v) => (v, 1i32),
            Node::Invert(inner) => match inner.as_ref() {
                Node::Value(v) => (v, -1i32),
                _ => return ProductFold::NotNumeric,
            },
            _ => return ProductFold::NotNumeric,
        };
        let factor = if exp == 1 { val.value } else { 1.0 / val.value };
        if val.unit == Unit::Number {
            scalar *= factor;
            continue;
        }
        match &mut family {
            None => family = Some((val.unit.clone(), exp, factor)),
            Some((unit, power, acc)) => {
                if *unit != val.unit {
                    return ProductFold::NotNumeric;
                }
                *acc *= factor;
                *power += exp;
            }
        }
    }
    match family {
        None => ProductFold::Value(Val {
            value: scalar,
            unit: Unit::Number,
        }),
        Some((unit, power, acc)) => {
            let value = acc * scalar;
            match power {
                1 => ProductFold::Value(Val { value, unit }),
                0 => ProductFold::Value(Val {
                    value,
                    unit: Unit::Number,
                }),
                _ => ProductFold::NotNumeric,
            }
        }
    }
}

/// Whether a node contains a NaN or infinite value.
fn contains_non_finite(node: &Node) -> bool {
    match node {
        Node::Value(v) => !v.value.is_finite(),
        Node::Negate(inner) | Node::Invert(inner) => contains_non_finite(inner),
        Node::Sum(children) | Node::Product(children) => children.iter().any(contains_non_finite),
        Node::Anchor(_) => false,
        Node::Func { args, .. } => args.iter().any(contains_non_finite),
    }
}

fn simplify_product(mut children: Vec<Node>) -> Option<Node> {
    if children.is_empty() {
        return None;
    }
    // Combine multiple numbers (CSS Values 4 §10.13, simplify a calculation tree step 9.2).
    let mut number_at = None;
    let mut count = 0usize;
    let mut product = 1.0f64;
    for (i, child) in children.iter().enumerate() {
        if let Node::Value(v) = child
            && v.unit == Unit::Number
        {
            count += 1;
            product *= v.value;
            if number_at.is_none() {
                number_at = Some(i);
            }
        }
    }
    if count >= 2 {
        let at = number_at?;
        let mut kept = Vec::with_capacity(children.len() - count + 1);
        for (i, child) in children.into_iter().enumerate() {
            if i == at {
                kept.push(Node::Value(Val {
                    value: product,
                    unit: Unit::Number,
                }));
            } else if !is_number(&child) {
                kept.push(child);
            }
        }
        children = kept;
    }
    // Distribute a number over a sum of numeric values (step 9.3).
    if children.len() == 2 {
        let two = std::mem::take(&mut children);
        let mut iter = two.into_iter();
        let first = iter.next()?;
        let second = iter.next()?;
        let first_is = is_number(&first) && is_numeric_sum(&second);
        let second_is = is_number(&second) && is_numeric_sum(&first);
        if first_is || second_is {
            let (number, sum) = if first_is {
                (first, second)
            } else {
                (second, first)
            };
            let k = match number {
                Node::Value(v) => v.value,
                _ => return None,
            };
            let terms = match sum {
                Node::Sum(terms) => terms,
                _ => return None,
            };
            let mut scaled = Vec::with_capacity(terms.len());
            for term in terms {
                let mut v = match term {
                    Node::Value(v) => v,
                    _ => return None,
                };
                v.value *= k;
                scaled.push(Node::Value(v));
            }
            return combine_sum(scaled);
        }
        children.push(first);
        children.push(second);
    }
    // Multiplication by one leaves the other factor (as Chromium serializes it), but a product
    // with a NaN or infinity keeps its `1 *` (CSS Values 4 §10.13, e.g.
    // `calc(1 * min(NaN * 1px, NaN * 1em))`).
    if children.len() > 1
        && let Some(pos) = children.iter().position(
            |c| matches!(c, Node::Value(Val { value, unit: Unit::Number }) if *value == 1.0),
        )
        && !children
            .iter()
            .enumerate()
            .any(|(i, c)| i != pos && contains_non_finite(c))
    {
        children.remove(pos);
        if children.len() == 1 {
            return children.pop();
        }
    }
    match product_value(&children) {
        ProductFold::NotNumeric => {}
        ProductFold::Value(v) => return Some(Node::Value(v)),
    }
    match children.len() {
        0 => None,
        1 => children.pop(),
        _ => Some(Node::Product(children)),
    }
}

fn foldable_unit(unit: &Unit) -> bool {
    match unit {
        Unit::Length(u) => u == "px",
        Unit::Percent => false,
        Unit::Number | Unit::Angle | Unit::Time | Unit::Freq | Unit::Res => true,
    }
}

fn value_args(args: &[Node]) -> Option<Vec<&Val>> {
    args.iter()
        .map(|a| match a {
            Node::Value(v) => Some(v),
            _ => None,
        })
        .collect()
}

fn numbers(args: &[Node]) -> Option<Vec<f64>> {
    args.iter()
        .map(|a| match a {
            Node::Value(Val {
                value,
                unit: Unit::Number,
            }) => Some(*value),
            _ => None,
        })
        .collect()
}

fn fold_scalar(name: &str, args: &[Node]) -> Option<Val> {
    let finite = |value: f64, unit: Unit| Some(Val { value, unit });
    match name {
        "pow" | "sqrt" | "log" | "exp" => {
            let n = numbers(args)?;
            let op = match (name, n.len()) {
                ("pow", 2) => crate::MathOp::Pow,
                ("sqrt", 1) => crate::MathOp::Sqrt,
                ("log", 1 | 2) => crate::MathOp::Log,
                ("exp", 1) => crate::MathOp::Exp,
                _ => return None,
            };
            let value = crate::calc::eval_math(op, *n.first()?, n.get(1).copied(), None);
            finite(value, Unit::Number)
        }
        "sin" | "cos" | "tan" => {
            let [Node::Value(v)] = args else {
                return None;
            };
            let rad = match &v.unit {
                Unit::Number => v.value,
                Unit::Angle => v.value.to_radians(),
                _ => return None,
            };
            let value = match name {
                "sin" => rad.sin(),
                "cos" => rad.cos(),
                _ => rad.tan(),
            };
            finite(value, Unit::Number)
        }
        "asin" | "acos" | "atan" => {
            let [Node::Value(v)] = args else {
                return None;
            };
            if v.unit != Unit::Number {
                return None;
            }
            let value = match name {
                "asin" => v.value.asin(),
                "acos" => v.value.acos(),
                _ => v.value.atan(),
            }
            .to_degrees();
            finite(value, Unit::Angle)
        }
        "atan2" => {
            let [Node::Value(y), Node::Value(x)] = args else {
                return None;
            };
            if y.unit != x.unit || !matches!(y.unit, Unit::Number | Unit::Angle) {
                return None;
            }
            finite(y.value.atan2(x.value).to_degrees(), Unit::Angle)
        }
        "hypot" => {
            let vals = value_args(args)?;
            let unit = vals.first()?.unit.clone();
            if unit != Unit::Number && !foldable_unit(&unit) {
                return None;
            }
            if vals.iter().any(|v| v.unit != unit) {
                return None;
            }
            let nums: Vec<f64> = vals.iter().map(|v| v.value).collect();
            finite(crate::calc::hypot_f64(&nums), unit)
        }
        "progress" => {
            let vals = value_args(args)?;
            if vals.len() != 3 || vals.iter().any(|v| v.unit != vals[0].unit) {
                return None;
            }
            let unit = vals[0].unit.clone();
            if unit != Unit::Number && !foldable_unit(&unit) {
                return None;
            }
            let value = crate::calc::eval_math(
                crate::MathOp::Progress,
                vals[0].value,
                Some(vals[1].value),
                Some(vals[2].value),
            );
            finite(value, Unit::Number)
        }
        _ => None,
    }
}

fn fold_nl(name: &str, args: &[Node], strategy: Option<&str>) -> Option<Val> {
    let op = match name {
        "mod" => crate::NlOp::Mod,
        "rem" => crate::NlOp::Rem,
        "round" => match strategy {
            None | Some("nearest") => crate::NlOp::RoundNearest,
            Some("up") => crate::NlOp::RoundUp,
            Some("down") => crate::NlOp::RoundDown,
            Some("to-zero") => crate::NlOp::RoundToZero,
            _ => return None,
        },
        _ => return None,
    };
    let (a, b) = match args {
        [Node::Value(a), Node::Value(b)] if a.unit == b.unit && foldable_unit(&a.unit) => (a, b),
        [Node::Value(a)] if name == "round" && a.unit == Unit::Number => (a, a),
        _ => return None,
    };
    let step = if name == "round" && args.len() == 1 {
        1.0
    } else {
        b.value
    };
    let value = crate::calc::eval_nl(op, a.value, step);
    Some(Val {
        value,
        unit: a.unit.clone(),
    })
}

fn simplify_func(name: String, mut args: Vec<Node>, strategy: Option<String>) -> Option<Node> {
    match name.as_str() {
        "min" | "max" => {
            if args.len() == 1 {
                return args.pop();
            }
            if let Some(vals) = value_args(&args) {
                let unit = vals.first()?.unit.clone();
                if foldable_unit(&unit) && vals.iter().all(|v| v.unit == unit) {
                    // NaN is infectious (CSS Values 4 §10.5).
                    let mut value = vals[0].value;
                    for v in vals.iter().skip(1) {
                        value = if value.is_nan() || v.value.is_nan() {
                            f64::NAN
                        } else if name == "min" {
                            value.min(v.value)
                        } else {
                            value.max(v.value)
                        };
                    }
                    return Some(Node::Value(Val { value, unit }));
                }
            }
            Some(Node::Func {
                name,
                args,
                strategy,
            })
        }
        "clamp" => {
            if args.len() == 3
                && let Some(vals) = value_args(&args)
            {
                let unit = vals.first()?.unit.clone();
                if foldable_unit(&unit) && vals.iter().all(|v| v.unit == unit) {
                    let value = if vals.iter().any(|v| v.value.is_nan()) {
                        f64::NAN
                    } else {
                        vals[1].value.min(vals[2].value).max(vals[0].value)
                    };
                    return Some(Node::Value(Val { value, unit }));
                }
            }
            Some(Node::Func {
                name,
                args,
                strategy,
            })
        }
        "abs" => {
            if let [Node::Value(v)] = &args[..]
                && v.unit != Unit::Percent
            {
                return Some(Node::Value(Val {
                    value: v.value.abs(),
                    unit: v.unit.clone(),
                }));
            }
            Some(Node::Func {
                name,
                args,
                strategy,
            })
        }
        "sign" => {
            if let [Node::Value(v)] = &args[..]
                && v.unit != Unit::Percent
            {
                let value = if v.value == 0.0 || v.value.is_nan() {
                    v.value
                } else {
                    v.value.signum()
                };
                return Some(Node::Value(Val {
                    value,
                    unit: Unit::Number,
                }));
            }
            Some(Node::Func {
                name,
                args,
                strategy,
            })
        }
        "mod" | "rem" | "round" => {
            if let Some(v) = fold_nl(&name, &args, strategy.as_deref()) {
                return Some(Node::Value(v));
            }
            Some(Node::Func {
                name,
                args,
                strategy,
            })
        }
        "pow" | "sqrt" | "log" | "exp" | "hypot" | "sin" | "cos" | "tan" | "asin" | "acos"
        | "atan" | "atan2" | "progress" => {
            if let Some(v) = fold_scalar(&name, &args) {
                return Some(Node::Value(v));
            }
            Some(Node::Func {
                name,
                args,
                strategy,
            })
        }
        _ => Some(Node::Func {
            name,
            args,
            strategy,
        }),
    }
}

fn simplify(node: Node) -> Option<Node> {
    match node {
        Node::Value(v) => Some(Node::Value(v)),
        Node::Anchor(text) => Some(Node::Anchor(text)),
        Node::Negate(inner) => {
            let inner = simplify(*inner)?;
            negate(inner)
        }
        Node::Invert(inner) => {
            let inner = simplify(*inner)?;
            invert(inner)
        }
        Node::Sum(children) => {
            let mut flat = Vec::with_capacity(children.len());
            for child in children {
                match simplify(child)? {
                    Node::Sum(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            combine_sum(flat)
        }
        Node::Product(children) => {
            let mut flat = Vec::with_capacity(children.len());
            for child in children {
                match simplify(child)? {
                    Node::Product(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            simplify_product(flat)
        }
        Node::Func {
            name,
            args,
            strategy,
        } => {
            let args = args.into_iter().map(simplify).collect::<Option<Vec<_>>>()?;
            simplify_func(name, args, strategy)
        }
    }
}

/// A number that is not finite is `NaN`, `infinity` or `-infinity`; with a unit it is that
/// number times one canonical unit, `calc(NaN * 1px)` (CSS Values 4 §10.13).
fn write_unit_value(value: f64, unit: &Unit, out: &mut String) {
    if value.is_finite() {
        crate::inline_style::specified::push_number(out, value);
    } else {
        out.push_str(if value.is_nan() {
            "NaN"
        } else if value > 0.0 {
            "infinity"
        } else {
            "-infinity"
        });
        if *unit != Unit::Number {
            out.push_str(" * 1");
        }
    }
    match unit {
        Unit::Number => {}
        Unit::Percent => out.push('%'),
        Unit::Length(u) => out.push_str(u),
        Unit::Angle => out.push_str("deg"),
        Unit::Time => out.push('s'),
        Unit::Freq => out.push_str("hz"),
        Unit::Res => out.push_str("dppx"),
    }
}

fn sort_key(node: &Node) -> (u8, &str) {
    match node {
        Node::Value(Val {
            unit: Unit::Number, ..
        }) => (0, ""),
        Node::Value(Val {
            unit: Unit::Percent,
            ..
        }) => (1, ""),
        Node::Value(Val {
            unit: Unit::Length(u),
            ..
        }) => (2, u.as_str()),
        Node::Value(Val {
            unit: Unit::Angle, ..
        }) => (2, "deg"),
        Node::Value(Val {
            unit: Unit::Time, ..
        }) => (2, "s"),
        Node::Value(Val {
            unit: Unit::Freq, ..
        }) => (2, "hz"),
        Node::Value(Val {
            unit: Unit::Res, ..
        }) => (2, "dppx"),
        _ => (3, ""),
    }
}

fn sorted(children: &[Node]) -> Vec<&Node> {
    let mut list: Vec<&Node> = children.iter().collect();
    list.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    list
}

fn write_sum(children: &[Node], out: &mut String) {
    out.push('(');
    let list = sorted(children);
    for (index, child) in list.iter().enumerate() {
        if index == 0 {
            write_node(child, out);
        } else {
            match child {
                Node::Negate(inner) => {
                    out.push_str(" - ");
                    write_node(inner, out);
                }
                Node::Value(v) if v.value < 0.0 => {
                    out.push_str(" - ");
                    write_unit_value(-v.value, &v.unit, out);
                }
                _ => {
                    out.push_str(" + ");
                    write_node(child, out);
                }
            }
        }
    }
    out.push(')');
}

fn write_product(children: &[Node], out: &mut String) {
    out.push('(');
    let list = sorted(children);
    for (index, child) in list.iter().enumerate() {
        if index == 0 {
            write_node(child, out);
        } else {
            match child {
                Node::Invert(inner) => {
                    out.push_str(" / ");
                    write_node(inner, out);
                }
                _ => {
                    out.push_str(" * ");
                    write_node(child, out);
                }
            }
        }
    }
    out.push(')');
}

fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::Value(v) => write_unit_value(v.value, &v.unit, out),
        Node::Negate(inner) => {
            out.push_str("(-1 * ");
            write_node(inner, out);
            out.push(')');
        }
        Node::Invert(inner) => {
            out.push_str("(1 / ");
            write_node(inner, out);
            out.push(')');
        }
        Node::Sum(children) => write_sum(children, out),
        Node::Product(children) => write_product(children, out),
        Node::Anchor(text) => out.push_str(text),
        Node::Func {
            name,
            args,
            strategy,
        } => {
            out.push_str(name);
            out.push('(');
            if let Some(strategy) = strategy {
                out.push_str(strategy);
                out.push_str(", ");
            }
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let mut piece = String::new();
                write_node(arg, &mut piece);
                if piece.starts_with('(') && piece.ends_with(')') && piece.len() >= 2 {
                    out.push_str(&piece[1..piece.len() - 1]);
                } else {
                    out.push_str(&piece);
                }
            }
            out.push(')');
        }
    }
}

fn strip_outer_parens(s: &str) -> &str {
    if s.starts_with('(') && s.ends_with(')') && s.len() >= 2 {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn write_root(node: &Node, out: &mut String) {
    match node {
        Node::Value(v) => {
            out.push_str("calc(");
            write_unit_value(v.value, &v.unit, out);
            out.push(')');
        }
        Node::Func { .. } | Node::Anchor(_) => write_node(node, out),
        _ => {
            let mut tree = String::new();
            write_node(node, &mut tree);
            out.push_str("calc(");
            out.push_str(strip_outer_parens(&tree));
            out.push(')');
        }
    }
}

/// Canonical specified-value text of the math function starting at `toks[0]` (CSS Values 4
/// §10.13) and the number of tokens it used. `None` when the function is not a valid
/// calculation this serializer understands or its text is longer than `limit`.
pub(crate) fn serialize_math(toks: &[Token], limit: usize) -> Option<(String, usize)> {
    serialize_math_anchored(toks, limit, 0)
}

/// [`serialize_math`] when the expression is nested inside `anchor_depth` enclosing anchor
/// functions (a fallback of one of them).
pub(crate) fn serialize_math_anchored(
    toks: &[Token],
    limit: usize,
    anchor_depth: usize,
) -> Option<(String, usize)> {
    let mut parser = CanonParser {
        toks,
        pos: 0,
        terms: 0,
        limit,
        anchor_depth,
    };
    let node = parser.parse_function(0)?;
    let node = simplify(node)?;
    let mut out = String::new();
    write_root(&node, &mut out);
    (out.len() <= limit).then_some((out, parser.pos))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Functions in functions, and one that never ends, take linear time.
    #[test]
    fn long_values_are_quick() {
        let start = std::time::Instant::now();
        for open in ["calc(", "min(", "rgb(", "calc(1px + "] {
            let toks = crate::tokenizer::tokenize(&open.repeat(100_000));
            assert!(parse_folded(&toks, |_| None::<()>).is_none());
        }
        assert!(start.elapsed().as_secs() < 20);
    }

    #[test]
    fn canonical_math_is_bounded_and_handles_malformed_input() {
        use crate::tokenizer::tokenize;
        for text in [
            "calc(",
            "calc()",
            "calc(1px +)",
            "calc(1px,)",
            "min()",
            "calc(1px + var(--x))",
            "calc(1px + 2px",
            "calc(1px + 2foo)",
            "calc(calc(1px)",
            "calc(1px))",
            "min(1px, )",
            "clamp(none,",
            "clamp(none, 1px, none",
            "clamp(none, none, none)",
            "clamp(1px, none, 2px)",
            "clamp(none + 1px, 2px, 3px)",
            "calc(1px / 0)",
            "calc(1e308px * 1e308px)",
            "calc(1px + infinity)",
            "round(up 5px)",
            "calc(1px 2px)",
        ] {
            let toks = tokenize(text);
            let _ = serialize_math(&toks, usize::MAX);
        }
        let deep = format!("{}1px{}", "calc(".repeat(10_000), ")".repeat(10_000));
        let toks = tokenize(&deep);
        assert!(serialize_math(&toks, usize::MAX).is_none());
        let many = format!("calc(1px{})", " + 1px".repeat(100_000));
        let toks = tokenize(&many);
        assert!(serialize_math(&toks, usize::MAX).is_none());
        let start = std::time::Instant::now();
        let spaced = format!("calc({}1px)", " + 1px".repeat(50_000));
        let toks = tokenize(&spaced);
        assert!(serialize_math(&toks, usize::MAX).is_none());
        assert!(start.elapsed().as_secs() < 10);

        let toks = tokenize("calc(1px + 2px)");
        let (text, used) = serialize_math(&toks, usize::MAX).unwrap();
        assert_eq!(text, "calc(3px)");
        assert_eq!(used, toks.len());
        assert!(serialize_math(&toks, 4).is_none());
        // A calculation followed by other tokens reports only what it used.
        let toks = tokenize("calc(1px + 2px) solid");
        let (text, used) = serialize_math(&toks, usize::MAX).unwrap();
        assert_eq!(text, "calc(3px)");
        assert!(used < toks.len());
    }

    fn canon(text: &str) -> Option<String> {
        let toks = crate::tokenizer::tokenize(text);
        serialize_math(&toks, usize::MAX).map(|(t, _)| t)
    }

    /// CSS Values 4 §10.13: non-finite numbers are `NaN`, `infinity` and `-infinity`, and
    /// non-finite dimensions are that times one canonical unit.
    #[test]
    fn non_finite_values_serialize_canonically() {
        for (input, want) in [
            ("calc(NaN)", "calc(NaN)"),
            ("calc(infinity)", "calc(infinity)"),
            ("calc(-infinity)", "calc(-infinity)"),
            ("calc(INFINITY)", "calc(infinity)"),
            ("calc(1px * NaN)", "calc(NaN * 1px)"),
            ("calc(1px * infinity)", "calc(infinity * 1px)"),
            ("calc(1px * -infinity)", "calc(-infinity * 1px)"),
            ("calc(1em * infinity)", "calc(infinity * 1em)"),
            ("calc(1% * NaN)", "calc(NaN * 1%)"),
            ("calc(1deg * infinity)", "calc(infinity * 1deg)"),
            ("calc(1s * infinity)", "calc(infinity * 1s)"),
            ("calc(1dppx * NaN)", "calc(NaN * 1dppx)"),
            ("calc(1px / 0)", "calc(infinity * 1px)"),
            ("calc(-1px / 0)", "calc(-infinity * 1px)"),
            ("calc(infinity - infinity)", "calc(NaN)"),
            ("calc(infinity + 1)", "calc(infinity)"),
            ("calc(infinity * 0)", "calc(NaN)"),
            ("calc(1 / infinity)", "calc(0)"),
            ("calc(infinity * 1px - infinity * 1px)", "calc(NaN * 1px)"),
            ("min(NaN * 1px, 1px)", "calc(NaN * 1px)"),
            ("max(infinity * 1px, 5px)", "calc(infinity * 1px)"),
            ("clamp(1px, NaN * 1px, 3px)", "calc(NaN * 1px)"),
            ("abs(-infinity)", "calc(infinity)"),
            ("sign(-infinity)", "calc(-1)"),
            ("sign(NaN)", "calc(NaN)"),
            ("hypot(infinity, NaN)", "calc(NaN)"),
            ("hypot(infinity, 1)", "calc(infinity)"),
            ("pow(NaN, 1)", "calc(NaN)"),
            ("pow(1, 1)", "calc(1)"),
            ("sqrt(1)", "calc(1)"),
            ("hypot(1)", "calc(1)"),
            ("pow(2, infinity)", "calc(infinity)"),
            ("mod(5px, 0px)", "calc(NaN * 1px)"),
            ("round(infinity * 1px, 5px)", "calc(infinity * 1px)"),
            ("calc(1px + 1% * NaN)", "calc(NaN * 1% + 1px)"),
            ("calc(2px - infinity * 1%)", "calc(-infinity * 1% + 2px)"),
            (
                "calc(1 * min(NaN * 1px, NaN * 1em))",
                "calc(1 * min(NaN * 1px, NaN * 1em))",
            ),
            (
                "calc(1 * min(infinity * 1px, 1em))",
                "calc(1 * min(infinity * 1px, 1em))",
            ),
        ] {
            assert_eq!(canon(input).as_deref(), Some(want), "{input}");
        }
    }

    #[test]
    fn non_finite_input_stays_bounded() {
        let many = format!("calc(infinity{})", " * infinity".repeat(20_000));
        let start = std::time::Instant::now();
        assert!(canon(&many).is_none());
        assert!(start.elapsed().as_secs() < 10);
        for text in [
            "calc(NaN +)",
            "calc(infinity infinity)",
            "calc(nan(1))",
            "calc(-NaN)",
        ] {
            assert!(canon(text).is_none(), "{text}");
        }
    }
}
