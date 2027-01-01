//! Selectors: parsing and right-to-left matching.
//!
//! Supported: type, `*`, `#id`, `.class`, `[attr]`, `[attr=v]`, `[attr~=v]`, `[attr|=v]`,
//! `[attr^=v]`, `[attr$=v]`, `[attr*=v]` (each with an optional `i`/`s` flag), `:root`,
//! compounds, descendant (` `), child (`>`), next-sibling (`+`) and subsequent-sibling (`~`)
//! combinators, selector lists, and these pseudo-classes:
//!
//! - `:lang()` with a list of language ranges (Selectors 4 §3.3): see below.
//! - `:dir()` (HTML §4.16.3) from the `dir` attributes and, for `auto`, the text.
//! - structural: `:empty`, `:first-child`, `:last-child`, `:only-child`, `:first-of-type`,
//!   `:last-of-type`, `:only-of-type`, `:nth-child()`, `:nth-last-child()`,
//!   `:nth-of-type()`, `:nth-last-of-type()` with the CSS Syntax `an+b` microsyntax
//!   (`odd`, `even`, `-n+3`, `+5`, `2n - 1`, ...). `:nth-child()` and `:nth-last-child()`
//!   also take `of S`, where S is a comma-separated list of *complex* selectors, matched
//!   exactly like the arguments of `:not()` (descendant, `>`, `+`, `~`, nested up to
//!   [`MAX_NESTING`]); the list is unforgiving (one invalid selector invalidates the whole
//!   selector) and `of S` on the `-of-type` forms is invalid. The element must match S itself,
//!   and its position counts only the siblings matching S. Specificity is the pseudo-class
//!   `(0,1,0)` plus the most specific selector of S. S counts against [`MAX_NESTING`] and
//!   [`MAX_SELECTOR_NODES`] like `:is()`.
//!   Coefficients are saturated to `i64` and evaluated in `i128`, so no
//!   input overflows. A positive integer after whitespace needs an explicit `+` sign
//!   (`2n + 3` or `2n+3`, not `2n 3`); the tokenizer does not keep the sign of a number, so
//!   `2n +3` (sign attached, whitespace before it) is rejected as well.
//! - logical: `:not()`, `:is()`, `:where()` with a list of *complex* selectors (descendant,
//!   `>`, `+` and `~` combinators allowed inside, and nested logical pseudo-classes).
//!   `:is()` and `:where()` take a forgiving list (Selectors 4): an argument that does not
//!   parse (unsupported pseudo-class, empty argument, stray token) is dropped, and an empty or
//!   fully dropped list matches nothing. `:not()` is unforgiving: one invalid argument, or an
//!   empty list, makes the whole selector invalid. Resource limits and pseudo-elements are
//!   never forgiven: a pseudo-element, a nesting deeper than [`MAX_NESTING`] or more than
//!   [`MAX_SELECTOR_NODES`] compounds invalidate the whole selector, also inside `:is()`.
//!   Specificity per Selectors 4: `:where` is zero, `:is` and `:not` take their most specific
//!   argument (a complex argument counts as the sum of its compounds).
//!
//! `:lang(<ident>|<string>#)` (Selectors 4 §3.3) matches when one of its language ranges
//! matches the element's content language with the extended filtering algorithm of RFC 4647
//! §3.3.2: subtags are compared ASCII case-insensitively, a `*` subtag matches any one tag
//! subtag, a tag subtag the range does not name is skipped unless it is a singleton (one
//! letter or digit, which fails the match), and the range's trailing subtags match anything.
//! So `:lang(en-US)` and `:lang(en)` match the descendants of `<html lang=en-US>`,
//! `:lang("fr")` matches `lang="fr-CH"` and `lang="fr-Latn-FR"`, and
//! `:lang("*-CH")` matches `lang="fr-Latn-CH"`. The list is unforgiving, and a
//! pseudo-class counts `(0,1,0)` whatever the ranges are. The language comes from the
//! nearest `lang` (or `xml:lang`) attribute at or above the element (HTML §3.2.6.2); an
//! empty value makes it explicitly unknown, and with no attribute anywhere nothing
//! matches. The ancestor path resolves the language once per element when the element info
//! is built, so matching costs `O(1)`; a light element (a sibling visited by `+`/`~`, or a
//! `:has()` candidate) looks it up instead, spending one unit of the [`MatchBudget`] per
//! ancestor visited. Each range counts as a selector node against [`MAX_SELECTOR_NODES`].
//! Deviation: the ranges are not validated against the RFC 4647 language range syntax
//! (Selectors 4 only requires CSS identifiers and strings), so an empty subtag (`-fr` or
//! `fr-`) makes the range match nothing rather than the selector invalid.
//!
//! `:heading` and `:heading(<integer>#)` (Selectors 5 §8): `:heading` matches an element that
//! has a heading level as HTML defines it; `:heading(1, 3)` matches when that level is one of
//! the listed integers. Only HTML elements in the HTML (XHTML) namespace with local name
//! `h1`–`h6` are headings (a prefixed inert XML element in the XHTML namespace, as
//! `createElementNS(w3.org/1999/xhtml, "h:h1")` makes, is one; an `h1` in the SVG or MathML
//! namespace is not, and `aria-level` and `role=heading` are not read). The level is the tag
//! digit plus the computed heading offset (HTML §4.3.11.1): the `headingoffset` attributes of
//! the element and its HTML ancestors up to and including the first with `headingreset`,
//! crossing a shadow root to its host, clamped to 9. `headingoffset` is parsed with HTML's
//! rules for parsing non-negative integers (a negative or invalid value adds 0); the attribute
//! on a non-HTML element is ignored. The list is unforgiving and every level is an integer
//! number token (`1.0`, `calc()` and `an+b` forms are invalid); specificity is `(0,1,0)`.
//! Computed offsets are cached per node in the [`SiblingIndex`] (built for one style
//! computation or query), so matching costs `O(1)` amortized and `O(n)` overall; a change to
//! `headingoffset`, `headingreset` or `xmlns` on an ancestor invalidates the element's
//! subjects incrementally.
//!
//! A complex argument is matched against the element on its own, independently of the
//! selector around it: its rightmost compound must match the element and its combinators then
//! reach out to ancestors and siblings of that element, whatever the outer selector says
//! (`.x :is(.a .b)` needs a `.a` ancestor and an `.x` ancestor of the `.b`, in any order, the
//! same element or not). The walk follows the DOM parent chain, not the cascade's path, because
//! the argument may be tested on an ancestor or a sibling of the subject. Compound-only
//! arguments need no walk. The Bloom-filter hashes ([`Selector::ancestor_hashes`]) only come
//! from the top-level compounds, never from an argument, so an argument cannot make the filter
//! reject a selector wrongly; the filter simply does not help with arguments.
//!
//! Attribute selectors: values are identifiers or strings. `[a|=v]` matches `v` or `v-...`;
//! `[a^=v]`, `[a$=v]`, `[a*=v]` never match an empty `v`; `~=` never matches an empty `v` or
//! one containing whitespace. The `i` flag compares values ASCII case-insensitively, `s` (and
//! no flag) case-sensitively; other flags are invalid. Attribute names take the namespace
//! forms `[ns|a]`, `[*|a]` and `[|a]` (Selectors 4 §6.4): `ns` is a declared `@namespace`
//! prefix (an unknown prefix makes the selector invalid), `*` is any namespace and `|` is no
//! namespace. The default namespace never applies to attributes, so `[a]` and `[|a]` both
//! match only attributes in no namespace. An attribute's namespace is the URI script gave it
//! (`setAttributeNS`); otherwise an unprefixed attribute (except `xmlns` on a non-HTML element,
//! which is the XMLNS namespace) is in no namespace, `xlink` on HTML, SVG and MathML elements
//! is the XLink namespace, and another prefix resolves from `xmlns` declarations on the
//! element and its ancestors (spending the ancestor budget; `xml` and `xmlns` are fixed).
//! Attribute NAMES (local names) are lower-cased in the selector and compared ASCII
//! case-insensitively against the element's attributes for every element (HTML or not; the
//! engine has no separate XML mode), so the HTML rule that only HTML elements get
//! case-insensitive names is not distinguished.
//!
//! Pseudo-elements: `::before` and `::after` (and the legacy single-colon `:before` /
//! `:after`), `::first-letter` and `::first-line` (also the single-colon `:first-letter` /
//! `:first-line`) and `::marker` (double
//! colon only), only at the very end of a complex selector (so not inside `:not()`, `:is()` or
//! `:where()`, not followed by a pseudo-class or a combinator). The selector then matches the
//! generated box of the element its other parts select; see [`Selector::pseudo_element`].
//! Specificity: the pseudo-element counts like a type selector `(0,0,1)`.
//!
//! `:scope` (Selectors 4 §3.3) matches the scoping root of the `@scope` rule the style rule sits
//! in (see the `scope` module), and the document element outside `@scope`. It counts as a
//! pseudo-class `(0,1,0)`; the implicit `:scope` of a relative selector inside `@scope` counts
//! nothing.
//!
//! Form control states, read from the attributes of the document (see `lode_dom::forms`, which
//! documents the scan caps): `:checked`, `:disabled`, `:enabled`, `:placeholder-shown`,
//! `:default`, `:indeterminate` (radio groups without a checked member, `progress` without
//! `value`; a checkbox's script-only `indeterminate` is never set), `:read-only`, `:read-write`,
//! `:required` and `:optional`. Each is a pseudo-class `(0,1,0)`. Validation uses the DOM form state, including user interaction.
//!
//! Namespaces (CSS Namespaces 3): `@namespace` declarations at the top of a sheet resolve
//! `ns|E`, `*|E`, `|E`, `ns|*`, `*|*` and `|*` for type and universal selectors, and
//! `ns|a`, `*|a` and `|a` for attribute selectors, at parse time; an unknown prefix makes
//! the selector invalid. The default namespace applies to unprefixed type/universal
//! selectors and implied universal selectors, not to the subject compound of a selector
//! inside `:not()`, `:is()` or `:where()`, and never to attributes. Inert XML elements
//! resolve their namespace URI from `xmlns` declarations on themselves and their ancestors
//! (spending the ancestor budget) and match local names case-sensitively.
//!
//! Everything else (other pseudo-classes, other pseudo-elements, other attribute operators,
//! unknown attribute flags, malformed attribute names) makes the selector invalid, and an
//! invalid selector drops the whole rule (the parser records a diagnostic).
//!
//! Matching runs against an [`ElementInfo`] path (the element and its element ancestors,
//! root first) that the cascade maintains during its pre-order walk, together with a
//! counting Bloom filter of the ancestors' tags, ids, classes and attribute names. Each
//! selector carries the hashes of features its ancestor compounds require
//! ([`Selector::ancestor_hashes`]); if one is definitely absent from the filter the selector
//! is rejected without walking the ancestors. Only compounds reached through a descendant
//! or child combinator are ancestors of the subject; compounds left of `+`/`~` are not.
//!
//! Cost: one full match of a selector with `p` compounds on an element at depth `d` is
//! `O(p * d)` compound tests in the common case (descendant backtracking stops early through
//! [`Outcome::FailAll`]) and `O(p^2 * d)` in the worst case with child combinators. That is
//! per candidate selector and per element, so the Bloom filter alone does not bound the work
//! for adversarial input whose ancestor features all exist. The hard bound is
//! [`MatchBudget`]: compound tests on ancestors are counted across a whole style
//! computation, and once the budget is spent every selector that still needs an ancestor walk
//! fails to match (subject-only selectors are unaffected).
//!
//! Sibling combinators: every sibling step (visiting one previous element sibling) spends one
//! unit of the same budget, and additionally one *match call* (one selector against one
//! element) may take at most [`MAX_SIBLING_STEPS`] sibling steps in total over all `+`/`~`
//! combinators and all backtracking. When that is spent the match fails. The cost of a match is
//! therefore `O(MAX_SIBLING_STEPS + budgeted ancestor steps)` regardless of the length of the
//! sibling list; the consequence is that `a ~ b` does not match when the nearest `a` is more
//! than [`MAX_SIBLING_STEPS`] element siblings before `b`. A sibling step visits only
//! previous element siblings (text and comment nodes are skipped by the DOM walk).
//!
//! `:nth-child(An+B of S)` cannot use the precomputed positions: it walks the element's
//! siblings (previous ones, or following ones for `:nth-last-child`), testing each against S
//! (a complex S also walks ancestors/siblings of each tested sibling, which spends the complex
//! argument budget below, so S with combinators cannot go quadratic or exponential either).
//! Each sibling visited is a sibling step in the same per-match budget as `+`/`~` (and the
//! global [`MatchBudget`]), shared across all `of S` pseudo-classes, nested ones and the
//! combinators of that match call. When the budget runs out the whole match call fails, even
//! under `:not()` (so `:not(:nth-child(1 of .x))` cannot start matching on exhaustion).
//! Consequence: an element more than [`MAX_SIBLING_STEPS`] element siblings away from the
//! end it counts from does not match `of S` selectors.
//!
//! Structural pseudo-classes read precomputed positions ([`SiblingIndex`], built once per
//! style computation in `O(n log n)` worst case), so they cost `O(1)` per test.
//!
//! Complex arguments of logical pseudo-classes: each ancestor step of such a walk spends one
//! unit of the global [`MatchBudget`] (like any ancestor test) and one of
//! [`MAX_COMPLEX_ARG_STEPS`] per match call, sibling steps spend the usual sibling budget, and
//! entering an argument with combinators costs one unit. Running out of any of them fails the
//! whole match, also under `:not()`. Nesting multiplies the walks (`:is(:is(a b) b)` re-walks
//! the ancestors for every ancestor tested), but the per-call cap and the global budget bound
//! the total, so deeply nested arguments on a deep DOM cannot go exponential. Without
//! combinators in the arguments a logical pseudo-class costs at most [`MAX_SELECTOR_NODES`]
//! compound tests per selector.

//! `:has()` (Selectors 4 §4.2): the relative selector list is matched forward from the anchor
//! element (descendants, children, following siblings), not right to left. Every node visited
//! spends one unit of the per-document `MatchBudget::has_remaining` (see
//! [`MatchBudget::with_has_budget`]) and one of [`MAX_HAS_VISITS`] per match call; running out
//! of either fails the whole match (also under `:not()`), so `:has()` stops matching on a
//! hostile tree instead of going quadratic. Styles are computed once, so there is no
//! invalidation to bound.

use crate::PseudoElement;
use crate::invalidation::{HashMap32, Places, Targets, folded};
use crate::tokenizer::Token;
use lode_dom::{Attribute, Document, ElementData, NameFilter, NodeId, States};
use std::cell::Cell;

/// Selectors with more compounds than this are rejected. This bounds the recursion depth
/// of matching and the size of one selector; it does not bound the matching cost per
/// element (see the module documentation).
pub(crate) const MAX_COMPOUNDS: usize = 128;

/// Maximum nesting of `:not()` / `:is()` / `:where()`; deeper selectors are invalid.
pub(crate) const MAX_NESTING: usize = 8;

/// Maximum number of compound selectors in one complex selector, counting those inside
/// `:not()` / `:is()` / `:where()` arguments. Bounds parsing and matching work per selector.
pub(crate) const MAX_SELECTOR_NODES: usize = 512;

/// Maximum sibling steps one selector may take against one element; see the module docs.
pub(crate) const MAX_SIBLING_STEPS: u32 = 512;

/// Ancestor steps one selector may spend inside complex arguments of `:is()` / `:where()` /
/// `:not()` per match call. Reaching it fails the match; see the module docs.
pub(crate) const MAX_COMPLEX_ARG_STEPS: u32 = 8192;

/// Nodes one match call may visit while testing `:has()` arguments. Reaching it fails the match.
pub(crate) const MAX_HAS_VISITS: u32 = 1 << 18;

/// Longest prefix of an element's language tag, in bytes, that `:lang()` compares; a longer tag
/// is truncated first (see [`truncate_language_tag`]).
pub(crate) const MAX_LANG_TAG_BYTES: usize = 256;

/// Most subtags of an element's language tag that `:lang()` compares; a tag with more is
/// truncated first (see [`truncate_language_tag`]).
pub(crate) const MAX_LANG_SUBTAGS: usize = 32;

/// Default per-document budget of `:has()` node visits for [`MatchBudget::new`]; the cascade
/// uses [`MatchBudget::with_has_budget`] with a size that scales with the document.
pub(crate) const DEFAULT_HAS_BUDGET: u64 = 1 << 22;

/// At most this many ancestor feature hashes are kept per selector for the Bloom filter.
const MAX_ANCESTOR_HASHES: usize = 8;

/// Most `@namespace` declarations (distinct prefixes, plus the default namespace) kept per
/// stylesheet; further new prefixes are dropped with a diagnostic.
pub(crate) const MAX_NAMESPACE_DECLARATIONS: usize = 256;
/// Longest namespace prefix kept, in bytes.
pub(crate) const MAX_NAMESPACE_PREFIX_BYTES: usize = 256;
/// Longest namespace URI kept, in bytes.
pub(crate) const MAX_NAMESPACE_URI_BYTES: usize = 4096;

/// The namespace a compound selector's type or universal selector matches against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum NsConstraint {
    /// Any namespace (no default namespace declared, or `*|`).
    #[default]
    Any,
    /// No namespace (`|E`, `|*`).
    None,
    /// The namespace URI (exact, case-sensitive).
    Uri(std::sync::Arc<str>),
}

/// The `@namespace` declarations of a stylesheet, resolved at parse time. The default
/// namespace applies to unprefixed type and universal selectors (and implied universal
/// selectors outside the subject compound of a logical pseudo-class).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Namespaces {
    /// `Some(uri)` when a default namespace was declared (an empty URI is no namespace).
    default: Option<std::sync::Arc<str>>,
    /// Prefix declarations in declaration order; a later redeclaration wins.
    prefixes: Vec<(String, std::sync::Arc<str>)>,
}

impl Namespaces {
    pub(crate) fn same_as_default(&self, prefix: &str) -> bool {
        self.prefixed(prefix)
            .is_ok_and(|constraint| constraint == self.unprefixed())
    }

    /// Declares `prefix` (`None`: the default namespace) with `uri`. Returns the diagnostic
    /// when the declaration is dropped (too long or over the cap); a redeclaration always
    /// updates the existing entry and is never over the cap.
    pub(crate) fn declare(&mut self, prefix: Option<&str>, uri: &str) -> Result<(), String> {
        if uri.len() > MAX_NAMESPACE_URI_BYTES {
            return Err(format!(
                "@namespace dropped: namespace URI longer than {MAX_NAMESPACE_URI_BYTES} bytes"
            ));
        }
        match prefix {
            None => {
                if self.default.is_none() && self.prefixes.len() >= MAX_NAMESPACE_DECLARATIONS {
                    return Err(format!(
                        "@namespace dropped: more than {MAX_NAMESPACE_DECLARATIONS} in one stylesheet"
                    ));
                }
                self.default = Some(uri.into());
            }
            Some(p) => {
                if p.len() > MAX_NAMESPACE_PREFIX_BYTES {
                    return Err(format!(
                        "@namespace dropped: prefix longer than {MAX_NAMESPACE_PREFIX_BYTES} bytes"
                    ));
                }
                if let Some(entry) = self.prefixes.iter_mut().find(|(n, _)| n == p) {
                    entry.1 = uri.into();
                    return Ok(());
                }
                if self.prefixes.len() + usize::from(self.default.is_some())
                    >= MAX_NAMESPACE_DECLARATIONS
                {
                    return Err(format!(
                        "@namespace dropped: more than {MAX_NAMESPACE_DECLARATIONS} in one stylesheet"
                    ));
                }
                self.prefixes.push((p.to_owned(), uri.into()));
            }
        }
        Ok(())
    }

    /// The constraint for an unprefixed type or universal selector.
    pub(crate) fn unprefixed(&self) -> NsConstraint {
        match &self.default {
            None => NsConstraint::Any,
            Some(u) if u.is_empty() => NsConstraint::None,
            Some(u) => NsConstraint::Uri(u.clone()),
        }
    }

    /// The constraint for the prefix `prefix`: `*` is any namespace, `""` (the `|` form) is
    /// no namespace, and another identifier must have been declared.
    pub(crate) fn prefixed(&self, prefix: &str) -> Result<NsConstraint, String> {
        if prefix == "*" {
            return Ok(NsConstraint::Any);
        }
        if prefix.is_empty() {
            return Ok(NsConstraint::None);
        }
        match self.prefixes.iter().rev().find(|(n, _)| n == prefix) {
            None => Err(format!("unknown namespace prefix `{prefix}`")),
            Some((_, u)) if u.is_empty() => Ok(NsConstraint::None),
            Some((_, u)) => Ok(NsConstraint::Uri(u.clone())),
        }
    }
}

/// The namespace URIs of the DOM namespaces (WHATWG HTML §13.1.2).
const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

/// Total work budget of one namespaced `attr()` lookup: each attribute examined, each ancestor
/// visited and each ancestor attribute scanned while resolving a prefix costs one step; a
/// lookup that runs out finds no attribute. The selector matcher bounds the same walk with its
/// per-document match budget instead.
pub(crate) const MAX_ATTR_NAMESPACE_STEPS: usize = 8192;

/// The namespace URI of the attribute `a` of the element `data` at `node`; `None` when the
/// attribute is in no namespace. An explicit namespace from script (`setAttributeNS`) wins;
/// otherwise `xmlns` on a non-HTML element is the XMLNS namespace, `xlink` on HTML, SVG and
/// MathML elements is the XLink namespace, and any other prefix resolves from `xmlns`
/// declarations on the element and its ancestors. `spend` is called once per ancestor visited
/// and returning false aborts the walk with `Err(())`. An unprefixed attribute is in no
/// namespace: the default namespace never applies to attributes.
fn attribute_namespace_uri_in<'a>(
    doc: &'a Document,
    node: NodeId,
    data: &'a ElementData,
    a: &'a Attribute,
    mut spend: impl FnMut(usize) -> bool,
) -> Result<Option<&'a str>, ()> {
    if let Some(uri) = &a.namespace {
        return Ok(Some(&**uri));
    }
    match a.prefix.as_deref() {
        None if a.name == "xmlns" && data.namespace != lode_dom::Namespace::Html => {
            Ok(Some(XMLNS_NS))
        }
        None => Ok(None),
        Some("xlink") if data.namespace != lode_dom::Namespace::Xml => Ok(Some(XLINK_NS)),
        Some(prefix) => xml_prefix_uri_in(doc, node, prefix, &mut spend),
    }
}

/// The namespace URI bound to `prefix` by the nearest `xmlns:prefix` declaration on `node` or
/// an ancestor; `xml` and `xmlns` are fixed. An empty declaration means no namespace. Calls
/// `spend` once per ancestor visited; false aborts the walk.
fn xml_prefix_uri_in<'a>(
    doc: &'a Document,
    node: NodeId,
    prefix: &str,
    spend: &mut impl FnMut(usize) -> bool,
) -> Result<Option<&'a str>, ()> {
    if prefix == "xml" {
        return Ok(Some(XML_NS));
    }
    if prefix == "xmlns" {
        return Ok(Some(XMLNS_NS));
    }
    let mut cur = Some(node);
    while let Some(id) = cur {
        let Some(data) = doc.element(id) else {
            break;
        };
        if !spend(1 + data.attrs.len()) {
            return Err(());
        }
        for a in &data.attrs {
            if a.prefix.as_deref() == Some("xmlns") && a.name == prefix {
                return Ok((!a.value.is_empty()).then_some(a.value.as_str()));
            }
        }
        cur = doc.node(id).parent();
    }
    Ok(None)
}

/// The value of the attribute `name` in namespace `ns` on the element `node`, using the
/// selector namespace resolution: `None` matches attributes in no namespace, `Uri` matches
/// attributes whose namespace URI equals it (resolving `xmlns` declarations on the element and
/// ancestors within one shared [`MAX_ATTR_NAMESPACE_STEPS`] budget; an exhausted lookup matches
/// nothing), `Any` (`*|`) matches attributes that have a namespace (a prefixed, XLink or script
/// namespace), and `None` matches only attributes in no namespace (a bare `xmlns` on a non-HTML
/// element is in the XMLNS namespace). Local names are compared ASCII case-insensitively.
pub(crate) fn attribute_value<'a>(
    doc: &'a Document,
    node: NodeId,
    name: &str,
    ns: &NsConstraint,
) -> Option<&'a str> {
    let data = doc.element(node)?;
    // One budget for the whole lookup: every attribute examined and every ancestor attribute
    // scanned while resolving a prefix spends from it, so total work is bounded.
    let mut steps = MAX_ATTR_NAMESPACE_STEPS;
    for a in &data.attrs {
        if steps == 0 {
            return None;
        }
        steps -= 1;
        if !a.name.eq_ignore_ascii_case(name) {
            continue;
        }
        let uri = attribute_namespace_uri_in(doc, node, data, a, |cost| {
            if steps < cost {
                steps = 0;
                false
            } else {
                steps -= cost;
                true
            }
        })
        .ok()?;
        let matches = match ns {
            NsConstraint::None => uri.is_none(),
            NsConstraint::Any => uri.is_some(),
            NsConstraint::Uri(want) => uri == Some(want.as_ref()),
        };
        if matches {
            return Some(a.value.as_str());
        }
    }
    None
}

/// HTML §2.3.4.2 "rules for parsing non-negative integers": skip ASCII whitespace, an optional
/// `+`, then one or more ASCII digits; the rest of the string is ignored, and a leading `-` is
/// an error. Values past 9 saturate at 9, since heading levels clamp at 9, and the scan stops
/// once it reaches 9; an attribute of leading zeros is still read once per element (the
/// result is cached in the [`SiblingIndex`]).
fn parse_heading_offset(text: &str) -> Option<u8> {
    let text = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let text = text.strip_prefix('+').unwrap_or(text);
    let mut any = false;
    let mut value: u8 = 0;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        any = true;
        value = value.saturating_mul(10).saturating_add(byte - b'0').min(9);
        if value == 9 {
            break;
        }
    }
    any.then_some(value)
}

/// The next ancestor element in the heading offset walk: the parent, or the host when the
/// parent is a shadow root (HTML §4.3.11.1). A document, template contents or other non-element
/// parent ends the walk.
fn next_heading_ancestor(doc: &Document, node: NodeId) -> Option<NodeId> {
    let p = doc.node(node).parent()?;
    if doc.element(p).is_some() {
        return Some(p);
    }
    if matches!(doc.data(p), lode_dom::NodeData::ShadowRoot(_)) {
        let host = doc.node(p).parent()?;
        return doc.element(host).is_some().then_some(host);
    }
    None
}

/// Whether an inert XML element `data` at `node` is in the XHTML namespace, without a recorded
/// `create_xml_element` namespace: its prefix (none for a default namespace element) is resolved
/// from the nearest matching `xmlns` declaration on itself and its ancestors, within
/// [`MAX_ATTR_NAMESPACE_STEPS`] steps.
fn xml_element_is_html(doc: &Document, node: NodeId, data: &ElementData) -> bool {
    let prefix = data.name.split_once(':').map(|(p, _)| p);
    if matches!(prefix, Some("xml" | "xmlns")) {
        return false;
    }
    let mut steps = MAX_ATTR_NAMESPACE_STEPS;
    let mut cur = Some(node);
    while let Some(id) = cur {
        let Some(d) = doc.element(id) else {
            break;
        };
        let cost = 1 + d.attrs.len();
        if steps < cost {
            return false;
        }
        steps -= cost;
        for a in &d.attrs {
            let found = match (prefix, a.prefix.as_deref()) {
                (Some(p), Some("xmlns")) if a.name == p => true,
                (None, None) if a.name == "xmlns" => true,
                _ => false,
            };
            if found {
                return a.value == XHTML_NS;
            }
        }
        cur = doc.node(id).parent();
    }
    false
}

/// The local name of an element. An inert XML element keeps its qualified name (with its
/// prefix) in `name`; selectors match the local part after the single colon.
pub(crate) fn element_local_name(data: &ElementData) -> &str {
    if data.namespace == lode_dom::Namespace::Xml {
        data.name
            .rsplit_once(':')
            .map_or(data.name.as_str(), |(_, local)| local)
    } else {
        &data.name
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Combinator {
    Descendant,
    Child,
    /// `+`
    NextSibling,
    /// `~`
    SubsequentSibling,
    /// `slot::slotted(x)`: from the slot to what is assigned to it. Only before the last part.
    Slotted,
    /// `host::part(x)`: from a host to an element inside its shadow tree. Only before the last
    /// part.
    Part,
}

impl Combinator {
    pub(crate) fn crosses_trees(self) -> bool {
        matches!(self, Combinator::Slotted | Combinator::Part)
    }
}

/// `an+b` of an `:nth-*()` pseudo-class. `a` and `b` are saturated `i64` values.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Nth {
    pub a: i64,
    pub b: i64,
    pub from_end: bool,
    pub of_type: bool,
}

impl Nth {
    const fn single(from_end: bool, of_type: bool) -> Nth {
        Nth {
            a: 0,
            b: 1,
            from_end,
            of_type,
        }
    }

    /// Whether the 1-based position `pos` is `a*n + b` for some integer `n >= 0`.
    /// Position 0 (an element missing from the [`SiblingIndex`]) never matches.
    pub(crate) fn matches_position(&self, pos: u32) -> bool {
        if pos == 0 {
            return false;
        }
        let diff = i128::from(pos) - i128::from(self.b);
        if self.a == 0 {
            return diff == 0;
        }
        let a = i128::from(self.a);
        diff % a == 0 && diff / a >= 0
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Logical {
    Not,
    Is,
    Where,
}

/// `:hover` and `:active` read the interaction state the page keeps in the document
/// ([`Document::hover`], [`Document::active`]); `:focus`, `:focus-visible` and `:focus-within`
/// read [`Document::focus`]; `:target` and `:target-within` read [`Document::target`]; `:link`
/// and `:any-link` match HTML hyperlinks and SVG anchors with an `href` or XLink reference (no history, so nothing is
/// `:visited`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// No element or non-empty text children (including whitespace).
    Empty,
    Defined,
    /// A `details` or `dialog` that is open (Selectors 4 §12.1). A picker shown for a control
    /// belongs to the shell.
    Open,
    /// `:paused`: a media element, as none plays.
    Paused,
    /// `:muted`: a media element with the attribute.
    Muted,
    /// A pseudo-class of something that does not happen here, such as `:autofill`.
    Never,
    /// A pseudo-element that other browsers know and that has no box here. Its selector is valid
    /// and matches nothing, so the others in its list count.
    Unrendered,
    Modal,
    PopoverOpen,
    Fullscreen,
    Hover,
    Active,
    /// The document's fragment target ([`Document::target`]).
    Target,
    /// The target element and its ancestors ([`Document::target`]).
    TargetWithin,
    Link,
    /// Valid in selector lists. No history is consulted, even while painting.
    Visited,
    /// The focused element ([`Document::focus`]).
    Focus,
    /// The focused element when focus came from the keyboard ([`Document::focus_visible`]).
    FocusVisible,
    /// The focused element and its ancestors.
    FocusWithin,
    /// The form control states, read from the attributes in the document
    /// ([`lode_dom::forms`]): `:checked`, `:disabled`, `:enabled`, `:placeholder-shown`,
    /// `:default`, `:indeterminate`, `:read-only`, `:read-write`, `:required`, `:optional`.
    Form(FormState),
}

impl State {
    /// The [`lode_dom::Mutation::State`] that says that it changed.
    fn changes_with(self) -> States {
        match self {
            State::Hover => States::HOVER,
            State::Active => States::ACTIVE,
            State::Focus | State::FocusVisible | State::FocusWithin => States::FOCUS,
            State::Target | State::TargetWithin => States::TARGET,
            _ => States::OTHER,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FormState {
    Checked,
    Disabled,
    Enabled,
    PlaceholderShown,
    Default,
    Indeterminate,
    ReadOnly,
    ReadWrite,
    Required,
    Validity(bool, bool),
    /// `:in-range` or `:out-of-range`.
    InRange(bool),
    Optional,
}

/// Those that a change of another control, or what a control belongs to, can change.
const SHARED_FORM_STATES: [FormState; 9] = [
    FormState::Checked,
    FormState::Default,
    FormState::Indeterminate,
    FormState::Validity(true, false),
    FormState::Validity(false, false),
    FormState::Validity(true, true),
    FormState::Validity(false, true),
    FormState::InRange(true),
    FormState::InRange(false),
];

impl FormState {
    /// Its bit in [`Features::form`].
    fn bit(self) -> u16 {
        let at = SHARED_FORM_STATES.iter().position(|&s| s == self);
        at.map_or(0, |i| 1 << i)
    }

    fn matches(self, doc: &Document, n: NodeId, data: &ElementData) -> bool {
        use lode_dom::forms as form;
        match self {
            FormState::Checked => form::is_checked(doc, n),
            FormState::Disabled => form::is_disabled(doc, n),
            FormState::Enabled => form::is_enabled(doc, n),
            FormState::PlaceholderShown => form::is_placeholder_shown(doc, n),
            FormState::Default => form::is_default(doc, n),
            FormState::Indeterminate => form::is_indeterminate(doc, n),
            FormState::ReadWrite => form::is_read_write(doc, n),
            // Every HTML element that is not read-write (Selectors 4 / HTML §4.16.3).
            FormState::ReadOnly => {
                data.namespace == lode_dom::Namespace::Html && !form::is_read_write(doc, n)
            }
            FormState::Validity(valid, user) => doc.matches_validity(n, valid, user),
            FormState::InRange(inside) => doc.in_range(n) == Some(inside),
            FormState::Required => form::matches_required(doc, n, true),
            FormState::Optional => form::matches_required(doc, n, false),
        }
    }
}

/// Which of the form states `asked` (see [`Features::form`]) the element `n` matches.
pub(crate) fn form_states(doc: &Document, n: NodeId, asked: u16) -> u16 {
    let Some(data) = doc.element(n) else {
        return 0;
    };
    SHARED_FORM_STATES
        .iter()
        .filter(|s| asked & s.bit() != 0 && s.matches(doc, n, data))
        .fold(0, |bits, s| bits | s.bit())
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Pseudo {
    CustomState(String),
    Nth(Nth),
    /// `:host` (an empty list) and `:host(<compound>)` (one selector): the host of the shadow
    /// tree the sheet belongs to, seen from inside it (CSS Scoping 1 §3.2).
    Host(Vec<Complex>),
    /// `:host-context(<compound>)`: the host, when it or a shadow-including ancestor matches.
    HostContext(Vec<Complex>),
    /// `:nth-child(An+B of S)` / `:nth-last-child(An+B of S)`: `nth.of_type` is false. `of` is
    /// the non-empty list of complex selectors S (not forgiving: one invalid selector makes the
    /// whole pseudo-class invalid).
    NthOf {
        nth: Nth,
        of: Vec<Complex>,
    },
    /// `:only-child` / `:only-of-type`.
    Only {
        of_type: bool,
    },
    /// `:not()`, `:is()`, `:where()` with their complex arguments (for `:is()`/`:where()` only
    /// the valid ones; the list may be empty, which matches nothing).
    Logical(Logical, Vec<Complex>),
    /// `:has()` with its non-empty relative selector list (all arguments valid).
    Has(Vec<Relative>),
    /// `:lang()` with its non-empty list of language ranges (Selectors 4 §3.3): each is
    /// matched against the element's content language with the extended filtering algorithm of
    /// RFC 4647 §3.3.2.
    Lang(Vec<String>),
    /// `:dir(ltr)` / `:dir(rtl)` (HTML §4.16.3): the element's directionality. Another
    /// identifier is valid and matches nothing (`None`).
    Dir(Option<crate::Direction>),
    /// `:heading` (an empty list) and `:heading(<integer>#)` (Selectors 5 §8): an HTML
    /// heading `h1`–`h6` in the HTML namespace whose computed heading level (HTML §4.3.11.1,
    /// from `headingoffset` and `headingreset` on it and its HTML ancestors) is one of the
    /// listed integers. A non-empty list is never empty at parse time. The integers are kept
    /// saturated to `i64`.
    Heading(Vec<i64>),
    /// A state pseudo-class: `:hover`, `:active`, `:target`, `:target-within`, `:link` /
    /// `:any-link`, the focus ones.
    State(State),
    /// The nesting selector `&` (CSS Nesting 1). Only a parse-time marker: it is replaced by
    /// `:is(<parent list>)` (nested rule) or `:root` (top level) before a [`Selector`] leaves
    /// this module, so it never reaches matching.
    Nesting,
}

/// One relative selector of `:has()`: `lead` relates the anchor to the first part (the
/// descendant combinator when none is written); `parts[i].combinator` for `i > 0` relate the
/// parts to each other, left to right. `parts[0].combinator` is unused.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Relative {
    pub lead: Combinator,
    pub parts: Complex,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AttrOp {
    Exists,
    /// `=`
    Equals(String),
    /// `~=`
    Includes(String),
    /// `|=`: exactly the value, or the value followed by `-`.
    DashMatch(String),
    /// `^=` (never matches an empty value)
    Prefix(String),
    /// `$=` (never matches an empty value)
    Suffix(String),
    /// `*=` (never matches an empty value)
    Substring(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AttrSelector {
    pub name: String,
    /// The namespace the attribute matches: `Any` for `*|a`, `None` for `a` and `|a` (the
    /// default namespace never applies to attributes), or the declared prefix's URI.
    pub namespace: NsConstraint,
    pub op: AttrOp,
    /// `i` flag: the value comparison is ASCII case-insensitive (the default and the `s`
    /// flag compare case-sensitively).
    pub case_insensitive: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Compound {
    /// Type name as written; `None` for `*` or no type selector. Matched ASCII
    /// case-insensitively except in inert XML elements, whose names are case-sensitive.
    pub tag: Option<String>,
    /// The namespace the type or universal selector matches.
    pub namespace: NsConstraint,
    /// Whether the compound contains an explicit type or universal selector (`*` counts).
    pub explicit_type: bool,
    pub ids: Vec<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSelector>,
    pub root: bool,
    /// `:scope`: 1 when written, 2 for the implicit one that a rule inside `@scope` gets
    /// (specificity zero, like `:where(:scope)`); 0 for none. Matches the scoping root, or the
    /// document element when matching has no scoping root.
    pub scope: u8,
    /// Structural and logical pseudo-classes, in source order.
    pub pseudos: Vec<Pseudo>,
}

impl AttrSelector {
    /// Whether the value of the attribute is as asked.
    fn accepts(&self, v: &str) -> bool {
        let ci = self.case_insensitive;
        let eq = |p: &str, q: &str| {
            if ci {
                p.eq_ignore_ascii_case(q)
            } else {
                p == q
            }
        };
        match &self.op {
            AttrOp::Exists => true,
            AttrOp::Equals(x) => eq(v, x),
            AttrOp::Includes(x) => {
                !x.is_empty()
                    && !x.contains(|c: char| c.is_ascii_whitespace())
                    && v.split_ascii_whitespace().any(|w| eq(w, x))
            }
            AttrOp::DashMatch(x) => {
                eq(v, x)
                    || (v.len() > x.len()
                        && v.as_bytes()[x.len()] == b'-'
                        && v.is_char_boundary(x.len())
                        && eq(&v[..x.len()], x))
            }
            AttrOp::Prefix(x) => {
                !x.is_empty()
                    && v.len() >= x.len()
                    && v.is_char_boundary(x.len())
                    && eq(&v[..x.len()], x)
            }
            AttrOp::Suffix(x) => {
                !x.is_empty()
                    && v.len() >= x.len()
                    && v.is_char_boundary(v.len() - x.len())
                    && eq(&v[v.len() - x.len()..], x)
            }
            AttrOp::Substring(x) => {
                !x.is_empty()
                    && if ci {
                        v.to_ascii_lowercase().contains(&x.to_ascii_lowercase())
                    } else {
                        v.contains(x.as_str())
                    }
            }
        }
    }
}

impl Compound {
    /// The class that says most about the elements it matches: the longest, as the one that many
    /// have is mostly a short prefix (`.dir.x1b2c3`, `.btn.btn-primary`).
    pub(crate) fn telling_class(&self) -> Option<&str> {
        let longest = self.classes.iter().max_by_key(|c| c.len());
        longest.map(String::as_str)
    }

    /// Whether it is of a pseudo-element that has no box here.
    fn is_unrendered(&self) -> bool {
        self.pseudos.contains(&Pseudo::State(State::Unrendered))
    }

    /// Whether a match can depend on the `xmlns` declarations on the element and its ancestors.
    fn resolves_a_prefix(&self) -> bool {
        self.namespace != NsConstraint::Any
            || self
                .attrs
                .iter()
                .any(|a| matches!(a.namespace, NsConstraint::Uri(_)))
    }

    /// Whether a match spends no budget, whatever the element.
    fn spends_nothing(&self) -> bool {
        !self.resolves_a_prefix() && self.pseudos.iter().all(spends_nothing)
    }

    /// Whether nothing but the element's own name and attributes decides a match, so that
    /// [`Compound::matches_plain`] can.
    pub(crate) fn is_plain(&self) -> bool {
        self.namespace == NsConstraint::Any
            && !self.root
            && self.scope == 0
            && self.pseudos.is_empty()
            // Some `xmlns` attributes are in a namespace without having a prefix.
            && self.attrs.iter().all(|a| {
                !matches!(a.namespace, NsConstraint::Uri(_)) && !a.name.eq_ignore_ascii_case("xmlns")
            })
    }

    /// [`matches_compound`] for a compound that [`Compound::is_plain`].
    pub(crate) fn matches_plain(&self, data: &ElementData) -> bool {
        debug_assert!(self.is_plain());
        self.tag.as_ref().is_none_or(|tag| {
            let local = element_local_name(data);
            match data.namespace {
                lode_dom::Namespace::Xml => local == tag,
                _ => local.eq_ignore_ascii_case(tag),
            }
        }) && self.ids.iter().all(|id| data.id() == Some(id.as_str()))
            && self.classes.iter().all(|c| data.has_class(c))
            && self.attrs.iter().all(|a| {
                let any = a.namespace == NsConstraint::Any;
                let mut named = data.attrs.iter().filter(|attr| {
                    attr.name.eq_ignore_ascii_case(&a.name) && (any || attr.is_plain())
                });
                named.next().is_some_and(|attr| a.accepts(&attr.value))
            })
    }

    /// An id that the element must have.
    pub(crate) fn first_id(&self) -> Option<&str> {
        self.ids.first().map(String::as_str)
    }

    /// The names that an element must have.
    pub(crate) fn asked_names(&self) -> NameFilter {
        let mut asked = NameFilter::default();
        if let Some(tag) = &self.tag {
            asked.add_type(tag);
        }
        self.classes.iter().for_each(|c| asked.add_class(c));
        self.attrs.iter().for_each(|a| asked.add_attribute(&a.name));
        asked
    }

    /// Whether an element has the names the compound asks for: necessary for a match, and found
    /// without preparing the element for one.
    pub(crate) fn names_match(&self, data: &ElementData) -> bool {
        self.tag
            .as_ref()
            .is_none_or(|t| element_local_name(data).eq_ignore_ascii_case(t))
            && self.ids.iter().all(|id| data.id() == Some(id.as_str()))
            && self.classes.iter().all(|c| data.has_class(c))
            && self.attrs.iter().all(|a| {
                data.attrs
                    .iter()
                    .any(|attr| attr.name.eq_ignore_ascii_case(&a.name))
            })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    /// Relation to the previous (left) part; meaningless for the first part.
    pub combinator: Combinator,
    pub compound: Compound,
}

/// A complex selector, left to right (one entry when it is a compound selector).
pub(crate) type Complex = Vec<Part>;

/// Specificity `(a, b, c)`: ids, classes/attributes/pseudo-classes, types.
pub(crate) type Specificity = (u32, u32, u32);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Selector {
    /// Left to right.
    pub parts: Vec<Part>,
    pub specificity: Specificity,
    /// The pseudo-element the selector ends in; such a selector matches generated boxes, not
    /// elements.
    pub pseudo_element: Option<PseudoElement>,
    pub highlight_name: Option<std::sync::Arc<str>>,
    /// The names of `::part(a b)`: the last part of `parts` then matches an element of the
    /// shadow tree below what the part before it matches, one that has all of them.
    pub part: Vec<String>,
    /// Feature hashes (see [`feature_hash`]) that some ancestor of a matching element must
    /// carry: tags, ids, classes and attribute names of the compounds left of the rightmost.
    /// Empty for selectors without combinators. At most [`MAX_ANCESTOR_HASHES`].
    pub ancestor_hashes: Vec<u32>,
}

impl Selector {
    pub(crate) fn rightmost(&self) -> &Compound {
        &self.parts[self.parts.len() - 1].compound
    }

    /// `Slotted` or `Part` for a selector whose subject is in another tree than its sheet.
    pub(crate) fn crosses(&self) -> Option<Combinator> {
        self.parts
            .last()
            .map(|p| p.combinator)
            .filter(|c| c.crosses_trees())
    }
}

/// Parses the optional type or universal selector (with an optional namespace prefix) at
/// `pos`, filling `c.tag`, `c.namespace` and `c.explicit_type`. Returns whether one was
/// written. An unknown prefix is an error (CSS Namespaces 3 §3.1).
fn parse_type_selector(
    toks: &[Token],
    pos: &mut usize,
    ns: &Namespaces,
    c: &mut Compound,
) -> Result<bool, String> {
    match (toks.get(*pos), toks.get(*pos + 1), toks.get(*pos + 2)) {
        (Some(Token::Ident(ns_name)), Some(Token::Delim('|')), local) => {
            let constraint = ns.prefixed(ns_name)?;
            match local {
                Some(Token::Ident(name)) => {
                    c.tag = Some(name.clone());
                    *pos += 3;
                }
                Some(Token::Delim('*')) => *pos += 3,
                _ => {
                    return Err(format!("expected a type selector after `{ns_name}|`"));
                }
            }
            c.namespace = constraint;
            c.explicit_type = true;
            Ok(true)
        }
        (Some(Token::Ident(name)), _, _) => {
            c.tag = Some(name.clone());
            c.namespace = ns.unprefixed();
            c.explicit_type = true;
            *pos += 1;
            Ok(true)
        }
        (Some(Token::Delim('*')), Some(Token::Delim('|')), local) => {
            match local {
                Some(Token::Ident(name)) => {
                    c.tag = Some(name.clone());
                    *pos += 3;
                }
                Some(Token::Delim('*')) => *pos += 3,
                _ => return Err("expected a type selector after `*|`".into()),
            }
            c.namespace = NsConstraint::Any;
            c.explicit_type = true;
            Ok(true)
        }
        (Some(Token::Delim('*')), _, _) => {
            c.namespace = ns.unprefixed();
            c.explicit_type = true;
            *pos += 1;
            Ok(true)
        }
        (Some(Token::Delim('|')), local, _) => {
            match local {
                Some(Token::Ident(name)) => {
                    c.tag = Some(name.clone());
                    *pos += 2;
                }
                Some(Token::Delim('*')) => *pos += 2,
                _ => return Err("expected a type selector after `|`".into()),
            }
            c.namespace = NsConstraint::None;
            c.explicit_type = true;
            Ok(true)
        }
        _ => {
            c.namespace = ns.unprefixed();
            c.explicit_type = false;
            Ok(false)
        }
    }
}

/// Parses one compound selector. `depth` is the logical-pseudo nesting level (0 at the top);
/// `nodes` counts all compounds of the complex selector being parsed.
fn parse_compound(
    toks: &[Token],
    pos: &mut usize,
    depth: usize,
    nodes: &mut usize,
    ns: &Namespaces,
) -> Result<Compound, String> {
    *nodes += 1;
    if *nodes > MAX_SELECTOR_NODES {
        return Err("selector too complex".into());
    }
    let mut c = Compound::default();
    let mut any = parse_type_selector(toks, pos, ns, &mut c)?;
    // Whether one of the first `seen` is a pseudo-element without a box: each is looked at once,
    // as there may be many.
    let (mut unrendered, mut seen) = (false, 0);
    loop {
        unrendered |= c.pseudos[seen..].contains(&Pseudo::State(State::Unrendered));
        seen = c.pseudos.len();
        if unrendered
            && match toks.get(*pos) {
                Some(Token::Colon) => {
                    toks.get(*pos + 1) == Some(&Token::Colon)
                        || pseudo_element_at(toks, *pos).is_some()
                }
                Some(Token::Hash { .. } | Token::Delim('.' | '&') | Token::LBracket) => true,
                _ => false,
            }
        {
            return Err("only pseudo-classes may follow a pseudo-element".into());
        }
        match toks.get(*pos) {
            Some(Token::Hash { value, is_id }) => {
                if !is_id {
                    return Err(format!("`#{value}` is not a valid id selector"));
                }
                c.ids.push(value.clone());
                *pos += 1;
            }
            Some(Token::Delim('&')) => {
                c.pseudos.push(Pseudo::Nesting);
                *pos += 1;
            }
            Some(Token::Delim('.')) => match toks.get(*pos + 1) {
                Some(Token::Ident(name)) => {
                    c.classes.push(name.clone());
                    *pos += 2;
                }
                _ => return Err("expected class name after `.`".into()),
            },
            Some(Token::LBracket) => {
                *pos += 1;
                c.attrs.push(parse_attribute(toks, pos, ns)?);
            }
            Some(Token::Colon)
                if tree_pseudo_at(toks, *pos).is_some()
                    || pseudo_element_at(toks, *pos).is_some() =>
            {
                if depth > 0 {
                    return Err(
                        "pseudo-elements are not allowed inside `:not()`, `:is()` or `:where()`"
                            .into(),
                    );
                }
                // The caller parses it; `::before` alone is a universal selector.
                any = true;
                break;
            }
            Some(Token::Colon) => match toks.get(*pos + 1) {
                Some(Token::Ident(name)) => {
                    let pseudo = match name.to_ascii_lowercase().as_str() {
                        "root" => {
                            c.root = true;
                            None
                        }
                        "scope" => {
                            c.scope = 1;
                            None
                        }
                        "host" => Some(Pseudo::Host(Vec::new())),
                        "empty" => Some(Pseudo::State(State::Empty)),
                        "first-child" => Some(Pseudo::Nth(Nth::single(false, false))),
                        "last-child" => Some(Pseudo::Nth(Nth::single(true, false))),
                        "only-child" => Some(Pseudo::Only { of_type: false }),
                        "first-of-type" => Some(Pseudo::Nth(Nth::single(false, true))),
                        "last-of-type" => Some(Pseudo::Nth(Nth::single(true, true))),
                        "only-of-type" => Some(Pseudo::Only { of_type: true }),
                        "modal" => Some(Pseudo::State(State::Modal)),
                        "open" => Some(Pseudo::State(State::Open)),
                        "paused" => Some(Pseudo::State(State::Paused)),
                        "muted" => Some(Pseudo::State(State::Muted)),
                        // No form is filled in, no media plays, no view transition runs, and
                        // nothing of a scroll bar is an element.
                        "autofill"
                        | "-webkit-autofill"
                        | "playing"
                        | "seeking"
                        | "buffering"
                        | "stalled"
                        | "volume-locked"
                        | "picture-in-picture"
                        | "current"
                        | "past"
                        | "future"
                        | "target-current"
                        | "active-view-transition"
                        | "-webkit-drag"
                        | "horizontal"
                        | "vertical"
                        | "decrement"
                        | "increment"
                        | "start"
                        | "end"
                        | "double-button"
                        | "single-button"
                        | "no-button"
                        | "corner-present"
                        | "window-inactive" => Some(Pseudo::State(State::Never)),
                        "in-range" => Some(Pseudo::State(State::Form(FormState::InRange(true)))),
                        "out-of-range" => {
                            Some(Pseudo::State(State::Form(FormState::InRange(false))))
                        }
                        "fullscreen" | "-webkit-full-screen" => {
                            Some(Pseudo::State(State::Fullscreen))
                        }
                        "popover-open" => Some(Pseudo::State(State::PopoverOpen)),
                        "defined" => Some(Pseudo::State(State::Defined)),
                        "hover" => Some(Pseudo::State(State::Hover)),
                        "active" => Some(Pseudo::State(State::Active)),
                        "target" => Some(Pseudo::State(State::Target)),
                        "target-within" => Some(Pseudo::State(State::TargetWithin)),
                        "visited" => Some(Pseudo::State(State::Visited)),
                        "link" | "any-link" | "-webkit-any-link" => {
                            Some(Pseudo::State(State::Link))
                        }
                        "focus" => Some(Pseudo::State(State::Focus)),
                        "focus-visible" => Some(Pseudo::State(State::FocusVisible)),
                        "focus-within" => Some(Pseudo::State(State::FocusWithin)),
                        "checked" => Some(Pseudo::State(State::Form(FormState::Checked))),
                        "disabled" => Some(Pseudo::State(State::Form(FormState::Disabled))),
                        "enabled" => Some(Pseudo::State(State::Form(FormState::Enabled))),
                        "placeholder-shown" => {
                            Some(Pseudo::State(State::Form(FormState::PlaceholderShown)))
                        }
                        "default" => Some(Pseudo::State(State::Form(FormState::Default))),
                        "indeterminate" => {
                            Some(Pseudo::State(State::Form(FormState::Indeterminate)))
                        }
                        "read-only" => Some(Pseudo::State(State::Form(FormState::ReadOnly))),
                        "read-write" => Some(Pseudo::State(State::Form(FormState::ReadWrite))),
                        "valid" => {
                            Some(Pseudo::State(State::Form(FormState::Validity(true, false))))
                        }
                        "invalid" => Some(Pseudo::State(State::Form(FormState::Validity(
                            false, false,
                        )))),
                        "user-valid" => {
                            Some(Pseudo::State(State::Form(FormState::Validity(true, true))))
                        }
                        "user-invalid" => {
                            Some(Pseudo::State(State::Form(FormState::Validity(false, true))))
                        }
                        "required" => Some(Pseudo::State(State::Form(FormState::Required))),
                        "optional" => Some(Pseudo::State(State::Form(FormState::Optional))),
                        "heading" => Some(Pseudo::Heading(Vec::new())),
                        other => return Err(format!("unsupported pseudo-class `:{other}`")),
                    };
                    c.pseudos.extend(pseudo);
                    *pos += 2;
                }
                Some(Token::Function(name)) => {
                    let name = name.to_ascii_lowercase();
                    *pos += 2;
                    let pseudo = match name.as_str() {
                        "nth-child" => parse_nth_arg(toks, pos, false, false, depth, nodes, ns)?,
                        "nth-last-child" => {
                            parse_nth_arg(toks, pos, true, false, depth, nodes, ns)?
                        }
                        "nth-of-type" => parse_nth_arg(toks, pos, false, true, depth, nodes, ns)?,
                        "nth-last-of-type" => {
                            parse_nth_arg(toks, pos, true, true, depth, nodes, ns)?
                        }
                        "not" | "is" | "where" | "-webkit-any" => {
                            if depth >= MAX_NESTING {
                                return Err(format!(
                                    "`:{name}()` nested deeper than {MAX_NESTING} levels"
                                ));
                            }
                            let kind = match name.as_str() {
                                "not" => Logical::Not,
                                "where" => Logical::Where,
                                _ => Logical::Is,
                            };
                            let forgiving = matches!(name.as_str(), "is" | "where");
                            Pseudo::Logical(
                                kind,
                                parse_logical_list(
                                    toks,
                                    pos,
                                    depth + 1,
                                    nodes,
                                    ns,
                                    forgiving,
                                    true,
                                )?,
                            )
                        }
                        "host" | "host-context" => {
                            if depth >= MAX_NESTING {
                                return Err(format!(
                                    "`:{name}()` nested deeper than {MAX_NESTING} levels"
                                ));
                            }
                            let arg = parse_compound_arg(toks, pos, depth + 1, nodes, ns)?;
                            if name == "host" {
                                Pseudo::Host(vec![arg])
                            } else {
                                Pseudo::HostContext(vec![arg])
                            }
                        }
                        "has" => {
                            if depth >= MAX_NESTING {
                                return Err(format!(
                                    "`:has()` nested deeper than {MAX_NESTING} levels"
                                ));
                            }
                            Pseudo::Has(parse_has_list(toks, pos, depth + 1, nodes, ns)?)
                        }
                        "state" => {
                            skip_ws(toks, pos);
                            let Some(Token::Ident(name)) = toks.get(*pos) else {
                                return Err("expected a custom state".into());
                            };
                            *pos += 1;
                            skip_ws(toks, pos);
                            if !matches!(toks.get(*pos), Some(Token::RParen)) {
                                return Err("invalid custom state".into());
                            }
                            *pos += 1;
                            Pseudo::CustomState(name.clone())
                        }
                        "lang" => Pseudo::Lang(parse_lang_list(toks, pos, nodes)?),
                        "heading" => Pseudo::Heading(parse_heading_levels(toks, pos, nodes)?),
                        "dir" => {
                            let i = skip_ws_at(toks, *pos);
                            let Some(Token::Ident(name)) = toks.get(i) else {
                                return Err("expected a direction".into());
                            };
                            let end = skip_ws_at(toks, i + 1);
                            if !matches!(toks.get(end), Some(Token::RParen)) {
                                return Err("expected one direction".into());
                            }
                            *pos = end + 1;
                            Pseudo::Dir(match name {
                                n if n.eq_ignore_ascii_case("ltr") => Some(crate::Direction::Ltr),
                                n if n.eq_ignore_ascii_case("rtl") => Some(crate::Direction::Rtl),
                                _ => None,
                            })
                        }
                        other => return Err(format!("unsupported pseudo-class `:{other}()`")),
                    };
                    c.pseudos.push(pseudo);
                }
                Some(Token::Colon) => match unrendered_at(toks, *pos) {
                    Some(len) if depth == 0 => {
                        c.pseudos.push(Pseudo::State(State::Unrendered));
                        *pos += len;
                    }
                    _ => return Err("unsupported pseudo-element".into()),
                },
                _ => return Err("unsupported pseudo-class syntax".into()),
            },
            _ => break,
        }
        any = true;
    }
    if any {
        Ok(c)
    } else {
        Err("expected a selector".into())
    }
}

/// The single compound selector that is the argument of `:host()`, `:host-context()` and
/// `::slotted()`; `pos` is just after the `(`. Consumes the closing `)`.
fn parse_compound_arg(
    toks: &[Token],
    pos: &mut usize,
    depth: usize,
    nodes: &mut usize,
    ns: &Namespaces,
) -> Result<Complex, String> {
    skip_ws(toks, pos);
    let compound = parse_compound(toks, pos, depth, nodes, ns)?;
    skip_ws(toks, pos);
    if toks.get(*pos) != Some(&Token::RParen) {
        return Err("expected one compound selector".into());
    }
    *pos += 1;
    Ok(vec![Part {
        combinator: Combinator::Descendant,
        compound,
    }])
}

/// The combinator that `::slotted(` or `::part(` at `toks[pos]` (a colon) stands for: both lead
/// to an element of another tree (CSS Scoping 1 §3.3, CSS Shadow Parts 1 §3).
fn tree_pseudo_at(toks: &[Token], pos: usize) -> Option<Combinator> {
    match (toks.get(pos), toks.get(pos + 1), toks.get(pos + 2)) {
        (Some(Token::Colon), Some(Token::Colon), Some(Token::Function(name))) => {
            if name.eq_ignore_ascii_case("slotted") {
                Some(Combinator::Slotted)
            } else if name.eq_ignore_ascii_case("part") {
                Some(Combinator::Part)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The names of `::part(`, at least one; `pos` is just after the `(`. Consumes the `)`.
fn parse_part_names(toks: &[Token], pos: &mut usize) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    loop {
        skip_ws(toks, pos);
        match toks.get(*pos) {
            Some(Token::Ident(n)) if names.len() < MAX_COMPOUNDS => names.push(n.clone()),
            Some(Token::RParen) if !names.is_empty() => {
                *pos += 1;
                return Ok(names);
            }
            _ => return Err("expected part names".into()),
        }
        *pos += 1;
    }
}

/// The supported pseudo-element at `toks[pos]` (a colon) and the number of tokens it takes:
/// `::before`, `::after`, or the legacy `:before`, `:after`. Names are ASCII case-insensitive.
fn pseudo_element_at(toks: &[Token], pos: usize) -> Option<(PseudoElement, usize)> {
    if let (Some(Token::Colon), Some(Token::Function(name))) =
        (toks.get(pos + 1), toks.get(pos + 2))
        && name.eq_ignore_ascii_case("highlight")
    {
        let start = skip_ws_at(toks, pos + 3);
        let Token::Ident(id) = toks.get(start)? else {
            return None;
        };
        if id.len() > 128
            || matches!(
                id.to_ascii_lowercase().as_str(),
                "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
            )
        {
            return None;
        }
        let end = skip_ws_at(toks, start + 1);
        return (toks.get(end) == Some(&Token::RParen))
            .then_some((PseudoElement::Highlight(0), end + 1 - pos));
    }
    let (name, len) = match (toks.get(pos + 1), toks.get(pos + 2)) {
        (Some(Token::Colon), Some(Token::Ident(n))) => (n, 3),
        (Some(Token::Ident(n)), _) => (n, 2),
        _ => return None,
    };
    match name.to_ascii_lowercase().as_str() {
        "before" => Some((PseudoElement::Before, len)),
        "after" => Some((PseudoElement::After, len)),
        // CSS Pseudo 4 §2.2 keeps the single-colon form of `::first-letter` (it predates `::`).
        "first-letter" => Some((PseudoElement::FirstLetter, len)),
        // `::first-line` (CSS Pseudo 4 §2.1) predates `::` as well.
        "first-line" => Some((PseudoElement::FirstLine, len)),
        // The newer pseudo-elements have no legacy single-colon form.
        "marker" if len == 3 => Some((PseudoElement::Marker, len)),
        "backdrop" if len == 3 => Some((PseudoElement::Backdrop, len)),
        "selection" if len == 3 => Some((PseudoElement::Selection, len)),
        // `::target-text` (CSS Pseudo-Elements 4): the passage a `#:~:text=` fragment names.
        "target-text" if len == 3 => Some((PseudoElement::TargetText, len)),
        // `::placeholder` (CSS Pseudo-Elements 4 §3.4): only the double-colon form.
        "placeholder" | "-webkit-input-placeholder"
            if len == 3 && toks.get(pos + 3) != Some(&Token::Colon) =>
        {
            Some((PseudoElement::Placeholder, len))
        }
        "placeholder" if len == 3 => Some((PseudoElement::Placeholder, len)),
        // `::details-content` (CSS Pseudo-Elements 4 §3.3): the content slot of `<details>`.
        "details-content" if len == 3 => Some((PseudoElement::DetailsContent, len)),
        // `::file-selector-button` (CSS Pseudo-Elements 4 §3.5): the button of a file input.
        "file-selector-button" if len == 3 => Some((PseudoElement::FileSelectorButton, len)),
        _ => None,
    }
}

/// The number of tokens of a pseudo-element at `toks[pos]` that other browsers know and that has
/// no box here ([`State::Unrendered`]): any `::-webkit-` name (Selectors 4 §3.6.4) and those of
/// newer standards.
fn unrendered_at(toks: &[Token], pos: usize) -> Option<usize> {
    let (name, len) = match (toks.get(pos + 1), toks.get(pos + 2)) {
        (Some(Token::Colon), Some(Token::Ident(n))) => (n, 3),
        (Some(Token::Colon), Some(Token::Function(n))) => {
            let known = matches!(
                n.to_ascii_lowercase().as_str(),
                "cue"
                    | "picker"
                    | "scroll-button"
                    | "view-transition-group"
                    | "view-transition-image-pair"
                    | "view-transition-new"
                    | "view-transition-old"
            );
            return known
                .then(|| closing_paren(toks, pos + 3))
                .flatten()
                .map(|end| end + 1 - pos);
        }
        _ => return None,
    };
    let name = name.to_ascii_lowercase();
    (name.starts_with("-webkit-")
        || matches!(
            name.as_str(),
            "checkmark"
                | "column"
                | "cue"
                | "grammar-error"
                | "picker-icon"
                | "scroll-marker"
                | "scroll-marker-group"
                | "search-text"
                | "spelling-error"
                | "view-transition"
        ))
    .then_some(len)
}

/// Whether a pseudo-element in `toks` is valid but has no box here.
pub(crate) fn has_unrendered(toks: &[Token]) -> bool {
    (0..toks.len()).any(|i| {
        toks[i] == Token::Colon
            && pseudo_element_at(toks, i).is_none()
            && unrendered_at(toks, i).is_some()
    })
}

/// Errors that a forgiving selector list never drops: resource limits.
fn is_unforgivable(err: &str) -> bool {
    err.contains("nested deeper than") || err == "selector too complex"
}

/// Index of the `)` closing the function whose arguments start at `start`.
fn closing_paren(toks: &[Token], start: usize) -> Option<usize> {
    let mut paren = 0usize;
    for (i, t) in toks.iter().enumerate().skip(start) {
        match t {
            Token::LParen | Token::Function(_) => paren += 1,
            Token::RParen if paren == 0 => return Some(i),
            Token::RParen => paren -= 1,
            _ => {}
        }
    }
    None
}

/// Parses the comma-separated complex selectors of `:not()` / `:is()` / `:where()`;
/// `pos` is just after the `(`. Consumes the closing `)`. With `forgiving` (`:is()`,
/// `:where()`) an argument that is invalid, other than by [`is_unforgivable`], is dropped and
/// an empty list is fine; otherwise the first invalid argument fails the whole list.
fn parse_logical_list(
    toks: &[Token],
    pos: &mut usize,
    depth: usize,
    nodes: &mut usize,
    ns: &Namespaces,
    forgiving: bool,
    exempt_subject: bool,
) -> Result<Vec<Complex>, String> {
    let end = closing_paren(toks, *pos).ok_or_else(|| String::from("unclosed `(`"))?;
    let inner = &toks[*pos..end];
    // Split at the commas outside nested parentheses.
    let mut pieces: Vec<&[Token]> = Vec::new();
    let (mut paren, mut start) = (0usize, 0usize);
    for (i, t) in inner.iter().enumerate() {
        match t {
            Token::LParen | Token::Function(_) => paren += 1,
            Token::RParen => paren = paren.saturating_sub(1),
            Token::Comma if paren == 0 => {
                pieces.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&inner[start..]);
    let mut out = Vec::new();
    for piece in pieces {
        let piece = trim_ws_slice(piece);
        let parsed = if piece.is_empty() {
            Err(String::from("expected a selector"))
        } else {
            parse_complex_parts(piece, depth, nodes, ns).map(|(parts, _)| parts)
        };
        match parsed {
            Ok(mut parts) => {
                // The default namespace does not constrain the subject compound of a
                // selector within `:not()`, `:is()` or `:where()` when it has no explicit
                // type or universal selector (Selectors 4 §3.2, §4.3).
                if exempt_subject
                    && let Some(last) = parts.last_mut()
                    && !last.compound.explicit_type
                {
                    last.compound.namespace = NsConstraint::Any;
                }
                out.push(parts);
            }
            Err(e) if forgiving && !is_unforgivable(&e) => {}
            Err(e) => return Err(e),
        }
    }
    *pos = end + 1;
    Ok(out)
}

/// Whether a `:has()` occurs anywhere in `c`, also inside `:is()` / `:where()` / `:not()` /
/// `of S` arguments (`:has()` may not be nested at all, Selectors 4 §4.2).
fn compound_contains_has(c: &Compound) -> bool {
    c.pseudos.iter().any(|p| match p {
        Pseudo::Has(_) => true,
        Pseudo::Logical(_, args) | Pseudo::Host(args) | Pseudo::HostContext(args) => {
            args.iter().any(|a| complex_contains_has(a))
        }
        Pseudo::NthOf { of, .. } => of.iter().any(|a| complex_contains_has(a)),
        Pseudo::Nth(_)
        | Pseudo::Only { .. }
        | Pseudo::State(_)
        | Pseudo::CustomState(_)
        | Pseudo::Lang(_)
        | Pseudo::Dir(_)
        | Pseudo::Heading(_)
        | Pseudo::Nesting => false,
    })
}

fn complex_contains_has(parts: &[Part]) -> bool {
    parts.iter().any(|p| compound_contains_has(&p.compound))
}

/// `c` without the `S` of `:nth-child(.. of S)` where that is one compound, and that one: of
/// something below an anchor the siblings are below it too.
fn own_and_beside(c: &Compound) -> Vec<Compound> {
    fn split(c: &Compound, beside: &mut Vec<Compound>) -> Compound {
        let mut own = c.clone();
        for p in &mut own.pseudos {
            match p {
                Pseudo::NthOf { of, .. } => of.retain(|s| match &s[..] {
                    [only] => {
                        let s = split(&only.compound, beside);
                        beside.push(s);
                        false
                    }
                    _ => true,
                }),
                Pseudo::Logical(_, args) => {
                    for a in args {
                        if let [only] = &mut a[..] {
                            only.compound = split(&only.compound, beside);
                        }
                    }
                }
                _ => {}
            }
        }
        own
    }
    let mut all = Vec::new();
    let own = split(c, &mut all);
    all.push(own);
    all
}

/// Whether an argument of `:is()` and the like in `c` asks for the place among its siblings of
/// something other than its subject.
fn asks_for_places_above(c: &Compound) -> bool {
    fn by_place(c: &Compound) -> bool {
        c.pseudos.iter().any(|p| match p {
            Pseudo::Nth(_) | Pseudo::NthOf { .. } | Pseudo::Only { .. } => true,
            Pseudo::Logical(_, args) => args.iter().flatten().any(|p| by_place(&p.compound)),
            _ => false,
        })
    }
    c.pseudos.iter().any(|p| match p {
        Pseudo::Logical(_, args) | Pseudo::NthOf { of: args, .. } => args.iter().any(|parts| {
            let Some((last, above)) = parts.split_last() else {
                return false;
            };
            asks_for_places_above(&last.compound)
                || above.iter().enumerate().any(|(i, p)| {
                    by_place(&p.compound)
                        || (i > 0
                            && matches!(
                                p.combinator,
                                Combinator::NextSibling | Combinator::SubsequentSibling
                            ))
                })
        }),
        _ => false,
    })
}

/// Whether the compound mentions `:hover` or `:active` anywhere, also inside arguments.
fn compound_uses_pointer_state(c: &Compound) -> bool {
    c.pseudos.iter().any(|p| match p {
        Pseudo::State(State::Hover | State::Active) => true,
        Pseudo::State(_) => false,
        Pseudo::Has(rels) => rels.iter().any(|r| complex_uses_pointer_state(&r.parts)),
        Pseudo::Logical(_, args) | Pseudo::Host(args) | Pseudo::HostContext(args) => {
            args.iter().any(|a| complex_uses_pointer_state(a))
        }
        Pseudo::NthOf { of, .. } => of.iter().any(|a| complex_uses_pointer_state(a)),
        Pseudo::Nth(_)
        | Pseudo::Only { .. }
        | Pseudo::Nesting
        | Pseudo::CustomState(_)
        | Pseudo::Lang(_)
        | Pseudo::Dir(_)
        | Pseudo::Heading(_) => false,
    })
}

fn complex_uses_pointer_state(parts: &[Part]) -> bool {
    parts
        .iter()
        .any(|p| compound_uses_pointer_state(&p.compound))
}

impl Selector {
    /// Whether matching depends on the pointer (`:hover` or `:active`).
    pub(crate) fn uses_pointer_state(&self) -> bool {
        complex_uses_pointer_state(&self.parts)
    }

    /// Whether matching depends on the document's target (`:target` or `:target-within`).
    pub(crate) fn uses_target_state(&self) -> bool {
        complex_uses_target_state(&self.parts)
    }
}

/// Whether the compound mentions `:target` or `:target-within` anywhere, also inside arguments.
fn compound_uses_target_state(c: &Compound) -> bool {
    c.pseudos.iter().any(|p| match p {
        Pseudo::State(State::Target | State::TargetWithin) => true,
        Pseudo::State(_) => false,
        Pseudo::Has(rels) => rels.iter().any(|r| complex_uses_target_state(&r.parts)),
        Pseudo::Logical(_, args) | Pseudo::Host(args) | Pseudo::HostContext(args) => {
            args.iter().any(|a| complex_uses_target_state(a))
        }
        Pseudo::NthOf { of, .. } => of.iter().any(|a| complex_uses_target_state(a)),
        Pseudo::Nth(_)
        | Pseudo::Only { .. }
        | Pseudo::Nesting
        | Pseudo::CustomState(_)
        | Pseudo::Lang(_)
        | Pseudo::Dir(_)
        | Pseudo::Heading(_) => false,
    })
}

fn complex_uses_target_state(parts: &[Part]) -> bool {
    parts
        .iter()
        .any(|p| compound_uses_target_state(&p.compound))
}

/// Names an element's change can matter through, for one relationship (ancestor or sibling).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Names {
    pub classes: bool,
    /// The classes ([`folded`]: whether case matters is up to the document), and which
    /// elements each matters to.
    class_names: HashMap32<Targets>,
    pub ids: bool,
    to_ids: Targets,
    /// Attribute names (attribute selectors and the attributes that state pseudo-classes read),
    /// [`folded`].
    attrs: HashMap32<Targets>,
    /// A state pseudo-class sits in this position: every state change matters, and every
    /// attribute that is not known to have nothing to do with one.
    pub all: bool,
    pub to_all: Targets,
    /// The states among [`TRACKED_STATES`] that matter in this position, and to which elements
    /// each does.
    states: States,
    to_states: [Targets; TRACKED_STATES.len()],
}

/// The states that change as the user points and types, told apart so that one of them concerns
/// only what the sheets say about it.
const TRACKED_STATES: [States; 4] = [States::HOVER, States::ACTIVE, States::FOCUS, States::TARGET];

impl Names {
    fn add(&mut self, other: Names) {
        self.classes |= other.classes;
        for (name, to) in other.class_names {
            self.class_names.entry(name).or_default().add(&to);
        }
        self.ids |= other.ids;
        self.to_ids.add(&other.to_ids);
        self.all |= other.all;
        self.to_all.add(&other.to_all);
        self.states |= other.states;
        for (to, more) in self.to_states.iter_mut().zip(&other.to_states) {
            to.add(more);
        }
        for (name, to) in other.attrs {
            self.attrs.entry(name).or_default().add(&to);
        }
    }

    fn add_attr(&mut self, name: &str, to: &Targets) {
        self.attrs.entry(attr_key(name)).or_default().add(to);
    }

    /// Records that a state matters in this position.
    fn add_state(&mut self, what: States, to: &Targets) {
        self.all = true;
        self.to_all.add(to);
        self.states |= what;
        for (state, targets) in TRACKED_STATES.into_iter().zip(&mut self.to_states) {
            if what.intersects(state) {
                targets.add(to);
            }
        }
    }

    /// Whether a change of the states `what` of an element can change what its descendants (or
    /// siblings) match.
    pub(crate) fn state_matters(&self, what: States) -> bool {
        match what.intersects(States::OTHER) {
            true => self.all,
            false => self.states.intersects(what),
        }
    }

    /// Which elements a change of the states `what` matters to.
    pub(crate) fn state_targets(&self, what: States) -> Targets {
        if what.intersects(States::OTHER) {
            return self.to_all.clone();
        }
        let mut to = Targets::default();
        for (state, targets) in TRACKED_STATES.into_iter().zip(&self.to_states) {
            if what.intersects(state) {
                to.add(targets);
            }
        }
        to
    }

    /// Records that the checkedness or validity of a form control matters in this position.
    fn form_state(&mut self, to: &Targets) {
        self.add_attr(crate::restyle::FORM_STATE, to);
    }

    /// Whether a change of the attribute `name` of an element can change what its descendants
    /// (or siblings) match.
    pub(crate) fn attr_matters(&self, name: &str) -> bool {
        (self.all && !is_stateless(name))
            || self.attrs.contains_key(&attr_key(name))
            || match name {
                "class" => self.classes,
                "id" => self.ids,
                _ => false,
            }
    }

    /// [`Names::attr_matters`] for the `class` attribute, when it gained and lost the classes
    /// `changed` (`None`: not known).
    pub(crate) fn classes_matter(&self, changed: Option<&[String]>) -> bool {
        match changed {
            Some(c) => {
                self.attrs.contains_key(&folded("class"))
                    || c.iter().any(|c| self.class_names.contains_key(&folded(c)))
            }
            None => self.attr_matters("class"),
        }
    }

    /// Which elements a change of the attribute `name` matters to; for `class`, one that gained
    /// and lost the classes `changed`.
    pub(crate) fn targets(&self, name: &str, changed: Option<&[String]>) -> Targets {
        let mut to = Targets::default();
        to.add_all(self.attrs.get(&attr_key(name)));
        if self.all && !is_stateless(name) {
            to.add(&self.to_all);
        }
        match (name, changed) {
            ("id", _) => to.add(&self.to_ids),
            ("class", Some(c)) => {
                to.add_all(c.iter().filter_map(|c| self.class_names.get(&folded(c))));
            }
            ("class", None) => to.add_all(self.class_names.values()),
            _ => {}
        }
        to
    }
}

/// The key of the attribute `name` in [`Names::attrs`]. All namespace declarations have one.
fn attr_key(name: &str) -> u32 {
    folded(if name.starts_with("xmlns:") {
        "xmlns"
    } else {
        name
    })
}

/// Whether no state pseudo-class depends on the attribute `name`.
fn is_stateless(name: &str) -> bool {
    matches!(
        name,
        "alt" | "class" | "height" | "role" | "src" | "srcset" | "style" | "title" | "width"
    ) || name.starts_with("aria-")
        || name.starts_with("data-")
}

/// What a set of selectors can depend on beyond the element itself, for incremental restyle
/// ([`crate::restyle`]): a change to one element may change the style of which others?
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Features {
    /// Names of compounds that are matched against ancestors (left of a descendant or child
    /// combinator), plus the attributes that make a descendant's state change (`:disabled`).
    pub anc: Names,
    /// Names of compounds that are matched against previous siblings (left of `+` or `~`, and
    /// the argument of `:nth-child(.. of S)`).
    pub sib: Names,
    /// Something that can depend on any element: too many different `:has()`.
    pub global: bool,
    /// `:checked`, `:default`, `:indeterminate` or validity, also in `:has()`: a change to a form
    /// control can change them for others (its group, form or fieldset). A bit for each (see
    /// [`FormState::bit`]).
    pub form: u16,
    /// `:user-valid` or `:user-invalid`, which a state of a control changes.
    pub user_validity: bool,
    pub has: HasRules,
    /// What the place of an element among its siblings can change.
    pub places: Places,
    /// Some declaration value contains a `sibling-index()` or `sibling-count()`.
    pub counts_siblings: bool,
    /// `:empty`, `:placeholder-shown` or `:dir()` can change on a text-only edit.
    pub text: bool,
    /// `:dir()`, which the text in an element with `dir=auto` changes for all below it.
    pub dir: bool,
    /// `:empty` to the left of a sibling combinator or in the filter of an nth selector.
    pub empty_sibling: bool,
    /// Some declaration value contains an `attr()`: a change of any attribute can change the
    /// element's own style.
    pub attr: bool,
}

/// Most different `:has()` that are told apart.
const MAX_HAS_RULES: usize = 512;

/// One `:has()` of the sheets (see the `has` module).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HasRule {
    key: AnchorKey,
    pos: Pos,
    /// The anchor is the host of a shadow tree as the tree sees it.
    pub host: bool,
    pub args: Vec<Relative>,
    /// What the arguments name.
    pub names: Names,
    /// The part of `names` that can also be matched outside what is below the anchor
    /// (`:has(:is(.outer .inner))`, `:has(:disabled)`).
    pub outer: Names,
    /// Where an element outside that has its place among others matters too
    /// (`:has(:is(.outer:first-child .inner))`).
    pub outer_places: bool,
    /// The arguments can depend on text (`:empty`).
    pub text: bool,
    /// An argument starts with `+` or `~`.
    pub sibling: bool,
    /// Set when only the names of elements that come or go decide whether they can matter: the
    /// arguments look at names and states, not at places (`:has(p:empty)`) or at any element
    /// (`:has(> *)`).
    subjects: Option<Subjects>,
}

impl HasRule {
    /// What an element needs to be an anchor of it.
    pub(crate) fn key(&self) -> &AnchorKey {
        &self.key
    }

    /// Whether the answer for an anchor is always the same as that of `other`.
    pub(crate) fn asks_the_same(&self, other: &HasRule) -> bool {
        (&self.key, self.host, &self.args) == (&other.key, other.host, &other.args)
    }

    /// What the answer for an anchor changes besides the anchor's own style, if anything.
    pub(crate) fn reach(&self) -> Option<crate::has::Reach> {
        match self.pos {
            Pos::Own => None,
            Pos::Anc => Some(crate::has::Reach::Subtree),
            Pos::Sib | Pos::Both => Some(crate::has::Reach::Siblings),
        }
    }

    /// Whether no element can match the arguments when all have only `names`.
    pub(crate) fn is_without(&self, names: &NamesOfNew) -> bool {
        self.args.iter().all(|r| lacks(&r.parts, names))
    }

    /// Whether an answer that is `known` stays when elements with `names` are inserted, and
    /// others removed if `removed`.
    pub(crate) fn stays(&self, known: bool, names: &NamesOfNew, removed: bool) -> bool {
        self.subjects.as_ref().is_some_and(|s| {
            // Without sibling combinators a match only ends with an element of it. With them,
            // an element that goes can also make one, and one that comes can end one.
            (s.down || (!known && !removed))
                && match known {
                    true => !removed,
                    false => !s.any_of.iter().any(|n| names.0.contains(n)),
                }
        })
    }
}

/// What the last element of a match of an argument of `:has()` has: one of these.
#[derive(Clone, Debug, PartialEq)]
struct Subjects {
    any_of: Vec<Name>,
    /// The combinators are only descendant and child ones.
    down: bool,
}

/// A name that an element has, the hash of it without its case (see [`folded`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Name {
    Tag(u32),
    Class(u32),
    Id(u32),
    Attr(u32),
}

/// The names that inserted elements have, or those of the document.
#[derive(Clone, Debug, Default)]
pub(crate) struct NamesOfNew(std::collections::HashSet<Name>);

impl NamesOfNew {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn add(&mut self, other: impl Iterator<Item = Name>) {
        self.0.extend(other);
    }

    /// Of the elements `added` and those below them; `None` when they are more than `most`.
    pub(crate) fn of(
        doc: &Document,
        added: impl Iterator<Item = NodeId>,
        most: usize,
    ) -> Option<NamesOfNew> {
        let mut names = std::collections::HashSet::new();
        let mut seen = 0;
        for top in added {
            for n in std::iter::once(top).chain(doc.descendants(top)) {
                seen += 1;
                if seen > most {
                    return None;
                }
                let Some(e) = doc.element(n) else { continue };
                names.extend(names_of(e));
            }
        }
        Some(NamesOfNew(names))
    }
}

/// The names that `e` has.
pub(crate) fn names_of(e: &ElementData) -> impl Iterator<Item = Name> + '_ {
    std::iter::once(Name::Tag(folded(element_local_name(e))))
        .chain(e.classes().map(|c| Name::Class(folded(c))))
        .chain(e.id().map(|id| Name::Id(folded(id))))
        .chain(e.attrs.iter().map(|a| Name::Attr(folded(&a.name))))
        // What a selector names is without the prefix.
        .chain(e.attrs.iter().filter_map(|a| {
            let (_, local) = a.name.split_once(':')?;
            Some(Name::Attr(folded(local)))
        }))
}

/// Whether a match of `parts` needs an element with a name that is not one of `names`.
fn lacks(parts: &[Part], names: &NamesOfNew) -> bool {
    let missing = |n: Name| !names.0.contains(&n);
    parts.iter().any(|p| {
        let c = &p.compound;
        c.ids.iter().any(|id| missing(Name::Id(folded(id))))
            || c.classes.iter().any(|n| missing(Name::Class(folded(n))))
            || c.attrs.iter().any(|a| missing(Name::Attr(folded(&a.name))))
            || c.tag
                .as_ref()
                .is_some_and(|t| missing(Name::Tag(folded(t))))
            || c.pseudos.iter().any(|p| match p {
                // What is counted is one of what is counted.
                Pseudo::Logical(Logical::Is | Logical::Where, args)
                | Pseudo::NthOf { of: args, .. } => args.iter().all(|a| lacks(a, names)),
                _ => false,
            })
    })
}

/// See [`HasRule::subjects`].
fn subjects_of(args: &[Relative]) -> Option<Subjects> {
    let down = |c: Combinator| matches!(c, Combinator::Child | Combinator::Descendant);
    let mut subjects = Subjects {
        any_of: Vec::new(),
        down: true,
    };
    for r in args {
        if !r.parts.iter().all(|p| only_names_and_states(&p.compound)) {
            return None;
        }
        subjects.down &= down(r.lead) && r.parts.iter().skip(1).all(|p| down(p.combinator));
        name_of(&r.parts.last()?.compound, &mut subjects.any_of)?;
    }
    Some(subjects)
}

/// Adds names of which every element that `c` matches has one; `None` when it asks for none.
pub(crate) fn name_of(c: &Compound, any_of: &mut Vec<Name>) -> Option<()> {
    if let Some(id) = c.ids.first() {
        any_of.push(Name::Id(folded(id)));
    } else if let Some(class) = c.telling_class() {
        any_of.push(Name::Class(folded(class)));
    } else if let Some(a) = c.attrs.first() {
        any_of.push(Name::Attr(folded(&a.name)));
    } else if let Some(tag) = &c.tag {
        any_of.push(Name::Tag(folded(tag)));
    } else {
        let args = c.pseudos.iter().find_map(|p| match p {
            Pseudo::Logical(Logical::Is | Logical::Where, args) => Some(args),
            _ => None,
        })?;
        for a in args {
            name_of(&a.last()?.compound, any_of)?;
        }
    }
    Some(())
}

/// Whether what `c` matches depends on nothing but the element itself: not on its place, what
/// is in it or around it.
fn only_names_and_states(c: &Compound) -> bool {
    !c.root
        && c.scope == 0
        && !c.resolves_a_prefix()
        && c.pseudos.iter().all(|p| match p {
            Pseudo::State(s) => matches!(
                s,
                State::Defined
                    | State::Hover
                    | State::Active
                    | State::Target
                    | State::Link
                    | State::Visited
                    | State::Never
                    | State::Unrendered
                    | State::Focus
                    | State::FocusVisible
            ),
            Pseudo::Logical(_, args) => args
                .iter()
                .all(|a| a.len() == 1 && only_names_and_states(&a[0].compound)),
            _ => false,
        })
}

/// Something every anchor of a `:has()` has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum AnchorKey {
    #[default]
    Any,
    Tag(String),
    Class(String),
    Id(String),
}

/// The `:has()` rules, by what their anchors have.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HasRules {
    rules: Vec<HasRule>,
    /// For each rule, the elements its answer matters to, other than the anchor.
    to: Vec<Targets>,
    any: Vec<u32>,
    tags: std::collections::HashMap<String, Vec<u32>>,
    classes: std::collections::HashMap<String, Vec<u32>>,
    ids: std::collections::HashMap<String, Vec<u32>>,
}

impl HasRules {
    pub(crate) fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub(crate) fn all(&self) -> &[HasRule] {
        &self.rules
    }

    /// The elements that the answer of the rule `i` matters to, seen from the anchor.
    pub(crate) fn targets(&self, i: u32) -> &Targets {
        &self.to[i as usize]
    }

    /// Whether there was room for `rule`, whose answer matters to `to`.
    fn add(&mut self, rule: HasRule, to: &Targets) -> bool {
        if let Some(i) = self.rules.iter().position(|r| *r == rule) {
            self.to[i].add(to);
            return true;
        }
        let i = self.rules.len();
        if i >= MAX_HAS_RULES {
            return false;
        }
        match &rule.key {
            AnchorKey::Any => &mut self.any,
            AnchorKey::Tag(t) => self.tags.entry(t.clone()).or_default(),
            AnchorKey::Class(c) => self.classes.entry(c.clone()).or_default(),
            AnchorKey::Id(id) => self.ids.entry(id.clone()).or_default(),
        }
        .push(i as u32);
        self.rules.push(rule);
        self.to.push(to.clone());
        true
    }

    /// Calls `f` with the index of every rule that an element like `data` can be the anchor of.
    pub(crate) fn for_anchor(&self, data: &ElementData, mut f: impl FnMut(u32)) {
        self.any.iter().for_each(|&i| f(i));
        if !self.tags.is_empty() {
            let rules = self
                .tags
                .get(&element_local_name(data).to_ascii_lowercase());
            rules.into_iter().flatten().for_each(|&i| f(i));
        }
        if !self.classes.is_empty() {
            for c in data.classes() {
                let rules = self.classes.get(c);
                rules.into_iter().flatten().for_each(|&i| f(i));
            }
        }
        if let Some(id) = data.id() {
            let rules = self.ids.get(id);
            rules.into_iter().flatten().for_each(|&i| f(i));
        }
    }
}

/// Whether `node` matches `:has(args)`. `None` when `budget` ran out.
pub(crate) fn has_matches(
    args: &[Relative],
    doc: &Document,
    node: NodeId,
    siblings: &SiblingIndex,
    budget: &mut MatchBudget,
) -> Option<bool> {
    let data = doc.element(node)?;
    let el = ElementInfo::new(doc, node, data, siblings, None).light(node, data);
    let mut ran_out = false;
    let found = metered(budget, None, |m| {
        let found = args
            .iter()
            .any(|r| !m.exhausted.get() && has_step(&r.parts, 0, r.lead, &el, m));
        ran_out = m.exhausted.get();
        found
    });
    (!ran_out).then_some(found)
}

/// What a compound is matched against, relative to the element whose style is computed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pos {
    Own,
    Anc,
    Sib,
    /// Both an ancestor and a sibling (arguments of `:nth-child(.. of S)` in a relative position).
    Both,
}

fn mark(f: &mut Features, pos: Pos, g: impl Fn(&mut Names)) {
    match pos {
        Pos::Own => {}
        Pos::Anc => g(&mut f.anc),
        Pos::Sib => g(&mut f.sib),
        Pos::Both => {
            g(&mut f.anc);
            g(&mut f.sib);
        }
    }
}

/// Scans a complex selector whose rightmost compound is matched at `last`; the others are
/// matched against the relatives their combinator names. `to`: the subject of the whole selector,
/// as seen from what the rightmost compound is matched against.
fn scan_complex(
    parts: &[Part],
    last: Pos,
    anchor: Option<&Anchor>,
    to: &Targets,
    f: &mut Features,
) {
    let n = parts.len();
    // Where the others are is not followed.
    let elsewhere = (n > 1).then(|| to.clone().at_any_level());
    for i in 0..n {
        let to = elsewhere.as_ref().filter(|_| i + 1 < n).unwrap_or(to);
        scan_part(parts, i, last, anchor, to, f);
    }
}

/// Scans one part of a complex selector.
fn scan_part(
    parts: &[Part],
    i: usize,
    last: Pos,
    anchor: Option<&Anchor>,
    to: &Targets,
    f: &mut Features,
) {
    let (n, p) = (parts.len(), &parts[i]);
    {
        let pos = if i + 1 == n {
            last
        } else {
            match parts[i + 1].combinator {
                Combinator::Descendant
                | Combinator::Child
                | Combinator::Slotted
                | Combinator::Part => Pos::Anc,
                Combinator::NextSibling | Combinator::SubsequentSibling => Pos::Sib,
            }
        };
        if p.combinator == Combinator::Part {
            // A host says which parts of its tree the trees around it see.
            f.anc.add_attr("exportparts", &Targets::everything());
        }
        let follows = i > 0
            && matches!(
                p.combinator,
                Combinator::NextSibling | Combinator::SubsequentSibling
            );
        let anchor = if i + 1 == n { anchor } else { None };
        f.places.scan(parts, i, follows, pos, to);
        scan_compound(&p.compound, pos, anchor, to, f);
    }
}

/// What is known of the elements a compound is matched against.
#[derive(Default)]
struct Anchor {
    key: AnchorKey,
    host: bool,
}

/// `outer` describes the compound this one is an argument of (`details:not(:has(..))`).
fn scan_compound(c: &Compound, pos: Pos, outer: Option<&Anchor>, to: &Targets, f: &mut Features) {
    let anchor = {
        let host = |p: &Pseudo| matches!(p, Pseudo::Host(_) | Pseudo::HostContext(_));
        let host = outer.is_some_and(|o| o.host) || c.pseudos.iter().any(host);
        let key = if host {
            AnchorKey::Any
        } else if let Some(id) = c.ids.first() {
            AnchorKey::Id(id.clone())
        } else if let Some(class) = c.telling_class() {
            AnchorKey::Class(class.to_string())
        } else if let Some(o) = outer.filter(|o| o.key != AnchorKey::Any) {
            o.key.clone()
        } else {
            c.tag
                .as_ref()
                .map_or(AnchorKey::Any, |t| AnchorKey::Tag(t.to_ascii_lowercase()))
        };
        Anchor { key, host }
    };
    mark(f, pos, |n| {
        if !c.ids.is_empty() {
            n.ids = true;
            n.to_ids.add(to);
        }
        n.classes |= !c.classes.is_empty();
        for class in &c.classes {
            n.class_names.entry(folded(class)).or_default().add(to);
        }
        for a in &c.attrs {
            n.add_attr(&a.name, to);
        }
    });
    if c.resolves_a_prefix() {
        // An inert XML element or a prefixed attribute resolves its namespace from the `xmlns`
        // declarations on itself and its ancestors, as `:lang()` does the language.
        let to = to.clone().at_any_level();
        f.anc.add_attr("xmlns", &to);
        f.sib.add_attr("xmlns", &to);
        mark(f, pos, |n| n.add_attr("xmlns", &to));
    }
    for p in &c.pseudos {
        match p {
            Pseudo::Nth(_) | Pseudo::Only { .. } | Pseudo::Nesting => {}
            Pseudo::CustomState(_) => mark(f, pos, |n| n.add_state(States::OTHER, to)),
            Pseudo::Lang(_) => {
                // The nearest `lang` attribute at or above an element gives its language
                // (HTML §3.2.6.2), so a change to it can change the element and
                // everything below it, and the following siblings.
                let to = to.clone().at_any_level();
                for name in ["lang", "xml:lang"] {
                    f.anc.add_attr(name, &to);
                    f.sib.add_attr(name, &to);
                }
            }
            Pseudo::Heading(_) => {
                // HTML §4.3.11.1: the computed level reads `headingoffset` and `headingreset`
                // on the element and every HTML ancestor; an inert XML heading's namespace
                // reads `xmlns` declarations up the ancestors as well. A change to either
                // attribute on an ancestor changes every descendant's level, and on the
                // element itself changes what it matches (and what a sibling selector asks
                // of it).
                mark(f, pos, |n| {
                    for name in ["headingoffset", "headingreset", "xmlns"] {
                        n.add_attr(name, to);
                    }
                });
                let to = to.clone().at_any_level();
                for name in ["headingoffset", "headingreset", "xmlns"] {
                    f.anc.add_attr(name, &to);
                    f.sib.add_attr(name, &to);
                }
            }
            Pseudo::Dir(_) => {
                // As with `lang`; and the text below an element with `dir=auto` gives its.
                let to = to.clone().at_any_level();
                f.anc.add_attr("dir", &to);
                f.sib.add_attr("dir", &to);
                f.dir = true;
                f.text = true;
            }
            Pseudo::NthOf { of, .. } => {
                let inner = if pos == Pos::Own { Pos::Sib } else { Pos::Both };
                of.iter().for_each(|a| scan_complex(a, inner, None, to, f));
            }
            Pseudo::Logical(_, args) => {
                args.iter()
                    .for_each(|a| scan_complex(a, pos, Some(&anchor), to, f));
            }
            // What the host is can change its whole tree, and itself; `:host-context()` reads
            // above it.
            Pseudo::Host(args) | Pseudo::HostContext(args) => {
                // `:host(.a)` as the subject: nothing but the host.
                let to = match (p, pos) {
                    (Pseudo::Host(_), Pos::Own) => Targets::default(),
                    _ => to.clone().at_any_level(),
                };
                for a in args {
                    scan_complex(a, Pos::Anc, Some(&anchor), &to, f);
                    scan_complex(a, Pos::Own, Some(&anchor), &to, f);
                }
            }
            Pseudo::State(State::Visited | State::Never | State::Unrendered | State::Paused) => {}
            Pseudo::State(State::Open) => mark(f, pos, |n| n.add_attr("open", to)),
            Pseudo::State(State::Muted) => mark(f, pos, |n| n.add_attr("muted", to)),
            Pseudo::State(State::Empty) => {
                f.text = true;
                f.empty_sibling |= matches!(pos, Pos::Sib | Pos::Both);
            }
            Pseudo::Has(rels) => {
                // Everything the arguments name, wherever it is; and what they match
                // beyond the relatives that their combinators name.
                let (mut all, mut beyond) = (Features::default(), Features::default());
                for part in rels.iter().flat_map(|r| &r.parts) {
                    let to = Targets::default();
                    scan_compound(&part.compound, Pos::Both, None, &to, &mut all);
                    for c in own_and_beside(&part.compound) {
                        scan_compound(&c, Pos::Own, None, &to, &mut beyond);
                    }
                }
                let mut outer = beyond.anc;
                outer.add(beyond.sib);
                let mut names = all.anc;
                names.add(all.sib);
                f.text |= all.text;
                f.dir |= all.dir;
                // The text next to an anchor can change what is in it, but only below something
                // that takes its direction from its text, where any change restyles everything.
                f.form |= all.form;
                f.user_validity |= all.user_validity;
                let rule = HasRule {
                    key: anchor.key.clone(),
                    pos,
                    host: anchor.host,
                    args: rels.clone(),
                    names,
                    outer,
                    outer_places: rels
                        .iter()
                        .flat_map(|r| &r.parts)
                        .any(|p| asks_for_places_above(&p.compound)),
                    text: all.text,
                    sibling: rels.iter().any(|r| {
                        matches!(
                            r.lead,
                            Combinator::NextSibling | Combinator::SubsequentSibling
                        )
                    }),
                    subjects: subjects_of(rels),
                };
                f.global |= !f.has.add(rule, to);
            }
            Pseudo::State(State::Form(s)) => match s {
                FormState::Checked | FormState::Default | FormState::Indeterminate => {
                    f.form |= s.bit();
                    mark(f, pos, |n| n.form_state(to));
                }
                FormState::Disabled
                | FormState::Enabled
                | FormState::ReadOnly
                | FormState::ReadWrite => {
                    let below = to.clone().at_any_level();
                    for name in ["disabled", "contenteditable", "readonly"] {
                        f.anc.add_attr(name, &below);
                    }
                    mark(f, pos, |n| n.add_state(States::OTHER, to));
                }
                FormState::Validity(_, user) => {
                    f.form |= s.bit();
                    f.user_validity |= user;
                    mark(f, pos, |n| n.form_state(to));
                }
                FormState::InRange(_) => {
                    f.form |= s.bit();
                    mark(f, pos, |n| n.form_state(to));
                }
                FormState::Required | FormState::Optional => mark(f, pos, |n| {
                    n.add_attr("required", to);
                    n.add_attr("type", to);
                }),
                // The text in a `<textarea>` counts as its `value` (see `restyle`).
                FormState::PlaceholderShown => {
                    f.text = true;
                    mark(f, pos, |n| {
                        for name in ["value", "placeholder", "type"] {
                            n.add_attr(name, to);
                        }
                    });
                }
            },
            Pseudo::State(s) => mark(f, pos, |n| n.add_state(s.changes_with(), to)),
        }
    }
}

impl Selector {
    /// A scope boundary changes rule membership throughout its subtree,
    /// even when the changed name is in the rightmost compound.
    pub(crate) fn scan_boundary(&self, f: &mut Features) {
        scan_complex(&self.parts, Pos::Anc, None, &Targets::everything(), f);
    }

    /// Adds what this selector depends on to `f`.
    pub(crate) fn scan_features(&self, f: &mut Features) {
        if let [only] = &self.parts[..]
            && only.compound.pseudos.is_empty()
            && !only.compound.resolves_a_prefix()
        {
            // Only about the element itself.
            return;
        }
        let to = Targets::of(&self.parts);
        for (i, to) in to.iter().enumerate() {
            scan_part(&self.parts, i, Pos::Own, None, to, f);
        }
    }
}

/// Parses the relative selector list of `:has()`; `pos` is just after the `(`. Consumes the
/// closing `)`. Not forgiving: one invalid argument (empty, `:has(>)`, a pseudo-element, a
/// nested `:has()`, ...) invalidates the whole pseudo-class.
fn parse_has_list(
    toks: &[Token],
    pos: &mut usize,
    depth: usize,
    nodes: &mut usize,
    ns: &Namespaces,
) -> Result<Vec<Relative>, String> {
    let end = closing_paren(toks, *pos).ok_or_else(|| String::from("unclosed `(`"))?;
    let inner = &toks[*pos..end];
    let mut pieces: Vec<&[Token]> = Vec::new();
    let (mut paren, mut start) = (0usize, 0usize);
    for (i, t) in inner.iter().enumerate() {
        match t {
            Token::LParen | Token::Function(_) => paren += 1,
            Token::RParen => paren = paren.saturating_sub(1),
            Token::Comma if paren == 0 => {
                pieces.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&inner[start..]);
    let mut out = Vec::new();
    for piece in pieces {
        let mut piece = trim_ws_slice(piece);
        let lead = match piece.first() {
            Some(Token::Delim('>')) => Some(Combinator::Child),
            Some(Token::Delim('+')) => Some(Combinator::NextSibling),
            Some(Token::Delim('~')) => Some(Combinator::SubsequentSibling),
            _ => None,
        };
        if lead.is_some() {
            piece = trim_ws_slice(&piece[1..]);
        }
        if piece.is_empty() {
            return Err("expected a selector".into());
        }
        let (parts, _) = parse_complex_parts(piece, depth, nodes, ns)?;
        if complex_contains_has(&parts) {
            return Err("`:has()` cannot be nested inside `:has()`".into());
        }
        out.push(Relative {
            lead: lead.unwrap_or(Combinator::Descendant),
            parts,
        });
    }
    *pos = end + 1;
    Ok(out)
}

/// Parses the comma-separated language ranges of `:lang()` (Selectors 4 §3.3: identifiers or
/// strings); `pos` is just after the `(`. Consumes the closing `)`. The list is unforgiving,
/// as in Selectors 4: one missing or invalid range fails the whole pseudo-class. Each range
/// counts as a selector node, so [`MAX_SELECTOR_NODES`] bounds the list.
fn parse_lang_list(
    toks: &[Token],
    pos: &mut usize,
    nodes: &mut usize,
) -> Result<Vec<String>, String> {
    let end = closing_paren(toks, *pos).ok_or_else(|| String::from("unclosed `(`"))?;
    let inner = &toks[*pos..end];
    let mut ranges = Vec::new();
    let mut i = 0;
    loop {
        i = skip_ws_at(inner, i);
        let range = match inner.get(i) {
            Some(Token::Ident(v) | Token::String(v)) => v.clone(),
            _ => return Err(String::from("expected a language range")),
        };
        ranges.push(range);
        *nodes += 1;
        if *nodes > MAX_SELECTOR_NODES {
            return Err("selector too complex".into());
        }
        i = skip_ws_at(inner, i + 1);
        match inner.get(i) {
            None => break,
            Some(Token::Comma) => i += 1,
            Some(_) => return Err(String::from("expected `,` between language ranges")),
        }
    }
    *pos = end + 1;
    Ok(ranges)
}

/// Parses the comma-separated integer levels of `:heading()` (Selectors 5 §8); `pos` is just
/// after the `(`. Consumes the closing `)`. Every level must be a number token whose type flag
/// is "integer" (so decimals, exponents, identifiers, `an+b` forms, `calc()` and `var()` are
/// invalid), and the list must not be empty. Each level counts as a selector node against
/// [`MAX_SELECTOR_NODES`].
fn parse_heading_levels(
    toks: &[Token],
    pos: &mut usize,
    nodes: &mut usize,
) -> Result<Vec<i64>, String> {
    let end = closing_paren(toks, *pos).ok_or_else(|| String::from("unclosed `(`"))?;
    let inner = &toks[*pos..end];
    let mut levels = Vec::new();
    let mut i = 0;
    loop {
        i = skip_ws_at(inner, i);
        let level = match inner.get(i) {
            Some(&Token::Number { value, is_int }) => int_value(value, is_int)
                .ok_or_else(|| String::from("expected an integer heading level"))?,
            _ => return Err(String::from("expected an integer heading level")),
        };
        levels.push(level);
        *nodes += 1;
        if *nodes > MAX_SELECTOR_NODES {
            return Err("selector too complex".into());
        }
        i = skip_ws_at(inner, i + 1);
        match inner.get(i) {
            None => break,
            Some(Token::Comma) => i += 1,
            Some(_) => return Err(String::from("expected `,` between heading levels")),
        }
    }
    *pos = end + 1;
    Ok(levels)
}

/// The index of the first non-whitespace token at or after `i` in `toks`.
fn skip_ws_at(toks: &[Token], mut i: usize) -> usize {
    while toks.get(i) == Some(&Token::Whitespace) {
        i += 1;
    }
    i
}

/// Parses the argument of an `:nth-*()` pseudo-class; `pos` is just after the `(`.
/// Consumes the closing `)`.
fn parse_nth_arg(
    toks: &[Token],
    pos: &mut usize,
    from_end: bool,
    of_type: bool,
    depth: usize,
    nodes: &mut usize,
    ns: &Namespaces,
) -> Result<Pseudo, String> {
    let mut paren = 0usize;
    let mut end = None;
    for (i, t) in toks.iter().enumerate().skip(*pos) {
        match t {
            Token::LParen | Token::Function(_) => paren += 1,
            Token::RParen if paren == 0 => {
                end = Some(i);
                break;
            }
            Token::RParen => paren -= 1,
            _ => {}
        }
    }
    let end = end.ok_or_else(|| String::from("unclosed `(`"))?;
    let arg_start = *pos;
    let of_at = toks[arg_start..end]
        .iter()
        .position(|t| matches!(t, Token::Ident(s) if s.eq_ignore_ascii_case("of")))
        .map(|i| arg_start + i);
    if let Some(of_at) = of_at {
        if of_type {
            return Err("`of S` is only valid for :nth-child() and :nth-last-child()".into());
        }
        if depth >= MAX_NESTING {
            return Err(format!("`of S` nested deeper than {MAX_NESTING} levels"));
        }
        let (a, b) = parse_an_plus_b(&toks[arg_start..of_at])
            .ok_or_else(|| String::from("invalid an+b expression"))?;
        let mut p = of_at + 1;
        // S is a list of complex selectors, parsed like the unforgiving `:not()` list (one
        // invalid selector, or an empty one, invalidates the whole selector). The list stops
        // at the closing `)` of the function, which must be the one at `end`.
        let of = parse_logical_list(toks, &mut p, depth + 1, nodes, ns, false, false)?;
        if p != end + 1 {
            return Err("unbalanced parentheses in `of S`".into());
        }
        *pos = p;
        return Ok(Pseudo::NthOf {
            nth: Nth {
                a,
                b,
                from_end,
                of_type: false,
            },
            of,
        });
    }
    let arg = &toks[arg_start..end];
    *pos = end + 1;
    let (a, b) = parse_an_plus_b(arg).ok_or_else(|| String::from("invalid an+b expression"))?;
    Ok(Pseudo::Nth(Nth {
        a,
        b,
        from_end,
        of_type,
    }))
}

/// Saturating conversion of a token's integer value.
fn int_value(value: f64, is_int: bool) -> Option<i64> {
    // `as` saturates for out-of-range values; the tokenizer never produces NaN.
    is_int.then_some(value as i64)
}

/// The CSS Syntax `an+b` microsyntax. Returns `(a, b)`.
pub(crate) fn parse_an_plus_b(arg: &[Token]) -> Option<(i64, i64)> {
    let t = trim_ws_slice(arg);
    // `a` and the text of the `n...` part, then the tokens after that part.
    let (a, rest, tail) = match t.first()? {
        Token::Number { value, is_int } => {
            return (t.len() == 1).then_some((0, int_value(*value, *is_int)?));
        }
        Token::Ident(s) => {
            let s = s.to_ascii_lowercase();
            match s.as_str() {
                "odd" if t.len() == 1 => return Some((2, 1)),
                "even" if t.len() == 1 => return Some((2, 0)),
                _ => {}
            }
            let (a, rest) = match s.strip_prefix('-') {
                Some(r) => (-1, r.to_string()),
                None => (1, s),
            };
            (a, rest, &t[1..])
        }
        Token::Delim('+') => match t.get(1)? {
            // `+n`: the `n` must follow the sign without whitespace.
            Token::Ident(s) if !s.starts_with('-') => (1, s.to_ascii_lowercase(), &t[2..]),
            _ => return None,
        },
        Token::Dimension {
            value,
            is_int,
            unit,
        } => (
            int_value(*value, *is_int)?,
            unit.to_ascii_lowercase(),
            &t[1..],
        ),
        _ => return None,
    };
    // `rest` is `n`, `n-<digits>` or `n-`.
    let rest = rest.strip_prefix('n')?;
    if rest.is_empty() {
        return parse_b_tail(tail).map(|b| (a, b));
    }
    let digits = rest.strip_prefix('-')?;
    if digits.is_empty() {
        // `n-` followed by a signless integer.
        return match skip_ws_slice(tail) {
            [Token::Number { value, is_int }] if *value >= 0.0 => {
                Some((a, int_value(*value, *is_int)?.checked_neg()?))
            }
            _ => None,
        };
    }
    if !tail.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Saturate absurdly long digit strings instead of failing.
    let b = digits.parse::<i64>().unwrap_or(i64::MAX);
    Some((a, -b))
}

fn skip_ws_slice(mut t: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = t {
        t = rest;
    }
    t
}

fn trim_ws_slice(mut t: &[Token]) -> &[Token] {
    t = skip_ws_slice(t);
    while let [rest @ .., Token::Whitespace] = t {
        t = rest;
    }
    t
}

/// What may follow `an` after the `n`: nothing, a signed integer, or a sign and an integer.
fn parse_b_tail(tail: &[Token]) -> Option<i64> {
    let has_ws = tail.first() == Some(&Token::Whitespace);
    match skip_ws_slice(tail) {
        [] => Some(0),
        // A signed integer. The tokenizer drops the sign of a positive number, so a positive
        // one is only accepted when nothing separates it from the `n` (where it must have
        // carried a sign, or it would have been part of the identifier).
        [Token::Number { value, is_int }] if !has_ws || value.is_sign_negative() => {
            int_value(*value, *is_int)
        }
        [Token::Delim(sign @ ('+' | '-')), rest @ ..] => match skip_ws_slice(rest) {
            [Token::Number { value, is_int }] if *value >= 0.0 => {
                let v = int_value(*value, *is_int)?;
                if *sign == '-' {
                    v.checked_neg()
                } else {
                    Some(v)
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn skip_ws(toks: &[Token], pos: &mut usize) -> bool {
    let start = *pos;
    while matches!(toks.get(*pos), Some(Token::Whitespace)) {
        *pos += 1;
    }
    *pos > start
}

/// Parses an attribute selector; `pos` is just after `[`. The name is `[ns|a]`, `[*|a]`,
/// `[|a]` or `[a]`; an unknown `@namespace` prefix is an error. The default namespace
/// never applies to attributes, so `[a]` and `[|a]` are both in no namespace.
fn parse_attribute(
    toks: &[Token],
    pos: &mut usize,
    ns: &Namespaces,
) -> Result<AttrSelector, String> {
    skip_ws(toks, pos);
    let (namespace, name) = match (toks.get(*pos), toks.get(*pos + 1), toks.get(*pos + 2)) {
        // `[ns|a]`; `[a|=v]` has `=` for the third token and is the `|=` operator below.
        (Some(Token::Ident(prefix)), Some(Token::Delim('|')), Some(Token::Ident(local))) => {
            let constraint = ns.prefixed(prefix)?;
            *pos += 3;
            (constraint, local.to_ascii_lowercase())
        }
        (Some(Token::Delim('*')), Some(Token::Delim('|')), Some(Token::Ident(local))) => {
            *pos += 3;
            (NsConstraint::Any, local.to_ascii_lowercase())
        }
        (Some(Token::Delim('|')), Some(Token::Ident(local)), _) => {
            *pos += 2;
            (NsConstraint::None, local.to_ascii_lowercase())
        }
        (Some(Token::Ident(local)), _, _) => {
            *pos += 1;
            (NsConstraint::None, local.to_ascii_lowercase())
        }
        _ => return Err("expected attribute name".into()),
    };
    skip_ws(toks, pos);
    let wrap: fn(String) -> AttrOp = match toks.get(*pos) {
        Some(Token::RBracket) => {
            *pos += 1;
            return Ok(AttrSelector {
                name,
                namespace,
                op: AttrOp::Exists,
                case_insensitive: false,
            });
        }
        Some(Token::Delim('=')) => {
            *pos += 1;
            AttrOp::Equals
        }
        Some(Token::Delim(c @ ('~' | '|' | '^' | '$' | '*')))
            if toks.get(*pos + 1) == Some(&Token::Delim('=')) =>
        {
            let op = match c {
                '~' => AttrOp::Includes,
                '|' => AttrOp::DashMatch,
                '^' => AttrOp::Prefix,
                '$' => AttrOp::Suffix,
                _ => AttrOp::Substring,
            };
            *pos += 2;
            op
        }
        _ => return Err("unsupported attribute selector operator".into()),
    };
    skip_ws(toks, pos);
    let value = match toks.get(*pos) {
        Some(Token::Ident(v) | Token::String(v)) => v.clone(),
        _ => return Err("expected attribute value".into()),
    };
    *pos += 1;
    skip_ws(toks, pos);
    let mut case_insensitive = false;
    if let Some(Token::Ident(flag)) = toks.get(*pos) {
        case_insensitive = match flag.as_str() {
            "i" | "I" => true,
            "s" | "S" => false,
            _ => return Err(format!("unknown attribute selector flag `{flag}`")),
        };
        *pos += 1;
        skip_ws(toks, pos);
    }
    if toks.get(*pos) != Some(&Token::RBracket) {
        return Err("unsupported attribute selector (garbage after value)".into());
    }
    *pos += 1;
    Ok(AttrSelector {
        name,
        namespace,
        op: wrap(value),
        case_insensitive,
    })
}

fn add_spec(a: Specificity, b: Specificity) -> Specificity {
    (
        a.0.saturating_add(b.0),
        a.1.saturating_add(b.1),
        a.2.saturating_add(b.2),
    )
}

fn compound_specificity(c: &Compound) -> Specificity {
    let mut s = (
        c.ids.len() as u32,
        (c.classes.len() + c.attrs.len()) as u32 + u32::from(c.root) + u32::from(c.scope == 1),
        u32::from(c.tag.is_some()),
    );
    for p in &c.pseudos {
        let extra = match p {
            Pseudo::Nth(_)
            | Pseudo::Only { .. }
            | Pseudo::State(_)
            | Pseudo::CustomState(_)
            | Pseudo::Lang(_)
            | Pseudo::Dir(_)
            | Pseudo::Heading(_) => (0, 1, 0),
            // Replaced before the selector is used (see `Pseudo::Nesting`).
            Pseudo::Nesting => (0, 0, 0),
            // The pseudo-class itself plus the most specific selector of S (Selectors 4).
            Pseudo::NthOf { of, .. } => add_spec(
                (0, 1, 0),
                of.iter().map(|c| specificity(c)).max().unwrap_or((0, 0, 0)),
            ),
            Pseudo::Logical(Logical::Where, _) => (0, 0, 0),
            // The pseudo-class itself plus its argument (CSS Scoping 1 §3.2.1).
            Pseudo::Host(args) | Pseudo::HostContext(args) => add_spec(
                (0, 1, 0),
                args.iter()
                    .map(|c| specificity(c))
                    .max()
                    .unwrap_or((0, 0, 0)),
            ),
            Pseudo::Logical(_, args) => args
                .iter()
                .map(|c| specificity(c))
                .max()
                .unwrap_or((0, 0, 0)),
            // The most specific argument, like `:is()` (the leading combinator adds nothing).
            Pseudo::Has(rels) => rels
                .iter()
                .map(|r| specificity(&r.parts))
                .max()
                .unwrap_or((0, 0, 0)),
        };
        s = add_spec(s, extra);
    }
    s
}

fn specificity(parts: &[Part]) -> Specificity {
    parts.iter().fold((0, 0, 0), |s, p| {
        add_spec(s, compound_specificity(&p.compound))
    })
}

/// Parses compounds joined by combinators; stops before a top-level pseudo-element colon and
/// returns the position there. `depth` is 0 for a top-level selector and the nesting level
/// inside logical pseudo-classes, where the whole slice must be consumed.
fn parse_complex_parts(
    toks: &[Token],
    depth: usize,
    nodes: &mut usize,
    ns: &Namespaces,
) -> Result<(Complex, usize), String> {
    let mut pos = 0;
    let mut parts = vec![Part {
        combinator: Combinator::Descendant,
        compound: parse_compound(toks, &mut pos, depth, nodes, ns)?,
    }];
    while pos < toks.len() && toks[pos] != Token::Colon {
        if parts.last().is_some_and(|p| p.compound.is_unrendered()) {
            return Err("a pseudo-element must end the selector".into());
        }
        let ws = skip_ws(toks, &mut pos);
        let explicit = match toks.get(pos) {
            Some(Token::Delim('>')) => Some(Combinator::Child),
            Some(Token::Delim('+')) => Some(Combinator::NextSibling),
            Some(Token::Delim('~')) => Some(Combinator::SubsequentSibling),
            _ => None,
        };
        let combinator = if let Some(c) = explicit {
            pos += 1;
            skip_ws(toks, &mut pos);
            c
        } else if ws {
            Combinator::Descendant
        } else {
            return Err("unexpected token in selector".into());
        };
        if parts.len() >= MAX_COMPOUNDS {
            return Err("selector too complex".into());
        }
        parts.push(Part {
            combinator,
            compound: parse_compound(toks, &mut pos, depth, nodes, ns)?,
        });
    }
    if depth > 0 && pos < toks.len() {
        return Err("unexpected token in selector".into());
    }
    Ok((parts, pos))
}

fn parse_complex(toks: &[Token], ns: &Namespaces) -> Result<Selector, String> {
    parse_complex_counted(toks, Nesting::Top, ns).map(|(s, _)| s)
}

/// How the nesting selector `&` is resolved in a complex selector.
#[derive(Clone, Copy)]
enum Nesting<'a> {
    /// A top-level selector: `&` is `:root`.
    Top,
    /// A nested style rule (CSS Nesting 1 §3): a leading combinator or the absence of `&`
    /// makes it relative to `&`, and `&` becomes `:is(<parent>)`.
    Parent(&'a NestParent),
    /// A scoped rule or `@scope` prelude (CSS Cascade 6 §2.5): `&` behaves like
    /// `:where(:scope)` (specificity zero, matching the scoping root) and a leading
    /// combinator or the absence of `:scope`/`&` makes it relative to the scoping root.
    Scoped,
}

/// Parses one complex selector. `nesting` decides what `&` stands for and whether the
/// selector is relative. Also returns the number of compounds the expansion of `&` added
/// beyond the source.
fn parse_complex_counted(
    toks: &[Token],
    nesting: Nesting<'_>,
    ns: &Namespaces,
) -> Result<(Selector, usize), String> {
    let mut pos = 0;
    skip_ws(toks, &mut pos);
    let mut end = toks.len();
    while end > pos && matches!(toks[end - 1], Token::Whitespace) {
        end -= 1;
    }
    let mut toks = &toks[pos..end];
    if toks.is_empty() {
        return Err("empty selector".into());
    }
    let is_parent = matches!(nesting, Nesting::Parent(_));
    let lead = match toks.first() {
        Some(Token::Delim('>')) if is_parent => Some(Combinator::Child),
        Some(Token::Delim('+')) if is_parent => Some(Combinator::NextSibling),
        Some(Token::Delim('~')) if is_parent => Some(Combinator::SubsequentSibling),
        _ => None,
    };
    if lead.is_some() {
        toks = trim_ws_slice(&toks[1..]);
        if toks.is_empty() {
            return Err("expected a selector after the combinator".into());
        }
    }
    let mut nodes = 0usize;
    let (mut parts, mut pos) = parse_complex_parts(toks, 0, &mut nodes, ns)?;
    let mut pseudo_element = None;
    let mut highlight_name = None;
    let mut part = Vec::new();
    if let Some(combinator) = tree_pseudo_at(toks, pos) {
        pos += 3;
        let compound = if combinator == Combinator::Slotted {
            let mut arg = parse_compound_arg(toks, &mut pos, 1, &mut nodes, ns)?;
            arg.remove(0).compound
        } else {
            part = parse_part_names(toks, &mut pos)?;
            // Pseudo-classes of the part itself: `::part(label):hover`.
            if pos < toks.len() && pseudo_element_at(toks, pos).is_none() {
                let start = pos;
                let c = parse_compound(toks, &mut pos, 0, &mut nodes, ns)?;
                let simple = matches!(toks[start], Token::Colon)
                    && c.ids.is_empty()
                    && c.classes.is_empty()
                    && c.attrs.is_empty()
                    && !c.root
                    && c.scope == 0
                    && c.pseudos.iter().all(|p| {
                        matches!(p, Pseudo::State(s) if *s != State::Empty)
                            || matches!(p, Pseudo::CustomState(_))
                    });
                if !simple {
                    return Err("unsupported selector after `::part()`".into());
                }
                c
            } else {
                Compound::default()
            }
        };
        if parts.len() >= MAX_COMPOUNDS {
            return Err("selector too complex".into());
        }
        parts.push(Part {
            combinator,
            compound,
        });
        let after = pseudo_element_at(toks, pos).map(|(p, _)| p);
        if pos < toks.len()
            && !matches!(after, Some(PseudoElement::Before | PseudoElement::After))
            && !(combinator == Combinator::Part && after.is_some())
        {
            return Err("unsupported selector after `::slotted()` or `::part()`".into());
        }
    }
    if toks.get(pos) == Some(&Token::Colon) {
        let Some((pe, len)) = pseudo_element_at(toks, pos) else {
            return Err("unsupported pseudo-element".into());
        };
        if matches!(pe, PseudoElement::Highlight(_))
            && let Token::Ident(name) = &toks[skip_ws_at(toks, pos + 3)]
        {
            highlight_name = Some(std::sync::Arc::from(name.as_str()));
        }
        pos += len;
        // Nothing but a few states may follow, so whatever the forgiving `:is()` and `:where()`
        // hold is dropped: `p::after:where(.x)` is `p::after:where()`, which selects nothing.
        while let (Some(Token::Colon), Some(Token::Function(name))) =
            (toks.get(pos), toks.get(pos + 1))
            && (name.eq_ignore_ascii_case("is") || name.eq_ignore_ascii_case("where"))
        {
            let (end, closed) = crate::parser::skip_block(toks, pos + 1);
            if !closed {
                break;
            }
            pos = end;
            if let Some(last) = parts.last_mut() {
                last.compound.pseudos.push(Pseudo::State(State::Never));
            }
        }
        // User action pseudo-classes may follow a pseudo-element (Selectors 4 §3.6.4). Only
        // `::file-selector-button` currently accepts them; they are matched against the
        // originating input's state, since the button is drawn inside the input's box.
        if pe == PseudoElement::FileSelectorButton {
            while let (Some(Token::Colon), Some(Token::Ident(name))) =
                (toks.get(pos), toks.get(pos + 1))
            {
                let state = match name.to_ascii_lowercase().as_str() {
                    "hover" => State::Hover,
                    "active" => State::Active,
                    "focus" => State::Focus,
                    "focus-visible" => State::FocusVisible,
                    "focus-within" => State::FocusWithin,
                    _ => break,
                };
                if let Some(last) = parts.last_mut() {
                    last.compound.pseudos.push(Pseudo::State(state));
                }
                pos += 2;
            }
        }
        if pos < toks.len() {
            return Err("a pseudo-element must end the selector".into());
        }
        pseudo_element = Some(pe);
    }
    let mut added = 0;
    match nesting {
        Nesting::Top => resolve_complex(&mut parts, &Repl::Root),
        Nesting::Scoped => resolve_complex(&mut parts, &Repl::Scope),
        Nesting::Parent(np) => {
            if lead.is_some() || !parts.iter().any(|p| count_nesting(&p.compound) > 0) {
                // Relative selector: `& ` (or `& <lead> `) in front.
                parts[0].combinator = lead.unwrap_or(Combinator::Descendant);
                parts.insert(
                    0,
                    Part {
                        combinator: Combinator::Descendant,
                        compound: Compound {
                            pseudos: vec![Pseudo::Nesting],
                            ..Compound::default()
                        },
                    },
                );
                nodes += 1;
            }
            let k: usize = parts.iter().map(|p| count_nesting(&p.compound)).sum();
            added = k.saturating_mul(np.nodes);
            if nodes.saturating_add(added) > MAX_SELECTOR_NODES || parts.len() > MAX_COMPOUNDS {
                return Err("selector too complex".into());
            }
            let lone = |c: &Compound| {
                c.pseudos == [Pseudo::Nesting]
                    && c.tag.is_none()
                    && c.ids.is_empty()
                    && c.classes.is_empty()
                    && c.attrs.is_empty()
                    && !c.root
            };
            if let [single] = np.amp.as_slice()
                && lone(&parts[0].compound)
            {
                // A leading lone `&` over a single parent selector is that selector itself
                // (`:is(P) C` and `P C` match alike and have the same specificity), which
                // keeps chains of nested rules flat.
                if single.len() - 1 + parts.len() > MAX_COMPOUNDS {
                    return Err("selector too complex".into());
                }
                added = added.saturating_sub(np.nodes);
                let rest = parts.split_off(1);
                parts = single.clone();
                parts.extend(rest);
                // The inlined parent has no `&` of its own left to resolve; the rest does.
                let first = single.len();
                resolve_complex(&mut parts[first..], &Repl::Parent(&np.amp));
            } else {
                resolve_complex(&mut parts, &Repl::Parent(&np.amp));
            }
        }
    }
    if complex_depth(&parts) > MAX_NESTING {
        return Err(format!(
            "`&` nested deeper than {MAX_NESTING} levels of `:is()`"
        ));
    }
    let mut specificity = specificity(&parts);
    let elements = u32::from(pseudo_element.is_some())
        + u32::from(parts.last().is_some_and(|p| p.combinator.crosses_trees()));
    specificity = add_spec(specificity, (0, 0, elements));
    let ancestor_hashes = ancestor_hashes(&parts);
    Ok((
        Selector {
            parts,
            specificity,
            pseudo_element,
            highlight_name,
            part,
            ancestor_hashes,
        },
        added,
    ))
}

/// What `&` is replaced with.
enum Repl<'a> {
    /// A top-level rule: `:root`.
    Root,
    /// A nested rule: `:is(<list>)`.
    Parent(&'a [Complex]),
    /// A scoped rule or prelude: `:where(:scope)` (specificity zero, matching the root).
    Scope,
}

/// Number of `&` in `c`, also inside its logical and `:has()` arguments.
fn count_nesting(c: &Compound) -> usize {
    let complex = |x: &Complex| x.iter().map(|p| count_nesting(&p.compound)).sum::<usize>();
    c.pseudos
        .iter()
        .map(|p| match p {
            Pseudo::Nesting => 1,
            Pseudo::Logical(_, args) | Pseudo::Host(args) | Pseudo::HostContext(args) => {
                args.iter().map(complex).sum()
            }
            Pseudo::NthOf { of, .. } => of.iter().map(complex).sum(),
            Pseudo::Has(rels) => rels.iter().map(|r| complex(&r.parts)).sum(),
            Pseudo::Nth(_)
            | Pseudo::Only { .. }
            | Pseudo::State(_)
            | Pseudo::CustomState(_)
            | Pseudo::Lang(_)
            | Pseudo::Dir(_)
            | Pseudo::Heading(_) => 0,
        })
        .sum()
}

fn resolve_complex(parts: &mut [Part], repl: &Repl<'_>) {
    for p in parts {
        resolve_compound(&mut p.compound, repl);
    }
}

fn resolve_compound(c: &mut Compound, repl: &Repl<'_>) {
    if c.pseudos.is_empty() {
        return;
    }
    let old = std::mem::take(&mut c.pseudos);
    for mut p in old {
        match &mut p {
            Pseudo::Nesting => {
                match repl {
                    Repl::Root => c.root = true,
                    Repl::Parent(list) => {
                        c.pseudos.push(Pseudo::Logical(Logical::Is, list.to_vec()));
                    }
                    Repl::Scope => {
                        if c.scope == 0 {
                            c.scope = 2;
                        }
                    }
                }
                continue;
            }
            Pseudo::Logical(_, args) | Pseudo::Host(args) | Pseudo::HostContext(args) => {
                args.iter_mut().for_each(|a| resolve_complex(a, repl));
            }
            Pseudo::NthOf { of, .. } => of.iter_mut().for_each(|a| resolve_complex(a, repl)),
            Pseudo::Has(rels) => rels
                .iter_mut()
                .for_each(|r| resolve_complex(&mut r.parts, repl)),
            Pseudo::Nth(_)
            | Pseudo::Only { .. }
            | Pseudo::State(_)
            | Pseudo::CustomState(_)
            | Pseudo::Lang(_)
            | Pseudo::Dir(_)
            | Pseudo::Heading(_) => {}
        }
        c.pseudos.push(p);
    }
}

/// Logical-pseudo nesting depth of a complex selector (0 without any).
fn complex_depth(parts: &[Part]) -> usize {
    parts
        .iter()
        .flat_map(|p| p.compound.pseudos.iter())
        .map(|p| match p {
            Pseudo::Logical(_, args) | Pseudo::Host(args) | Pseudo::HostContext(args) => {
                1 + args.iter().map(|x| complex_depth(x)).max().unwrap_or(0)
            }
            Pseudo::NthOf { of, .. } => 1 + of.iter().map(|x| complex_depth(x)).max().unwrap_or(0),
            Pseudo::Has(rels) => {
                1 + rels
                    .iter()
                    .map(|r| complex_depth(&r.parts))
                    .max()
                    .unwrap_or(0)
            }
            Pseudo::Nth(_)
            | Pseudo::Only { .. }
            | Pseudo::State(_)
            | Pseudo::CustomState(_)
            | Pseudo::Lang(_)
            | Pseudo::Dir(_)
            | Pseudo::Heading(_)
            | Pseudo::Nesting => 0,
        })
        .max()
        .unwrap_or(0)
}

/// Compounds in `parts`, counting those inside pseudo-class arguments.
fn complex_nodes(parts: &[Part]) -> usize {
    parts
        .iter()
        .map(|p| {
            1 + p
                .compound
                .pseudos
                .iter()
                .map(|q| match q {
                    Pseudo::Logical(_, args) | Pseudo::Host(args) | Pseudo::HostContext(args) => {
                        args.iter().map(|x| complex_nodes(x)).sum()
                    }
                    Pseudo::NthOf { of, .. } => of.iter().map(|x| complex_nodes(x)).sum(),
                    Pseudo::Has(rels) => rels.iter().map(|r| complex_nodes(&r.parts)).sum(),
                    Pseudo::Lang(ranges) => ranges.len(),
                    Pseudo::Heading(levels) => levels.len().max(1),
                    Pseudo::CustomState(_) => 1,
                    Pseudo::Nth(_)
                    | Pseudo::Only { .. }
                    | Pseudo::State(_)
                    | Pseudo::Dir(_)
                    | Pseudo::Nesting => 0,
                })
                .sum::<usize>()
        })
        .sum()
}

/// The parent of a nested rule (CSS Nesting 1 §3): what `&` stands for, `:is(<parent list>)`.
/// Parent selectors that end in a pseudo-element cannot be represented by `&` (it matches
/// nothing for them), so they are left out of the list.
#[derive(Debug)]
pub(crate) struct NestParent {
    /// The complex selectors of the parent that `&` can match.
    amp: Vec<Complex>,
    /// Compounds of `amp` (the cost of one `&`).
    nodes: usize,
    /// The parent's own selectors.
    own: Vec<Selector>,
}

impl NestParent {
    pub(crate) fn new(own: &[Selector]) -> Self {
        let amp: Vec<Complex> = own
            .iter()
            .filter(|s| s.pseudo_element.is_none() && s.crosses().is_none())
            .map(|s| s.parts.clone())
            .collect();
        let nodes = amp.iter().map(|c| complex_nodes(c)).sum();
        NestParent {
            amp,
            nodes,
            own: own.to_vec(),
        }
    }

    /// Parses the selector list of a nested rule (relative forms and `&` allowed; one invalid
    /// selector invalidates the list). Also returns the compounds the expansion of `&` added
    /// beyond the source, for the stylesheet's budget.
    pub(crate) fn parse_list(
        &self,
        prelude: &[Token],
        ns: &Namespaces,
    ) -> Result<(Vec<Selector>, usize), String> {
        let mut out = Vec::new();
        let mut added = 0usize;
        for piece in split_commas(prelude) {
            let (s, a) = parse_complex_counted(piece, Nesting::Parent(self), ns)?;
            added = added.saturating_add(a);
            out.push(s);
        }
        Ok((out, added))
    }

    /// The selectors for declarations that follow nested rules (CSSNestedDeclarations): as
    /// `& { ... }`, i.e. `:is(<parent list>)` with the specificity of its most specific
    /// selector. A parent with a pseudo-element selector cannot be matched by `&`, so its own
    /// selectors are used as they are.
    pub(crate) fn declaration_selectors(&self) -> Vec<Selector> {
        if self.own.len() == 1
            || self
                .own
                .iter()
                .any(|s| s.pseudo_element.is_some() || s.crosses().is_some())
        {
            return self.own.clone();
        }
        let parts = vec![Part {
            combinator: Combinator::Descendant,
            compound: Compound {
                pseudos: vec![Pseudo::Logical(Logical::Is, self.amp.clone())],
                ..Compound::default()
            },
        }];
        let specificity = specificity(&parts);
        vec![Selector {
            parts,
            specificity,
            pseudo_element: None,
            highlight_name: None,
            part: Vec::new(),
            ancestor_hashes: Vec::new(),
        }]
    }
}

/// The selector for declarations directly inside an `@scope` block (CSS Cascade 6 §3.5.6):
/// `:where(:scope)`, matching the scoping root with zero specificity.
pub(crate) fn scope_declaration_selector() -> Selector {
    let parts = vec![Part {
        combinator: Combinator::Descendant,
        compound: Compound {
            scope: 2,
            ..Compound::default()
        },
    }];
    let specificity = specificity(&parts);
    let ancestor_hashes = ancestor_hashes(&parts);
    Selector {
        parts,
        specificity,
        pseudo_element: None,
        highlight_name: None,
        part: Vec::new(),
        ancestor_hashes,
    }
}

/// Parses a nested style-rule selector list against an arbitrary parent (`*`), for the CSSOM
/// when the parent selector is not known. Returns whether it is valid.
pub(crate) fn parse_nested_selector_list_syntax(
    prelude: &[Token],
    ns: &Namespaces,
) -> Result<Vec<Selector>, String> {
    let Ok(own) = parse_complex(&[Token::Delim('*')], ns) else {
        return Err("invalid universal selector".into());
    };
    let parent = NestParent::new(&[own]);
    parent.parse_list(prelude, ns).map(|(s, _)| s)
}

/// Splits `prelude` at the commas outside parentheses and brackets.
fn split_commas(prelude: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, t) in prelude.iter().enumerate() {
        match t {
            Token::LParen | Token::Function(_) | Token::LBracket => depth += 1,
            Token::RParen | Token::RBracket => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                out.push(&prelude[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&prelude[start..]);
    out
}

/// Bloom-filter hashes required of the ancestors by `parts`. A compound is a guaranteed
/// ancestor of the subject when it is reached through a descendant or child combinator
/// (its own ancestors are then ancestors of the subject too, even across `+`/`~`); a
/// compound left of `+`/`~` is a sibling and says nothing about the ancestors.
/// The compounds nearest the subject come first: they tend to be the most selective.
fn ancestor_hashes(parts: &[Part]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    'outer: for i in (1..parts.len()).rev() {
        if !matches!(
            parts[i].combinator,
            Combinator::Descendant | Combinator::Child
        ) {
            continue;
        }
        let c = &parts[i - 1].compound;
        let features = c
            .ids
            .iter()
            .map(|id| feature_hash(Feature::Id, id))
            .chain(c.classes.iter().map(|cl| feature_hash(Feature::Class, cl)))
            .chain(c.tag.iter().map(|t| feature_hash(Feature::Tag, t)))
            .chain(c.attrs.iter().map(|a| feature_hash(Feature::Attr, &a.name)));
        for h in features {
            if out.len() >= MAX_ANCESTOR_HASHES {
                break 'outer;
            }
            if !out.contains(&h) {
                out.push(h);
            }
        }
    }
    out
}

/// Whether `:scope` occurs anywhere in `c`, also inside logical and `of S` arguments.
pub(crate) fn compound_contains_scope(c: &Compound) -> bool {
    c.scope != 0
        || c.pseudos.iter().any(|p| match p {
            Pseudo::Logical(_, args)
            | Pseudo::NthOf { of: args, .. }
            | Pseudo::Host(args)
            | Pseudo::HostContext(args) => args.iter().any(|a| complex_contains_scope(a)),
            Pseudo::Has(rels) => rels.iter().any(|r| complex_contains_scope(&r.parts)),
            Pseudo::Nth(_)
            | Pseudo::Only { .. }
            | Pseudo::State(_)
            | Pseudo::Nesting
            | Pseudo::CustomState(_)
            | Pseudo::Lang(_)
            | Pseudo::Dir(_)
            | Pseudo::Heading(_) => false,
        })
}

pub(crate) fn complex_contains_scope(parts: &[Part]) -> bool {
    parts.iter().any(|p| compound_contains_scope(&p.compound))
}

/// Parses a selector list that is relative to a scoping root (`@scope` preludes and the style
/// rules inside `@scope`, CSS Cascade 6 §2.5): a selector that contains no `:scope` or `&` gets
/// an implicit `:scope` (specificity zero) and a descendant combinator, or the leading `>`, `+`
/// or `~` it was written with, in front. `&` behaves like `:where(:scope)` (specificity zero).
/// Any invalid selector invalidates the whole list.
pub(crate) fn parse_relative_selector_list_with(
    prelude: &[Token],
    ns: &Namespaces,
) -> Result<Vec<Selector>, String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut pieces: Vec<&[Token]> = Vec::new();
    for (i, t) in prelude.iter().enumerate() {
        match t {
            Token::LParen | Token::Function(_) | Token::LBracket => depth += 1,
            Token::RParen | Token::RBracket => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                pieces.push(&prelude[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&prelude[start..]);
    for piece in pieces {
        let piece = trim_ws_slice(piece);
        let lead = match piece.first() {
            Some(Token::Delim('>')) => Some(Combinator::Child),
            Some(Token::Delim('+')) => Some(Combinator::NextSibling),
            Some(Token::Delim('~')) => Some(Combinator::SubsequentSibling),
            _ => None,
        };
        let body = if lead.is_some() { &piece[1..] } else { piece };
        let mut sel = parse_complex_counted(body, Nesting::Scoped, ns)?.0;
        if lead.is_some() || !complex_contains_scope(&sel.parts) {
            sel.parts[0].combinator = lead.unwrap_or(Combinator::Descendant);
            sel.parts.insert(
                0,
                Part {
                    combinator: Combinator::Descendant,
                    compound: Compound {
                        scope: 2,
                        ..Compound::default()
                    },
                },
            );
            sel.ancestor_hashes = ancestor_hashes(&sel.parts);
        }
        out.push(sel);
    }
    Ok(out)
}

/// Parses a selector list. Any invalid selector invalidates the whole list.
pub(crate) fn parse_selector_list(prelude: &[Token]) -> Result<Vec<Selector>, String> {
    parse_selector_list_with(prelude, &Namespaces::default())
}

/// Whether `prelude` is a valid nested style-rule selector list (CSS Nesting 1 §3):
/// relative selectors and the nesting selector `&` are allowed. Used by the CSSOM, which
/// validates a nested rule without knowing its parent selector.
pub(crate) fn valid_nested_selector_list_with(prelude: &[Token], ns: &Namespaces) -> bool {
    if prelude.iter().all(|t| *t == Token::Whitespace) {
        return false;
    }
    let Ok(own) = parse_complex(&[Token::Delim('*')], ns) else {
        return false;
    };
    let parent = NestParent::new(&[own]);
    parent
        .parse_list(prelude, ns)
        .is_ok_and(|(selectors, _)| !selectors.is_empty())
}

/// [`parse_selector_list`] with the stylesheet's `@namespace` declarations.
pub(crate) fn parse_selector_list_with(
    prelude: &[Token],
    ns: &Namespaces,
) -> Result<Vec<Selector>, String> {
    split_commas(prelude)
        .into_iter()
        .map(|piece| parse_complex(piece, ns))
        .collect()
}

/// Kinds of element features recorded in the ancestor Bloom filter.
#[derive(Copy, Clone, Debug)]
pub(crate) enum Feature {
    Tag,
    Id,
    Class,
    Attr,
}

/// Hash of one element feature. Tag and attribute names are ASCII case-folded (they
/// match case-insensitively); ids and classes are hashed exactly.
pub(crate) fn feature_hash(kind: Feature, s: &str) -> u32 {
    const PRIME: u32 = 0x0100_0193;
    let (seed, fold) = match kind {
        Feature::Tag => (1u32, true),
        Feature::Id => (2, false),
        Feature::Class => (3, false),
        Feature::Attr => (4, true),
    };
    let mut h = (0x811c_9dc5u32 ^ seed).wrapping_mul(PRIME);
    for &b in s.as_bytes() {
        let b = if fold { b.to_ascii_lowercase() } else { b };
        h = (h ^ u32::from(b)).wrapping_mul(PRIME);
    }
    // murmur3 finaliser: spreads the bits used for the two filter slots.
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

const FILTER_SLOT_BITS: u32 = 12;
const FILTER_SLOTS: usize = 1 << FILTER_SLOT_BITS;
const FILTER_MASK: u32 = (1 << FILTER_SLOT_BITS) - 1;

/// Counting Bloom filter (4096 counters, two slots per hash) of the features of the
/// current element's ancestors. Insert on entering an element, remove on leaving it.
/// Counters saturate and then stay put, which can only add false positives.
/// An [`AncestorFilter::open`] one has no counters, and says that everything may be there.
#[derive(Clone, Debug)]
pub(crate) struct AncestorFilter {
    counters: Vec<u32>,
}

impl Default for AncestorFilter {
    fn default() -> Self {
        AncestorFilter {
            counters: vec![0; FILTER_SLOTS],
        }
    }
}

impl AncestorFilter {
    /// For few questions, which are not worth filling a filter for.
    pub(crate) fn open() -> Self {
        AncestorFilter {
            counters: Vec::new(),
        }
    }

    fn slots(h: u32) -> [usize; 2] {
        [
            (h & FILTER_MASK) as usize,
            ((h >> 16) & FILTER_MASK) as usize,
        ]
    }
    pub(crate) fn insert_all(&mut self, hashes: &[u32]) {
        if self.counters.is_empty() {
            return;
        }
        for &h in hashes {
            for s in Self::slots(h) {
                self.counters[s] = self.counters[s].saturating_add(1);
            }
        }
    }
    pub(crate) fn remove_all(&mut self, hashes: &[u32]) {
        if self.counters.is_empty() {
            return;
        }
        for &h in hashes {
            for s in Self::slots(h) {
                let c = &mut self.counters[s];
                if *c != u32::MAX {
                    *c = c.saturating_sub(1);
                }
            }
        }
    }
    /// `false` means no ancestor has the feature; `true` means one may have it.
    pub(crate) fn might_contain(&self, h: u32) -> bool {
        self.counters.is_empty() || Self::slots(h).iter().all(|&s| self.counters[s] != 0)
    }
}

/// The bit of a [`feature_hash`] in a set of 128.
pub(crate) fn feature_bit(h: u32) -> u128 {
    1 << (h >> 25)
}

/// Interaction states that [`Need`] and [`ElementInfo`] record.
const HOVER: u8 = 1;
const ACTIVE: u8 = 2;
const FOCUS: u8 = 4;
const FOCUS_WITHIN: u8 = 8;
const TARGET: u8 = 16;
const ROOT: u8 = 32;
/// Shown in a top layer (fullscreen, modal or popover).
const LAYER: u8 = 64;
/// No element has it (`:visited`).
const NEVER: u8 = 128;

/// What an element must have for a selector to match it: necessary conditions only, small enough
/// to sit next to the rule index entry, so that most candidates are turned down without reading
/// the selector. It only repeats tests that spend no match budget, so budgets are used as before.
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct Need {
    /// Bits of the tags, ids, classes and attribute names the element must have.
    own: u128,
    /// When not 0, the element has one of these too (from `:is()` and `:where()`).
    any: u128,
    /// The first ancestor hashes of the selector.
    ancestors: [Option<u32>; 2],
    /// Interaction states and `:root`.
    flags: u8,
}

/// The names a compound asks its element for itself.
fn name_bits(c: &Compound) -> u128 {
    c.tag
        .iter()
        .map(|t| (Feature::Tag, t))
        .chain(c.ids.iter().map(|i| (Feature::Id, i)))
        .chain(c.classes.iter().map(|cl| (Feature::Class, cl)))
        .chain(c.attrs.iter().map(|a| (Feature::Attr, &a.name)))
        .fold(0, |set, (kind, name)| {
            set | feature_bit(feature_hash(kind, name))
        })
}

/// Whether testing `p` spends no budget, whatever the element.
fn spends_nothing(p: &Pseudo) -> bool {
    match p {
        Pseudo::State(_) | Pseudo::Nth(_) | Pseudo::Only { .. } | Pseudo::Heading(_) => true,
        Pseudo::Logical(_, args) => args
            .iter()
            .all(|a| a.len() == 1 && a[0].compound.spends_nothing()),
        _ => false,
    }
}

impl Need {
    pub(crate) fn of(sel: &Selector) -> Need {
        let c = sel.rightmost();
        let mut need = Need::default();
        // Matching a compound stops at its first failing test, so nothing after a test that
        // may spend budget can turn the element down early.
        if need.add(c) {
            for (slot, &h) in need.ancestors.iter_mut().zip(&sel.ancestor_hashes) {
                *slot = Some(h);
            }
        }
        need
    }

    /// Adds what `c` asks of its element; `false` when testing it may spend budget.
    fn add(&mut self, c: &Compound) -> bool {
        self.own |= name_bits(c);
        if c.namespace != NsConstraint::Any {
            return false;
        }
        if c.root {
            self.flags |= ROOT;
        }
        for p in &c.pseudos {
            match p {
                Pseudo::State(state) => {
                    self.flags |= match state {
                        State::Hover => HOVER,
                        State::Active => ACTIVE,
                        State::Focus | State::FocusVisible => FOCUS,
                        State::FocusWithin => FOCUS_WITHIN,
                        State::Target => TARGET,
                        State::Fullscreen | State::Modal | State::PopoverOpen => LAYER,
                        State::Visited | State::Never | State::Unrendered => NEVER,
                        _ => 0,
                    };
                }
                // The rightmost compound of an argument is tested before its combinators.
                Pseudo::Logical(Logical::Is | Logical::Where, args) => {
                    if let [only] = &args[..]
                        && let Some(last) = only.last()
                    {
                        self.add(&last.compound);
                    } else if self.any == 0 {
                        // One name of each argument, if every argument has one.
                        self.any = args
                            .iter()
                            .try_fold(0, |set, a| {
                                let bits = name_bits(&a.last()?.compound);
                                (bits != 0).then(|| set | (bits & bits.wrapping_neg()))
                            })
                            .unwrap_or(0);
                    }
                }
                _ => {}
            }
            if !spends_nothing(p) {
                return false;
            }
        }
        true
    }

    /// `false`: a selector with this need cannot match `el`, whose ancestors `filter` holds.
    /// `el` must be the subject as [`ElementInfo::new`] made it.
    #[inline]
    pub(crate) fn may_match(&self, el: &ElementInfo<'_>, filter: &AncestorFilter) -> bool {
        self.own & !el.own == 0
            && (self.any == 0 || self.any & el.own != 0)
            && (self.flags == 0 || self.flags & !el.states() == 0)
            && self
                .ancestors
                .iter()
                .all(|h| h.is_none_or(|h| filter.might_contain(h)))
    }
}

/// What is known of the nodes of a document (the default value: nothing). A map while it is of
/// few nodes, as for a query in a small part of a large document, and else a list of all.
#[derive(Debug, Default)]
struct NodeTable<T> {
    few: lode_dom::NodeMap<T>,
    all: Vec<T>,
}

impl<T: Copy + Default> NodeTable<T> {
    fn get(&self, node: NodeId) -> T {
        match self.all.is_empty() {
            true => self.few.get(&node).copied(),
            false => self.all.get(node.index()).copied(),
        }
        .unwrap_or_default()
    }

    /// `nodes`: how many the document has.
    fn set(&mut self, node: NodeId, nodes: usize, to: impl FnOnce(&mut T)) {
        if self.all.is_empty() && self.few.len() >= nodes / 16 {
            self.all.resize(nodes, T::default());
            for (n, v) in self.few.drain() {
                if let Some(at) = self.all.get_mut(n.index()) {
                    *at = v;
                }
            }
        }
        if self.all.is_empty() {
            to(self.few.entry(node).or_default());
        } else if let Some(at) = self.all.get_mut(node.index()) {
            to(at);
        }
    }
}

/// Positions of the elements among their element siblings: 1-based `[from start, from end, of its
/// type from start, of its type from end]`. Found for all children of a parent when one of them is
/// first asked for, and kept, so that selectors that ask often cost no more than a walk over the
/// tree. Elements outside the indexed tree have all zeros, which matches no structural test.
#[derive(Debug)]
pub(crate) struct SiblingIndex {
    /// The root of the indexed tree.
    top: NodeId,
    /// The number of nodes in the document.
    nodes: usize,
    entries: std::cell::RefCell<NodeTable<[u32; 4]>>,
    /// Whether a node has no element and no text in it (0: not asked yet, 1: no, 2: yes). Kept so
    /// repeated `:empty` tests never rescan a long sequence of comments or zero-length text nodes.
    empty: std::cell::RefCell<NodeTable<u8>>,
    /// Whether a node is in the indexed tree, as `empty`.
    inside: std::cell::RefCell<NodeTable<u8>>,
    /// The directionality of elements for `:dir()` (0: not asked yet, 1: ltr, 2: rtl).
    dirs: std::cell::RefCell<NodeTable<u8>>,
    /// Nodes that `dir=auto` elements may still visit for `dirs`.
    dir_budget: std::cell::Cell<usize>,
    /// For `:heading`: the computed heading offset of an element (0: not computed yet, otherwise
    /// 1 + offset, clamped to 9).
    heading_offsets: std::cell::RefCell<NodeTable<u8>>,
    /// For `:heading` on inert XML elements without a recorded namespace: whether it is in the
    /// HTML (XHTML) namespace (0: not computed yet, 1: yes, 2: no).
    html_namespace: std::cell::RefCell<NodeTable<u8>>,
}

impl SiblingIndex {
    /// Cost of all answers together: `O(n)` plus a sort of each parent's element children by tag
    /// name.
    pub(crate) fn build(doc: &Document) -> Self {
        Self::build_under(doc, doc.root())
    }

    /// [`SiblingIndex::build`] for the tree below `top` (inclusive): the root of a detached
    /// tree, for selector queries on nodes that are not in the document. Nodes outside that
    /// tree have all-zero entries.
    pub(crate) fn build_under(doc: &Document, top: NodeId) -> Self {
        SiblingIndex {
            top,
            nodes: doc.len(),
            entries: Default::default(),
            empty: Default::default(),
            inside: Default::default(),
            dirs: Default::default(),
            dir_budget: crate::MAX_AUTO_DIR_VISITS.into(),
            heading_offsets: Default::default(),
            html_namespace: Default::default(),
        }
    }

    /// Whether `data`, the element at `node`, is an HTML element: its namespace is the XHTML
    /// namespace (HTML §13.1.2). Inert XML elements resolve their namespace from the namespace
    /// `createElementNS`/the XML parser recorded, or else from `xmlns` declarations on themselves
    /// and their ancestors, under one shared [`MAX_ATTR_NAMESPACE_STEPS`] bound per lookup.
    fn is_html_element(&self, doc: &Document, node: NodeId, data: &ElementData) -> bool {
        match data.namespace {
            lode_dom::Namespace::Html => true,
            lode_dom::Namespace::Svg | lode_dom::Namespace::MathMl => false,
            lode_dom::Namespace::Xml => {
                if let Some(uri) = doc.xml_namespace(node) {
                    return uri == XHTML_NS;
                }
                let mut cache = self.html_namespace.borrow_mut();
                let known = cache.get(node);
                if known != 0 {
                    return known == 1;
                }
                let html = xml_element_is_html(doc, node, data);
                cache.set(node, self.nodes, |v| *v = 1 + u8::from(!html));
                html
            }
        }
    }

    /// The computed heading level of `node` (HTML §4.3.11.1), or `None` when it is not an HTML
    /// heading `h1`–`h6` in the HTML namespace. The tag digit is incremented by the heading
    /// offset of the element and its ancestors up to the first `headingreset`, and clamped to 9.
    /// Computed offsets are cached in the index, so matching `:heading` across a whole style
    /// computation or query costs `O(nodes)` in total (each element is walked once).
    pub(crate) fn heading_level(&self, doc: &Document, node: NodeId) -> Option<u8> {
        let data = doc.element(node)?;
        if !self.is_html_element(doc, node, data) {
            return None;
        }
        let base = match element_local_name(data) {
            "h1" => 1u8,
            "h2" => 2,
            "h3" => 3,
            "h4" => 4,
            "h5" => 5,
            "h6" => 6,
            _ => return None,
        };
        Some(base.saturating_add(self.heading_offset(doc, node)).min(9))
    }

    /// HTML §4.3.11.1 "get an element's computed heading offset": the sum, clamped at 9, of the
    /// `headingoffset` attributes of the HTML elements from `node` up to and including the first
    /// with a `headingreset` attribute, crossing a shadow root to its host. A non-HTML element
    /// contributes nothing but is still traversed, as the algorithm says. Results are cached by
    /// element; the walk is iterative and stores each element on the way up, so every element's
    /// offset is computed at most once per index.
    fn heading_offset(&self, doc: &Document, node: NodeId) -> u8 {
        let mut cache = self.heading_offsets.borrow_mut();
        let mut chain: Vec<(NodeId, u8, bool)> = Vec::new();
        let mut base: u8 = 0;
        let mut cur = Some(node);
        while let Some(n) = cur {
            let known = cache.get(n);
            if known != 0 {
                base = known - 1;
                break;
            }
            let Some(data) = doc.element(n) else {
                break;
            };
            let html = self.is_html_element(doc, n, data);
            let own = match html {
                true => data
                    .attr("headingoffset")
                    .and_then(parse_heading_offset)
                    .unwrap_or(0),
                false => 0,
            };
            let reset = html && data.attr("headingreset").is_some();
            chain.push((n, own, reset));
            cur = next_heading_ancestor(doc, n);
        }
        let mut sum = base;
        for &(n, own, reset) in chain.iter().rev() {
            sum = if reset {
                own
            } else {
                own.saturating_add(sum).min(9)
            };
            cache.set(n, self.nodes, |v| *v = 1 + sum);
        }
        cache.get(node).saturating_sub(1)
    }

    /// The directionality of `node` (HTML §3.2.6.4): what the nearest `dir` attribute at or
    /// above it says, `ltr` without one. In a shadow tree it goes on at the host.
    fn directionality(&self, doc: &Document, node: NodeId) -> crate::Direction {
        use crate::Direction::{Ltr, Rtl};
        let mut dirs = self.dirs.borrow_mut();
        let mut path = Vec::new();
        let mut cur = node;
        let dir = loop {
            match dirs.get(cur) {
                1 => break Ltr,
                2 => break Rtl,
                _ => path.push(cur),
            }
            if let Some(data) = doc.element(cur) {
                if crate::bidi::is_auto(data) {
                    let mut budget = self.dir_budget.get();
                    let dir = crate::bidi::auto_direction(doc, cur, &mut budget);
                    self.dir_budget.set(budget);
                    break dir;
                }
                match data.attr("dir") {
                    Some(v) if v.eq_ignore_ascii_case("ltr") => break Ltr,
                    Some(v) if v.eq_ignore_ascii_case("rtl") => break Rtl,
                    _ => {}
                }
            }
            match doc.get(cur).and_then(|n| n.parent()) {
                Some(p) => cur = p,
                None => break Ltr,
            }
        };
        for n in path {
            dirs.set(n, self.nodes, |d| *d = if dir == Ltr { 1 } else { 2 });
        }
        dir
    }

    /// Fills in the children of `parent`.
    fn number(&self, doc: &Document, parent: NodeId) {
        let mut entries = self.entries.borrow_mut();
        let kids: Vec<(NodeId, &str)> = doc
            .children(parent)
            .filter_map(|c| Some((c, doc.element(c)?.name.as_str())))
            .collect();
        let n = kids.len();
        let total = u32::try_from(n).unwrap_or(u32::MAX);
        for (i, (node, _)) in kids.iter().enumerate() {
            let pos = u32::try_from(i + 1).unwrap_or(u32::MAX);
            entries.set(*node, self.nodes, |e| {
                e[0] = pos;
                e[1] = total.saturating_sub(pos).saturating_add(1);
            });
        }
        // Positions among elements of the same type: group by name (stable sort keeps
        // document order inside a group).
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&x, &y| kids[x].1.cmp(kids[y].1));
        let mut i = 0;
        while i < n {
            let mut j = i;
            while j < n && kids[order[j]].1 == kids[order[i]].1 {
                j += 1;
            }
            let group = u32::try_from(j - i).unwrap_or(u32::MAX);
            for (k, &ix) in order[i..j].iter().enumerate() {
                let pos = u32::try_from(k + 1).unwrap_or(u32::MAX);
                entries.set(kids[ix].0, self.nodes, |e| {
                    e[2] = pos;
                    e[3] = group.saturating_sub(pos).saturating_add(1);
                });
            }
            i = j;
        }
    }

    fn get(&self, doc: &Document, node: NodeId) -> [u32; 4] {
        let e = self.entries.borrow().get(node);
        if e[0] != 0 {
            return e;
        }
        let Some(parent) = doc.get(node).and_then(|n| n.parent()) else {
            return e;
        };
        if !self.is_inside(doc, parent) {
            return e;
        }
        self.number(doc, parent);
        self.entries.borrow().get(node)
    }

    /// Whether `node` is in the indexed tree.
    fn is_inside(&self, doc: &Document, node: NodeId) -> bool {
        let mut known = self.inside.borrow_mut();
        let mut path = Vec::new();
        let mut cur = node;
        let inside = loop {
            match known.get(cur) {
                _ if cur == self.top => break true,
                1 => break false,
                2 => break true,
                _ => path.push(cur),
            }
            match doc.get(cur).and_then(|n| n.parent()) {
                Some(p) => cur = p,
                None => break false,
            }
        };
        for n in path {
            known.set(n, self.nodes, |k| *k = 1 + u8::from(inside));
        }
        inside
    }

    /// Whether `node` has no element and no text in it.
    fn is_empty(&self, doc: &Document, node: NodeId) -> bool {
        let known = self.empty.borrow().get(node);
        match known {
            1 => false,
            2 => true,
            _ => {
                let empty = !doc.children(node).any(|c| {
                    doc.element(c).is_some()
                        || matches!(doc.data(c), lode_dom::NodeData::Text(t) if !t.is_empty())
                });
                self.empty
                    .borrow_mut()
                    .set(node, self.nodes, |e| *e = 1 + u8::from(empty));
                empty
            }
        }
    }

    /// The element's 1-based position among its element siblings and their total count
    /// (`sibling-index()` / `sibling-count()`). `None` for a node outside the indexed tree.
    pub(crate) fn count_and_index(&self, doc: &Document, node: NodeId) -> Option<(u32, u32)> {
        let e = self.get(doc, node);
        (e[0] != 0).then(|| (e[0], e[0].saturating_add(e[1]).saturating_sub(1)))
    }
}

/// An element prepared for matching: its id, de-duplicated sorted class set and the
/// Bloom-filter hashes of its features. Elements of the ancestor path are built with
/// [`ElementInfo::new`]; siblings visited by `+`/`~` with the cheaper [`ElementInfo::light`].
#[derive(Debug)]
pub(crate) struct ElementInfo<'a> {
    pub node: NodeId,
    doc: &'a Document,
    sibling_index: &'a SiblingIndex,
    data: &'a ElementData,
    /// `None` for light elements: looked up when a selector asks (see [`ElementInfo::has_id`]).
    id: Option<&'a str>,
    /// Sorted, without duplicates. Empty (and unused) for light elements.
    classes: Vec<&'a str>,
    /// The content language the nearest `lang` (or `xml:lang`) attribute at or above the
    /// element gives (HTML §3.2.6.2), trimmed; a light element sets it to `None` and looks
    /// it up when `:lang()` is matched against it.
    lang: Option<&'a str>,
    light: bool,
    is_root: bool,
    /// The host of a shadow tree as the selectors of that tree see it: featureless, matched
    /// only by `:host` and its kind (CSS Scoping 1 §3.2.4).
    host: bool,
    /// Tag, id, classes and attribute names, as inserted into the [`AncestorFilter`].
    /// Empty for light elements.
    pub(crate) hashes: Vec<u32>,
    /// Bits of the hashes, and the states and `:root` (see [`Need`]; found when first asked
    /// for, as the states walk up the tree).
    own: u128,
    flags: std::cell::OnceCell<u8>,
}

impl<'a> ElementInfo<'a> {
    /// `parent_lang` is the language of the parent element, from the element info of the
    /// ancestor path (`None` at its top or when the parent has none).
    pub(crate) fn new(
        doc: &'a Document,
        node: NodeId,
        data: &'a ElementData,
        sibling_index: &'a SiblingIndex,
        parent_lang: Option<&'a str>,
    ) -> Self {
        let lang = match own_language(data) {
            Some(lang) => lang,
            None => parent_lang,
        };
        let mut classes: Vec<&str> = data.classes().collect();
        classes.sort_unstable();
        classes.dedup();
        let id = data.id();
        let mut hashes = Vec::with_capacity(2 + classes.len() + data.attrs.len());
        hashes.push(feature_hash(Feature::Tag, element_local_name(data)));
        hashes.extend(id.map(|id| feature_hash(Feature::Id, id)));
        hashes.extend(classes.iter().map(|c| feature_hash(Feature::Class, c)));
        hashes.extend(
            data.attrs
                .iter()
                .map(|a| feature_hash(Feature::Attr, &a.name)),
        );
        let own = hashes.iter().fold(0, |set, &h| set | feature_bit(h));
        ElementInfo {
            own,
            flags: std::cell::OnceCell::new(),
            node,
            doc,
            sibling_index,
            data,
            id,
            classes,
            lang,
            light: false,
            is_root: doc.node(node).parent() == Some(doc.root()),
            host: false,
            hashes,
        }
    }

    /// The element as the host of its shadow tree, seen from inside the tree. It has no hashes:
    /// no selector can require a feature of it.
    pub(crate) fn as_host(&self) -> Self {
        ElementInfo {
            host: true,
            is_root: false,
            id: self.data.id(),
            lang: self.lang,
            light: self.light,
            ..self.light(self.node, self.data)
        }
    }

    /// An element for compound tests only: no allocation, no hashes.
    fn light(&self, node: NodeId, data: &'a ElementData) -> Self {
        ElementInfo {
            node,
            doc: self.doc,
            sibling_index: self.sibling_index,
            data,
            id: None,
            classes: Vec::new(),
            lang: None,
            light: true,
            is_root: self.doc.node(node).parent() == Some(self.doc.root()),
            host: false,
            hashes: Vec::new(),
            // Not a subject of `Need::may_match`: it turns nothing down.
            own: u128::MAX,
            flags: std::cell::OnceCell::from(u8::MAX),
        }
    }

    /// The interaction states and `:root`, as [`Need`] has them.
    fn states(&self) -> u8 {
        *self.flags.get_or_init(|| {
            let (doc, node) = (self.doc, self.node);
            let focus = doc.focus();
            [
                (HOVER, doc.in_chain_of(node, doc.hover())),
                (ACTIVE, doc.in_chain_of(node, doc.active())),
                (FOCUS, focus == Some(node)),
                (FOCUS_WITHIN, doc.in_chain_of(node, focus)),
                (TARGET, doc.target() == Some(node)),
                (ROOT, self.is_root),
                (LAYER, doc.layer(node).is_some()),
            ]
            .into_iter()
            .fold(0, |set, (flag, on)| if on { set | flag } else { set })
        })
    }

    pub(crate) fn data(&self) -> &'a ElementData {
        self.data
    }

    /// The element's namespace URI; `None` when it is in no namespace. An inert XML element
    /// resolves its prefix from `xmlns` declarations on itself and its ancestors, spending one
    /// unit of the ancestor budget per element visited; `Err` when the budget runs out.
    fn namespace_uri(&self, m: &Meter<'_>) -> Result<Option<&'a str>, ()> {
        match self.data.namespace {
            lode_dom::Namespace::Html => Ok(Some(XHTML_NS)),
            lode_dom::Namespace::Svg => Ok(Some(SVG_NS)),
            lode_dom::Namespace::MathMl => Ok(Some(MATHML_NS)),
            lode_dom::Namespace::Xml => self.xml_namespace_uri(m),
        }
    }

    /// The namespace URI of an inert XML element from the nearest matching `xmlns`
    /// declaration on the element or an ancestor. The `xml` prefix is fixed; `xmlns` may not
    /// prefix an element. A declaration with an empty URI means no namespace.
    fn xml_namespace_uri(&self, m: &Meter<'_>) -> Result<Option<&'a str>, ()> {
        // Namespace-aware trees retain the original expanded name on moves.
        if let Some(uri) = self.doc.xml_namespace(self.node) {
            return Ok((!uri.is_empty()).then_some(uri));
        }
        let prefix = self.data.name.split_once(':').map(|(p, _)| p);
        if prefix == Some("xml") {
            return Ok(Some(XML_NS));
        }
        if prefix == Some("xmlns") {
            return Ok(None);
        }
        let mut cur = Some(self.node);
        while let Some(id) = cur {
            if !m.spend() {
                return Err(());
            }
            let Some(data) = self.doc.element(id) else {
                break;
            };
            for a in &data.attrs {
                let found = match (prefix, a.prefix.as_deref()) {
                    (Some(p), Some("xmlns")) if a.name == p => true,
                    (None, None) if a.name == "xmlns" => true,
                    _ => false,
                };
                if found {
                    return Ok((!a.value.is_empty()).then_some(a.value.as_str()));
                }
            }
            cur = self.doc.node(id).parent();
        }
        Ok(None)
    }
    /// The namespace URI of `a`; see [`attribute_namespace_uri_in`].
    fn attribute_namespace_uri(
        &self,
        a: &'a Attribute,
        m: &Meter<'_>,
    ) -> Result<Option<&'a str>, ()> {
        attribute_namespace_uri_in(self.doc, self.node, self.data, a, |_| m.spend())
    }
    pub(crate) fn id(&self) -> Option<&'a str> {
        if self.light { self.data.id() } else { self.id }
    }

    fn has_id(&self, id: &str) -> bool {
        self.id() == Some(id)
    }
    /// The distinct classes, sorted.
    pub(crate) fn classes(&self) -> &[&'a str] {
        &self.classes
    }
    /// The language the path resolved for the element at construction, for its children.
    pub(crate) fn lang(&self) -> Option<&'a str> {
        self.lang
    }
    /// The element's content language (HTML §3.2.6.2): the value of the nearest `lang` (or
    /// `xml:lang`) attribute at or above it, trimmed, which an empty value leaves unknown. A
    /// path element inherited it from its parent at construction; a light element looks it up,
    /// one budget unit per ancestor visited.
    fn language(&self, m: &Meter<'_>) -> Option<&'a str> {
        if !self.light {
            return self.lang;
        }
        let mut cur = Some(self.node);
        while let Some(id) = cur {
            let data = self.doc.element(id)?;
            if let Some(lang) = own_language(data) {
                return lang;
            }
            if !m.spend() {
                return None;
            }
            cur = self.doc.node(id).parent();
        }
        None
    }
    fn has_class(&self, class: &str) -> bool {
        if self.light {
            self.data.has_class(class)
        } else {
            self.classes.binary_search(&class).is_ok()
        }
    }
    /// The nearest next sibling that is an element.
    fn next_sibling(&self) -> Option<(NodeId, &'a ElementData)> {
        if self.host {
            return None;
        }
        let mut cur = self.doc.node(self.node).next_sibling();
        while let Some(c) = cur {
            if let Some(d) = self.doc.element(c) {
                return Some((c, d));
            }
            cur = self.doc.node(c).next_sibling();
        }
        None
    }
    /// The parent, if it is an element; the host above the top of a shadow tree.
    fn parent_element(&self) -> Option<Self> {
        if self.host {
            return None;
        }
        let p = self.doc.node(self.node).parent()?;
        if let Some(data) = self.doc.element(p) {
            return Some(self.light(p, data));
        }
        if matches!(self.doc.data(p), lode_dom::NodeData::ShadowRoot(_)) {
            let host = self.doc.node(p).parent()?;
            return Some(self.light(host, self.doc.element(host)?).as_host());
        }
        None
    }
    /// The first child node for `:has()`: of the shadow tree for a host seen from inside.
    fn first_child(&self) -> Option<NodeId> {
        if self.host {
            let root = self.doc.shadow_root(self.node)?;
            return self.doc.node(root).first_child();
        }
        self.doc.first_dom_child(self.node)
    }
    /// The previous element sibling of this element, if any.
    pub(crate) fn prev_element_sibling(&self) -> Option<NodeId> {
        self.prev_sibling().map(|(node, _)| node)
    }

    /// The nearest previous sibling that is an element.
    fn prev_sibling(&self) -> Option<(NodeId, &'a ElementData)> {
        if self.host {
            return None;
        }
        let n = self.doc.prev_element_sibling(self.node)?;
        Some((n, self.doc.element(n)?))
    }
}

/// The language an element's own `lang` or `xml:lang` attribute names (HTML §3.2.6.2): `None`
/// without either attribute, `Some(None)` for an explicitly empty value (unknown, which an
/// ancestor does not override), and `Some(Some(lang))` otherwise, trimmed.
fn own_language(data: &ElementData) -> Option<Option<&str>> {
    let v = data.attr("lang").or_else(|| data.attr("xml:lang"))?;
    let v = v.trim();
    Some((!v.is_empty()).then_some(v))
}

/// `:lang()`: whether one of `ranges` matches the element's content language (Selectors 4
/// §3.3, the extended filtering algorithm of RFC 4647 §3.3.2).
///
/// The language comes from a page attribute, inherited by every descendant, and is compared
/// with every range of every `:lang()` the element is tested against, so it is first truncated
/// to at most [`MAX_LANG_TAG_BYTES`] bytes and [`MAX_LANG_SUBTAGS`] subtags (see
/// [`truncate_language_tag`]) and split once: the work per range is then bounded by the range
/// and the caps, not by the attribute.
fn matches_lang(ranges: &[String], el: &ElementInfo<'_>, m: &Meter<'_>) -> bool {
    let Some(lang) = el.language(m) else {
        return false;
    };
    let truncated = truncate_language_tag(lang);
    if truncated.is_empty() {
        // No subtag is kept: only a range of `*` subtags, which matches any tag, matches. (An
        // empty tag would split into one empty subtag, which the range `""` would match.)
        return ranges.iter().any(|r| r.split('-').all(|s| s == "*"));
    }
    let mut subtags = [""; MAX_LANG_SUBTAGS];
    let mut len = 0;
    for (i, (slot, subtag)) in subtags.iter_mut().zip(truncated.split('-')).enumerate() {
        *slot = subtag;
        len = i + 1;
    }
    let tag = subtags.get(..len).unwrap_or_default();
    ranges.iter().any(|r| language_range_matches(r, tag))
}

/// `tag` truncated to at most [`MAX_LANG_TAG_BYTES`] bytes and [`MAX_LANG_SUBTAGS`] subtags
/// the way RFC 5646 §4.4.2 truncates a language tag for a limited buffer: whole subtags are
/// removed from the right, and then a single-character subtag left at the end too. A tag within
/// both limits (every real-world one: §4.4.1 asks for at least 35 characters) is returned as it
/// is. Truncation only removes subtags, so it can make a range stop matching but never makes
/// one match. A tag whose first subtag alone is too long keeps nothing (an empty string, which
/// [`matches_lang`] lets only ranges made of `*` subtags match). Reads at most
/// `MAX_LANG_TAG_BYTES + 1` bytes of `tag`.
fn truncate_language_tag(tag: &str) -> &str {
    // The ends of the subtags that fit in the byte limit: each `-` in the first
    // `MAX_LANG_TAG_BYTES + 1` bytes, then the end of a tag that fits whole.
    let dashes = tag
        .bytes()
        .take(MAX_LANG_TAG_BYTES + 1)
        .enumerate()
        .filter(|&(_, b)| b == b'-')
        .map(|(i, _)| i);
    let whole = (tag.len() <= MAX_LANG_TAG_BYTES).then_some(tag.len());
    let mut kept = 0;
    for end in dashes.chain(whole).take(MAX_LANG_SUBTAGS) {
        kept = end;
    }
    if kept == tag.len() {
        return tag;
    }
    // `kept` is at a `-` (ASCII), so on a character boundary.
    let mut out = tag.get(..kept).unwrap_or_default();
    if let Some(dash) = out.rfind('-')
        && out.len() - dash == 2
    {
        out = out.get(..dash).unwrap_or_default();
    }
    out
}

/// Whether the extended language range `range` matches the language tag whose subtags are
/// `tag` (RFC 4647 §3.3.2): subtags are matched ASCII case-insensitively, a `*` subtag of the
/// range matches any one tag subtag, and a tag subtag the range does not name is skipped
/// unless it is a singleton (one letter or digit), which fails the match. Subtags the range
/// leaves out at the end match any, so `fr` matches `fr-CH` and `de-DE` matches `de-Latn-DE`.
fn language_range_matches(range: &str, tag: &[&str]) -> bool {
    let mut range = range.split('-');
    let mut tag = tag.iter();
    let (Some(first), Some(first_tag)) = (range.next(), tag.next()) else {
        return false;
    };
    if first != "*" && !first.eq_ignore_ascii_case(first_tag) {
        return false;
    }
    for sub in range {
        // step 3A: `*` moves the range on without consuming a tag subtag.
        if sub == "*" {
            continue;
        }
        loop {
            let Some(t) = tag.next() else {
                return false;
            };
            if sub.eq_ignore_ascii_case(t) {
                break;
            }
            // step 3D: a singleton is never skipped.
            if is_singleton(t) {
                return false;
            }
        }
    }
    true
}

/// A subtag of one letter or digit, which RFC 4647 §3.3.2 step 3D (`x` included) fails on.
fn is_singleton(subtag: &str) -> bool {
    let mut chars = subtag.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric()) && chars.next().is_none()
}

/// Work budget for ancestor walks, shared by all elements of one style computation.
#[derive(Debug)]
pub(crate) struct MatchBudget {
    remaining: u64,
    /// Node visits left for `:has()` walks, shared by all elements of the document.
    has_remaining: u64,
    /// The names of the document, if known: what a `:has()` can find.
    names: Option<std::sync::Arc<NamesOfNew>>,
}

impl MatchBudget {
    pub(crate) fn new(steps: u64) -> Self {
        MatchBudget {
            remaining: steps,
            has_remaining: DEFAULT_HAS_BUDGET,
            names: None,
        }
    }

    /// Whether a budget ran out (results after that depend on the order of the walk).
    pub(crate) fn exhausted(&self) -> bool {
        self.remaining == 0 || self.has_remaining == 0
    }

    /// Every name that an element of the document has is one of `names`.
    pub(crate) fn set_names(&mut self, names: Option<std::sync::Arc<NamesOfNew>>) {
        self.names = names;
    }

    /// Sets the per-document budget of `:has()` node visits.
    pub(crate) fn with_has_budget(mut self, visits: u64) -> Self {
        self.has_remaining = visits;
        self
    }
}

fn is_media(el: &ElementInfo<'_>) -> bool {
    el.data.namespace == lode_dom::Namespace::Html
        && matches!(el.data.name.as_str(), "audio" | "video")
}

fn matches_pseudo(p: &Pseudo, el: &ElementInfo<'_>, m: &Meter<'_>) -> bool {
    match p {
        Pseudo::Nth(n) => {
            let e = el.sibling_index.get(el.doc, el.node);
            let pos = match (n.of_type, n.from_end) {
                (false, false) => e[0],
                (false, true) => e[1],
                (true, false) => e[2],
                (true, true) => e[3],
            };
            n.matches_position(pos)
        }
        Pseudo::NthOf { nth, of } => matches_nth_of(nth, of, el, m),
        Pseudo::Only { of_type } => {
            let e = el.sibling_index.get(el.doc, el.node);
            if *of_type {
                e[2] == 1 && e[3] == 1
            } else {
                e[0] == 1 && e[1] == 1
            }
        }
        Pseudo::State(State::Fullscreen) => {
            el.doc.layer(el.node) == Some(lode_dom::Layer::Fullscreen)
        }
        Pseudo::State(State::Modal) => el.doc.layer(el.node) == Some(lode_dom::Layer::Modal),
        Pseudo::State(State::PopoverOpen) => matches!(
            el.doc.layer(el.node),
            Some(lode_dom::Layer::Auto | lode_dom::Layer::Manual)
        ),
        Pseudo::State(State::Empty) => el.sibling_index.is_empty(el.doc, el.node),
        Pseudo::State(State::Defined) => el.doc.is_defined(el.node),
        Pseudo::State(State::Hover) => el.doc.in_chain_of(el.node, el.doc.hover()),
        Pseudo::State(State::Active) => el.doc.in_chain_of(el.node, el.doc.active()),
        Pseudo::State(State::Target) => el.doc.target() == Some(el.node),
        Pseudo::State(State::TargetWithin) => el.doc.in_chain_of(el.node, el.doc.target()),
        Pseudo::State(State::Focus) => el.doc.focus() == Some(el.node),
        Pseudo::State(State::FocusVisible) => {
            el.doc.focus_visible() && el.doc.focus() == Some(el.node)
        }
        Pseudo::State(State::FocusWithin) => el.doc.in_chain_of(el.node, el.doc.focus()),
        Pseudo::State(State::Form(f)) => f.matches(el.doc, el.node, el.data),
        Pseudo::State(State::Visited | State::Never | State::Unrendered) => false,
        Pseudo::State(State::Open) => {
            el.data.namespace == lode_dom::Namespace::Html
                && matches!(el.data.name.as_str(), "details" | "dialog")
                && el.data.attr("open").is_some()
        }
        Pseudo::State(State::Paused) => is_media(el),
        Pseudo::State(State::Muted) => is_media(el) && el.data.attr("muted").is_some(),
        Pseudo::State(State::Link) => match el.namespace_uri(m) {
            Ok(Some(XHTML_NS)) => {
                matches!(el.data.name.as_str(), "a" | "area" | "link")
                    && el.data.attr("href").is_some()
            }
            Ok(Some(SVG_NS)) if el.data.name == "a" => el.data.attrs.iter().any(|a| {
                a.name == "href"
                    && ((a.prefix.is_none() && a.namespace.is_none())
                        || matches!(el.attribute_namespace_uri(a, m), Ok(Some(XLINK_NS))))
            }),
            _ => false,
        },
        Pseudo::CustomState(name) => el.doc.custom_state(el.node, name),
        Pseudo::Lang(ranges) => matches_lang(ranges, el, m),
        Pseudo::Heading(levels) => el
            .sibling_index
            .heading_level(el.doc, el.node)
            .is_some_and(|level| levels.is_empty() || levels.contains(&i64::from(level))),
        Pseudo::Dir(dir) => {
            dir.is_some_and(|d| el.sibling_index.directionality(el.doc, el.node) == d)
        }
        Pseudo::Logical(Logical::Not, args) => !args.iter().any(|c| matches_complex(c, el, m)),
        Pseudo::Logical(_, args) => args.iter().any(|c| matches_complex(c, el, m)),
        Pseudo::Has(rels) => rels.iter().any(|r| {
            !m.exhausted.get()
                && !m.names.is_some_and(|names| lacks(&r.parts, names))
                && has_step(&r.parts, 0, r.lead, el, m)
        }),
        // Only the host of the sheet's own tree (see `matches_host`).
        Pseudo::Host(_) | Pseudo::HostContext(_) => false,
        // Always resolved at parse time; matches nothing if one ever slipped through.
        Pseudo::Nesting => false,
    }
}

/// Visits the nodes reachable from `from` through `comb` (children, descendants in document
/// order, the next or all following element siblings) and returns whether one of them matches
/// `parts[idx]` with the rest of `parts` matching forward from it. Every node visited spends
/// one `:has()` budget unit; running out sets [`Meter::exhausted`] and ends the walk.
fn has_step(
    parts: &[Part],
    idx: usize,
    comb: Combinator,
    from: &ElementInfo<'_>,
    m: &Meter<'_>,
) -> bool {
    let doc = from.doc;
    let candidate = |n: NodeId| -> bool {
        let Some(data) = doc.element(n) else {
            return false;
        };
        let cand = from.light(n, data);
        matches_compound(&parts[idx].compound, &cand, m)
            && (idx + 1 == parts.len()
                || has_step(parts, idx + 1, parts[idx + 1].combinator, &cand, m))
    };
    match comb {
        Combinator::NextSibling => {
            let Some((n, _)) = from.next_sibling() else {
                return false;
            };
            m.spend_has() && candidate(n)
        }
        Combinator::Child | Combinator::SubsequentSibling => {
            let mut at = if comb == Combinator::Child {
                from.first_child()
            } else if from.host {
                None
            } else {
                doc.node(from.node).next_sibling()
            };
            while let Some(n) = at {
                if !m.spend_has() {
                    return false;
                }
                if candidate(n) {
                    return true;
                }
                if m.exhausted.get() {
                    return false;
                }
                at = doc.node(n).next_sibling();
            }
            false
        }
        Combinator::Descendant => {
            // Iterative pre-order walk of the subtree: the depth of the DOM costs no stack.
            let first = from.first_child();
            let top = first.and_then(|n| doc.node(n).parent());
            let mut at = first;
            while let Some(n) = at {
                if !m.spend_has() {
                    return false;
                }
                if candidate(n) {
                    return true;
                }
                if m.exhausted.get() {
                    return false;
                }
                at = match doc.first_dom_child(n) {
                    Some(c) => Some(c),
                    None => {
                        let mut up = n;
                        loop {
                            if let Some(s) = doc.node(up).next_sibling() {
                                break Some(s);
                            }
                            match doc.node(up).parent() {
                                Some(p) if Some(p) != top => up = p,
                                _ => break None,
                            }
                        }
                    }
                };
            }
            false
        }
        Combinator::Slotted | Combinator::Part => false,
    }
}

/// `:nth-child(An+B of S)`: the element itself must match S; its position is 1 plus the number
/// of preceding (following for `:nth-last-child`) element siblings matching S. Every sibling
/// visited spends one sibling step of the enclosing match call and one unit of the global
/// budget, exactly like a `+`/`~` step; when either is spent the whole match call fails
/// (see [`Meter::exhausted`]), so a long sibling list cannot cost more than
/// [`MAX_SIBLING_STEPS`] steps per match call, shared with all combinators and nested `of S`.
fn matches_nth_of(nth: &Nth, of: &[Complex], el: &ElementInfo<'_>, m: &Meter<'_>) -> bool {
    if !of.iter().any(|c| matches_complex(c, el, m)) {
        return false;
    }
    let mut pos: u32 = 1;
    let mut at = if nth.from_end {
        el.next_sibling()
    } else {
        el.prev_sibling()
    };
    while let Some((n, data)) = at {
        if !m.spend_sibling() {
            return false;
        }
        let sib = el.light(n, data);
        if of.iter().any(|c| matches_complex(c, &sib, m)) {
            pos += 1;
        }
        if m.exhausted.get() {
            return false;
        }
        at = if nth.from_end {
            sib.next_sibling()
        } else {
            sib.prev_sibling()
        };
    }
    nth.matches_position(pos)
}

/// Whether `el` matches the complex argument `c` of a logical pseudo-class, on its own: the
/// rightmost compound against `el`, then the combinators against the DOM around `el`.
fn matches_complex(c: &Complex, el: &ElementInfo<'_>, m: &Meter<'_>) -> bool {
    let last = c.len() - 1;
    if !matches_compound(&c[last].compound, el, m) {
        return false;
    }
    if last == 0 {
        return true;
    }
    if !m.spend() {
        m.exhausted.set(true);
        return false;
    }
    dom_left(c, last, el, m) == Outcome::Match
}

/// Parent step of [`dom_left`]: spends one global unit and one complex-argument step.
fn spend_ancestor(m: &Meter<'_>) -> bool {
    match m.complex_steps.get().checked_sub(1) {
        Some(r) if m.spend() => {
            m.complex_steps.set(r);
            true
        }
        _ => {
            m.exhausted.set(true);
            false
        }
    }
}

/// Like [`match_left`] but for arguments of logical pseudo-classes: `parts[idx]` matches
/// `cur`, and the parts left of it are matched against the DOM around `cur` (its parent chain
/// and previous siblings), not against the cascade's path.
fn dom_left(parts: &[Part], idx: usize, cur: &ElementInfo<'_>, m: &Meter<'_>) -> Outcome {
    if idx == 0 {
        return Outcome::Match;
    }
    let left = &parts[idx - 1].compound;
    match parts[idx].combinator {
        Combinator::Child => {
            let Some(parent) = cur.parent_element() else {
                return Outcome::FailAll;
            };
            if !spend_ancestor(m) {
                return Outcome::FailAll;
            }
            if !matches_compound(left, &parent, m) {
                return Outcome::NoMatch;
            }
            dom_left(parts, idx - 1, &parent, m)
        }
        Combinator::Descendant => {
            let mut at = cur.parent_element();
            while let Some(anc) = at {
                if !spend_ancestor(m) {
                    return Outcome::FailAll;
                }
                if matches_compound(left, &anc, m) {
                    match dom_left(parts, idx - 1, &anc, m) {
                        Outcome::Match => return Outcome::Match,
                        Outcome::FailAll => return Outcome::FailAll,
                        Outcome::NoMatch => {}
                    }
                }
                at = anc.parent_element();
            }
            Outcome::FailAll
        }
        Combinator::NextSibling => {
            let Some((n, data)) = cur.prev_sibling() else {
                return Outcome::NoMatch;
            };
            if !m.spend_sibling() {
                return Outcome::FailAll;
            }
            let sib = cur.light(n, data);
            if !matches_compound(left, &sib, m) {
                return Outcome::NoMatch;
            }
            dom_left(parts, idx - 1, &sib, m)
        }
        Combinator::SubsequentSibling => {
            let mut at = cur.prev_sibling();
            while let Some((n, data)) = at {
                if !m.spend_sibling() {
                    return Outcome::FailAll;
                }
                let sib = cur.light(n, data);
                if matches_compound(left, &sib, m) {
                    match dom_left(parts, idx - 1, &sib, m) {
                        Outcome::Match => return Outcome::Match,
                        Outcome::FailAll => return Outcome::FailAll,
                        Outcome::NoMatch => {}
                    }
                }
                at = sib.prev_sibling();
            }
            Outcome::NoMatch
        }
        // Only the last combinator of a whole selector leads to another tree.
        Combinator::Slotted | Combinator::Part => Outcome::FailAll,
    }
}

/// Whether the subject of `s` is made of what a host has inside its tree (see [`matches_host`]).
fn can_match_host(s: &Complex) -> bool {
    s.last().is_some_and(|part| {
        let c = &part.compound;
        c.tag.is_none()
            && !c.root
            && c.ids.is_empty()
            && c.classes.is_empty()
            && c.attrs.is_empty()
            && (c.scope != 0 || !c.pseudos.is_empty())
            && c.pseudos.iter().all(|p| match p {
                Pseudo::Host(_) | Pseudo::HostContext(_) | Pseudo::Has(_) => true,
                Pseudo::Logical(_, args) => args.iter().any(can_match_host),
                _ => false,
            })
    })
}

/// Whether the host `el`, seen from inside its tree, matches `c`: only what is made of `:host`,
/// `:host()`, `:host-context()` and `:scope`, also inside `:is()`, `:where()` and `:not()`, and
/// narrowed by `:has()`.
fn matches_host(c: &Compound, el: &ElementInfo<'_>, m: &Meter<'_>) -> bool {
    if c.tag.is_some()
        || c.root
        || !(c.ids.is_empty() && c.classes.is_empty() && c.attrs.is_empty())
    {
        return false;
    }
    let mut named = false;
    if c.scope != 0 {
        if m.scope.is_some_and(|n| el.node != n) {
            return false;
        }
        named = true;
    }
    let outside = |args: &[Complex], node: NodeId| {
        el.doc.element(node).is_some_and(|data| {
            let el = el.light(node, data);
            args.iter().any(|a| matches_complex(a, &el, m))
        })
    };
    for p in &c.pseudos {
        let ok = match p {
            Pseudo::Host(args) => {
                named = true;
                args.is_empty() || outside(args, el.node)
            }
            Pseudo::HostContext(args) => {
                named = true;
                std::iter::once(el.node)
                    .chain(el.doc.ancestors(el.node))
                    .take_while(|_| spend_ancestor(m))
                    .any(|a| outside(args, a))
            }
            // What says nothing of a featureless element does not match it inside `:not()`
            // either: `:host:not(.a)`, `:host:not(:defined)`.
            Pseudo::Logical(Logical::Not, args) => {
                named = true;
                args.iter().any(can_match_host) && !args.iter().any(|a| matches_complex(a, el, m))
            }
            Pseudo::Logical(_, args) => {
                named = true;
                args.iter().any(|a| matches_complex(a, el, m))
            }
            Pseudo::Has(_) => matches_pseudo(p, el, m),
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    named
}

fn matches_compound(c: &Compound, el: &ElementInfo<'_>, m: &Meter<'_>) -> bool {
    if el.host {
        return matches_host(c, el, m);
    }
    let data = el.data;
    if let Some(tag) = &c.tag {
        let local = element_local_name(data);
        let equal = if data.namespace == lode_dom::Namespace::Xml {
            local == tag
        } else {
            local.eq_ignore_ascii_case(tag)
        };
        if !equal {
            return false;
        }
    }
    if !c.ids.iter().all(|id| el.has_id(id)) {
        return false;
    }
    if !c.classes.iter().all(|cl| el.has_class(cl)) {
        return false;
    }
    for a in &c.attrs {
        let mut value = None;
        for attr in &data.attrs {
            if !attr.name.eq_ignore_ascii_case(&a.name) {
                continue;
            }
            // Only a namespace that is asked for is worth the budget of finding it.
            let in_ns = match &a.namespace {
                NsConstraint::Any => true,
                NsConstraint::None if !attr.is_plain() => false,
                wanted => {
                    let Ok(uri) = el.attribute_namespace_uri(attr, m) else {
                        return false;
                    };
                    match wanted {
                        NsConstraint::Uri(want) => uri == Some(want.as_ref()),
                        _ => uri.is_none(),
                    }
                }
            };
            if in_ns {
                value = Some(attr.value.as_str());
                break;
            }
        }
        let Some(v) = value else {
            return false;
        };
        let ok = a.accepts(v);
        if !ok {
            return false;
        }
    }
    // After the names, which cost nothing: this may walk the ancestors.
    if c.namespace != NsConstraint::Any {
        let Ok(uri) = el.namespace_uri(m) else {
            return false;
        };
        let ok = match &c.namespace {
            NsConstraint::Any => true,
            NsConstraint::None => uri.is_none(),
            NsConstraint::Uri(want) => uri == Some(want.as_ref()),
        };
        if !ok {
            return false;
        }
    }
    if c.root && !el.is_root {
        return false;
    }
    if c.scope != 0
        && match m.scope {
            Some(n) => el.node != n,
            None => !el.is_root,
        }
    {
        return false;
    }
    c.pseudos.iter().all(|p| matches_pseudo(p, el, m))
}

#[derive(PartialEq)]
enum Outcome {
    Match,
    NoMatch,
    /// No other candidate further up the tree can match either.
    FailAll,
}

/// Work counters of one [`matches`] call. Interior mutability lets compound tests (which
/// can walk siblings for `:nth-child(.. of S)`) spend from the same budget as the combinator
/// walk. The global budget is copied in at the start and written back at the end.
struct Meter<'n> {
    /// Remaining global budget (a copy of [`MatchBudget`]).
    global: Cell<u64>,
    /// Sibling steps still allowed for this match call ([`MAX_SIBLING_STEPS`] at the start).
    sibling_steps: Cell<u32>,
    /// Set when a sibling walk inside a compound test ran out of budget; the match then fails
    /// as a whole (also under `:not()`).
    exhausted: Cell<bool>,
    /// Ancestor steps still allowed inside complex arguments ([`MAX_COMPLEX_ARG_STEPS`]).
    complex_steps: Cell<u32>,
    /// Remaining per-document `:has()` visits (a copy of `MatchBudget::has_remaining`).
    has_global: Cell<u64>,
    /// `:has()` visits still allowed for this match call ([`MAX_HAS_VISITS`] at the start).
    has_call: Cell<u32>,
    /// The scoping root that `:scope` matches; `None` makes it match the document element.
    scope: Option<NodeId>,
    /// See [`MatchBudget::names`].
    names: Option<&'n NamesOfNew>,
}

impl Meter<'_> {
    /// Spends one `:has()` node visit; running out of the call or document budget fails the
    /// match as a whole.
    fn spend_has(&self) -> bool {
        match (
            self.has_call.get().checked_sub(1),
            self.has_global.get().checked_sub(1),
        ) {
            (Some(c), Some(g)) => {
                self.has_call.set(c);
                self.has_global.set(g);
                true
            }
            _ => {
                self.exhausted.set(true);
                false
            }
        }
    }
    /// Spends one unit of the global budget.
    fn spend(&self) -> bool {
        match self.global.get().checked_sub(1) {
            Some(r) => {
                self.global.set(r);
                true
            }
            None => false,
        }
    }
    /// Spends one unit of the global budget and one sibling step.
    fn spend_sibling(&self) -> bool {
        match self.sibling_steps.get().checked_sub(1) {
            Some(r) if self.spend() => {
                self.sibling_steps.set(r);
                true
            }
            _ => {
                self.exhausted.set(true);
                false
            }
        }
    }
}

/// Immutable path plus counters of one [`matches`] call.
struct Walk<'p, 'a, 'm> {
    path: &'p [ElementInfo<'a>],
    m: &'m Meter<'m>,
}

impl Walk<'_, '_, '_> {
    fn spend_sibling(&self) -> bool {
        self.m.spend_sibling()
    }
}

/// `parts[idx]` is known to match `cur`, an element whose ancestors are `path[..pos]` (`cur`
/// is `path[pos]` itself, or a sibling of it); matches the parts left of it. Every ancestor
/// compound test spends one unit of the budget, every sibling step one unit and one sibling
/// step; an exhausted budget fails the match.
fn match_left(
    parts: &[Part],
    idx: usize,
    cur: &ElementInfo<'_>,
    pos: usize,
    w: &Walk<'_, '_, '_>,
) -> Outcome {
    if idx == 0 {
        return Outcome::Match;
    }
    let left = &parts[idx - 1].compound;
    match parts[idx].combinator {
        Combinator::Child => {
            if pos == 0 || !w.m.spend() {
                return Outcome::FailAll;
            }
            let parent = &w.path[pos - 1];
            if !matches_compound(left, parent, w.m) {
                return Outcome::NoMatch;
            }
            match_left(parts, idx - 1, parent, pos - 1, w)
        }
        Combinator::Descendant => {
            for a in (0..pos).rev() {
                if !w.m.spend() {
                    return Outcome::FailAll;
                }
                let anc = &w.path[a];
                if !matches_compound(left, anc, w.m) {
                    continue;
                }
                match match_left(parts, idx - 1, anc, a, w) {
                    Outcome::Match => return Outcome::Match,
                    Outcome::FailAll => return Outcome::FailAll,
                    Outcome::NoMatch => {}
                }
            }
            Outcome::FailAll
        }
        Combinator::NextSibling => {
            let Some((n, data)) = cur.prev_sibling() else {
                return Outcome::NoMatch;
            };
            if !w.spend_sibling() {
                return Outcome::FailAll;
            }
            let sib = cur.light(n, data);
            if !matches_compound(left, &sib, w.m) {
                return Outcome::NoMatch;
            }
            match_left(parts, idx - 1, &sib, pos, w)
        }
        Combinator::SubsequentSibling => {
            let mut at = cur.prev_sibling();
            while let Some((n, data)) = at {
                if !w.spend_sibling() {
                    return Outcome::FailAll;
                }
                let sib = cur.light(n, data);
                if matches_compound(left, &sib, w.m) {
                    match match_left(parts, idx - 1, &sib, pos, w) {
                        Outcome::Match => return Outcome::Match,
                        Outcome::FailAll => return Outcome::FailAll,
                        Outcome::NoMatch => {}
                    }
                }
                at = sib.prev_sibling();
            }
            Outcome::NoMatch
        }
        // Only the last combinator of a whole selector leads to another tree.
        Combinator::Slotted | Combinator::Part => Outcome::FailAll,
    }
}

/// Whether the last element of `path` matches `sel`. `path` holds the element and its element
/// ancestors, root first; `filter` must hold exactly the features of `path[..path.len() - 1]`.
/// Right-to-left, with backtracking over descendant combinators.
#[cfg(test)]
pub(crate) fn matches(
    sel: &Selector,
    path: &[ElementInfo<'_>],
    filter: &AncestorFilter,
    budget: &mut MatchBudget,
) -> bool {
    matches_scoped(sel, path, filter, budget, None)
}

/// [`matches`] with `:scope` matching `scope` (the document element when `None`).
pub(crate) fn matches_scoped(
    sel: &Selector,
    path: &[ElementInfo<'_>],
    filter: &AncestorFilter,
    budget: &mut MatchBudget,
    scope: Option<NodeId>,
) -> bool {
    let Some(pos) = path.len().checked_sub(1) else {
        return false;
    };
    // The subject is in another tree (see `matches_across`).
    if sel.crosses().is_some() {
        return false;
    }
    let last = sel.parts.len() - 1;
    metered(budget, scope, |m| {
        matches_with(sel, path, filter, m, pos, last)
    })
}

/// Whether `el`, an element of another tree, matches `sel`, which ends in `::slotted()` or
/// `::part()`: `path` leads to the slot it is assigned to, or to the host of its tree.
pub(crate) fn matches_across(
    sel: &Selector,
    el: &ElementInfo<'_>,
    path: &[ElementInfo<'_>],
    filter: &AncestorFilter,
    budget: &mut MatchBudget,
    scope: Option<NodeId>,
) -> bool {
    let (Some(pos), Some(last)) = (path.len().checked_sub(1), sel.parts.len().checked_sub(2))
    else {
        return false;
    };
    metered(budget, scope, |m| {
        matches_compound(sel.rightmost(), el, m) && matches_with(sel, path, filter, m, pos, last)
    })
}

/// Runs one match with the budgets it may spend; one that runs out fails it.
fn metered(
    budget: &mut MatchBudget,
    scope: Option<NodeId>,
    f: impl FnOnce(&Meter<'_>) -> bool,
) -> bool {
    let meter = Meter {
        global: Cell::new(budget.remaining),
        sibling_steps: Cell::new(MAX_SIBLING_STEPS),
        exhausted: Cell::new(false),
        complex_steps: Cell::new(MAX_COMPLEX_ARG_STEPS),
        has_global: Cell::new(budget.has_remaining),
        has_call: Cell::new(MAX_HAS_VISITS),
        scope,
        names: budget.names.as_deref(),
    };
    let result = f(&meter);
    budget.remaining = meter.global.get();
    budget.has_remaining = meter.has_global.get();
    result && !meter.exhausted.get()
}

fn matches_with(
    sel: &Selector,
    path: &[ElementInfo<'_>],
    filter: &AncestorFilter,
    meter: &Meter<'_>,
    pos: usize,
    last: usize,
) -> bool {
    if !matches_compound(&sel.parts[last].compound, &path[pos], meter) {
        return false;
    }
    if last == 0 {
        return true;
    }
    // Fast reject: a feature some ancestor must have is definitely absent.
    if !sel.ancestor_hashes.iter().all(|&h| filter.might_contain(h)) {
        return false;
    }
    let walk = Walk { path, m: meter };
    match_left(&sel.parts, last, &path[pos], pos, &walk) == Outcome::Match
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;
    use lode_dom::Attribute;

    fn sel(s: &str) -> Selector {
        parse_selector_list(&tokenize(s)).unwrap().remove(0)
    }

    /// html > div#main.box > p.t > span; returns the doc and the element chain.
    fn chain() -> (Document, Vec<NodeId>) {
        let mut d = Document::new();
        let mut parent = d.root();
        let mut ids = Vec::new();
        for (name, attrs) in [
            ("html", vec![]),
            (
                "div",
                vec![Attribute::new("id", "main"), Attribute::new("class", "box")],
            ),
            ("p", vec![Attribute::new("class", "t t t")]),
            ("span", vec![]),
        ] {
            let n = d.create_element(name, attrs);
            d.append_child(parent, n).unwrap();
            ids.push(n);
            parent = n;
        }
        (d, ids)
    }

    fn path<'a>(d: &'a Document, ids: &[NodeId], ix: &'a SiblingIndex) -> Vec<ElementInfo<'a>> {
        let mut out: Vec<ElementInfo<'a>> = Vec::new();
        for &n in ids {
            let lang = out.last().and_then(|p| p.lang());
            out.push(ElementInfo::new(d, n, d.element(n).unwrap(), ix, lang));
        }
        out
    }

    fn exact_filter(p: &[ElementInfo<'_>]) -> AncestorFilter {
        let mut f = AncestorFilter::default();
        for e in &p[..p.len() - 1] {
            f.insert_all(&e.hashes);
        }
        f
    }

    #[test]
    fn class_set_is_deduplicated_and_sorted() {
        let (d, ids) = chain();
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &ids, &ix);
        assert_eq!(p[2].classes(), ["t"]);
    }

    #[test]
    fn filter_rejects_absent_and_keeps_present_features() {
        let (d, ids) = chain();
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &ids, &ix);
        let f = exact_filter(&p);
        assert!(f.might_contain(feature_hash(Feature::Class, "box")));
        assert!(f.might_contain(feature_hash(Feature::Id, "main")));
        assert!(f.might_contain(feature_hash(Feature::Tag, "DIV")));
        assert!(!f.might_contain(feature_hash(Feature::Tag, "span")));
        // Removing what was inserted empties the filter again.
        let mut f = f;
        for e in &p[..p.len() - 1] {
            f.remove_all(&e.hashes);
        }
        assert!(!f.might_contain(feature_hash(Feature::Tag, "div")));
    }

    #[test]
    fn need_turns_down_no_selector_that_matches() {
        let (mut d, ids) = chain();
        d.set_hover(Some(ids[3]));
        d.set_active(Some(ids[2]));
        d.set_focus(Some(ids[3]), true);
        d.set_target(Some(ids[1]));
        let ix = SiblingIndex::build(&d);
        let selectors = [
            "*",
            "html",
            "HTML",
            ":root",
            "div",
            "#main",
            "div.box",
            ".t",
            "p.t",
            "[class]",
            "[ID=main]",
            "#main .t > span",
            "div:hover",
            "p:active",
            "span:focus",
            "span:focus-visible",
            "p:focus-within",
            "div:target",
            ":first-child:hover",
            "html:root span",
            "body span",
            ".none",
            "p:focus",
            "span:target",
            "[data-x]",
        ];
        for n in 1..=ids.len() {
            let p = path(&d, &ids[..n], &ix);
            let filter = exact_filter(&p);
            for s in selectors {
                let sel = sel(s);
                let mut budget = MatchBudget::new(1000);
                if matches(&sel, &p, &filter, &mut budget) {
                    assert!(Need::of(&sel).may_match(&p[n - 1], &filter), "{s} {n}");
                }
            }
        }
    }

    #[test]
    fn saturated_filter_false_positives_are_rejected_by_full_match() {
        let (d, ids) = chain();
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &ids, &ix);
        // Every slot non-zero: the filter answers "maybe" for everything.
        let mut f = AncestorFilter::default();
        let junk: Vec<u32> = (0..200_000u32)
            .map(|i| feature_hash(Feature::Class, &i.to_string()))
            .collect();
        f.insert_all(&junk);
        assert!(f.might_contain(feature_hash(Feature::Class, "absent")));
        let mut b = MatchBudget::new(1_000);
        for (s, want) in [
            (".absent span", false),
            ("ul span", false),
            ("div.t span", false),
            ("p .box span", false),
            ("#main > span", false),
            ("div > span", false),
            ("html span", true),
            ("#main.box > .t > span", true),
            ("html > div p span", true),
        ] {
            assert_eq!(matches(&sel(s), &p, &f, &mut b), want, "{s}");
            assert_eq!(matches(&sel(s), &p, &exact_filter(&p), &mut b), want, "{s}");
        }
    }

    #[test]
    fn ancestor_hashes_cover_left_compounds_only() {
        let s = sel("div.a > p#x span.b");
        assert!(
            s.ancestor_hashes
                .contains(&feature_hash(Feature::Tag, "div"))
        );
        assert!(
            s.ancestor_hashes
                .contains(&feature_hash(Feature::Class, "a"))
        );
        assert!(s.ancestor_hashes.contains(&feature_hash(Feature::Id, "x")));
        assert!(
            !s.ancestor_hashes
                .contains(&feature_hash(Feature::Class, "b"))
        );
        assert!(sel("span.b").ancestor_hashes.is_empty());
        let long = sel(".a .b .c .d .e .f .g .h .i .j span");
        assert_eq!(long.ancestor_hashes.len(), MAX_ANCESTOR_HASHES);
    }

    #[test]
    fn spent_budget_fails_ancestor_walks_only() {
        let (d, ids) = chain();
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &ids, &ix);
        let f = exact_filter(&p);
        let mut b = MatchBudget::new(0);
        assert!(matches(&sel("span"), &p, &f, &mut b));
        assert!(!matches(&sel("div span"), &p, &f, &mut b));
        assert!(!matches(&sel("p > span"), &p, &f, &mut b));
        // One step is enough for a parent check.
        let mut b = MatchBudget::new(1);
        assert!(matches(&sel("p > span"), &p, &f, &mut b));
    }

    // ---------- sibling combinators, structural and logical pseudo-classes ----------

    fn parse(s: &str) -> Result<Vec<Selector>, String> {
        parse_selector_list(&tokenize(s))
    }

    fn spec(s: &str) -> Specificity {
        sel(s).specificity
    }

    /// `ul` with children `li, "text", p, li.x, li, p`; returns the doc and the elements
    /// `[ul, li1, p2, li3, li4, p5]` (the text node sits between `li1` and `p2`).
    fn siblings() -> (Document, Vec<NodeId>) {
        let mut d = Document::new();
        let ul = d.create_element("ul", vec![]);
        let root = d.root();
        d.append_child(root, ul).unwrap();
        let mut ids = vec![ul];
        for (i, (name, class)) in [("li", ""), ("p", ""), ("li", "x"), ("li", ""), ("p", "")]
            .into_iter()
            .enumerate()
        {
            if i == 1 {
                d.append_text(ul, "text");
            }
            let attrs = if class.is_empty() {
                vec![]
            } else {
                vec![Attribute::new("class", class)]
            };
            let n = d.create_element(name, attrs);
            d.append_child(ul, n).unwrap();
            ids.push(n);
        }
        (d, ids)
    }

    /// Whether `ids[at]` (a child of `ids[0]`, or `ids[0]` itself for 0) matches `s`.
    fn matches_at(d: &Document, ids: &[NodeId], at: usize, s: &str) -> bool {
        let ix = SiblingIndex::build(d);
        let mut chain = vec![ids[0]];
        if at != 0 {
            chain.push(ids[at]);
        }
        let p = path(d, &chain, &ix);
        let f = exact_filter(&p);
        let mut b = MatchBudget::new(1_000_000);
        parse(s)
            .unwrap()
            .iter()
            .any(|sl| matches(sl, &p, &f, &mut b))
    }

    /// Indices (into `ids`, children only) of the elements matching `s`.
    fn hits(d: &Document, ids: &[NodeId], s: &str) -> Vec<usize> {
        (1..ids.len())
            .filter(|&i| matches_at(d, ids, i, s))
            .collect()
    }

    /// Whether `ids[at]` matches `s`, with the path `ids[..=at]` (so inheritance applies).
    fn matches_in(d: &Document, ids: &[NodeId], at: usize, s: &str) -> bool {
        let ix = SiblingIndex::build(d);
        let p = path(d, &ids[..=at], &ix);
        let f = exact_filter(&p);
        let mut b = MatchBudget::new(1_000);
        parse(s)
            .unwrap()
            .iter()
            .any(|sl| matches(sl, &p, &f, &mut b))
    }

    #[test]
    fn sibling_combinators_parse_with_and_without_spaces() {
        for s in [
            "a + b", "a+b", "a +b", "a+ b", "a ~ b", "a~b", "a ~b", "a~ b",
        ] {
            let sl = sel(s);
            assert_eq!(sl.parts.len(), 2, "{s}");
            let want = if s.contains('+') {
                Combinator::NextSibling
            } else {
                Combinator::SubsequentSibling
            };
            assert_eq!(sl.parts[1].combinator, want, "{s}");
        }
        let c = sel("a > b + c ~ d e");
        let kinds: Vec<_> = c.parts.iter().skip(1).map(|p| p.combinator).collect();
        assert_eq!(
            kinds,
            [
                Combinator::Child,
                Combinator::NextSibling,
                Combinator::SubsequentSibling,
                Combinator::Descendant
            ]
        );
    }

    #[test]
    fn invalid_sibling_selectors_are_rejected() {
        for s in [
            "+ a", "~ a", "a +", "a ~", "a + + b", "a ~ ~ b", "a ~= b", "a + > b",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
        // The whole list is invalid when one selector is.
        assert!(parse("a + b, c +").is_err());
    }

    #[test]
    fn sibling_specificity_is_the_sum_of_compounds() {
        assert_eq!(spec("a + b"), (0, 0, 2));
        assert_eq!(spec("a.x ~ #y"), (1, 1, 1));
    }

    #[test]
    fn next_and_subsequent_sibling_matching() {
        let (d, e) = siblings();
        // li1 p2 li3.x li4 p5
        assert_eq!(hits(&d, &e, "li + p"), [2, 5]);
        assert_eq!(hits(&d, &e, "li + li"), [4]);
        assert_eq!(hits(&d, &e, "li ~ p"), [2, 5]);
        assert_eq!(hits(&d, &e, "p ~ li"), [3, 4]);
        assert_eq!(hits(&d, &e, "li + *"), [2, 4, 5]);
        assert_eq!(hits(&d, &e, ".x + li"), [4]);
        assert_eq!(hits(&d, &e, "li + li + li"), Vec::<usize>::new());
        assert_eq!(hits(&d, &e, "li + p + li"), [3]);
        assert_eq!(hits(&d, &e, "p + li + li"), [4]);
        assert_eq!(hits(&d, &e, "li ~ li ~ p"), [5]);
        assert_eq!(hits(&d, &e, "p + .x ~ p"), [5]);
        // Ancestors of a sibling are the ancestors of the element.
        assert_eq!(hits(&d, &e, "ul > li + p"), [2, 5]);
        assert_eq!(hits(&d, &e, "body li + p"), Vec::<usize>::new());
        assert_eq!(hits(&d, &e, "ul li ~ p"), [2, 5]);
        // Nothing precedes the first child.
        assert!(!matches_at(&d, &e, 1, "* + li"));
        assert!(!matches_at(&d, &e, 1, "* ~ li"));
    }

    #[test]
    fn sibling_ancestor_hashes_only_cover_real_ancestors() {
        let s = sel("a.sib ~ b.anc c");
        assert!(
            s.ancestor_hashes
                .contains(&feature_hash(Feature::Class, "anc"))
        );
        assert!(
            !s.ancestor_hashes
                .contains(&feature_hash(Feature::Class, "sib"))
        );
        // `x` is an ancestor of the sibling `y`, hence of the subject.
        let s = sel("x y ~ z");
        assert!(s.ancestor_hashes.contains(&feature_hash(Feature::Tag, "x")));
        assert!(!s.ancestor_hashes.contains(&feature_hash(Feature::Tag, "y")));
        assert!(sel("a + b").ancestor_hashes.is_empty());
    }

    #[test]
    fn sibling_steps_are_capped() {
        let mut d = Document::new();
        let root = d.root();
        let ul = d.create_element("ul", vec![]);
        d.append_child(root, ul).unwrap();
        let mut ids = vec![ul];
        let first = d.create_element("i", vec![]);
        d.append_child(ul, first).unwrap();
        ids.push(first);
        for _ in 0..MAX_SIBLING_STEPS + 10 {
            let b = d.create_element("b", vec![]);
            d.append_child(ul, b).unwrap();
            ids.push(b);
        }
        // `ids[k]` for k >= 2 is the (k-1)th `b`, which is k siblings after the `i`.
        let near = ids[MAX_SIBLING_STEPS as usize];
        let far = *ids.last().unwrap();
        let ix = SiblingIndex::build(&d);
        let run = |node: NodeId, s: &str| {
            let p = path(&d, &[ul, node], &ix);
            let f = exact_filter(&p);
            let mut b = MatchBudget::new(u64::MAX);
            matches(&sel(s), &p, &f, &mut b)
        };
        assert!(run(near, "i ~ b"));
        assert!(!run(far, "i ~ b"), "beyond the sibling step cap");
        assert!(run(far, "b ~ b"), "a near sibling is found within the cap");
    }

    #[test]
    fn an_plus_b_parses() {
        let nth = |s: &str| match &sel(&format!(":nth-child({s})")).parts[0].compound.pseudos[..] {
            [Pseudo::Nth(n)] => (n.a, n.b),
            other => panic!("{s}: {other:?}"),
        };
        assert_eq!(nth("odd"), (2, 1));
        assert_eq!(nth("EVEN"), (2, 0));
        assert_eq!(nth("5"), (0, 5));
        assert_eq!(nth("+5"), (0, 5));
        assert_eq!(nth("-5"), (0, -5));
        assert_eq!(nth("n"), (1, 0));
        assert_eq!(nth("+n"), (1, 0));
        assert_eq!(nth("-n"), (-1, 0));
        assert_eq!(nth("2n"), (2, 0));
        assert_eq!(nth("2n+1"), (2, 1));
        assert_eq!(nth("2n + 1"), (2, 1));
        assert_eq!(nth("2n+ 1"), (2, 1));
        assert_eq!(nth("2n-1"), (2, -1));
        assert_eq!(nth("2n - 1"), (2, -1));
        assert_eq!(nth("2n -1"), (2, -1));
        assert_eq!(nth("2n- 1"), (2, -1));
        assert_eq!(nth("-n+3"), (-1, 3));
        assert_eq!(nth("-n-3"), (-1, -3));
        assert_eq!(nth("-2n+3"), (-2, 3));
        assert_eq!(nth("+2n+3"), (2, 3));
        assert_eq!(nth("n+3"), (1, 3));
        assert_eq!(nth("n-3"), (1, -3));
        assert_eq!(nth("N-3"), (1, -3));
        assert_eq!(nth("  3n + 2  "), (3, 2));
        assert_eq!(nth("0n+4"), (0, 4));
    }

    #[test]
    fn an_plus_b_rejects_garbage() {
        for arg in [
            "", " ", "n+", "n +", "2n+-1", "2n 3", "1.5n", "1.5", "2e1n", "+ n", "- n", "--n",
            "nn", "2n+1n", "2n+1 3", "foo", "odd even", "of", "n-a", "n--1", "-+n", "+-n", "2 n",
            "2n+", "n3", "2n+1.5", "#a", "\"x\"", "n,1", "2n(1)", "n+(1)", "n-1-1", "-n+", "odd+1",
            "3 4",
        ] {
            assert!(parse(&format!(":nth-child({arg})")).is_err(), "{arg:?}");
        }
        assert!(parse(":nth-child(").is_err());
        assert!(parse(":nth-child").is_err());
        assert!(parse(":nth-child()").is_err());
    }

    #[test]
    fn huge_an_plus_b_numbers_saturate_without_overflow() {
        let big = "9".repeat(400);
        let (d, e) = siblings();
        for s in [
            format!(":nth-child({big}n+{big})"),
            format!(":nth-child(-{big}n-{big})"),
            format!(":nth-child({big}n-{big})"),
            format!(":nth-child(n-{big})"),
            format!(":nth-child({big})"),
            format!(":nth-last-of-type(-n-{big})"),
            format!(":nth-last-of-type(n+{big})"),
        ] {
            // Parses (the values saturate) and matches without overflow.
            assert_eq!(parse(&s).unwrap().len(), 1, "{s}");
            let _ = hits(&d, &e, &s);
        }
        // `n-<huge>` is every position; `-n-<huge>` and a huge constant are none.
        assert_eq!(hits(&d, &e, &format!(":nth-child(n-{big})")).len(), 5);
        assert!(hits(&d, &e, &format!(":nth-child(-n-{big})")).is_empty());
        assert!(hits(&d, &e, &format!(":nth-child({big})")).is_empty());
        let nth = |a: i64, b: i64| Nth {
            a,
            b,
            from_end: false,
            of_type: false,
        };
        assert!(!nth(i64::MIN, i64::MIN).matches_position(1));
        assert!(!nth(i64::MAX, i64::MIN).matches_position(u32::MAX));
        assert!(nth(-1, i64::MAX).matches_position(u32::MAX));
        assert!(nth(i64::MIN, 1).matches_position(1));
        assert!(!nth(i64::MIN, 1).matches_position(2));
        assert!(nth(1, i64::MIN).matches_position(7));
    }

    #[test]
    fn nth_matches_position_semantics() {
        let m = |a: i64, b: i64| -> Vec<u32> {
            let n = Nth {
                a,
                b,
                from_end: false,
                of_type: false,
            };
            (1..=10).filter(|&p| n.matches_position(p)).collect()
        };
        assert_eq!(m(2, 1), [1, 3, 5, 7, 9]);
        assert_eq!(m(2, 0), [2, 4, 6, 8, 10]);
        assert_eq!(m(-1, 3), [1, 2, 3]);
        assert_eq!(m(0, 5), [5]);
        assert_eq!(m(1, 0), (1..=10).collect::<Vec<_>>());
        assert_eq!(m(3, -1), [2, 5, 8]);
        assert_eq!(m(-2, 0), Vec::<u32>::new());
        assert_eq!(m(0, 0), Vec::<u32>::new());
        assert_eq!(m(0, -3), Vec::<u32>::new());
        assert_eq!(m(10, 0), [10]);
    }

    #[test]
    fn structural_pseudo_classes_match() {
        let (d, e) = siblings();
        // li1 p2 li3.x li4 p5; li are 1, 3, 4 and p are 2, 5.
        assert_eq!(hits(&d, &e, ":first-child"), [1]);
        assert_eq!(hits(&d, &e, ":last-child"), [5]);
        assert_eq!(hits(&d, &e, ":only-child"), Vec::<usize>::new());
        assert_eq!(hits(&d, &e, ":first-of-type"), [1, 2]);
        assert_eq!(hits(&d, &e, ":last-of-type"), [4, 5]);
        assert_eq!(hits(&d, &e, ":only-of-type"), Vec::<usize>::new());
        assert_eq!(hits(&d, &e, ":nth-child(2)"), [2]);
        assert_eq!(hits(&d, &e, ":nth-child(odd)"), [1, 3, 5]);
        assert_eq!(hits(&d, &e, ":nth-child(-n+2)"), [1, 2]);
        assert_eq!(hits(&d, &e, ":nth-child(n+4)"), [4, 5]);
        assert_eq!(hits(&d, &e, ":nth-last-child(1)"), [5]);
        assert_eq!(hits(&d, &e, ":nth-last-child(2n)"), [2, 4]);
        assert_eq!(hits(&d, &e, ":nth-of-type(2)"), [3, 5]);
        assert_eq!(hits(&d, &e, "li:nth-of-type(odd)"), [1, 4]);
        assert_eq!(hits(&d, &e, ":nth-last-of-type(1)"), [4, 5]);
        assert_eq!(hits(&d, &e, "li:nth-last-of-type(2)"), [3]);
        assert_eq!(hits(&d, &e, ":NTH-CHILD(2n+1)"), [1, 3, 5]);
        // Combined with other simple selectors and combinators.
        assert_eq!(hits(&d, &e, ".x:nth-child(3)"), [3]);
        assert_eq!(hits(&d, &e, "li:first-child + p"), [2]);
        assert_eq!(hits(&d, &e, ":first-child ~ :last-child"), [5]);
    }

    #[test]
    fn only_child_and_only_of_type() {
        let mut d = Document::new();
        let root = d.root();
        let ul = d.create_element("ul", vec![]);
        d.append_child(root, ul).unwrap();
        let a = d.create_element("li", vec![]);
        let b = d.create_element("p", vec![]);
        d.append_child(ul, a).unwrap();
        d.append_child(ul, b).unwrap();
        let only = d.create_element("div", vec![]);
        d.append_child(a, only).unwrap();
        let e = [ul, a, b];
        assert_eq!(hits(&d, &e, ":only-of-type"), [1, 2]);
        assert_eq!(hits(&d, &e, ":only-child"), Vec::<usize>::new());
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &[ul, a, only], &ix);
        let f = exact_filter(&p);
        let mut bud = MatchBudget::new(100);
        assert!(matches(&sel(":only-child"), &p, &f, &mut bud));
        assert!(matches(&sel("li > :only-of-type"), &p, &f, &mut bud));
    }

    #[test]
    fn structural_specificity() {
        assert_eq!(spec(":first-child"), (0, 1, 0));
        assert_eq!(spec("li:last-child"), (0, 1, 1));
        assert_eq!(spec(":only-child"), (0, 1, 0));
        assert_eq!(spec(":nth-child(2n+1)"), (0, 1, 0));
        assert_eq!(spec("p:nth-last-of-type(odd)"), (0, 1, 1));
        assert_eq!(spec(":root:first-child"), (0, 2, 0));
    }

    #[test]
    fn unsupported_structural_syntax_is_rejected() {
        assert!(parse(":nth-of-type(2 of .x)").is_err());
        assert!(parse(":nth-last-of-type(odd of li)").is_err());
        assert!(parse(":first-child(2)").is_err());
        assert!(parse(":nth-col(2)").is_err());
        assert!(parse(":nth-child(2n+1) > ").is_err());
        let err = parse(":nth-of-type(2 of .x)").unwrap_err();
        assert!(err.contains("of S"), "{err}");
    }

    #[test]
    fn logical_pseudo_classes_specificity() {
        assert_eq!(spec(":where(#a, .b) p"), (0, 0, 1));
        assert_eq!(spec(":where(#a)"), (0, 0, 0));
        assert_eq!(spec(":is(#a, .b, p)"), (1, 0, 0));
        assert_eq!(spec(":is(.b, p)"), (0, 1, 0));
        assert_eq!(spec(":is(p, span)"), (0, 0, 1));
        assert_eq!(spec(":not(#a, .b)"), (1, 0, 0));
        assert_eq!(spec("div:not(.a)"), (0, 1, 1));
        assert_eq!(spec("a:not(:first-child)"), (0, 1, 1));
        assert_eq!(spec(":not(:is(.a, #b))"), (1, 0, 0));
        assert_eq!(spec(":not(:where(#b))"), (0, 0, 0));
        assert_eq!(spec(".a:is(.b.c)"), (0, 3, 0));
    }

    #[test]
    fn pseudo_elements_parse_only_at_the_end() {
        let pe = |s: &str| parse(s).unwrap().pop().unwrap().pseudo_element;
        assert_eq!(pe("p::before"), Some(PseudoElement::Before));
        assert_eq!(pe("p::after"), Some(PseudoElement::After));
        assert_eq!(pe("p:before"), Some(PseudoElement::Before));
        assert_eq!(pe("p:AFTER"), Some(PseudoElement::After));
        assert_eq!(pe("P::Before"), Some(PseudoElement::Before));
        assert_eq!(pe("::before"), Some(PseudoElement::Before));
        assert_eq!(pe(":after"), Some(PseudoElement::After));
        assert_eq!(
            pe("ul > li.x:first-child::after"),
            Some(PseudoElement::After)
        );
        assert_eq!(pe("a ::before"), Some(PseudoElement::Before));
        assert_eq!(pe("li::marker"), Some(PseudoElement::Marker));
        assert_eq!(pe("::marker"), Some(PseudoElement::Marker));
        assert_eq!(pe("p::selection"), Some(PseudoElement::Selection));
        assert_eq!(pe("::SELECTION"), Some(PseudoElement::Selection));
        assert_eq!(pe("input::placeholder"), Some(PseudoElement::Placeholder));
        assert_eq!(
            pe("textarea::PLACEHOLDER"),
            Some(PseudoElement::Placeholder)
        );
        assert_eq!(pe("::placeholder"), Some(PseudoElement::Placeholder));
        assert_eq!(
            pe("input::file-selector-button"),
            Some(PseudoElement::FileSelectorButton)
        );
        assert_eq!(
            pe("::FILE-SELECTOR-BUTTON"),
            Some(PseudoElement::FileSelectorButton)
        );
        // User action pseudo-classes may follow it and stay on the originating element.
        assert_eq!(
            pe("input::file-selector-button:hover"),
            Some(PseudoElement::FileSelectorButton)
        );
        assert_eq!(
            pe("input::file-selector-button:focus-visible"),
            Some(PseudoElement::FileSelectorButton)
        );
        for state in ["hover", "active", "focus", "focus-visible", "focus-within"] {
            let s = parse(&format!("input::file-selector-button:{state}")).unwrap();
            assert!(
                s[0].parts[0]
                    .compound
                    .pseudos
                    .iter()
                    .any(|p| matches!(p, Pseudo::State(_))),
                "{state}"
            );
        }
        assert!(parse("p:selection").is_err());
        assert!(parse("p::selection b").is_err());
        assert_eq!(pe("LI::MARKER"), Some(PseudoElement::Marker));
        assert_eq!(pe("ul > li.x::marker"), Some(PseudoElement::Marker));
        assert_eq!(pe("p::first-letter"), Some(PseudoElement::FirstLetter));
        assert_eq!(pe("p:first-letter"), Some(PseudoElement::FirstLetter));
        assert_eq!(pe("P:FIRST-LETTER"), Some(PseudoElement::FirstLetter));
        assert_eq!(pe("::first-letter"), Some(PseudoElement::FirstLetter));
        assert_eq!(
            pe("div > p.x::First-Letter"),
            Some(PseudoElement::FirstLetter)
        );
        assert_eq!(pe("p::first-line"), Some(PseudoElement::FirstLine));
        assert_eq!(pe("p:first-line"), Some(PseudoElement::FirstLine));
        assert_eq!(pe("P:FIRST-LINE"), Some(PseudoElement::FirstLine));
        assert_eq!(pe("::first-line"), Some(PseudoElement::FirstLine));
        assert_eq!(pe("div > p.x::First-Line"), Some(PseudoElement::FirstLine));
        assert_eq!(pe("p"), None);
        // The rest of the selector is kept: `a ::before` is `a *::before`.
        assert_eq!(parse("a ::before").unwrap()[0].parts.len(), 2);
        let l = parse("a::before, b").unwrap();
        assert_eq!(
            (l[0].pseudo_element, l[1].pseudo_element),
            (Some(PseudoElement::Before), None)
        );
        for s in [
            "p::before b",
            "p::before > b",
            "p::before + b",
            "p::before:hover",
            "p::before:first-child",
            "p::before::after",
            "p::before.x",
            "p::before[a]",
            "p:before:after",
            "p:marker",
            "li::marker::before",
            "li::before::marker",
            "li::marker:hover",
            "li::marker b",
            "li::marker.x",
            ":not(::marker)",
            "p::unknown-pseudo-element",
            "p::after(1)",
            "p::",
            "p:",
            "p:::before",
            "p:placeholder",
            "p:PLACEHOLDER",
            "p:file-selector-button",
            "p::file-selector-button b",
            "p::file-selector-button.x",
            "p::file-selector-button[a]",
            "p::file-selector-button::before",
            "p::file-selector-button:hover b",
            "p::file-selector-button:first-child",
            "p::file-selector-button:hover:first-child",
            "p::file-selector-button:hover:hover::after",
            "p::file-selector-button(1)",
            "p::placeholder b",
            "p::placeholder:hover",
            "p::placeholder::before",
            "p::placeholder.x",
            "p::placeholder[a]",
            ":not(::placeholder)",
            "p::placeholder(1)",
            "p::first-letter b",
            "p::first-letter > b",
            "p::first-letter:hover",
            "p::first-letter:first-child",
            "p::first-letter::before",
            "p::first-letter.x",
            "p:first-letter:after",
            "p::before::first-letter",
            "p:first-letter b",
            "p::first-letters",
            "p::first-letter(1)",
            ":not(::first-letter)",
            "p::first-line span",
            "p::first-line > span",
            "p::first-line + p",
            "p::first-line:hover",
            "p::first-line:first-child",
            "p::first-line::before",
            "p::first-line::first-letter",
            "p::first-letter::first-line",
            "p::first-line.x",
            "p::first-line[a]",
            "p:first-line:after",
            "p::before::first-line",
            "p:first-line b",
            "p::first-lines",
            "p::first-line(1)",
            ":not(::first-line)",
            ":not(::before)",
            ":not(p::before)",
            "p:nth-child(1 of a::before)",
            "p:nth-child(1 of ::before)",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn pseudo_element_specificity_is_a_type_selector() {
        assert_eq!(spec("p::before"), (0, 0, 2));
        assert_eq!(spec("::before"), (0, 0, 1));
        assert_eq!(spec(".a::after"), (0, 1, 1));
        assert_eq!(spec("#a > p.b:first-child:before"), (1, 2, 2));
        assert_eq!(spec("a ::after"), (0, 0, 2));
        assert_eq!(spec("li::marker"), (0, 0, 2));
        assert_eq!(spec("p::first-letter"), (0, 0, 2));
        assert_eq!(spec(".a:first-letter"), (0, 1, 1));
        assert_eq!(spec("p::first-line"), (0, 0, 2));
        assert_eq!(spec(".a:first-line"), (0, 1, 1));
        assert_eq!(spec("#a li.b::marker"), (1, 1, 2));
        assert_eq!(spec("input::file-selector-button"), (0, 0, 2));
        assert_eq!(spec("input::file-selector-button:hover"), (0, 1, 2));
    }

    #[test]
    fn the_end_of_the_text_closes_what_is_open() {
        for s in [
            ":is(",
            ":is(a",
            ":where(a b",
            ":not(a",
            ":not(a b",
            ":has(p",
            "p:has(> a",
            "[a=b",
            "[a=b i",
            "[a='b",
            ":lang(en",
            ":nth-child(2n+1",
            ":nth-child(2n+1 of .x",
        ] {
            assert!(parse(s).is_ok(), "{s}");
        }
    }

    #[test]
    fn invalid_logical_pseudo_classes_are_rejected() {
        for s in [
            ":not()",
            ":not(,)",
            ":not(a,)",
            ":not(",
            ":not(::before)",
            ":not(:unknown-link-state)",
            ":has(::before)",
            ":has(:has(a))",
            ":not(a) :bogus",
            ":not(1)",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn logical_pseudo_classes_match() {
        let (d, e) = siblings();
        // li1 p2 li3.x li4 p5
        assert_eq!(hits(&d, &e, "li:not(.x)"), [1, 4]);
        assert_eq!(hits(&d, &e, ":not(li)"), [2, 5]);
        assert_eq!(hits(&d, &e, ":not(li, p)"), Vec::<usize>::new());
        assert_eq!(hits(&d, &e, ":not(.x, p)"), [1, 4]);
        assert_eq!(hits(&d, &e, ":is(p, .x)"), [2, 3, 5]);
        assert_eq!(hits(&d, &e, ":where(p, .x):last-child"), [5]);
        assert_eq!(hits(&d, &e, ":is(li:first-child, p:last-child)"), [1, 5]);
        assert_eq!(
            hits(&d, &e, ":not(:first-child):not(:last-child)"),
            [2, 3, 4]
        );
        assert_eq!(hits(&d, &e, ":not(:not(.x))"), [3]);
        assert_eq!(hits(&d, &e, ":is(:is(:is(.x)))"), [3]);
        assert_eq!(hits(&d, &e, "li:not(:nth-child(odd))"), [4]);
        assert_eq!(hits(&d, &e, ":is(.x) + :is(li)"), [4]);
        assert_eq!(hits(&d, &e, ":not(.x) ~ :where(.x)"), [3]);
        assert_eq!(hits(&d, &e, ":is(ul) > li"), [1, 3, 4]);
        assert_eq!(hits(&d, &e, ":not(ul) > li"), Vec::<usize>::new());
        assert_eq!(hits(&d, &e, "*:not([class]) + li"), [3]);
        assert_eq!(hits(&d, &e, ":not([class=x])"), [1, 2, 4, 5]);
        assert!(matches_at(&d, &e, 0, ":not(.x)"));
        assert!(matches_at(&d, &e, 0, ":is(ul)"));
    }

    #[test]
    fn nesting_depth_is_capped() {
        let nest = |depth: usize| {
            let mut s = String::from("a");
            for _ in 0..depth {
                s = format!(":not({s})");
            }
            s
        };
        assert!(parse(&nest(MAX_NESTING)).is_ok());
        let err = parse(&nest(MAX_NESTING + 1)).unwrap_err();
        assert!(err.contains("nested deeper"), "{err}");
        assert!(parse(&nest(5_000)).is_err());
        let mixed = ":is(:where(:not(:is(:where(:not(:is(:where(a))))))))";
        assert!(parse(mixed).is_ok());
        assert!(parse(&format!(":is({mixed})")).is_err());
        // Siblings do not add depth.
        assert!(parse(&":not(a)".repeat(100)).is_ok());
    }

    #[test]
    fn selector_size_is_capped() {
        let big = format!(":is({})", vec!["a"; MAX_SELECTOR_NODES + 1].join(","));
        let err = parse(&big).unwrap_err();
        assert!(err.contains("too complex"), "{err}");
        let ok = format!(":is({})", vec!["a"; MAX_SELECTOR_NODES - 1].join(","));
        assert!(parse(&ok).is_ok());
    }

    #[test]
    fn root_and_first_child_still_work() {
        let (d, ids) = chain();
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &ids, &ix);
        let f = exact_filter(&p);
        let mut b = MatchBudget::new(100);
        assert!(matches(&sel("span:first-child"), &p, &f, &mut b));
        assert!(matches(&sel("div p > span:first-child"), &p, &f, &mut b));
        let p2 = path(&d, &ids[..2], &ix);
        let f2 = exact_filter(&p2);
        assert!(matches(&sel("html > div:first-child"), &p2, &f2, &mut b));
        assert!(!matches(&sel("html > div:root"), &p2, &f2, &mut b));
        let p1 = path(&d, &ids[..1], &ix);
        assert!(matches(
            &sel(":root:first-child"),
            &p1,
            &exact_filter(&p1),
            &mut b
        ));
    }

    /// Whether `selector` matches an element with the given attributes.
    fn attr_match(attrs: &[(&str, &str)], selector: &str) -> bool {
        let mut d = Document::new();
        let root = d.root();
        let attrs = attrs.iter().map(|(n, v)| Attribute::new(*n, *v)).collect();
        let e = d.create_element("div", attrs);
        d.append_child(root, e).unwrap();
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &[e], &ix);
        let f = exact_filter(&p);
        let mut b = MatchBudget::new(1_000);
        matches(&sel(selector), &p, &f, &mut b)
    }

    fn attr_of(s: &str) -> AttrSelector {
        sel(s).parts[0].compound.attrs[0].clone()
    }

    #[test]
    fn attribute_operators_and_flags_parse() {
        for (src, op, ci) in [
            ("[a]", AttrOp::Exists, false),
            ("[a=b]", AttrOp::Equals("b".into()), false),
            ("[a~=b]", AttrOp::Includes("b".into()), false),
            ("[a|=b]", AttrOp::DashMatch("b".into()), false),
            ("[a^=b]", AttrOp::Prefix("b".into()), false),
            ("[a$=b]", AttrOp::Suffix("b".into()), false),
            ("[a*=b]", AttrOp::Substring("b".into()), false),
            ("[a^=\"\"]", AttrOp::Prefix(String::new()), false),
            ("[a$='x y']", AttrOp::Suffix("x y".into()), false),
            ("[ a  |=  \"b\"  ]", AttrOp::DashMatch("b".into()), false),
            ("[a=b i]", AttrOp::Equals("b".into()), true),
            ("[a=b I]", AttrOp::Equals("b".into()), true),
            ("[a=b s]", AttrOp::Equals("b".into()), false),
            ("[a=b S]", AttrOp::Equals("b".into()), false),
            ("[a=\"b\"i]", AttrOp::Equals("b".into()), true),
            ("[a=\"b\"   s ]", AttrOp::Equals("b".into()), false),
            ("[a*=b\ti]", AttrOp::Substring("b".into()), true),
            ("[A=b]", AttrOp::Equals("b".into()), false),
        ] {
            let a = attr_of(src);
            assert_eq!(a.op, op, "{src}");
            assert_eq!(a.case_insensitive, ci, "{src}");
            assert_eq!(a.name, "a", "{src}");
        }
        // The value `i` is a value, not a flag.
        assert_eq!(attr_of("[a=i]").op, AttrOp::Equals("i".into()));
        assert!(!attr_of("[a=i]").case_insensitive);
    }

    #[test]
    fn invalid_attribute_selectors_are_rejected() {
        for bad in [
            "[a=b x]",
            "[a=b ii]",
            "[a=b i s]",
            "[a=b i i]",
            "[a=\"b\" 1]",
            "[a i]",
            "[a=]",
            "[a^=]",
            "[a^ =b]",
            "[a| =b]",
            "[a*b]",
            "[a$b]",
            "[a!=b]",
            "[=b]",
            "[a=1]",
            "[a=b i c]",
            "[a|b=c]",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn attribute_operators_match() {
        let m = |v: &str, s: &str| attr_match(&[("a", v)], s);
        // |=
        assert!(m("en", "[a|=en]"));
        assert!(m("en-US", "[a|=en]"));
        assert!(!m("english", "[a|=en]"));
        assert!(!m("en_US", "[a|=en]"));
        assert!(!m("e", "[a|=en]"));
        assert!(!m("xen-US", "[a|=en]"));
        assert!(m("", "[a|=\"\"]"), "empty equals empty for |=");
        assert!(m("-x", "[a|=\"\"]"));
        assert!(!m("x", "[a|=\"\"]"));
        // ^=
        assert!(m("foobar", "[a^=foo]"));
        assert!(m("foo", "[a^=foo]"));
        assert!(!m("fo", "[a^=foo]"));
        assert!(!m("xfoo", "[a^=foo]"));
        // $=
        assert!(m("foobar", "[a$=bar]"));
        assert!(m("bar", "[a$=bar]"));
        assert!(!m("ba", "[a$=bar]"));
        assert!(!m("barx", "[a$=bar]"));
        // *=
        assert!(m("foobarbaz", "[a*=bar]"));
        assert!(!m("foobaz", "[a*=bar]"));
        // Empty values never match ^= $= *=.
        for v in ["", "x"] {
            assert!(!m(v, "[a^=\"\"]"));
            assert!(!m(v, "[a$=\"\"]"));
            assert!(!m(v, "[a*=\"\"]"));
        }
        // Multi-byte values never slice inside a character.
        assert!(m("h\u{e9}llo", "[a^=\"h\u{e9}\"]"));
        assert!(m("h\u{e9}llo", "[a$=\"\u{e9}llo\"]"));
        assert!(!m("\u{e9}", "[a^=e]"));
        assert!(!m("\u{e9}x", "[a|=e]"));
        // Missing attribute.
        assert!(!attr_match(&[("b", "x")], "[a^=x]"));
        // `=` and `~=` still behave.
        assert!(m("a b", "[a~=b]"));
        assert!(m("a b", "[a=\"a b\"]"));
        assert!(!m("ab", "[a~=b]"));
    }

    #[test]
    fn attribute_case_flags() {
        let m = |v: &str, s: &str| attr_match(&[("a", v)], s);
        assert!(!m("Foo", "[a=foo]"));
        assert!(m("Foo", "[a=foo i]"));
        assert!(m("Foo", "[a=FOO I]"));
        assert!(!m("Foo", "[a=foo s]"));
        assert!(m("Foo", "[a=Foo s]"));
        assert!(m("a BAR c", "[a~=bar i]"));
        assert!(!m("a BAR c", "[a~=bar]"));
        assert!(m("EN-us", "[a|=en i]"));
        assert!(!m("EN-us", "[a|=en]"));
        assert!(m("FOObar", "[a^=foo i]"));
        assert!(m("fooBAR", "[a$=bar i]"));
        assert!(m("fooBARbaz", "[a*=bar i]"));
        assert!(!m("fooBARbaz", "[a*=bar s]"));
        // ASCII only: non-ASCII letters keep their case.
        assert!(!m("\u{c9}", "[a=\"\u{e9}\" i]"));
        // Attribute names match ASCII case-insensitively (all elements, like
        // `ElementData::attr`); the selector name is lower-cased at parse time.
        assert!(attr_match(&[("DATA-X", "v")], "[data-x=v]"));
        assert!(attr_match(&[("data-x", "v")], "[DATA-X=v]"));
        // Value case is independent of name case.
        assert!(!attr_match(&[("data-x", "V")], "[DATA-X=v]"));
    }

    #[test]
    fn attribute_specificity_is_one_class_each() {
        assert_eq!(spec("[a|=b]"), (0, 1, 0));
        assert_eq!(spec("[a^=b i][c$=d]"), (0, 2, 0));
    }

    /// `ul` with children, returning `[ul, c1, c2, ...]`; each child is `(tag, class)`.
    fn kids(spec: &[(&str, &str)]) -> (Document, Vec<NodeId>) {
        let mut d = Document::new();
        let root = d.root();
        let ul = d.create_element("ul", vec![]);
        d.append_child(root, ul).unwrap();
        let mut ids = vec![ul];
        for (tag, class) in spec {
            let attrs = if class.is_empty() {
                vec![]
            } else {
                vec![Attribute::new("class", *class)]
            };
            let n = d.create_element(tag, attrs);
            d.append_child(ul, n).unwrap();
            ids.push(n);
        }
        (d, ids)
    }

    #[test]
    fn nth_child_of_parses() {
        let ok = |s: &str| {
            let sl = sel(s);
            match &sl.parts[0].compound.pseudos[..] {
                [Pseudo::NthOf { nth, of }] => (nth.a, nth.b, nth.from_end, of.len()),
                other => panic!("{s}: {other:?}"),
            }
        };
        assert_eq!(ok(":nth-child(2n+1 of .x)"), (2, 1, false, 1));
        assert_eq!(ok(":nth-child(odd of .x, li)"), (2, 1, false, 2));
        assert_eq!(ok(":nth-last-child(1 of p)"), (0, 1, true, 1));
        assert_eq!(
            ok(":nth-child(  even   of   li.a  ,  p )"),
            (2, 0, false, 2)
        );
        assert_eq!(ok(":NTH-CHILD(-n+3 OF *)"), (-1, 3, false, 1));
        assert_eq!(ok(":nth-child(n of :not(.a))"), (1, 0, false, 1));
        assert_eq!(ok(":nth-child(2n+1 of .x > p)"), (2, 1, false, 1));
        assert_eq!(ok(":nth-child(1 of .x p, a + b ~ c)"), (0, 1, false, 2));
        assert_eq!(
            ok(":nth-last-child(1 of ul > li:not(.a b))"),
            (0, 1, true, 1)
        );
        for bad in [
            ":nth-child(of .x)",
            ":nth-child(2n+1 of)",
            ":nth-child(2n+1 of )",
            ":nth-child(2n+1 of .x >)",
            ":nth-child(2n+1 of .x p,)",
            ":nth-child(2n+1 of > p)",
            ":nth-child(2n+1 of .a, .b:unknown)",
            ":nth-child(2n+1 of .a p::before)",
            ":has(:nth-child(2n+1 of :has(a)))",
            ":nth-child(2n+1 of .x,)",
            ":nth-child(2n+1 of ,.x)",
            ":nth-child(2n+1of .x)",
            ":nth-child(foo of .x)",
            ":nth-of-type(2n+1 of .x)",
            ":nth-last-of-type(1 of p)",
            ":nth-child(2n+1 of ::before)",
            ":nth-child(2n+1 of :unknown-link-state)",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        // Parentheses inside S are fine and the `)` after them closes the pseudo-class.
        assert!(parse(":nth-child(1 of :is(.a, .b)):first-child").is_ok());
        // Nesting depth is shared with :is() etc.
        let mut deep = String::from(".x");
        for _ in 0..MAX_NESTING {
            deep = format!(":nth-child(1 of {deep})");
        }
        assert!(parse(&deep).is_ok());
        assert!(parse(&format!(":nth-child(1 of {deep})")).is_err());
        let mut mixed = String::from(".x");
        for i in 0..=MAX_NESTING {
            mixed = if i % 2 == 0 {
                format!(":is({mixed})")
            } else {
                format!(":nth-child(1 of {mixed})")
            };
        }
        assert!(parse(&mixed).is_err());
    }

    // ---------- `:dir()` ----------

    #[test]
    fn dir_matches_the_directionality() {
        let mut d = Document::new();
        let root = d.root();
        let mut el = |parent, name: &str, dir: Option<&str>, text: &str| {
            let attrs = dir.map(|v| Attribute::new("dir", v)).into_iter().collect();
            let e = d.create_element(name, attrs);
            d.append_child(parent, e).unwrap();
            let t = d.create_text(text);
            d.append_child(e, t).unwrap();
            e
        };
        let html = el(root, "html", None, "");
        let rtl = el(html, "p", Some("RTL"), "a");
        let inner = el(rtl, "b", Some("sideways"), "a");
        let ltr = el(rtl, "i", Some("ltr"), "\u{5d0}");
        let auto = el(html, "p", Some("auto"), "1 \u{5d0}");
        let below = el(auto, "b", None, "abc");
        let bdi = el(html, "bdi", None, "\u{5d0}");
        let is = |ids: &[NodeId], s: &str| matches_in(&d, ids, ids.len() - 1, s);
        for (ids, rtl) in [
            (&[html][..], false),
            (&[html, rtl], true),
            (&[html, rtl, inner], true),
            (&[html, rtl, ltr], false),
            (&[html, auto], true),
            (&[html, auto, below], true),
            (&[html, bdi], true),
        ] {
            assert_eq!(is(ids, ":dir(rtl)"), rtl, "{ids:?}");
            assert_eq!(is(ids, ":DIR( LTR )"), !rtl, "{ids:?}");
            assert_eq!(is(ids, ":not(:dir(rtl))"), !rtl, "{ids:?}");
            assert!(!is(ids, ":dir(up)"));
        }
        assert!(is(&[html, rtl, inner], ":dir(rtl) > b"));
        assert!(is(&[html], ":has(p:dir(rtl))"));
        for bad in [
            ":dir()",
            ":dir(1)",
            ":dir(ltr, rtl)",
            ":dir(ltr rtl)",
            ":dir(\"ltr\")",
            ":dir",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(parse("p:dir(rtl)").unwrap()[0].specificity, (0, 1, 1));
    }

    // ---------- `:lang()` ----------

    /// `html[lang=en-US] > div > span[lang=fr-CH] > em`, plus `b[lang=""]` inside the span
    /// and `i[xml=lang=de-DE]` inside the div; returns the doc and
    /// `[html, div, span, em, b, i]`.
    fn lang_chain() -> (Document, Vec<NodeId>) {
        let mut d = Document::new();
        let root = d.root();
        let mut ids = Vec::new();
        let html = d.create_element("html", vec![Attribute::new("lang", "en-US")]);
        d.append_child(root, html).unwrap();
        ids.push(html);
        let div = d.create_element("div", vec![]);
        d.append_child(html, div).unwrap();
        ids.push(div);
        let span = d.create_element("span", vec![Attribute::new("lang", "fr-CH")]);
        d.append_child(div, span).unwrap();
        ids.push(span);
        let em = d.create_element("em", vec![]);
        d.append_child(span, em).unwrap();
        ids.push(em);
        let b = d.create_element("b", vec![Attribute::new("lang", "")]);
        d.append_child(span, b).unwrap();
        ids.push(b);
        let i = d.create_element("i", vec![Attribute::new("xml:lang", "de-DE")]);
        d.append_child(div, i).unwrap();
        ids.push(i);
        (d, ids)
    }

    #[test]
    fn lang_matches_the_inherited_content_language() {
        let (d, ids) = lang_chain();
        // The html element's language reaches its descendants.
        assert!(matches_in(&d, &ids, 1, ":lang(en)"));
        assert!(matches_in(&d, &ids, 1, ":lang(en-US)"));
        assert!(matches_in(&d, &ids, 1, ":lang(\"EN-us\")"));
        assert!(!matches_in(&d, &ids, 1, ":lang(fr)"));
        // The nearest `lang` attribute wins, and its descendants inherit it.
        assert!(matches_in(&d, &ids, 2, ":lang(fr)"));
        assert!(matches_in(&d, &ids, 2, ":lang(fr-CH)"));
        assert!(!matches_in(&d, &ids, 2, ":lang(en)"));
        assert!(matches_in(&d, &ids, 3, ":lang(fr)"));
        assert!(!matches_in(&d, &ids, 3, ":lang(en-US)"));
        // A list matches when one range does.
        assert!(matches_in(&d, &ids, 2, ":lang(de, nl, fr)"));
        assert!(matches_in(&d, &ids, 2, ":lang(\"de\", \"nl\", \"fr-CH\")"));
        assert!(!matches_in(&d, &ids, 2, ":lang(de, nl)"));
        // `*` in the range, and a script subtag the range leaves out (RFC 4647 §3.3.2).
        assert!(matches_in(&d, &ids, 2, ":lang(\"*-CH\")"));
        assert!(matches_in(&d, &ids, 2, ":lang(\"fr-*-CH\")"));
        // `xml:lang` is read too.
        assert!(matches_in(&d, &ids, 5, ":lang(de)"));
        assert!(matches_in(&d, &ids, 5, ":lang(de-DE)"));
    }

    #[test]
    fn lang_unknown_when_no_language_is_known() {
        let (d, ids) = lang_chain();
        // An empty `lang` is an explicitly unknown language: it does not inherit.
        assert!(!matches_in(&d, &ids, 4, ":lang(fr)"));
        assert!(!matches_in(&d, &ids, 4, ":lang(\"\")"));
        // No `lang` anywhere.
        let mut e = Document::new();
        let root = e.root();
        let p = e.create_element("p", vec![]);
        e.append_child(root, p).unwrap();
        assert!(!matches_in(&e, &[p], 0, ":lang(en)"));
        assert!(!matches_in(&e, &[p], 0, ":lang(\"*\")"));
    }

    #[test]
    fn lang_on_a_light_sibling_is_looked_up() {
        let mut d = Document::new();
        let root = d.root();
        let html = d.create_element("html", vec![Attribute::new("lang", "fr")]);
        d.append_child(root, html).unwrap();
        let div = d.create_element("div", vec![]);
        d.append_child(html, div).unwrap();
        let p = d.create_element("p", vec![]);
        d.append_child(div, p).unwrap();
        let span = d.create_element("span", vec![]);
        d.append_child(div, span).unwrap();
        let ix = SiblingIndex::build(&d);
        // `p` is only visited as a light element in the sibling walk.
        let path = path(&d, &[html, div, span], &ix);
        let f = exact_filter(&path);
        let mut b = MatchBudget::new(1_000);
        assert!(matches(&sel("p:lang(fr) + span"), &path, &f, &mut b));
        let mut b = MatchBudget::new(1_000);
        assert!(!matches(&sel("p:lang(de) + span"), &path, &f, &mut b));
    }

    #[test]
    fn language_tags_are_truncated_at_subtag_boundaries() {
        // Within both caps: unchanged, however odd.
        for tag in ["en", "en-US", "zh-Hant-x-foo", "en-a", "-", "x-"] {
            assert_eq!(truncate_language_tag(tag), tag);
        }
        let max = "a".repeat(MAX_LANG_TAG_BYTES);
        assert_eq!(truncate_language_tag(&max), max);
        let at_cap = format!("en-{}", "b".repeat(MAX_LANG_TAG_BYTES - 3));
        assert_eq!(truncate_language_tag(&at_cap), at_cap);
        // One byte over: the last subtag goes.
        let over = format!("en-{}", "b".repeat(MAX_LANG_TAG_BYTES - 2));
        assert_eq!(truncate_language_tag(&over), "en");
        // RFC 5646 §4.4.2: whole subtags, then a trailing singleton, go.
        let ext = format!("de-CH-1996-x-{}", "p".repeat(MAX_LANG_TAG_BYTES));
        assert_eq!(truncate_language_tag(&ext), "de-CH-1996");
        // A first subtag over the byte cap keeps nothing.
        assert_eq!(
            truncate_language_tag(&"q".repeat(MAX_LANG_TAG_BYTES + 1)),
            ""
        );
        // The subtag cap: 32 subtags stay, the 33rd goes.
        let many: Vec<String> = (0..40).map(|i| format!("s{i}")).collect();
        let kept = many[..MAX_LANG_SUBTAGS].join("-");
        assert_eq!(
            truncate_language_tag(&many[..MAX_LANG_SUBTAGS].join("-")),
            kept
        );
        assert_eq!(truncate_language_tag(&many.join("-")), kept);
        // Non-ASCII bytes around the cut are fine (cuts are only at `-`).
        let wide = format!("é-{}", "é".repeat(MAX_LANG_TAG_BYTES));
        assert_eq!(truncate_language_tag(&wide), "é");
    }

    #[test]
    fn lang_on_an_overlong_tag_compares_a_bounded_prefix() {
        let lang = |tag: &str, range: &str| {
            let mut d = Document::new();
            let root = d.root();
            let p = d.create_element("p", vec![Attribute::new("lang", tag)]);
            d.append_child(root, p).unwrap();
            matches_in(&d, &[p], 0, &format!(":lang(\"{range}\")"))
        };
        let tail: String = (0..20_000).map(|i| format!("-t{i}")).collect();
        let long = format!("en-Latn-US{tail}");
        // The prefix still matches; ranges that need the cut part do not.
        assert!(lang(&long, "en"));
        assert!(lang(&long, "en-US"));
        assert!(lang(&long, "*-Latn"));
        assert!(lang(&long, "en-US-t5-t28"));
        assert!(lang(&long, "*"));
        assert!(!lang(&long, "fr"));
        assert!(!lang(&long, "en-zz"));
        // `t29` is the 33rd subtag: cut, so this stops matching.
        assert!(!lang(&long, "en-US-t29"));
        // A first subtag over the cap: only ranges of `*` match, as they match any tag.
        let huge = "e".repeat(100_000);
        assert!(lang(&huge, "*"));
        assert!(lang(&huge, "*-*"));
        assert!(!lang(&huge, &huge));
        assert!(!lang(&huge, ""));
        assert!(!lang(&huge, "-*"));
        assert!(!lang(&huge, "*-e"));
        // The same tags, without the hostile tail, match as they always did.
        assert!(lang("en-Latn-US-bb", "en-US-bb"));
        assert!(lang("en-Latn-US-bb", "*-bb"));
        assert!(!lang("en-Latn-US-bb", "en-zz"));
        assert!(!lang("en-a-US", "en-US"));
    }

    #[test]
    fn lang_pseudo_class_parses_only_language_ranges() {
        for s in [
            ":lang(en)",
            ":lang(\"en-US\")",
            ":lang(de, nl, fr)",
            ":lang( \"de\" , fr )",
            "p:lang(zh-Hant)",
            ":is(:lang(fr), .x)",
            ":not(:lang(fr))",
            ":nth-child(1 of :lang(fr))",
        ] {
            assert!(parse(s).is_ok(), "{s}");
        }
        for s in [
            ":lang()",
            ":lang(en,)",
            ":lang(, en)",
            ":lang(2)",
            ":lang(.x)",
            ":lang(en fr)",
            ":lang(en; fr)",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
        // Specificity is one pseudo-class, whatever the ranges are.
        assert_eq!(spec(":lang(fr)"), (0, 1, 0));
        assert_eq!(spec("p:lang(de, fr)"), (0, 1, 1));
        assert_eq!(spec(":is(:lang(fr))"), (0, 1, 0));
        // The unconditional list is unforgiving inside `:is()`; the error drops only the
        // `:is()` argument, while `:not()` propagates it.
        assert!(parse(":is(:lang())").is_ok());
        assert!(parse(":not(:lang())").is_err());
        // Each range counts against the selector size limit.
        let many = ":lang(".to_string() + &"fr,".repeat(MAX_SELECTOR_NODES) + "fr)";
        assert!(parse(&many).is_err());
    }

    /// The crate's [`super::language_range_matches`] on a tag written out in full.
    fn language_range_matches(range: &str, tag: &str) -> bool {
        let subtags: Vec<&str> = tag.split('-').collect();
        super::language_range_matches(range, &subtags)
    }

    #[test]
    fn extended_filtering_follows_rfc_4647() {
        // RFC 4647 §3.3.2 expects `de-*-DE` and `de-DE` to match all of these.
        for tag in [
            "de-DE",
            "de-de",
            "de-Latn-DE",
            "de-Latf-DE",
            "de-DE-x-goethe",
            "de-Latn-DE-1996",
            "de-Deva-DE",
        ] {
            assert!(language_range_matches("de-*-DE", tag), "{tag}");
            assert!(language_range_matches("de-DE", tag), "{tag}");
        }
        for tag in ["de", "de-x-DE", "de-Deva"] {
            assert!(!language_range_matches("de-*-DE", tag), "{tag}");
            assert!(!language_range_matches("de-DE", tag), "{tag}");
        }
        // A trailing subtag the range leaves out is a wildcard.
        assert!(language_range_matches("fr", "fr-CH"));
        assert!(language_range_matches("fr", "fr-Latn-CH"));
        assert!(language_range_matches("*-CH", "fr-Latn-CH"));
        assert!(!language_range_matches("en", "fr-CH"));
        // An empty range never matches; a leading `*` still needs a tag.
        assert!(!language_range_matches("", "fr"));
        assert!(!language_range_matches("-fr", "fr"));
        assert!(!language_range_matches("fr", ""));
        assert!(language_range_matches("*", "fr"));
        // ASCII case-insensitive, and non-ASCII never compares equal.
        assert!(language_range_matches("FR-ch", "fr-CH"));
        // Only ASCII case is folded: `\u{e9}` and `\u{c9}` are different subtags.
        assert!(!language_range_matches("fr-\u{e9}", "fr-\u{c9}"));
    }

    #[test]
    fn nth_child_of_specificity() {
        // Selectors 4 examples: the pseudo-class plus its most specific argument.
        assert_eq!(spec(":nth-child(even of li.important)"), (0, 2, 1));
        assert_eq!(spec(":nth-child(2n of #a, .b)"), (1, 1, 0));
        assert_eq!(spec(":nth-last-child(1 of p, .a.b)"), (0, 3, 0));
        assert_eq!(spec(":nth-child(1 of *)"), (0, 1, 0));
        // Complex selectors in S: their full specificity counts, the most specific one wins.
        assert_eq!(spec(":nth-child(1 of #a > .b)"), (1, 2, 0));
        assert_eq!(spec(":nth-child(1 of ul li, .a .b .c)"), (0, 4, 0));
        assert_eq!(spec("p:nth-last-child(2 of a > b + c, #x)"), (1, 1, 1));
        assert_eq!(spec("li:nth-child(1 of :where(#a))"), (0, 1, 1));
        assert_eq!(spec(":nth-child(1 of :is(#a, .b))"), (1, 1, 0));
        // Plain :nth-child() is unchanged.
        assert_eq!(spec(":nth-child(2n+1)"), (0, 1, 0));
    }

    #[test]
    fn nth_child_of_complex_selectors() {
        // ul > li(1) li.x(2) p(3) li.x(4) li.x(5) li(6)
        let (d, ids) = kids(&[
            ("li", ""),
            ("li", "x"),
            ("p", ""),
            ("li", "x"),
            ("li", "x"),
            ("li", ""),
        ]);
        // Child and descendant combinators inside S against the ancestors.
        assert_eq!(hits(&d, &ids, ":nth-child(1 of ul > .x)"), vec![2]);
        assert_eq!(hits(&d, &ids, ":nth-child(2 of ul .x)"), vec![4]);
        assert_eq!(
            hits(&d, &ids, ":nth-child(1 of div > .x)"),
            Vec::<usize>::new()
        );
        // Sibling combinators: `li + .x` matches 2 (after li) and 5 (after .x li), not 4 (after p).
        assert_eq!(hits(&d, &ids, ":nth-child(1 of li + .x)"), vec![2]);
        assert_eq!(hits(&d, &ids, ":nth-child(2 of li + .x)"), vec![5]);
        assert_eq!(hits(&d, &ids, ":nth-last-child(1 of p ~ li)"), vec![6]);
        assert_eq!(hits(&d, &ids, ":nth-child(2 of p ~ li)"), vec![5]);
        // A list mixing compound and complex selectors.
        assert_eq!(hits(&d, &ids, ":nth-child(1 of p, ul > .x)"), vec![2]);
        assert_eq!(hits(&d, &ids, ":nth-child(2 of p, ul > .x)"), vec![3]);
        // Nested inside :is() and :not().
        assert_eq!(hits(&d, &ids, ":nth-child(1 of :is(ul > .x))"), vec![2]);
        assert_eq!(hits(&d, &ids, ":nth-child(1 of :not(ul > li))"), vec![3]);
    }

    #[test]
    fn nth_child_of_complex_s_is_bounded_on_many_siblings() {
        // 2000 siblings; every one is tested against a complex S that walks siblings. The work
        // per match call is capped (sibling and complex-argument budgets), so this is linear.
        let spec: Vec<(&str, &str)> = (0..2000).map(|_| ("li", "x")).collect();
        let (d, ids) = kids(&spec);
        let t = std::time::Instant::now();
        for s in [
            ":nth-child(2n of ul > li ~ li.x)",
            ":nth-last-child(odd of ul li li.x, .x + .x ~ .x)",
            ":nth-child(1000 of ul > .x:not(.y ~ .z))",
        ] {
            let n = hits(&d, &ids, s).len();
            assert!(n <= 2000, "{s}");
        }
        assert!(
            t.elapsed() < std::time::Duration::from_secs(10),
            "took {:?}",
            t.elapsed()
        );
    }

    #[test]
    fn nth_child_of_counts_only_matching_siblings() {
        // idx:      1     2       3    4       5       6
        let (d, ids) = kids(&[
            ("li", ""),
            ("li", "x"),
            ("p", ""),
            ("li", "x"),
            ("li", "x"),
            ("li", ""),
        ]);
        assert_eq!(hits(&d, &ids, ":nth-child(2n+1 of .x)"), vec![2, 5]);
        assert_eq!(hits(&d, &ids, ":nth-child(2 of .x)"), vec![4]);
        assert_eq!(hits(&d, &ids, ":nth-child(1 of .x)"), vec![2]);
        assert_eq!(hits(&d, &ids, ":nth-last-child(1 of .x)"), vec![5]);
        assert_eq!(hits(&d, &ids, ":nth-last-child(2n+1 of .x)"), vec![2, 5]);
        assert_eq!(hits(&d, &ids, ":nth-last-child(1 of p)"), vec![3]);
        // The element itself must match S, whatever its position.
        assert_eq!(hits(&d, &ids, ":nth-child(1 of p)"), vec![3]);
        assert_eq!(hits(&d, &ids, ":nth-child(2 of p)"), Vec::<usize>::new());
        assert_eq!(hits(&d, &ids, ":nth-child(n of .x)"), vec![2, 4, 5]);
        assert_eq!(hits(&d, &ids, ":nth-child(-n+2 of .x)"), vec![2, 4]);
        // A list S, `*` and negation.
        assert_eq!(hits(&d, &ids, ":nth-child(2 of .x, p)"), vec![3]);
        assert_eq!(hits(&d, &ids, ":nth-child(1 of li:not(.x))"), vec![1]);
        assert_eq!(hits(&d, &ids, ":nth-child(2 of li:not(.x))"), vec![6]);
        assert_eq!(hits(&d, &ids, ":nth-child(3 of *)"), vec![3]);
        // Combined with other compounds and as a negation.
        assert_eq!(hits(&d, &ids, "li:nth-child(odd of .x).x"), vec![2, 5]);
        assert_eq!(
            hits(&d, &ids, ":not(:nth-child(1 of .x))"),
            vec![1, 3, 4, 5, 6]
        );
        // Combinators to the left still work.
        assert_eq!(hits(&d, &ids, "ul > :nth-child(2 of .x)"), vec![4]);
        assert_eq!(hits(&d, &ids, "p + :nth-child(2 of .x)"), vec![4]);
        // The root element has no siblings.
        assert!(!matches_at(&d, &ids, 0, ":nth-child(1 of .x)"));
        assert!(matches_at(&d, &ids, 0, ":nth-child(1 of ul)"));
    }

    #[test]
    fn nth_child_of_skips_text_nodes() {
        let (mut d, ids) = kids(&[("li", "x")]);
        d.append_text(ids[0], "text");
        let n = d.create_element("li", vec![Attribute::new("class", "x")]);
        d.append_child(ids[0], n).unwrap();
        let mut all = ids.clone();
        all.push(n);
        assert_eq!(hits(&d, &all, ":nth-child(2 of .x)"), vec![2]);
        assert_eq!(hits(&d, &all, ":nth-last-child(2 of .x)"), vec![1]);
    }

    #[test]
    fn nth_child_of_walk_is_capped() {
        let max = MAX_SIBLING_STEPS as usize;
        let n = max + 88;
        let (d, ids) = kids(&vec![("li", "x"); n]);
        let at = |i: usize, s: &str| matches_at(&d, &ids, i, s);
        // Within the cap: element i visits i - 1 previous siblings.
        assert!(at(100, ":nth-child(100 of .x)"));
        assert!(at(max, ":nth-child(512 of .x)"), "511 steps");
        assert!(at(max + 1, ":nth-child(513 of .x)"), "512 steps");
        // Beyond it the match fails, also under :not() (exhaustion fails the whole match).
        let far = max + 2;
        assert!(!at(far, ":nth-child(514 of .x)"), "513 steps");
        assert!(!at(far, ":not(:nth-child(1 of .x))"));
        assert!(!at(far, ":nth-child(n of .x)"));
        assert!(!at(1, ":nth-last-child(n of .x)"));
        assert!(
            at(n, ":nth-last-child(1 of .x)"),
            "no steps needed at the end"
        );
    }

    #[test]
    fn nth_child_of_shares_the_per_match_budget_and_charges_the_global_one() {
        let (d, ids) = kids(&vec![("li", "x"); 300]);
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &[ids[0], ids[300]], &ix);
        let f = exact_filter(&p);
        // 299 steps for the pseudo-class, charged to the global budget.
        let mut b = MatchBudget::new(1_000);
        assert!(matches(&sel(":nth-child(300 of .x)"), &p, &f, &mut b));
        assert_eq!(b.remaining, 1_000 - 299);
        // Not enough global budget: the match fails.
        let mut b = MatchBudget::new(298);
        assert!(!matches(&sel(":nth-child(300 of .x)"), &p, &f, &mut b));
        // One match call has 512 sibling steps in total: two 299-step walks do not fit.
        let mut b = MatchBudget::new(u64::MAX);
        assert!(!matches(
            &sel(":nth-child(300 of .x):nth-child(300 of li)"),
            &p,
            &f,
            &mut b
        ));
        // Sibling combinators draw from the same 512: 299 for the pseudo-class, then `~`
        // would need another 299.
        assert!(!matches(&sel(".y ~ :nth-child(300 of .x)"), &p, &f, &mut b));
        assert!(matches(&sel(".x ~ :nth-child(300 of .x)"), &p, &f, &mut b));
    }

    // ---------- complex selectors inside :is() / :where() / :not() ----------

    /// Builds a tree from a pre-order list of `(depth, tag, class)` (depth 0 is a child of the
    /// document); returns the document and the elements in list order.
    fn tree(spec: &[(usize, &str, &str)]) -> (Document, Vec<NodeId>) {
        let mut d = Document::new();
        let mut stack: Vec<NodeId> = vec![d.root()];
        let mut ids = Vec::new();
        for &(depth, name, class) in spec {
            stack.truncate(depth + 1);
            let attrs = if class.is_empty() {
                vec![]
            } else {
                vec![Attribute::new("class", class)]
            };
            let n = d.create_element(name, attrs);
            d.append_child(*stack.last().unwrap(), n).unwrap();
            stack.push(n);
            ids.push(n);
        }
        (d, ids)
    }

    /// The element chain from the root element down to `node`.
    fn chain_to(d: &Document, node: NodeId) -> Vec<NodeId> {
        let mut chain = vec![node];
        while let Some(p) = d.node(*chain.last().unwrap()).parent() {
            if d.element(p).is_none() {
                break;
            }
            chain.push(p);
        }
        chain.reverse();
        chain
    }

    /// Whether `node` matches `s`, with the real ancestor path and an exact filter.
    fn node_matches(d: &Document, node: NodeId, s: &str) -> bool {
        let ix = SiblingIndex::build(d);
        let p = path(d, &chain_to(d, node), &ix);
        let f = exact_filter(&p);
        let mut b = MatchBudget::new(10_000_000);
        parse(s)
            .unwrap()
            .iter()
            .any(|sl| matches(sl, &p, &f, &mut b))
    }

    /// Indices of the elements of `ids` matching `s`.
    fn tree_hits(d: &Document, ids: &[NodeId], s: &str) -> Vec<usize> {
        (0..ids.len())
            .filter(|&i| node_matches(d, ids[i], s))
            .collect()
    }

    /// Number of arguments kept by the first pseudo-class of the rightmost compound.
    fn logical_args(s: &str) -> usize {
        match &parse(s).unwrap()[0].rightmost().pseudos[0] {
            Pseudo::Logical(_, args) => args.len(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn complex_arguments_parse() {
        for s in [
            ":is(.a .b, ul > li)",
            ":not(div p)",
            "a:where(nav > *)",
            ":is(a + b, c ~ d)",
            ":not(a > b + c ~ d e)",
            ":is(:is(a b) c)",
            ":not(:is(a > b) c, d)",
            "x:is(a b) > y:where(c ~ d)",
            ":is( a  >  b ,  c )",
        ] {
            assert!(parse(s).is_ok(), "{s}");
        }
        assert_eq!(logical_args(":is(.a .b, ul > li)"), 2);
        assert_eq!(logical_args(":not(a > b + c ~ d e, f)"), 2);
        assert_eq!(logical_args(":is(:is(a b) c)"), 1);
    }

    #[test]
    fn is_and_where_lists_are_forgiving() {
        assert_eq!(logical_args(":is()"), 0);
        assert_eq!(logical_args(":where()"), 0);
        assert_eq!(logical_args(":is(,)"), 0);
        assert_eq!(logical_args(":is(a,)"), 1);
        assert_eq!(logical_args(":where(,a)"), 1);
        assert_eq!(logical_args(":is(a,,b)"), 2);
        assert_eq!(logical_args(":is(:visited, a)"), 2);
        assert_eq!(logical_args(":is(:unknown-link-state)"), 0);
        assert_eq!(logical_args(":is(:unknown-link-state, a)"), 1);
        assert_eq!(logical_args(":is(a:unknown, b c)"), 1);
        assert_eq!(logical_args(":is(a >, > b, a > > b, 1, #1)"), 0);
        assert_eq!(logical_args(":where(a:nth-child(), b)"), 1);
        assert_eq!(logical_args(":is([a=], .ok)"), 1);
        // The rest of the selector is unaffected.
        assert!(parse("p:is(:unknown) .x, q").is_ok());
    }

    #[test]
    fn not_lists_are_unforgiving() {
        for s in [
            ":not()",
            ":not(,)",
            ":not(a,)",
            ":not(,a)",
            ":not(a >)",
            ":not(> a)",
            ":not(a b, :unknown-link-state)",
            ":not(:unknown-link-state, a)",
            ":not(a b:unknown)",
            ":not(a > > b)",
            ":not(1)",
            "x:not(a, :unknown-link-state)",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
        // A `:not()` inside a forgiving `:is()`: the invalid `:not()` argument is dropped.
        assert!(parse(":is(:not(a, :unknown-link-state) b)").is_ok());
        assert_eq!(logical_args(":is(:not(a, :unknown-link-state) b)"), 0);
    }

    #[test]
    fn pseudo_elements_and_limits_in_arguments_stay_invalid() {
        // As in browsers, a forgiving list drops such an argument like any other invalid one
        // (Selectors 4 §4.2, §18).
        for (s, left) in [
            (":is(a b::before)", 0),
            (":is(a, ::after)", 1),
            (":where(a > b:before)", 0),
            (":is(p:first-line)", 0),
            (":is(p:first-letter)", 0),
            (":is(input::placeholder)", 0),
            (":is(li::marker, b::-webkit-foo)", 0),
            (":is(a::before b)", 0),
        ] {
            assert_eq!(logical_args(s), left, "{s}");
        }
        assert!(parse(":not(a b::before)").is_err());
        // A forgiven argument does not hide a limit: nesting deeper than 8 is still invalid.
        let mut s = String::from("a b");
        for _ in 0..=MAX_NESTING {
            s = format!(":is({s}) c");
        }
        assert!(parse(&s).unwrap_err().contains("nested deeper"));
        let big = format!(":is({})", vec!["a b"; MAX_SELECTOR_NODES].join(","));
        assert!(parse(&big).unwrap_err().contains("too complex"));
    }

    #[test]
    fn complex_argument_specificity() {
        assert_eq!(spec(":is(.a .b, ul > li)"), (0, 2, 0));
        assert_eq!(spec(":is(#a b, .c .d .e)"), (1, 0, 1));
        assert_eq!(spec(":not(#a b)"), (1, 0, 1));
        assert_eq!(spec(":not(.a b, c d e)"), (0, 1, 1));
        assert_eq!(spec(":where(#a b, #c d)"), (0, 0, 0));
        assert_eq!(spec("a:where(nav > *)"), (0, 0, 1));
        assert_eq!(spec("a:is(nav > *)"), (0, 0, 2));
        assert_eq!(spec(":is(:is(.a b) c)"), (0, 1, 2));
        assert_eq!(spec(":is(:where(#a b) c)"), (0, 0, 1));
        assert_eq!(spec(".x :is(.a + .b ~ c)"), (0, 3, 1));
        // A dropped argument does not count.
        assert_eq!(spec(":is(#a b, :unknown #c)"), (1, 0, 1));
        assert_eq!(spec(":is(:unknown)"), (0, 0, 0));
    }

    /// html > div.x > section.a > p.b > em; html > ul > (li.c, li.d, span.e, li.f).
    /// Indices: html 0, div 1, section 2, p 3, em 4, ul 5, li.c 6, li.d 7, span 8, li.f 9.
    fn big_tree() -> (Document, Vec<NodeId>) {
        tree(&[
            (0, "html", ""),
            (1, "div", "x"),
            (2, "section", "a"),
            (3, "p", "b"),
            (4, "em", ""),
            (1, "ul", ""),
            (2, "li", "c"),
            (2, "li", "d"),
            (2, "span", "e"),
            (2, "li", "f"),
        ])
    }

    const NONE: [usize; 0] = [];

    #[test]
    fn descendant_in_arguments() {
        let (d, e) = big_tree();
        // `.a` and `.x` may be the same element or in any order, independent of the outer
        // selector.
        assert_eq!(tree_hits(&d, &e, ":is(.a .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ":where(.x .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ".x :is(.a .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ".a :is(.x .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, "section :is(div .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ".x :is(.c .b)"), NONE);
        assert_eq!(tree_hits(&d, &e, ":is(.a .b, ul li)"), [3, 6, 7, 9]);
        // The argument can be tested on an ancestor of the subject.
        assert_eq!(tree_hits(&d, &e, ":is(div section) > p"), [3]);
        assert_eq!(tree_hits(&d, &e, ":is(.x .a) em"), [4]);
        assert_eq!(tree_hits(&d, &e, ":is(.x .a) li"), NONE);
        assert_eq!(tree_hits(&d, &e, ":is(.x .a) > em"), NONE);
        // :not().
        assert_eq!(tree_hits(&d, &e, "li:not(ul li)"), NONE);
        assert_eq!(tree_hits(&d, &e, "p:not(div p)"), NONE);
        assert_eq!(tree_hits(&d, &e, "p:not(ul p)"), [3]);
        assert_eq!(tree_hits(&d, &e, "em:not(.x .a em, ul em)"), NONE);
        assert_eq!(tree_hits(&d, &e, "em:not(.zz .a em, ul em)"), [4]);
    }

    #[test]
    fn child_in_arguments() {
        let (d, e) = big_tree();
        assert_eq!(tree_hits(&d, &e, ":is(ul > li)"), [6, 7, 9]);
        assert_eq!(tree_hits(&d, &e, ":is(div > li)"), NONE);
        assert_eq!(tree_hits(&d, &e, ":is(div > p)"), NONE);
        assert_eq!(tree_hits(&d, &e, ":is(section > p)"), [3]);
        assert_eq!(tree_hits(&d, &e, ":is(.x > .a > .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ":is(.x > .b)"), NONE);
        assert_eq!(tree_hits(&d, &e, "a:where(html > *)"), NONE);
        assert_eq!(tree_hits(&d, &e, "div:where(html > *)"), [1]);
        assert_eq!(tree_hits(&d, &e, ":where(html > *)"), [1, 5]);
        assert_eq!(tree_hits(&d, &e, ":not(ul > li)"), [0, 1, 2, 3, 4, 5, 8]);
        assert_eq!(tree_hits(&d, &e, "li:not(ul > .c)"), [7, 9]);
        // `html` has no element parent.
        assert_eq!(tree_hits(&d, &e, ":is(* > html)"), NONE);
    }

    #[test]
    fn sibling_combinators_in_arguments() {
        let (d, e) = big_tree();
        assert_eq!(tree_hits(&d, &e, ":is(.c + li)"), [7]);
        assert_eq!(tree_hits(&d, &e, ":is(.c ~ li)"), [7, 9]);
        assert_eq!(tree_hits(&d, &e, ":is(.d + li)"), NONE);
        assert_eq!(tree_hits(&d, &e, ":is(span + li)"), [9]);
        assert_eq!(tree_hits(&d, &e, ":where(.c + .d + .e)"), [8]);
        assert_eq!(tree_hits(&d, &e, ":where(.c ~ .e)"), [8]);
        assert_eq!(tree_hits(&d, &e, "ul > :is(.c ~ li)"), [7, 9]);
        assert_eq!(tree_hits(&d, &e, "li:not(.c ~ li)"), [6]);
        assert_eq!(tree_hits(&d, &e, "li:not(span + li, .c + li)"), [6]);
        // Mixed with ancestors.
        assert_eq!(tree_hits(&d, &e, ":is(ul > .c + .d)"), [7]);
        assert_eq!(tree_hits(&d, &e, ":is(ul .c ~ span)"), [8]);
        // Next to an outer sibling combinator.
        assert_eq!(tree_hits(&d, &e, ":is(.c ~ span) + li"), [9]);
        assert_eq!(tree_hits(&d, &e, ":is(.c + span) + li"), NONE);
        assert_eq!(tree_hits(&d, &e, "li:is(.c + *)"), [7]);
    }

    #[test]
    fn nested_logical_arguments() {
        let (d, e) = big_tree();
        assert_eq!(tree_hits(&d, &e, ":is(:is(.a) .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ":is(:is(.x .a) .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ":is(:is(.x > .a) > .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, ":is(:is(.x > .b) > .b)"), NONE);
        assert_eq!(
            tree_hits(&d, &e, ":is(:where(div section) p, ul > li)"),
            [3, 6, 7, 9]
        );
        assert_eq!(tree_hits(&d, &e, "p:not(:is(.zz .a) .b)"), [3]);
        assert_eq!(tree_hits(&d, &e, "p:not(:is(.x .a) .b)"), NONE);
        assert_eq!(tree_hits(&d, &e, "p:not(:not(.x .a) .b)"), NONE);
        assert_eq!(tree_hits(&d, &e, "p:not(:not(.x .zz) .zz)"), [3]);
        assert_eq!(tree_hits(&d, &e, "em:is(:is(:is(div section) p) em)"), [4]);
        // Mixed with the outer path: the outer `.x` must be an ancestor of the match too.
        assert_eq!(tree_hits(&d, &e, ".x :is(:is(.a .b) em, .b)"), [3, 4]);
        assert_eq!(tree_hits(&d, &e, "ul :is(:is(.a .b) em, .b)"), NONE);
        // Empty and fully dropped lists match nothing.
        assert_eq!(tree_hits(&d, &e, ":is()"), NONE);
        assert_eq!(tree_hits(&d, &e, ":where(:unknown-link-state)"), NONE);
        assert_eq!(tree_hits(&d, &e, "li:not(:is())"), [6, 7, 9]);
        assert_eq!(tree_hits(&d, &e, "li:is(:visited, .c)"), [6]);
    }

    #[test]
    fn deep_nesting_within_the_cap_parses_and_matches() {
        let (d, e) = big_tree();
        assert_eq!(tree_hits(&d, &e, ":is(p em)"), [4]);
        // `:is(S) p` repeated: each level needs one more `p` above, which does not exist.
        let mut s = String::from("div section");
        for _ in 0..MAX_NESTING - 1 {
            s = format!(":is({s}) p");
        }
        assert!(parse(&s).is_ok(), "{s}");
        assert_eq!(tree_hits(&d, &e, &s), NONE);
        // Levels that are satisfiable: `section` over `div`, then `p` below `section`.
        assert_eq!(tree_hits(&d, &e, ":is(:is(div section) p) em"), [4]);
        assert_eq!(tree_hits(&d, &e, ":is(:is(:is(div section) p) em)"), [4]);
    }

    /// `:is(:is(... div span ...) div) a` on 400 nested divs: without bounds the nested
    /// ancestor walks multiply (`400^6` steps); the budgets keep it cheap.
    #[test]
    fn nested_complex_arguments_stay_bounded_on_a_deep_dom() {
        let depth = 400;
        let mut spec: Vec<(usize, &str, &str)> = (0..depth).map(|i| (i, "div", "")).collect();
        spec.push((depth, "a", ""));
        let (d, ids) = tree(&spec);
        let leaf = *ids.last().unwrap();
        // No `span` anywhere: every walk fails, so none ends early.
        let mut s = String::from("div span");
        for _ in 0..MAX_NESTING - 2 {
            s = format!(":is({s}) div");
        }
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &chain_to(&d, leaf), &ix);
        let f = exact_filter(&p);
        let start = std::time::Instant::now();
        for hostile in [format!("a:is(:is({s}) a)"), format!("a:not(:is({s}) a)")] {
            let sels = parse(&hostile).unwrap();
            let mut b = MatchBudget::new(1 << 25);
            for _ in 0..20 {
                // Budget exhaustion fails the match, even under `:not()`: both stay false.
                assert!(
                    !sels.iter().any(|sl| matches(sl, &p, &f, &mut b)),
                    "{hostile}"
                );
            }
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "took {:?}",
            start.elapsed()
        );
        // A satisfiable nesting still matches at this depth.
        assert!(node_matches(&d, leaf, ":is(:is(:is(div div) div) div) > a"));
    }

    #[test]
    fn complex_argument_walks_spend_budgets() {
        let spec: Vec<(usize, &str, &str)> = (0..100)
            .map(|i| (i, "div", ""))
            .chain([(100, "a", "")])
            .collect();
        let (d, ids) = tree(&spec);
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &ids, &ix);
        let f = exact_filter(&p);
        // One unit to enter the argument, one per ancestor (100 divs).
        let mut b = MatchBudget::new(1_000);
        assert!(!matches(&sel("a:is(.nope a)"), &p, &f, &mut b));
        assert_eq!(b.remaining, 1_000 - 1 - 100);
        // Without enough global budget the match fails, also under `:not()`.
        let mut b = MatchBudget::new(50);
        assert!(!matches(&sel("a:not(.nope a)"), &p, &f, &mut b));
        let mut b = MatchBudget::new(1_000);
        assert!(matches(&sel("a:not(.nope a)"), &p, &f, &mut b));
        // A compound-only argument costs nothing.
        let mut b = MatchBudget::new(1_000);
        assert!(matches(&sel("a:is(a)"), &p, &f, &mut b));
        assert_eq!(b.remaining, 1_000);
        // The per-call cap fails a match that needs more ancestor steps than allowed.
        let n = MAX_COMPLEX_ARG_STEPS as usize + 10;
        let spec: Vec<(usize, &str, &str)> = (0..n)
            .map(|i| (i, "div", ""))
            .chain([(n, "a", "")])
            .collect();
        let (d, ids) = tree(&spec);
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &ids, &ix);
        let f = exact_filter(&p);
        let mut b = MatchBudget::new(u64::MAX);
        assert!(!matches(&sel("a:not(.nope a)"), &p, &f, &mut b));
        assert!(!matches(&sel("a:is(.nope a)"), &p, &f, &mut b));
    }

    /// div[0] > p[1], section[2] > ul[3] > li.active[4], span[5], em[6].
    fn has_tree() -> (Document, Vec<NodeId>) {
        tree(&[
            (0, "div", ""),
            (1, "p", ""),
            (1, "section", ""),
            (2, "ul", ""),
            (3, "li", "active"),
            (1, "span", ""),
            (1, "em", ""),
        ])
    }

    #[test]
    fn has_combinators() {
        let (d, ids) = has_tree();
        // Descendants.
        assert_eq!(tree_hits(&d, &ids, ":has(li)"), [0, 2, 3]);
        assert_eq!(tree_hits(&d, &ids, ":has(p)"), [0]);
        assert_eq!(tree_hits(&d, &ids, ":has(ul li)"), [0, 2]);
        // Children only.
        assert_eq!(tree_hits(&d, &ids, ":has(> li)"), [3]);
        assert_eq!(tree_hits(&d, &ids, ":has(> p)"), [0]);
        assert_eq!(tree_hits(&d, &ids, ":has(> ul li)"), [2]);
        assert_eq!(tree_hits(&d, &ids, ":has(> ul > li.active)"), [2]);
        // Next sibling: only the immediately following element.
        assert_eq!(tree_hits(&d, &ids, ":has(+ section)"), [1]);
        assert_eq!(tree_hits(&d, &ids, ":has(+ span)"), [2]);
        assert_eq!(tree_hits(&d, &ids, ":has(+ em)"), [5]);
        // Subsequent siblings.
        assert_eq!(tree_hits(&d, &ids, ":has(~ em)"), [1, 2, 5]);
        // Siblings that come before never match.
        assert_eq!(tree_hits(&d, &ids, ":has(~ p)"), Vec::<usize>::new());
        assert_eq!(tree_hits(&d, &ids, ":has(+ p)"), Vec::<usize>::new());
        // Sibling then descendant, and a compound argument.
        assert_eq!(tree_hits(&d, &ids, ":has(+ section ul)"), [1]);
        assert_eq!(tree_hits(&d, &ids, ":has(> ul li.active)"), [2]);
        assert_eq!(tree_hits(&d, &ids, ":has(li.nope)"), Vec::<usize>::new());
        // Comma lists.
        assert_eq!(tree_hits(&d, &ids, ":has(> section, + span)"), [0, 2]);
        assert_eq!(
            tree_hits(&d, &ids, ":has(> nope, > nada)"),
            Vec::<usize>::new()
        );
        // Combined with other compound parts and surrounding combinators.
        assert_eq!(tree_hits(&d, &ids, "div:has(> p):has(> span)"), [0]);
        assert_eq!(tree_hits(&d, &ids, "div > section:has(li)"), [2]);
        assert_eq!(tree_hits(&d, &ids, "p:has(~ em) + section"), [2]);
    }

    #[test]
    fn has_inside_logical_pseudo_classes() {
        let (d, ids) = has_tree();
        assert_eq!(tree_hits(&d, &ids, "section:not(:has(> li))"), [2]);
        assert_eq!(
            tree_hits(&d, &ids, "ul:not(:has(> li))"),
            Vec::<usize>::new()
        );
        assert_eq!(tree_hits(&d, &ids, ":is(div, section):has(ul)"), [0, 2]);
        assert_eq!(tree_hits(&d, &ids, ":where(:has(> li.active))"), [3]);
        assert_eq!(tree_hits(&d, &ids, "p:is(:has(+ section))"), [1]);
    }

    #[test]
    fn has_specificity_is_that_of_the_most_specific_argument() {
        assert_eq!(spec(":has(p)"), (0, 0, 1));
        assert_eq!(spec("div:has(p, .a, #b span)"), (1, 0, 2));
        assert_eq!(spec(":has(> .x span)"), (0, 1, 1));
        assert_eq!(spec(":has(+ a, ~ b.c)"), (0, 1, 1));
        assert_eq!(spec(".k:has(> p)"), (0, 1, 1));
        assert_eq!(spec(":is(:has(> #i))"), (1, 0, 0));
        assert_eq!(spec(":where(:has(#i))"), (0, 0, 0));
        assert!(spec(":has(.a)") > spec(":has(p)"));
    }

    #[test]
    fn has_invalid_forms() {
        for s in [
            ":has()",
            ":has( )",
            ":has(>)",
            ":has(+ )",
            ":has(> > p)",
            ":has(a,)",
            ":has(, a)",
            ":has(a,,b)",
            ":has(:has(a))",
            ":has(a :has(b))",
            ":has(:is(:has(a)))",
            ":has(:not(:has(a)))",
            ":has(:where(b, :has(a)))",
            ":has(:nth-child(1 of :has(a)))",
            ":has(a::before)",
            ":has(::before)",
            ":has(a:before)",
            ":has(a::marker)",
            ":has(:unknown)",
            ":has(a, :unknown-link-state)",
            ":has(a b >)",
        ] {
            assert!(parse(s).is_err(), "{s} should be invalid");
        }
        // Valid neighbours.
        for s in [
            ":has(p)",
            ":has(> p)",
            ":has(+p)",
            ":has(~ p)",
            ":has(> a, + b)",
            ":is(:has(a))",
            ":not(:has(a))",
            ":is(a):has(b):has(c)",
            ":has(:is(a, b) > c)",
            ":has(:not(.x))",
            "p:has(a)::before",
        ] {
            assert!(parse(s).is_ok(), "{s} should be valid");
        }
        // Not forgiving: an invalid argument invalidates the pseudo-class; inside a forgiving
        // `:is()` the whole `:has()` argument is dropped, but the rule stays valid.
        assert!(parse(":is(:has(), b)").is_ok());
        assert!(parse(":is(:has(::before))").is_ok());
    }

    #[test]
    fn has_nesting_is_capped() {
        let mut s = String::new();
        for _ in 0..=MAX_NESTING {
            s.push_str(":is(");
        }
        s.push_str(":has(a)");
        for _ in 0..=MAX_NESTING {
            s.push(')');
        }
        assert!(parse(&s).is_err());
    }

    #[test]
    fn has_budget_exhaustion_fails_the_match_also_under_not() {
        let (d, ids) = has_tree();
        let ix = SiblingIndex::build(&d);
        let p = path(&d, &chain_to(&d, ids[0]), &ix);
        let f = exact_filter(&p);
        let ok = |s: &str, visits: u64| {
            let mut b = MatchBudget::new(u64::MAX).with_has_budget(visits);
            matches(&sel(s), &p, &f, &mut b)
        };
        // `li` is the fourth node of the pre-order walk below the div.
        assert!(ok("div:has(li)", 100));
        assert!(!ok("div:has(li)", 3));
        // Running out is not "no match": `:not()` must not turn it into a match.
        assert!(!ok("div:not(:has(nope))", 3));
        assert!(ok("div:not(:has(nope))", 100));
        // The budget is per document: it is consumed across calls.
        let mut b = MatchBudget::new(u64::MAX).with_has_budget(6);
        let s = sel("div:has(li)");
        assert!(matches(&s, &p, &f, &mut b));
        assert!(!matches(&s, &p, &f, &mut b));
    }
}
