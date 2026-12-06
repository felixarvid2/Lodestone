//! `calc()`, `min()`, `max()`, `clamp()`, `round()`, `mod()`, `rem()`, `abs()`, `sign()` and the
//! math constants (`e`, `pi`, `infinity`, `-infinity`, `NaN`).
//!
//! An expression is parsed into a tree and checked against the types of css-values-4: every value
//! is either a number or a dimension (lengths and percentages share one type). The tree is then
//! reduced to a small closed form, because units such as `em` and `vw` only become px at
//! computed-value time and `%` only at layout time:
//!
//! ```text
//! clamp(value, max(lo...), min(hi...))      value, lo, hi: linear combinations of units
//! ```
//!
//! A *linear combination* ([`Lin`]) is a sum of one coefficient per unit (`px`, `em`, `rem`,
//! `ch`, `ex`, `vw`, `vh`, `vmin`, `vmax`, `cqw`, `cqh`, `cqmin`, `cqmax`, `%`), which is closed under `+`, `-`, and `*` / `/` by a number.
//! `min`, `max` and `clamp` of linear arguments become bounds on the first one; bounds are
//! dropped when one argument is at least as small in every coefficient (all units are
//! non-negative quantities). A bounded value can be shifted and scaled by a number but two
//! bounded values cannot be added, and a `min`/`max` keeps at most [`MAX_BOUNDS`] bounds on a
//! side; both cases make the declaration invalid. `ch` and `ex` stay
//! separate coefficients until the element's font is known.
//!
//! `round()`, `mod()`, `rem()`, `abs()` and `sign()` are not linear in their arguments, so
//! they cannot be reduced to that form. Applied to numbers alone they are evaluated while
//! parsing. Applied to a dimension value the whole expression is kept as a tree
//! ([`SCalc::Deferred`]) and encoded by the cascade into a [`Math`](crate::Math) program over
//! linear values: the cascade resolves the units of each leaf, and a leaf that still holds a
//! percentage makes the program resolve at layout time (a `Math` variant of
//! [`LengthPercentage`](crate::LengthPercentage)); without a percentage the cascade evaluates
//! the program, as for any other expression. A number that depends on dimension values
//! (`sign()` of a dimension) cannot be represented as a computed number and makes the
//! declaration invalid.
//!
//! Limits: nesting deeper than [`MAX_DEPTH`] or more than [`MAX_TERMS`] operands is invalid.
//! Division by a constant zero is invalid (a divisor that only becomes zero once the percentage
//! basis is known is clamped instead). A deferred program has at most [`MAX_MATH_LEAVES`] values
//! and [`MAX_MATH_INSTRUCTIONS`] instructions ([`MAX_MATH_LEAVES`] × 2). All arithmetic is
//! finite: coefficients saturate at ±[`BIG`], and `NaN` becomes 0.

use std::sync::Arc;

use crate::tokenizer::Token;
use crate::values::unit_lin;

pub(crate) const MAX_DEPTH: usize = 16;
pub(crate) const MAX_TERMS: usize = 64;
/// Most `min()` / `max()` arguments (beyond the first) that survive reduction.
pub(crate) const MAX_BOUNDS: usize = 2;
/// Most linear values of a deferred (non-linear) program.
pub(crate) const MAX_MATH_LEAVES: usize = 6;
/// Most instructions (values and operations) of a deferred program.
pub(crate) const MAX_MATH_INSTRUCTIONS: usize = MAX_MATH_LEAVES * 2;
/// Instruction codes below this are "push the leaf with this index"; the rest are operations.
pub(crate) const OP_BASE: u8 = MAX_MATH_LEAVES as u8;
/// Coefficients saturate here instead of overflowing to infinity.
const BIG: f64 = 1e30;

fn sane(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { v.clamp(-BIG, BIG) }
}

/// One coefficient per unit; the value is `px + em*font-size + ... + pct% of the basis`.
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub(crate) struct Lin {
    pub px: f64,
    pub em: f64,
    pub rem: f64,
    pub vw: f64,
    pub vh: f64,
    pub vmin: f64,
    pub vmax: f64,
    pub pct: f64,
    pub ch: f64,
    pub ex: f64,
    /// 1% of the query container's width / height / smaller side / larger side (`cqw` and `cqi`,
    /// `cqh` and `cqb`, `cqmin`, `cqmax`).
    pub cqw: f64,
    pub cqh: f64,
    pub cqmin: f64,
    pub cqmax: f64,
}

impl Lin {
    fn coefs(&self) -> [f64; 14] {
        [
            self.px, self.em, self.rem, self.vw, self.vh, self.vmin, self.vmax, self.pct, self.ch,
            self.ex, self.cqw, self.cqh, self.cqmin, self.cqmax,
        ]
    }
    fn from_coefs(c: [f64; 14]) -> Lin {
        Lin {
            px: sane(c[0]),
            em: sane(c[1]),
            rem: sane(c[2]),
            vw: sane(c[3]),
            vh: sane(c[4]),
            vmin: sane(c[5]),
            vmax: sane(c[6]),
            pct: sane(c[7]),
            ch: sane(c[8]),
            ex: sane(c[9]),
            cqw: sane(c[10]),
            cqh: sane(c[11]),
            cqmin: sane(c[12]),
            cqmax: sane(c[13]),
        }
    }
    fn zip(self, o: Lin, f: impl Fn(f64, f64) -> f64) -> Lin {
        let (a, b) = (self.coefs(), o.coefs());
        Lin::from_coefs(std::array::from_fn(|i| f(a[i], b[i])))
    }
    pub(crate) fn add(self, o: Lin) -> Lin {
        self.zip(o, |a, b| a + b)
    }
    fn scale(self, k: f64) -> Lin {
        self.zip(Lin::default(), |a, _| a * k)
    }
    /// `self <= o` for every non-negative value of every unit.
    fn le(&self, o: &Lin) -> bool {
        self.coefs().iter().zip(o.coefs()).all(|(a, b)| *a <= b)
    }
}

/// A reduced linear expression: `clamp(value, max(lo...), min(hi...))`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinCalc {
    pub value: Lin,
    pub lo: Vec<Lin>,
    pub hi: Vec<Lin>,
}

impl LinCalc {
    fn plain(value: Lin) -> LinCalc {
        LinCalc {
            value,
            lo: Vec::new(),
            hi: Vec::new(),
        }
    }
    fn is_plain(&self) -> bool {
        self.lo.is_empty() && self.hi.is_empty()
    }
    fn map(&self, f: impl Fn(Lin) -> Lin) -> LinCalc {
        LinCalc {
            value: f(self.value),
            lo: self.lo.iter().map(|l| f(*l)).collect(),
            hi: self.hi.iter().map(|l| f(*l)).collect(),
        }
    }
    fn neg(&self) -> LinCalc {
        LinCalc {
            value: self.value.scale(-1.0),
            lo: self.hi.iter().map(|l| l.scale(-1.0)).collect(),
            hi: self.lo.iter().map(|l| l.scale(-1.0)).collect(),
        }
    }
    fn scale(&self, k: f64) -> LinCalc {
        if k == 0.0 {
            LinCalc::plain(Lin::default())
        } else if k < 0.0 {
            self.neg().scale(-k)
        } else {
            self.map(|l| l.scale(k))
        }
    }
    fn add(&self, o: &LinCalc) -> Option<LinCalc> {
        match (self.is_plain(), o.is_plain()) {
            (true, true) => Some(LinCalc::plain(self.value.add(o.value))),
            (false, true) => Some(self.map(|l| l.add(o.value))),
            (true, false) => Some(o.map(|l| l.add(self.value))),
            (false, false) => None,
        }
    }

    /// The single coefficient this expression equals, when it is that simple.
    fn single_unit(&self) -> Option<(usize, f64)> {
        if !self.is_plain() {
            return None;
        }
        let c = self.value.coefs();
        let mut nz = c.iter().enumerate().filter(|(_, v)| **v != 0.0);
        match (nz.next(), nz.next()) {
            (Some((i, v)), None) => Some((i, *v)),
            (None, _) => Some((0, 0.0)),
            _ => None,
        }
    }

    fn has_percent(&self) -> bool {
        self.value.pct != 0.0
            || self.lo.iter().any(|l| l.pct != 0.0)
            || self.hi.iter().any(|l| l.pct != 0.0)
    }
}

/// A parsed and reduced math expression: the linear form, or a non-linear tree that the cascade
/// encodes into a [`Math`](crate::Math) program.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SCalc {
    Lin(LinCalc),
    Deferred(Arc<Node>),
}

impl SCalc {
    pub(crate) fn plain(value: Lin) -> SCalc {
        SCalc::Lin(LinCalc::plain(value))
    }

    /// The single coefficient this expression equals, when it is that simple.
    pub(crate) fn single_unit(&self) -> Option<(usize, f64)> {
        match self {
            SCalc::Lin(c) => c.single_unit(),
            SCalc::Deferred(_) => None,
        }
    }

    pub(crate) fn has_percent(&self) -> bool {
        match self {
            SCalc::Lin(c) => c.has_percent(),
            SCalc::Deferred(n) => node_has_percent(n),
        }
    }
}

/// Whether any leaf of a deferred tree holds a percentage.
fn node_has_percent(n: &Node) -> bool {
    match n {
        Node::Number(_) => false,
        Node::Dim(l) => l.pct != 0.0,
        Node::Op(_, args) => args.iter().any(node_has_percent),
    }
}

/// A math function, used both in the parse tree and as a program instruction.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
    Clamp,
    Abs,
    Sign,
    Mod,
    Rem,
    Round(Rounding),
}

/// The strategy of `round()` (css-values-4 §10.6).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Rounding {
    Nearest,
    Up,
    Down,
    ToZero,
}

impl Rounding {
    fn from_name(name: &str) -> Option<Rounding> {
        Some(match name.to_ascii_lowercase().as_str() {
            "nearest" => Rounding::Nearest,
            "up" => Rounding::Up,
            "down" => Rounding::Down,
            "to-zero" => Rounding::ToZero,
            _ => return None,
        })
    }
}

impl Op {
    /// The program code of this operation ([`OP_BASE`] plus this).
    pub(crate) fn code(self) -> u8 {
        match self {
            Op::Add => 0,
            Op::Sub => 1,
            Op::Mul => 2,
            Op::Div => 3,
            Op::Min => 4,
            Op::Max => 5,
            Op::Clamp => 6,
            Op::Abs => 7,
            Op::Sign => 8,
            Op::Mod => 9,
            Op::Rem => 10,
            Op::Round(Rounding::Nearest) => 11,
            Op::Round(Rounding::Up) => 12,
            Op::Round(Rounding::Down) => 13,
            Op::Round(Rounding::ToZero) => 14,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Op> {
        Some(match code {
            0 => Op::Add,
            1 => Op::Sub,
            2 => Op::Mul,
            3 => Op::Div,
            4 => Op::Min,
            5 => Op::Max,
            6 => Op::Clamp,
            7 => Op::Abs,
            8 => Op::Sign,
            9 => Op::Mod,
            10 => Op::Rem,
            11 => Op::Round(Rounding::Nearest),
            12 => Op::Round(Rounding::Up),
            13 => Op::Round(Rounding::Down),
            14 => Op::Round(Rounding::ToZero),
            _ => return None,
        })
    }

    /// How many operands this operation takes.
    pub(crate) fn arity(self) -> usize {
        match self {
            Op::Clamp => 3,
            Op::Abs | Op::Sign => 1,
            _ => 2,
        }
    }

    fn is_non_linear(self) -> bool {
        matches!(self, Op::Abs | Op::Sign | Op::Mod | Op::Rem | Op::Round(_))
    }
}

/// Evaluates `op` over its `arity()` operands (extra values are ignored), sanitized with
/// [`sane`] so that no NaN or infinity escapes.
pub(crate) fn eval(op: Op, v: &[f64]) -> f64 {
    let a = v.first().copied().unwrap_or(0.0);
    let b = v.get(1).copied().unwrap_or(0.0);
    let c = v.get(2).copied().unwrap_or(0.0);
    let r = match op {
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => a / b,
        Op::Min => a.min(b),
        Op::Max => a.max(b),
        // `clamp(lo, v, hi)` is `max(lo, min(v, hi))`; the minimum wins when `lo > hi`.
        Op::Clamp => b.min(c).max(a),
        Op::Abs => a.abs(),
        Op::Sign => {
            if a > 0.0 {
                1.0
            } else if a < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        // `mod()` takes the sign of `B`, `rem()` the sign of `A`.
        Op::Mod => a - (a / b).floor() * b,
        Op::Rem => a - (a / b).trunc() * b,
        Op::Round(strategy) => {
            let q = a / b;
            let n = match strategy {
                // The midway point rounds up.
                Rounding::Nearest => (q + 0.5).floor(),
                Rounding::Up => q.ceil(),
                Rounding::Down => q.floor(),
                Rounding::ToZero => q.trunc(),
            };
            n * b
        }
    };
    sane(r)
}

/// The type of a parsed value (css-values-4 §10.1).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ty {
    Number,
    /// A length or a percentage.
    Dimension,
}

/// A node of the parsed expression tree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Node {
    Number(f64),
    Dim(Lin),
    Op(Op, Vec<Node>),
}

/// The type of a node. Every operand of an operation has the same type (the parser checks it).
fn ty(n: &Node) -> Ty {
    match n {
        Node::Number(_) => Ty::Number,
        Node::Dim(_) => Ty::Dimension,
        Node::Op(Op::Sign, _) => Ty::Number,
        // A product is a dimension when either operand is one (the parser checks that a
        // division's divisor is a number).
        Node::Op(Op::Mul, args) if args.len() == 2 => match (ty(&args[0]), ty(&args[1])) {
            (Ty::Number, Ty::Number) => Ty::Number,
            _ => Ty::Dimension,
        },
        // Every other operation keeps the type of its operands, which all share it.
        Node::Op(_, args) => ty(&args[0]),
    }
}

/// The type of a parsed value, for callers that hold a [`Node`].
pub(crate) fn node_ty(n: &Node) -> Ty {
    ty(n)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CalcValue {
    Number(f64),
    Dim(SCalc),
    /// A non-linear expression on dimension values (see [`SCalc::Deferred`]).
    Deferred(Arc<Node>),
}

/// Keeps the minimal elements (`keep_small`) or the maximal ones, dropping dominated lines.
fn reduce_bounds(items: Vec<Lin>, keep_small: bool) -> Vec<Lin> {
    let mut kept: Vec<Lin> = Vec::new();
    for x in items {
        let dominated = |a: &Lin, b: &Lin| if keep_small { a.le(b) } else { b.le(a) };
        if kept.iter().any(|k| dominated(k, &x)) {
            continue;
        }
        kept.retain(|k| !dominated(&x, k));
        kept.push(x);
    }
    kept
}

/// Combines the arguments of `min()` / `max()` into one value.
fn min_max(is_min: bool, args: Vec<CalcValue>) -> Option<CalcValue> {
    if args.iter().all(|a| matches!(a, CalcValue::Number(_))) {
        let it = args.iter().filter_map(|a| match a {
            CalcValue::Number(n) => Some(*n),
            _ => None,
        });
        let n = if is_min {
            it.fold(f64::INFINITY, f64::min)
        } else {
            it.fold(f64::NEG_INFINITY, f64::max)
        };
        return Some(CalcValue::Number(sane(n)));
    }
    let mut lins = Vec::new();
    for a in args {
        match a {
            CalcValue::Dim(SCalc::Lin(c)) if c.is_plain() => lins.push(c.value),
            _ => return None,
        }
    }
    let mut kept = reduce_bounds(lins, is_min).into_iter();
    let first = kept.next()?;
    let rest: Vec<Lin> = kept.collect();
    if rest.len() > MAX_BOUNDS {
        return None;
    }
    let mut c = LinCalc::plain(first);
    if is_min {
        c.hi = rest;
    } else {
        c.lo = rest;
    }
    Some(CalcValue::Dim(SCalc::Lin(c)))
}

fn clamp_fn(args: Vec<CalcValue>) -> Option<CalcValue> {
    let [lo, v, hi] = <[CalcValue; 3]>::try_from(args).ok()?;
    match (lo, v, hi) {
        (CalcValue::Number(lo), CalcValue::Number(v), CalcValue::Number(hi)) => {
            Some(CalcValue::Number(sane(lo.max(v.min(hi)))))
        }
        (
            CalcValue::Dim(SCalc::Lin(lo)),
            CalcValue::Dim(SCalc::Lin(v)),
            CalcValue::Dim(SCalc::Lin(hi)),
        ) if lo.is_plain() && v.is_plain() && hi.is_plain() => {
            Some(CalcValue::Dim(SCalc::Lin(LinCalc {
                value: v.value,
                lo: vec![lo.value],
                hi: vec![hi.value],
            })))
        }
        _ => None,
    }
}

/// The value of a number-typed subtree that neither holds a unit nor a percentage.
fn constant(n: &Node) -> Option<f64> {
    match n {
        Node::Number(v) => Some(*v),
        Node::Dim(_) => None,
        Node::Op(op, args) => {
            let vs: Vec<f64> = args.iter().map(constant).collect::<Option<_>>()?;
            Some(eval(*op, &vs))
        }
    }
}

/// Whether the tree divides by a constant zero, which is invalid (see the module docs).
fn has_zero_divisor(n: &Node) -> bool {
    match n {
        Node::Number(_) | Node::Dim(_) => false,
        Node::Op(Op::Div, args) => {
            let zero = constant(&args[1]).is_some_and(|v| v == 0.0);
            zero || args.iter().any(has_zero_divisor)
        }
        Node::Op(_, args) => args.iter().any(has_zero_divisor),
    }
}

/// Whether the tree applies a non-linear function to a dimension value, so that it cannot be
/// reduced while parsing.
fn needs_defer(n: &Node) -> bool {
    match n {
        Node::Number(_) | Node::Dim(_) => false,
        Node::Op(op, args) => {
            let dim = matches!(ty(&args[0]), Ty::Dimension);
            (op.is_non_linear() && dim) || args.iter().any(needs_defer)
        }
    }
}

/// Counts the values and instructions of the program `n` would encode to, and whether they fit
/// the caps.
fn program_fits(n: &Node, values: &mut usize, instructions: &mut usize) -> bool {
    match n {
        Node::Number(_) | Node::Dim(_) => *values = values.saturating_add(1),
        Node::Op(_, args) => {
            *instructions = instructions.saturating_add(1);
            for a in args {
                if !program_fits(a, values, instructions) {
                    return false;
                }
            }
        }
    }
    *values <= MAX_MATH_LEAVES && *instructions + *values <= MAX_MATH_INSTRUCTIONS
}

fn lin(v: SCalc) -> Option<LinCalc> {
    match v {
        SCalc::Lin(c) => Some(c),
        SCalc::Deferred(_) => None,
    }
}

/// Folds a tree that is linear in its units (see the module docs).
fn reduce(n: &Node) -> Option<CalcValue> {
    match n {
        Node::Number(v) => Some(CalcValue::Number(*v)),
        Node::Dim(l) => Some(CalcValue::Dim(SCalc::plain(*l))),
        Node::Op(op, args) => reduce_op(*op, args),
    }
}

fn reduce_op(op: Op, args: &[Node]) -> Option<CalcValue> {
    match op {
        Op::Add | Op::Sub => {
            let sub = matches!(op, Op::Sub);
            match (reduce(&args[0])?, reduce(&args[1])?) {
                (CalcValue::Number(a), CalcValue::Number(b)) => {
                    Some(CalcValue::Number(sane(if sub { a - b } else { a + b })))
                }
                (CalcValue::Dim(a), CalcValue::Dim(b)) => {
                    let (a, b) = (lin(a)?, lin(b)?);
                    let o = if sub { b.neg() } else { b };
                    Some(CalcValue::Dim(SCalc::Lin(a.add(&o)?)))
                }
                _ => None,
            }
        }
        Op::Mul | Op::Div => {
            let divide = matches!(op, Op::Div);
            match (reduce(&args[0])?, reduce(&args[1])?) {
                (CalcValue::Number(a), CalcValue::Number(b)) => {
                    if divide && b == 0.0 {
                        return None;
                    }
                    Some(CalcValue::Number(sane(if divide { a / b } else { a * b })))
                }
                (CalcValue::Dim(a), CalcValue::Number(b)) => {
                    let a = lin(a)?;
                    if divide {
                        if b == 0.0 {
                            return None;
                        }
                        Some(CalcValue::Dim(SCalc::Lin(a.scale(1.0 / b))))
                    } else {
                        Some(CalcValue::Dim(SCalc::Lin(a.scale(b))))
                    }
                }
                (CalcValue::Number(a), CalcValue::Dim(b)) if !divide => {
                    Some(CalcValue::Dim(SCalc::Lin(lin(b)?.scale(a))))
                }
                _ => None,
            }
        }
        Op::Min | Op::Max => {
            let args: Vec<CalcValue> = args.iter().map(reduce).collect::<Option<Vec<_>>>()?;
            min_max(matches!(op, Op::Min), args)
        }
        Op::Clamp => {
            let args: Vec<CalcValue> = args.iter().map(reduce).collect::<Option<Vec<_>>>()?;
            clamp_fn(args)
        }
        Op::Abs | Op::Sign | Op::Mod | Op::Rem | Op::Round(_) => {
            let mut vs = Vec::with_capacity(args.len());
            for a in args {
                match reduce(a)? {
                    CalcValue::Number(v) => vs.push(v),
                    _ => return None,
                }
            }
            Some(CalcValue::Number(eval(op, &vs)))
        }
    }
}

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    terms: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.toks.get(self.pos)
    }

    fn sum(&mut self, depth: usize) -> Option<(Node, Ty)> {
        let (mut acc, acc_ty) = self.product(depth)?;
        loop {
            let op = match self.peek() {
                Some(Token::Delim('+')) => Op::Add,
                Some(Token::Delim('-')) => Op::Sub,
                _ => return Some((acc, acc_ty)),
            };
            self.pos += 1;
            let (rhs, rhs_ty) = self.product(depth)?;
            if rhs_ty != acc_ty {
                return None;
            }
            acc = Node::Op(op, vec![acc, rhs]);
        }
    }

    fn product(&mut self, depth: usize) -> Option<(Node, Ty)> {
        let (mut acc, mut acc_ty) = self.unary(depth)?;
        loop {
            let divide = match self.peek() {
                Some(Token::Delim('*')) => false,
                Some(Token::Delim('/')) => true,
                _ => return Some((acc, acc_ty)),
            };
            self.pos += 1;
            let (rhs, rhs_ty) = self.unary(depth)?;
            // A dimension times a number is a dimension; a number divided by a dimension has
            // no type (css-values-4 §10.2).
            let ty = match (acc_ty, rhs_ty) {
                (Ty::Number, Ty::Number) => Ty::Number,
                (Ty::Dimension, Ty::Number) => Ty::Dimension,
                (Ty::Number, Ty::Dimension) if !divide => Ty::Dimension,
                _ => return None,
            };
            let op = if divide { Op::Div } else { Op::Mul };
            acc = Node::Op(op, vec![acc, rhs]);
            acc_ty = ty;
        }
    }

    fn unary(&mut self, depth: usize) -> Option<(Node, Ty)> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.terms += 1;
        if self.terms > MAX_TERMS {
            return None;
        }
        let tok = self.toks.get(self.pos)?.clone();
        self.pos += 1;
        match tok {
            Token::Number { value, .. } => Some((Node::Number(sane(value)), Ty::Number)),
            Token::Percentage(p) => Some((
                Node::Dim(Lin {
                    pct: sane(p),
                    ..Lin::default()
                }),
                Ty::Dimension,
            )),
            Token::Dimension { value, unit, .. } => Some((
                Node::Dim(unit_lin(sane(value), &unit.to_ascii_lowercase())?),
                Ty::Dimension,
            )),
            Token::Ident(name) => Some((Node::Number(constant_ident(&name)?), Ty::Number)),
            Token::LParen => {
                let v = self.sum(depth + 1)?;
                self.expect_rparen()?;
                Some(v)
            }
            Token::Function(name) => self.function(&name, depth),
            _ => None,
        }
    }

    /// A function call; the name token has been consumed.
    fn function(&mut self, name: &str, depth: usize) -> Option<(Node, Ty)> {
        let name = name.to_ascii_lowercase();
        let mut rounding = Rounding::Nearest;
        if name == "round" {
            let strategy = match self.peek() {
                Some(Token::Ident(i)) => Rounding::from_name(i),
                _ => None,
            };
            if let Some(r) = strategy {
                self.pos += 1;
                // The strategy is followed by a comma: `round(up, A, B)`.
                if !matches!(self.peek(), Some(Token::Comma)) {
                    return None;
                }
                self.pos += 1;
                rounding = r;
            }
        }
        let mut args = vec![self.sum(depth + 1)?.0];
        while matches!(self.peek(), Some(Token::Comma)) {
            self.pos += 1;
            args.push(self.sum(depth + 1)?.0);
        }
        self.expect_rparen()?;
        let arg_ty = |args: &[Node]| ty(&args[0]);
        // All arguments of a function must have the same type (css-values-4 §10.2, §10.6).
        let same_ty = |args: &[Node]| -> Option<Ty> {
            let t = arg_ty(args);
            args.iter().all(|a| ty(a) == t).then_some(t)
        };
        let op = match name.as_str() {
            "calc" if args.len() == 1 => {
                let t = arg_ty(&args);
                let n = args.pop()?;
                return Some((n, t));
            }
            "min" | "max" => {
                same_ty(&args)?;
                Node::Op(if name == "min" { Op::Min } else { Op::Max }, args)
            }
            "clamp" if args.len() == 3 => {
                same_ty(&args)?;
                Node::Op(Op::Clamp, args)
            }
            "round" if args.len() == 2 => {
                same_ty(&args)?;
                Node::Op(Op::Round(rounding), args)
            }
            "mod" | "rem" if args.len() == 2 => {
                same_ty(&args)?;
                Node::Op(if name == "mod" { Op::Mod } else { Op::Rem }, args)
            }
            "abs" if args.len() == 1 => Node::Op(Op::Abs, args),
            "sign" if args.len() == 1 => {
                return Some((Node::Op(Op::Sign, args), Ty::Number));
            }
            _ => return None,
        };
        // `min`, `max`, `clamp`, `round` and `mod` / `rem` / `abs` keep the type of their
        // arguments (`sign` returns a number, handled above).
        let t = ty(&op);
        Some((op, t))
    }

    fn expect_rparen(&mut self) -> Option<()> {
        if matches!(self.peek(), Some(Token::RParen)) {
            self.pos += 1;
            Some(())
        } else {
            None
        }
    }
}

/// A constant (`e`, `pi`, `infinity`, `NaN`).
fn constant_ident(name: &str) -> Option<f64> {
    Some(match name.to_ascii_lowercase().as_str() {
        "e" => std::f64::consts::E,
        "pi" => std::f64::consts::PI,
        "infinity" => f64::INFINITY,
        // The tokenizer makes `-infinity` one identifier.
        "-infinity" => f64::NEG_INFINITY,
        "nan" => f64::NAN,
        _ => return None,
    })
}

/// Parses `toks`, which must be exactly one `calc()` / `min()` / `max()` / `clamp()` /
/// `round()` / `mod()` / `rem()` / `abs()` / `sign()` call.
pub(crate) fn parse_math(toks: &[Token]) -> Option<CalcValue> {
    if !matches!(toks.first(), Some(Token::Function(_))) {
        return None;
    }
    let mut p = Parser {
        toks,
        pos: 0,
        terms: 0,
    };
    // `unary` handles the function itself; the whole slice must be consumed.
    let (node, _) = p.unary(0)?;
    if p.pos != toks.len() {
        return None;
    }
    if has_zero_divisor(&node) {
        return None;
    }
    if needs_defer(&node) {
        let (mut values, mut instructions) = (0, 0);
        if !program_fits(&node, &mut values, &mut instructions) {
            return None;
        }
        Some(CalcValue::Deferred(Arc::new(node)))
    } else {
        reduce(&node)
    }
}
