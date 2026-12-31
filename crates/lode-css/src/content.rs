//! Generated content values (CSS Generated Content 3 §2, CSS Lists 3 §4, CSS Content 3 §3):
//! the `content` item list, the counter properties (`counter-reset`, `counter-increment`,
//! `counter-set`) and `quotes`. Only the syntax lives here; counters and quotes are evaluated
//! in document order by box generation (see `lode-layout`'s `counters` module).
//!
//! Limits: at most [`MAX_CONTENT_ITEMS`] items in a `content` value, [`MAX_COUNTER_ENTRIES`]
//! entries in a counter property and [`MAX_QUOTE_PAIRS`] pairs of at most [`MAX_QUOTE_BYTES`]
//! bytes per string in `quotes`; a longer value makes the declaration invalid. Each gradient
//! image in `content` is bounded by the gradient parser's caps (at most
//! [`MAX_GRADIENT_STOPS`](crate::MAX_GRADIENT_STOPS) stops and the shared calculation limits).

use std::sync::Arc;

use crate::ListStyleType;
use crate::counter_style::parse_list_style_type_token;
use crate::gradient::SpecGradient;
use crate::parser::skip_block;
use crate::properties::MAX_CONTENT_BYTES;
use crate::tokenizer::Token;

/// Most items of one `content` value.
pub const MAX_CONTENT_ITEMS: usize = 64;
/// Most `<counter-name> <integer>` entries of one counter property.
pub const MAX_COUNTER_ENTRIES: usize = 64;
/// Most `<string> <string>` pairs of `quotes`.
pub const MAX_QUOTE_PAIRS: usize = 16;
/// Longest string of `quotes` (and the separator of `counters()`) in bytes.
pub const MAX_QUOTE_BYTES: usize = 256;

/// One item of a `content` value.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentItem {
    /// An image in generated content.
    Image(Arc<str>),
    /// An `image-set()` in generated content.
    ImageSet(Arc<crate::ImageSet>),
    /// A gradient image in generated content (CSS Generated Content 3 §2, CSS Images 3 §3):
    /// computed stops and geometry, shared by reference count. An element or anonymous inline
    /// image showing it is a replaced box of the default object size (300 x 150 CSS px) when
    /// no size is given.
    Gradient(Arc<crate::Gradient>),
    /// A string (adjacent strings are merged; at most [`MAX_CONTENT_BYTES`] in total).
    Text(Arc<str>),
    /// `counter(name, style)`: the innermost counter of that name.
    Counter {
        name: Arc<str>,
        style: ListStyleType,
    },
    /// `counters(name, "sep", style)`: all counters of that name, outermost first.
    Counters {
        name: Arc<str>,
        separator: Arc<str>,
        style: ListStyleType,
    },
    /// `attr(name)` (the string form): the attribute of the originating element, or `""`.
    Attr(Arc<str>),
    OpenQuote,
    CloseQuote,
    NoOpenQuote,
    NoCloseQuote,
}

/// One item of a specified (parsed) `content` value. `image-set()` choices and gradients are
/// resolved at computed-value time, when lengths, `currentcolor`, `light-dark()` and the device
/// pixel ratio are known.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecContentItem {
    Image(Arc<str>),
    ImageSet(Arc<crate::ImageSet>),
    Gradient(SpecGradient),
    Text(Arc<str>),
    Counter {
        name: Arc<str>,
        style: ListStyleType,
    },
    Counters {
        name: Arc<str>,
        separator: Arc<str>,
        style: ListStyleType,
    },
    Attr(Arc<str>),
    OpenQuote,
    CloseQuote,
    NoOpenQuote,
    NoCloseQuote,
}

/// One entry of `counter-reset`, `counter-increment` or `counter-set`: a counter name, an
/// optional integer and whether it is a `reversed()` entry of `counter-reset` (CSS Lists 3
/// §4.1). The integer defaults per property: 0 for `counter-reset` and `counter-set`, 1 for
/// `counter-increment`; a `reversed()` entry without one has no starting value (`None`) and its
/// value is calculated at layout time.
#[derive(Clone, Debug, PartialEq)]
pub struct CounterOp {
    pub name: Arc<str>,
    pub value: Option<i32>,
    pub reversed: bool,
}

/// A specified counter entry: its integer may be a math function over relative units, resolved
/// at computed-value time.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecCounterOp {
    pub name: Arc<str>,
    pub value: Option<crate::values::SpecNumber>,
    pub reversed: bool,
}

/// The computed `quotes` (inherited).
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Quotes {
    /// `auto`: the English quotation marks, `“ ”` then `‘ ’` (the language is not consulted).
    #[default]
    Auto,
    /// `none`: `open-quote` and `close-quote` generate nothing (they still nest).
    None,
    /// Pairs by nesting depth; deeper levels reuse the last pair. Never empty.
    Pairs(Arc<[(Arc<str>, Arc<str>)]>),
}

impl Quotes {
    /// The (open, close) pair for nesting `depth` (0 is outermost); `None` for `quotes: none`.
    pub fn pair(&self, depth: usize) -> Option<(&str, &str)> {
        const EN: [(&str, &str); 2] = [("\u{201C}", "\u{201D}"), ("\u{2018}", "\u{2019}")];
        match self {
            Quotes::None => None,
            Quotes::Auto => Some(EN[depth.min(EN.len() - 1)]),
            Quotes::Pairs(p) => p
                .get(depth.min(p.len().saturating_sub(1)))
                .map(|(o, c)| (&**o, &**c)),
        }
    }
}

/// CSS-wide keywords, `none` and `default` are not valid counter names (CSS Lists 3 §4.1).
fn counter_name(t: &Token) -> Option<Arc<str>> {
    let Token::Ident(s) = t else { return None };
    let l = s.to_ascii_lowercase();
    if matches!(
        l.as_str(),
        "none" | "inherit" | "initial" | "unset" | "default" | "revert" | "revert-layer"
    ) {
        return None;
    }
    Some(Arc::from(s.as_str()))
}

/// `counter-reset` (`allow_reversed`): `none | [<name> <integer>? | reversed(<name>)
/// <integer>?]+`; `counter-increment` / `counter-set`: `none | [<name> <integer>?]+`.
/// `default` is the integer of an entry without one. Out-of-range integers saturate. A
/// `reversed(<name>)` entry without an integer has `value: None` (its starting value is
/// calculated at layout time, CSS Lists 3 §4.4.2).
pub(crate) fn parse_counter_ops(
    toks: &[Token],
    default: i32,
    allow_reversed: bool,
) -> Option<Vec<SpecCounterOp>> {
    if let [Token::Ident(k)] = toks
        && k.eq_ignore_ascii_case("none")
    {
        return Some(Vec::new());
    }
    let parts = crate::values::components(toks)?;
    if parts.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let part = parts[i];
        let (name, reversed) = match part {
            [Token::Ident(_)] => (counter_name(&part[0])?, false),
            [Token::Function(f), .., Token::RParen] => {
                if !allow_reversed || !f.eq_ignore_ascii_case("reversed") {
                    return None;
                }
                let inner = &part[1..part.len() - 1];
                let [Token::Ident(_)] = inner else {
                    return None;
                };
                (counter_name(&inner[0])?, true)
            }
            _ => return None,
        };
        i += 1;
        let mut value = if reversed {
            None
        } else {
            Some(crate::values::SpecNumber::Known(f64::from(default)))
        };
        if let Some(next) = parts.get(i) {
            match next {
                [
                    Token::Number {
                        value: v,
                        is_int: true,
                    },
                ] => {
                    value = Some(crate::values::SpecNumber::Known(
                        v.clamp(f64::from(i32::MIN), f64::from(i32::MAX)),
                    ));
                    i += 1;
                }
                [Token::Function(_), ..] => {
                    if let Some(n) = crate::values::SpecNumber::from_math(next) {
                        value = Some(n);
                        i += 1;
                    }
                }
                _ => {}
            }
        }
        if out.len() == MAX_COUNTER_ENTRIES {
            return None;
        }
        out.push(SpecCounterOp {
            name,
            value,
            reversed,
        });
    }
    (!out.is_empty()).then_some(out)
}

/// `quotes`: `auto | none | [<string> <string>]+`.
pub(crate) fn parse_quotes(toks: &[Token]) -> Option<Quotes> {
    if let [Token::Ident(k)] = toks {
        return match k.to_ascii_lowercase().as_str() {
            "auto" => Some(Quotes::Auto),
            "none" => Some(Quotes::None),
            _ => None,
        };
    }
    if toks.is_empty() || !toks.len().is_multiple_of(2) || toks.len() / 2 > MAX_QUOTE_PAIRS {
        return None;
    }
    let mut pairs = Vec::new();
    for p in toks.chunks(2) {
        let (Token::String(o), Token::String(c)) = (&p[0], &p[1]) else {
            return None;
        };
        if o.len() > MAX_QUOTE_BYTES || c.len() > MAX_QUOTE_BYTES {
            return None;
        }
        pairs.push((Arc::from(o.as_str()), Arc::from(c.as_str())));
    }
    Some(Quotes::Pairs(pairs.into()))
}

fn push_text(items: &mut Vec<SpecContentItem>, used: &mut usize, s: &str) {
    let room = MAX_CONTENT_BYTES - *used;
    let mut cut = s.len().min(room);
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    *used += cut;
    if let Some(SpecContentItem::Text(prev)) = items.last_mut() {
        let mut t = String::with_capacity(prev.len() + cut);
        t.push_str(prev);
        t.push_str(&s[..cut]);
        *prev = Arc::from(t);
    } else {
        items.push(SpecContentItem::Text(Arc::from(&s[..cut])));
    }
}

/// The optional `, <counter-style>` of `counter()` / `counters()`: `none`, a counter style
/// name or a `symbols()` function (`decimal` when absent; an unknown name renders as
/// `decimal`).
fn style_arg(arg: &[Token]) -> Option<ListStyleType> {
    match arg {
        [] => Some(ListStyleType::Decimal),
        [Token::Comma, t @ Token::Ident(_)] => parse_list_style_type_token(t, false),
        [Token::Comma, Token::Function(f), ..] if f.eq_ignore_ascii_case("symbols") => {
            crate::counter_style::parse_symbols_function(&arg[1..])
        }
        _ => None,
    }
}

/// The gradient call at `toks[i]` and the index after it, when it is one.
fn gradient_at(toks: &[Token], i: usize) -> Option<(SpecGradient, usize)> {
    let Token::Function(name) = toks.get(i)? else {
        return None;
    };
    if !crate::gradient::is_gradient_function(name) {
        return None;
    }
    crate::gradient::parse_gradient_call(toks, i)
}

/// The function item at `toks[i]` (a `Token::Function`) and the index after it.
fn parse_function(toks: &[Token], i: usize) -> Option<(SpecContentItem, usize)> {
    let Token::Function(f) = &toks[i] else {
        return None;
    };
    let (end, closed) = skip_block(toks, i);
    if !closed {
        return None;
    }
    let inner = &toks[i + 1..end - 1];
    let item = match (f.to_ascii_lowercase().as_str(), inner) {
        ("counter", [name, rest @ ..]) => SpecContentItem::Counter {
            name: counter_name(name)?,
            style: style_arg(rest)?,
        },
        ("counters", [name, Token::Comma, Token::String(sep), rest @ ..]) => {
            if sep.len() > MAX_QUOTE_BYTES {
                return None;
            }
            SpecContentItem::Counters {
                name: counter_name(name)?,
                separator: Arc::from(sep.as_str()),
                style: style_arg(rest)?,
            }
        }
        ("attr", [Token::Ident(n)]) => SpecContentItem::Attr(Arc::from(n.to_ascii_lowercase())),
        _ => return None,
    };
    Some((item, end))
}

/// `content` (CSS Generated Content 3 §2): `normal` (`Some(None)`), `none` (`Some` of an empty
/// list: no box, and no marker for `::marker`) or one or more of
/// strings, `url()`, `image-set()`, gradients (`<image>`, CSS Images 3 §3), `counter()`,
/// `counters()`, `attr()` (name only) and the quote keywords, then the alternative text after a
/// `/`, which is checked and dropped. Typed attributes and fallbacks have already been
/// substituted here.
pub(crate) fn parse_content(toks: &[Token]) -> Option<Option<Arc<[SpecContentItem]>>> {
    if let [Token::Ident(k)] = toks {
        match k.to_ascii_lowercase().as_str() {
            "normal" => return Some(None),
            "none" => return Some(Some(Arc::from([]))),
            _ => {}
        }
    }
    let mut items: Vec<SpecContentItem> = Vec::new();
    let mut used = 0usize;
    // The bytes of the image URLs, which share one budget.
    let mut urls = 0usize;
    let mut i = 0;
    while i < toks.len() {
        let image = if let Some((url, end)) = crate::background::url_at(toks, i) {
            Some((url.len(), SpecContentItem::Image(url.into()), end))
        } else if let Some((set, end)) = crate::image_set::parse_image_set_call(toks, i) {
            Some((set.bytes(), SpecContentItem::ImageSet(Arc::new(set)), end))
        } else {
            gradient_at(toks, i).map(|(g, end)| (0, SpecContentItem::Gradient(g), end))
        };
        if let Some((bytes, item, end)) = image {
            urls = urls.saturating_add(bytes);
            if urls > MAX_CONTENT_BYTES || items.len() == MAX_CONTENT_ITEMS {
                return None;
            }
            items.push(item);
            i = end;
            continue;
        }
        match &toks[i] {
            Token::String(s) => {
                push_text(&mut items, &mut used, s);
                i += 1;
            }
            Token::Ident(k) => {
                items.push(match k.to_ascii_lowercase().as_str() {
                    "open-quote" => SpecContentItem::OpenQuote,
                    "close-quote" => SpecContentItem::CloseQuote,
                    "no-open-quote" => SpecContentItem::NoOpenQuote,
                    "no-close-quote" => SpecContentItem::NoCloseQuote,
                    _ => return None,
                });
                i += 1;
            }
            Token::Function(_) => {
                let (item, next) = parse_function(toks, i)?;
                items.push(item);
                i = next;
            }
            Token::Delim('/') if !items.is_empty() && !toks[i + 1..].contains(&toks[i]) => {
                let alt = parse_content(&toks[i + 1..])??;
                let text = |item: &SpecContentItem| {
                    matches!(
                        item,
                        SpecContentItem::Text(_)
                            | SpecContentItem::Attr(_)
                            | SpecContentItem::Counter { .. }
                            | SpecContentItem::Counters { .. }
                    )
                };
                if alt.is_empty() || !alt.iter().all(text) {
                    return None;
                }
                break;
            }
            _ => return None,
        }
        if items.len() > MAX_CONTENT_ITEMS {
            return None;
        }
    }
    (!items.is_empty()).then(|| Some(items.into()))
}
