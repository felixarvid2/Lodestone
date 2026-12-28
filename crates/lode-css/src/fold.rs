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

fn is_math(name: &str) -> bool {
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
}
