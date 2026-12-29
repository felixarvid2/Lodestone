//! Interpolate the canonical token representation produced by the property registry.
//! Universal and unregistered values use discrete interpolation.
use super::Composite;
use crate::custom::CustomValue;
use crate::registered::{Registry, Syntax, Type};
use crate::tokenizer::{Token, tokenize};
use crate::values::{ColorValue, Length, Lp, parse_lp, parse_single_color};
use crate::varmap::{VarMap, VarValue};
use crate::{Color, LengthPercentage, TransformFunction};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

pub(crate) type Samples = Vec<(Arc<str>, CustomValue)>;
pub(crate) type VariableTrack = super::Track<(Arc<str>, Kind), CustomValue>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    Discrete,
    Typed(Arc<Syntax>),
}

/// Most tokens of a computed value that typed interpolation looks at.
const MAX_INTERPOLATION_TOKENS: usize = 256;

pub(crate) fn kind(reg: &Registry, name: &str) -> Kind {
    match reg.get(name).map(|r| &r.syntax) {
        Some(syntax @ Syntax::Alts(_)) => Kind::Typed(Arc::new(syntax.clone())),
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

pub(crate) fn sample(kind: &Kind, a: &CustomValue, b: &CustomValue, t: f32) -> CustomValue {
    if let Some(v) = interpolate(kind, a, b, t) {
        return v;
    }
    if t < 0.5 { a.clone() } else { b.clone() }
}

/// Interpolates two computed values of the registered property `kind`; `None` when they are
/// discrete or their types or list lengths do not match.
pub(crate) fn interpolate(
    kind: &Kind,
    a: &CustomValue,
    b: &CustomValue,
    t: f32,
) -> Option<CustomValue> {
    let Kind::Typed(syntax) = kind else {
        return None;
    };
    let (CustomValue::Tokens(a), CustomValue::Tokens(b)) = (a, b) else {
        return None;
    };
    if a.tokens.len() > MAX_INTERPOLATION_TOKENS || b.tokens.len() > MAX_INTERPOLATION_TOKENS {
        return None;
    }
    let va = parse_value(syntax, &a.tokens)?;
    let vb = parse_value(syntax, &b.tokens)?;
    let out = interpolate_value(&va, &vb, t)?;
    Some(CustomValue::Tokens(Arc::new(VarValue {
        tokens: out.to_tokens().into(),
        tainted: a.tainted || b.tainted,
    })))
}

/// Combines `value` with `base` with the composite operation `op` (CSS Properties and Values
/// API 1 §2.4, Web Animations composite operation).
pub(crate) fn combine(
    kind: &Kind,
    op: Composite,
    base: &CustomValue,
    value: &CustomValue,
) -> Option<CustomValue> {
    let Kind::Typed(syntax) = kind else {
        return None;
    };
    let (CustomValue::Tokens(base), CustomValue::Tokens(value)) = (base, value) else {
        return None;
    };
    if base.tokens.len() > MAX_INTERPOLATION_TOKENS || value.tokens.len() > MAX_INTERPOLATION_TOKENS
    {
        return None;
    }
    let vb = parse_value(syntax, &base.tokens)?;
    let vv = parse_value(syntax, &value.tokens)?;
    let out = combine_value(op, &vb, &vv)?;
    Some(CustomValue::Tokens(Arc::new(VarValue {
        tokens: out.to_tokens().into(),
        tainted: base.tainted || value.tainted,
    })))
}

/// The neutral (zero) value of the registered property `kind` with the same list shape and
/// types as `like`; used for implicit keyframes of additive animations.
pub(crate) fn neutral(kind: &Kind, like: &CustomValue) -> Option<CustomValue> {
    let Kind::Typed(syntax) = kind else {
        return None;
    };
    let CustomValue::Tokens(like) = like else {
        return None;
    };
    if like.tokens.len() > MAX_INTERPOLATION_TOKENS {
        return None;
    }
    let v = parse_value(syntax, &like.tokens)?;
    let out = neutral_value(&v)?;
    Some(CustomValue::Tokens(Arc::new(VarValue {
        tokens: out.to_tokens().into(),
        tainted: like.tainted,
    })))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Sep {
    Space,
    Comma,
}

/// A parsed computed value of a registered property.
#[derive(Clone, Debug, PartialEq)]
enum Val {
    Length(f32),
    Percentage(f64),
    Number(f64),
    Integer(f64),
    Angle(f64),
    Time(f64),
    Resolution(f64),
    Lp(LengthPercentage),
    Color(Color),
    TransformFunction(TransformFunction),
    TransformList(Vec<TransformFunction>),
    Discrete(Vec<Token>),
    List { items: Vec<Val>, sep: Sep },
}

fn trim_ws(mut toks: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = toks {
        toks = rest;
    }
    while let [rest @ .., Token::Whitespace] = toks {
        toks = rest;
    }
    toks
}

fn stripped(toks: &[Token]) -> Vec<Token> {
    toks.iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect()
}

/// Splits a space-separated list while keeping whitespace inside functions.
fn split_space(toks: &[Token]) -> Option<Vec<&[Token]>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == Token::Whitespace {
            i += 1;
            continue;
        }
        let end = if matches!(
            toks[i],
            Token::Function(_) | Token::LParen | Token::LBracket | Token::LBrace
        ) {
            let (end, closed) = crate::parser::skip_block(toks, i);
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

fn parse_value(syntax: &Syntax, toks: &[Token]) -> Option<Val> {
    let Syntax::Alts(alts) = syntax else {
        return None;
    };
    for (ty, mult) in alts {
        if let Some(v) = parse_alt(ty, *mult, toks) {
            return Some(v);
        }
    }
    None
}

fn parse_alt(ty: &Type, mult: crate::registered::Mult, toks: &[Token]) -> Option<Val> {
    use crate::registered::Mult;
    let is_transform = matches!(ty, Type::TransformFunction | Type::TransformList);
    match mult {
        Mult::One => {
            let clean = stripped(toks);
            if is_transform {
                let functions = crate::registered::computed_transform_functions(&clean)?;
                if matches!(ty, Type::TransformFunction) {
                    let [f] = functions.as_slice() else {
                        return None;
                    };
                    Some(Val::TransformFunction(f.clone()))
                } else {
                    Some(Val::TransformList(functions))
                }
            } else {
                parse_one(ty, trim_ws(toks))
            }
        }
        Mult::Space => {
            let parts = split_space(toks)?;
            if parts.is_empty() {
                return None;
            }
            if is_transform {
                let functions = crate::registered::computed_transform_functions(&stripped(toks))?;
                let _ = parts;
                return Some(Val::TransformList(functions));
            }
            let items = parts
                .into_iter()
                .map(|p| parse_one(ty, p))
                .collect::<Option<Vec<_>>>()?;
            Some(Val::List {
                items,
                sep: Sep::Space,
            })
        }
        Mult::Comma => {
            let parts = crate::gradient::split_commas(toks);
            if parts.is_empty() {
                return None;
            }
            let mut items = Vec::with_capacity(parts.len());
            for part in parts {
                let part = trim_ws(part);
                if part.is_empty() {
                    return None;
                }
                if is_transform {
                    let functions = crate::registered::computed_transform_functions(part)?;
                    if matches!(ty, Type::TransformFunction) {
                        let [f] = functions.as_slice() else {
                            return None;
                        };
                        items.push(Val::TransformFunction(f.clone()));
                    } else {
                        items.push(Val::TransformList(functions));
                    }
                } else {
                    items.push(parse_one(ty, part)?);
                }
            }
            Some(Val::List {
                items,
                sep: Sep::Comma,
            })
        }
    }
}

fn parse_lp_computed(toks: &[Token]) -> Option<LengthPercentage> {
    match parse_lp(toks, true)? {
        Lp::Len(Length::Px(v)) => Some(LengthPercentage::Px(v)),
        Lp::Len(_) => None,
        Lp::Percent(p) => Some(LengthPercentage::Percent(p)),
        Lp::Calc(c) => {
            let zero = crate::values::Ctx::new(0.0, 0.0, crate::Viewport::default());
            Some(match crate::cascade::resolve_calc(&c, &zero) {
                crate::cascade::Resolved::Px(p) => LengthPercentage::Px(p),
                crate::cascade::Resolved::Percent(p) => LengthPercentage::Percent(p),
                crate::cascade::Resolved::Calc(c) => LengthPercentage::Calc(Arc::new(c)),
            })
        }
    }
}

fn parse_one(ty: &Type, original: &[Token]) -> Option<Val> {
    let toks = stripped(original);
    let tok = toks.as_slice();
    let out = match ty {
        Type::Length => match parse_lp_computed(tok)? {
            LengthPercentage::Px(v) => Val::Length(v),
            _ => return None,
        },
        Type::LengthPercentage => Val::Lp(parse_lp_computed(tok)?),
        Type::Percentage => match tok {
            [Token::Percentage(p)] if p.is_finite() => Val::Percentage(*p),
            _ => return None,
        },
        Type::Number => match tok {
            [Token::Number { value, .. }] if value.is_finite() => Val::Number(*value),
            _ => return None,
        },
        Type::Integer => match tok {
            [Token::Number { value, .. }] if value.is_finite() => Val::Integer(*value),
            _ => return None,
        },
        Type::Angle => match tok {
            [Token::Dimension { value, unit, .. }]
                if value.is_finite() && unit.eq_ignore_ascii_case("deg") =>
            {
                Val::Angle(*value)
            }
            _ => return None,
        },
        Type::Time => match tok {
            [Token::Dimension { value, unit, .. }]
                if value.is_finite() && unit.eq_ignore_ascii_case("s") =>
            {
                Val::Time(*value)
            }
            _ => return None,
        },
        Type::Resolution => match tok {
            [Token::Dimension { value, unit, .. }]
                if value.is_finite() && unit.eq_ignore_ascii_case("dppx") =>
            {
                Val::Resolution(*value)
            }
            _ => return None,
        },
        Type::Color => match parse_single_color(tok)? {
            ColorValue::Color(c) => Val::Color(c),
            ColorValue::CurrentColor | ColorValue::Deferred(_) => Val::Discrete(original.to_vec()),
        },
        Type::TransformFunction | Type::TransformList => {
            return parse_alt(ty, crate::registered::Mult::One, original);
        }
        Type::String => match tok {
            [Token::String(_)] => Val::Discrete(original.to_vec()),
            _ => return None,
        },
        Type::CustomIdent => match tok {
            [Token::Ident(i)] if !is_css_wide(i) => Val::Discrete(original.to_vec()),
            _ => return None,
        },
        Type::Keyword(kw) => match tok {
            [Token::Ident(i)] if i.eq_ignore_ascii_case(kw) => Val::Discrete(original.to_vec()),
            _ => return None,
        },
        Type::Url => {
            if crate::registered::url_value(tok).is_some() {
                Val::Discrete(original.to_vec())
            } else {
                return None;
            }
        }
        Type::Image => {
            let ok = crate::registered::url_value(tok).is_some()
                || match tok.first() {
                    Some(Token::Function(name)) => {
                        crate::gradient::is_gradient_function(name)
                            || crate::image_set::is_image_set_function(name)
                    }
                    _ => false,
                };
            if ok {
                Val::Discrete(original.to_vec())
            } else {
                return None;
            }
        }
    };
    Some(out)
}

fn is_css_wide(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
    )
}

fn px_token(v: f32) -> Token {
    Token::Dimension {
        value: f64::from(v),
        is_int: false,
        unit: "px".into(),
    }
}

fn dim_token(v: f64, unit: &str) -> Token {
    Token::Dimension {
        value: v,
        is_int: false,
        unit: unit.into(),
    }
}

fn lp_tokens(v: &LengthPercentage) -> Vec<Token> {
    match v {
        LengthPercentage::Px(p) => vec![px_token(*p)],
        LengthPercentage::Percent(p) => vec![Token::Percentage(f64::from(*p))],
        LengthPercentage::Calc(c) => crate::registered::calc_lp_tokens(c),
    }
}

impl Val {
    fn to_tokens(&self) -> Vec<Token> {
        match self {
            Val::Length(v) => vec![px_token(*v)],
            Val::Percentage(p) => vec![Token::Percentage(*p)],
            Val::Number(n) => vec![Token::Number {
                value: *n,
                is_int: n.fract() == 0.0,
            }],
            Val::Integer(n) => vec![Token::Number {
                value: *n,
                is_int: true,
            }],
            Val::Angle(v) => vec![dim_token(*v, "deg")],
            Val::Time(v) => vec![dim_token(*v, "s")],
            Val::Resolution(v) => vec![dim_token(*v, "dppx")],
            Val::Lp(v) => lp_tokens(v),
            Val::Color(c) => tokenize(&crate::computed_value::color(*c)),
            Val::TransformFunction(f) => tokenize(&crate::computed_value::transform_functions(
                std::slice::from_ref(f),
            )),
            Val::TransformList(fs) if fs.is_empty() => vec![Token::Ident("none".into())],
            Val::TransformList(fs) => tokenize(&crate::computed_value::transform_functions(fs)),
            Val::Discrete(t) => t.clone(),
            Val::List { items, sep } => {
                let mut out = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        match sep {
                            Sep::Space => out.push(Token::Whitespace),
                            Sep::Comma => {
                                out.push(Token::Comma);
                                out.push(Token::Whitespace);
                            }
                        }
                    }
                    out.extend(item.to_tokens());
                }
                out
            }
        }
    }
}

fn lerp(a: f64, b: f64, p: f32) -> Option<f64> {
    let v = a + (b - a) * f64::from(p);
    v.is_finite().then_some(v)
}

fn interpolate_value(a: &Val, b: &Val, p: f32) -> Option<Val> {
    use Val as V;
    Some(match (a, b) {
        (V::Length(x), V::Length(y)) => V::Length(lerp(f64::from(*x), f64::from(*y), p)? as f32),
        (V::Percentage(x), V::Percentage(y)) => V::Percentage(lerp(*x, *y, p)?),
        (V::Number(x), V::Number(y)) => V::Number(lerp(*x, *y, p)?),
        (V::Integer(x), V::Integer(y)) => {
            let n = (x + (y - x) * f64::from(p) + 0.5).floor();
            if !n.is_finite() {
                return None;
            }
            V::Integer(n)
        }
        (V::Angle(x), V::Angle(y)) => V::Angle(lerp(*x, *y, p)?),
        (V::Time(x), V::Time(y)) => V::Time(lerp(*x, *y, p)?),
        (V::Resolution(x), V::Resolution(y)) => V::Resolution(lerp(*x, *y, p)?),
        (V::Lp(x), V::Lp(y)) => match crate::transition::interpolate(
            &crate::AnimValue::Lp(x.clone()),
            &crate::AnimValue::Lp(y.clone()),
            p,
        )? {
            crate::AnimValue::Lp(v) => V::Lp(v),
            _ => return None,
        },
        (V::Color(x), V::Color(y)) => V::Color(crate::transition::interpolate_color(*x, *y, p)),
        (V::TransformFunction(x), V::TransformFunction(y)) => {
            let out = interpolate_transforms(std::slice::from_ref(x), std::slice::from_ref(y), p)?;
            let [f] = out.as_slice() else {
                return Some(V::TransformList(out));
            };
            V::TransformFunction(f.clone())
        }
        (V::TransformList(x), V::TransformList(y)) => {
            V::TransformList(interpolate_transforms(x, y, p)?)
        }
        (V::Discrete(x), V::Discrete(y)) if x == y => V::Discrete(x.clone()),
        (V::List { items: x, sep: sx }, V::List { items: y, sep: sy })
            if sx == sy && x.len() == y.len() =>
        {
            V::List {
                items: x
                    .iter()
                    .zip(y)
                    .map(|(a, b)| interpolate_value(a, b, p))
                    .collect::<Option<Vec<_>>>()?,
                sep: *sx,
            }
        }
        _ => return None,
    })
}

fn interpolate_transforms(
    a: &[TransformFunction],
    b: &[TransformFunction],
    p: f32,
) -> Option<Vec<TransformFunction>> {
    match crate::transition::interpolate(
        &crate::AnimValue::Transform(a.to_vec()),
        &crate::AnimValue::Transform(b.to_vec()),
        p,
    )? {
        crate::AnimValue::Transform(v) => Some(v),
        _ => None,
    }
}

fn combine_value(op: Composite, base: &Val, value: &Val) -> Option<Val> {
    use Val as V;
    let _ = op;
    Some(match (base, value) {
        (V::Length(x), V::Length(y)) => {
            let v = f64::from(*x) + f64::from(*y);
            v.is_finite().then_some(V::Length(v as f32))?
        }
        (V::Percentage(x), V::Percentage(y)) => {
            let v = x + y;
            v.is_finite().then_some(V::Percentage(v))?
        }
        (V::Number(x), V::Number(y)) => {
            let v = x + y;
            v.is_finite().then_some(V::Number(v))?
        }
        (V::Integer(x), V::Integer(y)) => {
            let v = x + y;
            v.is_finite().then_some(V::Integer(v))?
        }
        (V::Angle(x), V::Angle(y)) => {
            let v = x + y;
            v.is_finite().then_some(V::Angle(v))?
        }
        (V::Time(x), V::Time(y)) => {
            let v = x + y;
            v.is_finite().then_some(V::Time(v))?
        }
        (V::Resolution(x), V::Resolution(y)) => {
            let v = x + y;
            v.is_finite().then_some(V::Resolution(v))?
        }
        (V::Lp(x), V::Lp(y)) => V::Lp(crate::transition::composition::sum_lp(x, y)?),
        (V::Color(x), V::Color(y)) => V::Color(Color {
            r: x.r.saturating_add(y.r),
            g: x.g.saturating_add(y.g),
            b: x.b.saturating_add(y.b),
            a: x.a.saturating_add(y.a),
        }),
        (V::TransformFunction(x), V::TransformFunction(y)) => V::TransformFunction(
            crate::transition::composition::combine_transform_function(op, x, y)?,
        ),
        (V::TransformList(x), V::TransformList(y)) => V::TransformList(
            crate::transition::composition::combine_transform_lists(op, x, y)?,
        ),
        (V::List { items: x, sep: sx }, V::List { items: y, sep: sy })
            if sx == sy && x.len() == y.len() =>
        {
            V::List {
                items: x
                    .iter()
                    .zip(y)
                    .map(|(a, b)| combine_value(op, a, b))
                    .collect::<Option<Vec<_>>>()?,
                sep: *sx,
            }
        }
        _ => return None,
    })
}

fn neutral_value(v: &Val) -> Option<Val> {
    use Val as V;
    Some(match v {
        V::Length(_) => V::Length(0.0),
        V::Percentage(_) => V::Percentage(0.0),
        V::Number(_) => V::Number(0.0),
        V::Integer(_) => V::Integer(0.0),
        V::Angle(_) => V::Angle(0.0),
        V::Time(_) => V::Time(0.0),
        V::Resolution(_) => V::Resolution(0.0),
        V::Lp(lp) => V::Lp(match lp {
            LengthPercentage::Percent(_) => LengthPercentage::Percent(0.0),
            LengthPercentage::Calc(_) => LengthPercentage::calc(crate::Calc::default()),
            _ => LengthPercentage::Px(0.0),
        }),
        V::Color(_) => V::Color(Color {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        }),
        V::TransformFunction(f) => {
            V::TransformFunction(crate::transition::composition::identity_transform_like(f))
        }
        V::TransformList(fs) => V::TransformList(
            fs.iter()
                .map(crate::transition::composition::identity_transform_like)
                .collect(),
        ),
        V::List { items, sep } => V::List {
            items: items
                .iter()
                .map(neutral_value)
                .collect::<Option<Vec<_>>>()?,
            sep: *sep,
        },
        V::Discrete(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registered::parse_syntax;

    fn cv(syntax: &Syntax, text: &str) -> CustomValue {
        let raw: Vec<Token> = tokenize(text)
            .into_iter()
            .filter(|t| *t != Token::Whitespace)
            .collect();
        let out = crate::registered::compute(syntax, &raw, None).unwrap();
        CustomValue::Tokens(Arc::new(VarValue {
            tokens: out.into(),
            tainted: false,
        }))
    }

    fn text(v: &CustomValue) -> String {
        let CustomValue::Tokens(v) = v else {
            panic!("not tokens: {v:?}")
        };
        crate::computed_value::tokens_text(&v.tokens)
    }

    fn interp(syntax: &str, a: &str, b: &str, p: f32) -> Option<String> {
        let s = parse_syntax(syntax).unwrap();
        let k = Kind::Typed(Arc::new(s.clone()));
        interpolate(&k, &cv(&s, a), &cv(&s, b), p).map(|v| text(&v))
    }

    fn combined(syntax: &str, op: Composite, base: &str, value: &str) -> Option<String> {
        let s = parse_syntax(syntax).unwrap();
        let k = Kind::Typed(Arc::new(s.clone()));
        combine(&k, op, &cv(&s, base), &cv(&s, value)).map(|v| text(&v))
    }

    #[test]
    fn lists_interpolate_item_by_item_when_the_lengths_match() {
        assert_eq!(
            interp("<angle>#", "100deg, 150deg", "200deg, 250deg", 0.5).as_deref(),
            Some("150deg, 200deg")
        );
        assert_eq!(
            interp("<length>+", "100px 150px", "200px 250px", 0.5).as_deref(),
            Some("150px 200px")
        );
        assert_eq!(
            interp("<resolution>+", "100dppx 150dppx", "200dppx 250dppx", 0.5).as_deref(),
            Some("150dppx 200dppx")
        );
        assert_eq!(
            interp("<length-percentage>#", "100px, 150%", "200%, 250px", 0.5).as_deref(),
            Some("calc(100% + 50px), calc(75% + 125px)")
        );
        // Different list lengths are discrete.
        assert_eq!(interp("<angle>#", "10deg, 20deg", "30deg", 0.5), None);
        assert_eq!(interp("<angle>#", "10deg, 20deg", "30deg", 0.25), None);
    }

    #[test]
    fn colours_interpolate_and_compose_in_canonical_rgb_form() {
        assert_eq!(
            interp(
                "<color>#",
                "rgb(100, 100, 100), rgb(150, 150, 150)",
                "rgb(200, 200, 200), rgb(250, 250, 250)",
                0.5
            )
            .as_deref(),
            Some("rgb(150, 150, 150), rgb(200, 200, 200)")
        );
        assert_eq!(
            combined(
                "<color>#",
                Composite::Add,
                "rgb(100, 100, 100), rgb(150, 150, 150)",
                "rgb(50, 50, 50), rgb(100, 100, 100)"
            )
            .as_deref(),
            Some("rgb(150, 150, 150), rgb(250, 250, 250)")
        );
    }

    #[test]
    fn additive_and_accumulative_composition_follow_the_type() {
        assert_eq!(
            combined(
                "<angle>#",
                Composite::Add,
                "50deg, 100deg",
                "150deg, 200deg"
            )
            .as_deref(),
            Some("200deg, 300deg")
        );
        assert_eq!(
            combined(
                "<length-percentage>#",
                Composite::Add,
                "50px, 100%",
                "150%, 200px"
            )
            .as_deref(),
            Some("calc(150% + 50px), calc(100% + 200px)")
        );
        // A result of a different list length cannot combine; the caller falls back to replace.
        assert_eq!(
            combined("<angle>#", Composite::Add, "10deg, 20deg", "30deg"),
            None
        );
        // Images, URLs and custom identifiers are discrete even when the token shapes match.
        for syntax in ["<url>", "<image>", "<custom-ident>+"] {
            let s = parse_syntax(syntax).unwrap();
            let k = Kind::Typed(Arc::new(s.clone()));
            let (a, b) = match syntax {
                "<url>" => (
                    cv(&s, r#"url("https://a.test/from")"#),
                    cv(&s, r#"url("https://a.test/to")"#),
                ),
                "<image>" => (
                    cv(&s, "linear-gradient(red, blue)"),
                    cv(&s, "linear-gradient(blue, red)"),
                ),
                _ => (cv(&s, "from1 from2"), cv(&s, "to1 to2")),
            };
            assert_eq!(interpolate(&k, &a, &b, 0.5), None, "{syntax}");
        }
    }

    #[test]
    fn transform_lists_interpolate_and_compose() {
        assert_eq!(
            interp(
                "<transform-list>",
                "translateX(100px) scale(2)",
                "translateX(200px) scale(4)",
                0.5
            )
            .as_deref(),
            Some("translate(150px, 0px) scale(3, 3)")
        );
        assert_eq!(
            combined(
                "<transform-list>",
                Composite::Add,
                "translateX(100px) scale(2)",
                "translateX(200px) scale(3)"
            )
            .as_deref(),
            Some("translate(100px, 0px) scale(2, 2) translate(200px, 0px) scale(3, 3)")
        );
        assert_eq!(
            combined(
                "<transform-function>",
                Composite::Add,
                "translateX(100px)",
                "translateX(200px)"
            )
            .as_deref(),
            Some("translate(300px, 0px)")
        );
        assert_eq!(
            combined(
                "<transform-function>",
                Composite::Accumulate,
                "translateX(100px)",
                "translateX(100px)"
            )
            .as_deref(),
            Some("translate(200px, 0px)")
        );
    }

    #[test]
    fn transform_function_and_list_do_not_interpolate_across() {
        assert_eq!(
            interp(
                "<transform-function> | <transform-list>",
                "translateX(100px)",
                "translateX(200px) rotate(45deg)",
                0.5
            ),
            None
        );
        assert_eq!(
            interp(
                "<transform-function> | <transform-list>",
                "translateX(100px)",
                "translateX(200px) rotate(45deg)",
                0.25
            ),
            None
        );
    }

    #[test]
    fn neutral_values_keep_the_list_shape() {
        let s = parse_syntax("<transform-list>").unwrap();
        let k = Kind::Typed(Arc::new(s.clone()));
        let like = cv(&s, "translateX(100px) scale(2)");
        let n = neutral(&k, &like).unwrap();
        assert_eq!(text(&n), "translate(0px, 0px) scale(1, 1)");
        let s = parse_syntax("<angle>#").unwrap();
        let k = Kind::Typed(Arc::new(s.clone()));
        let n = neutral(&k, &cv(&s, "10deg, 20deg")).unwrap();
        assert_eq!(text(&n), "0deg, 0deg");
    }

    #[test]
    fn interpolation_is_bounded_and_robust_on_hostile_tokens() {
        let syntaxes = [
            "<length>",
            "<length>#",
            "<angle>+",
            "<color>",
            "<transform-list>",
            "<url>",
            "<image>",
            "<number>+ | <transform-list>",
        ];
        let hostile = [
            "",
            "(",
            ")",
            "calc(",
            "calc(1px",
            "url(",
            "rgb(",
            "translateX(",
            "1px,",
            ",1px",
            "1px 1px 1px",
        ];
        for syntax in syntaxes {
            let s = parse_syntax(syntax).unwrap();
            let k = Kind::Typed(Arc::new(s.clone()));
            for a in hostile {
                let a = CustomValue::Tokens(Arc::new(VarValue {
                    tokens: tokenize(a).into(),
                    tainted: false,
                }));
                for b in hostile {
                    let b = CustomValue::Tokens(Arc::new(VarValue {
                        tokens: tokenize(b).into(),
                        tainted: false,
                    }));
                    let _ = interpolate(&k, &a, &b, 0.5);
                    let _ = combine(&k, Composite::Add, &a, &b);
                    let _ = combine(&k, Composite::Accumulate, &a, &b);
                    let _ = neutral(&k, &a);
                }
            }
        }
        // More than 256 tokens does not interpolate.
        let s = parse_syntax("<number>+").unwrap();
        let k = Kind::Typed(Arc::new(s.clone()));
        let long = (0..300).map(|_| "1").collect::<Vec<_>>().join(" ");
        let a = CustomValue::Tokens(Arc::new(VarValue {
            tokens: tokenize(&long).into(),
            tainted: false,
        }));
        assert_eq!(interpolate(&k, &a, &a, 0.5), None);
        let _ = crate::registered::compute;
    }
}
