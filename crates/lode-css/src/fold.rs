//! Math functions where a property takes a plain number, time, angle, length or percentage
//! (`opacity: calc(1 / 2)`, `flex: calc(1 + 1)`, `transition: top calc(.5s * 2)`).
//!
//! The property parsers know math functions for `<length-percentage>`. When one of them refuses
//! a value, its math functions that are a single number or dimension are replaced with that, and
//! the value is parsed again.

use crate::calc::{CalcValue, Lin, parse_math};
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
        is_int: v.fract() == 0.0,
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
    // A time unit has to be present for the result to be a time; without one the tokens would
    // only be evaluated to be thrown away.
    if !toks.iter().any(|t| {
        matches!(t, Token::Dimension { unit, .. } if unit.eq_ignore_ascii_case("s") || unit.eq_ignore_ascii_case("ms"))
    }) {
        return None;
    }
    let mut any = false;
    let toks: Vec<Token> = toks
        .iter()
        .map(|t| match t {
            Token::Dimension { value, unit, .. } => {
                let s = match unit.to_ascii_lowercase().as_str() {
                    "s" => *value,
                    "ms" => *value / 1000.0,
                    _ => return None,
                };
                any = true;
                Some(Token::Dimension {
                    value: s,
                    is_int: false,
                    unit: "deg".into(),
                })
            }
            t => Some(t.clone()),
        })
        .collect::<Option<_>>()?;
    match parse_math(&toks)? {
        CalcValue::Angle(v) if any => Some(v),
        _ => None,
    }
}

/// The value of a math function over resolutions, in dppx. Like [`seconds`], the tokens are
/// rewritten to a type [`parse_math`] understands (an angle) before evaluating.
pub(crate) fn resolution(toks: &[Token]) -> Option<f64> {
    if !toks.iter().any(|t| {
        matches!(t, Token::Dimension { unit, .. } if matches!(
            unit.to_ascii_lowercase().as_str(),
            "dppx" | "x" | "dpi" | "dpcm"
        ))
    }) {
        return None;
    }
    let mut any = false;
    let toks: Vec<Token> = toks
        .iter()
        .map(|t| match t {
            Token::Dimension { value, unit, .. } => {
                let dppx = match unit.to_ascii_lowercase().as_str() {
                    "dppx" | "x" => *value,
                    "dpi" => *value / 96.0,
                    "dpcm" => *value * 2.54 / 96.0,
                    _ => return None,
                };
                any = true;
                Some(Token::Dimension {
                    value: dppx,
                    is_int: false,
                    unit: "deg".into(),
                })
            }
            t => Some(t.clone()),
        })
        .collect::<Option<_>>()?;
    match parse_math(&toks)? {
        CalcValue::Angle(v) if any => Some(v),
        _ => None,
    }
}

/// The one token that the math function `toks` stands for.
fn single(toks: &[Token], fit: Fit) -> Option<Token> {
    if let Some(s) = seconds(toks) {
        return Some(dimension(s, "s", fit));
    }
    if let Some(r) = resolution(toks) {
        // `<resolution>` is positive at used-value time; a math function that yields NaN,
        // infinity or a non-positive value is still a valid specified value (CSS Values 4
        // §10.12 range checks the result), so keep a positive finite density for parsing.
        let r = if r.is_finite() && r > 0.0 { r } else { 1.0 };
        return Some(dimension(r, "dppx", fit));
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
    let v = c.value;
    let px = Lin {
        px: v.px,
        ..Lin::default()
    };
    let percent = Lin {
        pct: v.pct,
        pct_seen: v.pct_seen,
        ..Lin::default()
    };
    if v == px {
        Some(dimension(v.px, "px", fit))
    } else if v == percent {
        Some(Token::Percentage(if fit.clamp {
            v.pct.max(0.0)
        } else {
            v.pct
        }))
    } else {
        None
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
    Some(Val { value, unit })
}

struct CanonParser<'a> {
    toks: &'a [Token],
    pos: usize,
    terms: usize,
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
        let mut args = Vec::new();
        loop {
            let arg = self.parse_sum(depth + 1)?;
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
            return args.into_iter().next();
        }
        Some(Node::Func {
            name,
            args,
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
            Token::Number { value, .. } => Some(Node::Value(Val {
                value,
                unit: Unit::Number,
            })),
            Token::Percentage(value) => Some(Node::Value(Val {
                value,
                unit: Unit::Percent,
            })),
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
            Token::Function(_) => {
                self.pos -= 1;
                self.parse_function(depth)
            }
            Token::Ident(id) => {
                let id = id.to_ascii_lowercase();
                let value = match id.as_str() {
                    "e" => std::f64::consts::E,
                    "pi" => std::f64::consts::PI,
                    "infinity" => f64::INFINITY,
                    "-infinity" => f64::NEG_INFINITY,
                    "nan" => f64::NAN,
                    _ => return None,
                };
                Some(Node::Value(Val {
                    value,
                    unit: Unit::Number,
                }))
            }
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
        Node::Value(v) if v.unit == Unit::Number => Some(Node::Value(Val {
            value: 1.0 / v.value,
            unit: Unit::Number,
        })),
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

fn has_non_finite(node: &Node) -> bool {
    match node {
        Node::Value(v) => !v.value.is_finite(),
        Node::Sum(children) | Node::Product(children) => children.iter().any(has_non_finite),
        Node::Negate(inner) | Node::Invert(inner) => has_non_finite(inner),
        Node::Func { args, .. } => args.iter().any(has_non_finite),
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
    match product_value(&children) {
        ProductFold::NotNumeric => {}
        ProductFold::Value(v) => return Some(Node::Value(v)),
    }
    // Multiplication by one leaves the other factor (as Chromium serializes it), except
    // while the rest holds NaN or an infinity, which the specification keeps in a product.
    if children.len() > 1
        && !children.iter().any(has_non_finite)
        && let Some(pos) = children.iter().position(
            |c| matches!(c, Node::Value(Val { value, unit: Unit::Number }) if *value == 1.0),
        )
    {
        children.remove(pos);
        if children.len() == 1 {
            return children.pop();
        }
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
    let val = |value: f64, unit: Unit| Some(Val { value, unit });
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
            val(value, Unit::Number)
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
            val(value, Unit::Number)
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
            val(value, Unit::Angle)
        }
        "atan2" => {
            let [Node::Value(y), Node::Value(x)] = args else {
                return None;
            };
            if y.unit != x.unit || !matches!(y.unit, Unit::Number | Unit::Angle) {
                return None;
            }
            val(y.value.atan2(x.value).to_degrees(), Unit::Angle)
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
            val(crate::calc::hypot_f64(&nums), unit)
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
            val(value, Unit::Number)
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
                    let nan = vals.iter().any(|v| v.value.is_nan());
                    let value = if nan {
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
                let value = v.value.abs();
                return Some(Node::Value(Val {
                    value,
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
                let value = if v.value == 0.0 {
                    0.0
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

fn write_unit_suffix(unit: &Unit, out: &mut String) {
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

/// Writes a number or non-finite keyword (`NaN`, `infinity`, `-infinity`).
fn write_number_value(value: f64, out: &mut String) {
    if value.is_nan() {
        out.push_str("NaN");
    } else if value == f64::INFINITY {
        out.push_str("infinity");
    } else if value == f64::NEG_INFINITY {
        out.push_str("-infinity");
    } else {
        crate::inline_style::specified::push_number(out, value);
    }
}

fn write_unit_value(value: f64, unit: &Unit, out: &mut String) {
    if !value.is_finite() {
        // CSS Values 4 §10.13: an infinite or NaN dimension is a number times 1 in its
        // canonical unit.
        write_number_value(value, out);
        if !matches!(unit, Unit::Number) {
            out.push_str(" * 1");
            write_unit_suffix(unit, out);
        }
        return;
    }
    crate::inline_style::specified::push_number(out, value);
    write_unit_suffix(unit, out);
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
        Node::Func { .. } => write_node(node, out),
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
    let mut parser = CanonParser {
        toks,
        pos: 0,
        terms: 0,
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
            "calc(1px / 0)",
            "calc(1e308px * 1e308px)",
            "calc(1px + infinity)",
            "calc(1px * NaN)",
            "calc(infinity * 1px)",
            "calc(-infinity * 1px)",
            "calc(NaN / NaN)",
            "calc(1dppx * NaN)",
            "calc(1dppx * infinity)",
            "hypot()",
            "sqrt(-1)",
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
        for (text, want) in [
            ("calc(1px * NaN)", "calc(NaN * 1px)"),
            ("calc(1px * -infinity)", "calc(-infinity * 1px)"),
            ("calc(1px * infinity)", "calc(infinity * 1px)"),
            ("calc(1dppx * NaN)", "calc(NaN * 1dppx)"),
            ("calc(1s * NaN)", "calc(NaN * 1s)"),
            ("calc(1deg * NaN)", "calc(NaN * 1deg)"),
            ("calc(NaN)", "calc(NaN)"),
            ("calc(infinity)", "calc(infinity)"),
            ("pow(1,1)", "calc(1)"),
            ("hypot(1)", "calc(1)"),
            ("sqrt(1)", "calc(1)"),
        ] {
            let toks = tokenize(text);
            let (got, _) = serialize_math(&toks, usize::MAX).unwrap();
            assert_eq!(got, want, "{text}");
        }
        // A calculation followed by other tokens reports only what it used.
        let toks = tokenize("calc(1px + 2px) solid");
        let (text, used) = serialize_math(&toks, usize::MAX).unwrap();
        assert_eq!(text, "calc(3px)");
        assert!(used < toks.len());
    }
}
