//! Source-preserving CSSOM rule boundaries. Use the tokenizer so braces
//! inside strings, comments, escaped identifiers and functions are inert.
use crate::{
    parser::{opens_block, parse_scope_prelude, skip_block},
    selector::Namespaces,
    tokenizer::{Token, tokenize_with_ends},
};
#[derive(Debug)]
pub struct RuleText {
    pub prelude: String,
    pub body: Option<String>,
    pub kind: String,
}

/// Split one rule list, returning None on an unterminated or oversize list.
pub fn split_rule_text(source: &str) -> Option<Vec<RuleText>> {
    if source.len() > 262144 {
        return None;
    }
    let mut ends = vec![0];
    let (t, chars) = tokenize_with_ends(source, |n| ends.push(n));
    let part = |i: usize, j: usize| {
        chars[ends[i]..ends[j]]
            .iter()
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let mut i = 0;
    let mut rules = Vec::new();
    while i < t.len() {
        if matches!(t[i], Token::Whitespace | Token::Semicolon) {
            i += 1;
            continue;
        }
        if rules.len() >= 1024 {
            return None;
        }
        let kind = if let Token::AtKeyword(name) = &t[i] {
            name.to_ascii_lowercase()
        } else {
            String::new()
        };
        let first = i;
        while i < t.len() && !matches!(t[i], Token::LBrace | Token::RBrace | Token::Semicolon) {
            if opens_block(&t[i]) {
                i = skip_block(&t, i).0
            } else {
                i += 1
            }
        }
        let prelude = part(first, i);
        let body = match t.get(i)? {
            Token::LBrace => {
                let (end, closed) = skip_block(&t, i);
                if !closed {
                    return None;
                }
                let body = part(i + 1, end - 1);
                i = end;
                Some(body)
            }
            Token::Semicolon if !kind.is_empty() => {
                i += 1;
                None
            }
            _ => return None,
        };
        rules.push(RuleText {
            prelude,
            body,
            kind,
        })
    }
    Some(rules)
}

/// Splits and validates an `@scope` prelude: `[(<scope-start>)] [to (<scope-end>)]`. Returns
/// the `<scope-start>` and `<scope-end>` text as written without the parentheses (`None` when
/// omitted), or `None` for a malformed prelude. `nested` is true when the rule is inside another
/// `@scope`, whose `<scope-start>` is relative to the enclosing scoping root.
pub fn scope_parts(prelude: &str, nested: bool) -> Option<(Option<String>, Option<String>)> {
    if prelude.len() > 262144 {
        return None;
    }
    let mut ends = vec![0];
    let (t, chars) = tokenize_with_ends(prelude, |n| ends.push(n));
    let mut first = 0;
    while first < t.len() && matches!(t[first], Token::Whitespace) {
        first += 1;
    }
    let mut last = t.len();
    while last > first && matches!(t[last - 1], Token::Whitespace) {
        last -= 1;
    }
    parse_scope_prelude(&t[first..last], nested, &Namespaces::default()).ok()?;
    if first == last {
        return Some((None, None));
    }
    let part = |i: usize, j: usize| {
        chars[ends[i]..ends[j]]
            .iter()
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let mut rest = first;
    let start = if t[rest] == Token::LParen {
        let (end, closed) = skip_block(&t, rest);
        if !closed {
            return None;
        }
        rest = end;
        while rest < last && matches!(t[rest], Token::Whitespace) {
            rest += 1;
        }
        Some(part(first + 1, end - 1))
    } else {
        None
    };
    let end = if rest < last {
        // `to (` is an identifier and a parenthesis, `to(` a function token.
        match &t[rest] {
            Token::Ident(to) if to.eq_ignore_ascii_case("to") => {
                rest += 1;
                while rest < last && matches!(t[rest], Token::Whitespace) {
                    rest += 1;
                }
            }
            Token::Function(to) if to.eq_ignore_ascii_case("to") => {}
            _ => return None,
        }
        let (end, closed) = skip_block(&t, rest);
        if !closed {
            return None;
        }
        Some(part(rest + 1, end - 1))
    } else {
        None
    };
    Some((start, end))
}

/// Separate margin boxes and ordinary declarations without treating an at
/// sign inside a string, comment or function as a margin rule.
pub fn page_parts(source: &str) -> (String, String) {
    let mut ends = vec![0];
    let (t, chars) = tokenize_with_ends(source, |n| ends.push(n));
    let (mut declarations, mut rules) = (String::new(), String::new());
    let mut i = 0;
    while i < t.len() {
        let start = i;
        let margin = matches!(t[i], Token::AtKeyword(_));
        while i < t.len() {
            let block = matches!(t[i], Token::LBrace);
            let end = matches!(t[i], Token::Semicolon);
            i = if opens_block(&t[i]) {
                skip_block(&t, i).0
            } else {
                i + 1
            };
            if block || end || matches!(t[start], Token::Whitespace) {
                break;
            }
        }
        let out = if margin {
            &mut rules
        } else {
            &mut declarations
        };
        out.extend(&chars[ends[start]..ends[i]]);
    }
    (declarations, rules)
}
