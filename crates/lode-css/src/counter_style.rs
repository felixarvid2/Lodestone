//! CSS Counter Styles 3: the `@counter-style` rule, the predefined counter styles of §6 and §7,
//! the anonymous `symbols()` counter style of §4 and the algorithms of §3.1 (`cyclic`, `fixed`,
//! `symbolic`, `alphabetic`, `numeric`, `additive`, `extends`) with `negative`, `prefix`,
//! `suffix`, `range`, `pad` and `fallback`.
//!
//! The predefined styles are built-in rules in a Rust table ([`builtin_rules`]); they run through
//! the same code as author rules. A [`CounterStyles`] registry holds the author rules of a
//! document (later rules with the same name replace earlier ones, UA sheet first) and falls back
//! to the table for names it does not define.
//!
//! The complex longhand East Asian styles of §7.1 use the extended-range algorithm of §7.1.2
//! (range ±(10^16 − 1), `cjk-decimal` outside) with the legacy names of §7.1
//! (`japanese-informal`, `korean-hangul-formal`, `korean-hanja-informal`,
//! `simp-chinese-informal`, `trad-chinese-informal`) and the current names and aliases
//! (`japanese`, `korean-hangul`, `korean-hanja`, `simp-chinese`, `trad-chinese`,
//! `cjk-ideographic`). The Korean styles space their groups as §7.1.2 specifies.
//!
//! The predefined `ethiopic-numeric` style of §7.2 is its own custom algorithm over the range
//! 1 to infinity with the suffix `"/ "`; zero and negative values use the `decimal` fallback.
//!
//! Deviations, all deliberate:
//! - Additional styles such as `lower-hexadecimal` are not defined: they are unknown names and
//!   render as `decimal`.
//! - `speak-as` is parsed (an invalid value is dropped) and ignored. Images (`url()` symbols)
//!   are not supported: a descriptor or a `symbols()` function with an image is invalid.
//! - `symbols()` accepts `<string>` symbols only (`<custom-ident>` is not in its grammar and
//!   `<image>` is not supported); it is accepted in `list-style-type`, `list-style`, `counter()`
//!   and `counters()` (§5).
//! - Pad lengths count `char`s, not grapheme clusters, and not the `negative` sign (the sign is
//!   added outside the padding: `decimal-leading-zero` gives `-03`).
//! - `@counter-style` inside `@media` follows the media query; `@layer` order is ignored (source
//!   order decides); `@supports` is evaluated at parse time like for style rules.
//! - An `extends` cycle, an `extends` chain deeper than [`MAX_EXTENDS_DEPTH`] or an unknown
//!   `extends` target makes the affected styles extend `decimal`.
//! - `lower-latin` / `upper-latin` in `list-style-type` and `counter()` are the same value as
//!   `lower-alpha` / `upper-alpha`, so an author rule named `lower-latin` is not used for them.
//!
//! Limits (see `docs/SECURITY_MODEL.md`): [`MAX_COUNTER_STYLE_RULES`] rules per stylesheet and
//! [`MAX_COUNTER_STYLES_TOTAL`] in the registry, [`MAX_COUNTER_SYMBOLS`] symbols or additive
//! tuples per rule, [`MAX_SYMBOL_BYTES`] per symbol, [`MAX_RANGES`] ranges, [`MAX_PAD`] pad
//! length, [`MAX_EXTENDS_DEPTH`] for `extends` and `fallback` chains, and
//! [`MAX_REPRESENTATION_SYMBOLS`] symbols in an additive or symbolic representation (a value that
//! needs more is out of the style's reach and uses the fallback).

mod cssom;
pub use cssom::CounterRuleText;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::parser::{find_semicolon, skip_block};
use crate::tokenizer::Token;
use crate::{ListStyleType, Stylesheet, Viewport};

/// `@counter-style` rules kept per stylesheet; later ones are dropped with one diagnostic.
pub const MAX_COUNTER_STYLE_RULES: usize = 256;
/// Author counter styles in one registry (all stylesheets of a document).
pub const MAX_COUNTER_STYLES_TOTAL: usize = 1024;
/// Symbols (or additive tuples) in one rule; more makes the descriptor invalid.
pub const MAX_COUNTER_SYMBOLS: usize = 256;
/// Longest symbol, in bytes; a longer one makes the descriptor invalid.
pub const MAX_SYMBOL_BYTES: usize = 64;
/// Ranges in a `range` descriptor.
pub const MAX_RANGES: usize = 16;
/// Largest `pad` length; a larger one makes the descriptor invalid.
pub const MAX_PAD: u32 = 64;
/// Longest `extends` chain followed, and longest `fallback` chain.
pub const MAX_EXTENDS_DEPTH: usize = 16;
/// Most symbols of one additive or symbolic representation (a value needing more falls back).
pub const MAX_REPRESENTATION_SYMBOLS: usize = 512;

/// Names an author may not define (CSS Counter Styles 3 §3); `none` and the CSS-wide keywords
/// are not valid names at all.
const PROTECTED: [&str; 6] = [
    "decimal",
    "disc",
    "square",
    "circle",
    "disclosure-open",
    "disclosure-closed",
];

/// The complex longhand East Asian counter styles of CSS Counter Styles 3 §7.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComplexStyle {
    JapaneseInformal,
    JapaneseFormal,
    KoreanHangulFormal,
    KoreanHanjaInformal,
    KoreanHanjaFormal,
    SimpChineseInformal,
    SimpChineseFormal,
    TradChineseInformal,
    TradChineseFormal,
}

/// The algorithm of a counter style (`system`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum System {
    Cyclic,
    Numeric,
    Alphabetic,
    Symbolic,
    Additive,
    /// `fixed <integer>?`: the value of the first symbol (1 by default).
    Fixed(i32),
    /// `extends <counter-style-name>`.
    Extends(Arc<str>),
    /// The custom algorithm of a complex predefined East Asian style (§7.1); author rules
    /// cannot select it.
    Complex(ComplexStyle),
    /// The custom algorithm of the predefined `ethiopic-numeric` style (§7.2); author rules
    /// cannot select it.
    EthiopicNumeric,
}

/// An inclusive range; `i64::MIN` / `i64::MAX` stand for `infinite`.
pub type Range = (i64, i64);

/// The `system` keyword of the anonymous `symbols()` function (CSS Counter Styles 3 §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolsSystem {
    Cyclic,
    Symbolic,
    Alphabetic,
    Numeric,
    Fixed,
}

impl SymbolsSystem {
    /// The keyword as it is written and serialized.
    pub fn keyword(self) -> &'static str {
        match self {
            SymbolsSystem::Cyclic => "cyclic",
            SymbolsSystem::Symbolic => "symbolic",
            SymbolsSystem::Alphabetic => "alphabetic",
            SymbolsSystem::Numeric => "numeric",
            SymbolsSystem::Fixed => "fixed",
        }
    }
}

/// An anonymous counter style from `symbols()` (CSS Counter Styles 3 §4): system, prefix `""`,
/// suffix `" "`, range `auto`, fallback `decimal`, negative `"-"`, pad `0 ""`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolsStyle {
    /// The `system` keyword as written; `None` is the initial `symbolic`.
    pub system: Option<SymbolsSystem>,
    /// At least one symbol, at most [`MAX_COUNTER_SYMBOLS`] of at most [`MAX_SYMBOL_BYTES`].
    pub symbols: Arc<[Arc<str>]>,
}

impl SymbolsStyle {
    /// The rule applied by the counter algorithm. `fixed` starts at 1 (§4).
    fn rule(&self) -> CounterStyleRule {
        let system = match self.system.unwrap_or(SymbolsSystem::Symbolic) {
            SymbolsSystem::Cyclic => System::Cyclic,
            SymbolsSystem::Symbolic => System::Symbolic,
            SymbolsSystem::Alphabetic => System::Alphabetic,
            SymbolsSystem::Numeric => System::Numeric,
            SymbolsSystem::Fixed => System::Fixed(1),
        };
        CounterStyleRule {
            name: Arc::from(""),
            system,
            symbols: Some(self.symbols.to_vec()),
            additive: None,
            negative: None,
            // The anonymous prefix (`""`) and suffix (`" "`) are applied by `marker_text`.
            prefix: None,
            suffix: None,
            range: None,
            pad: None,
            fallback: None,
        }
    }
}

/// A parsed `@counter-style` rule. `None` fields are unspecified: the extended style's value, or
/// the default, applies.
#[derive(Clone, Debug, PartialEq)]
pub struct CounterStyleRule {
    pub name: Arc<str>,
    pub system: System,
    pub symbols: Option<Vec<Arc<str>>>,
    /// `(weight, symbol)` in strictly descending weight.
    pub additive: Option<Vec<(u32, Arc<str>)>>,
    pub negative: Option<(Arc<str>, Arc<str>)>,
    pub prefix: Option<Arc<str>>,
    pub suffix: Option<Arc<str>>,
    /// `None` is `auto`.
    pub range: Option<Vec<Range>>,
    pub pad: Option<(u32, Arc<str>)>,
    pub fallback: Option<Arc<str>>,
}

impl CounterStyleRule {
    fn blank(name: &str, system: System) -> Self {
        CounterStyleRule {
            name: Arc::from(name),
            system,
            symbols: None,
            additive: None,
            negative: None,
            prefix: None,
            suffix: None,
            range: None,
            pad: None,
            fallback: None,
        }
    }
}

/// A rule of a stylesheet and the `@media` block it sits in.
#[derive(Clone, Debug)]
pub(crate) struct SheetCounterStyle {
    pub rule: CounterStyleRule,
    pub media: Option<usize>,
}

fn is_wide_keyword(l: &str) -> bool {
    matches!(
        l,
        "inherit" | "initial" | "unset" | "default" | "revert" | "revert-layer"
    )
}

/// The key of a counter style name: predefined names match ASCII case-insensitively (and are
/// stored lowercase), author names are case-sensitive.
pub fn canonical_name(name: &str) -> Arc<str> {
    let l = name.to_ascii_lowercase();
    if builtin_map().contains_key(l.as_str()) {
        Arc::from(l)
    } else {
        Arc::from(name)
    }
}

/// `<counter-style-name>`: a custom identifier that is not `none` (nor a CSS-wide keyword).
pub(crate) fn counter_style_name(t: &Token) -> Option<Arc<str>> {
    let Token::Ident(s) = t else { return None };
    let l = s.to_ascii_lowercase();
    if l == "none" || is_wide_keyword(&l) || s.len() > MAX_SYMBOL_BYTES * 4 {
        return None;
    }
    Some(canonical_name(s))
}

/// The `list-style-type` value for a predefined name or a custom counter style name.
pub(crate) fn style_for_name(name: &str) -> ListStyleType {
    match name {
        "disc" => ListStyleType::Disc,
        "circle" => ListStyleType::Circle,
        "square" => ListStyleType::Square,
        "decimal" => ListStyleType::Decimal,
        "decimal-leading-zero" => ListStyleType::DecimalLeadingZero,
        "lower-alpha" | "lower-latin" => ListStyleType::LowerAlpha,
        "upper-alpha" | "upper-latin" => ListStyleType::UpperAlpha,
        "lower-roman" => ListStyleType::LowerRoman,
        "upper-roman" => ListStyleType::UpperRoman,
        _ => ListStyleType::Named(canonical_name(name)),
    }
}

/// One `list-style-type` token: `none`, a predefined or custom counter style name, or (when
/// `allow_string`) a string marker. CSS-wide keywords are not values here. Unknown names are
/// accepted: they may be defined by an `@counter-style` later, and render as `decimal` otherwise.
pub(crate) fn parse_list_style_type_token(t: &Token, allow_string: bool) -> Option<ListStyleType> {
    match t {
        Token::String(s) if allow_string && s.len() <= crate::properties::MAX_CONTENT_BYTES => {
            Some(ListStyleType::Str(Arc::from(s.as_str())))
        }
        Token::Ident(s) if s.eq_ignore_ascii_case("none") => Some(ListStyleType::None),
        Token::Ident(_) => counter_style_name(t).map(|n| style_for_name(&n)),
        _ => None,
    }
}

/// A whole `list-style-type` value: one token (name, `none` or string) or a complete
/// `symbols()` function.
pub(crate) fn parse_list_style_type(toks: &[Token], allow_string: bool) -> Option<ListStyleType> {
    match toks {
        [t] => parse_list_style_type_token(t, allow_string),
        [Token::Function(_), ..] => parse_symbols_function(toks),
        _ => None,
    }
}

/// `symbols([<symbols-type>]? <string>+)` (CSS Counter Styles 3 §4): a complete token slice
/// starting at the `symbols` function token and ending at its closing parenthesis.
/// `<image>` symbols are not supported and make the function invalid.
pub(crate) fn parse_symbols_function(toks: &[Token]) -> Option<ListStyleType> {
    let Token::Function(name) = toks.first()? else {
        return None;
    };
    if !name.eq_ignore_ascii_case("symbols") {
        return None;
    }
    let (end, closed) = skip_block(toks, 0);
    if !closed || end != toks.len() {
        return None;
    }
    let inner = &toks[1..end - 1];
    if inner.is_empty() {
        return None;
    }
    let mut system = None;
    let mut symbols: Vec<Arc<str>> = Vec::new();
    for (i, t) in inner.iter().enumerate() {
        if i == 0
            && let Token::Ident(k) = t
            && let Some(sy) = symbols_system(k)
        {
            system = Some(sy);
            continue;
        }
        let Token::String(s) = t else {
            return None;
        };
        if s.len() > MAX_SYMBOL_BYTES || symbols.len() >= MAX_COUNTER_SYMBOLS {
            return None;
        }
        symbols.push(Arc::from(s.as_str()));
    }
    if symbols.is_empty() {
        return None;
    }
    if matches!(
        system.unwrap_or(SymbolsSystem::Symbolic),
        SymbolsSystem::Alphabetic | SymbolsSystem::Numeric
    ) && symbols.len() < 2
    {
        return None;
    }
    Some(ListStyleType::Symbols(Arc::new(SymbolsStyle {
        system,
        symbols: Arc::from(symbols),
    })))
}

fn symbols_system(k: &str) -> Option<SymbolsSystem> {
    match k.to_ascii_lowercase().as_str() {
        "cyclic" => Some(SymbolsSystem::Cyclic),
        "symbolic" => Some(SymbolsSystem::Symbolic),
        "alphabetic" => Some(SymbolsSystem::Alphabetic),
        "numeric" => Some(SymbolsSystem::Numeric),
        "fixed" => Some(SymbolsSystem::Fixed),
        _ => None,
    }
}

// ---------- parsing ----------

fn symbol(t: &Token) -> Option<Arc<str>> {
    match t {
        Token::String(s) if s.len() <= MAX_SYMBOL_BYTES => Some(Arc::from(s.as_str())),
        Token::Ident(s)
            if s.len() <= MAX_SYMBOL_BYTES && !is_wide_keyword(&s.to_ascii_lowercase()) =>
        {
            Some(Arc::from(s.as_str()))
        }
        _ => None,
    }
}

fn int(t: &Token) -> Option<i32> {
    match t {
        Token::Number {
            value,
            is_int: true,
        } if *value >= f64::from(i32::MIN) && *value <= f64::from(i32::MAX) => Some(*value as i32),
        _ => None,
    }
}

fn parse_system(v: &[Token]) -> Option<System> {
    let Token::Ident(k) = v.first()? else {
        return None;
    };
    let k = k.to_ascii_lowercase();
    match (k.as_str(), &v[1..]) {
        ("cyclic", []) => Some(System::Cyclic),
        ("numeric", []) => Some(System::Numeric),
        ("alphabetic", []) => Some(System::Alphabetic),
        ("symbolic", []) => Some(System::Symbolic),
        ("additive", []) => Some(System::Additive),
        ("fixed", []) => Some(System::Fixed(1)),
        ("fixed", [n]) => Some(System::Fixed(int(n)?)),
        ("extends", [n]) => Some(System::Extends(counter_style_name(n)?)),
        _ => None,
    }
}

fn parse_symbols(v: &[Token]) -> Option<Vec<Arc<str>>> {
    if v.is_empty() || v.len() > MAX_COUNTER_SYMBOLS {
        return None;
    }
    v.iter().map(symbol).collect()
}

fn parse_additive(v: &[Token]) -> Option<Vec<(u32, Arc<str>)>> {
    let mut out: Vec<(u32, Arc<str>)> = Vec::new();
    for entry in v.split(|t| *t == Token::Comma) {
        let [a, b] = entry else { return None };
        let (w, s) = match (int(a), int(b)) {
            (Some(w), None) => (w, symbol(b)?),
            (None, Some(w)) => (w, symbol(a)?),
            _ => return None,
        };
        let w = u32::try_from(w).ok()?;
        if out.last().is_some_and(|(prev, _)| *prev <= w) || out.len() >= MAX_COUNTER_SYMBOLS {
            return None;
        }
        out.push((w, s));
    }
    Some(out)
}

fn parse_negative(v: &[Token]) -> Option<(Arc<str>, Arc<str>)> {
    match v {
        [a] => Some((symbol(a)?, Arc::from(""))),
        [a, b] => Some((symbol(a)?, symbol(b)?)),
        _ => None,
    }
}

/// `auto` is `Some(None)`.
fn parse_range(v: &[Token]) -> Option<Option<Vec<Range>>> {
    if let [Token::Ident(k)] = v
        && k.eq_ignore_ascii_case("auto")
    {
        return Some(None);
    }
    let mut out = Vec::new();
    for entry in v.split(|t| *t == Token::Comma) {
        let [a, b] = entry else { return None };
        let bound = |t: &Token, lo: bool| match t {
            Token::Ident(k) if k.eq_ignore_ascii_case("infinite") => {
                Some(if lo { i64::MIN } else { i64::MAX })
            }
            t => int(t).map(i64::from),
        };
        let (lo, hi) = (bound(a, true)?, bound(b, false)?);
        if lo > hi || out.len() >= MAX_RANGES {
            return None;
        }
        out.push((lo, hi));
    }
    Some(Some(out))
}

fn parse_pad(v: &[Token]) -> Option<(u32, Arc<str>)> {
    let [a, b] = v else { return None };
    let (n, s) = match (int(a), int(b)) {
        (Some(n), None) => (n, symbol(b)?),
        (None, Some(n)) => (n, symbol(a)?),
        _ => return None,
    };
    let n = u32::try_from(n).ok().filter(|n| *n <= MAX_PAD)?;
    Some((n, s))
}

/// `speak-as`: `auto | bullets | numbers | words | spell-out | <counter-style-name>`; validated,
/// then ignored (there is no speech output).
fn speak_as_valid(v: &[Token]) -> bool {
    matches!(v, [t] if counter_style_name(t).is_some())
}

/// Parses `@counter-style <prelude> { body }`. `None` for an invalid rule: a bad or protected
/// name, or descriptors the system cannot work with. Invalid descriptors are dropped one by one.
pub(crate) fn parse_counter_style_rule(
    prelude: &[Token],
    body: &[Token],
    diags: &mut Vec<String>,
) -> Option<CounterStyleRule> {
    let prelude: Vec<&Token> = prelude
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .collect();
    let [name_tok] = prelude.as_slice() else {
        diags.push("@counter-style needs exactly one name".into());
        return None;
    };
    let Some(name) = counter_style_name(name_tok) else {
        diags.push("@counter-style with an invalid name dropped".into());
        return None;
    };
    if PROTECTED.contains(&&*name.to_ascii_lowercase()) {
        diags.push(format!("@counter-style `{name}` cannot be redefined"));
        return None;
    }
    let mut r = CounterStyleRule::blank(&name, System::Symbolic);
    let mut i = 0;
    while i < body.len() {
        let end = find_semicolon(body, i);
        let decl = &body[i..end];
        i = end + 1;
        let toks: Vec<Token> = decl
            .iter()
            .filter(|t| **t != Token::Whitespace)
            .cloned()
            .collect();
        let [Token::Ident(d), Token::Colon, v @ ..] = toks.as_slice() else {
            if !toks.is_empty() {
                diags.push("invalid declaration in @counter-style dropped".into());
            }
            continue;
        };
        let d = d.to_ascii_lowercase();
        let ok = match d.as_str() {
            "system" => parse_system(v).map(|s| r.system = s).is_some(),
            "symbols" => parse_symbols(v).map(|s| r.symbols = Some(s)).is_some(),
            "additive-symbols" => parse_additive(v).map(|s| r.additive = Some(s)).is_some(),
            "negative" => parse_negative(v).map(|s| r.negative = Some(s)).is_some(),
            "prefix" => matches!(v, [t] if symbol(t).map(|s| r.prefix = Some(s)).is_some()),
            "suffix" => matches!(v, [t] if symbol(t).map(|s| r.suffix = Some(s)).is_some()),
            "range" => parse_range(v).map(|s| r.range = s).is_some(),
            "pad" => parse_pad(v).map(|s| r.pad = Some(s)).is_some(),
            "fallback" => matches!(v, [t] if counter_style_name(t)
                .map(|s| r.fallback = Some(s))
                .is_some()),
            "speak-as" => speak_as_valid(v),
            _ => {
                diags.push(format!("unsupported @counter-style descriptor `{d}`"));
                continue;
            }
        };
        if !ok {
            diags.push(format!("invalid value for @counter-style descriptor `{d}`"));
        }
    }
    let have = |n: usize| r.symbols.as_ref().map_or(0, Vec::len) >= n;
    let valid = match &r.system {
        System::Cyclic | System::Symbolic | System::Fixed(_) => have(1),
        System::Numeric | System::Alphabetic => have(2),
        System::Additive => r.additive.as_ref().is_some_and(|a| !a.is_empty()),
        System::Extends(_) => r.symbols.is_none() && r.additive.is_none(),
        // Author rules cannot select the custom predefined algorithms.
        System::Complex(_) | System::EthiopicNumeric => false,
    };
    if !valid {
        diags.push(format!(
            "@counter-style `{name}` dropped: its descriptors do not fit its system"
        ));
        return None;
    }
    Some(r)
}

// ---------- the registry and the algorithms ----------

/// The counter styles of a document: its `@counter-style` rules over the predefined styles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CounterStyles {
    user: HashMap<Arc<str>, CounterStyleRule>,
}

/// A counter style with `extends` resolved: the chain of rules nearest first, ending in a rule
/// with a real algorithm. Each field comes from the nearest rule that specifies it.
struct Resolved<'a> {
    layers: Vec<&'a CounterStyleRule>,
    base: &'a CounterStyleRule,
}

impl<'a> Resolved<'a> {
    fn pick<T>(&self, f: impl Fn(&'a CounterStyleRule) -> Option<&'a T>) -> Option<&'a T> {
        self.layers.iter().find_map(|&r| f(r))
    }
    fn alg(&self) -> &'a System {
        &self.base.system
    }
    fn symbols(&self) -> &'a [Arc<str>] {
        self.base.symbols.as_deref().unwrap_or(&[])
    }
    fn additive(&self) -> &'a [(u32, Arc<str>)] {
        self.base.additive.as_deref().unwrap_or(&[])
    }
    fn prefix(&self) -> &'a str {
        self.pick(|r| r.prefix.as_ref()).map_or("", |s| &**s)
    }
    fn suffix(&self) -> &'a str {
        self.pick(|r| r.suffix.as_ref()).map_or(". ", |s| &**s)
    }
    fn fallback(&self) -> &'a str {
        self.pick(|r| r.fallback.as_ref())
            .map_or("decimal", |s| &**s)
    }
    fn uses_negative(&self) -> bool {
        matches!(
            self.alg(),
            System::Symbolic
                | System::Alphabetic
                | System::Numeric
                | System::Additive
                | System::Complex(_)
                | System::EthiopicNumeric
        )
    }
    fn in_range(&self, n: i64) -> bool {
        match self.pick(|r| r.range.as_ref()) {
            Some(ranges) => ranges.iter().any(|&(lo, hi)| lo <= n && n <= hi),
            None => match self.alg() {
                System::Alphabetic | System::Symbolic => n >= 1,
                System::Additive => n >= 0,
                _ => true,
            },
        }
    }
}

impl CounterStyles {
    /// The registry of `sheets` (UA first, then author, in order): a later rule with the same
    /// name replaces an earlier one. Rules in an `@media` block that does not match `viewport`
    /// do not count.
    pub fn from_sheets(sheets: &[&Stylesheet], viewport: Viewport) -> Self {
        Self::from_sheets_with_environment(sheets, viewport, &crate::Environment::default())
    }

    /// [`CounterStyles::from_sheets`] with the environment variables `env` that `env()` in the
    /// media queries around `@counter-style` rules resolves against.
    pub fn from_sheets_with_environment(
        sheets: &[&Stylesheet],
        viewport: Viewport,
        env: &crate::Environment,
    ) -> Self {
        let mut user: HashMap<Arc<str>, CounterStyleRule> = HashMap::new();
        for sheet in sheets {
            if sheet.counter_styles.is_empty() {
                continue;
            }
            let active = sheet.active_media_with_env(viewport, env);
            for cs in &sheet.counter_styles {
                if cs
                    .media
                    .is_some_and(|m| !active.get(m).copied().unwrap_or(false))
                {
                    continue;
                }
                if user.len() >= MAX_COUNTER_STYLES_TOTAL && !user.contains_key(&cs.rule.name) {
                    continue;
                }
                user.insert(cs.rule.name.clone(), cs.rule.clone());
            }
        }
        CounterStyles { user }
    }

    /// The rule a name refers to: an author rule, else a predefined one.
    fn rule(&self, name: &str) -> Option<&CounterStyleRule> {
        let l = name.to_ascii_lowercase();
        if let Some(r) = self.user.get(l.as_str()).or_else(|| self.user.get(name)) {
            return Some(r);
        }
        builtin_map().get(l.as_str())
    }

    /// Whether `name` is defined (by an author rule or predefined).
    pub fn is_defined(&self, name: &str) -> bool {
        self.rule(name).is_some()
    }

    /// Resolves `name` (`decimal` when it is unknown) and its `extends` chain.
    fn resolve(&self, name: &str) -> Resolved<'_> {
        let decimal = &builtin_map()["decimal"];
        let mut cur = self.rule(name).unwrap_or(decimal);
        let mut layers: Vec<&CounterStyleRule> = Vec::new();
        loop {
            layers.push(cur);
            let System::Extends(target) = &cur.system else {
                let base = cur;
                return Resolved { layers, base };
            };
            let next = match self.rule(target) {
                // An unknown target: extend `decimal`.
                None => None,
                Some(r) if layers.iter().any(|l| std::ptr::eq(*l, r)) => {
                    // A cycle: the styles on it extend `decimal`; the ones before it extend
                    // the first of them.
                    let at = layers.iter().position(|l| std::ptr::eq(*l, r)).unwrap_or(0);
                    layers.truncate(at + 1);
                    None
                }
                Some(_) if layers.len() > MAX_EXTENDS_DEPTH => None,
                Some(r) => Some(r),
            };
            match next {
                Some(r) => cur = r,
                None => {
                    layers.push(decimal);
                    return Resolved {
                        layers,
                        base: decimal,
                    };
                }
            }
        }
    }

    /// The representation of `n` in the counter style `name` (what `counter()` shows): the
    /// algorithm, the `negative` sign and the `pad`, through the `fallback` styles when the value
    /// is out of range or the algorithm cannot represent it. Unknown names are `decimal`.
    pub fn format(&self, name: &str, n: i32) -> String {
        self.repr(name, i64::from(n), 0)
    }

    fn repr(&self, name: &str, n: i64, depth: usize) -> String {
        if depth > MAX_EXTENDS_DEPTH {
            return n.to_string();
        }
        let r = self.resolve(name);
        self.repr_resolved(&r, n, depth)
    }

    fn repr_resolved(&self, r: &Resolved<'_>, n: i64, depth: usize) -> String {
        if r.in_range(n) {
            let neg = n < 0 && r.uses_negative();
            let m = if neg { n.unsigned_abs() as i64 } else { n };
            if let Some(mut s) = generate(r, m) {
                let (np, ns) = r
                    .pick(|x| x.negative.as_ref())
                    .map_or(("-", ""), |t| (&*t.0, &*t.1));
                if let Some((len, sym)) = r.pick(|x| x.pad.as_ref()) {
                    // The negative sign is added outside the padding and not counted (so
                    // `decimal-leading-zero` gives `-03`, as browsers do).
                    let missing = (*len as usize).saturating_sub(s.chars().count());
                    let mut padded = sym.repeat(missing);
                    padded.push_str(&s);
                    s = padded;
                }
                if neg {
                    s = format!("{np}{s}{ns}");
                }
                return s;
            }
        }
        self.repr(r.fallback(), n, depth + 1)
    }

    /// The representation of `n` in an anonymous `symbols()` style.
    fn repr_anonymous(&self, style: &SymbolsStyle, n: i32) -> String {
        let rule = style.rule();
        let r = Resolved {
            layers: vec![&rule],
            base: &rule,
        };
        self.repr_resolved(&r, i64::from(n), 0)
    }

    /// `counter()` text of `ty`: nothing for `none`, the string for a string, else
    /// [`CounterStyles::format`].
    pub fn counter_text(&self, ty: &ListStyleType, n: i32) -> String {
        match ty {
            ListStyleType::None => String::new(),
            ListStyleType::Str(s) => s.to_string(),
            ListStyleType::Symbols(s) => self.repr_anonymous(s, n),
            t => t
                .counter_style_name()
                .map_or_else(|| n.to_string(), |name| self.format(name, n)),
        }
    }

    /// The text of a list marker: `prefix`, the representation and `suffix` of the style (the
    /// ones of the named style, not of its fallback); a string value as is; nothing for `none`.
    pub fn marker_text(&self, ty: &ListStyleType, n: i32) -> String {
        match ty {
            ListStyleType::None => String::new(),
            ListStyleType::Str(s) => s.to_string(),
            // `symbols()` has an empty prefix and a single-space suffix (§4).
            ListStyleType::Symbols(s) => format!("{} ", self.repr_anonymous(s, n)),
            t => {
                let name = t.counter_style_name().unwrap_or("decimal");
                let name = if self.is_defined(name) {
                    name
                } else {
                    "decimal"
                };
                let r = self.resolve(name);
                format!("{}{}{}", r.prefix(), self.format(name, n), r.suffix())
            }
        }
    }
}

/// The initial representation of `n` (already an absolute value for the systems that use a
/// negative sign) in the algorithm of `r`; `None` if the algorithm cannot represent it.
fn generate(r: &Resolved<'_>, n: i64) -> Option<String> {
    let syms = r.symbols();
    let len = i64::try_from(syms.len()).ok()?;
    match r.alg() {
        System::Cyclic => {
            if len == 0 {
                return None;
            }
            Some(syms[usize::try_from((n - 1).rem_euclid(len)).ok()?].to_string())
        }
        System::Fixed(first) => {
            let i = n.checked_sub(i64::from(*first))?;
            if (0..len).contains(&i) {
                Some(syms[usize::try_from(i).ok()?].to_string())
            } else {
                None
            }
        }
        System::Symbolic => {
            if n < 1 || len == 0 {
                return None;
            }
            let reps = (n - 1) / len + 1;
            if reps > MAX_REPRESENTATION_SYMBOLS as i64 {
                return None;
            }
            Some(syms[usize::try_from((n - 1) % len).ok()?].repeat(usize::try_from(reps).ok()?))
        }
        System::Alphabetic => {
            if n < 1 || len < 2 {
                return None;
            }
            let mut digits: Vec<&str> = Vec::new();
            let mut m = n;
            while m != 0 {
                m -= 1;
                digits.push(&syms[usize::try_from(m % len).ok()?]);
                m /= len;
            }
            Some(digits.iter().rev().copied().collect())
        }
        System::Numeric => {
            if n < 0 || len < 2 {
                return None;
            }
            if n == 0 {
                return Some(syms[0].to_string());
            }
            let mut digits: Vec<&str> = Vec::new();
            let mut m = n;
            while m != 0 {
                digits.push(&syms[usize::try_from(m % len).ok()?]);
                m /= len;
            }
            Some(digits.iter().rev().copied().collect())
        }
        System::Additive => {
            if n < 0 {
                return None;
            }
            if n == 0 {
                return r
                    .additive()
                    .iter()
                    .find(|(w, _)| *w == 0)
                    .map(|(_, s)| s.to_string());
            }
            let mut out = String::new();
            let mut left = n;
            let mut total = 0i64;
            for (w, s) in r.additive() {
                if *w == 0 {
                    continue;
                }
                let w = i64::from(*w);
                let count = left / w;
                if count > 0 {
                    total += count;
                    if total > MAX_REPRESENTATION_SYMBOLS as i64 {
                        return None;
                    }
                    for _ in 0..count {
                        out.push_str(s);
                    }
                    left %= w;
                }
            }
            (left == 0).then_some(out)
        }
        System::Extends(_) => None,
        System::Complex(kind) => complex_repr(*kind, n),
        System::EthiopicNumeric => ethiopic_repr(n),
    }
}

/// The range of the complex longhand East Asian styles (§7.1.2): −(10^16 − 1) to 10^16 − 1.
const COMPLEX_RANGE: Range = (-9_999_999_999_999_999, 9_999_999_999_999_999);

/// The characters and rules of one complex longhand East Asian style (CSS Counter Styles 3
/// §7.1.2).
struct ComplexData {
    /// The characters for the decimal digits 0-9.
    digits: &'static str,
    /// The markers for the tens, hundreds and thousands digits of a group.
    digit_markers: [&'static str; 3],
    /// The markers for the ten-thousands, hundred-millions and trillions groups.
    group_markers: [&'static str; 3],
    negative: &'static str,
    suffix: &'static str,
    /// Chinese styles drop trailing zeros and collapse zero runs to one `零`.
    chinese_zeros: bool,
    /// Chinese informal styles drop the tens `1` of a group valued 10 to 19.
    drop_tens_ten_to_nineteen: bool,
    /// Japanese informal and Korean hanja informal styles drop a `1` before a digit marker.
    drop_one_before_marker: bool,
    /// Korean informal styles drop a `1` of the ten-thousands group before its group marker.
    drop_one_before_myriad: bool,
    /// Korean styles put a space between groups.
    spaces: bool,
}

impl ComplexStyle {
    fn data(self) -> ComplexData {
        let (digits, digit_markers, group_markers, negative, suffix) = match self {
            ComplexStyle::JapaneseInformal => (
                "〇一二三四五六七八九",
                ["十", "百", "千"],
                ["万", "億", "兆"],
                "マイナス",
                "、",
            ),
            ComplexStyle::JapaneseFormal => (
                "零壱弐参四伍六七八九",
                ["拾", "百", "阡"],
                ["萬", "億", "兆"],
                "マイナス",
                "、",
            ),
            ComplexStyle::KoreanHangulFormal => (
                "영일이삼사오육칠팔구",
                ["십", "백", "천"],
                ["만", "억", "조"],
                "마이너스 ",
                ", ",
            ),
            ComplexStyle::KoreanHanjaInformal => (
                "零一二三四五六七八九",
                ["十", "百", "千"],
                ["萬", "億", "兆"],
                "마이너스 ",
                ", ",
            ),
            ComplexStyle::KoreanHanjaFormal => (
                "零壹貳參四五六七八九",
                ["拾", "百", "仟"],
                ["萬", "億", "兆"],
                "마이너스 ",
                ", ",
            ),
            ComplexStyle::SimpChineseInformal => (
                "零一二三四五六七八九",
                ["十", "百", "千"],
                ["万", "亿", "万亿"],
                "负",
                "、",
            ),
            ComplexStyle::SimpChineseFormal => (
                "零壹贰叁肆伍陆柒捌玖",
                ["拾", "佰", "仟"],
                ["万", "亿", "万亿"],
                "负",
                "、",
            ),
            ComplexStyle::TradChineseInformal => (
                "零一二三四五六七八九",
                ["十", "百", "千"],
                ["萬", "億", "兆"],
                "負",
                "、",
            ),
            ComplexStyle::TradChineseFormal => (
                "零壹貳參肆伍陸柒捌玖",
                ["拾", "佰", "仟"],
                ["萬", "億", "兆"],
                "負",
                "、",
            ),
        };
        ComplexData {
            digits,
            digit_markers,
            group_markers,
            negative,
            suffix,
            chinese_zeros: matches!(
                self,
                ComplexStyle::SimpChineseInformal
                    | ComplexStyle::SimpChineseFormal
                    | ComplexStyle::TradChineseInformal
                    | ComplexStyle::TradChineseFormal
            ),
            drop_tens_ten_to_nineteen: matches!(
                self,
                ComplexStyle::SimpChineseInformal | ComplexStyle::TradChineseInformal
            ),
            drop_one_before_marker: matches!(
                self,
                ComplexStyle::JapaneseInformal | ComplexStyle::KoreanHanjaInformal
            ),
            drop_one_before_myriad: matches!(self, ComplexStyle::KoreanHanjaInformal),
            spaces: matches!(
                self,
                ComplexStyle::KoreanHangulFormal
                    | ComplexStyle::KoreanHanjaInformal
                    | ComplexStyle::KoreanHanjaFormal
            ),
        }
    }
}

fn complex_digit(digits: &str, d: u8) -> Option<char> {
    digits.chars().nth(usize::from(d))
}

/// The representation of the non-negative value `n` in a complex style, by the extended
/// algorithm of §7.1.2: split into four-digit groups from the right, add digit markers, apply
/// the drop-ones and drop-zero rules, add group markers (and Korean spaces), and replace the
/// digits. `None` outside the range or for a non-negative value that does not fit.
fn complex_repr(kind: ComplexStyle, n: i64) -> Option<String> {
    if n < 0 || n > COMPLEX_RANGE.1 {
        return None;
    }
    let d = kind.data();
    if n == 0 {
        return complex_digit(d.digits, 0).map(String::from);
    }
    let dec = n.to_string();
    let len = dec.len();
    // The position from the right of the least significant non-zero digit: zeros below it are
    // trailing and Chinese styles drop them.
    let trimmed = dec.trim_end_matches('0').len();
    let last_nonzero_pos = len - trimmed;
    let mut groups = [0u32; 4];
    let mut left = n;
    for g in &mut groups {
        *g = (left % 10_000) as u32;
        left /= 10_000;
    }
    if left != 0 {
        return None;
    }
    let mut out = String::new();
    let mut pending_zero = false;
    for (index, &byte) in dec.as_bytes().iter().enumerate() {
        let pos = len - 1 - index;
        let group = pos / 4;
        let in_group = pos % 4; // 0 ones, 1 tens, 2 hundreds, 3 thousands
        let digit = byte.wrapping_sub(b'0');
        if digit > 9 {
            return None;
        }
        if digit == 0 {
            if d.chinese_zeros && pos > last_nonzero_pos {
                pending_zero = true;
            }
        } else {
            if pending_zero {
                out.push(complex_digit(d.digits, 0)?);
                pending_zero = false;
            }
            let group_value = groups[group];
            let drop =
                (d.drop_tens_ten_to_nineteen && (10..=19).contains(&group_value) && in_group == 1)
                    || (d.drop_one_before_marker && digit == 1 && in_group > 0)
                    || (d.drop_one_before_myriad && group == 1 && group_value == 1);
            if !drop {
                out.push(complex_digit(d.digits, digit)?);
            }
            if in_group > 0 {
                out.push_str(d.digit_markers[in_group - 1]);
            }
        }
        if in_group == 0 && groups[group] != 0 && group > 0 {
            out.push_str(d.group_markers[group - 1]);
            if d.spaces && (0..group).any(|lower| groups[lower] != 0) {
                out.push(' ');
            }
        }
    }
    Some(out)
}

/// The tens symbols of `ethiopic-numeric` (10 to 90), CSS Counter Styles 3 §7.2.
const ETHIOPIC_TENS: [char; 9] = [
    '\u{1372}', '\u{1373}', '\u{1374}', '\u{1375}', '\u{1376}', '\u{1377}', '\u{1378}', '\u{1379}',
    '\u{137A}',
];
/// The unit symbols of `ethiopic-numeric` (1 to 9).
const ETHIOPIC_UNITS: [char; 9] = [
    '\u{1369}', '\u{136A}', '\u{136B}', '\u{136C}', '\u{136D}', '\u{136E}', '\u{136F}', '\u{1370}',
    '\u{1371}',
];
/// ፻ (U+137B): after each odd-indexed non-zero two-digit group.
const ETHIOPIC_HUNDRED: char = '\u{137B}';
/// ፼ (U+137C): after each even-indexed group except the least significant.
const ETHIOPIC_TEN_THOUSAND: char = '\u{137C}';

/// The representation of `n` in `ethiopic-numeric`, by the algorithm of CSS Counter Styles 3
/// §7.2: split into groups of two digits from the least significant digit; if a group is zero,
/// is the most significant group and valued 1, or has an odd index and is valued 1, drop its
/// digits; replace the remaining tens and units digits with their Ethiopic characters; put ፻
/// after each odd-indexed group that was not originally zero and ፼ after each even-indexed
/// group except group zero; concatenate from the most significant group. `None` below 1 (the
/// style's range starts at 1, so zero and negatives use the fallback). An `i64` has at most
/// ten groups, so the work and output are bounded independent of the value.
fn ethiopic_repr(n: i64) -> Option<String> {
    if n < 1 {
        return None;
    }
    if n == 1 {
        return Some(ETHIOPIC_UNITS[0].to_string());
    }
    // Least significant two-digit group first; an `i64` has at most ten groups.
    let mut groups = [0u8; 10];
    let mut len = 0;
    let mut left = n;
    while left > 0 {
        groups[len] = (left % 100) as u8;
        len += 1;
        left /= 100;
    }
    let last = len - 1;
    let mut out = String::with_capacity(len * 3);
    for i in (0..len).rev() {
        let value = groups[i];
        let remove = value == 0 || (value == 1 && (i == last || i % 2 == 1));
        if !remove {
            let tens = value / 10;
            let units = value % 10;
            if tens > 0 {
                out.push(ETHIOPIC_TENS[usize::from(tens - 1)]);
            }
            if units > 0 {
                out.push(ETHIOPIC_UNITS[usize::from(units - 1)]);
            }
        }
        if i % 2 == 1 {
            if value != 0 {
                out.push(ETHIOPIC_HUNDRED);
            }
        } else if i != 0 {
            out.push(ETHIOPIC_TEN_THOUSAND);
        }
    }
    Some(out)
}

// ---------- the predefined counter styles (CSS Counter Styles 3 §6) ----------

fn builtin_map() -> &'static HashMap<Arc<str>, CounterStyleRule> {
    static MAP: OnceLock<HashMap<Arc<str>, CounterStyleRule>> = OnceLock::new();
    MAP.get_or_init(|| {
        builtin_rules()
            .into_iter()
            .map(|r| (r.name.clone(), r))
            .collect()
    })
}

/// The names of the predefined counter styles.
pub fn builtin_names() -> Vec<Arc<str>> {
    let mut v: Vec<Arc<str>> = builtin_map().keys().cloned().collect();
    v.sort();
    v
}

fn chars(s: &str) -> Vec<Arc<str>> {
    s.chars().map(|c| Arc::from(c.to_string())).collect()
}

fn numeric(name: &str, digits: &str) -> CounterStyleRule {
    let mut r = CounterStyleRule::blank(name, System::Numeric);
    r.symbols = Some(chars(digits));
    r
}

fn alphabetic(name: &str, letters: &str) -> CounterStyleRule {
    let mut r = CounterStyleRule::blank(name, System::Alphabetic);
    r.symbols = Some(chars(letters));
    r
}

fn additive(name: &str, range: Range, tuples: &[(u32, &str)]) -> CounterStyleRule {
    let mut r = CounterStyleRule::blank(name, System::Additive);
    r.range = Some(vec![range]);
    r.additive = Some(tuples.iter().map(|(w, s)| (*w, Arc::from(*s))).collect());
    r
}

fn extends(name: &str, base: &str) -> CounterStyleRule {
    CounterStyleRule::blank(name, System::Extends(Arc::from(base)))
}

fn cyclic(name: &str, sym: &str) -> CounterStyleRule {
    let mut r = CounterStyleRule::blank(name, System::Cyclic);
    r.symbols = Some(vec![Arc::from(sym)]);
    r.suffix = Some(Arc::from(" "));
    r
}

fn with_suffix(mut r: CounterStyleRule, suffix: &str) -> CounterStyleRule {
    r.suffix = Some(Arc::from(suffix));
    r
}

/// A complex longhand East Asian predefined style (§7.1) with the descriptors shared by
/// §7.1.2: range ±(10^16 − 1), fallback `cjk-decimal`, and the style's negative sign and suffix.
fn complex(name: &str, kind: ComplexStyle) -> CounterStyleRule {
    let d = kind.data();
    let mut r = CounterStyleRule::blank(name, System::Complex(kind));
    r.negative = Some((Arc::from(d.negative), Arc::from("")));
    r.suffix = Some(Arc::from(d.suffix));
    r.range = Some(vec![COMPLEX_RANGE]);
    r.fallback = Some(Arc::from("cjk-decimal"));
    r
}

/// The predefined `ethiopic-numeric` style of §7.2: its own algorithm over the range 1 to
/// infinity with the suffix `"/ "` and the initial values of the other descriptors.
fn ethiopic_numeric(name: &str) -> CounterStyleRule {
    let mut r = CounterStyleRule::blank(name, System::EthiopicNumeric);
    r.range = Some(vec![(1, i64::MAX)]);
    r.suffix = Some(Arc::from("/ "));
    r
}

/// The table: every predefined counter style as a `@counter-style` rule.
pub fn builtin_rules() -> Vec<CounterStyleRule> {
    // `、` (U+3001), the suffix of the CJK styles.
    const COMMA: &str = "\u{3001}";
    let mut v = vec![
        numeric("decimal", "0123456789"),
        {
            let mut r = extends("decimal-leading-zero", "decimal");
            r.pad = Some((2, Arc::from("0")));
            r
        },
        numeric("arabic-indic", "٠١٢٣٤٥٦٧٨٩"),
        numeric("persian", "۰۱۲۳۴۵۶۷۸۹"),
        numeric("bengali", "০১২৩৪৫৬৭৮৯"),
        numeric("devanagari", "०१२३४५६७८९"),
        numeric("gujarati", "૦૧૨૩૪૫૬૭૮૯"),
        numeric("gurmukhi", "੦੧੨੩੪੫੬੭੮੯"),
        numeric("kannada", "೦೧೨೩೪೫೬೭೮೯"),
        numeric("malayalam", "൦൧൨൩൪൫൬൭൮൯"),
        numeric("oriya", "୦୧୨୩୪୫୬୭୮୯"),
        numeric("tamil", "௦௧௨௩௪௫௬௭௮௯"),
        numeric("telugu", "౦౧౨౩౪౫౬౭౮౯"),
        numeric("thai", "๐๑๒๓๔๕๖๗๘๙"),
        numeric("lao", "໐໑໒໓໔໕໖໗໘໙"),
        numeric("tibetan", "༠༡༢༣༤༥༦༧༨༩"),
        numeric("myanmar", "၀၁၂၃၄၅၆၇၈၉"),
        numeric("khmer", "០១២៣៤៥៦៧៨៩"),
        extends("cambodian", "khmer"),
        numeric("mongolian", "᠐᠑᠒᠓᠔᠕᠖᠗᠘᠙"),
        {
            let mut r = with_suffix(numeric("cjk-decimal", "〇一二三四五六七八九"), COMMA);
            r.range = Some(vec![(0, i64::MAX)]);
            r
        },
        alphabetic("lower-alpha", "abcdefghijklmnopqrstuvwxyz"),
        extends("lower-latin", "lower-alpha"),
        alphabetic("upper-alpha", "ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        extends("upper-latin", "upper-alpha"),
        alphabetic("lower-greek", "αβγδεζηθικλμνξοπρστυφχψω"),
        additive(
            "lower-roman",
            (1, 3999),
            &[
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ],
        ),
        additive(
            "upper-roman",
            (1, 3999),
            &[
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ],
        ),
        additive(
            "armenian",
            (1, 9999),
            &[
                (9000, "Ք"),
                (8000, "Փ"),
                (7000, "Ւ"),
                (6000, "Ց"),
                (5000, "Ր"),
                (4000, "Տ"),
                (3000, "Վ"),
                (2000, "Ս"),
                (1000, "Ռ"),
                (900, "Ջ"),
                (800, "Պ"),
                (700, "Չ"),
                (600, "Ո"),
                (500, "Շ"),
                (400, "Ն"),
                (300, "Յ"),
                (200, "Մ"),
                (100, "Ճ"),
                (90, "Ղ"),
                (80, "Ձ"),
                (70, "Հ"),
                (60, "Կ"),
                (50, "Ծ"),
                (40, "Խ"),
                (30, "Լ"),
                (20, "Ի"),
                (10, "Ժ"),
                (9, "Թ"),
                (8, "Ը"),
                (7, "Է"),
                (6, "Զ"),
                (5, "Ե"),
                (4, "Դ"),
                (3, "Գ"),
                (2, "Բ"),
                (1, "Ա"),
            ],
        ),
        extends("upper-armenian", "armenian"),
        additive(
            "lower-armenian",
            (1, 9999),
            &[
                (9000, "ք"),
                (8000, "փ"),
                (7000, "ւ"),
                (6000, "ց"),
                (5000, "ր"),
                (4000, "տ"),
                (3000, "վ"),
                (2000, "ս"),
                (1000, "ռ"),
                (900, "ջ"),
                (800, "պ"),
                (700, "չ"),
                (600, "ո"),
                (500, "շ"),
                (400, "ն"),
                (300, "յ"),
                (200, "մ"),
                (100, "ճ"),
                (90, "ղ"),
                (80, "ձ"),
                (70, "հ"),
                (60, "կ"),
                (50, "ծ"),
                (40, "խ"),
                (30, "լ"),
                (20, "ի"),
                (10, "ժ"),
                (9, "թ"),
                (8, "ը"),
                (7, "է"),
                (6, "զ"),
                (5, "ե"),
                (4, "դ"),
                (3, "գ"),
                (2, "բ"),
                (1, "ա"),
            ],
        ),
        additive(
            "georgian",
            (1, 19999),
            &[
                (10000, "\u{10F5}"),
                (9000, "\u{10F0}"),
                (8000, "\u{10EF}"),
                (7000, "\u{10F4}"),
                (6000, "\u{10EE}"),
                (5000, "\u{10ED}"),
                (4000, "\u{10EC}"),
                (3000, "\u{10EB}"),
                (2000, "\u{10EA}"),
                (1000, "\u{10E9}"),
                (900, "\u{10E8}"),
                (800, "\u{10E7}"),
                (700, "\u{10E6}"),
                (600, "\u{10E5}"),
                (500, "\u{10E4}"),
                (400, "\u{10F3}"),
                (300, "\u{10E2}"),
                (200, "\u{10E1}"),
                (100, "\u{10E0}"),
                (90, "\u{10DF}"),
                (80, "\u{10DE}"),
                (70, "\u{10DD}"),
                (60, "\u{10F2}"),
                (50, "\u{10DC}"),
                (40, "\u{10DB}"),
                (30, "\u{10DA}"),
                (20, "\u{10D9}"),
                (10, "\u{10D8}"),
                (9, "\u{10D7}"),
                (8, "\u{10F1}"),
                (7, "\u{10D6}"),
                (6, "\u{10D5}"),
                (5, "\u{10D4}"),
                (4, "\u{10D3}"),
                (3, "\u{10D2}"),
                (2, "\u{10D1}"),
                (1, "\u{10D0}"),
            ],
        ),
        additive(
            "hebrew",
            (1, 10999),
            &[
                (10000, "י׳"),
                (9000, "ט׳"),
                (8000, "ח׳"),
                (7000, "ז׳"),
                (6000, "ו׳"),
                (5000, "ה׳"),
                (4000, "ד׳"),
                (3000, "ג׳"),
                (2000, "ב׳"),
                (1000, "א׳"),
                (400, "ת"),
                (300, "ש"),
                (200, "ר"),
                (100, "ק"),
                (90, "צ"),
                (80, "פ"),
                (70, "ע"),
                (60, "ס"),
                (50, "נ"),
                (40, "מ"),
                (30, "ל"),
                (20, "כ"),
                (19, "יט"),
                (18, "יח"),
                (17, "יז"),
                (16, "טז"),
                (15, "טו"),
                (14, "יד"),
                (13, "יג"),
                (12, "יב"),
                (11, "יא"),
                (10, "י"),
                (9, "ט"),
                (8, "ח"),
                (7, "ז"),
                (6, "ו"),
                (5, "ה"),
                (4, "ד"),
                (3, "ג"),
                (2, "ב"),
                (1, "א"),
            ],
        ),
        with_suffix(
            alphabetic(
                "hiragana",
                "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん",
            ),
            COMMA,
        ),
        with_suffix(
            alphabetic(
                "hiragana-iroha",
                "いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす",
            ),
            COMMA,
        ),
        with_suffix(
            alphabetic(
                "katakana",
                "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン",
            ),
            COMMA,
        ),
        with_suffix(
            alphabetic(
                "katakana-iroha",
                "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス",
            ),
            COMMA,
        ),
        cyclic("disc", "\u{2022}"),
        cyclic("circle", "\u{25E6}"),
        cyclic("square", "\u{25AA}"),
        cyclic("disclosure-open", "\u{25BE}"),
        cyclic("disclosure-closed", "\u{25B8}"),
    ];
    for (name, syms) in [
        ("cjk-earthly-branch", "子丑寅卯辰巳午未申酉戌亥"),
        ("cjk-heavenly-stem", "甲乙丙丁戊己庚辛壬癸"),
    ] {
        let mut r = CounterStyleRule::blank(name, System::Fixed(1));
        r.symbols = Some(chars(syms));
        r.suffix = Some(Arc::from(COMMA));
        // §6.4 gives no `fallback`, so values outside the symbols use decimal.
        v.push(r);
    }
    v.push(ethiopic_numeric("ethiopic-numeric"));
    // The complex longhand East Asian styles of §7.1 with the legacy names of §7.1, then the
    // current names and aliases of the editor's draft.
    for (name, kind) in [
        ("japanese-informal", ComplexStyle::JapaneseInformal),
        ("japanese-formal", ComplexStyle::JapaneseFormal),
        ("korean-hangul-formal", ComplexStyle::KoreanHangulFormal),
        ("korean-hanja-informal", ComplexStyle::KoreanHanjaInformal),
        ("korean-hanja-formal", ComplexStyle::KoreanHanjaFormal),
        ("simp-chinese-informal", ComplexStyle::SimpChineseInformal),
        ("simp-chinese-formal", ComplexStyle::SimpChineseFormal),
        ("trad-chinese-informal", ComplexStyle::TradChineseInformal),
        ("trad-chinese-formal", ComplexStyle::TradChineseFormal),
        ("japanese", ComplexStyle::JapaneseInformal),
        ("korean-hangul", ComplexStyle::KoreanHangulFormal),
        ("korean-hanja", ComplexStyle::KoreanHanjaInformal),
        ("simp-chinese", ComplexStyle::SimpChineseInformal),
        ("trad-chinese", ComplexStyle::TradChineseInformal),
        ("cjk-ideographic", ComplexStyle::TradChineseInformal),
    ] {
        v.push(complex(name, kind));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repr(name: &str, n: i64) -> String {
        CounterStyles::default().repr(name, n, 0)
    }

    #[test]
    fn complex_styles_extend_to_the_whole_range() {
        // Group markers beyond an i32 (up to 10^16 - 1), and the cjk-decimal fallback outside.
        assert_eq!(repr("simp-chinese-informal", 1_000_000_000_000), "一万亿");
        assert_eq!(repr("trad-chinese-informal", 1_000_000_000_000), "一兆");
        assert_eq!(repr("japanese-informal", 1_000_000_000_000_000), "千兆");
        assert_eq!(
            repr("japanese-formal", 9_999_999_999_999_999),
            "九阡九百九拾九兆九阡九百九拾九億九阡九百九拾九萬九阡九百九拾九"
        );
        assert_eq!(
            repr("korean-hanja-informal", 9_999_999_999_999_999),
            "九千九百九十九兆 九千九百九十九億 九千九百九十九萬 九千九百九十九"
        );
        assert_eq!(
            repr("simp-chinese-informal", 10_000_000_000_000_000),
            "一〇〇〇〇〇〇〇〇〇〇〇〇〇〇〇〇"
        );
        assert_eq!(
            repr("japanese-informal", 10_000_000_000_000_000),
            "一〇〇〇〇〇〇〇〇〇〇〇〇〇〇〇〇"
        );
        assert_eq!(
            repr("japanese-informal", -9_999_999_999_999_999),
            "マイナス九千九百九十九兆九千九百九十九億九千九百九十九万九千九百九十九"
        );
        // Outside the range on the negative side, cjk-decimal itself falls back to decimal.
        assert_eq!(
            repr("japanese-informal", -10_000_000_000_000_000),
            "-10000000000000000"
        );
    }

    #[test]
    fn ethiopic_numeric_is_bounded_and_handles_i64_extremes() {
        // The spec's examples (§7.2), including the second one beyond an i32.
        assert_eq!(repr("ethiopic-numeric", 78010092), "፸፰፻፩፼፺፪");
        assert_eq!(repr("ethiopic-numeric", 780100000092), "፸፰፻፩፼፼፺፪");
        assert_eq!(repr("ethiopic-numeric", 0), "0");
        assert_eq!(repr("ethiopic-numeric", -1), "-1");
        assert_eq!(repr("ethiopic-numeric", i64::MIN), i64::MIN.to_string());
        // Ten two-digit groups: the work and output stay bounded for any i64.
        let max = repr("ethiopic-numeric", i64::MAX);
        assert_eq!(max, "፱፻፳፪፼፴፫፻፸፪፼፫፻፷፰፼፶፬፻፸፯፼፶፰፻፯");
        assert_eq!(
            repr("ethiopic-numeric", 8_888_888_888_888_888_888),
            "፰፻፹፰፼፹፰፻፹፰፼፹፰፻፹፰፼፹፰፻፹፰፼፹፰፻፹፰"
        );
    }
}
