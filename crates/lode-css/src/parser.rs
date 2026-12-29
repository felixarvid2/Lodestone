//! Stylesheet and declaration-list parsing (CSS Syntax 3 §5, with the recovery rules).
//!
//! The parser is iterative: blocks are skipped with an explicit closer stack, and rule bodies
//! are parsed as flat declaration lists unless they contain a `{` block (CSS Nesting 1, see
//! [`RuleParser::nested_body`]), so arbitrarily deep `{[(` nesting cannot overflow the call
//! stack. `@media`, `@container`, `@supports`, `@layer` and `@scope` nest rule lists, and style
//! rules nest style rules, those at-rules, `@starting-style` and `@scope`, with recursion bounded
//! by `MAX_MEDIA_DEPTH` (they share one depth counter).

use std::sync::Arc;

use crate::counter_style::{MAX_COUNTER_STYLE_RULES, SheetCounterStyle, parse_counter_style_rule};
use crate::custom::{
    PendingValue, contains_if, contains_substitution, contains_var_env, is_custom_property_name,
    parse_custom_value_with, parse_template_with, trim_whitespace,
};
use crate::font_face::{MAX_FONT_FACE_RULES, SheetFontFace, parse_font_face_rule};
use crate::font_feature_values::{MAX_FONT_FEATURE_VALUES_RULES, parse_font_feature_values_rule};
use crate::media::{
    ContainerQuery, MediaQueryList, parse_container_prelude, parse_media_query_list,
};
use crate::properties::{DeclKind, Declaration, longhands_of, parse_property};
use crate::registered::{MAX_PROPERTY_RULES, SheetProperty, parse_property_rule};
use crate::selector::{
    Namespaces, NestParent, Selector, parse_nested_selector_list_syntax,
    parse_relative_selector_list_with, parse_selector_list_with, scope_declaration_selector,
};
use crate::tokenizer::{Token, tokenize};

/// Rules are dropped (with one diagnostic) once a stylesheet holds this many selectors:
/// matching cost grows with the number of candidate selectors per element.
pub(crate) const MAX_SELECTORS_PER_SHEET: usize = 65_536;

/// A style rule: selector list plus declarations.
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// Innermost enclosing `@media` or `@container` block (index into the sheet's media list).
    pub media: Option<usize>,
    /// Innermost enclosing `@layer` (index into the sheet's layer list); `None` is unlayered.
    pub layer: Option<usize>,
    /// Innermost enclosing `@scope` (index into the sheet's scope list); `None` is unscoped.
    pub scope: Option<usize>,
    /// Inside an `@starting-style` block (CSS Transitions 2 §3.3): the rule applies only to
    /// starting styles, never to the after-change style (see `transition.rs`).
    pub starting: bool,
}

/// A kept `@position-try` rule (CSS Anchor Positioning 1 §4.2).
#[derive(Clone, Debug)]
pub(crate) struct SheetPositionTry {
    pub name: Arc<str>,
    pub declarations: Vec<Declaration>,
    /// Innermost enclosing `@media` or `@container` block.
    pub media: Option<usize>,
}

/// Most `@position-try` rules kept per stylesheet; later ones are dropped.
pub(crate) const MAX_POSITION_TRY_RULES: usize = 1024;

/// `@scope` blocks kept per stylesheet; later ones are dropped with one diagnostic.
pub(crate) const MAX_SCOPE_BLOCKS: usize = 64;
/// `@scope` blocks nested inside each other deeper than this are dropped.
pub(crate) const MAX_SCOPE_DEPTH: usize = 8;

/// A kept `@scope` block (CSS Cascade 6 §2.5). Its selectors are relative to the scoping root
/// (see `selector::parse_relative_selector_list`) when it is nested in another `@scope`.
#[derive(Clone, Debug)]
pub(crate) struct ScopeBlock {
    /// The enclosing `@scope`, if any (always an earlier entry).
    pub parent: Option<usize>,
    /// `<scope-start>`; `None` for the prelude-less form (the root is the parent of the
    /// stylesheet's owner node).
    pub start: Option<Vec<Selector>>,
    /// `<scope-end>`, relative to the scoping root; empty when there is no limit.
    pub end: Vec<Selector>,
}

/// Compounds that expanding `&` in nested rules may add to one stylesheet (the sum, over all
/// nested selectors, of the parent selector's size per `&`); a nested rule beyond it is dropped.
/// A selector with `&` is also limited like any selector (`MAX_SELECTOR_NODES` compounds and
/// `MAX_NESTING` levels of `:is()`), which together bound the memory a small source can expand
/// to (`.a, .b { & &, & & { ... } }` repeated).
pub(crate) const MAX_NESTING_NODES: usize = 1 << 18;

/// Layers kept per stylesheet (and, merged, per document and origin); further ones are dropped
/// together with their rules.
pub(crate) const MAX_LAYERS: usize = 1024;
/// `@layer` rules (statements and blocks) kept per stylesheet.
pub(crate) const MAX_LAYER_RULES: usize = 4096;
/// Longest layer name component, in bytes.
pub(crate) const MAX_LAYER_NAME_BYTES: usize = 256;

/// A layer of a sheet: its parent (always an earlier entry) and name (`None` is anonymous).
/// Layers are listed in order of first appearance.
#[derive(Clone, Debug)]
pub(crate) struct LayerNode {
    pub parent: Option<usize>,
    pub name: Option<Arc<str>>,
}

/// An occurrence of a layer (in a statement, block name or ancestor chain) inside `media`.
/// Occurrences in a `@media` block that does not apply do not establish layer order.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayerEvent {
    pub media: Option<usize>,
    pub layer: usize,
}

/// Everything `parse_rules` produces.
pub(crate) struct ParsedRules {
    pub rules: Vec<Rule>,
    pub media: Vec<MediaBlock>,
    pub layers: Vec<LayerNode>,
    pub layer_events: Vec<LayerEvent>,
    pub scopes: Vec<ScopeBlock>,
    pub counter_styles: Vec<SheetCounterStyle>,
    pub keyframes: Vec<crate::animation::Keyframes>,
    pub font_faces: Vec<SheetFontFace>,
    pub position_tries: Vec<SheetPositionTry>,
    pub pages: Vec<crate::PageRule>,
    pub palettes: Vec<crate::FontPaletteValues>,
    pub feature_values: Vec<crate::FontFeatureValues>,
    pub properties: Vec<SheetProperty>,
    pub imports: Vec<ImportRule>,
}

/// Most `@import` rules kept per stylesheet (later ones are dropped with a diagnostic).
pub const MAX_IMPORTS_PER_SHEET: usize = 256;

/// The cascade layer an `@import` places its sheet's rules in (CSS Cascade 5 §2.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportLayer {
    /// The bare `layer` keyword: a new anonymous layer for this import.
    Anonymous,
    /// `layer(<name>)`: the named layer, one entry per dotted component (`a.b` is two).
    Named(Vec<String>),
}

/// An `@import` at the top of a stylesheet: the (unresolved) URL, the media condition and the
/// cascade layer (if any) its rules go in.
#[derive(Clone, Debug)]
pub struct ImportRule {
    pub href: String,
    pub media: crate::MediaCondition,
    /// `layer` or `layer(<name>)`, if the import names a layer.
    pub layer: Option<ImportLayer>,
    // Named layer order statements at the start of the importing sheet.
    pub(crate) prefix: Option<(usize, usize, usize)>,
}

/// `toks[i]` must open a block (`{`, `(`, `[` or a function). Returns the index just after the
/// block and whether it was closed (as opposed to ended by EOF).
pub(crate) fn skip_block(toks: &[Token], i: usize) -> (usize, bool) {
    let mut stack: Vec<char> = Vec::new();
    let mut j = i;
    while j < toks.len() {
        let closer = match &toks[j] {
            Token::LBrace => {
                stack.push('}');
                None
            }
            Token::LParen | Token::Function(_) => {
                stack.push(')');
                None
            }
            Token::LBracket => {
                stack.push(']');
                None
            }
            Token::RBrace => Some('}'),
            Token::RParen => Some(')'),
            Token::RBracket => Some(']'),
            _ => None,
        };
        if let Some(c) = closer
            && stack.last() == Some(&c)
        {
            stack.pop();
            if stack.is_empty() {
                return (j + 1, true);
            }
        }
        j += 1;
    }
    (toks.len(), false)
}

pub(crate) fn opens_block(t: &Token) -> bool {
    matches!(
        t,
        Token::LBrace | Token::LParen | Token::LBracket | Token::Function(_)
    )
}

/// Skips an at-rule starting at `toks[i]` (the at-keyword); returns the index after it.
pub(crate) fn skip_at_rule(toks: &[Token], i: usize) -> usize {
    let mut j = i + 1;
    while j < toks.len() {
        match &toks[j] {
            Token::Semicolon => return j + 1,
            t if opens_block(t) => {
                let end = skip_block(toks, j).0;
                if matches!(t, Token::LBrace) {
                    return end;
                }
                j = end;
            }
            _ => j += 1,
        }
    }
    toks.len()
}

/// Whether `toks` holds a `{` block outside any other bracket (a nested rule, or a custom
/// property value with braces).
fn has_block(toks: &[Token]) -> bool {
    let mut j = 0;
    while j < toks.len() {
        match &toks[j] {
            Token::LBrace => return true,
            t if opens_block(t) => j = skip_block(toks, j).0,
            _ => j += 1,
        }
    }
    false
}

/// Index of the next top-level `;` at or after `i` (or `toks.len()`).
pub(crate) fn find_semicolon(toks: &[Token], mut i: usize) -> usize {
    while i < toks.len() {
        match &toks[i] {
            Token::Semicolon => return i,
            t if opens_block(t) => i = skip_block(toks, i).0,
            _ => i += 1,
        }
    }
    toks.len()
}

/// Appends the declarations of the one declaration `toks`, without the quirks of quirks mode.
/// Appends the declarations of the one declaration `toks`, without the quirks of quirks mode,
/// with the stylesheet's `@namespace` map for `attr()` names.
pub(crate) fn parse_one_declaration_with(
    toks: &[Token],
    diags: &mut Vec<String>,
    out: &mut Vec<Declaration>,
    ns: &Namespaces,
) {
    let first = out.len();
    parse_with_quirks_with(toks, diags, out, ns);
    if out[first..].iter().any(|d| d.quirk) {
        out.truncate(first);
    }
}

/// [`parse_with_quirks_with`] with no namespace map.
pub(crate) fn parse_with_quirks(
    toks: &[Token],
    diags: &mut Vec<String>,
    out: &mut Vec<Declaration>,
) {
    parse_with_quirks_with(toks, diags, out, &Namespaces::default());
}

/// [`parse_one_declaration_with`] that keeps a declaration valid in quirks mode only, marked.
pub(crate) fn parse_with_quirks_with(
    toks: &[Token],
    diags: &mut Vec<String>,
    out: &mut Vec<Declaration>,
    ns: &Namespaces,
) {
    let Some(Token::Ident(raw_name)) = toks.first() else {
        return;
    };
    if raw_name.starts_with("--") {
        parse_custom_declaration(raw_name, &toks[1..], diags, out, ns);
        return;
    }
    let written = raw_name.to_ascii_lowercase();
    let (written, mut quirk) = match written.strip_prefix(crate::quirks::PREFIX) {
        Some(name) => (name.to_owned(), true),
        None => (written, false),
    };
    let name = crate::standard_name(&written);
    let mut tokens = toks[1..].iter().filter(|t| **t != Token::Whitespace);
    if tokens.next() != Some(&Token::Colon) {
        diags.push(format!("declaration `{name}`: expected `:`"));
        return;
    }
    let mut rest = Vec::with_capacity(toks.len());
    rest.extend(tokens.cloned());
    let mut important = false;
    if let [.., Token::Delim('!'), Token::Ident(i)] = rest.as_slice()
        && i.eq_ignore_ascii_case("important")
    {
        important = true;
        rest.truncate(rest.len() - 2);
    }
    if written == "-webkit-mask-composite" {
        crate::mask::standard_composite(&mut rest);
    }
    match crate::logical::expand(name, &rest) {
        Some(_) if quirk => diags.push(format!("declaration `{written}`: unknown property")),
        None => {
            let mut parsed = physical_declarations(name, &rest, important, ns);
            if parsed.is_err()
                && let Some(plain) = crate::quirks::plain_value(name, &rest)
                && let Ok(decls) = physical_declarations(name, &plain, important, ns)
            {
                diags.push(format!("declaration `{name}`: valid in quirks mode only"));
                quirk = true;
                parsed = Ok(decls);
            }
            match parsed {
                Ok(decls) => out.extend(decls.into_iter().map(|d| Declaration { quirk, ..d })),
                Err(e) => diags.push(e),
            }
        }
        Some(Err(e)) => diags.push(e),
        Some(Ok(subs)) => match logical_declarations(&subs, important, ns) {
            Ok(decls) => out.extend(decls),
            Err(e) => diags.push(format!("{name}: {e}")),
        },
    }
}

/// The declarations of the physical (or shorthand) property `name`.
fn physical_declarations(
    name: &str,
    rest: &[Token],
    important: bool,
    ns: &Namespaces,
) -> Result<Vec<Declaration>, String> {
    // Preserve lazy generated-content attribute reads for simple attr(name).
    // For a type or fallback expand the entire value at computed-value time,
    // with the same taint checks and expansion budget as any other property.
    let is_content = name.eq_ignore_ascii_case("content")
        && !rest.iter().enumerate().any(|(i, t)| {
            matches!(t, Token::Function(n) if n.eq_ignore_ascii_case("attr"))
                && !matches!(&rest[i + 1..], [Token::Ident(_), Token::RParen, ..])
        });
    let subst = if is_content {
        // `content` keeps untyped `attr(name)` for box generation, so only the substitution
        // functions that must run at computed-value time trigger a template here.
        contains_var_env(rest) || contains_if(rest)
    } else {
        contains_substitution(rest)
    };
    if subst {
        // Valid at parse time if the property exists and the substitution syntax is right;
        // the value is parsed after substitution, at computed-value time.
        let Some(props) = longhands_of(name) else {
            return Err(format!("unsupported property `{name}`"));
        };
        return match parse_template_with(rest, !is_content, ns) {
            Ok(Some(template)) => {
                let pending = Arc::new(PendingValue {
                    property: name.into(),
                    pair_end: None,
                    template,
                });
                Ok(props
                    .into_iter()
                    .map(|p| Declaration {
                        kind: DeclKind::Pending(p, pending.clone()),
                        important,
                        quirk: false,
                    })
                    .collect())
            }
            Ok(None) => Err(format!("invalid value for `{name}`")),
            Err(e) => Err(format!("invalid value for `{name}`: {e}")),
        };
    }
    let mut longhands = Vec::new();
    parse_property(name, rest, &mut longhands)?;
    Ok(longhands
        .into_iter()
        .map(|(prop, value)| Declaration {
            kind: DeclKind::Longhand(prop, value),
            important,
            quirk: false,
        })
        .collect())
}

/// Declarations for the per-side parts of a logical declaration. A part whose physical name
/// depends on the writing mode or `direction` becomes one [`DeclKind::Logical`] per longhand.
fn logical_declarations(
    subs: &[crate::logical::Sub],
    important: bool,
    ns: &Namespaces,
) -> Result<Vec<Declaration>, String> {
    let mut all = Vec::new();
    for sub in subs {
        // Parse each distinct physical name once (block-axis names repeat across directions).
        let mut parsed: [Option<Vec<DeclKind>>; crate::logical::FLOWS] =
            std::array::from_fn(|_| None);
        for (i, name) in sub.names.iter().enumerate() {
            if let Some(j) = sub.names[..i].iter().position(|n| n == name) {
                parsed[i] = parsed[j].clone();
                continue;
            }
            let mut decls = physical_declarations(name, &sub.toks, important, ns)?;
            if let Some(end) = sub.pair_end {
                for decl in &mut decls {
                    if let DeclKind::Pending(_, value) = &mut decl.kind {
                        Arc::make_mut(value).pair_end = Some(end);
                    }
                }
            }
            parsed[i] = Some(decls.into_iter().map(|d| d.kind).collect());
        }
        let len = |p: &Option<Vec<DeclKind>>| p.as_ref().map_or(0, Vec::len);
        let count = parsed.first().map_or(0, len);
        if parsed.iter().any(|p| len(p) != count) {
            return Err("invalid value".into());
        }
        for k in 0..count {
            let mut kinds = Vec::with_capacity(crate::logical::FLOWS);
            for p in &parsed {
                let kind = p
                    .as_ref()
                    .and_then(|v| v.get(k))
                    .cloned()
                    .ok_or_else(|| "invalid value".to_string())?;
                kinds.push(kind);
            }
            let Ok(kinds) = <[DeclKind; crate::logical::FLOWS]>::try_from(kinds) else {
                return Err("invalid value".into());
            };
            all.push(Declaration {
                kind: DeclKind::Logical(Box::new(kinds)),
                important,
                quirk: false,
            });
        }
    }
    Ok(all)
}

/// Parses `--name: value` (`toks` start after the name). The name keeps its case.
fn parse_custom_declaration(
    name: &str,
    toks: &[Token],
    diags: &mut Vec<String>,
    out: &mut Vec<Declaration>,
    ns: &Namespaces,
) {
    if !is_custom_property_name(name) {
        diags.push(format!("invalid custom property name `{name}`"));
        return;
    }
    let toks = trim_whitespace(toks);
    let [Token::Colon, value @ ..] = toks else {
        diags.push(format!("declaration `{name}`: expected `:`"));
        return;
    };
    let mut value = trim_whitespace(value);
    let mut important = false;
    if let [head @ .., Token::Ident(i)] = value
        && i.eq_ignore_ascii_case("important")
        && let [head @ .., Token::Delim('!')] = trim_whitespace(head)
    {
        important = true;
        value = head;
    }
    match parse_custom_value_with(value, ns) {
        Ok(v) => out.push(Declaration {
            kind: DeclKind::Custom(Arc::from(name), v),
            important,
            quirk: false,
        }),
        Err(e) => diags.push(format!("invalid value for `{name}`: {e}")),
    }
}

/// Parses a declaration-list body (rule block contents or a `style` attribute).
pub(crate) fn parse_declarations(toks: &[Token], diags: &mut Vec<String>) -> Vec<Declaration> {
    parse_declarations_with(toks, diags, &Namespaces::default())
}

/// [`parse_declarations`] with the stylesheet's `@namespace` map for namespaced `attr()` names.
pub(crate) fn parse_declarations_with(
    toks: &[Token],
    diags: &mut Vec<String>,
    ns: &Namespaces,
) -> Vec<Declaration> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Token::Whitespace | Token::Semicolon => i += 1,
            Token::AtKeyword(n) => {
                diags.push(format!("at-rule `@{n}` inside a declaration block ignored"));
                i = skip_at_rule(toks, i);
            }
            Token::Ident(_) => {
                let end = find_semicolon(toks, i);
                parse_with_quirks_with(&toks[i..end], diags, &mut out, ns);
                i = end + 1;
            }
            _ => {
                diags.push("invalid declaration dropped".into());
                i = find_semicolon(toks, i) + 1;
            }
        }
    }
    out
}

/// `@media` and `@supports` blocks nested deeper than this are dropped with a diagnostic.
pub(crate) const MAX_MEDIA_DEPTH: usize = 16;
/// `@media` blocks kept per stylesheet; later ones are dropped with one diagnostic.
pub(crate) const MAX_MEDIA_BLOCKS: usize = 4096;

/// A kept `@media` or `@container` block: its condition and the enclosing block, if any.
/// (Both share one list so that rules refer to the innermost block by one index and the
/// nesting depth and count caps cover both.)
#[derive(Clone, Debug)]
pub(crate) struct MediaBlock {
    pub parent: Option<usize>,
    pub cond: BlockCond,
}

/// The condition of a [`MediaBlock`].
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum BlockCond {
    /// `@media`: static for a viewport.
    Media(MediaQueryList),
    /// `@container`: depends on the element's query container (see the cascade).
    Container(ContainerQuery),
}

/// The nesting context of a style-rule body being parsed: the parent style rule (`&` expands
/// to its selector list) or the scoping root of an enclosing `@scope` (declarations match
/// `:where(:scope)` and nested rules are relative to the scoping root).
#[derive(Clone)]
enum NestFrame {
    Style(Arc<NestParent>),
    Scope,
}

impl NestFrame {
    fn parse_list(
        &self,
        prelude: &[Token],
        ns: &Namespaces,
    ) -> Result<(Vec<Selector>, usize), String> {
        match self {
            NestFrame::Style(parent) => parent.parse_list(prelude, ns),
            NestFrame::Scope => {
                parse_relative_selector_list_with(prelude, ns).map(|selectors| (selectors, 0))
            }
        }
    }

    fn declaration_selectors(&self) -> Vec<Selector> {
        match self {
            NestFrame::Style(parent) => parent.declaration_selectors(),
            NestFrame::Scope => vec![scope_declaration_selector()],
        }
    }
}

struct RuleParser<'a> {
    rules: Vec<Rule>,
    media: Vec<MediaBlock>,
    layers: Vec<LayerNode>,
    layer_events: Vec<LayerEvent>,
    scopes: Vec<ScopeBlock>,
    scopes_dropped: usize,
    /// The `@scope` the list being parsed sits in.
    scope: Option<usize>,
    layer_rules: usize,
    layer_rules_dropped: usize,
    counter_styles: Vec<SheetCounterStyle>,
    counter_styles_dropped: usize,
    keyframes: Vec<crate::animation::Keyframes>,
    font_faces: Vec<SheetFontFace>,
    position_tries: Vec<SheetPositionTry>,
    pages: Vec<crate::PageRule>,
    palettes: Vec<crate::FontPaletteValues>,
    feature_values: Vec<crate::FontFeatureValues>,
    feature_values_dropped: usize,
    font_faces_dropped: usize,
    position_tries_dropped: usize,
    properties: Vec<SheetProperty>,
    properties_dropped: usize,
    /// The next `parse_list` call is the sheet's top level (where `@import` may appear).
    at_top: bool,
    imports: Vec<ImportRule>,
    /// The `@namespace` declarations at the top of the sheet.
    namespaces: Namespaces,
    /// The `@layer` the list being parsed sits in.
    layer: Option<usize>,
    /// The list being parsed sits in an `@starting-style` block.
    starting: bool,
    selector_count: usize,
    /// Compounds added by `&` expansion so far (see [`MAX_NESTING_NODES`]).
    nesting_nodes: usize,
    nesting_dropped: usize,
    /// Enclosing style rules or `@scope` blocks while their bodies are parsed; while
    /// non-empty, rule lists are nested bodies.
    nest: Vec<NestFrame>,
    over_budget: usize,
    media_dropped: usize,
    diags: &'a mut Vec<String>,
}

impl RuleParser<'_> {
    /// Parses a rule list. `depth` is the number of enclosing `@media` / `@supports` blocks,
    /// `parent` the innermost `@media` one. Recursion only happens for those two, so it is at
    /// most [`MAX_MEDIA_DEPTH`] deep.
    fn parse_list(&mut self, toks: &[Token], depth: usize, parent: Option<usize>) {
        if !self.nest.is_empty() {
            // The block of a conditional group rule inside a style rule: declarations apply to
            // the style rule's selector.
            self.nested_body(toks, depth, parent, None);
            return;
        }
        let top = std::mem::take(&mut self.at_top);
        // `@import` is only valid after charset and leading layer statements, before other rules.
        let mut imports_ok = top;
        let mut saw_import = false;
        // `@namespace` must follow all `@import` rules and precede all other rules.
        let mut namespaces_ok = top;
        let mut saw_namespace = false;
        let mut i = 0;
        while i < toks.len() {
            if !matches!(&toks[i], Token::Whitespace | Token::Cdo | Token::Cdc)
                && !matches!(&toks[i], Token::AtKeyword(n)
                    if n.eq_ignore_ascii_case("import") || n.eq_ignore_ascii_case("charset")
                    || (!saw_import && n.eq_ignore_ascii_case("layer")
                        && toks.get(skip_at_rule(toks, i).saturating_sub(1)) == Some(&Token::Semicolon)))
            {
                imports_ok = false;
            }
            if !matches!(&toks[i], Token::Whitespace | Token::Cdo | Token::Cdc)
                && !matches!(&toks[i], Token::AtKeyword(n)
                    if n.eq_ignore_ascii_case("import")
                        || n.eq_ignore_ascii_case("charset")
                        || n.eq_ignore_ascii_case("namespace")
                        || (!saw_namespace && !saw_import && n.eq_ignore_ascii_case("layer")
                            && toks.get(skip_at_rule(toks,i).saturating_sub(1))==Some(&Token::Semicolon)))
            {
                namespaces_ok = false;
            }
            match &toks[i] {
                Token::Whitespace | Token::Cdo | Token::Cdc => i += 1,
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("charset") => {
                    // The encoding is decided by the loader; the rule itself has no effect.
                    i = skip_at_rule(toks, i);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("import") => {
                    let end = skip_at_rule(toks, i);
                    saw_import = true;
                    if imports_ok {
                        self.parse_import(&toks[i + 1..end]);
                    } else {
                        self.diags
                            .push("@import ignored: it must come before all other rules".into());
                    }
                    i = end;
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("namespace") => {
                    saw_namespace = true;
                    i = self.parse_namespace(toks, i, namespaces_ok);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("media") => {
                    i = self.parse_media(toks, i, depth, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("container") => {
                    i = self.parse_container(toks, i, depth, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("supports") => {
                    i = self.parse_supports(toks, i, depth, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("layer") => {
                    i = self.parse_layer(toks, i, depth, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("scope") => {
                    i = self.parse_scope(toks, i, depth, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("starting-style") => {
                    i = self.parse_starting_style(toks, i, depth, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("counter-style") => {
                    i = self.parse_counter_style(toks, i, parent);
                }
                Token::AtKeyword(name)
                    if name.eq_ignore_ascii_case("page")
                        || name.eq_ignore_ascii_case("font-palette-values") =>
                {
                    i = self.parse_descriptor_rule(toks, i, parent, name);
                }
                Token::AtKeyword(name)
                    if name.eq_ignore_ascii_case("keyframes")
                        || name.eq_ignore_ascii_case("-webkit-keyframes") =>
                {
                    let start = i + 1;
                    i = start;
                    while i < toks.len() && !matches!(toks[i], Token::LBrace | Token::Semicolon) {
                        i += 1;
                    }
                    if i == toks.len() {
                        break;
                    }
                    if toks[i] == Token::Semicolon {
                        i += 1;
                        continue;
                    }
                    let (end, closed) = skip_block(toks, i);
                    if !self.in_container(parent)
                        && self.keyframes.len() < 256
                        && let Some(rule) = crate::animation::keyframes(
                            &toks[start..i],
                            &toks[i + 1..end - usize::from(closed)],
                            parent,
                            self.layer,
                            &self.namespaces,
                            self.diags,
                        )
                    {
                        self.keyframes.push(rule);
                    }
                    i = end;
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("font-face") => {
                    i = self.parse_font_face(toks, i, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("font-feature-values") => {
                    i = self.parse_font_feature_values(toks, i, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("property") => {
                    i = self.parse_property(toks, i, parent);
                }
                Token::AtKeyword(name) if name.eq_ignore_ascii_case("position-try") => {
                    i = self.parse_position_try(toks, i, parent);
                }
                Token::AtKeyword(name) => {
                    self.diags
                        .push(format!("unsupported at-rule `@{name}` skipped"));
                    i = skip_at_rule(toks, i);
                }
                _ => {
                    // Qualified rule: prelude up to the `{` block.
                    let mut j = i;
                    while j < toks.len() && toks[j] != Token::LBrace {
                        j = if opens_block(&toks[j]) {
                            skip_block(toks, j).0
                        } else {
                            j + 1
                        };
                    }
                    if j >= toks.len() {
                        self.diags
                            .push("rule without a block dropped (unexpected end of input)".into());
                        return;
                    }
                    let (end, closed) = skip_block(toks, j);
                    let body = &toks[j + 1..if closed { end - 1 } else { end }];
                    let parsed = if self.scope.is_some() {
                        parse_relative_selector_list_with(&toks[i..j], &self.namespaces)
                    } else {
                        parse_selector_list_with(&toks[i..j], &self.namespaces)
                    };
                    match parsed {
                        Ok(selectors)
                            if self.selector_count.saturating_add(selectors.len())
                                > MAX_SELECTORS_PER_SHEET =>
                        {
                            self.over_budget += 1;
                        }
                        Ok(selectors) => {
                            self.selector_count += selectors.len();
                            self.add_style_rule(selectors, body, depth, parent);
                        }
                        Err(e) => self
                            .diags
                            .push(format!("rule dropped: invalid selector ({e})")),
                    }
                    i = end;
                }
            }
        }
    }

    /// Handles the `@namespace` at `toks[i]`; returns the index after it. The rule must be
    /// at the top of the sheet, after `@charset` and all `@import` rules and before every
    /// other rule (CSS Namespaces 3 §3); one out of place is ignored with a diagnostic. The
    /// prelude is `[<ident>]? <string> | url(...)`; the URI is kept as written (not resolved
    /// against the sheet's base URL). A redeclaration of a prefix or the default namespace
    /// wins over the earlier one.
    fn parse_namespace(&mut self, toks: &[Token], i: usize, allowed: bool) -> usize {
        let mut j = i + 1;
        while j < toks.len() && !matches!(toks[j], Token::Semicolon | Token::LBrace) {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() {
            self.diags
                .push("@namespace rule without `;` dropped (unexpected end of input)".into());
            return toks.len();
        }
        if toks[j] == Token::LBrace {
            let (end, _) = skip_block(toks, j);
            self.diags
                .push("@namespace rule with a block dropped".into());
            return end;
        }
        let end = j + 1;
        if !allowed {
            self.diags
                .push("@namespace ignored: it must come before all other rules".into());
            return end;
        }
        match parse_namespace_prelude(&toks[i + 1..j]) {
            Ok((prefix, uri)) => {
                if let Err(e) = self.namespaces.declare(prefix.as_deref(), &uri) {
                    self.diags.push(e);
                }
            }
            Err(e) => self.diags.push(format!("@namespace rule dropped: {e}")),
        }
        end
    }

    /// Handles the `@scope` at `toks[i]`; returns the index after it. The prelude is
    /// `[(<scope-start>)] [to (<scope-end>)]`; the style rules of the block are kept with the
    /// block as their innermost scope. Inside a style rule the start is parent-relative and the
    /// body holds scoped rules and scoped declarations.
    fn parse_scope(
        &mut self,
        toks: &[Token],
        i: usize,
        depth: usize,
        parent: Option<usize>,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() {
            self.diags
                .push("@scope rule without a block dropped (unexpected end of input)".into());
            return toks.len();
        }
        if toks[j] == Token::Semicolon {
            self.diags
                .push("@scope rule without a block dropped".into());
            return j + 1;
        }
        let (end, closed) = skip_block(toks, j);
        let mut scope_depth = 0;
        let mut at = self.scope;
        while let Some(s) = at {
            scope_depth += 1;
            at = self.scopes[s].parent;
        }
        if depth >= MAX_MEDIA_DEPTH || scope_depth >= MAX_SCOPE_DEPTH {
            self.diags.push(format!(
                "@scope nested deeper than {} levels dropped",
                MAX_MEDIA_DEPTH.min(MAX_SCOPE_DEPTH)
            ));
            return end;
        }
        if self.scopes.len() >= MAX_SCOPE_BLOCKS {
            self.scopes_dropped += 1;
            return end;
        }
        let frame = self.nest.last().cloned();
        let start_mode = match &frame {
            Some(NestFrame::Style(parent)) => ScopeStartMode::Style(parent),
            Some(NestFrame::Scope) => ScopeStartMode::Relative,
            None if self.scope.is_some() => ScopeStartMode::Relative,
            None => ScopeStartMode::Top,
        };
        let (start, limit, added) =
            match parse_scope_prelude(&toks[i + 1..j], start_mode, &self.namespaces) {
                Ok(p) => p,
                Err(e) => {
                    self.diags.push(format!("@scope rule dropped: {e}"));
                    return end;
                }
            };
        if self.nesting_nodes.saturating_add(added) > MAX_NESTING_NODES {
            self.nesting_dropped += 1;
            return end;
        }
        self.nesting_nodes += added;
        self.scopes.push(ScopeBlock {
            parent: self.scope,
            start,
            end: limit,
        });
        let id = self.scopes.len() - 1;
        let saved = self.scope.replace(id);
        let body = &toks[j + 1..if closed { end - 1 } else { end }];
        // A nested `@scope` inside a style rule parses its block contents as scoped rules and
        // declarations (not as nested style rules of the parent style rule).
        let scoped_body = !self.nest.is_empty();
        if scoped_body {
            self.nest.push(NestFrame::Scope);
        }
        self.parse_list(body, depth + 1, parent);
        if scoped_body {
            self.nest.pop();
        }
        self.scope = saved;
        end
    }

    /// Adds a style rule with its parsed `selectors` and block `body`. A body without a `{`
    /// block is a plain declaration list; otherwise it holds nested rules.
    fn add_style_rule(
        &mut self,
        selectors: Vec<Selector>,
        body: &[Token],
        depth: usize,
        media: Option<usize>,
    ) {
        if !has_block(body) {
            let declarations = parse_declarations_with(body, self.diags, &self.namespaces);
            self.rules.push(Rule {
                selectors,
                declarations,
                media,
                layer: self.layer,
                scope: self.scope,
                starting: self.starting,
            });
            return;
        }
        let frame = NestFrame::Style(Arc::new(NestParent::new(&selectors)));
        let idx = self.rules.len();
        self.rules.push(Rule {
            selectors,
            declarations: Vec::new(),
            media,
            layer: self.layer,
            scope: self.scope,
            starting: self.starting,
        });
        self.nest.push(frame);
        self.nested_body(body, depth, media, Some(idx));
        self.nest.pop();
    }

    /// Parses the contents of a style rule's block (CSS Nesting 1), of a conditional group
    /// rule inside one, or of a scoped block: declarations, nested style rules and nested
    /// `@media`, `@container`, `@supports`, `@layer`, `@starting-style` and `@scope` blocks;
    /// any other at-rule is invalid there and dropped. The innermost entry of `self.nest` is
    /// the style rule or scoping frame.
    ///
    /// Everything is flattened into `self.rules` in source order, so the cascade needs no
    /// support: the declarations before the first nested rule go to the rule `first` (already
    /// pushed); each run of declarations after a nested rule becomes its own rule (the
    /// CSSNestedDeclarations of the spec) that applies like `& { ... }`, which keeps the order
    /// of declarations and nested rules in the cascade. Declarations in a nested conditional
    /// block form such rules too, with the block as their `media`.
    fn nested_body(
        &mut self,
        toks: &[Token],
        depth: usize,
        media: Option<usize>,
        mut first: Option<usize>,
    ) {
        let Some(frame) = self.nest.last().cloned() else {
            return;
        };
        let mut cur: Vec<Declaration> = Vec::new();
        let mut i = 0;
        while i < toks.len() {
            match &toks[i] {
                Token::Whitespace | Token::Semicolon => i += 1,
                Token::AtKeyword(name) => {
                    let n = name.to_ascii_lowercase();
                    if matches!(
                        n.as_str(),
                        "media" | "container" | "supports" | "layer" | "starting-style" | "scope"
                    ) {
                        self.flush_nested(&frame, &mut cur, &mut first, media);
                        i = match n.as_str() {
                            "media" => self.parse_media(toks, i, depth, media),
                            "container" => self.parse_container(toks, i, depth, media),
                            "supports" => self.parse_supports(toks, i, depth, media),
                            "starting-style" => self.parse_starting_style(toks, i, depth, media),
                            "scope" => self.parse_scope(toks, i, depth, media),
                            _ => self.parse_layer(toks, i, depth, media),
                        };
                    } else {
                        self.diags
                            .push(format!("at-rule `@{name}` inside a style rule dropped"));
                        i = skip_at_rule(toks, i);
                    }
                }
                t => {
                    // A `{` block before the next `;` makes it a rule, except for a custom
                    // property, whose value may hold braces.
                    let mut brace = None;
                    if !matches!(t, Token::Ident(n) if n.starts_with("--")) {
                        let mut j = i;
                        while j < toks.len() {
                            match &toks[j] {
                                Token::Semicolon => break,
                                Token::LBrace => {
                                    brace = Some(j);
                                    break;
                                }
                                t if opens_block(t) => j = skip_block(toks, j).0,
                                _ => j += 1,
                            }
                        }
                    }
                    if let Some(j) = brace {
                        self.flush_nested(&frame, &mut cur, &mut first, media);
                        i = self.nested_style_rule(toks, i, j, depth, media, &frame);
                    } else {
                        let end = find_semicolon(toks, i);
                        if matches!(t, Token::Ident(_)) {
                            parse_with_quirks_with(
                                &toks[i..end],
                                self.diags,
                                &mut cur,
                                &self.namespaces,
                            );
                        } else {
                            self.diags.push("invalid declaration dropped".into());
                        }
                        i = end + 1;
                    }
                }
            }
        }
        self.flush_nested(&frame, &mut cur, &mut first, media);
    }

    /// Ends a run of declarations of a nested body (see [`Self::nested_body`]).
    fn flush_nested(
        &mut self,
        frame: &NestFrame,
        cur: &mut Vec<Declaration>,
        first: &mut Option<usize>,
        media: Option<usize>,
    ) {
        let declarations = std::mem::take(cur);
        if let Some(idx) = first.take() {
            self.rules[idx].declarations = declarations;
            return;
        }
        if declarations.is_empty() {
            return;
        }
        let selectors = frame.declaration_selectors();
        if self.selector_count.saturating_add(selectors.len()) > MAX_SELECTORS_PER_SHEET {
            self.over_budget += 1;
            return;
        }
        self.selector_count += selectors.len();
        self.rules.push(Rule {
            selectors,
            declarations,
            media,
            layer: self.layer,
            scope: self.scope,
            starting: self.starting,
        });
    }

    /// A style rule nested in the one of `frame`: prelude `toks[i..brace]`, block from `brace`.
    /// Returns the index after it. An invalid selector list drops only this rule.
    fn nested_style_rule(
        &mut self,
        toks: &[Token],
        i: usize,
        brace: usize,
        depth: usize,
        media: Option<usize>,
        frame: &NestFrame,
    ) -> usize {
        let (end, closed) = skip_block(toks, brace);
        if depth >= MAX_MEDIA_DEPTH {
            self.diags.push(format!(
                "style rule nested deeper than {MAX_MEDIA_DEPTH} levels dropped"
            ));
            return end;
        }
        let body = &toks[brace + 1..if closed { end - 1 } else { end }];
        match frame.parse_list(&toks[i..brace], &self.namespaces) {
            Ok((selectors, _))
                if self.selector_count.saturating_add(selectors.len())
                    > MAX_SELECTORS_PER_SHEET =>
            {
                self.over_budget += 1;
            }
            Ok((_, added)) if self.nesting_nodes.saturating_add(added) > MAX_NESTING_NODES => {
                self.nesting_dropped += 1;
            }
            Ok((selectors, added)) => {
                self.selector_count += selectors.len();
                self.nesting_nodes += added;
                self.add_style_rule(selectors, body, depth + 1, media);
            }
            Err(e) => self
                .diags
                .push(format!("nested rule dropped: invalid selector ({e})")),
        }
        end
    }

    /// Finds or creates the layer `name` under `parent`, recording an occurrence in `media`.
    /// `None` when the per-sheet layer cap is hit.
    fn touch_layer(
        &mut self,
        parent: Option<usize>,
        name: Option<&Arc<str>>,
        media: Option<usize>,
    ) -> Option<usize> {
        let found = name.and_then(|n| {
            self.layers
                .iter()
                .position(|l| l.parent == parent && l.name.as_ref() == Some(n))
        });
        let id = match found {
            Some(id) => id,
            None if self.layers.len() >= MAX_LAYERS => return None,
            None => {
                self.layers.push(LayerNode {
                    parent,
                    name: name.cloned(),
                });
                self.layers.len() - 1
            }
        };
        let ev = LayerEvent { media, layer: id };
        if self
            .layer_events
            .last()
            .is_none_or(|l| (l.media, l.layer) != (ev.media, ev.layer))
        {
            self.layer_events.push(ev);
        }
        Some(id)
    }

    /// Touches every component of `path` below the current layer; the innermost layer.
    fn touch_path(&mut self, path: &[Arc<str>], media: Option<usize>) -> Option<usize> {
        let mut cur = self.layer;
        for seg in path {
            cur = Some(self.touch_layer(cur, Some(seg), media)?);
        }
        cur
    }

    /// Handles the `@layer` at `toks[i]`; returns the index after it. `@layer a, b.c;`
    /// declares layers in order; `@layer name { .. }` and `@layer { .. }` (anonymous, a new
    /// layer every time) hold rules. Nested names are qualified by the enclosing layer.
    fn parse_layer(
        &mut self,
        toks: &[Token],
        i: usize,
        depth: usize,
        parent: Option<usize>,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        let prelude = &toks[i + 1..j.min(toks.len())];
        let (end, body, is_block) = match toks.get(j) {
            None => {
                self.diags
                    .push("@layer rule dropped (unexpected end of input)".into());
                return toks.len();
            }
            Some(Token::Semicolon) => (j + 1, &toks[0..0], false),
            Some(_) => {
                let (end, closed) = skip_block(toks, j);
                (end, &toks[j + 1..if closed { end - 1 } else { end }], true)
            }
        };
        if depth >= MAX_MEDIA_DEPTH {
            self.diags.push(format!(
                "@layer nested deeper than {MAX_MEDIA_DEPTH} levels dropped"
            ));
            return end;
        }
        if !is_block && !self.nest.is_empty() {
            self.diags
                .push("@layer statement inside a style rule dropped".into());
            return end;
        }
        let names = match parse_layer_names(prelude) {
            Ok(n) => n,
            Err(e) => {
                self.diags.push(format!("@layer rule dropped: {e}"));
                return end;
            }
        };
        if is_block {
            if names.len() > 1 {
                self.diags
                    .push("@layer block with several names dropped".into());
                return end;
            }
        } else if names.is_empty() {
            self.diags
                .push("@layer statement without a name dropped".into());
            return end;
        }
        if self.layer_rules >= MAX_LAYER_RULES {
            self.layer_rules_dropped += 1;
            return end;
        }
        self.layer_rules += 1;
        if !is_block {
            for path in &names {
                if self.touch_path(path, parent).is_none() {
                    self.diags.push(format!(
                        "@layer statement beyond {MAX_LAYERS} layers dropped"
                    ));
                    break;
                }
            }
            return end;
        }
        let id = match names.first() {
            Some(path) => self.touch_path(path, parent),
            None => self.touch_layer(self.layer, None, parent),
        };
        match id {
            Some(id) => {
                let saved = self.layer.replace(id);
                self.parse_list(body, depth + 1, parent);
                self.layer = saved;
            }
            None => self
                .diags
                .push(format!("@layer block beyond {MAX_LAYERS} layers dropped")),
        }
        end
    }

    /// Handles the `@counter-style` at `toks[i]`; returns the index after it.
    fn parse_counter_style(&mut self, toks: &[Token], i: usize, parent: Option<usize>) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() || toks[j] == Token::Semicolon {
            self.diags
                .push("@counter-style rule without a block dropped".into());
            return (j + 1).min(toks.len());
        }
        let (end, closed) = skip_block(toks, j);
        if self.in_container(parent) {
            self.diags
                .push("@counter-style inside @container dropped (not supported)".into());
            return end;
        }
        if self.counter_styles.len() >= MAX_COUNTER_STYLE_RULES {
            self.counter_styles_dropped += 1;
            return end;
        }
        let body = &toks[j + 1..if closed { end - 1 } else { end }];
        if let Some(rule) = parse_counter_style_rule(&toks[i + 1..j], body, self.diags) {
            self.counter_styles.push(SheetCounterStyle {
                rule,
                media: parent,
            });
        }
        end
    }

    fn parse_descriptor_rule(
        &mut self,
        toks: &[Token],
        i: usize,
        parent: Option<usize>,
        name: &str,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && !matches!(toks[j], Token::LBrace | Token::Semicolon) {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if toks.get(j) != Some(&Token::LBrace) {
            self.diags.push(format!("@{name} without a block dropped"));
            return (j + 1).min(toks.len());
        }
        let (end, closed) = skip_block(toks, j);
        let prelude = &toks[i + 1..j];
        let body = &toks[j + 1..end - usize::from(closed)];
        let page = name.eq_ignore_ascii_case("page");
        if !self.in_container(parent) {
            if page
                && self.pages.len() < crate::MAX_PAGE_RULES
                && let Some(rule) =
                    crate::page::parse(prelude, body, parent, &self.namespaces, self.diags)
            {
                self.pages.push(rule);
                return end;
            }
            if !page
                && self.palettes.len() < crate::MAX_FONT_PALETTE_RULES
                && let Some(rule) = crate::font_palette::parse(prelude, body, parent)
            {
                self.palettes.push(rule);
                return end;
            }
        }
        self.diags
            .push(format!("invalid or over-limit @{name} rule dropped"));
        end
    }

    /// Handles the `@font-face` at `toks[i]`; returns the index after it.
    fn parse_font_face(&mut self, toks: &[Token], i: usize, parent: Option<usize>) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() || toks[j] == Token::Semicolon {
            self.diags
                .push("@font-face rule without a block dropped".into());
            return (j + 1).min(toks.len());
        }
        let (end, closed) = skip_block(toks, j);
        if self.in_container(parent) {
            self.diags
                .push("@font-face inside @container dropped (not supported)".into());
            return end;
        }
        if self.font_faces.len() >= MAX_FONT_FACE_RULES {
            self.font_faces_dropped += 1;
            return end;
        }
        let body = &toks[j + 1..if closed { end - 1 } else { end }];
        if let Some(rule) = parse_font_face_rule(&toks[i + 1..j], body, self.diags) {
            self.font_faces.push(SheetFontFace {
                rule,
                media: parent,
            });
        }
        end
    }

    /// Handles the `@font-feature-values` at `toks[i]`; returns the index after it.
    fn parse_font_feature_values(
        &mut self,
        toks: &[Token],
        i: usize,
        parent: Option<usize>,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() || toks[j] == Token::Semicolon {
            self.diags
                .push("@font-feature-values rule without a block dropped".into());
            return (j + 1).min(toks.len());
        }
        let (end, closed) = skip_block(toks, j);
        if self.in_container(parent) {
            self.diags
                .push("@font-feature-values inside @container dropped (not supported)".into());
            return end;
        }
        if self.feature_values.len() >= MAX_FONT_FEATURE_VALUES_RULES {
            self.feature_values_dropped += 1;
            return end;
        }
        let body = &toks[j + 1..if closed { end - 1 } else { end }];
        if let Some(mut rule) =
            parse_font_feature_values_rule(&toks[i + 1..j], body, parent, self.diags)
        {
            rule.layer = self.layer;
            self.feature_values.push(rule);
        }
        end
    }

    /// Handles `@position-try <dashed-ident> { <declaration-list> }` (CSS Anchor Positioning 1
    /// §4.2); returns the index after it.
    fn parse_position_try(&mut self, toks: &[Token], i: usize, parent: Option<usize>) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() || toks[j] == Token::Semicolon {
            self.diags
                .push("@position-try rule without a block dropped".into());
            return (j + 1).min(toks.len());
        }
        let (end, closed) = skip_block(toks, j);
        if self.in_container(parent) {
            self.diags
                .push("@position-try inside @container dropped (not supported)".into());
            return end;
        }
        let prelude: Vec<&Token> = toks[i + 1..j]
            .iter()
            .filter(|t| **t != Token::Whitespace)
            .collect();
        let name = match prelude.as_slice() {
            [Token::Ident(n)]
                if n.starts_with("--")
                    && n.len() > 2
                    && n.len() <= crate::MAX_ANCHOR_NAME_BYTES =>
            {
                Arc::<str>::from(n.as_str())
            }
            _ => {
                self.diags
                    .push("@position-try rule with an invalid name dropped".into());
                return end;
            }
        };
        if self.position_tries.len() >= MAX_POSITION_TRY_RULES {
            self.position_tries_dropped += 1;
            return end;
        }
        let body = &toks[j + 1..if closed { end - 1 } else { end }];
        let mut declarations = parse_declarations_with(body, self.diags, &self.namespaces);
        declarations.retain(|d| !d.quirk);
        self.position_tries.push(SheetPositionTry {
            name,
            declarations,
            media: parent,
        });
        end
    }

    /// Handles the `@property` at `toks[i]`; returns the index after it.
    fn parse_property(&mut self, toks: &[Token], i: usize, parent: Option<usize>) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() || toks[j] == Token::Semicolon {
            self.diags
                .push("@property rule without a block dropped".into());
            return (j + 1).min(toks.len());
        }
        let (end, closed) = skip_block(toks, j);
        if self.properties.len() >= MAX_PROPERTY_RULES {
            self.properties_dropped += 1;
            return end;
        }
        let body = &toks[j + 1..if closed { end - 1 } else { end }];
        if let Some((name, reg)) = parse_property_rule(&toks[i + 1..j], body, self.diags) {
            self.properties.push(SheetProperty {
                name,
                reg,
                media: parent,
            });
        }
        end
    }

    /// Handles the `@supports` at `toks[i]`; returns the index after it. The condition is
    /// static, so a true one parses its rules into the enclosing list (same `parent`, source
    /// order, normal cascade) and a false one skips the block.
    fn parse_supports(
        &mut self,
        toks: &[Token],
        i: usize,
        depth: usize,
        parent: Option<usize>,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() {
            self.diags
                .push("@supports rule without a block dropped (unexpected end of input)".into());
            return toks.len();
        }
        if toks[j] == Token::Semicolon {
            self.diags
                .push("@supports rule without a block dropped".into());
            return j + 1;
        }
        let (end, closed) = skip_block(toks, j);
        if depth >= MAX_MEDIA_DEPTH {
            self.diags.push(format!(
                "@supports nested deeper than {MAX_MEDIA_DEPTH} levels dropped"
            ));
            return end;
        }
        match crate::supports::evaluate_supports_with(&toks[i + 1..j], &self.namespaces) {
            Ok(true) => {
                let body = &toks[j + 1..if closed { end - 1 } else { end }];
                self.parse_list(body, depth + 1, parent);
            }
            Ok(false) => {}
            Err(e) => self.diags.push(e),
        }
        end
    }

    /// Handles the `@starting-style` at `toks[i]` (CSS Transitions 2 §3.3); returns the index
    /// after it. The prelude must be empty. The block's style rules (and, inside a style rule,
    /// its declarations) are kept in source order with [`Rule::starting`] set, so they cascade
    /// "as any other grouped style rules without introducing any new ordering"; global at-rules
    /// in it (`@layer`, `@font-face`, ...) behave as outside it.
    fn parse_starting_style(
        &mut self,
        toks: &[Token],
        i: usize,
        depth: usize,
        parent: Option<usize>,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() {
            self.diags.push(
                "@starting-style rule without a block dropped (unexpected end of input)".into(),
            );
            return toks.len();
        }
        if toks[j] == Token::Semicolon {
            self.diags
                .push("@starting-style rule without a block dropped".into());
            return j + 1;
        }
        let (end, closed) = skip_block(toks, j);
        if toks[i + 1..j].iter().any(|t| *t != Token::Whitespace) {
            self.diags
                .push("@starting-style rule with a prelude dropped".into());
            return end;
        }
        if depth >= MAX_MEDIA_DEPTH {
            self.diags.push(format!(
                "@starting-style nested deeper than {MAX_MEDIA_DEPTH} levels dropped"
            ));
            return end;
        }
        let body = &toks[j + 1..if closed { end - 1 } else { end }];
        let saved = std::mem::replace(&mut self.starting, true);
        self.parse_list(body, depth + 1, parent);
        self.starting = saved;
        end
    }

    /// Handles the `@media` at `toks[i]`; returns the index after it.
    fn parse_media(
        &mut self,
        toks: &[Token],
        i: usize,
        depth: usize,
        parent: Option<usize>,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() {
            self.diags
                .push("@media rule without a block dropped (unexpected end of input)".into());
            return toks.len();
        }
        if toks[j] == Token::Semicolon {
            self.diags
                .push("@media rule without a block dropped".into());
            return j + 1;
        }
        let (end, closed) = skip_block(toks, j);
        if depth >= MAX_MEDIA_DEPTH {
            self.diags.push(format!(
                "@media nested deeper than {MAX_MEDIA_DEPTH} levels dropped"
            ));
            return end;
        }
        if self.media.len() >= MAX_MEDIA_BLOCKS {
            self.media_dropped += 1;
            return end;
        }
        match parse_media_query_list(&toks[i + 1..j]) {
            Ok(list) => {
                self.media.push(MediaBlock {
                    parent,
                    cond: BlockCond::Media(list),
                });
                let id = self.media.len() - 1;
                let body = &toks[j + 1..if closed { end - 1 } else { end }];
                self.parse_list(body, depth + 1, Some(id));
            }
            Err(e) => self.diags.push(e),
        }
        end
    }

    /// `body` is what follows `@import` up to and including the `;`: `<url> [ layer |
    /// layer(<name>) ]? [ supports(<condition>) ]? [<media list>]` (Cascade 5 §2.3).
    /// `supports(...)` is evaluated at parse time: a false or invalid condition drops the rule
    /// (the loader never sees it, so it is never fetched). `layer` places the imported sheet's
    /// rules in a new anonymous layer, `layer(<name>)` in the named layer; the loader parses the
    /// imported sheet with [`ImportLayer`].
    fn parse_import(&mut self, body: &[Token]) {
        let body = body.strip_suffix(&[Token::Semicolon]).unwrap_or(body);
        let (href, layer, rest) = match import_start(body) {
            Ok(v) => v,
            Err(e) => {
                self.diags.push(format!("@import dropped: {e}"));
                return;
            }
        };

        let mut at = 0;
        while rest.get(at) == Some(&Token::Whitespace) {
            at += 1;
        }
        // `supports( <condition> | <declaration> )` (Cascade 5 §2.3) sits before the media list;
        // an import whose condition is false or invalid is dropped.
        if matches!(rest.get(at), Some(Token::Function(f)) if f.eq_ignore_ascii_case("supports")) {
            let Some(close) = skip_block(rest, at).1.then(|| skip_block(rest, at).0 - 1) else {
                self.diags
                    .push("@import dropped: unclosed supports()".into());
                return;
            };
            let inner = &rest[at + 1..close];
            let first = inner.iter().find(|t| **t != Token::Whitespace);
            let colon = inner.iter().filter(|t| **t != Token::Whitespace).nth(1);
            let is_decl = matches!(first, Some(Token::Ident(n)) if !n.eq_ignore_ascii_case("not"))
                && colon == Some(&Token::Colon);
            let cond: Vec<Token> = if is_decl {
                let mut c = vec![Token::LParen];
                c.extend_from_slice(inner);
                c.push(Token::RParen);
                c
            } else {
                inner.to_vec()
            };
            match crate::supports::evaluate_supports_with(&cond, &self.namespaces) {
                Ok(true) => {}
                Ok(false) => {
                    self.diags
                        .push("@import dropped: its supports() condition is false".into());
                    return;
                }
                Err(e) => {
                    self.diags.push(format!("@import dropped: supports(): {e}"));
                    return;
                }
            }
            at = close + 1;
        }
        let rest = &rest[at.min(rest.len())..];
        // Any other `layer` or `supports()` is out of order or stray, and invalid here.
        if rest.iter().any(|t| {
            matches!(t, Token::LBrace)
                || matches!(t, Token::Function(f)
                    if f.eq_ignore_ascii_case("layer") || f.eq_ignore_ascii_case("supports"))
                || matches!(t, Token::Ident(n) if n.eq_ignore_ascii_case("layer"))
        }) {
            self.diags.push(
                "@import dropped: layer and supports() must come in that order, before the media list"
                    .into(),
            );
            return;
        }
        if self.imports.len() >= MAX_IMPORTS_PER_SHEET {
            self.diags.push(format!(
                "@import dropped: more than {MAX_IMPORTS_PER_SHEET} in one stylesheet"
            ));
            return;
        }
        match parse_media_query_list(rest) {
            Ok(list) => self.imports.push(ImportRule {
                href,
                media: crate::MediaCondition(list),
                layer,
                prefix: (self.imports.is_empty()
                    && !self.layer_events.is_empty()
                    && self.layers.iter().all(|l| l.name.is_some()))
                .then_some((self.layers.len(), self.layer_events.len(), self.media.len())),
            }),
            Err(e) => self.diags.push(e),
        }
    }

    /// Handles the `@container` at `toks[i]`; returns the index after it. Its rules are kept
    /// with the block as their innermost group (see [`BlockCond::Container`]).
    fn parse_container(
        &mut self,
        toks: &[Token],
        i: usize,
        depth: usize,
        parent: Option<usize>,
    ) -> usize {
        let mut j = i + 1;
        while j < toks.len() && toks[j] != Token::LBrace && toks[j] != Token::Semicolon {
            j = if opens_block(&toks[j]) {
                skip_block(toks, j).0
            } else {
                j + 1
            };
        }
        if j >= toks.len() {
            self.diags
                .push("@container rule without a block dropped (unexpected end of input)".into());
            return toks.len();
        }
        if toks[j] == Token::Semicolon {
            self.diags
                .push("@container rule without a block dropped".into());
            return j + 1;
        }
        let (end, closed) = skip_block(toks, j);
        if depth >= MAX_MEDIA_DEPTH {
            self.diags.push(format!(
                "@container nested deeper than {MAX_MEDIA_DEPTH} levels dropped"
            ));
            return end;
        }
        if self.media.len() >= MAX_MEDIA_BLOCKS {
            self.media_dropped += 1;
            return end;
        }
        match parse_container_prelude(&toks[i + 1..j]) {
            Ok(q) => {
                self.media.push(MediaBlock {
                    parent,
                    cond: BlockCond::Container(q),
                });
                let id = self.media.len() - 1;
                let body = &toks[j + 1..if closed { end - 1 } else { end }];
                self.parse_list(body, depth + 1, Some(id));
            }
            Err(e) => self.diags.push(e),
        }
        end
    }

    /// Whether `block` or one of its ancestors is an `@container`.
    fn in_container(&self, mut block: Option<usize>) -> bool {
        while let Some(b) = block {
            let Some(mb) = self.media.get(b) else {
                return false;
            };
            if matches!(mb.cond, BlockCond::Container(_)) {
                return true;
            }
            block = mb.parent;
        }
        false
    }
}

/// Resolves every `url(...)` of the token list against `base` (the sheet's own URL, or the
/// document base URL for a `<style>` element), so that the declarations parsed from it carry
/// absolute URLs and the cascade needs no per-sheet base. Both token forms are handled: the
/// unquoted `url(a.png)` token and `url(` followed by a string. Bare string candidates of
/// `image-set()` are resolved too (one linear scan with a stack of open blocks). An empty URL
/// (which never loads), a fragment, or one that does not resolve is left as
/// written.
pub(crate) fn absolutize_urls(toks: &mut [Token], base: &url::Url) {
    fn abs(base: &url::Url, u: &str) -> Option<String> {
        // A URL that is only a fragment is a place in the document, whatever the base (CSS Values
        // 4 §4.5.1.1).
        if u.is_empty() || u.starts_with('#') {
            return None;
        }
        // `Url::join` fails a `debug_assert!` in url 2.5.9 for a `file:` base whose last
        // segment (of two or more) is a Windows drive letter and a reference starting with `..`
        // (see `lode_net::join_url`, which this crate does not depend on): resolve against the
        // base without that segment, the URL Standard's result. Any other panic leaves the URL
        // as written.
        let rebased = drive_letter_safe_base(base, u);
        let base = rebased.as_ref().unwrap_or(base);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| base.join(u)))
            .ok()?
            .ok()
            .map(String::from)
    }
    /// A copy of `lode_net::join_url`'s base rewrite (keep the two in step).
    fn drive_letter_safe_base(base: &url::Url, input: &str) -> Option<url::Url> {
        if base.scheme() != "file" || base.cannot_be_a_base() {
            return None;
        }
        let (parent, last) = base.path().rsplit_once('/')?;
        let drive = matches!(last.as_bytes(), [a, b':'] if a.is_ascii_alphabetic());
        if parent.is_empty() || !drive {
            return None;
        }
        let cleaned: String = input
            .trim_matches(|c: char| c <= ' ')
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        let rest = match cleaned.get(..5) {
            Some(p) if p.eq_ignore_ascii_case("file:") => &cleaned[5..],
            _ => cleaned.as_str(),
        };
        if rest.is_empty() || rest.starts_with(['?', '#']) {
            return None;
        }
        let mut rebased = base.clone();
        rebased.set_path(&format!("{parent}/"));
        Some(rebased)
    }
    // Bare string candidates of `image-set()` are URLs too; resolve the string in image
    // position (after `(` or a top-level comma), not the `type()` string of an option. One
    // linear pass with a stack of open blocks keeps nested functions linear.
    struct Frame {
        image_set: bool,
        expect_url: bool,
    }
    let mut stack: Vec<Frame> = Vec::new();
    for t in toks.iter_mut() {
        let top = stack.last_mut();
        match t {
            Token::Whitespace => {}
            Token::Function(name) => {
                if let Some(f) = top {
                    f.expect_url = false;
                }
                stack.push(Frame {
                    image_set: crate::image_set::is_image_set_function(name),
                    expect_url: true,
                });
            }
            Token::LParen | Token::LBracket | Token::LBrace => {
                if let Some(f) = top {
                    f.expect_url = false;
                }
                stack.push(Frame {
                    image_set: false,
                    expect_url: true,
                });
            }
            Token::RParen | Token::RBracket | Token::RBrace => {
                stack.pop();
            }
            Token::Comma => {
                if let Some(f) = top.filter(|f| f.image_set) {
                    f.expect_url = true;
                }
            }
            Token::String(u) => {
                if let Some(f) = top
                    && f.image_set
                {
                    if f.expect_url
                        && let Some(a) = abs(base, u)
                    {
                        *u = a;
                    }
                    f.expect_url = false;
                }
            }
            _ => {
                if let Some(f) = top.filter(|f| f.image_set) {
                    f.expect_url = false;
                }
            }
        }
    }
    let mut i = 0;
    while i < toks.len() {
        // A namespace URI is a name, not a URL to resolve.
        if let Token::AtKeyword(name) = &toks[i]
            && name.eq_ignore_ascii_case("namespace")
        {
            i = skip_at_rule(toks, i);
            continue;
        }
        match &toks[i] {
            Token::Url(u) => {
                if let Some(a) = abs(base, u) {
                    toks[i] = Token::Url(a);
                }
            }
            Token::Function(name) if name.eq_ignore_ascii_case("url") => {
                let mut j = i + 1;
                while matches!(toks.get(j), Some(Token::Whitespace)) {
                    j += 1;
                }
                if let Some(Token::String(u)) = toks.get(j)
                    && let Some(a) = abs(base, u)
                {
                    toks[j] = Token::String(a);
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// Parses a stylesheet body into rules and `@media` / `@container` blocks, recording diagnostics for
/// everything dropped.
pub(crate) fn parse_rules(
    source: &str,
    diags: &mut Vec<String>,
    gates: &[crate::MediaCondition],
    base: Option<&url::Url>,
    import_layer: Option<&ImportLayer>,
) -> ParsedRules {
    let mut toks = tokenize(source);
    if let Some(base) = base {
        absolutize_urls(&mut toks, base);
    }
    let mut p = RuleParser {
        rules: Vec::new(),
        media: Vec::new(),
        layers: Vec::new(),
        layer_events: Vec::new(),
        scopes: Vec::new(),
        scopes_dropped: 0,
        scope: None,
        layer_rules: 0,
        layer_rules_dropped: 0,
        counter_styles: Vec::new(),
        counter_styles_dropped: 0,
        keyframes: Vec::new(),
        font_faces: Vec::new(),
        position_tries: Vec::new(),
        pages: Vec::new(),
        palettes: Vec::new(),
        feature_values: Vec::new(),
        feature_values_dropped: 0,
        font_faces_dropped: 0,
        position_tries_dropped: 0,
        properties: Vec::new(),
        properties_dropped: 0,
        at_top: true,
        imports: Vec::new(),
        namespaces: Namespaces::default(),
        layer: None,
        starting: false,
        selector_count: 0,
        nesting_nodes: 0,
        nesting_dropped: 0,
        nest: Vec::new(),
        over_budget: 0,
        media_dropped: 0,
        diags,
    };
    // Each non-trivial gate is a root `@media` block around the whole sheet (the sheet behaves
    // as if wrapped in `@media <gate> { ... }`), so its rules, layers and scopes need no
    // special case.
    let mut root = None;
    for g in gates.iter().filter(|g| !g.0.is_empty()) {
        p.media.push(MediaBlock {
            parent: root,
            cond: BlockCond::Media(g.0.clone()),
        });
        root = Some(p.media.len() - 1);
    }
    // An `@import ... layer` sheet: all its top-level rules and its own `@layer` blocks sit in
    // that layer (a new anonymous one, or the named chain). The base layer's order event is in
    // the gates' media, so a gate that does not match establishes no layer; a sheet whose base
    // layer cannot be created (the layer cap) drops all its rules instead of applying them
    // unlayered.
    let mut keep = true;
    if let Some(import_layer) = import_layer {
        let id = match import_layer {
            ImportLayer::Anonymous => p.touch_layer(None, None, root),
            ImportLayer::Named(path) => {
                let path: Vec<Arc<str>> = path.iter().map(|s| Arc::from(s.as_str())).collect();
                p.touch_path(&path, root)
            }
        };
        match id {
            Some(id) => p.layer = Some(id),
            None => {
                p.diags.push(format!(
                    "imported sheet dropped: its layer is beyond {MAX_LAYERS} layers"
                ));
                keep = false;
            }
        }
    }
    if keep {
        p.parse_list(&toks, 0, root);
    }
    if p.over_budget > 0 {
        p.diags.push(format!(
            "{} rule(s) dropped: the stylesheet exceeds {MAX_SELECTORS_PER_SHEET} selectors",
            p.over_budget
        ));
    }
    if p.scopes_dropped > 0 {
        p.diags.push(format!(
            "{} @scope rule(s) dropped: more than {MAX_SCOPE_BLOCKS} in one stylesheet",
            p.scopes_dropped
        ));
    }
    if p.nesting_dropped > 0 {
        p.diags.push(format!(
            "{} nested rule(s) dropped: their `&` expands beyond {MAX_NESTING_NODES} compounds",
            p.nesting_dropped
        ));
    }
    if p.media_dropped > 0 {
        p.diags.push(format!(
            "{} @media or @container rule(s) dropped: the stylesheet exceeds {MAX_MEDIA_BLOCKS} of them",
            p.media_dropped
        ));
    }
    if p.layer_rules_dropped > 0 {
        p.diags.push(format!(
            "{} @layer rule(s) dropped: the stylesheet exceeds {MAX_LAYER_RULES} of them",
            p.layer_rules_dropped
        ));
    }
    if p.counter_styles_dropped > 0 {
        p.diags.push(format!(
            "{} @counter-style rule(s) dropped: the stylesheet exceeds {MAX_COUNTER_STYLE_RULES} of them",
            p.counter_styles_dropped
        ));
    }
    if p.font_faces_dropped > 0 {
        p.diags.push(format!(
            "{} @font-face rule(s) dropped: the stylesheet exceeds {MAX_FONT_FACE_RULES} of them",
            p.font_faces_dropped
        ));
    }
    if p.properties_dropped > 0 {
        p.diags.push(format!(
            "{} @property rule(s) dropped: the stylesheet exceeds {MAX_PROPERTY_RULES} of them",
            p.properties_dropped
        ));
    }
    if p.feature_values_dropped > 0 {
        p.diags.push(format!(
            "{} @font-feature-values rule(s) dropped: the stylesheet exceeds {MAX_FONT_FEATURE_VALUES_RULES} of them",
            p.feature_values_dropped
        ));
    }
    if p.position_tries_dropped > 0 {
        p.diags.push(format!(
            "{} @position-try rule(s) dropped: the stylesheet exceeds {MAX_POSITION_TRY_RULES} of them",
            p.position_tries_dropped
        ));
    }
    ParsedRules {
        imports: p.imports,
        counter_styles: p.counter_styles,
        keyframes: p.keyframes,
        font_faces: p.font_faces,
        position_tries: p.position_tries,
        pages: p.pages,
        palettes: p.palettes,
        feature_values: p.feature_values,
        properties: p.properties,
        rules: p.rules,
        media: p.media,
        layers: p.layers,
        layer_events: p.layer_events,
        scopes: p.scopes,
    }
}

/// Where the `<scope-start>` selector list of an `@scope` rule is parsed: at the sheet top
/// level, relative to an enclosing `@scope` root, or relative to the nearest ancestor style
/// rule (CSS Nesting 1 §3.3.1), where `&` refers to the parent style rule's elements.
#[derive(Clone, Copy)]
pub(crate) enum ScopeStartMode<'a> {
    Top,
    Relative,
    Style(&'a NestParent),
    /// The nested style-rule syntax with an unknown parent (CSSOM validation only).
    StyleSyntax,
}

/// Parses the prelude of an `@scope`: `[(<scope-start>)] [to (<scope-end>)]`. Returns the start
/// selectors (`None` when omitted), the end selectors (empty when omitted) and the compounds
/// added by nesting expansion in `<scope-start>`. Neither list may contain a pseudo-element.
/// The scope-end is always relative to the scoping root.
#[allow(clippy::type_complexity)]
pub(crate) fn parse_scope_prelude(
    prelude: &[Token],
    mode: ScopeStartMode<'_>,
    ns: &Namespaces,
) -> Result<(Option<Vec<Selector>>, Vec<Selector>, usize), String> {
    let toks = trim_whitespace(prelude);
    if toks.is_empty() {
        return Ok((None, Vec::new(), 0));
    }
    // The inside of the block that opens at `toks[0]`, and what follows it.
    fn group(toks: &[Token]) -> Result<(&[Token], &[Token]), String> {
        let (end, closed) = skip_block(toks, 0);
        if !closed {
            return Err("unclosed `(` in the prelude".into());
        }
        Ok((&toks[1..end - 1], trim_whitespace(&toks[end..])))
    }
    fn selectors(
        inner: &[Token],
        relative: bool,
        what: &str,
        ns: &Namespaces,
    ) -> Result<Vec<Selector>, String> {
        let list = if relative {
            parse_relative_selector_list_with(inner, ns)
        } else {
            parse_selector_list_with(inner, ns)
        }
        .map_err(|e| format!("invalid {what} ({e})"))?;
        if list.iter().any(|s| s.pseudo_element.is_some()) {
            return Err(format!("pseudo-elements are not allowed in the {what}"));
        }
        Ok(list)
    }
    let mut rest = toks;
    let mut start = None;
    let mut added = 0;
    if rest.first() == Some(&Token::LParen) {
        let (inner, after) = group(rest)?;
        let (list, compounds) = match mode {
            ScopeStartMode::Top => (selectors(inner, false, "<scope-start>", ns)?, 0),
            ScopeStartMode::Relative => (selectors(inner, true, "<scope-start>", ns)?, 0),
            ScopeStartMode::Style(parent) => {
                let (list, compounds) = parent
                    .parse_list(inner, ns)
                    .map_err(|e| format!("invalid <scope-start> ({e})"))?;
                if list.iter().any(|s| s.pseudo_element.is_some()) {
                    return Err("pseudo-elements are not allowed in the <scope-start>".into());
                }
                (list, compounds)
            }
            ScopeStartMode::StyleSyntax => {
                let list = parse_nested_selector_list_syntax(inner, ns)
                    .map_err(|e| format!("invalid <scope-start> ({e})"))?;
                if list.iter().any(|s| s.pseudo_element.is_some()) {
                    return Err("pseudo-elements are not allowed in the <scope-start>".into());
                }
                (list, 0)
            }
        };
        start = Some(list);
        added = compounds;
        rest = after;
    }
    let mut limit = Vec::new();
    if !rest.is_empty() {
        // `to (` is an identifier and a parenthesis, `to(` a function token.
        let after_to = match rest.first() {
            Some(Token::Ident(t)) if t.eq_ignore_ascii_case("to") => {
                let r = trim_whitespace(&rest[1..]);
                (r.first() == Some(&Token::LParen)).then_some(r)
            }
            Some(Token::Function(t)) if t.eq_ignore_ascii_case("to") => Some(rest),
            _ => None,
        };
        let Some(r) = after_to else {
            return Err("expected `to (<scope-end>)`".into());
        };
        let (inner, after) = group(r)?;
        if !after.is_empty() {
            return Err("unexpected tokens after `<scope-end>`".into());
        }
        limit = selectors(inner, true, "<scope-end>", ns)?;
    }
    Ok((start, limit, added))
}

/// Parses an `@namespace` prelude: `<namespace-prefix>? <url>`, where `<url>` is a string,
/// an unquoted `url(...)` token or `url(<string>)`. Returns the prefix (`None` for the
/// default namespace) and the namespace URI as written.
pub(crate) fn parse_namespace_prelude(
    prelude: &[Token],
) -> Result<(Option<String>, String), String> {
    let t = trim_whitespace(prelude);
    if t.is_empty() {
        return Err("expected a URL".into());
    }
    match &t[0] {
        Token::Ident(prefix) => {
            let rest = trim_whitespace(&t[1..]);
            Ok((Some(prefix.clone()), parse_namespace_url(rest)?))
        }
        _ => Ok((None, parse_namespace_url(t)?)),
    }
}

/// Parses the `<url>` of an `@namespace` rule.
fn parse_namespace_url(toks: &[Token]) -> Result<String, String> {
    let t = trim_whitespace(toks);
    match t {
        [Token::String(u) | Token::Url(u)] => Ok(u.clone()),
        [Token::Function(f), rest @ ..] if f.eq_ignore_ascii_case("url") => {
            let Some((&Token::RParen, inner)) = rest.split_last() else {
                return Err("unclosed `url(`".into());
            };
            match trim_whitespace(inner) {
                [Token::String(u)] => Ok(u.clone()),
                _ => Err("expected one string in `url()`".into()),
            }
        }
        _ => Err("expected a URL or a string".into()),
    }
}

/// Parses the comma-separated `<layer-name>` list of an `@layer` prelude (possibly empty).
/// A name is `ident ('.' ident)*` with no whitespace around the dots.
fn parse_layer_names(prelude: &[Token]) -> Result<Vec<Vec<Arc<str>>>, String> {
    let toks = trim_whitespace(prelude);
    let mut out = Vec::new();
    if toks.is_empty() {
        return Ok(out);
    }
    for entry in toks.split(|t| *t == Token::Comma) {
        let entry = trim_whitespace(entry);
        let mut path: Vec<Arc<str>> = Vec::new();
        let mut want_ident = true;
        for t in entry {
            match (t, want_ident) {
                (Token::Ident(n), true) => {
                    if n.len() > MAX_LAYER_NAME_BYTES {
                        return Err(format!(
                            "layer name longer than {MAX_LAYER_NAME_BYTES} bytes"
                        ));
                    }
                    path.push(Arc::from(n.as_str()));
                    want_ident = false;
                }
                (Token::Delim('.'), false) => want_ident = true,
                _ => return Err("invalid layer name".into()),
            }
        }
        if want_ident {
            return Err("invalid layer name".into());
        }
        out.push(path);
    }
    Ok(out)
}

/// CSSOM view of a specified import. Kept separate from ImportRule so
/// displaying an unsupported condition never causes a resource load.
#[derive(Debug)]
pub struct ImportText {
    pub href: String,
    pub layer: Option<ImportLayer>,
    pub media: String,
    pub css_text: String,
}

impl ImportText {
    pub fn parse(source: &str) -> Option<Self> {
        use crate::MAX_RULE_LIST_BYTES;
        use crate::computed_value::{ident, string};
        if source.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        let mut ends = vec![0];
        let (tokens, chars) = crate::tokenizer::tokenize_with_ends(source, |end| ends.push(end));
        let [Token::AtKeyword(at), tail @ ..] = tokens.as_slice() else {
            return None;
        };
        if !at.eq_ignore_ascii_case("import") {
            return None;
        }
        let body = trim_whitespace(tail);
        let (href, layer, rest) = if let Ok(parts) = import_start(body) {
            parts
        } else {
            // A malformed layer function belongs to the media list. Retry
            // just the URL with the same grammar. Never accept a bad URL.
            let end = if matches!(body.first(), Some(Token::Function(_))) {
                skip_block(body, 0).0
            } else {
                1
            };
            let (href, _, _) = import_start(body.get(..end)?).ok()?;
            let rest = trim_whitespace(&body[end..]);
            if !matches!(rest.first(), Some(Token::Function(f)) if f.eq_ignore_ascii_case("layer"))
            {
                return None;
            }
            (href, None, rest)
        };
        let mut css_text = format!("@import url({})", string(&href));
        match &layer {
            Some(ImportLayer::Anonymous) => css_text.push_str(" layer"),
            Some(ImportLayer::Named(path)) => {
                css_text.push_str(" layer(");
                for (i, n) in path.iter().enumerate() {
                    if i > 0 {
                        css_text.push('.');
                    }
                    css_text.push_str(&ident(n));
                }
                css_text.push(')');
            }
            None => {}
        }
        let rest = trim_whitespace(rest);
        let from = trim_whitespace(&tokens).len() - rest.len();
        let mut offset = from;
        if matches!(rest.first(),Some(Token::Function(f)) if f.eq_ignore_ascii_case("supports")) {
            let (end, closed) = skip_block(rest, 0);
            if !closed {
                return None;
            }
            css_text.push(' ');
            css_text.extend(chars[ends[from]..ends[from + end]].iter());
            offset += end;
        }
        let raw = chars[ends[offset]..].iter().collect::<String>();
        let media = crate::MediaCondition::cssom_queries(&raw)?.join(", ");
        if !media.is_empty() {
            css_text.push(' ');
            css_text.push_str(&media);
        }
        css_text.push(';');
        if css_text.len() > MAX_RULE_LIST_BYTES {
            return None;
        }
        Some(Self {
            href,
            layer,
            media,
            css_text,
        })
    }
}

/// CSSOM reads the original URL and layer even for imports whose supports()
/// condition is false. Parsing these fields never initiates a load.
pub fn import_fields(source: &str) -> Option<(String, Option<ImportLayer>)> {
    let tokens = crate::tokenizer::tokenize(source);
    let [Token::AtKeyword(name), tail @ ..] = trim_whitespace(&tokens) else {
        return None;
    };
    if !name.eq_ignore_ascii_case("import") {
        return None;
    }
    let (href, layer, _) = import_start(tail).ok()?;
    Some((href, layer))
}

fn import_start(body: &[Token]) -> Result<(String, Option<ImportLayer>, &[Token]), String> {
    let body = trim_whitespace(body);
    let (href, rest) = match body {
        [Token::Url(u) | Token::String(u), rest @ ..] => (u.clone(), rest),
        [Token::Function(f), ..] if f.eq_ignore_ascii_case("url") => {
            let (end, closed) = skip_block(body, 0);
            if !closed {
                return Err("unclosed url()".into());
            }
            let [Token::String(u)] = trim_whitespace(&body[1..end - 1]) else {
                return Err("invalid url()".into());
            };
            (u.clone(), &body[end..])
        }
        _ => return Err("it must start with a URL or a string".into()),
    };
    let rest = trim_whitespace(rest);
    let (layer, rest) = match rest {
        [Token::Ident(n), tail @ ..] if n.eq_ignore_ascii_case("layer") => {
            (Some(ImportLayer::Anonymous), tail)
        }
        [Token::Function(f), ..] if f.eq_ignore_ascii_case("layer") => {
            let (end, closed) = skip_block(rest, 0);
            if !closed {
                return Err("unclosed layer()".into());
            }
            let names =
                parse_layer_names(&rest[1..end - 1]).map_err(|e| format!("layer(): {e}"))?;
            let [path] = names.as_slice() else {
                return Err("layer() takes one layer name".into());
            };
            if path.len() > MAX_LAYERS {
                return Err(format!("layer name has more than {MAX_LAYERS} components"));
            }
            (
                Some(ImportLayer::Named(
                    path.iter().map(ToString::to_string).collect(),
                )),
                &rest[end..],
            )
        }
        _ => (None, rest),
    };
    Ok((href, layer, rest))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::selector::{Logical, Pseudo};

    fn parse(css: &str) -> (ParsedRules, Vec<String>) {
        let mut diags = Vec::new();
        let r = parse_rules(css, &mut diags, &[], None, None);
        (r, diags)
    }

    #[test]
    fn plain_rules_are_unchanged() {
        let (r, d) = parse("a { color: red } b, c { width: 1px }");
        assert_eq!(r.rules.len(), 2);
        assert_eq!(r.rules[1].selectors.len(), 2);
        assert!(d.is_empty());
    }

    #[test]
    fn nested_rules_are_flattened_in_source_order() {
        let (r, d) =
            parse(".a { width: 1px; .b { width: 2px } height: 3px; & > .c { width: 4px } }");
        assert!(d.is_empty(), "{d:?}");
        // The rule, the nested `.b`, the declarations after it, the nested `& > .c`.
        let decls: Vec<usize> = r.rules.iter().map(|x| x.declarations.len()).collect();
        assert_eq!(decls, [1, 1, 1, 1]);
        assert_eq!(r.rules[1].selectors[0].parts.len(), 2);
        assert_eq!(r.rules[3].selectors[0].parts.len(), 2);
    }

    #[test]
    fn single_parent_is_inlined_and_keeps_hashes() {
        let (r, _) = parse(".a .b { & > .c { width: 1px } }");
        let s = &r.rules[1].selectors[0];
        assert_eq!(s.parts.len(), 3);
        assert_eq!(s.specificity, (0, 3, 0));
        assert!(!s.ancestor_hashes.is_empty());
    }

    #[test]
    fn list_parent_becomes_is() {
        let (r, _) = parse("#x, .a { .c & { width: 1px } }");
        let s = &r.rules[1].selectors[0];
        assert_eq!(s.parts.len(), 2);
        // `.c :is(#x, .a)`: the largest of the list, (1,0,0), plus `.c`.
        assert_eq!(s.specificity, (1, 1, 0));
        assert!(matches!(
            s.parts[1].compound.pseudos.as_slice(),
            [Pseudo::Logical(Logical::Is, l)] if l.len() == 2
        ));
    }

    #[test]
    fn ampersand_alone_over_a_list_is_is() {
        let (r, _) = parse("a, #b { &.c { width: 1px } }");
        let s = &r.rules[1].selectors[0];
        assert_eq!(s.parts.len(), 1);
        assert_eq!(s.specificity, (1, 1, 0));
        assert_eq!(s.parts[0].compound.classes, ["c"]);
    }

    #[test]
    fn pseudo_element_on_a_nested_selector() {
        let (r, d) = parse(".a { &::before { width: 1px } }");
        assert!(d.is_empty(), "{d:?}");
        let s = &r.rules[1].selectors[0];
        assert_eq!(s.pseudo_element, Some(crate::PseudoElement::Before));
        assert_eq!(s.specificity, (0, 1, 1));
    }

    #[test]
    fn nested_media_declarations_use_the_parent_selector() {
        let (r, d) = parse(".a { @media (min-width: 10px) { width: 1px } }");
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(r.media.len(), 1);
        assert_eq!(r.rules.len(), 2);
        assert_eq!(r.rules[0].media, None);
        assert_eq!(r.rules[1].media, Some(0));
        assert_eq!(r.rules[1].selectors[0].specificity, (0, 1, 0));
    }

    #[test]
    fn nested_container_and_layer_blocks() {
        let (r, d) = parse(
            ".a { @container (min-width: 10px) { .b { width: 1px } } @layer x { width: 2px } }",
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(r.media.len(), 1);
        assert!(matches!(r.media[0].cond, BlockCond::Container(_)));
        let nested = r.rules.iter().find(|x| x.media == Some(0)).unwrap();
        assert_eq!(nested.selectors[0].parts.len(), 2);
        assert_eq!(r.layers.len(), 1);
        assert!(r.rules.iter().any(|x| x.layer == Some(0)));
    }

    #[test]
    fn starting_style_rules_are_flagged_in_source_order() {
        let (r, d) = parse(
            "@starting-style { .a { opacity: 0 } @media (min-width: 1px) { .b { opacity: 0 } } \
             @layer l { .c { opacity: 0 } } } .d { opacity: 1 } \
             @media (min-width: 1px) { @starting-style { .e { opacity: 0 } } } \
             @layer m { @starting-style { .f { opacity: 0 } } }",
        );
        assert!(d.is_empty(), "{d:?}");
        let flags: Vec<bool> = r.rules.iter().map(|x| x.starting).collect();
        assert_eq!(flags, [true, true, true, false, true, true]);
        assert_eq!(r.rules[1].media, Some(0));
        assert!(r.rules[2].layer.is_some());
        assert_eq!(r.rules[4].media, Some(1));
        assert!(r.rules[5].layer.is_some());
    }

    #[test]
    fn nested_starting_style_uses_the_parent_selector() {
        let (r, d) = parse(
            ".a { opacity: 1; @starting-style { opacity: 0; & > .b { width: 0 } } width: 2px }",
        );
        assert!(d.is_empty(), "{d:?}");
        // The rule, the `&` declarations of the block, its nested `& > .b`, the declarations
        // after the block.
        let flags: Vec<bool> = r.rules.iter().map(|x| x.starting).collect();
        assert_eq!(flags, [false, true, true, false]);
        let decls: Vec<usize> = r.rules.iter().map(|x| x.declarations.len()).collect();
        assert_eq!(decls, [1, 1, 1, 1]);
        assert_eq!(r.rules[2].selectors[0].parts.len(), 2);
    }

    #[test]
    fn starting_style_with_a_prelude_or_without_a_block_is_dropped() {
        let (r, d) = parse("@starting-style x { .a { opacity: 0 } } @starting-style; .b { }");
        assert_eq!(r.rules.len(), 1);
        assert!(!r.rules[0].starting);
        assert_eq!(d.len(), 2, "{d:?}");
        // Nested deeper than the block depth cap: dropped, without recursion trouble.
        let deep = "@starting-style { ".repeat(64) + ".a { opacity: 0 }" + &"}".repeat(64);
        let (r, d) = parse(&deep);
        assert!(r.rules.is_empty());
        assert!(!d.is_empty());
    }

    #[test]
    fn invalid_nested_selector_keeps_siblings() {
        let (r, d) = parse(".a { &:nope { width: 1px } .b { width: 2px } }");
        assert_eq!(r.rules.len(), 2);
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn expansion_is_capped_per_selector() {
        // 8 parent selectors of 20 compounds each, `&` repeated: beyond MAX_SELECTOR_NODES.
        let parent = [".a .b .c .d .e .f .g .h .i .j .k .l .m .n .o .p .q .r .s .t"; 8].join(",");
        let (r, d) = parse(&format!("{parent} {{ & & & & {{ width: 1px }} }}"));
        assert_eq!(r.rules.len(), 1);
        assert!(
            d.iter().any(|m| m.contains("selector too complex")),
            "{d:?}"
        );
    }

    #[test]
    fn expansion_depth_is_capped() {
        // Each `.x &` over a one-selector parent adds a level of `:is()`.
        let mut css = String::from("a { ");
        for _ in 0..14 {
            css.push_str(".x & { ");
        }
        css.push_str("width: 1px");
        css.push_str(&"}".repeat(15));
        let (_, d) = parse(&css);
        assert!(d.iter().any(|m| m.contains("levels of `:is()`")), "{d:?}");
    }

    #[test]
    fn unbalanced_input_does_not_panic() {
        for css in [
            ".a { .b {",
            ".a { & ",
            ".a { { } }",
            ".a { > }",
            ".a { @media { } }",
            ".a { @media (min-width: 1px) { .b { ",
            ".a { & { & { & { } } } }",
        ] {
            let _ = parse(css);
        }
    }
}
