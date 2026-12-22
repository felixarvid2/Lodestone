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
//! non-negative quantities). A bounded value can be shifted and scaled by a number but two
//! bounded values cannot be added, and a `min`/`max` keeps at most [`MAX_BOUNDS`] bounds on a
//! side; both cases make the declaration invalid. `ch` and `ex` stay
//! separate coefficients until the element's font is known.
//!
//! `round()`, `mod()`, `rem()` and `abs()` of length-percentages cannot be reduced to that form
//! (the percentage basis is only known at layout). Such an expression is kept as one extra term
//! of the reduced form, `value + k * op(a, b)` with `a` and `b` linear combinations ([`SNl`]); it
//! can be shifted and scaled like a bounded value but two of them cannot be added, and their
//! arguments must be plain linear combinations (no nested `min()`, `round()` ...), otherwise the
//! declaration is invalid. All-number arguments (including the constants `e`, `pi`, `infinity`,
//! `-infinity` and `NaN`) are folded while parsing, as are length arguments that are all px.
//! `sign()` of a length is only accepted when the argument is a single unit (its sign is then
//! known); NaN and infinite numbers survive until a value is used.
//!
//! The exponential functions of CSS Values 4 §10.5 fold the same way: `pow()`, `sqrt()`, `log()`
//! and `exp()` take numbers and fold while parsing; `hypot()` takes all numbers, or all lengths,
//! or all percentages. Percentage arguments fold while parsing (every percentage scales with the
//! basis). Length arguments that are collinear non-negative linear combinations fold too; any
//! other length `hypot()` is kept as one extra term ([`SHypot`]) and evaluated after relative
//! units resolve (`resolve_calc`). `hypot()` of mixed types, a length-percentage argument,
//! non-collinear arguments inside `min()`/`max()`/`clamp()` and a `size` argument are invalid.
//!
//! Limits: nesting deeper than [`MAX_DEPTH`] or more than [`MAX_TERMS`] operands is invalid.
//! Division by zero is invalid. All arithmetic is finite: coefficients saturate at ±[`BIG`].

use crate::NlOp;
use crate::tokenizer::Token;
use crate::values::unit_lin;

pub(crate) const MAX_DEPTH: usize = 16;
pub(crate) const MAX_TERMS: usize = 64;
/// Most `min()` / `max()` arguments (beyond the first) that survive reduction.
pub(crate) const MAX_BOUNDS: usize = 2;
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
    /// Coefficient of the `size` keyword inside `calc-size()` (CSS Values 5 §10.5): the
    /// coefficient of the basis value. Zero outside `calc-size()`.
    pub sz: f64,
    /// Sum of the magnitudes of the percentage terms: unlike `pct` it does not cancel
    /// (`10% - 10%` still depends on the percentage basis, CSS Values 4 §10.2).
    pub pct_seen: f64,
}

impl Lin {
    fn coefs(&self) -> [f64; 16] {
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
            self.sz,
            self.pct_seen,
        ]
    }
    fn from_coefs(c: [f64; 16]) -> Lin {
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
            sz: sane(c[14]),
            pct_seen: sane(c[15]),
        }
    }
    fn zip(self, o: Lin, f: impl Fn(f64, f64) -> f64) -> Lin {
        let (a, b) = (self.coefs(), o.coefs());
        Lin::from_coefs(std::array::from_fn(|i| f(a[i], b[i])))
    }
    pub(crate) fn has_pct(&self) -> bool {
        self.pct != 0.0 || self.pct_seen != 0.0
    }
    pub(crate) fn add(self, o: Lin) -> Lin {
        self.zip(o, |a, b| a + b)
    }
    fn scale(self, k: f64) -> Lin {
        let mut l = self.zip(Lin::default(), |a, _| a * k);
        l.pct_seen = sane(self.pct_seen * k.abs());
        l
    }
    /// `self <= o` for every non-negative value of every unit (and of `size`).
    fn le(&self, o: &Lin) -> bool {
        self.coefs()
            .iter()
            .zip(o.coefs())
            .take(15)
            .all(|(a, b)| *a <= b)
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
    /// An extra term `k * hypot(args...)` of lengths (evaluated after units resolve).
    pub hypot: Option<Box<SHypot>>,
}

/// `k * op(a, b)`: a `round()`, `mod()`, `rem()` or `abs()` (then `b` is unused).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct SNl {
    pub op: NlOp,
    pub k: f64,
    pub a: Lin,
    pub b: Lin,
}

/// `k * hypot(args...)`: a length `hypot()` that was not collinear at parse time. The arguments
/// are length-only calculations (no percentages or `size`), resolved recursively.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SHypot {
    pub k: f64,
    pub args: Vec<SCalc>,
}

impl SCalc {
    pub(crate) fn plain(value: Lin) -> SCalc {
        SCalc {
            value,
            lo: Vec::new(),
            hi: Vec::new(),
            nl: None,
            hypot: None,
        }
    }
    pub(crate) fn is_plain(&self) -> bool {
        self.lo.is_empty() && self.hi.is_empty() && self.nl.is_none() && self.hypot.is_none()
    }
    fn map(&self, f: impl Fn(Lin) -> Lin) -> SCalc {
        SCalc {
            value: f(self.value),
            lo: self.lo.iter().map(|l| f(*l)).collect(),
            hi: self.hi.iter().map(|l| f(*l)).collect(),
            nl: self.nl.clone(),
            hypot: self.hypot.clone(),
        }
    }
    fn neg(&self) -> SCalc {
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
            hypot: self.hypot.as_deref().map(|h| {
                Box::new(SHypot {
                    k: sane(-h.k),
                    args: h.args.clone(),
                })
            }),
        }
    }
    fn scale(&self, k: f64) -> SCalc {
        if k == 0.0 {
            SCalc::plain(Lin::default())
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
            s
        }
    }
    fn add(&self, o: &SCalc) -> Option<SCalc> {
        match (self.is_plain(), o.is_plain()) {
            (true, true) => Some(SCalc::plain(self.value.add(o.value))),
            (false, true) => Some(self.map(|l| l.add(o.value))),
            (true, false) => Some(o.map(|l| l.add(self.value))),
            (false, false) => None,
        }
    }

    /// The single coefficient this expression equals, when it is that simple.
    pub(crate) fn single_unit(&self) -> Option<(usize, f64)> {
        if !self.is_plain() || self.value.sz != 0.0 {
            return None;
        }
        let c = self.value.coefs();
        if self.value.pct == 0.0 && self.value.pct_seen != 0.0 {
            return None;
        }
        let mut nz = c.iter().take(14).enumerate().filter(|(_, v)| **v != 0.0);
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
                .is_some_and(|h| h.args.iter().any(SCalc::has_percent))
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
                .is_some_and(|h| h.args.iter().any(SCalc::has_size))
    }

    /// Whether this expression is exactly the `size` keyword (coefficient 1, no other term).
    pub(crate) fn is_size_only(&self) -> bool {
        self.lo.is_empty()
            && self.hi.is_empty()
            && self.nl.is_none()
            && self.hypot.is_none()
            && self.value.sz == 1.0
            && self.value.pct_seen == 0.0
            && self
                .value
                .coefs()
                .iter()
                .enumerate()
                .all(|(i, v)| i == 14 || *v == 0.0)
    }

    /// The value of a computed `calc-size()` calculation (all units already in px, percent and
    /// `size`): `base` is the percentage basis (`None`: a percentage makes it unresolved) and
    /// `size` is the basis size in px. Clamped to `±1e7`; NaN becomes 0.
    pub(crate) fn eval(&self, base: Option<f32>, size: f32) -> Option<f32> {
        let base = base.map(f64::from);
        let size = f64::from(size);
        let at = |l: &Lin| -> Option<f64> {
            if l.has_pct() && base.is_none() {
                return None;
            }
            let base = base.unwrap_or(0.0);
            Some(l.px + l.pct / 100.0 * base + l.sz * size)
        };
        let v = self.eval_with(&at)?;
        Some(if v.is_nan() {
            0.0
        } else {
            v.clamp(-1e7, 1e7) as f32
        })
    }

    /// Evaluates this calculation with `at` giving the value of each linear combination. Null
    /// when an argument cannot be resolved (a percentage without a basis).
    pub(crate) fn eval_with(&self, at: &dyn Fn(&Lin) -> Option<f64>) -> Option<f64> {
        let mut v = at(&self.value)?;
        if let Some(n) = &self.nl {
            let a = at(&n.a)?;
            let b = at(&n.b)?;
            let r = eval_nl(n.op, a, b) * n.k;
            v += if r.is_nan() { 0.0 } else { r };
        }
        if let Some(h) = &self.hypot {
            let mut sum = 0.0f64;
            for arg in &h.args {
                let x = arg.eval_with(at)?;
                sum += x * x;
            }
            let r = sum.sqrt() * h.k;
            v += if r.is_nan() { 0.0 } else { r };
        }
        for h in &self.hi {
            v = v.min(at(h)?);
        }
        for l in &self.lo {
            v = v.max(at(l)?);
        }
        Some(v)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CalcValue {
    Number(f64),
    Dim(SCalc),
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
    if args.iter().all(|a| matches!(a, CalcValue::Number(_))) {
        let it = args.iter().filter_map(|a| match a {
            CalcValue::Number(n) => Some(*n),
            CalcValue::Dim(_) => None,
        });
        let n = if is_min {
            it.fold(f64::INFINITY, |a, b| nan_or(a, b, f64::min))
        } else {
            it.fold(f64::NEG_INFINITY, |a, b| nan_or(a, b, f64::max))
        };
        return Some(CalcValue::Number(n));
    }
    let mut lins = Vec::new();
    for a in args {
        match a {
            CalcValue::Dim(c) if c.is_plain() => lins.push(c.value),
            _ => return None,
        }
    }
    let mut kept = reduce(lins, is_min).into_iter();
    let first = kept.next()?;
    let rest: Vec<Lin> = kept.collect();
    if rest.len() > MAX_BOUNDS {
        return None;
    }
    let mut c = SCalc::plain(first);
    if is_min {
        c.hi = rest;
    } else {
        c.lo = rest;
    }
    Some(CalcValue::Dim(c))
}

/// `progress(<value>, <start>, <end>)` of CSS Values 5: a number in 0..1, or 0 when the
/// range is empty. Number arguments are folded here; length-percentage arguments are folded
/// when the value is a scalar multiple of the range in the unit space (all px, all `em`, ...).
/// A mix whose ratio is only known once the units resolve is invalid at parse time.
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
        (CalcValue::Number(v), CalcValue::Number(s), CalcValue::Number(e)) => {
            Some(CalcValue::Number(progress(v, s, e)))
        }
        (CalcValue::Dim(v), CalcValue::Dim(s), CalcValue::Dim(e)) => {
            if !v.is_plain() || !s.is_plain() || !e.is_plain() {
                return None;
            }
            ratio_progress(&v.value, &s.value, &e.value).map(CalcValue::Number)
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
        if l.sz != 0.0 || (l.pct_seen - l.pct.abs()).abs() > 1e-9 * (1.0 + l.pct_seen.abs()) {
            return None;
        }
        for c in l.coefs().into_iter().take(15) {
            scale = scale.max(c.abs());
        }
    }
    let eps = 1e-9 * scale;
    let (vc, sc, ec) = (v.coefs(), s.coefs(), e.coefs());
    let range: [f64; 15] = std::array::from_fn(|i| ec[i] - sc[i]);
    if range.iter().all(|r| r.abs() <= eps) {
        return Some(0.0);
    }
    let mut k: Option<f64> = None;
    for i in 0..15 {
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
            }))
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

fn only_px(l: &Lin) -> bool {
    let mut c = l.coefs();
    c[0] = 0.0;
    c.iter().all(|v| *v == 0.0)
}

/// The length units of `l`: `px`, `em`, `rem`, `vw`, `vh`, `vmin`, `vmax`, `ch`, `ex`, `cqw`,
/// `cqh`, `cqmin`, `cqmax` (no percentage or `size`).
fn length_units(l: &Lin) -> [f64; 13] {
    [
        l.px, l.em, l.rem, l.vw, l.vh, l.vmin, l.vmax, l.ch, l.ex, l.cqw, l.cqh, l.cqmin, l.cqmax,
    ]
}

fn with_length_units(u: [f64; 13]) -> Lin {
    Lin {
        px: sane(u[0]),
        em: sane(u[1]),
        rem: sane(u[2]),
        vw: sane(u[3]),
        vh: sane(u[4]),
        vmin: sane(u[5]),
        vmax: sane(u[6]),
        ch: sane(u[7]),
        ex: sane(u[8]),
        cqw: sane(u[9]),
        cqh: sane(u[10]),
        cqmin: sane(u[11]),
        cqmax: sane(u[12]),
        ..Lin::default()
    }
}

/// Whether `l` has no coefficient other than its percentage terms.
fn only_pct(l: &Lin) -> bool {
    let mut c = l.coefs();
    c[7] = 0.0;
    c[15] = 0.0;
    c.iter().all(|v| *v == 0.0)
}

/// Whether every term of `c` is a percentage (so its value scales with the percentage basis).
fn pure_percentage(c: &SCalc) -> bool {
    only_pct(&c.value)
        && c.lo.iter().all(only_pct)
        && c.hi.iter().all(only_pct)
        && c.nl
            .as_deref()
            .is_none_or(|n| only_pct(&n.a) && only_pct(&n.b))
        && c.hypot
            .as_deref()
            .is_none_or(|h| h.args.iter().all(pure_percentage))
}

/// The percentage coefficient of a percentage-only calculation (`50%` is `50.0`).
fn percentage_coef(c: &SCalc) -> Option<f64> {
    if !pure_percentage(c) {
        return None;
    }
    let at = |l: &Lin| -> Option<f64> { only_pct(l).then_some(l.pct) };
    let v = c.eval_with(&at)?;
    Some(if v.is_nan() { 0.0 } else { v })
}

/// The `hypot()` of numbers (CSS Values 4 §10.5): NaN propagates, and infinities dominate.
fn hypot_numbers(values: &[f64]) -> f64 {
    if values.iter().any(|v| v.is_nan()) {
        return f64::NAN;
    }
    values.iter().fold(0.0, |acc, &v| acc.hypot(v))
}

/// `hypot()` of plain length combinations that are all non-negative scalar multiples of one
/// non-negative linear combination; `None` when they are not collinear.
fn collinear_hypot(lins: &[Lin]) -> Option<Lin> {
    let mut base: Option<[f64; 13]> = None;
    for l in lins {
        let u = length_units(l);
        if u.iter().any(|&x| x != 0.0) {
            base = Some(u);
            break;
        }
    }
    let Some(mut v) = base else {
        return Some(Lin::default());
    };
    let neg = v.iter().any(|&x| x < 0.0);
    let pos = v.iter().any(|&x| x > 0.0);
    if neg && pos {
        return None;
    }
    if neg {
        for x in &mut v {
            *x = -*x;
        }
    }
    let idx = v.iter().position(|&x| x != 0.0)?;
    let mut factors = Vec::with_capacity(lins.len());
    for l in lins {
        let u = length_units(l);
        let s = u[idx] / v[idx];
        if !s.is_finite() {
            return None;
        }
        let mut scale = s.abs().max(1.0);
        for x in u.iter().chain(v.iter()) {
            scale = scale.max(x.abs());
        }
        if (0..13).any(|j| (u[j] - s * v[j]).abs() > 1e-9 * scale) {
            return None;
        }
        factors.push(s);
    }
    let mag = hypot_numbers(&factors);
    if !mag.is_finite() {
        return None;
    }
    Some(with_length_units(std::array::from_fn(|i| mag * v[i])))
}

fn number_arg(v: CalcValue) -> Option<f64> {
    match v {
        CalcValue::Number(n) => Some(n),
        CalcValue::Dim(_) => None,
    }
}

/// The exponential functions that take only numbers: `pow()`, `sqrt()`, `log()` and `exp()`.
fn exp_function(name: &str, args: Vec<CalcValue>) -> Option<CalcValue> {
    match name {
        "pow" => {
            let [a, b] = <[CalcValue; 2]>::try_from(args).ok()?;
            let (a, b) = (number_arg(a)?, number_arg(b)?);
            Some(CalcValue::Number(if a.is_nan() || b.is_nan() {
                f64::NAN
            } else {
                a.powf(b)
            }))
        }
        "sqrt" => {
            let [a] = <[CalcValue; 1]>::try_from(args).ok()?;
            Some(CalcValue::Number(number_arg(a)?.sqrt()))
        }
        "exp" => {
            let [a] = <[CalcValue; 1]>::try_from(args).ok()?;
            Some(CalcValue::Number(number_arg(a)?.exp()))
        }
        "log" => {
            let mut it = args.into_iter();
            let a = number_arg(it.next()?)?;
            let base = match it.next() {
                Some(v) => Some(number_arg(v)?),
                None => None,
            };
            if it.next().is_some() {
                return None;
            }
            let r = if a.is_nan() || base.is_some_and(f64::is_nan) {
                f64::NAN
            } else {
                match base {
                    None => a.ln(),
                    Some(b) => a.ln() / b.ln(),
                }
            };
            Some(CalcValue::Number(r))
        }
        _ => None,
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum ArgType {
    Number,
    Length,
    Percentage,
}

fn arg_type(v: &CalcValue) -> Option<ArgType> {
    match v {
        CalcValue::Number(_) => Some(ArgType::Number),
        CalcValue::Dim(c) => {
            if c.has_size() {
                return None;
            }
            if c.has_percent() {
                pure_percentage(c).then_some(ArgType::Percentage)
            } else {
                Some(ArgType::Length)
            }
        }
    }
}

/// `hypot(<calc-value>+)` (CSS Values 4 §10.5): all numbers, all lengths or all percentages.
fn hypot_function(args: Vec<CalcValue>) -> Option<CalcValue> {
    let ty = arg_type(args.first()?)?;
    if args.iter().any(|a| arg_type(a) != Some(ty)) {
        return None;
    }
    match ty {
        ArgType::Number => {
            let mut vals = Vec::with_capacity(args.len());
            for a in args {
                vals.push(number_arg(a)?);
            }
            Some(CalcValue::Number(hypot_numbers(&vals)))
        }
        ArgType::Percentage => {
            let mut vals = Vec::with_capacity(args.len());
            for a in args {
                let CalcValue::Dim(c) = a else {
                    return None;
                };
                vals.push(percentage_coef(&c)?);
            }
            let r = hypot_numbers(&vals);
            let pct_seen = sane(r.abs().max(f64::MIN_POSITIVE));
            Some(CalcValue::Dim(SCalc::plain(Lin {
                pct: sane(r),
                pct_seen,
                ..Lin::default()
            })))
        }
        ArgType::Length => {
            let mut scalcs = Vec::with_capacity(args.len());
            for a in args {
                let CalcValue::Dim(c) = a else {
                    return None;
                };
                scalcs.push(c);
            }
            if scalcs.iter().all(SCalc::is_plain) {
                let lins: Vec<Lin> = scalcs.iter().map(|c| c.value).collect();
                if let Some(l) = collinear_hypot(&lins) {
                    return Some(CalcValue::Dim(SCalc::plain(l)));
                }
            }
            Some(CalcValue::Dim(SCalc {
                hypot: Some(Box::new(SHypot {
                    k: 1.0,
                    args: scalcs,
                })),
                ..SCalc::plain(Lin::default())
            }))
        }
    }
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
                ..SCalc::plain(Lin::default())
            }))
        }
        _ => None,
    }
}

/// The `abs()` / `sign()` / `round()` / `mod()` / `rem()` calls over already parsed arguments.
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
                    // Known only for a single unit (every unit is a non-negative quantity).
                    let (_, v) = c.single_unit()?;
                    return Some(CalcValue::Number(if v == 0.0 { v } else { v.signum() }));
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
                    ..SCalc::plain(Lin::default())
                }))
            }
            CalcValue::Dim(_) => None,
        },
        "mod" | "rem" if args.len() == 2 && strategy.is_none() => {
            let b = args.pop()?;
            let a = args.pop()?;
            two_args(if name == "mod" { NlOp::Mod } else { NlOp::Rem }, a, b)
        }
        "round" => {
            let op = strategy.unwrap_or(NlOp::RoundNearest);
            match args.len() {
                // `round(A)`: the step defaults to 1, which only a number can have.
                1 => two_args(op, args.pop()?, CalcValue::Number(1.0)),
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
                (CalcValue::Dim(a), CalcValue::Dim(b)) => {
                    CalcValue::Dim(a.add(&if negate { b.neg() } else { b })?)
                }
                _ => return None,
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
                    if divide && b == 0.0 {
                        return None;
                    }
                    CalcValue::Number(if divide { a / b } else { a * b })
                }
                (CalcValue::Dim(a), CalcValue::Number(b)) => {
                    if divide {
                        if b == 0.0 {
                            return None;
                        }
                        CalcValue::Dim(a.scale(1.0 / b))
                    } else {
                        CalcValue::Dim(a.scale(b))
                    }
                }
                (CalcValue::Number(a), CalcValue::Dim(b)) if !divide => CalcValue::Dim(b.scale(a)),
                _ => return None,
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
            Token::Percentage(p) => Some(CalcValue::Dim(SCalc::plain(Lin {
                pct: sane(p),
                pct_seen: sane(p).abs().max(f64::MIN_POSITIVE),
                ..Lin::default()
            }))),
            Token::Dimension { value, unit, .. } => Some(CalcValue::Dim(SCalc::plain(unit_lin(
                sane(value),
                &unit.to_ascii_lowercase(),
            )?))),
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
                    "calc" if args.len() == 1 => args.pop(),
                    "min" => min_max(true, args),
                    "max" => min_max(false, args),
                    "clamp" => clamp_fn(args),
                    "round" | "mod" | "rem" | "abs" | "sign" => nl_function(&name, strategy, args),
                    "progress" => progress_fn(args),
                    "pow" | "sqrt" | "log" | "exp" => exp_function(&name, args),
                    "hypot" => hypot_function(args),
                    _ => None,
                }
            }
            _ => None,
        }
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

/// Parses `toks`, which must be exactly one `calc()` / `min()` / `max()` / `clamp()` call.
pub(crate) fn parse_math(toks: &[Token]) -> Option<CalcValue> {
    if !matches!(toks.first(), Some(Token::Function(_))) {
        return None;
    }
    let mut p = Parser {
        toks,
        pos: 0,
        terms: 0,
        allow_size: false,
    };
    // `unary` handles the function itself; the whole slice must be consumed.
    let v = p.unary(0)?;
    (p.pos == toks.len()).then_some(v)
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
    };
    let v = p.sum(0)?;
    if p.pos != toks.len() {
        return None;
    }
    match v {
        CalcValue::Dim(c) => Some(c),
        CalcValue::Number(_) => None,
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
    let hypot = match &c.hypot {
        Some(h) => {
            let mut args = Vec::with_capacity(h.args.len());
            for arg in &h.args {
                args.push(substitute_size(arg, basis)?);
            }
            Some(Box::new(SHypot { k: h.k, args }))
        }
        None => None,
    };
    Some(SCalc {
        value: sub(&c.value),
        lo: map_list(&c.lo),
        hi: map_list(&c.hi),
        nl,
        hypot,
    })
}
