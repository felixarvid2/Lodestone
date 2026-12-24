//! Presentation of specified rules for CSSOM, independent of the source
//! used by the cascade. In particular reading a rule never rewrites URLs,
//! a custom property or a selector in the sheet supplied to the engine.
use super::{Entry, MAX_DECLARATIONS, parse_entry, write_name};
use crate::{
    MAX_RULE_LIST_BYTES,
    computed_value::{color, ident, string},
    custom::trim_whitespace,
    parser,
    selector::parse_an_plus_b,
    tokenizer::{self, Token},
    values::{ColorValue, parse_single_color},
};
use std::collections::HashMap;

/// The grammar of an exposed declaration block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CssomBlock {
    Style,
    Keyframe,
    Page,
    FontFace,
    Property,
}

fn nth(a: i64, b: i64) -> String {
    if a == 0 {
        return b.to_string();
    }
    let mut s = match a {
        1 => "n".to_string(),
        -1 => "-n".to_string(),
        _ => format!("{a}n"),
    };
    if b != 0 {
        s.push_str(&format!("{b:+}"));
    }
    s
}

/// The selector or at-rule prelude of a CSSRule. The caller has already
/// separated the block with split_rule_text and checked the selector.
pub fn cssom_prelude(source: &str) -> Option<String> {
    selector_text(source, &crate::selector::Namespaces::default())
}

/// The public spelling of a nested style-rule selector: relative selectors get their
/// implied nesting selector (`> .foo` becomes `& > .foo`, `.b` becomes `& .b`), as CSS
/// Nesting 1 §6 requires. `None` when the selector is not valid.
pub(crate) fn nested_selector_text(
    source: &str,
    ns: &crate::selector::Namespaces,
) -> Option<String> {
    if source.len() > MAX_RULE_LIST_BYTES {
        return None;
    }
    let mut ends = vec![0];
    let (tokens, chars) = tokenizer::tokenize_with_ends(source, |n| ends.push(n));
    if !crate::selector::valid_nested_selector_list_with(&tokens, ns) {
        return None;
    }
    let mut pieces = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::LParen | Token::Function(_) | Token::LBracket => depth += 1,
            Token::RParen | Token::RBracket => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                pieces.push((start, i));
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push((start, tokens.len()));
    let mut out = String::new();
    for (mut a, mut b) in pieces {
        while a < b && tokens[a] == Token::Whitespace {
            a += 1;
        }
        while b > a && tokens[b - 1] == Token::Whitespace {
            b -= 1;
        }
        if a >= b {
            return None;
        }
        let piece: String = chars[ends[a]..ends[b]].iter().collect();
        let has_nesting = tokens[a..b].contains(&Token::Delim('&'));
        let text = selector_text(&piece, ns)?;
        if !out.is_empty() {
            out.push_str(", ");
        }
        if !has_nesting {
            out.push_str("& ");
        }
        out.push_str(&text);
        if out.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
    }
    Some(out)
}

pub(crate) fn selector_text(source: &str, ns: &crate::selector::Namespaces) -> Option<String> {
    if source.len() > MAX_RULE_LIST_BYTES {
        return None;
    }
    let tokens = tokenizer::tokenize(source);
    let at = match tokens.first() {
        Some(Token::AtKeyword(n)) => n.to_ascii_lowercase(),
        _ => String::new(),
    };
    let selector = at.is_empty() || at == "scope";
    let query = matches!(at.as_str(), "media" | "container");
    let mut out = String::new();
    let mut space = false;
    let mut attr = false;
    let mut prev: Option<&Token> = None;
    let mut i = 0;
    while i < tokens.len() {
        use Token::*;
        let t = &tokens[i];
        i += 1;
        if t == &Whitespace {
            space = true;
            continue;
        }
        // An unprefixed attribute already means no namespace. Keep the
        // type selector prefix, wildcard namespace and dash-match operator.
        if selector
            && attr
            && prev == Some(&LBracket)
            && *t == Delim('|')
            && matches!(tokens.get(i), Some(Ident(_)))
        {
            continue;
        }
        // A named type prefix whose URI is the default is redundant.
        // Unprefixed attributes never inherit the default namespace.
        if selector
            && !attr
            && let Ident(prefix) = t
            && tokens.get(i) == Some(&Delim('|'))
            && ns.same_as_default(prefix)
        {
            i += 1;
            continue;
        }
        // Omit an explicit universal selector only when the rest of
        // this compound has the same namespace semantics without it.
        if selector && !attr && *t == Delim('*') {
            if ns.same_as_default("*") && tokens.get(i) == Some(&Delim('|')) {
                i += 1;
                continue;
            }
            if prev != Some(&Delim('|'))
                && matches!(
                    tokens.get(i),
                    Some(Delim('.') | Hash { .. } | Colon | LBracket)
                )
            {
                continue;
            }
        }
        // "all and" can be omitted only from an unmodified media
        // type. In particular "not all and" keeps the type.
        if at == "media"
            && matches!(prev, Some(AtKeyword(_) | Comma))
            && matches!(t,Ident(v) if v.eq_ignore_ascii_case("all"))
            && matches!(tokens.get(i..i+3),Some([Whitespace,Ident(v),Whitespace]) if v.eq_ignore_ascii_case("and"))
            && tokens.get(i + 3) == Some(&LParen)
        {
            i += 3;
            continue;
        }
        // A comment can separate a container name from the query
        // without a whitespace token. Do not join the name to a function.
        if at == "container"
            && matches!(prev, Some(Ident(_)))
            && (matches!(t, LParen | Function(_))
                || matches!(t, Ident(v) if v.eq_ignore_ascii_case("not")))
        {
            space = true;
        }
        let combinator = selector && !attr && matches!(t, Delim('>' | '+' | '~'));
        let comparison = query && matches!(t, Delim('>' | '<' | '=' | '/'));
        let equals = comparison && t == &Delim('=') && matches!(prev, Some(Delim('<' | '>')));
        let tight = matches!(t, Comma | RParen | RBracket)
            || matches!(prev, Some(LBracket | Function(_) | LParen))
            || attr
                && (matches!(prev, Some(Delim('=')))
                    || matches!(t, Delim('=' | '~' | '|' | '$' | '^' | '*')))
            || equals;
        if !out.is_empty() && !tight && (space || combinator || comparison) {
            out.push(' ');
        }
        space = combinator || comparison || t == &Comma || query && t == &Colon;
        match t {
            AtKeyword(name) => {
                out.push('@');
                out.push_str(&ident(&name.to_ascii_lowercase()));
                space = true;
            }
            Ident(v) if at == "page" && matches!(prev, Some(Colon)) => {
                out.push_str(&ident(&v.to_ascii_lowercase()))
            }
            Ident(v)
                if at == "container"
                    && matches!(v.to_ascii_lowercase().as_str(), "and" | "or" | "not") =>
            {
                out.push_str(&v.to_ascii_lowercase())
            }
            Ident(v)
                if at == "container"
                    && matches!(prev, Some(LParen))
                    && matches!(
                        v.to_ascii_lowercase().as_str(),
                        "width"
                            | "height"
                            | "inline-size"
                            | "block-size"
                            | "orientation"
                            | "aspect-ratio"
                    ) =>
            {
                out.push_str(&v.to_ascii_lowercase())
            }
            Ident(v) if at == "media" && !v.starts_with("--") => {
                out.push_str(&ident(&v.to_ascii_lowercase()))
            }
            Ident(v) if attr && matches!(prev, Some(Delim('='))) => out.push_str(&string(v)),
            Ident(v) => out.push_str(&ident(v)),
            Colon
                if selector
                    && !matches!(prev, Some(Colon))
                    && matches!(tokens.get(i),Some(Ident(v)) if matches!(v.to_ascii_lowercase().as_str(),"before"|"after"|"first-line"|"first-letter")) =>
            {
                out.push_str("::")
            }
            Hash { value, .. } if selector => {
                out.push('#');
                out.push_str(&ident(value));
            }
            String(v) if at == "keyframes" => out.push_str(&crate::serialize_keyframes_name(v)?),
            Function(name)
                if selector
                    && matches!(
                        name.to_ascii_lowercase().as_str(),
                        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type"
                    ) =>
            {
                out.push_str(&name.to_ascii_lowercase());
                out.push('(');
                let mut end = i;
                while matches!(
                    tokens.get(end),
                    Some(
                        Whitespace | Ident(_) | Delim('+' | '-') | Number { .. } | Dimension { .. }
                    )
                ) && !matches!(&tokens[end],Ident(s) if s.eq_ignore_ascii_case("of"))
                {
                    end += 1;
                }
                if let Some((a, b)) = parse_an_plus_b(&tokens[i..end]) {
                    out.push_str(&nth(a, b));
                    i = end;
                    space = true;
                    prev = None;
                    continue;
                }
            }
            LBracket => {
                attr = true;
                out.push('[');
            }
            RBracket => {
                attr = false;
                out.push(']');
            }
            _ => token_text(&mut out, t, query),
        }
        if out.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        prev = Some(t);
    }
    if at == "media" && out == "@media" {
        out.push(' ');
    }
    (out.len() <= MAX_RULE_LIST_BYTES).then_some(out)
}

// Keep small nonzero values and avoid expanding e.g. 1e300 to 301 digits.
fn numeric(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if (1e-6..1e21).contains(&v.abs()) {
        return v.to_string();
    }
    let exp = format!("{v:e}");
    let (a, b) = exp.split_once('e').unwrap_or((&exp, "0"));
    format!("{a}e{:+03}", b.parse::<i32>().unwrap_or(0))
}

fn token_text(out: &mut String, t: &Token, units: bool) {
    use Token::*;
    match t {
        Ident(v) => out.push_str(&ident(v)),
        Function(v) => {
            out.push_str(&ident(v));
            out.push('(');
        }
        String(v) => out.push_str(&string(v)),
        Url(v) => {
            out.push_str("url(");
            out.push_str(&string(v));
            out.push(')');
        }
        Number { value, .. } => out.push_str(&numeric(*value)),
        Percentage(v) => {
            out.push_str(&numeric(*v));
            out.push('%');
        }
        Dimension { value, unit, .. } => {
            out.push_str(&numeric(*value));
            if units {
                out.push_str(&ident(&unit.to_ascii_lowercase()));
            } else {
                out.push_str(&ident(unit));
            }
        }
        Delim(c) => out.push(*c),
        _ => out.push_str(&crate::computed_value::tokens_text(std::slice::from_ref(t))),
    }
}

fn length(name: &str) -> bool {
    matches!(
        name,
        "width"
            | "min-width"
            | "max-width"
            | "height"
            | "min-height"
            | "max-height"
            | "left"
            | "right"
            | "top"
            | "bottom"
            | "inline-size"
            | "block-size"
            | "font-size"
            | "text-indent"
            | "letter-spacing"
            | "word-spacing"
            | "outline-width"
            | "gap"
            | "row-gap"
            | "column-gap"
            | "margin"
            | "size"
            | "bleed"
            | "padding"
            | "inset"
            | "border"
            | "border-width"
            | "border-radius"
    ) || name.starts_with("margin-")
        || name.starts_with("padding-")
        || name.starts_with("inset-")
        || name.starts_with("border-") && name.ends_with("-width")
}

fn value(name: &str, source: &str) -> Option<String> {
    // A comment preceding the first token is outside the value. Keep
    // comments separating tokens inside a custom property.
    let mut source = source;
    while let Some((_, tail)) = source.strip_prefix("/*").and_then(|s| s.split_once("*/")) {
        source = tail.trim_start_matches(|c: char| c.is_ascii_whitespace());
    }
    if name.starts_with("--") || matches!(name, "initial-value" | "unicode-range") {
        return Some(source.to_owned());
    }
    let tokens = tokenizer::tokenize(source);
    if tokens.iter().any(|t|matches!(t,Token::Function(n) if n.eq_ignore_ascii_case("var") || n.eq_ignore_ascii_case("env"))) {
        return Some(source.to_owned());
    }
    let is_color =
        matches!(name, "color" | "background" | "fill" | "stroke") || name.ends_with("-color");
    if is_color
        && matches!(
            tokens.first(),
            Some(Token::Hash { .. } | Token::Function(_))
        )
        && let Some(ColorValue::Color(c)) = parse_single_color(&tokens)
    {
        return Some(color(c));
    }
    let keyword = is_color
        || matches!(
            name,
            "size"
                | "display"
                | "float"
                | "position"
                | "visibility"
                | "overflow"
                | "font-style"
                | "font-weight"
                | "box-sizing"
                | "text-align"
                | "inherits"
        );
    let mut out = String::new();
    let mut space = false;
    let mut depth = 0usize;
    for t in &tokens {
        use Token::*;
        if t == &Whitespace {
            space = true;
            continue;
        }
        if space && !out.is_empty() && !matches!(t, Comma | RParen) && !out.ends_with('(') {
            out.push(' ');
        }
        match t {
            Ident(v) if depth == 0 && keyword && !v.starts_with("--") => {
                out.push_str(&ident(&v.to_ascii_lowercase()))
            }
            Number { value: 0.0, .. } if depth == 0 && length(name) => out.push_str("0px"),
            _ => token_text(&mut out, t, true),
        }
        if parser::opens_block(t) {
            depth += 1;
        }
        if matches!(t, RParen | RBrace | RBracket) {
            depth = depth.saturating_sub(1);
        }
        space = t == &Comma;
        if out.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
    }
    // Compress only a list of simple components. Spaces in a function
    // are not separators of the shorthand.
    if matches!(
        name,
        "margin" | "padding" | "inset" | "border-width" | "border-style" | "border-color"
    ) && !out.contains(['(', '\\', '"', ','])
    {
        let mut parts = out.split_ascii_whitespace().collect::<Vec<_>>();
        if parts.len() == 4 && parts[1] == parts[3] {
            parts.pop();
        }
        if parts.len() == 3 && parts[0] == parts[2] {
            parts.pop();
        }
        if parts.len() == 2 && parts[0] == parts[1] {
            parts.pop();
        }
        return Some(parts.join(" "));
    }
    Some(out)
}

fn descriptor(kind: CssomBlock, name: &str) -> bool {
    match kind {
        CssomBlock::Page => matches!(name, "size" | "page-orientation" | "marks" | "bleed"),
        CssomBlock::FontFace => matches!(
            name,
            "font-family"
                | "src"
                | "font-display"
                | "font-weight"
                | "font-style"
                | "font-stretch"
                | "unicode-range"
                | "font-feature-settings"
                | "font-variation-settings"
                | "font-variant"
                | "size-adjust"
                | "ascent-override"
                | "descent-override"
                | "line-gap-override"
        ),
        CssomBlock::Property => matches!(name, "syntax" | "inherits" | "initial-value"),
        _ => false,
    }
}

impl CssomBlock {
    fn entry(
        self,
        tokens: &[Token],
        ends: &[usize],
        chars: &[char],
        quirks: bool,
    ) -> Option<Entry> {
        let Token::Ident(n) = tokens.first()? else {
            return None;
        };
        let name = n.to_ascii_lowercase();
        if !descriptor(self, &name) {
            if matches!(self, Self::Property | Self::FontFace) {
                return None;
            }
            let entry = parse_entry(tokens, ends, chars, quirks && self == Self::Style)?;
            return (self != Self::Keyframe || !entry.important).then_some(entry);
        }
        let colon = 1 + tokens[1..]
            .iter()
            .take_while(|t| **t == Token::Whitespace)
            .count();
        if tokens.get(colon) != Some(&Token::Colon) {
            return None;
        }
        let v = trim_whitespace(&tokens[colon + 1..]);
        if v.is_empty()
            || v.iter()
                .any(|t| matches!(t, Token::BadUrl | Token::BadString | Token::Delim('!')))
        {
            return None;
        }
        let value = chars[ends[colon]..*ends.last()?]
            .iter()
            .collect::<String>()
            .trim()
            .to_owned();
        Some(Entry {
            wide: false,
            sets: Default::default(),
            name,
            value,
            important: false,
        })
    }

    // Expose the same validated and formatted property to the editable
    // page block without losing the source order of its shorthands.
    pub(crate) fn page_entry(
        tokens: &[Token],
        ends: &[usize],
        chars: &[char],
    ) -> Option<(String, String, bool)> {
        let e = Self::Page.entry(tokens, ends, chars, false)?;
        let text = value(&e.name, &e.value)?;
        Some((e.name, text, e.important))
    }

    /// The winning declarations in CSSOM source order, or the value of
    /// one descriptor. The latter uses the very same token boundaries,
    /// including when a quoted URL contains semicolons.
    /// `quirks`: in a document in quirks mode.
    pub fn serialize(self, source: &str, property: Option<&str>, quirks: bool) -> Option<String> {
        if self == Self::Page {
            let style = crate::PageStyle::parse(source)?;
            return match property {
                Some(key) => Some(style.value(key)),
                None => style.css_text(),
            };
        }
        if source.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        let mut ends = Vec::new();
        let (tokens, chars) = tokenizer::tokenize_with_ends(source, |end| ends.push(end));
        let mut winners = HashMap::<String, (usize, Entry)>::new();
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
            if let Some(e) = self.entry(&tokens[i..end], &ends[i..end], &chars, quirks)
                && (e.important || winners.get(&e.name).is_none_or(|(_, old)| !old.important))
            {
                winners.insert(e.name.clone(), (i, e));
                if winners.len() > MAX_DECLARATIONS {
                    return None;
                }
            }
            i = end + 1;
        }
        if let Some(name) = property {
            return match winners.get(&name.to_ascii_lowercase()) {
                None => Some(String::new()),
                Some((_, e)) => value(&e.name, &e.value),
            };
        }
        let mut entries: Vec<_> = winners.into_values().collect();
        entries.sort_unstable_by_key(|(i, e)| (e.important, *i));
        let mut out = String::new();
        for (_, e) in entries {
            if !out.is_empty() {
                out.push(' ');
            }
            write_name(&mut out, &e.name);
            out.push_str(": ");
            out.push_str(&value(&e.name, &e.value)?);
            if e.important {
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
    fn selector_punctuation_is_scoped_to_its_grammar() {
        for (src, want) in [
            (
                r".a\,b > i:nth-child(odd of .a,.b)",
                r".a\,b > i:nth-child(2n+1 of .a, .b)",
            ),
            (
                r#"[a~=x i]:not([b="a,b>c"]) + span:after"#,
                r#"[a~="x" i]:not([b="a,b>c"]) + span::after"#,
            ),
            (
                "@media all and (min-width:400px),print",
                "@media (min-width: 400px), print",
            ),
            ("@media not all and (Color)", "@media not all and (color)"),
            ("@media", "@media "),
            (
                ":nth-of-type(-1n + 5),:has(>b,+c)",
                ":nth-of-type(-n+5), :has(> b, + c)",
            ),
        ] {
            assert_eq!(cssom_prelude(src).as_deref(), Some(want), "{src}");
        }
    }

    #[test]
    fn specified_values_and_descriptor_boundaries() {
        let style = CssomBlock::Style;
        let src = "color:navy!important; color:red; --Foo: /**/A/**/B; margin:0 auto 0 auto; opacity:.2; width:4PX; opacity:.5";
        assert_eq!(
            style.serialize(src, None, false).unwrap(),
            "--Foo: A/**/B; margin: 0px auto; width: 4px; opacity: 0.5; color: navy !important;"
        );
        assert_eq!(
            CssomBlock::FontFace
                .serialize(
                    "src:url('a;b'); font-family: A;src: local('A;B'),url(x)",
                    Some("SRC"),
                    false
                )
                .unwrap(),
            r#"local("A;B"), url("x")"#
        );
        assert_eq!(
            CssomBlock::Keyframe
                .serialize("color:red!important;opacity:.5", None, false)
                .unwrap(),
            "opacity: 0.5;"
        );
        assert_eq!(
            style
                .serialize("margin-left:var(--x,  1px);opacity:1e-8", None, false)
                .unwrap(),
            "margin-left: var(--x,  1px); opacity: 1e-08;"
        );
    }

    #[test]
    fn quirks_mode_reads_lengths_without_units() {
        let src = "width:50;color:abc";
        let text = |kind: CssomBlock, quirks| kind.serialize(src, None, quirks).unwrap();
        assert_eq!(text(CssomBlock::Style, false), "");
        assert_eq!(text(CssomBlock::Keyframe, true), "");
        assert_eq!(text(CssomBlock::Page, true), "");
        assert_eq!(
            text(CssomBlock::Style, true),
            "width: 50px; color: rgb(170, 187, 204);"
        );
    }

    #[test]
    fn caps_include_the_formatted_output() {
        let oversized = "a,".repeat(MAX_RULE_LIST_BYTES / 2 + 1);
        assert!(cssom_prelude(&oversized).is_none());
        let properties = (0..=MAX_DECLARATIONS)
            .map(|i| format!("--x{i}:a;"))
            .collect::<String>();
        assert!(
            CssomBlock::Style
                .serialize(&properties, None, false)
                .is_none()
        );
        let expanded = format!("content:'{}'", r#""""#.repeat(MAX_RULE_LIST_BYTES / 3));
        assert!(
            CssomBlock::Style
                .serialize(&expanded, None, false)
                .is_none()
        );
    }
}
