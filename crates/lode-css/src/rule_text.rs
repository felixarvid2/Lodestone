//! Source-preserving CSSOM rule boundaries. Use the tokenizer so braces
//! inside strings, comments, escaped identifiers and functions are inert.
use crate::{
    parser::{find_semicolon, opens_block, parse_scope_prelude, skip_block},
    selector::Namespaces,
    tokenizer::{Token, tokenize_with_ends},
};
#[derive(Debug)]
pub struct RuleText {
    pub prelude: String,
    pub body: Option<String>,
    pub kind: String,
}

impl RuleText {
    /// Container conditions exposed by CSSOM. Split only at top-level
    /// commas. A bare name is valid for CSSOM even though it has no size
    /// condition to evaluate. This does not change cascade matching.
    pub fn container_conditions(&self) -> Option<Vec<(String, String)>> {
        use crate::media::{
            MAX_CONTAINER_NAME_BYTES, MAX_PRELUDE_TOKENS, MAX_QUERIES_PER_LIST,
            is_reserved_container_name, parse_container_prelude,
        };
        if self.kind != "container" || self.prelude.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        let tokens = crate::tokenizer::tokenize(&self.prelude);
        if tokens.len() > MAX_PRELUDE_TOKENS + 1 {
            return None;
        }
        let text = crate::cssom_prelude(&self.prelude)?;
        let source = text.strip_prefix("@container ")?;
        let parts = crate::InlineStyle::value_parts(source, false, MAX_QUERIES_PER_LIST)?;
        let mut result = Vec::with_capacity(parts.len());
        for part in parts {
            let tokens = crate::tokenizer::tokenize(&part);
            let name = match tokens.as_slice() {
                [Token::Ident(name)]
                    if !is_reserved_container_name(name)
                        && name.len() <= MAX_CONTAINER_NAME_BYTES =>
                {
                    crate::computed_value::ident(name)
                }
                _ => parse_container_prelude(&tokens)
                    .ok()?
                    .name
                    .as_deref()
                    .map(crate::computed_value::ident)
                    .unwrap_or_default(),
            };
            let query = part.strip_prefix(&name)?.trim_start().to_owned();
            result.push((name, query));
        }
        Some(result)
    }
}

/// Longest text of a rule list that is split, in bytes.
pub const MAX_RULE_LIST_BYTES: usize = 2 * 1024 * 1024;
/// Most rules in one list.
pub const MAX_RULES_PER_LIST: usize = 1 << 15;

/// The rules of the list `source`, and whether nothing in it was left out: text after the last
/// rule that does not make one. `None` for too long a text or too many rules.
pub fn split_rule_text(source: &str) -> Option<(Vec<RuleText>, bool)> {
    if source.len() > MAX_RULE_LIST_BYTES {
        return None;
    }
    let mut ends = vec![0];
    let (t, chars) = tokenize_with_ends(source, |n| ends.push(n));
    let part = |i: usize, j: usize| {
        let mut slice = &chars[ends[i]..ends[j]];
        while slice.first().is_some_and(|c| c.is_whitespace()) {
            slice = &slice[1..];
        }
        while slice.last().is_some_and(|c| c.is_whitespace()) {
            slice = &slice[..slice.len() - 1];
        }
        slice.iter().collect::<String>()
    };
    let mut i = 0;
    let mut rules = Vec::new();
    while i < t.len() {
        if matches!(t[i], Token::Whitespace | Token::Cdo | Token::Cdc) {
            i += 1;
            continue;
        }
        if rules.len() >= MAX_RULES_PER_LIST {
            return None;
        }
        let kind = if let Token::AtKeyword(name) = &t[i] {
            name.to_ascii_lowercase()
        } else {
            String::new()
        };
        let first = i;
        // A `}` or, in a style rule, a `;` is part of what comes before the block, which makes
        // the rule invalid.
        while i < t.len()
            && !matches!(t[i], Token::LBrace)
            && (kind.is_empty() || !matches!(t[i], Token::Semicolon))
        {
            if opens_block(&t[i]) {
                i = skip_block(&t, i).0
            } else {
                i += 1
            }
        }
        let prelude = part(first, i);
        let body = match t.get(i) {
            Some(Token::LBrace) => {
                let (end, closed) = skip_block(&t, i);
                let mut body = part(i + 1, end - usize::from(closed));
                if !closed && !close(&mut body, &t[i + 1..]) {
                    return Some((rules, false));
                }
                i = end;
                Some(body)
            }
            None if kind.is_empty() || !is_ended(&prelude) => return Some((rules, false)),
            _ => {
                i += 1;
                None
            }
        };
        rules.push(RuleText {
            prelude,
            body,
            kind,
        })
    }
    Some((rules, true))
}

/// Closes what the end of the text left open in `body`, whose tokens are `t`, as it does in a
/// style sheet: a rule must not take in the text that comes after it. `false` when something
/// else than a block is open (a string or a comment).
fn close(body: &mut String, t: &[Token]) -> bool {
    let mut open = Vec::new();
    for token in t {
        let closer = match token {
            Token::LBrace => '}',
            Token::LParen | Token::Function(_) => ')',
            Token::LBracket => ']',
            Token::RBrace | Token::RParen | Token::RBracket => {
                let c = match token {
                    Token::RBrace => '}',
                    Token::RParen => ')',
                    _ => ']',
                };
                if open.last() == Some(&c) {
                    open.pop();
                }
                continue;
            }
            _ => continue,
        };
        open.push(closer);
    }
    body.extend(open.iter().rev());
    let (t, _) = tokenize_with_ends(&format!("{{{body}}}"), |_| {});
    skip_block(&t, 0) == (t.len(), true)
}

/// Whether a `;` after the rule `prelude` ends it: no string or block is open.
pub(crate) fn is_ended(prelude: &str) -> bool {
    let (t, _) = tokenize_with_ends(&format!("{prelude};"), |_| {});
    let mut i = 0;
    while i < t.len() && !matches!(t[i], Token::Semicolon) {
        i = if opens_block(&t[i]) {
            skip_block(&t, i).0
        } else {
            i + 1
        };
    }
    i + 1 == t.len()
}

/// One item of a nested style rule's block (CSS Nesting 1 §5): a run of declarations (the
/// nested declarations rule's contents) or a nested rule.
#[derive(Debug)]
pub enum NestedPart {
    Declarations(String),
    Rule(RuleText),
}

/// Splits the body of a style rule, or of a group rule nested in one, into declaration runs
/// and nested rules, in source order. `None` for too long a text or too many items; the flag
/// is false when trailing text does not make an item (as CSS syntax recovers).
pub fn split_nested_body(source: &str) -> Option<(Vec<NestedPart>, bool)> {
    if source.len() > MAX_RULE_LIST_BYTES {
        return None;
    }
    let mut ends = vec![0];
    let (t, chars) = tokenize_with_ends(source, |n| ends.push(n));
    let part = |i: usize, j: usize| -> String {
        let mut s = &chars[ends[i]..ends[j]];
        while s.first().is_some_and(|c| c.is_whitespace()) {
            s = &s[1..];
        }
        while s.last().is_some_and(|c| c.is_whitespace()) {
            s = &s[..s.len() - 1];
        }
        s.iter().collect()
    };
    let mut parts: Vec<NestedPart> = Vec::new();
    let mut run_start: Option<usize> = None;
    let mut run_end = 0usize;
    let flush = |parts: &mut Vec<NestedPart>, run_start: &mut Option<usize>, run_end: usize| {
        if let Some(start) = run_start.take() {
            let text: String = chars[ends[start]..run_end].iter().collect();
            parts.push(NestedPart::Declarations(text.trim().to_owned()));
        }
    };
    let mut i = 0usize;
    while i < t.len() {
        match &t[i] {
            Token::Whitespace | Token::Semicolon => {
                i += 1;
                continue;
            }
            Token::AtKeyword(_) => {
                flush(&mut parts, &mut run_start, run_end);
                if parts.len() >= MAX_RULES_PER_LIST {
                    return None;
                }
                let kind = match &t[i] {
                    Token::AtKeyword(name) => name.to_ascii_lowercase(),
                    _ => String::new(),
                };
                let first = i;
                let mut j = i + 1;
                while j < t.len() && !matches!(t[j], Token::LBrace | Token::Semicolon) {
                    j = if opens_block(&t[j]) {
                        skip_block(&t, j).0
                    } else {
                        j + 1
                    };
                }
                let prelude = part(first, j);
                let (body, next) = match t.get(j) {
                    Some(Token::LBrace) => {
                        let (end, closed) = skip_block(&t, j);
                        let mut body = part(j + 1, end - usize::from(closed));
                        if !closed && !close(&mut body, &t[j + 1..]) {
                            return Some((parts, false));
                        }
                        (Some(body), end)
                    }
                    Some(Token::Semicolon) => (None, j + 1),
                    None => {
                        if kind.is_empty() || !is_ended(&prelude) {
                            return Some((parts, false));
                        }
                        (None, j)
                    }
                    _ => (None, j + 1),
                };
                parts.push(NestedPart::Rule(RuleText {
                    prelude,
                    body,
                    kind,
                }));
                i = next;
            }
            _ => {
                let custom = matches!(&t[i], Token::Ident(n) if n.starts_with("--"));
                let mut brace = None;
                if !custom {
                    let mut j = i;
                    while j < t.len() {
                        match &t[j] {
                            Token::Semicolon | Token::RBrace => break,
                            Token::LBrace => {
                                brace = Some(j);
                                break;
                            }
                            tt if opens_block(tt) => j = skip_block(&t, j).0,
                            _ => j += 1,
                        }
                    }
                }
                if let Some(j) = brace {
                    flush(&mut parts, &mut run_start, run_end);
                    if parts.len() >= MAX_RULES_PER_LIST {
                        return None;
                    }
                    let prelude = part(i, j);
                    let (end, closed) = skip_block(&t, j);
                    let mut body = part(j + 1, end - usize::from(closed));
                    if !closed && !close(&mut body, &t[j + 1..]) {
                        return Some((parts, false));
                    }
                    parts.push(NestedPart::Rule(RuleText {
                        prelude,
                        body: Some(body),
                        kind: String::new(),
                    }));
                    i = end;
                } else {
                    let end = find_semicolon(&t, i);
                    if run_start.is_none() {
                        run_start = Some(i);
                    }
                    run_end = if end < t.len() {
                        ends[end + 1]
                    } else {
                        chars.len()
                    };
                    i = end + 1;
                    if end >= t.len() {
                        break;
                    }
                }
            }
        }
    }
    flush(&mut parts, &mut run_start, run_end);
    Some((parts, true))
}

/// A stylesheet's CSSOM selector context. A document query or the
/// selector of a different sheet never uses these bindings.
#[derive(Clone, Debug, Default)]
pub struct RuleNamespaces {
    bindings: Namespaces,
}

impl RuleNamespaces {
    /// Register the normalized namespace rule, subject to the parser's
    /// prefix, URI and count limits. Return prefix, URI and CSSOM text.
    pub fn declare(&mut self, head: &str) -> Option<(String, String, String)> {
        if head.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        let tokens = crate::tokenizer::tokenize(head);
        let [Token::AtKeyword(at), rest @ ..] = tokens.as_slice() else {
            return None;
        };
        if !at.eq_ignore_ascii_case("namespace") {
            return None;
        }
        let (prefix, uri) = crate::parser::parse_namespace_prelude(rest).ok()?;
        self.bindings.declare(prefix.as_deref(), &uri).ok()?;
        let mut text = String::from("@namespace ");
        if let Some(name) = &prefix {
            text.push_str(&crate::computed_value::ident(name));
            text.push(' ');
        }
        text.push_str("url(");
        text.push_str(&crate::computed_value::string(&uri));
        text.push_str(");");
        Some((prefix.unwrap_or_default(), uri, text))
    }

    /// Check a selector in the same context as the cascade.
    pub fn valid_selector(&self, text: &str) -> bool {
        if text.len() > MAX_RULE_LIST_BYTES {
            return false;
        }
        let tokens = crate::tokenizer::tokenize(text);
        !tokens.iter().all(|t| *t == Token::Whitespace)
            && crate::selector::parse_selector_list_with(&tokens, &self.bindings)
                .is_ok_and(|s| !s.is_empty())
    }

    /// The public spelling of a selector. A default namespace makes
    /// the explicit wildcard prefix significant.
    pub fn selector_text(&self, text: &str) -> Option<String> {
        crate::inline_style::selector_text(text, &self.bindings)
    }

    /// Whether `text` is a valid nested style-rule selector list (relative selectors and `&`).
    pub fn valid_nested_selector(&self, text: &str) -> bool {
        if text.len() > MAX_RULE_LIST_BYTES {
            return false;
        }
        let tokens = crate::tokenizer::tokenize(text);
        crate::selector::valid_nested_selector_list_with(&tokens, &self.bindings)
    }

    /// The public spelling of a nested selector, with implied `&` insertions.
    pub fn nested_selector_text(&self, text: &str) -> Option<String> {
        crate::inline_style::nested_selector_text(text, &self.bindings)
    }

    /// Like scope_parts, with the declarations of the enclosing sheet.
    pub fn scope_parts(
        &self,
        text: &str,
        nested: bool,
    ) -> Option<(Option<String>, Option<String>)> {
        scope_parts_with(text, nested, &self.bindings)
    }
}

/// Whether `text` is a valid nested style-rule selector list without a namespace context.
pub fn valid_nested_selector(text: &str) -> bool {
    RuleNamespaces::default().valid_nested_selector(text)
}

/// The public spelling of a nested selector without a namespace context.
pub fn nested_selector_text(text: &str) -> Option<String> {
    RuleNamespaces::default().nested_selector_text(text)
}

/// Splits and validates an `@scope` prelude: `[(<scope-start>)] [to (<scope-end>)]`. Returns
/// the `<scope-start>` and `<scope-end>` text as written without the parentheses (`None` when
/// omitted), or `None` for a malformed prelude. `nested` is true when the rule is inside another
/// `@scope`, whose `<scope-start>` is relative to the enclosing scoping root.
pub fn scope_parts(prelude: &str, nested: bool) -> Option<(Option<String>, Option<String>)> {
    scope_parts_with(prelude, nested, &Namespaces::default())
}

fn scope_parts_with(
    prelude: &str,
    nested: bool,
    ns: &Namespaces,
) -> Option<(Option<String>, Option<String>)> {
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
    parse_scope_prelude(&t[first..last], nested, ns).ok()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `kind|prelude|body` of each rule, and a `!` when something was left out.
    fn split(source: &str) -> Vec<String> {
        let (rules, whole) = split_rule_text(source).unwrap();
        let mut out: Vec<String> = rules
            .iter()
            .map(|r| {
                let body = r.body.as_deref().unwrap_or("-");
                format!("{}|{}|{body}", r.kind, r.prelude)
            })
            .collect();
        if !whole {
            out.push("!".into());
        }
        out
    }

    #[test]
    fn what_is_wrong_in_a_sheet_ends_with_its_rule() {
        assert_eq!(split("a{b:c} d{}"), ["|a|b:c", "|d|"]);
        // As in a style sheet, a stray `}` or `;` spoils the rule after it and no other.
        assert_eq!(split("a{} } b{} c{}"), ["|a|", "|} b|", "|c|"]);
        assert_eq!(split("a{}; b{} c{}"), ["|a|", "|; b|", "|c|"]);
        assert_eq!(split("<!-- a{} -->"), ["|a|"]);
        assert_eq!(split("@x } y; a{}"), ["x|@x } y|-", "|a|"]);
        assert_eq!(split("a{} b"), ["|a|", "!"]);
    }

    #[test]
    fn the_end_of_the_text_closes_what_is_open() {
        assert_eq!(split("a{b:c"), ["|a|b:c"]);
        assert_eq!(split("a{b:f(g[1"), ["|a|b:f(g[1])"]);
        assert_eq!(split("@media x{a{b:c"), ["media|@media x|a{b:c}"]);
        assert_eq!(split("@layer a"), ["layer|@layer a|-"]);
        assert_eq!(split("a{b:c /* d"), ["|a|b:c"]);
        // An open string would go on in the text after the rule.
        assert_eq!(split("a{b:'c"), ["!"]);
        assert_eq!(split("@import 'c"), ["!"]);
    }

    #[test]
    fn nested_bodies_split_declarations_and_rules() {
        let (parts, whole) = split_nested_body(
            "color: red; & .b { color: blue } color:green; @media x { --y: {a} }",
        )
        .unwrap();
        assert!(whole);
        let mut out = Vec::new();
        for p in parts {
            match p {
                NestedPart::Declarations(d) => out.push(format!("d:{d}")),
                NestedPart::Rule(r) => out.push(format!(
                    "r:{}:{}:{}",
                    r.kind,
                    r.prelude,
                    r.body.unwrap_or_default()
                )),
            }
        }
        assert_eq!(
            out,
            [
                "d:color: red;",
                "r::& .b:color: blue",
                "d:color:green;",
                "r:media:@media x:--y: {a}",
            ]
        );
        // A custom property's braces are part of its value, not a nested rule.
        let (parts, whole) = split_nested_body("--x: {a;b}; color: red").unwrap();
        assert!(whole && parts.len() == 1);
        // Hostile input is bounded and never panics.
        let long = "& { ".repeat(100_000);
        let _ = split_nested_body(&long);
        let _ = split_nested_body(&"a{".repeat(MAX_RULE_LIST_BYTES / 2 + 1));
        assert!(split_nested_body("a".repeat(MAX_RULE_LIST_BYTES + 1).as_str()).is_none());
        let _ = valid_nested_selector("> .a, & + &, :is(& .b)");
        assert!(valid_nested_selector("& .b"));
        assert!(!valid_nested_selector("%"));
        assert!(!valid_nested_selector(""));
        assert_eq!(
            nested_selector_text("> .foo, .bar, &.baz").as_deref(),
            Some("& > .foo, & .bar, &.baz")
        );
        assert_eq!(nested_selector_text("%"), None);
    }

    #[test]
    fn a_long_list_is_split() {
        let source = "a{b:c}".repeat(MAX_RULES_PER_LIST);
        assert_eq!(
            split_rule_text(&source).unwrap().0.len(),
            MAX_RULES_PER_LIST
        );
        assert!(split_rule_text(&(source + "a{}")).is_none());
        assert!(split_rule_text(&" ".repeat(MAX_RULE_LIST_BYTES + 1)).is_none());
    }
}
