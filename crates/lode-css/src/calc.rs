//! `calc()`, `min()`, `max()` and `clamp()`.
//!
//! An expression is reduced while parsing to a small closed form, because units such as `em`
//! and `vw` only become px at computed-value time and `%` only at layout time:
//!
//! ```text
//! clamp(value, max(lo...), min(hi...))      value, lo, hi: linear combinations of units
//! ```
//!
//! A *linear combination* ([`Lin`]) is a sum of one coefficient per unit (`px`, `em`, `rem`,
//! `ch`, `ex`, `vw`, `vh`, `vmin`, `vmax`, `cqw`, `cqh`, `cqmin`, `cqmax`, `%`), which is closed under `+`, `-`, and `*` / `/` by a number.
//! `min`, `max` and `clamp` of linear arguments become bounds on the first one; bounds are
//! dropped when one argument is at least as small in every coefficient (all units are
//! non-negative quantities). A bounded value can be shifted and scaled by a number. What does not
//! fit (a `min()` inside a `max()`, more than [`MAX_BOUNDS`] bounds on a side, the sum of two
//! bounded values) is one extra term `value + k * op(args...)` whose arguments are again such
//! expressions ([`STerm`]). `ch` and `ex` stay
//! separate coefficients until the element's font is known.
//!
//! `round()`, `mod()`, `rem()` and `abs()` of length-percentages cannot be reduced to that form
//! (the percentage basis is only known at layout). Such an expression is kept as one extra term
//! of the reduced form, `value + k * op(a, b)` with `a` and `b` linear combinations ([`SNl`]); it
//! can be shifted and scaled like a bounded value, and its
//! arguments must be plain linear combinations (no nested `min()`, `round()` ...), otherwise the
//! declaration is invalid. All-number arguments (including the constants `e`, `pi`, `infinity`,
//! `-infinity` and `NaN`) are folded while parsing, as are length arguments that are all px.
//! NaN and infinite numbers survive until a value is used.
//!
//! Typed arithmetic (CSS Values 4 §10.11): lengths may be multiplied and divided by each other,
//! as in `(100vw - 20rem) / (80rem - 20rem) * 1rem`. A number, an angle or a power of a length
//! that depends on units is a [`CalcValue::Later`]: an expression as above that counts in px
//! what the type counts in its own unit. Once it is a length again it is a value like any other.
//! Properties that take a number or an angle do not take one that is known later.
//!
//! The exponential functions (CSS Values 4 §10.5): `pow()`, `sqrt()`, `log()` (one or two
//! arguments) and `exp()` take numbers only and fold when they are known, with infectious NaN and
//! the spec's infinity rules. `hypot()` takes numbers or length-percentages (mixed types are
//! invalid). Collinear non-negative length combinations fold while parsing; otherwise the
//! value is kept as one extra term `value + k * hypot(args...)` ([`SHypot`]), evaluated after
//! relative units resolve at computed-value time and against the percentage basis at layout.
//! Bounded or `round()`-like terms cannot be `hypot()` arguments.
//!
//! Limits: nesting deeper than [`MAX_DEPTH`] or more than [`MAX_TERMS`] operands is invalid, and
//! so is a value with more than [`MAX_PARTS`] nested expressions.
//! Division by zero yields ±infinity or NaN (CSS Values 4 §10.9), like the constants `NaN` and
//! `infinity`. Non-finite results survive until a value is computed, where NaN becomes 0 and
//! infinities clamp to the property's range (CSS Values 4 §10.12). Finite arithmetic saturates
//! at ±[`BIG`] so no finite value overflows.

use crate::tokenizer::Token;
use crate::values::unit_lin;
use crate::{MathOp, NlOp, TermOp};

pub(crate) const MAX_DEPTH: usize = 16;
pub(crate) const MAX_TERMS: usize = 64;
/// Most `min()` / `max()` arguments (beyond the first) that survive reduction.
pub(crate) const MAX_BOUNDS: usize = 2;
/// Most expressions the terms of one value hold, nested ones included.
pub(crate) const MAX_PARTS: usize = 128;
/// Coefficients saturate here instead of overflowing to infinity.
const BIG: f64 = 1e30;

/// A finite coefficient in ±[`BIG`]; NaN and infinities are kept as they are.
pub(crate) fn sane(v: f64) -> f64 {
    if v.is_nan() || v.is_infinite() {
        v
    } else {
        v.clamp(-BIG, BIG)
    }
}

/// `min(a, b)` with CSS NaN propagation (`f64::min` ignores NaN).
pub(crate) fn nan_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// `max(a, b)` with CSS NaN propagation.
pub(crate) fn nan_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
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
    /// Line heights of the element.
    pub lh: f64,
    /// Line heights of the root element.
    pub rlh: f64,
    /// 1% of the query container's physical and logical axes and their extrema.
    pub cqw: f64,
    pub cqh: f64,
    pub cqmin: f64,
    pub cqmax: f64,
    pub cqi: f64,
    pub cqb: f64,
    /// Coefficient of the `size` keyword inside `calc-size()` (CSS Values 5 §10.5): the
    /// coefficient of the basis value. Zero outside `calc-size()`.
    pub sz: f64,
    /// Sum of the magnitudes of the percentage terms: unlike `pct` it does not cancel
    /// (`10% - 10%` still depends on the percentage basis, CSS Values 4 §10.2).
    pub pct_seen: f64,
    /// Coefficients of the `anchor-size()` functions in `SCalc::anchors`, by index.
    pub anchor: [f64; crate::MAX_CALC_ANCHORS],
}

impl Lin {
    fn coefs(&self) -> [f64; 20] {
        [
            self.px,
            self.em,
            self.rem,
            self.vw,
            self.vh,
            self.vmin,
            self.vmax,
            self.pct,
            self.ch,
            self.ex,
            self.cqw,
            self.cqh,
            self.cqmin,
            self.cqmax,
            self.cqi,
            self.cqb,
            self.lh,
            self.rlh,
            self.sz,
            self.pct_seen,
        ]
    }
    fn from_coefs(c: [f64; 20]) -> Lin {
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
            cqi: sane(c[14]),
            cqb: sane(c[15]),
            lh: sane(c[16]),
            rlh: sane(c[17]),
            sz: sane(c[18]),
            pct_seen: sane(c[19]),
            anchor: [0.0; crate::MAX_CALC_ANCHORS],
        }
    }
    fn zip(self, o: Lin, f: impl Fn(f64, f64) -> f64) -> Lin {
        let (a, b) = (self.coefs(), o.coefs());
        let mut l = Lin::from_coefs(std::array::from_fn(|i| f(a[i], b[i])));
        for i in 0..crate::MAX_CALC_ANCHORS {
            l.anchor[i] = sane(f(self.anchor[i], o.anchor[i]));
        }
        l
    }
    pub(crate) fn has_pct(&self) -> bool {
        self.pct != 0.0 || self.pct_seen != 0.0
    }
    pub(crate) fn has_anchor(&self) -> bool {
        self.anchor.iter().any(|a| *a != 0.0)
    }
    /// Whether this linear combination is a percentage with no length unit term.
    pub(crate) fn is_pure_percent(&self) -> bool {
        self.coefs()
            .iter()
            .enumerate()
            .all(|(i, v)| i == 7 || i == 19 || *v == 0.0)
            && !self.has_anchor()
    }
    pub(crate) fn add(self, o: Lin) -> Lin {
        self.zip(o, |a, b| a + b)
    }
    /// Scales every coefficient. Absent (zero) coefficients stay zero, so scaling by an
    /// infinity or NaN does not invent `0 * infinity`.
    fn scale(self, k: f64) -> Lin {
        let mut l = self.zip(Lin::default(), |a, _| if a == 0.0 { 0.0 } else { a * k });
        l.pct_seen = if self.pct_seen == 0.0 {
            0.0
        } else {
            sane(self.pct_seen * k.abs())
        };
        l
    }
    /// `self <= o` for every non-negative value of every unit (and of `size` and of an
    /// anchor size, which is a non-negative length).
    fn le(&self, o: &Lin) -> bool {
        self.coefs()
            .iter()
            .zip(o.coefs())
            .take(19)
            .all(|(a, b)| *a <= b)
            && self
                .anchor
                .iter()
                .zip(o.anchor.iter())
                .all(|(a, b)| *a <= *b)
    }
}

/// A reduced dimension expression: `clamp(value, max(lo), min(hi))`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SCalc {
    pub value: Lin,
    pub lo: Vec<Lin>,
    pub hi: Vec<Lin>,
    /// An extra term `k * op(a, b)` added to `value` (before the bounds apply).
    pub nl: Option<Box<SNl>>,
    /// An extra term `k * hypot(args...)` added to `value` (before the bounds apply).
    pub hypot: Option<Box<SHypot>>,
    /// An extra term `k * op(args...)` added to `value` (before the bounds apply).
    /// At most one of `nl`, `hypot` and `term` is present.
    pub term: Option<Box<STerm>>,
    /// The anchor functions referenced by the `Lin::anchor` coefficients of this expression
    /// (CSS Anchor Positioning 1 §3.1, §5.1). Only the root of a parsed expression holds the
    /// table; the coefficients in nested terms and bounds index it.
    pub anchors: Vec<crate::properties::AnchorTermSpec>,
    /// Whether this length-percentage expression uses only percentages and numbers. Meaningful
    /// for a value of the length-percentage type; number arguments hidden in terms are allowed.
    pub pct_only: bool,
}

/// `k * op(args...)`: a sum, `min()`, `max()`, `round()` and the like of expressions that are not linear.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct STerm {
    pub op: TermOp,
    pub k: f64,
    pub args: Vec<SCalc>,
}

/// `k * op(a, b)`: a `round()`, `mod()`, `rem()` or `abs()` (then `b` is unused).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct SNl {
    pub op: NlOp,
    pub k: f64,
    pub a: Lin,
    pub b: Lin,
}

/// `k * hypot(args...)`: the Euclidean norm of length-percentages (CSS Values 4 §10.5).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SHypot {
    pub k: f64,
    pub args: Vec<Lin>,
}

impl SCalc {
    pub(crate) fn plain(value: Lin) -> SCalc {
        SCalc {
            value,
            lo: Vec::new(),
            hi: Vec::new(),
            nl: None,
            hypot: None,
            term: None,
            anchors: Vec::new(),
            pct_only: false,
        }
    }
    pub(crate) fn is_plain(&self) -> bool {
        self.lo.is_empty()
            && self.hi.is_empty()
            && self.nl.is_none()
            && self.hypot.is_none()
            && self.term.is_none()
    }
    /// Whether any linear combination of this expression has an `anchor-size()` term.
    pub(crate) fn has_anchor(&self) -> bool {
        self.value.has_anchor()
            || self.lo.iter().any(Lin::has_anchor)
            || self.hi.iter().any(Lin::has_anchor)
            || self
                .nl
                .as_ref()
                .is_some_and(|n| n.a.has_anchor() || n.b.has_anchor())
            || self
                .hypot
                .as_ref()
                .is_some_and(|h| h.args.iter().any(Lin::has_anchor))
            || self
                .term
                .as_ref()
                .is_some_and(|t| t.args.iter().any(SCalc::has_anchor))
    }
    /// The expression that is only `op(args...)`; `None` when it has too many parts.
    fn of_term(op: TermOp, args: Vec<SCalc>) -> Option<SCalc> {
        let c = SCalc {
            term: Some(Box::new(STerm { op, k: 1.0, args })),
            ..SCalc::plain(Lin::default())
        };
        (c.parts() <= MAX_PARTS).then_some(c)
    }
    /// This expression and the ones in its term, counted.
    fn parts(&self) -> usize {
        let below = self
            .term
            .as_ref()
            .map_or(0, |t| t.args.iter().map(SCalc::parts).sum());
        below + 1
    }
    /// The arguments of the sum this expression is, else the expression itself.
    fn into_summands(self) -> Vec<SCalc> {
        let whole = self.value == Lin::default() && self.lo.is_empty() && self.hi.is_empty();
        match self.term {
            Some(t) if whole && t.op == TermOp::Sum && t.k == 1.0 => t.args,
            term => vec![SCalc { term, ..self }],
        }
    }
    fn map(&self, f: impl Fn(Lin) -> Lin) -> SCalc {
        SCalc {
            value: f(self.value),
            lo: self.lo.iter().map(|l| f(*l)).collect(),
            hi: self.hi.iter().map(|l| f(*l)).collect(),
            nl: self.nl.clone(),
            hypot: self.hypot.clone(),
            term: self.term.clone(),
            anchors: self.anchors.clone(),
            pct_only: self.pct_only,
        }
    }
    /// Whether every lower bound is at most every upper bound for every unit. When that
    /// holds, negating can swap and negate the bounds.
    fn bounds_ordered(&self) -> bool {
        self.lo.is_empty()
            || self.hi.is_empty()
            || self.lo.iter().all(|l| self.hi.iter().all(|h| l.le(h)))
    }
    /// Whether every upper bound is at most every lower bound for every unit. The maximum
    /// then wins over the value and the minimum (`clamp()` with the bounds in the wrong
    /// order), so the expression is the maximum of the lower bounds alone.
    fn bounds_crossed(&self) -> bool {
        !self.lo.is_empty()
            && !self.hi.is_empty()
            && self.hi.iter().all(|h| self.lo.iter().all(|l| h.le(l)))
    }
    pub(crate) fn neg(&self) -> SCalc {
        if self.bounds_crossed() {
            let mut neg: Vec<Lin> = self.lo.iter().map(|l| l.scale(-1.0)).collect();
            let first = neg.remove(0);
            return SCalc {
                value: first,
                lo: Vec::new(),
                hi: neg,
                nl: None,
                hypot: None,
                term: None,
                anchors: self.anchors.clone(),
                pct_only: self.pct_only,
            };
        }
        if !self.bounds_ordered() {
            let mut c = SCalc::plain(Lin::default());
            c.term = Some(Box::new(STerm {
                op: TermOp::Sum,
                k: -1.0,
                args: vec![self.clone()],
            }));
            c.anchors = self.anchors.clone();
            c.pct_only = self.pct_only;
            return c;
        }
        SCalc {
            value: self.value.scale(-1.0),
            lo: self.hi.iter().map(|l| l.scale(-1.0)).collect(),
            hi: self.lo.iter().map(|l| l.scale(-1.0)).collect(),
            nl: self.nl.as_deref().map(|n| {
                Box::new(SNl {
                    k: sane(-n.k),
                    ..*n
                })
            }),
            hypot: self.hypot.as_ref().map(|h| {
                Box::new(SHypot {
                    k: sane(-h.k),
                    args: h.args.clone(),
                })
            }),
            term: self.term.as_ref().map(|t| {
                Box::new(STerm {
                    k: sane(-t.k),
                    ..(**t).clone()
                })
            }),
            anchors: self.anchors.clone(),
            pct_only: self.pct_only,
        }
    }
    fn scale(&self, k: f64) -> SCalc {
        if k == 0.0 && !self.has_non_finite() {
            let mut c = SCalc::plain(Lin::default());
            c.pct_only = self.pct_only;
            c
        } else if k < 0.0 {
            self.neg().scale(-k)
        } else {
            let mut s = self.map(|l| l.scale(k));
            if let Some(n) = &mut s.nl {
                n.k = sane(n.k * k);
            }
            if let Some(h) = &mut s.hypot {
                h.k = sane(h.k * k);
            }
            if let Some(t) = &mut s.term {
                t.k = sane(t.k * k);
            }
            s
        }
    }

    /// Whether any coefficient, bound or term coefficient of this expression is non-finite.
    fn has_non_finite(&self) -> bool {
        let lin = |l: &Lin| l.coefs().iter().any(|v| !v.is_finite());
        lin(&self.value)
            || self.lo.iter().any(lin)
            || self.hi.iter().any(lin)
            || self
                .nl
                .as_ref()
                .is_some_and(|n| !n.k.is_finite() || lin(&n.a) || lin(&n.b))
            || self
                .hypot
                .as_ref()
                .is_some_and(|h| !h.k.is_finite() || h.args.iter().any(lin))
            || self
                .term
                .as_ref()
                .is_some_and(|t| !t.k.is_finite() || t.args.iter().any(SCalc::has_non_finite))
    }

    /// Evaluates the expression with `at` giving each linear combination's value (in whatever
    /// unit the caller works in). NaN propagates through sums, bounds and terms.
    pub(crate) fn eval_with(&self, at: &dyn Fn(&Lin) -> Option<f64>) -> Option<f64> {
        let mut v = at(&self.value)?;
        if let Some(n) = &self.nl {
            v += eval_nl(n.op, at(&n.a)?, at(&n.b)?) * n.k;
        }
        if let Some(h) = &self.hypot {
            let args: Vec<f64> = h.args.iter().map(at).collect::<Option<_>>()?;
            v += hypot_f64(&args) * h.k;
        }
        if let Some(t) = &self.term {
            let args: Vec<f64> = t
                .args
                .iter()
                .map(|a| a.eval_with(at))
                .collect::<Option<_>>()?;
            v += t.op.of(args) * t.k;
        }
        for h in &self.hi {
            v = nan_min(v, at(h)?);
        }
        for l in &self.lo {
            v = nan_max(v, at(l)?);
        }
        Some(v)
    }
    fn add(&self, o: &SCalc) -> Option<SCalc> {
        let pct_only = self.pct_only && o.pct_only;
        match (self.is_plain(), o.is_plain()) {
            (true, true) => {
                let mut c = SCalc::plain(self.value.add(o.value));
                c.pct_only = pct_only;
                Some(c)
            }
            (false, true) => {
                let mut c = self.map(|l| l.add(o.value));
                c.pct_only = pct_only;
                Some(c)
            }
            (true, false) => {
                let mut c = o.map(|l| l.add(self.value));
                c.pct_only = pct_only;
                Some(c)
            }
            (false, false) => {
                let mut args = self.clone().into_summands();
                args.extend(o.clone().into_summands());
                let mut c = SCalc::of_term(TermOp::Sum, args)?;
                c.pct_only = pct_only;
                Some(c)
            }
        }
    }

    /// The single coefficient this expression equals, when it is that simple.
    pub(crate) fn single_unit(&self) -> Option<(usize, f64)> {
        if !self.is_plain() || self.value.sz != 0.0 || self.value.has_anchor() {
            return None;
        }
        let c = self.value.coefs();
        if self.value.pct == 0.0 && self.value.pct_seen != 0.0 {
            return None;
        }
        let mut nz = c.iter().take(18).enumerate().filter(|(_, v)| **v != 0.0);
        match (nz.next(), nz.next()) {
            (Some((i, v)), None) => Some((i, *v)),
            (None, _) => Some((0, 0.0)),
            _ => None,
        }
    }

    /// The percentage this expression is, when it is nothing else (`calc(0%)` is 0%, and
    /// `calc(0px)` is none).
    pub(crate) fn percentage(&self) -> Option<f64> {
        let only = self.is_plain()
            && self.value.sz == 0.0
            && !self.value.has_anchor()
            && self.has_percent()
            && Lin {
                pct: 0.0,
                pct_seen: 0.0,
                ..self.value
            }
            .coefs()
            .iter()
            .all(|v| *v == 0.0);
        only.then_some(self.value.pct)
    }

    pub(crate) fn has_percent(&self) -> bool {
        self.nl
            .as_ref()
            .is_some_and(|n| n.a.has_pct() || n.b.has_pct())
            || self
                .hypot
                .as_ref()
                .is_some_and(|h| h.args.iter().any(Lin::has_pct))
            || self
                .term
                .as_ref()
                .is_some_and(|t| t.args.iter().any(SCalc::has_percent))
            || self.value.has_pct()
            || self.lo.iter().any(Lin::has_pct)
            || self.hi.iter().any(Lin::has_pct)
    }

    /// Whether any term refers to the `size` keyword of a `calc-size()` basis.
    pub(crate) fn has_size(&self) -> bool {
        self.value.sz != 0.0
            || self.lo.iter().any(|l| l.sz != 0.0)
            || self.hi.iter().any(|l| l.sz != 0.0)
            || self
                .nl
                .as_ref()
                .is_some_and(|n| n.a.sz != 0.0 || n.b.sz != 0.0)
            || self
                .hypot
                .as_ref()
                .is_some_and(|h| h.args.iter().any(|l| l.sz != 0.0))
            || self
                .term
                .as_ref()
                .is_some_and(|t| t.args.iter().any(SCalc::has_size))
    }

    /// Whether this expression is exactly the `size` keyword (coefficient 1, no other term).
    pub(crate) fn is_size_only(&self) -> bool {
        self.is_plain()
            && self.value.sz == 1.0
            && self.value.pct_seen == 0.0
            && !self.value.has_anchor()
            && self
                .value
                .coefs()
                .iter()
                .enumerate()
                .all(|(i, v)| i == 18 || *v == 0.0)
    }

    /// The value of a computed `calc-size()` calculation (all units already in px, percent and
    /// `size`): `base` is the percentage basis (`None`: a percentage makes it unresolved) and
    /// `size` is the basis size in px. Clamped to `±1e7`; NaN becomes 0.
    pub(crate) fn eval(&self, base: Option<f32>, size: f32) -> Option<f32> {
        if self.has_anchor() {
            return None;
        }
        let at = |l: &Lin| -> Option<f64> {
            if l.has_pct() && base.is_none() {
                return None;
            }
            let base = base.map_or(0.0, f64::from);
            Some(l.px + l.pct / 100.0 * base + l.sz * f64::from(size))
        };
        let v = self.eval_with(&at)?;
        Some(if v.is_nan() {
            0.0
        } else {
            v.clamp(-1e7, 1e7) as f32
        })
    }
}

// A value lives on the stack while one declaration is parsed.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CalcValue {
    /// Canonical degrees. Kept distinct from lengths and scalar radians.
    Angle(f64),
    Number(f64),
    Dim(SCalc),
    /// A number, an angle or a power of a length that is known once its units are, such as
    /// `1em / 1px`. The expression counts in px what the type counts in its own unit.
    Later(SCalc, Kind),
}

/// The type of a [`CalcValue::Later`] (CSS Values 4 §10.11).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Degrees.
    Angle,
    /// A length to this power; 0 is a number.
    Length(i8),
}

/// The largest power of a length inside an expression.
const MAX_POWER: i8 = 4;

fn constant(v: f64) -> SCalc {
    SCalc::plain(Lin {
        px: v,
        ..Lin::default()
    })
}

/// `v` as an expression and its type.
fn lift(v: CalcValue) -> (SCalc, Kind) {
    match v {
        CalcValue::Angle(d) => (constant(sane(d)), Kind::Angle),
        CalcValue::Number(n) => (constant(sane(n)), Kind::Length(0)),
        CalcValue::Dim(c) => (c, Kind::Length(1)),
        CalcValue::Later(c, kind) => (c, kind),
    }
}

/// The value of an expression that has the type `kind`.
fn typed(c: SCalc, kind: Kind) -> CalcValue {
    let known = c.is_plain() && only_px(&c.value);
    match kind {
        Kind::Length(1) => CalcValue::Dim(c),
        Kind::Length(0) if known => CalcValue::Number(c.value.px),
        Kind::Angle if known => CalcValue::Angle(c.value.px),
        kind => CalcValue::Later(c, kind),
    }
}

/// `op(args...)`, folded when every argument is known.
fn math(op: MathOp, args: Vec<SCalc>, kind: Kind) -> Option<CalcValue> {
    let op = TermOp::Math(op);
    if args.iter().all(|a| a.is_plain() && only_px(&a.value)) {
        let v = op.of(args.iter().map(|a| a.value.px));
        return Some(typed(constant(v), kind));
    }
    Some(typed(SCalc::of_term(op, args)?, kind))
}

/// Calls `f` with arguments that all have one type; the ones that are known later as lengths.
fn same_type(
    args: Vec<CalcValue>,
    f: impl FnOnce(Vec<CalcValue>) -> Option<CalcValue>,
) -> Option<CalcValue> {
    if !args.iter().any(|a| matches!(a, CalcValue::Later(..))) {
        return f(args);
    }
    let mut kinds = Vec::with_capacity(args.len());
    let mut lengths = Vec::with_capacity(args.len());
    for a in args {
        let (c, kind) = lift(a);
        kinds.push(kind);
        lengths.push(CalcValue::Dim(c));
    }
    let kind = *kinds.first()?;
    if kinds.iter().any(|k| *k != kind) {
        return None;
    }
    match f(lengths)? {
        CalcValue::Dim(c) => Some(typed(c, kind)),
        other => Some(other),
    }
}

/// `a * b` or `a / b` where the types are not a number and something known.
fn product_of(a: CalcValue, b: CalcValue, divide: bool) -> Option<CalcValue> {
    use Kind::{Angle, Length};
    if divide
        && let (CalcValue::Dim(x), CalcValue::Dim(y)) = (&a, &b)
        && let (Some((i, x)), Some((j, y))) = (x.single_unit(), y.single_unit())
        && i == j
    {
        return Some(CalcValue::Number(x / y));
    }
    let ((a, ka), (b, kb)) = (lift(a), lift(b));
    let kind = match (ka, kb) {
        (Length(i), Length(j)) => Length(if divide { i - j } else { i + j }),
        (Angle, Length(0)) => Angle,
        (Length(0), Angle) if !divide => Angle,
        (Angle, Angle) if divide => Length(0),
        _ => return None,
    };
    if matches!(kind, Length(p) if p.abs() > MAX_POWER) {
        return None;
    }
    let known = |c: &SCalc| (c.is_plain() && only_px(&c.value)).then_some(c.value.px);
    // A length-percentage product is a percentage expression when its length-percentage operand
    // is one; number operands (which only scale it) do not add length units.
    let pct_only = if kind == Kind::Length(1) {
        if divide {
            ka == Kind::Length(1) && a.pct_only && kb == Kind::Length(0)
        } else {
            let a_dim = ka == Kind::Length(1) && a.pct_only;
            let b_dim = kb == Kind::Length(1) && b.pct_only;
            let a_ok = ka == Kind::Length(0) || a_dim;
            let b_ok = kb == Kind::Length(0) || b_dim;
            a_ok && b_ok && (a_dim || b_dim)
        }
    } else {
        false
    };
    let mut out = match (known(&a), known(&b)) {
        (_, Some(k)) if divide => typed(scale_value(a, 1.0 / k)?, kind),
        (_, Some(k)) if !divide => typed(scale_value(a, k)?, kind),
        (Some(k), _) if !divide => typed(scale_value(b, k)?, kind),
        _ if divide => math(MathOp::Div, vec![a, b], kind)?,
        _ => math(MathOp::Mul, vec![a, b], kind)?,
    };
    if let (Kind::Length(1), CalcValue::Dim(c) | CalcValue::Later(c, _)) = (kind, &mut out) {
        c.pct_only = pct_only;
    }
    Some(out)
}

/// `c * k` as an expression; a zero expression scaled by a non-finite number becomes a term,
/// which keeps `0 * NaN` and `0 / 0` NaN instead of losing it in the zero coefficient.
fn scale_value(c: SCalc, k: f64) -> Option<SCalc> {
    if !k.is_finite() && c.is_plain() && c.value == Lin::default() {
        return SCalc::of_term(TermOp::Math(MathOp::Mul), vec![c, constant(k)]);
    }
    Some(c.scale(k))
}

/// Keeps the minimal elements (`keep_small`) or the maximal ones, dropping dominated lines.
fn reduce(items: Vec<Lin>, keep_small: bool) -> Vec<Lin> {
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

/// `f(a, b)`, or NaN when either is NaN (`min()` and `max()` propagate it).
fn nan_or(a: f64, b: f64, f: fn(f64, f64) -> f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        f(a, b)
    }
}

/// Combines the arguments of `min()` / `max()` into one value.
fn min_max(is_min: bool, args: Vec<CalcValue>) -> Option<CalcValue> {
    if args.iter().all(|a| matches!(a, CalcValue::Angle(_))) {
        let mut angles = args.into_iter().filter_map(|v| {
            if let CalcValue::Angle(d) = v {
                Some(d)
            } else {
                None
            }
        });
        let first = angles.next()?;
        return Some(CalcValue::Angle(angles.fold(first, |a, b| {
            nan_or(a, b, if is_min { f64::min } else { f64::max })
        })));
    }
    if args.iter().all(|a| matches!(a, CalcValue::Number(_))) {
        let it = args.iter().filter_map(|a| match a {
            CalcValue::Number(n) => Some(*n),
            _ => None,
        });
        let n = if is_min {
            it.fold(f64::INFINITY, |a, b| nan_or(a, b, f64::min))
        } else {
            it.fold(f64::NEG_INFINITY, |a, b| nan_or(a, b, f64::max))
        };
        return Some(CalcValue::Number(n));
    }
    let mut dims = Vec::new();
    for a in args {
        match a {
            CalcValue::Dim(c) => dims.push(c),
            _ => return None,
        }
    }
    let pct_only = dims.iter().all(|c| c.pct_only);
    let op = if is_min { TermOp::Min } else { TermOp::Max };
    if !dims.iter().all(SCalc::is_plain) {
        let mut c = SCalc::of_term(op, dims)?;
        c.pct_only = pct_only;
        return Some(CalcValue::Dim(c));
    }
    let mut kept = reduce(dims.iter().map(|c| c.value).collect(), is_min).into_iter();
    let first = kept.next()?;
    let rest: Vec<Lin> = kept.collect();
    if rest.len() > MAX_BOUNDS {
        let mut c = SCalc::of_term(op, dims)?;
        c.pct_only = pct_only;
        return Some(CalcValue::Dim(c));
    }
    let mut c = SCalc::plain(first);
    c.pct_only = pct_only;
    if is_min {
        c.hi = rest;
    } else {
        c.lo = rest;
    }
    Some(CalcValue::Dim(c))
}

/// Scalar CSS values whose units can be compared without a layout context.
/// Relative lengths compare only with the same unit.
pub(crate) fn scalar(t: &Token) -> Option<(String, f64)> {
    let (kind, n) = match t {
        Token::Number { value, .. } => ("number".into(), *value),
        Token::Percentage(value) => ("%".into(), *value),
        Token::Dimension { value, unit, .. } => {
            let u = unit.to_ascii_lowercase();
            let v = *value;
            match u.as_str() {
                "deg" => ("deg".into(), v),
                "grad" => ("deg".into(), v * 0.9),
                "turn" => ("deg".into(), v * 360.0),
                "rad" => ("deg".into(), v.to_degrees()),
                "s" => ("s".into(), v),
                "ms" => ("s".into(), v / 1000.0),
                "hz" => ("hz".into(), v),
                "khz" => ("hz".into(), v * 1000.0),
                "dppx" | "x" => ("dppx".into(), v),
                "dpi" => ("dppx".into(), v / 96.0),
                "dpcm" => ("dppx".into(), v * 2.54 / 96.0),
                "px" | "pt" | "pc" | "in" | "cm" | "mm" | "q" => ("px".into(), unit_lin(v, &u)?.px),
                _ => {
                    unit_lin(v, &u)?;
                    (u, v)
                }
            }
        }
        _ => return None,
    };
    n.is_finite().then_some((kind, n))
}

/// `progress(<value>, <start>, <end>)` of CSS Values 5: a number in 0..1, or 0 when the
/// range is empty. Number arguments are folded here; length-percentage arguments are folded
/// when the value is a scalar multiple of the range in the unit space (all px, all `em`, ...).
/// A mix of units is a [`CalcValue::Later`]; percentages do not mix with lengths.
fn progress_fn(args: Vec<CalcValue>) -> Option<CalcValue> {
    let [value, start, end] = <[CalcValue; 3]>::try_from(args).ok()?;
    let progress = |v: f64, s: f64, e: f64| -> f64 {
        let range = e - s;
        if range == 0.0 {
            return 0.0;
        }
        let k = (v - s) / range;
        if k.is_nan() { 0.0 } else { k.clamp(0.0, 1.0) }
    };
    match (value, start, end) {
        (CalcValue::Number(v), CalcValue::Number(s), CalcValue::Number(e))
        | (CalcValue::Angle(v), CalcValue::Angle(s), CalcValue::Angle(e)) => {
            Some(CalcValue::Number(progress(v, s, e)))
        }
        (CalcValue::Dim(v), CalcValue::Dim(s), CalcValue::Dim(e)) => {
            if v.is_plain()
                && s.is_plain()
                && e.is_plain()
                && let Some(k) = ratio_progress(&v.value, &s.value, &e.value)
            {
                return Some(CalcValue::Number(k));
            }
            let args = vec![v, s, e];
            if args.iter().any(SCalc::has_percent) {
                return None;
            }
            math(MathOp::Progress, args, Kind::Length(0))
        }
        _ => None,
    }
}

/// The ratio of `v - s` to `e - s` when the three linear combinations are collinear in the
/// unit space; `None` otherwise. A zero range gives 0. Not allowed: `size` terms and
/// percentages whose terms cancel (their basis dependence is lost).
fn ratio_progress(v: &Lin, s: &Lin, e: &Lin) -> Option<f64> {
    let all = [v, s, e];
    let mut scale: f64 = 1.0;
    for l in all {
        if l.sz != 0.0
            || l.has_anchor()
            || (l.pct_seen - l.pct.abs()).abs() > 1e-9 * (1.0 + l.pct_seen.abs())
        {
            return None;
        }
        for c in l.coefs().into_iter().take(19) {
            scale = scale.max(c.abs());
        }
    }
    let eps = 1e-9 * scale;
    let (vc, sc, ec) = (v.coefs(), s.coefs(), e.coefs());
    let range: [f64; 19] = std::array::from_fn(|i| ec[i] - sc[i]);
    if range.iter().all(|r| r.abs() <= eps) {
        return Some(0.0);
    }
    let mut k: Option<f64> = None;
    for i in 0..19 {
        let r = range[i];
        let d = vc[i] - sc[i];
        if r.abs() <= eps {
            if d.abs() > eps {
                return None;
            }
            continue;
        }
        let ki = d / r;
        match k {
            Some(k0) if (ki - k0).abs() > 1e-9 * (1.0 + k0.abs()) => return None,
            Some(_) => {}
            None => k = Some(ki),
        }
    }
    let k = k?;
    if !k.is_finite() {
        return None;
    }
    Some(if k.is_nan() { 0.0 } else { k.clamp(0.0, 1.0) })
}

fn clamp_fn(args: Vec<CalcValue>) -> Option<CalcValue> {
    let [lo, v, hi] = <[CalcValue; 3]>::try_from(args).ok()?;
    match (lo, v, hi) {
        (CalcValue::Angle(lo), CalcValue::Angle(v), CalcValue::Angle(hi)) => Some(
            CalcValue::Angle(nan_or(lo, nan_or(v, hi, f64::min), f64::max)),
        ),
        (CalcValue::Number(lo), CalcValue::Number(v), CalcValue::Number(hi)) => Some(
            CalcValue::Number(nan_or(lo, nan_or(v, hi, f64::min), f64::max)),
        ),
        (CalcValue::Dim(lo), CalcValue::Dim(v), CalcValue::Dim(hi))
            if lo.is_plain() && v.is_plain() && hi.is_plain() =>
        {
            Some(CalcValue::Dim(SCalc {
                value: v.value,
                lo: vec![lo.value],
                hi: vec![hi.value],
                nl: None,
                hypot: None,
                term: None,
                anchors: Vec::new(),
                pct_only: lo.pct_only && v.pct_only && hi.pct_only,
            }))
        }
        // `max(lo, min(v, hi))`.
        (lo @ CalcValue::Dim(_), v @ CalcValue::Dim(_), hi @ CalcValue::Dim(_)) => {
            let upper = min_max(true, vec![v, hi])?;
            min_max(false, vec![lo, upper])
        }
        _ => None,
    }
}

/// Evaluates `op(a, b)` on numbers (css-values-4 section 10.3 and 10.4); NaN and infinities
/// follow the spec, and `b` is ignored for `abs`.
pub(crate) fn eval_nl(op: NlOp, a: f64, b: f64) -> f64 {
    if a.is_nan() || (op != NlOp::Abs && b.is_nan()) {
        return f64::NAN;
    }
    let step = b.abs();
    match op {
        NlOp::Abs => a.abs(),
        NlOp::Mod | NlOp::Rem => {
            if step == 0.0 || a.is_infinite() {
                return f64::NAN;
            }
            if b.is_infinite() {
                // The divisor is larger than any finite dividend.
                return if op == NlOp::Rem || a == 0.0 || (a < 0.0) == (b < 0.0) {
                    a
                } else {
                    f64::NAN
                };
            }
            if op == NlOp::Rem {
                a % b
            } else {
                a - b * (a / b).floor()
            }
        }
        _ => {
            if step == 0.0 || (a.is_infinite() && b.is_infinite()) {
                return f64::NAN;
            }
            if a.is_infinite() {
                return a;
            }
            if b.is_infinite() {
                return match op {
                    NlOp::RoundUp if a > 0.0 => f64::INFINITY,
                    NlOp::RoundUp => -0.0,
                    NlOp::RoundDown if a < 0.0 => f64::NEG_INFINITY,
                    NlOp::RoundDown => 0.0,
                    _ => 0.0f64.copysign(a),
                };
            }
            let lower = (a / step).floor() * step;
            let upper = lower + step;
            match op {
                NlOp::RoundUp => {
                    if lower == a {
                        a
                    } else {
                        upper
                    }
                }
                NlOp::RoundDown => lower,
                NlOp::RoundToZero => {
                    if a < 0.0 {
                        if lower == a { a } else { upper.min(0.0) }
                    } else {
                        lower
                    }
                }
                // Nearest; a tie goes to the upper neighbour.
                _ => {
                    if (a - lower) < (upper - a) {
                        lower
                    } else {
                        upper
                    }
                }
            }
        }
    }
}

/// `op(a, b, c)`; angles are degrees.
pub(crate) fn eval_math(op: MathOp, a: f64, b: Option<f64>, c: Option<f64>) -> f64 {
    let second = b.unwrap_or(0.0);
    match op {
        MathOp::Mul => a * second,
        MathOp::Div => a / second,
        MathOp::Sign if a == 0.0 => 0.0,
        MathOp::Sign => a.signum(),
        MathOp::Progress => {
            let range = c.unwrap_or(0.0) - second;
            if range == 0.0 {
                0.0
            } else {
                ((a - second) / range).clamp(0.0, 1.0)
            }
        }
        MathOp::Sin => a.to_radians().sin(),
        MathOp::Cos => a.to_radians().cos(),
        MathOp::Tan => a.to_radians().tan(),
        MathOp::Asin => a.asin().to_degrees(),
        MathOp::Acos => a.acos().to_degrees(),
        MathOp::Atan => a.atan().to_degrees(),
        MathOp::Atan2 => a.atan2(second).to_degrees(),
        MathOp::Pow => css_pow(a, second),
        MathOp::Sqrt => css_sqrt(a),
        MathOp::Log => css_log(a, b),
        MathOp::Exp => css_exp(a),
    }
}

/// `sqrt(sum(a_i^2))` for css-values-4 section 10.5: NaN is infectious, any infinity gives
/// +infinity, and the sum is scaled to avoid overflow.
pub(crate) fn hypot_f64(args: &[f64]) -> f64 {
    if args.iter().any(|a| a.is_nan()) {
        return f64::NAN;
    }
    if args.iter().any(|a| a.is_infinite()) {
        return f64::INFINITY;
    }
    let max = args.iter().fold(0.0f64, |m, a| m.max(a.abs()));
    if max == 0.0 {
        return 0.0;
    }
    let sum: f64 = args
        .iter()
        .map(|a| {
            let q = a / max;
            q * q
        })
        .sum();
    max * sum.sqrt()
}

/// `pow(A, B)` for css-values-4 section 10.5: NaN is infectious, and `±1` to an infinite
/// power is NaN.
fn css_pow(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if b == 0.0 {
        return 1.0;
    }
    if b.is_infinite() {
        if a.abs() == 1.0 {
            return f64::NAN;
        }
        if a == 0.0 || a.is_infinite() {
            return if b > 0.0 {
                if a == 0.0 { 0.0 } else { f64::INFINITY }
            } else if a == 0.0 {
                f64::INFINITY
            } else {
                0.0
            };
        }
        return if a.abs() < 1.0 {
            if b > 0.0 { 0.0 } else { f64::INFINITY }
        } else if b > 0.0 {
            f64::INFINITY
        } else {
            0.0
        };
    }
    a.powf(b)
}

/// `sqrt(A)` for css-values-4 section 10.5.
fn css_sqrt(a: f64) -> f64 {
    if a.is_nan() { f64::NAN } else { a.sqrt() }
}

/// `log(A, B)` (natural log when `b` is `None`) for css-values-4 section 10.5.
fn css_log(a: f64, b: Option<f64>) -> f64 {
    if a.is_nan() || b.is_some_and(f64::is_nan) {
        return f64::NAN;
    }
    if let Some(base) = b {
        if base <= 0.0 || base == 1.0 {
            return f64::NAN;
        }
        if a < 0.0 {
            return f64::NAN;
        }
        // log(A, B) = log(A) / log(B): the sign of the infinity flips for 0 < B < 1.
        if a == 0.0 {
            return if base > 1.0 {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        if a == 1.0 {
            return 0.0;
        }
        if a.is_infinite() {
            return if base > 1.0 {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            };
        }
        return a.ln() / base.ln();
    }
    if a < 0.0 {
        return f64::NAN;
    }
    if a == 0.0 {
        return f64::NEG_INFINITY;
    }
    if a == 1.0 {
        return 0.0;
    }
    if a.is_infinite() {
        return f64::INFINITY;
    }
    a.ln()
}

/// `exp(A)` for css-values-4 section 10.5.
fn css_exp(a: f64) -> f64 {
    if a.is_nan() { f64::NAN } else { a.exp() }
}

fn number_arg(v: CalcValue) -> Option<f64> {
    match v {
        CalcValue::Number(n) => Some(n),
        _ => None,
    }
}

/// `pow()`, `sqrt()`, `log()` and `exp()`: numbers only, folded when they are known.
fn exp_function(name: &str, args: Vec<CalcValue>) -> Option<CalcValue> {
    if args.iter().any(|a| matches!(a, CalcValue::Later(..))) {
        let op = match (name, args.len()) {
            ("pow", 2) => MathOp::Pow,
            ("sqrt", 1) => MathOp::Sqrt,
            ("exp", 1) => MathOp::Exp,
            ("log", 1 | 2) => MathOp::Log,
            _ => return None,
        };
        let numbers = args
            .into_iter()
            .map(|a| match lift(a) {
                (c, Kind::Length(0)) => Some(c),
                _ => None,
            })
            .collect::<Option<_>>()?;
        return math(op, numbers, Kind::Length(0));
    }
    match name {
        "pow" if args.len() == 2 => {
            let [a, b] = <[CalcValue; 2]>::try_from(args).ok()?;
            Some(CalcValue::Number(css_pow(number_arg(a)?, number_arg(b)?)))
        }
        "sqrt" if args.len() == 1 => Some(CalcValue::Number(css_sqrt(number_arg(
            args.into_iter().next()?,
        )?))),
        "exp" if args.len() == 1 => Some(CalcValue::Number(css_exp(number_arg(
            args.into_iter().next()?,
        )?))),
        "log" if args.len() == 1 => Some(CalcValue::Number(css_log(
            number_arg(args.into_iter().next()?)?,
            None,
        ))),
        "log" if args.len() == 2 => {
            let [a, b] = <[CalcValue; 2]>::try_from(args).ok()?;
            Some(CalcValue::Number(css_log(
                number_arg(a)?,
                Some(number_arg(b)?),
            )))
        }
        _ => None,
    }
}

/// Folds `hypot()` of linear combinations when they are all scalar multiples of one
/// non-negative unit-space vector (including all zero). Returns `None` when the arguments are
/// not collinear; the caller then keeps the term for unit resolution at computed-value time.
///
/// Deliberate deviation: collinearity uses a relative tolerance of 1e-9 times the largest
/// coefficient, so nearly (but not exactly) collinear arguments fold into one scaled vector.
fn fold_hypot(lins: &[Lin]) -> Option<Lin> {
    if lins.iter().any(Lin::has_anchor) {
        return None;
    }
    let vector = |l: &Lin| -> [f64; 19] {
        let c = l.coefs();
        std::array::from_fn(|i| c[i])
    };
    let saw_pct = lins.iter().any(Lin::has_pct);
    let mut dir: Option<[f64; 19]> = None;
    for l in lins {
        let v = vector(l);
        if v.iter().all(|&x| x == 0.0) {
            continue;
        }
        if v.iter().all(|&x| x >= 0.0) {
            dir = Some(v);
            break;
        }
        if v.iter().all(|&x| x <= 0.0) {
            dir = Some(std::array::from_fn(|i| -v[i]));
            break;
        }
        return None;
    }
    let Some(u) = dir else {
        let mut out = Lin::default();
        if saw_pct {
            out.pct_seen = f64::MIN_POSITIVE;
        }
        return Some(out);
    };
    let pivot = (0..19).max_by(|&i, &j| u[i].abs().total_cmp(&u[j].abs()))?;
    let mut scale = 0.0f64;
    for l in lins {
        for c in vector(l) {
            scale = scale.max(c.abs());
        }
    }
    let eps = 1e-9 * scale;
    let mut ks = Vec::with_capacity(lins.len());
    for l in lins {
        let v = vector(l);
        let k = v[pivot] / u[pivot];
        if !k.is_finite() {
            return None;
        }
        for i in 0..19 {
            let rhs = k * u[i];
            if (v[i] - rhs).abs() > eps * (1.0 + rhs.abs()) {
                return None;
            }
        }
        ks.push(k);
    }
    let mag = hypot_f64(&ks);
    if !mag.is_finite() {
        return None;
    }
    let mut coefs = [0.0f64; 20];
    coefs[..19].copy_from_slice(&u);
    let mut out = Lin::from_coefs(coefs).scale(mag);
    if saw_pct {
        out.pct_seen = out.pct_seen.max(out.pct.abs()).max(f64::MIN_POSITIVE);
    }
    Some(out)
}

/// `hypot(A, ...)` for css-values-4 section 10.5: multiplying numbers folds, and
/// length-percentages fold at parse time when collinear, otherwise they become one
/// [`SHypot`] term.
fn hypot_function(args: Vec<CalcValue>) -> Option<CalcValue> {
    if args.is_empty() {
        return None;
    }
    if args.iter().all(|a| matches!(a, CalcValue::Number(_))) {
        let mut nums = Vec::with_capacity(args.len());
        for a in args {
            match a {
                CalcValue::Number(n) => nums.push(n),
                _ => return None,
            }
        }
        return Some(CalcValue::Number(hypot_f64(&nums)));
    }
    let mut lins = Vec::with_capacity(args.len());
    for a in args {
        match a {
            CalcValue::Dim(c) if c.is_plain() => lins.push(c.value),
            _ => return None,
        }
    }
    let pct_only = lins.iter().all(Lin::is_pure_percent);
    if let Some(lin) = fold_hypot(&lins) {
        let mut c = SCalc::plain(lin);
        c.pct_only = pct_only;
        return Some(CalcValue::Dim(c));
    }
    Some(CalcValue::Dim(SCalc {
        value: Lin::default(),
        lo: Vec::new(),
        hi: Vec::new(),
        nl: None,
        hypot: Some(Box::new(SHypot { k: 1.0, args: lins })),
        term: None,
        anchors: Vec::new(),
        pct_only,
    }))
}

fn only_px(l: &Lin) -> bool {
    let mut c = l.coefs();
    c[0] = 0.0;
    c.iter().all(|v| *v == 0.0) && !l.has_anchor()
}

/// `op(a, b)` for two arguments of the same type.
fn two_args(op: NlOp, a: CalcValue, b: CalcValue) -> Option<CalcValue> {
    match (a, b) {
        (CalcValue::Number(a), CalcValue::Number(b)) => Some(CalcValue::Number(eval_nl(op, a, b))),
        (CalcValue::Dim(a), CalcValue::Dim(b)) if a.is_plain() && b.is_plain() => {
            if only_px(&a.value) && only_px(&b.value) {
                let px = eval_nl(op, a.value.px, b.value.px);
                return Some(CalcValue::Dim(SCalc::plain(Lin {
                    px: sane(px),
                    ..Lin::default()
                })));
            }
            Some(CalcValue::Dim(SCalc {
                nl: Some(Box::new(SNl {
                    op,
                    k: 1.0,
                    a: a.value,
                    b: b.value,
                })),
                pct_only: a.pct_only && b.pct_only,
                ..SCalc::plain(Lin::default())
            }))
        }
        // An argument with bounds or a term of its own, such as `round(min(100vw, 80rem), 1px)`.
        (CalcValue::Dim(a), CalcValue::Dim(b)) => {
            let pct_only = a.pct_only && b.pct_only;
            let mut c = SCalc::of_term(TermOp::Nl(op), vec![a, b])?;
            c.pct_only = pct_only;
            Some(CalcValue::Dim(c))
        }
        _ => None,
    }
}

/// The `abs()` / `sign()` / `round()` / `mod()` / `rem()` calls over already parsed arguments.
// Functions of scalar operands require no deferred evaluation. The parser
// already charges each argument against the same term and depth budgets.
fn scientific(name: &str, args: &[CalcValue]) -> Option<CalcValue> {
    use CalcValue::{Angle, Dim, Number};
    if let Some(v) = scientific_later(name, args) {
        return v;
    }
    Some(match (name, args) {
        ("sin" | "cos" | "tan", [Number(x) | Angle(x)]) => {
            let rad = if matches!(args[0], Angle(_)) {
                x.to_radians()
            } else {
                *x
            };
            Number(match name {
                "sin" => rad.sin(),
                "cos" => rad.cos(),
                _ => rad.tan(),
            })
        }
        ("asin", [Number(x)]) => Angle(x.asin().to_degrees()),
        ("acos", [Number(x)]) => Angle(x.acos().to_degrees()),
        ("atan", [Number(x)]) => Angle(x.atan().to_degrees()),
        ("atan2", [Number(y), Number(x)] | [Angle(y), Angle(x)]) => Angle(y.atan2(*x).to_degrees()),
        ("atan2", [Dim(y), Dim(x)]) => {
            let (iy, y) = y.single_unit()?;
            let (ix, x) = x.single_unit()?;
            if ix != iy {
                return None;
            }
            Angle(y.atan2(x).to_degrees())
        }
        ("hypot", [Number(_), ..]) => Number(args.iter().try_fold(0.0_f64, |acc, v| match v {
            Number(x) => Some(acc.hypot(*x)),
            _ => None,
        })?),
        ("hypot", [Angle(_), ..]) => Angle(args.iter().try_fold(0.0_f64, |acc, v| match v {
            Angle(x) => Some(acc.hypot(*x)),
            _ => None,
        })?),
        ("hypot", [Dim(_), ..]) => {
            let mut norm = 0.0_f64;
            let mut basis = None;
            for v in args {
                let Dim(c) = v else { return None };
                let (unit, x) = c.single_unit()?;
                if x == 0.0 {
                    continue;
                }
                match basis {
                    Some((u, _, _)) if u != unit => return None,
                    None => basis = Some((unit, c, x)),
                    _ => {}
                }
                norm = norm.hypot(x);
            }
            if let Some((_, c, x)) = basis {
                Dim(c.clone().scale(norm / x))
            } else {
                args.first()?.clone()
            }
        }
        _ => return None,
    })
}

/// A trigonometric function of arguments that are known later; `None` when they all are known.
fn scientific_later(name: &str, args: &[CalcValue]) -> Option<Option<CalcValue>> {
    let apart = |a: &CalcValue, b: &CalcValue| match (a, b) {
        (CalcValue::Dim(a), CalcValue::Dim(b)) => {
            let unit = |c: &SCalc| c.single_unit().map(|(unit, _)| unit);
            unit(a).is_none() || unit(a) != unit(b)
        }
        _ => false,
    };
    let later = args.iter().any(|a| matches!(a, CalcValue::Later(..)));
    if !later && !(name == "atan2" && args.len() == 2 && apart(&args[0], &args[1])) {
        return None;
    }
    let number = Kind::Length(0);
    let args: Vec<_> = args.iter().cloned().map(lift).collect();
    Some(match (name, &args[..]) {
        ("sin" | "cos" | "tan", [(c, kind)]) => {
            // `tan(atan2(y, x))` is `y / x`, the way to divide lengths before typed division.
            if name == "tan"
                && *kind == Kind::Angle
                && let Some(t) = &c.term
                && t.op == TermOp::Math(MathOp::Atan2)
                && *c
                    == (SCalc {
                        term: Some(t.clone()),
                        ..constant(0.0)
                    })
                && t.k == 1.0
                && let [y, x] = &t.args[..]
            {
                return Some(product_of(
                    CalcValue::Dim(y.clone()),
                    CalcValue::Dim(x.clone()),
                    true,
                ));
            }
            let degrees = match kind {
                Kind::Angle => c.clone(),
                Kind::Length(0) => c.scale(180.0 / std::f64::consts::PI),
                Kind::Length(_) => return Some(None),
            };
            let op = match name {
                "sin" => MathOp::Sin,
                "cos" => MathOp::Cos,
                _ => MathOp::Tan,
            };
            math(op, vec![degrees], number)
        }
        ("asin" | "acos" | "atan", [(c, Kind::Length(0))]) => {
            let op = match name {
                "asin" => MathOp::Asin,
                "acos" => MathOp::Acos,
                _ => MathOp::Atan,
            };
            math(op, vec![c.clone()], Kind::Angle)
        }
        ("atan2", [(y, a), (x, b)]) if a == b => {
            math(MathOp::Atan2, vec![y.clone(), x.clone()], Kind::Angle)
        }
        _ => None,
    })
}

fn nl_function(name: &str, strategy: Option<NlOp>, mut args: Vec<CalcValue>) -> Option<CalcValue> {
    match name {
        "abs" | "sign" if args.len() == 1 && strategy.is_none() => match args.pop()? {
            CalcValue::Number(n) => Some(CalcValue::Number(if name == "abs" {
                n.abs()
            } else if n.is_nan() || n == 0.0 {
                n
            } else {
                n.signum()
            })),
            CalcValue::Dim(c) if c.is_plain() => {
                if name == "sign" {
                    // Known for a single unit (every unit is a non-negative quantity).
                    if let Some((_, v)) = c.single_unit() {
                        return Some(CalcValue::Number(if v == 0.0 { v } else { v.signum() }));
                    }
                    return math(MathOp::Sign, vec![c], Kind::Length(0));
                }
                if only_px(&c.value) {
                    return Some(CalcValue::Dim(SCalc::plain(Lin {
                        px: c.value.px.abs(),
                        ..Lin::default()
                    })));
                }
                Some(CalcValue::Dim(SCalc {
                    nl: Some(Box::new(SNl {
                        op: NlOp::Abs,
                        k: 1.0,
                        a: c.value,
                        b: Lin::default(),
                    })),
                    pct_only: c.pct_only,
                    ..SCalc::plain(Lin::default())
                }))
            }
            CalcValue::Angle(v) if name == "abs" => Some(CalcValue::Angle(v.abs())),
            CalcValue::Angle(v) => Some(CalcValue::Number(if v == 0.0 { v } else { v.signum() })),
            CalcValue::Dim(c) if name == "abs" => {
                let pct_only = c.pct_only;
                let mut out = SCalc::of_term(TermOp::Nl(NlOp::Abs), vec![c])?;
                out.pct_only = pct_only;
                Some(CalcValue::Dim(out))
            }
            CalcValue::Dim(c) => math(MathOp::Sign, vec![c], Kind::Length(0)),
            CalcValue::Later(..) => None,
        },
        "mod" | "rem" if args.len() == 2 && strategy.is_none() => {
            let b = args.pop()?;
            let a = args.pop()?;
            two_args(if name == "mod" { NlOp::Mod } else { NlOp::Rem }, a, b)
        }
        "round" => {
            let op = strategy.unwrap_or(NlOp::RoundNearest);
            match args.len() {
                2 => {
                    let b = args.pop()?;
                    let a = args.pop()?;
                    two_args(op, a, b)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    terms: usize,
    /// Whether the `size` keyword is a valid term (inside a `calc-size()` calculation).
    allow_size: bool,
    /// Whether `anchor-size()` is a valid term (sizing, margin and inset properties).
    allow_anchor_size: bool,
    /// Whether `anchor()` is a valid term (inset properties and their fallbacks).
    allow_anchor: bool,
    /// Whether an anchor function's fallback may be negative (margins and insets).
    anchor_negative: bool,
    /// The number of enclosing anchor functions (nesting depth budget).
    anchor_depth: usize,
    /// The anchor functions seen so far in this expression.
    anchors: Vec<crate::properties::AnchorTermSpec>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.toks.get(self.pos)
    }

    fn sum(&mut self, depth: usize) -> Option<CalcValue> {
        let mut acc = self.product(depth)?;
        loop {
            let negate = match self.peek() {
                Some(Token::Delim('+')) => false,
                Some(Token::Delim('-')) => true,
                _ => return Some(acc),
            };
            self.pos += 1;
            let rhs = self.product(depth)?;
            acc = match (acc, rhs) {
                (CalcValue::Number(a), CalcValue::Number(b)) => {
                    CalcValue::Number(if negate { a - b } else { a + b })
                }
                (CalcValue::Angle(a), CalcValue::Angle(b)) => {
                    CalcValue::Angle(if negate { a - b } else { a + b })
                }
                (CalcValue::Dim(a), CalcValue::Dim(b)) => {
                    CalcValue::Dim(a.add(&if negate { b.neg() } else { b })?)
                }
                (a, b) => {
                    let ((a, kind), (b, other)) = (lift(a), lift(b));
                    if kind != other {
                        return None;
                    }
                    typed(a.add(&if negate { b.neg() } else { b })?, kind)
                }
            };
        }
    }

    fn product(&mut self, depth: usize) -> Option<CalcValue> {
        let mut acc = self.unary(depth)?;
        loop {
            let divide = match self.peek() {
                Some(Token::Delim('*')) => false,
                Some(Token::Delim('/')) => true,
                _ => return Some(acc),
            };
            self.pos += 1;
            let rhs = self.unary(depth)?;
            acc = match (acc, rhs) {
                (CalcValue::Number(a), CalcValue::Number(b)) => {
                    CalcValue::Number(if divide { a / b } else { a * b })
                }
                (CalcValue::Angle(a), CalcValue::Number(b)) => {
                    CalcValue::Angle(if divide { a / b } else { a * b })
                }
                (CalcValue::Number(a), CalcValue::Angle(b)) if !divide => CalcValue::Angle(a * b),
                (CalcValue::Dim(a), CalcValue::Number(b)) => {
                    if divide {
                        CalcValue::Dim(scale_value(a, 1.0 / b)?)
                    } else {
                        CalcValue::Dim(scale_value(a, b)?)
                    }
                }
                (CalcValue::Number(a), CalcValue::Dim(b)) if !divide => {
                    CalcValue::Dim(scale_value(b, a)?)
                }
                (a, b) => product_of(a, b, divide)?,
            };
        }
    }

    fn unary(&mut self, depth: usize) -> Option<CalcValue> {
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
            Token::Number { value, .. } => Some(CalcValue::Number(sane(value))),
            Token::Percentage(p) => {
                let mut c = SCalc::plain(Lin {
                    pct: sane(p),
                    pct_seen: sane(p).abs().max(f64::MIN_POSITIVE),
                    ..Lin::default()
                });
                c.pct_only = true;
                Some(CalcValue::Dim(c))
            }
            Token::Dimension { value, unit, .. } => {
                let v = sane(value);
                match unit.to_ascii_lowercase().as_str() {
                    "deg" => Some(CalcValue::Angle(v)),
                    "rad" => Some(CalcValue::Angle(v.to_degrees())),
                    "turn" => Some(CalcValue::Angle(v * 360.0)),
                    "grad" => Some(CalcValue::Angle(v * 0.9)),
                    unit => Some(CalcValue::Dim(SCalc::plain(unit_lin(v, unit)?))),
                }
            }
            Token::LParen => {
                let v = self.sum(depth + 1)?;
                self.expect_rparen()?;
                Some(v)
            }
            Token::Ident(id) => match id.to_ascii_lowercase().as_str() {
                "size" if self.allow_size => Some(CalcValue::Dim(SCalc::plain(Lin {
                    sz: 1.0,
                    ..Lin::default()
                }))),
                "e" => Some(CalcValue::Number(std::f64::consts::E)),
                "pi" => Some(CalcValue::Number(std::f64::consts::PI)),
                "infinity" => Some(CalcValue::Number(f64::INFINITY)),
                "-infinity" => Some(CalcValue::Number(f64::NEG_INFINITY)),
                "nan" => Some(CalcValue::Number(f64::NAN)),
                _ => None,
            },
            Token::Function(name) => {
                let name = name.to_ascii_lowercase();
                if name == "anchor-size" || name == "anchor" {
                    let is_anchor = name == "anchor";
                    if (is_anchor && !self.allow_anchor)
                        || (!is_anchor && !self.allow_anchor_size)
                        || self.anchors.len() >= crate::MAX_CALC_ANCHORS
                    {
                        return None;
                    }
                    let start = self.pos - 1;
                    let (end, closed) = crate::parser::skip_block(self.toks, start);
                    if !closed {
                        return None;
                    }
                    let ctx = crate::properties::AnchorCtx {
                        allow_anchor: self.allow_anchor,
                        allow_anchor_size: self.allow_anchor_size,
                        negative: self.anchor_negative,
                        depth: self.anchor_depth,
                    };
                    let term = if is_anchor {
                        crate::properties::AnchorTermSpec::Anchor(
                            crate::properties::parse_anchor_spec_with(&self.toks[start..end], ctx)?,
                        )
                    } else {
                        crate::properties::AnchorTermSpec::AnchorSize(
                            crate::properties::parse_anchor_size_with(&self.toks[start..end], ctx)?,
                        )
                    };
                    self.pos = end;
                    let index = self.anchors.len();
                    self.anchors.push(term);
                    let mut l = Lin::default();
                    l.anchor[index] = 1.0;
                    return Some(CalcValue::Dim(SCalc::plain(l)));
                }
                // Keep time, frequency and resolution units local to progress().
                // They must not be accepted as numbers elsewhere in calc().
                if name == "progress"
                    && let [v, Token::Comma, s, Token::Comma, e, Token::RParen, ..] =
                        &self.toks[self.pos..]
                    && let Some((kind, value)) = scalar(v)
                    && matches!(kind.as_str(), "s" | "hz" | "dppx")
                {
                    let (a, start) = scalar(s)?;
                    let (b, end) = scalar(e)?;
                    self.terms += 3;
                    if a != kind || b != kind || self.terms > MAX_TERMS || depth == MAX_DEPTH {
                        return None;
                    }
                    self.pos += 6;
                    return progress_fn(vec![
                        CalcValue::Number(value),
                        CalcValue::Number(start),
                        CalcValue::Number(end),
                    ]);
                }
                if name == "clamp" {
                    let (lo, v, hi) = self.clamp_args(depth)?;
                    return match (lo, hi) {
                        (Some(lo), Some(hi)) => same_type(vec![lo, v, hi], clamp_fn),
                        // `clamp(none, VAL, MAX)` leaves the lower side open: `min(VAL, MAX)`.
                        (None, Some(hi)) => same_type(vec![v, hi], |a| min_max(true, a)),
                        // `clamp(MIN, VAL, none)` leaves the upper side open: `max(MIN, VAL)`.
                        (Some(lo), None) => same_type(vec![lo, v], |a| min_max(false, a)),
                        // `clamp(none, VAL, none)` is VAL.
                        (None, None) => same_type(vec![v], |mut a| a.pop()),
                    };
                }
                let mut strategy = None;
                if name == "round"
                    && let Some(Token::Ident(id)) = self.peek()
                {
                    strategy = Some(match id.to_ascii_lowercase().as_str() {
                        "nearest" => NlOp::RoundNearest,
                        "up" => NlOp::RoundUp,
                        "down" => NlOp::RoundDown,
                        "to-zero" => NlOp::RoundToZero,
                        _ => return None,
                    });
                    self.pos += 1;
                    if !matches!(self.peek(), Some(Token::Comma)) {
                        return None;
                    }
                    self.pos += 1;
                }
                let mut args = vec![self.sum(depth + 1)?];
                while matches!(self.peek(), Some(Token::Comma)) {
                    self.pos += 1;
                    args.push(self.sum(depth + 1)?);
                }
                self.expect_rparen()?;
                match name.as_str() {
                    "calc" | "-webkit-calc" if args.len() == 1 => args.pop(),
                    "min" => same_type(args, |args| min_max(true, args)),
                    "max" => same_type(args, |args| min_max(false, args)),
                    "round" | "mod" | "rem" | "abs" | "sign" => {
                        // The step of `round(A)` is the number 1.
                        if name == "round" && args.len() == 1 {
                            args.push(CalcValue::Number(1.0));
                        }
                        same_type(args, |args| nl_function(&name, strategy, args))
                    }
                    "pow" | "sqrt" | "log" | "exp" => exp_function(&name, args),
                    "hypot" if args.iter().any(|a| matches!(a, CalcValue::Angle(_))) => {
                        scientific(&name, &args)
                    }
                    "hypot" => same_type(args, hypot_function),
                    "progress" => same_type(args, progress_fn),
                    "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "atan2" => {
                        scientific(&name, &args)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `clamp()` arguments. `none` is allowed as the first or third argument only and leaves
    /// that side open (CSS Values 4 §10.2); the middle argument must be a calculation.
    fn clamp_args(
        &mut self,
        depth: usize,
    ) -> Option<(Option<CalcValue>, CalcValue, Option<CalcValue>)> {
        let is_none = |t: Option<&Token>| matches!(t, Some(Token::Ident(id)) if id.eq_ignore_ascii_case("none"));
        let lo = if is_none(self.peek()) {
            self.pos += 1;
            self.count_term()?;
            None
        } else {
            Some(self.sum(depth + 1)?)
        };
        if !matches!(self.peek(), Some(Token::Comma)) {
            return None;
        }
        self.pos += 1;
        let v = self.sum(depth + 1)?;
        if !matches!(self.peek(), Some(Token::Comma)) {
            return None;
        }
        self.pos += 1;
        let hi = if is_none(self.peek()) {
            self.pos += 1;
            self.count_term()?;
            None
        } else {
            Some(self.sum(depth + 1)?)
        };
        self.expect_rparen()?;
        Some((lo, v, hi))
    }

    fn count_term(&mut self) -> Option<()> {
        self.terms += 1;
        (self.terms <= MAX_TERMS).then_some(())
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

/// Attaches the `anchor-size()` table to the root of a parsed expression.
fn with_anchors(v: CalcValue, anchors: Vec<crate::properties::AnchorTermSpec>) -> CalcValue {
    if anchors.is_empty() {
        return v;
    }
    match v {
        CalcValue::Dim(c) => CalcValue::Dim(SCalc { anchors, ..c }),
        CalcValue::Later(c, k) => CalcValue::Later(SCalc { anchors, ..c }, k),
        other => other,
    }
}

/// Parses `toks`, which must be exactly one `calc()` / `min()` / `max()` / `clamp()` call.
pub(crate) fn parse_math(toks: &[Token]) -> Option<CalcValue> {
    parse_math_inner(toks, false, false, false, 0)
}

/// [`parse_math`] in a sizing, margin or inset property or anchor fallback: anchor terms are
/// valid (`anchor-size()` always; `anchor()` when `allow_anchor` is set for inset properties)
/// and their fallbacks may be negative when `allow_negative` is set. `anchor_depth` is the
/// number of enclosing anchor functions.
pub(crate) fn parse_math_with_anchors(
    toks: &[Token],
    allow_anchor: bool,
    allow_negative: bool,
    anchor_depth: usize,
) -> Option<CalcValue> {
    parse_math_inner(toks, true, allow_anchor, allow_negative, anchor_depth)
}

fn parse_math_inner(
    toks: &[Token],
    allow_anchor_size: bool,
    allow_anchor: bool,
    anchor_negative: bool,
    anchor_depth: usize,
) -> Option<CalcValue> {
    if !matches!(toks.first(), Some(Token::Function(_))) {
        return None;
    }
    let mut p = Parser {
        toks,
        pos: 0,
        terms: 0,
        allow_size: false,
        allow_anchor_size,
        allow_anchor,
        anchor_negative,
        anchor_depth,
        anchors: Vec::new(),
    };
    // `unary` handles the function itself; the whole slice must be consumed.
    let v = p.unary(0)?;
    (p.pos == toks.len()).then_some(with_anchors(v, p.anchors))
}

/// Parses a `<calc-sum>` spanning all of `toks` for the calculation of a `calc-size()` function:
/// a length-percentage expression in which the `size` keyword is a term standing for the basis.
pub(crate) fn parse_calc_size_sum(toks: &[Token]) -> Option<SCalc> {
    if toks.is_empty() {
        return None;
    }
    let mut p = Parser {
        toks,
        pos: 0,
        terms: 0,
        allow_size: true,
        allow_anchor_size: false,
        allow_anchor: false,
        anchor_negative: false,
        anchor_depth: 0,
        anchors: Vec::new(),
    };
    let v = p.sum(0)?;
    if p.pos != toks.len() {
        return None;
    }
    match v {
        CalcValue::Dim(c) => Some(c),
        _ => None,
    }
}

/// `c` with the `size` coefficient `sz` replaced by `basis` (a plain linear combination).
/// `None` when `basis` is bounded or has a `round()`-like term (then the expression stays
/// `calc-size()`), or when the result is not representable.
pub(crate) fn substitute_size(c: &SCalc, basis: &Lin) -> Option<SCalc> {
    let sub = |l: &Lin| -> Lin {
        let mut out = Lin { sz: 0.0, ..*l };
        if l.sz != 0.0 {
            out = out.add(basis.scale(l.sz));
        }
        out
    };
    let map_list = |v: &[Lin]| -> Vec<Lin> { v.iter().map(sub).collect() };
    let nl = c.nl.as_ref().map(|n| {
        Box::new(SNl {
            op: n.op,
            k: n.k,
            a: sub(&n.a),
            b: sub(&n.b),
        })
    });
    let hypot = c.hypot.as_ref().map(|h| {
        Box::new(SHypot {
            k: h.k,
            args: map_list(&h.args),
        })
    });
    let term = match &c.term {
        Some(t) => Some(Box::new(STerm {
            op: t.op,
            k: t.k,
            args: t
                .args
                .iter()
                .map(|a| substitute_size(a, basis))
                .collect::<Option<_>>()?,
        })),
        None => None,
    };
    Some(SCalc {
        value: sub(&c.value),
        lo: map_list(&c.lo),
        hi: map_list(&c.hi),
        nl,
        hypot,
        term,
        anchors: c.anchors.clone(),
        pct_only: c.pct_only,
    })
}
