//! CSS custom properties (`--*`) and `var()` substitution, following CSS Custom Properties for
//! Cascading Variables Module Level 1.
//!
//! # Model
//!
//! - A custom property declaration keeps its value as a token sequence ([`CustomValue`]),
//!   with leading and trailing whitespace and `!important` removed. Names are case-sensitive.
//!   An empty value (`--x:;`) is valid and distinct from the guaranteed-invalid value.
//! - Custom properties cascade like any property and are inherited. Their initial value is the
//!   guaranteed-invalid value. `initial` sets it, and `inherit` and `unset` inherit the
//!   parent's value. `revert` and `revert-layer` behave as `unset`: the engine has no user
//!   origin and no cascade layers, and the user-agent stylesheet declares no custom property,
//!   so rolling back to an earlier origin always ends at the inherited value.
//! - A value containing `var()` is parsed into a [`VarTemplate`] at parse time. The `var()`
//!   syntax is checked then (`var( <custom-property-name> [, <declaration-value>?]? )`); the
//!   rest of the value is only checked at computed-value time, as the specification requires.
//!   A normal property whose value contains `var()` becomes a [`PendingValue`]: every longhand
//!   it sets (all of them for a shorthand) is cascaded with the same pending value, and at
//!   computed-value time the substituted tokens go through the normal property parser.
//! - Computed custom property values are resolved per element by [`compute_element_vars`]: only
//!   the element's own declarations need work, because inherited values are already computed
//!   (substituted) on the parent. The dependency graph between the element's own declarations
//!   has an edge for every `var()` in a value, fallbacks included (the Level 1 rule). Strongly
//!   connected components are found with an iterative Tarjan walk; every property in a cycle
//!   (a component of two or more properties, or one referencing itself) gets the
//!   guaranteed-invalid value. The other properties are resolved in dependency order, so the
//!   resolution never recurses through properties.
//! - A `var()` whose property is guaranteed-invalid uses its fallback; without a fallback the
//!   declaration is invalid at computed-value time. For a custom property that means the
//!   guaranteed-invalid value; for other properties it means `unset` (the inherited value for
//!   inherited properties, the initial value otherwise). A substituted value that is a single
//!   CSS-wide keyword (`color: var(--u, inherit)`) acts as that keyword.
//! - Each element's computed custom properties live in a [`VarMap`], a persistent map shared
//!   between parent and children (see `varmap.rs`). An element that declares no custom
//!   property shares its parent's map, and maps are only kept for the ancestors of the element
//!   being styled.
//!
//! # Caps (all page input is hostile)
//!
//! | Cap | Value | Effect when exceeded |
//! |---|---|---|
//! | [`MAX_SUBSTITUTED_TOKENS`] | 65 536 tokens | the value (a custom property's computed value, including a declared one without `var()`, or a property's substituted value) is invalid at computed-value time |
//! | [`MAX_VAR_NESTING`] | 32 | a declaration with `var()` nested deeper inside `var()` fallbacks is invalid at parse time |
//! | [`MAX_REFERENCE_CHAIN`] | 64 | a custom property at the end of a longer chain of references between one element's declarations is guaranteed-invalid |
//! | [`ELEMENT_BUDGET`] | 2^20 units per element | substitution work on that element stops |
//! | [`DOCUMENT_BUDGET_BASE`] + [`DOCUMENT_BUDGET_PER_NODE`] × nodes | 2^22 + 64 per node | substitution work in the document stops |
//!
//! Budget units: one per token copied by substitution, [`RESOLVE_COST`] per value resolved and
//! [`INSERT_COST`] per entry added to an element's map. Once a budget is spent, further custom
//! properties with `var()` become guaranteed-invalid, further properties with `var()` become
//! `unset`, and further custom property values that would need a new map entry are ignored
//! (the element keeps its inherited value for that name). Ordinary pages use a small fraction
//! of these budgets; only adversarial pages are affected, which matches the deliberate
//! deviation of the selector matching budget. The token cap stops the "billion laughs"
//! pattern (each variable referencing the previous one several times) after a few levels.
//! The budgets bound the time and the memory of everything else, including many elements that
//! each re-declare many variables.
//!
//! # Registered properties
//!
//! `@property` registrations (see `registered.rs`) change three things here. A registered
//! property that no element sets has its initial value (`var()` finds it when the map has no
//! entry), a non-inheriting one is reset to its initial value in the map handed to children,
//! and a declared value is matched against the syntax once it is substituted: it is stored as
//! its computed value (lengths in px, ...) or, when it does not match (or is in a cycle, or too
//! long), as `unset` would give it (the inherited value, or the initial one when the property
//! does not inherit). Unregistered properties are untyped, inherited and initially
//! guaranteed-invalid.
//!
//! # Environment variables
//!
//! `env()` is a substitution function with the same syntax as `var()`
//! (`env( <custom-ident> <integer>* [, <fallback>]? )`), resolved against the user-agent
//! environment variables of [`crate::Environment`] (the `safe-area-inset-*` and
//! `safe-area-max-inset-*` insets; the other variables are undefined, so their fallback
//! applies). It is substituted at computed-value time to a `<length>` in px, exactly where
//! `var()` is: in any property, in custom properties (it is not a dependency edge of the
//! custom property graph), inside `calc()` and inside `var()` fallbacks. Its syntax is checked
//! at parse time and it shares [`MAX_VAR_NESTING`] with `var()`.
//!
//! # Attribute references (`attr()`)
//!
//! Typed `attr()` (CSS Values 5 §8.7, see `attr.rs`) is a substitution function beside `var()`
//! and `env()`: `attr( <attr-name> <attr-type>? [, <fallback>]? )` resolves against the
//! attributes of the element whose style is being computed, so a template that contains one is
//! never shared between elements. Its fallbacks share [`MAX_VAR_NESTING`] with `var()` and
//! `env()`. Every token an `attr()` contributes is tainted; a custom property's computed value
//! keeps that taint in its map entry ([`VarValue`]), and a tainted value used as or in a `<url>`
//! makes the declaration invalid at computed-value time (CSS Values 5 §8.7.2). `content` keeps
//! its own `attr(name)` handling (typed `attr()` there is invalid).
//!
//! # Not supported
//!
//! - Other substitution functions.
//!
//! `var()` and `env()` work anywhere in a value, including inside `calc()`, `min()`, `max()`
//! and `clamp()`: substitution happens on tokens first, then the property parser (with its math
//! function parser and that parser's own depth and operand caps) reads the result.
//! - Reading custom property values from outside the crate (there is no script or
//!   `getComputedStyle`); they only feed `var()`.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

use crate::Viewport;
use crate::env::Environment;
use crate::media::MediaQueryList;
use crate::properties::{DeclKind, DeclValue, Prop, parse_property};
use crate::registered::{Registry, Syntax, compute};
use crate::selector::{Namespaces, NsConstraint};
use crate::tokenizer::Token;
use crate::values::Ctx;
use crate::varmap::{Slot, VarMap, VarValue};

/// Most tokens one value may hold after `var()` substitution. A longer custom property value
/// (declared or substituted) is the guaranteed-invalid value, and a longer substituted property
/// value makes the declaration invalid at computed-value time. Browsers treat over-long
/// substitution results as invalid in the same way.
pub(crate) const MAX_SUBSTITUTED_TOKENS: usize = 65_536;

/// Deepest nesting of substitution functions (`var()` and `env()`) inside their fallbacks in
/// one declaration. Deeper values are invalid at parse time. This bounds the recursion of
/// substitution.
pub(crate) const MAX_VAR_NESTING: usize = 32;

/// Longest chain of references between the custom properties declared on one element
/// (`--a: var(--b)`, `--b: var(--c)`, ...). A property further down the chain is
/// guaranteed-invalid. Chains through inherited values do not count: those are already
/// computed on the parent.
pub(crate) const MAX_REFERENCE_CHAIN: u32 = 64;

/// Substitution work allowed per element, in budget units (see the module documentation).
pub(crate) const ELEMENT_BUDGET: u64 = 1 << 20;

/// Substitution work allowed per style computation: this base plus
/// [`DOCUMENT_BUDGET_PER_NODE`] for every node of the document.
pub(crate) const DOCUMENT_BUDGET_BASE: u64 = 1 << 22;

/// See [`DOCUMENT_BUDGET_BASE`].
pub(crate) const DOCUMENT_BUDGET_PER_NODE: u64 = 64;

/// Budget units charged per value resolved (a custom property with `var()`, or a property
/// with `var()`), so that values substituting nothing still cost something.
pub(crate) const RESOLVE_COST: u64 = 1;

/// Budget units charged per entry added to an element's custom property map (a proxy for the
/// trie nodes the entry allocates).
pub(crate) const INSERT_COST: u64 = 16;

/// One part of a [`VarTemplate`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Piece {
    /// Tokens `start..end` of the template, copied unchanged.
    Lit { start: usize, end: usize },
    /// `var(name)` or `var(name, fallback)`. An empty fallback (`var(--x,)`) is `Some([])`.
    Var {
        name: Arc<str>,
        fallback: Option<Vec<Piece>>,
    },
    /// `env(name <integer>* [, fallback]?)`. An empty fallback (`env(x,)`) is `Some([])`.
    Env {
        name: Arc<str>,
        /// Integer index tokens followed the name (no user-agent variable takes indices).
        indices: bool,
        fallback: Option<Vec<Piece>>,
    },
    /// `attr(name type?, fallback?)` (see `attr.rs`). An empty fallback (`attr(x,)`) is
    /// `Some([])`.
    Attr {
        name: Arc<str>,
        namespace: Option<NsConstraint>,
        ty: crate::attr::AttrType,
        fallback: Option<Vec<Piece>>,
    },
    /// `sibling-index()` (CSS Values 5): the element's 1-based index among its element
    /// siblings, substituted as an integer token at computed-value time.
    SiblingIndex,
    /// `sibling-count()`: the number of the element's element siblings (including itself).
    SiblingCount,
    /// `if(...)` (CSS Values 5): conditional value selection. The first branch whose condition
    /// holds contributes its pieces; with no match nothing is substituted.
    If { branches: Vec<IfBranch> },
}

/// One branch of an `if()` function.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IfBranch {
    pub(crate) cond: IfCond,
    /// The branch value's tokens, which its literal pieces index into.
    tokens: Box<[Token]>,
    pieces: Vec<Piece>,
}

/// A condition of `if()`. `Supports` is decided at parse time because the engine's support
/// does not depend on the element; the other tests are evaluated at computed-value time.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum IfCond {
    Else,
    Supports(bool),
    Media(MediaQueryList),
    Style(StyleQuery),
    Not(Box<IfCond>),
    And(Vec<IfCond>),
    Or(Vec<IfCond>),
}

/// A `style()` test in `if()` over the element's own computed custom properties
/// (CSS Containment 3 style queries).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StyleQuery {
    /// `style(--name)` (true when an unregistered property is not guaranteed-invalid, or a
    /// registered one differs from its initial value) or `style(--name: value)`.
    Feature {
        name: Arc<str>,
        value: Option<Arc<[Token]>>,
    },
    Range {
        name: Arc<str>,
        checks: Vec<(char, bool, String, f64)>,
    },
    Not(Box<StyleQuery>),
    And(Vec<StyleQuery>),
    Or(Vec<StyleQuery>),
}

/// A declaration value containing `var()`, split into literal token runs and references.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VarTemplate {
    tokens: Box<[Token]>,
    pieces: Vec<Piece>,
    /// Every referenced name, fallbacks included, without duplicates: the dependency edges.
    refs: Vec<Arc<str>>,
    /// Any `attr()` in the value, fallbacks included: the result depends on the element's
    /// attributes, so it is never shared between elements.
    pub(crate) has_attr: bool,
    /// Any `sibling-index()` / `sibling-count()` in the value: the result depends on the
    /// element's position among its siblings, so it is never shared between elements.
    pub(crate) has_sibling: bool,
}

impl VarTemplate {
    /// Adds the custom properties that the value depends on, and others that it only names.
    pub(crate) fn mentions(&self, names: &mut HashSet<Arc<str>>) {
        names.extend(self.refs.iter().cloned());
        for t in &self.tokens {
            if let Token::Ident(n) = t
                && is_custom_property_name(n)
                && !names.contains(&**n)
            {
                names.insert(Arc::from(&**n));
            }
        }
    }
}

/// The specified value of a custom property declaration.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CustomValue {
    Inherit,
    Initial,
    Unset,
    /// A value without substitution functions: it is its own computed value (shared between
    /// elements that declare it, so the map keeps the same entry).
    Tokens(Arc<VarValue>),
    /// A value with `var()`, substituted at computed-value time.
    Template(Arc<VarTemplate>),
}

/// A normal property declaration whose value contains `var()`. The same value is shared by
/// every longhand of a shorthand.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingValue {
    /// The property as written (lower-case), longhand or shorthand.
    pub(crate) property: Box<str>,
    /// Side of a logical pair to extract after validating the whole substituted value.
    pub(crate) pair_end: Option<bool>,
    pub(crate) template: VarTemplate,
}

/// True for `--` followed by at least one more character. `--` alone is reserved.
pub(crate) fn is_custom_property_name(s: &str) -> bool {
    s.len() > 2 && s.starts_with("--")
}

/// True when `toks` contain a `var()`, `env()` or `attr()` function anywhere.
pub(crate) fn contains_substitution(toks: &[Token]) -> bool {
    toks.iter().any(|t| {
        matches!(
            t,
            Token::Function(n)
                if n.eq_ignore_ascii_case("var")
                    || n.eq_ignore_ascii_case("env")
                    || n.eq_ignore_ascii_case("attr")
                    || n.eq_ignore_ascii_case("sibling-index")
                    || n.eq_ignore_ascii_case("sibling-count")
                    || n.eq_ignore_ascii_case("if")
        )
    })
}

/// True when `toks` contain a `sibling-index()` or `sibling-count()` function anywhere.
pub(crate) fn contains_sibling(toks: &[Token]) -> bool {
    toks.iter().any(|t| {
        matches!(t, Token::Function(n) if n.eq_ignore_ascii_case("sibling-index") || n.eq_ignore_ascii_case("sibling-count"))
    })
}

/// True when `toks` contain a `var()` or `env()` function anywhere: the substitution functions
/// `content` accepts in its template path (it handles untyped `attr(name)` itself).
pub(crate) fn contains_var_env(toks: &[Token]) -> bool {
    toks.iter().any(|t| {
        matches!(t, Token::Function(n) if n.eq_ignore_ascii_case("var") || n.eq_ignore_ascii_case("env"))
    })
}

/// True when `toks` contain an `if()` function anywhere.
pub(crate) fn contains_if(toks: &[Token]) -> bool {
    toks.iter()
        .any(|t| matches!(t, Token::Function(n) if n.eq_ignore_ascii_case("if")))
}

/// True when `toks` contain an `attr()` function anywhere.
pub(crate) fn contains_attr(toks: &[Token]) -> bool {
    toks.iter()
        .any(|t| matches!(t, Token::Function(n) if n.eq_ignore_ascii_case("attr")))
}

/// True when the declaration's value is (or sets) a template with an `attr()`: the element's
/// style then depends on its attributes, not only on the rules it matched.
pub(crate) fn declaration_uses_attr(d: &crate::properties::Declaration) -> bool {
    decl_kind_uses_attr(&d.kind)
}

fn decl_kind_uses_attr(k: &DeclKind) -> bool {
    match k {
        DeclKind::Pending(_, p) => p.template.has_attr,
        DeclKind::Custom(_, CustomValue::Template(t)) => t.has_attr,
        DeclKind::Logical(flows) => flows.iter().any(decl_kind_uses_attr),
        _ => false,
    }
}

/// True when the declaration's value uses `sibling-index()` or `sibling-count()`: the element's
/// style then depends on its sibling position, so it is never shared.
pub(crate) fn declaration_uses_sibling(d: &crate::properties::Declaration) -> bool {
    decl_kind_uses_sibling(&d.kind)
}

fn decl_kind_uses_sibling(k: &DeclKind) -> bool {
    match k {
        DeclKind::Pending(_, p) => p.template.has_sibling,
        DeclKind::Custom(_, CustomValue::Template(t)) => t.has_sibling,
        DeclKind::Logical(flows) => flows.iter().any(decl_kind_uses_sibling),
        _ => false,
    }
}

/// Parses a custom property value (the tokens after the colon, `!important` already
/// removed). Returns an error message for an invalid declaration.
#[cfg(test)]
pub(crate) fn parse_custom_value(toks: &[Token]) -> Result<CustomValue, String> {
    parse_custom_value_with(toks, &Namespaces::default())
}

/// [`parse_custom_value`] with the stylesheet's `@namespace` map for namespaced `attr()`
/// names.
pub(crate) fn parse_custom_value_with(
    toks: &[Token],
    ns: &Namespaces,
) -> Result<CustomValue, String> {
    let toks = trim_whitespace(toks);
    if let [Token::Ident(k)] = toks {
        match k.to_ascii_lowercase().as_str() {
            "initial" => return Ok(CustomValue::Initial),
            "inherit" => return Ok(CustomValue::Inherit),
            "unset" | "revert" | "revert-layer" => return Ok(CustomValue::Unset),
            _ => {}
        }
    }
    Ok(match parse_template_with(toks, true, ns)? {
        Some(t) => CustomValue::Template(Arc::new(t)),
        None => CustomValue::Tokens(Arc::new(VarValue {
            tokens: Arc::from(toks),
            tainted: false,
        })),
    })
}

/// Strips leading and trailing whitespace tokens.
pub(crate) fn trim_whitespace(mut toks: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = toks {
        toks = rest;
    }
    while let [rest @ .., Token::Whitespace] = toks {
        toks = rest;
    }
    toks
}

#[derive(Copy, Clone, PartialEq)]
enum Block {
    /// A non-substitution block, with its closing token.
    Other(char),
    /// An open `var(` whose fallback is being read.
    Var,
    /// An open `env(` whose fallback is being read.
    Env,
    /// An open `attr(` whose fallback is being read.
    Attr,
}

/// The substitution function a fallback frame belongs to.
enum Open {
    Var(Arc<str>),
    Env {
        name: Arc<str>,
        indices: bool,
    },
    Attr {
        name: Arc<str>,
        namespace: Option<NsConstraint>,
        ty: crate::attr::AttrType,
    },
}

struct Frame {
    /// The substitution function this frame is the fallback of; `None` for the whole value.
    open: Option<Open>,
    pieces: Vec<Piece>,
    lit_start: usize,
}

impl Frame {
    fn flush(&mut self, end: usize) {
        if self.lit_start < end {
            self.pieces.push(Piece::Lit {
                start: self.lit_start,
                end,
            });
        }
        self.lit_start = end;
    }
}

/// Checks that `toks` are a valid `<declaration-value>` with valid substitution functions and
/// splits them into a template. `Ok(None)` means the value is valid and contains none.
///
/// Rejected: bad strings and URLs, unmatched `)`, `]` or `}`, `;` or `!` at the top level of
/// the value or of a substitution fallback, `var()` without a custom property name or with
/// anything but `,` or `)` after it, `env()` without a valid environment variable name (an
/// identifier that is not a CSS-wide keyword or `default`), non-integer tokens between the
/// name and `,`/`)`, malformed `attr()` headers, and substitution nesting deeper than
/// [`MAX_VAR_NESTING`]. Blocks left open at the end are closed, as at the end of a stylesheet.
/// The walk is iterative, so deeply nested blocks cannot overflow the stack.
pub(crate) fn parse_template(toks: &[Token]) -> Result<Option<VarTemplate>, String> {
    parse_template_with(toks, true, &Namespaces::default())
}

/// [`parse_template`] with `attr`: false to leave `attr()` functions as ordinary tokens (the
/// `content` property handles its own untyped `attr(name)`), and `ns` the stylesheet's
/// `@namespace` map for namespaced `attr()` names.
pub(crate) fn parse_template_with(
    toks: &[Token],
    attr: bool,
    ns: &Namespaces,
) -> Result<Option<VarTemplate>, String> {
    parse_template_at(toks, attr, ns, 0)
}

/// Recursive template parsing (`if()` branches and `supports()` declarations inside them);
/// `base_depth` is the substitution nesting inherited from enclosing functions.
fn parse_template_at(
    toks: &[Token],
    attr: bool,
    ns: &Namespaces,
    base_depth: usize,
) -> Result<Option<VarTemplate>, String> {
    let _guard = ParseDepthGuard::enter()?;
    if base_depth > MAX_VAR_NESTING {
        return Err(format!(
            "substitution functions nested deeper than {MAX_VAR_NESTING} levels"
        ));
    }
    let mut frames = vec![Frame {
        open: None,
        pieces: Vec::new(),
        lit_start: 0,
    }];
    let mut blocks: Vec<Block> = Vec::new();
    let mut var_depth = base_depth;
    let mut refs: Vec<Arc<str>> = Vec::new();
    // `env()`, `attr()` and the sibling functions make a template too, with no dependency
    // edge.
    let mut has_sub = false;
    let mut has_attr = false;
    let mut has_sibling = false;
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Token::BadString | Token::BadUrl => return Err("bad string or URL in value".into()),
            Token::Function(n) if n.eq_ignore_ascii_case("var") => {
                let mut j = i + 1;
                while toks.get(j) == Some(&Token::Whitespace) {
                    j += 1;
                }
                let name: Arc<str> = match toks.get(j) {
                    Some(Token::Ident(s)) if is_custom_property_name(s) => Arc::from(s.as_str()),
                    _ => return Err("`var()` needs a custom property name".into()),
                };
                j += 1;
                while toks.get(j) == Some(&Token::Whitespace) {
                    j += 1;
                }
                let Some(frame) = frames.last_mut() else {
                    return Err("internal: no frame".into());
                };
                frame.flush(i);
                has_sub = true;
                refs.push(name.clone());
                match toks.get(j) {
                    // `var(--x` closed by the end of the input.
                    None | Some(Token::RParen) => {
                        frame.pieces.push(Piece::Var {
                            name,
                            fallback: None,
                        });
                        i = (j + 1).min(toks.len());
                        frame.lit_start = i;
                    }
                    Some(Token::Comma) => {
                        var_depth += 1;
                        if var_depth > MAX_VAR_NESTING {
                            return Err(format!(
                                "`var()` nested deeper than {MAX_VAR_NESTING} levels"
                            ));
                        }
                        blocks.push(Block::Var);
                        i = j + 1;
                        frames.push(Frame {
                            open: Some(Open::Var(name)),
                            pieces: Vec::new(),
                            lit_start: i,
                        });
                    }
                    Some(_) => {
                        return Err("`var()`: expected `,` or `)` after the name".into());
                    }
                }
                continue;
            }
            Token::Function(n) if n.eq_ignore_ascii_case("env") => {
                let mut j = i + 1;
                while toks.get(j) == Some(&Token::Whitespace) {
                    j += 1;
                }
                let name: Arc<str> = match toks.get(j) {
                    Some(Token::Ident(s)) if crate::env::is_valid_name(s) => Arc::from(s.as_str()),
                    _ => return Err("`env()` needs an environment variable name".into()),
                };
                j += 1;
                let mut indices = false;
                loop {
                    while toks.get(j) == Some(&Token::Whitespace) {
                        j += 1;
                    }
                    match toks.get(j) {
                        Some(Token::Number { is_int: true, .. }) => {
                            indices = true;
                            j += 1;
                        }
                        _ => break,
                    }
                }
                let Some(frame) = frames.last_mut() else {
                    return Err("internal: no frame".into());
                };
                frame.flush(i);
                has_sub = true;
                match toks.get(j) {
                    // `env(--x` closed by the end of the input.
                    None | Some(Token::RParen) => {
                        frame.pieces.push(Piece::Env {
                            name,
                            indices,
                            fallback: None,
                        });
                        i = (j + 1).min(toks.len());
                        frame.lit_start = i;
                    }
                    Some(Token::Comma) => {
                        var_depth += 1;
                        if var_depth > MAX_VAR_NESTING {
                            return Err(format!(
                                "substitution functions nested deeper than {MAX_VAR_NESTING} levels"
                            ));
                        }
                        blocks.push(Block::Env);
                        i = j + 1;
                        frames.push(Frame {
                            open: Some(Open::Env { name, indices }),
                            pieces: Vec::new(),
                            lit_start: i,
                        });
                    }
                    Some(_) => {
                        return Err(
                            "`env()`: expected `,` or `)` after the name and its indices".into(),
                        );
                    }
                }
                continue;
            }
            Token::Function(n)
                if n.eq_ignore_ascii_case("sibling-index")
                    || n.eq_ignore_ascii_case("sibling-count") =>
            {
                let kind = if n.eq_ignore_ascii_case("sibling-index") {
                    Piece::SiblingIndex
                } else {
                    Piece::SiblingCount
                };
                let mut j = i + 1;
                while toks.get(j) == Some(&Token::Whitespace) {
                    j += 1;
                }
                if toks.get(j) != Some(&Token::RParen) {
                    return Err("`sibling-index()` / `sibling-count()` take no arguments".into());
                }
                let Some(frame) = frames.last_mut() else {
                    return Err("internal: no frame".into());
                };
                frame.flush(i);
                has_sub = true;
                has_sibling = true;
                frame.pieces.push(kind);
                i = j + 1;
                frame.lit_start = i;
                continue;
            }
            Token::Function(n) if n.eq_ignore_ascii_case("if") => {
                if var_depth + 1 > MAX_VAR_NESTING {
                    return Err(format!(
                        "substitution functions nested deeper than {MAX_VAR_NESTING} levels"
                    ));
                }
                let (end, closed) = crate::parser::skip_block(toks, i);
                let body_end = if closed { end - 1 } else { end };
                let body = toks.get(i + 1..body_end).unwrap_or(&[]);
                let parsed = parse_if_branches(body, attr, ns, var_depth + 1)?;
                let Some(frame) = frames.last_mut() else {
                    return Err("internal: no frame".into());
                };
                frame.flush(i);
                has_sub = true;
                has_attr |= parsed.has_attr;
                has_sibling |= parsed.has_sibling;
                refs.extend(parsed.refs);
                frame.pieces.push(Piece::If {
                    branches: parsed.branches,
                });
                i = end;
                frame.lit_start = i;
                continue;
            }
            Token::Function(n) if attr && n.eq_ignore_ascii_case("attr") => {
                let header = crate::attr::parse_attr_header(toks, i, ns)?;
                let Some(frame) = frames.last_mut() else {
                    return Err("internal: no frame".into());
                };
                frame.flush(i);
                has_sub = true;
                has_attr = true;
                if header.has_fallback {
                    var_depth += 1;
                    if var_depth > MAX_VAR_NESTING {
                        return Err(format!(
                            "substitution functions nested deeper than {MAX_VAR_NESTING} levels"
                        ));
                    }
                    blocks.push(Block::Attr);
                    i = header.next;
                    frames.push(Frame {
                        open: Some(Open::Attr {
                            name: header.name,
                            namespace: header.namespace,
                            ty: header.ty,
                        }),
                        pieces: Vec::new(),
                        lit_start: i,
                    });
                } else {
                    frame.pieces.push(Piece::Attr {
                        name: header.name,
                        namespace: header.namespace,
                        ty: header.ty,
                        fallback: None,
                    });
                    i = header.next;
                    frame.lit_start = i;
                }
                continue;
            }
            Token::Function(_) | Token::LParen => blocks.push(Block::Other(')')),
            Token::LBracket => blocks.push(Block::Other(']')),
            Token::LBrace => blocks.push(Block::Other('}')),
            t @ (Token::RParen | Token::RBracket | Token::RBrace) => {
                let c = match t {
                    Token::RParen => ')',
                    Token::RBracket => ']',
                    _ => '}',
                };
                match blocks.last() {
                    Some(Block::Other(e)) if *e == c => {
                        blocks.pop();
                    }
                    Some(Block::Var | Block::Env | Block::Attr) if c == ')' => {
                        blocks.pop();
                        var_depth -= 1;
                        close_var_frame(&mut frames, i, i + 1)?;
                    }
                    _ => return Err("unmatched closing bracket in value".into()),
                }
            }
            Token::Semicolon | Token::Delim('!')
                if matches!(
                    blocks.last(),
                    None | Some(Block::Var | Block::Env | Block::Attr)
                ) =>
            {
                return Err("`;` or `!` at the top level of a value".into());
            }
            _ => {}
        }
        i += 1;
    }
    let end = toks.len();
    while frames.len() > 1 {
        close_var_frame(&mut frames, end, end)?;
    }
    if !has_sub {
        return Ok(None);
    }
    let Some(mut root) = frames.pop() else {
        return Err("internal: no frame".into());
    };
    root.flush(end);
    refs.sort_unstable();
    refs.dedup();
    Ok(Some(VarTemplate {
        tokens: toks.into(),
        pieces: root.pieces,
        refs,
        has_attr,
        has_sibling,
    }))
}

/// Most branches an `if()` function may have. A longer function is invalid at parse time.
pub(crate) const MAX_IF_BRANCHES: usize = 64;

/// Deepest total recursion of template parsing (`if()` branches and `supports()` declarations
/// inside them). Bounds the stack of the recursive `if()` parser.
const MAX_IF_PARSE_DEPTH: u32 = 64;

thread_local! {
    static PARSE_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Lowers the thread-local parse depth on drop.
struct ParseDepthGuard;

impl ParseDepthGuard {
    fn enter() -> Result<ParseDepthGuard, String> {
        let depth = PARSE_DEPTH.with(|d| {
            let v = d.get().saturating_add(1);
            d.set(v);
            v
        });
        if depth > MAX_IF_PARSE_DEPTH {
            PARSE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
            return Err("`if()` nested too deep".into());
        }
        Ok(ParseDepthGuard)
    }
}

impl Drop for ParseDepthGuard {
    fn drop(&mut self) {
        PARSE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

fn skip_style_ws(toks: &[Token], mut i: usize) -> usize {
    while matches!(toks.get(i), Some(Token::Whitespace)) {
        i += 1;
    }
    i
}

/// Splits an `if()` body into its `;`-separated branches at the top level. A trailing empty
/// branch (from a last `;`) is allowed; any other empty branch is invalid.
fn split_if_branches(body: &[Token]) -> Result<Vec<&[Token]>, String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < body.len() {
        match &body[i] {
            Token::Semicolon => {
                parts.push(&body[start..i]);
                i += 1;
                start = i;
            }
            t if crate::parser::opens_block(t) => {
                let (end, _) = crate::parser::skip_block(body, i);
                i = end.max(i + 1);
            }
            _ => i += 1,
        }
    }
    parts.push(&body[start..]);
    if parts.len() > 1 && trim_whitespace(parts[parts.len() - 1]).is_empty() {
        parts.pop();
    }
    if parts.iter().any(|p| trim_whitespace(p).is_empty()) {
        return Err("empty `if()` branch".into());
    }
    if parts.len() > MAX_IF_BRANCHES {
        return Err(format!("`if()` has more than {MAX_IF_BRANCHES} branches"));
    }
    Ok(parts)
}

/// Splits one `if()` branch at its first top-level `:`.
fn split_if_colon(branch: &[Token]) -> Result<(&[Token], &[Token]), String> {
    let mut i = 0;
    while i < branch.len() {
        match &branch[i] {
            Token::Colon => {
                return Ok((
                    trim_whitespace(&branch[..i]),
                    trim_whitespace(&branch[i + 1..]),
                ));
            }
            t if crate::parser::opens_block(t) => {
                let (end, _) = crate::parser::skip_block(branch, i);
                i = end.max(i + 1);
            }
            _ => i += 1,
        }
    }
    Err("`if()` branch needs `:`".into())
}

struct IfParsed {
    branches: Vec<IfBranch>,
    refs: Vec<Arc<str>>,
    has_attr: bool,
    has_sibling: bool,
}

/// Parses the body of one `if(...)`: branches with their conditions and value pieces.
fn parse_if_branches(
    body: &[Token],
    attr: bool,
    ns: &Namespaces,
    nested_depth: usize,
) -> Result<IfParsed, String> {
    let mut out = IfParsed {
        branches: Vec::new(),
        refs: Vec::new(),
        has_attr: false,
        has_sibling: false,
    };
    let mut seen_else = false;
    for part in split_if_branches(body)? {
        let (cond_toks, value_toks) = split_if_colon(part)?;
        let cond = parse_if_condition(cond_toks, ns, 0)?;
        let (tokens, pieces, refs, has_attr, has_sibling) =
            match parse_template_at(value_toks, attr, ns, nested_depth)? {
                Some(t) => (t.tokens, t.pieces, t.refs, t.has_attr, t.has_sibling),
                None => {
                    let tokens: Box<[Token]> = value_toks.to_vec().into();
                    let pieces = if tokens.is_empty() {
                        Vec::new()
                    } else {
                        vec![Piece::Lit {
                            start: 0,
                            end: tokens.len(),
                        }]
                    };
                    (tokens, pieces, Vec::new(), false, false)
                }
            };
        collect_if_refs(&cond, &mut out.refs);
        out.refs.extend(refs);
        out.has_attr |= has_attr;
        out.has_sibling |= has_sibling;
        if seen_else {
            continue;
        }
        if matches!(cond, IfCond::Else) {
            seen_else = true;
        }
        out.branches.push(IfBranch {
            cond,
            tokens,
            pieces,
        });
    }
    Ok(out)
}

fn collect_if_refs(cond: &IfCond, refs: &mut Vec<Arc<str>>) {
    match cond {
        IfCond::Else | IfCond::Supports(_) | IfCond::Media(_) => {}
        IfCond::Style(q) => collect_style_refs(q, refs),
        IfCond::Not(x) => collect_if_refs(x, refs),
        IfCond::And(v) | IfCond::Or(v) => {
            for c in v {
                collect_if_refs(c, refs);
            }
        }
    }
}

fn collect_style_refs(q: &StyleQuery, refs: &mut Vec<Arc<str>>) {
    match q {
        StyleQuery::Feature { name, .. } | StyleQuery::Range { name, .. } => {
            refs.push(name.clone())
        }
        StyleQuery::Not(x) => collect_style_refs(x, refs),
        StyleQuery::And(v) | StyleQuery::Or(v) => {
            for c in v {
                collect_style_refs(c, refs);
            }
        }
    }
}

fn has_top_level_comma(toks: &[Token]) -> bool {
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Token::Comma => return true,
            t if crate::parser::opens_block(t) => {
                let (end, _) = crate::parser::skip_block(toks, i);
                i = end.max(i + 1);
            }
            _ => i += 1,
        }
    }
    false
}

/// Parses an `<if-condition>`: `else` or a boolean expression of `supports()`, `media()` and
/// `style()` tests.
fn parse_if_condition(toks: &[Token], ns: &Namespaces, depth: usize) -> Result<IfCond, String> {
    if depth > MAX_VAR_NESTING {
        return Err("`if()` condition nested too deep".into());
    }
    let t = trim_whitespace(toks);
    if t.is_empty() {
        return Err("empty `if()` condition".into());
    }
    if let [Token::Ident(id)] = t
        && id.eq_ignore_ascii_case("else")
    {
        return Ok(IfCond::Else);
    }
    parse_if_bool(t, ns, depth)
}

fn parse_if_bool(toks: &[Token], ns: &Namespaces, depth: usize) -> Result<IfCond, String> {
    let start = skip_style_ws(toks, 0);
    if let Some(Token::Ident(id)) = toks.get(start)
        && id.eq_ignore_ascii_case("not")
    {
        let after = skip_style_ws(toks, start + 1);
        let (inner, next) = parse_if_primary(toks, after, ns, depth)?;
        if skip_style_ws(toks, next) < toks.len() {
            return Err("`not` in an `if()` condition takes one test".into());
        }
        return Ok(IfCond::Not(Box::new(inner)));
    }
    let (first, mut i) = parse_if_primary(toks, 0, ns, depth)?;
    let mut op: Option<bool> = None;
    let mut items = vec![first];
    loop {
        i = skip_style_ws(toks, i);
        if i >= toks.len() {
            break;
        }
        let Some(Token::Ident(k)) = toks.get(i) else {
            return Err("expected `and` or `or` in an `if()` condition".into());
        };
        let is_and = if k.eq_ignore_ascii_case("and") {
            true
        } else if k.eq_ignore_ascii_case("or") {
            false
        } else {
            return Err("expected `and` or `or` in an `if()` condition".into());
        };
        if let Some(o) = op
            && o != is_and
        {
            return Err("mixed `and`/`or` in an `if()` condition".into());
        }
        op = Some(is_and);
        let next = skip_style_ws(toks, i + 1);
        let (item, ni) = parse_if_primary(toks, next, ns, depth)?;
        items.push(item);
        i = ni;
    }
    Ok(match op {
        Some(true) => IfCond::And(items),
        Some(false) => IfCond::Or(items),
        None => items.remove(0),
    })
}

fn parse_if_primary(
    toks: &[Token],
    i: usize,
    ns: &Namespaces,
    depth: usize,
) -> Result<(IfCond, usize), String> {
    if depth > MAX_VAR_NESTING {
        return Err("`if()` condition nested too deep".into());
    }
    let i = skip_style_ws(toks, i);
    let Some(tok) = toks.get(i) else {
        return Err("incomplete `if()` condition".into());
    };
    match tok {
        Token::Ident(id) if id.eq_ignore_ascii_case("not") => {
            let after = skip_style_ws(toks, i + 1);
            let (inner, next) = parse_if_primary(toks, after, ns, depth + 1)?;
            Ok((IfCond::Not(Box::new(inner)), next))
        }
        Token::LParen => {
            let (end, closed) = crate::parser::skip_block(toks, i);
            if !closed || end < i + 2 {
                return Err("unclosed `(` in an `if()` condition".into());
            }
            let inner = &toks[i + 1..end - 1];
            let cond = parse_if_bool(trim_whitespace(inner), ns, depth + 1)?;
            Ok((cond, end))
        }
        Token::Function(name) => {
            let (end, closed) = crate::parser::skip_block(toks, i);
            if !closed {
                return Err(format!("unclosed `{name}()` in an `if()` condition"));
            }
            let inner = &toks[i + 1..end - 1];
            let lname = name.to_ascii_lowercase();
            let cond = match lname.as_str() {
                "supports" => {
                    let value = crate::supports::evaluate_if_supports_with(inner, ns)
                        .ok_or_else(|| "invalid `supports()` test in `if()`".to_string())?;
                    IfCond::Supports(value)
                }
                "media" => {
                    let t = trim_whitespace(inner);
                    if t.is_empty() || has_top_level_comma(t) {
                        return Err("`media()` in `if()` takes one media condition".into());
                    }
                    // A bare feature (`width < 700px`) is a media condition in the test, but
                    // the media query parser expects it parenthesised.
                    let first = t.first();
                    let wrap = t.len() > 1
                        && !matches!(first, Some(Token::LParen) | Some(Token::Function(_)))
                        && !matches!(first, Some(Token::Ident(s)) if s.eq_ignore_ascii_case("not"));
                    let wrapped: Vec<Token>;
                    let prelude = if wrap {
                        wrapped = std::iter::once(Token::LParen)
                            .chain(t.iter().cloned())
                            .chain(std::iter::once(Token::RParen))
                            .collect();
                        &wrapped[..]
                    } else {
                        t
                    };
                    let list = crate::media::parse_media_query_list(prelude)
                        .map_err(|e| format!("invalid `media()` test in `if()`: {e}"))?;
                    if list.is_empty() {
                        return Err("empty `media()` test in `if()`".into());
                    }
                    IfCond::Media(list)
                }
                "style" => IfCond::Style(parse_style_query(inner, depth + 1)?),
                _ => {
                    return Err(format!(
                        "unsupported test `{name}()` in an `if()` condition"
                    ));
                }
            };
            Ok((cond, end))
        }
        _ => Err("invalid `if()` condition".into()),
    }
}

/// Parses the `<style-query>` of `style(...)`: custom property tests joined by `and`, `or` and
/// `not`, with parentheses around compound parts.
pub(crate) fn parse_style_query(toks: &[Token], depth: usize) -> Result<StyleQuery, String> {
    if depth > MAX_VAR_NESTING {
        return Err("`style()` test nested too deep".into());
    }
    let t = trim_whitespace(toks);
    if t.is_empty() {
        return Err("empty `style()` test".into());
    }
    parse_style_expr(t, depth)
}

fn parse_style_expr(toks: &[Token], depth: usize) -> Result<StyleQuery, String> {
    let start = skip_style_ws(toks, 0);
    if let Some(Token::Ident(id)) = toks.get(start)
        && id.eq_ignore_ascii_case("not")
    {
        let after = skip_style_ws(toks, start + 1);
        let (inner, next) = parse_style_primary(toks, after, depth)?;
        if skip_style_ws(toks, next) < toks.len() {
            return Err("`not` in a `style()` test takes one test".into());
        }
        return Ok(StyleQuery::Not(Box::new(inner)));
    }
    let (first, mut i) = parse_style_primary(toks, 0, depth)?;
    let mut op: Option<bool> = None;
    let mut items = vec![first];
    loop {
        i = skip_style_ws(toks, i);
        if i >= toks.len() {
            break;
        }
        let Some(Token::Ident(k)) = toks.get(i) else {
            return Err("expected `and` or `or` in a `style()` test".into());
        };
        let is_and = if k.eq_ignore_ascii_case("and") {
            true
        } else if k.eq_ignore_ascii_case("or") {
            false
        } else {
            return Err("expected `and` or `or` in a `style()` test".into());
        };
        if let Some(o) = op
            && o != is_and
        {
            return Err("mixed `and`/`or` in a `style()` test".into());
        }
        op = Some(is_and);
        let next = skip_style_ws(toks, i + 1);
        let (item, ni) = parse_style_primary(toks, next, depth)?;
        items.push(item);
        i = ni;
    }
    Ok(match op {
        Some(true) => StyleQuery::And(items),
        Some(false) => StyleQuery::Or(items),
        None => items.remove(0),
    })
}

fn parse_style_primary(
    toks: &[Token],
    i: usize,
    depth: usize,
) -> Result<(StyleQuery, usize), String> {
    if depth > MAX_VAR_NESTING {
        return Err("`style()` test nested too deep".into());
    }
    let i = skip_style_ws(toks, i);
    let Some(tok) = toks.get(i) else {
        return Err("incomplete `style()` test".into());
    };
    match tok {
        Token::Ident(id) if id.eq_ignore_ascii_case("not") => {
            let after = skip_style_ws(toks, i + 1);
            let (inner, next) = parse_style_primary(toks, after, depth + 1)?;
            Ok((StyleQuery::Not(Box::new(inner)), next))
        }
        Token::LParen => {
            let (end, closed) = crate::parser::skip_block(toks, i);
            if !closed || end < i + 2 {
                return Err("unclosed `(` in a `style()` test".into());
            }
            let inner = trim_whitespace(&toks[i + 1..end - 1]);
            let first = skip_style_ws(inner, 0);
            let nested = match inner.get(first) {
                Some(Token::LParen) => true,
                Some(Token::Ident(s)) => s.eq_ignore_ascii_case("not"),
                _ => false,
            };
            let q = if nested {
                parse_style_expr(inner, depth + 1)?
            } else {
                parse_style_feature(inner)?
            };
            Ok((q, end))
        }
        _ => {
            let rest = trim_whitespace(&toks[i..]);
            let q = parse_style_feature(rest)?;
            Ok((q, toks.len()))
        }
    }
}

/// Parse one or two ordered comparisons around a custom property. Store
/// each with the computed property on the left, even for reversed syntax.
fn style_range(t: &[Token]) -> Option<StyleQuery> {
    let mut tokens = t
        .iter()
        .filter(|x| !matches!(x, Token::Whitespace))
        .peekable();
    let mut operands = vec![tokens.next()?];
    let mut ops = Vec::new();
    while let Some(tok) = tokens.next() {
        let Token::Delim(op @ ('<' | '>' | '=')) = tok else {
            return None;
        };
        if ops.len() == 2
            || ops
                .first()
                .is_some_and(|(first, _)| first != op || *op == '=')
        {
            return None;
        }
        let equal = *op == '=' || tokens.next_if(|x| matches!(x, Token::Delim('='))).is_some();
        ops.push((*op, equal));
        operands.push(tokens.next()?);
    }
    let at = operands
        .iter()
        .position(|t| matches!(t,Token::Ident(name) if is_custom_property_name(name)))?;
    if ops.is_empty() || (ops.len() == 2 && at != 1) {
        return None;
    }
    let Token::Ident(name) = operands[at] else {
        return None;
    };
    let mut checks = Vec::new();
    for (i, (op, inclusive)) in ops.into_iter().enumerate() {
        let (op, other) = if i == at {
            (op, operands[i + 1])
        } else {
            (
                match op {
                    '<' => '>',
                    '>' => '<',
                    _ => '=',
                },
                operands[i],
            )
        };
        let (unit, n) = crate::calc::scalar(other)?;
        checks.push((op, inclusive, unit, n));
    }
    Some(StyleQuery::Range {
        name: Arc::from(name.as_str()),
        checks,
    })
}

fn parse_style_feature(toks: &[Token]) -> Result<StyleQuery, String> {
    let t = trim_whitespace(toks);
    if t.is_empty() {
        return Err("empty style test".into());
    }
    let mut colon = None;
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            Token::Colon => {
                colon = Some(i);
                break;
            }
            tok if crate::parser::opens_block(tok) => {
                let (end, _) = crate::parser::skip_block(t, i);
                i = end.max(i + 1);
            }
            _ => i += 1,
        }
    }
    if colon.is_none()
        && let Some(range) = style_range(t)
    {
        return Ok(range);
    }
    let (name_toks, value) = match colon {
        Some(c) => (
            trim_whitespace(&t[..c]),
            Some(Arc::<[Token]>::from(trim_whitespace(&t[c + 1..]))),
        ),
        None => (t, None),
    };
    let [Token::Ident(name)] = name_toks else {
        return Err("a `style()` test needs a custom property name".into());
    };
    if !is_custom_property_name(name) {
        return Err("a `style()` test needs a custom property name".into());
    }
    Ok(StyleQuery::Feature {
        name: Arc::from(name.as_str()),
        value,
    })
}

/// Ends the innermost `var()` fallback frame at token `end` and resumes its parent's literal
/// run at `resume`.
fn close_var_frame(frames: &mut Vec<Frame>, end: usize, resume: usize) -> Result<(), String> {
    let (Some(mut f), true) = (frames.pop(), !frames.is_empty()) else {
        return Err("internal: unbalanced var() frames".into());
    };
    f.flush(end);
    let (Some(open), Some(parent)) = (f.open, frames.last_mut()) else {
        return Err("internal: unbalanced var() frames".into());
    };
    parent.pieces.push(match open {
        Open::Var(name) => Piece::Var {
            name,
            fallback: Some(f.pieces),
        },
        Open::Env { name, indices } => Piece::Env {
            name,
            indices,
            fallback: Some(f.pieces),
        },
        Open::Attr {
            name,
            namespace,
            ty,
        } => Piece::Attr {
            name,
            namespace,
            ty,
            fallback: Some(f.pieces),
        },
    });
    parent.lit_start = resume;
    Ok(())
}

/// Substitution work counters for one style computation: the budgets (see the module
/// documentation) and statistics used as time and memory proxies by tests.
#[derive(Debug)]
pub(crate) struct Budget {
    document: u64,
    element: u64,
    /// The document allowance refused a charge.
    document_spent: bool,
    /// Total units charged.
    pub(crate) used: u64,
    /// Charges refused by either allowance.
    pub(crate) refusals: u64,
    /// Tokens copied by substitution.
    pub(crate) tokens_copied: u64,
    /// Entries added to custom property maps.
    pub(crate) map_inserts: u64,
    /// Trie nodes created or copied for custom property maps.
    pub(crate) map_nodes: u64,
    /// The last map in which every property that does not inherit was unset or initial
    /// ([`reset_non_inherited`]). Most elements share their parent's.
    settled: Option<VarMap>,
}

impl Budget {
    pub(crate) fn for_document(node_count: usize) -> Budget {
        Budget {
            document: DOCUMENT_BUDGET_BASE
                .saturating_add(DOCUMENT_BUDGET_PER_NODE.saturating_mul(node_count as u64)),
            element: ELEMENT_BUDGET,
            document_spent: false,
            used: 0,
            refusals: 0,
            tokens_copied: 0,
            map_inserts: 0,
            map_nodes: 0,
            settled: None,
        }
    }

    /// Resets the per-element allowance.
    /// Whether the document allowance ever refused a charge.
    pub(crate) fn document_exhausted(&self) -> bool {
        self.document_spent
    }

    /// Units the document allowance can still pay.
    pub(crate) fn document_left(&self) -> u64 {
        self.document
    }

    pub(crate) fn start_element(&mut self) {
        self.element = ELEMENT_BUDGET;
    }

    /// Charges `n` units if both allowances can pay for them; nothing is charged otherwise.
    fn charge(&mut self, n: u64) -> bool {
        if n > self.document {
            self.document_spent = true;
        }
        if n > self.element || n > self.document {
            self.refusals += 1;
            return false;
        }
        self.element -= n;
        self.document -= n;
        self.used += n;
        true
    }

    /// Charges the document allowance for an element whose style is taken from an earlier
    /// element that computed it with `n` units and no refused charge (style sharing, see
    /// `cascade.rs`): the element's own computation would repeat the same charges from a fresh
    /// element allowance, so it would succeed exactly when the document can pay `n`. Nothing is
    /// charged and `false` is returned when it cannot.
    pub(crate) fn replay(&mut self, n: u64) -> bool {
        if n > self.document {
            return false;
        }
        self.document -= n;
        self.used += n;
        true
    }
}

/// Where `var()`, `env()` and `attr()` look names up during one substitution.
trait Lookup {
    /// The computed value of `name`, whether an `attr()` tainted it, and its reference-chain
    /// depth; or `None` when it is the guaranteed-invalid value.
    fn lookup(&self, name: &str) -> Option<(Arc<[Token]>, bool, u32)>;
    /// The initial value of `name`: a registered property's initial value, or `None` (the
    /// guaranteed-invalid value) for an unregistered property.
    fn initial(&self, name: &str) -> Option<Arc<[Token]>>;
    /// The px value of the environment variable `name` (`None`: undefined).
    fn env(&self, name: &str, indices: bool) -> Option<f32>;
    /// The value of the attribute `name` in namespace `ns` on the element being styled (`None`:
    /// missing, an undeclared prefix, or no element).
    fn attr(&self, name: &str, ns: Option<&NsConstraint>) -> Option<&str>;
    /// The element's 1-based index among its element siblings.
    fn sibling_index(&self) -> Option<u32>;
    /// The number of the element's element siblings (including itself).
    fn sibling_count(&self) -> Option<u32>;
    /// Whether the `media()` test `q` matches the view and environment of this style pass.
    fn media_matches(&self, q: &MediaQueryList) -> bool;
}

/// The result of substituting one value: the tokens and, for each token, whether an `attr()`
/// contributed it (the URL-security taint of CSS Values 5 §8.7.2).
#[derive(Debug, Default)]
pub(crate) struct Substituted {
    pub(crate) tokens: Vec<Token>,
    /// Parallel to `tokens`: true for tokens produced by an `attr()` or substituted from a
    /// tainted custom property.
    pub(crate) tainted: Vec<bool>,
    /// Whether any token is tainted.
    pub(crate) any_taint: bool,
}

impl Substituted {
    /// True when a tainted token is used as or in a `<url>`: the declaration is then invalid at
    /// computed-value time.
    pub(crate) fn has_tainted_url(&self) -> bool {
        self.any_taint && crate::attr::has_tainted_url(&self.tokens, &self.tainted)
    }
}

/// Appends `toks` to `out` within the token cap and the budget, marking every token with
/// `taint`.
fn push(out: &mut Substituted, toks: &[Token], taint: bool, budget: &mut Budget) -> bool {
    if out.tokens.len().saturating_add(toks.len()) > MAX_SUBSTITUTED_TOKENS
        || !budget.charge(toks.len() as u64)
    {
        return false;
    }
    budget.tokens_copied += toks.len() as u64;
    out.tainted.resize(out.tokens.len() + toks.len(), taint);
    out.tokens.extend_from_slice(toks);
    out.any_taint |= taint;
    true
}

/// Substitutes `pieces` of `t` into `out`. Returns false when the result is invalid at
/// computed-value time (a guaranteed-invalid reference without fallback, a cap or the budget).
/// `depth` receives the largest reference-chain depth of the values used. Recursion only
/// follows fallbacks and selected `if()` branches, at most [`MAX_VAR_NESTING`] deep.
fn expand(
    t: &VarTemplate,
    pieces: &[Piece],
    src: &impl Lookup,
    out: &mut Substituted,
    budget: &mut Budget,
    depth: &mut u32,
) -> bool {
    expand_pieces(&t.tokens, pieces, src, out, budget, depth)
}

fn expand_pieces(
    tokens: &[Token],
    pieces: &[Piece],
    src: &impl Lookup,
    out: &mut Substituted,
    budget: &mut Budget,
    depth: &mut u32,
) -> bool {
    for p in pieces {
        match p {
            Piece::Lit { start, end } => {
                let Some(lit) = tokens.get(*start..*end) else {
                    return false;
                };
                if !push(out, lit, false, budget) {
                    return false;
                }
            }
            Piece::Var { name, fallback } => match src.lookup(name) {
                Some((value, tainted, d)) => {
                    *depth = (*depth).max(d);
                    if !push(out, &value, tainted, budget) {
                        return false;
                    }
                }
                None => match fallback {
                    Some(f) => {
                        if !expand_pieces(tokens, f, src, out, budget, depth) {
                            return false;
                        }
                    }
                    None => return false,
                },
            },
            Piece::Env {
                name,
                indices,
                fallback,
            } => match src.env(name, *indices) {
                Some(px) => {
                    if !push(out, &[crate::env::px_token(px)], false, budget) {
                        return false;
                    }
                }
                None => match fallback {
                    Some(f) => {
                        if !expand_pieces(tokens, f, src, out, budget, depth) {
                            return false;
                        }
                    }
                    None => return false,
                },
            },
            Piece::SiblingIndex => match src.sibling_index() {
                Some(v) => {
                    if !push(
                        out,
                        &[Token::Number {
                            value: f64::from(v),
                            is_int: true,
                        }],
                        false,
                        budget,
                    ) {
                        return false;
                    }
                }
                None => return false,
            },
            Piece::SiblingCount => match src.sibling_count() {
                Some(v) => {
                    if !push(
                        out,
                        &[Token::Number {
                            value: f64::from(v),
                            is_int: true,
                        }],
                        false,
                        budget,
                    ) {
                        return false;
                    }
                }
                None => return false,
            },
            Piece::Attr {
                name,
                namespace,
                ty,
                fallback,
            } => {
                let toks = match (src.attr(name, namespace.as_ref()), ty) {
                    // No type and no attribute: an empty string (CSS Values 5 §8.7.1).
                    (None, crate::attr::AttrType::Omitted) if fallback.is_none() => {
                        Some(vec![Token::String(String::new())])
                    }
                    (None, _) => None,
                    (Some(text), ty) => crate::attr::attr_value_tokens(text, ty),
                };
                match toks {
                    Some(v) => {
                        if !push(out, &v, true, budget) {
                            return false;
                        }
                    }
                    None => match fallback {
                        Some(f) => {
                            if !expand_pieces(tokens, f, src, out, budget, depth) {
                                return false;
                            }
                        }
                        None => return false,
                    },
                }
            }
            Piece::If { branches } => {
                let Some(branch) = branches.iter().find(|b| if_cond_holds(&b.cond, src)) else {
                    continue;
                };
                if !expand_pieces(&branch.tokens, &branch.pieces, src, out, budget, depth) {
                    return false;
                }
            }
        }
    }
    true
}

/// Whether an `if()` condition holds for the element being styled.
fn if_cond_holds(cond: &IfCond, src: &impl Lookup) -> bool {
    match cond {
        IfCond::Else => true,
        IfCond::Supports(value) => *value,
        IfCond::Media(q) => src.media_matches(q),
        IfCond::Style(q) => style_query_holds(q, src),
        IfCond::Not(x) => !if_cond_holds(x, src),
        IfCond::And(v) => v.iter().all(|c| if_cond_holds(c, src)),
        IfCond::Or(v) => v.iter().any(|c| if_cond_holds(c, src)),
    }
}

/// Whether the `style()` test `q` holds for the computed custom properties `vars` of a
/// container, with `reg` supplying the initial values of registered properties and `hasher`
/// the map's key hasher.
pub(crate) fn container_style_holds(
    q: &StyleQuery,
    vars: &VarMap,
    reg: &Registry,
    hasher: &RandomState,
) -> bool {
    struct ContainerLookup<'a> {
        vars: &'a VarMap,
        reg: &'a Registry,
        hasher: &'a RandomState,
    }
    impl Lookup for ContainerLookup<'_> {
        fn lookup(&self, name: &str) -> Option<(Arc<[Token]>, bool, u32)> {
            let slot = match self.vars.get(self.hasher.hash_one(name), name) {
                Some(s) => s.clone(),
                None => self.reg.get(name).and_then(|r| r.initial.clone()),
            };
            slot.map(|v| (v.tokens.clone(), v.tainted, 0))
        }
        fn initial(&self, name: &str) -> Option<Arc<[Token]>> {
            self.reg
                .get(name)
                .and_then(|r| r.initial.as_ref())
                .map(|v| v.tokens.clone())
        }
        fn env(&self, _name: &str, _indices: bool) -> Option<f32> {
            None
        }
        fn attr(&self, _name: &str, _ns: Option<&NsConstraint>) -> Option<&str> {
            None
        }
        fn sibling_index(&self) -> Option<u32> {
            None
        }
        fn sibling_count(&self) -> Option<u32> {
            None
        }
        fn media_matches(&self, _q: &MediaQueryList) -> bool {
            false
        }
    }
    style_query_holds(q, &ContainerLookup { vars, reg, hasher })
}

fn style_query_holds(q: &StyleQuery, src: &impl Lookup) -> bool {
    match q {
        StyleQuery::Range { name, checks } => {
            let Some((value, _, _)) = src.lookup(name) else {
                return false;
            };
            let [tok] = trim_whitespace(&value) else {
                return false;
            };
            let Some((unit, n)) = crate::calc::scalar(tok) else {
                return false;
            };
            checks.iter().all(|(op, eq, want, limit)| {
                unit == *want
                    && ((*eq && n == *limit)
                        || (*op == '<' && n < *limit)
                        || (*op == '>' && n > *limit))
            })
        }
        StyleQuery::Feature { name, value } => {
            let Some((tokens, _, _)) = src.lookup(name) else {
                return false;
            };
            match value {
                // A boolean feature is true when the computed value is different from the
                // property's initial value.
                None => !src
                    .initial(name)
                    .is_some_and(|init| tokens_equal_ws(&tokens, &init)),
                Some(want) => tokens_equal_ws(&tokens, want),
            }
        }
        StyleQuery::Not(x) => !style_query_holds(x, src),
        StyleQuery::And(v) => v.iter().all(|c| style_query_holds(c, src)),
        StyleQuery::Or(v) => v.iter().any(|c| style_query_holds(c, src)),
    }
}

/// Compares two token slices ignoring whitespace tokens (custom property values are
/// compared by their token stream; whitespace between tokens does not change the value).
fn tokens_equal_ws(a: &[Token], b: &[Token]) -> bool {
    let mut ai = a.iter().filter(|t| **t != Token::Whitespace);
    let mut bi = b.iter().filter(|t| **t != Token::Whitespace);
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if tokens_equal(x, y) => {}
            _ => return false,
        }
    }
}

/// Whether two tokens are equal as CSS values: numbers are compared by value (so `0px` and
/// `0.0px` are equal), lengths by value and ASCII case-insensitive unit, and every other
/// token exactly.
fn tokens_equal(a: &Token, b: &Token) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (Token::Number { value: x, .. }, Token::Number { value: y, .. }) => x == y,
        (Token::Percentage(x), Token::Percentage(y)) => x == y,
        (
            Token::Dimension {
                value: x, unit: u, ..
            },
            Token::Dimension {
                value: y, unit: v, ..
            },
        ) => x == y && u.eq_ignore_ascii_case(v),
        _ => false,
    }
}

/// A declared value that is its own computed value, or the guaranteed-invalid value when it is
/// longer than [`MAX_SUBSTITUTED_TOKENS`].
fn capped(value: &Arc<VarValue>) -> Slot {
    (value.tokens.len() <= MAX_SUBSTITUTED_TOKENS).then(|| value.clone())
}

/// Per-element resolution state of one declared custom property.
struct Local<'a> {
    name: &'a Arc<str>,
    hash: u64,
    value: &'a CustomValue,
    /// The computed value once resolved.
    slot: Slot,
    depth: u32,
    /// Whether an `attr()` contributed to the value (the URL-security taint).
    tainted: bool,
}

/// The registered properties, what typed values resolve against, the environment variables of
/// the view and the element `attr()` reads attributes from.
pub(crate) struct RegCtx<'a> {
    pub(crate) reg: &'a Registry,
    /// The element's lengths context; `None` when no registration can be typed here.
    pub(crate) ctx: Option<Ctx>,
    pub(crate) env: Environment,
    /// The document and element of this style computation; `None` when there is no element
    /// (every attribute is then missing).
    pub(crate) attrs: Option<(&'a lode_dom::Document, lode_dom::NodeId)>,
    /// The sibling positions of the current style pass, for `sibling-index()` and
    /// `sibling-count()`.
    pub(crate) siblings: Option<&'a crate::selector::SiblingIndex>,
    /// The view size of this style pass, for `media()` tests in `if()`.
    pub(crate) vp: Viewport,
}

impl RegCtx<'_> {
    /// The value of the attribute `name` in namespace `ns` on the element being styled, or
    /// `None` when it is missing, its prefix was not declared, or there is no element.
    fn attr(&self, name: &str, ns: Option<&NsConstraint>) -> Option<&str> {
        let (doc, el) = self.attrs?;
        let ns = ns?;
        crate::selector::attribute_value(doc, el, name, ns)
    }

    fn sibling_position(&self) -> Option<(u32, u32)> {
        let (doc, el) = self.attrs?;
        self.siblings?.count_and_index(doc, el)
    }

    fn sibling_index(&self) -> Option<u32> {
        self.sibling_position().map(|(i, _)| i)
    }

    fn sibling_count(&self) -> Option<u32> {
        self.sibling_position().map(|(_, n)| n)
    }

    /// The initial value of `name`: its registration's, else guaranteed-invalid.
    fn initial(&self, name: &str) -> Slot {
        self.reg.get(name).and_then(|r| r.initial.clone())
    }

    /// The value `name` inherits from `parent` (the initial value when `parent` has no entry).
    fn inherited(&self, parent: &VarMap, hash: u64, name: &str) -> Slot {
        match parent.get(hash, name) {
            Some(s) => s.clone(),
            None => self.initial(name),
        }
    }

    /// What `unset` gives `name`.
    fn unset(&self, parent: &VarMap, hash: u64, name: &str) -> Slot {
        if self.reg.get(name).is_none_or(|r| r.inherits) {
            self.inherited(parent, hash, name)
        } else {
            self.initial(name)
        }
    }

    /// The computed value of `name` for the substituted value `resolved` (`None`: invalid).
    /// Unregistered names keep `resolved`; a registered one is matched against its syntax and
    /// is `unset` when it does not match.
    fn finish(
        &self,
        parent: &VarMap,
        hash: u64,
        name: &str,
        resolved: Slot,
        budget: &mut Budget,
    ) -> Slot {
        let Some(r) = self.reg.get(name) else {
            return resolved;
        };
        let typed = resolved.and_then(|value| {
            if r.syntax == Syntax::Universal {
                return Some(value);
            }
            if !budget.charge(value.tokens.len() as u64) {
                return None;
            }
            let stripped: Vec<Token> = value
                .tokens
                .iter()
                .filter(|t| **t != Token::Whitespace)
                .cloned()
                .collect();
            compute(&r.syntax, &stripped, self.ctx.as_ref()).map(|c| {
                Arc::new(VarValue {
                    tokens: Arc::from(c),
                    tainted: value.tainted,
                })
            })
        });
        typed.or_else(|| self.unset(parent, hash, name))
    }
}

/// Resets the registered properties that do not inherit to their initial values in `parent`'s
/// map, giving the map children inherit from. Costs one lookup per non-inheriting
/// registration (at most [`crate::MAX_REGISTRATIONS`]) and shares `parent`'s map when nothing
/// needs to change.
pub(crate) fn reset_non_inherited(
    parent: &VarMap,
    rc: &RegCtx<'_>,
    hasher: &RandomState,
    budget: &mut Budget,
) -> VarMap {
    if budget.settled.as_ref().is_some_and(|m| m.ptr_eq(parent)) {
        return parent.clone();
    }
    let mut map = parent.clone();
    let mut settled = true;
    for name in rc.reg.non_inheriting() {
        let hash = hasher.hash_one(&**name);
        let initial = rc.initial(name);
        if matches!(parent.get(hash, name), Some(s) if *s != initial) {
            settled = false;
            if budget.charge(INSERT_COST) {
                budget.map_inserts += 1;
                map.insert(hash, name.clone(), initial, &mut budget.map_nodes);
            }
        }
    }
    if settled {
        budget.settled = Some(map.clone());
    }
    map
}

struct LocalLookup<'a, 'b> {
    locals: &'b [Local<'a>],
    index: &'b HashMap<&'a str, usize>,
    parent: &'b VarMap,
    hasher: &'b RandomState,
    rc: &'b RegCtx<'b>,
}

impl Lookup for LocalLookup<'_, '_> {
    fn env(&self, name: &str, indices: bool) -> Option<f32> {
        self.rc.env.lookup(name, indices)
    }
    fn attr(&self, name: &str, ns: Option<&NsConstraint>) -> Option<&str> {
        self.rc.attr(name, ns)
    }
    fn sibling_index(&self) -> Option<u32> {
        self.rc.sibling_index()
    }
    fn sibling_count(&self) -> Option<u32> {
        self.rc.sibling_count()
    }
    fn media_matches(&self, q: &MediaQueryList) -> bool {
        q.matches_with_env(self.rc.vp, &self.rc.env)
    }
    fn initial(&self, name: &str) -> Option<Arc<[Token]>> {
        self.rc.initial(name).map(|v| v.tokens.clone())
    }
    fn lookup(&self, name: &str) -> Option<(Arc<[Token]>, bool, u32)> {
        if let Some(&j) = self.index.get(name) {
            let l = self.locals.get(j)?;
            return l
                .slot
                .as_ref()
                .map(|v| (v.tokens.clone(), v.tainted, l.depth));
        }
        let slot = match self.parent.get(self.hasher.hash_one(name), name) {
            Some(s) => s.clone(),
            None => self.rc.initial(name),
        };
        slot.map(|v| (v.tokens.clone(), v.tainted, 0))
    }
}

/// Computes an element's custom properties from its own cascaded custom declarations
/// (`declared`, in increasing cascade priority; later entries for the same name win).
/// `parent` is the parent's map and `base` the map the element's own values are layered on
/// (`parent` with the non-inheriting registered properties reset, see [`reset_non_inherited`]).
pub(crate) fn compute_element_vars(
    parent: &VarMap,
    base: &VarMap,
    declared: &[(&Arc<str>, &CustomValue)],
    rc: &RegCtx<'_>,
    hasher: &RandomState,
    budget: &mut Budget,
) -> VarMap {
    budget.start_element();
    // A sheet that sets properties on `*` mostly declares what the element inherits anyway: the
    // very value that is there, which changes nothing and costs no budget below either.
    let kept = |&(name, value): &(&Arc<str>, &CustomValue)| {
        let CustomValue::Tokens(t) = value else {
            return false;
        };
        t.tokens.len() <= MAX_SUBSTITUTED_TOKENS
            && rc.reg.get(name).is_none()
            && matches!(
                base.get(hasher.hash_one(&**name), name),
                Some(Some(old)) if Arc::ptr_eq(old, t)
            )
    };
    if declared.iter().all(kept) {
        return base.clone();
    }
    // The winning declaration per name.
    let mut seen: HashSet<&str> = HashSet::with_capacity(declared.len());
    let mut locals: Vec<Local<'_>> = Vec::with_capacity(declared.len());
    for &(name, value) in declared.iter().rev() {
        if seen.insert(&**name) {
            locals.push(Local {
                name,
                hash: hasher.hash_one(&**name),
                value,
                slot: None,
                depth: 0,
                tainted: false,
            });
        }
    }
    locals.reverse();
    let index: HashMap<&str, usize> = locals
        .iter()
        .enumerate()
        .map(|(i, l)| (&**l.name, i))
        .collect();

    // Values without `var()` resolve directly; templates go through the dependency graph.
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); locals.len()];
    let mut templates: Vec<usize> = Vec::new();
    for (i, l) in locals.iter_mut().enumerate() {
        l.slot = match l.value {
            CustomValue::Inherit => rc.inherited(parent, l.hash, l.name),
            CustomValue::Unset => rc.unset(parent, l.hash, l.name),
            CustomValue::Initial => rc.initial(l.name),
            CustomValue::Tokens(t) => rc.finish(parent, l.hash, l.name, capped(t), budget),
            CustomValue::Template(_) => {
                templates.push(i);
                None
            }
        };
    }
    for &i in &templates {
        if let Some(CustomValue::Template(t)) = locals.get(i).map(|l| l.value)
            && let Some(edges) = adj.get_mut(i)
        {
            for r in &t.refs {
                if let Some(&j) = index.get(&**r)
                    && matches!(
                        locals.get(j).map(|l| l.value),
                        Some(CustomValue::Template(_))
                    )
                {
                    edges.push(j);
                }
            }
        }
    }

    for scc in strongly_connected_components(&adj, &templates) {
        let cyclic = match scc.as_slice() {
            [v] => adj.get(*v).is_some_and(|e| e.contains(v)),
            _ => true,
        };
        if cyclic {
            // Every property in a cycle is guaranteed-invalid (already `None`); a registered
            // one is invalid at computed-value time and so `unset`.
            for &v in &scc {
                if let Some(l) = locals.get_mut(v) {
                    l.slot = rc.finish(parent, l.hash, l.name, None, budget);
                }
            }
            continue;
        }
        let Some(&v) = scc.first() else { continue };
        let Some(CustomValue::Template(t)) = locals.get(v).map(|l| l.value) else {
            continue;
        };
        let mut out = Substituted::default();
        let mut depth = 0u32;
        let ok = budget.charge(RESOLVE_COST) && {
            let src = LocalLookup {
                locals: &locals,
                index: &index,
                parent: base,
                hasher,
                rc,
            };
            expand(t, &t.pieces, &src, &mut out, budget, &mut depth)
        };
        let depth = depth.saturating_add(1);
        // A tainted value used as or in a URL is invalid at computed-value time.
        let valid = ok && depth <= MAX_REFERENCE_CHAIN && !out.has_tainted_url();
        let tainted = out.any_taint;
        let tokens: Arc<[Token]> = Arc::from(out.tokens);
        if let Some(l) = locals.get_mut(v) {
            let resolved: Slot = valid.then(|| Arc::new(VarValue { tokens, tainted }));
            l.slot = rc.finish(parent, l.hash, l.name, resolved, budget);
            if valid {
                l.depth = depth;
                l.tainted = tainted;
            }
        }
    }

    let mut map = base.clone();
    for l in locals {
        let unchanged = match (base.get(l.hash, l.name), &l.slot) {
            (None | Some(None), None) => rc.initial(l.name).is_none(),
            (Some(Some(a)), Some(b)) => Arc::ptr_eq(a, b),
            (None, Some(b)) => rc.initial(l.name).is_some_and(|i| Arc::ptr_eq(&i, b)),
            _ => false,
        };
        if unchanged || !budget.charge(INSERT_COST) {
            continue;
        }
        budget.map_inserts += 1;
        map.insert(l.hash, l.name.clone(), l.slot, &mut budget.map_nodes);
    }
    map
}

/// Strongly connected components of the graph `adj` reachable from `roots`, each emitted after
/// every component it has edges to (reverse topological order). Iterative Tarjan.
fn strongly_connected_components(adj: &[Vec<usize>], roots: &[usize]) -> Vec<Vec<usize>> {
    let n = adj.len();
    let mut index: Vec<Option<usize>> = vec![None; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut sccs: Vec<Vec<usize>> = Vec::new();
    let mut counter = 0usize;
    let mut calls: Vec<(usize, usize)> = Vec::new();
    for &root in roots {
        if root >= n || index[root].is_some() {
            continue;
        }
        index[root] = Some(counter);
        low[root] = counter;
        counter += 1;
        stack.push(root);
        on_stack[root] = true;
        calls.push((root, 0));
        while let Some(&mut (v, ref mut next)) = calls.last_mut() {
            if let Some(&w) = adj[v].get(*next) {
                *next += 1;
                if w >= n {
                    continue;
                }
                match index[w] {
                    None => {
                        index[w] = Some(counter);
                        low[w] = counter;
                        counter += 1;
                        stack.push(w);
                        on_stack[w] = true;
                        calls.push((w, 0));
                    }
                    Some(iw) if on_stack[w] => low[v] = low[v].min(iw),
                    Some(_) => {}
                }
                continue;
            }
            calls.pop();
            if let Some(&(u, _)) = calls.last() {
                low[u] = low[u].min(low[v]);
            }
            if Some(low[v]) == index[v] {
                let mut scc = Vec::new();
                while let Some(w) = stack.pop() {
                    on_stack[w] = false;
                    scc.push(w);
                    if w == v {
                        break;
                    }
                }
                sccs.push(scc);
            }
        }
    }
    sccs
}

struct MapLookup<'a> {
    vars: &'a VarMap,
    hasher: &'a RandomState,
    rc: &'a RegCtx<'a>,
}

impl Lookup for MapLookup<'_> {
    fn env(&self, name: &str, indices: bool) -> Option<f32> {
        self.rc.env.lookup(name, indices)
    }
    fn attr(&self, name: &str, ns: Option<&NsConstraint>) -> Option<&str> {
        self.rc.attr(name, ns)
    }
    fn sibling_index(&self) -> Option<u32> {
        self.rc.sibling_index()
    }
    fn sibling_count(&self) -> Option<u32> {
        self.rc.sibling_count()
    }
    fn media_matches(&self, q: &MediaQueryList) -> bool {
        q.matches_with_env(self.rc.vp, &self.rc.env)
    }
    fn initial(&self, name: &str) -> Option<Arc<[Token]>> {
        self.rc.initial(name).map(|v| v.tokens.clone())
    }
    fn lookup(&self, name: &str) -> Option<(Arc<[Token]>, bool, u32)> {
        let slot = match self.vars.get(self.hasher.hash_one(name), name) {
            Some(s) => s.clone(),
            None => self.rc.initial(name),
        };
        slot.map(|v| (v.tokens.clone(), v.tainted, 0))
    }
}

/// Substituted and parsed longhands of pending values already resolved on one element, so a
/// shorthand is substituted once for all its longhands.
pub(crate) type PendingCache = Vec<(Arc<PendingValue>, Option<Vec<(Prop, DeclValue)>>)>;

/// The cascaded value of `prop` declared as `pending`, given the element's computed custom
/// properties `vars`. Invalid at computed-value time gives `unset`.
pub(crate) fn resolve_pending(
    prop: Prop,
    pending: &Arc<PendingValue>,
    vars: &VarMap,
    rc: &RegCtx<'_>,
    hasher: &RandomState,
    budget: &mut Budget,
    cache: &mut PendingCache,
) -> DeclValue {
    let pos = match cache.iter().position(|(p, _)| Arc::ptr_eq(p, pending)) {
        Some(pos) => pos,
        None => {
            let parsed = substitute_and_parse(pending, vars, rc, hasher, budget);
            cache.push((pending.clone(), parsed));
            cache.len() - 1
        }
    };
    cache
        .get(pos)
        .and_then(|(_, parsed)| parsed.as_ref())
        .and_then(|longhands| longhands.iter().find(|(p, _)| *p == prop))
        .map_or(DeclValue::Unset, |(_, v)| v.clone())
}

fn substitute_and_parse(
    pending: &PendingValue,
    vars: &VarMap,
    rc: &RegCtx<'_>,
    hasher: &RandomState,
    budget: &mut Budget,
) -> Option<Vec<(Prop, DeclValue)>> {
    if !budget.charge(RESOLVE_COST) {
        return None;
    }
    let t = &pending.template;
    let mut out = Substituted::default();
    let mut depth = 0;
    if !expand(
        t,
        &t.pieces,
        &MapLookup { vars, hasher, rc },
        &mut out,
        budget,
        &mut depth,
    ) {
        return None;
    }
    // A tainted value used as or in a URL is invalid at computed-value time.
    if out.has_tainted_url() {
        return None;
    }
    let mut out = out.tokens;
    out.retain(|t| *t != Token::Whitespace);
    let mut longhands = Vec::new();
    let selected = if let Some(end) = pending.pair_end {
        let parts = crate::values::components(&out)?;
        match parts.as_slice() {
            [only] => *only,
            [a, b] => {
                // CSS-wide keywords must stand alone. One invalid side invalidates both.
                if [a,b].iter().any(|side|matches!(side, [token] if crate::properties::wide_keyword(token).is_some())){return None;}
                let (selected, other) = if end { (*b, *a) } else { (*a, *b) };
                parse_property(&pending.property, other, &mut longhands).ok()?;
                longhands.clear();
                selected
            }
            _ => return None,
        }
    } else {
        out.as_slice()
    };
    parse_property(&pending.property, selected, &mut longhands).ok()?;
    Some(longhands)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;

    fn template(src: &str) -> VarTemplate {
        match parse_template(&tokenize(src)) {
            Ok(Some(t)) => t,
            other => panic!("{src}: {other:?}"),
        }
    }

    #[test]
    fn template_syntax() {
        let t = template("1px var(--a) var( --b , 2px var(--c,) ) x");
        assert_eq!(
            t.refs,
            vec![Arc::from("--a"), Arc::from("--b"), Arc::from("--c")]
        );
        assert_eq!(t.pieces.len(), 5, "{:?}", t.pieces);
        assert!(matches!(parse_template(&tokenize("1px 2px")), Ok(None)));
        // Unclosed at the end of input: closed implicitly.
        assert!(matches!(
            parse_template(&tokenize("var(--a, (b")),
            Ok(Some(_))
        ));
        assert!(matches!(parse_template(&tokenize("var(--a")), Ok(Some(_))));
        for bad in [
            "var()",
            "var(a)",
            "var(--)",
            "var(--a b)",
            "var(--a) )",
            "var(--a, ])",
            "var(--a) ! x",
            "var(--a, x ! y)",
            "var(--a, x ; y)",
            "var(--a) \"x\ny\"",
            "var(1px)",
        ] {
            assert!(parse_template(&tokenize(bad)).is_err(), "{bad}");
        }
        // `!` and `;` inside a nested block are fine.
        assert!(parse_template(&tokenize("var(--a, [!;])")).is_ok());
    }

    #[test]
    fn var_nesting_cap() {
        let ok = "var(--a, ".repeat(MAX_VAR_NESTING) + &")".repeat(MAX_VAR_NESTING);
        assert!(parse_template(&tokenize(&ok)).is_ok());
        let deep = "var(--a, ".repeat(MAX_VAR_NESTING + 1) + &")".repeat(MAX_VAR_NESTING + 1);
        assert!(parse_template(&tokenize(&deep)).is_err());
        // Plain nesting is not limited (and the walk is iterative).
        let blocks = "var(--a) ".to_string() + &"(".repeat(200_000);
        assert!(parse_template(&tokenize(&blocks)).is_ok());
    }

    #[test]
    fn custom_values() {
        assert_eq!(
            parse_custom_value(&tokenize(" INHERIT ")),
            Ok(CustomValue::Inherit)
        );
        assert_eq!(
            parse_custom_value(&tokenize("revert")),
            Ok(CustomValue::Unset)
        );
        assert!(matches!(
            parse_custom_value(&tokenize("")),
            Ok(CustomValue::Tokens(v)) if v.tokens.is_empty()
        ));
        assert!(matches!(
            parse_custom_value(&tokenize(" a  b ")),
            Ok(CustomValue::Tokens(t)) if t.tokens.len() == 3
        ));
        assert!(parse_custom_value(&tokenize("a ) b")).is_err());
    }

    #[test]
    fn tarjan_orders_and_finds_cycles() {
        // 0 -> 1 -> 2 -> 1, 3 -> 3, 4 -> 0
        let adj = vec![vec![1], vec![2], vec![1], vec![3], vec![0]];
        let sccs = strongly_connected_components(&adj, &[4, 3, 0, 1, 2]);
        let mut sorted: Vec<Vec<usize>> = sccs
            .iter()
            .map(|s| {
                let mut s = s.clone();
                s.sort_unstable();
                s
            })
            .collect();
        assert_eq!(sorted.len(), 4);
        let pos = |x: &[usize]| sorted.iter().position(|s| s == x).unwrap();
        assert!(pos(&[1, 2]) < pos(&[0]));
        assert!(pos(&[0]) < pos(&[4]));
        sorted.sort();
        assert_eq!(sorted, vec![vec![0], vec![1, 2], vec![3], vec![4]]);
        // A long chain does not recurse.
        let n = 200_000;
        let adj: Vec<Vec<usize>> = (0..n).map(|i| vec![(i + 1) % n]).collect();
        let sccs = strongly_connected_components(&adj, &[0]);
        assert_eq!(sccs.len(), 1);
        assert_eq!(sccs[0].len(), n);
    }
}
