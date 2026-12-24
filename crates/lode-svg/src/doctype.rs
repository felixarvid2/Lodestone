//! The document type declaration of an SVG file. The XML parser takes none (`allow_dtd: false`).
//!
//! Drawing programs write one that names a DTD, and some declare the namespaces they use as
//! entities (`<!ENTITY ns_svg "http://www.w3.org/2000/svg">` and `xmlns="&ns_svg;"`). Entities of
//! plain text are put in here, within a limit on the text that comes out. No external DTD or
//! entity is ever loaded.

use crate::MAX_INPUT;
use std::borrow::Cow;
use std::collections::HashMap;

const MAX_ENTITIES: usize = 64;
const MAX_ENTITY_BYTES: usize = 1024;

/// `text` without its document type declaration and with the entities that it declares in place.
/// Unchanged, and then an error of the XML parser, when the declaration is malformed; an entity
/// that is no plain text stays a reference to nothing, which is an error too. `None` when the
/// text gets longer than a file may be.
pub(crate) fn without_doctype(text: &str) -> Option<Cow<'_, str>> {
    // The declaration comes after the XML declaration, comments and processing instructions.
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        let end = if rest.starts_with("<?") {
            "?>"
        } else if rest.starts_with("<!--") {
            "-->"
        } else {
            break;
        };
        let Some(at) = rest.find(end) else {
            return Some(Cow::Borrowed(text));
        };
        rest = rest[at + end.len()..].trim_start();
    }
    if !rest.starts_with("<!DOCTYPE") {
        return Some(Cow::Borrowed(text));
    }
    let start = text.len() - rest.len();
    let Some((entities, body)) = declaration(rest) else {
        return Some(Cow::Borrowed(text));
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start]);
    expand(body, &entities, &mut out)?;
    Some(Cow::Owned(out))
}

/// Up to `end`, outside quotes, and what follows it.
fn quoted_until(s: &str, end: &[char]) -> Option<(usize, char)> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if q == c => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None if end.contains(&c) => return Some((i, c)),
            None => {}
        }
    }
    None
}

/// Reads the declaration that `s` starts with: its entities, and the text after it.
fn declaration(s: &str) -> Option<(HashMap<&str, &str>, &str)> {
    let mut entities = HashMap::new();
    let (at, c) = quoted_until(s, &['[', '>'])?;
    let mut rest = &s[at + 1..];
    if c == '>' {
        return Some((entities, rest));
    }
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix(']') {
            return Some((entities, after.trim_start().strip_prefix('>')?));
        }
        let end = if rest.starts_with("<!--") {
            "-->"
        } else if rest.starts_with("<?") {
            "?>"
        } else {
            // Parameter entities (`%name;`) are not read.
            let inside = rest.strip_prefix("<!")?;
            let (at, _) = quoted_until(inside, &['>'])?;
            if let Some((name, value)) = inside[..at].strip_prefix("ENTITY").and_then(entity) {
                // The first declaration of a name counts.
                entities.entry(name).or_insert(value);
                if entities.len() > MAX_ENTITIES {
                    return None;
                }
            }
            rest = &inside[at + 1..];
            continue;
        };
        rest = &rest[rest.find(end)? + end.len()..];
    }
}

/// The name and the text of an entity (` name "text" `) that is plain text.
fn entity(s: &str) -> Option<(&str, &str)> {
    let s = s.strip_prefix(|c: char| c.is_ascii_whitespace())?.trim();
    let (name, value) = s.split_once(|c: char| c.is_ascii_whitespace())?;
    let value = value.trim_start();
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let value = value[1..].strip_suffix(quote)?;
    let plain = !value.contains(['&', '<', '%', '"', '\'']);
    let short = name.len().max(value.len()) < MAX_ENTITY_BYTES;
    (plain && short && !name.starts_with('%')).then_some((name, value))
}

/// Writes `body` with `entities` in the place of their references. Comments and CDATA have none.
fn expand(mut body: &str, entities: &HashMap<&str, &str>, out: &mut String) -> Option<()> {
    let fits = |out: &String, more: usize| (out.len() + more) as u64 <= MAX_INPUT;
    if !entities.is_empty() {
        while let Some(at) = body.find(['&', '<']) {
            let (before, here) = body.split_at(at);
            let skip = [("<!--", "-->"), ("<![CDATA[", "]]>")]
                .into_iter()
                .find(|(open, _)| here.starts_with(open))
                .map(|(_, end)| here.find(end).map_or(here.len(), |i| i + end.len()));
            let named = here.strip_prefix('&').and_then(|name| {
                let end = name
                    .bytes()
                    .take(MAX_ENTITY_BYTES)
                    .position(|b| b == b';')?;
                Some((end + 2, *entities.get(&name[..end])?))
            });
            let (used, text) = match (skip, named) {
                (Some(used), _) => (used, &here[..used]),
                (None, Some(named)) => named,
                (None, None) => (1, &here[..1]),
            };
            if !fits(out, before.len() + text.len()) {
                return None;
            }
            out.push_str(before);
            out.push_str(text);
            body = &here[used..];
        }
    }
    fits(out, body.len()).then(|| out.push_str(body))
}
