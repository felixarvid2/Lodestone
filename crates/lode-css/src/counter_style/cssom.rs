//! The specified descriptors exposed by CSSCounterStyleRule. A syntactically
//! valid rule may have an incomplete set of descriptors: a script can add
//! the missing symbols later. Only the cascade installs a usable system.
use super::{
    PROTECTED, System, Token, counter_style_name, find_semicolon, int, parse_additive,
    parse_negative, parse_pad, parse_range, parse_symbols, parse_system, speak_as_valid, symbol,
};
use crate::{
    MAX_RULE_LIST_BYTES,
    computed_value::{ident, string},
    tokenizer::tokenize,
};

const DESCRIPTORS: [&str; 10] = [
    "system",
    "symbols",
    "additive-symbols",
    "negative",
    "prefix",
    "suffix",
    "pad",
    "range",
    "fallback",
    "speak-as",
];

/// Canonical spelling and CSSOM getters for one counter style.
#[derive(Debug)]
pub struct CounterRuleText {
    pub name: String,
    pub head: String,
    pub body: String,
    /// Values in CSSOM order: system, symbols, additiveSymbols, negative,
    /// prefix, suffix, pad, range, fallback, speakAs. Missing values are empty.
    pub descriptors: [String; 10],
}

fn symbol_text(t: &Token) -> Option<String> {
    let s = symbol(t)?;
    Some(if matches!(t, Token::String(_)) {
        string(&s)
    } else {
        ident(&s)
    })
}

fn assemble_symbols(v: &[Token]) -> Option<String> {
    Some(
        v.iter()
            .map(symbol_text)
            .collect::<Option<Vec<_>>>()?
            .join(" "),
    )
}

fn weighted(a: &Token, b: &Token) -> Option<String> {
    let (n, s) = if let Some(n) = int(a) {
        (n, b)
    } else {
        (int(b)?, a)
    };
    Some(format!("{n} {}", symbol_text(s)?))
}

fn name(tokens: &[Token]) -> Option<String> {
    let [t] = tokens else {
        return None;
    };
    let n = counter_style_name(t)?;
    (!PROTECTED.contains(&n.to_ascii_lowercase().as_str())).then(|| n.to_string())
}

fn descriptor(key: &str, v: &[Token]) -> Option<String> {
    match (key, v) {
        ("system", _) => match parse_system(v)? {
            System::Fixed(n) => Some(format!("fixed {n}")),
            System::Extends(n) => Some(format!("extends {}", ident(&n))),
            System::Numeric => Some("numeric".into()),
            System::Cyclic => Some("cyclic".into()),
            System::Alphabetic => Some("alphabetic".into()),
            System::Symbolic => Some("symbolic".into()),
            System::Additive => Some("additive".into()),
            // Built-in algorithms only; never parsed from a descriptor.
            System::ChineseSimpInformal
            | System::ChineseSimpFormal
            | System::ChineseTradInformal
            | System::ChineseTradFormal
            | System::EthiopicNumeric
            | System::NkoOrdinal => None,
        },
        ("symbols", _) => {
            parse_symbols(v)?;
            assemble_symbols(v)
        }
        ("additive-symbols", _) => {
            parse_additive(v)?;
            let pairs = v
                .split(|t| *t == Token::Comma)
                .map(|p| match p {
                    [a, b] => weighted(a, b),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(pairs.join(", "))
        }
        ("negative", _) => {
            parse_negative(v)?;
            assemble_symbols(v)
        }
        ("prefix" | "suffix", [t]) => symbol_text(t),
        ("pad", [a, b]) => {
            parse_pad(v)?;
            weighted(a, b)
        }
        ("range", _) => {
            let Some(ranges) = parse_range(v)? else {
                return Some("auto".into());
            };
            let bound = |n: i64| match n {
                i64::MIN | i64::MAX => "infinite".into(),
                _ => n.to_string(),
            };
            Some(
                ranges
                    .into_iter()
                    .map(|(a, b)| format!("{} {}", bound(a), bound(b)))
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }
        ("fallback", [t]) => Some(ident(&counter_style_name(t)?)),
        ("speak-as", [t]) if speak_as_valid(v) => {
            let s = counter_style_name(t)?;
            let lower = s.to_ascii_lowercase();
            Some(
                if matches!(
                    lower.as_str(),
                    "auto" | "bullets" | "numbers" | "words" | "spell-out"
                ) {
                    lower
                } else {
                    ident(&s)
                },
            )
        }
        _ => None,
    }
}

fn compact(source: &str) -> Vec<Token> {
    tokenize(source)
        .into_iter()
        .filter(|t| *t != Token::Whitespace)
        .collect()
}

impl CounterRuleText {
    /// Parse a rule and optionally replace one descriptor. The CSSOM
    /// system setter may change parameters but not the algorithm. Return
    /// None for invalid changes so the caller can retain the original rule.
    pub fn parse(head: &str, body: &str, edit: Option<(&str, &str)>) -> Option<Self> {
        if head.len().saturating_add(body.len()) > MAX_RULE_LIST_BYTES {
            return None;
        }
        let head = compact(head);
        let [Token::AtKeyword(at), prelude @ ..] = head.as_slice() else {
            return None;
        };
        if !at.eq_ignore_ascii_case("counter-style") {
            return None;
        }
        let mut rule_name = name(prelude)?;
        let mut values: [String; 10] = Default::default();
        let body = compact(body);
        let mut i = 0;
        while i < body.len() {
            let end = find_semicolon(&body, i);
            if let [Token::Ident(key), Token::Colon, v @ ..] = &body[i..end]
                && let Some(n) = DESCRIPTORS.iter().position(|d| d.eq_ignore_ascii_case(key))
                && let Some(value) = descriptor(DESCRIPTORS[n], v)
            {
                values[n] = value;
            }
            i = end + 1;
        }
        if let Some((key, source)) = edit {
            if source.len() > MAX_RULE_LIST_BYTES {
                return None;
            }
            let v = compact(source);
            if key == "name" {
                rule_name = name(&v)?;
            } else {
                let n = DESCRIPTORS.iter().position(|d| *d == key)?;
                let system = parse_system(&compact(&values[0])).unwrap_or(System::Symbolic);
                match key {
                    "system"
                        if std::mem::discriminant(&system)
                            != std::mem::discriminant(&parse_system(&v)?) =>
                    {
                        return None;
                    }
                    "symbols" | "additive-symbols" if matches!(system, System::Extends(_)) => {
                        return None;
                    }
                    "symbols"
                        if matches!(system, System::Numeric | System::Alphabetic)
                            && v.len() < 2 =>
                    {
                        return None;
                    }
                    _ => {}
                }
                values[n] = descriptor(key, &v)?;
            }
        }
        let mut body = String::new();
        for (key, value) in DESCRIPTORS.iter().zip(values.iter()) {
            if value.is_empty() {
                continue;
            }
            if !body.is_empty() {
                body.push(' ');
            }
            body.push_str(key);
            body.push_str(": ");
            body.push_str(value);
            body.push(';');
        }
        let head = format!("@counter-style {}", ident(&rule_name));
        Some(Self {
            name: rule_name,
            head,
            body,
            descriptors: values,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counter_text_keeps_specified_descriptors() {
        let head = "@counter-style Foo";
        let src =
            "symbols:'X' Y; system:fixed; suffix:'A; B'; pad:'x' 4; range:infinite 5, 6 infinite";
        let rule = CounterRuleText::parse(head, src, None).unwrap();
        assert_eq!(
            rule.body,
            r#"system: fixed 1; symbols: "X" Y; suffix: "A; B"; pad: 4 "x"; range: infinite 5, 6 infinite;"#
        );
        for (k, v) in [
            ("system", "cyclic"),
            ("name", "none"),
            ("name", "decimal"),
            ("range", "10 1"),
            ("pad", "65 A"),
            ("symbols", "A; suffix:'B'"),
        ] {
            assert!(CounterRuleText::parse(head, src, Some((k, v))).is_none());
        }
        assert_eq!(
            CounterRuleText::parse(head, src, Some(("system", "fixed 2")))
                .unwrap()
                .descriptors[0],
            "fixed 2"
        );
    }
}
