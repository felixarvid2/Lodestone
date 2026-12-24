//! CSS Fonts 4 §6.8–6.9: the `font-variant-alternates` property and the
//! `@font-feature-values` rule.
//!
//! `@font-feature-values <family-name>#` maps author-chosen names to feature indexes for six
//! feature value blocks (`@stylistic`, `@styleset`, `@character-variant`, `@swash`, `@ornaments`,
//! `@annotation`). The cascade resolves a computed [`FontVariantAlternates`] against the rules
//! that name the element's `font-family` into the OpenType features the shaper gets:
//! `stylistic()` → `salt <index>`, `historical-forms` → `hist`, `styleset()` → `ss<index>`,
//! `character-variant()` → `cv<index>`, `swash()` → `swsh` and `cswh`, `ornaments()` → `ornm`,
//! `annotation()` → `nalt`. A name with no definition for the element's families adds no
//! feature; the property stays as specified.
//!
//! Deliberate limits:
//! - A `@font-feature-values` rule with a generic family name (`serif`, `sans-serif`, ...) or a
//!   CSS-wide keyword in its prelude is invalid, as the spec requires; system font names are not
//!   recognized (there is no system font list here).
//! - `@font-feature-values` inside `@media` follows the media query; inside `@container` it is
//!   dropped; `@layer` uses normal cascade order; `@supports` is evaluated at parse
//!   time like for style rules.
//! - Only the `font-display` descriptor is accepted at the top level of the rule (validated, then
//!   ignored); any other descriptor or unknown child block is dropped with a diagnostic.
//! - Indexes equal to 0 or greater than 99 enable no OpenType feature for `@styleset` and
//!   `@character-variant`, as the spec says; other indexes are passed to the shaper unchanged.
//! - At most [`MAX_ALTERNATE_FEATURES`] features are resolved for one element; further ones are
//!   dropped.
//!
//! Limits (see `docs/SECURITY_MODEL.md`): [`MAX_FONT_FEATURE_VALUES_RULES`] rules per stylesheet,
//! [`MAX_FEATURE_FAMILIES`] families per prelude, [`MAX_FEATURE_NAMES`] names per rule,
//! [`MAX_FEATURE_INDEXES`] indexes per declaration, [`MAX_FEATURE_NAME_BYTES`] bytes per name,
//! [`MAX_ALTERNATE_REFS`] name references per `font-variant-alternates` value and
//! [`MAX_ALTERNATE_FEATURES`] resolved features per element.

use std::collections::HashMap;
use std::sync::Arc;

use crate::custom::trim_whitespace;
use crate::font_face::family_name;
use crate::font_features::{push_ligature, push_numeric};
use crate::parser::{find_semicolon, opens_block, skip_block};
use crate::tokenizer::Token;
use crate::values::components;

/// `@font-feature-values` rules kept per stylesheet; later ones are dropped with one diagnostic.
pub const MAX_FONT_FEATURE_VALUES_RULES: usize = 256;
/// Family names in one `@font-feature-values` prelude; a longer list makes the rule invalid.
pub const MAX_FEATURE_FAMILIES: usize = 64;
/// Named values kept in one `@font-feature-values` rule (all blocks together); further
/// declarations are dropped.
pub const MAX_FEATURE_NAMES: usize = 256;
/// Integers in one declaration's value; a longer list makes the declaration invalid.
pub const MAX_FEATURE_INDEXES: usize = 16;
/// Longest feature value name, in bytes; a longer name makes the declaration or argument invalid.
pub const MAX_FEATURE_NAME_BYTES: usize = 256;
/// Name references in one `font-variant-alternates` value; more makes the declaration invalid.
pub const MAX_ALTERNATE_REFS: usize = 16;
/// Features resolved for one element from `font-variant-alternates`; further ones are dropped.
pub const MAX_ALTERNATE_FEATURES: usize = 16;

/// Generic family keywords, which a `@font-feature-values` prelude may not name (CSS Fonts 4
/// §6.9.1). The old `cursive` and `fantasy` names are included with the standard set.
const GENERIC_FAMILIES: [&str; 16] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "math",
    "emoji",
    "fangsong",
    "inherit",
    "initial",
    "unset",
];

impl FontFeatureValues {
    /// CSSOM uses the stylesheet grammar for the initial maps. Reading
    /// a specified rule does not resolve feature aliases against a font.
    pub fn from_rule_text(head: &str, body: &str) -> Option<Self> {
        if head.len().saturating_add(body.len()) > crate::MAX_RULE_LIST_BYTES {
            return None;
        }
        let head = crate::tokenizer::tokenize(head);
        let [Token::AtKeyword(at), prelude @ ..] = head.as_slice() else {
            return None;
        };
        if !at.eq_ignore_ascii_case("font-feature-values") {
            return None;
        }
        parse_font_feature_values_rule(
            prelude,
            &crate::tokenizer::tokenize(body),
            None,
            &mut Vec::new(),
        )
    }

    /// The fontFamily setter is a comma-separated DOM string. Give
    /// each name its own CSS token, even if it contains braces or quotes.
    pub fn family_text(names: &[String]) -> Option<String> {
        if names.len() > MAX_FEATURE_FAMILIES {
            return None;
        }
        let mut out = String::new();
        for name in names {
            if name.len() > crate::MAX_FONT_NAME_BYTES {
                return None;
            }
            if !out.is_empty() {
                out.push_str(", ");
            }
            let lower = name.to_ascii_lowercase();
            if !GENERIC_FAMILIES.contains(&lower.as_str())
                && !matches!(lower.as_str(), "default" | "revert" | "revert-layer")
                && matches!(crate::tokenizer::tokenize(name).as_slice(),[Token::Ident(s)] if s==name)
            {
                out.push_str(name);
            } else {
                out.push_str(&crate::computed_value::string(name));
            }
        }
        Some(out)
    }

    /// The escaped spelling of a map key. It is always one identifier.
    pub fn key_text(key: &str) -> Option<String> {
        (!key.is_empty() && key.len() <= MAX_FEATURE_NAME_BYTES)
            .then(|| crate::computed_value::ident(key))
    }
}

/// The six feature value blocks of `@font-feature-values`, and the matching function of
/// `font-variant-alternates`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FeatureValueType {
    Stylistic,
    Styleset,
    CharacterVariant,
    Swash,
    Ornaments,
    Annotation,
}

impl FeatureValueType {
    /// The block whose at-keyword is `name` (ASCII case-insensitive).
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "stylistic" => Self::Stylistic,
            "styleset" => Self::Styleset,
            "character-variant" => Self::CharacterVariant,
            "swash" => Self::Swash,
            "ornaments" => Self::Ornaments,
            "annotation" => Self::Annotation,
            _ => return None,
        })
    }

    /// The lowercase name of the block (and of the `font-variant-alternates` function).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stylistic => "stylistic",
            Self::Styleset => "styleset",
            Self::CharacterVariant => "character-variant",
            Self::Swash => "swash",
            Self::Ornaments => "ornaments",
            Self::Annotation => "annotation",
        }
    }
}

/// The names of one feature value block: each name (case-sensitive) with its list of feature
/// indexes. Names keep first-occurrence order; a repeated name replaces its indexes in place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureValueMap {
    entries: Vec<(Arc<str>, Vec<u32>)>,
    index: HashMap<Arc<str>, usize>,
}

impl FeatureValueMap {
    /// The indexes defined for `name`, if any.
    pub fn get(&self, name: &str) -> Option<&[u32]> {
        let i = *self.index.get(name)?;
        Some(&self.entries[i].1)
    }

    /// Whether `name` is defined in this block.
    pub fn contains(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    /// The names and their indexes in first-occurrence order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u32])> {
        self.entries
            .iter()
            .map(|(name, values)| (&**name, values.as_slice()))
    }

    /// Number of names defined in this block.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether this block defines no names.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn set(&mut self, name: Arc<str>, values: Vec<u32>) {
        match self.index.get(&name) {
            Some(&i) => self.entries[i].1 = values,
            None => {
                let i = self.entries.len();
                self.index.insert(name.clone(), i);
                self.entries.push((name, values));
            }
        }
    }
}

/// A parsed `@font-feature-values` rule: the family names it applies to and the six feature
/// value maps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFeatureValues {
    /// Family names as written; matching ignores ASCII case.
    pub families: Vec<String>,
    /// `@stylistic` (indexes are `salt` feature values).
    pub stylistic: FeatureValueMap,
    /// `@styleset` (indexes are `ss<index>` tags).
    pub styleset: FeatureValueMap,
    /// `@character-variant` (one or two indexes: `cv<index>` and the value, default 1).
    pub character_variant: FeatureValueMap,
    /// `@swash` (indexes are `swsh` / `cswh` feature values).
    pub swash: FeatureValueMap,
    /// `@ornaments` (indexes are `ornm` feature values).
    pub ornaments: FeatureValueMap,
    /// `@annotation` (indexes are `nalt` feature values).
    pub annotation: FeatureValueMap,
    pub(crate) media: Option<usize>,
    pub(crate) layer: Option<usize>,
}

impl FontFeatureValues {
    fn blank(families: Vec<String>, media: Option<usize>) -> Self {
        FontFeatureValues {
            families,
            stylistic: FeatureValueMap::default(),
            styleset: FeatureValueMap::default(),
            character_variant: FeatureValueMap::default(),
            swash: FeatureValueMap::default(),
            ornaments: FeatureValueMap::default(),
            annotation: FeatureValueMap::default(),
            media,
            layer: None,
        }
    }

    /// The map of the block type `kind`.
    pub fn block(&self, kind: FeatureValueType) -> &FeatureValueMap {
        match kind {
            FeatureValueType::Stylistic => &self.stylistic,
            FeatureValueType::Styleset => &self.styleset,
            FeatureValueType::CharacterVariant => &self.character_variant,
            FeatureValueType::Swash => &self.swash,
            FeatureValueType::Ornaments => &self.ornaments,
            FeatureValueType::Annotation => &self.annotation,
        }
    }

    fn block_mut(&mut self, kind: FeatureValueType) -> &mut FeatureValueMap {
        match kind {
            FeatureValueType::Stylistic => &mut self.stylistic,
            FeatureValueType::Styleset => &mut self.styleset,
            FeatureValueType::CharacterVariant => &mut self.character_variant,
            FeatureValueType::Swash => &mut self.swash,
            FeatureValueType::Ornaments => &mut self.ornaments,
            FeatureValueType::Annotation => &mut self.annotation,
        }
    }

    /// Names defined across all six blocks.
    pub fn name_count(&self) -> usize {
        [
            self.stylistic.len(),
            self.styleset.len(),
            self.character_variant.len(),
            self.swash.len(),
            self.ornaments.len(),
            self.annotation.len(),
        ]
        .into_iter()
        .sum()
    }
}

/// `font-variant-alternates` (CSS Fonts 4 §6.8): the named alternate selections. The empty
/// default is `normal`. The computed value keeps the names (it is "as specified"); the cascade
/// resolves them against `@font-feature-values` into features for the element's families.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FontVariantAlternates {
    /// `historical-forms`: the `hist` feature.
    pub historical_forms: bool,
    /// `stylistic(<name>)`: the `salt` feature with the name's index as its value.
    pub stylistic: Option<Arc<str>>,
    /// `styleset(<name>#)`: one `ss<index>` feature per index of each name.
    pub styleset: Vec<Arc<str>>,
    /// `character-variant(<name>#)`: one `cv<index>` feature per name.
    pub character_variant: Vec<Arc<str>>,
    /// `swash(<name>)`: the `swsh` and `cswh` features with the name's index as value.
    pub swash: Option<Arc<str>>,
    /// `ornaments(<name>)`: the `ornm` feature with the name's index as value.
    pub ornaments: Option<Arc<str>>,
    /// `annotation(<name>)`: the `nalt` feature with the name's index as value.
    pub annotation: Option<Arc<str>>,
}

impl FontVariantAlternates {
    /// Whether this is `normal` (no alternate is selected).
    pub fn is_normal(&self) -> bool {
        !self.historical_forms
            && self.stylistic.is_none()
            && self.styleset.is_empty()
            && self.character_variant.is_empty()
            && self.swash.is_none()
            && self.ornaments.is_none()
            && self.annotation.is_none()
    }
}

/// Name references in `v`: one per single-name component or list entry.
fn ref_count(v: &FontVariantAlternates) -> usize {
    usize::from(v.stylistic.is_some())
        + v.styleset.len()
        + v.character_variant.len()
        + usize::from(v.swash.is_some())
        + usize::from(v.ornaments.is_some())
        + usize::from(v.annotation.is_some())
}

fn name_arg(args: &[Token]) -> Option<Arc<str>> {
    let [Token::Ident(name)] = args else {
        return None;
    };
    (name.len() <= MAX_FEATURE_NAME_BYTES).then(|| Arc::from(name.as_str()))
}

fn set_name(slot: &mut Option<Arc<str>>, args: &[Token]) -> Option<()> {
    let name = name_arg(args)?;
    if slot.replace(name).is_some() {
        return None;
    }
    Some(())
}

fn set_names(slot: &mut Vec<Arc<str>>, args: &[Token]) -> Option<()> {
    if !slot.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for entry in args.split(|t| *t == Token::Comma) {
        let [Token::Ident(name)] = entry else {
            return None;
        };
        if name.is_empty() || name.len() > MAX_FEATURE_NAME_BYTES || out.len() >= MAX_ALTERNATE_REFS
        {
            return None;
        }
        out.push(Arc::from(name.as_str()));
    }
    if out.is_empty() {
        return None;
    }
    *slot = out;
    Some(())
}

/// Parses one component of a `font-variant-alternates` value: `historical-forms` or one of the
/// six functions. `None` for an invalid component or one whose kind is already set.
fn parse_alternates_part(part: &[Token], v: &mut FontVariantAlternates) -> Option<()> {
    match part {
        [Token::Ident(k)] if k.eq_ignore_ascii_case("historical-forms") => {
            if std::mem::replace(&mut v.historical_forms, true) {
                return None;
            }
        }
        [Token::Function(name), inner @ .., Token::RParen] => {
            let args: Vec<Token> = inner
                .iter()
                .filter(|t| **t != Token::Whitespace)
                .cloned()
                .collect();
            match name.to_ascii_lowercase().as_str() {
                "stylistic" => set_name(&mut v.stylistic, &args)?,
                "swash" => set_name(&mut v.swash, &args)?,
                "ornaments" => set_name(&mut v.ornaments, &args)?,
                "annotation" => set_name(&mut v.annotation, &args)?,
                "styleset" => set_names(&mut v.styleset, &args)?,
                "character-variant" => set_names(&mut v.character_variant, &args)?,
                _ => return None,
            }
        }
        _ => return None,
    }
    Some(())
}

fn check_refs(v: &FontVariantAlternates) -> Option<()> {
    (ref_count(v) <= MAX_ALTERNATE_REFS).then_some(())
}

/// `normal | [ stylistic(<name>) || historical-forms || styleset(<name>#) ||
/// character-variant(<name>#) || swash(<name>) || ornaments(<name>) || annotation(<name>) ]`.
pub(crate) fn parse_variant_alternates(toks: &[Token]) -> Option<FontVariantAlternates> {
    let mut v = FontVariantAlternates::default();
    if let [Token::Ident(k)] = toks
        && k.eq_ignore_ascii_case("normal")
    {
        return Some(v);
    }
    if toks.is_empty() {
        return None;
    }
    for part in components(toks)? {
        parse_alternates_part(part, &mut v)?;
    }
    check_refs(&v)?;
    Some(v)
}

/// The longhands of one `font-variant` shorthand value (CSS Fonts 4 §6.1). The all-default
/// value is `normal`.
#[derive(Debug, PartialEq)]
pub(crate) struct FontVariantShorthand {
    pub caps: crate::FontVariantCaps,
    pub alternates: FontVariantAlternates,
    pub ligatures: crate::FontVariantLigatures,
    pub numeric: crate::FontVariantNumeric,
    pub east_asian: crate::FontVariantEastAsian,
    pub position: crate::FontVariantPosition,
    pub emoji: crate::FontVariantEmoji,
}

/// `normal | none | [ <font-variant-ligatures> || <font-variant-caps>
/// || <font-variant-alternates> || <font-variant-numeric> || <font-variant-east-asian>
/// || <font-variant-position> || <font-variant-emoji> ]`: the keywords of every
/// sub-property in any order, each group at most once. `normal` and `none` must stand alone:
/// `none` turns the ligatures off (and resets every other sub-property). The ligatures and
/// numeric keywords share this parser with their longhands
/// (`font_features::{push_ligature, push_numeric}`).
pub(crate) fn parse_font_variant_shorthand(toks: &[Token]) -> Option<FontVariantShorthand> {
    use crate::FontVariantCaps::{self, Normal};
    use crate::FontVariantEmoji;
    use crate::FontVariantPosition;
    let defaults = || FontVariantShorthand {
        caps: Normal,
        alternates: FontVariantAlternates::default(),
        ligatures: crate::FontVariantLigatures::default(),
        numeric: crate::FontVariantNumeric::default(),
        east_asian: crate::FontVariantEastAsian::default(),
        position: FontVariantPosition::Normal,
        emoji: FontVariantEmoji::Normal,
    };
    if let [Token::Ident(k)] = toks {
        let d = defaults();
        match k.to_ascii_lowercase().as_str() {
            "normal" => return Some(d),
            "none" => {
                return Some(FontVariantShorthand {
                    ligatures: crate::FontVariantLigatures {
                        common: Some(false),
                        discretionary: Some(false),
                        historical: Some(false),
                        contextual: Some(false),
                    },
                    ..d
                });
            }
            _ => {}
        }
    }
    if toks.is_empty() {
        return None;
    }
    let mut out = defaults();
    let mut caps: Option<FontVariantCaps> = None;
    let mut position: Option<FontVariantPosition> = None;
    let mut emoji: Option<FontVariantEmoji> = None;
    for part in components(toks)? {
        match part {
            [Token::Ident(k)] => {
                let lower = k.to_ascii_lowercase();
                match lower.as_str() {
                    k if FontVariantCaps::keyword(k).is_some() => {
                        let c = FontVariantCaps::keyword(k)?;
                        if caps.replace(c).is_some() {
                            return None;
                        }
                    }
                    "sub" | "super" => {
                        let p = if lower == "sub" {
                            FontVariantPosition::Sub
                        } else {
                            FontVariantPosition::Super
                        };
                        if position.replace(p).is_some() {
                            return None;
                        }
                    }
                    "text" | "emoji" | "unicode" => {
                        let e = match lower.as_str() {
                            "text" => FontVariantEmoji::Text,
                            "emoji" => FontVariantEmoji::Emoji,
                            _ => FontVariantEmoji::Unicode,
                        };
                        if emoji.replace(e).is_some() {
                            return None;
                        }
                    }
                    "jis78" | "jis83" | "jis90" | "jis04" | "simplified" | "traditional"
                    | "full-width" | "proportional-width" | "ruby" => {
                        crate::font_features::push_east_asian(&mut out.east_asian, &lower)?;
                    }
                    "historical-forms" => parse_alternates_part(part, &mut out.alternates)?,
                    "none" => return None,
                    _ => {
                        // A `font-variant-ligatures` or `font-variant-numeric` keyword.
                        if push_ligature(&mut out.ligatures, &lower).is_none()
                            && push_numeric(&mut out.numeric, &lower).is_none()
                        {
                            return None;
                        }
                    }
                }
            }
            _ => parse_alternates_part(part, &mut out.alternates)?,
        }
    }
    check_refs(&out.alternates)?;
    out.caps = caps.unwrap_or(Normal);
    out.position = position.unwrap_or(FontVariantPosition::Normal);
    out.emoji = emoji.unwrap_or(FontVariantEmoji::Normal);
    Some(out)
}

// ---------- parsing `@font-feature-values` ----------

fn parse_feature_value_block(
    kind: FeatureValueType,
    body: &[Token],
    rule: &mut FontFeatureValues,
    diags: &mut Vec<String>,
) {
    let mut i = 0;
    while i < body.len() {
        if matches!(body[i], Token::Whitespace | Token::Semicolon) {
            i += 1;
            continue;
        }
        let end = find_semicolon(body, i);
        let toks: Vec<Token> = body[i..end]
            .iter()
            .filter(|t| **t != Token::Whitespace)
            .cloned()
            .collect();
        i = end + 1;
        if toks.is_empty() {
            continue;
        }
        let [Token::Ident(name), Token::Colon, v @ ..] = toks.as_slice() else {
            diags.push(format!("invalid declaration in @{} dropped", kind.as_str()));
            continue;
        };
        if name.is_empty() || name.len() > MAX_FEATURE_NAME_BYTES || v.len() > MAX_FEATURE_INDEXES {
            diags.push(format!(
                "invalid value for @{} name `{name}`",
                kind.as_str()
            ));
            continue;
        }
        let mut values = Vec::with_capacity(v.len());
        let mut ok = true;
        for t in v {
            match t {
                Token::Number {
                    value,
                    is_int: true,
                } if *value >= 0.0 && value.is_finite() => {
                    values.push(if *value >= f64::from(u32::MAX) {
                        u32::MAX
                    } else {
                        *value as u32
                    })
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        let arity_ok = ok
            && !values.is_empty()
            && match kind {
                FeatureValueType::Styleset => values.len() <= MAX_FEATURE_INDEXES,
                FeatureValueType::CharacterVariant => values.len() <= 2,
                _ => values.len() == 1,
            };
        if !arity_ok {
            diags.push(format!(
                "invalid value for @{} name `{name}`",
                kind.as_str()
            ));
            continue;
        }
        let total = rule.name_count();
        let map = rule.block_mut(kind);
        if !map.contains(name) && total >= MAX_FEATURE_NAMES {
            diags.push(format!(
                "declaration `{name}` dropped: @font-feature-values has more than {MAX_FEATURE_NAMES} names"
            ));
            continue;
        }
        map.set(Arc::from(name.as_str()), values);
    }
}

fn valid_display(t: &[Token]) -> bool {
    matches!(
        t,
        [Token::Ident(k)]
            if matches!(
                k.to_ascii_lowercase().as_str(),
                "auto" | "block" | "swap" | "fallback" | "optional"
            )
    )
}

/// Parses `@font-feature-values <family-name># { ... }`. `None` for a rule with an invalid
/// prelude (no families, a generic or CSS-wide name, too many families). Invalid declarations
/// and unknown child blocks are dropped with diagnostics.
pub(crate) fn parse_font_feature_values_rule(
    prelude: &[Token],
    body: &[Token],
    media: Option<usize>,
    diags: &mut Vec<String>,
) -> Option<FontFeatureValues> {
    let prelude = trim_whitespace(prelude);
    if prelude.is_empty() {
        diags.push("@font-feature-values without a family dropped".into());
        return None;
    }
    let mut families: Vec<String> = Vec::new();
    for entry in prelude.split(|t| *t == Token::Comma) {
        let toks: Vec<Token> = entry
            .iter()
            .filter(|t| **t != Token::Whitespace)
            .cloned()
            .collect();
        let Some(name) = family_name(&toks) else {
            diags.push("@font-feature-values dropped: invalid family name".into());
            return None;
        };
        let lower = name.to_ascii_lowercase();
        if GENERIC_FAMILIES.contains(&lower.as_str())
            || lower == "revert-layer"
            || lower == "revert"
            || lower == "default"
        {
            diags.push(format!(
                "@font-feature-values dropped: `{name}` is not a named family"
            ));
            return None;
        }
        if families.len() >= MAX_FEATURE_FAMILIES {
            diags.push(format!(
                "@font-feature-values dropped: more than {MAX_FEATURE_FAMILIES} families"
            ));
            return None;
        }
        families.push(name);
    }
    let mut rule = FontFeatureValues::blank(families, media);
    let mut i = 0;
    while i < body.len() {
        match &body[i] {
            Token::Whitespace | Token::Semicolon => i += 1,
            Token::AtKeyword(name) => {
                let mut j = i + 1;
                while j < body.len() && !matches!(body[j], Token::LBrace | Token::Semicolon) {
                    j = if opens_block(&body[j]) {
                        skip_block(body, j).0
                    } else {
                        j + 1
                    };
                }
                if body.get(j) != Some(&Token::LBrace) {
                    diags.push(format!(
                        "@font-feature-values block `@{name}` without a block dropped"
                    ));
                    i = (j + 1).min(body.len());
                    continue;
                }
                let (end, closed) = skip_block(body, j);
                let inner = &body[j + 1..end - usize::from(closed)];
                match FeatureValueType::from_name(name) {
                    Some(kind) => parse_feature_value_block(kind, inner, &mut rule, diags),
                    None => diags.push(format!(
                        "unsupported @font-feature-values block `@{name}` skipped"
                    )),
                }
                i = end;
            }
            Token::Ident(_) => {
                let end = find_semicolon(body, i);
                let decl: Vec<Token> = body[i..end]
                    .iter()
                    .filter(|t| **t != Token::Whitespace)
                    .cloned()
                    .collect();
                i = end + 1;
                match decl.as_slice() {
                    [Token::Ident(d), Token::Colon, v @ ..]
                        if d.eq_ignore_ascii_case("font-display") =>
                    {
                        if !valid_display(v) {
                            diags.push(
                                "invalid value for @font-feature-values descriptor `font-display`"
                                    .into(),
                            );
                        }
                    }
                    [Token::Ident(d), Token::Colon, ..] => diags.push(format!(
                        "unsupported @font-feature-values descriptor `{}`",
                        d.to_ascii_lowercase()
                    )),
                    _ => diags.push("invalid declaration in @font-feature-values dropped".into()),
                }
            }
            _ => {
                let end = find_semicolon(body, i);
                diags.push("invalid content in @font-feature-values dropped".into());
                i = end + 1;
            }
        }
    }
    Some(rule)
}

// ---------- resolving names to OpenType features ----------

fn two_digit(prefix: [u8; 2], n: u32) -> [u8; 4] {
    let n = n.min(99);
    [
        prefix[0],
        prefix[1],
        b'0' + (n / 10) as u8,
        b'0' + (n % 10) as u8,
    ]
}

/// The last-defined indexes of (`kind`, `name`) for the element's families: the first family
/// (in `font-family` order) that defines it wins; within a family, later rules win.
fn lookup<'a>(
    kind: FeatureValueType,
    name: &str,
    families: &[String],
    rules: &'a [FontFeatureValues],
    family_index: &HashMap<String, Vec<usize>>,
) -> Option<&'a [u32]> {
    for family in families {
        let Some(indices) = family_index.get(&family.to_ascii_lowercase()) else {
            continue;
        };
        for &i in indices.iter().rev() {
            if let Some(values) = rules[i].block(kind).get(name) {
                return Some(values);
            }
        }
    }
    None
}

/// Resolves a computed `font-variant-alternates` for an element with the named families
/// `families` against the `@font-feature-values` rules `rules` (`family_index` maps a lowercase
/// family name to the indexes of the rules that name it, in source order). Names with no
/// definition add no feature. At most [`MAX_ALTERNATE_FEATURES`] features are returned.
pub(crate) fn resolve(
    alternates: &FontVariantAlternates,
    families: &[String],
    rules: &[FontFeatureValues],
    family_index: &HashMap<String, Vec<usize>>,
) -> Arc<[([u8; 4], u32)]> {
    if alternates.is_normal() || families.is_empty() || rules.is_empty() {
        return Arc::from([]);
    }
    let mut out: Vec<([u8; 4], u32)> = Vec::new();
    let mut push = |tag: &[u8; 4], value: u32| {
        if out.len() < MAX_ALTERNATE_FEATURES {
            out.push((*tag, value));
        }
    };
    if let Some(name) = &alternates.stylistic
        && let Some(value) = lookup(
            FeatureValueType::Stylistic,
            name,
            families,
            rules,
            family_index,
        )
        .and_then(|v| v.first())
    {
        push(b"salt", *value);
    }
    if alternates.historical_forms {
        push(b"hist", 1);
    }
    for name in &alternates.styleset {
        if let Some(values) = lookup(
            FeatureValueType::Styleset,
            name,
            families,
            rules,
            family_index,
        ) {
            for &n in values {
                if (1..=99).contains(&n) {
                    push(&two_digit(*b"ss", n), 1);
                }
            }
        }
    }
    for name in &alternates.character_variant {
        if let Some(values) = lookup(
            FeatureValueType::CharacterVariant,
            name,
            families,
            rules,
            family_index,
        ) && let Some(&index) = values.first()
            && (1..=99).contains(&index)
        {
            let value = values.get(1).copied().unwrap_or(1);
            push(&two_digit(*b"cv", index), value);
        }
    }
    if let Some(name) = &alternates.swash
        && let Some(value) = lookup(FeatureValueType::Swash, name, families, rules, family_index)
            .and_then(|v| v.first())
    {
        push(b"swsh", *value);
        push(b"cswh", *value);
    }
    if let Some(name) = &alternates.ornaments
        && let Some(value) = lookup(
            FeatureValueType::Ornaments,
            name,
            families,
            rules,
            family_index,
        )
        .and_then(|v| v.first())
    {
        push(b"ornm", *value);
    }
    if let Some(name) = &alternates.annotation
        && let Some(value) = lookup(
            FeatureValueType::Annotation,
            name,
            families,
            rules,
            family_index,
        )
        .and_then(|v| v.first())
    {
        push(b"nalt", *value);
    }
    Arc::from(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feature_value_types_round_trip_names() {
        for k in [
            FeatureValueType::Stylistic,
            FeatureValueType::Styleset,
            FeatureValueType::CharacterVariant,
            FeatureValueType::Swash,
            FeatureValueType::Ornaments,
            FeatureValueType::Annotation,
        ] {
            assert_eq!(FeatureValueType::from_name(k.as_str()), Some(k));
            assert_eq!(
                FeatureValueType::from_name(&k.as_str().to_ascii_uppercase()),
                Some(k)
            );
        }
        assert_eq!(FeatureValueType::from_name("historical-forms"), None);
    }

    #[test]
    fn feature_value_map_keeps_order_and_replaces_in_place() {
        let mut m = FeatureValueMap::default();
        m.set(Arc::from("b"), vec![1]);
        m.set(Arc::from("a"), vec![2]);
        m.set(Arc::from("b"), vec![3, 4]);
        assert_eq!(m.len(), 2);
        assert_eq!(m.get("b"), Some(&[3, 4][..]));
        assert_eq!(m.get("a"), Some(&[2][..]));
        assert_eq!(m.get("B"), None);
        assert_eq!(
            m.iter().collect::<Vec<_>>(),
            [("b", &[3, 4][..]), ("a", &[2][..])]
        );
    }
}
