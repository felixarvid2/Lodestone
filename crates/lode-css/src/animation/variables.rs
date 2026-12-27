//! Interpolate the canonical token representation produced by the property registry.
//! Universal and unregistered values use discrete interpolation.
use crate::custom::CustomValue;
use crate::registered::{Registry, Syntax, Type};
use crate::tokenizer::{Token, tokenize};
use crate::values::{ColorValue, parse_single_color};
use crate::varmap::{VarMap, VarValue};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

pub(crate) type Samples = Vec<(Arc<str>, CustomValue)>;
pub(crate) type VariableTrack = super::Track<(Arc<str>, Kind), CustomValue>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Discrete,
    Typed,
    Integer,
}

pub(crate) fn kind(reg: &Registry, name: &str) -> Kind {
    match reg.get(name).map(|r| &r.syntax) {
        Some(Syntax::Alts(types))
            if types.iter().any(|(t, _)| matches!(t, Type::Integer))
                && !types.iter().any(|(t, _)| matches!(t, Type::Number)) =>
        {
            Kind::Integer
        }
        Some(Syntax::Alts(_)) => Kind::Typed,
        _ => Kind::Discrete,
    }
}
pub(crate) fn value(
    vars: &VarMap,
    reg: &Registry,
    hasher: &RandomState,
    name: &str,
) -> CustomValue {
    vars.get(hasher.hash_one(name), name)
        .or_else(|| reg.get(name).map(|r| &r.initial))
        .and_then(Clone::clone)
        .map_or(CustomValue::Initial, CustomValue::Tokens)
}

pub(crate) fn sample(kind: Kind, a: &CustomValue, b: &CustomValue, t: f32) -> CustomValue {
    if kind != Kind::Discrete
        && let (CustomValue::Tokens(a), CustomValue::Tokens(b)) = (a, b)
        && a.tokens.len() == b.tokens.len()
        && a.tokens.len() <= 256
        && let Some(tokens) = a
            .tokens
            .iter()
            .zip(b.tokens.iter())
            .map(|(x, y)| mix(kind, x, y, t))
            .collect::<Option<Vec<_>>>()
    {
        return CustomValue::Tokens(Arc::new(VarValue {
            tokens: tokens.into(),
            tainted: a.tainted || b.tainted,
        }));
    }
    if t < 0.5 { a.clone() } else { b.clone() }
}

fn mix(kind: Kind, a: &Token, b: &Token, t: f32) -> Option<Token> {
    let lerp = |x: f64, y: f64| {
        let v = x + (y - x) * f64::from(t);
        v.is_finite().then_some(v)
    };
    let out = match (a, b) {
        (Token::Number { value: x, .. }, Token::Number { value: y, .. }) => {
            let n = lerp(*x, *y)?;
            let value = if kind == Kind::Integer {
                (n + 0.5).floor()
            } else {
                n
            };
            Token::Number {
                value,
                is_int: value.fract() == 0.,
            }
        }
        (Token::Percentage(x), Token::Percentage(y)) => Token::Percentage(lerp(*x, *y)?),
        (
            Token::Dimension {
                value: x, unit: u, ..
            },
            Token::Dimension {
                value: y, unit: v, ..
            },
        ) if u == v => {
            let value = lerp(*x, *y)?;
            Token::Dimension {
                value,
                unit: u.clone(),
                is_int: value.fract() == 0.,
            }
        }
        _ if a == b => a.clone(),
        _ => {
            let ColorValue::Color(x) = parse_single_color(std::slice::from_ref(a))? else {
                return None;
            };
            let ColorValue::Color(y) = parse_single_color(std::slice::from_ref(b))? else {
                return None;
            };
            let c = crate::interpolate_color(x, y, t);
            tokenize(&format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a))
                .into_iter()
                .next()?
        }
    };
    Some(out)
}
