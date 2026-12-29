//! The specified declarations of a style attribute, before layout or var()
//! substitution. Use the same parser as the cascade for acceptance. The text
//! of a value is the one that `specified` gives it, whatever its spelling was.
use crate::{
    MAX_RULE_LIST_BYTES,
    custom::trim_whitespace,
    parser,
    properties::Prop,
    tokenizer::{self, Token},
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

mod cssom;
mod shorthand;
pub(crate) mod specified;
pub use cssom::{CssomBlock, cssom_prelude};
pub(crate) use cssom::{nested_selector_text, selector_text};

const MAX_DECLARATIONS: usize = 4096;

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    value: String,
    important: bool,
    /// It sets more than one property.
    wide: bool,
    /// The properties it sets, once somebody asked.
    sets: OnceLock<Box<[Prop]>>,
}

impl Entry {
    fn sets(&self) -> &[Prop] {
        self.sets
            .get_or_init(|| shorthand::properties(&self.name).into())
    }
}

/// A token of a value, see [`InlineStyle::value_tokens`].
#[derive(Clone, Debug, PartialEq)]
pub struct ValueToken {
    /// `ident`, `function`, `number`, `percent`, `dimension`, `delim`, `space`, `other`, or a comma
    /// or bracket itself.
    pub kind: &'static str,
    /// The name, the unit or the delimiter, in lower case.
    pub name: String,
    pub value: f64,
    /// Its spelling, with the comments before it.
    pub text: String,
}

/// An editable, ordered list of specified declarations, and whether they are those of a document
/// in quirks mode.
#[derive(Clone, Debug, Default)]
pub struct InlineStyle(Vec<Entry>, bool);

fn canonical(name: &str) -> String {
    if name.starts_with("--") {
        name.to_owned()
    } else if name.bytes().any(|b| b.is_ascii_uppercase()) {
        crate::standard_name(&name.to_ascii_lowercase()).to_owned()
    } else {
        crate::standard_name(name).to_owned()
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
    let name = canonical(name);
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
        let quirk = parsed.iter().any(|d| d.quirk);
        let text = match quirk.then(|| crate::quirks::plain_text(&name, body)) {
            Some(Some(plain)) => specified::text(&name, &plain, MAX_RULE_LIST_BYTES),
            _ => specified::value(&name, raw, trimmed, MAX_RULE_LIST_BYTES),
        };
        text.unwrap_or_else(|| raw.to_owned())
    };
    Some(Entry {
        // `display` sets a second one that has no name.
        wide: parsed.len() > 1 && name != "display",
        sets: OnceLock::new(),
        name,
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

    /// The tokens of an already accepted value, for Typed OM.
    pub fn value_tokens(source: &str) -> Vec<ValueToken> {
        let mut ends = Vec::new();
        let (tokens, chars) = tokenizer::tokenize_with_ends(source, |end| ends.push(end));
        let mut start = 0;
        let mut out = Vec::with_capacity(tokens.len());
        for (token, end) in tokens.into_iter().zip(ends) {
            let text = chars.get(start..end).unwrap_or_default().iter().collect();
            start = end;
            let (kind, name, value) = match token {
                Token::Ident(name) => ("ident", name, 0.0),
                Token::Function(name) => ("function", name, 0.0),
                Token::Number { value, .. } => ("number", String::new(), value),
                Token::Percentage(value) => ("percent", String::new(), value),
                Token::Dimension { value, unit, .. } => ("dimension", unit, value),
                Token::Delim(c) => ("delim", c.into(), 0.0),
                Token::Whitespace => ("space", String::new(), 0.0),
                Token::Comma => (",", String::new(), 0.0),
                Token::LParen => ("(", String::new(), 0.0),
                Token::RParen => (")", String::new(), 0.0),
                Token::LBracket => ("[", String::new(), 0.0),
                Token::RBracket => ("]", String::new(), 0.0),
                Token::LBrace => ("{", String::new(), 0.0),
                Token::RBrace => ("}", String::new(), 0.0),
                _ => ("other", String::new(), 0.0),
            };
            out.push(ValueToken {
                kind,
                name: name.to_ascii_lowercase(),
                value,
                text,
            });
        }
        out
    }

    /// How many properties a declaration of `name` sets.
    pub fn longhands(name: &str) -> usize {
        let name = canonical(name);
        // The style has some longhands, such as `display`, in more than one part.
        if (crate::COMPUTED_PROPERTIES.iter()).any(|(longhand, _)| *longhand == name) {
            return 1;
        }
        shorthand::properties(&name).len()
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
        let mut entries = Vec::<Option<Entry>>::new();
        let mut any_wide = false;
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
                any_wide |= entry.wide;
                let old = positions.get(&entry.name).copied();
                if let Some(j) = old {
                    if entries[j].as_ref().is_some_and(|e| e.important) && !entry.important {
                        i = end + 1;
                        continue;
                    }
                    if !any_wide {
                        entries[j] = Some(entry);
                        i = end + 1;
                        continue;
                    }
                    // Something in between can set the same property.
                    entries[j] = None;
                }
                if positions.len() >= MAX_DECLARATIONS && old.is_none() {
                    return None;
                }
                positions.insert(entry.name.clone(), entries.len());
                entries.push(Some(entry));
            }
            i = end + 1;
        }
        Some(Self(entries.into_iter().flatten().collect(), quirks))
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

    /// Whether every declaration sets what it is named, and nothing else.
    fn plain(&self) -> bool {
        !self.0.iter().any(|e| e.wide)
    }

    /// The declaration that decides `property`, and the text it has there.
    fn winner(&self, name: &str) -> Option<(&Entry, Cow<'_, str>)> {
        let wanted = shorthand::properties(name);
        let sets = |e: &&Entry| {
            e.name == name
                || !wanted.is_empty() && {
                    let all = e.sets();
                    wanted.iter().all(|p| all.contains(p))
                }
        };
        let mut found = self.0.iter().rev().filter(sets);
        let last = found.next()?;
        let entry = match last.important {
            true => last,
            false => found.find(|e| e.important).unwrap_or(last),
        };
        if entry.name == name {
            return Some((entry, Cow::Borrowed(&entry.value)));
        }
        let parts = shorthand::longhands(&entry.name, &entry.value)?;
        let part = parts.into_iter().find(|(n, _)| n == name)?;
        Some((entry, Cow::Owned(part.1)))
    }

    /// The text and the priority of the property or shorthand `name`.
    fn read(&self, name: &str) -> Option<(Cow<'_, str>, bool)> {
        let name = canonical(name);
        let one = self.0.iter().position(|e| e.name == name);
        if self.plain() || name.starts_with("--") {
            if let Some(i) = one {
                return Some((Cow::Borrowed(&self.0[i].value), self.0[i].important));
            }
        } else if let Some(i) = one
            && !self.overlapped(i)
        {
            return Some((Cow::Borrowed(&self.0[i].value), self.0[i].important));
        }
        let parts = shorthand::read_from(&name);
        if parts.is_empty() {
            let (entry, text) = self.winner(&name)?;
            return Some((text, entry.important));
        }
        let mut texts = Vec::with_capacity(parts.len());
        let mut important = None;
        for part in parts {
            // A part of `border` is a shorthand too.
            let (text, own) = self.read(&part)?;
            if important.is_some_and(|i| i != own) {
                return None;
            }
            important = Some(own);
            texts.push(text.into_owned());
        }
        Some((
            Cow::Owned(shorthand::join(&name, texts)),
            important.unwrap_or(false),
        ))
    }

    /// Whether another declaration sets something that the one at `index` sets, and is after it
    /// or more important.
    fn overlapped(&self, index: usize) -> bool {
        let important = self.0[index].important;
        self.shares(index, |i, e| i > index || e.important && !important)
    }

    /// Whether another declaration for which `counts` holds sets something that the one at
    /// `index` sets.
    fn shares(&self, index: usize, counts: impl Fn(usize, &Entry) -> bool) -> bool {
        let entry = &self.0[index];
        self.0.iter().enumerate().any(|(i, e)| {
            i != index
                && (e.wide || entry.wide)
                && counts(i, e)
                && e.sets().iter().any(|p| entry.sets().contains(p))
        })
    }

    /// The specified text of a property; that of a shorthand is made of its longhands.
    pub fn value(&self, name: &str) -> Cow<'_, str> {
        self.read(name).map_or(Cow::Borrowed(""), |(text, _)| text)
    }
    pub fn important(&self, name: &str) -> bool {
        self.read(name).is_some_and(|(_, important)| important)
    }

    /// Takes `name` out, with what it is a shorthand of. A shorthand that sets more than that
    /// is replaced by the rest of it. Gives the text it had.
    pub fn remove(&mut self, name: &str) -> Option<String> {
        let name = canonical(name);
        let at = self.0.iter().position(|e| e.name == name);
        if name.starts_with("--") || at.is_some_and(|i| !self.shares(i, |_, _| true)) {
            return at.map(|i| self.0.remove(i).value);
        }
        let properties = shorthand::properties(&name);
        if at.is_none() && properties.len() <= 1 && self.plain() {
            return None;
        }
        let old = self.value(&name).into_owned();
        self.take_out(&name, &properties, |_| true).then_some(old)
    }

    /// Takes what sets `properties`, or is named `name`, out of the declarations for which
    /// `from` holds when they set more, and out of all others.
    fn take_out(&mut self, name: &str, properties: &[Prop], from: impl Fn(&Entry) -> bool) -> bool {
        let meant = |e: &Entry| e.name == name || e.sets().iter().any(|p| properties.contains(p));
        if !self.0.iter().any(meant) {
            return false;
        }
        let mut changed = false;
        let mut kept = Vec::with_capacity(self.0.len());
        for entry in std::mem::take(&mut self.0) {
            let own = entry.sets();
            let named = entry.name == name;
            if named || !own.is_empty() && own.iter().all(|p| properties.contains(p)) {
                changed = true;
                continue;
            }
            let shared = own.iter().any(|p| properties.contains(p));
            let parts = match shared && from(&entry) {
                true => shorthand::longhands(&entry.name, &entry.value),
                false => None,
            };
            let Some(parts) = parts else {
                kept.push(entry);
                continue;
            };
            changed = true;
            kept.extend(parts.into_iter().filter_map(|(name, value)| {
                let own = shorthand::properties(&name);
                let stays = !own.iter().any(|p| properties.contains(p));
                stays.then_some(Entry {
                    wide: own.len() > 1,
                    name,
                    value,
                    important: entry.important,
                    sets: OnceLock::from(Box::from(own)),
                })
            }));
        }
        self.0 = kept;
        changed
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
        let mut text = String::with_capacity(name.len() + value.len() + 1);
        write_name(&mut text, name);
        text.push(':');
        // What the value leaves open is closed, so that no declaration after it becomes part of it.
        text.push_str(value);
        let mut ends = Vec::with_capacity(16);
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
        let at = self.0.iter().position(|e| e.name == entry.name);
        if let Some(i) = at
            && self.0[i].value == entry.value
            && self.0[i].important == entry.important
            && (self.plain() || !self.overlapped(i))
        {
            return false;
        }
        if at.is_none() && self.0.len() >= MAX_DECLARATIONS {
            return false;
        }
        let in_place = |&i: &usize| {
            self.plain() && !entry.wide
                || self.0[i].important == entry.important && !self.overlapped(i)
                || !self.shares(i, |_, _| true)
        };
        let Some(i) = at.filter(in_place) else {
            if entry.wide || !self.plain() {
                let important = entry.important;
                // An important declaration would win over the part that this one sets.
                self.take_out(&entry.name, entry.sets(), |e| e.important && !important);
                // What the parts of a shorthand add to the list counts as well.
                if self.0.len() >= MAX_DECLARATIONS {
                    return true;
                }
            }
            self.0.push(entry);
            return true;
        };
        entry.sets = std::mem::take(&mut self.0[i].sets);
        self.0[i] = entry;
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

    /// `steps` are sets (`name: value`) and removals (`name`); the texts are read from the
    /// declarations after them, as Chromium gives them.
    fn after(steps: &[&str]) -> InlineStyle {
        let mut style = InlineStyle::default();
        for step in steps {
            match step.split_once(": ") {
                Some((name, value)) => {
                    let (value, priority) = match value.strip_suffix(" !important") {
                        Some(value) => (value, "important"),
                        None => (value, ""),
                    };
                    style.set(name, value, priority);
                }
                None => {
                    style.remove(step);
                }
            }
        }
        style
    }

    #[test]
    fn a_shorthand_and_its_longhands_are_one_thing() {
        for (steps, text) in [
            (&["margin-left: 1px", "margin-right: 0px", "margin"][..], ""),
            (&["background-color: red", "background"], ""),
            (&["margin-left: 1px", "margin: 1px 2px"], "margin: 1px 2px;"),
            (
                &["margin: 0px", "margin-left: 1px", "margin: 5px"],
                "margin: 5px;",
            ),
            (
                &["margin: 1px", "margin-left"],
                "margin-top: 1px; margin-right: 1px; margin-bottom: 1px;",
            ),
            (
                &["overflow: hidden", "color: red", "overflow: auto"],
                "overflow: auto; color: red;",
            ),
            (
                &["overflow: hidden auto", "overflow-x"],
                "overflow-y: auto;",
            ),
            (
                &["margin: 1px !important", "margin-left: 2px"],
                "margin-top: 1px !important; margin-right: 1px !important; \
                 margin-bottom: 1px !important; margin-left: 2px;",
            ),
            (
                &["flex: 1", "flex-basis: 10px"],
                "flex: 1 1 0%; flex-basis: 10px;",
            ),
            (&["margin: var(--x)", "margin-left"], "margin: var(--x);"),
            (&["display: flex", "display"], ""),
        ] {
            assert_eq!(after(steps).css_text(), text, "{steps:?}");
        }
    }

    #[test]
    fn a_longhand_is_read_from_its_shorthand() {
        for (steps, name, text) in [
            (&["margin: 1px 2px"][..], "margin-left", "2px"),
            (
                &["margin: 1px 2px", "margin-left: 3px"],
                "margin-left",
                "3px",
            ),
            (
                &["margin: 1px 2px", "margin-left: 3px"],
                "margin",
                "1px 2px 1px 3px",
            ),
            (
                &["margin-top: 1px", "margin-right: 1px", "margin-bottom: 1px"],
                "margin",
                "",
            ),
            (&["border: 1px solid red"], "border-left-color", "red"),
            (&["border: 1px solid red"], "border-top", "1px solid red"),
            (&["border: 1px solid red"], "border-width", "1px"),
            (
                &["border: 1px solid red", "border-left: 2px dotted blue"],
                "border",
                "",
            ),
            (
                &["border: 1px solid red", "border-left: 2px dotted blue"],
                "border-width",
                "1px 1px 1px 2px",
            ),
            (
                &["border: 1px solid red", "border-left: 1px solid red"],
                "border",
                "1px solid red",
            ),
            (
                &[
                    "border-width: 1px",
                    "border-style: solid",
                    "border-color: red",
                ],
                "border",
                "1px solid red",
            ),
            (&["border-left: 1px solid"], "border", ""),
            (&["border: solid"], "border-top-width", "medium"),
            (&["border: solid"], "border-top", "solid"),
            (&["flex: 1", "flex-basis: 10px"], "flex", "1 1 10px"),
            (&["background: none"], "background-color", "transparent"),
            (&["overflow: hidden"], "overflow-y", "hidden"),
            (&["background: red"], "background-color", "red"),
            (
                &["background: url(a.png) center / cover no-repeat #fff"],
                "background-size",
                "cover",
            ),
            (
                &["background: url(a.png) left 10px top / 1px 2px no-repeat"],
                "background-position",
                "left 10px top",
            ),
            (&["flex: 1"], "flex-basis", "0%"),
            (&["flex: 0 0 auto"], "flex-grow", "0"),
            (&["margin: var(--x)"], "margin-left", ""),
            (&["margin: inherit"], "margin-left", "inherit"),
            (&["border-radius: 1px"], "border-top-left-radius", "1px"),
        ] {
            assert_eq!(after(steps).value(name), text, "{steps:?} {name}");
        }
        let style = after(&["margin: 1px !important"]);
        assert!(style.important("margin-left") && style.important("margin"));
        let again = InlineStyle::parse("margin: 0; margin-left: 1px; margin: 5px").unwrap();
        assert_eq!(again.css_text(), "margin-left: 1px; margin: 5px;");
        assert_eq!(again.value("margin-left"), "5px");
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
        assert_eq!(s.value("width"), "calc(100% - 4px)");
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
