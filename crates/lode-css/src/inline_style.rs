//! The specified declarations of a style attribute, before layout or var()
//! substitution. Use the same parser as the cascade for acceptance. Retain
//! spelling from the token boundaries so strings, URLs and escapes round-trip.
use crate::{
    custom::trim_whitespace,
    parser,
    tokenizer::{self, Token},
};
use std::collections::HashMap;

mod cssom;
pub use cssom::{CssomBlock, cssom_prelude};
pub(crate) use cssom::{nested_selector_text, selector_text};

const MAX_DECLARATIONS: usize = 4096;

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    value: String,
    important: bool,
}

/// An editable, ordered list of specified declarations, and whether they are those of a document
/// in quirks mode.
#[derive(Clone, Debug, Default)]
pub struct InlineStyle(Vec<Entry>, bool);

fn canonical(name: &str) -> String {
    if name.starts_with("--") {
        name.to_owned()
    } else {
        crate::standard_name(&name.to_ascii_lowercase()).to_owned()
    }
}

fn parse_entry(tokens: &[Token], ends: &[usize], chars: &[char], quirks: bool) -> Option<Entry> {
    let Token::Ident(name) = tokens.first()? else {
        return None;
    };
    let mut parsed = Vec::new();
    parser::parse_with_quirks(tokens, &mut Vec::new(), &mut parsed);
    parsed.retain(|d| quirks || !d.quirk);
    let important = parsed.first()?.important;
    let colon = tokens.iter().position(|t| *t == Token::Colon)?;
    let mut end = tokens.len();
    if important {
        end = tokens.iter().rposition(|t| *t == Token::Delim('!'))?;
    }
    let body = &tokens[colon + 1..end];
    let trimmed = trim_whitespace(body);
    let value = if trimmed.is_empty() {
        String::new()
    } else {
        let last = body.iter().rposition(|t| *t != Token::Whitespace)?;
        let raw = chars
            .get(ends[colon]..ends[colon + 1 + last])?
            .iter()
            .collect::<String>();
        let raw = raw.trim_matches(|c: char| c.is_ascii_whitespace());
        if parsed.iter().any(|d| d.quirk) {
            crate::quirks::plain_text(&canonical(name), body).unwrap_or_else(|| raw.to_owned())
        } else {
            raw.to_owned()
        }
    };
    Some(Entry {
        name: canonical(name),
        value,
        important,
    })
}

// CSS escapes are needed when a decoded custom property name contains
// punctuation. In particular a semicolon must never become a declaration.
fn write_name(out: &mut String, name: &str) {
    use std::fmt::Write;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii() {
            out.push(c)
        } else {
            let _ = write!(out, "\\{:x} ", c as u32);
        }
    }
}

impl InlineStyle {
    /// Split the spelling of an already accepted CSS value for Typed OM.
    /// Commas inside strings, escaped identifiers, comments and nested functions
    /// remain part of their component. Transform lists use adjacent functions.
    /// Return None before collecting more than the caller's item limit.
    pub fn value_parts(source: &str, transforms: bool, limit: usize) -> Option<Vec<String>> {
        let mut ends = Vec::new();
        let (tokens, chars) = tokenizer::tokenize_with_ends(source, |end| ends.push(end));
        let mut parts = Vec::new();
        let mut add = |start: usize, end: usize| {
            if parts.len() >= limit {
                return None;
            }
            let spelling = chars.get(start..end)?.iter().collect::<String>();
            parts.push(
                spelling
                    .trim_matches(|c: char| c.is_ascii_whitespace())
                    .to_owned(),
            );
            Some(())
        };
        let mut start = 0;
        let mut i = 0;
        while i < tokens.len() {
            if parser::opens_block(&tokens[i]) {
                let (end, closed) = parser::skip_block(&tokens, i);
                if transforms {
                    if !closed || !matches!(tokens[i], Token::Function(_)) {
                        return Some(vec![]);
                    }
                    add(start, ends[end - 1])?;
                    start = ends[end - 1];
                }
                i = end;
                continue;
            }
            if transforms {
                if tokens[i] != Token::Whitespace {
                    return Some(vec![]);
                }
                start = ends[i];
            } else if tokens[i] == Token::Comma {
                add(start, ends[i] - 1)?;
                start = ends[i];
            }
            i += 1;
        }
        if !transforms {
            add(start, chars.len())?;
        }
        Some(parts)
    }

    /// Ignore invalid declarations and keep the last declaration of a name
    /// at the winning priority. None signals the per-block limit.
    pub fn parse(source: &str) -> Option<Self> {
        Self::parse_in(source, false)
    }

    /// [`Self::parse`] for a document that is in quirks mode when `quirks` says so: lengths
    /// without a unit and colours without a `#` are kept, spelled out.
    pub fn parse_in(source: &str, quirks: bool) -> Option<Self> {
        let mut ends = Vec::new();
        let (tokens, chars) = tokenizer::tokenize_with_ends(source, |end| ends.push(end));
        let mut positions = HashMap::<String, usize>::new();
        let mut entries = Vec::<Entry>::new();
        let mut i = 0;
        while i < tokens.len() {
            match tokens[i] {
                Token::Whitespace | Token::Semicolon => {
                    i += 1;
                    continue;
                }
                Token::AtKeyword(_) => {
                    i = parser::skip_at_rule(&tokens, i);
                    continue;
                }
                _ => {}
            }
            let end = parser::find_semicolon(&tokens, i);
            if let Some(entry) = parse_entry(&tokens[i..end], &ends[i..end], &chars, quirks) {
                if let Some(&j) = positions.get(&entry.name) {
                    if !entries[j].important || entry.important {
                        entries[j] = entry
                    }
                } else {
                    if entries.len() >= MAX_DECLARATIONS {
                        return None;
                    }
                    positions.insert(entry.name.clone(), entries.len());
                    entries.push(entry);
                }
            }
            i = end + 1;
        }
        Some(Self(entries, quirks))
    }

    /// Whether these are declarations of a document in quirks mode.
    pub fn quirks(&self) -> bool {
        self.1
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn item(&self, index: usize) -> &str {
        self.0.get(index).map_or("", |e| &e.name)
    }
    fn find(&self, name: &str) -> Option<usize> {
        let name = canonical(name);
        self.0.iter().position(|e| e.name == name)
    }
    pub fn value(&self, name: &str) -> &str {
        self.find(name).map_or("", |i| &self.0[i].value)
    }
    pub fn important(&self, name: &str) -> bool {
        self.find(name).is_some_and(|i| self.0[i].important)
    }
    pub fn remove(&mut self, name: &str) -> Option<String> {
        self.find(name).map(|i| self.0.remove(i).value)
    }

    /// Check one property and one value. A priority belongs in the separate
    /// priority argument. Never parse extra declarations from a value.
    pub fn set(&mut self, name: &str, value: &str, priority: &str) -> bool {
        if value.is_empty() {
            return self.remove(name).is_some();
        }
        if !priority.is_empty() && !priority.eq_ignore_ascii_case("important") {
            return false;
        }
        let mut text = String::new();
        write_name(&mut text, name);
        text.push(':');
        // What the value leaves open is closed, so that no declaration after it becomes part of it.
        text.push_str(value);
        let mut ends = Vec::new();
        let (tokens, chars) = tokenizer::tokenize_with_ends(&text, |n| ends.push(n));
        if parser::find_semicolon(&tokens, 0) != tokens.len() {
            return false;
        }
        let Some(mut entry) = parse_entry(&tokens, &ends, &chars, self.1) else {
            return false;
        };
        if entry.important || entry.name != canonical(name) {
            return false;
        }
        entry.important = !priority.is_empty();
        if let Some(i) = self.find(name) {
            if self.0[i].value == entry.value && self.0[i].important == entry.important {
                return false;
            }
            self.0[i] = entry;
        } else {
            if self.0.len() >= MAX_DECLARATIONS {
                return false;
            }
            self.0.push(entry);
        }
        true
    }

    pub fn css_text(&self) -> String {
        let mut text = String::new();
        for e in &self.0 {
            if !text.is_empty() {
                text.push(' ')
            }
            write_name(&mut text, &e.name);
            text.push_str(": ");
            text.push_str(&e.value);
            if e.important {
                text.push_str(" !important")
            }
            text.push(';')
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_lists_keep_nested_and_escaped_commas() {
        let source = r#""San, Serif",A\,B,linear-gradient(rgb(1,2,3),red), x/*,*/"#;
        assert_eq!(
            InlineStyle::value_parts(source, false, 4).unwrap(),
            [
                r#""San, Serif""#,
                r"A\,B",
                "linear-gradient(rgb(1,2,3),red)",
                "x/*,*/"
            ]
        );
        assert!(InlineStyle::value_parts(source, false, 3).is_none());
        let transforms = "translate(2px, 3px) rotate(calc(2deg + 1deg))scale(2)";
        assert_eq!(
            InlineStyle::value_parts(transforms, true, 3).unwrap(),
            [
                "translate(2px, 3px)",
                "rotate(calc(2deg + 1deg))",
                "scale(2)"
            ]
        );
        assert!(InlineStyle::value_parts(transforms, true, 2).is_none());
    }

    #[test]
    fn inline_declarations_keep_escapes_and_priority() {
        let mut s=InlineStyle::parse(r#"color: red !important; color: blue; --Case: "a;b"; bad:x; width:bogus; padding: 2px 3px"#).unwrap();
        assert_eq!(s.value("COLOR"), "red");
        assert_eq!(s.value("--Case"), r#""a;b""#);
        assert!(s.important("color"));
        assert!(!s.set("width", "10px; height: 4px", ""));
        assert!(!s.set("width", "2px !important", ""));
        assert!(!s.set("width", "bad", ""));
        assert!(!s.set("--x", "var(", ""));
        assert!(s.set("--x", "/*", "") && s.value("--x").is_empty());
        assert!(s.set("--x", "a\\", "") && s.value("--x") == "a\\\u{FFFD}");
        assert!(s.remove("--x").is_some());
        assert!(s.set("width", "calc(100% - (4px", ""));
        assert_eq!(s.value("width"), "calc(100% - (4px))");
        assert!(s.remove("width").is_some());
        assert!(s.set("color", "blue", ""));
        assert_eq!(
            s.css_text(),
            r#"color: blue; --Case: "a;b"; padding: 2px 3px;"#
        );
        assert!(s.set("--x;y", "calc(2px + var(--A))", "IMPORTANT"));
        let read = InlineStyle::parse(&s.css_text()).unwrap();
        assert_eq!(read.value("--x;y"), "calc(2px + var(--A))");
        assert_eq!(read.len(), 4);
    }
}
