//! Specified declarations of a page or margin rule, with no element or
//! style attribute. Shorthands participate in the cascade per longhand.
use super::{MAX_DECLARATIONS, Token, find_semicolon, skip_at_rule, skip_block};
use crate::{
    CssomBlock, MAX_RULE_LIST_BYTES, computed_value::ident, custom::trim_whitespace,
    parser::opens_block, tokenizer::tokenize_with_ends,
};
use std::collections::HashMap;

const MARGIN: [&str; 4] = ["margin-top", "margin-right", "margin-bottom", "margin-left"];
const PADDING: [&str; 4] = [
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
];

fn sides(name: &str) -> Option<&'static [&'static str; 4]> {
    match name {
        "margin" => Some(&MARGIN),
        "padding" => Some(&PADDING),
        _ => None,
    }
}

fn shorthand(name: &str) -> Option<&'static str> {
    if MARGIN.contains(&name) {
        Some("margin")
    } else if PADDING.contains(&name) {
        Some("padding")
    } else {
        None
    }
}

fn canonical(name: &str) -> String {
    if name.starts_with("--") {
        name.to_owned()
    } else {
        crate::standard_name(&name.to_ascii_lowercase()).to_owned()
    }
}

#[derive(Clone, Debug)]
struct Property {
    name: String,
    text: String,
    important: bool,
    // Pending substitution is a value of the shorthand. Its longhands
    // are present and enumerable but have no specified text of their own.
    pending: bool,
}

/// Page and margin box declaration block, in CSSOM property order.
#[derive(Clone, Debug, Default)]
pub struct PageStyle(Vec<Property>);

fn expand(name: String, text: String, important: bool) -> Option<Vec<Property>> {
    let Some(sides) = sides(&name) else {
        return Some(vec![Property {
            name,
            text,
            important,
            pending: false,
        }]);
    };
    let mut ends = vec![0];
    let (tokens, chars) = tokenize_with_ends(&text, |n| ends.push(n));
    let pending = tokens.iter().any(|t| {
        matches!(t, Token::Function(f) if f.eq_ignore_ascii_case("var") || f.eq_ignore_ascii_case("env"))
    });
    let mut parts = Vec::new();
    if pending {
        parts.push(text);
    } else {
        let mut i = 0;
        while i < tokens.len() {
            let start = i;
            if tokens[i] == Token::Whitespace {
                i += 1;
                continue;
            }
            if parts.len() == 4 {
                return None;
            }
            i = if opens_block(&tokens[i]) {
                skip_block(&tokens, i).0
            } else {
                i + 1
            };
            parts.push(chars[ends[start]..ends[i]].iter().collect::<String>());
        }
    }
    let indices = match parts.len() {
        1 => [0, 0, 0, 0],
        2 => [0, 1, 0, 1],
        3 => [0, 1, 2, 1],
        4 => [0, 1, 2, 3],
        _ => return None,
    };
    Some(
        sides
            .iter()
            .zip(indices)
            .map(|(&name, i)| Property {
                name: name.to_string(),
                text: parts[i].clone(),
                important,
                pending,
            })
            .collect(),
    )
}

fn property(tokens: &[Token], ends: &[usize], chars: &[char]) -> Option<Vec<Property>> {
    let Token::Ident(key) = tokens.first()? else {
        return None;
    };
    let key = key.to_ascii_lowercase();
    let (name, text, important) = if matches!(
        key.as_str(),
        "size" | "bleed" | "marks" | "page-orientation"
    ) {
        // Use the print metadata parser's grammar and importance handling.
        let rule = super::parse(
            &[],
            tokens,
            None,
            &crate::selector::Namespaces::default(),
            &mut Vec::new(),
        )?;
        let important = match key.as_str() {
            "size" => {
                rule.size.as_ref()?;
                rule.size_important
            }
            "bleed" => rule.bleed?.important,
            "marks" => rule.marks?.important,
            _ => rule.orientation?.important,
        };
        let end = if important {
            tokens.iter().rposition(|t| *t == Token::Delim('!'))?
        } else {
            tokens.len()
        };
        let end = trim_whitespace(&tokens[..end]).len();
        let (name, mut text, _) = CssomBlock::page_entry(&tokens[..end], &ends[..end], chars)?;
        if let Some(super::PageSize::Paper {
            name: Some(paper),
            orientation: Some(orientation),
        }) = rule.size
        {
            let side = match orientation {
                super::PageOrientation::Portrait => "portrait",
                super::PageOrientation::Landscape => "landscape",
            };
            text = format!("{paper} {side}");
        }
        (name, text, important)
    } else {
        CssomBlock::page_entry(tokens, ends, chars)?
    };
    expand(name, text, important)
}

impl PageStyle {
    /// Returns None at a byte or declaration limit.
    pub fn parse(source: &str) -> Option<Self> {
        if source.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        let mut ends = Vec::new();
        let (t, chars) = tokenize_with_ends(source, |n| ends.push(n));
        let mut winners = HashMap::<String, (usize, Property)>::new();
        let mut i = 0;
        while i < t.len() {
            match t[i] {
                Token::Whitespace | Token::Semicolon => {
                    i += 1;
                    continue;
                }
                Token::AtKeyword(_) => {
                    i = skip_at_rule(&t, i);
                    continue;
                }
                _ => {}
            }
            let end = find_semicolon(&t, i);
            if let Some(properties) = property(&t[i..end], &ends[i..end], &chars) {
                for (offset, p) in properties.into_iter().enumerate() {
                    if p.important || winners.get(&p.name).is_none_or(|(_, old)| !old.important) {
                        winners.insert(p.name.clone(), (4 * i + offset, p));
                        if winners.len() > MAX_DECLARATIONS {
                            return None;
                        }
                    }
                }
            }
            i = end + 1;
        }
        let mut entries: Vec<_> = winners.into_values().collect();
        entries.sort_unstable_by_key(|(i, p)| (p.important, *i));
        let mut style = Self(entries.into_iter().map(|(_, e)| e).collect());
        style.discard_partial_values();
        Some(style)
    }

    // Pending substitution cannot be serialized for individual sides.
    // Once a shorthand is split, keep the slots, not hidden source text.
    fn discard_partial_values(&mut self) {
        for short in ["margin", "padding"] {
            if self.combined(short).is_none() {
                for p in &mut self.0 {
                    if p.pending && shorthand(&p.name) == Some(short) {
                        p.text = String::new();
                    }
                }
            }
        }
    }

    pub fn names(&self) -> impl ExactSizeIterator<Item = &str> {
        self.0.iter().map(|e| e.name.as_str())
    }

    fn get(&self, key: &str) -> Option<&Property> {
        self.0.iter().find(|p| p.name == key)
    }

    fn combined(&self, name: &str) -> Option<(String, bool)> {
        let sides = sides(name)?;
        let first = self.get(sides[0])?;
        let mut values = Vec::new();
        for key in sides {
            let p = self.get(key)?;
            if p.important != first.important || p.pending != first.pending {
                return None;
            }
            values.push(p.text.as_str());
        }
        if first.pending
            || values.iter().any(|&v| {
                matches!(
                    v,
                    "inherit" | "unset" | "initial" | "revert" | "revert-layer"
                )
            })
        {
            return values
                .iter()
                .all(|&v| v == first.text)
                .then(|| (first.text.clone(), first.important));
        }
        if values[1] == values[3] {
            values.pop();
            if values[0] == values[2] {
                values.pop();
                if values[0] == values[1] {
                    values.pop();
                }
            }
        }
        Some((values.join(" "), first.important))
    }

    pub fn value(&self, key: &str) -> String {
        let name = canonical(key);
        if sides(&name).is_some() {
            return self.combined(&name).map_or_else(String::new, |v| v.0);
        }
        self.get(&name)
            .filter(|p| !p.pending)
            .map_or_else(String::new, |p| p.text.clone())
    }
    pub fn important(&self, key: &str) -> bool {
        let name = canonical(key);
        if let Some(names) = sides(&name) {
            return names
                .iter()
                .all(|n| self.get(n).is_some_and(|p| p.important));
        }
        self.get(&name).is_some_and(|p| p.important)
    }

    pub fn remove(&mut self, key: &str) -> bool {
        let name = canonical(key);
        let before = self.0.len();
        self.0
            .retain(|p| p.name != name && shorthand(&p.name) != Some(&name));
        self.discard_partial_values();
        before != self.0.len()
    }

    /// Check the entire proposed value before overwriting any longhand.
    pub fn set(&mut self, key: &str, text: &str, priority: &str) -> Option<bool> {
        if text.is_empty() {
            return Some(self.remove(key));
        }
        if key.is_empty() || !priority.is_empty() && !priority.eq_ignore_ascii_case("important") {
            return Some(false);
        }
        let source = format!("{}:{};", ident(key), text);
        if source.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        let mut ends = Vec::new();
        let (t, chars) = tokenize_with_ends(&source, |i| ends.push(i));
        let Some((Token::Semicolon, t)) = t.split_last() else {
            return Some(false);
        };
        if find_semicolon(t, 0) != t.len() {
            return Some(false);
        }
        let Some(properties) = property(t, &ends[..t.len()], &chars) else {
            return Some(false);
        };
        if properties.iter().any(|e| e.important) {
            return Some(false);
        }
        let added = properties
            .iter()
            .filter(|e| self.get(&e.name).is_none())
            .count();
        if self.0.len() + added > MAX_DECLARATIONS {
            return None;
        }
        for mut p in properties {
            p.important = !priority.is_empty();
            if let Some(old) = self.0.iter_mut().find(|e| e.name == p.name) {
                *old = p;
            } else {
                self.0.push(p);
            }
        }
        self.discard_partial_values();
        Some(true)
    }

    pub fn css_text(&self) -> Option<String> {
        let mut out = String::new();
        let mut emitted = Vec::new();
        for p in &self.0 {
            let mut name = p.name.as_str();
            let mut text = p.text.clone();
            if let Some(short) = shorthand(name) {
                if emitted.contains(&short) {
                    continue;
                }
                if let Some((combined, _)) = self.combined(short) {
                    name = short;
                    text = combined;
                    emitted.push(short);
                }
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&ident(name));
            out.push_str(": ");
            out.push_str(&text);
            if p.important {
                out.push_str(" !important");
            }
            out.push(';');
            if out.len() > MAX_RULE_LIST_BYTES {
                return None;
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_properties_are_validated_in_their_own_context() {
        let mut s=PageStyle::parse("size:landscape A4; margin:0 10px; @top-left{color:red} size:bogus; margin-left:3mm; --X:'a;b'").unwrap();
        assert_eq!(s.names().len(), 6);
        assert_eq!(s.value("color"), "");
        assert_eq!(s.value("margin"), "0px 10px 0px 3mm");
        assert_eq!(s.value("size"), "a4 landscape");
        assert_eq!(s.value("--x"), "");
        for (k, v) in [
            ("size", "A4;color:green"),
            ("margin", "1px !important"),
            ("size", "-1px"),
            ("margin", "1px;"),
            ("size", "invalid"),
        ] {
            assert_eq!(s.set(k, v, ""), Some(false), "{k}: {v}");
        }
        assert_eq!(s.set("margin-top", "5px", "important"), Some(true));
        assert!(s.important("margin-top"));
        assert!(!s.important("margin"));
        assert_eq!(s.value("margin"), "");
        assert!(s.remove("margin"));
        assert_eq!(s.names().len(), 2);
        assert_eq!(s.value("size"), "a4 landscape");
    }

    #[test]
    fn page_limits_count_each_longhand_and_refused_changes_preserve_state() {
        let text = (0..MAX_DECLARATIONS - 3)
            .map(|i| format!("--p{i}:0;"))
            .collect::<String>();
        let mut s = PageStyle::parse(&text).unwrap();
        assert_eq!(s.set("margin", "auto", ""), None);
        assert!(PageStyle::parse(&format!("{text} margin: auto")).is_none());
        assert_eq!(s.names().len(), MAX_DECLARATIONS - 3);
        s.remove("--p0");
        assert_eq!(s.set("margin", "var(--m)", ""), Some(true));
        assert_eq!(s.value("margin"), "var(--m)");
        assert_eq!(s.value("margin-top"), "");
        assert_eq!(s.set("margin-left", "4px", ""), Some(true));
        assert_eq!(s.value("margin"), "");
        assert!(
            s.css_text()
                .unwrap()
                .ends_with("margin-top: ; margin-right: ; margin-bottom: ; margin-left: 4px;")
        );
    }
}
