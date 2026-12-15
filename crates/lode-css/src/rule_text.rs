//! Source-preserving CSSOM rule boundaries. Use the tokenizer so braces
//! inside strings, comments, escaped identifiers and functions are inert.
use crate::{
    parser::{opens_block, skip_block},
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
